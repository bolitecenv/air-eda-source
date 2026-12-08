//! Offline: fill the component library with real footprint geometry.
//!
//! The library is meant to be self-contained — one file per component holding
//! its symbol, its footprint and its 3D model — so that the running server
//! never needs a KiCad install. It was not: the footprint block carried pad
//! sizes but every pad sat at the origin, and the server papered over that by
//! reading the `.kicad_mod` itself on every lookup.
//!
//! This is the one place allowed to read KiCad, and it runs offline:
//!
//! ```text
//! cargo run --release -p api-rs -- build-library [--kicad-root PATH]
//!                                                [--limit N] [--dry-run]
//! ```
//!
//! It walks `data/library/components/*.json`, resolves each component's
//! footprint against the KiCad install with the same parser the server used to
//! call at runtime, and writes the geometry into the component file in canvas
//! units (10 units = 1 mm) — the units everything downstream already works in.
//!
//! Components whose footprint KiCad does not have are left untouched and
//! reported, so a partial run never quietly empties a component.

use crate::common::footprint::{
    kicad_mod_path, parse_footprint_model_3d, parse_kicad_mod_geometry,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

/// Written into each footprint block so the units can never be guessed wrong
/// again. The previous generator wrote millimetres into fields the server read
/// as canvas units.
const FOOTPRINT_UNITS: &str = "canvas";

/// Matches the `version` field in each component file and
/// `component-v1.schema.json`.
const COMPONENT_FORMAT_VERSION: u32 = 1;

pub(crate) struct Options {
    pub(crate) kicad_root: String,
    pub(crate) limit: Option<usize>,
    pub(crate) dry_run: bool,
}

#[derive(Default)]
pub(crate) struct Stats {
    pub(crate) seen: usize,
    pub(crate) filled: usize,
    pub(crate) already_current: usize,
    pub(crate) no_footprint_ref: usize,
    pub(crate) not_in_kicad: usize,
    pub(crate) unparsable: usize,
    pub(crate) with_3d: usize,
}

pub(crate) fn run(footprints_dir: &Path, options: &Options) -> Stats {
    let mut stats = Stats::default();

    let Ok(entries) = fs::read_dir(footprints_dir) else {
        eprintln!("no footprint library at {}", footprints_dir.display());
        return stats;
    };

    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter(|path| path.file_stem().and_then(|s| s.to_str()) != Some("index"))
        .collect();
    files.sort();

    for path in files {
        if options.limit.is_some_and(|n| stats.seen >= n) {
            break;
        }
        stats.seen += 1;

        let Ok(contents) = fs::read_to_string(&path) else {
            stats.unparsable += 1;
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&contents) else {
            stats.unparsable += 1;
            continue;
        };

        let Some(footprint_ref) = record["ref"]
            .as_str()
            .or_else(|| record["name"].as_str())
            .map(str::to_string)
        else {
            stats.no_footprint_ref += 1;
            continue;
        };

        let Some(mod_path) = kicad_mod_path(&footprint_ref, &options.kicad_root) else {
            stats.no_footprint_ref += 1;
            continue;
        };
        let Ok(mod_source) = fs::read_to_string(&mod_path) else {
            stats.not_in_kicad += 1;
            continue;
        };
        let name = footprint_ref.rsplit(':').next().unwrap_or(&footprint_ref);
        let Some(geometry) = parse_kicad_mod_geometry(&mod_source, name) else {
            stats.unparsable += 1;
            continue;
        };
        if geometry.pads.is_empty() {
            // A footprint with no copper is not something the board can place.
            stats.unparsable += 1;
            continue;
        }

        let mut footprint = serde_json::to_value(&geometry).expect("geometry serializes");
        // Keep the library:name ref rather than the bare name the parser
        // reports: it is what a part's `footprint_ref` matches on.
        footprint["ref"] = json!(footprint_ref);
        footprint["name"] = json!(footprint_ref);
        footprint["units"] = json!(FOOTPRINT_UNITS);

        // The 3D model's placement, so the viewer needs no KiCad parse either.
        // The file itself is not copied here — see the module docs.
        if let Some(model) = parse_footprint_model_3d(&mod_source, &options.kicad_root) {
            footprint["model_3d"] = json!({
                "path": model.path,
                "format": model.format,
                "offset": model.offset,
                "scale": model.scale,
                "rotate": model.rotate,
            });
            stats.with_3d += 1;
        }

        if record == footprint {
            stats.already_current += 1;
            continue;
        }

        if !options.dry_run {
            let serialized =
                serde_json::to_string_pretty(&footprint).expect("footprint serializes");
            if fs::write(&path, serialized).is_err() {
                stats.unparsable += 1;
                continue;
            }
        }
        stats.filled += 1;
    }

    stats
}

/// Rebuild `index.json` from the component files.
///
/// The index is what `/api/v1/components` searches; a component missing from it
/// is invisible no matter that its file is on disk. Writing components without
/// rewriting this is how an import appears to do nothing.
pub(crate) fn write_index(components_dir: &Path, dry_run: bool) -> usize {
    let Ok(entries) = fs::read_dir(components_dir) else {
        return 0;
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter(|path| {
            !matches!(
                path.file_stem().and_then(|s| s.to_str()),
                Some("index") | Some("manifest")
            )
        })
        .collect();
    paths.sort();

    let mut index = Vec::with_capacity(paths.len());
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(component) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let symbol = &component["symbol"];
        // Pin count for the whole symbol, falling back to the first unit for a
        // component that only splits its pins per unit.
        let pin_count = symbol["pins"]
            .as_array()
            .map(Vec::len)
            .filter(|n| *n > 0)
            .or_else(|| {
                symbol["units"]
                    .as_array()
                    .and_then(|units| units.first())
                    .and_then(|unit| unit["pins"].as_array())
                    .map(Vec::len)
            })
            .unwrap_or(0);

        let mut entry = json!({
            "id": component["id"],
            "name": component["name"],
            "category": match component["category"].as_str() {
                Some(category) => json!(category),
                None => json!("other"),
            },
            "tags": match component["tags"].as_array() {
                Some(tags) => json!(tags),
                None => json!([]),
            },
            "manufacturer": component["manufacturer"],
            "mpn": component["mpn"],
            "pin_count": pin_count,
            "designator_prefix": symbol["designator_prefix"],
            "footprint": component["footprint"]["name"],
            "version": component["version"],
            // A hand-authored component may leave these out; the index is a
            // fixed shape, so fill them rather than writing nulls into it.
            "updated_at": match component["updated_at"].as_str() {
                Some(stamp) => json!(stamp),
                None => json!(""),
            },
        });
        // Who shared a hosted contribution, as the API's own index writer
        // records it; an offline rebuild must not drop it.
        if let Some(sharing) = component.get("sharing").filter(|s| !s.is_null()) {
            entry["sharing"] = sharing.clone();
        }
        // Still indexed, so it resolves by id; search leaves it out.
        if component.get("hidden_from_search").is_some() {
            entry["hidden"] = json!(true);
        }
        index.push(entry);
    }

    if !dry_run {
        let path = components_dir.join("index.json");
        if let Ok(serialized) = serde_json::to_string_pretty(&index) {
            let _ = fs::write(path, serialized);
        }
    }
    index.len()
}

pub(crate) fn report(stats: &Stats, options: &Options) {
    println!(
        "component library build{}",
        if options.dry_run { " (dry run)" } else { "" }
    );
    println!("  components seen:        {}", stats.seen);
    println!("  geometry written:       {}", stats.filled);
    println!("  already current:        {}", stats.already_current);
    println!("  with a 3D model:        {}", stats.with_3d);
    println!("  no footprint ref:       {}", stats.no_footprint_ref);
    println!("  footprint not in KiCad: {}", stats.not_in_kicad);
    println!("  unreadable/unparsable:  {}", stats.unparsable);

    if stats.filled == 0 && stats.already_current == 0 {
        eprintln!(
            "\nNothing was filled in. Check --kicad-root points at a KiCad \
             SharedSupport directory containing footprints/*.pretty."
        );
    }
}

// ── Symbols ─────────────────────────────────────────────────────────
//
// Footprint geometry can be refilled for a component because the component says
// which footprint it is. Symbols cannot: nothing in a component records which
// KiCad symbol it was built from, so an existing component's symbol is the only
// copy there is and this pass leaves it alone.
//
// What this does is the thing that was actually missing — bringing a *new* part
// in. A symbol imported here records its origin in `symbol.source`, so unlike
// the components that predate this, it can be refreshed later.

/// Slug for a KiCad symbol ref: "Device:R" -> "device_r".
fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut last_underscore = true; // trims leading separators
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "unnamed".to_string()
    } else {
        out
    }
}

