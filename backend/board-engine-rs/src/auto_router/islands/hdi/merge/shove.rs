//! Move only the generated segments crossing an open pad's laser landing.
//! Keep their original ends, layer and width. Interior branches, plane
//! continuity and constrained nets are checked before publishing the bundle.
use super::*;

pub(in crate::auto_router::islands::hdi) fn bend(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    t: &BoardTrace,
    protected: &[reservation::Corridor],
) -> Option<Vec<BoardTrace>> {
    let n = t.net_name.as_ref()?;
    let id = (routes.iter().position(|r| &r.name == n)? + 1) as u16;
    let dx = (t.x2 - t.x1).abs();
    let dy = (t.y2 - t.y1).abs();
    let len = dx.max(dy);
    if len < 1. || dx.min(dy).min((dx - dy).abs()) > 1e-6 {
        return None;
    }
    // Snap both endpoints exactly by dividing the projected length.
    let cell = len / (len / 0.25).ceil();
    let lo = (t.x1.min(t.x2) - 48. * cell, t.y1.min(t.y2) - 48. * cell);
    let hi = (t.x1.max(t.x2) + 48. * cell, t.y1.max(t.y2) + 48. * cell);
    let mut m = build_map(
        p,
        lib,
        routes,
        t.width,
        cell,
        &p.design_rules,
        None,
        Some((lo, hi)),
    )?;
    reservation::paint_map(&mut m, protected);
    m.barrel.fill(BLOCK);
    m.partial = None;
    m.prefer_smooth = true;
    let z = m.layers.iter().position(|l| *l == t.layer)?;
    let key = |x, y| {
        let (c, r) = m.g.cell_of(x, y);
        z * m.n + r * m.g.cols + c
    };
    let a = key(t.x1, t.y1);
    let b = key(t.x2, t.y2);
    if !free(m.track[a], id) || !free(m.track[b], id) {
        return None;
    }
    let (_, path) = m.search(id, &[b], &[vec![a]], 80000)?;
    let (mut ts, _) = emit(&m, &path, n, t.width, &mut |s| s.to_string())?;
    let first = ts.first_mut()?;
    first.x1 = t.x1;
    first.y1 = t.y1;
    let last = ts.last_mut()?;
    last.x2 = t.x2;
    last.y2 = t.y2;
    Some(ts)
}

