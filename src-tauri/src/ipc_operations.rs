use crate::{
    error::AppError,
    git_workspace::{DiffLayer, GitPatch, GitSnapshot, GitWorkspace},
    ipc::{OpenedSqlFiles, SqlFile, credentials, read_sql_document},
    monitor::{self, ActivityReport},
    profiles::Profiles,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub(crate) struct GitSelection(Mutex<Option<(String, GitWorkspace)>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SelectedGit {
    repository_id: String,
    #[serde(flatten)]
    snapshot: GitSnapshot,
}

fn git_selection_error() -> AppError {
    AppError::new("git_selection", "Choose the repository folder again.", true)
}

impl GitSelection {
    fn workspace(&self, id: &str) -> Result<GitWorkspace, AppError> {
        let selected = self.0.lock().map_err(|_| git_selection_error())?;
        selected
            .as_ref()
            .filter(|(selected, _)| selected == id)
            .map(|(_, workspace)| workspace.clone())
            .ok_or_else(git_selection_error)
    }
}

#[tauri::command]
pub(crate) async fn choose_git_workspace(
    app: AppHandle,
    selection: State<'_, GitSelection>,
) -> Result<Option<SelectedGit>, AppError> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose Git repository folder")
        .pick_folder(move |path| {
            let _ = send.send(path);
        });
    let Some(chosen) = receive.await.map_err(|_| git_selection_error())? else {
        return Ok(None);
    };
    let path = chosen.into_path().map_err(|_| git_selection_error())?;
    let (workspace, snapshot) = tokio::task::spawn_blocking(move || {
        let workspace = GitWorkspace::discover(&path)?;
        let snapshot = workspace.snapshot()?;
        Ok::<_, AppError>((workspace, snapshot))
    })
    .await
    .map_err(|_| git_selection_error())??;
    let repository_id = uuid::Uuid::new_v4().to_string();
    *selection.0.lock().map_err(|_| git_selection_error())? =
        Some((repository_id.clone(), workspace));
    Ok(Some(SelectedGit {
        repository_id,
        snapshot,
    }))
}

#[tauri::command]
pub(crate) async fn git_workspace_status(
    selection: State<'_, GitSelection>,
    repository_id: String,
) -> Result<GitSnapshot, AppError> {
    let workspace = selection.workspace(&repository_id)?;
    tokio::task::spawn_blocking(move || workspace.snapshot())
        .await
        .map_err(|_| git_selection_error())?
}

#[tauri::command]
pub(crate) async fn git_workspace_diff(
    selection: State<'_, GitSelection>,
    repository_id: String,
    path: String,
    layer: DiffLayer,
) -> Result<GitPatch, AppError> {
    let workspace = selection.workspace(&repository_id)?;
    tokio::task::spawn_blocking(move || workspace.diff(&path, layer))
        .await
        .map_err(|_| git_selection_error())?
}

#[tauri::command]
pub(crate) async fn open_git_sql(
    selection: State<'_, GitSelection>,
    files: State<'_, OpenedSqlFiles>,
    repository_id: String,
    path: String,
) -> Result<SqlFile, AppError> {
    let workspace = selection.workspace(&repository_id)?;
    let path = tokio::task::spawn_blocking(move || workspace.open_sql(&path))
        .await
        .map_err(|_| git_selection_error())??;
    read_sql_document(&path, &files).await
}

#[tauri::command]
pub(crate) async fn inspect_server_activity(
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    connection_id: String,
) -> Result<ActivityReport, AppError> {
    let profile = profiles.get(&connection_id)?;
    let masking = workspace.masking_lease(&profile.id)?;
    masking.ensure_unmasked("Server activity can include database values and is unavailable while data masking is enabled.")?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let report = monitor::inspect(&profile, credentials(&password, &ssh, true)).await;
    masking.check()?;
    report
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum RefreshSource {
    Console {
        tab_id: uuid::Uuid,
        profile_id: String,
        sql: String,
    },
    Widget {
        widget_id: uuid::Uuid,
    },
}

struct RefreshTarget {
    profile: crate::profiles::ConnectionProfile,
    target: crate::targets::TargetIdentity,
    sql: String,
    tab_id: Option<uuid::Uuid>,
}

fn resolve_refresh(
    source: RefreshSource,
    profiles: &Profiles,
    workspace: &crate::workspace::Workspace,
    safety: &crate::write_policy::Safety,
) -> Result<RefreshTarget, AppError> {
    let (profile_id, sql, tab_id, required_target) = match source {
        RefreshSource::Console {
            tab_id,
            profile_id,
            sql,
        } => (profile_id, sql, Some(tab_id), None),
        RefreshSource::Widget { widget_id } => {
            let widget = crate::dashboards::by_id(workspace, &widget_id.to_string())?;
            (widget.profile_id, widget.sql, None, Some(widget.target))
        }
    };
    let profile = profiles.get(&profile_id).map_err(|error| {
        if required_target.is_some() && error.code == "profile_missing" {
            crate::dashboards::needs_relink()
        } else {
            error
        }
    })?;
    let target = safety.verified_refresh_target(&profile)?;
    if required_target.is_some_and(|expected| expected != target) {
        return Err(crate::dashboards::needs_relink());
    }
    crate::console_safety::require_refresh_select(profile.engine, &sql)?;
    Ok(RefreshTarget {
        profile,
        target,
        sql,
        tab_id,
    })
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefreshPermission {
    profile_id: String,
    revision: u64,
}

#[tauri::command]
pub(crate) fn prepare_refresh(
    source: RefreshSource,
    interval: Option<u64>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
) -> Result<RefreshPermission, AppError> {
    let read = resolve_refresh(source, &profiles, &workspace, &safety)?;
    crate::background_refresh::check_interval(read.profile.environment, interval)?;
    Ok(RefreshPermission {
        revision: safety.revision(&read.profile.id),
        profile_id: read.profile.id,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_refresh(
    source: RefreshSource,
    permission: RefreshPermission,
    run_id: uuid::Uuid,
    interval: Option<u64>,
    window: WebviewWindow,
    jobs: State<'_, crate::background_refresh::RefreshJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    sessions: State<'_, Arc<crate::session::Sessions>>,
    safety: State<'_, crate::write_policy::Safety>,
    results: State<'_, Arc<crate::export::ResultCache>>,
) -> Result<crate::background_refresh::RefreshResult, AppError> {
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return Err(crate::background_refresh::cancelled());
    }
    let owner = window.label();
    let read = resolve_refresh(source, &profiles, &workspace, &safety)?;
    let profile = &read.profile;
    crate::background_refresh::check_interval(profile.environment, interval)?;
    if permission.profile_id != profile.id || permission.revision != safety.revision(&profile.id) {
        return Err(AppError::new(
            "refresh_policy_changed",
            "Connection settings changed. Start refresh again.",
            false,
        ));
    }
    let mut job = jobs.start(owner, run_id, &profile.id)?;
    let masking = workspace.masking_lease(&profile.id)?;
    let result = crate::background_refresh::read(
        sessions.inner(),
        &profiles,
        &safety,
        &mut job,
        crate::background_refresh::RefreshScope {
            profile,
            revision: permission.revision,
            expected: &read.target,
            sql: read.sql,
        },
        &masking,
    )
    .await?;
    let _guard = masking.guard()?;
    if let Some(tab_id) = read.tab_id {
        results.store_finished(
            owner,
            &format!("refresh:{tab_id}"),
            &run_id.to_string(),
            crate::export::ResultData {
                columns: result.columns.clone(),
                rows: result.rows.clone(),
            },
            masking.clone(),
        );
    }
    Ok(result)
}

#[tauri::command]
pub(crate) fn cancel_refresh(
    run_id: uuid::Uuid,
    window: WebviewWindow,
    jobs: State<'_, crate::background_refresh::RefreshJobs>,
) {
    jobs.cancel(window.label(), run_id);
}

#[tauri::command]
pub(crate) fn dashboards(
    change: Option<crate::dashboards::DashboardChange>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, crate::workspace::Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
) -> Result<Vec<crate::dashboards::Dashboard>, AppError> {
    if let Some(change) = change {
        crate::dashboards::change(&workspace, &profiles, &safety, change)?;
    }
    crate::dashboards::list(&workspace, &profiles, &safety)
}
