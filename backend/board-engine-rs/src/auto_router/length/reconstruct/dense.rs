//! Batch HDI length tuning. Each group contains electrical paths, and
//! the first net of each path is adjustable. A path may cross a resistor.
use super::*;
use std::collections::BTreeMap;

struct Scene<'a> {
    pads: &'a [BoardPad],
    outline: Option<Vec<[f64; 2]>>,
    pairs: HashMap<String, (f64, Option<String>)>,
}
struct Window<'a> {
    scene: &'a Scene<'a>,
    obstacles: Vec<Obstacle>,
    lands: Vec<(&'a BoardPad, f64)>,
    margin: f64,
}
impl<'a> Window<'a> {
    fn clear(&self, a: P, b: P) -> bool {
        self.obstacles.iter().all(|o| o.clear(a, b))
            && self.lands.iter().all(|(p, g)| {
                segment_copper_pad_distance(a, b, p.cx, p.cy, p.w / 2., p.h / 2., p.round) >= *g
            })
    }
    fn inside(&self, path: &[P]) -> bool {
        self.scene.outline.as_deref().is_none_or(|poly| {
            path.windows(2)
                .all(|w| track_inside_outline(w[0], w[1], poly, self.margin))
        })
    }
}
impl Scene<'_> {
    fn window<'a>(&'a self, p: &Project, j: usize, reach: f64, shoving: bool) -> Window<'a> {
        let t = &p.board.traces[j];
        let dr = &p.design_rules;
        let layer = &t.layer;
        let r = t.width / 2.;
        let pair = self.pairs.get(t.net_name.as_deref().unwrap_or_default());
        let mut obstacles = vec![];
        let mut lands = vec![];
        let [a, b] = ends(t);
        let len = norm(sub(b, a));
        let u = step((0., 0.), sub(b, a), 1. / len);
        let near = |x: P, y: P, g: f64| {
            let (s, d) = (sub(x, a), sub(y, a));
            let (l, h) = (dot(s, u), dot(d, u));
            let (c, f) = (cross(s, u), cross(d, u));
            l.max(h) >= -g && l.min(h) <= len + g && c.min(f) <= reach + g && c.max(f) >= -reach - g
        };
        let mut add = |x: P, y: P, g: f64| {
            if near(x, y, g) {
                obstacles.push(Obstacle { a: x, b: y, r: g });
            }
        };
        for (k, v) in p.board.traces.iter().enumerate() {
            if k == j || v.layer != *layer {
                continue;
            }
            let mut gap = dr.min_clearance + 0.01;
            if let (Some((s, _)), Some((d, _))) = (
                pair,
                self.pairs.get(v.net_name.as_deref().unwrap_or_default()),
            ) {
                if v.net_name != t.net_name {
                    gap = gap.max(s.max(*d) + if shoving { -1e-8 } else { 0.02 });
                }
            }
            let [x, y] = ends(v);
            add(x, y, r + v.width / 2. + gap);
        }
        for v in &p.board.vias {
            let x = (v.x, v.y);
            let mut gap: f64 = 0.;
            if v.connects_layer(layer) {
                let dia = v.diameter_on(layer);
                gap = dia / 2. + dr.via_trace_gap(dia, v.drill) + 0.02;
            }
            if let Some((_, Some(z))) = pair {
                if v.connects_layer(z)
                    && !p
                        .board
                        .zones
                        .iter()
                        .any(|q| q.layer == *z && Some(&q.net_name) == v.net_name.as_ref())
                {
                    gap = gap.max(v.diameter_on(z) / 2. + dr.min_clearance + 0.13);
                }
            }
            if gap > 0. {
                add(x, x, r + gap);
            }
        }
        for pad in self.pads {
            if !pad.plated
                && !((layer == "front_copper" && pad.side == "front")
                    || (layer == "back_copper" && pad.side == "back"))
            {
                continue;
            }
            let x = (pad.cx, pad.cy);
            let g = dr.pad_track_clearance(pad.plated) + r + 0.04;
            if near(x, x, g + pad.w.hypot(pad.h) / 2.) {
                lands.push((pad, g));
            }
        }
        Window {
            scene: self,
            obstacles,
            lands,
            margin: r + dr.min_edge_clearance,
        }
    }
}
#[derive(Clone)]
struct Move {
    index: usize,
    points: Vec<P>,
    gain: f64,
}
// Find a U within one straight segment. The cap and two diagonal
// entry/exit legs consume 2*d + cap of the original run. The long legs
// can extend until they hit an obstacle, even on very short source runs.
fn search(scene: &Scene, p: &Project, name: &str, left: f64, mode: usize) -> Option<Move> {
    let mut best = None;
    let mut high = 0.;
    let alpha = 2. * (std::f64::consts::SQRT_2 - 1.);
    for (j, t) in p.board.traces.iter().enumerate() {
        if t.net_name.as_deref() != Some(name)
            || !t.layer.ends_with("_copper")
            || super::super::super::grid::is_fixed_pour_stub(t)
        {
            continue;
        }
        if scene
            .pairs
            .values()
            .any(|(_, l)| l.as_ref() == Some(&t.layer))
        {
            continue;
        }
        let [a, b] = ends(t);
        let delta = sub(b, a);
        let len = norm(delta);
        if len < 3.4
            || (delta.0.abs().min(delta.1.abs()) > 1e-6
                && (delta.0.abs() - delta.1.abs()).abs() > 1e-6)
        {
            continue;
        }
        let u = step((0., 0.), delta, 1. / len);
        let v = (-u.1, u.0);
        let xy = |x: f64, y: f64| step(step(a, u, x), v, y);
        let window = scene.window(p, j, (left / 2. + 4.).min(90.), false);
        let ds: &[f64] = if mode == 4 {
            &[0., 0.35, 0.5]
        } else if mode == 3 {
            &[0.42, 0.52, 0.72]
        } else if mode == 2 {
            &[0.4, 0.5, 0.65, 1., 1.6]
        } else if mode == 0 {
            &[3., 2., 1.25, 0.85, 0.58]
        } else {
            &[0.45, 0.75, 1.1]
        };
        let caps: &[f64] = if mode == 3 {
            &[1.63, 1.78, 2.1, 2.8]
        } else if mode == 2 {
            &[1.68, 1.85, 2.15, 2.65, 3.3, 4.1, 6., 10.]
        } else if mode == 0 {
            &[10.8, 7., 4.5, 3.2, 2.55, 2.05, 1.75]
        } else {
            &[1.9, 1.75, 2.3]
        };
        let mut local = 0.;
        'sizes: for &corner in ds {
            for &cap in caps {
                if cap < t.width + p.design_rules.min_clearance {
                    continue;
                }
                let d = corner.min(left / alpha);
                if (d < 0.36 && mode != 4) || 2. * d + cap > len - 0.8 {
                    continue;
                }
                let top = (d + (left - alpha * d) / 2.).min(87.);
                for side in [1., -1.] {
                    let mut offset = 0.4;
                    while offset + 2. * d + cap <= len - 0.4 {
                        let x = offset;
                        offset += if mode == 0 {
                            0.35
                        } else if mode == 3 {
                            0.06
                        } else if mode == 2 {
                            0.13
                        } else {
                            0.2
                        };
                        let start = xy(x, 0.);
                        let q = xy(x + d, side * d);
                        let r = xy(x + d + cap, side * d);
                        let end = xy(x + 2. * d + cap, 0.);
                        if !window.clear(start, q) || !window.clear(r, end) {
                            continue;
                        }
                        let free = |h: f64| {
                            window.clear(q, xy(x + d, side * h))
                                && window.clear(r, xy(x + d + cap, side * h))
                        };
                        let mut h = d;
                        let mut hi = top;
                        if free(top) {
                            h = top;
                        } else {
                            while hi - h > 0.15 {
                                let mid = (hi + h) / 2.;
                                if free(mid) {
                                    h = mid;
                                } else {
                                    hi = mid;
                                }
                            }
                        }
                        while h >= d - 1e-8 {
                            let gain = 2. * (h - d) + alpha * d;
                            if gain < local - 0.3 {
                                break;
                            }
                            let e = xy(x + d, h * side);
                            let f = xy(x + d + cap, h * side);
                            let score =
                                gain + if mode == 0 {
                                    0.025 * cap.min(9.) + 0.02 * d
                                } else {
                                    -0.015 * cap - 0.03 * d
                                } + 0.002 * x.min(len - x - 2. * d - cap)
                                    + if (left - gain).abs() < 1e-6 { 2. } else { 0. };
                            if (d > 0. || h >= 0.8)
                                && score > high
                                && window.clear(e, f)
                                && (h - d < 1e-7 || h - d > 0.35)
                            {
                                let mut points = vec![a, start, q, e, f, r, end, b];
                                points.dedup_by(|a, b| norm(sub(*a, *b)) < 1e-7);
                                if window.inside(&points) {
                                    high = score;
                                    local = gain;
                                    best = Some(Move {
                                        index: j,
                                        points,
                                        gain,
                                    });
                                    if (left - gain).abs() < 1e-6 && cap >= 5. {
                                        break 'sizes;
                                    }
                                    break;
                                }
                            }
                            h -= 0.25;
                        }
                    }
                }
            }
        }
    }
    best
}
fn insert(p: &mut Project, m: Move) {
    let t = p.board.traces[m.index].clone();
    let mut fresh = Vec::with_capacity(m.points.len());
    while fresh.len() + 1 < m.points.len() {
        let id = format!("lm-dense-{}", LM_SEQ.fetch_add(1, Ordering::Relaxed));
        if !p.board.traces.iter().any(|t| t.id == id) && !p.board.vias.iter().any(|v| v.id == id) {
            fresh.push(id);
        }
    }
    let tracks = m.points.windows(2).zip(fresh).map(|(w, id)| BoardTrace {
        id,
        x1: w[0].0,
        y1: w[0].1,
        x2: w[1].0,
        y2: w[1].1,
        ..t.clone()
    });
    p.board.traces.splice(m.index..=m.index, tracks);
}
fn fill(scene: &Scene, p: &mut Project, n: &str, target: f64, mode: usize) -> f64 {
    let mut left = target - net_total_length(p, n);
    for _ in 0..28 {
        if left < 0.001 {
            break;
        }
        let Some(m) = search(scene, p, n, left, mode)
            .or_else(|| search(scene, p, n, left, if mode == 0 { 1 } else { 0 }))
        else {
            break;
        };
        left -= m.gain;
        insert(p, m);
    }
    left
}
// Move a parallel neighbor away using two diagonal transitions. Spend
// only its outstanding length budget and preserve its original terminals.
fn shove_candidates(
    scene: &Scene,
    p: &Project,
    n: &str,
    goals: &BTreeMap<String, f64>,
) -> Vec<Move> {
    let mut moves = vec![];
    for t in p
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.as_deref() == Some(n))
    {
        let [a, b] = ends(t);
        let len = norm(sub(b, a));
        if len < 7. {
            continue;
        }
        let u = step((0., 0.), sub(b, a), 1. / len);
        let v = (-u.1, u.0);
        for (j, m) in p.board.traces.iter().enumerate() {
            let Some(name) = &m.net_name else {
                continue;
            };
            if name == n
                || m.layer != t.layer
                || !goals.contains_key(name)
                || super::super::super::grid::is_fixed_pour_stub(m)
            {
                continue;
            }
            let [x, y] = ends(m);
            let width = dot(sub(y, x), v).abs();
            if width > 1e-5 {
                continue;
            }
            let gap = dot(sub(x, a), v);
            if gap.abs() > 5. || gap.abs() < 0.1 {
                continue;
            }
            let sign = gap.signum();
            let mut bounds = [dot(sub(x, a), u), dot(sub(y, a), u)];
            bounds.sort_by(f64::total_cmp);
            let [lo, hi] = bounds;
            if hi.min(len) - lo.max(0.) < 6. {
                continue;
            }
            let left = goals[name] - net_total_length(p, name);
            if left < 0.8 {
                continue;
            }
            let win = scene.window(p, j, 12., true);
            for (l, h) in [
                (0., len),
                (2., len - 2.),
                (0., len / 2.),
                (len / 2., len),
                (lo, hi),
                (4., len - 4.),
                (7., len - 7.),
                (9., len - 3.),
            ] {
                for i in (1..=10).rev() {
                    let d = i as f64;
                    let start = l.max(lo + 2. + d);
                    let end = h.min(hi - 2. - d);
                    if end - start < 4. {
                        continue;
                    }
                    let gain = 2. * (std::f64::consts::SQRT_2 - 1.) * d;
                    if gain > left {
                        continue;
                    }
                    let xy =
                        |along: f64, across: f64| step(step(a, u, along), v, gap + sign * across);
                    let mut points = vec![
                        xy(lo, 0.),
                        xy(start - d, 0.),
                        xy(start, d),
                        xy(end, d),
                        xy(end + d, 0.),
                        xy(hi, 0.),
                    ];
                    if dot(sub(y, x), u) < 0. {
                        points.reverse();
                    }
                    points[0] = x;
                    points[5] = y;
                    if points[1..5].windows(2).all(|w| win.clear(w[0], w[1])) && win.inside(&points)
                    {
                        moves.push(Move {
                            index: j,
                            points,
                            gain,
                        });
                        break;
                    }
                }
            }
        }
    }
    moves
}
/// Tune all groups as one transaction, including any displaced neighbors.
/// The original board is untouched if a group cannot fit or the resulting
/// copper breaks connectivity, reference planes or pair constraints.
pub fn tune_dense_groups(
    project: &mut Project,
    lib: &Lib,
    groups: &[Vec<Vec<String>>],
) -> Result<usize, String> {
    let mut unique = BTreeSet::new();
    if groups.is_empty() {
        return Err("No signal groups selected".into());
    }
    for group in groups {
        if group.len() < 2 {
            return Err("Each group needs at least two signals".into());
        }
        for signal in group {
            if signal.is_empty() {
                return Err("Empty signal path".into());
            }
            for n in signal {
                if !unique.insert(n) || n.is_empty() || net_total_length(project, n) <= 0. {
                    return Err(format!("Missing or repeated routed net: {n}"));
                }
                if project.board.traces.iter().any(|t| {
                    t.net_name.as_ref() == Some(n)
                        && super::super::super::grid::is_fixed_pour_stub(t)
                }) {
                    return Err(format!("Fixed pour connection: {n}"));
                }
            }
        }
    }
    let mut work = project.clone();
    let p = &mut work;
    let pads = resolve_board_pads(p, lib);
    let mut scene = Scene {
        pads: &pads,
        outline: board_outline_polygon(&p.board),
        pairs: HashMap::new(),
    };
    for q in &p.board.diff_pair_constraints {
        for n in [&q.plus_net, &q.minus_net] {
            scene.pairs.insert(
                n.clone(),
                (q.spacing, q.reference_layer.as_deref().map(reference_layer)),
            );
        }
    }
    let mut goals = BTreeMap::new();
    for g in groups {
        let target = g
            .iter()
            .map(|s| s.iter().map(|n| net_total_length(p, n)).sum::<f64>())
            .fold(0., f64::max);
        for s in g {
            if let Some(n) = s.first() {
                goals.insert(
                    n.clone(),
                    target - s[1..].iter().map(|n| net_total_length(p, n)).sum::<f64>(),
                );
            }
        }
    }
    // A dry run identifies constrained signals before they lose available
    // area to their easier neighbors. Retry those first on untouched copper.
    let mut names: Vec<_> = goals.keys().cloned().collect();
    names.sort_by_cached_key(|n| {
        let len = net_total_length(p, n);
        ((len - goals[n]) / len * 10000.) as i64
    });
    let orig = p.board.traces.clone();
    let mut hard = vec![];
    for n in &names {
        let left = fill(&scene, p, n, goals[n], 0);
        if left > 0.001 {
            hard.push(n.clone());
        }
    }
    p.board.traces = orig;
    names.sort_by_key(|n| !hard.contains(n));
    for n in &names {
        let initial = p.board.traces.clone();
        let mut best = fill(&scene, p, n, goals[n], 0);
        if best <= 0.001 {
            continue;
        }
        let mut keep = p.board.traces.clone();
        p.board.traces = initial.clone();
        let moves = shove_candidates(&scene, p, n, &goals);
        let mut variants = vec![vec![]];
        for m in &moves {
            variants.push(vec![m.clone()]);
        }
        for (k, m) in moves.iter().enumerate() {
            for u in &moves[..k] {
                if m.index != u.index && initial[m.index].net_name == initial[u.index].net_name {
                    let mut v = vec![m.clone(), u.clone()];
                    v.sort_by_key(|x| std::cmp::Reverse(x.index));
                    if m.gain + u.gain
                        < goals[initial[u.index].net_name.as_ref().unwrap()]
                            - net_total_length(p, initial[u.index].net_name.as_ref().unwrap())
                    {
                        variants.push(v);
                    }
                }
            }
        }
        for variant in variants {
            for mode in [2, 1, 0, 3, 4] {
                p.board.traces.clone_from(&initial);
                for mv in &variant {
                    insert(p, mv.clone());
                }
                let left = fill(&scene, p, n, goals[n], mode);
                if left < best {
                    best = left;
                    keep.clone_from(&p.board.traces);
                }
                if best < 0.001 {
                    break;
                }
            }
            if best < 0.001 {
                break;
            }
        }
        if best > 0.001 {
            p.board.traces.clone_from(&initial);
            if escape(&scene, p, n, goals[n], lib) {
                continue;
            }
            let base_v = p.board.vias.clone();
            let mut nearby = vec![];
            for t in initial.iter().filter(|t| t.net_name.as_ref() == Some(n)) {
                let [a, b] = ends(t);
                for u in &initial {
                    let Some(m) = u.net_name.as_ref() else {
                        continue;
                    };
                    if m == n
                        || t.layer != u.layer
                        || !goals.contains_key(m)
                        || scene.pairs.contains_key(m)
                        || nearby.contains(m)
                    {
                        continue;
                    }
                    let [x, y] = ends(u);
                    if distance(a, b, x, y) < 5.
                        && norm(sub(x, y)) > 6.
                        && net_total_length(p, m) + 0.1 < goals[m]
                    {
                        nearby.push(m.clone());
                    }
                }
            }
            nearby.sort_by_key(|m| {
                std::cmp::Reverse(
                    base_v
                        .iter()
                        .filter(|v| v.net_name.as_ref() == Some(m))
                        .count(),
                )
            });
            'neighbors: for m in nearby.iter().take(6) {
                p.board.traces.clone_from(&initial);
                p.board.vias.clone_from(&base_v);
                if !escape(&scene, p, m, goals[m], lib) {
                    continue;
                }
                let moved = p.board.traces.clone();
                for mode in [0, 2, 1, 3] {
                    p.board.traces.clone_from(&moved);
                    let left = fill(&scene, p, n, goals[n], mode);
                    if left < 0.001 {
                        keep = p.board.traces.clone();
                        best = left;
                        break 'neighbors;
                    }
                }
            }
            if best > 0.001 {
                p.board.vias = base_v;
            }
        }
        p.board.traces = keep;
    }
    let nets: Vec<_> = goals.keys().cloned().collect();
    let verify = |q: &Project| -> Result<(), String> {
        for (name, goal) in &goals {
            let delta = (net_total_length(q, name) - goal).abs();
            if delta >= 0.001 {
                return Err(format!(
                    "Unable to match {name}: {:.6} mm remaining",
                    delta / 10.
                ));
            }
        }
        Ok(())
    };
    verify(p)?;
    restore_planes(p, lib);
    reconstruct_lengths(p, lib, &nets);
    round_lengths(p, lib, &nets);
    smooth_tuned_lengths(p, lib, &nets);
    verify(p)?;
    if !super::clean(p, lib)
        || !crate::common::drc::diff_pair_constraint_drc(p).is_empty()
        || !crate::common::drc::design_intent_drc(p, lib).is_empty()
        || !board_connectivity(p, lib).open_connections.is_empty()
    {
        return Err(
            "Length matching failed copper, connectivity, reference plane or pair checks".into(),
        );
    }
    project.board = work.board;
    Ok(nets.len())
}

