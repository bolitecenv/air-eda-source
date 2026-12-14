//! Reclaim buried routing and reference copper from full-depth drills.
//! Work only on a donor. The merge takes a replacement stack together
//! with the connections it enables or leaves the original barrel alone.
use super::*;

pub(super) fn shorten(
    p: &mut Project,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nv: usize,
    progress: &ProgressReporter,
) -> usize {
    let layers = copper_layers(p.board.layer_count);
    let n = layers.len();
    let Some((lo, hi)) = p.design_rules.hdi_core(n) else {
        return 0;
    };
    let spec = ViaSpec::from_rules(&p.design_rules).with_stack(p);
    let mut changed = 0;
    let mut ids: BTreeSet<_> = p
        .board
        .vias
        .iter()
        .map(|v| v.id.clone())
        .chain(p.board.traces.iter().map(|t| t.id.clone()))
        .collect();
    for i in (nv..p.board.vias.len()).rev() {
        if progress.is_cancelled() {
            break;
        }
        let old = &p.board.vias[i];
        let Some(net) = old.net_name.as_deref() else {
            continue;
        };
        if !old.is_through()
            || !routes.iter().any(|r| r.name == net)
            || !bridge::unconstrained(p, net, fixed)
            || p.board.zones.iter().any(|z| z.net_name == net)
        {
            continue;
        }
        let mut used = BTreeSet::new();
        for t in p.board.traces.iter().filter(|t| {
            t.net_name == old.net_name && crate::common::connectivity::via_touches_trace(old, t)
        }) {
            if let Some(z) = layers.iter().position(|l| *l == t.layer) {
                used.insert(z);
            }
        }
        let (Some(&a), Some(&b)) = (used.first(), used.last()) else {
            continue;
        };
        if a == b || (a == 0 && b == n - 1) {
            continue;
        }
        let mut stack = vec![];
        let mut z = a;
        while z < b {
            let to = if (lo..hi).contains(&z) { hi } else { z + 1 };
            let Some((l, h, kind)) = transition(&p.design_rules, n, z, to) else {
                break;
            };
            if kind == ViaKind::Through {
                break;
            }
            let id = format!("{}-span-{l}-{h}", old.id);
            if !ids.insert(id.clone()) {
                break;
            }
            stack.push(via(id, net, (old.x, old.y), &layers, l, h, kind, spec));
            z = to;
        }
        if z < b || stack.is_empty() {
            continue;
        }
        if p.board.traces.iter().any(|t| {
            t.net_name == old.net_name
                && crate::common::connectivity::via_touches_trace(old, t)
                && !stack
                    .iter()
                    .any(|v| crate::common::connectivity::via_touches_trace(v, t))
        }) {
            continue;
        }
        p.board.vias.splice(i..=i, stack);
        changed += 1;
    }
    changed
}
