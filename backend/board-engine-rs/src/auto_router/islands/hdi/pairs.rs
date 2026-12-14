//! Route the pair envelope as a unit. Only accept both members together.
pub(super) mod array;
pub(super) mod breakout;
mod split;
use super::*;
use crate::common::{footprint::BoardPad, reference_plane::reference_layer};

fn offset(line: &[P], side: f64) -> Option<Vec<P>> {
    if line.len() < 2 || line.windows(2).any(|w| w[0] == w[1]) {
        return None;
    }
    let normals: Vec<_> = line
        .windows(2)
        .map(|w| {
            let (x, y) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            (-y / x.hypot(y), x / x.hypot(y))
        })
        .collect();
    let mut result = Vec::new();
    for (i, &p) in line.iter().enumerate() {
        let a = normals[i.saturating_sub(1)];
        let b = normals[i.min(normals.len() - 1)];
        let dot = a.0 * b.0 + a.1 * b.1;
        if dot < 0.7 {
            return None;
        }
        // Intersection of adjacent offset lines, including 45 degree bends.
        let k = side / (1. + dot);
        result.push((p.0 + k * (a.0 + b.0), p.1 + k * (a.1 + b.1)));
    }
    for (s, n) in result.windows(2).zip(normals) {
        if (s[1].0 - s[0].0) * n.1 - (s[1].1 - s[0].1) * n.0 <= 1e-6 {
            return None;
        }
    }
    Some(result)
}

// Build the same sequence of legal spans on both legs at each end.
// A core drill always spans the whole core. It cannot terminate part-way.
fn escape(
    p: &mut Project,
    pads: &[BoardPad],
    ends: [[&BoardPad; 2]; 2],
    layer: usize,
    pair: &core_rs::BoardDiffPairConstraint,
    launch: split::Launch,
) -> Option<[[P; 2]; 2]> {
    let mut lands = [[(0., 0.); 2]; 2];
    let layers = copper_layers(p.board.layer_count);
    let n = layers.len();
    let (lo, hi) = p.design_rules.hdi_core(n)?;
    let outline = board_outline_polygon(&p.board)?;
    for (end, landings) in ends.iter().enumerate() {
        let back = landings[0].side == "back";
        if landings[1].side != landings[0].side {
            return None;
        }
        let mut z = if back { n - 1 } else { 0 };
        while z != layer {
            let next = if z == lo && layer > lo {
                hi.min(layer)
            } else if z == hi && layer < hi {
                lo.max(layer)
            } else if z < layer {
                z + 1
            } else {
                z - 1
            };
            let (a, b, kind) = transition(&p.design_rules, n, z, next)?;
            if kind == ViaKind::Through {
                return None;
            }
            for (leg, pad) in landings.iter().enumerate() {
                if z == 0 || z == n - 1 {
                    let mut pos = breakout::landing(pad, &outline)?;
                    if pos != (pad.cx, pad.cy) {
                        let dx = (pos.0 - pad.cx).signum();
                        let dy = (pos.1 - pad.cy).signum();
                        let axis = if pad.cx == pos.0 { (0., dy) } else { (dx, 0.) };
                        pos = (0..=30)
                            .map(|i| (pos.0 + axis.0 * i as f64, pos.1 + axis.1 * i as f64))
                            .find(|&(x, y)| {
                                point_in_polygon(x, y, &outline)
                                    && !p.board.keepouts.iter().any(|k| {
                                        k.forbid_vias
                                            && (point_in_polygon(x, y, &k.outline)
                                                || point_polygon_boundary_distance(
                                                    x, y, &k.outline,
                                                ) <= 1.75)
                                    })
                            })?;
                    }
                    if let Some((i, j, (dx, dy))) = launch.shift {
                        if (end, leg) == (i, j) {
                            if pos != (pad.cx, pad.cy) {
                                let (u, v) = (pos.0 - pad.cx, pos.1 - pad.cy);
                                if u * dx + v * dy <= 0. || (u * dy - v * dx).abs() > 1e-6 {
                                    return None;
                                }
                            }
                            pos = (pos.0 + dx, pos.1 + dy);
                        }
                    }
                    lands[end][leg] = pos;
                }
                let net = pad.net.as_deref()?;
                let id = format!("arv-pair-{}-{end}-{leg}-{a}-{b}", pair.id);
                if p.board.vias.iter().any(|v| v.id == id)
                    || p.board.traces.iter().any(|t| t.id == id)
                {
                    return None;
                }
                let v = via(
                    id,
                    net,
                    lands[end][leg],
                    &layers,
                    a,
                    b,
                    kind,
                    ViaSpec::from_rules(&p.design_rules).with_stack(p),
                );
                if p.board.keepouts.iter().any(|k| {
                    k.forbid_vias
                        && (point_in_polygon(v.x, v.y, &k.outline)
                            || point_polygon_boundary_distance(v.x, v.y, &k.outline)
                                <= v.diameter / 2.)
                }) {
                    return None;
                }
                let scene = build_via_clearance_scene(p, pads, net, v.diameter, v.drill, (a, b));
                if scene.check(v.x, v.y, Some(&outline)).is_some() {
                    return None;
                }
                p.board.vias.push(v);
            }
            z = next;
        }
    }
    Some(lands)
}

