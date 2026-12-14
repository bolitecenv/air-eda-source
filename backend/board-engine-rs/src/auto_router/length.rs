// Auto-router submodule: equal-length (length-matching) routing.
//
// A DRAM / high-speed bus needs matched trace lengths to hold timing. After
// (or during) routing this pass measures each net's routed copper length and
// inserts serpentine (accordion) detours on open straight runs of the short
// nets until they reach the group target within tolerance. Serpentines are
// placed on the run's own copper layer and verified against a clearance grid
// (all pads, vias, other nets' copper and the board edge are obstacles), so a
// match never creates a short or escapes the outline.

mod reconstruct;
use super::*;
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::ComponentFootprint;
use core_rs::{BoardTrace, Project};
pub use reconstruct::{reconstruct_lengths, round_lengths, tune_dense_groups};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Global sequence for serpentine trace ids so repeated length-match passes
/// never collide (`lm-<net>-<seq>` is unique across runs).
static LM_SEQ: AtomicUsize = AtomicUsize::new(0);
/// Persistent IDs for segments made by the interactive tuning command.  The
/// command checks the stored board before using an ID, so a process restart
/// cannot reuse an existing `lt-*` id.
static LT_SEQ: AtomicUsize = AtomicUsize::new(0);

/// One net after a length-matching pass.
pub struct LengthMatchResult {
    pub net: String,
    pub before: f64,
    pub after: f64,
    /// Number of serpentine trace segments added.
    pub traces_added: usize,
    /// The group target length the net was matched against (canvas units).
    pub target: f64,
}

/// Total routed copper length of a net (canvas units, 10 = 1 mm).
pub fn net_total_length(project: &Project, net: &str) -> f64 {
    project
        .board
        .traces
        .iter()
        .filter(|trace| trace.net_name.as_deref() == Some(net))
        .map(|trace| trace.length())
        .sum()
}

/// Longest routed length among the group (the natural match target).
pub fn net_group_target(project: &Project, nets: &[String]) -> f64 {
    nets.iter()
        .map(|net| net_total_length(project, net))
        .fold(0.0_f64, f64::max)
}

const MAX_AMPLITUDE: f64 = 20.0;
/// Maximum teeth per serpentine (keeps the accordion compact).
const MAX_TEETH: usize = 24;
/// Maximum serpentine passes per net (each pass consumes one or more runs).
const MAX_PASSES: usize = 8;

/// Build a single-layer clearance grid for the length-matching pass.
/// Everything except `net`'s own copper on `layer` is an obstacle (pads, vias,
/// and other traces). The final polyline is checked against the board edge.
/// `layer_index` picks the pad blocking rule
/// (SMD pads block only their outer layer; through-hole pads block all).
#[allow(clippy::too_many_arguments)]
fn build_length_grid(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    net: &str,
    layer: &str,
    layer_index: usize,
    layer_count: usize,
    margin: f64,
) -> Option<RouteGrid> {
    let segs: Vec<&BoardTrace> = project
        .board
        .traces
        .iter()
        .filter(|trace| trace.net_name.as_deref() == Some(net) && trace.layer == layer)
        .collect();
    if segs.is_empty() {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for trace in &segs {
        min_x = min_x.min(trace.x1).min(trace.x2);
        max_x = max_x.max(trace.x1).max(trace.x2);
        min_y = min_y.min(trace.y1).min(trace.y2);
        max_y = max_y.max(trace.y1).max(trace.y2);
    }
    if !min_x.is_finite() {
        return None;
    }
    let mut g = RouteGrid::new(
        min_x - margin,
        min_y - margin,
        max_x + margin,
        max_y + margin,
        2.0,
    );

    let max_w = 2.4_f64;
    let pad_halo = max_w + 4.0;
    let is_front = layer_index == 0;
    let is_back = layer_index == layer_count.saturating_sub(1);
    for (flash, is_back_pad) in collect_part_pad_flashes(project, library) {
        // A through-hole pad blocks every copper layer; an SMD pad blocks only
        // the outer layer it sits on.
        let blocks_this_layer =
            flash.plated || (is_front && !is_back_pad) || (is_back && is_back_pad);
        if blocks_this_layer {
            g.block_rect(flash.cx, flash.cy, flash.w + pad_halo, flash.h + pad_halo);
        }
    }
    for via in &project.board.vias {
        g.block_rect(
            via.x,
            via.y,
            via.diameter.max(10.0) + 4.0,
            via.diameter.max(10.0) + 4.0,
        );
    }
    for trace in &project.board.traces {
        if trace.layer != layer {
            continue;
        }
        // Block every foreign net's copper on this layer. The net being matched
        // is deliberately NOT blocked (its replaced run is removed and its own
        // copper may touch — same-net contact is DRC-clean).
        let block = match &trace.net_name {
            None => true,
            Some(_) if super::grid::is_fixed_pour_stub(trace) => true,
            Some(n) => n != net,
        };
        if block {
            g.block_segment_with_radius(
                trace.x1,
                trace.y1,
                trace.x2,
                trace.y2,
                trace.width / 2.0 + max_w / 2.0 + RRR_CLEARANCE,
            );
        }
    }
    Some(g)
}

/// True when every cell a segment sweeps (with `radius` halo) is free.
fn segment_free(g: &RouteGrid, x1: f64, y1: f64, x2: f64, y2: f64, radius: f64) -> bool {
    let steps = ((x2 - x1).hypot(y2 - y1) / (g.cell * 0.5)).ceil() as usize + 1;
    for index in 0..=steps {
        let ratio = index as f64 / steps as f64;
        let x = x1 + (x2 - x1) * ratio;
        let y = y1 + (y2 - y1) * ratio;
        let (c0, r0) = g.cell_of(x - radius, y - radius);
        let (c1, r1) = g.cell_of(x + radius, y + radius);
        for r in r0..=r1 {
            for c in c0..=c1 {
                if g.is_blocked(c, r) {
                    return false;
                }
            }
        }
    }
    true
}

/// Total length of a polyline (sum of segment lengths).
fn polyline_len(pts: &[(f64, f64)]) -> f64 {
    pts.windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum()
}

/// Solve for the excursion after replacing each right angle with a
/// 45-degree chamfer. There are 2*n + 2 chamfers, including both
/// transitions to the baseline. Solve both branches of c = min(a/2, cap).
fn excursion(extra: f64, n: f64, cap: f64) -> f64 {
    let loss = (2. * n + 2.) * (2.0 - std::f64::consts::SQRT_2);
    (extra / (2. * n - loss / 2.)).min((extra + loss * cap) / (2. * n))
}

/// Local coordinates follow the directed run. Successive teeth share one
/// straight riser across the baseline. Leave both original tangents intact.
fn accordion(len: f64, teeth: usize, a: f64, c: f64, flat: f64, lead: f64) -> Vec<(f64, f64)> {
    let mut x = lead;
    let mut pts = vec![(0., 0.), (x, 0.)];
    for k in 0..teeth {
        let y = if k % 2 == 0 { a } else { -a };
        if k == 0 {
            x += c;
            if a > 2. * c {
                pts.push((x, c));
            }
        }
        if k > 0 || a > 2. * c {
            pts.push((x, y - c.copysign(y)));
        }
        x += c;
        pts.push((x, y));
        x += flat;
        pts.push((x, y));
        x += c;
        if k + 1 < teeth || a > 2. * c {
            pts.push((x, y - c.copysign(y)));
        }
        if k + 1 == teeth {
            if a > 2. * c {
                pts.push((x, c.copysign(y)));
            }
            pts.push((x + c, 0.));
        }
    }
    pts.push((len, 0.));
    pts
}

// ── Curved (∩/∪) interactive meander ────────────────────────────────────────
// The interactive 等張配線 tool asks the backend for the meander geometry it
// should preview / commit. The meander alternates a ∩ (inverted-U) wave that
// rises from the centreline to a flat at +a (A_max) and falls back, and a ∪ (U)
// wave that falls to a flat at -a_min (A_min) and rises back — every wave is
// built from STRAIGHT vertical legs + corners that are TRUE CIRCULAR ARCS of
// radius r (the r in the reference diagram), and consecutive waves connect AT
// THE CENTRELINE (user: '上にも下にもU字型になるはず'). Both the top and the
// bottom are proper rounded U-shapes whose corners are genuine arcs of radius r
// (user: '上下のU字について、円弧rになるはず').
// Returns a densely-tessellated polyline; consecutive points are short straight
// segments, so the renderer and the board model (straight segments) show a
// smooth curve.

/// Sample a cubic Bezier into `steps`+1 points (including both endpoints).
fn bezier_curve(
    p0: (f64, f64),
    c1: (f64, f64),
    c2: (f64, f64),
    p3: (f64, f64),
    steps: usize,
) -> Vec<(f64, f64)> {
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let u = 1.0 - t;
        let x =
            u * u * u * p0.0 + 3.0 * u * u * t * c1.0 + 3.0 * u * t * t * c2.0 + t * t * t * p3.0;
        let y =
            u * u * u * p0.1 + 3.0 * u * u * t * c1.1 + 3.0 * u * t * t * c2.1 + t * t * t * p3.1;
        pts.push((x, y));
    }
    pts
}

