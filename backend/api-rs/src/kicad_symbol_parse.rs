//! Reading KiCad's `.kicad_sym` symbol libraries.
//!
//! Offline only — used by `build-library` to import a symbol into the component
//! library. The running server never parses a symbol library: it reads the
//! symbols the generator already wrote into `components/<id>.json`.
//!
//! Restored from the parser the server used to carry before symbols moved into
//! the component library, so the shapes it produces are the ones the sheet
//! layer already knows how to draw.

use crate::kicad_symbol::{
    find_child, parse_sexpr, SExpr, SymbolGraphic, SymbolPin, SymbolPrimitive, SymbolUnit,
};
use std::collections::BTreeMap;

/// The list head of an s-expression node, e.g. `symbol` in `(symbol "R" ...)`.
fn head(node: &SExpr) -> Option<&str> {
    node.as_list()
        .and_then(|items| items.first())
        .and_then(|item| item.as_atom())
}

fn read_f64(node: &SExpr) -> Option<f64> {
    node.as_atom()?.parse::<f64>().ok()
}

fn read_xy(items: &[SExpr]) -> Option<(f64, f64)> {
    let x = read_f64(items.get(1)?)?;
    let y = read_f64(items.get(2)?)?;
    Some((x, y))
}

fn parse_rectangle(items: &[SExpr]) -> Option<SymbolPrimitive> {
    let (x1, y1) = read_xy(find_child(items, "start")?)?;
    let (x2, y2) = read_xy(find_child(items, "end")?)?;
    Some(SymbolPrimitive::Rectangle { x1, y1, x2, y2 })
}

fn parse_polyline(items: &[SExpr]) -> Option<SymbolPrimitive> {
    let pts = find_child(items, "pts")?;
    let mut points = Vec::new();
    for node in pts {
        if head(node) == Some("xy") {
            if let Some(list) = node.as_list() {
                if let Some((x, y)) = read_xy(list) {
                    points.push([x, y]);
                }
            }
        }
    }
    if points.len() < 2 {
        return None;
    }
    Some(SymbolPrimitive::Polyline { points })
}

fn parse_circle(items: &[SExpr]) -> Option<SymbolPrimitive> {
    let (cx, cy) = read_xy(find_child(items, "center")?)?;
    let r = read_f64(find_child(items, "radius")?.get(1)?)?;
    Some(SymbolPrimitive::Circle { cx, cy, r })
}

fn parse_arc(items: &[SExpr]) -> Option<SymbolPrimitive> {
    let (x1, y1) = read_xy(find_child(items, "start")?)?;
    let (xm, ym) = read_xy(find_child(items, "mid")?)?;
    let (x2, y2) = read_xy(find_child(items, "end")?)?;
    Some(SymbolPrimitive::Arc {
        x1,
        y1,
        xm,
        ym,
        x2,
        y2,
    })
}

fn parse_pin(items: &[SExpr]) -> Option<SymbolPin> {
    let at = find_child(items, "at")?;
    let x = read_f64(at.get(1)?)?;
    let y = read_f64(at.get(2)?)?;
    let angle = at.get(3).and_then(read_f64).unwrap_or(0.0);
    let length = find_child(items, "length")
        .and_then(|list| list.get(1))
        .and_then(read_f64)
        .unwrap_or(0.0);
    let number = find_child(items, "number")
        .and_then(|list| list.get(1))
        .and_then(|node| node.as_atom())
        .unwrap_or("")
        .to_string();
    let name = find_child(items, "name")
        .and_then(|list| list.get(1))
        .and_then(|node| node.as_atom())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value != "~");
    let pin_type = items
        .get(1)
        .and_then(|node| node.as_atom())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value != "~");
    Some(SymbolPin {
        x,
        y,
        angle,
        length,
        number,
        name,
        pin_type,
    })
}

