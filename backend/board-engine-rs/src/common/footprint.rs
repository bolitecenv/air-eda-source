// Footprint geometry resolution: turn a footprint_ref into placed pad geometry.
use crate::common::geometry::*;
use crate::kicad_symbol;
use crate::{ComponentFootprint, FootprintModel};
use core_rs::{board_part_component_path, BoardPart, ComponentInstancePath, NetEndpoint, Project};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct KicadPadDto {
    pub pin: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub round: bool,
    pub shape: String,
    pub angle: f64,
    pub roundrect_rratio: f64,
    pub plated_through: bool,
    pub hole_diameter: f64,
    pub hole_shape: Option<String>,
    pub hole_width: f64,
    pub hole_height: f64,
    /// SMD copper only on the outer layer opposite the footprint's side.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub opposite_side: bool,
}

#[derive(Debug, Serialize)]
pub struct KicadFootprintGeometryDto {
    pub name: String,
    pub width: f64,
    pub height: f64,
    /// Where the .kicad_mod's own origin sits inside this geometry box (canvas
    /// units). 3D models are authored around that origin, so the viewer needs it
    /// to line a model up with the placed footprint.
    pub origin: [f64; 2],
    pub body: KicadBodyDto,
    pub pads: Vec<KicadPadDto>,
    #[serde(default)]
    pub silk: Vec<KicadSilkDto>,
}

/// A silkscreen stroke from a footprint, as a polyline in the geometry's own
/// coordinates (canvas units). Curves are already tessellated.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KicadSilkDto {
    /// "front" | "back" — F.SilkS / B.SilkS.
    pub side: String,
    pub width: f64,
    pub points: Vec<[f64; 2]>,
}

