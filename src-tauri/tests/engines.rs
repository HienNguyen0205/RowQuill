use rowquill::{
    catalog::{Catalog, ObjectKind, ObjectRef},
    driver,
    monitor::{self, LockCoverage},
    postgres::{
        connection::ConnectCredentials,
        edits::{EditBatch, EditOperation, EditReport, EditStatus},
        explain::ExplainMode,
        table::{Filter, Sort, TableBrowseRequest, TablePage},
    },
    profiles::Engine,
    profiles::{ConnectionProfile, CredentialChange, Profiles},
    query::{QueryEvent, RunStatus, SessionStatus},
    secrets::MemorySecrets,
    session::Sessions,
    sql_assist::{
        CompletionRequest, complete_for_engine, load_catalog_columns,
        relation_references_for_engine,
    },
    sql_span::{TextSelection, resolve_for_engine},
};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use uuid::Uuid;
use zeroize::Zeroizing;

async fn expect_catalog_completion(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    text: &str,
    expected: &str,
) {
    let (before, after) = text.split_once('|').unwrap();
    let request = CompletionRequest {
        text: format!("{before}{after}"),
        cursor_utf16: before.encode_utf16().count() as u32,
        connection_id: profile.id.clone(),
        catalog_generation: 0,
    };
    let references = relation_references_for_engine(&request, profile.engine).unwrap();
    let relations = load_catalog_columns(profile, credentials, references)
        .await
        .into_iter()
        .map(|result| result.relation)
        .collect::<Vec<_>>();
    let items = complete_for_engine(&request, &relations, profile.engine).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.insert_text.as_str())
            .collect::<Vec<_>>(),
        [expected]
    );
}

#[test]
fn mysql_profiles_round_trip_and_credentials_do_not_follow_a_retargeted_profile() {
    let directory = tempfile::tempdir().unwrap();
    let store = Profiles::open(
        &directory.path().join("workspace.sqlite"),
        Arc::new(MemorySecrets::default()),
    )
    .unwrap();
    let mut profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "mysql", "label": "Local MySQL", "host": "localhost", "port": 3306,
        "database": "rowquill", "user": "rowquill", "tls": { "mode": "verifyFull" }, "environment": "local", "saveHistory": true
    })).unwrap();
    let id = profile.id.clone();
    store
        .save(
            profile.clone(),
            CredentialChange::Set {
                password: Zeroizing::new("fixture-only".into()),
                remember: false,
            },
        )
        .unwrap();
    let saved = serde_json::to_value(store.get(&id).unwrap()).unwrap();
    assert_eq!(saved["engine"], "mysql");
    assert!(!saved.to_string().contains("fixture-only"));
    assert!(store.password(&id).unwrap().is_some());
    profile.host = "other.example".into();
    store.save(profile, CredentialChange::Keep).unwrap();
    assert!(store.password(&id).unwrap().is_none());
}

#[test]
fn engine_aware_statement_boundaries_preserve_quoted_semicolons() {
    for (engine, sql, expected) in [
        (
            Engine::Mysql,
            "# comment;\nSELECT `semi;colon`; SELECT 2;",
            "SELECT `semi;colon`;",
        ),
        (
            Engine::Sqlite,
            "SELECT [semi;colon]; SELECT 2;",
            "SELECT [semi;colon];",
        ),
    ] {
        let cursor = sql.find("semi").unwrap() as u32;
        let span = resolve_for_engine(
            sql,
            TextSelection {
                anchor_utf16: cursor,
                focus_utf16: cursor,
            },
            engine,
        )
        .unwrap();
        assert_eq!(
            &sql[span.start_utf16 as usize..span.end_utf16 as usize],
            expected
        );
    }
}

#[test]
fn sqlite_trigger_body_never_resolves_to_a_standalone_write() {
    let trigger = "CREATE TEMP /* trigger */ TRIGGER t AFTER INSERT ON items BEGIN INSERT INTO audit VALUES (1); DELETE FROM audit; END;";
    let sql = format!("SELECT 1;\n{trigger}\nSELECT 2;");
    let cursor = sql.find("DELETE").unwrap() as u32 + 2;
    let span = resolve_for_engine(
        &sql,
        TextSelection {
            anchor_utf16: cursor,
            focus_utf16: cursor,
        },
        Engine::Sqlite,
    )
    .unwrap();
    assert_eq!(
        &sql[span.start_utf16 as usize..span.end_utf16 as usize],
        trigger
    );
}

fn at(engine: Engine, sql: &str, needle: &str) -> Result<String, &'static str> {
    let cursor = sql[..sql.find(needle).unwrap()].encode_utf16().count() as u32;
    let span = resolve_for_engine(
        sql,
        TextSelection {
            anchor_utf16: cursor,
            focus_utf16: cursor,
        },
        engine,
    )
    .map_err(|error| error.code)?;
    String::from_utf16(
        &sql.encode_utf16().collect::<Vec<_>>()[span.start_utf16 as usize..span.end_utf16 as usize],
    )
    .map_err(|_| "test_encoding")
}

#[test]
fn a_routine_body_never_resolves_to_an_inner_statement() {
    use Engine::{Mysql, Postgres};
    for (engine, routine, needle) in [
        (
            Postgres,
            "CREATE FUNCTION f() RETURNS void BEGIN ATOMIC\nDELETE FROM a;\nDELETE FROM b;\nEND;",
            "DELETE FROM b",
        ),
        (
            Postgres,
            "CREATE FUNCTION f() RETURNS int BEGIN ATOMIC\nSELECT CASE WHEN true THEN 1 END;\nDELETE FROM b RETURNING 1 AS end;\nEND;",
            "DELETE FROM b",
        ),
        (
            Postgres,
            "CREATE RULE r AS ON INSERT TO a DO ALSO (DELETE FROM b; DELETE FROM c);",
            "DELETE FROM c",
        ),
        (
            Mysql,
            "CREATE PROCEDURE p() BEGIN DELETE FROM a; DELETE FROM b; END;",
            "DELETE FROM b",
        ),
        (
            Mysql,
            "CREATE DEFINER='u'@'%' TRIGGER t BEFORE INSERT ON a FOR EACH ROW BEGIN IF NEW.n < 0 THEN SET NEW.n = 0; END IF; DELETE FROM b; END;",
            "DELETE FROM b",
        ),
        (
            Mysql,
            "CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN DELETE FROM a; ELSE DELETE FROM b; END CASE; DELETE FROM c; END;",
            "DELETE FROM c",
        ),
        (
            Mysql,
            "CREATE PROCEDURE p() BEGIN SELECT start, end FROM a; DELETE FROM b; END;",
            "DELETE FROM b",
        ),
        (
            Mysql,
            "CREATE PROCEDURE p() BEGIN IF true THEN SELECT 1; END # comment\n IF; DELETE FROM b; END;",
            "DELETE FROM b",
        ),
        (
            Mysql,
            "CREATE EVENT e ON SCHEDULE EVERY 1 DAY DO DELETE FROM b;",
            "DELETE FROM b",
        ),
    ] {
        let sql = format!("SELECT 1;\n{routine}\nSELECT 2;");
        assert_eq!(at(engine, &sql, needle).as_deref(), Ok(routine));
        assert_eq!(at(engine, &sql, "SELECT 2").as_deref(), Ok("SELECT 2;"));
    }
}

#[test]
fn postgres_does_not_mistake_other_ddl_for_an_atomic_body() {
    let view = "CREATE VIEW v AS SELECT begin atomic FROM (VALUES (1)) AS t(begin);";
    let sql = format!("{view} DELETE FROM b; END;");
    assert_eq!(at(Engine::Postgres, &sql, "atomic").as_deref(), Ok(view));
    assert_eq!(
        at(Engine::Postgres, &sql, "DELETE FROM").as_deref(),
        Ok("DELETE FROM b;")
    );
}

#[test]
fn postgres_atomic_body_survives_a_nested_comment() {
    let sql = "CREATE FUNCTION f() RETURNS void BEGIN /* outer /* inner */ x */ ATOMIC DELETE FROM a; DELETE FROM b; END;";
    assert_eq!(
        at(Engine::Postgres, sql, "DELETE FROM b").as_deref(),
        Ok(sql)
    );
}

#[test]
fn mysql_refuses_the_caret_when_a_body_has_no_clear_end() {
    for sql in [
        "CREATE TRIGGER t BEFORE INSERT ON a FOR EACH ROW IF NEW.n < 0 THEN SET NEW.n = 0; DELETE FROM b; END IF;",
        "DELIMITER //\nCREATE PROCEDURE p() BEGIN DELETE FROM a; DELETE FROM b; END//",
        "/*!50003 CREATE*/ PROCEDURE p() BEGIN SELECT 1; DELETE FROM b; END;",
        "CREATE /*!50003 PROCEDURE p() */ BEGIN SELECT 1; DELETE FROM b; END;",
    ] {
        assert_eq!(
            at(Engine::Mysql, sql, "DELETE FROM b"),
            Err("compound_statement")
        );
    }
    assert_eq!(
        at(
            Engine::Mysql,
            "SELECT 1;\nDELIMITER //\nSELECT 2//",
            "SELECT 1"
        )
        .as_deref(),
        Ok("SELECT 1;")
    );
}

struct Run {
    id: String,
    events: UnboundedReceiver<QueryEvent>,
}

fn start(sessions: &Arc<Sessions>, session: &str, sql: &str) -> Run {
    let id = Uuid::new_v4().to_string();
    let (send, events) = mpsc::unbounded_channel();
    sessions
        .start(
            "test",
            session,
            id.clone(),
            sql.to_owned(),
            Box::new(move |event| send.send(event).is_ok()),
        )
        .unwrap();
    Run { id, events }
}

async fn finish(sessions: &Sessions, mut run: Run) -> (QueryEvent, Vec<Vec<Option<String>>>) {
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut cells = Vec::new();
        while let Some(event) = run.events.recv().await {
            match event {
                QueryEvent::Rows {
                    rows, batch_seq, ..
                } => {
                    cells.extend(rows);
                    sessions.ack("test", &run.id, batch_seq);
                }
                QueryEvent::Finished { .. } => return (event, cells),
                _ => (),
            }
        }
        panic!("missing query outcome")
    })
    .await
    .unwrap()
}

async fn binary_cells(
    sessions: &Arc<Sessions>,
    session: &str,
    sql: &str,
) -> Vec<serde_json::Value> {
    let mut run = start(sessions, session, sql);
    let mut found = Vec::new();
    while let Some(event) = run.events.recv().await {
        if let QueryEvent::Rows { batch_seq, .. } = &event {
            sessions.ack("test", &run.id, *batch_seq);
            found.push(serde_json::to_value(&event).unwrap()["binary"].take());
        }
        if matches!(event, QueryEvent::Finished { .. }) {
            break;
        }
    }
    found
}

