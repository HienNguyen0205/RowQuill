use crate::{
    data_tools::cross_source::{
        self, ConfirmedColumns, Input, JoinCancellation, Joined, Preview, Source,
    },
    error::AppError,
    export::ResultCache,
    ipc::credentials,
    profiles::{ConnectionProfile, Engine, Profiles},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tauri::{State, WebviewWindow};
use zeroize::Zeroizing;

const RESULT_SLOT: &str = "rowquill:cross-source";

#[derive(Default)]
pub(crate) struct CrossSourceJobs(Mutex<HashMap<String, WindowJobs>>);

#[derive(Default)]
struct WindowJobs {
    active: Option<ActiveJob>,
    preview: Option<PreviewReceipt>,
}

struct ActiveJob {
    id: String,
    cancel: Arc<JoinCancellation>,
}

struct Job<'a> {
    jobs: &'a CrossSourceJobs,
    window: &'a str,
    id: &'a str,
    cancel: Arc<JoinCancellation>,
}

impl CrossSourceJobs {
    fn begin<'a>(
        &'a self,
        window: &'a str,
        id: &'a str,
        results: &ResultCache,
        preview_id: Option<&str>,
    ) -> Result<Job<'a>, AppError> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(AppError::new(
                "join_job",
                "Start a new cross-source query.",
                false,
            ));
        }
        let mut jobs = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let state = jobs.get(window);
        if state.is_some_and(|state| state.active.is_some()) {
            return Err(AppError::new(
                "join_busy",
                "Wait for the current cross-source query to finish.",
                true,
            ));
        }
        let previous = state.and_then(|state| state.preview.as_ref());
        if preview_id.is_some() && previous.map(|preview| preview.id.as_str()) != preview_id {
            return Err(stale_preview());
        }
        let state = jobs.entry(window.into()).or_default();
        if preview_id.is_none() {
            state.preview = None;
        }
        results.forget(window, RESULT_SLOT, None);
        let cancel = Arc::new(JoinCancellation::default());
        state.active = Some(ActiveJob {
            id: id.into(),
            cancel: cancel.clone(),
        });
        Ok(Job {
            jobs: self,
            window,
            id,
            cancel,
        })
    }
}

impl Job<'_> {
    fn store_preview(&self, preview: PreviewReceipt) -> Result<(), AppError> {
        let mut jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.cancel.is_cancelled() {
            return Err(cross_source::cancelled());
        }
        jobs.get_mut(self.window).expect("active job").preview = Some(preview);
        Ok(())
    }

    fn confirmed_columns(
        &self,
        preview_id: &str,
        request: &JoinRequest,
        left: &ConnectionProfile,
        right: &ConnectionProfile,
        stamp: Option<&crate::masking::MaskLease>,
    ) -> Result<ConfirmedColumns, AppError> {
        let mut jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let state = jobs.get_mut(self.window).expect("active job");
        let preview = state
            .preview
            .as_ref()
            .filter(|preview| preview.id == preview_id)
            .ok_or_else(stale_preview)?;
        if preview.request != *request
            || !same_target(&preview.left, left)
            || !same_target(&preview.right, right)
            || stamp.is_some_and(|stamp| {
                preview
                    .masking
                    .as_ref()
                    .is_none_or(|previous| !previous.same_revision(stamp))
            })
        {
            state.preview = None;
            return Err(stale_preview());
        }
        Ok(preview.columns.clone())
    }

    fn discard_preview(&self) {
        let mut jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        jobs.get_mut(self.window).expect("active job").preview = None;
    }

    fn publish(
        &self,
        results: &ResultCache,
        joined: &Joined,
        masking: crate::masking::MaskLease,
    ) -> Result<(), AppError> {
        // Cancel and publishing use the same lock so a cancelled export slot cannot be recreated.
        let _jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.cancel.is_cancelled() {
            return Err(cross_source::cancelled());
        }
        results.store_finished(
            self.window,
            RESULT_SLOT,
            self.id,
            joined.data.clone(),
            masking,
        );
        Ok(())
    }
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        let mut jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let state = jobs.get_mut(self.window).expect("active job");
        state.active = None;
        if state.preview.is_none() {
            jobs.remove(self.window);
        }
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub(crate) struct JoinRequest {
    left: Input,
    right: Input,
}