/// The catalogue's category for a part, from its designator prefix — the same
/// vocabulary the existing components and the Add Parts filter use.
pub(crate) fn category_for(designator_prefix: Option<&str>) -> &'static str {
    match designator_prefix.unwrap_or("").trim_end_matches('?') {
        "R" | "RV" | "RN" => "resistor",
        "C" | "CP" => "capacitor",
        "L" => "inductor",
        "D" => "diode",
        "LED" | "DS" => "led",
        "Q" | "M" => "transistor",
        "Y" | "X" => "crystal",
        "F" => "fuse",
        "SW" | "S" => "switch",
        "J" | "P" | "CN" => "connector",
        "U" | "IC" => "ic",
        _ => "other",
    }
}

#[derive(Default)]
pub(crate) struct SymbolStats {
    pub(crate) libraries: usize,
    pub(crate) symbols_seen: usize,
    pub(crate) imported: usize,
    pub(crate) refreshed: usize,
    pub(crate) skipped_existing: usize,
    pub(crate) skipped_pinless: usize,
}

/// Import symbols from a KiCad install as components.
///
/// `filter` matches a substring of "Library:Name", so a whole library
/// (`Device`) or one part (`Device:R`) can be brought in without pulling the
/// ~25,000 symbols a KiCad install carries.
pub(crate) fn import_symbols(
    components_dir: &Path,
    options: &Options,
    filter: &str,
) -> SymbolStats {
    let mut stats = SymbolStats::default();
    let symbols_root = Path::new(options.kicad_root.trim()).join("symbols");

    let Ok(entries) = fs::read_dir(&symbols_root) else {
        eprintln!("no KiCad symbol libraries at {}", symbols_root.display());
        return stats;
    };
    let mut libraries: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("kicad_sym"))
        .collect();
    libraries.sort();

    let needle = filter.to_lowercase();

    for library_path in libraries {
        let Some(library_name) = library_path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        // Skip a whole library early when the filter names a different one.
        if !needle.is_empty()
            && !library_name.to_lowercase().contains(&needle)
            && !needle.contains(&library_name.to_lowercase())
        {
            continue;
        }
        let Ok(source) = fs::read_to_string(&library_path) else {
            continue;
        };
        stats.libraries += 1;

        for symbol in crate::kicad_symbol_parse::parse_library(&source) {
            let symbol_ref = format!("{}:{}", library_name, symbol.name);
            if !needle.is_empty() && !symbol_ref.to_lowercase().contains(&needle) {
                continue;
            }
            stats.symbols_seen += 1;

            // A symbol with no pins is a graphic (a logo, a frame), not a part.
            if symbol.pins.is_empty() && symbol.units.iter().all(|u| u.pins.is_empty()) {
                stats.skipped_pinless += 1;
                continue;
            }

            let id = format!("{}_{}", slugify(library_name), slugify(&symbol.name));
            let path = components_dir.join(format!("{id}.json"));
            let existing: Option<Value> = fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok());

            // Only components this pass created carry `symbol.source`; anything
            // else came from the old pipeline and is not ours to overwrite.
            if let Some(current) = &existing {
                if current["symbol"]["source"].as_str() != Some(symbol_ref.as_str()) {
                    stats.skipped_existing += 1;
                    continue;
                }
            }

            let symbol_json = symbol_block(&symbol, &symbol_ref);

            let footprint_ref = symbol.footprint.clone().unwrap_or_default();
            let mut component = existing.clone().unwrap_or_else(|| {
                json!({
                    "$schema": "component-v1.schema.json",
                    "version": COMPONENT_FORMAT_VERSION,
                    "tags": [],
                    "manufacturer": Value::Null,
                    "mpn": Value::Null,
                    "suppliers": [{ "name": "kicad", "part_number": symbol_ref }],
                })
            });
            component["id"] = json!(id);
            component["name"] = json!(symbol_ref);
            component["category"] = json!(category_for(symbol.reference.as_deref()));
            component["description"] =
                json!(format!("{} from KiCad {}", symbol.name, library_name));
            component["symbol"] = symbol_json;
            component["updated_at"] = json!(now_stamp());
            // The footprint the symbol names, so the geometry pass can fill it.
            if component["footprint"]["name"]
                .as_str()
                .unwrap_or("")
                .is_empty()
            {
                component["footprint"] = json!({ "name": footprint_ref });
            }

            if !options.dry_run {
                if fs::create_dir_all(components_dir).is_err() {
                    continue;
                }
                let serialized =
                    serde_json::to_string_pretty(&component).expect("component serializes");
                if fs::write(&path, serialized).is_err() {
                    continue;
                }
            }
            if existing.is_some() {
                stats.refreshed += 1;
            } else {
                stats.imported += 1;
            }
        }
    }

    stats
}