fn collect_graphics(
    node: &SExpr,
    primitives: &mut Vec<SymbolPrimitive>,
    pins: &mut Vec<SymbolPin>,
) {
    let Some(items) = node.as_list() else {
        return;
    };

    match head(node) {
        Some("rectangle") => {
            if let Some(primitive) = parse_rectangle(items) {
                primitives.push(primitive);
            }
            return;
        }
        Some("polyline") => {
            if let Some(primitive) = parse_polyline(items) {
                primitives.push(primitive);
            }
            return;
        }
        Some("circle") => {
            if let Some(primitive) = parse_circle(items) {
                primitives.push(primitive);
            }
            return;
        }
        Some("arc") => {
            if let Some(primitive) = parse_arc(items) {
                primitives.push(primitive);
            }
            return;
        }
        Some("pin") => {
            if let Some(pin) = parse_pin(items) {
                pins.push(pin);
            }
            return;
        }
        _ => {}
    }

    for child in items {
        if let SExpr::List(_) = child {
            collect_graphics(child, primitives, pins);
        }
    }
}

#[derive(Default, Clone)]
struct UnitContent {
    label: Option<String>,
    primitives: Vec<SymbolPrimitive>,
    pins: Vec<SymbolPin>,
}

struct RawSymbol {
    name: String,
    reference: Option<String>,
    footprint: Option<String>,
    units: BTreeMap<u32, UnitContent>,
    extends: Option<String>,
}

/// Find a `(property "Name" "Value" ...)` child and return the value.
fn find_property(items: &[SExpr], name: &str) -> Option<String> {
    items.iter().find_map(|node| {
        let list = node.as_list()?;
        if list.first()?.as_atom()? != "property" {
            return None;
        }
        if list.get(1)?.as_atom()? != name {
            return None;
        }
        let value = list.get(2)?.as_atom()?.trim().to_string();
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    })
}

/// KiCad sub-symbols are named `<Base>_<unit>_<bodyStyle>`. Returns
/// `(unit, body_style)`; unit 0 is shared by every unit, body style 0 by
/// every body style. Anything unparsable counts as shared.
fn parse_subname(subname: &str) -> (u32, u32) {
    let mut tokens = subname.rsplit('_');
    let style = tokens.next().and_then(|t| t.parse().ok());
    let unit = tokens.next().and_then(|t| t.parse().ok());
    match (unit, style) {
        (Some(unit), Some(style)) => (unit, style),
        _ => (0, 0),
    }
}

fn parse_symbol_raw(node: &SExpr) -> Option<RawSymbol> {
    let items = node.as_list()?;
    let name = items.get(1)?.as_atom()?.to_string();
    let extends = find_child(items, "extends")
        .and_then(|list| list.get(1))
        .and_then(|node| node.as_atom())
        .map(|value| value.to_string());
    let reference = find_property(items, "Reference");
    let footprint = find_property(items, "Footprint");

    let mut units: BTreeMap<u32, UnitContent> = BTreeMap::new();
    for child in items {
        match head(child) {
            Some("symbol") => {
                let subname = child
                    .as_list()
                    .and_then(|list| list.get(1))
                    .and_then(|node| node.as_atom())
                    .unwrap_or("");
                let (unit, style) = parse_subname(subname);
                // Body style 2 is the De Morgan alternate drawing of the same
                // unit. Merging it would draw both bodies and double every pin.
                if style > 1 {
                    continue;
                }
                let entry = units.entry(unit).or_default();
                if let Some(label) = child
                    .as_list()
                    .and_then(|list| find_child(list, "unit_name"))
                    .and_then(|list| list.get(1))
                    .and_then(|node| node.as_atom())
                    .filter(|name| !name.trim().is_empty())
                {
                    entry.label = Some(label.trim().to_string());
                }
                collect_graphics(child, &mut entry.primitives, &mut entry.pins);
            }
            Some("rectangle") | Some("polyline") | Some("circle") | Some("arc") | Some("pin") => {
                let entry = units.entry(0).or_default();
                collect_graphics(child, &mut entry.primitives, &mut entry.pins);
            }
            _ => {}
        }
    }

    Some(RawSymbol {
        name,
        reference,
        footprint,
        units,
        extends,
    })
}

fn resolve_reference(
    name: &str,
    by_name: &std::collections::HashMap<String, usize>,
    raws: &[RawSymbol],
    depth: usize,
) -> Option<String> {
    let &index = by_name.get(name)?;
    let raw = &raws[index];
    if let Some(reference) = &raw.reference {
        return Some(reference.clone());
    }
    if depth < 8 {
        if let Some(base) = &raw.extends {
            return resolve_reference(base, by_name, raws, depth + 1);
        }
    }
    None
}

