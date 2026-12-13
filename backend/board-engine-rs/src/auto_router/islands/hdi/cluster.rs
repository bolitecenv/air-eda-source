//! Negotiate space on a scratch board. Keep the caller's copper and the
//! original pad partitions, even when a route connects only part of a net.
use super::*;

#[derive(Default, Debug, PartialEq, Eq)]
struct Quality {
    vias: usize,
    jogs: usize,
    sharp: usize,
    length: u64,
}
fn quality(p: &Project, net: &str) -> Quality {
    let mut q = Quality {
        vias: p
            .board
            .vias
            .iter()
            .filter(|v| v.net_name.as_deref() == Some(net))
            .count(),
        ..Default::default()
    };
    let mut dirs = HashMap::new();
    let mut legs = vec![];
    for t in p
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.as_deref() == Some(net))
    {
        let key = |x: f64, y: f64| (&t.layer, (x * 1e6).round() as i64, (y * 1e6).round() as i64);
        let (a, b) = (key(t.x1, t.y1), key(t.x2, t.y2));
        let (x, y) = (t.x2 - t.x1, t.y2 - t.y1);
        let l = x.hypot(y);
        if l < 1e-6 {
            continue;
        }
        q.length += (l * 1000.).round() as u64;
        dirs.entry(a).or_insert_with(Vec::new).push((x / l, y / l));
        dirs.entry(b)
            .or_insert_with(Vec::new)
            .push((-x / l, -y / l));
        if l <= 10. + 1e-6 {
            legs.push((a, b, x / l, y / l));
        }
    }
    for v in dirs.values() {
        if let [a, b] = v.as_slice() {
            q.sharp += usize::from(a.0 * b.0 + a.1 * b.1 >= -1e-8);
        }
    }
    for (a, b, x, y) in legs {
        let side = |v: &[P]| v.iter().map(|(u, w)| x * w - y * u).sum::<f64>();
        let (l, r) = (&dirs[&a], &dirs[&b]);
        q.jogs += usize::from(l.len() == 2 && r.len() == 2 && side(l) * side(r) < -1e-8);
    }
    q
}
impl Quality {
    fn improves(&self, old: &Self) -> bool {
        self.vias <= old.vias
            && self.jogs <= old.jogs
            && self.sharp <= old.sharp
            && (self.vias < old.vias || self.jogs < old.jogs)
            && self.length <= old.length + 10000 * (old.vias - self.vias) as u64
    }
}

fn remove(p: &mut Project, nt: usize, nv: usize, names: &BTreeSet<String>) {
    let mut i = 0;
    p.board.traces.retain(|t| {
        i += 1;
        i <= nt || t.net_name.as_ref().is_none_or(|n| !names.contains(n))
    });
    i = 0;
    p.board.vias.retain(|v| {
        i += 1;
        i <= nv || v.net_name.as_ref().is_none_or(|n| !names.contains(n))
    });
}

