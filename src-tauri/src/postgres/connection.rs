use crate::{
    error::AppError,
    profiles::{ConnectionProfile, Environment, TlsOptions},
};
use futures_util::future::poll_fn;
use rustls::{ClientConfig, RootCertStore};
use serde::Serialize;
use std::{io::Cursor, sync::Arc, time::Duration};
use tokio::{sync::broadcast, task::JoinHandle, time::timeout};
use tokio_postgres::{
    AsyncMessage, Client, Config, NoTls,
    config::{Host, SslMode},
    tls::MakeTlsConnect,
};
use tokio_postgres_rustls::MakeRustlsConnect;
use uuid::Uuid;
use zeroize::Zeroizing;

pub struct PgConnection {
    pub client: Client,
    tls: Option<MakeRustlsConnect>,
    task: JoinHandle<()>,
    pub notices: broadcast::Sender<String>,
    pub(crate) debugger_notices: broadcast::Sender<i32>,
    tunnel: Option<Arc<crate::ssh::TunnelHandle>>,
    host: String,
    port: u16,
}

#[derive(Clone, Copy, Default)]
pub struct ConnectCredentials<'a> {
    pub database: Option<&'a str>,
    pub ssh: Option<&'a str>,
    pub reuse_tunnel: bool,
}

impl Drop for PgConnection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl PgConnection {
    pub async fn cancel(&self) -> Result<(), AppError> {
        let token = self.client.cancel_token();
        let result = if let Some(tunnel) = &self.tunnel {
            let stream = tunnel.stream(&self.host, self.port).await?;
            match &self.tls {
                Some(tls) => {
                    let tls = tls_for_stream(tls, &stream, &self.host)?;
                    token.cancel_query_raw(stream, tls).await
                }
                None => token.cancel_query_raw(stream, NoTls).await,
            }
        } else {
            match &self.tls {
                Some(tls) => token.cancel_query(tls.clone()).await,
                None => token.cancel_query(NoTls).await,
            }
        };
        result.map_err(connection_error)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub server_version: String,
    pub database: String,
}

fn tls_error() -> AppError {
    AppError::new(
        "tls",
        "TLS verification failed. Check the server name, certificate and trusted CA.",
        true,
    )
}

fn tls_for_stream<S>(
    connector: &MakeRustlsConnect,
    _stream: &S,
    host: &str,
) -> Result<<MakeRustlsConnect as MakeTlsConnect<S>>::TlsConnect, AppError>
where
    MakeRustlsConnect: MakeTlsConnect<S>,
{
    <MakeRustlsConnect as MakeTlsConnect<S>>::make_tls_connect(&mut connector.clone(), host)
        .map_err(|_| tls_error())
}

fn connection_error(error: tokio_postgres::Error) -> AppError {
    if error
        .code()
        .is_some_and(|code| code.code().starts_with("28"))
    {
        return AppError::new(
            "authentication",
            "The server rejected the login. Check the user and password.",
            true,
        );
    }
    if error.to_string().to_ascii_lowercase().contains("tls") {
        return tls_error();
    }
    if let Some(database) = error.as_db_error() {
        return AppError::new("database", database.message(), true);
    }
    AppError::new(
        "network",
        "RowQuill could not reach PostgreSQL. Check the host, port and network.",
        true,
    )
}

fn login_error(profile: &ConnectionProfile, error: tokio_postgres::Error) -> AppError {
    let error = connection_error(error);
    if profile.entra.is_some() && matches!(error.code, "authentication" | "database") {
        return AppError::new(
            "entra_db_role",
            "Azure PostgreSQL rejected the login. Check the database role, server and database access, then sign in again.",
            true,
        );
    }
    error
}

pub(crate) fn commit_was_rejected(error: &tokio_postgres::Error) -> bool {
    !error.is_closed()
        && error.code().is_some_and(|code| {
            let state = code.code();
            !state.starts_with("08") && !state.starts_with("57P") && state != "40003"
        })
}

fn connector(ca_pem: Option<&str>) -> Result<MakeRustlsConnect, AppError> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if let Some(pem) = ca_pem {
        let certificates = rustls_pemfile::certs(&mut Cursor::new(pem))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| tls_error())?;
        if certificates.is_empty() {
            return Err(tls_error());
        }
        for certificate in certificates {
            roots.add(certificate).map_err(|_| tls_error())?;
        }
    }
    // Use the backend supported by the Windows GNU and MSVC builds.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = ClientConfig::builder_with_provider(std::sync::Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|_| tls_error())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}

/// Reads in a read-only transaction whose statements the server stops itself, even after the app gave up.
pub(crate) async fn read<T>(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    statement_seconds: u16,
    work: impl AsyncFnOnce(&Client) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let connection = connect_with_credentials(profile, credentials).await?;
    connection
        .client
        .batch_execute(&format!(
            "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'; SET LOCAL statement_timeout = '{statement_seconds}s'"
        ))
        .await
        .map_err(super::table::table_error)?;
    let result = work(&connection.client).await?;
    // The server logs a disconnect inside a transaction. Detached, so COMMIT cannot delay or fail the read.
    tokio::spawn(async move {
        let _ = timeout(
            Duration::from_secs(4),
            connection.client.batch_execute("COMMIT"),
        )
        .await;
    });
    Ok(result)
}

