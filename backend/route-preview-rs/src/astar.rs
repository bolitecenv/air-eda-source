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
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    if grid.is_cancelled() {
        return None;
    }

    let cols = grid.cols;
    let rows = grid.rows;
    let layer_count = grid.layer_count;
    let plane = cols * rows;
    // A state is (cell, layer, incoming direction). Carrying the direction lets
    // us charge a bend penalty, which is what keeps tracks as long straight or
    // 45-degree runs instead of equal-cost staircases.
    const NO_DIR: usize = 8;
    let n = plane * layer_count * (NO_DIR + 1);
    let sidx =
        |c: usize, r: usize, l: usize, d: usize| ((d * layer_count + l) * plane) + r * cols + c;
    let is_start = |c: usize, r: usize, l: usize| starts.contains(&(c, r, l));
    let heuristic = |c: usize, r: usize| -> i64 {
        let dx = (c as i64 - goal_cr.0 as i64).abs();
        let dy = (r as i64 - goal_cr.1 as i64).abs();
        10 * (dx + dy) - 6 * dx.min(dy)
    };

    let mut g_score = vec![i64::MAX; n];
    let mut came_from = vec![usize::MAX; n];
    let mut heap: BinaryHeap<Reverse<(i64, usize)>> = BinaryHeap::new();
    for &(c, r, l) in starts {
        let s = sidx(c, r, l, NO_DIR);
        if g_score[s] != 0 {
            g_score[s] = 0;
            heap.push(Reverse((heuristic(c, r), s)));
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
    let enter_cost = |c: usize, r: usize, l: usize| -> i64 {
        let o = grid.owner(l, c, r);
        let mut cost = 0i64;
        if o >= 0 && conn_net[o as usize] != my_net {
            cost += RRR_PENALTY;
        }
        // Cells that kept getting ripped up accumulate a small history penalty,
        // so later attempts detour around the congested channel instead of
        // crossing it again (negotiated congestion).
        cost += grid.hist[l][grid.idx(c, r)] as i64 * RRR_HIST_WEIGHT;
        cost
    };

    let decode = |state: usize| -> (usize, usize, usize, usize) {
        let d = state / (plane * layer_count);
        let rest = state % (plane * layer_count);
        let l = rest / plane;
        let cell = rest % plane;
        (cell % cols, cell / cols, l, d)
    };

    while let Some(Reverse((_f, current))) = heap.pop() {
        if grid.is_cancelled() {
            return None;
        }
        let (c, r, l, dir) = decode(current);
        if (c, r) == goal_cr && goal_layers[l] {
            let mut path = vec![(c, r, l)];
            let mut node = current;
            while came_from[node] != usize::MAX {
                node = came_from[node];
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
            let is_goal = (nc, nr) == goal_cr && goal_layers[l];
            if grid.is_hard(l, nc, nr) && !is_goal && !is_start(nc, nr, l) {
                continue;
            }
            let step = if dc != 0 && dr != 0 { 14 } else { 10 };
            // Bend penalty: changing heading costs extra, so the cheapest path is
            // a few long runs rather than a staircase of one-cell zig-zags.
            let bend = if dir != NO_DIR && dir != ni {
                RRR_TURN_COST
            } else {
                0
            };
            // Reversal penalty: heading back more than 90° (dot < 0) doubles the
            // trace back on itself, creating the sharp "V" re-entrant corners that
            // act as impedance discontinuities and small radiators. Charging extra
            // for these keeps the route monotonic unless the channels force it.
            let reversal_extra = if dir != NO_DIR && dir != ni {
                let (vx1, vy1) = neighbors[dir];
                let (vx2, vy2) = neighbors[ni];
                if vx1 * vx2 + vy1 * vy2 < 0 {
                    RRR_REVERSAL_COST
                } else {
                    0
                }
            } else {
                0
            };
            let tentative = g_score[current]
                .saturating_add(step)
                .saturating_add(bend)
                .saturating_add(reversal_extra)
                .saturating_add(enter_cost(nc, nr, l));
            let neighbor = sidx(nc, nr, l, ni);
            if tentative < g_score[neighbor] {
                g_score[neighbor] = tentative;
                came_from[neighbor] = current;
                heap.push(Reverse((tentative + heuristic(nc, nr), neighbor)));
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
                (wx - vx).hypot(wy - vy) < via_diameter / 2.0 + diameter / 2.0 + RRR_VIA_GAP
            })
        };
        if via_clash {
            continue;
        }
        // The barrel exists on every copper layer, not just the two it joins:
        // refuse a via on a hard cell (a pad or kept copper) of any layer, and
        // price crossing another net's cell on any layer like a planar crossing.
        let via_hits_hard = (0..layer_count).any(|vl| {
            vl != l
                && grid.is_hard(vl, c, r)
                && !is_start(c, r, vl)
                && !((c, r) == goal_cr && goal_layers[vl])
        });
        if via_hits_hard {
            continue;
        }
        let via_cross_cost = if (0..layer_count).any(|vl| {
            let o = grid.owner(vl, c, r);
            vl != l && o >= 0 && conn_net[o as usize] != my_net
        }) {
            RRR_PENALTY
        } else {
            0
        };
        // Iterating layers, not `goal_layers`: `ol` addresses the grid, the
        // start set and the cost function as well, and `goal_layers` is only
        // one of the per-layer facts consulted. (It is built as
        // `vec![false; layer_count]`, so the index is in range.)
        #[allow(clippy::needless_range_loop)]
        for ol in 0..layer_count {
            if ol == l {
                continue;
            }
            let is_goal = (c, r) == goal_cr && goal_layers[ol];
            if grid.is_hard(ol, c, r) && !is_goal && !is_start(c, r, ol) {
                continue;
            }
            let tentative = g_score[current]
                .saturating_add(RRR_VIA_COST)
                .saturating_add(via_cross_cost)
                .saturating_add(enter_cost(c, r, ol));
            let neighbor = sidx(c, r, ol, dir);
            if tentative < g_score[neighbor] {
                g_score[neighbor] = tentative;
                came_from[neighbor] = current;
                heap.push(Reverse((tentative + heuristic(c, r), neighbor)));
            }
        }
    }

    None
}
