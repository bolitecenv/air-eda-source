//! Only reference metadata is compiled into the app. STEP files are read from a
//! local KiCad installation, a local SHA-256 verified cache, or fetched on demand.
use crate::routes::components::atomic_write;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

const REVISION: &str = "d5db5cea003fe2b4b1c9b145f5fcbd5fdb48f8ca";
const REPOSITORY: &str = "https://gitlab.com/kicad/libraries/kicad-packages3D";
const GITLAB_RAW_API: &str = "https://gitlab.com/api/v4/projects/21604637/repository/files/";
type Transforms = [[f64; 3]; 3];
const IDENTITY: Transforms = [[0.; 3], [1.; 3], [0.; 3]];

#[derive(Clone, Debug)]
pub(crate) struct OfficialModelMeta {
    #[allow(dead_code)]
    pub path: &'static str,
    pub sha256: &'static str,
    #[allow(dead_code)]
    pub size: u64,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

struct Index {
    models: HashMap<&'static str, (&'static str, u64)>,
    by_sha: HashMap<&'static str, (&'static str, u64)>,
    footprints: HashMap<&'static str, (&'static str, Transforms)>,
}
fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut models = HashMap::new();
        let mut by_sha = HashMap::new();
        for row in include_str!("models.tsv").lines() {
            let mut fields = row.split('\t');
            let sha = fields.next().unwrap();
            let size: u64 = fields.next().unwrap().parse().unwrap();
            let path = fields.next().unwrap();
            models.insert(path, (sha, size));
            by_sha.entry(sha).or_insert((path, size));
        }
        let mut footprints = HashMap::new();
        for row in include_str!("footprints.tsv").lines() {
            let mut fields = row.split('\t');
            let name = fields.next().unwrap();
            let file = fields.next().unwrap();
            let transforms = fields
                .next()
                .map(|s| serde_json::from_str(s).unwrap())
                .unwrap_or(IDENTITY);
            footprints.insert(name, (file, transforms));
        }
        Index {
            models,
            by_sha,
            footprints,
        }
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn lookup_footprint(footprint_ref: &str) -> Option<OfficialModelMeta> {
    let idx = index();
    let &(file, [offset, scale, rotate]) = idx.footprints.get(footprint_ref.trim())?;
    let &(sha256, size) = idx.models.get(file)?;
    Some(OfficialModelMeta {
        path: file,
        sha256,
        size,
        offset,
        scale,
        rotate,
    })
}

pub(crate) fn lookup_source_path(source_path: &str) -> Option<OfficialModelMeta> {
    let file = imported_path(source_path)?;
    let idx = index();
    let &(sha256, size) = idx.models.get(file.as_str())?;
    let &(static_path, _) = idx.by_sha.get(sha256)?;
    Some(OfficialModelMeta {
        path: static_path,
        sha256,
        size,
        offset: IDENTITY[0],
        scale: IDENTITY[1],
        rotate: IDENTITY[2],
    })
}

pub(crate) fn lookup_by_sha256(sha256: &str) -> Option<(&'static str, u64)> {
    index().by_sha.get(sha256).copied()
}

fn kicad_3d_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for var in ["KICAD10_3DMODEL_DIR", "KICAD9_3DMODEL_DIR", "KISYS3DMOD"] {
        if let Some(v) = std::env::var_os(var) {
            if !v.is_empty() {
                out.push(PathBuf::from(v));
            }
        }
    }
    #[cfg(target_os = "macos")]
    out.push(PathBuf::from(
        "/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels",
    ));
    #[cfg(target_os = "linux")]
    for p in [
        "/usr/share/kicad/3dmodels",
        "/usr/local/share/kicad/3dmodels",
        "/app/share/kicad/3dmodels",
        "/var/lib/flatpak/app/org.kicad.KiCad/current/active/files/share/kicad/3dmodels",
    ] {
        out.push(PathBuf::from(p));
    }
    #[cfg(target_os = "windows")]
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let base = PathBuf::from(pf).join("KiCad");
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                let p = entry.path().join("share").join("kicad").join("3dmodels");
                if p.is_dir() {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn read_verified_file(path: &Path, expected_sha: &str, expected_size: u64) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() != expected_size {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    (bytes.len() as u64 == expected_size && sha256_hex(&bytes) == expected_sha).then_some(bytes)
}

/// Fast existence check without reading the entire STEP file when resolving whether
/// an official model is locally available.
pub(crate) fn has_local_model(
    cache_dir: Option<&Path>,
    allow_kicad_install: bool,
    sha256: &str,
) -> bool {
    let Some((rel_path, size)) = lookup_by_sha256(sha256) else {
        return false;
    };
    if let Some(dir) = cache_dir {
        let p = dir.join(format!("{sha256}.step"));
        if fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == size) {
            return true;
        }
    }
    if allow_kicad_install {
        for root in kicad_3d_roots() {
            let candidate = root.join(rel_path);
            if fs::metadata(&candidate).is_ok_and(|m| m.is_file() && m.len() == size) {
                return true;
            }
        }
    }
    false
}

/// Read an official STEP file from the local cache or a local KiCad installation,
/// verifying both exact file size and SHA-256 digest before returning bytes.
pub(crate) fn read_verified_local(
    cache_dir: Option<&Path>,
    allow_kicad_install: bool,
    sha256: &str,
) -> Option<Vec<u8>> {
    let (rel_path, size) = lookup_by_sha256(sha256)?;
    if let Some(dir) = cache_dir {
        let p = dir.join(format!("{sha256}.step"));
        if let Some(bytes) = read_verified_file(&p, sha256, size) {
            return Some(bytes);
        }
    }
    if allow_kicad_install {
        for root in kicad_3d_roots() {
            let Ok(canon_root) = fs::canonicalize(&root) else {
                continue;
            };
            let Ok(canon_file) = fs::canonicalize(canon_root.join(rel_path)) else {
                continue;
            };
            if !canon_file.starts_with(&canon_root) {
                continue;
            }
            if let Some(bytes) = read_verified_file(&canon_file, sha256, size) {
                return Some(bytes);
            }
        }
    }
    None
}

