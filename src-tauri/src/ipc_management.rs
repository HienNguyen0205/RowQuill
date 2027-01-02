use crate::{
    catalog::ObjectRef,
    data_tools::{
        cross_source::JoinCancellation,
        search::{self, SearchRequest, SearchResult, SearchStep},
    },
    error::AppError,
    ipc::credentials,
    profiles::{ConnectionProfile, Profiles},
    roles::{self, GrantEdit, RoleSnapshot},
    targets::TargetIdentity,
    workspace::Workspace,
    write_policy::Safety,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{State, WebviewWindow, ipc::Channel};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct SearchJobs {
    reviewed: Mutex<HashMap<String, SearchTicket>>,
    active: Mutex<HashMap<String, Arc<JoinCancellation>>>,
}

struct SearchTicket {
    id: Uuid,
    expires: Instant,
    profile: ConnectionProfile,
    identity: TargetIdentity,
    revision: u64,
    request: SearchRequest,
    plan: Vec<SearchStep>,
}

struct SearchRun<'a> {
    registry: &'a SearchJobs,
    owner: &'a str,
    stop: Arc<JoinCancellation>,
}

impl Drop for SearchRun<'_> {
    fn drop(&mut self) {
        self.registry
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(self.owner);
    }
}

impl SearchJobs {
    pub(crate) fn close_owner(&self, owner: &str) {
        self.reviewed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(owner);
        if let Some(stop) = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(owner)
        {
            stop.cancel();
        }
    }

