use rowquill::{
    postgres::{connection::profile_from_url, explain::ExplainMode},
    query::{QueryEvent, QueryMode, RunStatus, SessionStatus},
    session::{Sessions, TransactionAction},
};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use uuid::Uuid;

#[tokio::test]
async fn a_connection_lost_during_commit_keeps_the_outcome_unknown() {
    interrupted_commit(None).await;
}

#[tokio::test]
async fn typed_commit_and_script_end_report_an_unknown_outcome_after_disconnect() {
    interrupted_commit(Some((QueryMode::Statement, "/* confirm */ COMMIT;"))).await;
    interrupted_commit(Some((QueryMode::Script, "SELECT 1; END; SELECT 2;"))).await;
}

async fn interrupted_commit(sql: Option<(QueryMode, &str)>) {
    let sessions = Arc::new(Sessions::default());
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let monitor = rowquill::postgres::connection::connect(&profile, password)
        .await
        .unwrap();
    let owner = "commit-interruption";
    let session = sessions.open(owner, &profile, password).await.unwrap();
    let id = Uuid::new_v4().to_string();
    let (send, mut events) = mpsc::unbounded_channel();
    sessions.start_mode(owner, &session, id.clone(), concat!(
        "SELECT pg_backend_pid(); BEGIN; CREATE TEMP TABLE rq_commit(id int); ",
        "CREATE FUNCTION pg_temp.rq_hold_commit() RETURNS trigger LANGUAGE plpgsql ",
        "AS $$ BEGIN PERFORM pg_sleep(20); RETURN NEW; END; $$; ",
        "CREATE CONSTRAINT TRIGGER rq_wait AFTER INSERT ON rq_commit ",
        "DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION pg_temp.rq_hold_commit(); ",
        "INSERT INTO rq_commit VALUES (1);"
    ).into(), QueryMode::Script, Box::new(move |event| send.send(event).is_ok())).unwrap();
    let backend_pid: i32 = tokio::time::timeout(Duration::from_secs(15), async {
        let mut backend_pid = None;
        while let Some(event) = events.recv().await {
            match event {
                QueryEvent::Rows {
                    rows, batch_seq, ..
                } => {
                    backend_pid = rows[0][0].as_deref().and_then(|pid| pid.parse().ok());
                    sessions.ack(owner, &id, batch_seq);
                }
                QueryEvent::Finished { status, error, .. } => {
                    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
                    return backend_pid.expect("console backend ID");
                }
                _ => (),
            }
        }
        panic!("missing final event");
    })
    .await
    .unwrap();

    let interrupted = async {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let commit_visible: bool = monitor.client.query_one(
                    "SELECT EXISTS (SELECT FROM pg_catalog.pg_stat_activity WHERE pid=$1 AND wait_event='PgSleep')", &[&backend_pid],
                ).await.unwrap().get(0);
                if commit_visible {
                    let terminated = monitor.client.query_one("SELECT pg_catalog.pg_terminate_backend($1)", &[&backend_pid]).await.unwrap();
                    assert!(terminated.get::<_, bool>(0));
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }).await.expect("observe an in-flight COMMIT");
    };
    let (status, error, closed) = if let Some((mode, sql)) = sql {
        let id = Uuid::new_v4().to_string();
        let (send, mut events) = mpsc::unbounded_channel();
        sessions
            .start_mode(
                owner,
                &session,
                id.clone(),
                sql.into(),
                mode,
                Box::new(move |event| send.send(event).is_ok()),
            )
            .unwrap();
        let completed = async {
            let mut transaction = None;
            while let Some(event) = events.recv().await {
                match event {
                    QueryEvent::Rows { batch_seq, .. } => sessions.ack(owner, &id, batch_seq),
                    QueryEvent::Transaction { event, .. } => transaction = Some(event),
                    QueryEvent::Finished {
                        session_status,
                        error,
                        session_closed,
                        ..
                    } => {
                        let event = transaction.expect("the unknown commit is recorded");
                        assert_eq!(event.session_id, session);
                        assert_eq!(event.status, SessionStatus::Unknown);
                        return (session_status.unwrap(), error, session_closed);
                    }
                    _ => (),
                }
            }
            panic!("missing final event");
        };
        tokio::join!(
            tokio::time::timeout(Duration::from_secs(15), completed),
            interrupted
        )
        .0
        .unwrap()
    } else {
        let (outcome, ()) = tokio::join!(
            sessions.transaction_action(owner, &session, TransactionAction::Commit, false),
            interrupted
        );
        let outcome = outcome.unwrap();
        let event = outcome
            .transaction_events
            .last()
            .expect("the unknown commit is recorded");
        assert_eq!(event.session_id, session);
        assert_eq!(event.status, SessionStatus::Unknown);
        (outcome.status, outcome.error, outcome.session_closed)
    };
    assert_eq!(status, SessionStatus::Unknown);
    let error = error.unwrap();
    assert_eq!(error.code, "commit_unknown");
    assert!(!error.retryable);
    assert!(closed);
    assert!(!sessions.alive(owner, &session));
}

