//! Portable, deterministic project directory. ZIP is transport, JSON is source.
use crate::{AppState, ComponentFootprint};
use core_rs::Project;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{Cursor, Read, Write},
    path::Path,
};

pub const FORMAT: &str = "air-eda-project";
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_FILES: usize = 20_000;
pub type Files = BTreeMap<String, String>;

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn pretty(value: &impl Serialize) -> Result<String, String> {
    // Value's object maps sort keys; array order (including authored geometry) stays intact.
    let value = serde_json::to_value(value).map_err(|e| e.to_string())?;
    serde_json::to_string_pretty(&value)
        .map(|s| s + "\n")
        .map_err(|e| e.to_string())
}
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains(['/', '\\'])
        && !id.contains("..")
        && !id.chars().any(char::is_control)
}
pub fn component_record(project: &Project, root: &Path, id: &str) -> Option<Value> {
    project.library.components.get(id).cloned().or_else(|| {
        if !safe_id(id) {
            return None;
        }
        serde_json::from_slice(
            &std::fs::read(root.join("components").join(format!("{id}.json"))).ok()?,
        )
        .ok()
    })
}
pub fn used_refs(project: &Project) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut components = BTreeSet::new();
    let mut footprints = BTreeSet::new();
    for c in project.schematic.components.iter().chain(
        project
            .schematic
            .modules
            .values()
            .flat_map(|m| &m.components),
    ) {
        if let Some(id) = c
            .symbol_ref
            .as_deref()
            .and_then(|s| s.split('#').next())
            .filter(|s| !s.trim().is_empty())
        {
            components.insert(id.to_string());
        }
        if let Some(id) = c.footprint_ref.as_ref().filter(|s| !s.trim().is_empty()) {
            footprints.insert(id.clone());
        }
    }
    footprints.extend(
        project
            .board
            .parts
            .iter()
            .map(|p| p.footprint_ref.clone())
            .filter(|s| !s.is_empty()),
    );
    (components, footprints)
}
/// Pin only new references. Updating the shared library never changes a pinned definition.
/// Missing definitions remain explicit; portable export refuses unresolved dependencies.
pub fn pin_library(project: &mut Project, root: &Path) -> bool {
    let (components, mut footprints) = used_refs(project);
    let mut changed = false;
    for id in components {
        if !project.library.components.contains_key(&id) {
            if let Some(record) = component_record(project, root, &id) {
                project.library.components.insert(id.clone(), record);
                changed = true;
            }
        }
        if let Some(fp) = project
            .library
            .components
            .get(&id)
            .and_then(|r| r["footprint"]["name"].as_str())
            .filter(|s| !s.is_empty())
        {
            footprints.insert(fp.to_string());
        }
    }
    for id in footprints {
        if project.library.footprints.contains_key(&id) || !safe_id(&id) {
            continue;
        }
        let slug = crate::routes::components::footprint_file_slug(&id);
        if let Ok(bytes) = std::fs::read(root.join("footprints").join(format!("{slug}.json"))) {
            if let Ok(record) = serde_json::from_slice::<Value>(&bytes) {
                if record["ref"].as_str() == Some(&id) {
                    project.library.footprints.insert(id, record);
                    changed = true;
                }
            }
        }
    }
    crate::design_routes::official_3d::pin(project) || changed
}
pub(crate) fn overlay_footprints(
    library: &mut HashMap<String, ComponentFootprint>,
    project: &Project,
) {
    for (id, value) in &project.library.footprints {
        // Invalid pinned geometry must never fall back to a different global shape.
        library.remove(id);
        if let Some(entry) = ComponentFootprint::from_record(id, value) {
            library.insert(id.clone(), entry);
        }
    }
}
impl AppState {
    /// The same pinned geometry is consumed by rendering, routing and all checks.
    pub(crate) async fn project_footprints(
        &self,
        project: &Project,
    ) -> HashMap<String, ComponentFootprint> {
        let mut library = self.footprints.read().await.clone();
        overlay_footprints(&mut library, project);
        library
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    format_version: u32,
    project_id: String,
    name: String,
    top_module_id: String,
    modules: BTreeMap<String, String>,
    components: BTreeMap<String, String>,
    footprints: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    assets: String,
}
fn filename(dir: &str, id: &str) -> String {
    let label: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    format!("{dir}/{label}-{}.json", &hash(id.as_bytes())[..16])
}
fn insert(files: &mut Files, path: &str, value: &impl Serialize) -> Result<(), String> {
    files.insert(path.into(), pretty(value)?);
    Ok(())
}
pub fn project_files(project: &Project) -> Result<Files, String> {
    // Fold the legacy flat view into the authoritative module representation.
    let mut value = serde_json::to_value(project).map_err(|e| e.to_string())?;
    let schematic = value["schematic"]
        .as_object_mut()
        .ok_or("missing schematic")?;
    schematic.remove("components");
    schematic.remove("nets");
    if let Some(layout) = schematic.get_mut("layout").and_then(Value::as_object_mut) {
        layout.remove("components");
        layout.remove("instances");
    }
    let project: Project = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let mut files = Files::new();
    let mut manifest = Manifest {
        format: FORMAT.into(), format_version: 1, project_id: project.id.clone(), name: project.name.clone(),
        top_module_id: project.schematic.top_module_id.clone(), modules: BTreeMap::new(), components: BTreeMap::new(), footprints: BTreeMap::new(), files: BTreeMap::new(),
        assets: "symbol-and-footprint-definitions; external-3d-models-and-source-documents-are-references-only".into(),
    };
    for (id, module) in &value["schematic"]["modules"]
        .as_object()
        .ok_or("missing modules")?
        .clone()
    {
        let path = filename("schematic", id);
        insert(&mut files, &path, module)?;
        manifest.modules.insert(id.clone(), path);
    }
    insert(
        &mut files,
        "schematic/layout.json",
        &value["schematic"]["layout"],
    )?;
    for (path, key) in [
        ("board.json", "board"),
        ("constraints.json", "constraints"),
        ("design-rules.json", "design_rules"),
    ] {
        insert(&mut files, path, &value[key])?;
    }
    insert(
        &mut files,
        "sourcing.json",
        &value.get("sourcing").unwrap_or(&Value::Null),
    )?;
    if let Some(settings) = &project.simulation {
        insert(&mut files, "simulation.json", settings)?;
    }
    if let Some(report) = &project.import_report {
        insert(&mut files, "import-report.json", report)?;
    }
    let (mut components, mut footprints) = used_refs(&project);
    // A part explicitly adopted by the designer also travels before its first placement.
    components.extend(project.library.components.iter().filter(|(_, r)| r["shared_library"]["entry"].is_string()).map(|(id, _)| id.clone()));
    for id in components {
        let record = project.library.components.get(&id).ok_or_else(|| {
            format!("missing component definition: {id}; restore the library before exporting")
        })?;
        if record["id"].as_str() != Some(&id) {
            return Err(format!("component identity mismatch: {id}"));
        }
        if let Some(fp) = record["footprint"]["name"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            footprints.insert(fp.into());
        }
        let path = filename("library/components", &id);
        insert(&mut files, &path, record)?;
        manifest.components.insert(id, path);
    }
    for id in footprints {
        let record = project.library.footprints.get(&id).ok_or_else(|| {
            format!("missing footprint definition: {id}; restore the library before exporting")
        })?;
        if record["ref"].as_str() != Some(&id)
            || record["units"].as_str() != Some("canvas")
            || crate::footprint_model_from_json(record).is_none()
        {
            return Err(format!("invalid footprint definition: {id}"));
        }
        let path = filename("library/footprints", &id);
        insert(&mut files, &path, record)?;
        manifest.footprints.insert(id, path);
    }
    let lock: BTreeMap<_, _> = files
        .iter()
        .filter(|(p, _)| p.starts_with("library/"))
        .map(|(p, s)| (p.clone(), hash(s.as_bytes())))
        .collect();
    insert(&mut files, "library/lock.json", &lock)?;
    manifest.files = files
        .iter()
        .map(|(p, s)| (p.clone(), hash(s.as_bytes())))
        .collect();
    insert(&mut files, "manifest.json", &manifest)?;
    Ok(files)
}
fn parse(files: &Files, path: &str) -> Result<Value, String> {
    serde_json::from_str(
        files
            .get(path)
            .ok_or_else(|| format!("missing file: {path}"))?,
    )
    .map_err(|e| format!("{path}: {e}"))
}
pub fn files_project(files: &Files) -> Result<Project, String> {
    let manifest: Manifest =
        serde_json::from_value(parse(files, "manifest.json")?).map_err(|e| e.to_string())?;
    if manifest.format != FORMAT || manifest.format_version != 1 {
        return Err("unsupported project format/version".into());
    }
    if files.len() != manifest.files.len() + 1 {
        return Err("unexpected or unlisted project files".into());
    }
    for (path, expected) in &manifest.files {
        let raw = files
            .get(path)
            .ok_or_else(|| format!("missing file: {path}"))?;
        if hash(raw.as_bytes()) != *expected {
            return Err(format!("SHA-256 mismatch: {path}"));
        }
    }
    let mut modules = BTreeMap::new();
    for (id, path) in &manifest.modules {
        let module = parse(files, path)?;
        if module["id"].as_str() != Some(id) {
            return Err(format!("module identity mismatch: {id}"));
        }
        modules.insert(id.clone(), module);
    }
    if !modules.contains_key(&manifest.top_module_id) {
        return Err("top module is missing".into());
    }
    let mut components = BTreeMap::new();
    for (id, path) in &manifest.components {
        components.insert(id.clone(), parse(files, path)?);
    }
    let mut footprints = BTreeMap::new();
    for (id, path) in &manifest.footprints {
        footprints.insert(id.clone(), parse(files, path)?);
    }
    let project: Project = serde_json::from_value(json!({
        "id": manifest.project_id, "name": manifest.name,
        "schematic": {"top_module_id": manifest.top_module_id, "modules": modules, "layout": parse(files, "schematic/layout.json")?},
        "board": parse(files, "board.json")?, "constraints": parse(files, "constraints.json")?,
        "design_rules": parse(files, "design-rules.json")?, "sourcing": parse(files, "sourcing.json")?,
        "simulation": if files.contains_key("simulation.json") {parse(files,"simulation.json")?}else{Value::Null},
        "import_report": if files.contains_key("import-report.json") {parse(files,"import-report.json")?}else{Value::Null},
        "library": {"components": components, "footprints": footprints}
    })).map_err(|e| e.to_string())?;
    // Canonical reconstruction also verifies closure, the library lock and identities.
    if project_files(&project)? != *files {
        return Err("noncanonical or inconsistent project package (including library lock)".into());
    }
    if let Some(settings) = &project.simulation {
        core_rs::sim_model::validate_circuit_simulation(settings)?;
    }
    project.design_rules.validate().map_err(|e| e.to_string())?;
    Ok(project)
}
pub fn zip_files(files: &Files) -> Result<Vec<u8>, String> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (path, raw) in files {
        writer
            .start_file(path, options)
            .map_err(|e| e.to_string())?;
        writer
            .write_all(raw.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    writer
        .finish()
        .map(|c| c.into_inner())
        .map_err(|e| e.to_string())
}
// ZipArchive indexes entries by name and silently coalesces duplicates. Inspect
// the authoritative central directory before trusting that index.
fn check_directory_names(bytes: &[u8], start: u64, expected: usize) -> Result<(), String> {
    let mut offset = usize::try_from(start).map_err(|_| "invalid central directory")?;
    let mut names = BTreeSet::new();
    while bytes.get(offset..offset + 4) == Some(b"PK\x01\x02") {
        let header = bytes
            .get(offset..offset + 46)
            .ok_or("truncated central directory")?;
        let len = |i| u16::from_le_bytes([header[i], header[i + 1]]) as usize;
        let (name, extra, comment) = (len(28), len(30), len(32));
        let end = offset
            .checked_add(46 + name + extra + comment)
            .ok_or("invalid directory size")?;
        let raw = bytes
            .get(offset + 46..offset + 46 + name)
            .ok_or("truncated filename")?;
        if !names.insert(raw) {
            return Err("duplicate archive entry".into());
        }
        if names.len() > MAX_FILES || end > bytes.len() {
            return Err("invalid or oversized central directory".into());
        }
        offset = end;
    }
    if names.len() != expected {
        return Err("inconsistent archive directory".into());
    }
    Ok(())
}
pub fn unzip_files(bytes: &[u8]) -> Result<Files, String> {
    if bytes.len() > MAX_BYTES {
        return Err("archive exceeds 64 MiB".into());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if archive.len() > MAX_FILES {
        return Err("too many archive entries".into());
    }
    check_directory_names(bytes, archive.central_directory_start(), archive.len())?;
    let mut files = Files::new();
    let mut total = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        let path = if entry.is_dir() {
            name.trim_end_matches('/')
        } else {
            &name
        };
        if entry.enclosed_name().is_none()
            || path.starts_with('/')
            || path.contains(['\\', ':'])
            || path
                .split('/')
                .any(|s| s == ".." || s == "." || s.is_empty())
            || entry.is_symlink()
        {
            return Err(format!("unsafe archive path: {name}"));
        }
        if entry.is_dir() {
            continue;
        }
        if entry.size() > (MAX_BYTES - total) as u64 {
            return Err("expanded archive exceeds 64 MiB".into());
        }
        let mut raw = String::new();
        entry
            .by_ref()
            .take((MAX_BYTES - total + 1) as u64)
            .read_to_string(&mut raw)
            .map_err(|e| e.to_string())?;
        total += raw.len();
        if total > MAX_BYTES {
            return Err("expanded archive exceeds 64 MiB".into());
        }
        if files.insert(name.clone(), raw).is_some() {
            return Err(format!("duplicate archive entry: {name}"));
        }
    }
    // A normal folder ZIP may retain one enclosing project directory.
    if !files.contains_key("manifest.json") {
        if let Some(prefix) = files
            .keys()
            .next()
            .and_then(|p| p.split_once('/').map(|(root, _)| format!("{root}/")))
        {
            if files.contains_key(&format!("{prefix}manifest.json"))
                && files.keys().all(|p| p.starts_with(&prefix))
            {
                files = files
                    .into_iter()
                    .map(|(p, s)| (p[prefix.len()..].into(), s))
                    .collect();
            }
        }
    }
    Ok(files)
}

