//! Clear a laser landing by sliding the ends of a diagonal along its
//! neighbours, or by making a local 45-degree bypass. Refill the plane
//! before accepting a tap. A nearby through via can serve a second build-up
//! layer when the tap lies over an isolated piece of the first plane.
use super::*;

// Work on a private candidate. Projected detour limits are measured
// from the landing along the segment's local x-axis.
fn displace(
    ts: &mut Vec<BoardTrace>,
    nt: usize,
    index: usize,
    at: P,
    shift: f64,
    limits: Option<P>,
) -> bool {
    let t = ts[index].clone();
    let (dx, dy) = (t.x2 - t.x1, t.y2 - t.y1);
    let (u, v) = (dx.signum(), dy.signum());
    let len = dx.abs();
    if dx.abs().min(dy.abs()) < 1e-6 {
        let Some((left, right)) = limits else {
            return false;
        };
        let (len, d, axis, normal) = if dx.abs() > dy.abs() {
            (dx.abs(), (at.0 - t.x1) * u, (u, 0.), (0., 1.))
        } else {
            (dy.abs(), (at.1 - t.y1) * v, (0., v), (1., 0.))
        };
        let (lo, hi) = (d - left, d + right);
        let h = shift.abs();
        if lo <= 0. || hi >= len || hi - lo <= 2. * h + 1. {
            return false;
        }
        let pt = |d: f64, s: f64| {
            (
                t.x1 + axis.0 * d + normal.0 * s,
                t.y1 + axis.1 * d + normal.1 * s,
            )
        };
        return split(
            ts,
            index,
            &[
                (t.x1, t.y1),
                pt(lo, 0.),
                pt(lo + h, shift),
                pt(hi - h, shift),
                pt(hi, 0.),
                (t.x2, t.y2),
            ],
        );
    }
    if len < 1. || (len - dy.abs()).abs() > 1e-6 {
        return false;
    }
    let point = |x: f64, y: f64| (t.x1 + x * u, t.y1 + y * v);
    let mut path = vec![];
    if let Some((left, right)) = limits {
        let x = (at.0 - t.x1) * u;
        let (a, b) = ((x - left).max(0.), (x + right).min(len));
        if b - a <= shift.abs() + 1. {
            return false;
        }
        path.extend([
            (t.x1, t.y1),
            point(a, a),
            point(a + shift.max(0.), a - shift.min(0.)),
            point(b + shift.min(0.), b - shift.max(0.)),
            point(b, b),
            (t.x2, t.y2),
        ]);
    } else {
        // Slide both corners without changing the adjacent segments’ axes.
        for (x, y, d) in [(t.x1, t.y1, 0.), (t.x2, t.y2, len)] {
            let Some(adj) = ts[nt..].iter_mut().find(|s| {
                s.id != t.id
                    && s.net_name == t.net_name
                    && s.layer == t.layer
                    && ((s.x1, s.y1) == (x, y) || (s.x2, s.y2) == (x, y))
            }) else {
                return false;
            };
            let next = if adj.y1 == adj.y2 {
                point(d + shift, d)
            } else if adj.x1 == adj.x2 {
                point(d, d - shift)
            } else {
                return false;
            };
            let start = (adj.x1, adj.y1) == (x, y);
            let other = if start {
                (adj.x2, adj.y2)
            } else {
                (adj.x1, adj.y1)
            };
            if (x - other.0) * (next.0 - other.0) + (y - other.1) * (next.1 - other.1) <= 0. {
                return false;
            }
            if start {
                (adj.x1, adj.y1) = next
            } else {
                (adj.x2, adj.y2) = next
            }
            path.push(next);
        }
    }
    split(ts, index, &path)
}
fn split(ts: &mut Vec<BoardTrace>, index: usize, path: &[P]) -> bool {
    let t = ts[index].clone();
    let mut path = path.to_vec();
    path.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
    if path.len() < 2 {
        return false;
    }
    for (i, w) in path.windows(2).enumerate() {
        let mut s = t.clone();
        (s.x1, s.y1) = w[0];
        (s.x2, s.y2) = w[1];
        if i == 0 {
            ts[index] = s
        } else {
            ts.push(s)
        }
    }
    true
}

