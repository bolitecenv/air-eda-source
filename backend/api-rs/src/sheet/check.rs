//! Rules about the drawing itself.
//!
//! The netlist rules (unwired pins, single-pin nets, a pin on two nets,
//! duplicate refdes, missing footprints) live in `core_rs::validation` and are
//! run alongside these. What is here needs the routed sheet: wires that
//! overlap, wires drawn twice, wires cutting across a symbol, ends that land on
//! nothing. Crossings are deliberately not reported — on a schematic two wires
//! crossing is not a connection, but two wires sharing a straight run reads as
//! one wire and is therefore wrong.

use super::layout::BoundsBox;
use super::router::{Point, RoutedWire};
use super::Sheet;
use core_rs::{IssueLocation, ValidationIssue, ValidationSeverity};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Two points closer than this are the same point.
const POINT_TOLERANCE: f64 = 1.5;
/// A shorter shared run than this is a crossing or a corner, not an overlap.
const MIN_OVERLAP_LENGTH: f64 = 4.0;
/// How far a wire must reach into a symbol body before it counts as running
/// through it rather than landing on a pin near its edge.
const MIN_SYMBOL_CROSSING: f64 = 6.0;
/// Never flood the report from one rule.
const CAP: usize = 40;

struct Segment<'a> {
    wire_key: &'a str,
    net_name: &'a str,
    a: Point,
    b: Point,
}

fn issue(
    code: &str,
    severity: ValidationSeverity,
    message: String,
    hint: &str,
    location: IssueLocation,
) -> ValidationIssue {
    ValidationIssue {
        detail: None,
        code: code.to_string(),
        severity,
        message,
        hint: Some(hint.to_string()),
        location: Some(location),
    }
}

fn segments(wire: &RoutedWire) -> Vec<Segment<'_>> {
    wire.points
        .windows(2)
        .filter(|window| distance(window[0], window[1]) >= MIN_OVERLAP_LENGTH)
        .map(|window| Segment {
            wire_key: &wire.key,
            net_name: &wire.name,
            a: window[0],
            b: window[1],
        })
        .collect()
}