pub async fn connect(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<PgConnection, AppError> {
    connect_with_credentials(
        profile,
        ConnectCredentials {
            database: password,
            ..Default::default()
        },
    )
    .await
}

pub async fn connect_with_credentials(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<PgConnection, AppError> {
    profile.validate()?;
    let connection_timeout = Duration::from_secs(u64::from(profile.connect_timeout_seconds));
    let mut config = Config::new();
    config
        .host(&profile.host)
        .port(profile.port)
        .user(&profile.user)
        .dbname(&profile.database)
        .application_name("RowQuill")
        .connect_timeout(connection_timeout);
    if let Some(password) = credentials.database {
        config.password(password);
    }
    let tls = match &profile.tls {
        TlsOptions::VerifyFull { ca_pem } => {
            config.ssl_mode(SslMode::Require);
            Some(connector(ca_pem.as_deref())?)
        }
        TlsOptions::Disabled => {
            config.ssl_mode(SslMode::Disable);
            None
        }
    };
    let (notices, _) = broadcast::channel(64);
    let notice_sink = notices.clone();
    let (debugger_notices, _) = broadcast::channel(4);
    let debugger_sink = debugger_notices.clone();
    let (client, task, tunnel) = timeout(connection_timeout, async {
        macro_rules! launch {
            ($future:expr) => {{
                let (client, mut connection) =
                    $future.await.map_err(|error| login_error(profile, error))?;
                let task = tokio::spawn(async move {
                    while let Some(Ok(message)) =
                        poll_fn(|context| connection.poll_message(context)).await
                    {
                        if let AsyncMessage::Notice(notice) = message {
                            let file = notice
                                .file()
                                .and_then(|path| path.rsplit(['/', '\\']).next());
                            if matches!(
                                (file, notice.routine()),
                                (Some("dbgcomm.c"), Some("dbgcomm_listen_for_proxy"))
                                    | (Some("plugin_debugger.c"), Some("connectAsServer"))
                            ) && let Some(target) = notice
                                .message()
                                .strip_prefix("PLDBGBREAK:")
                                .and_then(|value| value.parse::<i32>().ok())
                                .filter(|id| *id > 0)
                            {
                                let _ = debugger_sink.send(target);
                            }
                            let _ = notice_sink.send(notice.message().to_owned());
                        }
                    }
                });
                (client, task)
            }};
        }
        let tunnel = if let Some(ssh_config) = &profile.ssh {
            Some(
                crate::ssh::tunnel(
                    &profile.id,
                    ssh_config,
                    credentials.ssh,
                    connection_timeout,
                    credentials.reuse_tunnel,
                )
                .await?,
            )
        } else {
            None
        };
        let (client, task) = if let Some(tunnel) = &tunnel {
            let stream = tunnel.stream(&profile.host, profile.port).await?;
            match &tls {
                Some(connector) => {
                    let tls = tls_for_stream(connector, &stream, &profile.host)?;
                    launch!(config.connect_raw(stream, tls))
                }
                None => launch!(config.connect_raw(stream, NoTls)),
            }
        } else {
            match &tls {
                Some(connector) => launch!(config.connect(connector.clone())),
                None => launch!(config.connect(NoTls)),
            }
        };
        Ok::<_, AppError>((client, task, tunnel))
    })
    .await
    .map_err(|_| AppError::new("timeout", "The connection attempt timed out.", true))??;
    Ok(PgConnection {
        client,
        tls,
        task,
        notices,
        debugger_notices,
        tunnel,
        host: profile.host.clone(),
        port: profile.port,
    })
}

pub async fn test(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<ConnectionTest, AppError> {
    test_with_credentials(
        profile,
        ConnectCredentials {
            database: password,
            ..Default::default()
        },
    )
    .await
}

pub async fn test_with_credentials(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<ConnectionTest, AppError> {
    timeout(
        Duration::from_secs(u64::from(profile.connect_timeout_seconds)),
        async {
            let connection = connect_with_credentials(profile, credentials).await?;
            let row = connection
                .client
                .query_one(
                    "SELECT current_setting('server_version'), current_database()",
                    &[],
                )
                .await
                .map_err(connection_error)?;
            Ok(ConnectionTest {
                server_version: row.get(0),
                database: row.get(1),
            })
        },
    )
    .await
    .map_err(|_| AppError::new("timeout", "The connection attempt timed out.", true))?
}

/// Constructs a profile for integration-test database URLs.
pub fn profile_from_url(
    url: &str,
) -> Result<(ConnectionProfile, Option<Zeroizing<String>>), AppError> {
    let config: Config = url.parse().map_err(connection_error)?;
    let host = match config.get_hosts().first() {
        Some(Host::Tcp(host)) => host.clone(),
        _ => "localhost".into(),
    };
    let password = config
        .get_password()
        .map(|bytes| Zeroizing::new(String::from_utf8_lossy(bytes).into_owned()));
    Ok((
        ConnectionProfile {
            entra: None,
            engine: crate::profiles::Engine::Postgres,
            sqlite_path: None,
            sqlite_read_only: false,
            id: Uuid::new_v4().to_string(),
            label: "Integration PostgreSQL".into(),
            host,
            port: config.get_ports().first().copied().unwrap_or(5432),
            database: config.get_dbname().unwrap_or("postgres").into(),
            user: config.get_user().unwrap_or("postgres").into(),
            tls: TlsOptions::Disabled,
            environment: Environment::Local,
            group: None,
            save_history: false,
            grid_read_only: false,
            ssh: None,
            connect_timeout_seconds: 10,
            query_timeout_seconds: 120,
        },
        password,
    ))
}
