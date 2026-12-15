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
mod span;
use super::*;
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::ComponentFootprint;
use core_rs::{BoardTrace, Project};
pub use reconstruct::{
    reconstruct_lengths, round_lengths, route_bezier_lengths, smooth_tuned_lengths,
    tune_dense_groups,
};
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
            for chord in trace.chords() {
                g.block_segment_with_radius(
                    chord.x1,
                    chord.y1,
                    chord.x2,
                    chord.y2,
                    trace.width / 2.0 + max_w / 2.0 + RRR_CLEARANCE + 0.01,
                );
            }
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
/// tangent quarter circle. There are 2*n + 2 arcs, including both
/// transitions to the baseline. Solve both branches of c = min(a/2, cap).
fn excursion(extra: f64, n: f64, cap: f64) -> f64 {
    let loss = (2. * n + 2.) * (2.0 - std::f64::consts::FRAC_PI_2);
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
            // Preserve the inflection even when the vertical riser vanishes.
            pts.push((x, c));
        }
        if k > 0 || a > 2. * c {
            pts.push((x, y - c.copysign(y)));
        }
        x += c;
        pts.push((x, y));
        if flat > 0. {
            x += flat;
            pts.push((x, y));
        }
        x += c;
        pts.push((x, y - c.copysign(y)));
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

// The accordion's diagonals are chords of quarter circles. Propagate
// the incoming tangent even when two consecutive arcs share a vertex.
fn wave_bulges(points: &[(f64, f64)]) -> Vec<f64> {
    let mut horizontal = true;
    points
        .windows(2)
        .map(|w| {
            let dx = w[1].0 - w[0].0;
            let dy = w[1].1 - w[0].1;
            if dx == 0. || dy == 0. {
                return 0.;
            }
            let sign = if horizontal {
                dy.signum()
            } else {
                -dy.signum()
            };
            horizontal = !horizontal;
            sign * (std::f64::consts::SQRT_2 - 1.)
        })
        .collect()
}

// Only clearance tests consume the sampled path. Persist exact arcs.
fn wave_samples(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = vec![points[0]];
    for (w, bulge) in points.windows(2).zip(wave_bulges(points)) {
        if bulge != 0. {
            // Quarter circle with bounded sagitta, without allocating trace IDs.
            let ((ax, ay), (bx, by)) = (w[0], w[1]);
            let (cx, cy) = if (by - ay) * bulge > 0. {
                (ax, by)
            } else {
                (bx, ay)
            };
            let sweep = std::f64::consts::FRAC_PI_2.copysign(bulge);
            let steps = (sweep.abs() * ((bx - ax) / 0.008).sqrt()).ceil().min(1024.) as usize;
            for i in 1..steps {
                let (s, c) = (sweep * i as f64 / steps as f64).sin_cos();
                out.push((
                    cx + c * (ax - cx) - s * (ay - cy),
                    cy + s * (ax - cx) + c * (ay - cy),
                ));
            }
            out.push(w[1]);
        } else {
            out.push(w[1]);
        }
    }
    out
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

/// Dimensions in mm, measured to the trace centreline.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeanderSettings {
    /// Raw mouse-down in canvas units. Omit for legacy whole-run tuning.
    #[serde(default)]
    pub start: Option<[f64; 2]>,
    pub min_amplitude_mm: f64,
    pub max_amplitude_mm: f64,
    pub spacing_mm: f64,
    pub radius_percent: f64,
}
impl Default for MeanderSettings {
    fn default() -> Self {
        Self {
            start: None,
            min_amplitude_mm: 0.1,
            max_amplitude_mm: 1.,
            spacing_mm: 0.6,
            radius_percent: 100.,
        }
    }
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
    edit: Option<span::Edit>,
    /// Tessellated polyline from run start to run end (canvas units).
    pub points: Vec<(f64, f64)>,
    // Exact centreline for persistence. Samples are display-only.
    vertices: Vec<(f64, f64)>,
    bulges: Vec<f64>,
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
    resolve_run(project, pointer, trace_id, visible_layers, false)
}

