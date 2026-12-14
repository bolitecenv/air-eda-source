use super::*;
mod fanout;

// Keep the pad/retained copper raster separate from the current full
// occupancy. swap() temporarily turns generated copper into a cost overlay
// for a proposal. Always restore both rasters before testing another path.
struct Cache<'a> {
    m: Map<'a>,
    fixed: Vec<u16>,
    via: Vec<u16>,
}
impl<'a> Cache<'a> {
    fn new(m: Map<'a>) -> Self {
        Self {
            fixed: m.track.clone(),
            via: m.barrel.clone(),
            m,
        }
    }
    fn refresh(&mut self, p: &Project, nt: usize, nv: usize, ids: &HashMap<&str, u16>) {
        let m = &mut self.m;
        m.track.clone_from(&self.fixed);
        m.barrel.clone_from(&self.via);
        for t in &p.board.traces[nt..] {
            m.trace(t, ids[t.net_name.as_deref().unwrap()]);
        }
        for v in &p.board.vias[nv..] {
            m.hole(v, ids[v.net_name.as_deref().unwrap()]);
        }
    }
    fn swap(&mut self) {
        std::mem::swap(&mut self.fixed, &mut self.m.track);
        std::mem::swap(&mut self.via, &mut self.m.barrel);
    }
}

/// Costs and limits for one exchange pass. Relaxed paths exist only on a
/// scratch board. A committed checkpoint must pass independent physical DRC.
#[derive(Clone, Copy)]
pub(super) struct Tuning {
    pub pressure: u32,
    pub via_pressure: u32,
    pub via_cost: u32,
    pub surface: Option<u32>,
    pub margin: f64,
    reverse: bool,
    compact: bool,
    history: bool,
    plateau: bool,
    protect_vias: bool,
    wide: bool,
}
impl Tuning {
    pub(super) fn economical() -> Self {
        Self {
            via_cost: 600,
            surface: Some(0),
            ..Self::quick()
        }
    }
    fn quick() -> Self {
        Self {
            pressure: 85,
            via_pressure: 640,
            via_cost: 260,
            surface: None,
            margin: 0.,
            compact: true,
            reverse: false,
            history: false,
            plateau: false,
            protect_vias: false,
            wide: false,
        }
    }
    fn deep(pressure: u32, reverse: bool) -> Self {
        Self {
            pressure,
            wide: pressure >= 200,
            via_pressure: 7 * pressure,
            margin: 1e-5,
            reverse,
            compact: false,
            ..Self::quick()
        }
    }
}
fn clashes(t: &BoardTrace, u: &BoardTrace, r: &DesignRulesConfig, margin: f64) -> bool {
    t.layer == u.layer
        && t.net_name != u.net_name
        && segment_segment_distance((t.x1, t.y1), (t.x2, t.y2), (u.x1, u.y1), (u.x2, u.y2))
            < (t.width + u.width) / 2. + r.min_clearance + margin
}
fn via_hit(t: &BoardTrace, v: &BoardVia, r: &DesignRulesConfig, margin: f64) -> bool {
    t.net_name != v.net_name
        && v.connects_layer(&t.layer)
        && point_segment_distance(v.x, v.y, t.x1, t.y1, t.x2, t.y2)
            < (t.width + v.diameter_on(&t.layer)) / 2. + r.min_via_track_clearance + margin
}
fn displace(
    p: &mut Project,
    nt: usize,
    nv: usize,
    ts: Vec<BoardTrace>,
    vs: Vec<BoardVia>,
    tune: Tuning,
) -> Option<BTreeSet<String>> {
    let r = &p.design_rules;
    let margin = tune.margin;
    let mut victims = BTreeSet::new();
    let mut idx = 0;
    p.board.traces.retain(|t| {
        idx += 1;
        if idx <= nt {
            return true;
        }
        if ts.iter().any(|a| clashes(a, t, r, margin))
            || vs.iter().any(|v| via_hit(t, v, r, margin))
        {
            victims.insert(t.net_name.clone().unwrap());
            false
        } else {
            true
        }
    });
    idx = 0;
    let mut valid = true;
    p.board.vias.retain(|v| {
        idx += 1;
        if idx <= nv {
            return true;
        }
        let overlap = vs.iter().any(|w| {
            (w.x - v.x).hypot(w.y - v.y)
                < ripup::via_spacing(r, (v.diameter, v.drill), (w.diameter, w.drill)) + margin
        });
        if overlap && vs.first().is_some_and(|w| w.net_name == v.net_name) {
            valid = false;
        }
        if overlap || ts.iter().any(|a| via_hit(a, v, r, margin)) {
            if tune.protect_vias {
                valid = false;
                return true;
            }
            victims.insert(v.net_name.clone().unwrap());
            false
        } else {
            true
        }
    });
    if !valid || victims.len() > if tune.compact { 5 } else { 10 } {
        return None;
    }
    p.board.traces.extend(ts);
    p.board.vias.extend(vs);
    Some(victims)
}