/// Store a client- or server-fetched official STEP file into `cache_dir` after
/// strict SHA-256 and byte-size verification.
pub(crate) fn store_cached(cache_dir: &Path, sha256: &str, bytes: &[u8]) -> Result<(), String> {
    let Some((_, size)) = lookup_by_sha256(sha256) else {
        return Err(format!("unknown official 3D model sha256: {sha256}"));
    };
    if bytes.len() as u64 != size {
        return Err(format!(
            "official 3D model size mismatch: expected {size}, got {}",
            bytes.len()
        ));
    }
    if sha256_hex(bytes) != sha256 {
        return Err("official 3D model SHA-256 mismatch".into());
    }
    fs::create_dir_all(cache_dir).map_err(|e| e.to_string())?;
    let dest = cache_dir.join(format!("{sha256}.step"));
    if read_verified_file(&dest, sha256, size).is_none() {
        atomic_write(&dest, bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Download an official STEP file from KiCad's GitLab repository, verify its
/// exact size and SHA-256, and persist it in `cache_dir`.
pub(crate) fn fetch_and_cache(cache_dir: &Path, sha256: &str) -> Result<(), String> {
    let Some((rel_path, size)) = lookup_by_sha256(sha256) else {
        return Err(format!("unknown official 3D model sha256: {sha256}"));
    };
    if read_verified_local(Some(cache_dir), true, sha256).is_some() {
        return Ok(());
    }
    let encoded: String = url::form_urlencoded::byte_serialize(rel_path.as_bytes()).collect();
    let url = format!("{GITLAB_RAW_API}{encoded}/raw?ref={REVISION}");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .redirects(0)
        .build();
    let resp = agent
        .get(&url)
        .call()
        .map_err(|e| format!("fetch {rel_path}: {e}"))?;
    let mut bytes = Vec::with_capacity(size.min(16 * 1024 * 1024) as usize);
    resp.into_reader()
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("read {rel_path}: {e}"))?;
    store_cached(cache_dir, sha256, &bytes)
}
fn imported_path(raw: &str) -> Option<String> {
    let (variable, file) = raw.split_once("}/")?;
    let var = variable.strip_prefix("${")?;
    if var != "KISYS3DMOD"
        && !var
            .strip_prefix("KICAD")
            .and_then(|s| s.strip_suffix("_3DMODEL_DIR"))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let (base, ext) = file.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "wrl" => Some(format!("{base}.step")),
        "stp" | "step" => Some(file.to_string()),
        _ => None,
    }
}
pub(crate) fn reference(name: &str, record: &Value) -> Option<Value> {
    if let Some(pin) = record.get("official_3d") {
        // Preserve the exact reference from a shared design, including older revisions.
        return Some(pin.clone());
    }
    let imported = record.get("model_3d").filter(|m| !m.is_null());
    let path;
    let (file, [offset, scale, rotate]) = if let Some(m) = imported {
        path = imported_path(m["source_path"].as_str()?)?;
        let transform = |key: &str, fallback| -> Option<[f64; 3]> {
            match m.get(key) {
                Some(v) => serde_json::from_value(v.clone()).ok(),
                None => Some(fallback),
            }
        };
        (
            path.as_str(),
            [
                transform("offset", IDENTITY[0])?,
                transform("scale", IDENTITY[1])?,
                transform("rotate", IDENTITY[2])?,
            ],
        )
    } else {
        *index().footprints.get(name)?
    };
    let (sha256, size) = index().models.get(file)?;
    Some(
        json!({"repository": REPOSITORY, "commit": REVISION, "path": file, "sha256": sha256, "size": size,
        "offset": offset, "scale": scale, "rotate": rotate,
        "source_rotation": imported.and_then(|m| m["source_rotation"].as_f64()).unwrap_or(0.),
        "source_back": imported.and_then(|m| m["source_back"].as_bool()).unwrap_or(false)}),
    )
}
pub(crate) fn pin(project: &mut core_rs::Project) -> bool {
    let mut changed = false;
    for (name, record) in &mut project.library.footprints {
        if record.get("official_3d").is_none() {
            if let Some(pin) = reference(name, record) {
                record["official_3d"] = pin;
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_explicit_placement_and_pinned_revisions() {
        let name = "Resistor_SMD:R_0603_1608Metric";
        let catalog = reference(name, &json!({})).unwrap();
        assert_eq!(catalog["size"], 40618);
        let mut imported = json!({"model_3d": {
            "source_path": "${KICAD9_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl",
            "offset": [0., 3., 0.], "rotate": [0., 0., 90.], "source_back": true
        }});
        let pin = reference(name, &imported).unwrap();
        assert_eq!(pin["sha256"], catalog["sha256"]);
        assert_eq!(pin["offset"][1], 3.);
        assert_eq!(pin["rotate"][2], 90.);
        assert_eq!(pin["source_back"], true);
        imported["model_3d"]["source_path"] = json!("company/private.step");
        assert!(reference(name, &imported).is_none());
        imported["official_3d"] = pin.clone();
        assert_eq!(reference(name, &imported), Some(pin));
    }
}