/// Sample a TRUE circular arc of radius `r` centred at `center`, from point
/// `from` to point `to`, sweeping the SHORT way (<= 180°). Returns `steps`
/// points (excluding the start point). This is a genuine circle arc — not a
/// Bezier approximation — so the ∩/∪ U-corners are perfectly round (radius r).
fn arc_pts(center: (f64, f64), from: (f64, f64), to: (f64, f64), steps: usize) -> Vec<(f64, f64)> {
    let (cx, cy) = center;
    let r = (from.0 - cx).hypot(from.1 - cy);
    let a0 = (from.1 - cy).atan2(from.0 - cx);
    let a1 = (to.1 - cy).atan2(to.0 - cx);
    let mut da = a1 - a0;
    if da > std::f64::consts::PI {
        da -= 2.0 * std::f64::consts::PI;
    }
    if da < -std::f64::consts::PI {
        da += 2.0 * std::f64::consts::PI;
    }
    let mut pts = Vec::with_capacity(steps);
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let a = a0 + da * t;
        pts.push((cx + r * a.cos(), cy + r * a.sin()));
    }
    pts
}

/// Tessellation density for the smooth Bezier exit corner.
const BEZIER_STEPS: usize = 10;

/// Cubic-Bezier constant for a quarter-circle corner (circle approximation).
const BEZIER_QUARTER: f64 = 0.5522847498;

/// Number of segments to tessellate a circular-arc U-corner (more = rounder).
const ARC_STEPS: usize = 12;

/// Corner radius for the ∩/∪ meander (the `r` in the reference diagram).
/// Set to the maximum allowed (a/2) so the quarter-circle arcs fill the entire
/// arch — the wave IS the arc, with zero-length straight legs at the top.
fn meander_corner_r(a: f64) -> f64 {
    (a * 0.5).max(1.5)
}

/// Horizontal amplitude-flat length (the width `s` of the Ω loop top).
/// Set to 0 — the two quarter-circle arcs meet directly at the apex, forming
/// a pure circular arch (no flat section between them).
fn meander_flat(_a: f64) -> f64 {
    0.0
}

/// Depth BELOW the centreline (A_min) that the ∪ waves reach: the meander
/// alternates ∩ waves peaking at +a (A_max) and ∪ waves dipping to -a_min.
fn meander_dip(a: f64) -> f64 {
    (a * 0.5).max(2.0)
}

