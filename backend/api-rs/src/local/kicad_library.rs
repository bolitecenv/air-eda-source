//! Offline starter parts and optional libraries for the single-user distribution.
#[path = "managed_library.rs"]
mod managed_library;
use crate::{
    build_library,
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
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path as FsPath, PathBuf},
    sync::OnceLock,
    time::Duration,
};

const SYMBOLS: &str = "https://gitlab.com/kicad/libraries/kicad-symbols/-/raw/a9012d8971ef2ea3243ffc9f19a5b4f153d8b334";
const FOOTPRINTS: &str = "https://gitlab.com/kicad/libraries/kicad-footprints/-/raw/e515f1c3213317d436e492c8c06620ef4caca84e";
static DOWNLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Default)]
struct Sources {
    symbols: BTreeMap<String, String>,
    footprints: BTreeMap<String, String>,
}

fn sources() -> &'static Sources {
    static SOURCES: OnceLock<Sources> = OnceLock::new();
    SOURCES.get_or_init(|| {
        let mut catalog = Sources::default();
        for line in include_str!("kicad/SHA256SUMS").lines() {
            let (hash, path) = line.split_once("  ").expect("KiCad SHA256SUMS row");
            if let Some(name) = path
                .strip_prefix("kicad-symbols/")
                .and_then(|p| p.strip_suffix(".kicad_sym"))
            {
                catalog.symbols.insert(name.to_owned(), hash.to_owned());
            } else {
                let (lib, name) = path
                    .strip_prefix("kicad-footprints/")
                    .and_then(|p| p.strip_suffix(".kicad_mod"))
                    .and_then(|p| p.split_once(".pretty/"))
                    .expect("KiCad footprint path");
                catalog
                    .footprints
                    .insert(format!("{lib}:{name}"), hash.to_owned());
            }
        }
        catalog
    })
}

#[derive(Serialize, Deserialize)]
struct Pack {
    footprints: Vec<Value>,
    components: Vec<Value>,
}

fn attribution(source: &str) -> Value {
    json!({"source":"KiCad Library team and contributors", "version":"9.0.0",
        "license":"CC-BY-SA-4.0 with KiCad design exception",
        "url":"https://www.kicad.org/libraries/license/", "original":source,
        "changes":"Converted to AIR-eda symbol and footprint format"})
}

fn source_url(base: &str, segments: &[&str]) -> String {
    let mut url = url::Url::parse(base).expect("official KiCad repository URL");
    url.path_segments_mut().unwrap().extend(segments);
    url.into()
}

fn download(
    agent: &ureq::Agent,
    cache: &FsPath,
    url: &str,
    expected: &str,
) -> Result<String, String> {
    let path = cache.join(expected);
    if let Ok(bytes) = fs::read(&path) {
        if format!("{:x}", Sha256::digest(&bytes)) == expected {
            return String::from_utf8(bytes).map_err(|e| e.to_string());
        }
    }
    let response = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut bytes = Vec::new();
    // The largest symbol file in this pinned release is under 16 MiB.
    response
        .into_reader()
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Err(format!("KiCad file failed checksum verification: {url}"));
    }
    components::atomic_write(&path, &bytes).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn library_names() -> &'static BTreeSet<String> {
    static NAMES: OnceLock<BTreeSet<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names: BTreeSet<_> = sources().symbols.keys().cloned().collect();
        for reference in sources().footprints.keys() {
            if let Some((lib, _)) = reference.split_once(':') {
                names.insert(format!("footprints-{lib}"));
            }
        }
        names
    })
}

