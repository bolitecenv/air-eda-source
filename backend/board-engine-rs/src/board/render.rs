//! Shared board display/manufacturing geometry and SVG rendering.
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::ComponentFootprint;
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A background cut-out that erases the pour around foreign copper (the pour's
/// clearance). Sizes already include the clearance, so the frontend just draws
/// them in the canvas background colour on top of the fill.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PourKnockout {
    Track {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        width: f64,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    Disc {
        x: f64,
        y: f64,
        r: f64,
    },
}

/// A thermal-relief spoke bar (plane copper bridging a same-net pad/via).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PourSpoke {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderPour {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regions: Option<Vec<core_rs::CopperShape>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fill_stale: bool,
    pub id: String,
    pub net: String,
    pub layer: String,
    pub outline: Vec<[f64; 2]>,
    pub edge_clearance: f64,
    pub knockouts: Vec<PourKnockout>,
    pub spokes: Vec<PourSpoke>,
}

/// A silkscreen stroke placed on the board (world coordinates, canvas units).
#[derive(Debug, Serialize)]
pub struct RenderSilk {
    /// "front" | "back".
    pub side: String,
    /// Identity of the placed part this stroke belongs to ("component_path",
    /// falling back to "component_id"), so the web editor can transform the
    /// stroke live while that part is moved, rotated or flipped.
    pub part_id: String,
    pub width: f64,
    pub points: Vec<[f64; 2]>,
}

/// A window in the solder mask. The mask covers the whole board except these,
/// which is what leaves a pad solderable. Sizes already include the mask
/// expansion, so a client just punches them out of the board outline.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum MaskOpening {
    Rect { x: f64, y: f64, w: f64, h: f64 },
    Disc { x: f64, y: f64, r: f64 },
    Polygon { points: Vec<[f64; 2]> },
}

#[derive(Debug, Serialize)]
pub struct MaskRegion {
    pub outline: Vec<[f64; 2]>,
    pub holes: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug, Serialize)]
pub struct RenderMask {
    /// "front" | "back".
    pub side: String,
    pub openings: Vec<MaskOpening>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<MaskRegion>,
}

/// Placement used for this exact render response. Clients must not infer it
/// from a later board state while a move/rotation or save is in flight.
#[derive(Debug, Serialize)]
pub struct RenderPartTransform {
    pub id: String,
    pub component_id: String,
    pub component_path: Option<String>,
    pub footprint_ref: String,
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub flipped: bool,
    pub side: String,
    pub width: f64,
    pub height: f64,
}

