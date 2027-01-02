use crate::{
    audit::{Operation, Outcome},
    backup::{self, BackupManifest, RestoreTarget, ServerJob},
    error::AppError,
    ipc::{credentials, pick_file},
    profiles::{ConnectionProfile, Engine, Environment, Profiles},
    targets::TargetIdentity,
    workspace::Workspace,
    write_policy::Safety,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, State, WebviewWindow, ipc::Channel};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct BackupJobs {
    staged: Mutex<HashMap<String, Ticket>>,
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

struct Ticket {
    id: Uuid,
    expires: Instant,
    profile: ConnectionProfile,
    revision: u64,
    identity: TargetIdentity,
    tool: Option<PathBuf>,
    archive: PathBuf,
    sqlite_destination: Option<PathBuf>,
    restore: Option<BackupManifest>,
    server_version: String,
}

struct Job<'a> {
    jobs: &'a BackupJobs,
    owner: &'a str,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        self.jobs
            .running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(self.owner);
    }
}

impl BackupJobs {
    pub(crate) fn close_owner(&self, owner: &str) {
        self.staged
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(owner);
        if let Some(cancelled) = self
            .running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(owner)
        {
            cancelled.store(true, Ordering::Release);
        }
    }

    fn start<'a>(&'a self, owner: &'a str) -> Result<Job<'a>, AppError> {
        let mut running = self
            .running
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if running.contains_key(owner) {
            return Err(issue(
                "backup_busy",
                "Wait for the current backup or restore to finish.",
            ));
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        running.insert(owner.into(), cancelled.clone());
        Ok(Job {
            jobs: self,
            owner,
            cancelled,
        })
    }
}

fn issue(code: &'static str, message: &'static str) -> AppError {
    AppError::new(code, message, false)
}
fn stale() -> AppError {
    issue("backup_expired", "Review the backup or restore plan again.")
}

async fn save_path(
    app: &AppHandle,
    title: &str,
    name: &str,
    extension: &str,
) -> Result<Option<PathBuf>, AppError> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .set_file_name(name)
        .add_filter("Backup files", &[extension])
        .save_file(move |result| {
            let _ = send.send(result);
        });
    receive
        .await
        .map_err(|_| stale())?
        .map(|value| value.into_path().map_err(|_| stale()))
        .transpose()
}

