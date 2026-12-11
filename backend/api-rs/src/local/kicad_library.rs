//! Offline starter parts and optional libraries for the single-user distribution.
#[path = "managed_library.rs"]
mod managed_library;
use crate::{
    routes::{components, ApiError},
    AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path as FsPath, PathBuf},
};

static DOWNLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static MODELS3D_DOWNLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[path = "registry.rs"]
mod registry;
#[derive(Serialize, Deserialize)]
pub(crate) struct Pack {
    pub(crate) footprints: Vec<Value>,
    pub(crate) components: Vec<Value>,
}

fn metadata(state: &AppState) -> PathBuf {
    state.paths.root.join("air-eda-libraries")
}
fn legacy(state: &AppState) -> PathBuf {
    state.paths.root.join("kicad-9.0.0")
}
fn marker(dir: &FsPath, family: &str) -> PathBuf {
    dir.join(format!("{family}.installed"))
}
fn pending(dir: &FsPath, family: &str) -> PathBuf {
    dir.join(format!("{family}.pending"))
}
fn failure(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

// Each verified pack has its own replayable journal. Rebuild the two indexes once
// per batch, and mark families installed only after both indexes are available.
fn stage(dir: &FsPath, family: &str, pack: &Pack) -> Result<(), ApiError> {
    components::atomic_write(
        &pending(dir, family),
        &serde_json::to_vec(pack).map_err(failure)?,
    )
    .map_err(failure)
}

async fn apply_pending(
    state: &AppState,
    dir: &FsPath,
    families: &[String],
) -> Result<(), ApiError> {
    if families.is_empty() {
        return Ok(());
    }
    let _guard = state.library_write.lock().await;
    for family in families {
        let bytes = fs::read(pending(dir, family)).map_err(failure)?;
        let pack = serde_json::from_slice(&bytes).map_err(failure)?;
        write_records(state, pack).await?;
    }
    components::rewrite_footprint_index(&state.paths.root.join("footprints"))?;
    components::rewrite_index(&state.paths.root.join("components"))?;
    for family in families {
        components::atomic_write(&marker(dir, family), b"installed\n").map_err(failure)?;
        fs::remove_file(pending(dir, family)).map_err(failure)?;
    }
    Ok(())
}

async fn write_records(state: &AppState, pack: Pack) -> Result<(), ApiError> {
    let symbols = state.paths.root.join("components");
    let footprints = state.paths.root.join("footprints");
    for record in &pack.footprints {
        let reference = record["ref"]
            .as_str()
            .ok_or_else(|| failure("Missing footprint ref"))?;
        let slug = components::footprint_file_slug(reference);
        let path = footprints.join(format!("{slug}.json"));
        if state
            .footprint_geometry
            .read()
            .await
            .contains_key(reference)
        {
            continue;
        }
        // A cancelled request may already have committed the file. Load the
        // actual record, preserving an existing user's geometry on replay.
        let stored;
        let visible = if path.try_exists().map_err(failure)? {
            stored = serde_json::from_slice::<Value>(&fs::read(&path).map_err(failure)?)
                .map_err(failure)?;
            if stored["ref"].as_str().or(stored["name"].as_str()) != Some(reference) {
                return Err(failure(format!("Footprint filename in use: {slug}")));
            }
            &stored
        } else {
            components::atomic_write(&path, &serde_json::to_vec(record).map_err(failure)?)
                .map_err(failure)?;
            record
        };
        components::refresh_footprint_in_memory(state, reference, Some(visible)).await;
    }
    for record in &pack.components {
        let id = record["id"]
            .as_str()
            .filter(|id| components::valid_component_id(id))
            .ok_or_else(|| failure("Invalid KiCad component ID"))?;
        let path = symbols.join(format!("{id}.json"));
        if !path.try_exists().map_err(failure)? {
            components::atomic_write(&path, &serde_json::to_vec(record).map_err(failure)?)
                .map_err(failure)?;
        }
    }
    Ok(())
}

pub(crate) async fn initialize(state: &AppState) -> Result<(), ApiError> {
    let dir = metadata(state);
    fs::create_dir_all(&dir).map_err(failure)?;
    // Finish interrupted writes made by either the old or the new importer.
    for folder in [legacy(state), dir.clone()] {
        if !folder.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&folder).map_err(failure)? {
            let path = entry.map_err(failure)?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("pending") {
                continue;
            }
            let Some(family) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if marker(&folder, family).exists() {
                fs::remove_file(path).map_err(failure)?;
                continue;
            }
            let resumed = apply_pending(state, &folder, &[family.to_owned()]).await;
            if let Err(error) = resumed {
                if family == "starter" {
                    return Err(error);
                }
                tracing::warn!("Could not resume optional family {family}: {error:?}");
            }
        }
    }
    managed_library::recover(state).await?;
    for (family, bytes) in registry::DEFAULT_PACKS {
        if !marker(&dir, family).exists() {
            let pack =
                registry::decode(bytes, &registry::bundled().families[*family]).map_err(failure)?;
            stage(&dir, family, &pack)?;
            apply_pending(state, &dir, &[(*family).to_owned()]).await?;
        }
    }
    Ok(())
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/local-library", get(status))
        .route(
            "/api/v1/local-library/registry",
            get(registry_status).post(refresh_registry),
        )
        .route(
            "/api/v1/local-library/official-model",
            post(managed_library::official),
        )
        .route(
            "/api/v1/local-library/catalog",
            get(managed_library::catalog),
        )
        .route(
            "/api/v1/local-library/transfer",
            post(managed_library::transfer)
                .layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route("/api/v1/local-library/install-batch", post(install_batch))
        .route(
            "/api/v1/local-library/models3d-registry",
            get(models3d_registry_status).post(refresh_models3d_registry),
        )
        .route(
            "/api/v1/local-library/models3d-registry/packs/:pack",
            post(install_models3d_pack),
        )
        .route(
            "/api/v1/local-library/models3d-registry/fetch/:sha256",
            post(fetch_models3d_item),
        )
        .route("/api/v1/local-library/license", get(license))
        .route("/api/v1/local-library/:family", post(install))
}

async fn status(State(state): State<AppState>) -> Result<Json<BTreeMap<String, bool>>, ApiError> {
    Ok(Json(installed(
        &state,
        &registry::current(&metadata(&state)),
    )))
}

fn installed(state: &AppState, cat: &registry::Catalog) -> BTreeMap<String, bool> {
    let dir = metadata(state);
    let old = legacy(state);
    cat.families
        .keys()
        .map(|family| {
            let done = marker(&dir, family).is_file() || marker(&old, family).is_file();
            (family.clone(), done)
        })
        .collect()
}

async fn registry_status(State(state): State<AppState>) -> Json<Value> {
    let cat = registry::current(&metadata(&state));
    Json(json!({"version": cat.version, "families": installed(&state, &cat)}))
}

async fn refresh_registry(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let _guard = DOWNLOAD.lock().await;
    let dir = metadata(&state);
    let cat = tokio::task::spawn_blocking(move || registry::refresh(&dir))
        .await
        .map_err(failure)?
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(
        json!({"version": cat.version, "families": installed(&state, &cat)}),
    ))
}

