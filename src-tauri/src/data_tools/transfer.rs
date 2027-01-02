use super::{CancelPgRead, hex, importable, issue, qualified};
use crate::{
    driver::{identifier, mysql, sqlite},
    error::AppError,
    masking::MaskLease,
    postgres::{
        connection::{ConnectCredentials, commit_was_rejected, connect_with_credentials},
        table::{self as pg_table, table_error},
    },
    profiles::{ConnectionProfile, Engine},
    schema_tools::{ColumnShape, RelationShape},
    targets::{self, TargetIdentity},
    write_policy::WritePermit,
};
use futures_util::{StreamExt, future::join_all, pin_mut};
use mysql_async::{Params, Value as MyValue, prelude::Queryable};
use rusqlite::types::{Value as SqValue, ValueRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_postgres::{SimpleQueryMessage, types::ToSql};

const MAX_ROWS: usize = 100_000;
const MAX_BYTES: usize = 128 * 1024 * 1024;
const BATCH_ROWS: usize = 500;
const BATCH_BYTES: usize = 4 * 1024 * 1024;
/// The user can cancel a long transfer, so this only ends one that hangs.
const READ_SECONDS: u64 = 600;
const PREVIEW_SECONDS: u64 = 24;
const PREVIEW_ROWS: usize = 20;
const PREVIEW_CELL_BYTES: usize = 256;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnMap {
    pub source: String,
    pub target: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Domain {
    Integer(i128, i128),
    Text(usize, usize), // character and byte limits
    Binary(usize),
    Decimal { whole: u32, scale: u32 },
    Real(u8),
    Date,
    Timestamp { precision: u32, utc: bool },
    Boolean,
    Uuid,
}

fn integer(bits: u32, unsigned: bool) -> Domain {
    if unsigned {
        Domain::Integer(0, (1_i128 << bits) - 1)
    } else {
        Domain::Integer(-(1_i128 << (bits - 1)), (1_i128 << (bits - 1)) - 1)
    }
}

fn args(data_type: &str) -> Option<&str> {
    Some(data_type.split_once('(')?.1.split_once(')')?.0)
}

fn width(data_type: &str) -> Option<usize> {
    args(data_type)?.parse().ok()
}

fn decimal(data_type: &str) -> Option<Domain> {
    let (precision, scale) = args(data_type)?.split_once(',')?;
    let scale = scale.trim().parse().ok()?;
    Some(Domain::Decimal {
        whole: precision.trim().parse::<u32>().ok()?.checked_sub(scale)?,
        scale,
    })
}

fn domain(engine: Engine, data_type: &str) -> Option<Domain> {
    let name = data_type.to_ascii_lowercase();
    let base = name.split_once('(').map_or(name.as_str(), |(base, _)| base);
    let unlimited = usize::MAX;
    Some(match engine {
        Engine::Postgres => match base {
            "smallint" => integer(16, false),
            "integer" => integer(32, false),
            "bigint" => integer(64, false),
            "text" | "character varying" => {
                Domain::Text(width(&name).unwrap_or(unlimited), unlimited)
            }
            "bytea" => Domain::Binary(unlimited),
            "numeric" if name == "numeric" => Domain::Decimal {
                whole: 131_072,
                scale: 16_383,
            },
            "numeric" => return decimal(&name),
            "real" => Domain::Real(32),
            "double precision" => Domain::Real(64),
            "date" => Domain::Date,
            "boolean" => Domain::Boolean,
            "uuid" => Domain::Uuid,
            _ if name.starts_with("timestamp")
                && (name.ends_with(" with time zone") || name.ends_with(" without time zone")) =>
            {
                Domain::Timestamp {
                    precision: width(&name).map_or(6, |value| value as u32),
                    utc: name.ends_with(" with time zone"),
                }
            }
            _ => return None,
        },
        Engine::Mysql => {
            if name.contains("zerofill") {
                return None;
            }
            let unsigned = name.ends_with(" unsigned");
            match base.trim_end_matches(" unsigned") {
                "tinyint" => integer(8, unsigned),
                "smallint" => integer(16, unsigned),
                "mediumint" => integer(24, unsigned),
                "int" | "integer" => integer(32, unsigned),
                "bigint" => integer(64, unsigned),
                "varchar" => Domain::Text(width(&name)?, unlimited),
                "tinytext" => Domain::Text(unlimited, 255),
                "text" => Domain::Text(unlimited, 65_535),
                "mediumtext" => Domain::Text(unlimited, 16_777_215),
                "longtext" => Domain::Text(unlimited, 4_294_967_295),
                "varbinary" => Domain::Binary(width(&name)?),
                "tinyblob" => Domain::Binary(255),
                "blob" => Domain::Binary(65_535),
                "mediumblob" => Domain::Binary(16_777_215),
                "longblob" => Domain::Binary(4_294_967_295),
                "decimal" => return decimal(&name),
                "float" if name == "float" => Domain::Real(32),
                "double" if name == "double" => Domain::Real(64),
                "date" => Domain::Date,
                "datetime" | "timestamp" => Domain::Timestamp {
                    precision: width(&name).unwrap_or(0) as u32,
                    utc: base == "timestamp",
                },
                _ => return None,
            }
        }
        Engine::Sqlite if name.contains("int") => integer(64, false),
        Engine::Sqlite
            if ["char", "clob", "text"]
                .iter()
                .any(|word| name.contains(word)) =>
        {
            Domain::Text(unlimited, unlimited)
        }
        Engine::Sqlite if name.is_empty() || name.contains("blob") => Domain::Binary(unlimited),
        Engine::Sqlite
            if ["real", "floa", "doub"]
                .iter()
                .any(|word| name.contains(word)) =>
        {
            Domain::Real(64)
        }
        Engine::Sqlite => return None,
    })
}

/// The whole numbers that a column stores exactly.
pub(super) fn integer_range(engine: Engine, data_type: &str) -> Option<(i128, i128)> {
    let limit = match domain(engine, data_type) {
        Some(Domain::Integer(min, max)) => return Some((min, max)),
        Some(Domain::Boolean) => return Some((0, 1)),
        Some(Domain::Decimal { whole, .. }) => 10_i128.pow(whole.min(19)) - 1,
        Some(Domain::Real(32)) => 1 << 24,
        Some(Domain::Real(_)) => 1 << 53,
        None if engine == Engine::Sqlite => {
            let name = data_type.to_ascii_lowercase();
            if name.contains("bool") {
                return Some((0, 1));
            }
            if !name.contains("numeric") && !name.contains("decimal") {
                return None;
            }
            i128::from(i64::MAX)
        }
        _ => return None,
    };
    Some((-limit, limit))
}

/// Whether a column stores a plain `YYYY-MM-DD` value.
pub(super) fn accepts_date(engine: Engine, data_type: &str) -> bool {
    match domain(engine, data_type) {
        Some(Domain::Date | Domain::Timestamp { .. }) => true,
        Some(Domain::Text(..)) => engine == Engine::Sqlite,
        None if engine == Engine::Sqlite => {
            let name = data_type.to_ascii_lowercase();
            name.contains("date") || name.contains("time")
        }
        _ => false,
    }
}

pub(super) fn text_width(engine: Engine, data_type: &str) -> Option<usize> {
    if let Domain::Text(chars, bytes) = domain(engine, data_type)? {
        Some(chars.min(bytes))
    } else {
        None
    }
}

fn compatible(source: Domain, target: Domain) -> bool {
    match (source, target) {
        (Domain::Integer(min, max), Domain::Integer(low, high)) => min >= low && max <= high,
        (Domain::Text(chars, bytes), Domain::Text(max_chars, max_bytes)) => {
            chars.min(bytes).min(MAX_BYTES) <= max_chars
                && bytes.min(chars.saturating_mul(4)).min(MAX_BYTES) <= max_bytes
        }
        (Domain::Binary(size), Domain::Binary(max)) => size.min(MAX_BYTES) <= max,
        (
            Domain::Decimal { whole, scale },
            Domain::Decimal {
                whole: max_whole,
                scale: max_scale,
            },
        ) => whole <= max_whole && scale <= max_scale,
        (
            Domain::Timestamp { precision, utc },
            Domain::Timestamp {
                precision: max,
                utc: timezone,
            },
        ) => precision <= max && utc == timezone,
        _ => source == target,
    }
}

#[derive(Clone)]
pub struct TransferPlan {
    source: Vec<ColumnShape>,
    target: Vec<ColumnShape>,
    domains: Vec<Domain>,
}

impl TransferPlan {
    pub fn mapping(&self) -> impl Iterator<Item = (&str, &str)> {
        self.source
            .iter()
            .zip(&self.target)
            .map(|(source, target)| (source.name.as_str(), target.name.as_str()))
    }
}

fn lossy() -> AppError {
    issue(
        "lossy_conversion",
        "The selected conversion cannot preserve the full source type. Choose a destination with a compatible type and precision.",
    )
}

pub fn validate_mapping(
    (source_engine, source): (Engine, &RelationShape),
    (target_engine, target): (Engine, &RelationShape),
    mapping: &[ColumnMap],
) -> Result<TransferPlan, AppError> {
    let invalid = || {
        issue(
            "transfer_mapping",
            "Map at least one source column and use each writable destination column only once.",
        )
    };
    if mapping.is_empty() || mapping.len() > 128 {
        return Err(invalid());
    }
    let mut targets = BTreeSet::new();
    let mut plan = TransferPlan {
        source: Vec::new(),
        target: Vec::new(),
        domains: Vec::new(),
    };
    for pair in mapping {
        let rowid = source_engine == Engine::Sqlite && source.primary_key == [pair.source.clone()];
        let source = source
            .columns
            .iter()
            .find(|column| column.name == pair.source)
            .ok_or_else(invalid)?;
        let target = target
            .columns
            .iter()
            .find(|column| {
                column.name == pair.target && importable(target_engine, column.special.as_deref())
            })
            .ok_or_else(invalid)?;
        if !targets.insert(&pair.target) {
            return Err(invalid());
        }
        let a = domain(source_engine, &source.data_type).ok_or_else(lossy)?;
        let b = domain(target_engine, &target.data_type).ok_or_else(lossy)?;
        // SQLite marks INTEGER PRIMARY KEY as nullable although its value is always an integer.
        let nullable =
            source.nullable && !(rowid && source.data_type.eq_ignore_ascii_case("integer"));
        if (nullable && !target.nullable)
            || !compatible(a, b)
            || (target_engine == Engine::Mysql
                && matches!(b, Domain::Text(..))
                && !target
                    .collation
                    .as_deref()
                    .is_some_and(|collation| collation.starts_with("utf8mb4_")))
        {
            return Err(lossy());
        }
        plan.source.push(source.clone());
        plan.target.push(target.clone());
        plan.domains.push(a);
    }
    Ok(plan)
}

#[derive(Clone, Copy)]
pub struct Endpoint<'a> {
    pub profile: &'a ConnectionProfile,
    pub credentials: ConnectCredentials<'a>,
    pub relation: &'a RelationShape,
    pub identity: &'a TargetIdentity,
}

pub fn validate_endpoints(source: Endpoint<'_>, target: Endpoint<'_>) -> Result<(), AppError> {
    if target.profile.grid_read_only || target.profile.sqlite_read_only {
        return Err(issue(
            "transfer_read_only",
            "Choose a writable destination connection for the transfer.",
        ));
    }
    let left = &source.relation.object;
    let right = &target.relation.object;
    let same_engine = source.profile.engine == target.profile.engine;
    let insensitive = matches!(source.profile.engine, Engine::Mysql | Engine::Sqlite);
    let names_match = left.schema == right.schema && left.name == right.name
        || insensitive
            && left
                .schema
                .as_deref()
                .unwrap_or_default()
                .eq_ignore_ascii_case(right.schema.as_deref().unwrap_or_default())
            && left.name.eq_ignore_ascii_case(&right.name);
    if same_engine && names_match {
        if source.profile.id == target.profile.id
            || source.identity.same_physical_target(target.identity)
        {
            return Err(issue(
                "transfer_same_table",
                "Choose different source and destination tables.",
            ));
        }
        if !source.identity.has_physical_id() || !target.identity.has_physical_id() {
            return Err(issue(
                "transfer_same_table",
                "RowQuill could not verify that these matching table names refer to different databases.",
            ));
        }
    }
    Ok(())
}

#[derive(Clone)]
enum Value {
    Null,
    Integer(i128),
    Real(f64),
    Text(String),
    Binary(Vec<u8>),
}

impl Value {
    fn size(&self) -> usize {
        match self {
            Self::Null => 0,
            Self::Integer(_) => 16,
            Self::Real(_) => 8,
            Self::Text(value) => value.len(),
            Self::Binary(value) => value.len(),
        }
    }

    fn as_postgres(&self, engine: Engine, domain: Domain) -> Option<String> {
        match self {
            Self::Text(value)
                if engine == Engine::Mysql
                    && matches!(domain, Domain::Timestamp { utc: true, .. }) =>
            {
                Some(format!("{value}+00"))
            }
            Self::Binary(value) => Some(format!("\\x{}", &hex(value)[2..])),
            _ => self.display(),
        }
    }

    fn display(&self) -> Option<String> {
        match self {
            Self::Null => None,
            Self::Integer(value) => Some(value.to_string()),
            Self::Real(value) => Some(value.to_string()),
            Self::Text(value) => Some(value.clone()),
            Self::Binary(value) => Some(hex(value)),
        }
    }

    fn as_mysql(&self, source: Engine, domain: Domain) -> Result<MyValue, AppError> {
        Ok(match self {
            Self::Null => MyValue::NULL,
            Self::Integer(value) => i64::try_from(*value)
                .map(MyValue::Int)
                .or_else(|_| u64::try_from(*value).map(MyValue::UInt))
                .map_err(|_| lossy())?,
            Self::Real(value) if value.is_finite() => MyValue::Double(*value),
            Self::Real(_) => return Err(lossy()),
            Self::Binary(value) => MyValue::Bytes(value.clone()),
            Self::Text(value)
                if source == Engine::Postgres
                    && matches!(domain, Domain::Timestamp { utc: true, .. }) =>
            {
                MyValue::Bytes(
                    value
                        .strip_suffix("+00")
                        .ok_or_else(lossy)?
                        .as_bytes()
                        .to_vec(),
                )
            }
            Self::Text(value) => MyValue::Bytes(value.as_bytes().to_vec()),
        })
    }

    fn as_sqlite(&self) -> Result<SqValue, AppError> {
        Ok(match self {
            Self::Null => SqValue::Null,
            Self::Integer(value) => SqValue::Integer(i64::try_from(*value).map_err(|_| lossy())?),
            Self::Real(value) if !value.is_nan() => SqValue::Real(*value),
            Self::Real(_) => return Err(lossy()),
            Self::Text(value) => SqValue::Text(value.clone()),
            Self::Binary(value) => SqValue::Blob(value.clone()),
        })
    }
}

fn read_postgres(value: Option<&str>, domain: Domain) -> Result<Value, AppError> {
    let Some(value) = value else {
        return Ok(Value::Null);
    };
    Ok(match domain {
        Domain::Integer(..) => Value::Integer(value.parse().map_err(|_| lossy())?),
        Domain::Real(_) => Value::Real(value.parse().map_err(|_| lossy())?),
        Domain::Binary(_) => {
            let bytes = value.strip_prefix("\\x").ok_or_else(lossy)?.as_bytes();
            let (pairs, remainder) = bytes.as_chunks::<2>();
            if !remainder.is_empty() {
                return Err(lossy());
            }
            Value::Binary(
                pairs
                    .iter()
                    .map(|pair| {
                        u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| lossy())?, 16)
                            .map_err(|_| lossy())
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            )
        }
        _ => Value::Text(value.into()),
    })
}

fn read_mysql(value: MyValue, domain: Domain) -> Result<Value, AppError> {
    Ok(match (value, domain) {
        (MyValue::NULL, _) => Value::Null,
        (MyValue::Int(value), Domain::Integer(..)) => Value::Integer(value.into()),
        (MyValue::UInt(value), Domain::Integer(..)) => Value::Integer(value.into()),
        (MyValue::Float(value), Domain::Real(32)) => Value::Real(value.into()),
        (MyValue::Double(value), Domain::Real(64)) => Value::Real(value),
        (MyValue::Bytes(bytes), Domain::Binary(_)) => Value::Binary(bytes),
        (MyValue::Bytes(bytes), Domain::Text(..) | Domain::Decimal { .. }) => {
            Value::Text(String::from_utf8(bytes).map_err(|_| lossy())?)
        }
        (MyValue::Date(y, m, d, 0, 0, 0, 0), Domain::Date) => {
            Value::Text(format!("{y:04}-{m:02}-{d:02}"))
        }
        (MyValue::Date(y, m, d, hh, mm, ss, micros), Domain::Timestamp { .. }) => Value::Text(
            format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}.{micros:06}"),
        ),
        _ => return Err(lossy()),
    })
}

