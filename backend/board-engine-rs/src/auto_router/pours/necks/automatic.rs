//! Locate and open narrow corridors in native copper, on a private snapshot.
//! All distances below use board units except the erosion radius (millimetres)
//! and integer overlay coordinates (0.1 µm). Never use a marker as the neck
//! position: the marker is an anchor that can be many millimetres away.
use super::{necks, sites, Library};
use crate::common::{
    connectivity::board_connectivity,
    drc::{board_copper_drc_uncapped, board_manufacturing_drc},
};
use crate::common::{
    footprint::collect_part_pad_flashes,
    pour_geometry::{resolved_copper_regions, with_board_copper, CopperRegion},
    pour_neck,
};
use core_rs::{BoardTrace, Project};
use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};

fn cuts(reg: &CopperRegion, p: &Project, r: f64, out: &mut Vec<Gap>) -> Result<(), String> {
    let islands = reg.eroded(r)?;
    let active: Vec<_> = islands
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            p.board
                .vias
                .iter()
                .any(|v| {
                    v.net_name.as_ref() == Some(&reg.net_name)
                        && v.connects_layer(&reg.layer)
                        && k.contains_anchor(v.x, v.y)
                })
                .then_some(i)
        })
        .collect();
    if active.len() < 2 {
        return Ok(());
    }
    let mut edges = vec![];
    // Re-expand each minimum-width core just beyond its original radius.
    // Subtraction isolates the thin channels. Each channel touching two
    // different cores is a candidate link in the local connectivity graph.
    let expanded = islands
        .iter()
        .map(|k| k.eroded(-r - 0.0003))
        .collect::<Result<Vec<_>, _>>()?;
    let union: Vec<_> = expanded
        .iter()
        .flatten()
        .map(|k| k.dc_contours().clone())
        .collect();
    let mut overlay = Overlay::from_subj_and_clip(reg.dc_contours(), &union);
    let pieces = overlay.overlay(OverlayRule::Difference, FillRule::NonZero);
    for piece in pieces {
        let mut lo = [i64::MAX; 2];
        let mut hi = [i64::MIN; 2];
        for a in &piece[0] {
            lo[0] = lo[0].min(a.x);
            lo[1] = lo[1].min(a.y);
            hi[0] = hi[0].max(a.x);
            hi[1] = hi[1].max(a.y);
        }
        if (hi[0] - lo[0]).max(hi[1] - lo[1]) < 150 {
            continue;
        }
        let mut adj = vec![];
        for (i, e) in expanded.iter().enumerate() {
            if e.iter().any(|k| {
                piece[0].iter().any(|a| {
                    k.round_gap([a.x as f64 / 1000., a.y as f64 / 1000.], 0.02, 0.02)
                        .is_some_and(|d| d < 0.01)
                })
            }) {
                adj.push(i)
            }
        }
        if adj.len() == 2 {
            let mid = P(
                (lo[0] + hi[0]) as f64 / 2000.,
                (lo[1] + hi[1]) as f64 / 2000.,
            );
            if let Some(gap) = identify(p, reg, mid) {
                edges.push((adj[0], adj[1], gap))
            }
        }
    }
    // Prefer direct links between anchored islands. A long obstruction
    // shared by two adjacent cuts can open both in a single operation.
    let mut linked = BTreeSet::from([active[0]]);
    while let Some(&target) = active.iter().find(|i| !linked.contains(*i)) {
        let mut best = None;
        let mut consider = |rank: usize, steps: Vec<usize>| {
            if best
                .as_ref()
                .is_none_or(|(r, _): &(usize, Vec<usize>)| rank < *r)
            {
                best = Some((rank, steps))
            }
        };
        for (i, (a, b, g)) in edges.iter().enumerate() {
            let k = if *a == target {
                *b
            } else if *b == target {
                *a
            } else {
                continue;
            };
            if linked.contains(&k) {
                consider(g.rank(), vec![i]);
                continue;
            }
            for (j, (x, y, h)) in edges.iter().enumerate() {
                if (*x == k && linked.contains(y)) || (*y == k && linked.contains(x)) {
                    let common = g
                        .parts
                        .iter()
                        .any(|e| matches!(e, Item::Trace(_)) && h.parts.contains(e));
                    consider(
                        if common { 100 } else { 200 } + g.rank() + h.rank(),
                        vec![i, j],
                    );
                }
            }
        }
        let (_, path) =
            best.ok_or_else(|| format!("No local bridge for {} {}", reg.net_name, reg.layer))?;
        for i in path {
            let (a, b, g) = &edges[i];
            linked.insert(*a);
            linked.insert(*b);
            out.push(g.clone())
        }
    }
    Ok(())
}
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Add, Mul, Sub};
#[derive(Clone, Copy, Debug, Default)]
struct P(f64, f64);
impl Add for P {
    type Output = P;
    fn add(self, b: P) -> P {
        P(self.0 + b.0, self.1 + b.1)
    }
}
impl Sub for P {
    type Output = P;
    fn sub(self, b: P) -> P {
        P(self.0 - b.0, self.1 - b.1)
    }
}
impl Mul<f64> for P {
    type Output = P;
    fn mul(self, b: f64) -> P {
        P(self.0 * b, self.1 * b)
    }
}
impl P {
    fn dot(self, b: P) -> f64 {
        self.0 * b.0 + self.1 * b.1
    }
    fn norm(self) -> f64 {
        self.0.hypot(self.1)
    }
    fn unit(self) -> P {
        self * (1. / self.norm().max(1e-10))
    }
    fn normal(self) -> P {
        P(-self.1, self.0)
    }
    fn oct(self) -> P {
        let a = (self.1.atan2(self.0) / std::f64::consts::FRAC_PI_4).round()
            * std::f64::consts::FRAC_PI_4;
        P(a.cos(), a.sin())
    }
    fn close(self, b: P) -> bool {
        (self - b).norm() < 1e-6
    }
}
fn ends(t: &BoardTrace) -> [P; 2] {
    [P(t.x1, t.y1), P(t.x2, t.y2)]
}
fn set(t: &mut BoardTrace, i: usize, x: P) {
    if i == 0 {
        t.x1 = x.0;
        t.y1 = x.1
    } else {
        t.x2 = x.0;
        t.y2 = x.1
    }
}
fn project(x: P, [a, b]: [P; 2]) -> P {
    let u = (b - a).unit();
    a + u * ((x - a).dot(u).clamp(0., (b - a).norm()))
}
fn via(v: &core_rs::BoardVia) -> P {
    P(v.x, v.y)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Ord, PartialOrd)]
