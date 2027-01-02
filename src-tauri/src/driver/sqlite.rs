use super::plan;
use super::{
    Access, charge_page, child, hex_bytes, page_query, qualified, table_page, unavailable,
};
use crate::postgres::explain::{ExplainMode, PlanNode};
use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
    postgres::{
        connection::ConnectionTest,
        details::{ForeignKey, ObjectDetails},
        table::{Column, RowIdentity, TableBrowseRequest, TablePage, TableRow},
    },
    profiles::{ConnectionProfile, Engine},
    query::{self, Cells, Progress, ResultBatch, Run, RunStatus, SessionStatus, Stop},
    sql_span::{sqlite_query_span, starts_commit, utf16_offset},
    transaction_events::TxOutcome,
};
use rusqlite::{
    Batch, Connection, Error, ErrorCode, InterruptHandle, OpenFlags, OptionalExtension, Row,
    fallible_iterator::FallibleIterator, params, params_from_iter, types::ValueRef,
};
use std::{
    ops::Range,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, task::spawn_blocking, time::timeout};

pub(super) fn worker_error() -> AppError {
    AppError::new(
        "sqlite_worker",
        "The SQLite worker stopped before the operation finished.",
        true,
    )
}

pub(crate) fn query_error(error: Error) -> AppError {
    if matches!(error, Error::MultipleStatement) {
        return AppError::new(
            "multiple_statements",
            "Select one statement or place the cursor in the statement to run.",
            false,
        );
    }
    if matches!(&error, Error::SqliteFailure(problem, _) if problem.code == ErrorCode::OperationInterrupted)
    {
        return AppError::new(
            "sqlite_interrupted",
            "SQLite interrupted the statement.",
            false,
        );
    }
    let retryable = matches!(&error, Error::SqliteFailure(problem, _) if matches!(problem.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked));
    AppError::new("sqlite_query", error.to_string(), retryable)
}

pub(crate) fn open_file(
    profile: &ConnectionProfile,
    preview: bool,
) -> Result<Connection, AppError> {
    profile.validate()?;
    let path = profile
        .sqlite_path
        .as_deref()
        .map(Path::new)
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            AppError::new(
                "sqlite_path",
                "Choose an existing SQLite database file by its absolute path.",
                false,
            )
        })?;
    let mode = if preview || profile.sqlite_read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let connection = Connection::open_with_flags(path, mode).map_err(query_error)?;
    connection
        .busy_timeout(Duration::from_secs(3))
        .map_err(query_error)?;
    connection
        .execute_batch("PRAGMA trusted_schema = OFF; PRAGMA foreign_keys = ON;")
        .map_err(query_error)?;
    connection
        .query_row("PRAGMA main.schema_version", [], |row| row.get::<_, i64>(0))
        .map_err(query_error)?;
    Ok(connection)
}

pub(crate) async fn read<T: Send + 'static>(
    profile: &ConnectionProfile,
    operation: impl FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let profile = profile.clone();
    spawn_blocking(move || {
        let mut connection = open_file(&profile, true)?;
        let started = Instant::now();
        connection
            .progress_handler(
                1_000,
                Some(move || started.elapsed() >= Duration::from_secs(12)),
            )
            .map_err(|_| worker_error())?;
        operation(&connection)
    })
    .await
    .map_err(|_| worker_error())?
}

pub(super) async fn test(profile: &ConnectionProfile) -> Result<ConnectionTest, AppError> {
    let database = profile.database.clone();
    let profile = profile.clone();
    spawn_blocking(move || {
        let _connection = open_file(&profile, false)?;
        Ok(ConnectionTest {
            database,
            server_version: rusqlite::version().into(),
        })
    })
    .await
    .map_err(|_| worker_error())?
}

pub(crate) struct Session {
    conn: Mutex<Connection>,
    interrupt: InterruptHandle,
    autocommit: AtomicBool,
}

enum Completion {
    Read,
    Write,
    Skipped,
}

impl Session {
    pub(crate) async fn open(profile: &ConnectionProfile, preview: bool) -> Result<Self, AppError> {
        let profile = profile.clone();
        spawn_blocking(move || {
            let conn = open_file(&profile, preview)?;
            let interrupt = conn.get_interrupt_handle();
            Ok(Self {
                conn: Mutex::new(conn),
                interrupt,
                autocommit: AtomicBool::new(true),
            })
        })
        .await
        .map_err(|_| worker_error())?
    }

