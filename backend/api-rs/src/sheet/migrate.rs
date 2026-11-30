//! Turning the lines the sheet draws into lines the project holds.
//!
//! The editor is moving from "wires are derived from the netlist" to "wires are
//! the drawing, and the netlist is derived from them". That inversion needs the
//! geometry to exist before anything can be derived from it, and existing
//! projects have none: they hold `layout.wire_links`, the pairs of endpoints the
//! operator joined, with the shape left to the router.
//!
//! So the shape is frozen. Whatever the router draws for a project today becomes
//! that project's stored wires, once, and the drawing does not move by a pixel.
//! Afterwards the stored geometry is what is drawn and what is read. The old
//! fields are cleared in the same write, so no normal request can fall back to
//! endpoint pairs or route preferences after migration.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use core_rs::{Project, SchematicLayout, SchematicWire, WirePoint};

use super::{
    build_module_hierarchy_sheet, build_module_sheet, build_sheet, SheetLabel, SCHEMATIC_WIDTH,
};
use crate::kicad_symbol::SymbolGraphic;

/// Freeze the routed lines of a project and of every module in it.
///
/// Only fills a layout whose `wires` is empty: a sheet that already holds its
/// geometry is past this migration, and re-freezing it would overwrite what the
/// operator has since drawn with what the router would have guessed.
///
/// Returns whether anything was frozen, so the caller can decide to persist.
pub fn freeze_wires(project: &mut Project, graphics: &HashMap<String, SymbolGraphic>) -> bool {
    let mut changed = false;

    let top_sheet = build_sheet(project, graphics);
    if project.schematic.layout.wires.is_empty() {
        let frozen = wires_of(&top_sheet.wires);
        if !frozen.is_empty() {
            project.schematic.layout.wires = frozen;
            changed = true;
        }
    }
    changed |= materialize_label_stubs(&mut project.schematic.layout, &top_sheet.labels);

    let top_module_id = project.schematic.top_module_id.clone();
    let module_ids: Vec<String> = project
        .schematic
        .modules
        .iter()
        // The flat view above is the canonical top-module layout. It is copied
        // into the top module once at the end, so processing it twice would
        // duplicate every old label stub we turn into a real polyline.
        .filter(|(id, module)| {
            *id != &top_module_id
                && (module.layout.wires.is_empty() || !module.layout.label_nets.is_empty())
        })
        .map(|(id, _)| id.clone())
        .collect();

    for module_id in module_ids {
        let Some(sheet) = build_module_sheet(project, &module_id, graphics) else {
            continue;
        };
        let hierarchy =
            build_module_hierarchy_sheet(project, &module_id, graphics, SCHEMATIC_WIDTH);
        if let Some(module) = project.schematic.modules.get_mut(&module_id) {
            if module.layout.wires.is_empty() {
                let mut frozen = wires_of(&sheet.wires);
                if let Some(hierarchy) = hierarchy {
                    frozen.extend(hierarchy_wires_of(&hierarchy.routes));
                }
                if !frozen.is_empty() {
                    module.layout.wires = frozen;
                    changed = true;
                }
            }
            changed |= materialize_label_stubs(&mut module.layout, &sheet.labels);
        }
    }

    // `routes` and `wire_links` are a single legacy representation: leaving
    // either behind after their geometry was frozen would let a stale client
    // reintroduce a second source of wiring truth. Clear every layout in this
    // one migration write, including a sheet that already happened to have
    // authored wires alongside old display data.
    changed |= retire_legacy_routes(&mut project.schematic.layout);
    for module in project.schematic.modules.values_mut() {
        changed |= retire_legacy_routes(&mut module.layout);
    }

    // The flat top-level projection is still used by a few older endpoints.
    // It is now the frozen, cleaned layout; propagate that into its canonical
    // top module before a caller immediately builds a module sheet from it.
    if changed {
        project.schematic.synchronize_top_module_from_legacy_view();
    }

    changed
}

