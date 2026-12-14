//! Close short gaps between physically distinct pad-bearing copper islands
//! after grid routing. A second pass may reroute one owned blocker per gap.
use super::{cleanup::*, NetRoute, UnroutedConnection};
use crate::common::{
    connectivity::{board_connectivity, pour_pad_components},
    footprint::resolve_board_pads,
    geometry::{board_outline_polygon, closest_points_segment_segment, segment_segment_distance},
};
use crate::ComponentFootprint;
use core_rs::{BoardTrace, Project};
use std::collections::{BTreeSet, HashMap};

type Point = (f64, f64);
// World coordinates are tenths of a millimetre.
const LOCAL_RADIUS: f64 = 120.;

pub(super) fn unconstrained(p: &Project, net: &str, lengths: &BTreeSet<String>) -> bool {
    !lengths.contains(net)
        && !p
            .board
            .diff_pair_constraints
            .iter()
            .any(|pair| pair.plus_net == net || pair.minus_net == net)
        && !p
            .board
            .power_paths
            .iter()
            .any(|path| path.nets.iter().any(|n| n == net))
}

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

// A straight octilinear blocker can slide sideways while its two
// endpoints stay fixed. Both new turns are 45 degrees.
fn detours(t: &BoardTrace) -> impl Iterator<Item = [Point; 4]> {
    let (a, b) = ((t.x1, t.y1), (t.x2, t.y2));
    let len = distance(a, b);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let octilinear = dx.abs().min(dy.abs()).min((dx.abs() - dy.abs()).abs()) < 1e-6;
    [3., 5., 8., 12., 16., 24., 32.]
        .into_iter()
        .filter(move |d| octilinear && len >= 2. * d + 3.)
        .flat_map(move |d| {
            [-1., 1.].map(|side| {
                let (x, y) = (dx * d / len, dy * d / len);
                [
                    a,
                    (a.0 + x - side * y, a.1 + y + side * x),
                    (b.0 - x - side * y, b.1 - y + side * x),
                    b,
                ]
            })
        })
}

type Gap = (f64, usize, usize, Point, Point, String);

// Include interior copper even if both pads are on another layer.
// Sort by the left edge to avoid comparing distant tracks on large nets.
fn interior_gaps(
    gaps: &mut Vec<Gap>,
    layer: &str,
    groups: &[usize],
    traces: &[(&BoardTrace, usize)],
    vias: &[(&core_rs::BoardVia, usize)],
    moved: &BTreeSet<String>,
) {
    let mut tracks: Vec<_> = traces
        .iter()
        .copied()
        .filter(|(t, _)| t.layer == layer && !moved.contains(&t.id))
        .collect();
    tracks.sort_by(|(t, _), (u, _)| t.x1.min(t.x2).total_cmp(&u.x1.min(u.x2)));
    for (k, &(t, i)) in tracks.iter().enumerate() {
        for &(u, j) in &tracks[k + 1..] {
            if u.x1.min(u.x2) > t.x1.max(t.x2) + LOCAL_RADIUS {
                break;
            }
            if groups[i] == groups[j]
                || t.y1.min(t.y2) > u.y1.max(u.y2) + LOCAL_RADIUS
                || u.y1.min(u.y2) > t.y1.max(t.y2) + LOCAL_RADIUS
            {
                continue;
            }
            let (a, b) = closest_points_segment_segment(
                (t.x1, t.y1),
                (t.x2, t.y2),
                (u.x1, u.y1),
                (u.x2, u.y2),
            );
            let d = distance(a, b);
            if (3.0..=LOCAL_RADIUS).contains(&d) {
                gaps.push((d, i, j, a, b, layer.to_owned()));
            }
        }
    }
    for (k, &(v, i)) in vias.iter().enumerate() {
        if !v.connects_layer(layer) {
            continue;
        }
        let a = (v.x, v.y);
        for &(other, j) in &vias[k + 1..] {
            if groups[i] == groups[j] || !other.connects_layer(layer) {
                continue;
            }
            let b = (other.x, other.y);
            let d = distance(a, b);
            if (3.0..=LOCAL_RADIUS).contains(&d) {
                gaps.push((d, i, j, a, b, layer.to_owned()));
            }
        }
        for &(t, j) in &tracks {
            if groups[i] == groups[j] {
                continue;
            }
            let b = project_onto_segment(a, (t.x1, t.y1), (t.x2, t.y2)).1;
            let d = distance(a, b);
            if (3.0..=LOCAL_RADIUS).contains(&d) {
                gaps.push((d, i, j, a, b, layer.to_owned()));
            }
        }
    }
}

