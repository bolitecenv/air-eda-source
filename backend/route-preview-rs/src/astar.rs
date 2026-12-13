//! Direction-aware A* shared by board routing and interactive previews.
use crate::grid::*;
/// Keep only direction-change cells so the path becomes a short polyline.
pub fn simplify_cells(cells: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if cells.len() <= 2 {
        return cells.to_vec();
    }
    let mut out = vec![cells[0]];
    for window in cells.windows(3) {
        let (px, py) = window[0];
        let (cx, cy) = window[1];
        let (nx, ny) = window[2];
        let d1 = (cx as i64 - px as i64, cy as i64 - py as i64);
        let d2 = (nx as i64 - cx as i64, ny as i64 - cy as i64);
        if d1 != d2 {
            out.push(window[1]);
        }
    }
    out.push(*cells.last().unwrap());
    out
}

// Preserve the native search interface and call sites during extraction.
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
    via_diameter: f64,
) -> Option<Vec<(usize, usize, usize)>> {
    rrr_astar_with_gap(
        grid,
        starts,
        goal_cr,
        goal_layers,
        my_net,
        conn_net,
        via_keepout,
        via_diameter,
        RRR_VIA_GAP,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn rrr_astar_with_gap(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goal_cr: (usize, usize),
    goal_layers: &[bool],
    my_net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via_diameter: f64,
    via_gap: f64,
) -> Option<Vec<(usize, usize, usize)>> {
    let goals: Vec<(usize, usize, usize)> = goal_layers
        .iter()
        .enumerate()
        .filter_map(|(l, &on)| on.then_some((goal_cr.0, goal_cr.1, l)))
        .collect();
    rrr_astar_targets_with_gap(
        grid,
        starts,
        &goals,
        my_net,
        conn_net,
        via_keepout,
        via_diameter,
        via_gap,
    )
}

/// Multi-source, multi-target negotiated A*: searches from any cell in `starts`
/// to any cell in `goals` (e.g. a pad escape to any already-routed same-net
/// copper cell for a Steiner T-junction, or between two routed subtrees of the
/// same net). Uses an admissible O(1) octile heuristic to the goal bounding box.
#[allow(clippy::too_many_arguments)]
pub fn rrr_astar_targets(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goals: &[(usize, usize, usize)],
    my_net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via_diameter: f64,
) -> Option<Vec<(usize, usize, usize)>> {
    rrr_astar_targets_with_gap(
        grid,
        starts,
        goals,
        my_net,
        conn_net,
        via_keepout,
        via_diameter,
        RRR_VIA_GAP,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn rrr_astar_targets_with_gap(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goals: &[(usize, usize, usize)],
    my_net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via_diameter: f64,
    via_gap: f64,
) -> Option<Vec<(usize, usize, usize)>> {
    search_targets(
        grid,
        starts,
        goals,
        my_net,
        conn_net,
        via_keepout,
        via_diameter,
        via_gap,
        usize::MAX,
    )
}

/// A bounded search for a speculative first pass. A miss (including budget
/// exhaustion) must be retried by the caller with the normal routing policy.
#[allow(clippy::too_many_arguments)]
pub fn search_targets(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goals: &[(usize, usize, usize)],
    my_net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via_diameter: f64,
    via_gap: f64,
    remaining: usize,
) -> Option<Vec<(usize, usize, usize)>> {
    search_with_terminals(
        grid,
        starts,
        goals,
        my_net,
        conn_net,
        via_keepout,
        via_diameter,
        via_gap,
        remaining,
        None,
    )
}

type Point = (f64, f64);

// Price the outward approach at both ends, including the fixed pad stubs.
fn approach_cost(pad: Point, escape: Point, step: (i64, i64)) -> u32 {
    let (x, y) = (escape.0 - pad.0, escape.1 - pad.1);
    let norm = x.hypot(y);
    if norm < 1e-6 {
        return 0;
    }
    let (dx, dy) = (step.0 as f64, step.1 as f64);
    let alignment = (dx * x + dy * y) / (norm * dx.hypot(dy));
    if alignment < -0.4 {
        72
    } else if alignment < 0.4 {
        36
    } else if alignment < 0.93 {
        12
    } else {
        0
    }
}

#[allow(clippy::too_many_arguments)]
/// Pad-aware bounded retries can price the first and last planar steps
/// against the pad centres. The ordinary search supplies no terminal bias.
pub fn search_with_terminals(
    grid: &LayerGrid,
    starts: &[(usize, usize, usize)],
    goals: &[(usize, usize, usize)],
    my_net: i32,
    conn_net: &[i32],
    via_keepout: &[(f64, f64, f64)],
    via_diameter: f64,
    via_gap: f64,
    mut remaining: usize,
    pads: Option<(Point, Point)>,
) -> Option<Vec<(usize, usize, usize)>> {
    use std::collections::BTreeMap;

    if grid.is_cancelled() || starts.is_empty() || goals.is_empty() {
        return None;
    }

    let cols = grid.cols;
    let rows = grid.rows;
    let layer_count = grid.layer_count;
    let plane = cols * rows;
    let total_cells = plane * layer_count;

    let mut start_mask = vec![false; total_cells];
    let mut has_start = false;
    for &(c, r, l) in starts {
        if c < cols && r < rows && l < layer_count {
            start_mask[l * plane + r * cols + c] = true;
            has_start = true;
        }
    }
    let mut goal_mask = vec![false; total_cells];
    let mut goal_layers = vec![false; layer_count];
    let mut min_gc = usize::MAX;
    let mut max_gc = 0usize;
    let mut min_gr = usize::MAX;
    let mut max_gr = 0usize;
    let mut has_goal = false;
    for &(c, r, l) in goals {
        if c < cols && r < rows && l < layer_count {
            goal_mask[l * plane + r * cols + c] = true;
            goal_layers[l] = true;
            min_gc = min_gc.min(c);
            max_gc = max_gc.max(c);
            min_gr = min_gr.min(r);
            max_gr = max_gr.max(r);
            has_goal = true;
        }
    }
    if !has_start || !has_goal {
        return None;
    }

    // A state is (cell, layer, incoming direction). Carrying the direction lets
    // us charge a bend penalty, which is what keeps tracks as long straight or
    // 45-degree runs instead of equal-cost staircases.
    const NO_DIR: usize = 8;
    let n = total_cells * (NO_DIR + 1);
    if n >= u32::MAX as usize {
        return None;
    }
    let sidx =
        |c: usize, r: usize, l: usize, d: usize| ((d * layer_count + l) * plane) + r * cols + c;
    let is_start = |c: usize, r: usize, l: usize| start_mask[l * plane + r * cols + c];
    let is_goal = |c: usize, r: usize, l: usize| goal_mask[l * plane + r * cols + c];
    let neighbors: [(i64, i64); 8] = [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ];

    // A via can conflict only with columns inside its exclusion radius.
    // Index movable barrels once per search, then check exact distances.
    let mut via_columns = vec![Vec::new(); if via_keepout.is_empty() { 0 } else { cols }];
    for &(x, y, diameter) in via_keepout {
        let radius = via_diameter / 2.0 + diameter / 2.0 + via_gap;
        if radius <= 0.0 {
            continue;
        }
        let first = grid.cell_of(x - radius, y).0;
        let last = grid.cell_of(x + radius, y).0;
        for column in &mut via_columns[first..=last] {
            column.push((x, y, radius));
        }
    }
    let probe = remaining != usize::MAX;
    let inner_probe = probe && layer_count > 2;
    // Avoid spending a pair of through-vias on small detours when
    // probing many inner layers. One via costs 24 orthogonal steps.
    let via_cost = if inner_probe {
        240
    } else {
        RRR_VIA_COST as u32
    };
    let heuristic = |c: usize, r: usize, l: usize, dir: usize| -> u32 {
        let dx = c.abs_diff(c.clamp(min_gc, max_gc)) as u32;
        let dy = r.abs_diff(r.clamp(min_gr, max_gr)) as u32;
        let mut cost = 10 * (dx + dy) - 6 * dx.min(dy);
        // Only the bounded passes trade optimality for progress. The full
        // negotiated search still uses admissible distance and turn costs.
        if inner_probe {
            cost = cost.saturating_add(cost / 4);
        }
        // These are independent lower bounds. Vias preserve heading, and a
        // single target off the current ray requires at least one turn.
        if !goal_layers[l] {
            cost += via_cost;
        }
        if min_gc == max_gc && min_gr == max_gr && (dx != 0 || dy != 0) {
            let aligned = dx == 0 || dy == 0 || dx == dy;
            let heading = (
                (min_gc as i64 - c as i64).signum(),
                (min_gr as i64 - r as i64).signum(),
            );
            // With an off-axis target, a single 45° turn is possible
            // only from one of the two directions bracketing the target.
            // Every other approach needs two turns or a sharper bend.
            if !aligned {
                cost += RRR_TURN_COST as u32;
            }
            let axis = if dx > dy {
                (heading.0, 0)
            } else {
                (0, heading.1)
            };
            if dir != NO_DIR && neighbors[dir] != heading && (aligned || neighbors[dir] != axis) {
                cost += RRR_TURN_COST as u32;
            }
        }
        cost
    };

    // Store !g so zero-filled memory represents unvisited states. This
    // avoids filling two entire nine-heading grids for each short search.
    // Initial probes share a slot per cell. The pad-aware retry keeps
    // axial and diagonal arrivals apart. Full searches retain all headings.
    let refine = probe && pads.is_some();
    let slots = if refine {
        2 * total_cells
    } else if probe {
        total_cells
    } else {
        n
    };
    let slot = |state: usize| {
        if !probe {
            return state;
        }
        let dir = state / total_cells;
        state % total_cells + usize::from(refine && (4..8).contains(&dir)) * total_cells
    };
    let mut scores = vec![0u32; slots];
    let mut came_from = vec![0u32; slots];
    // Many routes have identical integer priorities. Process each bucket
    // newest first so a straight run can advance across an equal-cost plateau.
    let mut open = BTreeMap::<u32, Vec<(u32, u32)>>::new();
    for &(c, r, l) in starts {
        if c >= cols || r >= rows || l >= layer_count {
            continue;
        }
        let s = sidx(c, r, l, NO_DIR);
        if scores[slot(s)] == 0 {
            scores[slot(s)] = u32::MAX;
            came_from[slot(s)] = s as u32;
            open.entry(heuristic(c, r, l, NO_DIR))
                .or_default()
                .push((0, s as u32));
        }
    }

    // Cost to be on a cell (penalty for crossing another net, plus the
    // negotiated-congestion history term). Hard cells are rejected before this
    // is called (except start/goal).
    let enter_cost = |c: usize, r: usize, l: usize| -> u32 {
        let o = grid.owner(l, c, r);
        let mut cost = 0u32;
        if o >= 0 && conn_net[o as usize] != my_net {
            if probe {
                return u32::MAX;
            }
            cost = cost.saturating_add(RRR_PENALTY as u32);
        }
        // Cells that kept getting ripped up accumulate a small history penalty,
        // so later attempts detour around the congested channel instead of
        // crossing it again (negotiated congestion).
        cost.saturating_add(grid.hist[l][grid.idx(c, r)].saturating_mul(RRR_HIST_WEIGHT as u32))
    };

    let decode = |state: usize| -> (usize, usize, usize, usize) {
        let d = state / (plane * layer_count);
        let rest = state % (plane * layer_count);
        let l = rest / plane;
        let cell = rest % plane;
        (cell % cols, cell / cols, l, d)
    };

    while let Some(mut bucket) = open.first_entry() {
        let (g, current_u32) = bucket.get_mut().pop().unwrap();
        if bucket.get().is_empty() {
            bucket.remove();
        }
        if remaining == 0 || grid.is_cancelled() {
            return None;
        }
        remaining -= 1;
        let current = current_u32 as usize;
        if g != !scores[slot(current)] {
            continue;
        }
        if probe {
            // Freeze this slot so its descendants retain a stable backpointer.
            scores[slot(current)] = u32::MAX;
        }
        let (c, r, l, dir) = decode(current);
        if is_goal(c, r, l) {
            let mut path = vec![(c, r, l)];
            let mut node = current;
            while came_from[slot(node)] != node as u32 {
                node = came_from[slot(node)] as usize;
                let (pc, pr, pl, _) = decode(node);
                path.push((pc, pr, pl));
            }
            path.reverse();
            // Collapse the repeated cell a via move produces (same cell, two layers).
            path.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && a.2 == b.2);
            return Some(path);
        }

        // Penalize turns separated by only 1–3 steps. Compute once per
        // expansion. Vias preserve heading and count as a step.
        let mut jog = 0;
        let mut previous_turn = 0;
        if (inner_probe || refine) && dir != NO_DIR {
            let mut node = current;
            for penalty in [36, 24, 12] {
                let parent = came_from[slot(node)] as usize;
                let incoming = parent / total_cells;
                if incoming != dir {
                    if incoming != NO_DIR {
                        jog = penalty;
                        let (ix, iy) = neighbors[incoming];
                        let (dx, dy) = neighbors[dir];
                        previous_turn = ix * dy - iy * dx;
                    }
                    break;
                }
                node = parent;
            }
        }
        // Planar moves.
        for (ni, (dc, dr)) in neighbors.iter().copied().enumerate() {
            let nc = c as i64 + dc;
            let nr = r as i64 + dr;
            if nc < 0 || nr < 0 || nc >= cols as i64 || nr >= rows as i64 {
                continue;
            }
            let (nc, nr) = (nc as usize, nr as usize);
            let goal_hit = is_goal(nc, nr, l);
            if grid.is_hard(l, nc, nr) && !goal_hit && !is_start(nc, nr, l) {
                continue;
            }
            let step: u32 = if dc != 0 && dr != 0 { 14 } else { 10 };
            // Heading-change cost: distinguish gentle 45° turns (dot > 0),
            // sharp 90° corners / 45°+45° V-notches (dot == 0), and acute
            // >90° hairpins (dot < 0). Pricing 90° bends well above two 45°
            // turns causes A* to prefer 45° chamfered turns and smooth
            // 45°-ortho-45° trapezoid detours instead of right angles and
            // triangular V-notches.
            let bend_cost: u32 = if dir != NO_DIR && dir != ni {
                let (vx1, vy1) = neighbors[dir];
                let (vx2, vy2) = neighbors[ni];
                let dot = vx1 * vx2 + vy1 * vy2;
                if dot > 0 {
                    RRR_TURN_COST as u32
                } else if dot == 0 {
                    RRR_RIGHT_ANGLE_COST as u32
                } else {
                    (RRR_RIGHT_ANGLE_COST + RRR_REVERSAL_COST) as u32
                }
            } else {
                0
            };
            let mut extra = 0;
            if bend_cost != 0 && jog > 0 {
                let (dx, dy) = neighbors[dir];
                extra = if refine && previous_turn * (dx * dr - dy * dc) < 0 {
                    2 * jog
                } else {
                    jog
                };
            }
            if let Some((source, dest)) = pads {
                if dir == NO_DIR && is_start(c, r, l) {
                    extra += approach_cost(source, grid.center(c, r), (dc, dr));
                }
                if goal_hit {
                    extra += approach_cost(dest, grid.center(nc, nr), (-dc, -dr));
                }
            }
            let tentative = g
                .saturating_add(extra)
                .saturating_add(step)
                .saturating_add(bend_cost)
                .saturating_add(enter_cost(nc, nr, l));
            let neighbor = sidx(nc, nr, l, ni);
            if tentative < !scores[slot(neighbor)] {
                scores[slot(neighbor)] = !tentative;
                came_from[slot(neighbor)] = current_u32;
                open.entry(tentative.saturating_add(heuristic(nc, nr, l, ni)))
                    .or_default()
                    .push((tentative, neighbor as u32));
            }
        }

        // Via move: a through-hole via connects every copper layer, so one via
        // hop can jump to any layer (not just the neighbours) — otherwise deep
        // inner layers would only be reachable by stacking several vias in the
        // same spot. Carry the pre-via heading through the layer change so the
        // first move after the via is checked against it: a via that doubles
        // the trace back the way it came pays the reversal penalty, which is
        // what removes the V-shaped notch right at via transitions.
        if layer_count == 1
            || grid
                .via_blocked
                .get(grid.idx(c, r))
                .copied()
                .unwrap_or(false)
        {
            continue;
        }
        if !via_columns.is_empty() && !via_columns[c].is_empty() {
            let (wx, wy) = grid.center(c, r);
            if via_columns[c]
                .iter()
                .any(|&(vx, vy, radius)| (wx - vx).hypot(wy - vy) < radius)
            {
                continue;
            }
        }
        // The barrel exists on every copper layer, not just the two it joins:
        // refuse a via on a hard cell (a pad or kept copper) of any layer, and
        // price crossing another net's cell on any layer like a planar crossing.
        let via_hits_hard = (0..layer_count).any(|vl| {
            vl != l && grid.is_hard(vl, c, r) && !is_start(c, r, vl) && !is_goal(c, r, vl)
        });
        if via_hits_hard {
            continue;
        }
        let via_cross_cost: u32 = if (0..layer_count).any(|vl| {
            let o = grid.owner(vl, c, r);
            vl != l && o >= 0 && conn_net[o as usize] != my_net
        }) {
            if probe {
                continue;
            }
            RRR_PENALTY as u32
        } else {
            0
        };
        for ol in 0..layer_count {
            if ol == l {
                continue;
            }
            let goal_hit = is_goal(c, r, ol);
            if grid.is_hard(ol, c, r) && !goal_hit && !is_start(c, r, ol) {
                continue;
            }
            let tentative = g
                .saturating_add(via_cost)
                .saturating_add(via_cross_cost)
                .saturating_add(enter_cost(c, r, ol));
            let neighbor = sidx(c, r, ol, dir);
            if tentative < !scores[slot(neighbor)] {
                scores[slot(neighbor)] = !tentative;
                came_from[slot(neighbor)] = current_u32;
                open.entry(tentative.saturating_add(heuristic(c, r, ol, dir)))
                    .or_default()
                    .push((tentative, neighbor as u32));
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_retry_prefers_straight_escape_and_respects_blocked_cells() {
        let mut layer = RouteGrid::new(0., 0., 30., 12., 1.);
        let run = |layer: &RouteGrid, limit| {
            let grid = LayerGrid::from_hard(std::slice::from_ref(layer));
            search_with_terminals(
                &grid,
                &[(4, 4, 0), (4, 8, 0)],
                &[(26, 4, 0), (26, 8, 0)],
                0,
                &[],
                &[],
                1.,
                0.,
                limit,
                Some(((0., 4.), (30., 4.))),
            )
        };
        assert!(run(&layer, 1).is_none());
        let path = run(&layer, 5_000).unwrap();
        assert!(path.iter().all(|&(_, y, _)| y == 4));
        layer.set(15, 4, true);
        let detour = run(&layer, 5_000).unwrap();
        assert!(detour.iter().all(|&(_, y, _)| y == 8));
        for y in 0..=12 {
            layer.set(15, y, true);
        }
        assert!(run(&layer, 5_000).is_none());
    }

    #[test]
    fn outward_stub_turn_cost_increases_with_angle() {
        let cost = |step| approach_cost((0., 0.), (5., 0.), step);
        assert_eq!(cost((1, 0)), 0);
        assert!(cost((1, 1)) < cost((0, 1)));
        assert!(cost((0, 1)) < cost((-1, 0)));
        assert_eq!(approach_cost((1., 1.), (1., 1.), (-1, 0)), 0);
    }

    #[test]
    fn bounded_search_leaves_foreign_crossings_to_negotiated_retry() {
        let mut grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 8., 2., 1.)]);
        for row in 0..grid.rows {
            let idx = grid.idx(4, row);
            grid.own[0][idx] = 0;
        }
        let run = |limit, net| {
            search_targets(
                &grid,
                &[(0, 1, 0)],
                &[(8, 1, 0)],
                net,
                &[1],
                &[],
                2.,
                0.,
                limit,
            )
        };
        assert!(run(1_000, 0).is_none());
        assert!(run(1_000, 1).is_some());
        assert!(run(usize::MAX, 0).is_some());
    }

    #[test]
    fn via_column_index_respects_off_grid_barrels_and_exact_tangency() {
        let layer = || RouteGrid::new(-4., -3., 4., 3., 1.);
        let mut grid = LayerGrid::from_hard(&[layer(), layer(), layer(), layer()]);
        grid.via_blocked.fill(true);
        let idx = grid.idx(4, 3);
        grid.via_blocked[idx] = false;
        for limit in [1_000, usize::MAX] {
            let run = |x| {
                search_targets(
                    &grid,
                    &[(0, 3, 0)],
                    &[(8, 3, 3)],
                    0,
                    &[],
                    &[(x, 0., 2.)],
                    2.,
                    0.5,
                    limit,
                )
            };
            assert!(run(-2.49).is_none());
            assert!(run(2.49).is_none());
            let path = run(2.5).unwrap();
            assert!(path.windows(2).any(|p| p == [(4, 3, 0), (4, 3, 3)]));
        }
    }

    #[test]
    fn staggered_obstacles_prefer_one_detour_over_weaving_between_them() {
        let mut g = RouteGrid::new(0., 0., 40., 30., 1.);
        for y in 14..=21 {
            g.set(12, y, true);
        }
        for y in 8..=16 {
            g.set(24, y, true);
        }
        let grid = LayerGrid::from_hard(&[g]);
        let path = rrr_astar(&grid, &[(1, 15, 0)], (39, 15), &[true], 0, &[], &[], 1.).unwrap();
        assert!(path.iter().all(|&(x, y, l)| !grid.is_hard(l, x, y)));
        let cells: Vec<_> = path.iter().map(|&(x, y, _)| (x, y)).collect();
        let points = simplify_cells(&cells);
        assert_eq!(points.len(), 4, "expected just two bends: {points:?}");
        assert_eq!(points[0], (1, 15));
        assert_eq!(points[3], (39, 15));
    }

    #[test]
    fn inner_probe_avoids_a_via_for_a_moderate_planar_detour() {
        let layer = || RouteGrid::new(0., 0., 40., 10., 1.);
        let grid = LayerGrid::from_hard(&[layer(), layer(), layer(), layer()]);
        for (distance, expected) in [(16, (17, 5, 0)), (36, (2, 5, 2))] {
            let path = search_targets(
                &grid,
                &[(1, 5, 0)],
                &[(2, 5, 2), (1 + distance, 5, 0)],
                0,
                &[],
                &[],
                1.,
                0.,
                10_000,
            )
            .unwrap();
            assert_eq!(path.last(), Some(&expected));
        }
    }

    #[test]
    fn multi_target_search_balances_distance_against_required_via() {
        let g = || RouteGrid::new(0., 0., 40., 30., 1.);
        let grid = LayerGrid::from_hard(&[g(), g()]);
        for (x, expected) in [(15, (15, 1, 0)), (35, (2, 1, 1))] {
            let path = rrr_astar_targets(
                &grid,
                &[(1, 1, 0)],
                &[(2, 1, 1), (x, 1, 0)],
                0,
                &[],
                &[],
                1.,
            )
            .unwrap();
            assert_eq!(path.last(), Some(&expected));
        }
    }

    #[test]
    fn steiner_multi_target_taps_nearest_point_on_trunk() {
        let g = RouteGrid::new(0.0, 0.0, 40.0, 40.0, 2.0);
        let grid = LayerGrid::from_hard(&[g]);
        // Horizontal trunk along y = 10 (row 5), x = 4..36 (cols 2..=18).
        let trunk: Vec<(usize, usize, usize)> = (2..=18).map(|c| (c, 5, 0)).collect();
        // Pad below the middle of the trunk at (20, 24) -> (col 10, row 12).
        let pad = [(10usize, 12usize, 0usize)];
        let path = rrr_astar_targets(&grid, &trunk, &pad, 0, &[], &[], 6.0).unwrap();
        assert_eq!(*path.first().unwrap(), (10, 5, 0));
        assert_eq!(*path.last().unwrap(), (10, 12, 0));
        assert_eq!(path.len(), 8);
    }

    #[test]
    fn detour_avoids_90_degree_v_notch_triangle_in_favor_of_45_trapezoid() {
        let mut g = RouteGrid::new(0.0, 0.0, 40.0, 40.0, 2.0);
        // Single hard obstacle right on the direct horizontal corridor y = 10 (row 5).
        g.set(10, 5, true);
        let grid = LayerGrid::from_hard(&[g]);
        let path = rrr_astar(&grid, &[(4, 5, 0)], (16, 5), &[true], 0, &[], &[], 6.0).unwrap();
        let cells: Vec<(usize, usize)> = path.iter().map(|&(c, r, _)| (c, r)).collect();
        let simp = simplify_cells(&cells);
        for w in simp.windows(3) {
            let v1 = (w[1].0 as i64 - w[0].0 as i64, w[1].1 as i64 - w[0].1 as i64);
            let v2 = (w[2].0 as i64 - w[1].0 as i64, w[2].1 as i64 - w[1].1 as i64);
            assert!(
                v1.0 * v2.0 + v1.1 * v2.1 > 0,
                "expected only 45° bends around obstacle, got 90°/acute corner in {:?}",
                simp
            );
        }
    }

    #[test]
    fn corner_turn_uses_45_degree_chamfer_instead_of_pure_90_degree_bend() {
        let mut g = RouteGrid::new(0.0, 0.0, 40.0, 40.0, 2.0);
        // Force the path to leave horizontally from (2, 10) and approach (12, 2) vertically
        // by blocking the diagonal corridor except near the corner (12, 10).
        for c in 2..11 {
            for r in 2..10 {
                if !(c >= 10 && r >= 8) {
                    g.set(c, r, true);
                }
            }
        }
        let grid = LayerGrid::from_hard(&[g]);
        let path = rrr_astar(&grid, &[(2, 10, 0)], (12, 2), &[true], 0, &[], &[], 6.0).unwrap();
        let cells: Vec<(usize, usize)> = path.iter().map(|&(c, r, _)| (c, r)).collect();
        let simp = simplify_cells(&cells);
        for w in simp.windows(3) {
            let v1 = (w[1].0 as i64 - w[0].0 as i64, w[1].1 as i64 - w[0].1 as i64);
            let v2 = (w[2].0 as i64 - w[1].0 as i64, w[2].1 as i64 - w[1].1 as i64);
            assert!(
                v1.0 * v2.0 + v1.1 * v2.1 > 0,
                "expected 45° chamfered turn instead of 90° corner: {:?}",
                simp
            );
        }
    }
}
