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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use std::sync::Arc;
    use tower::ServiceExt;

    async fn request(
        app: axum::Router,
        method: &str,
        path: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let response = app
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }
    #[tokio::test]
    async fn feedback_survives_restart_and_can_be_filtered_and_paged() {
        let root = std::env::temp_dir().join(format!(
            "air-feedback-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let create = || {
            let paths = crate::LibraryPaths::new(root.join("library"));
            paths.ensure_dirs().unwrap();
            crate::AppState::new(
                paths,
                String::new(),
                Arc::new(crate::db::ProjectDb::open(&root.join("db.sqlite")).unwrap()),
            )
        };
        let app = crate::build_router().with_state(create());
        let (status, first) = request(
            app.clone(),
            "POST",
            "/api/v1/feedback",
            json!({"category":"bug", "message":" 配線の削除 ", "project_id":"p1"}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(first["message"], "配線の削除");
        let (_, second) = request(
            app.clone(),
            "POST",
            "/api/v1/feedback",
            json!({"category":"feature", "message":"別の要望", "project_id":"p2"}),
        )
        .await;
        let (status, _) = request(
            app,
            "POST",
            "/api/v1/feedback",
            json!({"category":"bug", "message":"  "}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let reopened = crate::build_router().with_state(create());
        let (_, all) = request(
            reopened.clone(),
            "GET",
            "/api/v1/feedback?limit=1",
            json!({}),
        )
        .await;
        assert_eq!(all["feedback"][0]["id"], second["id"]);
        let (_, page) = request(
            reopened.clone(),
            "GET",
            &format!("/api/v1/feedback?before_id={}", second["id"]),
            json!({}),
        )
        .await;
        assert_eq!(page["feedback"][0]["id"], first["id"]);
        let (_, filtered) =
            request(reopened, "GET", "/api/v1/feedback?project_id=p1", json!({})).await;
        assert_eq!(filtered["feedback"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["feedback"][0]["id"], first["id"]);
    }
}
