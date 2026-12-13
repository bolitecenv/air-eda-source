//! Re-route generated point-to-point nets on the outer faces to avoid an
//! unnecessary layer excursion. Original copper is never a removal candidate.
use super::*;
use crate::common::footprint::PadLayer;

pub(super) fn reduce(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    nv: usize,
    progress: &ProgressReporter,
    corridors: &[reservation::Corridor],
) {
    let mut candidates: Vec<_> = routes
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let owns = |name: &Option<String>| name.as_ref() == Some(&r.name);
            r.anchors.len() == 2
                && bridge::unconstrained(p, &r.name, fixed)
                && !p.board.zones.iter().any(|z| z.net_name == r.name)
                && !p.board.traces[..nt].iter().any(|t| owns(&t.net_name))
                && !p.board.vias[..nv].iter().any(|v| owns(&v.net_name))
                && p.board.vias[nv..].iter().any(|v| owns(&v.net_name))
        })
        .collect();
    candidates.sort_by(|(_, a), (_, b)| a.width.total_cmp(&b.width));
    let mut map: Option<Map> = None;
    // Same-face searches must not take a shortcut through the opposite
    // face, even when the grid assigns a high cost to the component side.
    let mut blocked_barrels = vec![];
    let mut trial = p.clone();
    let mut edited = BTreeSet::new();
    for (index, r) in candidates {
        if progress.is_cancelled() {
            return;
        }
        let [a, b] = [&r.anchors[0], &r.anchors[1]];
        if a.layer == PadLayer::Both || b.layer == PadLayer::Both {
            continue;
        }
        let opposite = a.layer != b.layer;
        let old_vias = p.board.vias[nv..]
            .iter()
            .filter(|v| v.net_name.as_ref() == Some(&r.name))
            .count();
        if opposite && old_vias <= 1 {
            continue;
        }
        if map.as_ref().is_none_or(|m| m.width != r.width) {
            drop(map.take());
            map = build(&trial, lib, routes, r.width, 0.5, &p.design_rules);
            if let Some(m) = &mut map {
                reservation::paint_map(m, corridors);
                m.partial = None;
                // A single through drill can replace a whole build-up stack
                // only where its mechanical clearance fits on every layer.
                let back = (m.layers.len() - 1) * m.n;
                m.track[m.n..back].fill(BLOCK);
                m.prefer_smooth = true;
            }
        }
        let Some(m) = map.as_mut() else { continue };
        let id = index as u16 + 1;
        // Search from the whole usable pad area. A single rounded
        // centre point can force a short jog at a fine-pitch terminal.
        let [start, goal] = [a, b].map(|anchor| {
            let mut cells = vec![];
            let pt = (anchor.x, anchor.y);
            let radius = (anchor.pw.min(anchor.ph) - r.width) / 2.;
            visit(&m.g, pt, pt, radius.max(m.g.cell), |i, q| {
                let u = if anchor.layer == PadLayer::Back {
                    (m.layers.len() - 1) * m.n + i
                } else {
                    i
                };
                if free(m.track[u], id) && (q.0 - pt.0).hypot(q.1 - pt.1) <= radius {
                    cells.push(u);
                }
            });
            cells
        });
        if !opposite {
            blocked_barrels.resize(m.n, BLOCK);
            std::mem::swap(&mut blocked_barrels, &mut m.barrel);
        }
        let found = m.search(id, &start, &[goal], 60_000);
        if !opposite {
            std::mem::swap(&mut blocked_barrels, &mut m.barrel);
        }
        let Some((_, path)) = found else {
            continue;
        };
        let mut serial = 0;
        let Some((tracks, holes)) = emit(m, &path, &r.name, r.width, &mut |prefix| {
            serial += 1;
            format!("{prefix}-face-{index}-{serial}")
        }) else {
            continue;
        };
        let own = |t: &&BoardTrace| t.net_name.as_ref() == Some(&r.name);
        let length = |t: &BoardTrace| (t.x1 - t.x2).hypot(t.y1 - t.y2);
        let old: Vec<_> = p.board.traces.iter().filter(own).collect();
        if tracks.iter().any(|t| length(t) < 3. - 1e-6)
            || tracks.is_empty()
            || holes.len() != usize::from(opposite)
            || tracks.len() > old.len() + 1
            || tracks.iter().map(length).sum::<f64>()
                > old.iter().map(|t| length(t)).sum::<f64>()
                    + (a.pw.min(a.ph) + b.pw.min(b.ph)) / 2.
            || tracks
                .iter()
                .map(|t| &t.id)
                .chain(holes.iter().map(|v| &v.id))
                .any(|id| {
                    p.board.traces.iter().any(|s| &s.id == id)
                        || p.board.vias.iter().any(|v| &v.id == id)
                        || p.board.parts.iter().any(|t| &t.id == id)
                        || p.board.zones.iter().any(|z| &z.id == id)
                        || p.board.copper_graphics.iter().any(|g| &g.id == id)
                })
        {
            continue;
        }
        for t in &tracks {
            m.trace(t, id);
        }
        trial.board.traces.retain(|t| !own(&t));
        trial.board.traces.extend(tracks);
        trial
            .board
            .vias
            .retain(|v| v.net_name.as_ref() != Some(&r.name));
        for v in &holes {
            m.hole(v, id);
        }
        trial.board.vias.extend(holes);
        edited.insert(&r.name);
    }
    drop(map);
    if edited.is_empty() || progress.is_cancelled() {
        return;
    }
    let old = resolved_copper_regions(p, lib);
    let new = resolved_copper_regions(&trial, lib);
    edited.extend(p.board.zones.iter().map(|z| &z.net_name));
    for n in edited {
        if !bridge::preserves_groups(
            &pour_pad_components(p, lib, &old, n).pads,
            &pour_pad_components(&trial, lib, &new, n).pads,
        ) {
            return;
        }
    }
    if preserves_rules(p, &trial, lib) && !progress.is_cancelled() {
        *p = trial;
    }
}
