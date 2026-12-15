//! The schematic sheet as it is drawn: symbols placed from the project layout,
//! their pin points, and the wires routed between them. Building this
//! server-side is what lets the design checker reason about the drawing (and
//! not only the netlist), and lets agents over MCP see the same result the
//! editor shows.

pub mod arrange;
pub mod check;
pub mod connectivity;
pub mod functional;
pub mod hierarchy;
pub mod layout;
pub mod migrate;
pub mod router;
pub mod symbol_units;
#[cfg(test)]
mod tests;

pub use hierarchy::build_module_hierarchy_sheet;

use serde::Serialize;

/// Width of the schematic canvas the editor draws, used to place the module's
/// edge terminals when the sheet has no page set.
pub const SCHEMATIC_WIDTH: f64 = 1600.0;

use crate::kicad_symbol::SymbolGraphic;
use core_rs::{
    Project, SchematicLayout, SchematicWire, SheetAnnotation, SymbolPlacement, WirePoint,
};
use layout::{layout_bounds_at, pin_point, BoundsBox, ComponentLayout};
use router::{route_net_line, NetLine, Point, RoutedWire};
use std::collections::HashMap;

pub struct SheetComponent {
    pub id: String,
    pub view_id: String,
    pub refdes: String,
    pub layout: ComponentLayout,
    /// Absent while the component has not been placed on the sheet.
    pub placement: Option<SymbolPlacement>,
    pub bounds: Option<BoundsBox>,
    /// Power ports connect by name, KiCad-style, and are drawn without wires.
    pub is_power_port: bool,
}

#[derive(Clone)]
pub struct SheetPin {
    /// Stable electrical-anchor token. Component pins use
    /// "<component_id>:<pin_number>"; the connectivity solver may also add
    /// hierarchy endpoint tokens that do not belong to a symbol body.
    pub token: String,
    pub x: f64,
    pub y: f64,
}

/// How far a label's stub runs out of its pin before the text starts. One grid
/// step: long enough to read as a connection leaving the pin, short enough that
/// it never reaches anything else.
pub const LABEL_STUB: f64 = router::SCHEMATIC_GRID;

/// A net name written at a pin, with the short stub that carries it out of the
/// symbol. This is the alternative to a wire: the pin is connected, and the
/// reader follows the name instead of a line across the sheet.
pub struct SheetLabel {
    /// Stable key, so an operator-moved label keeps its position.
    pub key: String,
    pub net: String,
    /// The pin it names, as the netlist writes it.
    pub pin: String,
    /// The pin itself, where the stub starts.
    pub pin_x: f64,
    pub pin_y: f64,
    /// End of the stub, where the text is anchored.
    pub x: f64,
    pub y: f64,
    /// Unit vector the stub runs along, so the text can be oriented and
    /// anchored away from the symbol.
    pub dx: f64,
    pub dy: f64,
    /// The stub as it is actually drawn: the pin, any corners, then the text
    /// anchor. Always axis-aligned. A label left where the sheet put it is one
    /// straight run, but an operator may drag the text anywhere — and a stub
    /// drawn straight to it would be a diagonal, which is not how a schematic
    /// is wired.
    pub points: Vec<Point>,
}