#[tokio::test]
async fn cancellation_after_final_statement_preserves_confirmed_success() {
    let sessions = Arc::new(Sessions::default());
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let owner = "script-final-cancel";
    let session = sessions
        .open(owner, &profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let id = Uuid::new_v4().to_string();
    let (send, mut events) = mpsc::unbounded_channel();
    let callback_sessions = sessions.clone();
    let callback_id = id.clone();
    sessions
        .start_mode(
            owner,
            &session,
            id.clone(),
            "SELECT 1; SELECT 2;".into(),
            QueryMode::Script,
            Box::new(move |event| {
                if let QueryEvent::ResultCompleted {
                    result_index: 1, ..
                } = &event
                {
                    callback_sessions.cancel(owner, &callback_id).unwrap();
                }
                send.send(event).is_ok()
            }),
        )
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = events.recv().await {
            match event {
                QueryEvent::Rows { batch_seq, .. } => sessions.ack(owner, &id, batch_seq),
                QueryEvent::Finished { status, .. } => {
                    assert_eq!(status, RunStatus::Succeeded);
                    return;
                }
                _ => (),
            }
        }
        panic!("missing final event");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn explain_analyze_stops_on_cancel_and_on_close() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let monitor = rowquill::postgres::connection::connect(&profile, password)
        .await
        .unwrap();
    let sessions = Arc::new(Sessions::default());
    for close in [false, true] {
        let id = sessions.open("explain", &profile, password).await.unwrap();
        let marker = Uuid::new_v4().to_string();
        let sql = format!("SELECT pg_sleep(30) /* {marker} */");
        let task = tokio::spawn({
            let (sessions, id) = (sessions.clone(), id.clone());
            async move {
                sessions
                    .explain("explain", &id, &sql, ExplainMode::Analyze, true)
                    .await
            }
        });
        let pattern = format!("%{marker}%");
        let count = async |expected: i64| {
            for _ in 0..50 {
                let row = monitor
                    .client
                    .query_one("SELECT count(*) FROM pg_stat_activity WHERE state = 'active' AND query LIKE $1 AND pid <> pg_backend_pid()", &[&pattern])
                    .await
                    .unwrap();
                if row.get::<_, i64>(0) == expected {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("expected {expected} running statements (close: {close})");
        };
        count(1).await;
        if close {
            sessions.close("explain", &id).unwrap();
        } else {
            sessions.cancel_explain("explain", &id).unwrap();
        }
        count(0).await;
        assert_eq!(task.await.unwrap().unwrap_err().code, "explain_cancelled");
        assert!(!sessions.alive("explain", &id));
    }
}

#[tokio::test]
async fn script_keeps_first_result_and_stops_before_third_statement() {
    let sessions = Arc::new(Sessions::default());
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let session = sessions
        .open(
            "script-test",
            &profile,
            password.as_deref().map(String::as_str),
        )
        .await
        .unwrap();
    let run = |text: &str, mode| {
        let (send, mut events) = mpsc::unbounded_channel();
        let id = Uuid::new_v4().to_string();
        sessions
            .start_mode(
                "script-test",
                &session,
                id.clone(),
                text.into(),
                mode,
                Box::new(move |event| send.send(event).is_ok()),
            )
            .unwrap();
        let sessions = Arc::clone(&sessions);
        async move {
            tokio::time::timeout(Duration::from_secs(30), async {
                let mut result_rows = Vec::new();
                while let Some(event) = events.recv().await {
                    match event {
                        QueryEvent::Rows {
                            result_index,
                            batch_seq,
                            rows,
                            ..
                        } => {
                            result_rows.push((result_index, rows));
                            sessions.ack("script-test", &id, batch_seq);
                        }
                        QueryEvent::Finished {
                            status,
                            session_status,
                            ..
                        } => return (status, session_status, result_rows),
                        _ => (),
                    }
                }
                panic!("missing final event");
            })
            .await
            .unwrap()
        }
    };
    assert_eq!(
        run("CREATE TEMP TABLE rq_script(n int)", QueryMode::Statement)
            .await
            .0,
        RunStatus::Succeeded
    );
    let failed = run(
        "SELECT $$one;two$$; SELECT 1/0; INSERT INTO rq_script VALUES (9)",
        QueryMode::Script,
    )
    .await;
    assert_eq!(failed.0, RunStatus::Failed);
    assert_eq!(failed.2, vec![(0, vec![vec![Some("one;two".into())]])]);
    let both = run(
        "SELECT 1; SELECT count(*) FROM rq_script;",
        QueryMode::Script,
    )
    .await;
    assert_eq!(
        both.2,
        vec![
            (0, vec![vec![Some("1".into())]]),
            (1, vec![vec![Some("0".into())]])
        ]
    );

    let begin = sessions
        .transaction_action("script-test", &session, TransactionAction::Begin, false)
        .await
        .unwrap();
    assert_eq!(begin.status, SessionStatus::InTransaction);
    let failing = run("SELECT 1/0", QueryMode::Statement).await;
    assert_eq!(failing.1, Some(SessionStatus::FailedTransaction));
    let rollback = sessions
        .transaction_action("script-test", &session, TransactionAction::Rollback, false)
        .await
        .unwrap();
    assert_eq!(rollback.status, SessionStatus::Idle);

    assert_eq!(
        sessions
            .explain(
                "script-test",
                &session,
                "SELECT 1",
                ExplainMode::Analyze,
                false
            )
            .await
            .unwrap_err()
            .code,
        "analyze_confirmation"
    );
    let passive = sessions
        .explain(
            "script-test",
            &session,
            "SELECT 1",
            ExplainMode::Plan,
            false,
        )
        .await
        .unwrap();
    assert_eq!(passive.root.node_type, "Result");
    assert!(passive.root.actual_rows.is_none());
    let analyzed = sessions
        .explain(
            "script-test",
            &session,
            "SELECT 1",
            ExplainMode::Analyze,
            true,
        )
        .await
        .unwrap();
    assert_eq!(analyzed.root.actual_rows, Some(1.0));
    assert!(
        sessions
            .explain(
                "script-test",
                &session,
                "CREATE TABLE no_such_plan(n int)",
                ExplainMode::Plan,
                false
            )
            .await
            .is_err()
    );
    sessions
        .transaction_action("script-test", &session, TransactionAction::Begin, false)
        .await
        .unwrap();
    assert!(
        sessions
            .explain(
                "script-test",
                &session,
                "SELECT * FROM rowquill_missing_plan_relation",
                ExplainMode::Plan,
                false
            )
            .await
            .is_err()
    );
    assert_eq!(
        sessions.transaction_status("script-test", &session).await,
        SessionStatus::FailedTransaction
    );
    sessions
        .transaction_action("script-test", &session, TransactionAction::Rollback, false)
        .await
        .unwrap();
}
