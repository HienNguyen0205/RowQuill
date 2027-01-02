use crate::{
    catalog::ObjectRef,
    driver::{identifier, mysql, sqlite},
    error::AppError,
    masking::{ColumnOrigin, MaskLease},
    postgres::connection::{ConnectCredentials, connect_with_credentials},
    profiles::{ConnectionProfile, Engine},
    schema_tools::SchemaSnapshot,
    targets::{self, TargetIdentity},
};
use mysql_async::prelude::Queryable;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};

const ROW_CAP: usize = 10_001;
/// One more character than the interface shows, so that it can mark a shortened value.
const CELL_CAP: usize = 513;

#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchTable {
    pub name: String,
    pub columns: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SearchMatch {
    Exact { value: String },
    Contains { value: String },
    Null,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub scope: ObjectRef,
    pub tables: Vec<SearchTable>,
    pub filter: SearchMatch,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchStep {
    pub object: ObjectRef,
    pub columns: Vec<String>,
    pub primary_key: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub step: SearchStep,
    pub count: usize,
    pub lower_bound: bool,
    pub rows: Vec<Vec<Option<String>>>,
}

fn invalid() -> AppError {
    AppError::new(
        "search_scope",
        "Select up to 50 tables and 20 searchable columns per table.",
        false,
    )
}

pub fn search_plan(
    request: &SearchRequest,
    schema: &SchemaSnapshot,
) -> Result<Vec<SearchStep>, AppError> {
    let mut seen = BTreeSet::new();
    if request.scope != schema.scope
        || !(1..=50).contains(&request.tables.len())
        || matches!(&request.filter, SearchMatch::Exact { value } | SearchMatch::Contains { value }
            if value.len() > 4096 || value.contains('\0'))
    {
        return Err(invalid());
    }
    request
        .tables
        .iter()
        .map(|table| {
            if !seen.insert(&table.name) || !(1..=20).contains(&table.columns.len()) {
                return Err(invalid());
            }
            let relation = schema
                .relations
                .iter()
                .find(|relation| relation.plain_table && relation.object.name == table.name)
                .ok_or_else(invalid)?;
            let allowed = |name: &str| {
                relation.columns.iter().any(|column| {
                    column.name == name && {
                        let kind = column.data_type.to_ascii_lowercase();
                        ![
                            "blob", "bytea", "binary", "geometry", "bit(", "xml", "json", "array",
                        ]
                        .iter()
                        .any(|type_name| kind.contains(type_name))
                    }
                })
            };
            if table.columns.iter().any(|name| !allowed(name))
                || table.columns.iter().collect::<HashSet<_>>().len() != table.columns.len()
            {
                return Err(invalid());
            }
            let primary_key = if relation.primary_key.iter().all(|name| allowed(name)) {
                relation.primary_key.clone()
            } else {
                Vec::new()
            };
            Ok(SearchStep {
                object: relation.object.clone(),
                columns: table.columns.clone(),
                primary_key,
            })
        })
        .collect()
}

pub(crate) fn apply_mask(steps: &mut [SearchStep], mask: &MaskLease) -> Result<(), AppError> {
    for step in steps {
        let hidden = |name: &str| mask.masks(&ColumnOrigin::object(&step.object, name, true));
        if step.columns.iter().any(|name| hidden(name)) {
            return Err(AppError::new(
                "search_masked",
                "Search excludes masked columns.",
                false,
            ));
        }
        if step.primary_key.iter().any(|name| hidden(name)) {
            step.primary_key.clear();
        }
    }
    Ok(())
}

impl SearchStep {
    fn projection(&self) -> Vec<&str> {
        self.columns
            .iter()
            .chain(
                self.primary_key
                    .iter()
                    .filter(|name| !self.columns.contains(name)),
            )
            .map(String::as_str)
            .collect()
    }

    fn statement(&self, engine: Engine, filter: &SearchMatch, limit: usize) -> String {
        let text = |field: &str| match engine {
            Engine::Postgres => format!("CAST({field} AS pg_catalog.text) COLLATE \"C\""),
            Engine::Mysql => {
                format!("CAST({field} AS CHAR CHARACTER SET utf8mb4) COLLATE utf8mb4_0900_bin")
            }
            Engine::Sqlite => format!("CAST({field} AS TEXT) COLLATE BINARY"),
        };
        let bind = |index| match engine {
            Engine::Postgres => format!("${index}"),
            Engine::Mysql => "?".into(),
            Engine::Sqlite => format!("?{index}"),
        };
        let predicate = self
            .columns
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let id = identifier(engine, name);
                let field = text(&id);
                let value = bind(i + 1);
                let predicate = match filter {
                    SearchMatch::Null => format!("{id} IS NULL"),
                    SearchMatch::Exact { .. } => format!("{field} = {value}"),
                    SearchMatch::Contains { .. } => match engine {
                        Engine::Postgres => format!("pg_catalog.strpos({field}, {value}) > 0"),
                        Engine::Mysql => {
                            format!("LOCATE(CAST({value} AS BINARY), CAST({field} AS BINARY)) > 0")
                        }
                        Engine::Sqlite => format!("instr({field}, {value}) > 0"),
                    },
                };
                if engine == Engine::Sqlite {
                    format!("(typeof({id}) <> 'blob' AND {predicate})")
                } else {
                    predicate
                }
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        let columns = self.projection();
        let selected = columns
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let id = identifier(engine, name);
                let value = text(&id);
                match engine {
                    Engine::Postgres => {
                        format!("pg_catalog.\"left\"({value}, {CELL_CAP}) AS rq{i}")
                    }
                    Engine::Mysql => format!("LEFT({value}, {CELL_CAP}) AS rq{i}"),
                    Engine::Sqlite => format!(
                        "CASE WHEN typeof({id}) <> 'blob' THEN substr({value}, 1, {CELL_CAP}) END AS rq{i}"
                    ),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let names = (0..columns.len())
            .map(|i| format!("rq{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let count = text("COUNT(*) OVER ()");
        format!(
            "SELECT {count}, {names} FROM (SELECT {selected} FROM {} WHERE {predicate} LIMIT {ROW_CAP}) matched LIMIT {}",
            super::qualified(engine, &self.object),
            limit.clamp(1, 100)
        )
    }
}

pub(crate) async fn run_step(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    expected: &TargetIdentity,
    step: SearchStep,
    filter: &SearchMatch,
    limit: usize,
    cancelled: &super::cross_source::JoinCancellation,
) -> Result<SearchResult, AppError> {
    let sql = step.statement(profile.engine, filter, limit);
    let width = step.projection().len() + 1;
    let value = match filter {
        SearchMatch::Exact { value } | SearchMatch::Contains { value } => Some(value),
        SearchMatch::Null => None,
    };
    let count = if value.is_some() {
        step.columns.len()
    } else {
        0
    };
    let operation = async {
        match profile.engine {
            Engine::Postgres => {
                let conn =
                    std::sync::Arc::new(connect_with_credentials(profile, credentials).await?);
                if &targets::postgres(&conn.client, profile).await != expected {
                    return Err(crate::write_policy::target_changed());
                }
                conn.client
                    .batch_execute("BEGIN READ ONLY")
                    .await
                    .map_err(crate::postgres::table::table_error)?;
                let args: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = value
                    .into_iter()
                    .flat_map(|v| std::iter::repeat_n(v as _, count))
                    .collect();
                // The server stops the scan when this search is cancelled or times out.
                let mut guard = super::CancelPgRead(Some(conn.clone()));
                let rows = conn
                    .client
                    .query(sql.as_str(), &args)
                    .await
                    .map_err(crate::postgres::table::table_error)?;
                guard.0.take();
                rows.into_iter()
                    .map(|row| {
                        (0..width)
                            .map(|i| row.try_get(i).map_err(crate::postgres::table::table_error))
                            .collect()
                    })
                    .collect()
            }
            Engine::Mysql => {
                let mut conn = mysql::connect_profile(profile, credentials.database).await?;
                if &targets::mysql(&mut conn, profile).await != expected {
                    return Err(crate::write_policy::target_changed());
                }
                conn.query_drop("START TRANSACTION READ ONLY")
                    .await
                    .map_err(|e| mysql::query_error(&e))?;
                let mut guard = mysql::CancelRead::new(&conn);
                let args = value.map_or_else(Vec::new, |value| {
                    vec![mysql_async::Value::from(value.as_str()); count]
                });
                let rows: Vec<mysql_async::Row> = conn
                    .exec(sql, mysql_async::Params::Positional(args))
                    .await
                    .map_err(|e| mysql::query_error(&e))?;
                guard.disarm();
                Ok(rows.into_iter().map(mysql::decode_full).collect())
            }
            Engine::Sqlite => {
                let expected = expected.clone();
                let profile = profile.clone();
                let options = vec![value.cloned().unwrap_or_default(); count];
                let reader_profile = profile.clone();
                sqlite::read(&reader_profile, move |conn| {
                    if targets::sqlite(&profile) != expected {
                        return Err(crate::write_policy::target_changed());
                    }
                    let mut statement = conn.prepare(&sql).map_err(sqlite::query_error)?;
                    let data = statement
                        .query_map(rusqlite::params_from_iter(options), |row| {
                            (0..width).map(|i| row.get(i)).collect()
                        })
                        .map_err(sqlite::query_error)?;
                    data.collect::<Result<Vec<_>, _>>()
                        .map_err(sqlite::query_error)
                })
                .await
            }
        }
    };
    let mut rows: Vec<Vec<Option<String>>> = tokio::select! {
        biased;
        _ = cancelled.requested() => return Err(super::cross_source::cancelled()),
        value = tokio::time::timeout(Duration::from_secs(profile.query_timeout_seconds.into()), operation) =>
            value.map_err(|_| AppError::new("search_timeout", "The table search exceeded the query time limit.", true))??,
    };
    let count = rows
        .first()
        .and_then(|row| row[0].as_ref())
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    for row in &mut rows {
        row.remove(0);
    }
    rows.truncate(limit);
    Ok(SearchResult {
        step,
        count,
        lower_bound: count == ROW_CAP,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m05_search_plan_uses_literal_parameters() {
        let object = ObjectRef {
            connection_id: "p".into(),
            database: "db".into(),
            schema: Some("main".into()),
            kind: crate::catalog::ObjectKind::Table,
            name: "items".into(),
            relation: None,
            data_type: None,
        };
        let step = SearchStep {
            object,
            columns: vec!["name".into()],
            primary_key: vec![],
        };
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE items(name TEXT); INSERT INTO items VALUES ('100%'), ('1000');",
        )
        .unwrap();
        let sql = step.statement(
            Engine::Sqlite,
            &SearchMatch::Contains {
                value: "100%".into(),
            },
            100,
        );
        let count: String = conn.query_row(&sql, ["100%"], |row| row.get(0)).unwrap();
        assert_eq!(count, "1");
        assert!(!sql.contains("100%"));
    }
}
