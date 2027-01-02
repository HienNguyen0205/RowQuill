use crate::{
    console_safety::require_refresh_select,
    error::AppError,
    profiles::{ConnectionProfile, Engine, Profiles},
    storage::sqlite_error,
    targets::TargetIdentity,
    workspace::{Workspace, mentions_password},
    write_policy::Safety,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const WIDGET_LIMIT: u32 = 12;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ChartKind {
    Line,
    Bar,
    Pie,
    Scatter,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Aggregate {
    None,
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ChartSort {
    Source,
    Asc,
    Desc,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ChartSpec {
    kind: ChartKind,
    x: u16,
    y: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    series: Option<u16>,
    aggregate: Aggregate,
    sort: ChartSort,
}

#[derive(Clone, Deserialize, Serialize)]
struct Measure {
    column: u16,
    aggregate: Aggregate,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct PivotSpec {
    rows: Vec<u16>,
    columns: Vec<u16>,
    measures: Vec<Measure>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum WidgetView {
    Table,
    Chart { spec: ChartSpec },
    Pivot { spec: PivotSpec },
}

impl WidgetView {
    fn validate(&self) -> Result<(), AppError> {
        if let Self::Pivot { spec } = self
            && (spec.rows.len() > 3
                || spec.columns.len() > 2
                || !(1..=5).contains(&spec.measures.len())
                || spec
                    .measures
                    .iter()
                    .any(|measure| matches!(measure.aggregate, Aggregate::None)))
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(crate) struct GridRect {
    width: u8,
    height: u8,
}

impl GridRect {
    fn validate(self) -> Result<(), AppError> {
        if (1..=2).contains(&self.width) && (1..=4).contains(&self.height) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredWidget {
    version: u8,
    name: String,
    pub(crate) profile_id: String,
    pub(crate) engine: Engine,
    pub(crate) target: TargetIdentity,
    pub(crate) sql: String,
    view: WidgetView,
    grid_rect: GridRect,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WidgetSummary {
    id: String,
    name: String,
    profile_id: String,
    engine: Engine,
    view: WidgetView,
    grid_rect: GridRect,
    needs_relink: bool,
}

#[derive(Serialize)]
pub(crate) struct Dashboard {
    id: String,
    name: String,
    revision: u32,
    widgets: Vec<WidgetSummary>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum DashboardChange {
    Create {
        name: String,
    },
    Rename {
        id: String,
        revision: u32,
        name: String,
    },
    Delete {
        id: String,
        revision: u32,
    },
    AddWidget {
        id: String,
        revision: u32,
        name: String,
        profile_id: String,
        sql: String,
        view: WidgetView,
    },
    EditWidget {
        id: String,
        revision: u32,
        widget_id: String,
        name: String,
        grid_rect: GridRect,
    },
    MoveWidget {
        id: String,
        revision: u32,
        widget_id: String,
        position: usize,
    },
    RemoveWidget {
        id: String,
        revision: u32,
        widget_id: String,
    },
    RelinkWidget {
        id: String,
        revision: u32,
        widget_id: String,
        profile_id: String,
    },
}

fn invalid() -> AppError {
    AppError::new(
        "dashboard_invalid",
        "The dashboard configuration is invalid.",
        false,
    )
}

fn name(value: String) -> Result<String, AppError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 100 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(value.into())
}

pub(crate) fn needs_relink() -> AppError {
    AppError::new(
        "dashboard_relink",
        "Relink this widget to a verified connection.",
        false,
    )
}

fn parse_widget(value: &str) -> Result<StoredWidget, AppError> {
    let widget: StoredWidget = serde_json::from_str(value).map_err(|_| invalid())?;
    if widget.version != 1 {
        return Err(invalid());
    }
    widget.view.validate()?;
    widget.grid_rect.validate()?;
    Ok(widget)
}

fn load(db: &Connection, id: &str, widget_id: &str) -> Result<StoredWidget, AppError> {
    let json: String = db
        .query_row(
            "SELECT widget_json FROM widgets WHERE dashboard_id=?1 AND id=?2",
            params![id, widget_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_error)?
        .ok_or_else(invalid)?;
    parse_widget(&json)
}

pub(crate) fn by_id(workspace: &Workspace, widget_id: &str) -> Result<StoredWidget, AppError> {
    let json: String = workspace
        .db()?
        .query_row(
            "SELECT widget_json FROM widgets WHERE id=?1",
            [widget_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_error)?
        .ok_or_else(invalid)?;
    parse_widget(&json)
}

fn encode(widget: &StoredWidget) -> Result<String, AppError> {
    serde_json::to_string(widget).map_err(|_| invalid())
}

fn stored_link(
    workspace: &Workspace,
    safety: &Safety,
    profile: &ConnectionProfile,
    sql: &str,
) -> Result<TargetIdentity, AppError> {
    if !profile.save_history || mentions_password(sql) {
        return Err(AppError::new(
            "dashboard_save_disabled",
            "Allow query history on this connection and remove sensitive material from the SQL before saving a widget.",
            false,
        ));
    }
    workspace
        .masking_lease(&profile.id)?
        .ensure_unmasked("Dashboard SQL cannot be saved while data masking is enabled.")?;
    require_refresh_select(profile.engine, sql)?;
    safety.verified_refresh_target(profile)
}

pub(crate) fn list(
    workspace: &Workspace,
    profiles: &Profiles,
    safety: &Safety,
) -> Result<Vec<Dashboard>, AppError> {
    let records = {
        let db = workspace.db()?;
        let mut dashboards = db
            .prepare("SELECT id,name,revision FROM dashboards ORDER BY name,id")
            .map_err(sqlite_error)?;
        let mut widgets = db
            .prepare(
                "SELECT id,widget_json FROM widgets WHERE dashboard_id=?1 ORDER BY position,id",
            )
            .map_err(sqlite_error)?;
        dashboards
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, u32>(2)?,
                ))
            })
            .map_err(sqlite_error)?
            .map(|record| {
                let (id, name, revision) = record.map_err(sqlite_error)?;
                let records = widgets
                    .query_map([&id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(sqlite_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(sqlite_error)?;
                Ok((id, name, revision, records))
            })
            .collect::<Result<Vec<_>, AppError>>()?
    };
    records
        .into_iter()
        .map(|(id, name, revision, records)| {
            let widgets = records
                .into_iter()
                .map(|(id, json)| {
                    let widget = parse_widget(&json)?;
                    let linked = profiles.get(&widget.profile_id).is_ok_and(|profile| {
                        safety
                            .verified_refresh_target(&profile)
                            .is_ok_and(|target| target == widget.target)
                    });
                    Ok(WidgetSummary {
                        id,
                        name: widget.name,
                        profile_id: widget.profile_id,
                        engine: widget.engine,
                        view: widget.view,
                        grid_rect: widget.grid_rect,
                        needs_relink: !linked,
                    })
                })
                .collect::<Result<Vec<_>, AppError>>()?;
            Ok(Dashboard {
                id,
                name,
                revision,
                widgets,
            })
        })
        .collect()
}

pub(crate) fn change(
    workspace: &Workspace,
    profiles: &Profiles,
    safety: &Safety,
    change: DashboardChange,
) -> Result<(), AppError> {
    let (id, revision) = match &change {
        DashboardChange::Create { name: title } => {
            workspace
                .db()?
                .execute(
                    "INSERT INTO dashboards(id,name) VALUES(?1,?2)",
                    params![Uuid::new_v4().to_string(), name(title.clone())?],
                )
                .map_err(sqlite_error)?;
            return Ok(());
        }
        DashboardChange::Rename { id, revision, .. }
        | DashboardChange::Delete { id, revision }
        | DashboardChange::AddWidget { id, revision, .. }
        | DashboardChange::EditWidget { id, revision, .. }
        | DashboardChange::MoveWidget { id, revision, .. }
        | DashboardChange::RemoveWidget { id, revision, .. }
        | DashboardChange::RelinkWidget { id, revision, .. } => (id.clone(), *revision),
    };
    let link = match &change {
        DashboardChange::AddWidget {
            profile_id, sql, ..
        } => {
            let profile = profiles.get(profile_id)?;
            let target = stored_link(workspace, safety, &profile, sql)?;
            Some((profile, target))
        }
        DashboardChange::RelinkWidget {
            widget_id,
            profile_id,
            ..
        } => {
            let existing = load(&*workspace.db()?, &id, widget_id)?;
            let profile = profiles.get(profile_id)?;
            if profile.engine != existing.engine {
                return Err(invalid());
            }
            let target = stored_link(workspace, safety, &profile, &existing.sql)?;
            Some((profile, target))
        }
        _ => None,
    };
    let mut db = workspace.db()?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sqlite_error)?;
    if tx
        .execute(
            "UPDATE dashboards SET revision=revision+1 WHERE id=?1 AND revision=?2",
            params![id, revision],
        )
        .map_err(sqlite_error)?
        != 1
    {
        return Err(AppError::new(
            "dashboard_changed",
            "The dashboard changed. Reopen it and try again.",
            true,
        ));
    }
    match change {
        DashboardChange::Create { .. } => unreachable!(),
        DashboardChange::Rename { name: title, .. } => {
            tx.execute(
                "UPDATE dashboards SET name=?2 WHERE id=?1",
                params![id, name(title)?],
            )
            .map_err(sqlite_error)?;
        }
        DashboardChange::Delete { .. } => {
            tx.execute("DELETE FROM widgets WHERE dashboard_id=?1", [&id])
                .map_err(sqlite_error)?;
            tx.execute("DELETE FROM dashboards WHERE id=?1", [&id])
                .map_err(sqlite_error)?;
        }
        DashboardChange::AddWidget {
            name: title,
            sql,
            view,
            ..
        } => {
            let count: u32 = tx
                .query_row(
                    "SELECT count(*) FROM widgets WHERE dashboard_id=?1",
                    [&id],
                    |row| row.get(0),
                )
                .map_err(sqlite_error)?;
            if count >= WIDGET_LIMIT {
                return Err(AppError::new(
                    "dashboard_limit",
                    "A dashboard can have up to 12 widgets.",
                    false,
                ));
            }
            view.validate()?;
            let (profile, target) = link.ok_or_else(invalid)?;
            let widget = StoredWidget {
                version: 1,
                name: name(title)?,
                profile_id: profile.id,
                engine: profile.engine,
                sql,
                target,
                view,
                grid_rect: GridRect {
                    width: 1,
                    height: 2,
                },
            };
            tx.execute(
                "INSERT INTO widgets(id,dashboard_id,position,widget_json) VALUES (?1,?2,?3,?4)",
                params![Uuid::new_v4().to_string(), id, count, encode(&widget)?],
            )
            .map_err(sqlite_error)?;
        }
        DashboardChange::EditWidget {
            widget_id,
            name: title,
            grid_rect,
            ..
        } => {
            let mut widget = load(&tx, &id, &widget_id)?;
            grid_rect.validate()?;
            widget.name = name(title)?;
            widget.grid_rect = grid_rect;
            tx.execute(
                "UPDATE widgets SET widget_json=?2 WHERE id=?1",
                params![widget_id, encode(&widget)?],
            )
            .map_err(sqlite_error)?;
        }
        DashboardChange::MoveWidget {
            widget_id,
            position,
            ..
        } => {
            let mut list = widget_order(&tx, &id)?;
            let from = list
                .iter()
                .position(|candidate| candidate == &widget_id)
                .ok_or_else(invalid)?;
            if position >= list.len() {
                return Err(invalid());
            }
            list.remove(from);
            list.insert(position, widget_id);
            update_order(&tx, list)?;
        }
        DashboardChange::RemoveWidget { widget_id, .. } => {
            if tx
                .execute(
                    "DELETE FROM widgets WHERE dashboard_id=?1 AND id=?2",
                    params![id, widget_id],
                )
                .map_err(sqlite_error)?
                != 1
            {
                return Err(invalid());
            }
            update_order(&tx, widget_order(&tx, &id)?)?;
        }
        DashboardChange::RelinkWidget { widget_id, .. } => {
            let mut widget = load(&tx, &id, &widget_id)?;
            let (profile, target) = link.ok_or_else(invalid)?;
            widget.profile_id = profile.id;
            widget.target = target;
            tx.execute(
                "UPDATE widgets SET widget_json=?2 WHERE id=?1",
                params![widget_id, encode(&widget)?],
            )
            .map_err(sqlite_error)?;
        }
    };
    tx.commit().map_err(sqlite_error)
}

fn widget_order(db: &Connection, id: &str) -> Result<Vec<String>, AppError> {
    db.prepare("SELECT id FROM widgets WHERE dashboard_id=?1 ORDER BY position,id")
        .map_err(sqlite_error)?
        .query_map([id], |row| row.get(0))
        .map_err(sqlite_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite_error)
}

fn update_order(db: &Connection, ids: Vec<String>) -> Result<(), AppError> {
    let mut move_widget = db
        .prepare("UPDATE widgets SET position=?2 WHERE id=?1")
        .map_err(sqlite_error)?;
    for (position, id) in ids.into_iter().enumerate() {
        move_widget
            .execute(params![id, position as u32])
            .map_err(sqlite_error)?;
    }
    Ok(())
}