fn distance(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn point_key(point: Point) -> (i64, i64) {
    (
        (point.x / POINT_TOLERANCE).round() as i64,
        (point.y / POINT_TOLERANCE).round() as i64,
    )
}

/// How far two segments run along the same straight line together. Zero when
/// they only cross, meet at a corner, or run on separate parallel lines.
fn collinear_overlap_length(first: &Segment, second: &Segment) -> f64 {
    let ax = first.b.x - first.a.x;
    let ay = first.b.y - first.a.y;
    let a_length = ax.hypot(ay);
    if a_length < MIN_OVERLAP_LENGTH {
        return 0.0;
    }
    let ux = ax / a_length;
    let uy = ay / a_length;

    let bx = second.b.x - second.a.x;
    let by = second.b.y - second.a.y;
    // Parallel: |u x b| is how far the far end drifts off the first line.
    if (ux * by - uy * bx).abs() > POINT_TOLERANCE {
        return 0.0;
    }
    // ...and on that same line, not a parallel run beside it.
    if (ux * (second.a.y - first.a.y) - uy * (second.a.x - first.a.x)).abs() > POINT_TOLERANCE {
        return 0.0;
    }

    let s1 = (second.a.x - first.a.x) * ux + (second.a.y - first.a.y) * uy;
    let s2 = (second.b.x - first.a.x) * ux + (second.b.y - first.a.y) * uy;
    let low = s1.min(s2).max(0.0);
    let high = s1.max(s2).min(a_length);
    (high - low).max(0.0)
}

/// Length of the part of a segment that runs inside the box, by clipping the
/// segment against the box slabs.
fn segment_length_inside(segment: &Segment, bounds: &BoundsBox) -> f64 {
    let dx = segment.b.x - segment.a.x;
    let dy = segment.b.y - segment.a.y;
    let mut enter = 0.0_f64;
    let mut exit = 1.0_f64;

    // Each call is one edge, written as `t * denominator >= numerator`. Solving
    // for t, a positive denominator bounds t from below and so moves the point
    // the segment *enters* the box; a negative one bounds it from above and
    // moves where it leaves. These two were the wrong way round, so the run was
    // measured over the wrong interval: a segment that misses the box entirely
    // came back with a length inside it. On a real board that reported four
    // wires as cutting across symbols hundreds of units away from them.
    let mut clip = |numerator: f64, denominator: f64| -> bool {
        if denominator.abs() < 1e-9 {
            // Parallel to this edge: either within the slab for its whole
            // length, or outside it for the whole length.
            return numerator <= 0.0;
        }
        let t = numerator / denominator;
        if denominator > 0.0 {
            enter = enter.max(t);
        } else {
            exit = exit.min(t);
        }
        enter <= exit
    };

    let inside = clip(bounds.left - segment.a.x, dx)
        && clip(segment.a.x - bounds.right, -dx)
        && clip(bounds.top - segment.a.y, dy)
        && clip(segment.a.y - bounds.bottom, -dy);

    if !inside || exit <= enter {
        return 0.0;
    }
    (exit - enter) * dx.hypot(dy)
}

fn distance_point_to_segment(point: Point, segment: &Segment) -> f64 {
    let dx = segment.b.x - segment.a.x;
    let dy = segment.b.y - segment.a.y;
    let length_sq = dx * dx + dy * dy;
    if length_sq < 1e-9 {
        return distance(point, segment.a);
    }
    let t =
        (((point.x - segment.a.x) * dx + (point.y - segment.a.y) * dy) / length_sq).clamp(0.0, 1.0);
    (point.x - (segment.a.x + t * dx)).hypot(point.y - (segment.a.y + t * dy))
}

/// Every rule that needs the routed sheet.
pub fn run_sheet_check(sheet: &Sheet) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    issues.extend(check_components(sheet));
    issues.extend(check_duplicate_wires(sheet));
    issues.extend(check_wire_overlaps(sheet));
    issues.extend(check_wires_through_symbols(sheet));
    issues.extend(check_dangling_wire_ends(sheet));
    issues
}

/// Components that cannot be drawn or wired as they stand.
fn check_components(sheet: &Sheet) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    for component in &sheet.components {
        if component.layout.unresolved {
            issues.push(issue(
                "ERC_SYMBOL_MISSING",
                ValidationSeverity::Error,
                format!(
                    "{} has no symbol in the library, so it is drawn as a placeholder with no pins",
                    component.refdes
                ),
                "Assign a symbol_ref that exists in the symbol library",
                location_of(sheet, &component.id),
            ));
            continue;
        }
        if component.placement.is_none() {
            issues.push(issue(
                "ERC_COMPONENT_NOT_PLACED",
                ValidationSeverity::Warning,
                format!(
                    "{} is in the design but not placed on the sheet",
                    component.refdes
                ),
                "Place the symbol on the sheet, or remove the component",
                IssueLocation::component(&component.id),
            ));
        }
    }

    // Symbols sitting on top of each other: the drawing cannot be read, and the
    // router has nowhere clean to take wires.
    for (index, first) in sheet.components.iter().enumerate() {
        let Some(first_bounds) = first.bounds else {
            continue;
        };
        for second in sheet.components.iter().skip(index + 1) {
            let Some(second_bounds) = second.bounds else {
                continue;
            };
            let overlap_x = (first_bounds.right.min(second_bounds.right)
                - first_bounds.left.max(second_bounds.left))
            .max(0.0);
            let overlap_y = (first_bounds.bottom.min(second_bounds.bottom)
                - first_bounds.top.max(second_bounds.top))
            .max(0.0);
            if overlap_x <= MIN_OVERLAP_LENGTH || overlap_y <= MIN_OVERLAP_LENGTH {
                continue;
            }
            issues.push(issue(
                "ERC_SYMBOL_OVERLAP",
                ValidationSeverity::Warning,
                format!(
                    "Symbols {} and {} overlap on the sheet",
                    first.refdes, second.refdes
                ),
                "Move one of the symbols so the drawing stays readable",
                location_of(sheet, &first.id),
            ));
            if issues.len() >= CAP {
                return issues;
            }
        }
    }

    issues
}

