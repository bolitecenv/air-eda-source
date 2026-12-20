//! Local project policy. All designs in this store belong to its single user.
pub(crate) use crate::project_id::valid_id;
use crate::{AppState, ErrorResponse};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone)]
pub(crate) struct Account {
    pub id: String,
    pub name: String,
}
#[derive(Clone)]
pub(crate) struct Workspace {
    pub account: Account,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            account: Account {
                id: "local".into(),
                name: "ローカルユーザー".into(),
            },
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct CreateOptions {
    visibility: Option<String>,
    team_id: Option<String>,
}
type Failure = (StatusCode, Json<ErrorResponse>);
pub(crate) struct CreationAccess;
pub(crate) fn creation_access(_: &AppState, options: &CreateOptions) -> Result<CreationAccess, Failure> {
    if options.team_id.is_some()
        || options
            .visibility
            .as_deref()
            .is_some_and(|v| v != "private")
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "OSS projects are local and private".into(),
            }),
        ));
    }
    Ok(CreationAccess)
}
pub(crate) fn with_creation<R>(_: CreationAccess, write: impl FnOnce() -> R) -> R {
    write()
}

pub(crate) fn can_read_project(state: &AppState, id: &str, user: &str) -> Result<bool, String> {
    Ok(user == state.workspace.account.id && state.project_db.contains(id))
}
pub(crate) use can_read_project as can_run_analysis;

#[derive(Deserialize)]
pub(crate) struct Search {
    scope: Option<String>,
    q: Option<String>,
    source_id: Option<String>,
}
pub(crate) async fn list_projects(
    State(state): State<AppState>,
    Query(query): Query<Search>,
) -> Result<Json<Vec<Value>>, Failure> {
    match query.scope.as_deref().unwrap_or("all") {
        "public" | "team" | "starred" => return Ok(Json(Vec::new())),
        "all" | "mine" => {}
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: "invalid project scope".into(),
                }),
            ))
        }
    }
    if query.source_id.is_some() {
        return Ok(Json(Vec::new()));
    }
    let projects = state.projects.read().await;
    let updated = state.project_db.updated_ats().map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error }),
        )
    })?;
    let database_path = state.project_db.file_path();
    let folders = state.project_db.all_folders().map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error }),
        )
    })?;
    let needle = query.q.unwrap_or_default().trim().to_lowercase();
    let mut rows = Vec::new();
    for project in projects.values() {
        if !project.id.to_lowercase().contains(&needle)
            && !project.name.to_lowercase().contains(&needle)
            && ![&project.info.product_number,&project.info.revision,&project.info.description,&project.info.stage].into_iter().chain(project.info.tags.iter()).any(|s|s.to_lowercase().contains(&needle))
        {
            continue;
        }
        rows.push(json!({
            "id": project.id, "name": project.name,
            "component_count": project.schematic.components.len(), "net_count": project.schematic.nets.len(),
            "board_part_count": project.board.parts.len(), "updated_at": updated.get(&project.id).copied().unwrap_or(0),
            "database_path": database_path,
            "folder_path": folders.get(&project.id).map(|link| link.folder_path.as_str()),
            "owner_id": state.workspace.account.id, "owner_name": state.workspace.account.name,
            "visibility": "private", "team_id": null, "team_name": null, "description": project.info.description, "info": project.info,
            "can_edit": true, "can_manage": true, "star_count": 0, "starred": false, "clone_count": 0, "source": null
        }));
    }
    rows.sort_by(|a, b| {
        b["updated_at"]
            .as_i64()
            .cmp(&a["updated_at"].as_i64())
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    Ok(Json(rows))
}