/// Route a label's stub from its pin to where the text sits, in horizontal and
/// vertical runs only.
///
/// The stub always leaves along the pin — a lead that starts sideways reads as
/// though it belongs to a different pin — and only then turns to reach the
/// text. That gives one straight run when the text is still out in front of the
/// pin, an L once it has been dragged off that axis, and a Z when it has been
/// dragged back behind the pin.
fn label_stub_points(pin: Point, outward: Point, target: Point) -> Vec<Point> {
    let horizontal = outward.x.abs() > outward.y.abs();
    // How far past the pin the text sits, along the direction the pin points.
    let along = if horizontal {
        (target.x - pin.x) * outward.x.signum()
    } else {
        (target.y - pin.y) * outward.y.signum()
    };
    // Never turn before clearing the pin, or the corner lands on the symbol.
    let lead = along.max(LABEL_STUB);
    let corner = Point {
        x: if horizontal {
            pin.x + outward.x.signum() * lead
        } else {
            pin.x
        },
        y: if horizontal {
            pin.y
        } else {
            pin.y + outward.y.signum() * lead
        },
    };

    let mut points = vec![pin, corner];
    if horizontal {
        if (target.y - corner.y).abs() > f64::EPSILON {
            points.push(Point {
                x: corner.x,
                y: target.y,
            });
        }
    } else if (target.x - corner.x).abs() > f64::EPSILON {
        points.push(Point {
            x: target.x,
            y: corner.y,
        });
    }
    points.push(target);

    // Drop the corners a straight run does not need, so a label still sitting
    // where the sheet put it is drawn as the single segment it is.
    let mut simplified: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        if let Some(last) = simplified.last() {
            if (last.x - point.x).abs() <= f64::EPSILON && (last.y - point.y).abs() <= f64::EPSILON
            {
                continue;
            }
        }
        if simplified.len() >= 2 {
            let a = simplified[simplified.len() - 2];
            let b = simplified[simplified.len() - 1];
            let collinear_x =
                (a.x - b.x).abs() <= f64::EPSILON && (b.x - point.x).abs() <= f64::EPSILON;
            let collinear_y =
                (a.y - b.y).abs() <= f64::EPSILON && (b.y - point.y).abs() <= f64::EPSILON;
            if collinear_x || collinear_y {
                simplified.pop();
            }
        }
        simplified.push(point);
    }
    simplified
}

pub struct Sheet {
    pub components: Vec<SheetComponent>,
    pub pins: Vec<SheetPin>,
    /// Placed symbol bounds. Not serialized: the server uses them when an
    /// intent such as MCP's "connect these pins" needs an initial wire route.
    pub boxes: Vec<BoundsBox>,
    pub wires: Vec<RoutedWire>,
    pub labels: Vec<SheetLabel>,
}

/// The sheet as the editor needs to draw it.
///
/// Cell geometry is given per component in its own coordinates, so the editor
/// can translate and rotate a symbol while it is being dragged without asking
/// again — placement is the one thing it may decide moment to moment. Wire
/// routes are given fully resolved, because working out where a wire runs is
/// not a rendering decision.
pub mod dto {
    use serde::Serialize;

    #[derive(Debug, Serialize)]
    pub struct SheetPinDto {
        pub number: String,
        /// Pin name as the library spells it (editor normalizes "~" to none).
        pub name: String,
        /// Position within the symbol's cell, before placement and rotation.
        pub x: f64,
        pub y: f64,
        /// Where the pin's stub meets the body, giving the direction it points.
        pub inner_x: f64,
        pub inner_y: f64,
    }

    #[derive(Debug, Serialize)]
    pub struct SheetPinAnchorDto {
        pub pin: String,
        pub component_id: String,
        pub view_id: String,
        pub x: f64,
        pub y: f64,
        /// Symbol placement used by the server. The editor may use only the
        /// temporary drag delta against this position before refreshing.
        pub placement_x: f64,
        pub placement_y: f64,
        /// Server-derived connectivity/display state for this exact pin.
        pub connected: bool,
        pub net_name: Option<String>,
    }

    #[derive(Debug, Serialize)]
    pub struct SheetSymbolDto {
        pub width: f64,
        pub height: f64,
        /// Point the symbol rotates about.
        pub cx: f64,
        pub cy: f64,
        /// True when the library has no graphic for it: the editor draws a
        /// placeholder, and there are no pins to wire.
        pub unresolved: bool,
        pub pins: Vec<SheetPinDto>,
        /// The symbol's primitives scaled into this cell, so the editor draws
        /// them from here instead of re-deriving the transform.
        pub primitives: Vec<super::layout::CellPrimitive>,
    }

    #[derive(Debug, Serialize)]
    pub struct SheetWireDto {
        pub key: String,
        pub net: String,
        /// `true` means the points are an authored electrical object, not a
        /// route generated from the older netlist representation.
        pub authored: bool,
        /// Pins the wire connects, as the netlist names them.
        pub from_pin: String,
        pub to_pin: String,
        pub points: Vec<[f64; 2]>,
    }

    /// A server-derived electrical junction. The canvas draws this marker but
    /// never infers connectivity from overlapping SVG paths.
    #[derive(Debug, Serialize)]
    pub struct SheetJunctionDto {
        pub key: String,
        pub net: String,
        pub x: f64,
        pub y: f64,
    }

