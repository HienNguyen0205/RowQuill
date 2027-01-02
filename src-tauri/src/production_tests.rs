//! Drives the write paths of a production profile through the real drivers.
use crate::{
    catalog::{ObjectKind, ObjectRef},
    console_safety::only_rollback,
    data_tools::{self, ImportMapping},
    driver,
    error::AppError,
    masking::MaskPolicy,
    postgres::{
        connection::{
            ConnectCredentials, PgConnection, connect_with_credentials, profile_from_url,
        },
        edits::{EditBatch, EditOperation, EditStatus},
        table::TableBrowseRequest,
    },
    profiles::{ConnectionProfile, Engine, Profiles},
    query::{QueryEvent, QueryMode, RunStatus, SessionStatus},
    review::{self, QueryRequest},
    secrets::MemorySecrets,
    session::Sessions,
    transaction_events::TxKind,
    workspace::{Draft, Layout, Workspace, WorkspaceSnapshot},
    write_policy::{Safety, SafetySettings},
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use uuid::Uuid;

const OWNER: &str = "main";

struct Production {
    _directory: tempfile::TempDir,
    safety: Safety,
    profiles: Arc<Profiles>,
    profile: ConnectionProfile,
    password: Option<String>,
    sessions: Arc<Sessions>,
    table: String,
}

struct Outcome {
    status: RunStatus,
    error: Option<&'static str>,
    session: SessionStatus,
    kinds: Vec<TxKind>,
}

impl Production {
    async fn open(mut profile: ConnectionProfile, password: Option<&str>) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workspace.sqlite");
        profile.environment = crate::profiles::Environment::Production;
        let workspace = Workspace::open(&path).unwrap();
        workspace
            .db()
            .unwrap()
            .execute(
                "INSERT INTO profiles (id, label, profile_json) VALUES (?1, ?2, ?3)",
                [
                    &profile.id,
                    &profile.label,
                    &serde_json::to_string(&profile).unwrap(),
                ],
            )
            .unwrap();
        Self {
            safety: Safety::new(workspace),
            profiles: Arc::new(Profiles::open(&path, Arc::new(MemorySecrets::default())).unwrap()),
            sessions: Arc::new(Sessions::default()),
            password: password.map(str::to_owned),
            table: format!("rq_prod_{}", Uuid::new_v4().simple()),
            _directory: directory,
            profile,
        }
    }

    fn credentials(&self) -> ConnectCredentials<'_> {
        ConnectCredentials {
            database: self.password.as_deref(),
            ..Default::default()
        }
    }

    async fn trust(&self) {
        let live = driver::identify(&self.profile, self.credentials())
            .await
            .unwrap();
        self.safety
            .remember_probe(OWNER, self.profile.clone(), live);
        let probe = self.safety.status(OWNER, &self.profile).unwrap().probe_id;
        self.safety
            .trust_probe(OWNER, &self.profile, probe.unwrap())
            .unwrap();
    }

    async fn unlock(&self) {
        let live = driver::identify(&self.profile, self.credentials())
            .await
            .unwrap();
        self.safety
            .unlock(OWNER, &self.profile, &self.profile.label, 5, &live)
            .unwrap();
    }

    async fn session(&self) -> String {
        self.sessions
            .open_for_generation(
                OWNER,
                self.sessions.owner_generation(OWNER),
                &self.profile,
                self.credentials(),
                false,
                Some(&self.safety),
            )
            .await
            .unwrap()
    }

    fn request<'a>(session: &'a str, sql: &'a str, mode: QueryMode) -> QueryRequest<'a> {
        QueryRequest {
            owner: OWNER,
            session_id: session,
            tab_id: "tab",
            sql,
            bound: sql,
            parameters: &None,
            mode,
            selection: None,
        }
    }

    async fn review(&self, request: &QueryRequest<'_>) -> Result<String, AppError> {
        let target =
            self.sessions
                .verify_target(OWNER, request.session_id, &self.profile, &self.safety)?;
        let permit =
            self.safety
                .write_permit(self.profiles.clone(), OWNER, &self.profile, Some(&target))?;
        let plan = crate::impact::impact_query(self.profile.engine, request.sql, &None).ok();
        self.sessions
            .prepare_console_review(
                OWNER,
                request.session_id,
                request.scope(&permit),
                plan,
                &permit,
            )
            .await
            .map(|(id, _, _)| id)
    }

    /// Runs SQL the way the console does. `lock_after` ends the lease while it runs.
    async fn start(
        &self,
        request: &QueryRequest<'_>,
        review_id: Option<&str>,
        lock_after: Option<Duration>,
    ) -> Result<Outcome, AppError> {
        let admission = review::admit(
            &self.sessions,
            &self.profiles,
            &self.safety,
            &self.profile,
            request,
            review_id.is_some(),
        )?;
        let run = Uuid::new_v4().to_string();
        let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
        self.sessions.start_mode_guarded(
            OWNER,
            request.session_id,
            run.clone(),
            request.bound.to_owned(),
            request.mode,
            (Box::new(move |event| send.send(event).is_ok()), None),
            admission.permit,
            admission.protected_read,
            review_id.zip(admission.approval.as_ref()),
        )?;
        if let Some(delay) = lock_after {
            tokio::time::sleep(delay).await;
            self.safety.lock(OWNER, &self.profile.id);
        }
        let mut kinds = Vec::new();
        loop {
            let event = tokio::time::timeout(Duration::from_secs(20), events.recv())
                .await
                .unwrap()
                .unwrap();
            match event {
                QueryEvent::Rows { batch_seq, .. } => self.sessions.ack(OWNER, &run, batch_seq),
                QueryEvent::Transaction { event, .. } => kinds.push(event.kind),
                QueryEvent::Finished {
                    status,
                    error,
                    session_status,
                    ..
                } => {
                    return Ok(Outcome {
                        status,
                        error: error.map(|error| error.code),
                        session: session_status.unwrap(),
                        kinds,
                    });
                }
                _ => (),
            }
        }
    }

    async fn run(&self, session: &str, sql: &str) -> Result<Outcome, AppError> {
        self.start(
            &Self::request(session, sql, QueryMode::Statement),
            None,
            None,
        )
        .await
    }

    async fn reviewed(&self, session: &str, sql: &str, mode: QueryMode) -> Outcome {
        let request = Self::request(session, sql, mode);
        let id = self.review(&request).await.unwrap();
        self.start(&request, Some(&id), None).await.unwrap()
    }

    fn object(&self) -> ObjectRef {
        ObjectRef {
            schema: Some(
                match self.profile.engine {
                    Engine::Postgres => "public",
                    Engine::Mysql => &self.profile.database,
                    Engine::Sqlite => "main",
                }
                .to_owned(),
            ),
            name: self.table.clone(),
            kind: ObjectKind::Table,
            ..ObjectRef::database(&self.profile)
        }
    }

    async fn rows(&self) -> Vec<Vec<Option<String>>> {
        let request = TableBrowseRequest {
            object: self.object(),
            filters: vec![],
            sort: vec![],
            cursor: None,
            page_size: 50,
        };
        driver::browse_page(&self.profile, self.credentials(), &request, false)
            .await
            .unwrap()
            .rows
            .into_iter()
            .map(|row| row.cells)
            .collect()
    }

    fn outcomes(&self) -> Vec<(String, bool)> {
        let page = crate::audit::list(&self.safety.workspace.db().unwrap(), &Default::default());
        serde_json::to_value(page.unwrap()).unwrap()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let text = |key: &str| item[key].as_str().unwrap().to_owned();
                (
                    format!("{} {}", text("operation"), text("outcome")),
                    item["reviewed"].as_bool().unwrap(),
                )
            })
            .collect()
    }
}

