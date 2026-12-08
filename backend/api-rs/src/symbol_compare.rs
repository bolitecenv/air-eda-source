//! Offline, read-only: compare the component library's symbols with a KiCad
//! install's `.kicad_sym` libraries.
//!
//! ```text
//! cargo run --release -p api-rs -- build-library --compare-symbols \
//!     [--kicad-root PATH] [--report FILE.json]
//! ```
//!
//! Two kinds of component live in the library:
//!
//! - those `build-library --symbols` imported, which record their KiCad
//!   symbol in `symbol.source`. Each is re-imported in memory and compared
//!   field by field, so a parser change or a KiCad update shows up here.
//! - those the retired Python pipeline wrote. They do not say which symbol
//!   they came from, so each is matched by geometry against every KiCad
//!   symbol: first pins and drawing, then pins alone.
//!
//! Every component is also checked against its footprint: a symbol pin with
//! no pad of that number, or a pad with no pin, cannot be wired as drawn.
//!
//! Nothing is written except the optional report — unless `--hide-mismatched`
//! is given, which marks the old components whose generic symbol cannot be
//! wired to their footprint as hidden from search (see [`hide_mismatched`]).

use crate::build_library::{footprint_slug, symbol_block};
use crate::kicad_symbol::SymbolGraphic;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// Coordinates are compared in micrometres: KiCad writes at most four
/// decimals of a millimetre, and the old pipeline round-tripped through f64.
fn um(value: f64) -> i64 {
    (value * 1000.).round() as i64
}

fn num(value: &Value) -> i64 {
    um(value.as_f64().unwrap_or(0.))
}

