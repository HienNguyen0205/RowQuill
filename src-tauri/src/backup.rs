use crate::{
    error::AppError,
    profiles::{ConnectionProfile, Engine, Environment, TlsOptions},
};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const FILE_LIMIT: u64 = 64 * 1024 * 1024 * 1024;
/// The user can cancel a long job, so this only ends a client that hangs.
const SERVER_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub version: u8,
    pub engine: Engine,
    pub server_version: String,
    pub format_version: u8,
    pub size: u64,
    pub sha256: String,
    pub source: String,
    /// The tables that the restore must produce.
    pub tables: u64,
}

pub struct RestoreTarget {
    pub engine: Engine,
    pub environment: Environment,
    pub empty: bool,
    pub source_key: String,
}

fn failure(code: &'static str, message: &'static str) -> AppError {
    AppError::new(code, message, false)
}
fn file_error() -> AppError {
    failure("backup_file", "Could not read or write the backup file.")
}

pub fn validate_restore(manifest: &BackupManifest, target: &RestoreTarget) -> Result<(), AppError> {
    if manifest.version != 1
        || manifest.format_version != 1
        || manifest.engine != target.engine
        || manifest.size == 0
        || manifest.size > FILE_LIMIT
        || manifest.sha256.len() != 64
        || !manifest.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !target.empty
        || !matches!(
            target.environment,
            Environment::Local | Environment::Development
        )
        || manifest.source == target.source_key
    {
        return Err(failure(
            "restore_target",
            "Restore requires a compatible backup and a separate empty development or local target.",
        ));
    }
    Ok(())
}

pub(crate) fn hash(data: &[u8]) -> String {
    crate::data_tools::hex(ring::digest::digest(&SHA256, data).as_ref())
        .trim_start_matches("0x")
        .into()
}

fn digest(input: &mut File, cancelled: &AtomicBool) -> Result<(u64, String), AppError> {
    let mut ctx = Context::new(&SHA256);
    let mut bytes = 0u64;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        stop(cancelled)?;
        let count = input.read(&mut buffer).map_err(|_| file_error())?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        if bytes > FILE_LIMIT {
            return Err(file_error());
        }
        ctx.update(&buffer[..count]);
    }
    Ok((
        bytes,
        crate::data_tools::hex(ctx.finish().as_ref())
            .trim_start_matches("0x")
            .into(),
    ))
}

pub(crate) fn sidecar(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".rowquill.json");
    PathBuf::from(name)
}

pub(crate) fn read_manifest(path: &Path) -> Result<BackupManifest, AppError> {
    let file = File::open(sidecar(path)).map_err(|_| file_error())?;
    let mut data = Vec::new();
    file.take(16 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|_| file_error())?;
    if data.len() > 16 * 1024 {
        return Err(file_error());
    }
    serde_json::from_slice(&data).map_err(|_| file_error())
}

fn stop(flag: &AtomicBool) -> Result<(), AppError> {
    if flag.load(Ordering::Acquire) {
        Err(failure(
            "backup_cancelled",
            "Backup or restore was cancelled. Check the destination before trying again.",
        ))
    } else {
        Ok(())
    }
}

pub(crate) fn checked_input(
    path: &Path,
    manifest: &BackupManifest,
    cancelled: &AtomicBool,
) -> Result<NamedTempFile, AppError> {
    use std::io::{Seek, SeekFrom};
    let mut original = File::open(path).map_err(|_| file_error())?;
    if original.metadata().map_err(|_| file_error())?.len() != manifest.size {
        return Err(checksum());
    }
    // Restore the verified bytes from a private file rather than reopening the chosen pathname.
    let mut tmp = NamedTempFile::new().map_err(|_| file_error())?;
    let mut copied = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        stop(cancelled)?;
        let count = original.read(&mut buffer).map_err(|_| file_error())?;
        if count == 0 {
            break;
        }
        copied += count as u64;
        if copied > manifest.size {
            return Err(checksum());
        }
        tmp.as_file_mut()
            .write_all(&buffer[..count])
            .map_err(|_| file_error())?;
    }
    tmp.as_file_mut()
        .seek(SeekFrom::Start(0))
        .map_err(|_| file_error())?;
    let (size, checksum) = digest(tmp.as_file_mut(), cancelled)?;
    if (size, checksum.as_str()) != (manifest.size, manifest.sha256.as_str()) {
        return Err(self::checksum());
    }
    tmp.as_file_mut()
        .seek(SeekFrom::Start(0))
        .map_err(|_| file_error())?;
    Ok(tmp)
}

