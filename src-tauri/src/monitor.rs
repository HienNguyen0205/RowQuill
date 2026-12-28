use crate::{
    driver::mysql,
    error::AppError,
    postgres::{
        connection::{ConnectCredentials, connect_with_credentials},
        table::table_error,
    },
    profiles::{ConnectionProfile, Engine},
};
use mysql_async::prelude::Queryable;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const MAX_SESSIONS: usize = 200;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub id: String,
    pub user: Option<String>,
    pub state: Option<String>,
    pub state_seconds: Option<u64>,
    pub transaction_seconds: Option<u64>,
    pub wait_type: Option<String>,
    pub wait_event: Option<String>,
    pub blockers: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LockCoverage {
    Postgres,
    InnoDb,
    ActivityOnly,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityReport {
    pub sessions: Vec<SessionRow>,
    pub lock_coverage: LockCoverage,
    pub truncated: bool,
}

pub async fn inspect(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<ActivityReport, AppError> {
    let timeout = Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 8);
    tokio::time::timeout(timeout, async {
        match profile.engine {
            Engine::Postgres => postgres_activity(profile, credentials).await,
            Engine::Mysql => mysql_activity(profile, credentials.database).await,
            Engine::Sqlite => Err(AppError::new(
                "monitor_engine",
                "Choose PostgreSQL or MySQL to inspect server sessions.",
                false,
            )),
        }
    })
    .await
    .map_err(|_| {
        AppError::new(
            "monitor_timeout",
            "Loading server activity timed out.",
            true,
        )
    })?
}

async fn postgres_activity(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<ActivityReport, AppError> {
    let mut db = connect_with_credentials(profile, credentials).await?;
    let tx = db
        .client
        .build_transaction()
        .read_only(true)
        .start()
        .await
        .map_err(table_error)?;
    let rows = tx.query(r#"
        WITH activity AS MATERIALIZED (
            SELECT pid, usename::text, state, wait_event_type, wait_event, state_change, xact_start
            FROM pg_catalog.pg_stat_activity
            WHERE datname=pg_catalog.current_database() AND pid<>pg_catalog.pg_backend_pid()
                AND backend_type='client backend'
            ORDER BY (wait_event_type='Lock') DESC NULLS LAST,
                (state='active') DESC NULLS LAST, state_change NULLS LAST, pid
            LIMIT 201
        )
        SELECT pid, usename, state, wait_event_type, wait_event,
            EXTRACT(EPOCH FROM (statement_timestamp()-state_change))::bigint,
            EXTRACT(EPOCH FROM (statement_timestamp()-xact_start))::bigint,
            CASE WHEN wait_event_type='Lock' THEN pg_catalog.pg_blocking_pids(pid) ELSE ARRAY[]::int[] END
        FROM activity
        ORDER BY (wait_event_type='Lock') DESC NULLS LAST,
            (state='active') DESC NULLS LAST, state_change NULLS LAST, pid
    "#, &[]).await.map_err(table_error)?;
    let truncated = rows.len() > MAX_SESSIONS;
    let sessions = rows
        .into_iter()
        .take(MAX_SESSIONS)
        .map(|row| {
            let state_seconds = row.try_get::<_, Option<i64>>(5).map_err(table_error)?;
            let transaction_seconds = row.try_get::<_, Option<i64>>(6).map_err(table_error)?;
            let blockers: BTreeSet<_> = row
                .try_get::<_, Vec<i32>>(7)
                .map_err(table_error)?
                .into_iter()
                .collect();
            Ok(SessionRow {
                id: row.try_get::<_, i32>(0).map_err(table_error)?.to_string(),
                user: row.try_get(1).map_err(table_error)?,
                state: row.try_get(2).map_err(table_error)?,
                wait_type: row.try_get(3).map_err(table_error)?,
                wait_event: row.try_get(4).map_err(table_error)?,
                state_seconds: state_seconds.map(|value| value.max(0) as u64),
                transaction_seconds: transaction_seconds.map(|value| value.max(0) as u64),
                blockers: blockers.into_iter().map(|id| id.to_string()).collect(),
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(ActivityReport {
        sessions,
        lock_coverage: LockCoverage::Postgres,
        truncated,
    })
}

async fn mysql_activity(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<ActivityReport, AppError> {
    let mut db = mysql::connect_profile(profile, password).await?;
    type Process = (
        u64,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
    );
    let rows: Vec<Process> = db
        .exec(
            r#"
        SELECT ID, USER, COMMAND, STATE, TIME
        FROM information_schema.PROCESSLIST
        WHERE CAST(DB AS BINARY) = CAST(DATABASE() AS BINARY) AND ID <> CONNECTION_ID()
        ORDER BY (COMMAND = 'Sleep'), TIME DESC, ID
        LIMIT 201
    "#,
            (),
        )
        .await
        .map_err(|error| mysql::query_error(&error))?;
    let truncated = rows.len() > MAX_SESSIONS;
    let visible: BTreeSet<_> = rows.iter().take(MAX_SESSIONS).map(|row| row.0).collect();
    let instrumented: Option<u8> = db
        .query_first("SELECT @@performance_schema")
        .await
        .map_err(|error| mysql::query_error(&error))?;
    let mut lock_coverage = LockCoverage::ActivityOnly;
    let mut waiting_for_lock = BTreeSet::new();
    let mut blockers = BTreeMap::<u64, BTreeSet<u64>>::new();
    if instrumented == Some(1) {
        let waits: Result<Vec<(u64, Option<u64>)>, _> = db.exec(r#"
            SELECT DISTINCT waiting.PROCESSLIST_ID, blocking.PROCESSLIST_ID
            FROM performance_schema.data_lock_waits AS locks
            JOIN performance_schema.threads AS waiting ON waiting.THREAD_ID = locks.REQUESTING_THREAD_ID
            LEFT JOIN performance_schema.threads AS blocking ON blocking.THREAD_ID = locks.BLOCKING_THREAD_ID
            WHERE CAST(waiting.PROCESSLIST_DB AS BINARY) = CAST(DATABASE() AS BINARY)
                AND waiting.PROCESSLIST_ID IS NOT NULL
            ORDER BY waiting.PROCESSLIST_ID, blocking.PROCESSLIST_ID
            LIMIT 1001
        "#, ()).await;
        if let Ok(waits) = waits
            && waits.len() <= 1000
        {
            lock_coverage = LockCoverage::InnoDb;
            for (waiting, blocking) in waits {
                if visible.contains(&waiting) {
                    waiting_for_lock.insert(waiting);
                    if let Some(blocking) = blocking.filter(|id| visible.contains(id)) {
                        blockers.entry(waiting).or_default().insert(blocking);
                    }
                }
            }
        }
    }
    let sessions = rows
        .into_iter()
        .take(MAX_SESSIONS)
        .map(|(id, user, state, event, seconds)| {
            let blockers: Vec<_> = blockers
                .remove(&id)
                .unwrap_or_default()
                .into_iter()
                .map(|id| id.to_string())
                .collect();
            let wait_type = if waiting_for_lock.contains(&id)
                || event.as_ref().is_some_and(|event| {
                    let event = event.to_ascii_lowercase();
                    event.contains("waiting for") && event.contains("lock")
                }) {
                Some("Lock".into())
            } else {
                None
            };
            SessionRow {
                id: id.to_string(),
                user,
                state,
                state_seconds: seconds.map(|seconds| seconds.max(0) as u64),
                transaction_seconds: None,
                wait_type,
                wait_event: event.filter(|event| !event.is_empty()),
                blockers,
            }
        })
        .collect();
    Ok(ActivityReport {
        sessions,
        lock_coverage,
        truncated,
    })
}
