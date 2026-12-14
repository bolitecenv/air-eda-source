//! Exact profile editing, previewed against the same DRC used by board changes.
use crate::auth::State;
use crate::{
    projects::{apply_changeset_to_project, preview_board_changeset_for_project},
    AppState,
};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{BoardOutline, ChangeSet, ChangeSetOperation, OutlineCorner, OutlineVertex, Project};
use serde::Deserialize;
use serde_json::{json, Value};
#[derive(Deserialize)]
pub(crate) struct Request {
    outline: BoardOutline,
    expected_revision: Option<String>,
    expected_plan_hash: Option<String>,
}
fn failure(status: StatusCode, message: impl Into<String>) -> Response {
    crate::project_versions::failure(status, message.into())
}
fn geometry(outline: &BoardOutline) -> Result<Value, String> {
    let edges = outline.edges()?;
    let polygon = core_rs::board_outline::flatten_outline_edges(&edges)?;
    let bounds = polygon.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        },
    );
    Ok(
        json!({"outline":outline,"path":outline.svg_path()?,"edges":edges,"polygon":polygon,"bounds":bounds,"chord_error":core_rs::board_outline::OUTLINE_CHORD_ERROR}),
    )
}
fn changeset(outline: &BoardOutline) -> ChangeSet {
    ChangeSet {
        id: "edit-board-outline".into(),
        author: "pcb-editor".into(),
        rationale: Some("Edit exact board profile and corner treatments".into()),
        created_at: String::new(),
        operations: vec![ChangeSetOperation::SetBoardOutline {
            outline: Some(outline.clone()),
        }],
    }
}
fn hash(project: &Project, outline: &BoardOutline) -> String {
    crate::project_archive::hash(
        &serde_json::to_vec(&json!([
            crate::project_revision(project).to_string(),
            outline
        ]))
        .unwrap(),
    )
}
pub(crate) async fn get_outline(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "Project not found");
    };
    let outline = project.board.outline.clone().or_else(|| {
        let points = crate::common::geometry::board_outline_polygon(&project.board)?;
        let outline = BoardOutline::Polygon {
            vertices: points
                .into_iter()
                .map(|point| OutlineVertex {
                    point,
                    corner: OutlineCorner::Sharp,
                })
                .collect(),
        };
        outline.validate().ok().map(|_| outline)
    });
    Json(json!({"base_revision":crate::project_revision(project).to_string(),"native":project.board.outline.is_some(),"geometry":outline.as_ref().and_then(|o|geometry(o).ok())})).into_response()
}
pub(crate) async fn outline_geometry(Json(request): Json<Request>) -> Response {
    match geometry(&request.outline) {
        Ok(data) => Json(data).into_response(),
        Err(error) => failure(StatusCode::UNPROCESSABLE_ENTITY, error),
    }
}
pub(crate) async fn preview_outline(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<Request>,
) -> Response {
    let shape = match geometry(&request.outline) {
        Ok(g) => g,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "Project not found");
    };
    let library = state.project_footprints(project).await;
    match preview_board_changeset_for_project(project,&library,&state.paths.root,&changeset(&request.outline)) {
        Ok(preview)=>Json(json!({"base_revision":crate::project_revision(project).to_string(),"plan_hash":hash(project,&request.outline),"geometry":shape,"preview":preview})).into_response(),
        Err(error)=>failure(StatusCode::UNPROCESSABLE_ENTITY,error)
    }
}
pub(crate) async fn apply_outline(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<Request>,
) -> Response {
    if let Err(error) = request.outline.validate() {
        return failure(StatusCode::UNPROCESSABLE_ENTITY, error);
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, "Project not found");
    };
    let current_revision = crate::project_revision(project).to_string();
    let current_hash = hash(project, &request.outline);
    if request
        .expected_revision
        .as_deref()
        .is_some_and(|expected| expected != current_revision.as_str())
        || request
            .expected_plan_hash
            .as_deref()
            .is_some_and(|expected| expected != current_hash.as_str())
    {
        return failure(
            StatusCode::CONFLICT,
            "Project or outline changed; preview again",
        );
    }
    let cs = changeset(&request.outline);
    match apply_changeset_to_project(&state, &id, project, &cs).await {
        Ok(revision) => (
            StatusCode::OK,
            crate::revision_header(revision),
            Json(json!({"project": project, "geometry": geometry(&request.outline).unwrap()})),
        )
            .into_response(),
        Err(error) => failure(StatusCode::UNPROCESSABLE_ENTITY, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request as HttpRequest, Router};
    use std::sync::Arc;
    use tower::ServiceExt;
    async fn setup() -> (AppState, Router, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "air-eda-outline-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let paths = crate::LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let state = AppState::new(
            paths,
            String::new(),
            Arc::new(crate::ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
        );
        let mut project = Project::new("outline-test");
        for (i, (a, b)) in [
            ([0., 0.], [100., 0.]),
            ([100., 0.], [100., 100.]),
            ([100., 100.], [0., 100.]),
            ([0., 100.], [0., 0.]),
        ]
        .into_iter()
        .enumerate()
        {
            project.board.traces.push(core_rs::BoardTrace {
                bulge: 0.0,
                id: format!("legacy-{i}"),
                layer: "board_outline".into(),
                width: 1.,
                net_name: None,
                x1: a[0],
                y1: a[1],
                x2: b[0],
                y2: b[1],
            });
        }
        state.project_db.upsert(&project).unwrap();
        state
            .projects
            .write()
            .await
            .insert(project.id.clone(), project);
        let app = crate::build_router().with_state(state.clone());
        (state, app, root)
    }
    async fn call(app: &Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(method)
                    .uri(format!("/api/v1/projects/outline-test{path}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    #[tokio::test]
    async fn native_outline_preview_guards_persistence_autosave_and_undo_redo() {
        let (state, app, root) = setup().await;
        let before = state.projects.read().await["outline-test"].board.clone();
        let circle = json!({"kind":"circle","center":[50.0,50.0],"radius":50.0});
        let (status, preview) = call(
            &app,
            "POST",
            "/board/outline/preview",
            json!({"outline":circle}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        assert_eq!(preview["preview"]["safe_to_apply"], true, "{preview}");
        assert_eq!(
            serde_json::to_value(&before).unwrap(),
            serde_json::to_value(&state.projects.read().await["outline-test"].board).unwrap()
        );
        assert_eq!(
            state
                .project_db
                .get("outline-test")
                .unwrap()
                .unwrap()
                .board
                .outline,
            None
        );
        let request = json!({"outline":circle,"expected_revision":preview["base_revision"],"expected_plan_hash":preview["plan_hash"]});
        assert_eq!(
            call(
                &app,
                "POST",
                "/board/outline",
                json!({"outline":circle,"expected_revision":"stale"})
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let (status, applied) = call(&app, "POST", "/board/outline", request.clone()).await;
        assert_eq!(status, StatusCode::OK, "{applied}");
        assert!(state
            .project_db
            .get("outline-test")
            .unwrap()
            .unwrap()
            .board
            .outline
            .is_some());
        let ledger = call(&app, "GET", "/activity", Value::Null).await.1;
        assert_eq!(
            ledger["entries"][0]["summary"]["counts"]["outline"], 1,
            "{ledger}"
        );
        assert_eq!(applied["geometry"]["edges"].as_array().unwrap().len(), 2);
        assert_eq!(
            call(&app, "POST", "/board/outline", request).await.0,
            StatusCode::CONFLICT
        );
        let render = call(&app, "GET", "/board/render-model", Value::Null)
            .await
            .1;
        assert_eq!(render["outline_path"], applied["geometry"]["path"]);
        assert_eq!(render["outline"], applied["geometry"]["polygon"]);
        let undo = call(&app, "POST", "/undo", json!({})).await.1;
        assert_eq!(
            undo["project"]["board"],
            serde_json::to_value(&before).unwrap()
        );
        let redo = call(&app, "POST", "/redo", json!({})).await.1;
        assert_eq!(redo["project"]["board"]["outline"], circle);
        let mut autosave = redo["project"]["board"].clone();
        autosave.as_object_mut().unwrap().remove("outline");
        let (status, saved) = call(&app, "POST", "/board", autosave).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved["board"]["outline"], circle);
        let stored = state.project_db.get("outline-test").unwrap().unwrap();
        let files = crate::project_archive::project_files(&stored).unwrap();
        let archive = crate::project_archive::zip_files(&files).unwrap();
        let restored = crate::project_archive::files_project(
            &crate::project_archive::unzip_files(&archive).unwrap(),
        )
        .unwrap();
        assert_eq!(restored.board.outline, stored.board.outline);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn circle_and_corner_cuts_report_copper_outside_preview_without_blocking_apply() {
        let (state, app, root) = setup().await;
        state
            .projects
            .write()
            .await
            .get_mut("outline-test")
            .unwrap()
            .board
            .traces
            .push(core_rs::BoardTrace {
                bulge: 0.0,
                id: "corner-copper".into(),
                layer: "front_copper".into(),
                net_name: Some("SIG".into()),
                width: 2.,
                x1: 8.,
                y1: 8.,
                x2: 12.,
                y2: 8.,
            });
        let baseline = serde_json::to_value(&state.projects.read().await["outline-test"]).unwrap();
        for shape in [
            BoardOutline::Circle {
                center: [50., 50.],
                radius: 50.,
            },
            BoardOutline::rectangle(0., 0., 100., 100., OutlineCorner::Chamfer { size: 30. }),
        ] {
            let (status, preview) = call(
                &app,
                "POST",
                "/board/outline/preview",
                json!({"outline":shape}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{preview}");
            assert_eq!(preview["preview"]["safe_to_apply"], false, "{preview}");
            assert!(preview["preview"]["affected_nets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|net| net["net_name"] == "SIG"));
            assert!(
                preview["preview"]["new_issues"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|i| i["code"] == "BOARD_COPPER_OUTSIDE_OUTLINE"),
                "{preview}"
            );
            assert_eq!(
                serde_json::to_value(&state.projects.read().await["outline-test"]).unwrap(),
                baseline
            );
        }
        let direct_shape = BoardOutline::rectangle(0., 0., 100., 100., OutlineCorner::Chamfer { size: 30. });
        let (status, applied) = call(
            &app,
            "POST",
            "/board/outline",
            json!({"outline": direct_shape}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{applied}");
        assert!(state.projects.read().await["outline-test"].board.outline.is_some());
        let invalid = call(
            &app,
            "POST",
            "/board/outline/geometry",
            json!({"outline":{"kind":"circle","center":[0,0],"radius":0}}),
        )
        .await;
        assert_eq!(invalid.0, StatusCode::UNPROCESSABLE_ENTITY);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn native_outline_protects_unrouted_pads_and_vias() {
        let (state, app, root) = setup().await;
        state.footprints.write().await.insert("test-pad".into(),serde_json::from_value(json!({"id":"test-pad","footprint_ref":"TEST_PAD","footprint_model":{"width":10,"height":10,"body":{"x":0,"y":0,"width":10,"height":10},"pads":[{"pin":"1","x":8,"y":8,"width":2,"height":2}],"silk":[]}})).unwrap());
        {
            let mut projects = state.projects.write().await;
            let project = projects.get_mut("outline-test").unwrap();
            project.board.parts.push(serde_json::from_value(json!({"id":"pad-owner","component_id":"cmp","refdes":"U1","footprint_ref":"test-pad","x":0,"y":0,"rotation":0,"flipped":false,"layer":"front"})).unwrap());
            project.board.vias.push(serde_json::from_value(json!({"id":"corner-via","x":90,"y":90,"diameter":6,"drill":3,"net_name":"GND"})).unwrap());
        }
        let (status, preview) = call(
            &app,
            "POST",
            "/board/outline/preview",
            json!({"outline":{"kind":"circle","center":[50,50],"radius":50}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        assert_eq!(preview["preview"]["safe_to_apply"], false);
        let issues = preview["preview"]["new_issues"].as_array().unwrap();
        assert!(
            issues
                .iter()
                .any(|i| i["code"] == "BOARD_PAD_OUTSIDE_OUTLINE"),
            "{preview}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i["code"] == "BOARD_VIA_OUTSIDE_OUTLINE"),
            "{preview}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
