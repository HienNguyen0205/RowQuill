pub mod cross_source;
pub mod generate;
mod import;
pub mod search;
pub mod transfer;

use cross_source::{JoinCancellation, StopReads};
#[cfg(any(feature = "desktop", test))]
pub(crate) use import::apply_generated_import;
pub(crate) use import::apply_import_guarded;

pub use import::{
    ImportFile, ImportMapping, ImportPreview, ImportReport, apply_import, importable, parse_import,
};

use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::{identifier, mysql, sqlite},
    error::AppError,
    export::{ExportReport, UTF8_BOM, write_row},
    postgres::{
        connection::{ConnectCredentials, PgConnection, connect_with_credentials},
        table::table_error,
    },
    profiles::{ConnectionProfile, Engine},
    schema_tools::{self, RelationShape},
};
use futures_util::{StreamExt, pin_mut};
use mysql_async::prelude::Queryable;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io::{BufWriter, Write as _},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio_postgres::SimpleQueryMessage;

const COMPARE_ROWS: usize = 2_000;
const COMPARE_BYTES: usize = 4 * 1024 * 1024;
const PREVIEW_CHANGES: usize = 100;

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut value = String::with_capacity(bytes.len() * 2 + 2);
    value.push_str("0x");
    for byte in bytes {
        write!(value, "{byte:02x}").unwrap();
    }
    value
}

fn issue(code: &'static str, message: &str) -> AppError {
    AppError::new(code, message, false)
}

pub async fn table(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
) -> Result<RelationShape, AppError> {
    let schema = object
        .schema
        .as_ref()
        .filter(|_| {
            object.kind == ObjectKind::Table
                && !object.name.is_empty()
                && !object.name.contains('\0')
        })
        .ok_or_else(|| issue("data_table", "Choose a table from the database explorer."))?;
    let scope = ObjectRef {
        name: schema.clone(),
        kind: ObjectKind::Schema,
        relation: None,
        data_type: None,
        ..object.clone()
    };
    schema_tools::read_catalog(profile, credentials, &scope, Some(&object.name))
        .await?
        .into_iter()
        .find(|entry| entry.object.kind == ObjectKind::Table && entry.object.name == object.name)
        .ok_or_else(|| {
            issue(
                "data_table",
                "This table is no longer available. Refresh the database explorer.",
            )
        })
}

fn qualified(engine: Engine, object: &ObjectRef) -> String {
    format!(
        "{}.{}",
        identifier(engine, object.schema.as_deref().unwrap_or_default()),
        identifier(engine, &object.name)
    )
}

fn select(
    engine: Engine,
    relation: &RelationShape,
    columns: &[String],
    limit: Option<usize>,
) -> String {
    let names = columns
        .iter()
        .map(|name| identifier(engine, name))
        .collect::<Vec<_>>()
        .join(", ");
    let table = qualified(engine, &relation.object);
    let tail = limit.map_or(String::new(), |limit| format!(" LIMIT {limit}"));
    format!("SELECT {names} FROM {table}{tail}")
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Cell {
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage: Option<&'static str>,
}

impl From<Option<String>> for Cell {
    fn from(value: Option<String>) -> Self {
        Self {
            value,
            storage: None,
        }
    }
}

trait Sink: Send + 'static {
    fn row(&mut self, row: Vec<Cell>) -> Result<(), AppError>;

    fn complete(&self) -> bool {
        false
    }
}

struct CancelPgRead(Option<Arc<PgConnection>>);

impl Drop for CancelPgRead {
    fn drop(&mut self) {
        // Keep the dedicated connection alive until its server-side cancel request is sent.
        if let Some(connection) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), connection.cancel()).await;
            });
        }
    }
}

#[derive(Default)]
struct ReadOptions {
    stop: Option<Arc<AtomicBool>>,
    bounded: bool,
    canonical_time: bool,
}

