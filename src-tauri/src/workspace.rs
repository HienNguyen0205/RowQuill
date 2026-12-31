use crate::{
    error::AppError,
    profiles::ConnectionProfile,
    sql_span::TextSelection,
    storage::{self, sqlite_error},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, MutexGuard},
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
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub items: Vec<HistoryItem>,
    pub next_cursor: Option<i64>,
}

pub struct Workspace(Mutex<Connection>);

const HISTORY_LIMIT: i64 = 5_000;

// shortcut: whole words only, so a password inside a URL is not seen; parse URLs if that matters.
fn mentions_password(sql: &str) -> bool {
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
    pub fn open(path: &Path) -> Result<Self, AppError> {
        Ok(Self(Mutex::new(storage::open(path)?)))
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

    pub fn record(&self, profile: &ConnectionProfile, sql: &str) -> Result<(), AppError> {
        if !profile.save_history || mentions_password(sql) {
            return Ok(());
        }
        let started_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let mut database = self.db()?;
        let transaction = database.transaction().map_err(sqlite_error)?;
        transaction.execute("INSERT INTO query_history (connection_id, connection_label, sql, started_at) VALUES (?1, ?2, ?3, ?4)", params![profile.id, profile.label, sql, started_at]).map_err(sqlite_error)?;
        transaction.execute("DELETE FROM query_history WHERE id <= (SELECT id FROM query_history ORDER BY id DESC LIMIT 1 OFFSET ?1)", [HISTORY_LIMIT]).map_err(sqlite_error)?;
        transaction.commit().map_err(sqlite_error)?;
        Ok(())
    }

    pub fn history(
        &self,
        connection_id: Option<&str>,
        cursor: Option<i64>,
        query: &str,
    ) -> Result<HistoryPage, AppError> {
        let database = self.db()?;
        let mut statement = database
            .prepare(
                "SELECT id, connection_id, connection_label, sql, started_at FROM query_history
            WHERE (?1 IS NULL OR connection_id = ?1) AND (?2 IS NULL OR id < ?2)
            AND (?3 = '' OR instr(lower(sql), lower(?3)) > 0) ORDER BY id DESC LIMIT 51",
            )
            .map_err(sqlite_error)?;
        let mut items = statement
            .query_map(params![connection_id, cursor, query.trim()], |row| {
                Ok(HistoryItem {
                    id: row.get(0)?,
                    connection_id: row.get(1)?,
                    connection_label: row.get(2)?,
                    sql: row.get(3)?,
                    started_at: row.get(4)?,
                })
            })
            .map_err(sqlite_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite_error)?;
        let next_cursor = (items.len() > 50).then(|| {
            items.truncate(50);
            items[49].id
        });
        Ok(HistoryPage { items, next_cursor })
    }

    pub fn clear_history(&self, connection_id: Option<&str>) -> Result<(), AppError> {
        self.db()?
            .execute(
                "DELETE FROM query_history WHERE (?1 IS NULL OR connection_id = ?1)",
                [connection_id],
            )
            .map_err(sqlite_error)?;
        Ok(())
    }
}