pub(super) fn run(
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
    let layers = copper_layers(p.board.layer_count);
    let corridors = reservation::corridors(p, &layers);
    let open = board_connectivity(p, lib);
    let mut candidates = vec![];
    let regions = resolved_copper_regions(p, lib);
    for (idx, r) in routes.iter().enumerate() {
        if progress.is_cancelled() {
            return;
        }
        if !bridge::unconstrained(p, &r.name, fixed)
            || !open.open_connections.iter().any(|c| c.net_name == r.name)
        {
            continue;
        }
        let roots = pour_pad_components(p, lib, &regions, &r.name);
        for (a, &root) in r.anchors.iter().zip(&roots.pads) {
            if a.pw.max(a.ph) > 8. || roots.pads.iter().filter(|&&i| i == root).count() > 2 {
                continue;
            }
            candidates.push((idx, a));
        }
    }
    for (idx, a) in candidates {
        if progress.is_cancelled() {
            return;
        }
        let r = &routes[idx];
        let n = &r.name;
        let (x, y) = (a.x, a.y);
        let z = if a.layer == crate::common::footprint::PadLayer::Back {
            layers.len() - 2
        } else {
            0
        };
        let conflicts: Vec<_> = p.board.traces[nt..]
            .iter()
            .filter(|t| {
                t.net_name.as_ref() != Some(n)
                    && (t.layer == layers[z] || t.layer == layers[z + 1])
                    && point_segment_distance(x, y, t.x1, t.y1, t.x2, t.y2)
                        < 1.25 + t.width / 2. + p.design_rules.via_trace_gap(2.5, 1.) - 1e-6
            })
            .collect();
        if conflicts.is_empty()
            || conflicts.len() > 3
            || conflicts.iter().any(|t| {
                !t.net_name.as_ref().is_some_and(|k| {
                    routes.iter().any(|r| &r.name == k) && bridge::unconstrained(p, k, fixed)
                })
            })
        {
            continue;
        }
        let mut q = p.clone();
        q.board
            .traces
            .retain(|t| !conflicts.iter().any(|b| t.id == b.id));
        let tr = q.board.traces.len();
        let start = q.board.vias.len();
        fanout_depth(
            &mut q,
            lib,
            &BTreeSet::from([n.clone()]),
            &BTreeSet::from([a.label.as_str()]),
            3,
            progress,
            &corridors,
            Some(2),
        );
        let end = q.board.vias.len();
        if start == end {
            continue;
        }
        let mut ok = true;
        for t in &conflicts {
            if let Some(ts) = bend(&q, lib, routes, t, &corridors) {
                q.board.traces.extend(ts);
            } else {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        let width = if n.eq_ignore_ascii_case("GND") {
            nets::preferred_trace_width(p, n, p.design_rules.default_track_width).min(r.width)
        } else {
            r.width
        };
        let area = Some(((x - 65., y - 65.), (x + 65., y + 65.)));
        let Some(mut m) = raster(
            &q,
            lib,
            routes,
            width,
            0.25,
            &p.design_rules,
            None,
            area,
            true,
        ) else {
            continue;
        };
        if !n.eq_ignore_ascii_case("GND") {
            reservation::paint_map(&mut m, &corridors);
        }
        m.prefer_smooth = true;
        let id = idx as u16 + 1;
        let fill = resolved_copper_regions(&q, lib);
        let roots = pour_pad_components(&q, lib, &fill, n);
        let mut groups = endpoints(&m, &q, lib, n, id, &roots);
        let site = &q.board.vias[start];
        let root = roots.vias[p
            .board
            .vias
            .iter()
            .filter(|v| v.net_name.as_ref() == Some(n))
            .count()];
        if !roots.regions.contains(&Some(root)) {
            let Some(i) = groups.iter().position(|g| {
                g.iter().any(|&u| {
                    let b = m.pos(u);
                    (x - b.0).hypot(y - b.1) < 1. && site.connects_layer(&layers[u / m.n])
                })
            }) else {
                continue;
            };
            let source = groups.remove(i);
            let Some((_, path)) = m.search(id, &source, &groups, 180000) else {
                continue;
            };
            let Some((ts, vs)) = emit(&m, &path, n, width, &mut |s| s.to_owned()) else {
                continue;
            };
            if width < r.width
                && ts
                    .iter()
                    .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
                    .sum::<f64>()
                    > 30.
            {
                continue;
            }
            q.board.traces.extend(ts);
            q.board.vias.extend(vs);
        }
        drop(m);
        cluster::fresh_ids(p, &mut q, tr, start, "shove");
        let fill = resolved_copper_regions(&q, lib);
        prune(&mut q, start, end, &fill);
        finish(&mut q, lib, tr, progress);
        transplant(p, &q, lib, routes, fixed, nt, start, nt, progress);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bypass_keeps_both_subgrid_endpoints_and_the_original_layer() {
        let mut p = Project::new("detour");
        p.design_rules = DesignRulesConfig::jlcpcb_hdi(2);
        p.board.layer_count = 10;
        p.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.,
            0.,
            100.,
            100.,
            Default::default(),
        ));
        let layer = copper_layers(10);
        p.board.vias.push(via(
            "obstacle".into(),
            "plane",
            (50., 50.),
            &layer,
            0,
            1,
            ViaKind::Micro,
            ViaSpec::default(),
        ));
        let t = BoardTrace {
            bulge: 0.0,
            id: "segment".into(),
            net_name: Some("line".into()),
            layer: layer[1].clone(),
            x1: 30.13,
            y1: 50.,
            x2: 69.87,
            y2: 50.,
            width: 0.9,
        };
        let r = NetRoute {
            name: "line".into(),
            width: t.width,
            anchors: vec![],
        };
        let parts = bend(&p, &HashMap::new(), &[r], &t, &[]).unwrap();
        assert!(parts.len() >= 3);
        assert_eq!((parts[0].x1, parts[0].y1), (t.x1, t.y1));
        let last = parts.last().unwrap();
        assert_eq!((last.x2, last.y2), (t.x2, t.y2));
        assert!(parts.iter().all(|s| s.width == t.width
            && s.layer == t.layer
            && point_segment_distance(50., 50., s.x1, s.y1, s.x2, s.y2) >= 2.6));
        assert!(parts
            .windows(2)
            .all(|w| (w[0].x2, w[0].y2) == (w[1].x1, w[1].y1)));
    }
}
