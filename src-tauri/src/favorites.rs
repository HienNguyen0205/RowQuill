use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
    profiles::Engine,
    storage::sqlite_error,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GridPins {
    pub object: ObjectRef,
    pub columns: Vec<String>,
}

#[derive(Serialize)]
pub struct GridPreferences {
    pub favorites: Vec<ObjectRef>,
    pub pins: Vec<GridPins>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FavoriteAction {
    Toggle,
    Earlier,
    Later,
}

pub(crate) fn favorite_key(engine: Engine, object: &ObjectRef, signature: &str) -> String {
    serde_json::json!([
        object.connection_id,
        engine,
        object.database,
        object.schema,
        object.kind,
        object.name,
        signature
    ])
    .to_string()
}

fn key(engine: Engine, object: &ObjectRef) -> String {
    favorite_key(
        engine,
        object,
        if object.kind == ObjectKind::Function {
            object.data_type.as_deref().unwrap_or_default()
        } else {
            ""
        },
    )
}

fn invalid() -> AppError {
    AppError::new(
        "favorite_invalid",
        "Choose an object from the database explorer.",
        false,
    )
}

fn validate(object: &ObjectRef) -> Result<(), AppError> {
    if !matches!(
        object.kind,
        ObjectKind::Table | ObjectKind::View | ObjectKind::Function
    ) || object.relation.is_some()
        || object.name.is_empty()
        || object.schema.as_deref().is_none_or(str::is_empty)
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn list(db: &Connection) -> Result<GridPreferences, AppError> {
    fn rows<T: serde::de::DeserializeOwned>(
        db: &Connection,
        sql: &str,
    ) -> Result<Vec<T>, AppError> {
        let mut statement = db.prepare(sql).map_err(sqlite_error)?;
        let stored = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_error)?;
        stored
            .map(|row| serde_json::from_str(&row.map_err(sqlite_error)?).map_err(|_| invalid()))
            .collect()
    }
    Ok(GridPreferences {
        favorites: rows(
            db,
            "SELECT object_json FROM favorites ORDER BY profile_id, position, object_key",
        )?,
        pins: rows(
            db,
            "SELECT columns_json FROM grid_pins ORDER BY profile_id, object_key",
        )?,
    })
}

pub(crate) fn change(
    db: &mut Connection,
    engine: Engine,
    object: &ObjectRef,
    action: FavoriteAction,
) -> Result<GridPreferences, AppError> {
    validate(object)?;
    let object_key = key(engine, object);
    let tx = db.transaction().map_err(sqlite_error)?;
    let mut objects: Vec<(String, String)> = {
        let mut query = tx.prepare("SELECT object_key, object_json FROM favorites WHERE profile_id = ?1 ORDER BY position").map_err(sqlite_error)?;
        query
            .query_map([&object.connection_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(sqlite_error)?
            .collect::<Result<_, _>>()
            .map_err(sqlite_error)?
    };
    let index = objects.iter().position(|(stored, _)| stored == &object_key);
    match (action, index) {
        (FavoriteAction::Toggle, Some(index)) => {
            objects.remove(index);
        }
        (FavoriteAction::Toggle, None) if objects.len() < 100 => {
            let json = serde_json::to_string(object).map_err(|_| invalid())?;
            if json.len() > 16_384 {
                return Err(invalid());
            }
            objects.push((object_key, json));
        }
        (FavoriteAction::Toggle, None) => {
            return Err(AppError::new(
                "favorite_limit",
                "A connection can have up to 100 favorites.",
                false,
            ));
        }
        (FavoriteAction::Earlier, Some(index)) if index > 0 => objects.swap(index, index - 1),
        (FavoriteAction::Later, Some(index)) if index + 1 < objects.len() => {
            objects.swap(index, index + 1)
        }
        _ => (),
    }
    tx.execute(
        "DELETE FROM favorites WHERE profile_id = ?1",
        [&object.connection_id],
    )
    .map_err(sqlite_error)?;
    for (position, (key, json)) in objects.iter().enumerate() {
        tx.execute(
            "INSERT INTO favorites VALUES (?1, ?2, ?3, ?4)",
            params![object.connection_id, key, json, position as i64],
        )
        .map_err(sqlite_error)?;
    }
    let preferences = list(&tx)?;
    tx.commit().map_err(sqlite_error)?;
    Ok(preferences)
}

pub(crate) fn save_pins(
    db: &Connection,
    engine: Engine,
    pins: &GridPins,
) -> Result<GridPreferences, AppError> {
    validate(&pins.object)?;
    let object_key = key(engine, &pins.object);
    if pins.columns.len() > 3
        || pins.columns.iter().enumerate().any(|(index, name)| {
            name.is_empty() || name.len() > 1024 || pins.columns[..index].contains(name)
        })
    {
        return Err(invalid());
    }
    if pins.columns.is_empty() {
        db.execute(
            "DELETE FROM grid_pins WHERE profile_id = ?1 AND object_key = ?2",
            params![pins.object.connection_id, object_key],
        )
        .map_err(sqlite_error)?;
    } else {
        let json = serde_json::to_string(pins).map_err(|_| invalid())?;
        db.execute("INSERT INTO grid_pins VALUES (?1, ?2, ?3) ON CONFLICT(profile_id, object_key) DO UPDATE SET columns_json = excluded.columns_json",
            params![pins.object.connection_id, object_key, json]).map_err(sqlite_error)?;
    }
    list(db)
}

pub(crate) fn clear(db: &Connection, id: &str) -> Result<(), AppError> {
    for table in ["favorites", "grid_pins", "diagram_layouts", "query_designs"] {
        db.execute(&format!("DELETE FROM {table} WHERE profile_id = ?1"), [id])
            .map_err(sqlite_error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g06_favorite_key_and_transactions() {
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("workspace.sqlite");
        let mut db = crate::storage::open(&file).unwrap();
        let mut object = ObjectRef {
            connection_id: "p".into(),
            database: "db".into(),
            schema: Some("sales".into()),
            kind: ObjectKind::Function,
            name: "report".into(),
            relation: None,
            data_type: Some("int".into()),
        };
        assert_ne!(
            favorite_key(Engine::Postgres, &object, "int"),
            favorite_key(Engine::Postgres, &object, "text")
        );
        for index in 0..100 {
            object.name = format!("report{index}");
            change(&mut db, Engine::Postgres, &object, FavoriteAction::Toggle).unwrap();
        }
        change(&mut db, Engine::Postgres, &object, FavoriteAction::Earlier).unwrap();
        object.name = "extra".into();
        assert!(
            matches!(change(&mut db, Engine::Postgres, &object, FavoriteAction::Toggle), Err(error) if error.code == "favorite_limit")
        );
        drop(db);
        let db = crate::storage::open(&file).unwrap();
        let saved = list(&db).unwrap().favorites;
        assert_eq!(saved.len(), 100);
        assert_eq!(saved[98].name, "report99");
        clear(&db, "p").unwrap();
        assert!(list(&db).unwrap().favorites.is_empty());
    }
}