fn resolve_footprint(
    name: &str,
    by_name: &std::collections::HashMap<String, usize>,
    raws: &[RawSymbol],
    depth: usize,
) -> Option<String> {
    let &index = by_name.get(name)?;
    let raw = &raws[index];
    if let Some(footprint) = &raw.footprint {
        return Some(footprint.clone());
    }
    if depth < 8 {
        if let Some(base) = &raw.extends {
            return resolve_footprint(base, by_name, raws, depth + 1);
        }
    }
    None
}

fn resolve_units(
    name: &str,
    by_name: &std::collections::HashMap<String, usize>,
    raws: &[RawSymbol],
    depth: usize,
) -> BTreeMap<u32, UnitContent> {
    let Some(&index) = by_name.get(name) else {
        return BTreeMap::new();
    };
    let raw = &raws[index];
    let has_content = raw
        .units
        .values()
        .any(|unit| !unit.primitives.is_empty() || !unit.pins.is_empty());
    if has_content {
        return raw.units.clone();
    }
    if depth < 8 {
        if let Some(base) = &raw.extends {
            return resolve_units(base, by_name, raws, depth + 1);
        }
    }
    BTreeMap::new()
}

/// Build self-contained unit views (each unit merged with the shared unit 0 content).
fn build_unit_views(units: &BTreeMap<u32, UnitContent>) -> Vec<SymbolUnit> {
    let common = units.get(&0);
    let real_units: Vec<u32> = units.keys().copied().filter(|unit| *unit > 0).collect();

    if real_units.is_empty() {
        if let Some(content) = common {
            if !content.primitives.is_empty() || !content.pins.is_empty() {
                return vec![SymbolUnit {
                    label: None,
                    unit: 1,
                    primitives: content.primitives.clone(),
                    pins: content.pins.clone(),
                }];
            }
        }
        return Vec::new();
    }

    real_units
        .into_iter()
        .map(|unit| {
            let mut primitives = common.map(|c| c.primitives.clone()).unwrap_or_default();
            let mut pins = common.map(|c| c.pins.clone()).unwrap_or_default();
            if let Some(content) = units.get(&unit) {
                primitives.extend(content.primitives.clone());
                pins.extend(content.pins.clone());
            }
            SymbolUnit {
                label: units.get(&unit).and_then(|c| c.label.clone()),
                unit,
                primitives,
                pins,
            }
        })
        .collect()
}

