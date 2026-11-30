//! Where a symbol's pins and shape land on the sheet.
//!
//! One transform, whatever the part is: the library symbol's own geometry —
//! its pins where the library puts them, its body drawn around them — scaled
//! onto the 20 px schematic grid and centred in a padded cell. A resistor and
//! a 100-pin MCU differ only in how big the box comes out.
//!
//! A 1- or 2-pin part used to be fitted into a fixed horizontal cell instead,
//! its shape rotated flat and its pins pushed to the ends. That was a second
//! way of answering a question the symbol already answers, and it only held up
//! while every symbol came from KiCad's passive libraries: a part added
//! through the library API is drawn however its author drew it.
//!
//! This is the only place the transform lives: the editor
//! (`frontend/web/src/schematic/symbolGraphics.tsx`) draws the cell coordinates
//! it is handed rather than deriving its own, so the drawing an operator sees
//! and the drawing the checker reasons about cannot drift apart. `primitives`
//! therefore always has to be filled in — a symbol that reaches the editor
//! with none leaves it nothing to draw but a box.

use crate::kicad_symbol::{SymbolGraphic, SymbolPin, SymbolPrimitive};
use core_rs::SymbolPlacement;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 100 mil (2.54 mm) pin pitch maps to the 20 px schematic grid step.
pub const GRID_STEP_PX: f64 = 20.0;
const SCALE_PX_PER_MM: f64 = GRID_STEP_PX / 2.54;
const ROTATION_CENTER_STEP: f64 = GRID_STEP_PX * 2.0;

// The cell a component with no resolvable symbol is drawn in. It has no pins,
// so its size is only what the placeholder box needs.
const PLACEHOLDER_WIDTH: f64 = 120.0;
const PLACEHOLDER_HEIGHT: f64 = 60.0;

// Padding around the box a symbol is drawn in. There is deliberately no
// ceiling on that box: see the scale in `symbol_layout`.
const CELL_PAD: f64 = GRID_STEP_PX;

/// Smallest body a synthesized outline is given, so a symbol whose leads all
/// end at one point still has something drawn between them. One grid step.
const MIN_SYNTHESIZED_BODY_MM: f64 = 2.54;