/// Alternating ∩/∪ meander for a horizontal run (x0,y0)->(x1,y0), matching the
/// reference diagram (A_max / A_min / s / r): the trace rises from the
/// centreline up a straight leg to the A_max flat (∩ — an inverted U), rounds
/// the corners with TRUE CIRCULAR ARCS of radius r, falls back to the
/// centreline, then falls straight down a leg to the A_min flat (∪ — a U),
/// rounds the corners, and rises back to the centreline — repeating ∩/∪
/// alternately, each wave connected at the centreline. Both the top and the
/// bottom are proper rounded U-shapes whose corners are genuine arcs of radius
/// r. Ends with a straight continuation.
fn curved_serpentine_h(x0: f64, y0: f64, x1: f64, teeth: usize, a: f64) -> Vec<(f64, f64)> {
    if teeth == 0 {
        return vec![(x0, y0), (x1, y0)];
    }
    let s = meander_flat(a);
    let a_min = meander_dip(a);
    let r = meander_corner_r(a);
    let top = y0 + a;
    let bot = y0 - a_min;
    let kq = BEZIER_QUARTER * r;
    let mut pts: Vec<(f64, f64)> = vec![(x0, y0)];
    let mut x = x0;
    // entry: centreline (going +x) rounds into the first ∩ arc, ending going
    // DOWN so the ∩ top-left arc (which also starts DOWN) connects smoothly
    // (a forward true-arc right->down entry doesn't exist, so use a Bezier).
    pts.extend(
        bezier_curve(
            (x, y0),
            (x + kq, y0),
            (x + r, y0 + r + kq),
            (x + r, y0 + r),
            BEZIER_STEPS,
        )
        .into_iter()
        .skip(1),
    );
    x += r;
    for k in 0..teeth {
        if k % 2 == 0 {
            // ∩ (inverted U): rise to the A_max apex, round the corners, fall
            // back to the centreline.  Both arcs share centre (x+r, top-r),
            // meeting at the apex with tangent LEFT.
            pts.push((x, top - r)); // straight up-leg
            pts.extend(arc_pts(
                (x + r, top - r),
                (x, top - r),
                (x + r, top),
                ARC_STEPS,
            ));
            x += r;
            pts.push((x + s, top)); // straight flat at A_max (width s)
            x += s;
            pts.extend(arc_pts((x, top - r), (x, top), (x + r, top - r), ARC_STEPS));
            x += r;
            if k + 1 < teeth {
                pts.push((x, y0)); // down-leg to the centreline (interior)
            } else {
                pts.push((x, y0 + r)); // down-leg ends r above centreline for the exit arc
            }
        } else {
            // ∪ (U): fall to the A_min flat, round the corners, rise back to the
            // centreline.  Both arcs share centre (x+r, bot+r), meeting at the
            // dip with tangent RIGHT.
            pts.push((x, bot + r)); // straight down-leg
            pts.extend(arc_pts(
                (x + r, bot + r),
                (x, bot + r),
                (x + r, bot),
                ARC_STEPS,
            ));
            x += r;
            pts.push((x + s, bot)); // straight flat at A_min (width s)
            x += s;
            pts.extend(arc_pts((x, bot + r), (x, bot), (x + r, bot + r), ARC_STEPS));
            x += r;
            pts.push((x, y0)); // straight up-leg to the centreline
        }
    }
    // exit: turn the last vertical leg back to +x at the centreline
    if (teeth - 1).is_multiple_of(2) {
        // last wave was a ∩: down-leg ended at (x, y0+r) going DOWN; true
        // quarter-circle arc (radius r, centre (x+r, y0+r)) to (x+r, y0) RIGHT
        pts.extend(arc_pts(
            (x + r, y0 + r),
            (x, y0 + r),
            (x + r, y0),
            ARC_STEPS,
        ));
    } else {
        // last wave was a ∪: up-leg at (x, y0) going UP; smooth Bezier corner
        // to (x+r, y0) RIGHT (a clean forward quarter-circle doesn't exist for
        // the up→right turn at the centreline)
        pts.extend(
            bezier_curve(
                (x, y0),
                (x, y0 + kq),
                (x + r - kq, y0),
                (x + r, y0),
                BEZIER_STEPS,
            )
            .into_iter()
            .skip(1),
        );
    }
    pts.push((x1, y0));
    pts
}

/// Vertical version of `curved_serpentine_h` for a run (x0,y0)->(x0,y1).
/// Implemented as the horizontal meander with x/y swapped, which keeps the
/// meander inside the run's own axis span (the perpendicular only is free).
fn curved_serpentine_v(x0: f64, y0: f64, y1: f64, teeth: usize, a: f64) -> Vec<(f64, f64)> {
    let pts = curved_serpentine_h(y0, x0, y1, teeth, a);
    pts.into_iter().map(|(px, py)| (py, px)).collect()
}

/// How many ∩/∪ waves fit inside a run of `run_len` at amplitude `a`.
/// Each wave (∩ or ∪) consumes exactly 2r + s horizontally, plus the entry/exit
/// corners (2r total), so the total for `t` waves is t*(2r+s) + 2r.
fn curved_teeth_fit(run_len: f64, a: f64) -> usize {
    let s = meander_flat(a);
    let r = meander_corner_r(a);
    let per = 2.0 * r + s;
    if per <= 0.0 {
        return 0;
    }
    (((run_len - 2.0 * r) / per).floor().max(0.0) as usize).min(24)
}

/// A straight run selected for interactive tuning (already normalized so the
/// meander grows inside the run's own span).
#[derive(Debug, Clone)]
pub struct MeanderRun {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// A tunable stored trace resolved by the server.  The browser never supplies
/// its geometry, net, layer, or width: those always come from the board that
/// will be changed.
#[derive(Debug, Clone)]
pub struct LengthTuneRun {
    pub trace_id: String,
    pub net: String,
    pub layer: String,
    pub width: f64,
    pub run: MeanderRun,
}

/// Result of computing the curved meander for one tuning drag.
#[derive(Debug)]
pub struct MeanderGeometry {
    /// Tessellated polyline from run start to run end (canvas units).
    pub points: Vec<(f64, f64)>,
    pub teeth: usize,
    pub amplitude: f64,
    pub full_len: f64,
    pub run_len: f64,
    /// Net total copper length including this meander.
    pub net_len: f64,
    /// target - net_len.
    pub delta: f64,
    pub horizontal: bool,
}

const LENGTH_TUNE_HIT_TOLERANCE: f64 = 8.0;
const LENGTH_TUNE_MIN_RUN_LENGTH: f64 = 12.0;

fn is_persisted_copper_layer(project: &Project, layer: &str) -> bool {
    if matches!(layer, "front_copper" | "back_copper") {
        return true;
    }
    let Some(index) = layer
        .strip_prefix("in")
        .and_then(|value| value.strip_suffix("_copper"))
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return false;
    };
    let layer_count = project.board.layer_count.clamp(2, 20);
    (1..layer_count.saturating_sub(1)).contains(&index)
}

