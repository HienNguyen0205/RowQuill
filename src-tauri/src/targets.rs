use crate::{
    profiles::{ConnectionProfile, Engine},
    ssh::SshConfig,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Identity is collected from the connection after authentication. The physical
/// identifier remains native and is absent when the server cannot provide one.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TargetIdentity {
    engine: Engine,
    host: String,
    port: u16,
    database: String,
    user: String,
    ssh: Option<SshConfig>,
    file: Option<PathBuf>,
    physical: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TrustState {
    Unverified,
    Limited,
    Verified,
    Changed,
}

impl TargetIdentity {
    #[cfg(feature = "desktop")]
    pub(crate) fn backup_key(&self) -> String {
        let database = (self.engine != Engine::Sqlite).then_some(&self.database);
        crate::backup::hash(
            &serde_json::to_vec(&(self.engine, database, &self.physical)).unwrap_or_default(),
        )
    }

    pub(crate) fn for_profile(profile: &ConnectionProfile, physical: Option<String>) -> Self {
        let file = profile
            .sqlite_path
            .as_deref()
            .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path)));
        Self {
            engine: profile.engine,
            host: profile.host.to_ascii_lowercase(),
            port: profile.port,
            database: profile.database.clone(),
            user: profile.user.clone(),
            ssh: profile.ssh.clone(),
            file,
            physical,
        }
    }

    /// Whether this identity was collected with the connection details that `profile` holds now.
    pub(crate) fn describes(&self, profile: &ConnectionProfile) -> bool {
        Self::for_profile(profile, self.physical.clone()) == *self
    }

    pub fn has_physical_id(&self) -> bool {
        self.physical.is_some()
    }

    pub(crate) fn same_physical_target(&self, other: &Self) -> bool {
        self.engine == other.engine
            && self.database == other.database
            && self.physical.is_some()
            && self.physical == other.physical
    }

    pub(crate) fn changes(&self, live: &Self) -> Vec<&'static str> {
        let mut changes = Vec::new();
        if self.engine != live.engine {
            changes.push("engine");
        }
        if (self.host.as_str(), self.port) != (live.host.as_str(), live.port) {
            changes.push("endpoint");
        }
        if self.database != live.database {
            changes.push("database");
        }
        if self.user != live.user {
            changes.push("user");
        }
        if self.ssh != live.ssh {
            changes.push("ssh");
        }
        if self.file != live.file {
            changes.push("file");
        }
        if self.physical.is_some() && self.physical != live.physical {
            changes.push("identity");
        }
        changes
    }
}

pub fn compare_target(old: &TargetIdentity, live: &TargetIdentity) -> TrustState {
    if !old.changes(live).is_empty() {
        TrustState::Changed
    } else if old.physical.is_none() || live.physical.is_none() {
        TrustState::Limited
    } else {
        TrustState::Verified
    }
}

pub(crate) async fn postgres(
    client: &tokio_postgres::Client,
    profile: &ConnectionProfile,
) -> TargetIdentity {
    let physical = tokio::time::timeout(
        Duration::from_secs(2),
        client.query_opt(
            "SELECT system_identifier::text FROM pg_catalog.pg_control_system()",
            &[],
        ),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .flatten()
    .and_then(|row| row.try_get(0).ok());
    TargetIdentity::for_profile(profile, physical)
}

pub(crate) async fn mysql(
    conn: &mut mysql_async::Conn,
    profile: &ConnectionProfile,
) -> TargetIdentity {
    use mysql_async::prelude::Queryable;
    let physical = tokio::time::timeout(
        Duration::from_secs(2),
        conn.query_first::<String, _>("SELECT @@GLOBAL.server_uuid"),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .flatten();
    TargetIdentity::for_profile(profile, physical)
}

pub(crate) fn sqlite(profile: &ConnectionProfile) -> TargetIdentity {
    let physical = profile
        .sqlite_path
        .as_deref()
        .and_then(|path| file_id(Path::new(path)));
    TargetIdentity::for_profile(profile, physical)
}

#[cfg(unix)]
fn file_id(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(path).ok()?;
    Some(format!("{}:{}", metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_id(path: &Path) -> Option<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let file = std::fs::File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The handle stays open and the output points to a correctly sized Win32 structure.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    (ok != 0 && (info.nFileIndexHigh != 0 || info.nFileIndexLow != 0)).then(|| {
        format!(
            "{}:{}:{}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        )
    })
}

#[cfg(not(any(unix, windows)))]
fn file_id(_: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s02_compare_target() {
        let old = TargetIdentity {
            engine: Engine::Sqlite,
            host: String::new(),
            port: 0,
            database: "main".into(),
            user: String::new(),
            ssh: None,
            file: Some(PathBuf::from("fixture.sqlite")),
            physical: Some("volume:old".into()),
        };
        let mut live = old.clone();
        live.physical = Some("volume:new".into());
        assert_eq!(compare_target(&old, &live), TrustState::Changed);
        live.physical = None;
        assert_eq!(compare_target(&old, &live), TrustState::Changed);
        assert_eq!(compare_target(&live, &old), TrustState::Limited);
        assert_eq!(compare_target(&old, &old), TrustState::Verified);
    }
}