/// Bind each response's geometry to its actual source pose, including dimensions.
pub fn resolved_part_transforms(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<RenderPartTransform> {
    project
        .board
        .parts
        .iter()
        .filter_map(|part| {
            let geometry = resolve_part_geometry(&part.footprint_ref, library)?;
            Some(RenderPartTransform {
                id: part.id.clone(),
                component_id: part.component_id.clone(),
                component_path: board_part_component_path(part)
                    .ok()
                    .map(|path| path.to_string()),
                footprint_ref: part.footprint_ref.clone(),
                x: part.x,
                y: part.y,
                rotation: part.rotation,
                flipped: part.flipped,
                side: if part.layer == "back" || part.flipped {
                    "back"
                } else {
                    "front"
                }
                .into(),
                width: geometry.width,
                height: geometry.height,
            })
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct RenderModelResponse {
    pub part_transforms: Vec<RenderPartTransform>,
    pub copper_graphics: Vec<RenderCopperGraphic>,
    pub pours: Vec<RenderPour>,
    pub silk: Vec<RenderSilk>,
    pub mask: Vec<RenderMask>,
    /// Board outline the mask is applied to (canvas units), so clients do not
    /// have to re-derive it.
    pub outline: Vec<[f64; 2]>,
    pub outline_path: Option<String>,
    /// Trace ends that land only on a same-net pour. Filled by the HTTP
    /// handler alone; DRC callers of the model never pay for it.
    pub pour_entries: Vec<crate::common::assembly_dfm::PourEntry>,
}

#[derive(Debug, Serialize)]
pub struct RenderCopperGraphic {
    #[serde(flatten)]
    pub trace: BoardTrace,
    pub part_id: String,
}

/// How far a mask window is grown beyond the copper it exposes (canvas units;
/// KiCad's default solder-mask expansion is 0.05 mm).
pub fn board_mask_expansion(board: &core_rs::Board) -> f64 {
    // Invalid persisted settings fail the design/export gate. Keep the viewer
    // finite so the explicit diagnostic remains usable.
    board
        .soldermask_expansion
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.5)
}

pub fn part_mask_expansion(board: &core_rs::Board, path: Option<&str>) -> f64 {
    path.and_then(|p| board.part_soldermask_expansions.get(p))
        .map(|v| v.expansion)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or_else(|| board_mask_expansion(board))
}

/// Solder-mask windows per side: one per pad, grown by the mask expansion.
/// Vias are left tented (covered), which is the usual default.
pub fn build_board_mask(board: &core_rs::Board, pads: &[BoardPad]) -> Vec<RenderMask> {
    ["front", "back"]
        .into_iter()
        .map(|side| {
            let openings = pads
                .iter()
                .filter(|p| p.on_side(side))
                .map(|p| {
                    let expansion = part_mask_expansion(board, p.component_path.as_deref());
                    if p.shape == "right_triangle" || p.angle.abs() > 1e-9 {
                        MaskOpening::Polygon {
                            points: p.land().contour(expansion),
                        }
                    } else if p.round {
                        MaskOpening::Disc {
                            x: p.cx,
                            y: p.cy,
                            r: p.w.max(p.h) / 2.0 + expansion,
                        }
                    } else {
                        MaskOpening::Rect {
                            x: p.cx - p.w / 2.0 - expansion,
                            y: p.cy - p.h / 2.0 - expansion,
                            w: p.w + 2.0 * expansion,
                            h: p.h + 2.0 * expansion,
                        }
                    }
                })
                .collect();
            RenderMask {
                side: side.to_string(),
                openings,
                regions: Vec::new(),
            }
        })
        .collect()
}

pub fn build_project_mask(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[BoardPad],
) -> Vec<RenderMask> {
    use crate::common::board_artwork::{capsule, mask_points, physical_layer};
    let mut mask = build_board_mask(&project.board, pads);
    for g in &project.board.mask_graphics {
        let Some(points) = mask_points(project, library, g) else {
            continue;
        };
        let side = physical_layer(project, g.owner_part_id.as_deref(), &g.side);
        let Some(layer) = mask.iter_mut().find(|m| m.side == side) else {
            continue;
        };
        if g.filled {
            layer.openings.push(MaskOpening::Polygon {
                points: points.clone(),
            });
        }
        if g.width > 0. {
            for pair in points.windows(2) {
                layer.openings.push(MaskOpening::Polygon {
                    points: capsule(pair[0], pair[1], g.width),
                });
            }
        }
    }
    for text in &project.board.texts {
        let layer = physical_layer(project, text.owner_part_id.as_deref(), &text.layer);
        let side = match layer.as_str() {
            "front_mask" => "front",
            "back_mask" => "back",
            _ => continue,
        };
        let target = mask.iter_mut().find(|m| m.side == side).unwrap();
        for stroke in crate::common::board_artwork::text_strokes(project, library, text) {
            for pair in stroke.points.windows(2) {
                target.openings.push(MaskOpening::Polygon {
                    points: capsule(pair[0], pair[1], stroke.width),
                });
            }
        }
    }
    if !project.board.mask_graphics.is_empty()
        || project
            .board
            .texts
            .iter()
            .any(|t| t.layer.ends_with("_mask"))
    {
        for m in &mut mask {
            m.regions = crate::common::board_artwork::mask_union(&m.openings);
        }
    }
    mask
}

/// Silkscreen for the whole board: every placed footprint's F.SilkS / B.SilkS
/// strokes moved into world coordinates. Segments that would land on exposed
/// copper are dropped — silk is never printed over a pad, because it would not
/// take on the solderable surface.
pub fn build_board_silk(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    pads: &[BoardPad],
) -> Vec<RenderSilk> {
    let mut out: Vec<RenderSilk> = Vec::new();
    let effective_policy = project.board.silkscreen_policy.clone().or_else(|| {
        project.design_rules.jlcdfm_assembly_checks.then_some(core_rs::BoardSilkscreenPolicy {
            min_line_width: 1.5,
            mask_clearance: 1.5,
            edge_clearance: 2.0,
        })
    });
    let policy = effective_policy.as_ref();
    let mask = build_project_mask(project, library, pads);
    let outline = crate::common::geometry::board_outline_polygon(&project.board);
    for t in &project.board.traces {
        if let Some(side) = crate::common::board_graphics::silk_side(&t.layer) {
            out.push(RenderSilk {
                side: side.into(),
                part_id: t.id.clone(),
                width: t.width,
                points: vec![[t.x1, t.y1], [t.x2, t.y2]],
            });
        }
    }
    for text in &project.board.texts {
        let layer = crate::common::board_artwork::physical_layer(
            project,
            text.owner_part_id.as_deref(),
            &text.layer,
        );
        let Some(side) = crate::common::board_graphics::silk_side(&layer) else {
            continue;
        };
        let part_id = text
            .owner_part_id
            .as_ref()
            .and_then(|id| project.board.parts.iter().find(|p| &p.id == id))
            .map(|p| {
                p.component_path
                    .as_ref()
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| p.component_id.clone())
            })
            .unwrap_or_else(|| text.id.clone());
        for stroke in crate::common::board_artwork::text_strokes(project, library, text) {
            out.push(RenderSilk {
                side: side.into(),
                part_id: part_id.clone(),
                width: stroke.width,
                points: stroke.points,
            });
        }
    }
    for part in &project.board.parts {
        let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) else {
            continue;
        };
        if geom.silk.is_empty() {
            continue;
        }
        let part_on_back = part.layer == "back" || part.flipped;
        let part_id = part
            .component_path
            .as_ref()
            .map(|p| p.to_string())
            .unwrap_or_else(|| part.component_id.clone());
        for stroke in &geom.silk {
            let width = policy.map_or(stroke.width, |p| stroke.width.max(p.min_line_width));
            // A footprint's F.SilkS lands on the board's back when the part is
            // mounted on the back, and vice versa.
            let side = if part_on_back == (stroke.side == "front") {
                "back"
            } else {
                "front"
            };
            let world: Vec<[f64; 2]> = stroke
                .points
                .iter()
                .map(|p| {
                    let (lx, ly) = transform_footprint_point(
                        geom.width,
                        geom.height,
                        part.rotation,
                        part.flipped,
                        p[0],
                        p[1],
                    );
                    [part.x + lx, part.y + ly]
                })
                .collect();

            // Split the polyline wherever it runs over a pad on that side.
            let clear = |a: [f64; 2], b: [f64; 2]| -> bool {
                if let Some(policy) = policy {
                    return crate::common::board_graphics::mask_gap(&mask, side, a, b, width)
                        >= policy.mask_clearance - 1e-6
                        && crate::common::board_graphics::via_hole_gap(
                            &project.board,
                            a,
                            b,
                            width,
                        ) >= policy.mask_clearance - 1e-6
                        && outline.as_ref().is_none_or(|o| {
                            point_in_polygon(a[0], a[1], o)
                                && point_in_polygon(b[0], b[1], o)
                                && crate::common::geometry::segment_polygon_boundary_distance(
                                    (a[0], a[1]),
                                    (b[0], b[1]),
                                    o,
                                ) - width / 2.0
                                    >= policy.edge_clearance - 1e-6
                        });
                }
                !pads.iter().any(|pad| {
                    pad.on_side(side)
                        && segment_rect_distance(
                            (a[0], a[1]),
                            (b[0], b[1]),
                            pad.cx,
                            pad.cy,
                            pad.w / 2.0 + stroke.width / 2.0,
                            pad.h / 2.0 + stroke.width / 2.0,
                        ) <= 0.0
                })
            };
            // Closed orientation marks must not become misleading fragments.
            // Under an explicit policy retain the complete loop or drop it;
            // a reviewed authored replacement can then restore the marker.
            if policy.is_some()
                && world.len() > 2
                && world.first() == world.last()
                && !world.windows(2).all(|p| clear(p[0], p[1]))
            {
                continue;
            }
            if let Some(policy) = policy {
                for pair in world.windows(2) {
                    let intervals = if clear(pair[0], pair[1]) {
                        vec![[pair[0], pair[1]]]
                    } else if let Some(outline) = &outline {
                        crate::common::board_graphics::clip_library_silk_segment(
                            &project.board,
                            &mask,
                            side,
                            outline,
                            [pair[0], pair[1]],
                            width,
                            crate::common::board_graphics::SilkClearances {
                                mask: policy.mask_clearance,
                                edge: policy.edge_clearance,
                            },
                        )
                    } else {
                        Vec::new()
                    };
                    for ab in intervals {
                        // Retain the existing authoritative clearance predicate
                        // as a final guard; clipping never relaxes saved rules.
                        if clear(ab[0], ab[1]) {
                            out.push(RenderSilk {
                                side: side.into(),
                                part_id: part_id.clone(),
                                width,
                                points: ab.to_vec(),
                            });
                        }
                    }
                }
                continue;
            }
            let mut run: Vec<[f64; 2]> = Vec::new();
            for pair in world.windows(2) {
                if clear(pair[0], pair[1]) {
                    if run.is_empty() {
                        run.push(pair[0]);
                    }
                    run.push(pair[1]);
                } else if run.len() >= 2 {
                    out.push(RenderSilk {
                        side: side.to_string(),
                        part_id: part_id.clone(),
                        width,
                        points: std::mem::take(&mut run),
                    });
                } else {
                    run.clear();
                }
            }
            if run.len() >= 2 {
                out.push(RenderSilk {
                    side: side.to_string(),
                    part_id: part_id.clone(),
                    width,
                    points: run,
                });
            }
        }
    }

    out
}

/// Would this thermal spoke come within the pour's clearance of copper on
/// another net? Fine-pitch parts leave no room on some sides, and KiCad simply
/// omits the spokes that do not fit rather than shorting into a neighbour.
pub fn pad_on_zone_layer(pad: &BoardPad, layer: &str) -> bool {
    match layer {
        "front_copper" => pad.on_side("front"),
        "back_copper" => pad.on_side("back"),
        _ => pad.plated,
    }
}

pub fn spoke_is_clear(
    spoke: &PourSpoke,
    zone: &BoardZone,
    board: &Board,
    pads: &[BoardPad],
    clr: f64,
) -> bool {
    SpokeObstacles::of(zone, board, pads).clear_of(spoke, clr)
}

// Call only for layers reached by the barrel. Keep the legacy fallback
// for incomplete through-hole dimensions.
fn pour_land_diameter(via: &core_rs::BoardVia, layer: &str) -> f64 {
    let diameter = via.diameter_on(layer);
    if diameter > 0.0 { diameter } else { 6.0 }
}

/// The foreign copper that can block a zone's thermal spokes: pads on its
/// layer, tracks on its layer and vias, each of another net. A zone has many
/// spokes; select these once per zone rather than once per spoke.
struct SpokeObstacles<'a> {
    pads: Vec<&'a BoardPad>,
    traces: Vec<(&'a BoardTrace, [f64; 4])>,
    vias: Vec<(&'a core_rs::BoardVia, f64)>,
}

impl<'a> SpokeObstacles<'a> {
    fn of(zone: &BoardZone, board: &'a Board, pads: &'a [BoardPad]) -> Self {
        let foreign = |net: Option<&str>| net != Some(zone.net_name.as_str());
        Self {
            pads: pads
                .iter()
                .filter(|p| pad_on_zone_layer(p, &zone.layer) && foreign(p.net.as_deref()))
                .collect(),
            traces: board
                .traces
                .iter()
                .filter(|t| t.layer == zone.layer && foreign(t.net_name.as_deref()))
                .map(|t| (t, points_box(&[[t.x1, t.y1], [t.x2, t.y2]])))
                .collect(),
            vias: board
                .vias
                .iter()
                .filter(|via| via.connects_layer(&zone.layer) && foreign(via.net_name.as_deref()))
                .map(|via| (via, pour_land_diameter(via, &zone.layer)))
                .collect(),
        }
    }

    fn clear_of(&self, spoke: &PourSpoke, clr: f64) -> bool {
        let (sx, sy) = (spoke.x + spoke.w / 2.0, spoke.y + spoke.h / 2.0);
        let (shw, shh) = (spoke.w / 2.0, spoke.h / 2.0);

        for pad in &self.pads {
            // Rectangle overlap with the pad grown by the clearance.
            let gap_x = (sx - pad.cx).abs() - (shw + pad.w / 2.0 + clr);
            let gap_y = (sy - pad.cy).abs() - (shh + pad.h / 2.0 + clr);
            if gap_x < 0.0 && gap_y < 0.0 {
                return false;
            }
        }
        // A track whose bounds are well clear of the bar's cannot block it.
        let bar = if shw >= 0.0 && shh >= 0.0 {
            points_box(&[[sx - shw, sy - shh], [sx + shw, sy + shh]])
        } else {
            points_box(&[])
        };
        for (trace, track) in &self.traces {
            if beyond_reach(box_gap(bar, *track) - trace.width / 2.0, clr) {
                continue;
            }
            let d =
                segment_rect_distance((trace.x1, trace.y1), (trace.x2, trace.y2), sx, sy, shw, shh);
            if d < trace.width / 2.0 + clr {
                return false;
            }
        }
        for &(via, diameter) in &self.vias {
            let dx = ((via.x - sx).abs() - shw).max(0.0);
            let dy = ((via.y - sy).abs() - shh).max(0.0);
            if dx.hypot(dy) < diameter / 2.0 + clr {
                return false;
            }
        }
        true
    }
}

fn polygon_distance_to_point(polygon: &[[f64; 2]], point: [f64; 2]) -> f64 {
    if point_in_polygon(point[0], point[1], polygon) {
        return 0.0;
    }
    polygon
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = polygon[(index + 1) % polygon.len()];
            crate::common::geometry::point_segment_distance(
                point[0], point[1], start[0], start[1], end[0], end[1],
            )
        })
        .fold(f64::INFINITY, f64::min)
}