    /// Server-derived contacts between non-electrical wire annotations and
    /// sheet anchors. They affect only the open/closed drawing marker; they
    /// never participate in the netlist until a command realizes the wire.
    #[derive(Debug, Serialize)]
    pub struct AnnotationContactDto {
        pub pins: Vec<String>,
        pub label_keys: Vec<String>,
    }

    /// A net name drawn at a pin, in place of a wire.
    #[derive(Debug, Serialize)]
    pub struct SheetLabelDto {
        pub key: String,
        pub net: String,
        pub pin: String,
        /// The stub, from the pin outward.
        pub pin_x: f64,
        pub pin_y: f64,
        pub x: f64,
        pub y: f64,
        /// Direction the stub runs, for orienting and anchoring the text.
        pub dx: f64,
        pub dy: f64,
        /// The stub as drawn: pin, corners, text anchor — axis-aligned
        /// throughout, so a label dragged off its pin's axis is still wired
        /// like a schematic and not joined by a diagonal.
        pub points: Vec<[f64; 2]>,
    }

    #[derive(Debug, Serialize)]
    pub struct SheetDto {
        /// Keyed by component id.
        pub symbols: std::collections::BTreeMap<String, SheetSymbolDto>,
        pub wires: Vec<SheetWireDto>,
        pub junctions: Vec<SheetJunctionDto>,
        pub labels: Vec<SheetLabelDto>,
    }
}

/// The sheet response the editor fetches: the flat symbols/wires (what the
/// components draw) plus the hierarchy layout (instances, terminals, routes,
/// boxes) for the module currently open. Both are owned by the backend.
#[derive(Debug, Serialize)]
pub struct SheetResponseDto {
    /// Keyed by component id.
    pub symbols: std::collections::BTreeMap<String, dto::SheetSymbolDto>,
    pub wires: Vec<dto::SheetWireDto>,
    pub junctions: Vec<dto::SheetJunctionDto>,
    pub annotation_contacts: Vec<dto::AnnotationContactDto>,
    pub labels: Vec<dto::SheetLabelDto>,
    /// Absolute anchors resolved from the same sheet as wires and ERC.
    pub pin_anchors: Vec<dto::SheetPinAnchorDto>,
    pub hierarchy: Option<hierarchy::HierarchySheetDto>,
}

pub fn sheet_response_dto(
    sheet: &Sheet,
    hierarchy: Option<hierarchy::HierarchySheetDto>,
) -> SheetResponseDto {
    let flat = sheet_dto(sheet);
    SheetResponseDto {
        symbols: flat.symbols,
        wires: flat.wires,
        junctions: flat.junctions,
        annotation_contacts: Vec::new(),
        labels: flat.labels,
        pin_anchors: sheet
            .pins
            .iter()
            .filter_map(|pin| {
                let component_id = pin.token.split(':').next()?.to_string();
                let owner = sheet.component_for_pin(&pin.token)?;
                let placement = owner.placement.as_ref()?;
                Some(dto::SheetPinAnchorDto {
                    pin: pin.token.clone(),
                    component_id,
                    view_id: owner.view_id.clone(),
                    x: pin.x,
                    y: pin.y,
                    placement_x: placement.x,
                    placement_y: placement.y,
                    connected: false,
                    net_name: None,
                })
            })
            .collect(),
        hierarchy,
    }
}

fn point_on_annotation(point: Point, points: &[WirePoint], tolerance: f64) -> bool {
    points.windows(2).any(|pair| {
        let a = Point {
            x: pair[0].x,
            y: pair[0].y,
        };
        let b = Point {
            x: pair[1].x,
            y: pair[1].y,
        };
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length_squared = dx * dx + dy * dy;
        if length_squared <= f64::EPSILON {
            return (point.x - a.x).hypot(point.y - a.y) <= tolerance;
        }
        let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared).clamp(0.0, 1.0);
        let nearest = Point {
            x: a.x + t * dx,
            y: a.y + t * dy,
        };
        (point.x - nearest.x).hypot(point.y - nearest.y) <= tolerance
    })
}

