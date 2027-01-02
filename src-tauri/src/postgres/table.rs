use crate::{
    catalog::{ObjectKind, ObjectRef, quote_identifier as ident},
    error::AppError,
    profiles::ConnectionProfile,
    schema_tools::ForeignKeyShape,
};
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tokio_postgres::{GenericClient, error::SqlState, types::ToSql};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableBrowseRequest {
    pub object: ObjectRef,
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub column_rules: Vec<crate::column_filters::ColumnRuleGroup>,
    pub sort: Vec<Sort>,
    pub cursor: Option<u32>,
    pub page_size: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Filter {
    pub column: String,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRef {
    pub object: ObjectRef,
    pub endpoint: TableEndpoint,
    pub oid: u32,
    pub primary_key: Vec<String>,
    pub columns: Vec<Column>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TableEndpoint {
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    host: String,
    port: u16,
    user: String,
    ssh: Option<SshEndpoint>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
struct SshEndpoint {
    host: String,
    port: u16,
    user: String,
}

impl From<&ConnectionProfile> for TableEndpoint {
    fn from(profile: &ConnectionProfile) -> Self {
        Self {
            path: profile.sqlite_path.clone(),
            host: profile.host.clone(),
            port: profile.port,
            user: profile.user.clone(),
            ssh: profile.ssh.as_ref().map(|ssh| SshEndpoint {
                host: ssh.host.clone(),
                port: ssh.port,
                user: ssh.user.clone(),
            }),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    pub data_type: String,
    pub type_oid: u32,
    pub input_type: Option<String>,
    pub nullable: bool,
    pub editable: bool,
    pub has_default: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowIdentity {
    pub original_pk: Vec<String>,
    pub row_version: String,
}

#[derive(Debug, Serialize)]
pub struct TableRow {
    pub cells: Vec<Option<String>>,
    /// Columns whose value is binary and shown as hex.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub binary: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub masked: Vec<u32>,
    pub identity: Option<RowIdentity>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePage {
    pub table: TableRef,
    pub foreign_keys: Vec<ForeignKeyShape>,
    pub rows: Vec<TableRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub masked_columns: Vec<u32>,
    #[serde(skip)]
    pub(crate) source_known: bool,
    pub next_cursor: Option<u32>,
    pub editable: bool,
    pub read_only_reason: Option<&'static str>,
    pub can_insert: bool,
    pub can_update: bool,
    pub can_delete: bool,
}

pub(crate) struct TableMetadata {
    pub table: TableRef,
    pub qualified: String,
    pub kind: String,
    pub can_insert: bool,
    pub can_update: bool,
    pub can_delete: bool,
    unvalidated_not_null: bool,
}

pub(crate) fn table_error(error: tokio_postgres::Error) -> AppError {
    if let Some(error) = error.as_db_error() {
        if *error.code() == SqlState::QUERY_CANCELED {
            return AppError::new(
                "query_timeout",
                "PostgreSQL stopped this request because it ran too long or was cancelled.",
                true,
            );
        }
        let mut problem = AppError::new("table_query", error.message(), false);
        problem.details = Some(error.code().code().to_owned());
        return problem;
    }
    AppError::new(
        "table_connection",
        "The PostgreSQL connection was interrupted.",
        true,
    )
}

pub(crate) fn qualified(
    profile: &ConnectionProfile,
    object: &ObjectRef,
) -> Result<String, AppError> {
    if let Some(schema) = &object.schema
        && !schema.is_empty()
        && !object.name.is_empty()
        && object.connection_id == profile.id
        && object.database == profile.database
        && matches!(object.kind, ObjectKind::Table | ObjectKind::View)
        && ![schema, &object.name]
            .iter()
            .any(|value| value.contains('\0') || value.len() > 512)
    {
        return Ok(format!("{}.{}", ident(schema), ident(&object.name)));
    }
    Err(AppError::new(
        "table_object",
        "Select a table or view in this database.",
        false,
    ))
}

pub(crate) async fn metadata(
    client: &impl GenericClient,
    profile: &ConnectionProfile,
    object: &ObjectRef,
) -> Result<TableMetadata, AppError> {
    let qualified = qualified(profile, object)?;
    let header = client.query_opt("SELECT c.oid, c.relkind::text, has_table_privilege(c.oid, 'INSERT'), has_table_privilege(c.oid, 'UPDATE'), has_table_privilege(c.oid, 'DELETE'), EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.conrelid = c.oid AND k.contype = 'n' AND NOT k.convalidated) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r','p','v','m','f')", &[&object.schema.as_deref().unwrap_or_default(), &object.name]).await.map_err(table_error)?
        .ok_or_else(|| AppError::new("table_object", "This relation was removed or renamed. Refresh the explorer.", true))?;
    let oid = header.get::<_, u32>(0);
    let kind = header.get::<_, String>(1);
    let column_rows = client.query("SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod), a.atttypid, a.attnotnull, a.attgenerated <> '' OR a.attidentity = 'a', a.atthasdef OR a.attidentity <> '', t.typname, tn.nspname FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_type t ON t.oid = a.atttypid JOIN pg_catalog.pg_namespace tn ON tn.oid = t.typnamespace WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum", &[&oid]).await.map_err(table_error)?;
    let columns = column_rows
        .into_iter()
        .map(|row| {
            let name = row.get::<_, String>(6);
            let namespace = row.get::<_, String>(7);
            let input_type = (namespace == "pg_catalog"
                && matches!(
                    name.as_str(),
                    "text"
                        | "varchar"
                        | "bpchar"
                        | "bool"
                        | "int2"
                        | "int4"
                        | "int8"
                        | "numeric"
                        | "date"
                        | "time"
                        | "timetz"
                        | "timestamp"
                        | "timestamptz"
                        | "uuid"
                        | "json"
                        | "jsonb"
                ))
            .then_some(name);
            Column {
                name: row.get(0),
                data_type: row.get(1),
                type_oid: row.get(2),
                nullable: !row.get::<_, bool>(3),
                editable: input_type.is_some() && !row.get::<_, bool>(4),
                has_default: row.get(5),
                input_type,
            }
        })
        .collect();
    let primary_key = client.query("SELECT a.attname FROM pg_catalog.pg_index i CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(attnum, position) JOIN pg_catalog.pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum WHERE i.indrelid = $1 AND i.indisprimary AND i.indisvalid AND k.position <= i.indnkeyatts ORDER BY k.position", &[&oid]).await.map_err(table_error)?.into_iter().map(|row| row.get(0)).collect();
    let mut canonical = object.clone();
    canonical.kind = if matches!(kind.as_str(), "v" | "m") {
        ObjectKind::View
    } else {
        ObjectKind::Table
    };
    canonical.data_type = None;
    canonical.relation = None;
    Ok(TableMetadata {
        table: TableRef {
            object: canonical,
            endpoint: profile.into(),
            oid,
            columns,
            primary_key,
        },
        qualified,
        kind,
        can_insert: header.get(2),
        can_update: header.get(3),
        can_delete: header.get(4),
        unvalidated_not_null: header.get(5),
    })
}

impl TableMetadata {
    pub(crate) fn typed_pk(&self) -> bool {
        matches!(self.kind.as_str(), "r" | "p")
            && !self.table.primary_key.is_empty()
            && self.table.primary_key.iter().all(|name| {
                self.column(name)
                    .is_ok_and(|column| column.input_type.is_some())
            })
    }

    pub(crate) fn source(&self) -> String {
        if self.kind == "r" {
            format!("ONLY {}", self.qualified)
        } else {
            self.qualified.clone()
        }
    }

    pub(crate) fn column(&self, name: &str) -> Result<&Column, AppError> {
        self.table
            .columns
            .iter()
            .find(|column| column.name == name)
            .ok_or_else(|| {
                AppError::new(
                    "table_column",
                    "This column does not belong to the table. Reload its data.",
                    false,
                )
            })
    }
}

pub(crate) fn parameter(position: usize, column: &Column) -> Result<String, AppError> {
    let data_type = column.input_type.as_deref().ok_or_else(|| {
        AppError::new(
            "table_type",
            "Actions on this column type are read-only.",
            false,
        )
    })?;
    Ok(format!(
        "${position}::pg_catalog.text::pg_catalog.{}",
        ident(data_type)
    ))
}

/// Inserts also accept the exact types that the grid does not edit.
pub(crate) fn insert_parameter(position: usize, column: &Column) -> Result<String, AppError> {
    let data_type = match column.type_oid {
        17 => "bytea",
        700 => "float4",
        701 => "float8",
        _ => return parameter(position, column),
    };
    Ok(format!(
        "${position}::pg_catalog.text::pg_catalog.{data_type}"
    ))
}

// `=`, `IS NULL` and a bare ASC/DESC can use a btree index; `IS NOT DISTINCT FROM` cannot.
fn filter_term(name: &str, parameter: Option<&str>) -> String {
    match parameter {
        Some(parameter) => format!("{name} = {parameter}"),
        None => format!("{name} IS NULL"),
    }
}

fn sort_term(expression: &str, descending: bool, nullable: bool) -> String {
    let direction = if descending { "DESC" } else { "ASC" };
    let nulls = if nullable { " NULLS LAST" } else { "" };
    format!("{expression} {direction}{nulls}")
}

pub(crate) async fn foreign_keys(
    client: &impl GenericClient,
    object: &ObjectRef,
    oid: u32,
) -> Result<Vec<ForeignKeyShape>, AppError> {
    let rows = client
        .query(
            r#"
        SELECT c.conname, n.nspname, t.relname,
               array_agg(src.attname::text ORDER BY k.pos),
               array_agg(dst.attname::text ORDER BY k.pos)
        FROM pg_catalog.pg_constraint c
        JOIN pg_catalog.pg_class t ON t.oid = c.confrelid
        JOIN pg_catalog.pg_namespace n ON n.oid = t.relnamespace
        CROSS JOIN LATERAL unnest(c.conkey, c.confkey) WITH ORDINALITY k(src, dst, pos)
        JOIN pg_catalog.pg_attribute src ON src.attrelid = c.conrelid AND src.attnum = k.src
        JOIN pg_catalog.pg_attribute dst ON dst.attrelid = c.confrelid AND dst.attnum = k.dst
        WHERE c.contype = 'f' AND c.conrelid = $1
          -- PostgreSQL adds one more key for each partition of the referenced table.
          AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint parent
                          WHERE parent.oid = c.conparentid AND parent.conrelid = c.conrelid)
        GROUP BY c.oid, c.conname, n.nspname, t.relname ORDER BY c.conname
    "#,
            &[&oid],
        )
        .await
        .map_err(table_error)?;
    Ok(rows
        .into_iter()
        .map(|row| ForeignKeyShape {
            name: row.get(0),
            target: ObjectRef {
                schema: Some(row.get(1)),
                name: row.get(2),
                ..object.clone()
            },
            columns: row.get(3),
            target_columns: row.get(4),
            rules: String::new(),
        })
        .collect())
}

pub async fn browse(
    client: &impl GenericClient,
    profile: &ConnectionProfile,
    request: &TableBrowseRequest,
) -> Result<TablePage, AppError> {
    if !(1..=200).contains(&request.page_size)
        || request.filters.len() > 16
        || request.sort.len() > 16
        || request.filters.iter().any(|filter| {
            filter
                .value
                .as_ref()
                .is_some_and(|value| value.len() > 65_536)
        })
    {
        return Err(AppError::new(
            "table_page",
            "Choose a page of up to 200 rows and up to 16 filters and sort columns.",
            false,
        ));
    }
    let meta = metadata(client, profile, &request.object).await?;
    let columns = &meta.table.columns;
    let has_identity = meta.typed_pk();
    let read_only_reason = if profile.grid_read_only {
        Some("Grid edits are disabled for this connection.")
    } else if !has_identity {
        Some("This relation has no supported primary key for editing.")
    } else if !(meta.can_insert || meta.can_update || meta.can_delete) {
        Some("PostgreSQL grants no write privileges on this table.")
    } else {
        None
    };
    let editable = read_only_reason.is_none();
    let mut fields: Vec<_> = columns
        .iter()
        .map(|column| format!("r.{}::pg_catalog.text", ident(&column.name)))
        .collect();
    if has_identity {
        fields.push("r.xmin::pg_catalog.text".to_owned());
    }
    if fields.is_empty() {
        fields.push("1".to_owned());
    }

    let mut predicates = Vec::new();
    let mut params: Vec<&(dyn ToSql + Sync)> = Vec::new();
    for filter in &request.filters {
        let column = meta.column(&filter.column)?;
        // Rendered for NULL too, so unsupported column types are still rejected.
        let typed = parameter(params.len() + 1, column)?;
        let typed = filter.value.as_ref().map(|_| {
            params.push(&filter.value);
            typed.as_str()
        });
        let field = format!("r.{}", ident(&column.name));
        if column.input_type.as_deref() == Some("json") {
            let typed = typed.map(|typed| format!("({typed})::pg_catalog.text"));
            predicates.push(filter_term(
                &format!("{field}::pg_catalog.text"),
                typed.as_deref(),
            ));
        } else {
            predicates.push(filter_term(&field, typed));
        }
    }
    let mut advanced_values = Vec::new();
    let parameter_offset = params.len();
    predicates.extend(crate::column_filters::predicates(
        crate::profiles::Engine::Postgres,
        columns,
        &request.column_rules,
        &mut |value| {
            advanced_values.push(value);
            format!("${}", parameter_offset + advanced_values.len())
        },
    )?);
    params.extend(
        advanced_values
            .iter()
            .map(|value| value as &(dyn ToSql + Sync)),
    );
    let mut visited = HashSet::new();
    let mut order = Vec::new();
    for sort in &request.sort {
        let column = meta.column(&sort.column)?;
        if visited.insert(column.name.as_str()) {
            let expression = if column
                .input_type
                .as_deref()
                .is_some_and(|kind| kind != "json")
            {
                format!("r.{}", ident(&column.name))
            } else {
                format!("r.{}::pg_catalog.text COLLATE \"C\"", ident(&column.name))
            };
            // Foreign tables and NOT VALID constraints (PostgreSQL 18) can hold NULL despite NOT NULL.
            // shortcut: nullable DESC keeps NULLS LAST, which a default index cannot serve, and a
            // foreign partition may still place unenforced NULLs first; revisit if either is reported.
            let nullable = column.nullable || meta.kind == "f" || meta.unvalidated_not_null;
            order.push(sort_term(&expression, sort.descending, nullable));
        }
    }
    for key in &meta.table.primary_key {
        if visited.insert(key) {
            order.push(format!("r.{}", ident(key)));
        }
    }
    if !has_identity {
        match meta.kind.as_str() {
            "r" | "p" | "m" => order.extend(["r.tableoid".into(), "r.ctid".into()]),
            _ => order.extend(
                fields
                    .iter()
                    .map(|field| format!("({field})::pg_catalog.text COLLATE \"C\"")),
            ),
        }
    }
    let mut sql = format!("SELECT {} FROM {} AS r", fields.join(", "), meta.source());
    if !predicates.is_empty() {
        sql.push_str(&format!(" WHERE {}", predicates.join(" AND ")));
    }
    if !order.is_empty() {
        sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
    }
    let start = request.cursor.unwrap_or_default();
    let limit = i64::from(request.page_size) + 1;
    let offset = i64::from(start);
    sql.push_str(&format!(
        " LIMIT ${} OFFSET ${}",
        params.len() + 1,
        params.len() + 2
    ));
    params.extend([&limit as &(dyn ToSql + Sync), &offset]);
    let raw = client
        .query_raw(sql.as_str(), params)
        .await
        .map_err(table_error)?;
    tokio::pin!(raw);
    let mut next_cursor = None;
    let key_indices: Vec<_> = meta
        .table
        .primary_key
        .iter()
        .filter_map(|key| columns.iter().position(|column| &column.name == key))
        .collect();
    let mut size = 0;
    let mut rows = Vec::new();
    while let Some(row) = raw.try_next().await.map_err(table_error)? {
        if rows.len() == request.page_size as usize {
            next_cursor = start.checked_add(request.page_size);
            break;
        }
        let cells: Vec<Option<String>> = (0..columns.len()).map(|index| row.get(index)).collect();
        size += cells.iter().flatten().map(String::len).sum::<usize>();
        if size > 32 * 1024 * 1024 {
            return Err(AppError::new(
                "table_page_size",
                "This page is larger than 32 MiB. Choose a smaller page size.",
                true,
            ));
        }
        let identity = editable.then(|| RowIdentity {
            original_pk: key_indices
                .iter()
                .map(|index| cells[*index].clone().unwrap_or_default())
                .collect(),
            row_version: row.get(columns.len()),
        });
        rows.push(TableRow {
            cells,
            binary: vec![],
            masked: vec![],
            identity,
        });
    }
    Ok(TablePage {
        foreign_keys: foreign_keys(client, &meta.table.object, meta.table.oid).await?,
        table: meta.table,
        rows,
        masked_columns: Vec::new(),
        source_known: matches!(meta.kind.as_str(), "r" | "p"),
        next_cursor,
        editable,
        read_only_reason,
        can_insert: editable && meta.can_insert,
        can_update: editable && meta.can_update,
        can_delete: editable && meta.can_delete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_and_sort_terms_stay_index_friendly() {
        assert_eq!(filter_term("r.\"id\"", Some("$1")), "r.\"id\" = $1");
        assert_eq!(filter_term("r.\"id\"", None), "r.\"id\" IS NULL");
        assert_eq!(sort_term("r.\"id\"", true, false), "r.\"id\" DESC");
        assert_eq!(
            sort_term("r.\"id\"", true, true),
            "r.\"id\" DESC NULLS LAST"
        );
    }
}
