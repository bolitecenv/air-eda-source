//! What the drawing says is connected.
//!
//! A net is not a thing the operator edits here. They draw lines and place
//! names; this reads the result. Two pins are on one net because a line runs
//! between them, or because they carry the same name — the same two rules KiCad
//! works by, and the same ones a person reads off the page.

use std::collections::{BTreeMap, BTreeSet};

use core_rs::{Net, SchematicWire};

use super::router::Point;
use super::SheetPin;

/// How close two things have to be to count as touching.
///
/// Small on purpose. Everything that can be is snapped — the wire tool puts an
/// endpoint exactly on the pin it closed on, and a click in open sheet lands on
/// the grid — so this absorbs the float error of a rotation, not a near miss. A
/// generous tolerance here would connect a line that merely passes close to a
/// pin, which is the one mistake a schematic must never make quietly.
const TOUCH: f64 = 0.5;

/// A name placed on the drawing, at the point it attaches.
#[derive(Debug, Clone)]
pub struct PlacedLabel {
    pub net: String,
    pub at: Point,
}

/// Disjoint sets over a fixed number of elements.
struct Unions {
    parent: Vec<usize>,
}

impl Unions {
    fn new(size: usize) -> Self {
        Self {
            parent: (0..size).collect(),
        }
    }

    fn find(&mut self, mut node: usize) -> usize {
        while self.parent[node] != node {
            self.parent[node] = self.parent[self.parent[node]];
            node = self.parent[node];
        }
        node
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[a] = b;
        }
    }
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= TOUCH && (a.y - b.y).abs() <= TOUCH
}

/// Whether a point lies on a segment, ends included.
fn on_segment(point: Point, a: Point, b: Point) -> bool {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f64::EPSILON {
        return near(point, a);
    }
    let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared;
    if !(-0.0001..=1.0001).contains(&t) {
        return false;
    }
    let closest = Point {
        x: a.x + t * dx,
        y: a.y + t * dy,
    };
    (point.x - closest.x).hypot(point.y - closest.y) <= TOUCH
}

pub(crate) fn on_wire(point: Point, wire: &SchematicWire) -> bool {
    wire.points.windows(2).any(|pair| {
        on_segment(
            point,
            Point {
                x: pair[0].x,
                y: pair[0].y,
            },
            Point {
                x: pair[1].x,
                y: pair[1].y,
            },
        )
    })
}

fn ends_of(wire: &SchematicWire) -> Option<(Point, Point)> {
    let first = wire.points.first()?;
    let last = wire.points.last()?;
    Some((
        Point {
            x: first.x,
            y: first.y,
        },
        Point {
            x: last.x,
            y: last.y,
        },
    ))
}

/// Whether one of a wire's authored ends sits at this point.
///
/// This is deliberately distinct from `on_wire`: an end is a statement that
/// the operator attached this line here, while a run merely passing through a
/// point is not. Component drag relies on that distinction when it carries an
/// attached wire endpoint across another line.
fn ends_at(wire: &SchematicWire, point: Point) -> bool {
    ends_of(wire).is_some_and(|(start, end)| near(start, point) || near(end, point))
}

fn pin_at(pins: &[SheetPin], point: Point) -> bool {
    pins.iter()
        .any(|pin| near(Point { x: pin.x, y: pin.y }, point))
}

/// Read the nets off the drawing.
///
/// `pins` are the sheet's resolved pin positions, `wires` the lines on it, and
/// `labels` the names placed on it.
pub fn derive_nets(pins: &[SheetPin], wires: &[SchematicWire], labels: &[PlacedLabel]) -> Vec<Net> {
    derive_connections(pins, wires, labels).0
}