/// Contacts for annotation-only wires are resolved beside the sheet, not from
/// browser SVG paths. The half-grid label reach matches server realization;
/// pins remain exact so a nearby pencil line cannot quietly look electrical.
pub fn annotation_contacts(
    sheet: &Sheet,
    layout: &SchematicLayout,
) -> Vec<dto::AnnotationContactDto> {
    layout
        .annotations
        .values()
        .filter_map(|annotation| {
            let SheetAnnotation::Wire { points, .. } = annotation else {
                return None;
            };
            let pins = sheet
                .pins
                .iter()
                .filter_map(|pin| {
                    point_on_annotation(Point { x: pin.x, y: pin.y }, points, 0.5)
                        .then_some(pin.token.clone())
                })
                .collect();
            let label_keys = layout
                .labels
                .iter()
                .filter_map(|(key, label)| {
                    point_on_annotation(
                        Point {
                            x: label.x,
                            y: label.y,
                        },
                        points,
                        10.0,
                    )
                    .then_some(key.clone())
                })
                .collect();
            Some(dto::AnnotationContactDto { pins, label_keys })
        })
        .collect()
}

/// Serialize a resolved sheet for the editor.
pub fn sheet_dto(sheet: &Sheet) -> dto::SheetDto {
    let symbols = sheet
        .components
        .iter()
        .map(|component| {
            (
                component.view_id.clone(),
                dto::SheetSymbolDto {
                    width: component.layout.width,
                    height: component.layout.height,
                    cx: component.layout.cx,
                    cy: component.layout.cy,
                    unresolved: component.layout.unresolved,
                    pins: component
                        .layout
                        .pins
                        .iter()
                        .map(|pin| dto::SheetPinDto {
                            number: pin.number.clone(),
                            name: pin.name.clone(),
                            x: pin.x,
                            y: pin.y,
                            inner_x: pin.inner_x,
                            inner_y: pin.inner_y,
                        })
                        .collect(),
                    primitives: component.layout.primitives.clone(),
                },
            )
        })
        .collect();

    let wires = sheet
        .wires
        .iter()
        .map(|wire| dto::SheetWireDto {
            key: wire.key.clone(),
            net: wire.name.clone(),
            authored: wire.authored,
            from_pin: wire.from_pin.clone(),
            to_pin: wire.to_pin.clone(),
            points: wire.points.iter().map(|point| [point.x, point.y]).collect(),
        })
        .collect();

    let junctions = sheet_junction_dtos(&sheet.wires);

    let labels = sheet
        .labels
        .iter()
        .map(|label| dto::SheetLabelDto {
            key: label.key.clone(),
            net: label.net.clone(),
            pin: label.pin.clone(),
            pin_x: label.pin_x,
            pin_y: label.pin_y,
            x: label.x,
            y: label.y,
            dx: label.dx,
            dy: label.dy,
            points: label
                .points
                .iter()
                .map(|point| [point.x, point.y])
                .collect(),
        })
        .collect();

    dto::SheetDto {
        symbols,
        wires,
        junctions,
        labels,
    }
}

const JUNCTION_TOLERANCE: f64 = 0.75;

fn junction_key(x: f64, y: f64) -> String {
    format!(
        "{}:{}",
        (x / JUNCTION_TOLERANCE).round() as i64,
        (y / JUNCTION_TOLERANCE).round() as i64
    )
}

fn close_to(a: Point, b: Point) -> bool {
    (a.x - b.x).hypot(a.y - b.y) <= JUNCTION_TOLERANCE
}

fn direction_from(from: Point, to: Point) -> &'static str {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            "e"
        } else {
            "w"
        }
    } else if dy >= 0.0 {
        "s"
    } else {
        "n"
    }
}

fn point_on_segment_interior(point: Point, a: Point, b: Point) -> bool {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f64::EPSILON {
        return false;
    }
    let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared;
    if !(0.01..=0.99).contains(&t) {
        return false;
    }
    let closest = Point {
        x: a.x + t * dx,
        y: a.y + t * dy,
    };
    close_to(point, closest)
}