fn fetch_symbols(agent: &ureq::Agent, cache: &FsPath, family: &str) -> Result<Vec<Value>, String> {
    let checksum = &sources().symbols[family];
    let url = source_url(SYMBOLS, &[&format!("{family}.kicad_sym")]);
    let source = download(agent, cache, &url, checksum)?;
    let mut parts = Vec::new();
    let mut ids = BTreeSet::new();
    for symbol in crate::kicad_symbol_parse::parse_library(&source) {
        if symbol.pins.is_empty() && symbol.units.iter().all(|u| u.pins.is_empty()) {
            continue;
        }
        let name = format!("{family}:{}", symbol.name);
        let mut id = build_library::footprint_slug(&name);
        if id.len() > 170 || !ids.insert(id.clone()) {
            id.truncate(160);
            id.push('_');
            id.push_str(&format!("{:x}", Sha256::digest(name.as_bytes()))[..16]);
            if !ids.insert(id.clone()) {
                return Err(format!("Duplicate symbol: {name}"));
            }
        }
        let footprint = symbol.footprint.as_deref().unwrap_or("");
        parts.push(json!({"id":id,"version":1,"name":name,
            "category":build_library::category_for(symbol.reference.as_deref()),"tags":["KiCad",family],
            "symbol":build_library::symbol_block(&symbol,&name),"footprint":{"name":footprint},
            "attribution":attribution(&url)}));
    }
    if parts.is_empty() {
        return Err(format!("No symbols with electrical pins in {family}"));
    }
    Ok(parts)
}

fn fetch_pack(family: &str, cache: &FsPath) -> Result<Pack, String> {
    fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(45))
        .build();
    let mut parts = Vec::new();
    let references: BTreeSet<&str> = if let Some(lib) = family.strip_prefix("footprints-") {
        let prefix = format!("{lib}:");
        sources()
            .footprints
            .keys()
            .map(String::as_str)
            .filter(|r| r.starts_with(&prefix))
            .collect()
    } else {
        parts = fetch_symbols(&agent, cache, family)?;
        parts
            .iter()
            .filter_map(|p| p["footprint"]["name"].as_str())
            .filter(|r| sources().footprints.contains_key(*r))
            .collect()
    };
    let mut footprints = Vec::new();
    let mut placeable = BTreeSet::new();
    for reference in references {
        let (lib, name) = reference
            .split_once(':')
            .ok_or("Invalid footprint reference")?;
        let url = source_url(
            FOOTPRINTS,
            &[&format!("{lib}.pretty"), &format!("{name}.kicad_mod")],
        );
        let source = download(&agent, cache, &url, &sources().footprints[reference])?;
        let Some(geometry) = crate::common::footprint::parse_kicad_mod_geometry(&source, name)
            .filter(|g| !g.pads.is_empty())
        else {
            continue;
        };
        placeable.insert(reference.to_owned());
        let mut record = serde_json::to_value(geometry).map_err(|e| e.to_string())?;
        record["ref"] = json!(reference);
        record["name"] = json!(reference);
        record["units"] = json!("canvas");
        record["attribution"] = attribution(&url);
        if let Some(pin) = crate::design_routes::official_3d::reference(reference, &record) {
            record["official_3d"] = pin;
        }
        footprints.push(record);
    }
    if parts.is_empty() && footprints.is_empty() {
        return Err(format!("No footprints with pads in {family}"));
    }
    for part in &mut parts {
        if !placeable.contains(part["footprint"]["name"].as_str().unwrap_or("")) {
            // Keep the upstream reference in the symbol block for inspection.
            part["footprint"]["name"] = json!("");
        }
    }
    Ok(Pack {
        components: parts,
        footprints,
    })
}

/// Generate a single data pack from verified, content-addressed upstream files.
pub(crate) fn export_family(family: &str, cache: &FsPath, output: &FsPath) -> Result<(), String> {
    if !library_names().contains(family) {
        return Err(format!("Unknown KiCad family: {family}"));
    }
    let pack = fetch_pack(family, cache)?;
    let file = fs::File::create(output).map_err(|e| e.to_string())?;
    serde_json::to_writer(std::io::BufWriter::new(file), &pack).map_err(|e| e.to_string())
}

