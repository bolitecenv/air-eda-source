//! Content-addressed 3D STEP model packs & on-demand catalog from `bolitecenv/air-eda-3d-models`.
use crate::routes::components::atomic_write;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(any(air_eda_local, test))]
use std::{collections::BTreeSet, io::Cursor};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

#[cfg(any(air_eda_local, test))]
const DEFAULT_RELEASES: &str = "https://github.com/bolitecenv/air-eda-3d-models/releases";
const DEFAULT_RAW_BASE: &str = "https://raw.githubusercontent.com/bolitecenv/air-eda-3d-models";
#[cfg(any(air_eda_local, test))]
const MAX_CATALOG_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MODEL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PACK_BYTES: u64 = 128 * 1024 * 1024;
const ALLOWED_LICENSES: &[&str] = &["CC0-1.0", "CC-BY-4.0", "CC-BY-SA-4.0", "MIT"];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct PackSpec {
    pub title: String,
    pub sha256: String,
    pub bytes: u64,
    pub model_count: usize,
    pub footprint_count: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct ModelSpec {
    pub path: String,
    pub pack: String,
    pub bytes: u64,
    pub license: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct FootprintMapping {
    pub sha256: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct ModelCatalog {
    pub schema: u32,
    pub version: String,
    pub repository: String,
    pub packs: BTreeMap<String, PackSpec>,
    pub models: BTreeMap<String, ModelSpec>,
    pub footprints: BTreeMap<String, FootprintMapping>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ResolvedRegistryModel {
    pub sha256: String,
    pub pack: String,
    pub bytes: u64,
    pub license: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

#[cfg(any(air_eda_local, test))]
#[derive(Clone, Debug, Serialize)]
pub(crate) struct PackStatus {
    pub name: String,
    pub title: String,
    pub sha256: String,
    pub bytes: u64,
    pub model_count: usize,
    pub footprint_count: usize,
    pub installed: bool,
}

#[cfg(any(air_eda_local, test))]
#[derive(Clone, Debug, Serialize)]
pub(crate) struct RegistryStatus {
    pub version: String,
    pub repository: String,
    pub cached_models: usize,
    pub total_models: usize,
    pub packs: Vec<PackStatus>,
}

#[cfg(any(air_eda_local, test))]
fn releases_base() -> String {
    std::env::var("AIR_EDA_3D_MODELS_RELEASES")
        .ok()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASES.to_string())
}

fn raw_base() -> String {
    std::env::var("AIR_EDA_3D_MODELS_RAW_BASE")
        .ok()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_RAW_BASE.to_string())
}

fn version(s: &str) -> Option<[u32; 3]> {
    let parts = s
        .strip_prefix('v')?
        .split('.')
        .map(|p| {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            p.parse::<u32>().ok()
        })
        .collect::<Option<Vec<_>>>()?;
    parts.try_into().ok()
}

pub(crate) fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_pack_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn valid_rel_step_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 256 || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if !(lower.ends_with(".step") || lower.ends_with(".stp")) {
        return false;
    }
    path.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn parse(bytes: &[u8]) -> Result<ModelCatalog, String> {
    let cat: ModelCatalog = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if cat.schema != 1 || version(&cat.version).is_none() || cat.packs.is_empty() {
        return Err("Unsupported AIR-eda 3D model catalog".into());
    }
    for (name, p) in &cat.packs {
        if !valid_pack_name(name)
            || !valid_sha256(&p.sha256)
            || !(1..=MAX_PACK_BYTES).contains(&p.bytes)
        {
            return Err(format!("Invalid 3D pack metadata: {name}"));
        }
    }
    for (sha, m) in &cat.models {
        if !valid_sha256(sha)
            || !valid_rel_step_path(&m.path)
            || !cat.packs.contains_key(&m.pack)
            || !(1..=MAX_MODEL_BYTES).contains(&m.bytes)
            || !ALLOWED_LICENSES.contains(&m.license.as_str())
        {
            return Err(format!("Invalid 3D model metadata: {sha}"));
        }
    }
    for (fp, map) in &cat.footprints {
        if fp.trim().is_empty()
            || !cat.models.contains_key(&map.sha256)
            || !map
                .offset
                .iter()
                .chain(&map.scale)
                .chain(&map.rotate)
                .all(|v| v.is_finite())
        {
            return Err(format!("Invalid 3D footprint mapping: {fp}"));
        }
    }
    Ok(cat)
}

pub(crate) fn bundled() -> &'static ModelCatalog {
    static CAT: OnceLock<ModelCatalog> = OnceLock::new();
    CAT.get_or_init(|| {
        parse(include_bytes!("local/registry/models_3d_catalog.json"))
            .expect("bundled AIR-eda 3D model catalog")
    })
}

pub(crate) fn current(dir: &Path) -> ModelCatalog {
    fs::read(dir.join("catalog.json"))
        .ok()
        .and_then(|b| parse(&b).ok())
        .filter(|c| version(&c.version) > version(&bundled().version))
        .unwrap_or_else(|| bundled().clone())
}

fn download(url: &str, max: u64) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build();
    let mut bytes = Vec::new();
    agent
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err("3D model download exceeds expected size".into());
    }
    Ok(bytes)
}

