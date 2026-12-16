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
    if !project.info.empty() {
        project.info.validate().map_err(str::to_string)?;
        insert(&mut files, "project-info.json", &project.info)?;
    }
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
// A missing key after typed decoding indicates an unsupported field. Never
// accept the lossy reconstruction, even if all original file hashes matched.
fn dropped_field(input: &Value, rebuilt: &Value) -> bool {
    match (input, rebuilt) {
        (Value::Object(a), Value::Object(b)) => a.iter().any(|(k, v)| {
            b.get(k).is_none_or(|other| dropped_field(v, other))
        }),
        (Value::Array(a), Value::Array(b)) => a.iter().zip(b).any(|(x,y)| dropped_field(x,y)),
        _ => false,
    }
}

const UNSUPPORTED_FIELDS: &str = "Unsupported project fields. Update the receiving app or cloud server.";
const INVALID_LOCK: &str = "Project library lock does not match the bundled definitions.";
const NONCANONICAL: &str = "Project package is not canonical.";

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
        "info": if files.contains_key("project-info.json"){parse(files,"project-info.json")?}else{json!({})},
        "schematic": {"top_module_id": manifest.top_module_id, "modules": modules, "layout": parse(files, "schematic/layout.json")?},
        "board": parse(files, "board.json")?, "constraints": parse(files, "constraints.json")?,
        "design_rules": parse(files, "design-rules.json")?, "sourcing": parse(files, "sourcing.json")?,
        "simulation": if files.contains_key("simulation.json") {parse(files,"simulation.json")?}else{Value::Null},
        "import_report": if files.contains_key("import-report.json") {parse(files,"import-report.json")?}else{Value::Null},
        "library": {"components": components, "footprints": footprints}
    })).map_err(|e| {
        if e.to_string().starts_with("unknown field ") || e.to_string().starts_with("unknown variant ") {
            UNSUPPORTED_FIELDS.to_string()
        } else {
            e.to_string()
        }
    })?;
    // Canonical reconstruction also verifies closure, the library lock and identities.
    let rebuilt = project_files(&project)?;
    if rebuilt != *files {
        let lock: BTreeMap<_, _> = files.iter()
            .filter(|(path, _)| path.starts_with("library/") && *path != "library/lock.json")
            .map(|(path, raw)| (path, hash(raw.as_bytes())))
            .collect();
        if files.get("library/lock.json") != Some(&pretty(&lock)?) {
            return Err(INVALID_LOCK.into());
        }
        for (path, raw) in files {
            if path == "manifest.json" || rebuilt.get(path) == Some(raw) {
                continue;
            }
            if let (Ok(input), Ok(output)) = (parse(files, path), parse(&rebuilt, path)) {
                if dropped_field(&input, &output) {
                    return Err(UNSUPPORTED_FIELDS.into());
                }
            }
        }
        return Err(NONCANONICAL.into());
    }
    project.info.validate().map_err(str::to_string)?;
    if let Some(settings) = &project.simulation {
        core_rs::sim_model::validate_circuit_simulation(settings)?;
    }
    project.design_rules.validate().map_err(|e| e.to_string())?;
    Ok(project)
}

/// Deterministic digest over a set of project archive files (sorted by path).
pub fn files_digest(files: &Files) -> String {
    let mut hasher = Sha256::new();
    for (path, content) in files {
        hasher.update(path.as_bytes());
        hasher.update([0u8]);
        hasher.update(content.as_bytes());
        hasher.update([0u8]);
    }
    format!("{:x}", hasher.finalize())
}

/// Validate a relative manifest path so it cannot escape the project directory.
pub(crate) fn safe_relative_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains('\\')
        || rel.chars().any(char::is_control)
    {
        return false;
    }
    rel.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Return the AIR-eda-owned relative file paths declared in `manifest.json`
/// (excluding `manifest.json` itself). Used so folder sync never deletes
/// unrelated files like `.git/`, `README.md`, or SolidCraft `.sc` files.
pub(crate) fn manifest_owned_paths(manifest_raw: &str) -> Result<BTreeSet<String>, String> {
    let manifest: Manifest =
        serde_json::from_str(manifest_raw).map_err(|e| format!("manifest.json: {e}"))?;
    if manifest.format != FORMAT || manifest.format_version != 1 {
        return Err("unsupported project format/version".into());
    }
    let mut paths = BTreeSet::new();
    for path in manifest
        .files
        .keys()
        .chain(manifest.modules.values())
        .chain(manifest.components.values())
        .chain(manifest.footprints.values())
    {
        if !safe_relative_path(path) {
            return Err(format!("unsafe manifest path: {path}"));
        }
        paths.insert(path.clone());
    }
    for core_file in [
        "schematic/layout.json",
        "board.json",
        "constraints.json",
        "design-rules.json",
        "sourcing.json",
    ] {
        paths.insert(core_file.to_string());
    }
    Ok(paths)
}

