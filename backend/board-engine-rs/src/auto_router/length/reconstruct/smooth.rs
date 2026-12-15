//! Repair residual straight-to-straight corners within already tuned chains.
//! Keep existing curves intact. Recover the fillet loss with a tangent lobe
//! on a free run of the same electrical section.
use super::*;
use std::collections::BTreeMap;

fn piece(t: &BoardTrace, a: P, b: P, sweep: f64) -> BoardTrace {
    BoardTrace {
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        bulge: (sweep / 4.).tan(),
        ..t.clone()
    }
}
fn tagged(t: &BoardTrace) -> bool {
    t.id.starts_with("lm-") || t.id.starts_with("lt-")
}
fn unit(v: P) -> P {
    step((0., 0.), v, 1. / norm(v))
}
fn set_end(t: &mut BoardTrace, i: usize, p: P) {
    if i == 0 {
        (t.x1, t.y1) = p
    } else {
        (t.x2, t.y2) = p
    }
}
// Sweep a, -2a, a. Total length / chord = a / sin(a).
fn lobe(t: &BoardTrace, span: f64, offset: f64, extra: f64, side: f64) -> Option<Vec<BoardTrace>> {
    if extra <= 0. || span <= 0. || extra > span * (std::f64::consts::FRAC_PI_2 - 1.) {
        return None;
    }
    let mut lo = 0.;
    let mut hi = std::f64::consts::FRAC_PI_2;
    for _ in 0..48 {
        let a = (lo + hi) * 0.5;
        if a * span < (span + extra) * a.sin() {
            lo = a
        } else {
            hi = a
        }
    }
    let r = span / (4. * hi.sin());
    let h = side * r * (1. - hi.cos());
    if (hi > std::f64::consts::FRAC_PI_3 && r < 1.65)
        || r <= t.width / 2.
        || h.abs() > MAX_AMPLITUDE / 2.
    {
        return None;
    }
    let [p, q] = ends(t);
    let u = unit(sub(q, p));
    let v = (-u.1, u.0);
    let a = step(p, u, offset);
    let b = step(step(a, u, span / 4.), v, h);
    let c = step(b, u, span / 2.);
    let tail = norm(sub(q, p)) - span - offset;
    let d = if tail < 1e-7 { q } else { step(a, u, span) };
    let angle = side * hi;
    let mut parts = vec![];
    if offset > 1e-7 {
        parts.push(piece(t, p, a, 0.));
    }
    parts.extend([
        piece(t, a, b, angle),
        piece(t, b, c, -2. * angle),
        piece(t, c, d, angle),
    ]);
    if tail > 1e-7 {
        parts.push(piece(t, d, q, 0.));
    }
    Some(parts)
}

fn repeat(
    t: &BoardTrace,
    span: f64,
    offset: f64,
    extra: f64,
    side: f64,
    count: usize,
) -> Option<Vec<BoardTrace>> {
    if count == 1 {
        return lobe(t, span, offset, extra, side);
    }
    let [a, b] = ends(t);
    let u = unit(sub(b, a));
    let length = span / count as f64;
    if length < 2.8 {
        return None;
    }
    let mut out = vec![];
    let mut start = step(a, u, offset);
    if offset > 1e-7 {
        out.push(piece(t, a, start, 0.))
    }
    for i in 1..=count {
        let end = if i == count && t.length() - span - offset < 1e-7 {
            b
        } else {
            step(a, u, offset + length * i as f64)
        };
        let segment = piece(t, start, end, 0.);
        out.extend(lobe(&segment, length, 0., extra / count as f64, side)?);
        start = end;
    }
    if start != b {
        out.push(piece(t, start, b, 0.))
    }
    Some(out)
}

