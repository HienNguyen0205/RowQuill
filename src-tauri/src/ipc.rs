use crate::sql_span::{self, StatementSpan, TextSelection};
use crate::{
    error::AppError,
    postgres::connection,
    profiles::{ConnectionProfile, CredentialChange, Profiles},
};
use crate::{query::QueryEvent, session::Sessions};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tauri::{AppHandle, State};
use tauri::{WebviewWindow, ipc::Channel};
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

#[derive(Serialize)]
pub(crate) struct AppInfo {
    name: &'static str,
    version: &'static str,
}

#[tauri::command]
pub(crate) fn app_info() -> AppInfo {
    AppInfo {
        name: "Rowquill",
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum CredentialInput {
    Keep,
    Forget,
    Set { password: String, remember: bool },
}

#[tauri::command]
pub(crate) fn list_profiles(
    profiles: State<'_, Arc<Profiles>>,
) -> Result<Vec<ConnectionProfile>, AppError> {
    profiles.list()
}

#[tauri::command]
pub(crate) fn save_profile(
    profiles: State<'_, Arc<Profiles>>,
    profile: ConnectionProfile,
    credential: CredentialInput,
) -> Result<ConnectionProfile, AppError> {
    let credential = match credential {
        CredentialInput::Keep => CredentialChange::Keep,
        CredentialInput::Forget => CredentialChange::Forget,
        CredentialInput::Set { password, remember } => CredentialChange::Set {
            password: Zeroizing::new(password),
            remember,
        },
    };
    profiles.save(profile, credential)
}

#[tauri::command]
pub(crate) async fn test_connection(
    profiles: State<'_, Arc<Profiles>>,
    profile: ConnectionProfile,
    password: Option<String>,
) -> Result<connection::ConnectionTest, AppError> {
    profile.validate()?;
    let password = match password {
        Some(password) => Some(Zeroizing::new(password)),
        None => profiles.password(&profile.id)?,
    };
    connection::test(&profile, password.as_deref().map(String::as_str)).await
}

fn file_error(message: &'static str) -> AppError {
    AppError::new("file", message, true)
}

async fn pick_file(
    app: &AppHandle,
    title: &str,
    filter: &str,
    extensions: &[&str],
) -> Result<Option<PathBuf>, AppError> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .add_filter(filter, extensions)
        .pick_file(move |chosen| {
            let _ = send.send(chosen);
        });
    let chosen = receive
        .await
        .map_err(|_| file_error("The file picker closed unexpectedly."))?;
    chosen
        .map(|path| {
            path.into_path()
                .map_err(|_| file_error("Choose a local file."))
        })
        .transpose()
}

async fn read_text(path: &std::path::Path, limit: u64) -> Result<String, AppError> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| file_error("Rowquill could not read the selected file."))?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(file_error(
            "The selected file is too large or is not a regular file.",
        ));
    }
    tokio::fs::read_to_string(path)
        .await
        .map_err(|_| file_error("The selected file could not be read as UTF-8 text."))
}

#[tauri::command]
pub(crate) async fn open_ca_file(app: AppHandle) -> Result<Option<String>, AppError> {
    match pick_file(
        &app,
        "Choose CA certificate",
        "PEM certificates",
        &["pem", "crt", "cer"],
    )
    .await?
    {
        Some(path) => read_text(&path, 1_048_576).await.map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub(crate) fn resolve_statement(
    text: String,
    selection: TextSelection,
) -> Result<StatementSpan, AppError> {
    sql_span::resolve_statement(&text, selection)
}

#[derive(Serialize)]
pub(crate) struct SqlFile {
    name: String,
    text: String,
}

#[tauri::command]
pub(crate) async fn open_sql_file(app: AppHandle) -> Result<Option<SqlFile>, AppError> {
    let Some(path) = pick_file(&app, "Open SQL file", "SQL files", &["sql"]).await? else {
        return Ok(None);
    };
    let text = read_text(&path, 8 * 1024 * 1024).await?;
    Ok(Some(SqlFile {
        name: filename(&path),
        text: text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned(),
    }))
}

fn filename(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("console.sql")
        .to_owned()
}

#[tauri::command]
pub(crate) async fn save_sql_file(
    app: AppHandle,
    name: String,
    text: String,
) -> Result<Option<String>, AppError> {
    if text.len() > 8 * 1024 * 1024 {
        return Err(file_error("SQL files must be at most 8 MiB."));
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Save SQL file")
        .set_file_name(filename(std::path::Path::new(&name)))
        .add_filter("SQL files", &["sql"])
        .save_file(move |chosen| {
            let _ = send.send(chosen);
        });
    let Some(chosen) = receive
        .await
        .map_err(|_| file_error("The file picker closed unexpectedly."))?
    else {
        return Ok(None);
    };
    let path = chosen
        .into_path()
        .map_err(|_| file_error("Choose a local file."))?;
    let name = filename(&path);
    tokio::task::spawn_blocking(move || write_sql_file(&path, &text))
        .await
        .map_err(|_| file_error("Rowquill could not save the selected file."))?
        .map_err(|_| file_error("Rowquill could not save the selected file."))?;
    Ok(Some(name))
}

fn write_sql_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(text.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn open_session(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    profiles: State<'_, Arc<Profiles>>,
    connection_id: String,
) -> Result<String, AppError> {
    let profile = profiles.get(&connection_id)?;
    let password = profiles.password(&connection_id)?;
    sessions
        .open(
            window.label(),
            &profile,
            password.as_deref().map(String::as_str),
        )
        .await
}

#[tauri::command]
pub(crate) fn close_session(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
) -> Result<(), AppError> {
    sessions.close(window.label(), &session_id)
}

#[tauri::command]
pub(crate) async fn start_query(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
    run_id: String,
    sql: String,
    channel: Channel<QueryEvent>,
) -> Result<(), AppError> {
    sessions.inner().start(
        window.label(),
        &session_id,
        run_id,
        sql,
        Box::new(move |event| channel.send(event).is_ok()),
    )
}

#[tauri::command]
pub(crate) fn ack_rows(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    run_id: String,
    batch_seq: u32,
) {
    sessions.ack(window.label(), &run_id, batch_seq);
}

#[tauri::command]
pub(crate) fn cancel_query(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    run_id: String,
) -> Result<(), AppError> {
    sessions.cancel(window.label(), &run_id)
}
