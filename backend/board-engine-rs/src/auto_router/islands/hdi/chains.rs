//! Remove consecutive detours together. Two independently displaced
//! sections can have no legal three-segment shortcut but share a longer
//! clear tangent. Keep the outer ends and all original layer/width rules.
use super::*;

fn key(p: P) -> (i64, i64) {
    ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64)
}

pub(super) fn run(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    simplify(p, lib, routes, fixed, (nt, nv), progress, false)
}

pub(super) fn simplify(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    (nt, nv): (usize, usize),
    progress: &ProgressReporter,
    terminals: bool,
) {
    let pads = resolve_board_pads(p, lib);
    let graphics = crate::common::copper_graphics::resolved(p, lib);
    let outline = board_outline_polygon(&p.board);
    let mut q = p.clone();
    let mut changed = BTreeSet::new();
    for r in routes {
        if progress.is_cancelled() {
            return;
        }
        let n = &r.name;
        if !bridge::unconstrained(p, n, fixed) || cluster::jog_count(p, n) == 0 {
            continue;
        }
        let mut edges = BTreeMap::new();
        for (i, t) in q.board.traces.iter().enumerate() {
            if t.net_name.as_ref() != Some(n) {
                continue;
            }
            let (a, b) = ((t.x1, t.y1), (t.x2, t.y2));
            for (x, y) in [(a, b), (b, a)] {
                edges
                    .entry((t.layer.clone(), key(x)))
                    .or_insert_with(Vec::new)
                    .push((i, x, y));
            }
        }
        let mut options = vec![];
        for ((layer, _), starts) in &edges {
            for &(idx, a, mut b) in starts {
                if idx < nt {
                    continue;
                }
                let w = q.board.traces[idx].width;
                let mut ids = vec![idx];
                while ids.len() < 12 {
                    let Some(next) = edges.get(&(layer.clone(), key(b))) else {
                        break;
                    };
                    if next.len() != 2 {
                        break;
                    }
                    let Some(&(i, x, y)) = next.iter().find(|(i, _, _)| !ids.contains(i)) else {
                        break;
                    };
                    if x != b || i < nt || q.board.traces[i].width != w || key(y) == key(a) {
                        break;
                    }
                    ids.push(i);
                    b = y;
                    if ids.len() < 3 || (!terminals && (ids.len() < 4 || idx > i)) {
                        continue;
                    }
                    let mut paths = cleanup::shortcuts(a, b);
                    if terminals && starts.len() == 1 {
                        // A free tip may slide inside its own terminal, never
                        // across a junction. Keep the entire round end cap on
                        // the land and recheck pad partitions after refilling.
                        let mut centers = vec![];
                        for v in &q.board.vias {
                            if v.net_name.as_ref() == Some(n)
                                && v.connects_layer(layer)
                                && (a.0 - v.x).hypot(a.1 - v.y) <= v.diameter_on(layer) / 2.
                                && v.stack.as_ref().is_some_and(|s| {
                                    s.filling == Some(true) && s.capping == Some(true)
                                })
                            {
                                centers.push(((v.x, v.y), (v.diameter_on(layer) - w) / 2.));
                            }
                        }
                        for pad in &pads {
                            if pad.net.as_ref() == Some(n)
                                && !pad.plated
                                && cleanup::pad_on(pad, layer)
                                && pad.land().point_sdf(a.0, a.1) <= 0.
                            {
                                centers.push(((pad.cx, pad.cy), (pad.w.min(pad.h) - w) / 2.));
                            }
                        }
                        for (center, radius) in centers {
                            if radius <= 0.01 {
                                continue;
                            }
                            for k in 0..8 {
                                let (dy, dx) = (k as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
                                let r = (radius - 0.01).min(1.);
                                let u = (center.0 + r * dx, center.1 + r * dy);
                                if (u.0 - a.0).hypot(u.1 - a.1) <= 1.5
                                    && (u.0 - b.0).hypot(u.1 - b.1) > w
                                {
                                    paths.extend(cleanup::shortcuts(u, b));
                                }
                            }
                        }
                    }
                    for path in paths {
                        if path.windows(2).all(|pair| {
                            cleanup::segment_clears_board(
                                &q,
                                &pads,
                                &q.board.traces,
                                &graphics,
                                outline.as_ref(),
                                layer,
                                Some(n),
                                w,
                                pair[0],
                                pair[1],
                                &|_| false,
                            )
                        }) {
                            options.push((ids.clone(), path));
                        }
                    }
                }
            }
        }
        options.sort_by_key(|(ids, path)| Reverse(ids.len() + 1 - path.len()));
        let mut score = cluster::quality(&q, n);
        let mut used = BTreeSet::new();
        for (ids, path) in options {
            if progress.is_cancelled() {
                return;
            }
            if ids.iter().any(|i| used.contains(i)) {
                continue;
            }
            let original: Vec<_> = ids.iter().map(|&i| q.board.traces[i].clone()).collect();
            for (j, &i) in ids.iter().enumerate() {
                let t = &mut q.board.traces[i];
                if j + 1 < path.len() {
                    (t.x1, t.y1) = path[j];
                    (t.x2, t.y2) = path[j + 1];
                } else {
                    t.net_name = None;
                }
            }
            let next = cluster::quality(&q, n);
            if next.improves(&score) {
                changed.insert(n.clone());
                score = next;
                used.extend(ids);
            } else {
                for (i, t) in ids.into_iter().zip(original) {
                    q.board.traces[i] = t
                }
            }
        }
    }
    if !changed.is_empty() && !progress.is_cancelled() {
        let suffix = q.board.traces.split_off(nt);
        q.board
            .traces
            .extend(suffix.into_iter().filter(|t| t.net_name.is_some()));
        // A shorter trace can leave a thin strip between antipads.
        // Check the refilled planes with the same erosion used by DFM.
        let flashes = collect_part_pad_flashes(p, lib);
        let necks = |board: &Project| {
            if board.board.zones.is_empty() {
                return 0;
            }
            let pours = resolved_copper_regions(board, lib);
            let copper = crate::common::pour_geometry::with_board_copper(board, &flashes, &pours);
            crate::common::pour_neck::issues(board, &flashes, &pours, &copper).len()
        };
        let mut best = necks(p);
        let mut trial = p.clone();
        merge::transplant(&mut trial, &q, lib, routes, fixed, nt, nv, nt, progress);
        if necks(&trial) <= best {
            *p = trial;
            return;
        }
        // Isolate a rejected change instead of losing all independent gains.
        let mut blocked = fixed.clone();
        blocked.extend(changed.iter().cloned());
        for name in changed {
            if progress.is_cancelled() {
                return;
            }
            blocked.remove(&name);
            let mut trial = p.clone();
            merge::transplant(&mut trial, &q, lib, routes, &blocked, nt, nv, nt, progress);
            blocked.insert(name);
            let count = necks(&trial);
            if count <= best {
                *p = trial;
                best = count;
            }
        }
    }
}
