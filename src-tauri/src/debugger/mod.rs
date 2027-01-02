mod routine;

use crate::{
    catalog::ObjectRef,
    error::AppError,
    postgres::connection::{ConnectCredentials, PgConnection, connect_with_credentials},
    profiles::ConnectionProfile,
};
pub use routine::{Argument, PreparedRoutine, RoutinePreview};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, time::Duration};
use tokio::{
    sync::{broadcast, mpsc, watch},
    time::timeout,
};
use tokio_postgres::{Client, Row, types::ToSql};

const SETUP_TIMEOUT: Duration = Duration::from_secs(20);
const STEP_TIMEOUT: Duration = Duration::from_secs(60);
const PAUSE_TIMEOUT: Duration = Duration::from_secs(300);
const CONTROL_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_VARIABLES: usize = 100;
const MAX_VALUE_LENGTH: i32 = 1_000;
const MAX_BREAKPOINTS: usize = 32;
const MAX_ARGUMENT_BYTES: usize = 32 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRequest {
    pub arguments: Vec<Option<String>>,
    pub breakpoints: Vec<u32>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    Continue,
    StepOver,
    ToggleBreakpoint { line: u32 },
}

pub struct Controls {
    pub commands: mpsc::Receiver<Action>,
    pub cancelled: watch::Receiver<bool>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    pub name: String,
    pub data_type: String,
    pub declaration_line: i32,
    pub value: Option<String>,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    Running,
    Paused {
        line: u32,
        variables: Vec<Variable>,
        variables_limited: bool,
        breakpoints: Vec<u32>,
    },
    Finished,
    Stopped,
    Failed {
        error: AppError,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum DebugEnd {
    Finished,
    Stopped,
}

pub(super) fn issue(code: &'static str, message: &str) -> AppError {
    AppError::new(code, message, true)
}

fn routine_error(error: tokio_postgres::Error) -> AppError {
    if let Some(database) = error.as_db_error() {
        let mut failure = issue("debug_failed", database.message());
        failure.details = Some(format!("SQLSTATE {}", database.code().code()));
        failure
    } else {
        server_error(error)
    }
}

pub(super) fn server_error(error: tokio_postgres::Error) -> AppError {
    let Some(code) = error.code() else {
        return issue(
            "debug_connection",
            "The PostgreSQL debugger connection closed.",
        );
    };
    match code.code() {
        "42501" => issue(
            "debug_permission",
            "This role lacks permission to use the debugger or run this routine.",
        ),
        "55000" | "58P01" | "42883" => issue(
            "debug_extension",
            "The debugger extension is unavailable or changed. Check its installation and reopen the tool.",
        ),
        _ => {
            let mut problem = issue(
                "debug_postgres",
                "PostgreSQL could not complete this debugger operation.",
            );
            problem.details = Some(format!("SQLSTATE {}", code.code()));
            problem
        }
    }
}

fn cancelled() -> AppError {
    issue("debug_cancelled", "The debugger was stopped.")
}

fn timed_out() -> AppError {
    issue(
        "debug_timeout",
        "The PostgreSQL debugger timed out. Start a new debug session.",
    )
}

async fn bounded<T>(
    duration: Duration,
    signal: &mut watch::Receiver<bool>,
    future: impl std::future::Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    if *signal.borrow() {
        return Err(cancelled());
    }
    tokio::select! {
        biased;
        _ = signal.changed() => Err(cancelled()),
        result = timeout(duration, future) => result.map_err(|_| timed_out())?,
    }
}

pub async fn inspect(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    object: &ObjectRef,
) -> Result<PreparedRoutine, AppError> {
    routine::validate_ref(profile, object)?;
    timeout(
        Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 10),
        async {
            let connection = connect_with_credentials(profile, credentials).await?;
            routine::inspect(&connection.client, object).await
        },
    )
    .await
    .map_err(|_| timed_out())?
}

struct TargetIdentity {
    pid: i32,
    tag: String,
    server: String,
}

const TARGET_MATCH: &str = "pid = $1 AND application_name = $2 AND
    datname = pg_catalog.current_database() AND usename = CURRENT_USER AND backend_type = 'client backend'";

const SERVER_ID: &str =
    "pg_catalog.concat_ws('/', pg_catalog.inet_server_addr(), pg_catalog.inet_server_port(),
    EXTRACT(EPOCH FROM pg_catalog.pg_postmaster_start_time()))";

struct Pair {
    target: PgConnection,
    proxy: PgConnection,
    identity: TargetIdentity,
}

