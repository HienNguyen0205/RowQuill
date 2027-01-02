pub(crate) mod mysql;
mod mysql_edits;
pub(crate) mod plan;
pub(crate) mod sqlite;
mod sqlite_edits;

use crate::{
    catalog::{ObjectKind, ObjectRef, quote_identifier},
    error::AppError,
    postgres::{
        self,
        connection::{ConnectCredentials, ConnectionTest},
        details::ObjectDetails,
        edits::{self, EditBatch, EditOperation, EditReport, EditStatus},
        table::{Column, TableBrowseRequest, TablePage, TableRef, TableRow},
    },
    profiles::{ConnectionProfile, Engine},
    schema_tools::ForeignKeyShape,
};
use std::fmt::Write;

pub fn unsupported() -> AppError {
    AppError::new(
        "engine_feature",
        "This command is unavailable for the selected database engine.",
        false,
    )
}

pub fn identifier(engine: Engine, value: &str) -> String {
    match engine {
        Engine::Mysql => format!("`{}`", value.replace('`', "``")),
        Engine::Postgres | Engine::Sqlite => quote_identifier(value),
    }
}

pub async fn test(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<ConnectionTest, AppError> {
    profile.validate()?;
    match profile.engine {
        Engine::Postgres => postgres::connection::test_with_credentials(profile, credentials).await,
        Engine::Mysql => mysql::test(profile, credentials.database).await,
        Engine::Sqlite => sqlite::test(profile).await,
    }
}

#[cfg(any(feature = "desktop", test))]
pub(crate) async fn identify(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<crate::targets::TargetIdentity, AppError> {
    Ok(match profile.engine {
        Engine::Postgres => {
            let connection =
                postgres::connection::connect_with_credentials(profile, credentials).await?;
            crate::targets::postgres(&connection.client, profile).await
        }
        Engine::Mysql => {
            let mut connection = mysql::connect_profile(profile, credentials.database).await?;
            crate::targets::mysql(&mut connection, profile).await
        }
        Engine::Sqlite => {
            let before = crate::targets::sqlite(profile);
            let after = sqlite::read(profile, {
                let profile = profile.clone();
                move |_| Ok(crate::targets::sqlite(&profile))
            })
            .await?;
            if before != after {
                return Err(crate::write_policy::target_changed());
            }
            after
        }
    })
}

pub(crate) async fn children(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    parent: &ObjectRef,
) -> Result<Vec<ObjectRef>, AppError> {
    match profile.engine {
        Engine::Postgres => {
            postgres::connection::read(profile, credentials, 8, async |client| {
                postgres::catalog::children(client, parent).await
            })
            .await
        }
        Engine::Mysql => mysql::children(profile, credentials.database, parent).await,
        Engine::Sqlite => sqlite::children(profile, parent).await,
    }
}

pub async fn browse(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    request: &TableBrowseRequest,
) -> Result<TablePage, AppError> {
    browse_page(profile, credentials, request, false).await
}

pub async fn browse_page(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    request: &TableBrowseRequest,
    reference: bool,
) -> Result<TablePage, AppError> {
    match profile.engine {
        Engine::Postgres => {
            postgres::connection::read(profile, credentials, 15, async |client| {
                postgres::table::browse(client, profile, request).await
            })
            .await
        }
        Engine::Mysql => mysql::browse(profile, credentials.database, request, reference).await,
        Engine::Sqlite => sqlite::browse(profile, request, reference).await,
    }
}

pub async fn apply_edits(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    batch: &EditBatch,
) -> Result<EditReport, AppError> {
    apply_edits_guarded(profile, credentials, batch, None).await
}

pub(crate) async fn apply_edits_guarded(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    batch: &EditBatch,
    permit: Option<&crate::write_policy::WritePermit>,
) -> Result<EditReport, AppError> {
    if let Some(report) = edits::check_batch(profile, batch) {
        return Ok(report);
    }
    match profile.engine {
        Engine::Postgres => {
            let mut connection =
                postgres::connection::connect_with_credentials(profile, credentials).await?;
            if let Some(permit) = permit {
                permit
                    .verify_target(&crate::targets::postgres(&connection.client, profile).await)?;
            }
            Ok(edits::apply_guarded(&mut connection.client, profile, batch, permit).await)
        }
        Engine::Mysql => mysql_edits::apply(profile, credentials.database, batch, permit).await,
        Engine::Sqlite => sqlite_edits::apply(profile, batch, permit.cloned()).await,
    }
}

pub async fn details(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
) -> Result<ObjectDetails, AppError> {
    match profile.engine {
        Engine::Postgres => {
            postgres::connection::read(profile, credentials, 8, async |client| {
                postgres::details::details(client, profile, object).await
            })
            .await
        }
        Engine::Mysql => mysql::details(profile, credentials.database, object).await,
        Engine::Sqlite => sqlite::details(profile, object).await,
    }
}

pub(crate) fn unavailable() -> AppError {
    AppError::new(
        "catalog_object",
        "The object is no longer available. Refresh the database explorer.",
        true,
    )
}

fn child(
    parent: &ObjectRef,
    name: String,
    kind: ObjectKind,
    data_type: Option<String>,
) -> ObjectRef {
    let schema = if kind == ObjectKind::Schema {
        Some(name.clone())
    } else {
        parent.schema.clone()
    };
    let relation = (kind == ObjectKind::Column).then(|| parent.name.clone());
    ObjectRef {
        connection_id: parent.connection_id.clone(),
        database: parent.database.clone(),
        schema,
        kind,
        name,
        relation,
        data_type,
    }
}

fn qualified(
    profile: &ConnectionProfile,
    object: &ObjectRef,
    schema: &str,
) -> Result<String, AppError> {
    if object.connection_id != profile.id
        || object.database != profile.database
        || object.schema.as_deref() != Some(schema)
        || object.name.is_empty()
        || object.name.contains('\0')
        || !matches!(object.kind, ObjectKind::Table | ObjectKind::View)
    {
        return Err(unavailable());
    }
    Ok(format!(
        "{}.{}",
        identifier(profile.engine, schema),
        identifier(profile.engine, &object.name)
    ))
}

pub(crate) fn projection(engine: Engine, columns: &[Column]) -> String {
    columns
        .iter()
        .map(|column| {
            let name = identifier(engine, &column.name);
            if engine == Engine::Mysql && column.input_type.is_some() {
                format!("CAST({name} AS CHAR CHARACTER SET utf8mb4)")
            } else {
                name
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// shortcut: the hash is only compared inside one app run, store a stable hash if identities ever outlive it
pub(crate) fn row_version<B: AsRef<[u8]>>(values: impl IntoIterator<Item = (u8, B)>) -> String {
    use std::hash::{DefaultHasher, Hasher};
    let mut hash = DefaultHasher::new();
    for (kind, bytes) in values {
        let bytes = bytes.as_ref();
        hash.write_u8(kind);
        hash.write_usize(bytes.len());
        hash.write(bytes);
    }
    hash.finish().to_string()
}

/// How to compare a bare column with `value` without losing a row that shows exactly this value.
///
/// A whole number is written out: MySQL reads a parameter inside CAST(? AS UNSIGNED) as signed.
fn index_operand<'a>(engine: Engine, data_type: &str, value: &'a str) -> Option<&'a str> {
    let data_type = data_type.to_ascii_lowercase();
    let signed = value.parse::<i64>().is_ok_and(|n| n.to_string() == value);
    let unsigned = value.parse::<u64>().is_ok_and(|n| n.to_string() == value);
    match engine {
        Engine::Mysql => match data_type.split(['(', ' ']).next()? {
            // ZEROFILL shows digits that the number does not have.
            _ if data_type.contains("zerofill") => None,
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => {
                if data_type.contains("unsigned") {
                    unsigned.then_some(value)
                } else {
                    signed.then_some(value)
                }
            }
            // shortcut: other text still reads every row, because MySQL reports an error for a character that
            // the column's character set lacks; read that character set if such filters are slow.
            "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => {
                value.is_ascii().then_some("?")
            }
            _ => None,
        },
        // The same order as SQLite's own affinity rules.
        Engine::Sqlite if data_type.contains("int") => signed.then_some(value),
        Engine::Sqlite => ["char", "clob", "text"]
            .iter()
            .any(|kind| data_type.contains(kind))
            .then_some("?"),
        Engine::Postgres => None,
    }
}

fn page_query(
    engine: Engine,
    request: &TableBrowseRequest,
    qualified: &str,
    columns: &[Column],
    primary_key: &[String],
    row_id: Option<&str>,
    reference: bool,
) -> Result<(String, Vec<String>), AppError> {
    let invalid = || {
        AppError::new(
            "table_page",
            "Choose available columns and a page of up to 200 rows.",
            false,
        )
    };
    if !(1..=200).contains(&request.page_size)
        || request.filters.len() > 16
        || request.sort.len() > 16
    {
        return Err(invalid());
    }
    let mut names = projection(engine, columns);
    if let Some(id) = row_id {
        write!(names, ", {}", identifier(engine, id)).unwrap();
    }
    let mut sql = format!("SELECT {names} FROM {qualified}");
    let mut predicates = Vec::new();
    let mut values = Vec::new();
    for filter in &request.filters {
        let column = columns
            .iter()
            .find(|column| {
                column.input_type.is_some()
                    && (column.name == filter.column
                        || (engine == Engine::Sqlite
                            && column.name.eq_ignore_ascii_case(&filter.column)))
            })
            .ok_or_else(invalid)?;
        let name = identifier(engine, &column.name);
        match &filter.value {
            Some(value) if value.len() <= 65_536 => {
                // Use the parent column's collation and affinity for references. MySQL
                // can round a BIGINT compared to a string, so keep its exact rendering.
                let predicate = match engine {
                    Engine::Sqlite if reference => format!("{name} = ?"),
                    Engine::Mysql
                        if reference
                            && (column.data_type.starts_with("char(")
                                || column.data_type.starts_with("varchar(")) =>
                    {
                        format!("{name} = ?")
                    }
                    Engine::Mysql => format!(
                        "CAST(CAST({name} AS CHAR CHARACTER SET utf8mb4) AS BINARY) = CAST(? AS BINARY)"
                    ),
                    _ => format!("CAST({name} AS TEXT) COLLATE BINARY = ?"),
                };
                // The expression above reads every row. Let an index narrow the rows down first.
                if !predicate.starts_with(&name)
                    && (engine != Engine::Sqlite || request.object.kind != ObjectKind::View)
                    && let Some(operand) = index_operand(engine, &column.data_type, value)
                {
                    predicates.push(format!("{name} = {operand}"));
                    if operand == "?" {
                        values.push(value.clone());
                    }
                }
                predicates.push(predicate);
                values.push(value.clone());
            }
            None => predicates.push(format!("{name} IS NULL")),
            _ => return Err(invalid()),
        }
    }
    predicates.extend(crate::column_filters::predicates(
        engine,
        columns,
        &request.column_rules,
        &mut |value| {
            values.push(value.to_owned());
            "?".into()
        },
    )?);
    if !predicates.is_empty() {
        write!(sql, " WHERE {}", predicates.join(" AND ")).unwrap();
    }
    let mut order = Vec::new();
    for sort in &request.sort {
        if !columns.iter().any(|column| column.name == sort.column) {
            return Err(invalid());
        }
        order.push(format!(
            "{} {}",
            identifier(engine, &sort.column),
            if sort.descending { "DESC" } else { "ASC" }
        ));
    }
    for key in primary_key
        .iter()
        .filter(|key| !request.sort.iter().any(|sort| &sort.column == *key))
    {
        order.push(identifier(engine, key));
    }
    if let Some(row_id) = row_id {
        order.push(identifier(engine, row_id));
    } else if primary_key.is_empty() {
        // Nothing identifies a row, so compare all of it byte for byte: a collation can tie distinct values.
        // shortcut: the MySQL manual lets a sort stop at max_sort_length (default 1,024) bytes. 8.4 compared
        // these binary keys in full; if rows that differ later move between pages, raise it for the session.
        // shortcut: every page sorts the whole relation, even when the user sorts by an indexed column, so
        // millions of rows may reach the read time limit; add keyset paging or similar if they do.
        order.extend(columns.iter().map(|column| {
            let name = identifier(engine, &column.name);
            match engine {
                Engine::Mysql if column.input_type.is_some() => {
                    format!("CAST(CAST({name} AS CHAR CHARACTER SET utf8mb4) AS BINARY)")
                }
                Engine::Sqlite => format!("{name} COLLATE BINARY"),
                _ => name,
            }
        }));
    }
    write!(
        sql,
        " ORDER BY {} LIMIT {} OFFSET {}",
        order.join(", "),
        request.page_size + 1,
        request.cursor.unwrap_or_default()
    )
    .unwrap();
    Ok((sql, values))
}

pub(crate) struct Access {
    source_known: bool,
    pub reason: Option<&'static str>,
    pub insert: bool,
    pub update: bool,
    pub delete: bool,
}

fn write_sql<'a>(
    engine: Engine,
    table: &str,
    columns: &[Column],
    operation: &'a EditOperation,
    condition: &str,
) -> Result<(String, Vec<Option<&'a str>>), AppError> {
    let values = match operation {
        EditOperation::Insert { values } => values,
        EditOperation::Update { values, .. } if !values.is_empty() => values,
        EditOperation::Update { .. } => return Err(edits::read_only()),
        EditOperation::Delete { .. } => {
            return Ok((format!("DELETE FROM {table} WHERE {condition}"), vec![]));
        }
    };
    let mut names = Vec::new();
    let mut params = Vec::new();
    for (name, value) in values {
        let column = columns
            .iter()
            .find(|c| &c.name == name)
            .ok_or_else(edits::read_only)?;
        let value = value.as_deref();
        edits::check_value(column, value)?;
        if engine == Engine::Sqlite {
            sqlite_edits::check_number(column, value)?;
        }
        names.push(identifier(engine, name));
        params.push(value);
    }
    // Prevent schema-level ON CONFLICT REPLACE from deleting a row outside the reviewed batch.
    let policy = if engine == Engine::Sqlite {
        " OR ABORT"
    } else {
        ""
    };
    let sql = if matches!(operation, EditOperation::Update { .. }) {
        let fields = names.join(" = ?, ");
        format!("UPDATE{policy} {table} SET {fields} = ? WHERE {condition}")
    } else if names.is_empty() && engine == Engine::Sqlite {
        format!("INSERT OR ABORT INTO {table} DEFAULT VALUES")
    } else {
        let markers = vec!["?"; names.len()].join(", ");
        format!(
            "INSERT{policy} INTO {table} ({}) VALUES ({markers})",
            names.join(", ")
        )
    };
    Ok((sql, params))
}

fn commit_report(confirmed: bool) -> EditReport {
    EditReport {
        status: if confirmed {
            EditStatus::Committed
        } else {
            EditStatus::Unknown
        },
        operation_index: None,
        error: (!confirmed).then(|| {
            AppError::new(
                "commit_unknown",
                "The database did not confirm the commit. Verify the data before retrying.",
                false,
            )
        }),
    }
}

fn table_page(
    profile: &ConnectionProfile,
    request: &TableBrowseRequest,
    columns: Vec<Column>,
    primary_key: Vec<String>,
    foreign_keys: Vec<ForeignKeyShape>,
    mut rows: Vec<TableRow>,
    access: Access,
) -> TablePage {
    let read_only_reason = if profile.grid_read_only {
        Some("Grid edits are disabled for this connection.")
    } else {
        access.reason
    };
    let editable = read_only_reason.is_none();
    let next_cursor = (rows.len() > request.page_size as usize)
        .then(|| {
            request
                .cursor
                .unwrap_or_default()
                .checked_add(request.page_size)
        })
        .flatten();
    rows.truncate(request.page_size as usize);
    TablePage {
        foreign_keys,
        table: TableRef {
            object: request.object.clone(),
            endpoint: profile.into(),
            oid: 0,
            primary_key,
            columns,
        },
        rows,
        masked_columns: Vec::new(),
        source_known: access.source_known,
        next_cursor,
        editable,
        read_only_reason,
        can_insert: editable && access.insert,
        can_update: editable && access.update,
        can_delete: editable && access.delete,
    }
}

fn charge_page(bytes: &mut usize, row: &TableRow) -> Result<(), AppError> {
    const LIMIT: usize = 8 * 1024 * 1024;
    *bytes =
        bytes.saturating_add(serde_json::to_vec(row).map_or(LIMIT, |encoded| encoded.len() + 1));
    if *bytes > LIMIT {
        return Err(AppError::new(
            "table_page_size",
            "This table page is too large. Select fewer rows or columns in a SQL console.",
            false,
        ));
    }
    Ok(())
}

pub(crate) fn hex_bytes(bytes: &[u8]) -> String {
    const PREVIEW: usize = 64 * 1024;
    let mut output = String::with_capacity(bytes.len().min(PREVIEW) * 2 + 2);
    output.push_str("0x");
    for byte in bytes.iter().take(PREVIEW) {
        write!(output, "{byte:02x}").unwrap();
    }
    if bytes.len() > PREVIEW {
        write!(output, "… ({} bytes)", bytes.len()).unwrap();
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::postgres::table::Sort;

    fn column(name: &str) -> Column {
        Column {
            name: name.into(),
            data_type: "text".into(),
            type_oid: 0,
            input_type: Some("text".into()),
            nullable: true,
            editable: false,
            has_default: false,
        }
    }

    fn order_by(engine: Engine, primary_key: &[&str], row_id: Option<&str>) -> String {
        let columns = ["grp", "note"].map(column);
        let request = TableBrowseRequest {
            object: ObjectRef {
                connection_id: "c".into(),
                database: "d".into(),
                schema: Some("main".into()),
                kind: ObjectKind::Table,
                name: "t".into(),
                relation: None,
                data_type: None,
            },
            cursor: None,
            page_size: 10,
            column_rules: vec![],
            filters: Vec::new(),
            sort: vec![Sort {
                column: "grp".into(),
                descending: false,
            }],
        };
        let keys: Vec<String> = primary_key.iter().map(|key| key.to_string()).collect();
        let (sql, _) = page_query(engine, &request, "t", &columns, &keys, row_id, false).unwrap();
        let start = sql.find("ORDER BY").unwrap();
        sql[start..sql.find(" LIMIT").unwrap()].into()
    }

    #[test]
    fn row_id_is_used_only_where_it_reaches_the_row() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE plain (a); CREATE TABLE one (RowId); CREATE TABLE all3 (rowid, _rowid_, OID);
             CREATE TABLE bare (a PRIMARY KEY) WITHOUT ROWID; CREATE VIEW seen AS SELECT a FROM plain;",
        )
        .unwrap();
        for (table, names, expected) in [
            ("plain", &["a"][..], Some("rowid")),
            ("PLAIN", &["a"], Some("rowid")),
            ("one", &["RowId"], Some("_rowid_")),
            ("all3", &["rowid", "_rowid_", "OID"], None),
            ("bare", &["a"], None),
            ("seen", &["a"], None),
        ] {
            let columns: Vec<_> = names.iter().map(|name| column(name)).collect();
            assert_eq!(
                sqlite::row_id(&conn, table, &columns).unwrap(),
                expected,
                "{table}"
            );
        }
    }

    fn filtered(
        engine: Engine,
        kind: ObjectKind,
        column: &Column,
        value: &str,
    ) -> (String, Vec<String>) {
        let request = TableBrowseRequest {
            object: ObjectRef {
                connection_id: "c".into(),
                database: "d".into(),
                schema: Some("main".into()),
                kind,
                name: "t".into(),
                relation: None,
                data_type: None,
            },
            cursor: None,
            page_size: 10,
            column_rules: vec![],
            filters: vec![crate::postgres::table::Filter {
                column: column.name.clone(),
                value: Some(value.into()),
            }],
            sort: Vec::new(),
        };
        let columns = std::slice::from_ref(column);
        page_query(engine, &request, "t", columns, &[], Some("rowid"), false).unwrap()
    }

    #[test]
    fn sqlite_filters_use_an_index_and_still_match_exactly() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (n INTEGER, name VARCHAR(9) COLLATE NOCASE, amount REAL, any);
             CREATE INDEX by_n ON t(n); CREATE INDEX by_name ON t(name);
             INSERT INTO t VALUES (42, 'Ab', 1.5, 42), (7, 'aB', 2, '42'), (7, '042', 3, 'x');",
        )
        .unwrap();
        let typed = |name: &str, data_type: &str| Column {
            data_type: data_type.into(),
            ..column(name)
        };
        let run = |column: &Column, value: &str, kind| {
            let (sql, values) = filtered(Engine::Sqlite, kind, column, value);
            let values = rusqlite::params_from_iter(values);
            let plan: String = conn
                .query_row(
                    &format!("EXPLAIN QUERY PLAN {sql}"),
                    values.clone(),
                    |row| row.get(3),
                )
                .unwrap();
            let mut statement = conn.prepare(&sql).unwrap();
            let rows = statement.query_map(values, |_| Ok(())).unwrap().count();
            (rows, plan.starts_with("SEARCH"))
        };
        let (n, name) = (typed("n", "INTEGER"), typed("name", "VARCHAR(9)"));
        for (column, value, expected) in [
            (&n, "42", (1, true)),
            (&n, "7", (2, true)),
            // Only the exact text of a value matches, as the grid shows it.
            (&n, "042", (0, false)),
            (&n, "42.0", (0, false)),
            (&name, "Ab", (1, true)),
            (&name, "ab", (0, true)),
            (&typed("amount", "REAL"), "1.5", (1, false)),
            // Without a declared type, the number 42 and the text '42' both show as 42.
            (&typed("any", ""), "42", (2, false)),
        ] {
            assert_eq!(
                run(column, value, ObjectKind::Table),
                expected,
                "{} = {value}",
                column.name
            );
        }
        // A column of a view can mix types, so its declared type says nothing certain.
        assert_eq!(run(&n, "42", ObjectKind::View), (1, false));
    }

    #[test]
    fn mysql_filters_compare_the_bare_column_only_when_that_is_exact() {
        for (data_type, value, bare) in [
            ("bigint", "-5", true),
            ("bigint", "9223372036854775808", false),
            ("bigint unsigned", "18446744073709551615", true),
            ("int", "042", false),
            ("int", "4 2", false),
            ("int(5) unsigned zerofill", "42", false),
            ("varchar(20)", "Ab", true),
            // A character outside the column's character set is an error, not a mismatch.
            ("varchar(20)", "é", false),
            ("decimal(10,2)", "1.50", false),
            ("datetime", "2026-01-01 00:00:00", false),
        ] {
            let column = Column {
                data_type: data_type.into(),
                ..column("v")
            };
            let (sql, values) = filtered(Engine::Mysql, ObjectKind::Table, &column, value);
            assert_eq!(
                sql.contains("WHERE `v` = "),
                bare,
                "{data_type} {value}: {sql}"
            );
            assert_eq!(values.len(), sql.matches('?').count());
        }
    }

    #[test]
    fn page_order_is_deterministic() {
        use Engine::{Mysql, Sqlite};
        assert_eq!(
            order_by(Sqlite, &[], Some("rowid")),
            r#"ORDER BY "grp" ASC, "rowid""#
        );
        assert_eq!(
            order_by(Sqlite, &["note"], Some("rowid")),
            r#"ORDER BY "grp" ASC, "note", "rowid""#
        );
        assert_eq!(
            order_by(Sqlite, &[], None),
            r#"ORDER BY "grp" ASC, "grp" COLLATE BINARY, "note" COLLATE BINARY"#
        );
        assert_eq!(
            order_by(Mysql, &[], None),
            "ORDER BY `grp` ASC, CAST(CAST(`grp` AS CHAR CHARACTER SET utf8mb4) AS BINARY), CAST(CAST(`note` AS CHAR CHARACTER SET utf8mb4) AS BINARY)"
        );
        assert_eq!(
            order_by(Mysql, &["note"], None),
            "ORDER BY `grp` ASC, `note`"
        );
    }
}