/// Two wires drawn between the same two points: one hides the other, so the
/// sheet shows a single wire where the design has two connections.
fn check_duplicate_wires(sheet: &Sheet) -> Vec<ValidationIssue> {
    let mut by_endpoints: HashMap<[(i64, i64); 2], Vec<&RoutedWire>> = HashMap::new();
    for wire in &sheet.wires {
        let (Some(start), Some(end)) = (wire.points.first(), wire.points.last()) else {
            continue;
        };
        let mut key = [point_key(*start), point_key(*end)];
        key.sort();
        by_endpoints.entry(key).or_default().push(wire);
    }

    let mut issues = Vec::new();
    for wires in by_endpoints.values() {
        if wires.len() < 2 {
            continue;
        }
        let first = wires[0];
        let mut net_names: Vec<&str> = wires.iter().map(|wire| wire.name.as_str()).collect();
        net_names.sort_unstable();
        net_names.dedup();

        let message = if net_names.len() == 1 {
            format!(
                "Net {} is wired {} times between the same two pins",
                net_names[0],
                wires.len()
            )
        } else {
            format!(
                "Nets {} are wired between the same two pins",
                net_names.join(" and ")
            )
        };
        let start = first.points[0];
        issues.push(issue(
            "ERC_DUPLICATE_WIRE",
            ValidationSeverity::Warning,
            message,
            "Delete the redundant wire, or move one so both connections are visible",
            IssueLocation::net(&first.name).with_point(start.x, start.y),
        ));
        if issues.len() >= CAP {
            break;
        }
    }
    issues.sort_by(|a, b| a.message.cmp(&b.message));
    issues
}

/// Wires of different nets running on top of each other. Crossing is fine;
/// overlapping is not, because it draws two nets as one line.
fn check_wire_overlaps(sheet: &Sheet) -> Vec<ValidationIssue> {
    let all: Vec<Segment> = sheet.wires.iter().flat_map(segments).collect();

    // One row per pair of nets, however many segments of theirs run together:
    // the operator fixes the pair, not each segment. The run reported is the
    // longest one found, since a route is split into several segments.
    struct Worst {
        overlap: f64,
        wire_key: String,
        x: f64,
        y: f64,
    }
    let mut worst: HashMap<(String, String), Worst> = HashMap::new();

    for (index, first) in all.iter().enumerate() {
        for second in all.iter().skip(index + 1) {
            if first.net_name == second.net_name {
                continue;
            }
            let overlap = collinear_overlap_length(first, second);
            if overlap < MIN_OVERLAP_LENGTH {
                continue;
            }
            let mut pair = [first.net_name.to_string(), second.net_name.to_string()];
            pair.sort();
            let entry = worst.entry((pair[0].clone(), pair[1].clone()));
            let candidate = Worst {
                overlap,
                wire_key: first.wire_key.to_string(),
                x: (first.a.x + first.b.x) / 2.0,
                y: (first.a.y + first.b.y) / 2.0,
            };
            entry
                .and_modify(|current| {
                    if overlap > current.overlap {
                        *current = Worst {
                            overlap,
                            wire_key: candidate.wire_key.clone(),
                            x: candidate.x,
                            y: candidate.y,
                        };
                    }
                })
                .or_insert(candidate);
        }
    }

    let mut pairs: Vec<((String, String), Worst)> = worst.into_iter().collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));

    pairs
        .into_iter()
        .take(CAP)
        .map(|((left, right), worst)| {
            issue(
                "ERC_WIRE_OVERLAP",
                ValidationSeverity::Error,
                format!(
                    "Nets {} and {} share a straight run of {:.0} units",
                    left, right, worst.overlap
                ),
                "Reroute one of them: wires may cross, but a shared run reads as a connection",
                IssueLocation::net(&left)
                    .with_net_line(&worst.wire_key)
                    .with_point(worst.x, worst.y),
            )
        })
        .collect()
}