/// Resolve junction markers from the exact wire geometry returned to clients.
/// A crossing alone has no candidate vertex and therefore remains an ordinary
/// crossing; only shared ends and explicit T/fan-out geometry become dots.
fn sheet_junction_dtos(wires: &[RoutedWire]) -> Vec<dto::SheetJunctionDto> {
    use std::collections::{BTreeMap, BTreeSet};

    let mut by_net: BTreeMap<&str, Vec<&RoutedWire>> = BTreeMap::new();
    for wire in wires.iter().filter(|wire| wire.points.len() >= 2) {
        by_net.entry(wire.name.as_str()).or_default().push(wire);
    }
    let mut junctions = Vec::new();
    for (net, routes) in by_net {
        if routes.len() < 2 {
            continue;
        }
        let mut candidates: BTreeMap<String, Point> = BTreeMap::new();
        for route in &routes {
            for point in &route.points {
                candidates.insert(junction_key(point.x, point.y), *point);
            }
        }
        for (point_key, candidate) in candidates {
            let mut termini = 0;
            let mut directions = BTreeSet::new();
            for route in &routes {
                let first = route.points[0];
                let last = *route.points.last().expect("two points");
                if close_to(first, candidate) || close_to(last, candidate) {
                    termini += 1;
                }
                for pair in route.points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let at_a = close_to(a, candidate);
                    let at_b = close_to(b, candidate);
                    if at_a && !at_b {
                        directions.insert(direction_from(a, b));
                    } else if at_b && !at_a {
                        directions.insert(direction_from(b, a));
                    } else if point_on_segment_interior(candidate, a, b) {
                        directions.insert(direction_from(candidate, a));
                        directions.insert(direction_from(candidate, b));
                    }
                }
            }
            if termini >= 2 || directions.len() >= 3 {
                junctions.push(dto::SheetJunctionDto {
                    key: format!("{net}-{point_key}"),
                    net: net.to_string(),
                    x: candidate.x,
                    y: candidate.y,
                });
            }
        }
    }
    junctions
}

impl Sheet {
    pub fn component(&self, component_id: &str) -> Option<&SheetComponent> {
        self.components
            .iter()
            .find(|component| component.id == component_id)
    }

    pub fn component_for_pin(&self, token: &str) -> Option<&SheetComponent> {
        let (id, number) = token.split_once(':')?;
        self.components
            .iter()
            .find(|c| c.id == id && c.layout.pins.iter().any(|p| p.number == number))
    }

    pub fn pin(&self, token: &str) -> Option<&SheetPin> {
        self.pins.iter().find(|pin| pin.token == token)
    }
}

/// A power port: the one-pin glyph that names a rail instead of being wired to
/// it. Judged from the resolved symbol, not from `symbol_ref` — a component
/// points at a library id (`power_gnd`), so testing the ref for a "power:"
/// prefix never matched anything and left every rail drawn as wires. This is
/// the same test the editor makes in `symbolGraphics.tsx`.
pub fn is_power_symbol(graphic: Option<&SymbolGraphic>) -> bool {
    let Some(graphic) = graphic else {
        return false;
    };
    let reference = graphic
        .reference
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    reference.starts_with("#PWR")
        || reference.starts_with("#FLG")
        || graphic
            .symbol_name
            .as_deref()
            .is_some_and(|name| name.starts_with("power:"))
        || graphic.name.starts_with("power:")
}

/// The rail a power port names. Its pin name when it has one, else the symbol's
/// own library name — never the slugified id, which loses the leading "+".
pub fn power_net_name(graphic: &SymbolGraphic) -> Option<String> {
    let pin_name = graphic
        .pins
        .first()
        .and_then(|pin| pin.name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "~");
    if let Some(name) = pin_name {
        return Some(name.to_string());
    }
    let name = graphic.symbol_name.as_deref()?.trim();
    let name = name.rsplit(':').next().unwrap_or(name);
    (!name.is_empty()).then(|| name.to_string())
}