async fn empty_server(
    profile: &ConnectionProfile,
    args: crate::postgres::connection::ConnectCredentials<'_>,
) -> Result<bool, AppError> {
    let occupied = match profile.engine {
        Engine::Postgres => {
            let conn = crate::postgres::connection::connect_with_credentials(profile, args).await?;
            conn.client.query_one(
                "SELECT EXISTS(SELECT FROM pg_catalog.pg_namespace WHERE nspname NOT LIKE 'pg_%' AND nspname NOT IN ('public','information_schema'))
                OR EXISTS(SELECT FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public')
                OR EXISTS(SELECT FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname='public')
                OR EXISTS(SELECT FROM pg_catalog.pg_extension WHERE extname <> 'plpgsql')
                OR EXISTS(SELECT FROM pg_catalog.pg_largeobject_metadata)",
                &[],
            ).await.map_err(crate::postgres::table::table_error)?.get::<_, bool>(0)
        }
        Engine::Mysql => {
            use mysql_async::prelude::Queryable;
            let mut conn = crate::driver::mysql::connect_profile(profile, args.database).await?;
            conn.exec_first::<u8, _, _>(
                "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=?)
                OR EXISTS(SELECT 1 FROM information_schema.routines WHERE routine_schema=?)
                OR EXISTS(SELECT 1 FROM information_schema.events WHERE event_schema=?)",
                (&profile.database, &profile.database, &profile.database),
            )
            .await
            .map_err(|error| crate::driver::mysql::query_error(&error))?
            .unwrap_or(1)
                != 0
        }
        Engine::Sqlite => return Ok(false),
    };
    Ok(!occupied)
}

/// Tables that a full dump contains, without those of extensions.
async fn table_count(
    profile: &ConnectionProfile,
    args: crate::postgres::connection::ConnectCredentials<'_>,
) -> Result<u64, AppError> {
    match profile.engine {
        Engine::Postgres => {
            let conn = crate::postgres::connection::connect_with_credentials(profile, args).await?;
            let count = conn.client.query_one(
                "SELECT count(*) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                WHERE c.relkind IN ('r','p') AND c.relpersistence <> 't' AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
                AND NOT EXISTS(SELECT FROM pg_catalog.pg_depend d WHERE d.classid='pg_catalog.pg_class'::pg_catalog.regclass AND d.objid=c.oid AND d.deptype='e')",
                &[],
            ).await.map_err(crate::postgres::table::table_error)?.get::<_, i64>(0);
            Ok(count.unsigned_abs())
        }
        Engine::Mysql => {
            use mysql_async::prelude::Queryable;
            let mut conn = crate::driver::mysql::connect_profile(profile, args.database).await?;
            conn.exec_first(
                "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=? AND table_type='BASE TABLE'",
                (&profile.database,),
            )
            .await
            .map_err(|error| crate::driver::mysql::query_error(&error))?
            .ok_or_else(stale)
        }
        Engine::Sqlite => Err(stale()),
    }
}

fn confirmed_restore_is_allowed(profile: &ConnectionProfile) -> bool {
    matches!(
        profile.environment,
        Environment::Local | Environment::Development
    ) && !profile.grid_read_only
        && !profile.sqlite_read_only
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupPreview {
    id: Uuid,
    archive: String,
    destination: String,
    tool_version: String,
    server_version: String,
    sha256: Option<String>,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) async fn prepare_database_backup(
    app: AppHandle,
    window: WebviewWindow,
    jobs: State<'_, BackupJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    connection_id: String,
    restore: bool,
) -> Result<Option<BackupPreview>, AppError> {
    let profile = profiles.get(&connection_id)?;
    let mask = workspace.masking_lease(&profile.id)?;
    if restore && !confirmed_restore_is_allowed(&profile) {
        return Err(issue(
            "restore_target",
            "Choose an empty local or development destination for restore.",
        ));
    }
    if !restore && !safety.allow_original_backup(&profile)? {
        return Err(issue(
            "backup_policy",
            "Original-data backups are disabled for this connection.",
        ));
    }
    let revision = safety.revision(&profile.id);
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let args = credentials(&password, &ssh, false);
    let identity = crate::driver::identify(&profile, args).await?;
    safety.observe(&profile, &identity)?;
    if profile.engine != Engine::Sqlite && safety.verified_refresh_target(&profile)? != identity {
        return Err(crate::write_policy::target_changed());
    }
    let test = crate::driver::test(&profile, args).await?;
    let extension = match profile.engine {
        Engine::Sqlite => "sqlite",
        Engine::Postgres => "dump",
        Engine::Mysql => "sql",
    };
    let archive = if restore {
        pick_file(
            &app,
            "Choose trusted backup",
            "Backup archives",
            &[extension],
        )
        .await?
    } else {
        save_path(
            &app,
            "Choose new backup file",
            &format!("rowquill.{extension}"),
            extension,
        )
        .await?
    };
    let Some(archive) = archive else {
        return Ok(None);
    };
    let sqlite_destination = if restore && profile.engine == Engine::Sqlite {
        let Some(path) = save_path(
            &app,
            "Choose new SQLite destination",
            "restored.sqlite",
            "sqlite",
        )
        .await?
        else {
            return Ok(None);
        };
        Some(path)
    } else {
        None
    };
    let manifest = if restore {
        let value = backup::read_manifest(&archive)?;
        let (empty, key) = if let Some(path) = &sqlite_destination {
            (
                !path.exists() && path != &archive,
                backup::hash(path.to_string_lossy().as_bytes()),
            )
        } else {
            (empty_server(&profile, args).await?, identity.backup_key())
        };
        backup::validate_restore(
            &value,
            &RestoreTarget {
                engine: profile.engine,
                environment: profile.environment,
                empty,
                source_key: key,
            },
        )?;
        Some(value)
    } else {
        if archive.exists() || backup::sidecar(&archive).exists() {
            return Err(issue("backup_exists", "Choose a new destination file."));
        }
        None
    };
    let (tool, tool_version) = if profile.engine == Engine::Sqlite {
        (None, rusqlite::version().to_owned())
    } else {
        let name = backup::tool_name(profile.engine, restore);
        let Some(tool) = pick_file(
            &app,
            &format!("Choose {name} executable"),
            "Database client",
            if cfg!(windows) { &["exe"] } else { &[] },
        )
        .await?
        else {
            return Ok(None);
        };
        let selected = tool.clone();
        let engine = profile.engine;
        let version = test.server_version.clone();
        let checked = tokio::task::spawn_blocking(move || {
            backup::verify_tool(&selected, engine, restore, &version)
        })
        .await
        .map_err(|_| stale())??;
        (Some(tool), checked)
    };
    mask.check()?;
    let id = Uuid::new_v4();
    let preview = BackupPreview {
        id,
        archive: archive.to_string_lossy().into_owned(),
        destination: sqlite_destination
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| profile.label.clone()),
        tool_version,
        server_version: test.server_version.clone(),
        sha256: manifest.as_ref().map(|entry| entry.sha256.clone()),
    };
    jobs.staged
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            window.label().into(),
            Ticket {
                id,
                expires: Instant::now() + Duration::from_secs(120),
                profile,
                identity,
                revision,
                tool,
                archive,
                sqlite_destination,
                restore: manifest,
                server_version: test.server_version,
            },
        );
    Ok(Some(preview))
}