/// The `symbol` block of a component imported from KiCad symbol `symbol_ref`.
/// `--compare-symbols` builds the same block to check a stored one against.
pub(crate) fn symbol_block(symbol: &crate::kicad_symbol::SymbolGraphic, symbol_ref: &str) -> Value {
    let mut block = serde_json::to_value(symbol).expect("symbol serializes");
    block["designator_prefix"] = json!(symbol.reference.clone().unwrap_or_default());
    block["source"] = json!(symbol_ref);
    block
}

fn now_stamp() -> String {
    // Seconds since the epoch is enough to order two runs; the exact wall clock
    // is not something anything depends on.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch-{secs}")
}

pub(crate) fn report_symbols(stats: &SymbolStats, options: &Options) {
    println!(
        "symbol import{}",
        if options.dry_run { " (dry run)" } else { "" }
    );
    println!("  libraries read:      {}", stats.libraries);
    println!("  symbols matched:     {}", stats.symbols_seen);
    println!("  new components:      {}", stats.imported);
    println!("  refreshed:           {}", stats.refreshed);
    println!("  left alone (older):  {}", stats.skipped_existing);
    println!("  skipped (no pins):   {}", stats.skipped_pinless);
}

// ── Splitting parts from footprints ─────────────────────────────────
//
// The library grew with one kind of record for two different things. Most of it
// is a footprint with an empty symbol bolted on — 12,982 of 15,474 entries have
// no pins at all — so `/api/v1/components` offered thousands of "parts" that
// cannot be placed on a schematic, and the Add Parts search was mostly noise.
//
// A footprint is not a part. After this:
//
//   footprints/<slug>.json   geometry, keyed by "Library:Name"
//   components/<id>.json     a part: a symbol plus the footprint it defaults to
//
// A component keeps only the footprint's *name*; the geometry lives in one
// place, which is also what `resolve_part_geometry` already looks up by.