    pub(crate) fn status(&self) -> SessionStatus {
        if self.autocommit.load(Ordering::Relaxed) {
            SessionStatus::Idle
        } else {
            SessionStatus::InTransaction
        }
    }

    pub(crate) fn interrupt(&self) {
        self.interrupt.interrupt();
    }

    pub(crate) async fn impact(
        self: &Arc<Self>,
        plan: Option<crate::impact::ReadPreview>,
        deadline: Instant,
    ) -> (
        Result<(crate::impact::SchemaRevision, crate::impact::RawImpact), AppError>,
        bool,
    ) {
        use crate::impact::{self, ImpactLimitation, RawImpact};
        let worker = self.clone();
        let task = spawn_blocking(move || {
            let mut conn = worker.conn.lock().map_err(|_| worker_error())?;
            conn.execute_batch("SAVEPOINT rowquill_impact_read")
                .map_err(query_error)?;
            if let Err(error) =
                conn.progress_handler(1000, Some(move || Instant::now() >= deadline))
            {
                let _ = conn.execute_batch(
                    "ROLLBACK TO rowquill_impact_read; RELEASE rowquill_impact_read",
                );
                return Err(query_error(error));
            }
            let result = (|| {
                let snapshot = impact::sqlite_schema_revision(&conn)?;
                let result = plan.as_ref().map_or_else(
                    || RawImpact::unknown(ImpactLimitation::UnpredictableSql),
                    |plan| {
                        impact::sqlite_preview(&conn, plan).unwrap_or_else(|_| {
                            let reason = if Instant::now() >= deadline {
                                ImpactLimitation::Timeout
                            } else {
                                ImpactLimitation::CannotRead
                            };
                            RawImpact::unknown(reason)
                        })
                    },
                );
                Ok((snapshot, result))
            })();
            let reset = conn.progress_handler(0, None::<fn() -> bool>);
            let restored = conn
                .execute_batch("ROLLBACK TO rowquill_impact_read; RELEASE rowquill_impact_read");
            reset.and(restored).map_err(query_error)?;
            Ok(result)
        });
        match task.await {
            Ok(Ok(result)) => (result, false),
            Ok(Err(error)) => (Err(error), true),
            Err(_) => (Err(worker_error()), true),
        }
    }

