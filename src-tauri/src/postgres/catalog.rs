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
        ObjectKind::Schema => ("SELECT c.relname::text, CASE WHEN c.relkind IN ('v','m') THEN 'view' ELSE 'table' END, NULL::text
            FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = $1 AND c.relkind IN ('r','p','f','v','m') ORDER BY 2, lower(c.relname), c.relname", &[&schema]),
        ObjectKind::Table | ObjectKind::View => ("SELECT a.attname::text, 'column'::text, pg_catalog.format_type(a.atttypid, a.atttypmod)
            FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = $1 AND c.relname = $2
            AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum", &[&schema, &parent.name]),
        ObjectKind::Column => return Ok(Vec::new()),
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