/// File name for a footprint ref: "Resistor_SMD:R_0603_1608Metric" ->
/// "resistor_smd_r_0603_1608metric".
pub(crate) fn footprint_slug(footprint_ref: &str) -> String {
    slugify(footprint_ref)
}

#[derive(Default)]
pub(crate) struct SplitStats {
    pub(crate) scanned: usize,
    pub(crate) footprints_written: usize,
    pub(crate) parts_kept: usize,
    pub(crate) demoted_to_footprint: usize,
    pub(crate) dropped_no_geometry: usize,
}

/// One-time migration: pull the geometry out into `footprints/` and keep only
/// real parts in `components/`.
pub(crate) fn split_footprints(library_root: &Path, dry_run: bool) -> SplitStats {
    let mut stats = SplitStats::default();
    let components_dir = library_root.join("components");
    let footprints_dir = library_root.join("footprints");

    let Ok(entries) = fs::read_dir(&components_dir) else {
        eprintln!("no component library at {}", components_dir.display());
        return stats;
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter(|path| {
            !matches!(
                path.file_stem().and_then(|s| s.to_str()),
                Some("index") | Some("manifest")
            )
        })
        .collect();
    paths.sort();

    if !dry_run {
        let _ = fs::create_dir_all(&footprints_dir);
    }

    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut component) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        stats.scanned += 1;

        let footprint = component["footprint"].clone();
        let footprint_ref = footprint["name"].as_str().unwrap_or("").trim().to_string();

        // Move the geometry into the footprint library, once per ref.
        if footprint["units"].as_str() == Some(FOOTPRINT_UNITS) && !footprint_ref.is_empty() {
            let target = footprints_dir.join(format!("{}.json", footprint_slug(&footprint_ref)));
            if !target.exists() {
                let mut record = footprint.clone();
                // `ref` is the identity; `name` was carrying it before.
                record["ref"] = json!(footprint_ref);
                if !dry_run {
                    if let Ok(serialized) = serde_json::to_string_pretty(&record) {
                        if fs::write(&target, serialized).is_ok() {
                            stats.footprints_written += 1;
                        }
                    }
                } else {
                    stats.footprints_written += 1;
                }
            }
        }

        // Is this a part? Only if its symbol has pins to wire.
        let symbol = &component["symbol"];
        let has_pins = symbol["pins"].as_array().is_some_and(|p| !p.is_empty())
            || symbol["units"].as_array().is_some_and(|units| {
                units
                    .iter()
                    .any(|unit| unit["pins"].as_array().is_some_and(|p| !p.is_empty()))
            });

        if has_pins {
            // Keep the part, but let the footprint library own the geometry.
            component["footprint"] = json!({ "name": footprint_ref });
            if !dry_run {
                if let Ok(serialized) = serde_json::to_string_pretty(&component) {
                    let _ = fs::write(&path, serialized);
                }
            }
            stats.parts_kept += 1;
        } else {
            // Not placeable on a schematic. Its geometry is saved above; what is
            // left is an empty symbol nobody can use.
            if footprint["units"].as_str() != Some(FOOTPRINT_UNITS) {
                stats.dropped_no_geometry += 1;
            }
            if !dry_run {
                let _ = fs::remove_file(&path);
            }
            stats.demoted_to_footprint += 1;
        }
    }

    stats
}

