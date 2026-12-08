//! Transactional, geometry-aware hierarchy extraction. All work is on a clone;
//! only a candidate with identical physical-pin nets and board geometry is usable.
use super::connectivity::*;
use crate::kicad_symbol::SymbolGraphic;
use crate::sheet::connectivity::resolved_wire_names;
use crate::sheet::{build_module_hierarchy_sheet, build_module_sheet, migrate, SCHEMATIC_WIDTH};
use core_rs::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Serialize)]
pub(super) struct ExtractionPreview {
    #[serde(flatten)]
    pub structure: ModuleExtractionPreview,
    pub source_fingerprint: String,
    pub moved_wires: usize,
    pub split_wires: usize,
    pub moved_labels: usize,
    pub remapped_board_parts: usize,
    pub verified_pin_nets: usize,
    pub connectivity_preserved: bool,
    pub board_geometry_preserved: bool,
}

pub(super) fn fingerprint(
    project: &Project,
    request: &ModuleExtractionRequest,
    graphics: &HashMap<String, SymbolGraphic>,
) -> String {
    let mut request = request.clone();
    request.expected_fingerprint = None;
    let graphics: BTreeMap<_, _> = graphics.iter().collect();
    // Bump the planner version if candidate construction changes: an old
    // server's preview must not authorize a differently constructed migration.
    let bytes = serde_json::to_vec(&("module-extraction-v1", project, request, graphics))
        .expect("serializable extraction source");
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone)]
struct Anchor {
    point: WirePoint,
    child: bool,
}
fn distance(a: WirePoint, b: WirePoint) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}
fn owner(point: WirePoint, anchors: &[Anchor]) -> bool {
    anchors
        .iter()
        .min_by(|a, b| distance(point, a.point).total_cmp(&distance(point, b.point)))
        .is_some_and(|a| a.child)
}
fn lerp(a: WirePoint, b: WirePoint, t: f64) -> WirePoint {
    WirePoint {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}

/// Divide a polyline only at ownership transitions. Original bends remain;
/// no wire length is lost, copied, or routed through new space. Ownership is a
/// Voronoi partition of this net's resolved anchors, never a nearby other net.
fn partition_wire(wire: &SchematicWire, anchors: &[Anchor]) -> Vec<(bool, Vec<WirePoint>)> {
    let mut result: Vec<(bool, Vec<WirePoint>)> = Vec::new();
    for pair in wire.points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mut cuts = vec![0.0, 1.0];
        for left in anchors.iter().filter(|a| a.child) {
            for right in anchors.iter().filter(|a| !a.child) {
                let start = distance(a, left.point) - distance(a, right.point);
                let end = distance(b, left.point) - distance(b, right.point);
                if (start - end).abs() > 1e-9 {
                    let t = start / (start - end);
                    if t > 1e-8 && t < 1.0 - 1e-8 {
                        cuts.push(t);
                    }
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
        let mut runs: Vec<(bool, f64, f64)> = Vec::new();
        for range in cuts.windows(2) {
            let side = owner(lerp(a, b, (range[0] + range[1]) / 2.0), anchors);
            if let Some(last) = runs.last_mut().filter(|last| last.0 == side) {
                last.2 = range[1];
            } else {
                runs.push((side, range[0], range[1]));
            }
        }
        for (side, start, end) in runs {
            let (p, q) = (lerp(a, b, start), lerp(a, b, end));
            if let Some(last) = result.last_mut().filter(|last| last.0 == side) {
                last.1.push(q);
            } else {
                result.push((side, vec![p, q]));
            }
        }
    }
    if result.len() == 1 {
        // Avoid even a floating-point round trip on an unchanged polyline.
        result[0].1 = wire.points.clone();
    }
    result
}

fn add_label(layout: &mut SchematicLayout, net: &str, point: WirePoint) {
    if layout
        .labels
        .iter()
        .any(|(key, p)| free_label_name(key) == Some(net) && distance(*p, point) < 1e-12)
    {
        return;
    }
    let key = next_free_label_key(&layout.labels, net);
    layout.labels.insert(key, point);
}

fn path_remap(
    project: &Project,
    request: &ModuleExtractionRequest,
) -> Result<BTreeMap<String, String>, String> {
    expand_components(&project.schematic)
        .components
        .into_iter()
        .filter(|c| {
            c.definition_module_id == request.parent_module_id
                && request.component_ids.contains(&c.component_id)
        })
        .map(|c| {
            let mut ids = c.component_path.instance_ids().to_vec();
            ids.push(request.instance_id.clone());
            let next =
                ComponentInstancePath::new(ids, c.component_id).map_err(|e| e.to_string())?;
            Ok((c.component_path.to_string(), next.to_string()))
        })
        .collect()
}

fn pin_nets(project: &Project, remap: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    crate::common::footprint::resolve_schematic_pin_nets(project)
        .into_iter()
        .map(|(pin, net)| {
            let (path, pin_number) = pin.rsplit_once(':').expect("resolved physical pin");
            (
                format!(
                    "{}:{pin_number}",
                    remap.get(path).map(String::as_str).unwrap_or(path)
                ),
                net,
            )
        })
        .collect()
}

pub(super) fn prepare(
    source: &Project,
    request: &ModuleExtractionRequest,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Result<(Project, ExtractionPreview), String> {
    let source_fingerprint = fingerprint(source, request, graphics);
    let mut baseline = source.clone();
    baseline.schematic.synchronize_top_module_from_legacy_view();
    if let Some(parent) = baseline.schematic.modules.get(&request.parent_module_id) {
        if parent.layout.wires.is_empty()
            && parent.layout.labels.is_empty()
            && parent.layout.label_nets.is_empty()
            && parent.layout.routes.is_empty()
            && parent.layout.wire_links.is_empty()
        {
            // Logical-only designs retain the existing extraction behavior. No
            // authored drawing is replaced by inferred symbol geometry.
            let structure = core_rs::preview_module_extraction(&baseline, request)
                .map_err(|e| e.to_string())?;
            let candidate =
                core_rs::extraction::module_extraction_structure_candidate(&baseline, request)
                    .map_err(|e| e.to_string())?;
            return finish_candidate(
                &baseline,
                candidate,
                request,
                structure,
                source_fingerprint,
                0,
                0,
                0,
            );
        }
    }
    migrate::freeze_wires(&mut baseline, graphics);
    // Never bless a pre-existing discrepancy by silently recalculating it.
    let before_nets = pin_nets(&baseline, &BTreeMap::new());
    refresh_geometric_nets(&mut baseline, graphics);
    if before_nets != pin_nets(&baseline, &BTreeMap::new()) {
        return Err("Extraction requires the saved netlist to agree with the drawn connections; review schematic connectivity first".into());
    }
    let mut structure =
        core_rs::extraction::preview_module_extraction_structure(&baseline, request)
            .map_err(|e| e.to_string())?;
    if request
        .port_types
        .keys()
        .any(|net| !structure.boundary_nets.iter().any(|b| &b.name == net))
    {
        return Err("Port types must name an extracted boundary net".into());
    }
    for boundary in &mut structure.boundary_nets {
        boundary.port.name = boundary.name.clone();
    }
    let parent = &baseline.schematic.modules[&request.parent_module_id];
    let sheet = build_module_sheet(&baseline, &request.parent_module_id, graphics)
        .ok_or("Cannot resolve parent sheet")?;
    let hierarchy = build_module_hierarchy_sheet(
        &baseline,
        &request.parent_module_id,
        graphics,
        SCHEMATIC_WIDTH,
    );
    let points = connectivity_points(&sheet.pins, hierarchy.as_ref());
    let previous = connectivity_nets(parent);
    let labels = placed_labels(&sheet, &parent.layout);
    let names = resolved_wire_names(&points, &parent.layout.wires, &labels, &previous);
    let selected: BTreeSet<_> = request.component_ids.iter().map(String::as_str).collect();
    let mut anchors: HashMap<String, Vec<Anchor>> = HashMap::new();
    for net in &previous {
        for token in &net.pins {
            for pin in points.iter().filter(|p| p.token == *token) {
                anchors.entry(net.name.clone()).or_default().push(Anchor {
                    point: WirePoint { x: pin.x, y: pin.y },
                    child: token
                        .split_once(':')
                        .is_some_and(|(id, _)| selected.contains(id)),
                });
            }
        }
    }
    let mut candidate =
        core_rs::extraction::module_extraction_structure_candidate(&baseline, request)
            .map_err(|e| e.to_string())?;
    let mut parent_layout = candidate.schematic.modules[&request.parent_module_id]
        .layout
        .clone();
    let mut child_layout = candidate.schematic.modules[&request.module_id]
        .layout
        .clone();
    child_layout.page = parent.layout.page.clone();
    parent_layout.wires.clear();
    parent_layout.labels.clear();
    parent_layout.label_mirrors.clear();
    parent_layout.routes.clear();
    parent_layout.wire_links.clear();
    parent_layout.label_nets.clear();
    child_layout.routes.clear();
    let mut moved_wires = 0;
    let mut split_wires = 0;
    let mut moved_labels = 0;
    let mut used_ids: BTreeSet<String> = parent.layout.wires.iter().map(|w| w.id.clone()).collect();
    for (wire, net) in parent.layout.wires.iter().zip(&names) {
        let chunks = partition_wire(wire, anchors.get(net).map(Vec::as_slice).unwrap_or(&[]));
        if chunks.is_empty() {
            return Err(format!("Cannot migrate malformed wire {}", wire.id));
        }
        if chunks.len() > 1 {
            split_wires += 1;
        }
        if chunks.iter().all(|c| c.0) {
            moved_wires += 1;
        }
        let count = chunks.len();
        for (index, (child, points)) in chunks.into_iter().enumerate() {
            let layout = if child {
                &mut child_layout
            } else {
                &mut parent_layout
            };
            if index > 0 {
                add_label(layout, net, points[0]);
            }
            if index + 1 < count {
                add_label(layout, net, *points.last().unwrap());
            }
            let mut id = wire.id.clone();
            if index > 0 {
                id = format!("{}-extract-{index}", wire.id);
                while !used_ids.insert(id.clone()) {
                    id.push('_');
                }
            }
            layout.wires.push(SchematicWire { id, points });
        }
    }
    for (key, point) in &parent.layout.labels {
        let child = if let Some(net) = free_label_name(key) {
            owner(*point, anchors.get(net).map(Vec::as_slice).unwrap_or(&[]))
        } else if key.starts_with("label:") {
            selected.iter().any(|id| key.contains(&format!(":{id}:")))
        } else {
            false
        };
        let layout = if child {
            moved_labels += 1;
            &mut child_layout
        } else {
            &mut parent_layout
        };
        // Generated continuation labels must not overwrite original identities.
        if layout.labels.contains_key(key) {
            let generated = layout.labels.remove(key).unwrap();
            let net = free_label_name(key).ok_or("Conflicting label identity")?;
            layout.labels.insert(key.clone(), *point);
            add_label(layout, net, generated);
        } else {
            layout.labels.insert(key.clone(), *point);
        }
        if parent.layout.label_mirrors.contains(key) {
            layout.label_mirrors.insert(key.clone());
        }
    }
    candidate
        .schematic
        .modules
        .get_mut(&request.parent_module_id)
        .unwrap()
        .layout = parent_layout;
    candidate
        .schematic
        .modules
        .get_mut(&request.module_id)
        .unwrap()
        .layout = child_layout;
    // Keep net names verbatim at the new terminals; sanitized port IDs are only identities.
    for boundary in &structure.boundary_nets {
        candidate
            .schematic
            .modules
            .get_mut(&request.module_id)
            .unwrap()
            .ports
            .iter_mut()
            .find(|p| p.id == boundary.port.id)
            .unwrap()
            .name = boundary.name.clone();
    }
    connect_boundaries(&mut candidate, request, &structure, graphics)?;
    candidate.schematic.synchronize_legacy_view_from_top();
    refresh_geometric_nets(&mut candidate, graphics);
    let old_errors: BTreeSet<_> = run_hierarchy_validation(&baseline.schematic)
        .issues
        .into_iter()
        .filter(|i| matches!(i.severity, ValidationSeverity::Error))
        .map(|i| (i.code, i.message))
        .collect();
    for issue in run_hierarchy_validation(&candidate.schematic).issues {
        if matches!(issue.severity, ValidationSeverity::Error)
            && !old_errors.contains(&(issue.code.clone(), issue.message.clone()))
        {
            return Err(format!(
                "Extraction rejected: {}: {}",
                issue.code, issue.message
            ));
        }
    }

    finish_candidate(
        &baseline,
        candidate,
        request,
        structure,
        source_fingerprint,
        moved_wires,
        split_wires,
        moved_labels,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_candidate(
    baseline: &Project,
    mut candidate: Project,
    request: &ModuleExtractionRequest,
    structure: ModuleExtractionPreview,
    source_fingerprint: String,
    moved_wires: usize,
    split_wires: usize,
    moved_labels: usize,
) -> Result<(Project, ExtractionPreview), String> {
    let remap = path_remap(baseline, request)?;
    let expected = pin_nets(baseline, &remap);
    let actual = pin_nets(&candidate, &BTreeMap::new());
    if expected != actual {
        let changed: Vec<_> = expected
            .keys()
            .chain(actual.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|pin| expected.get(*pin) != actual.get(*pin))
            .take(8)
            .collect();
        return Err(format!(
            "Extraction rejected: physical pin connectivity changed at {changed:?}"
        ));
    }
    let mut remapped_board_parts = 0;
    for part in &mut candidate.board.parts {
        let old = board_part_component_path(part)
            .map_err(|e| e.to_string())?
            .to_string();
        if let Some(next) = remap.get(&old) {
            part.component_path =
                Some(ComponentInstancePath::parse(next).map_err(|e| e.to_string())?);
            remapped_board_parts += 1;
        }
    }
    let masks = std::mem::take(&mut candidate.board.part_soldermask_expansions);
    candidate.board.part_soldermask_expansions = masks
        .into_iter()
        .map(|(key, value)| (remap.get(&key).cloned().unwrap_or(key), value))
        .collect();
    // Existing bounded territories cannot be silently reinterpreted as a new
    // placement plan. Support unbounded boards now and report bounded ones explicitly.
    if !baseline.board.territories.is_empty() {
        return Err("Extraction of a board with saved placement territories requires an explicit territory migration".into());
    }
    let mut physical = candidate.board.clone();
    for (part, old) in physical.parts.iter_mut().zip(&baseline.board.parts) {
        part.component_path = old.component_path.clone();
    }
    physical.part_soldermask_expansions = baseline.board.part_soldermask_expansions.clone();
    if serde_json::to_value(physical).unwrap() != serde_json::to_value(&baseline.board).unwrap() {
        return Err("Extraction rejected: board geometry or manufacturing settings changed".into());
    }
    let preview = ExtractionPreview {
        structure,
        source_fingerprint,
        moved_wires,
        split_wires,
        moved_labels,
        remapped_board_parts,
        verified_pin_nets: expected.len(),
        connectivity_preserved: true,
        board_geometry_preserved: true,
    };
    Ok((candidate, preview))
}

fn connect_boundaries(
    project: &mut Project,
    request: &ModuleExtractionRequest,
    preview: &ModuleExtractionPreview,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Result<(), String> {
    // Put new interface geometry in a free margin, away from retained symbols,
    // wires and labels. Each terminal has a visible lead and a named continuation;
    // the hierarchy endpoints, not equal names across pages, connect the sheets.
    let parent = &project.schematic.modules[&request.parent_module_id];
    let max_x = parent
        .layout
        .wires
        .iter()
        .flat_map(|w| w.points.iter())
        .map(|p| p.x)
        .chain(parent.layout.labels.values().map(|p| p.x))
        .chain(
            parent
                .layout
                .instances
                .values()
                .map(|p| p.x + p.width.max(180.0)),
        )
        .chain(parent.layout.components.values().map(|p| p.x + 400.0))
        .fold(0.0, f64::max);
    let x = ((max_x + 200.0) / 20.0).ceil() * 20.0;
    project
        .schematic
        .modules
        .get_mut(&request.parent_module_id)
        .unwrap()
        .layout
        .instances
        .get_mut(&request.instance_id)
        .unwrap()
        .x = x;
    project
        .schematic
        .modules
        .get_mut(&request.parent_module_id)
        .unwrap()
        .layout
        .instances
        .get_mut(&request.instance_id)
        .unwrap()
        .y = 140.0;
    let child = &project.schematic.modules[&request.module_id];
    let child_max = child
        .layout
        .wires
        .iter()
        .flat_map(|w| w.points.iter())
        .map(|p| p.x)
        .chain(child.layout.labels.values().map(|p| p.x))
        .chain(child.layout.components.values().map(|p| p.x + 400.0))
        .fold(0.0, f64::max);
    for (index, boundary) in preview.boundary_nets.iter().enumerate() {
        project
            .schematic
            .modules
            .get_mut(&request.module_id)
            .unwrap()
            .layout
            .labels
            .insert(
                format!("module-port:{}", boundary.port.id),
                WirePoint {
                    x: ((child_max + 200.0) / 20.0).ceil() * 20.0,
                    y: 140.0 + index as f64 * 40.0,
                },
            );
    }
    project.schematic.synchronize_legacy_view_from_top();
    for (module_id, is_child) in [
        (&request.parent_module_id, false),
        (&request.module_id, true),
    ] {
        let hierarchy = build_module_hierarchy_sheet(project, module_id, graphics, SCHEMATIC_WIDTH)
            .ok_or("Cannot resolve extracted interface")?;
        for boundary in &preview.boundary_nets {
            let (x, y) = if is_child {
                let port = hierarchy
                    .terminals
                    .iter()
                    .find(|p| p.port.id == boundary.port.id)
                    .ok_or("Missing child terminal")?;
                (port.x, port.y)
            } else {
                let port = hierarchy
                    .instances
                    .iter()
                    .find(|i| i.id == request.instance_id)
                    .and_then(|i| i.ports.iter().find(|p| p.port.id == boundary.port.id))
                    .ok_or("Missing parent port")?;
                (port.x, port.y)
            };
            let layout = &mut project.schematic.modules.get_mut(module_id).unwrap().layout;
            let end = WirePoint { x: x - 40.0, y };
            let mut id = format!("extract-{}-{}", request.instance_id, boundary.port.id);
            while layout.wires.iter().any(|w| w.id == id) {
                id.push('_');
            }
            layout.wires.push(SchematicWire {
                id,
                points: vec![WirePoint { x, y }, end],
            });
            add_label(layout, &boundary.name, end);
            // Ensure each separated island reaches its new port. Only boundary
            // nets acquire continuations; wholly internal drawing stays intact.
            let sheet = build_module_sheet(project, module_id, graphics)
                .ok_or("Cannot resolve extracted pins")?;
            let hierarchy =
                build_module_hierarchy_sheet(project, module_id, graphics, SCHEMATIC_WIDTH);
            let module = &project.schematic.modules[module_id];
            let anchors = connectivity_points(&sheet.pins, hierarchy.as_ref());
            let net = module
                .nets
                .iter()
                .find(|n| n.name == boundary.name)
                .ok_or("Missing boundary net")?;
            let tokens: BTreeSet<_> = net.endpoints.iter().map(endpoint_geometry_token).collect();
            let labels = placed_labels(&sheet, &module.layout);
            let groups =
                crate::sheet::connectivity::derive_nets(&anchors, &module.layout.wires, &labels);
            let mut additions = Vec::new();
            for group in groups {
                if group.pins.iter().any(|p| tokens.contains(p)) && group.name != boundary.name {
                    if let Some(anchor) = anchors
                        .iter()
                        .find(|a| group.pins.contains(&a.token) && tokens.contains(&a.token))
                    {
                        additions.push(WirePoint {
                            x: anchor.x,
                            y: anchor.y,
                        });
                    }
                }
            }
            for point in additions {
                add_label(
                    &mut project.schematic.modules.get_mut(module_id).unwrap().layout,
                    &boundary.name,
                    point,
                );
            }
        }
        // New interface margins must remain on the paper. This only extends
        // the drawing to contain the added terminals, not to hide complexity.
        let module = project.schematic.modules.get_mut(module_id).unwrap();
        let right = module
            .layout
            .labels
            .values()
            .map(|p| p.x + 160.0)
            .chain(
                module
                    .layout
                    .instances
                    .values()
                    .map(|p| p.x + p.width.max(180.0) + 80.0),
            )
            .fold(0.0, f64::max);
        let bottom = module
            .layout
            .labels
            .values()
            .map(|p| p.y + 100.0)
            .chain(module.layout.instances.values().map(|p| {
                p.y + p
                    .height
                    .max((preview.boundary_nets.len() + 2) as f64 * 20.0)
                    + 100.0
            }))
            .fold(0.0, f64::max);
        if let Some(page) = &mut module.layout.page {
            let (w, h) = (right * 2.54 / 20.0, bottom * 2.54 / 20.0);
            if w > page.width_mm || h > page.height_mm {
                page.name = "Custom".into();
                page.width_mm = page.width_mm.max(w.ceil());
                page.height_mm = page.height_mm.max(h.ceil());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "extraction_tests.rs"]
mod tests;
