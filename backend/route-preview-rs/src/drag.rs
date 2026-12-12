//! Existing connected-trace drag planner, extracted from the native API.
//! Candidates are advisory in WASM; native preview/apply owns validation and IDs.
use crate::geometry::{point_in_polygon, segment_rect_distance, segment_segment_distance};
use crate::interactive::Point as InteractiveRoutePoint;
use crate::layers::{copper_layers, layer_index};
use crate::Segment as InteractiveRouteSegment;
use crate::{CopperShape, OwnCopper, Scene};
use core_rs::{
    BoardDiffPairConstraint, BoardTrace, BoardVia, ChangeSetOperation, DesignRulesConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
mod retrace;
use retrace::trim_middle_retrace;

const SEARCH_LIMIT: &str = "browser drag search limit exceeded";
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub net_name: String,
    pub layer: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    pub traces: Vec<BoardTrace>,
    pub vias: Vec<BoardVia>,
    pub zones: Vec<Zone>,
    pub layer_count: usize,
    pub diff_pair_constraints: Vec<BoardDiffPairConstraint>,
    pub outline: Option<Vec<[f64; 2]>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub board: Board,
    pub design_rules: DesignRulesConfig,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardPad {
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub net: Option<String>,
    pub side: String,
    pub plated: bool,
    pub bounds: [f64; 4],
    pub land: crate::land::Land,
}
impl BoardPad {
    fn bounds(&self) -> [f64; 4] {
        self.bounds
    }
    fn land(&self) -> crate::land::Land {
        self.land
    }
}
fn pad_supports_layer(p: &BoardPad, layer: &str) -> bool {
    crate::endpoints::supports_layer(&p.side, p.plated, layer)
}
fn board_outline_polygon(b: &Board) -> Option<Vec<[f64; 2]>> {
    b.outline.clone()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DragRouteRequest {
    pub traces: Vec<BoardTrace>,
    pub picked_id: String,
    pub grab_x: f64,
    pub grab_y: f64,
    pub cursor_x: f64,
    pub cursor_y: f64,
    #[serde(default)]
    pub drag_endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub traces: Vec<BoardTrace>,
    pub removed_trace_ids: Vec<String>,
    pub quick_legs: usize,
    #[serde(skip)]
    pub operations: Vec<ChangeSetOperation>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preview {
    pub traces: Vec<BoardTrace>,
    pub removed_trace_ids: Vec<String>,
    pub quick_legs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub engine_build: String,
    pub project: Project,
    pub pads: Vec<BoardPad>,
    pub request: DragRouteRequest,
}
impl Snapshot {
    pub fn preview(&self, x: f64, y: f64) -> Option<Preview> {
        if self.engine_build != crate::ENGINE_BUILD || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let mut request = self.request.clone();
        request.cursor_x = x;
        request.cursor_y = y;
        match compute(&self.project, &self.pads, &request, Some(500_000)) {
            Ok(c) => Some(Preview {
                traces: c.traces,
                removed_trace_ids: c.removed_trace_ids,
                quick_legs: c.quick_legs,
                error: None,
            }),
            Err(e) if e == SEARCH_LIMIT => None,
            Err(e) => Some(Preview {
                traces: vec![],
                removed_trace_ids: vec![],
                quick_legs: 0,
                error: Some(e),
            }),
        }
    }
}
struct ResolvedInteractiveRoute {
    net_name: String,
    layer: String,
    width: f64,
    start: InteractiveRoutePoint,
    end: InteractiveRoutePoint,
    endpoint_pad_centres: Vec<(f64, f64)>,
}
struct CopperKeepouts {
    shapes: Vec<(CopperShape, f64)>,
}
impl CopperKeepouts {
    fn collect(
        project: &Project,
        pads: &[BoardPad],
        r: &ResolvedInteractiveRoute,
        li: usize,
        layers: usize,
    ) -> Self {
        Self {
            shapes: crate::copper::collect(
                pads.iter().map(|p| crate::copper::PadCopper {
                    land: p.land(),
                    cx: p.cx,
                    cy: p.cy,
                    w: p.w,
                    h: p.h,
                    side: &p.side,
                    plated: p.plated,
                    net: p.net.as_deref(),
                }),
                &project.board.traces,
                &project.board.vias,
                &project.board.diff_pair_constraints,
                &project.design_rules,
                &r.net_name,
                &r.layer,
                r.width,
                &r.endpoint_pad_centres,
                li,
                layers,
            ),
        }
    }
    fn segment_is_clear(&self, p: (f64, f64), q: (f64, f64)) -> bool {
        self.shapes
            .iter()
            .all(|(s, g)| s.distance_to_segment(p, q) >= g - 1e-6)
    }
}
fn scene(project: &Project, pads: &[BoardPad], r: &ResolvedInteractiveRoute) -> Scene {
    let layers = project.board.layer_count.clamp(2, 20);
    Scene {
        keepouts: CopperKeepouts::collect(project, pads, r, layer_index(&r.layer, layers), layers)
            .shapes,
        outline: project.board.outline.clone(),
        edge: r.width / 2.0 + project.design_rules.min_edge_clearance,
        own_copper: project
            .board
            .traces
            .iter()
            .filter(|t| t.layer == r.layer && t.net_name.as_deref() == Some(r.net_name.as_str()))
            .map(|t| OwnCopper {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                radius: (t.width + r.width) / 2.0,
            })
            .collect(),
    }
}
const SHORT_SEGMENT: f64 = 3.0;

/// True when `pt` lies inside same-net pad or via copper on `layer`
/// (matching `dfm_geometry::inside_terminal_copper`).
fn point_inside_terminal_copper(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    layer: &str,
    pt: (f64, f64),
) -> bool {
    pads.iter().any(|p| {
        p.net.as_deref() == Some(net)
            && pad_supports_layer(p, layer)
            && p.land().point_sdf(pt.0, pt.1) <= 1e-6
    }) || project.board.vias.iter().any(|v| {
        v.net_name.as_deref() == Some(net)
            && (v.x - pt.0).hypot(v.y - pt.1) <= v.diameter / 2.0 + 1e-6
    })
}

/// True when the whole centreline `[a, b]` lies inside same-net pad or via copper.
fn segment_inside_terminal_copper(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    layer: &str,
    a: (f64, f64),
    b: (f64, f64),
) -> bool {
    (0..=8).all(|k| {
        let s = k as f64 / 8.0;
        point_inside_terminal_copper(
            project,
            pads,
            net,
            layer,
            (a.0 + (b.0 - a.0) * s, a.1 + (b.1 - a.1) * s),
        )
    })
}

fn unit_vec(dx: f64, dy: f64) -> Option<(f64, f64)> {
    let len = dx.hypot(dy);
    (len > 1e-9).then(|| (dx / len, dy / len))
}

fn outside_short_segments(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    layer: &str,
    segs: &[InteractiveRouteSegment],
) -> usize {
    segs.iter()
        .filter(|s| {
            (s.x2 - s.x1).hypot(s.y2 - s.y1) < SHORT_SEGMENT - 1e-6
                && !segment_inside_terminal_copper(
                    project,
                    pads,
                    net,
                    layer,
                    (s.x1, s.y1),
                    (s.x2, s.y2),
                )
        })
        .count()
}

fn internal_90_bends(segs: &[InteractiveRouteSegment]) -> usize {
    segs.windows(2)
        .filter(|w| {
            unit_vec(w[0].x2 - w[0].x1, w[0].y2 - w[0].y1)
                .zip(unit_vec(w[1].x2 - w[1].x1, w[1].y2 - w[1].y1))
                .is_some_and(|(a, b)| (a.0 * b.0 + a.1 * b.1).abs() < 1e-3)
        })
        .count()
}

fn segments_collinear_overlap(
    a: &InteractiveRouteSegment,
    wa: f64,
    b: &InteractiveRouteSegment,
    wb: f64,
) -> bool {
    let la = (a.x2 - a.x1).hypot(a.y2 - a.y1);
    let lb = (b.x2 - b.x1).hypot(b.y2 - b.y1);
    if la < 1e-6 || lb < 1e-6 {
        return false;
    }
    let (nx, ny) = ((a.x2 - a.x1) / la, (a.y2 - a.y1) / la);
    let tol = (wa.min(wb) / 2.0).max(0.1) + 1e-6;
    let offset = |x: f64, y: f64| ((x - a.x1) * ny - (y - a.y1) * nx).abs();
    if offset(b.x1, b.y1) > tol || offset(b.x2, b.y2) > tol {
        return false;
    }
    let along = |x: f64, y: f64| (x - a.x1) * nx + (y - a.y1) * ny;
    let t1 = along(b.x1, b.y1);
    let t2 = along(b.x2, b.y2);
    let lo = t1.min(t2).max(0.0);
    let hi = t1.max(t2).min(la);
    hi - lo > 1.0 - 1e-6
}

fn quick_interactive_leg_candidates(
    project: &Project,
    pads: &[BoardPad],
    r: &ResolvedInteractiveRoute,
) -> Vec<Vec<InteractiveRouteSegment>> {
    crate::quick_leg_candidates_with_exempt(
        &scene(project, pads, r),
        (r.start.x, r.start.y),
        (r.end.x, r.end.y),
        |a, b| segment_inside_terminal_copper(project, pads, &r.net_name, &r.layer, a, b),
    )
}

fn quick_interactive_leg(
    project: &Project,
    pads: &[BoardPad],
    r: &ResolvedInteractiveRoute,
) -> Option<Vec<InteractiveRouteSegment>> {
    quick_interactive_leg_candidates(project, pads, r)
        .into_iter()
        .enumerate()
        .min_by_key(|(idx, c)| {
            (
                outside_short_segments(project, pads, &r.net_name, &r.layer, c),
                internal_90_bends(c),
                *idx,
            )
        })
        .map(|(_, c)| c)
}
fn interactive_route_segments_on(
    project: &Project,
    pads: &[BoardPad],
    r: &mut ResolvedInteractiveRoute,
    avoid: bool,
    complete: bool,
    max_cells: Option<usize>,
) -> Result<Option<(Vec<InteractiveRouteSegment>, bool)>, String> {
    let start = (r.start.x, r.start.y);
    let end = (r.end.x, r.end.y);
    let start_is_pad = r
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - start.0).hypot(y - start.1) < 1e-6);
    let end_is_pad = r
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - end.0).hypot(y - end.1) < 1e-6);
    let rect = start_is_pad
        .then(|| {
            pads.iter()
                .find(|p| (p.cx - start.0).hypot(p.cy - start.1) < 1e-6)
                .map(|p| (p.cx, p.cy, p.w / 2.0, p.h / 2.0))
        })
        .flatten();
    let mut leg = crate::interactive::Leg {
        start: r.start,
        end: r.end,
        start_pad_rect: rect,
        start_is_pad,
        end_is_pad,
        end_on_copper: true,
    };
    let scene = scene(project, pads, r);
    if let Some(max) = max_cells {
        let grid = crate::interactive::empty_interactive_grid(&scene, &leg);
        if grid.cols.saturating_mul(grid.rows) > max {
            return Err(SEARCH_LIMIT.into());
        }
    }
    let result = crate::interactive::route_on(&scene, &mut leg, avoid, complete);
    r.end = leg.end;
    Ok(result)
}
pub fn point_segment_distance(x: f64, y: f64, trace: &BoardTrace) -> f64 {
    let dx = trace.x2 - trace.x1;
    let dy = trace.y2 - trace.y1;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f64::EPSILON {
        return (x - trace.x1).hypot(y - trace.y1);
    }
    let t = (((x - trace.x1) * dx + (y - trace.y1) * dy) / length_squared).clamp(0.0, 1.0);
    (x - (trace.x1 + t * dx)).hypot(y - (trace.y1 + t * dy))
}
pub fn next_copper_id(traces: &[BoardTrace], vias: &[BoardVia], prefix: &str) -> String {
    let occupied = traces
        .iter()
        .map(|item| item.id.as_str())
        .chain(vias.iter().map(|item| item.id.as_str()))
        .collect::<BTreeSet<_>>();
    let mut index = 1usize;
    loop {
        let id = format!("{prefix}-{index}");
        if !occupied.contains(id.as_str()) {
            return id;
        }
        index += 1;
    }
}
fn next_board_id(board: &Board, prefix: &str) -> String {
    next_copper_id(&board.traces, &board.vias, prefix)
}

