#[cfg(test)]
use crate::ComponentFootprint;
#[cfg(test)]
use std::collections::HashMap;
// HTTP compatibility surface; algorithms live in board-engine-rs.
use crate::projects::preview_board_changeset_for_project;
pub(crate) use board_engine_rs::move_assist::*;
use core_rs::*;
use serde_json::{json, Value};

use crate::AppState;

use crate::auth::State;
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

pub(crate) async fn preview_part_move(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<MovePreviewRequest>,
) -> Response {
    let Some(before) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":format!("project not found: {id}")})),
        )
            .into_response();
    };
    let library = state.project_footprints(&before).await;
    let register = |project: &Project, set: &ChangeSet| -> Result<Value, String> {
        let mut preview =
            preview_board_changeset_for_project(project, &library, &state.paths.root, set)?;
        let fingerprint = crate::preview_candidates::geometry_fingerprint(project, set, &library)?;
        let (candidate_id, base_revision) = crate::preview_candidates::register_with_geometry(
            &state,
            project,
            set,
            preview.safe_to_apply,
            Some(fingerprint),
        );
        preview.candidate_id = Some(candidate_id);
        preview.base_revision = Some(base_revision.to_string());
        Ok(serde_json::to_value(preview).unwrap())
    };
    match plan_part_move(
        &before,
        &library,
        request,
        register,
        &crate::auto_router::ProgressReporter::new(None, id),
    ) {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":error})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{BoardPart, BoardTrace};

    fn part(id: &str, refdes: &str, x: f64, layer: &str) -> BoardPart {
        BoardPart {
            lock: None,
            id: id.into(),
            component_id: id.into(),
            component_path: None,
            source_key: None,
            refdes: refdes.into(),
            footprint_ref: "TEST_PAD".into(),
            x,
            y: 0.0,
            layer: layer.into(),
            rotation: 0.0,
            flipped: false,
        }
    }

    fn library() -> HashMap<String, ComponentFootprint> {
        use crate::{FootprintBody, FootprintModel, FootprintPad};
        HashMap::from([(
            "TEST_PAD".to_string(),
            ComponentFootprint {
                id: "TEST_PAD".to_string(),
                footprint_ref: Some("TEST_PAD".into()),
                footprint_model: Some(FootprintModel {
                    width: 40.0,
                    height: 40.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: 40.0,
                        round: None,
                    },
                    pads: vec![FootprintPad {
                        pin: "1".to_string(),
                        x: 15.0,
                        y: 15.0,
                        width: 10.0,
                        height: 10.0,
                        round: None,
                        shape: None,
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: None,
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    }],
                    silk: vec![],
                }),
                ..Default::default()
            },
        )])
    }

    #[tokio::test]
    async fn move_preview_reports_left_behind_copper_and_builds_a_repair() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let root = std::env::temp_dir().join(format!(
            "air-eda-move-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = crate::LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let state = AppState::new(
            paths,
            String::new(),
            std::sync::Arc::new(crate::db::ProjectDb::open(&root.join("p.sqlite")).unwrap()),
        );
        *state.footprints.write().await = library();

        let mut project = Project::new("move");
        for (id, refdes) in [("q1", "Q1"), ("r1", "R1")] {
            project.schematic.components.push(core_rs::Component {
                id: id.into(),
                refdes: refdes.into(),
                value: "x".into(),
                footprint_ref: Some("TEST_PAD".into()),
                symbol_ref: None,
            });
        }
        project.schematic.nets.push(core_rs::Net {
            name: "SW".into(),
            pins: vec!["q1:1".into(), "r1:1".into()],
        });
        project.schematic.synchronize_top_module_from_legacy_view();
        project.board.parts.push(part("q1", "Q1", 0.0, "front"));
        project.board.parts.push(part("r1", "R1", 200.0, "front"));
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "sw-1".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("SW".into()),
            x1: 20.0,
            y1: 20.0,
            x2: 220.0,
            y2: 20.0,
        });
        state.projects.write().await.insert("move".into(), project);

        let response = crate::build_router()
            .with_state(state)
            .oneshot(
                Request::post("/api/v1/projects/move/board/move-preview")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "operations": [{ "op": "move_part", "part_id": "q1", "y": 100.0 }],
                            "repair": true,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["parts"][0]["attached_copper"][0]["id"], "sw-1");
        assert!(body["move_only"]["candidate_id"].is_string());
        let repair = &body["repair"];
        assert_eq!(repair["rerouted_nets"], json!(["SW"]));
        assert!(repair["preview"]["candidate_id"].is_string(), "{repair}");
        assert!(repair["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["op"] == "remove_trace" && op["trace_id"] == "sw-1"));
        assert_eq!(repair["metrics"]["moved_parts"], 1);
    }
}