fn resolve_run(
    project: &Project,
    pointer: (f64, f64),
    trace_id: Option<&str>,
    visible_layers: Option<&[String]>,
    span: bool,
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
        let net = trace.net_name.clone().unwrap_or_default();
        let copper = is_persisted_copper_layer(project, &trace.layer);
        let silk = matches!(trace.layer.as_str(), "front_silkscreen" | "back_silkscreen");
        // Unassigned lines require an explicit pick. Never group them as one net.
        if (!span && trace.bulge != 0.)
            || !is_visible(trace)
            || (net.is_empty() && trace_id.is_none())
            || !(copper || (silk && net.is_empty()))
            || !trace.width.is_finite()
            || trace.width <= 0.
            || (copper && trace.width < minimum_width)
            || !trace.length().is_finite()
            || trace.length()
                < if span {
                    1e-6
                } else {
                    LENGTH_TUNE_MIN_RUN_LENGTH
                }
        {
            return None;
        }
        let run = MeanderRun {
            x0: trace.x1,
            y0: trace.y1,
            x1: trace.x2,
            y1: trace.y2,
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
            "the selected trace must be a visible, straight copper or silkscreen line at least 2 mm long"
                .to_string()
        });
    }

    project
        .board
        .traces
        .iter()
        .filter_map(normalise)
        .filter_map(|run| {
            let q = closest_point_on_segment(
                pointer,
                (run.run.x0, run.run.y0),
                (run.run.x1, run.run.y1),
            );
            let distance = (q.0 - pointer.0).hypot(q.1 - pointer.1);
            (distance <= LENGTH_TUNE_HIT_TOLERANCE).then_some((distance, run))
        })
        .min_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, run)| run)
        .ok_or_else(|| {
            "no visible, straight copper trace of at least 2 mm was selected".to_string()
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
    preview_length_tune_with_settings(
        project,
        pointer,
        trace_id,
        visible_layers,
        target,
        tolerance,
        MeanderSettings::default(),
    )
}

pub fn preview_length_tune_with_settings(
    project: &Project,
    pointer: (f64, f64),
    trace_id: Option<&str>,
    visible_layers: Option<&[String]>,
    target: f64,
    tolerance: f64,
    settings: MeanderSettings,
) -> Result<(LengthTuneRun, MeanderGeometry), String> {
    // Zero is the free-drag mode, only for an explicitly selected line.
    let free = target == 0. && trace_id.is_some();
    if !target.is_finite() || (target <= 0.0 && !free) {
        return Err("target must be a finite positive length".to_string());
    }
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err("tolerance must be finite and non-negative".to_string());
    }
    let run = resolve_run(
        project,
        pointer,
        trace_id,
        visible_layers,
        settings.start.is_some() && trace_id.is_some(),
    )?;
    let gap = if is_persisted_copper_layer(project, &run.layer) {
        project.design_rules.min_clearance
    } else {
        0.
    };
    let pitch = settings.spacing_mm * 10.;
    let radius = pitch * settings.radius_percent / 200.;
    if ![
        pitch,
        radius,
        settings.min_amplitude_mm,
        settings.max_amplitude_mm,
    ]
    .iter()
    .all(|v| v.is_finite() && *v > 0.)
        || settings.radius_percent > 100.
        || settings.min_amplitude_mm > settings.max_amplitude_mm
        || settings.max_amplitude_mm * 10. < 2. * radius - 1e-8
        || pitch < run.width + gap - 1e-8
        || radius < run.width / 2.
    {
        return Err(
            "Invalid meander dimensions: check amplitude, pitch, bend radius and copper clearance"
                .into(),
        );
    }
    if let Some([x, y]) = settings.start {
        if !x.is_finite() || !y.is_finite() || trace_id.is_none() {
            return Err("Select a valid start on a trace".into());
        }
        return span::plan(project, run, (x, y), pointer, target, tolerance, settings);
    }
    let dx = run.run.x1 - run.run.x0;
    let dy = run.run.y1 - run.run.y0;
    let base = if run.net.is_empty() {
        dx.hypot(dy)
    } else {
        net_total_length(project, &run.net)
    };
    if !free && base >= target - tolerance {
        return Err(format!(
            "{} already reaches the target ({:.1} / {:.1})",
            run.net, base, target
        ));
    }
    let normal = (dx * (pointer.1 - run.run.y0) - dy * (pointer.0 - run.run.x0)) / dx.hypot(dy);
    let drag = if dx.abs() > dy.abs() { normal } else { -normal };
    let limit = if free {
        base + 2. * MAX_TEETH as f64 * settings.max_amplitude_mm * 10.
    } else {
        target
    };
    let mut geometry = styled_wave(base, limit, drag, &run.run, settings);
    if free {
        geometry.delta = 0.;
    }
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
    commit_length_tune_with_settings(
        project,
        pointer,
        trace_id,
        target,
        tolerance,
        MeanderSettings::default(),
        &HashMap::new(),
    )
}

