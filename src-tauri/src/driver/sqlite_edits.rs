use super::{
    commit_report, projection, qualified,
    sqlite::{self, query_error},
    write_sql,
};
use crate::{
    error::AppError,
    postgres::{
        edits::{EditBatch, EditOperation, EditReport, conflict, read_only},
        table::Column,
    },
    profiles::{ConnectionProfile, Engine},
};
use rusqlite::{Connection, ToSql, params_from_iter, types::ValueRef};
use std::time::{Duration, Instant};

pub(super) async fn apply(
    profile: &ConnectionProfile,
    batch: &EditBatch,
    permit: Option<crate::write_policy::WritePermit>,
) -> Result<EditReport, AppError> {
    if profile.sqlite_read_only {
        return Ok(EditReport::failed(None, read_only()));
    }
    let profile = profile.clone();
    let batch = batch.clone();
    tokio::task::spawn_blocking(move || {
        let mut index = None;
        run(&profile, &batch, &mut index, permit.as_ref())
            .unwrap_or_else(|error| EditReport::failed(index, error))
    })
    .await
    .map_err(|_| sqlite::worker_error())
}

fn run(
    profile: &ConnectionProfile,
    batch: &EditBatch,
    index: &mut Option<usize>,
    permit: Option<&crate::write_policy::WritePermit>,
) -> Result<EditReport, AppError> {
    let target = &batch.table;
    let table = qualified(profile, &target.object, "main")?;
    let mut conn = sqlite::open_file(profile, false)?;
    if let Some(permit) = permit {
        permit.verify_target(&crate::targets::sqlite(profile))?;
    }
    let start = Instant::now();
    conn.progress_handler(
        1000,
        Some(move || start.elapsed() >= Duration::from_secs(15)),
    )
    .map_err(|_| sqlite::worker_error())?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(query_error)?;
    let (columns, keys) = sqlite::columns(&tx, &target.object).map_err(|error| {
        if error.code == "catalog_object" {
            conflict()
        } else {
            error
        }
    })?;
    if columns != target.columns || keys != target.primary_key {
        return Err(conflict());
    }
    let id = sqlite::row_id(&tx, &target.object.name, &columns)?.ok_or_else(read_only)?;
    let condition = format!("{id} = ?");
    let select = format!(
        "SELECT {} FROM {table} WHERE {condition}",
        projection(Engine::Sqlite, &columns)
    );
    for (i, op) in batch.operations.iter().enumerate() {
        *index = Some(i);
        let (sql, values) = write_sql(Engine::Sqlite, &table, &columns, op, &condition)?;
        let id = lock_row(&tx, &select, &columns, op)?;
        let params = values
            .iter()
            .map(|v| v as &dyn ToSql)
            .chain(id.iter().map(|v| v as &dyn ToSql));
        if let Some(permit) = permit {
            permit.check()?;
        }
        if tx
            .execute(&sql, params_from_iter(params))
            .map_err(query_error)?
            != 1
        {
            return Err(conflict());
        }
    }
    *index = None;
    if let Some(permit) = permit {
        permit.check()?;
    }
    // Keep the transaction guard alive to roll back a rejected commit.
    match tx.execute_batch("COMMIT") {
        Ok(()) => Ok(commit_report(true)),
        Err(_) if tx.is_autocommit() => Ok(commit_report(false)),
        Err(error) => Err(query_error(error)),
    }
}

fn lock_row(
    conn: &Connection,
    select: &str,
    columns: &[Column],
    operation: &EditOperation,
) -> Result<Option<i64>, AppError> {
    let identity = match operation {
        EditOperation::Insert { .. } => return Ok(None),
        EditOperation::Update { identity, .. } | EditOperation::Delete { identity } => identity,
    };
    let [id] = identity.original_pk.as_slice() else {
        return Err(conflict());
    };
    let id = id.parse::<i64>().map_err(|_| conflict())?;
    let mut stmt = conn.prepare_cached(select).map_err(query_error)?;
    let mut rows = stmt.query([id]).map_err(query_error)?;
    let row = rows.next().map_err(query_error)?.ok_or_else(conflict)?;
    if sqlite::version(row, columns.len()) != identity.row_version {
        return Err(conflict());
    }
    if let EditOperation::Update { values, .. } = operation {
        for (index, column) in columns.iter().enumerate() {
            if values.contains_key(&column.name)
                && match row.get_ref_unwrap(index) {
                    ValueRef::Blob(_) => true,
                    ValueRef::Text(bytes) => std::str::from_utf8(bytes).is_err(),
                    _ => false,
                }
            {
                return Err(read_only());
            }
        }
    }
    Ok(Some(id))
}

pub(super) fn check_number(column: &Column, value: Option<&str>) -> Result<(), AppError> {
    let kind = column.data_type.to_ascii_uppercase();
    if ["INT", "REAL", "FLOA", "DOUB"]
        .iter()
        .any(|s| kind.contains(s))
        && value.is_some_and(|s| !s.parse::<f64>().is_ok_and(f64::is_finite))
    {
        return Err(AppError::new(
            "edit_value",
            format!("Column {} accepts numbers only.", column.name),
            false,
        ));
    }
    Ok(())
}