struct PreviewReceipt {
    id: String,
    request: JoinRequest,
    left: ConnectionProfile,
    right: ConnectionProfile,
    columns: ConfirmedColumns,
    masking: Option<crate::masking::MaskLease>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewedPreview {
    preview_id: String,
    left_target: String,
    right_target: String,
    #[serde(flatten)]
    preview: Preview,
}

fn same_target(previous: &ConnectionProfile, current: &ConnectionProfile) -> bool {
    previous.id == current.id
        && previous.engine == current.engine
        && previous.host == current.host
        && previous.port == current.port
        && previous.database == current.database
        && previous.user == current.user
        && previous.tls == current.tls
        && previous.ssh == current.ssh
        && previous.entra == current.entra
        && previous.sqlite_path == current.sqlite_path
}

fn target_label(profile: &ConnectionProfile) -> String {
    if profile.engine == Engine::Sqlite {
        return profile.sqlite_path.clone().unwrap_or_default();
    }
    let mut label = format!(
        "{}@{}:{}/{}",
        profile.user, profile.host, profile.port, profile.database
    );
    if let Some(ssh) = &profile.ssh {
        label.push_str(&format!(" · SSH {}@{}:{}", ssh.user, ssh.host, ssh.port));
    }
    label
}

fn stale_preview() -> AppError {
    AppError::new(
        "join_preview_stale",
        "The source selection or connection changed. Preview the sources again.",
        true,
    )
}

fn load_profile(
    profiles: &Profiles,
    input: &Input,
    side: &str,
    reviewed: bool,
) -> Result<ConnectionProfile, AppError> {
    profiles.get(&input.object.connection_id).map_err(|error| {
        if reviewed && error.code == "profile_missing" {
            stale_preview()
        } else {
            cross_source::source_error(side, &input.object.database, error)
        }
    })
}

fn confirmed_sources(
    profiles: &Profiles,
    job: &Job<'_>,
    preview_id: &str,
    request: &JoinRequest,
    stamp: Option<&crate::masking::MaskLease>,
) -> Result<(ConnectionProfile, ConnectionProfile, ConfirmedColumns), AppError> {
    let load = |input, side| {
        load_profile(profiles, input, side, true).inspect_err(|error| {
            if error.code == "join_preview_stale" {
                job.discard_preview();
            }
        })
    };
    let left = load(&request.left, "Left")?;
    let right = load(&request.right, "Right")?;
    let columns = job.confirmed_columns(preview_id, request, &left, &right, stamp)?;
    Ok((left, right, columns))
}

struct JoinCredentials {
    password: Option<Zeroizing<String>>,
    ssh: Option<Zeroizing<String>>,
}

impl JoinCredentials {
    async fn resolve(
        profiles: &Profiles,
        profile: &ConnectionProfile,
        side: &str,
    ) -> Result<Self, AppError> {
        let password = profiles
            .database_secret_for(profile)
            .await
            .map_err(|error| cross_source::source_error(side, &profile.label, error))?;
        let ssh = profiles
            .ssh_password_for(profile)
            .map_err(|error| cross_source::source_error(side, &profile.label, error))?;
        Ok(Self { password, ssh })
    }

    fn source<'a>(&'a self, profile: &'a ConnectionProfile, input: &'a Input) -> Source<'a> {
        Source {
            profile,
            input,
            credentials: credentials(&self.password, &self.ssh, true),
        }
    }
}

#[tauri::command]
pub(crate) async fn preview_cross_source(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    jobs: State<'_, CrossSourceJobs>,
    results: State<'_, Arc<ResultCache>>,
    workspace: State<'_, crate::workspace::Workspace>,
    job_id: String,
    request: JoinRequest,
) -> Result<ReviewedPreview, AppError> {
    let masking = workspace.masking_stamp()?;
    let sources = source_masks(&workspace, &request)?;
    let job = jobs.begin(window.label(), &job_id, &results, None)?;
    let preview = review_sources(&job, &profiles, request, Some((&masking, &sources))).await;
    masking.check()?;
    preview
}

fn source_masks(
    workspace: &crate::workspace::Workspace,
    request: &JoinRequest,
) -> Result<[crate::masking::MaskLease; 2], AppError> {
    Ok([
        workspace.masking_lease(&request.left.object.connection_id)?,
        workspace.masking_lease(&request.right.object.connection_id)?,
    ])
}