// Bounded octilinear A* for an inner-layer escape or plane bridge.
fn escape_path(p: &Project, t: &BoardTrace, a: P, b: P) -> Option<Vec<P>> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let pitch = 0.25;
    let margin = 32.;
    let origin = (
        a.0 - ((a.0 - b.0).max(0.) / pitch).ceil() * pitch - margin,
        a.1 - ((a.1 - b.1).max(0.) / pitch).ceil() * pitch - margin,
    );
    let cell = |x: f64| (x / pitch).round() as usize;
    let w = cell((a.0 - b.0).abs() + 2. * margin) + 1;
    let h = cell((a.1 - b.1).abs() + 2. * margin) + 1;
    if w > 1200 || h > 1200 {
        return None;
    }
    let idx = |q: P| cell(q.0 - origin.0) + w * cell(q.1 - origin.1);
    let pt = |i: usize| {
        (
            origin.0 + (i % w) as f64 * pitch,
            origin.1 + (i / w) as f64 * pitch,
        )
    };
    let start = idx(a);
    let end = idx(b);
    if norm(sub(pt(start), a)) > 1e-6 {
        return None;
    }
    let dr = &p.design_rules;
    let mut blocked = vec![false; w * h];
    let mut mark = |x: P, y: P, r: f64| {
        let x0 = cell(x.0.min(y.0) - r - origin.0);
        let x1 = cell(x.0.max(y.0) + r - origin.0).min(w - 1);
        let y0 = cell(x.1.min(y.1) - r - origin.1);
        let y1 = cell(x.1.max(y.1) + r - origin.1).min(h - 1);
        for row in y0..=y1 {
            for col in x0..=x1 {
                let i = row * w + col;
                let q = pt(i);
                if norm(sub(q, closest_point_on_segment(q, x, y))) < r {
                    blocked[i] = true;
                }
            }
        }
    };
    for u in &p.board.traces {
        if u.layer == t.layer && u.net_name != t.net_name {
            let [x, y] = ends(u);
            mark(x, y, (u.width + t.width) / 2. + dr.min_clearance + 0.04);
        }
    }
    for v in &p.board.vias {
        if v.connects_layer(&t.layer) && v.net_name != t.net_name {
            let x = (v.x, v.y);
            let d = v.diameter_on(&t.layer);
            mark(
                x,
                x,
                (d + t.width) / 2. + dr.via_trace_gap(d, v.drill) + 0.04,
            );
        }
    }
    if blocked[start] || blocked[end] {
        return None;
    }
    let mut queue = BinaryHeap::new();
    let mut dist = vec![usize::MAX; w * h];
    let mut prev = vec![usize::MAX; w * h];
    dist[start] = 0;
    queue.push(Reverse((0, 0, start)));
    while let Some(Reverse((_, g, i))) = queue.pop() {
        if g != dist[i] {
            continue;
        }
        if i == end {
            let mut path = vec![b];
            let mut k = i;
            while k != start {
                let j = prev[k];
                if j != start && k + prev[j] != 2 * j {
                    path.push(pt(j));
                }
                k = j;
            }
            path.push(a);
            path.reverse();
            let z = path.len() - 2;
            let u = path[z];
            let d = sub(b, u);
            let l = d.0.abs().min(d.1.abs());
            if l > 1e-7 && (d.0.abs() - d.1.abs()).abs() > 1e-7 {
                // Intersect the final two runs at the true off-grid pad
                // center, avoiding a sub-grid tail at the terminal.
                let diag = (d.0.signum(), d.1.signum());
                if z > 0 && (d.0.abs() - d.1.abs()).abs() < pitch {
                    let prior = path[z - 1];
                    let v = sub(u, prior);
                    let det = cross(v, diag);
                    if det.abs() > 1e-7 {
                        let corner = step(prior, v, cross(sub(b, prior), diag) / det);
                        if norm(sub(corner, u)) < pitch && dot(sub(corner, prior), v) > 0. {
                            path[z] = corner;
                            return Some(path);
                        }
                    }
                }
                path.insert(z + 1, step(u, diag, l));
            }
            return Some(path);
        }
        if i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1 {
            continue;
        }
        for j in [
            i - 1,
            i + 1,
            i - w,
            i + w,
            i - w - 1,
            i - w + 1,
            i + w - 1,
            i + w + 1,
        ] {
            if blocked[j] {
                continue;
            }
            let cost =
                g + if i.abs_diff(j) == 1 || i.abs_diff(j) == w {
                    100
                } else {
                    141
                } + if i != start && prev[i] + j != 2 * i {
                    400
                } else {
                    0
                };
            if cost >= dist[j] {
                continue;
            }
            prev[j] = i;
            dist[j] = cost;
            let dx = (j % w).abs_diff(end % w);
            let dy = (j / w).abs_diff(end / w);
            queue.push(Reverse((
                cost + dx.max(dy) * 100 + dx.min(dy) * 41,
                cost,
                j,
            )));
        }
    }
    None
}
// Reuse the net's existing HDI build-up types. Only unbranched, two-pad
// front-side nets are eligible for a layer change.
fn escape(scene: &Scene, p: &mut Project, n: &str, goal: f64, lib: &Lib) -> bool {
    let pads: Vec<_> = scene
        .pads
        .iter()
        .filter(|q| q.net.as_deref() == Some(n))
        .collect();
    let [one, two] = pads.as_slice() else {
        return false;
    };
    if pads.iter().any(|q| q.side != "front" || q.plated) {
        return false;
    }
    let a = (one.cx, one.cy);
    let b = (two.cx, two.cy);
    let tracks = &p.board.traces;
    let Some(t) = tracks
        .iter()
        .find(|t| t.net_name.as_deref() == Some(n))
        .cloned()
    else {
        return false;
    };
    let vias = &p.board.vias;
    let own: Vec<_> = vias
        .iter()
        .filter(|v| v.net_name == t.net_name)
        .cloned()
        .collect();
    if own.is_empty() || own.iter().any(|v| v.stack.is_none()) {
        return false;
    }
    let orig_t = tracks.clone();
    let orig_v = vias.clone();
    for k in 1..p.board.layer_count.saturating_sub(1) {
        let layer = format!("in{k}_copper");
        if scene
            .pairs
            .values()
            .any(|(_, z)| z.as_ref() == Some(&layer))
        {
            continue;
        }
        let mut stack = vec![];
        let mut prev = "front_copper".to_string();
        for i in 1..=k {
            let next = format!("in{i}_copper");
            let mut options = own.iter().filter(|v| {
                v.stack
                    .as_ref()
                    .is_some_and(|s| s.start_layer == prev && s.end_layer == next)
            });
            let (Some(x), Some(y)) = (options.next(), options.next()) else {
                break;
            };
            for (mut via, q) in [(x.clone(), a), (y.clone(), b)] {
                via.x = q.0;
                via.y = q.1;
                stack.push(via);
            }
            prev = next;
        }
        if prev != layer {
            continue;
        }
        let run = BoardTrace { layer, ..t.clone() };
        let Some(path) = escape_path(p, &run, a, b) else {
            continue;
        };
        let len = polyline_len(&path);
        if len > goal + 0.001 {
            continue;
        }
        for mode in [0, 2, 1] {
            p.board.traces.clone_from(&orig_t);
            p.board.vias.clone_from(&orig_v);
            p.board.traces.retain(|v| v.net_name != run.net_name);
            p.board.vias.retain(|v| v.net_name != run.net_name);
            p.board.vias.extend(stack.clone());
            let index = p.board.traces.len();
            p.board.traces.push(run.clone());
            insert(
                p,
                Move {
                    index,
                    points: path.clone(),
                    gain: 0.,
                },
            );
            if fill(scene, p, n, goal, mode) < 0.001 && super::clean(p, lib) {
                return true;
            }
        }
    }
    p.board.traces = orig_t;
    p.board.vias = orig_v;
    false
}

