//! Offline publisher. Reads original files verified against the KiCad revision.
use crate::{build_library, kicad_library::Pack};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path as FsPath,
    sync::OnceLock,
};
const SYMBOLS: &str = "https://gitlab.com/kicad/libraries/kicad-symbols/-/raw/a9012d8971ef2ea3243ffc9f19a5b4f153d8b334";
const FOOTPRINTS: &str = "https://gitlab.com/kicad/libraries/kicad-footprints/-/raw/e515f1c3213317d436e492c8c06620ef4caca84e";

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

fn read_verified(cache: &FsPath, expected: &str) -> Result<String, String> {
    let bytes =
        fs::read(cache.join(expected)).map_err(|e| format!("Missing source {expected}: {e}"))?;
    if format!("{:x}", Sha256::digest(&bytes)) != expected {
        return Err(format!("Incorrect source digest: {expected}"));
    }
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

fn fetch_symbols(cache: &FsPath, family: &str) -> Result<Vec<Value>, String> {
    let checksum = &sources().symbols[family];
    let url = source_url(SYMBOLS, &[&format!("{family}.kicad_sym")]);
    let source = read_verified(cache, checksum)?;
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
        parts = fetch_symbols(cache, family)?;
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
        let source = read_verified(cache, &sources().footprints[reference])?;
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
    let mut out = std::io::BufWriter::new(file);
    serde_json::to_writer(&mut out, &pack).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())
}
