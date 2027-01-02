use super::plan;
use super::{Access, child, hex_bytes, page_query, qualified, table_page, unavailable};
use crate::postgres::explain::{self, ExplainMode, PlanNode};
use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
    postgres::{
        connection::ConnectionTest,
        details::{ForeignKey, ObjectDetails},
        table::{Column, RowIdentity, TableBrowseRequest, TablePage, TableRow},
    },
    profiles::{ConnectionProfile, Engine, TlsOptions},
    query::{self, Progress, ResultBatch, Run, RunStatus, SessionStatus, Stop},
    sql_span::{starts_commit, utf16_offset},
    transaction_events::TxOutcome,
};
use mysql_async::{
    Conn, DriverError, Error, Opts, OptsBuilder, Params, QueryResult, Row, SslOpts, Value,
    consts::{ColumnType, StatusFlags},
    prelude::{Protocol, Queryable},
};
use rustls::{RootCertStore, pki_types::CertificateDer};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::{sync::Mutex, time::timeout};

// mysql_async fails the whole connection on the first root it cannot read.
fn usable_roots(certificates: Vec<CertificateDer<'static>>) -> Vec<Vec<u8>> {
    certificates
        .into_iter()
        .filter(|certificate| RootCertStore::empty().add(certificate.clone()).is_ok())
        .map(|certificate| certificate.to_vec())
        .collect()
}

fn options(profile: &ConnectionProfile, password: Option<&str>) -> Opts {
    let ssl = match &profile.tls {
        TlsOptions::Disabled => None,
        TlsOptions::VerifyFull { ca_pem } => Some(
            SslOpts::default().with_root_certs(
                usable_roots(rustls_native_certs::load_native_certs().certs)
                    .into_iter()
                    .chain(ca_pem.iter().map(|pem| pem.as_bytes().to_vec()))
                    .map(Into::into)
                    .collect(),
            ),
        ),
    };
    OptsBuilder::default()
        .ip_or_hostname(profile.host.clone())
        .tcp_port(profile.port)
        .user(Some(profile.user.clone()))
        .pass(password.map(str::to_owned))
        .db_name(Some(profile.database.clone()))
        .prefer_socket(false)
        .ssl_opts(ssl)
        .init(vec!["SET NAMES utf8mb4"])
        .into()
}

fn connect_error(error: Error) -> AppError {
    if matches!(&error, Error::Server(server) if matches!(server.code, 1044 | 1045 | 1698 | 3118)) {
        return AppError::new(
            "mysql_authentication",
            "MySQL rejected the login. Check the user, password and database permissions.",
            false,
        );
    }
    if matches!(&error, Error::Server(server) if server.code == 1049) {
        return AppError::new(
            "mysql_database",
            "The configured MySQL database does not exist.",
            false,
        );
    }
    let tls_error = matches!(
        &error,
        Error::Io(mysql_async::IoError::Tls(_))
            | Error::Driver(mysql_async::DriverError::NoClientSslFlagFromServer)
    ) || matches!(&error, Error::Io(mysql_async::IoError::Io(io)) if io.get_ref().is_some_and(|source| source.is::<rustls::Error>()));
    if tls_error {
        return AppError::new(
            "tls",
            "TLS verification failed. Check the server name, certificate and trusted CA.",
            true,
        );
    }
    AppError::new(
        "mysql_network",
        "Could not connect to MySQL. Check the host, port and network.",
        true,
    )
}

async fn connect(opts: Opts, seconds: u16) -> Result<Conn, AppError> {
    timeout(Duration::from_secs(seconds.into()), Conn::new(opts))
        .await
        .map_err(|_| AppError::new("mysql_timeout", "The MySQL connection timed out.", true))?
        .map_err(connect_error)
}

/// Connects for a single read that the server stops itself, even after the app gave up.
async fn connect_read(
    profile: &ConnectionProfile,
    password: Option<&str>,
    statement_seconds: u16,
) -> Result<Conn, AppError> {
    let mut conn = connect(options(profile, password), profile.connect_timeout_seconds).await?;
    conn.query_drop(format!(
        "SET SESSION lock_wait_timeout = 4, SESSION max_execution_time = {}",
        u32::from(statement_seconds) * 1000
    ))
    .await
    .map_err(|error| query_error(&error))?;
    Ok(conn)
}

fn parameter_error(error: &Error) -> bool {
    matches!(
        error,
        Error::Driver(DriverError::StmtParamsMismatch { .. } | DriverError::MixedParams)
    )
}

fn fatal_query_error(error: &Error) -> bool {
    !parameter_error(error) && error.is_fatal()
}