fn read_sqlite(value: ValueRef<'_>, domain: Domain) -> Result<Value, AppError> {
    Ok(match (value, domain) {
        (ValueRef::Null, _) => Value::Null,
        (ValueRef::Integer(value), Domain::Integer(..)) => Value::Integer(value.into()),
        (ValueRef::Real(value), Domain::Real(_)) => Value::Real(value),
        (ValueRef::Text(bytes), Domain::Text(..)) => {
            Value::Text(std::str::from_utf8(bytes).map_err(|_| lossy())?.into())
        }
        (ValueRef::Blob(bytes), Domain::Binary(_)) => Value::Binary(bytes.into()),
        _ => return Err(lossy()),
    })
}

#[derive(Default)]
pub struct TransferProgress {
    read: AtomicUsize,
    written: AtomicUsize,
    rejected: AtomicUsize,
    stopped: AtomicBool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferReport {
    pub read: usize,
    pub written: usize,
    pub rejected: usize,
    pub status: &'static str,
    pub error: Option<AppError>,
}

impl TransferProgress {
    pub fn snapshot(&self) -> TransferReport {
        TransferReport {
            read: self.read.load(Ordering::Relaxed),
            written: self.written.load(Ordering::Relaxed),
            rejected: self.rejected.load(Ordering::Relaxed),
            status: "running",
            error: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct TransferControl {
    pub progress: Arc<TransferProgress>,
    pub cancel: Arc<super::cross_source::JoinCancellation>,
    pub(crate) masks: Vec<MaskLease>,
}

impl TransferControl {
    fn check(&self) -> Result<(), AppError> {
        if self.cancel.is_cancelled() {
            return Err(cancelled());
        }
        for mask in &self.masks {
            mask.check()?;
        }
        Ok(())
    }
}

fn cancelled() -> AppError {
    issue(
        "transfer_cancelled",
        "The transfer was cancelled before commit.",
    )
}
fn stale() -> AppError {
    issue(
        "transfer_stale",
        "The connection or table changed. Review the transfer again.",
    )
}
fn unknown() -> AppError {
    issue(
        "transfer_unknown",
        "The destination did not confirm whether it committed. Inspect the destination before starting another transfer.",
    )
}
fn source_failed() -> AppError {
    issue(
        "transfer_source",
        "Reading the source stopped before it finished.",
    )
}
fn writer_finished() -> AppError {
    issue(
        "transfer_finished",
        "The destination stopped receiving rows.",
    )
}

fn insert_error(index: usize) -> AppError {
    issue(
        "transfer_row",
        &format!(
            "The destination rejected source row {}. The transfer was rolled back.",
            index + 1
        ),
    )
}

type Row = Vec<Value>;
enum Frame {
    Rows(Vec<Row>),
    Complete,
}

struct Feed {
    control: TransferControl,
    buffer: Vec<Row>,
    bytes: usize,
    buffer_bytes: usize,
    preview: bool,
}

impl Feed {
    fn new(control: TransferControl, preview: bool) -> Self {
        Self {
            control,
            buffer: Vec::new(),
            bytes: 0,
            buffer_bytes: 0,
            preview,
        }
    }

    fn add(
        &mut self,
        row: Result<Row, AppError>,
        target: &[ColumnShape],
    ) -> Result<bool, AppError> {
        self.control.check()?;
        let progress = &self.control.progress;
        let read = progress.read.fetch_add(1, Ordering::Relaxed) + 1;
        let row = row
            .and_then(|row| {
                if row
                    .iter()
                    .zip(target)
                    .any(|(value, column)| matches!(value, Value::Null) && !column.nullable)
                {
                    Err(lossy())
                } else {
                    Ok(row)
                }
            })
            .inspect_err(|_| {
                progress.rejected.fetch_add(1, Ordering::Relaxed);
            })?;
        let bytes = row.iter().map(Value::size).sum::<usize>();
        self.bytes = self.bytes.saturating_add(bytes);
        if read > MAX_ROWS || self.bytes > MAX_BYTES {
            return Err(issue(
                "transfer_limit",
                "A transfer is limited to 100,000 rows and 128 MiB of values.",
            ));
        }
        self.buffer_bytes += bytes;
        self.buffer.push(row);
        Ok(!self.preview && (self.buffer.len() >= BATCH_ROWS || self.buffer_bytes >= BATCH_BYTES))
    }

    fn take(&mut self) -> Frame {
        self.buffer_bytes = 0;
        Frame::Rows(std::mem::take(&mut self.buffer))
    }
}

fn read_sql(endpoint: Endpoint<'_>, plan: &TransferPlan, preview: bool) -> String {
    let engine = endpoint.profile.engine;
    let names = plan
        .source
        .iter()
        .map(|column| identifier(engine, &column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let object = qualified(engine, &endpoint.relation.object);
    let tail = if preview {
        format!(" LIMIT {PREVIEW_ROWS}")
    } else {
        String::new()
    };
    format!("SELECT {names} FROM {object}{tail}")
}

fn verify_sqlite(
    conn: &rusqlite::Connection,
    name: &str,
    columns: &[ColumnShape],
    writing: bool,
) -> Result<(), AppError> {
    let kind: String = conn
        .query_row(
            "SELECT type FROM pragma_table_list WHERE schema='main' AND name=?1",
            [name],
            |row| row.get(0),
        )
        .map_err(sqlite::query_error)?;
    if kind != "table" {
        return Err(issue(
            "transfer_table",
            "Transfer requires an ordinary SQLite table.",
        ));
    }
    if writing && conn.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='trigger' AND tbl_name=?1)", [name], |row| row.get::<_, bool>(0)).map_err(sqlite::query_error)? {
        return Err(issue("transfer_table", "The destination has triggers that can affect the transfer."));
    }
    let mut statement = conn
        .prepare(
            "SELECT type, hidden, \"notnull\" FROM pragma_table_xinfo(?1, 'main') WHERE name=?2",
        )
        .map_err(sqlite::query_error)?;
    for column in columns {
        let (data_type, hidden, notnull): (String, i64, bool) = statement
            .query_row([name, &column.name], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|_| stale())?;
        if data_type != column.data_type || (writing && (hidden != 0 || notnull == column.nullable))
        {
            return Err(stale());
        }
    }
    Ok(())
}

async fn verify_mysql(
    client: &mut impl Queryable,
    profile: &ConnectionProfile,
    table: &str,
    columns: &[ColumnShape],
    writing: bool,
) -> Result<(), AppError> {
    let engine: Option<String> = client.exec_first("SELECT ENGINE FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? AND TABLE_TYPE='BASE TABLE'", (&profile.database, table)).await.map_err(|error| mysql::query_error(&error))?;
    if engine.as_deref() != Some("InnoDB") {
        return Err(issue(
            "transfer_table",
            "MySQL transfer requires InnoDB tables for snapshots and rollback.",
        ));
    }
    if writing && client.exec_first::<u64, _, _>("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE BINARY TRIGGER_SCHEMA=BINARY ? AND BINARY EVENT_OBJECT_TABLE=BINARY ? AND EVENT_MANIPULATION='INSERT'", (&profile.database, table)).await.map_err(|error| mysql::query_error(&error))?.is_some_and(|count| count != 0) {
        return Err(issue("transfer_table", "The destination has triggers that can affect the transfer."));
    }
    type Column = (String, String, String, Option<String>, String);
    let actual: Vec<Column> = client.exec("SELECT COLUMN_NAME,COLUMN_TYPE,IS_NULLABLE,COLLATION_NAME,EXTRA FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ?", (&profile.database, table)).await.map_err(|error| mysql::query_error(&error))?;
    for column in columns {
        if !actual
            .iter()
            .any(|(name, datatype, nullable, collation, extra)| {
                *name == column.name
                    && *datatype == column.data_type
                    && *collation == column.collation
                    && (*nullable == "YES") == column.nullable
                    && (!writing || importable(Engine::Mysql, Some(extra)))
            })
        {
            return Err(stale());
        }
    }
    Ok(())
}

async fn read(
    endpoint: Endpoint<'_>,
    plan: &TransferPlan,
    mut feed: Feed,
    sender: Option<mpsc::Sender<Frame>>,
) -> Result<Feed, AppError> {
    let sql = read_sql(endpoint, plan, feed.preview);
    let seconds = if feed.preview {
        PREVIEW_SECONDS
    } else {
        READ_SECONDS
    };
    match endpoint.profile.engine {
        Engine::Postgres => {
            let connection =
                Arc::new(connect_with_credentials(endpoint.profile, endpoint.credentials).await?);
            if *endpoint.identity != targets::postgres(&connection.client, endpoint.profile).await {
                return Err(stale());
            }
            let mut cancellation = CancelPgRead(Some(connection.clone()));
            let name = qualified(Engine::Postgres, &endpoint.relation.object);
            connection.client.batch_execute(&format!("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SET LOCAL lock_timeout='4s'; SET LOCAL statement_timeout='{seconds}s'; SET LOCAL TimeZone='UTC'; SET LOCAL DateStyle='ISO, YMD'; SET LOCAL bytea_output='hex'; LOCK TABLE {name} IN ACCESS SHARE MODE")).await.map_err(table_error)?;
            let metadata = pg_table::metadata(
                &connection.client,
                endpoint.profile,
                &endpoint.relation.object,
            )
            .await?;
            if metadata.kind != "r"
                || plan.source.iter().any(|column| {
                    !metadata.column(&column.name).is_ok_and(|live| {
                        live.data_type == column.data_type && live.nullable == column.nullable
                    })
                })
            {
                return Err(stale());
            }
            let stream = connection
                .client
                .simple_query_raw(&sql)
                .await
                .map_err(table_error)?;
            pin_mut!(stream);
            while let Some(message) = stream.next().await {
                if let SimpleQueryMessage::Row(row) = message.map_err(table_error)? {
                    let row = plan
                        .domains
                        .iter()
                        .enumerate()
                        .map(|(i, domain)| read_postgres(row.get(i), *domain))
                        .collect();
                    if feed.add(row, &plan.target)?
                        && let Some(sender) = &sender
                    {
                        sender
                            .send(feed.take())
                            .await
                            .map_err(|_| writer_finished())?;
                    }
                }
            }
            cancellation.0.take();
        }
        Engine::Mysql => {
            let mut conn =
                mysql::connect_profile(endpoint.profile, endpoint.credentials.database).await?;
            if *endpoint.identity != targets::mysql(&mut conn, endpoint.profile).await {
                return Err(stale());
            }
            conn.query_drop(format!("SET SESSION lock_wait_timeout=4, SESSION max_execution_time={seconds}000, SESSION time_zone='+00:00'")).await.map_err(|error| mysql::query_error(&error))?;
            conn.query_drop("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
                .await
                .map_err(|error| mysql::query_error(&error))?;
            conn.query_drop("START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY")
                .await
                .map_err(|_| source_failed())?;
            conn.query_drop(format!(
                "SELECT 1 FROM {} LIMIT 0",
                qualified(Engine::Mysql, &endpoint.relation.object)
            ))
            .await
            .map_err(|error| mysql::query_error(&error))?;
            verify_mysql(
                &mut conn,
                endpoint.profile,
                &endpoint.relation.object.name,
                &plan.source,
                false,
            )
            .await?;
            let mut cancellation = mysql::CancelRead::new(&conn);
            let mut stream = conn
                .exec_iter(sql, ())
                .await
                .map_err(|error| mysql::query_error(&error))?;
            while let Some(row) = stream
                .next()
                .await
                .map_err(|error| mysql::query_error(&error))?
            {
                let row = row
                    .unwrap()
                    .into_iter()
                    .zip(&plan.domains)
                    .map(|(value, domain)| read_mysql(value, *domain))
                    .collect();
                if feed.add(row, &plan.target)?
                    && let Some(sender) = &sender
                {
                    sender
                        .send(feed.take())
                        .await
                        .map_err(|_| writer_finished())?;
                }
            }
            stream
                .drop_result()
                .await
                .map_err(|error| mysql::query_error(&error))?;
            cancellation.disarm();
        }
        Engine::Sqlite => {
            let profile = endpoint.profile.clone();
            let identity = endpoint.identity.clone();
            let name = endpoint.relation.object.name.clone();
            let plan = plan.clone();
            return tokio::task::spawn_blocking(move || {
                let mut conn = sqlite::open_file(&profile, true)?;
                if identity != targets::sqlite(&profile) {
                    return Err(stale());
                }
                let control = feed.control.clone();
                conn.progress_handler(
                    1_000,
                    Some(move || {
                        control.cancel.is_cancelled()
                            || control.progress.stopped.load(Ordering::Relaxed)
                    }),
                )
                .map_err(sqlite::query_error)?;
                let tx = conn.unchecked_transaction().map_err(sqlite::query_error)?;
                verify_sqlite(&tx, &name, &plan.source, false)?;
                let mut statement = tx.prepare(&sql).map_err(sqlite::query_error)?;
                let mut rows = statement.query([]).map_err(sqlite::query_error)?;
                while let Some(row) = rows.next().map_err(sqlite::query_error)? {
                    let row = plan
                        .domains
                        .iter()
                        .enumerate()
                        .map(|(i, domain)| {
                            read_sqlite(row.get_ref(i).map_err(sqlite::query_error)?, *domain)
                        })
                        .collect();
                    if feed.add(row, &plan.target)?
                        && let Some(sender) = &sender
                    {
                        sender
                            .blocking_send(feed.take())
                            .map_err(|_| writer_finished())?;
                    }
                }
                Ok(feed)
            })
            .await
            .map_err(|_| source_failed())?;
        }
    }
    Ok(feed)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPreview {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

pub async fn preview(
    source: Endpoint<'_>,
    plan: &TransferPlan,
    control: TransferControl,
) -> Result<TransferPreview, AppError> {
    let feed = read(source, plan, Feed::new(control.clone(), true), None).await?;
    control.check()?;
    let rows = feed
        .buffer
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|value| match value {
                    Value::Binary(bytes) if bytes.len() > PREVIEW_CELL_BYTES / 2 => {
                        Some(format!("{}…", hex(&bytes[..PREVIEW_CELL_BYTES / 2])))
                    }
                    Value::Text(text) if text.len() > PREVIEW_CELL_BYTES => Some(format!(
                        "{}…",
                        &text[..text.floor_char_boundary(PREVIEW_CELL_BYTES)]
                    )),
                    _ => value.display(),
                })
                .collect()
        })
        .collect();
    Ok(TransferPreview {
        columns: plan
            .target
            .iter()
            .map(|column| column.name.clone())
            .collect(),
        rows,
    })
}

fn write_check(control: &TransferControl, permit: Option<&WritePermit>) -> Result<(), AppError> {
    control.check()?;
    if let Some(permit) = permit {
        permit.check()?;
    }
    Ok(())
}

fn check_count(
    control: &TransferControl,
    index: usize,
    count: Result<u64, AppError>,
) -> Result<(), AppError> {
    if matches!(count, Ok(1)) {
        control.progress.written.fetch_add(1, Ordering::Relaxed);
        return Ok(());
    }
    control.progress.rejected.fetch_add(1, Ordering::Relaxed);
    Err(insert_error(index))
}

/// Inserts one batch with one statement. A failed batch is repeated row by row to name the row.
async fn insert_mysql(
    tx: &mut mysql_async::Transaction<'_>,
    control: &TransferControl,
    base: &str,
    first: usize,
    rows: Vec<Result<Vec<MyValue>, AppError>>,
) -> Result<(), AppError> {
    let count = rows.len();
    let tuple = |width: usize| format!("({})", vec!["?"; width].join(", "));
    if let Ok(rows) = rows.iter().cloned().collect::<Result<Vec<_>, _>>() {
        let width = rows[0].len();
        let sql = format!("{base} {}", vec![tuple(width); count].join(", "));
        match tx.exec_drop(sql, Params::Positional(rows.concat())).await {
            Ok(()) if tx.affected_rows() == count as u64 => {
                control.progress.written.fetch_add(count, Ordering::Relaxed);
                return Ok(());
            }
            // A deadlock or lock timeout can end the transaction, so nothing may run after it.
            Err(mysql_async::Error::Server(error)) if ![1205, 1213].contains(&error.code) => {}
            _ => return Err(source_failed()),
        }
    }
    for (index, row) in rows.into_iter().enumerate() {
        let result = match row {
            Ok(values) => {
                let sql = format!("{base} {}", tuple(values.len()));
                tx.exec_drop(sql, Params::Positional(values))
                    .await
                    .map(|_| tx.affected_rows())
                    .map_err(|error| mysql::query_error(&error))
            }
            Err(error) => Err(error),
        };
        check_count(control, first + index, result)?;
    }
    Err(source_failed())
}

async fn write(
    target: Endpoint<'_>,
    source_engine: Engine,
    plan: &TransferPlan,
    mut receiver: mpsc::Receiver<Frame>,
    control: TransferControl,
    permit: Option<&WritePermit>,
) -> Result<(), AppError> {
    let engine = target.profile.engine;
    let name = qualified(engine, &target.relation.object);
    let columns = plan
        .target
        .iter()
        .map(|column| identifier(engine, &column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let base = format!("INSERT INTO {name} ({columns}) VALUES");
    match engine {
        Engine::Postgres => {
            let mut conn = connect_with_credentials(target.profile, target.credentials).await?;
            let live = targets::postgres(&conn.client, target.profile).await;
            if *target.identity != live {
                return Err(stale());
            }
            if let Some(permit) = permit {
                permit.verify_target(&live)?;
            }
            let tx = conn.client.transaction().await.map_err(table_error)?;
            let result = async {
                tx.batch_execute(&format!("SET LOCAL lock_timeout='5s'; SET LOCAL statement_timeout='24s'; SET LOCAL TimeZone='UTC'; SET LOCAL DateStyle='ISO, YMD'; LOCK TABLE {name} IN ROW EXCLUSIVE MODE")).await.map_err(table_error)?;
                let metadata = pg_table::metadata(&tx, target.profile, &target.relation.object).await?;
                if metadata.kind != "r" || !metadata.can_insert || tx.query_one("SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_trigger t JOIN pg_catalog.pg_class c ON c.oid=t.tgrelid JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1 AND c.relname=$2 AND NOT t.tgisinternal AND t.tgenabled<>'D')", &[&target.relation.object.schema, &target.relation.object.name]).await.map_err(table_error)?.get::<_, bool>(0) {
                    return Err(issue("transfer_table", "PostgreSQL transfer requires INSERT access on an ordinary table without user triggers."));
                }
                let bind = plan.target.iter().enumerate().map(|(index, column)| {
                    let live = metadata.column(&column.name)?;
                    if live.data_type != column.data_type || live.nullable != column.nullable { return Err(stale()); }
                    pg_table::insert_parameter(index + 1, live)
                }).collect::<Result<Vec<_>, _>>()?;
                let prepared = tx.prepare(&format!("{base} ({})", bind.join(", "))).await.map_err(table_error)?;
                let mut index = 0;
                while let Some(frame) = receiver.recv().await {
                    write_check(&control, permit)?;
                    let Frame::Rows(rows) = frame else { return Ok(()); };
                    // The driver sends these without waiting for each answer.
                    let results = join_all(rows.iter().map(|row| {
                        let values = row.iter().zip(&plan.domains).map(|(value, domain)| value.as_postgres(source_engine, *domain)).collect::<Vec<_>>();
                        let (tx, prepared) = (&tx, &prepared);
                        async move {
                            let bind = values.iter().map(|value| value as &(dyn ToSql + Sync)).collect::<Vec<_>>();
                            tx.execute(prepared, &bind).await
                        }
                    })).await;
                    for result in results {
                        check_count(&control, index, result.map_err(table_error))?;
                        index += 1;
                    }
                }
                Err(source_failed())
            }.await;
            if let Err(error) = result.and_then(|_| write_check(&control, permit)) {
                let _ = tx.rollback().await;
                return Err(error);
            }
            tx.commit().await.map_err(|error| {
                if commit_was_rejected(&error) {
                    table_error(error)
                } else {
                    unknown()
                }
            })?;
        }
        Engine::Mysql => {
            let mut conn =
                mysql::connect_profile(target.profile, target.credentials.database).await?;
            let live = targets::mysql(&mut conn, target.profile).await;
            if *target.identity != live {
                return Err(stale());
            }
            if let Some(permit) = permit {
                permit.verify_target(&live)?;
            }
            conn.query_drop("SET SESSION lock_wait_timeout=5, SESSION innodb_lock_wait_timeout=5, SESSION time_zone='+00:00', SESSION foreign_key_checks=1, SESSION sql_mode=CONCAT_WS(',',NULLIF(@@SESSION.sql_mode,''),'STRICT_ALL_TABLES','NO_ZERO_DATE','NO_ZERO_IN_DATE')").await.map_err(|error| mysql::query_error(&error))?;
            let mut tx = conn
                .start_transaction(mysql_async::TxOpts::default())
                .await
                .map_err(|error| mysql::query_error(&error))?;
            let result = async {
                tx.query_drop(format!("SELECT 1 FROM {name} LIMIT 0"))
                    .await
                    .map_err(|error| mysql::query_error(&error))?;
                verify_mysql(
                    &mut tx,
                    target.profile,
                    &target.relation.object.name,
                    &plan.target,
                    true,
                )
                .await?;
                let mut index = 0;
                while let Some(frame) = receiver.recv().await {
                    write_check(&control, permit)?;
                    let Frame::Rows(rows) = frame else {
                        return Ok(());
                    };
                    let rows = rows
                        .iter()
                        .map(|row| {
                            row.iter()
                                .zip(&plan.domains)
                                .map(|(value, domain)| value.as_mysql(source_engine, *domain))
                                .collect()
                        })
                        .collect::<Vec<_>>();
                    let count = rows.len();
                    insert_mysql(&mut tx, &control, &base, index, rows).await?;
                    index += count;
                }
                Err(source_failed())
            }
            .await;
            if let Err(error) = result.and_then(|_| write_check(&control, permit)) {
                let _ = tx.rollback().await;
                return Err(error);
            }
            tx.commit().await.map_err(|error| {
                if mysql::commit_was_rejected(&error) {
                    mysql::query_error(&error)
                } else {
                    unknown()
                }
            })?;
        }
        Engine::Sqlite => {
            let profile = target.profile.clone();
            let identity = target.identity.clone();
            let table = target.relation.object.name.clone();
            let columns = plan.target.clone();
            let permit = permit.cloned();
            tokio::task::spawn_blocking(move || {
                let mut conn = sqlite::open_file(&profile, false)?;
                let live = targets::sqlite(&profile);
                if identity != live {
                    return Err(stale());
                }
                if let Some(permit) = &permit {
                    permit.verify_target(&live)?;
                }
                let tx = conn
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(sqlite::query_error)?;
                let result = (|| {
                    verify_sqlite(&tx, &table, &columns, true)?;
                    let mut prepared = tx
                        .prepare(&format!("{base} ({})", vec!["?"; columns.len()].join(", ")))
                        .map_err(sqlite::query_error)?;
                    let mut index = 0;
                    while let Some(frame) = receiver.blocking_recv() {
                        write_check(&control, permit.as_ref())?;
                        let Frame::Rows(rows) = frame else {
                            return Ok(());
                        };
                        for row in rows {
                            control.check()?;
                            let values = row
                                .iter()
                                .map(Value::as_sqlite)
                                .collect::<Result<Vec<_>, _>>();
                            let count = values.and_then(|values| {
                                prepared
                                    .execute(rusqlite::params_from_iter(values))
                                    .map(|rows| rows as u64)
                                    .map_err(sqlite::query_error)
                            });
                            check_count(&control, index, count)?;
                            index += 1;
                        }
                    }
                    Err(source_failed())
                })();
                if let Err(error) = result.and_then(|_| write_check(&control, permit.as_ref())) {
                    let _ = tx.rollback();
                    return Err(error);
                }
                tx.commit().map_err(sqlite::query_error)
            })
            .await
            .map_err(|_| unknown())??;
        }
    }
    Ok(())
}

pub async fn run(
    source: Endpoint<'_>,
    target: Endpoint<'_>,
    plan: &TransferPlan,
    control: TransferControl,
    permit: Option<&WritePermit>,
) -> TransferReport {
    let (sender, receiver) = mpsc::channel(1);
    let reader = async {
        let sender = sender;
        let mut feed = tokio::select! {
            biased;
            _ = control.cancel.requested() => return Err(cancelled()),
            result = tokio::time::timeout(Duration::from_secs(READ_SECONDS), read(source, plan, Feed::new(control.clone(), false), Some(sender.clone()))) => {
                result.map_err(|_| issue("transfer_timeout", "Reading the source snapshot timed out."))??
            }
        };
        if !feed.buffer.is_empty() {
            sender
                .send(feed.take())
                .await
                .map_err(|_| writer_finished())?;
        }
        sender
            .send(Frame::Complete)
            .await
            .map_err(|_| writer_finished())
    };
    let writer = async {
        let result = write(
            target,
            source.profile.engine,
            plan,
            receiver,
            control.clone(),
            permit,
        )
        .await;
        control.progress.stopped.store(true, Ordering::Relaxed);
        result
    };
    let (read, write) = tokio::join!(reader, writer);
    let error = match (read, write) {
        (Err(error), Err(other))
            if other.code == "transfer_source" || error.code == "transfer_cancelled" =>
        {
            Some(error)
        }
        (_, result) => result.err(),
    };
    let mut report = control.progress.snapshot();
    report.status = match error.as_ref().map(|error| error.code) {
        None => "committed",
        Some("transfer_cancelled") => "cancelled",
        Some("transfer_unknown") => "unknown",
        Some(_) => "rolledBack",
    };
    if report.status != "committed" {
        report.written = 0;
    }
    report.error = error.map(|mut error| {
        error.details = None;
        // Database diagnostics may contain raw source or existing destination values.
        if !matches!(
            error.code,
            "lossy_conversion"
                | "transfer_row"
                | "transfer_limit"
                | "transfer_cancelled"
                | "transfer_unknown"
                | "transfer_stale"
                | "transfer_timeout"
                | "transfer_table"
                | "production_locked"
                | "target_changed"
                | "masking_changed"
        ) {
            error = issue(
                "transfer_failed",
                "The transfer stopped before the destination committed.",
            );
        }
        error
    });
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{ObjectKind, ObjectRef};
    use std::path::Path;

    fn object(id: &str, name: &str) -> ObjectRef {
        ObjectRef {
            connection_id: id.into(),
            database: "main".into(),
            schema: Some("main".into()),
            kind: ObjectKind::Table,
            name: name.into(),
            relation: None,
            data_type: None,
        }
    }

    fn mapping(names: &[&str]) -> Vec<ColumnMap> {
        names
            .iter()
            .map(|name| ColumnMap {
                source: (*name).into(),
                target: (*name).into(),
            })
            .collect()
    }

    fn relation(engine: Engine, types: [&str; 3]) -> RelationShape {
        RelationShape {
            object: object("test", "data"),
            columns: ["n", "s", "b"]
                .iter()
                .zip(types)
                .map(|(name, datatype)| ColumnShape {
                    name: (*name).into(),
                    data_type: datatype.into(),
                    nullable: *name != "n",
                    default_value: None,
                    special: None,
                    collation: (engine == Engine::Mysql).then_some("utf8mb4_bin".into()),
                })
                .collect(),
            primary_key: vec!["n".into()],
            foreign_keys: Vec::new(),
            definitions: Default::default(),
            plain_table: true,
        }
    }

    #[test]
    fn m07_validate_mapping() {
        let matrix = [
            (
                Engine::Postgres,
                relation(Engine::Postgres, ["bigint", "text", "bytea"]),
            ),
            (
                Engine::Mysql,
                relation(Engine::Mysql, ["bigint", "longtext", "longblob"]),
            ),
            (
                Engine::Sqlite,
                relation(Engine::Sqlite, ["INTEGER", "TEXT", "BLOB"]),
            ),
        ];
        let columns = mapping(&["n", "s", "b"]);
        for (source_engine, source) in &matrix {
            for (target_engine, target) in &matrix {
                assert!(
                    validate_mapping((*source_engine, source), (*target_engine, target), &columns)
                        .is_ok(),
                    "{source_engine:?} → {target_engine:?}"
                );
            }
        }
        let small = relation(Engine::Postgres, ["integer", "text", "bytea"]);
        assert!(
            matches!(validate_mapping((Engine::Postgres, &matrix[0].1), (Engine::Postgres, &small), &columns), Err(error) if error.code == "lossy_conversion")
        );
        let zoned = domain(Engine::Postgres, "timestamp with time zone").unwrap();
        let naive = domain(Engine::Mysql, "datetime(6)").unwrap();
        assert!(!compatible(zoned, naive));
        assert!(compatible(
            zoned,
            domain(Engine::Mysql, "timestamp(6)").unwrap()
        ));
        assert!(!compatible(
            domain(Engine::Mysql, "decimal(12,3)").unwrap(),
            domain(Engine::Postgres, "numeric(12,2)").unwrap()
        ));
    }

    fn profile(id: &str, path: &Path, read_only: bool) -> ConnectionProfile {
        serde_json::from_value(serde_json::json!({ "id": id, "label": id, "engine": "sqlite", "database":"main",
            "sqlitePath": path, "sqliteReadOnly": read_only, "environment": "local", "saveHistory": false })).unwrap()
    }

    #[tokio::test]
    async fn m07_sqlite_transfer_rolls_back_second_batch_and_preserves_bigint_null_and_binary() {
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join("source.sqlite");
        let target_path = directory.path().join("target.sqlite");
        let source_db = rusqlite::Connection::open(&source_path).unwrap();
        let target_db = rusqlite::Connection::open(&target_path).unwrap();
        source_db.execute_batch("CREATE TABLE data(n INTEGER PRIMARY KEY,s TEXT,b BLOB); WITH RECURSIVE idx(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM idx WHERE n<501) INSERT INTO data SELECT n,NULL,X'ff0001' FROM idx; INSERT INTO data VALUES(9223372036854775807,'💾',X'00ff');").unwrap();
        target_db.execute_batch("CREATE TABLE data(n INTEGER PRIMARY KEY,s TEXT,b BLOB); INSERT INTO data VALUES(501,'existing',NULL);").unwrap();
        let source = profile("11111111-1111-4111-8111-111111111111", &source_path, true);
        let target = profile("22222222-2222-4222-8222-222222222222", &target_path, false);
        let secret = ConnectCredentials {
            database: None,
            ssh: None,
            reuse_tunnel: false,
        };
        let left = super::super::table(
            &source,
            secret,
            &object("11111111-1111-4111-8111-111111111111", "data"),
        )
        .await
        .unwrap();
        let right = super::super::table(
            &target,
            secret,
            &object("22222222-2222-4222-8222-222222222222", "data"),
        )
        .await
        .unwrap();
        let identity = targets::sqlite(&source);
        let target_identity = targets::sqlite(&target);
        let from = Endpoint {
            profile: &source,
            credentials: secret,
            relation: &left,
            identity: &identity,
        };
        let to = Endpoint {
            profile: &target,
            credentials: secret,
            relation: &right,
            identity: &target_identity,
        };
        let plan = validate_mapping(
            (Engine::Sqlite, &left),
            (Engine::Sqlite, &right),
            &mapping(&["n", "s", "b"]),
        )
        .unwrap();
        validate_endpoints(from, to).unwrap();
        let sampled = preview(from, &plan, TransferControl::default())
            .await
            .unwrap();
        assert_eq!(sampled.rows.len(), 20);
        let failed = run(from, to, &plan, TransferControl::default(), None).await;
        assert_eq!(
            (failed.status, failed.written, failed.rejected),
            ("rolledBack", 0, 1)
        );
        let error = failed.error.unwrap();
        assert_eq!(error.code, "transfer_row");
        assert!(error.message.contains("501"));
        assert_eq!(
            target_db
                .query_row("SELECT count(*) FROM data", [], |row| row.get::<_, u32>(0))
                .unwrap(),
            1
        );
        target_db.execute("DELETE FROM data", []).unwrap();
        let result = run(from, to, &plan, TransferControl::default(), None).await;
        assert_eq!(
            (result.status, result.read, result.written),
            ("committed", 502, 502)
        );
        let value = target_db
            .query_row(
                "SELECT n,s,b FROM data ORDER BY n DESC LIMIT 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(value, (i64::MAX, "💾".into(), vec![0, 255]));
        assert!(
            target_db
                .query_row("SELECT s IS NULL FROM data WHERE n=1", [], |row| row
                    .get::<_, bool>(0))
                .unwrap()
        );
        let alias = profile("33333333-3333-4333-8333-333333333333", &source_path, false);
        let alias = Endpoint {
            profile: &alias,
            identity: &identity,
            ..from
        };
        assert_eq!(
            validate_endpoints(from, alias).unwrap_err().code,
            "transfer_same_table"
        );
    }
}