    pub(crate) async fn explain(
        self: &Arc<Self>,
        sql: &str,
        mode: ExplainMode,
    ) -> (Result<PlanNode, AppError>, bool) {
        if mode == ExplainMode::Analyze {
            return (
                Err(AppError::new(
                    "explain_analyze",
                    "SQLite does not measure query plans. Use Explain instead.",
                    false,
                )),
                false,
            );
        }
        let worker = self.clone();
        let sql = sql.to_owned();
        let task = spawn_blocking(move || {
            let sql = &sql[crate::sql_span::sqlite_query_span(&sql)?];
            // PRAGMAs may have side effects even at prepare time.
            match crate::sql_span::sqlite_word(sql)
                .0
                .to_ascii_uppercase()
                .as_str()
            {
                "SELECT" | "WITH" | "VALUES" | "INSERT" | "REPLACE" | "UPDATE" | "DELETE" => (),
                _ => return Err(plan::unreadable()),
            }
            let conn = worker.conn.lock().map_err(|_| worker_error())?;
            let text = format!("EXPLAIN QUERY PLAN\n{sql}");
            let mut statements = Batch::new(&conn, &text);
            let mut stmt = statements
                .next()
                .map_err(query_error)?
                .ok_or_else(plan::unreadable)?;
            if statements.next().map_err(query_error)?.is_some() {
                return Err(query_error(Error::MultipleStatement));
            }
            let rows = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(3)?)))
                .map_err(query_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(query_error)?;
            let mut root = plan::sqlite_tree(rows)?;
            let can_resolve_main = conn.query_row(
                "SELECT NOT EXISTS (SELECT 1 FROM temp.sqlite_schema WHERE type IN ('table', 'view')) AND NOT EXISTS (SELECT 1 FROM pragma_database_list WHERE name NOT IN ('main', 'temp'))",
                [], |row| row.get::<_, bool>(0),
            ).unwrap_or(false);
            if !can_resolve_main {
                fn clear_scan_sources(node: &mut PlanNode) {
                    node.scan_relation = None;
                    node.children.iter_mut().for_each(clear_scan_sources);
                }
                clear_scan_sources(&mut root);
            }
            Ok(root)
        });
        match task.await {
            Ok(result) => (result, false),
            Err(_) => (Err(worker_error()), true),
        }
    }

    pub(crate) async fn execute(
        self: &Arc<Self>,
        run: Arc<Run>,
        sql: String,
        ranges: Vec<Range<usize>>,
    ) -> (query::QueryEvent, bool) {
        let started = Instant::now();
        let worker = self.clone();
        let worker_run = run.clone();
        let runtime = Handle::current();
        let mut task = spawn_blocking(move || {
            let mut conn = worker.conn.lock().map_err(|_| worker_error())?;
            let stop = worker_run.clone();
            conn.progress_handler(1_000, Some(move || !stop.ready_to_dispatch()))
                .map_err(|_| worker_error())?;
            let mut progress = Progress::default();
            let result = receive_script(&conn, &worker_run, &sql, &ranges, &mut progress, &runtime);
            worker
                .autocommit
                .store(conn.is_autocommit(), Ordering::Relaxed);
            conn.progress_handler(0, None::<fn() -> bool>)
                .map_err(|_| worker_error())?;
            Ok::<_, AppError>((progress, result))
        });
        let first = tokio::select! {
            biased;
            reason = run.stopped() => Err(reason),
            result = &mut task => Ok(result),
            _ = run.wait_deadline() => { run.stop(Stop::Timeout); Err(Stop::Timeout) },
        };
        let (result, stop) = match first {
            Ok(result) => (Some(result), Stop::None),
            Err(reason) => {
                self.interrupt.interrupt();
                (timeout(query::CANCEL_TIMEOUT, task).await.ok(), reason)
            }
        };
        let (status, error, closed, progress) = match result {
            Some(Ok(Ok((progress, result)))) => {
                let (status, error, closed) =
                    sqlite_outcome(run.stop_reason(), stop, run.timeout, result);
                (status, error, closed, progress)
            }
            None => (
                RunStatus::Disconnected,
                Some(AppError::new(
                    "sqlite_outcome_unknown",
                    "SQLite did not confirm the outcome. Verify the database before repeating a write.",
                    false,
                )),
                true,
                Progress::default(),
            ),
            _ => (
                RunStatus::Disconnected,
                Some(worker_error()),
                true,
                Progress::default(),
            ),
        };
        (
            query::finished(&run, status, started, &progress, error, closed),
            closed,
        )
    }
}

fn sqlite_outcome(
    current: Stop,
    stop: Stop,
    limit: Duration,
    result: Result<Completion, AppError>,
) -> (RunStatus, Option<AppError>, bool) {
    if current == Stop::Close {
        return (RunStatus::Disconnected, None, true);
    }
    match result {
        Ok(Completion::Write) => return (RunStatus::Succeeded, None, false),
        Ok(Completion::Read) if stop == Stop::None => return (RunStatus::Succeeded, None, false),
        Err(error) if error.code != "sqlite_interrupted" => {
            return (RunStatus::Failed, Some(error), false);
        }
        _ => (),
    }
    if current == Stop::Timeout || stop == Stop::Timeout {
        (
            RunStatus::Failed,
            Some(AppError::new(
                "sqlite_timeout",
                query::timeout_message(limit),
                false,
            )),
            false,
        )
    } else {
        (RunStatus::Cancelled, None, false)
    }
}