pub(crate) fn query_error(error: &Error) -> AppError {
    match error {
        error if parameter_error(error) => AppError::new(
            "mysql_parameters",
            "This SQL contains placeholders such as ? or :name. Replace them with values before running it.",
            false,
        ),
        Error::Server(server) => {
            let mut problem = AppError::new("mysql_query", server.message.clone(), false);
            problem.details = Some(format!("MySQL {} · SQLSTATE {}", server.code, server.state));
            problem
        }
        _ => AppError::new(
            "mysql_network",
            "The MySQL connection closed before the query finished.",
            true,
        ),
    }
}

/// Whether the server answered COMMIT with an error that leaves nothing committed.
/// Any other error, such as a shutdown in progress, leaves the outcome unknown.
pub(crate) fn commit_was_rejected(error: &Error) -> bool {
    // 1290: the server turned read-only. 3100: a replication plugin refused the transaction.
    matches!(error, Error::Server(server) if matches!(server.code, 1290 | 3100)
        || (server.state.starts_with("40") && server.state != "40003"))
}

pub(crate) async fn connect_profile(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<Conn, AppError> {
    connect(options(profile, password), profile.connect_timeout_seconds).await
}

async fn kill_query(opts: Opts, id: u32) -> Result<(), Error> {
    let mut conn = Conn::new(opts).await?;
    conn.query_drop(format!("KILL QUERY {id}")).await
}

/// Kills the statement if dropped before `disarm`: dropping the connection alone reads every remaining row first.
pub(crate) struct CancelRead(Option<(Opts, u32)>);

impl CancelRead {
    pub(crate) fn new(conn: &Conn) -> Self {
        // Cloned options share the connection's copy of the password.
        Self(Some((conn.opts().clone(), conn.id())))
    }

    pub(crate) fn disarm(&mut self) {
        self.0.take();
    }
}

impl Drop for CancelRead {
    fn drop(&mut self) {
        if let Some((opts, id)) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            // The kill needs a new connection, which can take seconds; CANCEL_TIMEOUT leaves room for it.
            runtime.spawn(async move {
                let _ = timeout(query::CANCEL_TIMEOUT, kill_query(opts, id)).await;
            });
        }
    }
}