enum Item {
    Via(usize),
    Trace(usize),
}
impl Item {
    fn point(self, p: &Project, x: P, layer: &str) -> (P, f64) {
        match self {
            Self::Via(i) => {
                let v = &p.board.vias[i];
                (via(v), v.diameter_on(layer) / 2.)
            }
            Self::Trace(i) => {
                let t = &p.board.traces[i];
                let z = if t.bulge == 0. {
                    project(x, ends(t))
                } else {
                    t.chords()
                        .iter()
                        .map(|c| project(x, ends(c)))
                        .min_by(|a, b| (*a - x).norm().total_cmp(&(*b - x).norm()))
                        .unwrap_or(ends(t)[0])
                };
                (z, t.width / 2.)
            }
        }
    }
}
#[derive(Clone)]
struct Gap {
    parts: [Item; 2],
    mid: P,
    plane: String,
    layer: String,
    clr: f64,
    width: f64,
}
impl Gap {
    fn rank(&self) -> usize {
        let cost = self
            .parts
            .iter()
            .filter(|e| matches!(e, Item::Trace(_)))
            .count();
        cost * 20 + ((1. - self.width).max(0.) * 100.).round() as usize
    }
}
fn identify(p: &Project, c: &CopperRegion, mid: P) -> Option<Gap> {
    let z = p
        .board
        .zones
        .iter()
        .find(|z| z.net_name == c.net_name && z.layer == c.layer)?;
    let mut obs = vec![];
    let mut add = |e: Item, n: &Option<String>| {
        if n.as_ref() == Some(&c.net_name) {
            return;
        }
        let (x, r) = e.point(p, mid, &c.layer);
        let d = (x - mid).norm() - r - z.clearance;
        if d < p.design_rules.min_track_width * 1.5 {
            obs.push((d, e, n.clone(), x, r))
        }
    };
    for (i, v) in p.board.vias.iter().enumerate() {
        if v.connects_layer(&c.layer) {
            add(Item::Via(i), &v.net_name)
        }
    }
    for (i, t) in p.board.traces.iter().enumerate() {
        if t.layer == c.layer {
            add(Item::Trace(i), &t.net_name)
        }
    }
    obs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (_, a, n, x, r) = obs.first()?;
    let (_, b, _, y, s) = obs
        .iter()
        .find(|(_, _, m, y, _)| n != m && (*x - mid).unit().dot((*y - mid).unit()) < -0.6)?;
    let width = (*x - *y).norm() - r - s - 2. * z.clearance;
    if width >= p.design_rules.min_track_width {
        return None;
    }
    let mut parts = [*a, *b];
    parts.sort();
    Some(Gap {
        parts,
        mid,
        plane: c.net_name.clone(),
        layer: c.layer.clone(),
        clr: z.clearance,
        width,
    })
}
// Find the unique continuation of a trace at an unbranched joint.
fn joint(p: &Project, i: usize, side: usize) -> Option<(usize, usize)> {
    let t = &p.board.traces[i];
    let x = ends(t)[side];
    if p.board
        .vias
        .iter()
        .any(|v| v.net_name == t.net_name && v.connects_layer(&t.layer) && via(v).close(x))
    {
        return None;
    }
    let mut next = None;
    for (j, u) in p.board.traces.iter().enumerate() {
        if j == i || u.layer != t.layer || u.net_name != t.net_name {
            continue;
        }
        if let Some(k) = ends(u).iter().position(|y| x.close(*y)) {
            if next.is_some() {
                return None;
            }
            next = Some((j, k))
        }
    }
    next
}
// Translate a straight, preserving tangency by translating each fillet
// up to the next line. Return its endpoints' displacement per unit offset.
fn stretch(p: &Project, i: usize, n: P) -> Option<Vec<(usize, usize, P)>> {
    let mut edit = vec![];
    for side in 0..2 {
        let mut at = (i, side);
        let mut chain = vec![at];
        loop {
            let (j, k) = joint(p, at.0, at.1)?;
            if j == i || chain.len() > 32 {
                return None;
            }
            let u = &p.board.traces[j];
            chain.push((j, k));
            if u.bulge == 0.
                && !(chain.len() > 2
                    && u.length() < p.design_rules.min_track_width
                    && joint(p, j, 1 - k).is_some_and(|(m, _)| p.board.traces[m].bulge != 0.))
            {
                let v = ends(u)[1] - ends(u)[0];
                if v.dot(n).abs() < 1e-7 {
                    return None;
                }
                let delta = v * (1. / v.dot(n));
                edit.extend(chain.into_iter().map(|(idx, s)| (idx, s, delta)));
                break;
            }
            at = (j, 1 - k);
            chain.push(at);
        }
    }
    Some(edit)
}
fn translate(p: &mut Project, edits: &[(usize, usize, P)], d: f64) {
    for &(i, k, m) in edits {
        let t = &mut p.board.traces[i];
        let x = ends(t)[k];
        set(t, k, x + m * d)
    }
}
fn normal(t: &BoardTrace) -> P {
    (ends(t)[1] - ends(t)[0]).unit().normal()
}
fn length(p: &Project, n: &str) -> f64 {
    crate::auto_router::net_total_length(p, n)
}
// Recover the length on another parallel-leg meander, or on the longest
// remaining straight bounded by tangential bends. The response is linear
// as long as no adjacent segment reverses.
fn compensate(
    p: &mut Project,
    net: &str,
    want: f64,
    blocked: &BTreeSet<usize>,
) -> Result<(), String> {
    let diff = want - length(p, net);
    if diff.abs() < 1e-7 {
        return Ok(());
    }
    let mut choices = vec![];
    for (i, t) in p.board.traces.iter().enumerate() {
        if t.net_name.as_deref() != Some(net) || t.bulge != 0. || blocked.contains(&i) {
            continue;
        }
        let dir = normal(t);
        let Some(edit) = stretch(p, i, dir) else {
            continue;
        };

        let mut derivatives = BTreeMap::new();
        for &(k, side, v) in &edit {
            derivatives.entry(k).or_insert([P::default(); 2])[side] = v
        }
        let mut slope = 0.;
        for (&j, v) in &derivatives {
            let a = ends(&p.board.traces[j]);
            slope += (a[1] - a[0]).unit().dot(v[1] - v[0]);
        }
        if slope.abs() < 0.1 {
            continue;
        }
        let step = diff / slope;
        if step.abs() > 2. * p.design_rules.min_track_width
            || derivatives.iter().any(|(&j, v)| {
                let a = ends(&p.board.traces[j]);
                let leg = a[1] - a[0];
                (leg + (v[1] - v[0]) * step).dot(leg) <= 0.
            })
        {
            continue;
        }
        let score = if slope.abs() > 1.99 {
            1e5 + t.length()
        } else {
            t.length()
        };
        choices.push((score, step, edit))
    }
    let (_, step, edit) = choices
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .ok_or_else(|| format!("No tuning span on {net}"))?;
    translate(p, &edit, step);
    if (length(p, net) - want).abs() > 1e-6 {
        return Err(format!("Length compensation failed on {net}"));
    }
    Ok(())
}
fn leg(p: &Project, i: usize) -> Vec<(usize, usize)> {
    let v = &p.board.vias[i];
    let x = via(v);
    let mut out = vec![];
    for (j, t) in p.board.traces.iter().enumerate() {
        if t.net_name != v.net_name {
            continue;
        }
        if let Some(k) = ends(t).iter().position(|a| (*a - x).norm() <= v.drill / 2.) {
            if p.board
                .vias
                .iter()
                .any(|u| via(u).close(x) && u.net_name == v.net_name && u.connects_layer(&t.layer))
            {
                out.push((j, k))
            }
        }
    }
    out
}
fn move_stack(p: &mut Project, i: usize, away: P, amount: f64, limit: f64) -> Option<P> {
    let legs = leg(p, i);
    let &(j, k) = legs.first()?;
    let t = &p.board.traces[j];
    let x = via(&p.board.vias[i]);
    let a = ends(t);
    let dir = (a[1 - k] - a[k]).unit();
    if dir.dot(away).abs() < 0.2 {
        return None;
    }
    let ray = dir * dir.dot(away).signum();
    let dest = a[k] + ray * ((amount - (a[k] - x).dot(away)) / ray.dot(away));
    if (dest - x).norm() > limit + 1e-6 {
        return None;
    }
    for &(j, k) in &legs {
        let t = &p.board.traces[j];
        let a = ends(t);
        if t.bulge != 0.
            || (a[1 - k] - dest).dot(a[1 - k] - a[k]) <= 0.
            || (dest - a[k]).dot(normal(t)).abs() > 1e-5
        {
            return None;
        }
    }
    let net = p.board.vias[i].net_name.clone();
    // Coincident stacked barrels move together, whichever span was selected.
    for v in &mut p.board.vias {
        if v.net_name == net && via(v).close(x) {
            v.x = dest.0;
            v.y = dest.1
        }
    }
    for (j, k) in legs {
        set(&mut p.board.traces[j], k, dest)
    }
    Some(dest)
}
fn clearance_ok(p: &Project, i: usize) -> bool {
    let v = &p.board.vias[i];
    p.board.traces.iter().all(|t| {
        if t.net_name == v.net_name {
            return true;
        }
        let d = p
            .board
            .vias
            .iter()
            .filter(|a| a.net_name == v.net_name && via(a).close(via(v)))
            .map(|a| a.diameter_on(&t.layer))
            .fold(0., f64::max);
        if d == 0. {
            return true;
        }
        let z = via(v);
        let gap = (d + t.width) / 2. + p.design_rules.min_via_track_clearance;
        if t.bulge == 0. {
            (project(z, ends(t)) - z).norm() >= gap - 1e-6
        } else {
            t.chords()
                .iter()
                .all(|u| (project(z, ends(u)) - z).norm() >= gap - 1e-6)
        }
    })
}
fn append(p: &mut Project, mut t: BoardTrace, a: P, b: P) {
    set(&mut t, 0, a);
    set(&mut t, 1, b);
    let mut k = p.board.traces.len();
    loop {
        t.id = format!("neck-{k}");
        if !p.board.traces.iter().any(|u| u.id == t.id) {
            break;
        }
        k += 1
    }
    p.board.traces.push(t)
}
fn brace(p: &mut Project, g: &Gap, center: P, tangent: P) {
    let w = p.design_rules.min_track_width;
    let h = tangent.oct() * (2. * w);
    let t = BoardTrace {
        id: String::new(),
        net_name: Some(g.plane.clone()),
        layer: g.layer.clone(),
        width: w,
        bulge: 0.,
        x1: 0.,
        y1: 0.,
        x2: 0.,
        y2: 0.,
    };
    append(p, t, center - h, center + h);
}
fn offset_line(p: &mut Project, i: usize, mid: P, dir: P, step: f64) -> Result<(), String> {
    let t = p.board.traces[i].clone();
    let [a, b] = ends(&t);
    let u = (b - a).unit();
    let d = dir * step;
    let margin = p.design_rules.min_track_width * 5.;
    let mut points = vec![a];
    for k in 0..2 {
        let z = ends(&t)[k];
        let v = u * (if k == 0 { 1. } else { -1. });
        let distance = (mid - z).dot(v);
        if distance > 2. * margin && t.length() > 4. * margin {
            let q = z + v * (distance - margin);
            if k == 0 {
                points.extend([q, q + v * step + d])
            } else {
                points.extend([q + v * step + d, q])
            }
        } else if distance < step && joint(p, i, k).is_some() {
            let (j, l) = joint(p, i, k).unwrap();
            let other = &mut p.board.traces[j];
            let leg = z - ends(other)[1 - l];
            if leg.dot(dir).abs() < 1e-8 {
                return Err("Parallel approach to detour".into());
            }
            let end = z + leg * (step / leg.dot(dir));
            set(other, l, end);
            if k == 0 {
                points[0] = end
            } else {
                points.push(end);
                break;
            }
        } else {
            points.push(z + v * step + d)
        }
        if k == 1 {
            points.push(b)
        }
    }
    set(&mut p.board.traces[i], 0, points[0]);
    set(&mut p.board.traces[i], 1, points[1]);
    for pair in points[1..].windows(2) {
        append(p, t.clone(), pair[0], pair[1])
    }
    Ok(())
}
fn coupled_bend(p: &mut Project, g: &Gap, arc: usize, line: usize) -> Option<()> {
    // The nose is a short straight between equal 45-degree arcs. Increase
    // both radii together. The tangent points retreat on the two legs.
    let w = p.design_rules.min_track_width;
    let (nose, _) = (0..2)
        .filter_map(|k| joint(p, arc, k))
        .filter(|&(j, _)| p.board.traces[j].bulge == 0.)
        .min_by(|a, b| {
            p.board.traces[a.0]
                .length()
                .total_cmp(&p.board.traces[b.0].length())
        })?;
    let a = ends(&p.board.traces[nose]);
    let center = (a[0] + a[1]) * 0.5;
    let t = &p.board.traces[line];
    if t.bulge != 0. {
        return None;
    }
    let n = normal(t);
    let dir = n * (project(center, ends(t)) - center).dot(n).signum();
    let clear =
        (project(center, ends(t)) - center).norm() - (p.board.traces[nose].width + t.width) / 2.;
    let need = w + 2. * p.design_rules.min_clearance + 0.02 - clear;
    if need <= 0. {
        return None;
    }
    let share = need.min(w * 0.36);
    let radius = share / (2f64.sqrt() - 1.);
    for (k, &end) in a.iter().enumerate() {
        let (j, u) = joint(p, nose, k)?;
        if (p.board.traces[j].sweep().abs() - std::f64::consts::FRAC_PI_4).abs() > 1e-5 {
            return None;
        }
        let (h, b) = joint(p, j, 1 - u)?;
        let leg = ends(&p.board.traces[h]);
        let x = leg[b] + (leg[1 - b] - leg[b]).unit() * radius;
        set(&mut p.board.traces[h], b, x);
        set(&mut p.board.traces[j], 1 - u, x);
        set(&mut p.board.traces[j], u, end - dir * share);
        set(&mut p.board.traces[nose], k, end - dir * share)
    }
    let edit = stretch(p, line, dir)?;
    translate(p, &edit, need - share);
    let z = center + dir * ((clear + w) * 0.5 + 0.5 * (need - 2. * share));
    brace(p, g, z, dir.normal());
    Some(())
}
fn solve(
    p: &mut Project,
    gaps: &[Gap],
    limit: f64,
    protected_nets: &BTreeSet<String>,
) -> Result<(), String> {
    let w = p.design_rules.min_track_width;
    let mut reserved = BTreeSet::new();
    let mut lengths = BTreeMap::new();
    for n in protected_nets {
        lengths.insert(n.clone(), length(p, n));
    }
    let mut shared = BTreeMap::<Item, usize>::new();
    for g in gaps {
        for e in g.parts {
            *shared.entry(e).or_default() += 1
        }
    }
    let mut done = BTreeSet::new();
    for g in gaps {
        let [a, b] = g.parts;
        let (x, _) = a.point(p, g.mid, &g.layer);
        let (y, _) = b.point(p, g.mid, &g.layer);
        let dir = (y - x).unit().oct();
        let deficit = w - g.width;
        let fail = || format!("No local solution at {} on {}", g.plane, g.layer);
        match (a, b) {
            (Item::Via(i), Item::Via(j)) => {
                let mut options = [(i, dir * (-1.)), (j, dir)];
                options.sort_by_key(|&(k, _)| {
                    p.board
                        .vias
                        .iter()
                        .filter(|u| via(u).close(via(&p.board.vias[k])))
                        .count()
                });
                let mut ok = false;
                for (k, n) in options {
                    if lengths.contains_key(p.board.vias[k].net_name.as_deref().unwrap_or("")) {
                        continue;
                    }
                    let mut q = p.clone();
                    if move_stack(&mut q, k, n, deficit + 0.03, limit).is_some()
                        && clearance_ok(&q, k)
                    {
                        *p = q;
                        ok = true;
                        break;
                    }
                }
                if !ok {
                    return Err(fail());
                }
            }
            (Item::Via(i), Item::Trace(j)) => {
                let t = &p.board.traces[j];
                let tuned = p
                    .board
                    .traces
                    .iter()
                    .any(|t| t.net_name == p.board.traces[j].net_name && t.bulge != 0.);
                let protected = p.board.diff_pair_constraints.iter().any(|pair| {
                    Some(&pair.plus_net) == t.net_name.as_ref()
                        || Some(&pair.minus_net) == t.net_name.as_ref()
                });

                if shared[&b] > 1 && tuned {
                    if !done.insert(j) {
                        continue;
                    }
                    let edit = stretch(p, j, dir).ok_or_else(fail)?;
                    translate(p, &edit, deficit + 0.02);
                    reserved.insert(j);
                } else if tuned || protected {
                    let mut ok = false;
                    let extend = (g.clr - p.design_rules.min_clearance).max(0.);
                    // Prefer opening the entire channel. Where the pour uses
                    // more clearance than a trace needs, try a shorter slide
                    // plus a positive copper bridge with clearance on both sides.
                    for step in [
                        deficit + 0.03,
                        deficit - 1.2 * extend,
                        deficit - 1.65 * extend,
                    ] {
                        if step < 0. {
                            continue;
                        }
                        let mut q = p.clone();
                        if let Some(m) = move_stack(&mut q, i, dir * (-1.), step, limit) {
                            if !clearance_ok(&q, i) {
                                continue;
                            }
                            if step < deficit {
                                let (other, r) = b.point(&q, m, &g.layer);
                                let distance = (other - m).norm();
                                let z = m + dir
                                    * ((distance - r + q.board.vias[i].diameter_on(&g.layer) / 2.)
                                        * 0.5);
                                brace(&mut q, g, z, dir.normal())
                            }
                            *p = q;
                            ok = true;
                            break;
                        }
                    }
                    if !ok {
                        return Err(fail());
                    }
                } else {
                    let n = normal(t);
                    let axis = n * dir.dot(n).signum();
                    offset_line(p, j, g.mid, axis, deficit + 0.04)?;
                }
            }
            (Item::Trace(i), Item::Trace(j)) => {
                if p.board.traces[i].bulge != 0. || p.board.traces[j].bulge != 0. {
                    let (arc, line) = if p.board.traces[i].bulge != 0. {
                        (i, j)
                    } else {
                        (j, i)
                    };
                    coupled_bend(p, g, arc, line).ok_or_else(fail)?;
                    reserved.extend([arc, line]);
                } else {
                    let (k, out) = if p.board.traces[i].length() > p.board.traces[j].length() {
                        (i, dir * (-1.))
                    } else {
                        (j, dir)
                    };
                    let edit = stretch(p, k, out).ok_or_else(fail)?;
                    translate(p, &edit, deficit + 0.022);
                    reserved.insert(k);
                    // A parallel translation can squeeze the opposite side of
                    // the channel. Slide incident stacks as one atomic edit.
                    let mut blockers = vec![];
                    for (idx, v) in p.board.vias.iter().enumerate() {
                        if !v.connects_layer(&g.layer) || v.net_name == p.board.traces[k].net_name {
                            continue;
                        }
                        let u = via(v);
                        let foot = project(u, ends(&p.board.traces[k]));
                        let delta = u - foot;
                        let need = (p.board.traces[k].width + v.diameter_on(&g.layer)) * 0.5
                            + p.design_rules.min_via_track_clearance
                            - delta.norm();
                        if need > 0.0001 {
                            blockers.push((idx, delta.unit(), need + 0.02))
                        }
                    }
                    for (idx, away, need) in blockers {
                        move_stack(p, idx, away, need, limit).ok_or_else(fail)?;
                    }
                }
            }
            _ => return Err(fail()),
        }
    }
    for (n, total) in lengths {
        compensate(p, &n, total, &reserved)?
    }
    Ok(())
}