#[derive(Debug, Serialize)]
pub struct KicadBodyDto {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Tessellate an arc given three points on it (KiCad's start / mid / end form).
fn arc_points(start: (f64, f64), mid: (f64, f64), end: (f64, f64)) -> Vec<[f64; 2]> {
    // Circumcentre of the three points; fall back to a straight line if they are
    // collinear.
    let (ax, ay) = start;
    let (bx, by) = mid;
    let (cx, cy) = end;
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1e-9 {
        return vec![[ax, ay], [cx, cy]];
    }
    let ux = ((ax * ax + ay * ay) * (by - cy)
        + (bx * bx + by * by) * (cy - ay)
        + (cx * cx + cy * cy) * (ay - by))
        / d;
    let uy = ((ax * ax + ay * ay) * (cx - bx)
        + (bx * bx + by * by) * (ax - cx)
        + (cx * cx + cy * cy) * (bx - ax))
        / d;
    let r = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();
    let ang = |x: f64, y: f64| (y - uy).atan2(x - ux);
    let (a0, am, a1) = (ang(ax, ay), ang(bx, by), ang(cx, cy));
    // Walk from a0 to a1 the way that passes through the mid point.
    let norm = |mut t: f64| {
        while t <= -std::f64::consts::PI {
            t += 2.0 * std::f64::consts::PI;
        }
        while t > std::f64::consts::PI {
            t -= 2.0 * std::f64::consts::PI;
        }
        t
    };
    let mut sweep = norm(a1 - a0);
    if norm(am - a0).signum() != sweep.signum() {
        sweep -= sweep.signum() * 2.0 * std::f64::consts::PI;
    }
    let steps = ((sweep.abs() * r / 0.15).ceil() as usize).clamp(4, 64);
    (0..=steps)
        .map(|i| {
            let t = a0 + sweep * (i as f64 / steps as f64);
            [ux + r * t.cos(), uy + r * t.sin()]
        })
        .collect()
}

/// Pre-KiCad-6 arcs use start=center, end=first point and a clockwise screen sweep.
/// KiCad's parser calls SetArcAngleAndEnd, which rotates its start by -angle.
pub fn legacy_arc_points(center: (f64, f64), first: (f64, f64), degrees: f64) -> Vec<[f64; 2]> {
    let r = (first.0 - center.0).hypot(first.1 - center.1);
    if r <= 0. || !r.is_finite() || !degrees.is_finite() {
        return Vec::new();
    }
    let sweep = degrees.to_radians();
    let start = (first.1 - center.1).atan2(first.0 - center.0);
    let max_step = 2. * (1. - (0.005 / r).min(1.)).acos();
    let steps = (sweep.abs() / max_step).ceil().max(1.) as usize;
    if steps > 16384 {
        return Vec::new();
    }
    (0..=steps)
        .map(|i| {
            let a = start + sweep * i as f64 / steps as f64;
            [center.0 + r * a.cos(), center.1 + r * a.sin()]
        })
        .collect()
}

fn parse_kicad_mod_shape_points(kind: &str, list: &[kicad_symbol::SExpr]) -> Option<Vec<[f64; 2]>> {
    let xy = |key: &str| -> Option<(f64, f64)> {
        let l = kicad_symbol::find_child(list, key)?;
        let x = l.get(1)?.as_atom()?.parse().ok()?;
        let y = l.get(2)?.as_atom()?.parse().ok()?;
        Some((x, y))
    };

    match kind {
        "fp_line" => match (xy("start"), xy("end")) {
            (Some(a), Some(b)) => Some(vec![[a.0, a.1], [b.0, b.1]]),
            _ => None,
        },
        "fp_rect" => match (xy("start"), xy("end")) {
            (Some(a), Some(b)) => Some(vec![
                [a.0, a.1],
                [b.0, a.1],
                [b.0, b.1],
                [a.0, b.1],
                [a.0, a.1],
            ]),
            _ => None,
        },
        "fp_circle" => match (xy("center"), xy("end")) {
            (Some(c), Some(e)) => {
                let r = (e.0 - c.0).hypot(e.1 - c.1);
                let steps = ((r / 0.08).ceil() as usize).clamp(12, 64);
                Some(
                    (0..=steps)
                        .map(|i| {
                            let t = 2.0 * std::f64::consts::PI * (i as f64 / steps as f64);
                            [c.0 + r * t.cos(), c.1 + r * t.sin()]
                        })
                        .collect(),
                )
            }
            _ => None,
        },
        "fp_arc" => match (xy("start"), xy("mid"), xy("end")) {
            (Some(a), Some(m), Some(b)) => Some(arc_points(a, m, b)),
            (Some(center), None, Some(first)) => {
                let angle = kicad_symbol::find_child(list, "angle")
                    .and_then(|v| v.get(1))
                    .and_then(|v| v.as_atom())
                    .and_then(|v| v.parse().ok())?;
                Some(legacy_arc_points(center, first, angle))
            }
            _ => None,
        },
        "fp_poly" => {
            let pts = kicad_symbol::find_child(list, "pts")?;
            let mut ring: Vec<[f64; 2]> = Vec::new();
            for p in pts.iter().skip(1) {
                if let Some(l) = p.as_list() {
                    if l.first().and_then(|n| n.as_atom()) == Some("xy") {
                        if let (Some(x), Some(y)) = (
                            l.get(1)
                                .and_then(|n| n.as_atom())
                                .and_then(|v| v.parse::<f64>().ok()),
                            l.get(2)
                                .and_then(|n| n.as_atom())
                                .and_then(|v| v.parse::<f64>().ok()),
                        ) {
                            ring.push([x, y]);
                        }
                    }
                }
            }
            if ring.len() < 2 {
                return None;
            }
            ring.push(ring[0]);
            Some(ring)
        }
        _ => None,
    }
}

fn parse_kicad_mod_layer_bounds(
    items: &[kicad_symbol::SExpr],
    target_layers: &[&str],
    scale: f64,
) -> Option<(f64, f64, f64, f64)> {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut any = false;
    for node in items {
        let Some(list) = node.as_list() else { continue };
        let Some(kind) = list.first().and_then(|n| n.as_atom()) else {
            continue;
        };
        let Some(layer) = kicad_symbol::find_child(list, "layer")
            .and_then(|l| l.get(1))
            .and_then(|n| n.as_atom())
        else {
            continue;
        };
        if !target_layers.contains(&layer) {
            continue;
        }
        let Some(points) = parse_kicad_mod_shape_points(kind, list) else {
            continue;
        };
        for pt in points {
            let x = pt[0] * scale;
            let y = pt[1] * scale;
            if x.is_finite() && y.is_finite() {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                any = true;
            }
        }
    }
    any.then_some((min_x, min_y, max_x, max_y))
}

/// Silkscreen graphics (F.SilkS / B.SilkS) of a footprint, in raw .kicad_mod mm
/// coordinates. Curves are tessellated so the renderers only deal in polylines.
fn parse_kicad_mod_silk(items: &[kicad_symbol::SExpr]) -> Vec<KicadSilkDto> {
    let mut out: Vec<KicadSilkDto> = Vec::new();
    for node in items {
        let Some(list) = node.as_list() else { continue };
        let Some(kind) = list.first().and_then(|n| n.as_atom()) else {
            continue;
        };
        let side = match kicad_symbol::find_child(list, "layer")
            .and_then(|l| l.get(1))
            .and_then(|n| n.as_atom())
        {
            Some("F.SilkS") => "front",
            Some("B.SilkS") => "back",
            _ => continue,
        };
        let width = kicad_symbol::find_child(list, "stroke")
            .and_then(|st| kicad_symbol::find_child(st, "width"))
            .or_else(|| kicad_symbol::find_child(list, "width"))
            .and_then(|w| w.get(1))
            .and_then(|n| n.as_atom())
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.12);
        let Some(points) = parse_kicad_mod_shape_points(kind, list) else {
            continue;
        };

        out.push(KicadSilkDto {
            side: side.to_string(),
            width,
            points,
        });
    }
    out
}

/// Parse a `.kicad_mod` body into canvas-space footprint geometry (10 px/mm).
/// Pad x/y are the top-left corner relative to the geometry origin, so the pad
/// centre is (x + width/2, y + height/2). Shared by the geometry endpoint and the
/// autorouter so both compute identical pad positions.
pub fn parse_kicad_mod_geometry(content: &str, name: &str) -> Option<KicadFootprintGeometryDto> {
    let root = kicad_symbol::parse_sexpr(content)?;
    let items = root.as_list()?;

    // Scale: KiCad uses mm, we convert to 10px-per-mm for our canvas
    let scale = 10.0;

    let mut pads: Vec<KicadPadDto> = Vec::new();
    // The footprint's own side; a library .kicad_mod is authored on the front.
    let footprint_back = kicad_symbol::find_child(items, "layer")
        .and_then(|l| l.get(1))
        .and_then(|n| n.as_atom())
        == Some("B.Cu");
    // Pads that take part in the geometry box. A non-plated hole declared on
    // mask layers only was skipped before it was imported at all; keeping it
    // out of the box keeps every existing footprint's origin where it was.
    let mut in_bounds: Vec<bool> = Vec::new();
    for node in items {
        if node
            .as_list()
            .and_then(|l| l.first())
            .and_then(|n| n.as_atom())
            == Some("pad")
        {
            let list = node.as_list().unwrap();
            let pin = list
                .get(1)
                .and_then(|n| n.as_atom())
                .unwrap_or("?")
                .to_string();
            let pad_type = list.get(2).and_then(|n| n.as_atom()).unwrap_or("");
            let shape = list.get(3).and_then(|n| n.as_atom()).unwrap_or("");
            let has_copper = kicad_symbol::find_child(list, "layers").is_some_and(|layers| {
                layers.iter().skip(1).any(|layer| {
                    layer
                        .as_atom()
                        .is_some_and(|name| name == "F.Cu" || name == "B.Cu" || name == "*.Cu")
                })
            });
            // A non-plated hole is a hole whatever layers it lists: it is
            // drilled, and copper on every layer must keep clear of it.
            let is_npth = pad_type == "np_thru_hole";
            if !has_copper && !is_npth {
                continue;
            }
            let on_layer = |name: &str| {
                kicad_symbol::find_child(list, "layers").is_some_and(|layers| {
                    layers
                        .iter()
                        .skip(1)
                        .any(|l| l.as_atom().is_some_and(|v| v == name || v == "*.Cu"))
                })
            };
            let (front_cu, back_cu) = (on_layer("F.Cu"), on_layer("B.Cu"));
            let opposite_side = pad_type != "thru_hole"
                && !is_npth
                && front_cu != back_cu
                && back_cu != footprint_back;

            let (mut px, mut py) = (0.0_f64, 0.0_f64);
            let (mut sw, mut sh) = (1.0_f64, 1.0_f64);
            let mut angle = 0.0_f64;
            let mut drill_w = 0.0_f64;
            let mut drill_h = 0.0_f64;
            let mut hole_shape: Option<String> = None;
            let mut roundrect_rratio = 0.25_f64;

            if let Some(at_list) = kicad_symbol::find_child(list, "at") {
                px = at_list
                    .get(1)
                    .and_then(|n| n.as_atom())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
                py = at_list
                    .get(2)
                    .and_then(|n| n.as_atom())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
                angle = at_list
                    .get(3)
                    .and_then(|n| n.as_atom())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
            }
            if let Some(size_list) = kicad_symbol::find_child(list, "size") {
                sw = size_list
                    .get(1)
                    .and_then(|n| n.as_atom())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1.0);
                sh = size_list
                    .get(2)
                    .and_then(|n| n.as_atom())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1.0);
            }
            if let Some(drill_list) = kicad_symbol::find_child(list, "drill") {
                let token = drill_list.get(1).and_then(|n| n.as_atom()).unwrap_or("");
                if let Ok(value) = token.parse::<f64>() {
                    drill_w = value;
                    drill_h = value;
                    hole_shape = Some("circle".to_string());
                } else if token.eq_ignore_ascii_case("oval") {
                    drill_w = drill_list
                        .get(2)
                        .and_then(|n| n.as_atom())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.0);
                    drill_h = drill_list
                        .get(3)
                        .and_then(|n| n.as_atom())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(drill_w);
                    hole_shape = Some("oval".to_string());
                } else if token.eq_ignore_ascii_case("circle") {
                    drill_w = drill_list
                        .get(2)
                        .and_then(|n| n.as_atom())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.0);
                    drill_h = drill_w;
                    hole_shape = Some("circle".to_string());
                }
            }
            if let Some(rr_list) = kicad_symbol::find_child(list, "roundrect_rratio") {
                roundrect_rratio = rr_list
                    .get(1)
                    .and_then(|n| n.as_atom())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.25);
            }

            // Encoding: plated_through=false with a non-zero hole is a
            // non-plated (NPTH) hole; an SMD pad has no hole.
            let is_thru = pad_type == "thru_hole";
            let drilled = is_thru || is_npth;
            let is_round = shape == "circle" || shape == "oval";
            let safe_hole_shape = if drilled { hole_shape } else { None };
            let hole_width = if drilled { drill_w * scale } else { 0.0 };
            let hole_height = if drilled {
                let raw = if drill_h > 0.0 { drill_h } else { drill_w };
                raw * scale
            } else {
                0.0
            };

            pads.push(KicadPadDto {
                pin,
                x: px * scale,
                y: py * scale,
                width: sw * scale,
                height: sh * scale,
                round: is_round,
                shape: shape.to_string(),
                angle,
                roundrect_rratio,
                plated_through: is_thru,
                hole_diameter: if hole_width > 0.0 && hole_height > 0.0 {
                    hole_width.min(hole_height)
                } else {
                    0.0
                },
                hole_shape: safe_hole_shape,
                hole_width,
                hole_height,
                opposite_side,
            });
            in_bounds.push(has_copper);
        }
    }

    let mut silk = parse_kicad_mod_silk(items);
    let fab_bounds = parse_kicad_mod_layer_bounds(items, &["F.Fab", "B.Fab"], scale);
    let crtyd_bounds = parse_kicad_mod_layer_bounds(items, &["F.CrtYd", "B.CrtYd"], scale);

    // Compute bounding box from pads
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for pad in pads
        .iter()
        .zip(&in_bounds)
        .filter(|(_, b)| **b)
        .map(|(p, _)| p)
    {
        let left = pad.x - pad.width / 2.0;
        let right = pad.x + pad.width / 2.0;
        let top = pad.y - pad.height / 2.0;
        let bottom = pad.y + pad.height / 2.0;
        if left < min_x {
            min_x = left;
        }
        if top < min_y {
            min_y = top;
        }
        if right > max_x {
            max_x = right;
        }
        if bottom > max_y {
            max_y = bottom;
        }
    }

    let margin = 5.0;
    if !in_bounds.contains(&true) {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 40.0;
        max_y = 40.0;
    }

    let body_margin = 2.0;
    let mut body_min_x = min_x - body_margin;
    let mut body_min_y = min_y - body_margin;
    let mut body_max_x = max_x + body_margin;
    let mut body_max_y = max_y + body_margin;
    if let Some((fx0, fy0, fx1, fy1)) = fab_bounds {
        body_min_x = body_min_x.min(fx0);
        body_min_y = body_min_y.min(fy0);
        body_max_x = body_max_x.max(fx1);
        body_max_y = body_max_y.max(fy1);
    }
    for stroke in &silk {
        let hw = (stroke.width * scale).max(0.0) / 2.0;
        for pt in &stroke.points {
            let sx = pt[0] * scale;
            let sy = pt[1] * scale;
            if sx.is_finite() && sy.is_finite() {
                body_min_x = body_min_x.min(sx - hw);
                body_min_y = body_min_y.min(sy - hw);
                body_max_x = body_max_x.max(sx + hw);
                body_max_y = body_max_y.max(sy + hw);
            }
        }
    }

    let mut box_min_x = (min_x - margin).min(body_min_x);
    let mut box_min_y = (min_y - margin).min(body_min_y);
    let mut box_max_x = (max_x + margin).max(body_max_x);
    let mut box_max_y = (max_y + margin).max(body_max_y);
    if let Some((cx0, cy0, cx1, cy1)) = crtyd_bounds {
        box_min_x = box_min_x.min(cx0);
        box_min_y = box_min_y.min(cy0);
        box_max_x = box_max_x.max(cx1);
        box_max_y = box_max_y.max(cy1);
    }

    let origin_x = box_min_x;
    let origin_y = box_min_y;
    let total_w = box_max_x - box_min_x;
    let total_h = box_max_y - box_min_y;

    // Silk shares the pads' coordinate space: scale to canvas units and shift
    // onto the same origin.
    for stroke in &mut silk {
        stroke.width *= scale;
        for point in &mut stroke.points {
            point[0] = point[0] * scale - origin_x;
            point[1] = point[1] * scale - origin_y;
        }
    }

    // Shift pads so origin is at (0,0)
    for pad in &mut pads {
        pad.x -= origin_x + pad.width / 2.0;
        pad.y -= origin_y + pad.height / 2.0;
    }

    let body = KicadBodyDto {
        x: body_min_x - origin_x,
        y: body_min_y - origin_y,
        width: body_max_x - body_min_x,
        height: body_max_y - body_min_y,
    };

    Some(KicadFootprintGeometryDto {
        name: name.to_string(),
        width: total_w,
        height: total_h,
        origin: [-origin_x, -origin_y],
        body,
        pads,
        silk,
    })
}