/// Resolve the trace a user intends to tune from the persisted board.  A
/// trace-id request is used after the initial pointer selection; it is still
/// checked against the board so stale previews cannot write arbitrary copper.
pub fn resolve_length_tune_run(
    project: &Project,
    pointer: (f64, f64),
    trace_id: Option<&str>,
    visible_layers: Option<&[String]>,
) -> Result<LengthTuneRun, String> {
    if !pointer.0.is_finite() || !pointer.1.is_finite() {
        return Err("pointer coordinates must be finite".to_string());
    }
    let minimum_width = project.design_rules.min_track_width;
    if !minimum_width.is_finite() || minimum_width <= 0.0 {
        return Err("project minimum track width must be finite and positive".to_string());
    }
    let is_visible = |trace: &BoardTrace| {
        visible_layers
            .map(|layers| layers.iter().any(|layer| layer == &trace.layer))
            .unwrap_or(true)
    };
    let normalise = |trace: &BoardTrace| -> Option<LengthTuneRun> {
        let net = trace.net_name.clone()?;
        if trace.bulge != 0. || net.is_empty() || !is_visible(trace) || !is_persisted_copper_layer(project, &trace.layer)
        {
            return None;
        }
        if !trace.width.is_finite() || trace.width <= 0.0 || trace.width < minimum_width {
            return None;
        }
        let horizontal = (trace.y1 - trace.y2).abs() < 0.01;
        let vertical = (trace.x1 - trace.x2).abs() < 0.01;
        let run_len = trace.length();
        if (!horizontal && !vertical) || run_len < LENGTH_TUNE_MIN_RUN_LENGTH {
            return None;
        }
        let run = if horizontal {
            MeanderRun {
                x0: trace.x1.min(trace.x2),
                y0: trace.y1,
                x1: trace.x1.max(trace.x2),
                y1: trace.y2,
            }
        } else {
            MeanderRun {
                x0: trace.x1,
                y0: trace.y1.min(trace.y2),
                x1: trace.x2,
                y1: trace.y1.max(trace.y2),
            }
        };
        Some(LengthTuneRun {
            trace_id: trace.id.clone(),
            net,
            layer: trace.layer.clone(),
            width: trace.width,
            run,
        })
    };

    if let Some(trace_id) = trace_id {
        let trace = project
            .board
            .traces
            .iter()
            .find(|trace| trace.id == trace_id)
            .ok_or_else(|| format!("trace not found: {trace_id}"))?;
        return normalise(trace).ok_or_else(|| {
            "the selected trace must be a visible, net-bearing, axis-aligned run at least 2 mm long"
                .to_string()
        });
    }

    project
        .board
        .traces
        .iter()
        .filter_map(normalise)
        .filter_map(|run| {
            let distance = if (run.run.y1 - run.run.y0).abs() < 0.01 {
                (pointer.0 >= run.run.x0 - LENGTH_TUNE_HIT_TOLERANCE
                    && pointer.0 <= run.run.x1 + LENGTH_TUNE_HIT_TOLERANCE)
                    .then_some((pointer.1 - run.run.y0).abs())
            } else {
                (pointer.1 >= run.run.y0 - LENGTH_TUNE_HIT_TOLERANCE
                    && pointer.1 <= run.run.y1 + LENGTH_TUNE_HIT_TOLERANCE)
                    .then_some((pointer.0 - run.run.x0).abs())
            };
            distance
                .filter(|distance| *distance <= LENGTH_TUNE_HIT_TOLERANCE)
                .map(|distance| (distance, run))
        })
        .min_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, run)| run)
        .ok_or_else(|| {
            "no visible, net-bearing, axis-aligned trace of at least 2 mm was selected".to_string()
        })
}

/// Compute a length-tuning preview entirely from the stored board.
pub fn preview_length_tune(
    project: &Project,
    pointer: (f64, f64),
    trace_id: Option<&str>,
    visible_layers: Option<&[String]>,
    target: f64,
    tolerance: f64,
) -> Result<(LengthTuneRun, MeanderGeometry), String> {
    if !target.is_finite() || target <= 0.0 {
        return Err("target must be a finite positive length".to_string());
    }
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err("tolerance must be finite and non-negative".to_string());
    }
    let run = resolve_length_tune_run(project, pointer, trace_id, visible_layers)?;
    let base = net_total_length(project, &run.net);
    if base >= target - tolerance {
        return Err(format!(
            "{} already reaches the target ({:.1} / {:.1})",
            run.net, base, target
        ));
    }
    let requested_amplitude = if (run.run.y1 - run.run.y0).abs() < 0.01 {
        (pointer.1 - run.run.y0).abs()
    } else {
        (pointer.0 - run.run.x0).abs()
    };
    let geometry = meander_geometry(project, &run.net, target, requested_amplitude, &run.run);
    Ok((run, geometry))
}

/// Replace a stored straight trace with the server-computed meander and return
/// the new geometry.  IDs are allocated here, at the persistence boundary.
pub fn commit_length_tune(
    project: &mut Project,
    pointer: (f64, f64),
    trace_id: &str,
    target: f64,
    tolerance: f64,
) -> Result<(LengthTuneRun, MeanderGeometry), String> {
    let (run, geometry) =
        preview_length_tune(project, pointer, Some(trace_id), None, target, tolerance)?;
    if geometry.teeth == 0 || geometry.points.len() < 2 {
        return Err("drag farther from the trace to create a meander".to_string());
    }
    let trace_index = project
        .board
        .traces
        .iter()
        .position(|trace| trace.id == run.trace_id)
        .ok_or_else(|| format!("trace not found: {}", run.trace_id))?;
    let sequence = next_length_tune_sequence(project, &run.net);
    let replacements: Vec<BoardTrace> = geometry
        .points
        .windows(2)
        .enumerate()
        .map(|(index, points)| BoardTrace {
            bulge: 0.0,
            id: format!("lt-{}-{}-{}", run.net, sequence, index + 1),
            layer: run.layer.clone(),
            width: run.width,
            net_name: Some(run.net.clone()),
            x1: points[0].0,
            y1: points[0].1,
            x2: points[1].0,
            y2: points[1].1,
        })
        .collect();
    project
        .board
        .traces
        .splice(trace_index..=trace_index, replacements);
    Ok((run, geometry))
}

fn next_length_tune_sequence(project: &Project, net: &str) -> usize {
    loop {
        let sequence = LT_SEQ.fetch_add(1, Ordering::Relaxed);
        let prefix = format!("lt-{net}-{sequence}-");
        if !project
            .board
            .traces
            .iter()
            .any(|trace| trace.id.starts_with(&prefix))
        {
            return sequence;
        }
    }
}

/// Compute the curved meander for a drag: the requested amplitude is clamped to
/// the largest candidate that still fits at least one tooth (so dragging out
/// saturates the meander instead of collapsing it on short runs), then the
/// tooth count that lands the net length closest to `target` is chosen.
pub fn meander_geometry(
    project: &Project,
    net: &str,
    target: f64,
    requested_amp: f64,
    run: &MeanderRun,
) -> MeanderGeometry {
    let base_net_len = if net.is_empty() {
        0.0
    } else {
        net_total_length(project, net)
    };
    let run_len = (run.x1 - run.x0).hypot(run.y1 - run.y0).max(0.001);
    let horizontal = (run.y1 - run.y0).abs() < 0.01;
    const AMPS: [f64; 10] = [28.0, 24.0, 20.0, 16.0, 12.0, 10.0, 8.0, 6.0, 4.0, 3.0];
    // Pick the LARGEST candidate at or below the requested drag amplitude that
    // still fits at least one tooth, so dragging out grows the meander (it
    // saturates at the biggest amplitude the run can host instead of collapsing
    // to the smallest).
    let mut amplitude = 0.0;
    for &cand in AMPS.iter() {
        if cand <= requested_amp && curved_teeth_fit(run_len, cand) >= 1 {
            amplitude = cand;
            break;
        }
    }
    if amplitude <= 0.0 {
        let full_len = run_len;
        return MeanderGeometry {
            points: vec![(run.x0, run.y0), (run.x1, run.y1)],
            teeth: 0,
            amplitude: 0.0,
            full_len,
            run_len,
            net_len: base_net_len,
            delta: target - base_net_len,
            horizontal,
        };
    }
    let fit = curved_teeth_fit(run_len, amplitude);
    let mut best: Option<MeanderGeometry> = None;
    for teeth in 0..=fit {
        let pts = if horizontal {
            curved_serpentine_h(run.x0, run.y0, run.x1, teeth, amplitude)
        } else {
            curved_serpentine_v(run.x0, run.y0, run.y1, teeth, amplitude)
        };
        let full_len: f64 = pts
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .sum();
        let net_len = base_net_len - run_len + full_len;
        let delta = target - net_len;
        let better = match &best {
            None => true,
            Some(b) => {
                // Prefer landing closest to the target; when tied prefer teeth=0
                // (don't add a meander that overshoots for no gain).
                delta.abs() < b.delta.abs() - 1e-9
                    || (delta.abs() - b.delta.abs()).abs() < 1e-9 && teeth < b.teeth
            }
        };
        if better {
            best = Some(MeanderGeometry {
                points: pts,
                teeth,
                amplitude,
                full_len,
                run_len,
                net_len,
                delta,
                horizontal,
            });
        }
    }
    best.unwrap_or_else(|| MeanderGeometry {
        points: vec![(run.x0, run.y0), (run.x1, run.y1)],
        teeth: 0,
        amplitude: 0.0,
        full_len: run_len,
        run_len,
        net_len: base_net_len,
        delta: target - base_net_len,
        horizontal,
    })
}