fn read_setup(engine: Engine, options: &ReadOptions) -> String {
    let mut setup = match (engine, options.bounded) {
        (Engine::Postgres, false) => "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'",
        (Engine::Postgres, true) => {
            "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'; SET LOCAL statement_timeout = '24s'"
        }
        (Engine::Mysql, false) => "SET SESSION lock_wait_timeout = 4",
        (Engine::Mysql, true) => {
            "SET SESSION lock_wait_timeout = 4, SESSION max_execution_time = 24000"
        }
        (Engine::Sqlite, _) => "",
    }
    .to_owned();
    if options.canonical_time {
        setup.push_str(match engine {
            Engine::Postgres => {
                "; SET LOCAL TimeZone = 'UTC'; SET LOCAL DateStyle = 'ISO, YMD'; SET LOCAL IntervalStyle = 'postgres'"
            }
            Engine::Mysql => ", SESSION time_zone = '+00:00'",
            Engine::Sqlite => "",
        });
    }
    setup
}

async fn scan<T: Sink>(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    sql: String,
    mut sink: T,
    options: ReadOptions,
) -> Result<T, AppError> {
    let setup = read_setup(profile.engine, &options);
    match profile.engine {
        Engine::Postgres => {
            let connection = Arc::new(connect_with_credentials(profile, credentials).await?);
            let mut cancellation = CancelPgRead(Some(connection.clone()));
            connection
                .client
                .batch_execute(&setup)
                .await
                .map_err(table_error)?;
            let stream = connection
                .client
                .simple_query_raw(&sql)
                .await
                .map_err(table_error)?;
            pin_mut!(stream);
            while let Some(message) = stream.next().await {
                if let SimpleQueryMessage::Row(row) = message.map_err(table_error)? {
                    sink.row(
                        (0..row.len())
                            .map(|index| row.get(index).map(str::to_owned).into())
                            .collect(),
                    )?;
                    if sink.complete() {
                        return Ok(sink);
                    }
                }
            }
            cancellation.0.take();
        }
        Engine::Mysql => {
            let mut conn = mysql::connect_profile(profile, credentials.database).await?;
            conn.query_drop(setup)
                .await
                .map_err(|error| mysql::query_error(&error))?;
            conn.query_drop("START TRANSACTION READ ONLY")
                .await
                .map_err(|error| mysql::query_error(&error))?;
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
                sink.row(
                    mysql::decode_full(row)
                        .into_iter()
                        .map(Cell::from)
                        .collect(),
                )?;
                if sink.complete() {
                    return Ok(sink);
                }
            }
            cancellation.disarm();
            stream
                .drop_result()
                .await
                .map_err(|error| mysql::query_error(&error))?;
        }
        Engine::Sqlite => {
            let profile = profile.clone();
            return tokio::task::spawn_blocking(move || {
                use rusqlite::types::ValueRef;
                let mut conn = sqlite::open_file(&profile, true)?;
                if let Some(stop) = options.stop {
                    conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML, false)
                        .map_err(sqlite::query_error)?;
                    conn.progress_handler(1_000, Some(move || stop.load(Ordering::Relaxed)))
                        .map_err(sqlite::query_error)?;
                }
                let mut statement = conn.prepare(&sql).map_err(sqlite::query_error)?;
                let width = statement.column_count();
                let mut rows = statement.query([]).map_err(sqlite::query_error)?;
                while let Some(row) = rows.next().map_err(sqlite::query_error)? {
                    let cells = (0..width)
                        .map(|index| {
                            let (value, storage) =
                                match row.get_ref(index).map_err(sqlite::query_error)? {
                                    ValueRef::Null => return Ok(Cell::from(None)),
                                    ValueRef::Integer(value) => (value.to_string(), "integer"),
                                    ValueRef::Real(value) => (format!("{value:?}"), "real"),
                                    ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
                                        Ok(value) => (value.to_owned(), "text"),
                                        Err(_) => (hex(bytes), "invalid UTF-8"),
                                    },
                                    ValueRef::Blob(bytes) => (hex(bytes), "blob"),
                                };
                            Ok(Cell {
                                value: Some(value),
                                storage: Some(storage),
                            })
                        })
                        .collect::<Result<Vec<_>, AppError>>()?;
                    sink.row(cells)?;
                    if sink.complete() {
                        break;
                    }
                }
                Ok(sink)
            })
            .await
            .map_err(|_| issue("data_worker", "The SQLite reader stopped unexpectedly."))?;
        }
    }
    Ok(sink)
}

