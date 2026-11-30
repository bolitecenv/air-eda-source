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
    if request.expected_revision.as_deref()
        != Some(crate::project_revision(project).to_string().as_str())
        || request.expected_plan_hash.as_deref() != Some(hash(project, &request.outline).as_str())
    {
        return failure(
            StatusCode::CONFLICT,
            "Project or outline changed; preview again",
        );
    }
    let library = state.project_footprints(project).await;
    let cs = changeset(&request.outline);
    let preview =
        match preview_board_changeset_for_project(project, &library, &state.paths.root, &cs) {
            Ok(p) => p,
            Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
        };
    if !preview.safe_to_apply || preview.regression_issue_count != 0 {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Outline would introduce a board issue; adjust the outline and preview again",
        );
    }
    match apply_changeset_to_project(&state,&id,project,&cs).await {
        Ok(revision)=>(StatusCode::OK,crate::revision_header(revision),Json(json!({"project":project,"geometry":geometry(&request.outline).unwrap(),"preview":preview}))).into_response(),
        Err(error)=>failure(StatusCode::UNPROCESSABLE_ENTITY,error)
    }
}