/// Wires cutting across a symbol body. A symbol the wire ends inside is
/// skipped: reaching one of its pins means entering its bounds.
fn check_wires_through_symbols(sheet: &Sheet) -> Vec<ValidationIssue> {
    let mut reported: HashSet<(String, String)> = HashSet::new();
    let mut issues = Vec::new();

    for wire in &sheet.wires {
        let (Some(start), Some(end)) = (wire.points.first(), wire.points.last()) else {
            continue;
        };
        let wire_segments = segments(wire);

        for component in &sheet.components {
            let Some(bounds) = component.bounds else {
                continue;
            };
            let key = (wire.name.clone(), component.id.clone());
            if reported.contains(&key) {
                continue;
            }
            if bounds.contains(start.x, start.y) || bounds.contains(end.x, end.y) {
                continue;
            }
            let deepest = wire_segments
                .iter()
                .map(|segment| segment_length_inside(segment, &bounds))
                .fold(0.0_f64, f64::max);
            if deepest < MIN_SYMBOL_CROSSING {
                continue;
            }
            reported.insert(key);
            issues.push(issue(
                "ERC_WIRE_THROUGH_SYMBOL",
                ValidationSeverity::Warning,
                format!(
                    "Net {} runs across the {} symbol",
                    wire.name, component.refdes
                ),
                "Move the symbol or reroute the wire around it",
                IssueLocation::net(&wire.name)
                    .with_component(&component.id)
                    .with_point(
                        (bounds.left + bounds.right) / 2.0,
                        (bounds.top + bounds.bottom) / 2.0,
                    ),
            ));
            if issues.len() >= CAP {
                return issues;
            }
        }
    }
    issues
}

/// A wire end that was dragged off its pin. Landing on another wire of the
/// same net is a T junction and stays valid.
fn check_dangling_wire_ends(sheet: &Sheet) -> Vec<ValidationIssue> {
    let all: Vec<Segment> = sheet.wires.iter().flat_map(segments).collect();
    let mut issues = Vec::new();

    for wire in &sheet.wires {
        let ends: Vec<Point> = [wire.points.first(), wire.points.last()]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        for end in ends {
            let on_pin = sheet
                .pins
                .iter()
                .any(|pin| (pin.x - end.x).abs() <= 0.5 && (pin.y - end.y).abs() <= 0.5);
            if on_pin {
                continue;
            }
            let on_same_net_wire = all.iter().any(|segment| {
                segment.wire_key != wire.key
                    && segment.net_name == wire.name
                    && distance_point_to_segment(end, segment) <= 0.5
            });
            if on_same_net_wire {
                continue;
            }
            issues.push(issue(
                "ERC_DANGLING_WIRE_END",
                ValidationSeverity::Warning,
                format!("Net {} has a wire end that lands on nothing", wire.name),
                "Drag the end back onto a pin, or onto another wire of the same net",
                IssueLocation::net(&wire.name).with_point(end.x, end.y),
            ));
            if issues.len() >= CAP {
                return issues;
            }
        }
    }
    issues
}

fn location_of(sheet: &Sheet, component_id: &str) -> IssueLocation {
    let location = IssueLocation::component(component_id);
    match sheet
        .component(component_id)
        .and_then(|component| component.placement.as_ref())
    {
        Some(placement) => location.with_point(placement.x, placement.y),
        None => location,
    }
}

