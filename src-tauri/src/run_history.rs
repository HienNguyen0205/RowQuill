use crate::{
    error::AppError,
    profiles::ConnectionProfile,
    query::{QueryEvent, RunStatus},
    storage::sqlite_error,
    workspace::Workspace,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryStatus {
    Pending,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    Disconnected,
    Interrupted,
}

impl HistoryStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timedOut",
            Self::Disconnected => "disconnected",
            Self::Interrupted => "interrupted",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementSummary {
    pub index: usize,
    pub status: HistoryStatus,
}

pub(crate) struct HistoryStart {
    pub workspace: Workspace,
    pub connection_id: String,
    pub connection_label: String,
    pub sql: String,
}

impl HistoryStart {
    pub(crate) fn for_profile(
        workspace: &Workspace,
        profile: &ConnectionProfile,
        sql: &str,
    ) -> Option<Self> {
        (profile.save_history && !crate::workspace::mentions_password(sql)).then(|| Self {
            workspace: workspace.clone(),
            connection_id: profile.id.clone(),
            connection_label: profile.label.clone(),
            sql: sql.to_owned(),
        })
    }
}

pub struct RunSummary {
    status: HistoryStatus,
    duration_ms: i64,
    displayed_rows: u32,
    affected_rows: Option<String>,
    truncated: bool,
    error_code: Option<String>,
    statements: Vec<StatementSummary>,
}

impl RunSummary {
    pub(crate) fn from_finished(
        event: &QueryEvent,
        attempted: usize,
        succeeded: usize,
    ) -> Option<Self> {
        let QueryEvent::Finished {
            status,
            elapsed_ms,
            displayed_rows,
            affected_rows,
            truncated,
            error,
            ..
        } = event
        else {
            return None;
        };
        let error_code = error.as_ref().map(|error| error.code);
        let status = match status {
            _ if error_code.is_some_and(|code| {
                matches!(code, "timeout" | "mysql_timeout" | "sqlite_timeout")
            }) =>
            {
                HistoryStatus::TimedOut
            }
            RunStatus::Succeeded => HistoryStatus::Succeeded,
            RunStatus::Failed => HistoryStatus::Failed,
            RunStatus::Cancelled => HistoryStatus::Cancelled,
            RunStatus::Disconnected => HistoryStatus::Disconnected,
        };
        let statements = (0..attempted)
            .map(|index| StatementSummary {
                index,
                status: if index < succeeded {
                    HistoryStatus::Succeeded
                } else {
                    status
                },
            })
            .collect();
        Some(Self {
            status,
            duration_ms: i64::try_from(*elapsed_ms).unwrap_or(i64::MAX),
            displayed_rows: *displayed_rows,
            affected_rows: affected_rows.clone(),
            truncated: *truncated,
            error_code: error_code
                .filter(|code| {
                    !code.is_empty()
                        && code.len() <= 40
                        && code
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                })
                .map(str::to_owned),
            statements,
        })
    }
}

pub fn finish_run(db: &Connection, run_id: &str, summary: &RunSummary) -> Result<bool, AppError> {
    let statements = serde_json::to_string(&summary.statements).map_err(|_| {
        AppError::new(
            "storage",
            "RowQuill could not serialize query history.",
            true,
        )
    })?;
    db.execute(
        "UPDATE query_runs SET status = ?2, duration_ms = ?3, displayed_rows = ?4, affected_rows = ?5,
             truncated = ?6, error_code = ?7, statements_json = ?8 WHERE run_id = ?1 AND status = 'pending'",
        params![run_id, summary.status.as_str(), summary.duration_ms, summary.displayed_rows.to_string(),
            summary.affected_rows, summary.truncated, summary.error_code, statements],
    ).map(|count| count == 1).map_err(sqlite_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{query::QueryMode, session::Sessions, workspace::HistoryFilter};
    use std::sync::Arc;

    fn profile(path: &std::path::Path) -> ConnectionProfile {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4().to_string(), "engine": "sqlite", "label": "Local SQLite",
            "database": "data.sqlite", "sqlitePath": path, "environment": "local", "saveHistory": true
        })).unwrap()
    }

    fn terminal(
        status: RunStatus,
        error: Option<AppError>,
        attempted: usize,
        succeeded: usize,
    ) -> RunSummary {
        RunSummary::from_finished(
            &QueryEvent::Finished {
                run_id: String::new(),
                status,
                elapsed_ms: 27,
                truncated: true,
                displayed_rows: 9,
                affected_rows: Some("18446744073709551615".into()),
                error,
                session_closed: false,
                session_status: None,
            },
            attempted,
            succeeded,
        )
        .unwrap()
    }

    #[test]
    fn e09_finish_run_correlates_terminal_events_and_keeps_deletion_final() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("work.sqlite");
        let workspace = Workspace::open(&path).unwrap();
        let mut profile = profile(&path);
        let start = |sql| HistoryStart::for_profile(&workspace, &profile, sql).unwrap();
        workspace.begin_run(&start("SELECT 1"), "first").unwrap();
        workspace.begin_run(&start("SELECT 2"), "second").unwrap();
        workspace.begin_run(&start("SELECT 3"), "deleted").unwrap();
        workspace.begin_run(&start("SELECT 4"), "crashed").unwrap();
        workspace
            .clear_filtered_history(&HistoryFilter {
                query: "SELECT 3".into(),
                status: Some(HistoryStatus::Pending),
                ..Default::default()
            })
            .unwrap();
        let complete = terminal(RunStatus::Succeeded, None, 1, 1);
        let failed = terminal(
            RunStatus::Failed,
            Some(AppError::new(
                "query",
                "raw message containing a secret",
                false,
            )),
            2,
            1,
        );
        assert!(workspace.finish_run("second", &failed).unwrap());
        assert!(workspace.finish_run("first", &complete).unwrap());
        assert!(!workspace.finish_run("second", &complete).unwrap());
        assert!(!workspace.finish_run("deleted", &complete).unwrap());
        workspace.interrupt_pending_runs().unwrap();
        assert!(!workspace.finish_run("crashed", &complete).unwrap());
        let page = workspace.history(None, None, "").unwrap();
        assert_eq!(page.items.len(), 3);
        assert_eq!(page.items[0].status.as_deref(), Some("interrupted"));
        assert_eq!(page.items[0].truncated, None);
        assert_eq!(page.items[1].status.as_deref(), Some("failed"));
        assert_eq!(page.items[1].error_code.as_deref(), Some("query"));
        assert_eq!(
            page.items[1].affected_rows.as_deref(),
            Some("18446744073709551615")
        );
        assert_eq!(
            page.items[1]
                .statements
                .as_ref()
                .unwrap()
                .iter()
                .map(|item| item.status)
                .collect::<Vec<_>>(),
            [HistoryStatus::Succeeded, HistoryStatus::Failed]
        );
        assert_eq!(page.items[2].status.as_deref(), Some("succeeded"));
        assert!(
            !serde_json::to_string(&page)
                .unwrap()
                .contains("raw message")
        );
        let started = page.items[1].started_at;
        assert_eq!(
            workspace
                .filtered_history(
                    &HistoryFilter {
                        connection_id: Some(profile.id.clone()),
                        query: "select 2".into(),
                        status: Some(HistoryStatus::Failed),
                        from: Some(started),
                        until: Some(started + 1),
                    },
                    None
                )
                .unwrap()
                .items
                .len(),
            1
        );
        assert!(
            workspace
                .filtered_history(
                    &HistoryFilter {
                        until: Some(started),
                        status: Some(HistoryStatus::Failed),
                        ..Default::default()
                    },
                    None
                )
                .unwrap()
                .items
                .is_empty()
        );
        assert!(
            HistoryStart::for_profile(
                &workspace,
                &profile,
                "SELECT 'postgres://user:secret@example.com/db'"
            )
            .is_none()
        );
        profile.save_history = false;
        assert!(HistoryStart::for_profile(&workspace, &profile, "SELECT 5").is_none());
    }

    async fn failing_script(profile: ConnectionProfile, password: Option<&str>) {
        let directory = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(&directory.path().join("work.sqlite")).unwrap();
        let sessions = Arc::new(Sessions::default());
        let session = sessions.open("test", &profile, password).await.unwrap();
        let run_id = uuid::Uuid::new_v4().to_string();
        let sql = "SELECT 1; SELECT missing FROM absent_table; SELECT 3;";
        let history = HistoryStart::for_profile(&workspace, &profile, sql);
        let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
        sessions
            .start_mode_with_history(
                "test",
                &session,
                run_id.clone(),
                sql.to_owned(),
                QueryMode::Script,
                (Box::new(move |event| send.send(event).is_ok()), history),
            )
            .unwrap();
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap();
            match event {
                QueryEvent::Rows { batch_seq, .. } => {
                    sessions.ack("test", &run_id, batch_seq);
                }
                QueryEvent::Finished { status, .. } => {
                    assert_eq!(status, RunStatus::Failed);
                    break;
                }
                _ => {}
            }
        }
        let page = workspace.history(None, None, "").unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].sql, sql);
        assert_eq!(page.items[0].displayed_rows.as_deref(), Some("1"));
        assert_eq!(
            page.items[0]
                .statements
                .as_ref()
                .unwrap()
                .iter()
                .map(|item| (item.index, item.status))
                .collect::<Vec<_>>(),
            [(0, HistoryStatus::Succeeded), (1, HistoryStatus::Failed)]
        );
    }

    #[tokio::test]
    async fn e09_finish_run_records_only_executed_statements_from_the_actual_sqlite_session() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("data.sqlite");
        Connection::open(&database).unwrap();
        failing_script(profile(&database), None).await;
    }

    #[tokio::test]
    #[ignore = "requires a disposable PostgreSQL server"]
    async fn postgres_script_history_stops_at_the_failed_statement() {
        let url = std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL");
        let (mut profile, password) = crate::postgres::connection::profile_from_url(&url).unwrap();
        profile.save_history = true;
        failing_script(profile, password.as_deref().map(String::as_str)).await;
    }

    #[tokio::test]
    #[ignore = "requires a disposable MySQL server with TLS on loopback"]
    async fn mysql_script_history_stops_at_the_failed_statement() {
        let port: u16 = std::env::var("ROWQUILL_TEST_MYSQL_PORT")
            .expect("disposable MySQL")
            .parse()
            .unwrap();
        let ca =
            std::fs::read_to_string(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
        let profile = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4().to_string(), "engine": "mysql", "label": "MySQL", "host": "localhost", "port": port,
            "database": "rowquill", "user": "rowquill", "tls": { "mode": "verifyFull", "caPem": ca },
            "environment": "local", "saveHistory": true
        })).unwrap();
        failing_script(
            profile,
            Some(&std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap()),
        )
        .await;
    }
}
