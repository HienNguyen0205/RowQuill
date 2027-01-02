use crate::{
    audit::{Operation, Outcome},
    catalog::{ObjectKind, ObjectRef},
    data_tools::{
        self, ImportReport,
        generate::{self, GeneratedTable, GeneratorPlan, TableRequest},
        transfer::{self, ColumnMap, Endpoint, TransferControl, TransferReport},
    },
    driver,
    error::AppError,
    ipc::{credentials, save_text_file},
    masking::{ColumnOrigin, MaskLease},
    postgres::connection::ConnectCredentials,
    profiles::{ConnectionProfile, Engine, Environment, Profiles},
    schema_tools::{self, RelationShape},
    targets::TargetIdentity,
    workspace::Workspace,
    write_policy::Safety,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tauri::{AppHandle, State, WebviewWindow};
use uuid::Uuid;
use zeroize::Zeroizing;

const REVIEW_LIFETIME: Duration = Duration::from_secs(900);

#[derive(Default)]
pub(crate) struct DataManagementJobs(Mutex<Jobs>);

#[derive(Default)]
struct Jobs {
    generators: HashMap<String, GeneratorDraft>,
    transfers: HashMap<String, TransferDraft>,
    running: HashMap<String, TransferControl>,
}

impl DataManagementJobs {
    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn close_owner(&self, owner: &str) {
        let mut jobs = self.jobs();
        jobs.generators.remove(owner);
        jobs.transfers.remove(owner);
        if let Some(control) = jobs.running.get(owner) {
            control.cancel.cancel();
        }
    }
}

struct Job<'a>(&'a DataManagementJobs, &'a str);

impl Drop for Job<'_> {
    fn drop(&mut self) {
        self.0.jobs().running.remove(self.1);
    }
}

fn failure(code: &'static str, message: &str) -> AppError {
    AppError::new(code, message, false)
}

fn expired() -> AppError {
    failure(
        "data_review_expired",
        "The review expired or its connection changed. Preview the operation again.",
    )
}

struct Secrets(Option<Zeroizing<String>>, Option<Zeroizing<String>>);

impl Secrets {
    async fn for_profile(
        profiles: &Profiles,
        profile: &ConnectionProfile,
    ) -> Result<Self, AppError> {
        Ok(Self(
            profiles.database_secret_for(profile).await?,
            profiles.ssh_password_for(profile)?,
        ))
    }

    fn connection(&self) -> ConnectCredentials<'_> {
        credentials(&self.0, &self.1, false)
    }
}

fn schema_object(object: &ObjectRef) -> Result<ObjectRef, AppError> {
    let schema = object
        .schema
        .clone()
        .filter(|schema| !schema.is_empty())
        .ok_or_else(expired)?;
    if object.kind != ObjectKind::Table {
        return Err(expired());
    }
    Ok(ObjectRef {
        name: schema,
        kind: ObjectKind::Schema,
        relation: None,
        data_type: None,
        ..object.clone()
    })
}

async fn full_relation(
    profile: &ConnectionProfile,
    secrets: &Secrets,
    object: &ObjectRef,
) -> Result<RelationShape, AppError> {
    let scope = schema_object(object)?;
    schema_tools::load(profile, secrets.connection(), &scope)
        .await?
        .relations
        .into_iter()
        .find(|relation| {
            relation.object.kind == ObjectKind::Table && relation.object.name == object.name
        })
        .ok_or_else(expired)
}

fn revision(relation: &RelationShape) -> Result<Vec<u8>, AppError> {
    serde_json::to_vec(relation).map_err(|_| expired())
}

#[tauri::command]
pub(crate) async fn data_management_table(
    profiles: State<'_, Arc<Profiles>>,
    object: ObjectRef,
    full: Option<bool>,
) -> Result<RelationShape, AppError> {
    let profile = profiles.get(&object.connection_id)?;
    let secrets = Secrets::for_profile(&profiles, &profile).await?;
    if full.unwrap_or(false) {
        full_relation(&profile, &secrets, &object).await
    } else {
        data_tools::table(&profile, secrets.connection(), &object).await
    }
}

