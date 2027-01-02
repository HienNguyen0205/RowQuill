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
    HistoryCursor, HistoryFilter, HistoryPage, NewPlan, PlanSummary, ProductivitySettings,
    SavedPlan, Workspace, WorkspaceSnapshot,
};
use crate::xlsx::{self, WorkbookProgress, WorkbookSpec};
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
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Emitter, State};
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
    target_confirmation: Option<String>,
}

#[tauri::command]
pub(crate) fn save_profile(
    window: WebviewWindow,
    entra: State<'_, crate::ipc_entra::EntraJobs>,
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    safety: State<'_, crate::write_policy::Safety>,
    results: State<'_, Arc<ResultCache>>,
    request: SaveProfileRequest,
) -> Result<ConnectionProfile, AppError> {
    let SaveProfileRequest {
        profile,
        credential,
        ssh_credential,
        entra_receipt,
        target_confirmation,
    } = request;
    use crate::profiles::Environment::Production;
    let previous = profiles
        .list()?
        .into_iter()
        .find(|entry| entry.id == profile.id);
    if previous.as_ref().map(|entry| entry.environment) != Some(profile.environment)
        && (profile.environment == Production
            || previous
                .as_ref()
                .is_some_and(|entry| entry.environment == Production))
        && target_confirmation.as_deref()
            != Some(
                previous
                    .as_ref()
                    .map_or(profile.label.as_str(), |old| old.label.as_str()),
            )
    {
        return Err(crate::write_policy::confirmation_required());
    }
    let changes_target = previous.as_ref().is_some_and(|old| {
        old.environment != profile.environment
            || old.engine != profile.engine
            || old.database != profile.database
            || old.host != profile.host
            || old.port != profile.port
            || old.user != profile.user
            || old.ssh != profile.ssh
            || old.tls != profile.tls
            || old.sqlite_path != profile.sqlite_path
            || old.sqlite_read_only != profile.sqlite_read_only
            || old.entra != profile.entra
    });
    if changes_target {
        safety.invalidate(&profile.id);
    }
    let saved = entra.save(window.label(), entra_receipt, |login| {
        profiles.save_with_entra(
            profile,
            credential.into(),
            ssh_credential.unwrap_or(CredentialInput::Keep).into(),
            login,
        )
    })?;
    catalog.clear(&saved.id);
    if changes_target {
        // A lease or review taken while the profile was being written names the old target.
        safety.invalidate(&saved.id);
        results.invalidate_masking(&saved.id);
        let _ = window.emit("safety-data-invalidated", &saved.id);
    }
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
pub(crate) fn view_rules(
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    scope: crate::view_rules::ViewRuleScope,
    change: Option<crate::view_rules::ViewRules>,
) -> Result<crate::view_rules::ViewRules, AppError> {
    let profile = profiles.get(&scope.profile_id)?;
    profiles.with_current_profile(&profile, &profile.id, &profile.database, |_| {
        crate::view_rules::access(&workspace, scope, change)
    })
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
    if engine.is_some_and(|engine| engine != profile.engine) {
        return Ok(Vec::new());
    }
    let mut relations = catalog.relations(&request.connection_id);
    let references = sql_assist::relation_references_for_engine(&request, profile.engine)?;
    let join_scope = crate::join_completion::join_scope(&request, profile.engine);
    let generation = request.catalog_generation;
    let (resolved, joins) = tokio::join!(
        sql_columns(&profiles, &catalog, &profile, generation, references, true),
        async {
            let Some(scope) = join_scope else {
                return Vec::new();
            };
            let Some(metadata) =
                editor_metadata(&profiles, &profile, scope.references(), false).await
            else {
                return Vec::new();
            };
            crate::join_completion::candidates_with(&request, profile.engine, |source| {
                metadata.get(&source.reference()?).map(|item| &item.shape)
            })
        }
    );
    if !resolved.is_empty() {
        let resolved = resolved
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
    let mut items = joins;
    let available = 150 - items.len();
    items.extend(
        sql_assist::complete_for_engine(&request, &relations, profile.engine)?
            .into_iter()
            .take(available),
    );
    Ok(items)
}

async fn editor_metadata(
    profiles: &Profiles,
    profile: &ConnectionProfile,
    references: std::collections::BTreeSet<crate::join_completion::RelationReference>,
    documentation: bool,
) -> Option<crate::editor_catalog::EditorCatalog> {
    if references.is_empty() {
        return Some(Default::default());
    }
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        let password = profiles.database_secret_for(profile).await.ok()?;
        let ssh = profiles.ssh_password_for(profile).ok()?;
        crate::editor_catalog::load(
            profile,
            credentials(&password, &ssh, true),
            references,
            documentation,
        )
        .await
        .ok()
    })
    .await
    .ok()
    .flatten()
}

