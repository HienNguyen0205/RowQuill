use crate::{error::AppError, postgres::connection::PgConnection, sql_span::editor_position};
use futures_util::StreamExt;
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    time::{sleep, timeout},
};
use tokio_postgres::{
    SimpleQueryMessage,
    error::{ErrorPosition, SqlState},
};

pub const ROW_LIMIT: usize = 10_000;
pub const BATCH_ROWS: usize = 256;
const BYTE_LIMIT: usize = 32 * 1024 * 1024;
const QUERY_TIMEOUT: Duration = Duration::from_secs(120);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Succeeded,
    Failed,
    Cancelled,
    Disconnected,
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QueryEvent {
    ResultStarted {
        run_id: String,
        result_index: u32,
        columns: Vec<String>,
    },
    Rows {
        run_id: String,
        result_index: u32,
        batch_seq: u32,
        rows: Vec<Vec<Option<String>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        emitted_at_ms: Option<u64>,
    },
    Message {
        run_id: String,
        message: String,
    },
    Finished {
        run_id: String,
        status: RunStatus,
        elapsed_ms: u64,
        truncated: bool,
        displayed_rows: u32,
        affected_rows: Option<String>,
        error: Option<AppError>,
        session_closed: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    None,
    Cancel,
    Timeout,
    Close,
}

pub(crate) type EventSink = Box<dyn Fn(QueryEvent) -> bool + Send + Sync>;

pub(crate) struct Run {
    pub id: String,
    pub owner: String,
    stop: watch::Sender<Stop>,
    permits: Arc<Semaphore>,
    outstanding: Mutex<HashMap<u32, OwnedSemaphorePermit>>,
    send: EventSink,
}

impl Run {
    pub fn new(id: String, owner: String, send: EventSink) -> Self {
        Self {
            id,
            owner,
            stop: watch::channel(Stop::None).0,
            permits: Arc::new(Semaphore::new(2)),
            outstanding: Mutex::default(),
            send,
        }
    }

    pub fn stop(&self, reason: Stop) {
        self.stop.send_if_modified(|current| {
            if *current == Stop::None || (*current != Stop::Close && reason == Stop::Close) {
                *current = reason;
                true
            } else {
                false
            }
        });
        self.permits.close();
        self.outstanding
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    pub fn ack(&self, sequence: u32) {
        self.outstanding
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&sequence);
    }

    pub fn emit(&self, event: QueryEvent) -> bool {
        if (self.send)(event) {
            true
        } else {
            self.stop(Stop::Close);
            false
        }
    }

    async fn rows(&self, sequence: u32, rows: Vec<Vec<Option<String>>>) -> bool {
        let Ok(permit) = self.permits.clone().acquire_owned().await else {
            return false;
        };
        self.outstanding
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(sequence, permit);
        if *self.stop.borrow() != Stop::None {
            self.ack(sequence);
            return false;
        }
        self.emit(QueryEvent::Rows {
            run_id: self.id.clone(),
            result_index: 0,
            batch_seq: sequence,
            rows,
            emitted_at_ms: (sequence == 0).then(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            }),
        })
    }
}

#[derive(Default)]
struct Progress {
    displayed: u32,
    truncated: bool,
    affected: Option<u64>,
}

async fn receive_query(
    connection: &PgConnection,
    run: &Run,
    sql: &str,
    progress: &mut Progress,
    dispatched: &AtomicBool,
) -> Result<(), tokio_postgres::Error> {
    let mut notices = connection.notices.subscribe();
    dispatched.store(true, Ordering::Relaxed);
    let stream = connection.client.simple_query_raw(sql).await?;
    tokio::pin!(stream);
    let mut batch = Vec::with_capacity(BATCH_ROWS);
    let mut sequence = 0;
    let mut bytes = 0usize;
    loop {
        tokio::select! {
            message = notices.recv() => {
                if let Ok(message) = message { run.emit(QueryEvent::Message { run_id: run.id.clone(), message }); }
            }
            item = stream.next() => {
                let Some(item) = item else { break };
                match item? {
                    SimpleQueryMessage::RowDescription(columns) => {
                        let columns = columns.iter().map(|column| column.name().to_owned()).collect();
                        run.emit(QueryEvent::ResultStarted { run_id: run.id.clone(), result_index: 0, columns });
                    }
                    SimpleQueryMessage::Row(row) => {
                        if progress.truncated || *run.stop.borrow() != Stop::None { continue; }
                        if progress.displayed as usize + batch.len() == ROW_LIMIT { progress.truncated = true; continue; }
                        let values: Vec<_> = (0..row.len()).map(|index| row.get(index).map(str::to_owned)).collect();
                        // Each batch also includes the event envelope and separators between rows.
                        let row_bytes = serde_json::to_vec(&values).map_or(BYTE_LIMIT, |encoded| encoded.len() + 1);
                        let envelope = if batch.is_empty() { 160 } else { 0 };
                        if bytes.saturating_add(row_bytes + envelope) > BYTE_LIMIT { progress.truncated = true; continue; }
                        bytes += row_bytes + envelope;
                        batch.push(values);
                        if sequence == 0 || batch.len() == BATCH_ROWS {
                            flush(run, &mut batch, &mut sequence, progress).await;
                        }
                    }
                    SimpleQueryMessage::CommandComplete(affected) => progress.affected = Some(affected),
                    _ => (),
                }
            }
        }
    }
    flush(run, &mut batch, &mut sequence, progress).await;
    Ok(())
}