pub(super) fn dense_pass(
    base: &Project,
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    pass: dense::Pass,
    progress: &ProgressReporter,
) -> Vec<BTreeSet<String>> {
    let mut changes = Vec::new();
    let (cell, reverse, protect_vias) = match pass {
        dense::Pass::Forward(cell) => (cell, false, true),
        dense::Pass::Reverse(cell) => (cell, true, true),
        dense::Pass::MoveVias(cell) => (cell, true, false),
    };
    let tune = Tuning {
        reverse,
        protect_vias,
        ..Tuning::quick()
    };
    exchange(base, p, lib, cell, tune, progress, Some(&mut changes));
    changes
}

fn exchange(
    base: &Project,
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    cell: f64,
    tune: Tuning,
    progress: &ProgressReporter,
    mut changes: Option<&mut Vec<BTreeSet<String>>>,
) {
    let before = board_connectivity(p, lib);
    let alt = tune.reverse;
    let dense_board = changes.is_some();

    let names = before.nets.iter().map(|n| n.net_name.clone()).collect();
    let (mut routes, _, _) = collect_net_routes(p, lib, Some(&names));
    for r in &mut routes {
        r.width = preferred_trace_width(p, &r.name, p.design_rules.min_track_width);
    }
    let ids: HashMap<_, _> = routes
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i as u16 + 1))
        .collect();
    let nt = base.board.traces.len();
    let nv = base.board.vias.len();
    let regions = resolved_copper_regions(p, lib);
    // Bound memory with a single common grid width. Boards with custom
    // per-net widths can still use the ordinary island search.
    if routes
        .iter()
        .any(|r| r.width != p.design_rules.min_track_width)
    {
        return;
    }
    if p.board.traces[nt..]
        .iter()
        .map(|t| t.net_name.as_deref())
        .chain(p.board.vias[nv..].iter().map(|v| v.net_name.as_deref()))
        .any(|n| n.is_none_or(|s| !ids.contains_key(s)))
    {
        return;
    }
    if routes.is_empty() || routes.len() >= BLOCK as usize {
        return;
    }
    let Some(mut m) = build(
        base,
        lib,
        &routes,
        p.design_rules.min_track_width,
        cell,
        &base.design_rules,
    ) else {
        return;
    };
    m.tuning = Some(tune);
    let via = m.via;
    let rules = m.rules;
    // Some imported NPTHs also have explicit pad geometry in copper DRC.
    for pad in resolve_board_pads(p, lib) {
        let land = pad.land();
        let (w, h) = land.world_half_extents();
        let vr = via.diameter / 2. + rules.min_via_pad_clearance;
        visit(
            &m.g,
            (land.x - w, land.y - h),
            (land.x + w, land.y + h),
            vr,
            |i, q| {
                if land.point_sdf(q.0, q.1) < vr + 1e-5 {
                    m.barrel[i] = BLOCK;
                }
            },
        );
    }

    let mut cache = Cache::new(m);
    let mut serial = p.board.traces.len() * 100;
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
    let mut next = |prefix: &str| loop {
        serial += 1;
        let key = format!("{prefix}-{serial}");
        if used.insert(key.clone()) {
            break key;
        }
    };
    let mut wins = 0;
    let mut probed = 0;
    let mut count = 0;
    let mut order: Vec<_> = routes.iter().collect();
    if dense_board {
        let lanes = dense::lanes(&routes);
        order.sort_by_key(|r| lanes.get(&r.name).copied().unwrap_or(usize::MAX));
    }
    for r in order {
        if dense_board && nets::is_power_net(&r.name) {
            continue;
        }
        if progress.is_cancelled() {
            return;
        }
        let net = &r.name;
        if !before.open_connections.iter().any(|c| c.net_name == *net) {
            continue;
        }
        let id = ids[net.as_str()];
        progress.report(|s| s.current_net.clone_from(net));
        cache.m.history.clear();
        let mut banned = BTreeSet::new();
        let mut fails = 0;
        let mut hints: Vec<usize> = Vec::new();
        loop {
            if progress.is_cancelled() {
                return;
            }
            let roots = pour_pad_components(p, lib, &regions, net);
            cache.refresh(p, nt, nv, &ids);
            cache.swap();
            let backup = cache.m.barrel.clone();
            let tb = cache.m.track.clone();
            for v in &p.board.vias[nv..] {
                if tune.protect_vias || v.net_name.as_ref() == Some(net) {
                    cache.m.hole(v, ids[v.net_name.as_deref().unwrap()]);
                }
            }
            let mut groups = endpoints(&cache.m, p, lib, net, id, &roots);
            for &i in &hints {
                cache.m.barrel[i] = BLOCK;
            }
            groups.sort_by_key(|a| Reverse(a.len()));
            let mut proposal = None;
            if alt && groups.len() == 2 {
                groups.reverse();
            }
            while groups.len() > 1 {
                let start = groups.pop().unwrap();
                if banned.contains(&start[0]) {
                    continue;
                }
                count += 1;
                if let Some((_, path)) = cache.m.solve(
                    id,
                    &start,
                    &groups,
                    if tune.compact {
                        300000
                    } else if tune.history && tune.wide {
                        2700000
                    } else if tune.history {
                        550000
                    } else {
                        1650000
                    },
                    Some((&cache.fixed, &cache.via)),
                ) {
                    if let Some(c) = emit(&cache.m, &path, net, r.width, &mut next) {
                        proposal = Some((start[0], c, path));
                        break;
                    }
                }
            }
            cache.m.track = tb;
            cache.m.barrel = backup;
            cache.swap();

            let Some((key, (ts, vs), path)) = proposal else {
                break;
            };
            banned.insert(key);
            let mut trial = p.clone();
            let Some(victims) = displace(&mut trial, nt, nv, ts, vs, tune) else {
                continue;
            };
            if dense_board && victims.iter().any(|n| nets::is_power_net(n)) {
                continue;
            }
            probed += 1;
            let mut todo: std::collections::VecDeque<_> = victims.into_iter().collect();
            let mut locked = BTreeSet::from([net.clone()]);
            let mut ok = true;
            let mut fail_net = None;
            let mut budget = if tune.compact {
                14
            } else if tune.history {
                22
            } else {
                30
            };
            while let Some(name) = todo.pop_front() {
                let other = ids[name.as_str()];
                let vr = &routes[other as usize - 1];
                let old = pour_pad_components(p, lib, &regions, &name);
                let mut restored = false;
                while budget > 0 {
                    if progress.is_cancelled() {
                        return;
                    }
                    let mut now = pour_pad_components(&trial, lib, &regions, &name);
                    if bridge::preserves_groups(&old.pads, &now.pads) {
                        restored = true;
                        break;
                    }
                    let Some((_, &orig)) = old.pads.iter().enumerate().find(|&(i, a)| {
                        old.pads
                            .iter()
                            .enumerate()
                            .any(|(j, b)| a == b && now.pads[i] != now.pads[j])
                    }) else {
                        break;
                    };
                    let keep: BTreeSet<_> = now
                        .pads
                        .iter()
                        .zip(&old.pads)
                        .filter_map(|(&u, &o)| (o == orig).then_some(u))
                        .collect();
                    for u in &mut now.pads {
                        if !keep.contains(u) {
                            *u = usize::MAX;
                        }
                    }
                    budget -= 1;
                    cache.refresh(&trial, nt, nv, &ids);
                    let m = &mut cache.m;
                    let mut targets = endpoints(m, &trial, lib, &name, other, &now);
                    if targets.len() < 2 {
                        break;
                    }
                    targets.sort_by_key(|a| Reverse(a.len()));
                    if alt && targets.len() == 2 {
                        targets.reverse();
                    }
                    let start = targets.pop().unwrap();
                    let path = if let Some((_, path)) = m.solve(
                        other,
                        &start,
                        &targets,
                        if tune.compact {
                            130000
                        } else if tune.history && tune.wide {
                            850000
                        } else {
                            360000
                        },
                        None,
                    ) {
                        path
                    } else {
                        if locked.len() >= if tune.compact { 6 } else { 12 } {
                            break;
                        }
                        cache.swap();
                        let m = &mut cache.m;
                        let original = m.track.clone();
                        let vb = m.barrel.clone();
                        for t in &trial.board.traces[nt..] {
                            if locked.contains(t.net_name.as_ref().unwrap()) {
                                m.trace(t, BLOCK);
                            }
                        }
                        for v in &trial.board.vias[nv..] {
                            let s = v.net_name.as_ref().unwrap();
                            if tune.protect_vias || locked.contains(s) || s == &name {
                                m.hole(v, ids[s.as_str()]);
                            }
                        }
                        let mut groups = endpoints(m, &trial, lib, &name, other, &now);
                        groups.sort_by_key(|a| Reverse(a.len()));
                        let path = if groups.len() >= 2 {
                            let a = groups.pop().unwrap();
                            m.solve(
                                other,
                                &a,
                                &groups,
                                if tune.compact {
                                    250000
                                } else if tune.history && tune.wide {
                                    1100000
                                } else if tune.history {
                                    320000
                                } else {
                                    650000
                                },
                                Some((&cache.fixed, &cache.via)),
                            )
                        } else {
                            None
                        };
                        m.track = original;
                        m.barrel = vb;
                        cache.swap();
                        let Some((_, path)) = path else { break };
                        path
                    };
                    let Some((ts, vs)) = emit(&cache.m, &path, &name, vr.width, &mut next) else {
                        break;
                    };
                    let Some(displaced) = displace(&mut trial, nt, nv, ts, vs, tune) else {
                        break;
                    };
                    if displaced
                        .iter()
                        .any(|v| locked.contains(v) || (dense_board && nets::is_power_net(v)))
                    {
                        break;
                    }
                    todo.extend(displaced);
                }
                if !restored {
                    fail_net = Some(name.clone());
                    ok = false;
                    break;
                }
                locked.insert(name);
            }
            if !ok && tune.plateau && locked.len() < 9 {
                let prev = board_connectivity(p, lib);
                let new = board_connectivity(&trial, lib);
                if new.open_connections.len() <= prev.open_connections.len() {
                    ok = true;
                }
            }
            if ok && dense_board && hdi::reservation::gaps(&trial) > 0 {
                ok = false;
            }
            if ok {
                *p = trial;
                if let Some(sets) = changes.as_deref_mut() {
                    // Each displaced net belongs to the same transaction as its
                    // blocker. Merge earlier transactions sharing any member.
                    sets.retain(|set| {
                        if set.is_disjoint(&locked) {
                            true
                        } else {
                            locked.extend(set.iter().cloned());
                            false
                        }
                    });
                    sets.push(locked);
                }
                wins += 1;
            } else if fails
                < if tune.compact {
                    2
                } else if tune.history {
                    6
                } else {
                    4
                }
            {
                let m = &mut cache.m;
                if tune.history {
                    let failing = fail_net.as_deref().map(|n| ids[n]);
                    for &u in &path {
                        if !free(m.track[u], id) || m.track[u] == 0 {
                            let bump = if Some(m.track[u]) == failing { 500 } else { 60 };
                            *m.history.entry(u).or_default() += bump;
                        }
                    }
                }
                for w in path.windows(2) {
                    if w[0] / m.n != w[1] / m.n {
                        let v = w[0] % m.n;
                        if tune.compact {
                            hints.push(v);
                        } else {
                            let (x, y) = m.pos(v);
                            visit(&m.g, (x, y), (x, y), m.g.cell * 1.5, |i, _| hints.push(i));
                        }
                    }
                }
                if tune.history || !hints.is_empty() {
                    banned.remove(&key);
                    fails += 1;
                }
            }
        }
    }
    tracing::debug!(wins, probed, count, cell, "island exchanges");
}

