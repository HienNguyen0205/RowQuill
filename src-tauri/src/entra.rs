use crate::{
    error::AppError,
    profiles::{ConnectionProfile, Engine, TlsOptions},
};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::time::Instant;
use uuid::Uuid;
use zeroize::Zeroizing;

const AUTHORITY: &str = "https://login.microsoftonline.com";
#[cfg(feature = "desktop")]
pub(crate) const VERIFICATION_URL: &str = "https://microsoft.com/devicelogin";
const REMEMBER_SCOPE: &str = "https://ossrdbms-aad.database.windows.net/.default offline_access";
const MAX_RESPONSE: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntraConfig {
    pub tenant_id: Uuid,
    pub client_id: Uuid,
}

pub(crate) fn validate_target(profile: &ConnectionProfile) -> Result<(), AppError> {
    let Some(entra) = &profile.entra else {
        return Ok(());
    };
    if entra.tenant_id.is_nil() || entra.client_id.is_nil() {
        return Err(AppError::new(
            "entra_config",
            "Enter the Microsoft Entra tenant and application IDs.",
            false,
        ));
    }
    let host = profile.host.to_ascii_lowercase();
    let server = host
        .strip_suffix(".postgres.database.azure.com")
        .filter(|server| {
            !server.is_empty()
                && server.len() <= 63
                && server
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && server
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && server
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    if profile.engine != Engine::Postgres
        || server.is_none()
        || profile.port != 5432
        || profile.ssh.is_some()
        || !matches!(&profile.tls, TlsOptions::VerifyFull { ca_pem: None })
    {
        return Err(AppError::new(
            "entra_target",
            "Use a direct Azure PostgreSQL server on port 5432 with system TLS verification.",
            false,
        ));
    }
    Ok(())
}

pub(crate) fn same_target(left: &ConnectionProfile, right: &ConnectionProfile) -> bool {
    left.entra.is_some()
        && left.entra == right.entra
        && left.id == right.id
        && left.engine == right.engine
        && left.host.eq_ignore_ascii_case(&right.host)
        && left.port == right.port
        && left.user == right.user
        && left.database == right.database
        && left.tls == right.tls
        && left.ssh == right.ssh
}

pub(crate) fn sign_in_required() -> AppError {
    AppError::new(
        "entra_sign_in",
        "Open connection settings and sign in with Microsoft Entra.",
        true,
    )
}

fn network_error() -> AppError {
    AppError::new(
        "entra_network",
        "Could not reach Microsoft Entra. Check your network and try again.",
        true,
    )
}

fn response_error() -> AppError {
    AppError::new(
        "entra_response",
        "Microsoft Entra returned an unexpected response.",
        true,
    )
}

#[cfg(any(feature = "desktop", test))]
mod device;
#[cfg(feature = "desktop")]
pub(crate) use device::{DeviceCode, Prompt, begin, poll};

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    token_type: String,
    expires_in: u64,
}

#[derive(Clone)]
pub(crate) struct Tokens {
    pub(crate) access: Zeroizing<String>,
    pub(crate) refresh: Option<Zeroizing<String>>,
    pub(crate) expires: Instant,
}

impl Tokens {
    fn from_response(body: TokenResponse, keep_refresh: bool) -> Result<Self, AppError> {
        let access = Zeroizing::new(body.access_token);
        let refresh = body
            .refresh_token
            .map(Zeroizing::new)
            .filter(|value| keep_refresh && secret_valid(value));
        if !body.token_type.eq_ignore_ascii_case("Bearer")
            || body.expires_in <= 30
            || !secret_valid(&access)
        {
            return Err(response_error());
        }
        Ok(Self {
            access,
            refresh,
            expires: Instant::now() + Duration::from_secs(body.expires_in.min(24 * 60 * 60)),
        })
    }
}

fn secret_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_RESPONSE / 2
        && value.bytes().all(|byte| byte.is_ascii_graphic())
}

#[derive(Deserialize)]
struct ErrorResponse {
    error: String,
}

enum Reply<T> {
    Success(T),
    Rejected(String),
    SlowDown,
}

struct EntraClient {
    http: Client,
    authority: String,
}

fn http_builder() -> Result<reqwest::ClientBuilder, AppError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|_| network_error())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Client::builder()
        .redirect(Policy::none())
        .timeout(REQUEST_TIMEOUT)
        .tls_backend_preconfigured(tls))
}

fn client() -> Result<&'static EntraClient, AppError> {
    static CLIENT: OnceLock<Result<EntraClient, AppError>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            let http = http_builder()?
                .https_only(true)
                .build()
                .map_err(|_| network_error())?;
            Ok(EntraClient {
                http,
                authority: AUTHORITY.into(),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

impl EntraClient {
    async fn post<T: DeserializeOwned>(
        &self,
        tenant: Uuid,
        endpoint: &str,
        form: &[(&str, &str)],
    ) -> Result<Reply<T>, AppError> {
        let url = format!("{}/{tenant}/oauth2/v2.0/{endpoint}", self.authority);
        let mut response = self
            .http
            .post(url)
            .form(form)
            .send()
            .await
            .map_err(|_| network_error())?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Ok(Reply::SlowDown);
        }
        if status.is_server_error() {
            return Err(network_error());
        }
        if !status.is_success()
            && status != StatusCode::BAD_REQUEST
            && status != StatusCode::UNAUTHORIZED
        {
            return Err(response_error());
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| network_error())? {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(response_error());
            }
            bytes.extend_from_slice(&chunk);
        }
        if status.is_success() {
            Ok(Reply::Success(
                serde_json::from_slice(&bytes).map_err(|_| response_error())?,
            ))
        } else {
            let body: ErrorResponse =
                serde_json::from_slice(&bytes).map_err(|_| response_error())?;
            Ok(Reply::Rejected(body.error))
        }
    }

    async fn refresh(&self, config: &EntraConfig, refresh: &str) -> Result<Tokens, AppError> {
        let client_id = config.client_id.to_string();
        match self
            .post(
                config.tenant_id,
                "token",
                &[
                    ("grant_type", "refresh_token"),
                    ("client_id", &client_id),
                    ("refresh_token", refresh),
                    ("scope", REMEMBER_SCOPE),
                ],
            )
            .await?
        {
            Reply::Success(response) => Tokens::from_response(response, true),
            Reply::Rejected(error)
                if matches!(
                    error.as_str(),
                    "invalid_grant"
                        | "interaction_required"
                        | "login_required"
                        | "consent_required"
                ) =>
            {
                Err(sign_in_required())
            }
            Reply::Rejected(_) => Err(AppError::new(
                "entra_rejected",
                "Microsoft Entra could not renew the sign-in. Check the application and tenant policy.",
                true,
            )),
            Reply::SlowDown => Err(network_error()),
        }
    }
}

pub(crate) async fn refresh(config: &EntraConfig, token: &str) -> Result<Tokens, AppError> {
    client()?.refresh(config, token).await
}