// Connect a drill centre to the offset lane with a symmetric straight
// lead and a 45-degree taper. Keep the first bend clear of the antipad.
fn taper(line: &mut Vec<P>, land: P) -> Option<()> {
    let (x, y) = (line[1].0 - line[0].0, line[1].1 - line[0].1);
    let d = x.hypot(y);
    let (u, v) = (x / d, y / d);
    let (a, b) = (land.0 - line[0].0, land.1 - line[0].1);
    let lateral = (a * v - b * u).abs();
    let along = a * u + b * v;
    if lateral < 1e-6 {
        if along >= d {
            return None;
        }
        line[0] = land;
    } else {
        // Let a nearby 45-degree turn do the convergence. Intersect the
        // outgoing segment with a straight ray from the actual land.
        if line.len() >= 3 && d <= 38. {
            let (sx, sy) = (line[2].0 - line[1].0, line[2].1 - line[1].1);
            let det = u * sy - v * sx;
            if det.abs() > 1e-6 {
                let t = ((line[1].0 - land.0) * sy - (line[1].1 - land.1) * sx) / det;
                let k = ((land.1 - line[1].1) * u - (land.0 - line[1].0) * v) / det;
                if t >= 5. && (1. - k) * sx.hypot(sy) >= 3. {
                    line[0] = land;
                    line[1] = (land.0 + t * u, land.1 + t * v);
                    return Some(());
                }
            }
        }
        // A tiny diagonal would violate the 0.3 mm minimum segment.
        // Open both legs symmetrically before converging to nominal pitch.
        if lateral * 2f64.sqrt() < 3. {
            let n = ((a - along * u) / lateral, (b - along * v) / lateral);
            let at = |s: f64, h: f64| (land.0 + s * u + h * n.0, land.1 + s * v + h * n.1);
            let join = 13. + lateral;
            if along + join + 3. > d {
                return None;
            }
            line.splice(
                ..1,
                [
                    land,
                    at(5., 0.),
                    at(7.25, 2.25),
                    at(10.75, 2.25),
                    at(join, -lateral),
                ],
            );
            return Some(());
        }
        let reach = 5.;
        let t = along + reach + lateral;
        if t + 3. > d + 1e-6 {
            return None;
        }
        let join = (line[0].0 + t * u, line[0].1 + t * v);
        line.splice(..1, [land, (land.0 + reach * u, land.1 + reach * v), join]);
    }
    Some(())
}

// The only missing reference copper allowed is the clearance disc at
// the terminal itself. Require one filled region along the entire run.
pub(super) fn supported(
    p: &Project,
    t: &BoardTrace,
    reference: &str,
    region: &crate::common::pour_geometry::CopperRegion,
    vias: &[BoardVia],
) -> bool {
    if t.bulge != 0. {
        return t.chords().iter().all(|part| supported(p, part, reference, region, vias));
    }
    let mut segment = t.clone();
    let d = (t.x2 - t.x1).hypot(t.y2 - t.y1);
    if d < 1e-6 {
        return false;
    }
    let trim = |start,end| {
        vias.iter()
            .filter_map(|v| crate::common::reference_plane::launch_inset(vias,v,t,reference,start,end).map(|d|(v,d)))
            .map(|(v,inset)| {
                (v.diameter_on(reference) + t.width) / 2. - inset
                    + p.board
                        .zones
                        .iter()
                        .filter(|z| region.zone_ids.contains(&z.id))
                        .map(|z| z.clearance)
                        .fold(0., f64::max)
                    + 0.01
            })
            .fold(0., f64::max)
    };
    let (start,end)=((t.x1,t.y1),(t.x2,t.y2));
    let (a,b)=(trim(start,end),trim(end,start));
    if a + b >= d {
        return false;
    }
    segment.x1 += a * (t.x2 - t.x1) / d;
    segment.y1 += a * (t.y2 - t.y1) / d;
    segment.x2 -= b * (t.x2 - t.x1) / d;
    segment.y2 -= b * (t.y2 - t.y1) / d;
    region.covers_trace(&segment)
}

