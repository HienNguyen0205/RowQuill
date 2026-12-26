use crate::error::AppError;
use rusqlite::Connection;
use std::path::Path;

pub fn sqlite_error(_: rusqlite::Error) -> AppError {
    AppError::new(
        "storage",
        "Rowquill could not read or update local storage.",
        true,
    )
}

pub fn open(path: &Path) -> Result<Connection, AppError> {
    let mut connection = Connection::open(path).map_err(sqlite_error)?;
    let migration = connection.transaction().map_err(sqlite_error)?;
    let version: u32 = migration
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(sqlite_error)?;
    match version {
        0 => migration
            .execute_batch(include_str!("../migrations/001_init.sql"))
            .map_err(sqlite_error)?,
        1 => (),
        _ => {
            return Err(AppError::new(
                "storage_version",
                "This workspace was created by a newer version of Rowquill.",
                false,
            ));
        }
    }
    migration.commit().map_err(sqlite_error)?;
    Ok(connection)
}