/// Reconstruct a `Project` from a local folder's JSON files without rejecting
/// manual edits or Git merges that did not recompute `manifest.json` hashes.
#[allow(dead_code)] // Used by local/desktop folder sync; not mounted on hosted cloud.
pub(crate) fn files_project_relaxed(files: &Files) -> Result<Project, String> {
    let manifest: Manifest =
        serde_json::from_value(parse(files, "manifest.json")?).map_err(|e| e.to_string())?;
    if manifest.format != FORMAT || manifest.format_version != 1 {
        return Err("unsupported project format/version".into());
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
        "info": if files.contains_key("project-info.json"){parse(files,"project-info.json")?}else{json!({})},
        "schematic": {"top_module_id": manifest.top_module_id, "modules": modules, "layout": parse(files, "schematic/layout.json")?},
        "board": parse(files, "board.json")?, "constraints": parse(files, "constraints.json")?,
        "design_rules": parse(files, "design-rules.json")?, "sourcing": parse(files, "sourcing.json")?,
        "simulation": if files.contains_key("simulation.json") {parse(files,"simulation.json")?}else{Value::Null},
        "import_report": if files.contains_key("import-report.json") {parse(files,"import-report.json")?}else{Value::Null},
        "library": {"components": components, "footprints": footprints}
    }))
    .map_err(|e| e.to_string())?;
    project.info.validate().map_err(str::to_string)?;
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub fn fixture() -> Project {
        let mut p = Project::new("portable-test");
        p.schematic.components.push(core_rs::Component {
            id: "r1".into(),
            refdes: "R1".into(),
            value: "10k".into(),
            symbol_ref: Some("test_r#1".into()),
            footprint_ref: Some("Test:R".into()),
        });
        p.library.components.insert("test_r".into(),json!({"id":"test_r","name":"Resistor","symbol":{"pins":[{"number":"1","name":"A","x":0,"y":0,"angle":0,"length":2.54}],"primitives":[]},"footprint":{"name":"Test:R"},"provenance":{"critical":true,"pin_verification":"pending","footprint_verification":"pending"}}));
        p.library.footprints.insert("Test:R".into(),json!({"ref":"Test:R","name":"Test:R","units":"canvas","width":20,"height":10,"body":{"x":0,"y":0,"width":20,"height":10},"pads":[{"pin":"1","x":2,"y":5,"width":2,"height":3,"plated_through":false}]}));
        p
    }
    #[test]
    fn publication_keeps_folders_bus_bits_and_color_silk() {
        let mut p = fixture();
        let child = serde_json::from_value(json!({
            "id":"memory","name":"Memory",
            "ports":[{"id":"dq","name":"DQ","direction":"input","width":8,
                      "required":true,"signal_type":"digital"}],
            "nets":[{"name":"DQ3","endpoints":[{"kind":"module_port","port_id":"dq",
                       "selection":{"kind":"bit","index":3}}]}]
        })).unwrap();
        p.schematic.modules.insert("memory".into(), child);
        p.schematic.layout.sheet_navigation = serde_json::from_value(json!({
            "folders":[{"name":"DDR","module_ids":["memory"]}],"unfiled":[]
        })).unwrap();
        p.board.color_silk = Some(serde_json::from_value(json!({
            "front":{"base":"#ffffff","ink":"#cc0011"},
            "back":{"base":"#ffffff","ink":"#112233"},
            "overrides":{},"mask":"white","finish":"enig","outer_oz":1.0
        })).unwrap());
        let files = project_files(&p).unwrap();
        let restored = files_project(&unzip_files(&zip_files(&files).unwrap()).unwrap()).unwrap();
        assert_eq!(project_files(&restored).unwrap(), files);
        assert_eq!(restored.schematic.layout.sheet_navigation.folders[0].name, "DDR");
        assert_eq!(restored.board.color_silk.unwrap().front.ink, "#cc0011");
        assert_eq!(json!(restored.schematic.modules["memory"].nets)[0]["endpoints"][0]["selection"]["index"], 3);
    }

    #[test]
    fn publication_diagnoses_field_loss_separately_from_lock_and_encoding() {
        for (path, error) in [("board.json", UNSUPPORTED_FIELDS),
                              ("library/lock.json", INVALID_LOCK),
                              ("constraints.json", NONCANONICAL)] {
            let mut files = project_files(&fixture()).unwrap();
            if error == NONCANONICAL {
                files.get_mut(path).unwrap().push(' ');
            } else {
                let mut data = parse(&files, path).unwrap();
                data["future_field"] = json!(true);
                insert(&mut files, path, &data).unwrap();
            }
            let mut manifest = parse(&files, "manifest.json").unwrap();
            manifest["files"][path] = json!(hash(files[path].as_bytes()));
            insert(&mut files, "manifest.json", &manifest).unwrap();
            assert_eq!(files_project(&files).unwrap_err(), error);
        }
    }

    #[test]
    fn project_archive_roundtrip_is_deterministic_and_keeps_provenance() {
        let p = fixture();
        let files = project_files(&p).unwrap();
        let zip = zip_files(&files).unwrap();
        assert_eq!(zip, zip_files(&files).unwrap());
        assert_eq!(unzip_files(&zip).unwrap(), files);
        let restored = files_project(&files).unwrap();
        assert_eq!(project_files(&restored).unwrap(), files);
        assert_eq!(
            restored.library.components["test_r"]["provenance"]["pin_verification"],
            "pending"
        );
        assert_eq!(
            restored.schematic.components[0].symbol_ref.as_deref(),
            Some("test_r#1")
        );
        assert!(!parse(&files, "manifest.json").unwrap()["modules"]
            .as_object()
            .unwrap()
            .is_empty());
        assert!(files.values().all(|raw| raw.ends_with('\n')));
    }
    #[test]
    fn simulation_roundtrips_and_older_archives_keep_their_hashes() {
        let mut project = fixture();
        let original = project_files(&project).unwrap();
        assert!(!original.contains_key("simulation.json"));
        assert!(files_project(&original).unwrap().simulation.is_none());
        project.simulation = Some(serde_json::from_value(json!({
            "ground_net": "COM",
            "sources": [{"id":"drive","name":"drive","kind":"voltage","positive_net":"IN","waveform":{"shape":"dc","value":0.0},"ac_magnitude":1.0}],
            "analysis": { "kind": "ac", "points_per_decade": 35, "start_hz": 100.0, "stop_hz": 100000.0 }
        })).unwrap());
        let files = project_files(&project).unwrap();
        assert_eq!(files_project(&files).unwrap().simulation, project.simulation);
    }

    #[test]
    fn project_archive_rejects_tampering_missing_dependencies_and_future_formats() {
        let p = fixture();
        let mut files = project_files(&p).unwrap();
        files.insert("board.json".into(), "{}\n".into());
        assert!(files_project(&files).unwrap_err().contains("SHA-256"));
        let mut missing = p.clone();
        missing.library.footprints.clear();
        assert!(project_files(&missing)
            .unwrap_err()
            .contains("missing footprint"));
        let mut files = project_files(&p).unwrap();
        let mut manifest = parse(&files, "manifest.json").unwrap();
        manifest["format_version"] = json!(99);
        insert(&mut files, "manifest.json", &manifest).unwrap();
        assert!(files_project(&files).unwrap_err().contains("unsupported"));
    }
    #[test]
    fn project_archive_rejects_unsafe_zip_paths_and_duplicates() {
        let files = Files::from([("../outside.json".into(), "{}".into())]);
        assert!(unzip_files(&zip_files(&files).unwrap())
            .unwrap_err()
            .contains("unsafe"));
        let entries = Files::from([
            ("a.json".into(), "{}".into()),
            ("b.json".into(), "{}".into()),
        ]);
        let bytes = zip_files(&entries).unwrap();
        let bytes = bytes
            .windows(6)
            .enumerate()
            .filter(|(_, w)| *w == b"b.json")
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
            .into_iter()
            .fold(bytes, |mut b, i| {
                b[i] = b'a';
                b
            });
        assert!(unzip_files(&bytes).is_err());
    }
    #[test]
    fn project_archive_omits_unused_library_records() {
        let mut p = fixture();
        p.library
            .components
            .insert("unused".into(), json!({"id":"unused"}));
        assert_eq!(
            project_files(&p).unwrap(),
            project_files(&fixture()).unwrap()
        );
    }
}
