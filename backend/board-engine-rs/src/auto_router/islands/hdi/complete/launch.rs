//! Trim only the portion of a radial lead buried in the filled land.
//! Evaluate both polarities together against adjacent occupied and requested
//! via sites. The barrels, drill files and the reference clearance stay fixed.
use super::*;

fn inset(a: P, b: P, limit: f64, sites: &[(P, f64)]) -> Option<P> {
    let len = (a.0 - b.0).hypot(a.1 - b.1);
    if len <= limit || limit <= 0. {
        return None;
    }
    let at = |d: f64| (a.0 + (b.0 - a.0) * d / len, a.1 + (b.1 - a.1) * d / len);
    let count = |p: P| {
        sites
            .iter()
            .filter(|&&(v, r)| point_segment_distance(v.0, v.1, p.0, p.1, b.0, b.1) < r + 1e-5)
            .count()
    };
    let best = count(at(limit));
    if best >= count(a) {
        return None;
    }
    let (mut lo, mut hi) = (0., limit);
    for _ in 0..24 {
        let d = (lo + hi) / 2.;
        if count(at(d)) == best {
            hi = d;
        } else {
            lo = d;
        }
    }
    Some(at(hi))
}

impl Search<'_> {
    pub(super) fn plan(&self, p: &mut Project, live: &Project) {
        let open = board_connectivity(live, self.lib);
        for pair in &p.board.diff_pair_constraints {
            let names = [&pair.plus_net, &pair.minus_net];
            if names.iter().any(|n| self.fixed.contains(*n)) || self.progress.is_cancelled() {
                continue;
            }
            let Some(layer) = pair
                .reference_layer
                .as_deref()
                .map(crate::common::reference_plane::reference_layer)
            else {
                continue;
            };
            let Some(gap) = p
                .board
                .zones
                .iter()
                .filter(|z| z.layer == layer && z.net_name.eq_ignore_ascii_case("GND"))
                .map(|z| z.clearance)
                .reduce(f64::max)
            else {
                continue;
            };
            let other = |n: &String| !names.contains(&n) && !n.eq_ignore_ascii_case("GND");
            let mut sites: Vec<_> = live
                .board
                .vias
                .iter()
                .filter(|v| v.connects_layer(&layer) && v.net_name.as_ref().is_some_and(other))
                .map(|v| ((v.x, v.y), v.diameter_on(&layer) / 2. + gap))
                .collect();
            for r in self.routes.iter().filter(|r| {
                other(&r.name) && open.open_connections.iter().any(|c| c.net_name == r.name)
            }) {
                for a in &r.anchors {
                    if a.pw.max(a.ph) <= 4. && a.pw.min(a.ph) >= 2.5 {
                        sites.push(((a.x, a.y), 1.25 + gap));
                    }
                }
            }
            for t in &mut p.board.traces[self.nt..] {
                if !t.net_name.as_ref().is_some_and(|n| names.contains(&n)) {
                    continue;
                }
                for rev in [false, true] {
                    let mut a = (t.x1, t.y1);
                    let mut b = (t.x2, t.y2);
                    if rev {
                        std::mem::swap(&mut a, &mut b)
                    }
                    let Some(v) = p.board.vias[self.nv..].iter().find(|v| {
                        v.net_name == t.net_name
                            && v.connects_layer(&layer)
                            && v.connects_layer(&t.layer)
                            && (v.x - a.0).hypot(v.y - a.1) < 1e-6
                            && v.stack
                                .as_ref()
                                .is_some_and(|s| s.filling == Some(true) && s.capping == Some(true))
                    }) else {
                        continue;
                    };
                    let cap = (v.diameter_on(&t.layer) - t.width) / 2. - 0.01;
                    let near: Vec<_> = sites
                        .iter()
                        .filter(|&&(c, r)| (c.0 - a.0).hypot(c.1 - a.1) < r + t.width / 2.)
                        .map(|&(c, r)| (c, r + t.width / 2.))
                        .collect();
                    if let Some(x) = inset(a, b, cap, &near) {
                        if rev {
                            (t.x2, t.y2) = x
                        } else {
                            (t.x1, t.y1) = x
                        }
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trim_only_away_from_an_obstruction() {
        let a = (0., 0.);
        let sites = [((4., 0.), 4.2)];
        let x = inset(a, (-10., 0.), 0.79, &sites).unwrap();
        assert!(x.0 < -0.2 && x.0 > -0.201 && x.1 == 0.);
        assert!(inset(a, (10., 0.), 0.79, &sites).is_none());
        assert!(inset(a, (0., 10.), 0.79, &sites).is_none());
    }
}