#[derive(Default)]
struct Sample {
    rows: Vec<Vec<Cell>>,
    bytes: usize,
}

impl Sink for Sample {
    fn row(&mut self, row: Vec<Cell>) -> Result<(), AppError> {
        self.bytes += row
            .iter()
            .map(|cell| 32 + cell.value.as_ref().map_or(0, String::len))
            .sum::<usize>();
        if self.rows.len() == COMPARE_ROWS || self.bytes > COMPARE_BYTES {
            return Err(issue(
                "data_size",
                "Table comparison supports up to 2,000 rows and 4 MiB of values per side.",
            ));
        }
        self.rows.push(row);
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDiff {
    pub columns: Vec<String>,
    pub primary_key: Vec<String>,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub equal: usize,
    pub changes: Vec<DataChange>,
}

#[derive(Debug, Serialize)]
pub struct DataChange {
    pub kind: &'static str,
    pub key: Vec<Cell>,
    pub before: Option<Vec<Cell>>,
    pub after: Option<Vec<Cell>>,
}

pub async fn compare_data(
    source: (&ConnectionProfile, ConnectCredentials<'_>, &ObjectRef),
    target: (&ConnectionProfile, ConnectCredentials<'_>, &ObjectRef),
) -> Result<DataDiff, AppError> {
    if source.0.engine != target.0.engine {
        return Err(issue(
            "data_engine",
            "Choose two tables on the same database engine for data comparison.",
        ));
    }
    let (left, right) = tokio::try_join!(
        table(source.0, source.1, source.2),
        table(target.0, target.1, target.2)
    )?;
    let columns = left
        .columns
        .iter()
        .map(|column| column.name.clone())
        .collect::<Vec<_>>();
    if columns.is_empty()
        || left.primary_key.is_empty()
        || left.primary_key != right.primary_key
        || left
            .columns
            .iter()
            .map(|column| (&column.name, &column.data_type))
            .collect::<BTreeMap<_, _>>()
            != right
                .columns
                .iter()
                .map(|column| (&column.name, &column.data_type))
                .collect()
    {
        return Err(issue(
            "data_key",
            "Both tables need matching column names, types and primary keys.",
        ));
    }
    let limit = Some(COMPARE_ROWS + 1);
    let (left_rows, right_rows) = tokio::time::timeout(Duration::from_secs(45), async {
        tokio::try_join!(
            scan(
                source.0,
                source.1,
                select(source.0.engine, &left, &columns, limit),
                Sample::default(),
                ReadOptions {
                    canonical_time: true,
                    ..Default::default()
                }
            ),
            scan(
                target.0,
                target.1,
                select(target.0.engine, &right, &columns, limit),
                Sample::default(),
                ReadOptions {
                    canonical_time: true,
                    ..Default::default()
                }
            ),
        )
    })
    .await
    .map_err(|_| issue("data_timeout", "Reading the tables timed out."))??;
    diff_rows(columns, left.primary_key, left_rows.rows, right_rows.rows)
}

fn diff_rows(
    columns: Vec<String>,
    primary_key: Vec<String>,
    source: Vec<Vec<Cell>>,
    target: Vec<Vec<Cell>>,
) -> Result<DataDiff, AppError> {
    let positions = primary_key
        .iter()
        .map(|name| {
            columns
                .iter()
                .position(|column| column == name)
                .ok_or_else(|| {
                    issue(
                        "data_key",
                        "The primary key is missing from the selected columns.",
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let index = |rows: Vec<Vec<Cell>>| {
        let mut indexed = BTreeMap::new();
        for row in rows {
            let key = positions
                .iter()
                .map(|position| row[*position].clone())
                .collect::<Vec<_>>();
            if key.iter().any(|cell| cell.value.is_none()) || indexed.insert(key, row).is_some() {
                return Err(issue(
                    "data_key",
                    "Comparison requires unique, non-NULL primary key values.",
                ));
            }
        }
        Ok(indexed)
    };
    let mut desired = index(source)?;
    let mut current = index(target)?;
    let keys = desired
        .keys()
        .chain(current.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut result = DataDiff {
        columns,
        primary_key,
        added: 0,
        removed: 0,
        changed: 0,
        equal: 0,
        changes: Vec::new(),
    };
    for key in keys {
        let after = desired.remove(&key);
        let before = current.remove(&key);
        let kind = match (&before, &after) {
            (None, Some(_)) => {
                result.added += 1;
                "added"
            }
            (Some(_), None) => {
                result.removed += 1;
                "removed"
            }
            (Some(before), Some(after)) if before != after => {
                result.changed += 1;
                "changed"
            }
            _ => {
                result.equal += 1;
                continue;
            }
        };
        if result.changes.len() < PREVIEW_CHANGES {
            result.changes.push(DataChange {
                kind,
                key,
                before,
                after,
            });
        }
    }
    Ok(result)
}

#[derive(Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvOptions {
    pub neutralize: bool,
    pub utf8_bom: bool,
}

struct CsvSink {
    output: BufWriter<std::fs::File>,
    rows: usize,
    neutralize: bool,
    masking: Option<crate::masking::MaskLease>,
    origins: Vec<crate::masking::ColumnOrigin>,
}

fn file_error(_: std::io::Error) -> AppError {
    issue("data_file", "Could not write the selected CSV file.")
}

impl Sink for CsvSink {
    fn row(&mut self, mut row: Vec<Cell>) -> Result<(), AppError> {
        if let Some(masking) = &self.masking {
            masking.check()?;
            let unknown = crate::masking::ColumnOrigin::default();
            for (index, cell) in row.iter_mut().enumerate() {
                let binary = cell
                    .storage
                    .is_some_and(|kind| matches!(kind, "blob" | "invalid UTF-8"));
                masking.project_in_place(
                    self.origins.get(index).unwrap_or(&unknown),
                    &mut cell.value,
                    binary,
                );
            }
        }
        let fields = row
            .iter()
            .map(|cell| match cell.value.as_deref() {
                None => std::borrow::Cow::Borrowed("\\N"),
                Some(text) if text.starts_with('\\') => {
                    std::borrow::Cow::Owned(format!("\\{text}"))
                }
                Some(text) => std::borrow::Cow::Borrowed(text),
            })
            .collect::<Vec<_>>();
        write_row(
            &mut self.output,
            fields.iter().map(|value| value.as_ref()),
            self.neutralize,
        )
        .map_err(file_error)?;
        self.rows += 1;
        Ok(())
    }
}

pub async fn export_table(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
    path: &Path,
    options: CsvOptions,
    cancel: &JoinCancellation,
) -> Result<ExportReport, AppError> {
    export_table_masked(profile, credentials, object, path, options, cancel, None).await
}

pub(crate) async fn export_table_masked(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
    path: &Path,
    CsvOptions {
        neutralize,
        utf8_bom,
    }: CsvOptions,
    cancel: &JoinCancellation,
    masking: Option<crate::masking::MaskLease>,
) -> Result<ExportReport, AppError> {
    let cancelled = || AppError::new("export_cancelled", "The export was cancelled.", false);
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
    {
        return Err(issue(
            "data_file",
            "Choose a destination with a .csv extension.",
        ));
    }
    if let Some(sqlite_path) = &profile.sqlite_path
        && let (Ok(source), Ok(target)) = (std::fs::canonicalize(sqlite_path), path.canonicalize())
        && (source == target
            || (cfg!(windows)
                && source.to_string_lossy().to_lowercase()
                    == target.to_string_lossy().to_lowercase()))
    {
        return Err(issue(
            "data_file",
            "Choose a destination separate from the SQLite database.",
        ));
    }
    let stop = StopReads(Arc::new(AtomicBool::new(false)));
    let export = async {
        if let Some(masking) = &masking {
            masking.check()?;
        }
        let relation = table(profile, credentials, object).await?;
        let columns = relation
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| issue("data_file", "Choose a local destination file."))?;
        // The path stays here, so cancelling removes the file even while a blocking reader writes it.
        let (file, temporary) = tempfile::NamedTempFile::new_in(parent)
            .map_err(file_error)?
            .into_parts();
        let mut sink = CsvSink {
            output: BufWriter::new(file),
            rows: 0,
            neutralize,
            masking: masking.clone(),
            origins: columns
                .iter()
                .map(|column| {
                    crate::masking::ColumnOrigin::object(
                        &relation.object,
                        column,
                        relation.plain_table,
                    )
                })
                .collect(),
        };
        if utf8_bom {
            sink.output.write_all(UTF8_BOM).map_err(file_error)?;
        }
        write_row(
            &mut sink.output,
            columns.iter().map(String::as_str),
            neutralize,
        )
        .map_err(file_error)?;
        let mut sink = scan(
            profile,
            credentials,
            select(profile.engine, &relation, &columns, None),
            sink,
            ReadOptions {
                stop: Some(stop.0.clone()),
                bounded: false,
                // A MySQL TIMESTAMP carries no offset, so forcing UTC would silently change the file.
                canonical_time: false,
            },
        )
        .await?;
        sink.output.flush().map_err(file_error)?;
        let file = sink
            .output
            .into_inner()
            .map_err(|error| file_error(error.into_error()))?;
        file.sync_all().map_err(file_error)?;
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let _guard = masking
            .as_ref()
            .map(crate::masking::MaskLease::guard)
            .transpose()?;
        temporary
            .persist(path)
            .map_err(|error| file_error(error.error))?;
        Ok(ExportReport { rows: sink.rows })
    };
    tokio::select! {
        biased;
        () = cancel.requested() => Err(cancelled()),
        result = export => match (result, &masking) {
            (Err(error), Some(lease)) => {
                lease.check()?;
                if matches!(error.code, "export_cancelled" | "data_file") { Err(error) } else { Err(lease.sanitize_error(error)) }
            }
            (result, _) => result,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s04_project_cell_full_table_csv_and_policy_change() {
        use crate::masking::{ColumnOrigin, MaskPolicy, MaskRegistry, MaskRule, Treatment};
        let registry = MaskRegistry::default();
        let policy = MaskPolicy {
            strict: true,
            rules: vec![MaskRule {
                schema: Some("main".into()),
                table: Some("people".into()),
                column: "secret".into(),
                treatment: Treatment::Full,
                token: true,
            }],
        };
        let masking = registry.read("profile", || Ok(Some(policy))).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("full.csv");
        let mut sink = CsvSink {
            output: BufWriter::new(std::fs::File::create(&path).unwrap()),
            rows: 0,
            neutralize: true,
            origins: ["id", "secret"]
                .map(|column| ColumnOrigin::table("main", "people", column))
                .to_vec(),
            masking: Some(masking),
        };
        sink.row(vec![
            Some("visible".into()).into(),
            Some("secret42".into()).into(),
        ])
        .unwrap();
        registry.update("profile", || Ok(())).unwrap();
        let error = sink
            .row(vec![
                Some("second".into()).into(),
                Some("secret42".into()).into(),
            ])
            .unwrap_err();
        assert_eq!(error.code, "mask_policy_changed");
        sink.output.flush().unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "visible,••••\r\n");
    }

    #[test]
    fn read_setup_bounds_lock_waits_and_optionally_the_statement() {
        let bounded = ReadOptions {
            bounded: true,
            ..Default::default()
        };
        assert_eq!(
            read_setup(Engine::Postgres, &ReadOptions::default()),
            "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'"
        );
        assert_eq!(
            read_setup(Engine::Postgres, &bounded),
            "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'; SET LOCAL statement_timeout = '24s'"
        );
        assert_eq!(
            read_setup(Engine::Mysql, &ReadOptions::default()),
            "SET SESSION lock_wait_timeout = 4"
        );
        assert_eq!(
            read_setup(Engine::Mysql, &bounded),
            "SET SESSION lock_wait_timeout = 4, SESSION max_execution_time = 24000"
        );
        let canonical = ReadOptions {
            canonical_time: true,
            ..Default::default()
        };
        assert!(read_setup(Engine::Postgres, &canonical).ends_with(
            "; SET LOCAL TimeZone = 'UTC'; SET LOCAL DateStyle = 'ISO, YMD'; SET LOCAL IntervalStyle = 'postgres'"
        ));
        assert!(read_setup(Engine::Mysql, &canonical).ends_with(", SESSION time_zone = '+00:00'"));
    }
}
