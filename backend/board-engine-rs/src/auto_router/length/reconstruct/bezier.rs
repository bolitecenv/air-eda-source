//! Synthesize a centreline from a routing corridor, not a sequence of fillets.
//! The guide supplies topology only. Fit cubic spans at several length scales,
//! then encode each span as tangent biarcs for the native copper model.
use super::*;
use std::collections::BTreeMap;
type Cubic = [P; 4];
fn unit(v: P) -> Option<P> {
    let l = norm(v);
    (l > 1e-9).then(|| step((0., 0.), v, 1. / l))
}
fn mid(a: P, b: P) -> P {
    step(a, sub(b, a), 0.5)
}
fn split([a, b, c, d]: Cubic) -> (Cubic, Cubic) {
    let e = mid(a, b);
    let f = mid(b, c);
    let g = mid(c, d);
    let h = mid(e, f);
    let i = mid(f, g);
    let m = mid(h, i);
    ([a, e, h, m], [m, i, g, d])
}
fn arc(t: &BoardTrace, a: P, b: P, tangent: P, at_end: bool) -> Option<BoardTrace> {
    let v = unit(sub(b, a))?;
    let half = cross(tangent, v).atan2(dot(tangent, v)) * if at_end { -1. } else { 1. };
    if half.abs() > 1.4 {
        return None;
    }
    Some(BoardTrace {
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        bulge: if half.abs() < 1e-10 {
            0.
        } else {
            (half / 2.).tan()
        },
        ..t.clone()
    })
}
// Equal tangent distances at the join give two arcs with a common tangent.
// Subdivide the cubic with de Casteljau when the approximation strays.
fn encode(t: &BoardTrace, q: Cubic, depth: u8, out: &mut Vec<BoardTrace>) -> Option<()> {
    let [a, b, c, d] = q;
    let u = unit(sub(b, a))?;
    let v = unit(sub(d, c))?;
    let chord = sub(d, a);
    let l = norm(chord);
    if l < 1e-6 {
        return None;
    }
    let dir = unit(chord)?;
    if dot(dir, u) > 0.
        && dot(dir, v) > 0.
        && cross(dir, u).abs() < 1e-9
        && cross(dir, v).abs() < 1e-9
    {
        out.push(arc(t, a, d, dir, false)?);
        return Some(());
    }
    let (left, right) = split(q);
    let proj = dot(chord, step(u, v, 1.));
    let den = proj + (proj * proj + 2. * (1. - dot(u, v)).max(0.) * l * l).sqrt();
    if den > 1e-8 {
        let join = step(mid(a, d), sub(u, v), 0.5 * l * l / den);
        if let (Some(one), Some(two)) = (arc(t, a, join, u, false), arc(t, join, d, v, true)) {
            let fit = |s: &BoardTrace, p: P| {
                let [x, y] = ends(s);
                if let Some([cx, cy]) = s.arc_center() {
                    (norm(sub(p, (cx, cy))) - norm(sub(x, (cx, cy)))).abs() <= 0.025
                } else {
                    norm(sub(p, closest_point_on_segment(p, x, y))) <= 0.025
                }
            };
            if fit(&one, split(left).0[3])
                && fit(&two, split(right).0[3])
                && (fit(&one, left[3]) || fit(&two, left[3]))
            {
                out.extend([one, two]);
                return Some(());
            }
        }
    }
    if depth == 0 {
        return None;
    }
    encode(t, left, depth - 1, out)?;
    encode(t, right, depth - 1, out)
}