/// Search the entire native board without obstacle IDs. A candidate is only
/// returned after refill, physical connectivity, clearance and process checks.
/// Arc-bearing nets and differential pairs are automatically length-locked.
/// Supply additional straight-only matched nets in protected_nets.
pub fn plan_neck_repair(
    p: &Project,
    lib: &Library,
    max_via_travel_mm: f64,
    protected_nets: &BTreeSet<String>,
) -> Result<Option<Project>, String> {
    if !max_via_travel_mm.is_finite()
        || max_via_travel_mm <= 0.
        || !p.design_rules.jlcdfm_assembly_checks
        || p.board.imported_zone_fills.is_some()
    {
        return Err("Require positive travel, assembly checks and native fills".into());
    }
    let mut locks = protected_nets.clone();
    for pair in &p.board.diff_pair_constraints {
        locks.insert(pair.plus_net.clone());
        locks.insert(pair.minus_net.clone());
    }
    for t in &p.board.traces {
        if t.bulge != 0. {
            if let Some(n) = &t.net_name {
                locks.insert(n.clone());
            }
        }
    }
    let pads = collect_part_pad_flashes(p, lib);
    let regions = resolved_copper_regions(p, lib);
    let copper = with_board_copper(p, &pads, &regions);
    let before = pour_neck::issues(p, &pads, &regions, &copper);
    if before.is_empty() {
        return Ok(None);
    }
    let radius = pour_neck::minimum_neck_radius_mm(p.design_rules.min_track_width);
    let mut gaps = vec![];
    for c in &copper {
        if before.iter().any(|i| {
            i.location.as_ref().and_then(|l| l.net_name.as_ref()) == Some(&c.net_name)
                && i.detail.as_ref().is_some_and(|d| {
                    d.requirements
                        .iter()
                        .any(|r| r.field == "layer" && r.required_value == c.layer)
                })
        }) {
            cuts(c, p, radius, &mut gaps)?;
        }
    }
    if gaps.is_empty() {
        return Err("No repairable via or trace corridor".into());
    }
    let mut q = p.clone();
    solve(&mut q, &gaps, max_via_travel_mm * 10., &locks)?;
    for (a, b) in p.board.vias.iter().zip(&q.board.vias) {
        if (via(a) - via(b)).norm() > max_via_travel_mm * 10. + 1e-6 {
            return Err(format!("Via travel exceeded for {}", a.id));
        }
    }
    for net in &locks {
        if (length(&q, net) - length(p, net)).abs() > 1e-6 {
            return Err(format!("Length changed on {net}"));
        }
    }
    if q.board
        .traces
        .iter()
        .any(|t| !t.length().is_finite() || t.length() <= 1e-8)
    {
        return Err("Degenerate track".into());
    }
    if !necks(&q, lib)?.is_empty() {
        return Err("Incomplete neck repair after refill".into());
    }
    if let Some(i) = board_copper_drc_uncapped(&q, lib).first() {
        return Err(i.message.clone());
    }
    let audit = crate::auto_router::diagnostics::hdi::audit(&q, lib);
    if [
        "endpoint_gaps",
        "pair_issues",
        "reference_issues",
        "intent_issues",
    ]
    .iter()
    .any(|k| audit[*k] != 0)
        || audit["continuous_reference"] != true
    {
        return Err(format!("Route audit failed: {audit}"));
    }
    if !board_connectivity(&q, lib).open_connections.is_empty() {
        return Err("Unrouted connections after refill".into());
    }
    if sites(&board_manufacturing_drc(p, lib))? != sites(&board_manufacturing_drc(&q, lib))? {
        return Err("Via-in-pad coverage or process qualification changed".into());
    }
    Ok(Some(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(id: &str, a: P, b: P) -> BoardTrace {
        serde_json::from_value(serde_json::json!({
            "id":id,"net_name":"D","layer":"front_copper","width":0.8,
            "x1":a.0,"y1":a.1,"x2":b.0,"y2":b.1
        }))
        .unwrap()
    }

    #[test]
    fn tuning_preserves_joints_and_fixed_ends() {
        let mut p = Project::new("meander");
        p.design_rules.min_track_width = 0.8;
        let start = P(2., 2.);
        let end = P(8., 2.);
        p.board.traces = vec![
            trace("a", start, P(2., 8.)),
            trace("b", P(2., 8.), P(8., 8.)),
            trace("c", P(8., 8.), end),
        ];
        assert!(compensate(&mut p, "D", 19., &BTreeSet::from([1])).is_err());
        compensate(&mut p, "D", 19., &BTreeSet::new()).unwrap();
        let ts = &p.board.traces;
        assert!((length(&p, "D") - 19.).abs() < 1e-8);
        assert!(ends(&ts[0])[0].close(start) && ends(&ts[2])[1].close(end));
        assert!(ts.windows(2).all(|w| ends(&w[0])[1].close(ends(&w[1])[0])));
        p.board.traces.push(trace("branch", P(2., 8.5), P(1., 9.5)));
        assert!(stretch(&p, 1, P(0., 1.)).is_none());
    }

    #[test]
    fn stack_moves_atomically_with_escape_and_obeys_travel() {
        let mut p = Project::new("stack");
        p.board.layer_count = 4;
        for (id, start, end) in [
            ("a", "front_copper", "in1_copper"),
            ("b", "in1_copper", "in2_copper"),
        ] {
            p.board.vias.push(
                serde_json::from_value(serde_json::json!({
                    "id":id,"x":5.,"y":5.,"net_name":"D","drill":0.75,"diameter":2.25,
                    "stack":{"kind":"micro","start_layer":start,"end_layer":end}
                }))
                .unwrap(),
            );
        }
        p.board.traces.push(trace("leg", P(5., 5.), P(12., 5.)));
        assert!(move_stack(&mut p, 1, P(1., 0.), 0.5, 0.4).is_none());
        assert!(p.board.vias.iter().all(|v| via(v).close(P(5., 5.))));
        let dest = move_stack(&mut p, 1, P(1., 0.), 0.5, 0.6).unwrap();
        assert!(dest.close(P(5.5, 5.)));
        assert!(p.board.vias.iter().all(|v| via(v).close(dest)));
        assert!(ends(&p.board.traces[0])[0].close(dest));
    }

    #[test]
    fn requires_native_assembly_checks_and_valid_budget() {
        let mut p = Project::new("empty");
        let run = |p: &Project, mm| plan_neck_repair(p, &Library::new(), mm, &BTreeSet::new());
        p.design_rules.jlcdfm_assembly_checks = false;
        assert!(run(&p, 0.08).is_err());
        p.design_rules.jlcdfm_assembly_checks = true;
        assert!(run(&p, f64::NAN).is_err());
        assert!(run(&p, 0.08).unwrap().is_none());
    }

    #[test]
    fn locates_cut_away_from_anchor_and_opens_it_without_ids() {
        let mut p = Project::new("plane");
        p.board.layer_count = 4;
        p.design_rules.min_track_width = 0.8;
        p.design_rules.jlcdfm_assembly_checks = true;
        p.board.zones.push(
            serde_json::from_value(serde_json::json!({
                "id":"plane","layer":"in1_copper","net_name":"GND",
                "outline":[[0,0],[40,0],[40,9.6],[0,9.6]],"clearance":0.9
            }))
            .unwrap(),
        );
        for (id, n, x, y) in [
            ("west", "GND", 5., 4.8),
            ("east", "GND", 35., 4.8),
            ("fixed", "A", 20., 2.5),
            ("escape", "D", 20., 7.1),
        ] {
            p.board.vias.push(
                serde_json::from_value(serde_json::json!({
                    "id":id,"x":x,"y":y,"net_name":n,"drill":0.75,"diameter":2.25,
                    "stack":{"kind":"micro","start_layer":"front_copper","end_layer":"in1_copper"}
                }))
                .unwrap(),
            );
        }
        p.board
            .traces
            .push(trace("escape-leg", P(20., 7.1), P(20., 16.)));
        let lib = Library::new();
        assert_eq!(necks(&p, &lib).unwrap().len(), 1);
        let regions = resolved_copper_regions(&p, &lib);
        let mut gaps = vec![];
        for c in with_board_copper(&p, &[], &regions) {
            if c.net_name == "GND" && c.layer == "in1_copper" {
                cuts(&c, &p, pour_neck::minimum_neck_radius_mm(0.8), &mut gaps).unwrap();
            }
        }
        assert_eq!(gaps.len(), 1);
        assert!(solve(&mut p.clone(), &gaps, 0.4, &BTreeSet::from(["D".into()])).is_err());
        solve(&mut p, &gaps, 0.4, &BTreeSet::new()).unwrap();
        assert!(necks(&p, &lib).unwrap().is_empty());
    }
}
