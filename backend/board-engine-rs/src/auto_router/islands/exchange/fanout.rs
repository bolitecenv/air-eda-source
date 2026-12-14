//! A* cannot leave a pad with no legal first step. Give a tight row a
//! staggered set of exits, then try individual off-grid exits for islands
//! without a barrel. All destructive moves stay on a scratch copy until
//! finish() verifies real copper, including the refilled planes.
use super::*;
mod row;
type Bundle = (Vec<BoardTrace>, Vec<BoardVia>);

#[derive(Clone, Copy)]
enum Escape {
    Row,
    Single(usize),
    Coupled(row::Pattern),
}

// Explore the lowest-disruption exits first, then less crowded alternatives.
// Keep the first two batches together. Releasing the old prefix between
// later batches lets a stranded neighbour replace a previous landing.
fn schedule(deep: bool) -> &'static [Escape] {
    use row::Pattern::*;
    use Escape::*;
    if deep {
        &[
            Single(0),
            Single(0),
            Single(1),
            Single(2),
            Single(5),
            Single(0),
            Coupled(Channel),
            Coupled(Stagger),
            Coupled(Corner),
            Coupled(Inward),
        ]
    } else {
        &[
            Row,
            Single(0),
            Single(1),
            Single(2),
            Single(3),
            Single(4),
            Single(5),
            Single(0),
            Single(1),
        ]
    }
}

