//! Non-committing HDI launch analysis. A launch is a local piece of copper,
//! not a completed ratsnest connection or proof of an escape to the perimeter.
use super::*;
use crate::auto_router::islands::hdi::reservation;
use crate::common::{
    connectivity::pad_token,
    drc::board_copper_drc_uncapped,
    footprint::BoardPad,
    geometry::*,
    reference_plane::{inside_terminal, reference_layer, reference_plane_issues},
    via_clearance_scene::build_via_clearance_scene,
};
use core_rs::{BoardTrace, BoardVia, ViaKind, ViaStack};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type P = (f64, f64);
/// Final checks on the refilled candidate. A drag can affect pour
/// connectivity and pair references outside the moved section.
pub fn validate_arc_drag(
    before: &Project,
    after: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    net: &str,
) -> Result<(), String> {
    if (net_total_length(before, net) - net_total_length(after, net)).abs() > 1e-7 {
        return Err("arc drag changed the routed length".into());
    }
    validate_drag_connections(before, after, lib)
}

pub fn validate_drag_connections(
    before: &Project,
    after: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> Result<(), String> {
    let gaps = reservation::gaps(after);
    if gaps > 0 && gaps > reservation::gaps(before) {
        return Err("drag left an endpoint gap".into());
    }
    let issues = |p: &Project| {
        let mut issues = board_copper_drc_uncapped(p, lib);
        issues.extend(reference_plane_issues(p, lib));
        issues.extend(crate::common::drc::diff_pair_constraint_drc(p));
        issues
    };
    let found = issues(after);
    if !found.is_empty() {
        let mut old = issues(before);
        for issue in found {
            let Some(i) = old.iter().position(|v| v.code == issue.code && v.message == issue.message) else {
                return Err(issue.message);
            };
            old.swap_remove(i);
        }
    }
    if !reservation::supported(after, lib, 0) && reservation::supported(before, lib, 0) {
        return Err("drag interrupted reference copper".into());
    }
    let state = board_connectivity(after, lib);
    if !state.open_connections.is_empty() {
        let prior = board_connectivity(before, lib);
        for n in &prior.nets {
            if !state.nets.iter().any(|m| m.net_name == n.net_name && m.connected_segments >= n.connected_segments) {
                return Err(format!("drag disconnected {}", n.net_name));
            }
        }
    }
    Ok(())
}

/// Physical board checks after refill. An absent or single-terminal
/// polarity does not count as completed, even when it has no open edges.
pub fn audit(p: &Project, lib: &HashMap<String, ComponentFootprint>) -> Value {
    let state = board_connectivity(p, lib);
    let connected = |n: &str| {
        state.nets.iter().any(|s| {
            s.net_name == n
                && s.required_segments > 0
                && s.required_segments == s.connected_segments
        })
    };
    let mut complete = vec![];
    let mut partial = vec![];
    for q in &p.board.diff_pair_constraints {
        match (connected(&q.plus_net), connected(&q.minus_net)) {
            (true, true) => complete.push(&q.id),
            (false, false) => (),
            _ => partial.push(&q.id),
        }
    }
    json!({
        "complete_pairs":complete,
        "partial_pairs":partial,
        "pair_count":p.board.diff_pair_constraints.len(),
        "endpoint_gaps":reservation::gaps(p),
        "continuous_reference":reservation::supported(p,lib,0),
        "reference_issues":reference_plane_issues(p,lib).len(),
        "pair_issues":crate::common::drc::diff_pair_constraint_drc(p).len(),
        "intent_issues":crate::common::drc::design_intent_drc(p,lib).len()
    })
}

const EPS: f64 = 1e-7;
const REACH: f64 = 4.5;
fn rays(a: P) -> impl Iterator<Item = P> {
    (0..8).map(move |i| {
        let (y, x) = (i as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
        (a.0 + REACH * x, a.1 + REACH * y)
    })
}
fn keepout(p: &Project, z: &str, a: P, b: P, w: f64) -> bool {
    p.board.keepouts.iter().any(|k| {
        k.forbid_traces
            && k.layers.iter().any(|l| l == z)
            && (point_in_polygon(a.0, a.1, &k.outline)
                || point_in_polygon(b.0, b.1, &k.outline)
                || segment_polygon_boundary_distance(a, b, &k.outline) <= w / 2.)
    })
}
fn no_drill(p: &Project, at: P, r: f64) -> bool {
    p.board.keepouts.iter().any(|k| {
        k.forbid_vias
            && (point_in_polygon(at.0, at.1, &k.outline)
                || point_polygon_boundary_distance(at.0, at.1, &k.outline) <= r)
    })
}
fn widths(p: &Project, lib: &HashMap<String, ComponentFootprint>) -> BTreeMap<String, f64> {
    collect_net_routes(p, lib, None)
        .0
        .into_iter()
        .map(|r| {
            let width = if nets::is_power_net(&r.name) {
                r.width
            } else {
                nets::preferred_trace_width(p, &r.name, p.design_rules.default_track_width)
            };
            (r.name, width)
        })
        .collect()
}

#[derive(Default, Serialize)]
struct Probe {
    surface: usize,
    first_laser: usize,
    second_laser: usize,
    inner: usize,
    stops: BTreeMap<String, usize>,
}
impl Probe {
    fn accessible(&self) -> bool {
        self.surface + self.inner > 0
    }
}
/// Evaluate all pads in each *final* island on both snapshots. This avoids
/// attributing a representative pad's obstruction to the whole island.
pub fn compare_access(
    base: &Project,
    live: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> Result<Vec<Value>, String> {
    let pads = resolve_board_pads(live, lib);
    let regions = resolved_copper_regions(live, lib);
    let layers = copper_layers(live.board.layer_count);
    if base
        .design_rules
        .hdi_core(layers.len())
        .is_none_or(|(n, _)| n < 2)
    {
        return Err("requires two build-up layers".into());
    }
    let mut a = json!(base);
    let b = json!(live);
    for k in ["traces", "vias"] {
        let fixed = a["board"][k].as_array().ok_or("missing fixed copper")?;
        if !b["board"][k]
            .as_array()
            .is_some_and(|v| v.starts_with(fixed))
        {
            return Err(format!("fixed {k} changed"));
        }
        a["board"][k] = b["board"][k].clone();
    }
    if a != b {
        return Err("project differs outside generated copper".into());
    }
    let outline = board_outline_polygon(&base.board).ok_or("missing outline")?;
    let graphics = crate::common::copper_graphics::resolved(base, lib);
    let widths = widths(base, lib);
    let mut out = vec![];
    let mut by_net = BTreeMap::<_, Vec<_>>::new();
    for edge in board_connectivity(live, lib).open_connections {
        by_net.entry(edge.net_name.clone()).or_default().push(edge)
    }
    for (name, edges) in by_net {
        let roots = pour_pad_components(live, lib, &regions, &name);
        let mut groups = BTreeMap::<usize, Vec<_>>::new();
        let mut index = BTreeMap::new();
        for (pad, &id) in pads
            .iter()
            .filter(|a| a.net.as_ref() == Some(&name))
            .zip(&roots.pads)
        {
            index.insert(pad_token(pad), id);
            groups.entry(id).or_default().push(pad);
        }
        let width = *widths.get(&name).ok_or("unresolved route width")?;
        let probe = |p: &Project, group: &[&BoardPad]| {
            let mut result = Probe::default();
            for back in [false, true] {
                let z = |i: usize| if back { layers.len() - 1 - i } else { i };
                let scenes = [0, 1].map(|i| {
                    build_via_clearance_scene(
                        p,
                        &pads,
                        &name,
                        2.5,
                        1.,
                        (z(i).min(z(i + 1)), z(i).max(z(i + 1))),
                    )
                });
                for pad in group.iter().filter(|a| (a.side == "back") == back) {
                    let a = (pad.cx, pad.cy);
                    let clear = |l: usize| {
                        rays(a).any(|b| {
                            // A short step entirely inside an edge finger is not
                            // an exit. Continue the same ray past its land.
                            let b = if l == 0 && pad.land().point_sdf(b.0, b.1) <= 0. {
                                let scale = 1. + pad.w.max(pad.h) / (2. * REACH);
                                (a.0 + (b.0 - a.0) * scale, a.1 + (b.1 - a.1) * scale)
                            } else {
                                b
                            };
                            (l != 0 || pad.land().point_sdf(b.0, b.1) > 0.)
                                && !keepout(p, &layers[z(l)], a, b, width)
                                && cleanup::segment_clears_board(
                                    p,
                                    &pads,
                                    &p.board.traces,
                                    &graphics,
                                    Some(&outline),
                                    &layers[z(l)],
                                    Some(&name),
                                    width,
                                    a,
                                    b,
                                    &|_| false,
                                )
                        })
                    };
                    if clear(0) {
                        result.surface += 1
                    }
                    if pad.plated || no_drill(p, a, 1.25) {
                        *result.stops.entry("plated/keepout".into()).or_default() += 1;
                        continue;
                    }
                    for (i, scene) in scenes.iter().enumerate() {
                        if let Some(v) = scene.check(a.0, a.1, Some(&outline)) {
                            *result
                                .stops
                                .entry(format!(
                                    "{}: {:?} {}",
                                    i + 1,
                                    v.kind,
                                    v.target.unwrap_or_default()
                                ))
                                .or_default() += 1;
                            break;
                        }
                        if i == 0 {
                            result.first_laser += 1
                        } else {
                            result.second_laser += 1
                        }
                        if clear(i + 1) {
                            result.inner += 1;
                            break;
                        }
                    }
                }
            }
            result
        };
        let tests: BTreeMap<_, _> = groups
            .iter()
            .map(|(&id, g)| (id, (probe(base, g), probe(live, g))))
            .collect();
        for e in edges {
            let left = *index.get(&e.from).ok_or("unknown source pad")?;
            let right = *index.get(&e.to).ok_or("unknown target pad")?;
            let both = |f: fn(&(Probe, Probe)) -> bool| [left, right].iter().all(|i| f(&tests[i]));
            let kind = if both(|t| t.1.accessible()) {
                "local_exits"
            } else if both(|t| t.0.accessible()) {
                "lost_after_routing"
            } else {
                "limited_on_base"
            };
            let side = |id| {
                let (fixed, now) = &tests[&id];
                json!({"pads":groups[&id].len(),"base":fixed,"live":now})
            };
            out.push(json!({"net":name,"from":e.from,"to":e.to,"width_mm":width/10.,"category":kind,"a":side(left),"b":side(right)}));
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug)]
struct Exit {
    via: P,
    a: P,
    b: P,
    depth: usize,
    width: f64,
    hole: f64,
    land: f64,
}
struct Site<'a> {
    pad: &'a BoardPad,
    net: &'a str,
    pair: Option<usize>,
    options: Vec<Exit>,
}
fn distance(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
fn sep(a: P, t: Exit) -> f64 {
    point_segment_distance(a.0, a.1, t.a.0, t.a.1, t.b.0, t.b.1)
}

// A build-up via can touch a signal reference even if it never reaches the
// signal layer. Exempt only the verified overlap inside the mate's launch.
fn conflict(
    p: &Project,
    policy: &core_rs::ClearancePolicy,
    gap: f64,
    s: &Site,
    x: Exit,
    t: &Site,
    y: Exit,
) -> bool {
    if s.pad.side != t.pad.side {
        return false;
    }
    let (n, m) = (Some(s.net), Some(t.net));
    let mates = s.pair.is_some() && s.pair == t.pair;
    if mates && s.pad.component_id == t.pad.component_id && x.depth != y.depth {
        return true;
    }
    if x.depth > 0
        && y.depth > 0
        && distance(x.via, y.via) + EPS
            < policy.via_via_center_spacing(x.land, x.hole, n, y.land, y.hole, m, true)
    {
        return true;
    }
    if s.net == t.net {
        if x.depth != y.depth {
            return false;
        }
        // Adjacent power balls can share an exact centre joint. Never
        // duplicate a segment or accept two misaligned open tips.
        if distance(x.a, y.b) < EPS && distance(x.b, y.a) < EPS {
            return true;
        }
        if distance(x.a, y.b) < EPS || distance(x.b, y.a) < EPS {
            // At a shared node, reject a fold back onto the other trace.
            return (x.b.0 - x.a.0) * (y.b.0 - y.a.0) + (x.b.1 - x.a.1) * (y.b.1 - y.a.1) < -EPS;
        }
        return [x.a, x.b].iter().any(|&a| {
            [y.a, y.b].iter().any(|&b| {
                let d = distance(a, b);
                d > EPS && d <= (x.width + y.width) / 2. + EPS
            })
        });
    }
    let spacing = policy.track_track(n, m, &p.board.diff_pair_constraints).0;
    if x.depth == y.depth
        && segment_segment_distance(x.a, x.b, y.a, y.b) + EPS < (x.width + y.width) / 2. + spacing
    {
        return true;
    }
    for (a, u, b, v) in [(s, x, t, y), (t, y, s, x)] {
        if v.depth > 0
            && v.depth >= u.depth
            && sep(v.via, u) + EPS
                < (v.land + u.width) / 2.
                    + policy
                        .via_track(Some(b.net), Some(a.net))
                        .max(p.design_rules.via_trace_gap(v.land, v.hole))
        {
            return true;
        }
        if a.pair.is_none() || b.net.eq_ignore_ascii_case("GND") {
            continue;
        }
        if v.depth == 1
            && segment_segment_distance(u.a, u.b, v.a, v.b) + EPS < gap + (u.width + v.width) / 2.
        {
            return true;
        }
        if v.depth > 0
            && sep(v.via, u) + EPS < gap + (v.land + u.width) / 2.
            && !(mates
                && u.depth == v.depth
                && inside_terminal(
                    u.a,
                    u.b,
                    v.via,
                    u.width / 2.,
                    u.land / 2. + gap,
                    v.land / 2. + gap,
                ))
        {
            return true;
        }
    }
    false
}

// Shift each pair as a unit within the available annulus. Projection is
// only a candidate generator: subsequent clearance tests remain mandatory.
fn offsets(sites: &[Site], count: usize, gap: f64) -> Vec<P> {
    let mut delta = vec![(0., 0.); count];
    let pins: Vec<_> = sites
        .iter()
        .filter_map(|s| Some((s.pair?, (s.pad.cx, s.pad.cy), s.pad)))
        .collect();
    for _ in 0..48 {
        for (k, &(i, a, pad)) in pins.iter().enumerate() {
            for &(j, b, other) in &pins[..k] {
                if i == j || pad.component_id != other.component_id {
                    continue;
                }
                let d = distance(a, b);
                if d < EPS || d > 5. {
                    continue;
                }
                let dir = ((a.0 - b.0) / d, (a.1 - b.1) / d);
                let current =
                    d + (delta[i].0 - delta[j].0) * dir.0 + (delta[i].1 - delta[j].1) * dir.1;
                let step = (gap + 1.125 + 0.45 + 0.02 - current).max(0.) / 2.;
                for (id, sign) in [(i, 1.), (j, -1.)] {
                    let v = &mut delta[id];
                    v.0 += sign * step * dir.0;
                    v.1 += sign * step * dir.1;
                    let norm = v.0.hypot(v.1);
                    if norm > 0.124 {
                        v.0 *= 0.124 / norm;
                        v.1 *= 0.124 / norm
                    }
                }
            }
        }
    }
    delta
}

type Domains = Vec<Vec<usize>>;
struct Graph {
    owners: Vec<(usize, usize)>,
    edges: Vec<BTreeSet<usize>>,
    domains: Domains,
}
impl Graph {
    fn build(p: &Project, sites: &[Site], gap: f64) -> Self {
        let policy =
            core_rs::ClearancePolicy::for_nets(&p.design_rules, sites.iter().map(|s| s.net));
        let mut owners = vec![];
        let domains: Domains = sites
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (0..s.options.len())
                    .map(|j| {
                        owners.push((i, j));
                        owners.len() - 1
                    })
                    .collect()
            })
            .collect();
        let mut edges = vec![BTreeSet::new(); owners.len()];
        for (i, s) in sites.iter().enumerate() {
            for (j, t) in sites[..i].iter().enumerate() {
                if (s.pair.is_none() || s.pair != t.pair)
                    && distance((s.pad.cx, s.pad.cy), (t.pad.cx, t.pad.cy)) > 24.
                {
                    continue;
                }
                for &x in &domains[i] {
                    for &y in &domains[j] {
                        if conflict(
                            p,
                            &policy,
                            gap,
                            s,
                            s.options[owners[x].1],
                            t,
                            t.options[owners[y].1],
                        ) {
                            edges[x].insert(y);
                            edges[y].insert(x);
                        }
                    }
                }
            }
        }
        Self {
            owners,
            edges,
            domains,
        }
    }
    // A binary obstruction is stronger than losing a candidate to the
    // current assignment. Every sampled combination of these two sites
    // conflicts, even before any neighbours or ground fills are added.
    fn incompatible(&self, i: usize, j: usize) -> bool {
        !self.domains[i].is_empty()
            && !self.domains[j].is_empty()
            && self.domains[i]
                .iter()
                .all(|&v| self.domains[j].iter().all(|u| self.edges[v].contains(u)))
    }
    fn assign(
        &self,
        domains: &Domains,
        vars: &[usize],
        taken: &mut BTreeSet<usize>,
        budget: &mut usize,
    ) -> bool {
        if vars.is_empty() {
            return true;
        }
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let mut best = None;
        for &i in vars {
            let options: Vec<_> = domains[i]
                .iter()
                .copied()
                .filter(|&v| self.edges[v].is_disjoint(taken))
                .collect();
            if options.is_empty() {
                return false;
            }
            if best
                .as_ref()
                .is_none_or(|(_, o): &(usize, Vec<usize>)| options.len() < o.len())
            {
                best = Some((i, options))
            }
        }
        let (i, mut options) = best.unwrap();
        options.sort_by_key(|&x| self.edges[x].len());
        let rest: Vec<_> = vars.iter().copied().filter(|&j| i != j).collect();
        for x in options {
            taken.insert(x);
            if self.assign(domains, &rest, taken, budget) {
                return true;
            }
            taken.remove(&x);
        }
        false
    }
    // Start with all P/N sites. Try alternate subsets if the joint domain
    // is empty. A failed search never leaves a single polarity committed.
    fn pairs(&self, groups: &[Vec<usize>]) -> (BTreeSet<usize>, bool) {
        let mut budget = 100_000;
        let mut best = BTreeSet::new();
        let mut score = 0;
        for start in 0..groups.len() {
            let mut retained = vec![];
            for i in (0..groups.len()).map(|n| (n + start) % groups.len()) {
                if groups[i].is_empty() {
                    continue;
                }
                let mut test = retained.clone();
                test.push(i);
                let vars: Vec<_> = test
                    .iter()
                    .flat_map(|&j| groups[j].iter().copied())
                    .collect();
                let mut selection = BTreeSet::new();
                // Prune impossible combinations before branching. Constraints
                // between unrelated packages otherwise multiply the search.
                let mut domains = vec![vec![]; self.domains.len()];
                for &id in &vars {
                    domains[id] = self.domains[id].clone()
                }
                let mut changed = true;
                while changed {
                    changed = false;
                    for &j in &vars {
                        let n = domains[j].len();
                        let mut choices = std::mem::take(&mut domains[j]);
                        choices.retain(|&x| {
                            vars.iter().all(|&k| {
                                j == k || domains[k].iter().any(|y| !self.edges[x].contains(y))
                            })
                        });
                        changed |= n > choices.len();
                        domains[j] = choices;
                    }
                    if vars.iter().any(|&j| domains[j].is_empty()) {
                        break;
                    }
                }
                if self.assign(&domains, &vars, &mut selection, &mut budget) {
                    retained = test;
                    if retained.len() > score {
                        score = retained.len();
                        best = selection;
                    }
                }
                if budget == 0 || score == groups.len() {
                    break;
                }
            }
            if budget == 0 || score == groups.len() {
                break;
            }
        }
        (best, budget == 0)
    }
    // Repair a blocked site by reassigning its competing launches together.
    // Keep the original state if any displaced variable fails to return.
    fn repair(&self, sites: &[Site], taken: &mut BTreeSet<usize>, expand: bool) {
        let mut present = vec![false; sites.len()];
        for &x in taken.iter() {
            present[self.owners[x].0] = true
        }
        for i in 0..sites.len() {
            if present[i] || sites[i].pair.is_some() {
                continue;
            }
            let mut tests = vec![];
            for &x in &self.domains[i] {
                let hits: Vec<_> = self.edges[x].intersection(taken).copied().collect();
                if hits.len() <= 8 {
                    tests.push((hits, x))
                }
            }
            tests.sort_by_key(|(hits, _)| hits.len());
            for (mut hits, x) in tests {
                if expand {
                    // A directly displaced launch may itself need another
                    // neighbour to move. Keep this local search bounded.
                    let mut rivals = BTreeSet::new();
                    for &v in &hits {
                        for &alt in &self.domains[self.owners[v].0] {
                            if self.edges[alt].contains(&x) {
                                continue;
                            }
                            rivals.extend(self.edges[alt].intersection(taken).copied());
                        }
                    }
                    rivals.extend(hits);
                    if rivals.len() > 20 {
                        continue;
                    }
                    hits = rivals.into_iter().collect();
                }
                let vars: Vec<_> = hits.iter().map(|&v| self.owners[v].0).collect();
                let mut next = taken.clone();
                for old in hits {
                    next.remove(&old);
                }
                next.insert(x);
                if self.assign(&self.domains, &vars, &mut next, &mut 512) {
                    *taken = next;
                    present[i] = true;
                    break;
                }
            }
        }
    }
    fn extend(&self, sites: &[Site], taken: &mut BTreeSet<usize>) {
        let mut vars: Vec<_> = (0..sites.len())
            .filter(|&i| sites[i].pair.is_none())
            .collect();
        let mut blocked = vec![0usize; self.edges.len()];
        for &x in taken.iter() {
            for &v in &self.edges[x] {
                blocked[v] += 1
            }
        }
        while !vars.is_empty() {
            let open = |i: usize| self.domains[i].iter().filter(|&&v| blocked[v] == 0).count();
            let k = (0..vars.len())
                .min_by_key(|&k| (open(vars[k]), vars[k]))
                .unwrap();
            let i = vars.swap_remove(k);
            let Some(x) = self.domains[i]
                .iter()
                .copied()
                .filter(|&v| blocked[v] == 0)
                .min_by_key(|&v| self.edges[v].iter().filter(|&&u| blocked[u] == 0).count())
            else {
                continue;
            };
            taken.insert(x);
            for &v in &self.edges[x] {
                blocked[v] += 1
            }
        }
    }
}

fn place(project: &mut Project, layers: &[String], i: usize, s: &Site, exit: Exit) {
    let layer = |i: usize| {
        if s.pad.side == "back" {
            layers.len() - 1 - i
        } else {
            i
        }
    };
    for j in 0..exit.depth {
        project.board.vias.push(BoardVia {
            id: format!("probe-v-{i}-{j}"),
            x: exit.via.0,
            y: exit.via.1,
            net_name: Some(s.net.to_owned()),
            diameter: exit.land,
            drill: exit.hole,
            stack: Some(ViaStack {
                kind: ViaKind::Micro,
                start_layer: layers[layer(j).min(layer(j + 1))].clone(),
                end_layer: layers[layer(j).max(layer(j + 1))].clone(),
                filling: Some(true),
                capping: Some(true),
                layer_diameters: BTreeMap::new(),
            }),
        });
    }
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: format!("probe-t-{i}"),
        net_name: Some(s.net.to_owned()),
        layer: layers[layer(exit.depth)].clone(),
        width: exit.width,
        x1: exit.a.0,
        y1: exit.a.1,
        x2: exit.b.0,
        y2: exit.b.1,
    });
}

