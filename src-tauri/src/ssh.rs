use crate::error::AppError;
use russh::{
    client,
    keys::{
        Error as KeyError, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
        known_hosts::check_known_hosts_path, load_secret_key,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, SystemTime},
};
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(
    tag = "method",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SshAuth {
    Password,
    PrivateKey { path: PathBuf },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub known_hosts: PathBuf,
    pub auth: SshAuth,
}

impl SshConfig {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.port == 0
            || [&self.host, &self.user]
                .iter()
                .any(|value| value.trim().is_empty() || value.len() > 512 || value.contains('\0'))
            || !self.known_hosts.is_absolute()
            || matches!(&self.auth, SshAuth::PrivateKey { path } if !path.is_absolute())
        {
            return Err(AppError::new(
                "ssh_settings",
                "Enter an SSH host and user, and choose local known_hosts and private key files as needed.",
                false,
            ));
        }
        Ok(())
    }
}

struct Verification {
    config: SshConfig,
    result: Arc<AtomicU8>,
}

impl client::Handler for Verification {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Host certificates are never requested, so only plain keys can be trusted.
        let PublicKeyOrCertificate::PublicKey { key, .. } = public_key else {
            self.result.store(2, Ordering::Relaxed);
            return Ok(false);
        };
        let config = self.config.clone();
        let key = key.clone();
        let status = tokio::task::spawn_blocking(move || verify_host_key(&config, &key))
            .await
            .unwrap_or(4);
        self.result.store(status, Ordering::Relaxed);
        Ok(status == 1)
    }
}

fn verify_host_key(config: &SshConfig, key: &PublicKey) -> u8 {
    let Ok(contents) = std::fs::read_to_string(&config.known_hosts) else {
        return 4;
    };
    let Ok(public_key) = key.to_openssh() else {
        return 4;
    };
    let encoded = public_key.split_whitespace().nth(1);
    if contents.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next() == Some("@revoked")
            && fields.nth(2).is_some_and(|value| Some(value) == encoded)
    }) {
        return 3;
    }
    match check_known_hosts_path(&config.host, config.port, key, &config.known_hosts) {
        Ok(true) => 1,
        Ok(false) => 2,
        Err(KeyError::KeyChanged { .. }) => 3,
        Err(_) => 4,
    }
}

pub struct TunnelHandle {
    handle: client::Handle<Verification>,
    config: SshConfig,
    known_hosts_modified: Option<SystemTime>,
    secret: Option<Zeroizing<String>>,
}

impl TunnelHandle {
    pub async fn stream(
        &self,
        host: &str,
        port: u16,
    ) -> Result<impl AsyncRead + AsyncWrite + Unpin + Send + 'static, AppError> {
        self.handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0)
            .await
            .map(|channel| channel.into_stream())
            .map_err(|_| {
                AppError::new(
                    "ssh_forward",
                    "SSH could not open a channel to the PostgreSQL server.",
                    true,
                )
            })
    }

    fn available(&self, config: &SshConfig, secret: Option<&str>) -> bool {
        !self.handle.is_closed()
            && self.config == *config
            && self.known_hosts_modified.is_some()
            && self.known_hosts_modified == modified(config)
            && self.secret.as_deref().map(String::as_str) == secret
    }
}

fn modified(config: &SshConfig) -> Option<SystemTime> {
    std::fs::metadata(&config.known_hosts).ok()?.modified().ok()
}

static TUNNELS: LazyLock<Mutex<HashMap<String, Weak<TunnelHandle>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn invalidate(profile_id: &str) {
    if let Ok(mut pool) = TUNNELS.lock() {
        pool.remove(profile_id);
    }
}

pub(crate) async fn tunnel(
    profile_id: &str,
    config: &SshConfig,
    secret: Option<&str>,
    timeout: Duration,
    reuse: bool,
) -> Result<Arc<TunnelHandle>, AppError> {
    if !reuse {
        return open_tunnel(config, secret, timeout).await.map(Arc::new);
    }
    if let Some(active) = TUNNELS
        .lock()
        .ok()
        .and_then(|pool| pool.get(profile_id)?.upgrade())
        .filter(|active| active.available(config, secret))
    {
        return Ok(active);
    }
    let opened = Arc::new(open_tunnel(config, secret, timeout).await?);
    if let Ok(mut pool) = TUNNELS.lock() {
        pool.retain(|_, value| value.strong_count() != 0);
        if let Some(active) = pool
            .get(profile_id)
            .and_then(Weak::upgrade)
            .filter(|active| active.available(config, secret))
        {
            return Ok(active);
        }
        pool.insert(profile_id.to_owned(), Arc::downgrade(&opened));
    }
    Ok(opened)
}

pub async fn open_tunnel(
    config: &SshConfig,
    secret: Option<&str>,
    timeout: Duration,
) -> Result<TunnelHandle, AppError> {
    config.validate()?;
    let known_hosts_modified = modified(config);
    if known_hosts_modified.is_none() {
        return Err(AppError::new(
            "ssh_known_hosts",
            "Choose a readable SSH known_hosts file with a trusted server key.",
            false,
        ));
    }
    let verification = Arc::new(AtomicU8::new(0));
    let handler = Verification {
        config: config.clone(),
        result: verification.clone(),
    };
    let mut options = client::Config::default();
    options.keepalive_interval = Some(Duration::from_secs(15));
    options.keepalive_max = 3;
    let options = Arc::new(options);
    let opened = tokio::time::timeout(timeout, async {
        let mut handle = client::connect(options, (config.host.as_str(), config.port), handler).await.map_err(|_| match verification.load(Ordering::Relaxed) {
            2 => AppError::new("ssh_host_unknown", "The SSH host key is not trusted. Verify the key and update known_hosts.", false),
            3 => AppError::new("ssh_host_key_changed", "The SSH host key changed. Verify the server before updating known_hosts.", false),
            4 => AppError::new("ssh_known_hosts", "RowQuill could not read the SSH known_hosts file.", false),
            _ => AppError::new("ssh_connect", "Could not establish an SSH connection. Check the host and port.", true),
        })?;
        let result = match &config.auth {
            SshAuth::Password => {
                let secret = secret.ok_or_else(|| AppError::new("ssh_credential", "Enter the SSH password for this connection.", false))?;
                handle.authenticate_password(&config.user, secret).await
            }
            SshAuth::PrivateKey { path } => {
                let path = path.clone();
                let passphrase = secret.map(|secret| Zeroizing::new(secret.to_owned()));
                let key = tokio::task::spawn_blocking(move || load_secret_key(path, passphrase.as_deref().map(String::as_str))).await.ok().and_then(Result::ok)
                    .ok_or_else(|| AppError::new("ssh_private_key", "Could not open the SSH private key. Check the file and optional passphrase.", false))?;
                let algorithm = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
                handle.authenticate_publickey(&config.user, PrivateKeyWithHashAlg::new(Arc::new(key), algorithm)).await
            }
        };
        if result.is_ok_and(|answer| answer.success()) { Ok(handle) }
        else { Err(AppError::new("ssh_authentication", "SSH rejected the selected user and credential.", false)) }
    }).await.map_err(|_| AppError::new("ssh_timeout", "The SSH connection attempt timed out.", true))??;
    Ok(TunnelHandle {
        handle: opened,
        config: config.clone(),
        known_hosts_modified,
        secret: secret.map(|value| Zeroizing::new(value.to_owned())),
    })
}
