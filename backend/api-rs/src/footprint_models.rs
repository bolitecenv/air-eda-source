//! Shared 3D models and datasheet heights for footprints.
//!
//! A contribution belongs to one footprint, identified by its library name
//! and its land-pattern fingerprint (`board::land_pattern`), so a model
//! attached once reaches every project that uses the same footprint —
//! including KiCad imports, whose per-instance definitions are matched by
//! registering their pads. Contributions follow the shared-library rules:
//! the server records who made them, only the author or an administrator
//! replaces or removes one, earlier revisions are archived, and each is
//! "unreviewed" until reviewed.
//!
//! Only redistributable models are accepted: the server hands them to every
//! user. Bundled (KiCad pack) models always win; a footprint that has one
//! cannot be given another.
//!
//! Endpoints:
//! - `POST /api/v1/projects/:id/footprint-models/preview` — read-only check.
//! - `POST /api/v1/projects/:id/footprint-models` — contribute (shared write).
//! - `POST /api/v1/projects/:id/footprint-names` — record which library
//!   footprint imported parts were placed from (a project edit).
//! - `GET /api/v1/projects/:id/board/models` — every footprint's model as
//!   the export chooses it (for the 3D viewer).
//! - `GET /api/v1/footprint-models`, `GET|DELETE /api/v1/footprint-models/:id`.
use crate::auth::State;
use crate::routes::{components::atomic_write, shared_library};
use crate::{AppState, ComponentFootprint};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine;
use board_engine_rs::board::land_pattern::{self, CanonicalPad};
use board_engine_rs::board::mechanical::{
    self, choose_model, footprint_entry, footprint_identity, is_back, model_local_bounds,
    resolve_part, Contribution, ModelInfo, ModelLibrary, ModelRef,
};
use board_engine_rs::board::step_model::StepModel;
use core_rs::{ChangeSet, ChangeSetOperation, Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::PathBuf,
    sync::{Arc, RwLock},
};

pub(crate) const SCHEMA: &str = "air-eda.footprint-model/1";
/// Largest model file accepted (decoded).
pub(crate) const MAX_MODEL_BYTES: usize = 16 * 1024 * 1024;
/// Request body limit for the routes that carry a model (base64 + JSON).
pub(crate) const BODY_LIMIT: usize = 24 * 1024 * 1024;
/// Licences under which a model may be handed to every user.
pub(crate) const LICENSES: &[&str] = &[
    "self-made",
    "CC0-1.0",
    "CC-BY-4.0",
    "CC-BY-SA-4.0",
    "KiCad-libraries",
    "manufacturer-redistributable",
];
/// An SMD model's underside further than this from the board face is
/// misplaced (below: it would understate the height).
const SEAT_TOLERANCE_MM: f64 = 0.3;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The contribution id for a footprint name and land pattern.
pub(crate) fn contribution_id(name: &str, fingerprint: &str) -> String {
    let digest = Sha256::digest(format!("{SCHEMA}\n{name}\n{fingerprint}").as_bytes());
    hex(&digest)[..32].to_string()
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn valid_model_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// Contributions on disk, indexed in memory. Files:
/// `<root>/<id>.json` (current), `<root>/history/<id>/<sha>.json` (earlier
/// revisions), `<root>/files/<sha256>.step` (models, content-addressed).
pub(crate) struct FootprintModelStore {
    root: PathBuf,
    records: RwLock<BTreeMap<String, Value>>,
}

impl FootprintModelStore {
    pub(crate) fn load(root: PathBuf) -> Self {
        let mut records = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if path.extension().and_then(|e| e.to_str()) != Some("json") || !valid_id(stem) {
                    continue;
                }
                match fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                {
                    Some(v) if v["ref"].as_str() == Some(stem) => {
                        records.insert(stem.to_string(), v);
                    }
                    _ => eprintln!("footprint-models: skipping unreadable {}", path.display()),
                }
            }
        }
        Self {
            root,
            records: RwLock::new(records),
        }
    }

    pub(crate) fn empty() -> Self {
        Self {
            root: PathBuf::new(),
            records: RwLock::new(BTreeMap::new()),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.json"))
    }

    pub(crate) fn get(&self, id: &str) -> Option<Value> {
        self.records.read().ok()?.get(id).cloned()
    }

    pub(crate) fn all(&self) -> Vec<Value> {
        self.records
            .read()
            .map(|r| r.values().cloned().collect())
            .unwrap_or_default()
    }

    fn insert(&self, record: Value) {
        if let (Ok(mut records), Some(id)) = (self.records.write(), record["ref"].as_str()) {
            records.insert(id.to_string(), record.clone());
        }
    }

    fn remove(&self, id: &str) {
        if let Ok(mut records) = self.records.write() {
            records.remove(id);
        }
    }

    pub(crate) fn find(&self, name: &str, fingerprint: &str) -> Option<Contribution> {
        let record = self.get(&contribution_id(name, fingerprint))?;
        (record["footprint_name"].as_str() == Some(name)
            && record["land_pattern"].as_str() == Some(fingerprint))
        .then(|| to_contribution(&record))
        .flatten()
    }

    /// A contributed model file, verified against its name.
    pub(crate) fn read_model(&self, id: &str) -> Option<Vec<u8>> {
        if !valid_model_id(id) {
            return None;
        }
        let bytes = fs::read(self.root.join("files").join(format!("{id}.step"))).ok()?;
        (hex(&Sha256::digest(&bytes)) == id).then_some(bytes)
    }

    fn store_model(&self, bytes: &[u8]) -> std::io::Result<String> {
        let id = hex(&Sha256::digest(bytes));
        let dir = self.root.join("files");
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{id}.step"));
        if self.read_model(&id).is_none() {
            atomic_write(&path, bytes)?;
        }
        Ok(id)
    }
}

fn xyz(v: &Value, default: f64) -> [f64; 3] {
    [0, 1, 2].map(|k| v[k].as_f64().unwrap_or(default))
}

