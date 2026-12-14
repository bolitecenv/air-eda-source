//! Estimate competing escape channels before placing any generated copper.
//! Coordinates are in 0.1 mm. The forecast is a soft cost, never clearance.
use super::*;
use crate::common::footprint::PadLayer;
type Tile = (usize, i32, i32);
fn tile(layer: usize, (x, y): P) -> Tile {
    (layer, (x / 2.).round() as i32, (y / 2.).round() as i32)
}
const AXES: [P; 8] = [
    (1., 0.),
    (1., 1.),
    (0., 1.),
    (-1., 1.),
    (-1., 0.),
    (-1., -1.),
    (0., -1.),
    (1., -1.),
];

struct Exit {
    at: P,
    end: P,
    layer: usize,
    depth: usize,
    pin: String,
}
#[derive(Default)]
pub(in crate::auto_router::islands) struct Plan {
    exits: BTreeMap<String, Vec<Exit>>,
    ranks: BTreeMap<String, usize>,
    pub(super) windows: Vec<(P, P)>,
}

impl Plan {
    pub(in crate::auto_router::islands) fn rank(&self, n: &str) -> usize {
        self.ranks.get(n).copied().unwrap_or(usize::MAX)
    }
    pub(in crate::auto_router::islands) fn guide(&self, m: &mut Map, n: &str) {
        m.escape_cost.clear();
        let Some(exits) = self.exits.get(n) else {
            return;
        };
        m.escape_cost.resize(m.track.len(), 0);
        for e in exits {
            visit(&m.g, e.at, e.at, 12., |i, q| {
                let d = (q.0 - e.at.0).hypot(q.1 - e.at.1);
                if !(1.5..=12.).contains(&d) {
                    return;
                }
                let gap = point_segment_distance(q.0, q.1, e.at.0, e.at.1, e.end.0, e.end.1);
                for z in 0..m.layers.len() {
                    let cost = if z != e.layer {
                        5
                    } else if gap > 1.5 {
                        3
                    } else {
                        0
                    };
                    if cost > 0 {
                        m.escape_cost[z * m.n + i] = cost;
                    }
                }
            });
        }
    }
    pub(super) fn build(
        p: &Project,
        lib: &HashMap<String, ComponentFootprint>,
        routes: &[NetRoute],
        fixed: &BTreeSet<String>,
        progress: &ProgressReporter,
    ) -> Self {
        let mut plan = Self::default();
        let layers = copper_layers(p.board.layer_count);
        let Some((steps, _)) = p.design_rules.hdi_core(layers.len()) else {
            return plan;
        };
        let mut arrays = BTreeMap::<_, Vec<_>>::new();
        let pads = resolve_board_pads(p, lib);
        for pad in &pads {
            if !pad.plated
                && pad.round
                && (2.5..=4.).contains(&pad.w)
                && (pad.w - pad.h).abs() < 1e-6
            {
                arrays.entry(&pad.component_id).or_default().push(pad);
            }
        }
        let mut density = BTreeMap::new();
        let mut load = HashMap::<Tile, u32>::new();
        for array in arrays.values().filter(|a| a.len() >= 9) {
            let mut lo = (f64::INFINITY, f64::INFINITY);
            let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for pad in array {
                if progress.is_cancelled() {
                    return Self::default();
                }
                lo = (lo.0.min(pad.cx - 20.), lo.1.min(pad.cy - 20.));
                hi = (hi.0.max(pad.cx + 20.), hi.1.max(pad.cy + 20.));
                let nearby = array
                    .iter()
                    .filter(|a| (a.cx - pad.cx).hypot(a.cy - pad.cy) <= 6.)
                    .count();
                if nearby >= 3 {
                    density.insert(crate::common::connectivity::pad_token(pad), nearby);
                }
                let z = if pad.side == "back" {
                    layers.len() - 1
                } else {
                    0
                };
                *load.entry(tile(z, (pad.cx, pad.cy))).or_default() += 16;
            }
            plan.windows.push((lo, hi));
        }
        let mut pins = vec![];
        for r in routes {
            if r.anchors.len() != 2 || !bridge::unconstrained(p, &r.name, fixed) {
                continue;
            }
            for i in 0..2 {
                let a = &r.anchors[i];
                if let Some(&count) = density.get(&a.label) {
                    pins.push((Reverse(count), &r.name, a, &r.anchors[1 - i]));
                }
            }
        }
        pins.sort_by_key(|(d, n, a, _)| (*d, *n, &a.label));
        for (_, name, a, b) in pins {
            if progress.is_cancelled() {
                return Self::default();
            }
            let at = (a.x, a.y);
            let target = (b.x, b.y);
            let back = a.layer == PadLayer::Back;
            // Route the most enclosed balls first. Score six samples across
            // the first 1.2 mm. Prefer shallow vias and preserve plane layers.
            let mut best = None;
            for depth in 0..=steps + 1 {
                let z = if back {
                    layers.len() - 1 - depth
                } else {
                    depth
                };
                for (dx, dy) in AXES {
                    let unit = dx.hypot(dy);
                    let point = |d: f64| (a.x + dx * d / unit, a.y + dy * d / unit);
                    let end = point(12.);
                    let distance = (end.0 - target.0).hypot(end.1 - target.1);
                    let mut cost = distance + depth as f64 * 2.;
                    if p.board
                        .zones
                        .iter()
                        .any(|plane| plane.layer == layers[z] && plane.net_name != *name)
                    {
                        cost += 8.;
                    }
                    for k in 1..=6 {
                        let key = tile(z, point(2. * k as f64));
                        cost += load.get(&key).copied().unwrap_or(0) as f64;
                    }
                    if best.as_ref().is_none_or(|&(old, _, _, _)| cost < old) {
                        best = Some((cost, end, z, depth));
                    }
                }
            }
            if let Some((_, end, layer, depth)) = best {
                for k in 1..=6 {
                    let t = k as f64 / 6.;
                    let (_, x, y) = tile(
                        layer,
                        (at.0 + t * (end.0 - at.0), at.1 + t * (end.1 - at.1)),
                    );
                    for (i, j, w) in [(0, 0, 8), (1, 0, 2), (0, 1, 2), (-1, 0, 2), (0, -1, 2)] {
                        *load.entry((layer, x + i, y + j)).or_default() += w;
                    }
                }
                let rank = plan.ranks.len();
                plan.ranks.entry(name.clone()).or_insert(rank);
                plan.exits.entry(name.clone()).or_default().push(Exit {
                    at,
                    end,
                    layer,
                    depth,
                    pin: a.label.clone(),
                });
            }
        }
        plan
    }
    // The preflight copper is never installed. Only use the direction
    // and depth of verified standard drills as hints for the A* pass.
    pub(super) fn joint(
        p: &Project,
        lib: &HashMap<String, ComponentFootprint>,
        routes: &[NetRoute],
        fixed: &BTreeSet<String>,
        progress: &ProgressReporter,
    ) -> Option<Self> {
        if progress.is_cancelled() || p.board.diff_pair_constraints.is_empty() {
            return None;
        }
        let (probe, report) = crate::auto_router::diagnostics::hdi::evaluate(p, lib, false).ok()?;
        if report["verified"] != true || progress.is_cancelled() {
            return None;
        }
        let layers = copper_layers(p.board.layer_count);
        let mut plan = Self::default();
        let mut order = Vec::new();
        for r in routes {
            if !bridge::unconstrained(p, &r.name, fixed) || r.name.eq_ignore_ascii_case("GND") {
                continue;
            }
            let mut exits = vec![];
            for t in &probe.board.traces[p.board.traces.len()..] {
                if t.net_name.as_ref() != Some(&r.name) {
                    continue;
                }
                let Some(a) = r
                    .anchors
                    .iter()
                    .find(|a| (a.x - t.x1).hypot(a.y - t.y1) < 1e-6)
                else {
                    continue;
                };
                let layer = layers.iter().position(|l| l == &t.layer)?;
                let depth = if a.layer == PadLayer::Back {
                    layers.len() - 1 - layer
                } else {
                    layer
                };
                exits.push(Exit {
                    at: (t.x1, t.y1),
                    end: (t.x2, t.y2),
                    layer,
                    depth,
                    pin: a.label.clone(),
                });
            }
            if !exits.is_empty() {
                order.push((
                    exits.len() == r.anchors.len(),
                    Reverse((r.width * 1000.).round() as usize),
                    r.name.clone(),
                ));
                plan.exits.insert(r.name.clone(), exits);
            }
        }
        order.sort();
        for (_, _, n) in order {
            plan.ranks.insert(n, plan.ranks.len());
        }
        (!plan.is_empty()).then_some(plan)
    }
    pub(super) fn is_empty(&self) -> bool {
        self.exits.is_empty()
    }
    pub(super) fn names(&self) -> BTreeSet<String> {
        self.exits.keys().cloned().collect()
    }
    pub(super) fn launch(
        &self,
        p: &mut Project,
        lib: &HashMap<String, ComponentFootprint>,
        names: &BTreeSet<String>,
        progress: &ProgressReporter,
        corridors: &[reservation::Corridor],
    ) {
        let Some((steps, _)) = p.design_rules.hdi_core(p.board.layer_count) else {
            return;
        };
        for depth in (1..=steps + 1).rev() {
            let pins: BTreeSet<_> = names
                .iter()
                .filter_map(|n| self.exits.get(n))
                .flatten()
                .filter(|e| e.depth == depth)
                .map(|e| e.pin.as_str())
                .collect();
            if !pins.is_empty() {
                fanout_depth(p, lib, names, &pins, 3, progress, corridors, Some(depth));
            }
        }
    }
}