async fn query(sessions: &Arc<Sessions>, session: &str, sql: &str) -> Vec<Vec<Option<String>>> {
    let (event, rows) = finish(sessions, start(sessions, session, sql)).await;
    assert!(
        matches!(
            event,
            QueryEvent::Finished {
                status: RunStatus::Succeeded,
                ..
            }
        ),
        "{event:?}"
    );
    rows
}

#[tokio::test]
async fn sqlite_explains_queries_without_running_them() {
    let (_dir, sessions, session) = sqlite_script_session(false).await;
    query(
        &sessions,
        &session,
        "CREATE TABLE t(id INTEGER PRIMARY KEY,v)",
    )
    .await;
    query(&sessions, &session, "INSERT INTO t VALUES(1, 5)").await;
    let plan = sessions
        .explain(
            "test",
            &session,
            "DELETE FROM t WHERE id = 1;",
            ExplainMode::Plan,
            false,
        )
        .await
        .unwrap();
    assert!(plan.root.node_type.contains("SEARCH t"));
    assert!(!plan.analyzed);
    assert_eq!(
        query(&sessions, &session, "SELECT count(*) FROM t").await,
        [[Some("1".into())]]
    );
    for sql in [
        "PRAGMA user_version = 9",
        "CREATE TABLE z(a)",
        "SELECT 1; DELETE FROM t",
        "SELECT 1; PRAGMA user_version = 9",
    ] {
        assert!(
            sessions
                .explain("test", &session, sql, ExplainMode::Plan, false)
                .await
                .is_err(),
            "{sql}"
        );
    }
    assert_eq!(
        query(&sessions, &session, "PRAGMA user_version").await,
        [[Some("0".into())]]
    );
    let refused = sessions
        .explain("test", &session, "SELECT 1", ExplainMode::Analyze, true)
        .await
        .unwrap_err();
    assert_eq!(refused.code, "explain_analyze");
}