/// Give the netlist issues from core-rs somewhere to point at, using the
/// resolved sheet: a component id becomes the symbol's position, a net name
/// the start of the first wire drawn for it.
pub fn locate_issues(sheet: &Sheet, issues: &mut [ValidationIssue]) {
    for issue in issues {
        let Some(location) = issue.location.as_mut() else {
            continue;
        };
        if location.x.is_some() {
            continue;
        }
        if let Some(token) = location.pin.clone() {
            if let Some(pin) = sheet.pin(&token) {
                location.x = Some(pin.x);
                location.y = Some(pin.y);
                continue;
            }
        }
        if let Some(component_id) = location.component_id.clone() {
            if let Some(placement) = sheet
                .component(&component_id)
                .and_then(|component| component.placement.as_ref())
            {
                location.x = Some(placement.x);
                location.y = Some(placement.y);
                continue;
            }
        }
        if let Some(net_name) = location.net_name.clone() {
            if let Some(wire) = sheet.wires.iter().find(|wire| wire.name == net_name) {
                if let Some(start) = wire.points.first() {
                    location.net_line_key = Some(wire.key.clone());
                    location.x = Some(start.x);
                    location.y = Some(start.y);
                }
            }
        }
    }
}

// ── Readability ──────────────────────────────────────────────────────────
//
// The rules above are about the drawing being wrong: two nets on one line, a
// wire ending in space. These are about it being unreadable, which is a
// different thing and only a warning — a sheet that breaks them is still a
// correct design, just one nobody can follow. They are here rather than in a
// prompt because an agent runs the design check after every edit and reacts to
// what it says, and does not reliably react to advice it was given once.

/// A wire longer than this has left its neighbourhood. Roughly a third of a
/// sheet: far enough that the reader has lost the other end.
const MAX_WIRE_LENGTH: f64 = 400.0;
/// How far a bypass capacitor may sit from the IC it bypasses before the
/// drawing stops saying which one it belongs to. Measured edge to edge, not
/// centre to centre: a 48-pin symbol is 400 units across, so its centre is far
/// from everything and centre distance would report every board ever drawn.
const MAX_DECOUPLING_DISTANCE: f64 = 240.0;

/// Every readability rule. Split from `run_sheet_check` because these need the
/// netlist and the symbols, not just the routed sheet.
pub fn run_readability_check(
    project: &core_rs::Project,
    graphics: &std::collections::HashMap<String, crate::kicad_symbol::SymbolGraphic>,
    sheet: &Sheet,
) -> Vec<ValidationIssue> {
    let zones = super::arrange::component_zones(project, graphics);
    let mut issues = Vec::new();
    issues.extend(check_power_port_nets(project, graphics, sheet));
    issues.extend(check_nets_that_should_be_labelled(project, sheet));
    issues.extend(check_decoupling_distance(project, sheet, &zones));
    issues.extend(check_sheet_capacity(project, sheet));
    // Component roles are not functional blocks: a cap, IC and connector
    // may intentionally share one block. Geometry checks catch real overlaps.
    issues
}