fn checksum() -> AppError {
    failure(
        "backup_checksum",
        "The backup checksum does not match its manifest.",
    )
}

pub(crate) fn stage_output(path: &Path) -> Result<NamedTempFile, AppError> {
    if path.exists() {
        return Err(failure("backup_exists", "Choose a new destination file."));
    }
    NamedTempFile::new_in(path.parent().ok_or_else(file_error)?).map_err(|_| file_error())
}

pub(crate) fn publish(
    mut temp: NamedTempFile,
    output: &Path,
    mut manifest: BackupManifest,
    cancelled: &AtomicBool,
    finalize: impl FnOnce() -> Result<(), AppError>,
) -> Result<BackupManifest, AppError> {
    use std::io::{Seek, SeekFrom};
    let metadata = sidecar(output);
    let mut file = stage_output(&metadata)?;
    temp.as_file_mut()
        .seek(SeekFrom::Start(0))
        .map_err(|_| file_error())?;
    (manifest.size, manifest.sha256) = digest(temp.as_file_mut(), cancelled)?;
    serde_json::to_writer_pretty(file.as_file_mut(), &manifest).map_err(|_| file_error())?;
    temp.as_file().sync_all().map_err(|_| file_error())?;
    file.as_file().sync_all().map_err(|_| file_error())?;
    stop(cancelled)?;
    finalize()?;
    temp.persist_noclobber(output).map_err(|_| file_error())?;
    file.persist_noclobber(metadata).map_err(|_| file_error())?;
    Ok(manifest)
}

pub(crate) fn sqlite_copy(
    source: &Path,
    target: &Path,
    cancelled: &AtomicBool,
    progress: impl Fn(i32, i32),
) -> Result<u64, AppError> {
    use rusqlite::{
        Connection, OpenFlags,
        backup::{Backup, StepResult},
    };
    let input = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| file_error())?;
    let mut output = Connection::open_with_flags(target, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|_| file_error())?;
    let deadline = Instant::now() + Duration::from_secs(300);
    {
        let backup = Backup::new(&input, &mut output).map_err(|_| file_error())?;
        loop {
            stop(cancelled)?;
            let step = backup.step(128).map_err(|_| file_error())?;
            let value = backup.progress();
            progress(value.remaining, value.pagecount);
            if step == StepResult::Done {
                break;
            }
            if Instant::now() >= deadline {
                return Err(failure(
                    "backup_timeout",
                    "The database copy exceeded its time limit.",
                ));
            }
            if matches!(step, StepResult::Busy | StepResult::Locked) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    let valid: String = output
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|_| file_error())?;
    if valid != "ok" {
        Err(failure(
            "backup_integrity",
            "SQLite did not confirm the integrity of the copied database.",
        ))
    } else {
        output
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(i64::unsigned_abs)
            .map_err(|_| file_error())
    }
}

pub(crate) fn tool_name(engine: Engine, restore: bool) -> &'static str {
    match (engine, restore) {
        (Engine::Postgres, false) => "pg_dump",
        (Engine::Postgres, true) => "pg_restore",
        (Engine::Mysql, false) => "mysqldump",
        (Engine::Mysql, true) => "mysql",
        _ => "",
    }
}

