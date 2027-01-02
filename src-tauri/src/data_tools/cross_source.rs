use super::{Cell, ReadOptions, Sink, issue, qualified, scan, table};
use crate::{
    catalog::ObjectRef,
    driver::identifier,
    error::AppError,
    export::ResultData,
    masking::{ColumnOrigin, MaskLease},
    postgres::connection::ConnectCredentials,
    profiles::{ConnectionProfile, Engine},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    future::Future,
    mem::size_of,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

const INPUT_ROWS: usize = 2_000;
const OUTPUT_ROWS: usize = 5_000;
const DATA_BYTES: usize = 4 * 1024 * 1024;
const CELL_BYTES: usize = 64 * 1024;
const COLUMNS_PER_SIDE: usize = 64;

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct Input {
    pub object: ObjectRef,
    pub key: String,
}

#[derive(Clone)]
pub struct ConfirmedColumns {
    pub left: Vec<String>,
    pub right: Vec<String>,
}

#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub profile: &'a ConnectionProfile,
    pub input: &'a Input,
    pub credentials: ConnectCredentials<'a>,
}

#[derive(Default)]
pub struct JoinCancellation {
    cancelled: AtomicBool,
    notified: Notify,
}

impl JoinCancellation {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.notified.notify_one();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub(crate) async fn requested(&self) {
        if !self.is_cancelled() {
            self.notified.notified().await;
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcePreview {
    pub columns: Vec<String>,
    pub rows: usize,
    pub row_limited: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub left: SourcePreview,
    pub right: SourcePreview,
    pub input_row_limit: usize,
    pub output_row_limit: usize,
    pub byte_limit: usize,
    pub cell_byte_limit: usize,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRead {
    pub rows: usize,
    pub row_limited: bool,
    pub byte_limited: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Joined {
    pub data: ResultData,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub masked: Vec<(u32, u32)>,
    pub left: SourceRead,
    pub right: SourceRead,
    pub output_limited: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Domain {
    Integer,
    Text,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Integer(i128),
    Text(&'a str),
}

struct InputPlan<'a> {
    source: Source<'a>,
    name: String,
    side: &'static str,
    columns: Vec<String>,
    origins: Vec<ColumnOrigin>,
    key_index: usize,
    domain: Domain,
}

pub(super) struct StopReads(pub(super) Arc<AtomicBool>);

impl Drop for StopReads {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn cancelled() -> AppError {
    issue("join_cancelled", "The cross-source query was cancelled.")
}

pub(crate) fn source_error(side: &str, profile: &str, mut error: AppError) -> AppError {
    error.message = format!("{side} side ({profile}) · {}", error.message);
    error
}

async fn bounded<T>(
    cancel: &JoinCancellation,
    task: impl Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    tokio::select! {
        biased;
        _ = cancel.notified.notified() => Err(cancelled()),
        result = tokio::time::timeout(Duration::from_secs(45), task) => result.map_err(|_| {
            AppError::new("join_timeout", "The cross-source query timed out while reading its inputs.", true)
        })?,
    }
}

fn domain(engine: Engine, data_type: &str) -> Option<Domain> {
    let name = data_type.to_ascii_lowercase();
    let base = name.split_once('(').map_or(name.as_str(), |(base, _)| base);
    match engine {
        Engine::Postgres => match name.as_str() {
            "smallint" | "integer" | "bigint" => Some(Domain::Integer),
            "text" | "character varying" => Some(Domain::Text),
            sized
                if sized
                    .strip_prefix("character varying(")
                    .and_then(|width| width.strip_suffix(')'))
                    .is_some_and(|width| width.parse::<u32>().is_ok()) =>
            {
                Some(Domain::Text)
            }
            _ => None,
        },
        Engine::Mysql => match base.split_ascii_whitespace().next()? {
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => Some(Domain::Integer),
            "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => Some(Domain::Text),
            _ => None,
        },
        Engine::Sqlite if name.contains("int") => Some(Domain::Integer),
        Engine::Sqlite
            if ["char", "clob", "text"]
                .iter()
                .any(|affinity| name.contains(affinity)) =>
        {
            Some(Domain::Text)
        }
        Engine::Sqlite => None,
    }
}

async fn inspect<'a>(source: Source<'a>, side: &'static str) -> Result<InputPlan<'a>, AppError> {
    let result = tokio::time::timeout(Duration::from_secs(18), async {
        let relation = table(source.profile, source.credentials, &source.input.object).await?;
        let key_index = relation
            .columns
            .iter()
            .position(|column| column.name == source.input.key)
            .ok_or_else(|| issue("join_key", "Choose an available key column."))?;
        let domain = domain(
            source.profile.engine,
            &relation.columns[key_index].data_type,
        )
        .ok_or_else(|| {
            issue(
                "join_key",
                "Choose an integer or variable-length text key column.",
            )
        })?;
        if relation.columns.len() > COLUMNS_PER_SIDE {
            return Err(issue(
                "join_columns",
                "Choose a table with at most 64 columns.",
            ));
        }
        Ok(InputPlan {
            source,
            side,
            name: qualified(source.profile.engine, &relation.object),
            origins: relation
                .columns
                .iter()
                .map(|column| {
                    ColumnOrigin::object(&relation.object, &column.name, relation.plain_table)
                        .with_label(format!("{side} · {}", column.name))
                })
                .collect(),
            columns: relation
                .columns
                .into_iter()
                .map(|column| column.name)
                .collect(),
            key_index,
            domain,
        })
    })
    .await
    .unwrap_or_else(|_| {
        Err(AppError::new(
            "join_timeout",
            "Reading this table's metadata timed out.",
            true,
        ))
    });
    result.map_err(|error| source_error(side, &source.profile.label, error))
}

async fn plans<'a>(
    left: Source<'a>,
    right: Source<'a>,
) -> Result<(InputPlan<'a>, InputPlan<'a>), AppError> {
    if left.profile.id == right.profile.id {
        return Err(issue(
            "join_sources",
            "Choose two different connection profiles.",
        ));
    }
    let (left, right) = tokio::try_join!(inspect(left, "Left"), inspect(right, "Right"))?;
    if left.domain != right.domain {
        return Err(issue(
            "join_key",
            "Both key columns must be integers or both must be text.",
        ));
    }
    Ok((left, right))
}

impl InputPlan<'_> {
    fn check_key(&self, masking: Option<&MaskLease>) -> Result<(), AppError> {
        if let Some(masking) = masking {
            masking.check()?;
            if masking.masks(&self.origins[self.key_index]) {
                return Err(issue(
                    "mask_operation",
                    "Choose an unmasked join key on each connection.",
                ));
            }
        }
        Ok(())
    }

    async fn scan<S: Sink>(
        &self,
        sql: String,
        sink: S,
        stop: Arc<AtomicBool>,
    ) -> Result<S, AppError> {
        let result = tokio::time::timeout(
            Duration::from_secs(25),
            scan(
                self.source.profile,
                self.source.credentials,
                sql,
                sink,
                ReadOptions {
                    stop: Some(stop),
                    bounded: true,
                    canonical_time: false,
                },
            ),
        )
        .await
        .unwrap_or_else(|_| {
            Err(AppError::new(
                "join_timeout",
                "Reading this table timed out.",
                true,
            ))
        });
        result.map_err(|error| source_error(self.side, &self.source.profile.label, error))
    }

    fn column(&self, name: &str) -> String {
        format!("rq_source.{}", identifier(self.source.profile.engine, name))
    }

    async fn count(&self, stop: Arc<AtomicBool>) -> Result<SourcePreview, AppError> {
        // The database checks access to the selected columns even though only the count is returned.
        let columns = self
            .columns
            .iter()
            .map(|name| self.column(name))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT COUNT(*) FROM (SELECT {columns} FROM {} AS rq_source LIMIT {}) AS rq_count",
            self.name,
            INPUT_ROWS + 1
        );
        let count = self.scan(sql, Count::default(), stop).await?.0;
        Ok(SourcePreview {
            columns: self.columns.clone(),
            rows: count.min(INPUT_ROWS),
            row_limited: count > INPUT_ROWS,
        })
    }

    fn select(&self) -> String {
        let columns: Vec<_> = self.columns.iter().map(|name| self.column(name)).collect();
        let oversize: Vec<_> = columns
            .iter()
            .map(|column| {
                let bytes = match self.source.profile.engine {
                    Engine::Postgres => {
                        format!("pg_catalog.octet_length(CAST({column} AS pg_catalog.text))")
                    }
                    Engine::Mysql => format!("OCTET_LENGTH(CAST({column} AS BINARY))"),
                    Engine::Sqlite => format!("length(CAST({column} AS BLOB))"),
                };
                format!("{bytes} > {CELL_BYTES}")
            })
            .collect();
        let guarded = columns
            .iter()
            .zip(&oversize)
            .map(|(column, too_large)| format!("CASE WHEN {too_large} THEN NULL ELSE {column} END"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "SELECT CASE WHEN {} THEN 1 ELSE 0 END, {guarded} FROM {} AS rq_source LIMIT {}",
            oversize.join(" OR "),
            self.name,
            INPUT_ROWS + 1
        )
    }
}

#[derive(Default)]
struct Count(usize);

impl Sink for Count {
    fn row(&mut self, row: Vec<Cell>) -> Result<(), AppError> {
        self.0 = row
            .first()
            .and_then(|cell| cell.value.as_deref())
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| issue("join_count", "The table row count could not be read."))?;
        Ok(())
    }
}

pub async fn preview(
    left: Source<'_>,
    right: Source<'_>,
    cancel: &JoinCancellation,
) -> Result<Preview, AppError> {
    preview_masked(left, right, cancel, None).await
}

pub(crate) async fn preview_masked(
    left: Source<'_>,
    right: Source<'_>,
    cancel: &JoinCancellation,
    masking: Option<&[MaskLease; 2]>,
) -> Result<Preview, AppError> {
    let stop = StopReads(Arc::new(AtomicBool::new(false)));
    bounded(cancel, async {
        let (left, right) = plans(left, right).await?;
        left.check_key(masking.map(|mask| &mask[0]))?;
        right.check_key(masking.map(|mask| &mask[1]))?;
        let (left, right) =
            tokio::try_join!(left.count(stop.0.clone()), right.count(stop.0.clone()))?;
        Ok(Preview {
            left,
            right,
            input_row_limit: INPUT_ROWS,
            output_row_limit: OUTPUT_ROWS,
            byte_limit: DATA_BYTES,
            cell_byte_limit: CELL_BYTES,
        })
    })
    .await
}

#[derive(Default)]
struct InputRows {
    read: SourceRead,
    rows: Vec<Vec<Cell>>,
    bytes: usize,
}

impl Sink for InputRows {
    fn row(&mut self, mut row: Vec<Cell>) -> Result<(), AppError> {
        if self.rows.len() == INPUT_ROWS {
            self.read.row_limited = true;
            return Ok(());
        }
        let large = row.first().and_then(|cell| cell.value.as_deref()) == Some("1");
        row.remove(0);
        let next = self.bytes + size_of::<Vec<Cell>>() + row_bytes(row.iter());
        let decoded_value_too_large = row.iter().any(|cell| {
            cell.value
                .as_ref()
                .is_some_and(|value| value.len() > CELL_BYTES)
        });
        if large || decoded_value_too_large || next > DATA_BYTES {
            self.read.byte_limited = true;
        } else {
            self.bytes = next;
            self.rows.push(row);
            self.read.rows += 1;
        }
        Ok(())
    }

    fn complete(&self) -> bool {
        self.read.row_limited || self.read.byte_limited
    }
}

fn row_bytes<'a>(cells: impl Iterator<Item = &'a Cell>) -> usize {
    cells
        .map(|cell| size_of::<Cell>() + cell.value.as_ref().map_or(0, String::len))
        .sum()
}

fn key(cell: &Cell, domain: Domain) -> Result<Option<Key<'_>>, AppError> {
    let Some(value) = cell.value.as_deref() else {
        return Ok(None);
    };
    let key = match domain {
        Domain::Integer if cell.storage.is_none_or(|kind| kind == "integer") => {
            value.parse().ok().map(Key::Integer)
        }
        Domain::Text if cell.storage.is_none_or(|kind| kind == "text") => Some(Key::Text(value)),
        _ => None,
    };
    key.map(Some).ok_or_else(|| {
        issue(
            "join_key_value",
            "A non-NULL key value does not match the selected key type.",
        )
    })
}

struct JoinFields {
    columns: Vec<String>,
    origins: Vec<ColumnOrigin>,
    index: usize,
    label: String,
    side: &'static str,
}

impl From<InputPlan<'_>> for JoinFields {
    fn from(plan: InputPlan<'_>) -> Self {
        Self {
            columns: plan.columns,
            origins: plan.origins,
            index: plan.key_index,
            label: plan.source.profile.label.clone(),
            side: plan.side,
        }
    }
}

pub async fn execute(
    left: Source<'_>,
    right: Source<'_>,
    cancel: &JoinCancellation,
    confirmed: Option<ConfirmedColumns>,
) -> Result<Joined, AppError> {
    execute_masked(left, right, cancel, confirmed, None).await
}

pub(crate) async fn execute_masked(
    left: Source<'_>,
    right: Source<'_>,
    cancel: &JoinCancellation,
    confirmed: Option<ConfirmedColumns>,
    masking: Option<[MaskLease; 2]>,
) -> Result<Joined, AppError> {
    let stop = StopReads(Arc::new(AtomicBool::new(false)));
    bounded(cancel, async {
        let (left, right) = plans(left, right).await?;
        left.check_key(masking.as_ref().map(|mask| &mask[0]))?;
        right.check_key(masking.as_ref().map(|mask| &mask[1]))?;
        if let Some(confirmed) = confirmed {
            for (plan, expected) in [(&left, confirmed.left), (&right, confirmed.right)] {
                if plan.columns != expected {
                    return Err(source_error(
                        plan.side,
                        &plan.source.profile.label,
                        issue(
                            "join_schema_changed",
                            "The table columns changed. Preview both sources again.",
                        ),
                    ));
                }
            }
        }
        let (left_rows, right_rows) = tokio::try_join!(
            left.scan(left.select(), InputRows::default(), stop.0.clone()),
            right.scan(right.select(), InputRows::default(), stop.0.clone()),
        )?;
        let domain = left.domain;
        let (left, right) = (JoinFields::from(left), JoinFields::from(right));
        let stop = stop.0.clone();
        tokio::task::spawn_blocking(move || {
            combine(
                (left, left_rows),
                (right, right_rows),
                domain,
                &stop,
                masking.as_ref(),
            )
        })
        .await
        .map_err(|_| issue("join_worker", "The cross-source query worker stopped."))?
    })
    .await
}

fn combine(
    (left, left_rows): (JoinFields, InputRows),
    (right, right_rows): (JoinFields, InputRows),
    domain: Domain,
    stop: &AtomicBool,
    masking: Option<&[MaskLease; 2]>,
) -> Result<Joined, AppError> {
    let keys = |fields: &JoinFields, rows: &InputRows| -> Result<(), AppError> {
        for row in &rows.rows {
            key(&row[fields.index], domain)
                .map_err(|error| source_error(fields.side, &fields.label, error))?;
        }
        Ok(())
    };
    // Validate the sampled keys on both sides, even if the result reaches its limit early.
    keys(&left, &left_rows)?;
    keys(&right, &right_rows)?;
    let mut lookup = BTreeMap::<Key<'_>, Vec<&[Cell]>>::new();
    for row in &right_rows.rows {
        if let Some(key) = key(&row[right.index], domain)? {
            lookup.entry(key).or_default().push(row);
        }
    }
    let mut result = Joined {
        left: left_rows.read,
        right: right_rows.read,
        output_limited: false,
        masked: Vec::new(),
        data: ResultData {
            columns: [&left, &right]
                .into_iter()
                .flat_map(|fields| {
                    fields
                        .columns
                        .iter()
                        .map(|name| format!("{} · {name}", fields.side))
                })
                .collect(),
            rows: Vec::new(),
        },
    };
    let mut bytes = 0;
    for row in &left_rows.rows {
        if stop.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        if let Some(masking) = masking {
            masking[0].check()?;
            masking[1].check()?;
        }
        let Some(matches) = key(&row[left.index], domain)?.and_then(|key| lookup.get(&key)) else {
            continue;
        };
        for target in matches {
            bytes += size_of::<Vec<Cell>>() + row_bytes(row.iter().chain(target.iter()));
            if result.data.rows.len() == OUTPUT_ROWS || bytes > DATA_BYTES {
                result.output_limited = true;
                return Ok(result);
            }
            let row_index = result.data.rows.len() as u32;
            let safe_row = [(&left, row.as_slice()), (&right, *target)]
                .into_iter()
                .enumerate()
                .flat_map(|(side, (fields, cells))| {
                    cells
                        .iter()
                        .zip(&fields.origins)
                        .map(move |(cell, origin)| (side, cell, origin))
                })
                .enumerate()
                .map(|(ordinal, (side, cell, origin))| {
                    let mut value = cell.value.clone();
                    let binary = cell
                        .storage
                        .is_some_and(|kind| matches!(kind, "blob" | "invalid UTF-8"));
                    if masking
                        .is_some_and(|mask| mask[side].project_in_place(origin, &mut value, binary))
                    {
                        result.masked.push((row_index, ordinal as u32));
                    }
                    value
                })
                .collect();
            result.data.rows.push(safe_row);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{Domain, Engine, domain};

    #[test]
    fn postgres_varchar_arrays_are_not_scalar_keys() {
        assert!(domain(Engine::Postgres, "character varying(12)") == Some(Domain::Text));
        assert!(domain(Engine::Postgres, "character varying(12)[]").is_none());
    }
}
