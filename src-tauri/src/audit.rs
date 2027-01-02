use crate::{error::AppError, profiles::Engine, storage::sqlite_error, workspace::Workspace};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1_000;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Sql,
    Script,
    Grid,
    Import,
    Backup,
    Restore,
    Transfer,
    Generate,
    Analyze,
    Debugger,
    Commit,
    Unlock,
}

impl Operation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Sql => "sql",
            Self::Script => "script",
            Self::Grid => "grid",
            Self::Import => "import",
            Self::Backup => "backup",
            Self::Restore => "restore",
            Self::Transfer => "transfer",
            Self::Generate => "generate",
            Self::Analyze => "analyze",
            Self::Debugger => "debugger",
            Self::Commit => "commit",
            Self::Unlock => "unlock",
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Unknown,
    Approved,
    Blocked,
    Succeeded,
    Failed,
    Cancelled,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Approved => "approved",
            Self::Blocked => "blocked",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Intent,
    Reviewed,
    Terminal,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    operation_id: Uuid,
    profile_id: String,
    occurred_at: i64,
    engine: Engine,
    kind: Operation,
    #[serde(skip)]
    phase: Phase,
    outcome: Outcome,
    duration_ms: Option<i64>,
    affected_rows: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AuditFilter {
    pub profile_id: Option<String>,
    pub operation: Option<Operation>,
    pub outcome: Option<Outcome>,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub before: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditPage {
    pub items: Vec<AuditItem>,
    pub next_before: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditItem {
    id: i64,
    operation_id: String,
    profile_id: String,
    occurred_at: i64,
    engine: String,
    operation: String,
    outcome: String,
    duration_ms: Option<i64>,
    affected_rows: Option<String>,
    reviewed: bool,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn prune(db: &Connection) -> Result<(), AppError> {
    db.execute(
        "DELETE FROM audit_events WHERE occurred_at < ?1",
        [now_ms() - RETENTION_MS],
    )
    .map_err(sqlite_error)?;
    db.execute(
        "DELETE FROM audit_events WHERE id IN (
        SELECT id FROM audit_events ORDER BY id DESC LIMIT -1 OFFSET 10000
    )",
        [],
    )
    .map_err(sqlite_error)?;
    Ok(())
}

pub fn record_audit(db: &Connection, event: &AuditEvent) -> Result<(), AppError> {
    let engine = match event.engine {
        Engine::Postgres => "postgres",
        Engine::Mysql => "mysql",
        Engine::Sqlite => "sqlite",
    };
    let phase = match event.phase {
        Phase::Intent => "intent",
        Phase::Reviewed => "reviewed",
        Phase::Terminal => "terminal",
    };
    let tx = db.unchecked_transaction().map_err(sqlite_error)?;
    tx.execute("INSERT OR IGNORE INTO audit_events (
        operation_id, profile_id, occurred_at, engine, kind, phase, outcome, duration_ms, affected_rows
    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    params![event.operation_id.to_string(), event.profile_id, event.occurred_at, engine,
        event.kind.as_str(), phase, event.outcome.as_str(), event.duration_ms,
        event.affected_rows.map(|n| n.to_string())]).map_err(sqlite_error)?;
    prune(&tx)?;
    tx.commit().map_err(sqlite_error)
}

fn blocked_write(_: AppError) -> AppError {
    AppError::new(
        "audit_unavailable",
        "The write was blocked because the local audit entry could not be saved.",
        true,
    )
}

#[derive(Clone)]
pub(crate) struct AuditOperation {
    workspace: Workspace,
    operation_id: Uuid,
    profile_id: String,
    engine: Engine,
    kind: Operation,
    started: Instant,
}

impl AuditOperation {
    pub(crate) fn begin(
        workspace: Workspace,
        profile_id: String,
        engine: Engine,
        kind: Operation,
    ) -> Result<Self, AppError> {
        let operation = Self {
            workspace,
            operation_id: Uuid::new_v4(),
            profile_id,
            engine,
            kind,
            started: Instant::now(),
        };
        operation
            .record(Phase::Intent, Outcome::Unknown, None)
            .map_err(blocked_write)?;
        Ok(operation)
    }

    pub(crate) fn reviewed(&self) -> Result<(), AppError> {
        self.record(Phase::Reviewed, Outcome::Approved, None)
            .map_err(blocked_write)
    }

    pub(crate) fn blocked(
        workspace: Workspace,
        profile_id: String,
        engine: Engine,
        kind: Operation,
    ) {
        let operation = Self {
            workspace,
            operation_id: Uuid::new_v4(),
            profile_id,
            engine,
            kind,
            started: Instant::now(),
        };
        let _ = operation.finish(Outcome::Blocked, None);
    }

    pub(crate) fn finish(
        &self,
        outcome: Outcome,
        affected_rows: Option<u64>,
    ) -> Result<(), AppError> {
        self.record(Phase::Terminal, outcome, affected_rows).map_err(|_| {
            AppError::new("audit_result_unavailable", "The operation ended, but RowQuill could not save its audit outcome. Verify the database before attempting it again.", false)
        })
    }

    fn record(
        &self,
        phase: Phase,
        outcome: Outcome,
        affected_rows: Option<u64>,
    ) -> Result<(), AppError> {
        let event = AuditEvent {
            operation_id: self.operation_id,
            profile_id: self.profile_id.clone(),
            occurred_at: now_ms(),
            engine: self.engine,
            kind: self.kind,
            phase,
            outcome,
            duration_ms: matches!(phase, Phase::Terminal)
                .then(|| i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX)),
            affected_rows,
        };
        record_audit(&*self.workspace.db()?, &event)
    }
}

pub(crate) fn list(db: &Connection, filter: &AuditFilter) -> Result<AuditPage, AppError> {
    prune(db)?;
    let mut statement = db.prepare(
        "SELECT e.id, e.operation_id, e.profile_id, e.occurred_at, e.engine, e.kind,
                 e.outcome, e.duration_ms, e.affected_rows,
                 EXISTS (SELECT 1 FROM audit_events r WHERE r.operation_id = e.operation_id AND r.phase = 'reviewed')
         FROM audit_events e
         WHERE (?1 IS NULL OR e.profile_id = ?1)
            AND (?2 IS NULL OR e.kind = ?2)
            AND (?3 IS NULL OR e.outcome = ?3)
            AND (?4 IS NULL OR e.occurred_at >= ?4)
            AND (?5 IS NULL OR e.occurred_at < ?5)
            AND (?6 IS NULL OR e.id < ?6)
            AND (e.phase = 'terminal' OR e.phase = 'intent' AND NOT EXISTS (
                SELECT 1 FROM audit_events t WHERE t.operation_id = e.operation_id AND t.phase = 'terminal'
            ))
         ORDER BY e.id DESC LIMIT 101"
    ).map_err(sqlite_error)?;
    let mut items = statement
        .query_map(
            params![
                filter.profile_id,
                filter.operation.map(Operation::as_str),
                filter.outcome.map(Outcome::as_str),
                filter.from,
                filter.until,
                filter.before
            ],
            |row| {
                Ok(AuditItem {
                    id: row.get(0)?,
                    operation_id: row.get(1)?,
                    profile_id: row.get(2)?,
                    occurred_at: row.get(3)?,
                    engine: row.get(4)?,
                    operation: row.get(5)?,
                    outcome: row.get(6)?,
                    duration_ms: row.get(7)?,
                    affected_rows: row.get(8)?,
                    reviewed: row.get(9)?,
                })
            },
        )
        .map_err(sqlite_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite_error)?;
    let next_before = if items.len() > 100 {
        items.truncate(100);
        items.last().map(|item| item.id)
    } else {
        None
    };
    Ok(AuditPage { items, next_before })
}

pub(crate) fn clear(db: &Connection, profile_id: Option<&str>) -> Result<(), AppError> {
    db.execute(
        "DELETE FROM audit_events WHERE ?1 IS NULL OR profile_id = ?1",
        [profile_id],
    )
    .map(|_| ())
    .map_err(sqlite_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s09_record_audit() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(&dir.path().join("workspace.sqlite")).unwrap();
        let op = AuditOperation::begin(
            workspace.clone(),
            Uuid::new_v4().to_string(),
            Engine::Postgres,
            Operation::Sql,
        )
        .unwrap();
        {
            let db = workspace.db().unwrap();
            let page = list(&db, &AuditFilter::default()).unwrap();
            assert_eq!(page.items[0].outcome, "unknown");
            assert!(!serde_json::to_string(&page).unwrap().contains("secret42"));
        }
        op.finish(Outcome::Succeeded, Some(42)).unwrap();
        op.finish(Outcome::Failed, None).unwrap();
        let db = workspace.db().unwrap();
        let items = list(&db, &AuditFilter::default()).unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].outcome, "succeeded");
        assert_eq!(items[0].affected_rows.as_deref(), Some("42"));
    }
}