/// Review triggers, not electrical limits. Count physical parts and pins even
/// before placement, and independently of whether connections use labels.
fn check_sheet_capacity(project: &core_rs::Project, sheet: &Sheet) -> Vec<ValidationIssue> {
    let mut parts = BTreeSet::new();
    let mut pins = BTreeSet::new();
    for component in sheet.components.iter().filter(|c| !c.is_power_port) {
        parts.insert(component.id.as_str());
        for pin in &component.layout.pins {
            pins.insert((component.id.as_str(), pin.number.as_str()));
        }
    }
    let mut issues = Vec::new();
    if parts.len() > 40 || pins.len() > 200 {
        issues.push(issue(
            "SCH_SHEET_COMPLEXITY",
            ValidationSeverity::Warning,
            format!("This sheet contains {} components and {} symbol pins; review its functional page boundaries (guidelines: 40 components / 200 pins)", parts.len(), pins.len()),
            "Plan separate module sheets for power, control and interfaces, with typed ports and explicit parent connections. Keep an IC with its local support parts. These are review thresholds, not mandatory cuts; document a coherent single-block exception. Prefer hierarchy before wiring; existing drawings can use previewed extraction with verified connectivity and PCB preservation. Do not replace local wires with labels or simply enlarge the paper to hide complexity",
            IssueLocation::default(),
        ));
    }
    let Some(page) = &project.schematic.layout.page else {
        return issues;
    };
    // Match the web editor's paper coordinates, not the viewport width.
    let width = page.width_mm * (20.0 / 2.54);
    let height = page.height_mm * (20.0 / 2.54);
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return issues;
    }
    let outside = |x: f64, y: f64| x < 0.0 || y < 0.0 || x > width || y > height;
    let symbol = sheet.components.iter().find_map(|c| {
        c.bounds.and_then(|b| {
            [(b.left, b.top), (b.right, b.bottom)]
                .into_iter()
                .find(|(x, y)| outside(*x, *y))
                .map(|(x, y)| IssueLocation::component(&c.id).with_point(x, y))
        })
    });
    let wire = || {
        sheet.wires.iter().find_map(|w| {
            w.points
                .iter()
                .find(|p| outside(p.x, p.y))
                .map(|p| IssueLocation::net(&w.name).with_point(p.x, p.y))
        })
    };
    let label = || {
        sheet
            .labels
            .iter()
            .find(|l| outside(l.x, l.y))
            .map(|l| IssueLocation::net(&l.net).with_point(l.x, l.y))
    };
    if let Some(location) = symbol.or_else(wire).or_else(label) {
        issues.push(issue(
            "SCH_DRAWING_OUTSIDE_PAGE",
            ValidationSeverity::Warning,
            format!("Schematic drawing extends outside the {} ({} x {} mm) page", page.name, page.width_mm, page.height_mm),
            "Arrange local functional blocks inside the page. If several functions no longer fit readably, use separate module sheets with explicit port connections; preserve existing connectivity when reorganizing",
            location,
        ));
    }
    issues
}

/// A power port glyph says which rail it is. If it is wired to a different one,
/// the drawing states something the netlist contradicts, and whichever the
/// reader believes they are wrong half the time.
fn check_power_port_nets(
    project: &core_rs::Project,
    graphics: &std::collections::HashMap<String, crate::kicad_symbol::SymbolGraphic>,
    sheet: &Sheet,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    for component in &project.schematic.components {
        let symbol_ref = component.symbol_ref.as_deref();
        let graphic = super::layout::resolve_component_graphic(graphics, symbol_ref);
        if !super::is_power_symbol(graphic) {
            continue;
        }
        let Some(declared) = graphic.and_then(super::power_net_name) else {
            continue;
        };
        // #FLG (a PWR_FLAG) deliberately marks whatever rail it is put on.
        if graphic
            .and_then(|graphic| graphic.reference.as_deref())
            .is_some_and(|reference| reference.trim().to_ascii_uppercase().starts_with("#FLG"))
        {
            continue;
        }
        let wired: Vec<&str> = project
            .schematic
            .nets
            .iter()
            .filter(|net| {
                net.pins
                    .iter()
                    .any(|pin| pin.split(':').next() == Some(component.id.as_str()))
            })
            .map(|net| net.name.as_str())
            .collect();
        if wired.is_empty() || wired.iter().any(|net| *net == declared) {
            continue;
        }
        issues.push(issue(
            "ERC_POWER_PORT_NET_MISMATCH",
            ValidationSeverity::Error,
            format!(
                "{} is drawn as the {} port but is wired to {}",
                component.refdes,
                declared,
                wired.join(", ")
            ),
            "Use the power symbol for the rail it is on, or rewire the port",
            location_of(sheet, &component.id),
        ));
        if issues.len() >= CAP {
            break;
        }
    }
    issues
}