async fn mysql_explain_session() -> (Arc<Sessions>, String) {
    let (mut profile, password) = mysql_fixture();
    profile.query_timeout_seconds = 10;
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    (sessions, session)
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_explains_and_analyzes_a_query() {
    let (sessions, id) = mysql_explain_session().await;
    query(&sessions, &id, "CREATE TEMPORARY TABLE t(id INT)").await;
    query(&sessions, &id, "INSERT INTO t VALUES(1),(2)").await;
    let sql = "SELECT * FROM t";
    let plan = sessions
        .explain("test", &id, sql, ExplainMode::Plan, false)
        .await
        .unwrap();
    assert!(plan.root.total_cost.is_some());
    assert!(plan.root.actual_rows.is_none());
    assert_eq!(
        sessions
            .explain("test", &id, sql, ExplainMode::Analyze, false)
            .await
            .unwrap_err()
            .code,
        "analyze_confirmation"
    );
    let plan = sessions
        .explain("test", &id, sql, ExplainMode::Analyze, true)
        .await
        .unwrap();
    assert_eq!(plan.root.actual_rows, Some(2.));
    assert!(
        sessions
            .explain("test", &id, "SELECT 1; SELECT 2", ExplainMode::Plan, false)
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_explains_a_single_table_write_without_running_it() {
    let (sessions, id) = mysql_explain_session().await;
    query(
        &sessions,
        &id,
        "CREATE TEMPORARY TABLE t(id INT PRIMARY KEY,n INT)",
    )
    .await;
    query(&sessions, &id, "INSERT INTO t VALUES(1,1),(2,2),(3,3)").await;
    let sql = "UPDATE t SET n=5 WHERE id=2";
    let plan = sessions
        .explain("test", &id, sql, ExplainMode::Plan, false)
        .await
        .unwrap();
    assert_eq!(plan.root.node_type, "UPDATE (range)");
    assert_eq!(plan.root.relation_name.as_deref(), Some("t"));
    assert_eq!(plan.root.index_name.as_deref(), Some("PRIMARY"));
    assert_eq!(
        sessions
            .explain("test", &id, sql, ExplainMode::Analyze, true)
            .await
            .unwrap_err()
            .code,
        "explain_analyze"
    );
    assert_eq!(
        query(&sessions, &id, "SELECT n FROM t WHERE id=2").await,
        [[Some("2".into())]]
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_explain_timeout_closes_the_session() {
    let (sessions, id) = mysql_explain_session().await;
    let error = sessions
        .explain("test", &id, "SELECT SLEEP(30)", ExplainMode::Analyze, true)
        .await
        .unwrap_err();
    assert_eq!(error.code, "explain_timeout");
    assert!(sessions.profile_id("test", &id).is_err());
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_explain_analyze_stops_on_cancel_and_on_close() {
    let (sessions, watcher) = mysql_explain_session().await;
    let (profile, password) = mysql_fixture();
    for close in [false, true] {
        let id = sessions
            .open("test", &profile, Some(&password))
            .await
            .unwrap();
        let marker = Uuid::new_v4().simple().to_string();
        let sql = format!("SELECT SLEEP(30) AS rq_{marker}");
        let running = format!(
            "SELECT count(*) FROM information_schema.PROCESSLIST WHERE INFO LIKE '%rq\\_{marker}%' AND ID <> CONNECTION_ID()"
        );
        let task = tokio::spawn({
            let (sessions, id) = (sessions.clone(), id.clone());
            async move {
                sessions
                    .explain("test", &id, &sql, ExplainMode::Analyze, true)
                    .await
            }
        });
        let count = async |expected: &str| {
            for _ in 0..50 {
                if query(&sessions, &watcher, &running).await == [[Some(expected.to_owned())]] {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("expected {expected} running statements (close: {close})");
        };
        count("1").await;
        assert!(sessions.cancel_explain("another", &id).is_err());
        if close {
            sessions.close("test", &id).unwrap();
        } else {
            sessions.cancel_explain("test", &id).unwrap();
        }
        count("0").await;
        let error = task.await.unwrap().unwrap_err();
        assert_eq!(error.code, "explain_cancelled");
        assert!(sessions.profile_id("test", &id).is_err());
    }
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_script_splits_by_the_session_escape_mode() {
    let (sessions, id) = mysql_explain_session().await;
    let values = |sets: Vec<(u32, Vec<Vec<Option<String>>>)>| {
        sets.into_iter()
            .flat_map(|(_, rows)| rows.into_iter().flatten().flatten())
            .collect::<Vec<_>>()
    };
    let escaped = r"SELECT 'a\'b'; SELECT 'c\'; d'; SELECT 3;";
    let (_, sets) = run_script(&sessions, &id, escaped).await;
    assert_eq!(values(sets), ["a'b", "c'; d", "3"]);

    query(&sessions, &id, "SET sql_mode = 'NO_BACKSLASH_ESCAPES'").await;
    let (_, sets) = run_script(&sessions, &id, r"SELECT 'a\'; SELECT 'b\'; SELECT 3;").await;
    assert_eq!(values(sets), ["a\\", "b\\", "3"]);
    // The server status is unknown right after an error.
    let (event, _) = run_script(&sessions, &id, "SELECT nope").await;
    assert!(matches!(event, QueryEvent::Finished { error: Some(_), .. }));
    let (_, sets) = run_script(&sessions, &id, r"SELECT 'a\'; SELECT 2;").await;
    assert_eq!(values(sets), ["a\\", "2"]);
    let (event, _) = run_script(&sessions, &id, escaped).await;
    assert!(
        matches!(&event, QueryEvent::Finished { status: RunStatus::Failed, error: Some(error), session_closed: false, .. } if error.code == "mysql_query"),
        "{event:?}"
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_caret_follows_the_session_escape_mode() {
    let (sessions, id) = mysql_explain_session().await;
    let sql = r"SELECT 'it\'s'; SELECT 'that\'s'; SELECT 3;";
    assert_eq!(at(Engine::Mysql, sql, "3"), Err("ambiguous_statement"));
    let resolve = async |sql: &str, needle: &str| {
        let caret = sql.find(needle).unwrap() as u32;
        let selection = TextSelection {
            anchor_utf16: caret,
            focus_utf16: caret,
        };
        sessions
            .resolve_statement("test", &id, sql, selection)
            .await
            .map(|span| sql[span.start_utf16 as usize..span.end_utf16 as usize].to_owned())
            .map_err(|error| error.code)
    };
    assert_eq!(resolve(sql, "3").await.unwrap(), "SELECT 3;");
    assert_eq!(resolve(sql, "that").await.unwrap(), r"SELECT 'that\'s';");
    // Reading the mode must leave the session ready for the query that follows.
    query(&sessions, &id, "SET sql_mode = 'NO_BACKSLASH_ESCAPES'").await;
    let sql = r"SELECT 'a\'; SELECT 'b\'; SELECT 3;";
    assert_eq!(resolve(sql, "b").await.unwrap(), r"SELECT 'b\';");
    assert_eq!(
        query(&sessions, &id, "SELECT 3").await[0][0].as_deref(),
        Some("3")
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_explain_keeps_an_open_transaction() {
    let (sessions, id) = mysql_explain_session().await;
    query(&sessions, &id, "START TRANSACTION").await;
    let plan = sessions
        .explain("test", &id, "SELECT 1", ExplainMode::Plan, false)
        .await
        .unwrap();
    assert_eq!(plan.session_status, SessionStatus::InTransaction);
}

fn mysql_fixture() -> (ConnectionProfile, String) {
    let port: u16 = std::env::var("ROWQUILL_TEST_MYSQL_PORT")
        .expect("use the disposable MySQL fixture")
        .parse()
        .unwrap();
    let ca =
        std::fs::read_to_string(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").expect("fixture CA"))
            .unwrap();
    let profile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "mysql", "label": "MySQL fixture", "host": "localhost", "port": port,
        "database": "rowquill", "user": "rowquill", "tls": { "mode": "verifyFull", "caPem": ca }, "environment": "local", "saveHistory": false
    })).unwrap();
    (
        profile,
        std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").expect("fixture password"),
    )
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_read_only_console_keeps_reads_available_and_blocks_writes() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let writable = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let readonly = sessions
        .open_with_mode("test", &profile, Some(&password), true)
        .await
        .unwrap();
    let table = format!("rq_readonly_{}", Uuid::new_v4().simple());
    query(
        &sessions,
        &writable,
        &format!("CREATE TABLE {table}(n int) ENGINE=InnoDB"),
    )
    .await;
    query(
        &sessions,
        &writable,
        &format!("INSERT INTO {table} VALUES (1)"),
    )
    .await;
    for sql in [
        format!("UPDATE {table} SET n=2 WHERE n=1"),
        "SET SESSION TRANSACTION READ WRITE".into(),
    ] {
        let (result, _) = finish(&sessions, start(&sessions, &readonly, &sql)).await;
        assert!(
            matches!(result, QueryEvent::Finished { status: RunStatus::Failed, error: Some(error), session_closed: false, .. } if error.code == "console_read_only"),
            "{sql}"
        );
    }
    assert_eq!(
        query(&sessions, &readonly, &format!("SELECT n FROM {table}")).await,
        [vec![Some("1".into())]]
    );
    query(&sessions, &writable, &format!("DROP TABLE {table}")).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_activity_uses_visible_sessions_and_reports_lock_coverage() {
    use mysql_async::{Conn, OptsBuilder, SslOpts, prelude::Queryable};

    let (profile, password) = mysql_fixture();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let ca = std::fs::read(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
    let options = OptsBuilder::default()
        .ip_or_hostname(&profile.host)
        .tcp_port(profile.port)
        .db_name(Some(&profile.database))
        .user(Some(&profile.user))
        .pass(Some(&password))
        .prefer_socket(false)
        .ssl_opts(SslOpts::default().with_root_certs(vec![ca.into()]));
    let mut blocker = Conn::new(options.clone()).await.unwrap();
    let mut waiter = Conn::new(options).await.unwrap();
    let blocker_id = blocker
        .query_first::<u64, _>("SELECT CONNECTION_ID()")
        .await
        .unwrap()
        .unwrap()
        .to_string();
    let waiter_id = waiter
        .query_first::<u64, _>("SELECT CONNECTION_ID()")
        .await
        .unwrap()
        .unwrap()
        .to_string();
    let initial = monitor::inspect(&profile, credentials).await.unwrap();
    assert!(initial.sessions.iter().any(|row| row.id == blocker_id));
    assert!(initial.sessions.iter().any(|row| row.id == waiter_id));
    if std::env::var("ROWQUILL_TEST_MYSQL_LOCKS").as_deref() != Ok("1") {
        assert!(matches!(initial.lock_coverage, LockCoverage::ActivityOnly));
        return;
    }
    assert!(matches!(initial.lock_coverage, LockCoverage::InnoDb));
    let table = format!("rq_m5_lock_{}", uuid::Uuid::new_v4().simple());
    blocker
        .query_drop(format!(
            "CREATE TABLE {table}(id INT PRIMARY KEY, score INT) ENGINE=InnoDB"
        ))
        .await
        .unwrap();
    blocker
        .query_drop(format!("INSERT INTO {table} VALUES(1, 1)"))
        .await
        .unwrap();

    let mut observed = Vec::new();
    for visible in [true, false] {
        if !visible {
            blocker.query_drop("USE information_schema").await.unwrap();
        }
        blocker.query_drop("START TRANSACTION").await.unwrap();
        blocker
            .query_drop(format!("UPDATE rowquill.{table} SET score=2 WHERE id=1"))
            .await
            .unwrap();
        let statement = format!("UPDATE {table} SET score=3 WHERE id=1");
        let waiting = tokio::spawn(async move {
            waiter.query_drop(statement).await.unwrap();
            waiter
        });
        observed.push(
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let report = monitor::inspect(&profile, credentials).await.unwrap();
                    assert_eq!(
                        report.sessions.iter().any(|row| row.id == blocker_id),
                        visible
                    );
                    if report.sessions.iter().any(|row| {
                        row.id == waiter_id
                            && row.wait_type.as_deref() == Some("Lock")
                            && row.blockers.contains(&blocker_id) == visible
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
            })
            .await
            .is_ok(),
        );
        blocker.query_drop("ROLLBACK").await.unwrap();
        waiter = waiting.await.unwrap();
    }
    waiter
        .query_drop(format!("DROP TABLE {table}"))
        .await
        .unwrap();
    assert_eq!(
        observed,
        [true, true],
        "the waiter needs to remain visible with either a visible or hidden blocker"
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_connection_metadata_browse_decode_and_cancel() {
    let (profile, password) = mysql_fixture();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let test = driver::test(&profile, credentials).await.unwrap();
    assert_eq!(test.database, "rowquill");
    let mut wrong_host = profile.clone();
    wrong_host.host = "127.0.0.1".into();
    assert_eq!(
        driver::test(&wrong_host, credentials)
            .await
            .err()
            .unwrap()
            .code,
        "tls"
    );
    let mut untrusted = profile.clone();
    untrusted.tls = Default::default();
    assert_eq!(
        driver::test(&untrusted, credentials)
            .await
            .err()
            .unwrap()
            .code,
        "tls"
    );

    let sessions = Arc::new(Sessions::default());
    let console = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let other = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    query(&sessions, &console, "DROP TABLE IF EXISTS `m2``records`").await;
    query(&sessions, &console, "CREATE TABLE `m2``records` (id BIGINT UNSIGNED PRIMARY KEY, note VARCHAR(60), amount DECIMAL(24,4), payload VARBINARY(10), logged DATETIME(3))").await;
    expect_catalog_completion(
        &profile,
        credentials,
        "SELECT r.no| FROM `m2``records` r",
        "`note`",
    )
    .await;
    query(&sessions, &console, "INSERT INTO `m2``records` VALUES (18446744073709551614, 'Sài Gòn', NULL, NULL, '2026-01-01 08:00:00.123'), (18446744073709551615, '', 12345678901234567890.0010, X'00FF', NULL)").await;
    let (rejected, _) = finish(
        &sessions,
        start(&sessions, &console, "SELECT 1; DELETE FROM `m2``records`;"),
    )
    .await;
    assert!(matches!(
        rejected,
        QueryEvent::Finished {
            status: RunStatus::Failed,
            ..
        }
    ));
    assert_eq!(
        query(
            &sessions,
            &console,
            "SELECT id, note, amount, payload FROM `m2``records` ORDER BY id DESC"
        )
        .await,
        vec![
            vec![
                Some("18446744073709551615".into()),
                Some("".into()),
                Some("12345678901234567890.0010".into()),
                Some("0x00ff".into())
            ],
            vec![
                Some("18446744073709551614".into()),
                Some("Sài Gòn".into()),
                None,
                None
            ],
        ]
    );
    assert_eq!(
        binary_cells(&sessions, &console, "SELECT '0x00ff', X'00FF', b'1', 7").await,
        [serde_json::json!([[0, 1], [0, 2]])]
    );

    let catalog = Catalog::default();
    let root = ObjectRef::database(&profile);
    let schemas = catalog
        .list_children_with_credentials(&profile, credentials, root, false)
        .await
        .unwrap();
    let tables = catalog
        .list_children_with_credentials(&profile, credentials, schemas.objects[0].clone(), false)
        .await
        .unwrap();
    let object = tables
        .objects
        .into_iter()
        .find(|entry| entry.kind == ObjectKind::Table && entry.name == "m2`records")
        .unwrap();
    let columns = catalog
        .list_children_with_credentials(&profile, credentials, object.clone(), false)
        .await
        .unwrap();
    assert_eq!(columns.objects.len(), 5);
    assert!(
        catalog
            .preview_sql(&profile, &object)
            .unwrap()
            .contains("`rowquill`.`m2``records`")
    );
    assert!(
        driver::details(&profile, credentials, &object)
            .await
            .unwrap()
            .ddl
            .contains("CREATE TABLE")
    );
    let mut request = TableBrowseRequest {
        object,
        cursor: None,
        page_size: 1,
        column_rules: vec![],
        filters: Vec::new(),
        sort: vec![Sort {
            column: "id".into(),
            descending: true,
        }],
    };
    let page = driver::browse(&profile, credentials, &request)
        .await
        .unwrap();
    assert_eq!(page.next_cursor, Some(1));
    assert!(page.editable);
    request.filters.push(Filter {
        column: "id".into(),
        value: Some("18446744073709551614".into()),
    });
    let filtered = driver::browse(&profile, credentials, &request)
        .await
        .unwrap();
    assert_eq!(filtered.rows[0].cells[1].as_deref(), Some("Sài Gòn"));
    assert_eq!(filtered.next_cursor, None);
    request.filters[0] = Filter {
        column: "logged".into(),
        value: filtered.rows[0].cells[4].clone(),
    };
    assert_eq!(
        driver::browse(&profile, credentials, &request)
            .await
            .unwrap()
            .rows
            .len(),
        1
    );

    query(&sessions, &console, "SET SESSION sql_mode = ''").await;
    let same_sql = "SELECT \"note\" FROM `m2``records` WHERE id=18446744073709551614";
    assert_eq!(
        query(&sessions, &console, same_sql).await[0][0].as_deref(),
        Some("note")
    );
    query(&sessions, &console, "SET SESSION sql_mode = 'ANSI_QUOTES'").await;
    assert_eq!(
        query(&sessions, &console, same_sql).await[0][0].as_deref(),
        Some("Sài Gòn")
    );

    let id = query(&sessions, &console, "SELECT CONNECTION_ID()").await[0][0]
        .clone()
        .unwrap();
    let slow = start(
        &sessions,
        &console,
        "SELECT id FROM `m2``records` WHERE SLEEP(25) = 0",
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        let sql = format!("SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID = {id} AND INFO LIKE '%SLEEP(25)%'");
        while query(&sessions, &other, &sql).await[0][0].as_deref() != Some("1") {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("observe the running MySQL query before cancelling it");
    sessions.cancel("test", &slow.id).unwrap();
    let (outcome, _) = finish(&sessions, slow).await;
    assert!(
        matches!(
            outcome,
            QueryEvent::Finished {
                status: RunStatus::Cancelled,
                session_closed: true,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(
        query(&sessions, &other, "SELECT 19").await,
        vec![vec![Some("19".into())]]
    );
    let local = tempfile::tempdir().unwrap();
    let file = local.path().join("same-workspace.sqlite");
    rusqlite::Connection::open(&file).unwrap();
    let sqlite: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "same-workspace.sqlite",
        "sqlitePath": file, "environment": "local", "saveHistory": false
    })).unwrap();
    let sqlite_console = sessions.open("test", &sqlite, None).await.unwrap();
    let (mysql, sqlite) = tokio::join!(
        query(&sessions, &other, "SELECT 31"),
        query(&sessions, &sqlite_console, "SELECT 32")
    );
    assert_eq!(mysql[0][0].as_deref(), Some("31"));
    assert_eq!(sqlite[0][0].as_deref(), Some("32"));
    query(&sessions, &other, "DROP TABLE `m2``records`").await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_browse_stops_on_the_server() {
    let (profile, password) = mysql_fixture();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let sessions = Arc::new(Sessions::default());
    let console = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let view = format!("rq_slow_{}", Uuid::new_v4().simple());
    query(
        &sessions,
        &console,
        &format!("CREATE VIEW {view} AS SELECT 1 AS id, SLEEP(60) AS wait"),
    )
    .await;
    let request = TableBrowseRequest {
        object: ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some(profile.database.clone()),
            kind: ObjectKind::View,
            name: view.clone(),
            relation: None,
            data_type: None,
        },
        cursor: None,
        page_size: 1,
        column_rules: vec![],
        filters: Vec::new(),
        sort: Vec::new(),
    };
    // Only the end matters: an interrupted SLEEP may return a value instead of an error.
    let finished = tokio::time::timeout(
        Duration::from_secs(18),
        driver::browse(&profile, credentials, &request),
    )
    .await
    .is_ok();
    let running = query(
        &sessions,
        &console,
        &format!("SELECT ID FROM information_schema.PROCESSLIST WHERE ID <> CONNECTION_ID() AND INFO LIKE '%{view}%'"),
    )
    .await;
    // Clean up before asserting; a leftover query would hold the view's metadata lock.
    for row in &running {
        let id = row[0].as_deref().unwrap();
        query(&sessions, &console, &format!("KILL {id}")).await;
    }
    query(&sessions, &console, &format!("DROP VIEW {view}")).await;
    assert!(finished, "browse outlived the server limit");
    assert!(running.is_empty(), "{running:?}");
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_session_reports_transaction_state() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let table = format!("tx_state_{}", Uuid::new_v4().simple());
    let create = format!("CREATE TABLE {table}(id INT PRIMARY KEY) ENGINE=InnoDB");
    query(&sessions, &session, &create).await;

    query(&sessions, &session, "SELECT 1").await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::Idle
    );
    query(&sessions, &session, "SET autocommit = 0").await;
    query(
        &sessions,
        &session,
        &format!("INSERT INTO {table} VALUES (1)"),
    )
    .await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::InTransaction
    );
    query(&sessions, &session, &format!("SELECT id FROM {table}")).await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::InTransaction
    );
    finish(
        &sessions,
        start(&sessions, &session, "SELECT missing_column"),
    )
    .await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::InTransaction
    );
    query(&sessions, &session, "COMMIT").await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::Idle
    );
    let (begin, _) = finish(&sessions, start(&sessions, &session, "START TRANSACTION")).await;
    assert!(
        matches!(
            begin,
            QueryEvent::Finished {
                status: RunStatus::Succeeded,
                ..
            }
        ),
        "{begin:?}"
    );
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::InTransaction
    );
    query(&sessions, &session, &format!("DROP TABLE {table}")).await;
}

fn sqlite_or_mysql_object(profile: &ConnectionProfile, schema: &str, name: &str) -> ObjectRef {
    ObjectRef {
        connection_id: profile.id.clone(),
        database: profile.database.clone(),
        schema: Some(schema.into()),
        kind: ObjectKind::Table,
        name: name.into(),
        relation: None,
        data_type: None,
    }
}

fn sqlite_grid(sql: &str) -> (tempfile::TempDir, ConnectionProfile, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("grid.sqlite");
    let profile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "grid.sqlite",
        "sqlitePath": file, "environment": "local", "saveHistory": false
    })).unwrap();
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(sql).unwrap();
    (dir, profile, conn)
}

fn grid_credentials(password: Option<&str>) -> ConnectCredentials<'_> {
    ConnectCredentials {
        database: password,
        ..Default::default()
    }
}

async fn grid_page(profile: &ConnectionProfile, password: Option<&str>, name: &str) -> TablePage {
    let schema = if profile.engine == Engine::Sqlite {
        "main"
    } else {
        &profile.database
    };
    driver::browse(
        profile,
        grid_credentials(password),
        &TableBrowseRequest {
            object: sqlite_or_mysql_object(profile, schema, name),
            cursor: None,
            page_size: 10,
            column_rules: vec![],
            filters: vec![],
            sort: vec![],
        },
    )
    .await
    .unwrap()
}

fn grid_update(page: &TablePage, row: usize, column: &str, value: &str) -> EditOperation {
    EditOperation::Update {
        identity: page.rows[row].identity.clone().unwrap(),
        values: [(column.to_owned(), Some(value.to_owned()))].into(),
    }
}

async fn grid_edit(
    profile: &ConnectionProfile,
    password: Option<&str>,
    page: &TablePage,
    operations: Vec<EditOperation>,
) -> EditReport {
    driver::apply_edits(
        profile,
        grid_credentials(password),
        &EditBatch {
            table: page.table.clone(),
            operations,
        },
    )
    .await
    .unwrap()
}

fn grid_changes(page: &TablePage) -> Vec<EditOperation> {
    vec![
        grid_update(page, 0, "name", "Hà Nội"),
        EditOperation::Delete {
            identity: page.rows[1].identity.clone().unwrap(),
        },
        EditOperation::Insert {
            values: [("name".into(), Some("new".into()))].into(),
        },
    ]
}

#[tokio::test]
async fn sqlite_grid_edits_commit_together() {
    let (_dir, profile, _) = sqlite_grid(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT NOT NULL, n INT, g AS (upper(name)), b BLOB, loose, a ANY);
         INSERT INTO t(name,b) VALUES ('one',X'FF'), ('two',NULL);"
    );
    let page = grid_page(&profile, None, "t").await;
    assert!(page.editable && page.can_insert && page.can_update && page.can_delete);
    assert!(page.table.columns[0].has_default);
    assert!(page.table.columns[3..].iter().all(|c| !c.editable));
    let report = grid_edit(&profile, None, &page, grid_changes(&page)).await;
    assert_eq!(report.status, EditStatus::Committed, "{report:?}");
    let after = grid_page(&profile, None, "t").await;
    assert_eq!(after.rows.len(), 2);
    assert_eq!(after.rows[0].cells[1].as_deref(), Some("Hà Nội"));
    assert_eq!(after.rows[0].cells[4].as_deref(), Some("0xff"));
    assert_eq!(after.rows[1].cells[1].as_deref(), Some("new"));
}

#[tokio::test]
async fn sqlite_grid_never_replaces_another_row_on_a_unique_conflict() {
    let (_dir, profile, _) = sqlite_grid(
        "CREATE TABLE t(name TEXT UNIQUE ON CONFLICT REPLACE);
         INSERT INTO t VALUES ('one'), ('two');",
    );
    let page = grid_page(&profile, None, "t").await;
    for operation in [
        grid_update(&page, 1, "name", "one"),
        EditOperation::Insert {
            values: [("name".into(), Some("one".into()))].into(),
        },
    ] {
        let report = grid_edit(&profile, None, &page, vec![operation]).await;
        assert_eq!(report.status, EditStatus::Failed);
        let after = grid_page(&profile, None, "t").await;
        assert_eq!(after.rows.len(), 2);
        for (old, new) in page.rows.iter().zip(after.rows) {
            assert_eq!(old.cells, new.cells);
            assert_eq!(
                old.identity.as_ref().unwrap().original_pk,
                new.identity.unwrap().original_pk
            );
        }
    }
}

#[tokio::test]
async fn sqlite_grid_refuses_a_row_changed_after_loading() {
    let (_dir, profile, conn) = sqlite_grid(
        "CREATE TABLE t(name TEXT, n INT, b BLOB);
         INSERT INTO t VALUES ('one',1,NULL), ('two',2,zeroblob(65537));",
    );
    for sql in [
        "UPDATE t SET n = 3 WHERE rowid = 2",
        "UPDATE t SET b = CAST(zeroblob(65536) || X'01' AS BLOB) WHERE rowid = 2",
        "ALTER TABLE t ADD COLUMN note TEXT",
    ] {
        let page = grid_page(&profile, None, "t").await;
        conn.execute_batch(sql).unwrap();
        let changes = vec![
            grid_update(&page, 0, "name", "a"),
            grid_update(&page, 1, "name", "b"),
        ];
        let report = grid_edit(&profile, None, &page, changes).await;
        assert_eq!(report.status, EditStatus::Conflict, "{report:?}");
        assert_eq!(
            report.operation_index,
            sql.starts_with("UPDATE").then_some(1)
        );
        assert_eq!(
            grid_page(&profile, None, "t").await.rows[0].cells[0].as_deref(),
            Some("one")
        );
    }
}

#[tokio::test]
async fn sqlite_grid_uses_the_real_row_id() {
    let (_dir, profile, _) = sqlite_grid(
        "CREATE TABLE t(rowid TEXT, v TEXT); INSERT INTO t VALUES ('2','first'), ('1',X'4142');",
    );
    let page = grid_page(&profile, None, "t").await;
    let report = grid_edit(
        &profile,
        None,
        &page,
        vec![grid_update(&page, 0, "v", "ok")],
    )
    .await;
    assert_eq!(report.status, EditStatus::Committed);
    let report = grid_edit(
        &profile,
        None,
        &page,
        vec![grid_update(&page, 1, "v", "blocked")],
    )
    .await;
    assert_eq!(report.status, EditStatus::Failed);
    let after = grid_page(&profile, None, "t").await;
    assert_eq!(after.rows[0].cells[1].as_deref(), Some("ok"));
    assert_eq!(after.rows[1].binary, [1]);
}

#[tokio::test]
async fn sqlite_grid_keeps_numbers_numeric() {
    let (_dir, profile, conn) = sqlite_grid("CREATE TABLE t(n INT); INSERT INTO t DEFAULT VALUES;");
    let page = grid_page(&profile, None, "t").await;
    for value in ["abc", "NaN", "1e999"] {
        let report = grid_edit(
            &profile,
            None,
            &page,
            vec![grid_update(&page, 0, "n", value)],
        )
        .await;
        assert_eq!(report.status, EditStatus::Failed);
        assert_eq!(report.error.unwrap().code, "edit_value");
    }
    let report = grid_edit(
        &profile,
        None,
        &page,
        vec![
            grid_update(&page, 0, "n", "42"),
            EditOperation::Insert {
                values: Default::default(),
            },
        ],
    )
    .await;
    assert_eq!(report.status, EditStatus::Committed);
    assert_eq!(
        conn.query_row("SELECT group_concat(typeof(n)) FROM t", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "integer,null"
    );
}

#[tokio::test]
async fn sqlite_grid_explains_why_a_table_is_read_only() {
    let (_dir, mut profile, _) = sqlite_grid(
        "CREATE TABLE t(n TEXT); CREATE VIEW v AS SELECT * FROM t;
         CREATE TABLE w(n TEXT PRIMARY KEY) WITHOUT ROWID; CREATE VIRTUAL TABLE f USING fts5(n);",
    );
    for name in ["v", "w", "f", "file", "grid"] {
        profile.sqlite_read_only = name == "file";
        profile.grid_read_only = name == "grid";
        let table = if name.len() == 1 { name } else { "t" };
        let page = grid_page(&profile, None, table).await;
        assert!(!page.editable && page.read_only_reason.is_some());
        let report = grid_edit(
            &profile,
            None,
            &page,
            vec![EditOperation::Insert {
                values: Default::default(),
            }],
        )
        .await;
        assert_eq!(report.status, EditStatus::Failed);
        assert_eq!(report.error.unwrap().code, "grid_read_only");
    }
}

#[tokio::test]
async fn sqlite_grid_detects_another_file() {
    let (dir, mut profile, _) =
        sqlite_grid("CREATE TABLE t(n TEXT); INSERT INTO t VALUES ('original');");
    let page = grid_page(&profile, None, "t").await;
    let copy = dir.path().join("copy.sqlite");
    std::fs::copy(profile.sqlite_path.as_ref().unwrap(), &copy).unwrap();
    profile.sqlite_path = Some(copy.to_str().unwrap().to_owned());
    let report = grid_edit(
        &profile,
        None,
        &page,
        vec![grid_update(&page, 0, "n", "changed")],
    )
    .await;
    assert_eq!(report.status, EditStatus::Conflict);
    assert_eq!(
        grid_page(&profile, None, "t").await.rows[0].cells[0].as_deref(),
        Some("original")
    );
}

struct MysqlGrid {
    profile: ConnectionProfile,
    password: String,
    sessions: Arc<Sessions>,
    console: String,
}

impl MysqlGrid {
    async fn new() -> Self {
        let (profile, password) = mysql_fixture();
        let sessions = Arc::new(Sessions::default());
        let console = sessions
            .open("test", &profile, Some(&password))
            .await
            .unwrap();
        Self {
            profile,
            password,
            sessions,
            console,
        }
    }

    async fn sql(&self, sql: &str) {
        query(&self.sessions, &self.console, sql).await;
    }

    async fn table(&self, name: &str, columns: &str, seed: &str) -> TablePage {
        self.sql(&format!("DROP TABLE IF EXISTS {name}")).await;
        self.sql(&format!("CREATE TABLE {name} {columns}")).await;
        if !seed.is_empty() {
            self.sql(&format!("INSERT INTO {name} {seed}")).await;
        }
        self.page(name).await
    }

    async fn page(&self, name: &str) -> TablePage {
        grid_page(&self.profile, Some(&self.password), name).await
    }

    async fn edit(&self, page: &TablePage, operations: Vec<EditOperation>) -> EditReport {
        grid_edit(&self.profile, Some(&self.password), page, operations).await
    }
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_edits_commit_together() {
    let db = MysqlGrid::new().await;
    let page = db.table("grid_batch",
        "(id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(32), s INT AS (length(name)) STORED,
          v INT AS (length(name)) VIRTUAL, b BLOB, flag BIT, ts TIMESTAMP DEFAULT CURRENT_TIMESTAMP)",
        "(name) VALUES ('one'),('two')").await;
    assert!(page.editable && page.can_insert && page.can_update && page.can_delete);
    assert!(page.table.columns[0].has_default);
    assert!(page.table.columns[2..6].iter().all(|c| !c.editable));
    assert!(page.table.columns[6].editable && page.table.columns[6].has_default);
    let report = db.edit(&page, grid_changes(&page)).await;
    assert_eq!(report.status, EditStatus::Committed, "{report:?}");
    let after = db.page("grid_batch").await;
    assert_eq!(after.rows.len(), 2);
    assert_eq!(after.rows[0].cells[1].as_deref(), Some("Hà Nội"));
    assert_eq!(after.rows[1].cells[1].as_deref(), Some("new"));

    let binary = db
        .table(
            "grid_binary",
            "(id BINARY(16) PRIMARY KEY, name VARCHAR(32))",
            "VALUES (X'00ff','old')",
        )
        .await;
    assert!(!binary.table.columns[0].editable);
    let report = db
        .edit(&binary, vec![grid_update(&binary, 0, "name", "ok")])
        .await;
    assert_eq!(report.status, EditStatus::Committed, "{report:?}");
    assert_eq!(
        db.page("grid_binary").await.rows[0].cells[1].as_deref(),
        Some("ok")
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_edits_the_exact_bigint_row() {
    let db = MysqlGrid::new().await;
    for (kind, seed) in [
        (
            "BIGINT",
            "VALUES (9007199254740992,'first'),(9007199254740993,'second')",
        ),
        (
            "BIGINT UNSIGNED",
            "VALUES (18446744073709551614,'first'),(18446744073709551615,'second')",
        ),
    ] {
        let page = db
            .table(
                "grid_big",
                &format!("(id {kind} PRIMARY KEY, name VARCHAR(32))"),
                seed,
            )
            .await;
        let report = db
            .edit(&page, vec![grid_update(&page, 1, "name", "ok")])
            .await;
        assert_eq!(report.status, EditStatus::Committed, "{report:?}");
        let after = db.page("grid_big").await;
        assert_eq!(after.rows[0].cells[1].as_deref(), Some("first"));
        assert_eq!(after.rows[1].cells[1].as_deref(), Some("ok"));
    }
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_filters_match_exactly_what_the_grid_shows() {
    let grid = MysqlGrid::new().await;
    grid.table(
        "rq_filter",
        "(id BIGINT UNSIGNED PRIMARY KEY, n INT, z INT(5) ZEROFILL, l VARCHAR(9) CHARACTER SET latin1, c CHAR(5), KEY(l))",
        "VALUES (1, -5, 42, 'Ab', 'x'), (18446744073709551615, 2147483647, 7, 'aB', 'é')",
    )
    .await;
    for (column, value, expected) in [
        ("id", "18446744073709551615", 1),
        ("id", "18446744073709551616", 0),
        ("id", "01", 0),
        ("id", "-1", 0),
        ("n", "-5", 1),
        ("n", "9999999999", 0),
        ("n", "5 or 1=1", 0),
        ("z", "00042", 1),
        ("z", "42", 0),
        ("l", "Ab", 1),
        ("l", "AB", 0),
        // latin1 has no emoji, and that must be a mismatch and not an error.
        ("l", "😀", 0),
        ("c", "é", 1),
        ("c", "x", 1),
        ("c", "x ", 0),
    ] {
        let page = driver::browse(
            &grid.profile,
            grid_credentials(Some(&grid.password)),
            &TableBrowseRequest {
                object: sqlite_or_mysql_object(&grid.profile, &grid.profile.database, "rq_filter"),
                cursor: None,
                page_size: 10,
                column_rules: vec![],
                filters: vec![Filter {
                    column: column.into(),
                    value: Some(value.into()),
                }],
                sort: vec![],
            },
        )
        .await
        .unwrap();
        assert_eq!(page.rows.len(), expected, "{column} = {value}");
    }
    grid.sql("DROP TABLE rq_filter").await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_accepts_an_unchanged_value() {
    let db = MysqlGrid::new().await;
    let page = db
        .table(
            "grid_noop",
            "(id INT PRIMARY KEY, name VARCHAR(32))",
            "VALUES (1,'same')",
        )
        .await;
    let report = db
        .edit(&page, vec![grid_update(&page, 0, "name", "same")])
        .await;
    assert_eq!(report.status, EditStatus::Committed, "{report:?}");
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_refuses_a_row_changed_after_loading() {
    let db = MysqlGrid::new().await;
    let page = db
        .table(
            "grid_conflict",
            "(id INT PRIMARY KEY, name VARCHAR(32), n INT)",
            "VALUES (1,'one',1),(2,'two',2)",
        )
        .await;
    db.sql("UPDATE grid_conflict SET n = 4 WHERE id = 2").await;
    let report = db.edit(&page, grid_changes(&page)).await;
    assert_eq!(report.status, EditStatus::Conflict, "{report:?}");
    assert_eq!(report.operation_index, Some(1));
    assert_eq!(
        db.page("grid_conflict").await.rows[0].cells[1].as_deref(),
        Some("one")
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_reports_a_locked_row() {
    let db = MysqlGrid::new().await;
    let page = db
        .table(
            "grid_lock",
            "(id INT PRIMARY KEY, name VARCHAR(32))",
            "VALUES (1,'old')",
        )
        .await;
    db.sql("START TRANSACTION").await;
    db.sql("SELECT id FROM grid_lock FOR UPDATE").await;
    let report = tokio::time::timeout(
        Duration::from_secs(10),
        db.edit(&page, vec![grid_update(&page, 0, "name", "wrong")]),
    )
    .await
    .unwrap();
    db.sql("ROLLBACK").await;
    assert_eq!(report.status, EditStatus::Failed, "{report:?}");
    assert_eq!(report.operation_index, Some(0));
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_blocks_schema_changes_until_commit() {
    let db = MysqlGrid::new().await;
    let page = db
        .table(
            "grid_schema",
            "(id INT PRIMARY KEY, name VARCHAR(32))",
            "VALUES (1,'old')",
        )
        .await;
    db.sql("ALTER TABLE grid_schema ADD COLUMN n INT").await;
    let report = db
        .edit(
            &page,
            vec![EditOperation::Insert {
                values: [("id".into(), Some("2".into()))].into(),
            }],
        )
        .await;
    assert_eq!(report.status, EditStatus::Conflict, "{report:?}");
    assert_eq!(report.operation_index, None);
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_rejects_values_that_do_not_fit() {
    let db = MysqlGrid::new().await;
    let page = db
        .table(
            "grid_strict",
            "(id INT PRIMARY KEY, kind ENUM('a','b'), stamp DATETIME)",
            "VALUES (1,'a','2026-01-01 09:00:00')",
        )
        .await;
    for (column, value) in [("kind", "c"), ("stamp", "yesterday")] {
        let report = db
            .edit(&page, vec![grid_update(&page, 0, column, value)])
            .await;
        assert_eq!(report.status, EditStatus::Failed, "{report:?}");
        assert_eq!(
            db.page("grid_strict").await.rows[0].cells,
            page.rows[0].cells
        );
    }
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_grid_explains_why_a_table_is_read_only() {
    let db = MysqlGrid::new().await;
    for definition in [
        "(id INT PRIMARY KEY) ENGINE=MyISAM",
        "(id INT)",
        "(id INT UNIQUE NOT NULL)",
        "(id DECIMAL(18,2) PRIMARY KEY)",
    ] {
        let page = db.table("grid_readonly", definition, "").await;
        assert!(
            !page.editable && page.read_only_reason.is_some(),
            "{definition}"
        );
    }
    db.sql("CREATE OR REPLACE VIEW grid_view AS SELECT id FROM grid_readonly")
        .await;
    let page = db.page("grid_view").await;
    assert!(!page.editable && page.read_only_reason.is_some());
}

// Every page of a ten-row browse, in order.
async fn all_rows(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: ObjectRef,
    sort: &str,
) -> Result<Vec<Vec<Option<String>>>, rowquill::error::AppError> {
    let mut request = TableBrowseRequest {
        object,
        cursor: None,
        page_size: 10,
        column_rules: vec![],
        filters: Vec::new(),
        sort: vec![Sort {
            column: sort.into(),
            descending: false,
        }],
    };
    let mut rows = Vec::new();
    loop {
        let page = driver::browse(profile, credentials, &request).await?;
        rows.extend(page.rows.into_iter().map(|row| row.cells));
        request.cursor = page.next_cursor;
        if request.cursor.is_none() {
            return Ok(rows);
        }
    }
}

#[tokio::test]
async fn sqlite_row_id_avoids_shadowed_names() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("paging.sqlite");
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "paging.sqlite",
        "sqlitePath": file, "environment": "local", "saveHistory": false
    })).unwrap();
    let fixture = rusqlite::Connection::open(&file).unwrap();
    // Scan order is made to differ from the expected order: the index holds `shadowed` by descending note,
    // and `source` and `search` are filled from the last note to the first.
    fixture
        .execute_batch(
            "CREATE TABLE shadowed (rowid TEXT, note TEXT);
             CREATE INDEX shadowed_order ON shadowed (rowid, note DESC);
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i + 1 FROM n WHERE i < 25)
             INSERT INTO shadowed SELECT 'same', printf('note %02d', i) FROM n;
             CREATE TABLE source (note TEXT);
             INSERT INTO source SELECT note FROM shadowed ORDER BY note DESC;
             CREATE TABLE keyed (id TEXT PRIMARY KEY, note TEXT) WITHOUT ROWID;
             INSERT INTO keyed SELECT note, 'same' FROM source;
             CREATE VIEW computed AS SELECT 1 + 1, note FROM source;
             CREATE VIRTUAL TABLE search USING fts5(kind, note);
             INSERT INTO search SELECT 'same', note FROM source;",
        )
        .unwrap();
    drop(fixture);
    let expected: Vec<_> = (1..=25).map(|i| Some(format!("note {i:02}"))).collect();
    let mut wrong = Vec::new();
    // `keyed` has its key in the old order too: it only checks that WITHOUT ROWID browses.
    for (name, sort, note) in [
        ("shadowed", "rowid", 1),
        ("keyed", "note", 0),
        ("computed", "1 + 1", 1),
        ("search", "kind", 1),
    ] {
        let mut object = sqlite_or_mysql_object(&profile, "main", name);
        if name == "computed" {
            object.kind = ObjectKind::View;
        }
        let rows = all_rows(&profile, Default::default(), object, sort)
            .await
            .unwrap();
        let notes: Vec<_> = rows.into_iter().map(|mut row| row.remove(note)).collect();
        if notes != expected {
            wrong.push((name, notes));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_paging_is_stable_without_a_key() {
    let (profile, password) = mysql_fixture();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let sessions = Arc::new(Sessions::default());
    let console = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let suffix = Uuid::new_v4().simple();
    let table = format!("rq_paging_{suffix}");
    let view = format!("rq_paging_view_{suffix}");
    let shapes = format!("rq_paging_shapes_{suffix}");
    query(
        &sessions,
        &console,
        &format!("CREATE TABLE {table} (grp VARCHAR(10), note VARCHAR(20), doc JSON, place POINT)"),
    )
    .await;
    // Notes differ only by case, which the column collation treats as equal. Rows go in from last to first.
    query(
        &sessions,
        &console,
        &format!("INSERT INTO {table} WITH RECURSIVE n(i) AS (SELECT 24 UNION ALL SELECT i - 1 FROM n WHERE i > 0) SELECT 'same', IF(i % 2, 'a', 'A'), JSON_OBJECT('i', 100 + i), POINT(i DIV 5, 0) FROM n"),
    )
    .await;
    query(
        &sessions,
        &console,
        &format!("CREATE VIEW {view} AS SELECT 'same' AS kind, CONCAT(note, doc) AS label, place FROM {table}"),
    )
    .await;
    // Nothing here has a text form, so every tie-breaker is a bare column.
    // Geometry has no order to assert: this only checks that the view browses.
    query(
        &sessions,
        &console,
        &format!("CREATE VIEW {shapes} AS SELECT place, ST_Buffer(place, 1) AS area FROM {table}"),
    )
    .await;
    let object = |name: &str| sqlite_or_mysql_object(&profile, &profile.database, name);
    let rows = all_rows(&profile, credentials, object(&table), "grp").await;
    let mut view_object = object(&view);
    view_object.kind = ObjectKind::View;
    let viewed = all_rows(&profile, credentials, view_object, "kind").await;
    let mut shapes_object = object(&shapes);
    shapes_object.kind = ObjectKind::View;
    let shaped = all_rows(&profile, credentials, shapes_object, "place").await;
    // Clean up before asserting.
    query(&sessions, &console, &format!("DROP VIEW {view}, {shapes}")).await;
    query(&sessions, &console, &format!("DROP TABLE {table}")).await;
    // Byte order: every 'A' row before every 'a' row, then by the document.
    let order: Vec<_> = (0..25).step_by(2).chain((1..25).step_by(2)).collect();
    let note = |i: i32| if i % 2 == 0 { "A" } else { "a" };
    let doc = |i: i32| format!(r#"{{"i": {}}}"#, 100 + i);
    let cells = |rows: Vec<Vec<Option<String>>>, column: usize| -> Vec<String> {
        rows.into_iter()
            .map(|mut row| row.remove(column).unwrap())
            .collect()
    };
    assert_eq!(
        (cells(rows.unwrap(), 2), cells(viewed.unwrap(), 1)),
        (
            order.iter().map(|&i| doc(i)).collect(),
            order
                .iter()
                .map(|&i| note(i).to_string() + &doc(i))
                .collect()
        )
    );
    assert_eq!(shaped.unwrap().len(), 25);
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_pages_a_wide_table_without_a_key() {
    let (profile, password) = mysql_fixture();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let sessions = Arc::new(Sessions::default());
    let console = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let table = format!("rq_wide_{}", Uuid::new_v4().simple());
    let columns: Vec<_> = (0..30).map(|index| format!("c{index}")).collect();
    query(
        &sessions,
        &console,
        &format!("CREATE TABLE {table} ({} TEXT)", columns.join(" TEXT, ")),
    )
    .await;
    // Sorting every column of these rows needs more than MySQL's default sort buffer.
    query(
        &sessions,
        &console,
        &format!("INSERT INTO {table} WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 24) SELECT i{} FROM n", ", REPEAT('a', 2000)".repeat(29)),
    )
    .await;
    let object = sqlite_or_mysql_object(&profile, &profile.database, &table);
    let rows = all_rows(&profile, credentials, object, "c1").await;
    query(&sessions, &console, &format!("DROP TABLE {table}")).await;
    assert_eq!(rows.unwrap().len(), 25);
}

#[tokio::test]
async fn sqlite_uses_existing_files_and_supports_catalog_query_preview_and_interrupt() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("dữ liệu.sqlite");
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "Local SQLite", "database": "dữ liệu.sqlite",
        "sqlitePath": file, "environment": "local", "saveHistory": false
    })).unwrap();
    assert!(driver::test(&profile, Default::default()).await.is_err());
    assert!(!file.exists());
    let fixture = rusqlite::Connection::open(&file).unwrap();
    fixture.execute_batch("CREATE TABLE [m2;records] (id INTEGER PRIMARY KEY, note TEXT, payload BLOB, score REAL DEFAULT 1.0); INSERT INTO [m2;records] (id,note,payload) VALUES (9223372036854775807, 'Đà Nẵng', X'00FF'), (9223372036854775806, '', NULL)").unwrap();
    drop(fixture);
    expect_catalog_completion(
        &profile,
        Default::default(),
        "SELECT r.no| FROM [m2;records] r",
        "\"note\"",
    )
    .await;

    assert_eq!(
        driver::test(&profile, Default::default())
            .await
            .unwrap()
            .database,
        "dữ liệu.sqlite"
    );
    let catalog = Catalog::default();
    let root = catalog
        .list_children(&profile, None, ObjectRef::database(&profile), false)
        .await
        .unwrap();
    let tables = catalog
        .list_children(&profile, None, root.objects[0].clone(), false)
        .await
        .unwrap();
    let object = tables
        .objects
        .into_iter()
        .find(|item| item.name == "m2;records")
        .unwrap();
    assert_eq!(
        catalog
            .list_children(&profile, None, object.clone(), false)
            .await
            .unwrap()
            .objects
            .len(),
        4
    );
    assert!(
        driver::details(&profile, Default::default(), &object)
            .await
            .unwrap()
            .ddl
            .contains("CREATE TABLE")
    );
    let mut request = TableBrowseRequest {
        object,
        cursor: None,
        page_size: 1,
        column_rules: vec![],
        filters: Vec::new(),
        sort: vec![Sort {
            column: "id".into(),
            descending: true,
        }],
    };
    let page = driver::browse(&profile, Default::default(), &request)
        .await
        .unwrap();
    assert_eq!(page.next_cursor, Some(1));
    assert!(page.editable);
    request.filters.push(Filter {
        column: "id".into(),
        value: Some("9223372036854775806".into()),
    });
    let filtered = driver::browse(&profile, Default::default(), &request)
        .await
        .unwrap();
    assert_eq!(filtered.rows[0].cells[1].as_deref(), Some(""));
    request.filters[0] = Filter {
        column: "score".into(),
        value: filtered.rows[0].cells[3].clone(),
    };
    assert_eq!(
        driver::browse(&profile, Default::default(), &request)
            .await
            .unwrap()
            .rows
            .len(),
        1
    );

    let sessions = Arc::new(Sessions::default());
    let console = sessions.open("test", &profile, None).await.unwrap();
    let other = sessions
        .open_with_mode("test", &profile, None, true)
        .await
        .unwrap();
    let (readonly, _) = finish(
        &sessions,
        start(
            &sessions,
            &other,
            "UPDATE [m2;records] SET note='unexpected'",
        ),
    )
    .await;
    assert!(matches!(
        readonly,
        QueryEvent::Finished {
            status: RunStatus::Failed,
            ..
        }
    ));
    let (batch, _) = finish(
        &sessions,
        start(&sessions, &console, "DELETE FROM [m2;records]; SELECT 1;"),
    )
    .await;
    assert!(matches!(
        batch,
        QueryEvent::Finished {
            status: RunStatus::Failed,
            ..
        }
    ));
    assert_eq!(
        query(
            &sessions,
            &console,
            "SELECT id,note,payload FROM [m2;records] ORDER BY id DESC"
        )
        .await,
        vec![
            vec![
                Some("9223372036854775807".into()),
                Some("Đà Nẵng".into()),
                Some("0x00ff".into())
            ],
            vec![Some("9223372036854775806".into()), Some("".into()), None],
        ]
    );
    query(
        &sessions,
        &console,
        "CREATE TEMP TABLE local_only (n INTEGER)",
    )
    .await;
    let (hidden, _) = finish(
        &sessions,
        start(&sessions, &other, "SELECT * FROM local_only"),
    )
    .await;
    assert!(matches!(
        hidden,
        QueryEvent::Finished {
            status: RunStatus::Failed,
            ..
        }
    ));

    let mut slow = start(
        &sessions,
        &console,
        "WITH RECURSIVE counter(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM counter WHERE n<1000000000) SELECT sum(n) FROM counter",
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        assert!(matches!(
            slow.events.recv().await,
            Some(QueryEvent::Started { .. })
        ));
        assert!(matches!(
            slow.events.recv().await,
            Some(QueryEvent::ResultStarted { .. })
        ));
    })
    .await
    .unwrap();
    sessions.cancel("test", &slow.id).unwrap();
    let (cancelled, _) = finish(&sessions, slow).await;
    assert!(
        matches!(
            cancelled,
            QueryEvent::Finished {
                status: RunStatus::Cancelled,
                session_closed: false,
                ..
            }
        ),
        "{cancelled:?}"
    );
    assert_eq!(
        query(&sessions, &console, "SELECT 20").await,
        vec![vec![Some("20".into())]]
    );
    assert_eq!(
        query(&sessions, &other, "SELECT 21").await,
        vec![vec![Some("21".into())]]
    );

    query(
        &sessions,
        &console,
        "CREATE TABLE cancelled_write (n INTEGER)",
    )
    .await;
    let id = Uuid::new_v4().to_string();
    let callback_id = id.clone();
    let callback_sessions = sessions.clone();
    let (send, events) = mpsc::unbounded_channel();
    sessions
        .start(
            "test",
            &console,
            id.clone(),
            "INSERT INTO cancelled_write VALUES (1),(2) RETURNING n".into(),
            Box::new(move |event| {
                if matches!(&event, QueryEvent::Rows { .. }) {
                    callback_sessions.cancel("test", &callback_id).unwrap();
                }
                send.send(event).is_ok()
            }),
        )
        .unwrap();
    let (write, _) = finish(&sessions, Run { id, events }).await;
    let count = query(&sessions, &other, "SELECT count(*) FROM cancelled_write").await[0][0]
        .clone()
        .unwrap();
    let expected = if count == "2" {
        RunStatus::Succeeded
    } else {
        assert_eq!(count, "0");
        RunStatus::Cancelled
    };
    assert!(
        matches!(write, QueryEvent::Finished { status, .. } if status == expected),
        "{write:?}; persisted rows {count}"
    );
}

#[tokio::test]
async fn sqlite_marks_binary_cells_apart_from_text_that_looks_like_hex() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("binary.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE files(id INTEGER PRIMARY KEY, body);
             INSERT INTO files VALUES (1, '0x4142'), (2, X'4142'), (3, NULL);",
        )
        .unwrap();
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "binary.sqlite",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    }))
    .unwrap();
    let sessions = Arc::new(Sessions::default());
    let session = sessions.open("test", &profile, None).await.unwrap();
    // The first row is sent on its own, then the rest follow in a second batch.
    assert_eq!(
        binary_cells(
            &sessions,
            &session,
            "SELECT id, body FROM files ORDER BY id"
        )
        .await,
        [serde_json::Value::Null, serde_json::json!([[0, 1]])]
    );
    let request = TableBrowseRequest {
        object: ObjectRef {
            schema: Some("main".into()),
            kind: ObjectKind::Table,
            name: "files".into(),
            ..ObjectRef::database(&profile)
        },
        column_rules: vec![],
        filters: vec![],
        sort: vec![],
        cursor: None,
        page_size: 10,
    };
    let page = driver::browse(&profile, Default::default(), &request)
        .await
        .unwrap();
    let rows = serde_json::to_value(&page.rows).unwrap();
    assert_eq!(rows[0]["binary"], serde_json::Value::Null);
    assert_eq!(rows[1]["binary"], serde_json::json!([1]));
}

#[tokio::test]
async fn sqlite_real_values_keep_their_type() {
    let local = tempfile::tempdir().unwrap();
    let file = local.path().join("real.sqlite");
    rusqlite::Connection::open(&file).unwrap();
    let sqlite: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "real.sqlite",
        "sqlitePath": file, "environment": "local", "saveHistory": false
    }))
    .unwrap();
    let sessions = Arc::new(Sessions::default());
    let console = sessions.open("test", &sqlite, None).await.unwrap();
    assert_eq!(
        query(&sessions, &console, "SELECT 1.0, 1e300, 0.1").await,
        vec![vec![
            Some("1.0".into()),
            Some("1e300".into()),
            Some("0.1".into())
        ]]
    );
}

async fn assert_time_limit(mut profile: ConnectionProfile, password: Option<&str>, sql: &str) {
    profile.query_timeout_seconds = 10;
    let sqlite = profile.engine == Engine::Sqlite;
    let sessions = Arc::new(Sessions::default());
    let session = sessions.open("test", &profile, password).await.unwrap();
    let started = std::time::Instant::now();
    let (event, _) = finish(&sessions, start(&sessions, &session, sql)).await;
    let elapsed = started.elapsed().as_secs();
    assert!((10..16).contains(&elapsed), "{elapsed}");
    assert!(
        matches!(&event, QueryEvent::Finished { error: Some(error), session_closed, .. }
            if error.message == "The query exceeded its 10-second time limit." && *session_closed != sqlite),
        "{event:?}"
    );
    if sqlite {
        assert_eq!(
            query(&sessions, &session, "SELECT 1").await,
            vec![vec![Some("1".into())]]
        );
    }
}

#[tokio::test]
async fn sqlite_query_timeout_follows_the_connection() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("timeout.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE t (x)")
        .unwrap();
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "Timeout", "database": "timeout.sqlite",
        "sqlitePath": path.to_str().unwrap(), "environment": "local", "saveHistory": false
    }))
    .unwrap();
    assert_time_limit(
        profile,
        None,
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n) SELECT count(*) FROM n",
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_query_timeout_follows_the_connection() {
    let (profile, password) = mysql_fixture();
    assert_time_limit(
        profile,
        Some(&password),
        "SELECT count(*) FROM information_schema.columns a, information_schema.columns b, information_schema.columns c",
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_call_reports_an_error_after_a_result_set() {
    use mysql_async::{Conn, OptsBuilder, SslOpts, prelude::Queryable};

    let (profile, password) = mysql_fixture();
    let ca = std::fs::read(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
    // MySQL cannot prepare CREATE PROCEDURE, so the console cannot run it.
    let mut admin = Conn::new(
        OptsBuilder::default()
            .ip_or_hostname(&profile.host)
            .tcp_port(profile.port)
            .db_name(Some(&profile.database))
            .user(Some(&profile.user))
            .pass(Some(&password))
            .prefer_socket(false)
            .ssl_opts(SslOpts::default().with_root_certs(vec![ca.into()])),
    )
    .await
    .unwrap();
    let name = format!("call_{}", Uuid::new_v4().simple());
    for sql in [
        format!("CREATE TABLE {name}(id INT PRIMARY KEY) ENGINE=InnoDB"),
        format!(
            "CREATE PROCEDURE {name}(fail INT) BEGIN SELECT 1; SELECT 2; IF fail THEN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'later step'; END IF; END"
        ),
    ] {
        admin.query_drop(sql).await.unwrap();
    }

    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    query(&sessions, &session, "SET autocommit = 0").await;
    query(
        &sessions,
        &session,
        &format!("INSERT INTO {name} VALUES (1)"),
    )
    .await;
    let rows = query(&sessions, &session, &format!("CALL {name}(0)")).await;
    let (event, _) = finish(
        &sessions,
        start(&sessions, &session, &format!("CALL {name}(1)")),
    )
    .await;
    let status = sessions.transaction_status("test", &session).await;
    for kind in ["PROCEDURE", "TABLE"] {
        // The open transaction holds a metadata lock on the table.
        if kind == "TABLE" {
            let _ = sessions.close("test", &session);
        }
        admin
            .query_drop(format!("DROP {kind} {name}"))
            .await
            .unwrap();
    }

    assert_eq!(rows, [[Some("1".into())], [Some("2".into())]]);
    assert!(
        matches!(&event, QueryEvent::Finished { status: RunStatus::Failed, error: Some(error), session_closed: false, .. }
            if error.message == "later step"),
        "{event:?}"
    );
    assert_eq!(status, SessionStatus::InTransaction);
}

#[tokio::test]
async fn closing_an_owner_ends_only_its_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owners.db");
    rusqlite::Connection::open(&path).unwrap();
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "main",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    }))
    .unwrap();
    let sessions = Arc::new(Sessions::default());
    let first = sessions.open("test", &profile, None).await.unwrap();
    let second = sessions.open("test", &profile, None).await.unwrap();
    let other = sessions.open("other", &profile, None).await.unwrap();
    let run = start(
        &sessions,
        &first,
        "WITH RECURSIVE nums(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM nums WHERE n<100000000) SELECT sum(n) FROM nums",
    );
    sessions.close_owner("test");
    let (finished, _) = finish(&sessions, run).await;
    assert!(
        matches!(
            finished,
            QueryEvent::Finished {
                status: RunStatus::Disconnected,
                ..
            }
        ),
        "{finished:?}"
    );
    assert!(!sessions.alive("test", &first));
    assert!(!sessions.alive("test", &second));
    assert!(sessions.alive("other", &other));
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_placeholders_keep_the_session() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let table = format!("rq_params_{}", Uuid::new_v4().simple());
    query(
        &sessions,
        &session,
        &format!("CREATE TABLE {table}(id int) ENGINE=InnoDB"),
    )
    .await;
    query(&sessions, &session, "SET autocommit = 0").await;
    query(
        &sessions,
        &session,
        &format!("INSERT INTO {table} VALUES (1)"),
    )
    .await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::InTransaction
    );
    for sql in ["SELECT ?", "SELECT :id", "SELECT ?, :id"] {
        let (finished, _) = finish(&sessions, start(&sessions, &session, sql)).await;
        let QueryEvent::Finished {
            status,
            error,
            session_closed,
            ..
        } = finished
        else {
            panic!()
        };
        assert_eq!(
            (status, error.unwrap().code, session_closed),
            (RunStatus::Failed, "mysql_parameters", false)
        );
        assert_eq!(
            sessions.transaction_status("test", &session).await,
            SessionStatus::InTransaction,
            "{sql}"
        );
    }
    query(&sessions, &session, "ROLLBACK").await;
    query(&sessions, &session, &format!("DROP TABLE {table}")).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_runs_statements_that_cannot_be_prepared() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    query(&sessions, &session, "START TRANSACTION").await;
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::InTransaction
    );
    query(&sessions, &session, "ROLLBACK").await;
    let name = format!("rq_fallback_{}", Uuid::new_v4().simple());
    query(
        &sessions,
        &session,
        &format!("CREATE PROCEDURE {name}() BEGIN SELECT 1 AS a; SELECT 2 AS b; END"),
    )
    .await;
    assert_eq!(
        query(&sessions, &session, &format!("CALL {name}()")).await,
        [vec![Some("1".into())], vec![Some("2".into())]]
    );
    query(&sessions, &session, &format!("DROP PROCEDURE {name}")).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_text_fallback_never_runs_a_second_statement() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let suffix = Uuid::new_v4().simple();
    let table = format!("rq_one_{suffix}");
    query(
        &sessions,
        &session,
        &format!("CREATE TABLE {table}(id int)"),
    )
    .await;
    query(
        &sessions,
        &session,
        &format!("INSERT INTO {table} VALUES (1)"),
    )
    .await;
    for first in [
        "START TRANSACTION".to_owned(),
        format!("LOCK TABLES {table} WRITE"),
        format!("CREATE PROCEDURE rq_unsafe_{suffix}() BEGIN SELECT 1; END"),
    ] {
        let (finished, _) = finish(
            &sessions,
            start(
                &sessions,
                &session,
                &format!("{first}; DELETE FROM {table}"),
            ),
        )
        .await;
        assert!(
            matches!(
                finished,
                QueryEvent::Finished {
                    status: RunStatus::Failed,
                    ..
                }
            ),
            "{finished:?}"
        );
    }
    assert_eq!(
        query(
            &sessions,
            &session,
            &format!("SELECT COUNT(*) FROM {table}")
        )
        .await,
        [vec![Some("1".into())]]
    );
    query(&sessions, &session, &format!("DROP TABLE {table}")).await;
}

