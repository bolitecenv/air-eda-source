//! Existing A* search. Ordering and costs are unchanged.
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
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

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
    let mut min_gc = usize::MAX;
    let mut max_gc = 0usize;
    let mut min_gr = usize::MAX;
    let mut max_gr = 0usize;
    let mut has_goal = false;
    for &(c, r, l) in goals {
        if c < cols && r < rows && l < layer_count {
            goal_mask[l * plane + r * cols + c] = true;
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
    let heuristic = |c: usize, r: usize| -> u32 {
        let dx = if c < min_gc {
            (min_gc - c) as u32
        } else if c > max_gc {
            (c - max_gc) as u32
        } else {
            0
        };
        let dy = if r < min_gr {
            (min_gr - r) as u32
        } else if r > max_gr {
            (r - max_gr) as u32
        } else {
            0
        };
        10 * (dx + dy) - 6 * dx.min(dy)
    };

    let mut g_score = vec![u32::MAX; n];
    let mut came_from = vec![u32::MAX; n];
    let mut heap: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
    for &(c, r, l) in starts {
        if c >= cols || r >= rows || l >= layer_count {
            continue;
        }
        let s = sidx(c, r, l, NO_DIR);
        if g_score[s] != 0 {
            g_score[s] = 0;
            heap.push(Reverse((heuristic(c, r), s as u32)));
        }
    }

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

    // Cost to be on a cell (penalty for crossing another net, plus the
    // negotiated-congestion history term). Hard cells are rejected before this
    // is called (except start/goal).
    let enter_cost = |c: usize, r: usize, l: usize| -> u32 {
        let o = grid.owner(l, c, r);
        let mut cost = 0u32;
        if o >= 0 && conn_net[o as usize] != my_net {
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

    while let Some(Reverse((f, current_u32))) = heap.pop() {
        if grid.is_cancelled() {
            return None;
        }
        let current = current_u32 as usize;
        let (c, r, l, dir) = decode(current);
        if f > g_score[current].saturating_add(heuristic(c, r)) {
            continue;
        }
        if is_goal(c, r, l) {
            let mut path = vec![(c, r, l)];
            let mut node = current;
            while came_from[node] != u32::MAX {
                node = came_from[node] as usize;
                let (pc, pr, pl, _) = decode(node);
                path.push((pc, pr, pl));
            }
            path.reverse();
            // Collapse the repeated cell a via move produces (same cell, two layers).
            path.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && a.2 == b.2);
            return Some(path);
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
            let tentative = g_score[current]
                .saturating_add(step)
                .saturating_add(bend_cost)
                .saturating_add(enter_cost(nc, nr, l));
            let neighbor = sidx(nc, nr, l, ni);
            if tentative < g_score[neighbor] {
                g_score[neighbor] = tentative;
                came_from[neighbor] = current_u32;
                heap.push(Reverse((
                    tentative.saturating_add(heuristic(nc, nr)),
                    neighbor as u32,
                )));
            }
        }

        // Via move: a through-hole via connects every copper layer, so one via
        // hop can jump to any layer (not just the neighbours) — otherwise deep
        // inner layers would only be reachable by stacking several vias in the
        // same spot. Carry the pre-via heading through the layer change so the
        // first move after the via is checked against it: a via that doubles
        // the trace back the way it came pays the reversal penalty, which is
        // what removes the V-shaped notch right at via transitions.
        if grid
            .via_blocked
            .get(grid.idx(c, r))
            .copied()
            .unwrap_or(false)
        {
            continue;
        }
        let via_clash = if via_keepout.is_empty() {
            false
        } else {
            let (wx, wy) = grid.center(c, r);
            via_keepout.iter().any(|&(vx, vy, diameter)| {
                (wx - vx).hypot(wy - vy) < via_diameter / 2.0 + diameter / 2.0 + via_gap
            })
        };
        if via_clash {
            continue;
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
            let tentative = g_score[current]
                .saturating_add(RRR_VIA_COST as u32)
                .saturating_add(via_cross_cost)
                .saturating_add(enter_cost(c, r, ol));
            let neighbor = sidx(c, r, ol, dir);
            if tentative < g_score[neighbor] {
                g_score[neighbor] = tentative;
                came_from[neighbor] = current_u32;
                heap.push(Reverse((
                    tentative.saturating_add(heuristic(c, r)),
                    neighbor as u32,
                )));
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