pub(crate) fn verify_tool(
    path: &Path,
    engine: Engine,
    restore: bool,
    server: &str,
) -> Result<String, AppError> {
    let reject = || {
        failure(
            "backup_tool",
            "Choose a compatible database client executable.",
        )
    };
    let name = tool_name(engine, restore);
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let suffix = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    if !filename.eq_ignore_ascii_case(&suffix) || !path.is_absolute() || !path.is_file() {
        return Err(reject());
    }
    let mut output = NamedTempFile::new().map_err(|_| reject())?;
    let mut child = command(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(output.reopen().map_err(|_| reject())?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| reject())?;
    wait(&mut child, &AtomicBool::new(false), Duration::from_secs(5)).map_err(|_| reject())?;
    let mut version = String::new();
    output
        .as_file_mut()
        .take(1024)
        .read_to_string(&mut version)
        .map_err(|_| reject())?;
    // MySQL clients on Windows print their full path before "Ver".
    let version = match engine {
        Engine::Postgres => version.strip_prefix(name),
        _ => version
            .split_once("  Ver ")
            .filter(|(program, _)| program.to_ascii_lowercase().contains(name))
            .map(|(_, rest)| rest),
    }
    .ok_or_else(reject)?;
    let major_minor = |text: &str| {
        text.split_whitespace().find_map(|field| {
            let mut parts = field.split('.');
            let major: u16 = parts.next()?.trim_start_matches('v').parse().ok()?;
            let minor: u16 = parts.next()?.parse().ok()?;
            Some((major, minor))
        })
    };
    let reported = major_minor(version).ok_or_else(reject)?;
    let expected = major_minor(server).ok_or_else(reject)?;
    let compatible = if engine == Engine::Postgres {
        reported.0 == expected.0
    } else {
        reported == expected
    };
    if !compatible {
        return Err(reject());
    }
    Ok(format!("{}.{}", reported.0, reported.1))
}

fn command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.env_clear();
    for key in ["PATH", "SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn wait(child: &mut Child, cancelled: &AtomicBool, duration: Duration) -> Result<(), AppError> {
    let deadline = Instant::now() + duration;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return if status.success() {
                Ok(())
            } else {
                Err(failure(
                    "backup_process",
                    "The database client reported an error. Check the backup or restore destination.",
                ))
            };
        }
        if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return stop(cancelled).and(Err(failure(
                "backup_timeout",
                "The database client exceeded its time limit. Check the destination.",
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) struct ServerJob<'a> {
    pub tool: &'a Path,
    pub profile: &'a ConnectionProfile,
    pub password: Option<&'a str>,
    pub restore: bool,
    pub input: Option<&'a NamedTempFile>,
    pub output: Option<&'a NamedTempFile>,
}

pub(crate) fn run_server(job: ServerJob<'_>, cancelled: &AtomicBool) -> Result<(), AppError> {
    let directory = tempfile::tempdir().map_err(|_| file_error())?;
    let mut cmd = command(job.tool);
    let profile = job.profile;
    if profile.ssh.is_some()
        || profile.host.starts_with('-')
        || profile.database.starts_with('-')
        || profile.database.contains(['=', ':'])
    {
        return Err(failure(
            "backup_connection",
            "Backup clients require a direct connection with a supported database name.",
        ));
    }
    let ca = match &profile.tls {
        TlsOptions::VerifyFull {
            ca_pem: Some(value),
        } => {
            let path = directory.path().join("root.pem");
            fs::write(&path, value).map_err(|_| file_error())?;
            Some(path)
        }
        TlsOptions::VerifyFull { ca_pem: None } => {
            return Err(failure(
                "backup_connection",
                "Select a CA certificate in the connection settings for the backup client.",
            ));
        }
        TlsOptions::Disabled => None,
    };
    match profile.engine {
        Engine::Postgres => {
            cmd.env("PGHOST", &profile.host)
                .env("PGPORT", profile.port.to_string())
                .env("PGUSER", &profile.user)
                .env("PGDATABASE", &profile.database)
                .env(
                    "PGCONNECT_TIMEOUT",
                    profile.connect_timeout_seconds.to_string(),
                )
                .env("PGCLIENTENCODING", "UTF8")
                .env(
                    "PGSSLMODE",
                    if ca.is_some() {
                        "verify-full"
                    } else {
                        "disable"
                    },
                )
                .env("PGPASSFILE", directory.path().join("empty-passfile"));
            if let Some(path) = ca {
                cmd.env("PGSSLROOTCERT", path);
            }
            if let Some(password) = job.password {
                if password.contains(['\r', '\n']) {
                    return Err(failure(
                        "backup_connection",
                        "The backup client could not use this connection credential.",
                    ));
                }
                let password =
                    zeroize::Zeroizing::new(password.replace('\\', "\\\\").replace(':', "\\:"));
                let passfile = directory.path().join("pgpass");
                let mut options =
                    NamedTempFile::new_in(directory.path()).map_err(|_| file_error())?;
                writeln!(options.as_file_mut(), "*:*:*:*:{}", password.as_str())
                    .map_err(|_| file_error())?;
                options
                    .persist_noclobber(&passfile)
                    .map_err(|_| file_error())?;
                cmd.env("PGPASSFILE", passfile);
            }
            if !job.restore {
                cmd.env("PGOPTIONS", "-c default_transaction_read_only=on");
            }
            if job.restore {
                cmd.args([
                    "--no-password",
                    "--no-owner",
                    "--no-privileges",
                    "--exit-on-error",
                    "--single-transaction",
                ])
                .arg(format!("--dbname={}", profile.database))
                .arg(job.input.ok_or_else(file_error)?.path());
            } else {
                cmd.args([
                    "--no-password",
                    "--no-owner",
                    "--no-privileges",
                    "--format=custom",
                ]);
            }
        }
        Engine::Mysql => {
            let path = directory.path().join("client.cnf");
            let password = zeroize::Zeroizing::new(
                job.password
                    .unwrap_or_default()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
                    .replace('\r', "\\r"),
            );
            let mut options = NamedTempFile::new_in(directory.path()).map_err(|_| file_error())?;
            writeln!(
                options.as_file_mut(),
                "[client]\npassword=\"{}\"",
                password.as_str()
            )
            .map_err(|_| file_error())?;
            options.persist_noclobber(&path).map_err(|_| file_error())?;
            cmd.arg(format!("--defaults-file={}", path.to_string_lossy()))
                .arg("--no-login-paths")
                .arg("--protocol=TCP")
                .arg(format!("--host={}", profile.host))
                .arg(format!("--port={}", profile.port))
                .arg(format!("--user={}", profile.user));
            if let Some(ca) = ca {
                cmd.arg("--ssl-mode=VERIFY_IDENTITY")
                    .arg(format!("--ssl-ca={}", ca.to_string_lossy()));
            } else {
                cmd.arg("--ssl-mode=DISABLED");
            }
            if job.restore {
                // mysqldump has no such option and refuses to start with it.
                cmd.arg(format!(
                    "--connect-timeout={}",
                    profile.connect_timeout_seconds
                ))
                .args(["--binary-mode", "--local-infile=0"])
                .arg(format!("--database={}", profile.database))
                .stdin(
                    job.input
                        .ok_or_else(file_error)?
                        .reopen()
                        .map_err(|_| file_error())?,
                );
            } else {
                cmd.args([
                    "--single-transaction",
                    "--quick",
                    "--no-tablespaces",
                    "--skip-add-drop-table",
                    "--set-gtid-purged=OFF",
                    "--hex-blob",
                    // mysqldump leaves these out without a message unless it is told to include them.
                    "--routines",
                    "--events",
                ])
                .arg(&profile.database);
            }
        }
        Engine::Sqlite => return Err(file_error()),
    }
    if !job.restore || profile.engine != Engine::Mysql {
        cmd.stdin(Stdio::null());
    }
    if let Some(output) = job.output {
        cmd.stdout(output.reopen().map_err(|_| file_error())?);
    } else {
        cmd.stdout(Stdio::null());
    }
    let log = NamedTempFile::new_in(directory.path()).map_err(|_| file_error())?;
    cmd.stderr(log.reopen().map_err(|_| file_error())?);
    stop(cancelled)?;
    let mut child = cmd.spawn().map_err(|_| {
        failure(
            "backup_tool",
            "Could not start the approved database client.",
        )
    })?;
    wait(&mut child, cancelled, SERVER_LIMIT).map_err(|mut error| {
        error.details = client_log(log, job.password);
        error
    })
}

/// The error lines of a database client. Its other lines can quote rows and statements.
/// mysqldump reports missing privileges without the word "error".
fn client_log(mut log: NamedTempFile, password: Option<&str>) -> Option<String> {
    let mut bytes = Vec::new();
    log.as_file_mut()
        .take(64 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text
        .lines()
        .filter(|line| {
            line.to_ascii_lowercase().contains("error") || line.starts_with("mysqldump:")
        })
        .take(10)
        .map(|line| line.chars().take(500).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    let lines = match password {
        Some(password) if !password.is_empty() => lines.replace(password, "•••"),
        _ => lines,
    };
    (!lines.is_empty()).then_some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Seek;

    #[test]
    fn m08_validate_restore_checks_target_and_round_trips_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.sqlite");
        let backup = dir.path().join("backup.sqlite");
        let restored = dir.path().join("restored.sqlite");
        rusqlite::Connection::open(&source)
            .unwrap()
            .execute_batch(
                "CREATE TABLE sample(n INTEGER); INSERT INTO sample VALUES (9223372036854775807)",
            )
            .unwrap();
        let cancelled = AtomicBool::new(false);
        let temp = stage_output(&backup).unwrap();
        let tables = sqlite_copy(&source, temp.path(), &cancelled, |_, _| {}).unwrap();
        assert_eq!(tables, 1);
        let mut manifest = BackupManifest {
            version: 1,
            engine: Engine::Sqlite,
            server_version: rusqlite::version().into(),
            format_version: 1,
            size: 0,
            sha256: String::new(),
            source: hash(b"source"),
            tables,
        };
        manifest = publish(temp, &backup, manifest, &cancelled, || Ok(())).unwrap();
        let mut target = RestoreTarget {
            engine: Engine::Sqlite,
            environment: Environment::Local,
            empty: false,
            source_key: hash(b"restored"),
        };
        assert_eq!(
            validate_restore(&manifest, &target).unwrap_err().code,
            "restore_target"
        );
        target.empty = true;
        validate_restore(&manifest, &target).unwrap();
        let input = checked_input(&backup, &manifest, &cancelled).unwrap();
        File::create(&restored).unwrap();
        sqlite_copy(input.path(), &restored, &cancelled, |_, _| {}).unwrap();
        let value: i64 = rusqlite::Connection::open(&restored)
            .unwrap()
            .query_row("SELECT n FROM sample", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, i64::MAX);
        let mut log = NamedTempFile::new().unwrap();
        log.write_all(b"pg_restore: error: login s3cret\nDETAIL: Key (email)=(a@b)\nmysqldump: u has insufficient privileges to SHOW CREATE PROCEDURE `p`!\n")
            .unwrap();
        log.as_file_mut().seek(std::io::SeekFrom::Start(0)).unwrap();
        assert_eq!(
            client_log(log, Some("s3cret")).as_deref(),
            Some(
                "pg_restore: error: login •••\nmysqldump: u has insufficient privileges to SHOW CREATE PROCEDURE `p`!"
            )
        );
        fs::write(&backup, b"tampered").unwrap();
        assert!(checked_input(&backup, &manifest, &cancelled).is_err());
    }

    #[test]
    fn m08_cancel_ends_the_client_process() {
        let mut waiting = if cfg!(windows) {
            let mut ping = Command::new("ping");
            ping.args(["-n", "30", "127.0.0.1"]);
            ping
        } else {
            let mut sleep = Command::new("sleep");
            sleep.arg("30");
            sleep
        };
        let mut child = waiting.stdout(Stdio::null()).spawn().unwrap();
        let cancelled = AtomicBool::new(false);
        let error = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                cancelled.store(true, Ordering::Release);
            });
            wait(&mut child, &cancelled, Duration::from_secs(10)).unwrap_err()
        });
        assert_eq!(error.code, "backup_cancelled");
        assert!(child.try_wait().unwrap().is_some());
    }

    #[tokio::test]
    #[ignore = "requires a disposable PostgreSQL server and matching client tools"]
    async fn m08_postgres_backup_restore_round_trip() {
        use crate::postgres::connection::{
            ConnectCredentials, connect_with_credentials, profile_from_url,
        };
        let (mut profile, password) =
            profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").unwrap()).unwrap();
        let bin = PathBuf::from(std::env::var_os("ROWQUILL_TEST_PG_BIN").unwrap());
        let args = ConnectCredentials {
            database: password.as_deref().map(String::as_str),
            ..Default::default()
        };
        let admin = connect_with_credentials(&profile, args).await.unwrap();
        let source = format!("rq_backup_{}", uuid::Uuid::new_v4().simple());
        let target = format!("rq_restore_{}", uuid::Uuid::new_v4().simple());
        admin
            .client
            .batch_execute(&format!("CREATE DATABASE {source}"))
            .await
            .unwrap();
        admin
            .client
            .batch_execute(&format!("CREATE DATABASE {target}"))
            .await
            .unwrap();
        profile.database = source.clone();
        let outcome = async {
            let conn = connect_with_credentials(&profile, args).await?;
            conn.client.batch_execute("CREATE TABLE orders(id BIGINT PRIMARY KEY, title text); INSERT INTO orders VALUES (9223372036854775807, 'paid'), (2, NULL)").await.map_err(crate::postgres::table::table_error)?;
            let version: String = conn.client.query_one("SHOW server_version", &[]).await.map_err(crate::postgres::table::table_error)?.get(0);
            let tool = |name: &str| bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            let cancelled = AtomicBool::new(false);
            let temp = NamedTempFile::new().map_err(|_| file_error())?;
            let dump = tool("pg_dump");
            verify_tool(&dump, Engine::Postgres, false, &version)?;
            run_server(ServerJob { tool: &dump, profile: &profile, password: args.database, restore: false, input: None, output: Some(&temp) }, &cancelled)?;
            profile.database = target.clone();
            let restore = tool("pg_restore");
            verify_tool(&restore, Engine::Postgres, true, &version)?;
            run_server(ServerJob { tool: &restore, profile: &profile, password: args.database, restore: true, input: Some(&temp), output: None }, &cancelled)?;
            let conn = connect_with_credentials(&profile, args).await?;
            let row = conn.client.query_one("SELECT count(*), max(id), count(title) FROM orders", &[]).await.map_err(crate::postgres::table::table_error)?;
            Ok::<_, AppError>((row.get::<_, i64>(0), row.get::<_, i64>(1), row.get::<_, i64>(2)))
        }.await;
        admin
            .client
            .batch_execute(&format!("DROP DATABASE {source} WITH (FORCE)"))
            .await
            .unwrap();
        admin
            .client
            .batch_execute(&format!("DROP DATABASE {target} WITH (FORCE)"))
            .await
            .unwrap();
        assert_eq!(outcome.unwrap(), (2, i64::MAX, 1));
    }
}
