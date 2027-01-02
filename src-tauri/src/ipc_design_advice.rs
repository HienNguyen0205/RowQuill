use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
    index_advisor::{self, AdviceReport, AdviceRequest},
    ipc::credentials,
    profiles::Profiles,
    schema_tools,
    table_designer::{self, DesignPreview, DesignRequest, TableDesign},
};
use std::sync::Arc;
use tauri::State;

async fn design_preview(
    profiles: &Profiles,
    request: &DesignRequest,
) -> Result<DesignPreview, AppError> {
    let profile = profiles.get(&request.scope.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let credentials = credentials(&password, &ssh, true);
    let snapshot = schema_tools::load(&profile, credentials, &request.scope).await?;
    let indexes = if matches!(request.design, TableDesign::Alter { .. })
        && snapshot.relations.iter().any(|relation| {
            relation.object.name == request.table
                && relation.object.kind == ObjectKind::Table
                && relation.plain_table
        }) {
        schema_tools::read_indexes(&profile, credentials, &request.scope, &request.table).await?
    } else {
        vec![]
    };
    if profile != profiles.get(&profile.id)? {
        return Err(table_designer::stale());
    }
    table_designer::preview(request, &snapshot, &indexes)
}

#[tauri::command]
pub(crate) async fn preview_table_design(
    profiles: State<'_, Arc<Profiles>>,
    request: DesignRequest,
) -> Result<DesignPreview, AppError> {
    design_preview(&profiles, &request).await
}

#[tauri::command]
pub(crate) async fn open_table_design_draft(
    profiles: State<'_, Arc<Profiles>>,
    request: DesignRequest,
    catalog_generation: String,
) -> Result<String, AppError> {
    let preview = design_preview(&profiles, &request).await.map_err(|error| {
        if matches!(error.code, "table_design" | "schema_scope") {
            table_designer::stale()
        } else {
            error
        }
    })?;
    if preview.catalog_generation != catalog_generation {
        return Err(table_designer::stale());
    }
    preview.sql.ok_or_else(|| {
        AppError::new(
            "table_design_manual",
            "Review all table changes before opening a draft.",
            false,
        )
    })
}

async fn recommendations(
    profiles: &Profiles,
    request: &AdviceRequest,
) -> Result<AdviceReport, AppError> {
    let profile = profiles.get(&request.connection_id)?;
    let mut report = AdviceReport::default();
    if profile.engine != request.engine {
        report
            .limitations
            .push("The connection database engine changed. Explain the query again.".into());
        return Ok(report);
    }
    let evidence = match index_advisor::extract(request, &profile.database) {
        Ok(evidence) => evidence,
        Err(reason) => {
            report.limitations.push(reason.into());
            return Ok(report);
        }
    };
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let credentials = credentials(&password, &ssh, true);
    for plan in evidence {
        let scope = ObjectRef {
            kind: ObjectKind::Schema,
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some(plan.schema.clone()),
            name: plan.schema.clone(),
            relation: None,
            data_type: None,
        };
        let read = async {
            let relations =
                schema_tools::read_catalog(&profile, credentials, &scope, Some(&plan.table))
                    .await?;
            let relation = relations
                .into_iter()
                .find(|relation| {
                    relation.object.name == plan.table
                        || (profile.engine == crate::profiles::Engine::Sqlite
                            && relation.object.name.eq_ignore_ascii_case(&plan.table))
                })
                .ok_or_else(|| {
                    AppError::new("index_catalog", "The table is unavailable.", false)
                })?;
            let indexes =
                schema_tools::read_indexes(&profile, credentials, &scope, &relation.object.name)
                    .await?;
            Ok::<_, AppError>((relation, indexes))
        }
        .await;
        let (relation, indexes) = match read {
            Ok(metadata) => metadata,
            Err(_) => {
                report.limitations.push(format!(
                    "Index or column metadata is unavailable for {}.{}.",
                    plan.schema, plan.table
                ));
                continue;
            }
        };
        match index_advisor::advise_indexes(&plan, &relation, &indexes, profile.engine) {
            Ok(Some(advice))
                if !report
                    .candidates
                    .iter()
                    .any(|existing| existing.sql == advice.sql) =>
            {
                report.candidates.push(advice)
            }
            Ok(None) => report.limitations.push(format!(
                "An existing index covers the identified predicates on {}.{}.",
                plan.schema, plan.table
            )),
            Ok(_) => (),
            Err(reason) => report
                .limitations
                .push(format!("{}.{} · {reason}", plan.schema, plan.table)),
        }
    }
    if profile != profiles.get(&profile.id)? {
        return Err(AppError::new(
            "index_catalog",
            "The connection changed. Explain the query again.",
            false,
        ));
    }
    Ok(report)
}

#[tauri::command]
pub(crate) async fn advise_plan_indexes(
    profiles: State<'_, Arc<Profiles>>,
    request: AdviceRequest,
) -> Result<AdviceReport, AppError> {
    recommendations(&profiles, &request).await
}

#[tauri::command]
pub(crate) async fn open_index_advice_draft(
    profiles: State<'_, Arc<Profiles>>,
    request: AdviceRequest,
    candidate_sql: String,
) -> Result<String, AppError> {
    let report = recommendations(&profiles, &request).await?;
    report
        .candidates
        .into_iter()
        .find(|candidate| candidate.sql == candidate_sql)
        .map(|candidate| candidate.sql)
        .ok_or_else(|| {
            AppError::new(
                "index_advice_stale",
                "Index advice changed. Refresh the advice and review the new candidate.",
                false,
            )
        })
}
