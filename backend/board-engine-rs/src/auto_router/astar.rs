// Auto-router submodule: astar.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
use super::parallel::*;
use super::*;
use crate::common::footprint::*;
use std::collections::{BTreeSet, HashMap};

pub use route_preview_rs::astar::simplify_cells;

/// An exact copper point on an already-committed connection of the same net
/// that another branch may T-junction onto.
#[derive(Debug, Clone, Copy)]
pub struct SteinerTap {
    pub dep_conn: usize,
    /// Closest exact point on the existing copper segment or via centre.
    pub point: (f64, f64),
    /// Emitted segment endpoints when tapping a trace (so a 90°/45° approach
    /// snaps cleanly onto the trunk without a sub-grid jog), or `None` for a via.
    pub segment: Option<((f64, f64), (f64, f64))>,
}

/// How an A* cell path terminates at one end: either a physical pad (attached
/// via pad-axis escape rules) or existing same-net copper (Steiner T-junction).
#[derive(Debug, Clone, Copy)]
pub enum PathEndpoint {
    Pad { xy: (f64, f64), half: (f64, f64) },
    Copper(SteinerTap),
}

/// Winning Steiner candidate returned by `best_steiner_attempt`.
pub struct SteinerCandidate {
    pub rank: (usize, usize, usize),
    pub end_a: PathEndpoint,
    pub end_b: PathEndpoint,
    pub via_in_pad: Vec<(f64, f64)>,
    pub path: CellPath,
}

pub type SteinerTapMap = HashMap<(usize, usize, usize), SteinerTap>;
pub type PathGeometry = (
    Vec<(Vec<(f64, f64)>, String)>,
    Vec<(f64, f64)>,
    BTreeSet<usize>,
    f64,
);
type PadEscapeTarget = (Vec<(usize, usize, usize)>, Vec<(f64, f64)>);

#[derive(Clone)]
pub struct RouteAttempt {
    pub a_cell: (usize, usize),
    pub b_cell: (usize, usize),
    pub starts: Vec<(usize, usize, usize)>,
    pub goal_layers: Vec<bool>,
    pub via_in_pad: Vec<(f64, f64)>,
}

/// The layer just inside an outer pad (for a via-in-pad fallback). A front pad
/// drops to layer 1, a back pad to layer n-2; a through-hole pad needs no via.
fn opposite_pad_layer(layer: PadLayer, layer_count: usize) -> Option<usize> {
    match layer {
        PadLayer::Front => Some(1),
        PadLayer::Back => layer_count.checked_sub(2),
        PadLayer::Both => None,
    }
}

/// The copper layer index for each side of a pad, given the stackup size.
pub(super) fn pad_layer_indexes(layer: PadLayer, layer_count: usize) -> Vec<usize> {
    match layer {
        PadLayer::Front => vec![0],
        PadLayer::Back => vec![layer_count.saturating_sub(1)],
        // Through-hole pad: reachable from every copper layer.
        PadLayer::Both => (0..layer_count).collect(),
    }
}

/// Short local pad-to-pad link (≤4 mm). For through-hole pads, round-robin
/// distributes across all copper layers. For SMD pads, only the pad's own
/// outer layer is used (no vias in local links). Every other connection
/// (conn_index % 2 == 1) returns None to fall through to the A* router, which
/// can place vias and route on inner layers — this spreads the routing load
/// across the stackup instead of piling everything on front_copper.
pub fn local_pad_link(
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
    layer_count: usize,
    conn_index: usize,
) -> Option<(Vec<(f64, f64)>, String)> {
    // Determine the layer pool based on pad types.
    let layer_pool: Vec<usize> = match (anchor_a.layer, anchor_b.layer) {
        // Both through-hole: all copper layers are reachable.
        (PadLayer::Both, PadLayer::Both) => (0..layer_count).collect(),
        // Front pad(s): only front_copper is directly reachable without a via.
        (PadLayer::Front, PadLayer::Front)
        | (PadLayer::Front, PadLayer::Both)
        | (PadLayer::Both, PadLayer::Front) => vec![0],
        // Back pad(s): only back_copper is directly reachable.
        (PadLayer::Back, PadLayer::Back)
        | (PadLayer::Back, PadLayer::Both)
        | (PadLayer::Both, PadLayer::Back) => vec![layer_count.saturating_sub(1)],
        // Mixed outer layers (Front/Back): incompatible without a via; let A* handle it.
        _ => return None,
    };
    let layer_idx = layer_pool[conn_index % layer_pool.len()];
    let layer_name = match layer_idx {
        0 => "front_copper".to_string(),
        n if n == layer_count.saturating_sub(1) => "back_copper".to_string(),
        n => format!("in{}_copper", n),
    };
    Some((build_local_pad_points(anchor_a, anchor_b)?, layer_name))
}

/// Build the L-shaped polyline between two nearby pads.
fn build_local_pad_points(
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
) -> Option<Vec<(f64, f64)>> {
    let dx = (anchor_a.x - anchor_b.x).abs();
    let dy = (anchor_a.y - anchor_b.y).abs();
    if dx.hypot(dy) > 40.0 {
        return None;
    }
    let mut points = vec![(anchor_a.x, anchor_a.y)];
    if dx >= 0.5 && dy >= 0.5 {
        if dx >= dy {
            points.push((
                anchor_a.x + (anchor_b.x - anchor_a.x).signum() * dy,
                anchor_b.y,
            ));
        } else {
            points.push((
                anchor_b.x,
                anchor_a.y + (anchor_b.y - anchor_a.y).signum() * dx,
            ));
        }
    }
    points.push((anchor_b.x, anchor_b.y));
    Some(points)
}

/// A routed path through the grid: the cells it occupies, each as
/// (column, row, layer).
pub type CellPath = Vec<(usize, usize, usize)>;

/// Extra escape distances (tenths of a millimeter, per axis). Used only
/// for pending connections after normal escapes and local swaps.
pub(super) fn alternate_exits(grid: &LayerGrid, a: &RouteAnchor) -> Vec<(usize, usize)> {
    let mut cells = vec![];
    for offset in [6., 8., 10., 14.] {
        for (dx, dy) in [
            (1., 0.),
            (-1., 0.),
            (0., 1.),
            (0., -1.),
            (1., 1.),
            (-1., 1.),
            (1., -1.),
            (-1., -1.),
        ] {
            let cell = grid.cell_of(
                a.x + dx * (a.pw / 2. + offset),
                a.y + dy * (a.ph / 2. + offset),
            );
            if !cells.contains(&cell) {
                cells.push(cell);
            }
        }
    }
    cells
}

pub(super) fn pad_escape_cells(
    grid: &LayerGrid,
    anchor: &RouteAnchor,
    via: ViaSpec,
) -> Vec<(usize, usize)> {
    let layer_count = grid.layer_count;
    let normal = grid.cell_of(anchor.ex, anchor.ey);
    let points = [
        (anchor.x - anchor.pw / 2.0 - 12.0, anchor.y),
        (anchor.x + anchor.pw / 2.0 + 12.0, anchor.y),
        (anchor.x, anchor.y - anchor.ph / 2.0 - 12.0),
        (anchor.x, anchor.y + anchor.ph / 2.0 + 12.0),
    ];
    let pad_layers = pad_layer_indexes(anchor.layer, layer_count);
    let mut cells = vec![normal];
    for point in points {
        let cell = grid.cell_of(point.0, point.1);
        if cells.contains(&cell)
            || !pad_layers
                .iter()
                .any(|&layer| !grid.is_hard(layer, cell.0, cell.1))
        {
            continue;
        }
        cells.push(cell);
    }
    // Compact equal-axis lands can escape diagonally to an interstitial
    // via. Long cardinal stubs cross the next BGA ball before reaching
    // the old 12-unit escape point. Offer only free via sites; exact
    // endpoint-stub checks reject crossings before the A* search.
    if !grid.via_blocked.is_empty()
        && (anchor.pw - anchor.ph).abs() < 1e-9
        && anchor.pw < via.pad_diameter
    {
        let steps = ((anchor.pw / 2.0 + 12.0) / grid.cell).ceil() as usize;
        for step in 1..=steps {
            let distance = step as f64 * grid.cell;
            for (sx, sy) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                let cell = grid.cell_of(anchor.x + sx * distance, anchor.y + sy * distance);
                if !cells.contains(&cell)
                    && !grid
                        .via_blocked
                        .get(grid.idx(cell.0, cell.1))
                        .copied()
                        .unwrap_or(false)
                    && pad_layers
                        .iter()
                        .any(|&layer| !grid.is_hard(layer, cell.0, cell.1))
                {
                    cells.push(cell);
                }
            }
        }
    }
    cells
}