/// Parse a full `.kicad_sym` library and return the graphic of each top-level symbol.
/// Symbols that inherit geometry via `(extends "Base")` are resolved against their base,
/// and multi-unit symbols expose each unit through `units`.
pub fn parse_library(input: &str) -> Vec<SymbolGraphic> {
    let Some(root) = parse_sexpr(input) else {
        return Vec::new();
    };
    let Some(items) = root.as_list() else {
        return Vec::new();
    };

    let mut raws: Vec<RawSymbol> = Vec::new();
    for node in items {
        if head(node) == Some("symbol") {
            if let Some(raw) = parse_symbol_raw(node) {
                raws.push(raw);
            }
        }
    }

    let by_name: std::collections::HashMap<String, usize> = raws
        .iter()
        .enumerate()
        .map(|(index, raw)| (raw.name.clone(), index))
        .collect();

    let mut result = Vec::new();
    for raw in &raws {
        let units_map = resolve_units(&raw.name, &by_name, &raws, 0);
        let unit_views = build_unit_views(&units_map);
        let Some(first) = unit_views.first() else {
            continue;
        };
        let reference = raw
            .reference
            .clone()
            .or_else(|| resolve_reference(&raw.name, &by_name, &raws, 0));
        let footprint = raw
            .footprint
            .clone()
            .or_else(|| resolve_footprint(&raw.name, &by_name, &raws, 0));
        result.push(SymbolGraphic {
            name: raw.name.clone(),
            // Parsed straight out of a library, so the name is already the
            // symbol's own rather than a slugified id.
            symbol_name: Some(raw.name.clone()),
            reference,
            footprint,
            primitives: first.primitives.clone(),
            pins: first.pins.clone(),
            units: unit_views,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARY: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "NAND"
    (property "Reference" "U" (at 0 0 0))
    (property "Footprint" "Package_SO:SOIC-14" (at 0 0 0))
    (symbol "NAND_0_1" (rectangle (start -1 -1) (end 1 1)))
    (symbol "NAND_1_1"
      (pin input line (at -5 1 0) (length 2.54) (name "A" (effects)) (number "1" (effects)))
      (pin output line (at 5 0 180) (length 2.54) (name "~" (effects)) (number "3" (effects))))
    (symbol "NAND_1_2"
      (circle (center 0 0) (radius 2))
      (pin input inverted (at -5 1 0) (length 2.54) (name "A" (effects)) (number "1" (effects))))
    (symbol "NAND_2_1"
      (unit_name "Power")
      (pin power_in line (at 0 5 270) (length 2.54) (name "VCC" (effects)) (number "14" (effects)))))
  (symbol "NAND_Alt" (extends "NAND")
    (property "Footprint" "Package_DIP:DIP-14" (at 0 0 0))))"#;

    #[test]
    fn skips_the_de_morgan_body_and_keeps_unit_names() {
        let symbols = parse_library(LIBRARY);
        assert_eq!(symbols.len(), 2);
        let nand = &symbols[0];
        assert_eq!(nand.reference.as_deref(), Some("U"));
        assert_eq!(nand.units.len(), 2);

        // Unit 1: the shared rectangle plus its own two pins, and nothing
        // from the alternate body (no circle, no second pin 1).
        let first = &nand.units[0];
        assert_eq!(first.unit, 1);
        assert_eq!(first.label, None);
        assert_eq!(first.primitives.len(), 1);
        assert!(matches!(
            first.primitives[0],
            SymbolPrimitive::Rectangle { .. }
        ));
        let numbers: Vec<_> = first.pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["1", "3"]);
        assert_eq!(first.pins[1].name, None, "~ means no name");

        let power = &nand.units[1];
        assert_eq!(power.label.as_deref(), Some("Power"));
        assert_eq!(power.pins.last().unwrap().number, "14");
    }

    #[test]
    fn a_derived_symbol_inherits_the_drawing_but_keeps_its_own_footprint() {
        let symbols = parse_library(LIBRARY);
        let alt = &symbols[1];
        assert_eq!(alt.name, "NAND_Alt");
        assert_eq!(alt.reference.as_deref(), Some("U"));
        assert_eq!(alt.footprint.as_deref(), Some("Package_DIP:DIP-14"));
        assert_eq!(alt.units.len(), 2);
        assert_eq!(alt.pins.len(), 2);
    }

    #[test]
    fn reads_unit_and_body_style_from_the_sub_symbol_name() {
        assert_eq!(parse_subname("Q_Dual_NMOS_2_1"), (2, 1));
        assert_eq!(parse_subname("74LS00_1_2"), (1, 2));
        assert_eq!(parse_subname("R_0_1"), (0, 1));
        assert_eq!(parse_subname("odd"), (0, 0));
    }

    /// Every symbol of a real KiCad install. A pin number drawn twice at the
    /// same place in one unit is a second body merged in, which is what the
    /// De Morgan alternate used to do (KiCad's own data does repeat a few
    /// numbers, but always at a different place).
    /// Run with `KICAD_SYMBOL_DIR=…/SharedSupport/symbols cargo test -- --ignored`.
    #[test]
    #[ignore = "needs a KiCad install"]
    fn no_unit_of_a_kicad_install_draws_a_pin_twice() {
        let dir = std::env::var("KICAD_SYMBOL_DIR").unwrap_or_else(|_| {
            "/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols".into()
        });
        let mut symbols = 0;
        let mut doubled = Vec::new();
        for entry in std::fs::read_dir(&dir)
            .expect("KiCad symbol directory")
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("kicad_sym") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for symbol in parse_library(&source) {
                symbols += 1;
                for unit in &symbol.units {
                    let mut seen = std::collections::HashSet::new();
                    for pin in &unit.pins {
                        let key = (pin.number.clone(), pin.x.to_bits(), pin.y.to_bits());
                        if !seen.insert(key) {
                            doubled
                                .push(format!("{}:{} pin {}", symbol.name, unit.unit, pin.number));
                        }
                    }
                }
            }
        }
        assert!(symbols > 20_000, "only {symbols} symbols read from {dir}");
        assert!(
            doubled.is_empty(),
            "{} doubled pins, e.g. {:?}",
            doubled.len(),
            &doubled[..doubled.len().min(5)]
        );
    }
}