/// A pad's centre + size in the footprint's own coordinate system (canvas units).
pub struct PadCenter {
    pub pin: String,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    /// Drilled pad (plated or not): present on every copper layer, so every
    /// layer's copper keeps clear of it.
    pub plated: bool,
    /// Non-plated hole: drilled but carries no copper.
    pub npth: bool,
    /// Circular / oval pad, so a pour clears it with a round ring rather than a
    /// rectangle.
    pub round: bool,
    pub shape: String,
    pub roundrect_rratio: f64,
    /// Drill dimensions in canvas units; zero means no declared drill.
    pub hole_width: f64,
    pub hole_height: f64,
    /// Local pad rotation in degrees, used to orient an oval drill.
    pub hole_angle: f64,
    /// SMD copper on the outer layer opposite the part's side.
    pub opposite_side: bool,
}

pub struct ResolvedGeom {
    pub body: crate::FootprintBody,
    pub width: f64,
    pub height: f64,
    pub pads: Vec<PadCenter>,
    /// Silkscreen strokes in the footprint's own coordinates.
    pub silk: Vec<KicadSilkDto>,
}

/// Which copper layer(s) a pad lives on. SMD pads are single-layer (the part's
/// side); plated through-hole pads are reachable from both.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PadLayer {
    Front,
    Back,
    Both,
}

pub fn footprint_model_to_resolved(model: &FootprintModel) -> ResolvedGeom {
    ResolvedGeom {
        body: model.body.clone(),
        silk: model.silk.clone(),
        width: model.width,
        height: model.height,
        pads: model
            .pads
            .iter()
            .map(|pad| {
                let plated = pad.plated_through.unwrap_or(false);
                // Diameter-only library records describe a round drill. Never
                // infer a missing slot axis or override an explicit dimension.
                let (hole_width, hole_height) =
                    match (pad.hole_width, pad.hole_height, pad.hole_shape.as_deref()) {
                        (None, None, None | Some("circle" | "round")) => {
                            let d = pad.hole_diameter.unwrap_or(0.0);
                            (d, d)
                        }
                        (w, h, _) => (w.unwrap_or(0.0), h.unwrap_or(0.0)),
                    };
                let npth = !plated && hole_width > 0.0 && hole_height > 0.0;
                PadCenter {
                    pin: pad.pin.clone(),
                    cx: (pad.x + pad.width / 2.0),
                    cy: (pad.y + pad.height / 2.0),
                    w: pad.width,
                    h: pad.height,
                    plated: plated || npth,
                    npth,
                    round: match pad.shape.as_deref() {
                        Some("circle" | "oval") => true,
                        Some(_) => false,
                        None => pad.round.unwrap_or(false),
                    },
                    shape: pad.shape.clone().unwrap_or_else(|| {
                        if pad.round.unwrap_or(false) {
                            "oval"
                        } else {
                            "rect"
                        }
                        .into()
                    }),
                    roundrect_rratio: pad.roundrect_rratio.unwrap_or(0.25),
                    hole_width,
                    hole_height,
                    hole_angle: pad.angle.unwrap_or(0.0),
                    opposite_side: pad.opposite_side.unwrap_or(false) && !plated && !npth,
                }
            })
            .collect(),
    }
}