    fn start<'a>(&'a self, owner: &'a str) -> Result<SearchRun<'a>, AppError> {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.len() >= 2 || active.contains_key(owner) {
            return Err(AppError::new(
                "search_busy",
                "Wait for the current database search to finish.",
                true,
            ));
        }
        let stop = Arc::new(JoinCancellation::default());
        active.insert(owner.into(), stop.clone());
        Ok(SearchRun {
            registry: self,
            owner,
            stop,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchPreview {
    id: Uuid,
    tables: usize,
    columns: usize,
    production: bool,
}

#[tauri::command]
pub(crate) async fn prepare_database_search(
    window: WebviewWindow,
    jobs: State<'_, SearchJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    request: SearchRequest,
) -> Result<SearchPreview, AppError> {
    let profile = profiles.get(&request.scope.connection_id)?;
    let revision = safety.revision(&profile.id);
    let mask = workspace.masking_lease(&profile.id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let args = credentials(&password, &ssh, false);
    let identity = crate::driver::identify(&profile, args).await?;
    let trust = safety.observe(&profile, &identity)?;
    let production = profile.environment == crate::profiles::Environment::Production;
    if production && trust == crate::targets::TrustState::Unverified {
        return Err(AppError::new(
            "target_unverified",
            "Test and confirm this production target before searching it.",
            false,
        ));
    }
    let schema = crate::schema_tools::load(&profile, args, &request.scope).await?;
    let mut plan = search::search_plan(&request, &schema)?;
    search::apply_mask(&mut plan, &mask)?;
    mask.check()?;
    let id = Uuid::new_v4();
    let preview = SearchPreview {
        id,
        tables: plan.len(),
        columns: plan.iter().map(|step| step.columns.len()).sum(),
        production,
    };
    jobs.reviewed
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            window.label().into(),
            SearchTicket {
                id,
                expires: Instant::now() + Duration::from_secs(60),
                profile,
                identity,
                revision,
                request,
                plan,
            },
        );
    Ok(preview)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchReport {
    results: Vec<SearchResult>,
    errors: Vec<SearchFailure>,
    pending: Vec<ObjectRef>,
}

#[derive(Serialize)]
struct SearchFailure {
    object: ObjectRef,
    error: AppError,
}

#[derive(Serialize)]
pub(crate) struct SearchProgress {
    completed: usize,
    total: usize,
}

#[tauri::command]
pub(crate) async fn run_database_search(
    window: WebviewWindow,
    jobs: State<'_, SearchJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    id: Uuid,
    progress: Channel<SearchProgress>,
) -> Result<SearchReport, AppError> {
    let run = jobs.start(window.label())?;
    let ticket = jobs
        .reviewed
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(window.label())
        .filter(|entry| entry.id == id && entry.expires > Instant::now())
        .ok_or_else(|| AppError::new("search_expired", "Review the search scope again.", true))?;
    let profile = ticket.profile;
    let check = || {
        if safety.revision(&profile.id) == ticket.revision && profiles.get(&profile.id)? == profile
        {
            Ok(())
        } else {
            Err(crate::write_policy::target_changed())
        }
    };
    check()?;
    let mask = workspace.masking_lease(&profile.id)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let args = credentials(&password, &ssh, false);
    let mut report = SearchReport {
        results: vec![],
        errors: vec![],
        pending: vec![],
    };
    let mut plan = ticket.plan;
    search::apply_mask(&mut plan, &mask)?;
    let total = plan.len();
    let mut remaining = 1000;
    for (index, step) in plan.into_iter().enumerate() {
        if run.stop.is_cancelled() {
            report.pending.push(step.object);
            continue;
        }
        check()?;
        mask.check()?;
        let object = step.object.clone();
        match search::run_step(
            &profile,
            args,
            &ticket.identity,
            step,
            &ticket.request.filter,
            remaining,
            &run.stop,
        )
        .await
        {
            Ok(result) => {
                remaining -= result.rows.len();
                report.results.push(result);
            }
            Err(error) if error.code == "target_changed" => return Err(error),
            Err(_) if run.stop.is_cancelled() => report.pending.push(object),
            Err(error) => report.errors.push(SearchFailure {
                object,
                error: mask.sanitize_error(error),
            }),
        }
        let _ = progress.send(SearchProgress {
            completed: index + 1,
            total,
        });
    }
    check()?;
    let _guard = mask.guard()?;
    Ok(report)
}

#[tauri::command]
pub(crate) fn cancel_database_search(window: WebviewWindow, jobs: State<'_, SearchJobs>) {
    jobs.close_owner(window.label());
}

#[derive(Serialize)]
pub(crate) struct RoleView {
    #[serde(flatten)]
    snapshot: RoleSnapshot,
    stamp: String,
}

async fn role_view(
    profile: &ConnectionProfile,
    profiles: &Profiles,
    safety: &Safety,
) -> Result<RoleView, AppError> {
    let password = profiles.database_secret_for(profile).await?;
    let ssh = profiles.ssh_password_for(profile)?;
    let operation = roles::read(profile, credentials(&password, &ssh, false));
    let (snapshot, live) = tokio::time::timeout(
        Duration::from_secs(profile.query_timeout_seconds.into()),
        operation,
    )
    .await
    .map_err(|_| AppError::new("role_timeout", "Reading database roles timed out.", true))??;
    safety.observe(profile, &live)?;
    if profiles.get(&profile.id)? != *profile {
        return Err(crate::write_policy::target_changed());
    }
    let mut hash = DefaultHasher::new();
    serde_json::to_string(&(&snapshot, live))
        .map_err(|_| AppError::new("role_scope", "Could not describe the current roles.", false))?
        .hash(&mut hash);
    safety.revision(&profile.id).hash(&mut hash);
    let stamp = format!("{:016x}", hash.finish());
    Ok(RoleView { snapshot, stamp })
}

#[tauri::command]
pub(crate) async fn list_database_roles(
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, Safety>,
    connection_id: String,
) -> Result<RoleView, AppError> {
    role_view(&profiles.get(&connection_id)?, &profiles, &safety).await
}

#[tauri::command]
pub(crate) async fn preview_database_grant(
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, Safety>,
    connection_id: String,
    expected: String,
    edit: GrantEdit,
    confirmation: Option<String>,
) -> Result<String, AppError> {
    let profile = profiles.get(&connection_id)?;
    let view = role_view(&profile, &profiles, &safety).await?;
    if view.stamp != expected {
        return Err(AppError::new(
            "role_stale",
            "Database roles changed. Reload the current grants before opening a draft.",
            true,
        ));
    }
    roles::grant_preview(
        profile.engine,
        &edit,
        &view.snapshot,
        confirmation.as_deref(),
    )
}