fn receive_script(
    conn: &Connection,
    run: &Run,
    sql: &str,
    ranges: &[Range<usize>],
    progress: &mut Progress,
    runtime: &Handle,
) -> Result<Completion, AppError> {
    let mut completion = Completion::Skipped;
    for (index, range) in ranges.iter().enumerate() {
        if !run.ready_to_dispatch() {
            return Ok(Completion::Skipped);
        }
        let statement = &sql[range.clone()];
        run.track_statement(statement, Engine::Sqlite);
        run.statement_started(index);
        let result = receive(conn, run, statement, index as u32, progress, runtime);
        run.measure_statement();
        completion = result.map_err(|mut error| {
            if ranges.len() > 1 {
                error.sql_position = Some(utf16_offset(&sql[..range.start]));
            }
            error
        })?;
        match completion {
            Completion::Write => run.statement_succeeded(index),
            Completion::Read if run.stop_reason() == Stop::None => run.statement_succeeded(index),
            _ => return Ok(completion),
        }
        let status = if conn.is_autocommit() {
            SessionStatus::Idle
        } else {
            SessionStatus::InTransaction
        };
        run.finish_statement(status, TxOutcome::Succeeded);
    }
    Ok(completion)
}

fn receive(
    conn: &Connection,
    run: &Run,
    sql: &str,
    index: u32,
    progress: &mut Progress,
    runtime: &Handle,
) -> Result<Completion, AppError> {
    let sql = &sql[sqlite_query_span(sql)?];
    if let Some(schema) = run.review_schema(sql) {
        schema.check(crate::impact::sqlite_schema_revision(conn))?;
    }
    run.before_statement(sql)?;
    let mut statements = Batch::new(conn, sql);
    let Some(mut statement) = statements.next().map_err(query_error)? else {
        return Err(query_error(Error::InvalidQuery));
    };
    if statements.next().map_err(query_error)?.is_some() {
        return Err(query_error(Error::MultipleStatement));
    }
    let write = !statement.readonly() || starts_commit(sql);
    let columns: Vec<_> = statement.column_names().map(str::to_owned).collect();
    let mut batch = ResultBatch::new(run, progress, index);
    let count = columns.len();
    batch.start(columns);
    if run.stop_reason() != Stop::None {
        return Ok(Completion::Skipped);
    }
    run.before_statement(sql)?;
    if !run.ready_to_dispatch() {
        return Ok(Completion::Skipped);
    }
    let before = conn.total_changes();
    let mut rows = statement.query([]).map_err(query_error)?;
    let mut count_rows = 0;
    // RETURNING can modify rows before delivering its first result. Drain writes to the
    // final SQLite status even if cancellation has stopped delivery to the grid.
    while write || run.stop_reason() == Stop::None {
        let row = match rows.next() {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(error) => {
                runtime.block_on(batch.flush());
                return Err(query_error(error));
            }
        };
        count_rows += 1;
        runtime.block_on(batch.row(|| cells(row, count)));
    }
    drop(rows);
    if write || run.stop_reason() == Stop::None {
        let affected = if count > 0 {
            count_rows
        } else {
            conn.total_changes().saturating_sub(before)
        };
        runtime.block_on(batch.complete(affected));
    }
    Ok(if write {
        Completion::Write
    } else {
        Completion::Read
    })
}

fn cells(row: &Row<'_>, count: usize) -> Cells {
    let mut binary = Vec::new();
    let values = (0..count)
        .map(|index| {
            let mut hex = |bytes: &[u8]| {
                binary.push(index as u32);
                hex_bytes(bytes)
            };
            Some(match row.get_ref(index).ok()? {
                ValueRef::Null => return None,
                ValueRef::Integer(value) => value.to_string(),
                ValueRef::Real(value) => format!("{value:?}"),
                ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                    .map(str::to_owned)
                    .unwrap_or_else(|_| hex(bytes)),
                ValueRef::Blob(bytes) => hex(bytes),
            })
        })
        .collect();
    Cells { values, binary }
}

pub(super) async fn children(
    profile: &ConnectionProfile,
    parent: &ObjectRef,
) -> Result<Vec<ObjectRef>, AppError> {
    let profile_copy = profile.clone();
    let parent = parent.clone();
    read(profile, move |conn| match parent.kind {
        ObjectKind::Database => Ok(vec![child(&parent, "main".into(), ObjectKind::Schema, None)]),
        ObjectKind::Schema if parent.schema.as_deref() == Some("main") => {
            let mut statement = conn.prepare("SELECT name, type FROM main.sqlite_schema WHERE type IN ('table', 'view') AND name NOT GLOB 'sqlite_*' ORDER BY name").map_err(query_error)?;
            let objects = statement.query_map([], |row| {
                let kind: String = row.get(1)?;
                Ok(child(&parent, row.get(0)?, if kind == "view" { ObjectKind::View } else { ObjectKind::Table }, None))
            }).map_err(query_error)?;
            objects.collect::<Result<_, _>>().map_err(query_error)
        }
        ObjectKind::Table | ObjectKind::View => {
            let _ = qualified(&profile_copy, &parent, "main")?;
            let (columns, _) = columns(conn, &parent)?;
            Ok(columns.into_iter().map(|column| child(&parent, column.name, ObjectKind::Column, Some(column.data_type))).collect())
        }
        _ => Err(unavailable()),
    }).await
}

