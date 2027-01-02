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
    #[cfg(any(feature = "desktop", test))]
    fn generated(columns: Vec<String>, rows: Vec<super::generate::GeneratedRow>) -> Self {
        Self {
            columns,
            rows: rows
                .into_iter()
                .enumerate()
                .map(|(index, row)| InputRow {
                    line: index + 1,
                    cells: row.0,
                })
                .collect(),
            issues: Vec::new(),
        }
    }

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
    apply_import_guarded(profile, credentials, object, file, mappings, None).await
}

pub(crate) async fn apply_import_guarded(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
    file: ImportFile,
    mappings: Vec<ImportMapping>,
    permit: Option<&crate::write_policy::WritePermit>,
) -> Result<ImportReport, AppError> {
    apply_import_transaction(profile, credentials, object, file, mappings, permit, None).await
}

#[cfg(any(feature = "desktop", test))]
pub(crate) async fn apply_generated_import(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    table: super::generate::GeneratedTable,
    permit: &crate::write_policy::WritePermit,
    identity: &crate::targets::TargetIdentity,
    masking: &crate::masking::MaskLease,
) -> Result<ImportReport, AppError> {
    if profile.environment == crate::profiles::Environment::Production {
        return Err(issue(
            "generator_production",
            "Generated rows can only be imported into a test database.",
        ));
    }
    let mappings = table
        .columns
        .iter()
        .map(|column| ImportMapping {
            source: column.clone(),
            target: column.clone(),
        })
        .collect();
    let file = ImportFile::generated(table.columns, table.rows);
    apply_import_transaction(
        profile,
        credentials,
        &table.object,
        file,
        mappings,
        Some(permit),
        Some((identity, masking)),
    )
    .await
}

fn verify_import_target(
    permit: &crate::write_policy::WritePermit,
    reviewed: Option<(&crate::targets::TargetIdentity, &crate::masking::MaskLease)>,
    live: &crate::targets::TargetIdentity,
) -> Result<(), AppError> {
    if reviewed.is_some_and(|(expected, _)| expected != live) {
        return Err(crate::write_policy::target_changed());
    }
    permit.verify_target(live)
}

fn check_import(
    permit: Option<&crate::write_policy::WritePermit>,
    masking: Option<&crate::masking::MaskLease>,
) -> Result<(), AppError> {
    if let Some(masking) = masking {
        masking.check()?;
    }
    if let Some(permit) = permit {
        permit.check()?;
    }
    Ok(())
}