fn polygon_distance(a: &[[f64; 2]], b: &[[f64; 2]]) -> f64 {
    if a.iter()
        .any(|point| point_in_polygon(point[0], point[1], b))
        || b.iter()
            .any(|point| point_in_polygon(point[0], point[1], a))
    {
        return 0.0;
    }
    a.iter()
        .enumerate()
        .flat_map(|(a_index, a_start)| {
            let a_end = a[(a_index + 1) % a.len()];
            b.iter().enumerate().map(move |(b_index, b_start)| {
                let b_end = b[(b_index + 1) % b.len()];
                segment_segment_distance(
                    (a_start[0], a_start[1]),
                    (a_end[0], a_end[1]),
                    (b_start[0], b_start[1]),
                    (b_end[0], b_end[1]),
                )
            })
        })
        .fold(f64::INFINITY, f64::min)
}

/// Bounds of a point set, or the whole plane when any coordinate is not
/// finite, so a bounds test can never stand in for a measurement there.
fn points_box(points: &[[f64; 2]]) -> [f64; 4] {
    if points.is_empty() || points.iter().flatten().any(|v| !v.is_finite()) {
        return [
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::INFINITY,
        ];
    }
    points.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        },
    )
}

/// `polygon_distance(a, b) > limit`. Bounds far enough apart prove it
/// without measuring: the distance is never less than their gap.
fn polygon_farther_than(a: &[[f64; 2]], a_box: [f64; 4], b: &[[f64; 2]], limit: f64) -> bool {
    beyond_reach(box_gap(a_box, points_box(b)), limit) || polygon_distance(a, b) > limit
}

