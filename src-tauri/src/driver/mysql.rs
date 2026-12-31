use super::{child, hex_bytes, page_query, qualified, read_only_page, unavailable};
use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
    postgres::{
        connection::ConnectionTest,
        details::{ForeignKey, ObjectDetails},
        table::{Column, TableBrowseRequest, TablePage, TableRow},
    },
    profiles::{ConnectionProfile, TlsOptions},
    query::{self, Progress, ResultBatch, Run, RunStatus, SessionStatus, Stop},
    sql_span::starts_commit,
};
use mysql_async::{
    Conn, DriverError, Error, Opts, OptsBuilder, Params, QueryResult, Row, SslOpts, Value,
    consts::{ColumnType, StatusFlags},
    prelude::{Protocol, Queryable},
};
use rustls::{RootCertStore, pki_types::CertificateDer};
use std::time::{Duration, Instant};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};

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

    // shortcut: a connection the server dropped while idle keeps its last transaction flag until the next statement;
    // ping on every call if users see an open transaction that is already gone.
    pub(crate) async fn status(&self) -> SessionStatus {
        let mut conn = self.conn.lock().await;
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

    async fn cancel(&self) -> Result<(), Error> {
        kill_query(self.cancel_opts.clone(), self.id).await
    }

    pub(crate) async fn execute(
        &self,
        run: &Run,
        sql: &str,
        read_only: bool,
    ) -> (query::QueryEvent, bool) {
        let started = Instant::now();
        let committing = starts_mysql_commit(sql);
        let mut progress = Progress::default();
        let mut conn = self.conn.lock().await;
        let (status, problem, closed) = if run.stop_reason() == Stop::None {
            let stream = async {
                if read_only
                    && let Err(error) = conn.query_drop("START TRANSACTION READ ONLY").await
                {
                    return (Err(error), true);
                }
                let (result, closed) = receive(&mut conn, run, sql, &mut progress).await;
                if read_only
                    && !closed
                    && let Err(error) = conn.query_drop("ROLLBACK").await
                {
                    return (result.and(Err(error)), true);
                }
                (result, closed)
            };
            tokio::pin!(stream);
            let result = tokio::select! {
                biased;
                reason = run.stopped() => Err(reason),
                result = &mut stream => Ok(result),
                _ = sleep(run.timeout) => { run.stop(Stop::Timeout); Err(Stop::Timeout) },
            };
            match result {
                Ok((Ok(()), closed)) => (RunStatus::Succeeded, None, closed),
                Ok((Err(error), _)) if fatal_query_error(&error) && committing => unknown_commit(),
                Ok((Err(error), closed)) => (
                    if fatal_query_error(&error) {
                        RunStatus::Disconnected
                    } else {
                        RunStatus::Failed
                    },
                    Some(query_error(&error)),
                    closed,
                ),
                Err(reason) => {
                    // Keep the target reserved until the separate KILL command and the original query settle.
                    let (_, drained) = tokio::join!(
                        timeout(query::CANCEL_TIMEOUT, self.cancel()),
                        timeout(query::CANCEL_TIMEOUT, &mut stream)
                    );
                    if committing && !matches!(&drained, Ok((Ok(()) | Err(Error::Server(_)), _))) {
                        unknown_commit()
                    } else if run.stop_reason() == Stop::Close {
                        (RunStatus::Disconnected, None, true)
                    } else {
                        match drained {
                            Ok((Ok(()), _)) => (RunStatus::Succeeded, None, true),
                            Ok((Err(Error::Server(server)), _)) if server.code == 1317 => {
                                if reason == Stop::Timeout {
                                    (
                                        RunStatus::Failed,
                                        Some(AppError::new(
                                            "mysql_timeout",
                                            query::timeout_message(run.timeout),
                                            false,
                                        )),
                                        true,
                                    )
                                } else {
                                    (RunStatus::Cancelled, None, true)
                                }
                            }
                            Ok((Err(Error::Server(server)), _)) => (
                                RunStatus::Failed,
                                Some(query_error(&Error::Server(server))),
                                true,
                            ),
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
            let closed = run.stop_reason() == Stop::Close;
            (
                if closed {
                    RunStatus::Disconnected
                } else {
                    RunStatus::Cancelled
                },
                None,
                closed,
            )
        };
        (
            query::finished(run, status, started, &progress, problem, closed),
            closed,
        )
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

async fn receive(
    conn: &mut Conn,
    run: &Run,
    sql: &str,
    progress: &mut Progress,
) -> (Result<(), Error>, bool) {
    // COM_STMT_PREPARE lets the server enforce a single SQL statement regardless of sql_mode.
    let statement = match conn.prep(sql).await {
        Ok(statement) => statement,
        Err(Error::Server(error)) if error.code == 1295 => {
            // COM_STMT_PREPARE already parsed the whole input as a single statement.
            let result = match conn.query_iter(sql).await {
                Ok(rows) => receive_rows(rows, run, progress).await,
                Err(error) => Err(error),
            };
            let closed = result.as_ref().err().is_some_and(Error::is_fatal);
            return (result, closed);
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
    let result = match conn.exec_iter(&statement, ()).await {
        Ok(rows) => receive_rows(rows, run, progress).await,
        Err(error) => Err(error),
    };
    // Statements must be prepared using the current session's sql_mode and default database.
    let closed = result.as_ref().err().is_some_and(fatal_query_error)
        || conn.close(statement).await.is_err();
    (result, closed)
}

async fn receive_rows<P: Protocol>(
    mut result: QueryResult<'_, '_, P>,
    run: &Run,
    progress: &mut Progress,
) -> Result<(), Error> {
    let mut index = 0;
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
        let mut batch = ResultBatch::new(run, progress, index);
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
        if result.is_empty() {
            // A later step of a CALL can fail after its last result set; the driver keeps that error for the next read.
            return result.next().await.map(|_| ());
        }
        index += 1;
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
            let (columns, _) = columns(&mut conn, parent).await?;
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

async fn columns(
    conn: &mut Conn,
    object: &ObjectRef,
) -> Result<(Vec<Column>, Vec<String>), AppError> {
    type Field = (String, String, String, String, Option<String>, String);
    let fields: Vec<Field> = conn.exec("SELECT COLUMN_NAME, COLUMN_TYPE, DATA_TYPE, IS_NULLABLE, COLUMN_DEFAULT, COLUMN_KEY FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION", (&object.database, &object.name)).await.map_err(|error| query_error(&error))?;
    if fields.is_empty() {
        return Err(unavailable());
    }
    let mut keys = Vec::new();
    let columns = fields
        .into_iter()
        .map(|(name, data_type, base_type, nullable, default, key)| {
            if key == "PRI" {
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
            Column {
                name,
                data_type,
                type_oid: 0,
                input_type: filterable.then(|| "text".into()),
                nullable: nullable == "YES",
                editable: false,
                has_default: default.is_some(),
            }
        })
        .collect();
    Ok((columns, keys))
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
    let (columns, keys) = columns(&mut conn, &request.object).await?;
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
        let query::Cells { values, binary } = decode(row);
        let row = TableRow {
            cells: values,
            binary,
            identity: None,
        };
        super::charge_page(&mut bytes, &row)?;
        rows.push(row);
    }
    Ok(read_only_page(
        profile,
        request,
        columns,
        keys,
        foreign_keys,
        rows,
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
    fn unreadable_system_certificates_are_skipped() {
        assert!(usable_roots(vec![CertificateDer::from(vec![1, 2, 3])]).is_empty());
        let system = rustls_native_certs::load_native_certs().certs;
        assert!(!usable_roots(system).is_empty());
    }
}