fn to_contribution(record: &Value) -> Option<Contribution> {
    let pads: Vec<CanonicalPad> = serde_json::from_value(record["pads"].clone()).ok()?;
    let model = record["model"].as_object().map(|_| ModelRef {
        id: record["model"]["model_id"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        offset: xyz(&record["model"]["offset"], 0.0),
        scale: xyz(&record["model"]["scale"], 1.0),
        rotate: xyz(&record["model"]["rotate"], 0.0),
    });
    Some(Contribution {
        id: record["ref"].as_str()?.to_string(),
        revision: record["sharing"]["revision"].as_u64().unwrap_or(0),
        review_status: record["sharing"]["review_status"]
            .as_str()
            .unwrap_or("local")
            .to_string(),
        pads,
        model,
        declared_height_mm: record["declared_height"]["mm"].as_f64(),
    })
}

/// The server's models: the bundled pack (or locally installed / cached official
/// KiCad STEP files in desktop mode), shared contributions, and AIR-eda 3D registry cache.
pub(crate) struct ServerModels {
    pub(crate) pack: Option<Arc<crate::model_assets::ModelAssets>>,
    pub(crate) contributions: Arc<FootprintModelStore>,
    pub(crate) official_cache_dir: Option<PathBuf>,
    pub(crate) registry_dir: Option<PathBuf>,
    pub(crate) enable_local_kicad_3d: bool,
}

impl ModelLibrary for ServerModels {
    fn footprint_model(&self, footprint_ref: &str) -> Option<ModelRef> {
        let pack = self.pack.as_ref()?;
        crate::board_3d::BundledModels(pack).footprint_model(footprint_ref)
    }
    fn source_model(&self, source_path: &str) -> Option<String> {
        self.pack
            .as_ref()?
            .source_model(source_path)
            .map(str::to_string)
    }
    fn read(&self, id: &str) -> Option<Vec<u8>> {
        self.pack
            .as_ref()
            .and_then(|p| p.read(id))
            .or_else(|| self.contributions.read_model(id))
            .or_else(|| {
                self.registry_dir
                    .as_deref()
                    .and_then(|dir| crate::model_registry::read_verified_local(dir, id))
            })
            .or_else(|| {
                crate::design_routes::official_3d::read_verified_local(
                    self.official_cache_dir.as_deref(),
                    self.enable_local_kicad_3d,
                    id,
                )
            })
    }
    fn contribution(&self, name: &str, fingerprint: &str) -> Option<Contribution> {
        self.contributions.find(name, fingerprint)
    }
    fn official_footprint_model(&self, footprint_ref: &str) -> Option<ModelRef> {
        if let Some(dir) = self.registry_dir.as_deref() {
            if let Some(m) = crate::model_registry::lookup_footprint(dir, footprint_ref) {
                if crate::model_registry::has_local_model(dir, &m.sha256) {
                    return Some(ModelRef {
                        id: m.sha256,
                        offset: m.offset,
                        scale: m.scale,
                        rotate: m.rotate,
                    });
                }
            }
        }
        if self.pack.is_some() {
            return None;
        }
        let meta = crate::design_routes::official_3d::lookup_footprint(footprint_ref)?;
        if crate::design_routes::official_3d::has_local_model(
            self.official_cache_dir.as_deref(),
            self.enable_local_kicad_3d,
            meta.sha256,
        ) {
            return Some(ModelRef {
                id: meta.sha256.to_string(),
                offset: meta.offset,
                scale: meta.scale,
                rotate: meta.rotate,
            });
        }
        None
    }
    fn official_source_model(&self, source_path: &str) -> Option<String> {
        if self.pack.is_some() {
            return None;
        }
        let meta = crate::design_routes::official_3d::lookup_source_path(source_path)?;
        if crate::design_routes::official_3d::has_local_model(
            self.official_cache_dir.as_deref(),
            self.enable_local_kicad_3d,
            meta.sha256,
        ) {
            return Some(meta.sha256.to_string());
        }
        None
    }
}

impl AppState {
    pub(crate) fn official_3d_cache_dir(&self) -> PathBuf {
        self.paths.root.join("official-3d-cache")
    }

    pub(crate) fn model_registry_dir(&self) -> PathBuf {
        self.paths.root.join("air-eda-3d-models")
    }

    pub(crate) fn server_models(&self) -> ServerModels {
        ServerModels {
            pack: self.model_assets.clone(),
            contributions: self.footprint_models.clone(),
            official_cache_dir: self
                .model_assets
                .is_none()
                .then(|| self.official_3d_cache_dir()),
            registry_dir: Some(self.model_registry_dir()),
            enable_local_kicad_3d: self.enable_local_kicad_3d,
        }
    }
}

/// One proposed contribution standing in for the stored one (preview).
struct WithCandidate<'a> {
    base: &'a dyn ModelLibrary,
    name: String,
    fingerprint: String,
    candidate: Contribution,
    upload: Option<(String, Vec<u8>)>,
}

impl ModelLibrary for WithCandidate<'_> {
    fn footprint_model(&self, r: &str) -> Option<ModelRef> {
        self.base.footprint_model(r)
    }
    fn source_model(&self, p: &str) -> Option<String> {
        self.base.source_model(p)
    }
    fn read(&self, id: &str) -> Option<Vec<u8>> {
        match &self.upload {
            Some((u, bytes)) if u == id => Some(bytes.clone()),
            _ => self.base.read(id),
        }
    }
    fn contribution(&self, name: &str, fingerprint: &str) -> Option<Contribution> {
        if name == self.name && fingerprint == self.fingerprint {
            Some(self.candidate.clone())
        } else {
            self.base.contribution(name, fingerprint)
        }
    }
    fn official_footprint_model(&self, r: &str) -> Option<ModelRef> {
        self.base.official_footprint_model(r)
    }
    fn official_source_model(&self, p: &str) -> Option<String> {
        self.base.official_source_model(p)
    }
}

// ── Requests ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeclaredHeight {
    /// Maximum body height above the board face, mm (from the datasheet).
    pub mm: f64,
    /// The document it comes from (title or part number + revision).
    pub document: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelRequest {
    /// The board part to attach to: its id or its reference designator.
    pub part: String,
    /// For a KiCad import whose library name was not recorded: the name to
    /// preview with (record it with footprint-names before contributing).
    #[serde(default)]
    pub footprint_name: Option<String>,
    /// A new model file (STEP), base64.
    #[serde(default)]
    pub step_base64: Option<String>,
    /// Or an existing model: a bundled pack model or a contributed one.
    #[serde(default)]
    pub model_id: Option<String>,
    /// KiCad model offset (mm) and rotation (degrees) about the footprint
    /// origin. Scale is always 1.
    #[serde(default)]
    pub offset: Option<[f64; 3]>,
    #[serde(default)]
    pub rotate: Option<[f64; 3]>,
    #[serde(default)]
    pub declared_height: Option<DeclaredHeight>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub source: Option<SourceInfo>,
    /// Replacing your own contribution: its current revision.
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

#[derive(Default)]
struct Analysis {
    report: Value,
    problems: Vec<String>,
    /// The record to store, when there are no problems.
    record: Option<Value>,
    upload: Option<Vec<u8>>,
    contribution_id: Option<String>,
    existing: Option<Value>,
}

fn find_part<'a>(project: &'a Project, key: &str) -> Result<&'a core_rs::BoardPart, String> {
    let key = key.trim();
    if let Some(p) = project.board.parts.iter().find(|p| p.id == key) {
        return Ok(p);
    }
    let matches: Vec<_> = project
        .board
        .parts
        .iter()
        .filter(|p| p.refdes.eq_ignore_ascii_case(key))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("no board part has id or refdes {key}")),
        _ => Err(format!(
            "refdes {key} is used by several parts; pass the part id"
        )),
    }
}

fn clean(text: &Option<String>) -> Option<String> {
    text.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.chars().any(char::is_control)
}

