//! The hierarchy sheet a module draws when opened as its own canvas: child
//! module instances as boxes with their ports, the module's own ports as edge
//! terminals, and the wires routed between the ports. This mirrors the editor's
//! previous local `buildHierarchyCanvasModel` so every client draws the same
//! hierarchy without re-deriving the geometry.

use crate::kicad_symbol::SymbolGraphic;
use core_rs::{ModulePort, NetEndpoint, PortDirection, Project, SchematicWire, WirePoint};
use serde::Serialize;
use std::collections::HashMap;

use super::{build_module_sheet, pin_outward, Sheet};

const GRID: f64 = 20.0;
const DEFAULT_INSTANCE_WIDTH: f64 = 180.0;
const DEFAULT_INSTANCE_MIN_HEIGHT: f64 = 80.0;
const PORT_PITCH: f64 = 20.0;
const PAGE_UNITS_PER_MM: f64 = 20.0 / 2.54;
/// Where the first port of an instance sits, measured from the box top.
const PORT_ORIGIN_Y: f64 = 40.0;
/// How close to the top or bottom of a block one of its ports may be dragged.
/// A port is carried on the block's edge, as a sheet pin is in KiCad, so it can
/// be moved along that edge but not off it.
const PORT_EDGE_MARGIN: f64 = 20.0;
/// Default position of the first module terminal.
const TERMINAL_ORIGIN_Y: f64 = 140.0;
const TERMINAL_PITCH: f64 = 40.0;
const LEFT_TERMINAL_X: f64 = 260.0;
const RIGHT_TERMINAL_MARGIN: f64 = 320.0;
/// The same tolerance used to attach a geometric endpoint to an authored wire.
const CONNECTION_TOUCH: f64 = 0.5;