type ActiveHovers = std::collections::HashMap<String, (String, futures_util::future::AbortHandle)>;

#[derive(Default)]
pub(crate) struct HoverRequests(std::sync::Mutex<ActiveHovers>);

impl HoverRequests {
    fn begin(&self, owner: &str, id: String) -> futures_util::future::AbortRegistration {
        let (handle, registration) = futures_util::future::AbortHandle::new_pair();
        let mut active = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((_, previous)) = active.insert(owner.into(), (id, handle)) {
            previous.abort();
        }
        registration
    }

    fn cancel(&self, owner: &str, id: &str) {
        let mut active = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if active.get(owner).is_some_and(|(current, _)| current == id)
            && let Some((_, handle)) = active.remove(owner)
        {
            handle.abort();
        }
    }
}

#[tauri::command]
pub(crate) async fn describe_sql_symbol(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    hovers: State<'_, HoverRequests>,
    request_id: String,
    request: CompletionRequest,
    engine: Engine,
) -> Result<Option<crate::hover::HoverInfo>, AppError> {
    if request.connection_id.is_empty() || request.catalog_generation != catalog.revision() {
        return Ok(None);
    }
    let profile = profiles.get(&request.connection_id)?;
    if profile.engine != engine {
        return Ok(None);
    }
    let registration = hovers.begin(window.label(), request_id.clone());
    let result = futures_util::future::Abortable::new(
        async {
            let context = crate::hover::hover_context(&request, engine)?;
            match editor_metadata(&profiles, &profile, context.references(), true).await {
                Some(catalog) => context.describe(|source| {
                    catalog
                        .get(&source.reference()?)
                        .map(|item| (&item.shape, Some(&item.doc)))
                }),
                None => Some(context.unavailable()),
            }
        },
        registration,
    )
    .await;
    hovers.cancel(window.label(), &request_id);
    if request.catalog_generation != catalog.revision()
        || !profiles
            .get(&request.connection_id)
            .is_ok_and(|current| current == profile)
    {
        return Ok(None);
    }
    Ok(result.ok().flatten())
}

#[tauri::command]
pub(crate) fn cancel_sql_hover(
    window: WebviewWindow,
    hovers: State<'_, HoverRequests>,
    request_id: String,
) {
    hovers.cancel(window.label(), &request_id);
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
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) async fn inspect_sql(
    profiles: State<'_, Arc<Profiles>>,
    catalog: State<'_, Catalog>,
    text: String,
    cursor_utf16: u32,
    engine: Engine,
    connection_id: Option<String>,
    document: Option<bool>,
    catalog_generation: Option<u64>,
) -> Result<crate::sql_ide::Inspection, AppError> {
    let revision = catalog.revision();
    let stale = || {
        AppError::new(
            "stale_catalog",
            "The database catalog changed. Analyze the SQL again.",
            true,
        )
    };
    if catalog_generation.is_some_and(|generation| generation != revision) {
        return Err(stale());
    }
    let profile = connection_id.map(|id| profiles.get(&id)).transpose()?;
    let engine = profile.as_ref().map_or(engine, |profile| profile.engine);
    let document = document.unwrap_or(false);
    let relations =
        if let Some(profile) = profile.filter(|profile| profile.engine == Engine::Postgres) {
            let references = if document {
                crate::sql_ide::document_references(&text, engine)?
            } else {
                crate::sql_ide::relation_references(&text, cursor_utf16, engine)?
            };
            if references.is_empty() {
                Vec::new()
            } else {
                sql_columns(&profiles, &catalog, &profile, revision, references, false).await
            }
        } else {
            Vec::new()
        };
    if revision != catalog.revision() {
        return Err(stale());
    }
    if document {
        crate::sql_ide::inspect_document(&text, engine, &relations)
    } else {
        crate::sql_ide::inspect(&text, cursor_utf16, engine, &relations)
    }
}

