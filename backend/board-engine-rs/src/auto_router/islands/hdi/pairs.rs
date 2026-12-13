//! Route the pair envelope as a unit. Only accept both members together.
use super::*;
use crate::common::{footprint::BoardPad, reference_plane::reference_layer};

fn offset(line: &[P], side: f64) -> Option<Vec<P>> {
    let normals: Vec<_> = line
        .windows(2)
        .map(|w| {
            let (x, y) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            (-y / x.hypot(y), x / x.hypot(y))
        })
        .collect();
    let mut result = Vec::new();
    for (i, &p) in line.iter().enumerate() {
        let a = normals[i.saturating_sub(1)];
        let b = normals[i.min(normals.len() - 1)];
        let dot = a.0 * b.0 + a.1 * b.1;
        if dot < 0.7 {
            return None;
        }
        // Intersection of adjacent offset lines, including 45 degree bends.
        let k = side / (1. + dot);
        result.push((p.0 + k * (a.0 + b.0), p.1 + k * (a.1 + b.1)));
    }
    for (s, n) in result.windows(2).zip(normals) {
        if (s[1].0 - s[0].0) * n.1 - (s[1].1 - s[0].1) * n.0 <= 1e-6 {
            return None;
        }
    }
    Some(result)
}

fn propose(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    pair: &core_rs::BoardDiffPairConstraint,
    pads: &[BoardPad],
) -> Option<Vec<BoardTrace>> {
    let names = [pair.plus_net.as_str(), pair.minus_net.as_str()];
    let reference = reference_layer(pair.reference_layer.as_deref()?);
    if !p
        .board
        .zones
        .iter()
        .any(|z| z.layer == reference && z.net_name.eq_ignore_ascii_case("GND"))
    {
        return None;
    }
    let terminals = names.map(|n| {
        pads.iter()
            .filter(|a| a.net.as_deref() == Some(n))
            .collect::<Vec<_>>()
    });
    let [a, b] = terminals;
    if a.len() != 2 || b.len() != 2 || a.iter().chain(&b).any(|t| t.plated || t.side != a[0].side) {
        return None;
    }
    let count = p.board.layer_count;
    let layer = if a[0].side == "back" { count - 1 } else { 0 };
    let layers = copper_layers(count);
    if layers[if layer == 0 { 1 } else { count - 2 }] != reference {
        return None;
    }
    let width = routes.iter().find(|r| r.name == names[0])?.width;
    if routes.iter().find(|r| r.name == names[1])?.width != width
        || pair.spacing < p.design_rules.min_clearance
    {
        return None;
    }
    let distance = |x: &BoardPad, y: &BoardPad| (x.cx - y.cx).hypot(x.cy - y.cy);
    let j = usize::from(
        distance(a[0], b[0]) + distance(a[1], b[1]) > distance(a[0], b[1]) + distance(a[1], b[0]),
    );
    let ends = [[a[0], b[j]], [a[1], b[1 - j]]];
    let pitch = width + pair.spacing;
    // Far-apart terminals need a breakout, not a constant-pitch lane.
    if ends
        .iter()
        .any(|[x, y]| distance(x, y) > pitch + (x.w.hypot(x.h) + y.w.hypot(y.h)) / 2.)
    {
        return None;
    }
    let mut m = build_map(
        p,
        lib,
        routes,
        pitch + width,
        0.5,
        &p.design_rules,
        Some(names),
    )?;
    // No unpaired layer changes or arbitrary through vias.
    m.partial = None;
    m.barrel.fill(BLOCK);
    m.prefer_smooth = true;
    let [start, goal] = ends.map(|[x, y]| {
        let (col, row) = m.g.cell_of((x.cx + y.cx) / 2., (x.cy + y.cy) / 2.);
        layer * m.n + row * m.g.cols + col
    });
    if start == goal || !free(m.track[start], 1) || !free(m.track[goal], 1) {
        return None;
    }
    let (_, mut path) = m.search(1, &[start], &[vec![goal]], 350_000)?;
    path.reverse();
    let line: Vec<_> = path
        .iter()
        .enumerate()
        .filter(|&(i, _)| i == 0 || i + 1 == path.len() || path[i - 1] + path[i + 1] != 2 * path[i])
        .map(|(_, u)| m.pos(*u))
        .collect();
    let mut lines = [offset(&line, pitch / 2.)?, offset(&line, -pitch / 2.)?];
    let fits = |t: &BoardPad, x: P| t.land().point_sdf(x.0, x.1) <= 1e-6;
    if !fits(a[0], lines[0][0]) {
        lines.swap(0, 1);
    }
    for i in 0..2 {
        if !fits(ends[0][i], lines[i][0]) || !fits(ends[1][i], *lines[i].last()?) {
            return None;
        }
    }
    if lines[0].windows(2).any(|u| {
        lines[1]
            .windows(2)
            .any(|v| segment_segment_distance(u[0], u[1], v[0], v[1]) + 1e-6 < pitch)
    }) {
        return None;
    }
    let [x, y] = lines.each_ref().map(|l| {
        l.windows(2)
            .map(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1))
            .sum::<f64>()
    });
    if (x - y).abs() > pair.max_skew
        || (pair.length_tolerance > 0. && (x - y).abs() > pair.length_tolerance)
    {
        return None;
    }
    let mut result = vec![];
    for (name, line) in names.into_iter().zip(lines) {
        for w in line.windows(2) {
            let id = format!("ar-pair-{}-{}", pair.id, result.len());
            if p.board.traces.iter().any(|t| t.id == id) || p.board.vias.iter().any(|v| v.id == id)
            {
                return None;
            }
            result.push(BoardTrace {
                id,
                net_name: Some(name.into()),
                width,
                layer: layers[layer].clone(),
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
            });
        }
    }
    Some(result)
}

