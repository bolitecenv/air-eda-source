use super::*;

pub(in crate::auto_router::islands::hdi) fn run(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    reach(p, lib, routes, fixed, nt, progress, (None, false));

    let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
    // Give blocked arrays first choice of escape vias before rebuilding
    // the two-pin nets that ran across their launch sites.
    if !progress.is_cancelled() {
        let before = board_connectivity(p, lib);
        let (blockers, affected, movable) =
            cluster::neighborhood(p, routes, fixed, nt, nv, &before);
        let mut names = BTreeSet::new();
        let mut blocked = fixed.clone();
        let mut priority = BTreeSet::new();
        for r in routes {
            let n = &r.name;
            let open = before.open_connections.iter().any(|c| &c.net_name == n);
            let bga = r
                .anchors
                .iter()
                .any(|a| a.pw.max(a.ph) <= 4. && (a.pw - a.ph).abs() < 1e-6);
            if !bridge::unconstrained(p, n, fixed) {
                continue;
            }
            if open && (affected.contains(n) || bga) && r.anchors.len() <= 8 {
                priority.insert(n.clone());
            } else if blockers.contains(n) || movable.contains(n) && cluster::jog_count(p, n) > 0 {
                names.insert(n.clone());
            } else {
                blocked.insert(n.clone());
            }
        }
        if !names.is_empty() || !priority.is_empty() {
            let mut trial = p.clone();
            cluster::remove(&mut trial, nt, nv, &names);
            let (tr, start) = (trial.board.traces.len(), trial.board.vias.len());
            let pins = routes
                .iter()
                .filter(|r| !blocked.contains(&r.name))
                .flat_map(|r| r.anchors.iter().map(|a| a.label.as_str()))
                .collect();
            for group in [&priority, &names] {
                fanout(&mut trial, lib, group, &pins, 3, progress, &corridors);
            }
            let end = trial.board.vias.len();
            connect_tuned(
                &mut trial,
                lib,
                routes,
                &blocked,
                0.3,
                true,
                progress,
                None,
                &corridors,
                Some(&priority),
            );
            let fill = resolved_copper_regions(&trial, lib);
            prune(&mut trial, start, end, &fill);
            finish(&mut trial, lib, tr, progress);
            transplant(p, &trial, lib, routes, &blocked, nt, nv, nt, progress);
        }
    }
    if progress.is_cancelled() {
        return;
    }
    let mut retry = p.clone();
    pairs::search(&mut retry, lib, routes, fixed, progress, true);
    if retry.board.traces.len() > p.board.traces.len()
        && reservation::gaps(&retry) <= reservation::gaps(p)
        && routing_issues(&retry, lib).is_subset(&routing_issues(p, lib))
        && reservation::supported(&retry, lib, nt)
    {
        *p = retry;
    }
    polish(p, lib, routes, fixed, nt, nv, progress);
}
pub(in crate::auto_router::islands::hdi) fn polish(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    // A shortcut on a power rail must retain all branches, including
    // those attached in the middle of an existing segment. Refill and
    // check all nets again in transplant before publishing a batch.
    for _ in 0..2 {
        if progress.is_cancelled() {
            return;
        }
        let previous = cluster::jogs(p);
        let mut alt = p.clone();
        let regions = resolved_copper_regions(p, lib);
        let mut groups = HashMap::new();
        let mut gaps = reservation::gaps(p);
        let mut scores = HashMap::new();
        cleanup::select_hdi_shortcuts(&mut alt, lib, nt, progress, |trial, n| {
            if !bridge::unconstrained(p, n, fixed) || !routes.iter().any(|r| r.name == n) {
                return false;
            }
            let score = scores
                .entry(n.to_owned())
                .or_insert_with(|| cluster::quality(p, n));
            let next = cluster::quality(trial, n);
            if !next.improves(score) {
                return false;
            }
            let count = reservation::gaps(trial);
            if count > gaps {
                return false;
            }
            let old = groups
                .entry(n.to_owned())
                .or_insert_with(|| pour_pad_components(p, lib, &regions, n).pads);
            if !bridge::preserves_groups(old, &pour_pad_components(trial, lib, &regions, n).pads) {
                return false;
            }
            gaps = count;
            *score = next;
            true
        });
        transplant(p, &alt, lib, routes, fixed, nt, nv, nt, progress);
        if cluster::jogs(p) >= previous {
            break;
        }
    }
}

type SearchArea = ((P, P), f64);