fn check_columns<'a>(
    lease: &MaskLease,
    object: &ObjectRef,
    columns: impl IntoIterator<Item = &'a str>,
) -> Result<(), AppError> {
    lease.check()?;
    if columns
        .into_iter()
        .any(|column| lease.masks(&ColumnOrigin::object(object, column, true)))
    {
        return Err(failure(
            "data_masking",
            "Remove masked columns from the operation before reviewing it.",
        ));
    }
    Ok(())
}

fn test_database(profile: &ConnectionProfile) -> Result<(), AppError> {
    if profile.environment == Environment::Production {
        return Err(failure(
            "generator_production",
            "Generated rows can only be imported into a test database.",
        ));
    }
    if profile.grid_read_only || profile.sqlite_read_only {
        return Err(failure(
            "generator_read_only",
            "This connection is configured as read-only for data tools.",
        ));
    }
    Ok(())
}

fn production_alias(
    safety: &Safety,
    profiles: &Profiles,
    profile: &ConnectionProfile,
    identity: &TargetIdentity,
) -> Result<bool, AppError> {
    Ok(profiles
        .list()?
        .iter()
        .filter(|other| {
            other.environment == Environment::Production && other.engine == profile.engine
        })
        .any(|other| {
            if safety
                .verified_refresh_target(other)
                .is_ok_and(|known| identity.same_physical_target(&known))
            {
                return true;
            }
            if other.engine == Engine::Sqlite {
                identity.same_physical_target(&crate::targets::sqlite(other))
                    || other.sqlite_path == profile.sqlite_path
            } else {
                other.host.eq_ignore_ascii_case(&profile.host)
                    && other.port == profile.port
                    && other.database == profile.database
                    && other.ssh == profile.ssh
            }
        }))
}

struct GeneratorDraft {
    token: Uuid,
    created: Instant,
    profile: ConnectionProfile,
    identity: TargetIdentity,
    seed: u64,
    tables: Vec<Option<GeneratedTable>>,
    revisions: Vec<Vec<u8>>,
    next: usize,
    script: String,
    mask: MaskLease,
}

#[derive(Serialize)]
pub(crate) struct GeneratorPreview {
    token: Uuid,
    seed: String,
    version: u8,
    tables: serde_json::Value,
    #[serde(rename = "warningThreshold")]
    warning_threshold: Option<u64>,
}

#[tauri::command]
pub(crate) async fn preview_data_generator(
    window: WebviewWindow,
    jobs: State<'_, DataManagementJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    seed: String,
    tables: Vec<TableRequest>,
) -> Result<GeneratorPreview, AppError> {
    let seed = seed.parse::<u64>().map_err(|_| {
        failure(
            "generator_seed",
            "Use a whole-number seed between 0 and 18446744073709551615.",
        )
    })?;
    let first = tables
        .first()
        .filter(|_| tables.len() <= generate::MAX_TABLES)
        .ok_or_else(expired)?;
    let profile = profiles.get(&first.object.connection_id)?;
    let secrets = Secrets::for_profile(&profiles, &profile).await?;
    let mask = workspace.masking_lease(&profile.id)?;
    let identity = driver::identify(&profile, secrets.connection()).await?;
    safety.observe(&profile, &identity)?;
    let mut plan = GeneratorPlan {
        engine: profile.engine,
        tables: Vec::new(),
    };
    let mut catalogs = HashMap::new();
    for request in tables {
        let scope = schema_object(&request.object)?;
        if scope.connection_id != profile.id || scope.database != profile.database {
            return Err(expired());
        }
        if !catalogs.contains_key(&scope.name) {
            catalogs.insert(
                scope.name.clone(),
                schema_tools::load(&profile, secrets.connection(), &scope)
                    .await?
                    .relations,
            );
        }
        let relation = catalogs[&scope.name]
            .iter()
            .find(|relation| {
                relation.object.kind == ObjectKind::Table
                    && relation.object.name == request.object.name
            })
            .ok_or_else(expired)?
            .clone();
        check_columns(
            &mask,
            &relation.object,
            request.columns.iter().map(|column| column.column.as_str()),
        )?;
        if relation
            .definitions
            .keys()
            .any(|name| name.starts_with("Trigger · "))
        {
            return Err(failure(
                "generator_trigger",
                "The table has triggers that can affect generated inserts.",
            ));
        }
        plan.tables.push((relation, request));
    }
    if profiles.get(&profile.id)? != profile {
        return Err(expired());
    }
    let expected = plan
        .tables
        .iter()
        .map(|(relation, _)| Ok((relation.object.clone(), revision(relation)?)))
        .collect::<Result<HashMap<_, _>, AppError>>()?;
    let (tables, script) = tokio::task::spawn_blocking(move || {
        let tables = generate::generate_rows(&plan, seed)?;
        let script = generate::script(plan.engine, seed, &tables);
        Ok::<_, AppError>((tables, script))
    })
    .await
    .map_err(|_| expired())??;
    let revisions = tables
        .iter()
        .map(|table| expected.get(&table.object).cloned().ok_or_else(expired))
        .collect::<Result<Vec<_>, _>>()?;
    mask.check()?;
    let token = Uuid::new_v4();
    let preview = GeneratorPreview {
        token,
        seed: seed.to_string(),
        version: generate::VERSION,
        warning_threshold: safety.settings(&profile)?.affected_rows_limit,
        tables: serde_json::to_value(
            tables
                .iter()
                .map(GeneratedTable::preview)
                .collect::<Vec<_>>(),
        )
        .map_err(|_| expired())?,
    };
    jobs.jobs().generators.insert(
        window.label().into(),
        GeneratorDraft {
            token,
            created: Instant::now(),
            profile,
            identity,
            seed,
            tables: tables.into_iter().map(Some).collect(),
            revisions,
            next: 0,
            script,
            mask,
        },
    );
    Ok(preview)
}

