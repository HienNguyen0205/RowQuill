//! Drives the write paths of a production profile through the real drivers.
use crate::{
    catalog::{ObjectKind, ObjectRef},
    column_filters::{ColumnRule, ColumnRuleGroup, ValueType},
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
    secrets::{CredentialStore, MemorySecrets},
    session::Sessions,
    transaction_events::TxKind,
    workspace::{Draft, Layout, Workspace, WorkspaceSnapshot},
    write_policy::{Safety, SafetySettings},
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use uuid::Uuid;

#[path = "management_tests.rs"]
mod management;

const OWNER: &str = "main";

/// Any schema change on the MySQL server ends every open review. A test that reviews SQL takes
/// this for writing, and a test that only changes a database of its own takes it for reading.
pub(crate) static MYSQL_SCHEMA: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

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
        let secrets = MemorySecrets::default();
        secrets.put(&profile.id, password).unwrap();
        Self {
            safety: Safety::new(workspace),
            profiles: Arc::new(Profiles::open(&path, Arc::new(secrets)).unwrap()),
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
            column_rules: vec![],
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
        allow_original_backup: None,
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
            column_rules: vec![],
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

    // Column conditions share paging and the existing engine-specific scalar rendering.
    let mut page_request = TableBrowseRequest {
        object: prod.object(),
        filters: Vec::new(),
        column_rules: vec![
            ColumnRuleGroup {
                column: "note".into(),
                rules: vec![
                    ColumnRule::OneOf {
                        values: vec!["grid".into(), "one".into()],
                    },
                    ColumnRule::Contains {
                        value: "csv".into(),
                    },
                    ColumnRule::Contains {
                        value: "O'Reilly%_".into(),
                    },
                ],
            },
            ColumnRuleGroup {
                column: "id".into(),
                rules: vec![ColumnRule::Gt {
                    value: "1".into(),
                    kind: ValueType::Number,
                }],
            },
        ],
        sort: Vec::new(),
        cursor: None,
        page_size: 1,
    };
    let first_page = driver::browse(&prod.profile, prod.credentials(), &page_request)
        .await
        .unwrap();
    assert_eq!(first_page.rows[0].cells, cells(&[("4", "grid")]).remove(0));
    assert_eq!(first_page.next_cursor, Some(1));
    page_request.cursor = first_page.next_cursor;
    let second_page = driver::browse(&prod.profile, prod.credentials(), &page_request)
        .await
        .unwrap();
    assert_eq!(second_page.rows[0].cells, cells(&[("5", "csv")]).remove(0));
    assert!(second_page.next_cursor.is_none());
    page_request.column_rules[0].rules = vec![ColumnRule::OneOf {
        values: (0..101).map(|value| value.to_string()).collect(),
    }];
    let error = driver::browse(&prod.profile, prod.credentials(), &page_request)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "column_filter");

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

fn mysql_profile() -> (ConnectionProfile, String) {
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
    (profile, password)
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_production_writes_follow_the_lease() {
    let _schema = MYSQL_SCHEMA.write().await;
    let (profile, password) = mysql_profile();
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
            allow_original_backup: None,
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

/// A value picked from the grid must select the rows that show it, whatever its type.
async fn picked_values_find_their_rows(prod: &Production, columns: &str, rows: &[&str]) {
    prod.trust().await;
    prod.unlock().await;
    let session = prod.session().await;
    let table = &prod.table;
    for sql in [
        format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, {columns})"),
        format!("INSERT INTO {table} VALUES {}", rows.join(", ")),
    ] {
        let run = prod.reviewed(&session, &sql, QueryMode::Statement).await;
        assert_eq!(run.error, None, "{sql}");
    }
    let browse = async |column_rules| {
        let request = TableBrowseRequest {
            object: prod.object(),
            column_rules,
            filters: vec![],
            sort: vec![],
            cursor: None,
            page_size: 50,
        };
        driver::browse(&prod.profile, prod.credentials(), &request)
            .await
            .unwrap()
    };
    let page = browse(vec![]).await;
    assert_eq!(page.rows.len(), rows.len());
    let browse = &browse;
    let page = &page;
    let filterable = page.table.columns.iter().enumerate();
    let filterable = filterable.filter(|(_, column)| column.input_type.is_some());
    let checks = filterable.flat_map(|(index, column)| {
        page.rows.iter().map(move |row| async move {
            let value = &row.cells[index];
            let rule = match value.clone() {
                Some(value) => ColumnRule::OneOf {
                    values: vec![value],
                },
                None => ColumnRule::IsNull,
            };
            let found = browse(vec![ColumnRuleGroup {
                column: column.name.clone(),
                rules: vec![rule],
            }])
            .await;
            let shown = page.rows.iter().filter(|row| row.cells[index] == *value);
            assert_eq!(
                found.rows.iter().map(|row| &row.cells).collect::<Vec<_>>(),
                shown.map(|row| &row.cells).collect::<Vec<_>>(),
                "{} = {value:?}",
                column.name
            );
        })
    });
    futures_util::future::join_all(checks).await;
    // Nothing samples the clock here, and the app ends a lease after ten seconds without a sample.
    prod.unlock().await;
    prod.reviewed(
        &session,
        &format!("DROP TABLE {table}"),
        QueryMode::Statement,
    )
    .await;
}

/// Refresh reads committed data in a session of its own, which cannot write.
async fn refresh_reads_apart(prod: &Production, slow: &str) {
    use crate::background_refresh::{RefreshJobs, RefreshScope, read};
    prod.trust().await;
    prod.unlock().await;
    let session = prod.session().await;
    let table = &prod.table;
    for sql in [
        format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, note VARCHAR(20))"),
        format!("INSERT INTO {table} VALUES (1, 'committed')"),
        "BEGIN".into(),
        format!("UPDATE {table} SET note = 'open' WHERE id = 1"),
    ] {
        prod.reviewed(&session, &sql, QueryMode::Statement).await;
    }
    let jobs = RefreshJobs::default();
    let target = prod.safety.verified_refresh_target(&prod.profile).unwrap();
    let masking = prod
        .safety
        .workspace
        .masking_lease(&prod.profile.id)
        .unwrap();
    let revision = prod.safety.revision(&prod.profile.id);
    let refresh = async |id, sql: &str, revision| {
        let mut job = jobs.start(OWNER, id, &prod.profile.id).unwrap();
        let scope = RefreshScope {
            profile: &prod.profile,
            revision,
            expected: &target,
            sql: sql.to_owned(),
        };
        read(
            &prod.sessions,
            &prod.profiles,
            &prod.safety,
            &mut job,
            scope,
            &masking,
        )
        .await
    };
    let select = format!("SELECT id, note FROM {table}");
    let result = refresh(Uuid::new_v4(), &select, revision).await.unwrap();
    assert_eq!(result.columns, ["id", "note"]);
    assert_eq!(result.rows, cells(&[("1", "committed")]));
    let write = format!("DELETE FROM {table}");
    assert!(refresh(Uuid::new_v4(), &write, revision).await.is_err());
    assert_eq!(
        code(refresh(Uuid::new_v4(), &select, revision + 1).await),
        "refresh_policy_changed"
    );
    let id = Uuid::new_v4();
    let started = std::time::Instant::now();
    let (stopped, ()) = tokio::join!(refresh(id, slow, revision), async {
        tokio::time::sleep(Duration::from_millis(600)).await;
        jobs.cancel(OWNER, id);
    });
    assert_eq!(code(stopped), "refresh_cancelled");
    assert!(started.elapsed() < Duration::from_secs(8));
    // The user's transaction was never borrowed.
    let undone = prod.run(&session, "ROLLBACK").await.unwrap();
    assert_eq!(undone.session, SessionStatus::Idle);
    assert_eq!(prod.rows().await, cells(&[("1", "committed")]));
    prod.reviewed(
        &session,
        &format!("DROP TABLE {table}"),
        QueryMode::Statement,
    )
    .await;
}

#[tokio::test]
async fn sqlite_analysis_reads_match_the_grid() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shop.sqlite");
    let prod = Production::open(sqlite_profile(&path), None).await;
    picked_values_find_their_rows(
        &prod,
        "amount REAL, big INTEGER, note TEXT, anything NUMERIC",
        &[
            "(1, 1.0, 9223372036854775807, 'O''Reilly', 0.1)",
            "(2, 1e20, -5, '', 'text')",
            "(3, 0.30000000000000004, 0, '%_', 1e-7)",
            "(4, NULL, NULL, NULL, NULL)",
        ],
    )
    .await;
    // A writer and a reader share one file, so the open transaction must not block the read.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA journal_mode = WAL")
        .unwrap();
    refresh_reads_apart(
        &prod,
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<2000000000) SELECT sum(i) FROM n",
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_analysis_reads_match_the_grid() {
    let (admin, profile, password) = own_database().await;
    let prod = Production::open(profile, password.as_deref()).await;
    picked_values_find_their_rows(
        &prod,
        "flag boolean, big bigint, amount numeric(20,2), ratio float8, small float4, day date, at timestamptz, clock time, code varchar(20), pad char(5), doc jsonb, uid uuid, span interval",
        &[
            "(1, true, 9223372036854775807, 93.50, 0.1, 0.1, '2027-01-02', '2027-01-02 08:00+07', '08:00', 'O''Reilly', 'ab', '{\"b\": 1, \"a\": null}', '6f9619ff-8b86-d011-b42d-00c04fc964ff', '1 day 02:00')",
            "(2, false, -5, 1234567890123456.78, 1e20, 1e-5, '1999-12-31', '2027-07-02 08:00:00.123456+00', '23:59:59.5', '', '', '[]', '00000000-0000-0000-0000-000000000000', '-3 mons')",
            "(3, NULL, NULL, NULL, 'NaN', 'Infinity', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
        ],
    )
    .await;
    refresh_reads_apart(&prod, "SELECT pg_sleep(20)").await;
    drop_database(&admin, &prod.profile.database).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_analysis_reads_match_the_grid() {
    let _schema = MYSQL_SCHEMA.write().await;
    let (profile, password) = mysql_profile();
    let prod = Production::open(profile, Some(&password)).await;
    picked_values_find_their_rows(
        &prod,
        "flag TINYINT(1), big BIGINT UNSIGNED, amount DECIMAL(20,2), ratio DOUBLE, small FLOAT, day DATE, at DATETIME(6), clock TIME, code VARCHAR(20), pad CHAR(5), doc JSON, yr YEAR, state ENUM('new','paid')",
        &[
            "(1, 1, 18446744073709551615, 93.50, 0.1, 0.1, '2027-01-02', '2027-01-02 08:00:00', '08:00:00', 'O''Reilly', 'ab', '{\"b\": 1, \"a\": null}', 2027, 'paid')",
            "(2, 0, 5, 1234567890123456.78, 1e20, 0.3, '1999-12-31', '2027-07-02 08:00:00.123456', '-10:00:00', '', '', '[]', 1999, 'new')",
            "(3, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
        ],
    )
    .await;
    refresh_reads_apart(&prod, "SELECT SLEEP(20)").await;
}

#[tokio::test]
async fn a08_dashboards_keep_queries_and_refuse_the_thirteenth_widget() {
    use crate::dashboards;
    let directory = tempfile::tempdir().unwrap();
    let mut profile = sqlite_profile(&directory.path().join("shop.sqlite"));
    profile.save_history = true;
    let prod = Production::open(profile, None).await;
    let workspace = &prod.safety.workspace;
    let list = || {
        let items = dashboards::list(workspace, &prod.profiles, &prod.safety).unwrap();
        serde_json::to_value(items).unwrap()
    };
    let change = |mut change: serde_json::Value| {
        let current = list();
        if let Some(dashboard) = current.get(0) {
            for key in ["id", "revision"] {
                if change.get(key).is_none() {
                    change[key] = dashboard[key].clone();
                }
            }
        }
        dashboards::change(
            workspace,
            &prod.profiles,
            &prod.safety,
            serde_json::from_value(change).unwrap(),
        )
    };
    let pin = |name: &str, sql: &str| serde_json::json!({ "kind": "addWidget", "name": name, "profileId": prod.profile.id, "sql": sql, "view": { "kind": "table" } });
    change(serde_json::json!({ "kind": "create", "name": "Sales" })).unwrap();
    assert_eq!(
        code(change(pin("early", "SELECT 1"))),
        "refresh_target_unverified"
    );
    prod.trust().await;
    for sql in [
        "DELETE FROM orders",
        "SELECT :city",
        "SELECT load_extension('x')",
    ] {
        assert_eq!(code(change(pin("unsafe", sql))), "refresh_select");
    }
    assert_eq!(
        code(change(pin("secret", "SELECT 'password=hunter2'"))),
        "dashboard_save_disabled"
    );
    for index in 0..12 {
        change(pin(&format!("w{index}"), "SELECT 1")).unwrap();
    }
    assert_eq!(code(change(pin("w12", "SELECT 1"))), "dashboard_limit");
    let widget = |index: usize| list()[0]["widgets"][index].clone();
    change(
        serde_json::json!({ "kind": "moveWidget", "widgetId": widget(11)["id"], "position": 0 }),
    )
    .unwrap();
    assert_eq!(widget(0)["name"], "w11");
    assert!(widget(0).get("sql").is_none());
    assert_eq!(widget(0)["needsRelink"], false);
    assert_eq!(
        code(change(
            serde_json::json!({ "kind": "rename", "name": "Old", "revision": 1 })
        )),
        "dashboard_changed"
    );

    // Formatting rules belong to the profile. Its widgets stay and wait for a new link.
    let scope = || {
        serde_json::from_value(serde_json::json!({ "profileId": prod.profile.id, "source": "orders", "columns": ["total"] }))
            .unwrap()
    };
    let rule = |id: Uuid| serde_json::json!({ "kind": "gradient", "id": id, "column": 0, "target": "background" });
    let rules = |count: usize| {
        let rules = (0..count).map(|_| rule(Uuid::new_v4())).collect::<Vec<_>>();
        serde_json::from_value(serde_json::json!({ "version": 1, "enabled": true, "rules": rules }))
            .unwrap()
    };
    crate::view_rules::access(workspace, scope(), Some(rules(20))).unwrap();
    assert_eq!(
        code(crate::view_rules::access(
            workspace,
            scope(),
            Some(rules(21))
        )),
        "view_rules"
    );
    prod.profiles.remove_profile(&prod.profile.id).unwrap();
    let stored: u32 = workspace
        .db()
        .unwrap()
        .query_row("SELECT count(*) FROM view_rules", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, 0);
    assert_eq!(widget(0)["needsRelink"], true);
}
