use crate::{
    data_tools::cross_source::{
        self, ConfirmedColumns, Input, JoinCancellation, Joined, Preview, Source,
    },
    error::AppError,
    export::ResultCache,
    ipc::credentials,
    profiles::{ConnectionProfile, Profiles},
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tauri::{State, WebviewWindow};
use zeroize::Zeroizing;

const RESULT_SLOT: &str = "rowquill:cross-source";

#[derive(Default)]
pub(crate) struct CrossSourceJobs(Mutex<HashMap<String, ActiveJob>>);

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
    ) -> Result<Job<'a>, AppError> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(AppError::new(
                "join_job",
                "Start a new cross-source query.",
                false,
            ));
        }
        let mut jobs = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if jobs.contains_key(window) {
            return Err(AppError::new(
                "join_busy",
                "Wait for the current cross-source query to finish.",
                true,
            ));
        }
        results.forget(window, RESULT_SLOT, None);
        let cancel = Arc::new(JoinCancellation::default());
        jobs.insert(
            window.into(),
            ActiveJob {
                id: id.into(),
                cancel: cancel.clone(),
            },
        );
        Ok(Job {
            jobs: self,
            window,
            id,
            cancel,
        })
    }
}

impl Job<'_> {
    fn publish(&self, results: &ResultCache, joined: &Joined) -> Result<(), AppError> {
        // Cancel and publishing use the same lock so a cancelled export slot cannot be recreated.
        let _jobs = self
            .jobs
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.cancel.is_cancelled() {
            return Err(cross_source::cancelled());
        }
        results.store_finished(self.window, RESULT_SLOT, self.id, joined.data.clone());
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
        jobs.remove(self.window);
    }
}

#[derive(Deserialize)]
pub(crate) struct JoinRequest {
    left: Input,
    right: Input,
}

struct SavedInput {
    profile: ConnectionProfile,
    password: Option<Zeroizing<String>>,
    ssh: Option<Zeroizing<String>>,
    input: Input,
}

impl SavedInput {
    async fn resolve(profiles: &Profiles, input: Input, side: &str) -> Result<Self, AppError> {
        let profile = profiles
            .get(&input.object.connection_id)
            .map_err(|error| cross_source::source_error(side, &input.object.database, error))?;
        let password = profiles
            .database_secret_for(&profile)
            .await
            .map_err(|error| cross_source::source_error(side, &profile.label, error))?;
        let ssh = profiles
            .ssh_password_for(&profile)
            .map_err(|error| cross_source::source_error(side, &profile.label, error))?;
        Ok(Self {
            profile,
            password,
            ssh,
            input,
        })
    }

    fn source(&self) -> Source<'_> {
        Source {
            profile: &self.profile,
            input: &self.input,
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
    job_id: String,
    request: JoinRequest,
) -> Result<Preview, AppError> {
    let job = jobs.begin(window.label(), &job_id, &results)?;
    let left = SavedInput::resolve(&profiles, request.left, "Left").await?;
    let right = SavedInput::resolve(&profiles, request.right, "Right").await?;
    cross_source::preview(left.source(), right.source(), &job.cancel).await
}

#[tauri::command]
pub(crate) async fn run_cross_source(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    jobs: State<'_, CrossSourceJobs>,
    results: State<'_, Arc<ResultCache>>,
    job_id: String,
    request: JoinRequest,
    columns: ConfirmedColumns,
) -> Result<Joined, AppError> {
    let job = jobs.begin(window.label(), &job_id, &results)?;
    let left = SavedInput::resolve(&profiles, request.left, "Left").await?;
    let right = SavedInput::resolve(&profiles, request.right, "Right").await?;
    let joined =
        cross_source::execute(left.source(), right.source(), &job.cancel, Some(columns)).await?;
    job.publish(&results, &joined)?;
    Ok(joined)
}

#[tauri::command]
pub(crate) fn cancel_cross_source(
    window: WebviewWindow,
    jobs: State<'_, CrossSourceJobs>,
    results: State<'_, Arc<ResultCache>>,
    job_id: String,
) {
    let jobs = jobs.0.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(job) = jobs.get(window.label()).filter(|job| job.id == job_id) {
        job.cancel.cancel();
    }
    results.forget(window.label(), RESULT_SLOT, Some(&job_id));
}
