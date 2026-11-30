//! Where a symbol goes on the sheet.
//!
//! A schematic is read, not traced. The netlist is the same however the symbols
//! are scattered, so the only thing placement buys is whether a person can find
//! the power entry, see which caps belong to which chip, and follow a signal
//! without their eye crossing twelve unrelated wires. That is a layout problem
//! with a conventional answer — power on the left, the chip in the middle,
//! its decoupling beside it, connectors on the outside — and this is that
//! answer, applied deterministically.
//!
//! It exists mainly because an agent building a board over MCP has no other way
//! to place anything: without a tool that hands out coordinates, it invents
//! them, and what comes out is a diagonal cascade of parts with rails wired
//! across the whole drawing. Roles are inferred here rather than declared, and
//! the same inference backs the readability rules in `check`, so a sheet placed
//! by hand is judged by the same standard as one placed here.

use super::layout::component_layout;
use crate::kicad_symbol::SymbolGraphic;
use core_rs::{Project, SymbolPlacement};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The schematic grid everything lands on.
const GRID: f64 = super::router::SCHEMATIC_GRID;

/// What a component is for, which is what decides where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    /// Power entry and the rail glyphs: where the board's supply comes in.
    Power,
    /// Bypass and bulk capacitors — the parts that are only there to sit next
    /// to something else's power pins.
    Decoupling,
    /// The parts the board is about.
    Ic,
    /// Resistors, diodes, and the rest of the small signal parts.
    Passive,
    /// Anything the outside world plugs into.
    Connector,
}

impl Zone {
    /// Left-to-right order. Decoupling sits immediately before the ICs because
    /// that is what it belongs to; connectors go last because a reader looks
    /// for them at the edge.
    pub const ORDER: [Zone; 5] = [
        Zone::Power,
        Zone::Decoupling,
        Zone::Ic,
        Zone::Passive,
        Zone::Connector,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Zone::Power => "Power",
            Zone::Decoupling => "Decoupling",
            Zone::Ic => "ICs",
            Zone::Passive => "Passives",
            Zone::Connector => "Connectors",
        }
    }
}

const GROUNDS: [&str; 8] = [
    "GND", "VSS", "AGND", "DGND", "VSSA", "GNDA", "PGND", "EARTH",
];
// VM is the motor supply on every gate driver that has one, and a board that
// runs one has its VM on as many pins as its logic rail.
const SUPPLIES: [&str; 9] = [
    "VCC", "VDD", "VBUS", "VIN", "VOUT", "VBAT", "AVDD", "AVCC", "VM",
];

/// A ground, by the names schematics have always used for one.
///
/// Which glyph a power port is drawn with follows from this, so it lives with
/// the rail rules rather than being guessed again wherever a port is made. A
/// negative supply is deliberately not one: "-12V" is a rail, not a ground.
pub fn is_ground_rail(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    GROUNDS.iter().any(|rail| upper.starts_with(rail))
}

