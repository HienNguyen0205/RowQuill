use crate::{error::AppError, profiles::Engine, storage::sqlite_error};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryTemplate {
    pub id: String,
    pub name: String,
    pub group: String,
    pub engine: Option<Engine>,
    pub sql: String,
    pub shortcut: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum TemplateChange {
    Save { template: QueryTemplate },
    Delete { id: String },
}

fn invalid() -> AppError {
    AppError::new(
        "template_invalid",
        "Enter a valid name, group and SQL for the template.",
        false,
    )
}

pub(crate) fn access(
    db: &mut Connection,
    change: Option<TemplateChange>,
) -> Result<Vec<QueryTemplate>, AppError> {
    let tx = db.transaction().map_err(sqlite_error)?;
    if let Some(change) = change {
        match change {
            TemplateChange::Save { mut template } => {
                template.name = template.name.trim().to_owned();
                template.group = template.group.trim().to_owned();
                if uuid::Uuid::parse_str(&template.id).is_err()
                    || template.name.is_empty()
                    || template.name.chars().count() > 80
                    || template.group.chars().count() > 80
                    || template.sql.trim().is_empty()
                    || template.sql.len() > 256 * 1024
                    || template
                        .shortcut
                        .as_ref()
                        .is_some_and(|value| value.len() > 50)
                {
                    return Err(invalid());
                }
                let count: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM query_templates WHERE id != ?1",
                        [&template.id],
                        |row| row.get(0),
                    )
                    .map_err(sqlite_error)?;
                if count >= 200 {
                    return Err(AppError::new(
                        "template_limit",
                        "The workspace already has 200 query templates.",
                        false,
                    ));
                }
                let json = serde_json::to_string(&template).map_err(|_| invalid())?;
                tx.execute("INSERT INTO query_templates (id,template_json) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET template_json=excluded.template_json", params![template.id, json]).map_err(sqlite_error)?;
            }
            TemplateChange::Delete { id } => {
                tx.execute("DELETE FROM query_templates WHERE id=?1", params![id])
                    .map_err(sqlite_error)?;
            }
        }
    }
    let items = {
        let mut statement = tx
            .prepare("SELECT template_json FROM query_templates ORDER BY id")
            .map_err(sqlite_error)?;
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_error)?
            .map(|row| serde_json::from_str(&row.map_err(sqlite_error)?).map_err(|_| invalid()))
            .collect::<Result<Vec<QueryTemplate>, _>>()?
    };
    tx.commit().map_err(sqlite_error)?;
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e06_templates_round_trip_and_reject_invalid_entries() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../migrations/002_workspace.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/006_productivity_tools.sql"))
            .unwrap();
        let template = |name: &str, sql: &str| QueryTemplate {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            group: " Báo cáo ".into(),
            engine: Some(Engine::Mysql),
            sql: sql.into(),
            shortcut: Some("Ctrl+Alt+K".into()),
        };
        let mut save = |template| access(&mut db, Some(TemplateChange::Save { template }));
        let mut builtin = template("Browse", "SELECT 1");
        builtin.id = "builtin-browse".into();
        for invalid in [builtin, template(" ", "SELECT 1"), template("a", " \n")] {
            assert_eq!(save(invalid).err().unwrap().code, "template_invalid");
        }
        let item = template(" Đơn hàng ", "SELECT * FROM {{table}} WHERE id = :id");
        let id = item.id.clone();
        let saved = save(item).unwrap();
        assert_eq!(
            (saved[0].name.as_str(), saved[0].group.as_str()),
            ("Đơn hàng", "Báo cáo")
        );
        assert_eq!(saved[0].sql, "SELECT * FROM {{table}} WHERE id = :id");
        for index in 1..200 {
            save(template(&format!("t{index}"), "SELECT 1")).unwrap();
        }
        assert_eq!(
            save(template("one more", "SELECT 1")).err().unwrap().code,
            "template_limit"
        );
        let mut edited = template("Renamed", "SELECT 2");
        edited.id.clone_from(&id);
        assert_eq!(save(edited).unwrap().len(), 200);
        assert_eq!(
            access(&mut db, Some(TemplateChange::Delete { id }))
                .unwrap()
                .len(),
            199
        );
    }
}