#[tauri::command]
pub(crate) async fn save_data_generator_script(
    app: AppHandle,
    window: WebviewWindow,
    jobs: State<'_, DataManagementJobs>,
    token: Uuid,
) -> Result<bool, AppError> {
    let (name, text, mask) = {
        let state = jobs.jobs();
        let draft = state
            .generators
            .get(window.label())
            .filter(|draft| draft.token == token && draft.created.elapsed() <= REVIEW_LIFETIME)
            .ok_or_else(expired)?;
        (
            format!("generated-{}.sql", draft.seed),
            draft.script.clone(),
            draft.mask.clone(),
        )
    };
    mask.check()?;
    Ok(save_text_file(
        app,
        "Save generated data script",
        &name,
        "SQL files",
        "sql",
        text,
        Some(mask),
    )
    .await?
    .is_some())
}

#[tauri::command]
pub(crate) async fn apply_data_generator(
    window: WebviewWindow,
    jobs: State<'_, DataManagementJobs>,
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, Safety>,
    token: Uuid,
    table: ObjectRef,
) -> Result<ImportReport, AppError> {
    let (profile, identity, expected, mask) = {
        let state = jobs.jobs();
        let draft = state
            .generators
            .get(window.label())
            .filter(|draft| draft.token == token && draft.created.elapsed() <= REVIEW_LIFETIME)
            .ok_or_else(expired)?;
        if !draft
            .tables
            .get(draft.next)
            .and_then(Option::as_ref)
            .is_some_and(|generated| generated.object == table)
        {
            return Err(expired());
        }
        (
            draft.profile.clone(),
            draft.identity.clone(),
            draft.revisions[draft.next].clone(),
            draft.mask.clone(),
        )
    };
    if profiles.get(&profile.id)? != profile {
        return Err(expired());
    }
    test_database(&profile)?;
    if production_alias(&safety, &profiles, &profile, &identity)? {
        return Err(failure(
            "generator_production",
            "The destination is also configured as a Production connection.",
        ));
    }
    let secrets = Secrets::for_profile(&profiles, &profile).await?;
    mask.check()?;
    if revision(&full_relation(&profile, &secrets, &table).await?)? != expected {
        return Err(expired());
    }
    let permit = crate::ipc_safety::permit(
        &safety,
        profiles.inner().clone(),
        window.label(),
        &profile,
        Some(&identity),
        Operation::Generate,
    )?;
    let generated = {
        let mut state = jobs.jobs();
        let draft = state
            .generators
            .get_mut(window.label())
            .filter(|draft| draft.token == token && draft.created.elapsed() <= REVIEW_LIFETIME)
            .ok_or_else(expired)?;
        draft
            .tables
            .get_mut(draft.next)
            .filter(|slot| {
                slot.as_ref()
                    .is_some_and(|generated| generated.object == table)
            })
            .and_then(Option::take)
            .ok_or_else(expired)?
    };
    let permit = permit.begin(Operation::Generate)?;
    permit.record_review()?;
    let result = data_tools::apply_generated_import(
        &profile,
        secrets.connection(),
        generated,
        &permit,
        &identity,
        &mask,
    )
    .await;
    let (outcome, count) = match &result {
        Ok(report) => (Outcome::Succeeded, Some(report.inserted as u64)),
        Err(error) if error.code == "import_uncertain" => (Outcome::Unknown, None),
        Err(_) => (Outcome::Failed, None),
    };
    crate::ipc_safety::finish(&window, &permit, outcome, count);
    let mut state = jobs.jobs();
    let current = state
        .generators
        .get_mut(window.label())
        .filter(|draft| draft.token == token);
    if let Some(draft) = current {
        if result.is_ok() {
            draft.next += 1;
        } else {
            state.generators.remove(window.label());
        }
    }
    result.map_err(|error| mask.sanitize_error(error))
}