/// Normal escape first, then progressively try a microvia in one or both pads.
/// A via-in-pad is only offered when the pad is large enough to hold one.
/// When `force_layer` is Some(l), only attempts that route on layer `l` are
/// generated — the start and goal cells are placed on layer `l` via vias if
/// needed. This enables round-robin layer distribution from the ripup loop.
pub fn connection_attempts(
    grid: &LayerGrid,
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
    _conn_index: usize,
    force_layer: Option<usize>,
    via: ViaSpec,
) -> Vec<RouteAttempt> {
    let layer_count = grid.layer_count;
    let normal_a = grid.cell_of(anchor_a.ex, anchor_a.ey);
    let normal_b = grid.cell_of(anchor_b.ex, anchor_b.ey);
    let pad_a = grid.cell_of(anchor_a.x, anchor_a.y);
    let pad_b = grid.cell_of(anchor_b.x, anchor_b.y);

    // Which layer should the via-in-pad connect to?
    // For force_layer: use that specific layer.
    // Otherwise: use the adjacent inner layer (classic behaviour).
    let via_target_a = force_layer.or_else(|| opposite_pad_layer(anchor_a.layer, layer_count));
    let via_target_b = force_layer.or_else(|| opposite_pad_layer(anchor_b.layer, layer_count));

    // Determine whether a via is needed/supported for each pad to reach the target layer.
    let needs_via_a = via_target_a.is_some()
        && !pad_layer_indexes(anchor_a.layer, layer_count).contains(&via_target_a.unwrap());
    let needs_via_b = via_target_b.is_some()
        && !pad_layer_indexes(anchor_b.layer, layer_count).contains(&via_target_b.unwrap());

    // A via dropped into a pad has to fit inside the copper: a pad smaller than
    // the via diameter would leave the barrel hanging outside the pad, which no
    // fabricator will build. Pads below that size simply cannot change layer.
    let fits_via_a = anchor_a.pw.min(anchor_a.ph) >= via.pad_diameter;
    let fits_via_b = anchor_b.pw.min(anchor_b.ph) >= via.pad_diameter;

    let via_a = if needs_via_a && fits_via_a {
        via_target_a
    } else {
        None
    };
    let via_b = if needs_via_b && fits_via_b {
        via_target_b
    } else {
        None
    };

    let escapes_a = pad_escape_cells(grid, anchor_a, via);
    let escapes_b = pad_escape_cells(grid, anchor_b, via);

    let make =
        |a_cell: (usize, usize), b_cell: (usize, usize), use_via_a: bool, use_via_b: bool| {
            let a_cell = if use_via_a { pad_a } else { a_cell };
            let b_cell = if use_via_b { pad_b } else { b_cell };
            let starts = if use_via_a {
                vec![(a_cell.0, a_cell.1, via_a.unwrap())]
            } else if let Some(fl) = force_layer {
                // When forcing a layer for a through-hole pad, restrict to that layer.
                vec![(a_cell.0, a_cell.1, fl)]
            } else {
                pad_layer_states(a_cell, anchor_a.layer, layer_count)
            };
            let mut goal_layers = vec![false; layer_count];
            if use_via_b {
                if let Some(l) = via_b {
                    goal_layers[l] = true;
                }
            } else if let Some(fl) = force_layer {
                goal_layers[fl] = true;
            } else {
                for l in pad_layer_indexes(anchor_b.layer, layer_count) {
                    goal_layers[l] = true;
                }
            };
            let mut via_in_pad = Vec::new();
            if use_via_a {
                via_in_pad.push((anchor_a.x, anchor_a.y));
            }
            if use_via_b {
                via_in_pad.push((anchor_b.x, anchor_b.y));
            }
            RouteAttempt {
                a_cell,
                b_cell,
                starts,
                goal_layers,
                via_in_pad,
            }
        };

    let mut attempts = Vec::new();

    if let Some(fl) = force_layer {
        if (via_a.is_some() || pad_layer_indexes(anchor_a.layer, layer_count).contains(&fl))
            && (via_b.is_some() || pad_layer_indexes(anchor_b.layer, layer_count).contains(&fl))
        {
            let a_cells: &[(usize, usize)] = if via_a.is_some() {
                std::slice::from_ref(&normal_a)
            } else {
                &escapes_a
            };
            let b_cells: &[(usize, usize)] = if via_b.is_some() {
                std::slice::from_ref(&normal_b)
            } else {
                &escapes_b
            };
            for &a in a_cells {
                for &b in b_cells {
                    attempts.push(make(a, b, via_a.is_some(), via_b.is_some()));
                }
            }
        }
    } else {
        // Try both endpoints' alternatives together: a clear source escape
        // cannot rescue a blocked destination normal escape (or vice versa).
        for &a in &escapes_a {
            for &b in &escapes_b {
                attempts.push(make(a, b, false, false));
            }
        }
        if via_a.is_some() {
            for &b in &escapes_b {
                attempts.push(make(normal_a, b, true, false));
            }
        }
        if via_b.is_some() {
            for &a in &escapes_a {
                attempts.push(make(a, normal_b, false, true));
            }
        }
        if via_a.is_some() && via_b.is_some() {
            attempts.push(make(normal_a, normal_b, true, true));
        }
        // Layer preferences belong in ranking, not eligibility. Fine-pitch
        // pads may have no via-in-pad option, but can escape on their own face
        // and change layers later in the route.
    }
    attempts
}

