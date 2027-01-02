use crate::{
    column_filters::ColumnRule, error::AppError, storage::sqlite_error, workspace::Workspace,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewRuleScope {
    pub profile_id: String,
    source: String,
    columns: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewRules {
    version: u8,
    enabled: bool,
    rules: Vec<FormatRule>,
}

impl Default for ViewRules {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: true,
            rules: Vec::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Target {
    Background,
    Text,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Tone {
    Accent,
    Positive,
    Warning,
    Danger,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum FormatRule {
    Condition {
        id: Uuid,
        column: usize,
        target: Target,
        tone: Tone,
        condition: ColumnRule,
    },
    Gradient {
        id: Uuid,
        column: usize,
        target: Target,
    },
}

fn invalid() -> AppError {
    AppError::new(
        "view_rules",
        "Choose valid columns and up to 20 formatting rules.",
        false,
    )
}

pub(crate) fn access(
    workspace: &Workspace,
    scope: ViewRuleScope,
    change: Option<ViewRules>,
) -> Result<ViewRules, AppError> {
    if scope.source.is_empty()
        || scope.source.len() > 2048
        || scope.columns.is_empty()
        || scope.columns.len() > 1024
        || scope.columns.iter().map(String::len).sum::<usize>() > 64 * 1024
    {
        return Err(invalid());
    }
    let key = serde_json::to_string(&(&scope.source, &scope.columns)).map_err(|_| invalid())?;
    let masking = workspace.masking_lease(&scope.profile_id)?;
    let _guard = masking.guard()?;
    let db = workspace.db()?;
    let revision = db
        .query_row(
            "SELECT views_revision FROM safety_policies WHERE profile_id = ?1",
            [&scope.profile_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(sqlite_error)?
        .unwrap_or_default();

    if let Some(change) = change {
        let mut ids = HashSet::new();
        if change.version != 1
            || change.rules.len() > 20
            || change.rules.iter().any(|rule| {
                let (id, column, valid) = match rule {
                    FormatRule::Condition {
                        id,
                        column,
                        condition,
                        ..
                    } => (id, *column, condition.validate()),
                    FormatRule::Gradient { id, column, .. } => (id, *column, true),
                };
                !valid || column >= scope.columns.len() || !ids.insert(*id)
            })
        {
            return Err(invalid());
        }
        let json = serde_json::to_string(&change).map_err(|_| invalid())?;
        if json.len() > 128 * 1024 {
            return Err(invalid());
        }
        db.execute(
            "INSERT INTO view_rules(profile_id,source_key,revision,rules_json) VALUES (?1,?2,?3,?4)
                ON CONFLICT(profile_id,source_key,revision) DO UPDATE SET rules_json=excluded.rules_json",
            params![scope.profile_id, key, revision, json],
        ).map_err(sqlite_error)?;
        return Ok(change);
    }
    let json = db.query_row(
        "SELECT rules_json FROM view_rules WHERE profile_id = ?1 AND source_key = ?2 AND revision = ?3",
        params![scope.profile_id, key, revision], |row| row.get::<_, String>(0),
    ).optional().map_err(sqlite_error)?;
    json.map(|value| serde_json::from_str(&value).map_err(|_| invalid()))
        .transpose()
        .map(Option::unwrap_or_default)
}
