use crate::{
    catalog::ObjectRef,
    data_tools::{
        self, DataDiff, ImportFile, ImportMapping, ImportPreview, ImportReport,
        cross_source::JoinCancellation,
    },
    error::AppError,
    export::ExportReport,
    ipc::{credentials, pick_file},
    profiles::{ConnectionProfile, Engine, Profiles},
    schema_tools::{self, SchemaDiff, SchemaPair, SchemaSnapshot},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

async fn snapshot(profiles: &Profiles, scope: ObjectRef) -> Result<SchemaSnapshot, AppError> {
    let profile = profiles.get(&scope.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    schema_tools::load(&profile, credentials(&password, &ssh, true), &scope).await
}

#[tauri::command]
pub(crate) async fn load_schema(
    profiles: State<'_, Arc<Profiles>>,
    scope: ObjectRef,
) -> Result<SchemaSnapshot, AppError> {
    snapshot(&profiles, scope).await
}

#[tauri::command]
pub(crate) async fn generate_table_sql(
    profiles: State<'_, Arc<Profiles>>,
    object: ObjectRef,
    kind: crate::sql_generate::TemplateKind,
    columns: Option<Vec<String>>,
) -> Result<crate::sql_generate::SqlTemplate, AppError> {
    use crate::sql_generate::{TemplateKind, generate_sql};
    let profile = profiles.get(&object.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let template = tokio::time::timeout(
        Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 12),
        async {
            let relation =
                data_tools::table(&profile, credentials(&password, &ssh, true), &object).await?;
            let mut result = generate_sql(profile.engine, &relation, kind, columns.as_deref())?;
            if kind == TemplateKind::Create {
                let details =
                    crate::driver::details(&profile, credentials(&password, &ssh, true), &object)
                        .await?;
                result.sql = details.ddl;
                result.reconstructed = details.reconstructed;
            }
            Ok::<_, AppError>(result)
        },
    )
    .await
    .map_err(|_| {
        AppError::new(
            "object_timeout",
            "Loading the object definition timed out.",
            true,
        )
    })??;
    if profile != profiles.get(&object.connection_id)? {
        return Err(AppError::new(
            "template_stale",
            "The connection changed. Generate the SQL again.",
            true,
        ));
    }
    Ok(template)
}

#[tauri::command]
pub(crate) async fn compare_schemas(
    profiles: State<'_, Arc<Profiles>>,
    request: SchemaPair,
) -> Result<SchemaDiff, AppError> {
    let (source, target) = tokio::try_join!(
        snapshot(&profiles, request.source),
        snapshot(&profiles, request.target)
    )?;
    schema_tools::compare(&source, &target)
}

#[tauri::command]
pub(crate) async fn compare_table_data(
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    request: SchemaPair,
) -> Result<DataDiff, AppError> {
    let source = profiles.get(&request.source.connection_id)?;
    let target = profiles.get(&request.target.connection_id)?;
    let masking = workspace.masking_stamp()?;
    for profile in [&source, &target] {
        workspace.masking_lease(&profile.id)?.ensure_unmasked(
            "Data comparison is unavailable while masking is enabled on either connection.",
        )?;
    }
    let source_password = profiles.database_secret_for(&source).await?;
    let source_ssh = profiles.ssh_password_for(&source)?;
    let target_password = profiles.database_secret_for(&target).await?;
    let target_ssh = profiles.ssh_password_for(&target)?;
    let diff = data_tools::compare_data(
        (
            &source,
            credentials(&source_password, &source_ssh, true),
            &request.source,
        ),
        (
            &target,
            credentials(&target_password, &target_ssh, true),
            &request.target,
        ),
    )
    .await;
    masking.check()?;
    diff
}

#[derive(Default)]
pub(crate) struct ImportDraft(Mutex<Option<StagedImport>>);

struct StagedImport {
    token: String,
    window: String,
    created: Instant,
    profile: ConnectionProfile,
    object: ObjectRef,
    file: ImportFile,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedPreview {
    token: String,
    file_name: String,
    targets: Vec<String>,
    preview: ImportPreview,
}

fn no_import() -> AppError {
    AppError::new(
        "import_expired",
        "The import preview expired. Select the file again.",
        false,
    )
}

#[tauri::command]
pub(crate) async fn preview_table_import(
    app: AppHandle,
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    draft: State<'_, ImportDraft>,
    object: ObjectRef,
) -> Result<Option<StagedPreview>, AppError> {
    let profile = profiles.get(&object.connection_id)?;
    if profile.grid_read_only || (profile.engine == Engine::Sqlite && profile.sqlite_read_only) {
        return Err(AppError::new(
            "import_read_only",
            "This connection is configured as read-only for data tools.",
            false,
        ));
    }
    let Some(path) = pick_file(
        &app,
        "Choose a file to import",
        "CSV or JSON",
        &["csv", "json"],
    )
    .await?
    else {
        return Ok(None);
    };
    let file_name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let file = tokio::task::spawn_blocking(move || ImportFile::open(&path))
        .await
        .map_err(|_| no_import())??;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let relation = data_tools::table(&profile, credentials(&password, &ssh, true), &object).await?;
    let targets = relation
        .columns
        .into_iter()
        .filter(|column| data_tools::importable(profile.engine, column.special.as_deref()))
        .map(|column| column.name)
        .collect();
    let preview = file.preview();
    let token = uuid::Uuid::new_v4().to_string();
    let staged = StagedImport {
        token: token.clone(),
        window: window.label().into(),
        created: Instant::now(),
        profile,
        object: relation.object,
        file,
    };
    *draft.0.lock().map_err(|_| no_import())? = Some(staged);
    Ok(Some(StagedPreview {
        token,
        file_name,
        targets,
        preview,
    }))
}

#[tauri::command]
pub(crate) fn discard_table_import(
    window: WebviewWindow,
    draft: State<'_, ImportDraft>,
    token: String,
) -> Result<(), AppError> {
    let mut slot = draft.0.lock().map_err(|_| no_import())?;
    if slot
        .as_ref()
        .is_some_and(|entry| entry.window == window.label() && entry.token == token)
    {
        slot.take();
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn apply_table_import(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
    draft: State<'_, ImportDraft>,
    token: String,
    mappings: Vec<ImportMapping>,
) -> Result<ImportReport, AppError> {
    let expected = {
        let slot = draft.0.lock().map_err(|_| no_import())?;
        slot.as_ref()
            .filter(|entry| {
                entry.window == window.label()
                    && entry.token == token
                    && entry.created.elapsed() <= Duration::from_secs(900)
            })
            .map(|entry| entry.profile.clone())
            .ok_or_else(no_import)?
    };
    let profile = profiles.get(&expected.id)?;
    if profile != expected {
        return Err(no_import());
    }
    let masking = workspace.masking_lease(&profile.id)?;
    masking.ensure_unmasked("Import is unavailable while data masking is enabled.")?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    use crate::audit::{Operation, Outcome};
    let permit = crate::ipc_safety::permit(
        &safety,
        profiles.inner().clone(),
        window.label(),
        &profile,
        None,
        Operation::Import,
    )?;
    let staged = {
        let mut slot = draft.0.lock().map_err(|_| no_import())?;
        if !slot
            .as_ref()
            .is_some_and(|entry| entry.window == window.label() && entry.token == token)
        {
            return Err(no_import());
        }
        slot.take().ok_or_else(no_import)?
    };
    if profile != staged.profile || staged.created.elapsed() > Duration::from_secs(900) {
        return Err(no_import());
    }
    let permit = permit.begin(Operation::Import)?;
    let report = data_tools::apply_import_guarded(
        &profile,
        credentials(&password, &ssh, false),
        &staged.object,
        staged.file,
        mappings,
        Some(&permit),
    )
    .await;
    let (outcome, rows) = match &report {
        Ok(report) => (Outcome::Succeeded, Some(report.inserted as u64)),
        Err(error) if error.code == "import_unknown" => (Outcome::Unknown, None),
        Err(_) => (Outcome::Failed, None),
    };
    crate::ipc_safety::finish(&window, &permit, outcome, rows);
    masking.check()?;
    report
}

#[derive(Default)]
pub(crate) struct ExportJobs(Mutex<HashMap<String, Arc<JoinCancellation>>>);

pub(crate) struct ExportJob<'a> {
    jobs: &'a ExportJobs,
    window: &'a str,
    pub(crate) cancel: Arc<JoinCancellation>,
}

impl ExportJobs {
    pub(crate) fn begin<'a>(&'a self, window: &'a str) -> Result<ExportJob<'a>, AppError> {
        let mut jobs = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if jobs.contains_key(window) {
            return Err(AppError::new(
                "export_busy",
                "Wait for the current export to finish.",
                true,
            ));
        }
        let cancel = Arc::new(JoinCancellation::default());
        jobs.insert(window.into(), cancel.clone());
        Ok(ExportJob {
            jobs: self,
            window,
            cancel,
        })
    }
}

impl ExportJobs {
    pub(crate) fn get(&self, window: &str) -> Option<Arc<JoinCancellation>> {
        let jobs = self.0.lock().unwrap_or_else(|error| error.into_inner());
        jobs.get(window).cloned()
    }
}

impl Drop for ExportJob<'_> {
    fn drop(&mut self) {
        let mut jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        jobs.remove(self.window);
    }
}

#[tauri::command]
pub(crate) async fn cancel_table_export(
    window: WebviewWindow,
    jobs: State<'_, ExportJobs>,
) -> Result<(), AppError> {
    let Some(cancel) = jobs.get(window.label()) else {
        return Ok(());
    };
    cancel.cancel();
    // Lets a closing window wait for the export to clean up; an open save dialog keeps the job.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while jobs
            .get(window.label())
            .is_some_and(|job| Arc::ptr_eq(&job, &cancel))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    Ok(())
}

#[tauri::command]
pub(crate) async fn export_table_csv(
    app: AppHandle,
    window: WebviewWindow,
    jobs: State<'_, ExportJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    object: ObjectRef,
    options: data_tools::CsvOptions,
) -> Result<Option<ExportReport>, AppError> {
    let profile = profiles.get(&object.connection_id)?;
    let masking = workspace.masking_lease(&profile.id)?;
    let job = jobs.begin(window.label())?;
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Export full table to CSV")
        .set_file_name("table-data.csv")
        .add_filter("CSV file", &["csv"])
        .save_file(move |selected| {
            let _ = send.send(selected);
        });
    let error = || AppError::new("data_file", "Choose a local CSV destination.", true);
    let Some(selected) = receive.await.map_err(|_| error())? else {
        return Ok(None);
    };
    let path = selected.into_path().map_err(|_| error())?;
    if profiles.get(&object.connection_id)? != profile {
        return Err(AppError::new(
            "data_table",
            "The connection changed. Open the export tool again.",
            true,
        ));
    }
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    data_tools::export_table_masked(
        &profile,
        credentials(&password, &ssh, true),
        &object,
        &path,
        options,
        &job.cancel,
        Some(masking),
    )
    .await
    .map(Some)
}