/// Resolve pad geometry for a footprint ref, preferring the frontend-consistent
/// KiCad parser, then a library-stored model, then curated inference.
pub fn resolve_part_geometry(
    footprint_ref: &str,
    library: &HashMap<String, ComponentFootprint>,
) -> Option<ResolvedGeom> {
    let trimmed = footprint_ref.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("UNKNOWN_FOOTPRINT") {
        return None;
    }

    // Project snapshots are keyed by the exact authored reference. Prefer it
    // before the legacy case-insensitive search, which may contain an alias
    // from a different shared-library revision.
    if let Some(model) = library
        .get(trimmed)
        .and_then(|part| part.footprint_model.as_ref())
    {
        return Some(footprint_model_to_resolved(model));
    }
    if let Some(part) = library.values().find(|part| {
        part.footprint_ref
            .as_deref()
            .map(|value| value.eq_ignore_ascii_case(trimmed))
            .unwrap_or(false)
            && part.footprint_model.is_some()
    }) {
        if let Some(model) = &part.footprint_model {
            return Some(footprint_model_to_resolved(model));
        }
    }

    // The library does not have it. Nothing is synthesised: an approximate
    // footprint would put pads where no pads are, and the DRC and the Gerber
    // would then agree with each other about a board that cannot be built.
    None
}

/// Resolve a schematic pin number to a pad, matching the frontend fallbacks:
/// direct pin name, then 1-based index, then +/- for 2-pad parts.
pub fn resolve_pad<'a>(pads: &'a [PadCenter], pin_number: &str) -> Option<&'a PadCenter> {
    let n = pin_number.trim();
    if let Some(pad) = pads.iter().find(|pad| pad.pin.trim() == n) {
        return Some(pad);
    }
    if let Ok(idx) = n.parse::<usize>() {
        if idx >= 1 {
            if let Some(pad) = pads.get(idx - 1) {
                return Some(pad);
            }
        }
    }
    if pads.len() == 2 {
        if n == "1" {
            if let Some(pad) = pads.iter().find(|pad| pad.pin.trim() == "+") {
                return Some(pad);
            }
        }
        if n == "2" {
            if let Some(pad) = pads.iter().find(|pad| pad.pin.trim() == "-") {
                return Some(pad);
            }
        }
    }
    None
}

#[derive(Clone)]
pub struct GerberFlash {
    pub angle: f64,
    pub refdes: String,
    pub component_path: Option<String>,
    pub pin: String,
    pub net: Option<String>,
    pub mechanical: bool,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub shape: String,
    pub roundrect_rratio: f64,
    /// Drilled pad: occupies (or, for NPTH, blocks) every copper layer.
    pub plated: bool,
    /// Non-plated hole: no copper flash, drilled in the NPTH file.
    pub npth: bool,
    pub hole_width: f64,
    pub hole_height: f64,
    /// World drill long-axis angle; only cardinal angles are exportable.
    pub hole_angle: f64,
}

/// Resolve every placed part's pad world positions (with size and board side),
/// reusing the same footprint geometry as the router / editor.
pub fn collect_part_pad_flashes(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<(GerberFlash, bool /* back side */)> {
    let mut flashes = Vec::new();
    let net_of = resolve_schematic_pin_nets(project);
    for part in &project.board.parts {
        let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) else {
            continue;
        };
        let back = part.layer == "back" || part.flipped;
        let swap = matches!(part.rotation.rem_euclid(360.0) as i64, 90 | 270);
        let component_path = board_part_component_path(part).ok().map(|p| p.to_string());
        for pad in &geom.pads {
            let (lx, ly) = transform_footprint_point(
                geom.width,
                geom.height,
                part.rotation,
                part.flipped,
                pad.cx,
                pad.cy,
            );
            let (w, h, angle) = pad_world_geometry(part, pad, swap);
            let (hole_width, hole_height) = if swap {
                (pad.hole_height, pad.hole_width)
            } else {
                (pad.hole_width, pad.hole_height)
            };
            flashes.push((
                GerberFlash {
                    angle,
                    refdes: part.refdes.clone(),
                    component_path: component_path.clone(),
                    pin: pad.pin.clone(),
                    net: component_path
                        .as_ref()
                        .and_then(|path| net_of.get(&format!("{}:{}", path, pad.pin.trim())))
                        .cloned(),
                    mechanical: part.footprint_ref.starts_with("MountingHole:"),
                    cx: part.x + lx,
                    cy: part.y + ly,
                    w,
                    h,
                    shape: pad.shape.clone(),
                    roundrect_rratio: pad.roundrect_rratio,
                    plated: pad.plated,
                    npth: pad.npth,
                    hole_width,
                    hole_height,
                    hole_angle: if part.flipped {
                        -(pad.hole_angle
                            + part.rotation
                            + if pad.hole_height > pad.hole_width {
                                90.0
                            } else {
                                0.0
                            })
                    } else {
                        pad.hole_angle
                            + part.rotation
                            + if pad.hole_height > pad.hole_width {
                                90.0
                            } else {
                                0.0
                            }
                    }
                    .rem_euclid(360.0),
                },
                back != pad.opposite_side,
            ));
        }
    }
    flashes
}

// ═══════════════════════════════════════════════════════════════════════
//  Board pad resolution + geometry (shared by P6 pads API, P2 copper DRC,
//  P5 SVG render). All coordinates are canvas units (10 = 1 mm), Y-down,
//  matching the editor and `resolve_part_geometry` / `transform_footprint_point`.
// ═══════════════════════════════════════════════════════════════════════

/// A placed pad in world coordinates, with the net it belongs to (if any).
pub struct BoardPad {
    pub angle: f64,
    pub shape: String,
    pub roundrect_rratio: f64,
    pub refdes: String,
    pub component_id: String,
    pub component_path: Option<String>,
    pub pin: String,
    pub net: Option<String>,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub part_cx: f64,
    pub part_cy: f64,
    /// "front" | "back": the side the part sits on.
    pub side: String,
    /// Plated through-hole: the pad exists on *both* copper layers, so pour
    /// knock-outs, thermal relief and clearance checks must consider it on the
    /// far side too.
    pub plated: bool,
    /// Circular / oval pad.
    pub round: bool,
}

struct ResolvedNetIdentity {
    name: String,
    occurrence: String,
    // A whole bus has no scalar PCB name of its own. Keep the existing
    // breakout name only if all leaves using this lane agree on it.
    breakout_names: Option<std::collections::BTreeSet<String>>,
}

type PortLanes = HashMap<(String, u32), usize>;

/// One entry per lane in net order. Indexing the result by lane (rather
/// than by the absolute bit number) also handles e.g. P[4:7] -> Q[0:3].
fn endpoint_bits(
    schematic: &core_rs::Schematic,
    module: &core_rs::SchematicModule,
    endpoint: &NetEndpoint,
) -> Vec<u32> {
    let (owner, id, selection) = match endpoint {
        NetEndpoint::ComponentPin { .. } => return vec![0],
        NetEndpoint::ModulePort { port_id, selection } => (Some(module), port_id, selection),
        NetEndpoint::InstancePort {
            instance_id,
            port_id,
            selection,
        } => {
            let child = module
                .instances
                .iter()
                .find(|i| i.id == *instance_id)
                .and_then(|i| schematic.modules.get(&i.module_id));
            (child, port_id, selection)
        }
    };
    // Legacy scalar designs can refer to an undeclared port. Preserve their
    // one-lane behaviour; hierarchy ERC still reports the missing definition.
    let width = owner
        .and_then(|m| m.ports.iter().find(|p| p.id == *id))
        .map_or(1, |p| p.width);
    selection.expand(width).unwrap_or_default()
}