/// One serpentine-placement pass over a net: for each axis-aligned run (longest
/// first, excluding already-consumed runs) try to host a serpentine sized to
/// the remaining delta; commit any that fit. Returns the total length added.
/// First exact match wins. Try fewer folds, wider spacing and both
/// polarities before increasing the tooth count.
fn choose_wave(
    len: f64,
    left: f64,
    spacing: f64,
    mut clear: impl FnMut(&[(f64, f64)]) -> bool,
) -> Option<(f64, Vec<(f64, f64)>)> {
    let mut best = None;
    let mut gain = 0.;
    for count in 1..=MAX_TEETH {
        let n = count as f64;
        let cap = spacing * 0.5;
        let target = excursion(left, n, cap).min(MAX_AMPLITUDE);
        for a in [
            target,
            target * 0.8,
            target * 0.6,
            target * 0.4,
            target * 0.25,
            cap,
        ] {
            if a > target || a < cap {
                continue;
            }
            let c = cap.min(a * 0.5);
            let room = len - 2. * spacing - (2. * n + 2.) * c;
            if room < n * spacing {
                continue;
            }
            for flat in [(room / n).min(spacing * 3.), spacing] {
                let slack = room - n * flat;
                for offset in [0.5, 0., 1.] {
                    let mut pts = accordion(len, count, a, c, flat, spacing + offset * slack);
                    let extra = polyline_len(&pts) - len;
                    if extra <= gain + 1e-8 || extra > left + 1e-8 {
                        continue;
                    }
                    if !clear(&pts) {
                        for p in &mut pts {
                            p.1 = -p.1;
                        }
                        if !clear(&pts) {
                            continue;
                        }
                    }
                    gain = extra;
                    best = Some((extra, pts));
                    if gain >= left - 1e-8 {
                        return best;
                    }
                }
            }
        }
    }
    best
}