// Allow one extra bend beyond the bounding box to skirt a barrel
// between two same-net vias. Work in the frame of the dominant axis.
fn doglegs(a: P, b: P) -> Vec<Vec<P>> {
    let swap = (b.0 - a.0).abs() > (b.1 - a.1).abs();
    let flip = |(x, y): P| if swap { (y, x) } else { (x, y) };
    let (x, y) = flip(a);
    let (u, v) = flip(b);
    let sign = (v - y).signum();
    let mut out = vec![];
    for side in [-1., 1.] {
        let edge = if side < 0. { x.min(u) } else { x.max(u) };
        for margin in [1., 2., 3.] {
            let col = edge + side * margin;
            for lead in [0., 3.] {
                let start = x + side * lead;
                if (col - start) * side < 1e-6 {
                    continue;
                }
                let top = y + sign * (col - start).abs();
                let bottom = v - sign * (u - col).abs();
                if (bottom - top) * sign < 1. {
                    continue;
                }
                let mut path = vec![a];
                if lead > 0. {
                    path.push(flip((start, y)))
                }
                path.extend([flip((col, top)), flip((col, bottom)), b]);
                out.push(path);
            }
        }
    }
    out
}

pub(super) fn run(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
) {
    let layers = copper_layers(p.board.layer_count);
    if p.design_rules
        .hdi_core(p.board.layer_count)
        .is_none_or(|(a, _)| a < 2)
    {
        return;
    }
    let Some(r) = routes.iter().find(|r| r.name.eq_ignore_ascii_case("GND")) else {
        return;
    };
    let net = &r.name;
    if !bridge::unconstrained(p, net, fixed)
        || !p
            .board
            .zones
            .iter()
            .any(|z| &z.net_name == net && z.layer == layers[1])
    {
        return;
    }
    let pads = resolve_board_pads(p, lib);
    let Some(outline) = board_outline_polygon(&p.board) else {
        return;
    };
    let spec = ViaSpec::from_rules(&p.design_rules).with_stack(p);
    let regions = resolved_copper_regions(p, lib);
    let graphics = crate::common::copper_graphics::resolved(p, lib);
    let groups = pour_pad_components(p, lib, &regions, net);
    let mut counts = BTreeMap::new();
    for &id in &groups.pads {
        *counts.entry(id).or_insert(0usize) += 1
    }
    let Some((&main, _)) = counts.iter().max_by_key(|(_, c)| **c) else {
        return;
    };
    if counts.len() < 2 || !board_copper_drc_uncapped(p, lib).is_empty() {
        return;
    }
    let baseline = routing_issues(p, lib);
    let width =
        nets::preferred_trace_width(p, net, p.design_rules.default_track_width).min(r.width);

    let mut joined = BTreeSet::new();
    'pad: for (pad, root) in pads
        .iter()
        .filter(|a| a.net.as_ref() == Some(net))
        .zip(&groups.pads)
    {
        if progress.is_cancelled() {
            return;
        }
        if pad.plated || counts[root] > 8 || joined.contains(root) {
            continue;
        }
        let (x, y) = (pad.cx, pad.cy);
        let back = pad.side == "back";
        if back && pad.w.max(pad.h) > 8. {
            if let Some(landing) = pairs::breakout::landing(pad, &outline) {
                edge(p, lib, routes, fixed, nt, progress, r, (x, y), landing);
            }
            continue;
        }
        // Limit full-board checks per isolated contact.
        let mut attempts = 0;
        let (tr, nv) = (p.board.traces.len(), p.board.vias.len());
        // Either extend an existing blind via or land on poured copper that
        // belongs to the largest pad group. Recheck after moving the blocker.
        let last = layers.len() - 1;
        let span = if back { (last - 1, last) } else { (0, 1) };
        let mut goals: Vec<_> = p
            .board
            .vias
            .iter()
            .filter(|v| {
                v.net_name.as_ref() == Some(net)
                    && (!back || v.stack.is_none())
                    && v.stack
                        .as_ref()
                        .is_none_or(|s| s.start_layer == layers[0] && s.end_layer == layers[1])
                    && (x - v.x).hypot(y - v.y) < 30.
            })
            .map(|v| (v.x, v.y, v.stack.is_some()))
            .collect();
        goals.sort_by(|a, b| {
            (x - a.0)
                .hypot(y - a.1)
                .total_cmp(&(x - b.0).hypot(y - b.1))
        });
        let scene = build_via_clearance_scene(p, &pads, net, 2.5, 1., (1, 2));
        let mut landings = vec![];
        if !back {
            for i in -18..=18 {
                if progress.is_cancelled() {
                    return;
                }
                for j in -18..=18 {
                    let (a, b) = (x.round() + i as f64, y.round() + j as f64);
                    if (x - a).hypot(y - b) > 18.
                        || !regions.iter().zip(&groups.regions).any(|(g, id)| {
                            *id == Some(main)
                                && g.layer == layers[1]
                                && g.net_name == *net
                                && g.contains_anchor(a, b)
                        })
                    {
                        continue;
                    }
                    if scene.check(a, b, Some(&outline)).is_none() {
                        landings.push((a, b, true))
                    }
                }
            }
        }
        landings.sort_by(|a, b| {
            (x - a.0)
                .hypot(y - a.1)
                .total_cmp(&(x - b.0).hypot(y - b.1))
        });
        goals.truncate(4);
        goals.extend(landings.into_iter().take(6));
        let before = board_connectivity(p, lib).open_connections.len();
        // Sample the centre and short off-centre surface leads. The 3:1
        // offsets are search seeds only. Clearance comes from the actual scene.
        let offsets = [
            (0., 0.),
            (3., 1.),
            (3., -1.),
            (-3., 1.),
            (-3., -1.),
            (1., 3.),
            (-1., 3.),
            (1., -3.),
            (-1., -3.),
        ];
        let probes: Vec<_> = if back {
            vec![(0., 0.), (-0.8, 0.), (0.8, 0.), (0., 0.8), (0., -0.8)]
        } else if counts[root] > 1 {
            vec![(0., 0.)]
        } else {
            offsets
                .into_iter()
                .map(|(a, b)| (a * 0.84, b * 0.84))
                .collect()
        };
        for (dx, dy) in probes {
            let at = (x + dx, y + dy);
            if back && pad.land().point_sdf(at.0, at.1) > 0. {
                continue;
            }
            // The first laser can already fit while the second is blocked.
            let deep = !back
                && at == (x, y)
                && build_via_clearance_scene(p, &pads, net, 2.5, 1., span)
                    .check(x, y, Some(&outline))
                    .is_none();
            let z = if back {
                last - 1
            } else if deep {
                2
            } else {
                1
            };
            let gap = 1.25 + p.design_rules.via_trace_gap(2.5, 1.);
            let mut blockers = p.board.traces[nt..].iter().enumerate().filter(|(_, t)| {
                t.layer == layers[z]
                    && t.net_name.as_ref() != Some(net)
                    && point_segment_distance(at.0, at.1, t.x1, t.y1, t.x2, t.y2)
                        < gap + t.width / 2.
            });
            let Some((idx, t)) = blockers.next() else {
                continue;
            };
            let Some(name) = t.net_name.as_ref() else {
                continue;
            };
            if blockers.next().is_some()
                || !routes.iter().any(|r| &r.name == name)
                || !bridge::unconstrained(p, name, fixed)
            {
                continue;
            }
            // Diagonals use the signed difference in local axial coordinates.
            // The normal clearance must be projected onto those axes.
            let (delta, factor) = if t.y1 == t.y2 {
                (at.1 - t.y1, 1.)
            } else if t.x1 == t.x2 {
                (at.0 - t.x1, 1.)
            } else {
                (
                    (at.0 - t.x1) * (t.x2 - t.x1).signum() - (at.1 - t.y1) * (t.y2 - t.y1).signum(),
                    std::f64::consts::SQRT_2,
                )
            };
            let amount = (gap + t.width / 2.) * factor + 0.02;
            if delta.abs() >= amount {
                continue;
            }
            let mut empty = p.clone();
            empty.board.traces.remove(nt + idx);
            if build_via_clearance_scene(&empty, &pads, net, 2.5, 1., span)
                .check(at.0, at.1, Some(&outline))
                .is_some()
            {
                continue;
            }
            let mut links = if back || deep {
                vec![]
            } else {
                vec![(vec![], false)]
            };
            if back || at == (x, y) {
                for &(a, b, add) in &goals {
                    if (x - a).hypot(y - b) < 3. || (add && (x - a).hypot(y - b) > 21.) {
                        continue;
                    }
                    if add && scene.check(a, b, Some(&outline)).is_some() {
                        continue;
                    }
                    links.extend(cleanup::shortcuts(at, (a, b)).into_iter().map(|w| (w, add)));
                    if deep || back {
                        links.extend(doglegs(at, (a, b)).into_iter().map(|w| (w, add)));
                    }
                }
            }
            for shift in [
                delta - delta.signum() * amount,
                delta + delta.signum() * amount,
            ] {
                for limits in [
                    None,
                    Some((14., 4.5)),
                    Some((4., 2.7)),
                    Some((2.7, 4.)),
                    Some((4.5, 14.)),
                    Some((7., 7.)),
                    Some((12., 12.)),
                ] {
                    if progress.is_cancelled() {
                        return;
                    }
                    if factor == 1. && limits != Some((7., 7.)) {
                        continue;
                    }
                    let mut q = p.clone();
                    if !displace(&mut q.board.traces, nt, nt + idx, at, shift, limits) {
                        continue;
                    }
                    if build_via_clearance_scene(&q, &pads, net, 2.5, 1., span)
                        .check(at.0, at.1, Some(&outline))
                        .is_some()
                    {
                        continue;
                    }
                    q.board.vias.push(via(
                        String::new(),
                        net,
                        at,
                        &layers,
                        span.0,
                        span.1,
                        ViaKind::Micro,
                        spec,
                    ));
                    let trace = |a: P, b: P, z: usize, w| BoardTrace {
                        bulge: 0.0,
                        id: String::new(),
                        net_name: Some(net.clone()),
                        layer: layers[z].clone(),
                        width: w,
                        x1: a.0,
                        y1: a.1,
                        x2: b.0,
                        y2: b.1,
                    };
                    if !back && at != (x, y) {
                        let launch = if dx.abs() > dy.abs() {
                            (x, at.1)
                        } else {
                            (at.0, y)
                        };
                        if (x - launch.0).hypot(y - launch.1) > pad.w.min(pad.h) / 2. {
                            continue;
                        }
                        q.board.traces.push(trace(launch, at, 0, width));
                    }
                    cluster::fresh_ids(p, &mut q, tr, nv, "relief");
                    if !board_copper_drc_uncapped(&q, lib).is_empty() {
                        continue;
                    }
                    // Reject blocked paths with exact local tests before cloning
                    // the board or evaluating the complete set of design rules.
                    let second = build_via_clearance_scene(&q, &pads, net, 2.5, 1., (1, 2));
                    let layer = if back { last - 1 } else { 2 };
                    'link: for (link, add) in &links {
                        if progress.is_cancelled() {
                            return;
                        }
                        if attempts >= 32 {
                            continue 'pad;
                        }
                        let mut segments = vec![];
                        let mut narrow = 0.;
                        for w in link.windows(2) {
                            let len = (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1);
                            let wdt = if (*add || back) && narrow + len <= 30. {
                                narrow += len;
                                width
                            } else {
                                r.width
                            };
                            if !cleanup::segment_clears_board(
                                &q,
                                &pads,
                                &q.board.traces,
                                &graphics,
                                Some(&outline),
                                &layers[layer],
                                Some(net),
                                wdt,
                                w[0],
                                w[1],
                                &|_| false,
                            ) {
                                continue 'link;
                            }
                            segments.push(trace(w[0], w[1], layer, wdt));
                        }
                        let mut holes = vec![];
                        if let Some(&goal) = link.last() {
                            for (required, site) in [(!back, at), (*add, goal)] {
                                if !required {
                                    continue;
                                }
                                if second.check(site.0, site.1, Some(&outline)).is_some() {
                                    continue 'link;
                                }
                                holes.push(via(
                                    String::new(),
                                    net,
                                    site,
                                    &layers,
                                    1,
                                    2,
                                    ViaKind::Micro,
                                    spec,
                                ));
                            }
                        }
                        let mut trial = q.clone();
                        trial.board.traces.extend(segments);
                        trial.board.vias.extend(holes);
                        cluster::fresh_ids(p, &mut trial, tr, nv, "relief");
                        attempts += 1;
                        if board_connectivity(&trial, lib).open_connections.len() >= before
                            || !routing_issues(&trial, lib).is_subset(&baseline)
                        {
                            continue;
                        }
                        // Preserve every existing branch and plane connection, including
                        // groups on nets that were already incomplete.
                        let old = resolved_copper_regions(p, lib);
                        let new = resolved_copper_regions(&trial, lib);
                        if reservation::gaps(&trial) == 0
                            && preserves_planes(p, &trial, lib)
                            && bridge::preserves_groups(
                                &pour_pad_components(p, lib, &old, name).pads,
                                &pour_pad_components(&trial, lib, &new, name).pads,
                            )
                            && reservation::supported(&trial, lib, nt)
                            && cluster::jogs(&trial) <= cluster::jogs(p) + 2
                        {
                            joined.insert(*root);
                            *p = trial;
                            continue 'pad;
                        }
                    }
                }
            }
        }
    }
}
// On the back face of an edge connector, reach past the no-drill
// strip before changing layers. Move one crossing diagonal as a unit.
#[allow(clippy::too_many_arguments)]
fn edge(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
    r: &NetRoute,
    centre: P,
    landing: P,
) {
    let layers = copper_layers(p.board.layer_count);
    let z = layers.len() - 1;
    let spec = ViaSpec::from_rules(&p.design_rules).with_stack(p);
    let length = (centre.0 - landing.0).hypot(centre.1 - landing.1);
    if length <= 10. {
        return;
    }
    let dir = (
        (landing.0 - centre.0) / length,
        (landing.1 - centre.1) / length,
    );
    let start = (landing.0 - dir.0 * 10., landing.1 - dir.1 * 10.);
    let pads = resolve_board_pads(p, lib);
    let Some(outline) = board_outline_polygon(&p.board) else {
        return;
    };
    let (tr, nv) = (p.board.traces.len(), p.board.vias.len());
    for i in 0..=36 {
        if progress.is_cancelled() {
            return;
        }
        let end = (landing.0 + dir.0 * i as f64, landing.1 + dir.1 * i as f64);
        if p.board.keepouts.iter().any(|k| {
            k.forbid_vias
                && (point_in_polygon(end.0, end.1, &k.outline)
                    || point_polygon_boundary_distance(end.0, end.1, &k.outline)
                        <= spec.diameter / 2.)
        }) {
            continue;
        }
        let mut hits = p.board.traces[nt..].iter().enumerate().filter(|(_, t)| {
            t.layer == layers[z]
                && t.net_name.as_ref() != Some(&r.name)
                && segment_segment_distance(start, end, (t.x1, t.y1), (t.x2, t.y2))
                    < (t.width + r.width) / 2. + p.design_rules.min_clearance
        });
        let Some((index, t)) = hits.next() else {
            continue;
        };
        if hits.next().is_some() {
            break;
        }
        let Some(name) = t.net_name.as_ref() else {
            return;
        };
        if !routes.iter().any(|r| &r.name == name) || !bridge::unconstrained(p, name, fixed) {
            return;
        }
        let len = (t.x2 - t.x1).abs();
        if len < 1. || (len - (t.y2 - t.y1).abs()).abs() > 1e-6 {
            return;
        }
        let proj =
            |a: P| (a.0 - t.x1) * (t.x2 - t.x1).signum() - (a.1 - t.y1) * (t.y2 - t.y1).signum();
        let gap = (spec.diameter + t.width) / 2.
            + p.design_rules.via_trace_gap(spec.diameter, spec.drill);
        let shift = proj(end) - proj(start).signum() * (gap * std::f64::consts::SQRT_2 + 0.05);
        let mut q = p.clone();
        if !displace(
            &mut q.board.traces,
            nt,
            nt + index,
            end,
            shift,
            Some((len * 2., len * 2.)),
        ) {
            continue;
        }
        if build_via_clearance_scene(&q, &pads, &r.name, spec.diameter, spec.drill, (0, z))
            .check(end.0, end.1, Some(&outline))
            .is_some()
        {
            continue;
        }
        q.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: String::new(),
            layer: layers[z].clone(),
            net_name: Some(r.name.clone()),
            width: r.width,
            x1: start.0,
            y1: start.1,
            x2: end.0,
            y2: end.1,
        });
        q.board.vias.push(via(
            String::new(),
            &r.name,
            end,
            &layers,
            0,
            z,
            ViaKind::Through,
            spec,
        ));
        cluster::fresh_ids(p, &mut q, tr, nv, "edge");
        if !board_copper_drc_uncapped(&q, lib).is_empty() {
            continue;
        }
        merge::transplant(p, &q, lib, routes, fixed, nt, nv, nt, progress);
        if p.board.vias.len() > nv {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, a: P, b: P) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some("signal".into()),
            layer: "in1_copper".into(),
            width: 0.9,
            x1: a.0,
            y1: a.1,
            x2: b.0,
            y2: b.1,
        }
    }
    #[test]
    fn slide_keeps_the_two_outer_endpoints_and_matches_both_corners() {
        let mut ts = vec![
            line("a", (1., 3.), (5., 3.)),
            line("b", (5., 3.), (13., 11.)),
            line("c", (13., 11.), (13., 22.)),
        ];
        assert!(!displace(&mut ts.clone(), 1, 1, (9., 7.), 1.2, None));
        assert!(displace(&mut ts, 0, 1, (9., 7.), 1.2, None));
        assert_eq!((ts[0].x1, ts[0].y1), (1., 3.));
        assert_eq!((ts[2].x2, ts[2].y2), (13., 22.));
        assert_eq!(ts[0].x2, 6.2);
        for w in ts.windows(2) {
            assert_eq!((w[0].x2, w[0].y2), (w[1].x1, w[1].y1));
        }
    }
    #[test]
    fn detours_keep_axis_or_diagonal_geometry_in_both_orientations() {
        for goal in [(9., 35.), (-9., -35.), (35., -9.), (-35., 9.)] {
            let paths = doglegs((0., 0.), goal);
            assert!(!paths.is_empty());
            for path in paths {
                assert_eq!(path.first(), Some(&(0., 0.)));
                assert_eq!(path.last(), Some(&goal));
                for w in path.windows(2) {
                    let x = (w[1].0 - w[0].0).abs();
                    let y = (w[1].1 - w[0].1).abs();
                    assert!(x.max(y) > 0. && (x.min(y) == 0. || (x - y).abs() < 1e-6));
                }
            }
        }
    }
}