// Uniform cubic B-spline with a free departure and prescribed arrival.
// Ghost controls preserve the exact terminal positions and entry tangent.
fn synthesize(
    t: &BoardTrace,
    guide: &[P],
    arrival: P,
    count: usize,
    departure: Option<P>,
) -> Option<Vec<BoardTrace>> {
    let mut distances = vec![0.];
    for w in guide.windows(2) {
        distances.push(distances.last()? + norm(sub(w[1], w[0])));
    }
    let h = *distances.last()? / count as f64;
    if h < 0.5 {
        return None;
    }
    let mut controls = vec![guide[0]];
    for i in 1..count {
        let s = i as f64 * h;
        let j = distances.partition_point(|&x| x < s);
        controls.push(step(
            guide[j - 1],
            unit(sub(guide[j], guide[j - 1]))?,
            s - distances[j - 1],
        ));
    }
    controls.push(*guide.last()?);
    let mut knots = Vec::new();
    knots.push((
        guide[0],
        departure
            .map(|v| step((0., 0.), v, h))
            .unwrap_or_else(|| sub(controls[1], controls[0])),
    ));
    for w in controls.windows(3) {
        let tangent = step((0., 0.), sub(w[2], w[0]), 0.5);
        let knot = step(w[1], sub(mid(w[0], w[2]), w[1]), 1. / 3.);
        knots.push((knot, tangent));
    }
    knots.push((*guide.last()?, step((0., 0.), arrival, h)));
    let mut out = Vec::new();
    for w in knots.windows(2) {
        let ((a, u), (b, v)) = (w[0], w[1]);
        let cubic = [a, step(a, u, 1. / 3.), step(b, v, -1. / 3.), b];
        encode(t, cubic, 6, &mut out)?;
    }
    Some(out)
}
fn reverse(t: &mut BoardTrace) {
    std::mem::swap(&mut t.x1, &mut t.x2);
    std::mem::swap(&mut t.y1, &mut t.y2);
    t.bulge = -t.bulge;
}
fn chain(ts: &[BoardTrace]) -> Option<Vec<BoardTrace>> {
    let mut adj = BTreeMap::new();
    for (i, t) in ts.iter().enumerate() {
        if t.layer != ts[0].layer || t.width != ts[0].width {
            return None;
        }
        for p in ends(t) {
            adj.entry(key(p)).or_insert_with(Vec::new).push(i);
        }
    }
    if adj.values().any(|edges| edges.len() > 2) {
        return None;
    }
    let mut pos = *adj.iter().find(|(_, v)| v.len() == 1)?.0;
    let mut seen = BTreeSet::new();
    let mut path = Vec::new();
    while let Some(&i) = adj.get(&pos)?.iter().find(|i| !seen.contains(*i)) {
        seen.insert(i);
        let mut t = ts[i].clone();
        if key(ends(&t)[0]) != pos {
            reverse(&mut t)
        }
        pos = key(ends(&t)[1]);
        path.push(t);
    }
    (path.len() == ts.len()).then_some(path)
}
fn length(ts: &[BoardTrace]) -> f64 {
    ts.iter().map(BoardTrace::length).sum()
}
fn points(ts: &[BoardTrace]) -> Vec<P> {
    let mut p = vec![ends(&ts[0])[0]];
    for s in ts {
        p.extend(s.chords().iter().map(|t| ends(t)[1]));
    }
    p
}
fn passes(ts: &[BoardTrace], clear: &impl Fn(P, P) -> bool) -> bool {
    ts.iter()
        .all(|t| t.chords().iter().all(|s| clear(ends(s)[0], ends(s)[1])))
}
// A pin field may require closely spaced control points only near a
// terminal. Refit the open portions independently with much longer cubics.
// Keep both boundary tangents fixed so neighbouring spans never kink.
fn relax(path: Vec<BoardTrace>, clear: &impl Fn(P, P) -> bool) -> Vec<BoardTrace> {
    if path.len() < 5
        || path
            .iter()
            .filter(|s| s.bulge == 0.)
            .map(BoardTrace::length)
            .sum::<f64>()
            < 5.
    {
        return path;
    }
    let tangent = |s: &BoardTrace, sign: f64| {
        let a = (s.y2 - s.y1).atan2(s.x2 - s.x1) + sign * s.sweep() / 2.;
        (a.cos(), a.sin())
    };
    let mut result = Vec::new();
    let mut j = path.len();
    while j > 0 {
        let last = &path[j - 1];
        let d = ends(last)[1];
        let v = tangent(last, 1.);
        let mut replacement = None;
        for i in (0..j.saturating_sub(2)).step_by((j / 14).max(1)) {
            let first = &path[i];
            let a = ends(first)[0];
            let u = tangent(first, -1.);
            let diff = sub(d, a);
            let len = norm(diff);
            if len < 6.
                || dot(diff, u) < 0.
                || dot(diff, v) < 0.
                || (cross(diff, v).abs() + cross(diff, u).abs()) < 0.01
            {
                continue;
            }
            let mut next = vec![];
            let cubic = [a, step(a, u, len / 3.), step(d, v, -len / 3.), d];
            if encode(first, cubic, 6, &mut next).is_some() && passes(&next, clear) {
                replacement = Some((i, next));
                break;
            }
        }
        if let Some((i, next)) = replacement {
            result.extend(next.into_iter().rev());
            j = i;
        } else {
            result.push(last.clone());
            j -= 1;
        }
    }
    result.reverse();
    let mut compact: Vec<BoardTrace> = Vec::new();
    for t in result {
        if let Some(last) = compact.last_mut() {
            if t.bulge == 0.
                && last.bulge == 0.
                && dot(tangent(last, 1.), tangent(&t, -1.)) > 1. - 1e-13
            {
                last.x2 = t.x2;
                last.y2 = t.y2;
                continue;
            }
        }
        compact.push(t)
    }
    compact
}
fn choices(
    ts: &[BoardTrace],
    arrival: P,
    launch: f64,
    clear: &impl Fn(P, P) -> bool,
) -> Vec<Vec<BoardTrace>> {
    let mut guide = points(ts);
    // A short straight departure clears the antipad of a via that passes
    // through the reference plane. Never curve inside the launch cutout.
    let mut prefix = None;
    let mut departure = None;
    if launch > 0. {
        if ts[0].bulge != 0. || ts[0].length() <= launch {
            return vec![ts.to_vec()];
        }
        let v = unit(sub(guide[1], guide[0])).unwrap();
        guide[0] = step(guide[0], v, launch);
        let mut stub = ts[0].clone();
        (stub.x2, stub.y2) = guide[0];
        prefix = Some(stub);
        departure = Some(v);
    }
    let mut variants = Vec::new();
    for count in [1, 2, 3, 4, 5, 6, 8, 10, 12, 16, 20, 24, 32, 40, 48, 64, 80] {
        if let Some(mut path) = synthesize(&ts[0], &guide, arrival, count, departure) {
            if passes(&path, clear) {
                path = relax(path, clear);
                if let Some(stub) = &prefix {
                    path.insert(0, stub.clone());
                }
                variants.push(path);
                if variants.len() == 5 {
                    break;
                }
            }
        }
    }
    variants.push(ts.to_vec());
    variants
}
fn route(project: &Project, pads: &[BoardPad], ts: &[BoardTrace]) -> Option<Vec<BoardTrace>> {
    let path = chain(ts)?;
    let tagged = |t: &BoardTrace| t.id.starts_with("lt-");
    let i = path.iter().position(tagged)?;
    let j = path.iter().rposition(tagged)?;
    if i == 0 || j + 1 == path.len() || !path[i..=j].iter().all(tagged) {
        return None;
    }
    let wave = &path[i..=j];
    let t = &wave[0];
    let start = ends(t)[0];
    let end = ends(wave.last()?)[1];
    let axis = unit(sub(end, start))?;
    let span = norm(sub(end, start));
    let arcs: Vec<_> = wave.iter().filter(|s| s.bulge != 0.).collect();
    if arcs.len() < 6 || arcs.len() % 2 != 0 || t.bulge != 0. || wave.last()?.bulge != 0. {
        return None;
    }
    let count = arcs.len() / 2 - 1;
    let radius = norm(sub(ends(arcs[0])[0], ends(arcs[0])[1])) / std::f64::consts::SQRT_2;
    if arcs.iter().any(|s| {
        (s.sweep().abs() - std::f64::consts::FRAC_PI_2).abs() > 1e-6
            || (norm(sub(ends(s)[0], ends(s)[1])) - radius * std::f64::consts::SQRT_2).abs() > 1e-6
    }) {
        return None;
    }
    let lead = (span - 2. * radius * (count + 1) as f64) / 2.;
    if lead < 0.001 || (lead - t.length()).abs() > 1e-5 {
        return None;
    }
    let side = arcs[0].bulge.signum();
    let normal = (-axis.1 * side, axis.0 * side);
    let guide = points(&path);
    let fixed = |p: P| key(p) == key(guide[0]) || key(p) == key(*guide.last().unwrap());
    let tapped = |p: P| {
        !fixed(p)
            && guide
                .windows(2)
                .any(|w| norm(sub(p, closest_point_on_segment(p, w[0], w[1]))) < t.width / 2.)
    };
    if project
        .board
        .vias
        .iter()
        .any(|v| v.net_name == t.net_name && v.connects_layer(&t.layer) && tapped((v.x, v.y)))
        || pads
            .iter()
            .any(|p| p.net == t.net_name && tapped((p.cx, p.cy)))
    {
        return None;
    }
    // The obstacle index expands the guide by 25 units. Use a coarser
    // query path to avoid re-scanning each tessellated arc for every land.
    let mut query = vec![guide[0]];
    for &pt in &guide[1..] {
        if norm(sub(pt, *query.last()?)) >= 6. {
            query.push(pt)
        }
    }
    query.push(*guide.last()?);
    let clear = clearance(project, t, &query, &[], pads, false);
    let launch = |pt: P| {
        let Some(pair) = project.board.diff_pair_constraints.iter().find(|q| {
            t.net_name.as_ref() == Some(&q.plus_net) || t.net_name.as_ref() == Some(&q.minus_net)
        }) else {
            return 0.;
        };
        let Some(layer) = pair.reference_layer.as_deref().map(reference_layer) else {
            return 0.;
        };
        let gap = project
            .board
            .zones
            .iter()
            .filter(|z| z.layer == layer)
            .map(|z| z.clearance)
            .fold(project.design_rules.min_clearance, f64::max);
        project
            .board
            .vias
            .iter()
            .filter(|v| {
                v.net_name == t.net_name && key(pt) == key((v.x, v.y)) && v.connects_layer(&layer)
            })
            .map(|v| v.diameter_on(&layer) / 2. + gap + t.width / 2. + 0.2)
            .fold(0., f64::max)
    };
    let a = choices(&path[..i], axis, launch(guide[0]), &clear);
    let mut back = path[j + 1..].to_vec();
    back.reverse();
    back.iter_mut().for_each(reverse);
    let b = choices(&back, (-axis.0, -axis.1), launch(*guide.last()?), &clear);
    let total = length(&path);
    for cost in 0..a.len() + b.len() - 2 {
        for (ia, first) in a.iter().enumerate().take(cost + 1) {
            let Some(last) = b.get(cost - ia) else {
                continue;
            };
            let extra = total - length(first) - length(last) - span;
            // If shortening the approaches would widen a lobe into its
            // neighbour, try extra folds without reducing the pitch.
            for count in count..=count + 3 {
                let lead = (span - 2. * radius * (count + 1) as f64) / 2.;
                if lead < 0.1 {
                    break;
                }
                let amp = (extra
                    + (2 * count + 2) as f64 * radius * (2. - std::f64::consts::FRAC_PI_2))
                    / (2 * count) as f64;
                if amp < 2. * radius || amp > MAX_AMPLITUDE {
                    continue;
                }
                let local = accordion(span, count, amp, radius, 0., lead);
                let world = |(x, y): P| step(step(start, axis, x), normal, y);
                let tuned: Vec<_> = local
                    .windows(2)
                    .zip(wave_bulges(&local))
                    .map(|(w, bulge)| {
                        let (x1, y1) = world(w[0]);
                        let (x2, y2) = world(w[1]);
                        BoardTrace {
                            x1,
                            y1,
                            x2,
                            y2,
                            bulge: side * bulge,
                            ..t.clone()
                        }
                    })
                    .collect();
                if !passes(&tuned, &clear) {
                    continue;
                }
                let mut candidate = first.clone();
                candidate.extend(tuned);
                candidate.extend(last.iter().rev().cloned().map(|mut s| {
                    reverse(&mut s);
                    s
                }));
                if (length(&candidate) - total).abs() < 1e-6
                    && smooth::slots_clear(project, &candidate)
                {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Generate both approaches and solve the meander amplitude for the original
/// copper length. Only unbranched, single-layer, semicircular tunes qualify.
pub fn route_bezier_lengths(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nets: &[String],
) -> usize {
    let pads = resolve_board_pads(p, lib);
    let mut ids: BTreeSet<_> = p
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(p.board.vias.iter().map(|v| v.id.clone()))
        .collect();
    let mut changed = vec![];
    let mut trial = p.clone();
    for n in nets {
        if changed.contains(n) {
            continue;
        }
        let on_net = |s: &BoardTrace| s.net_name.as_ref() == Some(n);
        let ts: Vec<_> = trial
            .board
            .traces
            .iter()
            .filter(|t| on_net(t))
            .cloned()
            .collect();
        if let Some(mut new) = route(&trial, &pads, &ts) {
            for t in &mut new {
                let prefix = if t.id.starts_with("lt-") {
                    "lt-bezier"
                } else {
                    "curve"
                };
                loop {
                    let id = format!("{prefix}-{}", LM_SEQ.fetch_add(1, Ordering::Relaxed));
                    if ids.insert(id.clone()) {
                        t.id = id;
                        break;
                    }
                }
            }
            trial.board.traces.retain(|t| !on_net(t));
            trial.board.traces.extend(new);
            changed.push(n.clone());
        }
    }
    if changed.is_empty() {
        return 0;
    }
    let baseline = connected(p, lib);
    let necks = smooth::necks(p, lib);
    commit_checked(p, lib, &baseline, &trial.board.traces, &changed, &|q| {
        smooth::necks(q, lib).is_subset(&necks)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trace(a: P, b: P) -> BoardTrace {
        BoardTrace {
            id: "lead".into(),
            layer: "in2_copper".into(),
            net_name: Some("DATA".into()),
            width: 0.8,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
            bulge: 0.,
        }
    }
    fn continuous(route: &[BoardTrace]) {
        for pair in route.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            assert!(norm(sub(ends(a)[1], ends(b)[0])) < 1e-7);
            let h = |t: &BoardTrace| (t.y2 - t.y1).atan2(t.x2 - t.x1);
            assert!((h(a) + a.sweep() / 2. - h(b) + b.sweep() / 2.).cos() > 1. - 1e-9);
        }
    }
    #[test]
    fn free_span_is_curved_throughout_with_exact_terminal_tangents() {
        let q = [(0., 0.), (30., 0.), (30., 40.), (60., 40.)];
        let mut out = vec![];
        encode(&trace(q[0], q[3]), q, 6, &mut out).unwrap();
        continuous(&out);
        assert!(out.iter().any(|t| t.bulge > 0.) && out.iter().any(|t| t.bulge < 0.));
        assert!(out.iter().all(|t| t.bulge != 0.));
        let first = out.first().unwrap();
        let last = out.last().unwrap();
        assert_eq!(ends(first)[0], q[0]);
        assert_eq!(ends(last)[1], q[3]);
        assert!(
            ((first.y2 - first.y1).atan2(first.x2 - first.x1) - first.sweep() / 2.).abs() < 1e-7
        );
        assert!(((last.y2 - last.y1).atan2(last.x2 - last.x1) + last.sweep() / 2.).abs() < 1e-7);
    }
    #[test]
    fn solves_wave_and_both_approaches_from_reversed_copper() {
        let mut p = Project::default();
        p.board.layer_count = 4;
        let pts = accordion(80., 4, 7., 3., 0., 25.);
        let mut ts = vec![trace((0., 0.), (20., 12.)), trace((20., 12.), (30., 12.))];
        for (i, (w, b)) in pts.windows(2).zip(wave_bulges(&pts)).enumerate() {
            let mut t = trace(step(w[0], (30., 12.), 1.), step(w[1], (30., 12.), 1.));
            t.id = format!("lt-{i}");
            t.bulge = b;
            if i % 2 == 1 {
                reverse(&mut t);
            }
            ts.push(t);
        }
        ts.extend([
            trace((110., 12.), (120., 12.)),
            trace((120., 12.), (140., 25.)),
        ]);
        ts.reverse();
        let next = route(&p, &[], &ts).unwrap();
        continuous(&next);
        assert!((length(&next) - length(&ts)).abs() < 1e-7);
        assert_eq!(ends(&next[0])[0], (0., 0.));
        assert_eq!(ends(next.last().unwrap())[1], (140., 25.));
        assert!(next.first().unwrap().bulge != 0. && next.last().unwrap().bulge != 0.);
        ts.push(trace((20., 12.), (20., 25.)));
        assert!(route(&p, &[], &ts).is_none());
    }
    #[test]
    fn obstacle_blocks_whole_span_without_moving_endpoints() {
        let path = [trace((0., 0.), (0., 30.)), trace((0., 30.), (50., 30.))];
        let clear = |a: P, b: P| distance(a, b, (18., 0.), (18., 20.)) > 1.;
        let paths = choices(&path, (1., 0.), 0., &clear);
        assert!(paths.len() > 1);
        for variant in paths {
            assert!(passes(&variant, &clear));
        }
    }
}