// Restore a cut plane using only existing via lands on a common inner
// layer. Recompute the components after each bridge, including all pours.
fn restore_planes(p: &mut Project, lib: &Lib) {
    use crate::common::{
        connectivity::pour_pad_components, pour_geometry::resolved_copper_regions,
    };
    let mut tried = BTreeSet::new();
    for _ in 0..8 {
        let opens = board_connectivity(p, lib).open_connections;
        if opens.is_empty() {
            break;
        }
        let regions = resolved_copper_regions(p, lib);
        let mut changed = false;
        'nets: for edge in opens {
            let n = &edge.net_name;
            if !p.board.zones.iter().any(|z| &z.net_name == n) {
                continue;
            }
            let roots = pour_pad_components(p, lib, &regions, n);
            let ids: BTreeSet<_> = roots.pads.iter().copied().collect();
            let mut options = vec![];
            let vs: Vec<_> = p
                .board
                .vias
                .iter()
                .filter(|v| v.net_name.as_ref() == Some(n))
                .cloned()
                .zip(roots.vias)
                .filter(|(_, r)| ids.contains(r))
                .collect();
            for (j, (v, r)) in vs.iter().enumerate() {
                for (u, s) in &vs[..j] {
                    if r == s {
                        continue;
                    }
                    let a = (v.x, v.y);
                    let b = (u.x, u.y);
                    let d = norm(sub(b, a));
                    if d > 60. || d < 0.1 {
                        continue;
                    }
                    for k in 1..p.board.layer_count - 1 {
                        let layer = format!("in{k}_copper");
                        if v.connects_layer(&layer)
                            && u.connects_layer(&layer)
                            && !p.board.diff_pair_constraints.iter().any(|pair| {
                                pair.reference_layer.as_deref().map(reference_layer)
                                    == Some(layer.clone())
                            })
                        {
                            options.push((d, a, b, layer));
                        }
                    }
                }
            }
            options.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, a, b, layer) in options.into_iter().take(80) {
                if !tried.insert((n.clone(), key(a), key(b), layer.clone())) {
                    continue;
                }
                let t = BoardTrace {
                    bulge: 0.0,
                    id: String::new(),
                    layer,
                    net_name: Some(n.clone()),
                    width: p.design_rules.min_track_width,
                    x1: a.0,
                    y1: a.1,
                    x2: b.0,
                    y2: b.1,
                };
                let Some(mut path) = escape_path(p, &t, a, b) else {
                    continue;
                };
                // Stop at the first reachable existing centerline instead of laying a
                // second copy of copper all the way to the far via.
                'trim: for i in 1..path.len() - 1 {
                    for (u, &root) in p
                        .board
                        .traces
                        .iter()
                        .filter(|u| u.net_name.as_ref() == Some(n))
                        .zip(&roots.traces)
                    {
                        if u.layer != t.layer
                            || !vs.iter().any(|(v, r)| *r == root && (v.x, v.y) == b)
                        {
                            continue;
                        }
                        let [x, y] = ends(u);
                        let q = closest_point_on_segment(path[i], x, y);
                        if norm(sub(q, path[i])) > 0.12 {
                            continue;
                        }
                        let d = sub(path[i], path[i - 1]);
                        let e = sub(y, x);
                        let det = cross(d, e);
                        if det.abs() < 1e-8 {
                            continue;
                        }
                        let hit = step(path[i - 1], d, cross(sub(x, path[i - 1]), e) / det);
                        if norm(sub(hit, closest_point_on_segment(hit, x, y))) > 1e-6
                            || norm(sub(hit, path[i])) > 0.2
                        {
                            continue;
                        }
                        // A diagonal T creates a 45-degree copper wedge. Turn
                        // onto the normal before meeting the existing run.
                        if dot(d, e).abs() > 1e-7 {
                            let before = step(hit, d, -(t.width * 1.5 / norm(d)).min(0.5));
                            let foot = closest_point_on_segment(before, x, y);
                            if dot(sub(foot, before), e).abs() > 1e-6 {
                                continue;
                            }
                            path[i] = before;
                            path[i + 1] = foot;
                            path.truncate(i + 2);
                        } else {
                            path[i] = hit;
                            path.truncate(i + 1);
                        }
                        break 'trim;
                    }
                }
                let index = p.board.traces.len();
                p.board.traces.push(t);
                insert(
                    p,
                    Move {
                        index,
                        points: path,
                        gain: 0.,
                    },
                );
                if !super::clean(p, lib) {
                    p.board.traces.truncate(index);
                    continue;
                }
                changed = true;
                break 'nets;
            }
        }
        if !changed {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Project {
        let mut p = Project::default();
        for (i, (name, len)) in [("A", 50.), ("R", 20.), ("B", 90.)].into_iter().enumerate() {
            let y = 100. + 100. * i as f64;
            p.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: name.into(),
                layer: "front_copper".into(),
                net_name: Some(name.into()),
                x1: 100.,
                x2: 100. + len,
                y1: y,
                y2: y,
                width: 1.6,
            });
        }
        p
    }
    fn paths() -> Vec<Vec<Vec<String>>> {
        vec![vec![vec!["A".into(), "R".into()], vec!["B".into()]]]
    }
    #[test]
    fn series_path_only_adjusts_first_net() {
        let mut p = fixture();
        assert_eq!(tune_dense_groups(&mut p, &Lib::new(), &paths()).unwrap(), 2);
        assert!((net_total_length(&p, "A") - 70.).abs() < 1e-6);
        assert_eq!(net_total_length(&p, "R"), 20.);
        assert_eq!(net_total_length(&p, "B"), 90.);
        let ids: BTreeSet<_> = p.board.traces.iter().map(|t| &t.id).collect();
        assert_eq!(ids.len(), p.board.traces.len());
    }
    #[test]
    fn failed_group_rolls_back_entire_board() {
        let mut p = fixture();
        p.board.traces[0].x2 = 100.5;
        let before = serde_json::to_value(&p.board).unwrap();
        assert!(tune_dense_groups(&mut p, &Lib::new(), &paths()).is_err());
        let mut repeated = paths();
        repeated.push(paths().remove(0));
        assert!(tune_dense_groups(&mut p, &Lib::new(), &repeated).is_err());
        assert_eq!(before, serde_json::to_value(&p.board).unwrap());
    }
    #[test]
    fn neighbor_shove_uses_only_available_slack() {
        let mut p = fixture();
        p.board.traces[1].y1 = 104.;
        p.board.traces[1].y2 = 104.;
        let scene = Scene {
            pads: &[],
            outline: None,
            pairs: HashMap::new(),
        };
        assert!(shove_candidates(&scene, &p, "A", &BTreeMap::from([("R".into(), 20.)])).is_empty());
        let moves = shove_candidates(&scene, &p, "A", &BTreeMap::from([("R".into(), 24.)]));
        assert!(!moves.is_empty());
        for m in moves {
            assert_eq!(m.index, 1);
            assert!(m.gain <= 4.);
            assert!((polyline_len(&m.points) - 20. - m.gain).abs() < 1e-6);
        }
    }
}