fn summary(record: &Value) -> Value {
    json!({
        "contribution_id": record["ref"],
        "footprint_name": record["footprint_name"],
        "land_pattern": record["land_pattern"],
        "has_model": record["model"].is_object(),
        "model_id": record["model"]["model_id"],
        "declared_height_mm": record["declared_height"]["mm"],
        "license": record["license"],
        "created_by": record["sharing"]["created_by"],
        "revision": record["sharing"]["revision"],
        "review_status": record["sharing"]["review_status"],
    })
}

fn r3(v: [f64; 3]) -> [f64; 3] {
    v.map(|x| (x * 1e4).round() / 1e4)
}

/// Check a proposed contribution against the board part it is attached
/// to. Never writes.
fn analyze(
    state: &AppState,
    project: &Project,
    mut library: HashMap<String, ComponentFootprint>,
    request: &ModelRequest,
) -> Result<Analysis, String> {
    let part = find_part(project, &request.part)?;
    let models = state.server_models();
    let mut problems = Vec::new();
    let mut warnings = Vec::new();
    let entry = footprint_entry(&part.footprint_ref, &library)
        .ok_or_else(|| format!("{} has no footprint geometry", part.refdes))?
        .clone();
    let mut identity = footprint_identity(&part.footprint_ref, &entry)
        .ok_or_else(|| format!("{} has no footprint geometry", part.refdes))?;
    let proposed_name = clean(&request.footprint_name);
    if let Some(n) = &proposed_name {
        if !valid_name(n) {
            return Err(
                "footprint_name must be 1-200 characters without control characters".into(),
            );
        }
    }
    let recorded = identity.name.clone();
    match (&recorded, &proposed_name) {
        (Some(have), Some(want)) if have != want => problems.push(format!(
            "this footprint is already recorded as {have}; footprint_name {want} does not apply"
        )),
        (None, Some(want)) => {
            identity.name = Some(want.clone());
            if let Some(e) = library.get_mut(part.footprint_ref.trim()) {
                e.source_footprint = Some(want.clone());
            }
        }
        _ => {}
    }
    let name_recorded = recorded.is_some();
    let name = identity.name.clone();
    if name.is_none() {
        problems.push("this imported footprint has no recorded library name: pass footprint_name (see candidates) to preview, then record it with footprint-names".into());
    } else if !name_recorded {
        problems.push(format!(
            "record the name first: footprint-names with parts [{}] and footprint_name {}",
            part.refdes,
            name.as_deref().unwrap_or_default()
        ));
    }
    let fingerprint = identity.fingerprint.clone();
    let mirrored = identity.imported && is_back(part) && !part.flipped;
    let geometry = entry.footprint_model.as_ref().unwrap();
    let origin = entry
        .origin
        .unwrap_or([geometry.width / 2.0, geometry.height / 2.0]);
    let pads = land_pattern::canonical_pads(geometry, origin, mirrored);

    // Bundled models win.
    let pack_only = ServerModels {
        pack: models.pack.clone(),
        contributions: Arc::new(FootprintModelStore::empty()),
        official_cache_dir: None,
        registry_dir: None,
        enable_local_kicad_3d: false,
    };
    let bundled = choose_model(part, &library, Some(&pack_only));
    if bundled.source == Some("bundled") {
        problems.push("this footprint already has a bundled (KiCad library) model; it cannot be replaced by a contribution".into());
    }

    // Who else matches.
    let contribution_id = name.as_deref().map(|n| contribution_id(n, &fingerprint));
    let existing = contribution_id
        .as_deref()
        .and_then(|id| models.contributions.get(id));
    let candidates: Vec<Value> = models
        .contributions
        .all()
        .iter()
        .filter(|r| r["land_pattern"].as_str() == Some(&fingerprint))
        .filter(|r| r["ref"].as_str() != contribution_id.as_deref())
        .map(summary)
        .collect();
    // Library footprints with the same pads: the names an unnamed import
    // may have been placed from (bundled ones bring their KiCad model).
    let library_candidates: Vec<Value> = if name_recorded {
        Vec::new()
    } else {
        let mut found: Vec<(String, bool)> = library
            .iter()
            .filter(|(r, _)| !r.starts_with("KiCad:"))
            .filter_map(|(r, e)| {
                let id = footprint_identity(r, e)?;
                (id.fingerprint == fingerprint)
                    .then(|| (r.clone(), models.footprint_model(r).is_some()))
            })
            .collect();
        found.sort();
        found
            .into_iter()
            .take(20)
            .map(|(r, bundled)| json!({"footprint_name": r, "bundled_model": bundled}))
            .collect()
    };
    let same_pattern: Vec<Value> = project
        .board
        .parts
        .iter()
        .filter(|p| p.id != part.id)
        .filter_map(|p| {
            let e = footprint_entry(&p.footprint_ref, &library)?;
            let id = footprint_identity(&p.footprint_ref, e)?;
            (id.fingerprint == fingerprint).then(|| {
                json!({"part_id": p.id, "refdes": p.refdes, "footprint_ref": p.footprint_ref,
                       "footprint_name": id.name, "would_use_this": id.name == name})
            })
        })
        .collect();

    // Ownership of an existing contribution.
    let me = &state.workspace.account.id;
    if let Some(old) = &existing {
        let author = old["sharing"]["created_by"]["id"].as_str();
        let mine = state.auth.is_none() || author == Some(me.as_str());
        if !mine && !crate::auth::is_administrator(state) {
            problems.push(format!(
                "{} already has a contribution ({}) by {}; only its author or an administrator can replace it",
                name.as_deref().unwrap_or_default(),
                old["ref"].as_str().unwrap_or_default(),
                old["sharing"]["created_by"]["name"].as_str().unwrap_or("another user")
            ));
        } else if request.expected_revision != old["sharing"]["revision"].as_u64()
            && state.auth.is_some()
        {
            problems.push(format!(
                "replacing the existing contribution needs expected_revision {}",
                old["sharing"]["revision"]
            ));
        }
    }

    // The model.
    let mut upload = None;
    let mut model_value = Value::Null;
    let mut model_report = Value::Null;
    let model_ref = match (&request.step_base64, &request.model_id) {
        (Some(_), Some(_)) => {
            problems.push("pass step_base64 or model_id, not both".into());
            None
        }
        (Some(b64), None) => match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
            Err(_) => {
                problems.push("step_base64 is not valid base64".into());
                None
            }
            Ok(bytes) if bytes.len() > MAX_MODEL_BYTES => {
                problems.push(format!(
                    "the model is {} bytes; the limit is {MAX_MODEL_BYTES}",
                    bytes.len()
                ));
                None
            }
            Ok(bytes) => {
                let id = hex(&Sha256::digest(&bytes));
                upload = Some(bytes);
                Some((id, "contributed"))
            }
        },
        (None, Some(id)) => {
            let id = id.trim().to_lowercase();
            let bundled = models.pack.as_ref().and_then(|p| p.read(&id)).is_some();
            if bundled {
                Some((id, "bundled"))
            } else if models.contributions.read_model(&id).is_some() {
                Some((id, "contributed"))
            } else {
                problems.push(format!(
                    "model_id {id} is neither a bundled nor a contributed model"
                ));
                None
            }
        }
        (None, None) => None,
    };
    let offset = request.offset.unwrap_or([0.0; 3]);
    let rotate = request.rotate.unwrap_or([0.0; 3]);
    if offset
        .iter()
        .chain(&rotate)
        .any(|v| !v.is_finite() || v.abs() > 1000.0)
    {
        problems.push("offset and rotate must be finite and within ±1000".into());
    }
    let mut model_height = None;
    if let Some((id, origin_kind)) = &model_ref {
        let bytes = upload
            .clone()
            .or_else(|| models.read(id))
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        if !text.trim_start().starts_with("ISO-10303-21") {
            problems.push("the model is not a STEP (ISO-10303-21) file".into());
        }
        match StepModel::parse(&text) {
            Err(e) => problems.push(format!("the model cannot be read: {e}")),
            Ok(parsed) => {
                match parsed.bounds {
                    None => problems.push(format!(
                        "the model has no measurable geometry: {}",
                        parsed.bounds_note.as_deref().unwrap_or("no bounds")
                    )),
                    Some(native) => {
                        let mref = ModelRef {
                            id: id.clone(),
                            offset,
                            scale: [1.0; 3],
                            rotate,
                        };
                        let placed = model_local_bounds(&mref, &native);
                        let size = [0, 1, 2].map(|k| native[1][k] - native[0][k]);
                        if size.iter().any(|s| *s > 300.0) {
                            problems.push(format!(
                                "the model is {:.1} x {:.1} x {:.1} mm; check its units",
                                size[0], size[1], size[2]
                            ));
                        }
                        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                        for p in &pads {
                            lo = [lo[0].min(p.x - p.w / 2.0), lo[1].min(p.y - p.h / 2.0)];
                            hi = [hi[0].max(p.x + p.w / 2.0), hi[1].max(p.y + p.h / 2.0)];
                        }
                        let ix = (hi[0].min(placed[1][0]) - lo[0].max(placed[0][0])).max(0.0);
                        let iy = (hi[1].min(placed[1][1]) - lo[1].max(placed[0][1])).max(0.0);
                        // Of the smaller footprint: a body inside the pad span
                        // (leads reaching out to the pads) overlaps fully.
                        let pad_area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
                        let model_area =
                            (placed[1][0] - placed[0][0]) * (placed[1][1] - placed[0][1]);
                        let overlap = ix * iy / pad_area.min(model_area).max(1e-9);
                        let smd = pads.iter().all(|p| p.hole.is_none());
                        let bottom = placed[0][2];
                        let top = placed[1][2];
                        model_height = Some(top.max(0.0));
                        if overlap <= 0.0 {
                            problems.push("the placed model does not sit over the pads: check offset and rotate".into());
                        } else if overlap < 0.5 {
                            warnings.push(format!(
                            "the placed model and the pads overlap by only {:.0}%: check offset and rotate",
                            overlap * 100.0
                        ));
                        }
                        if smd && bottom < -SEAT_TOLERANCE_MM {
                            problems.push(format!(
                            "the model sinks {:.2} mm below the board face, which would understate its height: raise offset z",
                            -bottom
                        ));
                        } else if smd && bottom > SEAT_TOLERANCE_MM {
                            warnings.push(format!(
                            "the model floats {bottom:.2} mm above the board face (its height is overstated)"
                        ));
                        }
                        let pad_centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
                        let model_centre = [
                            (placed[0][0] + placed[1][0]) / 2.0,
                            (placed[0][1] + placed[1][1]) / 2.0,
                        ];
                        let shift = [
                            pad_centre[0] - model_centre[0],
                            pad_centre[1] - model_centre[1],
                            if smd { -bottom } else { 0.0 },
                        ];
                        let suggested = (shift.iter().any(|v| v.abs() > 0.05)).then(|| {
                            r3([
                                offset[0] + shift[0],
                                offset[1] + shift[1],
                                offset[2] + shift[2],
                            ])
                        });
                        let pads_bounds = [[lo[0], lo[1]], [hi[0], hi[1]]]
                            .map(|p| p.map(|v| (v * 1e4).round() / 1e4));
                        model_report = json!({
                            "model_id": id,
                            "origin": origin_kind,
                            "bytes": bytes.len(),
                            "unit_mm": parsed.unit_mm,
                            "native_bounds_mm": [r3(native[0]), r3(native[1])],
                            "placed_bounds_mm": [r3(placed[0]), r3(placed[1])],
                            "pads_bounds_mm": pads_bounds,
                            "pad_overlap": (overlap * 1000.0).round() / 1000.0,
                            "surface_mount": smd,
                            "height_mm": (top.max(0.0) * 1e4).round() / 1e4,
                            "underside_mm": (bottom * 1e4).round() / 1e4,
                            "suggested_offset": suggested,
                            "frame": "mm about the footprint origin, Y up, Z up from the board face; the footprint unrotated as stored for this part",
                        });
                        model_value = json!({
                            "model_id": id, "origin": origin_kind, "offset": offset,
                            "rotate": rotate, "scale": [1.0, 1.0, 1.0],
                            "unit_mm": parsed.unit_mm, "bytes": bytes.len(),
                            "placed_bounds_mm": [r3(placed[0]), r3(placed[1])],
                        });
                    }
                }
            }
        }
    }

    // The datasheet height.
    let declared = request.declared_height.clone();
    if let Some(d) = &declared {
        if !(d.mm.is_finite() && d.mm > 0.0 && d.mm <= 100.0) {
            problems.push("declared_height.mm must be above 0 and at most 100".into());
        }
        if d.document.trim().is_empty() {
            problems.push("declared_height.document must name the datasheet it comes from".into());
        }
        if let Some(h) = model_height {
            if d.mm > h + 0.05 {
                warnings.push(format!(
                    "the model is {:.2} mm tall but the datasheet says {} mm: the declared height will be used; is this the right model?",
                    h, d.mm
                ));
            } else if h > d.mm + 0.5 {
                warnings.push(format!(
                    "the model ({h:.2} mm) is much taller than the datasheet height ({} mm): is this the right model?",
                    d.mm
                ));
            }
        }
    }
    if model_ref.is_none() && declared.is_none() && request.step_base64.is_none() {
        problems.push("give a model (step_base64 or model_id) and/or a declared_height".into());
    }

    // Licence and source (the model is handed to every user).
    let license = clean(&request.license);
    let source = request.source.clone().unwrap_or_default();
    let license = match (&model_ref, license) {
        (Some((_, "bundled")), None) => Some("KiCad-libraries".to_string()),
        (Some(_), None) => {
            problems.push(format!(
                "a model needs a license that lets the server share it: one of {}",
                LICENSES.join(", ")
            ));
            None
        }
        (_, Some(l)) if !LICENSES.contains(&l.as_str()) => {
            problems.push(format!(
                "license {l} is not accepted: models are shared with every user, so use one of {}",
                LICENSES.join(", ")
            ));
            None
        }
        (_, l) => l,
    };
    match license.as_deref() {
        Some("manufacturer-redistributable") if clean(&source.url).is_none() => problems.push(
            "manufacturer-redistributable needs source.url: the page whose terms allow redistribution"
                .into(),
        ),
        Some("CC-BY-4.0" | "CC-BY-SA-4.0") if clean(&source.attribution).is_none() => problems
            .push("a CC-BY licence needs source.attribution (who made the model)".into()),
        _ => {}
    }

    // How it lands on this part, through the same code as the export.
    let candidate = Contribution {
        id: contribution_id.clone().unwrap_or_default(),
        revision: existing
            .as_ref()
            .and_then(|o| o["sharing"]["revision"].as_u64())
            .unwrap_or(0)
            + 1,
        review_status: "unreviewed".into(),
        pads: pads.clone(),
        model: model_ref.as_ref().map(|(id, _)| ModelRef {
            id: id.clone(),
            offset,
            scale: [1.0; 3],
            rotate,
        }),
        declared_height_mm: declared.as_ref().map(|d| d.mm),
    };
    let mut instance = Value::Null;
    if let Some(n) = &name {
        let overlay = WithCandidate {
            base: &models,
            name: n.clone(),
            fingerprint: fingerprint.clone(),
            candidate: candidate.clone(),
            upload: upload
                .as_ref()
                .zip(model_ref.as_ref())
                .map(|(b, (id, _))| (id.clone(), b.clone())),
        };
        let mut info = |m: &ModelRef| -> Result<ModelInfo, String> {
            let bytes = overlay.read(&m.id).ok_or("the model file is missing")?;
            StepModel::parse(&String::from_utf8_lossy(&bytes))
                .map(|s| ModelInfo {
                    bounds: s.bounds,
                    bounds_note: s.bounds_note,
                })
                .map_err(|e| e.to_string())
        };
        let thickness = mechanical::board_thickness_mm(project);
        if bundled.source != Some("bundled") {
            if let Some(body) = resolve_part(
                part,
                &library,
                Some(&overlay),
                &mut info,
                [0.0, 0.0],
                thickness,
            ) {
                if body.model.is_none() && model_ref.is_some() {
                    if let Some(note) = &body.model_note {
                        problems.push(format!(
                            "the model cannot be placed on {}: {note}",
                            part.refdes
                        ));
                    }
                }
                instance = json!({
                    "part_id": part.id, "refdes": part.refdes,
                    "side": if body.back { "bottom" } else { "top" },
                    "height_mm": body.height.map(|h| (h * 1e4).round() / 1e4),
                    "height_source": body.height_source,
                    "geometry": if body.model.is_some() {
                        "model"
                    } else if body.parametric.is_some() {
                        "parametric"
                    } else if body.non_physical {
                        "none"
                    } else {
                        "box"
                    },
                    "notes": body.notes,
                });
            }
        }
    }

    let record = name.as_ref().map(|n| {
        let mut r = json!({
            "ref": contribution_id.clone().unwrap_or_default(),
            "schema": SCHEMA,
            "footprint_name": n,
            "land_pattern": fingerprint,
            "pads": pads,
            "model": model_value,
            "declared_height": declared,
            "license": license,
            "source": source,
            "attached_from": if identity.imported { "kicad_import" } else { "library_footprint" },
        });
        if let Some(rev) = request.expected_revision {
            r["sharing"] = json!({"revision": rev});
        }
        r
    });
    let next_action = if !problems.is_empty() {
        "Fix the problems above and preview again; nothing was stored."
    } else if existing.is_some() {
        "Ready: contribute_footprint_model replaces your existing contribution (a new revision)."
    } else {
        "Ready: contribute_footprint_model shares this with every user of the footprint."
    };
    let report = json!({
        "ok": problems.is_empty(),
        "problems": problems,
        "warnings": warnings,
        "part": {"part_id": part.id, "refdes": part.refdes, "footprint_ref": part.footprint_ref},
        "key": {
            "footprint_name": name,
            "name_recorded": name_recorded,
            "land_pattern": fingerprint,
            "contribution_id": contribution_id,
        },
        "existing": existing.as_ref().map(summary),
        "candidates": candidates,
        "library_candidates": library_candidates,
        "parts_with_same_land_pattern": same_pattern,
        "model": model_report,
        "declared_height": declared,
        "license": license,
        "instance": instance,
        "next_action": next_action,
    });
    Ok(Analysis {
        report,
        problems,
        record,
        upload,
        contribution_id,
        existing,
    })
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({"error": message.into()}))).into_response()
}