// Absorb a short lead into the adjacent fillet as a two-radius transition.
// Solving for the intersection of chord directions keeps both tangents exact.
fn blend(
    project: &Project,
    pads: &[BoardPad],
    ts: &mut Vec<BoardTrace>,
    arcs: &mut Vec<BoardTrace>,
    amount: f64,
) {
    let mut transitions = vec![];
    for t in ts.iter_mut() {
        if t.bulge != 0. || t.length() >= 3. || t.length() < 1e-6 {
            continue;
        }
        'both: for e in 0..2 {
            let p = ends(t)[1 - e];
            let q = ends(t)[e];
            let dir = unit(sub(q, p));
            for arc in arcs
                .iter_mut()
                .filter(|s| s.layer == t.layer && s.width == t.width)
            {
                let Some(k) = ends(arc).iter().position(|a| key(*a) == key(q)) else {
                    continue;
                };
                let end = ends(arc)[1 - k];
                let turn = if k == 0 { arc.sweep() } else { -arc.sweep() };
                let heading = dir.1.atan2(dir.0);
                let chord = sub(end, q);
                if (cross(dir, chord).atan2(dot(dir, chord)) - turn / 2.).abs() > 1e-6 {
                    continue;
                }
                let clear = clearance(project, t, &[p, q, end], &[], pads, false);
                for amount in [amount, amount * 0.25, amount * 0.0625] {
                    let a = amount * turn.signum();
                    let angle = heading + a / 2.;
                    let first = (angle.cos(), angle.sin());
                    let last = ((angle + turn / 2.).cos(), (angle + turn / 2.).sin());
                    let len = cross(sub(end, p), last) / cross(first, last);
                    let mid = step(p, first, len);
                    if len <= 0. || dot(sub(end, mid), last) < 0.70 * norm(chord) {
                        continue;
                    }
                    let lead = piece(t, p, mid, a);
                    let bend = piece(arc, mid, end, turn - a);
                    if [&lead, &bend]
                        .iter()
                        .flat_map(|s| s.chords())
                        .all(|c| clear(ends(&c)[0], ends(&c)[1]))
                    {
                        *arc = bend;
                        transitions.push(lead);
                        t.x2 = t.x1;
                        t.y2 = t.y1;
                        break 'both;
                    }
                }
            }
        }
    }
    ts.retain(|t| t.length() > 1e-7);
    arcs.extend(transitions);
}

