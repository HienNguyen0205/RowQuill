use crate::{
    error::AppError,
    git_workspace::{DiffLayer, GitPatch, GitSnapshot, GitWorkspace},
    ipc::{OpenedSqlFiles, SqlFile, credentials, read_sql_document},
    monitor::{self, ActivityReport},
    profiles::Profiles,
};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};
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