/// Resolve each occurrence separately. A port transfers one identity per
/// selected bit, while a physical component pin always has exactly one lane.
pub fn resolve_schematic_pin_nets(project: &Project) -> HashMap<String, String> {
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let mut pins = HashMap::new();
    let mut identities = Vec::new();

    fn visit(
        schematic: &core_rs::Schematic,
        module_id: &str,
        instance_ids: &[String],
        parent_ports: &PortLanes,
        pins: &mut HashMap<String, usize>,
        identities: &mut Vec<ResolvedNetIdentity>,
    ) {
        let Some(module) = schematic.modules.get(module_id) else {
            return;
        };
        let occurrence = if instance_ids.is_empty() {
            "top".into()
        } else {
            instance_ids.join("/")
        };
        let mut child_ports: HashMap<&str, PortLanes> = HashMap::new();

        for net in &module.nets {
            let ends: Vec<_> = net
                .endpoints
                .iter()
                .map(|ep| (ep, endpoint_bits(schematic, module, ep)))
                .collect();
            let width = ends.iter().map(|(_, bits)| bits.len()).max().unwrap_or(0);
            for lane in 0..width {
                let inherited = ends.iter().find_map(|(ep, bits)| {
                    let NetEndpoint::ModulePort { port_id, .. } = ep else {
                        return None;
                    };
                    parent_ports
                        .get(&(port_id.clone(), *bits.get(lane)?))
                        .copied()
                });
                let key = inherited.unwrap_or_else(|| {
                    let name = if width == 1 {
                        net.name.clone()
                    } else {
                        format!("{}[{lane}]", net.name)
                    };
                    identities.push(ResolvedNetIdentity {
                        name,
                        occurrence: occurrence.clone(),
                        breakout_names: (width > 1).then(Default::default),
                    });
                    identities.len() - 1
                });
                for (ep, bits) in &ends {
                    let Some(&bit) = bits.get(lane) else { continue };
                    match ep {
                        NetEndpoint::ComponentPin { component_id, pin } => {
                            if let Ok(path) = ComponentInstancePath::new(
                                instance_ids.to_vec(),
                                component_id.clone(),
                            ) {
                                pins.insert(format!("{}:{}", path, pin.trim()), key);
                                if let Some(names) = &mut identities[key].breakout_names {
                                    names.insert(net.name.clone());
                                }
                            }
                        }
                        NetEndpoint::InstancePort {
                            instance_id,
                            port_id,
                            ..
                        } => {
                            child_ports
                                .entry(instance_id)
                                .or_default()
                                .insert((port_id.clone(), bit), key);
                        }
                        NetEndpoint::ModulePort { .. } => {}
                    }
                }
            }
        }
        for instance in &module.instances {
            let mut path = instance_ids.to_vec();
            path.push(instance.id.clone());
            visit(
                schematic,
                &instance.module_id,
                &path,
                &child_ports.remove(instance.id.as_str()).unwrap_or_default(),
                pins,
                identities,
            );
        }
    }

    visit(
        &schematic,
        &schematic.top_module_id,
        &[],
        &PortLanes::new(),
        &mut pins,
        &mut identities,
    );
    // An alias must never join two unrelated lanes, even inside one occurrence.
    let mut counts = HashMap::<String, usize>::new();
    let mut alias_counts = HashMap::<String, usize>::new();
    for identity in &identities {
        *counts.entry(identity.name.clone()).or_default() += 1;
        if let Some(names) = &identity.breakout_names {
            if names.len() == 1 {
                *alias_counts
                    .entry(names.first().unwrap().clone())
                    .or_default() += 1;
            }
        }
    }
    let names: Vec<_> = identities
        .into_iter()
        .map(|identity| {
            if let Some(aliases) = identity.breakout_names {
                if aliases.len() == 1 {
                    let name = aliases.into_iter().next().unwrap();
                    if alias_counts[&name] == 1 && !counts.contains_key(&name) {
                        return name;
                    }
                }
            }
            if counts[&identity.name] > 1 {
                format!("{}/{}", identity.occurrence, identity.name)
            } else {
                identity.name
            }
        })
        .collect();
    pins.into_iter()
        .map(|(pin, key)| (pin, names[key].clone()))
        .collect()
}

fn pad_world_geometry(part: &BoardPart, pad: &PadCenter, swap: bool) -> (f64, f64, f64) {
    if pad.shape == "right_triangle" {
        // Reflecting the triangle interchanges its two oriented legs.
        return if part.flipped {
            (
                pad.h,
                pad.w,
                (part.rotation + 90. - pad.hole_angle).rem_euclid(360.),
            )
        } else {
            (
                pad.w,
                pad.h,
                (part.rotation + pad.hole_angle).rem_euclid(360.),
            )
        };
    }
    let (w, h) = if swap { (pad.h, pad.w) } else { (pad.w, pad.h) };
    let angle = (part.rotation - if swap { 90. } else { 0. }
        + if part.flipped {
            -pad.hole_angle
        } else {
            pad.hole_angle
        })
    .rem_euclid(180.);
    (w, h, angle)
}

impl BoardPad {
    pub fn land(&self) -> super::pad_geometry::Land {
        let shape = if self.shape.is_empty() {
            if self.round {
                "oval"
            } else {
                "rect"
            }
        } else {
            &self.shape
        };
        super::pad_geometry::Land::new(
            self.cx,
            self.cy,
            self.w,
            self.h,
            shape,
            self.roundrect_rratio,
            self.angle,
        )
    }
    pub fn bounds(&self) -> [f64; 4] {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (hw, hh) = (
            (self.w * c.abs() + self.h * s.abs()) / 2.,
            (self.w * s.abs() + self.h * c.abs()) / 2.,
        );
        [self.cx - hw, self.cy - hh, self.cx + hw, self.cy + hh]
    }

    /// Is this pad present on the given copper side ("front" / "back")?
    pub fn on_side(&self, side: &str) -> bool {
        self.plated || self.side == side
    }
}

/// Resolve every placed part's pads to world coordinates, tagging each with the
/// net that references `component_id:pin` in the schematic. Reuses the exact
/// footprint geometry + transform the router and Gerber export use.
pub fn resolve_board_pads(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<BoardPad> {
    // net-of "component_path:pin" -> net name (first wins). A bare component
    // ID is never used here because two instances may share that ID.
    let net_of = resolve_schematic_pin_nets(project);

    let mut pads = Vec::new();
    for part in &project.board.parts {
        let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) else {
            continue;
        };
        let swap = matches!(part.rotation.rem_euclid(360.0) as i64, 90 | 270);
        let back = part.layer == "back" || part.flipped;
        for pad in &geom.pads {
            let (lx, ly) = transform_footprint_point(
                geom.width,
                geom.height,
                part.rotation,
                part.flipped,
                pad.cx,
                pad.cy,
            );
            let (w, h, angle) = pad_world_geometry(part, pad, swap);
            let component_path = board_part_component_path(part).ok();
            let net = component_path
                .as_ref()
                .and_then(|path| net_of.get(&format!("{}:{}", path, pad.pin.trim())))
                .cloned();
            pads.push(BoardPad {
                angle,
                shape: pad.shape.clone(),
                roundrect_rratio: pad.roundrect_rratio,
                refdes: part.refdes.clone(),
                component_id: part.component_id.clone(),
                component_path: component_path.map(|path| path.to_string()),
                pin: pad.pin.clone(),
                net,
                cx: part.x + lx,
                cy: part.y + ly,
                w,
                h,
                part_cx: part.x + geom.width / 2.0,
                part_cy: part.y + geom.height / 2.0,
                side: if back != pad.opposite_side {
                    "back"
                } else {
                    "front"
                }
                .to_string(),
                plated: pad.plated,
                round: pad.round,
            });
        }
    }
    pads
}

