use crate::{
    catalog::ObjectRef,
    debugger::{
        self, Action, Controls, DebugEnd, Event, PreparedRoutine, RoutinePreview, RunRequest,
    },
    error::AppError,
    ipc::credentials,
    profiles::{ConnectionProfile, Profiles},
};
use futures_util::FutureExt;
use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tauri::{State, WebviewWindow, ipc::Channel};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

#[derive(Clone, Default)]
pub(crate) struct DebuggerJobs(Arc<Mutex<Option<Workspace>>>);

struct Workspace {
    owner: String,
    id: Uuid,
    prepared: Option<Arc<Prepared>>,
    active: Option<Active>,
    closed: bool,
}

struct Prepared {
    profile: ConnectionProfile,
    routine: PreparedRoutine,
}

type CloseStatus = watch::Receiver<Option<Result<(), AppError>>>;

struct Active {
    id: Uuid,
    command: mpsc::Sender<Action>,
    cancel: watch::Sender<bool>,
    done: CloseStatus,
}

fn missing() -> AppError {
    AppError::new(
        "debug_missing",
        "This debug session is no longer available. Reopen the debugger.",
        true,
    )
}

fn busy() -> AppError {
    AppError::new(
        "debug_busy",
        "Wait for the current debugger session to close.",
        true,
    )
}

impl DebuggerJobs {
    fn state(&self) -> MutexGuard<'_, Option<Workspace>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn start_prepare(&self, owner: &str, id: Uuid) -> Result<(), AppError> {
        let mut slot = self.state();
        if slot
            .as_ref()
            .is_some_and(|entry| entry.active.is_some() || entry.owner != owner)
        {
            return Err(busy());
        }
        *slot = Some(Workspace {
            owner: owner.into(),
            id,
            prepared: None,
            active: None,
            closed: false,
        });
        Ok(())
    }

    fn finish(&self, owner: &str, workspace_id: Uuid, run_id: Uuid) -> bool {
        let mut slot = self.state();
        let Some(workspace) = slot.as_mut().filter(|entry| {
            entry.owner == owner
                && entry.id == workspace_id
                && entry
                    .active
                    .as_ref()
                    .is_some_and(|active| active.id == run_id)
        }) else {
            return false;
        };
        workspace.active = None;
        if workspace.closed {
            slot.take();
            return false;
        }
        true
    }

    pub(crate) fn close_owner(&self, owner: &str) {
        let id = self
            .state()
            .as_ref()
            .filter(|entry| entry.owner == owner)
            .map(|entry| entry.id);
        if let Some(id) = id {
            self.close(owner, id);
        }
    }

    fn close(&self, owner: &str, id: Uuid) -> Option<CloseStatus> {
        let mut slot = self.state();
        let workspace = slot
            .as_mut()
            .filter(|entry| entry.owner == owner && entry.id == id)?;
        workspace.closed = true;
        workspace.prepared = None;
        if let Some(active) = &workspace.active {
            let _ = active.cancel.send(true);
            return Some(active.done.clone());
        }
        slot.take();
        None
    }
}

