use rowquill::{
    postgres::{connection::profile_from_url, explain::ExplainMode},
    query::{QueryEvent, QueryMode, RunStatus, SessionStatus},
    session::{Sessions, TransactionAction},
};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use uuid::Uuid;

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
