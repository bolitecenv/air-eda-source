//! Family ZIPs published by the AIR-eda libraries repository.
use super::Pack;
use crate::routes::components;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::Path,
    sync::OnceLock,
    time::Duration,
};

const RELEASES: &str = "https://github.com/bolitecenv/air-eda-libraries/releases";
pub(super) const DEFAULT_PACKS: &[(&str, &[u8])] = &[
    ("starter", include_bytes!("registry/starter.zip")),
    ("Device", include_bytes!("registry/Device.zip")),
];

#[derive(Clone, Deserialize)]
pub(super) struct Family {
    sha256: String,
    bytes: u64,
    json_bytes: u64,
    symbols: usize,
    footprints: usize,
}
#[derive(Clone, Deserialize)]
pub(super) struct Catalog {
    schema: u32,
    pub version: String,
    pub families: BTreeMap<String, Family>,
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
fn parse(bytes: &[u8]) -> Result<Catalog, String> {
    let cat: Catalog = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if cat.schema != 1
        || version(&cat.version).is_none()
        || cat.families.is_empty()
        || cat.families.iter().any(|(name, f)| {
            name.len() > 120
                || !name
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                || f.sha256.len() != 64
                || !f.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                || !(1..=64 * 1024 * 1024).contains(&f.bytes)
                || !(1..=128 * 1024 * 1024).contains(&f.json_bytes)
        })
    {
        return Err("Unsupported AIR-eda library catalog".into());
    }
    Ok(cat)
}
pub(super) fn bundled() -> &'static Catalog {
    static CAT: OnceLock<Catalog> = OnceLock::new();
    CAT.get_or_init(|| {
        parse(include_bytes!("registry/catalog.json")).expect("bundled AIR-eda library catalog")
    })
}
pub(super) fn current(dir: &Path) -> Catalog {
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
        return Err("Library download exceeds expected size".into());
    }
    Ok(bytes)
}
pub(super) fn refresh(dir: &Path) -> Result<Catalog, String> {
    let bytes = download(
        &format!("{RELEASES}/latest/download/catalog.json"),
        2 * 1024 * 1024,
    )?;
    let next = parse(&bytes)?;
    let active = current(dir);
    if version(&next.version) <= version(&active.version) {
        return Ok(active);
    }
    components::atomic_write(&dir.join("catalog.json"), &bytes).map_err(|e| e.to_string())?;
    Ok(next)
}
pub(super) fn decode(bytes: &[u8], spec: &Family) -> Result<Pack, String> {
    if bytes.len() as u64 != spec.bytes || format!("{:x}", Sha256::digest(bytes)) != spec.sha256 {
        return Err("Library ZIP failed SHA-256 or size verification".into());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let file = zip.by_name("pack.json").map_err(|e| e.to_string())?;
    if file.size() != spec.json_bytes {
        return Err("Invalid pack.json length".into());
    }
    let mut json = Vec::new();
    file.take(spec.json_bytes + 1)
        .read_to_end(&mut json)
        .map_err(|e| e.to_string())?;
    if json.len() as u64 != spec.json_bytes {
        return Err("Invalid expanded pack length".into());
    }
    let pack: Pack = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    if pack.components.len() != spec.symbols || pack.footprints.len() != spec.footprints {
        return Err("Invalid library counts".into());
    }
    let mut refs = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for f in &pack.footprints {
        let id = f["ref"].as_str().ok_or("Missing footprint reference")?;
        let slug = components::footprint_file_slug(id);
        if id.is_empty()
            || slug.is_empty()
            || slug.len() > 245
            || matches!(slug.as_str(), "index" | "manifest")
            || !paths.insert(slug)
            || !refs.insert(id)
        {
            return Err(format!("Invalid footprint identity: {id}"));
        }
    }
    let mut ids = BTreeSet::new();
    for c in &pack.components {
        let id = c["id"].as_str().ok_or("Missing symbol ID")?;
        if !components::valid_component_id(id) || !ids.insert(id) {
            return Err(format!("Invalid symbol identity: {id}"));
        }
        if let Some(fp) = c["footprint"]["name"].as_str().filter(|s| !s.is_empty()) {
            if !refs.contains(fp) {
                return Err(format!("Pack lacks footprint: {fp}"));
            }
        }
    }
    Ok(pack)
}
pub(super) fn fetch_pack(tag: &str, family: &str, spec: &Family) -> Result<Pack, String> {
    let bytes = download(
        &format!("{RELEASES}/download/{tag}/{family}.zip"),
        spec.bytes,
    )?;
    decode(&bytes, spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_default_packs_and_rejects_a_corrupted_download() {
        for (name, bytes) in DEFAULT_PACKS {
            let spec = &bundled().families[*name];
            assert!(decode(bytes, spec).is_ok());
            let mut damaged = bytes.to_vec();
            damaged[0] ^= 1;
            assert!(decode(&damaged, spec).is_err());
        }
    }

    #[test]
    fn version_order_is_numeric_and_rejects_untrusted_paths() {
        assert!(version("v1.10.0") > version("v1.2.20"));
        for input in ["../v1.0.0", "v1.0.0/path", "v1.1", "v1.2.3.4"] {
            assert_eq!(version(input), None);
        }
    }
}