// Re-run point-to-point blockers together with the open connections. Try
// the complete exchange first, then smaller batches when old copper conflicts.
pub(super) fn retry(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
) {
    let before = board_connectivity(p, lib);
    let open: BTreeSet<_> = before
        .open_connections
        .iter()
        .map(|c| c.net_name.as_str())
        .collect();
    let mut ripped = BTreeSet::new();
    let mut names = BTreeSet::new();
    for r in routes {
        if !bridge::unconstrained(p, &r.name, fixed) {
            continue;
        }
        if open.contains(r.name.as_str()) {
            names.insert(r.name.clone());
        } else if r.anchors.len() == 2 {
            let q = quality(p, &r.name);
            if q.vias >= 2 || q.jogs > 0 {
                ripped.insert(r.name.clone());
                names.insert(r.name.clone());
            }
        }
    }
    if ripped.is_empty() || progress.is_cancelled() {
        return;
    }
    let mut alt = p.clone();
    remove(&mut alt, nt, nv, &ripped);
    let (mut batch, _, _) = collect_net_routes(&alt, lib, Some(&names));
    for r in &mut batch {
        if let Some(old) = routes.iter().find(|a| a.name == r.name) {
            r.width = old.width;
        }
    }
    let gaps = board_connectivity(&alt, lib);
    let pins = gaps
        .open_connections
        .iter()
        .flat_map(|c| [c.from.as_str(), c.to.as_str()])
        .collect();
    let start = alt.board.vias.len();
    let tr = alt.board.traces.len();
    let terminals = names.difference(&ripped).cloned().collect();
    fanout(&mut alt, lib, &terminals, &pins, 3, progress);
    let end = alt.board.vias.len();
    progress.report(|s| {
        s.total_steps += batch.len();
        s.message = "複数ネットの配線候補を比較中…".into();
    });
    connect_tuned(
        &mut alt,
        lib,
        &batch,
        fixed,
        0.45,
        true,
        progress,
        Some(exchange::Tuning::economical()),
    );
    if progress.is_cancelled() {
        return;
    }
    let regions = resolved_copper_regions(&alt, lib);
    prune(&mut alt, start, end, &regions);
    // Prevent reuse of a retired ID when another net rolls back.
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
    let mut serial = 0;
    for id in alt.board.traces[tr..]
        .iter_mut()
        .map(|t| &mut t.id)
        .chain(alt.board.vias[start..].iter_mut().map(|v| &mut v.id))
    {
        let prefix = if id.starts_with("arv-") { "arv" } else { "ar" };
        loop {
            serial += 1;
            *id = format!("{prefix}-cluster-{serial}");
            if used.insert(id.clone()) {
                break;
            }
        }
    }
    let after = board_connectivity(&alt, lib);
    let mut selected = vec![];
    for n in names {
        let count = |state: &crate::common::connectivity::BoardConnectivity| {
            state
                .open_connections
                .iter()
                .filter(|c| c.net_name == n)
                .count()
        };
        let gain = count(&before).cmp(&count(&after));
        if gain.is_gt()
            || (gain.is_eq() && ripped.contains(&n) && quality(&alt, &n).improves(&quality(p, &n)))
        {
            selected.push(n);
        }
    }
    let baseline = board_copper_drc_uncapped(p, lib)
        .into_iter()
        .map(|x| (x.code, x.message))
        .collect::<BTreeSet<_>>();
    let mut best = p.clone();
    let mut groups = vec![selected.as_slice()];
    while let Some(part) = groups.pop() {
        if progress.is_cancelled() {
            return;
        }
        if part.is_empty() {
            continue;
        }
        let set = part.iter().cloned().collect();
        let mut trial = best.clone();
        remove(&mut trial, nt, nv, &set);
        let keep = |n: &Option<String>| n.as_ref().is_some_and(|s| set.contains(s));
        trial.board.traces.extend(
            alt.board.traces[nt..]
                .iter()
                .filter(|t| keep(&t.net_name))
                .cloned(),
        );
        trial.board.vias.extend(
            alt.board.vias[nv..]
                .iter()
                .filter(|v| keep(&v.net_name))
                .cloned(),
        );
        if board_copper_drc_uncapped(&trial, lib)
            .into_iter()
            .any(|x| !baseline.contains(&(x.code, x.message)))
        {
            if part.len() > 1 {
                let (a, b) = part.split_at(part.len() / 2);
                groups.extend([b, a]);
            }
        } else {
            best = trial;
        }
    }
    let old = resolved_copper_regions(p, lib);
    let new = resolved_copper_regions(&best, lib);
    for n in &selected {
        if !bridge::preserves_groups(
            &pour_pad_components(p, lib, &old, n).pads,
            &pour_pad_components(&best, lib, &new, n).pads,
        ) {
            return;
        }
    }
    if !progress.is_cancelled() && preserves_planes(p, &best, lib) {
        *p = best;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn score_rejects_extra_holes_and_short_s_bends() {
        let mut p = Project::new("quality");
        let points = [(0., 0.), (8., 0.), (12., 4.), (20., 4.)];
        for (i, w) in points.windows(2).enumerate() {
            p.board.traces.push(BoardTrace {
                id: i.to_string(),
                net_name: Some("N".into()),
                layer: "front_copper".into(),
                width: 1.,
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
            });
        }
        let before = quality(&p, "N");
        assert_eq!(before.jogs, 1);
        let smooth = Quality { jogs: 0, ..before };
        assert!(smooth.improves(&before));
        assert!(!Quality { vias: 1, ..smooth }.improves(&before));
        assert!(!before.improves(&smooth));
    }
}