// A net may gain one connection while losing another. In particular, a
// blocker can have an interior tee. Each old pad group must remain intact.
pub(super) fn preserves_groups(old: &[usize], new: &[usize]) -> bool {
    let mut matched = HashMap::new();
    old.len() == new.len()
        && old
            .iter()
            .zip(new)
            .all(|(&a, &b)| *matched.entry(a).or_insert(b) == b)
}

// Slide the middle segment off the shortest path to get around a pad
// or a short obstruction. The lead-in and lead-out both meet it at 45°.
fn bypasses(a: Point, b: Point) -> Vec<Vec<Point>> {
    const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
    let mut out = vec![];
    for (x, y) in [(1., 0.), (0., 1.), (D, D), (-D, D)] {
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let run = dx * x + dy * y;
        let rise = -dx * y + dy * x;
        if run.abs() < rise.abs() + 3. {
            continue;
        }
        let (tx, ty) = (x * run.signum(), y * run.signum());
        for u in [
            rise * 0.5,
            rise.min(0.) - 4.,
            rise.max(0.) + 4.,
            rise.min(0.) - 8.,
            rise.max(0.) + 8.,
            rise.min(0.) - 16.,
            rise.max(0.) + 16.,
        ] {
            let v = u - rise;
            let middle = run.abs() - u.abs() - v.abs();
            if middle < 3. || (u * v < 0. && middle <= 10. + 1e-6) || u.abs().min(v.abs()) < 3. * D
            {
                continue;
            }
            let p = (a.0 - y * u + tx * u.abs(), a.1 + x * u + ty * u.abs());
            let q = (b.0 - y * v - tx * v.abs(), b.1 + x * v - ty * v.abs());
            out.push(vec![a, p, q, b]);
        }
    }
    let length = |p: &Vec<Point>| p.windows(2).map(|w| distance(w[0], w[1])).sum::<f64>();
    out.sort_by(|p, q| length(p).total_cmp(&length(q)));
    out
}

fn next_id(used: &mut BTreeSet<String>, serial: &mut usize) -> String {
    loop {
        *serial += 1;
        let id = format!("ar-bridge-{serial}");
        if used.insert(id.clone()) {
            return id;
        }
    }
}

pub(super) fn close_gaps(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    lengths: &BTreeSet<String>,
) -> Option<Vec<UnroutedConnection>> {
    repair_pass(project, library, routes, lengths, None)
}