/// Adjacent trace, retained far endpoint, and new corner position.
pub type SlidingNeighbor = (BoardTrace, (f64, f64), (f64, f64));
/// Removed traces, far endpoint, new corner, width, and whether the corner lies
/// inside the traversed chain rather than on the fallback neighboring line.
pub type SlidingChain = (Vec<BoardTrace>, (f64, f64), (f64, f64), f64, bool);

/// A degree-two corner can slide along its adjacent track. Keep the far end
/// fixed, and decline to replace a track with any intermediate contacts.
pub fn drag_sliding_neighbour(
    project: &Project,
    pads: &[BoardPad],
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<SlidingNeighbor> {
    let net = trace.net_name.as_deref()?;
    if project
        .board
        .zones
        .iter()
        .any(|z| z.net_name == net && z.layer == trace.layer)
    {
        return None;
    }
    if pads.iter().any(|p| {
        p.net.as_deref() == Some(net)
            && pad_supports_layer(p, &trace.layer)
            && p.land().point_sdf(join.0, join.1) <= trace.width / 2.0 + 1e-6
    }) || project.board.vias.iter().any(|v| {
        v.net_name.as_deref() == Some(net)
            && (v.x - join.0).hypot(v.y - join.1) <= v.diameter / 2.0 + trace.width / 2.0 + 1e-6
    }) {
        return None;
    }
    let nearby: Vec<&BoardTrace> = project
        .board
        .traces
        .iter()
        .filter(|other| {
            other.id != trace.id
                && other.layer == trace.layer
                && other.net_name.as_deref() == Some(net)
                && point_segment_distance(join.0, join.1, other)
                    <= (trace.width + other.width) / 2.0 + 1e-6
        })
        .collect();
    if nearby.len() != 1 || selected.contains(&nearby[0].id) {
        return None;
    }
    let other = nearby[0];
    let far = if (other.x1 - join.0).hypot(other.y1 - join.1) < 1e-6 {
        (other.x2, other.y2)
    } else if (other.x2 - join.0).hypot(other.y2 - join.1) < 1e-6 {
        (other.x1, other.y1)
    } else {
        return None;
    };
    let (nx, ny) = (far.0 - join.0, far.1 - join.1);
    let nlen = nx.hypot(ny);
    if nlen < 1e-5 {
        return None;
    }
    // The interior must have no other copper or pad contact; both endpoints
    // remain explicit graph vertices after replacement.
    let trim = (trace.width.max(other.width) * 2.0 + 1.0).min(nlen / 3.0);
    let inner_a = (join.0 + nx * trim / nlen, join.1 + ny * trim / nlen);
    let inner_b = (far.0 - nx * trim / nlen, far.1 - ny * trim / nlen);
    if project
        .board
        .traces
        .iter()
        .filter(|t| {
            t.id != trace.id
                && t.id != other.id
                && t.layer == trace.layer
                && t.net_name.as_deref() == Some(net)
        })
        .any(|t| touches_segment_interior(join, far, inner_a, inner_b, other.width, t))
    {
        return None;
    }
    if project.board.vias.iter().any(|v| {
        v.net_name.as_deref() == Some(net)
            && (v.x - far.0).hypot(v.y - far.1) > v.diameter / 2.0 + other.width
            && crate::geometry::point_segment_distance(
                v.x, v.y, inner_a.0, inner_a.1, inner_b.0, inner_b.1,
            ) < v.diameter / 2.0 + other.width / 2.0
    }) {
        return None;
    }
    if pads.iter().any(|p| {
        let bounds = p.bounds();
        p.net.as_deref() == Some(net)
            && pad_supports_layer(p, &trace.layer)
            && p.land().point_sdf(far.0, far.1) > other.width / 2.0
            && segment_rect_distance(
                inner_a,
                inner_b,
                p.cx,
                p.cy,
                (bounds[2] - bounds[0]) / 2.0,
                (bounds[3] - bounds[1]) / 2.0,
            ) < other.width / 2.0
    }) {
        return None;
    }
    let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let denom = cross((tx, ty), (nx, ny));
    if denom.abs() < 1e-8 * tx.hypot(ty) * nlen {
        return None;
    }
    let origin = (trace.x1 + delta.0, trace.y1 + delta.1);
    let offset = (join.0 - origin.0, join.1 - origin.1);
    let along = cross(offset, (nx, ny)) / denom;
    let neighbor_position = cross(offset, (tx, ty)) / denom;
    // Never run the corner beyond the fixed far end or collapse the leg.
    if neighbor_position >= 1.0 - 1e-5 {
        return None;
    }
    let target = (origin.0 + along * tx, origin.1 + along * ty);
    Some((other.clone(), far, target))
}

/// Follow an unbranched chain until the moved line intersects it. This handles
/// short fragments between a selected segment and its actual diagonal corner.
/// Every traversed track is retracted in the same candidate.
pub fn drag_sliding_chain(
    project: &Project,
    pads: &[BoardPad],
    selected: &BTreeSet<String>,
    trace: &BoardTrace,
    join: (f64, f64),
    delta: (f64, f64),
) -> Option<SlidingChain> {
    let net = trace.net_name.as_deref()?;
    if project
        .board
        .zones
        .iter()
        .any(|z| z.net_name == net && z.layer == trace.layer)
    {
        return None;
    }
    let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
    let moved_away = if (join.0 - trace.x1).hypot(join.1 - trace.y1) < 1e-6 {
        (tx, ty)
    } else {
        (-tx, -ty)
    };
    let origin = (trace.x1 + delta.0, trace.y1 + delta.1);
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let mut node = join;
    let mut previous = trace.id.as_str();
    let mut removed: Vec<BoardTrace> = Vec::new();
    let mut short_hit: Option<SlidingChain> = None;
    for _ in 0..64 {
        if pads.iter().any(|p| {
            p.net.as_deref() == Some(net)
                && pad_supports_layer(p, &trace.layer)
                && p.land().point_sdf(node.0, node.1) <= trace.width / 2.0 + 1e-6
        }) || project.board.vias.iter().any(|v| {
            v.net_name.as_deref() == Some(net)
                && (v.x - node.0).hypot(v.y - node.1) <= v.diameter / 2.0 + trace.width / 2.0 + 1e-6
        }) {
            break;
        }
        let same: Vec<&BoardTrace> = project
            .board
            .traces
            .iter()
            .filter(|t| {
                t.id != previous
                    && !selected.contains(&t.id)
                    && !removed.iter().any(|r| r.id == t.id)
                    && t.layer == trace.layer
                    && t.net_name.as_deref() == Some(net)
            })
            .collect();
        let adjacent: Vec<&&BoardTrace> = same
            .iter()
            .filter(|t| {
                (t.x1 - node.0).hypot(t.y1 - node.1) < 1e-6
                    || (t.x2 - node.0).hypot(t.y2 - node.1) < 1e-6
            })
            .collect();
        if adjacent.len() != 1 {
            break;
        }
        let next = *adjacent[0];
        let far = if (next.x1 - node.0).hypot(next.y1 - node.1) < 1e-6 {
            (next.x2, next.y2)
        } else {
            (next.x1, next.y1)
        };
        let (nx, ny) = (far.0 - node.0, far.1 - node.1);
        let nlen = nx.hypot(ny);
        if nlen < 1e-6 {
            break;
        }
        // A tiny backtrack may overlap the next collinear track, as when a
        // previous grid snap left a fractional stub. It is one chain, not a
        // branch, provided the long track starts at the stub's far end.
        let continuation = |t: &&BoardTrace| {
            let (ox, oy) = (t.x2 - t.x1, t.y2 - t.y1);
            (nx * oy - ny * ox).abs() <= 1e-6 * nlen * ox.hypot(oy)
                && ((t.x1 - far.0).hypot(t.y1 - far.1) < 1e-6
                    || (t.x2 - far.0).hypot(t.y2 - far.1) < 1e-6)
        };
        // A crossing through this vertex is a junction even when the other
        // track's endpoints are elsewhere.
        if same
            .iter()
            .filter(|t| t.id != next.id && !continuation(t))
            .any(|t| {
                point_segment_distance(node.0, node.1, t) < 1e-6
                    && (t.x1 - node.0).hypot(t.y1 - node.1) > 1e-6
                    && (t.x2 - node.0).hypot(t.y2 - node.1) > 1e-6
            })
        {
            break;
        }
        let trim = (next.width * 2.0 + 1.0).min(nlen / 3.0);
        let inner_a = (node.0 + nx * trim / nlen, node.1 + ny * trim / nlen);
        let inner_b = (far.0 - nx * trim / nlen, far.1 - ny * trim / nlen);
        if same
            .iter()
            .filter(|t| t.id != next.id && !continuation(t))
            .any(|t| segment_segment_distance(inner_a, inner_b, (t.x1, t.y1), (t.x2, t.y2)) < 1e-6)
            || project.board.vias.iter().any(|v| {
                v.net_name.as_deref() == Some(net)
                    && (v.x - far.0).hypot(v.y - far.1) > v.diameter / 2.0 + next.width
                    && crate::geometry::point_segment_distance(
                        v.x, v.y, inner_a.0, inner_a.1, inner_b.0, inner_b.1,
                    ) < v.diameter / 2.0 + next.width / 2.0
            })
            || pads.iter().any(|p| {
                let b = p.bounds();
                p.net.as_deref() == Some(net)
                    && pad_supports_layer(p, &trace.layer)
                    && p.land().point_sdf(far.0, far.1) > next.width / 2.0
                    && segment_rect_distance(
                        inner_a,
                        inner_b,
                        p.cx,
                        p.cy,
                        (b[2] - b[0]) / 2.0,
                        (b[3] - b[1]) / 2.0,
                    ) < next.width / 2.0
            })
        {
            break;
        }
        let denom = cross((tx, ty), (nx, ny));
        if denom.abs() > 1e-8 * tx.hypot(ty) * nlen {
            let offset = (node.0 - origin.0, node.1 - origin.1);
            let along = cross(offset, (nx, ny)) / denom;
            let s = cross(offset, (tx, ty)) / denom;
            let target = (origin.0 + along * tx, origin.1 + along * ty);
            if (-1e-6..=1.0 + 1e-6).contains(&s) {
                let residual = (far.0 - target.0).hypot(far.1 - target.1);
                if residual < 1e-6
                    || residual >= SHORT_SEGMENT - 1e-6
                    || segment_inside_terminal_copper(
                        project,
                        pads,
                        net,
                        &trace.layer,
                        far,
                        target,
                    )
                {
                    removed.push(next.clone());
                    return Some((removed, far, target, next.width, true));
                }
                if short_hit.is_none() {
                    let mut hit_removed = removed.clone();
                    hit_removed.push(next.clone());
                    short_hit = Some((hit_removed, far, target, next.width, true));
                }
            } else if short_hit.is_some() && s < -1e-6 {
                let ext_len = (target.0 - node.0).hypot(target.1 - node.1);
                let full_len = (target.0 - far.0).hypot(target.1 - far.1);
                let collapsed_len: f64 = removed
                    .iter()
                    .map(|r| (r.x2 - r.x1).hypot(r.y2 - r.y1))
                    .sum();
                let len_ok = full_len >= SHORT_SEGMENT - 1e-6
                    || segment_inside_terminal_copper(
                        project,
                        pads,
                        net,
                        &trace.layer,
                        far,
                        target,
                    );
                let angle_ok = unit_vec(nx, ny)
                    .zip(unit_vec(moved_away.0, moved_away.1))
                    .is_some_and(|(a, b)| a.0 * b.0 + a.1 * b.1 <= 1e-3);
                if len_ok && ext_len <= 2.5 * collapsed_len + 15.0 && angle_ok {
                    let mut tmp = project.clone();
                    tmp.board.traces.retain(|t| {
                        !selected.contains(&t.id)
                            && !removed.iter().any(|r| r.id == t.id)
                            && t.id != next.id
                    });
                    if straight_leg_is_clear(&tmp, pads, net, &trace.layer, far, target, next.width)
                    {
                        removed.push(next.clone());
                        return Some((removed, far, target, next.width, false));
                    }
                }
            }
        }
        removed.push(next.clone());
        node = far;
        previous = &next.id;
    }
    if let Some(hit) = short_hit {
        return Some(hit);
    }
    drag_sliding_neighbour(project, pads, selected, trace, join, delta).map(|(old, far, target)| {
        let width = old.width;
        (vec![old], far, target, width, false)
    })
}

fn straight_leg_is_clear(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    layer: &str,
    start: (f64, f64),
    end: (f64, f64),
    width: f64,
) -> bool {
    let endpoint_pad_centres = pads
        .iter()
        .filter(|p| {
            p.net.as_deref() == Some(net)
                && pad_supports_layer(p, layer)
                && p.land().point_sdf(start.0, start.1) <= width / 2.0 + 1e-6
        })
        .map(|p| (p.cx, p.cy))
        .collect();
    let resolved = ResolvedInteractiveRoute {
        net_name: net.into(),
        layer: layer.into(),
        width,
        start: InteractiveRoutePoint {
            x: start.0,
            y: start.1,
        },
        end: InteractiveRoutePoint { x: end.0, y: end.1 },
        endpoint_pad_centres,
    };
    !crate::leg_through_candidates_with_exempt(
        &scene(project, pads, &resolved),
        start,
        end,
        vec![vec![start, end]],
        |a, b| segment_inside_terminal_copper(project, pads, net, layer, a, b),
    )
    .is_empty()
}

/// When a dragged trace shrinks below `SHORT_SEGMENT` between two sliding chains,
/// collapse it into the single non-acute corner where both sliding lines meet.
fn try_collapse_short_middle(
    working: &mut Project,
    pads: &[BoardPad],
    operations: &mut Vec<ChangeSetOperation>,
    output: &mut Vec<BoardTrace>,
    trace: &BoardTrace,
    left: &SlidingChain,
    right: &SlidingChain,
) -> bool {
    let Some(net) = trace.net_name.as_deref() else {
        return false;
    };
    let chain_dir = |chain: &SlidingChain| -> Option<(f64, f64)> {
        let d = (chain.2 .0 - chain.1 .0, chain.2 .1 - chain.1 .1);
        if d.0.hypot(d.1) > 1e-6 {
            return Some(d);
        }
        let last = chain.0.last()?;
        let (d1, d2) = (
            (last.x1 - chain.1 .0, last.y1 - chain.1 .1),
            (last.x2 - chain.1 .0, last.y2 - chain.1 .1),
        );
        if d1.0.hypot(d1.1) >= d2.0.hypot(d2.1) {
            Some(d1)
        } else {
            Some(d2)
        }
    };
    let (Some(lv), Some(rv)) = (chain_dir(left), chain_dir(right)) else {
        return false;
    };
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let denom = cross(lv, rv);
    if denom.abs() <= 1e-8 * lv.0.hypot(lv.1) * rv.0.hypot(rv.1) {
        return false;
    }
    let delta_far = (right.1 .0 - left.1 .0, right.1 .1 - left.1 .1);
    let u = cross(delta_far, rv) / denom;
    let v = cross(delta_far, lv) / denom;
    if u <= 1e-6 || v <= 1e-6 {
        return false;
    }
    let corner = (left.1 .0 + u * lv.0, left.1 .1 + u * lv.1);
    let len_l = (corner.0 - left.1 .0).hypot(corner.1 - left.1 .1);
    let len_r = (corner.0 - right.1 .0).hypot(corner.1 - right.1 .1);
    if (len_l < SHORT_SEGMENT - 1e-6
        && !segment_inside_terminal_copper(working, pads, net, &trace.layer, left.1, corner))
        || (len_r < SHORT_SEGMENT - 1e-6
            && !segment_inside_terminal_copper(working, pads, net, &trace.layer, right.1, corner))
    {
        return false;
    }
    let non_acute = unit_vec(left.1 .0 - corner.0, left.1 .1 - corner.1)
        .zip(unit_vec(right.1 .0 - corner.0, right.1 .1 - corner.1))
        .is_some_and(|(a, b)| a.0 * b.0 + a.1 * b.1 <= 1e-3);
    if !non_acute {
        return false;
    }
    for old in left.0.iter().chain(right.0.iter()) {
        if !working.board.traces.iter().any(|t| t.id == old.id) {
            return false;
        }
    }
    let mut trial = working.clone();
    trial.board.traces.retain(|t| {
        !left.0.iter().any(|o| o.id == t.id) && !right.0.iter().any(|o| o.id == t.id)
    });
    if !straight_leg_is_clear(&trial, pads, net, &trace.layer, left.1, corner, left.3) {
        return false;
    }
    let leg1 = BoardTrace {
        id: next_board_id(&trial.board, "drag-trace"),
        layer: trace.layer.clone(),
        width: left.3,
        net_name: trace.net_name.clone(),
        x1: left.1 .0,
        y1: left.1 .1,
        x2: corner.0,
        y2: corner.1,
    };
    trial.board.traces.push(leg1.clone());
    if !straight_leg_is_clear(&trial, pads, net, &trace.layer, right.1, corner, right.3) {
        return false;
    }
    let leg2 = BoardTrace {
        id: next_board_id(&trial.board, "drag-trace"),
        layer: trace.layer.clone(),
        width: right.3,
        net_name: trace.net_name.clone(),
        x1: right.1 .0,
        y1: right.1 .1,
        x2: corner.0,
        y2: corner.1,
    };
    trial.board.traces.push(leg2.clone());
    *working = trial;
    for old in left.0.iter().chain(right.0.iter()) {
        operations.push(ChangeSetOperation::RemoveTrace {
            trace_id: old.id.clone(),
        });
    }
    for leg in [leg1, leg2] {
        operations.push(ChangeSetOperation::AddTrace { trace: leg.clone() });
        output.push(leg);
    }
    true
}

/// True when `t` contacts the interior `inner_a..inner_b` of segment `near..far`,
/// ignoring clean `>= 90°` endpoint continuations attached at `near` or `far`.
fn touches_segment_interior(
    near: (f64, f64),
    far: (f64, f64),
    inner_a: (f64, f64),
    inner_b: (f64, f64),
    other_width: f64,
    t: &BoardTrace,
) -> bool {
    let tol = (t.width + other_width) / 2.0;
    let p1 = (t.x1, t.y1);
    let p2 = (t.x2, t.y2);
    let clean_at = |end_pt: (f64, f64), inward: (f64, f64)| -> bool {
        let d1 = (p1.0 - end_pt.0).hypot(p1.1 - end_pt.1);
        let d2 = (p2.0 - end_pt.0).hypot(p2.1 - end_pt.1);
        let (attached, away) = if d1 <= tol + 1e-6 && d1 <= d2 {
            (p1, p2)
        } else if d2 <= tol + 1e-6 {
            (p2, p1)
        } else {
            return false;
        };
        unit_vec(away.0 - attached.0, away.1 - attached.1)
            .zip(unit_vec(inward.0 - end_pt.0, inward.1 - end_pt.1))
            .is_some_and(|(vt, vo)| vt.0 * vo.0 + vt.1 * vo.1 <= 1e-3)
    };
    if clean_at(far, near) || clean_at(near, far) {
        return false;
    }
    segment_segment_distance(inner_a, inner_b, p1, p2) < tol - 1e-6
}

/// Follow and retract chained same-net terminal-interior stubs (wholly inside
/// pad/via copper) starting at `cur`, returning the retracted anchor point.
fn retract_terminal_stubs(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    layer: &str,
    removed: &mut Vec<String>,
    mut cur: (f64, f64),
    width: f64,
) -> (f64, f64) {
    for _ in 0..4 {
        if !point_inside_terminal_copper(project, pads, net, layer, cur) {
            break;
        }
        let touching_cur: Vec<&BoardTrace> = project
            .board
            .traces
            .iter()
            .filter(|t| {
                !removed.contains(&t.id)
                    && t.layer == layer
                    && t.net_name.as_deref() == Some(net)
                    && point_segment_distance(cur.0, cur.1, t) <= (t.width + width) / 2.0 + 1e-6
            })
            .collect();
        if touching_cur.len() != 1 {
            break;
        }
        let stub = touching_cur[0];
        if (stub.width - width).abs() > 1e-6
            || !segment_inside_terminal_copper(
                project,
                pads,
                net,
                layer,
                (stub.x1, stub.y1),
                (stub.x2, stub.y2),
            )
        {
            break;
        }
        let d1 = (stub.x1 - cur.0).hypot(stub.y1 - cur.1);
        let d2 = (stub.x2 - cur.0).hypot(stub.y2 - cur.1);
        let tol = (stub.width + width) / 2.0 + 1e-6;
        let (near, far) = if d1 <= tol && d1 <= d2 {
            ((stub.x1, stub.y1), (stub.x2, stub.y2))
        } else if d2 <= tol {
            ((stub.x2, stub.y2), (stub.x1, stub.y1))
        } else {
            break;
        };
        let length = (far.0 - near.0).hypot(far.1 - near.1);
        if length < 1e-6 {
            break;
        }
        let trim = (2.0 * stub.width + 1.0).min(length / 3.0);
        let inner_a = (
            near.0 + (far.0 - near.0) * trim / length,
            near.1 + (far.1 - near.1) * trim / length,
        );
        let inner_b = (
            far.0 - (far.0 - near.0) * trim / length,
            far.1 - (far.1 - near.1) * trim / length,
        );
        let interior_touched = project
            .board
            .traces
            .iter()
            .filter(|t| {
                !removed.contains(&t.id)
                    && t.id != stub.id
                    && t.layer == layer
                    && t.net_name.as_deref() == Some(net)
            })
            .any(|t| touches_segment_interior(near, far, inner_a, inner_b, stub.width, t));
        if interior_touched {
            break;
        }
        removed.push(stub.id.clone());
        cur = far;
    }
    cur
}

/// Find the furthest strictly-interior same-net contact point along `fixed -> join`
/// so endpoint dragging preserves existing connections to intermediate pads, vias,
/// or branches on `trace`.
fn find_interior_split_point(
    project: &Project,
    pads: &[BoardPad],
    trace: &BoardTrace,
    net: &str,
    fixed: (f64, f64),
    join: (f64, f64),
    neighbour_id: Option<&str>,
) -> Option<(f64, f64)> {
    let (dx, dy) = (join.0 - fixed.0, join.1 - fixed.1);
    let len2 = dx * dx + dy * dy;
    let len = len2.sqrt();
    if len <= 1e-5 {
        return None;
    }
    let half_w = trace.width / 2.0;
    let mut best_t: Option<f64> = None;
    let mut offer = |t: f64| {
        if t * len > 1e-5 && (1.0 - t) * len > 1e-5 && best_t.is_none_or(|b| t > b) {
            best_t = Some(t);
        }
    };
    let project_t = |pt: (f64, f64)| (((pt.0 - fixed.0) * dx + (pt.1 - fixed.1) * dy) / len2).clamp(0.0, 1.0);

    for p in pads {
        if p.net.as_deref() != Some(net) || !pad_supports_layer(p, &trace.layer) {
            continue;
        }
        if p.land().point_sdf(fixed.0, fixed.1) <= half_w + 1e-6
            || p.land().point_sdf(join.0, join.1) <= half_w + 1e-6
        {
            continue;
        }
        let b = p.bounds();
        if segment_rect_distance(fixed, join, p.cx, p.cy, (b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0)
            > half_w + 1e-6
        {
            continue;
        }
        let tc = project_t((p.cx, p.cy));
        let pc = (fixed.0 + tc * dx, fixed.1 + tc * dy);
        if p.land().point_sdf(pc.0, pc.1) <= half_w + 1e-6 {
            offer(tc);
        } else {
            for k in (1..=16).rev() {
                let tk = k as f64 / 17.0;
                let pk = (fixed.0 + tk * dx, fixed.1 + tk * dy);
                if p.land().point_sdf(pk.0, pk.1) <= half_w + 1e-6 {
                    offer(tk);
                    break;
                }
            }
        }
    }

    for v in &project.board.vias {
        if v.net_name.as_deref() != Some(net) {
            continue;
        }
        let r = v.diameter / 2.0 + half_w;
        if (v.x - fixed.0).hypot(v.y - fixed.1) <= r + 1e-6
            || (v.x - join.0).hypot(v.y - join.1) <= r + 1e-6
        {
            continue;
        }
        if crate::geometry::point_segment_distance(v.x, v.y, fixed.0, fixed.1, join.0, join.1)
            <= r + 1e-6
        {
            offer(project_t((v.x, v.y)));
        }
    }

    for other in &project.board.traces {
        if other.id == trace.id
            || neighbour_id == Some(other.id.as_str())
            || other.layer != trace.layer
            || other.net_name.as_deref() != Some(net)
        {
            continue;
        }
        let r = (other.width + trace.width) / 2.0;
        for ep in [(other.x1, other.y1), (other.x2, other.y2)] {
            if (ep.0 - fixed.0).hypot(ep.1 - fixed.1) <= r + 1e-6
                || (ep.0 - join.0).hypot(ep.1 - join.1) <= r + 1e-6
            {
                continue;
            }
            if crate::geometry::point_segment_distance(
                ep.0, ep.1, fixed.0, fixed.1, join.0, join.1,
            ) <= r + 1e-6
            {
                offer(project_t(ep));
            }
        }
        if point_segment_distance(fixed.0, fixed.1, other) > r + 1e-6
            && point_segment_distance(join.0, join.1, other) > r + 1e-6
        {
            let (ox, oy) = (other.x2 - other.x1, other.y2 - other.y1);
            let denom = dx * oy - dy * ox;
            if denom.abs() > 1e-8 * len * ox.hypot(oy) {
                let (rx, ry) = (other.x1 - fixed.0, other.y1 - fixed.1);
                let t = (rx * oy - ry * ox) / denom;
                let u = (rx * dy - ry * dx) / denom;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                    offer(t);
                }
            }
        }
    }

    best_t.map(|t| (fixed.0 + t * dx, fixed.1 + t * dy))
}

fn endpoint_drag(
    project: &Project,
    request: &DragRouteRequest,
    trace: &BoardTrace,
    pads: &[BoardPad],
    max_cells: Option<usize>,
) -> Result<Candidate, String> {
    if request.traces.len() != 1 {
        return Err("endpoint dragging requires one selected trace".into());
    }
    let (join, fixed) = match request.drag_endpoint.as_deref() {
        Some("start") => ((trace.x1, trace.y1), (trace.x2, trace.y2)),
        Some("end") => ((trace.x2, trace.y2), (trace.x1, trace.y1)),
        _ => return Err("invalid dragged endpoint".into()),
    };
    let target = (
        join.0 + request.cursor_x - request.grab_x,
        join.1 + request.cursor_y - request.grab_y,
    );
    if (target.0 - join.0).hypot(target.1 - join.1) < 1e-6 {
        return Err("endpoint did not move".into());
    }
    let Some(net) = trace.net_name.as_deref() else {
        return Err("trace has no net".into());
    };
    let anchored = pads.iter().any(|p| {
        p.net.as_deref() == Some(net)
            && pad_supports_layer(p, &trace.layer)
            && p.land().point_sdf(join.0, join.1) <= trace.width / 2.0 + 1e-6
    }) || project.board.vias.iter().any(|v| {
        v.net_name.as_deref() == Some(net)
            && (v.x - join.0).hypot(v.y - join.1) <= v.diameter / 2.0 + trace.width / 2.0 + 1e-6
    }) || project
        .board
        .zones
        .iter()
        .any(|z| z.net_name == net && z.layer == trace.layer);
    let touching: Vec<&BoardTrace> = project
        .board
        .traces
        .iter()
        .filter(|t| {
            t.id != trace.id
                && t.layer == trace.layer
                && t.net_name.as_deref() == Some(net)
                && point_segment_distance(join.0, join.1, t) <= (t.width + trace.width) / 2.0 + 1e-6
        })
        .collect();
    let terminal_stub_neighbour = touching.len() == 1
        && segment_inside_terminal_copper(
            project,
            pads,
            net,
            &trace.layer,
            (touching[0].x1, touching[0].y1),
            (touching[0].x2, touching[0].y2),
        );
    let mut neighbour: Option<(&BoardTrace, (f64, f64))> = None;
    if (!anchored || terminal_stub_neighbour) && touching.len() == 1 {
        let other = touching[0];
        let d1 = (other.x1 - join.0).hypot(other.y1 - join.1);
        let d2 = (other.x2 - join.0).hypot(other.y2 - join.1);
        let join_tol = (other.width + trace.width) / 2.0 + 1e-6;
        let corner = if d1 <= join_tol && d1 < d2 {
            Some(((other.x1, other.y1), (other.x2, other.y2)))
        } else if d2 <= join_tol && d2 < d1 {
            Some(((other.x2, other.y2), (other.x1, other.y1)))
        } else {
            None
        };
        if let Some((near, far)) = corner {
            let length = (far.0 - near.0).hypot(far.1 - near.1);
            if length > 1e-5 {
                let trim = (2.0 * other.width + 1.0).min(length / 3.0);
                let a = (
                    near.0 + (far.0 - near.0) * trim / length,
                    near.1 + (far.1 - near.1) * trim / length,
                );
                let b = (
                    far.0 - (far.0 - near.0) * trim / length,
                    far.1 - (far.1 - near.1) * trim / length,
                );
                let trace_contact = project
                    .board
                    .traces
                    .iter()
                    .filter(|t| {
                        t.id != trace.id
                            && t.id != other.id
                            && t.layer == trace.layer
                            && t.net_name.as_deref() == Some(net)
                    })
                    .any(|t| touches_segment_interior(near, far, a, b, other.width, t));
                let via_contact = project.board.vias.iter().any(|v| {
                    v.net_name.as_deref() == Some(net)
                        && (v.x - far.0).hypot(v.y - far.1) > v.diameter / 2.0 + other.width
                        && crate::geometry::point_segment_distance(v.x, v.y, a.0, a.1, b.0, b.1)
                            < v.diameter / 2.0 + other.width / 2.0
                });
                let pad_contact = pads.iter().any(|p| {
                    let bounds = p.bounds();
                    p.net.as_deref() == Some(net)
                        && pad_supports_layer(p, &trace.layer)
                        && p.land().point_sdf(far.0, far.1) > other.width / 2.0
                        && segment_rect_distance(
                            a,
                            b,
                            p.cx,
                            p.cy,
                            (bounds[2] - bounds[0]) / 2.0,
                            (bounds[3] - bounds[1]) / 2.0,
                        ) < other.width / 2.0
                });
                if !trace_contact && !via_contact && !pad_contact {
                    neighbour = Some((other, far));
                }
            }
        }
    }
    let mut removed = vec![trace.id.clone()];
    if let Some((other, _)) = neighbour {
        removed.push(other.id.clone());
    }
    let interior_split = find_interior_split_point(
        project,
        pads,
        trace,
        net,
        fixed,
        join,
        neighbour.map(|(other, _)| other.id.as_str()),
    );
    let fixed = if let Some(split_pt) = interior_split {
        split_pt
    } else {
        retract_terminal_stubs(
            project,
            pads,
            net,
            &trace.layer,
            &mut removed,
            fixed,
            trace.width,
        )
    };
    let neighbour = neighbour.map(|(other, far)| {
        let retracted_far = retract_terminal_stubs(
            project,
            pads,
            net,
            &trace.layer,
            &mut removed,
            far,
            other.width,
        );
        (other, retracted_far)
    });
    // A same-net track interior needs an explicit split before it can be a
    // junction; don't silently create copper that only looks connected.
    if project
        .board
        .traces
        .iter()
        .filter(|t| {
            !removed.contains(&t.id) && t.net_name.as_deref() == Some(net) && t.layer == trace.layer
        })
        .any(|t| {
            point_segment_distance(target.0, target.1, t) < 1e-6
                && (t.x1 - target.0).hypot(t.y1 - target.1) > 1e-6
                && (t.x2 - target.0).hypot(t.y2 - target.1) > 1e-6
        })
    {
        return Err("endpoint lands inside an existing trace".into());
    }
    let mut working = project.clone();
    working.board.traces.retain(|t| !removed.contains(&t.id));
    let mut preserved_prefix = interior_split.map(|split_pt| BoardTrace {
        id: "__preserved-prefix__".into(),
        layer: trace.layer.clone(),
        width: trace.width,
        net_name: trace.net_name.clone(),
        x1: match request.drag_endpoint.as_deref() {
            Some("start") => trace.x2,
            _ => trace.x1,
        },
        y1: match request.drag_endpoint.as_deref() {
            Some("start") => trace.y2,
            _ => trace.y1,
        },
        x2: split_pt.0,
        y2: split_pt.1,
    });
    if let Some(prefix) = preserved_prefix.as_ref() {
        working.board.traces.push(prefix.clone());
    }
    let mut operations: Vec<ChangeSetOperation> = removed
        .iter()
        .map(|id| ChangeSetOperation::RemoveTrace {
            trace_id: id.clone(),
        })
        .collect();
    let same_terminal_anchor = |a: (f64, f64), b: (f64, f64)| -> bool {
        pads.iter().any(|p| {
            p.net.as_deref() == Some(net)
                && pad_supports_layer(p, &trace.layer)
                && p.land().point_sdf(a.0, a.1) <= trace.width / 2.0 + 1e-6
                && p.land().point_sdf(b.0, b.1) <= 1e-6
        }) || project.board.vias.iter().any(|v| {
            v.net_name.as_deref() == Some(net)
                && (v.x - a.0).hypot(v.y - a.1) <= v.diameter / 2.0 + trace.width / 2.0 + 1e-6
                && (v.x - b.0).hypot(v.y - b.1) <= v.diameter / 2.0 + 1e-6
        })
    };
    let mut active_legs = Vec::new();
    for (start, width) in [(fixed, trace.width)]
        .into_iter()
        .chain(if let Some((other, far)) = neighbour {
            let skip_terminal_leg = terminal_stub_neighbour
                && same_terminal_anchor(far, target)
                && !working.board.traces.iter().any(|t| {
                    t.layer == trace.layer
                        && t.net_name.as_deref() == Some(net)
                        && point_segment_distance(far.0, far.1, t)
                            <= (t.width + other.width) / 2.0 + 1e-6
                });
            if skip_terminal_leg {
                None
            } else {
                Some((far, other.width))
            }
        } else if !touching.is_empty() || (anchored && !same_terminal_anchor(join, target)) {
            Some((join, trace.width))
        } else {
            None
        })
    {
        if (start.0 - target.0).hypot(start.1 - target.1) >= 1e-6 {
            active_legs.push((start, width));
        }
    }
    if active_legs.is_empty() && preserved_prefix.is_none() {
        return Err("endpoint route is empty".into());
    }
    let resolve_leg = |start: (f64, f64), width: f64| {
        let centres = pads
            .iter()
            .filter(|p| {
                p.net.as_deref() == Some(net)
                    && pad_supports_layer(p, &trace.layer)
                    && (p.land().point_sdf(start.0, start.1) <= width / 2.0 + 1e-6
                        || p.land().point_sdf(target.0, target.1) <= width / 2.0 + 1e-6)
            })
            .map(|p| (p.cx, p.cy))
            .collect();
        ResolvedInteractiveRoute {
            net_name: net.into(),
            layer: trace.layer.clone(),
            width,
            start: InteractiveRoutePoint {
                x: start.0,
                y: start.1,
            },
            end: InteractiveRoutePoint {
                x: target.0,
                y: target.1,
            },
            endpoint_pad_centres: centres,
        }
    };
    let acute_at_fixed =
        |board_state: &Project, start: (f64, f64), width: f64, segs: &[InteractiveRouteSegment]| {
            if point_inside_terminal_copper(board_state, pads, net, &trace.layer, start) {
                return false;
            }
            let Some(first) = segs.first() else {
                return false;
            };
            let Some(uf) = unit_vec(first.x2 - first.x1, first.y2 - first.y1) else {
                return false;
            };
            board_state
                .board
                .traces
                .iter()
                .filter(|t| t.layer == trace.layer && t.net_name.as_deref() == Some(net))
                .any(|t| {
                    let tol = (width + t.width) / 2.0 + 1e-6;
                    let d1 = (t.x1 - start.0).hypot(t.y1 - start.1);
                    let d2 = (t.x2 - start.0).hypot(t.y2 - start.1);
                    let ut = if d1 <= tol && d1 <= d2 {
                        unit_vec(t.x2 - t.x1, t.y2 - t.y1)
                    } else if d2 <= tol {
                        unit_vec(t.x1 - t.x2, t.y1 - t.y2)
                    } else {
                        None
                    };
                    ut.is_some_and(|u| uf.0 * u.0 + uf.1 * u.1 > 1e-3)
                })
        };
    let can_merge_at_target = |w0: f64,
                               c0: &[InteractiveRouteSegment],
                               w1: f64,
                               c1: &[InteractiveRouteSegment]|
     -> bool {
        if (w0 - w1).abs() >= 1e-6 {
            return false;
        }
        let (Some(s0), Some(s1)) = (c0.last(), c1.last()) else {
            return false;
        };
        let Some(dot_target) = unit_vec(s0.x1 - s0.x2, s0.y1 - s0.y2)
            .zip(unit_vec(s1.x1 - s1.x2, s1.y1 - s1.y2))
            .map(|(a, b)| a.0 * b.0 + a.1 * b.1)
        else {
            return false;
        };
        if dot_target >= -1.0 + 1e-4 {
            return false;
        }
        let (mdx, mdy) = (s1.x1 - s0.x1, s1.y1 - s0.y1);
        if mdx.hypot(mdy) < 1e-6 {
            return false;
        }
        let m_angle = mdy.atan2(mdx).to_degrees().rem_euclid(45.0);
        if m_angle.min(45.0 - m_angle) > 0.4 {
            return false;
        }
        let (start0, _) = active_legs[0];
        let (start1, _) = active_legs[1];
        if point_inside_terminal_copper(&working, pads, net, &trace.layer, target)
            && !same_terminal_anchor(start0, target)
            && !same_terminal_anchor(start1, target)
        {
            return false;
        }
        !working.board.traces.iter().any(|t| {
            if t.layer != trace.layer || t.net_name.as_deref() != Some(net) {
                return false;
            }
            let dist = point_segment_distance(target.0, target.1, t);
            if dist > (w0 + t.width) / 2.0 + 1e-6 {
                return false;
            }
            let (vx, vy) = (t.x2 - t.x1, t.y2 - t.y1);
            let l2 = vx * vx + vy * vy;
            let closest = if l2 <= f64::EPSILON {
                (t.x1, t.y1)
            } else {
                let s = (((target.0 - t.x1) * vx + (target.1 - t.y1) * vy) / l2).clamp(0.0, 1.0);
                (t.x1 + s * vx, t.y1 + s * vy)
            };
            let is_leg_origin = (closest.0 - start0.0).hypot(closest.1 - start0.1) < 1e-6
                || (closest.0 - start1.0).hypot(closest.1 - start1.1) < 1e-6;
            !is_leg_origin
        })
    };
    let assemble_dual_leg_segments = |w0: f64,
                                      c0: &[InteractiveRouteSegment],
                                      w1: f64,
                                      c1: &[InteractiveRouteSegment]|
     -> Vec<(f64, InteractiveRouteSegment)> {
        if can_merge_at_target(w0, c0, w1, c1) {
            let s0 = c0.last().unwrap();
            let s1 = c1.last().unwrap();
            let mut out = Vec::with_capacity(c0.len() + c1.len() - 1);
            for s in &c0[..c0.len() - 1] {
                out.push((w0, s.clone()));
            }
            out.push((
                w0,
                InteractiveRouteSegment {
                    x1: s0.x1,
                    y1: s0.y1,
                    x2: s1.x1,
                    y2: s1.y1,
                },
            ));
            for s in &c1[..c1.len() - 1] {
                out.push((w1, s.clone()));
            }
            out
        } else {
            c0.iter()
                .map(|s| (w0, s.clone()))
                .chain(c1.iter().map(|s| (w1, s.clone())))
                .collect()
        }
    };
    let pair_conflicts = |w0: f64,
                          c0: &[InteractiveRouteSegment],
                          w1: f64,
                          c1: &[InteractiveRouteSegment]|
     -> (bool, bool, bool) {
        let (Some(s0), Some(s1)) = (c0.last(), c1.last()) else {
            return (true, true, false);
        };
        let dot_target = unit_vec(s0.x1 - s0.x2, s0.y1 - s0.y2)
            .zip(unit_vec(s1.x1 - s1.x2, s1.y1 - s1.y2))
            .map(|(a, b)| a.0 * b.0 + a.1 * b.1);
        let acute_at_target = dot_target.is_none_or(|d| d > 1e-3);
        let target_90 = dot_target.is_some_and(|d| d.abs() < 1e-3);
        let min_sep = (w0 + w1) / 2.0 + working.design_rules.min_clearance - 1e-6;
        let mutual_spacing_violation = if can_merge_at_target(w0, c0, w1, c1) {
            let mut chain: Vec<InteractiveRouteSegment> = Vec::with_capacity(c0.len() + c1.len() - 1);
            chain.extend_from_slice(&c0[..c0.len() - 1]);
            chain.push(InteractiveRouteSegment {
                x1: s0.x1,
                y1: s0.y1,
                x2: s1.x1,
                y2: s1.y1,
            });
            chain.extend(c1[..c1.len() - 1].iter().rev().cloned());
            chain.iter().enumerate().any(|(i, a)| {
                chain.iter().enumerate().skip(i + 1).any(|(j, b)| {
                    if segments_collinear_overlap(a, w0, b, w1) {
                        return true;
                    }
                    j > i + 1
                        && segment_segment_distance(
                            (a.x1, a.y1),
                            (a.x2, a.y2),
                            (b.x1, b.y1),
                            (b.x2, b.y2),
                        ) < min_sep
                        && !segment_inside_terminal_copper(
                            &working,
                            pads,
                            net,
                            &trace.layer,
                            (a.x1, a.y1),
                            (a.x2, a.y2),
                        )
                        && !segment_inside_terminal_copper(
                            &working,
                            pads,
                            net,
                            &trace.layer,
                            (b.x1, b.y1),
                            (b.x2, b.y2),
                        )
                })
            })
        } else {
            c0.iter().enumerate().any(|(i, a)| {
                c1.iter().enumerate().any(|(j, b)| {
                    if segments_collinear_overlap(a, w0, b, w1) {
                        return true;
                    }
                    !(i + 1 == c0.len() && j + 1 == c1.len())
                        && segment_segment_distance(
                            (a.x1, a.y1),
                            (a.x2, a.y2),
                            (b.x1, b.y1),
                            (b.x2, b.y2),
                        ) < min_sep
                        && !segment_inside_terminal_copper(
                            &working,
                            pads,
                            net,
                            &trace.layer,
                            (a.x1, a.y1),
                            (a.x2, a.y2),
                        )
                        && !segment_inside_terminal_copper(
                            &working,
                            pads,
                            net,
                            &trace.layer,
                            (b.x1, b.y1),
                            (b.x2, b.y2),
                        )
                })
            })
        };
        (mutual_spacing_violation, acute_at_target, target_90)
    };
    let score_pair = |c0: &[InteractiveRouteSegment],
                      c1: &[InteractiveRouteSegment],
                      target_90: bool|
     -> (usize, usize, usize, usize, i64) {
        let (start0, w0) = active_legs[0];
        let (start1, w1) = active_legs[1];
        let assembled = assemble_dual_leg_segments(w0, c0, w1, c1);
        let acute_fixed = usize::from(acute_at_fixed(&working, start0, w0, c0))
            + usize::from(acute_at_fixed(&working, start1, w1, c1));
        let short_outside = assembled
            .iter()
            .filter(|(_, s)| {
                (s.x2 - s.x1).hypot(s.y2 - s.y1) < SHORT_SEGMENT - 1e-6
                    && !segment_inside_terminal_copper(
                        &working,
                        pads,
                        net,
                        &trace.layer,
                        (s.x1, s.y1),
                        (s.x2, s.y2),
                    )
            })
            .count();
        let bends_90 = internal_90_bends(c0) + internal_90_bends(c1) + usize::from(target_90);
        let total_segs = assembled.len();
        let total_len: f64 = assembled
            .iter()
            .map(|(_, s)| (s.x2 - s.x1).hypot(s.y2 - s.y1))
            .sum();
        (
            acute_fixed,
            short_outside,
            bends_90,
            total_segs,
            (total_len * 1000.0).round() as i64,
        )
    };
    let chosen: Vec<(f64, Vec<InteractiveRouteSegment>)> = if active_legs.is_empty() {
        Vec::new()
    } else if active_legs.len() == 2 {
        let (start0, w0) = active_legs[0];
        let (start1, w1) = active_legs[1];
        let r0 = resolve_leg(start0, w0);
        let r1 = resolve_leg(start1, w1);
        let cands0 = quick_interactive_leg_candidates(&working, pads, &r0);
        let cands1 = quick_interactive_leg_candidates(&working, pads, &r1);
        let mut best_pair: Option<(usize, usize, (usize, usize, usize, usize, i64))> = None;
        for (i0, c0) in cands0.iter().enumerate() {
            for (i1, c1) in cands1.iter().enumerate() {
                let (spacing_bad, acute_target, target_90) = pair_conflicts(w0, c0, w1, c1);
                if spacing_bad || acute_target {
                    continue;
                }
                let key = score_pair(c0, c1, target_90);
                if best_pair.as_ref().is_none_or(|cur| key < cur.2) {
                    best_pair = Some((i0, i1, key));
                }
            }
        }
        let best_detour = if best_pair
            .as_ref()
            .is_some_and(|(_, _, key)| key.0 == 0 && key.1 == 0)
        {
            None
        } else {
            let step = ((w0 + w1) / 2.0 + working.design_rules.min_clearance + 1.0)
                .max(SHORT_SEGMENT + 0.5);
            let dirs = [
                (1.0, 0.0),
                (-1.0, 0.0),
                (0.0, 1.0),
                (0.0, -1.0),
                (1.0, 1.0),
                (1.0, -1.0),
                (-1.0, 1.0),
                (-1.0, -1.0),
            ];
            let mut best: Option<(
                Vec<InteractiveRouteSegment>,
                Vec<InteractiveRouteSegment>,
                (usize, usize, usize, usize, i64),
            )> = None;
            for (detour_idx, other_cands) in [(0usize, &cands1), (1usize, &cands0)] {
                let (start_detour, w_detour) = active_legs[detour_idx];
                let r_detour = if detour_idx == 0 { &r0 } else { &r1 };
                let scene_detour = scene(&working, pads, r_detour);
                let self_min_sep = w_detour + working.design_rules.min_clearance - 1e-6;
                for c_other in other_cands {
                    let Some(s_other) = c_other.last() else {
                        continue;
                    };
                    let Some(u_other) = unit_vec(s_other.x1 - s_other.x2, s_other.y1 - s_other.y2)
                    else {
                        continue;
                    };
                    for &(dx, dy) in &dirs {
                        let u_dir = unit_vec(dx, dy).unwrap();
                        if u_dir.0 * u_other.0 + u_dir.1 * u_other.1 > 1e-3 {
                            continue;
                        }
                        let wp = (target.0 + dx * step, target.1 + dy * step);
                        if crate::leg_through_candidates_with_exempt(
                            &scene_detour,
                            wp,
                            target,
                            vec![vec![wp, target]],
                            |a, b| {
                                segment_inside_terminal_copper(&working, pads, net, &trace.layer, a, b)
                            },
                        )
                        .is_empty()
                        {
                            continue;
                        }
                        let prefixes = crate::quick_leg_candidates_with_exempt(
                            &scene_detour,
                            start_detour,
                            wp,
                            |a, b| {
                                segment_inside_terminal_copper(&working, pads, net, &trace.layer, a, b)
                            },
                        );
                        for prefix in prefixes {
                            let Some(last_p) = prefix.last() else {
                                continue;
                            };
                            let Some(u_prev) = unit_vec(last_p.x1 - wp.0, last_p.y1 - wp.1) else {
                                continue;
                            };
                            let Some(u_app) = unit_vec(target.0 - wp.0, target.1 - wp.1) else {
                                continue;
                            };
                            let dot_wp = u_prev.0 * u_app.0 + u_prev.1 * u_app.1;
                            if dot_wp > 1e-3 {
                                continue;
                            }
                            let mut combined = prefix;
                            if dot_wp < -1.0 + 1e-6 {
                                let last_seg = combined.last_mut().unwrap();
                                last_seg.x2 = target.0;
                                last_seg.y2 = target.1;
                            } else {
                                combined.push(InteractiveRouteSegment {
                                    x1: wp.0,
                                    y1: wp.1,
                                    x2: target.0,
                                    y2: target.1,
                                });
                            }
                            let last_c = combined.last().unwrap();
                            let prior_len = combined.len().saturating_sub(2);
                            if combined[..prior_len].iter().any(|s| {
                                segment_segment_distance(
                                    (s.x1, s.y1),
                                    (s.x2, s.y2),
                                    (last_c.x1, last_c.y1),
                                    (last_c.x2, last_c.y2),
                                ) < self_min_sep
                            }) {
                                continue;
                            }
                            let (cand0, cand1) = if detour_idx == 0 {
                                (&combined, c_other)
                            } else {
                                (c_other, &combined)
                            };
                            let (spacing_bad, acute_target, target_90) =
                                pair_conflicts(w0, cand0, w1, cand1);
                            if spacing_bad || acute_target {
                                continue;
                            }
                            let key = score_pair(cand0, cand1, target_90);
                            if best.as_ref().is_none_or(|cur| key < cur.2) {
                                best = Some((cand0.clone(), cand1.clone(), key));
                            }
                        }
                    }
                }
            }
            best
        };
        let winner = match (best_pair, best_detour) {
            (Some((i0, i1, k_pair)), Some((s0, s1, k_det))) => {
                if k_det < k_pair {
                    Some(vec![(w0, s0), (w1, s1)])
                } else {
                    Some(vec![(w0, cands0[i0].clone()), (w1, cands1[i1].clone())])
                }
            }
            (Some((i0, i1, _)), None) => Some(vec![(w0, cands0[i0].clone()), (w1, cands1[i1].clone())]),
            (None, Some((s0, s1, _))) => Some(vec![(w0, s0), (w1, s1)]),
            (None, None) => None,
        };
        if let Some(legs) = winner {
            legs
        } else {
            let mut best_seq: Option<((usize, usize), Vec<(f64, Vec<InteractiveRouteSegment>)>)> =
                None;
            let mut last_err: Option<String> = None;
            for order in [[0usize, 1usize], [1usize, 0usize]] {
                let mut seq_board = working.clone();
                let mut per_leg: [Option<Vec<InteractiveRouteSegment>>; 2] = [None, None];
                let mut order_ok = true;
                for &idx in &order {
                    let (start, width) = active_legs[idx];
                    let mut resolved = resolve_leg(start, width);
                    let res = if let Some(fast) = quick_interactive_leg(&seq_board, pads, &resolved)
                    {
                        Ok(Some(fast))
                    } else {
                        interactive_route_segments_on(
                            &seq_board,
                            pads,
                            &mut resolved,
                            true,
                            true,
                            max_cells,
                        )
                        .map(|opt| opt.and_then(|(s, complete)| complete.then_some(s)))
                    };
                    match res {
                        Ok(Some(segs))
                            if !segs.is_empty()
                                && (resolved.end.x - target.0).hypot(resolved.end.y - target.1)
                                    < 1e-6 =>
                        {
                            for s in &segs {
                                seq_board.board.traces.push(BoardTrace {
                                    id: next_board_id(&seq_board.board, "drag-trace"),
                                    layer: trace.layer.clone(),
                                    width,
                                    net_name: trace.net_name.clone(),
                                    x1: s.x1,
                                    y1: s.y1,
                                    x2: s.x2,
                                    y2: s.y2,
                                });
                            }
                            per_leg[idx] = Some(segs);
                        }
                        Ok(_) => {
                            last_err = Some(format!(
                                "no clear route to the dragged endpoint for {net}"
                            ));
                            order_ok = false;
                            break;
                        }
                        Err(e) => {
                            if e == SEARCH_LIMIT {
                                return Err(e);
                            }
                            last_err = Some(e);
                            order_ok = false;
                            break;
                        }
                    }
                }
                if order_ok {
                    let s0 = per_leg[0].take().unwrap();
                    let s1 = per_leg[1].take().unwrap();
                    let (spacing_bad, acute_target, _) = pair_conflicts(w0, &s0, w1, &s1);
                    let score = (
                        usize::from(spacing_bad || acute_target),
                        outside_short_segments(&working, pads, net, &trace.layer, &s0)
                            + outside_short_segments(&working, pads, net, &trace.layer, &s1),
                    );
                    if best_seq.as_ref().is_none_or(|(best_score, _)| score < *best_score) {
                        best_seq = Some((score, vec![(w0, s0), (w1, s1)]));
                    }
                    if score.0 == 0 && score.1 == 0 {
                        break;
                    }
                }
            }
            match best_seq {
                Some((_, legs)) => legs,
                None => {
                    return Err(last_err
                        .unwrap_or_else(|| format!("no clear route to the dragged endpoint for {net}")));
                }
            }
        }
    } else {
        let (start, width) = active_legs[0];
        let mut resolved = resolve_leg(start, width);
        let segments = quick_interactive_leg_candidates(&working, pads, &resolved)
            .into_iter()
            .enumerate()
            .min_by_key(|(idx, c)| {
                (
                    usize::from(acute_at_fixed(&working, start, width, c)),
                    outside_short_segments(&working, pads, net, &trace.layer, c),
                    internal_90_bends(c),
                    *idx,
                )
            })
            .map(|(_, c)| c);
        let segments = if let Some(fast) = segments {
            Some(fast)
        } else {
            interactive_route_segments_on(&working, pads, &mut resolved, true, true, max_cells)?
                .and_then(|(s, complete)| complete.then_some(s))
        };
        let Some(segments) = segments.filter(|s| {
            !s.is_empty() && (resolved.end.x - target.0).hypot(resolved.end.y - target.1) < 1e-6
        }) else {
            return Err(format!("no clear route to the dragged endpoint for {net}"));
        };
        vec![(width, segments)]
    };
    let mut emitted: Vec<(f64, InteractiveRouteSegment)> = if chosen.len() == 2 {
        assemble_dual_leg_segments(chosen[0].0, &chosen[0].1, chosen[1].0, &chosen[1].1)
    } else {
        chosen
            .into_iter()
            .flat_map(|(width, segments)| segments.into_iter().map(move |s| (width, s)))
            .collect()
    };
    if let Some(prefix) = preserved_prefix.as_mut() {
        working.board.traces.retain(|t| t.id != prefix.id);
        let split_pt = (prefix.x2, prefix.y2);
        let touching_split: Vec<usize> = emitted
            .iter()
            .enumerate()
            .filter(|(_, (_, s))| {
                (s.x1 - split_pt.0).hypot(s.y1 - split_pt.1) < 1e-6
                    || (s.x2 - split_pt.0).hypot(s.y2 - split_pt.1) < 1e-6
            })
            .map(|(i, _)| i)
            .collect();
        if touching_split.len() == 1 {
            let idx = touching_split[0];
            let (seg_w, seg) = &emitted[idx];
            if (*seg_w - prefix.width).abs() < 1e-6
                && (seg.x1 - split_pt.0).hypot(seg.y1 - split_pt.1) < 1e-6
                && unit_vec(prefix.x2 - prefix.x1, prefix.y2 - prefix.y1)
                    .zip(unit_vec(seg.x2 - seg.x1, seg.y2 - seg.y1))
                    .is_some_and(|(a, b)| a.0 * b.0 + a.1 * b.1 > 1.0 - 1e-4)
            {
                prefix.x2 = seg.x2;
                prefix.y2 = seg.y2;
                emitted.remove(idx);
            }
        }
    }
    let mut output = Vec::new();
    if let Some(mut prefix) = preserved_prefix {
        prefix.id = next_board_id(&working.board, "drag-trace");
        working.board.traces.push(prefix.clone());
        operations.push(ChangeSetOperation::AddTrace {
            trace: prefix.clone(),
        });
        output.push(prefix);
    }
    for (width, segment) in emitted {
        let replacement = BoardTrace {
            id: next_board_id(&working.board, "drag-trace"),
            layer: trace.layer.clone(),
            width,
            net_name: trace.net_name.clone(),
            x1: segment.x1,
            y1: segment.y1,
            x2: segment.x2,
            y2: segment.y2,
        };
        working.board.traces.push(replacement.clone());
        operations.push(ChangeSetOperation::AddTrace {
            trace: replacement.clone(),
        });
        output.push(replacement);
    }
    if output.is_empty() {
        return Err("endpoint route is empty".into());
    }
    Ok(Candidate {
        traces: output,
        removed_trace_ids: removed,
        operations,
        quick_legs: 0,
    })
}
pub fn validate(project: &Project, request: &DragRouteRequest) -> Result<(), String> {
    if request.traces.is_empty()
        || request.traces.len() > 64
        || ![
            request.grab_x,
            request.grab_y,
            request.cursor_x,
            request.cursor_y,
        ]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err("invalid drag route request".into());
    }
    let mut ids = BTreeSet::new();
    for input in &request.traces {
        if !ids.insert(input.id.clone()) {
            return Err("duplicate trace id".into());
        }
        let Some(saved) = project.board.traces.iter().find(|t| t.id == input.id) else {
            return Err("trace no longer exists".into());
        };
        if saved.layer != input.layer
            || saved.net_name != input.net_name
            || saved.width != input.width
            || saved.x1 != input.x1
            || saved.y1 != input.y1
            || saved.x2 != input.x2
            || saved.y2 != input.y2
            || saved.net_name.is_none()
        {
            return Err("trace changed since drag started".into());
        }
    }
    let Some(picked) = request.traces.iter().find(|t| t.id == request.picked_id) else {
        return Err("picked trace is not selected".into());
    };
    let (vx, vy) = (picked.x2 - picked.x1, picked.y2 - picked.y1);
    let len2 = vx * vx + vy * vy;
    if len2 < 1e-10 || !copper_layers(project.board.layer_count).contains(&picked.layer) {
        return Err("selected trace is not routable copper".into());
    }
    Ok(())
}
pub fn compute(
    project: &Project,
    pads: &[BoardPad],
    request: &DragRouteRequest,
    max_cells: Option<usize>,
) -> Result<Candidate, String> {
    validate(project, request)?;
    let ids: BTreeSet<String> = request.traces.iter().map(|t| t.id.clone()).collect();
    let picked = request
        .traces
        .iter()
        .find(|t| t.id == request.picked_id)
        .unwrap();
    let (vx, vy) = (picked.x2 - picked.x1, picked.y2 - picked.y1);
    let len2 = vx * vx + vy * vy;
    let fraction = (((request.grab_x - picked.x1) * vx + (request.grab_y - picked.y1) * vy) / len2)
        .clamp(0.0, 1.0);
    let delta = (
        request.cursor_x - request.grab_x,
        request.cursor_y - request.grab_y,
    );
    if request.drag_endpoint.is_some() {
        return endpoint_drag(project, request, picked, pads, max_cells);
    }
    let mut operations: Vec<ChangeSetOperation> = request
        .traces
        .iter()
        .map(|trace| ChangeSetOperation::RemoveTrace {
            trace_id: trace.id.clone(),
        })
        .collect();
    let mut working = project.clone();
    working.board.traces.retain(|t| !ids.contains(&t.id));
    let mut output = Vec::new();
    let mut quick_legs = 0usize;
    for trace in &request.traces {
        let (tx, ty) = (trace.x2 - trace.x1, trace.y2 - trace.y1);
        let norm = tx.hypot(ty);
        if trace.layer != picked.layer
            || norm < 1e-5
            || (vx * ty - vy * tx).abs() > 1e-5 * len2.sqrt() * norm
        {
            return Err("select parallel traces on the same layer".into());
        }
        let t = if vx * tx + vy * ty >= 0.0 {
            fraction
        } else {
            1.0 - fraction
        };
        let along_delta = (delta.0 * tx + delta.1 * ty) / (norm * norm);
        let perp_delta = (delta.0 - along_delta * tx, delta.1 - along_delta * ty);
        let waypoint = (
            trace.x1 + t * tx + perp_delta.0,
            trace.y1 + t * ty + perp_delta.1,
        );
        let net = trace.net_name.as_ref().unwrap();
        let mut left = drag_sliding_chain(project, pads, &ids, trace, (trace.x1, trace.y1), delta);
        let mut right = drag_sliding_chain(project, pads, &ids, trace, (trace.x2, trace.y2), delta);
        if left
            .as_ref()
            .zip(right.as_ref())
            .is_some_and(|(a, b)| a.0.iter().any(|t| b.0.iter().any(|u| u.id == t.id)))
        {
            left = None;
            right = None;
        }
        let translated = (
            (trace.x1 + perp_delta.0, trace.y1 + perp_delta.1),
            (trace.x2 + perp_delta.0, trace.y2 + perp_delta.1),
        );
        let moved = (
            left.as_ref().map_or(translated.0, |p| p.2),
            right.as_ref().map_or(translated.1, |p| p.2),
        );
        let signed_len = ((moved.1 .0 - moved.0 .0) * tx + (moved.1 .1 - moved.0 .1) * ty) / norm;
        if request.traces.len() == 1 && signed_len < SHORT_SEGMENT - 1e-6 {
            if let (Some(l), Some(r)) = (left.as_ref(), right.as_ref()) {
                if try_collapse_short_middle(
                    &mut working,
                    pads,
                    &mut operations,
                    &mut output,
                    trace,
                    l,
                    r,
                ) {
                    continue;
                }
            }
        }
        // Keep the moved segment only when it preserves the original direction.
        if signed_len <= 1e-6 {
            left = None;
            right = None;
        }
        for neighbour in [left.as_ref(), right.as_ref()].into_iter().flatten() {
            for old in &neighbour.0 {
                if !working.board.traces.iter().any(|t| t.id == old.id) {
                    return Err("adjacent track is shared by dragged members".into());
                }
                working.board.traces.retain(|t| t.id != old.id);
                operations.push(ChangeSetOperation::RemoveTrace {
                    trace_id: old.id.clone(),
                });
            }
        }
        // Prefer translating the entire selected segment. If an obstacle blocks
        // its ends, retain the longest clear straight portion around the grab
        // point and let the two connecting legs route around that obstacle.
        let layers = working.board.layer_count.clamp(2, 20);
        let outline = board_outline_polygon(&working.board);
        let edge = trace.width / 2.0 + working.design_rules.min_edge_clearance;
        let middle_clear = |middle_start: (f64, f64), middle_end: (f64, f64)| {
            let middle_route = ResolvedInteractiveRoute {
                net_name: net.clone(),
                layer: trace.layer.clone(),
                width: trace.width,
                start: InteractiveRoutePoint {
                    x: middle_start.0,
                    y: middle_start.1,
                },
                end: InteractiveRoutePoint {
                    x: middle_end.0,
                    y: middle_end.1,
                },
                endpoint_pad_centres: Vec::new(),
            };
            let keepouts = CopperKeepouts::collect(
                &working,
                pads,
                &middle_route,
                layer_index(&trace.layer, layers),
                layers,
            );
            let outline_clear = outline.as_ref().is_none_or(|poly| {
                point_in_polygon(middle_start.0, middle_start.1, poly)
                    && point_in_polygon(middle_end.0, middle_end.1, poly)
                    && (0..poly.len()).all(|i| {
                        let p = poly[i];
                        let q = poly[(i + 1) % poly.len()];
                        segment_segment_distance(
                            middle_start,
                            middle_end,
                            (p[0], p[1]),
                            (q[0], q[1]),
                        ) >= edge - 1e-6
                    })
            });
            let length = (middle_end.0 - middle_start.0).hypot(middle_end.1 - middle_start.1);
            let own_clear = working
                .board
                .traces
                .iter()
                .filter(|old| {
                    old.layer == trace.layer && old.net_name.as_deref() == Some(net.as_str())
                })
                .all(|old| {
                    let radius = (old.width + trace.width) / 2.0;
                    if segment_segment_distance(
                        middle_start,
                        middle_end,
                        (old.x1, old.y1),
                        (old.x2, old.y2),
                    ) >= radius - 1e-6
                    {
                        return true;
                    }
                    let da = point_segment_distance(middle_start.0, middle_start.1, old);
                    let db = point_segment_distance(middle_end.0, middle_end.1, old);
                    let trim = (2.0 * radius + 1.0).min(length);
                    let from = if da <= radius + 1e-6 { trim } else { 0.0 };
                    let to = if db <= radius + 1e-6 { trim } else { 0.0 };
                    if from == 0.0 && to == 0.0 {
                        return false;
                    }
                    if from + to >= length {
                        let a_departs_cleanly = from > 0.0
                            && da <= radius + 1e-6
                            && db >= length - da - 1e-3
                            && db > da + 1e-6;
                        let b_departs_cleanly = to > 0.0
                            && db <= radius + 1e-6
                            && da >= length - db - 1e-3
                            && da > db + 1e-6;
                        return a_departs_cleanly ^ b_departs_cleanly;
                    }
                    let u = (middle_end.0 - middle_start.0, middle_end.1 - middle_start.1);
                    let a = (
                        middle_start.0 + u.0 * from / length,
                        middle_start.1 + u.1 * from / length,
                    );
                    let b = (
                        middle_end.0 - u.0 * to / length,
                        middle_end.1 - u.1 * to / length,
                    );
                    segment_segment_distance(a, b, (old.x1, old.y1), (old.x2, old.y2))
                        >= radius - 1e-6
                });
            keepouts.segment_is_clear(middle_start, middle_end) && outline_clear && own_clear
        };
        let full = (
            left.as_ref().map_or(translated.0, |p| p.2),
            right.as_ref().map_or(translated.1, |p| p.2),
        );
        let full_vec = (full.1 .0 - full.0 .0, full.1 .1 - full.0 .1);
        let full_len2 = full_vec.0 * full_vec.0 + full_vec.1 * full_vec.1;
        let anchor = if full_len2 > 1e-10 {
            let s = (((waypoint.0 - full.0 .0) * full_vec.0
                + (waypoint.1 - full.0 .1) * full_vec.1)
                / full_len2)
                .clamp(0.0, 1.0);
            (full.0 .0 + s * full_vec.0, full.0 .1 + s * full_vec.1)
        } else {
            waypoint
        };
        let mut fallback_halves = Vec::with_capacity(4);
        if norm >= SHORT_SEGMENT {
            fallback_halves.push((SHORT_SEGMENT / 2.0) / norm);
        }
        fallback_halves.extend([0.375, 0.2, 0.05]);
        let fallbacks: Vec<((f64, f64), (f64, f64))> = fallback_halves
            .into_iter()
            .filter(|half| {
                half * 2.0 * norm >= SHORT_SEGMENT - 1e-6 || norm < SHORT_SEGMENT - 1e-6
            })
            .map(|half| {
                (
                    (anchor.0 - half * tx, anchor.1 - half * ty),
                    (anchor.0 + half * tx, anchor.1 + half * ty),
                )
            })
            .collect();
        let Some((middle_start, middle_end)) = std::iter::once(full)
            .chain(fallbacks)
            .find(|(start, end)| middle_clear(*start, *end))
        else {
            return Err(format!("no clear dragged segment for {net}"));
        };
        let middle = BoardTrace {
            id: next_board_id(&working.board, "drag-trace"),
            layer: trace.layer.clone(),
            width: trace.width,
            net_name: trace.net_name.clone(),
            x1: middle_start.0,
            y1: middle_start.1,
            x2: middle_end.0,
            y2: middle_end.1,
        };
        working.board.traces.push(middle.clone());
        operations.push(ChangeSetOperation::AddTrace {
            trace: middle.clone(),
        });
        let middle_index = output.len();
        output.push(middle);
        for (start, target, leg_width, reuse, slid_collinear) in [
            (
                left.as_ref().map_or((trace.x1, trace.y1), |p| p.1),
                middle_start,
                left.as_ref().map_or(trace.width, |p| p.3),
                left.as_ref().is_some_and(|p| {
                    p.4 && (p.2 .0 - middle_start.0).hypot(p.2 .1 - middle_start.1) < 1e-6
                }),
                left.as_ref()
                    .is_some_and(|p| (p.2 .0 - middle_start.0).hypot(p.2 .1 - middle_start.1) < 1e-6),
            ),
            (
                right.as_ref().map_or((trace.x2, trace.y2), |p| p.1),
                middle_end,
                right.as_ref().map_or(trace.width, |p| p.3),
                right.as_ref().is_some_and(|p| {
                    p.4 && (p.2 .0 - middle_end.0).hypot(p.2 .1 - middle_end.1) < 1e-6
                }),
                right
                    .as_ref()
                    .is_some_and(|p| (p.2 .0 - middle_end.0).hypot(p.2 .1 - middle_end.1) < 1e-6),
            ),
        ] {
            if (start.0 - target.0).hypot(start.1 - target.1) < 1e-6 {
                continue;
            }
            let start_pad = pads.iter().find(|p| {
                p.net.as_deref() == Some(net.as_str())
                    && (p.cx - start.0).hypot(p.cy - start.1) < 1e-6
            });
            let mut resolved = ResolvedInteractiveRoute {
                net_name: net.clone(),
                layer: trace.layer.clone(),
                width: leg_width,
                start: InteractiveRoutePoint {
                    x: start.0,
                    y: start.1,
                },
                end: InteractiveRoutePoint {
                    x: target.0,
                    y: target.1,
                },
                endpoint_pad_centres: start_pad.map(|p| vec![(p.cx, p.cy)]).unwrap_or_default(),
            };
            // This is a strict subsegment of already-valid copper, so keep its
            // exact shape instead of introducing grid-snap elbows and stubs.
            let mut segments = if reuse {
                vec![InteractiveRouteSegment {
                    x1: start.0,
                    y1: start.1,
                    x2: target.0,
                    y2: target.1,
                }]
            } else if let Some(direct) = slid_collinear
                .then(|| {
                    crate::leg_through_candidates_with_exempt(
                        &scene(&working, pads, &resolved),
                        start,
                        target,
                        vec![vec![start, target]],
                        |a, b| segment_inside_terminal_copper(&working, pads, net, &trace.layer, a, b),
                    )
                    .into_iter()
                    .next()
                })
                .flatten()
            {
                quick_legs += 1;
                direct
            } else if let Some(fast) = quick_interactive_leg(&working, pads, &resolved) {
                quick_legs += 1;
                fast
            } else {
                let Some((searched, true)) = interactive_route_segments_on(
                    &working,
                    pads,
                    &mut resolved,
                    true,
                    true,
                    max_cells,
                )?
                else {
                    return Err(format!(
                        "no clear route for {net} through the dragged point"
                    ));
                };
                searched
            };
            if segments.is_empty()
                || (resolved.end.x - target.0).hypot(resolved.end.y - target.1) > 1e-6
            {
                return Err(format!("route for {net} cannot reach the dragged point"));
            }
            // A grid connector can land just inside the dragged middle, then
            // retrace to its off-grid endpoint. Trim both to the shared vertex
            // before assigning IDs, so native DRC never sees contained copper.
            if (leg_width - trace.width).abs() < 1e-9
                && trim_middle_retrace(&mut output[middle_index], &mut segments)
            {
                let revised = &output[middle_index];
                if let Some(saved) = working.board.traces.iter_mut().find(|t| t.id == revised.id) {
                    *saved = revised.clone();
                }
                for operation in &mut operations {
                    if let ChangeSetOperation::AddTrace { trace } = operation {
                        if trace.id == revised.id {
                            *trace = revised.clone();
                        }
                    }
                }
            }
            for segment in segments {
                let replacement = BoardTrace {
                    id: next_board_id(&working.board, "drag-trace"),
                    layer: trace.layer.clone(),
                    width: leg_width,
                    net_name: trace.net_name.clone(),
                    x1: segment.x1,
                    y1: segment.y1,
                    x2: segment.x2,
                    y2: segment.y2,
                };
                working.board.traces.push(replacement.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: replacement.clone(),
                });
                output.push(replacement);
            }
        }
    }
    let removed_trace_ids = operations
        .iter()
        .filter_map(|op| match op {
            ChangeSetOperation::RemoveTrace { trace_id } => Some(trace_id.clone()),
            _ => None,
        })
        .collect();
    Ok(Candidate {
        traces: output,
        removed_trace_ids,
        operations,
        quick_legs,
    })
}
