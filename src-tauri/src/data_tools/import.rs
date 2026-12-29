use super::{issue, qualified, table};
use crate::{
    catalog::ObjectRef,
    driver::{identifier, mysql, sqlite},
    error::AppError,
    postgres::{
        connection::{ConnectCredentials, commit_was_rejected, connect_with_credentials},
        table::{self as pg_table, table_error},
    },
    profiles::{ConnectionProfile, Engine},
};
use mysql_async::{Params, TxOpts, Value as MysqlValue, prelude::Queryable};
use serde::{
    Deserialize, Serialize,
    de::{Error as _, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::{Read, Take},
    path::Path,
};
use tokio_postgres::types::ToSql;

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ROWS: usize = 2_000;
const MAX_COLUMNS: usize = 128;
const MAX_ISSUES: usize = 50;

pub struct ImportFile {
    columns: Vec<String>,
    rows: Vec<InputRow>,
    issues: Vec<ImportIssue>,
}

struct InputRow {
    line: usize,
    cells: Vec<Option<String>>,
}

#[derive(Clone, Serialize)]
pub struct ImportIssue {
    pub line: usize,
    pub message: String,
}

#[derive(Serialize)]
pub struct ImportPreview {
    pub columns: Vec<String>,
    pub rows: usize,
    pub sample: Vec<Vec<Option<String>>>,
    pub issues: Vec<ImportIssue>,
}

impl ImportFile {
    pub fn preview(&self) -> ImportPreview {
        let mut bytes = 0;
        let sample = self
            .rows
            .iter()
            .take(10)
            .map(|row| {
                row.cells
                    .iter()
                    .map(|value| {
                        value.as_ref().map(|value| {
                            let sample = value.chars().take(120).collect::<String>();
                            bytes += sample.len();
                            if bytes > 32_768 {
                                return "…".into();
                            }
                            if sample.len() < value.len() {
                                format!("{sample}…")
                            } else {
                                sample
                            }
                        })
                    })
                    .collect()
            })
            .collect();
        ImportPreview {
            columns: self.columns.clone(),
            rows: self.rows.len(),
            sample,
            issues: self.issues.clone(),
        }
    }

    fn push_issue(&mut self, line: usize, message: impl Into<String>) {
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(ImportIssue {
                line,
                message: message.into(),
            });
        }
    }
}

impl ImportFile {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        let file = std::fs::File::open(path)
            .map_err(|_| issue("import_file", "Could not read the selected file."))?;
        if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return Err(issue("import_file", "Choose a regular CSV or JSON file."));
        }
        let format = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        let mut reader: Take<_> = file.take(MAX_BYTES + 1);
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .map_err(|_| issue("import_file", "Could not read the selected file."))?;
        parse_import(&bytes, format)
    }
}

fn limits() -> AppError {
    issue(
        "import_size",
        "Import supports up to 8 MiB, 2,000 rows and 128 columns per file.",
    )
}

fn valid_headers(columns: &[String]) -> bool {
    !columns.is_empty()
        && columns.len() <= MAX_COLUMNS
        && columns
            .iter()
            .all(|column| !column.trim().is_empty() && column.len() <= 1_024)
        && columns.iter().collect::<BTreeSet<_>>().len() == columns.len()
}

pub fn parse_import(bytes: &[u8], format: &str) -> Result<ImportFile, AppError> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(limits());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if format.eq_ignore_ascii_case("csv") {
        return parse_csv(bytes);
    }
    if format.eq_ignore_ascii_case("json") {
        return parse_json(bytes);
    }
    Err(issue(
        "import_format",
        "Choose a file with a .csv or .json extension.",
    ))
}

fn empty_file(columns: Vec<String>) -> ImportFile {
    ImportFile {
        columns,
        rows: Vec::new(),
        issues: Vec::new(),
    }
}