#[derive(Clone, Copy)]
enum Strategy {
    Direct,
    Bypass,
    Perimeter,
    Split(split::Launch),
}

// Use the same minimum-distance pairing for launch normals and lane ends.
fn terminals<'a>(pads: &'a [BoardPad], names: [&str; 2]) -> Option<[[&'a BoardPad; 2]; 2]> {
    let [a, b] = names.map(|n| {
        pads.iter()
            .filter(|a| a.net.as_deref() == Some(n))
            .collect::<Vec<_>>()
    });
    if a.len() != 2 || b.len() != 2 {
        return None;
    }
    let distance = |x: &BoardPad, y: &BoardPad| (x.cx - y.cx).hypot(x.cy - y.cy);
    let j = usize::from(
        distance(a[0], b[0]) + distance(a[1], b[1]) > distance(a[0], b[1]) + distance(a[1], b[0]),
    );
    Some([[a[0], b[j]], [a[1], b[1 - j]]])
}

fn propose(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    pair: &core_rs::BoardDiffPairConstraint,
    pads: &[BoardPad],
    layer: usize,
    strategy: Strategy,
) -> Option<(Vec<BoardTrace>, Vec<BoardVia>)> {
    let launch = match strategy {
        Strategy::Split(l) => l,
        _ => split::Launch::default(),
    };
    let bypass = matches!(strategy, Strategy::Bypass);
    let names = [pair.plus_net.as_str(), pair.minus_net.as_str()];
    let layers = copper_layers(p.board.layer_count);
    let inner = layer > 0 && layer + 1 < layers.len();
    let ends = terminals(pads, names)?;
    let a = [ends[0][0], ends[1][0]];
    if ends
        .iter()
        .flatten()
        .any(|t| t.plated || (!inner && t.side != a[0].side))
    {
        return None;
    }
    if !inner && (a[0].side == "back") != (layer > 0) {
        return None;
    }
    let width = routes.iter().find(|r| r.name == names[0])?.width;
    if routes.iter().find(|r| r.name == names[1])?.width != width
        || pair.spacing < p.design_rules.min_clearance
    {
        return None;
    }
    let distance = |x: &BoardPad, y: &BoardPad| (x.cx - y.cx).hypot(x.cy - y.cy);
    let pitch = width + pair.spacing;
    // Far-apart terminals need a breakout, not a constant-pitch lane.
    if !inner
        && ends
            .iter()
            .flatten()
            .any(|p| p.w.max(p.h) > 8. && p.w.max(p.h) >= 3. * p.w.min(p.h))
    {
        return None;
    }
    if !inner
        && ends
            .iter()
            .any(|[x, y]| distance(x, y) > pitch + (x.w.hypot(x.h) + y.w.hypot(y.h)) / 2.)
    {
        return None;
    }
    let (vias, lands) = if inner {
        let mut trial = p.clone();
        let lands = escape(&mut trial, pads, ends, layer, pair, launch)?;
        (trial.board.vias.split_off(p.board.vias.len()), lands)
    } else {
        (vec![], ends.map(|e| e.map(|pad| (pad.cx, pad.cy))))
    };
    let mut axis = lands;
    if let Some((i, j, (dx, dy))) = launch.shift {
        axis[i][j].0 -= dx;
        axis[i][j].1 -= dy;
    }
    let leads = [0, 1].map(|i| {
        (0..2)
            .map(|e| (lands[e][i].0 - ends[e][i].cx).hypot(lands[e][i].1 - ends[e][i].cy))
            .sum::<f64>()
    });
    let grid = || -> Option<Vec<P>> {
        let mut m = build_map(
            p,
            lib,
            routes,
            pitch + width,
            0.5,
            &p.design_rules,
            Some(names),
            None,
        )?;
        // No unpaired layer changes or arbitrary through vias.
        m.partial = None;
        m.barrel.fill(BLOCK);
        m.prefer_smooth = true;
        let [start, goal] = lands.map(|[x, y]| {
            let (col, row) = m.g.cell_of((x.0 + y.0) / 2., (x.1 + y.1) / 2.);
            layer * m.n + row * m.g.cols + col
        });
        if start == goal || !free(m.track[start], 1) || !free(m.track[goal], 1) {
            return None;
        }
        let (_, mut path) = m.search(1, &[start], &[vec![goal]], 350_000)?;
        path.reverse();
        let mut line: Vec<_> = path
            .iter()
            .enumerate()
            .filter(|&(i, _)| {
                i == 0 || i + 1 == path.len() || path[i - 1] + path[i + 1] != 2 * path[i]
            })
            .map(|(_, u)| m.pos(*u))
            .collect();
        if inner {
            let dx = (lands[0][0].0 + lands[0][1].0) / 2. - line[0].0;
            let dy = (lands[0][0].1 + lands[0][1].1) / 2. - line[0].1;
            for pt in &mut line {
                pt.0 += dx;
                pt.1 += dy;
            }
        }
        Some(line)
    };
    let plated: Vec<_> = pads.iter().filter(|pad| pad.plated).collect();
    let lanes = |line: Vec<P>| -> Option<[Vec<P>; 2]> {
        let mut lines = [offset(&line, pitch / 2.)?, offset(&line, -pitch / 2.)?];
        let fits = |t: &BoardPad, x: P| t.land().point_sdf(x.0, x.1) <= 1e-6;
        let mut swapped = false;
        if inner {
            let distance = |pt: P| (pt.0 - lands[0][0].0).hypot(pt.1 - lands[0][0].1);
            if distance(lines[0][0]) > distance(lines[1][0]) {
                swapped = true;
                lines.swap(0, 1);
            }
            for (i, l) in lines.iter_mut().enumerate() {
                for (e, end) in lands.iter().enumerate() {
                    if launch.ends & (1 << e) != 0 {
                        split::join(l, end[i], launch.transverse)?;
                    } else {
                        taper(l, end[i])?;
                    }
                    l.reverse();
                }
            }
        } else if !fits(a[0], lines[0][0]) {
            lines.swap(0, 1);
        }
        if inner {
            let limit = if pair.length_tolerance > 0. {
                pair.max_skew.min(pair.length_tolerance)
            } else {
                pair.max_skew
            };
            breakout::balance(&mut lines, limit, swapped, leads)?;
        } else {
            for i in 0..2 {
                if !fits(ends[0][i], lines[i][0]) || !fits(ends[1][i], *lines[i].last()?) {
                    return None;
                }
            }
        }
        if lines[0].windows(2).any(|u| {
            lines[1]
                .windows(2)
                .any(|v| segment_segment_distance(u[0], u[1], v[0], v[1]) + 1e-6 < pitch)
        }) {
            return None;
        }
        let [x, y] = lines.each_ref().map(|l| {
            l.windows(2)
                .map(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1))
                .sum::<f64>()
        });
        let (x, y) = (x + leads[0], y + leads[1]);
        if (x - y).abs() > pair.max_skew
            || (pair.length_tolerance > 0. && (x - y).abs() > pair.length_tolerance)
        {
            return None;
        }
        if inner
            && lines
                .iter()
                .flatten()
                .any(|pt| !pt.0.is_finite() || !pt.1.is_finite())
        {
            return None;
        }
        for l in &lines {
            for w in l.windows(2) {
                if inner
                    && ((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < 3. - 1e-6
                        || plated.iter().any(|pad| {
                            segment_copper_pad_distance(
                                w[0],
                                w[1],
                                pad.cx,
                                pad.cy,
                                pad.w / 2.,
                                pad.h / 2.,
                                pad.round,
                            ) < width / 2. + p.design_rules.pad_track_clearance(true) - 1e-6
                        }))
                {
                    return None;
                }
                if p.board.traces.iter().any(|t| {
                    t.layer == layers[layer]
                        && segment_segment_distance(w[0], w[1], (t.x1, t.y1), (t.x2, t.y2))
                            < (width + t.width) / 2. + p.design_rules.min_clearance - 1e-6
                }) || p.board.vias.iter().any(|v| {
                    v.connects_layer(&layers[layer])
                        && point_segment_distance(v.x, v.y, w[0].0, w[0].1, w[1].0, w[1].1)
                            < (v.diameter_on(&layers[layer]) + width) / 2.
                                + p.design_rules.via_trace_gap(v.diameter, v.drill)
                                - 1e-6
                }) {
                    return None;
                }
            }
        }
        Some(lines)
    };
    let direct = if matches!(strategy, Strategy::Perimeter) {
        breakout::perimeter(axis, ends, pads)
            .into_iter()
            .find_map(&lanes)
    } else if bypass {
        breakout::detours(lands).into_iter().find_map(&lanes)
    } else if inner {
        breakout::spines(axis).into_iter().find_map(&lanes)
    } else {
        None
    };
    let lines = if !matches!(strategy, Strategy::Direct) {
        direct?
    } else {
        direct.or_else(|| grid().and_then(lanes))?
    };
    let mut result = vec![];
    for (i, end) in ends.iter().enumerate() {
        for (j, pad) in end.iter().enumerate() {
            let (x2, y2) = lands[i][j];
            if (x2, y2) == (pad.cx, pad.cy) {
                continue;
            }
            let id = format!("ar-pair-{}-lead-{i}-{j}", pair.id);
            if p.board.traces.iter().any(|t| t.id == id) || p.board.vias.iter().any(|v| v.id == id)
            {
                return None;
            }
            result.push(BoardTrace {
                bulge: 0.0,
                id,
                net_name: pad.net.clone(),
                layer: layers[if pad.side == "back" {
                    layers.len() - 1
                } else {
                    0
                }]
                .clone(),
                width,
                x1: pad.cx,
                y1: pad.cy,
                x2,
                y2,
            });
        }
    }
    for (name, line) in names.into_iter().zip(lines) {
        for w in line.windows(2) {
            let id = format!("ar-pair-{}-{}", pair.id, result.len());
            if p.board.traces.iter().any(|t| t.id == id) || p.board.vias.iter().any(|v| v.id == id)
            {
                return None;
            }
            result.push(BoardTrace {
                bulge: 0.0,
                id,
                net_name: Some(name.into()),
                width,
                layer: layers[layer].clone(),
                x1: w[0].0,
                y1: w[0].1,
                x2: w[1].0,
                y2: w[1].1,
            });
        }
    }
    let [a, b] = names.map(|n| {
        result
            .iter()
            .filter(|t| t.net_name.as_deref() == Some(n))
            .map(|t| (t.x2 - t.x1).hypot(t.y2 - t.y1))
            .sum::<f64>()
    });
    if (a - b).abs() > pair.max_skew
        || (pair.length_tolerance > 0. && (a - b).abs() > pair.length_tolerance)
    {
        return None;
    }
    Some((result, vias))
}

pub(super) fn route(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
) {
    search(p, lib, routes, fixed, progress, false);
}

pub(super) fn search(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
    bypass: bool,
) {
    scan(
        p,
        lib,
        routes,
        fixed,
        progress,
        if bypass {
            Strategy::Bypass
        } else {
            Strategy::Direct
        },
        None,
    );
}

pub(super) fn independent(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
) {
    scan(
        p,
        lib,
        routes,
        fixed,
        progress,
        Strategy::Split(split::Launch::default()),
        None,
    );
}
fn scan(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    fixed: &BTreeSet<String>,
    progress: &ProgressReporter,
    strategy: Strategy,
    only: Option<usize>,
) {
    let independent = matches!(strategy, Strategy::Split(_));
    let strict = independent || matches!(strategy, Strategy::Perimeter);
    let pads = resolve_board_pads(p, lib);
    for (index, pair) in p
        .board
        .diff_pair_constraints
        .clone()
        .into_iter()
        .enumerate()
    {
        if only.is_some_and(|i| i != index) {
            continue;
        }
        if progress.is_cancelled() {
            break;
        }
        let names = [pair.plus_net.as_str(), pair.minus_net.as_str()];
        if names[0] == names[1]
            || names.iter().any(|&n| {
                fixed.contains(n)
                    || !routes.iter().any(|r| r.name == n)
                    || p.board
                        .power_paths
                        .iter()
                        .any(|path| path.nets.iter().any(|s| s == n))
                    || p.board
                        .traces
                        .iter()
                        .any(|t| t.net_name.as_deref() == Some(n))
                    || p.board
                        .vias
                        .iter()
                        .any(|v| v.net_name.as_deref() == Some(n))
            })
        {
            continue;
        }
        let Some(reference) = pair.reference_layer.as_deref().map(reference_layer) else {
            continue;
        };
        if !p
            .board
            .zones
            .iter()
            .any(|z| z.layer == reference && z.net_name.eq_ignore_ascii_case("GND"))
        {
            continue;
        }
        let layers = copper_layers(p.board.layer_count);
        let Some(z) = layers.iter().position(|l| l == &reference) else {
            continue;
        };
        // Prefer the near surface, then try every adjacent inner signal layer.
        let mut choices: Vec<_> = (0..layers.len()).filter(|&l| l.abs_diff(z) == 1).collect();
        choices.sort_by_key(|&l| l.min(layers.len() - 1 - l));
        let launches = if independent {
            split::choices(&pads, names)
                .into_iter()
                .map(Strategy::Split)
                .collect()
        } else {
            vec![strategy]
        };
        'layers: for layer in choices {
            if !matches!(strategy, Strategy::Direct) && (layer == 0 || layer + 1 == layers.len()) {
                continue;
            }
            if progress.is_cancelled() {
                return;
            }

            for &launch in &launches {
                if progress.is_cancelled() {
                    return;
                }
                let Some((traces, vias)) = propose(p, lib, routes, &pair, &pads, layer, launch)
                else {
                    continue;
                };
                if strict
                    && traces.iter().any(|t| {
                        p.board.keepouts.iter().any(|k| {
                            k.forbid_traces
                                && k.layers.contains(&t.layer)
                                && (point_in_polygon(t.x1, t.y1, &k.outline)
                                    || point_in_polygon(t.x2, t.y2, &k.outline)
                                    || segment_polygon_boundary_distance(
                                        (t.x1, t.y1),
                                        (t.x2, t.y2),
                                        &k.outline,
                                    ) <= t.width / 2.)
                        })
                    })
                {
                    continue;
                }
                let mut trial = p.clone();
                trial.board.traces.extend(traces);
                trial.board.vias.extend(vias);
                let before = board_connectivity(p, lib);
                let after = board_connectivity(&trial, lib);
                if !names.iter().all(|&n| {
                    before.open_connections.iter().any(|c| c.net_name == n)
                        && !after.open_connections.iter().any(|c| c.net_name == n)
                }) {
                    continue;
                }
                let new = resolved_copper_regions(&trial, lib);
                // A nominal ground zone is insufficient: require the entire pair
                // projection to lie on a single continuous piece of actual fill.

                if !new.iter().any(|r| {
                    r.layer == reference
                        && r.net_name.eq_ignore_ascii_case("GND")
                        && trial.board.traces[p.board.traces.len()..].iter().all(|t| {
                            supported(
                                &trial,
                                t,
                                &reference,
                                r,
                                &trial.board.vias[p.board.vias.len()..],
                            )
                        })
                }) {
                    continue;
                }
                if preserves_planes(p, &trial, lib)
                    && preserves_pair_rules(p, &trial, lib)
                    && !progress.is_cancelled()
                {
                    if strict
                        && (reservation::gaps(&trial) > reservation::gaps(p)
                            || !routing_issues(&trial, lib).is_subset(&routing_issues(p, lib)))
                    {
                        continue;
                    }

                    *p = trial;
                    break 'layers;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miter_keeps_lane_spacing_and_rejects_reversed_inner_leg() {
        let line = [(0., 0.), (20., 0.), (30., 10.), (50., 10.)];
        let a = offset(&line, 1.).unwrap();
        let b = offset(&line, -1.).unwrap();
        for (left, right) in a.windows(2).zip(b.windows(2)) {
            let gap = segment_segment_distance(left[0], left[1], right[0], right[1]);
            assert!((gap - 2.).abs() < 1e-6);
        }
        assert!(offset(&[(0., 0.), (2., 0.), (2.1, 0.1), (2.1, 3.)], 1.).is_none());
    }
}
