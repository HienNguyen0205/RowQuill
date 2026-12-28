use crate::{
    entra::{self, Tokens},
    error::AppError,
    secrets::{CredentialStore, MemorySecrets},
    storage,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;
use uuid::Uuid;
use zeroize::Zeroizing;

pub use crate::entra::EntraConfig;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TlsOptions {
    VerifyFull { ca_pem: Option<String> },
    Disabled,
}

impl Default for TlsOptions {
    fn default() -> Self {
        Self::VerifyFull { ca_pem: None }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Postgres,
    Mysql,
    Sqlite,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Environment {
    Local,
    Development,
    Staging,
    Production,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub engine: Engine,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    pub database: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub tls: TlsOptions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entra: Option<EntraConfig>,
    pub environment: Environment,
    pub group: Option<String>,
    pub save_history: bool,
    #[serde(default)]
    pub grid_read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<crate::ssh::SshConfig>,
    #[serde(default = "default_timeout")]
    pub connect_timeout_seconds: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sqlite_path: Option<String>,
    #[serde(default)]
    pub sqlite_read_only: bool,
}

fn default_timeout() -> u16 {
    10
}

pub enum CredentialChange {
    Keep,
    Forget,
    Set {
        password: Zeroizing<String>,
        remember: bool,
    },
}

pub struct Profiles {
    connection: Mutex<Connection>,
    system_secrets: Arc<dyn CredentialStore>,
    session_secrets: MemorySecrets,
    entra_access: Mutex<HashMap<String, Tokens>>,
    entra_refresh: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub(crate) struct EntraLogin {
    pub(crate) profile: ConnectionProfile,
    pub(crate) tokens: Tokens,
}

fn entra_key(id: &str) -> String {
    format!("entra/{id}")
}

fn local_error() -> AppError {
    AppError::new("storage", "Local profile storage is unavailable.", true)
}

fn read_profile(connection: &Connection, id: &str) -> Result<Option<ConnectionProfile>, AppError> {
    let contents: Option<String> = connection
        .query_row(
            "SELECT profile_json FROM profiles WHERE id=?1",
            [id],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage::sqlite_error)?;
    contents
        .map(|json| serde_json::from_str(&json).map_err(|_| local_error()))
        .transpose()
}

fn same_ssh_credential_scope(
    current: Option<&crate::ssh::SshConfig>,
    previous: Option<&crate::ssh::SshConfig>,
) -> bool {
    match (current, previous) {
        (Some(current), Some(previous)) => {
            current.host == previous.host
                && current.port == previous.port
                && current.user == previous.user
                && current.auth == previous.auth
        }
        (None, None) => true,
        _ => false,
    }
}

impl ConnectionProfile {
    pub fn validate(&self) -> Result<(), AppError> {
        if Uuid::parse_str(&self.id).is_err()
            || [&self.label, &self.database]
                .iter()
                .any(|value| value.trim().is_empty() || value.len() > 512)
            || (self.engine != Engine::Sqlite
                && (self.port == 0
                    || [&self.host, &self.user].iter().any(|value| {
                        value.trim().is_empty() || value.len() > 512 || value.contains('\0')
                    })))
        {
            return Err(AppError::new(
                "invalid_profile",
                "Enter a name, host, port, database and user.",
                false,
            ));
        }
        if self.engine == Engine::Sqlite
            && !self.sqlite_path.as_deref().is_some_and(|path| {
                path.len() <= 32_767 && !path.contains('\0') && Path::new(path).is_absolute()
            })
        {
            return Err(AppError::new(
                "sqlite_path",
                "Choose an existing SQLite database file by its absolute path.",
                false,
            ));
        }
        if self.engine != Engine::Postgres && self.ssh.is_some() {
            return Err(AppError::new(
                "engine_feature",
                "SSH tunnels are currently available for PostgreSQL connections.",
                false,
            ));
        }
        if matches!(&self.tls, TlsOptions::VerifyFull { ca_pem: Some(pem) } if pem.len() > 1_048_576)
        {
            return Err(AppError::new(
                "invalid_profile",
                "The CA certificate file must be at most 1 MiB.",
                false,
            ));
        }
        if !(3..=120).contains(&self.connect_timeout_seconds) {
            return Err(AppError::new(
                "connection_timeout_range",
                "Enter a connection timeout between 3 and 120 seconds.",
                false,
            ));
        }
        if let Some(ssh) = &self.ssh {
            ssh.validate()?;
        }
        entra::validate_target(self)
    }

    fn shares_password_with(&self, other: &Self) -> bool {
        self.engine != Engine::Sqlite
            && self.engine == other.engine
            && self.entra.is_none()
            && other.entra.is_none()
            && self.host == other.host
            && self.port == other.port
            && self.user == other.user
            && self.tls == other.tls
            && self.ssh == other.ssh
    }
}

impl Profiles {
    pub fn open(path: &Path, system_secrets: Arc<dyn CredentialStore>) -> Result<Self, AppError> {
        Ok(Self {
            connection: Mutex::new(storage::open(path)?),
            system_secrets,
            session_secrets: MemorySecrets::default(),
            entra_access: Mutex::new(HashMap::new()),
            entra_refresh: tokio::sync::Mutex::new(()),
        })
    }

    pub fn list(&self) -> Result<Vec<ConnectionProfile>, AppError> {
        let connection = self.connection.lock().map_err(|_| local_error())?;
        let mut statement = connection
            .prepare("SELECT profile_json FROM profiles ORDER BY label COLLATE NOCASE, id")
            .map_err(storage::sqlite_error)?;
        let profiles = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(storage::sqlite_error)?;
        profiles
            .map(|row| {
                serde_json::from_str(&row.map_err(storage::sqlite_error)?)
                    .map_err(|_| local_error())
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Result<ConnectionProfile, AppError> {
        let connection = self.connection.lock().map_err(|_| local_error())?;
        read_profile(&connection, id)?.ok_or_else(|| {
            AppError::new(
                "profile_missing",
                "This connection no longer exists.",
                false,
            )
        })
    }

    pub fn password(&self, id: &str) -> Result<Option<Zeroizing<String>>, AppError> {
        if let Some(password) = self.session_secrets.get(id)? {
            return Ok(Some(password));
        }
        self.system_secrets.get(id)
    }

    pub fn password_for(
        &self,
        profile: &ConnectionProfile,
    ) -> Result<Option<Zeroizing<String>>, AppError> {
        if profile.engine == Engine::Sqlite || profile.entra.is_some() {
            return Ok(None);
        }
        let connection = self.connection.lock().map_err(|_| local_error())?;
        if read_profile(&connection, &profile.id)?
            .is_some_and(|saved| profile.shares_password_with(&saved))
        {
            self.password(&profile.id)
        } else {
            Ok(None)
        }
    }

    pub async fn database_secret_for(
        &self,
        profile: &ConnectionProfile,
    ) -> Result<Option<Zeroizing<String>>, AppError> {
        let Some(config) = &profile.entra else {
            return self.password_for(profile);
        };
        profile.validate()?;
        let live = || -> Result<Option<Zeroizing<String>>, AppError> {
            let database = self.connection.lock().map_err(|_| local_error())?;
            if !read_profile(&database, &profile.id)?
                .is_some_and(|saved| entra::same_target(&saved, profile))
            {
                return Err(entra::sign_in_required());
            }
            Ok(self
                .entra_access
                .lock()
                .map_err(|_| local_error())?
                .get(&profile.id)
                .filter(|entry| entry.expires > Instant::now() + Duration::from_secs(30))
                .map(|entry| entry.access.clone()))
        };
        if let Some(access) = live()? {
            return Ok(Some(access));
        }
        let _refresh_gate = self.entra_refresh.lock().await;
        if let Some(access) = live()? {
            return Ok(Some(access));
        }
        let key = entra_key(&profile.id);
        let refresh = {
            let database = self.connection.lock().map_err(|_| local_error())?;
            if !read_profile(&database, &profile.id)?
                .is_some_and(|saved| entra::same_target(&saved, profile))
            {
                return Err(entra::sign_in_required());
            }
            self.system_secrets
                .get(&key)?
                .ok_or_else(entra::sign_in_required)?
        };
        let renewed = entra::refresh(config, &refresh).await;
        let database = self.connection.lock().map_err(|_| local_error())?;
        let mut access = self.entra_access.lock().map_err(|_| local_error())?;
        if !read_profile(&database, &profile.id)?
            .is_some_and(|saved| entra::same_target(&saved, profile))
            || self.system_secrets.get(&key)?.as_ref() != Some(&refresh)
        {
            return Err(entra::sign_in_required());
        }
        match renewed {
            Ok(mut renewed) => {
                if let Some(next) = renewed.refresh.take() {
                    self.system_secrets.put(&key, Some(&next))?;
                }
                let token = renewed.access.clone();
                access.insert(profile.id.clone(), renewed);
                Ok(Some(token))
            }
            Err(error) => {
                if error.code == "entra_sign_in" {
                    self.system_secrets.put(&key, None)?;
                    access.remove(&profile.id);
                }
                Err(error)
            }
        }
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn forget_entra(&self, id: &str) -> Result<(), AppError> {
        let database = self.connection.lock().map_err(|_| local_error())?;
        if !read_profile(&database, id)?.is_some_and(|profile| profile.entra.is_some()) {
            return Err(entra::sign_in_required());
        }
        let mut access = self.entra_access.lock().map_err(|_| local_error())?;
        self.system_secrets.put(&entra_key(id), None)?;
        access.remove(id);
        Ok(())
    }

    pub fn ssh_password_for(
        &self,
        profile: &ConnectionProfile,
    ) -> Result<Option<Zeroizing<String>>, AppError> {
        if profile.ssh.is_none() {
            return Ok(None);
        }
        let connection = self.connection.lock().map_err(|_| local_error())?;
        let saved = read_profile(&connection, &profile.id)?;
        if same_ssh_credential_scope(
            profile.ssh.as_ref(),
            saved.as_ref().and_then(|profile| profile.ssh.as_ref()),
        ) {
            self.password(&format!("ssh/{}", profile.id))
        } else {
            Ok(None)
        }
    }

    pub fn save(
        &self,
        profile: ConnectionProfile,
        change: CredentialChange,
    ) -> Result<ConnectionProfile, AppError> {
        self.save_with_ssh(profile, change, CredentialChange::Keep)
    }

    pub fn save_with_ssh(
        &self,
        profile: ConnectionProfile,
        change: CredentialChange,
        ssh_change: CredentialChange,
    ) -> Result<ConnectionProfile, AppError> {
        self.save_with_entra(profile, change, ssh_change, None)
    }

    pub(crate) fn save_with_entra(
        &self,
        profile: ConnectionProfile,
        change: CredentialChange,
        ssh_change: CredentialChange,
        login: Option<EntraLogin>,
    ) -> Result<ConnectionProfile, AppError> {
        profile.validate()?;
        if login.as_ref().is_some_and(|login| {
            !entra::same_target(&login.profile, &profile)
                || login.tokens.expires <= Instant::now() + Duration::from_secs(30)
        }) {
            return Err(entra::sign_in_required());
        }
        if profile.entra.is_some() && matches!(&change, CredentialChange::Set { .. }) {
            return Err(AppError::new(
                "entra_password",
                "Use Microsoft Entra sign-in for this connection.",
                false,
            ));
        }
        let mut connection = self.connection.lock().map_err(|_| local_error())?;
        let transaction = connection.transaction().map_err(storage::sqlite_error)?;
        let previous = read_profile(&transaction, &profile.id)?;
        let change = if profile.engine == Engine::Sqlite || profile.entra.is_some() {
            if previous
                .as_ref()
                .is_some_and(|saved| saved.engine != Engine::Sqlite && saved.entra.is_none())
            {
                CredentialChange::Forget
            } else {
                CredentialChange::Keep
            }
        } else if matches!(change, CredentialChange::Keep)
            && previous
                .as_ref()
                .is_some_and(|saved| !profile.shares_password_with(saved))
        {
            CredentialChange::Forget
        } else {
            change
        };
        let ssh_change = if matches!(ssh_change, CredentialChange::Keep)
            && !same_ssh_credential_scope(
                profile.ssh.as_ref(),
                previous.as_ref().and_then(|profile| profile.ssh.as_ref()),
            ) {
            CredentialChange::Forget
        } else {
            ssh_change
        };
        let contents = serde_json::to_string(&profile).map_err(|_| local_error())?;
        transaction.execute("INSERT INTO profiles (id, label, profile_json) VALUES (?1, ?2, ?3)
            ON CONFLICT(id) DO UPDATE SET label = excluded.label, profile_json = excluded.profile_json",
            params![profile.id, profile.label, contents]).map_err(storage::sqlite_error)?;
        let ssh_id = format!("ssh/{}", profile.id);
        let enterprise_id = entra_key(&profile.id);
        let changed_target = previous
            .as_ref()
            .is_some_and(|saved| saved.entra.is_some() && !entra::same_target(saved, &profile));
        let mut login = login.map(|login| login.tokens);
        let entra_change = if let Some(tokens) = &mut login {
            tokens
                .refresh
                .take()
                .filter(|_| cfg!(any(windows, target_os = "macos")))
                .map_or(CredentialChange::Forget, |password| CredentialChange::Set {
                    password,
                    remember: true,
                })
        } else if changed_target {
            CredentialChange::Forget
        } else {
            CredentialChange::Keep
        };
        let changes = [
            (profile.id.as_str(), change),
            (ssh_id.as_str(), ssh_change),
            (enterprise_id.as_str(), entra_change),
        ];
        let mut access = self.entra_access.lock().map_err(|_| local_error())?;
        self.commit_credentials(transaction, &changes)?;
        if let Some(tokens) = login {
            access.insert(profile.id.clone(), tokens);
        } else if changed_target {
            access.remove(&profile.id);
        }
        crate::ssh::invalidate(&profile.id);
        Ok(profile)
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn remove_entra_profile(&self, id: &str) -> Result<(), AppError> {
        let mut database = self.connection.lock().map_err(|_| local_error())?;
        let transaction = database.transaction().map_err(storage::sqlite_error)?;
        if !read_profile(&transaction, id)?.is_some_and(|profile| profile.entra.is_some()) {
            return Err(entra::sign_in_required());
        }
        transaction
            .execute("DELETE FROM profiles WHERE id = ?1", [id])
            .map_err(storage::sqlite_error)?;
        let mut access = self.entra_access.lock().map_err(|_| local_error())?;
        self.commit_credentials(
            transaction,
            &[
                (id, CredentialChange::Forget),
                (&format!("ssh/{id}"), CredentialChange::Forget),
                (&entra_key(id), CredentialChange::Forget),
            ],
        )?;
        access.remove(id);
        crate::ssh::invalidate(id);
        Ok(())
    }

    fn commit_credentials(
        &self,
        transaction: Transaction<'_>,
        changes: &[(&str, CredentialChange)],
    ) -> Result<(), AppError> {
        let mut backups = Vec::new();
        for (id, change) in changes {
            if !matches!(change, CredentialChange::Keep) {
                backups.push((
                    *id,
                    self.system_secrets.get(id)?,
                    self.session_secrets.get(id)?,
                ));
            }
        }
        let saved = (|| {
            for (id, change) in changes {
                let (system, session) = match change {
                    CredentialChange::Keep => continue,
                    CredentialChange::Forget => (None, None),
                    CredentialChange::Set {
                        password,
                        remember: true,
                    } => (Some(password.as_str()), None),
                    CredentialChange::Set {
                        password,
                        remember: false,
                    } => (None, Some(password.as_str())),
                };
                self.system_secrets.put(id, system)?;
                self.session_secrets.put(id, session)?;
            }
            transaction.commit().map_err(storage::sqlite_error)
        })();
        if let Err(error) = saved {
            let mut restored = true;
            for (id, system, session) in backups {
                let system = self
                    .system_secrets
                    .put(id, system.as_deref().map(String::as_str));
                let runtime = self
                    .session_secrets
                    .put(id, session.as_deref().map(String::as_str));
                restored &= system.is_ok() && runtime.is_ok();
            }
            return Err(if restored {
                error
            } else {
                AppError::new(
                    "credentials",
                    "Could not restore the previous credentials after a profile save error.",
                    true,
                )
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod entra_tests {
    use super::*;
    use serde_json::json;

    fn setup() -> (
        tempfile::TempDir,
        Arc<MemorySecrets>,
        Profiles,
        ConnectionProfile,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(MemorySecrets::default());
        let profiles =
            Profiles::open(&directory.path().join("profiles.sqlite"), store.clone()).unwrap();
        let profile = serde_json::from_value(json!({
            "id": Uuid::new_v4(), "label": "Entra test", "host": "orders.postgres.database.azure.com",
            "port": 5432, "database": "orders", "user": "analyst@example.com", "environment": "local", "saveHistory": false,
            "entra": { "tenantId": Uuid::new_v4(), "clientId": Uuid::new_v4() }
        })).unwrap();
        (directory, store, profiles, profile)
    }

    fn login(profile: &ConnectionProfile) -> EntraLogin {
        EntraLogin {
            profile: profile.clone(),
            tokens: Tokens {
                access: Zeroizing::new("fixture-access".into()),
                refresh: Some(Zeroizing::new("fixture-refresh".into())),
                expires: Instant::now() + Duration::from_secs(300),
            },
        }
    }

    #[tokio::test]
    async fn access_is_memory_only_and_forgetting_or_removing_clears_the_credentials() {
        let (_root, store, profiles, profile) = setup();
        let id = &profile.id;
        let save = || {
            profiles
                .save_with_entra(
                    profile.clone(),
                    CredentialChange::Keep,
                    CredentialChange::Keep,
                    Some(login(&profile)),
                )
                .unwrap()
        };
        let saved = save();
        assert_eq!(
            profiles
                .database_secret_for(&saved)
                .await
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("fixture-access")
        );
        assert!(store.get(id).unwrap().is_none());
        assert!(!serde_json::to_string(&saved).unwrap().contains("fixture-"));
        assert_eq!(
            store.get(&entra_key(id)).unwrap().is_some(),
            cfg!(any(windows, target_os = "macos"))
        );
        profiles.forget_entra(id).unwrap();
        assert!(store.get(&entra_key(id)).unwrap().is_none());
        assert_eq!(
            profiles
                .database_secret_for(&saved)
                .await
                .err()
                .unwrap()
                .code,
            "entra_sign_in"
        );
        save();
        profiles.remove_entra_profile(id).unwrap();
        assert_eq!(profiles.get(id).unwrap_err().code, "profile_missing");
        assert!(store.get(&entra_key(id)).unwrap().is_none());
        assert_eq!(
            profiles
                .database_secret_for(&saved)
                .await
                .err()
                .unwrap()
                .code,
            "entra_sign_in"
        );
    }

    #[tokio::test]
    async fn a_verified_login_cannot_be_saved_to_a_retargeted_profile() {
        let (_root, store, profiles, profile) = setup();
        let mut moved = profile.clone();
        moved.host = "other.postgres.database.azure.com".into();
        let denied = profiles.save_with_entra(
            moved.clone(),
            CredentialChange::Keep,
            CredentialChange::Keep,
            Some(login(&profile)),
        );
        assert_eq!(denied.err().unwrap().code, "entra_sign_in");
        profiles
            .save_with_entra(
                profile.clone(),
                CredentialChange::Keep,
                CredentialChange::Keep,
                Some(login(&profile)),
            )
            .unwrap();
        let saved = profiles.save(moved, CredentialChange::Keep).unwrap();
        assert!(store.get(&entra_key(&saved.id)).unwrap().is_none());
        assert_eq!(
            profiles
                .database_secret_for(&saved)
                .await
                .err()
                .unwrap()
                .code,
            "entra_sign_in"
        );
    }
}