async fn install(
    State(state): State<AppState>,
    Path(family): Path<String>,
) -> Result<Json<bool>, ApiError> {
    install_families(&state, &[family]).await?;
    Ok(Json(true))
}

async fn install_batch(
    State(state): State<AppState>,
    Json(families): Json<Vec<String>>,
) -> Result<Json<bool>, ApiError> {
    if families.is_empty() || families.len() > 12 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Expected 1 to 12 library families",
        ));
    }
    install_families(&state, &families).await?;
    Ok(Json(true))
}

async fn install_families(state: &AppState, families: &[String]) -> Result<(), ApiError> {
    let _download = DOWNLOAD.lock().await;
    let dir = metadata(state);
    let old = legacy(state);
    let cat = registry::current(&dir);
    let mut staged = Vec::new();
    for family in families {
        let spec = cat
            .families
            .get(family)
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Unknown AIR-eda library"))?;
        if marker(&dir, family).is_file()
            || marker(&old, family).is_file()
            || staged.contains(family)
        {
            continue;
        }
        if !pending(&dir, family).try_exists().map_err(failure)? {
            let tag = cat.version.clone();
            let spec = spec.clone();
            let name = family.clone();
            let directory = dir.clone();
            tokio::task::spawn_blocking(move || {
                let pack = registry::fetch_pack(&tag, &name, &spec)
                    .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("{name}: {e}")))?;
                stage(&directory, &name, &pack)
            })
            .await
            .map_err(failure)??;
        }
        staged.push(family.clone());
    }
    apply_pending(state, &dir, &staged).await
}

async fn license() -> &'static str {
    concat!(
        include_str!("registry/NOTICE.txt"),
        "\n",
        include_str!("kicad/LICENSE-KiCad.md"),
        "\n",
        include_str!("kicad/LICENSE-CC-BY-SA-4.0.txt")
    )
}

async fn models3d_registry_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(crate::model_registry::status(&state.model_registry_dir())))
}

async fn refresh_models3d_registry(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let _guard = MODELS3D_DOWNLOAD.lock().await;
    let dir = state.model_registry_dir();
    let status = tokio::task::spawn_blocking(move || {
        crate::model_registry::refresh(&dir)?;
        Ok::<_, String>(crate::model_registry::status(&dir))
    })
    .await
    .map_err(failure)?
    .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!(status)))
}

async fn install_models3d_pack(
    State(state): State<AppState>,
    Path(pack): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let _guard = MODELS3D_DOWNLOAD.lock().await;
    let dir = state.model_registry_dir();
    let installed = tokio::task::spawn_blocking(move || crate::model_registry::install_pack(&dir, &pack))
        .await
        .map_err(failure)?
        .map_err(|e| {
            let status = if e.starts_with("Unknown 3D model pack") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_GATEWAY
            };
            ApiError::new(status, e)
        })?;
    Ok(Json(json!({
        "installed_models": installed,
        "registry": crate::model_registry::status(&state.model_registry_dir()),
    })))
}

async fn fetch_models3d_item(
    State(state): State<AppState>,
    Path(sha256): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !crate::model_registry::valid_sha256(&sha256) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Invalid SHA-256 digest"));
    }
    let _guard = MODELS3D_DOWNLOAD.lock().await;
    let dir = state.model_registry_dir();
    let key = sha256.clone();
    tokio::task::spawn_blocking(move || crate::model_registry::fetch_and_cache_model(&dir, &key))
        .await
        .map_err(failure)?
        .map_err(|e| {
            let status = if e.starts_with("unknown 3D model sha256") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_GATEWAY
            };
            ApiError::new(status, e)
        })?;
    Ok(Json(json!({ "sha256": sha256, "cached": true })))
}