fn repair_net(
    project: &Project,
    pads: &[BoardPad],
    mut ts: Vec<BoardTrace>,
    cap: f64,
    amount: f64,
    max_span: f64,
) -> Option<Vec<BoardTrace>> {
    let pins: BTreeSet<_> = pads
        .iter()
        .map(|p| key((p.cx, p.cy)))
        .chain(project.board.vias.iter().map(|v| key((v.x, v.y))))
        .collect();
    let mut joints = BTreeMap::new();
    for (i, t) in ts.iter().enumerate() {
        for (e, p) in ends(t).into_iter().enumerate() {
            joints
                .entry((t.layer.clone(), key(p)))
                .or_insert_with(Vec::new)
                .push((i, e));
        }
    }
    let original: f64 = ts.iter().map(BoardTrace::length).sum();
    let mut new_parts = vec![];
    let mut available = vec![[0.94; 2]; ts.len()];
    for pair in joints.values() {
        if let &[(i, m), (j, n)] = pair.as_slice() {
            if ts[i].bulge == 0. && ts[j].bulge == 0. {
                available[i][1 - m] = 0.49;
                available[j][1 - n] = 0.49;
            }
        }
    }
    for ((layer, pt), pair) in joints {
        let &[(i, m), (j, n)] = pair.as_slice() else {
            continue;
        };
        if i == j || pins.contains(&pt) || !layer.ends_with("_copper") {
            continue;
        }
        let (s, t) = (&ts[i], &ts[j]);
        if (!tagged(s) && !tagged(t))
            || (!tagged(s) && s.length() < 3. && pins.contains(&key(ends(s)[1 - m])))
            || (!tagged(t) && t.length() < 3. && pins.contains(&key(ends(t)[1 - n])))
            || s.bulge != 0.
            || t.bulge != 0.
            || s.width != t.width
        {
            continue;
        }
        let p = ends(s)[m];
        let u = sub(p, ends(s)[1 - m]);
        let v = sub(ends(t)[1 - n], p);
        let turn = cross(u, v).atan2(dot(u, v));
        if !(0.03..=1.571).contains(&turn.abs()) {
            continue;
        }
        let k = (turn.abs() / 2.).tan();
        let budget = |d: f64, fraction: f64| {
            let mut trim = d * fraction;
            if d > 3.22 {
                trim = trim.min(d - 3.00001);
            }
            if turn.abs() > 1.5 {
                trim = trim.min(((d - 0.95) * fraction).max(0.4));
            }
            trim
        };
        let limit =
            (budget(norm(u), available[i][m]).min(budget(norm(v), available[j][n])) / k).min(cap);
        available[i][1 - m] = 0.94;
        available[j][1 - n] = 0.94;
        let clear = clearance(
            project,
            s,
            &[ends(s)[1 - m], p, ends(t)[1 - n]],
            &[],
            pads,
            false,
        );
        for rad in [limit, 0.4, 0.32, 0.25, 0.20]
            .into_iter()
            .filter(|r| *r <= limit)
        {
            let r = rad;
            if r < 0.18 {
                break;
            }
            let a = step(p, unit(u), -r * k);
            let b = step(p, unit(v), r * k);
            let arc = piece(s, a, b, turn);
            if !arc.chords().iter().all(|c| clear(ends(c)[0], ends(c)[1])) {
                continue;
            }
            new_parts.push(arc);
            set_end(&mut ts[i], m, a);
            set_end(&mut ts[j], n, b);
            break;
        }
    }
    if new_parts.is_empty() {
        return None;
    }
    if amount > 0. {
        blend(project, pads, &mut ts, &mut new_parts, amount);
    }
    let deficit = original
        - ts.iter()
            .chain(&new_parts)
            .map(BoardTrace::length)
            .sum::<f64>();
    let mut runs: Vec<_> = ts
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            t.layer.ends_with("_copper")
                && t.bulge == 0.
                && t.length() > 2.
                && !t.id.starts_with("stitch-")
        })
        .map(|(i, t)| (i, t.length()))
        .collect();
    runs.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (i, len) in runs {
        let t = &ts[i];
        let clear = clearance(project, t, &ends(t), &[], pads, false);
        let near: Vec<_> = ts
            .iter()
            .chain(&new_parts)
            .filter(|s| {
                s.id != t.id
                    && s.layer == t.layer
                    && !ends(s)
                        .iter()
                        .any(|a| ends(t).iter().any(|b| key(*a) == key(*b)))
            })
            .flat_map(BoardTrace::chords)
            .collect();
        for count in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14] {
            for span in [
                len, 46., 42., 40., 38., 36., 34., 32., 30., 28., 26., 20., 16., 13., 11., 9., 8.,
                7., 6., 5., 4., 3.,
            ] {
                if span > len || span > max_span {
                    continue;
                }
                for offset in [0.5, 0., 1., 0.25, 0.75, 0.125, 0.875, 0.375, 0.625] {
                    // Try the opposite side of the run on compact retries.
                    let first = if max_span.is_finite() { -1. } else { 1. };
                    for side in [first, -first] {
                        let Some(wave) =
                            repeat(t, span, (len - span) * offset, deficit, side, count)
                        else {
                            continue;
                        };

                        if wave.iter().any(|s| s.bulge == 0. && s.length() < 3.) {
                            continue;
                        }
                        if wave
                            .iter()
                            .filter(|s| s.bulge != 0.)
                            .flat_map(BoardTrace::chords)
                            .all(|c| {
                                let [a, b] = ends(&c);
                                clear(a, b)
                                    && near.iter().all(|s| {
                                        distance(a, b, ends(s)[0], ends(s)[1])
                                            >= (s.width + t.width) / 2.
                                                + project.design_rules.min_clearance
                                    })
                            })
                        {
                            ts.swap_remove(i);
                            ts.extend(wave);
                            ts.extend(new_parts);
                            if (original - ts.iter().map(BoardTrace::length).sum::<f64>()).abs()
                                < 1e-6
                            {
                                return Some(ts);
                            }
                            return None;
                        }
                    }
                    if span == len {
                        break;
                    }
                }
            }
        }
    }

    None
}

