use crate::error::AppError;
use rusqlite::Connection;
use std::path::Path;

pub fn sqlite_error(_: rusqlite::Error) -> AppError {
    AppError::new(
        "storage",
        "RowQuill could not read or update local storage.",
        true,
    )
}

pub fn open(path: &Path) -> Result<Connection, AppError> {
    let mut connection = Connection::open(path).map_err(sqlite_error)?;
    connection
        .busy_timeout(std::time::Duration::from_secs(2))
        .map_err(sqlite_error)?;
    let migration = connection.transaction().map_err(sqlite_error)?;
    let version: u32 = migration
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    if version > 9 {
        return Err(AppError::new(
            "storage_version",
            "This workspace was created by a newer version of RowQuill.",
            false,
        ));
    }
    if version == 0 {
        migration
            .execute_batch(include_str!("../migrations/001_init.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 2 {
        migration
            .execute_batch(include_str!("../migrations/002_workspace.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 3 {
        migration
            .execute_batch(include_str!("../migrations/003_productivity.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 4 {
        migration
            .execute_batch(include_str!("../migrations/004_plans.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 5 {
        migration
            .execute_batch(include_str!("../migrations/005_favorites.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 6 {
        migration
            .execute_batch(include_str!("../migrations/006_productivity_tools.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 7 {
        migration
            .execute_batch(include_str!("../migrations/007_safety.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 8 {
        migration
            .execute_batch(include_str!("../migrations/008_views.sql"))
            .map_err(sqlite_error)?;
    }
    if version < 9 {
        migration
            .execute_batch(include_str!("../migrations/009_designs.sql"))
            .map_err(sqlite_error)?;
    }
    migration.commit().map_err(sqlite_error)?;
    Ok(connection)
}
