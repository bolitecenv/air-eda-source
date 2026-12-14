//! After an internal transition moves, a former feed can extend beyond
//! its last branch. Do not infer physical termination from net completion.
use super::*;
use crate::common::assembly_dfm::assembly_dfm_issues;

fn first_contact(t: &BoardTrace, a: P, b: P, p: &Project) -> Option<P> {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let l = x.hypot(y);
    if l < 1e-6 {
        return None;
    }
    let mut best = 1.;
    let mut consider = |u: P, rad: f64| {
        let k = ((u.0 - a.0) * x + (u.1 - a.1) * y) / (l * l);
        if k > 1e-6 && k < best && ((u.0 - a.0) * y - (u.1 - a.1) * x).abs() <= rad * l + 1e-7 {
            best = k;
        }
    };
    for v in &p.board.vias {
        if v.net_name == t.net_name && v.connects_layer(&t.layer) {
            consider((v.x, v.y), v.diameter_on(&t.layer) / 2.);
        }
    }
    for s in &p.board.traces {
        if s.id == t.id || s.layer != t.layer || s.net_name != t.net_name {
            continue;
        }
        let (dx, dy) = (s.x2 - s.x1, s.y2 - s.y1);
        let det = x * dy - y * dx;
        if det.abs() > 1e-8 {
            let r = ((s.x1 - a.0) * y - (s.y1 - a.1) * x) / det;
            if (0. ..=1.).contains(&r) {
                consider((s.x1 + r * dx, s.y1 + r * dy), 0.);
            }
        }
        consider((s.x1, s.y1), s.width / 2.);
        consider((s.x2, s.y2), s.width / 2.);
    }
    ((1. - best) * l > 1e-5).then_some((a.0 + best * x, a.1 + best * y))
}

impl Search<'_> {
    pub(super) fn trim(&self, p: &mut Project) {
        if !p.design_rules.jlcdfm_assembly_checks {
            return;
        }
        let mut best = (usize::MAX, usize::MAX);
        let mut work = p.clone();
        for _ in 0..12 {
            if self.progress.is_cancelled() {
                return;
            }
            let mut tips = BTreeMap::new();
            let mut holes = BTreeSet::new();
            for issue in assembly_dfm_issues(&work, self.lib) {
                let Some(l) = issue.location else { continue };
                match issue.code.as_str() {
                    "DFM_DANGLING_TRACE" => {
                        if let (Some(id), Some(x), Some(y)) = (l.trace_id, l.x, l.y) {
                            tips.insert(id, (x, y));
                        }
                    }
                    "DFM_SINGLE_LAYER_VIA" => {
                        if let Some(id) = l.via_id {
                            holes.insert(id);
                        }
                    }
                    _ => {}
                }
            }
            let score = (tips.len(), holes.len());
            if score < best
                && score.1 <= best.1
                && reservation::gaps(&work) <= reservation::gaps(p)
                && cluster::jogs(&work) <= cluster::jogs(p)
                && routing_issues(&work, self.lib).is_subset(&routing_issues(p, self.lib))
                && reservation::supported(&work, self.lib, 0)
            {
                best = score;
                *p = work.clone();
            }
            if score == (0, 0) {
                break;
            }
            let mut changes = 0;
            for net in self.routes.iter().map(|r| &r.name) {
                if !bridge::unconstrained(&work, net, self.fixed) || self.progress.is_cancelled() {
                    continue;
                }
                let has = work.board.traces[self.nt..]
                    .iter()
                    .any(|t| t.net_name.as_ref() == Some(net) && tips.contains_key(&t.id))
                    || work.board.vias[self.nv..]
                        .iter()
                        .any(|v| v.net_name.as_ref() == Some(net) && holes.contains(&v.id));
                if !has {
                    continue;
                }
                let mut q = work.clone();
                let mut i = 0;
                q.board.traces.retain_mut(|t| {
                    i += 1;
                    if i <= self.nt || t.net_name.as_ref() != Some(net) {
                        return true;
                    }
                    let Some(&a) = tips.get(&t.id) else {
                        return true;
                    };
                    let front = (t.x1 - a.0).hypot(t.y1 - a.1) < 1e-6;
                    let b = if front { (t.x2, t.y2) } else { (t.x1, t.y1) };
                    let Some(u) = first_contact(t, a, b, &work) else {
                        return false;
                    };
                    if front {
                        (t.x1, t.y1) = u
                    } else {
                        (t.x2, t.y2) = u
                    }
                    true
                });
                i = 0;
                q.board.vias.retain(|v| {
                    i += 1;
                    i <= self.nv || v.net_name.as_ref() != Some(net) || !holes.contains(&v.id)
                });
                // A first contact can be the rounded end of another trace.
                // Snap the two axes before judging the proposed cut.
                if reservation::gaps(&q) > reservation::gaps(&work) {
                    cleanup::align_selected(
                        &mut q,
                        self.lib,
                        |i, name| i < self.nt || name != net,
                        self.progress,
                    );
                }
                let pads = |board: &Project| {
                    pour_pad_components(
                        board,
                        self.lib,
                        &resolved_copper_regions(board, self.lib),
                        net,
                    )
                    .pads
                };
                if cluster::jog_count(&q, net) <= cluster::jog_count(&work, net)
                    && reservation::gaps(&q) <= reservation::gaps(&work)
                    && bridge::preserves_groups(&pads(&work), &pads(&q))
                    && routing_issues(&q, self.lib).is_subset(&routing_issues(&work, self.lib))
                    && preserves_planes(&work, &q, self.lib)
                {
                    work = q;
                    changes += 1;
                }
            }
            if changes == 0 {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_at_first_same_layer_branch_from_either_direction() {
        let mut p = Project::new("trim");
        let t = BoardTrace {
            bulge: 0.0,
            id: "main".into(),
            layer: "front_copper".into(),
            width: 0.9,
            net_name: Some("A".into()),
            x1: 0.,
            y1: 0.,
            x2: 10.,
            y2: 0.,
        };
        for (id, x, net, layer) in [
            ("other", 1., "B", "front_copper"),
            ("back", 2., "A", "back_copper"),
            ("near", 3., "A", "front_copper"),
            ("far", 7., "A", "front_copper"),
        ] {
            p.board.traces.push(BoardTrace {
                id: id.into(),
                net_name: Some(net.into()),
                layer: layer.into(),
                x1: x,
                x2: x,
                y1: -2.,
                y2: 2.,
                ..t.clone()
            });
        }
        assert_eq!(first_contact(&t, (0., 0.), (10., 0.), &p), Some((3., 0.)));
        assert_eq!(first_contact(&t, (10., 0.), (0., 0.), &p), Some((7., 0.)));
        p.board.traces.truncate(2);
        assert!(first_contact(&t, (0., 0.), (10., 0.), &p).is_none());
    }
}