impl Pair {
    async fn open(
        profile: &ConnectionProfile,
        credentials: ConnectCredentials<'_>,
        prepared: &PreparedRoutine,
        permit: Option<&crate::write_policy::WritePermit>,
    ) -> Result<Self, AppError> {
        let (target, proxy) = tokio::try_join!(
            connect_with_credentials(profile, credentials),
            connect_with_credentials(profile, credentials)
        )?;
        if let Some(permit) = permit {
            permit.verify_target(&crate::targets::postgres(&target.client, profile).await)?;
        }
        let tag = format!("RowQuill debug target {}", uuid::Uuid::new_v4());
        let row = target.client.query_one(
            &format!("SELECT pg_catalog.pg_backend_pid(), {SERVER_ID} WHERE pg_catalog.set_config('application_name', $1, false) = $1"),
            &[&tag],
        ).await.map_err(server_error)?;
        let pid: i32 = row.get(0);
        let server: String = row.get(1);
        proxy
            .client
            // The extension looks up its own composite types with unqualified names.
            .batch_execute(&format!(
                "SET application_name = 'RowQuill debug controller'; SET search_path = pg_catalog, {}",
                prepared.adapter
            ))
            .await
            .map_err(server_error)?;
        let same_backend: bool = proxy
            .client
            .query_one(
                &format!(
                    "SELECT {SERVER_ID} = $3 AND EXISTS (SELECT FROM pg_catalog.pg_stat_activity WHERE {TARGET_MATCH})"
                ),
                &[&pid, &tag, &server],
            )
            .await
            .map_err(server_error)?
            .get(0);
        if !same_backend {
            return Err(issue(
                "debug_connection",
                "Both debugger connections must reach the same PostgreSQL server and database.",
            ));
        }
        target.client.batch_execute(
            "BEGIN; SET LOCAL client_min_messages = NOTICE; SET LOCAL lock_timeout = '8s'; SET LOCAL statement_timeout = '1h'",
        ).await.map_err(server_error)?;
        if routine::inspect(&target.client, &prepared.object).await? != *prepared {
            return Err(issue(
                "debug_changed",
                "The routine changed. Reopen the debugger to review its current source.",
            ));
        }
        if let Some(permit) = permit {
            permit.check()?;
        }
        target
            .client
            .query_one(
                &format!("SELECT {}.pldbg_oid_debug($1)", prepared.adapter),
                &[&prepared.oid],
            )
            .await
            .map_err(server_error)?;
        Ok(Self {
            target,
            proxy,
            identity: TargetIdentity { pid, tag, server },
        })
    }

    async fn breakpoint(
        &self,
        schema: &str,
        handle: i32,
        action: &str,
    ) -> Result<Option<Row>, AppError> {
        self.proxy
            .client
            .query_opt(
                &format!("SELECT func, linenumber FROM {schema}.{action}($1)"),
                &[&handle],
            )
            .await
            .map_err(server_error)
    }
}

async fn attach_proxy(client: &Client, schema: &str, address: i32) -> Result<i32, AppError> {
    client
        .query_one(
            &format!("SELECT {schema}.pldbg_attach_to_port($1)"),
            &[&address],
        )
        .await
        .map(|row| row.get(0))
        .map_err(server_error)
}

