// Local storage and URL policy supplied to the shared design API.
use rusqlite::{Connection, Transaction};

pub(crate) const PROJECT_TABLES: &[&str] = &[];

pub(crate) fn check_database(conn: &Connection) -> Result<(), String> {
    if conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='workspace_projects')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|e| e.to_string())?
    {
        return Err("Use a local data directory, not a service workspace database".into());
    }
    Ok(())
}
pub(crate) fn migrate(_: &Connection) -> Result<(), String> {
    Ok(())
}
pub(crate) fn record_creation(_: &Transaction<'_>, _: &str) -> Result<(), String> {
    Ok(())
}
pub(crate) fn origin(_: &crate::AppState) -> Option<String> {
    None
}

pub(crate) fn check_transfer_target(
    _: &crate::AppState,
    _: &str,
    _: &axum::http::HeaderMap,
) -> Result<(), (axum::http::StatusCode, String)> {
    Ok(())
}
