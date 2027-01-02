use crate::{
    entra::{self, Tokens},
    error::AppError,
    secrets::{CredentialStore, MemorySecrets},
    storage,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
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
    #[serde(default = "default_query_timeout")]
    pub query_timeout_seconds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sqlite_path: Option<String>,
    #[serde(default)]
    pub sqlite_read_only: bool,
}

fn default_timeout() -> u16 {
    10
}

fn default_query_timeout() -> u32 {
    120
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
    entra_access: Mutex<HashMap<String, (Uuid, Tokens)>>,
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

fn profile_missing() -> AppError {
    AppError::new(
        "profile_missing",
        "This connection no longer exists.",
        false,
    )
}

fn local_error() -> AppError {
    AppError::new("storage", "Local profile storage is unavailable.", true)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProfileRecord {
    #[serde(flatten)]
    profile: ConnectionProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entra_login_id: Option<Uuid>,
}

fn read_record(connection: &Connection, id: &str) -> Result<Option<ProfileRecord>, AppError> {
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

fn read_profile(connection: &Connection, id: &str) -> Result<Option<ConnectionProfile>, AppError> {
    Ok(read_record(connection, id)?.map(|record| record.profile))
}

fn saved_entra(
    connection: &Connection,
    profile: &ConnectionProfile,
) -> Result<(Uuid, ProfileRecord), AppError> {
    let record = read_record(connection, &profile.id)?
        .filter(|record| entra::same_target(&record.profile, profile))
        .ok_or_else(entra::sign_in_required)?;
    Ok((
        record.entra_login_id.ok_or_else(entra::sign_in_required)?,
        record,
    ))
}

fn stored_refresh(login_id: Uuid, token: &str) -> Result<Zeroizing<String>, AppError> {
    serde_json::to_string(&(login_id, token))
        .map(Zeroizing::new)
        .map_err(|_| local_error())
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
        if !(10..=86_400).contains(&self.query_timeout_seconds) {
            return Err(AppError::new(
                "query_timeout_range",
                "Enter a query timeout between 10 and 86,400 seconds.",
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
    #[cfg(feature = "desktop")]
    pub(crate) fn with_current_profile<T>(
        &self,
        expected: &ConnectionProfile,
        id: &str,
        database: &str,
        run: impl FnOnce(Engine) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let storage = self.connection.lock().map_err(|_| local_error())?;
        let record = read_record(&storage, id)?.ok_or_else(profile_missing)?;
        if record.profile != *expected || record.profile.database != database {
            return Err(AppError::new(
                "favorite_stale",
                "The connection changed. Open the object again.",
                true,
            ));
        }
        run(record.profile.engine)
    }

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
        read_profile(&connection, id)?.ok_or_else(profile_missing)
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
            let (login_id, _) = saved_entra(&database, profile)?;
            Ok(self
                .entra_access
                .lock()
                .map_err(|_| local_error())?
                .get(&profile.id)
                .filter(|(id, entry)| {
                    *id == login_id && entry.expires > Instant::now() + Duration::from_secs(30)
                })
                .map(|(_, entry)| entry.access.clone()))
        };
        if let Some(access) = live()? {
            return Ok(Some(access));
        }
        let _refresh_gate = self.entra_refresh.lock().await;
        if let Some(access) = live()? {
            return Ok(Some(access));
        }
        let key = entra_key(&profile.id);
        let (login_id, stored) = {
            let database = self.connection.lock().map_err(|_| local_error())?;
            let (login_id, _) = saved_entra(&database, profile)?;
            let stored = self
                .system_secrets
                .get(&key)?
                .ok_or_else(entra::sign_in_required)?;
            (login_id, stored)
        };
        let (credential_id, refresh): (Uuid, String) =
            serde_json::from_str(&stored).map_err(|_| entra::sign_in_required())?;
        let refresh = Zeroizing::new(refresh);
        if credential_id != login_id {
            return Err(entra::sign_in_required());
        }
        let renewed = entra::refresh(config, &refresh).await;
        let mut database = self.connection.lock().map_err(|_| local_error())?;
        // Coordinate with profile updates in other RowQuill instances before rotating a credential.
        let transaction = database
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage::sqlite_error)?;
        let (current_id, record) = saved_entra(&transaction, profile)?;
        let mut access = self.entra_access.lock().map_err(|_| local_error())?;
        if current_id != login_id || self.system_secrets.get(&key)?.as_ref() != Some(&stored) {
            return Err(entra::sign_in_required());
        }
        match renewed {
            Ok(mut renewed) => {
                if let Some(next) = renewed.refresh.take() {
                    self.system_secrets
                        .put(&key, Some(&stored_refresh(login_id, &next)?))?;
                }
                transaction.commit().map_err(storage::sqlite_error)?;
                let token = renewed.access.clone();
                access.insert(profile.id.clone(), (login_id, renewed));
                Ok(Some(token))
            }
            Err(error) => {
                if error.code == "entra_sign_in" {
                    self.clear_entra_login(transaction, record)?;
                    access.remove(&profile.id);
                }
                Err(error)
            }
        }
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn forget_entra(&self, id: &str) -> Result<(), AppError> {
        let mut database = self.connection.lock().map_err(|_| local_error())?;
        let transaction = database
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage::sqlite_error)?;
        let record = read_record(&transaction, id)?
            .filter(|record| record.profile.entra.is_some())
            .ok_or_else(entra::sign_in_required)?;
        let mut access = self.entra_access.lock().map_err(|_| local_error())?;
        self.clear_entra_login(transaction, record)?;
        access.remove(id);
        Ok(())
    }

    fn clear_entra_login(
        &self,
        transaction: Transaction<'_>,
        mut record: ProfileRecord,
    ) -> Result<(), AppError> {
        record.entra_login_id = None;
        let json = serde_json::to_string(&record).map_err(|_| local_error())?;
        let id = &record.profile.id;
        transaction
            .execute(
                "UPDATE profiles SET profile_json = ?1 WHERE id = ?2",
                params![json, id],
            )
            .map_err(storage::sqlite_error)?;
        self.commit_credentials(transaction, &[(&entra_key(id), CredentialChange::Forget)])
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
        let previous = read_record(&transaction, &profile.id)?;
        let same_target = previous
            .as_ref()
            .is_some_and(|saved| entra::same_target(&saved.profile, &profile));
        if profile.entra.is_some() && login.is_none() && !same_target {
            return Err(entra::sign_in_required());
        }
        let new_login_id = login.as_ref().map(|_| Uuid::new_v4());
        let binding = new_login_id.or_else(|| {
            previous
                .as_ref()
                .filter(|_| same_target)
                .and_then(|saved| saved.entra_login_id)
        });
        let previous = previous.map(|record| record.profile);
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
        let contents = serde_json::to_string(&ProfileRecord {
            profile: profile.clone(),
            entra_login_id: binding,
        })
        .map_err(|_| local_error())?;
        transaction.execute("INSERT INTO profiles (id, label, profile_json) VALUES (?1, ?2, ?3)
            ON CONFLICT(id) DO UPDATE SET label = excluded.label, profile_json = excluded.profile_json",
            params![profile.id, profile.label, contents]).map_err(storage::sqlite_error)?;
        if previous.as_ref().is_some_and(|saved| {
            saved.engine != profile.engine
                || saved.database != profile.database
                || saved.sqlite_path != profile.sqlite_path
                || saved.host != profile.host
                || saved.port != profile.port
                || saved.user != profile.user
                || !same_ssh_credential_scope(saved.ssh.as_ref(), profile.ssh.as_ref())
        }) {
            crate::favorites::clear(&transaction, &profile.id)?;
            transaction
                .execute(
                    "DELETE FROM parameter_presets WHERE profile_id = ?1",
                    [&profile.id],
                )
                .map_err(storage::sqlite_error)?;
        }
        let ssh_id = format!("ssh/{}", profile.id);
        let enterprise_id = entra_key(&profile.id);
        let changed_target = previous
            .as_ref()
            .is_some_and(|saved| saved.entra.is_some() && !same_target);
        let mut login = login.map(|login| login.tokens);
        let entra_change = if let Some((login_id, tokens)) = new_login_id.zip(login.as_mut()) {
            tokens
                .refresh
                .take()
                .filter(|_| cfg!(any(windows, target_os = "macos")))
                .map(|token| stored_refresh(login_id, &token))
                .transpose()?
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
        if let Some(entry) = new_login_id.zip(login) {
            access.insert(profile.id.clone(), entry);
        } else if changed_target {
            access.remove(&profile.id);
        }
        crate::ssh::invalidate(&profile.id);
        Ok(profile)
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn remove_profile(&self, id: &str) -> Result<(), AppError> {
        let mut database = self.connection.lock().map_err(|_| local_error())?;
        let transaction = database.transaction().map_err(storage::sqlite_error)?;
        let removed = transaction
            .execute("DELETE FROM profiles WHERE id = ?1", [id])
            .map_err(storage::sqlite_error)?;
        if removed == 0 {
            return Err(profile_missing());
        }
        crate::favorites::clear(&transaction, id)?;
        transaction
            .execute("DELETE FROM trusted_targets WHERE profile_id = ?1", [id])
            .map_err(storage::sqlite_error)?;
        transaction
            .execute(
                "UPDATE safety_policies SET masking_json = 'null', affected_rows_limit = NULL,
            idle_minutes = 5, audit_enabled = 0, allow_original_backup = NULL WHERE profile_id = ?1",
                [id],
            )
            .map_err(storage::sqlite_error)?;
        transaction
            .execute("DELETE FROM parameter_presets WHERE profile_id = ?1", [id])
            .map_err(storage::sqlite_error)?;
        transaction
            .execute("DELETE FROM view_rules WHERE profile_id = ?1", [id])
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
        profiles.remove_profile(id).unwrap();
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

    #[test]
    fn removes_an_ordinary_profile_and_its_secrets() {
        let (root, store, profiles, mut profile) = setup();
        profile.entra = None;
        profile.ssh = Some(
            serde_json::from_value(json!({
                "host": "bastion", "port": 22, "user": "tunnel", "auth": { "method": "password" }, "knownHosts": root.path().join("known_hosts")
            }))
            .unwrap(),
        );
        let id = &profile.id;
        let secret = |value: &str| CredentialChange::Set {
            password: value.to_string().into(),
            remember: true,
        };
        profiles
            .save_with_ssh(profile.clone(), secret("database"), secret("tunnel"))
            .unwrap();
        assert!(store.get(id).unwrap().is_some());
        assert!(store.get(&format!("ssh/{id}")).unwrap().is_some());
        let left = || -> u32 {
            let db = profiles.connection.lock().unwrap();
            let sql = "SELECT (SELECT COUNT(*) FROM diagram_layouts) + (SELECT COUNT(*) FROM query_designs)
                + (SELECT COUNT(*) FROM safety_policies WHERE allow_original_backup IS NOT NULL)";
            db.query_row(sql, [], |row| row.get(0)).unwrap()
        };
        profiles.connection.lock().unwrap().execute_batch(&format!("INSERT INTO diagram_layouts VALUES ('{id}', 't', 's', '{{}}');
            INSERT INTO query_designs VALUES ('{id}', 't', 's', '{{}}');
            INSERT INTO safety_policies(profile_id, allow_original_backup) VALUES ('{id}', 1) ON CONFLICT(profile_id) DO UPDATE SET allow_original_backup = 1;")).unwrap();
        assert_eq!(left(), 3);
        profiles.remove_profile(id).unwrap();
        assert_eq!(left(), 0);
        assert_eq!(profiles.get(id).unwrap_err().code, "profile_missing");
        assert!(store.get(id).unwrap().is_none());
        assert!(store.get(&format!("ssh/{id}")).unwrap().is_none());
        assert_eq!(
            profiles.remove_profile(id).unwrap_err().code,
            "profile_missing"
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
        let denied = profiles
            .save(moved.clone(), CredentialChange::Keep)
            .unwrap_err();
        assert_eq!(denied.code, "entra_sign_in");
        assert_eq!(profiles.get(&profile.id).unwrap().host, profile.host);
        let mut replacement = login(&moved);
        replacement.tokens.refresh = None;
        let saved = profiles
            .save_with_entra(
                moved,
                CredentialChange::Keep,
                CredentialChange::Keep,
                Some(replacement),
            )
            .unwrap();
        assert!(store.get(&entra_key(&saved.id)).unwrap().is_none());
    }

    #[tokio::test]
    async fn reauthentication_in_another_instance_invalidates_the_old_access_cache() {
        let (root, store, first, profile) = setup();
        first
            .save_with_entra(
                profile.clone(),
                CredentialChange::Keep,
                CredentialChange::Keep,
                Some(login(&profile)),
            )
            .unwrap();
        let database = root.path().join("profiles.sqlite");
        let first_binding = read_record(&first.connection.lock().unwrap(), &profile.id)
            .unwrap()
            .unwrap()
            .entra_login_id
            .unwrap();
        let second = Profiles::open(&database, store.clone()).unwrap();
        let mut moved = profile.clone();
        moved.host = "other.postgres.database.azure.com".into();
        let mut replacement = login(&moved);
        replacement.tokens.refresh = None;
        let saved = second
            .save_with_entra(
                moved,
                CredentialChange::Keep,
                CredentialChange::Keep,
                Some(replacement),
            )
            .unwrap();
        let current = first.get(&saved.id).unwrap();
        let denied = first
            .database_secret_for(&current)
            .await
            .expect_err("must not reuse another instance's old access token");
        assert_eq!(denied.code, "entra_sign_in");
        let stale = stored_refresh(first_binding, "stale-fixture-refresh").unwrap();
        store.put(&entra_key(&current.id), Some(&stale)).unwrap();
        assert_eq!(
            first.database_secret_for(&current).await.unwrap_err().code,
            "entra_sign_in"
        );
    }
}

#[cfg(test)]
mod query_timeout_tests {
    use super::*;

    #[test]
    fn query_timeout_defaults_to_120_and_stays_within_range() {
        let mut profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4(), "label": "Saved earlier", "host": "localhost", "port": 5432,
            "database": "postgres", "user": "postgres", "environment": "local", "saveHistory": true
        }))
        .unwrap();
        assert_eq!(profile.query_timeout_seconds, 120);
        for (seconds, valid) in [(9, false), (10, true), (86_400, true), (86_401, false)] {
            profile.query_timeout_seconds = seconds;
            assert_eq!(profile.validate().is_ok(), valid, "{seconds}");
        }
    }
}