pub fn commit_length_tune_with_settings(
    project: &mut Project,
    pointer: (f64, f64),
    trace_id: &str,
    target: f64,
    tolerance: f64,
    settings: MeanderSettings,
    library: &HashMap<String, ComponentFootprint>,
) -> Result<(LengthTuneRun, MeanderGeometry), String> {
    let (run, geometry) = preview_length_tune_with_settings(
        project,
        pointer,
        Some(trace_id),
        None,
        target,
        tolerance,
        settings,
    )?;
    if geometry.teeth == 0 || geometry.points.len() < 2 {
        return Err("drag farther from the trace to create a meander".to_string());
    }
    let trace_index = project
        .board
        .traces
        .iter()
        .position(|trace| trace.id == run.trace_id)
        .ok_or_else(|| format!("trace not found: {}", run.trace_id))?;
    let source = &project.board.traces[trace_index];
    if let Some(edit) = &geometry.edit {
        edit.commit(project, &run, &geometry, library)?;
        return Ok((run, geometry));
    }
    if is_persisted_copper_layer(project, &source.layer) {
        let pads = resolve_board_pads(project, library);
        let path = &geometry.points;
        {
            let clear = reconstruct::clearance(project, source, path, &[], &pads, false);
            if !path.windows(2).all(|w| clear(w[0], w[1])) {
                return Err("Meander violates copper or board-edge clearance".into());
            }
        }
        // Interior taps cannot be moved together with a single selected run.
        let start = (source.x1, source.y1);
        let end = (source.x2, source.y2);
        let interior = |pt: (f64, f64)| {
            let q = closest_point_on_segment(pt, start, end);
            (q.0 - pt.0).hypot(q.1 - pt.1) < 1e-5 && q != start && q != end
        };
        if project.board.vias.iter().any(|v| {
            v.net_name == source.net_name && v.connects_layer(&source.layer) && interior((v.x, v.y))
        }) || pads
            .iter()
            .any(|p| p.net == source.net_name && interior((p.cx, p.cy)))
        {
            return Err("Split the run at the interior pad or via before tuning".into());
        }
        for t in project.board.traces.iter().filter(|t| {
            t.id != source.id && t.net_name == source.net_name && t.layer == source.layer
        }) {
            for segment in t.chords() {
                let a = (segment.x1, segment.y1);
                let b = (segment.x2, segment.y2);
                if interior(a) || interior(b) {
                    return Err("Split the run at the branch before tuning".into());
                }
                if path.windows(2).any(|w| {
                    let (u, v) = closest_points_segment_segment(w[0], w[1], a, b);
                    (u.0 - v.0).hypot(u.1 - v.1) < (source.width + t.width) / 2.
                        && (u.0 - start.0).hypot(u.1 - start.1) > source.width
                        && (u.0 - end.0).hypot(u.1 - end.1) > source.width
                }) {
                    return Err("Meander would touch another segment of this net".into());
                }
            }
        }
    }
    let sequence = next_length_tune_sequence(project, &run.net);
    let replacements: Vec<BoardTrace> = geometry
        .vertices
        .windows(2)
        .enumerate()
        .map(|(index, points)| BoardTrace {
            bulge: geometry.bulges[index],
            id: format!("lt-{}-{}-{}", run.net, sequence, index + 1),
            layer: run.layer.clone(),
            width: run.width,
            net_name: source.net_name.clone(),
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

pub fn meander_geometry(
    project: &Project,
    net: &str,
    target: f64,
    requested_amp: f64,
    run: &MeanderRun,
) -> MeanderGeometry {
    styled_wave(
        net_total_length(project, net),
        target,
        requested_amp,
        run,
        MeanderSettings::default(),
    )
}

// For n extrema, rounding the 2n+2 corners removes (2-π/2)r per
// corner. Solve the amplitude exactly before constructing any copper.
fn styled_wave(
    base: f64,
    target: f64,
    drag: f64,
    run: &MeanderRun,
    settings: MeanderSettings,
) -> MeanderGeometry {
    let dx = run.x1 - run.x0;
    let dy = run.y1 - run.y0;
    let len = dx.hypot(dy);
    let horizontal = dx.abs() > dy.abs();
    let pitch = settings.spacing_mm * 10.;
    let r = pitch * (settings.radius_percent / 200.);
    let floor = (settings.min_amplitude_mm * 10.).max(2. * r);
    let ceiling = (settings.max_amplitude_mm * 10.).min(drag.abs().max(floor));
    let mut best = None;
    let mut gain = 0.;
    if drag.abs() >= settings.min_amplitude_mm * 10. && len > 0. && ceiling >= floor - 1e-9 {
        for count in 1..=if settings.start.is_some() {
            span::MAX_TURNS
        } else {
            MAX_TEETH
        } {
            let n = count as f64;
            let lead = (len - n * pitch - 2. * r) / 2.;
            if lead < 1e-5 {
                break;
            }
            let loss = (2. * n + 2.) * (2. - std::f64::consts::FRAC_PI_2) * r;
            let a = ((target - base + loss) / (2. * n)).min(ceiling);
            let extra = 2. * n * a - loss;
            if a < floor - 1e-9 || extra <= gain + 1e-9 {
                continue;
            }
            best = Some((count, a.max(floor), lead));
            gain = extra;
        }
    }
    let (teeth, amplitude, lead) = best.unwrap_or_default();
    let local = if teeth == 0 {
        vec![(0., 0.), (len, 0.)]
    } else {
        accordion(len, teeth, amplitude, r, (pitch - 2. * r).max(0.), lead)
    };
    let side = if horizontal {
        drag.signum()
    } else {
        -drag.signum()
    };
    let world = |(x, y): (f64, f64)| {
        if x == 0. && y == 0. {
            return (run.x0, run.y0);
        }
        if x == len && y == 0. {
            return (run.x1, run.y1);
        }
        (
            run.x0 + (dx * x - dy * y * side) / len,
            run.y0 + (dy * x + dx * y * side) / len,
        )
    };
    MeanderGeometry {
        edit: None,
        points: wave_samples(&local).into_iter().map(world).collect(),
        bulges: wave_bulges(&local).into_iter().map(|b| b * side).collect(),
        vertices: local.into_iter().map(world).collect(),
        teeth,
        amplitude,
        full_len: len + gain,
        run_len: len,
        net_len: base + gain,
        delta: target - base - gain,
        horizontal,
    }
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
    // Prefer the same uniform, semicircular pattern as the editor
    // when it can absorb the whole deficit without crowding the run.
    let pitch = spacing.max(6.);
    let radius = pitch / 2.;
    for count in 2..=MAX_TEETH {
        let n = count as f64;
        let lead = (len - (n + 1.) * pitch) / 2.;
        if lead < spacing {
            break;
        }
        let a = (left + (2. * n + 2.) * (2. - std::f64::consts::FRAC_PI_2) * radius) / (2. * n);
        if a < pitch || a > 10. {
            continue;
        }
        let mut pts = accordion(len, count, a, radius, 0., lead);
        for _ in 0..2 {
            if clear(&wave_samples(&pts)) {
                return Some((left, pts));
            }
            for p in &mut pts {
                p.1 = -p.1;
            }
        }
    }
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
            // Prefer a semicircular cap. Separate the two quarter circles
            // only when opposite legs require more space or copper blocks it.
            let min_flat = (spacing - 2. * c).max(0.);
            if room < n * min_flat {
                continue;
            }
            for flat in [min_flat, spacing, (room / n).min(spacing * 3.)] {
                if n * flat > room + 1e-9 {
                    continue;
                }
                let slack = room - n * flat;
                for offset in [0.5, 0., 1.] {
                    let mut pts = accordion(len, count, a, c, flat, spacing + offset * slack);
                    let extra = 2. * n * a - (2. * n + 2.) * c * (2. - std::f64::consts::FRAC_PI_2);
                    if extra <= gain + 1e-8 || extra > left + 1e-8 {
                        continue;
                    }
                    if !clear(&wave_samples(&pts)) {
                        for p in &mut pts {
                            p.1 = -p.1;
                        }
                        if !clear(&wave_samples(&pts)) {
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
            .flat_map(BoardTrace::chords)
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
                        !distance.is_finite() || distance < (trace_w + t.width) / 2. + gap + 0.01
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
            let bulges = wave_bulges(&local);
            let mut pts: Vec<_> = local.into_iter().map(world).collect();
            *pts.last_mut().unwrap() = (run.x2, run.y2);
            // Commit: replace the straight run with the tangent serpentine.
            removed_ids.insert(run.id.clone());
            consumed_this_pass.insert(run.id.clone());
            let mut prev = pts[0];
            for (&(x, y), bulge) in pts.iter().skip(1).zip(bulges) {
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
                    bulge,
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
    fn exact_wave_has_continuous_tangents_and_exact_arc_length() {
        for target in [3.1, 12.34, 39.7, 200.] {
            let (gain, p) = choose_wave(200., target, 5., |_| true).unwrap();
            assert!((gain - target).abs() < 1e-8);
            assert_eq!(p[0], (0., 0.));
            assert_eq!(p.last(), Some(&(200., 0.)));
            if target > 10. {
                assert!(wave_bulges(&p).windows(2).any(|w| w[0] * w[1] > 0.));
            }
            let mut heading = 0_f64;
            let mut length = 0.;
            for (w, bulge) in p.windows(2).zip(wave_bulges(&p)) {
                let theta = (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0);
                assert!((theta - 2. * bulge.atan() - heading).abs() < 1e-8);
                heading = theta + 2. * bulge.atan();
                length += BoardTrace {
                    id: String::new(),
                    layer: String::new(),
                    net_name: None,
                    width: 1.,
                    x1: w[0].0,
                    y1: w[0].1,
                    x2: w[1].0,
                    y2: w[1].1,
                    bulge,
                }
                .length();
                let dx = w[1].0 - w[0].0;
                let dy = (w[1].1 - w[0].1).abs();
                assert!(dx >= 0. && dx + dy > 1e-8);
                assert!(dx == 0. || dy == 0. || (dx - dy).abs() < 1e-8);
            }
            assert!(heading.abs() < 1e-8);
            assert!((length - 200. - target).abs() < 1e-8);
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
    fn interactive_meander_uses_exact_pitch_and_alternating_tangent_arcs() {
        for vertical in [true, false] {
            for sign in [1., -1.] {
                for percent in [75., 100.] {
                    let run = MeanderRun {
                        x0: 0.,
                        y0: 0.,
                        x1: if vertical { 0. } else { 100. },
                        y1: if vertical { 100. } else { 0. },
                    };
                    let g = styled_wave(
                        100.,
                        125.,
                        sign * 10.,
                        &run,
                        MeanderSettings {
                            radius_percent: percent,
                            ..Default::default()
                        },
                    );
                    assert_eq!(g.teeth, 2);
                    assert!(g.delta.abs() < 1e-8);
                    let mut heading = if vertical {
                        std::f64::consts::FRAC_PI_2
                    } else {
                        0.
                    };
                    let mut total = 0.;
                    let mut legs = vec![];
                    for (w, b) in g.vertices.windows(2).zip(&g.bulges) {
                        let dx = w[1].0 - w[0].0;
                        let dy = w[1].1 - w[0].1;
                        let chord = dx.hypot(dy);
                        let half = 2. * b.atan();
                        assert!(chord > 1e-6 && (dy.atan2(dx) - half - heading).cos() > 1. - 1e-10);
                        heading += 2. * half;
                        if *b != 0. {
                            let radius = chord / (2. * half.sin().abs());
                            assert!((radius - 3. * percent / 100.).abs() < 1e-7);
                            total += radius * 2. * half.abs();
                        } else {
                            total += chord;
                            if if vertical {
                                dx.abs() > 1e-6
                            } else {
                                dy.abs() > 1e-6
                            } {
                                legs.push(if vertical { w[0].1 } else { w[0].0 });
                            }
                        }
                    }
                    assert_eq!(legs.len(), 3);
                    assert!(legs.windows(2).all(|w| (w[1] - w[0] - 6.).abs() < 1e-8));
                    assert!((total - g.full_len).abs() < 1e-8);
                    assert!(g.points.iter().any(|p| p.0.min(p.1) < 0.));
                }
            }
        }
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
        // Saturate at the configured maximum on a short run.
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
            assert!(ts.iter().any(|t| t.bulge != 0.));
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
    fn free_meander_preserves_unassigned_line_and_its_direction() {
        for layer in ["front_copper", "back_silkscreen"] {
            let mut p = Project::default();
            p.board.traces.push(BoardTrace {
                id: "line".into(),
                layer: layer.into(),
                net_name: None,
                width: 2.4,
                bulge: 0.,
                x1: 130.,
                y1: 130.,
                x2: 10.,
                y2: 10.,
            });
            assert!(commit_length_tune(&mut p, (70., 70.), "line", 0., 0.).is_err());
            let (_, g) = commit_length_tune(&mut p, (80., 60.), "line", 0., 0.).unwrap();
            assert!(g.teeth > 0 && g.net_len > g.run_len);
            let ts = &p.board.traces;
            assert!(ts
                .iter()
                .all(|t| t.net_name.is_none() && t.layer == layer && t.width == 2.4));
            assert_eq!((ts[0].x1, ts[0].y1), (130., 130.));
            assert_eq!((ts.last().unwrap().x2, ts.last().unwrap().y2), (10., 10.));
            assert!((ts.iter().map(|t| t.length()).sum::<f64>() - g.net_len).abs() < 1e-6);
        }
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
        assert!(project.board.traces.iter().any(|t| t.bulge != 0.));
        assert!((net_total_length(&project, "SIG_P") - committed.net_len).abs() < 1e-7);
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