// Pursue a chain of displaced routes on a scratch board. Plane refills may
// temporarily undo earlier work, so retain a separate verified checkpoint.
pub(in crate::auto_router) fn finish(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    nv: usize,
    trials: usize,
    blank_prefix: Option<usize>,
    progress: &ProgressReporter,
) -> usize {
    if progress.is_cancelled() || trials < 2 || nt > p.board.traces.len() || nv > p.board.vias.len()
    {
        return 0;
    }
    let mut base = p.clone();
    base.board.traces.truncate(nt);
    base.board.vias.truncate(nv);
    let before = board_connectivity(p, lib);
    let mut best = before.open_connections.len();
    let exhaustive = trials == 8;
    if best == 0 {
        if exhaustive {
            cleanup::polish_completed(p, lib, nt, nv, progress);
        }
        return 0;
    }
    let baseline = cleanup::physical_issue_fingerprints(p, lib);
    let mut trial = p.clone();
    let mut rounds = 0;
    let mut plan = vec![
        (Tuning::quick(), vec![0.8, 0.6]),
        (Tuning::quick(), vec![0.5, 0.45, 0.4, 0.35]),
        (Tuning::deep(65, false), vec![0.65, 0.55]),
        (Tuning::deep(225, true), vec![0.75, 0.6, 0.5]),
    ];
    if p.board.layer_count > 4 {
        // Whole-board fine rasters become very large on deep stacks.
        plan.truncate(1);
        plan.push((Tuning::deep(65, false), vec![0.75]));
        plan.push((Tuning::deep(175, true), vec![0.82, 0.7]));
    }
    plan.push((
        Tuning {
            plateau: true,
            history: true,
            surface: Some(14),
            via_cost: 110,
            ..Tuning::deep(75, false)
        },
        vec![0.78, 0.72],
    ));
    plan.push((
        Tuning {
            plateau: true,
            history: true,
            surface: Some(0),
            via_cost: 490,
            ..Tuning::deep(138, true)
        },
        vec![0.85, 0.72, 0.66],
    ));
    // Search a wider area for long detours before breaking existing connections.
    if p.board.layer_count > 4 {
        for reverse in [false, true] {
            plan.push((
                Tuning {
                    history: true,
                    via_cost: 125,
                    surface: Some(12),
                    ..Tuning::deep(240, reverse)
                },
                vec![if reverse { 0.71 } else { 0.78 }],
            ));
        }
    }
    if best <= 4 {
        // In a nearly finished layout, moving a via can interrupt several
        // layers. Try a small trace exchange with all old holes blocked.
        plan.insert(
            0,
            (
                Tuning {
                    protect_vias: true,
                    history: true,
                    plateau: true,
                    via_cost: 130,
                    via_pressure: 1150,
                    surface: Some(10),
                    ..Tuning::deep(30, true)
                },
                vec![0.8],
            ),
        );
        plan.insert(0, (Tuning::quick(), vec![0.65]));
    }
    let trials = trials.min(plan.len() + 1);
    progress.report(|s| {
        let passes = plan
            .iter()
            .take(trials - 1)
            .map(|(_, p)| p.len())
            .sum::<usize>();
        s.total_steps = s.step + passes;
    });
    'passes: for (tune, pitches) in plan.into_iter().take(trials - 1) {
        rounds += 1;
        progress.report(|s| {
            s.trial = rounds + 1;
            s.trials = trials;
            s.message = "未接続を解消するため周辺の配線を再探索中…".into();
        });
        for pitch in pitches {
            if progress.is_cancelled() {
                break 'passes;
            }
            if tune.protect_vias {
                trial.clone_from(p);
            }
            exchange(&base, &mut trial, lib, pitch, tune, progress, None);
            if progress.is_cancelled() {
                break 'passes;
            }
            progress.report(|s| s.step += 1);
            let after = board_connectivity(&trial, lib);
            if after.open_connections.len() >= best {
                continue;
            }
            if before.nets.iter().any(|n| {
                !after.nets.iter().any(|a| {
                    a.net_name == n.net_name
                        && a.required_segments == n.required_segments
                        && a.connected_segments >= n.connected_segments
                })
            }) {
                continue;
            }
            if !cleanup::physical_issue_fingerprints(&trial, lib).is_subset(&baseline) {
                continue;
            }
            let fill = resolved_copper_regions(p, lib);
            let new_fill = resolved_copper_regions(&trial, lib);
            if p.board.zones.iter().any(|z| {
                !bridge::preserves_groups(
                    &pour_pad_components(p, lib, &fill, &z.net_name).pads,
                    &pour_pad_components(&trial, lib, &new_fill, &z.net_name).pads,
                )
            }) {
                continue;
            }
            best = after.open_connections.len();
            p.board.traces.clone_from(&trial.board.traces);
            p.board.vias.clone_from(&trial.board.vias);
            progress.report(|s| {
                s.routed = s.total_conns.saturating_sub(best);
                s.partial_traces = p.board.traces[nt..].to_vec();
                s.partial_vias = p.board.vias[nv..].to_vec();
            });
            if best == 0 {
                break 'passes;
            }
        }
    }
    let mut cleanup_start = nt;
    if exhaustive && (1..=16).contains(&best) && !progress.is_cancelled() {
        if let Some(stub_start) = blank_prefix {
            base.board.traces.truncate(stub_start);
            base.board.vias.clear();
        }
        let mut work = p.clone();
        rounds += fanout::refine(&base, &mut work, lib, progress);
        let after = board_connectivity(&work, lib);
        let left = after.open_connections.len();
        if left < best
            && !progress.is_cancelled()
            && cleanup::physical_issue_fingerprints(&work, lib).is_subset(&baseline)
        {
            let old = resolved_copper_regions(p, lib);
            let new = resolved_copper_regions(&work, lib);
            if before.nets.iter().all(|n| {
                after
                    .nets
                    .iter()
                    .any(|a| a.net_name == n.net_name && a.required_segments == n.required_segments)
                    && bridge::preserves_groups(
                        &pour_pad_components(p, lib, &old, &n.net_name).pads,
                        &pour_pad_components(&work, lib, &new, &n.net_name).pads,
                    )
            }) {
                best = left;
                cleanup_start = base.board.traces.len();
                *p = work;
                progress.report(|s| {
                    s.routed = s.total_conns.saturating_sub(best);
                    s.partial_traces = p.board.traces[cleanup_start..].to_vec();
                    s.partial_vias = p.board.vias[base.board.vias.len()..].to_vec();
                });
            }
        }
    }
    if best < before.open_connections.len() && !progress.is_cancelled() {
        // Exchanges bypassed the normal chain simplifier. Only the generated
        // suffix can change. Recheck both connectivity and physical rules.
        let eligible = p.board.traces[cleanup_start..]
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let traces = cleanup::cleanup_routes(p, lib, &eligible, &BTreeSet::new());
        let mut clean = p.clone();
        clean.board.traces = traces;
        let old = resolved_copper_regions(p, lib);
        let new = resolved_copper_regions(&clean, lib);
        if !progress.is_cancelled()
            && board_connectivity(&clean, lib).open_connections.len() <= best
            && cleanup::physical_issue_fingerprints(&clean, lib).is_subset(&baseline)
            && before.nets.iter().all(|n| {
                bridge::preserves_groups(
                    &pour_pad_components(p, lib, &old, &n.net_name).pads,
                    &pour_pad_components(&clean, lib, &new, &n.net_name).pads,
                )
            })
        {
            p.board.traces = clean.board.traces;
        }
    }
    if exhaustive && best == 0 {
        cleanup::polish_completed(p, lib, cleanup_start, base.board.vias.len(), progress);
    }
    rounds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, name: &str, layer: &str) -> BoardTrace {
        BoardTrace {
            bulge: 0.0,
            id: id.into(),
            net_name: Some(name.into()),
            layer: layer.into(),
            x1: 2.,
            y1: 1.,
            x2: 2.,
            y2: 19.,
            width: 1.6,
        }
    }

    #[test]
    fn displaces_only_conflicting_generated_copper() {
        let mut p = Project::default();
        let front = "front_copper";
        p.board.traces = vec![
            track("fixed", "b", front),
            track("same", "a", front),
            track("victim", "b", front),
            track("opposite", "c", "back_copper"),
        ];
        let mut cross = track("proposal", "a", front);
        cross.x1 = 0.;
        cross.x2 = 10.;
        cross.y1 = 10.;
        cross.y2 = 10.;
        let names = displace(&mut p, 1, 0, vec![cross], vec![], Tuning::quick()).unwrap();
        assert_eq!(names, BTreeSet::from(["b".to_owned()]));
        assert_eq!(
            p.board
                .traces
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            ["fixed", "same", "opposite", "proposal"]
        );
    }

    #[test]
    fn duplicate_holes_in_one_net_reject_the_scratch_move() {
        let mut p = Project::default();
        let v = BoardVia {
            id: "old".into(),
            net_name: Some("a".into()),
            x: 1.,
            y: 1.,
            diameter: 6.,
            drill: 3.,
            stack: None,
        };
        p.board.vias.push(v.clone());
        let mut trial = p.clone();
        let new = BoardVia {
            id: "new".into(),
            ..v
        };
        assert!(displace(&mut trial, 0, 0, vec![], vec![new], Tuning::quick()).is_none());
        assert_eq!(p.board.vias[0].id, "old");
    }

    #[test]
    fn protected_barrel_blocks_a_foreign_track_on_a_scratch_board() {
        let mut p = Project::default();
        p.board.vias.push(BoardVia {
            id: "barrel".into(),
            net_name: Some("a".into()),
            x: 2.,
            y: 10.,
            diameter: 6.,
            drill: 3.,
            stack: None,
        });
        let tune = Tuning {
            protect_vias: true,
            ..Tuning::quick()
        };
        assert!(displace(
            &mut p,
            0,
            0,
            vec![track("cross", "b", "back_copper")],
            vec![],
            tune
        )
        .is_none());
        assert_eq!(p.board.vias.len(), 1);
        assert!(p.board.traces.is_empty());
    }

    #[test]
    fn cancelled_repairs_leave_original_copper_untouched() {
        let mut p = Project::default();
        p.board
            .traces
            .push(track("retained", "test", "front_copper"));
        let progress = ProgressReporter::new(None, String::new()).with_cancel(std::sync::Arc::new(
            std::sync::atomic::AtomicBool::new(true),
        ));
        assert_eq!(finish(&mut p, &HashMap::new(), 1, 0, 8, None, &progress), 0);
        assert_eq!(p.board.traces.len(), 1);
        assert_eq!(p.board.traces[0].id, "retained");
    }
}