#[cfg(any(air_eda_local, test))]
pub(crate) fn refresh(dir: &Path) -> Result<ModelCatalog, String> {
    let url = format!("{}/latest/download/catalog.json", releases_base());
    let bytes = download(&url, MAX_CATALOG_BYTES)?;
    let next = parse(&bytes)?;
    let active = current(dir);
    if version(&next.version) <= version(&active.version) {
        return Ok(active);
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    atomic_write(&dir.join("catalog.json"), &bytes).map_err(|e| e.to_string())?;
    Ok(next)
}

pub(crate) fn lookup_footprint(dir: &Path, footprint_ref: &str) -> Option<ResolvedRegistryModel> {
    let cat = current(dir);
    let mapping = cat.footprints.get(footprint_ref.trim())?;
    let spec = cat.models.get(&mapping.sha256)?;
    Some(ResolvedRegistryModel {
        sha256: mapping.sha256.clone(),
        pack: spec.pack.clone(),
        bytes: spec.bytes,
        license: spec.license.clone(),
        offset: mapping.offset,
        scale: mapping.scale,
        rotate: mapping.rotate,
    })
}

pub(crate) fn lookup_model(dir: &Path, sha256: &str) -> Option<(ModelSpec, String)> {
    if !valid_sha256(sha256) {
        return None;
    }
    let cat = current(dir);
    let spec = cat.models.get(sha256)?.clone();
    Some((spec, cat.version))
}

fn model_path(dir: &Path, sha256: &str) -> PathBuf {
    dir.join("models").join(format!("{sha256}.step"))
}

#[cfg(any(air_eda_local, test))]
fn pack_marker(dir: &Path, pack_name: &str) -> PathBuf {
    dir.join("packs").join(format!("{pack_name}.installed"))
}

pub(crate) fn has_local_model(dir: &Path, sha256: &str) -> bool {
    let Some((spec, _)) = lookup_model(dir, sha256) else {
        return false;
    };
    let path = model_path(dir, sha256);
    fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == spec.bytes)
}