// The expanded reserve around a failed reference is intentionally
// conservative. Add excluded scalar sites back individually only when the
// refilled board still supports every chosen pair.
fn recover(
    project: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    sites: &[Site],
    graph: &Graph,
    original: &Domains,
    selected: &mut BTreeSet<usize>,
    choice: &mut [Option<Exit>],
    nt: usize,
) {
    let layers = copper_layers(project.board.layer_count);
    for (i, s) in sites.iter().enumerate() {
        if s.pair.is_some() || choice[i].is_some() || graph.domains[i].len() == original[i].len() {
            continue;
        }
        let mut opts: Vec<_> = original[i]
            .iter()
            .copied()
            .filter(|&v| graph.edges[v].is_disjoint(selected))
            .collect();
        opts.sort_by_key(|&v| {
            (
                s.options[graph.owners[v].1].depth == 1,
                graph.edges[v].len(),
            )
        });
        let mut checked = false;
        for v in opts {
            let exit = s.options[graph.owners[v].1];
            // Direction on L3 does not change the L2 antipad.
            if exit.depth == 2 && std::mem::replace(&mut checked, true) {
                continue;
            }
            let mut trial = project.clone();
            place(&mut trial, &layers, i, s, exit);
            if reservation::gaps(&trial) == 0
                && reservation::supported(&trial, lib, nt)
                && reference_plane_issues(&trial, lib).is_empty()
                && board_copper_drc_uncapped(&trial, lib).is_empty()
            {
                choice[i] = Some(exit);
                *project = trial;
                selected.insert(v);
                break;
            }
        }
    }
}