fn sanitize_join(masking: Option<&[crate::masking::MaskLease; 2]>, error: AppError) -> AppError {
    if let Some(lease) = masking.and_then(|sources| sources.iter().find(|source| source.active()))
        && !matches!(
            error.code,
            "mask_operation"
                | "mask_policy_changed"
                | "join_schema_changed"
                | "join_preview_stale"
                | "join_cancelled"
        )
    {
        return lease.sanitize_error(error);
    }
    error
}

async fn review_sources(
    job: &Job<'_>,
    profiles: &Profiles,
    request: JoinRequest,
    masking: Option<(&crate::masking::MaskLease, &[crate::masking::MaskLease; 2])>,
) -> Result<ReviewedPreview, AppError> {
    let left = load_profile(profiles, &request.left, "Left", false)?;
    let right = load_profile(profiles, &request.right, "Right", false)?;
    let left_credentials = JoinCredentials::resolve(profiles, &left, "Left").await?;
    let right_credentials = JoinCredentials::resolve(profiles, &right, "Right").await?;
    let preview = cross_source::preview_masked(
        left_credentials.source(&left, &request.left),
        right_credentials.source(&right, &request.right),
        &job.cancel,
        masking.map(|(_, sources)| sources),
    )
    .await
    .map_err(|error| sanitize_join(masking.map(|(_, sources)| sources), error))?;
    let response = ReviewedPreview {
        preview_id: job.id.into(),
        left_target: target_label(&left),
        right_target: target_label(&right),
        preview,
    };
    job.store_preview(PreviewReceipt {
        id: job.id.into(),
        request,
        left,
        right,
        masking: masking.map(|(stamp, _)| stamp.clone()),
        columns: ConfirmedColumns {
            left: response.preview.left.columns.clone(),
            right: response.preview.right.columns.clone(),
        },
    })?;
    Ok(response)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) async fn run_cross_source(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    jobs: State<'_, CrossSourceJobs>,
    results: State<'_, Arc<ResultCache>>,
    workspace: State<'_, crate::workspace::Workspace>,
    job_id: String,
    request: JoinRequest,
    preview_id: String,
) -> Result<Joined, AppError> {
    let masking = workspace.masking_stamp()?;
    let sources = source_masks(&workspace, &request)?;
    let job = jobs.begin(window.label(), &job_id, &results, Some(&preview_id))?;
    let joined = execute_reviewed(
        &job,
        &profiles,
        &preview_id,
        &request,
        Some((&masking, sources.clone())),
    )
    .await;
    let _guard = masking.guard()?;
    let joined = joined.map_err(|error| sanitize_join(Some(&sources), error))?;
    job.publish(&results, &joined, masking.clone())?;
    Ok(joined)
}

async fn execute_reviewed(
    job: &Job<'_>,
    profiles: &Profiles,
    preview_id: &str,
    request: &JoinRequest,
    masking: Option<(&crate::masking::MaskLease, [crate::masking::MaskLease; 2])>,
) -> Result<Joined, AppError> {
    let (left, right, columns) = confirmed_sources(
        profiles,
        job,
        preview_id,
        request,
        masking.as_ref().map(|(stamp, _)| *stamp),
    )?;
    let left_credentials = JoinCredentials::resolve(profiles, &left, "Left").await?;
    let right_credentials = JoinCredentials::resolve(profiles, &right, "Right").await?;
    cross_source::execute_masked(
        left_credentials.source(&left, &request.left),
        right_credentials.source(&right, &request.right),
        &job.cancel,
        Some(columns),
        masking.map(|(_, sources)| sources),
    )
    .await
    .inspect_err(|error| {
        if error.code == "join_schema_changed" {
            job.discard_preview();
        }
    })
}