#[derive(Deserialize)]
pub(crate) struct TransferRequest {
    source: ObjectRef,
    target: ObjectRef,
    mapping: Vec<ColumnMap>,
}

struct ReviewedEndpoint {
    profile: ConnectionProfile,
    relation: RelationShape,
    identity: TargetIdentity,
}

impl ReviewedEndpoint {
    fn endpoint<'a>(&'a self, secrets: &'a Secrets) -> Endpoint<'a> {
        Endpoint {
            profile: &self.profile,
            credentials: secrets.connection(),
            relation: &self.relation,
            identity: &self.identity,
        }
    }

    async fn load(
        profile: ConnectionProfile,
        secrets: &Secrets,
        object: &ObjectRef,
    ) -> Result<Self, AppError> {
        let identity = driver::identify(&profile, secrets.connection()).await?;
        let relation = data_tools::table(&profile, secrets.connection(), object).await?;
        Ok(Self {
            profile,
            relation,
            identity,
        })
    }
}

struct TransferDraft {
    token: Uuid,
    created: Instant,
    source: ReviewedEndpoint,
    target: ReviewedEndpoint,
    plan: transfer::TransferPlan,
    mask: Vec<MaskLease>,
    policy_revision: u64,
}

#[derive(Serialize)]
pub(crate) struct ReviewedTransfer {
    token: Uuid,
    #[serde(flatten)]
    preview: transfer::TransferPreview,
    #[serde(rename = "warningThreshold")]
    warning_threshold: Option<u64>,
}

#[tauri::command]
pub(crate) async fn preview_data_transfer(
    window: WebviewWindow,
    jobs: State<'_, DataManagementJobs>,
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    request: TransferRequest,
) -> Result<ReviewedTransfer, AppError> {
    let source = profiles.get(&request.source.connection_id)?;
    let target = profiles.get(&request.target.connection_id)?;
    let (source_secrets, target_secrets) = tokio::try_join!(
        Secrets::for_profile(&profiles, &source),
        Secrets::for_profile(&profiles, &target)
    )?;
    let (source, target) = tokio::try_join!(
        ReviewedEndpoint::load(source, &source_secrets, &request.source),
        ReviewedEndpoint::load(target, &target_secrets, &request.target)
    )?;
    safety.observe(&source.profile, &source.identity)?;
    safety.observe(&target.profile, &target.identity)?;
    let policy_revision = safety.revision(&target.profile.id);
    let warning_threshold = safety.settings(&target.profile)?.affected_rows_limit;
    transfer::validate_endpoints(
        source.endpoint(&source_secrets),
        target.endpoint(&target_secrets),
    )?;
    let plan = transfer::validate_mapping(
        (source.profile.engine, &source.relation),
        (target.profile.engine, &target.relation),
        &request.mapping,
    )?;
    let left = workspace.masking_lease(&source.profile.id)?;
    let right = workspace.masking_lease(&target.profile.id)?;
    check_columns(
        &left,
        &source.relation.object,
        plan.mapping().map(|(source, _)| source),
    )?;
    check_columns(
        &right,
        &target.relation.object,
        plan.mapping().map(|(_, target)| target),
    )?;
    let mask = vec![left, right];
    let preview = transfer::preview(
        source.endpoint(&source_secrets),
        &plan,
        TransferControl {
            masks: mask.clone(),
            ..Default::default()
        },
    )
    .await
    .map_err(|error| mask[0].sanitize_error(error))?;
    if profiles.get(&source.profile.id)? != source.profile
        || profiles.get(&target.profile.id)? != target.profile
    {
        return Err(expired());
    }
    for lease in &mask {
        lease.check()?;
    }
    let token = Uuid::new_v4();
    jobs.jobs().transfers.insert(
        window.label().into(),
        TransferDraft {
            token,
            created: Instant::now(),
            source,
            target,
            plan,
            mask,
            policy_revision,
        },
    );
    Ok(ReviewedTransfer {
        token,
        preview,
        warning_threshold,
    })
}