/// A module drawn on its own sheet. Its components and the pin-to-pin part of
/// its nets are the same shapes the flat schematic uses, so the module is
/// flattened into that view and resolved by the same code — the editor gets one
/// answer whichever sheet it has open.
pub fn build_module_sheet(
    project: &Project,
    module_id: &str,
    graphics: &HashMap<String, SymbolGraphic>,
) -> Option<Sheet> {
    let module = project.schematic.modules.get(module_id)?;

    let mut view = Project {
        id: project.id.clone(),
        name: project.name.clone(),
        info: project.info.clone(),
        schematic: Default::default(),
        board: Default::default(),
        constraints: Default::default(),
        library: project.library.clone(),
        sourcing: project.sourcing.clone(),
        design_rules: project.design_rules.clone(),
        import_report: project.import_report.clone(),
        simulation: project.simulation.clone(),
    };
    view.schematic.components = module.components.clone();
    view.schematic.layout = module.layout.clone();
    view.schematic.nets = module
        .nets
        .iter()
        .map(|net| core_rs::Net {
            name: net.name.clone(),
            // Ports and instance ports are drawn by the hierarchy canvas, not
            // as pin-to-pin wires, so only component pins take part here.
            pins: net
                .endpoints
                .iter()
                .filter_map(|endpoint| match endpoint {
                    core_rs::NetEndpoint::ComponentPin { component_id, pin } => {
                        Some(format!("{}:{}", component_id, pin))
                    }
                    _ => None,
                })
                .collect(),
        })
        .collect();

    Some(build_sheet(&view, graphics))
}