/// Axis-aligned bounding box of a placed part in world coordinates (its footprint
/// courtyard: `part.(x,y)` origin + geometry size, including any body/pad/silk
/// overhang, swapping for 90/270 rotation).
pub fn part_world_bbox(
    part: &BoardPart,
    library: &HashMap<String, ComponentFootprint>,
) -> Option<(f64, f64, f64, f64)> {
    let geom = resolve_part_geometry(&part.footprint_ref, library)?;
    Some(resolved_part_world_bbox(part, &geom))
}

pub fn resolved_part_world_bbox(part: &BoardPart, geom: &ResolvedGeom) -> (f64, f64, f64, f64) {
    courtyard_bounds(&resolved_courtyard_corners(part, geom))
}

/// The four corners of the native placement envelope, in perimeter order and board coordinates.
pub fn resolved_courtyard_corners(part: &BoardPart, geom: &ResolvedGeom) -> [(f64, f64); 4] {
    let has_body = geom.body.x.is_finite()
        && geom.body.y.is_finite()
        && geom.body.width.is_finite()
        && geom.body.height.is_finite()
        && geom.body.width > 0.0
        && geom.body.height > 0.0;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = if has_body {
        (
            geom.body.x,
            geom.body.y,
            geom.body.x + geom.body.width,
            geom.body.y + geom.body.height,
        )
    } else {
        (0.0, 0.0, geom.width, geom.height)
    };
    for pad in &geom.pads {
        min_x = min_x.min(pad.cx - pad.w / 2.0);
        min_y = min_y.min(pad.cy - pad.h / 2.0);
        max_x = max_x.max(pad.cx + pad.w / 2.0);
        max_y = max_y.max(pad.cy + pad.h / 2.0);
    }
    for stroke in &geom.silk {
        let hw = stroke.width.max(0.0) / 2.0;
        for pt in &stroke.points {
            if pt[0].is_finite() && pt[1].is_finite() {
                min_x = min_x.min(pt[0] - hw);
                min_y = min_y.min(pt[1] - hw);
                max_x = max_x.max(pt[0] + hw);
                max_y = max_y.max(pt[1] + hw);
            }
        }
    }
    // Rotation is about the footprint centre, just like pad resolution. Merely
    // swapping width/height at the unrotated origin shifts the courtyard.
    let corners = [
        (min_x, min_y),
        (max_x, min_y),
        (max_x, max_y),
        (min_x, max_y),
    ];
    corners.map(|(x, y)| {
        let (x, y) = crate::common::geometry::transform_footprint_point(
            geom.width,
            geom.height,
            part.rotation,
            part.flipped,
            x,
            y,
        );
        (part.x + x, part.y + y)
    })
}

pub fn courtyard_bounds(corners: &[(f64, f64); 4]) -> (f64, f64, f64, f64) {
    let mut bounds = (corners[0].0, corners[0].1, corners[0].0, corners[0].1);
    for &(x, y) in &corners[1..] {
        bounds.0 = bounds.0.min(x);
        bounds.1 = bounds.1.min(y);
        bounds.2 = bounds.2.max(x);
        bounds.3 = bounds.3.max(y);
    }
    bounds
}

/// Minimum translation to separate two overlapping rectangular courtyards.
/// Projection on both rectangles' edge normals also handles containment.
pub fn courtyard_penetration(a: &[(f64, f64); 4], b: &[(f64, f64); 4]) -> Option<f64> {
    const EPS: f64 = 1e-6;
    let mut depth = f64::INFINITY;
    for corners in [a, b] {
        for edge in corners[..3].windows(2) {
            let dx = edge[1].0 - edge[0].0;
            let dy = edge[1].1 - edge[0].1;
            let length = dx.hypot(dy);
            if length == 0.0 {
                return None;
            }
            let project = |rect: &[(f64, f64); 4]| {
                let values = rect.map(|(x, y)| ((x - a[0].0) * dy - (y - a[0].1) * dx) / length);
                values.iter().fold((values[0], values[0]), |(lo, hi), &v| {
                    (lo.min(v), hi.max(v))
                })
            };
            let (a_lo, a_hi) = project(a);
            let (b_lo, b_hi) = project(b);
            let overlap = (a_hi - b_lo).min(b_hi - a_lo);
            if overlap <= EPS {
                return None;
            }
            depth = depth.min(overlap);
        }
    }
    Some(depth)
}

/// Signed distance between two 4-corner courtyards in canvas units (negative when overlapping).
pub fn courtyard_signed_gap(a: &[(f64, f64); 4], b: &[(f64, f64); 4]) -> f64 {
    if let Some(depth) = courtyard_penetration(a, b) {
        return -depth;
    }
    let mut best = f64::INFINITY;
    for i in 0..4 {
        let a0 = a[i];
        let a1 = a[(i + 1) % 4];
        for j in 0..4 {
            let (p, q) =
                crate::common::geometry::closest_points_segment_segment(a0, a1, b[j], b[(j + 1) % 4]);
            best = best.min((p.0 - q.0).hypot(p.1 - q.1));
        }
    }
    best
}