/// Return each wire's geometric component as well as the raw netlist. Keeping
/// these in one solver avoids assigning a crossing wire to a nearby pin's net.
fn derive_connections(
    pins: &[SheetPin],
    wires: &[SchematicWire],
    labels: &[PlacedLabel],
) -> (Vec<Net>, Vec<Option<Net>>) {
    // One node per wire, then one per pin, then one per label. A wire is a
    // single node because a polyline is connected along its whole length.
    let wire_base = 0;
    let pin_base = wire_base + wires.len();
    let label_base = pin_base + pins.len();
    let mut unions = Unions::new(label_base + labels.len());

    for (index, wire) in wires.iter().enumerate() {
        // A wire whose end touches another wire joins it. Only an *end* counts:
        // two lines crossing in their middles are drawn crossing, and a
        // schematic reads that as passing over, not joining.
        let Some((start, end)) = ends_of(wire) else {
            continue;
        };
        for (other_index, other) in wires.iter().enumerate() {
            if other_index == index {
                continue;
            }
            // A wire explicitly ended at a component pin follows that pin
            // during a drag. If the pin lands on an unrelated run, that is a
            // crossing made by the move, not a new electrical connection. It
            // must keep its own attached wire but must not silently join the
            // run it happened to pass over. End-to-end contact remains an
            // explicit connection, as does a normal T made in empty sheet.
            let start_joins =
                on_wire(start, other) && (!pin_at(pins, start) || ends_at(other, start));
            let end_joins = on_wire(end, other) && (!pin_at(pins, end) || ends_at(other, end));
            if start_joins || end_joins {
                unions.join(wire_base + index, wire_base + other_index);
            }
        }
    }

    for (pin_index, pin) in pins.iter().enumerate() {
        let point = Point { x: pin.x, y: pin.y };
        let has_attached_end = wires.iter().any(|wire| ends_at(wire, point));
        for (wire_index, wire) in wires.iter().enumerate() {
            // A line passing over an otherwise bare pin attaches to it. But
            // when the pin already owns an authored endpoint, that endpoint
            // is the intentional attachment. Joining a second line which
            // merely passes over the same point would turn a component drag
            // into an accidental short.
            if on_wire(point, wire) && (!has_attached_end || ends_at(wire, point)) {
                unions.join(pin_base + pin_index, wire_base + wire_index);
            }
        }
    }

    for (label_index, label) in labels.iter().enumerate() {
        for (wire_index, wire) in wires.iter().enumerate() {
            if on_wire(label.at, wire) {
                unions.join(label_base + label_index, wire_base + wire_index);
            }
        }
        for (pin_index, pin) in pins.iter().enumerate() {
            if near(label.at, Point { x: pin.x, y: pin.y }) {
                unions.join(label_base + label_index, pin_base + pin_index);
            }
        }
    }

    // Same name, same net — with or without a line between them. This is what
    // makes a label a label rather than a caption.
    let mut first_of_name: BTreeMap<&str, usize> = BTreeMap::new();
    for (label_index, label) in labels.iter().enumerate() {
        match first_of_name.get(label.net.as_str()) {
            Some(first) => unions.join(label_base + label_index, *first),
            None => {
                first_of_name.insert(label.net.as_str(), label_base + label_index);
            }
        }
    }

    // Gather each component's pins and the names on it.
    let mut pins_of: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    let mut names_of: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for (pin_index, pin) in pins.iter().enumerate() {
        let root = unions.find(pin_base + pin_index);
        pins_of.entry(root).or_default().insert(pin.token.clone());
    }
    for (label_index, label) in labels.iter().enumerate() {
        let root = unions.find(label_base + label_index);
        names_of.entry(root).or_default().insert(label.net.clone());
    }

    let mut nets: Vec<Net> = Vec::new();
    for (root, tokens) in &pins_of {
        // A name the operator gave it, or one derived from the pin that sorts
        // first. Derived rather than counted, so the same drawing always reads
        // as the same netlist however it was built up. Several names on one net
        // is a mistake for ERC to report; taking the first of them keeps the
        // netlist deterministic in the meantime.
        let name = names_of
            .get(root)
            .and_then(|names| names.iter().next().cloned())
            .unwrap_or_else(|| {
                let token = tokens.iter().next().expect("a component has pins");
                format!("Net-({})", token.replace(':', "-"))
            });
        nets.push(Net {
            name,
            pins: tokens.iter().cloned().collect(),
        });
    }

    // A name placed on nothing still names a net: it is how an operator wires to
    // a point before the other end exists, and dropping it would take their work
    // away between two clicks.
    for (root, names) in &names_of {
        if pins_of.contains_key(root) {
            continue;
        }
        for name in names {
            if !nets.iter().any(|net| &net.name == name) {
                nets.push(Net {
                    name: name.clone(),
                    pins: Vec::new(),
                });
            }
        }
    }

    let wire_nets = (0..wires.len())
        .map(|index| {
            let root = unions.find(index);
            let tokens: Vec<String> = pins_of
                .get(&root)
                .map(|p| p.iter().cloned().collect())
                .unwrap_or_default();
            let name = names_of
                .get(&root)
                .and_then(|n| n.iter().next().cloned())
                .or_else(|| {
                    tokens
                        .first()
                        .map(|t| format!("Net-({})", t.replace(':', "-")))
                });
            name.map(|name| Net { name, pins: tokens })
        })
        .collect();
    nets.sort_by(|left, right| left.name.cmp(&right.name));
    (nets, wire_nets)
}