pub(super) fn route(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
) {
    let pads = resolve_board_pads(p, lib);
    for pair in p.board.diff_pair_constraints.clone() {
        if progress.is_cancelled() {
            break;
        }
        let names = [pair.plus_net.as_str(), pair.minus_net.as_str()];
        if names[0] == names[1]
            || names.iter().any(|&n| {
                fixed.contains(n)
                    || p.board
                        .power_paths
                        .iter()
                        .any(|path| path.nets.iter().any(|s| s == n))
                    || p.board
                        .traces
                        .iter()
                        .any(|t| t.net_name.as_deref() == Some(n))
                    || p.board
                        .vias
                        .iter()
                        .any(|v| v.net_name.as_deref() == Some(n))
            })
        {
            continue;
        }
        let Some(traces) = propose(p, lib, routes, &pair, &pads) else {
            continue;
        };
        let mut trial = p.clone();
        trial.board.traces.extend(traces);
        let before = board_connectivity(p, lib);
        let after = board_connectivity(&trial, lib);
        if !names.iter().all(|&n| {
            before.open_connections.iter().any(|c| c.net_name == n)
                && !after.open_connections.iter().any(|c| c.net_name == n)
        }) {
            continue;
        }
        let new = resolved_copper_regions(&trial, lib);
        // A nominal ground zone is insufficient: require the entire pair
        // projection to lie on a single continuous piece of actual fill.
        let reference = reference_layer(pair.reference_layer.as_deref().unwrap());
        if !new.iter().any(|r| {
            r.layer == reference
                && r.net_name.eq_ignore_ascii_case("GND")
                && trial.board.traces[p.board.traces.len()..]
                    .iter()
                    .all(|t| r.covers_trace(t))
        }) {
            continue;
        }
        if preserves_planes(p, &trial, lib)
            && preserves_rules(p, &trial, lib)
            && !progress.is_cancelled()
        {
            *p = trial;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miter_keeps_lane_spacing_and_rejects_reversed_inner_leg() {
        let line = [(0., 0.), (20., 0.), (30., 10.), (50., 10.)];
        let a = offset(&line, 1.).unwrap();
        let b = offset(&line, -1.).unwrap();
        for (left, right) in a.windows(2).zip(b.windows(2)) {
            let gap = segment_segment_distance(left[0], left[1], right[0], right[1]);
            assert!((gap - 2.).abs() < 1e-6);
        }
        assert!(offset(&[(0., 0.), (2., 0.), (2.1, 0.1), (2.1, 3.)], 1.).is_none());
    }
}
