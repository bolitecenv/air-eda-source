mod exchange_local;
pub(super) use exchange_local::run as exchange_local_routes;
mod access;
mod rescue;
mod shove;
use super::*;
pub(super) use rescue::{ground, polish, run as refine};
pub(super) use shove::bend;

// Try shorter stacks before moving signal routes. Dependencies pick out
// just the replacements required to release a plane tap or a BGA escape.
pub(super) fn reclaim(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    let mut donor = p.clone();
    let changed = spans::shorten(&mut donor, routes, fixed, nv, progress);
    if progress.is_cancelled() {
        return;
    }
    taps::run(&mut donor, lib, routes, fixed, nt, progress);
    transplant(p, &donor, lib, routes, fixed, nt, nv, nt, progress);
    if changed == 0 || progress.is_cancelled() {
        return;
    }
    access::run(&mut donor, lib, routes, fixed, nt, progress);
    access::signal(&mut donor, lib, routes, fixed, nt, progress);
    transplant(p, &donor, lib, routes, fixed, nt, nv, nt, progress);
}

// Overlay the two generated suffixes once. A donor route can only be
// transplanted if every recipient net it collides with moves with it.
fn dependencies(
    p: &Project,
    donor: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    nt: usize,
    nv: usize,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut overlay = p.clone();
    let (tr, via) = (p.board.traces.len(), p.board.vias.len());
    overlay
        .board
        .traces
        .extend_from_slice(&donor.board.traces[nt..]);
    overlay
        .board
        .vias
        .extend_from_slice(&donor.board.vias[nv..]);
    cluster::fresh_ids(p, &mut overlay, tr, via, "merge");
    let added: BTreeSet<_> = overlay.board.traces[tr..]
        .iter()
        .map(|t| &t.id)
        .chain(overlay.board.vias[via..].iter().map(|v| &v.id))
        .collect();
    let mut graph = BTreeMap::<_, BTreeSet<_>>::new();
    for issue in board_copper_drc_uncapped(&overlay, lib) {
        let Some(c) = issue.detail.and_then(|d| d.collision) else {
            continue;
        };
        let (mut a, mut b) = (c.subject, c.other);
        let new = |id: &Option<String>| id.as_ref().is_some_and(|i| added.contains(i));
        if new(&b.id) {
            std::mem::swap(&mut a, &mut b);
        }
        if new(&a.id) && !new(&b.id) && a.net_name != b.net_name {
            if let (Some(n), Some(m)) = (a.net_name, b.net_name) {
                graph.entry(n).or_default().insert(m);
            }
        }
    }
    graph
}
fn closure(
    root: &str,
    graph: &BTreeMap<String, BTreeSet<String>>,
    eligible: &BTreeSet<String>,
) -> Option<BTreeSet<String>> {
    let mut todo = vec![root.to_owned()];
    let mut bundle = BTreeSet::new();
    while let Some(n) = todo.pop() {
        if !eligible.contains(&n) {
            return None;
        }
        if bundle.insert(n.clone()) {
            if let Some(edges) = graph.get(&n) {
                todo.extend(edges.iter().cloned());
            }
        }
    }
    Some(bundle)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn transplant(
    p: &mut Project,
    donor: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    pair_start: usize,
    progress: &ProgressReporter,
) {
    transfer(
        p, donor, lib, routes, fixed, nt, nv, pair_start, progress, false,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn transfer(
    p: &mut Project,
    donor: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    pair_start: usize,
    progress: &ProgressReporter,
    allow_pairs: bool,
) {
    let before = board_connectivity(p, lib);
    let other = board_connectivity(donor, lib);
    // Add the two polarities as a single dependency cycle. A donor
    // may never replace a pre-existing trace or an incomplete pair.
    let mut mates = BTreeMap::new();
    if allow_pairs {
        for pair in &p.board.diff_pair_constraints {
            let names = [&pair.plus_net, &pair.minus_net];
            if names.iter().all(|&n| {
                !fixed.contains(n)
                    && routes.iter().any(|r| &r.name == n)
                    && !p.board.power_paths.iter().any(|path| path.nets.contains(n))
                    && !p
                        .board
                        .traces
                        .iter()
                        .any(|t| t.net_name.as_ref() == Some(n))
                    && !p.board.vias.iter().any(|v| v.net_name.as_ref() == Some(n))
                    && donor.board.traces[nt..]
                        .iter()
                        .any(|t| t.net_name.as_ref() == Some(n))
                    && before.open_connections.iter().any(|c| &c.net_name == n)
                    && !other.open_connections.iter().any(|c| &c.net_name == n)
            }) {
                mates.insert(pair.plus_net.clone(), pair.minus_net.clone());
                mates.insert(pair.minus_net.clone(), pair.plus_net.clone());
            }
        }
    }
    let mut eligible = BTreeSet::new();
    let mut roots = vec![];
    for r in routes {
        let n = &r.name;
        if !mates.contains_key(n) && !bridge::unconstrained(p, n, fixed) {
            continue;
        }
        let count = |s: &crate::common::connectivity::BoardConnectivity| {
            s.open_connections
                .iter()
                .filter(|c| &c.net_name == n)
                .count()
        };
        let (a, b) = (count(&before), count(&other));
        if b > a {
            continue;
        }
        eligible.insert(n.clone());
        if a > b || cluster::quality(donor, n).improves(&cluster::quality(p, n)) {
            roots.push((Reverse(a - b), n));
        }
    }
    if roots.is_empty() || progress.is_cancelled() {
        return;
    }
    let mut graph = if nt == p.board.traces.len() && nv == p.board.vias.len() {
        BTreeMap::new()
    } else {
        dependencies(p, donor, lib, nt, nv)
    };
    for (a, b) in &mates {
        graph.entry(a.clone()).or_default().insert(b.clone());
    }
    roots.sort();
    let mut choices = Vec::new();
    for (_, n) in roots {
        if let Some(bundle) = closure(n, &graph, &eligible) {
            choices.push(bundle);
        }
    }
    if choices.is_empty() || progress.is_cancelled() {
        return;
    }
    let baseline = routing_issues(p, lib);
    let mut batches = vec![choices.as_slice()];
    let mut taken = BTreeSet::new();
    while let Some(batch) = batches.pop() {
        if batch.is_empty() || progress.is_cancelled() {
            return;
        }
        let names: BTreeSet<String> = batch
            .iter()
            .flatten()
            .filter(|n| !taken.contains(*n))
            .cloned()
            .collect();
        if names.is_empty() {
            continue;
        }
        let mut trial = p.clone();
        cluster::remove(&mut trial, nt, nv, &names);
        let (tr, via) = (trial.board.traces.len(), trial.board.vias.len());
        let keep = |n: &Option<String>| n.as_ref().is_some_and(|n| names.contains(n));
        trial.board.traces.extend(
            donor.board.traces[nt..]
                .iter()
                .filter(|t| keep(&t.net_name))
                .cloned(),
        );
        trial.board.vias.extend(
            donor.board.vias[nv..]
                .iter()
                .filter(|v| keep(&v.net_name))
                .cloned(),
        );
        cluster::fresh_ids(p, &mut trial, tr, via, "merge");
        let old = resolved_copper_regions(p, lib);
        let new = resolved_copper_regions(&trial, lib);
        let valid = reservation::gaps(&trial) <= reservation::gaps(p)
            && names.iter().all(|n| {
                bridge::preserves_groups(
                    &pour_pad_components(p, lib, &old, n).pads,
                    &pour_pad_components(&trial, lib, &new, n).pads,
                )
            })
            && preserves_planes(p, &trial, lib)
            && routing_issues(&trial, lib).is_subset(&baseline)
            && reservation::supported(&trial, lib, pair_start);
        if valid {
            let a = board_connectivity(p, lib).open_connections.len();
            let b = board_connectivity(&trial, lib).open_connections.len();
            let gain = a.saturating_sub(b);
            let (j, k) = (cluster::jogs(p), cluster::jogs(&trial));
            let (v, w) = (p.board.vias.len(), trial.board.vias.len());
            // At equal completion require a strict Pareto improvement.
            // Allow one short bend per new connection and a stack at each end.
            let added_pairs = names.iter().filter(|n| mates.contains_key(*n)).count() / 2;
            if b <= a
                && k <= j + gain + 4 * added_pairs
                && w <= v + 6 * gain
                && (gain > 0 || k < j || w < v)
            {
                *p = trial;
                taken.extend(names);
                continue;
            }
        }
        if batch.len() > 1 {
            let (a, b) = batch.split_at(batch.len() / 2);
            batches.extend([b, a]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn combine(
    p: &mut Project,
    donor: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    transplant(p, donor, lib, routes, fixed, nt, nv, nt, progress);
    let other = board_connectivity(donor, lib);
    let priority: BTreeSet<_> = board_connectivity(p, lib)
        .open_connections
        .iter()
        .filter(|c| {
            !other
                .open_connections
                .iter()
                .any(|a| a.net_name == c.net_name)
        })
        .map(|c| c.net_name.clone())
        .collect();
    if priority.is_empty() || progress.is_cancelled() {
        return;
    }
    let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
    // Focus fine grids around the terminals. A full-board raster at this
    // resolution can exceed the map limit on a ten-layer board.
    for (cell, local) in [
        (0.25, Some(&priority)),
        (0.2, Some(&priority)),
        (0.47, None),
    ] {
        if progress.is_cancelled() {
            return;
        }
        retry_open(p, lib, routes, fixed, nt, progress, cell, local);
    }
    // Rebuild short, jagged two-pin routes together. Only improvements
    // that can coexist with every surviving net will be transferred.
    let mut trial = p.clone();
    let mut blocked = fixed.clone();
    let mut names = BTreeSet::new();
    for r in routes {
        if r.anchors.len() == 2
            && bridge::unconstrained(p, &r.name, fixed)
            && cluster::jog_count(p, &r.name) > 0
        {
            names.insert(r.name.clone());
        } else {
            blocked.insert(r.name.clone());
        }
    }
    if names.is_empty() || progress.is_cancelled() {
        return;
    }
    cluster::remove(&mut trial, nt, nv, &names);
    let (tr, start) = (trial.board.traces.len(), trial.board.vias.len());
    let pins = routes
        .iter()
        .filter(|r| names.contains(&r.name))
        .flat_map(|r| r.anchors.iter().map(|a| a.label.as_str()))
        .collect();
    fanout(&mut trial, lib, &names, &pins, 3, progress, &corridors);
    let end = trial.board.vias.len();
    connect_tuned(
        &mut trial,
        lib,
        routes,
        &blocked,
        0.32,
        true,
        progress,
        Some(exchange::Tuning::economical()),
        &corridors,
        Some(&priority),
    );
    let fill = resolved_copper_regions(&trial, lib);
    prune(&mut trial, start, end, &fill);
    finish(&mut trial, lib, tr, progress);
    transplant(p, &trial, lib, routes, &blocked, nt, nv, nt, progress);
}

#[allow(clippy::too_many_arguments)]
fn retry_open(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
    cell: f64,
    local: Option<&BTreeSet<String>>,
) {
    let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
    let mut trial = p.clone();
    let before = board_connectivity(p, lib);
    let pins = before
        .open_connections
        .iter()
        .flat_map(|c| [c.from.as_str(), c.to.as_str()])
        .collect();
    let names = before
        .open_connections
        .iter()
        .filter(|c| {
            routes.iter().any(|r| r.name == c.net_name)
                && bridge::unconstrained(p, &c.net_name, fixed)
        })
        .map(|c| c.net_name.clone())
        .collect();
    let (tr, start) = (p.board.traces.len(), p.board.vias.len());
    fanout(&mut trial, lib, &names, &pins, 3, progress, &corridors);
    let end = trial.board.vias.len();
    let gain = connect_tuned(
        &mut trial,
        lib,
        routes,
        fixed,
        cell,
        true,
        progress,
        Some(exchange::Tuning::economical()),
        &corridors,
        local,
    );
    if gain == 0 {
        return;
    }
    let fill = resolved_copper_regions(&trial, lib);
    prune(&mut trial, start, end, &fill);
    finish(&mut trial, lib, tr, progress);
    transplant(p, &trial, lib, routes, fixed, tr, start, nt, progress);
}

// The last signal detours can expose another island on a power rail.
// Keep completed two-pin routes fixed. Each repeat must reduce the
// global number of missing connections, including after plane refill.
fn close_branches(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
) {
    if progress.is_cancelled() {
        return;
    }
    let mut block = fixed.clone();
    block.extend(
        routes
            .iter()
            .filter(|r| r.anchors.len() <= 2)
            .map(|r| r.name.clone()),
    );
    let mut remaining = board_connectivity(p, lib).open_connections.len();
    while remaining > 0 && !progress.is_cancelled() {
        retry_open(
            p,
            lib,
            routes,
            &block,
            nt,
            progress,
            0.25,
            Some(&BTreeSet::new()),
        );
        let next = board_connectivity(p, lib).open_connections.len();
        if next >= remaining {
            break;
        }
        remaining = next;
    }
}
pub(super) fn finish(
    trial: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    tr: usize,
    progress: &ProgressReporter,
) {
    for run in [cleanup::settle_hdi, cleanup::smooth_hdi] {
        run(trial, lib, tr, progress);
        let edits = trial.board.traces.split_off(tr);
        trial
            .board
            .traces
            .extend(edits.into_iter().filter(|t| t.net_name.is_some()));
    }
}

pub(super) fn initial(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
    plan: &escape::Plan,
) -> Option<Project> {
    let batch = plan.names();
    guided(p, lib, routes, fixed, progress, plan, &batch, 0.5, None)
}

// The planned first pass and the later retries share the same fanout
// assignments. Recheck all hard obstacles on the current board.
#[allow(clippy::too_many_arguments)]
fn guided(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
    plan: &escape::Plan,
    batch: &BTreeSet<String>,
    cell: f64,
    priority: Option<&BTreeSet<String>>,
) -> Option<Project> {
    if batch.is_empty() || progress.is_cancelled() {
        return None;
    }
    let mut blocked = fixed.clone();
    blocked.extend(
        routes
            .iter()
            .map(|r| &r.name)
            .filter(|n| !batch.contains(*n))
            .cloned(),
    );
    let mut trial = p.clone();
    let (tr, start) = (trial.board.traces.len(), trial.board.vias.len());
    let corridors = reservation::corridors(p, &copper_layers(p.board.layer_count));
    plan.launch(&mut trial, lib, batch, progress, &corridors);
    let end = trial.board.vias.len();
    let gain = connect_guided(
        &mut trial,
        lib,
        routes,
        &blocked,
        cell,
        true,
        progress,
        Some(exchange::Tuning::economical()),
        &corridors,
        priority,
        Some(plan),
    );
    if gain == 0 || progress.is_cancelled() {
        return None;
    }
    let regions = resolved_copper_regions(&trial, lib);
    prune(&mut trial, start, end, &regions);
    finish(&mut trial, lib, tr, progress);
    Some(trial)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn integrate(
    p: &mut Project,
    first: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
    plan: &escape::Plan,
) {
    if progress.is_cancelled() {
        return;
    }
    let names = plan.names();
    let mut mask = fixed.clone();
    mask.extend(
        routes
            .iter()
            .map(|r| &r.name)
            .filter(|n| !names.contains(*n))
            .cloned(),
    );
    transplant(p, first, lib, routes, &mask, nt, nv, nt, progress);
    // Local fine grids can reach planes between balls where a whole-board
    // raster of the same resolution would exceed the allocation limit.
    for &window in &plan.windows {
        rescue::reach(
            p,
            lib,
            routes,
            fixed,
            nt,
            progress,
            Some((window, 0.2)),
            false,
        );
    }
    // Retry the package around surviving foreign copper, then prioritize
    // previously blocked terminals on local grids.
    for local in [false, true] {
        if progress.is_cancelled() {
            return;
        }
        let state = board_connectivity(p, lib);
        let open: BTreeSet<_> = state
            .open_connections
            .iter()
            .map(|c| c.net_name.clone())
            .collect();
        let mut batch = names.clone();
        if local {
            let (blockers, _, _) = cluster::neighborhood(p, routes, fixed, nt, nv, &state);
            batch.retain(|n| {
                open.contains(n) || blockers.contains(n) || cluster::jog_count(p, n) > 0
            });
        }
        let mut base = p.clone();
        cluster::remove(&mut base, nt, nv, &batch);
        let cell = if local { 0.3 } else { 0.45 };
        if let Some(trial) = guided(
            &base,
            lib,
            routes,
            fixed,
            progress,
            plan,
            &batch,
            cell,
            local.then_some(&open),
        ) {
            transplant(p, &trial, lib, routes, &mask, nt, nv, nt, progress);
        }
    }
    rescue::polish(p, lib, routes, fixed, nt, nv, progress);
    if !progress.is_cancelled()
        && routes.len() < BLOCK as usize - 1
        && !board_connectivity(p, lib).open_connections.is_empty()
    {
        progress.report(|s| s.message = "BGAの未接続端子と周辺配線を再探索中…".into());
        access::run(p, lib, routes, fixed, nt, progress);
        shove::run(p, lib, routes, fixed, nt, progress);
        access::signal(p, lib, routes, fixed, nt, progress);
        rescue::polish(p, lib, routes, fixed, nt, nv, progress);
        close_branches(p, lib, routes, fixed, nt, progress);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dependencies_are_atomic_even_with_cycles() {
        let graph = BTreeMap::from([
            ("A".into(), BTreeSet::from(["B".into()])),
            ("B".into(), BTreeSet::from(["C".into(), "A".into()])),
        ]);
        let mut movable = BTreeSet::from(["A".to_string(), "B".to_string()]);
        assert!(closure("A", &graph, &movable).is_none());
        movable.insert("C".into());
        assert_eq!(closure("A", &graph, &movable), Some(movable));
    }
}