pub(super) fn columns(
    conn: &Connection,
    object: &ObjectRef,
) -> Result<(Vec<Column>, Vec<String>), AppError> {
    let mut statement = conn.prepare("SELECT name, type, \"notnull\", dflt_value, pk, hidden FROM pragma_table_xinfo(?, 'main') WHERE hidden <> 1 ORDER BY cid").map_err(query_error)?;
    let mut keys = Vec::new();
    let rows = statement
        .query_map([&object.name], |row| {
            let name: String = row.get(0)?;
            let data_type: String = row.get(1)?;
            let primary_key: i64 = row.get(4)?;
            if primary_key > 0 {
                keys.push((primary_key, name.clone()));
            }
            let blob = data_type.to_ascii_uppercase().contains("BLOB");
            let editable = row.get::<_, i64>(5)? == 0
                && !blob
                && !data_type.is_empty()
                && !data_type.eq_ignore_ascii_case("ANY");
            Ok(Column {
                name,
                input_type: (!blob).then(|| "text".into()),
                data_type: if data_type.is_empty() {
                    "ANY".into()
                } else {
                    data_type
                },
                type_oid: 0,
                nullable: !row.get::<_, bool>(2)? && primary_key == 0,
                editable,
                has_default: row.get::<_, Option<String>>(3)?.is_some(),
            })
        })
        .map_err(query_error)?;
    let mut columns: Vec<_> = rows.collect::<Result<_, _>>().map_err(query_error)?;
    if columns.is_empty() {
        return Err(unavailable());
    }
    // Only an INTEGER PRIMARY KEY alias of the rowid gets an implicit default.
    if let [(_, key)] = keys.as_slice()
        && let Some(column) = columns
            .iter_mut()
            .find(|c| &c.name == key && c.data_type.eq_ignore_ascii_case("INTEGER"))
        && !conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_index_list(?, 'main') WHERE origin = 'pk')",
                [&object.name],
                |row| row.get::<_, bool>(0),
            )
            .map_err(query_error)?
    {
        column.has_default = true;
    }
    keys.sort_by_key(|key| key.0);
    Ok((columns, keys.into_iter().map(|(_, name)| name).collect()))
}

// The name that reaches the row id of this table, if it has one and no column hides it.
pub(super) fn row_id(
    conn: &Connection,
    table: &str,
    columns: &[Column],
) -> Result<Option<&'static str>, AppError> {
    let present: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema = 'main' AND name = ? COLLATE NOCASE AND type = 'table' AND wr = 0)",
            [table],
            |row| row.get(0),
        )
        .map_err(query_error)?;
    Ok(["rowid", "_rowid_", "oid"].into_iter().find(|alias| {
        present
            && !columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(alias))
    }))
}

pub(super) fn version(row: &Row<'_>, count: usize) -> String {
    use std::borrow::Cow;
    super::row_version((0..count).map(|index| match row.get_ref_unwrap(index) {
        ValueRef::Null => (0, Cow::Borrowed(&[][..])),
        ValueRef::Integer(n) => (1, Cow::Owned(n.to_le_bytes().to_vec())),
        ValueRef::Real(n) => (2, Cow::Owned(n.to_le_bytes().to_vec())),
        ValueRef::Text(bytes) => (3, Cow::Borrowed(bytes)),
        ValueRef::Blob(bytes) => (4, Cow::Borrowed(bytes)),
    }))
}