fn start_script(sessions: &Arc<Sessions>, session: &str, sql: &str) -> Run {
    let id = Uuid::new_v4().to_string();
    let (send, events) = mpsc::unbounded_channel();
    sessions
        .start_mode(
            "test",
            session,
            id.clone(),
            sql.to_owned(),
            rowquill::query::QueryMode::Script,
            Box::new(move |event| send.send(event).is_ok()),
        )
        .unwrap();
    Run { id, events }
}

async fn run_script(
    sessions: &Arc<Sessions>,
    session: &str,
    sql: &str,
) -> (QueryEvent, Vec<(u32, Vec<Vec<Option<String>>>)>) {
    let mut run = start_script(sessions, session, sql);
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut sets = Vec::new();
        while let Some(event) = run.events.recv().await {
            match event {
                QueryEvent::ResultStarted { result_index, .. } => {
                    sets.push((result_index, Vec::new()));
                }
                QueryEvent::Rows {
                    result_index,
                    rows,
                    batch_seq,
                    ..
                } => {
                    let (index, cells) = sets.last_mut().unwrap();
                    assert_eq!(*index, result_index);
                    cells.extend(rows);
                    sessions.ack("test", &run.id, batch_seq);
                }
                QueryEvent::Finished { .. } => return (event, sets),
                _ => (),
            }
        }
        panic!("missing script outcome")
    })
    .await
    .unwrap()
}