/// Resolve the sheet a project draws, given the symbol geometry its components
/// use. Components without a placement contribute no pins or wires: they are
/// not on the sheet yet.
pub fn build_sheet(project: &Project, graphics: &HashMap<String, SymbolGraphic>) -> Sheet {
    let schematic = &project.schematic;
    let placements = &schematic.layout.components;

    let mut components: Vec<SheetComponent> = Vec::new();
    let mut pins: Vec<SheetPin> = Vec::new();
    let mut boxes: Vec<BoundsBox> = Vec::new();

    for component in &schematic.components {
        let symbol_ref = component.symbol_ref.as_deref();
        let graphic = layout::resolve_component_graphic(graphics, symbol_ref);
        for (view_id, refdes, component_layout) in
            symbol_units::views(component, &schematic.layout, graphic)
        {
            let placement = placements.get(&view_id).cloned();
            let rotation = placement
                .as_ref()
                .map(|value| layout::normalize_rotation(value.rotation))
                .unwrap_or(0.0);

            let bounds = placement
                .as_ref()
                .map(|placement| layout_bounds_at(placement, &component_layout, rotation));

            if let (Some(placement), Some(bounds)) = (placement.as_ref(), bounds) {
                boxes.push(bounds);
                for pin in &component_layout.pins {
                    let (x, y) = pin_point(placement, &component_layout, rotation, pin);
                    pins.push(SheetPin {
                        token: format!("{}:{}", component.id, pin.number),
                        x,
                        y,
                    });
                }
            }

            components.push(SheetComponent {
                id: component.id.clone(),
                view_id,
                refdes,
                layout: component_layout,
                placement,
                bounds,
                is_power_port: is_power_symbol(graphic),
            });
        }
    }

    let power_component_ids: Vec<&str> = components
        .iter()
        .filter(|component| component.is_power_port)
        .map(|component| component.id.as_str())
        .collect();
    let has_authored_wires = !schematic.layout.wires.is_empty();

    // Straight pin-to-pin connections, a star from each net's first pin —
    // unless the net is drawn as labels, in which case each pin gets a named
    // stub and no wire is drawn at all.
    let mut lines: Vec<NetLine> = Vec::new();
    let mut labels: Vec<SheetLabel> = Vec::new();
    for net in &schematic.nets {
        let touches_power = net.pins.iter().any(|pin| {
            let component_id = pin.split(':').next().unwrap_or_default();
            power_component_ids.contains(&component_id)
        });

        // Placed pins of this net, with the direction each one points.
        let points: Vec<(String, Point, Point)> = net
            .pins
            .iter()
            .filter_map(|token| {
                let (component_id, pin_number) = token.split_once(':')?;
                let component = components.iter().find(|candidate| {
                    candidate.id == component_id
                        && candidate
                            .layout
                            .pins
                            .iter()
                            .any(|p| p.number == pin_number.trim())
                })?;
                let placement = component.placement.as_ref()?;
                let rotation = layout::normalize_rotation(placement.rotation);
                let pin_number = pin_number.trim();
                let pin = component
                    .layout
                    .pins
                    .iter()
                    .find(|candidate| candidate.number == pin_number)
                    .or_else(|| component.layout.pins.first())?;
                let (x, y) = pin_point(placement, &component.layout, rotation, pin);
                let outward = pin_outward(placement, &component.layout, rotation, pin);
                Some((token.clone(), Point { x, y }, outward))
            })
            .collect();

        // A power port's own glyph names the rail, so the port never needs a
        // label of its own — but everything else on that rail does, or the
        // connection is drawn nowhere at all.
        if touches_power || schematic.layout.label_nets.contains(&net.name) {
            for (token, point, outward) in &points {
                let component_id = token.split(':').next().unwrap_or_default();
                if power_component_ids.contains(&component_id) {
                    continue;
                }
                let key = format!("label:{}:{}", net.name, token);
                let saved = schematic.layout.labels.get(&key);
                let anchor = Point {
                    x: saved.map_or(point.x + outward.x * LABEL_STUB, |saved| saved.x),
                    y: saved.map_or(point.y + outward.y * LABEL_STUB, |saved| saved.y),
                };
                labels.push(SheetLabel {
                    net: net.name.clone(),
                    pin: token.clone(),
                    pin_x: point.x,
                    pin_y: point.y,
                    x: anchor.x,
                    y: anchor.y,
                    dx: outward.x,
                    dy: outward.y,
                    points: label_stub_points(*point, *outward, anchor),
                    key,
                });
            }
            // A stored line is the drawing, even if the net also has a power
            // symbol or a named-label stub.  The old presentation-only model
            // hid such a line because it invented it from the netlist; doing
            // that to an authored line would make a real connection vanish.
            if !has_authored_wires {
                continue;
            }
        }

        // Once a page owns actual polylines, the netlist is no longer allowed
        // to invent a second set of routes.  Labels above are still built from
        // the net names; only the legacy line generation stops here.
        if has_authored_wires {
            continue;
        }

        if points.len() < 2 {
            continue;
        }

        // Only the pin-to-pin wires the operator actually drew, taken from
        // `layout.wire_links`. Net membership says which pins share a net, not
        // which were joined to which, so a star drawn from the first pin is an
        // invention — and it rearranges itself under the operator as the net
        // grows. A net with nothing recorded gets no wires.
        let placed: std::collections::HashMap<&str, (Point, usize)> = points
            .iter()
            .enumerate()
            .map(|(index, (token, point, _))| (token.as_str(), (*point, index)))
            .collect();
        for (a, b) in &schematic.layout.wire_links {
            let (Some(a_token), Some(b_token)) =
                (a.strip_prefix("component:"), b.strip_prefix("component:"))
            else {
                continue;
            };
            let (Some((a_point, _)), Some((b_point, b_index))) =
                (placed.get(a_token), placed.get(b_token))
            else {
                continue;
            };
            lines.push(NetLine {
                key: format!("{}-{}", net.name, b_index),
                name: net.name.clone(),
                from_pin: a_token.to_string(),
                to_pin: b_token.to_string(),
                start: *a_point,
                end: *b_point,
            });
        }
    }

    let wires = if has_authored_wires {
        authored_wires(&schematic.layout.wires, &pins, &schematic.nets)
    } else {
        lines
            .iter()
            .map(|line| RoutedWire {
                key: line.key.clone(),
                name: line.name.clone(),
                authored: false,
                from_pin: line.from_pin.clone(),
                to_pin: line.to_pin.clone(),
                points: route_net_line(line, &boxes, schematic.layout.routes.get(&line.key)),
            })
            .collect()
    };

    labels.sort_by(|a, b| a.key.cmp(&b.key));

    Sheet {
        components,
        pins,
        boxes,
        wires,
        labels,
    }
}