// A rejected cutout can become legal after moving its neighbours. Reopen
// the original domains locally, retaining all other choices and the pair
// membership. Validate against the actual refill after each exchange.
#[allow(clippy::too_many_arguments)]
fn repack(
    base: &Project,
    project: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    sites: &[Site],
    graph: &Graph,
    domains: &Domains,
    selected: &mut BTreeSet<usize>,
    choice: &mut [Option<Exit>],
) {
    let layers = copper_layers(base.board.layer_count);
    let nt = base.board.traces.len();
    for i in 0..sites.len() {
        if choice[i].is_some() || sites[i].pair.is_some() {
            continue;
        }
        let mut options = domains[i].clone();
        options.sort_by_key(|&x| {
            (
                graph.edges[x].intersection(selected).count(),
                graph.edges[x].len(),
            )
        });
        let mut attempts = 0;
        for x in options {
            let hits: Vec<_> = graph.edges[x].intersection(selected).copied().collect();
            if hits.is_empty() || hits.len() > 5 {
                continue;
            }
            let mut next = selected.clone();
            let mut vars = vec![];
            for y in hits {
                next.remove(&y);
                vars.push(graph.owners[y].0);
            }
            next.insert(x);
            if !graph.assign(domains, &vars, &mut next, &mut 1024) {
                continue;
            }
            attempts += 1;
            if attempts > 8 {
                break;
            }
            let mut trial = base.clone();
            let mut updated = choice.to_vec();
            for &id in &next {
                let (j, k) = graph.owners[id];
                updated[j] = Some(sites[j].options[k]);
            }
            for (j, e) in updated.iter().enumerate() {
                if let Some(e) = e {
                    place(&mut trial, &layers, j, &sites[j], *e);
                }
            }
            if reservation::gaps(&trial) == 0
                && reservation::supported(&trial, lib, nt)
                && reference_plane_issues(&trial, lib).is_empty()
                && board_copper_drc_uncapped(&trial, lib).is_empty()
                && crate::common::drc::design_intent_drc(&trial, lib).is_empty()
            {
                *project = trial;
                *selected = next;
                choice.copy_from_slice(&updated);
                break;
            }
        }
    }
}

