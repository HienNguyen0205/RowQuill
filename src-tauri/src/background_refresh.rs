use crate::{
    error::AppError,
    masking::{MaskLease, QueryProjection},
    postgres::connection::ConnectCredentials,
    profiles::{ConnectionProfile, Environment, Profiles},
    query::{QueryEvent, RunStatus},
    session::Sessions,
    targets::TargetIdentity,
    write_policy::Safety,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct RefreshJobs(Mutex<HashMap<(String, Uuid), Active>>);

struct Active {
    profile_id: String,
    cancellation: watch::Sender<bool>,
}

pub(crate) struct RefreshJob<'a> {
    key: (String, Uuid),
    jobs: &'a RefreshJobs,
    cancellation: watch::Receiver<bool>,
}

impl Drop for RefreshJob<'_> {
    fn drop(&mut self) {
        self.jobs.active().remove(&self.key);
    }
}

impl RefreshJobs {
    fn active(&self) -> MutexGuard<'_, HashMap<(String, Uuid), Active>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub(crate) fn start(
        &self,
        owner: &str,
        id: Uuid,
        profile_id: &str,
    ) -> Result<RefreshJob<'_>, AppError> {
        let mut active = self.active();
        let key = (owner.to_string(), id);
        if active.len() >= 2
            || active.contains_key(&key)
            || active.values().any(|job| job.profile_id == profile_id)
        {
            return Err(AppError::new(
                "refresh_busy",
                "Wait for the current refresh to finish.",
                true,
            ));
        }
        let (tx, cancellation) = watch::channel(false);
        active.insert(
            key.clone(),
            Active {
                profile_id: profile_id.into(),
                cancellation: tx,
            },
        );
        Ok(RefreshJob {
            key,
            jobs: self,
            cancellation,
        })
    }

    pub(crate) fn cancel(&self, owner: &str, id: Uuid) {
        if let Some(job) = self.active().get(&(owner.to_string(), id)) {
            job.cancellation.send_replace(true);
        }
    }

    pub(crate) fn close_owner(&self, owner: &str) {
        for ((window, _), job) in self.active().iter() {
            if window == owner {
                job.cancellation.send_replace(true);
            }
        }
    }
}

pub(crate) fn cancelled() -> AppError {
    AppError::new("refresh_cancelled", "Refresh cancelled.", true)
}

async fn await_cancellation(receiver: &mut watch::Receiver<bool>) {
    let _ = receiver.wait_for(|cancelled| *cancelled).await;
}

pub(crate) fn check_interval(
    environment: Environment,
    interval: Option<u64>,
) -> Result<(), AppError> {
    let minimum = if environment == Environment::Production {
        30
    } else {
        5
    };
    if interval.is_some_and(|seconds| !(minimum..=3600).contains(&seconds)) {
        return Err(AppError::new(
            "refresh_interval",
            if minimum == 30 {
                "Use 30–3,600 seconds for production refresh."
            } else {
                "Use 5–3,600 seconds for refresh."
            },
            false,
        ));
    }
    Ok(())
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefreshResult {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<Option<String>>>,
    binary: Vec<(u32, u32)>,
    masked: Vec<(u32, u32)>,
    truncated: bool,
    elapsed_ms: u64,
}

#[derive(Default)]
struct Capture {
    done: Option<oneshot::Sender<Result<RefreshResult, AppError>>>,
    result: RefreshResult,
    projection: QueryProjection,
}

impl Capture {
    fn event(
        &mut self,
        mut event: QueryEvent,
        masking: &MaskLease,
        sessions: &Sessions,
        owner: &str,
    ) -> bool {
        let _guard = match masking.guard() {
            Ok(guard) => guard,
            Err(error) => {
                if matches!(event, QueryEvent::Finished { .. })
                    && let Some(done) = self.done.take()
                {
                    let _ = done.send(Err(error));
                }
                return false;
            }
        };
        self.projection.project(&mut event, masking);
        match event {
            QueryEvent::ResultStarted { columns, .. } => self.result.columns = columns,
            QueryEvent::Rows {
                run_id,
                batch_seq,
                rows,
                binary,
                masked,
                ..
            } => {
                let base = self.result.rows.len() as u32;
                self.result
                    .binary
                    .extend(binary.into_iter().map(|(row, col)| (base + row, col)));
                self.result
                    .masked
                    .extend(masked.into_iter().map(|(row, col)| (base + row, col)));
                self.result.rows.extend(rows);
                sessions.ack(owner, &run_id, batch_seq);
            }
            QueryEvent::Finished {
                status,
                error,
                truncated,
                elapsed_ms,
                ..
            } => {
                let outcome = match status {
                    RunStatus::Succeeded => {
                        self.result.truncated = truncated;
                        self.result.elapsed_ms = elapsed_ms;
                        Ok(std::mem::take(&mut self.result))
                    }
                    RunStatus::Cancelled => Err(error.unwrap_or_else(cancelled)),
                    _ => Err(error.unwrap_or_else(|| {
                        AppError::new("refresh_failed", "Refresh could not read the result.", true)
                    })),
                };
                if let Some(done) = self.done.take() {
                    let _ = done.send(outcome);
                }
            }
            _ => (),
        }
        true
    }
}

pub(crate) struct RefreshScope<'a> {
    pub(crate) profile: &'a ConnectionProfile,
    pub(crate) revision: u64,
    pub(crate) expected: &'a TargetIdentity,
    pub(crate) sql: String,
}