fn metadata(state: &AppState) -> PathBuf {
    state.paths.root.join("kicad-9.0.0")
}
fn marker(state: &AppState, family: &str) -> PathBuf {
    metadata(state).join(format!("{family}.installed"))
}
fn pending(state: &AppState, family: &str) -> PathBuf {
    metadata(state).join(format!("{family}.pending"))
}
fn failure(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

// The journal contains a fully downloaded and verified pack. On a crash it is
// replayed before serving requests. Keep the library writer lock across both
// catalogs; never replace user records, including edited starter parts.
async fn apply(state: &AppState, family: &str, pack: Pack) -> Result<(), ApiError> {
    let _guard = state.library_write.lock().await;
    let done = marker(state, family);
    if done.exists() {
        return Ok(());
    }
    let journal = pending(state, family);
    if !journal.exists() {
        components::atomic_write(&journal, &serde_json::to_vec(&pack).map_err(failure)?)
            .map_err(failure)?;
    }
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
    components::rewrite_footprint_index(&footprints)?;
    components::rewrite_index(&symbols)?;
    components::atomic_write(&done, b"9.0.0\n").map_err(failure)?;
    fs::remove_file(journal).map_err(failure)?;
    Ok(())
}

pub(crate) async fn initialize(state: &AppState) -> Result<(), ApiError> {
    fs::create_dir_all(metadata(state)).map_err(failure)?;
    let mut resume = vec!["starter".to_owned()];
    for entry in fs::read_dir(metadata(state)).map_err(failure)? {
        let name = entry.map_err(failure)?.file_name();
        if let Some(family) = name.to_str().and_then(|n| n.strip_suffix(".pending")) {
            if library_names().contains(family) {
                resume.push(family.to_owned());
            }
        }
    }
    for family in resume {
        if marker(state, &family).exists() {
            continue;
        }
        let pack = match fs::read(pending(state, &family)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(failure)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if family != "starter" {
                    continue;
                }
                serde_json::from_str(include_str!("kicad/starter.json")).map_err(failure)?
            }
            Err(e) => return Err(failure(e)),
        };
        if let Err(error) = apply(state, &family, pack).await {
            if family == "starter" {
                return Err(error);
            }
            tracing::warn!("Could not resume optional KiCad library {family}: {error:?}");
        }
    }
    managed_library::recover(state).await
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/local-library", get(status))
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
        .route("/api/v1/local-library/license", get(license))
        .route("/api/v1/local-library/:family", post(install))
}

async fn status(State(state): State<AppState>) -> Result<Json<BTreeMap<String, bool>>, ApiError> {
    if !marker(&state, "starter").try_exists().map_err(failure)? {
        return Err(failure("Could not initialize the starter library. Check the data folder permissions and free disk space, then restart AIR-eda."));
    }
    let mut installed = BTreeSet::new();
    for entry in fs::read_dir(metadata(&state)).map_err(failure)? {
        let name = entry.map_err(failure)?.file_name();
        if let Some(family) = name.to_str().and_then(|n| n.strip_suffix(".installed")) {
            installed.insert(family.to_owned());
        }
    }
    Ok(Json(
        library_names()
            .iter()
            .map(|name| (name.clone(), installed.contains(name)))
            .collect(),
    ))
}

async fn install(
    State(state): State<AppState>,
    Path(family): Path<String>,
) -> Result<Json<bool>, ApiError> {
    if !library_names().contains(&family) {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Unknown KiCad library",
        ));
    }
    let _download = DOWNLOAD.lock().await;
    if marker(&state, &family).exists() {
        return Ok(Json(true));
    }
    let pack = match fs::read(pending(&state, &family)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(failure)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let name = family.clone();
            let cache = metadata(&state).join("sources");
            tokio::task::spawn_blocking(move || fetch_pack(&name, &cache))
                .await
                .map_err(failure)?
                .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?
        }
        Err(e) => return Err(failure(e)),
    };
    apply(&state, &family, pack).await?;
    Ok(Json(true))
}

async fn license() -> &'static str {
    concat!(
        include_str!("kicad/NOTICE.txt"),
        "\n",
        include_str!("kicad/LICENSE-KiCad.md"),
        "\n",
        include_str!("kicad/LICENSE-CC-BY-SA-4.0.txt")
    )
}