/// Build a separate diagnostic project. No completed routes or stackup
/// settings are written to the caller's project.
pub fn evaluate(
    base: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    small: bool,
) -> Result<(Project, Value), String> {
    solve_launches(base, lib, small, false)
}

/// Optional comparison only. The laser centre and the prescribed trace
/// width are unchanged. The end cap must enclose the complete laser land.
pub fn compare_rails(
    base: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> Result<(Project, Value), String> {
    solve_launches(base, lib, false, true)
}

fn solve_launches(
    base: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    small: bool,
    rails: bool,
) -> Result<(Project, Value), String> {
    let layers = copper_layers(base.board.layer_count);
    if base
        .design_rules
        .hdi_core(layers.len())
        .is_none_or(|(step, _)| step < 2)
        || base.board.imported_zone_fills.is_some()
        || !base.board.zone_fills.is_empty()
    {
        return Err("requires live 2-step HDI pours".into());
    }
    let pairs = &base.board.diff_pair_constraints;
    if pairs
        .iter()
        .any(|q| q.reference_layer.as_deref().map(reference_layer).as_ref() != Some(&layers[1]))
    {
        return Err("only L2 references supported".into());
    }
    let gap = base
        .board
        .zones
        .iter()
        .filter(|z| z.net_name.eq_ignore_ascii_case("GND") && z.layer == layers[1])
        .map(|z| z.clearance)
        .reduce(f64::max)
        .ok_or("no L2 GND")?;
    let pads = resolve_board_pads(base, lib);
    let graphics = crate::common::copper_graphics::resolved(base, lib);
    let outline = board_outline_polygon(&base.board).ok_or("missing outline")?;
    let widths = widths(base, lib);
    let mut counts = BTreeMap::new();
    let ball = |a: &BoardPad| a.round && !a.plated && (a.w - a.h).abs() < EPS;
    for a in &pads {
        if ball(a) {
            *counts.entry(&a.component_id).or_insert(0usize) += 1
        }
    }
    let array: Vec<_> = pads
        .iter()
        .filter(|a| ball(a) && counts[&a.component_id] >= 32)
        .collect();
    let mut sites = vec![];
    for &a in &array {
        let Some(n) = a.net.as_deref().filter(|n| widths.contains_key(*n)) else {
            continue;
        };
        let pair = pairs
            .iter()
            .position(|q| q.plus_net == n || q.minus_net == n);
        sites.push(Site {
            net: n,
            pad: a,
            pair,
            options: vec![],
        });
    }
    if sites.is_empty() {
        return Err("no connected BGA terminals".into());
    }
    let delta = offsets(&sites, pairs.len(), gap);
    let mut groups = vec![vec![]; pairs.len()];
    for (i, s) in sites.iter_mut().enumerate() {
        let a = s.pad;
        let width = widths[s.net];
        let at = (a.cx, a.cy);
        let layer = |i: usize| {
            if a.side == "back" {
                layers.len() - 1 - i
            } else {
                i
            }
        };
        let mut poses = vec![(at, 2.5, 1.)];
        if let Some(j) = s.pair {
            groups[j].push(i);
            if small {
                let (dx, dy) = delta[j];
                poses.insert(0, ((at.0 + dx, at.1 + dy), 2.25, 0.75));
            }
        }
        for (anchor, land, hole) in poses {
            for depth in 0..=2 {
                if depth > 0 {
                    if a.land().point_sdf(anchor.0, anchor.1) > -land / 2. + EPS
                        || no_drill(base, anchor, land / 2.)
                        || build_via_clearance_scene(
                            base,
                            &pads,
                            s.net,
                            land,
                            hole,
                            (
                                layer(depth - 1).min(layer(depth)),
                                layer(depth - 1).max(layer(depth)),
                            ),
                        )
                        .check(anchor.0, anchor.1, Some(&outline))
                        .is_some()
                    {
                        break;
                    }
                }
                if depth == 1 && s.pair.is_some() || depth == 0 && land < 2.5 {
                    continue;
                }
                let z = &layers[layer(depth)];
                for b in rays(anchor) {
                    let b = if s.pair.is_some() {
                        let ratio = if gap <= 2. { 4.0 / REACH } else { 4.3 / REACH };
                        (
                            anchor.0 + (b.0 - anchor.0) * ratio,
                            anchor.1 + (b.1 - anchor.1) * ratio,
                        )
                    } else if (depth == 0 || width >= 4.)
                        && array.iter().any(|p| {
                            p.component_id == a.component_id
                                && p.net == a.net
                                && distance((p.cx, p.cy), b) < 0.51
                                && (distance((p.cx, p.cy), anchor) - 4.).abs() < EPS
                        })
                    {
                        (
                            anchor.0 + (b.0 - anchor.0) * 4. / REACH,
                            anchor.1 + (b.1 - anchor.1) * 4. / REACH,
                        )
                    } else {
                        b
                    };
                    let mut starts = vec![(anchor, b)];
                    if rails && s.pair.is_none() && depth > 0 && width >= land + 1.5 {
                        // Keep 0.025 mm of copper beyond the complete land.
                        // Only move the cap along its own outgoing ray.
                        for shift in [0.25, 0.5] {
                            let k = shift / distance(anchor, b);
                            let delta = ((b.0 - anchor.0) * k, (b.1 - anchor.1) * k);
                            starts.push((
                                (anchor.0 + delta.0, anchor.1 + delta.1),
                                (b.0 + delta.0, b.1 + delta.1),
                            ));
                        }
                    }
                    for (start, b) in starts {
                        if keepout(base, z, start, b, width)
                            || !cleanup::segment_clears_board(
                                base,
                                &pads,
                                &base.board.traces,
                                &graphics,
                                Some(&outline),
                                z,
                                Some(s.net),
                                width,
                                start,
                                b,
                                &|_| false,
                            )
                        {
                            continue;
                        }
                        s.options.push(Exit {
                            via: anchor,
                            a: start,
                            b,
                            width,
                            depth,
                            hole,
                            land,
                        })
                    }
                }
            }
        }
    }
    // Require balanced polarity at every participating package.
    for (q, g) in pairs.iter().zip(&mut groups) {
        let mut balance = BTreeMap::new();
        for &i in g.iter() {
            let s = &sites[i];
            *balance.entry(&s.pad.component_id).or_insert(0i32) +=
                if s.net == q.plus_net { 1 } else { -1 }
        }
        if balance.values().any(|&v| v != 0) {
            g.clear()
        }
    }
    let mut graph = Graph::build(base, &sites, gap);
    let (initial, exhausted) = graph.pairs(&groups);
    let mut exclusions = vec![];
    for (i, s) in sites.iter().enumerate() {
        for (j, t) in sites[..i].iter().enumerate() {
            if graph.incompatible(i, j) {
                exclusions.push([pad_token(s.pad), pad_token(t.pad)]);
            }
        }
    }

    let mut winner = None;
    let initial_domains = graph.domains.clone();
    for expand in [false, true] {
        graph.domains = initial_domains.clone();
        let mut selected = initial.clone();
        let mut redispatch = 0;
        let mut retries = 0;
        loop {
            graph.extend(&sites, &mut selected);
            graph.repair(&sites, &mut selected, false);
            if expand {
                graph.repair(&sites, &mut selected, true);
            }
            let mut project = base.clone();
            let nt = project.board.traces.len();
            let mut rows = vec![];
            let mut choice = vec![None; sites.len()];
            for &v in &selected {
                let (i, k) = graph.owners[v];
                choice[i] = Some(sites[i].options[k]);
            }
            for (i, s) in sites.iter().enumerate() {
                let e = choice[i];
                if let Some(exit) = e {
                    place(&mut project, &layers, i, s, exit);
                }
            }
            let before = selected.len();
            if retries > 0 && reservation::supported(&project, lib, nt) {
                recover(
                    &mut project,
                    lib,
                    &sites,
                    &graph,
                    &initial_domains,
                    &mut selected,
                    &mut choice,
                    nt,
                );
            }
            if rails && expand && retries > 0 && reservation::supported(&project, lib, nt) {
                repack(
                    base,
                    &mut project,
                    lib,
                    &sites,
                    &graph,
                    &initial_domains,
                    &mut selected,
                    &mut choice,
                );
            }
            for (i, s) in sites.iter().enumerate() {
                let e = choice[i];
                rows.push(json!({"pad":pad_token(s.pad),"package":s.pad.component_id,"net":s.net,"pair":s.pair.map(|j|&pairs[j].id),"options":s.options.len(),"depth":e.map(|a|a.depth),"center":[s.pad.cx,s.pad.cy],"via_center":e.filter(|a|a.depth>0).map(|a|a.via),"start":e.map(|a|a.a),"end":e.map(|a|a.b),"width":widths[s.net],"land":e.filter(|e|e.depth>0).map(|e|e.land)}));
            }
            let included: Vec<_> = groups
                .iter()
                .enumerate()
                .filter(|(_, g)| !g.is_empty() && g.iter().all(|&i| choice[i].is_some()))
                .map(|(i, _)| &pairs[i].id)
                .collect();
            let issues = board_copper_drc_uncapped(&project, lib);
            let intent = crate::common::drc::design_intent_drc(&project, lib);
            let reference = reference_plane_issues(&project, lib);
            let unsupported = !reservation::supported(&project, lib, nt);
            let mut rejected = vec![];
            if unsupported {
                for pair in pairs {
                    let mut q = project.clone();
                    q.board.diff_pair_constraints = vec![pair.clone()];
                    if !reservation::supported(&q, lib, nt) {
                        rejected.push(pair.id.clone())
                    }
                }
            }
            let mut pair_selection: BTreeSet<usize> = selected
                .iter()
                .copied()
                .filter(|&v| sites[graph.owners[v].0].pair.is_some())
                .collect::<BTreeSet<_>>();
            if unsupported && retries > 0 && redispatch < 4 {
                // Rotate the rejected launches as a block. A hole near a pad
                // can isolate a pocket no matter how far away scalar nets move.
                let mut fixed = pair_selection.clone();
                let mut vars = vec![];
                let mut test = graph.domains.clone();
                for &x in &pair_selection {
                    let (i, _) = graph.owners[x];
                    if rejected.contains(&pairs[sites[i].pair.unwrap()].id) {
                        fixed.remove(&x);
                        vars.push(i);
                        test[i].retain(|&v| v != x);
                    }
                }
                if graph.assign(&test, &vars, &mut fixed, &mut 4096) {
                    redispatch += 1;
                    pair_selection = fixed;
                    selected = pair_selection.clone();
                    graph.domains = test;
                    continue;
                }
            }
            if unsupported && retries < 4 {
                // A locally legal antipad can still isolate a piece of ground.
                // Reserve a progressively wider return corridor for the affected
                // pairs only, then solve the remaining domains again.
                retries += 1;
                let mut removed = 0;
                for &x in &pair_selection {
                    let (i, j) = graph.owners[x];
                    if !rejected.contains(&pairs[sites[i].pair.unwrap()].id) {
                        continue;
                    }
                    let line = sites[i].options[j];
                    for (k, dom) in graph.domains.iter_mut().enumerate() {
                        let s = &sites[k];
                        if s.pair.is_some()
                            || s.net.eq_ignore_ascii_case("GND")
                            || s.pad.side == "back"
                        {
                            continue;
                        }
                        let before = dom.len();
                        dom.retain(|&v| {
                            let u = s.options[graph.owners[v].1];
                            let limit = gap + line.width / 2. + retries as f64 * 1.2;
                            u.depth == 0
                                || (sep(u.via, line) >= limit + u.land / 2.
                                    && (u.depth != 1
                                        || segment_segment_distance(u.a, u.b, line.a, line.b)
                                            >= limit + u.width / 2.))
                        });
                        removed += before - dom.len();
                    }
                }
                if removed > 0 {
                    selected = pair_selection.clone();
                    continue;
                }
            }
            let gaps = reservation::gaps(&project);
            let result = json!({"rail_caps":rails,"exclusive_sites":exclusions,"clearance":gap,"comparison_small":small,"array_pads":array.len(),"required":sites.len(),"selected":project.board.traces.len()-nt,"pairs":included,"direction_changes":redispatch,"recovered":selected.len()-before,"retries":retries,"pair_total":pairs.len(),"pair_budget_exhausted":exhausted,"sites":rows,"copper":issues.len(),"intent":intent.len(),"reference":reference.len(),"rejected":rejected,"unsupported":unsupported,"gaps":gaps,"verified":issues.is_empty()&&intent.is_empty()&&reference.is_empty()&&!unsupported&&gaps==0,"issues":issues.iter().chain(&reference).take(10).map(|i|&i.message).collect::<Vec<_>>()});
            let score = (result["verified"] == true, included.len(), selected.len());
            if winner.as_ref().is_none_or(|(old, _)| score > *old) {
                winner = Some((score, (project, result)))
            }
            break;
        }
    }
    Ok(winner.unwrap().1)
}

/// Build an independent pair of snapshots for an additional L4 GND
/// reference under L3. Do not reinterpret existing differential copper.
pub fn l4_comparison(
    base: &Project,
    live: &Project,
    lib: &HashMap<String, ComponentFootprint>,
) -> Result<(Project, Project, Value), String> {
    compare_access(base, live, lib)?;
    if live.board.layer_count != 10
        || live.design_rules.hdi_steps != Some(2)
        || live.board.imported_zone_fills.is_some()
        || !live.board.zone_fills.is_empty()
        || live.board.zones.iter().any(|z| z.layer == "in3_copper")
    {
        return Err("expected a 2+6+2 project with no existing L4 zones or cached fills".into());
    }
    let mut ground = live
        .board
        .zones
        .iter()
        .filter(|z| z.layer == "in1_copper" && z.net_name == "GND");
    let mut plane = ground.next().ok_or("missing L2 GND")?.clone();
    plane.id = "additional-ground-l4".into();
    plane.layer = "in3_copper".into();
    if ground.next().is_some() || live.board.zones.iter().any(|z| z.id == plane.id) {
        return Err("ambiguous GND zone or duplicate zone id".into());
    }
    let before = board_connectivity(live, lib);
    let unused = |n: &String| {
        before.open_connections.iter().any(|c| c.net_name == *n)
            && !live
                .board
                .traces
                .iter()
                .any(|t| t.net_name.as_ref() == Some(n))
            && !live
                .board
                .vias
                .iter()
                .any(|v| v.net_name.as_ref() == Some(n))
    };
    let mut a = base.clone();
    let mut b = live.clone();
    let mut moved = vec![];
    for (x, y) in a
        .board
        .diff_pair_constraints
        .iter_mut()
        .zip(&mut b.board.diff_pair_constraints)
    {
        if unused(&x.plus_net)
            && unused(&x.minus_net)
            && x.reference_layer.as_deref().map(reference_layer).as_deref() == Some("in1_copper")
        {
            x.reference_layer = Some("In3.Cu".into());
            y.reference_layer = x.reference_layer.clone();
            moved.push(x.id.clone());
        }
    }
    a.board.zones.push(plane.clone());
    b.board.zones.push(plane);
    let regions = resolved_copper_regions(&b, lib);
    let roots = pour_pad_components(&b, lib, &regions, "GND");
    let attached = regions
        .iter()
        .filter(|r| r.net_name == "GND")
        .zip(&roots.regions)
        .filter(|(r, root)| {
            r.layer == "in3_copper" && root.is_some_and(|i| roots.pads.contains(&i))
        })
        .count();
    if attached == 0
        || !board_copper_drc_uncapped(&b, lib).is_empty()
        || !reference_plane_issues(&b, lib).is_empty()
        || !reservation::supported(&b, lib, 0)
        || board_connectivity(&b, lib).open_connections.len() > before.open_connections.len()
    {
        return Err("comparison failed copper, GND connectivity or reference checks".into());
    }
    Ok((
        a,
        b,
        json!({"reassigned_pairs":moved,"grounded_l4_regions":attached}),
    ))
}

#[derive(Clone, Copy, PartialEq)]
pub enum RecoveryStage {
    Local,
    Extended,
    Transitions,
    Congestion,
    Trim,
}

/// Continue an exported HDI run from its exact original copper prefix.
pub fn complete(
    base: &Project,
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
    start: RecoveryStage,
) -> Result<(), String> {
    compare_access(base, p, lib)?;
    if p.board.traces[base.board.traces.len()..]
        .iter()
        .any(|t| !t.id.starts_with("ar-") && !t.id.starts_with("stitch-"))
        || p.board.vias[base.board.vias.len()..].iter().any(|v| {
            !v.id.starts_with("arv-") && !v.id.starts_with("ar-") && !v.id.starts_with("stitch-")
        })
    {
        return Err("expected an autorouter-generated suffix".into());
    }
    crate::auto_router::islands::hdi::resume_complete(
        p,
        lib,
        base.board.traces.len(),
        base.board.vias.len(),
        progress,
        start,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn graph(groups: &[&[usize]], conflicts: &[(usize, usize)]) -> Graph {
        let domains: Domains = groups.iter().map(|x| x.to_vec()).collect();
        let mut edges = vec![BTreeSet::new(); domains.iter().map(Vec::len).sum()];
        for &(a, b) in conflicts {
            edges[a].insert(b);
            edges[b].insert(a);
        }
        Graph {
            edges,
            domains,
            owners: vec![],
        }
    }
    #[test]
    fn incompatibility_requires_every_combination_to_fail() {
        let g = graph(
            &[&[0, 1], &[2, 3], &[4], &[]],
            &[(0, 2), (0, 3), (1, 2), (0, 4), (1, 4)],
        );
        assert!(!g.incompatible(0, 1));
        assert!(g.incompatible(0, 2));
        assert!(!g.incompatible(0, 3));
    }
    #[test]
    fn pair_search_revises_a_prior_choice_to_keep_both_pairs() {
        let g = graph(&[&[0, 1], &[2], &[3], &[4]], &[(0, 3)]);
        let (chosen, limit) = g.pairs(&[vec![0, 1], vec![2, 3]]);
        assert!(!limit);
        assert_eq!(chosen, BTreeSet::from([1, 2, 3, 4]));
    }
    #[test]
    fn polarity_is_never_committed_without_every_bga_end() {
        let g = graph(&[&[0], &[1], &[2], &[3], &[4], &[5]], &[(2, 3)]);
        let (chosen, limit) = g.pairs(&[vec![0, 1, 2, 3], vec![4, 5]]);
        assert!(!limit);
        assert_eq!(chosen, BTreeSet::from([4, 5]));
    }
    #[test]
    fn exhausted_branch_restores_previously_accepted_sites() {
        let g = graph(&[&[0], &[1], &[2]], &[]);
        let mut chosen = BTreeSet::from([0]);
        assert!(!g.assign(&g.domains, &[1, 2], &mut chosen, &mut 1));
        assert_eq!(chosen, BTreeSet::from([0]));
    }
    #[test]
    fn access_requires_the_same_fixed_copper() {
        let mut base = Project::new("base");
        base.design_rules = core_rs::DesignRulesConfig::jlcpcb_hdi(2);
        base.board.layer_count = 10;
        let mut changed = base.clone();
        changed.design_rules.min_track_width += 0.1;
        assert!(compare_access(&base, &changed, &HashMap::new())
            .unwrap_err()
            .contains("differs"));
    }
}
