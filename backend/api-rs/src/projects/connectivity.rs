//! Geometric schematic connectivity and placement-following wire/label updates.
use crate::kicad_symbol::SymbolGraphic;
use crate::sheet::{
    build_module_hierarchy_sheet, build_module_sheet,
    connectivity::{persisted_nets, PlacedLabel},
    router::Point,
    SCHEMATIC_WIDTH,
};
use crate::AppState;
use core_rs::*;
use std::collections::{BTreeMap, HashMap};

use super::symbols::project_symbol_graphics;

/// Rebuild module pin nets once the module owns drawn wire geometry.
///
/// Legacy endpoint-pair data is frozen before this runs, so a placement cannot
/// reintroduce a connection that is absent from authored geometry.
///
/// Hierarchical terminals and instance ports are solver anchors too.  They are
/// not symbol pins, but a wire touching their resolved sheet point is just as
/// electrical as one touching a component pin.
pub(super) fn refresh_geometric_nets(
    project: &mut Project,
    graphics: &HashMap<String, SymbolGraphic>,
) -> bool {
    project.schematic.synchronize_top_module_from_legacy_view();

    let module_ids: Vec<String> = project
        .schematic
        .modules
        .iter()
        .filter(|(_, module)| module_has_geometric_connectivity(module))
        .map(|(id, _)| id.clone())
        .collect();

    let mut changed = false;
    for module_id in module_ids {
        let Some(sheet) = build_module_sheet(project, &module_id, graphics) else {
            continue;
        };
        let hierarchy =
            build_module_hierarchy_sheet(project, &module_id, graphics, SCHEMATIC_WIDTH);
        let Some(module) = project.schematic.modules.get(&module_id) else {
            continue;
        };
        let mut previous = connectivity_nets(module);
        if let Some(hierarchy) = hierarchy.as_ref() {
            // A terminal's text is a net name in the same sense as a
            // hierarchical label in KiCad. It is not a hidden connection:
            // this one-endpoint entry only gives a newly drawn geometric
            // component its stable, human-facing name.
            previous.extend(hierarchy_endpoint_name_nets(hierarchy));
        }
        let points = connectivity_points(&sheet.pins, hierarchy.as_ref());
        let labels = placed_labels(&sheet, &module.layout);
        let next = persisted_nets(&points, &module.layout.wires, &labels, &previous);
        let next = decode_geometry(next, hierarchy.as_ref());
        if same_hierarchical_nets(&module.nets, &next) {
            continue;
        }
        let Some(module) = project.schematic.modules.get_mut(&module_id) else {
            continue;
        };
        module.nets = next;
        changed = true;
    }

    if changed {
        project.schematic.synchronize_legacy_view_from_top();
    }
    changed
}

