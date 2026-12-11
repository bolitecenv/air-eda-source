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
use board_engine_rs::board::mechanical::{
    self, choose_model, footprint_entry, MechanicalExport, ModelLibrary, ModelRef, Options,
};
use board_engine_rs::board::parametric_3d::{self, ParametricOutcome};
use core_rs::Project;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Board3dQuery {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    include_vias: Option<bool>,
    #[serde(default)]
    fetch_official_models: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ParametricModelQuery {
    footprint: String,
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
    let (project, library) = {
        let projects = state.projects.read().await;
        let Some(project) = projects.get(&id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"error": format!("project not found: {id}")})),
            )
                .into_response();
        };
        let library = state.project_footprints(project).await;
        (project.clone(), library)
    };
    if query.fetch_official_models.unwrap_or(false) {
        let registry_dir = state.model_registry_dir();
        let mut to_fetch_registry = BTreeSet::<String>::new();
        for part in &project.board.parts {
            if let Some(m) = crate::model_registry::lookup_footprint(&registry_dir, &part.footprint_ref) {
                if !crate::model_registry::has_local_model(&registry_dir, &m.sha256) {
                    to_fetch_registry.insert(m.sha256);
                }
            }
        }
        if !to_fetch_registry.is_empty() {
            let dir = registry_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                for sha in to_fetch_registry {
                    let _ = crate::model_registry::fetch_and_cache_model(&dir, &sha);
                }
            })
            .await;
        }
    }
    if query.fetch_official_models.unwrap_or(false) && state.model_assets.is_none() {
        let cache_dir = state.official_3d_cache_dir();
        let allow_kicad = state.enable_local_kicad_3d;
        let mut to_fetch = BTreeSet::<String>::new();
        for part in &project.board.parts {
            let entry = footprint_entry(&part.footprint_ref, &library);
            if let Some(meta) = entry
                .and_then(|e| e.model_3d.as_ref())
                .and_then(|m| m["source_path"].as_str())
                .and_then(crate::design_routes::official_3d::lookup_source_path)
                .or_else(|| crate::design_routes::official_3d::lookup_footprint(&part.footprint_ref))
            {
                if !crate::design_routes::official_3d::has_local_model(
                    Some(&cache_dir),
                    allow_kicad,
                    meta.sha256,
                ) {
                    to_fetch.insert(meta.sha256.to_string());
                }
            }
        }
        if !to_fetch.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for sha in to_fetch {
                    let _ = crate::design_routes::official_3d::fetch_and_cache(&cache_dir, &sha);
                }
            })
            .await;
        }
    }
    let options = Options {
        include_vias: query.include_vias.unwrap_or(false),
    };
    let models = state.server_models();
    match export_for_project(&project, &library, Some(&models), options) {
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

/// `GET /api/v1/projects/:id/board/parametric-model?footprint=<ref>`:
/// Pure-Rust parametric STEP AP214 file for one footprint on the project's board
/// (shared with the 3D viewer so viewer and STEP export match exactly).
pub(crate) async fn parametric_board_model(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<ParametricModelQuery>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("project not found: {id}")})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let Some(entry) = footprint_entry(&query.footprint, &library) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "footprint not found"})),
        )
            .into_response();
    };
    let Some(fm) = entry.footprint_model.as_ref() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "footprint geometry not available"})),
        )
            .into_response();
    };
    let origin = entry.origin.unwrap_or([fm.width / 2.0, fm.height / 2.0]);
    let ParametricOutcome::Model(mut pmodel) = parametric_3d::generate(
        &query.footprint,
        entry.source_footprint.as_deref(),
        fm,
        origin,
    ) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "no parametric model for this footprint"})),
        )
            .into_response();
    };
    // Honour any shared contribution's declared height so viewer matches export_board_3d.
    let models = state.server_models();
    if let Some(part) = project
        .board
        .parts
        .iter()
        .find(|p| p.footprint_ref.eq_ignore_ascii_case(query.footprint.trim()))
    {
        let choice = choose_model(part, &library, Some(&models));
        if let Some(d) = choice
            .contribution
            .as_ref()
            .and_then(|c| c.declared_height_mm)
            .filter(|h| h.is_finite() && *h > 0.0)
        {
            pmodel.scale_height_to(d);
        }
    }
    let step = parametric_3d::render_parametric_step(&query.footprint, &pmodel);
    (
        [
            (header::CONTENT_TYPE, "model/step"),
            (header::CACHE_CONTROL, "private, max-age=300"),
        ],
        step,
    )
        .into_response()
}

