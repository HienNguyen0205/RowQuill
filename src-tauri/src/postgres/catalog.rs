use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
};
use tokio_postgres::{Client, Row, types::ToSql};

fn metadata_error(error: tokio_postgres::Error) -> AppError {
    if error.code().is_some_and(|code| code.code() == "42501") {
        return AppError::new(
            "catalog_permission",
            "This account cannot inspect this object.",
            false,
        );
    }
    AppError::new(
        "catalog",
        "PostgreSQL could not load this part of the explorer.",
        true,
    )
}

pub async fn children(client: &Client, parent: &ObjectRef) -> Result<Vec<ObjectRef>, AppError> {
    let schema = parent.schema.as_deref().unwrap_or_default();
    if parent.kind != ObjectKind::Database {
        let allowed: bool = client.query_opt("SELECT pg_catalog.has_schema_privilege(oid, 'USAGE') FROM pg_catalog.pg_namespace WHERE nspname = $1", &[&schema])
            .await.map_err(metadata_error)?.is_some_and(|row| row.get(0));
        if !allowed {
            return Err(AppError::new(
                "catalog_permission",
                "This account does not have USAGE on this schema.",
                false,
            ));
        }
    }
    let (sql, parameters): (&str, &[&(dyn ToSql + Sync)]) = match parent.kind {
        ObjectKind::Database => ("SELECT nspname::text, 'schema'::text, NULL::text FROM pg_catalog.pg_namespace
            WHERE nspname <> 'information_schema' AND nspname !~ '^pg_' ORDER BY lower(nspname), nspname", &[]),
        ObjectKind::Schema => ("SELECT c.relname::text AS name, CASE WHEN c.relkind IN ('v','m') THEN 'view' WHEN c.relkind = 'S' THEN 'sequence' ELSE 'table' END AS kind, NULL::text AS detail
            FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = $1 AND c.relkind IN ('r','p','f','v','m','S')
            UNION ALL SELECT p.proname::text, 'function', pg_catalog.pg_get_function_identity_arguments(p.oid)
            FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = $1 AND p.prokind IN ('f','p')
            ORDER BY kind, name, detail", &[&schema]),
        ObjectKind::Table | ObjectKind::View => ("SELECT a.attname::text, 'column'::text, pg_catalog.format_type(a.atttypid, a.atttypmod)
            FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = $1 AND c.relname = $2
            AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum", &[&schema, &parent.name]),
        ObjectKind::Column | ObjectKind::Function | ObjectKind::Sequence => return Ok(Vec::new()),
    };
    let rows = client
        .query(sql, parameters)
        .await
        .map_err(metadata_error)?;
    Ok(rows
        .into_iter()
        .map(|row| make_object(parent, row))
        .collect())
}

fn make_object(parent: &ObjectRef, row: Row) -> ObjectRef {
    let kind = match row.get::<_, &str>(1) {
        "schema" => ObjectKind::Schema,
        "table" => ObjectKind::Table,
        "view" => ObjectKind::View,
        "sequence" => ObjectKind::Sequence,
        "function" => ObjectKind::Function,
        _ => ObjectKind::Column,
    };
    let name: String = row.get(0);
    let schema = if kind == ObjectKind::Schema {
        Some(name.clone())
    } else {
        parent.schema.clone()
    };
    ObjectRef {
        connection_id: parent.connection_id.clone(),
        database: parent.database.clone(),
        schema,
        kind,
        name,
        relation: (kind == ObjectKind::Column).then(|| parent.name.clone()),
        data_type: row.get(2),
    }
}

pub async fn relation_columns(
    client: &Client,
    schema: Option<&str>,
    name: &str,
) -> Result<Option<crate::sql_assist::RelationColumns>, AppError> {
    let rows = client.query("SELECT n.nspname, a.attname FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid WHERE c.relname = $2 AND (n.nspname = $1 OR ($1 IS NULL AND pg_catalog.pg_table_is_visible(c.oid))) AND a.attnum > 0 AND NOT a.attisdropped AND c.relkind IN ('r','p','f','v','m') AND pg_catalog.has_schema_privilege(n.oid, 'USAGE') AND pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT, INSERT, UPDATE, REFERENCES') ORDER BY a.attnum LIMIT 1600", &[&schema, &name]).await.map_err(metadata_error)?;
    Ok(rows
        .first()
        .map(|first| crate::sql_assist::RelationColumns {
            schema: first.get(0),
            name: name.into(),
            columns: rows.iter().map(|row| row.get(1)).collect(),
        }))
}
