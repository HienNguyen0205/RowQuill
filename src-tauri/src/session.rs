use crate::{
    error::AppError,
    postgres::connection::{PgConnection, connect},
    profiles::ConnectionProfile,
    query::{self, EventSink, Run, Stop},
    sql_span,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};
use uuid::Uuid;

#[derive(Default)]
pub struct Sessions(Mutex<Registry>);

#[derive(Default)]
struct Registry {
    sessions: HashMap<String, Session>,
    runs: HashMap<String, Arc<Run>>,
}

struct Session {
    owner: String,
    profile_id: String,
    connection: Arc<PgConnection>,
    active: Option<String>,
}

fn session_missing() -> AppError {
    AppError::new(
        "session_closed",
        "This console has an expired session. Reopen it before running again.",
        true,
    )
}

impl Sessions {
    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub async fn open(
        &self,
        owner: &str,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<String, AppError> {
        self.open_with_mode(owner, profile, password, false).await
    }

    pub async fn open_with_mode(
        &self,
        owner: &str,
        profile: &ConnectionProfile,
        password: Option<&str>,
        preview: bool,
    ) -> Result<String, AppError> {
        let connection = Arc::new(connect(profile, password).await?);
        if preview {
            tokio::time::timeout(
                std::time::Duration::from_secs(10),
                connection
                    .client
                    .batch_execute("SET default_transaction_read_only = on"),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| {
                AppError::new(
                    "preview_session",
                    "Could not start a read-only preview session.",
                    true,
                )
            })?;
        }
        let id = Uuid::new_v4().to_string();
        self.registry().sessions.insert(
            id.clone(),
            Session {
                owner: owner.into(),
                profile_id: profile.id.clone(),
                connection,
                active: None,
            },
        );
        Ok(id)
    }

    pub fn start(
        self: &Arc<Self>,
        owner: &str,
        session_id: &str,
        run_id: String,
        sql: String,
        send: EventSink,
    ) -> Result<(), AppError> {
        if Uuid::parse_str(&run_id).is_err() || sql.len() > 8 * 1024 * 1024 {
            return Err(AppError::new(
                "invalid_run",
                "The run ID or SQL size is invalid.",
                false,
            ));
        }
        sql_span::validate_single_query(&sql)?;
        let (connection, run) = {
            let mut registry = self.registry();
            if registry.runs.contains_key(&run_id) {
                return Err(AppError::new(
                    "invalid_run",
                    "This run ID is already in use.",
                    false,
                ));
            }
            let session = registry
                .sessions
                .get_mut(session_id)
                .filter(|session| session.owner == owner)
                .ok_or_else(session_missing)?;
            if session.active.is_some() {
                return Err(AppError::new(
                    "session_busy",
                    "This console already has a query in progress.",
                    true,
                ));
            }
            session.active = Some(run_id.clone());
            let connection = session.connection.clone();
            let run = Arc::new(Run::new(run_id.clone(), owner.to_owned(), send));
            registry.runs.insert(run_id.clone(), run.clone());
            (connection, run)
        };
        let session_id = session_id.to_owned();
        let sessions = self.clone();
        tokio::spawn(async move {
            let (finished, close) = query::execute(&connection, &run, &sql).await;
            {
                let mut registry = sessions.registry();
                registry.runs.remove(&run_id);
                if close {
                    registry.sessions.remove(&session_id);
                } else if let Some(session) = registry.sessions.get_mut(&session_id) {
                    session.active = None;
                }
            }
            drop(connection);
            run.emit(finished);
        });
        Ok(())
    }

    pub fn ack(&self, owner: &str, run_id: &str, sequence: u32) {
        if let Some(run) = self
            .registry()
            .runs
            .get(run_id)
            .filter(|run| run.owner == owner)
        {
            run.ack(sequence);
        }
    }

    pub fn profile_id(&self, owner: &str, session_id: &str) -> Result<String, AppError> {
        self.registry()
            .sessions
            .get(session_id)
            .filter(|session| session.owner == owner)
            .map(|session| session.profile_id.clone())
            .ok_or_else(session_missing)
    }

    pub fn cancel(&self, owner: &str, run_id: &str) -> Result<(), AppError> {
        if let Some(run) = self.registry().runs.get(run_id) {
            if run.owner != owner {
                return Err(session_missing());
            }
            run.stop(Stop::Cancel);
        }
        Ok(())
    }

    pub fn close(&self, owner: &str, id: &str) -> Result<(), AppError> {
        let mut registry = self.registry();
        if registry
            .sessions
            .get(id)
            .is_some_and(|session| session.owner != owner)
        {
            return Err(session_missing());
        }
        if let Some(run) = registry
            .sessions
            .remove(id)
            .and_then(|session| session.active)
            .and_then(|id| registry.runs.get(&id))
        {
            run.stop(Stop::Close);
        }
        Ok(())
    }
}