// Check same-net slots on the actual stroked arcs, not their endpoint chords.
// Include local via lands and plane fills. The final gate still checks the entire board.
pub(super) fn slots_clear(project: &Project, ts: &[BoardTrace]) -> bool {
    let mut local = Project::default();
    local.board.layer_count = project.board.layer_count;
    local.design_rules = project.design_rules.clone();
    local.board.traces = ts.to_vec();
    local.board.vias = project
        .board
        .vias
        .iter()
        .filter(|v| v.net_name == ts[0].net_name)
        .cloned()
        .collect();
    local.board.zones = project
        .board
        .zones
        .iter()
        .filter(|z| Some(&z.net_name) == ts[0].net_name.as_ref())
        .cloned()
        .collect();
    local.board.outline = project.board.outline.clone();
    for (i, s) in local.board.traces.iter_mut().enumerate() {
        s.id = format!("local-{i}");
    }
    crate::common::assembly_dfm::geometry::geometry_issues(&local, &Lib::new(), &[])
        .iter()
        .all(|issue| issue.code != "DFM_TRACE_SPACING" && issue.code != "DFM_ACUTE_CORNER")
}

// Compare physical anchor partitions, not just the total count. A new
// pinch on one plane must not be masked by a repair elsewhere.
pub(super) fn necks(p: &Project, lib: &Lib) -> BTreeSet<String> {
    use crate::common::{
        footprint::collect_part_pad_flashes,
        pour_geometry::{resolved_copper_regions, with_board_copper},
        pour_neck,
    };
    if p.board.zones.is_empty() {
        return BTreeSet::new();
    }
    let pads = collect_part_pad_flashes(p, lib);
    let linear = p.linear_copper();
    let pours = resolved_copper_regions(&linear, lib);
    let copper = with_board_copper(&linear, &pads, &pours);
    pour_neck::issues(&linear, &pads, &pours, &copper)
        .into_iter()
        .map(|issue| serde_json::to_string(&issue).expect("serializable pour issue"))
        .collect()
}

pub(super) fn smooth(p: &mut Project, lib: &Lib, nets: &[String]) -> usize {
    smooth_pass(p, lib, nets, f64::INFINITY)
}