/// Turn the old `label_nets` presentation shortcut into normal drawing
/// objects. Its stub had always looked like a wire but was only recomputed by
/// the sheet renderer, which made it impossible to select or remove. Preserve
/// exactly the path the user saw, then make it an authored wire ending at an
/// ordinary named label. From this point Delete, move, ERC and connectivity all
/// use the same geometry as every other label-to-pin connection.
fn materialize_label_stubs(layout: &mut SchematicLayout, sheet_labels: &[SheetLabel]) -> bool {
    if layout.label_nets.is_empty() {
        return false;
    }

    let legacy_nets = std::mem::take(&mut layout.label_nets);
    let legacy_keys: BTreeSet<String> = layout
        .labels
        .keys()
        .filter(|key| {
            key.strip_prefix("label:").is_some_and(|rest| {
                legacy_nets
                    .iter()
                    .any(|net| rest.starts_with(&format!("{net}:")))
            })
        })
        .cloned()
        .collect();

    let mut label_index = 0usize;
    let existing_free_labels: BTreeSet<(String, u64, u64)> = layout
        .labels
        .iter()
        .filter_map(|(key, point)| {
            free_label_name(key).map(|net| (net.to_string(), point.x.to_bits(), point.y.to_bits()))
        })
        .collect();
    let mut known_free_labels = existing_free_labels;
    let mut wire_ids: BTreeSet<String> = layout.wires.iter().map(|wire| wire.id.clone()).collect();

    for label in sheet_labels
        .iter()
        .filter(|label| legacy_nets.contains(&label.net))
    {
        let at = WirePoint {
            x: label.x,
            y: label.y,
        };
        let signature = (label.net.clone(), at.x.to_bits(), at.y.to_bits());
        if !known_free_labels.contains(&signature) {
            let key = next_free_label_key(&layout.labels, &label.net, &mut label_index);
            layout.labels.insert(key, at);
            known_free_labels.insert(signature);
        }

        if label.points.len() >= 2 {
            let wire_id = next_stub_wire_id(&mut wire_ids, &label.key);
            layout.wires.push(SchematicWire {
                id: wire_id,
                points: label
                    .points
                    .iter()
                    .map(|point| WirePoint {
                        x: point.x,
                        y: point.y,
                    })
                    .collect(),
            });
        }
    }

    for key in legacy_keys {
        layout.labels.remove(&key);
    }
    true
}

fn free_label_name(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("netlabel:")?;
    let (index, name) = rest.split_once(':')?;
    (!index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()) && !name.is_empty())
        .then_some(name)
}

fn next_free_label_key(
    labels: &BTreeMap<String, WirePoint>,
    net: &str,
    next_index: &mut usize,
) -> String {
    loop {
        let key = format!("netlabel:{}:{net}", *next_index);
        *next_index += 1;
        if !labels.contains_key(&key) {
            return key;
        }
    }
}

fn next_stub_wire_id(wire_ids: &mut BTreeSet<String>, label_key: &str) -> String {
    let stem = format!("legacy-label:{label_key}");
    if wire_ids.insert(stem.clone()) {
        return stem;
    }
    let mut index = 2usize;
    loop {
        let candidate = format!("{stem}:{index}");
        if wire_ids.insert(candidate.clone()) {
            return candidate;
        }
        index += 1;
    }
}

fn retire_legacy_routes(layout: &mut SchematicLayout) -> bool {
    if layout.routes.is_empty() && layout.wire_links.is_empty() {
        return false;
    }
    layout.routes.clear();
    layout.wire_links.clear();
    true
}

/// Hierarchy routes previously came from `wire_links` and were drawn as one
/// horizontal-vertical-horizontal run. Freeze exactly that shape alongside the
/// flat routed lines, so the first geometric edit converts *all* visible wires
/// on the sheet rather than making terminal lines a special legacy island.
fn hierarchy_wires_of(routes: &[super::hierarchy::HierarchyRouteDto]) -> Vec<SchematicWire> {
    routes
        .iter()
        .map(|route| {
            let mid = (route.x1 + route.x2) / 2.0;
            SchematicWire {
                id: route.key.clone(),
                points: vec![
                    WirePoint {
                        x: route.x1,
                        y: route.y1,
                    },
                    WirePoint {
                        x: mid,
                        y: route.y1,
                    },
                    WirePoint {
                        x: mid,
                        y: route.y2,
                    },
                    WirePoint {
                        x: route.x2,
                        y: route.y2,
                    },
                ],
            }
        })
        .collect()
}

/// The routed polylines, as stored wires.
///
/// The id is the legacy route key.  It makes the first `remove_schematic_wire`
/// operation able to name the exact visible line that was frozen; every wire
/// drawn afterwards gets its own id that nothing recomputes.
fn wires_of(routed: &[super::router::RoutedWire]) -> Vec<SchematicWire> {
    routed
        .iter()
        .filter(|wire| wire.points.len() >= 2)
        .map(|wire| SchematicWire {
            id: wire.key.clone(),
            points: wire
                .points
                .iter()
                .map(|point| WirePoint {
                    x: point.x,
                    y: point.y,
                })
                .collect(),
        })
        .collect()
}
