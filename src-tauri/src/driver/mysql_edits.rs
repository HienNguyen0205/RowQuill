use super::{
    commit_report, identifier,
    mysql::{self, CancelRead, commit_was_rejected, query_error},
    projection, qualified, write_sql,
};
use crate::{
    error::AppError,
    postgres::{
        edits::{EditBatch, EditOperation, EditReport, conflict, read_only},
        table::Column,
    },
    profiles::{ConnectionProfile, Engine},
};
use mysql_async::{Conn, Params, Row, Value, prelude::Queryable};
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

pub(super) async fn apply(
    profile: &ConnectionProfile,
    password: Option<&str>,
    batch: &EditBatch,
    permit: Option<&crate::write_policy::WritePermit>,
) -> Result<EditReport, AppError> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut index = None;
    let mut committing = false;
    let run = async {
        let mut conn = mysql::connect_profile(profile, password).await?;
        let mut guard = CancelRead::new(&conn);
        if let Some(permit) = permit {
            permit.verify_target(&crate::targets::mysql(&mut conn, profile).await)?;
        }
        let result = run_batch(&mut conn, profile, batch, &mut index, permit)
            .await
            .and_then(|()| permit.map_or(Ok(()), crate::write_policy::WritePermit::check));
        if let Err(error) = result {
            let _ = conn.query_drop("ROLLBACK").await;
            guard.disarm();
            return Err(error);
        }
        committing = true;
        let committed = conn.query_drop("COMMIT").await;
        guard.disarm();
        match committed {
            Err(error) if commit_was_rejected(&error) => Err(query_error(&error)),
            result => Ok(commit_report(result.is_ok())),
        }
    };
    Ok(match timeout_at(deadline, run).await {
        Ok(Ok(report)) => report,
        Ok(Err(error)) => EditReport::failed(index, error),
        Err(_) if committing => commit_report(false),
        Err(_) => EditReport::failed(
            index,
            AppError::new(
                "edit_timeout",
                "The grid changes exceeded the time limit.",
                true,
            ),
        ),
    })
}

async fn run_batch(
    conn: &mut Conn,
    profile: &ConnectionProfile,
    batch: &EditBatch,
    index: &mut Option<usize>,
    permit: Option<&crate::write_policy::WritePermit>,
) -> Result<(), AppError> {
    let target = &batch.table;
    let table = qualified(profile, &target.object, &profile.database)?;
    conn.query_drop("SET SESSION lock_wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5, SESSION max_execution_time = 15000,
        SESSION sql_mode = CONCAT_WS(',', NULLIF(@@SESSION.sql_mode,''), 'STRICT_ALL_TABLES')")
        .await.map_err(|e|query_error(&e))?;
    conn.query_drop("START TRANSACTION")
        .await
        .map_err(|e| query_error(&e))?;
    // Acquire the metadata lock before validating the schema and hold it until commit.
    conn.query_drop(format!("SELECT 1 FROM {table} LIMIT 0"))
        .await
        .map_err(|e| match &e {
            mysql_async::Error::Server(s) if s.code == 1146 => conflict(),
            _ => query_error(&e),
        })?;
    let (columns, keys, access) = mysql::columns(conn, &target.object).await?;
    if columns != target.columns || keys != target.primary_key {
        return Err(conflict());
    }
    if access.reason.is_some() {
        return Err(read_only());
    }
    let key_columns: Vec<_> = columns.iter().filter(|c| keys.contains(&c.name)).collect();
    let condition = keys
        .iter()
        .map(|key| format!("{} = ?", identifier(Engine::Mysql, key)))
        .collect::<Vec<_>>()
        .join(" AND ");
    let select = format!(
        "SELECT {} FROM {table} WHERE {condition} FOR UPDATE",
        projection(Engine::Mysql, &columns)
    );
    for (i, op) in batch.operations.iter().enumerate() {
        *index = Some(i);
        let (sql, values) = write_sql(Engine::Mysql, &table, &columns, op, &condition)?;
        let mut params: Vec<Value> = values.into_iter().map(Value::from).collect();
        match op {
            EditOperation::Insert { .. } if !access.insert => return Err(read_only()),
            EditOperation::Update { .. } if !access.update => return Err(read_only()),
            EditOperation::Insert { .. } => {}
            EditOperation::Delete { identity } | EditOperation::Update { identity, .. } => {
                if identity.original_pk.len() != key_columns.len() {
                    return Err(conflict());
                }
                let bound = key_columns
                    .iter()
                    .zip(&identity.original_pk)
                    .map(|(col, value)| bind_key(col, value))
                    .collect::<Result<Vec<_>, _>>()?;
                let rows: Vec<Row> = conn
                    .exec(&select, Params::Positional(bound.clone()))
                    .await
                    .map_err(|e| query_error(&e))?;
                if rows.len() != 1 || mysql::version(&rows[0]) != identity.row_version {
                    return Err(conflict());
                }
                params.extend(bound);
            }
        }
        if let Some(permit) = permit {
            permit.check()?;
        }
        conn.exec_drop(sql, Params::Positional(params))
            .await
            .map_err(|e| query_error(&e))?;
        // Updating a cell with its original value legitimately affects zero rows.
        if matches!(op, EditOperation::Delete { .. }) && conn.affected_rows() != 1 {
            return Err(conflict());
        }
    }
    *index = None;
    Ok(())
}

fn bind_key(column: &Column, value: &str) -> Result<Value, AppError> {
    let kind = column
        .data_type
        .split(['(', ' '])
        .next()
        .unwrap_or_default();
    match kind {
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => {
            if column.data_type.contains("unsigned") {
                value.parse().map(Value::UInt).map_err(|_| conflict())
            } else {
                value.parse().map(Value::Int).map_err(|_| conflict())
            }
        }
        "binary" | "varbinary" => {
            let hex = value.strip_prefix("0x").ok_or_else(conflict)?;
            if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
                return Err(conflict());
            }
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| conflict()))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Bytes)
        }
        _ => Ok(Value::from(value)),
    }
}
