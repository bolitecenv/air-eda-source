//! Reserve escape vias only for small disconnected groups. Actual plane
//! contact and retained pad groups are verified again in transplant.
use super::*;
pub(super) fn run(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
) {
    let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
    for (depth, cell, radius) in [
        (2, 0.45, None),
        (2, 0.25, Some(40.)),
        (1, 0.4, Some(100.)),
        (3, 0.2, Some(40.)),
    ] {
        if progress.is_cancelled() {
            return;
        }
        let open = board_connectivity(p, lib);
        let regions = resolved_copper_regions(p, lib);
        let mut pins = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut windows = vec![];
        for (idx, r) in routes.iter().enumerate() {
            if progress.is_cancelled() {
                return;
            }
            let net = &r.name;
            if !bridge::unconstrained(p, net, fixed)
                || !open.open_connections.iter().any(|c| &c.net_name == net)
            {
                continue;
            }
            let roots = pour_pad_components(p, lib, &regions, net);
            names.insert(net.clone());
            for (a, &root) in r.anchors.iter().zip(&roots.pads) {
                if roots.pads.iter().filter(|&&i| i == root).count() <= 2 {
                    pins.insert(a.label.as_str());
                    if a.pw.max(a.ph) <= 8. {
                        windows.push((idx, a.x, a.y));
                    }
                }
            }
        }
        if progress.is_cancelled() {
            return;
        }
        if names.is_empty() {
            return;
        }
        let mut q = p.clone();
        let start = q.board.vias.len();
        let tr = q.board.traces.len();
        fanout_depth(
            &mut q,
            lib,
            &names,
            &pins,
            3,
            progress,
            &corridors,
            Some(depth),
        );
        let end = q.board.vias.len();
        // First cover entire nets. Subsequent passes join nearby copper on
        // pad-centred grids without allocating a fine raster of the whole PCB.
        if let Some(side) = radius {
            let regions = resolved_copper_regions(&q, lib);
            for (idx, x, y) in windows {
                if progress.is_cancelled() {
                    return;
                }
                let r = &routes[idx];
                let net = &r.name;
                let width = if net.eq_ignore_ascii_case("GND") {
                    nets::preferred_trace_width(p, net, p.design_rules.default_track_width)
                        .min(r.width)
                } else {
                    r.width
                };
                let roots = pour_pad_components(&q, lib, &regions, net);
                if roots.pads.iter().all(|v| Some(v) == roots.pads.first()) {
                    continue;
                }
                let Some(mut m) = raster(
                    &q,
                    lib,
                    routes,
                    width,
                    cell,
                    &p.design_rules,
                    None,
                    Some(((x - side, y - side), (x + side, y + side))),
                    true,
                ) else {
                    continue;
                };
                if !net.eq_ignore_ascii_case("GND") {
                    reservation::paint_map(&mut m, &corridors);
                }
                m.prefer_smooth = true;
                let id = idx as u16 + 1;
                let mut groups = endpoints(&m, &q, lib, net, id, &roots);
                groups.sort_by_key(|v| Reverse(v.len()));
                while groups.len() > 1 {
                    if progress.is_cancelled() {
                        return;
                    }
                    let from = groups.pop().unwrap();
                    let Some((_, path)) = m.search(id, &from, &groups, 140000) else {
                        continue;
                    };
                    let Some((ts, vs)) = emit(&m, &path, net, width, &mut |s| s.to_owned()) else {
                        continue;
                    };
                    if vs.len() > 5
                        || width < r.width
                            && ts
                                .iter()
                                .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
                                .sum::<f64>()
                                > 30.
                    {
                        continue;
                    }
                    q.board.traces.extend(ts);
                    q.board.vias.extend(vs);
                    break;
                }
            }
            cluster::fresh_ids(p, &mut q, tr, start, "local");
        } else {
            connect_tuned(
                &mut q,
                lib,
                routes,
                fixed,
                cell,
                true,
                progress,
                None,
                &corridors,
                Some(&names),
            );
        }
        let fill = resolved_copper_regions(&q, lib);
        prune(&mut q, start, end, &fill);
        finish(&mut q, lib, tr, progress);
        transplant(p, &q, lib, routes, fixed, tr, start, nt, progress);
    }
}

// Retry each two-pad signal independently so that unused stacks on
// other nets cannot seal the target. Try both search directions.
pub(super) fn signal(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
) {
    let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
    if progress.is_cancelled() {
        return;
    }
    let open = board_connectivity(p, lib);
    for (idx, r) in routes.iter().enumerate() {
        if progress.is_cancelled() {
            return;
        }
        let net = &r.name;
        if !bridge::unconstrained(p, net, fixed)
            || !open.open_connections.iter().any(|c| &c.net_name == net)
            || r.anchors.len() != 2
        {
            continue;
        }
        let (a, b) = (&r.anchors[0], &r.anchors[1]);
        let win = Some((
            (a.x.min(b.x) - 16., a.y.min(b.y) - 16.),
            (a.x.max(b.x) + 16., a.y.max(b.y) + 16.),
        ));
        let depth = 2;
        let mut q = p.clone();
        let start = q.board.vias.len();
        let tr = q.board.traces.len();
        let pins = r.anchors.iter().map(|a| a.label.as_str()).collect();
        fanout_depth(
            &mut q,
            lib,
            &BTreeSet::from([net.clone()]),
            &pins,
            3,
            progress,
            &corridors,
            Some(depth),
        );
        let end = q.board.vias.len();
        if end == start {
            continue;
        }
        let regions = resolved_copper_regions(&q, lib);
        let roots = pour_pad_components(&q, lib, &regions, net);
        let cell = if (a.x - b.x).hypot(a.y - b.y) < 175. {
            0.25
        } else {
            0.4
        };
        let Some(mut m) = raster(
            &q,
            lib,
            routes,
            r.width,
            cell,
            &p.design_rules,
            None,
            win,
            true,
        ) else {
            continue;
        };
        reservation::paint_map(&mut m, &corridors);
        m.prefer_smooth = true;
        let id = idx as u16 + 1;
        let groups = endpoints(&m, &q, lib, net, id, &roots);
        if groups.len() != 2 {
            continue;
        }
        let Some((_, path)) = m
            .search(id, &groups[0], &groups[1..], 700000)
            .or_else(|| m.search(id, &groups[1], &groups[..1], 700000))
        else {
            continue;
        };
        let Some((ts, vs)) = emit(&m, &path, net, r.width, &mut |s| s.to_owned()) else {
            continue;
        };
        drop(m);
        q.board.traces.extend(ts);
        q.board.vias.extend(vs);
        cluster::fresh_ids(p, &mut q, tr, start, "local");
        let fill = resolved_copper_regions(&q, lib);
        prune(&mut q, start, end, &fill);
        finish(&mut q, lib, tr, progress);
        transplant(p, &q, lib, routes, fixed, tr, start, nt, progress);
    }
}
