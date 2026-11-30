//! Project-local symbol geometry resolved from the saved library.
use crate::kicad_symbol::{SymbolGraphic, SymbolPin, SymbolPrimitive, SymbolUnit};
use crate::AppState;
use core_rs::*;
use std::collections::HashMap;

/// Symbol geometry loaded from component files in the library.
pub(super) fn project_symbol_graphics(
    state: &AppState,
    project: &Project,
) -> HashMap<String, SymbolGraphic> {
    let mut graphics = HashMap::new();
    // Collect unique component IDs from symbol_refs. The flat `schematic.components`
    // list only ever holds the top module's parts (or, for legacy projects, is the
    // sole source before migration); a part added inside a non-top module lives
    // only in that module's own `components`, so it has to be scanned too — miss
    // it here and the sheet can't find its graphic and draws it unresolved, name
    // only, no symbol.
    let module_components = project
        .schematic
        .modules
        .values()
        .flat_map(|module| module.components.iter());
    for component in project.schematic.components.iter().chain(module_components) {
        let Some(symbol_ref) = component.symbol_ref.as_deref() else {
            continue;
        };
        let id = match symbol_ref.split('#').next() {
            Some(id) if !id.is_empty() => id,
            _ => continue,
        };
        if graphics.contains_key(id) {
            continue;
        }

        let Some(record) = crate::project_archive::component_record(project, &state.paths.root, id)
        else {
            continue;
        };

        // Deserialise only the fields we need from the component-v1 JSON format,
        // which differs slightly from our internal SymbolGraphic / SymbolUnit structs.
        #[derive(serde::Deserialize)]
        struct RawPin {
            #[serde(default, alias = "type")]
            pin_type: Option<String>,
            number: String,
            name: Option<String>,
            x: f64,
            y: f64,
            angle: f64,
            length: f64,
        }

        #[derive(serde::Deserialize)]
        struct RawUnit {
            name: Option<String>,
            #[serde(default)]
            unit: Option<u32>,
            #[serde(default)]
            label: Option<String>,
            primitives: Vec<SymbolPrimitive>,
            pins: Vec<SymbolPin>,
        }

        #[derive(serde::Deserialize)]
        struct RawSymbol {
            /// The symbol's own name in its source library.
            name: Option<String>,
            /// "Library:Name" for anything the symbol importer wrote.
            source: Option<String>,
            designator_prefix: Option<String>,
            #[serde(default)]
            primitives: Vec<SymbolPrimitive>,
            #[serde(default)]
            pins: Vec<RawPin>,
            #[serde(default)]
            units: Vec<RawUnit>,
        }

        #[derive(serde::Deserialize)]
        struct RawFootprint {
            name: Option<String>,
        }

        #[derive(serde::Deserialize)]
        struct RawComponent {
            symbol: Option<RawSymbol>,
            footprint: Option<RawFootprint>,
        }

        let Ok(comp_data) = serde_json::from_value::<RawComponent>(record) else {
            continue;
        };
        let Some(sym) = comp_data.symbol else {
            continue;
        };

        // Keep the whole-symbol pins even when the component also splits into
        // units. A `symbol_ref` only names a unit when it carries a `#n` suffix
        // (`select_unit`); without one the sheet draws the whole symbol and
        // reads these. Blanking them here — as this used to when units existed —
        // left every multi-unit part, which is most of the library, drawn as a
        // pinless placeholder with nothing to wire.
        let pins: Vec<SymbolPin> = sym
            .pins
            .into_iter()
            .map(|rp| SymbolPin {
                number: rp.number,
                name: rp.name,
                x: rp.x,
                y: rp.y,
                angle: rp.angle,
                length: rp.length,
                pin_type: rp.pin_type,
            })
            .collect();

        let units: Vec<SymbolUnit> = sym
            .units
            .into_iter()
            .enumerate()
            .map(|(idx, ru)| SymbolUnit {
                unit: ru
                    .unit
                    .or_else(|| ru.name.as_deref().and_then(|n| n.parse::<u32>().ok()))
                    .unwrap_or(idx as u32 + 1),
                label: ru.label,
                primitives: ru.primitives,
                pins: ru.pins,
            })
            .collect();

        let all_pins_empty = pins.is_empty() && units.iter().all(|u| u.pins.is_empty());
        if all_pins_empty {
            continue;
        }

        let footprint = comp_data.footprint.and_then(|f| f.name);

        // Prefer the symbol's own name; fall back to the tail of "Library:Name"
        // for library entries written before the importer recorded a name.
        let symbol_name = sym
            .name
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                sym.source
                    .as_deref()
                    .and_then(|source| source.split_once(':'))
                    .map(|(_, name)| name.to_string())
            });

        graphics.insert(
            id.to_string(),
            SymbolGraphic {
                name: id.to_string(),
                symbol_name,
                reference: sym.designator_prefix,
                footprint,
                primitives: sym.primitives,
                pins,
                units,
            },
        );
    }

    graphics
}
