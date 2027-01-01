use crate::catalog::{Catalog, CatalogPage, ObjectRef};
use crate::export::{self, ExportReport, ExportSpec, ResultCache};
use crate::postgres::{
    edits::{EditBatch, EditReport},
    table::{TableBrowseRequest, TablePage},
};
use crate::sql_assist::{self, CompletionItem, CompletionRequest};
use crate::sql_parameters::{self, ParameterValues};
use crate::sql_span::{self, StatementSpan, TextSelection};
use crate::workspace::{
    HistoryPage, NewPlan, PlanSummary, ProductivitySettings, SavedPlan, Workspace,
    WorkspaceSnapshot,
};
use crate::{
    driver,
    error::AppError,
    postgres::connection,
    profiles::{ConnectionProfile, CredentialChange, Engine, Profiles},
};
use crate::{
    postgres::explain::{ExplainMode, ExplainPlan},
    query::{QueryEvent, QueryMode},
    session::{Sessions, TransactionAction, TransactionReport},
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tauri::{AppHandle, State};
use tauri::{WebviewWindow, ipc::Channel};
use tauri_plugin_dialog::DialogExt;
use zeroize::Zeroizing;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppInfo {
    name: &'static str,
    version: &'static str,
    credential_storage: &'static str,
}

#[tauri::command]
pub(crate) fn app_info() -> AppInfo {
    AppInfo {
        name: "RowQuill",
        version: env!("CARGO_PKG_VERSION"),
        credential_storage: if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "keychain"
        } else {
            "session"
        },
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum CredentialInput {
    Keep,
    Forget,
    Set { password: String, remember: bool },
}

impl From<CredentialInput> for CredentialChange {
    fn from(input: CredentialInput) -> Self {
        match input {
            CredentialInput::Keep => Self::Keep,
            CredentialInput::Forget => Self::Forget,
            CredentialInput::Set { password, remember } => Self::Set {
                password: Zeroizing::new(password),
                remember: remember && cfg!(any(windows, target_os = "macos")),
            },
        }
    }
}

pub(crate) fn credentials<'a>(
    password: &'a Option<Zeroizing<String>>,
    ssh: &'a Option<Zeroizing<String>>,
    reuse_tunnel: bool,
) -> connection::ConnectCredentials<'a> {
    connection::ConnectCredentials {
        database: password.as_deref().map(String::as_str),
        ssh: ssh.as_deref().map(String::as_str),
        reuse_tunnel,
    }
}

