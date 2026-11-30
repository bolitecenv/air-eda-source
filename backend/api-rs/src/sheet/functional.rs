//! Explicit functional groups supplied by the designer before wiring.
//! Connectivity alone cannot distinguish two functions sharing a rail or bus.
use super::arrange::{arrange, ArrangeOptions, Arrangement};
use super::layout::{layout_bounds_at, resolve_component_graphic, BoundsBox};
use crate::kicad_symbol::SymbolGraphic;
use core_rs::{Project, SymbolPlacement};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Deserialize)]
pub struct FunctionalBlock {
    pub name: String,
    /// Physical component IDs, in desired reading order; all symbol units follow.
    pub component_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct BlockBounds {
    pub name: String,
    pub component_ids: Vec<String>,
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

const GRID: f64 = super::router::SCHEMATIC_GRID;
const UNITS_PER_MM: f64 = 20.0 / 2.54;
fn up(value: f64) -> f64 {
    (value / GRID).ceil() * GRID
}
fn union(a: BoundsBox, b: BoundsBox) -> BoundsBox {
    BoundsBox {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// A full partition makes omissions and accidental cross-block membership errors,
/// rather than silently sending forgotten parts into a distant passive column.
pub fn arrange_functional(
    project: &Project,
    graphics: &HashMap<String, SymbolGraphic>,
    options: &ArrangeOptions,
    blocks: &[FunctionalBlock],
) -> Result<Arrangement, String> {
    if !options.origin_x.is_finite()
        || !options.origin_y.is_finite()
        || [options.gap, options.zone_gap, options.max_height]
            .iter()
            .any(|v| !v.is_finite() || *v < GRID)
    {
        return Err("arrangement coordinates must be finite; gap, zone_gap and max_height must be at least 20 canvas units".into());
    }
    if blocks.is_empty() {
        return Ok(arrange(project, graphics, options));
    }
    let known: BTreeSet<_> = project
        .schematic
        .components
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    let mut assigned = BTreeSet::new();
    let mut names = BTreeSet::new();
    for block in blocks {
        if block.name.trim().is_empty()
            || !names.insert(block.name.trim())
            || block.component_ids.is_empty()
        {
            return Err(
                "functional blocks require unique nonempty names and nonempty component_ids".into(),
            );
        }
        for id in &block.component_ids {
            if !known.contains(id.as_str()) {
                return Err(format!("unknown component in functional block: {id}"));
            }
            if !assigned.insert(id.as_str()) {
                return Err(format!(
                    "component belongs to more than one functional block: {id}"
                ));
            }
        }
    }
    if assigned != known {
        return Err(format!(
            "functional blocks must include every component; missing: {}",
            known
                .difference(&assigned)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let mut views = BTreeMap::new();
    let mut cells = BTreeMap::new();
    for component in &project.schematic.components {
        let graphic = resolve_component_graphic(graphics, component.symbol_ref.as_deref());
        let mut keys = Vec::new();
        for (key, _, cell) in
            super::symbol_units::views(component, &project.schematic.layout, graphic)
        {
            keys.push(key.clone());
            cells.insert(key, cell);
        }
        views.insert(component.id.clone(), keys);
    }
    let mut placements = project.schematic.layout.components.clone();
    let mut occupied = Vec::new();
    if !options.replace {
        for (key, cell) in &cells {
            if let Some(p) = placements.get(key) {
                occupied.push(layout_bounds_at(p, cell, p.rotation));
            }
        }
    }
    let page_right = project
        .schematic
        .layout
        .page
        .as_ref()
        .map(|page| (page.width_mm - 10.0) * UNITS_PER_MM)
        .filter(|right| right.is_finite() && *right > options.origin_x + GRID)
        .unwrap_or(options.origin_x + 1600.0);
    let row_width = (page_right - options.origin_x).clamp(GRID, 800.0);
    let mut x = up(options.origin_x);
    let mut y = up(options.origin_y);
    let mut row_bottom = y;
    let mut result = Vec::new();
    let mut kept = 0;
    for block in blocks {
        let mut local = Vec::new();
        let mut retained: Option<BoundsBox> = None;
        let (mut lx, mut ly, mut line_height, mut width, mut height) =
            (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for id in &block.component_ids {
            for key in &views[id] {
                let cell = &cells[key];
                if !options.replace {
                    if let Some(p) = placements.get(key) {
                        let b = layout_bounds_at(p, cell, p.rotation);
                        retained = Some(retained.map_or(b, |a| union(a, b)));
                        kept += 1;
                        continue;
                    }
                }
                if lx > 0.0 && lx + cell.width > row_width {
                    lx = 0.0;
                    ly = up(ly + line_height + options.gap);
                    line_height = 0.0;
                }
                local.push((key.clone(), lx, ly));
                width = width.max(lx + cell.width);
                height = height.max(ly + cell.height);
                lx = up(lx + cell.width + options.gap);
                line_height = line_height.max(cell.height);
            }
        }
        let bounds = if local.is_empty() {
            retained.expect("nonempty block has symbol views")
        } else {
            if x > up(options.origin_x) && x + width > page_right {
                x = up(options.origin_x);
                y = up(row_bottom + options.zone_gap);
            }
            // Preserved placements (including rotated units) are real obstacles.
            // Translate the complete new group, keeping its local shape intact.
            loop {
                let blocker = occupied
                    .iter()
                    .filter(|b| {
                        x < b.right + options.gap
                            && x + width + options.gap > b.left
                            && y < b.bottom + options.gap
                            && y + height + options.gap > b.top
                    })
                    .map(|b| b.bottom)
                    .max_by(f64::total_cmp);
                let Some(bottom) = blocker else {
                    break;
                };
                y = up(bottom + options.gap);
            }
            let b = BoundsBox {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            for (key, dx, dy) in local {
                placements.insert(
                    key,
                    SymbolPlacement {
                        x: x + dx,
                        y: y + dy,
                        rotation: 0.0,
                    },
                );
            }
            occupied.push(b);
            row_bottom = row_bottom.max(b.bottom);
            x = up(b.right + options.zone_gap);
            retained.map_or(b, |a| union(a, b))
        };
        result.push(BlockBounds {
            name: block.name.clone(),
            component_ids: block.component_ids.clone(),
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
        });
    }
    Ok(Arrangement {
        placements,
        zones: vec![],
        blocks: result,
        kept,
    })
}
