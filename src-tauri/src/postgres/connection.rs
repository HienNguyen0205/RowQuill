use crate::{
    error::AppError,
    profiles::{ConnectionProfile, Environment, TlsOptions},
};
use futures_util::future::poll_fn;
use rustls::{ClientConfig, RootCertStore};
use serde::Serialize;
use std::{io::Cursor, time::Duration};
use tokio::{sync::broadcast, task::JoinHandle, time::timeout};
use tokio_postgres::{
    AsyncMessage, Client, Config, NoTls,
    config::{Host, SslMode},
};
use tokio_postgres_rustls::MakeRustlsConnect;
use uuid::Uuid;
use zeroize::Zeroizing;

const CONNECTION_TIMEOUT: Duration = Duration::from_secs(10);

pub struct PgConnection {
    pub client: Client,
    tls: Option<MakeRustlsConnect>,
    task: JoinHandle<()>,
    pub notices: broadcast::Sender<String>,
}

impl Drop for PgConnection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl PgConnection {
    pub async fn cancel(&self) -> Result<(), tokio_postgres::Error> {
        let token = self.client.cancel_token();
        match &self.tls {
            Some(tls) => token.cancel_query(tls.clone()).await,
            None => token.cancel_query(NoTls).await,
        }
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
        "Rowquill could not reach PostgreSQL. Check the host, port and network.",
        true,
    )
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

pub async fn connect(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<PgConnection, AppError> {
    profile.validate()?;
    let mut config = Config::new();
    config
        .host(&profile.host)
        .port(profile.port)
        .user(&profile.user)
        .dbname(&profile.database)
        .application_name("Rowquill")
        .connect_timeout(CONNECTION_TIMEOUT);
    if let Some(password) = password {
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
    let (client, task) = timeout(CONNECTION_TIMEOUT, async {
        macro_rules! launch {
            ($connector:expr) => {{
                let (client, mut connection) = config.connect($connector).await?;
                let task = tokio::spawn(async move {
                    while let Some(Ok(message)) =
                        poll_fn(|context| connection.poll_message(context)).await
                    {
                        if let AsyncMessage::Notice(notice) = message {
                            let _ = notice_sink.send(notice.message().to_owned());
                        }
                    }
                });
                Ok((client, task))
            }};
        }
        match &tls {
            Some(connector) => launch!(connector.clone()),
            None => launch!(NoTls),
        }
    })
    .await
    .map_err(|_| AppError::new("timeout", "The connection attempt timed out.", true))?
    .map_err(connection_error)?;
    Ok(PgConnection {
        client,
        tls,
        task,
        notices,
    })
}

pub async fn test(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<ConnectionTest, AppError> {
    timeout(CONNECTION_TIMEOUT, async {
        let connection = connect(profile, password).await?;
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
    })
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
        },
        password,
    ))
}