#[derive(Serialize)]
pub(crate) struct BackupProgress {
    remaining: i32,
    total: i32,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri maps each argument to a named IPC field.
pub(crate) async fn run_database_backup(
    window: WebviewWindow,
    jobs: State<'_, BackupJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    id: Uuid,
    confirmation: String,
    progress: Channel<BackupProgress>,
) -> Result<BackupManifest, AppError> {
    let job = jobs.start(window.label())?;
    let ticket = jobs
        .staged
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(window.label())
        .filter(|ticket| {
            ticket.id == id
                && ticket.expires > Instant::now()
                && confirmation == ticket.profile.label
        })
        .ok_or_else(stale)?;
    let profile = ticket.profile;
    if profiles.get(&profile.id)? != profile || safety.revision(&profile.id) != ticket.revision {
        return Err(stale());
    }
    let mask = workspace.masking_lease(&profile.id)?;
    if ticket.restore.is_none() && !safety.allow_original_backup(&profile)? {
        return Err(issue(
            "backup_policy",
            "Original-data backups are disabled for this connection.",
        ));
    }
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let args = credentials(&password, &ssh, false);
    if crate::driver::identify(&profile, args).await? != ticket.identity {
        return Err(crate::write_policy::target_changed());
    }
    if let Some(manifest) = &ticket.restore {
        let (empty, source_key) = if let Some(path) = &ticket.sqlite_destination {
            (
                !path.exists(),
                backup::hash(path.to_string_lossy().as_bytes()),
            )
        } else {
            (
                empty_server(&profile, args).await?,
                ticket.identity.backup_key(),
            )
        };
        backup::validate_restore(
            manifest,
            &RestoreTarget {
                engine: profile.engine,
                environment: profile.environment,
                empty,
                source_key,
            },
        )?;
    }
    let restore = ticket.restore.is_some();
    let audit = safety.begin_audit(
        &profile,
        if restore {
            Operation::Restore
        } else {
            Operation::Backup
        },
    )?;
    let stop = job.cancelled.clone();
    let profile_copy = profile.clone();
    let safety_copy = safety.inner().clone();
    let profiles_copy = profiles.inner().clone();
    let runtime = tokio::runtime::Handle::current();
    let result = tokio::task::spawn_blocking(move || {
        let profile = profile_copy;
        let validate = || {
            mask.check()?;
            if profiles_copy.get(&profile.id)? != profile
                || safety_copy.revision(&profile.id) != ticket.revision
            {
                return Err(crate::write_policy::target_changed());
            }
            if profile.engine == Engine::Sqlite
                && crate::targets::sqlite(&profile) != ticket.identity
            {
                return Err(crate::write_policy::target_changed());
            }
            Ok(())
        };
        let password = password.as_deref().map(String::as_str);
        let report = |remaining, total| {
            let _ = progress.send(BackupProgress { remaining, total });
        };
        validate()?;
        if let Some(manifest) = ticket.restore {
            let input = backup::checked_input(&ticket.archive, &manifest, &stop)?;
            validate()?;
            if let Some(destination) = ticket.sqlite_destination {
                let temp = backup::stage_output(&destination)?;
                backup::sqlite_copy(input.path(), temp.path(), &stop, report)?;
                validate()?;
                if stop.load(Ordering::Acquire) {
                    return Err(issue("backup_cancelled", "Restore was cancelled."));
                }
                temp.persist_noclobber(destination).map_err(|_| {
                    issue("backup_file", "Could not publish the restored SQLite file.")
                })?;
            } else {
                let tool = ticket.tool.as_deref().ok_or_else(stale)?;
                backup::verify_tool(tool, profile.engine, true, &ticket.server_version)?;
                let args = crate::postgres::connection::ConnectCredentials {
                    database: password,
                    ..Default::default()
                };
                let empty = runtime.block_on(async {
                    if crate::driver::identify(&profile, args).await? != ticket.identity {
                        return Err(crate::write_policy::target_changed());
                    }
                    empty_server(&profile, args).await
                })?;
                backup::validate_restore(
                    &manifest,
                    &RestoreTarget {
                        engine: profile.engine,
                        environment: profile.environment,
                        empty,
                        source_key: ticket.identity.backup_key(),
                    },
                )?;
                validate()?;
                backup::run_server(
                    ServerJob {
                        tool,
                        profile: &profile,
                        password,
                        restore: true,
                        input: Some(&input),
                        output: None,
                    },
                    &stop,
                )?;
                if runtime.block_on(crate::driver::identify(&profile, args))? != ticket.identity {
                    return Err(crate::write_policy::target_changed());
                }
                if runtime.block_on(table_count(&profile, args))? != manifest.tables {
                    return Err(issue(
                        "restore_verify",
                        "The restored table count does not match the backup. Check the destination before you use it.",
                    ));
                }
            }
            Ok(manifest)
        } else {
            let output = backup::stage_output(&ticket.archive)?;
            let tables = if let Some(tool) = ticket.tool.as_deref() {
                backup::verify_tool(tool, profile.engine, false, &ticket.server_version)?;
                backup::run_server(
                    ServerJob {
                        tool,
                        profile: &profile,
                        password,
                        restore: false,
                        input: None,
                        output: Some(&output),
                    },
                    &stop,
                )?;
                let args = crate::postgres::connection::ConnectCredentials {
                    database: password,
                    ..Default::default()
                };
                runtime.block_on(table_count(&profile, args))?
            } else {
                let source = profile.sqlite_path.as_deref().ok_or_else(stale)?;
                backup::sqlite_copy(std::path::Path::new(source), output.path(), &stop, report)?
            };
            let manifest = BackupManifest {
                version: 1,
                engine: profile.engine,
                server_version: ticket.server_version,
                format_version: 1,
                size: 0,
                sha256: String::new(),
                source: ticket.identity.backup_key(),
                tables,
            };
            backup::publish(output, &ticket.archive, manifest, &stop, validate)
        }
    })
    .await
    .map_err(|_| issue("backup_worker", "The backup worker stopped unexpectedly."))?;
    if let Some(audit) = audit {
        let outcome = if result.is_ok() {
            Outcome::Succeeded
        } else if restore && profile.engine != Engine::Sqlite {
            Outcome::Unknown
        } else {
            Outcome::Failed
        };
        if let Err(error) = audit.finish(outcome, None) {
            use tauri::Emitter;
            let _ = window.emit("safety-warning", error.message);
        }
    }
    result
}

#[tauri::command]
pub(crate) fn cancel_database_backup(window: WebviewWindow, jobs: State<'_, BackupJobs>) {
    jobs.close_owner(window.label());
}