fn smooth_pass(p: &mut Project, lib: &Lib, nets: &[String], max_span: f64) -> usize {
    let pads = resolve_board_pads(p, lib);
    let mut ids: BTreeSet<_> = p
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(p.board.vias.iter().map(|v| v.id.clone()))
        .collect();
    let mut q = p.clone();
    let mut changed = vec![];
    let mut visited = BTreeSet::new();
    for n in nets {
        if !visited.insert(n) {
            continue;
        }
        let on_net = |s: &BoardTrace| s.net_name.as_ref() == Some(n);
        let ts: Vec<_> = q
            .board
            .traces
            .iter()
            .filter(|t| on_net(t))
            .cloned()
            .collect();
        if !ts.iter().any(tagged) {
            continue;
        }
        let mut best = None;
        for (cap, angle) in [(0.4, 0.025), (0.5, 0.10), (0.4, 0.), (0.3, 0.), (0.2, 0.)] {
            let Some(candidate) = repair_net(&q, &pads, ts.clone(), cap, angle, max_span) else {
                continue;
            };
            if slots_clear(&q, &candidate) {
                best = Some(candidate);
                break;
            }
        }
        if let Some(mut replacement) = best {
            let mut seen = BTreeSet::new();
            for t in &mut replacement {
                if seen.insert(t.id.clone()) {
                    continue;
                }
                loop {
                    let id = format!("lm-smooth-{}", LM_SEQ.fetch_add(1, Ordering::Relaxed));
                    if ids.insert(id.clone()) {
                        t.id = id;
                        break;
                    }
                }
            }
            changed.push(n.clone());
            q.board.traces.retain(|t| !on_net(t));
            q.board.traces.extend(replacement);
        }
    }
    if changed.is_empty() {
        return 0;
    }
    let baseline = connected(p, lib);
    let original_necks = necks(p, lib);
    let accepted = commit_checked(p, lib, &baseline, &q.board.traces, &changed, &|trial| {
        necks(trial, lib).is_subset(&original_necks)
    });
    if accepted == changed.len() || max_span.is_finite() {
        return accepted;
    }
    // A large excursion can sever a narrow ground connection. Revisit only
    // the rejected nets with a compact (at most 3 mm) compensation window.
    let rejected: Vec<_> = changed
        .into_iter()
        .filter(|net| {
            let on_net = |t: &&BoardTrace| t.net_name.as_ref() == Some(net);
            let geometry = |t: &BoardTrace| (ends(t), t.bulge);
            !p.board.traces.iter().filter(on_net).map(geometry).eq(q
                .board
                .traces
                .iter()
                .filter(on_net)
                .map(geometry))
        })
        .collect();
    accepted + smooth_pass(p, lib, &rejected, 30.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(id: &str, a: P, b: P) -> BoardTrace {
        BoardTrace {
            id: id.into(),
            layer: "front_copper".into(),
            net_name: Some("CLK".into()),
            width: 0.8,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
            bulge: 0.,
        }
    }
    #[test]
    fn distributed_lobes_preserve_length_and_join_tangentially() {
        for side in [-1., 1.] {
            let t = trace("lm-1", (30., 40.), (0., 0.));
            let parts = repeat(&t, 32., 6., 1.2, side, 4).unwrap();
            assert!((parts.iter().map(BoardTrace::length).sum::<f64>() - 51.2).abs() < 1e-8);
            assert_eq!(ends(&parts[0])[0], ends(&t)[0]);
            assert_eq!(ends(parts.last().unwrap())[1], ends(&t)[1]);
            for w in parts.windows(2) {
                assert_eq!(ends(&w[0])[1], ends(&w[1])[0]);
                let angle = |s: &BoardTrace| (s.y2 - s.y1).atan2(s.x2 - s.x1);
                assert!(
                    (angle(&w[0]) + w[0].sweep() / 2. - angle(&w[1]) + w[1].sweep() / 2.).cos()
                        > 1. - 1e-10
                );
            }
        }
    }
    #[test]
    fn mixed_chain_keeps_existing_arc_and_fixed_ends() {
        let mut p = Project::default();
        let mut existing = trace("lm-arc-0", (0., 0.), (4., 4.));
        existing.bulge = -(std::f64::consts::PI / 8.).tan();
        let ts = vec![
            existing.clone(),
            trace("lm-arc-1", (4., 4.), (64., 4.)),
            trace("lm-arc-2", (64., 4.), (64., 24.)),
        ];
        p.board.traces = ts.clone();
        let next = repair_net(&p, &[], ts.clone(), 0.4, 0.025, f64::INFINITY).unwrap();
        assert!(next.iter().any(|t| t.id == existing.id
            && t.bulge == existing.bulge
            && ends(t) == ends(&existing)));
        assert!(!next.iter().any(|t| ends(t).contains(&(64., 4.))));
        assert!(next.iter().any(|t| ends(t).contains(&(64., 24.))));
        assert!(
            (next.iter().map(BoardTrace::length).sum::<f64>()
                - ts.iter().map(BoardTrace::length).sum::<f64>())
            .abs()
                < 1e-7
        );
        let mut branch = ts;
        branch.push(trace("branch", (64., 4.), (80., 4.)));
        assert!(repair_net(&p, &[], branch, 0.4, 0.025, f64::INFINITY).is_none());
    }
}