async fn flush(
    run: &Run,
    batch: &mut Vec<Vec<Option<String>>>,
    sequence: &mut u32,
    progress: &mut Progress,
) {
    if batch.is_empty() {
        return;
    }
    let rows = std::mem::replace(batch, Vec::with_capacity(BATCH_ROWS));
    let count = rows.len() as u32;
    if run.rows(*sequence, rows).await {
        progress.displayed += count;
    }
    *sequence += 1;
}

fn sql_error(error: &tokio_postgres::Error, sql: &str) -> AppError {
    let Some(database) = error.as_db_error() else {
        return AppError::new(
            "network",
            "The PostgreSQL session ended before the query finished.",
            true,
        );
    };
    let mut result = AppError::new("query", database.message(), false);
    result.details = Some(format!("SQLSTATE {}", database.code().code()));
    if let Some(ErrorPosition::Original(position)) = database.position() {
        result.sql_position = Some(editor_position(sql, 0, *position));
    }
    result
}

pub(crate) async fn execute(connection: &PgConnection, run: &Run, sql: &str) -> (QueryEvent, bool) {
    let started = Instant::now();
    let mut progress = Progress::default();
    let mut signal = run.stop.subscribe();
    let dispatched = AtomicBool::new(false);
    let (status, error, closed) = {
        let query = receive_query(connection, run, sql, &mut progress, &dispatched);
        tokio::pin!(query);
        let event = tokio::select! {
            biased;
            reason = signal.wait_for(|reason| *reason != Stop::None) => Err(reason.map_or(Stop::Close, |reason| *reason)),
            result = &mut query => Ok(result),
            _ = sleep(QUERY_TIMEOUT) => { run.stop(Stop::Timeout); Err(Stop::Timeout) }
        };
        match event {
            Ok(result) => outcome(result, sql, connection.client.is_closed()),
            Err(Stop::Close) => {
                if dispatched.load(Ordering::Relaxed) {
                    let _ = timeout(CANCEL_TIMEOUT, connection.cancel()).await;
                }
                (RunStatus::Disconnected, None, true)
            }
            Err(_) if !dispatched.load(Ordering::Relaxed) => (RunStatus::Cancelled, None, false),
            Err(stop) => {
                let (_, result) = tokio::join!(
                    timeout(CANCEL_TIMEOUT, connection.cancel()),
                    timeout(CANCEL_TIMEOUT, &mut query)
                );
                let confirmed = matches!(&result, Ok(Err(error)) if error.code() == Some(&SqlState::QUERY_CANCELED));
                // The cancel socket has no acknowledgement. Even SQLSTATE 57014 can
                // come from a timeout or another client, so retire this connection.
                if *run.stop.borrow() == Stop::Close {
                    (RunStatus::Disconnected, None, true)
                } else if confirmed {
                    (
                        RunStatus::Cancelled,
                        (stop == Stop::Timeout).then(timeout_error),
                        true,
                    )
                } else if matches!(result, Ok(Ok(()))) {
                    (RunStatus::Succeeded, None, true)
                } else if stop == Stop::Timeout {
                    (RunStatus::Failed, Some(timeout_error()), true)
                } else {
                    (
                        RunStatus::Disconnected,
                        Some(AppError::new(
                            "cancel_unconfirmed",
                            "The server did not confirm cancellation. The session was closed.",
                            true,
                        )),
                        true,
                    )
                }
            }
        }
    };
    (
        finished(run, status, started, &progress, error, closed),
        closed,
    )
}

fn timeout_error() -> AppError {
    AppError::new(
        "timeout",
        "The query exceeded its 120-second time limit.",
        true,
    )
}

fn outcome(
    result: Result<(), tokio_postgres::Error>,
    sql: &str,
    closed: bool,
) -> (RunStatus, Option<AppError>, bool) {
    match result {
        Ok(()) => (RunStatus::Succeeded, None, closed),
        Err(error) if closed || error.is_closed() => {
            (RunStatus::Disconnected, Some(sql_error(&error, sql)), true)
        }
        Err(error) => (RunStatus::Failed, Some(sql_error(&error, sql)), false),
    }
}

fn finished(
    run: &Run,
    status: RunStatus,
    started: Instant,
    progress: &Progress,
    error: Option<AppError>,
    session_closed: bool,
) -> QueryEvent {
    QueryEvent::Finished {
        run_id: run.id.clone(),
        status,
        elapsed_ms: started.elapsed().as_millis() as u64,
        truncated: progress.truncated,
        displayed_rows: progress.displayed,
        affected_rows: progress.affected.map(|value| value.to_string()),
        error,
        session_closed,
    }
}