#[tauri::command]
pub(crate) async fn apply_data_transfer(
    window: WebviewWindow,
    jobs: State<'_, DataManagementJobs>,
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, Safety>,
    token: Uuid,
    approve_full_transfer: bool,
) -> Result<TransferReport, AppError> {
    if !approve_full_transfer {
        return Err(failure(
            "transfer_confirmation",
            "Approve the full source table transfer after reviewing its sample and scope.",
        ));
    }
    let owner = window.label();
    let (draft, control) =
        {
            let mut state = jobs.jobs();
            if state.running.contains_key(owner) {
                return Err(failure(
                    "transfer_busy",
                    "A transfer is already running in this window.",
                ));
            }
            if !state.transfers.get(owner).is_some_and(|draft| {
                draft.token == token && draft.created.elapsed() <= REVIEW_LIFETIME
            }) {
                return Err(expired());
            }
            let draft = state.transfers.remove(owner).ok_or_else(expired)?;
            let control = TransferControl {
                masks: draft.mask.clone(),
                ..Default::default()
            };
            state.running.insert(owner.into(), control.clone());
            (draft, control)
        };
    let _job = Job(&jobs, owner);
    let TransferDraft {
        source,
        target,
        plan,
        policy_revision,
        ..
    } = draft;
    if profiles.get(&source.profile.id)? != source.profile
        || profiles.get(&target.profile.id)? != target.profile
    {
        return Err(expired());
    }
    for lease in &control.masks {
        lease.check()?;
    }
    let (source_secrets, target_secrets) = tokio::try_join!(
        Secrets::for_profile(&profiles, &source.profile),
        Secrets::for_profile(&profiles, &target.profile)
    )?;
    let left = source.endpoint(&source_secrets);
    let right = target.endpoint(&target_secrets);
    transfer::validate_endpoints(left, right)?;
    if target.profile.environment != Environment::Production
        && production_alias(&safety, &profiles, &target.profile, &target.identity)?
    {
        return Err(failure(
            "transfer_production_alias",
            "Use the verified Production connection to review and approve this destination.",
        ));
    }
    let permit = crate::ipc_safety::permit(
        &safety,
        profiles.inner().clone(),
        owner,
        &target.profile,
        Some(&target.identity),
        Operation::Transfer,
    )?;
    if permit.revision() != policy_revision {
        return Err(expired());
    }
    let permit = permit.begin(Operation::Transfer)?;
    permit.record_review()?;
    let report = transfer::run(left, right, &plan, control, Some(&permit)).await;
    let (outcome, rows) = match report.status {
        "committed" => (Outcome::Succeeded, Some(report.written as u64)),
        "unknown" => (Outcome::Unknown, None),
        "cancelled" => (Outcome::Cancelled, None),
        _ => (Outcome::Failed, None),
    };
    crate::ipc_safety::finish(&window, &permit, outcome, rows);
    Ok(report)
}

#[tauri::command]
pub(crate) fn cancel_data_transfer(window: WebviewWindow, jobs: State<'_, DataManagementJobs>) {
    if let Some(control) = jobs.jobs().running.get(window.label()) {
        control.cancel.cancel();
    }
}

#[tauri::command]
pub(crate) fn data_transfer_progress(
    window: WebviewWindow,
    jobs: State<'_, DataManagementJobs>,
) -> Option<TransferReport> {
    jobs.jobs()
        .running
        .get(window.label())
        .map(|control| control.progress.snapshot())
}
