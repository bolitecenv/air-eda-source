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
fn quick_interactive_leg(
    project: &Project,
    pads: &[BoardPad],
    r: &ResolvedInteractiveRoute,
) -> Option<Vec<InteractiveRouteSegment>> {
    crate::quick_leg(
        &scene(project, pads, r),
        (r.start.x, r.start.y),
        (r.end.x, r.end.y),
    )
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
    let start_is_pad = r
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - start.0).hypot(y - start.1) < 1e-6);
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
        end_is_pad: false,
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
        .any(|t| {
            segment_segment_distance(inner_a, inner_b, (t.x1, t.y1), (t.x2, t.y2))
                < (t.width + other.width) / 2.0 - 1e-6
        })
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
    let origin = (trace.x1 + delta.0, trace.y1 + delta.1);
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let mut node = join;
    let mut previous = trace.id.as_str();
    let mut removed: Vec<BoardTrace> = Vec::new();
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
            if (-1e-6..=1.0 + 1e-6).contains(&s) {
                let target = (origin.0 + along * tx, origin.1 + along * ty);
                removed.push(next.clone());
                return Some((removed, far, target, next.width, true));
            }
        }
        removed.push(next.clone());
        node = far;
        previous = &next.id;
    }
    drag_sliding_neighbour(project, pads, selected, trace, join, delta).map(|(old, far, target)| {
        let width = old.width;
        (vec![old], far, target, width, false)
    })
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
    let mut neighbour: Option<(&BoardTrace, (f64, f64))> = None;
    if !anchored && touching.len() == 1 {
        let other = touching[0];
        let far = if (other.x1 - join.0).hypot(other.y1 - join.1) < 1e-6 {
            Some((other.x2, other.y2))
        } else if (other.x2 - join.0).hypot(other.y2 - join.1) < 1e-6 {
            Some((other.x1, other.y1))
        } else {
            None
        };
        if let Some(far) = far {
            let length = (far.0 - join.0).hypot(far.1 - join.1);
            if length > 1e-5 {
                let trim = (2.0 * other.width + 1.0).min(length / 3.0);
                let a = (
                    join.0 + (far.0 - join.0) * trim / length,
                    join.1 + (far.1 - join.1) * trim / length,
                );
                let b = (
                    far.0 - (far.0 - join.0) * trim / length,
                    far.1 - (far.1 - join.1) * trim / length,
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
                    .any(|t| {
                        segment_segment_distance(a, b, (t.x1, t.y1), (t.x2, t.y2))
                            < (t.width + other.width) / 2.0 - 1e-6
                    });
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
    let mut operations: Vec<ChangeSetOperation> = removed
        .iter()
        .map(|id| ChangeSetOperation::RemoveTrace {
            trace_id: id.clone(),
        })
        .collect();
    let mut legs = vec![(fixed, trace.width)];
    if let Some((other, far)) = neighbour {
        legs.push((far, other.width));
    } else if anchored || !touching.is_empty() {
        legs.push((join, trace.width));
    }
    let mut output = Vec::new();
    for (start, width) in legs {
        if (start.0 - target.0).hypot(start.1 - target.1) < 1e-6 {
            continue;
        }
        let centres = pads
            .iter()
            .filter(|p| {
                p.net.as_deref() == Some(net)
                    && pad_supports_layer(p, &trace.layer)
                    && p.land().point_sdf(start.0, start.1) <= width / 2.0 + 1e-6
            })
            .map(|p| (p.cx, p.cy))
            .collect();
        let mut resolved = ResolvedInteractiveRoute {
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
        };
        let segments = if let Some(fast) = quick_interactive_leg(&working, pads, &resolved) {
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
        for segment in segments {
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
        let waypoint = (trace.x1 + t * tx + delta.0, trace.y1 + t * ty + delta.1);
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
            (trace.x1 + delta.0, trace.y1 + delta.1),
            (trace.x2 + delta.0, trace.y2 + delta.1),
        );
        let moved = (
            left.as_ref().map_or(translated.0, |p| p.2),
            right.as_ref().map_or(translated.1, |p| p.2),
        );
        // The selected point must remain strictly inside the moved segment.
        let projection =
            |p: (f64, f64)| ((p.0 - waypoint.0) * tx + (p.1 - waypoint.1) * ty) / (norm * norm);
        if projection(moved.0) >= -1e-6 || projection(moved.1) <= 1e-6 {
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
                    let trim = 2.0 * radius + 1.0;
                    if 2.0 * trim >= length {
                        return false;
                    }
                    let u = (middle_end.0 - middle_start.0, middle_end.1 - middle_start.1);
                    let a = (
                        middle_start.0 + u.0 * trim / length,
                        middle_start.1 + u.1 * trim / length,
                    );
                    let b = (
                        middle_end.0 - u.0 * trim / length,
                        middle_end.1 - u.1 * trim / length,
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
        let Some((middle_start, middle_end)) = std::iter::once(full)
            .chain([0.375, 0.2, 0.05].into_iter().map(|half| {
                (
                    (waypoint.0 - half * tx, waypoint.1 - half * ty),
                    (waypoint.0 + half * tx, waypoint.1 + half * ty),
                )
            }))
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
        for (start, target, leg_width, reuse) in [
            (
                left.as_ref().map_or((trace.x1, trace.y1), |p| p.1),
                middle_start,
                left.as_ref().map_or(trace.width, |p| p.3),
                left.as_ref().is_some_and(|p| {
                    p.4 && (p.2 .0 - middle_start.0).hypot(p.2 .1 - middle_start.1) < 1e-6
                }),
            ),
            (
                right.as_ref().map_or((trace.x2, trace.y2), |p| p.1),
                middle_end,
                right.as_ref().map_or(trace.width, |p| p.3),
                right.as_ref().is_some_and(|p| {
                    p.4 && (p.2 .0 - middle_end.0).hypot(p.2 .1 - middle_end.1) < 1e-6
                }),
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

/// Remove only terminal retraces contained in the newly generated middle.
/// Both retained chains end at the same exact vertex; existing copper is untouched.
fn trim_middle_retrace(
    middle: &mut BoardTrace,
    segments: &mut Vec<InteractiveRouteSegment>,
) -> bool {
    let mut changed = false;
    while let Some(last) = segments.last() {
        let at_start = (last.x2 - middle.x1).hypot(last.y2 - middle.y1) < 1e-7;
        let at_end = (last.x2 - middle.x2).hypot(last.y2 - middle.y2) < 1e-7;
        if (!at_start && !at_end) || point_segment_distance(last.x1, last.y1, middle) > 1e-7 {
            break;
        }
        let (opposite_x, opposite_y) = if at_start {
            (middle.x2, middle.y2)
        } else {
            (middle.x1, middle.y1)
        };
        if (last.x1 - opposite_x).hypot(last.y1 - opposite_y) < 1e-6 {
            break;
        }
        if at_start {
            middle.x1 = last.x1;
            middle.y1 = last.y1;
        } else {
            middle.x2 = last.x1;
            middle.y2 = last.y1;
        }
        segments.pop();
        changed = true;
    }
    changed
}