/// `polygon_distance_to_point(polygon, point) > limit`, likewise.
fn point_farther_than(
    polygon: &[[f64; 2]],
    polygon_box: [f64; 4],
    point: [f64; 2],
    limit: f64,
) -> bool {
    beyond_reach(box_gap(polygon_box, points_box(&[point])), limit)
        || polygon_distance_to_point(polygon, point) > limit
}

fn rect_polygon(cx: f64, cy: f64, w: f64, h: f64) -> [[f64; 2]; 4] {
    let (hw, hh) = (w / 2.0, h / 2.0);
    [
        [cx - hw, cy - hh],
        [cx + hw, cy - hh],
        [cx + hw, cy + hh],
        [cx - hw, cy + hh],
    ]
}

/// Build the authoritative pour geometry (fill + clearance knock-outs + thermal
/// spokes) using the same rules as the SVG render and the Gerber export.
pub fn build_board_render_model(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> RenderModelResponse {
    build_render_model(project, library, false)
}

/// The editor's view of the board. A native zone with a saved fill is drawn
/// as last flooded, flagged `fill_stale` once its inputs change, the way KiCad
/// leaves a zone alone until it is refilled. Checks and fabrication output use
/// `build_board_render_model`, which always floods afresh.
pub fn build_board_display_model(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> RenderModelResponse {
    build_render_model(project, library, true)
}

fn build_render_model(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    saved_fills: bool,
) -> RenderModelResponse {
    let physical = crate::common::copper_graphics::physical_board(project, library);
    let board = physical.as_ref();
    let pads = resolve_board_pads(project, library);
    let silk = build_board_silk(project, library, &pads);
    let mask = build_project_mask(project, library, &pads);
    let outline = board_outline_polygon(board).unwrap_or_default();
    let pours = render_pours(project, board, &pads, &outline, saved_fills, None);
    RenderModelResponse {
        outline_path: project
            .board
            .outline
            .as_ref()
            .and_then(|o| o.svg_path().ok()),
        part_transforms: resolved_part_transforms(project, library),
        copper_graphics: crate::common::copper_graphics::resolved(project, library)
            .into_iter()
            .map(|trace| {
                let part_id = project
                    .board
                    .copper_graphics
                    .iter()
                    .find(|g| g.id == trace.id)
                    .unwrap()
                    .owner_part_id
                    .clone();
                RenderCopperGraphic { trace, part_id }
            })
            .collect(),
        pours,
        silk,
        mask,
        outline,
        pour_entries: Vec::new(),
    }
}

/// The pours `build_board_render_model` returns, without the silk, mask and
/// part transforms it also builds. Copper checks need only these, once per
/// trial board, so they must not pay for the artwork.
pub fn build_board_pours(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<RenderPour> {
    build_board_pours_with_fill_validity(project, library, None)
}

/// `build_board_pours` for a caller that already knows whether the imported
/// KiCad fills are valid for `project` (the answer `imported_zones::valid`
/// would give). Hashing the whole board to find out dominates a trial clone.
pub fn build_board_pours_with_fill_validity(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    known_fill_validity: Option<bool>,
) -> Vec<RenderPour> {
    let linear = project.linear_copper();
    let project = linear.as_ref();
    let physical = crate::common::copper_graphics::physical_board(project, library);
    let board = physical.as_ref();
    let pads = resolve_board_pads(project, library);
    let outline = board_outline_polygon(board).unwrap_or_default();
    render_pours(project, board, &pads, &outline, false, known_fill_validity)
}

fn render_pours(
    project: &Project,
    board: &core_rs::Board,
    pads: &[BoardPad],
    outline: &[[f64; 2]],
    saved_fills: bool,
    known_fill_validity: Option<bool>,
) -> Vec<RenderPour> {
    let fill_fingerprints = (saved_fills && !project.board.zone_fills.is_empty())
        .then(|| crate::common::imported_zones::native_zone_fill_fingerprints(project));
    let mut pours: Vec<RenderPour> = Vec::new();
    let imported_valid = board.imported_zone_fills.is_some()
        && known_fill_validity.unwrap_or_else(|| crate::common::imported_zones::valid(project));

    for zone in &board.zones {
        if let Some(source) = board
            .imported_zone_fills
            .as_ref()
            .and_then(|s| s.zones.iter().find(|s| s.zone_id == zone.id))
        {
            pours.push(RenderPour {
                regions: Some(if imported_valid {
                    source.regions.clone()
                } else {
                    vec![]
                }),
                fill_stale: !imported_valid,
                id: zone.id.clone(),
                net: zone.net_name.clone(),
                layer: zone.layer.clone(),
                outline: zone.outline.clone(),
                edge_clearance: 0.0,
                knockouts: vec![],
                spokes: vec![],
            });
            continue;
        }
        if let Some(fingerprints) = &fill_fingerprints {
            let saved = project
                .board
                .zone_fills
                .iter()
                .find(|fill| fill.zone_id == zone.id)
                .and_then(|fill| {
                    serde_json::from_value::<RenderPour>(fill.geometry.clone())
                        .ok()
                        .map(|pour| (fill, pour))
                });
            if let Some((fill, mut pour)) = saved {
                pour.fill_stale = fingerprints.get(&zone.id) != Some(&fill.fingerprint);
                pour.net = zone.net_name.clone();
                pour.layer = zone.layer.clone();
                pours.push(pour);
                continue;
            }
        }
        let clr = zone.clearance;
        let zone_box = points_box(&zone.outline);
        let mut knockouts: Vec<PourKnockout> = Vec::new();
        let edge_clearance = if zone.edge_clearance > 0.0 {
            zone.edge_clearance
        } else {
            zone.clearance
        };
        // Copper-to-board-edge clearance belongs to the physical outline,
        // not every authored zone boundary. Insetting each zone separately
        // cuts artificial slots between adjoining same-net pour regions.
        // Put the real edge strips into the shared knock-outs so the editor,
        // SVG and Gerber consumers all use exactly the same geometry.
        if outline.len() >= 3 && edge_clearance > 0.0 {
            for (a, b) in outline
                .iter()
                .zip(outline.iter().cycle().skip(1))
                .take(outline.len())
            {
                if !polygon_farther_than(&zone.outline, zone_box, &[*a, *b], edge_clearance) {
                    knockouts.push(PourKnockout::Track {
                        x1: a[0],
                        y1: a[1],
                        x2: b[0],
                        y2: b[1],
                        width: 2.0 * edge_clearance,
                    });
                }
            }
        }

        // Foreign tracks on this layer.
        for t in board.traces.iter().filter(|t| {
            t.layer == zone.layer && t.net_name.as_deref() != Some(zone.net_name.as_str())
        }) {
            let track = [[t.x1, t.y1], [t.x2, t.y2]];
            if polygon_farther_than(&zone.outline, zone_box, &track, t.width / 2.0 + clr) {
                continue;
            }
            knockouts.push(PourKnockout::Track {
                x1: t.x1,
                y1: t.y1,
                x2: t.x2,
                y2: t.y2,
                width: t.width + 2.0 * clr,
            });
        }
        // Foreign pads on this side. Round pads get a round clearance so the
        // plane keeps the pad's actual shape.
        for p in pads.iter().filter(|p| {
            pad_on_zone_layer(p, &zone.layer) && p.net.as_deref() != Some(zone.net_name.as_str())
        }) {
            let within_zone = if p.round {
                !point_farther_than(
                    &zone.outline,
                    zone_box,
                    [p.cx, p.cy],
                    p.w.max(p.h) / 2.0 + clr,
                )
            } else {
                !polygon_farther_than(
                    &zone.outline,
                    zone_box,
                    &rect_polygon(p.cx, p.cy, p.w, p.h),
                    clr,
                )
            };
            if !within_zone {
                continue;
            }
            if p.round {
                knockouts.push(PourKnockout::Disc {
                    x: p.cx,
                    y: p.cy,
                    r: p.w.max(p.h) / 2.0 + clr,
                });
            } else {
                knockouts.push(PourKnockout::Rect {
                    x: p.cx - p.w / 2.0 - clr,
                    y: p.cy - p.h / 2.0 - clr,
                    w: p.w + 2.0 * clr,
                    h: p.h + 2.0 * clr,
                });
            }
        }
        // Blind and buried barrels only cut the planes they traverse.
        for v in board
            .vias
            .iter()
            .filter(|v| v.connects_layer(&zone.layer) && v.net_name.as_deref() != Some(zone.net_name.as_str()))
        {
            let d = pour_land_diameter(v, &zone.layer);
            if point_farther_than(&zone.outline, zone_box, [v.x, v.y], d / 2.0 + clr) {
                continue;
            }
            knockouts.push(PourKnockout::Disc {
                x: v.x,
                y: v.y,
                r: d / 2.0 + clr,
            });
        }

        // Thermal relief: clear a ring around same-net pads/vias, bridge with
        // two crossing spoke bars.
        let mut spokes: Vec<PourSpoke> = Vec::new();
        let mut obstacles: Option<SpokeObstacles> = None;
        if zone.thermal_relief || board.thermal_relief_parts.contains_key(&zone.id) {
            let sw = if zone.spoke_width > 0.0 {
                zone.spoke_width
            } else {
                2.5
            };
            // (x, y, w, h, round) — vias are always round, pads follow their shape.
            let mut items: Vec<(f64, f64, f64, f64, bool)> = pads
                .iter()
                .filter(|p| {
                    pad_on_zone_layer(p, &zone.layer)
                        && p.net.as_deref() == Some(zone.net_name.as_str())
                        && (zone.thermal_relief || board.has_part_relief(&zone.id, p.component_path.as_deref()))
                })
                .map(|p| (p.cx, p.cy, p.w, p.h, p.round))
                .collect();
            for v in board
                .vias
                .iter()
                .filter(|v| zone.thermal_relief && v.connects_layer(&zone.layer) && v.net_name.as_deref() == Some(zone.net_name.as_str()))
            {
                let d = pour_land_diameter(v, &zone.layer);
                items.push((v.x, v.y, d, d, true));
            }
            for (cx, cy, w, h, round) in items {
                let within_zone = if round {
                    !point_farther_than(&zone.outline, zone_box, [cx, cy], w.max(h) / 2.0 + clr)
                } else {
                    !polygon_farther_than(&zone.outline, zone_box, &rect_polygon(cx, cy, w, h), clr)
                };
                if !within_zone {
                    continue;
                }
                // Clear an annulus (round) or a ring (rectangular) around the
                // connection, then bridge it with two crossing spokes.
                if round {
                    knockouts.push(PourKnockout::Disc {
                        x: cx,
                        y: cy,
                        r: w.max(h) / 2.0 + clr,
                    });
                } else {
                    knockouts.push(PourKnockout::Rect {
                        x: cx - w / 2.0 - clr,
                        y: cy - h / 2.0 - clr,
                        w: w + 2.0 * clr,
                        h: h + 2.0 * clr,
                    });
                }
                let span_x = if round { w.max(h) } else { w };
                let span_y = if round { w.max(h) } else { h };
                // Four short bridges across the thermal gap — one off each side —
                // rather than bars spanning the whole pad, which on fine-pitch
                // parts reached into the neighbouring pins.
                let bite = 0.5; // overlap into the pad and into the plane
                let bridge = clr + 2.0 * bite;
                let candidates = [
                    // right, left, bottom, top
                    PourSpoke {
                        x: cx + span_x / 2.0 - bite,
                        y: cy - sw / 2.0,
                        w: bridge,
                        h: sw,
                    },
                    PourSpoke {
                        x: cx - span_x / 2.0 - clr - bite,
                        y: cy - sw / 2.0,
                        w: bridge,
                        h: sw,
                    },
                    PourSpoke {
                        x: cx - sw / 2.0,
                        y: cy + span_y / 2.0 - bite,
                        w: sw,
                        h: bridge,
                    },
                    PourSpoke {
                        x: cx - sw / 2.0,
                        y: cy - span_y / 2.0 - clr - bite,
                        w: sw,
                        h: bridge,
                    },
                ];
                for spoke in candidates {
                    let obstacles =
                        obstacles.get_or_insert_with(|| SpokeObstacles::of(zone, board, pads));
                    if obstacles.clear_of(&spoke, clr) {
                        spokes.push(spoke);
                    }
                }
            }
        }

        pours.push(RenderPour {
            regions: None,
            fill_stale: false,
            id: zone.id.clone(),
            net: zone.net_name.clone(),
            layer: zone.layer.clone(),
            outline: zone.outline.clone(),
            // Retain the historical fallback for a sketch with no outline.
            // With a real board, the edge clearance is already in knockouts.
            edge_clearance: if outline.len() >= 3 {
                0.0
            } else {
                edge_clearance
            },
            knockouts,
            spokes,
        });
    }
    pours
}

// ─── P5: SVG board render ───

#[derive(Debug, Serialize)]
pub struct BoardRenderResponse {
    pub svg: String,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BoardRenderOptions {
    pub show_ratsnest: bool,
    pub show_courtyards: bool,
    pub exclude_power_ratsnest: bool,
}

pub fn render_board_svg(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> BoardRenderResponse {
    render_board_svg_with_options(project, library, BoardRenderOptions::default())
}

pub fn render_board_svg_with_options(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    options: BoardRenderOptions,
) -> BoardRenderResponse {
    let physical = crate::common::copper_graphics::physical_board(project, library);
    let board = physical.as_ref();
    let pads = resolve_board_pads(project, library);

    let mut bounds = GerberBounds::default();
    if let Some(outline) = &board.outline {
        for p in outline.polygon().unwrap_or_default() {
            bounds.add(p[0], p[1]);
        }
    }
    for t in &board.traces {
        bounds.add(t.x1, t.y1);
        bounds.add(t.x2, t.y2);
    }
    for p in &pads {
        let b = p.bounds();
        bounds.add(b[0], b[1]);
        bounds.add(b[2], b[3]);
    }
    for v in &board.vias {
        bounds.add(v.x, v.y);
    }
    if !bounds.seen {
        bounds.add(0.0, 0.0);
        bounds.add(100.0, 100.0);
    }
    let margin = 20.0;
    let (min_x, min_y) = (bounds.min_x - margin, bounds.min_y - margin);
    let width = (bounds.max_x - bounds.min_x) + 2.0 * margin;
    let height = (bounds.max_y - bounds.min_y) + 2.0 * margin;

    let mut svg = String::new();
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\">\n",
        min_x, min_y, width, height, width, height
    ));
    svg.push_str(
        "<rect x=\"-100000\" y=\"-100000\" width=\"200000\" height=\"200000\" fill=\"#0b0f14\"/>\n",
    );

    // Copper pours: render the shared render-model geometry so the SVG matches
    // the editor and the Gerber output exactly (single source of truth).
    let bg = "#0b0f14";
    let render_model = build_board_render_model(project, library);
    for (pour_index, pour) in render_model.pours.iter().enumerate() {
        if let Some(regions) = &pour.regions {
            let path = regions
                .iter()
                .flat_map(|s| std::iter::once(&s.outline).chain(s.holes.iter()))
                .filter(|ring| ring.len() >= 3)
                .map(|ring| {
                    format!(
                        "M{}Z",
                        ring.iter()
                            .map(|p| format!("{},{}", p[0], p[1]))
                            .collect::<Vec<_>>()
                            .join("L")
                    )
                })
                .collect::<String>();
            let fill = match pour.layer.as_str() {
                "front_copper" => "#d1493f",
                "back_copper" => "#3f7fd1",
                _ => "#b07dd8",
            };
            svg.push_str(&format!("<path d=\"{path}\" fill=\"{fill}\" fill-opacity=\"0.45\" fill-rule=\"evenodd\"/>\n"));
            continue;
        }
        // Same copper colour as the tracks — a plane is copper too; the
        // clearance gaps are what separate them visually.
        let fill = if pour.layer == "back_copper" {
            "#3f7fd1"
        } else {
            "#d1493f"
        };
        let pts: String = pour
            .outline
            .iter()
            .map(|p| format!("{:.2},{:.2}", p[0], p[1]))
            .collect::<Vec<_>>()
            .join(" ");
        svg.push_str(&format!(
            "<polygon points=\"{}\" fill=\"{}\" fill-opacity=\"0.45\"/>\n",
            pts, fill
        ));
        // Knock-outs only clear this pour: clip them to its outline, or they
        // would paint over a neighbouring pour (the Gerber export clips too).
        svg.push_str(&format!(
            "<clipPath id=\"pour-clip-{}\"><polygon points=\"{}\"/></clipPath>\n<g clip-path=\"url(#pour-clip-{})\">\n",
            pour_index, pts, pour_index
        ));
        if pour.edge_clearance > 0.0 {
            svg.push_str(&format!(
                "<polygon points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\"/>\n",
                pts,
                bg,
                2.0 * pour.edge_clearance
            ));
        }
        for k in &pour.knockouts {
            match k {
                PourKnockout::Track { x1, y1, x2, y2, width } => svg.push_str(&format!(
                    "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\"/>\n",
                    x1, y1, x2, y2, bg, width
                )),
                PourKnockout::Rect { x, y, w, h } => svg.push_str(&format!(
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\"/>\n",
                    x, y, w, h, bg
                )),
                PourKnockout::Disc { x, y, r } => svg.push_str(&format!(
                    "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{:.2}\" fill=\"{}\"/>\n",
                    x, y, r, bg
                )),
            }
        }
        svg.push_str("</g>\n");
        for s in &pour.spokes {
            svg.push_str(&format!(
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" fill-opacity=\"0.9\"/>\n",
                s.x, s.y, s.w, s.h, fill
            ));
        }
    }
    // Compositing mask windows is a union: overlapping openings never cancel.
    if let Some(front_mask) = render_model.mask.iter().find(|m| m.side == "front") {
        let points = render_model
            .outline
            .iter()
            .map(|p| format!("{:.4},{:.4}", p[0], p[1]))
            .collect::<Vec<_>>()
            .join(" ");
        if !points.is_empty() {
            svg.push_str(&format!("<defs><mask id=\"board-mask\" maskUnits=\"userSpaceOnUse\" x=\"{min_x}\" y=\"{min_y}\" width=\"{width}\" height=\"{height}\"><polygon points=\"{points}\" fill=\"white\"/>"));
            for opening in &front_mask.openings {
                match opening {
                    MaskOpening::Rect { x, y, w, h } => svg.push_str(&format!(
                        "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"black\"/>"
                    )),
                    MaskOpening::Disc { x, y, r } => svg.push_str(&format!(
                        "<circle cx=\"{x}\" cy=\"{y}\" r=\"{r}\" fill=\"black\"/>"
                    )),
                    MaskOpening::Polygon { points } => svg.push_str(&format!(
                        "<polygon points=\"{}\" fill=\"black\"/>",
                        points
                            .iter()
                            .map(|p| format!("{},{}", p[0], p[1]))
                            .collect::<Vec<_>>()
                            .join(" ")
                    )),
                }
            }
            svg.push_str(&format!("</mask></defs><polygon points=\"{points}\" fill=\"#1f6b3a\" fill-opacity=\"0.62\" mask=\"url(#board-mask)\"/>\n"));
        }
    }

    // Board outline (edge cuts) — yellow.
    for t in board.traces.iter().filter(|t| t.layer == "board_outline") {
        svg.push_str(&format!(
            "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#e0c000\" stroke-width=\"1.5\"/>\n",
            t.x1, t.y1, t.x2, t.y2
        ));
    }
    // Pads — light gray.
    for p in &pads {
        let color = if p.side == "back" {
            "#8899aa"
        } else {
            "#c9a227"
        };
        if p.shape == "right_triangle" || p.angle.abs() > 1e-9 {
            let points = p
                .land()
                .contour(0.)
                .iter()
                .map(|p| format!("{},{}", p[0], p[1]))
                .collect::<Vec<_>>()
                .join(" ");
            svg.push_str(&format!(
                "<polygon points=\"{points}\" fill=\"{color}\"/>\n"
            ));
            continue;
        }
        svg.push_str(&format!(
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"1\" fill=\"{}\"/>\n",
            p.cx - p.w / 2.0,
            p.cy - p.h / 2.0,
            p.w,
            p.h,
            color
        ));
    }
    // Copper tracks — front red, back blue, inner layers purple.
    for t in &board.traces {
        let color = match t.layer.as_str() {
            "front_copper" => "#d1493f",
            "back_copper" => "#3f7fd1",
            layer if layer.starts_with("in") && layer.ends_with("_copper") => "#b07dd8",
            _ => continue,
        };
        if let Some([x, y]) = t.arc_center() {
            let radius = (t.x1 - x).hypot(t.y1 - y);
            svg.push_str(&format!(
                r#"<path d="M{} {} A{radius} {radius} 0 {} {} {} {}" stroke="{color}" stroke-width="{}" fill="none" stroke-linecap="round" opacity="0.85"/>"#,
                t.x1, t.y1, u8::from(t.bulge.abs() > 1.), u8::from(t.bulge > 0.), t.x2, t.y2, t.width.max(1.)
            ));
            continue;
        }
        svg.push_str(&format!(
            "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" opacity=\"0.85\"/>\n",
            t.x1, t.y1, t.x2, t.y2, color, t.width.max(1.0)
        ));
    }
    // Vias — green.
    for v in &board.vias {
        let d = if v.diameter > 0.0 { v.diameter } else { 6.0 };
        svg.push_str(&format!(
            "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{:.2}\" fill=\"#39b54a\"/>\n",
            v.x,
            v.y,
            d / 2.0
        ));
    }
    // Silkscreen — white, printed over the copper.
    for stroke in &render_model.silk {
        let pts: String = stroke
            .points
            .iter()
            .map(|p| format!("{:.2},{:.2}", p[0], p[1]))
            .collect::<Vec<_>>()
            .join(" ");
        let color = if stroke.side == "back" {
            "#9aa3ad"
        } else {
            "#f0f4f8"
        };
        svg.push_str(&format!(
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n",
            pts, color, stroke.width
        ));
    }
    if let Some(path) = board.outline.as_ref().and_then(|o| o.svg_path().ok()) {
        svg.push_str(&format!(
            "<path d=\"{path}\" fill=\"none\" stroke=\"#e2e8f0\" stroke-width=\"1.5\"/>\n"
        ));
    }
    if options.show_courtyards {
        for part in &board.parts {
            let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) else {
                continue;
            };
            let corners = resolved_courtyard_corners(part, &geom);
            let pts: String = corners
                .iter()
                .map(|&(x, y)| format!("{:.2},{:.2}", x, y))
                .collect::<Vec<_>>()
                .join(" ");
            let color = if part.layer == "back" || part.flipped {
                "#a78bfa"
            } else {
                "#38bdf8"
            };
            svg.push_str(&format!(
                "<polygon class=\"courtyard\" points=\"{pts}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"0.6\" stroke-dasharray=\"2.5,1.5\" opacity=\"0.75\"/>\n"
            ));
        }
    }
    if options.show_ratsnest {
        let conn = crate::common::connectivity::board_connectivity(project, library);
        for open in &conn.open_connections {
            let is_gnd = crate::board::placement::net_is_gnd(&open.net_name);
            let is_power = crate::board::placement_analysis::net_is_power(&open.net_name);
            if options.exclude_power_ratsnest && (is_gnd || is_power) {
                continue;
            }
            let color = if is_gnd {
                "#94a3b8"
            } else if is_power {
                "#f59e0b"
            } else {
                "#22d3ee"
            };
            svg.push_str(&format!(
                "<line class=\"ratsnest\" x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{color}\" stroke-width=\"0.7\" stroke-dasharray=\"2,2\" opacity=\"0.75\"/>\n",
                open.from_x, open.from_y, open.to_x, open.to_y
            ));
        }
    }
    // Refdes labels: anchor at the rotated world courtyard rather than unrotated part.x/y.
    for part in &board.parts {
        if board
            .texts
            .iter()
            .any(|text| text.owner_part_id.as_deref() == Some(&part.id) && text.role == "reference")
        {
            continue;
        }
        let (lx, ly) = part_world_bbox(part, library)
            .map(|(x0, y0, x1, _)| ((x0 + x1) / 2.0, y0 - 2.0))
            .unwrap_or((part.x, part.y - 2.0));
        let refdes = part
            .refdes
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        svg.push_str(&format!(
            "<text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" fill=\"#e6edf3\" font-size=\"8\" font-family=\"monospace\">{}</text>\n",
            lx,
            ly,
            refdes
        ));
    }
    svg.push_str("</svg>\n");

    BoardRenderResponse { svg, width, height }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::{FootprintBody, FootprintModel, FootprintPad};
    use core_rs::{BoardPart, Component, Net};

    #[test]
    fn render_board_places_rotated_refdes_at_world_bbox_and_renders_overlays() {
        let fp = ComponentFootprint {
            id: "hdr".into(),
            footprint_ref: Some("HDR".into()),
            footprint_model: Some(FootprintModel {
                width: 40.0,
                height: 20.0,
                body: FootprintBody {
                    x: 2.0,
                    y: 2.0,
                    width: 36.0,
                    height: 16.0,
                    round: None,
                },
                pads: vec![FootprintPad {
                    pin: "1".into(),
                    x: 5.0,
                    y: 7.0,
                    width: 6.0,
                    height: 6.0,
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
                }],
                silk: Vec::new(),
            }),
            ..Default::default()
        };
        let lib = HashMap::from([("HDR".into(), fp)]);
        let mut p = Project::new("render-opts");
        p.schematic.components = vec![
            Component { id: "j1".into(), refdes: "J1".into(), value: "HDR".into(), footprint_ref: Some("HDR".into()), symbol_ref: None },
            Component { id: "j2".into(), refdes: "J2".into(), value: "HDR".into(), footprint_ref: Some("HDR".into()), symbol_ref: None },
        ];
        p.schematic.nets = vec![
            Net { name: "SIG".into(), pins: vec!["j1:1".into(), "j2:1".into()] },
            Net { name: "+3V3".into(), pins: vec!["j1:1".into(), "j2:1".into()] },
        ];
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board.parts = vec![
            BoardPart {
                id: "p1".into(),
                component_id: "j1".into(),
                component_path: None,
                source_key: None,
                refdes: "J1".into(),
                footprint_ref: "HDR".into(),
                x: 100.0,
                y: 300.0,
                layer: "front".into(),
                rotation: 90.0,
                flipped: false,
                lock: None,
            },
            BoardPart {
                id: "p2".into(),
                component_id: "j2".into(),
                component_path: None,
                source_key: None,
                refdes: "J2".into(),
                footprint_ref: "HDR".into(),
                x: 200.0,
                y: 300.0,
                layer: "front".into(),
                rotation: 0.0,
                flipped: false,
                lock: None,
            },
        ];

        let svg_with_all = render_board_svg_with_options(
            &p,
            &lib,
            BoardRenderOptions {
                show_courtyards: true,
                show_ratsnest: true,
                exclude_power_ratsnest: false,
            },
        )
        .svg;
        assert!(svg_with_all.contains("class=\"courtyard\""));
        assert!(svg_with_all.contains("class=\"ratsnest\""));
        // Rotated J1 world bbox is x=[112, 128], y=[292, 328] -> text x="120.00" y="290.00"
        assert!(svg_with_all.contains("x=\"120.00\" y=\"290.00\""));

        // Excluding power ratsnest suppresses +3V3 if SIG wasn't connected? Test with SIG-only removed:
        p.schematic.nets = vec![Net { name: "+3V3".into(), pins: vec!["j1:1".into(), "j2:1".into()] }];
        p.schematic.synchronize_top_module_from_legacy_view();
        let svg_no_pwr = render_board_svg_with_options(
            &p,
            &lib,
            BoardRenderOptions {
                show_courtyards: false,
                show_ratsnest: true,
                exclude_power_ratsnest: true,
            },
        )
        .svg;
        assert!(!svg_no_pwr.contains("class=\"courtyard\""));
        assert!(!svg_no_pwr.contains("class=\"ratsnest\""));
    }
}
