//! Product feedback is stored independently of project history and snapshots.
use crate::auth::State;
use crate::{db::now_secs, AppState};
use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Deserialize)]
pub(crate) struct Submission {
    category: String,
    message: String,
    project_id: Option<String>,
}
#[derive(Serialize)]
struct Feedback {
    id: i64,
    created_at: i64,
    category: String,
    message: String,
    project_id: Option<String>,
}
#[derive(Deserialize)]
pub(crate) struct ListQuery {
    limit: Option<u32>,
    before_id: Option<i64>,
    project_id: Option<String>,
}
fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

pub(crate) async fn submit(
    State(state): State<AppState>,
    Json(input): Json<Submission>,
) -> Response {
    let message = input.message.trim();
    if message.is_empty()
        || message.len() > 20_000
        || !["bug", "feature", "other"].contains(&input.category.as_str())
        || input
            .project_id
            .as_ref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 200)
    {
        return error(StatusCode::BAD_REQUEST, "category must be bug, feature or other; message must be 1-20000 bytes and project_id, if supplied, 1-200 bytes");
    }
    let Ok(conn) = state.project_db.conn.lock() else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "feedback store unavailable",
        );
    };
    let created_at = now_secs();
    if conn.execute("INSERT INTO feedback (created_at, category, message, project_id) VALUES (?1, ?2, ?3, ?4)",
        params![created_at, input.category, message, input.project_id]).is_err() {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "could not save feedback");
    }
    (
        StatusCode::CREATED,
        Json(Feedback {
            id: conn.last_insert_rowid(),
            created_at,
            category: input.category,
            message: message.to_string(),
            project_id: input.project_id,
        }),
    )
        .into_response()
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Response {
    let limit = query.limit.unwrap_or(50).clamp(1, 100);
    if query.before_id.is_some_and(|id| id <= 0) {
        return error(StatusCode::BAD_REQUEST, "before_id must be positive");
    }
    let Ok(conn) = state.project_db.conn.lock() else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "feedback store unavailable",
        );
    };
    let result = (|| -> rusqlite::Result<Vec<Feedback>> {
        let mut stmt = conn.prepare("SELECT id, created_at, category, message, project_id FROM feedback WHERE (?1 IS NULL OR id < ?1) AND (?2 IS NULL OR project_id = ?2) ORDER BY id DESC LIMIT ?3")?;
        let rows = stmt.query_map(params![query.before_id, query.project_id, limit], |row| {
            Ok(Feedback {
                id: row.get(0)?,
                created_at: row.get(1)?,
                category: row.get(2)?,
                message: row.get(3)?,
                project_id: row.get(4)?,
            })
        })?;
        rows.collect()
    })();
    match result {
        Ok(items) => Json(json!({"feedback": items})).into_response(),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "could not read feedback"),
    }
}

