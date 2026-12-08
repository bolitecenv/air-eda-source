use crate::{AppState, LibraryPaths, ProjectDb};
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use core_rs::Project;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

async fn fixture() -> (AppState, Project) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("air-eda-board-artwork-{stamp}"));
    let paths = LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    let state = AppState::new(
        paths,
        String::new(),
        Arc::new(ProjectDb::open(&root.join("project.sqlite")).unwrap()),
    );
    let mut project = Project::new("artwork-boundary");
    project.board.texts = vec![serde_json::from_value(json!({
        "id": "legend", "text": "A", "shown_text": "A", "layer": "front_silkscreen",
        "position": [20, 20], "rotation": 0, "size": [10, 10], "thickness": 1.5,
        "mirrored": false, "bold": false, "italic": false, "hidden": false,
        "horizontal_justify": 0, "vertical_justify": 0, "role": "user", "geometry_engine": "fixture",
        "strokes": [{"width": 1.5, "points": [[20, 20], [30, 20], [30, 30]]}]
    })).unwrap()];
    project.board.mask_graphics = vec![serde_json::from_value(json!({
        "id": "mask", "side": "front", "points": [[50,50],[60,50],[60,60],[50,60]],
        "filled": true, "width": 0
    }))
    .unwrap()];
    state.project_db.upsert(&project).unwrap();
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project.clone());
    (state, project)
}

async fn post(state: &AppState, path: &str, payload: Value) -> Project {
    let response = crate::build_router()
        .with_state(state.clone())
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    serde_json::from_value(value.get("project").unwrap_or(&value).clone()).unwrap()
}

#[tokio::test]
async fn legacy_board_payload_preserves_omitted_artwork_in_memory_and_storage() {
    let (state, original) = fixture().await;
    let mut payload = serde_json::to_value(&original.board).unwrap();
    payload.as_object_mut().unwrap().remove("texts");
    payload.as_object_mut().unwrap().remove("mask_graphics");
    let updated = post(&state, "/api/v1/projects/artwork-boundary/board", payload).await;
    assert_eq!(updated.board.texts, original.board.texts);
    assert_eq!(updated.board.mask_graphics, original.board.mask_graphics);
    let saved = state.project_db.get(&original.id).unwrap().unwrap();
    assert_eq!(saved.board.texts, original.board.texts);
    assert_eq!(saved.board.mask_graphics, original.board.mask_graphics);
    assert!(state
        .project_history
        .read()
        .await
        .get(&original.id)
        .is_none());
}

#[tokio::test]
async fn explicit_text_removal_preserves_masks_and_undo_restores_the_text() {
    let (state, original) = fixture().await;
    let mut payload = serde_json::to_value(&original.board).unwrap();
    payload["texts"] = json!([]);
    payload["mask_graphics"] = json!([]);
    let updated = post(&state, "/api/v1/projects/artwork-boundary/board", payload).await;
    assert!(updated.board.texts.is_empty());
    assert_eq!(updated.board.mask_graphics, original.board.mask_graphics);
    assert!(state
        .project_db
        .get(&original.id)
        .unwrap()
        .unwrap()
        .board
        .texts
        .is_empty());
    let restored = post(&state, "/api/v1/projects/artwork-boundary/undo", json!({})).await;
    assert_eq!(restored.board.texts, original.board.texts);
    assert_eq!(restored.board.mask_graphics, original.board.mask_graphics);
    assert_eq!(
        state
            .project_db
            .get(&original.id)
            .unwrap()
            .unwrap()
            .board
            .texts,
        original.board.texts
    );
}