type RankedAttempt = (usize, usize, usize, RouteAttempt, CellPath);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn best_connection_attempt(
    grid: &LayerGrid,
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
    net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    min_length: Option<f64>,
    conn_index: usize,
    force_layer: Option<usize>,
    via: ViaSpec,
    path_is_clear: &(dyn Fn(&RouteAttempt, &CellPath) -> bool + Sync),
) -> Option<RankedAttempt> {
    connection_search(
        grid,
        anchor_a,
        anchor_b,
        net,
        conn_net,
        via_keepout,
        min_length,
        conn_index,
        force_layer,
        via,
        path_is_clear,
        None,
        false,
        None,
    )
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn connection_search(
    grid: &LayerGrid,
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
    net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    min_length: Option<f64>,
    conn_index: usize,
    force_layer: Option<usize>,
    via: ViaSpec,
    path_is_clear: &(dyn Fn(&RouteAttempt, &CellPath) -> bool + Sync),
    probe_limit: Option<usize>,
    refine: bool,
    prepared: Option<(CellPath, CellPath)>,
) -> Option<RankedAttempt> {
    if grid.is_cancelled() {
        return None;
    }
    // Fast path: when unrestricted and without a length target, one multi-source
    // multi-target search across all via-free escape cells of both pads explores
    // every (escape_a, escape_b) pair in a single A* run instead of 25-36.
    // If the cheapest multi-escape path is crossing-free and passes the exact
    // endpoint/outline clearance check, no via-in-pad or crossed attempt can
    // beat it; otherwise fall back to the full per-attempt parallel search.
    let mut fast_via_free: Option<RankedAttempt> = None;
    if min_length.is_none() && force_layer.is_none() {
        let (valid_a, valid_b) = if let Some(states) = prepared {
            states
        } else {
            let escapes_a = pad_escape_cells(grid, anchor_a, via);
            let escapes_b = pad_escape_cells(grid, anchor_b, via);
            // Pre-filter escape cells so blocked fine-pitch cardinal stubs (e.g. QFN/BGA)
            // never pollute the single-shot multi-escape search and force a 36x fallback.
            let mut valid_a: Vec<(usize, usize, usize)> = Vec::new();
            let mut valid_b: Vec<(usize, usize, usize)> = Vec::new();
            let mut seen_a: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
            let mut seen_b: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
            for &a_cell in &escapes_a {
                let starts_a = pad_layer_states(a_cell, anchor_a.layer, grid.layer_count);
                for &b_cell in &escapes_b {
                    let mut goal_layers = vec![false; grid.layer_count];
                    for l in pad_layer_indexes(anchor_b.layer, grid.layer_count) {
                        goal_layers[l] = true;
                    }
                    let probe = RouteAttempt {
                        a_cell,
                        b_cell,
                        starts: starts_a.clone(),
                        goal_layers,
                        via_in_pad: Vec::new(),
                    };
                    for &st in &starts_a {
                        for (gl, &on) in probe.goal_layers.iter().enumerate() {
                            if on && path_is_clear(&probe, &vec![st, (b_cell.0, b_cell.1, gl)]) {
                                if seen_a.insert(st) {
                                    valid_a.push(st);
                                }
                                let g = (b_cell.0, b_cell.1, gl);
                                if seen_b.insert(g) {
                                    valid_b.push(g);
                                }
                            }
                        }
                    }
                }
            }
            (valid_a, valid_b)
        };
        if let Some(path) = route_preview_rs::astar::search_with_terminals(
            grid,
            &valid_a,
            &valid_b,
            net,
            conn_net,
            via_keepout,
            via.diameter,
            via.via_gap,
            probe_limit.unwrap_or(usize::MAX),
            refine.then_some(((anchor_a.x, anchor_a.y), (anchor_b.x, anchor_b.y))),
        ) {
            if let (Some(&(sc, sr, sl)), Some(&(ec, er, el))) = (path.first(), path.last()) {
                let mut goal_layers = vec![false; grid.layer_count];
                goal_layers[el] = true;
                let attempt = RouteAttempt {
                    a_cell: (sc, sr),
                    b_cell: (ec, er),
                    starts: vec![(sc, sr, sl)],
                    goal_layers,
                    via_in_pad: Vec::new(),
                };
                if path_is_clear(&attempt, &path) {
                    let mut crossed = BTreeSet::new();
                    for &(cc, rr, layer) in &path {
                        let owner = grid.owner(layer, cc, rr);
                        if owner >= 0 && conn_net[owner as usize] != net {
                            crossed.insert(owner as usize);
                        }
                    }
                    let a_escape = grid.center(sc, sr);
                    let b_escape = grid.center(ec, er);
                    for (cc, rr, layer) in grid
                        .seg_cells(anchor_a.x, anchor_a.y, a_escape.0, a_escape.1)
                        .into_iter()
                        .map(|(cc, rr)| (cc, rr, sl))
                        .chain(
                            grid.seg_cells(b_escape.0, b_escape.1, anchor_b.x, anchor_b.y)
                                .into_iter()
                                .map(|(cc, rr)| (cc, rr, el)),
                        )
                    {
                        let owner = grid.owner(layer, cc, rr);
                        if owner >= 0 && conn_net[owner as usize] != net {
                            crossed.insert(owner as usize);
                        }
                    }
                    let path_vias = path
                        .windows(2)
                        .filter(|pair| pair[0].2 != pair[1].2)
                        .count();
                    let layer_bias = conn_index % grid.layer_count;
                    let diversity_penalty = if crossed.is_empty() {
                        usize::from((layer_bias > 0) == (sl == 0))
                    } else {
                        0
                    };
                    let (_, _, _, wire) = rrr_path_geometry(
                        grid,
                        &path,
                        (anchor_a.x, anchor_a.y),
                        (anchor_a.pw / 2.0, anchor_a.ph / 2.0),
                        (anchor_b.x, anchor_b.y),
                        (anchor_b.pw / 2.0, anchor_b.ph / 2.0),
                        conn_net,
                        net,
                    );
                    let wire_cost = (wire * 10.0).round() as usize + path_vias * 200;
                    if crossed.is_empty() {
                        return Some((
                            0usize,
                            0usize,
                            wire_cost + diversity_penalty * 50,
                            attempt,
                            path,
                        ));
                    }
                    // The multi-escape search already found the globally cheapest
                    // via-free path across all valid escape pairs; keep it and only
                    // evaluate via-in-pad alternatives below instead of re-running
                    // all 25 individual via-free escape pairs.
                    fast_via_free = Some((crossed.len(), path_vias, wire_cost, attempt, path));
                }
            }
        }
    }
    if probe_limit.is_some() {
        // Refinement also feeds blocking connection IDs to the local retry.
        // The caller never commits a crossing probe.
        if refine {
            return fast_via_free;
        }
        return None;
    }
    let attempts: Vec<RouteAttempt> =
        connection_attempts(grid, anchor_a, anchor_b, conn_index, force_layer, via)
            .into_iter()
            .filter(|attempt| fast_via_free.is_none() || !attempt.via_in_pad.is_empty())
            .collect();
    let fallback = attempts
        .par_iter()
        .filter_map(|attempt| {
            if grid.is_cancelled() {
                return None;
            }
            // Stub geometry depends only on endpoint cells/layers. Reject
            // impossible endpoint combinations before allocating an A* search.
            let any_legal_endpoints = attempt.starts.iter().any(|&start| {
                attempt.goal_layers.iter().enumerate().any(|(layer, &on)| {
                    on && path_is_clear(
                        attempt,
                        &vec![start, (attempt.b_cell.0, attempt.b_cell.1, layer)],
                    )
                })
            });
            if !any_legal_endpoints {
                return None;
            }
            let forced_vias_clear = attempt.via_in_pad.iter().all(|&(x, y)| {
                via_keepout.iter().all(|&(vx, vy, diameter)| {
                    (x - vx).hypot(y - vy) >= via.pad_diameter / 2.0 + diameter / 2.0 + via.via_gap
                })
            }) && (attempt.via_in_pad.len() < 2
                || (attempt.via_in_pad[0].0 - attempt.via_in_pad[1].0)
                    .hypot(attempt.via_in_pad[0].1 - attempt.via_in_pad[1].1)
                    >= via.pad_diameter + via.via_gap);
            if !forced_vias_clear {
                return None;
            }
            // Length-specified routing: when a minimum length is requested the
            // connection is re-driven through open-space waypoints so its path
            // reaches the target (falls back to the shortest path when the
            // board is too cramped). Otherwise the normal shortest path.
            let path = match min_length {
                Some(ml) => rrr_astar_len(
                    grid,
                    &attempt.starts,
                    attempt.b_cell,
                    &attempt.goal_layers,
                    net,
                    conn_net,
                    via_keepout,
                    ml,
                    via,
                )?,
                None => rrr_astar(
                    grid,
                    &attempt.starts,
                    attempt.b_cell,
                    &attempt.goal_layers,
                    net,
                    conn_net,
                    via_keepout,
                    via,
                )?,
            };
            // Reject invalid endpoint escapes before ranking. Otherwise a cheap
            // blocked escape suppresses every legal alternative direction.
            if !path_is_clear(attempt, &path) {
                return None;
            }
            // Count real layer changes along the path. The A* already prices
            // each via, but making the count an explicit tie-breaker (before
            // wirelength) forces the router to prefer single-layer routes and
            // avoid wasteful multi-via weaves like a 4-via LED connection.
            let path_vias = path
                .windows(2)
                .filter(|pair| pair[0].2 != pair[1].2)
                .count();
            let mut crossed = BTreeSet::new();
            for &(cc, rr, layer) in &path {
                let owner = grid.owner(layer, cc, rr);
                if owner >= 0 && conn_net[owner as usize] != net {
                    crossed.insert(owner as usize);
                }
            }
            for &(vx, vy) in &attempt.via_in_pad {
                let (vc, vr) = grid.cell_of(vx, vy);
                for layer in 0..grid.layer_count {
                    let owner = grid.owner(layer, vc, vr);
                    if owner >= 0 && conn_net[owner as usize] != net {
                        crossed.insert(owner as usize);
                    }
                }
            }
            let start_layer = path.first().map(|point| point.2).unwrap_or(0);
            let end_layer = path.last().map(|point| point.2).unwrap_or(0);
            let a_escape = grid.center(attempt.a_cell.0, attempt.a_cell.1);
            let b_escape = grid.center(attempt.b_cell.0, attempt.b_cell.1);
            for (cc, rr, layer) in grid
                .seg_cells(anchor_a.x, anchor_a.y, a_escape.0, a_escape.1)
                .into_iter()
                .map(|(cc, rr)| (cc, rr, start_layer))
                .chain(
                    grid.seg_cells(b_escape.0, b_escape.1, anchor_b.x, anchor_b.y)
                        .into_iter()
                        .map(|(cc, rr)| (cc, rr, end_layer)),
                )
            {
                let owner = grid.owner(layer, cc, rr);
                if owner >= 0 && conn_net[owner as usize] != net {
                    crossed.insert(owner as usize);
                }
            }
            // Rank: layer-diversity round-robin via conn_index.
            // When 0 crossings, alternate between via-free (front) and via-using
            // (inner/back) paths so traces distribute across the stackup instead
            // of all piling onto front_copper.
            let layer_bias = conn_index % grid.layer_count;
            let rank = match min_length {
                Some(ml) => {
                    let world = path_world_len(grid, &path);
                    let meets = if world >= ml { 0 } else { 1 };
                    let closeness = ((world - ml).abs() / 10.0) as usize;
                    (crossed.len(), meets, closeness)
                }
                None => {
                    // For uncongested boards, use layer diversity: paths whose
                    // primary layer matches the round-robin preference get a
                    // bonus, spreading traces across the stackup instead of all
                    // piling onto front_copper.
                    let start_layer = path.first().map(|p| p.2).unwrap_or(0);
                    let diversity_penalty = if crossed.is_empty() {
                        let wants_inner = layer_bias > 0;
                        let is_front = start_layer == 0;
                        // Penalise a start that does not follow the preference:
                        // wanting an inner layer but starting on the front, or
                        // wanting the front but starting elsewhere.
                        usize::from(wants_inner == is_front)
                    } else {
                        0usize
                    };
                    // Compute true world wirelength (including pad_attach stubs)
                    // so hairpin/backward escape stubs pay for their extra travel.
                    let (_, _, _, wire) = rrr_path_geometry(
                        grid,
                        &path,
                        (anchor_a.x, anchor_a.y),
                        (anchor_a.pw / 2.0, anchor_a.ph / 2.0),
                        (anchor_b.x, anchor_b.y),
                        (anchor_b.pw / 2.0, anchor_b.ph / 2.0),
                        conn_net,
                        net,
                    );
                    let wire_cost = (wire * 10.0).round() as usize
                        + path_vias * 200
                        + attempt.via_in_pad.len() * 50;
                    if crossed.is_empty() {
                        (
                            0usize,
                            attempt.via_in_pad.len(),
                            wire_cost + diversity_penalty * 50,
                        )
                    } else {
                        (
                            crossed.len(),
                            path_vias,
                            attempt.via_in_pad.len() * 100_000 + wire_cost,
                        )
                    }
                }
            };
            Some((rank.0, rank.1, rank.2, attempt.clone(), path))
        })
        .min_by_key(|(a, b, c, _, _)| (*a, *b, *c));
    match (fast_via_free, fallback) {
        (Some(a), Some(b)) => {
            if (a.0, a.1, a.2) <= (b.0, b.1, b.2) {
                Some(a)
            } else {
                Some(b)
            }
        }
        (a, b) => a.or(b),
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn best_steiner_attempt(
    grid: &LayerGrid,
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
    comp_a_copper: &SteinerTapMap,
    comp_b_copper: &SteinerTapMap,
    net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via: ViaSpec,
    path_is_clear: &(dyn Fn(PathEndpoint, PathEndpoint, &[(f64, f64)], &CellPath) -> bool + Sync),
) -> Option<SteinerCandidate> {
    steiner_search(
        grid,
        anchor_a,
        anchor_b,
        comp_a_copper,
        comp_b_copper,
        net,
        conn_net,
        via_keepout,
        via,
        path_is_clear,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn steiner_search(
    grid: &LayerGrid,
    anchor_a: &RouteAnchor,
    anchor_b: &RouteAnchor,
    comp_a_copper: &SteinerTapMap,
    comp_b_copper: &SteinerTapMap,
    net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via: ViaSpec,
    path_is_clear: &(dyn Fn(PathEndpoint, PathEndpoint, &[(f64, f64)], &CellPath) -> bool + Sync),
    probe_limit: Option<usize>,
) -> Option<SteinerCandidate> {
    if grid.is_cancelled() || (comp_a_copper.is_empty() && comp_b_copper.is_empty()) {
        return None;
    }

    let score_candidate = |end_a: PathEndpoint,
                           end_b: PathEndpoint,
                           via_in_pad: Vec<(f64, f64)>,
                           path: CellPath|
     -> Option<SteinerCandidate> {
        if path.is_empty() || !path_is_clear(end_a, end_b, &via_in_pad, &path) {
            return None;
        }
        let path_vias = path
            .windows(2)
            .filter(|pair| pair[0].2 != pair[1].2)
            .count();
        let mut crossed = BTreeSet::new();
        for &(cc, rr, layer) in &path {
            let owner = grid.owner(layer, cc, rr);
            if owner >= 0 && conn_net[owner as usize] != net {
                crossed.insert(owner as usize);
            }
        }
        for &(vx, vy) in &via_in_pad {
            let (vc, vr) = grid.cell_of(vx, vy);
            for layer in 0..grid.layer_count {
                let owner = grid.owner(layer, vc, vr);
                if owner >= 0 && conn_net[owner as usize] != net {
                    crossed.insert(owner as usize);
                }
            }
        }
        let start_cell = path.first().copied().unwrap();
        let end_cell = path.last().copied().unwrap();
        let start_pt = match end_a {
            PathEndpoint::Pad { xy, .. } => xy,
            PathEndpoint::Copper(tap) => tap.point,
        };
        let end_pt = match end_b {
            PathEndpoint::Pad { xy, .. } => xy,
            PathEndpoint::Copper(tap) => tap.point,
        };
        let start_world = grid.center(start_cell.0, start_cell.1);
        let end_world = grid.center(end_cell.0, end_cell.1);
        for (cc, rr, layer) in grid
            .seg_cells(start_pt.0, start_pt.1, start_world.0, start_world.1)
            .into_iter()
            .map(|(cc, rr)| (cc, rr, start_cell.2))
            .chain(
                grid.seg_cells(end_world.0, end_world.1, end_pt.0, end_pt.1)
                    .into_iter()
                    .map(|(cc, rr)| (cc, rr, end_cell.2)),
            )
        {
            let owner = grid.owner(layer, cc, rr);
            if owner >= 0 && conn_net[owner as usize] != net {
                crossed.insert(owner as usize);
            }
        }
        let (_, _, _, wire) = rrr_path_geometry_endpoints(grid, &path, end_a, end_b, conn_net, net);
        let wire_cost = (wire * 10.0).round() as usize + path_vias * 200 + via_in_pad.len() * 50;
        let rank = if crossed.is_empty() {
            (0usize, via_in_pad.len(), wire_cost)
        } else {
            (
                crossed.len(),
                path_vias,
                via_in_pad.len() * 100_000 + wire_cost,
            )
        };
        Some(SteinerCandidate {
            rank,
            end_a,
            end_b,
            via_in_pad,
            path,
        })
    };

    let pad_endpoint = |anchor: &RouteAnchor| PathEndpoint::Pad {
        xy: (anchor.x, anchor.y),
        half: (anchor.pw / 2.0, anchor.ph / 2.0),
    };

    let pad_targets = |anchor: &RouteAnchor| -> Vec<PadEscapeTarget> {
        let mut items: Vec<PadEscapeTarget> = Vec::new();
        for cell in pad_escape_cells(grid, anchor, via) {
            let states = pad_layer_states(cell, anchor.layer, grid.layer_count);
            if !states.is_empty() {
                items.push((states, Vec::new()));
            }
        }
        if let Some(opp) = opposite_pad_layer(anchor.layer, grid.layer_count) {
            if anchor.pw.min(anchor.ph) >= via.pad_diameter {
                let via_clear = via_keepout.iter().all(|&(vx, vy, diameter)| {
                    (anchor.x - vx).hypot(anchor.y - vy)
                        >= via.pad_diameter / 2.0 + diameter / 2.0 + via.via_gap
                });
                if via_clear {
                    let pc = grid.cell_of(anchor.x, anchor.y);
                    items.push((vec![(pc.0, pc.1, opp)], vec![(anchor.x, anchor.y)]));
                }
            }
        }
        items
    };

    let search = |starts: &[_], goals: &[_]| {
        route_preview_rs::astar::search_targets(
            grid,
            starts,
            goals,
            net,
            conn_net,
            via_keepout,
            via.diameter,
            via.via_gap,
            probe_limit.unwrap_or(usize::MAX),
        )
    };
    match (!comp_a_copper.is_empty(), !comp_b_copper.is_empty()) {
        // Both components already have committed copper: find the shortest bridge
        // between any cell of Comp(a)'s copper and any cell of Comp(b)'s copper.
        (true, true) => {
            let mut starts: Vec<(usize, usize, usize)> = comp_a_copper.keys().copied().collect();
            let mut goals: Vec<(usize, usize, usize)> = comp_b_copper.keys().copied().collect();
            starts.sort_unstable();
            goals.sort_unstable();
            let path = search(&starts, &goals)?;
            let start_tap = *comp_a_copper.get(path.first()?)?;
            let end_tap = *comp_b_copper.get(path.last()?)?;
            score_candidate(
                PathEndpoint::Copper(start_tap),
                PathEndpoint::Copper(end_tap),
                Vec::new(),
                path,
            )
        }
        // Pad A -> Copper B: search FROM Copper B TO Pad A so the heuristic is an
        // exact point octile distance to Pad A, then reverse the path.
        (false, true) => {
            let mut copper_starts: Vec<(usize, usize, usize)> =
                comp_b_copper.keys().copied().collect();
            copper_starts.sort_unstable();
            let pad_a_ep = pad_endpoint(anchor_a);
            let targets = pad_targets(anchor_a);
            // Fast path: try all clear via-free escapes of Pad A in a single search.
            let mut free_goals: Vec<(usize, usize, usize)> = Vec::new();
            for (states, vip) in &targets {
                if vip.is_empty() {
                    for &st in states {
                        let dummy_tap = PathEndpoint::Copper(SteinerTap {
                            dep_conn: 0,
                            point: grid.center(st.0, st.1),
                            segment: None,
                        });
                        if path_is_clear(pad_a_ep, dummy_tap, &[], &vec![st]) {
                            free_goals.push(st);
                        }
                    }
                }
            }
            let mut fast_cand: Option<SteinerCandidate> = None;
            if !free_goals.is_empty() {
                if let Some(mut path) = search(&copper_starts, &free_goals) {
                    if let Some(&end_tap) = path.first().and_then(|k| comp_b_copper.get(k)) {
                        path.reverse();
                        if let Some(cand) = score_candidate(
                            pad_a_ep,
                            PathEndpoint::Copper(end_tap),
                            Vec::new(),
                            path,
                        ) {
                            if cand.rank.0 == 0 {
                                return Some(cand);
                            }
                            fast_cand = Some(cand);
                        }
                    }
                }
            }
            if probe_limit.is_some() {
                return None;
            }
            let fallback = targets
                .par_iter()
                .filter(|(_, vip)| fast_cand.is_none() || !vip.is_empty())
                .filter_map(|(pad_goals, via_in_pad)| {
                    if grid.is_cancelled() {
                        return None;
                    }
                    let mut path = rrr_astar_targets(
                        grid,
                        &copper_starts,
                        pad_goals,
                        net,
                        conn_net,
                        via_keepout,
                        via,
                    )?;
                    let end_tap = *comp_b_copper.get(path.first()?)?;
                    path.reverse();
                    score_candidate(
                        pad_a_ep,
                        PathEndpoint::Copper(end_tap),
                        via_in_pad.clone(),
                        path,
                    )
                })
                .min_by_key(|cand| cand.rank);
            match (fast_cand, fallback) {
                (Some(a), Some(b)) => Some(if a.rank <= b.rank { a } else { b }),
                (a, b) => a.or(b),
            }
        }
        // Copper A -> Pad B: search FROM Copper A TO Pad B (exact point heuristic).
        (true, false) => {
            let mut copper_starts: Vec<(usize, usize, usize)> =
                comp_a_copper.keys().copied().collect();
            copper_starts.sort_unstable();
            let pad_b_ep = pad_endpoint(anchor_b);
            let targets = pad_targets(anchor_b);
            let mut free_goals: Vec<(usize, usize, usize)> = Vec::new();
            for (states, vip) in &targets {
                if vip.is_empty() {
                    for &st in states {
                        let dummy_tap = PathEndpoint::Copper(SteinerTap {
                            dep_conn: 0,
                            point: grid.center(st.0, st.1),
                            segment: None,
                        });
                        if path_is_clear(dummy_tap, pad_b_ep, &[], &vec![st]) {
                            free_goals.push(st);
                        }
                    }
                }
            }
            let mut fast_cand: Option<SteinerCandidate> = None;
            if !free_goals.is_empty() {
                if let Some(path) = search(&copper_starts, &free_goals) {
                    if let Some(&start_tap) = path.first().and_then(|k| comp_a_copper.get(k)) {
                        if let Some(cand) = score_candidate(
                            PathEndpoint::Copper(start_tap),
                            pad_b_ep,
                            Vec::new(),
                            path,
                        ) {
                            if cand.rank.0 == 0 {
                                return Some(cand);
                            }
                            fast_cand = Some(cand);
                        }
                    }
                }
            }
            if probe_limit.is_some() {
                return None;
            }
            let fallback = targets
                .par_iter()
                .filter(|(_, vip)| fast_cand.is_none() || !vip.is_empty())
                .filter_map(|(pad_goals, via_in_pad)| {
                    if grid.is_cancelled() {
                        return None;
                    }
                    let path = rrr_astar_targets(
                        grid,
                        &copper_starts,
                        pad_goals,
                        net,
                        conn_net,
                        via_keepout,
                        via,
                    )?;
                    let start_tap = *comp_a_copper.get(path.first()?)?;
                    score_candidate(
                        PathEndpoint::Copper(start_tap),
                        pad_b_ep,
                        via_in_pad.clone(),
                        path,
                    )
                })
                .min_by_key(|cand| cand.rank);
            match (fast_cand, fallback) {
                (Some(a), Some(b)) => Some(if a.rank <= b.rank { a } else { b }),
                (a, b) => a.or(b),
            }
        }
        (false, false) => None,
    }
}

pub fn pad_layer_states(
    cr: (usize, usize),
    layer: PadLayer,
    layer_count: usize,
) -> Vec<(usize, usize, usize)> {
    pad_layer_indexes(layer, layer_count)
        .into_iter()
        .map(|l| (cr.0, cr.1, l))
        .collect()
}

/// Negotiated 2-layer A*: 8-connected planar moves plus a via move between
/// layers. Foreign-owned cells are passable at a penalty; hard cells are only
/// passable if they are a start/goal. Returns the state path (c,r,layer).
#[allow(clippy::too_many_arguments)]
pub fn rrr_astar(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goal_cr: (usize, usize),
    goal_layers: &[bool],
    my_net: i32,
    conn_net: &[i32],
    // World positions of vias already on the board. A layer change is refused
    // near one of these, so barrels never collide (checked here rather than
    // repaired afterwards).
    via_keepout: &[(f64, f64, f64)],
    // Geometry of the vias this run places, so a layer change keeps its own
    // barrel clear of the ones already there.
    via: ViaSpec,
) -> Option<Vec<(usize, usize, usize)>> {
    route_preview_rs::astar::rrr_astar_with_gap(
        grid,
        starts,
        goal_cr,
        goal_layers,
        my_net,
        conn_net,
        via_keepout,
        via.diameter,
        via.via_gap,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn rrr_astar_targets(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goals: &[(usize, usize, usize)],
    my_net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via: ViaSpec,
) -> Option<Vec<(usize, usize, usize)>> {
    route_preview_rs::astar::rrr_astar_targets_with_gap(
        grid,
        starts,
        goals,
        my_net,
        conn_net,
        via_keepout,
        via.diameter,
        via.via_gap,
    )
}

/// World length of a routed state path (canvas units), counting orthogonal
/// cells as `cell` and diagonal cells as `cell * sqrt(2)`.
pub fn path_world_len(grid: &LayerGrid, path: &[(usize, usize, usize)]) -> f64 {
    let mut len = 0.0;
    for pair in path.windows(2) {
        let dc = (pair[1].0 as i64 - pair[0].0 as i64).abs();
        let dr = (pair[1].1 as i64 - pair[0].1 as i64).abs();
        if dc != 0 && dr != 0 {
            len += grid.cell * std::f64::consts::SQRT_2;
        } else {
            len += grid.cell;
        }
    }
    len
}

fn path_bbox(path: &[(usize, usize, usize)]) -> (usize, usize, usize, usize) {
    let mut c0 = usize::MAX;
    let mut r0 = usize::MAX;
    let mut c1 = 0;
    let mut r1 = 0;
    for &(c, r, _) in path {
        c0 = c0.min(c);
        r0 = r0.min(r);
        c1 = c1.max(c);
        r1 = r1.max(r);
    }
    (c0, r0, c1, r1)
}

/// Length-aware routing: find a path from `starts` to `goal` whose world
/// length is at least `min_len` (canvas units). It first routes the normal
/// shortest path; if that is already long enough it is returned as-is. When
/// the connection is too short, the route is re-driven through open-space
/// waypoints sampled on expanding rings around the shortest path's bounding
/// box, which adds length by detouring around the direct corridor. A longer
/// candidate is only accepted when it is no worse on foreign crossings than
/// the shortest path, so a forced longer route never introduces a short. If
/// the board is too cramped to lengthen the path cleanly, the shortest path is
/// returned (length tuning falls back to the serpentine pass).
#[allow(clippy::too_many_arguments)]
pub fn rrr_astar_len(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goal_cr: (usize, usize),
    goal_layers: &[bool],
    net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    min_len: f64,
    via: ViaSpec,
) -> Option<Vec<(usize, usize, usize)>> {
    let shortest = rrr_astar(
        grid,
        starts,
        goal_cr,
        goal_layers,
        net,
        conn_net,
        via_keepout,
        via,
    )?;
    if path_world_len(grid, &shortest) >= min_len {
        return Some(shortest);
    }
    let best_so_far_crossings = count_foreign_crossings(grid, conn_net, net, &shortest);
    let (c0, r0, c1, r1) = path_bbox(&shortest);
    let cols = grid.cols;
    let rows = grid.rows;

    let mut best: CellPath = shortest;
    let mut best_len = path_world_len(grid, &best);
    // Best path that reaches the target: prefer the one closest to `min_len`
    // (avoids a waypoint that grossly overshoots). If none reaches it, the
    // longest below-target path is returned.
    let mut best_reaching: Option<(f64, CellPath)> = None;
    let mut checked = 0usize;
    // Rings around the bbox, expanding by a stride so far waypoints (which add
    // the most length) are reached within the waypoint budget.
    'outer: for ring in (0..MAX_LEN_RING).step_by(LEN_RING_STRIDE) {
        // Cells on the ring perimeter (top/bottom rows, left/right columns).
        let i = ring as i64;
        let mut cells: Vec<(i64, i64)> = Vec::new();
        for x in -i..=i {
            cells.push((c0 as i64 + x, r0 as i64 - i));
            cells.push((c0 as i64 + x, r1 as i64 + i));
        }
        for y in -i + 1..i {
            cells.push((c0 as i64 - i, r0 as i64 + y));
            cells.push((c1 as i64 + i, r0 as i64 + y));
        }
        // Only test a sparse subset of the ring perimeter.
        let step = (cells.len() / RING_SAMPLES).max(1);
        for &(wc, wr) in cells.iter().step_by(step) {
            if grid.is_cancelled() {
                return None;
            }
            checked += 1;
            if checked > LEN_WAYPOINT_BUDGET {
                break 'outer;
            }
            if wc < 0 || wr < 0 || wc >= cols as i64 || wr >= rows as i64 {
                continue;
            }
            let (wc, wr) = (wc as usize, wr as usize);
            // The waypoint must be reachable on at least one layer.
            let wp_layers: Vec<bool> = (0..grid.layer_count)
                .map(|l| !grid.is_hard(l, wc, wr))
                .collect();
            if !wp_layers.iter().any(|&ok| ok) {
                continue;
            }
            // Route start -> waypoint.
            let to_wp = rrr_astar(
                grid,
                starts,
                (wc, wr),
                &wp_layers,
                net,
                conn_net,
                via_keepout,
                via,
            );
            let Some(to_wp) = to_wp else { continue };
            // The waypoint's arrival layer becomes the departure layer.
            let end_layer = to_wp.last().map(|p| p.2).unwrap_or(0);
            let wp_starts = [(wc, wr, end_layer)];
            let from_wp = rrr_astar(
                grid,
                &wp_starts,
                goal_cr,
                goal_layers,
                net,
                conn_net,
                via_keepout,
                via,
            );
            let Some(from_wp) = from_wp else { continue };
            // Concatenate (the waypoint cell appears once; keep the via when
            // the layers differ by leaving both entries).
            let mut joined: Vec<(usize, usize, usize)> =
                Vec::with_capacity(to_wp.len() + from_wp.len());
            joined.extend_from_slice(&to_wp);
            joined.extend_from_slice(&from_wp);
            joined.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && a.2 == b.2);
            // Accept only if no worse on crossings than the shortest path.
            let crossings = count_foreign_crossings(grid, conn_net, net, &joined);
            if crossings > best_so_far_crossings {
                continue;
            }
            let len = path_world_len(grid, &joined);
            if len >= min_len {
                let close = (len - min_len).abs();
                // Early exit: once a path lands within a cell's worth of the
                // target, further waypoints can only find a worse fit — stop
                // the (expensive) detour search here.
                if close <= grid.cell {
                    return Some(joined);
                }
                let better = match &best_reaching {
                    None => true,
                    Some((bc, _)) => close < *bc,
                };
                if better {
                    best_reaching = Some((close, joined));
                }
            } else if best_reaching.is_none() && len > best_len {
                best_len = len;
                best = joined;
            }
        }
    }
    Some(best_reaching.map(|(_, p)| p).unwrap_or(best))
}

/// Ring stride: jump 3 cells per ring so far waypoints are reached quickly.
const LEN_RING_STRIDE: usize = 3;
/// Max ring radius for length-detour waypoints (grid cells).
const MAX_LEN_RING: usize = 90;
/// Waypoints sampled per ring.
const RING_SAMPLES: usize = 8;
/// Total waypoint A* budget per connection (pairs).
const LEN_WAYPOINT_BUDGET: usize = 96;

/// Number of foreign connections a path crosses (cell ownership check).
fn count_foreign_crossings(
    grid: &LayerGrid,
    conn_net: &[i32],
    my_net: i32,
    path: &[(usize, usize, usize)],
) -> usize {
    let mut seen = BTreeSet::new();
    for &(c, r, l) in path {
        let o = grid.owner(l, c, r);
        if o >= 0 && conn_net[o as usize] != my_net {
            seen.insert(o as usize);
        }
    }
    seen.len()
}

/// Convert a state path into world geometry (per-layer polylines + via points),
/// and the set of foreign connections it crosses.
#[allow(clippy::type_complexity)]
/// Geometry for one routed path: the polylines per layer, the via positions,
/// the layers used and the world length. Takes both pad anchors and their
/// half-sizes plus the net ownership table, which is what makes it wide.
#[allow(clippy::too_many_arguments)]
pub fn rrr_path_geometry(
    grid: &LayerGrid,
    path: &[(usize, usize, usize)],
    a: (f64, f64),
    a_half: (f64, f64),
    b: (f64, f64),
    b_half: (f64, f64),
    conn_net: &[i32],
    my_net: i32,
) -> PathGeometry {
    rrr_path_geometry_endpoints(
        grid,
        path,
        PathEndpoint::Pad { xy: a, half: a_half },
        PathEndpoint::Pad { xy: b, half: b_half },
        conn_net,
        my_net,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn rrr_path_geometry_endpoints(
    grid: &LayerGrid,
    path: &[(usize, usize, usize)],
    end_a: PathEndpoint,
    end_b: PathEndpoint,
    conn_net: &[i32],
    my_net: i32,
) -> PathGeometry {
    let layer_name = |l: usize| {
        if l == 0 {
            "front_copper".to_string()
        } else if l + 1 == grid.layer_count {
            "back_copper".to_string()
        } else {
            format!("in{}_copper", l)
        }
    };
    let mut crossed: BTreeSet<usize> = BTreeSet::new();
    for &(c, r, l) in path {
        let o = grid.owner(l, c, r);
        if o >= 0 && conn_net[o as usize] != my_net {
            crossed.insert(o as usize);
        }
    }

    let mut segments: Vec<(Vec<(f64, f64)>, String)> = Vec::new();
    let mut vias: Vec<(f64, f64)> = Vec::new();
    let mut i = 0;
    while i < path.len() {
        let l = path[i].2;
        let mut run: Vec<(usize, usize)> = Vec::new();
        while i < path.len() && path[i].2 == l {
            run.push((path[i].0, path[i].1));
            i += 1;
        }
        let simp = simplify_cells(&run);
        let pts: Vec<(f64, f64)> = simp.iter().map(|&(c, r)| grid.center(c, r)).collect();
        segments.push((pts, layer_name(l)));
        if i < path.len() {
            let (vc, vr, _) = path[i - 1];
            vias.push(grid.center(vc, vr));
        }
    }
    // When both pads are aligned horizontally or vertically and the single-layer
    // grid path stays in that single column/row, connect the pads directly
    // without a sub-grid quantization jog to the cell centre and back.
    let direct_aligned = match (end_a, end_b) {
        (PathEndpoint::Pad { xy: a, .. }, PathEndpoint::Pad { xy: b, .. })
            if segments.len() == 1 =>
        {
            let pts = &segments[0].0;
            let same_x = (a.0 - b.0).abs() < 1e-6
                && pts.iter().all(|p| (p.0 - a.0).abs() <= grid.cell)
                && pts.windows(2).all(|w| (w[0].0 - w[1].0).abs() < 1e-6);
            let same_y = (a.1 - b.1).abs() < 1e-6
                && pts.iter().all(|p| (p.1 - a.1).abs() <= grid.cell)
                && pts.windows(2).all(|w| (w[0].1 - w[1].1).abs() < 1e-6);
            same_x || same_y
        }
        _ => false,
    };
    if direct_aligned {
        if let (PathEndpoint::Pad { xy: a, .. }, PathEndpoint::Pad { xy: b, .. }) = (end_a, end_b) {
            segments[0].0 = vec![a, b];
        }
    } else {
        let first_ends_at_via = segments.len() > 1;
        if let Some((points, _)) = segments.first_mut() {
            match end_a {
                PathEndpoint::Pad { xy, half } => {
                    attach_pad_to_run(points, xy, half, grid.cell, first_ends_at_via);
                }
                PathEndpoint::Copper(tap) => {
                    attach_copper_to_run(points, tap, grid.cell);
                }
            }
        }
        if let Some((points, _)) = segments.last_mut() {
            points.reverse();
            // The far end is now either the last via or the source endpoint.
            match end_b {
                PathEndpoint::Pad { xy, half } => {
                    attach_pad_to_run(points, xy, half, grid.cell, true);
                }
                PathEndpoint::Copper(tap) => {
                    attach_copper_to_run(points, tap, grid.cell);
                }
            }
            points.reverse();
        }
    }

    // Drop duplicate/collinear vertices so the emitted tracks are clean runs.
    for (pts, _) in segments.iter_mut() {
        *pts = merge_collinear(std::mem::take(pts));
    }

    let mut wire = 0.0;
    for (pts, _) in &segments {
        for w in pts.windows(2) {
            wire += (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1);
        }
    }
    (segments, vias, crossed, wire)
}

/// Attach the start of a routed layer run cleanly to an existing same-net
/// copper segment or via (Steiner T-junction). Preserves octilinear (0°/45°/90°)
/// headings without sub-grid kinks.
fn attach_copper_to_run(points: &mut Vec<(f64, f64)>, tap: SteinerTap, cell: f64) {
    let Some(&p0) = points.first() else {
        points.push(tap.point);
        return;
    };
    if points.len() >= 2 {
        let p1 = points[1];
        if let Some((s0, s1)) = tap.segment {
            let r = (p1.0 - p0.0, p1.1 - p0.1);
            let s = (s1.0 - s0.0, s1.1 - s0.1);
            let denom = r.0 * s.1 - r.1 * s.0;
            let r_len_sq = r.0 * r.0 + r.1 * r.1;
            if denom.abs() > 1e-6 && r_len_sq > 1e-9 {
                let u = ((s0.0 - p0.0) * r.1 - (s0.1 - p0.1) * r.0) / denom;
                if (-1e-6..=1.0 + 1e-6).contains(&u) {
                    let u_clamped = u.clamp(0.0, 1.0);
                    let ix = (s0.0 + u_clamped * s.0, s0.1 + u_clamped * s.1);
                    let t = ((ix.0 - p0.0) * r.0 + (ix.1 - p0.1) * r.1) / r_len_sq;
                    if (ix.0 - p0.0).hypot(ix.1 - p0.1) <= cell * 1.15 && t < 0.99 {
                        points[0] = ix;
                        return;
                    }
                }
            }
        }
    }
    let dx = (p0.0 - tap.point.0).abs();
    let dy = (p0.1 - tap.point.1).abs();
    if dx < 1e-6 && dy < 1e-6 {
        return;
    }
    if dx < 1e-6 || dy < 1e-6 || (dx - dy).abs() < 1e-6 {
        points.insert(0, tap.point);
        return;
    }
    // Emit an octilinear 45° elbow rather than an arbitrary-angle micro-segment
    // or a sharp 90° corner.
    let d = dx.min(dy);
    let sx = (p0.0 - tap.point.0).signum();
    let sy = (p0.1 - tap.point.1).signum();
    let elbow = if points.len() >= 2 && (points[1].0 - p0.0).abs() < 1e-6 {
        if dy > dx {
            (p0.0, tap.point.1 + sy * d)
        } else {
            (tap.point.0 + sx * (dx - d), tap.point.1)
        }
    } else if points.len() >= 2 && (points[1].1 - p0.1).abs() < 1e-6 {
        if dx > dy {
            (tap.point.0 + sx * d, p0.1)
        } else {
            (tap.point.0, tap.point.1 + sy * (dy - d))
        }
    } else if dx >= dy {
        (p0.0 - sx * d, tap.point.1)
    } else {
        (tap.point.0, p0.1 - sy * d)
    };
    points.splice(..0, [tap.point, elbow]);
}

/// Attach at the start of a layer run. A sub-cell correction may shift a
/// straight prefix onto the pad centreline without warping any following 45°
/// diagonal segment off octilinear angles.
fn attach_pad_to_run(
    points: &mut Vec<(f64, f64)>,
    pad: (f64, f64),
    half: (f64, f64),
    cell: f64,
    fixed_far_end: bool,
) {
    let Some(&start) = points.first() else {
        points.push(pad);
        return;
    };
    let (dx, dy) = ((start.0 - pad.0).abs(), (start.1 - pad.1).abs());
    let half_cell = cell * 0.5 + 1e-6;
    if dx.min(dy) <= half_cell && dx != dy {
        let snap_x = dx < dy;
        let prefix = points
            .iter()
            .take_while(|p| {
                if snap_x {
                    (p.0 - start.0).abs() < 1e-6
                } else {
                    (p.1 - start.1).abs() < 1e-6
                }
            })
            .count();
        if prefix == points.len() {
            if !fixed_far_end {
                for pt in points.iter_mut() {
                    if snap_x {
                        pt.0 = pad.0;
                    } else {
                        pt.1 = pad.1;
                    }
                }
            }
        } else {
            // Preserve the exact heading (0°, 45°, or 90°) of the segment
            // leaving the snapped prefix (`p_bend -> p_next`). Shifting only
            // one coordinate of a 45° diagonal endpoint would warp it into an
            // arbitrary non-octilinear angle (e.g. 53.1°).
            let p_bend = points[prefix - 1];
            let p_next = points[prefix];
            let vx = p_next.0 - p_bend.0;
            let vy = p_next.1 - p_bend.1;
            if snap_x {
                if vy.abs() < 1e-6 && vx.abs() > 1e-6 {
                    let t = (pad.0 - p_bend.0) / vx;
                    if t < 1.0 - 1e-6 {
                        for pt in &mut points[..prefix] {
                            pt.0 = pad.0;
                        }
                    }
                } else if vx.abs() > 1e-6
                    && vy.abs() > 1e-6
                    && (vx.abs() - vy.abs()).abs() < 1e-6
                {
                    let t = (pad.0 - p_bend.0) / vx;
                    let qy = p_bend.1 + t * vy;
                    let ref_y = if prefix >= 2 {
                        points[prefix - 2].1
                    } else {
                        pad.1
                    };
                    if t > -1.0
                        && t < 1.0 - 1e-6
                        && (qy - ref_y) * (p_bend.1 - ref_y) > 1e-6
                        && (qy - ref_y) * (p_next.1 - qy) > -1e-6
                    {
                        for pt in &mut points[..prefix - 1] {
                            pt.0 = pad.0;
                        }
                        points[prefix - 1] = (pad.0, qy);
                    }
                }
            } else if vx.abs() < 1e-6 && vy.abs() > 1e-6 {
                let t = (pad.1 - p_bend.1) / vy;
                if t < 1.0 - 1e-6 {
                    for pt in &mut points[..prefix] {
                        pt.1 = pad.1;
                    }
                }
            } else if vx.abs() > 1e-6
                && vy.abs() > 1e-6
                && (vx.abs() - vy.abs()).abs() < 1e-6
            {
                let t = (pad.1 - p_bend.1) / vy;
                let qx = p_bend.0 + t * vx;
                let ref_x = if prefix >= 2 {
                    points[prefix - 2].0
                } else {
                    pad.0
                };
                if t > -1.0
                    && t < 1.0 - 1e-6
                    && (qx - ref_x) * (p_bend.0 - ref_x) > 1e-6
                    && (qx - ref_x) * (p_next.0 - qx) > -1e-6
                {
                    for pt in &mut points[..prefix - 1] {
                        pt.1 = pad.1;
                    }
                    points[prefix - 1] = (qx, pad.1);
                }
            }
        }
    }
    points.splice(..0, pad_attach(pad, half, points[0]));
}

/// Points joining a pad centre to the first routed grid point, ordered
/// pad → grid. Preserve the centreline through a fine-pitch row, then miter
/// onto the grid point at 45° once clear of the pad body. Collinear/duplicate
/// points are merged later.
pub fn pad_attach(pad: (f64, f64), half: (f64, f64), grid_pt: (f64, f64)) -> Vec<(f64, f64)> {
    let dx = grid_pt.0 - pad.0;
    let dy = grid_pt.1 - pad.1;
    if dx.abs() < 1e-6 || dy.abs() < 1e-6 {
        return vec![pad];
    }
    // A 45-degree dogbone from an equal-axis land needs no axis dogleg.
    // Rectangular fine-pitch rows retain their pad-axis escape below.
    if (half.0 - half.1).abs() < 1e-9 && (dx.abs() - dy.abs()).abs() < 1e-6 {
        return vec![pad];
    }
    if dx.abs() >= dy.abs() {
        // Leave the fine-pitch row along the pad axis before correcting the
        // grid offset; once clear of the pad body, miter at 45° instead of
        // emitting a 90° corner.
        let straight = dx.abs() - dy.abs();
        if straight >= half.0 + 1.5 {
            return vec![pad, (pad.0 + dx.signum() * straight, pad.1)];
        }
        return vec![pad, (grid_pt.0, pad.1)];
    }
    let straight = dy.abs() - dx.abs();
    if straight >= half.1 + 1.5 {
        return vec![pad, (pad.0, pad.1 + dy.signum() * straight)];
    }
    vec![pad, (pad.0, grid_pt.1)]
}

/// Remove zero-length, collinear intermediate, and 180-degree spike vertices from a polyline.
fn merge_collinear(pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
    for p in pts {
        if let Some(&last) = out.last() {
            if (p.0 - last.0).abs() < 1e-6 && (p.1 - last.1).abs() < 1e-6 {
                continue;
            }
        }
        out.push(p);
    }
    let mut i = 1;
    while i + 1 < out.len() {
        let (px, py) = out[i - 1];
        let (cx, cy) = out[i];
        let (nx, ny) = out[i + 1];
        if (nx - px).abs() < 1e-6 && (ny - py).abs() < 1e-6 {
            out.remove(i + 1);
            out.remove(i);
            i = i.saturating_sub(1).max(1);
            continue;
        }
        // Cross product of the two headings: zero means the three points are
        // collinear (either continuing straight or a 180-degree reversal spike).
        let cross = (cx - px) * (ny - cy) - (cy - py) * (nx - cx);
        if cross.abs() < 1e-6 {
            out.remove(i);
            i = i.saturating_sub(1).max(1);
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod pad_escape_tests {
    use super::*;
    use crate::common::geometry::segment_rect_distance;

    #[test]
    fn dense_bga_escapes_diagonally_to_a_functional_via() {
        use crate::common::geometry::segment_copper_pad_distance;
        let mut front = RouteGrid::new(0.1, 0.0, 120.1, 120.0, 1.0);
        let back = RouteGrid::new(0.1, 0.0, 120.1, 120.0, 1.0);
        let mut via_grid = RouteGrid::new(0.1, 0.0, 120.1, 120.0, 1.0);
        let mut balls = Vec::new();
        for row in -3..=3 {
            for col in -3..=3 {
                let x = 40.1 + col as f64 * 8.0;
                let y = 40.0 + row as f64 * 8.0;
                balls.push((x, y));
                front.block_disk_centres(x, y, 1.3 + 0.75 + 2.0 + std::f64::consts::FRAC_1_SQRT_2);
                via_grid.block_disk_centres(x, y, 1.3 + 2.25 + 2.0);
            }
        }
        let mut grid = LayerGrid::from_hard(&[front, back]);
        grid.via_blocked = via_grid.blocked;
        let a = RouteAnchor {
            label: "BGA".into(),
            x: 40.1,
            y: 40.0,
            ex: 53.4,
            ey: 40.0,
            pw: 2.6,
            ph: 2.6,
            layer: PadLayer::Front,
        };
        let b = RouteAnchor {
            label: "header".into(),
            x: 100.1,
            y: 90.0,
            ex: 100.1,
            ey: 103.0,
            pw: 5.0,
            ph: 11.0,
            layer: PadLayer::Both,
        };
        let via = ViaSpec {
            diameter: 4.5,
            drill: 2.5,
            pad_diameter: 4.5,
            pad_drill: 2.5,
            via_gap: RRR_VIA_GAP,
            ..Default::default()
        };
        let clear = |attempt: &RouteAttempt, _: &CellPath| {
            let end = grid.center(attempt.a_cell.0, attempt.a_cell.1);
            let mut points = pad_attach((a.x, a.y), (1.3, 1.3), end);
            points.push(end);
            balls
                .iter()
                .filter(|&&(x, y)| (x - a.x).hypot(y - a.y) > 1e-6)
                .all(|&(x, y)| {
                    points.windows(2).all(|w| {
                        segment_copper_pad_distance(w[0], w[1], x, y, 1.3, 1.3, true) >= 2.75 - 1e-6
                    })
                })
        };
        let selected =
            best_connection_attempt(&grid, &a, &b, 0, &[0], &[], None, 0, None, via, &clear)
                .unwrap();
        let escape = grid.center(selected.3.a_cell.0, selected.3.a_cell.1);
        assert!(((escape.0 - a.x).abs() - 4.0).abs() < 1e-6);
        assert!(((escape.1 - a.y).abs() - 4.0).abs() < 1e-6);
        assert!(selected.3.via_in_pad.is_empty());
        let changes: Vec<_> = selected.4.windows(2).filter(|w| w[0].2 != w[1].2).collect();
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0][0].0, changes[0][0].1), selected.3.a_cell);
        assert_eq!(pad_attach((a.x, a.y), (1.3, 1.3), escape), vec![(a.x, a.y)]);
    }

    #[test]
    fn bounded_miss_defers_exhaustive_escapes_without_cancelling_the_grid() {
        let grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 120., 100., 2.)]);
        let anchor = |x| RouteAnchor {
            label: "pad".into(),
            x,
            ex: x,
            y: 50.,
            ey: 50.,
            pw: 2.,
            ph: 2.,
            layer: PadLayer::Front,
        };
        let via = ViaSpec::from_rules(&core_rs::Project::default().design_rules);
        let attempt = |limit| {
            connection_search(
                &grid,
                &anchor(20.),
                &anchor(100.),
                0,
                &[0],
                &[],
                None,
                0,
                None,
                via,
                &|_, _| true,
                limit,
                false,
                None,
            )
        };
        assert!(attempt(Some(1)).is_none());
        assert!(!grid.is_cancelled());
        let full = attempt(None).unwrap();
        assert_eq!(attempt(Some(24_000)).unwrap().4, full.4);
    }

    #[test]
    fn extended_exits_use_distinct_cells_and_recheck_the_selected_path() {
        let grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 120., 100., 2.)]);
        let anchor = |x| RouteAnchor {
            label: "pad".into(),
            x,
            ex: x,
            y: 50.,
            ey: 50.,
            pw: 2.,
            ph: 2.,
            layer: PadLayer::Front,
        };
        let (a, b) = (anchor(20.), anchor(100.));
        let exits = alternate_exits(&grid, &a);
        assert_eq!(exits.len(), exits.iter().collect::<BTreeSet<_>>().len());
        let (x, y) = grid.cell_of(27., 57.);
        assert!(exits.contains(&(x, y)));
        let (u, v) = grid.cell_of(93., 57.);
        let via = ViaSpec::from_rules(&core_rs::Project::default().design_rules);
        let run = |allow| {
            connection_search(
                &grid,
                &a,
                &b,
                0,
                &[0],
                &[],
                None,
                0,
                None,
                via,
                &|_, _| allow,
                Some(24_000),
                true,
                Some((vec![(x, y, 0)], vec![(u, v, 0)])),
            )
        };
        let path = run(true).unwrap().4;
        assert_eq!(path.first(), Some(&(x, y, 0)));
        assert_eq!(path.last(), Some(&(u, v, 0)));
        assert!(run(false).is_none());
    }

    #[test]
    fn invalid_cheapest_escape_does_not_hide_a_valid_alternative() {
        let hard = vec![
            RouteGrid::new(0.0, 0.0, 120.0, 100.0, 2.0),
            RouteGrid::new(0.0, 0.0, 120.0, 100.0, 2.0),
        ];
        let grid = LayerGrid::from_hard(&hard);
        let anchor = |x| RouteAnchor {
            label: "test".into(),
            x,
            y: 50.0,
            ex: x,
            ey: 50.0,
            pw: 2.0,
            ph: 2.0,
            layer: PadLayer::Front,
        };
        let a = anchor(30.0);
        let b = anchor(90.0);
        let normal = grid.cell_of(a.ex, a.ey);
        let normal_b = grid.cell_of(b.ex, b.ey);
        let via = ViaSpec::from_rules(&core_rs::Project::default().design_rules);
        let selected = best_connection_attempt(
            &grid,
            &a,
            &b,
            0,
            &[0],
            &[],
            None,
            0,
            None,
            via,
            &|attempt, _| attempt.a_cell != normal && attempt.b_cell != normal_b,
        )
        .unwrap();
        assert_ne!(selected.3.a_cell, normal);
        assert_ne!(selected.3.b_cell, normal_b);
        assert!(best_connection_attempt(
            &grid,
            &a,
            &b,
            0,
            &[0],
            &[],
            None,
            0,
            None,
            via,
            &|_, _| false
        )
        .is_none());
    }

    #[test]
    fn cancellation_stops_astar_length_and_endpoint_fallbacks_without_affecting_other_requests() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let hard = vec![
            RouteGrid::new(0.0, 0.0, 120.0, 100.0, 2.0),
            RouteGrid::new(0.0, 0.0, 120.0, 100.0, 2.0),
        ];
        let mut grid = LayerGrid::from_hard(&hard);
        let flag = Arc::new(AtomicBool::new(true));
        grid.cancellation = Some(flag.clone());
        let via = ViaSpec::from_rules(&core_rs::Project::default().design_rules);
        assert!(rrr_astar(
            &grid,
            &[(15, 25, 0)],
            (45, 25),
            &[true, false],
            0,
            &[0],
            &[],
            via
        )
        .is_none());
        assert!(rrr_astar_len(
            &grid,
            &[(15, 25, 0)],
            (45, 25),
            &[true, false],
            0,
            &[0],
            &[],
            100.0,
            via
        )
        .is_none());
        let independent = LayerGrid::from_hard(&hard);
        assert!(rrr_astar(
            &independent,
            &[(15, 25, 0)],
            (45, 25),
            &[true, false],
            0,
            &[0],
            &[],
            via
        )
        .is_some());
        let anchor = |x| RouteAnchor {
            label: "test".into(),
            x,
            y: 50.0,
            ex: x,
            ey: 50.0,
            pw: 2.0,
            ph: 2.0,
            layer: PadLayer::Front,
        };
        flag.store(false, Ordering::Relaxed);
        // Cancel after attempts have started, during endpoint validation. All
        // queued searches see the same flag before allocating another A* grid.
        let outcome = best_connection_attempt(
            &grid,
            &anchor(30.0),
            &anchor(90.0),
            0,
            &[0],
            &[],
            None,
            0,
            None,
            via,
            &|_, _| {
                flag.store(true, Ordering::Relaxed);
                true
            },
        );
        assert!(outcome.is_none());
    }

    #[test]
    fn layer_change_avoids_a_barrel_only_obstacle() {
        let hard = vec![
            RouteGrid::new(0.0, 0.0, 40.0, 40.0, 2.0),
            RouteGrid::new(0.0, 0.0, 40.0, 40.0, 2.0),
        ];
        let mut grid = LayerGrid::from_hard(&hard);
        let blocked = grid.idx(10, 10);
        grid.via_blocked[blocked] = true;
        let path = rrr_astar(
            &grid,
            &[(10, 10, 0)],
            (10, 10),
            &[false, true],
            0,
            &[],
            &[],
            ViaSpec::default(),
        )
        .unwrap();
        let changes: Vec<_> = path.windows(2).filter(|w| w[0].2 != w[1].2).collect();
        assert!(!changes.is_empty());
        assert!(changes.iter().all(|w| (w[0].0, w[0].1) != (10, 10)));
        assert_eq!(path.first(), Some(&(10, 10, 0)));
        assert_eq!(path.last(), Some(&(10, 10, 1)));
    }

    #[test]
    fn pad_axis_snapping_keeps_both_runs_attached_to_the_via() {
        let hard = [(); 2].map(|_| RouteGrid::new(0., 0., 80., 80., 2.));
        let grid = LayerGrid::from_hard(&hard);
        let via = grid.center(15, 15);
        let (segments, vias, _, _) = rrr_path_geometry(
            &grid,
            &[(10, 15, 0), (15, 15, 0), (15, 15, 1), (15, 20, 1)],
            (14., via.1 + 0.6),
            (1., 1.),
            (via.0 - 0.4, 46.),
            (1., 1.),
            &[],
            0,
        );
        assert_eq!(vias, [via]);
        assert_eq!(segments[0].0.last(), Some(&via));
        assert_eq!(segments[1].0.first(), Some(&via));
    }

    #[test]
    fn destination_attach_ends_at_pad_without_diagonal_retrace() {
        let hard = vec![
            RouteGrid::new(0.0, 0.0, 220.0, 220.0, 2.0),
            RouteGrid::new(0.0, 0.0, 220.0, 220.0, 2.0),
        ];
        let grid = LayerGrid::from_hard(&hard);
        let b = (173.375, 101.75);
        let (segments, _, _, _) = rrr_path_geometry(
            &grid,
            &[(50, 50, 0), (80, 50, 0)],
            (100.0, 100.0),
            (1.0, 1.0),
            b,
            (4.375, 1.0),
            &[],
            0,
        );
        let points = &segments.last().unwrap().0;
        assert_eq!(points.last(), Some(&b));
        assert!(points
            .windows(2)
            .all(|w| segment_rect_distance(w[0], w[1], 173.375, 97.75, 4.375, 1.0) >= 2.25));
        assert_eq!(
            points,
            &vec![(100.0, 100.0), (160.0, 100.0), (161.75, 101.75), b]
        );
    }

    #[test]
    fn fine_pitch_escape_clears_neighbor_before_grid_offset() {
        // RP2040 left-row pad: pitch 4, pad 8.75 x 2, track 1.5,
        // clearance 1.5. Leave along the pad axis past the row, then miter 45°.
        let pad = (173.375, 101.75);
        let grid = (160.0, 100.0);
        let mut points = pad_attach(pad, (4.375, 1.0), grid);
        points.push(grid);
        assert_eq!(points[1], (161.75, 101.75));
        for pair in points.windows(2) {
            assert!(segment_rect_distance(pair[0], pair[1], 173.375, 97.75, 4.375, 1.0) >= 2.25);
        }
        // Same geometry rotated 90 degrees must escape vertically first, then miter 45°.
        let vertical = pad_attach((101.75, 173.375), (1.0, 4.375), (100.0, 160.0));
        assert_eq!(vertical, vec![(101.75, 173.375), (101.75, 161.75)]);
    }

    #[test]
    fn off_grid_pad_attach_preserves_exact_45_degree_diagonal_heading() {
        // Reproduces MCU_RST_OUT entering off-grid pad U12.2 at x = 552.5 from a
        // 45° diagonal grid run ending at (554, 317.55) -> (552, 315.55).
        // Previously shifting only points[0].x warped the diagonal to 53.1°.
        let hard = vec![RouteGrid::new(500.0, 280.0, 580.0, 340.0, 2.0)];
        let grid = LayerGrid::from_hard(&hard);
        // grid centers: col 25 = 550, col 27 = 554, col 26 = 552; row 21 = 322, row 19 = 318, row 18 = 316.
        let path = vec![
            (10, 21, 0),
            (25, 21, 0),
            (27, 19, 0),
            (26, 18, 0),
        ];
        let (segments, _, _, _) = rrr_path_geometry(
            &grid,
            &path,
            (520.0, 322.0),
            (1.0, 1.0),
            (552.5, 298.25),
            (1.0, 2.0),
            &[],
            0,
        );
        let pts = &segments[0].0;
        assert_eq!(pts.last(), Some(&(552.5, 298.25)));
        for w in pts.windows(2) {
            let dx = (w[1].0 - w[0].0).abs();
            let dy = (w[1].1 - w[0].1).abs();
            assert!(
                dx < 1e-6 || dy < 1e-6 || (dx - dy).abs() < 1e-6,
                "non-octilinear segment {:?} -> {:?} in {:?}",
                w[0],
                w[1],
                pts
            );
        }
    }
}
