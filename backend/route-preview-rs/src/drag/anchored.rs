//! Drag a straight span between fixed copper contacts. The original approach
//! is retained at each tap, so branches and every layer of a via stay put.
use super::*;
type P = (f64, f64);
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn step(a: P, u: P, d: f64) -> P {
    (a.0 + u.0 * d, a.1 + u.1 * d)
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn start(t: &BoardTrace) -> P {
    (t.x1, t.y1)
}
fn end(t: &BoardTrace) -> P {
    (t.x2, t.y2)
}
fn dir(t: &BoardTrace) -> P {
    let d = sub(end(t), start(t));
    (d.0 / t.length(), d.1 / t.length())
}

fn clear(t: &BoardTrace, obs: &[(crate::CopperShape, f64)], p: &Project) -> bool {
    t.chords().iter().all(|s| {
        keepouts_clear_segment(obs, start(s), end(s))
            && outline_clear_segment(
                p.board.outline.as_ref(),
                s.width / 2. + p.design_rules.min_edge_clearance,
                start(s),
                end(s),
            )
    })
}

// Take up extra length by shortening two opposite straight legs equally.
// Their intervening bends translate rigidly, with both tangent directions intact.
fn take_up(
    p: &Project,
    chain: &[BoardTrace],
    reversed: &BTreeSet<String>,
    (pick, amount): (&BoardTrace, f64),
    same: &[&BoardTrace],
    terms: &TerminalCopper,
    obs: &[(crate::CopperShape, f64)],
) -> Option<Vec<BoardTrace>> {
    for i in 0..chain.len() {
        let a = &chain[i];
        if a.bulge != 0. || a.length() <= amount / 2. + a.width {
            continue;
        }
        let u = dir(a);
        for j in i + 1..chain.len() {
            let b = &chain[j];
            if b.bulge != 0.
                || b.length() <= amount / 2. + b.width
                || dot(u, dir(b)) > -0.999999999
                || cross(u, dir(b)).abs() > 1e-9
            {
                continue;
            }
            let run = &chain[i..=j];
            if run.iter().any(|t| t.id == pick.id) {
                continue;
            }
            let mut moved = run.to_vec();
            for (k, t) in moved.iter_mut().enumerate() {
                if k > 0 {
                    (t.x1, t.y1) = step(start(t), u, -amount / 2.);
                }
                if k < j - i {
                    (t.x2, t.y2) = step(end(t), u, -amount / 2.);
                }
                if reversed.contains(&t.id) {
                    arc::reverse(t);
                }
            }
            if moved.iter().all(|t| clear(t, obs, p))
                && arc::safe_contacts(run, &moved, same, terms, p.design_rules.min_clearance)
            {
                return Some(moved);
            }
        }
    }
    None
}

pub(super) fn drag(
    p: &Project,
    pads: &[BoardPad],
    pick: &BoardTrace,
    grab: P,
    delta: P,
) -> Option<Result<Candidate, String>> {
    let net = pick.net_name.as_deref()?;
    let terms = TerminalCopper::new(p, pads, net, &pick.layer);
    let same: Vec<_> = p
        .board
        .traces
        .iter()
        .filter(|t| t.net_name == pick.net_name && t.layer == pick.layer)
        .collect();
    let origin = start(pick);
    let u = dir(pick);
    let n = (-u.1, u.0);
    let len = pick.length();
    let at = dot(sub(grab, origin), u).clamp(0., len);
    let mut stops = vec![0., len];
    let mut ends = [0, 0];
    for other in same.iter().filter(|t| t.id != pick.id) {
        for q in [start(other), end(other)] {
            let d = sub(q, origin);
            if cross(u, d).abs() > (pick.width + other.width) / 2. + 1e-6 {
                continue;
            }
            let x = dot(u, d);
            if x.abs() < 1e-6 && cross(u, d).abs() < 1e-6 {
                ends[0] += 1
            } else if (x - len).abs() < 1e-6 && cross(u, d).abs() < 1e-6 {
                ends[1] += 1
            } else if x > 1e-6 && x < len - 1e-6 {
                stops.push(x)
            }
        }
        // Include crossing tracks even if the database has no explicit tee.
        for s in other.chords() {
            let v = sub(end(&s), start(&s));
            let den = cross(u, v);
            if den.abs() < 1e-9 {
                continue;
            }
            let w = sub(start(&s), origin);
            let (x, y) = (cross(w, v) / den, cross(w, u) / den);
            if x > 1e-6 && x < len - 1e-6 && y > 0. && y < 1. {
                stops.push(x)
            }
        }
    }
    let mut via = false;
    for v in &terms.vias {
        if point_segment_distance(v.x, v.y, pick)
            <= (v.diameter_on(&pick.layer) + pick.width) / 2. + 1e-6
        {
            stops.push(dot(sub((v.x, v.y), origin), u).clamp(0., len));
            via = true;
        }
    }
    let mut pad_margins = Vec::new();
    // Preserve the approach through same-net lands as well as explicit
    // junctions. Project the full land, including clearance, onto the run.
    for pad in &terms.pads {
        let [l, t, r, b] = pad.bounds();
        let half = pick.width / 2.;
        if crate::geometry::segment_rect_distance(
            origin,
            end(pick),
            pad.cx,
            pad.cy,
            (r - l) / 2.,
            (b - t) / 2.,
        ) > half + 1e-6
        {
            continue;
        }
        let x = dot(sub((pad.cx, pad.cy), origin), u);
        let margin = ((r - l) * u.0.abs() + (b - t) * u.1.abs()) / 2.
            + half
            + p.design_rules.pad_track_clearance(pad.plated);
        // Offset endpoints can lie inside a land without landing on its centre.
        let on_land = |(px, py): P| l <= px && px <= r && t <= py && py <= b;
        if !on_land(origin) && !on_land(end(pick)) && x > 1e-6 && x < len - 1e-6 {
            stops.push(x);
        }
        if margin > SHORT_SEGMENT {
            let extra = margin - SHORT_SEGMENT;
            pad_margins.push((x - extra).clamp(0., len));
            pad_margins.push((x + extra).clamp(0., len));
        }
    }
    // A pad margin alone must not intercept the ordinary pad-exit solver.
    if stops.len() == 2 && !via && ends.iter().all(|&d| d < 2) {
        return None;
    }
    stops.extend(pad_margins);
    stops.sort_by(f64::total_cmp);
    stops.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let interior = stops.len() > 2;
    if !interior && !via && ends.iter().all(|&d| d < 2) {
        return None;
    }
    let (lo, hi) = stops
        .windows(2)
        .find(|w| w[0] <= at && at <= w[1])
        .map(|w| (w[0], w[1]))?;
    let reserve = SHORT_SEGMENT.max(2. * pick.width);
    let margin = (at - lo).min(hi - at) - reserve;
    let shift = dot(delta, n);
    if margin < 1e-5 || shift.abs() < 1e-6 {
        return interior.then(|| Err("drag the free span away from its fixed contact".into()));
    }
    let (chain, reversed) = arc::chain(pick, &same, &terms);
    let tuned = p.board.traces.iter().any(|t| {
        t.net_name == pick.net_name
            && (t.bulge != 0. || t.id.starts_with("lm-") || t.id.starts_with("lt-"))
    }) || p
        .board
        .diff_pair_constraints
        .iter()
        .any(|q| q.plus_net == net || q.minus_net == net);
    let mut cache = KeepoutCache::default();
    let obs = cache.get_or_collect(p, pads, net, &pick.layer, pick.width);
    let mut ids: Vec<_> = Vec::new();
    let mut occupied: BTreeSet<_> = p
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(p.board.vias.iter().map(|v| v.id.clone()))
        .collect();
    for j in 1.. {
        let id = format!("drag-span-{j}");
        if occupied.insert(id.clone()) {
            ids.push(id)
        }
        if ids.len() == 4 {
            break;
        }
    }
    for power in 0..7 {
        let d = shift.clamp(-margin, margin) * 0.5f64.powi(power);
        let reach = (d.abs() + reserve).min((hi - lo) / 2.);
        let a = lo + reserve;
        let b = hi - reserve;
        if b - a - 2. * d.abs() < pick.width {
            continue;
        }
        let points = [
            origin,
            step(origin, u, a),
            step(step(origin, u, lo + reach), n, d),
            step(step(origin, u, hi - reach), n, d),
            step(origin, u, b),
            end(pick),
        ];
        let mut names = ids.iter();
        let mut parts: Vec<_> = points
            .windows(2)
            .enumerate()
            .map(|(i, w)| BoardTrace {
                id: if i == 2 {
                    pick.id.clone()
                } else {
                    names.next().unwrap().clone()
                },
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
                ..pick.clone()
            })
            .collect();
        if !parts.iter().all(|t| clear(t, obs, p)) {
            continue;
        }
        let extra = parts.iter().map(BoardTrace::length).sum::<f64>() - len;
        if tuned {
            let Some(comp) = take_up(p, &chain, &reversed, (pick, extra), &same, &terms, obs) else {
                continue;
            };
            parts.extend(comp);
        }
        // Keep terminal and same-net contacts, without introducing shortcuts.
        if terms.pads.iter().any(|pad| {
            let [l, t, r, b] = pad.bounds();
            let gap = |s: &BoardTrace| {
                crate::geometry::segment_rect_distance(
                    start(s),
                    end(s),
                    pad.cx,
                    pad.cy,
                    (r - l) / 2.,
                    (b - t) / 2.,
                ) - pick.width / 2.
            };
            let before = gap(pick);
            let after = parts[..5].iter().map(gap).fold(f64::INFINITY, f64::min);
            (before <= 1e-6) != (after <= 1e-6)
                || after + 1e-6 < before.min(p.design_rules.pad_track_clearance(pad.plated))
        }) {
            continue;
        }
        if terms.vias.iter().any(|v| {
            let r = (v.diameter_on(&pick.layer) + pick.width) / 2. + 1e-6;
            (point_segment_distance(v.x, v.y, pick) <= r)
                != parts[..5]
                    .iter()
                    .any(|t| point_segment_distance(v.x, v.y, t) <= r)
        }) {
            continue;
        }
        if same.iter().filter(|t| t.id != pick.id).any(|t| {
            let now = parts[5..].iter().find(|q| q.id == t.id).unwrap_or(t);
            let r = (pick.width + t.width) / 2.;
            let prior = arc::distance(t, pick);
            let after = parts[..5]
                .iter()
                .map(|s| arc::distance(now, s))
                .fold(f64::INFINITY, f64::min);
            after + 1e-6 < prior.min(r + p.design_rules.min_clearance)
                || (prior <= r + 1e-6 && after > r + 1e-6)
        }) {
            continue;
        }
        let removed_trace_ids: Vec<_> = std::iter::once(pick.id.clone())
            .chain(parts[5..].iter().map(|t| t.id.clone()))
            .collect();
        let operations = removed_trace_ids
            .iter()
            .map(|id| ChangeSetOperation::RemoveTrace {
                trace_id: id.clone(),
            })
            .chain(
                parts
                    .iter()
                    .cloned()
                    .map(|trace| ChangeSetOperation::AddTrace { trace }),
            )
            .collect();
        return Some(Ok(Candidate {
            anchored: true,
            traces: parts,
            removed_trace_ids,
            operations,
            quick_legs: 0,
        }));
    }
    Some(Err(
        "no clear displacement between fixed branch or via contacts".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trace(id: &str, a: P, b: P) -> BoardTrace {
        BoardTrace {
            id: id.into(),
            net_name: Some("A".into()),
            layer: "front_copper".into(),
            width: 1.,
            bulge: 0.,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
        }
    }
    fn board() -> Project {
        Project {
            design_rules: Default::default(),
            board: Board {
                traces: vec![
                    trace("main", (0., 0.), (120., 0.)),
                    trace("tee", (40., 0.), (40., -20.)),
                ],
                vias: vec![BoardVia {
                    id: "v".into(),
                    net_name: Some("A".into()),
                    x: 80.,
                    y: 0.,
                    diameter: 4.,
                    drill: 2.,
                    stack: None,
                }],
                zones: vec![],
                layer_count: 4,
                diff_pair_constraints: vec![],
                outline: None,
            },
        }
    }
    fn move_at(p: &Project, x: f64) -> Result<Candidate, String> {
        let t = &p.board.traces[0];
        compute(
            p,
            &[],
            &DragRouteRequest {
                traces: vec![t.clone()],
                picked_id: t.id.clone(),
                grab_x: x,
                grab_y: 0.,
                cursor_x: x,
                cursor_y: 6.,
                drag_endpoint: None,
            },
            None,
        )
    }
    #[test]
    fn only_grabbed_span_moves_between_tee_and_multilayer_via() {
        let mut p = board();
        let mut back = trace("other", (80., 0.), (80., 50.));
        back.layer = "back_copper".into();
        p.board.traces.push(back);
        for x in [20., 60., 100.] {
            let c = move_at(&p, x).unwrap();
            assert!(c.anchored);
            assert_eq!(c.removed_trace_ids, ["main"]);
            assert!(c.traces.windows(2).all(|w| end(&w[0]) == start(&w[1])));
            for at in [0., 40., 80., 120.] {
                assert!(c
                    .traces
                    .iter()
                    .any(|t| point_segment_distance(at, 0., t) < 1e-8));
            }
            assert!(c
                .traces
                .iter()
                .any(|t| point_segment_distance(x, 6., t) < 1e-8));
            assert_eq!(
                c.traces
                    .iter()
                    .map(|t| &t.id)
                    .collect::<BTreeSet<_>>()
                    .len(),
                5
            );
        }
        assert!(move_at(&p, 40.).is_err());
        assert!(move_at(&p, 80.).is_err());
    }
    #[test]
    fn crossing_is_fixed_and_foreign_track_limits_motion() {
        let mut p = board();
        p.board.traces[1].y2 = 20.;
        p.board.traces[1].y1 = -20.;
        let mut obstacle = trace("drag-span-1", (0., 7.), (120., 7.));
        obstacle.net_name = Some("B".into());
        p.board.traces.push(obstacle);
        let c = move_at(&p, 60.).unwrap();
        assert!(c
            .traces
            .iter()
            .all(|t| t.id != "drag-span-1" && t.y1 <= 6. - p.design_rules.min_clearance + 1e-6));
        assert!(c
            .traces
            .iter()
            .any(|t| point_segment_distance(40., 0., t) < 1e-8));
    }
    #[test]
    fn tuned_span_needs_slack_and_keeps_length_when_available() {
        let mut p = board();
        p.board.traces[0].id = "lm-1".into();
        assert!(move_at(&p, 60.).is_err());
        p.board.traces.truncate(1);
        p.board.vias[0].x = 0.;
        let mut turn = trace("return", (120., 0.), (120., 20.));
        turn.bulge = 1.;
        p.board
            .traces
            .extend([turn, trace("final", (120., 20.), (0., 20.))]);
        // The selected span itself cannot be a compensation leg.
        assert!(move_at(&p, 60.).is_err());
        let mut top = trace("top", (0., 20.), (0., 40.));
        top.bulge = -1.;
        p.board
            .traces
            .extend([top, trace("last", (0., 40.), (120., 40.))]);
        let c = move_at(&p, 60.).unwrap();
        let len = |ts: &[BoardTrace]| ts.iter().map(BoardTrace::length).sum::<f64>();
        let retained: Vec<_> = p
            .board
            .traces
            .iter()
            .filter(|t| !c.removed_trace_ids.contains(&t.id))
            .cloned()
            .collect();
        assert!((len(&c.traces) + len(&retained) - len(&p.board.traces)).abs() < 1e-7);
        assert!(c.traces.iter().any(|t| t.id == "top" && t.bulge == -1.));
    }
}
