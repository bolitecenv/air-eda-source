//! Connect elongated ground contacts to actual adjacent fill. Keep drills
//! off the contact and outside via keepouts. A short neck may only use
//! the same rule-derived width and length budget as plane rescue.
use super::*;
pub(super) fn run(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    nt: usize,
    progress: &ProgressReporter,
) {
    let layers = copper_layers(p.board.layer_count);
    let Some(outline) = board_outline_polygon(&p.board) else {
        return;
    };
    let pads = resolve_board_pads(p, lib);
    let graphics = crate::common::copper_graphics::resolved(p, lib);
    let spec = ViaSpec::from_rules(&p.design_rules).with_stack(p);
    for r in routes {
        let net = &r.name;
        if !net.eq_ignore_ascii_case("GND")
            || !bridge::unconstrained(p, net, fixed)
            || !p
                .board
                .zones
                .iter()
                .any(|z| z.net_name == *net && z.layer == layers[1])
        {
            continue;
        }
        let regions = resolved_copper_regions(p, lib);
        let roots = pour_pad_components(p, lib, &regions, net);
        let mut counts = BTreeMap::new();
        for &root in &roots.pads {
            *counts.entry(root).or_insert(0usize) += 1;
        }
        let default =
            nets::preferred_trace_width(p, net, p.design_rules.default_track_width).min(r.width);
        for (pad, root) in pads
            .iter()
            .filter(|a| a.net.as_ref() == Some(net))
            .zip(&roots.pads)
        {
            if progress.is_cancelled() {
                return;
            }
            if counts[root] > 8 || pad.plated || pad.side == "back" {
                continue;
            }
            let Some(pt) = pairs::breakout::landing(pad, &outline) else {
                continue;
            };
            let dir = (pt.0 - pad.cx, pt.1 - pad.cy);
            let reach = dir.0.hypot(dir.1);
            if reach < 5. {
                continue;
            }
            let axis = (dir.0 / reach, dir.1 / reach);
            let (x, y) = (pt.0 - 5. * axis.0, pt.1 - 5. * axis.1);
            let scene = build_via_clearance_scene(p, &pads, net, 2.5, 1., (0, 1));

            let clear = |a: P, b: P, w| {
                cleanup::segment_clears_board(
                    p,
                    &pads,
                    &p.board.traces,
                    &graphics,
                    Some(&outline),
                    &layers[0],
                    Some(net),
                    w,
                    a,
                    b,
                    &|_| false,
                )
            };
            let mut options = vec![];
            for i in 16..=172 {
                if progress.is_cancelled() {
                    return;
                }
                let d = i as f64 * 0.25;
                for off in [
                    0.,
                    d,
                    -d,
                    3.,
                    -3.,
                    4.,
                    -4.,
                    6.,
                    -6.,
                    8.,
                    -8.,
                    12.,
                    -12.,
                    d - 4.,
                    4. - d,
                    d - 8.,
                    8. - d,
                ] {
                    if off.abs() > d {
                        continue;
                    }
                    let (x2, y2) = (x + axis.0 * d - axis.1 * off, y + axis.1 * d + axis.0 * off);
                    if p.board.keepouts.iter().any(|k| {
                        k.forbid_vias
                            && (point_in_polygon(x2, y2, &k.outline)
                                || point_polygon_boundary_distance(x2, y2, &k.outline) <= 1.25)
                    }) {
                        continue;
                    }
                    if !regions.iter().any(|region| {
                        region.net_name == *net
                            && region.layer == layers[1]
                            && region.contains_anchor(x2, y2)
                    }) {
                        continue;
                    }
                    if scene.check(x2, y2, Some(&outline)).is_some() {
                        continue;
                    }
                    for path in cleanup::shortcuts((x, y), (x2, y2)) {
                        let mut segments = vec![];
                        let mut narrow = 0.;
                        let mut total = 0.;
                        for w in path.windows(2) {
                            let (a, b) = (w[0], w[1]);
                            if p.board.keepouts.iter().any(|k| {
                                k.forbid_traces
                                    && k.layers.contains(&layers[0])
                                    && (point_in_polygon(a.0, a.1, &k.outline)
                                        || point_in_polygon(b.0, b.1, &k.outline)
                                        || segment_polygon_boundary_distance(a, b, &k.outline)
                                            <= r.width / 2.)
                            }) {
                                segments.clear();
                                break;
                            }
                            let len = (a.0 - b.0).hypot(a.1 - b.1);
                            total += len;
                            if clear(a, b, r.width) {
                                segments.push((a, b, r.width));
                                continue;
                            }
                            if default >= r.width || !clear(a, b, default) {
                                segments.clear();
                                break;
                            }
                            let mut split = false;
                            for ratio in [0.75, 0.5, 0.25] {
                                let t = (a.0 + (b.0 - a.0) * ratio, a.1 + (b.1 - a.1) * ratio);
                                if len * ratio >= 3.
                                    && len * (1. - ratio) >= 3.
                                    && clear(a, t, r.width)
                                {
                                    segments.push((a, t, r.width));
                                    segments.push((t, b, default));
                                    narrow += len * (1. - ratio);
                                    split = true;
                                    break;
                                }
                            }
                            if !split {
                                segments.push((a, b, default));
                                narrow += len;
                            }
                        }
                        if !segments.is_empty() && narrow <= 30. {
                            options.push((
                                narrow + total + segments.len() as f64 * 3.,
                                segments,
                                (x2, y2),
                            ));
                        }
                    }
                }
            }
            options.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, segments, (x2, y2)) in options.into_iter().take(3) {
                let mut q = p.clone();
                let (tr, start) = (p.board.traces.len(), p.board.vias.len());
                q.board.vias.push(via(
                    String::new(),
                    net,
                    (x2, y2),
                    &layers,
                    0,
                    1,
                    ViaKind::Micro,
                    spec,
                ));
                for ((x1, y1), (x2, y2), width) in segments {
                    q.board.traces.push(BoardTrace {
                        bulge: 0.0,
                        id: String::new(),
                        net_name: Some(net.clone()),
                        layer: layers[0].clone(),
                        width,
                        x1,
                        y1,
                        x2,
                        y2,
                    });
                }
                cluster::fresh_ids(p, &mut q, tr, start, "tap");
                merge::transplant(p, &q, lib, routes, fixed, tr, start, nt, progress);
                if p.board.vias.len() > start {
                    break;
                }
            }
        }
    }
}
