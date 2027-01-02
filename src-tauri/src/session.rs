use crate::{
    console_safety, driver,
    error::AppError,
    impact::{self, ImpactLimitation, RawImpact, ReadPreview, SchemaRevision},
    postgres::connection::{
        ConnectCredentials, PgConnection, commit_was_rejected, connect_with_credentials,
    },
    postgres::explain::{self, ExplainMode, ExplainPlan},
    profiles::{ConnectionProfile, Engine},
    query::{self, EventSink, QueryEvent, QueryMode, Run, SessionStatus, Stop},
    review::{IssuedReview, ReviewScope},
    sql_span,
    transaction_events::{TxEvent, TxKind, TxOutcome, TxTimeline},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Sessions(Mutex<Registry>);

#[derive(Default)]
struct Registry {
    sessions: HashMap<String, Session>,
    runs: HashMap<String, Arc<Run>>,
    owner_generations: HashMap<String, u64>,
}

struct Session {
    owner: String,
    profile_id: String,
    target: crate::targets::TargetIdentity,
    driver: SessionDriver,
    active: Option<String>,
    query_timeout: Duration,
    read_only: bool,
    timeline: Option<Arc<Mutex<TxTimeline>>>,
    review: Option<IssuedReview>,
}

#[derive(Clone)]
enum SessionDriver {
    Postgres {
        connection: Arc<PgConnection>,
        observer: Arc<SessionObserver>,
    },
    Mysql(Arc<driver::mysql::Session>),
    Sqlite(Arc<driver::sqlite::Session>),
}

impl SessionDriver {
    fn engine(&self) -> Engine {
        match self {
            Self::Postgres { .. } => Engine::Postgres,
            Self::Mysql(_) => Engine::Mysql,
            Self::Sqlite(_) => Engine::Sqlite,
        }
    }

    async fn status(&self) -> SessionStatus {
        match self {
            Self::Postgres {
                connection,
                observer,
            } => observer.status(connection).await,
            Self::Mysql(connection) => connection.status().await,
            Self::Sqlite(connection) => connection.status(),
        }
    }

    async fn cancel(&self) {
        match self {
            Self::Postgres { connection, .. } => {
                let _ = connection.cancel().await;
            }
            Self::Mysql(connection) => {
                let _ = connection.cancel().await;
            }
            Self::Sqlite(connection) => connection.interrupt(),
        }
    }

    async fn impact(
        &self,
        preview: Option<ReadPreview>,
        deadline: Instant,
    ) -> (Result<(SchemaRevision, RawImpact), AppError>, bool) {
        use tokio::time::{Instant as AsyncInstant, timeout, timeout_at};
        match self {
            Self::Postgres {
                connection,
                observer,
            } => {
                let deadline = AsyncInstant::from_std(deadline);
                let client = &connection.client;
                let status = timeout_at(deadline, observer.status(connection)).await;
                let (begin, cleanup) = match status {
                    Ok(SessionStatus::Idle) => ("BEGIN READ ONLY", "ROLLBACK"),
                    Ok(SessionStatus::InTransaction) => (
                        "SAVEPOINT rowquill_impact_read",
                        "ROLLBACK TO SAVEPOINT rowquill_impact_read; RELEASE SAVEPOINT rowquill_impact_read",
                    ),
                    Ok(SessionStatus::Disconnected) => return (Err(session_missing()), true),
                    Ok(_) => return (Err(impact::unavailable()), false),
                    Err(_) => return (Err(impact::timed_out()), false),
                };
                let Ok(Ok(())) = timeout_at(deadline, client.batch_execute(begin)).await else {
                    return (Err(impact::unavailable()), true);
                };
                let (result, timed_out) =
                    match timeout_at(deadline, impact::postgres_schema_revision(client)).await {
                        Ok(Ok(revision)) => {
                            if let Some(preview) = preview {
                                match timeout_at(
                                    deadline,
                                    impact::postgres_preview(client, &preview),
                                )
                                .await
                                {
                                    Ok(result) => (
                                        Ok((
                                            revision,
                                            result.unwrap_or_else(|_| {
                                                RawImpact::unknown(ImpactLimitation::CannotRead)
                                            }),
                                        )),
                                        false,
                                    ),
                                    Err(_) => (
                                        Ok((
                                            revision,
                                            RawImpact::unknown(ImpactLimitation::Timeout),
                                        )),
                                        true,
                                    ),
                                }
                            } else {
                                (
                                    Ok((
                                        revision,
                                        RawImpact::unknown(ImpactLimitation::UnpredictableSql),
                                    )),
                                    false,
                                )
                            }
                        }
                        Ok(Err(error)) => (Err(error), false),
                        Err(_) => (Err(impact::timed_out()), true),
                    };
                if timed_out {
                    let _ = timeout(query::CANCEL_TIMEOUT, connection.cancel()).await;
                }
                let restored = matches!(
                    timeout(query::CANCEL_TIMEOUT, client.batch_execute(cleanup)).await,
                    Ok(Ok(()))
                );
                (result, !restored)
            }
            Self::Mysql(connection) => connection.impact(preview, deadline).await,
            Self::Sqlite(connection) => connection.impact(preview, deadline).await,
        }
    }

    /// Reads one plan. The flag says whether the session can no longer be used.
    async fn explain(
        &self,
        run: &Run,
        sql: &str,
        mode: ExplainMode,
        read_only: bool,
    ) -> (Result<ExplainPlan, AppError>, bool) {
        let (root, closed) = match self {
            Self::Postgres { connection, .. } => {
                let client = &connection.client;
                let result = async {
                    if read_only {
                        client
                            .batch_execute("BEGIN READ ONLY")
                            .await
                            .map_err(|_| console_safety::read_only_session_error())?;
                    }
                    let result = if run.stop_reason() == Stop::None {
                        explain::query_plan(client, sql, mode).await
                    } else {
                        Err(explain::cancelled())
                    };
                    if read_only {
                        client
                            .batch_execute("ROLLBACK")
                            .await
                            .map_err(|_| console_safety::read_only_session_error())?;
                    }
                    result
                }
                .await;
                let closed = client.is_closed()
                    || matches!(&result, Err(error) if error.code == "read_only_session");
                return (result, closed);
            }
            Self::Mysql(connection) => connection.explain(run, sql, mode).await,
            Self::Sqlite(connection) => connection.explain(sql, mode).await,
        };
        let plan = root.map(|root| ExplainPlan {
            root,
            planning_time: None,
            execution_time: None,
            analyzed: mode == ExplainMode::Analyze,
            session_status: SessionStatus::Unknown,
        });
        (plan, closed)
    }
}

pub(crate) struct SessionObserver {
    profile: ConnectionProfile,
    password: Option<Zeroizing<String>>,
    ssh_password: Option<Zeroizing<String>>,
    identity: Option<(i32, String)>,
    connection: tokio::sync::Mutex<Option<PgConnection>>,
}

impl SessionObserver {
    pub(crate) async fn status(&self, target: &PgConnection) -> SessionStatus {
        if target.client.is_closed() {
            return SessionStatus::Disconnected;
        }
        let Some((pid, started)) = &self.identity else {
            return SessionStatus::Unknown;
        };
        let state = tokio::time::timeout(Duration::from_secs(4), async {
            let mut observer = self.connection.lock().await;
            if observer.as_ref().is_none_or(|conn| conn.client.is_closed()) {
                *observer = connect_with_credentials(&self.profile, ConnectCredentials { database: self.password.as_deref().map(String::as_str), ssh: self.ssh_password.as_deref().map(String::as_str), reuse_tunnel: true }).await.ok();
            }
            let client = &observer.as_ref()?.client;
            // CommandComplete can arrive before ReadyForQuery. Poll briefly for an idle state.
            for _ in 0..8 {
                let row = client.query_opt("SELECT state FROM pg_catalog.pg_stat_activity WHERE pid = $1 AND backend_start = $2::text::timestamptz AND datname = current_database()", &[pid, started]).await.ok()??;
                match row.get::<_, Option<String>>(0).as_deref() {
                    Some("idle") => return Some(SessionStatus::Idle),
                    Some("idle in transaction") => return Some(SessionStatus::InTransaction),
                    Some("idle in transaction (aborted)") => return Some(SessionStatus::FailedTransaction),
                    Some("active") => tokio::time::sleep(Duration::from_millis(20)).await,
                    _ => return None,
                }
            }
            None
        }).await.ok().flatten();
        state.unwrap_or_else(|| {
            if target.client.is_closed() {
                SessionStatus::Disconnected
            } else {
                SessionStatus::Unknown
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransactionAction {
    Begin,
    Commit,
    Rollback,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionReport {
    pub status: SessionStatus,
    pub error: Option<AppError>,
    pub session_closed: bool,
    pub transaction_events: Vec<TxEvent>,
}

struct SessionCommand<'a> {
    sessions: &'a Sessions,
    id: &'a str,
    token: String,
    driver: SessionDriver,
    limit: Duration,
    retire: bool,
    read_only: bool,
    timeline: Option<Arc<Mutex<TxTimeline>>>,
}

impl SessionCommand<'_> {
    fn record_transaction(
        &self,
        sql: &str,
        started: Instant,
        status: SessionStatus,
        error: Option<&AppError>,
    ) {
        if let Some(timeline) = &self.timeline {
            let outcome = match error {
                Some(error)
                    if error.code == "commit_unknown" || status == SessionStatus::Disconnected =>
                {
                    TxOutcome::Unknown
                }
                Some(_) => TxOutcome::Failed,
                None => TxOutcome::Succeeded,
            };
            timeline
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .record(
                    TxKind::from_sql(sql, self.driver.engine()),
                    outcome,
                    status,
                    started.elapsed(),
                );
        }
    }

    fn timeline_events(&self) -> Vec<TxEvent> {
        self.timeline
            .as_ref()
            .and_then(|timeline| {
                timeline
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .latest()
                    .cloned()
            })
            .into_iter()
            .collect()
    }

    /// Lets `cancel_explain` and closing the session stop this command.
    fn stoppable(&self, owner: &str) -> Result<Arc<Run>, AppError> {
        let run = Arc::new(Run::new(
            self.token.clone(),
            owner.to_owned(),
            self.limit,
            Box::new(|_| true),
        ));
        let mut registry = self.sessions.registry();
        if !registry.sessions.contains_key(self.id) {
            return Err(session_missing());
        }
        registry.runs.insert(self.token.clone(), run.clone());
        Ok(run)
    }
}

impl Drop for SessionCommand<'_> {
    fn drop(&mut self) {
        let mut registry = self.sessions.registry();
        registry.runs.remove(&self.token);
        if let Some(session) = registry.sessions.get_mut(self.id)
            && session.active.as_ref() == Some(&self.token)
        {
            if self.retire {
                registry.sessions.remove(self.id);
            } else {
                session.active = None;
            }
        }
    }
}

fn production_transaction() -> AppError {
    AppError::new(
        "production_transaction",
        "Unlock production to read inside this transaction, or finish it first. You can also open another console.",
        false,
    )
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
        self.open_with_credentials(
            owner,
            profile,
            ConnectCredentials {
                database: password,
                ..Default::default()
            },
            preview,
        )
        .await
    }

    pub(crate) fn owner_generation(&self, owner: &str) -> u64 {
        self.registry()
            .owner_generations
            .get(owner)
            .copied()
            .unwrap_or_default()
    }

    pub async fn open_with_credentials(
        &self,
        owner: &str,
        profile: &ConnectionProfile,
        credentials: ConnectCredentials<'_>,
        preview: bool,
    ) -> Result<String, AppError> {
        self.open_for_generation(
            owner,
            self.owner_generation(owner),
            profile,
            credentials,
            preview,
            None,
        )
        .await
    }

    pub(crate) async fn open_for_generation(
        &self,
        owner: &str,
        generation: u64,
        profile: &ConnectionProfile,
        credentials: ConnectCredentials<'_>,
        preview: bool,
        safety: Option<&crate::write_policy::Safety>,
    ) -> Result<String, AppError> {
        profile.validate()?;
        let file_before =
            (profile.engine == Engine::Sqlite).then(|| crate::targets::sqlite(profile));
        let driver = match profile.engine {
            Engine::Postgres => Self::open_postgres(profile, credentials, preview).await?,
            Engine::Mysql => SessionDriver::Mysql(Arc::new(
                driver::mysql::Session::open(profile, credentials.database, preview).await?,
            )),
            Engine::Sqlite => SessionDriver::Sqlite(Arc::new(
                driver::sqlite::Session::open(profile, preview).await?,
            )),
        };
        let target = match &driver {
            SessionDriver::Postgres { connection, .. } => {
                crate::targets::postgres(&connection.client, profile).await
            }
            SessionDriver::Mysql(connection) => connection.target_identity(profile).await,
            SessionDriver::Sqlite(_) => {
                let target = crate::targets::sqlite(profile);
                if file_before.as_ref() != Some(&target) {
                    return Err(crate::write_policy::target_changed());
                }
                target
            }
        };
        if let Some(safety) = safety {
            safety.observe(profile, &target)?;
        }
        let id = Uuid::new_v4().to_string();
        let mut registry = self.registry();
        if registry
            .owner_generations
            .get(owner)
            .copied()
            .unwrap_or_default()
            != generation
        {
            return Err(session_missing());
        }
        registry.sessions.insert(
            id.clone(),
            Session {
                owner: owner.into(),
                profile_id: profile.id.clone(),
                target,
                driver,
                active: None,
                query_timeout: Duration::from_secs(profile.query_timeout_seconds.into()),
                read_only: preview,
                timeline: (!preview).then(|| Arc::new(Mutex::new(TxTimeline::new(id.clone())))),
                review: None,
            },
        );
        Ok(id)
    }

    pub(crate) fn verify_target(
        &self,
        owner: &str,
        id: &str,
        profile: &ConnectionProfile,
        safety: &crate::write_policy::Safety,
    ) -> Result<crate::targets::TargetIdentity, AppError> {
        let identity = self
            .registry()
            .sessions
            .get(id)
            .filter(|session| session.owner == owner && session.profile_id == profile.id)
            .map(|session| session.target.clone())
            .ok_or_else(session_missing)?;
        if profile.engine == Engine::Sqlite && crate::targets::sqlite(profile) != identity {
            safety.invalidate(&profile.id);
            return Err(crate::write_policy::target_changed());
        }
        if !identity.describes(profile) {
            return Err(crate::write_policy::target_changed());
        }
        safety.observe(profile, &identity)?;
        Ok(identity)
    }

    async fn open_postgres(
        profile: &ConnectionProfile,
        credentials: ConnectCredentials<'_>,
        preview: bool,
    ) -> Result<SessionDriver, AppError> {
        let connection = Arc::new(connect_with_credentials(profile, credentials).await?);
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
        let identity = tokio::time::timeout(Duration::from_secs(1), connection.client.query_opt(
            "SELECT pid, backend_start::text FROM pg_catalog.pg_stat_activity WHERE pid = pg_backend_pid()", &[]))
            .await.ok().and_then(Result::ok).flatten()
            .and_then(|row| Some((row.get(0), row.get::<_, Option<String>>(1)?)));
        let observer = Arc::new(SessionObserver {
            profile: profile.clone(),
            password: credentials
                .database
                .map(|value| Zeroizing::new(value.to_owned())),
            ssh_password: credentials
                .ssh
                .map(|value| Zeroizing::new(value.to_owned())),
            identity,
            connection: Default::default(),
        });
        Ok(SessionDriver::Postgres {
            connection,
            observer,
        })
    }

    pub fn start(
        self: &Arc<Self>,
        owner: &str,
        session_id: &str,
        run_id: String,
        sql: String,
        send: EventSink,
    ) -> Result<(), AppError> {
        self.start_mode(owner, session_id, run_id, sql, QueryMode::Statement, send)
    }

    pub fn start_mode(
        self: &Arc<Self>,
        owner: &str,
        session_id: &str,
        run_id: String,
        sql: String,
        mode: QueryMode,
        send: EventSink,
    ) -> Result<(), AppError> {
        self.start_mode_with_history(owner, session_id, run_id, sql, mode, (send, None))
    }

    pub(crate) fn start_mode_with_history(
        self: &Arc<Self>,
        owner: &str,
        session_id: &str,
        run_id: String,
        sql: String,
        mode: QueryMode,
        output: (EventSink, Option<crate::run_history::HistoryStart>),
    ) -> Result<(), AppError> {
        self.start_mode_guarded(
            owner, session_id, run_id, sql, mode, output, None, false, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_mode_guarded(
        self: &Arc<Self>,
        owner: &str,
        session_id: &str,
        run_id: String,
        sql: String,
        mode: QueryMode,
        (send, history): (EventSink, Option<crate::run_history::HistoryStart>),
        permit: Option<crate::write_policy::WritePermit>,
        guarded_read_only: bool,
        review: Option<(&str, &ReviewScope)>,
    ) -> Result<(), AppError> {
        if Uuid::parse_str(&run_id).is_err() || sql.len() > 8 * 1024 * 1024 {
            return Err(AppError::new(
                "invalid_run",
                "The run ID or SQL size is invalid.",
                false,
            ));
        }
        let (driver, engine, ranges, by_mode, run, read_only, permit) = {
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
            let engine = session.driver.engine();
            // Only the server knows whether MySQL reads a backslash as an escape in this session.
            let by_mode =
                engine == Engine::Mysql && matches!(mode, QueryMode::Script) && sql.contains('\\');
            let ranges = match mode {
                QueryMode::Script if by_mode => vec![],
                QueryMode::Script => sql_span::script_ranges(&sql, engine)?,
                QueryMode::Statement => {
                    if engine == Engine::Postgres {
                        sql_span::validate_single_query(&sql)?;
                    } else if sql.trim().is_empty() {
                        return Err(AppError::new(
                            "no_statement",
                            "Place the cursor in a SQL statement or select one.",
                            false,
                        ));
                    }
                    std::iter::once(0..sql.len()).collect()
                }
            };
            let schema = review
                .map(|(id, scope)| {
                    IssuedReview::consume(&mut session.review, id, scope, Instant::now())
                })
                .transpose()?;
            let operation = match mode {
                QueryMode::Statement => crate::audit::Operation::Sql,
                QueryMode::Script => crate::audit::Operation::Script,
            };
            // A guarded read is not a write, so it leaves no audit entry.
            let permit = if guarded_read_only {
                permit
            } else {
                permit.map(|permit| permit.begin(operation)).transpose()?
            };
            if schema.is_some()
                && let Some(permit) = &permit
            {
                permit.record_review()?;
            }
            session.review = None;
            session.active = Some(run_id.clone());
            let driver = session.driver.clone();
            let read_only = session.read_only;
            let run = Arc::new(
                Run::new(
                    run_id.clone(),
                    owner.to_owned(),
                    session.query_timeout,
                    send,
                )
                .with_timeline(session.timeline.clone())
                .with_write_permit(permit.clone().filter(|_| !guarded_read_only))
                .with_review_schema(schema),
            );
            registry.runs.insert(run_id.clone(), run.clone());
            (driver, engine, ranges, by_mode, run, read_only, permit)
        };
        let history = history.and_then(|start| match start.workspace.begin_run(&start, &run_id) {
            Ok(()) => Some(start.workspace),
            Err(_) => {
                eprintln!("RowQuill could not write query history.");
                None
            }
        });
        let session_id = session_id.to_owned();
        let sessions = self.clone();
        tokio::spawn(async move {
            let (mut finished, close) = query::contained(&run, async {
                let refuse = |error, closed| {
                    let finished = query::finished(
                        &run,
                        query::RunStatus::Failed,
                        std::time::Instant::now(),
                        &query::Progress::default(),
                        Some(error),
                        closed,
                    );
                    (finished, closed)
                };
                let rollback = console_safety::only_rollback(engine, &sql);
                if read_only
                    && !rollback
                    && let Err(error) = console_safety::require_read_only(engine, &sql)
                {
                    return refuse(error, false);
                }
                // Servers cannot start a read-only transaction inside the one the user holds open.
                let joins_transaction = guarded_read_only
                    && !read_only
                    && engine != Engine::Sqlite
                    && driver.status().await != SessionStatus::Idle;
                if joins_transaction && permit.as_ref().is_none_or(|permit| permit.check().is_err())
                {
                    return refuse(production_transaction(), false);
                }
                if guarded_read_only && !joins_transaction {
                    run.skip_transaction_events();
                }
                let read_only = (read_only || guarded_read_only && !joins_transaction) && !rollback;
                let ranges = match &driver {
                    SessionDriver::Mysql(connection) if by_mode => {
                        let Some(escapes) = connection.backslash_escapes().await else {
                            return refuse(session_missing(), true);
                        };
                        match sql_span::mysql_script_ranges(&sql, escapes) {
                            Ok(ranges) => ranges,
                            Err(error) => return refuse(error, false),
                        }
                    }
                    _ => ranges,
                };
                run.begin_execution();
                match &driver {
                    SessionDriver::Postgres {
                        connection,
                        observer,
                    } => query::execute(connection, observer, &run, &sql, &ranges, read_only).await,
                    SessionDriver::Mysql(connection) => {
                        connection.execute(&run, &sql, &ranges, read_only).await
                    }
                    SessionDriver::Sqlite(connection) => {
                        connection.execute(run.clone(), sql, ranges).await
                    }
                }
            })
            .await;
            if let Some(error) = run.dispatch_error()
                && let QueryEvent::Finished {
                    status,
                    error: problem,
                    ..
                } = &mut finished
            {
                *status = query::RunStatus::Failed;
                *problem = Some(error);
            }
            let state = if matches!(&finished, QueryEvent::Finished { error: Some(error), .. } if error.code == "commit_unknown")
            {
                SessionStatus::Unknown
            } else if close {
                SessionStatus::Disconnected
            } else {
                driver.status().await
            };
            let close = close || state == SessionStatus::Disconnected;
            if let QueryEvent::Finished {
                session_status,
                session_closed,
                status,
                error,
                ..
            } = &mut finished
            {
                *session_status = Some(state);
                *session_closed = close;
                let outcome = match *status {
                    query::RunStatus::Succeeded => TxOutcome::Succeeded,
                    query::RunStatus::Cancelled => TxOutcome::Cancelled,
                    query::RunStatus::Disconnected => TxOutcome::Unknown,
                    query::RunStatus::Failed
                        if error.as_ref().is_some_and(|error| error.code == "internal") =>
                    {
                        TxOutcome::Unknown
                    }
                    query::RunStatus::Failed => TxOutcome::Failed,
                };
                run.finish_pending_transaction(state, outcome);
            }
            if let Some(workspace) = history {
                let (attempted, succeeded) = run.statement_counts();
                if let Some(summary) =
                    crate::run_history::RunSummary::from_finished(&finished, attempted, succeeded)
                    && workspace.finish_run(&run_id, &summary).is_err()
                {
                    eprintln!("RowQuill could not finalize query history.");
                }
            }
            if let Some(permit) = &permit
                && let QueryEvent::Finished {
                    status,
                    affected_rows,
                    error,
                    ..
                } = &finished
            {
                use crate::audit::Outcome;
                let outcome = match status {
                    query::RunStatus::Succeeded => Outcome::Succeeded,
                    query::RunStatus::Cancelled => Outcome::Cancelled,
                    query::RunStatus::Disconnected => Outcome::Unknown,
                    query::RunStatus::Failed
                        if error
                            .as_ref()
                            .is_some_and(|error| error.code == "commit_unknown") =>
                    {
                        Outcome::Unknown
                    }
                    query::RunStatus::Failed => Outcome::Failed,
                };
                if let Err(error) = permit.finish(
                    outcome,
                    affected_rows.as_deref().and_then(|rows| rows.parse().ok()),
                ) {
                    run.emit(QueryEvent::Message {
                        run_id: run_id.clone(),
                        message: error.message,
                    });
                }
            }
            {
                let mut registry = sessions.registry();
                registry.runs.remove(&run_id);
                if close {
                    registry.sessions.remove(&session_id);
                } else if let Some(session) = registry.sessions.get_mut(&session_id) {
                    session.active = None;
                }
            }
            drop(driver);
            run.emit(finished);
        });
        Ok(())
    }

    pub(crate) async fn prepare_console_review(
        self: &Arc<Self>,
        owner: &str,
        id: &str,
        scope: ReviewScope,
        plan: Option<ReadPreview>,
        permit: &crate::write_policy::WritePermit,
    ) -> Result<(String, u64, RawImpact), AppError> {
        let mut command = self.reserve(owner, id)?;
        self.clear_console_review(id);
        let now = Instant::now();
        let deadline = now + command.limit.min(Duration::from_secs(5));
        let deadline = permit
            .deadline()
            .map_or(deadline, |lease| lease.min(deadline));
        let (result, closed) = command.driver.impact(plan, deadline).await;
        command.retire = closed;
        if closed {
            return Err(session_missing());
        }
        let (schema, impact) = result?;
        permit.check()?;
        let now = Instant::now();
        let issued = IssuedReview::new(scope, schema, permit.deadline(), now)?;
        let (review_id, remaining) = issued.receipt(now);
        {
            let mut registry = self.registry();
            let session = registry.sessions.get_mut(id).ok_or_else(session_missing)?;
            session.review = Some(issued);
        }
        let sessions = Arc::downgrade(self);
        let id = id.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(remaining + 1)).await;
            if let Some(sessions) = sessions.upgrade()
                && let Some(session) = sessions.registry().sessions.get_mut(&id)
                && session
                    .review
                    .as_ref()
                    .is_some_and(|review| review.expired(Instant::now()))
            {
                session.review = None;
            }
        });
        Ok((review_id, remaining, impact))
    }

    fn clear_console_review(&self, id: &str) {
        if let Some(session) = self.registry().sessions.get_mut(id) {
            session.review = None;
        }
    }

    fn reserve<'a>(&'a self, owner: &str, id: &'a str) -> Result<SessionCommand<'a>, AppError> {
        let mut registry = self.registry();
        let session = registry
            .sessions
            .get_mut(id)
            .filter(|session| session.owner == owner)
            .ok_or_else(session_missing)?;
        if session.active.is_some() {
            return Err(AppError::new(
                "session_busy",
                "Wait for the current query to finish.",
                true,
            ));
        }
        let token = Uuid::new_v4().to_string();
        session.active = Some(token.clone());
        Ok(SessionCommand {
            sessions: self,
            id,
            token,
            driver: session.driver.clone(),
            limit: session.query_timeout,
            retire: true,
            read_only: session.read_only,
            timeline: session.timeline.clone(),
        })
    }

    /// Finds the statement at the caret. Only the server knows how a MySQL session reads a backslash.
    pub async fn resolve_statement(
        &self,
        owner: &str,
        id: &str,
        text: &str,
        selection: sql_span::TextSelection,
    ) -> Result<sql_span::StatementSpan, AppError> {
        let mut command = self.reserve(owner, id)?;
        command.retire = false;
        let escapes = match &command.driver {
            SessionDriver::Mysql(connection) if text.contains('\\') => {
                connection.backslash_escapes().await
            }
            _ => None,
        };
        sql_span::resolve_with_escapes(text, selection, command.driver.engine(), escapes)
    }

    pub async fn transaction_action(
        &self,
        owner: &str,
        id: &str,
        action: TransactionAction,
        confirm_unknown: bool,
    ) -> Result<TransactionReport, AppError> {
        self.transaction_action_guarded(owner, id, action, confirm_unknown, None)
            .await
    }

    pub(crate) async fn transaction_action_guarded(
        &self,
        owner: &str,
        id: &str,
        action: TransactionAction,
        confirm_unknown: bool,
        permit: Option<&crate::write_policy::WritePermit>,
    ) -> Result<TransactionReport, AppError> {
        let mut command = self.reserve(owner, id)?;
        self.clear_console_review(id);
        let SessionDriver::Postgres {
            connection,
            observer,
        } = &command.driver
        else {
            command.retire = false;
            return Err(driver::unsupported());
        };
        if command.read_only && !matches!(action, TransactionAction::Rollback) {
            command.retire = false;
            return Err(console_safety::read_only_error());
        }
        if matches!(action, TransactionAction::Commit) {
            let error = match observer.status(connection).await {
                SessionStatus::Unknown if !confirm_unknown => Some(AppError::new(
                    "transaction_unknown",
                    "Confirm committing a transaction whose state could not be verified.",
                    false,
                )),
                SessionStatus::FailedTransaction => Some(AppError::new(
                    "transaction_failed",
                    "Roll back the failed transaction before starting a new one.",
                    false,
                )),
                _ => None,
            };
            if let Some(error) = error {
                command.retire = false;
                return Err(error);
            }
        }
        let sql = match action {
            TransactionAction::Begin => "BEGIN",
            TransactionAction::Commit => "COMMIT",
            TransactionAction::Rollback => "ROLLBACK",
        };
        if let Some(permit) = permit
            && let Err(error) = permit.check()
        {
            command.retire = false;
            return Err(error);
        }
        let started = Instant::now();
        let result =
            tokio::time::timeout(Duration::from_secs(15), connection.client.simple_query(sql))
                .await;
        let (status, error) = match result {
            Ok(Ok(_)) => (observer.status(connection).await, None),
            Ok(Err(error))
                if error.as_db_error().is_some()
                    && !error.is_closed()
                    && (!matches!(action, TransactionAction::Commit)
                        || commit_was_rejected(&error)) =>
            {
                (
                    observer.status(connection).await,
                    Some(crate::postgres::table::table_error(error)),
                )
            }
            _ if matches!(action, TransactionAction::Commit) => (
                SessionStatus::Unknown,
                Some(AppError::new(
                    "commit_unknown",
                    "PostgreSQL did not confirm the commit. Verify the database before retrying.",
                    false,
                )),
            ),
            _ => (SessionStatus::Disconnected, Some(session_missing())),
        };
        let closed = error
            .as_ref()
            .is_some_and(|error| error.code == "commit_unknown")
            || status == SessionStatus::Disconnected;
        command.retire = closed;
        command.record_transaction(sql, started, status, error.as_ref());
        Ok(TransactionReport {
            status,
            error,
            session_closed: closed,
            transaction_events: command.timeline_events(),
        })
    }

    pub async fn explain(
        &self,
        owner: &str,
        id: &str,
        sql: &str,
        mode: ExplainMode,
        confirmed: bool,
    ) -> Result<ExplainPlan, AppError> {
        self.explain_guarded(owner, id, sql, mode, confirmed, false, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn explain_guarded(
        &self,
        owner: &str,
        id: &str,
        sql: &str,
        mode: ExplainMode,
        confirmed: bool,
        protected_read: bool,
        permit: Option<&crate::write_policy::WritePermit>,
    ) -> Result<ExplainPlan, AppError> {
        explain::validate_request(sql, mode, confirmed)?;
        let mut command = self.reserve(owner, id)?;
        if mode == ExplainMode::Analyze {
            self.clear_console_review(id);
        }
        if command.read_only {
            let allowed = if mode == ExplainMode::Analyze {
                Err(console_safety::read_only_error())
            } else {
                console_safety::require_read_only(command.driver.engine(), sql)
            };
            if let Err(error) = allowed {
                command.retire = false;
                return Err(error);
            }
        }
        command.retire = false;
        let idle = !protected_read || command.driver.status().await == SessionStatus::Idle;
        if !idle && mode == ExplainMode::Analyze {
            return Err(production_transaction());
        }
        let driver = command.driver.clone();
        let sql = if driver.engine() == Engine::Postgres {
            explain::explain_sql(sql, mode)?
        } else {
            sql.to_owned()
        };
        let run = command.stoppable(owner)?;
        if let Some(permit) = permit {
            permit.check()?;
        }
        command.retire = true;
        let plan = driver.explain(
            &run,
            &sql,
            mode,
            command.read_only || protected_read && idle,
        );
        tokio::pin!(plan);
        let stopped = tokio::select! {
            biased;
            _ = run.stopped() => explain::cancelled(),
            (result, closed) = &mut plan => {
                command.retire = closed;
                let mut plan = result?;
                plan.session_status = driver.status().await;
                return Ok(plan);
            }
            _ = tokio::time::sleep(command.limit) => {
                run.stop(Stop::Timeout);
                explain::timed_out(command.limit)
            }
        };
        // A late cancel can reach the next statement, so the session stays retired.
        let _ = tokio::join!(
            tokio::time::timeout(query::CANCEL_TIMEOUT, driver.cancel()),
            tokio::time::timeout(query::CANCEL_TIMEOUT, &mut plan)
        );
        Err(stopped)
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

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn read_only(&self, owner: &str, session_id: &str) -> Result<bool, AppError> {
        self.registry()
            .sessions
            .get(session_id)
            .filter(|session| session.owner == owner)
            .map(|session| session.read_only)
            .ok_or_else(session_missing)
    }

    pub fn alive(&self, owner: &str, id: &str) -> bool {
        let mut registry = self.registry();
        let Some(session) = registry
            .sessions
            .get(id)
            .filter(|session| session.owner == owner)
        else {
            return false;
        };
        if matches!(&session.driver, SessionDriver::Postgres { connection, .. } if connection.client.is_closed())
            && session.active.is_none()
        {
            registry.sessions.remove(id);
            return false;
        }
        true
    }

    #[cfg(feature = "desktop")]
    pub(crate) async fn probe_alive(&self, owner: &str, id: &str) -> bool {
        if !self.alive(owner, id) {
            return false;
        }
        let mysql = {
            let registry = self.registry();
            registry.sessions.get(id).and_then(|session| {
                let SessionDriver::Mysql(connection) = &session.driver else {
                    return None;
                };
                let status = session.timeline.as_ref()?.lock().ok()?.latest()?.status;
                (session.active.is_none() && status == SessionStatus::InTransaction)
                    .then(|| connection.clone())
            })
        };
        let Some(mysql) = mysql else {
            return self.alive(owner, id);
        };
        if mysql.ping().await {
            return self.alive(owner, id);
        }
        let mut registry = self.registry();
        if registry
            .sessions
            .get(id)
            .is_some_and(|session| session.active.is_some())
        {
            return true;
        }
        registry.sessions.remove(id);
        false
    }

    pub async fn transaction_status(&self, owner: &str, id: &str) -> SessionStatus {
        let observer = {
            let registry = self.registry();
            let Some(session) = registry
                .sessions
                .get(id)
                .filter(|session| session.owner == owner)
            else {
                return SessionStatus::Disconnected;
            };
            if session.active.is_some() {
                return SessionStatus::Unknown;
            }
            session.driver.clone()
        };
        observer.status().await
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

    /// Stops the plan this session is reading. An explain has no run ID of its own.
    pub fn cancel_explain(&self, owner: &str, id: &str) -> Result<(), AppError> {
        let registry = self.registry();
        let Some(session) = registry.sessions.get(id) else {
            return Ok(());
        };
        if session.owner != owner {
            return Err(session_missing());
        }
        if let Some(run) = session.active.as_ref().and_then(|id| registry.runs.get(id)) {
            run.stop(Stop::Cancel);
        }
        Ok(())
    }

    pub fn close_owner(&self, owner: &str) {
        let mut registry = self.registry();
        let registry = &mut *registry;
        *registry
            .owner_generations
            .entry(owner.to_owned())
            .or_default() += 1;
        registry.sessions.retain(|_, session| {
            if session.owner != owner {
                return true;
            }
            if let Some(run) = session.active.as_ref().and_then(|id| registry.runs.get(id)) {
                run.stop(Stop::Close);
            }
            false
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_previous_page_cannot_register_a_session_after_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reload.sqlite");
        rusqlite::Connection::open(&path).unwrap();
        let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4().to_string(), "label": "SQLite", "engine": "sqlite",
            "database": "main", "sqlitePath": path, "environment": "local", "saveHistory": false
        }))
        .unwrap();
        let sessions = Sessions::default();
        let generation = sessions.owner_generation("window");
        sessions.close_owner("window");
        let stale = sessions
            .open_for_generation(
                "window",
                generation,
                &profile,
                Default::default(),
                false,
                None,
            )
            .await;
        assert_eq!(stale.unwrap_err().code, "session_closed");
        let fresh = sessions.open("window", &profile, None).await.unwrap();
        assert!(sessions.alive("window", &fresh));
    }
}
