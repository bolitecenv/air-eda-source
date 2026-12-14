//! Rebuild the blockers of one stack at a time. Unlike a surface-only
//! neighbourhood, include traces crossing the inner landing of the laser.
use super::*;
use crate::common::footprint::PadLayer;

#[allow(clippy::too_many_arguments)]
pub(in crate::auto_router::islands::hdi) fn run(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    let layers = copper_layers(p.board.layer_count);
    let Some((steps, _)) = p.design_rules.hdi_core(layers.len()) else {
        return;
    };
    let before = board_connectivity(p, lib);
    let (_, _, movable) = cluster::neighborhood(p, routes, fixed, nt, nv, &before);
    let mut requests = BTreeSet::new();
    for r in routes {
        let name = &r.name;
        if !bridge::unconstrained(p, name, fixed) || r.anchors.len() > 12 {
            continue;
        }
        for c in before
            .open_connections
            .iter()
            .filter(|c| &c.net_name == name)
        {
            for a in r
                .anchors
                .iter()
                .filter(|a| a.label == c.from || a.label == c.to)
            {
                if a.layer == PadLayer::Both || a.pw.max(a.ph) > 8. {
                    continue;
                }
                let span = if a.layer == PadLayer::Back {
                    &layers[layers.len() - 1 - steps..]
                } else {
                    &layers[..=steps]
                };
                let mut hits = BTreeSet::new();
                let radius = 1.25_f64.max(r.width / 2.) + p.design_rules.via_trace_gap(2.5, 1.);
                for t in &p.board.traces[nt..] {
                    if span.contains(&t.layer)
                        && point_segment_distance(a.x, a.y, t.x1, t.y1, t.x2, t.y2)
                            < radius + t.width / 2. + 1.
                    {
                        if let Some(n) = t.net_name.as_ref().filter(|n| movable.contains(*n)) {
                            hits.insert(n.clone());
                        }
                    }
                }
                for v in &p.board.vias[nv..] {
                    if (a.x - v.x).hypot(a.y - v.y) < radius + v.max_diameter() / 2. + 1.
                        && span.iter().any(|l| v.connects_layer(l))
                    {
                        if let Some(n) = v.net_name.as_ref().filter(|n| movable.contains(*n)) {
                            hits.insert(n.clone());
                        }
                    }
                }
                if (1..=3).contains(&hits.len()) {
                    requests.insert((hits.len(), name.clone(), hits));
                }
            }
        }
    }
    let corridors = reservation::corridors(p, &layers);
    for (_, target, blockers) in requests.into_iter().take(24) {
        if progress.is_cancelled() {
            return;
        }
        let count = |q: &Project| {
            board_connectivity(q, lib)
                .open_connections
                .iter()
                .filter(|c| c.net_name == target)
                .count()
        };
        let old = count(p);
        if old == 0 {
            continue;
        }
        let priority = BTreeSet::from([target.clone()]);
        let names = priority.union(&blockers).cloned().collect();
        let (mut batch, _, _) = collect_net_routes(p, lib, Some(&names));
        for r in &mut batch {
            if let Some(old) = routes.iter().find(|old| old.name == r.name) {
                r.width = old.width;
            }
        }
        let pins = batch
            .iter()
            .flat_map(|r| r.anchors.iter().map(|a| a.label.as_str()))
            .collect();
        let mut q = p.clone();
        cluster::remove(&mut q, nt, nv, &blockers);
        let (tr, start) = (q.board.traces.len(), q.board.vias.len());
        fanout_depth(
            &mut q,
            lib,
            &priority,
            &pins,
            3,
            progress,
            &corridors,
            Some(steps),
        );
        fanout_depth(
            &mut q,
            lib,
            &blockers,
            &pins,
            3,
            progress,
            &corridors,
            Some(steps),
        );
        let end = q.board.vias.len();
        connect_tuned(
            &mut q,
            lib,
            &batch,
            fixed,
            0.32,
            true,
            progress,
            Some(exchange::Tuning::economical()),
            &corridors,
            Some(&priority),
        );
        if progress.is_cancelled() {
            return;
        }
        if count(&q) >= old {
            continue;
        }
        let regions = resolved_copper_regions(&q, lib);
        prune(&mut q, start, end, &regions);
        cluster::fresh_ids(p, &mut q, tr, start, "swap");
        finish(&mut q, lib, tr, progress);
        // Transfer resolves overlap dependencies as an atomic set, validates
        // connectivity, then caps new vias and short opposite turns.
        transplant(p, &q, lib, routes, fixed, nt, nv, nt, progress);
    }
}