fn parse_csv(bytes: &[u8]) -> Result<ImportFile, AppError> {
    validate_csv_quotes(bytes)?;
    let lines = bytes
        .iter()
        .enumerate()
        .filter_map(|(index, byte)| {
            (*byte == b'\n' || (*byte == b'\r' && bytes.get(index + 1) != Some(&b'\n')))
                .then_some(index + 1)
        })
        .collect::<Vec<_>>();
    let physical_line = |position: Option<&csv::Position>, fallback: usize| {
        position.map_or(fallback, |position| {
            let offset = position.byte() as usize;
            let offset = offset
                + usize::from(
                    bytes.get(offset) == Some(&b'\n') && offset > 0 && bytes[offset - 1] == b'\r',
                );
            lines.partition_point(|start| *start <= offset) + 1
        })
    };
    let mut reader = csv::Reader::from_reader(bytes);
    let columns: Vec<_> = reader
        .headers()
        .map_err(|_| {
            issue(
                "import_headers",
                "The CSV header could not be read as UTF-8.",
            )
        })?
        .iter()
        .map(str::to_owned)
        .collect();
    if !valid_headers(&columns) {
        return Err(issue(
            "import_headers",
            "CSV needs a header row with unique, non-empty column names.",
        ));
    }
    let mut file = empty_file(columns);
    for (index, record) in reader.records().enumerate() {
        if index >= MAX_ROWS {
            return Err(limits());
        }
        match record {
            Ok(record) => {
                let line = physical_line(record.position(), index + 2);
                let cells = record
                    .iter()
                    .map(|value| {
                        if value == "\\N" {
                            None
                        } else if value.starts_with("\\\\") {
                            Some(value[1..].to_owned())
                        } else {
                            Some(value.to_owned())
                        }
                    })
                    .collect();
                file.rows.push(InputRow { line, cells });
            }
            Err(error) => {
                let line = physical_line(error.position(), index + 2);
                file.push_issue(
                    line,
                    "Use UTF-8 and match the number of fields in the header.",
                );
            }
        }
    }
    Ok(file)
}

fn validate_csv_quotes(bytes: &[u8]) -> Result<(), AppError> {
    enum Field {
        Start,
        Plain,
        Quoted,
        Closed,
    }
    let mut state = Field::Start;
    let mut line = 1;
    let invalid = |line| {
        issue(
            "import_csv",
            &format!("Invalid CSV quote on file line {line}."),
        )
    };
    for &byte in bytes {
        state = match (&state, byte) {
            (Field::Start | Field::Closed, b'"') => Field::Quoted,
            (Field::Quoted, b'"') => Field::Closed,
            (Field::Quoted, _) => Field::Quoted,
            (_, b',' | b'\r' | b'\n') => Field::Start,
            (Field::Closed, _) | (Field::Plain, b'"') => return Err(invalid(line)),
            _ => Field::Plain,
        };
        if byte == b'\n' {
            line += 1;
        }
    }
    if matches!(state, Field::Quoted) {
        return Err(invalid(line));
    }
    Ok(())
}

struct JsonRow(Result<BTreeMap<String, Option<String>>, &'static str>);

impl<'de> Deserialize<'de> for JsonRow {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowVisitor;
        impl<'de> Visitor<'de> for RowVisitor {
            type Value = JsonRow;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object with scalar fields")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<JsonRow, M::Error> {
                let mut values = BTreeMap::new();
                let mut problem = None;
                while let Some((name, value)) = fields.next_entry::<String, Value>()? {
                    let text = match value {
                        Value::Null => None,
                        Value::String(value) => Some(value),
                        Value::Number(value) => Some(value.to_string()),
                        Value::Bool(value) => Some(value.to_string()),
                        _ => {
                            problem =
                                Some("JSON values must be strings, numbers, booleans or null.");
                            None
                        }
                    };
                    if values.insert(name, text).is_some() {
                        problem = Some("JSON field names must be unique within a row.");
                    }
                    if values.len() > MAX_COLUMNS {
                        return Err(M::Error::custom("too many JSON fields"));
                    }
                }
                Ok(JsonRow(problem.map_or(Ok(values), Err)))
            }
        }
        deserializer.deserialize_map(RowVisitor)
    }
}

fn parse_json(bytes: &[u8]) -> Result<ImportFile, AppError> {
    struct Rows(Vec<JsonRow>);
    impl<'de> Deserialize<'de> for Rows {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct RowsVisitor;
            impl<'de> Visitor<'de> for RowsVisitor {
                type Value = Rows;
                fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                    formatter.write_str("an array of up to 2,000 objects")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut entries: A) -> Result<Rows, A::Error> {
                    let mut rows = Vec::new();
                    while let Some(row) = entries.next_element()? {
                        if rows.len() == MAX_ROWS {
                            return Err(A::Error::custom("more than 2,000 JSON rows"));
                        }
                        rows.push(row);
                    }
                    Ok(Rows(rows))
                }
            }
            deserializer.deserialize_seq(RowsVisitor)
        }
    }
    let Rows(rows) = serde_json::from_slice(bytes).map_err(|error| {
        if error.to_string().contains("more than 2,000 JSON rows") {
            return limits();
        }
        issue(
            "import_json",
            &format!(
                "Expected a JSON array of flat objects. Check file line {}.",
                error.line()
            ),
        )
    })?;
    let columns = rows
        .iter()
        .filter_map(|row| row.0.as_ref().ok())
        .flat_map(|row| row.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if !columns.is_empty() && !valid_headers(&columns) {
        return Err(limits());
    }
    let mut file = empty_file(columns);
    for (index, row) in rows.into_iter().enumerate() {
        let line = index + 1;
        match row.0 {
            Ok(mut values) => {
                let cells = file
                    .columns
                    .iter()
                    .map(|name| values.remove(name).flatten())
                    .collect();
                file.rows.push(InputRow { line, cells });
            }
            Err(message) => file.push_issue(line, message),
        }
    }
    Ok(file)
}