/// When a symbol placement changes, keep only the authored wire *ends* which
/// were sitting on one of that symbol's pins attached to that pin. The rest of
/// a polyline is the operator's shape, not a route the server may redraw.
///
/// This runs while composing a layout ChangeSet, before the new placements are
/// applied. The resulting full `wires` replacement travels with the placement
/// patch, which makes undo/redo restore both the symbol and its moved endpoints
/// atomically.
pub(super) fn wires_following_component_placements(
    project: &Project,
    module_id: &str,
    components: &std::collections::BTreeMap<String, SymbolPlacement>,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Option<Vec<SchematicWire>> {
    let module = project.schematic.modules.get(module_id)?;
    if module.layout.wires.is_empty() {
        return None;
    }
    let before_sheet = build_module_sheet(project, module_id, graphics)?;

    let mut after_project = project.clone();
    let after_module = after_project.schematic.modules.get_mut(module_id)?;
    after_module.layout.components = components.clone();
    let after_sheet = build_module_sheet(&after_project, module_id, graphics)?;

    let after_pins: HashMap<&str, Point> = after_sheet
        .pins
        .iter()
        .map(|pin| (pin.token.as_str(), Point { x: pin.x, y: pin.y }))
        .collect();
    let moved_pins: Vec<(Point, Point)> = before_sheet
        .pins
        .iter()
        .filter_map(|pin| {
            let before = Point { x: pin.x, y: pin.y };
            let after = *after_pins.get(pin.token.as_str())?;
            (!near_wire_endpoint(before, after)).then_some((before, after))
        })
        .collect();
    if moved_pins.is_empty() {
        return None;
    }

    let mut wires = module.layout.wires.clone();
    let mut changed = false;
    for wire in &mut wires {
        if wire.points.len() < 2 {
            continue;
        }
        let start_after = moved_pin_for_endpoint(&wire.points[0], &moved_pins);
        let end_after =
            moved_pin_for_endpoint(wire.points.last().expect("two points"), &moved_pins);
        if let Some(after) = start_after {
            move_wire_start(&mut wire.points, after);
            changed = true;
        }
        if let Some(after) = end_after {
            move_wire_end(&mut wire.points, after);
            changed = true;
        }
    }
    changed.then_some(wires)
}

/// The selected lines move as rigid polylines. A branch ending on one of
/// them follows at the junction, just as it would at a moving symbol pin.
pub(super) fn move_selected_wires(
    original: &[SchematicWire],
    wires: &mut [SchematicWire],
    origins: &BTreeMap<String, WirePoint>,
) {
    let moved = original
        .iter()
        .filter_map(|wire| {
            let start = wire.points.first()?;
            let target = origins.get(&wire.id)?;
            Some((
                wire,
                Point {
                    x: target.x - start.x,
                    y: target.y - start.y,
                },
            ))
        })
        .collect::<Vec<_>>();
    let junction_target = |p: WirePoint| {
        let point = Point { x: p.x, y: p.y };
        moved.iter().find_map(|(wire, delta)| {
            ((delta.x != 0.0 || delta.y != 0.0) && crate::sheet::connectivity::on_wire(point, wire))
                .then_some(Point {
                    x: p.x + delta.x,
                    y: p.y + delta.y,
                })
        })
    };
    for (wire, old) in wires.iter_mut().zip(original) {
        if let Some(start) = old.points.first() {
            if let Some(target) = origins.get(&wire.id) {
                let dx = target.x - start.x;
                let dy = target.y - start.y;
                wire.points = old
                    .points
                    .iter()
                    .map(|p| WirePoint {
                        x: p.x + dx,
                        y: p.y + dy,
                    })
                    .collect();
            } else if old.points.len() >= 2 && wire.points.len() >= 2 {
                if wire.points.first() == old.points.first() {
                    if let Some(target) = junction_target(*start) {
                        move_wire_start(&mut wire.points, target);
                    }
                }
                if wire.points.last() == old.points.last() {
                    if let Some(target) = junction_target(*old.points.last().unwrap()) {
                        move_wire_end(&mut wire.points, target);
                    }
                }
            }
        }
    }
}

/// A named label sitting exactly on a physical pin follows that pin on arrange.
/// Free labels elsewhere remain fixed, as do annotations.
pub(super) fn labels_following_component_placements(
    project: &Project,
    module_id: &str,
    components: &BTreeMap<String, SymbolPlacement>,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Option<BTreeMap<String, WirePoint>> {
    let module = project.schematic.modules.get(module_id)?;
    let before = build_module_sheet(project, module_id, graphics)?;
    let mut candidate = project.clone();
    candidate
        .schematic
        .modules
        .get_mut(module_id)?
        .layout
        .components = components.clone();
    let after = build_module_sheet(&candidate, module_id, graphics)?;
    let mut labels = module.layout.labels.clone();
    for (key, point) in &mut labels {
        if free_label_name(key).is_none() {
            continue;
        }
        if let Some(pin) = before.pins.iter().find(|pin| {
            near_wire_endpoint(
                Point { x: pin.x, y: pin.y },
                Point {
                    x: point.x,
                    y: point.y,
                },
            )
        }) {
            if let Some(next) = after.pins.iter().find(|next| next.token == pin.token) {
                *point = WirePoint {
                    x: next.x,
                    y: next.y,
                };
            }
        }
    }
    Some(labels)
}

fn moved_pin_for_endpoint(point: &WirePoint, moved_pins: &[(Point, Point)]) -> Option<Point> {
    moved_pins
        .iter()
        .find(|(before, _)| {
            near_wire_endpoint(
                Point {
                    x: point.x,
                    y: point.y,
                },
                *before,
            )
        })
        .map(|(_, after)| *after)
}

/// Move the first point without introducing a diagonal into the first run. If
/// the symbol moved off that run's old axis, insert precisely one corner; every
/// later vertex remains the operator's original route.
fn move_wire_start(points: &mut Vec<WirePoint>, after: Point) {
    let before = points[0];
    let neighbour = points[1];
    points[0] = WirePoint {
        x: after.x,
        y: after.y,
    };
    if near_wire_endpoint(
        after,
        Point {
            x: neighbour.x,
            y: neighbour.y,
        },
    ) || (after.x - neighbour.x).abs() <= 0.5
        || (after.y - neighbour.y).abs() <= 0.5
    {
        return;
    }
    let horizontal = (before.y - neighbour.y).abs() <= 0.5;
    let vertical = (before.x - neighbour.x).abs() <= 0.5;
    if horizontal {
        points.insert(
            1,
            WirePoint {
                x: neighbour.x,
                y: after.y,
            },
        );
    } else if vertical {
        points.insert(
            1,
            WirePoint {
                x: after.x,
                y: neighbour.y,
            },
        );
    }
}

/// Same rule as `move_wire_start`, mirrored for the final connection point.
fn move_wire_end(points: &mut Vec<WirePoint>, after: Point) {
    let last_index = points.len() - 1;
    let before = points[last_index];
    let neighbour = points[last_index - 1];
    points[last_index] = WirePoint {
        x: after.x,
        y: after.y,
    };
    if near_wire_endpoint(
        after,
        Point {
            x: neighbour.x,
            y: neighbour.y,
        },
    ) || (after.x - neighbour.x).abs() <= 0.5
        || (after.y - neighbour.y).abs() <= 0.5
    {
        return;
    }
    let horizontal = (before.y - neighbour.y).abs() <= 0.5;
    let vertical = (before.x - neighbour.x).abs() <= 0.5;
    if horizontal {
        points.insert(
            last_index,
            WirePoint {
                x: after.x,
                y: neighbour.y,
            },
        );
    } else if vertical {
        points.insert(
            last_index,
            WirePoint {
                x: neighbour.x,
                y: after.y,
            },
        );
    }
}

/// Matches the sheet/connectivity tolerance used for authored endpoint pins:
/// a stored endpoint that is already off the grid must not become detached
/// merely because a part was picked up and dropped again.
pub(super) fn near_wire_endpoint(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 0.5 && (a.y - b.y).abs() <= 0.5
}

pub(super) const MODULE_ENDPOINT_PREFIX: &str = "geometry:module:";
pub(super) const INSTANCE_ENDPOINT_PREFIX: &str = "geometry:instance:";

pub(super) fn endpoint_geometry_token(endpoint: &NetEndpoint) -> String {
    match endpoint {
        NetEndpoint::ComponentPin { component_id, pin } => format!("{component_id}:{pin}"),
        _ => format!(
            "geometry:{}",
            crate::sheet::hierarchy::endpoint_link_key(endpoint)
        ),
    }
}

fn endpoint_from_geometry_token(token: &str) -> Option<NetEndpoint> {
    if let Some(port_id) = token.strip_prefix(MODULE_ENDPOINT_PREFIX) {
        return (!port_id.is_empty()).then(|| NetEndpoint::ModulePort {
            port_id: port_id.to_string(),
            selection: Default::default(),
        });
    }
    if let Some(rest) = token.strip_prefix(INSTANCE_ENDPOINT_PREFIX) {
        let (instance_id, port_id) = rest.split_once(':')?;
        return (!instance_id.is_empty() && !port_id.is_empty()).then(|| {
            NetEndpoint::InstancePort {
                instance_id: instance_id.to_string(),
                port_id: port_id.to_string(),
                selection: Default::default(),
            }
        });
    }
    let (component_id, pin) = token.split_once(':')?;
    (!component_id.is_empty() && !pin.is_empty()).then(|| NetEndpoint::ComponentPin {
        component_id: component_id.to_string(),
        pin: pin.to_string(),
    })
}

/// Stable identity used only to compare derived hierarchy netlists. This does
/// not participate in connectivity; geometry remains the sole source of that.
fn hierarchy_endpoint_key(endpoint: &NetEndpoint) -> String {
    match endpoint {
        NetEndpoint::ComponentPin { component_id, pin } => {
            format!("component:{component_id}:{pin}")
        }
        NetEndpoint::ModulePort { port_id, selection } => {
            format!("module:{port_id}:{selection:?}")
        }
        NetEndpoint::InstancePort {
            instance_id,
            port_id,
            selection,
        } => format!("instance:{instance_id}:{port_id}:{selection:?}"),
    }
}

/// Convert the geometry solver's nets into the persisted hierarchy form.
///
/// The solver anchors include component pins, module terminals, and child
/// instance ports. Once a module contains authored geometry, that geometry is
/// the sole connection source. In particular, no endpoint from a previous
/// netlist is carried forward: doing so would reconnect wires the operator has
/// deliberately split or deleted.
#[cfg(test)]
pub(super) fn hierarchical_nets_from_geometry(geometric: Vec<Net>) -> Vec<HierarchicalNet> {
    decode_geometry(geometric, None)
}

fn decode_geometry(
    geometric: Vec<Net>,
    hierarchy: Option<&crate::sheet::hierarchy::HierarchySheetDto>,
) -> Vec<HierarchicalNet> {
    let mut merged: Vec<HierarchicalNet> = geometric
        .into_iter()
        .map(|net| HierarchicalNet {
            name: net.name,
            endpoints: net
                .pins
                .into_iter()
                .filter_map(|token| {
                    // Decode only anchors reached by the current geometric solver.
                    // In particular, deleting a wire must not resurrect its old net.
                    token
                        .strip_prefix("geometry:")
                        .and_then(|key| hierarchy?.selected_endpoints.get(key).cloned())
                        .or_else(|| endpoint_from_geometry_token(&token))
                })
                .collect(),
        })
        .collect();

    merged.sort_by(|left, right| left.name.cmp(&right.name));
    merged
}

pub(super) fn same_hierarchical_nets(left: &[HierarchicalNet], right: &[HierarchicalNet]) -> bool {
    fn normalized(nets: &[HierarchicalNet]) -> std::collections::BTreeMap<String, Vec<String>> {
        nets.iter()
            .map(|net| {
                let mut endpoints: Vec<String> =
                    net.endpoints.iter().map(hierarchy_endpoint_key).collect();
                endpoints.sort();
                (net.name.clone(), endpoints)
            })
            .collect()
    }
    normalized(left) == normalized(right)
}

/// Wires and explicit labels are both electrical figures.  `label_nets` is
/// included because it renders a named label at each participating pin even
/// when no wire is required.  Position-only labels for notes/module-port
/// presentation are deliberately excluded.
fn module_has_geometric_connectivity(module: &SchematicModule) -> bool {
    !module.layout.wires.is_empty()
        || !module.layout.label_nets.is_empty()
        || module.layout.labels.keys().any(|key| {
            key.starts_with("label:")
                || free_label_name(key).is_some()
                || ((key.starts_with("module-port:") || key.starts_with("instance-port:"))
                    && key.contains('[')
                    && key.ends_with(']'))
        })
}

pub(crate) fn refresh_geometric_nets_for_project(state: &AppState, project: &mut Project) -> bool {
    let graphics = project_symbol_graphics(state, project);
    refresh_geometric_nets(project, &graphics)
}

pub(super) fn apply_sheet_connection_metadata(
    response: &mut crate::sheet::SheetResponseDto,
    module: &SchematicModule,
) {
    for anchor in &mut response.pin_anchors {
        let token = anchor.pin.as_str();
        let net = module.nets.iter().find(|net| {
            net.endpoints.iter().any(|endpoint| {
                matches!(endpoint, NetEndpoint::ComponentPin { component_id, pin }
                if format!("{component_id}:{pin}") == token)
            })
        });
        anchor.net_name = net.map(|net| net.name.clone());
        anchor.connected = net.is_some_and(|net| {
            net.endpoints.len() > 1
                || module
                    .layout
                    .labels
                    .keys()
                    .any(|key| free_label_name(key) == Some(net.name.as_str()))
        });
    }
}

pub(super) fn connectivity_nets(module: &SchematicModule) -> Vec<Net> {
    module
        .nets
        .iter()
        .map(|net| Net {
            name: net.name.clone(),
            pins: net.endpoints.iter().map(endpoint_geometry_token).collect(),
        })
        .collect()
}

pub(super) fn connectivity_points(
    pins: &[crate::sheet::SheetPin],
    hierarchy: Option<&crate::sheet::hierarchy::HierarchySheetDto>,
) -> Vec<crate::sheet::SheetPin> {
    let mut points = pins.to_vec();
    let Some(hierarchy) = hierarchy else {
        return points;
    };
    points.extend(
        hierarchy
            .terminals
            .iter()
            .map(|terminal| crate::sheet::SheetPin {
                token: format!("{MODULE_ENDPOINT_PREFIX}{}", terminal.port.id),
                x: terminal.x,
                y: terminal.y,
            }),
    );
    points.extend(hierarchy.instances.iter().flat_map(|instance| {
        instance
            .ports
            .iter()
            .map(move |port| crate::sheet::SheetPin {
                token: format!("{INSTANCE_ENDPOINT_PREFIX}{}:{}", instance.id, port.port.id),
                x: port.x,
                y: port.y,
            })
    }));
    points
}

/// Names carried by hierarchy endpoints, expressed as previous solver nets.
///
/// A module terminal or child-instance port is not itself a `PlacedLabel`: it
/// must not implicitly join another same-named terminal across empty space.
/// It does, however, name the geometric component a wire actually reaches.
/// Giving `persisted_nets` these one-endpoint candidates preserves that name
/// without reintroducing a typed connection as an electrical source of truth.
pub(super) fn hierarchy_endpoint_name_nets(
    hierarchy: &crate::sheet::hierarchy::HierarchySheetDto,
) -> Vec<Net> {
    let mut nets: Vec<Net> = hierarchy
        .terminals
        .iter()
        .filter(|terminal| !terminal.port.name.is_empty())
        .map(|terminal| Net {
            name: terminal.port.name.clone(),
            pins: vec![format!("{MODULE_ENDPOINT_PREFIX}{}", terminal.port.id)],
        })
        .collect();
    nets.extend(hierarchy.instances.iter().flat_map(|instance| {
        instance
            .ports
            .iter()
            .filter(|port| !port.port.name.is_empty())
            .map(move |port| Net {
                name: port.port.name.clone(),
                pins: vec![format!(
                    "{INSTANCE_ENDPOINT_PREFIX}{}:{}",
                    instance.id, port.port.id
                )],
            })
    }));
    nets
}

/// Labels already rendered at a pin (including generated power and label-net
/// stubs) attach at that pin.  Their draggable text anchor is presentation,
/// not a second electrical point.  Free-standing `netlabel:<n>:<name>` labels
/// attach at their saved coordinates and join equal names as KiCad does.
pub(super) fn placed_labels(
    sheet: &crate::sheet::Sheet,
    layout: &SchematicLayout,
) -> Vec<PlacedLabel> {
    let mut labels: Vec<PlacedLabel> = sheet
        .labels
        .iter()
        .map(|label| PlacedLabel {
            net: label.net.clone(),
            at: crate::sheet::router::Point {
                x: label.pin_x,
                y: label.pin_y,
            },
        })
        .collect();

    for (key, point) in &layout.labels {
        if let Some(net) = free_label_name(key) {
            labels.push(PlacedLabel {
                net: net.to_string(),
                at: crate::sheet::router::Point {
                    x: point.x,
                    y: point.y,
                },
            });
            continue;
        }

        let Some(rest) = key.strip_prefix("label:") else {
            continue;
        };
        for pin in &sheet.pins {
            let suffix = format!(":{}", pin.token);
            let Some(net) = rest.strip_suffix(&suffix) else {
                continue;
            };
            if !net.is_empty() {
                labels.push(PlacedLabel {
                    net: net.to_string(),
                    at: crate::sheet::router::Point { x: pin.x, y: pin.y },
                });
            }
            break;
        }
    }

    labels
}

pub(super) fn free_label_name(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("netlabel:")?;
    let (index, name) = rest.split_once(':')?;
    (!index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()) && !name.is_empty())
        .then_some(name)
}

/// Whether a label at `anchor`, joined to the pin `token`, reads right-to-left.
///
/// A label's text belongs on the far side of its anchor from the part, or it
/// runs back over the body it names. Sitting on the pin, that is the way the
/// pin points; out on a lead, the way the lead runs. A pin pointing up or down
/// keeps the default right-reading text.
pub(super) fn label_reads_leftward(
    sheet: &crate::sheet::Sheet,
    token: &str,
    pin: Point,
    anchor: Point,
) -> bool {
    const ON_PIN: f64 = 0.5;
    if (anchor.x - pin.x).abs() > ON_PIN || (anchor.y - pin.y).abs() > ON_PIN {
        return anchor.x < pin.x - ON_PIN;
    }
    crate::sheet::pin_outward_for_token(sheet, token).is_some_and(|outward| outward.x < 0.0)
}

pub(super) fn next_free_label_key(
    labels: &std::collections::BTreeMap<String, WirePoint>,
    net: &str,
) -> String {
    let mut index = 0usize;
    loop {
        let key = format!("netlabel:{index}:{net}");
        if !labels.contains_key(&key) {
            return key;
        }
        index += 1;
    }
}

/// Use the electrical solver's anchors/names for sheet review too. Extra
/// anchors are not component pins and are excluded from the DTO's pin_anchors.
pub(super) fn prepare_sheet_for_review(
    sheet: &mut crate::sheet::Sheet,
    module: &SchematicModule,
    hierarchy: Option<&crate::sheet::hierarchy::HierarchySheetDto>,
) {
    let points = connectivity_points(&sheet.pins, hierarchy);
    let labels = placed_labels(sheet, &module.layout);
    let mut previous = connectivity_nets(module);
    if let Some(hierarchy) = hierarchy {
        previous.extend(hierarchy_endpoint_name_nets(hierarchy));
    }
    let names = crate::sheet::connectivity::resolved_wire_names(
        &points,
        &module.layout.wires,
        &labels,
        &previous,
    );
    let names: HashMap<&str, &String> = module
        .layout
        .wires
        .iter()
        .zip(&names)
        .map(|(wire, name)| (wire.id.as_str(), name))
        .collect();
    for wire in &mut sheet.wires {
        if let Some(name) = names.get(wire.key.as_str()) {
            wire.name = (*name).clone();
        }
    }
    sheet.pins = points;
    // Labels terminate wires legally, but are added after solving: treating a
    // label as a physical pin during solving changes crossing semantics.
    sheet
        .pins
        .extend(
            labels
                .into_iter()
                .enumerate()
                .map(|(index, label)| crate::sheet::SheetPin {
                    token: format!("@review-label:{index}"),
                    x: label.at.x,
                    y: label.at.y,
                }),
        );
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::sheet::hierarchy::*;
    use crate::sheet::{check::run_sheet_check, sheet_response_dto, Sheet, SheetPin};

    #[test]
    fn review_accepts_module_instance_and_label_ends_but_not_detached_ends() {
        let port = |id: &str| ModulePort {
            id: id.into(),
            name: "BUS".into(),
            direction: PortDirection::Passive,
            signal_type: SignalType::Digital,
            width: 1,
            required: true,
            description: None,
        };
        let hierarchy = HierarchySheetDto {
            selected_endpoints: HashMap::new(),
            terminals: vec![HierarchyTerminalDto {
                port: port("IN"),
                key: "module-port:IN".into(),
                x: 0.0,
                y: 0.0,
                side: "left",
                connected: true,
                net_name: Some("BUS".into()),
            }],
            instances: vec![HierarchyInstanceDto {
                id: "child".into(),
                refdes: "M1".into(),
                name: "Child".into(),
                x: 100.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                ports: vec![HierarchyInstancePortDto {
                    port: port("OUT"),
                    x: 100.0,
                    y: 0.0,
                    side: "left",
                    connected: true,
                }],
            }],
            routes: vec![],
            boxes: vec![],
            pin_labels: vec![],
            net_labels: vec![],
        };
        let mut module: SchematicModule = serde_json::from_value(serde_json::json!({
            "id":"m", "name":"M", "interface_version":1, "ports":[], "components":[], "instances":[], "nets":[],
            "layout":{"wires":[
                {"id":"hierarchy","points":[{"x":0,"y":0},{"x":100,"y":0}]},
                {"id":"label","points":[{"x":20,"y":40},{"x":100,"y":40}]},
                {"id":"loose","points":[{"x":20,"y":80},{"x":100,"y":80}]}
            ],"labels":{"netlabel:0:NAMED":{"x":100,"y":40}}}
        })).unwrap();
        let mut sheet = Sheet {
            components: vec![],
            boxes: vec![],
            labels: vec![],
            pins: vec![
                SheetPin {
                    token: "c:1".into(),
                    x: 20.0,
                    y: 40.0,
                },
                SheetPin {
                    token: "c:2".into(),
                    x: 20.0,
                    y: 80.0,
                },
            ],
            wires: module
                .layout
                .wires
                .iter()
                .map(|w| crate::sheet::router::RoutedWire {
                    key: w.id.clone(),
                    name: String::new(),
                    authored: true,
                    from_pin: String::new(),
                    to_pin: String::new(),
                    points: w.points.iter().map(|p| Point { x: p.x, y: p.y }).collect(),
                })
                .collect(),
        };
        let before = serde_json::to_value(&module).unwrap();
        prepare_sheet_for_review(&mut sheet, &module, Some(&hierarchy));
        let issues = run_sheet_check(&sheet);
        let dangling: Vec<_> = issues
            .iter()
            .filter(|i| i.code == "ERC_DANGLING_WIRE_END")
            .collect();
        assert_eq!(dangling.len(), 1, "{issues:?}");
        assert_eq!(dangling[0].location.as_ref().unwrap().y, Some(80.0));
        assert!(!sheet.wires[0].name.is_empty());
        assert_eq!(sheet.wires[1].name, "NAMED");
        assert_eq!(
            serde_json::to_value(&module).unwrap(),
            before,
            "review must not edit module nets/layout"
        );
        assert!(
            sheet_response_dto(&sheet, Some(hierarchy.clone()))
                .pin_anchors
                .is_empty(),
            "synthetic anchors must not leak as symbol pins"
        );
        // Equal port names alone must not electrically join separated wires.
        module.layout.wires[0].points[1].x = 99.0;
        let points = connectivity_points(&[], Some(&hierarchy));
        assert!(persisted_nets(&points, &module.layout.wires[..1], &[], &[]).is_empty());
    }
}

#[cfg(test)]
mod bus_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_port_anchors_preserve_selections_only_while_wired() {
        let mut p = Project::new("bus");
        let top = p.schematic.top_module_id.clone();
        let port = json!({"id":"p","name":"DATA","direction":"bidirectional","signal_type":"digital","width":4,"required":true});
        p.schematic.modules.insert(
            "child".into(),
            serde_json::from_value(json!({
                "id":"child","name":"Child","ports":[port],"layout":{}
            }))
            .unwrap(),
        );
        p.schematic.modules.insert(top.clone(),serde_json::from_value(json!({
            "id":top,"name":"Parent","ports":[port],
            "instances":[{"id":"u","refdes":"U","module_id":"child"}],
            "layout":{
                "instances":{"u":{"x":600,"y":100,"width":300,"height":200}},
                "labels":{"module-port:p[0:1]":{"x":100,"y":160},"instance-port:u:p[2:3]":{"x":0,"y":60},
                          "module-port:p[2]":{"x":100,"y":220},"instance-port:u:p[1]":{"x":0,"y":120}},
                "wires":[{"id":"range","points":[{"x":100,"y":160},{"x":600,"y":160}]},
                         {"id":"bit","points":[{"x":100,"y":220},{"x":600,"y":220}]}]
            }
        })).unwrap());
        p.schematic.synchronize_legacy_view_from_top();
        assert!(refresh_geometric_nets(&mut p, &HashMap::new()));
        let pairs = |p: &Project| {
            let mut nets: Vec<_> = p.schematic.modules[&top]
                .nets
                .iter()
                .map(|n| {
                    let mut ends: Vec<_> = n
                        .endpoints
                        .iter()
                        .map(crate::sheet::hierarchy::endpoint_link_key)
                        .collect();
                    ends.sort();
                    ends.join(" ")
                })
                .collect();
            nets.sort();
            nets
        };
        assert_eq!(
            pairs(&p),
            [
                "instance:u:p[1] module:p[2]",
                "instance:u:p[2:3] module:p[0:1]"
            ]
        );
        let mut p: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(!refresh_geometric_nets(&mut p, &HashMap::new()));
        p.schematic.layout.wires.pop();
        assert!(refresh_geometric_nets(&mut p, &HashMap::new()));
        assert_eq!(pairs(&p), ["instance:u:p[2:3] module:p[0:1]"]);
        p.schematic.layout.wires.clear();
        assert!(refresh_geometric_nets(&mut p, &HashMap::new()));
        assert!(pairs(&p).is_empty());
    }
}
