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
        Ok(())
    }

    fn shares_password_with(&self, other: &Self) -> bool {
        self.engine != Engine::Sqlite
            && self.engine == other.engine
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
        if profile.engine == Engine::Sqlite {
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
        profile.validate()?;
        let mut connection = self.connection.lock().map_err(|_| local_error())?;
        let transaction = connection.transaction().map_err(storage::sqlite_error)?;
        let previous = read_profile(&transaction, &profile.id)?;
        let change = if profile.engine == Engine::Sqlite {
            if previous
                .as_ref()
                .is_some_and(|saved| saved.engine != Engine::Sqlite)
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
        let changes = [(&profile.id, change), (&ssh_id, ssh_change)];
        let mut backups = Vec::new();
        for (id, change) in &changes {
            if !matches!(change, CredentialChange::Keep) {
                backups.push((
                    *id,
                    self.system_secrets.get(id)?,
                    self.session_secrets.get(id)?,
                ));
            }
        }
        let saved = (|| {
            for (id, change) in &changes {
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
        crate::ssh::invalidate(&profile.id);
        Ok(profile)
    }
}