// Use actual poured copper as an A* goal. Each sample belongs to its
// electrical component, not to every disconnected island of that net.
pub(super) fn reach(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
    (area, fine): (Option<SearchArea>, bool),
) {
    if routes.len() >= BLOCK as usize - 1 {
        return;
    }
    let layers = copper_layers(p.board.layer_count);
    let protected = reservation::corridors(p, &layers);
    for (idx, r) in routes.iter().enumerate() {
        let net = &r.name;
        if fine && !net.eq_ignore_ascii_case("GND") {
            continue;
        }
        if progress.is_cancelled() {
            return;
        }
        // Respect explicit widths and net classes. Only short, unclassified
        // ground connections to a plane may use the board default.
        let width = if net.eq_ignore_ascii_case("GND") {
            nets::preferred_trace_width(p, net, p.design_rules.default_track_width).min(r.width)
        } else {
            r.width
        };
        if !p.board.zones.iter().any(|z| &z.net_name == net)
            || !bridge::unconstrained(p, net, fixed)
        {
            continue;
        }
        let regions = resolved_copper_regions(p, lib);
        let roots = pour_pad_components(p, lib, &regions, net);
        if roots.pads.iter().all(|r| Some(r) == roots.pads.first()) {
            continue;
        }
        let mut trial = p.clone();
        let (tr, nv) = (p.board.traces.len(), p.board.vias.len());
        let id = idx as u16 + 1;
        let (window, cell) = area.map_or((None, 0.5), |(w, c)| (Some(w), c));
        let Some(mut m) = raster(
            p,
            lib,
            routes,
            width,
            cell,
            &p.design_rules,
            None,
            window,
            fine,
        ) else {
            continue;
        };
        if !fine {
            reservation::paint_map(&mut m, &protected);
        }
        let mut extra = BTreeMap::<usize, Vec<usize>>::new();
        for (region, root) in regions
            .iter()
            .filter(|z| &z.net_name == net)
            .zip(&roots.regions)
        {
            let Some(root) = root else {
                continue;
            };
            let Some(z) = layers.iter().position(|l| l == &region.layer) else {
                continue;
            };
            for (pad, source) in r.anchors.iter().zip(&roots.pads) {
                if progress.is_cancelled() {
                    return;
                }
                if window.is_some_and(|(lo, hi)| {
                    pad.x < lo.0 || pad.x > hi.0 || pad.y < lo.1 || pad.y > hi.1
                }) {
                    continue;
                }
                if root == source
                    || (fine && roots.pads.iter().filter(|i| *i == source).count() > 8)
                {
                    continue;
                }
                let range = if fine { 30 } else { 10 };
                for i in -range..=range {
                    for j in -range..=range {
                        let (col, row) = m.g.cell_of(pad.x + i as f64 * 2., pad.y + j as f64 * 2.);
                        let k = z * m.n + row * m.g.cols + col;
                        if !free(m.track[k], id) {
                            continue;
                        }
                        let (x, y) = m.pos(k);
                        if region.contains_anchor(x, y) {
                            extra.entry(*root).or_default().push(k);
                        }
                    }
                }
            }
        }
        let mut groups = terminals(&m, p, lib, net, id, &roots, extra);
        while groups.len() > 1 {
            if progress.is_cancelled() {
                return;
            }
            groups.sort_by_key(|a| Reverse(a.len()));
            let start = groups.pop().unwrap();
            let Some((j, path)) = m.search(id, &start, &groups, 220000) else {
                continue;
            };
            let Some((mut ts, vs)) = emit(&m, &path, net, width, &mut |s| s.to_owned()) else {
                continue;
            };
            if fine && width < r.width {
                let pads = resolve_board_pads(p, lib);
                let graphics = crate::common::copper_graphics::resolved(p, lib);
                let outline = board_outline_polygon(&p.board);
                for t in &mut ts {
                    if cleanup::segment_clears_board(
                        p,
                        &pads,
                        &p.board.traces,
                        &graphics,
                        outline.as_ref(),
                        &t.layer,
                        Some(net),
                        r.width,
                        (t.x1, t.y1),
                        (t.x2, t.y2),
                        &|_| false,
                    ) {
                        t.width = r.width;
                    }
                }
            }
            if width < r.width
                && ts
                    .iter()
                    .filter(|t| t.width < r.width)
                    .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
                    .sum::<f64>()
                    > 30.
            {
                continue;
            }
            for t in &ts {
                m.trace(t, id);
            }
            for v in &vs {
                m.hole(v, id);
            }
            trial.board.traces.extend(ts);
            trial.board.vias.extend(vs);
            groups[j].extend(start);
            groups[j].extend(path);
        }
        drop(m);
        if trial.board.traces.len() == tr && trial.board.vias.len() == nv {
            continue;
        }
        cluster::fresh_ids(p, &mut trial, tr, nv, "plane");
        finish(&mut trial, lib, tr, progress);
        transplant(p, &trial, lib, routes, fixed, tr, nv, nt, progress);
    }
}

pub(in crate::auto_router::islands::hdi) fn ground(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
) {
    // A GND tie can cross a reserved corridor if the actual fill still supports every pair.
    let cell = 0.25;
    for r in routes {
        if !r.name.eq_ignore_ascii_case("GND")
            || !p.board.zones.iter().any(|z| z.net_name == r.name)
        {
            continue;
        }
        let regions = resolved_copper_regions(p, lib);
        let roots = pour_pad_components(p, lib, &regions, &r.name);
        let mut seen = BTreeSet::new();
        for (a, &root) in r.anchors.iter().zip(&roots.pads) {
            if progress.is_cancelled() {
                return;
            }
            if !seen.insert(root) || roots.pads.iter().filter(|&&i| i == root).count() > 8 {
                continue;
            }
            let (x, y) = (a.x, a.y);
            let area = Some((((x - 60., y - 70.), (x + 60., y + 70.)), cell));
            reach(p, lib, routes, fixed, nt, progress, (area, true));
        }
    }
}