/// Catalogue of the footprint library, for search.
pub(crate) fn write_footprint_index(library_root: &Path, dry_run: bool) -> usize {
    let footprints_dir = library_root.join("footprints");
    let Ok(entries) = fs::read_dir(&footprints_dir) else {
        return 0;
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter(|path| path.file_stem().and_then(|s| s.to_str()) != Some("index"))
        .collect();
    paths.sort();

    let mut index = Vec::with_capacity(paths.len());
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(footprint_ref) = record["ref"].as_str() else {
            continue;
        };
        index.push(json!({
            "ref": footprint_ref,
            "pad_count": record["pads"].as_array().map(Vec::len).unwrap_or(0),
        }));
    }

    if !dry_run {
        if let Ok(serialized) = serde_json::to_string_pretty(&index) {
            let _ = fs::write(footprints_dir.join("index.json"), serialized);
        }
    }
    index.len()
}

pub(crate) fn report_split(stats: &SplitStats, dry_run: bool) {
    println!("split{}", if dry_run { " (dry run)" } else { "" });
    println!("  components scanned:  {}", stats.scanned);
    println!("  footprints written:  {}", stats.footprints_written);
    println!("  parts kept:          {}", stats.parts_kept);
    println!("  moved to footprints: {}", stats.demoted_to_footprint);
    println!(
        "    of which had no geometry either: {}",
        stats.dropped_no_geometry
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offline index carries what the API's index writer carries: a
    /// hosted contribution's `sharing`, and `hidden` for a marked part.
    #[test]
    fn the_index_keeps_sharing_and_marks_hidden_parts() {
        let dir = std::env::temp_dir().join(format!(
            "air-eda-build-index-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let part = |id: &str, extra: Value| {
            let mut c = json!({"id": id, "name": id, "version": 1, "updated_at": "t",
                "symbol": {"designator_prefix": "U", "pins": [{"number": "1"}]},
                "footprint": {"name": "F"}});
            for (k, v) in extra.as_object().unwrap() {
                c[k] = v.clone();
            }
            fs::write(dir.join(format!("{id}.json")), c.to_string()).unwrap();
        };
        part("plain", json!({}));
        part(
            "shared",
            json!({"sharing": {"visibility": "shared", "revision": 1}}),
        );
        part("hidden", json!({"hidden_from_search": {"reason": "x"}}));

        assert_eq!(write_index(&dir, false), 3);
        let index: Vec<Value> =
            serde_json::from_str(&fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
        let entry = |id: &str| index.iter().find(|e| e["id"] == id).unwrap().clone();
        assert!(entry("plain").get("sharing").is_none());
        assert!(entry("plain").get("hidden").is_none());
        assert_eq!(entry("shared")["sharing"]["visibility"], "shared");
        assert_eq!(entry("hidden")["hidden"], true);
        fs::remove_dir_all(&dir).ok();
    }
}
