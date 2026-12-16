pub mod sourcing;
pub use sourcing::*;
mod error;
pub(crate) use error::ApiError;

pub mod components;
pub mod editor_libraries;
pub mod kicad;
/// Classify a proposed part replacement before swapping it.
pub mod part_compare;
/// Structured primary-source evidence for critical parts.
pub mod part_evidence;
pub(crate) mod shared_library;

pub use components::*;
pub use editor_libraries::*;
pub use kicad::*;

use crate::auth::State;
use axum::{
    extract::Path,
    response::sse::{Event, KeepAlive, Sse},
    response::IntoResponse,
    Json,
};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::{project_revision, AppState, HealthResponse};

pub async fn health() -> impl IntoResponse {
    Json(HealthResponse {
        project_archive: env!("AIR_EDA_PROJECT_ARCHIVE"),
        status: "ok".to_string(),
        service: "api-rs".to_string(),
    })
}

/// Server-Sent Events stream for one project. Pushes a `revision` event
/// whenever the project's content changes (via UI, API or MCP server), so the
/// web editor live-syncs without polling. The first event carries the current
/// revision so a freshly connected client can baseline itself.
pub async fn project_events(
    Path(id): Path<String>,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    // Subscribe before reading the baseline; a racing write must not disappear.
    let revisions = state.revision_broadcast.subscribe();
    let activities = state.project_db.activity_events.subscribe();
    let current_revision = {
        let projects = state.projects.read().await;
        projects.get(&id).map(project_revision).unwrap_or(0)
    };

    let initial = Event::default()
        .event("revision")
        .data(format!(r#"{{"revision":{current_revision}}}"#));

    let project_id = id.clone();
    let events = BroadcastStream::new(revisions).filter_map(move |item| {
        let Ok((broadcast_project_id, revision, partial)) = item else {
            return None;
        };
        if broadcast_project_id != project_id {
            return None;
        }
        let data = match partial {
            Some(board) => format!(r#"{{"revision":{revision},"pcb":{board}}}"#),
            None => format!(r#"{{"revision":{revision}}}"#),
        };
        Some(Ok::<Event, std::convert::Infallible>(
            Event::default().event("revision").data(data),
        ))
    });

    let stream_id = id.clone();
    let activity_id = id;
    let activity_events = BroadcastStream::new(activities).filter_map(move |item| {
        match item {
            Ok(id) if id != activity_id => None,
            // A lagged client reloads the durable ledger rather than dropping
            // history. Clients also reload on every reconnect.
            _ => Some(Ok::<Event, std::convert::Infallible>(
                Event::default().event("activity").data("{}"),
            )),
        }
    });
    Sse::new(
        tokio_stream::once(Ok::<Event, std::convert::Infallible>(initial))
            .chain(events.merge(activity_events))
            .take_while(move |_| crate::auth::stream_authorized(&state, &headers, &stream_id)),
    )
    .keep_alive(KeepAlive::default())
}