impl RefreshScope<'_> {
    pub(crate) fn check(&self, safety: &Safety, profiles: &Profiles) -> Result<(), AppError> {
        if safety.revision(&self.profile.id) != self.revision
            || profiles.get(&self.profile.id)? != *self.profile
            || safety.verified_refresh_target(self.profile)? != *self.expected
        {
            return Err(AppError::new(
                "refresh_policy_changed",
                "Connection settings changed. Start refresh again.",
                false,
            ));
        }
        Ok(())
    }
}

pub(crate) async fn read(
    sessions: &Arc<Sessions>,
    profiles: &Profiles,
    safety: &Safety,
    job: &mut RefreshJob<'_>,
    scope: RefreshScope<'_>,
    masking: &MaskLease,
) -> Result<RefreshResult, AppError> {
    let owner = job.key.0.clone();
    let run_id = job.key.1.to_string();
    let generation = sessions.owner_generation(&owner);
    let open = async {
        let database = profiles.database_secret_for(scope.profile).await?;
        let ssh = profiles.ssh_password_for(scope.profile)?;
        scope.check(safety, profiles)?;
        sessions
            .open_for_generation(
                &owner,
                generation,
                scope.profile,
                ConnectCredentials {
                    database: database.as_deref().map(String::as_str),
                    ssh: ssh.as_deref().map(String::as_str),
                    reuse_tunnel: false,
                },
                true,
                Some(safety),
            )
            .await
    };
    let deadline = Duration::from_secs(u64::from(scope.profile.connect_timeout_seconds) + 15);
    let session = tokio::select! {
        biased;
        _ = await_cancellation(&mut job.cancellation) => return Err(cancelled()),
        opened = tokio::time::timeout(deadline, open) => opened.map_err(|_| {
            AppError::new("refresh_connect_timeout", "Refresh timed out opening a read-only session.", true)
        })??,
    };
    let outcome = async {
        let live = sessions.verify_target(&owner, &session, scope.profile, safety)?;
        if live != *scope.expected {
            return Err(crate::write_policy::target_changed());
        }
        scope.check(safety, profiles)?;
        masking.check()?;
        if *job.cancellation.borrow() {
            return Err(cancelled());
        }
        let (done, mut receive) = oneshot::channel();
        let capture = Mutex::new(Capture {
            done: Some(done),
            ..Default::default()
        });
        let event_masking = masking.clone();
        let event_sessions = sessions.clone();
        let event_owner = owner.clone();
        sessions.start(
            &owner,
            &session,
            run_id.clone(),
            scope.sql.clone(),
            Box::new(move |event| {
                capture.lock().unwrap_or_else(|p| p.into_inner()).event(
                    event,
                    &event_masking,
                    &event_sessions,
                    &event_owner,
                )
            }),
        )?;
        let result = tokio::select! {
            biased;
            _ = await_cancellation(&mut job.cancellation) => {
                sessions.cancel(&owner, &run_id)?;
                let _ = receive.await;
                return Err(cancelled());
            }
            result = &mut receive => result.unwrap_or_else(|_| Err(cancelled())),
        }?;
        scope.check(safety, profiles)?;
        sessions.verify_target(&owner, &session, scope.profile, safety)?;
        masking.check()?;
        Ok(result)
    }
    .await;
    let _ = sessions.close(&owner, &session);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a07_checks_production_interval_and_a08_checks_native_concurrency() {
        assert!(check_interval(Environment::Production, Some(29)).is_err());
        assert!(check_interval(Environment::Production, Some(30)).is_ok());
        assert!(check_interval(Environment::Local, Some(5)).is_ok());
        assert!(check_interval(Environment::Local, Some(3601)).is_err());
        let jobs = RefreshJobs::default();
        let id = Uuid::new_v4();
        let job = jobs.start("main", id, "a").unwrap();
        let second = jobs.start("main", Uuid::new_v4(), "b").unwrap();
        assert!(jobs.start("other", Uuid::new_v4(), "c").is_err());
        drop(second);
        assert!(jobs.start("other", Uuid::new_v4(), "a").is_err());
        jobs.cancel("other", id);
        assert!(!*job.cancellation.borrow());
        jobs.close_owner("main");
        assert!(*job.cancellation.borrow());
        drop(job);
        assert!(jobs.start("main", Uuid::new_v4(), "a").is_ok());
    }
}