async fn sqlite_script_session(read_only: bool) -> (tempfile::TempDir, Arc<Sessions>, String) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("script.sqlite");
    rusqlite::Connection::open(&file).unwrap();
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "SQLite", "database": "script.sqlite",
        "sqlitePath": file, "environment": "local", "saveHistory": false
    }))
    .unwrap();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open_with_mode("test", &profile, None, read_only)
        .await
        .unwrap();
    (directory, sessions, session)
}

#[tokio::test]
async fn sqlite_script_keeps_each_result_and_stops_at_the_first_error() {
    let (_dir, sessions, session) = sqlite_script_session(false).await;
    let prefix =
        "CREATE TABLE t(v INTEGER); INSERT INTO t VALUES (1),(2); SELECT v FROM t; /* 🪶 */ ";
    let sql = format!("{prefix}SELECT nope; DELETE FROM t;");
    let (finished, sets) = run_script(&sessions, &session, &sql).await;
    assert!(
        matches!(&finished, QueryEvent::Finished {
            status: RunStatus::Failed, error: Some(error), session_closed: false, ..
        } if error.sql_position == Some(prefix.encode_utf16().count() as u32)),
        "{finished:?}"
    );
    assert_eq!(
        sets,
        [
            (0, vec![]),
            (1, vec![]),
            (2, vec![vec![Some("1".into())], vec![Some("2".into())]]),
        ]
    );
    assert_eq!(
        query(&sessions, &session, "SELECT count(*) FROM t").await,
        [[Some("2".into())]]
    );
}

