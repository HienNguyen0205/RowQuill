use crate::{
    error::AppError,
    profiles::Engine,
    sql_parameters::{self, ParameterValues},
    storage::sqlite_error,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParameterPreset {
    id: String,
    name: String,
    values: ParameterValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub(crate) enum PresetChange {
    Save {
        name: String,
        values: ParameterValues,
        sensitive: Vec<String>,
    },
    Duplicate {
        id: String,
        name: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
}

fn unavailable() -> AppError {
    AppError::new(
        "preset_missing",
        "The preset is unavailable for this SQL and connection.",
        false,
    )
}

fn contains_secret(sql: &str, names: &[String]) -> bool {
    let secrets = [
        "password",
        "passwd",
        "identified",
        "secret",
        "apikey",
        "api_key",
        "access_token",
        "refresh_token",
        "private_key",
        "authorization",
        "credential",
    ];
    let lower = sql.to_ascii_lowercase();
    lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| {
            secrets.contains(&word)
                || ["_password", "_secret", "_token", "_keyring"]
                    .iter()
                    .any(|suffix| word.ends_with(suffix))
        })
        || lower
            .split_ascii_whitespace()
            .any(|part| part.contains("://") && part.contains('@'))
        || names.iter().any(|name| {
            let lower = name.to_ascii_lowercase();
            lower.starts_with("rq_key_") || secrets.iter().any(|secret| lower.contains(secret))
        })
}

fn preset_key(engine: Engine, sql: &str, names: &[String]) -> String {
    serde_json::json!([engine, sql.replace("\r\n", "\n").replace('\r', "\n"), names]).to_string()
}

fn name_pair(name: &str) -> Result<(&str, String), AppError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(AppError::new(
            "preset_name",
            "Enter a preset name with 1 to 64 characters.",
            false,
        ));
    }
    Ok((name, name.to_lowercase()))
}

fn decode(text: &str) -> Result<ParameterValues, AppError> {
    serde_json::from_str(text).map_err(|_| unavailable())
}