/// Wire names for display/checks, including trunks with no physical pin.
/// Uses geometric components and the same naming rules as persisted nets.
pub fn resolved_wire_names(
    pins: &[SheetPin],
    wires: &[SchematicWire],
    labels: &[PlacedLabel],
    previous: &[Net],
) -> Vec<String> {
    let (raw, wire_nets) = derive_connections(pins, wires, labels);
    let resolved = persist_derived(raw, labels, previous);
    wire_nets
        .into_iter()
        .map(|net| {
            net.map(|net| {
                resolved
                    .iter()
                    .find(|candidate| {
                        candidate.pins == net.pins
                            && (!net.pins.is_empty() || candidate.name == net.name)
                    })
                    .map(|candidate| candidate.name.clone())
                    .unwrap_or(net.name)
            })
            .unwrap_or_default()
        })
        .collect()
}

/// Turn the drawing's raw connected components into the netlist the project
/// persists.
///
/// A bare wire that reaches one pin is deliberately *not* a net.  It is a
/// dangling wire, so ERC must report both the loose end on the sheet and the
/// pin as unconnected.  A named one-pin component is kept: the operator has
/// explicitly claimed a signal name and ERC can then report the more useful
/// `ERC_SINGLE_PIN_NET` diagnostic.
///
/// Names are geometry's only backwards-compatibility concern.  Board traces
/// are keyed by name, so an unnamed component inherits the best matching name
/// from the previously stored netlist.  A label always wins; otherwise an
/// exact pin-set match wins, followed by the largest overlap.  Each previous
/// name is consumed only once, which also makes splitting a formerly single
/// net deterministic.
pub fn persisted_nets(
    pins: &[SheetPin],
    wires: &[SchematicWire],
    labels: &[PlacedLabel],
    previous: &[Net],
) -> Vec<Net> {
    persist_derived(derive_nets(pins, wires, labels), labels, previous)
}

fn persist_derived(raw: Vec<Net>, labels: &[PlacedLabel], previous: &[Net]) -> Vec<Net> {
    let label_names: BTreeSet<&str> = labels.iter().map(|label| label.net.as_str()).collect();
    let mut used_names = BTreeSet::new();
    let mut nets = Vec::new();

    for derived in raw {
        let named = label_names.contains(derived.name.as_str());

        // A pin sitting on an unnamed wire that goes nowhere is not a net. It
        // remains visible as geometry, while ERC keeps telling the operator
        // precisely why it is incomplete.
        if derived.pins.len() < 2 && !named {
            continue;
        }

        let name = if named && !used_names.contains(&derived.name) {
            derived.name.clone()
        } else {
            inherited_name(&derived.pins, previous, &used_names)
                .unwrap_or_else(|| unique_generated_name(&derived.name, &used_names))
        };
        used_names.insert(name.clone());
        nets.push(Net {
            name,
            pins: derived.pins,
        });
    }

    nets.sort_by(|left, right| left.name.cmp(&right.name));
    nets
}

fn inherited_name(
    pins: &[String],
    previous: &[Net],
    used_names: &BTreeSet<String>,
) -> Option<String> {
    let pins: BTreeSet<&str> = pins.iter().map(String::as_str).collect();
    let mut candidates: Vec<(bool, usize, &str)> = previous
        .iter()
        .filter(|net| !used_names.contains(&net.name))
        .filter_map(|net| {
            let previous_pins: BTreeSet<&str> = net.pins.iter().map(String::as_str).collect();
            let overlap = pins.intersection(&previous_pins).count();
            (overlap > 0).then_some((pins == previous_pins, overlap, net.name.as_str()))
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.2.cmp(right.2))
    });
    candidates.first().map(|(_, _, name)| (*name).to_string())
}

fn unique_generated_name(base: &str, used_names: &BTreeSet<String>) -> String {
    if !used_names.contains(base) {
        return base.to_string();
    }
    for suffix in 2.. {
        let candidate = format!("{base}-{suffix}");
        if !used_names.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("an unbounded integer range always finds a free net name")
}