#[tokio::test]
async fn sqlite_script_cancelled_between_statements_is_not_a_success() {
    let (_dir, sessions, session) = sqlite_script_session(false).await;
    query(&sessions, &session, "CREATE TABLE t(v INTEGER)").await;
    let mut run = start_script(
        &sessions,
        &session,
        "INSERT INTO t VALUES (1);
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1000000000)
         SELECT sum(i) FROM n;
         INSERT INTO t VALUES (2);",
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match run.events.recv().await.unwrap() {
                QueryEvent::ResultStarted {
                    result_index: 1, ..
                } => break,
                event @ QueryEvent::Finished { .. } => panic!("{event:?}"),
                _ => (),
            }
        }
    })
    .await
    .unwrap();
    sessions.cancel("test", &run.id).unwrap();
    let (finished, _) = finish(&sessions, run).await;
    assert!(matches!(
        finished,
        QueryEvent::Finished {
            status: RunStatus::Cancelled,
            ..
        }
    ));
    assert_eq!(
        query(&sessions, &session, "SELECT v FROM t").await,
        [[Some("1".into())]]
    );
}

#[tokio::test]
async fn sqlite_read_only_script_is_refused_as_a_whole() {
    let (_dir, sessions, session) = sqlite_script_session(true).await;
    let (finished, sets) = run_script(&sessions, &session, "SELECT 1; DELETE FROM t").await;
    assert!(
        matches!(&finished, QueryEvent::Finished {
            status: RunStatus::Failed, error: Some(error), ..
        } if error.code == "console_read_only"),
        "{finished:?}"
    );
    assert!(sets.is_empty());
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_script_numbers_every_result_set() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let name = format!("rq_script_{}", Uuid::new_v4().simple());
    query(
        &sessions,
        &session,
        &format!("CREATE PROCEDURE {name}() BEGIN SELECT 1; SELECT 2; END"),
    )
    .await;
    let sql = format!("CALL {name}(); SELECT 3;");
    let (finished, sets) = run_script(&sessions, &session, &sql).await;
    query(&sessions, &session, &format!("DROP PROCEDURE {name}")).await;
    assert!(
        matches!(
            finished,
            QueryEvent::Finished {
                status: RunStatus::Succeeded,
                ..
            }
        ),
        "{finished:?}"
    );
    let values: Vec<_> = sets
        .iter()
        .filter_map(|(_, rows)| rows.first()?[0].as_deref())
        .collect();
    assert_eq!(values, ["1", "2", "3"]);
    let indexes: Vec<_> = sets.iter().map(|set| set.0).collect();
    assert_eq!(indexes, (0..sets.len() as u32).collect::<Vec<_>>());
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_script_stops_at_the_first_error_and_keeps_earlier_writes() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    query(&sessions, &session, "CREATE TEMPORARY TABLE t(v INT)").await;
    let prefix = "INSERT INTO t VALUES (1); # 🪶\n";
    let sql = format!("{prefix}INSERT INTO nope VALUES (1); INSERT INTO t VALUES (2);");
    let (finished, _) = run_script(&sessions, &session, &sql).await;
    assert!(
        matches!(&finished, QueryEvent::Finished {
            status: RunStatus::Failed, error: Some(error), session_closed: false, ..
        } if error.sql_position == Some(prefix.encode_utf16().count() as u32)),
        "{finished:?}"
    );
    assert_eq!(
        query(&sessions, &session, "SELECT v FROM t").await,
        [[Some("1".into())]]
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_script_cancelled_midway_is_not_a_success() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let observer = sessions
        .open("test", &profile, Some(&password))
        .await
        .unwrap();
    let table = format!("rq_cancel_{}", Uuid::new_v4().simple());
    query(&sessions, &session, &format!("CREATE TABLE {table}(v INT)")).await;
    let id = query(&sessions, &session, "SELECT CONNECTION_ID()").await[0][0]
        .clone()
        .unwrap();
    let sql = format!("SELECT SLEEP(20); INSERT INTO {table} VALUES (9);");
    let run = start_script(&sessions, &session, &sql);
    tokio::time::timeout(Duration::from_secs(5), async {
        let check = format!(
            "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID = {id} AND INFO LIKE '%SLEEP(20)%'"
        );
        while query(&sessions, &observer, &check).await[0][0].as_deref() != Some("1") {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("observe the running MySQL query before cancelling it");
    sessions.cancel("test", &run.id).unwrap();
    let (finished, _) = finish(&sessions, run).await;
    let rows = query(&sessions, &observer, &format!("SELECT v FROM {table}")).await;
    query(&sessions, &observer, &format!("DROP TABLE {table}")).await;
    assert!(
        matches!(
            finished,
            QueryEvent::Finished {
                status: RunStatus::Cancelled,
                ..
            }
        ),
        "{finished:?}"
    );
    assert!(rows.is_empty());
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_read_only_script_runs_in_one_transaction() {
    let (profile, password) = mysql_fixture();
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open_with_mode("test", &profile, Some(&password), true)
        .await
        .unwrap();
    let (finished, sets) = run_script(&sessions, &session, "SELECT 1; SELECT 2;").await;
    assert!(
        matches!(
            finished,
            QueryEvent::Finished {
                status: RunStatus::Succeeded,
                ..
            }
        ),
        "{finished:?}"
    );
    assert_eq!(
        sets,
        [
            (0, vec![vec![Some("1".into())]]),
            (1, vec![vec![Some("2".into())]])
        ]
    );
    assert_eq!(
        sessions.transaction_status("test", &session).await,
        SessionStatus::Idle
    );
}