async fn paused_action(
    commands: &mut mpsc::Receiver<Action>,
    proxy: &PgConnection,
) -> Result<Action, AppError> {
    loop {
        if proxy.client.is_closed() {
            return Err(issue(
                "debug_connection",
                "The PostgreSQL debugger connection closed.",
            ));
        }
        tokio::select! {
            command = commands.recv() => return command.ok_or_else(cancelled),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

enum Wait<T> {
    TargetDone(Result<(), AppError>),
    Data(T),
}

async fn wait_for<T>(
    duration: Duration,
    signal: &mut watch::Receiver<bool>,
    execution: std::pin::Pin<
        &mut impl std::future::Future<Output = Result<u64, tokio_postgres::Error>>,
    >,
    operation: impl std::future::Future<Output = Result<T, AppError>>,
) -> Result<Wait<T>, AppError> {
    bounded(duration, signal, async {
        tokio::select! {
            biased;
            result = execution => Ok(Wait::TargetDone(result.map(|_| ()).map_err(routine_error))),
            data = operation => data.map(Wait::Data),
        }
    })
    .await
}

fn valid_line(prepared: &PreparedRoutine, line: u32) -> bool {
    line > 0 && line as usize <= prepared.preview.source.lines().count()
}

async fn set_breakpoint(
    pair: &Pair,
    prepared: &PreparedRoutine,
    handle: i32,
    line: u32,
    enabled: bool,
) -> Result<(), AppError> {
    let action = if enabled {
        "pldbg_set_breakpoint"
    } else {
        "pldbg_drop_breakpoint"
    };
    let ok: bool = pair
        .proxy
        .client
        .query_one(
            &format!("SELECT {}.{action}($1, $2, $3)", prepared.adapter),
            &[&handle, &prepared.oid, &(line as i32)],
        )
        .await
        .map_err(server_error)?
        .get(0);
    if ok {
        Ok(())
    } else {
        Err(issue(
            "debug_breakpoint",
            "PostgreSQL could not change the breakpoint at this line.",
        ))
    }
}

async fn variables(
    pair: &Pair,
    prepared: &PreparedRoutine,
    handle: i32,
) -> Result<Vec<Variable>, AppError> {
    let rows = pair
        .proxy
        .client
        .query(
            &format!(
                r#"
        SELECT name, pg_catalog.format_type(dtype, NULL), linenumber,
          pg_catalog.left(value, $2), COALESCE(pg_catalog.char_length(value) > $2, false)
        FROM {}.pldbg_get_variables($1)
        LIMIT {}
    "#,
                prepared.adapter,
                MAX_VARIABLES + 1
            ),
            &[&handle, &MAX_VALUE_LENGTH],
        )
        .await
        .map_err(server_error)?;
    Ok(rows
        .into_iter()
        .map(|row| Variable {
            name: row.get(0),
            data_type: row.get::<_, Option<String>>(1).unwrap_or_default(),
            declaration_line: row.get(2),
            value: row.get(3),
            truncated: row.get(4),
        })
        .collect())
}

#[derive(Default)]
struct Attach {
    address: Option<i32>,
    handle: Option<i32>,
}

async fn drive(
    pair: &Pair,
    prepared: &PreparedRoutine,
    request: RunRequest,
    controls: &mut Controls,
    attach: &mut Attach,
    notices: &mut broadcast::Receiver<i32>,
    emit: &mut impl FnMut(Event),
) -> Result<(), AppError> {
    let arguments = request
        .arguments
        .iter()
        .map(|value| value as &(dyn ToSql + Sync))
        .collect::<Vec<_>>();
    let execution = pair
        .target
        .client
        .execute(&prepared.preview.call_sql, &arguments);
    tokio::pin!(execution);
    let address = match wait_for(
        SETUP_TIMEOUT,
        &mut controls.cancelled,
        execution.as_mut(),
        async {
            notices.recv().await.map_err(|_| {
                issue(
                    "debug_connection",
                    "PostgreSQL did not provide a debugger target.",
                )
            })
        },
    )
    .await?
    {
        Wait::Data(address) => address,
        Wait::TargetDone(result) => {
            result?;
            return Err(issue(
                "debug_extension",
                "The routine completed without reaching the debugger. Check that plugin_debugger is loaded.",
            ));
        }
    };
    attach.address = Some(address);
    let handle = bounded(
        CONTROL_TIMEOUT,
        &mut controls.cancelled,
        attach_proxy(&pair.proxy.client, &prepared.adapter, address),
    )
    .await?;
    attach.handle = Some(handle);
    let schema = &prepared.adapter;
    let mut location = bounded(
        CONTROL_TIMEOUT,
        &mut controls.cancelled,
        pair.breakpoint(schema, handle, "pldbg_wait_for_breakpoint"),
    )
    .await?;
    let actual_source: Option<String> = bounded(CONTROL_TIMEOUT, &mut controls.cancelled, async {
        pair.proxy
            .client
            .query_one(
                &format!("SELECT {schema}.pldbg_get_source($1, $2)"),
                &[&handle, &prepared.oid],
            )
            .await
            .map_err(server_error)
            .map(|row| row.get(0))
    })
    .await?;
    if actual_source.as_deref() != Some(&prepared.preview.source) {
        return Err(issue(
            "debug_changed",
            "The routine changed before its first breakpoint. Reopen the debugger.",
        ));
    }
    let mut breakpoints: BTreeSet<_> = request.breakpoints.into_iter().collect();
    for &line in &breakpoints {
        bounded(
            CONTROL_TIMEOUT,
            &mut controls.cancelled,
            set_breakpoint(pair, prepared, handle, line, true),
        )
        .await?;
    }
    loop {
        let line = location
            .as_ref()
            .and_then(|row| {
                let oid = row.get::<_, Option<u32>>(0)?;
                (oid == prepared.oid)
                    .then(|| row.get::<_, Option<i32>>(1))
                    .flatten()
                    // pldbg reports stmt->lineno + 1 but accepts the source line when setting a breakpoint.
                    .and_then(|line| line.checked_sub(1))
                    .and_then(|line| u32::try_from(line).ok())
            })
            .filter(|&line| valid_line(prepared, line))
            .ok_or_else(|| {
                issue(
                    "debug_location",
                    "PostgreSQL stopped outside the selected routine source.",
                )
            })?;
        let mut locals = bounded(
            CONTROL_TIMEOUT,
            &mut controls.cancelled,
            variables(pair, prepared, handle),
        )
        .await?;
        let variables_limited = locals.len() > MAX_VARIABLES;
        locals.truncate(MAX_VARIABLES);
        let action = loop {
            emit(Event::Paused {
                line,
                variables: locals.clone(),
                variables_limited,
                breakpoints: breakpoints.iter().copied().collect(),
            });
            let command = match wait_for(
                PAUSE_TIMEOUT,
                &mut controls.cancelled,
                execution.as_mut(),
                paused_action(&mut controls.commands, &pair.proxy),
            )
            .await?
            {
                Wait::Data(command) => command,
                Wait::TargetDone(result) => {
                    result?;
                    return Err(issue(
                        "debug_connection",
                        "The PostgreSQL debugger connection closed.",
                    ));
                }
            };
            let Action::ToggleBreakpoint { line } = command else {
                break command;
            };
            let enable = !breakpoints.contains(&line);
            if valid_line(prepared, line) && (!enable || breakpoints.len() < MAX_BREAKPOINTS) {
                bounded(
                    CONTROL_TIMEOUT,
                    &mut controls.cancelled,
                    set_breakpoint(pair, prepared, handle, line, enable),
                )
                .await?;
                if enable {
                    breakpoints.insert(line);
                } else {
                    breakpoints.remove(&line);
                }
            }
        };
        let operation = match action {
            Action::Continue => "pldbg_continue",
            Action::StepOver => "pldbg_step_over",
            Action::ToggleBreakpoint { .. } => unreachable!(),
        };
        emit(Event::Running);
        let stepped = wait_for(
            STEP_TIMEOUT,
            &mut controls.cancelled,
            execution.as_mut(),
            pair.breakpoint(schema, handle, operation),
        )
        .await;
        match stepped {
            Ok(Wait::Data(next)) => location = next,
            Ok(Wait::TargetDone(result)) => return result,
            Err(error) if !matches!(error.code, "debug_timeout" | "debug_cancelled") => {
                // At end-of-invocation the extension can close its socket before the CALL reports completion.
                return timeout(CONTROL_TIMEOUT, execution.as_mut())
                    .await
                    .map_err(|_| error)?
                    .map(|_| ())
                    .map_err(routine_error);
            }
            Err(error) => return Err(error),
        }
    }
}

async fn rollback(pair: &Pair) -> bool {
    timeout(
        CONTROL_TIMEOUT,
        pair.target.client.batch_execute("ROLLBACK"),
    )
    .await
    .is_ok_and(|result| result.is_ok())
}

async fn shutdown(
    pair: Pair,
    schema: &str,
    mut attach: Attach,
    notices: &mut broadcast::Receiver<i32>,
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<(), AppError> {
    if attach.address.is_none() {
        let _ = timeout(Duration::from_millis(250), pair.target.cancel()).await;
        attach.address = timeout(Duration::from_millis(450), notices.recv())
            .await
            .ok()
            .and_then(Result::ok);
    }
    if attach.handle.is_none()
        && let Some(address) = attach.address
    {
        attach.handle = timeout(
            CONTROL_TIMEOUT,
            attach_proxy(&pair.proxy.client, schema, address),
        )
        .await
        .ok()
        .and_then(Result::ok);
    }
    if let Some(handle) = attach.handle {
        let statement = format!("SELECT {schema}.pldbg_abort_target($1)");
        let _ = timeout(
            CONTROL_TIMEOUT,
            pair.proxy.client.query(&statement, &[&handle]),
        )
        .await;
    }
    let _ = timeout(CONTROL_TIMEOUT, pair.target.cancel()).await;
    if rollback(&pair).await {
        return Ok(());
    }
    let Pair {
        target,
        proxy,
        identity,
    } = pair;
    drop(proxy);
    timeout(Duration::from_secs(8), async {
        let control = connect_with_credentials(profile, credentials).await?;
        // After losing a proxy, pldbg can pause again before PostgreSQL can process
        // a cancel. Only attach to a fresh notice from the connection we already own.
        if let Ok(Ok(address)) = timeout(Duration::from_millis(400), notices.recv()).await {
            let same_target = control.client.query_one(
                &format!("SELECT {SERVER_ID} = $3 AND EXISTS (
                    SELECT FROM pg_catalog.pg_stat_activity WHERE {TARGET_MATCH})"),
                &[&identity.pid, &identity.tag, &identity.server],
            ).await.map_err(server_error)?.get::<_, bool>(0);
            if same_target {
                let _ = timeout(Duration::from_secs(2), async {
                    let handle = attach_proxy(&control.client, schema, address).await?;
                    control.client.query(&format!("SELECT {schema}.pldbg_abort_target($1)"), &[&handle])
                        .await.map_err(server_error)
                }).await;
                if timeout(Duration::from_secs(1), target.client.batch_execute("ROLLBACK"))
                    .await.is_ok_and(|result| result.is_ok())
                {
                    return Ok(());
                }
            }
        }
        drop(target);
        let closed: bool = control.client.query_one(
            &format!("SELECT CASE
                WHEN {SERVER_ID} <> $3 THEN false
                WHEN NOT EXISTS (SELECT FROM pg_catalog.pg_stat_activity WHERE pid = $1) THEN true
                ELSE COALESCE((SELECT pg_catalog.pg_terminate_backend(pid, 2000)
                    FROM pg_catalog.pg_stat_activity WHERE {TARGET_MATCH}), false)
            END"),
            &[&identity.pid, &identity.tag, &identity.server],
        ).await.map_err(server_error)?.get(0);
        if closed { Ok(()) } else { Err(timed_out()) }
    }).await.unwrap_or_else(|_| Err(timed_out())).map_err(|_| issue(
        "debug_cleanup", "RowQuill could not confirm that its debugger session closed. Check PostgreSQL server activity before retrying.",
    ))
}

pub async fn run(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    prepared: &PreparedRoutine,
    request: RunRequest,
    controls: Controls,
    emit: impl FnMut(Event),
) -> Result<DebugEnd, AppError> {
    run_guarded(
        profile,
        credentials,
        prepared,
        request,
        controls,
        emit,
        None,
    )
    .await
}

pub(crate) async fn run_guarded(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    prepared: &PreparedRoutine,
    request: RunRequest,
    mut controls: Controls,
    mut emit: impl FnMut(Event),
    permit: Option<&crate::write_policy::WritePermit>,
) -> Result<DebugEnd, AppError> {
    routine::validate_ref(profile, &prepared.object)?;
    if request.arguments.len() != prepared.preview.arguments.len()
        || request
            .arguments
            .iter()
            .flatten()
            .any(|value| value.contains('\0'))
        || request
            .arguments
            .iter()
            .flatten()
            .map(String::len)
            .sum::<usize>()
            > MAX_ARGUMENT_BYTES
    {
        return Err(issue(
            "debug_arguments",
            "Supply the routine arguments as text or NULL, up to 32 KiB total.",
        ));
    }
    if request.breakpoints.len() > MAX_BREAKPOINTS
        || request
            .breakpoints
            .iter()
            .any(|&line| !valid_line(prepared, line))
    {
        return Err(issue(
            "debug_breakpoint",
            "Choose up to 32 breakpoint lines within this routine.",
        ));
    }
    let pair = match bounded(
        SETUP_TIMEOUT,
        &mut controls.cancelled,
        Pair::open(profile, credentials, prepared, permit),
    )
    .await
    {
        Ok(pair) => pair,
        Err(error) if error.code == "debug_cancelled" => return Ok(DebugEnd::Stopped),
        Err(error) => return Err(error),
    };
    if let Some(permit) = permit
        && let Err(error) = permit.check()
    {
        let _ = rollback(&pair).await;
        return Err(error);
    }
    let mut notices = pair.target.debugger_notices.subscribe();
    let mut attach = Attach::default();
    let outcome = drive(
        &pair,
        prepared,
        request,
        &mut controls,
        &mut attach,
        &mut notices,
        &mut emit,
    )
    .await;
    if outcome.is_ok() && rollback(&pair).await {
        return Ok(DebugEnd::Finished);
    }
    shutdown(
        pair,
        &prepared.adapter,
        attach,
        &mut notices,
        profile,
        credentials,
    )
    .await?;
    match outcome {
        Ok(()) => Ok(DebugEnd::Finished),
        Err(error) if error.code == "debug_cancelled" => Ok(DebugEnd::Stopped),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_finished_target_is_reported_without_polling_it_again() {
        let (_cancel, mut cancelled) = watch::channel(false);
        let mut execution = std::pin::pin!(std::future::ready(Ok(1)));
        let result = wait_for::<()>(
            Duration::from_secs(1),
            &mut cancelled,
            execution.as_mut(),
            std::future::pending(),
        )
        .await;
        assert!(matches!(result, Ok(Wait::TargetDone(Ok(())))));
    }
}