/// One meander pass over a net's runs. The three `&mut` parameters are the
/// accumulators shared across passes, so they cannot collapse into a return.
#[allow(clippy::too_many_arguments)]
fn add_serpentine_pass(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    net: &str,
    remaining: f64,
    layer_count: usize,
    used_run_ids: &mut BTreeSet<String>,
    added: &mut Vec<BoardTrace>,
    removed_ids: &mut BTreeSet<String>,
) -> f64 {
    if remaining <= 0.0 {
        return 0.0;
    }
    // Longest axis-aligned runs first, skipping runs already consumed.
    let mut runs: Vec<BoardTrace> = project
        .board
        .traces
        .iter()
        .filter(|trace| trace.net_name.as_deref() == Some(net))
        .filter(|trace| {
            (trace.layer.starts_with("front_copper")
                || trace.layer.starts_with("back_copper")
                || trace.layer.starts_with("in"))
                && trace.bulge == 0.
                && !used_run_ids.contains(&trace.id)
                && !removed_ids.contains(&trace.id)
        })
        .filter(|trace| {
            let dx = (trace.x1 - trace.x2).abs();
            let dy = (trace.y1 - trace.y2).abs();
            dx.min(dy) < 1e-7 || (dx - dy).abs() < 1e-7
        })
        .cloned()
        .collect();
    runs.sort_by(|a, b| {
        (b.x2 - b.x1)
            .hypot(b.y2 - b.y1)
            .partial_cmp(&(a.x2 - a.x1).hypot(a.y2 - a.y1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let outline = board_outline_polygon(&project.board);
    let hdi_pads = project
        .design_rules
        .hdi_steps
        .is_some()
        .then(|| resolve_board_pads(project, library));
    let mut left = remaining;
    let mut total_added = 0.0;
    let mut consumed_this_pass: BTreeSet<String> = BTreeSet::new();
    for run in runs {
        if left <= 0.0 {
            break;
        }

        let run_len = (run.x2 - run.x1).hypot(run.y2 - run.y1);
        if run_len < 12.0 {
            continue;
        }
        let layer_index = layer_index(&run.layer, layer_count);
        let grid = if hdi_pads.is_none() {
            build_length_grid(
                project,
                library,
                net,
                &run.layer,
                layer_index,
                layer_count,
                90.,
            )
        } else {
            None
        };
        let exact = hdi_pads.as_ref().map(|pads| {
            reconstruct::clearance(
                project,
                &run,
                &[(run.x1, run.y1), (run.x2, run.y2)],
                &[],
                pads,
                true,
            )
        });
        let trace_w = run.width;
        let radius = trace_w / 2.0 + RRR_CLEARANCE;

        let ux = (run.x2 - run.x1) / run_len;
        let uy = (run.y2 - run.y1) / run_len;
        let world = |(x, y): (f64, f64)| (run.x1 + x * ux - y * uy, run.y1 + x * uy + y * ux);
        let gap = if exact.is_some() {
            project.design_rules.min_clearance
        } else {
            RRR_CLEARANCE
        };
        let spacing = 2. * trace_w + gap;
        // The foreign-copper grid deliberately omits this net. Avoid
        // shortcuts across its other runs, including waves staged this pass.
        let neighbors: Vec<_> = project
            .board
            .traces
            .iter()
            .chain(added.iter())
            .filter(|t| {
                t.id != run.id
                    && !removed_ids.contains(&t.id)
                    && t.layer == run.layer
                    && t.net_name == run.net_name
            })
            .collect();
        let best = choose_wave(run_len, left, spacing, |pts| {
            pts.windows(2).all(|w| {
                let a = world(w[0]);
                let b = world(w[1]);
                if (w[0].1 != 0. || w[1].1 != 0.)
                    && neighbors.iter().any(|t| {
                        let (p, q) =
                            closest_points_segment_segment(a, b, (t.x1, t.y1), (t.x2, t.y2));
                        let distance = (p.0 - q.0).hypot(p.1 - q.1);
                        !distance.is_finite() || distance < (trace_w + t.width) / 2. + gap
                    })
                {
                    return false;
                }
                if let Some(check) = &exact {
                    // The two baseline leads are subsets of the original run.
                    return (w[0].1 == 0. && w[1].1 == 0.) || check(a, b);
                }
                outline.as_deref().is_none_or(|poly| {
                    track_inside_outline(
                        a,
                        b,
                        poly,
                        project.design_rules.min_edge_clearance + trace_w / 2.,
                    )
                }) && grid
                    .as_ref()
                    .is_some_and(|g| segment_free(g, a.0, a.1, b.0, b.1, radius))
            })
        });
        if let Some((added_len, local)) = best {
            let mut pts: Vec<_> = local.into_iter().map(world).collect();
            *pts.last_mut().unwrap() = (run.x2, run.y2);
            // Commit: replace the straight run with the serpentine polyline.
            removed_ids.insert(run.id.clone());
            consumed_this_pass.insert(run.id.clone());
            let mut prev = pts[0];
            for &(x, y) in pts.iter().skip(1) {
                let id = loop {
                    let seq = LM_SEQ.fetch_add(1, Ordering::Relaxed);
                    let id = format!("lm-{net}-{seq}");
                    if !project
                        .board
                        .traces
                        .iter()
                        .chain(added.iter())
                        .any(|t| t.id == id)
                        && !project.board.vias.iter().any(|v| v.id == id)
                    {
                        break id;
                    }
                };
                added.push(BoardTrace {
                    bulge: 0.0,
                    id,
                    layer: run.layer.clone(),
                    width: trace_w,
                    net_name: Some(net.to_string()),
                    x1: prev.0,
                    y1: prev.1,
                    x2: x,
                    y2: y,
                });
                prev = (x, y);
            }
            left -= added_len;
            total_added += added_len;
        }
    }
    used_run_ids.extend(consumed_this_pass);
    total_added
}

/// Length-match a set of nets to a common target (default: the longest routed
/// net in the group) within `tolerance`. Mutates `project.board.traces` in
/// place, inserting serpentines on short nets.
#[allow(clippy::too_many_arguments)]
pub fn match_lengths(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    nets: &[String],
    target: Option<f64>,
    tolerance: f64,
    layer_count: usize,
) -> Vec<LengthMatchResult> {
    let nets: Vec<String> = if nets.is_empty() {
        let mut seen = BTreeSet::new();
        project
            .board
            .traces
            .iter()
            .filter_map(|trace| trace.net_name.clone())
            .filter(|n| seen.insert(n.clone()))
            .collect()
    } else {
        nets.to_vec()
    };
    if nets.is_empty() {
        return Vec::new();
    }
    let group_target = target.unwrap_or_else(|| net_group_target(project, &nets));
    let tol = tolerance.max(1e-6);
    let original = project
        .design_rules
        .hdi_steps
        .is_some()
        .then(|| project.board.traces.clone());
    let lc = layer_count.max(project.board.layer_count).clamp(2, 20);
    let mut results = Vec::new();
    for net in &nets {
        let before = net_total_length(project, net);
        if before >= group_target - tol || before <= 0.0 {
            results.push(LengthMatchResult {
                net: net.clone(),
                before,
                after: before,
                traces_added: 0,
                target: group_target,
            });
            continue;
        }
        let mut added: Vec<BoardTrace> = Vec::new();
        let mut removed_ids: BTreeSet<String> = BTreeSet::new();
        let mut used_run_ids: BTreeSet<String> = BTreeSet::new();
        let mut added_len_total = 0.0;
        // Insert serpentines (across as many runs as needed) until within
        // tolerance or no room remains.
        for _ in 0..MAX_PASSES {
            let current = before + added_len_total;
            let needed = group_target - current;
            if needed <= tol {
                break;
            }
            let got = add_serpentine_pass(
                project,
                library,
                net,
                needed,
                lc,
                &mut used_run_ids,
                &mut added,
                &mut removed_ids,
            );
            if got <= 0.0 {
                break; // no more room
            }
            added_len_total += got;
        }
        if !added.is_empty() {
            project
                .board
                .traces
                .retain(|trace| !removed_ids.contains(&trace.id));
            project.board.traces.extend(added.clone());
        }
        results.push(LengthMatchResult {
            net: net.clone(),
            before,
            after: net_total_length(project, net),
            traces_added: added.len(),
            target: group_target,
        });
    }
    let tuned: Vec<_> = results
        .iter()
        .filter(|r| r.traces_added > 0)
        .map(|r| r.net.clone())
        .collect();
    if let Some(original) = original.filter(|_| !tuned.is_empty()) {
        let candidate = std::mem::replace(&mut project.board.traces, original);
        let baseline = reconstruct::connected(project, library);
        reconstruct::commit(project, library, &baseline, &candidate, &tuned);
        for r in &mut results {
            r.after = net_total_length(project, &r.net);
            if (r.after - r.before).abs() < 1e-7 {
                r.traces_added = 0;
            }
        }
    }
    let accepted: Vec<_> = results
        .iter()
        .filter(|r| r.traces_added > 0)
        .map(|r| r.net.clone())
        .collect();
    reconstruct_lengths(project, library, &accepted);
    round_lengths(project, library, &accepted);
    if !accepted.is_empty() {
        for r in &mut results {
            r.after = net_total_length(project, &r.net);
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_wave_uses_only_octilinear_legs() {
        for target in [3.1, 12.34, 39.7, 200.] {
            let (gain, p) = choose_wave(200., target, 5., |_| true).unwrap();
            assert!((gain - target).abs() < 1e-8);
            assert_eq!(p[0], (0., 0.));
            assert_eq!(p.last(), Some(&(200., 0.)));
            for w in p.windows(2) {
                let dx = w[1].0 - w[0].0;
                let dy = (w[1].1 - w[0].1).abs();
                assert!(dx >= 0. && dx + dy > 1e-8);
                assert!(dx == 0. || dy == 0. || (dx - dy).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn wave_can_flip_and_never_overshoots() {
        let (gain, p) = choose_wave(100., 13., 5., |pts| pts.iter().all(|v| v.1 <= 0.)).unwrap();
        assert!((gain - 13.).abs() < 1e-8 && p.iter().any(|v| v.1 < 0.));
        assert!(choose_wave(100., 0.01, 5., |_| true).is_none());
        assert!(choose_wave(12., 13., 5., |_| true).is_none());
    }

    #[test]
    fn curved_serpentine_is_smooth_and_longer() {
        // A single Ω loop on a 100-unit run at amplitude 10: the polyline must be
        // densely tessellated, peak above +a, dip below the centreline (A_min),
        // and be strictly longer than the run.
        let pts = curved_serpentine_h(0.0, 0.0, 100.0, 2, 10.0);
        let len = polyline_len(&pts);
        assert!(
            len > 100.0,
            "curved meander not longer than straight: {len}"
        );
        let ys: Vec<f64> = pts.iter().map(|&(_, y)| y).collect();
        assert!(
            ys.iter().any(|&y| y > 9.5) && ys.iter().any(|&y| y < -4.5),
            "Ω meander must peak above +a and dip below the centreline: max={:?} min={:?}",
            ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
            ys.iter().cloned().fold(f64::INFINITY, f64::min),
        );
        // Tessellation: the S-curves imply many points per tooth.
        assert!(
            pts.len() > 20,
            "expected a dense tessellated polyline, got {}",
            pts.len()
        );
    }

    #[test]
    fn curved_serpentine_v_stays_inside_the_run() {
        // Vertical run (0,0)->(0,100): the meander must wave left/right but
        // stay within the run's own y-span [0, 100].
        let pts = curved_serpentine_v(0.0, 0.0, 100.0, 2, 10.0);
        let len = polyline_len(&pts);
        assert!(
            len > 100.0,
            "vertical meander not longer than straight: {len}"
        );
        let xs: Vec<f64> = pts.iter().map(|&(x, _)| x).collect();
        assert!(
            xs.iter().any(|&x| x > 9.5) && xs.iter().any(|&x| x < -4.5),
            "vertical meander must wave left of the run and dip right of it"
        );
        let ys: Vec<f64> = pts.iter().map(|&(_, y)| y).collect();
        let max_y = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_y = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(
            max_y <= 100.0 + 1e-6,
            "vertical meander overshoots the run end: {max_y}"
        );
        assert!(
            min_y >= -1e-6,
            "vertical meander overshoots the run start: {min_y}"
        );
    }

    #[test]
    fn curved_serpentine_stays_within_amplitude() {
        // The Ω meander must never exceed the peak line +a (A_max): with
        // centreline y0=0 and amplitude 20 the polyline must stay in
        // [-a_min, +20] (a 270->0 arc overshoot bug used to reach y0+a+r).
        let pts = curved_serpentine_h(0.0, 0.0, 300.0, 3, 20.0);
        let ys: Vec<f64> = pts.iter().map(|&(_, y)| y).collect();
        let max_y = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_y = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(
            max_y <= 20.0 + 1e-6,
            "meander overshoots +amplitude: {max_y}"
        );
        assert!(
            min_y >= -20.0 - 1e-6,
            "meander overshoots -amplitude: {min_y}"
        );
    }

    #[test]
    fn curved_serpentine_is_an_omega_loop() {
        // KiCad Ω-loop shape: every wave peaks at EXACTLY +a (A_max) and the
        // inter-wave dips go a little below the centreline (A_min), never as
        // deep as -a. With a=20 the polyline must reach +20, dip below 0, and
        // stay above -dip; it must also stay inside the run's own x-span.
        let pts = curved_serpentine_h(0.0, 0.0, 300.0, 3, 20.0);
        let ys: Vec<f64> = pts.iter().map(|&(_, y)| y).collect();
        let max_y = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_y = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(
            (max_y - 20.0).abs() < 1e-6,
            "peaks must reach exactly +a: {max_y}"
        );
        assert!(min_y < -0.5, "dips must go below the centreline: {min_y}");
        assert!(min_y >= -10.0 - 1e-6, "dips must not exceed -dip: {min_y}");
        let xs: Vec<f64> = pts.iter().map(|&(x, _)| x).collect();
        assert!(
            xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max) <= 300.0 + 1e-6,
            "Ω meander overshoots the run end"
        );
    }

    #[test]
    fn curved_meander_geometry_lands_near_target() {
        // A 10.4mm (104-unit) net with a 21.9-unit run, target 260 units.
        let mut project = Project {
            id: "t".into(),
            name: "t".into(),
            ..Project::default()
        };
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "a".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("SD_D1".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 50.0,
            y2: 0.0,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "b".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("SD_D1".into()),
            x1: 50.0,
            y1: 0.0,
            x2: 100.0,
            y2: 0.0,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "c".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("SD_D1".into()),
            x1: 100.0,
            y1: 0.0,
            x2: 104.0,
            y2: 0.0,
        });
        let run = MeanderRun {
            x0: 0.0,
            y0: 0.0,
            x1: 21.9,
            y1: 0.0,
        };
        // Large requested amplitude gets clamped to the LARGEST that fits (not
        // the smallest): for a 21.9-unit run the S-curve span (3.5a+2) makes 5
        // the largest amplitude that still hosts >=1 wave.
        let geo = meander_geometry(&project, "SD_D1", 260.0, 40.0, &run);
        assert!(geo.teeth >= 1, "expected at least one tooth");
        assert!(
            geo.amplitude >= 4.0,
            "amplitude should clamp to the largest fitting value, got {}",
            geo.amplitude
        );
        // The net grows by the meander delta (no shrinkage) and delta shrinks.
        assert!(
            geo.net_len >= 104.0,
            "net length must not shrink: {}",
            geo.net_len
        );
        assert!(
            geo.delta < 260.0 - 104.0,
            "delta should be smaller than without tuning"
        );
        // Horizontal run must stay inside the run's own span (no overshoot).
        let xs: Vec<f64> = geo.points.iter().map(|&(x, _)| x).collect();
        assert!(
            xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max) <= 21.9 + 1e-6,
            "meander must not overshoot the run end"
        );
    }

    #[test]
    fn net_total_length_sums_segments() {
        let mut project = Project {
            id: "t".into(),
            name: "t".into(),
            ..Project::default()
        };
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "a".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("N1".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 30.0,
            y2: 40.0, // 50 long
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "b".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("N1".into()),
            x1: 30.0,
            y1: 40.0,
            x2: 30.0,
            y2: 60.0, // 20 long
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "c".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("OTHER".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 100.0,
            y2: 0.0,
        });
        assert_eq!(net_total_length(&project, "N1"), 70.0);
        assert_eq!(
            net_group_target(&project, &["N1".into(), "OTHER".into()]),
            100.0
        );
    }

    #[test]
    fn length_match_honors_the_configured_edge_gap_for_the_emitted_width() {
        let mut project = Project::default();
        project.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.0,
            0.0,
            160.0,
            30.0,
            Default::default(),
        ));
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "short".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("N".into()),
            x1: 20.0,
            y1: 15.0,
            x2: 140.0,
            y2: 15.0,
        });
        // Constrain the edge so even the smallest admissible excursion
        // cannot fit, then allow the minimum excursion (2.6) plus half-width (0.8).
        for (gap, fits) in [(11.61, false), (11.60, true)] {
            let mut board = project.clone();
            board.design_rules.min_edge_clearance = gap;
            let result = match_lengths(
                &mut board,
                &HashMap::new(),
                &["N".into()],
                Some(132.0),
                0.5,
                2,
            );
            assert_eq!(result[0].traces_added > 0, fits);
        }
    }

    #[test]
    fn reversed_and_diagonal_runs_keep_width_and_endpoints() {
        for (x, y) in [(50., 150.), (150., 150.), (150., 50.)] {
            let mut board = Project::default();
            board.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: "run".into(),
                layer: "front_copper".into(),
                width: 0.8,
                net_name: Some("N".into()),
                x1: x,
                y1: y,
                x2: 50.,
                y2: 50.,
            });
            let target = (x - 50.).hypot(y - 50.) + 17.31;
            let results = match_lengths(
                &mut board,
                &HashMap::new(),
                &["N".into()],
                Some(target),
                0.001,
                2,
            );
            let ts = &board.board.traces;
            assert!((results[0].after - target).abs() < 1e-7);
            assert_eq!((ts[0].x1, ts[0].y1), (x, y));
            let last = ts.last().unwrap();
            assert_eq!((last.x2, last.y2), (50., 50.));
            assert!(ts.iter().all(|t| t.width == 0.8));
            assert!(ts
                .windows(2)
                .all(|w| w[0].x2 == w[1].x1 && w[0].y2 == w[1].y1));
        }
    }

    #[test]
    fn match_lengths_adds_a_wavy_meander_to_a_short_net() {
        // A single net with one long horizontal run in open space (no parts,
        // no outline, so the clearance grid is only the trace itself).
        let mut project = Project {
            id: "t".into(),
            name: "t".into(),
            ..Project::default()
        };
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "ar-N1-0".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("N1".into()),
            x1: 100.0,
            y1: 100.0,
            x2: 300.0,
            y2: 100.0, // 200 long straight run
        });
        let library = HashMap::new();
        let results = match_lengths(
            &mut project,
            &library,
            &["N1".into()],
            Some(400.0), // need +200
            10.0,
            2,
        );
        let r = results.iter().find(|r| r.net == "N1").unwrap();
        // The meander must substantially lengthen the net.
        assert!(
            r.after > 380.0,
            "meander did not lengthen enough: before={} after={}",
            r.before,
            r.after
        );
        assert!(r.traces_added > 0, "no meander segments added");
        // The run is replaced by a woven accordion: check the resulting trace
        // alternates above/below the centerline y=100 (the "うねうね" wave).
        let segs: Vec<&BoardTrace> = project
            .board
            .traces
            .iter()
            .filter(|t| t.net_name.as_deref() == Some("N1"))
            .collect();
        let ys: Vec<f64> = segs.iter().flat_map(|t| [t.y1, t.y2]).collect();
        // The meander must wave above AND below the centreline (y=100) by more
        // than the trace's own thickness.
        assert!(
            ys.iter().any(|&y| y > 103.0) && ys.iter().any(|&y| y < 97.0),
            "meander does not wave above and below the run (ys {:?})",
            ys
        );
    }

    #[test]
    fn interactive_tune_resolves_persisted_trace_and_replaces_it_with_server_ids() {
        let mut project = Project {
            id: "tune".into(),
            name: "tune".into(),
            ..Project::default()
        };
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "stored-run".into(),
            layer: "front_copper".into(),
            width: 2.4,
            net_name: Some("SIG_P".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 120.0,
            y2: 0.0,
        });
        let (run, preview) = preview_length_tune(
            &project,
            (50.0, 5.0),
            None,
            Some(&["front_copper".to_string()]),
            300.0,
            5.0,
        )
        .expect("server should select its stored run");
        assert_eq!(run.trace_id, "stored-run");
        assert_eq!(run.net, "SIG_P");
        assert!(preview.teeth > 0);

        let (_run, committed) =
            commit_length_tune(&mut project, (50.0, 30.0), "stored-run", 300.0, 5.0)
                .expect("server should replace the stored run");
        assert!(committed.teeth > 0);
        assert!(project
            .board
            .traces
            .iter()
            .all(|trace| trace.id != "stored-run"));
        assert!(project
            .board
            .traces
            .iter()
            .all(|trace| trace.id.starts_with("lt-SIG_P-")));
        assert!(net_total_length(&project, "SIG_P") > 120.0);
    }

    #[test]
    fn interactive_tune_rejects_a_net_that_already_reaches_its_target() {
        let mut project = Project {
            id: "tune-target".into(),
            name: "tune-target".into(),
            ..Project::default()
        };
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "stored-run".into(),
            layer: "front_copper".into(),
            width: 2.4,
            net_name: Some("SIG".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 120.0,
            y2: 0.0,
        });
        let error = preview_length_tune(&project, (50.0, 5.0), None, None, 120.0, 1.0)
            .expect_err("already-reached net must not be tunable");
        assert!(error.contains("already reaches the target"));
    }

    #[test]
    fn interactive_tune_rejects_non_copper_or_rule_violating_source_traces() {
        let mut project = Project {
            id: "tune-invalid-source".into(),
            name: "tune-invalid-source".into(),
            ..Project::default()
        };
        project.design_rules.min_track_width = 2.0;
        project.board.traces.extend([
            BoardTrace {
                bulge: 0.0,
                id: "silk".into(),
                layer: "silkscreen".into(),
                width: 2.0,
                net_name: Some("SIG".into()),
                x1: 0.0,
                y1: 0.0,
                x2: 120.0,
                y2: 0.0,
            },
            BoardTrace {
                bulge: 0.0,
                id: "too-thin".into(),
                layer: "front_copper".into(),
                width: 1.5,
                net_name: Some("SIG".into()),
                x1: 0.0,
                y1: 20.0,
                x2: 120.0,
                y2: 20.0,
            },
        ]);

        assert!(
            preview_length_tune(&project, (50.0, 10.0), Some("silk"), None, 300.0, 5.0).is_err()
        );
        assert!(
            preview_length_tune(&project, (50.0, 30.0), Some("too-thin"), None, 300.0, 5.0)
                .is_err()
        );
    }
}