#[derive(Debug, Clone, Serialize)]
pub struct HierarchyInstancePortDto {
    #[serde(flatten)]
    pub port: ModulePort,
    pub x: f64,
    pub y: f64,
    pub side: &'static str,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct HierarchyInstanceDto {
    pub id: String,
    pub refdes: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub ports: Vec<HierarchyInstancePortDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HierarchyTerminalDto {
    #[serde(flatten)]
    pub port: ModulePort,
    pub key: String,
    pub x: f64,
    pub y: f64,
    pub side: &'static str,
    pub connected: bool,
    pub net_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HierarchyRouteDto {
    pub key: String,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub name: String,
}

/// A net name standing on its own on the sheet, not written at any one pin.
/// Wires run to it the way they run to a module terminal, and two of them
/// carrying the same name are the same net whether or not a line joins them —
/// the join-by-name rule a schematic reader already expects of a label.
#[derive(Debug, Clone, Serialize)]
pub struct HierarchyNetLabelDto {
    /// `netlabel:<index>:<net>`, the key it is filed under in `layout.labels`.
    pub key: String,
    pub net: String,
    pub x: f64,
    pub y: f64,
    /// Whether this label's own anchor touches a pin, hierarchy endpoint, or
    /// authored wire. A label with no physical attachment is hollow.
    pub connected: bool,
}

/// A net name written at a component pin because the net continues through an
/// unplaced external module port.  Unlike a free-standing net label this has a
/// pin-bound stub, so every part of its geometry is resolved with the sheet.
#[derive(Debug, Clone, Serialize)]
pub struct HierarchyPinLabelDto {
    pub key: String,
    pub name: String,
    /// Text position, including any operator-saved override.
    pub x: f64,
    pub y: f64,
    pub anchor: &'static str,
    /// The electrical pin this label names and the start of its stub.
    pub pin: String,
    pub pin_x: f64,
    pub pin_y: f64,
    /// Where the server would put the text with no saved placement.  The UI
    /// needs this only to snap a drag back to the default; it must not infer it.
    pub default_x: f64,
    pub default_y: f64,
    /// A default-position label is attached through its pin stub. A moved
    /// label is intentionally open until it is explicitly reconnected.
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct HierarchyBoxDto {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// The hierarchy layout the module sheet draws, resolved by the backend. The
/// editor renders every label from this response. Authored wires are returned
/// in the sheet's primary `wires` list.
#[derive(Debug, Clone, Serialize)]
pub struct HierarchySheetDto {
    pub instances: Vec<HierarchyInstanceDto>,
    pub terminals: Vec<HierarchyTerminalDto>,
    /// Only read by the one-time legacy migration before serialization. New
    /// sheet responses expose geometry solely through the primary wire list.
    #[serde(skip_serializing)]
    pub routes: Vec<HierarchyRouteDto>,
    pub boxes: Vec<HierarchyBoxDto>,
    pub pin_labels: Vec<HierarchyPinLabelDto>,
    pub net_labels: Vec<HierarchyNetLabelDto>,
}

fn snap(value: f64) -> f64 {
    (value / GRID).round() * GRID
}

fn near_connection_point(point: &WirePoint, x: f64, y: f64) -> bool {
    (point.x - x).abs() <= CONNECTION_TOUCH && (point.y - y).abs() <= CONNECTION_TOUCH
}

fn point_on_authored_wire(point: &WirePoint, wire: &SchematicWire) -> bool {
    wire.points.windows(2).any(|pair| {
        let a = &pair[0];
        let b = &pair[1];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length_squared = dx * dx + dy * dy;
        if length_squared <= f64::EPSILON {
            return near_connection_point(point, a.x, a.y);
        }
        let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared;
        if !(-0.0001..=1.0001).contains(&t) {
            return false;
        }
        let x = a.x + t * dx;
        let y = a.y + t * dy;
        (point.x - x).hypot(point.y - y) <= CONNECTION_TOUCH
    })
}

fn label_has_geometric_connection(
    key: &str,
    point: &WirePoint,
    wires: &[SchematicWire],
    wire_links: &std::collections::BTreeSet<(String, String)>,
    anchors: &HashMap<String, (f64, f64)>,
) -> bool {
    anchors
        .values()
        .any(|(x, y)| near_connection_point(point, *x, *y))
        || wires.iter().any(|wire| point_on_authored_wire(point, wire))
        // Old projects have a one-time migration path from these endpoint
        // pairs. Until that path runs, a recorded link is still a geometric
        // attachment, not merely a matching net name.
        || wire_links.iter().any(|(a, b)| a == key || b == key)
}

/// Prefix a free-standing net label is filed under in `layout.labels`, to keep
/// it out of the way of the pin-bound `label:<net>:<pin>` entries and the
/// `module-port:<id>` ones.
const NET_LABEL_PREFIX: &str = "netlabel:";

/// Read `netlabel:<index>:<net>` back into the net it names. The index is what
/// lets a sheet carry several labels for one net — they are joined by the name
/// they share, so the key needs something else to tell them apart. Net names
/// may contain anything, including a colon, so only the first segment after the
/// prefix is the index and the whole rest is the name.
fn net_label_name(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(NET_LABEL_PREFIX)?;
    let (index, name) = rest.split_once(':')?;
    if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) || name.is_empty() {
        return None;
    }
    Some(name)
}

fn port_side(port: &ModulePort) -> &'static str {
    match port.direction {
        PortDirection::Output | PortDirection::PowerOut => "right",
        _ => "left",
    }
}

fn module_port_draws_pin_labels(
    module: &core_rs::SchematicModule,
    net: &core_rs::HierarchicalNet,
) -> bool {
    net.endpoints.iter().any(|endpoint| {
        let NetEndpoint::ModulePort { port_id, .. } = endpoint else {
            return false;
        };
        module
            .ports
            .iter()
            .find(|port| port.id == *port_id)
            .is_some_and(|port| {
                !matches!(
                    port.signal_type,
                    core_rs::SignalType::Power | core_rs::SignalType::Ground
                ) && !module
                    .layout
                    .labels
                    .contains_key(&format!("module-port:{}", port.id))
            })
    })
}

fn direction_rank(direction: &PortDirection) -> usize {
    match direction {
        PortDirection::Input => 0,
        PortDirection::PowerIn => 1,
        PortDirection::Passive => 2,
        PortDirection::Bidirectional => 3,
        PortDirection::Output => 4,
        PortDirection::PowerOut => 5,
    }
}

/// Ports sorted the way they are drawn on an instance: left side first, then
/// by direction rank, then name, then id — the same order the editor uses so
/// deleting a wire can reverse-map it to an endpoint.
fn ordered_ports(ports: &[ModulePort]) -> Vec<ModulePort> {
    let mut sorted: Vec<ModulePort> = ports.to_vec();
    sorted.sort_by(|a, b| {
        port_side(a)
            .cmp(port_side(b))
            .then_with(|| direction_rank(&a.direction).cmp(&direction_rank(&b.direction)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    sorted
}

fn endpoint_key(endpoint: &NetEndpoint) -> String {
    match endpoint {
        NetEndpoint::ComponentPin { component_id, pin } => {
            format!("component:{component_id}:{pin}")
        }
        NetEndpoint::InstancePort {
            instance_id,
            port_id,
            ..
        } => format!("instance:{instance_id}:{port_id}"),
        NetEndpoint::ModulePort { port_id, .. } => format!("module:{port_id}"),
    }
}

/// The bit or range an endpoint takes of its port, as it is written on the
/// sheet: `[0]`, `[7:0]`, or nothing for the whole port.
fn endpoint_selection_label(endpoint: &NetEndpoint) -> String {
    match endpoint {
        NetEndpoint::ComponentPin { .. } => String::new(),
        NetEndpoint::InstancePort { selection, .. } | NetEndpoint::ModulePort { selection, .. } => {
            match selection {
                core_rs::PortSelection::Whole => String::new(),
                core_rs::PortSelection::Bit { index } => format!("[{index}]"),
                core_rs::PortSelection::Range { start, end } => format!("[{start}:{end}]"),
            }
        }
    }
}

/// How an endpoint is named in a recorded link. The selection is part of it:
/// `module:BUS` alone cannot say whether the line was drawn to bit 0 or bit 1,
/// and those can be on different nets.
fn endpoint_link_key(endpoint: &NetEndpoint) -> String {
    format!(
        "{}{}",
        endpoint_key(endpoint),
        endpoint_selection_label(endpoint)
    )
}

/// The anchor a link key points at. Anchors are per port, not per bit, so the
/// selection is stripped to find where the line actually lands.
fn link_key_anchor(key: &str) -> &str {
    match key.find('[') {
        Some(at) if key.ends_with(']') => &key[..at],
        _ => key,
    }
}

fn fallback_instance_position(index: usize) -> (f64, f64) {
    (
        180.0 + (index % 4) as f64 * 260.0,
        160.0 + (index / 4) as f64 * 220.0,
    )
}

/// Resolve the hierarchy sheet for a module, mirroring the editor's
/// `buildHierarchyCanvasModel`. Component pin anchors come from the module's
/// placed sheet pins so instance/module wires join the same points the
/// component symbols are drawn at.
pub fn build_module_hierarchy_sheet(
    project: &Project,
    module_id: &str,
    graphics: &HashMap<String, SymbolGraphic>,
    canvas_width: f64,
) -> Option<HierarchySheetDto> {
    let module = project.schematic.modules.get(module_id)?;
    let sheet: Sheet = build_module_sheet(project, module_id, graphics)?;
    let placements = &module.layout.instances;
    let label_placements = &module.layout.labels;
    let page = module.layout.page.as_ref();

    // Component pins as the placed sheet knows them.
    let mut anchors: HashMap<String, (f64, f64)> = HashMap::new();
    for pin in &sheet.pins {
        anchors.insert(format!("component:{}", pin.token), (pin.x, pin.y));
    }

    let instances: Vec<HierarchyInstanceDto> = module
        .instances
        .iter()
        .enumerate()
        .map(|(index, instance)| {
            let placement = placements.get(&instance.id);
            let fallback = fallback_instance_position(index);
            let x = snap(placement.map(|p| p.x).unwrap_or(fallback.0));
            let y = snap(placement.map(|p| p.y).unwrap_or(fallback.1));
            let child = project.schematic.modules.get(&instance.module_id);
            let ports = ordered_ports(&child.map(|c| c.ports.clone()).unwrap_or_default());
            let left_ports: Vec<&ModulePort> =
                ports.iter().filter(|p| port_side(p) == "left").collect();
            let right_ports: Vec<&ModulePort> =
                ports.iter().filter(|p| port_side(p) == "right").collect();
            let width = snap(f64::max(
                DEFAULT_INSTANCE_WIDTH,
                placement.map(|p| p.width).unwrap_or(DEFAULT_INSTANCE_WIDTH),
            ));
            let height = snap(f64::max(
                DEFAULT_INSTANCE_MIN_HEIGHT,
                f64::max(
                    placement.map(|p| p.height).unwrap_or(0.0),
                    (left_ports.len().max(right_ports.len()) + 2) as f64 * PORT_PITCH,
                ),
            ));
            let symbol_ports: Vec<HierarchyInstancePortDto> = ports
                .iter()
                .map(|port| {
                    // A port the operator has moved along the block's edge: the
                    // placement is stored relative to the block, so the ports
                    // travel with it when the block itself is dragged.
                    let moved =
                        label_placements.get(&format!("instance-port:{}:{}", instance.id, port.id));
                    let side = match moved {
                        Some(offset) if offset.x <= width / 2.0 => "left",
                        Some(_) => "right",
                        None => port_side(port),
                    };
                    let side_list = if side == "left" {
                        &left_ports
                    } else {
                        &right_ports
                    };
                    let side_index = side_list
                        .iter()
                        .position(|candidate| candidate.id == port.id)
                        .unwrap_or(0);
                    let port_x = if side == "left" { x } else { x + width };
                    let port_y = match moved {
                        Some(offset) => {
                            y + snap(offset.y.clamp(
                                PORT_EDGE_MARGIN,
                                (height - PORT_EDGE_MARGIN).max(PORT_EDGE_MARGIN),
                            ))
                        }
                        None => y + PORT_ORIGIN_Y + side_index as f64 * PORT_PITCH,
                    };
                    anchors.insert(
                        format!("instance:{}:{}", instance.id, port.id),
                        (port_x, port_y),
                    );
                    let connected = module.nets.iter().any(|net| {
                        net.endpoints.iter().any(|endpoint| {
                            matches!(
                                endpoint,
                                NetEndpoint::InstancePort {
                                    instance_id,
                                    port_id,
                                    ..
                                } if instance_id == &instance.id && port_id == &port.id
                            )
                        })
                    });
                    HierarchyInstancePortDto {
                        port: port.clone(),
                        x: port_x,
                        y: port_y,
                        side,
                        connected,
                    }
                })
                .collect();
            HierarchyInstanceDto {
                id: instance.id.clone(),
                refdes: instance.refdes.clone(),
                name: child
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| instance.module_id.clone()),
                x,
                y,
                width,
                height,
                ports: symbol_ports,
            }
        })
        .collect();

    let page_width = page
        .map(|p| p.width_mm * PAGE_UNITS_PER_MM)
        .unwrap_or(canvas_width);
    let left_boundary = if page.is_some() { 0.0 } else { LEFT_TERMINAL_X };
    let right_boundary = if page.is_some() {
        page_width
    } else {
        canvas_width - RIGHT_TERMINAL_MARGIN
    };
    let terminals: Vec<HierarchyTerminalDto> = ordered_ports(&module.ports)
        .iter()
        .enumerate()
        .map(|(index, port)| {
            let side = port_side(port);
            let key = format!("module-port:{}", port.id);
            let saved = label_placements.get(&key);
            let x = saved.map(|p| p.x).unwrap_or(if side == "left" {
                left_boundary
            } else {
                right_boundary
            });
            let y = saved
                .map(|p| p.y)
                .unwrap_or(TERMINAL_ORIGIN_Y + index as f64 * TERMINAL_PITCH);
            anchors.insert(format!("module:{}", port.id), (x, y));
            let net_name = module.nets.iter().find_map(|net| {
                net.endpoints
                    .iter()
                    .any(|endpoint| {
                        matches!(
                            endpoint,
                            NetEndpoint::ModulePort {
                                port_id: candidate,
                                ..
                            } if candidate == &port.id
                        )
                    })
                    .then_some(net.name.clone())
            });
            HierarchyTerminalDto {
                port: port.clone(),
                key,
                x,
                y,
                side,
                connected: net_name.is_some(),
                net_name,
            }
        })
        .collect();
    // Preserve only real electrical endpoints before filing free labels as
    // route endpoints below. Otherwise each label would find itself here and
    // appear connected just because it exists.
    let endpoint_anchors = anchors.clone();

    // A net that reaches an external non-power port at the page edge is read
    // by name at its component pins rather than by a line crossing the whole
    // sheet. Resolve the text geometry here with the same placed symbol that
    // resolved the pin, including a saved text position when an operator moved
    // it. This used to be derived from client symbol geometry and was therefore
    // absent whenever that client had no local anchor to derive from.
    let mut pin_labels: Vec<HierarchyPinLabelDto> = module
        .nets
        .iter()
        .filter(|net| module_port_draws_pin_labels(module, net))
        .flat_map(|net| {
            net.endpoints.iter().filter_map(|endpoint| {
                let NetEndpoint::ComponentPin { component_id, pin } = endpoint else {
                    return None;
                };
                let component = sheet.component_for_pin(&format!("{component_id}:{pin}"))?;
                let placement = component.placement.as_ref()?;
                let layout_pin = component
                    .layout
                    .pins
                    .iter()
                    .find(|candidate| candidate.number == *pin)?;
                let token = format!("{}:{}", component_id, pin);
                let point = sheet.pin(&token)?;
                let outward = pin_outward(
                    placement,
                    &component.layout,
                    super::layout::normalize_rotation(placement.rotation),
                    layout_pin,
                );
                // This is the legacy presentation offset, deliberately not
                // LABEL_STUB: hierarchy labels do not draw a stub polyline.
                let default_x = point.x + outward.x * 12.0;
                let default_y = point.y + outward.y * 12.0 + 4.0;
                let key = format!("hier-label:{}:{}:{}", net.name, component_id, pin);
                let saved = label_placements.get(&key);
                let x = saved.map_or(default_x, |point| point.x);
                let y = saved.map_or(default_y, |point| point.y);
                Some(HierarchyPinLabelDto {
                    key,
                    name: net.name.clone(),
                    x,
                    y,
                    anchor: if outward.x < 0.0 { "end" } else { "start" },
                    pin: token,
                    pin_x: point.x,
                    pin_y: point.y,
                    default_x,
                    default_y,
                    connected: (x - default_x).hypot(y - default_y) < 1.0,
                })
            })
        })
        .collect();
    pin_labels.sort_by(|a, b| a.key.cmp(&b.key));

    // The wires the operator drew. Nothing is derived from net membership:
    // membership says which endpoints share a net, never which of them were
    // joined to which, and a shape invented from it moves under the operator as
    // the net grows. A link whose ends both resolve on this sheet is drawn; one
    // that resolves to nothing is not, and neither is a net with no links.
    //
    // A free-standing label is an endpoint here like any other, filed under its
    // own key, so "label wired to this terminal" is the same kind of record as
    // "this pin wired to that one".
    for (key, point) in label_placements.iter() {
        if net_label_name(key).is_some() {
            anchors.insert(key.clone(), (point.x, point.y));
        }
    }

    // Which net each endpoint belongs to, so a drawn line can be named.
    let mut net_of_endpoint: HashMap<String, &str> = HashMap::new();
    for net in &module.nets {
        for endpoint in &net.endpoints {
            net_of_endpoint.insert(endpoint_link_key(endpoint), net.name.as_str());
        }
    }

    let mut routes: Vec<HierarchyRouteDto> = Vec::new();
    for (index, (a, b)) in module.layout.wire_links.iter().enumerate() {
        // Once any line on the sheet has been frozen into `layout.wires`, the
        // authored-wire layer draws the whole picture (including these terminal
        // endpoints). Rendering the link again would make one electrical line
        // appear twice and leave its deletion ambiguous.
        if !module.layout.wires.is_empty() {
            break;
        }
        // Pin-to-pin is the flat sheet's to draw, and it already does; this
        // canvas owns the links that reach a terminal, a block port or a label.
        if a.starts_with("component:") && b.starts_with("component:") {
            continue;
        }
        let (Some((ax, ay)), Some((bx, by))) = (
            anchors.get(link_key_anchor(a)),
            anchors.get(link_key_anchor(b)),
        ) else {
            continue;
        };
        // The name carries the bit the line was drawn to, which is what the
        // selection is doing in the key.
        let selection = [a, b]
            .into_iter()
            .find_map(|key| {
                key.strip_prefix(link_key_anchor(key))
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("");
        let name = net_of_endpoint
            .get(a)
            .or_else(|| net_of_endpoint.get(b))
            .map(|net| format!("{net}{selection}"))
            .or_else(|| {
                net_label_name(a)
                    .or_else(|| net_label_name(b))
                    .map(str::to_string)
            })
            .unwrap_or_default();
        routes.push(HierarchyRouteDto {
            key: format!("hier-link:{index}"),
            x1: *ax,
            y1: *ay,
            x2: *bx,
            y2: *by,
            name,
        });
    }

    // A label's marker follows the geometry at its own anchor. Net membership
    // alone is deliberately insufficient: a second, floating label with the
    // same text is not attached until the operator puts it on a wire or pin.
    let mut net_labels: Vec<HierarchyNetLabelDto> = label_placements
        .iter()
        .filter_map(|(key, point)| {
            let name = net_label_name(key)?;
            Some(HierarchyNetLabelDto {
                key: key.clone(),
                net: name.to_string(),
                x: point.x,
                y: point.y,
                connected: label_has_geometric_connection(
                    key,
                    point,
                    &module.layout.wires,
                    &module.layout.wire_links,
                    &endpoint_anchors,
                ),
            })
        })
        .collect();
    net_labels.sort_by(|a, b| a.key.cmp(&b.key));

    let boxes: Vec<HierarchyBoxDto> = instances
        .iter()
        .map(|instance| HierarchyBoxDto {
            left: instance.x,
            top: instance.y,
            right: instance.x + instance.width,
            bottom: instance.y + instance.height,
        })
        .collect();

    Some(HierarchySheetDto {
        instances,
        terminals,
        routes,
        pin_labels,
        net_labels,
        boxes,
    })
}