// Commit direct bridges before considering displacement so a rejected
// detour cannot undo an earlier, independently validated connection.
pub(super) fn repair_pass(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    lengths: &BTreeSet<String>,
    movable: Option<&BTreeSet<String>>,
) -> Option<Vec<UnroutedConnection>> {
    if project.board.parts.iter().any(|p| {
        crate::common::footprint::resolve_part_geometry(&p.footprint_ref, library).is_none()
    }) {
        return None;
    }
    let before = board_connectivity(project, library);
    let selected: BTreeSet<_> = routes.iter().map(|r| r.name.as_str()).collect();
    let open: BTreeSet<_> = before
        .open_connections
        .iter()
        .map(|c| c.net_name.as_str())
        .collect();
    if open.is_disjoint(&selected) {
        return None;
    }
    let pads = resolve_board_pads(project, library);
    let regions = crate::common::pour_geometry::resolved_copper_regions(project, library);
    let graphics = crate::common::copper_graphics::resolved(project, library);
    let outline = board_outline_polygon(&project.board);
    let mut trial = project.clone();
    let mut used: BTreeSet<_> = project
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(project.board.vias.iter().map(|v| v.id.clone()))
        .chain(project.board.parts.iter().map(|p| p.id.clone()))
        .chain(project.board.copper_graphics.iter().map(|g| g.id.clone()))
        .chain(project.board.zones.iter().map(|z| z.id.clone()))
        .collect();
    let mut serial = 0;
    let mut moved = BTreeSet::new();
    let mut displaced_nets = BTreeSet::new();
    let mut gains = HashMap::new();
    for route in routes {
        let net = &route.name;
        if !open.contains(net.as_str()) || !unconstrained(project, net, lengths) {
            continue;
        }
        let roots = pour_pad_components(project, library, &regions, net);
        let mut groups = roots.pads.clone();
        let net_pads: Vec<_> = pads
            .iter()
            .filter(|p| p.net.as_ref() == Some(net))
            .collect();
        // Only a trace belonging to a pad-bearing island can close a gap.
        let representatives: HashMap<_, _> = groups
            .iter()
            .copied()
            .enumerate()
            .map(|(i, g)| (g, i))
            .collect();
        let traces: Vec<_> = project
            .board
            .traces
            .iter()
            .filter(|t| t.net_name.as_ref() == Some(net))
            .zip(&roots.traces)
            .filter_map(|(t, root)| representatives.get(root).map(|&j| (t, j)))
            .collect();
        let vias: Vec<_> = project
            .board
            .vias
            .iter()
            .filter(|v| v.net_name.as_ref() == Some(net))
            .zip(&roots.vias)
            .filter_map(|(v, r)| representatives.get(r).map(|&j| (v, j)))
            .collect();
        let mut gaps = vec![];
        for layer in super::copper_layers(project.board.layer_count) {
            for (i, p) in net_pads.iter().enumerate() {
                if !pad_on(p, &layer) {
                    continue;
                }
                let a = (p.cx, p.cy);
                let mut add = |j: usize, b: (f64, f64)| {
                    let distance = (a.0 - b.0).hypot(a.1 - b.1);
                    if groups[i] != groups[j] && (3.0..=LOCAL_RADIUS).contains(&distance) {
                        gaps.push((distance, i, j, a, b, layer.clone()));
                    }
                };
                for (j, q) in net_pads.iter().enumerate().take(i) {
                    if pad_on(q, &layer) {
                        add(j, (q.cx, q.cy));
                    }
                }
                for &(v, j) in &vias {
                    if v.connects_layer(&layer) {
                        add(j, (v.x, v.y));
                    }
                }
                for &(t, j) in &traces {
                    if t.layer == layer && groups[i] != groups[j] && !moved.contains(&t.id) {
                        add(j, project_onto_segment(a, (t.x1, t.y1), (t.x2, t.y2)).1);
                    }
                }
            }
            if movable.is_some() {
                interior_gaps(&mut gaps, &layer, &groups, &traces, &vias, &moved);
            }
        }
        gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
        if movable.is_some() {
            let mut seen = BTreeSet::new();
            gaps.retain(|(_, _, _, a, b, layer)| {
                let key = |p: Point| ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64);
                let (a, b) = (key(*a), key(*b));
                seen.insert((layer.clone(), a.min(b), a.max(b)))
            });
        }
        for (rank, (_, i, j, a, b, layer)) in gaps.into_iter().take(256).enumerate() {
            if groups[i] == groups[j] {
                continue;
            }
            let clear = |path: &[Point], net: &str, width: f64, traces: &[BoardTrace]| {
                path.windows(2).all(|w| {
                    distance(w[0], w[1]) >= 3. - 1e-6
                        && segment_clears_board(
                            project,
                            &pads,
                            traces,
                            &graphics,
                            outline.as_ref(),
                            &layer,
                            Some(net),
                            width,
                            w[0],
                            w[1],
                            &|_| false,
                        )
                })
            };
            let mut options = shortcuts(a, b);
            if movable.is_some() && rank < 32 {
                options.extend(bypasses(a, b));
            }
            let path = if let Some(path) = options
                .iter()
                .find(|p| clear(p, net, route.width, &trial.board.traces))
            {
                path
            } else {
                let Some(owned) = movable else {
                    continue;
                };
                let Some((path, index, detour)) = options.iter().find_map(|path| {
                    // A rip-up cannot fix a pad, via, graphic or outline collision.
                    if !clear(path, net, route.width, &[]) {
                        return None;
                    }
                    let mut blocked = trial.board.traces.iter().enumerate().filter(|(_, t)| {
                        t.layer == layer
                            && t.net_name.as_ref() != Some(net)
                            && path.windows(2).any(|w| {
                                segment_segment_distance(w[0], w[1], (t.x1, t.y1), (t.x2, t.y2))
                                    < (route.width + t.width) / 2.
                                        + project.design_rules.min_clearance
                                        - 1e-6
                            })
                    });
                    let (index, t) = blocked.next()?;
                    let other = t.net_name.as_deref()?;
                    if blocked.next().is_some()
                        || !owned.contains(&t.id)
                        || !selected.contains(other)
                        || !unconstrained(project, other, lengths)
                        || t.id.starts_with("lt-")
                        || t.id.starts_with("lm-")
                        || moved.contains(&t.id)
                    {
                        return None;
                    }
                    let gap = (route.width + t.width) / 2. + project.design_rules.min_clearance;
                    let detour = detours(t).find(|d| {
                        d.windows(2).all(|leg| {
                            path.windows(2).all(|w| {
                                segment_segment_distance(w[0], w[1], leg[0], leg[1]) >= gap - 1e-6
                            })
                        }) && clear(d, other, t.width, &trial.board.traces)
                    })?;
                    Some((path, index, detour))
                }) else {
                    continue;
                };
                let original = trial.board.traces[index].clone();
                moved.insert(original.id.clone());
                displaced_nets.insert(original.net_name.clone()?);
                for (k, w) in detour.windows(2).enumerate() {
                    let mut leg = BoardTrace {
                        x1: w[0].0,
                        y1: w[0].1,
                        x2: w[1].0,
                        y2: w[1].1,
                        ..original.clone()
                    };
                    if k == 0 {
                        trial.board.traces[index] = leg;
                    } else {
                        leg.id = next_id(&mut used, &mut serial);
                        trial.board.traces.push(leg);
                    }
                }
                path
            };
            for w in path.windows(2) {
                let id = next_id(&mut used, &mut serial);
                trial.board.traces.push(BoardTrace {
                    bulge: 0.0,
                    id,
                    net_name: Some(net.clone()),
                    layer: layer.clone(),
                    width: route.width,
                    x1: w[0].0,
                    y1: w[0].1,
                    x2: w[1].0,
                    y2: w[1].1,
                });
            }
            let (from, to) = (groups[j], groups[i]);
            for g in &mut groups {
                if *g == from {
                    *g = to;
                }
            }
            *gains.entry(net.as_str()).or_insert(0usize) += 1;
        }
    }
    if gains.is_empty() {
        return None;
    }
    // Refill can disconnect other islands. Require every expected gain and
    // preserve all other nets, then compare uncapped issue fingerprints.
    let after = board_connectivity(&trial, library);
    if !before.nets.iter().all(|n| {
        after.nets.iter().any(|m| {
            m.net_name == n.net_name
                && m.required_segments == n.required_segments
                && m.connected_segments
                    >= n.connected_segments + gains.get(n.net_name.as_str()).copied().unwrap_or(0)
        })
    }) || !routing_issue_fingerprints(&trial, library)
        .is_subset(&routing_issue_fingerprints(project, library))
    {
        return None;
    }
    if !displaced_nets.is_empty() {
        let refilled = crate::common::pour_geometry::resolved_copper_regions(&trial, library);
        for net in displaced_nets {
            let old = pour_pad_components(project, library, &regions, &net);
            let new = pour_pad_components(&trial, library, &refilled, &net);
            if !preserves_groups(&old.pads, &new.pads) {
                return None;
            }
        }
    }
    tracing::debug!(shifted = moved.len(), ?gains, "committed local connections");
    project.board.traces = trial.board.traces;
    Some(
        after
            .open_connections
            .into_iter()
            .filter(|c| selected.contains(c.net_name.as_str()))
            .map(|c| UnroutedConnection {
                net: c.net_name,
                from: c.from,
                to: c.to,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bypasses_keep_octilinear_leads_and_avoid_short_reversals() {
        for (a, b) in [
            ((0., 0.), (48., 0.)),
            ((65., 38.), (3., 2.)),
            ((4., 7.), (4., 62.)),
        ] {
            let paths = bypasses(a, b);
            assert!(!paths.is_empty());
            for path in paths {
                assert_eq!(path[0], a);
                assert_eq!(path[3], b);
                let mut signs = vec![];
                for w in path.windows(2) {
                    let (x, y) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                    assert!(x.hypot(y) >= 3. - 1e-6);
                    assert!(x.abs().min(y.abs()).min((x.abs() - y.abs()).abs()) < 1e-6);
                    signs.push((x, y));
                }
                let turn = |i: usize| signs[i].0 * signs[i + 1].1 - signs[i].1 * signs[i + 1].0;
                assert!(turn(0) * turn(1) >= 0. || distance(path[1], path[2]) > 10.);
            }
        }
    }
    #[test]
    fn a_new_connection_cannot_mask_a_lost_branch() {
        assert!(preserves_groups(&[1, 1, 2, 3], &[5, 5, 5, 6]));
        assert!(!preserves_groups(&[1, 1, 2, 3], &[5, 6, 6, 6]));
    }
}