#[derive(Deserialize)]
pub struct ImportMapping {
    pub source: String,
    pub target: String,
}

#[derive(Debug, Serialize)]
pub struct ImportReport {
    pub inserted: usize,
}

fn import_row(line: usize, error: AppError) -> AppError {
    issue(
        "import_row",
        &format!(
            "Input row {line}: {} The import was rolled back.",
            error.message
        ),
    )
}

fn uncertain() -> AppError {
    issue(
        "import_uncertain",
        "The database did not confirm whether it committed the import. Inspect the table before retrying.",
    )
}

pub async fn apply_import(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
    file: ImportFile,
    mappings: Vec<ImportMapping>,
) -> Result<ImportReport, AppError> {
    if profile.grid_read_only || (profile.engine == Engine::Sqlite && profile.sqlite_read_only) {
        return Err(issue(
            "import_read_only",
            "This connection is configured as read-only for data tools.",
        ));
    }
    if file.rows.is_empty()
        || !file.issues.is_empty()
        || mappings.is_empty()
        || mappings.len() > file.columns.len()
    {
        return Err(issue(
            "import_plan",
            "Resolve the file errors and map at least one column before importing.",
        ));
    }
    let relation = table(profile, credentials, object).await?;
    let mut used_targets = BTreeSet::new();
    let mut used_sources = BTreeSet::new();
    let mut positions = Vec::new();
    let mut columns = Vec::new();
    for mapping in &mappings {
        let source = file.columns.iter().position(|name| name == &mapping.source);
        let allowed = relation.columns.iter().any(|column| {
            column.name == mapping.target && importable(profile.engine, column.special.as_deref())
        });
        if !allowed
            || !used_targets.insert(&mapping.target)
            || !used_sources.insert(&mapping.source)
            || source.is_none()
        {
            return Err(issue(
                "import_mapping",
                "Map each source field to a different writable column on the selected table.",
            ));
        }
        positions.push(source.unwrap());
        columns.push(identifier(profile.engine, &mapping.target));
    }

    let destination = qualified(profile.engine, object);
    let statement = format!("INSERT INTO {destination} ({})", columns.join(", "));
    let inserted = file.rows.len();
    match profile.engine {
        Engine::Postgres => {
            let mut connection = connect_with_credentials(profile, credentials).await?;
            let tx = connection.client.transaction().await.map_err(table_error)?;
            tx.batch_execute(&format!(
                "SET LOCAL lock_timeout = '5s'; LOCK TABLE {destination} IN ROW EXCLUSIVE MODE"
            ))
            .await
            .map_err(table_error)?;
            let metadata = pg_table::metadata(&tx, profile, object).await?;
            if !matches!(metadata.kind.as_str(), "r" | "p") || !metadata.can_insert {
                return Err(issue(
                    "import_table",
                    "Import requires INSERT access on a regular or partitioned table.",
                ));
            }
            let bind = mappings.iter().enumerate().map(|(index, mapping)| {
                let column = metadata.column(&mapping.target)?;
                if !column.editable { return Err(issue("import_mapping", "This PostgreSQL column type or generated column is unavailable for import.")); }
                pg_table::parameter(index + 1, column)
            }).collect::<Result<Vec<_>, _>>()?;
            let prepared = tx
                .prepare(&format!("{statement} VALUES ({})", bind.join(", ")))
                .await
                .map_err(table_error)?;
            for row in file.rows {
                let values = positions
                    .iter()
                    .map(|&position| &row.cells[position] as &(dyn ToSql + Sync))
                    .collect::<Vec<_>>();
                check_inserted(
                    tx.execute(&prepared, &values)
                        .await
                        .map_err(|error| import_row(row.line, table_error(error)))?,
                    row.line,
                )?;
            }
            if let Err(error) = tx.commit().await {
                return Err(if commit_was_rejected(&error) {
                    table_error(error)
                } else {
                    uncertain()
                });
            }
        }
        Engine::Mysql => {
            let mut conn = mysql::connect_profile(profile, credentials.database).await?;
            conn.query_drop(
                "SET SESSION lock_wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5",
            )
            .await
            .map_err(|error| mysql::query_error(&error))?;
            conn.query_drop("SET SESSION sql_mode = CONCAT_WS(',', NULLIF(@@SESSION.sql_mode,''), 'STRICT_ALL_TABLES')").await.map_err(|error| mysql::query_error(&error))?;
            let mut tx = conn
                .start_transaction(TxOpts::default())
                .await
                .map_err(|error| mysql::query_error(&error))?;
            // Keep the table's metadata lock through the engine check and all inserts.
            tx.query_drop(format!("SELECT 1 FROM {destination} LIMIT 0"))
                .await
                .map_err(|error| mysql::query_error(&error))?;
            let engine: Option<String> = tx.exec_first("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND TABLE_TYPE='BASE TABLE'", (&profile.database, &object.name)).await.map_err(|error| mysql::query_error(&error))?;
            if !engine.is_some_and(|engine| engine.eq_ignore_ascii_case("InnoDB")) {
                return Err(issue(
                    "import_table",
                    "MySQL import requires a transactional InnoDB table.",
                ));
            }
            let prepared = tx
                .prep(format!(
                    "{statement} VALUES ({})",
                    vec!["?"; columns.len()].join(", ")
                ))
                .await
                .map_err(|error| mysql::query_error(&error))?;
            for row in file.rows {
                let values = positions
                    .iter()
                    .map(|&position| {
                        row.cells[position]
                            .as_ref()
                            .map_or(MysqlValue::NULL, |value| {
                                MysqlValue::Bytes(value.as_bytes().to_vec())
                            })
                    })
                    .collect();
                tx.exec_drop(&prepared, Params::Positional(values))
                    .await
                    .map_err(|error| import_row(row.line, mysql::query_error(&error)))?;
                check_inserted(tx.affected_rows(), row.line)?;
            }
            tx.commit().await.map_err(|_| uncertain())?;
        }
        Engine::Sqlite => {
            let profile = profile.clone();
            let name = object.name.clone();
            tokio::task::spawn_blocking(move || {
                let mut conn = sqlite::open_file(&profile, false)?;
                let tx = conn
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(sqlite::query_error)?;
                let table_type = tx
                    .query_row(
                        "SELECT type FROM pragma_table_list WHERE schema='main' AND name=?1",
                        [&name],
                        |row| row.get::<_, String>(0),
                    )
                    .map_err(sqlite::query_error)?;
                if table_type != "table" {
                    return Err(issue(
                        "import_table",
                        "SQLite import requires an ordinary table.",
                    ));
                }
                {
                    let mut prepared = tx
                        .prepare(&format!(
                            "{statement} VALUES ({})",
                            vec!["?"; columns.len()].join(", ")
                        ))
                        .map_err(sqlite::query_error)?;
                    for row in file.rows {
                        let values = rusqlite::params_from_iter(
                            positions.iter().map(|&position| &row.cells[position]),
                        );
                        let count = prepared
                            .execute(values)
                            .map_err(|error| import_row(row.line, sqlite::query_error(error)))?;
                        check_inserted(count as u64, row.line)?;
                    }
                }
                tx.commit().map_err(sqlite::query_error)
            })
            .await
            .map_err(|_| uncertain())??;
        }
    }
    Ok(ImportReport { inserted })
}

fn check_inserted(count: u64, line: usize) -> Result<(), AppError> {
    if count == 1 {
        return Ok(());
    }
    Err(import_row(
        line,
        issue(
            "import_count",
            "The database skipped this row or reported an unexpected number of inserted rows.",
        ),
    ))
}

pub fn importable(engine: Engine, special: Option<&str>) -> bool {
    match engine {
        Engine::Postgres => special.is_none_or(|value| value == "identity=d"),
        Engine::Mysql => special.is_none_or(|value| {
            !value.to_ascii_lowercase().contains("generated")
                || value.eq_ignore_ascii_case("DEFAULT_GENERATED")
        }),
        Engine::Sqlite => special.is_none(),
    }
}