pub(crate) fn read_verified_local(dir: &Path, sha256: &str) -> Option<Vec<u8>> {
    let (spec, _) = lookup_model(dir, sha256)?;
    let path = model_path(dir, sha256);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() != spec.bytes {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    (bytes.len() as u64 == spec.bytes && sha256_hex(&bytes) == sha256).then_some(bytes)
}

fn write_verified_model(
    dir: &Path,
    sha256: &str,
    expected_bytes: u64,
    bytes: &[u8],
) -> Result<(), String> {
    if bytes.len() as u64 != expected_bytes {
        return Err(format!(
            "3D model size mismatch for {sha256}: expected {expected_bytes}, got {}",
            bytes.len()
        ));
    }
    if sha256_hex(bytes) != sha256 {
        return Err(format!("3D model SHA-256 mismatch for {sha256}"));
    }
    let models_dir = dir.join("models");
    fs::create_dir_all(&models_dir).map_err(|e| e.to_string())?;
    let dest = model_path(dir, sha256);
    if read_verified_local(dir, sha256).is_none() {
        atomic_write(&dest, bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn fetch_and_cache_model(dir: &Path, sha256: &str) -> Result<Vec<u8>, String> {
    let (spec, cat_version) =
        lookup_model(dir, sha256).ok_or_else(|| format!("unknown 3D model sha256: {sha256}"))?;
    if let Some(cached) = read_verified_local(dir, sha256) {
        return Ok(cached);
    }
    let url = format!("{}/{}/{}", raw_base(), cat_version, spec.path);
    let bytes = download(&url, spec.bytes)?;
    write_verified_model(dir, sha256, spec.bytes, &bytes)?;
    Ok(bytes)
}

#[cfg(any(air_eda_local, test))]
pub(crate) fn install_pack_bytes(
    dir: &Path,
    cat: &ModelCatalog,
    pack_name: &str,
    zip_bytes: &[u8],
) -> Result<usize, String> {
    let pack = cat
        .packs
        .get(pack_name)
        .ok_or_else(|| format!("Unknown 3D model pack: {pack_name}"))?;
    if zip_bytes.len() as u64 != pack.bytes || sha256_hex(zip_bytes) != pack.sha256 {
        return Err(format!(
            "3D model pack {pack_name} failed SHA-256 or size verification"
        ));
    }
    let expected_models: BTreeMap<String, u64> = cat
        .models
        .iter()
        .filter(|(_, m)| m.pack == pack_name)
        .map(|(sha, m)| (sha.clone(), m.bytes))
        .collect();
    if expected_models.len() != pack.model_count {
        return Err(format!("Catalog model count mismatch for {pack_name}"));
    }

    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).map_err(|e| e.to_string())?;
    let mut installed_shas = BTreeSet::new();
    for (sha, expected_size) in &expected_models {
        let entry_name = format!("models/{sha}.step");
        let mut file = archive
            .by_name(&entry_name)
            .map_err(|e| format!("Pack {pack_name} missing {entry_name}: {e}"))?;
        if file.size() != *expected_size {
            return Err(format!("Pack {pack_name} size mismatch for {sha}"));
        }
        let mut buf = Vec::with_capacity(*expected_size as usize);
        (&mut file)
            .take(*expected_size + 1)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        write_verified_model(dir, sha, *expected_size, &buf)?;
        installed_shas.insert(sha.clone());
    }

    let packs_dir = dir.join("packs");
    fs::create_dir_all(&packs_dir).map_err(|e| e.to_string())?;
    atomic_write(&pack_marker(dir, pack_name), pack.sha256.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(installed_shas.len())
}

#[cfg(any(air_eda_local, test))]
pub(crate) fn install_pack(dir: &Path, pack_name: &str) -> Result<usize, String> {
    let cat = current(dir);
    let pack = cat
        .packs
        .get(pack_name)
        .ok_or_else(|| format!("Unknown 3D model pack: {pack_name}"))?;
    let url = format!("{}/download/{}/{pack_name}.zip", releases_base(), cat.version);
    let zip_bytes = download(&url, pack.bytes)?;
    install_pack_bytes(dir, &cat, pack_name, &zip_bytes)
}

#[cfg(any(air_eda_local, test))]
pub(crate) fn status(dir: &Path) -> RegistryStatus {
    let cat = current(dir);
    let cached_models = cat
        .models
        .keys()
        .filter(|sha| has_local_model(dir, sha))
        .count();
    let packs = cat
        .packs
        .iter()
        .map(|(name, spec)| {
            let marker_ok = fs::read_to_string(pack_marker(dir, name))
                .map(|s| s.trim() == spec.sha256)
                .unwrap_or(false);
            let all_models_cached = cat
                .models
                .iter()
                .filter(|(_, m)| m.pack == *name)
                .all(|(sha, _)| has_local_model(dir, sha));
            PackStatus {
                name: name.clone(),
                title: spec.title.clone(),
                sha256: spec.sha256.clone(),
                bytes: spec.bytes,
                model_count: spec.model_count,
                footprint_count: spec.footprint_count,
                installed: marker_ok && all_models_cached,
            }
        })
        .collect();
    RegistryStatus {
        version: cat.version,
        repository: cat.repository,
        cached_models,
        total_models: cat.models.len(),
        packs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "air-eda-model-registry-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn bundled_catalog_resolves_air_vendor_footprints() {
        let cat = bundled();
        assert_eq!(cat.schema, 1);
        assert!(cat.packs.contains_key("air-vendor"));

        let tmp = test_temp_dir("lookup");
        let resolved = lookup_footprint(
            &tmp,
            "AIR_Renesas:PLQP0048KB-B_Fig0009e_0.25x1.20mm",
        )
        .expect("bundled catalog should resolve AIR_Renesas LQFP48");
        assert_eq!(resolved.pack, "air-vendor");
        assert_eq!(resolved.license, "CC0-1.0");
        assert!(valid_sha256(&resolved.sha256));

        for fp in [
            "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12",
            "Connector_PinSocket_2.54mm:PinSocket_2x06_P2.54mm_Horizontal",
        ] {
            let conn = lookup_footprint(&tmp, fp)
                .unwrap_or_else(|| panic!("bundled catalog should resolve {fp}"));
            assert_eq!(conn.pack, "air-connectors");
            assert_eq!(conn.license, "CC0-1.0");
            assert!(valid_sha256(&conn.sha256));
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_rejects_untrusted_paths_and_bad_hashes() {
        let mut raw: serde_json::Value =
            serde_json::from_slice(include_bytes!("local/registry/models_3d_catalog.json")).unwrap();
        let first_sha = raw["models"].as_object().unwrap().keys().next().unwrap().clone();
        raw["models"][&first_sha]["path"] = serde_json::json!("../../etc/passwd.step");
        assert!(parse(&serde_json::to_vec(&raw).unwrap()).is_err());
    }

    #[test]
    fn install_pack_bytes_verifies_digest_and_caches_step() {
        let tmp = test_temp_dir("install");
        let step_bytes = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        let sha = sha256_hex(step_bytes);

        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file(format!("models/{sha}.step"), opts).unwrap();
            zw.write_all(step_bytes).unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = buf.into_inner();
        let zip_sha = sha256_hex(&zip_bytes);

        let mut packs = BTreeMap::new();
        packs.insert(
            "test-pack".to_string(),
            PackSpec {
                title: "Test Pack".into(),
                sha256: zip_sha,
                bytes: zip_bytes.len() as u64,
                model_count: 1,
                footprint_count: 1,
            },
        );
        let mut models = BTreeMap::new();
        models.insert(
            sha.clone(),
            ModelSpec {
                path: "models/test-pack/part/model.step".into(),
                pack: "test-pack".into(),
                bytes: step_bytes.len() as u64,
                license: "CC0-1.0".into(),
                author: "AIR-eda".into(),
                source: "test".into(),
            },
        );
        let mut footprints = BTreeMap::new();
        footprints.insert(
            "Test:Part".into(),
            FootprintMapping {
                sha256: sha.clone(),
                offset: [0.0, 0.0, 0.0],
                scale: [1.0, 1.0, 1.0],
                rotate: [0.0, 0.0, 0.0],
            },
        );
        let cat = ModelCatalog {
            schema: 1,
            version: "v9.9.9".into(),
            repository: "bolitecenv/air-eda-3d-models".into(),
            packs,
            models,
            footprints,
        };
        atomic_write(&tmp.join("catalog.json"), &serde_json::to_vec(&cat).unwrap()).unwrap();

        let mut damaged = zip_bytes.clone();
        damaged[0] ^= 1;
        assert!(install_pack_bytes(&tmp, &cat, "test-pack", &damaged).is_err());

        let count = install_pack_bytes(&tmp, &cat, "test-pack", &zip_bytes).unwrap();
        assert_eq!(count, 1);
        assert!(has_local_model(&tmp, &sha));
        assert_eq!(read_verified_local(&tmp, &sha).as_deref(), Some(step_bytes.as_slice()));
        let st = status(&tmp);
        assert_eq!(st.cached_models, 1);
        assert!(st.packs[0].installed);
        let _ = fs::remove_dir_all(&tmp);
    }
}