#[tauri::command]
pub(crate) fn cancel_cross_source(
    window: WebviewWindow,
    jobs: State<'_, CrossSourceJobs>,
    results: State<'_, Arc<ResultCache>>,
    job_id: String,
) {
    let mut jobs = jobs.0.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(state) = jobs.get_mut(window.label()) {
        if let Some(job) = state.active.as_ref().filter(|job| job.id == job_id) {
            job.cancel.cancel();
        }
        if state
            .preview
            .as_ref()
            .is_some_and(|preview| preview.id == job_id)
        {
            state.preview = None;
        }
        if state.preview.is_none() && state.active.is_none() {
            jobs.remove(window.label());
        }
    }
    results.forget(window.label(), RESULT_SLOT, Some(&job_id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{ObjectKind, ObjectRef},
        profiles::{CredentialChange, Environment, TlsOptions},
        secrets::MemorySecrets,
    };
    use std::path::Path;
    use uuid::Uuid;

    fn sqlite(path: &Path, value: &str) -> ConnectionProfile {
        let db = rusqlite::Connection::open(path).unwrap();
        db.execute_batch("CREATE TABLE items (key INTEGER, value TEXT);")
            .unwrap();
        db.execute("INSERT INTO items VALUES (1, ?1)", [value])
            .unwrap();
        ConnectionProfile {
            id: Uuid::new_v4().to_string(),
            label: value.into(),
            engine: Engine::Sqlite,
            host: String::new(),
            port: 0,
            database: "main".into(),
            user: String::new(),
            tls: TlsOptions::default(),
            entra: None,
            environment: Environment::Local,
            group: None,
            save_history: false,
            grid_read_only: false,
            ssh: None,
            connect_timeout_seconds: 10,
            query_timeout_seconds: 120,
            sqlite_path: Some(path.to_str().unwrap().into()),
            sqlite_read_only: true,
        }
    }

    fn input(profile: &ConnectionProfile) -> Input {
        Input {
            object: ObjectRef {
                kind: ObjectKind::Table,
                schema: Some("main".into()),
                name: "items".into(),
                ..ObjectRef::database(profile)
            },
            key: "key".into(),
        }
    }

    #[tokio::test]
    async fn reviewed_join_rejects_a_retargeted_profile_with_identical_columns() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace.sqlite");
        let secrets = Arc::new(MemorySecrets::default());
        let profiles = Profiles::open(&workspace, secrets.clone()).unwrap();
        let editor = Profiles::open(&workspace, secrets).unwrap();
        let mut left = sqlite(&dir.path().join("left.sqlite"), "original");
        let right = sqlite(&dir.path().join("right.sqlite"), "right");
        let replacement = sqlite(&dir.path().join("replacement.sqlite"), "replacement");
        for profile in [&left, &right] {
            profiles
                .save(profile.clone(), CredentialChange::Keep)
                .unwrap();
        }
        let request = JoinRequest {
            left: input(&left),
            right: input(&right),
        };
        let jobs = CrossSourceJobs::default();
        let results = ResultCache::default();
        let preview_id = Uuid::new_v4().to_string();
        let run_id = Uuid::new_v4().to_string();
        let job = jobs.begin("main", &preview_id, &results, None).unwrap();
        let preview = review_sources(&job, &profiles, request.clone(), None)
            .await
            .unwrap();
        assert_eq!(preview.left_target, left.sqlite_path.as_deref().unwrap());
        drop(job);
        assert!(
            jobs.begin("other", &run_id, &results, Some(&preview_id))
                .is_err()
        );

        left.label = "Renamed".into();
        editor.save(left.clone(), CredentialChange::Keep).unwrap();
        let job = jobs
            .begin("main", &run_id, &results, Some(&preview_id))
            .unwrap();
        let joined = execute_reviewed(&job, &profiles, &preview_id, &request, None)
            .await
            .unwrap();
        assert_eq!(joined.data.rows[0][1].as_deref(), Some("original"));
        drop(job);

        left.sqlite_path = replacement.sqlite_path;
        editor.save(left.clone(), CredentialChange::Keep).unwrap();
        let job = jobs
            .begin("main", &run_id, &results, Some(&preview_id))
            .unwrap();
        let error = execute_reviewed(&job, &profiles, &preview_id, &request, None)
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, "join_preview_stale");
        drop(job);
        assert!(
            jobs.begin("main", &run_id, &results, Some(&preview_id))
                .is_err()
        );

        let second_preview_id = Uuid::new_v4().to_string();
        let job = jobs
            .begin("main", &second_preview_id, &results, None)
            .unwrap();
        let new_preview = review_sources(&job, &profiles, request.clone(), None)
            .await
            .unwrap();
        assert_eq!(
            new_preview.preview.left.columns,
            preview.preview.left.columns
        );
        assert_eq!(
            new_preview.left_target,
            left.sqlite_path.as_deref().unwrap()
        );
        drop(job);
        let job = jobs
            .begin("main", &run_id, &results, Some(&second_preview_id))
            .unwrap();
        let joined = execute_reviewed(&job, &profiles, &second_preview_id, &request, None)
            .await
            .unwrap();
        assert_eq!(joined.data.rows[0][1].as_deref(), Some("replacement"));
    }
}