/// How far a synthesized body reaches past the outermost lead on an edge no
/// lead comes in through. Half a grid step, the margin KiCad's own symbols
/// leave: without it the first and last pin of a row run collinear with the
/// body's top and bottom edge, and the shape reads as a box with whiskers
/// rather than a part with pins.
const SYNTHESIZED_BODY_MARGIN_MM: f64 = 1.27;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CellPrimitive {
    Rectangle {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    Polyline {
        points: Vec<[f64; 2]>,
    },
    Circle {
        cx: f64,
        cy: f64,
        r: f64,
    },
    Arc {
        x1: f64,
        y1: f64,
        xm: f64,
        ym: f64,
        x2: f64,
        y2: f64,
    },
}

#[derive(Debug, Clone)]
pub struct LayoutPin {
    pub number: String,
    pub name: String,
    /// Cell-local point the wire attaches to.
    pub x: f64,
    pub y: f64,
    /// Where the pin's stub meets the symbol body. The direction from here to
    /// (x, y) is the direction the pin points, which is what the editor uses to
    /// place pin numbers and names.
    pub inner_x: f64,
    pub inner_y: f64,
}

#[derive(Debug, Clone)]
pub struct ComponentLayout {
    pub width: f64,
    pub height: f64,
    pub cx: f64,
    pub cy: f64,
    pub pins: Vec<LayoutPin>,
    /// The symbol's primitives scaled into the same cell coordinates, so the
    /// editor draws them from this instead of re-deriving the transform.
    pub primitives: Vec<CellPrimitive>,
    /// No symbol graphic was found, so the editor draws a pinless placeholder.
    pub unresolved: bool,
}

/// Axis-aligned bounds of a placed symbol, used as a wire obstacle.
#[derive(Debug, Clone, Copy)]
pub struct BoundsBox {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

impl BoundsBox {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

const UNRESOLVED_LAYOUT: ComponentLayout = ComponentLayout {
    width: PLACEHOLDER_WIDTH,
    height: PLACEHOLDER_HEIGHT,
    cx: PLACEHOLDER_WIDTH / 2.0,
    cy: PLACEHOLDER_HEIGHT / 2.0,
    pins: Vec::new(),
    primitives: Vec::new(),
    unresolved: true,
};

fn snap_to_step(value: f64, step: f64) -> f64 {
    if step <= 0.0 {
        return value;
    }
    (value / step).round() * step
}

pub fn rotate_point_around(x: f64, y: f64, cx: f64, cy: f64, angle_deg: f64) -> (f64, f64) {
    let angle = angle_deg.to_radians();
    let (sin, cos) = angle.sin_cos();
    let dx = x - cx;
    let dy = y - cy;
    (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
}

pub fn normalize_rotation(rotation: f64) -> f64 {
    let normalized = rotation % 360.0;
    if normalized < 0.0 {
        normalized + 360.0
    } else {
        normalized
    }
}

/// Split a symbol ref like "Device:R#2" into its library key and unit number.
fn parse_symbol_ref(reference: &str) -> (&str, Option<u32>) {
    match reference.rfind('#') {
        Some(index) if index > 0 => {
            let unit = reference[index + 1..].parse::<u32>().ok();
            (&reference[..index], unit)
        }
        _ => (reference, None),
    }
}

/// The graphic a component is drawn with, or `None` when the library has none.
/// Guessing one from the refdes is deliberately not attempted — "R1" is not
/// evidence that the part is whatever happens to be filed under "R".
pub fn resolve_component_graphic<'a>(
    graphics: &'a HashMap<String, SymbolGraphic>,
    symbol_ref: Option<&str>,
) -> Option<&'a SymbolGraphic> {
    let explicit = symbol_ref
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let (base, _unit) = parse_symbol_ref(explicit);
    graphics.get(base).or_else(|| graphics.get(explicit))
}

/// The unit's pins and primitives, when the ref names one (`Lib:Name#2`).
fn select_unit<'a>(
    graphic: &'a SymbolGraphic,
    symbol_ref: Option<&str>,
) -> (&'a [SymbolPrimitive], &'a [SymbolPin]) {
    let unit = symbol_ref
        .map(str::trim)
        .map(|value| parse_symbol_ref(value).1)
        .unwrap_or(None);
    if let Some(unit) = unit {
        if let Some(found) = graphic
            .units
            .iter()
            .find(|candidate| candidate.unit == unit)
        {
            return (&found.primitives, &found.pins);
        }
    }
    (&graphic.primitives, &graphic.pins)
}

fn primitive_points(primitive: &SymbolPrimitive) -> Vec<(f64, f64)> {
    match primitive {
        SymbolPrimitive::Rectangle { x1, y1, x2, y2 } => {
            vec![(*x1, *y1), (*x2, *y1), (*x2, *y2), (*x1, *y2)]
        }
        SymbolPrimitive::Polyline { points } => {
            points.iter().map(|point| (point[0], point[1])).collect()
        }
        SymbolPrimitive::Circle { cx, cy, r } => vec![
            (*cx - *r, *cy),
            (*cx + *r, *cy),
            (*cx, *cy - *r),
            (*cx, *cy + *r),
        ],
        SymbolPrimitive::Arc {
            x1,
            y1,
            xm,
            ym,
            x2,
            y2,
        } => vec![(*x1, *y1), (*xm, *ym), (*x2, *y2)],
    }
}

/// Where a pin's lead ends, in symbol space: the point it meets the body.
fn pin_inner(pin: &SymbolPin) -> (f64, f64) {
    let angle = pin.angle.to_radians();
    (
        pin.x + pin.length * angle.cos(),
        pin.y + pin.length * angle.sin(),
    )
}

/// Grow one axis of a synthesized body to a visible size, away from the pins.
///
/// `toward` is how far the leads travel along this axis on their way into the
/// body, so growing that way is growing into the space the body occupies. When
/// the leads come in from both sides and it cancels out, the body has to
/// straddle them instead — and then it is capped at `allowance`, because a
/// body drawn over the point a wire attaches to is the bug this replaces.
fn grow_axis(lo: f64, hi: f64, toward: f64, allowance: f64) -> (f64, f64) {
    let missing = MIN_SYNTHESIZED_BODY_MM - (hi - lo);
    if missing <= 0.0 {
        return (lo, hi);
    }
    if toward > f64::EPSILON {
        (lo, hi + missing)
    } else if toward < -f64::EPSILON {
        (lo - missing, hi)
    } else {
        let half = (missing / 2.0).min(allowance);
        (lo - half, hi + half)
    }
}

/// A body outline for a symbol the library gave none.
///
/// Parts added through the library API arrive as pins and nothing else often
/// enough that this needs an answer. The editor used to fall back to a box
/// spanning the whole cell, which swallowed the very pins it was meant to sit
/// between — a DRV8313 drawn with all 28 of its pins inside its own body.
///
/// The pins already say where the body is: a lead ends where it meets the
/// body, so the box those inner ends span is the body. Nothing is invented
/// that the symbol did not already state.
fn synthesized_body(pins: &[SymbolPin]) -> Option<SymbolPrimitive> {
    if pins.is_empty() {
        return None;
    }

    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let (mut lead_x, mut lead_y) = (0.0f64, 0.0f64);
    // How much lead runs along each axis, ignoring direction: an edge no lead
    // comes in through is one the body may reach past.
    let (mut travel_x, mut travel_y) = (0.0f64, 0.0f64);
    // Shortest lead is what limits a body that has to straddle its pins.
    let mut room = f64::INFINITY;
    for pin in pins {
        let (x, y) = pin_inner(pin);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
        lead_x += x - pin.x;
        lead_y += y - pin.y;
        travel_x += (x - pin.x).abs();
        travel_y += (y - pin.y).abs();
        if pin.length > 0.0 {
            room = room.min(pin.length);
        }
    }
    if !min_x.is_finite() {
        return None;
    }

    // Leads with no length leave no room to draw a body in without covering
    // the pins, and nowhere to put one that the symbol asked for.
    let allowance = if room.is_finite() { room * 0.4 } else { 0.0 };
    let margin = SYNTHESIZED_BODY_MARGIN_MM.min(allowance);
    // Pins down the sides only: the body may breathe above and below them.
    let (margin_x, margin_y) = (
        if travel_x <= travel_y * 0.25 {
            margin
        } else {
            0.0
        },
        if travel_y <= travel_x * 0.25 {
            margin
        } else {
            0.0
        },
    );
    let (x1, x2) = grow_axis(min_x - margin_x, max_x + margin_x, lead_x, allowance);
    let (y1, y2) = grow_axis(min_y - margin_y, max_y + margin_y, lead_y, allowance);
    // Reversed bounds and effectively zero dimensions cannot form a body.
    if x2 < x1 || y2 < y1 || (x2 - x1).abs() < f64::EPSILON || (y2 - y1).abs() < f64::EPSILON {
        return None;
    }

    Some(SymbolPrimitive::Rectangle { x1, y1, x2, y2 })
}

/// How far a set of pin coordinates sits off the grid, taking the offset most
/// of them agree on. Subtracting it lands that majority exactly on the grid.
///
/// Residuals are bucketed at 1/100 px so float noise does not split a group,
/// and ties resolve to the smallest residual so the same symbol always lays out
/// the same way.
fn grid_alignment(values: impl Iterator<Item = f64>) -> f64 {
    let mut counts: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
    for value in values {
        let bucket = (value.rem_euclid(GRID_STEP_PX) * 100.0).round() as i64;
        *counts.entry(bucket).or_insert(0) += 1;
    }

    let mut best: Option<(i64, usize)> = None;
    for (bucket, count) in counts {
        if best.is_none_or(|(_, best_count)| count > best_count) {
            best = Some((bucket, count));
        }
    }

    let residual = best.map_or(0.0, |(bucket, _)| bucket as f64 / 100.0);
    // Move to whichever grid line is nearer.
    if residual > GRID_STEP_PX / 2.0 {
        residual - GRID_STEP_PX
    } else {
        residual
    }
}

/// Scale a symbol into its padded cell, the way the editor draws it.
fn symbol_layout(primitives: &[SymbolPrimitive], pins: &[SymbolPin]) -> ComponentLayout {
    // KiCad symbol space is Y-up; the sheet is Y-down.
    let to_screen = |x: f64, y: f64| (x, -y);

    let mut points: Vec<(f64, f64)> = Vec::new();
    for primitive in primitives {
        for (px, py) in primitive_points(primitive) {
            points.push(to_screen(px, py));
        }
    }

    struct PinPoint {
        number: String,
        name: String,
        cp: (f64, f64),
        inner: (f64, f64),
    }

    let pin_data: Vec<PinPoint> = pins
        .iter()
        .map(|pin| {
            let (inner_kx, inner_ky) = pin_inner(pin);
            PinPoint {
                number: pin.number.clone(),
                name: pin.name.clone().unwrap_or_default(),
                cp: to_screen(pin.x, pin.y),
                inner: to_screen(inner_kx, inner_ky),
            }
        })
        .collect();
    for pin in &pin_data {
        points.push(pin.cp);
        points.push(pin.inner);
    }

    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (x, y) in &points {
        min_x = min_x.min(*x);
        min_y = min_y.min(*y);
        max_x = max_x.max(*x);
        max_y = max_y.max(*y);
    }
    if !min_x.is_finite() {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 1.0;
        max_y = 1.0;
    }

    let width_mm = (max_x - min_x).max(0.1);
    let height_mm = (max_y - min_y).max(0.1);
    // Always the grid scale, however big that makes the symbol. Shrinking one to
    // fit a ceiling puts its pins closer together than the grid step they are
    // then snapped to, which silently merges neighbours onto a single point: a
    // 100-pin part was losing 68 of its pins that way. A big part draws big.
    let scale = SCALE_PX_PER_MM;

    let raw_width = width_mm * scale + 2.0 * CELL_PAD;
    let raw_height = height_mm * scale + 2.0 * CELL_PAD;
    let width = snap_to_step(raw_width, ROTATION_CENTER_STEP).max(ROTATION_CENTER_STEP);
    let height = snap_to_step(raw_height, ROTATION_CENTER_STEP).max(ROTATION_CENTER_STEP);
    let offset_x = (width - raw_width) / 2.0;
    let offset_y = (height - raw_height) / 2.0;

    let placed = |sx: f64, sy: f64| {
        (
            (sx - min_x) * scale + CELL_PAD + offset_x,
            (sy - min_y) * scale + CELL_PAD + offset_y,
        )
    };

    // Line the symbol up with the grid once, as a whole, rather than rounding
    // each pin onto it separately. Rounding pins one at a time drags a pin off
    // the point its own lead is drawn to — so the lead stops short of the body
    // — and where two neighbours round the same way, onto each other.
    let align_x = grid_alignment(pin_data.iter().map(|pin| placed(pin.cp.0, pin.cp.1).0));
    let align_y = grid_alignment(pin_data.iter().map(|pin| placed(pin.cp.0, pin.cp.1).1));
    let transform = |sx: f64, sy: f64| {
        let (x, y) = placed(sx, sy);
        (x - align_x, y - align_y)
    };

    // The primitives scaled into the same cell, so the editor draws them from
    // this instead of re-deriving the transform.
    let primitives: Vec<CellPrimitive> = primitives
        .iter()
        .map(|primitive| match primitive {
            SymbolPrimitive::Rectangle { x1, y1, x2, y2 } => {
                let (ax, ay) = transform(*x1, -*y1);
                let (bx, by) = transform(*x2, -*y2);
                CellPrimitive::Rectangle {
                    x1: ax.min(bx),
                    y1: ay.min(by),
                    x2: ax.max(bx),
                    y2: ay.max(by),
                }
            }
            SymbolPrimitive::Polyline { points } => CellPrimitive::Polyline {
                points: points
                    .iter()
                    .map(|point| {
                        let (x, y) = transform(point[0], -point[1]);
                        [x, y]
                    })
                    .collect(),
            },
            SymbolPrimitive::Circle { cx, cy, r } => {
                let (center_x, center_y) = transform(*cx, -*cy);
                let (edge_x, edge_y) = transform(*cx + *r, -*cy);
                CellPrimitive::Circle {
                    cx: center_x,
                    cy: center_y,
                    r: ((edge_x - center_x).powi(2) + (edge_y - center_y).powi(2)).sqrt(),
                }
            }
            SymbolPrimitive::Arc {
                x1,
                y1,
                xm,
                ym,
                x2,
                y2,
            } => {
                let (ax, ay) = transform(*x1, -*y1);
                let (mx, my) = transform(*xm, -*ym);
                let (bx, by) = transform(*x2, -*y2);
                CellPrimitive::Arc {
                    x1: ax,
                    y1: ay,
                    xm: mx,
                    ym: my,
                    x2: bx,
                    y2: by,
                }
            }
        })
        .collect();

    let layout_pins = pin_data
        .iter()
        .map(|pin| {
            let (cell_x, cell_y) = transform(pin.cp.0, pin.cp.1);
            let (inner_x, inner_y) = transform(pin.inner.0, pin.inner.1);
            // Only the connection point is snapped — a wire has to land on the
            // grid. The lead then keeps the length and direction the symbol
            // drew it with: snapped separately, a lead shorter than the grid
            // step rounds onto its own pin point, leaving a stub with no
            // length and a label with no direction to leave along.
            let x = snap_to_step(cell_x, GRID_STEP_PX);
            let y = snap_to_step(cell_y, GRID_STEP_PX);
            LayoutPin {
                number: pin.number.clone(),
                name: pin.name.clone(),
                x,
                y,
                inner_x: x + (inner_x - cell_x),
                inner_y: y + (inner_y - cell_y),
            }
        })
        .collect();

    ComponentLayout {
        width,
        height,
        cx: width / 2.0,
        cy: height / 2.0,
        pins: layout_pins,
        primitives,
        unresolved: false,
    }
}

/// Cell layout of one component: its library symbol, scaled onto the grid.
///
/// Pin count changes nothing here. What a 2-pin part is drawn like is a
/// question its symbol answers — a capacitor's plates are horizontal and its
/// pins stack vertically because that is how the library draws a capacitor —
/// and re-deciding it from the pin count only produced a second, disagreeing
/// answer for the parts that came from somewhere other than KiCad.
pub fn component_layout(
    graphic: Option<&SymbolGraphic>,
    symbol_ref: Option<&str>,
) -> ComponentLayout {
    let Some(graphic) = graphic else {
        return UNRESOLVED_LAYOUT;
    };
    let (primitives, pins) = select_unit(graphic, symbol_ref);
    if pins.is_empty() {
        return UNRESOLVED_LAYOUT;
    }

    // A symbol with no body of its own gets one derived from its own leads,
    // rather than leaving the editor to invent a box around the whole cell.
    let derived: Vec<SymbolPrimitive>;
    let primitives = if primitives.is_empty() {
        derived = synthesized_body(pins).into_iter().collect();
        &derived
    } else {
        primitives
    };

    symbol_layout(primitives, pins)
}

/// Bounds of a placed symbol after rotation, matching `layoutBoundsAt`.
pub fn layout_bounds_at(
    placement: &SymbolPlacement,
    layout: &ComponentLayout,
    rotation: f64,
) -> BoundsBox {
    let corners = [
        (0.0, 0.0),
        (layout.width, 0.0),
        (layout.width, layout.height),
        (0.0, layout.height),
    ]
    .map(|(x, y)| {
        let (rx, ry) = rotate_point_around(x, y, layout.cx, layout.cy, rotation);
        (placement.x + rx, placement.y + ry)
    });

    BoundsBox {
        left: corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min),
        right: corners
            .iter()
            .map(|c| c.0)
            .fold(f64::NEG_INFINITY, f64::max),
        top: corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min),
        bottom: corners
            .iter()
            .map(|c| c.1)
            .fold(f64::NEG_INFINITY, f64::max),
    }
}

/// Sheet position of one pin of a placed component.
pub fn pin_point(
    placement: &SymbolPlacement,
    layout: &ComponentLayout,
    rotation: f64,
    pin: &LayoutPin,
) -> (f64, f64) {
    let (rx, ry) = rotate_point_around(pin.x, pin.y, layout.cx, layout.cy, rotation);
    (placement.x + rx, placement.y + ry)
}