/// The unit a component is drawn from by default: the first of `units`, or
/// the top-level pins and primitives when it has none.
fn first_unit(symbol: &Value) -> (&[Value], &[Value]) {
    let empty: &[Value] = &[];
    if let Some(unit) = symbol["units"].as_array().and_then(|u| u.first()) {
        let pins = unit["pins"].as_array().map(Vec::as_slice).unwrap_or(empty);
        let prims = unit["primitives"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(empty);
        if !pins.is_empty() || !prims.is_empty() {
            return (pins, prims);
        }
    }
    (
        symbol["pins"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(empty),
        symbol["primitives"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(empty),
    )
}

/// Pin positions and numbers, order-free.
fn pins_key(pins: &[Value]) -> String {
    let mut keys: Vec<String> = pins
        .iter()
        .map(|p| {
            format!(
                "{}@{},{},{},{}",
                p["number"].as_str().unwrap_or(""),
                num(&p["x"]),
                num(&p["y"]),
                (p["angle"].as_f64().unwrap_or(0.).round() as i64).rem_euclid(360),
                num(&p["length"]),
            )
        })
        .collect();
    keys.sort();
    keys.join(";")
}

fn primitive_key(p: &Value) -> String {
    match p["kind"].as_str().unwrap_or("") {
        "rectangle" => {
            let (x1, x2) = (num(&p["x1"]), num(&p["x2"]));
            let (y1, y2) = (num(&p["y1"]), num(&p["y2"]));
            format!(
                "r{},{},{},{}",
                x1.min(x2),
                y1.min(y2),
                x1.max(x2),
                y1.max(y2)
            )
        }
        "circle" => format!("c{},{},{}", num(&p["cx"]), num(&p["cy"]), num(&p["r"])),
        "arc" => {
            // Either end may be written first.
            let a = (num(&p["x1"]), num(&p["y1"]));
            let b = (num(&p["x2"]), num(&p["y2"]));
            let (a, b) = if a <= b { (a, b) } else { (b, a) };
            format!(
                "a{},{},{},{},{},{}",
                a.0,
                a.1,
                num(&p["xm"]),
                num(&p["ym"]),
                b.0,
                b.1
            )
        }
        "polyline" => {
            let mut points: Vec<(i64, i64)> = p["points"]
                .as_array()
                .map(|pts| pts.iter().map(|pt| (num(&pt[0]), num(&pt[1]))).collect())
                .unwrap_or_default();
            // A polyline is the same line drawn from either end.
            let mut reversed = points.clone();
            reversed.reverse();
            if reversed < points {
                points = reversed;
            }
            let body: Vec<String> = points.iter().map(|(x, y)| format!("{x},{y}")).collect();
            format!("p{}", body.join(" "))
        }
        other => format!("?{other}"),
    }
}

/// Pins plus drawing, order-free.
fn geometry_key(pins: &[Value], prims: &[Value]) -> String {
    let mut drawing: Vec<String> = prims.iter().map(primitive_key).collect();
    drawing.sort();
    format!("{}|{}", pins_key(pins), drawing.join(";"))
}

fn pin_name(p: &Value) -> String {
    match p["name"].as_str().map(str::trim) {
        None | Some("~") => String::new(),
        Some(name) => name.to_string(),
    }
}

fn pin_type(p: &Value) -> String {
    p["pin_type"]
        .as_str()
        .or_else(|| p["type"].as_str())
        .unwrap_or("")
        .to_string()
}

/// Every pin number the symbol has, across all units.
fn pin_numbers(symbol: &Value) -> BTreeSet<String> {
    let mut numbers = BTreeSet::new();
    let mut add = |pins: &Value| {
        for pin in pins.as_array().into_iter().flatten() {
            if let Some(n) = pin["number"].as_str().filter(|n| !n.is_empty()) {
                numbers.insert(n.to_string());
            }
        }
    };
    add(&symbol["pins"]);
    for unit in symbol["units"].as_array().into_iter().flatten() {
        add(&unit["pins"]);
    }
    numbers
}

/// Field-by-field differences between a stored symbol and a fresh import.
/// Empty when they agree.
fn symbol_differences(stored: &Value, fresh: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let (sp, sd) = first_unit(stored);
    let (fp, fd) = first_unit(fresh);
    if pins_key(sp) != pins_key(fp) {
        out.push(format!("pins ({} → {})", sp.len(), fp.len()));
    } else {
        let names = |pins: &[Value]| {
            let mut v: Vec<(String, String, String)> = pins
                .iter()
                .map(|p| {
                    (
                        p["number"].as_str().unwrap_or("").to_string(),
                        pin_name(p),
                        pin_type(p),
                    )
                })
                .collect();
            v.sort();
            v
        };
        if names(sp) != names(fp) {
            out.push("pin names or types".into());
        }
    }
    if geometry_key(&[], sd) != geometry_key(&[], fd) {
        out.push(format!("drawing ({} → {} shapes)", sd.len(), fd.len()));
    }
    let units = |s: &Value| s["units"].as_array().map(Vec::len).unwrap_or(0);
    if units(stored) != units(fresh) {
        out.push(format!("units ({} → {})", units(stored), units(fresh)));
    } else {
        // Later units, compared the same way as the first.
        let a = stored["units"].as_array().cloned().unwrap_or_default();
        let b = fresh["units"].as_array().cloned().unwrap_or_default();
        let unit_key = |u: &Value| {
            geometry_key(
                u["pins"].as_array().map(Vec::as_slice).unwrap_or(&[]),
                u["primitives"].as_array().map(Vec::as_slice).unwrap_or(&[]),
            )
        };
        if a.iter()
            .zip(&b)
            .skip(1)
            .any(|(x, y)| unit_key(x) != unit_key(y))
        {
            out.push("a later unit".into());
        }
        if a.iter().zip(&b).any(|(x, y)| x["label"] != y["label"]) {
            out.push("unit names".into());
        }
    }
    for field in ["designator_prefix", "footprint"] {
        let text = |s: &Value| s[field].as_str().unwrap_or("").to_string();
        if text(stored) != text(fresh) {
            out.push(format!("{field} ({:?} → {:?})", text(stored), text(fresh)));
        }
    }
    out
}

/// One KiCad install's symbols, indexed for lookup.
struct KicadSymbols {
    by_ref: HashMap<String, SymbolGraphic>,
    by_geometry: HashMap<String, Vec<String>>,
    by_pins: HashMap<String, Vec<String>>,
}

fn load_kicad(kicad_root: &str) -> Result<KicadSymbols, String> {
    let root = Path::new(kicad_root.trim()).join("symbols");
    let mut libraries: Vec<_> = fs::read_dir(&root)
        .map_err(|e| format!("no KiCad symbol libraries at {}: {e}", root.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("kicad_sym"))
        .collect();
    libraries.sort();

    let mut symbols = KicadSymbols {
        by_ref: HashMap::new(),
        by_geometry: HashMap::new(),
        by_pins: HashMap::new(),
    };
    for path in libraries {
        let Some(library) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(source) = fs::read_to_string(&path) else {
            continue;
        };
        for symbol in crate::kicad_symbol_parse::parse_library(&source) {
            let symbol_ref = format!("{library}:{}", symbol.name);
            let block = symbol_block(&symbol, &symbol_ref);
            let (pins, prims) = first_unit(&block);
            if !pins.is_empty() {
                symbols
                    .by_geometry
                    .entry(geometry_key(pins, prims))
                    .or_default()
                    .push(symbol_ref.clone());
                symbols
                    .by_pins
                    .entry(pins_key(pins))
                    .or_default()
                    .push(symbol_ref.clone());
            }
            symbols.by_ref.insert(symbol_ref, symbol);
        }
    }
    if symbols.by_ref.is_empty() {
        return Err(format!("no symbols found under {}", root.display()));
    }
    Ok(symbols)
}

/// Distinct non-empty pad numbers of a saved footprint, or None when the
/// library has no such footprint.
fn pad_numbers(footprints_dir: &Path, footprint_ref: &str) -> Option<BTreeSet<String>> {
    let path = footprints_dir.join(format!("{}.json", footprint_slug(footprint_ref)));
    let record: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    if record["ref"].as_str() != Some(footprint_ref) {
        return None;
    }
    Some(
        record["pads"]
            .as_array()?
            .iter()
            .filter_map(|pad| pad["pin"].as_str().or_else(|| pad["number"].as_str()))
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// Up to `n` refs, the `Device` library first since that is where the
/// generic symbols the old pipeline used live.
fn some_refs(refs: &[String], n: usize) -> Vec<String> {
    let mut refs = refs.to_vec();
    refs.sort_by_key(|r| (!r.starts_with("Device:"), r.clone()));
    refs.truncate(n);
    refs
}

#[derive(Default)]
pub(crate) struct Summary {
    pub(crate) kicad_symbols: usize,
    pub(crate) components: usize,
    /// status → count, for imported and for old components separately.
    pub(crate) imported: BTreeMap<&'static str, usize>,
    pub(crate) old: BTreeMap<&'static str, usize>,
    pub(crate) pads: BTreeMap<&'static str, usize>,
    pub(crate) rows: Vec<Value>,
    /// The component file each row was read from.
    pub(crate) paths: Vec<PathBuf>,
}

pub(crate) fn compare(library_root: &Path, kicad_root: &str) -> Result<Summary, String> {
    let kicad = load_kicad(kicad_root)?;
    let components_dir = library_root.join("components");
    let footprints_dir = library_root.join("footprints");

    let mut paths: Vec<_> = fs::read_dir(&components_dir)
        .map_err(|e| format!("no component library at {}: {e}", components_dir.display()))?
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

    let mut summary = Summary {
        kicad_symbols: kicad.by_ref.len(),
        ..Summary::default()
    };
    for path in paths {
        let Ok(component) = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
        else {
            continue;
        };
        summary.components += 1;
        let symbol = &component["symbol"];
        let mut row = json!({
            "id": component["id"],
            "name": component["name"],
            "designator_prefix": symbol["designator_prefix"],
        });

        if let Some(source) = symbol["source"].as_str() {
            let status = match kicad.by_ref.get(source) {
                None => "not_in_kicad",
                Some(fresh) => {
                    let differences = symbol_differences(symbol, &symbol_block(fresh, source));
                    if differences.is_empty() {
                        "same"
                    } else {
                        row["differences"] = json!(differences);
                        "differs"
                    }
                }
            };
            row["source"] = json!(source);
            row["status"] = json!(status);
            *summary.imported.entry(status).or_default() += 1;
        } else {
            let (pins, prims) = first_unit(symbol);
            let status = if pins.is_empty() {
                "no_pins"
            } else if let Some(refs) = kicad.by_geometry.get(&geometry_key(pins, prims)) {
                row["matches"] = json!(some_refs(refs, 5));
                "drawing_matches"
            } else if let Some(refs) = kicad.by_pins.get(&pins_key(pins)) {
                row["matches"] = json!(some_refs(refs, 5));
                "pins_match"
            } else {
                "no_match"
            };
            row["status"] = json!(status);
            *summary.old.entry(status).or_default() += 1;
        }

        // Symbol pins against footprint pads.
        let footprint_ref = component["footprint"]["name"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        let pads = if footprint_ref.is_empty() {
            "no_footprint"
        } else {
            match pad_numbers(&footprints_dir, &footprint_ref) {
                None => "footprint_missing",
                Some(pads) => {
                    let pins = pin_numbers(symbol);
                    let no_pad: Vec<_> = pins.difference(&pads).cloned().collect();
                    let no_pin: Vec<_> = pads.difference(&pins).cloned().collect();
                    if no_pad.is_empty() && no_pin.is_empty() {
                        "match"
                    } else {
                        row["pins_without_pad"] = json!(no_pad);
                        row["pads_without_pin"] = json!(no_pin);
                        row["pin_count"] = json!(pins.len());
                        row["pad_count"] = json!(pads.len());
                        if no_pad.is_empty() {
                            "pads_without_pin"
                        } else {
                            "pins_without_pad"
                        }
                    }
                }
            }
        };
        row["footprint"] = json!(footprint_ref);
        row["pads"] = json!(pads);
        *summary.pads.entry(pads).or_default() += 1;
        summary.rows.push(row);
        summary.paths.push(path);
    }
    Ok(summary)
}

/// Who set a `hidden_from_search` marker. Only markers with this `by` are
/// lifted again when a component stops matching the rule.
pub(crate) const HIDDEN_BY: &str = "build-library --hide-mismatched";

/// Pads a symbol is not expected to have a pin for: mounting and shield
/// tabs and unplated holes (`MP`, `SH`, `NPTH1`).
fn is_mounting_pad(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["NPTH", "MP", "SH"].iter().any(|prefix| {
        upper
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
    })
}

/// The marker to put on a compared component, or None when it should stay
/// searchable.
///
/// Only components from the old pipeline are hidden: those with no
/// `symbol.source` whose symbol is one of KiCad's own (matched by drawing or
/// by pins). That pipeline put a generic symbol on every footprint, so a
/// 10-pad display came out as a 2-pin diode. A hand-made symbol that draws
/// only some of a package's pins matches no KiCad symbol and is left alone.
fn hide_marker(row: &Value) -> Option<Value> {
    if !matches!(
        row["status"].as_str(),
        Some("drawing_matches" | "pins_match")
    ) {
        return None;
    }
    let list = |key: &str| -> Vec<String> {
        row[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let pins_without_pad = list("pins_without_pad");
    let pads_without_pin: Vec<String> = list("pads_without_pin")
        .into_iter()
        .filter(|pad| !is_mounting_pad(pad))
        .collect();
    if pins_without_pad.is_empty() && pads_without_pin.is_empty() {
        return None;
    }
    Some(json!({
        "by": HIDDEN_BY,
        "reason": "the symbol's pin numbers do not match the footprint's pads",
        "symbol_matches": row["matches"],
        "pins_without_pad": pins_without_pad,
        "pads_without_pin": pads_without_pin,
    }))
}

#[derive(Default)]
pub(crate) struct HideStats {
    pub(crate) hidden: usize,
    pub(crate) already_hidden: usize,
    pub(crate) shown_again: usize,
}

/// Mark (or unmark) components as hidden from search, from a comparison.
/// The symbol, footprint and `updated_at` are left as they are: what a
/// project already uses must keep resolving and drawing exactly as before.
pub(crate) fn hide_mismatched(summary: &Summary, dry_run: bool) -> HideStats {
    let mut stats = HideStats::default();
    for (row, path) in summary.rows.iter().zip(&summary.paths) {
        let Ok(mut component) = fs::read_to_string(path)
            .map_err(|_| ())
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|_| ()))
        else {
            continue;
        };
        let current = component.get("hidden_from_search").cloned();
        let ours = current
            .as_ref()
            .is_some_and(|m| m["by"].as_str() == Some(HIDDEN_BY));
        match hide_marker(row) {
            Some(marker) => {
                if current.as_ref() == Some(&marker) {
                    stats.already_hidden += 1;
                    continue;
                }
                if current.is_some() && !ours {
                    // Someone else hid it, for their own reason.
                    stats.already_hidden += 1;
                    continue;
                }
                component["hidden_from_search"] = marker;
                stats.hidden += 1;
            }
            None if ours => {
                component
                    .as_object_mut()
                    .expect("component is an object")
                    .remove("hidden_from_search");
                stats.shown_again += 1;
            }
            None => continue,
        }
        if !dry_run {
            let serialized =
                serde_json::to_string_pretty(&component).expect("component serializes");
            if let Err(error) = fs::write(path, serialized) {
                eprintln!("could not write {}: {error}", path.display());
            }
        }
    }
    stats
}

pub(crate) fn report(summary: &Summary) {
    println!("symbol comparison (read-only)");
    println!("  KiCad symbols:   {}", summary.kicad_symbols);
    println!("  components:      {}", summary.components);
    println!("  imported by build-library --symbols (re-imported and compared):");
    for (status, n) in &summary.imported {
        println!("    {status:<20} {n}");
    }
    println!("  from the old pipeline (matched by geometry):");
    for (status, n) in &summary.old {
        println!("    {status:<20} {n}");
    }
    println!("  symbol pins against footprint pads:");
    for (status, n) in &summary.pads {
        println!("    {status:<20} {n}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_only_old_generic_symbols_that_cannot_be_wired() {
        let display = json!({"status": "drawing_matches", "matches": ["Device:D"],
            "pins_without_pad": [], "pads_without_pin": ["3", "4", "MP"]});
        let marker = hide_marker(&display).expect("hidden");
        assert_eq!(marker["by"], HIDDEN_BY);
        assert_eq!(marker["pads_without_pin"], json!(["3", "4"]));
        assert_eq!(marker["symbol_matches"], json!(["Device:D"]));

        // Only mounting tabs and holes left over: wireable as drawn.
        let connector = json!({"status": "drawing_matches",
            "pins_without_pad": [], "pads_without_pin": ["MP", "SH", "NPTH1"]});
        assert!(hide_marker(&connector).is_none());

        // A pin with nowhere to land is hidden too.
        let switch =
            json!({"status": "pins_match", "pins_without_pad": ["2"], "pads_without_pin": []});
        assert!(hide_marker(&switch).is_some());

        // Hand-made symbols and imported ones are never hidden by this rule.
        for status in ["no_match", "same", "differs"] {
            let row =
                json!({"status": status, "pins_without_pad": ["9"], "pads_without_pin": ["1"]});
            assert!(hide_marker(&row).is_none(), "{status}");
        }
        assert!(is_mounting_pad("mp") && is_mounting_pad("NPTH2") && !is_mounting_pad("SHIELD"));
    }

    #[test]
    fn geometry_ignores_order_and_direction() {
        let a = json!([
            {"kind": "polyline", "points": [[0.0, 1.0], [2.0, 1.0]]},
            {"kind": "rectangle", "x1": 1.0, "y1": 2.0, "x2": -1.0, "y2": -2.0}
        ]);
        let b = json!([
            {"kind": "rectangle", "x1": -1.0, "y1": -2.0, "x2": 1.0, "y2": 2.0},
            {"kind": "polyline", "points": [[2.0, 1.0], [0.0, 1.0]]}
        ]);
        let pins = json!([
            {"number": "1", "x": 0.0, "y": 3.81, "angle": 270.0, "length": 1.27},
            {"number": "2", "x": 0.0, "y": -3.81, "angle": -90.0, "length": 1.27}
        ]);
        let pins = pins.as_array().unwrap();
        assert_eq!(
            geometry_key(pins, a.as_array().unwrap()),
            geometry_key(pins, b.as_array().unwrap())
        );
        // -90° and 270° are the same direction, and order does not matter.
        let mut turned = pins.clone();
        turned.reverse();
        turned[0]["angle"] = json!(270.0);
        assert_eq!(pins_key(pins), pins_key(&turned));
        // Swapping which pin is where is a different symbol.
        let mut swapped = pins.clone();
        swapped[0]["number"] = json!("2");
        swapped[1]["number"] = json!("1");
        assert_ne!(pins_key(pins), pins_key(&swapped));
    }

    #[test]
    fn reports_what_changed_in_a_re_import() {
        let stored = json!({
            "designator_prefix": "R", "footprint": null,
            "pins": [{"number": "1", "x": 0.0, "y": 2.54, "angle": 270.0, "length": 0.762, "name": null, "pin_type": "passive"}],
            "primitives": [],
            "units": [{"unit": 1, "pins": [{"number": "1", "x": 0.0, "y": 2.54, "angle": 270.0, "length": 0.762, "name": null, "pin_type": "passive"}], "primitives": []}]
        });
        assert!(symbol_differences(&stored, &stored).is_empty());
        let mut fresh = stored.clone();
        fresh["units"][0]["pins"][0]["name"] = json!("A");
        fresh["designator_prefix"] = json!("RN");
        assert_eq!(
            symbol_differences(&stored, &fresh),
            vec![
                "pin names or types".to_string(),
                "designator_prefix (\"R\" → \"RN\")".to_string()
            ]
        );
    }

    #[test]
    fn pin_numbers_cover_every_unit() {
        let symbol = json!({
            "pins": [{"number": "1"}],
            "units": [{"pins": [{"number": "1"}, {"number": "2"}]}, {"pins": [{"number": "3"}, {"number": ""}]}]
        });
        let numbers: Vec<_> = pin_numbers(&symbol).into_iter().collect();
        assert_eq!(numbers, ["1", "2", "3"]);
    }
}
