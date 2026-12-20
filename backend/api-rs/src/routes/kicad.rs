//! Model metadata and content. Production uses the bundled AIR-eda asset pack;
//! the host KiCad path remains a compatibility fallback for local development.
//! Footprint geometry moved to `components.rs` once the component library
//! carried it, and the server no longer opens KiCad for anything a design
//! decision depends on.

use crate::auth::State;
use axum::{
    extract::Query,
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use std::fs;

use crate::common::footprint::{kicad_mod_path, parse_footprint_model_3d};
use crate::AppState;
use board_engine_rs::board::mechanical::ModelLibrary;

/// KiCad installs its 3D models under `<root>/3dmodels/`. A request may name
/// its own root so a client can point at a second install; absent that, the
/// server's configured root is used.
pub fn normalize_kicad_root_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return crate::DEFAULT_KICAD_ROOT_PATH.to_string();
    }
    trimmed.to_string()
}

#[derive(Debug, Deserialize)]
pub struct KicadFootprintModelQuery {
    /// Footprint ref in "Library:Name" format, e.g. "Crystal:Crystal_DS10_D1.0mm_L4.3mm_Horizontal"
    #[serde(rename = "ref")]
    #[serde(default)]
    footprint_ref: String,
    source_path: Option<String>,
    root_path: Option<String>,
}

pub async fn get_kicad_footprint_model(
    State(state): State<AppState>,
    Query(params): Query<KicadFootprintModelQuery>,
) -> impl IntoResponse {
    if let Some(assets) = &state.model_assets {
        if let Some(path) = &params.source_path {
            return match assets.source_model(path) {
                Some(id) => Json(crate::model_assets::Model {
                    model_id: id.into(),
                    format: "step".into(),
                    offset: [0.; 3],
                    scale: [1.; 3],
                    rotate: [0.; 3],
                })
                .into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    "source model is not in the bundled library",
                )
                    .into_response(),
            };
        }
        return match assets.footprint(&params.footprint_ref) {
            Some(model) => Json(model).into_response(),
            None => (
                StatusCode::NOT_FOUND,
                "no bundled 3D model for this footprint",
            )
                .into_response(),
        };
    }
    if state.auth.is_some() {
        return (
            StatusCode::NOT_FOUND,
            "no bundled 3D model for this footprint",
        )
            .into_response();
    }
    let root_path = match params.root_path.as_deref() {
        Some(raw) => normalize_kicad_root_path(raw),
        None => state.kicad_root_path.read().await.clone(),
    };
    let Some(mod_path) = kicad_mod_path(&params.footprint_ref, &root_path) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "footprint_ref must be Library:Name" })),
        )
            .into_response();
    };
    let Ok(content) = fs::read_to_string(&mod_path) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("footprint not found: {}", mod_path.display()) })),
        )
            .into_response();
    };
    match parse_footprint_model_3d(&content, &root_path) {
        Some(model) => (StatusCode::OK, Json(serde_json::to_value(model).unwrap())).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "no 3D model for this footprint" })),
        )
            .into_response(),
    }
}

pub async fn get_kicad_footprint_model_file(
    State(state): State<AppState>,
    Query(params): Query<KicadFootprintModelQuery>,
) -> impl IntoResponse {
    if let Some(assets) = &state.model_assets {
        return match assets
            .footprint(&params.footprint_ref)
            .and_then(|m| assets.read(&m.model_id))
        {
            Some(bytes) => (
                [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                bytes,
            )
                .into_response(),
            None => (StatusCode::NOT_FOUND, "model not found").into_response(),
        };
    }
    if state.auth.is_some() {
        return (
            StatusCode::NOT_FOUND,
            "no bundled 3D model for this footprint",
        )
            .into_response();
    }
    let root_path = match params.root_path.as_deref() {
        Some(raw) => normalize_kicad_root_path(raw),
        None => state.kicad_root_path.read().await.clone(),
    };
    let Some(mod_path) = kicad_mod_path(&params.footprint_ref, &root_path) else {
        return (
            StatusCode::BAD_REQUEST,
            "footprint_ref must be Library:Name",
        )
            .into_response();
    };
    let Ok(content) = fs::read_to_string(&mod_path) else {
        return (StatusCode::NOT_FOUND, "footprint not found").into_response();
    };
    let Some(model) = parse_footprint_model_3d(&content, &root_path) else {
        return (StatusCode::NOT_FOUND, "no 3D model for this footprint").into_response();
    };
    match fs::read(&model.path) {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => (
            StatusCode::NOT_FOUND,
            format!("model unreadable: {}", error),
        )
            .into_response(),
    }
}

pub async fn get_model_asset(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    // Bundled pack models, then shared contributions (both content-addressed).
    match state.server_models().read(&id) {
        Some(bytes) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                (header::ETAG, &format!("\"{id}\"")),
            ],
            bytes,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "model not found").into_response(),
    }
}