/// A rail: a net that supplies functional blocks. Wire it locally and use
/// labels between blocks. Recognised by name because that is how schematics have
/// always named them, and the alternative — inferring it from pin count — calls
/// a wide data bus a rail.
pub fn is_rail_net(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    if upper.starts_with('+') || upper.starts_with('-') {
        return true;
    }
    // Unsigned voltage names are common on MCU modules (3V3, 1V8, 5V).
    // Match the whole name: 3V3_EN / 5V_SENSE are signals, not supplies.
    if let Some((whole, fraction)) = upper.split_once('V') {
        if !whole.is_empty()
            && whole.bytes().all(|c| c.is_ascii_digit())
            && fraction.bytes().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    is_ground_rail(&upper) || SUPPLIES.iter().any(|rail| upper.starts_with(rail))
}

/// Pin count used as a fallback for ICs without a conventional U reference.
/// A U-designated IC can have fewer pins (for example a six-pin regulator).
const IC_PIN_COUNT: usize = 8;

/// What each component is, worked out from its symbol and what it is wired to.
///
/// Deliberately not stored on the component: a role is an observation about the
/// design as it stands, and one that changes the moment a cap is rewired. A
/// stored role would go stale silently and then place parts wrongly forever.
pub fn component_zones(
    project: &Project,
    graphics: &HashMap<String, SymbolGraphic>,
) -> BTreeMap<String, Zone> {
    let rails: BTreeSet<&str> = project
        .schematic
        .nets
        .iter()
        .filter(|net| is_rail_net(&net.name))
        .map(|net| net.name.as_str())
        .collect();

    // Which nets each component's pins sit on.
    let mut nets_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for net in &project.schematic.nets {
        for pin in &net.pins {
            let component_id = pin.split(':').next().unwrap_or_default();
            nets_of
                .entry(component_id)
                .or_default()
                .insert(net.name.as_str());
        }
    }

    project
        .schematic
        .components
        .iter()
        .map(|component| {
            let symbol_ref = component.symbol_ref.as_deref();
            let graphic = super::layout::resolve_component_graphic(graphics, symbol_ref);
            let prefix = refdes_prefix(&component.refdes);
            let pin_count = component_layout(graphic, symbol_ref).pins.len();
            let on = nets_of.get(component.id.as_str());
            let rail_pins = on
                .map(|nets| nets.iter().filter(|net| rails.contains(*net)).count())
                .unwrap_or(0);
            let only_rails = on.is_some_and(|nets| nets.len() == rail_pins) && rail_pins > 0;

            let zone = if super::is_power_symbol(graphic) {
                Zone::Power
            } else if matches!(prefix.as_str(), "J" | "P" | "CN" | "X" | "CON") {
                // A connector carrying nothing but rails is the power entry.
                if only_rails {
                    Zone::Power
                } else {
                    Zone::Connector
                }
            } else if (prefix == "U" && pin_count >= 3) || pin_count >= IC_PIN_COUNT {
                Zone::Ic
            } else if prefix == "C" && only_rails {
                // A capacitor with both ends on rails is not part of the
                // signal path; it is there to hold a rail still.
                Zone::Decoupling
            } else {
                Zone::Passive
            };
            (component.id.clone(), zone)
        })
        .collect()
}

fn refdes_prefix(refdes: &str) -> String {
    refdes
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '#')
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Sort key that puts R2 before R10, which plain string order does not.
fn refdes_key(refdes: &str) -> (String, u64, String) {
    let prefix = refdes_prefix(refdes);
    let digits: String = refdes
        .chars()
        .skip(prefix.len())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (
        prefix,
        digits.parse().unwrap_or(u64::MAX),
        refdes.to_string(),
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct ZoneBounds {
    pub zone: Zone,
    pub label: &'static str,
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    /// Refdes of everything placed in it, so a caller can say what went where.
    pub components: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ArrangeOptions {
    pub origin_x: f64,
    pub origin_y: f64,
    /// Clear space between two symbols inside a zone.
    pub gap: f64,
    /// Clear space between zones. Wide enough to read as a break.
    pub zone_gap: f64,
    /// A zone taller than this starts another column inside itself.
    pub max_height: f64,
    /// Re-place everything rather than only what has no placement yet.
    pub replace: bool,
}

impl Default for ArrangeOptions {
    fn default() -> Self {
        Self {
            origin_x: 100.0,
            origin_y: 100.0,
            gap: 2.0 * GRID,
            zone_gap: 8.0 * GRID,
            max_height: 1400.0,
            replace: false,
        }
    }
}

pub struct Arrangement {
    pub placements: BTreeMap<String, SymbolPlacement>,
    pub zones: Vec<ZoneBounds>,
    pub blocks: Vec<super::functional::BlockBounds>,
    /// Components left where they were because `replace` was off.
    pub kept: usize,
}

fn snap(value: f64) -> f64 {
    (value / GRID).round() * GRID
}

/// Lay the sheet out in zones. Returns the full placement map to write, so the
/// caller applies it through the same ChangeSet path as any other layout edit.
pub fn arrange(
    project: &Project,
    graphics: &HashMap<String, SymbolGraphic>,
    options: &ArrangeOptions,
) -> Arrangement {
    let physical_zones = component_zones(project, graphics);
    let existing = &project.schematic.layout.components;
    let mut zones = BTreeMap::new();
    let mut sizes: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut refdes: BTreeMap<String, String> = BTreeMap::new();
    for component in &project.schematic.components {
        let graphic =
            super::layout::resolve_component_graphic(graphics, component.symbol_ref.as_deref());
        for (key, reference, cell) in
            super::symbol_units::views(component, &project.schematic.layout, graphic)
        {
            zones.insert(key.clone(), physical_zones[&component.id]);
            sizes.insert(key.clone(), (cell.width, cell.height));
            refdes.insert(key, reference);
        }
    }

    let mut placements = existing.clone();
    let mut bounds: Vec<ZoneBounds> = Vec::new();
    let mut kept = 0usize;
    let mut zone_left = snap(options.origin_x);

    // Where things already are. A kept part holds its old position, which is
    // rarely the slot the packing would have given it, so its slot is still
    // free and the next part would be dropped straight on top of it. Every
    // placement that survives this call therefore has to be avoided explicitly.
    let mut occupied: Vec<(f64, f64, f64, f64)> = if options.replace {
        Vec::new()
    } else {
        existing
            .iter()
            .filter(|(id, _)| sizes.contains_key(*id))
            .map(|(id, placement)| {
                let (width, height) = sizes.get(id.as_str()).copied().unwrap_or((120.0, 60.0));
                (
                    placement.x,
                    placement.y,
                    placement.x + width,
                    placement.y + height,
                )
            })
            .collect()
    };
    let clashes = |occupied: &[(f64, f64, f64, f64)], x: f64, y: f64, w: f64, h: f64| {
        occupied.iter().any(|(left, top, right, bottom)| {
            x < *right - 1.0 && x + w > *left + 1.0 && y < *bottom - 1.0 && y + h > *top + 1.0
        })
    };

    for zone in Zone::ORDER {
        let mut members: Vec<&str> = zones
            .iter()
            .filter(|(_, value)| **value == zone)
            .map(|(id, _)| id.as_str())
            .collect();
        if members.is_empty() {
            continue;
        }
        members
            .sort_by_key(|id| refdes_key(refdes.get(*id).map(String::as_str).unwrap_or_default()));

        let mut column_left = zone_left;
        let mut column_width: f64 = 0.0;
        let mut y = snap(options.origin_y);
        let mut zone_right = zone_left;
        let mut zone_bottom = y;
        let mut placed_refdes: Vec<String> = Vec::new();

        for id in members {
            let (width, height) = sizes.get(id).copied().unwrap_or((120.0, 60.0));
            placed_refdes.push(refdes.get(id).map(String::as_str).unwrap_or(id).to_string());

            if !options.replace && existing.contains_key(id) {
                // Left where it is, and its box is already in `occupied`. It
                // does not consume a slot here.
                kept += 1;
                if let Some(placement) = existing.get(id) {
                    zone_right = zone_right.max(placement.x + width);
                    zone_bottom = zone_bottom.max(placement.y + height);
                }
                continue;
            }

            // Walk down the column to the first slot that is both inside the
            // zone and clear of everything already placed.
            loop {
                // A zone grows down until it would run off the sheet, then
                // starts a fresh column beside itself rather than growing
                // without bound.
                if y > snap(options.origin_y)
                    && y + height > snap(options.origin_y) + options.max_height
                {
                    column_left = snap(column_left + column_width + options.gap);
                    column_width = 0.0;
                    y = snap(options.origin_y);
                }
                if !clashes(&occupied, column_left, y, width, height) {
                    break;
                }
                y = snap(y + GRID);
            }

            placements.insert(
                id.to_string(),
                SymbolPlacement {
                    x: column_left,
                    y,
                    rotation: 0.0,
                },
            );
            occupied.push((column_left, y, column_left + width, y + height));

            column_width = column_width.max(width);
            zone_right = zone_right.max(column_left + width);
            y = snap(y + height + options.gap);
            zone_bottom = zone_bottom.max(y - options.gap);
        }

        bounds.push(ZoneBounds {
            zone,
            label: zone.label(),
            left: zone_left,
            top: snap(options.origin_y),
            right: zone_right,
            bottom: zone_bottom,
            components: placed_refdes,
        });
        zone_left = snap(zone_right + options.zone_gap);
    }

    Arrangement {
        placements,
        zones: bounds,
        blocks: vec![],
        kept,
    }
}