fn code<T>(result: Result<T, AppError>) -> &'static str {
    result.err().expect("the operation must be refused").code
}

fn cells(rows: &[(&str, &str)]) -> Vec<Vec<Option<String>>> {
    rows.iter()
        .map(|(id, note)| vec![Some((*id).into()), Some((*note).into())])
        .collect()
}

async fn production_writes(profile: ConnectionProfile, password: Option<&str>) {
    let engine = profile.engine;
    let server = engine != Engine::Sqlite;
    let prod = Production::open(profile, password).await;
    let session = prod.session().await;
    let table = prod.table.clone();
    let create = format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, note VARCHAR(20))");

    // Locked, unverified and wrongly confirmed targets take no write, and reads still work.
    assert_eq!(code(prod.run(&session, &create).await), "target_unverified");
    prod.trust().await;
    assert_eq!(code(prod.run(&session, &create).await), "production_locked");
    assert_eq!(
        prod.run(&session, "SELECT 1").await.unwrap().status,
        RunStatus::Succeeded
    );
    prod.unlock().await;
    assert_eq!(
        prod.reviewed(&session, &create, QueryMode::Statement)
            .await
            .status,
        RunStatus::Succeeded
    );

    // Saving safety settings ends the lease. The open console continues after a new unlock.
    let settings = SafetySettings {
        affected_rows_limit: Some(100),
        idle_minutes: 5,
        audit_enabled: true,
        masking: None,
    };
    prod.safety.save_settings(&prod.profile, &settings).unwrap();
    let insert = format!("INSERT INTO {table} VALUES (1, 'one')");
    assert_eq!(code(prod.run(&session, &insert).await), "production_locked");
    prod.unlock().await;
    assert_eq!(
        code(prod.run(&session, &insert).await),
        "write_review_expired"
    );
    let request = Production::request(&session, &insert, QueryMode::Statement);
    let id = prod.review(&request).await.unwrap();
    let first = prod.start(&request, Some(&id), None).await.unwrap();
    assert_eq!(first.status, RunStatus::Succeeded);
    assert_eq!(
        code(prod.start(&request, Some(&id), None).await),
        "write_review_expired"
    );
    assert_eq!(prod.rows().await, cells(&[("1", "one")]));
    assert_eq!(prod.outcomes()[0], ("sql succeeded".into(), true));

    // A review belongs to one lease.
    let change = format!("UPDATE {table} SET note = 'two' WHERE id = 1");
    let request = Production::request(&session, &change, QueryMode::Statement);
    let id = prod.review(&request).await.unwrap();
    prod.safety.lock(OWNER, &prod.profile.id);
    prod.unlock().await;
    assert_eq!(
        code(prod.start(&request, Some(&id), None).await),
        "write_review_expired"
    );

    // Reads inside the user's transaction need the lease. Rollback never does.
    let begun = prod.reviewed(&session, "BEGIN", QueryMode::Statement).await;
    assert_eq!(begun.session, SessionStatus::InTransaction);
    prod.reviewed(&session, &change, QueryMode::Statement).await;
    let read = prod
        .run(&session, &format!("SELECT note FROM {table}"))
        .await
        .unwrap();
    assert_eq!(read.status, RunStatus::Succeeded);
    assert_eq!(read.session, SessionStatus::InTransaction);
    assert_eq!(
        code(prod.run(&session, "COMMIT").await),
        "write_review_expired"
    );
    prod.safety.lock(OWNER, &prod.profile.id);
    let locked = prod
        .run(&session, &format!("SELECT note FROM {table}"))
        .await
        .unwrap();
    assert_eq!(
        locked.error,
        server.then_some("production_transaction"),
        "SQLite enforces a protected read inside the transaction"
    );
    assert_eq!(
        code(prod.run(&session, "COMMIT").await),
        "production_locked"
    );
    assert!(only_rollback(engine, "ROLLBACK"));
    let undone = prod.run(&session, "ROLLBACK").await.unwrap();
    assert_eq!(undone.session, SessionStatus::Idle);
    assert_eq!(undone.kinds, [TxKind::Rollback]);
    assert_eq!(prod.rows().await, cells(&[("1", "one")]));
    // A protected read runs in a transaction of its own, which is not the user's.
    let protected = prod.run(&session, "SELECT 1").await.unwrap();
    assert!(protected.kinds.is_empty());

    // A reviewed script stops once the schema differs, but reaches its ROLLBACK.
    prod.unlock().await;
    if engine != Engine::Mysql {
        let dry_run = format!("BEGIN; ALTER TABLE {table} ADD COLUMN extra INTEGER; ROLLBACK;");
        let dry = prod.reviewed(&session, &dry_run, QueryMode::Script).await;
        assert_eq!(
            (dry.status, dry.session),
            (RunStatus::Succeeded, SessionStatus::Idle)
        );
    }
    let side = format!("{table}_side");
    let script = format!("CREATE TABLE {side} (id INTEGER); INSERT INTO {table} VALUES (9, 'no');");
    let stopped = prod.reviewed(&session, &script, QueryMode::Script).await;
    assert_eq!(stopped.error, Some("write_review_schema_changed"));
    assert_eq!(prod.rows().await, cells(&[("1", "one")]));

    // The lease ends between two statements of an accepted script.
    if let Some(pause) = match engine {
        Engine::Postgres => Some("SELECT pg_sleep(1)"),
        Engine::Mysql => Some("SELECT SLEEP(1)"),
        Engine::Sqlite => None,
    } {
        let script = format!(
            "INSERT INTO {table} VALUES (2, 'two'); {pause}; INSERT INTO {table} VALUES (3, 'no');"
        );
        let request = Production::request(&session, &script, QueryMode::Script);
        let id = prod.review(&request).await.unwrap();
        let ended = prod
            .start(&request, Some(&id), Some(Duration::from_millis(500)))
            .await
            .unwrap();
        assert_eq!(ended.error, Some("production_locked"));
        assert_eq!(prod.rows().await, cells(&[("1", "one"), ("2", "two")]));
        prod.unlock().await;
        prod.reviewed(
            &session,
            &format!("DELETE FROM {table} WHERE id = 2"),
            QueryMode::Statement,
        )
        .await;
    }

    // Grid edits and imports recheck the permit inside their own transaction.
    let permit = || {
        prod.safety
            .write_permit(prod.profiles.clone(), OWNER, &prod.profile, None)
    };
    let page = driver::browse_page(
        &prod.profile,
        prod.credentials(),
        &TableBrowseRequest {
            object: prod.object(),
            filters: vec![],
            sort: vec![],
            cursor: None,
            page_size: 50,
        },
        false,
    )
    .await
    .unwrap();
    let batch = EditBatch {
        table: page.table,
        operations: vec![EditOperation::Insert {
            values: BTreeMap::from([
                ("id".into(), Some("4".into())),
                ("note".into(), Some("grid".into())),
            ]),
        }],
    };
    let import = |permit| {
        let file = data_tools::parse_import(b"id,note\n5,csv\n", "csv").unwrap();
        let mappings = ["id", "note"].map(|name| ImportMapping {
            source: name.into(),
            target: name.into(),
        });
        let prod = &prod;
        async move {
            let permit = permit;
            data_tools::apply_import_guarded(
                &prod.profile,
                prod.credentials(),
                &prod.object(),
                file,
                mappings.into(),
                Some(&permit),
            )
            .await
        }
    };
    let expired = permit().unwrap();
    prod.safety.lock(OWNER, &prod.profile.id);
    assert_eq!(code(permit()), "production_locked");
    let refused =
        driver::apply_edits_guarded(&prod.profile, prod.credentials(), &batch, Some(&expired))
            .await;
    let refused = refused.map_or_else(
        |error| error,
        |report| {
            assert_eq!(report.status, EditStatus::Failed);
            report.error.unwrap()
        },
    );
    assert_eq!(refused.code, "production_locked");
    assert_eq!(code(import(expired).await), "production_locked");
    assert_eq!(prod.rows().await, cells(&[("1", "one")]));
    prod.unlock().await;
    let live = permit().unwrap();
    let report =
        driver::apply_edits_guarded(&prod.profile, prod.credentials(), &batch, Some(&live))
            .await
            .unwrap();
    assert_eq!(report.status, EditStatus::Committed);
    assert_eq!(import(live).await.unwrap().inserted, 1);
    assert_eq!(
        prod.rows().await,
        cells(&[("1", "one"), ("4", "grid"), ("5", "csv")])
    );

    // Without a place to record the intent, nothing new is written and ROLLBACK still runs.
    prod.reviewed(&session, "BEGIN", QueryMode::Statement).await;
    let wipe = format!("DELETE FROM {table}");
    let request = Production::request(&session, &wipe, QueryMode::Statement);
    let id = prod.review(&request).await.unwrap();
    prod.safety
        .workspace
        .db()
        .unwrap()
        .execute_batch("ALTER TABLE audit_events RENAME TO full_disk")
        .unwrap();
    assert_eq!(
        code(prod.start(&request, Some(&id), None).await),
        "audit_unavailable"
    );
    let undone = prod.run(&session, "ROLLBACK").await.unwrap();
    assert_eq!(undone.session, SessionStatus::Idle);
    assert_eq!(prod.rows().await.len(), 3);
    prod.safety
        .workspace
        .db()
        .unwrap()
        .execute_batch("ALTER TABLE full_disk RENAME TO audit_events")
        .unwrap();
    for name in [&table, &side] {
        prod.reviewed(
            &session,
            &format!("DROP TABLE {name}"),
            QueryMode::Statement,
        )
        .await;
    }
}