pub(super) async fn test(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<ConnectionTest, AppError> {
    let mut conn = connect(options(profile, password), profile.connect_timeout_seconds).await?;
    let (server_version, database) = timeout(
        Duration::from_secs(5),
        conn.query_first::<(String, String), _>("SELECT VERSION(), DATABASE()"),
    )
    .await
    .map_err(|_| {
        AppError::new(
            "mysql_timeout",
            "The MySQL connection test timed out.",
            true,
        )
    })?
    .map_err(|error| query_error(&error))?
    .ok_or_else(unavailable)?;
    Ok(ConnectionTest {
        server_version,
        database,
    })
}

pub(crate) struct Session {
    conn: Mutex<Conn>,
    cancel_opts: Opts,
    id: u32,
}

impl Session {
    pub(crate) async fn open(
        profile: &ConnectionProfile,
        password: Option<&str>,
        preview: bool,
    ) -> Result<Self, AppError> {
        let opts = options(profile, password);
        let mut conn = connect(opts.clone(), profile.connect_timeout_seconds).await?;
        if preview {
            timeout(
                Duration::from_secs(5),
                conn.query_drop("SET SESSION TRANSACTION READ ONLY"),
            )
            .await
            .map_err(|_| {
                AppError::new(
                    "mysql_timeout",
                    "The MySQL preview session timed out.",
                    true,
                )
            })?
            .map_err(|error| query_error(&error))?;
        }
        let id = conn.id();
        Ok(Self {
            conn: Mutex::new(conn),
            cancel_opts: opts,
            id,
        })
    }

    pub(crate) async fn status(&self) -> SessionStatus {
        let mut conn = self.conn.lock().await;
        connection_status(&mut conn).await
    }

    pub(crate) async fn target_identity(
        &self,
        profile: &ConnectionProfile,
    ) -> crate::targets::TargetIdentity {
        crate::targets::mysql(&mut *self.conn.lock().await, profile).await
    }

    #[cfg(feature = "desktop")]
    pub(crate) async fn ping(&self) -> bool {
        let mut conn = self.conn.lock().await;
        matches!(
            timeout(Duration::from_secs(4), conn.ping()).await,
            Ok(Ok(()))
        )
    }

    pub(crate) async fn cancel(&self) -> Result<(), Error> {
        kill_query(self.cancel_opts.clone(), self.id).await
    }

    pub(crate) async fn impact(
        &self,
        plan: Option<crate::impact::ReadPreview>,
        deadline: Instant,
    ) -> (
        Result<(crate::impact::SchemaRevision, crate::impact::RawImpact), AppError>,
        bool,
    ) {
        use crate::impact::{self, ImpactLimitation, RawImpact};
        let deadline = tokio::time::Instant::from_std(deadline);
        let mut conn = self.conn.lock().await;
        let revision =
            match tokio::time::timeout_at(deadline, impact::mysql_schema_revision(&mut conn)).await
            {
                Ok(Ok(revision)) => revision,
                Ok(Err(error)) => return (Err(error), false),
                Err(_) => {
                    let _ = timeout(query::CANCEL_TIMEOUT, self.cancel()).await;
                    return (Err(impact::timed_out()), true);
                }
            };
        let Some(plan) = plan else {
            return (
                Ok((
                    revision,
                    RawImpact::unknown(ImpactLimitation::UnpredictableSql),
                )),
                false,
            );
        };
        let read = impact::mysql_preview(&mut conn, &plan);
        tokio::pin!(read);
        match tokio::time::timeout_at(deadline, &mut read).await {
            Ok(result) => (
                Ok((
                    revision,
                    result.unwrap_or_else(|_| RawImpact::unknown(ImpactLimitation::CannotRead)),
                )),
                false,
            ),
            Err(_) => {
                let cancelled = matches!(
                    timeout(query::CANCEL_TIMEOUT, self.cancel()).await,
                    Ok(Ok(()))
                );
                let drained = cancelled && timeout(query::CANCEL_TIMEOUT, &mut read).await.is_ok();
                (
                    Ok((revision, RawImpact::unknown(ImpactLimitation::Timeout))),
                    !drained,
                )
            }
        }
    }

    /// Whether this session reads a backslash in a string as an escape, or `None` if it is gone.
    pub(crate) async fn backslash_escapes(&self) -> Option<bool> {
        let mut conn = self.conn.lock().await;
        // Ping for current flags: a failed statement or PREPARE can leave none or old ones.
        timeout(Duration::from_secs(4), conn.ping())
            .await
            .ok()?
            .ok()?;
        let flags = conn.last_ok_packet()?.status_flags();
        Some(!flags.contains(StatusFlags::SERVER_STATUS_NO_BACKSLASH_ESCAPES))
    }

    pub(crate) async fn explain(
        &self,
        run: &Run,
        sql: &str,
        mode: ExplainMode,
    ) -> (Result<PlanNode, AppError>, bool) {
        let read = async {
            let mut conn = self.conn.lock().await;
            let kind = match mode {
                ExplainMode::Plan => "FORMAT=TREE",
                ExplainMode::Analyze => "ANALYZE",
            };
            let stmt = conn.prep(format!("EXPLAIN {kind}\n{sql}")).await?;
            // KILL QUERY does nothing between PREPARE and EXECUTE.
            if run.stop_reason() != Stop::None {
                return Ok(Err(explain::cancelled()));
            }
            let text = conn.exec_first(&stmt, ()).await;
            conn.close(stmt).await?;
            let text: Option<String> = text?;
            let Some(text) = text else {
                return Ok(Err(plan::unreadable()));
            };
            if text.trim() != "-> <not executable by iterator executor>" {
                return Ok(plan::mysql_tree(&text));
            }
            if mode == ExplainMode::Analyze {
                return Ok(Err(AppError::new(
                    "explain_analyze",
                    "MySQL cannot analyze an UPDATE or DELETE on one table. Use Explain instead.",
                    false,
                )));
            }
            let stmt = conn
                .prep(format!("EXPLAIN FORMAT=TRADITIONAL\n{sql}"))
                .await?;
            let rows = conn.exec(&stmt, ()).await;
            conn.close(stmt).await?;
            let rows: Vec<Row> = rows?;
            let nodes = rows
                .into_iter()
                .map(|row| {
                    let field = |key: &str| row.get_opt::<String, _>(key).and_then(Result::ok);
                    PlanNode {
                        node_type: format!(
                            "{} ({})",
                            field("select_type").unwrap_or_default(),
                            field("type").unwrap_or_default()
                        ),
                        relation_name: field("table"),
                        index_name: field("key"),
                        plan_rows: row
                            .get_opt::<u64, _>("rows")
                            .and_then(Result::ok)
                            .map(|n| n as f64),
                        ..Default::default()
                    }
                })
                .collect();
            Ok(plan::root(nodes))
        };
        match read.await {
            Ok(result) => (result, false),
            Err(error) => (Err(query_error(&error)), fatal_query_error(&error)),
        }
    }

    pub(crate) async fn execute(
        &self,
        run: &Run,
        sql: &str,
        ranges: &[Range<usize>],
        read_only: bool,
    ) -> (query::QueryEvent, bool) {
        let started = Instant::now();
        let committing = AtomicBool::new(false);
        let mut progress = Progress::default();
        let mut conn = self.conn.lock().await;
        let problem_at = |error: &Error, index: usize| {
            let mut problem = query_error(error);
            if ranges.len() > 1 {
                problem.sql_position = Some(utf16_offset(&sql[..ranges[index].start]));
            }
            Some(problem)
        };
        let (status, problem, closed) = if run.ready_to_dispatch() {
            let stream = async {
                if read_only
                    && let Err(error) = conn.query_drop("START TRANSACTION READ ONLY").await
                {
                    return (Err((error, 0)), true);
                }
                let (result, closed) =
                    receive_script(&mut conn, run, sql, ranges, &mut progress, &committing).await;
                if read_only
                    && !closed
                    && let Err(error) = conn.query_drop("ROLLBACK").await
                {
                    return (result.and(Err((error, ranges.len() - 1))), true);
                }
                (result, closed)
            };
            tokio::pin!(stream);
            let result = tokio::select! {
                biased;
                reason = run.stopped() => Err(reason),
                result = &mut stream => Ok(result),
                _ = run.wait_deadline() => { run.stop(Stop::Timeout); Err(Stop::Timeout) },
            };
            match result {
                Ok((Ok(true), closed)) => (RunStatus::Succeeded, None, closed),
                Ok((Ok(false), closed)) => stopped(run, closed),
                Ok((Err((error, _)), _))
                    if fatal_query_error(&error) && committing.load(Ordering::Relaxed) =>
                {
                    unknown_commit()
                }
                Ok((Err((error, index)), closed)) => (
                    if fatal_query_error(&error) {
                        RunStatus::Disconnected
                    } else {
                        RunStatus::Failed
                    },
                    problem_at(&error, index),
                    closed,
                ),
                Err(_) => {
                    // Keep the target reserved until the separate KILL command and the original query settle.
                    let (_, drained) = tokio::join!(
                        timeout(query::CANCEL_TIMEOUT, self.cancel()),
                        timeout(query::CANCEL_TIMEOUT, &mut stream)
                    );
                    if committing.load(Ordering::Relaxed)
                        && !matches!(&drained, Ok((Ok(_) | Err((Error::Server(_), _)), _)))
                    {
                        unknown_commit()
                    } else if run.stop_reason() == Stop::Close {
                        (RunStatus::Disconnected, None, true)
                    } else {
                        match drained {
                            Ok((Ok(true), _)) => (RunStatus::Succeeded, None, true),
                            Ok((Ok(false), _)) => stopped(run, true),
                            Ok((Err((Error::Server(server), _)), _)) if server.code == 1317 => {
                                stopped(run, true)
                            }
                            Ok((Err((error @ Error::Server(_), index)), _)) => {
                                (RunStatus::Failed, problem_at(&error, index), true)
                            }
                            _ => (
                                RunStatus::Disconnected,
                                Some(AppError::new(
                                    "cancel_unconfirmed",
                                    "MySQL did not confirm cancellation. The session was closed. Verify the database before repeating a write.",
                                    false,
                                )),
                                true,
                            ),
                        }
                    }
                }
            }
        } else {
            stopped(run, false)
        };
        (
            query::finished(run, status, started, &progress, problem, closed),
            closed,
        )
    }
}

async fn connection_status(conn: &mut Conn) -> SessionStatus {
    // A server error discards the last OK packet, so ping to get fresh status flags.
    if conn.last_ok_packet().is_none()
        && !matches!(
            timeout(Duration::from_secs(4), conn.ping()).await,
            Ok(Ok(()))
        )
    {
        return SessionStatus::Disconnected;
    }
    if conn.last_ok_packet().is_some_and(|packet| {
        packet
            .status_flags()
            .contains(StatusFlags::SERVER_STATUS_IN_TRANS)
    }) {
        SessionStatus::InTransaction
    } else {
        SessionStatus::Idle
    }
}

fn stopped(run: &Run, closed: bool) -> (RunStatus, Option<AppError>, bool) {
    match run.stop_reason() {
        Stop::Close => (RunStatus::Disconnected, None, true),
        Stop::Timeout => (
            RunStatus::Failed,
            Some(AppError::new(
                "mysql_timeout",
                query::timeout_message(run.timeout),
                false,
            )),
            closed,
        ),
        _ => (RunStatus::Cancelled, None, closed),
    }
}

fn starts_mysql_commit(mut sql: &str) -> bool {
    loop {
        sql = sql.trim_start_matches(|character: char| {
            character == ';' || character.is_ascii_whitespace()
        });
        if let Some(comment) = sql.strip_prefix('#').or_else(|| {
            sql.strip_prefix("--")
                .filter(|rest| rest.as_bytes().first().is_none_or(|byte| *byte <= b' '))
        }) {
            sql = comment.find(['\r', '\n']).map_or("", |end| &comment[end..]);
        } else if let Some(comment) = sql.strip_prefix("/*") {
            let Some(end) = comment.find("*/") else {
                return false;
            };
            if let Some(code) = comment[..end].strip_prefix('!')
                && starts_commit(code.trim_start_matches(|character: char| {
                    character.is_ascii_digit() || character.is_ascii_whitespace()
                }))
            {
                return true;
            }
            sql = &comment[end + 2..];
        } else {
            return starts_commit(sql);
        }
    }
}

fn unknown_commit() -> (RunStatus, Option<AppError>, bool) {
    (
        RunStatus::Disconnected,
        Some(AppError::new(
            "commit_unknown",
            "MySQL did not confirm the commit. Verify the database before retrying.",
            false,
        )),
        true,
    )
}

async fn receive_script(
    conn: &mut Conn,
    run: &Run,
    sql: &str,
    ranges: &[Range<usize>],
    progress: &mut Progress,
    committing: &AtomicBool,
) -> (Result<bool, (Error, usize)>, bool) {
    let mut index = 0;
    for (ordinal, range) in ranges.iter().enumerate() {
        if !run.ready_to_dispatch() {
            return (Ok(false), false);
        }
        let statement = &sql[range.clone()];
        if let Some(schema) = run.review_schema(statement)
            && let Err(error) = schema.check(crate::impact::mysql_schema_revision(conn).await)
        {
            run.refuse_dispatch(error);
            return (Ok(false), false);
        }
        if let Err(error) = run.before_statement(statement) {
            run.refuse_dispatch(error);
            return (Ok(false), false);
        }
        run.track_statement(statement, Engine::Mysql);
        run.statement_started(ordinal);
        let (result, closed) =
            receive(conn, run, statement, progress, &mut index, committing).await;
        run.measure_statement();
        match result {
            Err(error) => return (Err((error, ordinal)), closed),
            Ok(false) => return (Ok(false), closed),
            Ok(true) => run.statement_succeeded(ordinal),
        }
        committing.store(false, Ordering::Relaxed);
        if ordinal + 1 < ranges.len()
            && run.tracks_transactions()
            && !closed
            && run.stop_reason() == Stop::None
        {
            let status = connection_status(conn).await;
            run.finish_statement(status, TxOutcome::Succeeded);
        }
        if closed {
            // The server acknowledged this statement but closing its prepared handle failed.
            return if ordinal + 1 == ranges.len() {
                (Ok(true), true)
            } else {
                (
                    Err((DriverError::ConnectionClosed.into(), ordinal + 1)),
                    true,
                )
            };
        }
    }
    (Ok(true), false)
}

async fn receive(
    conn: &mut Conn,
    run: &Run,
    sql: &str,
    progress: &mut Progress,
    index: &mut u32,
    committing: &AtomicBool,
) -> (Result<bool, Error>, bool) {
    // COM_STMT_PREPARE lets the server enforce a single SQL statement regardless of sql_mode.
    let prepared = conn.prep(sql).await;
    if let Err(error) = run.before_statement(sql) {
        run.refuse_dispatch(error);
        if let Ok(statement) = prepared {
            let _ = conn.close(statement).await;
        }
        return (Ok(false), false);
    }
    // Cancellation can arrive during PREPARE, before there is an executing query to kill.
    if !run.ready_to_dispatch() {
        return (Ok(false), true);
    }
    let statement = match prepared {
        Ok(statement) => statement,
        Err(Error::Server(error)) if error.code == 1295 => {
            // COM_STMT_PREPARE already parsed the whole input as a single statement.
            committing.store(starts_mysql_commit(sql), Ordering::Relaxed);
            let result = match conn.query_iter(sql).await {
                Ok(rows) => receive_rows(rows, run, progress, index).await,
                Err(error) => Err(error),
            };
            let closed = result.as_ref().err().is_some_and(Error::is_fatal);
            return (result.map(|_| true), closed);
        }
        Err(error) => {
            let closed = fatal_query_error(&error);
            return (Err(error), closed);
        }
    };
    let required = statement.num_params();
    if required > 0 {
        let restored = async {
            conn.close(statement).await?;
            // PREPARE's metadata can overwrite the transaction flags. Read the
            // server's current flags without executing the user's statement.
            conn.ping().await
        }
        .await;
        return match restored {
            Ok(()) => (
                Err(Error::Driver(DriverError::StmtParamsMismatch {
                    required,
                    supplied: 0,
                })),
                false,
            ),
            Err(error) => (Err(error), true),
        };
    }
    committing.store(starts_mysql_commit(sql), Ordering::Relaxed);
    let result = match conn.exec_iter(&statement, ()).await {
        Ok(rows) => receive_rows(rows, run, progress, index).await,
        Err(error) => Err(error),
    };
    // Statements must be prepared using the current session's sql_mode and default database.
    let closed = result.as_ref().err().is_some_and(fatal_query_error)
        || conn.close(statement).await.is_err();
    (result.map(|_| true), closed)
}

async fn receive_rows<P: Protocol>(
    mut result: QueryResult<'_, '_, P>,
    run: &Run,
    progress: &mut Progress,
    index: &mut u32,
) -> Result<(), Error> {
    loop {
        let columns = result
            .columns_ref()
            .iter()
            .map(|column| column.name_str().into_owned())
            .collect::<Vec<_>>();
        let has_columns = !columns.is_empty();
        let mut affected = if has_columns {
            0
        } else {
            result.affected_rows()
        };
        let mut batch = ResultBatch::new(run, progress, *index);
        batch.start(columns);
        loop {
            match result.next().await {
                Ok(Some(row)) => {
                    if has_columns {
                        affected += 1;
                    }
                    batch.row(|| decode(row)).await;
                }
                Ok(None) => break,
                Err(error) => {
                    batch.flush().await;
                    return Err(error);
                }
            }
        }
        batch.complete(affected).await;
        *index += 1;
        if result.is_empty() {
            // A later step of a CALL can fail after its last result set; the driver keeps that error for the next read.
            return result.next().await.map(|_| ());
        }
    }
}

fn decode(row: Row) -> query::Cells {
    decode_with(row, hex_bytes)
}

pub(crate) fn decode_full(row: Row) -> Vec<Option<String>> {
    decode_with(row, crate::data_tools::hex).values
}

fn decode_with(row: Row, hex: fn(&[u8]) -> String) -> query::Cells {
    let columns = row.columns();
    let mut binary_cells = Vec::new();
    let values = row
        .unwrap()
        .into_iter()
        .zip(columns.iter())
        .enumerate()
        .map(|(index, (value, column))| {
            let mut hex = |bytes: &[u8]| {
                binary_cells.push(index as u32);
                hex(bytes)
            };
            let kind = column.column_type();
            let binary = matches!(
                kind,
                ColumnType::MYSQL_TYPE_BIT | ColumnType::MYSQL_TYPE_GEOMETRY
            ) || column.character_set() == 63
                && matches!(
                    kind,
                    ColumnType::MYSQL_TYPE_STRING
                        | ColumnType::MYSQL_TYPE_VAR_STRING
                        | ColumnType::MYSQL_TYPE_VARCHAR
                        | ColumnType::MYSQL_TYPE_BLOB
                        | ColumnType::MYSQL_TYPE_TINY_BLOB
                        | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                        | ColumnType::MYSQL_TYPE_LONG_BLOB
                );
            Some(match value {
                Value::NULL => return None,
                Value::Bytes(bytes) if binary => hex(&bytes),
                Value::Bytes(bytes) => {
                    String::from_utf8(bytes).unwrap_or_else(|invalid| hex(invalid.as_bytes()))
                }
                Value::Int(value) => value.to_string(),
                Value::UInt(value) => value.to_string(),
                Value::Float(value) => value.to_string(),
                Value::Double(value) => value.to_string(),
                Value::Date(year, month, day, hour, minute, second, micros) => {
                    let mut date = format!("{year:04}-{month:02}-{day:02}");
                    if !matches!(
                        kind,
                        ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE
                    ) {
                        date.push_str(&format!(" {hour:02}:{minute:02}:{second:02}"));
                        if micros != 0 {
                            date.push_str(&format!(".{micros:06}"));
                        }
                    }
                    date
                }
                Value::Time(negative, days, hours, minutes, seconds, micros) => {
                    let hours = u64::from(days) * 24 + u64::from(hours);
                    let sign = if negative { "-" } else { "" };
                    let mut time = format!("{sign}{hours:02}:{minutes:02}:{seconds:02}");
                    if micros != 0 {
                        time.push_str(&format!(".{micros:06}"));
                    }
                    time
                }
            })
        })
        .collect();
    query::Cells {
        values,
        binary: binary_cells,
    }
}

pub(super) async fn children(
    profile: &ConnectionProfile,
    password: Option<&str>,
    parent: &ObjectRef,
) -> Result<Vec<ObjectRef>, AppError> {
    let mut conn = connect_read(profile, password, 8).await?;
    match parent.kind {
        ObjectKind::Database => Ok(vec![child(
            parent,
            profile.database.clone(),
            ObjectKind::Schema,
            None,
        )]),
        ObjectKind::Schema if parent.schema.as_deref() == Some(&profile.database) => {
            let rows: Vec<(String, String)> = conn.exec("SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME", (&profile.database,)).await.map_err(|error| query_error(&error))?;
            Ok(rows
                .into_iter()
                .map(|(name, kind)| {
                    child(
                        parent,
                        name,
                        if kind == "VIEW" {
                            ObjectKind::View
                        } else {
                            ObjectKind::Table
                        },
                        None,
                    )
                })
                .collect())
        }
        ObjectKind::Table | ObjectKind::View => {
            let _ = qualified(profile, parent, &profile.database)?;
            let (columns, _, _) = columns(&mut conn, parent).await?;
            Ok(columns
                .into_iter()
                .map(|column| {
                    child(
                        parent,
                        column.name,
                        ObjectKind::Column,
                        Some(column.data_type),
                    )
                })
                .collect())
        }
        _ => Err(unavailable()),
    }
}

pub(super) async fn columns(
    conn: &mut Conn,
    object: &ObjectRef,
) -> Result<(Vec<Column>, Vec<String>, Access), AppError> {
    type Field = (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
    );
    let fields: Vec<Field> = conn.exec(
        "SELECT c.COLUMN_NAME, c.COLUMN_TYPE, c.DATA_TYPE, c.IS_NULLABLE, c.COLUMN_DEFAULT,
            pk.COLUMN_NAME, c.EXTRA, c.PRIVILEGES, t.TABLE_TYPE, t.ENGINE
         FROM information_schema.COLUMNS c
         JOIN information_schema.TABLES t USING (TABLE_SCHEMA, TABLE_NAME)
         LEFT JOIN information_schema.KEY_COLUMN_USAGE pk ON pk.TABLE_SCHEMA = c.TABLE_SCHEMA
            AND pk.TABLE_NAME = c.TABLE_NAME AND pk.COLUMN_NAME = c.COLUMN_NAME AND pk.CONSTRAINT_NAME = 'PRIMARY'
         WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ? ORDER BY c.ORDINAL_POSITION",
        (&object.database, &object.name)).await.map_err(|error| query_error(&error))?;
    if fields.is_empty() {
        return Err(unavailable());
    }
    let mut keys = Vec::new();
    let innodb = fields[0].8 == "BASE TABLE" && fields[0].9.as_deref() == Some("InnoDB");
    let mut supported = true;
    let mut access = Access {
        source_known: fields[0].8 == "BASE TABLE",
        reason: None,
        insert: true,
        update: true,
        delete: true,
    };
    let columns = fields
        .into_iter()
        .map(
            |(name, data_type, base_type, nullable, default, key, extra, privileges, _, _)| {
                if key.is_some() {
                    supported &= matches!(
                        base_type.as_str(),
                        "tinyint"
                            | "smallint"
                            | "mediumint"
                            | "int"
                            | "bigint"
                            | "char"
                            | "varchar"
                            | "binary"
                            | "varbinary"
                            | "date"
                            | "datetime"
                            | "timestamp"
                    );
                    keys.push(name.clone());
                }
                let filterable = !matches!(
                    base_type.as_str(),
                    "binary"
                        | "varbinary"
                        | "blob"
                        | "tinyblob"
                        | "mediumblob"
                        | "longblob"
                        | "bit"
                        | "geometry"
                        | "point"
                        | "polygon"
                        | "linestring"
                        | "multipoint"
                        | "multipolygon"
                        | "multilinestring"
                        | "geometrycollection"
                );
                let editable = filterable
                    && !extra.contains("STORED GENERATED")
                    && !extra.contains("VIRTUAL GENERATED");
                if editable {
                    access.insert &= privileges.split(',').any(|p| p == "insert");
                    access.update &= privileges.split(',').any(|p| p == "update");
                }
                Column {
                    name,
                    data_type,
                    type_oid: 0,
                    input_type: filterable.then(|| "text".into()),
                    nullable: nullable == "YES",
                    editable,
                    has_default: default.is_some() || extra.contains("auto_increment"),
                }
            },
        )
        .collect();
    if !innodb {
        access.reason = Some("Only InnoDB base tables can be edited.");
    } else if keys.is_empty() || !supported {
        access.reason = Some("This relation has no supported primary key for editing.");
    }
    Ok((columns, keys, access))
}

// The projection casts all non-binary values to text. Hash the original bytes before
// binary values are shortened for the grid.
pub(super) fn version(row: &Row) -> String {
    super::row_version((0..row.len()).map(|i| match row.as_ref(i) {
        Some(Value::Bytes(bytes)) => (1, bytes.as_slice()),
        _ => (0, &[][..]),
    }))
}

pub(super) async fn browse(
    profile: &ConnectionProfile,
    password: Option<&str>,
    request: &TableBrowseRequest,
    reference: bool,
) -> Result<TablePage, AppError> {
    let name = qualified(profile, &request.object, &profile.database)?;
    let mut conn = connect_read(profile, password, 15).await?;
    // A table without a key is sorted by every column, which overflows the 256 KiB default (error 1038).
    // Memory is taken only as the sort needs it.
    // shortcut: 16 MiB per sort; rows of around a megabyte across several columns can still overflow it.
    conn.query_drop("SET SESSION sort_buffer_size = 16777216")
        .await
        .map_err(|error| query_error(&error))?;
    let (columns, keys, access) = columns(&mut conn, &request.object).await?;
    let key_indices: Vec<_> = columns
        .iter()
        .enumerate()
        .filter_map(|(i, c)| keys.contains(&c.name).then_some(i))
        .collect();
    let (sql, values) = page_query(
        profile.engine,
        request,
        &name,
        &columns,
        &keys,
        None,
        reference,
    )?;
    let foreign_keys = crate::schema_tools::mysql_foreign_keys(
        &mut conn,
        &request.object,
        &profile.database,
        Some(&request.object.name),
    )
    .await?
    .into_values()
    .filter(|key| key.target.schema.as_ref() == Some(&profile.database))
    .collect();
    let mut result = conn
        .exec_iter(
            sql,
            Params::Positional(values.into_iter().map(Value::from).collect()),
        )
        .await
        .map_err(|error| query_error(&error))?;
    let mut rows = Vec::new();
    let mut bytes = 0;
    while let Some(row) = result.next().await.map_err(|error| query_error(&error))? {
        let version = (access.reason.is_none() && !profile.grid_read_only).then(|| version(&row));
        let query::Cells { values, binary } = decode(row);
        let identity = version.map(|row_version| RowIdentity {
            row_version,
            original_pk: key_indices
                .iter()
                .map(|&i| values[i].clone().unwrap_or_default())
                .collect(),
        });
        let row = TableRow {
            cells: values,
            binary,
            masked: Vec::new(),
            identity,
        };
        super::charge_page(&mut bytes, &row)?;
        rows.push(row);
    }
    Ok(table_page(
        profile,
        request,
        columns,
        keys,
        foreign_keys,
        rows,
        access,
    ))
}

pub(super) async fn details(
    profile: &ConnectionProfile,
    password: Option<&str>,
    object: &ObjectRef,
) -> Result<ObjectDetails, AppError> {
    let name = qualified(profile, object, &profile.database)?;
    let mut conn = connect_read(profile, password, 8).await?;
    let keyword = if object.kind == ObjectKind::View {
        "VIEW"
    } else {
        "TABLE"
    };
    let row: Row = conn
        .query_first(format!("SHOW CREATE {keyword} {name}"))
        .await
        .map_err(|error| query_error(&error))?
        .ok_or_else(unavailable)?;
    let ddl = row
        .get_opt::<String, _>(1)
        .and_then(Result::ok)
        .ok_or_else(unavailable)?;
    let targets: Vec<(String, String)> = conn.exec("SELECT DISTINCT CONSTRAINT_NAME, REFERENCED_TABLE_NAME FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? AND REFERENCED_TABLE_SCHEMA = ? ORDER BY CONSTRAINT_NAME", (&profile.database, &object.name, &profile.database)).await.map_err(|error| query_error(&error))?;
    let foreign_keys = targets
        .into_iter()
        .map(|(name, target)| ForeignKey {
            name,
            target: ObjectRef {
                name: target,
                kind: ObjectKind::Table,
                ..object.clone()
            },
        })
        .collect();
    Ok(ObjectDetails {
        object: object.clone(),
        ddl,
        reconstructed: false,
        foreign_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_confirmed_rollback_counts_as_a_rejected_commit() {
        let server = |code, state: &str| {
            Error::Server(mysql_async::ServerError {
                code,
                message: String::new(),
                state: state.into(),
            })
        };
        for error in [
            server(1213, "40001"),
            server(1290, "HY000"),
            server(3100, "HY000"),
            server(3101, "40000"),
        ] {
            assert!(commit_was_rejected(&error), "{error:?}");
        }
        for error in [
            server(1053, "08S01"),
            server(1180, "HY000"),
            server(1317, "70100"),
            DriverError::ConnectionClosed.into(),
        ] {
            assert!(!commit_was_rejected(&error), "{error:?}");
        }
    }

    #[test]
    fn unreadable_system_certificates_are_skipped() {
        assert!(usable_roots(vec![CertificateDer::from(vec![1, 2, 3])]).is_empty());
        let system = rustls_native_certs::load_native_certs().certs;
        assert!(!usable_roots(system).is_empty());
    }
}
