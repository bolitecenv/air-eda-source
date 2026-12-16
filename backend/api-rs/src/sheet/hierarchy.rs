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
    /// View keys -> logical endpoints. Never inferred by parsing arbitrary IDs.
    #[serde(skip)]
    pub selected_endpoints: HashMap<String, NetEndpoint>,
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
                ) && !module.layout.labels.contains_key(&format!(
                    "module-port:{}{}",
                    port.id,
                    endpoint_selection_label(endpoint)
                ))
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

/// Expand only the sheet-side views of a split port. The physical module still
/// has a single port, and another occurrence can wire the whole bus. Retain
/// explicitly placed taps even when their last wire is removed.
fn drawing_ports(
    ports: &[ModulePort],
    module: &core_rs::SchematicModule,
    instance: Option<&str>,
    selected: &mut HashMap<String, NetEndpoint>,
    placements: &mut std::borrow::Cow<'_, std::collections::BTreeMap<String, WirePoint>>,
) -> Vec<ModulePort> {
    use core_rs::PortSelection;
    let mut views = Vec::new();
    for port in ordered_ports(ports) {
        if port.width <= 1 {
            views.push(port);
            continue;
        }
        let id = &port.id;
        let (anchor, placement) = match instance {
            Some(i) => (
                format!("instance:{i}:{id}"),
                format!("instance-port:{i}:{id}"),
            ),
            None => (format!("module:{id}"), format!("module-port:{id}")),
        };
        let mut taps = std::collections::BTreeMap::new();
        for ep in module.nets.iter().flat_map(|n| &n.endpoints) {
            if endpoint_key(ep) == anchor {
                let suffix = endpoint_selection_label(ep);
                if !suffix.is_empty() {
                    taps.insert(suffix, ep.clone());
                }
            }
        }
        for key in module.layout.labels.keys() {
            let Some(suffix) = key.strip_prefix(&placement) else {
                continue;
            };
            let Some(spec) = suffix.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
                continue;
            };
            let selection = match spec.split_once(':') {
                Some((a, b)) => match (a.parse(), b.parse()) {
                    (Ok(start), Ok(end)) if start <= end && end < port.width => {
                        PortSelection::Range { start, end }
                    }
                    _ => continue,
                },
                None => match spec.parse() {
                    Ok(index) if index < port.width => PortSelection::Bit { index },
                    _ => continue,
                },
            };
            let endpoint = match instance {
                Some(i) => NetEndpoint::InstancePort {
                    instance_id: i.into(),
                    port_id: id.clone(),
                    selection,
                },
                None => NetEndpoint::ModulePort {
                    port_id: id.clone(),
                    selection,
                },
            };
            if endpoint_selection_label(&endpoint) == suffix {
                taps.insert(suffix.to_owned(), endpoint);
            }
        }
        if taps.is_empty() {
            views.push(port);
            continue;
        }
        // A legacy unsuffixed placement is unambiguous for one selected tap.
        if taps.len() == 1 {
            if let Some(point) = module.layout.labels.get(&placement) {
                let key = format!("{placement}{}", taps.keys().next().unwrap());
                if !placements.contains_key(&key) {
                    placements.to_mut().insert(key, point.clone());
                }
            }
        }
        // Keep numeric bit order for default (unplaced) taps.
        let mut taps: Vec<_> = taps.into_iter().collect();
        taps.sort_by_key(|(_, ep)| match ep {
            NetEndpoint::ModulePort { selection, .. }
            | NetEndpoint::InstancePort { selection, .. } => match selection {
                PortSelection::Bit { index } => *index,
                PortSelection::Range { start, .. } => *start,
                PortSelection::Whole => 0,
            },
            _ => 0,
        });
        for (suffix, ep) in taps {
            let mut view = port.clone();
            view.id.push_str(&suffix);
            // A literal ID such as "P[1]" is never a selection on "P".
            if ports.iter().any(|other| other.id == view.id) {
                continue;
            }
            view.name.push_str(&suffix);
            view.width = ep
                .expand_port_bits(port.width)
                .map_or(1, |bits| bits.len() as u32);
            selected.insert(endpoint_link_key(&ep), ep);
            views.push(view);
        }
    }
    views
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
/// sheet: `[0]`, `[0:7]`, or nothing for the whole port.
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
pub(crate) fn endpoint_link_key(endpoint: &NetEndpoint) -> String {
    format!(
        "{}{}",
        endpoint_key(endpoint),
        endpoint_selection_label(endpoint)
    )
}