fn sqlite_profile(path: &std::path::Path) -> ConnectionProfile {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("PRAGMA user_version = 1")
        .unwrap();
    serde_json::from_value(serde_json::json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "Shop", "database": "shop.sqlite",
        "sqlitePath": path, "environment": "production", "saveHistory": false
    }))
    .unwrap()
}

#[tokio::test]
async fn sqlite_production_writes_follow_the_lease() {
    let directory = tempfile::tempdir().unwrap();
    production_writes(sqlite_profile(&directory.path().join("shop.sqlite")), None).await;
}

/// Other tests change the shared database, which ends every review in it.
async fn own_database() -> (PgConnection, ConnectionProfile, Option<String>) {
    let url = std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL");
    let (mut profile, password) = profile_from_url(&url).unwrap();
    let password = password.map(|password| password.to_string());
    let credentials = ConnectCredentials {
        database: password.as_deref(),
        ..Default::default()
    };
    let admin = connect_with_credentials(&profile, credentials)
        .await
        .unwrap();
    profile.database = format!("rq_prod_{}", Uuid::new_v4().simple());
    admin
        .client
        .batch_execute(&format!("CREATE DATABASE {}", profile.database))
        .await
        .unwrap();
    (admin, profile, password)
}

async fn drop_database(admin: &PgConnection, name: &str) {
    admin
        .client
        .batch_execute(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_production_writes_follow_the_lease() {
    let (admin, profile, password) = own_database().await;
    let database = profile.database.clone();
    production_writes(profile, password.as_deref()).await;
    drop_database(&admin, &database).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_production_writes_follow_the_lease() {
    let port: u16 = std::env::var("ROWQUILL_TEST_MYSQL_PORT")
        .expect("disposable MySQL")
        .parse()
        .unwrap();
    let ca = std::fs::read_to_string(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let profile = serde_json::from_value(serde_json::json!({
        "id": Uuid::new_v4().to_string(), "engine": "mysql", "label": "MySQL", "host": "localhost", "port": port,
        "database": "rowquill", "user": "rowquill", "tls": { "mode": "verifyFull", "caPem": ca },
        "environment": "production", "saveHistory": false
    }))
    .unwrap();
    production_writes(profile, Some(&password)).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_review_survives_temporary_tables_of_other_sessions() {
    let (admin, profile, password) = own_database().await;
    let prod = Production::open(profile, password.as_deref()).await;
    prod.trust().await;
    prod.unlock().await;
    let session = prod.session().await;
    let sql = "SELECT 1 INTO TEMP rq_reviewed";
    let request = Production::request(&session, sql, QueryMode::Statement);
    let id = prod.review(&request).await.unwrap();
    let other = connect_with_credentials(&prod.profile, prod.credentials())
        .await
        .unwrap();
    other
        .client
        .batch_execute("CREATE TEMP TABLE someone_elses (id bigint, note text)")
        .await
        .unwrap();
    let outcome = prod.start(&request, Some(&id), None).await.unwrap();
    assert_eq!(
        (outcome.status, outcome.error),
        (RunStatus::Succeeded, None)
    );
    drop_database(&admin, &prod.profile.database).await;
}

#[tokio::test]
async fn a_replaced_sqlite_file_needs_new_trust() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shop.sqlite");
    let prod = Production::open(sqlite_profile(&path), None).await;
    prod.trust().await;
    prod.unlock().await;
    std::fs::rename(&path, directory.path().join("old.sqlite")).unwrap();
    sqlite_profile(&path);
    let refused = prod
        .sessions
        .open_for_generation(
            OWNER,
            prod.sessions.owner_generation(OWNER),
            &prod.profile,
            Default::default(),
            false,
            Some(&prod.safety),
        )
        .await;
    assert_eq!(code(refused), "target_changed");
    let status = prod.safety.status(OWNER, &prod.profile).unwrap();
    assert_eq!(status.trust, crate::targets::TrustState::Changed);
    assert_eq!(status.remaining_ms, 0);
    prod.trust().await;
    prod.unlock().await;
    prod.session().await;
}

#[test]
fn s04_masking_holds_saved_sql_until_it_is_reviewed() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(&directory.path().join("workspace.sqlite")).unwrap();
    let safety = Safety::new(workspace.clone());
    let mut profile = sqlite_profile(&directory.path().join("data.sqlite"));
    profile.save_history = true;
    let draft = |id: &str, connection: &str, text: &str| Draft {
        id: id.into(),
        title: id.into(),
        text: text.into(),
        saved_text: String::new(),
        connection_id: connection.into(),
        selection: serde_json::from_value(serde_json::json!({"anchorUtf16": 0, "focusUtf16": 0}))
            .unwrap(),
        eol: "\n".into(),
        path: None,
        preview: false,
        read_only: false,
        table: None,
        reference_filters: None,
    };
    let snapshot = |tabs: Vec<Draft>| WorkspaceSnapshot {
        active_id: tabs[0].id.clone(),
        tabs,
        layout: Layout {
            explorer_width: 260,
            results_height: 265,
            explorer_hidden: false,
            theme: "dark".into(),
            density: "normal".into(),
        },
        hidden_drafts: false,
    };
    let save = |masking| {
        let settings = SafetySettings {
            affected_rows_limit: None,
            idle_minutes: 5,
            audit_enabled: false,
            masking,
        };
        safety.save_settings(&profile, &settings).unwrap()
    };
    let policy = || {
        Some(MaskPolicy {
            strict: true,
            rules: vec![],
        })
    };
    let history = || workspace.history(None, None, "").unwrap().items;
    workspace.record(&profile, "SELECT 'secret42'").unwrap();
    workspace
        .save(&snapshot(vec![draft("a", &profile.id, "old")]))
        .unwrap();
    assert!(save(policy()));
    // Text typed after the change is what comes back, even when every tab is held.
    workspace
        .save(&snapshot(vec![draft("a", &profile.id, "secret42")]))
        .unwrap();
    for _ in 0..2 {
        let restored = workspace.restore().unwrap().unwrap();
        assert!(restored.hidden_drafts && restored.tabs.is_empty());
    }
    assert_eq!(history()[0].sql, "Hidden by data masking");
    let released = workspace.release_hidden(&profile.id, true).unwrap();
    assert_eq!(released.drafts[0].text, "secret42");
    assert_eq!(history()[0].sql, "SELECT 'secret42'");
    assert!(!safety.status("main", &profile).unwrap().review_required);

    // Turning masking off reveals nothing new, so nothing is held.
    assert!(save(None));
    assert!(!safety.status("main", &profile).unwrap().review_required);

    save(policy());
    workspace
        .save(&snapshot(vec![
            draft("a", &profile.id, "secret42"),
            draft("b", "other", "kept"),
        ]))
        .unwrap();
    let restored = workspace.restore().unwrap().unwrap();
    assert_eq!((restored.active_id.as_str(), restored.tabs.len()), ("b", 1));
    assert!(
        workspace
            .release_hidden(&profile.id, false)
            .unwrap()
            .drafts
            .is_empty()
    );
    assert!(history().is_empty());
    let restored = workspace.restore().unwrap().unwrap();
    assert_eq!(restored.tabs.len(), 1);
    assert!(!restored.hidden_drafts);
}