#[tauri::command]
pub(crate) async fn sql_outline(
    text: String,
    engine: Engine,
) -> Result<Vec<crate::outline::OutlineEntry>, AppError> {
    tokio::task::spawn_blocking(move || crate::outline::outline(engine, &text))
        .await
        .map_err(|_| AppError::new("sql_outline", "Could not outline the SQL document.", false))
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
    workspace: State<'_, Workspace>,
    request: TableBrowseRequest,
    reference: Option<bool>,
) -> Result<TablePage, AppError> {
    let profile = profiles.get(&request.object.connection_id)?;
    let masking = workspace.masking_lease(&profile.id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let page = tokio::time::timeout(
        std::time::Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 20),
        driver::browse_page(
            &profile,
            credentials(&password, &ssh, true),
            &request,
            reference.unwrap_or_default(),
        ),
    )
    .await;
    let _guard = masking.guard()?;
    let mut page = page
        .map_err(|_| AppError::new("table_timeout", "Browsing this table timed out.", true))?
        .map_err(|error| masking.sanitize_error(error))?;
    masking.project_table(&mut page, &request)?;
    Ok(page)
}

#[tauri::command]
pub(crate) async fn apply_table_edits(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
    request: EditBatch,
) -> Result<EditReport, AppError> {
    let profile = profiles.get(&request.table.object.connection_id)?;
    let masking = workspace.masking_lease(&profile.id)?;
    masking.ensure_unmasked("Grid editing is unavailable while data masking is enabled.")?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    use crate::audit::{Operation, Outcome};
    let permit = match crate::ipc_safety::permit(
        &safety,
        profiles.inner().clone(),
        window.label(),
        &profile,
        None,
        Operation::Grid,
    )
    .and_then(|permit| permit.begin(Operation::Grid))
    {
        Ok(permit) => permit,
        Err(error) => return Ok(EditReport::failed(None, error)),
    };
    let report = driver::apply_edits_guarded(
        &profile,
        credentials(&password, &ssh, true),
        &request,
        Some(&permit),
    )
    .await;
    let (outcome, rows) = match report.as_ref().map(|report| &report.status) {
        Ok(crate::postgres::edits::EditStatus::Committed) => {
            (Outcome::Succeeded, Some(request.operations.len() as u64))
        }
        Ok(crate::postgres::edits::EditStatus::Unknown) => (Outcome::Unknown, None),
        _ => (Outcome::Failed, None),
    };
    crate::ipc_safety::finish(&window, &permit, outcome, rows);
    masking.check()?;
    report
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

#[tauri::command]
pub(crate) fn parameter_presets(
    workspace: State<'_, Workspace>,
    profiles: State<'_, Arc<Profiles>>,
    expected: ConnectionProfile,
    sql: String,
    change: Option<crate::presets::PresetChange>,
) -> Result<Vec<crate::presets::ParameterPreset>, AppError> {
    profiles.with_current_profile(&expected, &expected.id, &expected.database, |engine| {
        workspace.parameter_presets(&expected.id, engine, &sql, change)
    })
}

#[tauri::command]
pub(crate) fn query_templates(
    workspace: State<'_, Workspace>,
    change: Option<crate::templates::TemplateChange>,
) -> Result<Vec<crate::templates::QueryTemplate>, AppError> {
    workspace.query_templates(change)
}

#[derive(Serialize)]
pub(crate) struct SqlFile {
    name: String,
    text: String,
    path: String,
    revision: String,
}

#[derive(Default)]
pub(crate) struct OpenedSqlFiles(Mutex<HashMap<PathBuf, PathBuf>>);

impl OpenedSqlFiles {
    async fn approve(&self, path: &Path) -> Option<PathBuf> {
        let canonical = tokio::fs::canonicalize(path).await.ok()?;
        self.0
            .lock()
            .ok()?
            .insert(path.to_owned(), canonical.clone());
        Some(canonical)
    }
}

fn sql_file_revision(text: &str) -> String {
    let mut revision = DefaultHasher::new();
    text.hash(&mut revision);
    format!("{:016x}", revision.finish())
}

#[tauri::command]
pub(crate) async fn open_sql_file(
    app: AppHandle,
    files: State<'_, OpenedSqlFiles>,
) -> Result<Option<SqlFile>, AppError> {
    let Some(path) = pick_file(&app, "Open SQL file", "SQL files", &["sql"]).await? else {
        return Ok(None);
    };
    read_sql_document(&path, &files).await.map(Some)
}

pub(crate) async fn read_sql_document(
    path: &Path,
    files: &OpenedSqlFiles,
) -> Result<SqlFile, AppError> {
    let canonical = files
        .approve(path)
        .await
        .ok_or_else(|| file_error("RowQuill could not read the selected file."))?;
    let text = read_text(&canonical, 8 * 1024 * 1024).await?;
    Ok(SqlFile {
        name: filename(path),
        text: text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned(),
        path: path.to_string_lossy().into_owned(),
        revision: sql_file_revision(&text),
    })
}

#[tauri::command]
pub(crate) async fn sql_file_unchanged(
    files: State<'_, OpenedSqlFiles>,
    path: PathBuf,
    revision: String,
) -> Result<bool, AppError> {
    let approved = files
        .0
        .lock()
        .ok()
        .and_then(|approved| approved.get(&path).cloned());
    let Some(approved) = approved else {
        return Ok(false);
    };
    if tokio::fs::canonicalize(&path).await.ok().as_ref() != Some(&approved) {
        return Ok(false);
    }
    Ok(read_text(&approved, 8 * 1024 * 1024)
        .await
        .is_ok_and(|text| sql_file_revision(&text) == revision))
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
    revision: String,
}

#[tauri::command]
pub(crate) async fn save_sql_file(
    app: AppHandle,
    files: State<'_, OpenedSqlFiles>,
    name: String,
    text: String,
) -> Result<Option<SavedSqlFile>, AppError> {
    if text.len() > 8 * 1024 * 1024 {
        return Err(file_error("SQL files must be at most 8 MiB."));
    }
    let name = filename(std::path::Path::new(&name));
    let saved = save_text_file(app, "Save SQL file", &name, "SQL files", "sql", text, None).await?;
    if let Some(file) = &saved {
        files.approve(Path::new(&file.path)).await;
    }
    Ok(saved)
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
    window: WebviewWindow,
    workspace: State<'_, Workspace>,
    results: State<'_, Arc<ResultCache>>,
    format: ResultTextFormat,
    text: String,
    run_id: Option<String>,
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
    let masking = match run_id {
        Some(run_id) => results.lease(window.label(), &run_id)?,
        None => workspace.masking_stamp()?,
    };
    masking.check()?;
    save_text_file(
        app,
        "Export results",
        name,
        label,
        extension,
        text,
        Some(masking),
    )
    .await
    .map(|saved| saved.is_some())
}

pub(crate) async fn save_text_file(
    app: AppHandle,
    title: &str,
    name: &str,
    label: &str,
    extension: &str,
    text: String,
    masking: Option<crate::masking::MaskLease>,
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
    let revision = sql_file_revision(&text);
    tokio::task::spawn_blocking(move || write_text_file(&path, &text, masking.as_ref()))
        .await
        .map_err(|_| file_error("RowQuill could not save the selected file."))??;
    Ok(Some(SavedSqlFile {
        name,
        path: display_path,
        revision,
    }))
}

fn write_text_file(
    path: &std::path::Path,
    text: &str,
    masking: Option<&crate::masking::MaskLease>,
) -> Result<(), AppError> {
    use std::io::Write;
    let failed = |_| file_error("RowQuill could not save the selected file.");
    if let Some(masking) = masking {
        masking.check()?;
    }
    let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(failed)?;
    temporary.write_all(text.as_bytes()).map_err(failed)?;
    temporary.as_file().sync_all().map_err(failed)?;
    let _guard = masking.map(crate::masking::MaskLease::guard).transpose()?;
    temporary
        .persist(path)
        .map_err(|error| failed(error.error))?;
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) async fn open_session(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, crate::write_policy::Safety>,
    results: State<'_, Arc<ResultCache>>,
    catalog: State<'_, Catalog>,
    connection_id: String,
    preview: Option<bool>,
    read_only: Option<bool>,
) -> Result<String, AppError> {
    let owner = window.label();
    let generation = sessions.owner_generation(owner);
    let profile = profiles.get(&connection_id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let result = sessions
        .open_for_generation(
            owner,
            generation,
            &profile,
            credentials(&password, &ssh, true),
            preview.unwrap_or_default() || read_only.unwrap_or_default(),
            Some(&safety),
        )
        .await;
    if matches!(&result, Err(error) if error.code == "target_changed") {
        catalog.clear(&profile.id);
        results.invalidate_masking(&profile.id);
        let _ = window.emit("safety-data-invalidated", &profile.id);
    }
    result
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
pub(crate) async fn session_alive(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    session_id: String,
) -> Result<bool, AppError> {
    Ok(sessions.probe_alive(window.label(), &session_id).await)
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
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) async fn start_query(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    results: State<'_, Arc<ResultCache>>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
    request: QueryStart,
    channel: Channel<QueryEvent>,
) -> Result<(), AppError> {
    let QueryStart {
        session_id,
        run_id,
        tab_id,
        sql,
        mode,
        review_id,
        selection,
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
    let masking = workspace.masking_lease(&profile.id)?;
    let history = (!masking.active())
        .then(|| crate::run_history::HistoryStart::for_profile(&workspace, &profile, &sql))
        .flatten();
    let raw_sql = sql;
    let (sql, parameter_offsets) =
        sql_parameters::bind(profile.engine, raw_sql.clone(), parameters.clone())?;
    let operation = query_operation(mode);
    let write = !crate::console_safety::safe_read_or_rollback(profile.engine, &sql);
    let admission = crate::review::admit(
        &sessions,
        profiles.inner(),
        &safety,
        &profile,
        &crate::review::QueryRequest {
            owner: &owner,
            session_id: &session_id,
            tab_id: &tab_id,
            sql: &raw_sql,
            bound: &sql,
            parameters: &parameters,
            mode,
            selection: selection.map(|selection| (selection.start_utf16, selection.end_utf16)),
        },
        review_id.is_some(),
    )
    .inspect_err(|_| {
        if write {
            safety.blocked(&profile, operation);
        }
    })?;
    let cache = results.inner().clone();
    cache.begin_captured(&owner, &tab_id, &run_id, Some(masking.clone()));
    let projection = Mutex::new(crate::masking::QueryProjection::default());
    let (event_owner, event_tab, event_run, event_cache) =
        (owner.clone(), tab_id.clone(), run_id.clone(), cache.clone());
    let started = sessions.inner().start_mode_guarded(
        window.label(),
        &session_id,
        run_id.clone(),
        sql,
        mode,
        (
            Box::new(move |mut event| {
                let Ok(_guard) = masking.guard() else {
                    event_cache.forget(&event_owner, &event_tab, Some(&event_run));
                    if let QueryEvent::Finished { error, .. } = &mut event {
                        *error = Some(AppError::new(
                            "mask_policy_changed",
                            "Data masking changed. Run this operation again.",
                            true,
                        ));
                        return channel.send(event).is_ok();
                    }
                    return false;
                };
                projection
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .project(&mut event, &masking);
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
            history,
        ),
        admission.permit,
        admission.protected_read,
        review_id.as_deref().zip(admission.approval.as_ref()),
    );
    if started.is_err() {
        cache.forget(&owner, &tab_id, Some(&run_id));
        if write {
            safety.blocked(&profile, operation);
        }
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
    review_id: Option<String>,
    selection: Option<ReviewSelection>,
    parameters: Option<ParameterValues>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewSelection {
    start_utf16: u32,
    end_utf16: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrepareWrite {
    session_id: String,
    tab_id: String,
    sql: String,
    #[serde(default)]
    mode: QueryMode,
    selection: Option<ReviewSelection>,
    parameters: Option<ParameterValues>,
    #[serde(default)]
    preview_requested: bool,
}

fn query_operation(mode: QueryMode) -> crate::audit::Operation {
    match mode {
        QueryMode::Statement => crate::audit::Operation::Sql,
        QueryMode::Script => crate::audit::Operation::Script,
    }
}

#[tauri::command]
pub(crate) async fn prepare_write(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
    request: PrepareWrite,
) -> Result<Option<crate::review::WriteReview>, AppError> {
    use crate::{console_safety, impact, masking::ColumnOrigin, review};
    let PrepareWrite {
        session_id,
        tab_id,
        sql,
        mode,
        selection,
        parameters,
        preview_requested,
    } = request;
    if uuid::Uuid::parse_str(&tab_id).is_err() || sql.len() > 8 * 1024 * 1024 {
        return Err(AppError::new(
            "invalid_run",
            "The console ID or SQL size is invalid.",
            false,
        ));
    }
    let owner = window.label();
    let profile = profiles.get(&sessions.profile_id(owner, &session_id)?)?;
    let production = profile.environment == crate::profiles::Environment::Production;
    let (bound, _) = sql_parameters::bind(profile.engine, sql.clone(), parameters.clone())?;
    if console_safety::safe_read_or_rollback(profile.engine, &bound) {
        return Ok(None);
    }
    let masking = workspace.masking_lease(&profile.id)?;
    let settings_revision = safety.revision(&profile.id);
    let settings = safety.settings(&profile)?;
    let threshold = settings.affected_rows_limit;
    let risks = if production || threshold.is_some() || preview_requested {
        console_safety::risks(profile.engine, &bound)
    } else {
        vec![]
    };
    let plan = if mode == QueryMode::Statement {
        impact::impact_query(profile.engine, &sql, &parameters).ok()
    } else {
        None
    };
    let auto_preview = production && plan.is_some();
    let commit = production && console_safety::contains_commit(profile.engine, &bound);
    if !preview_requested && !auto_preview && !commit && risks.is_empty() && threshold.is_none() {
        return Ok(None);
    }
    let permit = (|| {
        if sessions.read_only(owner, &session_id)? {
            return Err(console_safety::read_only_error());
        }
        let target = sessions.verify_target(owner, &session_id, &profile, &safety)?;
        let permit =
            safety.write_permit(profiles.inner().clone(), owner, &profile, Some(&target))?;
        if permit.revision() != settings_revision {
            return Err(review::stale_review());
        }
        Ok(permit)
    })()
    .inspect_err(|_| safety.blocked(&profile, query_operation(mode)))?;
    let scope = review::ReviewScope {
        tab_id,
        sql,
        parameters,
        mode,
        selection: selection.map(|selection| (selection.start_utf16, selection.end_utf16)),
        policy_revision: permit.revision(),
        lease_id: permit.lease_id(),
    };
    let reviewed = sessions
        .inner()
        .prepare_console_review(owner, &session_id, scope, plan, &permit)
        .await;
    let _mask_guard = masking.guard()?;
    let (review_id, expires_in_ms, impact) =
        reviewed.map_err(|error| masking.sanitize_error(error))?;
    let impact = impact.project(|schema, table, column, raw| {
        masking
            .project(&ColumnOrigin::table(schema, table, column), raw)
            .into_parts()
            .0
    });
    let guard_warning = threshold.is_some_and(|threshold| impact.count.warns_at(threshold));
    let uncertain_effects = threshold.is_some()
        && impact
            .limitations
            .contains(&impact::ImpactLimitation::TriggersOrCascades);
    Ok(Some(review::WriteReview {
        review_id,
        expires_in_ms,
        confirmation_required: preview_requested
            || auto_preview
            || commit
            || uncertain_effects
            || review::needs_review(&risks, impact.count, threshold),
        threshold: threshold.map(|threshold| threshold.to_string()),
        guard_warning,
        reasons: risks,
        impact,
    }))
}

#[tauri::command]
pub(crate) async fn transaction_action(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, crate::write_policy::Safety>,
    session_id: String,
    action: TransactionAction,
    confirm_unknown: bool,
) -> Result<TransactionReport, AppError> {
    let owner = window.label();
    let permit = if matches!(action, TransactionAction::Rollback) {
        None
    } else {
        let profile = profiles.get(&sessions.profile_id(owner, &session_id)?)?;
        let identity = sessions.verify_target(owner, &session_id, &profile, &safety)?;
        if matches!(action, TransactionAction::Commit)
            && profile.environment == crate::profiles::Environment::Production
        {
            safety.blocked(&profile, crate::audit::Operation::Commit);
            return Err(crate::write_policy::confirmation_required());
        }
        let operation = if matches!(action, TransactionAction::Commit) {
            crate::audit::Operation::Commit
        } else {
            crate::audit::Operation::Sql
        };
        let permit = crate::ipc_safety::permit(
            &safety,
            profiles.inner().clone(),
            owner,
            &profile,
            Some(&identity),
            operation,
        )?;
        Some(if matches!(action, TransactionAction::Commit) {
            permit.begin(operation)?
        } else {
            permit
        })
    };
    let result = sessions
        .transaction_action_guarded(owner, &session_id, action, confirm_unknown, permit.as_ref())
        .await;
    if let Some(permit) = &permit {
        use crate::audit::Outcome;
        let outcome = match &result {
            Ok(report) if report.error.is_none() => Outcome::Succeeded,
            Ok(report) if report.session_closed => Outcome::Unknown,
            _ => Outcome::Failed,
        };
        crate::ipc_safety::finish(&window, permit, outcome, None);
    }
    result
}

#[tauri::command]
pub(crate) async fn explain_query(
    window: WebviewWindow,
    sessions: State<'_, Arc<Sessions>>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
    request: ExplainStart,
) -> Result<ExplainPlan, AppError> {
    let ExplainStart {
        session_id,
        sql,
        mode,
        analyze_confirmed,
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
    let profile = profiles.get(&sessions.profile_id(owner, &session_id)?)?;
    let masking = workspace.masking_lease(&profile.id)?;
    masking.ensure_unmasked("Execution plans can include database values and are unavailable while data masking is enabled.")?;
    let identity = sessions.verify_target(owner, &session_id, &profile, &safety)?;
    let (sql, _) = sql_parameters::bind(profile.engine, sql, parameters)?;
    let production = profile.environment == crate::profiles::Environment::Production;
    let writes = mode == ExplainMode::Analyze
        && crate::console_safety::require_read_only(profile.engine, &sql).is_err();
    let permit = if writes {
        use crate::audit::Operation;
        if production {
            safety.blocked(&profile, Operation::Analyze);
            return Err(AppError::new(
                "production_confirmation_required",
                "Run EXPLAIN ANALYZE in the SQL console to review this write before executing it on production.",
                false,
            ));
        }
        if sessions.read_only(owner, &session_id)? {
            return Err(crate::console_safety::read_only_error());
        }
        Some(
            crate::ipc_safety::permit(
                &safety,
                profiles.inner().clone(),
                owner,
                &profile,
                Some(&identity),
                Operation::Analyze,
            )?
            .begin(Operation::Analyze)?,
        )
    } else {
        None
    };
    let plan = sessions
        .explain_guarded(
            owner,
            &session_id,
            &sql,
            mode,
            analyze_confirmed,
            production,
            permit.as_ref(),
        )
        .await;
    if let Some(permit) = &permit {
        let outcome = match &plan {
            Ok(_) => crate::audit::Outcome::Succeeded,
            Err(error)
                if matches!(
                    error.code,
                    "explain_timeout" | "explain_connection" | "explain_cancelled"
                ) =>
            {
                crate::audit::Outcome::Unknown
            }
            Err(_) => crate::audit::Outcome::Failed,
        };
        crate::ipc_safety::finish(&window, permit, outcome, None);
    }
    masking.check()?;
    plan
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
    filter: HistoryFilter,
    cursor: Option<HistoryCursor>,
) -> Result<HistoryPage, AppError> {
    workspace.filtered_history(&filter, cursor)
}

#[tauri::command]
pub(crate) fn clear_history(
    workspace: State<'_, Workspace>,
    filter: HistoryFilter,
) -> Result<(), AppError> {
    workspace.clear_filtered_history(&filter)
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
    let masking = results.lease(window.label(), &spec.run_id)?;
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
    tokio::task::spawn_blocking(move || {
        export::export_csv_guarded(&data, &spec, Some(&path), Some(&masking))
    })
    .await
    .map_err(|_| file_error("Could not write the CSV."))?
}

#[derive(Default)]
pub(crate) struct WorkbookExports(crate::ipc_tools::ExportJobs);

#[tauri::command]
pub(crate) async fn export_result_xlsx(
    app: AppHandle,
    window: WebviewWindow,
    results: State<'_, Arc<ResultCache>>,
    jobs: State<'_, WorkbookExports>,
    export_id: uuid::Uuid,
    spec: WorkbookSpec,
    channel: Channel<WorkbookProgress>,
) -> Result<Option<ExportReport>, AppError> {
    let (sheets, masking) = results.snapshot_workbook(window.label(), spec)?;
    let job_key = format!("{}:{export_id}", window.label());
    let job = jobs.0.begin(&job_key)?;
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Export Excel workbook")
        .set_file_name("query-results.xlsx")
        .add_filter("Excel workbook", &["xlsx"])
        .save_file(move |selected| {
            let _ = send.send(selected);
        });
    let Some(selected) = receive
        .await
        .map_err(|_| file_error("The Excel file picker closed unexpectedly."))?
    else {
        return Ok(None);
    };
    let path = selected
        .into_path()
        .map_err(|_| file_error("Choose a local Excel file."))?;
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("xlsx"))
    {
        return Err(file_error("Choose a destination with the .xlsx extension."));
    }
    let cancel = job.cancel.clone();
    tokio::task::spawn_blocking(move || {
        xlsx::write_workbook(&sheets, &path, &masking, &cancel, |progress| {
            if channel.send(progress).is_err() {
                cancel.cancel();
            }
        })
    })
    .await
    .map_err(|_| file_error("Could not write the Excel workbook."))?
}

#[tauri::command]
pub(crate) fn cancel_result_xlsx(
    window: WebviewWindow,
    jobs: State<'_, WorkbookExports>,
    export_id: uuid::Uuid,
) {
    if let Some(cancel) = jobs.0.get(&format!("{}:{export_id}", window.label())) {
        cancel.cancel();
    }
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
