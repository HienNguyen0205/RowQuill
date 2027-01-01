use crate::{
    error::AppError,
    profiles::{ConnectionProfile, Engine},
    run_history::{self, HistoryStatus, RunSummary, StatementSummary},
    sql_span::TextSelection,
    storage::{self, sqlite_error},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub active_id: String,
    pub tabs: Vec<Draft>,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub title: String,
    pub text: String,
    pub saved_text: String,
    pub connection_id: String,
    pub selection: TextSelection,
    pub eol: String,
    pub path: Option<String>,
    #[serde(default)]
    pub preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<crate::catalog::ObjectRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_filters: Option<Vec<crate::postgres::table::Filter>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub explorer_width: u32,
    pub results_height: u32,
    pub explorer_hidden: bool,
    pub theme: String,
    pub density: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub id: i64,
    pub connection_id: String,
    pub connection_label: String,
    pub sql: String,
    pub started_at: i64,
    pub status: Option<String>,
    pub duration_ms: Option<i64>,
    pub displayed_rows: Option<String>,
    pub affected_rows: Option<String>,
    pub truncated: Option<bool>,
    pub error_code: Option<String>,
    pub statements: Option<Vec<StatementSummary>>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryCursor {
    pub started_at: i64,
    pub id: i64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistoryFilter {
    pub connection_id: Option<String>,
    pub query: String,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub status: Option<HistoryStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub items: Vec<HistoryItem>,
    pub next_cursor: Option<HistoryCursor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPlan {
    pub connection_id: String,
    pub connection_label: String,
    pub engine: Engine,
    pub sql: String,
    pub plan: serde_json::Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub id: i64,
    pub connection_label: String,
    pub sql: String,
    pub created_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPlan {
    pub id: i64,
    pub connection_label: String,
    pub sql: String,
    pub created_at: i64,
    pub plan: serde_json::Value,
}

fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres",
        Engine::Mysql => "mysql",
        Engine::Sqlite => "sqlite",
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone)]
pub struct Workspace(Arc<Mutex<Connection>>);

const HISTORY_LIMIT: i64 = 5_000;
const HISTORY_MATCH: &str = "
    (?1 IS NULL OR h.connection_id = ?1)
    AND (?2 = '' OR instr(lower(h.sql), lower(?2)) > 0)
    AND (?3 IS NULL OR h.started_at >= ?3)
    AND (?4 IS NULL OR h.started_at < ?4)
    AND (?5 IS NULL OR r.status = ?5)";

pub(crate) fn mentions_password(sql: &str) -> bool {
    sql.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| {
            [
                "password",
                "identified",
                "source_password",
                "master_password",
            ]
            .iter()
            .any(|secret| word.eq_ignore_ascii_case(secret))
        })
        || sql.split("://").skip(1).any(|rest| {
            rest.split(|character: char| {
                character.is_whitespace() || matches!(character, '/' | '\'' | '"' | '?')
            })
            .next()
            .and_then(|authority| authority.rsplit_once('@'))
            .is_some_and(|(credentials, _)| credentials.contains(':'))
        })
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProductivitySettings {
    pub snippets: Vec<Snippet>,
    pub bookmarks: Vec<Bookmark>,
    pub keymap: BTreeMap<String, String>,
    pub locale: Option<String>,
    pub split_tab_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Snippet {
    pub id: String,
    pub title: String,
    pub sql: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub tab_id: String,
    pub label: String,
    pub selection: TextSelection,
}

fn invalid_workspace() -> AppError {
    AppError::new(
        "workspace",
        "The workspace could not be saved or restored.",
        true,
    )
}

impl Workspace {
    #[cfg(feature = "desktop")]
    pub(crate) fn parameter_presets(
        &self,
        profile: &str,
        engine: Engine,
        sql: &str,
        change: Option<crate::presets::PresetChange>,
    ) -> Result<Vec<crate::presets::ParameterPreset>, AppError> {
        crate::presets::access(&mut *self.db()?, profile, engine, sql, change)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn query_templates(
        &self,
        change: Option<crate::templates::TemplateChange>,
    ) -> Result<Vec<crate::templates::QueryTemplate>, AppError> {
        crate::templates::access(&mut *self.db()?, change)
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn grid_preferences(&self) -> Result<crate::favorites::GridPreferences, AppError> {
        crate::favorites::list(&*self.db()?)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn change_favorite(
        &self,
        engine: Engine,
        object: &crate::catalog::ObjectRef,
        action: crate::favorites::FavoriteAction,
    ) -> Result<crate::favorites::GridPreferences, AppError> {
        crate::favorites::change(&mut *self.db()?, engine, object, action)
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn save_grid_pins(
        &self,
        engine: Engine,
        pins: &crate::favorites::GridPins,
    ) -> Result<crate::favorites::GridPreferences, AppError> {
        crate::favorites::save_pins(&*self.db()?, engine, pins)
    }

    pub fn open(path: &Path) -> Result<Self, AppError> {
        Ok(Self(Arc::new(Mutex::new(storage::open(path)?))))
    }

    fn db(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.0.lock().map_err(|_| invalid_workspace())
    }

    pub fn productivity(&self) -> Result<ProductivitySettings, AppError> {
        let stored: Option<String> = self
            .db()?
            .query_row(
                "SELECT settings FROM productivity WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_error)?;
        stored.map_or_else(
            || Ok(ProductivitySettings::default()),
            |json| serde_json::from_str(&json).map_err(|_| invalid_workspace()),
        )
    }

    pub fn save_productivity(&self, settings: &ProductivitySettings) -> Result<(), AppError> {
        let json = serde_json::to_string(settings).map_err(|_| invalid_workspace())?;
        if settings.snippets.len() > 100
            || settings.bookmarks.len() > 200
            || settings.keymap.len() > 100
            || json.len() > 1024 * 1024
        {
            return Err(AppError::new(
                "settings_size",
                "The workspace productivity settings exceed their storage limit.",
                false,
            ));
        }
        self.db()?.execute("INSERT INTO productivity (singleton,settings) VALUES (1,?1) ON CONFLICT(singleton) DO UPDATE SET settings=excluded.settings", [json]).map_err(sqlite_error)?;
        Ok(())
    }

    pub fn save(&self, snapshot: &WorkspaceSnapshot) -> Result<(), AppError> {
        if snapshot.tabs.is_empty() || !snapshot.tabs.iter().any(|tab| tab.id == snapshot.active_id)
        {
            return Err(invalid_workspace());
        }
        let serialized = serde_json::to_string(snapshot).map_err(|_| invalid_workspace())?;
        self.db()?.execute("INSERT INTO workspace (singleton, snapshot) VALUES (1, ?1) ON CONFLICT(singleton) DO UPDATE SET snapshot = excluded.snapshot", [serialized]).map_err(sqlite_error)?;
        Ok(())
    }

    pub fn restore(&self) -> Result<Option<WorkspaceSnapshot>, AppError> {
        let text: Option<String> = self
            .db()?
            .query_row(
                "SELECT snapshot FROM workspace WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_error)?;
        text.map(|text| serde_json::from_str(&text).map_err(|_| invalid_workspace()))
            .transpose()
    }

    pub fn save_plan(&self, plan: &NewPlan) -> Result<i64, AppError> {
        let mut value = plan.plan.clone();
        if let Some(object) = value.as_object_mut() {
            object.remove("sessionStatus");
        }
        let json = serde_json::to_string(&value).map_err(|_| invalid_workspace())?;
        if json.len() + plan.sql.len() > 1024 * 1024 {
            return Err(AppError::new(
                "plan_size",
                "This plan is too large to save.",
                false,
            ));
        }
        // Filters may contain values substituted for parameters in the original statement.
        if mentions_password(&plan.sql) || mentions_password(&json) {
            return Err(AppError::new(
                "plan_password",
                "Statements that mention a password are not saved.",
                false,
            ));
        }
        let mut database = self.db()?;
        let transaction = database.transaction().map_err(sqlite_error)?;
        let count: i64 = transaction
            .query_row("SELECT count(*) FROM plans", [], |row| row.get(0))
            .map_err(sqlite_error)?;
        if count >= 100 {
            return Err(AppError::new(
                "plan_limit",
                "RowQuill keeps up to 100 saved plans. Delete one first.",
                false,
            ));
        }
        transaction
            .execute(
                "INSERT INTO plans (connection_id, connection_label, engine, sql, plan, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    plan.connection_id,
                    plan.connection_label,
                    engine_name(plan.engine),
                    plan.sql,
                    json,
                    now_millis()
                ],
            )
            .map_err(sqlite_error)?;
        let id = transaction.last_insert_rowid();
        transaction.commit().map_err(sqlite_error)?;
        Ok(id)
    }

    pub fn plans(&self, connection_id: &str, engine: Engine) -> Result<Vec<PlanSummary>, AppError> {
        let database = self.db()?;
        let mut statement = database
            .prepare(
                "SELECT id, connection_label, substr(sql, 1, 200), created_at FROM plans
                 WHERE connection_id = ?1 AND engine = ?2 ORDER BY id DESC",
            )
            .map_err(sqlite_error)?;
        statement
            .query_map([connection_id, engine_name(engine)], |row| {
                Ok(PlanSummary {
                    id: row.get(0)?,
                    connection_label: row.get(1)?,
                    sql: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })
            .map_err(sqlite_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite_error)
    }

    pub fn plan(&self, id: i64) -> Result<SavedPlan, AppError> {
        let (connection_label, sql, created_at, json): (String, String, i64, String) = self
            .db()?
            .query_row(
                "SELECT connection_label, sql, created_at, plan FROM plans WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(sqlite_error)?;
        Ok(SavedPlan {
            id,
            connection_label,
            sql,
            created_at,
            plan: serde_json::from_str(&json).map_err(|_| invalid_workspace())?,
        })
    }

    pub fn delete_plan(&self, id: i64) -> Result<(), AppError> {
        self.db()?
            .execute("DELETE FROM plans WHERE id = ?1", [id])
            .map_err(sqlite_error)?;
        Ok(())
    }

    pub fn record(&self, profile: &ConnectionProfile, sql: &str) -> Result<(), AppError> {
        if !profile.save_history || mentions_password(sql) {
            return Ok(());
        }
        self.append_history(&profile.id, &profile.label, sql, None)
    }

    pub(crate) fn begin_run(
        &self,
        start: &run_history::HistoryStart,
        run_id: &str,
    ) -> Result<(), AppError> {
        self.append_history(
            &start.connection_id,
            &start.connection_label,
            &start.sql,
            Some(run_id),
        )
    }

    pub(crate) fn finish_run(&self, run_id: &str, summary: &RunSummary) -> Result<bool, AppError> {
        run_history::finish_run(&*self.db()?, run_id, summary)
    }

    pub fn interrupt_pending_runs(&self) -> Result<(), AppError> {
        self.db()?
            .execute(
                "UPDATE query_runs SET status = 'interrupted' WHERE status = 'pending'",
                [],
            )
            .map_err(sqlite_error)?;
        Ok(())
    }

    fn append_history(
        &self,
        connection_id: &str,
        label: &str,
        sql: &str,
        run_id: Option<&str>,
    ) -> Result<(), AppError> {
        let mut database = self.db()?;
        let transaction = database.transaction().map_err(sqlite_error)?;
        transaction.execute(
            "INSERT INTO query_history (connection_id, connection_label, sql, started_at) VALUES (?1, ?2, ?3, ?4)",
            params![connection_id, label, sql, now_millis()],
        ).map_err(sqlite_error)?;
        if let Some(run_id) = run_id {
            transaction.execute(
                "INSERT INTO query_runs (run_id, history_id, status) VALUES (?1, ?2, 'pending')",
                params![run_id, transaction.last_insert_rowid()],
            ).map_err(sqlite_error)?;
        }
        if transaction.execute(
            "DELETE FROM query_history WHERE (started_at, id) <=
                (SELECT started_at, id FROM query_history ORDER BY started_at DESC, id DESC LIMIT 1 OFFSET ?1)",
            [HISTORY_LIMIT],
        ).map_err(sqlite_error)? > 0 {
            delete_unlinked_runs(&transaction)?;
        }
        transaction.commit().map_err(sqlite_error)?;
        Ok(())
    }

    pub fn history(
        &self,
        connection_id: Option<&str>,
        cursor: Option<HistoryCursor>,
        query: &str,
    ) -> Result<HistoryPage, AppError> {
        self.filtered_history(
            &HistoryFilter {
                connection_id: connection_id.map(str::to_owned),
                query: query.to_owned(),
                ..HistoryFilter::default()
            },
            cursor,
        )
    }

    pub fn filtered_history(
        &self,
        filter: &HistoryFilter,
        cursor: Option<HistoryCursor>,
    ) -> Result<HistoryPage, AppError> {
        let database = self.db()?;
        let mut statement = database
            .prepare(&format!(
                "SELECT h.id, h.connection_id, h.connection_label, h.sql, h.started_at, r.status,
                    r.duration_ms, r.displayed_rows, r.affected_rows, r.truncated, r.error_code, r.statements_json
                FROM query_history h LEFT JOIN query_runs r ON r.history_id = h.id
                WHERE {HISTORY_MATCH} AND (?6 IS NULL OR (h.started_at, h.id) < (?6, ?7))
                ORDER BY h.started_at DESC, h.id DESC LIMIT 51",
            ))
            .map_err(sqlite_error)?;
        let mut items = statement
            .query_map(
                params![
                    filter.connection_id,
                    filter.query.trim(),
                    filter.from,
                    filter.until,
                    filter.status.map(HistoryStatus::as_str),
                    cursor.map(|item| item.started_at),
                    cursor.map(|item| item.id),
                ],
                |row| {
                    let json: Option<String> = row.get(11)?;
                    let statements = json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                11,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })?;
                    Ok(HistoryItem {
                        id: row.get(0)?,
                        connection_id: row.get(1)?,
                        connection_label: row.get(2)?,
                        sql: row.get(3)?,
                        started_at: row.get(4)?,
                        status: row.get(5)?,
                        duration_ms: row.get(6)?,
                        displayed_rows: row.get(7)?,
                        affected_rows: row.get(8)?,
                        truncated: row.get(9)?,
                        error_code: row.get(10)?,
                        statements,
                    })
                },
            )
            .map_err(sqlite_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite_error)?;
        let next_cursor = (items.len() > 50).then(|| {
            items.truncate(50);
            HistoryCursor {
                started_at: items[49].started_at,
                id: items[49].id,
            }
        });
        Ok(HistoryPage { items, next_cursor })
    }

    pub fn clear_history(&self, connection_id: Option<&str>) -> Result<(), AppError> {
        self.clear_filtered_history(&HistoryFilter {
            connection_id: connection_id.map(str::to_owned),
            ..HistoryFilter::default()
        })
    }

    pub fn clear_filtered_history(&self, filter: &HistoryFilter) -> Result<(), AppError> {
        let mut database = self.db()?;
        let transaction = database.transaction().map_err(sqlite_error)?;
        let count = transaction.execute(&format!(
            "DELETE FROM query_history WHERE id IN
                (SELECT h.id FROM query_history h LEFT JOIN query_runs r ON r.history_id = h.id WHERE {HISTORY_MATCH})",
        ), params![filter.connection_id, filter.query.trim(), filter.from, filter.until, filter.status.map(HistoryStatus::as_str)])
            .map_err(sqlite_error)?;
        if count > 0 {
            delete_unlinked_runs(&transaction)?;
        }
        transaction.commit().map_err(sqlite_error)?;
        Ok(())
    }
}

fn delete_unlinked_runs(db: &Connection) -> Result<(), AppError> {
    db.execute("DELETE FROM query_runs WHERE NOT EXISTS (SELECT 1 FROM query_history h WHERE h.id = query_runs.history_id)", [])
        .map_err(sqlite_error)?;
    Ok(())
}
