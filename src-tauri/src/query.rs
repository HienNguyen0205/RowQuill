use crate::{
    deadline::remaining,
    error::AppError,
    postgres::connection::{PgConnection, commit_was_rejected},
    profiles::Engine,
    session::SessionObserver,
    sql_span::{editor_position, starts_commit},
    transaction_events::{TxEvent, TxKind, TxOutcome, TxTimeline},
};
use futures_util::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ops::Range,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{
        OwnedSemaphorePermit, Semaphore,
        broadcast::{self, error::RecvError, error::TryRecvError},
        watch,
    },
    time::{sleep, timeout},
};
use tokio_postgres::{
    SimpleQueryMessage,
    error::{ErrorPosition, SqlState},
};

pub const ROW_LIMIT: usize = 10_000;
pub const BATCH_ROWS: usize = 256;
const BYTE_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Succeeded,
    Failed,
    Cancelled,
    Disconnected,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum QueryMode {
    #[default]
    Statement,
    Script,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatus {
    Idle,
    InTransaction,
    FailedTransaction,
    Unknown,
    Disconnected,
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QueryEvent {
    Started {
        run_id: String,
        timeout_seconds: u64,
        deadline_at_ms: u64,
    },
    Transaction {
        run_id: String,
        event: TxEvent,
    },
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
        /// Row in this batch and column of each binary value, which `rows` shows as hex.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        binary: Vec<(u32, u32)>,
        /// Row in this batch and ordinal of projected values.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        masked: Vec<(u32, u32)>,
        #[serde(skip_serializing_if = "Option::is_none")]
        emitted_at_ms: Option<u64>,
    },
    Message {
        run_id: String,
        message: String,
    },
    ResultCompleted {
        run_id: String,
        result_index: u32,
        affected_rows: String,
    },
    Truncated {
        run_id: String,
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
        #[serde(skip_serializing_if = "Option::is_none")]
        session_status: Option<SessionStatus>,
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
    pub timeout: Duration,
    stop: watch::Sender<Stop>,
    permits: Arc<Semaphore>,
    outstanding: Mutex<HashMap<u32, OwnedSemaphorePermit>>,
    attempted_statements: AtomicUsize,
    succeeded_statements: AtomicUsize,
    send: EventSink,
    execution_started: OnceLock<Instant>,
    transaction: Option<Mutex<TxTracking>>,
    write_permit: Option<crate::write_policy::WritePermit>,
    review_schema: Option<crate::impact::SchemaRevision>,
    dispatch_error: Mutex<Option<AppError>>,
}

struct TxTracking {
    timeline: Arc<Mutex<TxTimeline>>,
    pending: Option<PendingStatement>,
    sealed: bool,
}

struct PendingStatement {
    kind: TxKind,
    started: Instant,
    elapsed: Option<Duration>,
}

impl Run {
    pub fn new(id: String, owner: String, timeout: Duration, send: EventSink) -> Self {
        Self {
            id,
            owner,
            timeout,
            stop: watch::channel(Stop::None).0,
            permits: Arc::new(Semaphore::new(2)),
            outstanding: Mutex::default(),
            attempted_statements: AtomicUsize::new(0),
            succeeded_statements: AtomicUsize::new(0),
            send,
            execution_started: OnceLock::new(),
            transaction: None,
            write_permit: None,
            review_schema: None,
            dispatch_error: Mutex::new(None),
        }
    }

    pub(crate) fn with_write_permit(
        mut self,
        permit: Option<crate::write_policy::WritePermit>,
    ) -> Self {
        self.write_permit = permit;
        self
    }

    pub(crate) fn with_review_schema(
        mut self,
        schema: Option<crate::impact::SchemaRevision>,
    ) -> Self {
        self.review_schema = schema;
        self
    }

    /// The schema this statement was reviewed against. ROLLBACK must stay possible after any change.
    pub(crate) fn review_schema(&self, sql: &str) -> Option<&crate::impact::SchemaRevision> {
        let engine = self.write_permit.as_ref()?.engine;
        self.review_schema
            .as_ref()
            .filter(|_| !crate::console_safety::only_rollback(engine, sql))
    }

    pub(crate) fn before_statement(&self, sql: &str) -> Result<(), AppError> {
        if let Some(permit) = &self.write_permit
            && !crate::console_safety::only_rollback(permit.engine, sql)
        {
            permit.check()?;
        }
        Ok(())
    }

    pub(crate) fn refuse_dispatch(&self, error: AppError) {
        *self
            .dispatch_error
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(error);
    }

    pub(crate) fn dispatch_error(&self) -> Option<AppError> {
        self.dispatch_error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    pub(crate) fn with_timeline(mut self, timeline: Option<Arc<Mutex<TxTimeline>>>) -> Self {
        self.transaction = timeline.map(|timeline| {
            Mutex::new(TxTracking {
                timeline,
                pending: None,
                sealed: false,
            })
        });
        self
    }

    pub(crate) fn begin_execution(&self) {
        let _ = self.execution_started.set(Instant::now());
        let deadline_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .saturating_add(self.timeout)
            .as_millis() as u64;
        self.emit(QueryEvent::Started {
            run_id: self.id.clone(),
            timeout_seconds: self.timeout.as_secs(),
            deadline_at_ms,
        });
    }

    fn time_left(&self) -> Option<Duration> {
        remaining(
            self.timeout,
            self.execution_started
                .get()
                .map_or(Duration::ZERO, Instant::elapsed),
        )
    }

    pub(crate) async fn wait_deadline(&self) {
        sleep(self.time_left().unwrap_or_default()).await;
    }

    pub(crate) fn ready_to_dispatch(&self) -> bool {
        if self.stop_reason() == Stop::None && self.time_left().is_none() {
            self.stop(Stop::Timeout);
        }
        self.stop_reason() == Stop::None
    }

    pub(crate) fn tracks_transactions(&self) -> bool {
        self.transaction.as_ref().is_some_and(|tracking| {
            !tracking
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .sealed
        })
    }

    /// The read-only transaction around a protected read belongs to RowQuill, not to the user.
    pub(crate) fn skip_transaction_events(&self) {
        if let Some(tracking) = &self.transaction {
            tracking
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .sealed = true;
        }
    }

    pub(crate) fn track_statement(&self, sql: &str, engine: Engine) {
        if let Some(tracking) = &self.transaction {
            let mut tracking = tracking.lock().unwrap_or_else(|poison| poison.into_inner());
            if !tracking.sealed {
                tracking.pending = Some(PendingStatement {
                    kind: TxKind::from_sql(sql, engine),
                    started: Instant::now(),
                    elapsed: None,
                });
            }
        }
    }

    pub(crate) fn measure_statement(&self) {
        if let Some(tracking) = &self.transaction {
            let mut tracking = tracking.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(pending) = &mut tracking.pending {
                pending.elapsed = Some(pending.started.elapsed());
            }
        }
    }

    pub(crate) fn finish_statement(&self, status: SessionStatus, outcome: TxOutcome) {
        if let Some(tracking) = &self.transaction {
            let mut tracking = tracking.lock().unwrap_or_else(|poison| poison.into_inner());
            self.record_pending(&mut tracking, status, outcome);
        }
    }

    pub(crate) fn finish_pending_transaction(&self, status: SessionStatus, outcome: TxOutcome) {
        if let Some(tracking) = &self.transaction {
            let mut tracking = tracking.lock().unwrap_or_else(|poison| poison.into_inner());
            self.record_pending(&mut tracking, status, outcome);
            tracking.sealed = true;
            if status == SessionStatus::Disconnected {
                self.record_transaction(
                    &tracking,
                    TxKind::Disconnect,
                    TxOutcome::Unknown,
                    status,
                    Duration::ZERO,
                );
            }
        }
    }

    fn record_pending(&self, tracking: &mut TxTracking, status: SessionStatus, outcome: TxOutcome) {
        if let Some(pending) = tracking.pending.take() {
            let elapsed = pending.elapsed.unwrap_or_else(|| pending.started.elapsed());
            self.record_transaction(tracking, pending.kind, outcome, status, elapsed);
        }
    }

    fn record_transaction(
        &self,
        tracking: &TxTracking,
        kind: TxKind,
        outcome: TxOutcome,
        status: SessionStatus,
        elapsed: Duration,
    ) {
        let event = tracking
            .timeline
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .record(kind, outcome, status, elapsed);
        self.emit(QueryEvent::Transaction {
            run_id: self.id.clone(),
            event,
        });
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

    pub(crate) fn statement_started(&self, index: usize) {
        self.attempted_statements
            .store(index + 1, Ordering::Relaxed);
    }

    pub(crate) fn statement_succeeded(&self, index: usize) {
        self.succeeded_statements
            .store(index + 1, Ordering::Relaxed);
    }

    pub(crate) fn statement_counts(&self) -> (usize, usize) {
        (
            self.attempted_statements.load(Ordering::Relaxed),
            self.succeeded_statements.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn stop_reason(&self) -> Stop {
        *self.stop.borrow()
    }

    pub(crate) async fn stopped(&self) -> Stop {
        self.stop
            .subscribe()
            .wait_for(|reason| *reason != Stop::None)
            .await
            .map_or(Stop::Close, |reason| *reason)
    }

    pub fn emit(&self, event: QueryEvent) -> bool {
        if (self.send)(event) {
            true
        } else {
            self.stop(Stop::Close);
            false
        }
    }

    async fn rows(
        &self,
        result_index: u32,
        sequence: u32,
        rows: Vec<Vec<Option<String>>>,
        binary: Vec<(u32, u32)>,
    ) -> bool {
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
            result_index,
            batch_seq: sequence,
            rows,
            binary,
            masked: Vec::new(),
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
pub(crate) struct Progress {
    displayed: u32,
    truncated: bool,
    affected: Option<u64>,
    sequence: u32,
    bytes: usize,
}

pub(crate) struct Cells {
    pub(crate) values: Vec<Option<String>>,
    pub(crate) binary: Vec<u32>,
}

pub(crate) struct ResultBatch<'a> {
    run: &'a Run,
    progress: &'a mut Progress,
    index: u32,
    first: bool,
    rows: Vec<Vec<Option<String>>>,
    binary: Vec<(u32, u32)>,
}

impl<'a> ResultBatch<'a> {
    pub(crate) fn new(run: &'a Run, progress: &'a mut Progress, index: u32) -> Self {
        Self {
            run,
            progress,
            index,
            first: true,
            rows: Vec::with_capacity(BATCH_ROWS),
            binary: Vec::new(),
        }
    }

    pub(crate) fn start(&self, columns: Vec<String>) {
        self.run.emit(QueryEvent::ResultStarted {
            run_id: self.run.id.clone(),
            result_index: self.index,
            columns,
        });
    }

    pub(crate) async fn row(&mut self, values: impl FnOnce() -> Cells) {
        self.try_row(|| Ok::<_, std::convert::Infallible>(values()))
            .await
            .unwrap_or_else(|never| match never {});
    }

    async fn try_row<E>(&mut self, values: impl FnOnce() -> Result<Cells, E>) -> Result<(), E> {
        if self.progress.truncated || self.run.stop_reason() != Stop::None {
            return Ok(());
        }
        if self.progress.displayed as usize + self.rows.len() == ROW_LIMIT {
            self.truncate().await;
            return Ok(());
        }
        let Cells { values, binary } = values()?;
        // Account for the JSON envelope and separators as well as the values.
        let row_bytes = serde_json::to_vec(&values).map_or(BYTE_LIMIT, |encoded| encoded.len() + 1)
            + binary.len() * 16;
        let envelope = if self.rows.is_empty() { 160 } else { 0 };
        if self.progress.bytes.saturating_add(row_bytes + envelope) > BYTE_LIMIT {
            self.truncate().await;
            return Ok(());
        }
        self.progress.bytes += row_bytes + envelope;
        let row = self.rows.len() as u32;
        self.binary
            .extend(binary.into_iter().map(|column| (row, column)));
        self.rows.push(values);
        if self.first || self.rows.len() == BATCH_ROWS {
            self.flush().await;
            self.first = false;
        }
        Ok(())
    }

    // Reached once per run: `row` returns early afterwards, across all result sets.
    async fn truncate(&mut self) {
        self.progress.truncated = true;
        // Draining the rest can take long, so send the retained rows before saying so.
        self.flush().await;
        self.run.emit(QueryEvent::Truncated {
            run_id: self.run.id.clone(),
        });
    }

    pub(crate) async fn flush(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        let rows = std::mem::replace(&mut self.rows, Vec::with_capacity(BATCH_ROWS));
        let binary = std::mem::take(&mut self.binary);
        let count = rows.len() as u32;
        let sequence = self.progress.sequence;
        if self.run.rows(self.index, sequence, rows, binary).await {
            self.progress.displayed += count;
        }
        self.progress.sequence += 1;
    }

    pub(crate) async fn complete(&mut self, affected: u64) {
        self.flush().await;
        self.progress.affected = Some(affected);
        self.run.emit(QueryEvent::ResultCompleted {
            run_id: self.run.id.clone(),
            result_index: self.index,
            affected_rows: affected.to_string(),
        });
    }
}

fn notice(run: &Run, message: String) {
    run.emit(QueryEvent::Message {
        run_id: run.id.clone(),
        message,
    });
}

fn skipped_notices(run: &Run, count: u64) {
    notice(
        run,
        format!("{count} earlier server messages were skipped."),
    );
}

// The result stream can end while its last notices are still queued.
fn drain_notices(run: &Run, notices: &mut broadcast::Receiver<String>) {
    loop {
        match notices.try_recv() {
            Ok(message) => notice(run, message),
            Err(TryRecvError::Lagged(count)) => skipped_notices(run, count),
            Err(TryRecvError::Empty | TryRecvError::Closed) => return,
        }
    }
}

fn cells(row: &tokio_postgres::SimpleQueryRow) -> Result<Cells, tokio_postgres::Error> {
    let values = (0..row.len())
        .map(|index| row.try_get(index).map(|value| value.map(str::to_owned)))
        .collect::<Result<_, _>>()?;
    Ok(Cells {
        values,
        binary: vec![],
    })
}

async fn receive_query(
    connection: &PgConnection,
    run: &Run,
    sql: &str,
    result_index: u32,
    progress: &mut Progress,
) -> Result<(), tokio_postgres::Error> {
    let mut notices = connection.notices.subscribe();
    let stream = connection.client.simple_query_raw(sql).await?;
    tokio::pin!(stream);
    let mut batch = ResultBatch::new(run, progress, result_index);
    let mut described = false;
    loop {
        tokio::select! {
            message = notices.recv() => match message {
                Ok(message) => notice(run, message),
                Err(RecvError::Lagged(count)) => skipped_notices(run, count),
                // Unreachable: `connection` holds a sender for as long as we borrow it.
                Err(RecvError::Closed) => (),
            },
            item = stream.next() => {
                let Some(item) = item else { break };
                let item = match item {
                    Ok(item) => item,
                    Err(error) => {
                        batch.flush().await;
                        drain_notices(run, &mut notices);
                        return Err(error);
                    }
                };
                match item {
                    SimpleQueryMessage::RowDescription(columns) => {
                        let columns = columns.iter().map(|column| column.name().to_owned()).collect();
                        described = true;
                        batch.start(columns);
                    }
                    SimpleQueryMessage::Row(row) => {
                        if let Err(error) = batch.try_row(|| cells(&row)).await {
                            batch.flush().await;
                            drain_notices(run, &mut notices);
                            return Err(error);
                        }
                    }
                    SimpleQueryMessage::CommandComplete(affected) => {
                        if !described {
                            batch.start(vec![]);
                        }
                        batch.complete(affected).await;
                    }
                    _ => (),
                }
            }
        }
    }
    batch.flush().await;
    drain_notices(run, &mut notices);
    Ok(())
}

fn sql_error(error: &tokio_postgres::Error, sql: &str) -> AppError {
    let Some(database) = error.as_db_error() else {
        use std::error::Error as _;
        if error
            .source()
            .is_some_and(|cause| cause.is::<std::str::Utf8Error>())
        {
            return AppError::new(
                "result_encoding",
                "The result contains text that is not UTF-8. Run SET client_encoding = 'UTF8' and try again.",
                false,
            );
        }
        if !error.is_closed() && error.source().is_none() {
            return AppError::new(
                "copy_stream",
                "The server requested a COPY data stream the console cannot handle. The session was closed.",
                false,
            );
        }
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

#[allow(clippy::too_many_arguments)]
async fn receive_script(
    connection: &PgConnection,
    observer: &SessionObserver,
    run: &Run,
    sql: &str,
    ranges: &[Range<usize>],
    progress: &mut Progress,
    dispatch: &Dispatch,
    read_only: bool,
) -> Result<bool, (tokio_postgres::Error, usize)> {
    if read_only {
        if !run.ready_to_dispatch() {
            return Ok(false);
        }
        dispatch.started.store(true, Ordering::Relaxed);
        connection
            .client
            .batch_execute("BEGIN READ ONLY")
            .await
            .map_err(|error| (error, 0))?;
    }
    for (index, range) in ranges.iter().enumerate() {
        if !run.ready_to_dispatch() {
            return Ok(false);
        }
        let statement = &sql[range.clone()];
        if let Some(schema) = run.review_schema(statement)
            && let Err(error) =
                schema.check(crate::impact::postgres_schema_revision(&connection.client).await)
        {
            run.refuse_dispatch(error);
            return Ok(false);
        }
        if let Err(error) = run.before_statement(statement) {
            run.refuse_dispatch(error);
            return Ok(false);
        }
        if !run.ready_to_dispatch() {
            return Ok(false);
        }
        run.track_statement(statement, Engine::Postgres);
        dispatch
            .commit_pending
            .store(starts_commit(statement), Ordering::Relaxed);
        dispatch.started.store(true, Ordering::Relaxed);
        run.statement_started(index);
        let result = receive_query(connection, run, statement, index as u32, progress).await;
        run.measure_statement();
        result.map_err(|error| (error, index))?;
        run.statement_succeeded(index);
        dispatch.commit_pending.store(false, Ordering::Relaxed);
        // The session reads the final statement's state when it publishes the run outcome.
        if index + 1 < ranges.len() && run.tracks_transactions() && run.stop_reason() == Stop::None
        {
            let status = observer.status(connection).await;
            run.finish_statement(status, TxOutcome::Succeeded);
        }
    }
    Ok(true)
}

#[derive(Default)]
struct Dispatch {
    started: AtomicBool,
    commit_pending: AtomicBool,
}

pub(crate) async fn execute(
    connection: &PgConnection,
    observer: &SessionObserver,
    run: &Run,
    sql: &str,
    ranges: &[Range<usize>],
    read_only: bool,
) -> (QueryEvent, bool) {
    let started = Instant::now();
    let mut progress = Progress::default();
    let mut signal = run.stop.subscribe();
    let dispatch = Dispatch::default();
    let (mut status, mut error, mut closed) = {
        let query = receive_script(
            connection,
            observer,
            run,
            sql,
            ranges,
            &mut progress,
            &dispatch,
            read_only,
        );
        tokio::pin!(query);
        let event = tokio::select! {
            biased;
            reason = signal.wait_for(|reason| *reason != Stop::None) => Err(reason.map_or(Stop::Close, |reason| *reason)),
            result = &mut query => Ok(result),
            _ = run.wait_deadline() => { run.stop(Stop::Timeout); Err(Stop::Timeout) }
        };
        match event {
            Ok(Err((error, _)))
                if dispatch.commit_pending.load(Ordering::Relaxed)
                    && !commit_was_rejected(&error) =>
            {
                commit_unknown()
            }
            Ok(Err((error, index))) => {
                outcome(error, sql, &ranges[index], connection.client.is_closed())
            }
            Ok(Ok(true)) => (RunStatus::Succeeded, None, connection.client.is_closed()),
            Ok(Ok(false)) => match *run.stop.borrow() {
                Stop::Close => (RunStatus::Disconnected, None, true),
                Stop::Timeout => (RunStatus::Failed, Some(timeout_error(run.timeout)), true),
                // The next statement was refused before it was sent. The session can still roll back.
                Stop::None => (RunStatus::Failed, None, connection.client.is_closed()),
                Stop::Cancel => (
                    RunStatus::Cancelled,
                    None,
                    dispatch.started.load(Ordering::Relaxed),
                ),
            },
            Err(Stop::Close) => {
                if dispatch.started.load(Ordering::Relaxed) {
                    let _ = timeout(CANCEL_TIMEOUT, connection.cancel()).await;
                }
                if dispatch.commit_pending.load(Ordering::Relaxed) {
                    commit_unknown()
                } else {
                    (RunStatus::Disconnected, None, true)
                }
            }
            Err(Stop::Timeout) if !dispatch.started.load(Ordering::Relaxed) => {
                (RunStatus::Failed, Some(timeout_error(run.timeout)), false)
            }
            Err(_) if !dispatch.started.load(Ordering::Relaxed) => {
                (RunStatus::Cancelled, None, false)
            }
            Err(stop) => {
                let (_, result) = tokio::join!(
                    timeout(CANCEL_TIMEOUT, connection.cancel()),
                    timeout(CANCEL_TIMEOUT, &mut query)
                );
                let confirmed = matches!(&result, Ok(Err((error, _))) if error.code() == Some(&SqlState::QUERY_CANCELED));
                // The cancel socket has no acknowledgement. Even SQLSTATE 57014 can
                // come from a timeout or another client, so retire this connection.
                if dispatch.commit_pending.load(Ordering::Relaxed)
                    && !matches!(&result, Ok(Err((error, _))) if commit_was_rejected(error))
                {
                    commit_unknown()
                } else if *run.stop.borrow() == Stop::Close {
                    (RunStatus::Disconnected, None, true)
                } else if confirmed {
                    (
                        if stop == Stop::Timeout {
                            RunStatus::Failed
                        } else {
                            RunStatus::Cancelled
                        },
                        (stop == Stop::Timeout).then(|| timeout_error(run.timeout)),
                        true,
                    )
                } else if matches!(result, Ok(Ok(true))) {
                    (RunStatus::Succeeded, None, true)
                } else if matches!(result, Ok(Ok(false))) && stop == Stop::Cancel {
                    (RunStatus::Cancelled, None, true)
                } else if stop == Stop::Timeout {
                    (RunStatus::Failed, Some(timeout_error(run.timeout)), true)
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
    if read_only
        && !closed
        && dispatch.started.load(Ordering::Relaxed)
        && !matches!(
            timeout(CANCEL_TIMEOUT, connection.client.batch_execute("ROLLBACK")).await,
            Ok(Ok(()))
        )
    {
        status = RunStatus::Disconnected;
        error.get_or_insert_with(crate::console_safety::read_only_session_error);
        closed = true;
    }
    (
        finished(run, status, started, &progress, error, closed),
        closed,
    )
}

fn commit_unknown() -> (RunStatus, Option<AppError>, bool) {
    (
        RunStatus::Disconnected,
        Some(AppError::new(
            "commit_unknown",
            "PostgreSQL did not confirm the commit. Verify the database before retrying.",
            false,
        )),
        true,
    )
}

pub(crate) fn timeout_message(limit: Duration) -> String {
    format!(
        "The query exceeded its {}-second time limit.",
        limit.as_secs()
    )
}

fn timeout_error(limit: Duration) -> AppError {
    AppError::new("timeout", timeout_message(limit), true)
}

fn outcome(
    error: tokio_postgres::Error,
    sql: &str,
    range: &Range<usize>,
    closed: bool,
) -> (RunStatus, Option<AppError>, bool) {
    let mut problem = sql_error(&error, &sql[range.clone()]);
    let closed = closed || error.is_closed() || problem.code == "copy_stream";
    if let Some(position) = &mut problem.sql_position {
        *position += sql[..range.start].encode_utf16().count() as u32;
    }
    (
        if closed {
            RunStatus::Disconnected
        } else {
            RunStatus::Failed
        },
        Some(problem),
        closed,
    )
}

pub(crate) async fn contained(
    run: &Run,
    work: impl Future<Output = (QueryEvent, bool)>,
) -> (QueryEvent, bool) {
    let started = Instant::now();
    match AssertUnwindSafe(work).catch_unwind().await {
        Ok(result) => result,
        Err(_) => (
            finished(
                run,
                RunStatus::Failed,
                started,
                &Progress::default(),
                Some(AppError::new(
                    "internal",
                    "RowQuill hit an internal error during this query and closed the session. Verify the database before repeating a write.",
                    false,
                )),
                true,
            ),
            true,
        ),
    }
}

pub(crate) fn finished(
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
        session_status: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panic_becomes_a_failed_run_that_closes_the_session() {
        let run = Run::new(
            "run".into(),
            "owner".into(),
            Duration::from_secs(1),
            Box::new(|_| true),
        );
        let (event, closed) = contained(&run, async { panic!("boom") }).await;
        assert!(closed);
        let QueryEvent::Finished {
            status,
            error,
            session_closed,
            ..
        } = event
        else {
            panic!("expected a finished event");
        };
        assert_eq!(status, RunStatus::Failed);
        assert_eq!(error.unwrap().code, "internal");
        assert!(session_closed);
    }

    #[test]
    fn drained_notices_report_what_the_buffer_dropped() {
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink = received.clone();
        let run = Run::new(
            "run".into(),
            "owner".into(),
            Duration::from_secs(120),
            Box::new(move |event| {
                if let QueryEvent::Message { message, .. } = event {
                    sink.lock().unwrap().push(message);
                }
                true
            }),
        );
        let (send, mut notices) = broadcast::channel(2);
        for message in ["a", "b", "c", "d", "e"] {
            send.send(message.to_owned()).unwrap();
        }
        drain_notices(&run, &mut notices);
        assert_eq!(
            *received.lock().unwrap(),
            ["3 earlier server messages were skipped.", "d", "e"]
        );
    }
}