pub(crate) fn access(
    db: &mut Connection,
    profile: &str,
    engine: Engine,
    sql: &str,
    change: Option<PresetChange>,
) -> Result<Vec<ParameterPreset>, AppError> {
    let names = sql_parameters::names(sql, engine)?;
    if names.is_empty() || contains_secret(sql, &names) {
        if change.is_none() {
            return Ok(Vec::new());
        }
        return Err(AppError::new(
            "preset_sensitive",
            "Presets are unavailable for sensitive query parameters.",
            false,
        ));
    }
    let scope = preset_key(engine, sql, &names);
    let tx = db.transaction().map_err(sqlite_error)?;
    if let Some(change) = change {
        let add = |name: &str, json: String| -> Result<(), AppError> {
            let (name, normalized) = name_pair(name)?;
            let count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM parameter_presets WHERE profile_id=?1 AND scope_key=?2",
                    params![profile, scope],
                    |row| row.get(0),
                )
                .map_err(sqlite_error)?;
            if count >= 20 {
                return Err(AppError::new(
                    "preset_limit",
                    "This query already has 20 parameter presets.",
                    false,
                ));
            }
            let changed = tx.execute(
                "INSERT INTO parameter_presets (id,profile_id,scope_key,name,name_key,values_json) VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(profile_id,scope_key,name_key) DO NOTHING",
                params![uuid::Uuid::new_v4().to_string(), profile, scope, name, normalized, json],
            ).map_err(sqlite_error)?;
            if changed == 0 {
                return Err(AppError::new(
                    "preset_duplicate",
                    "A preset with that name already exists for this query.",
                    false,
                ));
            }
            Ok(())
        };
        match change {
            PresetChange::Save {
                name,
                values,
                sensitive,
            } => {
                if !sensitive.is_empty() {
                    return Err(AppError::new(
                        "preset_sensitive",
                        "Presets are unavailable for sensitive query parameters.",
                        false,
                    ));
                }
                if values.len() != names.len()
                    || names.iter().any(|name| !values.contains_key(name))
                {
                    return Err(unavailable());
                }
                for value in values.values() {
                    sql_parameters::literal(engine, value)?;
                }
                add(
                    &name,
                    serde_json::to_string(&values).map_err(|_| unavailable())?,
                )?;
            }
            PresetChange::Duplicate { id, name } => {
                let json: String = tx.query_row(
                    "SELECT values_json FROM parameter_presets WHERE id=?1 AND profile_id=?2 AND scope_key=?3",
                    params![id, profile, scope], |row| row.get(0),
                ).map_err(|error| match error { rusqlite::Error::QueryReturnedNoRows => unavailable(), _ => sqlite_error(error) })?;
                add(&name, json)?;
            }
            PresetChange::Rename { id, name } => {
                let (name, key) = name_pair(&name)?;
                let changed = tx.execute(
                    "UPDATE OR IGNORE parameter_presets SET name=?1,name_key=?2 WHERE id=?3 AND profile_id=?4 AND scope_key=?5",
                    params![name, key, id, profile, scope],
                ).map_err(sqlite_error)?;
                if changed == 0 {
                    return Err(AppError::new(
                        "preset_duplicate",
                        "The name is taken or the preset no longer exists.",
                        false,
                    ));
                }
            }
            PresetChange::Delete { id } => {
                tx.execute(
                    "DELETE FROM parameter_presets WHERE id=?1 AND profile_id=?2 AND scope_key=?3",
                    params![id, profile, scope],
                )
                .map_err(sqlite_error)?;
            }
        }
    }
    let rows = {
        let mut statement = tx.prepare("SELECT id,name,values_json FROM parameter_presets WHERE profile_id=?1 AND scope_key=?2 ORDER BY name_key,id").map_err(sqlite_error)?;
        statement
            .query_map(params![profile, scope], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?))
            })
            .map_err(sqlite_error)?
            .map(|row| {
                let (id, name, values) = row.map_err(sqlite_error)?;
                Ok(ParameterPreset {
                    id,
                    name,
                    values: decode(&values)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?
    };
    tx.commit().map_err(sqlite_error)?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_parameters::ParameterValue;

    #[test]
    fn e05_preset_key_and_typed_roundtrip() {
        let names = vec!["?1".into()];
        assert_ne!(
            preset_key(Engine::Sqlite, "SELECT ?, a", &names),
            preset_key(Engine::Sqlite, "SELECT a, ?", &names)
        );
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../migrations/002_workspace.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/006_productivity_tools.sql"))
            .unwrap();
        let values = [
            (
                "a".into(),
                ParameterValue::Text {
                    value: "007".into(),
                },
            ),
            ("b".into(), ParameterValue::Number { value: "7".into() }),
            ("c".into(), ParameterValue::Null),
        ]
        .into();
        let sql = "SELECT :a,\r\n :b, :c";
        access(
            &mut db,
            "first",
            Engine::Sqlite,
            sql,
            Some(PresetChange::Save {
                name: "A".into(),
                values,
                sensitive: vec![],
            }),
        )
        .unwrap();
        let saved = access(
            &mut db,
            "first",
            Engine::Sqlite,
            &sql.replace("\r\n", "\n"),
            None,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&saved[0].values).unwrap()["a"]["value"],
            "007"
        );
        assert!(matches!(saved[0].values["c"], ParameterValue::Null));
        assert!(
            access(&mut db, "other", Engine::Sqlite, sql, None)
                .unwrap()
                .is_empty()
        );
        assert!(
            access(&mut db, "first", Engine::Sqlite, "SELECT :b, :a, :c", None)
                .unwrap()
                .is_empty()
        );
        assert!(contains_secret("SELECT :access_token", &[]));
    }

    #[test]
    fn e05_presets_enforce_names_limits_and_sensitive_values() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../migrations/002_workspace.sql"))
            .unwrap();
        db.execute_batch(include_str!("../migrations/006_productivity_tools.sql"))
            .unwrap();
        let sql = "SELECT :a";
        let save = |name: &str, sensitive: &[&str]| PresetChange::Save {
            name: name.into(),
            values: [("a".to_owned(), ParameterValue::Null)].into(),
            sensitive: sensitive.iter().map(|name| (*name).to_owned()).collect(),
        };
        let mut change = |sql: &str, change| {
            access(&mut db, "p", Engine::Postgres, sql, Some(change)).map_err(|error| error.code)
        };
        assert_eq!(change(sql, save(" ", &[])).unwrap_err(), "preset_name");
        assert_eq!(
            change(sql, save(&"ă".repeat(65), &[])).unwrap_err(),
            "preset_name"
        );
        assert_eq!(
            change(sql, save("a", &["a"])).unwrap_err(),
            "preset_sensitive"
        );
        assert_eq!(
            change("SELECT :password", save("a", &[])).unwrap_err(),
            "preset_sensitive"
        );
        for index in 1..=20 {
            change(sql, save(&format!("Bộ {index}"), &[])).unwrap();
        }
        assert_eq!(change(sql, save("Bộ 21", &[])).unwrap_err(), "preset_limit");
        let id = change(sql, PresetChange::Delete { id: String::new() }).unwrap()[0]
            .id
            .clone();
        assert_eq!(
            change(
                sql,
                PresetChange::Duplicate {
                    id: id.clone(),
                    name: "x".into()
                }
            )
            .unwrap_err(),
            "preset_limit"
        );
        assert_eq!(
            change(
                sql,
                PresetChange::Rename {
                    id: id.clone(),
                    name: "BỘ 2".into()
                }
            )
            .unwrap_err(),
            "preset_duplicate"
        );
        assert_eq!(change(sql, PresetChange::Delete { id }).unwrap().len(), 19);
        assert_eq!(
            change(sql, save("bộ 2", &[])).unwrap_err(),
            "preset_duplicate"
        );
    }
}
