use crate::{
    catalog::Catalog,
    entra::{self, DeviceCode, Prompt, Tokens},
    error::AppError,
    postgres::connection::{self, ConnectionTest},
    profiles::{ConnectionProfile, EntraLogin, Profiles},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};
use tauri::{State, WebviewWindow};
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct EntraJobs(Mutex<HashMap<String, Attempt>>);

struct Attempt {
    id: Uuid,
    life: watch::Sender<()>,
    profile: ConnectionProfile,
    remember: bool,
    phase: Phase,
}

enum Phase {
    Starting,
    Awaiting(DeviceCode),
    Polling,
    Verified(Tokens),
}

fn cancelled() -> AppError {
    AppError::new(
        "entra_cancelled",
        "Microsoft Entra sign-in was cancelled.",
        true,
    )
}

impl EntraJobs {
    fn attempts(&self) -> MutexGuard<'_, HashMap<String, Attempt>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn remove(&self, window: &str, id: Uuid) {
        let mut attempts = self.attempts();
        if attempts.get(window).is_some_and(|job| job.id == id) {
            attempts.remove(window);
        }
    }

    pub(crate) fn save<R>(
        &self,
        window: &str,
        receipt: Option<Uuid>,
        apply: impl FnOnce(Option<EntraLogin>) -> Result<R, AppError>,
    ) -> Result<R, AppError> {
        let Some(id) = receipt else {
            return apply(None);
        };
        let mut attempts = self.attempts();
        let login = match attempts.get(window).filter(|job| job.id == id) {
            Some(Attempt {
                profile,
                phase: Phase::Verified(tokens),
                ..
            }) => EntraLogin {
                profile: profile.clone(),
                tokens: tokens.clone(),
            },
            _ => return Err(entra::sign_in_required()),
        };
        let saved = apply(Some(login))?;
        attempts.remove(window);
        Ok(saved)
    }
}

#[tauri::command]
pub(crate) async fn begin_entra_sign_in(
    window: WebviewWindow,
    jobs: State<'_, EntraJobs>,
    profile: ConnectionProfile,
    flow_id: Uuid,
    remember: bool,
) -> Result<Prompt, AppError> {
    profile.validate()?;
    let config = profile.entra.clone().ok_or_else(entra::sign_in_required)?;
    let remember = remember && cfg!(any(windows, target_os = "macos"));
    let (life, mut cancelled_signal) = watch::channel(());
    jobs.attempts().insert(
        window.label().into(),
        Attempt {
            id: flow_id,
            life,
            profile,
            remember,
            phase: Phase::Starting,
        },
    );
    let response = tokio::select! {
        biased;
        _ = cancelled_signal.changed() => Err(cancelled()),
        response = entra::begin(&config, remember) => response,
    };
    let code = match response {
        Ok(code) => code,
        Err(error) => {
            jobs.remove(window.label(), flow_id);
            return Err(error);
        }
    };
    let prompt = code.prompt();
    let mut attempts = jobs.attempts();
    let job = attempts
        .get_mut(window.label())
        .filter(|job| job.id == flow_id)
        .ok_or_else(cancelled)?;
    job.phase = Phase::Awaiting(code);
    Ok(prompt)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInTest {
    connection: ConnectionTest,
    can_remember: bool,
}

#[tauri::command]
pub(crate) async fn finish_entra_sign_in(
    window: WebviewWindow,
    jobs: State<'_, EntraJobs>,
    flow_id: Uuid,
) -> Result<SignInTest, AppError> {
    let (profile, remember, code, mut cancelled_signal) = {
        let mut attempts = jobs.attempts();
        let job = attempts
            .get_mut(window.label())
            .filter(|job| job.id == flow_id)
            .ok_or_else(cancelled)?;
        if !matches!(job.phase, Phase::Awaiting(_)) {
            return Err(cancelled());
        }
        let Phase::Awaiting(code) = std::mem::replace(&mut job.phase, Phase::Polling) else {
            unreachable!()
        };
        (
            job.profile.clone(),
            job.remember,
            code,
            job.life.subscribe(),
        )
    };
    let response = tokio::select! {
        biased;
        _ = cancelled_signal.changed() => Err(cancelled()),
        response = async {
            let config = profile.entra.as_ref().ok_or_else(entra::sign_in_required)?;
            let tokens = entra::poll(config, code, remember).await?;
            let connection = connection::test(&profile, Some(&tokens.access)).await?;
            Ok((tokens, connection))
        } => response,
    };
    let (tokens, connection) = match response {
        Ok(value) => value,
        Err(error) => {
            jobs.remove(window.label(), flow_id);
            return Err(error);
        }
    };
    let can_remember = tokens.refresh.is_some();
    let mut attempts = jobs.attempts();
    let job = attempts
        .get_mut(window.label())
        .filter(|job| job.id == flow_id)
        .ok_or_else(cancelled)?;
    job.phase = Phase::Verified(tokens);
    Ok(SignInTest {
        connection,
        can_remember,
    })
}

#[tauri::command]
pub(crate) fn open_entra_verification(
    window: WebviewWindow,
    jobs: State<'_, EntraJobs>,
    flow_id: Uuid,
) -> Result<(), AppError> {
    let attempts = jobs.attempts();
    if !attempts.get(window.label()).is_some_and(|job| {
        job.id == flow_id && matches!(job.phase, Phase::Awaiting(_) | Phase::Polling)
    }) {
        return Err(cancelled());
    }
    open::that_detached(entra::VERIFICATION_URL).map_err(|_| {
        AppError::new(
            "entra_browser",
            "Could not open the browser. Open the Microsoft sign-in page manually.",
            true,
        )
    })
}

#[tauri::command]
pub(crate) fn cancel_entra_sign_in(
    window: WebviewWindow,
    jobs: State<'_, EntraJobs>,
    flow_id: Uuid,
) {
    jobs.remove(window.label(), flow_id);
}

#[tauri::command]
pub(crate) fn forget_entra_sign_in(
    catalog: State<'_, Catalog>,
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, crate::write_policy::Safety>,
    connection_id: String,
) -> Result<(), AppError> {
    let result = profiles.forget_entra(&connection_id);
    // Cached columns are served without credentials.
    catalog.clear(&connection_id);
    safety.invalidate(&connection_id);
    result
}

#[tauri::command]
pub(crate) fn remove_connection(
    window: WebviewWindow,
    jobs: State<'_, EntraJobs>,
    catalog: State<'_, Catalog>,
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, crate::write_policy::Safety>,
    connection_id: String,
) -> Result<(), AppError> {
    let mut attempts = jobs.attempts();
    safety.invalidate(&connection_id);
    profiles.remove_profile(&connection_id)?;
    if attempts
        .get(window.label())
        .is_some_and(|attempt| attempt.profile.id == connection_id)
    {
        attempts.remove(window.label());
    }
    catalog.clear(&connection_id);
    Ok(())
}
