use crate::{
    audit::{self, AuditFilter, AuditPage},
    catalog::Catalog,
    error::AppError,
    export::ResultCache,
    ipc::credentials,
    profiles::Profiles,
    write_policy::{Safety, SafetySettings, SafetyStatus},
};
use serde::Deserialize;
use std::sync::Arc;
use tauri::{Emitter, State, WebviewWindow};
use uuid::Uuid;

pub(crate) fn permit(
    safety: &Safety,
    profiles: Arc<Profiles>,
    owner: &str,
    profile: &crate::profiles::ConnectionProfile,
    live: Option<&crate::targets::TargetIdentity>,
    kind: audit::Operation,
) -> Result<crate::write_policy::WritePermit, AppError> {
    safety
        .write_permit(profiles, owner, profile, live)
        .and_then(|permit| {
            permit.check()?;
            Ok(permit)
        })
        .inspect_err(|_| safety.blocked(profile, kind))
}

pub(crate) fn finish(
    window: &WebviewWindow,
    permit: &crate::write_policy::WritePermit,
    outcome: audit::Outcome,
    rows: Option<u64>,
) {
    if let Err(error) = permit.finish(outcome, rows) {
        let _ = window.emit("safety-warning", error.message);
    }
}

#[tauri::command]
pub(crate) fn safety_settings(
    safety: State<'_, Safety>,
    profiles: State<'_, Arc<Profiles>>,
    connection_id: String,
) -> Result<SafetySettings, AppError> {
    safety.settings(&profiles.get(&connection_id)?)
}

#[tauri::command]
pub(crate) fn save_safety_settings(
    window: WebviewWindow,
    safety: State<'_, Safety>,
    profiles: State<'_, Arc<Profiles>>,
    results: State<'_, Arc<ResultCache>>,
    connection_id: String,
    settings: SafetySettings,
) -> Result<(), AppError> {
    let profile = profiles.get(&connection_id)?;
    let changed =
        profiles.with_current_profile(&profile, &connection_id, &profile.database, |_| {
            safety.save_settings(&profile, &settings)
        })?;
    if changed {
        results.invalidate_masking(&connection_id);
        let _ = window.emit("safety-masking-changed", &connection_id);
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn release_hidden_data(
    safety: State<'_, Safety>,
    connection_id: String,
    keep: bool,
) -> Result<crate::workspace::ReleasedData, AppError> {
    safety.workspace.release_hidden(&connection_id, keep)
}

#[tauri::command]
pub(crate) fn safety_status(
    window: WebviewWindow,
    safety: State<'_, Safety>,
    profiles: State<'_, Arc<Profiles>>,
    connection_id: String,
) -> Result<SafetyStatus, AppError> {
    safety.status(window.label(), &profiles.get(&connection_id)?)
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum TargetAction {
    Test,
    Trust { probe_id: Uuid },
    Unlock { target_name: String, minutes: u8 },
    Lock,
}

#[tauri::command]
pub(crate) async fn safety_target(
    window: WebviewWindow,
    safety: State<'_, Safety>,
    profiles: State<'_, Arc<Profiles>>,
    results: State<'_, Arc<ResultCache>>,
    catalog: State<'_, Catalog>,
    connection_id: String,
    action: TargetAction,
) -> Result<SafetyStatus, AppError> {
    let owner = window.label();
    let profile = profiles.get(&connection_id)?;
    let invalidate = || {
        catalog.clear(&connection_id);
        results.invalidate_masking(&connection_id);
        let _ = window.emit("safety-data-invalidated", &connection_id);
    };
    match action {
        TargetAction::Test | TargetAction::Unlock { .. } => {
            let secret = profiles.database_secret_for(&profile).await?;
            let ssh = profiles.ssh_password_for(&profile)?;
            let live = crate::driver::identify(&profile, credentials(&secret, &ssh, false)).await?;
            let changed = safety
                .observe(&profile, &live)
                .is_err_and(|error| error.code == "target_changed");
            if changed {
                invalidate();
            }
            profiles.with_current_profile(&profile, &connection_id, &profile.database, |_| {
                match action {
                    TargetAction::Test => {
                        safety.remember_probe(owner, profile.clone(), live);
                        Ok(())
                    }
                    TargetAction::Unlock {
                        target_name,
                        minutes,
                    } => safety.unlock(owner, &profile, &target_name, minutes, &live),
                    _ => unreachable!(),
                }
            })?;
        }
        TargetAction::Trust { probe_id } => {
            // A first confirmation describes the target already in use, so its results and staged edits stay.
            let replaced =
                safety.status(owner, &profile)?.trust == crate::targets::TrustState::Changed;
            profiles.with_current_profile(&profile, &connection_id, &profile.database, |_| {
                safety.trust_probe(owner, &profile, probe_id)
            })?;
            if replaced {
                invalidate();
            }
        }
        TargetAction::Lock => safety.lock(owner, &connection_id),
    }
    safety.status(owner, &profile)
}

#[tauri::command]
pub(crate) fn list_audit(
    safety: State<'_, Safety>,
    filter: AuditFilter,
) -> Result<AuditPage, AppError> {
    audit::list(&*safety.workspace.db()?, &filter)
}

#[tauri::command]
pub(crate) fn clear_audit(
    safety: State<'_, Safety>,
    connection_id: Option<String>,
) -> Result<(), AppError> {
    audit::clear(&*safety.workspace.db()?, connection_id.as_deref())
}

#[tauri::command]
pub(crate) async fn export_audit(
    app: tauri::AppHandle,
    safety: State<'_, Safety>,
    mut filter: AuditFilter,
) -> Result<bool, AppError> {
    let text = {
        let db = safety.workspace.db()?;
        let mut events = Vec::new();
        filter.before = None;
        loop {
            let page = audit::list(&db, &filter)?;
            events.extend(page.items);
            filter.before = page.next_before;
            if filter.before.is_none() {
                break;
            }
        }
        serde_json::to_string_pretty(&events).map_err(|_| {
            AppError::new(
                "audit_unavailable",
                "Could not export the local audit log.",
                true,
            )
        })?
    };
    crate::ipc::save_text_file(
        app,
        "Export audit log",
        "rowquill-audit.json",
        "JSON files",
        "json",
        text,
        None,
    )
    .await
    .map(|file| file.is_some())
}
