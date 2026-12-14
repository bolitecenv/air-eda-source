//! Stage 4 helper: plan the escape of every connected, not yet escaped ball of
//! one ball-grid package as a single board candidate.
//!
//! The plan is a proposal, never a write. Each ball gets either a dogbone (a
//! short track from the ball centre to a through via on the diagonal between
//! balls, pointing away from the package centre) or, only when the caller asks
//! for it, a via in the ball. Every escape is checked here against the foreign
//! copper around it with the project's own clearances; a ball whose escape does
//! not fit is left out with the reason. The surviving changeset then goes
//! through the same clone-only board preview as `preview_board_changeset`, and
//! any escape that preview blames is dropped and the rest previewed again. The
//! result is registered as a candidate, so it is applied with
//! `apply_board_candidate` only when the preview says it is safe.

use crate::auth::State;
use crate::common::footprint::{resolve_board_pads, BoardPad};
use crate::common::geometry::{
    closest_points_segment_segment, point_copper_pad_distance, point_in_polygon,
    point_polygon_boundary_distance, segment_copper_pad_distance,
};
use crate::design_stage::{bga_packages, is_ball_name, BallState};
use crate::projects::board_preview::preview_board_changeset_for_project;
use crate::{AppState, ComponentFootprint};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{BoardTrace, BoardVia, ChangeSet, ChangeSetOperation, Project, ValidationIssue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

const EPS: f64 = 1e-6;
/// Assembly DFM: via drill edge to SMD copper edge (canvas units, 0.16 mm).
const ASSEMBLY_VIA_TO_PAD: f64 = 1.6;
/// Previews after the first one, each dropping the escapes the last one blamed.
const MAX_REPREVIEWS: usize = 2;
/// A board preview of a large board can take tens of seconds; stop
/// re-previewing once another round would pass this, and hand the blamed
/// balls back instead.
const PREVIEW_BUDGET: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FanoutStyle {
    /// Dogbone when a via fits between the balls, otherwise no plan and a
    /// recommendation.
    #[default]
    Auto,
    Dogbone,
    /// A via in each ball: needs filled and capped vias, which cost extra.
    ViaInPad,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BgaFanoutPlanRequest {
    pub(crate) refdes: String,
    #[serde(default)]
    pub(crate) style: FanoutStyle,
    /// Plan only these balls (pin names). Default: every connected ball that
    /// is not yet escaped.
    #[serde(default)]
    pub(crate) pins: Option<Vec<String>>,
    /// Leave these balls out (pin names), e.g. those an earlier plan blamed.
    #[serde(default)]
    pub(crate) exclude_pins: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) via_diameter_mm: Option<f64>,
    #[serde(default)]
    pub(crate) via_drill_mm: Option<f64>,
    #[serde(default)]
    pub(crate) track_width_mm: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ViaSize {
    diameter: f64,
    drill: f64,
}

#[derive(Debug, Serialize)]
struct Skipped {
    pin: String,
    net: String,
    reason: String,
}

/// A planned escape: the via and, for a dogbone, the track to it.
#[derive(Debug, Clone)]
struct Escape {
    pin: String,
    via: BoardVia,
    trace: Option<BoardTrace>,
}

/// Foreign copper near the package, gathered once.
struct Obstacles<'a> {
    pads: Vec<&'a BoardPad>,
    traces: Vec<&'a BoardTrace>,
    vias: Vec<&'a BoardVia>,
}

struct Rules {
    via_pad: f64,
    via_track: f64,
    via_via: f64,
    hole_hole: f64,
    hole_copper: Option<f64>,
    pad_track: f64,
    pth_track: f64,
    track_track: f64,
    assembly_dfm: bool,
}

impl Rules {
    fn of(project: &Project) -> Self {
        let r = &project.design_rules;
        Rules {
            via_pad: r.min_via_pad_clearance,
            via_track: r.min_via_track_clearance,
            via_via: r.min_via_clearance,
            hole_hole: r.min_via_hole_clearance,
            hole_copper: r.min_hole_clearance,
            pad_track: r.pad_track_clearance(false),
            pth_track: r.pad_track_clearance(true),
            track_track: r.min_clearance,
            assembly_dfm: r.jlcdfm_assembly_checks,
        }
    }
}

fn mm(v: f64) -> f64 {
    (v / 10.0 * 1000.0).round() / 1000.0
}

fn copper_layer(side: &str) -> &'static str {
    if side == "back" {
        "back_copper"
    } else {
        "front_copper"
    }
}

/// Edge distance from a point to a pad's copper; a pad turned off the axes is
/// bounded by its circumscribed circle, which only ever over-estimates.
fn pad_distance(pad: &BoardPad, x: f64, y: f64) -> f64 {
    if axis_aligned(pad) {
        point_copper_pad_distance(x, y, pad.cx, pad.cy, pad.w / 2.0, pad.h / 2.0, pad.round)
    } else {
        ((x - pad.cx).hypot(y - pad.cy) - pad.w.hypot(pad.h) / 2.0).max(0.0)
    }
}

