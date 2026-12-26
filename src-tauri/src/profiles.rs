use crate::{
    error::AppError,
    secrets::{CredentialStore, MemorySecrets},
    storage,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use uuid::Uuid;
use zeroize::Zeroizing;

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
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub tls: TlsOptions,
    pub environment: Environment,
    pub group: Option<String>,
    pub save_history: bool,
    #[serde(default)]
    pub grid_read_only: bool,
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
}

fn local_error() -> AppError {
    AppError::new("storage", "Local profile storage is unavailable.", true)
}

impl ConnectionProfile {
    pub fn validate(&self) -> Result<(), AppError> {
        if Uuid::parse_str(&self.id).is_err()
            || self.port == 0
            || [&self.label, &self.host, &self.database, &self.user]
                .iter()
                .any(|value| value.trim().is_empty() || value.len() > 512)
        {
            return Err(AppError::new(
                "invalid_profile",
                "Enter a name, host, port, database and user.",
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
        Ok(())
    }
}

impl Profiles {
    pub fn open(path: &Path, system_secrets: Arc<dyn CredentialStore>) -> Result<Self, AppError> {
        Ok(Self {
            connection: Mutex::new(storage::open(path)?),
            system_secrets,
            session_secrets: MemorySecrets::default(),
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
        let contents = connection
            .query_row(
                "SELECT profile_json FROM profiles WHERE id = ?1",
                [id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(storage::sqlite_error)?;
        let contents = contents.ok_or_else(|| {
            AppError::new(
                "profile_missing",
                "This connection no longer exists.",
                false,
            )
        })?;
        serde_json::from_str(&contents).map_err(|_| local_error())
    }

    pub fn password(&self, id: &str) -> Result<Option<Zeroizing<String>>, AppError> {
        if let Some(password) = self.session_secrets.get(id)? {
            return Ok(Some(password));
        }
        self.system_secrets.get(id)
    }

    pub fn save(
        &self,
        profile: ConnectionProfile,
        change: CredentialChange,
    ) -> Result<ConnectionProfile, AppError> {
        profile.validate()?;
        let mut connection = self.connection.lock().map_err(|_| local_error())?;
        let transaction = connection.transaction().map_err(storage::sqlite_error)?;
        let contents = serde_json::to_string(&profile).map_err(|_| local_error())?;
        transaction.execute("INSERT INTO profiles (id, label, profile_json) VALUES (?1, ?2, ?3)
            ON CONFLICT(id) DO UPDATE SET label = excluded.label, profile_json = excluded.profile_json",
            params![profile.id, profile.label, contents]).map_err(storage::sqlite_error)?;
        if matches!(change, CredentialChange::Keep) {
            transaction.commit().map_err(storage::sqlite_error)?;
            return Ok(profile);
        }
        let old_system = self.system_secrets.get(&profile.id)?;
        let old_session = self.session_secrets.get(&profile.id)?;
        let (system, session) = match &change {
            CredentialChange::Keep | CredentialChange::Forget => (None, None),
            CredentialChange::Set {
                password,
                remember: true,
            } => (Some(password.as_str()), None),
            CredentialChange::Set {
                password,
                remember: false,
            } => (None, Some(password.as_str())),
        };
        self.system_secrets.put(&profile.id, system)?;
        let saved = self
            .session_secrets
            .put(&profile.id, session)
            .and_then(|()| transaction.commit().map_err(storage::sqlite_error));
        if let Err(error) = saved {
            self.system_secrets
                .put(&profile.id, old_system.as_deref().map(String::as_str))?;
            self.session_secrets
                .put(&profile.id, old_session.as_deref().map(String::as_str))?;
            return Err(error);
        }
        Ok(profile)
    }
}