/// Report long drawn connections, not rail names or total net pin counts.
/// A global net can have short local wired groups joined by labels; replacing
/// those wires hides the decoupling/filter topology the drawing should show.
fn check_nets_that_should_be_labelled(
    project: &core_rs::Project,
    sheet: &Sheet,
) -> Vec<ValidationIssue> {
    let mut longest: HashMap<&str, (f64, Point)> = HashMap::new();
    for wire in &sheet.wires {
        let Some(start) = wire.points.first() else {
            continue;
        };
        let length: f64 = wire
            .points
            .windows(2)
            .map(|window| distance(window[0], window[1]))
            .sum();
        let entry = longest.entry(wire.name.as_str()).or_insert((0.0, *start));
        if length > entry.0 {
            *entry = (length, *start);
        }
    }

    let mut issues = Vec::new();
    for net in &project.schematic.nets {
        let Some((length, at)) = longest.get(net.name.as_str()).copied() else {
            // Not drawn as wires at all: already a label net, or unplaced.
            continue;
        };
        if length <= MAX_WIRE_LENGTH {
            continue;
        }
        issues.push(issue(
            "SCH_NET_SHOULD_BE_LABELED",
            ValidationSeverity::Warning,
            format!("{} is drawn as a {:.0} unit wire across the sheet", net.name, length),
            "Move related parts closer, or use labels between functional blocks while retaining local wires. Do not convert every pin on the net to a label merely to clear this warning",
            IssueLocation::net(&net.name).with_point(at.x, at.y),
        ));
        if issues.len() >= CAP {
            break;
        }
    }
    issues.sort_by(|a, b| a.message.cmp(&b.message));
    issues
}

/// A bypass capacitor drawn far from the IC it bypasses. The netlist still says
/// which rail it holds up, but the drawing no longer says which chip it is for,
/// which is the one thing a reader needs from it.
fn check_decoupling_distance(
    project: &core_rs::Project,
    sheet: &Sheet,
    zones: &std::collections::BTreeMap<String, super::arrange::Zone>,
) -> Vec<ValidationIssue> {
    /// Clear space between two boxes: zero when they touch or overlap.
    fn box_gap(a: &BoundsBox, b: &BoundsBox) -> f64 {
        let dx = (b.left - a.right).max(a.left - b.right).max(0.0);
        let dy = (b.top - a.bottom).max(a.top - b.bottom).max(0.0);
        dx.hypot(dy)
    }

    // Rails are on everything, so sharing one says nothing about which IC a cap
    // belongs to. Nearest is the only honest answer the drawing gives.
    let ics: Vec<(&str, BoundsBox)> = sheet
        .components
        .iter()
        .filter(|component| zones.get(&component.id) == Some(&super::arrange::Zone::Ic))
        .filter_map(|component| {
            component
                .bounds
                .map(|bounds| (component.refdes.as_str(), bounds))
        })
        .collect();
    if ics.is_empty() {
        return Vec::new();
    }

    let mut issues = Vec::new();
    for component in &sheet.components {
        if zones.get(&component.id) != Some(&super::arrange::Zone::Decoupling) {
            continue;
        }
        let Some(bounds) = component.bounds else {
            continue;
        };
        let Some((refdes, nearest)) = ics
            .iter()
            .map(|(refdes, ic)| (*refdes, box_gap(&bounds, ic)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            continue;
        };
        if nearest <= MAX_DECOUPLING_DISTANCE {
            continue;
        }
        let _ = project;
        issues.push(issue(
            "SCH_DECOUPLING_NOT_NEAR_IC",
            ValidationSeverity::Warning,
            format!(
                "{} bypasses a rail but sits {:.0} units from {}, the nearest IC",
                component.refdes, nearest, refdes
            ),
            "Move it beside the IC it belongs to within the same functional block",
            location_of(sheet, &component.id),
        ));
        if issues.len() >= CAP {
            break;
        }
    }
    issues
}