/// The 3D model a footprint references, resolved to a file on disk plus the
/// placement KiCad applies to it (offset in mm, scale, rotation in degrees).
#[derive(Debug, Serialize)]
pub struct FootprintModel3d {
    /// Absolute path of the model file (.step / .stp / .wrl).
    pub path: String,
    /// File extension in lower case, so the client knows how to parse it.
    pub format: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

/// Parse the `(model ...)` entry of a `.kicad_mod` and resolve its path against
/// the KiCad install. KiCad writes the path with an environment variable such as
/// `${KICAD10_3DMODEL_DIR}`; any of those map to `<root>/3dmodels`.
pub fn parse_footprint_model_3d(content: &str, kicad_root: &str) -> Option<FootprintModel3d> {
    let root = kicad_symbol::parse_sexpr(content)?;
    let items = root.as_list()?;
    let model = items.iter().find(|node| {
        node.as_list()
            .and_then(|l| l.first())
            .and_then(|n| n.as_atom())
            == Some("model")
    })?;
    let list = model.as_list()?;
    let raw_path = list.get(1).and_then(|n| n.as_atom())?;

    let triple = |key: &str, default: f64| -> [f64; 3] {
        let mut out = [default; 3];
        if let Some(section) = kicad_symbol::find_child(list, key) {
            // (offset (xyz 0 0 0))
            if let Some(xyz) = section.get(1).and_then(|n| n.as_list()) {
                // `xyz` is `(xyz x y z)`, so the value for axis i is at i + 1.
                for (i, axis) in out.iter_mut().enumerate() {
                    if let Some(v) = xyz
                        .get(i + 1)
                        .and_then(|n| n.as_atom())
                        .and_then(|s| s.parse().ok())
                    {
                        *axis = v;
                    }
                }
            }
        }
        out
    };

    // Strip the leading ${VAR}/ and hang the rest off <root>/3dmodels.
    let rel = match raw_path.split_once('}') {
        Some((_, rest)) => rest.trim_start_matches('/'),
        None => raw_path,
    };
    let base = PathBuf::from(kicad_root.trim()).join("3dmodels");
    let mut path = base.join(rel);

    // The browser tessellates STEP; it cannot render VRML. Prefer STEP even
    // when the KiCad footprint references the adjacent .wrl file.
    for ext in ["step", "stp", "wrl"] {
        let candidate = path.with_extension(ext);
        if candidate.is_file() {
            path = candidate;
            break;
        }
    }
    if !path.is_file() {
        return None;
    }

    let format = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    Some(FootprintModel3d {
        path: path.to_string_lossy().to_string(),
        format,
        offset: triple("offset", 0.0),
        scale: triple("scale", 1.0),
        rotate: triple("rotate", 0.0),
    })
}

/// Resolve "Library:Name" to its `.kicad_mod` path inside a KiCad install.
pub fn kicad_mod_path(footprint_ref: &str, kicad_root: &str) -> Option<PathBuf> {
    let (lib, name) = footprint_ref.trim().split_once(':')?;
    if [lib, name]
        .iter()
        .any(|s| s.is_empty() || s.contains(['/', '\\', ':']) || *s == "." || *s == "..")
    {
        return None;
    }
    Some(
        PathBuf::from(kicad_root.trim())
            .join("footprints")
            .join(format!("{}.pretty", lib))
            .join(format!("{}.kicad_mod", name)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_pad_shape_is_authoritative_without_legacy_round_flag() {
        let mut library = two_pad_library();
        let model = library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap();
        model.pads[0].shape = Some("circle".into());
        model.pads[0].round = None;
        model.pads[1].shape = Some("rect".into());
        model.pads[1].round = Some(true);
        let resolved = footprint_model_to_resolved(model);
        assert!(resolved.pads[0].round);
        assert!(!resolved.pads[1].round);
    }

    #[test]
    fn parser_keeps_non_plated_holes_with_their_drill() {
        let geometry = parse_kicad_mod_geometry(
            r#"(footprint "Test"
                (pad "1" smd rect (at 0 0) (size 1.0 1.0) (layers "F.Cu"))
                (pad "" np_thru_hole circle (at 3 0) (size 1.0 1.0) (drill 1.0) (layers "*.Cu" "*.Mask"))
                (pad "" np_thru_hole circle (at 9 0) (size 0.8 0.8) (drill 0.8) (layers "*.Mask")))"#,
            "Test",
        )
        .unwrap();
        assert_eq!(geometry.pads.len(), 3);
        for pad in &geometry.pads[1..] {
            assert!(!pad.plated_through);
            assert!(pad.hole_width > 0.0 && pad.hole_width == pad.hole_height);
        }
        // The mask-only hole was never imported before; it must not move the
        // origin of a footprint that is already placed on boards.
        // Box: x -0.5..3.5 mm (40 canvas units) plus a 5-unit margin each side.
        assert_eq!(geometry.width, 50.0);
    }

    #[test]
    fn parser_ignores_paste_only_pad_apertures() {
        let geometry = parse_kicad_mod_geometry(
            r#"(footprint "Test"
                (pad "" smd rect (at 0 0) (size 0.4 0.3) (layers "F.Paste"))
                (pad "1" smd rect (at 0 0) (size 1.0 0.5) (layers "F.Cu" "F.Paste")))"#,
            "Test",
        )
        .unwrap();

        assert_eq!(geometry.pads.len(), 1);
        assert_eq!(geometry.pads[0].pin, "1");
    }

    // ── Pad world coordinates ────────────────────────────────────────────
    //
    // `resolve_board_pads` is what `GET /board/pads` answers with, and it is the
    // single source of truth for where a pad is: the router, the board DRC, the
    // Gerber export and the editor's ratsnest all read these numbers. If they
    // were ever recomputed somewhere else, the check and the drawing would
    // disagree about the same pad — so the transform is pinned here.

    use crate::{FootprintBody, FootprintPad};
    use core_rs::{BoardPart, Component, Net};

    #[test]
    fn diameter_only_round_drill_does_not_invent_a_slot() {
        let lib = two_pad_library();
        let mut model = lib
            .values()
            .next()
            .unwrap()
            .footprint_model
            .clone()
            .unwrap();
        model.pads[0].plated_through = Some(true);
        model.pads[0].hole_diameter = Some(27.0);
        let pad = &footprint_model_to_resolved(&model).pads[0];
        assert_eq!((pad.hole_width, pad.hole_height), (27.0, 27.0));
        model.pads[0].hole_shape = Some("oval".into());
        assert_eq!(footprint_model_to_resolved(&model).pads[0].hole_width, 0.0);
    }

    fn two_pad_library() -> HashMap<String, ComponentFootprint> {
        // 40 x 20 body; pad 1 on the left, pad 2 on the right, both 10 x 10.
        let model = FootprintModel {
            width: 40.0,
            height: 20.0,
            body: FootprintBody {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 20.0,
                round: None,
            },
            pads: vec![
                FootprintPad {
                    pin: "1".to_string(),
                    x: 0.0,
                    y: 5.0,
                    width: 10.0,
                    height: 10.0,
                    round: None,
                    shape: None,
                    angle: None,
                    roundrect_rratio: None,
                    plated_through: None,
                    hole_diameter: None,
                    hole_shape: None,
                    hole_width: None,
                    hole_height: None,
                    opposite_side: None,
                },
                FootprintPad {
                    pin: "2".to_string(),
                    x: 30.0,
                    y: 5.0,
                    width: 10.0,
                    height: 10.0,
                    round: None,
                    shape: None,
                    angle: None,
                    roundrect_rratio: None,
                    plated_through: None,
                    hole_diameter: None,
                    hole_shape: None,
                    hole_width: None,
                    hole_height: None,
                    opposite_side: None,
                },
            ],
            silk: vec![],
        };
        let part = ComponentFootprint {
            footprint_ref: Some("TEST_2PAD".to_string()),
            footprint_model: Some(model),
            ..Default::default()
        };
        HashMap::from([("test".to_string(), part)])
    }

    fn project_with_placed_part(rotation: f64, flipped: bool) -> Project {
        let mut project = Project::new("pads");
        project.schematic.components.push(Component {
            id: "cmp-r1".to_string(),
            refdes: "R1".to_string(),
            value: "10k".to_string(),
            footprint_ref: Some("TEST_2PAD".to_string()),
            symbol_ref: None,
        });
        project.schematic.nets.push(Net {
            name: "VCC".to_string(),
            pins: vec!["cmp-r1:1".to_string()],
        });
        project.schematic.synchronize_top_module_from_legacy_view();
        project.board.parts.push(BoardPart {
            lock: None,
            id: "part-1".to_string(),
            component_id: "cmp-r1".to_string(),
            component_path: None,
            source_key: Some("cmp-r1@0".to_string()),
            refdes: "R1".to_string(),
            footprint_ref: "TEST_2PAD".to_string(),
            x: 100.0,
            y: 200.0,
            layer: "front".to_string(),
            rotation,
            flipped,
        });
        project
    }

    #[test]
    fn an_unrotated_pad_sits_at_the_part_origin_plus_its_own_centre() {
        let project = project_with_placed_part(0.0, false);
        let pads = resolve_board_pads(&project, &two_pad_library());

        assert_eq!(pads.len(), 2);
        let pad1 = pads.iter().find(|pad| pad.pin == "1").unwrap();
        let pad2 = pads.iter().find(|pad| pad.pin == "2").unwrap();

        // Pad centre in footprint space is (x + w/2, y + h/2) = (5, 10) / (35, 10).
        assert_eq!((pad1.cx, pad1.cy), (105.0, 210.0));
        assert_eq!((pad2.cx, pad2.cy), (135.0, 210.0));
        assert_eq!((pad1.w, pad1.h), (10.0, 10.0));
        // Part centre is the courtyard centre, not the origin.
        assert_eq!((pad1.part_cx, pad1.part_cy), (120.0, 210.0));
        assert_eq!(pad1.side, "front");
    }

    #[test]
    fn rotating_a_part_by_90_turns_the_pads_about_the_body_centre_and_swaps_pad_size() {
        let project = project_with_placed_part(90.0, false);
        let pads = resolve_board_pads(&project, &two_pad_library());

        let pad1 = pads.iter().find(|pad| pad.pin == "1").unwrap();
        let pad2 = pads.iter().find(|pad| pad.pin == "2").unwrap();

        // Body centre (20, 10); pad 1 is 15 to its left, so 90° puts it 15 below.
        assert_eq!((pad1.cx, pad1.cy), (120.0, 195.0));
        assert_eq!((pad2.cx, pad2.cy), (120.0, 225.0));
        // A 90° part is measured across its other axis, so w/h swap with it.
        assert_eq!((pad1.w, pad1.h), (10.0, 10.0));
        assert_eq!((pad1.part_cx, pad1.part_cy), (120.0, 210.0));
        assert_eq!(
            part_world_bbox(&project.board.parts[0], &two_pad_library()),
            Some((110.0, 190.0, 130.0, 230.0))
        );
    }

    #[test]
    fn flipping_a_part_mirrors_its_pads_across_the_body() {
        let project = project_with_placed_part(0.0, true);
        let pads = resolve_board_pads(&project, &two_pad_library());

        let pad1 = pads.iter().find(|pad| pad.pin == "1").unwrap();
        let pad2 = pads.iter().find(|pad| pad.pin == "2").unwrap();

        // Mirrored in x about the 40-wide body: pad 1 lands where pad 2 was.
        assert_eq!((pad1.cx, pad1.cy), (135.0, 210.0));
        assert_eq!((pad2.cx, pad2.cy), (105.0, 210.0));
        assert_eq!(pad1.side, "back", "a flipped part is on the back copper");
    }

    #[test]
    fn a_pad_carries_the_net_its_schematic_pin_is_on() {
        let project = project_with_placed_part(0.0, false);
        let pads = resolve_board_pads(&project, &two_pad_library());

        let pad1 = pads.iter().find(|pad| pad.pin == "1").unwrap();
        let pad2 = pads.iter().find(|pad| pad.pin == "2").unwrap();
        assert_eq!(pad1.net.as_deref(), Some("VCC"));
        assert_eq!(pad2.net, None, "pin 2 is on no net");
    }

    #[test]
    fn a_part_whose_footprint_has_no_geometry_contributes_no_pads() {
        let mut project = project_with_placed_part(0.0, false);
        project.board.parts[0].footprint_ref = "UNKNOWN_FOOTPRINT".to_string();

        assert!(resolve_board_pads(&project, &two_pad_library()).is_empty());
    }

    #[test]
    fn parser_expands_courtyard_and_body_from_crtyd_fab_and_silk() {
        let geometry = parse_kicad_mod_geometry(
            r#"(footprint "C_Disc_D6.0mm_W4.4mm_P5.00mm"
                (fp_line (start -0.62 -2.32) (end 5.62 -2.32) (stroke (width 0.12)) (layer "F.SilkS"))
                (fp_line (start 5.62 2.32) (end -0.62 2.32) (stroke (width 0.12)) (layer "F.SilkS"))
                (fp_rect (start -1.05 -2.45) (end 6.05 2.45) (stroke (width 0.05)) (layer "F.CrtYd"))
                (fp_rect (start -0.5 -2.2) (end 5.5 2.2) (stroke (width 0.1)) (layer "F.Fab"))
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask"))
                (pad "2" thru_hole circle (at 5 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask")))"#,
            "C_Disc_D6.0mm_W4.4mm_P5.00mm",
        )
        .unwrap();

        assert!((geometry.width - 76.0).abs() < 1e-6);
        assert!((geometry.height - 49.0).abs() < 1e-6);
        assert!(geometry.body.height >= 47.6 - 1e-6);
        for stroke in &geometry.silk {
            for pt in &stroke.points {
                assert!(pt[0] >= 0.0 && pt[0] <= geometry.width);
                assert!(pt[1] >= 0.0 && pt[1] <= geometry.height);
            }
        }
    }

    #[test]
    fn part_world_bbox_includes_overhanging_silk_when_rotated() {
        let mut library = two_pad_library();
        let model = library
            .get_mut("test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap();
        model.silk.push(KicadSilkDto {
            side: "front".to_string(),
            width: 1.2,
            points: vec![[6.8, -10.2], [33.2, 30.2]],
        });
        let project = project_with_placed_part(90.0, false);
        let bbox = part_world_bbox(&project.board.parts[0], &library).unwrap();
        // Rotated 90° about (20, 10) at part origin (100, 200):
        // y = -10.8..30.8 in local space maps to world x = 120 + (10 - 30.8) .. 120 + (10 - (-10.8)) = 99.2..140.8
        assert!((bbox.0 - 99.2).abs() < 1e-6);
        assert!((bbox.2 - 140.8).abs() < 1e-6);
    }
}

#[cfg(test)]
mod bus_tests {
    use super::*;
    use core_rs::PortSelection::{Bit, Range, Whole};
    use serde_json::json;

    #[test]
    fn bus_bits_remain_distinct_through_ranges_and_repeated_instances() {
        let mut project = Project::new("lane-map");
        let top = project.schematic.top_module_id.clone();
        let port = json!({"id":"p","name":"DATA","direction":"bidirectional","signal_type":"digital","width":4,"required":true});
        let mut leaf: core_rs::SchematicModule = serde_json::from_value(json!({
            "id":"leaf","name":"leaf","ports":[port],"layout":{},
            "components":[{"id":"U","refdes":"U1","value":"IO"}]
        }))
        .unwrap();
        for index in 0..4 {
            leaf.nets.push(core_rs::HierarchicalNet {
                name: format!("DQ{index}"),
                endpoints: vec![
                    NetEndpoint::ModulePort {
                        port_id: "p".into(),
                        selection: Bit { index },
                    },
                    NetEndpoint::ComponentPin {
                        component_id: "U".into(),
                        pin: index.to_string(),
                    },
                ],
            });
        }
        project.schematic.modules.insert("leaf".into(), leaf);
        let parent = project.schematic.modules.get_mut(&top).unwrap();
        let endpoint = |id: &str, selection| NetEndpoint::InstancePort {
            instance_id: id.into(),
            port_id: "p".into(),
            selection,
        };
        for id in ["A", "B"] {
            parent.instances.push(
                serde_json::from_value(json!({"id":id,"refdes":id,"module_id":"leaf"})).unwrap(),
            );
        }
        parent.nets.push(core_rs::HierarchicalNet {
            name: "DATA".into(),
            endpoints: vec![endpoint("A", Whole), endpoint("B", Whole)],
        });
        project.schematic.synchronize_legacy_view_from_top();
        let pins = resolve_schematic_pin_nets(&project);
        assert_eq!(pins.len(), 8);
        for i in 0..4 {
            assert_eq!(pins[&format!("/top/i/A/c/U:{i}")], format!("DQ{i}"));
            assert_eq!(pins[&format!("/top/i/B/c/U:{i}")], format!("DQ{i}"));
        }
        let parent = project.schematic.modules.get_mut(&top).unwrap();
        parent.nets[0].endpoints = vec![
            endpoint("A", Range { start: 2, end: 3 }),
            endpoint("B", Range { start: 0, end: 1 }),
        ];
        parent.nets.push(core_rs::HierarchicalNet {
            name: "SYNC".into(),
            endpoints: vec![
                endpoint("A", Bit { index: 0 }),
                endpoint("B", Bit { index: 3 }),
            ],
        });
        project.schematic.synchronize_legacy_view_from_top();
        let pins = resolve_schematic_pin_nets(&project);
        let net = |id: &str, i| &pins[&format!("/top/i/{id}/c/U:{i}")];
        assert_eq!(net("A", 2), net("B", 0));
        assert_eq!(net("A", 3), net("B", 1));
        assert_ne!(net("A", 2), net("A", 3));
        assert_eq!(net("A", 0), "SYNC");
        assert_eq!(net("B", 3), "SYNC");
        assert_ne!(net("A", 1), net("B", 1));
    }
}