pub(super) fn refine(
    base: &Project,
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
) -> usize {
    let (routes, _, _) = collect_net_routes(p, lib, None);
    if routes.is_empty()
        || routes.iter().any(|r| {
            preferred_trace_width(p, &r.name, p.design_rules.min_track_width)
                != p.design_rules.min_track_width
        })
    {
        return 0;
    }
    let mut best = board_connectivity(p, lib).open_connections.len();
    let mut saved = p.clone();
    let mut rounds = 0;
    let mut fixed = base.clone();
    let deep = p.board.layer_count > 4;
    let mut exits = BTreeSet::new();
    for (round, escape) in schedule(deep).iter().copied().enumerate() {
        if progress.is_cancelled() {
            break;
        }
        rounds += 1;
        progress.report(|s| {
            s.message = "密集した端子のビア位置と周辺配線を再探索中…".into();
            s.trial += 1;
            s.trials = s.trials.max(s.trial);
        });
        let coupled = matches!(escape, Escape::Coupled(_));
        if round > 1 && (deep || round % 2 == 0) {
            fixed.clone_from(base);
        }
        let proposals = match escape {
            Escape::Row => row::bundles(p, lib, progress),
            Escape::Single(rank) => singles(&fixed, p, lib, rank, progress),
            Escape::Coupled(pattern) => row::coupled(p, lib, pattern),
        };
        if coupled && proposals.is_empty() {
            continue;
        }
        inject(&mut fixed, p, lib, proposals, progress, &mut exits);
        // On a deep stack, reserve surviving exits for the first local
        // pass. A wide search can then displace these on any layer.
        if deep && !coupled {
            fixed.board.traces.extend(
                p.board.traces[fixed.board.traces.len()..]
                    .iter()
                    .take_while(|t| exits.contains(&t.id))
                    .cloned(),
            );
            fixed.board.vias.extend(
                p.board.vias[fixed.board.vias.len()..]
                    .iter()
                    .take_while(|v| exits.contains(&v.id))
                    .cloned(),
            );
        }
        let quick = Tuning::quick();
        let hard = Tuning {
            wide: true,
            protect_vias: true,
            history: true,
            plateau: true,
            via_cost: 130,
            via_pressure: 1150,
            surface: Some(10),
            ..Tuning::deep(30, true)
        };
        let flex = Tuning {
            wide: false,
            history: true,
            plateau: true,
            surface: if deep { None } else { Some(10) },
            via_cost: 115,
            ..Tuning::deep(265, false)
        };
        let mut plan = vec![];
        if round == 0 || round == 1 && !deep || coupled {
            plan.extend([(quick, 0.8), (quick, 0.65)]);
        }
        if matches!(escape, Escape::Row) {
            plan.extend([(hard, 0.8), (hard, 0.72), (hard, 0.66)]);
        } else if matches!(escape, Escape::Coupled(row::Pattern::Corner)) {
            plan.extend([(hard, 0.8), (hard, 0.73)]);
        } else if deep && !matches!(escape, Escape::Coupled(row::Pattern::Channel)) {
            plan.extend([(flex, 0.79), (flex, 0.72)]);
        } else if !deep {
            plan.extend([(flex, 0.69), (flex, 0.57)]);
        }
        if deep && !coupled && round % 2 == 1 {
            plan.extend([0.82, 0.75].map(|pitch| {
                (
                    Tuning {
                        wide: true,
                        history: true,
                        plateau: true,
                        surface: Some(10),
                        via_cost: 110,
                        ..Tuning::deep(140, false)
                    },
                    pitch,
                )
            }));
        }
        progress.report(|s| s.total_steps += plan.len());
        for (tune, cell) in plan {
            if progress.is_cancelled() {
                break;
            }
            if tune.wide && (!tune.protect_vias || coupled) {
                fixed.clone_from(base);
            }
            progress.report(|s| s.step += 1);
            exchange(&fixed, p, lib, cell, tune, progress, None);
            let c = board_connectivity(p, lib);
            let left = c.open_connections.len();
            tracing::debug!(round, cell, left, "fanout repair");
            if left == 0 {
                return rounds;
            }
            if left < best {
                best = left;
                saved.clone_from(p);
            }
        }
    }
    *p = saved;
    rounds
}
fn inject(
    base: &mut Project,
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    bundles: Vec<Bundle>,
    progress: &ProgressReporter,
    exits: &mut BTreeSet<String>,
) {
    let mut used: BTreeSet<_> = p
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(p.board.vias.iter().map(|v| v.id.clone()))
        .chain(p.board.parts.iter().map(|v| v.id.clone()))
        .chain(p.board.zones.iter().map(|v| v.id.clone()))
        .chain(p.board.copper_graphics.iter().map(|v| v.id.clone()))
        .collect();
    let mut serial = used.len();
    let mut unique = |prefix: &str| loop {
        serial += 1;
        let id = format!("{prefix}-{serial}");
        if used.insert(id.clone()) {
            break id;
        }
    };
    if bundles.is_empty() {
        return;
    }
    let baseline = cleanup::physical_issue_fingerprints(base, lib);
    let fixed = base;
    for (mut ts, mut vs) in bundles {
        if progress.is_cancelled() {
            return;
        }
        for v in &mut vs {
            v.id = unique(&format!("arv-{}", v.net_name.as_deref().unwrap()));
        }
        for t in &mut ts {
            t.id = unique("ar-fanout");
        }
        let mut q = fixed.clone();
        q.board.traces.extend(ts.clone());
        q.board.vias.extend(vs.clone());
        if !cleanup::physical_issue_fingerprints(&q, lib).is_subset(&baseline) {
            continue;
        }
        // Displace conflicting generated copper only. The two prefixes remain
        // identical; exchange() uses their lengths to distinguish fixed objects.
        let nt = fixed.board.traces.len();
        let nv = fixed.board.vias.len();
        let r = &p.design_rules;
        let mut j = 0;
        p.board.traces.retain(|t| {
            j += 1;
            j <= nt
                || !(ts.iter().any(|a| clashes(a, t, r, 0.))
                    || vs.iter().any(|v| via_hit(t, v, r, 0.)))
        });
        j = 0;
        p.board.vias.retain(|v| {
            j += 1;
            j <= nv
                || !(ts.iter().any(|a| via_hit(a, v, r, 0.))
                    || vs.iter().any(|w| {
                        (w.x - v.x).hypot(w.y - v.y)
                            < ripup::via_spacing(r, (v.diameter, v.drill), (w.diameter, w.drill))
                    }))
        });
        exits.extend(
            ts.iter()
                .map(|t| t.id.clone())
                .chain(vs.iter().map(|v| v.id.clone())),
        );
        p.board.traces.splice(nt..nt, ts);
        p.board.vias.splice(nv..nv, vs);
        *fixed = q;
    }
}
fn singles(
    base: &Project,
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    rank: usize,
    progress: &ProgressReporter,
) -> Vec<Bundle> {
    let c = board_connectivity(p, lib);
    let pads = resolve_board_pads(p, lib);
    let (routes, _, _) = collect_net_routes(p, lib, None);
    let spec = ripup::via_spec_for_routes(p, &routes);
    let r = &p.design_rules;
    let width = r.min_track_width;
    let vr = spec.diameter / 2. + r.min_via_pad_clearance;
    let mut groups = BTreeMap::new();
    let regions = resolved_copper_regions(p, lib);
    let names = c
        .open_connections
        .iter()
        .map(|a| &a.net_name)
        .collect::<BTreeSet<_>>();
    for name in names {
        let roots = pour_pad_components(p, lib, &regions, name);
        for (pad, &root) in pads
            .iter()
            .filter(|a| a.net.as_ref() == Some(name))
            .zip(&roots.pads)
        {
            if !roots.vias.contains(&root) && !pad.plated {
                groups
                    .entry((name, root))
                    .or_insert_with(Vec::new)
                    .push(pad);
            }
        }
    }
    let mut fixed = base.clone();
    let baseline = cleanup::physical_issue_fingerprints(base, lib);
    let mut ans = vec![];
    for ps in groups.into_values() {
        if progress.is_cancelled() {
            break;
        }
        if ps.len() > 5 {
            continue;
        }
        // Only small stranded islands. Rank exits by length and by the amount
        // of existing routing they disturb. A via affects every copper layer.
        let mut options = vec![];
        for pad in ps {
            let layer = format!("{}_copper", pad.side);
            let (cx, cy) = (pad.cx, pad.cy);
            let (hw, hh) = pad.land().world_half_extents();
            let range = hw.max(hh) + 3. * vr;
            let lands: Vec<_> = pads
                .iter()
                .filter_map(|a| {
                    let l = a.land();
                    if l.point_sdf(cx, cy) > range + vr {
                        return None;
                    }
                    Some((l, a.net != pad.net && (a.side == pad.side || a.plated)))
                })
                .collect();
            let tracks: Vec<_> = p
                .board
                .traces
                .iter()
                .filter(|t| {
                    t.net_name != pad.net
                        && point_segment_distance(cx, cy, t.x1, t.y1, t.x2, t.y2)
                            < range + vr + t.width
                })
                .collect();
            let holes: Vec<_> = p
                .board
                .vias
                .iter()
                .filter(|v| (v.x - cx).hypot(v.y - cy) < range + vr + v.diameter)
                .collect();
            let id = format!("fan-{}-{}", pad.component_id, pad.pin);
            for normal in [(0., 1.), (0., -1.), (1., 0.), (-1., 0.)] {
                let (a, b): (f64, f64) = normal;
                let h = a.abs() * hw + b.abs() * hh;
                for j in 0..16 {
                    let dist = vr + 0.025 + j as f64 * 0.48;
                    for i in -24..=24 {
                        let tangent = i as f64 * 0.45;
                        let x = cx + a * (dist + h) + b.abs() * tangent;
                        let y = cy + b * (dist + h) + a.abs() * tangent;
                        if (x - cx).hypot(y - cy) > range
                            || lands.iter().any(|(l, _)| l.point_sdf(x, y) < vr + 0.001)
                        {
                            continue;
                        }
                        let start = (cx + a * (h - 0.6), cy + b * (h - 0.6));
                        if pad.land().point_sdf(start.0, start.1) > 0. {
                            continue;
                        }
                        let via = BoardVia {
                            id: format!("arv-{id}"),
                            net_name: pad.net.clone(),
                            diameter: spec.diameter,
                            drill: spec.drill,
                            x,
                            y,
                            stack: None,
                        };
                        let t = BoardTrace {
                            bulge: 0.0,
                            id: format!("ar-{id}"),
                            layer: layer.clone(),
                            net_name: pad.net.clone(),
                            width,
                            x1: start.0,
                            y1: start.1,
                            x2: x,
                            y2: y,
                        };
                        if lands.iter().any(|(l, s)| {
                            *s && l.line_gap([start.0, start.1], [x, y], width)
                                < r.pad_track_clearance(false) + 0.001
                        }) {
                            continue;
                        }
                        let mut score = dist.hypot(tangent) + 0.3 * tangent.abs();
                        for v in &holes {
                            if via_hit(&t, v, r, 0.)
                                || (v.x - x).hypot(v.y - y)
                                    < ripup::via_spacing(
                                        r,
                                        (v.diameter, v.drill),
                                        (spec.diameter, spec.drill),
                                    )
                            {
                                score += 18.;
                            }
                        }
                        for u in &tracks {
                            if clashes(&t, u, r, 0.) || via_hit(u, &via, r, 0.) {
                                score += 2.5;
                            }
                        }
                        options.push((score, t, via));
                    }
                }
            }
        }
        options.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut tries: Vec<P> = vec![];
        // Try a different spatially distinct landing on successive passes.
        let mut skip = rank;
        for (_, t, v) in options {
            if progress.is_cancelled() {
                break;
            }
            if tries.iter().any(|&(x, y)| (x - v.x).hypot(y - v.y) < 1.) {
                continue;
            }
            tries.push((v.x, v.y));
            if tries.len() > 24 {
                break;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            fixed.board.traces.push(t.clone());
            fixed.board.vias.push(v.clone());
            if cleanup::physical_issue_fingerprints(&fixed, lib).is_subset(&baseline) {
                ans.push((vec![t], vec![v]));
                break;
            }
            fixed.board.traces.pop();
            fixed.board.vias.pop();
        }
    }
    ans
}
