use crate::{
    audit::{AuditOperation, Operation, Outcome},
    error::AppError,
    profiles::{ConnectionProfile, Environment, Profiles},
    storage::sqlite_error,
    targets::{TargetIdentity, TrustState, compare_target},
    workspace::Workspace,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetySettings {
    pub affected_rows_limit: Option<u64>,
    pub idle_minutes: u8,
    pub audit_enabled: bool,
    pub allow_original_backup: Option<bool>,
    pub masking: Option<crate::masking::MaskPolicy>,
}

impl SafetySettings {
    fn defaults(profile: &ConnectionProfile) -> Self {
        Self {
            affected_rows_limit: (profile.environment == Environment::Production).then_some(100),
            idle_minutes: 5,
            audit_enabled: false,
            allow_original_backup: None,
            masking: None,
        }
    }
}

#[derive(Clone)]
pub struct Safety {
    pub(crate) workspace: Workspace,
    registry: Arc<Mutex<Registry>>,
}

struct Registry {
    revisions: HashMap<String, u64>,
    leases: HashMap<(String, String), Lease>,
    probes: HashMap<(String, String), Probe>,
    mismatches: HashMap<String, Vec<&'static str>>,
    last_sample: SystemTime,
}

struct Probe {
    id: Uuid,
    profile: ConnectionProfile,
    identity: TargetIdentity,
    expires: Instant,
}

#[derive(Clone, Debug)]
pub struct Lease {
    id: Uuid,
    revision: u64,
    expires: Instant,
}

pub struct WriteContext {
    production: bool,
    read_only: bool,
    trusted: bool,
    revision: u64,
}

pub fn authorize(ctx: &WriteContext, lease: Option<&Lease>, now: Instant) -> Result<(), AppError> {
    if ctx.read_only {
        return Err(crate::console_safety::read_only_error());
    }
    if ctx.production {
        if !ctx.trusted {
            return Err(target_unverified());
        }
        if !lease.is_some_and(|lease| lease.revision == ctx.revision && now < lease.expires) {
            return Err(locked());
        }
    }
    Ok(())
}

pub(crate) fn locked() -> AppError {
    AppError::new(
        "production_locked",
        "Production is locked. Verify the target and unlock it before writing.",
        false,
    )
}

pub(crate) fn target_changed() -> AppError {
    AppError::new(
        "target_changed",
        "The connection target changed. Test it and review the new fingerprint.",
        false,
    )
}

fn target_unverified() -> AppError {
    AppError::new(
        "target_unverified",
        "Test and confirm this production target before unlocking it.",
        false,
    )
}

pub(crate) fn confirmation_required() -> AppError {
    AppError::new(
        "production_confirmation_required",
        "Review and confirm this operation before writing on production.",
        false,
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetyStatus {
    pub trust: TrustState,
    pub changes: Vec<&'static str>,
    pub revision: u64,
    pub remaining_ms: u64,
    pub probe_id: Option<Uuid>,
    pub shared_profiles: Vec<String>,
    pub physical_identity: bool,
    pub review_required: bool,
}

#[derive(Clone)]
pub struct WritePermit {
    safety: Safety,
    profiles: Arc<Profiles>,
    profile: ConnectionProfile,
    owner: String,
    identity: Option<TargetIdentity>,
    revision: u64,
    lease: Option<Lease>,
    audit: Option<AuditOperation>,
    pub(crate) engine: crate::profiles::Engine,
}

impl WritePermit {
    pub fn deadline(&self) -> Option<Instant> {
        self.lease.as_ref().map(|lease| lease.expires)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn lease_id(&self) -> Option<Uuid> {
        self.lease.as_ref().map(|lease| lease.id)
    }

    pub fn check(&self) -> Result<(), AppError> {
        if self.profiles.get(&self.profile.id)? != self.profile {
            return Err(target_changed());
        }
        if self.profile.engine == crate::profiles::Engine::Sqlite
            && self.identity.as_ref() != Some(&crate::targets::sqlite(&self.profile))
        {
            self.safety.invalidate(&self.profile.id);
            return Err(target_changed());
        }
        let mut registry = self.safety.registry();
        registry.sample();
        if registry.revision(&self.profile.id) != self.revision {
            return Err(target_changed());
        }
        if let Some(lease) = &self.lease
            && !registry
                .leases
                .get(&(self.owner.clone(), self.profile.id.clone()))
                .is_some_and(|live| live.id == lease.id && Instant::now() < live.expires)
        {
            return Err(locked());
        }
        Ok(())
    }

    pub(crate) fn verify_target(&self, live: &TargetIdentity) -> Result<(), AppError> {
        self.safety.observe(&self.profile, live)?;
        self.check()
    }

    pub(crate) fn begin(mut self, operation: Operation) -> Result<Self, AppError> {
        self.check()?;
        self.audit = self.safety.begin_audit(&self.profile, operation)?;
        Ok(self)
    }

    pub(crate) fn record_review(&self) -> Result<(), AppError> {
        self.audit.as_ref().map_or(Ok(()), AuditOperation::reviewed)
    }

    pub(crate) fn finish(
        &self,
        outcome: Outcome,
        affected_rows: Option<u64>,
    ) -> Result<(), AppError> {
        if let Some(audit) = &self.audit {
            audit.finish(outcome, affected_rows)?;
        }
        Ok(())
    }
}

impl Registry {
    fn sample(&mut self) {
        let now = SystemTime::now();
        // A delayed watchdog tick covers suspend and long clock adjustments. No
        // stale production lease survives a gap in native monitoring.
        if !now
            .duration_since(self.last_sample)
            .is_ok_and(|elapsed| elapsed <= Duration::from_secs(10))
        {
            self.leases.clear();
            self.probes.clear();
        }
        self.last_sample = now;
    }

    fn revision(&self, profile: &str) -> u64 {
        self.revisions.get(profile).copied().unwrap_or_default()
    }

    fn invalidate(&mut self, profile: &str) {
        let generation = self.revisions.entry(profile.to_owned()).or_default();
        *generation = generation.saturating_add(1);
        self.leases.retain(|(_, id), _| id != profile);
        self.probes.retain(|(_, id), _| id != profile);
    }
}

impl Safety {
    pub(crate) fn new(workspace: Workspace) -> Self {
        Self {
            workspace,
            registry: Arc::new(Mutex::new(Registry {
                revisions: HashMap::new(),
                leases: HashMap::new(),
                probes: HashMap::new(),
                mismatches: HashMap::new(),
                last_sample: SystemTime::now(),
            })),
        }
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn tick(&self) {
        self.registry().sample();
    }

    pub(crate) fn invalidate(&self, profile: &str) {
        self.registry().invalidate(profile);
    }

    pub(crate) fn close_owner(&self, owner: &str) {
        let mut registry = self.registry();
        registry.leases.retain(|(window, _), _| window != owner);
        registry.probes.retain(|(window, _), _| window != owner);
    }

    pub(crate) fn revision(&self, profile: &str) -> u64 {
        self.registry().revision(profile)
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn verified_refresh_target(
        &self,
        profile: &ConnectionProfile,
    ) -> Result<TargetIdentity, AppError> {
        if self.registry().mismatches.contains_key(&profile.id) {
            return Err(target_changed());
        }
        self.baseline(&profile.id)?
            .filter(|target| target.has_physical_id() && target.describes(profile))
            .ok_or_else(|| {
                AppError::new(
                    "refresh_target_unverified",
                    "Verify the connection target in Connection safety before refreshing.",
                    false,
                )
            })
    }

    pub fn settings(&self, profile: &ConnectionProfile) -> Result<SafetySettings, AppError> {
        let db = self.workspace.db()?;
        db.query_row(
            "SELECT affected_rows_limit, idle_minutes, audit_enabled, masking_json, allow_original_backup
                         FROM safety_policies WHERE profile_id = ?1",
            [&profile.id],
            |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get::<_, String>(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()
        .map_err(sqlite_error)?
        .map(
            |(affected_rows_limit, idle_minutes, audit_enabled, masking, allow_original_backup)| {
                Ok(SafetySettings {
                    affected_rows_limit: affected_rows_limit
                        .and_then(|value| u64::try_from(value).ok()),
                    idle_minutes,
                    audit_enabled,
                    allow_original_backup,
                    masking: serde_json::from_str(&masking).map_err(|_| settings_error())?,
                })
            },
        )
        .unwrap_or_else(|| Ok(SafetySettings::defaults(profile)))
    }

    pub(crate) fn save_settings(
        &self,
        profile: &ConnectionProfile,
        settings: &SafetySettings,
    ) -> Result<bool, AppError> {
        let mask = serde_json::to_string(&settings.masking).map_err(|_| settings_error())?;
        if !(1..=60).contains(&settings.idle_minutes)
            || settings
                .affected_rows_limit
                .is_some_and(|limit| limit == 0 || limit > 9_007_199_254_740_991)
            || mask.len() > 128 * 1024
        {
            return Err(settings_error());
        }
        let current = self.settings(profile)?;
        let changed =
            serde_json::to_string(&current.masking).map_err(|_| settings_error())? != mask;
        let save = || {
            self.workspace.db()?.execute(
                "INSERT INTO safety_policies(profile_id, affected_rows_limit, idle_minutes, audit_enabled, masking_json, masking_review_required, views_revision, allow_original_backup)
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)
                   ON CONFLICT(profile_id) DO UPDATE SET affected_rows_limit=excluded.affected_rows_limit,
                   idle_minutes=excluded.idle_minutes, audit_enabled=excluded.audit_enabled, masking_json=excluded.masking_json,
                   masking_review_required=max(safety_policies.masking_review_required, excluded.masking_review_required),
                   allow_original_backup=excluded.allow_original_backup,
                   views_revision = safety_policies.views_revision + excluded.views_revision",
                params![profile.id, settings.affected_rows_limit.map(|limit| limit as i64), settings.idle_minutes,
                    settings.audit_enabled, mask, changed && settings.masking.is_some(), settings.allow_original_backup]
            ).map_err(sqlite_error)?;
            Ok(())
        };
        if changed {
            self.workspace.update_masking(&profile.id, save)?;
        } else {
            save()?;
        }
        if changed
            || current.affected_rows_limit != settings.affected_rows_limit
            || current.audit_enabled != settings.audit_enabled
            || current.allow_original_backup != settings.allow_original_backup
        {
            self.invalidate(&profile.id);
        }
        Ok(changed)
    }

    pub(crate) fn allow_original_backup(
        &self,
        profile: &ConnectionProfile,
    ) -> Result<bool, AppError> {
        let settings = self.settings(profile)?;
        Ok(settings.allow_original_backup.unwrap_or(
            profile.environment != Environment::Production && settings.masking.is_none(),
        ))
    }

    fn baseline(&self, profile: &str) -> Result<Option<TargetIdentity>, AppError> {
        let db = self.workspace.db()?;
        db.query_row(
            "SELECT identity_json FROM trusted_targets WHERE profile_id = ?1",
            [profile],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sqlite_error)?
        .map(|identity| serde_json::from_str(&identity).map_err(|_| settings_error()))
        .transpose()
    }

    pub(crate) fn observe(
        &self,
        profile: &ConnectionProfile,
        identity: &TargetIdentity,
    ) -> Result<TrustState, AppError> {
        let baseline = self.baseline(&profile.id)?;
        let trust = baseline
            .as_ref()
            .map_or(TrustState::Unverified, |old| compare_target(old, identity));
        if let Some(old) = baseline
            && trust == TrustState::Changed
        {
            let mut registry = self.registry();
            registry.invalidate(&profile.id);
            registry
                .mismatches
                .insert(profile.id.clone(), old.changes(identity));
            return Err(target_changed());
        }
        Ok(trust)
    }

    pub(crate) fn status(
        &self,
        owner: &str,
        profile: &ConnectionProfile,
    ) -> Result<SafetyStatus, AppError> {
        let baseline = self.baseline(&profile.id)?;
        let mut registry = self.registry();
        registry.sample();
        let key = (owner.to_owned(), profile.id.clone());
        let probe = registry
            .probes
            .get(&key)
            .filter(|probe| probe.profile == *profile && Instant::now() < probe.expires);
        let physical_identity = probe
            .map(|probe| probe.identity.has_physical_id())
            .unwrap_or_else(|| {
                baseline
                    .as_ref()
                    .is_some_and(TargetIdentity::has_physical_id)
            });
        let (trust, changes) = match (&baseline, probe, registry.mismatches.get(&profile.id)) {
            (_, _, Some(changes)) => (TrustState::Changed, changes.clone()),
            (Some(old), Some(probe), None) => (
                compare_target(old, &probe.identity),
                old.changes(&probe.identity),
            ),
            (None, _, None) => (TrustState::Unverified, Vec::new()),
            (Some(old), None, None) if old.has_physical_id() => (TrustState::Verified, Vec::new()),
            (Some(_), None, None) => (TrustState::Limited, Vec::new()),
        };
        let remaining_ms = registry.leases.get(&key).map_or(0, |lease| {
            lease
                .expires
                .saturating_duration_since(Instant::now())
                .as_millis() as u64
        });
        let revision = registry.revision(&profile.id);
        let probe_id = probe.map(|probe| probe.id);
        drop(registry);
        let shared_profiles = match &baseline {
            Some(target) => {
                let db = self.workspace.db()?;
                let mut stmt = db.prepare("SELECT t.profile_id, t.identity_json, p.profile_json
                    FROM trusted_targets t JOIN profiles p ON t.profile_id=p.id WHERE t.profile_id<>?1")
                    .map_err(sqlite_error)?;
                stmt.query_map([&profile.id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(sqlite_error)?
                .filter_map(|row| {
                    let (id, identity, saved) = row.ok()?;
                    let other: TargetIdentity = serde_json::from_str(&identity).ok()?;
                    let saved: ConnectionProfile = serde_json::from_str(&saved).ok()?;
                    (target.same_physical_target(&other)
                        && saved.environment != profile.environment)
                        .then_some(id)
                })
                .collect()
            }
            None => Vec::new(),
        };
        let review_required = self.workspace.review_required(&profile.id)?;
        Ok(SafetyStatus {
            review_required,
            trust,
            changes,
            revision,
            remaining_ms,
            probe_id,
            shared_profiles,
            physical_identity,
        })
    }

    pub(crate) fn remember_probe(
        &self,
        owner: &str,
        profile: ConnectionProfile,
        identity: TargetIdentity,
    ) {
        let mut registry = self.registry();
        registry.sample();
        registry.probes.insert(
            (owner.to_owned(), profile.id.clone()),
            Probe {
                id: Uuid::new_v4(),
                profile,
                identity,
                expires: Instant::now() + Duration::from_secs(60),
            },
        );
    }

    pub(crate) fn trust_probe(
        &self,
        owner: &str,
        profile: &ConnectionProfile,
        id: Uuid,
    ) -> Result<(), AppError> {
        let probe = self
            .registry()
            .probes
            .remove(&(owner.to_owned(), profile.id.clone()))
            .filter(|probe| {
                probe.id == id && probe.profile == *profile && Instant::now() < probe.expires
            })
            .ok_or_else(target_unverified)?;
        let identity = serde_json::to_string(&probe.identity).map_err(|_| settings_error())?;
        self.workspace
            .db()?
            .execute(
                "INSERT INTO trusted_targets(profile_id, identity_json) VALUES (?1, ?2)
                ON CONFLICT(profile_id) DO UPDATE SET identity_json=excluded.identity_json",
                params![profile.id, identity],
            )
            .map_err(sqlite_error)?;
        let mut registry = self.registry();
        registry.invalidate(&profile.id);
        registry.mismatches.remove(&profile.id);
        Ok(())
    }

    pub(crate) fn lock(&self, owner: &str, profile: &str) {
        self.registry()
            .leases
            .remove(&(owner.to_owned(), profile.to_owned()));
    }

    pub(crate) fn unlock(
        &self,
        owner: &str,
        profile: &ConnectionProfile,
        name: &str,
        minutes: u8,
        live: &TargetIdentity,
    ) -> Result<(), AppError> {
        if profile.environment != Environment::Production
            || name != profile.label
            || !matches!(minutes, 5 | 10 | 15)
        {
            return Err(confirmation_required());
        }
        if self.observe(profile, live)? == TrustState::Unverified {
            return Err(target_unverified());
        }
        let audit = self.begin_audit(profile, Operation::Unlock)?;
        if let Some(audit) = &audit {
            audit.finish(Outcome::Approved, None)?;
        }
        let mut registry = self.registry();
        registry.sample();
        let revision = registry.revision(&profile.id);
        registry.leases.insert(
            (owner.to_owned(), profile.id.clone()),
            Lease {
                id: Uuid::new_v4(),
                revision,
                expires: Instant::now() + Duration::from_secs(u64::from(minutes) * 60),
            },
        );
        Ok(())
    }

    pub(crate) fn write_permit(
        &self,
        profiles: Arc<Profiles>,
        owner: &str,
        profile: &ConnectionProfile,
        live: Option<&TargetIdentity>,
    ) -> Result<WritePermit, AppError> {
        let production = profile.environment == Environment::Production;
        let trusted = if let Some(live) = live {
            self.observe(profile, live)? != TrustState::Unverified
        } else {
            self.baseline(&profile.id)?.is_some()
        };
        let mut registry = self.registry();
        registry.sample();
        let revision = registry.revision(&profile.id);
        let lease = if production {
            registry
                .leases
                .get(&(owner.to_owned(), profile.id.clone()))
                .cloned()
        } else {
            None
        };
        authorize(
            &WriteContext {
                production,
                read_only: profile.sqlite_read_only,
                trusted,
                revision,
            },
            lease.as_ref(),
            Instant::now(),
        )?;
        Ok(WritePermit {
            profiles,
            profile: profile.clone(),
            safety: self.clone(),
            owner: owner.into(),
            revision,
            identity: live.cloned().or_else(|| {
                (profile.engine == crate::profiles::Engine::Sqlite)
                    .then(|| crate::targets::sqlite(profile))
            }),
            lease,
            audit: None,
            engine: profile.engine,
        })
    }

    pub(crate) fn begin_audit(
        &self,
        profile: &ConnectionProfile,
        kind: Operation,
    ) -> Result<Option<AuditOperation>, AppError> {
        if !self.settings(profile)?.audit_enabled {
            return Ok(None);
        }
        AuditOperation::begin(
            self.workspace.clone(),
            profile.id.clone(),
            profile.engine,
            kind,
        )
        .map(Some)
    }

    pub(crate) fn blocked(&self, profile: &ConnectionProfile, kind: Operation) {
        if self
            .settings(profile)
            .is_ok_and(|settings| settings.audit_enabled)
        {
            AuditOperation::blocked(
                self.workspace.clone(),
                profile.id.clone(),
                profile.engine,
                kind,
            );
        }
    }
}

fn settings_error() -> AppError {
    AppError::new(
        "safety_settings",
        "The safety settings are invalid or could not be read.",
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s03_authorize() {
        let start = Instant::now();
        let lease = Lease {
            id: Uuid::new_v4(),
            revision: 0,
            expires: start + Duration::from_secs(300),
        };
        let mut prod = WriteContext {
            production: true,
            trusted: true,
            read_only: false,
            revision: 0,
        };
        assert!(authorize(&prod, Some(&lease), start + Duration::from_secs(299)).is_ok());
        assert_eq!(
            authorize(&prod, Some(&lease), start + Duration::from_secs(300))
                .unwrap_err()
                .code,
            "production_locked"
        );
        assert!(authorize(&prod, None, start).is_err());
        prod.read_only = true;
        assert_eq!(
            authorize(&prod, Some(&lease), start).unwrap_err().code,
            "console_read_only"
        );
        prod.read_only = false;
        prod.revision += 1;
        assert!(authorize(&prod, Some(&lease), start).is_err());
    }
}
