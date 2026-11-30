//! Shared bus candidate generation. Native callbacks retain connectivity and DRC gates.
use crate::{
    drag::{BoardPad, Project},
    interactive::{Leg, Point},
    layers::{copper_layers, layer_index},
    OwnCopper, Scene,
};
use core_rs::{BoardTrace, ChangeSetOperation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
const SEARCH_LIMIT: &str = "browser bus search limit exceeded";
#[derive(Clone, Serialize, Deserialize)]
pub struct Pad {
    #[serde(flatten)]
    pub geometry: BoardPad,
    pub component_id: String,
    pub component_path: Option<String>,
    pub pin: String,
}
impl std::ops::Deref for Pad {
    type Target = BoardPad;
    fn deref(&self) -> &BoardPad {
        &self.geometry
    }
}
impl Pad {
    fn land(&self) -> crate::land::Land {
        self.geometry.land
    }
    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            self.component_path.as_deref().unwrap_or(&self.component_id),
            self.pin.trim()
        )
    }
}
fn pad_supports_layer(p: &Pad, layer: &str) -> bool {
    crate::endpoints::supports_layer(&p.side, p.plated, layer)
}
fn pad_matches_source(p: &Pad, s: &BusRouteSource) -> bool {
    p.component_id == s.component_id
        && p.pin.trim() == s.pin.trim()
        && s.component_path
            .as_deref()
            .is_none_or(|path| p.component_path.as_deref() == Some(path))
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Member {
    pub net_name: String,
    pub tip_trace_id: String,
    pub end_x: f64,
    pub end_y: f64,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub traces: Vec<BoardTrace>,
    pub members: Vec<Member>,
    #[serde(skip)]
    pub operations: Vec<ChangeSetOperation>,
}
pub struct Lane {
    pub ids: Vec<String>,
    pub source_index: usize,
    pub start_pad_key: Option<String>,
    pub end_pad_key: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Preview {
    pub traces: Vec<BoardTrace>,
    pub members: Vec<Member>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub engine_build: String,
    pub project: Project,
    pub pads: Vec<Pad>,
    pub bus_request: BusRouteRequest,
}
impl Snapshot {
    pub fn preview(&self, x: f64, y: f64) -> Option<Preview> {
        if self.engine_build != crate::ENGINE_BUILD || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let mut request = self.bus_request.clone();
        request.end_x = x;
        request.end_y = y;
        match compute(
            &self.project,
            &self.pads,
            &request,
            Some(500_000),
            |_, _| true,
            |_| Ok(()),
        ) {
            Ok(c) => Some(Preview {
                traces: c.traces,
                members: c.members,
                error: None,
            }),
            Err(e) if e == SEARCH_LIMIT => None,
            Err(e) => Some(Preview {
                traces: vec![],
                members: vec![],
                error: Some(e),
            }),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct BusRouteSource {
    pub component_id: String,
    pub component_path: Option<String>,
    pub pin: String,
    pub net_name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub tip_trace_id: Option<String>,
    /// The member continues from this via (placed by a bus layer change), so
    /// it may leave on any copper layer.
    #[serde(default)]
    pub start_via_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BusRouteRequest {
    pub sources: Vec<BusRouteSource>,
    pub layer: String,
    pub end_x: f64,
    pub end_y: f64,
    pub destination_pad: bool,
}

pub fn compute(
    project: &Project,
    pads: &[Pad],
    request: &BusRouteRequest,
    max_cells: Option<usize>,
    mut validate_lane: impl FnMut(&Project, &Lane) -> bool,
    mut accept: impl FnMut(&Candidate) -> Result<(), String>,
) -> Result<Candidate, String> {
    if request.sources.len() < 2
        || request.sources.len() > 32
        || !request.end_x.is_finite()
        || !request.end_y.is_finite()
    {
        return Err("invalid bus route request".into());
    }
    if !copper_layers(project.board.layer_count).contains(&request.layer) {
        return Err("invalid copper layer".into());
    }
    let mut nets = BTreeSet::new();
    // A bus that ends on pads goes to the part whose pad was clicked: each
    // member to its own net's pad there, whatever that part's pin pitch and
    // order. Requiring the destination pads to sit at the sources' pitch (a
    // pure translation) could not take a 0.5 mm MCU to a 0.8 mm memory.
    // The clicked pad may belong to any member, not only the first.
    let lead_destination = if request.destination_pad {
        pads.iter().find(|p| {
            pad_supports_layer(p, &request.layer)
                && p.land().point_sdf(request.end_x, request.end_y) <= 1e-6
                && request
                    .sources
                    .iter()
                    .any(|s| p.net.as_deref() == Some(s.net_name.as_str()))
        })
    } else {
        None
    };
    let lead_index = lead_destination
        .and_then(|pad| {
            request
                .sources
                .iter()
                .position(|s| pad.net.as_deref() == Some(s.net_name.as_str()))
        })
        .unwrap_or(0);
    let delta = (
        request.end_x - request.sources[lead_index].x,
        request.end_y - request.sources[lead_index].y,
    );
    // A leg into free space ends its members in a row across the direction of
    // travel, the first member at the pointer and the rest beside it at the
    // bus's own spacing. Moving every member by the pointer's offset kept the
    // old row's orientation, so a bus that turned a corner arrived with its
    // tips strung out along the new direction instead of side by side.
    let row_targets: Option<Vec<(f64, f64)>> =
        if request.destination_pad || delta.0.hypot(delta.1) < 1e-6 {
            None
        } else {
            let eighth = std::f64::consts::FRAC_PI_4;
            let angle = (delta.1.atan2(delta.0) / eighth).round() * eighth;
            let d = (angle.cos(), angle.sin());
            let n = (-d.1, d.0);
            // How the members have been travelling, to keep the inside of a turn inside.
            let mut heading = (0.0, 0.0);
            for source in &request.sources {
                if source.start_via_id.is_some() {
                    continue;
                }
                let tip = source
                    .tip_trace_id
                    .as_ref()
                    .and_then(|id| project.board.traces.iter().find(|t| &t.id == id));
                if let Some(tip) = tip {
                    let (hx, hy) = bus_tip_heading(&project.board.traces, tip);
                    heading = (heading.0 + hx, heading.1 + hy);
                }
            }
            // The old heading, snapped to the eight routing directions: a tip's
            // first segment can carry a half-step jog, and that tilt must not
            // creep into the new spacing as a sub-grid offset.
            let old = if heading.0.hypot(heading.1) > 1e-6 {
                let a = (heading.1.atan2(heading.0) / eighth).round() * eighth;
                (a.cos(), a.sin())
            } else {
                d
            };
            let old_across = (-old.1, old.0);
            let turn = old.0 * n.0 + old.1 * n.1;
            let members = request.sources.len();
            // Order: across the new direction, with members further along the old
            // direction on the inside of the turn.
            let key: Vec<f64> = request
                .sources
                .iter()
                .map(|s| (s.x * n.0 + s.y * n.1) - turn * (s.x * d.0 + s.y * d.1))
                .collect();
            let mut ranked: Vec<usize> = (0..members).collect();
            ranked.sort_by(|a, b| key[*a].total_cmp(&key[*b]).then(a.cmp(b)));
            // Spacing: the bus's own pitch, measured across the way it was going.
            let mut offset = vec![0.0; members];
            for k in 1..members {
                let (a, b) = (ranked[k - 1], ranked[k]);
                let (sa, sb) = (&request.sources[a], &request.sources[b]);
                let pitch = ((sb.x - sa.x) * old_across.0 + (sb.y - sa.y) * old_across.1).abs();
                let closest = (sa.width + sb.width) / 2.0 + project.design_rules.min_clearance;
                offset[b] = offset[a] + pitch.max(closest);
            }
            let lead_lateral = request.end_x * n.0 + request.end_y * n.1;
            let along = request.end_x * d.0 + request.end_y * d.1;
            Some(
                (0..members)
                    .map(|i| {
                        let lateral = lead_lateral + offset[i] - offset[0];
                        (d.0 * along + n.0 * lateral, d.1 * along + n.1 * lateral)
                    })
                    .collect(),
            )
        };
    let mut endpoints = Vec::new();
    for source in &request.sources {
        if !nets.insert(source.net_name.clone())
            || ![source.x, source.y, source.width]
                .iter()
                .all(|v| v.is_finite())
            || source.width < project.design_rules.min_track_width
        {
            return Err("invalid or duplicate bus member".into());
        }
        let start_pad = if let Some(via_id) = &source.start_via_id {
            if !project.board.vias.iter().any(|v| {
                &v.id == via_id
                    && v.net_name.as_deref() == Some(source.net_name.as_str())
                    && (v.x - source.x).hypot(v.y - source.y) < 1e-6
            }) {
                return Err("bus start via changed".into());
            }
            None
        } else if let Some(tip) = &source.tip_trace_id {
            if !project.board.traces.iter().any(|t| {
                &t.id == tip
                    && t.net_name.as_deref() == Some(&source.net_name)
                    && t.layer == request.layer
                    && (t.x2 - source.x).hypot(t.y2 - source.y) < 1e-6
            }) {
                return Err("bus continuation changed".into());
            }
            None
        } else {
            let Some(pad) = pads.iter().find(|p| {
                pad_matches_source(p, source)
                    && p.net.as_deref() == Some(&source.net_name)
                    && pad_supports_layer(p, &request.layer)
                    && (p.cx - source.x).hypot(p.cy - source.y) < 1e-6
            }) else {
                return Err("bus source pad changed".into());
            };
            Some(pad)
        };
        let translated = (source.x + delta.0, source.y + delta.1);
        let end_pad = if request.destination_pad {
            let candidate = |p: &&Pad| {
                p.net.as_deref() == Some(source.net_name.as_str())
                    && pad_supports_layer(p, &request.layer)
                    && start_pad.is_none_or(|s| !std::ptr::eq(s, *p))
            };
            // The pad the translated lane lands on, as before; otherwise this
            // net's pad on the clicked part.
            let found = pads
                .iter()
                .filter(candidate)
                .find(|p| p.land().point_sdf(translated.0, translated.1) <= 1e-6)
                .or_else(|| {
                    lead_destination.and_then(|lead| {
                        pads.iter().filter(candidate).find(|p| {
                            p.component_id == lead.component_id
                                && p.component_path == lead.component_path
                        })
                    })
                });
            let Some(pad) = found else {
                return Err(format!(
                    "no matching destination pad for {}",
                    source.net_name
                ));
            };
            Some(pad)
        } else {
            None
        };
        // A lane that fans in ends on its pad's centre.
        let target = match (end_pad, &row_targets) {
            (Some(pad), _) if pad.land().point_sdf(translated.0, translated.1) > 1e-6 => {
                (pad.cx, pad.cy)
            }
            (None, Some(row)) => row[endpoints.len()],
            _ => translated,
        };
        endpoints.push((start_pad, end_pad, target));
    }
    let mut last_error = String::from("no clear bus route");
    for reverse in [false, true] {
        let mut working = project.clone();
        let mut operations = Vec::new();
        let mut output = Vec::new();
        let mut members = Vec::new();
        let indices: Vec<usize> = if reverse {
            (0..request.sources.len()).rev().collect()
        } else {
            (0..request.sources.len()).collect()
        };
        let mut failed = false;
        for index in indices {
            let source = &request.sources[index];
            let (start_pad, end_pad, target) = endpoints[index];
            let mut centres = Vec::new();
            if let Some(p) = start_pad {
                centres.push((p.cx, p.cy));
            }
            if let Some(p) = end_pad {
                centres.push((p.cx, p.cy));
            }
            let mut resolved = ResolvedInteractiveRoute {
                net_name: source.net_name.clone(),
                layer: request.layer.clone(),
                width: source.width,
                start: Point {
                    x: source.x,
                    y: source.y,
                },
                end: Point {
                    x: target.0,
                    y: target.1,
                },
                end_is_pad: end_pad.is_some(),
                endpoint_pad_centres: centres,
                end_on_copper: true,
            };
            // Each member first tries a lane that nests beside the members
            // already laid, then the usual short paths and search.
            let mut segments = quick_leg_through(
                &working,
                pads,
                &resolved,
                bus_lane_candidates((source.x, source.y), target),
            );
            if segments.is_none() {
                segments = quick_interactive_leg(&working, pads, &resolved);
            }
            if segments.is_none() {
                segments = interactive_route_segments_on(&working, pads, &mut resolved, max_cells)?
                    .and_then(|(s, complete)| complete.then_some(s));
            }
            let Some(segments) = segments.filter(|s| {
                !s.is_empty() && (resolved.end.x - target.0).hypot(resolved.end.y - target.1) < 1e-6
            }) else {
                last_error = format!("no clear route for {}", source.net_name);
                failed = true;
                break;
            };
            let mut lane_ids = Vec::new();
            for segment in segments {
                let trace = BoardTrace {
                    id: crate::drag::next_copper_id(
                        &working.board.traces,
                        &working.board.vias,
                        "bus-trace",
                    ),
                    layer: request.layer.clone(),
                    width: source.width,
                    net_name: Some(source.net_name.clone()),
                    x1: segment.x1,
                    y1: segment.y1,
                    x2: segment.x2,
                    y2: segment.y2,
                };
                lane_ids.push(trace.id.clone());
                working.board.traces.push(trace.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: trace.clone(),
                });
                output.push(trace);
            }
            if !validate_lane(
                &working,
                &Lane {
                    ids: lane_ids.clone(),
                    source_index: index,
                    start_pad_key: start_pad.map(Pad::key),
                    end_pad_key: end_pad.map(Pad::key),
                },
            ) {
                last_error = format!(
                    "route for {} does not connect its endpoints",
                    source.net_name
                );
                failed = true;
                break;
            }
            members.push(Member {
                net_name: source.net_name.clone(),
                tip_trace_id: lane_ids.last().unwrap().clone(),
                end_x: target.0,
                end_y: target.1,
            });
        }
        if failed {
            continue;
        }
        let candidate = Candidate {
            traces: output,
            members,
            operations,
        };
        match accept(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}
/// The way a routed tip has been travelling: from a few segments back along
/// its own track to its end.
pub fn bus_tip_heading(traces: &[BoardTrace], tip: &BoardTrace) -> (f64, f64) {
    let mut start = (tip.x1, tip.y1);
    let mut current = tip.id.as_str();
    for _ in 0..4 {
        let Some(previous) = traces.iter().find(|t| {
            t.id != current
                && t.layer == tip.layer
                && t.net_name == tip.net_name
                && (t.x2 - start.0).hypot(t.y2 - start.1) < 1e-6
        }) else {
            break;
        };
        start = (previous.x1, previous.y1);
        current = previous.id.as_str();
    }
    (tip.x2 - start.0, tip.y2 - start.1)
}

pub fn bus_lane_candidates(start: (f64, f64), end: (f64, f64)) -> Vec<Vec<(f64, f64)>> {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let (sx, sy) = (dx.signum(), dy.signum());
    let diagonal = dx.abs().min(dy.abs());
    let straight = dx.abs().max(dy.abs()) - diagonal;
    let mut lanes: Vec<Vec<(f64, f64)>> = Vec::new();
    if diagonal < 1e-6 {
        return lanes;
    }
    // Two facing rows (the same axis at both ends): slide the diagonal along it.
    if straight > 1e-6 {
        let step = (straight / 400.0).max(0.5);
        let mut lead = 0.0;
        while lead <= straight + 1e-9 {
            let (p, q) = if dx.abs() >= dy.abs() {
                let x = start.0 + sx * lead;
                ((x, start.1), (x + sx * diagonal, end.1))
            } else {
                let y = start.1 + sy * lead;
                ((start.0, y), (end.0, y + sy * diagonal))
            };
            lanes.push(vec![start, p, q, end]);
            lead += step;
        }
    }
    // Rows at right angles: a chamfered corner, longest chamfer first.
    let step = (diagonal / 200.0).max(0.5);
    let mut chamfer = diagonal;
    while chamfer > 1.0 {
        let (run_x, run_y) = (dx.abs() - chamfer, dy.abs() - chamfer);
        lanes.push(vec![
            start,
            (start.0, start.1 + sy * run_y),
            (end.0 - sx * run_x, end.1),
            end,
        ]);
        lanes.push(vec![
            start,
            (start.0 + sx * run_x, start.1),
            (end.0, end.1 - sy * run_y),
            end,
        ]);
        chamfer -= step;
    }
    lanes
}

struct ResolvedInteractiveRoute {
    net_name: String,
    layer: String,
    width: f64,
    start: Point,
    end: Point,
    end_is_pad: bool,
    endpoint_pad_centres: Vec<(f64, f64)>,
    end_on_copper: bool,
}
fn scene(project: &Project, pads: &[Pad], r: &ResolvedInteractiveRoute) -> Scene {
    let layers = project.board.layer_count.clamp(2, 20);
    Scene {
        keepouts: crate::copper::collect(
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
            layer_index(&r.layer, layers),
            layers,
        ),
        outline: project.board.outline.clone(),
        edge: r.width / 2. + project.design_rules.min_edge_clearance,
        own_copper: project
            .board
            .traces
            .iter()
            .filter(|t| t.layer == r.layer && t.net_name.as_deref() == Some(r.net_name.as_str()))
            .map(|t| OwnCopper {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                radius: (t.width + r.width) / 2.,
            })
            .collect(),
    }
}
fn quick_leg_through(
    project: &Project,
    pads: &[Pad],
    r: &ResolvedInteractiveRoute,
    candidates: Vec<Vec<(f64, f64)>>,
) -> Option<Vec<crate::Segment>> {
    crate::leg_through(
        &scene(project, pads, r),
        (r.start.x, r.start.y),
        (r.end.x, r.end.y),
        candidates,
    )
}
fn quick_interactive_leg(
    project: &Project,
    pads: &[Pad],
    r: &ResolvedInteractiveRoute,
) -> Option<Vec<crate::Segment>> {
    crate::quick_leg(
        &scene(project, pads, r),
        (r.start.x, r.start.y),
        (r.end.x, r.end.y),
    )
}
fn interactive_route_segments_on(
    project: &Project,
    pads: &[Pad],
    r: &mut ResolvedInteractiveRoute,
    max_cells: Option<usize>,
) -> Result<Option<(Vec<crate::Segment>, bool)>, String> {
    let start = (r.start.x, r.start.y);
    let start_is_pad = r
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - start.0).hypot(y - start.1) < 1e-6);
    let start_pad_rect = start_is_pad
        .then(|| {
            pads.iter()
                .find(|p| (p.cx - start.0).hypot(p.cy - start.1) < 1e-6)
                .map(|p| (p.cx, p.cy, p.w / 2., p.h / 2.))
        })
        .flatten();
    let mut leg = Leg {
        start: r.start,
        end: r.end,
        start_pad_rect,
        start_is_pad,
        end_is_pad: r.end_is_pad,
        end_on_copper: r.end_on_copper,
    };
    let scene = scene(project, pads, r);
    if let Some(max) = max_cells {
        let grid = crate::interactive::empty_interactive_grid(&scene, &leg);
        if grid.cols.saturating_mul(grid.rows) > max {
            return Err(SEARCH_LIMIT.into());
        }
    }
    let result = crate::interactive::route_on(&scene, &mut leg, true, true);
    r.end = leg.end;
    Ok(result)
}
