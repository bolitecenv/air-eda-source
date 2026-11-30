//! `GET /api/v1/projects/:id/export/board-3d`: the board as an exact STEP
//! assembly (`format=step`, the default) or as the mechanical description
//! of the same export (`format=json`). Read-only.
use crate::auth::State;
use crate::{AppState, ComponentFootprint};
use axum::{
    extract::{Path, Query},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use board_engine_rs::board::mechanical::{self, MechanicalExport, ModelLibrary, ModelRef, Options};
use core_rs::Project;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Board3dQuery {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    include_vias: Option<bool>,
}

/// The bundled model pack (content-addressed, hash-checked on read).
pub(crate) struct BundledModels<'a>(pub &'a crate::model_assets::ModelAssets);

impl ModelLibrary for BundledModels<'_> {
    fn footprint_model(&self, footprint_ref: &str) -> Option<ModelRef> {
        let m = self.0.footprint(footprint_ref)?;
        Some(ModelRef {
            id: m.model_id.clone(),
            offset: m.offset,
            scale: m.scale,
            rotate: m.rotate,
        })
    }
    fn source_model(&self, source_path: &str) -> Option<String> {
        self.0.source_model(source_path).map(str::to_string)
    }
    fn read(&self, id: &str) -> Option<Vec<u8>> {
        self.0.read(id)
    }
}

pub(crate) fn export_for_project(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    models: Option<&dyn ModelLibrary>,
    options: Options,
) -> Result<MechanicalExport, String> {
    mechanical::export(project, library, models, options)
}

pub(crate) async fn export_board_3d(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<Board3dQuery>,
) -> Response {
    let format = query.format.as_deref().unwrap_or("step");
    if !matches!(format, "step" | "json") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "format must be step or json"})),
        )
            .into_response();
    }
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("project not found: {id}")})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let options = Options {
        include_vias: query.include_vias.unwrap_or(false),
    };
    let models = state.server_models();
    match export_for_project(project, &library, Some(&models), options) {
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": error})),
        )
            .into_response(),
        Ok(export) if format == "json" => Json(export.json).into_response(),
        Ok(export) => (
            [
                (header::CONTENT_TYPE, "model/step".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!(
                        "attachment; filename=\"{}.step\"",
                        project.id.replace('"', "")
                    ),
                ),
                (
                    header::HeaderName::from_static("x-mechanical-fingerprint"),
                    export.json.mechanical_fingerprint.clone(),
                ),
            ],
            export.step,
        )
            .into_response(),
    }
}