#[tauri::command]
pub(crate) fn list_profiles(
    profiles: State<'_, Arc<Profiles>>,
) -> Result<Vec<ConnectionProfile>, AppError> {
    profiles.list()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaveProfileRequest {
    profile: ConnectionProfile,
    credential: CredentialInput,
    ssh_credential: Option<CredentialInput>,
    entra_receipt: Option<uuid::Uuid>,
}

#[tauri::command]
pub(crate) fn save_profile(
    window: WebviewWindow,
    entra: State<'_, crate::ipc_entra::EntraJobs>,
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    request: SaveProfileRequest,
) -> Result<ConnectionProfile, AppError> {
    let SaveProfileRequest {
        profile,
        credential,
        ssh_credential,
        entra_receipt,
    } = request;
    let saved = entra.save(window.label(), entra_receipt, |login| {
        profiles.save_with_entra(
            profile,
            credential.into(),
            ssh_credential.unwrap_or(CredentialInput::Keep).into(),
            login,
        )
    })?;
    catalog.clear(&saved.id);
    Ok(saved)
}

#[tauri::command]
pub(crate) async fn list_children(
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    parent: ObjectRef,
    refresh: bool,
) -> Result<CatalogPage, AppError> {
    let profile = profiles.get(&parent.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    catalog
        .list_children_with_credentials(
            &profile,
            credentials(&password, &ssh, true),
            parent,
            refresh,
        )
        .await
}

#[tauri::command]
pub(crate) fn search_objects(
    catalog: State<'_, Catalog>,
    connection_ids: Vec<String>,
    query: String,
) -> Vec<ObjectRef> {
    catalog.search(&connection_ids, &query)
}

#[tauri::command]
pub(crate) fn catalog_revision(catalog: State<'_, Catalog>) -> u64 {
    catalog.revision()
}

#[tauri::command]
pub(crate) fn grid_preferences(
    workspace: State<'_, Workspace>,
) -> Result<crate::favorites::GridPreferences, AppError> {
    workspace.grid_preferences()
}

#[tauri::command]
pub(crate) fn change_favorite(
    workspace: State<'_, Workspace>,
    profiles: State<'_, Arc<Profiles>>,
    object: ObjectRef,
    action: crate::favorites::FavoriteAction,
    expected: ConnectionProfile,
) -> Result<crate::favorites::GridPreferences, AppError> {
    profiles.with_current_profile(
        &expected,
        &object.connection_id,
        &object.database,
        |engine| workspace.change_favorite(engine, &object, action),
    )
}

#[tauri::command]
pub(crate) fn save_grid_pins(
    workspace: State<'_, Workspace>,
    profiles: State<'_, Arc<Profiles>>,
    pins: crate::favorites::GridPins,
    expected: ConnectionProfile,
) -> Result<crate::favorites::GridPreferences, AppError> {
    profiles.with_current_profile(
        &expected,
        &pins.object.connection_id,
        &pins.object.database,
        |engine| workspace.save_grid_pins(engine, &pins),
    )
}

#[tauri::command]
pub(crate) async fn complete_sql(
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    request: CompletionRequest,
    engine: Option<Engine>,
) -> Result<Vec<CompletionItem>, AppError> {
    if request.catalog_generation != catalog.revision() {
        return Ok(Vec::new());
    }
    if request.connection_id.is_empty() {
        return sql_assist::complete_for_engine(&request, &[], engine.unwrap_or_default());
    }
    let profile = profiles.get(&request.connection_id)?;
    let mut relations = catalog.relations(&request.connection_id);
    let references = sql_assist::relation_references_for_engine(&request, profile.engine)?;
    if !references.is_empty() {
        let revision = request.catalog_generation;
        let resolved = sql_columns(&profiles, &catalog, &profile, revision, references, true)
            .await
            .into_iter()
            .map(|item| item.relation)
            .collect::<Vec<_>>();
        relations.retain(|existing| {
            !resolved.iter().any(|relation| {
                relation.schema == existing.schema && relation.name == existing.name
            })
        });
        relations.splice(0..0, resolved);
    }
    if request.catalog_generation != catalog.revision() {
        return Ok(Vec::new());
    }
    sql_assist::complete_for_engine(&request, &relations, profile.engine)
}

/// `revision` must be read before `profile`, so that an edit in between is not cached.
/// Inspection reports unknown columns, so it passes `use_cache: false`.
async fn sql_columns(
    profiles: &Profiles,
    catalog: &Catalog,
    profile: &ConnectionProfile,
    revision: u64,
    mut references: std::collections::BTreeSet<(Option<String>, String)>,
    use_cache: bool,
) -> Vec<sql_assist::ResolvedColumns> {
    let now = std::time::Instant::now();
    let mut columns = Vec::new();
    if use_cache {
        columns = catalog.cached_columns(&profile.id, &mut references, now);
    } else {
        // A table that the load no longer finds must not stay cached.
        catalog.drop_columns(&profile.id, &references);
    }
    if !references.is_empty()
        && let (Ok(password), Ok(ssh)) = (
            profiles.database_secret_for(profile).await,
            profiles.ssh_password_for(profile),
        )
    {
        let loaded = sql_assist::load_catalog_columns(
            profile,
            credentials(&password, &ssh, true),
            references,
        )
        .await;
        catalog.remember_columns(&profile.id, revision, &loaded, now);
        columns.extend(loaded);
        // Completion takes the first name match, so keep the order of an uncached load.
        columns.sort_by(|a, b| {
            (&a.requested_schema, &a.relation.name).cmp(&(&b.requested_schema, &b.relation.name))
        });
    }
    columns
}

#[tauri::command]
pub(crate) async fn inspect_sql(
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    text: String,
    cursor_utf16: u32,
    engine: Engine,
    connection_id: Option<String>,
) -> Result<crate::sql_ide::Inspection, AppError> {
    let revision = catalog.revision();
    let profile = connection_id.map(|id| profiles.get(&id)).transpose()?;
    let engine = profile.as_ref().map_or(engine, |profile| profile.engine);
    let relations =
        if let Some(profile) = profile.filter(|profile| profile.engine == Engine::Postgres) {
            let references = crate::sql_ide::relation_references(&text, cursor_utf16, engine)?;
            if references.is_empty() {
                Vec::new()
            } else {
                sql_columns(&profiles, &catalog, &profile, revision, references, false).await
            }
        } else {
            Vec::new()
        };
    crate::sql_ide::inspect(&text, cursor_utf16, engine, &relations)
}

#[tauri::command]
pub(crate) fn rename_sql_symbol(
    text: String,
    cursor_utf16: u32,
    new_name: String,
) -> Result<crate::sql_ide::Rename, AppError> {
    crate::sql_ide::rename(&text, cursor_utf16, &new_name)
}

#[tauri::command]
pub(crate) fn format_sql(sql: String) -> Result<String, AppError> {
    sql_assist::format_sql(&sql)
}

#[tauri::command]
pub(crate) async fn get_object_details(
    profiles: State<'_, Arc<Profiles>>,
    object: ObjectRef,
) -> Result<crate::postgres::details::ObjectDetails, AppError> {
    let profile = profiles.get(&object.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    tokio::time::timeout(
        std::time::Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 12),
        driver::details(&profile, credentials(&password, &ssh, true), &object),
    )
    .await
    .map_err(|_| {
        AppError::new(
            "object_timeout",
            "Loading the object definition timed out.",
            true,
        )
    })?
}

#[tauri::command]
pub(crate) fn preview_object(
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    object: ObjectRef,
) -> Result<String, AppError> {
    catalog.preview_sql(&profiles.get(&object.connection_id)?, &object)
}

#[tauri::command]
pub(crate) async fn browse_table(
    profiles: State<'_, Arc<Profiles>>,
    request: TableBrowseRequest,
    reference: Option<bool>,
) -> Result<TablePage, AppError> {
    let profile = profiles.get(&request.object.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    tokio::time::timeout(
        std::time::Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 20),
        driver::browse_page(
            &profile,
            credentials(&password, &ssh, true),
            &request,
            reference.unwrap_or_default(),
        ),
    )
    .await
    .map_err(|_| AppError::new("table_timeout", "Browsing this table timed out.", true))?
}

#[tauri::command]
pub(crate) async fn apply_table_edits(
    profiles: State<'_, Arc<Profiles>>,
    request: EditBatch,
) -> Result<EditReport, AppError> {
    let profile = profiles.get(&request.table.object.connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    driver::apply_edits(&profile, credentials(&password, &ssh, true), &request).await
}

#[tauri::command]
pub(crate) async fn test_connection(
    profiles: State<'_, Arc<Profiles>>,
    profile: ConnectionProfile,
    password: Option<String>,
    ssh_password: Option<String>,
) -> Result<connection::ConnectionTest, AppError> {
    profile.validate()?;
    if profile.entra.is_some() && password.is_some() {
        return Err(AppError::new(
            "entra_password",
            "Use Microsoft Entra sign-in for this connection.",
            false,
        ));
    }
    let password = match password {
        Some(password) => Some(Zeroizing::new(password)),
        None => profiles.database_secret_for(&profile).await?,
    };
    let ssh = if profile.ssh.is_some() {
        match ssh_password {
            Some(password) => Some(Zeroizing::new(password)),
            None => profiles.ssh_password_for(&profile)?,
        }
    } else {
        None
    };
    driver::test(&profile, credentials(&password, &ssh, false)).await
}

fn file_error(message: &'static str) -> AppError {
    AppError::new("file", message, true)
}

pub(crate) async fn pick_file(
    app: &AppHandle,
    title: &str,
    filter: &str,
    extensions: &[&str],
) -> Result<Option<PathBuf>, AppError> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let picker = app.dialog().file().set_title(title);
    let picker = if extensions.is_empty() {
        picker
    } else {
        picker.add_filter(filter, extensions)
    };
    picker.pick_file(move |chosen| {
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
        .map_err(|_| file_error("RowQuill could not read the selected file."))?;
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
pub(crate) async fn choose_sqlite_file(app: AppHandle) -> Result<Option<String>, AppError> {
    pick_file(
        &app,
        "Choose SQLite file",
        "SQLite databases",
        &["sqlite", "sqlite3", "db", "db3"],
    )
    .await?
    .map(|path| {
        path.into_os_string()
            .into_string()
            .map_err(|_| file_error("The selected file path is not valid Unicode."))
    })
    .transpose()
}

#[tauri::command]
pub(crate) async fn choose_ssh_file(
    app: AppHandle,
    private_key: bool,
) -> Result<Option<String>, AppError> {
    let title = if private_key {
        "Choose SSH private key"
    } else {
        "Choose SSH known_hosts file"
    };
    Ok(pick_file(&app, title, "", &[])
        .await?
        .map(|path| path.to_string_lossy().into_owned()))
}

#[tauri::command]
pub(crate) async fn resolve_statement(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    text: String,
    selection: TextSelection,
    engine: Option<Engine>,
    session_id: Option<String>,
) -> Result<StatementSpan, AppError> {
    if let Some(id) = session_id {
        return sessions
            .resolve_statement(window.label(), &id, &text, selection)
            .await;
    }
    sql_span::resolve_for_engine(&text, selection, engine.unwrap_or_default())
}

#[tauri::command]
pub(crate) fn query_parameter_names(sql: String, engine: Engine) -> Result<Vec<String>, AppError> {
    sql_parameters::names(&sql, engine)
}

#[derive(Serialize)]
pub(crate) struct SqlFile {
    name: String,
    text: String,
    path: String,
}

#[tauri::command]
pub(crate) async fn open_sql_file(app: AppHandle) -> Result<Option<SqlFile>, AppError> {
    let Some(path) = pick_file(&app, "Open SQL file", "SQL files", &["sql"]).await? else {
        return Ok(None);
    };
    read_sql_document(&path).await.map(Some)
}

pub(crate) async fn read_sql_document(path: &std::path::Path) -> Result<SqlFile, AppError> {
    let text = read_text(path, 8 * 1024 * 1024).await?;
    Ok(SqlFile {
        name: filename(path),
        text: text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned(),
        path: path.to_string_lossy().into_owned(),
    })
}

fn filename(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("console.sql")
        .to_owned()
}

#[derive(Serialize)]
pub(crate) struct SavedSqlFile {
    name: String,
    path: String,
}

#[tauri::command]
pub(crate) async fn save_sql_file(
    app: AppHandle,
    name: String,
    text: String,
) -> Result<Option<SavedSqlFile>, AppError> {
    if text.len() > 8 * 1024 * 1024 {
        return Err(file_error("SQL files must be at most 8 MiB."));
    }
    let name = filename(std::path::Path::new(&name));
    save_text_file(app, "Save SQL file", &name, "SQL files", "sql", text).await
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ResultTextFormat {
    Insert,
    Json,
    Markdown,
}

#[tauri::command]
pub(crate) async fn export_result_text(
    app: AppHandle,
    format: ResultTextFormat,
    text: String,
) -> Result<bool, AppError> {
    if text.len() > 128 * 1024 * 1024 {
        return Err(file_error(
            "This export is larger than 128 MiB. Filter the rows and try again.",
        ));
    }
    let (name, label, extension) = match format {
        ResultTextFormat::Insert => ("query-results.sql", "SQL files", "sql"),
        ResultTextFormat::Json => ("query-results.json", "JSON files", "json"),
        ResultTextFormat::Markdown => ("query-results.md", "Markdown files", "md"),
    };
    save_text_file(app, "Export results", name, label, extension, text)
        .await
        .map(|saved| saved.is_some())
}

async fn save_text_file(
    app: AppHandle,
    title: &str,
    name: &str,
    label: &str,
    extension: &str,
    text: String,
) -> Result<Option<SavedSqlFile>, AppError> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .set_file_name(name)
        .add_filter(label, &[extension])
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
    let display_path = path.to_string_lossy().into_owned();
    tokio::task::spawn_blocking(move || write_text_file(&path, &text))
        .await
        .map_err(|_| file_error("RowQuill could not save the selected file."))?
        .map_err(|_| file_error("RowQuill could not save the selected file."))?;
    Ok(Some(SavedSqlFile {
        name,
        path: display_path,
    }))
}

fn write_text_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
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
    preview: Option<bool>,
    read_only: Option<bool>,
) -> Result<String, AppError> {
    let owner = window.label();
    let generation = sessions.owner_generation(owner);
    let profile = profiles.get(&connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    sessions
        .open_for_generation(
            owner,
            generation,
            &profile,
            credentials(&password, &ssh, true),
            preview.unwrap_or_default() || read_only.unwrap_or_default(),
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
pub(crate) fn session_alive(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
) -> bool {
    sessions.alive(window.label(), &session_id)
}

#[tauri::command]
pub(crate) async fn transaction_status(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
) -> Result<crate::query::SessionStatus, AppError> {
    Ok(sessions
        .transaction_status(window.label(), &session_id)
        .await)
}

#[tauri::command]
pub(crate) async fn start_query(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    results: State<'_, Arc<ResultCache>>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    request: QueryStart,
    channel: Channel<QueryEvent>,
) -> Result<(), AppError> {
    let QueryStart {
        session_id,
        run_id,
        tab_id,
        sql,
        mode,
        danger_confirmed,
        parameters,
    } = request;
    if uuid::Uuid::parse_str(&tab_id).is_err()
        || uuid::Uuid::parse_str(&run_id).is_err()
        || sql.len() > 8 * 1024 * 1024
    {
        return Err(AppError::new(
            "invalid_run",
            "The console ID, run ID or SQL size is invalid.",
            false,
        ));
    }
    let owner = window.label().to_owned();
    let profile = profiles.get(&sessions.profile_id(&owner, &session_id)?)?;
    let history_sql = profile.save_history.then(|| sql.clone());
    let (sql, parameter_offsets) = sql_parameters::bind(profile.engine, sql, parameters)?;
    crate::console_safety::require_production_confirmation(
        profile.engine,
        profile.environment,
        &sql,
        danger_confirmed || sessions.read_only(&owner, &session_id)?,
    )?;
    let cache = results.inner().clone();
    cache.begin(&owner, &tab_id, &run_id);
    let (event_owner, event_tab, event_run, event_cache) =
        (owner.clone(), tab_id.clone(), run_id.clone(), cache.clone());
    let started = sessions.inner().start_mode(
        window.label(),
        &session_id,
        run_id.clone(),
        sql,
        mode,
        Box::new(move |mut event| {
            if let QueryEvent::Finished {
                error: Some(error), ..
            } = &mut event
            {
                error.sql_position = error
                    .sql_position
                    .map(|offset| parameter_offsets.original(offset));
            }
            event_cache.observe(&event_owner, &event_tab, &event_run, &event);
            if channel.send(event).is_ok() {
                true
            } else {
                event_cache.forget(&event_owner, &event_tab, Some(&event_run));
                false
            }
        }),
    );
    if started.is_err() {
        cache.forget(&owner, &tab_id, Some(&run_id));
    } else if let Some(sql) = history_sql
        && workspace.record(&profile, &sql).is_err()
    {
        eprintln!("RowQuill could not write query history.");
    }
    started
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryStart {
    session_id: String,
    run_id: String,
    tab_id: String,
    sql: String,
    #[serde(default)]
    mode: QueryMode,
    #[serde(default)]
    danger_confirmed: bool,
    parameters: Option<ParameterValues>,
}

#[tauri::command]
pub(crate) async fn production_query_risks(
    profiles: State<'_, Arc<Profiles>>,
    connection_id: String,
    sql: String,
    parameters: Option<ParameterValues>,
) -> Result<Vec<crate::console_safety::Risk>, AppError> {
    if sql.len() > 8 * 1024 * 1024 {
        return Err(AppError::new(
            "invalid_run",
            "The run ID or SQL size is invalid.",
            false,
        ));
    }
    let profile = profiles.get(&connection_id)?;
    Ok(
        if profile.environment == crate::profiles::Environment::Production {
            let (sql, _) = sql_parameters::bind(profile.engine, sql, parameters)?;
            crate::console_safety::risks(profile.engine, &sql)
        } else {
            Vec::new()
        },
    )
}

#[tauri::command]
pub(crate) async fn transaction_action(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
    action: TransactionAction,
    confirm_unknown: bool,
) -> Result<TransactionReport, AppError> {
    sessions
        .transaction_action(window.label(), &session_id, action, confirm_unknown)
        .await
}

#[tauri::command]
pub(crate) async fn explain_query(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    profiles: State<'_, Arc<Profiles>>,
    request: ExplainStart,
) -> Result<ExplainPlan, AppError> {
    let ExplainStart {
        session_id,
        sql,
        mode,
        analyze_confirmed,
        danger_confirmed,
        parameters,
    } = request;
    if sql.len() > 8 * 1024 * 1024 {
        return Err(AppError::new(
            "explain_sql",
            "The SQL statement exceeds 8 MiB.",
            false,
        ));
    }
    let owner = window.label();
    let sql = if parameters.is_some() || mode == ExplainMode::Analyze {
        let profile = profiles.get(&sessions.profile_id(owner, &session_id)?)?;
        let (sql, _) = sql_parameters::bind(profile.engine, sql, parameters)?;
        if mode == ExplainMode::Analyze {
            crate::console_safety::require_production_confirmation(
                profile.engine,
                profile.environment,
                &sql,
                danger_confirmed || sessions.read_only(owner, &session_id)?,
            )?;
        }
        sql
    } else {
        sql
    };
    sessions
        .explain(window.label(), &session_id, &sql, mode, analyze_confirmed)
        .await
}

#[tauri::command]
pub(crate) fn cancel_explain(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
) -> Result<(), AppError> {
    sessions.cancel_explain(window.label(), &session_id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExplainStart {
    session_id: String,
    sql: String,
    mode: ExplainMode,
    analyze_confirmed: bool,
    #[serde(default)]
    danger_confirmed: bool,
    parameters: Option<ParameterValues>,
}

#[tauri::command]
pub(crate) fn save_workspace(
    workspace: State<'_, Workspace>,
    snapshot: WorkspaceSnapshot,
) -> Result<(), AppError> {
    workspace.save(&snapshot)
}

#[tauri::command]
pub(crate) fn restore_workspace(
    workspace: State<'_, Workspace>,
) -> Result<Option<WorkspaceSnapshot>, AppError> {
    workspace.restore()
}

#[tauri::command]
pub(crate) fn productivity_settings(
    workspace: State<'_, Workspace>,
) -> Result<ProductivitySettings, AppError> {
    workspace.productivity()
}

#[tauri::command]
pub(crate) fn save_productivity_settings(
    workspace: State<'_, Workspace>,
    settings: ProductivitySettings,
) -> Result<(), AppError> {
    workspace.save_productivity(&settings)
}

#[tauri::command]
pub(crate) fn save_plan(workspace: State<'_, Workspace>, plan: NewPlan) -> Result<i64, AppError> {
    workspace.save_plan(&plan)
}

#[tauri::command]
pub(crate) fn list_plans(
    workspace: State<'_, Workspace>,
    connection_id: String,
    engine: Engine,
) -> Result<Vec<PlanSummary>, AppError> {
    workspace.plans(&connection_id, engine)
}

#[tauri::command]
pub(crate) fn load_plan(workspace: State<'_, Workspace>, id: i64) -> Result<SavedPlan, AppError> {
    workspace.plan(id)
}

#[tauri::command]
pub(crate) fn delete_plan(workspace: State<'_, Workspace>, id: i64) -> Result<(), AppError> {
    workspace.delete_plan(id)
}

#[tauri::command]
pub(crate) fn list_history(
    workspace: State<'_, Workspace>,
    connection_id: Option<String>,
    cursor: Option<i64>,
    query: String,
) -> Result<HistoryPage, AppError> {
    workspace.history(connection_id.as_deref(), cursor, &query)
}

#[tauri::command]
pub(crate) fn clear_history(
    workspace: State<'_, Workspace>,
    connection_id: Option<String>,
) -> Result<(), AppError> {
    workspace.clear_history(connection_id.as_deref())
}

#[tauri::command]
pub(crate) fn release_result(
    window: WebviewWindow,
    results: State<'_, Arc<ResultCache>>,
    tab_id: String,
) {
    results.forget(window.label(), &tab_id, None);
}

#[tauri::command]
pub(crate) async fn export_result_csv(
    app: AppHandle,
    window: WebviewWindow,
    results: State<'_, Arc<ResultCache>>,
    spec: ExportSpec,
) -> Result<Option<ExportReport>, AppError> {
    let data = results.snapshot(window.label(), &spec)?;
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Export query results")
        .set_file_name("query-results.csv")
        .add_filter("CSV file", &["csv"])
        .save_file(move |selected| {
            let _ = send.send(selected);
        });
    let Some(selected) = receive
        .await
        .map_err(|_| file_error("The CSV file picker closed unexpectedly."))?
    else {
        return Ok(None);
    };
    let path = selected
        .into_path()
        .map_err(|_| file_error("Choose a local CSV file."))?;
    tokio::task::spawn_blocking(move || export::export_csv(&data, &spec, Some(&path)))
        .await
        .map_err(|_| file_error("Could not write the CSV."))?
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