pub(super) async fn browse(
    profile: &ConnectionProfile,
    request: &TableBrowseRequest,
    reference: bool,
) -> Result<TablePage, AppError> {
    let name = qualified(profile, &request.object, "main")?;
    let profile_copy = profile.clone();
    let request = request.clone();
    read(profile, move |conn| {
        let (columns, keys) = columns(conn, &request.object)?;
        let source_known: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema = 'main' AND name = ? COLLATE NOCASE AND type = 'table')",
            [&request.object.name],
            |row| row.get(0),
        ).map_err(query_error)?;
        let row_id = row_id(conn, &request.object.name, &columns)?;
        let reason = if profile_copy.sqlite_read_only {
            Some("The SQLite file is open read-only.")
        } else if row_id.is_none() {
            Some("Only ordinary SQLite tables with an accessible rowid can be edited.")
        } else {
            None
        };
        let (sql, values) = page_query(
            profile_copy.engine,
            &request,
            &name,
            &columns,
            &keys,
            row_id,
            reference,
        )?;
        let object = &request.object;
        let mut foreign_keys =
            crate::schema_tools::sqlite_foreign_keys(conn, object, &object.name)?;
        for key in &mut foreign_keys {
            // REFERENCES parent without a column list uses the declared PK order.
            if key.target_columns.is_empty() {
                let mut pk = conn
                    .prepare(
                        "SELECT name FROM pragma_table_xinfo(?, 'main') WHERE pk > 0 ORDER BY pk",
                    )
                    .map_err(query_error)?;
                key.target_columns = pk
                    .query_map([&key.target.name], |row| row.get(0))
                    .map_err(query_error)?
                    .collect::<Result<_, _>>()
                    .map_err(query_error)?;
            }
        }
        let mut statement = conn.prepare(&sql).map_err(query_error)?;
        let mut raw = statement
            .query(params_from_iter(values))
            .map_err(query_error)?;
        let mut rows = Vec::new();
        let mut bytes = 0;
        let mut render_real = conn
            .prepare("SELECT CAST(? AS TEXT)")
            .map_err(query_error)?;
        while let Some(row) = raw.next().map_err(query_error)? {
            let Cells { mut values, binary } = cells(row, columns.len());
            // Match SQLite's text filters without rounding the raw REAL used for the version.
            for (index, value) in values.iter_mut().enumerate() {
                if columns[index].input_type.is_some()
                    && let ValueRef::Real(n) = row.get_ref_unwrap(index)
                {
                    *value = Some(
                        render_real
                            .query_row([n], |r| r.get(0))
                            .map_err(query_error)?,
                    );
                }
            }
            let identity = row_id.map(|_| RowIdentity {
                original_pk: vec![row.get_unwrap::<_, i64>(columns.len()).to_string()],
                row_version: version(row, columns.len()),
            });
            let row = TableRow {
                cells: values,
                binary,
                masked: Vec::new(),
                identity,
            };
            charge_page(&mut bytes, &row)?;
            rows.push(row);
        }
        Ok(table_page(
            &profile_copy,
            &request,
            columns,
            keys,
            foreign_keys,
            rows,
            Access {
                source_known,
                reason,
                insert: true,
                update: true,
                delete: true,
            },
        ))
    })
    .await
}

pub(super) async fn details(
    profile: &ConnectionProfile,
    object: &ObjectRef,
) -> Result<ObjectDetails, AppError> {
    let _ = qualified(profile, object, "main")?;
    let object = object.clone();
    read(profile, move |conn| {
        let kind = if object.kind == ObjectKind::View { "view" } else { "table" };
        let ddl: String = conn.query_row("SELECT sql FROM main.sqlite_schema WHERE name = ? AND type = ? AND sql IS NOT NULL", params![object.name, kind], |row| row.get(0)).optional().map_err(query_error)?.ok_or_else(unavailable)?;
        let foreign_keys = if object.kind == ObjectKind::Table {
            let mut statement = conn.prepare("SELECT DISTINCT id, \"table\" FROM pragma_foreign_key_list(?, 'main') ORDER BY id").map_err(query_error)?;
            let rows = statement.query_map([&object.name], |row| Ok(ForeignKey { name: format!("FK {}", row.get::<_, i64>(0)?), target: ObjectRef { name: row.get(1)?, kind: ObjectKind::Table, ..object.clone() } })).map_err(query_error)?;
            rows.collect::<Result<_, _>>().map_err(query_error)?
        } else { Vec::new() };
        Ok(ObjectDetails { object, ddl, reconstructed: false, foreign_keys })
    }).await
}
