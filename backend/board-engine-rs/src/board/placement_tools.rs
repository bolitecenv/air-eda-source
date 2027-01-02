//! High-level placement planning primitives: anchor-aware batch moves,
//! pin-proximity placement, alignment/distribution, board-edge snapping, and
//! outline-resize reflow.
//!
//! All planners return deterministic `ChangeSetOperation::MovePart` lists and
//! compact summaries without mutating the project, leaving persistence and undo
//! to the API changeset path.

use crate::common::footprint::{
    courtyard_bounds, courtyard_signed_gap, resolve_board_pads, resolve_part_geometry,
    resolved_courtyard_corners, ResolvedGeom,
};
use crate::common::geometry::{
    board_outline_polygon, point_in_polygon, segment_polygon_boundary_distance,
    transform_footprint_point,
};
use crate::ComponentFootprint;
use core_rs::{BoardPart, ChangeSetOperation, Project};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const CANVAS_PER_MM: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveAnchor {
    Origin,
    Center,
    Pin1,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MovePartSpec {
    pub part_id: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub center_x: Option<f64>,
    pub center_y: Option<f64>,
    pub pin1_x: Option<f64>,
    pub pin1_y: Option<f64>,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    pub rotation: Option<f64>,
    pub flipped: Option<bool>,
    pub layer: Option<String>,
    pub anchor: Option<MoveAnchor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MovedPartSummary {
    pub part_id: String,
    pub refdes: String,
    pub x: f64,
    pub y: f64,
    pub center: [f64; 2],
    pub rotation: f64,
    pub layer: String,
    pub flipped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub courtyard_bounds: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MovePartsPlan {
    #[serde(skip_serializing)]
    pub operations: Vec<ChangeSetOperation>,
    pub moved: Vec<MovedPartSummary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaceNearPinRequest {
    pub part_id: String,
    pub target_part_id: String,
    pub target_pin: String,
    #[serde(default = "default_auto_side")]
    pub side: String,
    #[serde(default = "default_near_clearance_mm")]
    pub clearance_mm: f64,
    #[serde(default = "default_true")]
    pub prefer_net_pad: bool,
    #[serde(default)]
    pub preview: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlaceNearPinResult {
    #[serde(skip_serializing)]
    pub plan: MovePartsPlan,
    pub chosen_side: String,
    pub chosen_rotation: f64,
    pub pin_distance_mm: f64,
    pub clearance_ok: bool,
    pub inside_outline: bool,
    pub moved: Vec<MovedPartSummary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AlignPartsRequest {
    pub part_ids: Vec<String>,
    pub axis: String,
    #[serde(default = "default_align_mode")]
    pub align: String,
    #[serde(default = "default_distribute_none")]
    pub distribute: String,
    pub spacing_mm: Option<f64>,
    pub anchor_value: Option<f64>,
    #[serde(default)]
    pub preview: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SnapToEdgeRequest {
    pub part_id: String,
    pub edge: String,
    #[serde(default)]
    pub overhang_mm: f64,
    pub along_mm: Option<f64>,
    pub rotation: Option<f64>,
    #[serde(default)]
    pub preview: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReflowIntoOutlineRequest {
    #[serde(default = "default_reflow_margin_mm")]
    pub margin_mm: f64,
    #[serde(default)]
    pub include_edge_connectors: bool,
    #[serde(default = "default_true")]
    pub preview: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReflowIntoOutlineResult {
    #[serde(skip_serializing)]
    pub plan: MovePartsPlan,
    pub moved: Vec<MovedPartSummary>,
    pub skipped_locked: Vec<String>,
    pub skipped_edge_connectors: Vec<String>,
    pub unresolved: Vec<String>,
}

fn default_auto_side() -> String {
    "auto".into()
}
fn default_near_clearance_mm() -> f64 {
    0.25
}
fn default_true() -> bool {
    true
}
fn default_align_mode() -> String {
    "center".into()
}
fn default_distribute_none() -> String {
    "none".into()
}
fn default_reflow_margin_mm() -> f64 {
    0.5
}

pub fn part_courtyard_at(
    part: &BoardPart,
    geom: &ResolvedGeom,
    x: f64,
    y: f64,
    rotation: f64,
    flipped: bool,
) -> [(f64, f64); 4] {
    let probe = BoardPart {
        x,
        y,
        rotation,
        flipped,
        ..part.clone()
    };
    resolved_courtyard_corners(&probe, geom)
}

pub fn courtyard_center_offset(
    part: &BoardPart,
    geom: &ResolvedGeom,
    rotation: f64,
    flipped: bool,
) -> (f64, f64) {
    let corners = part_courtyard_at(part, geom, 0.0, 0.0, rotation, flipped);
    let b = courtyard_bounds(&corners);
    ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0)
}

pub fn origin_for_center(
    part: &BoardPart,
    geom: Option<&ResolvedGeom>,
    rotation: f64,
    flipped: bool,
    cx: f64,
    cy: f64,
) -> (f64, f64) {
    match geom {
        Some(g) => {
            let (ox, oy) = courtyard_center_offset(part, g, rotation, flipped);
            (cx - ox, cy - oy)
        }
        None => (cx, cy),
    }
}

pub fn origin_for_pin1(
    geom: &ResolvedGeom,
    rotation: f64,
    flipped: bool,
    px: f64,
    py: f64,
) -> Option<(f64, f64)> {
    let pad = geom
        .pads
        .iter()
        .find(|p| p.pin.trim() == "1")
        .or_else(|| geom.pads.first())?;
    let (lx, ly) = transform_footprint_point(
        geom.width,
        geom.height,
        rotation,
        flipped,
        pad.cx,
        pad.cy,
    );
    Some((px - lx, py - ly))
}

fn check_part_lock(
    part: &BoardPart,
    new_x: f64,
    new_y: f64,
    new_rotation: f64,
    new_layer: &str,
    new_flipped: bool,
) -> Result<(), String> {
    let Some(lock) = &part.lock else {
        return Ok(());
    };
    let Some(tol_mm) = lock.tolerance_mm else {
        return Err(format!(
            "Part {} ({}) is locked and cannot be moved",
            part.refdes, part.id
        ));
    };
    if (new_rotation - part.rotation).abs() > 1e-6
        || new_layer != part.layer
        || new_flipped != part.flipped
    {
        return Err(format!(
            "Part {} ({}) has a position-tolerance lock and cannot rotate or change side",
            part.refdes, part.id
        ));
    }
    let anchor = lock.anchor.unwrap_or([part.x, part.y]);
    let dist_mm = (new_x - anchor[0]).hypot(new_y - anchor[1]) / CANVAS_PER_MM;
    if dist_mm > tol_mm + 1e-6 {
        return Err(format!(
            "Part {} ({}) exceeds lock tolerance ({:.2} mm > {:.2} mm)",
            part.refdes, part.id, dist_mm, tol_mm
        ));
    }
    Ok(())
}

fn part_summary(part: &BoardPart, geom: Option<&ResolvedGeom>, x: f64, y: f64, rotation: f64, layer: String, flipped: bool) -> MovedPartSummary {
    let corners = geom.map(|g| part_courtyard_at(part, g, x, y, rotation, flipped));
    let bounds = corners.as_ref().map(courtyard_bounds);
    let center = match bounds {
        Some((x0, y0, x1, y1)) => [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
        None => [x, y],
    };
    MovedPartSummary {
        part_id: part.id.clone(),
        refdes: part.refdes.clone(),
        x,
        y,
        center,
        rotation,
        layer,
        flipped,
        courtyard_bounds: bounds.map(|(x0, y0, x1, y1)| [x0, y0, x1, y1]),
    }
}

pub fn plan_move_parts(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    specs: &[MovePartSpec],
) -> Result<MovePartsPlan, String> {
    if specs.is_empty() {
        return Err("move_parts requires at least one part operation".into());
    }
    let mut operations = Vec::with_capacity(specs.len());
    let mut moved = Vec::with_capacity(specs.len());

    for spec in specs {
        let part = project
            .board
            .parts
            .iter()
            .find(|p| p.id == spec.part_id || p.refdes == spec.part_id)
            .ok_or_else(|| format!("Part not found: {}", spec.part_id))?;

        let new_rot = spec.rotation.unwrap_or(part.rotation);
        let new_layer = match &spec.layer {
            Some(l) if l == "front" || l == "back" => l.clone(),
            Some(l) => return Err(format!("Invalid layer '{l}' for {}", part.refdes)),
            None => part.layer.clone(),
        };
        let new_flipped = spec.flipped.unwrap_or_else(|| new_layer == "back");
        if !new_rot.is_finite() {
            return Err(format!("Non-finite rotation for {}", part.refdes));
        }

        let geom = resolve_part_geometry(&part.footprint_ref, library);
        let cur_bounds = geom
            .as_ref()
            .map(|g| courtyard_bounds(&resolved_courtyard_corners(part, g)));
        let (cur_cx, cur_cy) = cur_bounds
            .map(|(x0, y0, x1, y1)| ((x0 + x1) / 2.0, (y0 + y1) / 2.0))
            .unwrap_or((part.x, part.y));

        let anchor = spec.anchor.unwrap_or(MoveAnchor::Origin);
        let (mut new_x, mut new_y) = (part.x, part.y);

        if spec.center_x.is_some() || spec.center_y.is_some() {
            let cx = spec.center_x.unwrap_or(cur_cx);
            let cy = spec.center_y.unwrap_or(cur_cy);
            if !cx.is_finite() || !cy.is_finite() {
                return Err(format!("Non-finite center coordinates for {}", part.refdes));
            }
            (new_x, new_y) = origin_for_center(part, geom.as_ref(), new_rot, new_flipped, cx, cy);
        } else if spec.pin1_x.is_some() || spec.pin1_y.is_some() {
            let g = geom.as_ref().ok_or_else(|| {
                format!("Footprint geometry missing for pin1 anchor on {}", part.refdes)
            })?;
            let pad = g
                .pads
                .iter()
                .find(|p| p.pin.trim() == "1")
                .or_else(|| g.pads.first())
                .ok_or_else(|| format!("Part {} has no pads for pin1 anchor", part.refdes))?;
            let (cur_px, cur_py) = {
                let (lx, ly) = transform_footprint_point(
                    g.width,
                    g.height,
                    part.rotation,
                    part.flipped,
                    pad.cx,
                    pad.cy,
                );
                (part.x + lx, part.y + ly)
            };
            let px = spec.pin1_x.unwrap_or(cur_px);
            let py = spec.pin1_y.unwrap_or(cur_py);
            if !px.is_finite() || !py.is_finite() {
                return Err(format!("Non-finite pin1 coordinates for {}", part.refdes));
            }
            (new_x, new_y) = origin_for_pin1(g, new_rot, new_flipped, px, py).unwrap();
        } else if spec.dx.is_some() || spec.dy.is_some() {
            let dx = spec.dx.unwrap_or(0.0);
            let dy = spec.dy.unwrap_or(0.0);
            if !dx.is_finite() || !dy.is_finite() {
                return Err(format!("Non-finite delta for {}", part.refdes));
            }
            (new_x, new_y) = origin_for_center(
                part,
                geom.as_ref(),
                new_rot,
                new_flipped,
                cur_cx + dx,
                cur_cy + dy,
            );
        } else if spec.x.is_some() || spec.y.is_some() {
            match anchor {
                MoveAnchor::Origin => {
                    new_x = spec.x.unwrap_or(part.x);
                    new_y = spec.y.unwrap_or(part.y);
                }
                MoveAnchor::Center => {
                    let cx = spec.x.unwrap_or(cur_cx);
                    let cy = spec.y.unwrap_or(cur_cy);
                    (new_x, new_y) =
                        origin_for_center(part, geom.as_ref(), new_rot, new_flipped, cx, cy);
                }
                MoveAnchor::Pin1 => {
                    let g = geom.as_ref().ok_or_else(|| {
                        format!("Footprint geometry missing for pin1 anchor on {}", part.refdes)
                    })?;
                    let (cur_px, cur_py) = origin_for_pin1(g, part.rotation, part.flipped, 0.0, 0.0)
                        .map(|(ox, oy)| (part.x - ox, part.y - oy))
                        .ok_or_else(|| format!("Part {} has no pads for pin1 anchor", part.refdes))?;
                    let px = spec.x.unwrap_or(cur_px);
                    let py = spec.y.unwrap_or(cur_py);
                    (new_x, new_y) = origin_for_pin1(g, new_rot, new_flipped, px, py).unwrap();
                }
            }
        } else if spec.rotation.is_some() || spec.flipped.is_some() || spec.layer.is_some() {
            // Preserve center on pure rotation/flip when anchor is center, else preserve origin.
            if matches!(anchor, MoveAnchor::Center) {
                (new_x, new_y) = origin_for_center(
                    part,
                    geom.as_ref(),
                    new_rot,
                    new_flipped,
                    cur_cx,
                    cur_cy,
                );
            }
        } else {
            return Err(format!("move_parts spec for {} changes no fields", part.refdes));
        }

        if !new_x.is_finite() || !new_y.is_finite() {
            return Err(format!("Non-finite target coordinates for {}", part.refdes));
        }
        check_part_lock(part, new_x, new_y, new_rot, &new_layer, new_flipped)?;

        operations.push(ChangeSetOperation::MovePart {
            part_id: part.id.clone(),
            x: Some(new_x),
            y: Some(new_y),
            rotation: spec.rotation.map(|_| new_rot),
            flipped: spec.flipped.or_else(|| spec.layer.as_ref().map(|_| new_flipped)),
            layer: spec.layer.as_ref().map(|_| new_layer.clone()),
        });
        moved.push(part_summary(
            part,
            geom.as_ref(),
            new_x,
            new_y,
            new_rot,
            new_layer,
            new_flipped,
        ));
    }

    Ok(MovePartsPlan { operations, moved })
}

fn find_part<'a>(project: &'a Project, key: &str) -> Result<&'a BoardPart, String> {
    project
        .board
        .parts
        .iter()
        .find(|p| p.id == key || p.refdes == key)
        .ok_or_else(|| format!("Part not found: {key}"))
}

fn corners_inside_outline(corners: &[(f64, f64); 4], outline: Option<&Vec<[f64; 2]>>) -> bool {
    let Some(poly) = outline else {
        return true;
    };
    corners
        .iter()
        .all(|&(x, y)| point_in_polygon(x, y, poly))
}

pub fn plan_place_near_pin(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    req: &PlaceNearPinRequest,
) -> Result<PlaceNearPinResult, String> {
    if !req.clearance_mm.is_finite() || req.clearance_mm < 0.0 {
        return Err("clearance_mm must be finite and >= 0".into());
    }
    let part = find_part(project, &req.part_id)?;
    let target = find_part(project, &req.target_part_id)?;
    if part.id == target.id {
        return Err("part_id and target_part_id must refer to different parts".into());
    }
    let geom = resolve_part_geometry(&part.footprint_ref, library)
        .ok_or_else(|| format!("Footprint geometry missing for {}", part.refdes))?;
    let target_geom = resolve_part_geometry(&target.footprint_ref, library)
        .ok_or_else(|| format!("Footprint geometry missing for {}", target.refdes))?;

    let pads = resolve_board_pads(project, library);
    let target_pad = pads
        .iter()
        .find(|p| {
            (p.component_id == target.component_id
                || p.refdes.eq_ignore_ascii_case(&target.refdes))
                && p.pin.trim() == req.target_pin.trim()
        })
        .ok_or_else(|| {
            format!(
                "Pad '{}' not found on target part {}",
                req.target_pin, target.refdes
            )
        })?;
    let target_net = target_pad.net.as_deref();

    // Find which pin of `part` should face `target_pad`.
    let preferred_pin: String = if req.prefer_net_pad {
        if let Some(net) = target_net {
            pads.iter()
                .find(|p| {
                    (p.component_id == part.component_id
                        || p.refdes.eq_ignore_ascii_case(&part.refdes))
                        && p.net.as_deref() == Some(net)
                })
                .map(|p| p.pin.clone())
                .unwrap_or_else(|| "1".into())
        } else {
            "1".into()
        }
    } else {
        "1".into()
    };
    let facing_pad = geom
        .pads
        .iter()
        .find(|gp| gp.pin.trim() == preferred_pin.trim())
        .or_else(|| geom.pads.first())
        .ok_or_else(|| format!("Part {} has no pads", part.refdes))?;

    let target_bounds = courtyard_bounds(&resolved_courtyard_corners(target, &target_geom));
    let clearance = req.clearance_mm * CANVAS_PER_MM;
    let outline = board_outline_polygon(&project.board);

    let part_through = geom.pads.iter().any(|p| p.plated);
    let other_courtyards: Vec<[(f64, f64); 4]> = project
        .board
        .parts
        .iter()
        .filter(|other| other.id != part.id)
        .filter_map(|other| {
            let og = resolve_part_geometry(&other.footprint_ref, library)?;
            let other_through = og.pads.iter().any(|p| p.plated);
            if other.layer != part.layer && !part_through && !other_through {
                return None;
            }
            Some(resolved_courtyard_corners(other, &og))
        })
        .collect();

    let sides: Vec<&str> = match req.side.as_str() {
        "auto" => vec!["north", "south", "east", "west"],
        s @ ("north" | "south" | "east" | "west") => vec![s],
        other => return Err(format!("Invalid side '{other}'; use auto, north, south, east, or west")),
    };

    #[derive(Clone)]
    struct Candidate {
        side: &'static str,
        rot: f64,
        x: f64,
        y: f64,
        clearance_ok: bool,
        inside_outline: bool,
        min_gap: f64,
        pin_dist: f64,
    }

    let mut best: Option<Candidate> = None;

    for &side in &sides {
        for rot in [0.0, 90.0, 180.0, 270.0] {
            let local_corners = part_courtyard_at(part, &geom, 0.0, 0.0, rot, part.flipped);
            let lb = courtyard_bounds(&local_corners);
            let hw = (lb.2 - lb.0) / 2.0;
            let hh = (lb.3 - lb.1) / 2.0;
            let base_cx = match side {
                "east" => target_bounds.2 + clearance + hw,
                "west" => target_bounds.0 - clearance - hw,
                _ => target_pad.cx,
            };
            let base_cy = match side {
                "north" => target_bounds.1 - clearance - hh,
                "south" => target_bounds.3 + clearance + hh,
                _ => target_pad.cy,
            };

            let (fx0, fy0) = transform_footprint_point(
                geom.width,
                geom.height,
                rot,
                part.flipped,
                facing_pad.cx,
                facing_pad.cy,
            );
            let (ox, oy) = courtyard_center_offset(part, &geom, rot, part.flipped);

            for shift in [0.0, 10.0, -10.0, 20.0, -20.0, 35.0, -35.0] {
                let (cx, cy) = match side {
                    "north" | "south" => (base_cx + shift, base_cy),
                    _ => (base_cx, base_cy + shift),
                };
                let cand_x = cx - ox;
                let cand_y = cy - oy;
                let corners = part_courtyard_at(part, &geom, cand_x, cand_y, rot, part.flipped);
                let min_gap = other_courtyards
                    .iter()
                    .map(|other| courtyard_signed_gap(&corners, other))
                    .fold(f64::INFINITY, f64::min);
                let clearance_ok = min_gap >= clearance - 1e-4;
                let non_overlapping = min_gap >= -1e-4;
                let inside = corners_inside_outline(&corners, outline.as_ref());
                let pad_wx = cand_x + fx0;
                let pad_wy = cand_y + fy0;
                let pin_dist = (pad_wx - target_pad.cx).hypot(pad_wy - target_pad.cy);

                let side_static = match side {
                    "north" => "north",
                    "south" => "south",
                    "east" => "east",
                    _ => "west",
                };
                let cand = Candidate {
                    side: side_static,
                    rot,
                    x: cand_x,
                    y: cand_y,
                    clearance_ok,
                    inside_outline: inside,
                    min_gap,
                    pin_dist,
                };
                let better = match &best {
                    None => true,
                    Some(cur) => {
                        let rank = |c: &Candidate| {
                            (
                                c.inside_outline as u8,
                                c.clearance_ok as u8,
                                (c.min_gap >= -1e-4) as u8,
                            )
                        };
                        let r_new = rank(&cand);
                        let r_cur = rank(cur);
                        if r_new != r_cur {
                            r_new > r_cur
                        } else if !cand.clearance_ok && non_overlapping == (cur.min_gap >= -1e-4) {
                            cand.min_gap > cur.min_gap
                        } else {
                            cand.pin_dist < cur.pin_dist - 1e-6
                        }
                    }
                };
                if better {
                    best = Some(cand);
                }
            }
        }
    }

    let best = best.ok_or_else(|| "Failed to find any placement candidate".to_string())?;
    check_part_lock(part, best.x, best.y, best.rot, &part.layer, part.flipped)?;
    let _ = best.min_gap;

    let plan = plan_move_parts(
        project,
        library,
        &[MovePartSpec {
            part_id: part.id.clone(),
            x: Some(best.x),
            y: Some(best.y),
            center_x: None,
            center_y: None,
            pin1_x: None,
            pin1_y: None,
            dx: None,
            dy: None,
            rotation: Some(best.rot),
            flipped: None,
            layer: None,
            anchor: Some(MoveAnchor::Origin),
        }],
    )?;
    let moved = plan.moved.clone();
    Ok(PlaceNearPinResult {
        plan,
        chosen_side: best.side.into(),
        chosen_rotation: best.rot,
        pin_distance_mm: (best.pin_dist / CANVAS_PER_MM * 100.0).round() / 100.0,
        clearance_ok: best.clearance_ok,
        inside_outline: best.inside_outline,
        moved,
    })
}

pub fn plan_align_parts(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    req: &AlignPartsRequest,
) -> Result<MovePartsPlan, String> {
    if req.part_ids.is_empty() || (req.part_ids.len() < 2 && req.anchor_value.is_none()) {
        return Err("align_parts requires at least 2 parts (or 1 part with anchor_value)".into());
    }
    if req.axis != "x" && req.axis != "y" {
        return Err("axis must be 'x' or 'y'".into());
    }
    if !matches!(req.align.as_str(), "first" | "center" | "min" | "max") {
        return Err("align must be 'first', 'center', 'min', or 'max'".into());
    }
    if !matches!(req.distribute.as_str(), "none" | "even_center" | "even_gap") {
        return Err("distribute must be 'none', 'even_center', or 'even_gap'".into());
    }
    if let Some(sp) = req.spacing_mm {
        if !sp.is_finite() || sp < 0.0 {
            return Err("spacing_mm must be finite and >= 0".into());
        }
    }

    struct Entry<'a> {
        part: &'a BoardPart,
        cx: f64,
        cy: f64,
        w: f64,
        h: f64,
    }
    let mut entries = Vec::with_capacity(req.part_ids.len());
    for pid in &req.part_ids {
        let part = find_part(project, pid)?;
        let geom = resolve_part_geometry(&part.footprint_ref, library);
        let (cx, cy, w, h) = match geom.as_ref() {
            Some(g) => {
                let b = courtyard_bounds(&resolved_courtyard_corners(part, g));
                ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0, b.2 - b.0, b.3 - b.1)
            }
            None => (part.x, part.y, 0.0, 0.0),
        };
        entries.push(Entry { part, cx, cy, w, h });
    }

    let align_coord = if let Some(val) = req.anchor_value {
        if !val.is_finite() {
            return Err("anchor_value must be finite".into());
        }
        val
    } else {
        let vals: Vec<f64> = entries
            .iter()
            .map(|e| if req.axis == "x" { e.cx } else { e.cy })
            .collect();
        match req.align.as_str() {
            "first" => vals[0],
            "min" => vals.iter().copied().fold(f64::INFINITY, f64::min),
            "max" => vals.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            _ => vals.iter().sum::<f64>() / vals.len() as f64,
        }
    };

    let mut targets: Vec<(f64, f64)> = entries
        .iter()
        .map(|e| {
            if req.axis == "x" {
                (align_coord, e.cy)
            } else {
                (e.cx, align_coord)
            }
        })
        .collect();

    if req.distribute != "none" && entries.len() >= 2 {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|&a, &b| {
            let va = if req.axis == "x" { entries[a].cy } else { entries[a].cx };
            let vb = if req.axis == "x" { entries[b].cy } else { entries[b].cx };
            va.total_cmp(&vb)
        });
        let first = order[0];
        let last = *order.last().unwrap();
        let start_center = if req.axis == "x" { entries[first].cy } else { entries[first].cx };
        let end_center = if req.axis == "x" { entries[last].cy } else { entries[last].cx };
        let span = end_center - start_center;
        let sizes: Vec<f64> = order
            .iter()
            .map(|&i| if req.axis == "x" { entries[i].h } else { entries[i].w })
            .collect();

        if req.distribute == "even_center" {
            let step = if let Some(sp) = req.spacing_mm {
                sp * CANVAS_PER_MM
            } else {
                span / (order.len() - 1) as f64
            };
            for (k, &idx) in order.iter().enumerate() {
                let c = start_center + step * (k as f64);
                if req.axis == "x" {
                    targets[idx].1 = c;
                } else {
                    targets[idx].0 = c;
                }
            }
        } else {
            let gap = if let Some(sp) = req.spacing_mm {
                sp * CANVAS_PER_MM
            } else {
                let inner_span: f64 = sizes.iter().sum::<f64>() - sizes[0] / 2.0 - sizes.last().unwrap() / 2.0;
                (span - inner_span) / (order.len() - 1) as f64
            };
            let mut cursor = start_center;
            for (k, &idx) in order.iter().enumerate() {
                if k > 0 {
                    cursor += sizes[k - 1] / 2.0 + gap + sizes[k] / 2.0;
                }
                if req.axis == "x" {
                    targets[idx].1 = cursor;
                } else {
                    targets[idx].0 = cursor;
                }
            }
        }
    }

    let specs: Vec<MovePartSpec> = entries
        .iter()
        .zip(targets)
        .map(|(e, (cx, cy))| MovePartSpec {
            part_id: e.part.id.clone(),
            x: None,
            y: None,
            center_x: Some(cx),
            center_y: Some(cy),
            pin1_x: None,
            pin1_y: None,
            dx: None,
            dy: None,
            rotation: None,
            flipped: None,
            layer: None,
            anchor: Some(MoveAnchor::Center),
        })
        .collect();
    plan_move_parts(project, library, &specs)
}

pub fn plan_snap_to_edge(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    req: &SnapToEdgeRequest,
) -> Result<MovePartsPlan, String> {
    if !req.overhang_mm.is_finite() {
        return Err("overhang_mm must be finite".into());
    }
    let poly = board_outline_polygon(&project.board)
        .ok_or_else(|| "Board has no closed outline polygon".to_string())?;
    let (mut bx0, mut by0, mut bx1, mut by1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in &poly {
        bx0 = bx0.min(p[0]);
        by0 = by0.min(p[1]);
        bx1 = bx1.max(p[0]);
        by1 = by1.max(p[1]);
    }

    let part = find_part(project, &req.part_id)?;
    let geom = resolve_part_geometry(&part.footprint_ref, library)
        .ok_or_else(|| format!("Footprint geometry missing for {}", part.refdes))?;
    let rot = req.rotation.unwrap_or(part.rotation);
    let cur_b = courtyard_bounds(&resolved_courtyard_corners(part, &geom));
    let cur_cx = (cur_b.0 + cur_b.2) / 2.0;
    let cur_cy = (cur_b.1 + cur_b.3) / 2.0;

    let rot_b = courtyard_bounds(&part_courtyard_at(part, &geom, 0.0, 0.0, rot, part.flipped));
    let hw = (rot_b.2 - rot_b.0) / 2.0;
    let hh = (rot_b.3 - rot_b.1) / 2.0;
    let overhang = req.overhang_mm * CANVAS_PER_MM;

    let along_offset = req.along_mm.map(|v| v * CANVAS_PER_MM);
    let (cx, cy) = match req.edge.as_str() {
        "top" => (along_offset.map_or(cur_cx, |o| bx0 + o), by0 - overhang + hh),
        "bottom" => (along_offset.map_or(cur_cx, |o| bx0 + o), by1 + overhang - hh),
        "left" => (bx0 - overhang + hw, along_offset.map_or(cur_cy, |o| by0 + o)),
        "right" => (bx1 + overhang - hw, along_offset.map_or(cur_cy, |o| by0 + o)),
        other => return Err(format!("Invalid edge '{other}'; use top, bottom, left, or right")),
    };

    plan_move_parts(
        project,
        library,
        &[MovePartSpec {
            part_id: part.id.clone(),
            x: None,
            y: None,
            center_x: Some(cx),
            center_y: Some(cy),
            pin1_x: None,
            pin1_y: None,
            dx: None,
            dy: None,
            rotation: req.rotation,
            flipped: None,
            layer: None,
            anchor: Some(MoveAnchor::Center),
        }],
    )
}

pub fn is_likely_edge_connector(part: &BoardPart) -> bool {
    let prefix: String = part
        .refdes
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase();
    if matches!(prefix.as_str(), "J" | "P" | "CON" | "USB" | "CN") {
        let fp = part.footprint_ref.to_ascii_lowercase();
        if fp.contains("usb")
            || fp.contains("connector")
            || fp.contains("pinheader")
            || fp.contains("pinsocket")
            || fp.contains("sd_card")
            || fp.contains("audiojack")
        {
            return true;
        }
    }
    false
}

pub fn plan_reflow_into_outline(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    req: &ReflowIntoOutlineRequest,
) -> Result<ReflowIntoOutlineResult, String> {
    if !req.margin_mm.is_finite() || req.margin_mm < 0.0 {
        return Err("margin_mm must be finite and >= 0".into());
    }
    let poly = board_outline_polygon(&project.board)
        .ok_or_else(|| "Board has no closed outline polygon".to_string())?;
    let margin = req.margin_mm * CANVAS_PER_MM;

    let mut centroid_x = 0.0;
    let mut centroid_y = 0.0;
    for p in &poly {
        centroid_x += p[0];
        centroid_y += p[1];
    }
    centroid_x /= poly.len() as f64;
    centroid_y /= poly.len() as f64;

    type PlacedCourtyard = (String, String, bool, [(f64, f64); 4]);
    let mut placed_courtyards: Vec<PlacedCourtyard> = Vec::new();
    for p in &project.board.parts {
        if let Some(g) = resolve_part_geometry(&p.footprint_ref, library) {
            let through = g.pads.iter().any(|pad| pad.plated);
            placed_courtyards.push((
                p.id.clone(),
                p.layer.clone(),
                through,
                resolved_courtyard_corners(p, &g),
            ));
        }
    }

    let fits_outline = |corners: &[(f64, f64); 4]| -> bool {
        if !corners.iter().all(|&(x, y)| point_in_polygon(x, y, &poly)) {
            return false;
        }
        for i in 0..4 {
            let d = segment_polygon_boundary_distance(corners[i], corners[(i + 1) % 4], &poly);
            if d < margin - 1e-4 {
                return false;
            }
        }
        true
    };

    let mut skipped_locked = Vec::new();
    let mut skipped_edge_connectors = Vec::new();
    let mut unresolved = Vec::new();
    let mut specs = Vec::new();

    for (idx, part) in project.board.parts.iter().enumerate() {
        let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) else {
            continue;
        };
        let corners = resolved_courtyard_corners(part, &geom);
        if fits_outline(&corners) {
            continue;
        }
        if part.lock.is_some() {
            skipped_locked.push(part.refdes.clone());
            continue;
        }
        if !req.include_edge_connectors && is_likely_edge_connector(part) {
            skipped_edge_connectors.push(part.refdes.clone());
            continue;
        }

        let b = courtyard_bounds(&corners);
        let (cx, cy) = ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0);
        let dx = centroid_x - cx;
        let dy = centroid_y - cy;
        let dist = dx.hypot(dy);
        if dist < 1e-6 {
            unresolved.push(part.refdes.clone());
            continue;
        }
        let ux = dx / dist;
        let uy = dy / dist;
        let part_through = geom.pads.iter().any(|pad| pad.plated);

        type Placement = (f64, f64, [(f64, f64); 4]);
        let mut chosen: Option<Placement> = None;
        let steps = ((dist / 2.5).ceil() as usize).max(1);
        for step in 1..=steps {
            let t = (step as f64) * 2.5;
            let try_cx = cx + ux * t.min(dist);
            let try_cy = cy + uy * t.min(dist);
            for (px, py) in [(0.0, 0.0), (-uy * 5.0, ux * 5.0), (uy * 5.0, -ux * 5.0), (-uy * 10.0, ux * 10.0), (uy * 10.0, -ux * 10.0)] {
                let cand_cx = try_cx + px;
                let cand_cy = try_cy + py;
                let (ox, oy) = origin_for_center(part, Some(&geom), part.rotation, part.flipped, cand_cx, cand_cy);
                let cand_corners = part_courtyard_at(part, &geom, ox, oy, part.rotation, part.flipped);
                if !fits_outline(&cand_corners) {
                    continue;
                }
                let free = placed_courtyards.iter().all(|(oid, olayer, othrough, oc)| {
                    if *oid == part.id || (*olayer != part.layer && !part_through && !*othrough) {
                        return true;
                    }
                    courtyard_signed_gap(&cand_corners, oc) >= 2.0 - 1e-4
                });
                if free {
                    chosen = Some((cand_cx, cand_cy, cand_corners));
                    break;
                }
            }
            if chosen.is_some() {
                break;
            }
        }

        if let Some((cand_cx, cand_cy, cand_corners)) = chosen {
            placed_courtyards[idx].3 = cand_corners;
            specs.push(MovePartSpec {
                part_id: part.id.clone(),
                x: None,
                y: None,
                center_x: Some(cand_cx),
                center_y: Some(cand_cy),
                pin1_x: None,
                pin1_y: None,
                dx: None,
                dy: None,
                rotation: None,
                flipped: None,
                layer: None,
                anchor: Some(MoveAnchor::Center),
            });
        } else {
            unresolved.push(part.refdes.clone());
        }
    }

    let plan = if specs.is_empty() {
        MovePartsPlan {
            operations: Vec::new(),
            moved: Vec::new(),
        }
    } else {
        plan_move_parts(project, library, &specs)?
    };
    let moved = plan.moved.clone();
    Ok(ReflowIntoOutlineResult {
        plan,
        moved,
        skipped_locked,
        skipped_edge_connectors,
        unresolved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FootprintBody, FootprintModel, FootprintPad};
    use core_rs::{BoardOutline, Component, Net, OutlineVertex};

    fn make_fp(w: f64, h: f64, pads: Vec<(&str, f64, f64)>) -> ComponentFootprint {
        ComponentFootprint {
            id: "fp".into(),
            footprint_ref: Some("FP".into()),
            footprint_model: Some(FootprintModel {
                width: w,
                height: h,
                body: FootprintBody {
                    x: 2.0,
                    y: 2.0,
                    width: w - 4.0,
                    height: h - 4.0,
                    round: None,
                },
                pads: pads
                    .into_iter()
                    .map(|(pin, x, y)| FootprintPad {
                        pin: pin.into(),
                        x,
                        y,
                        width: 4.0,
                        height: 4.0,
                        round: None,
                        shape: Some("rect".into()),
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: Some(false),
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    })
                    .collect(),
                silk: Vec::new(),
            }),
            ..Default::default()
        }
    }

    fn part(id: &str, refdes: &str, fp: &str, x: f64, y: f64, rot: f64) -> BoardPart {
        BoardPart {
            id: id.into(),
            component_id: id.into(),
            component_path: None,
            source_key: Some(format!("{id}@0")),
            refdes: refdes.into(),
            footprint_ref: fp.into(),
            x,
            y,
            layer: "front".into(),
            rotation: rot,
            flipped: false,
            lock: None,
        }
    }

    fn rect_outline(x0: f64, y0: f64, x1: f64, y1: f64) -> BoardOutline {
        BoardOutline::Polygon {
            vertices: vec![
                OutlineVertex { point: [x0, y0], corner: Default::default() },
                OutlineVertex { point: [x1, y0], corner: Default::default() },
                OutlineVertex { point: [x1, y1], corner: Default::default() },
                OutlineVertex { point: [x0, y1], corner: Default::default() },
            ],
        }
    }

    #[test]
    fn move_parts_supports_center_and_pin1_anchors_when_rotated() {
        let fp = make_fp(30.0, 20.0, vec![("1", 4.0, 8.0), ("2", 22.0, 8.0)]);
        let lib = HashMap::from([("FP".into(), fp)]);
        let mut p = Project::new("anchors");
        p.board.parts.push(part("p1", "R1", "FP", 0.0, 0.0, 0.0));

        // Rotate 90° and place courtyard center at (200, 150)
        let plan = plan_move_parts(
            &p,
            &lib,
            &[MovePartSpec {
                part_id: "p1".into(),
                x: None,
                y: None,
                center_x: Some(200.0),
                center_y: Some(150.0),
                pin1_x: None,
                pin1_y: None,
                dx: None,
                dy: None,
                rotation: Some(90.0),
                flipped: None,
                layer: None,
                anchor: Some(MoveAnchor::Center),
            }],
        )
        .unwrap();
        assert_eq!(plan.moved.len(), 1);
        assert!((plan.moved[0].center[0] - 200.0).abs() < 1e-6);
        assert!((plan.moved[0].center[1] - 150.0).abs() < 1e-6);

        // Pin 1 anchor at (300, 250) with 270° rotation
        let plan_pin1 = plan_move_parts(
            &p,
            &lib,
            &[MovePartSpec {
                part_id: "p1".into(),
                x: None,
                y: None,
                center_x: None,
                center_y: None,
                pin1_x: Some(300.0),
                pin1_y: Some(250.0),
                dx: None,
                dy: None,
                rotation: Some(270.0),
                flipped: None,
                layer: None,
                anchor: Some(MoveAnchor::Pin1),
            }],
        )
        .unwrap();
        let op = &plan_pin1.operations[0];
        core_rs::apply_changeset(
            &mut p,
            &core_rs::ChangeSet {
                id: "m".into(),
                author: "t".into(),
                rationale: None,
                created_at: String::new(),
                operations: vec![op.clone()],
            },
        )
        .unwrap();
        let pads = resolve_board_pads(&p, &lib);
        let pin1 = pads.iter().find(|pd| pd.pin == "1").unwrap();
        assert!((pin1.cx - 300.0).abs() < 1e-6);
        assert!((pin1.cy - 250.0).abs() < 1e-6);
    }

    #[test]
    fn place_near_pin_orients_matching_net_pad_and_avoids_overlap() {
        let mut p = Project::new("near");
        p.board.outline = Some(rect_outline(0.0, 0.0, 400.0, 400.0));
        let ic = make_fp(60.0, 60.0, vec![("1", 5.0, 28.0), ("2", 51.0, 28.0)]);
        let cap = make_fp(30.0, 20.0, vec![("1", 4.0, 8.0), ("2", 22.0, 8.0)]);
        let lib = HashMap::from([("IC".into(), ic), ("CAP".into(), cap)]);
        p.schematic.components = vec![
            Component { id: "u1".into(), refdes: "U1".into(), value: "IC".into(), footprint_ref: Some("IC".into()), symbol_ref: None },
            Component { id: "c1".into(), refdes: "C1".into(), value: "100nF".into(), footprint_ref: Some("CAP".into()), symbol_ref: None },
        ];
        p.schematic.nets = vec![
            Net { name: "+3V3".into(), pins: vec!["u1:2".into(), "c1:1".into()] },
            Net { name: "GND".into(), pins: vec!["c1:2".into()] },
        ];
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board.parts = vec![
            part("u1", "U1", "IC", 200.0, 200.0, 0.0),
            part("c1", "C1", "CAP", 50.0, 50.0, 0.0),
        ];

        let res = plan_place_near_pin(
            &p,
            &lib,
            &PlaceNearPinRequest {
                part_id: "c1".into(),
                target_part_id: "u1".into(),
                target_pin: "2".into(),
                side: "east".into(),
                clearance_mm: 0.3,
                prefer_net_pad: true,
                preview: false,
            },
        )
        .unwrap();
        assert!(res.clearance_ok);
        assert!(res.inside_outline);
        assert_eq!(res.chosen_rotation, 0.0);
        // Pin 1 (+3V3) faces left toward U1.2 instead of Pin 2 (GND).
        assert!(res.pin_distance_mm < 1.5);
    }

    #[test]
    fn align_snap_and_reflow_work() {
        let fp = make_fp(30.0, 20.0, vec![("1", 4.0, 8.0), ("2", 22.0, 8.0)]);
        let usb = make_fp(40.0, 30.0, vec![("1", 5.0, 13.0)]);
        let lib = HashMap::from([("FP".into(), fp), ("Connector_USB:USB_C".into(), usb)]);
        let mut p = Project::new("tools");
        p.board.outline = Some(rect_outline(0.0, 0.0, 300.0, 200.0));
        p.board.parts = vec![
            part("r1", "R1", "FP", 50.0, 40.0, 0.0),
            part("r2", "R2", "FP", 120.0, 75.0, 0.0),
            part("r3", "R3", "FP", 285.0, 100.0, 0.0), // hangs outside right edge 300
            part("j1", "J1", "Connector_USB:USB_C", 10.0, 80.0, 0.0),
        ];

        let aligned = plan_align_parts(
            &p,
            &lib,
            &AlignPartsRequest {
                part_ids: vec!["r1".into(), "r2".into()],
                axis: "y".into(),
                align: "first".into(),
                distribute: "even_gap".into(),
                spacing_mm: Some(1.0),
                anchor_value: None,
                preview: true,
            },
        )
        .unwrap();
        assert!((aligned.moved[0].center[1] - aligned.moved[1].center[1]).abs() < 1e-6);
        let b0 = aligned.moved[0].courtyard_bounds.unwrap();
        let b1 = aligned.moved[1].courtyard_bounds.unwrap();
        assert!(((b1[0] - b0[2]) - 10.0).abs() < 1e-6);

        let snapped = plan_snap_to_edge(
            &p,
            &lib,
            &SnapToEdgeRequest {
                part_id: "j1".into(),
                edge: "left".into(),
                overhang_mm: 1.0,
                along_mm: Some(10.0),
                rotation: None,
                preview: true,
            },
        )
        .unwrap();
        let jb = snapped.moved[0].courtyard_bounds.unwrap();
        assert!((jb[0] - (-10.0)).abs() < 1e-6);

        let reflow = plan_reflow_into_outline(
            &p,
            &lib,
            &ReflowIntoOutlineRequest {
                margin_mm: 0.5,
                include_edge_connectors: false,
                preview: true,
            },
        )
        .unwrap();
        assert_eq!(reflow.moved.len(), 1);
        assert_eq!(reflow.moved[0].refdes, "R3");
        let rb = reflow.moved[0].courtyard_bounds.unwrap();
        assert!(rb[2] <= 295.0 + 1e-4);
    }
}