#[tauri::command]
pub(crate) async fn prepare_plpgsql_debugger(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    jobs: State<'_, DebuggerJobs>,
    storage: State<'_, crate::workspace::Workspace>,
    workspace_id: Uuid,
    object: ObjectRef,
) -> Result<RoutinePreview, AppError> {
    jobs.start_prepare(window.label(), workspace_id)?;
    let result = async {
        let profile = profiles.get(&object.connection_id)?;
        let masking = storage.masking_lease(&profile.id)?;
        masking.ensure_unmasked("The debugger is unavailable while data masking is enabled.")?;
        let secret = profiles.database_secret_for(&profile).await?;
        let ssh = profiles.ssh_password_for(&profile)?;
        let routine =
            debugger::inspect(&profile, credentials(&secret, &ssh, true), &object).await?;
        masking.check()?;
        Ok::<_, AppError>(Prepared { profile, routine })
    }
    .await;
    let mut slot = jobs.state();
    let workspace = slot
        .as_mut()
        .filter(|entry| entry.owner == window.label() && entry.id == workspace_id && !entry.closed)
        .ok_or_else(missing)?;
    let prepared = result?;
    let preview = prepared.routine.preview.clone();
    workspace.prepared = Some(Arc::new(prepared));
    Ok(preview)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) fn start_plpgsql_debugger(
    window: WebviewWindow,
    profiles: State<'_, Arc<Profiles>>,
    jobs: State<'_, DebuggerJobs>,
    storage: State<'_, crate::workspace::Workspace>,
    safety: State<'_, crate::write_policy::Safety>,
    workspace_id: Uuid,
    run_id: Uuid,
    request: RunRequest,
    updates: Channel<Event>,
) -> Result<(), AppError> {
    let (command, commands) = mpsc::channel(1);
    let (cancel, mut cancelled) = watch::channel(false);
    let (complete, done) = watch::channel(None);
    use crate::audit::{Operation, Outcome};
    let (prepared, permit, masking) = {
        let mut slot = jobs.state();
        let workspace = slot
            .as_mut()
            .filter(|entry| {
                entry.owner == window.label() && entry.id == workspace_id && !entry.closed
            })
            .ok_or_else(missing)?;
        if workspace.active.is_some() {
            return Err(busy());
        }
        let prepared = workspace.prepared.clone().ok_or_else(missing)?;
        let profile = profiles.get(&prepared.profile.id)?;
        if profile != prepared.profile {
            return Err(missing());
        }
        let masking = storage.masking_lease(&profile.id)?;
        masking.ensure_unmasked("The debugger is unavailable while data masking is enabled.")?;
        let permit = crate::ipc_safety::permit(
            &safety,
            profiles.inner().clone(),
            window.label(),
            &profile,
            None,
            Operation::Debugger,
        )?
        .begin(Operation::Debugger)?;
        workspace.active = Some(Active {
            id: run_id,
            command,
            cancel,
            done,
        });
        (prepared, permit, masking)
    };
    let jobs = jobs.inner().clone();
    let profiles = profiles.inner().clone();
    let owner = window.label().to_owned();
    tauri::async_runtime::spawn(async move {
        let end = AssertUnwindSafe(async {
        let resolved = tokio::select! {
            biased;
            _ = cancelled.changed() => None,
            result = async {
                let profile = profiles.get(&prepared.profile.id)?;
                if profile != prepared.profile {
                    return Err(AppError::new("debug_settings", "The connection settings changed. Reopen the debugger.", true));
                }
                let password = profiles.database_secret_for(&profile).await?;
                let ssh = profiles.ssh_password_for(&profile)?;
                Ok::<_, AppError>((profile, password, ssh))
            } => Some(result),
        };
        match resolved {
            Some(Ok((profile, password, ssh))) => {
                debugger::run_guarded(
                    &profile,
                    credentials(&password, &ssh, true),
                    &prepared.routine,
                    request,
                    Controls {
                        commands,
                        cancelled,
                    },
                    |event| {
                        if let Ok(_guard) = masking.guard() {
                            let _ = updates.send(event);
                        }
                    },
                    Some(&permit),
                )
                .await
            }
            Some(Err(error)) => Err(error),
            None => Ok(DebugEnd::Stopped),
        }
        }).catch_unwind().await.unwrap_or_else(|_| Err(AppError::new(
            "internal", "RowQuill hit an internal error while debugging. Reopen the debugger.", false,
        )));
        let outcome = match &end {
            Ok(DebugEnd::Finished) => Outcome::Succeeded,
            Ok(DebugEnd::Stopped) => Outcome::Cancelled,
            Err(error) if matches!(error.code, "debug_cleanup" | "debug_connection") => {
                Outcome::Unknown
            }
            Err(_) => Outcome::Failed,
        };
        crate::ipc_safety::finish(&window, &permit, outcome, None);
        let end = end.map_err(|error| masking.sanitize_error(error));
        let visible = jobs.finish(&owner, workspace_id, run_id);
        let cleanup = match &end {
            Err(error) if error.code == "debug_cleanup" => Err(error.clone()),
            _ => Ok(()),
        };
        let _ = complete.send(Some(cleanup));
        if visible {
            let _ = updates.send(match end {
                Ok(DebugEnd::Finished) => Event::Finished,
                Ok(DebugEnd::Stopped) => Event::Stopped,
                Err(error) => Event::Failed { error },
            });
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn act_plpgsql_debugger(
    window: WebviewWindow,
    jobs: State<'_, DebuggerJobs>,
    workspace_id: Uuid,
    run_id: Uuid,
    action: Action,
) -> Result<(), AppError> {
    let slot = jobs.state();
    let active = slot
        .as_ref()
        .filter(|entry| entry.owner == window.label() && entry.id == workspace_id && !entry.closed)
        .and_then(|entry| entry.active.as_ref())
        .filter(|active| active.id == run_id)
        .ok_or_else(missing)?;
    active.command.try_send(action).map_err(|_| busy())
}

#[tauri::command]
pub(crate) fn stop_plpgsql_debugger(
    window: WebviewWindow,
    jobs: State<'_, DebuggerJobs>,
    workspace_id: Uuid,
    run_id: Uuid,
) -> Result<(), AppError> {
    let slot = jobs.state();
    let active = slot
        .as_ref()
        .filter(|entry| entry.owner == window.label() && entry.id == workspace_id && !entry.closed)
        .and_then(|entry| entry.active.as_ref())
        .filter(|active| active.id == run_id)
        .ok_or_else(missing)?;
    let _ = active.cancel.send(true);
    Ok(())
}

#[tauri::command]
pub(crate) async fn close_plpgsql_debugger(
    window: WebviewWindow,
    jobs: State<'_, DebuggerJobs>,
    workspace_id: Uuid,
) -> Result<(), AppError> {
    if let Some(mut done) = jobs.close(window.label(), workspace_id) {
        let status = tokio::time::timeout(Duration::from_secs(20), done.wait_for(Option::is_some))
            .await
            .map_err(|_| {
                AppError::new(
                    "debug_busy",
                    "PostgreSQL is still closing the debugger session.",
                    true,
                )
            })?
            .map_err(|_| missing())?;
        return status.clone().ok_or_else(missing)?;
    }
    Ok(())
}