pub(crate) async fn preview(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ModelRequest>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return error(StatusCode::NOT_FOUND, format!("project not found: {id}"));
    };
    let library = state.project_footprints(project).await;
    match analyze(&state, project, library, &request) {
        Ok(a) => Json(a.report).into_response(),
        Err(e) => error(StatusCode::UNPROCESSABLE_ENTITY, e),
    }
}

pub(crate) async fn contribute(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<ModelRequest>,
) -> Response {
    if let Err(e) = shared_library::check_scope(&state) {
        return e.into_response();
    }
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return error(StatusCode::NOT_FOUND, format!("project not found: {id}"));
    };
    let library = state.project_footprints(project).await;
    let _guard = state.library_write.lock().await;
    let analysis = match analyze(&state, project, library, &request) {
        Ok(a) => a,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    if !analysis.problems.is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": analysis.problems.join("; "), "preview": analysis.report})),
        )
            .into_response();
    }
    let (Some(mut record), Some(cid)) = (analysis.record, analysis.contribution_id) else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "nothing to contribute");
    };
    let store = &state.footprint_models;
    if let Err(e) = fs::create_dir_all(&store.root) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    if let Some(bytes) = &analysis.upload {
        match store.store_model(bytes) {
            Ok(model_id) if Some(model_id.as_str()) == record["model"]["model_id"].as_str() => {}
            Ok(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "model id mismatch"),
            Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    }
    let path = store.path(&cid);
    let prepared =
        match shared_library::prepare(&state, &path, &record, analysis.existing.is_none()) {
            Ok(r) => r,
            Err(e) => return e.into_response(),
        };
    record = prepared;
    let bytes = match serde_json::to_vec_pretty(&record) {
        Ok(b) => b,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    if let Err(e) = atomic_write(&path, &bytes) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    store.insert(record.clone());
    let mut report = analysis.report;
    report["next_action"] = json!("Stored and shared. Every project whose footprint has this name and land pattern now uses it; re-export the board (export_board_3d) or re-run the board check to see it.");
    (
        if analysis.existing.is_some() {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(json!({"contribution": record, "preview": report})),
    )
        .into_response()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublishRequest {
    pub footprint_name: String,
    pub pads: Vec<CanonicalPad>,
    #[serde(default)]
    pub step_base64: Option<String>,
    #[serde(default)]
    pub offset: Option<[f64; 3]>,
    #[serde(default)]
    pub rotate: Option<[f64; 3]>,
    #[serde(default)]
    pub declared_height: Option<DeclaredHeight>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub source: Option<SourceInfo>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

/// `POST /api/v1/footprint-models/publish`:
/// Project-independent publish/update for sharing a local 3D model (e.g. built in
/// SolidCraft on desktop) to the cloud shared library without needing the project on cloud.
pub(crate) async fn publish(
    State(state): State<AppState>,
    Json(request): Json<PublishRequest>,
) -> Response {
    if let Err(e) = shared_library::check_scope(&state) {
        return e.into_response();
    }
    let name = request.footprint_name.trim().to_string();
    if !valid_name(&name) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "footprint_name must be 1-200 characters without control characters",
        );
    }
    if request.pads.is_empty()
        || request.pads.iter().any(|p| {
            !p.x.is_finite() || !p.y.is_finite() || !p.w.is_finite() || !p.h.is_finite()
        })
    {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "pads must be non-empty with finite coordinates",
        );
    }
    let _guard = state.library_write.lock().await;
    let models = state.server_models();
    let mut problems = Vec::new();
    let fingerprint = land_pattern::fingerprint(&request.pads);
    let cid = contribution_id(&name, &fingerprint);

    if models.pack.as_ref().and_then(|p| p.footprint(&name)).is_some() {
        problems.push(
            "this footprint already has a bundled (KiCad library) model; it cannot be replaced by a contribution"
                .into(),
        );
    }

    let existing = models.contributions.get(&cid);
    let me = &state.workspace.account.id;
    if let Some(old) = &existing {
        let author = old["sharing"]["created_by"]["id"].as_str();
        let mine = state.auth.is_none() || author == Some(me.as_str());
        if !mine && !crate::auth::is_administrator(&state) {
            problems.push(format!(
                "{name} already has a contribution ({cid}) by {}; only its author or an administrator can replace it",
                old["sharing"]["created_by"]["name"]
                    .as_str()
                    .unwrap_or("another user")
            ));
        } else if request.expected_revision != old["sharing"]["revision"].as_u64()
            && state.auth.is_some()
        {
            problems.push(format!(
                "replacing the existing contribution needs expected_revision {}",
                old["sharing"]["revision"]
            ));
        }
    }

    let offset = request.offset.unwrap_or([0.0; 3]);
    let rotate = request.rotate.unwrap_or([0.0; 3]);
    if offset
        .iter()
        .chain(&rotate)
        .any(|v| !v.is_finite() || v.abs() > 1000.0)
    {
        problems.push("offset and rotate must be finite and within ±1000".into());
    }

    let mut upload = None;
    let mut model_value = Value::Null;
    if let Some(b64) = &request.step_base64 {
        match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
            Err(_) => problems.push("step_base64 is not valid base64".into()),
            Ok(bytes) if bytes.len() > MAX_MODEL_BYTES => problems.push(format!(
                "the model is {} bytes; the limit is {MAX_MODEL_BYTES}",
                bytes.len()
            )),
            Ok(bytes) => {
                let id = hex(&Sha256::digest(&bytes));
                let text = String::from_utf8_lossy(&bytes);
                if !text.trim_start().starts_with("ISO-10303-21") {
                    problems.push("the model is not a STEP (ISO-10303-21) file".into());
                } else {
                    match StepModel::parse(&text) {
                        Err(e) => problems.push(format!("the model cannot be read: {e}")),
                        Ok(parsed) => match parsed.bounds {
                            None => problems.push(format!(
                                "the model has no measurable geometry: {}",
                                parsed.bounds_note.as_deref().unwrap_or("no bounds")
                            )),
                            Some(native) => {
                                let mref = ModelRef {
                                    id: id.clone(),
                                    offset,
                                    scale: [1.0; 3],
                                    rotate,
                                };
                                let placed = model_local_bounds(&mref, &native);
                                let size = [0, 1, 2].map(|k| native[1][k] - native[0][k]);
                                if size.iter().any(|s| *s > 300.0) {
                                    problems.push(format!(
                                        "the model is {:.1} x {:.1} x {:.1} mm; check its units",
                                        size[0], size[1], size[2]
                                    ));
                                }
                                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                                for p in &request.pads {
                                    lo = [lo[0].min(p.x - p.w / 2.0), lo[1].min(p.y - p.h / 2.0)];
                                    hi = [hi[0].max(p.x + p.w / 2.0), hi[1].max(p.y + p.h / 2.0)];
                                }
                                let ix = (hi[0].min(placed[1][0]) - lo[0].max(placed[0][0])).max(0.0);
                                let iy = (hi[1].min(placed[1][1]) - lo[1].max(placed[0][1])).max(0.0);
                                let pad_area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
                                let model_area = (placed[1][0] - placed[0][0])
                                    * (placed[1][1] - placed[0][1]);
                                let overlap = ix * iy / pad_area.min(model_area).max(1e-9);
                                let smd = request.pads.iter().all(|p| p.hole.is_none());
                                let bottom = placed[0][2];
                                if overlap <= 0.0 {
                                    problems.push(
                                        "the placed model does not sit over the pads: check offset and rotate"
                                            .into(),
                                    );
                                }
                                if smd && bottom < -SEAT_TOLERANCE_MM {
                                    problems.push(format!(
                                        "the model sinks {:.2} mm below the board face, which would understate its height: raise offset z",
                                        -bottom
                                    ));
                                }
                                model_value = json!({
                                    "model_id": id, "origin": "contributed", "offset": offset,
                                    "rotate": rotate, "scale": [1.0, 1.0, 1.0],
                                    "unit_mm": parsed.unit_mm, "bytes": bytes.len(),
                                    "placed_bounds_mm": [r3(placed[0]), r3(placed[1])],
                                });
                                upload = Some(bytes);
                            }
                        },
                    }
                }
            }
        }
    }

    let declared = request.declared_height.clone();
    if let Some(d) = &declared {
        if !(d.mm.is_finite() && d.mm > 0.0 && d.mm <= 100.0) {
            problems.push("declared_height.mm must be above 0 and at most 100".into());
        }
        if d.document.trim().is_empty() {
            problems.push("declared_height.document must name the datasheet it comes from".into());
        }
    }
    if upload.is_none() && declared.is_none() && request.step_base64.is_none() {
        problems.push("give step_base64 and/or declared_height".into());
    }

    let source = request.source.clone().unwrap_or_default();
    let license = clean(&request.license);
    if upload.is_some() {
        match license.as_deref() {
            None => problems.push(format!(
                "a model needs a license that lets the server share it: one of {}",
                LICENSES.join(", ")
            )),
            Some(l) if !LICENSES.contains(&l) => problems.push(format!(
                "unsupported license {l}; allowed: {}",
                LICENSES.join(", ")
            )),
            Some("manufacturer-redistributable") if clean(&source.url).is_none() => problems.push(
                "manufacturer-redistributable needs source.url: the page whose terms allow redistribution"
                    .into(),
            ),
            Some("CC-BY-4.0" | "CC-BY-SA-4.0") if clean(&source.attribution).is_none() => {
                problems.push("a CC-BY licence needs source.attribution (who made the model)".into())
            }
            _ => {}
        }
    }

    if !problems.is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": problems.join("; "), "problems": problems})),
        )
            .into_response();
    }

    let mut record = json!({
        "ref": cid,
        "schema": SCHEMA,
        "footprint_name": name,
        "land_pattern": fingerprint,
        "pads": request.pads,
        "model": model_value,
        "declared_height": declared,
        "license": license,
        "source": source,
        "attached_from": "desktop_publish",
    });
    if let Some(rev) = request.expected_revision {
        record["sharing"] = json!({"revision": rev});
    }
    let store = &state.footprint_models;
    if let Err(e) = fs::create_dir_all(&store.root) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    if let Some(bytes) = &upload {
        match store.store_model(bytes) {
            Ok(model_id) if Some(model_id.as_str()) == record["model"]["model_id"].as_str() => {}
            Ok(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "model id mismatch"),
            Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    }
    let path = store.path(&cid);
    let prepared = match shared_library::prepare(&state, &path, &record, existing.is_none()) {
        Ok(r) => r,
        Err(e) => return e.into_response(),
    };
    record = prepared;
    let bytes = match serde_json::to_vec_pretty(&record) {
        Ok(b) => b,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    if let Err(e) = atomic_write(&path, &bytes) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    store.insert(record.clone());
    (
        if existing.is_some() {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(json!({"contribution": record})),
    )
        .into_response()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportRequest {
    pub record: Value,
    #[serde(default)]
    pub step_base64: Option<String>,
    #[serde(default)]
    pub overwrite_local: bool,
}

/// `POST /api/v1/footprint-models/import`:
/// Local desktop-only endpoint to cache a cloud-shared footprint model into the
/// local `footprint-models` store after strict SHA-256 and land-pattern verification.
pub(crate) async fn import_synced(
    State(state): State<AppState>,
    Json(request): Json<ImportRequest>,
) -> Response {
    if state.auth.is_some() {
        return error(
            StatusCode::FORBIDDEN,
            "import is only available in local desktop mode",
        );
    }
    let Some(name) = request.record["footprint_name"]
        .as_str()
        .map(|s| s.trim().to_string())
    else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "missing footprint_name");
    };
    if !valid_name(&name) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid footprint_name");
    }
    let Ok(pads) = serde_json::from_value::<Vec<CanonicalPad>>(request.record["pads"].clone())
    else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid pads");
    };
    if pads.is_empty() {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "pads must not be empty");
    }
    let fingerprint = land_pattern::fingerprint(&pads);
    if request.record["land_pattern"].as_str() != Some(fingerprint.as_str()) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "land_pattern fingerprint mismatch",
        );
    }
    let cid = contribution_id(&name, &fingerprint);
    if request.record["ref"].as_str() != Some(cid.as_str()) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "contribution id mismatch",
        );
    }
    let _guard = state.library_write.lock().await;
    let store = &state.footprint_models;
    if let Some(existing) = store.get(&cid) {
        let is_cloud = existing["sync_origin"].as_str() == Some("cloud");
        if !is_cloud && !request.overwrite_local {
            return Json(json!({
                "status": "skipped_local_owned",
                "contribution_id": cid,
                "footprint_name": name,
            }))
            .into_response();
        }
        let existing_rev = existing["sharing"]["revision"].as_u64().unwrap_or(0);
        let incoming_rev = request.record["sharing"]["revision"].as_u64().unwrap_or(0);
        if is_cloud && existing_rev >= incoming_rev && existing["model"] == request.record["model"] {
            return Json(json!({
                "status": "up_to_date",
                "contribution_id": cid,
                "footprint_name": name,
            }))
            .into_response();
        }
    }
    if let Some(model_obj) = request.record["model"].as_object() {
        let Some(model_id) = model_obj.get("model_id").and_then(Value::as_str) else {
            return error(StatusCode::UNPROCESSABLE_ENTITY, "missing model_id");
        };
        if !valid_model_id(model_id) {
            return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid model_id");
        }
        if store.read_model(model_id).is_none() {
            let Some(b64) = &request.step_base64 else {
                return error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "step_base64 is required when model file is not yet cached locally",
                );
            };
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else {
                return error(StatusCode::UNPROCESSABLE_ENTITY, "step_base64 is invalid");
            };
            if bytes.len() > MAX_MODEL_BYTES {
                return error(StatusCode::UNPROCESSABLE_ENTITY, "model exceeds size limit");
            }
            if hex(&Sha256::digest(&bytes)) != model_id {
                return error(StatusCode::UNPROCESSABLE_ENTITY, "STEP SHA-256 mismatch");
            }
            let text = String::from_utf8_lossy(&bytes);
            if !text.trim_start().starts_with("ISO-10303-21") || StepModel::parse(&text).is_err() {
                return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid STEP file");
            }
            if let Err(e) = store.store_model(&bytes) {
                return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
            }
        }
    }
    let mut record = request.record;
    record["sync_origin"] = json!("cloud");
    if let Err(e) = fs::create_dir_all(&store.root) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    let bytes = match serde_json::to_vec_pretty(&record) {
        Ok(b) => b,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    if let Err(e) = atomic_write(&store.path(&cid), &bytes) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    store.insert(record);
    Json(json!({
        "status": "imported",
        "contribution_id": cid,
        "footprint_name": name,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NameRequest {
    /// Board parts (ids or reference designators) placed from this footprint.
    pub parts: Vec<String>,
    /// The library footprint they were placed from ("Library:Name").
    pub footprint_name: String,
}

pub(crate) async fn name_footprints(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<NameRequest>,
) -> Response {
    let name = request.footprint_name.trim().to_string();
    if !valid_name(&name) {
        return error(
            StatusCode::BAD_REQUEST,
            "footprint_name must be 1-200 characters without control characters",
        );
    }
    if request.parts.is_empty() {
        return error(StatusCode::BAD_REQUEST, "parts must not be empty");
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return error(StatusCode::NOT_FOUND, format!("project not found: {id}"));
    };
    let mut operations = Vec::new();
    let mut named = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for key in &request.parts {
        let part = match find_part(project, key) {
            Ok(p) => p,
            Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, e),
        };
        let fp = part.footprint_ref.trim().to_string();
        if !fp.starts_with("KiCad:") {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!(
                    "{} uses library footprint {fp}; its name is already its reference",
                    part.refdes
                ),
            );
        }
        let Some(record) = project.library.footprints.get(&fp) else {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!(
                    "{}'s footprint {fp} is not stored in the project",
                    part.refdes
                ),
            );
        };
        named.push(json!({"part_id": part.id, "refdes": part.refdes, "footprint_ref": fp}));
        if !seen.insert(fp.clone()) || record["source_footprint"].as_str() == Some(name.as_str()) {
            continue;
        }
        let mut record = record.clone();
        record["source_footprint"] = json!(name);
        operations.push(ChangeSetOperation::SetProjectLibraryFootprint {
            id: fp,
            footprint: Some(record),
        });
    }
    if !operations.is_empty() {
        let changeset = ChangeSet {
            id: format!(
                "footprint-names-{}",
                &hex(&Sha256::digest(name.as_bytes()))[..12]
            ),
            author: "air-eda".into(),
            created_at: String::new(),
            rationale: Some(format!("Record that these parts were placed from {name}")),
            operations,
        };
        if let Err(e) =
            crate::projects::apply_changeset_to_project(&state, &id, project, &changeset).await
        {
            return error(StatusCode::UNPROCESSABLE_ENTITY, e);
        }
    }
    // What each named part now gets.
    let library = state.project_footprints(project).await;
    let models = state.server_models();
    for entry in named.iter_mut() {
        let Some(part) = project
            .board
            .parts
            .iter()
            .find(|p| Some(p.id.as_str()) == entry["part_id"].as_str())
        else {
            continue;
        };
        let choice = choose_model(part, &library, Some(&models));
        entry["model_source"] = json!(choice.source);
        entry["contribution"] = json!(choice.contribution.as_ref().map(|c| c.tag()));
        entry["model_note"] = json!(choice.model.err());
    }
    Json(json!({"footprint_name": name, "parts": named})).into_response()
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    land_pattern: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Response {
    let needle = query.q.as_deref().unwrap_or("").to_lowercase();
    let items: Vec<Value> = state
        .footprint_models
        .all()
        .iter()
        .filter(|r| {
            needle.is_empty()
                || r["footprint_name"]
                    .as_str()
                    .is_some_and(|n| n.to_lowercase().contains(&needle))
        })
        .filter(|r| {
            query
                .land_pattern
                .as_deref()
                .is_none_or(|lp| r["land_pattern"].as_str() == Some(lp))
        })
        .take(query.limit.unwrap_or(200).min(2000))
        .map(summary)
        .collect();
    Json(json!({"contributions": items})).into_response()
}

pub(crate) async fn get_one(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.footprint_models.get(&id) {
        Some(r) => Json(r).into_response(),
        None => error(StatusCode::NOT_FOUND, "contribution not found"),
    }
}

pub(crate) async fn delete_one(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    if let Err(e) = shared_library::check_scope(&state) {
        return e.into_response();
    }
    let _guard = state.library_write.lock().await;
    let store = &state.footprint_models;
    let Some(old) = store.get(&id) else {
        return error(StatusCode::NOT_FOUND, "contribution not found");
    };
    if state.auth.is_some()
        && !crate::auth::is_administrator(&state)
        && old["sharing"]["created_by"]["id"].as_str() != Some(&state.workspace.account.id)
    {
        return error(
            StatusCode::FORBIDDEN,
            "この共有資産を削除できるのは作成者または管理者です。",
        );
    }
    // Archive first: a removal never loses the record.
    let bytes = serde_json::to_vec_pretty(&old).unwrap_or_default();
    let history = store.root.join("history").join(&id);
    let archived = fs::create_dir_all(&history).and_then(|_| {
        atomic_write(
            &history.join(format!("{}.json", hex(&Sha256::digest(&bytes)))),
            &bytes,
        )
    });
    if let Err(e) = archived.and_then(|_| fs::remove_file(store.path(&id))) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    }
    store.remove(&id);
    Json(json!({"deleted": id, "footprint_name": old["footprint_name"]})).into_response()
}

/// Every footprint's model on this board, as the export chooses it.
pub(crate) async fn board_models(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return error(StatusCode::NOT_FOUND, format!("project not found: {id}"));
    };
    let library = state.project_footprints(project).await;
    let models = state.server_models();
    let geometry = state.footprint_geometry.read().await;
    let mut out = BTreeMap::new();
    for part in &project.board.parts {
        if out.contains_key(&part.footprint_ref) {
            continue;
        }
        let choice = choose_model(part, &library, Some(&models));
        let entry = footprint_entry(&part.footprint_ref, &library);
        let parametric = entry.and_then(|e| {
            let fm = e.footprint_model.as_ref()?;
            let origin = e.origin.unwrap_or([fm.width / 2.0, fm.height / 2.0]);
            Some(board_engine_rs::board::parametric_3d::generate(
                &part.footprint_ref,
                e.source_footprint.as_deref(),
                fm,
                origin,
            ))
        });
        let (param_geom, param_avail, param_family) = match &parametric {
            Some(board_engine_rs::board::parametric_3d::ParametricOutcome::None) => {
                ("none", false, None)
            }
            Some(board_engine_rs::board::parametric_3d::ParametricOutcome::Model(m)) => {
                ("parametric", true, Some(m.family))
            }
            _ => ("box", false, None),
        };
        let mut value = match &choice.model {
            Ok((m, rotation, mirrored)) => json!({
                "model_id": m.id, "format": "step", "offset": m.offset, "scale": m.scale,
                "rotate": m.rotate, "source_rotation": rotation, "source_back": mirrored,
                "source": choice.source,
                "geometry": "model",
                "parametric_available": param_avail,
                "parametric_family": param_family,
                "contribution": choice.contribution.as_ref().map(|c| c.tag()),
            }),
            Err(note) => json!({
                "model_id": null, "note": note, "source": choice.source,
                "geometry": param_geom,
                "parametric_available": param_avail,
                "parametric_family": param_family,
                "declared_height_mm": choice.contribution.as_ref().and_then(|c| c.declared_height_mm),
                "contribution": choice.contribution.as_ref().map(|c| c.tag()),
            }),
        };
        let record = project
            .library
            .footprints
            .get(&part.footprint_ref)
            .or_else(|| geometry.get(&part.footprint_ref));
        if let Some(pin) = record
            .and_then(|r| crate::design_routes::official_3d::reference(&part.footprint_ref, r))
        {
            value["official_3d"] = pin;
        }
        if choice.model.is_err() {
            if let Some(m) = crate::model_registry::lookup_footprint(
                &state.model_registry_dir(),
                &part.footprint_ref,
            ) {
                value["registry_3d"] = json!({
                    "sha256": m.sha256,
                    "pack": m.pack,
                    "bytes": m.bytes,
                    "license": m.license,
                    "offset": m.offset,
                    "scale": m.scale,
                    "rotate": m.rotate,
                });
            }
        }
        out.insert(part.footprint_ref.clone(), value);
    }
    Json(json!({"models": out})).into_response()
}

#[cfg(test)]
mod tests;