fn pad_segment_distance(pad: &BoardPad, a: (f64, f64), b: (f64, f64)) -> f64 {
    if axis_aligned(pad) {
        segment_copper_pad_distance(a, b, pad.cx, pad.cy, pad.w / 2.0, pad.h / 2.0, pad.round)
    } else {
        let d = crate::common::geometry::point_segment_distance(pad.cx, pad.cy, a.0, a.1, b.0, b.1);
        (d - pad.w.hypot(pad.h) / 2.0).max(0.0)
    }
}

fn axis_aligned(pad: &BoardPad) -> bool {
    let q = pad.angle.rem_euclid(90.0);
    q < 1e-3 || q > 90.0 - 1e-3
}

fn segment_distance(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> f64 {
    let (p, q) = closest_points_segment_segment(a, b, c, d);
    (p.0 - q.0).hypot(p.1 - q.1)
}

fn point_segment(x: f64, y: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    crate::common::geometry::point_segment_distance(x, y, a.0, a.1, b.0, b.1)
}

fn pad_on_layer(pad: &BoardPad, layer: &str) -> bool {
    pad.plated || copper_layer(&pad.side) == layer
}

/// Why a through via at (x, y) would break a rule, or None when it fits.
/// `own` is the ball the via serves: a via in that pad is the point of
/// via-in-pad, and a dogbone's own ball is held to the same spacing as its
/// neighbours anyway.
fn via_conflict(
    via: &BoardVia,
    own: &BoardPad,
    in_pad: bool,
    obstacles: &Obstacles,
    planned: &[Escape],
    rules: &Rules,
) -> Option<String> {
    let net = via.net_name.as_deref();
    let r = via.diameter / 2.0;
    let hole = via.drill / 2.0;
    for pad in &obstacles.pads {
        let is_own = std::ptr::eq(*pad, own);
        if in_pad && is_own {
            continue;
        }
        let gap = pad_distance(pad, via.x, via.y);
        if pad.net.as_deref() != net {
            if gap - r < rules.via_pad - EPS {
                return Some(format!(
                    "via {:.3} mm from {} {} (needs {:.3} mm)",
                    mm(gap - r),
                    pad.refdes,
                    pad.pin,
                    mm(rules.via_pad)
                ));
            }
            if let Some(min) = rules.hole_copper {
                if gap - hole < min - EPS {
                    return Some(format!(
                        "drill {:.3} mm from {} {} (hole clearance {:.3} mm)",
                        mm(gap - hole),
                        pad.refdes,
                        pad.pin,
                        mm(min)
                    ));
                }
            }
        }
        if rules.assembly_dfm && !pad.plated && gap - hole < ASSEMBLY_VIA_TO_PAD - EPS {
            return Some(format!(
                "drill edge {:.3} mm from SMD pad {} {} (assembly DFM wants 0.16 mm; a smaller via or via-in-pad is needed)",
                mm(gap - hole),
                pad.refdes,
                pad.pin
            ));
        }
    }
    for t in &obstacles.traces {
        if t.net_name.as_deref() == net {
            continue;
        }
        let gap = point_segment(via.x, via.y, (t.x1, t.y1), (t.x2, t.y2)) - t.width / 2.0;
        if gap - r < rules.via_track - EPS {
            return Some(format!(
                "via {:.3} mm from track {} ({}) (needs {:.3} mm)",
                mm(gap - r),
                t.id,
                t.net_name.as_deref().unwrap_or("no net"),
                mm(rules.via_track)
            ));
        }
        if let Some(min) = rules.hole_copper {
            if gap - hole < min - EPS {
                return Some(format!(
                    "drill {:.3} mm from track {} (hole clearance {:.3} mm)",
                    mm(gap - hole),
                    t.id,
                    mm(min)
                ));
            }
        }
    }
    let others = obstacles
        .vias
        .iter()
        .map(|v| (*v, "existing"))
        .chain(planned.iter().map(|e| (&e.via, "planned")));
    for (other, kind) in others {
        let centre = (via.x - other.x).hypot(via.y - other.y);
        if centre - hole - other.drill / 2.0 < rules.hole_hole - EPS {
            return Some(format!(
                "drill {:.3} mm from {kind} via {} (needs {:.3} mm)",
                mm(centre - hole - other.drill / 2.0),
                other.id,
                mm(rules.hole_hole)
            ));
        }
        if centre - r - other.diameter / 2.0 < rules.via_via - EPS {
            return Some(format!(
                "via {:.3} mm from {kind} via {} (needs {:.3} mm)",
                mm(centre - r - other.diameter / 2.0),
                other.id,
                mm(rules.via_via)
            ));
        }
    }
    for e in planned {
        let Some(t) = &e.trace else { continue };
        if t.net_name.as_deref() == net {
            continue;
        }
        let gap = point_segment(via.x, via.y, (t.x1, t.y1), (t.x2, t.y2)) - t.width / 2.0 - r;
        if gap < rules.via_track - EPS {
            return Some(format!("via {:.3} mm from planned track {}", mm(gap), t.id));
        }
    }
    None
}

fn trace_conflict(
    trace: &BoardTrace,
    own: &BoardPad,
    obstacles: &Obstacles,
    planned: &[Escape],
    rules: &Rules,
) -> Option<String> {
    let net = trace.net_name.as_deref();
    let (a, b) = ((trace.x1, trace.y1), (trace.x2, trace.y2));
    let half = trace.width / 2.0;
    for pad in &obstacles.pads {
        if std::ptr::eq(*pad, own) || pad.net.as_deref() == net || !pad_on_layer(pad, &trace.layer)
        {
            continue;
        }
        let gap = pad_segment_distance(pad, a, b) - half;
        let req_pad_track = if pad.plated { rules.pth_track } else { rules.pad_track };
        if gap < req_pad_track - EPS {
            return Some(format!(
                "track {:.3} mm from {} {} (needs {:.3} mm)",
                mm(gap),
                pad.refdes,
                pad.pin,
                mm(req_pad_track)
            ));
        }
    }
    let tracks = obstacles
        .traces
        .iter()
        .copied()
        .chain(planned.iter().filter_map(|e| e.trace.as_ref()));
    for t in tracks {
        if t.layer != trace.layer || t.net_name.as_deref() == net {
            continue;
        }
        let gap = segment_distance(a, b, (t.x1, t.y1), (t.x2, t.y2)) - half - t.width / 2.0;
        if gap < rules.track_track - EPS {
            return Some(format!(
                "track {:.3} mm from track {} ({}) (needs {:.3} mm)",
                mm(gap),
                t.id,
                t.net_name.as_deref().unwrap_or("no net"),
                mm(rules.track_track)
            ));
        }
    }
    let vias = obstacles
        .vias
        .iter()
        .copied()
        .chain(planned.iter().map(|e| &e.via));
    for v in vias {
        if v.net_name.as_deref() == net || !v.connects_layer(&trace.layer) {
            continue;
        }
        let gap = point_segment(v.x, v.y, a, b) - half - v.diameter_on(&trace.layer) / 2.0;
        if gap < rules.via_track - EPS {
            return Some(format!(
                "track {:.3} mm from via {} (needs {:.3} mm)",
                mm(gap),
                v.id,
                mm(rules.via_track)
            ));
        }
    }
    None
}

fn unique_id(base: String, taken: &mut HashSet<String>) -> String {
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    taken.insert(id.clone());
    id
}

fn id_part(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// The via sizes to try, largest first: the caller's, else the default, then
/// the minimum the rules allow.
fn via_sizes(project: &Project, request: &BgaFanoutPlanRequest) -> Vec<(ViaSize, &'static str)> {
    let r = &project.design_rules;
    if let (Some(d), Some(h)) = (request.via_diameter_mm, request.via_drill_mm) {
        return vec![(
            ViaSize {
                diameter: d * 10.0,
                drill: h * 10.0,
            },
            "requested",
        )];
    }
    if r.hdi_steps.is_some() && request.style == FanoutStyle::ViaInPad {
        return vec![(
            ViaSize {
                diameter: 2.5,
                drill: 1.,
            },
            "HDI laser",
        )];
    }
    let default = ViaSize {
        diameter: r.default_via_diameter,
        drill: r.default_via_drill,
    };
    let minimum = ViaSize {
        diameter: r.min_via_diameter,
        drill: r.min_via_drill,
    };
    let mut sizes = vec![(default, "default")];
    if minimum != default {
        sizes.push((minimum, "minimum"));
    }
    sizes
}

/// Spacing of a via on the diagonal between four balls, from the nearest
/// ball's copper and drill. Uses a real ball so its shape counts.
fn diagonal_fit(ball: &BoardPad, pitch: f64, size: ViaSize, rules: &Rules) -> (f64, f64, bool) {
    let (x, y) = (ball.cx + pitch / 2.0, ball.cy + pitch / 2.0);
    let edge = pad_distance(ball, x, y);
    let copper_gap = edge - size.diameter / 2.0;
    let drill_gap = edge - size.drill / 2.0;
    let fits = copper_gap >= rules.via_pad - EPS
        && rules.hole_copper.is_none_or(|min| drill_gap >= min - EPS)
        && (!rules.assembly_dfm || drill_gap >= ASSEMBLY_VIA_TO_PAD - EPS)
        && pitch * std::f64::consts::SQRT_2 - size.drill >= rules.hole_hole - EPS;
    (copper_gap, drill_gap, fits)
}

/// Unit offsets of the four diagonal sites, the outward one first.
fn diagonal_order(sx: f64, sy: f64) -> [(f64, f64); 4] {
    [(sx, sy), (sx, -sy), (-sx, sy), (-sx, -sy)]
}

/// The ids a preview issue names, read from its whole serialized form so a
/// collision's counterpart and a message mention both count.
fn blamed(issue: &ValidationIssue, ids: &HashMap<String, String>) -> BTreeSet<String> {
    let text = serde_json::to_string(issue).unwrap_or_default();
    ids.iter()
        .filter(|(id, _)| text.contains(id.as_str()))
        .map(|(_, pin)| pin.clone())
        .collect()
}

/// A connectivity loss on a pour-fed net names no object: the planned copper
/// of another net that lies in one of that net's pours cut it, so blame the
/// escapes whose via (every layer) or track (its layer) sits in such a pour.
fn pour_cutters(
    issue: &ValidationIssue,
    project: &Project,
    planned: &[Escape],
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if issue.code != "BOARD_CONNECTIVITY_REGRESSION" {
        return out;
    }
    let Some(net) = issue.location.as_ref().and_then(|l| l.net_name.as_deref()) else {
        return out;
    };
    for zone in project.board.zones.iter().filter(|z| z.net_name == net) {
        let inside = |x: f64, y: f64, reach: f64| {
            point_in_polygon(x, y, &zone.outline)
                || point_polygon_boundary_distance(x, y, &zone.outline) < reach + zone.clearance
        };
        for e in planned {
            if e.via.net_name.as_deref() == Some(net) {
                continue;
            }
            let via_cuts = e.via.connects_layer(&zone.layer)
                && inside(e.via.x, e.via.y, e.via.diameter_on(&zone.layer) / 2.0);
            let trace_cuts = e.trace.as_ref().is_some_and(|t| {
                t.layer == zone.layer
                    && (inside(t.x1, t.y1, t.width / 2.0) || inside(t.x2, t.y2, t.width / 2.0))
            });
            if via_cuts || trace_cuts {
                out.insert(e.pin.clone());
            }
        }
    }
    out
}

/// Last resort for an issue that names no planned object (a legend too close
/// to "a via drill"): the escape nearest its reported point, if one is close.
fn nearest_escape(issue: &ValidationIssue, planned: &[Escape]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some((x, y)) = issue.location.as_ref().and_then(|l| Some((l.x?, l.y?))) else {
        return out;
    };
    let reach = |e: &Escape| {
        let via = (e.via.x - x).hypot(e.via.y - y) - e.via.diameter / 2.0;
        let trace = e.trace.as_ref().map_or(f64::MAX, |t| {
            point_segment(x, y, (t.x1, t.y1), (t.x2, t.y2)) - t.width / 2.0
        });
        via.min(trace)
    };
    if let Some(e) = planned
        .iter()
        .filter(|e| reach(e) < 10.0)
        .min_by(|a, b| reach(a).total_cmp(&reach(b)))
    {
        out.insert(e.pin.clone());
    }
    out
}

/// An issue about one net that names neither a planned object nor a nearby
/// point (an existing track made redundant by the new escape): blame the
/// planned escapes of that net.
fn same_net_escapes(issue: &ValidationIssue, planned: &[Escape]) -> BTreeSet<String> {
    let Some(net) = issue.location.as_ref().and_then(|l| l.net_name.as_deref()) else {
        return BTreeSet::new();
    };
    planned
        .iter()
        .filter(|e| e.via.net_name.as_deref() == Some(net))
        .map(|e| e.pin.clone())
        .collect()
}

struct PlanContext<'a> {
    project: &'a Project,
    library: &'a HashMap<String, ComponentFootprint>,
    root: &'a std::path::Path,
}

fn plan_bga_fanout(
    ctx: &PlanContext,
    request: &BgaFanoutPlanRequest,
    mut register: impl FnMut(&ChangeSet, bool) -> (String, u64),
) -> Result<Value, String> {
    let project = ctx.project;
    let pads = resolve_board_pads(project, ctx.library);
    let packages = bga_packages(project, &pads);
    let Some(package) = packages
        .iter()
        .find(|p| p.refdes.eq_ignore_ascii_case(request.refdes.trim()))
    else {
        let known: Vec<_> = packages.iter().map(|p| p.refdes.as_str()).collect();
        return Err(format!(
            "{} is not a ball-grid package on this board (BGAs found: {})",
            request.refdes,
            if known.is_empty() {
                "none".into()
            } else {
                known.join(", ")
            }
        ));
    };
    let rules = Rules::of(project);
    let pitch = package.pitch;
    // Fiducials and mechanical pads share the footprint but not the grid: a
    // ball has a neighbour one pitch away along a board axis. Diagonal sites
    // assume that grid, so a package turned off the axes is refused.
    let on_grid = |b: &BallState| {
        package.balls.iter().any(|o| {
            let (dx, dy) = ((o.pad.cx - b.pad.cx).abs(), (o.pad.cy - b.pad.cy).abs());
            ((dx - pitch).abs() < 0.01 * pitch && dy < 0.01 * pitch)
                || ((dy - pitch).abs() < 0.01 * pitch && dx < 0.01 * pitch)
        })
    };
    let balls: Vec<&BallState> = package
        .balls
        .iter()
        .filter(|b| is_ball_name(&b.pad.pin) && on_grid(b))
        .collect();
    if balls.len() * 5 < package.balls.len() * 4 {
        return Err(format!(
            "{}'s ball grid is not aligned with the board axes; plan its escapes by hand with preview_board_changeset",
            package.refdes
        ));
    }
    let layer = copper_layer(&balls[0].pad.side);

    let wanted: Option<HashSet<String>> = request
        .pins
        .as_ref()
        .map(|pins| pins.iter().map(|p| p.trim().to_ascii_uppercase()).collect());
    let excluded: HashSet<String> = request
        .exclude_pins
        .iter()
        .flatten()
        .map(|p| p.trim().to_ascii_uppercase())
        .collect();
    let mut skipped = Vec::new();
    let mut targets: Vec<&BallState> = Vec::new();
    let (mut already, mut unconnected) = (0usize, 0usize);
    for ball in balls.iter().copied() {
        if let Some(w) = &wanted {
            if !w.contains(&ball.pad.pin.to_ascii_uppercase()) {
                continue;
            }
        }
        if excluded.contains(&ball.pad.pin.to_ascii_uppercase()) {
            skipped.push(Skipped {
                pin: ball.pad.pin.clone(),
                net: ball.pad.net.clone().unwrap_or_default(),
                reason: "excluded by request".into(),
            });
            continue;
        }
        if !ball.connected {
            unconnected += 1;
            if wanted.is_some() {
                skipped.push(Skipped {
                    pin: ball.pad.pin.clone(),
                    net: ball.pad.net.clone().unwrap_or_default(),
                    reason: "not connected to any other pad; nothing to escape".into(),
                });
            }
        } else if ball.escaped {
            already += 1;
        } else {
            targets.push(ball);
        }
    }
    if let Some(w) = &wanted {
        for pin in w {
            if !balls.iter().any(|b| b.pad.pin.eq_ignore_ascii_case(pin)) {
                skipped.push(Skipped {
                    pin: pin.clone(),
                    net: String::new(),
                    reason: format!("{} has no ball named {pin}", package.refdes),
                });
            }
        }
    }

    let sizes = via_sizes(project, request);
    let width = request
        .track_width_mm
        .map(|w| w * 10.0)
        .unwrap_or(project.design_rules.default_track_width)
        .max(project.design_rules.min_track_width);
    let sample = balls
        .iter()
        .find(|b| b.connected)
        .map(|b| b.pad)
        .unwrap_or(balls[0].pad);
    let fits: Vec<_> = sizes
        .iter()
        .map(|(size, source)| (*size, *source, diagonal_fit(sample, pitch, *size, &rules)))
        .collect();
    let dogbone = fits.iter().find(|(_, _, (_, _, ok))| *ok);
    let fit_report: Vec<Value> = fits
        .iter()
        .map(|(size, source, (copper, drill, ok))| {
            json!({
                "via": source,
                "diameter_mm": mm(size.diameter),
                "drill_mm": mm(size.drill),
                "via_to_ball_mm": mm(*copper),
                "drill_to_ball_mm": mm(*drill),
                "fits_between_balls": ok,
            })
        })
        .collect();

    let style = match request.style {
        FanoutStyle::Auto if dogbone.is_some() => FanoutStyle::Dogbone,
        FanoutStyle::Auto => {
            return Ok(json!({
                "refdes": package.refdes,
                "pitch_mm": mm(pitch),
                "style": "none",
                "recommendation": "via_in_pad",
                "reason": format!(
                    "at {:.3} mm pitch no via allowed by the design rules fits between the balls with the required clearance",
                    mm(pitch)
                ),
                "dogbone_fit": fit_report,
                "balls_to_escape": targets.len(),
                "already_escaped": already,
                "next_action": "Explain to the user that via-in-pad needs filled and capped vias (an extra-cost process), or a smaller via / HDI microvias (layer-count and cost decision). Only after they choose, call again with style=via_in_pad, or with via_diameter_mm/via_drill_mm.",
            }));
        }
        other => other,
    };

    // Obstacles: everything within reach of the package.
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for b in &balls {
        x0 = x0.min(b.pad.cx);
        y0 = y0.min(b.pad.cy);
        x1 = x1.max(b.pad.cx);
        y1 = y1.max(b.pad.cy);
    }
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let margin = 2.0 * pitch + 20.0;
    let near =
        |x: f64, y: f64| x > x0 - margin && x < x1 + margin && y > y0 - margin && y < y1 + margin;
    let obstacles = Obstacles {
        pads: pads.iter().filter(|p| near(p.cx, p.cy)).collect(),
        traces: project
            .board
            .traces
            .iter()
            .filter(|t| {
                t.layer.ends_with("_copper")
                    && (near(t.x1, t.y1)
                        || near(t.x2, t.y2)
                        || point_segment(cx, cy, (t.x1, t.y1), (t.x2, t.y2))
                            < (x1 - x0).hypot(y1 - y0) / 2.0 + margin)
            })
            .collect(),
        vias: project
            .board
            .vias
            .iter()
            .filter(|v| near(v.x, v.y))
            .collect(),
    };

    let mut taken: HashSet<String> = project
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(project.board.vias.iter().map(|v| v.id.clone()))
        .collect();
    let size = match style {
        FanoutStyle::Dogbone => dogbone.map(|(s, _, _)| *s).unwrap_or(sizes[0].0),
        _ => {
            // A via in the ball: its land must stay inside the smallest ball.
            let ball = balls
                .iter()
                .map(|b| b.pad.w.min(b.pad.h))
                .fold(f64::MAX, f64::min);
            sizes
                .iter()
                .map(|(s, _)| *s)
                .find(|s| s.diameter <= ball + EPS)
                .unwrap_or(sizes[sizes.len() - 1].0)
        }
    };
    let via_source = sizes
        .iter()
        .find(|(s, _)| *s == size)
        .map(|(_, src)| *src)
        .unwrap_or("default");

    // Outermost balls first: they have the most room and fix the pattern the
    // inner rows follow.
    targets.sort_by(|a, b| {
        let da = (a.pad.cx - cx).abs().max((a.pad.cy - cy).abs());
        let db = (b.pad.cx - cx).abs().max((b.pad.cy - cy).abs());
        db.total_cmp(&da).then_with(|| a.pad.pin.cmp(&b.pad.pin))
    });
    let tag = id_part(&package.refdes);
    let mut planned: Vec<Escape> = Vec::new();
    let mut hdi = (project.design_rules.hdi_steps.is_some() && style == FanoutStyle::ViaInPad)
        .then(|| project.clone());
    for ball in &targets {
        let pad = ball.pad;
        let net = pad.net.clone();
        let pin = id_part(&pad.pin);
        let sx = if pad.cx < cx - EPS { -1.0 } else { 1.0 };
        let sy = if pad.cy < cy - EPS { -1.0 } else { 1.0 };
        let sites: Vec<(f64, f64)> = match style {
            FanoutStyle::ViaInPad => vec![(pad.cx, pad.cy)],
            _ => diagonal_order(sx, sy)
                .iter()
                .map(|(dx, dy)| (pad.cx + dx * pitch / 2.0, pad.cy + dy * pitch / 2.0))
                .collect(),
        };
        let mut first_reason = None;
        let mut accepted = None;
        for (x, y) in sites {
            let via = BoardVia {
                id: format!("bga-{tag}-{pin}-via"),
                x,
                y,
                diameter: size.diameter,
                drill: size.drill,
                net_name: net.clone(),
                stack: None,
            };
            let in_pad = style == FanoutStyle::ViaInPad;
            let mut via = via;
            if let Some(scratch) = &hdi {
                let layers = core_rs::copper_layer_names(scratch.board.layer_count);
                let i = if pad.side == "back" {
                    layers.len() - 2
                } else {
                    0
                };
                via = crate::auto_router::hdi_transfer(scratch, via, &layers[i], &layers[i + 1])?;
                if (via.diameter - size.diameter).abs() > EPS
                    || (via.drill - size.drill).abs() > EPS
                {
                    return Err("The HDI fanout uses 0.10 mm laser holes with 0.25 mm lands".into());
                }
                let scene = board_engine_rs::common::via_clearance_scene::build_via_clearance_scene(
                    scratch,
                    &pads,
                    net.as_deref().unwrap_or_default(),
                    via.diameter,
                    via.drill,
                    (i, i + 1),
                );
                let outline = crate::common::geometry::board_outline_polygon(&scratch.board);
                if let Some(v) = scene.check(x, y, outline.as_deref()) {
                    first_reason.get_or_insert(v.format_message());
                    continue;
                }
            } else if let Some(reason) =
                via_conflict(&via, pad, in_pad, &obstacles, &planned, &rules)
            {
                first_reason.get_or_insert(reason);
                continue;
            }
            let trace = (!in_pad).then(|| BoardTrace {
                bulge: 0.0,
                id: format!("bga-{tag}-{pin}-trace"),
                layer: layer.into(),
                width,
                net_name: net.clone(),
                x1: pad.cx,
                y1: pad.cy,
                x2: x,
                y2: y,
            });
            if let Some(t) = &trace {
                if let Some(reason) = trace_conflict(t, pad, &obstacles, &planned, &rules) {
                    first_reason.get_or_insert(reason);
                    continue;
                }
            }
            accepted = Some(Escape {
                pin: pad.pin.clone(),
                via,
                trace,
            });
            break;
        }
        match accepted {
            Some(mut e) => {
                e.via.id = unique_id(e.via.id.clone(), &mut taken);
                if let Some(t) = &mut e.trace {
                    t.id = unique_id(t.id.clone(), &mut taken);
                }
                if let Some(scratch) = &mut hdi {
                    scratch.board.vias.push(e.via.clone());
                }
                planned.push(e);
            }
            None => skipped.push(Skipped {
                pin: pad.pin.clone(),
                net: net.unwrap_or_default(),
                reason: first_reason.unwrap_or_else(|| "no legal site".into()),
            }),
        }
    }

    let mut preview_rounds = Vec::new();
    let mut preview = None;
    let mut not_retried: Vec<String> = Vec::new();
    let started = std::time::Instant::now();
    for round in 0..=MAX_REPREVIEWS {
        if planned.is_empty() {
            break;
        }
        let changeset = changeset_of(&package.refdes, style, &planned);
        let round_started = std::time::Instant::now();
        let result =
            preview_board_changeset_for_project(project, ctx.library, ctx.root, &changeset)?;
        let ids: HashMap<String, String> = planned
            .iter()
            .flat_map(|e| {
                std::iter::once((e.via.id.clone(), e.pin.clone()))
                    .chain(e.trace.iter().map(|t| (t.id.clone(), e.pin.clone())))
            })
            .collect();
        let mut blame: BTreeSet<String> = BTreeSet::new();
        let mut unexplained = 0;
        let attribute = |issue: &ValidationIssue| {
            let pins = blamed(issue, &ids);
            if !pins.is_empty() {
                return pins;
            }
            let pins = pour_cutters(issue, project, &planned);
            if !pins.is_empty() {
                return pins;
            }
            let pins = nearest_escape(issue, &planned);
            if !pins.is_empty() {
                return pins;
            }
            same_net_escapes(issue, &planned)
        };
        for issue in result
            .new_issues
            .iter()
            .filter(|i| i.code != "BOARD_NET_UNROUTED")
        {
            let pins = attribute(issue);
            if pins.is_empty() {
                unexplained += 1;
            }
            for pin in pins {
                blame.insert(pin);
            }
        }
        preview_rounds.push(json!({
            "round": round + 1,
            "escapes": planned.len(),
            "safe_to_apply": result.safe_to_apply,
            "regression_issue_count": result.regression_issue_count,
            "dropped": blame.iter().collect::<Vec<_>>(),
            "unattributed_issues": unexplained,
        }));
        let out_of_time = started.elapsed() + round_started.elapsed() > PREVIEW_BUDGET;
        let done =
            result.safe_to_apply || blame.is_empty() || round == MAX_REPREVIEWS || out_of_time;
        if done {
            if !result.safe_to_apply {
                not_retried = blame.iter().cloned().collect();
            }
            preview = Some((changeset, result));
            break;
        }
        for issue in result
            .new_issues
            .iter()
            .filter(|i| i.code != "BOARD_NET_UNROUTED")
        {
            for pin in attribute(issue) {
                if !skipped.iter().any(|s| s.pin == pin) {
                    let net = planned
                        .iter()
                        .find(|e| e.pin == pin)
                        .and_then(|e| e.via.net_name.clone())
                        .unwrap_or_default();
                    skipped.push(Skipped {
                        pin: pin.clone(),
                        net,
                        reason: if issue.code == "BOARD_CONNECTIVITY_REGRESSION" {
                            format!("board preview: {} — {}; this escape sits in that net's pour, and several may be blamed for one cut: retry it alone with pins=[\"{pin}\"]", issue.code, issue.message)
                        } else {
                            format!("board preview: {} — {}", issue.code, issue.message)
                        },
                    });
                }
            }
        }
        planned.retain(|e| !blame.contains(&e.pin));
    }

    skipped.sort_by(|a, b| a.pin.cmp(&b.pin));
    let mut out = json!({
        "refdes": package.refdes,
        "pitch_mm": mm(pitch),
        "ball_layer": layer,
        "style": style,
        "via": {"diameter_mm": mm(size.diameter), "drill_mm": mm(size.drill), "source": via_source},
        "track_width_mm": if style == FanoutStyle::ViaInPad { Value::Null } else { json!(mm(width)) },
        "dogbone_fit": fit_report,
        "connected_balls": balls.iter().filter(|b| b.connected).count(),
        "already_escaped": already,
        "unconnected_balls": unconnected,
        "planned_escapes": 0,
        "skipped_count": skipped.len(),
        "skipped": skipped,
        "preview_rounds": preview_rounds,
        "preview_seconds": started.elapsed().as_secs(),
    });
    let Some((changeset, result)) = preview else {
        out["next_action"] = json!(if targets.is_empty() {
            "Nothing to escape: every connected ball already has a track or via."
        } else {
            "No escape fits. Read skipped[].reason: the usual fixes are a smaller via (via_diameter_mm/via_drill_mm within the fab's limits), via-in-pad with the user's acceptance, or clearing the copper named there."
        });
        return Ok(out);
    };
    let (candidate_id, base_revision) = register(&changeset, result.safe_to_apply);
    let mut planned_pins: Vec<_> = planned.iter().map(|e| e.pin.clone()).collect();
    planned_pins.sort();
    out["planned_escapes"] = json!(planned.len());
    out["planned_pins"] = json!(planned_pins);
    out["operation_count"] = json!(changeset.operations.len());
    out["candidate_id"] = json!(candidate_id);
    out["base_revision"] = json!(base_revision.to_string());
    out["preview"] = json!({
        "safe_to_apply": result.safe_to_apply,
        "regression_issue_count": result.regression_issue_count,
        "regression_issues": result.regression_issues.iter().take(20).collect::<Vec<_>>(),
        "new_issue_count": result.new_issue_count,
        "before_issue_counts": result.before_issue_counts,
        "after_issue_counts": result.after_issue_counts,
    });
    let via_in_pad_note = if style == FanoutStyle::ViaInPad {
        " These are vias in pads: the board check will report DFM_VIA_IN_PAD_PROCESS until the user's acceptance of filled and capped vias is recorded."
    } else {
        ""
    };
    if !not_retried.is_empty() {
        out["blamed_pins"] = json!(not_retried);
    }
    out["next_action"] = json!(if result.safe_to_apply {
        format!("Show the user the plan (planned and skipped balls, via size), then apply it with apply_board_candidate(candidate_id). Afterwards call get_design_stage with stage=fanout.{via_in_pad_note}")
    } else {
        if not_retried.is_empty() {
            "Do not apply: the preview found issues it could not tie to one escape. Inspect regression_issues, then plan again with exclude_pins naming the affected balls.".to_string()
        } else {
            format!("Do not apply: the preview blamed {} ball(s) (blamed_pins) and ran out of preview rounds or time. Plan again with exclude_pins=blamed_pins; the rest is then previewed on its own.", not_retried.len())
        }
    });
    Ok(out)
}

fn changeset_of(refdes: &str, style: FanoutStyle, planned: &[Escape]) -> ChangeSet {
    let mut operations = Vec::with_capacity(planned.len() * 2);
    for e in planned {
        if let Some(t) = &e.trace {
            operations.push(ChangeSetOperation::AddTrace { trace: t.clone() });
        }
        operations.push(ChangeSetOperation::AddVia { via: e.via.clone() });
    }
    ChangeSet {
        id: format!("bga-fanout-{}", id_part(refdes)),
        author: "bga-fanout-plan".into(),
        operations,
        rationale: Some(format!(
            "{} escape for {} balls of {refdes}",
            match style {
                FanoutStyle::ViaInPad => "via-in-pad",
                _ => "dogbone",
            },
            planned.len()
        )),
        created_at: "preview".into(),
    }
}

pub(crate) async fn post_bga_fanout_plan(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<BgaFanoutPlanRequest>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("project not found: {id}")})),
        )
            .into_response();
    };
    let library = state.project_footprints(project).await;
    let ctx = PlanContext {
        project,
        library: &library,
        root: &state.paths.root,
    };
    let register = |set: &ChangeSet, safe: bool| {
        crate::preview_candidates::register(&state, project, set, safe)
    };
    match plan_bga_fanout(&ctx, &request, register) {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": error})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagonals_start_outward_and_cover_all_four() {
        let order = diagonal_order(-1.0, 1.0);
        assert_eq!(order[0], (-1.0, 1.0));
        let set: HashSet<_> = order.iter().map(|(a, b)| (*a as i32, *b as i32)).collect();
        assert_eq!(set.len(), 4);
    }

    #[test]
    fn ids_are_suffixed_until_unique() {
        let mut taken: HashSet<String> = ["bga-U1-A1-via".to_string()].into();
        assert_eq!(
            unique_id("bga-U1-A1-via".into(), &mut taken),
            "bga-U1-A1-via-2"
        );
        assert_eq!(
            unique_id("bga-U1-A1-via".into(), &mut taken),
            "bga-U1-A1-via-3"
        );
        assert_eq!(id_part("U1.2/A"), "U1_2_A");
    }

    fn escape(pin: &str, x: f64, y: f64) -> Escape {
        Escape {
            pin: pin.into(),
            via: BoardVia {
                id: format!("bga-U1-{pin}-via"),
                x,
                y,
                diameter: 4.0,
                drill: 2.0,
                net_name: Some(format!("N{pin}")),
                stack: None,
            },
            trace: None,
        }
    }

    #[test]
    fn an_issue_naming_no_object_blames_only_the_nearest_close_escape() {
        let planned = [escape("A1", 0.0, 0.0), escape("A2", 8.0, 0.0)];
        let mut issue = ValidationIssue {
            code: "BOARD_SILK_HOLE_CLEARANCE".into(),
            severity: core_rs::ValidationSeverity::Error,
            message: "legend is 0.11 mm from a via drill".into(),
            hint: None,
            location: Some(core_rs::IssueLocation {
                x: Some(6.5),
                y: Some(0.5),
                ..Default::default()
            }),
            detail: None,
        };
        assert_eq!(
            nearest_escape(&issue, &planned),
            BTreeSet::from(["A2".to_string()])
        );
        issue.location.as_mut().unwrap().x = Some(40.0);
        assert!(
            nearest_escape(&issue, &planned).is_empty(),
            "far issues blame nobody"
        );
        issue.location = None;
        assert!(nearest_escape(&issue, &planned).is_empty());
        issue.location = Some(core_rs::IssueLocation {
            net_name: Some("NA2".into()),
            x: Some(400.0),
            y: Some(0.0),
            ..Default::default()
        });
        assert!(nearest_escape(&issue, &planned).is_empty());
        assert_eq!(
            same_net_escapes(&issue, &planned),
            BTreeSet::from(["A2".to_string()])
        );
    }

    #[test]
    fn blame_does_not_confuse_a1_with_a10() {
        let ids: HashMap<String, String> = [
            ("bga-U1-A1-via".to_string(), "A1".to_string()),
            ("bga-U1-A10-via".to_string(), "A10".to_string()),
        ]
        .into();
        let issue = ValidationIssue {
            code: "BOARD_VIA_PAD_CLEARANCE".into(),
            severity: core_rs::ValidationSeverity::Error,
            message: "via bga-U1-A10-via too close".into(),
            hint: None,
            location: None,
            detail: None,
        };
        assert_eq!(blamed(&issue, &ids), BTreeSet::from(["A10".to_string()]));
    }
}
