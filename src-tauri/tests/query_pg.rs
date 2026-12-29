use rowquill::{
    postgres::connection::profile_from_url,
    query::{QueryEvent, RunStatus},
    session::Sessions,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use uuid::Uuid;

const OWNER: &str = "integration";

async fn connect(sessions: &Sessions) -> String {
    let url = std::env::var("ROWQUILL_TEST_PG_URL").expect("test PostgreSQL URL");
    let (profile, password) = profile_from_url(&url).unwrap();
    sessions
        .open(OWNER, &profile, password.as_deref().map(String::as_str))
        .await
        .unwrap()
}

fn start(
    sessions: &Arc<Sessions>,
    session: &str,
    sql: &str,
) -> (String, mpsc::UnboundedReceiver<QueryEvent>) {
    let id = Uuid::new_v4().to_string();
    let (send, receive) = mpsc::unbounded_channel();
    sessions
        .start(
            OWNER,
            session,
            id.clone(),
            sql.into(),
            Box::new(move |event| send.send(event).is_ok()),
        )
        .unwrap();
    (id, receive)
}

async fn read(
    sessions: &Sessions,
    id: &str,
    mut receive: mpsc::UnboundedReceiver<QueryEvent>,
) -> (RunStatus, Vec<Vec<Option<String>>>, bool) {
    let mut output = Vec::new();
    timeout(Duration::from_secs(12), async {
        while let Some(event) = receive.recv().await {
            match event {
                QueryEvent::Rows {
                    batch_seq, rows, ..
                } => {
                    output.extend(rows);
                    sessions.ack(OWNER, id, batch_seq);
                }
                QueryEvent::Finished {
                    status,
                    session_closed,
                    ..
                } => return (status, output, session_closed),
                _ => (),
            }
        }
        panic!("run channel closed without a finished event");
    })
    .await
    .expect("run completes promptly")
}

async fn execute(
    sessions: &Arc<Sessions>,
    session: &str,
    sql: &str,
) -> (RunStatus, Vec<Vec<Option<String>>>, bool) {
    let (id, receiver) = start(sessions, session, sql);
    read(sessions, &id, receiver).await
}

#[tokio::test]
async fn console_sessions_keep_temp_tables_isolated() {
    let sessions = Arc::new(Sessions::default());
    let a = connect(&sessions).await;
    let b = connect(&sessions).await;
    assert_eq!(
        execute(&sessions, &a, "CREATE TEMP TABLE only_a AS SELECT 42 AS n")
            .await
            .0,
        RunStatus::Succeeded
    );
    assert_eq!(
        execute(&sessions, &a, "SELECT n FROM only_a").await.1,
        vec![vec![Some("42".into())]]
    );
    assert_eq!(
        execute(&sessions, &b, "SELECT n FROM only_a").await.0,
        RunStatus::Failed
    );
    let (id, receive) = start(&sessions, &a, "SELECT pg_sleep(8)");
    let (other_id, other) = start(&sessions, &b, "SELECT 9 FROM pg_sleep(0.4)");
    sleep(Duration::from_millis(150)).await;
    sessions.cancel(OWNER, &id).unwrap();
    assert_eq!(read(&sessions, &id, receive).await.0, RunStatus::Cancelled);
    assert_eq!(
        read(&sessions, &other_id, other).await.1,
        vec![vec![Some("9".into())]]
    );
}

#[tokio::test]
async fn late_cancel_cannot_cancel_next_run() {
    let sessions = Arc::new(Sessions::default());
    let a = connect(&sessions).await;
    let (old, receive) = start(&sessions, &a, "SELECT pg_sleep(0.02)");
    assert_eq!(read(&sessions, &old, receive).await.0, RunStatus::Succeeded);
    let (next, receive) = start(&sessions, &a, "SELECT 42 FROM pg_sleep(0.2)");
    sessions.cancel(OWNER, &old).unwrap();
    assert_eq!(
        read(&sessions, &next, receive).await.1,
        vec![vec![Some("42".into())]]
    );
}

#[tokio::test]
async fn abandoned_run_releases_batches_and_session() {
    let sessions = Arc::new(Sessions::default());
    let a = connect(&sessions).await;
    let (id, mut receive) = start(&sessions, &a, "SELECT generate_series(1, 100000)");
    let mut batches = 0;
    timeout(Duration::from_secs(5), async {
        while batches < 2 {
            if matches!(receive.recv().await.unwrap(), QueryEvent::Rows { .. }) {
                batches += 1;
            }
        }
    })
    .await
    .unwrap();
    assert!(
        timeout(Duration::from_millis(100), receive.recv())
            .await
            .is_err()
    );
    sessions.close(OWNER, &a).unwrap();
    let (status, _, closed) = read(&sessions, &id, receive).await;
    assert_eq!(status, RunStatus::Disconnected);
    assert!(closed);
    assert!(sessions.cancel(OWNER, &id).is_ok());
}

#[tokio::test]
async fn large_result_reports_the_preview_limit() {
    let sessions = Arc::new(Sessions::default());
    let session = connect(&sessions).await;
    let (id, mut receive) = start(
        &sessions,
        &session,
        "SELECT generate_series(1, 100000) AS n",
    );
    let mut row_count = 0;
    let mut notices = 0;
    timeout(Duration::from_secs(12), async {
        while let Some(event) = receive.recv().await {
            match event {
                QueryEvent::Rows {
                    batch_seq, rows, ..
                } => {
                    assert!(rows.len() <= 256);
                    row_count += rows.len();
                    sessions.ack(OWNER, &id, batch_seq);
                }
                QueryEvent::Truncated { .. } => {
                    // Every retained row is already on screen when the notice arrives.
                    assert_eq!(row_count, 10_000);
                    notices += 1;
                }
                QueryEvent::Finished {
                    status,
                    displayed_rows,
                    truncated,
                    ..
                } => {
                    assert_eq!(status, RunStatus::Succeeded);
                    assert!(truncated);
                    assert_eq!(displayed_rows, 10_000);
                    assert_eq!(row_count, 10_000);
                    assert_eq!(notices, 1);
                    return;
                }
                _ => (),
            }
        }
        panic!("run channel closed without a finished event");
    })
    .await
    .unwrap();
}

async fn messages(sessions: &Arc<Sessions>, session: &str, sql: &str) -> Vec<String> {
    let (_, mut receive) = start(sessions, session, sql);
    let mut output = Vec::new();
    timeout(Duration::from_secs(12), async {
        while let Some(event) = receive.recv().await {
            match event {
                QueryEvent::Message { message, .. } => output.push(message),
                QueryEvent::Finished { .. } => return,
                _ => (),
            }
        }
        panic!("run channel closed without a finished event");
    })
    .await
    .expect("run completes promptly");
    output
}

#[tokio::test]
async fn notices_survive_fast_and_failed_statements() {
    let sessions = Arc::new(Sessions::default());
    let session = connect(&sessions).await;
    for _ in 0..200 {
        let kept = messages(
            &sessions,
            &session,
            "DO $$ BEGIN RAISE NOTICE 'kept'; END $$",
        )
        .await;
        assert_eq!(kept, ["kept"]);
    }
    let failed = messages(
        &sessions,
        &session,
        "DO $$ BEGIN RAISE NOTICE 'before error'; RAISE EXCEPTION 'stop'; END $$",
    )
    .await;
    assert!(
        failed
            .iter()
            .any(|message| message.contains("before error"))
    );
}

#[tokio::test]
async fn notices_beyond_the_buffer_are_delivered_or_counted() {
    let sessions = Arc::new(Sessions::default());
    let session = connect(&sessions).await;
    let received = messages(
        &sessions,
        &session,
        "DO $$ BEGIN FOR i IN 1..1000 LOOP RAISE NOTICE 'n'; END LOOP; END $$",
    )
    .await;
    let accounted: u64 = received
        .iter()
        .map(|message| {
            message
                .strip_suffix(" earlier server messages were skipped.")
                .map_or(1, |count| count.parse().unwrap())
        })
        .sum();
    assert_eq!(accounted, 1000);
    assert!(messages(&sessions, &session, "SELECT 1").await.is_empty());
}

#[tokio::test]
async fn a_connection_sets_its_own_query_time_limit() {
    let url = std::env::var("ROWQUILL_TEST_PG_URL").expect("test PostgreSQL URL");
    let (mut profile, password) = profile_from_url(&url).unwrap();
    profile.query_timeout_seconds = 10;
    let sessions = Arc::new(Sessions::default());
    let session = sessions
        .open(OWNER, &profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let (_, mut receive) = start(&sessions, &session, "SELECT pg_sleep(30)");
    let error = timeout(Duration::from_secs(16), async {
        while let Some(event) = receive.recv().await {
            if let QueryEvent::Finished { error, .. } = event {
                return error;
            }
        }
        panic!("run channel closed without a finished event");
    })
    .await
    .expect("the limit stops the query")
    .expect("a timeout error");
    assert!(started.elapsed() >= Duration::from_secs(10));
    assert_eq!(
        error.message,
        "The query exceeded its 10-second time limit."
    );
}
