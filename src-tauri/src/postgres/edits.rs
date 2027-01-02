use super::table::{
    Column, RowIdentity, TableMetadata, TableRef, metadata, parameter, qualified, table_error,
};
use crate::{catalog::quote_identifier as ident, error::AppError, profiles::ConnectionProfile};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};
use tokio_postgres::{Client, Transaction, types::ToSql};

type Values = BTreeMap<String, Option<String>>;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditBatch {
    pub table: TableRef,
    pub operations: Vec<EditOperation>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EditOperation {
    Insert {
        values: Values,
    },
    Update {
        identity: RowIdentity,
        values: Values,
    },
    Delete {
        identity: RowIdentity,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EditStatus {
    Committed,
    Conflict,
    Failed,
    Unknown,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditReport {
    pub status: EditStatus,
    pub operation_index: Option<usize>,
    pub error: Option<AppError>,
}

impl EditReport {
    pub(crate) fn failed(index: Option<usize>, error: AppError) -> Self {
        let status = if error.code == "edit_conflict" {
            EditStatus::Conflict
        } else {
            EditStatus::Failed
        };
        Self {
            status,
            operation_index: index,
            error: Some(error),
        }
    }
}

pub(crate) fn check_batch(profile: &ConnectionProfile, batch: &EditBatch) -> Option<EditReport> {
    if batch.table.endpoint != profile.into() {
        return Some(EditReport::failed(
            None,
            AppError::new(
                "edit_conflict",
                "The connection target changed. Reload the table before applying edits.",
                true,
            ),
        ));
    }
    if profile.grid_read_only {
        return Some(EditReport::failed(None, read_only()));
    }
    if !(1..=200).contains(&batch.operations.len()) {
        return Some(EditReport::failed(
            None,
            AppError::new(
                "edit_batch",
                "Apply between one and 200 grid changes at a time.",
                false,
            ),
        ));
    }
    None
}

pub(crate) fn read_only() -> AppError {
    AppError::new(
        "grid_read_only",
        "This connection or table does not allow this grid edit.",
        false,
    )
}

pub(crate) fn conflict() -> AppError {
    AppError::new(
        "edit_conflict",
        "The row or table changed since it was loaded. All edits were rolled back.",
        true,
    )
}

pub async fn apply(
    client: &mut Client,
    profile: &ConnectionProfile,
    batch: &EditBatch,
) -> EditReport {
    apply_guarded(client, profile, batch, None).await
}

pub(crate) async fn apply_guarded(
    client: &mut Client,
    profile: &ConnectionProfile,
    batch: &EditBatch,
    permit: Option<&crate::write_policy::WritePermit>,
) -> EditReport {
    if let Some(report) = check_batch(profile, batch) {
        return report;
    }
    let transaction = match client.transaction().await {
        Ok(transaction) => transaction,
        Err(error) => return EditReport::failed(None, table_error(error)),
    };
    let prepared = prepare(&transaction, profile, &batch.table).await;
    let meta = match prepared {
        Ok(meta) => meta,
        Err(error) => {
            let _ = transaction.rollback().await;
            return EditReport::failed(None, error);
        }
    };
    for (index, operation) in batch.operations.iter().enumerate() {
        if let Some(permit) = permit
            && let Err(error) = permit.check()
        {
            let _ = transaction.rollback().await;
            return EditReport::failed(Some(index), error);
        }
        if let Err(error) = execute(&transaction, &meta, operation).await {
            let _ = transaction.rollback().await;
            return EditReport::failed(Some(index), error);
        }
    }
    if let Some(permit) = permit
        && let Err(error) = permit.check()
    {
        let _ = transaction.rollback().await;
        return EditReport::failed(None, error);
    }
    match tokio::time::timeout(Duration::from_secs(20), transaction.commit()).await {
        Ok(Ok(())) => EditReport {
            status: EditStatus::Committed,
            operation_index: None,
            error: None,
        },
        Ok(Err(error)) if super::connection::commit_was_rejected(&error) => {
            EditReport::failed(None, table_error(error))
        }
        _ => EditReport {
            status: EditStatus::Unknown,
            operation_index: None,
            error: Some(AppError::new(
                "commit_unknown",
                "PostgreSQL did not confirm the commit. Verify the data before retrying.",
                false,
            )),
        },
    }
}

async fn prepare(
    transaction: &Transaction<'_>,
    profile: &ConnectionProfile,
    target: &TableRef,
) -> Result<TableMetadata, AppError> {
    let name = qualified(profile, &target.object)?;
    let initial = metadata(transaction, profile, &target.object).await?;
    if !initial.typed_pk() || !(initial.can_insert || initial.can_update || initial.can_delete) {
        return Err(read_only());
    }
    transaction.batch_execute(&format!("SET LOCAL lock_timeout = '5s'; SET LOCAL statement_timeout = '15s'; LOCK TABLE ONLY {name} IN ROW EXCLUSIVE MODE")).await.map_err(table_error)?;
    let current = metadata(transaction, profile, &target.object).await?;
    if current.table != *target || !current.typed_pk() {
        return Err(conflict());
    }
    Ok(current)
}

async fn execute(
    transaction: &Transaction<'_>,
    meta: &TableMetadata,
    operation: &EditOperation,
) -> Result<(), AppError> {
    let mut params: Vec<&(dyn ToSql + Sync)> = Vec::new();
    let sql = match operation {
        EditOperation::Insert { values } if meta.can_insert => {
            let fields = values_sql(meta, values, &mut params)?;
            if fields.is_empty() {
                format!("INSERT INTO {} DEFAULT VALUES", meta.qualified)
            } else {
                let (names, placeholders): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                format!(
                    "INSERT INTO {} ({}) VALUES ({})",
                    meta.qualified,
                    names.join(", "),
                    placeholders.join(", ")
                )
            }
        }
        EditOperation::Update { identity, values } if meta.can_update && !values.is_empty() => {
            let fields = values_sql(meta, values, &mut params)?
                .into_iter()
                .map(|(name, value)| format!("{name} = {value}"))
                .collect::<Vec<_>>();
            let condition = identity_sql(meta, identity, &mut params)?;
            format!(
                "UPDATE {} SET {} WHERE {condition}",
                meta.source(),
                fields.join(", ")
            )
        }
        EditOperation::Delete { identity } if meta.can_delete => {
            let condition = identity_sql(meta, identity, &mut params)?;
            format!("DELETE FROM {} WHERE {condition}", meta.source())
        }
        _ => return Err(read_only()),
    };
    let affected = transaction
        .execute(&sql, &params)
        .await
        .map_err(table_error)?;
    if affected == 1 {
        Ok(())
    } else {
        Err(conflict())
    }
}

pub(crate) fn check_value(column: &Column, value: Option<&str>) -> Result<(), AppError> {
    if !column.editable {
        return Err(read_only());
    }
    if value.is_none() && !column.nullable {
        return Err(AppError::new(
            "edit_null",
            format!("Column {} does not accept NULL.", column.name),
            false,
        ));
    }
    if value.is_some_and(|value| value.len() > 1024 * 1024) {
        return Err(AppError::new(
            "edit_value",
            "Grid edits support values up to 1 MiB.",
            false,
        ));
    }
    Ok(())
}

fn values_sql<'a>(
    meta: &TableMetadata,
    values: &'a Values,
    params: &mut Vec<&'a (dyn ToSql + Sync)>,
) -> Result<Vec<(String, String)>, AppError> {
    values
        .iter()
        .map(|(name, value)| {
            let column = meta.column(name)?;
            check_value(column, value.as_deref())?;
            params.push(value);
            Ok((ident(name), parameter(params.len(), column)?))
        })
        .collect()
}

fn identity_sql<'a>(
    meta: &TableMetadata,
    identity: &'a RowIdentity,
    params: &mut Vec<&'a (dyn ToSql + Sync)>,
) -> Result<String, AppError> {
    if meta.table.primary_key.len() != identity.original_pk.len()
        || identity.row_version.parse::<u32>().is_err()
    {
        return Err(conflict());
    }
    let mut predicates = Vec::new();
    for (name, value) in meta.table.primary_key.iter().zip(&identity.original_pk) {
        params.push(value);
        predicates.push(format!(
            "{} = {}",
            ident(name),
            parameter(params.len(), meta.column(name)?)?
        ));
    }
    params.push(&identity.row_version);
    predicates.push(format!("xmin::pg_catalog.text = ${}", params.len()));
    Ok(predicates.join(" AND "))
}