async fn apply_import_transaction(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
    file: ImportFile,
    mappings: Vec<ImportMapping>,
    permit: Option<&crate::write_policy::WritePermit>,
    reviewed: Option<(&crate::targets::TargetIdentity, &crate::masking::MaskLease)>,
) -> Result<ImportReport, AppError> {
    let masking = reviewed.map(|(_, masking)| masking);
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
    let mut types = Vec::new();
    let mut columns = Vec::new();
    for mapping in &mappings {
        let source = file.columns.iter().position(|name| name == &mapping.source);
        let target = relation.columns.iter().find(|column| {
            column.name == mapping.target && importable(profile.engine, column.special.as_deref())
        });
        let (Some(target), Some(source)) = (target, source) else {
            return Err(invalid_mapping());
        };
        if !used_targets.insert(&mapping.target) || !used_sources.insert(&mapping.source) {
            return Err(invalid_mapping());
        }
        positions.push(source);
        types.push(target.data_type.clone());
        columns.push(identifier(profile.engine, &mapping.target));
    }

    let destination = qualified(profile.engine, object);
    let statement = format!("INSERT INTO {destination} ({})", columns.join(", "));
    let inserted = file.rows.len();
    match profile.engine {
        Engine::Postgres => {
            let mut connection = connect_with_credentials(profile, credentials).await?;
            if let Some(permit) = permit {
                verify_import_target(
                    permit,
                    reviewed,
                    &crate::targets::postgres(&connection.client, profile).await,
                )?;
            }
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
                if !column.editable && !matches!(column.type_oid, 700 | 701) { return Err(issue("import_mapping", "This PostgreSQL column type or generated column is unavailable for import.")); }
                pg_table::insert_parameter(index + 1, column)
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
                check_import(permit, masking)?;
                check_inserted(
                    tx.execute(&prepared, &values)
                        .await
                        .map_err(|error| import_row(row.line, table_error(error)))?,
                    row.line,
                )?;
            }
            check_import(permit, masking)?;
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
            if let Some(permit) = permit {
                verify_import_target(
                    permit,
                    reviewed,
                    &crate::targets::mysql(&mut conn, profile).await,
                )?;
            }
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
            if reviewed.is_some() && tx.exec_first::<u64, _, _>("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE BINARY TRIGGER_SCHEMA=BINARY ? AND BINARY EVENT_OBJECT_TABLE=BINARY ? AND EVENT_MANIPULATION='INSERT'", (&profile.database, &object.name)).await.map_err(|error| mysql::query_error(&error))?.is_some_and(|count| count != 0) {
                return Err(issue("generator_trigger", "The destination has triggers that can affect generated inserts."));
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
                    .zip(&types)
                    .map(
                        |(&position, data_type)| match row.cells[position].as_deref() {
                            None => Ok(MysqlValue::NULL),
                            Some(value) => encode(Engine::Mysql, data_type, value).map(|value| {
                                MysqlValue::Bytes(match value {
                                    Encoded::Text(text) => text.as_bytes().to_vec(),
                                    Encoded::Bytes(bytes) => bytes,
                                })
                            }),
                        },
                    )
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| import_row(row.line, error))?;
                check_import(permit, masking)?;
                tx.exec_drop(&prepared, Params::Positional(values))
                    .await
                    .map_err(|error| import_row(row.line, mysql::query_error(&error)))?;
                check_inserted(tx.affected_rows(), row.line)?;
            }
            check_import(permit, masking)?;
            tx.commit().await.map_err(|error| {
                if mysql::commit_was_rejected(&error) {
                    mysql::query_error(&error)
                } else {
                    uncertain()
                }
            })?;
        }
        Engine::Sqlite => {
            let profile = profile.clone();
            let name = object.name.clone();
            let permit = permit.cloned();
            let reviewed = reviewed.map(|(identity, masking)| (identity.clone(), masking.clone()));
            tokio::task::spawn_blocking(move || {
                let mut conn = sqlite::open_file(&profile, false)?;
                let reviewed = reviewed
                    .as_ref()
                    .map(|(identity, masking)| (identity, masking));
                if let Some(permit) = &permit {
                    verify_import_target(permit, reviewed, &crate::targets::sqlite(&profile))?;
                }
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
                        use rusqlite::types::Value;
                        let values =
                            positions
                                .iter()
                                .zip(&types)
                                .map(|(&position, data_type)| {
                                    match row.cells[position].as_deref() {
                                        None => Ok(Value::Null),
                                        Some(value) => encode(Engine::Sqlite, data_type, value)
                                            .map(|value| match value {
                                                Encoded::Text(text) => Value::Text(text.to_owned()),
                                                Encoded::Bytes(bytes) => Value::Blob(bytes),
                                            }),
                                    }
                                })
                                .collect::<Result<Vec<_>, _>>()
                                .map_err(|error| import_row(row.line, error))?;
                        check_import(permit.as_ref(), reviewed.map(|(_, masking)| masking))?;
                        let count = prepared
                            .execute(rusqlite::params_from_iter(values))
                            .map_err(|error| import_row(row.line, sqlite::query_error(error)))?;
                        check_inserted(count as u64, row.line)?;
                    }
                }
                check_import(permit.as_ref(), reviewed.map(|(_, masking)| masking))?;
                tx.commit().map_err(sqlite::query_error)
            })
            .await
            .map_err(|_| uncertain())??;
        }
    }
    Ok(ImportReport { inserted })
}

fn invalid_mapping() -> AppError {
    issue(
        "import_mapping",
        "Map each source field to a different writable column on the selected table.",
    )
}