/// Fall back to the unsplit port for legacy links without a dedicated tap.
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
    let mut label_placements = std::borrow::Cow::Borrowed(&module.layout.labels);
    let page = module.layout.page.as_ref();

    // Component pins as the placed sheet knows them.
    let mut anchors: HashMap<String, (f64, f64)> = HashMap::new();
    for pin in &sheet.pins {
        anchors.insert(format!("component:{}", pin.token), (pin.x, pin.y));
    }

    // Which net each endpoint belongs to, so a drawn line can be named.
    let mut net_of_endpoint: HashMap<String, &str> = HashMap::new();
    for net in &module.nets {
        for endpoint in &net.endpoints {
            net_of_endpoint.insert(endpoint_link_key(endpoint), net.name.as_str());
        }
    }

    let mut selected_endpoints = HashMap::new();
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
            let ports = drawing_ports(
                child.map_or(&[], |c| c.ports.as_slice()),
                module,
                Some(&instance.id),
                &mut selected_endpoints,
                &mut label_placements,
            );
            let left_ports: Vec<&ModulePort> =
                ports.iter().filter(|p| port_side(p) == "left").collect();
            let right_ports: Vec<&ModulePort> =
                ports.iter().filter(|p| port_side(p) == "right").collect();
            let width = snap(f64::max(
                DEFAULT_INSTANCE_WIDTH,
                placement.map(|p| p.width).unwrap_or(DEFAULT_INSTANCE_WIDTH),
            ));
            // A complete explicit port layout can use both edges even when
            // the default direction would put every pin on the left.
            let explicit: Option<Vec<_>> = ports
                .iter()
                .map(|p| label_placements.get(&format!("instance-port:{}:{}", instance.id, p.id)))
                .collect();
            // Offsets strictly between the corners at y=0 / saved height
            // represent horizontal edges. Side offsets keep their legacy meaning.
            let edge = |p: &WirePoint| {
                if p.x >= PORT_EDGE_MARGIN && p.x <= width - PORT_EDGE_MARGIN {
                    if p.y == 0.0 {
                        return Some("top");
                    }
                    if placement
                        .is_some_and(|b| b.height >= DEFAULT_INSTANCE_MIN_HEIGHT && p.y == b.height)
                    {
                        return Some("bottom");
                    }
                }
                None
            };
            let required_height = match explicit {
                Some(points) => points
                    .iter()
                    .filter(|p| edge(p).is_none())
                    .map(|p| p.y + PORT_EDGE_MARGIN)
                    .fold(0., f64::max),
                None => (left_ports.len().max(right_ports.len()) + 2) as f64 * PORT_PITCH,
            };
            let height = snap(f64::max(
                DEFAULT_INSTANCE_MIN_HEIGHT,
                f64::max(placement.map(|p| p.height).unwrap_or(0.0), required_height),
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
                        Some(offset) if edge(offset).is_some() => edge(offset).unwrap(),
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
                    let port_x = match side {
                        "left" => x,
                        "right" => x + width,
                        _ => x + snap(moved.unwrap().x),
                    };
                    let port_y = match moved {
                        _ if side == "top" => y,
                        _ if side == "bottom" => y + height,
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
                    let key = format!("instance:{}:{}", instance.id, port.id);
                    let connected = net_of_endpoint.contains_key(&key);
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
    let terminals: Vec<HierarchyTerminalDto> = drawing_ports(
        &module.ports,
        module,
        None,
        &mut selected_endpoints,
        &mut label_placements,
    )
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
        let anchor = format!("module:{}", port.id);
        let net_name = net_of_endpoint.get(&anchor).map(|s| s.to_string());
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
            anchors.get(a).or_else(|| anchors.get(link_key_anchor(a))),
            anchors.get(b).or_else(|| anchors.get(link_key_anchor(b))),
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
        selected_endpoints,
        instances,
        terminals,
        routes,
        pin_labels,
        net_labels,
        boxes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad_symbol::SymbolPin;
    use core_rs::{
        HierarchicalNet, ModuleInstance, ModuleInstancePlacement, ModulePort, PortDirection,
        Project, SchematicModule, SignalType,
    };

    fn module_port(id: &str, direction: PortDirection) -> ModulePort {
        ModulePort {
            id: id.to_string(),
            name: id.to_string(),
            direction,
            signal_type: SignalType::Digital,
            width: 1,
            required: false,
            description: None,
        }
    }

    fn two_pin_graphic() -> SymbolGraphic {
        SymbolGraphic {
            name: "Device:R".to_string(),
            symbol_name: None,
            reference: Some("R".to_string()),
            footprint: None,
            primitives: vec![],
            pins: vec![
                SymbolPin {
                    x: -3.81,
                    y: 0.0,
                    angle: 0.0,
                    length: 1.27,
                    number: "1".to_string(),
                    name: Some("~".to_string()),
                    pin_type: None,
                },
                SymbolPin {
                    x: 3.81,
                    y: 0.0,
                    angle: 180.0,
                    length: 1.27,
                    number: "2".to_string(),
                    name: Some("~".to_string()),
                    pin_type: None,
                },
            ],
            units: vec![],
        }
    }

    fn child_module() -> SchematicModule {
        SchematicModule {
            id: "module-child".to_string(),
            name: "Child".to_string(),
            interface_version: 1,
            description: None,
            ports: vec![
                module_port("in", PortDirection::Input),
                module_port("out", PortDirection::Output),
            ],
            components: vec![],
            instances: vec![],
            nets: vec![],
            layout: Default::default(),
        }
    }

    fn project_with_hierarchy() -> Project {
        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        project
            .schematic
            .modules
            .insert("module-child".to_string(), child_module());
        let parent = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        let mut power_in = module_port("in", PortDirection::Input);
        power_in.signal_type = SignalType::Power;
        parent.ports.push(power_in);
        parent.instances.push(ModuleInstance {
            id: "inst-1".to_string(),
            refdes: "U1".to_string(),
            module_id: "module-child".to_string(),
            expected_interface_version: 1,
            parameters: Default::default(),
        });
        parent.layout.instances.insert(
            "inst-1".to_string(),
            ModuleInstancePlacement {
                x: 300.0,
                y: 200.0,
                width: 200.0,
                height: 120.0,
            },
        );
        parent.nets.push(HierarchicalNet {
            name: "SIG".to_string(),
            endpoints: vec![
                NetEndpoint::InstancePort {
                    instance_id: "inst-1".to_string(),
                    port_id: "out".to_string(),
                    selection: Default::default(),
                },
                NetEndpoint::ModulePort {
                    port_id: "in".to_string(),
                    selection: Default::default(),
                },
            ],
        });
        // The line the operator drew between them; nothing is derived.
        parent
            .layout
            .wire_links
            .insert(core_rs::wire_link("instance:inst-1:out", "module:in"));
        project
    }

    #[test]
    fn horizontal_ports_resolve_against_saved_edges_without_growing_the_block() {
        let mut project = project_with_hierarchy();
        let id = project.schematic.top_module_id.clone();
        let parent = project.schematic.modules.get_mut(&id).unwrap();
        for (name, y) in [("in", 0.), ("out", 120.)] {
            parent.layout.labels.insert(
                format!("instance-port:inst-1:{name}"),
                WirePoint { x: 100., y },
            );
        }
        let sheet = build_module_hierarchy_sheet(&project, &id, &HashMap::new(), 1600.).unwrap();
        let b = &sheet.instances[0];
        assert_eq!(b.height, 120.);
        assert!(b
            .ports
            .iter()
            .any(|p| p.side == "top" && p.x == b.x + 100. && p.y == b.y));
        assert!(b
            .ports
            .iter()
            .any(|p| p.side == "bottom" && p.x == b.x + 100. && p.y == b.y + b.height));
    }
    #[test]
    fn builds_instances_terminals_routes_and_boxes() {
        let project = project_with_hierarchy();
        let model = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");
        assert_eq!(model.instances.len(), 1);
        let instance = &model.instances[0];
        assert_eq!(instance.refdes, "U1");
        assert_eq!(instance.ports.len(), 2);
        let out = instance
            .ports
            .iter()
            .find(|port| port.port.id == "out")
            .expect("out port");
        assert_eq!(out.side, "right");
        assert_eq!(out.x, instance.x + instance.width);
        assert!(out.connected);
        assert_eq!(model.terminals.len(), 1);
        assert_eq!(model.terminals[0].port.id, "in");
        assert_eq!(model.routes.len(), 1);
        assert_eq!(model.routes[0].key, "hier-link:0");
        assert_eq!(model.routes[0].name, "SIG");
        assert_eq!(model.boxes.len(), 1);
        assert_eq!(model.boxes[0].left, instance.x);
    }

    /// A hierarchical label dropped on a pin: the tool adds a digital module
    /// port and joins it to the pin's net. The terminal it places is on the
    /// sheet, the pin is on the sheet, and the wire between them has to be
    /// drawn — that is the whole point of dropping the label on the pin.
    #[test]
    fn wires_a_hierarchical_label_to_the_pin_it_was_dropped_on() {
        use crate::kicad_symbol::SymbolPin;
        use core_rs::{Component, SymbolPlacement};

        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        top.components.push(Component {
            id: "r1".to_string(),
            refdes: "R1".to_string(),
            value: "10k".to_string(),
            footprint_ref: None,
            symbol_ref: Some("Device:R".to_string()),
        });
        top.layout.components.insert(
            "r1".to_string(),
            SymbolPlacement {
                x: 400.0,
                y: 300.0,
                rotation: 0.0,
            },
        );
        // Exactly what `labelPinAsModulePort` posts: a digital input port…
        top.ports.push(module_port("SWIO", PortDirection::Input));
        // …joined to the clicked pin on a net named after it.
        top.nets.push(HierarchicalNet {
            name: "SWIO".to_string(),
            endpoints: vec![
                NetEndpoint::ComponentPin {
                    component_id: "r1".to_string(),
                    pin: "1".to_string(),
                },
                NetEndpoint::ModulePort {
                    port_id: "SWIO".to_string(),
                    selection: Default::default(),
                },
            ],
        });
        // …and dropped next to the pin, not at the sheet edge.
        top.layout.labels.insert(
            "module-port:SWIO".to_string(),
            core_rs::WirePoint { x: 360.0, y: 300.0 },
        );
        top.layout
            .wire_links
            .insert(core_rs::wire_link("module:SWIO", "component:r1:1"));

        let graphics = HashMap::from([(
            "Device:R".to_string(),
            SymbolGraphic {
                name: "Device:R".to_string(),
                symbol_name: None,
                reference: Some("R".to_string()),
                footprint: None,
                primitives: vec![],
                pins: vec![SymbolPin {
                    x: -3.81,
                    y: 0.0,
                    angle: 0.0,
                    length: 1.27,
                    number: "1".to_string(),
                    name: Some("~".to_string()),
                    pin_type: None,
                }],
                units: vec![],
            },
        )]);

        let model = build_module_hierarchy_sheet(&project, "module-top", &graphics, 1600.0)
            .expect("hierarchy sheet");
        assert_eq!(
            model.terminals.len(),
            1,
            "the port terminal is on the sheet"
        );
        assert_eq!(
            model.routes.len(),
            1,
            "a wire runs from the terminal to the pin it was dropped on"
        );
        assert_eq!(model.routes[0].name, "SWIO");
    }

    #[test]
    fn resolves_pin_bound_hierarchy_label_geometry_on_the_server() {
        use core_rs::{Component, SymbolPlacement};

        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        top.components.push(Component {
            id: "r1".to_string(),
            refdes: "R1".to_string(),
            value: "10k".to_string(),
            footprint_ref: None,
            symbol_ref: Some("Device:R".to_string()),
        });
        top.layout.components.insert(
            "r1".to_string(),
            SymbolPlacement {
                x: 320.0,
                y: 240.0,
                rotation: 0.0,
            },
        );
        top.ports.push(module_port("IO", PortDirection::Input));
        top.nets.push(HierarchicalNet {
            name: "SENSE".to_string(),
            endpoints: vec![
                NetEndpoint::ComponentPin {
                    component_id: "r1".to_string(),
                    pin: "1".to_string(),
                },
                NetEndpoint::ModulePort {
                    port_id: "IO".to_string(),
                    selection: Default::default(),
                },
            ],
        });
        let graphics = HashMap::from([("Device:R".to_string(), two_pin_graphic())]);

        let model = build_module_hierarchy_sheet(&project, "module-top", &graphics, 1600.0)
            .expect("hierarchy sheet");
        assert_eq!(model.pin_labels.len(), 1);
        let label = &model.pin_labels[0];
        assert_eq!(label.key, "hier-label:SENSE:r1:1");
        assert_eq!(label.pin, "r1:1");
        assert_eq!(label.x, label.default_x);
        assert_eq!(label.y, label.default_y);
        assert_eq!(label.anchor, "end");
        assert!(label.connected);
        let dto = serde_json::to_value(&model).expect("hierarchy DTO serializes");
        assert_eq!(dto["pin_labels"][0]["pin"], "r1:1");
        assert_eq!(dto["pin_labels"][0]["default_x"], label.default_x);
        assert_eq!(dto["pin_labels"][0]["connected"], true);

        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("top");
        top.layout.labels.insert(
            label.key.clone(),
            core_rs::WirePoint {
                x: label.default_x + 80.0,
                y: label.default_y + 40.0,
            },
        );
        let moved = build_module_hierarchy_sheet(&project, "module-top", &graphics, 1600.0)
            .expect("hierarchy sheet");
        assert!(!moved.pin_labels[0].connected);
        assert_eq!(moved.pin_labels[0].x, label.default_x + 80.0);
    }

    /// A net label standing on its own, wired to a hierarchical label: the two
    /// endpoints of the connection are a module terminal and a name on the
    /// sheet, and the line between them is what says they are one net.
    #[test]
    fn wires_a_free_standing_net_label_to_a_module_terminal() {
        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        top.ports.push(module_port("SWIO", PortDirection::Input));
        top.nets.push(HierarchicalNet {
            // The net carries the label's name, not the port's — the label is
            // what names a net, so joining the two adopts VBUS.
            name: "VBUS".to_string(),
            endpoints: vec![NetEndpoint::ModulePort {
                port_id: "SWIO".to_string(),
                selection: Default::default(),
            }],
        });
        // The terminal was placed, so it is wired rather than drawn as a name…
        top.layout.labels.insert(
            "module-port:SWIO".to_string(),
            core_rs::WirePoint { x: 400.0, y: 300.0 },
        );
        // …and the label stands on its own further along the sheet, recorded as
        // wired to the terminal, which is what draws the line.
        top.layout.labels.insert(
            "netlabel:0:VBUS".to_string(),
            core_rs::WirePoint { x: 600.0, y: 300.0 },
        );
        top.layout
            .wire_links
            .insert(core_rs::wire_link("netlabel:0:VBUS", "module:SWIO"));

        let model = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");

        assert_eq!(model.net_labels.len(), 1);
        assert_eq!(model.net_labels[0].net, "VBUS");
        assert!(model.net_labels[0].connected, "its net has the port on it");
        assert_eq!(model.routes.len(), 1, "one wire, terminal to label");
        let route = &model.routes[0];
        assert_eq!(route.name, "VBUS");
        assert_eq!((route.x1, route.y1), (400.0, 300.0));
        assert_eq!((route.x2, route.y2), (600.0, 300.0));
    }

    /// A second label of the same name is a connection by name, the way a
    /// reader already understands a label — not another line to draw.
    #[test]
    fn further_labels_of_one_net_join_by_name_without_another_wire() {
        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        top.ports.push(module_port("SWIO", PortDirection::Input));
        top.nets.push(HierarchicalNet {
            name: "VBUS".to_string(),
            endpoints: vec![NetEndpoint::ModulePort {
                port_id: "SWIO".to_string(),
                selection: Default::default(),
            }],
        });
        top.layout.labels.insert(
            "module-port:SWIO".to_string(),
            core_rs::WirePoint { x: 400.0, y: 300.0 },
        );
        for (index, x) in [(0, 600.0), (1, 900.0)] {
            top.layout.labels.insert(
                format!("netlabel:{index}:VBUS"),
                core_rs::WirePoint { x, y: 300.0 },
            );
            // Only the first is wired. The second carries the same name, which
            // is what joins it — a label does not need a line to be on a net.
            if index == 0 {
                top.layout.wire_links.insert(core_rs::wire_link(
                    format!("netlabel:{index}:VBUS"),
                    "module:SWIO",
                ));
            }
        }

        let model = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");

        assert_eq!(model.net_labels.len(), 2, "both are drawn");
        assert_eq!(
            model.routes.len(),
            1,
            "only the one that was drawn is a line"
        );
        assert_eq!(model.routes[0].x2, 600.0);
    }

    /// No record of what the operator wired the label to means no line. The
    /// alternative is to infer one, and every inference answers a question
    /// nobody asked: the line ends up somewhere the operator never drew it.
    #[test]
    fn a_label_with_no_recorded_anchor_gets_no_wire() {
        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        top.ports.push(module_port("SWIO", PortDirection::Input));
        top.nets.push(HierarchicalNet {
            name: "VBUS".to_string(),
            endpoints: vec![NetEndpoint::ModulePort {
                port_id: "SWIO".to_string(),
                selection: Default::default(),
            }],
        });
        top.layout.labels.insert(
            "module-port:SWIO".to_string(),
            core_rs::WirePoint { x: 400.0, y: 300.0 },
        );
        top.layout.labels.insert(
            "netlabel:0:VBUS".to_string(),
            core_rs::WirePoint {
                x: 1000.0,
                y: 700.0,
            },
        );

        let model = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");
        assert_eq!(model.net_labels.len(), 1, "the label is still drawn");
        assert_eq!(
            model.routes.len(),
            0,
            "but nothing is invented to join it to"
        );
    }

    /// A label placed with nothing on its net yet is still on the drawing —
    /// it has to be, or there would be nothing to pick up and wire.
    #[test]
    fn an_unwired_net_label_is_drawn_and_reports_itself_unconnected() {
        let mut project = Project {
            id: "p".to_string(),
            name: "p".to_string(),
            ..Project::default()
        };
        project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists")
            .layout
            .labels
            .insert(
                "netlabel:0:VBUS".to_string(),
                core_rs::WirePoint { x: 600.0, y: 300.0 },
            );

        let model = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");

        assert_eq!(model.net_labels.len(), 1);
        assert!(!model.net_labels[0].connected);
        assert_eq!(model.routes.len(), 0);
    }

    #[test]
    fn a_net_label_marker_tracks_its_own_authored_geometry() {
        let mut project = project_with_hierarchy();
        let top = project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists");
        // SIG is already a populated net in this fixture. The free label is
        // nevertheless open until its own anchor is placed on a wire or pin.
        top.layout.labels.insert(
            "netlabel:0:SIG".to_string(),
            core_rs::WirePoint {
                x: 1000.0,
                y: 700.0,
            },
        );

        let open = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");
        assert!(!open.net_labels[0].connected);

        project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists")
            .layout
            .wires
            .push(core_rs::SchematicWire {
                id: "wire-to-label".to_string(),
                points: vec![
                    core_rs::WirePoint { x: 880.0, y: 700.0 },
                    core_rs::WirePoint {
                        x: 1000.0,
                        y: 700.0,
                    },
                ],
            });
        let connected =
            build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
                .expect("hierarchy sheet");
        assert!(connected.net_labels[0].connected);

        project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists")
            .layout
            .wires
            .clear();
        let reopened =
            build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
                .expect("hierarchy sheet");
        assert!(!reopened.net_labels[0].connected);
    }

    /// The key has to survive a net name that itself contains a colon, and it
    /// must not swallow the pin-bound `label:` entries sitting beside it.
    #[test]
    fn only_indexed_netlabel_keys_are_read_as_free_standing_labels() {
        assert_eq!(net_label_name("netlabel:0:VBUS"), Some("VBUS"));
        assert_eq!(net_label_name("netlabel:12:BUS:0"), Some("BUS:0"));
        assert_eq!(net_label_name("label:VBUS:cmp-r1:1"), None);
        assert_eq!(net_label_name("module-port:SWIO"), None);
        assert_eq!(net_label_name("netlabel:VBUS"), None);
        assert_eq!(net_label_name("netlabel:0:"), None);
    }

    #[test]
    fn instances_snap_to_grid_and_fall_back_when_unplaced() {
        let mut project = project_with_hierarchy();
        project
            .schematic
            .modules
            .get_mut("module-top")
            .expect("implicit top exists")
            .layout
            .instances
            .clear();
        let model = build_module_hierarchy_sheet(&project, "module-top", &HashMap::new(), 1600.0)
            .expect("hierarchy sheet");
        let instance = &model.instances[0];
        assert_eq!(instance.x % 20.0, 0.0);
        assert_eq!(instance.y % 20.0, 0.0);
        assert_eq!(instance.x, 180.0);
        assert_eq!(instance.y, 160.0);
    }
}
