pub(crate) mod mysql;
pub(crate) mod plan;
pub(crate) mod sqlite;

use crate::{
    catalog::{ObjectKind, ObjectRef, quote_identifier},
    error::AppError,
    postgres::{
        self,
        connection::{ConnectCredentials, ConnectionTest},
        details::ObjectDetails,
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
    let names: Vec<_> = columns
        .iter()
        .map(|column| {
            let name = identifier(engine, &column.name);
            if column.input_type.is_none() {
                return name;
            }
            match engine {
                Engine::Mysql => format!("CAST({name} AS CHAR CHARACTER SET utf8mb4)"),
                Engine::Sqlite => format!(
                    "CASE WHEN typeof({name}) = 'real' THEN CAST({name} AS TEXT) ELSE {name} END"
                ),
                Engine::Postgres => name,
            }
        })
        .collect();
    let mut sql = format!("SELECT {} FROM {qualified}", names.join(", "));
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
                predicates.push(predicate);
                values.push(value.clone());
            }
            None => predicates.push(format!("{name} IS NULL")),
            _ => return Err(invalid()),
        }
    }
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

fn read_only_page(
    profile: &ConnectionProfile,
    request: &TableBrowseRequest,
    columns: Vec<Column>,
    primary_key: Vec<String>,
    foreign_keys: Vec<ForeignKeyShape>,
    mut rows: Vec<TableRow>,
) -> TablePage {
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
        next_cursor,
        editable: false,
        read_only_reason: Some(
            "Table data is read-only for this engine. Use a SQL console to modify data.",
        ),
        can_insert: false,
        can_update: false,
        can_delete: false,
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

fn hex_bytes(bytes: &[u8]) -> String {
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