#[derive(Debug, PartialEq)]
enum Encoded<'a> {
    Text(&'a str),
    Bytes(Vec<u8>),
}

fn encode<'a>(engine: Engine, data_type: &str, value: &'a str) -> Result<Encoded<'a>, AppError> {
    let kind = data_type.to_ascii_lowercase();
    let base = kind.split('(').next().unwrap_or_default();
    let (binary, boolean) = match engine {
        Engine::Mysql => (
            matches!(base, "binary" | "varbinary" | "bit") || base.ends_with("blob"),
            kind.starts_with("tinyint(1)"),
        ),
        Engine::Sqlite => (
            kind.is_empty() || kind.contains("blob"),
            kind.contains("bool") || kind.contains("int"),
        ),
        Engine::Postgres => (false, false),
    };
    // shortcut: SQLite BLOB-affinity columns interpret a 0x prefix as binary on import.
    if binary && let Some(hex) = value.strip_prefix("0x") {
        let invalid = || {
            issue(
                "import_value",
                "Expected an even number of hexadecimal digits after 0x.",
            )
        };
        if !hex.len().is_multiple_of(2) || !hex.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let bytes = hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).expect("ASCII"), 16))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| invalid())?;
        return Ok(Encoded::Bytes(bytes));
    }
    Ok(Encoded::Text(
        if boolean && value.eq_ignore_ascii_case("true") {
            "1"
        } else if boolean && value.eq_ignore_ascii_case("false") {
            "0"
        } else {
            value
        },
    ))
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
            let value = value.to_ascii_lowercase();
            !value.contains("virtual generated") && !value.contains("stored generated")
        }),
        Engine::Sqlite => special.is_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_follow_the_target_column_type() {
        use Engine::{Mysql, Sqlite};
        let encoded = |engine, kind, value| encode(engine, kind, value).unwrap();
        for (engine, kind) in [
            (Mysql, "varbinary(16)"),
            (Mysql, "longblob"),
            (Mysql, "bit(8)"),
            (Sqlite, "BLOB"),
            (Sqlite, ""),
        ] {
            assert_eq!(
                encoded(engine, kind, "0x6869"),
                Encoded::Bytes(b"hi".to_vec()),
                "{kind}"
            );
            assert_eq!(
                encoded(engine, kind, "0x"),
                Encoded::Bytes(vec![]),
                "{kind}"
            );
            assert_eq!(
                encoded(engine, kind, "plain"),
                Encoded::Text("plain"),
                "{kind}"
            );
            for value in ["0x123", "0xzz", "0x+1"] {
                assert_eq!(
                    encode(engine, kind, value).unwrap_err().code,
                    "import_value",
                    "{kind}"
                );
            }
        }
        assert_eq!(encoded(Mysql, "tinyint(1)", "true"), Encoded::Text("1"));
        assert_eq!(encoded(Sqlite, "BOOLEAN", "FALSE"), Encoded::Text("0"));
        assert_eq!(encoded(Sqlite, "INTEGER", "true"), Encoded::Text("1"));
        for (engine, kind) in [(Mysql, "varchar(80)"), (Sqlite, "TEXT")] {
            assert_eq!(encoded(engine, kind, "true"), Encoded::Text("true"));
            assert_eq!(encoded(engine, kind, "0x6869"), Encoded::Text("0x6869"));
        }
    }

    #[test]
    fn only_generated_mysql_columns_are_refused() {
        for extra in [
            "auto_increment",
            "DEFAULT_GENERATED",
            "DEFAULT_GENERATED on update CURRENT_TIMESTAMP",
            "on update CURRENT_TIMESTAMP",
        ] {
            assert!(importable(Engine::Mysql, Some(extra)), "{extra}");
        }
        for extra in [
            "VIRTUAL GENERATED · (`a` + 1)",
            "STORED GENERATED · (`a` + 1)",
        ] {
            assert!(!importable(Engine::Mysql, Some(extra)), "{extra}");
        }
    }
}