/// The stored geometry is the source of each line's points.  The UI still
/// carries a name and optional touched pins for selection and diagnostics, so
/// resolve those from the already-derived module netlist without routing or
/// moving anything.
fn authored_wires(
    wires: &[SchematicWire],
    pins: &[SheetPin],
    nets: &[core_rs::Net],
) -> Vec<RoutedWire> {
    wires
        .iter()
        .filter(|wire| wire.points.len() >= 2)
        .map(|wire| {
            let touched: Vec<&str> = pins
                .iter()
                .filter(|pin| point_on_authored_wire(Point { x: pin.x, y: pin.y }, wire))
                .map(|pin| pin.token.as_str())
                .collect();
            let name = nets
                .iter()
                .find(|net| net.pins.iter().any(|pin| touched.contains(&pin.as_str())))
                .map(|net| net.name.clone())
                .unwrap_or_default();
            let first = wire.points.first().expect("filtered above");
            let last = wire.points.last().expect("filtered above");
            let from_pin = pins
                .iter()
                .find(|pin| {
                    near_authored_point(
                        Point { x: pin.x, y: pin.y },
                        Point {
                            x: first.x,
                            y: first.y,
                        },
                    )
                })
                .map(|pin| pin.token.clone())
                .unwrap_or_default();
            let to_pin = pins
                .iter()
                .find(|pin| {
                    near_authored_point(
                        Point { x: pin.x, y: pin.y },
                        Point {
                            x: last.x,
                            y: last.y,
                        },
                    )
                })
                .map(|pin| pin.token.clone())
                .unwrap_or_default();
            RoutedWire {
                key: wire.id.clone(),
                name,
                authored: true,
                from_pin,
                to_pin,
                points: wire
                    .points
                    .iter()
                    .map(|point| Point {
                        x: point.x,
                        y: point.y,
                    })
                    .collect(),
            }
        })
        .collect()
}

const AUTHORED_TOUCH: f64 = 0.5;

fn near_authored_point(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= AUTHORED_TOUCH && (a.y - b.y).abs() <= AUTHORED_TOUCH
}

fn point_on_authored_wire(point: Point, wire: &SchematicWire) -> bool {
    wire.points.windows(2).any(|pair| {
        let a = Point {
            x: pair[0].x,
            y: pair[0].y,
        };
        let b = Point {
            x: pair[1].x,
            y: pair[1].y,
        };
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length_squared = dx * dx + dy * dy;
        if length_squared <= f64::EPSILON {
            return near_authored_point(point, a);
        }
        let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared;
        if !(-0.0001..=1.0001).contains(&t) {
            return false;
        }
        let closest = Point {
            x: a.x + t * dx,
            y: a.y + t * dy,
        };
        (point.x - closest.x).hypot(point.y - closest.y) <= AUTHORED_TOUCH
    })
}

/// Which way a placed component pin points, by its "<component_id>:<pin>"
/// token. None for a pin that is not on a placed symbol (a module terminal, an
/// unplaced part).
pub fn pin_outward_for_token(sheet: &Sheet, token: &str) -> Option<Point> {
    let (component_id, pin_number) = token.split_once(':')?;
    let component = sheet.components.iter().find(|candidate| {
        candidate.id == component_id
            && candidate
                .layout
                .pins
                .iter()
                .any(|p| p.number == pin_number.trim())
    })?;
    let placement = component.placement.as_ref()?;
    let rotation = layout::normalize_rotation(placement.rotation);
    let pin = component
        .layout
        .pins
        .iter()
        .find(|candidate| candidate.number == pin_number.trim())?;
    Some(pin_outward(placement, &component.layout, rotation, pin))
}

/// Which way a pin points on the sheet, as a unit vector on one axis. A label's
/// stub has to leave along the pin, or it crosses the body it came out of.
/// Snapped to an axis because a symbol drawn off-grid should still get a
/// horizontal or vertical stub, not a diagonal one.
pub(super) fn pin_outward(
    placement: &SymbolPlacement,
    layout: &ComponentLayout,
    rotation: f64,
    pin: &layout::LayoutPin,
) -> Point {
    let (x, y) = pin_point(placement, layout, rotation, pin);
    let inner = layout::LayoutPin {
        x: pin.inner_x,
        y: pin.inner_y,
        ..pin.clone()
    };
    let (inner_x, inner_y) = pin_point(placement, layout, rotation, &inner);
    let (dx, dy) = (x - inner_x, y - inner_y);
    if dx.abs() < f64::EPSILON && dy.abs() < f64::EPSILON {
        // A zero-length lead points nowhere; send the label right, which is
        // where a reader looks first.
        return Point { x: 1.0, y: 0.0 };
    }
    if dx.abs() >= dy.abs() {
        Point {
            x: dx.signum(),
            y: 0.0,
        }
    } else {
        Point {
            x: 0.0,
            y: dy.signum(),
        }
    }
}
