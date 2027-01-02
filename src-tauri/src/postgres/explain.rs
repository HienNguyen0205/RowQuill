use crate::{error::AppError, query::SessionStatus, sql_span::validate_single_query};
use serde::{Deserialize, Serialize};
use tokio_postgres::{Client, SimpleQueryMessage};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExplainMode {
    Plan,
    Analyze,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct PlanNode {
    #[serde(rename(deserialize = "Node Type"))]
    pub node_type: String,
    #[serde(rename(deserialize = "Relation Name"))]
    pub relation_name: Option<String>,
    #[serde(
        rename(deserialize = "Schema"),
        skip_serializing_if = "Option::is_none"
    )]
    pub schema_name: Option<String>,
    #[serde(rename(deserialize = "Alias"), skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub scan_relation: Option<String>,
    #[serde(rename(deserialize = "Index Name"))]
    pub index_name: Option<String>,
    #[serde(rename(deserialize = "Startup Cost"))]
    pub startup_cost: Option<f64>,
    #[serde(rename(deserialize = "Total Cost"))]
    pub total_cost: Option<f64>,
    #[serde(rename(deserialize = "Plan Rows"))]
    pub plan_rows: Option<f64>,
    #[serde(rename(deserialize = "Actual Rows"))]
    pub actual_rows: Option<f64>,
    #[serde(rename(deserialize = "Actual Total Time"))]
    pub actual_total_time: Option<f64>,
    #[serde(rename(deserialize = "Actual Loops"))]
    pub actual_loops: Option<f64>,
    #[serde(rename(deserialize = "Plans"), default)]
    pub children: Vec<PlanNode>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainPlan {
    pub root: PlanNode,
    pub planning_time: Option<f64>,
    pub execution_time: Option<f64>,
    pub analyzed: bool,
    pub session_status: SessionStatus,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "Plan")]
    plan: PlanNode,
    #[serde(rename = "Planning Time")]
    planning_time: Option<f64>,
    #[serde(rename = "Execution Time")]
    execution_time: Option<f64>,
}

pub(crate) fn validate_request(
    sql: &str,
    mode: ExplainMode,
    confirmed: bool,
) -> Result<(), AppError> {
    if mode == ExplainMode::Analyze && !confirmed {
        return Err(AppError::new(
            "analyze_confirmation",
            "Confirm that the database may execute this statement before running EXPLAIN ANALYZE.",
            false,
        ));
    }
    if sql.len() > 8 * 1024 * 1024 {
        return Err(AppError::new(
            "explain_sql",
            "The SQL statement exceeds 8 MiB.",
            false,
        ));
    }
    Ok(())
}

pub(crate) fn cancelled() -> AppError {
    AppError::new(
        "explain_cancelled",
        "The execution plan was cancelled. The session was closed.",
        true,
    )
}

pub(crate) fn timed_out(limit: std::time::Duration) -> AppError {
    AppError::new(
        "explain_timeout",
        format!(
            "The execution plan exceeded its {}-second time limit. The session was closed.",
            limit.as_secs()
        ),
        true,
    )
}

pub(crate) fn explain_sql(sql: &str, mode: ExplainMode) -> Result<String, AppError> {
    validate_single_query(sql)?;
    let analyze = if mode == ExplainMode::Analyze {
        ", ANALYZE TRUE"
    } else {
        ""
    };
    Ok(format!(
        "EXPLAIN (FORMAT JSON, VERBOSE TRUE{analyze})\n{sql}"
    ))
}

pub(crate) async fn query_plan(
    client: &Client,
    sql: &str,
    mode: ExplainMode,
) -> Result<ExplainPlan, AppError> {
    let result = client.simple_query(sql).await.map_err(|error| {
        error.as_db_error().map_or_else(
            || {
                AppError::new(
                    "explain_connection",
                    "The connection ended while reading the execution plan.",
                    true,
                )
            },
            |error| AppError::new("explain_sql", error.message(), false),
        )
    })?;
    let payload = result
        .iter()
        .find_map(|item| match item {
            SimpleQueryMessage::Row(row) => row.get(0),
            _ => None,
        })
        .filter(|text| text.len() <= 4 * 1024 * 1024)
        .and_then(|text| serde_json::from_str::<Vec<Payload>>(text).ok())
        .and_then(|items| items.into_iter().next())
        .ok_or_else(|| {
            AppError::new(
                "explain_plan",
                "PostgreSQL returned an unavailable or oversized JSON plan.",
                false,
            )
        })?;
    Ok(ExplainPlan {
        root: payload.plan,
        planning_time: payload.planning_time,
        execution_time: payload.execution_time,
        analyzed: mode == ExplainMode::Analyze,
        session_status: SessionStatus::Unknown,
    })
}
