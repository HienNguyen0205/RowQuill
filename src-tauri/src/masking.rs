use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

pub(crate) const MASK_MARKER: &str = "••••";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaskPolicy {
    pub strict: bool,
    pub rules: Vec<MaskRule>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaskRule {
    pub schema: Option<String>,
    pub table: Option<String>,
    pub column: String,
    pub treatment: Treatment,
    #[serde(default)]
    pub token: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Treatment {
    Full,
    Suffix,
}

impl MaskPolicy {
    pub fn validate(&self) -> Result<(), AppError> {
        let valid_name =
            |name: &str| !name.trim().is_empty() && name.len() <= 512 && !name.contains('\0');
        if self.rules.len() > 200
            || self.rules.iter().any(|rule| {
                !valid_name(&rule.column)
                    || rule.schema.is_some() != rule.table.is_some()
                    || rule.schema.as_deref().is_some_and(|name| !valid_name(name))
                    || rule.table.as_deref().is_some_and(|name| !valid_name(name))
            })
        {
            return Err(AppError::new(
                "mask_rule",
                "Enter valid column names and both a schema and table for each table rule. A profile supports up to 200 rules.",
                false,
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct ColumnOrigin {
    source: Option<(String, String, String)>,
    label: String,
    alternate_label: Option<String>,
}

impl ColumnOrigin {
    pub fn table(schema: &str, table: &str, column: &str) -> Self {
        Self::unknown(column).from_table(schema, table, column)
    }

    pub fn unknown(label: &str) -> Self {
        Self {
            source: None,
            label: label.into(),
            alternate_label: None,
        }
    }

    pub(crate) fn with_label(mut self, label: String) -> Self {
        self.alternate_label = Some(label);
        self
    }

    pub fn from_table(mut self, schema: &str, table: &str, column: &str) -> Self {
        if !schema.is_empty() && !table.is_empty() && !column.is_empty() {
            self.source = Some((schema.into(), table.into(), column.into()));
        }
        self
    }

    pub(crate) fn object(object: &crate::catalog::ObjectRef, column: &str, known: bool) -> Self {
        if known {
            Self::table(
                object.schema.as_deref().unwrap_or(&object.database),
                &object.name,
                column,
            )
        } else {
            Self::unknown(column)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SafeCell {
    Value(Option<String>),
    Masked,
    Suffix(String),
}

impl SafeCell {
    pub fn into_parts(self) -> (Option<String>, bool) {
        match self {
            Self::Value(value) => (value, false),
            Self::Masked => (Some(MASK_MARKER.into()), true),
            Self::Suffix(suffix) => (Some(format!("{MASK_MARKER} {suffix}")), true),
        }
    }
}

fn token_name(name: &str) -> bool {
    let key = name.to_ascii_lowercase().replace(['_', '-', ' '], "");
    [
        "token",
        "password",
        "secret",
        "apikey",
        "credential",
        "bearer",
    ]
    .into_iter()
    .any(|word| key.contains(word))
}

fn treatment(policy: &MaskPolicy, origin: &ColumnOrigin) -> Option<Treatment> {
    // Native metadata is required for table rules. Missing lineage cannot prove that a projected
    // value falls outside the table rules, even when permissive mode can show other expressions.
    if origin.source.is_none()
        && (policy.strict || policy.rules.iter().any(|rule| rule.table.is_some()))
    {
        return Some(Treatment::Full);
    }
    let mut matched = None;
    for rule in &policy.rules {
        let matches = match (&rule.schema, &rule.table) {
            (Some(schema), Some(table)) => origin.source.as_ref().is_some_and(|(s, t, c)| {
                schema.eq_ignore_ascii_case(s)
                    && table.eq_ignore_ascii_case(t)
                    && rule.column.eq_ignore_ascii_case(c)
            }),
            _ => {
                rule.column.eq_ignore_ascii_case(&origin.label)
                    || origin
                        .alternate_label
                        .as_ref()
                        .is_some_and(|label| rule.column.eq_ignore_ascii_case(label))
            }
        };
        if matches {
            if rule.treatment == Treatment::Full
                || rule.token
                || token_name(&rule.column)
                || token_name(&origin.label)
                || origin
                    .source
                    .as_ref()
                    .is_some_and(|(_, _, c)| token_name(c))
            {
                return Some(Treatment::Full);
            }
            matched = Some(Treatment::Suffix);
        }
    }
    matched
}

pub fn project_cell(policy: &MaskPolicy, origin: &ColumnOrigin, raw: Option<&str>) -> SafeCell {
    match (treatment(policy, origin), raw) {
        (None, _) => SafeCell::Value(raw.map(str::to_owned)),
        (Some(Treatment::Suffix), Some(value)) => {
            let start = value.char_indices().rev().nth(3).map(|(index, _)| index);
            match start {
                Some(index) if index > 0 && !value[index..].chars().any(char::is_control) => {
                    SafeCell::Suffix(value[index..].into())
                }
                _ => SafeCell::Masked,
            }
        }
        _ => SafeCell::Masked,
    }
}

type MaskEpoch = Arc<Mutex<u64>>;

#[derive(Clone, Default)]
pub(crate) struct MaskRegistry(Arc<Mutex<HashMap<String, MaskEpoch>>>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl MaskRegistry {
    fn epoch(&self, profile_id: &str) -> MaskEpoch {
        lock(&self.0).entry(profile_id.into()).or_default().clone()
    }

    pub(crate) fn read(
        &self,
        profile_id: &str,
        load: impl FnOnce() -> Result<Option<MaskPolicy>, AppError>,
    ) -> Result<MaskLease, AppError> {
        let epoch = self.epoch(profile_id);
        let guard = lock(&epoch);
        let policy = load()?.map(Arc::new);
        let generation = *guard;
        drop(guard);
        Ok(MaskLease {
            profile_id: profile_id.into(),
            epoch,
            generation,
            policy,
        })
    }

    pub(crate) fn update<T>(
        &self,
        profile_id: &str,
        save: impl FnOnce() -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let global_epoch = self.epoch("");
        let mut global_generation = lock(&global_epoch);
        let epoch = self.epoch(profile_id);
        let mut generation = lock(&epoch);
        let result = save()?;
        *generation += 1;
        *global_generation += 1;
        Ok(result)
    }
}

#[derive(Clone)]
pub(crate) struct MaskLease {
    pub(crate) profile_id: String,
    epoch: MaskEpoch,
    generation: u64,
    policy: Option<Arc<MaskPolicy>>,
}

impl MaskLease {
    pub(crate) fn active(&self) -> bool {
        self.policy.is_some()
    }

    pub(crate) fn same_revision(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.epoch, &other.epoch) && self.generation == other.generation
    }

    pub(crate) fn guard(&self) -> Result<impl Drop + '_, AppError> {
        let guard = lock(&self.epoch);
        if *guard != self.generation {
            return Err(AppError::new(
                "mask_policy_changed",
                "Data masking changed. Run this operation again.",
                true,
            ));
        }
        Ok(guard)
    }

    pub(crate) fn check(&self) -> Result<(), AppError> {
        self.guard().map(drop)
    }

    pub(crate) fn project(&self, origin: &ColumnOrigin, raw: Option<&str>) -> SafeCell {
        self.policy.as_ref().map_or_else(
            || SafeCell::Value(raw.map(str::to_owned)),
            |policy| project_cell(policy, origin, raw),
        )
    }

    pub(crate) fn masks(&self, origin: &ColumnOrigin) -> bool {
        self.policy
            .as_ref()
            .is_some_and(|policy| treatment(policy, origin).is_some())
    }

    pub(crate) fn project_in_place(
        &self,
        origin: &ColumnOrigin,
        raw: &mut Option<String>,
        binary: bool,
    ) -> bool {
        if !self.masks(origin) {
            return false;
        }
        *raw = if binary {
            SafeCell::Masked
        } else {
            self.project(origin, raw.as_deref())
        }
        .into_parts()
        .0;
        true
    }

    pub(crate) fn ensure_unmasked(&self, message: &'static str) -> Result<(), AppError> {
        if self.active() {
            Err(AppError::new("mask_operation", message, false))
        } else {
            Ok(())
        }
    }

    pub(crate) fn sanitize_error(&self, mut error: AppError) -> AppError {
        if self.active() {
            error.message = "The database operation could not be completed. Database details are hidden by data masking.".into();
            error.details = None;
        }
        error
    }

    pub(crate) fn project_table(
        &self,
        page: &mut crate::postgres::table::TablePage,
        request: &crate::postgres::table::TableBrowseRequest,
    ) -> Result<(), AppError> {
        if !self.active() {
            return Ok(());
        }
        let object = &page.table.object;
        let origin = |name| ColumnOrigin::object(object, name, page.source_known);
        if request
            .filters
            .iter()
            .map(|filter| filter.column.as_str())
            .chain(
                request
                    .column_rules
                    .iter()
                    .map(|group| group.column.as_str()),
            )
            .chain(request.sort.iter().map(|sort| sort.column.as_str()))
            .any(|column| self.masks(&origin(column)))
        {
            return Err(AppError::new(
                "mask_operation",
                "Sorting, filtering, and opening referenced rows require an unmasked column.",
                false,
            ));
        }
        for (index, column) in page.table.columns.iter_mut().enumerate() {
            let origin = origin(&column.name);
            if self.masks(&origin) {
                column.input_type = None;
                page.masked_columns.push(index as u32);
                for row in &mut page.rows {
                    if let Some(cell) = row.cells.get_mut(index) {
                        let binary = row.binary.iter().position(|&id| id == index as u32);
                        self.project_in_place(&origin, cell, binary.is_some());
                        if let Some(binary) = binary {
                            row.binary.remove(binary);
                        }
                        row.masked.push(index as u32);
                    }
                }
            }
            column.editable = false;
        }
        for row in &mut page.rows {
            row.identity = None;
        }
        page.editable = false;
        page.can_insert = false;
        page.can_update = false;
        page.can_delete = false;
        page.foreign_keys.clear();
        page.read_only_reason =
            Some("Grid editing and referenced rows are unavailable while data masking is enabled.");
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct QueryProjection {
    columns: Vec<ColumnOrigin>,
}

impl QueryProjection {
    pub(crate) fn project(&mut self, event: &mut crate::query::QueryEvent, lease: &MaskLease) {
        use crate::query::QueryEvent;
        if !lease.active() {
            return;
        }
        match event {
            QueryEvent::ResultStarted { columns, .. } => {
                // The console accepts arbitrary statements, including set operations and views.
                // A result label or a protocol-level origin from the first set operand cannot
                // prove the lineage of every returned row. Table browsing provides known origin.
                self.columns = columns
                    .iter()
                    .map(|name| ColumnOrigin::unknown(name))
                    .collect();
                for (index, name) in columns.iter_mut().enumerate() {
                    if name
                        .chars()
                        .any(|character| matches!(character, '\'' | '"' | '\n' | '\r' | '\0'))
                    {
                        *name = format!("Column {}", index + 1);
                    }
                }
            }
            QueryEvent::Rows {
                rows,
                binary,
                masked,
                ..
            } => {
                let binary_cells = binary
                    .iter()
                    .copied()
                    .collect::<std::collections::HashSet<_>>();
                let unknown = ColumnOrigin::default();
                for (row, cells) in rows.iter_mut().enumerate() {
                    for (column, cell) in cells.iter_mut().enumerate() {
                        let coordinate = (row as u32, column as u32);
                        if lease.project_in_place(
                            self.columns.get(column).unwrap_or(&unknown),
                            cell,
                            binary_cells.contains(&coordinate),
                        ) {
                            masked.push(coordinate);
                        }
                    }
                }
                binary.retain(|&(row, column)| masked.binary_search(&(row, column)).is_err());
            }
            QueryEvent::Message { message, .. } => {
                *message = "Database message hidden by data masking.".into()
            }
            QueryEvent::Finished {
                error: Some(error), ..
            } => *error = lease.sanitize_error(error.clone()),
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s04_project_cell() {
        let strict = MaskPolicy {
            strict: true,
            rules: vec![MaskRule {
                schema: Some("main".into()),
                table: Some("people".into()),
                column: "email".into(),
                treatment: Treatment::Suffix,
                token: false,
            }],
        };
        let unknown = ColumnOrigin::unknown("alias");
        assert_eq!(
            project_cell(&strict, &unknown, Some("secret42")),
            SafeCell::Masked
        );
        let email = unknown.clone().from_table("main", "people", "email");
        assert_eq!(
            project_cell(&strict, &email, Some("secret42")),
            SafeCell::Suffix("et42".into())
        );
        assert_eq!(
            project_cell(&strict, &email, Some("1234")),
            SafeCell::Masked
        );
        assert_eq!(project_cell(&strict, &email, None), SafeCell::Masked);
        let id = unknown.from_table("main", "people", "id");
        assert_eq!(
            project_cell(&strict, &id, Some("public")),
            SafeCell::Value(Some("public".into()))
        );
        let token_policy = MaskPolicy {
            strict: false,
            rules: vec![MaskRule {
                schema: None,
                table: None,
                column: "access_token".into(),
                treatment: Treatment::Suffix,
                token: false,
            }],
        };
        assert_eq!(
            project_cell(
                &token_policy,
                &ColumnOrigin::unknown("access_token"),
                Some("private42")
            ),
            SafeCell::Masked
        );
    }

    #[test]
    fn s04_project_cell_policy_changes_revoke_unmasked_leases() {
        let registry = MaskRegistry::default();
        let old = registry.read("first", || Ok(None)).unwrap();
        let unrelated = registry.read("second", || Ok(None)).unwrap();
        registry.update("first", || Ok(())).unwrap();
        assert_eq!(old.check().unwrap_err().code, "mask_policy_changed");
        assert!(unrelated.check().is_ok());
    }

    #[test]
    fn s04_project_cell_before_ipc_and_export_cache() {
        use crate::{
            export::{ExportSpec, ResultCache, export_csv},
            query::{QueryEvent, RunStatus},
        };
        let registry = MaskRegistry::default();
        let policy = MaskPolicy {
            strict: true,
            rules: Vec::new(),
        };
        let lease = registry.read("profile", || Ok(Some(policy))).unwrap();
        let cache = ResultCache::default();
        let mut projection = QueryProjection::default();
        cache.begin_captured("owner", "tab", "run", Some(lease.clone()));
        let events = [
            QueryEvent::ResultStarted {
                run_id: "run".into(),
                result_index: 0,
                columns: vec!["same".into(), "same".into()],
            },
            QueryEvent::Rows {
                run_id: "run".into(),
                result_index: 0,
                batch_seq: 0,
                rows: vec![vec![Some("secret42".into()), None]],
                masked: Vec::new(),
                binary: vec![(0, 0)],
                emitted_at_ms: None,
            },
            QueryEvent::Finished {
                run_id: "run".into(),
                status: RunStatus::Succeeded,
                elapsed_ms: 1,
                truncated: false,
                displayed_rows: 1,
                affected_rows: None,
                error: None,
                session_closed: false,
                session_status: None,
            },
        ];
        for mut event in events {
            projection.project(&mut event, &lease);
            let serialized = serde_json::to_string(&event).unwrap();
            assert!(!serialized.contains("secret42"));
            if matches!(event, QueryEvent::Rows { .. }) {
                assert!(serialized.contains("\"masked\":[[0,0],[0,1]]"));
                assert!(!serialized.contains("\"binary\""));
            }
            cache.observe("owner", "tab", "run", &event);
        }
        let specification = ExportSpec {
            run_id: "run".into(),
            result_index: 0,
            row_ids: vec![0],
            column_ids: vec![0, 1],
            neutralize_formulas: true,
            utf8_bom: false,
            null_marker: "NULL".into(),
        };
        let data = cache.snapshot("owner", &specification).unwrap();
        let destination = tempfile::tempdir().unwrap();
        let path = destination.path().join("result.csv");
        export_csv(&data, &specification, Some(&path)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "same,same\r\n••••,••••\r\n"
        );
        registry.update("profile", || Ok(())).unwrap();
        assert_eq!(
            cache.snapshot("owner", &specification).err().unwrap().code,
            "mask_policy_changed"
        );
        let error =
            crate::export::export_csv_guarded(&data, &specification, Some(&path), Some(&lease))
                .unwrap_err();
        assert_eq!(error.code, "mask_policy_changed");
    }
}
