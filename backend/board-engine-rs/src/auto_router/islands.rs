//! Additive, fine-pitch A* over physical copper components. A pad, a barrel
//! or any point along a connected track can be the beginning or end of a path.
pub(super) mod dense;
pub(super) mod hdi;
use super::*;
use crate::{
    common::{
        connectivity::{board_connectivity, pour_pad_components},
        footprint::{collect_part_pad_flashes, resolve_board_pads},
        geometry::*,
        pour_geometry::resolved_copper_regions,
    },
    ComponentFootprint,
};
use core_rs::{BoardTrace, BoardVia, DesignRulesConfig, Project};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap},
};

type P = (f64, f64);
const BLOCK: u16 = u16::MAX;
const EMPTY: u32 = u32::MAX;

fn paint(v: &mut u16, id: u16) {
    if *v == 0 {
        *v = id;
    } else if *v != id {
        *v = BLOCK;
    }
}
fn free(v: u16, id: u16) -> bool {
    v == 0 || v == id
}

#[derive(Default)]
struct TurnContext {
    step: isize,
    base: u32,
    heading: Option<(isize, isize)>,
    previous: Option<isize>,
    avoid_detours: bool,
}

impl TurnContext {
    fn cost(&self, step: isize, dx: isize, dy: isize) -> u32 {
        if self.step == 0 || self.step == step {
            return 0;
        }
        // Discourage replacing a staircase with a single sharp corner.
        // In pours a long detour can sever a plane. Keep the S surcharge
        // below one axial step (10) there and allow more margin elsewhere.
        // Two successive 45-degree bends only form an S if the second
        // restores the heading from before the short middle leg.
        if self.heading.is_some_and(|(x, y)| x * dx + y * dy <= 0) {
            self.base + if self.avoid_detours { 48 } else { 100 }
        } else if self.previous == Some(step) {
            self.base + if self.avoid_detours { 8 } else { 24 }
        } else {
            self.base
        }
    }
}

struct Map<'a> {
    g: RouteGrid,
    layers: Vec<String>,
    n: usize,
    // Only the owner can traverse its copper. Overlapping foreign keepouts
    // always block, even if one of the overlapping objects is on this net.
    track: Vec<u16>,
    barrel: Vec<u16>,
    // Only HDI builds pay for per-layer partial-depth drill keepouts.
    partial: Option<Vec<u16>>,
    // Optional local raster for 0.25 mm laser lands. The 0.35 mm core
    // mask remains mandatory for buried spans even during fine search.
    laser: Option<Vec<u16>>,
    cost: Vec<u32>,
    parent: Vec<u32>,
    goal: Vec<u16>,
    rules: &'a DesignRulesConfig,
    width: f64,
    via: ViaSpec,
    penalize_jogs: bool,
    prefer_smooth: bool,
    tuning: Option<exchange::Tuning>,
    history: HashMap<usize, u32>,
    escape_cost: Vec<u8>,
    launch: Vec<P>,
}

fn visit(g: &RouteGrid, a: P, b: P, r: f64, mut f: impl FnMut(usize, P)) {
    let (x0, y0) = g.cell_of(a.0.min(b.0) - r, a.1.min(b.1) - r);
    let (x1, y1) = g.cell_of(a.0.max(b.0) + r, a.1.max(b.1) + r);
    for y in y0..=y1 {
        for x in x0..=x1 {
            f(y * g.cols + x, g.center(x, y));
        }
    }
}

impl Map<'_> {
    fn pos(&self, i: usize) -> P {
        self.g.center(i % self.g.cols, i % self.n / self.g.cols)
    }
    fn trace(&mut self, t: &BoardTrace, id: u16) {
        let Some(l) = self.layers.iter().position(|l| l == &t.layer) else {
            return;
        };
        let tr = (self.width + t.width) / 2. + self.rules.min_clearance;
        let vr = (self.via.diameter + t.width) / 2.
            + self.rules.via_trace_gap(self.via.diameter, self.via.drill)
            + self.tuning.map_or(0., |t| t.margin);
        // Allow for the distance between adjacent samples at corners.
        let tr = tr.hypot(self.g.cell * 0.708);
        visit(&self.g, (t.x1, t.y1), (t.x2, t.y2), tr.max(vr), |i, p| {
            let d = point_segment_distance(p.0, p.1, t.x1, t.y1, t.x2, t.y2);
            if d < tr {
                paint(&mut self.track[l * self.n + i], id);
            }
            if let Some(mask) = &mut self.partial {
                if d < (3.5 + t.width) / 2. + self.rules.via_trace_gap(3.5, 1.5) {
                    paint(&mut mask[l * self.n + i], id);
                }
            }
            if let Some(mask) = &mut self.laser {
                if d < (self.via.laser_land() + t.width) / 2. + self.rules.via_trace_gap(self.via.laser_land(), self.via.laser_drill) {
                    paint(&mut mask[l * self.n + i], id);
                }
            }
            if d < vr {
                paint(&mut self.barrel[i], id);
            }
        });
    }
    fn hole(&mut self, v: &BoardVia, id: u16) {
        let vr = ripup::via_spacing(
            self.rules,
            (self.via.diameter, self.via.drill),
            (v.diameter, v.drill),
        );
        let radii: Vec<_> = self
            .layers
            .iter()
            .map(|l| {
                if v.connects_layer(l) {
                    ((self.width + v.diameter_on(l)) / 2.
                        + self.rules.via_trace_gap(v.diameter_on(l), v.drill))
                    .hypot(self.g.cell * 0.708)
                } else {
                    0.
                }
            })
            .collect();
        let p = (v.x, v.y);
        visit(
            &self.g,
            p,
            p,
            radii.iter().copied().fold(vr, f64::max),
            |i, q| {
                let d = (q.0 - p.0).hypot(q.1 - p.1);
                for (l, &r) in radii.iter().enumerate() {
                    if d < r {
                        paint(&mut self.track[l * self.n + i], id);
                    }
                }
                if let Some(mask) = &mut self.partial {
                    for (l, layer) in self.layers.iter().enumerate() {
                        if v.connects_layer(layer)
                            && d < ripup::via_spacing(
                                self.rules,
                                (3.5, 1.5),
                                (v.diameter_on(layer), v.drill),
                            )
                        {
                            mask[l * self.n + i] = BLOCK;
                            if let Some(laser) = &mut self.laser {
                                if d < ripup::via_spacing(
                                    self.rules,
                                    (self.via.laser_land(), self.via.laser_drill),
                                    (v.diameter_on(layer), v.drill),
                                ) - 1e-8
                                {
                                    laser[l * self.n + i] = BLOCK;
                                }
                            }
                        }
                    }
                }
                if d < vr {
                    self.barrel[i] = BLOCK;
                }
            },
        );
    }

    // Price the incoming run once per expansion, not once per neighbor.
    // A via resets the run: the next layer can leave in any direction.
    fn turn_context(&self, u: usize, initial: bool) -> TurnContext {
        let prev = self.parent[u];
        if prev == EMPTY || prev as usize / self.n != u / self.n {
            return TurnContext::default();
        }
        let cols = self.g.cols;
        let dx = (u % cols) as isize - (prev as usize % cols) as isize;
        let dy = (u / cols) as isize - (prev as usize / cols) as isize;
        let step = u as isize - prev as isize;
        let mut turn = TurnContext {
            step,
            base: 32,
            heading: initial.then_some((dx, dy)),
            previous: None,
            avoid_detours: !self.penalize_jogs,
        };
        // The middle leg of an S counts as short through 1 mm. A diagonal
        // grid step is sqrt(2) times as long as an axial one.
        let span = if dx * dy == 0 {
            10.
        } else {
            10. * std::f64::consts::FRAC_1_SQRT_2
        };
        // Keep the old close-bend surcharge off pours: an unnecessary
        // detour can split a plane. Exchange passes keep their old costs.
        let depth = if initial {
            (span / self.g.cell) as usize + 1
        } else if self.penalize_jogs {
            (10. / self.g.cell) as usize
        } else {
            0
        };
        let mut back = prev as usize;
        for _ in 1..depth {
            let parent = self.parent[back];
            if parent == EMPTY || parent as usize / self.n != back / self.n {
                break;
            }
            let earlier = back as isize - parent as isize;
            if earlier != step {
                if self.penalize_jogs {
                    turn.base += 42;
                }
                if initial {
                    turn.previous = Some(earlier);
                }
                break;
            }
            back = parent as usize;
        }
        turn
    }

    fn search(
        &mut self,
        id: u16,
        starts: &[usize],
        ends: &[Vec<usize>],
        limit: usize,
    ) -> Option<(usize, Vec<usize>)> {
        self.solve(id, starts, ends, limit, None)
    }
    fn solve(
        &mut self,
        id: u16,
        starts: &[usize],
        ends: &[Vec<usize>],
        limit: usize,
        soft: Option<(&[u16], &[u16])>,
    ) -> Option<(usize, Vec<usize>)> {
        if starts.is_empty()
            || ends.is_empty()
            || ends.len() >= BLOCK as usize
            || ends.iter().all(Vec::is_empty)
        {
            return None;
        }
        let cols = self.g.cols;
        // On deep stacks keep the component side accessible for fanout.
        let surface = self
            .tuning
            .and_then(|t| t.surface)
            .unwrap_or(if self.layers.len() >= 6 { 8 } else { 0 });
        let mut x0 = cols;
        let mut x1 = 0;
        let mut y0 = self.g.rows;
        let mut y1 = 0;
        for (j, list) in ends.iter().enumerate() {
            for &u in list {
                self.goal[u] = j as u16 + 1;
                let (x, y) = (u % cols, u % self.n / cols);
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
        // Weighted octile lower bound to the bounding box of all targets.
        // This bounded pass prioritizes finding a path over proving optimality.
        // For dispersed islands a single bounding box may cover the whole
        // board. A coarse two-pass distance transform guides the repair
        // search toward the nearest occupied goal tile.
        let tiles = cols.div_ceil(8);
        let h = self.g.rows.div_ceil(8);
        let mut distance = Vec::new();
        if self.tuning.is_some() || (self.rules.hdi_steps.is_some() && ends.len() > 3) {
            distance = vec![1_000_000u32; tiles * h];
            for list in ends {
                for &u in list {
                    distance[(u % cols) / 8 + tiles * (u % self.n / cols / 8)] = 0;
                }
            }
            for i in 0..distance.len() {
                if i % tiles > 0 {
                    distance[i] = distance[i].min(distance[i - 1] + 112);
                }
                if i >= tiles {
                    distance[i] = distance[i].min(distance[i - tiles] + 112);
                    if i % tiles > 0 {
                        distance[i] = distance[i].min(distance[i - tiles - 1] + 160);
                    }
                    if i % tiles + 1 < tiles {
                        distance[i] = distance[i].min(distance[i - tiles + 1] + 160);
                    }
                }
            }
            for i in (0..distance.len()).rev() {
                if i % tiles + 1 < tiles {
                    distance[i] = distance[i].min(distance[i + 1] + 112);
                }
                if i + tiles < distance.len() {
                    distance[i] = distance[i].min(distance[i + tiles] + 112);
                    if i % tiles > 0 {
                        distance[i] = distance[i].min(distance[i + tiles - 1] + 160);
                    }
                    if i % tiles + 1 < tiles {
                        distance[i] = distance[i].min(distance[i + tiles + 1] + 160);
                    }
                }
            }
        }
        let heuristic = |x: usize, y: usize| {
            let dx = x.abs_diff(x.clamp(x0, x1)) as u32;
            let dy = y.abs_diff(y.clamp(y0, y1)) as u32;
            (14 * dx.max(dy) + 6 * dx.min(dy)).max(
                distance
                    .get(x / 8 + tiles * (y / 8))
                    .copied()
                    .unwrap_or(0)
                    .saturating_sub(140),
            )
        };
        let (pressure, via_pressure, via_cost) = self
            .tuning
            .map_or((0, 0, 260), |t| (t.pressure, t.via_pressure, t.via_cost));
        let mut queue = BinaryHeap::new();
        let mut changed = Vec::new();
        for &u in starts {
            self.cost[u] = 0;
            self.parent[u] = EMPTY;
            changed.push(u);
            queue.push(Reverse((heuristic(u % cols, u % self.n / cols), 0, u)));
        }
        let mut result = None;
        let mut count = 0;
        while let Some(Reverse((_, cost, u))) = queue.pop() {
            if cost != self.cost[u] {
                continue;
            }
            if self.goal[u] != 0 {
                let mut path = vec![u];
                let mut v = u;
                while self.parent[v] != EMPTY {
                    v = self.parent[v] as usize;
                    path.push(v);
                }
                result = Some((self.goal[u] as usize - 1, path));
                break;
            }
            count += 1;
            if count > limit {
                break;
            }
            let (x, y) = (u % cols, u % self.n / cols);
            let turn = self.turn_context(u, self.prefer_smooth);
            let bias = if self.launch.is_empty() {
                0
            } else {
                dense::via_bias(&self.launch, self.pos(u))
            };
            let mut offer = |v: usize, nc: u32| {
                let nc = nc
                    + u32::from(self.escape_cost.get(v).copied().unwrap_or(0))
                    + soft.map_or(0, |(tr, via)| {
                        let foreign = !free(tr[v], id);
                        let hit = u / self.n != v / self.n && !free(via[v % self.n], id);
                        self.history.get(&v).copied().unwrap_or(0)
                            + (if foreign { pressure } else { 0 })
                            + (if hit { via_pressure } else { 0 })
                    });
                if nc >= self.cost[v] || !free(self.track[v], id) {
                    return;
                }
                if self.cost[v] == EMPTY {
                    changed.push(v);
                }
                self.cost[v] = nc;
                self.parent[v] = u as u32;
                queue.push(Reverse((
                    nc + heuristic(v % cols, v % self.n / cols),
                    nc,
                    v,
                )));
            };
            for (dx, dy) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                if x.wrapping_add_signed(dx) >= cols || y.wrapping_add_signed(dy) >= self.g.rows {
                    continue;
                }
                let step = dy * cols as isize + dx;
                let bend = turn.cost(step, dx, dy);
                offer(
                    u.wrapping_add_signed(step),
                    cost + bend
                        + if u / self.n == 0 { surface } else { 0 }
                        + if dx * dy == 0 { 10 } else { 14 },
                );
            }
            let clear = free(self.barrel[u % self.n], id);
            if clear || self.partial.is_some() {
                for l in 0..self.layers.len() {
                    if l != u / self.n {
                        let extra = if self.rules.hdi_steps.is_some() {
                            let Some((lo, hi, kind)) =
                                hdi::transition(self.rules, self.layers.len(), u / self.n, l)
                            else {
                                continue;
                            };
                            if kind == core_rs::ViaKind::Through {
                                if !clear {
                                    continue;
                                }
                            } else if (if kind == core_rs::ViaKind::Micro {
                                self.laser.as_ref().or(self.partial.as_ref())
                            } else {
                                self.partial.as_ref()
                            })
                            .is_none_or(|mask| {
                                (lo..=hi).any(|z| !free(mask[z * self.n + u % self.n], id))
                            }) {
                                continue;
                            }
                            match kind {
                                core_rs::ViaKind::Micro => 0,
                                core_rs::ViaKind::Buried => 40,
                                _ => 120,
                            }
                        } else {
                            0
                        };
                        offer(l * self.n + u % self.n, cost + via_cost + extra + bias);
                    }
                }
            }
        }
        for u in changed {
            self.cost[u] = EMPTY;
        }
        for list in ends {
            for &u in list {
                self.goal[u] = 0;
            }
        }
        result
    }
}

fn build<'a>(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    width: f64,
    cell: f64,
    rules: &'a DesignRulesConfig,
) -> Option<Map<'a>> {
    build_map(p, lib, routes, width, cell, rules, None, None)
}

#[allow(clippy::too_many_arguments)]
fn build_map<'a>(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    width: f64,
    cell: f64,
    rules: &'a DesignRulesConfig,
    pair: Option<[&str; 2]>,
    window: Option<(P, P)>,
) -> Option<Map<'a>> {
    raster(p, lib, routes, width, cell, rules, pair, window, false)
}
#[allow(clippy::too_many_arguments)]
fn raster<'a>(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    width: f64,
    cell: f64,
    rules: &'a DesignRulesConfig,
    pair: Option<[&str; 2]>,
    window: Option<(P, P)>,
    precise: bool,
) -> Option<Map<'a>> {
    raster_with_via(
        p,
        lib,
        routes,
        width,
        cell,
        rules,
        pair,
        window,
        precise,
        ripup::via_spec_for_routes(p, routes),
    )
}

#[allow(clippy::too_many_arguments)]
fn raster_with_via<'a>(
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    width: f64,
    cell: f64,
    rules: &'a DesignRulesConfig,
    pair: Option<[&str; 2]>,
    window: Option<(P, P)>,
    precise: bool,
    via: ViaSpec,
) -> Option<Map<'a>> {
    let outline = board_outline_polygon(&p.board)?;
    let bounds = |k: usize| {
        outline
            .iter()
            .map(|a| a[k])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (v.min(a), v.max(b))
            })
    };
    let ((x0, x1), (y0, y1)) = (bounds(0), bounds(1));
    let ((x0, y0), (x1, y1)) = window.unwrap_or(((x0, y0), (x1, y1)));
    let layers = copper_layers(p.board.layer_count);
    if ((x1 - x0) / cell + 2.) * ((y1 - y0) / cell + 2.) * layers.len() as f64 > 22_000_000. {
        return None;
    }
    let g = RouteGrid::new(x0, y0, x1, y1, cell);
    let n = g.cols * g.rows;
    let size = n * layers.len();
    let mut m = Map {
        g,
        layers,
        n,
        track: vec![0; size],
        barrel: vec![0; n],
        laser: None,
        partial: rules.hdi_steps.map(|_| vec![0; size]),
        cost: vec![EMPTY; size],
        parent: vec![EMPTY; size],
        goal: vec![0; size],
        rules,
        width,
        via: via.with_stack(p),
        tuning: None,
        history: HashMap::new(),
        escape_cost: Vec::new(),
        launch: Vec::new(),
        penalize_jogs: p.board.zones.is_empty(),
        prefer_smooth: false,
    };
    let ids: HashMap<_, _> = routes
        .iter()
        .enumerate()
        .map(|(i, r)| (r.name.as_str(), i as u16 + 1))
        .collect();
    let owner = |net: Option<&str>| match pair {
        Some(names) if net.is_some_and(|n| names.contains(&n)) => 1,
        Some(_) => BLOCK,
        None => net.and_then(|s| ids.get(s).copied()).unwrap_or(BLOCK),
    };
    for i in 0..n {
        let (x, y) = m.pos(i);
        let gap = if point_in_polygon(x, y, &outline) {
            point_polygon_boundary_distance(x, y, &outline) - rules.min_edge_clearance
        } else {
            -1.
        };
        if gap < via.diameter / 2.
            || (rules.hdi_steps.is_some() && gap + rules.min_edge_clearance < 3.5 + via.drill / 2.)
        {
            m.barrel[i] = BLOCK;
            if let Some(mask) = &mut m.partial {
                for l in 0..m.layers.len() {
                    mask[l * n + i] = BLOCK;
                }
            }
        }
        if gap < (width / 2.).hypot(cell * 0.708) {
            for l in 0..m.layers.len() {
                m.track[i + l * n] = BLOCK;
            }
        }
    }
    if precise {
        m.laser = m.partial.clone();
    }
    for (flash, back) in collect_part_pad_flashes(p, lib) {
        let drill = nonplated_drill(&flash);
        let land = drill.unwrap_or_else(|| crate::common::pad_geometry::Land::from_pad(&flash));
        let id = if drill.is_some() {
            BLOCK
        } else {
            owner(flash.net.as_deref())
        };
        let drill_gap = rules.min_hole_clearance.unwrap_or(rules.min_clearance);
        let tr = (width / 2.
            + if drill.is_some() {
                drill_gap
            } else {
                rules.pad_track_clearance(flash.plated)
            })
        .hypot(cell * 0.708);
        let vr = via.diameter / 2.
            + if drill.is_some() {
                drill_gap
            } else {
                if rules.hdi_steps.is_some() {
                    rules.min_via_pad_clearance.max(2.)
                } else {
                    rules.min_via_pad_clearance
                }
            };
        let (w, h) = land.world_half_extents();
        visit(
            &m.g,
            (land.x - w, land.y - h),
            (land.x + w, land.y + h),
            tr.max(vr),
            |i, q| {
                let d = land.point_sdf(q.0, q.1);
                if d < vr {
                    m.barrel[i] = BLOCK;
                }
                if let Some(mask) = &mut m.partial {
                    // Only a build-up microvia can intersect an outer SMD
                    // land on a partial span. Keep mechanical margins for holes.
                    let clearance = if cell > 0.45 || drill.is_some() || flash.plated {
                        vr
                    } else {
                        m.via.laser_land() / 2. + rules.min_via_pad_clearance
                    };
                    if d < clearance {
                        for l in 0..m.layers.len() {
                            if drill.is_some()
                                || flash.plated
                                || l == if back { m.layers.len() - 1 } else { 0 }
                            {
                                mask[l * n + i] = BLOCK;
                            }
                        }
                    }
                }
                if let Some(mask) = &mut m.laser {
                    if drill.is_some() || flash.plated {
                        if d < vr {
                            for z in 0..m.layers.len() {
                                mask[z * n + i] = BLOCK;
                            }
                        }
                    } else if d < m.via.laser_land() / 2. + rules.min_via_pad_clearance - 1e-8 {
                        let z = if back { m.layers.len() - 1 } else { 0 };
                        paint(
                            &mut mask[z * n + i],
                            if d <= -m.via.laser_land() / 2. + 1e-8 && w.max(h) <= 4.
                                && (rules.fabrication_profile.is_none() || rules.via_in_pad_plan.covers(true)) {
                                id
                            } else {
                                BLOCK
                            },
                        );
                    }
                }
                if d < tr {
                    for l in 0..m.layers.len() {
                        if drill.is_some()
                            || flash.plated
                            || l == if back { m.layers.len() - 1 } else { 0 }
                        {
                            paint(&mut m.track[l * n + i], id);
                        }
                    }
                }
            },
        );
    }
    if rules.hdi_steps.is_some() || dense::enabled(p) {
        hdi::keepouts(&mut m, p);
    }
    for t in p
        .board
        .traces
        .iter()
        .chain(&crate::common::copper_graphics::resolved(p, lib))
    {
        m.trace(t, owner(t.net_name.as_deref()));
    }
    for v in &p.board.vias {
        m.hole(v, owner(v.net_name.as_deref()));
    }
    // Keep new via drills away from authored legends, including text strokes.
    let mut legend = |a: P, b: P, w: f64| {
        let radius = (w + via.drill) / 2. + 1.5;
        visit(&m.g, a, b, radius, |i, q| {
            if point_segment_distance(q.0, q.1, a.0, a.1, b.0, b.1) < radius {
                m.barrel[i] = BLOCK;
                if let Some(mask) = &mut m.partial {
                    for l in 0..m.layers.len() {
                        mask[l * n + i] = BLOCK;
                        if let Some(v) = &mut m.laser {
                            v[l * n + i] = BLOCK;
                        }
                    }
                }
            }
        });
    };
    use crate::common::{
        board_artwork::{physical_layer, text_strokes},
        board_graphics::silk_side,
    };
    for t in &p.board.traces {
        if silk_side(&t.layer).is_some() {
            legend((t.x1, t.y1), (t.x2, t.y2), t.width);
        }
    }
    for text in &p.board.texts {
        if silk_side(&physical_layer(
            p,
            text.owner_part_id.as_deref(),
            &text.layer,
        ))
        .is_none()
        {
            continue;
        }
        for stroke in text_strokes(p, lib, text) {
            for pair in stroke.points.windows(2) {
                legend(
                    (pair[0][0], pair[0][1]),
                    (pair[1][0], pair[1][1]),
                    stroke.width,
                );
            }
        }
    }
    Some(m)
}

fn endpoints(
    m: &Map,
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    net: &str,
    id: u16,
    roots: &crate::common::connectivity::PourPadComponents,
) -> Vec<Vec<usize>> {
    terminals(m, p, lib, net, id, roots, BTreeMap::new())
}

fn terminals(
    m: &Map,
    p: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    net: &str,
    id: u16,
    roots: &crate::common::connectivity::PourPadComponents,
    extra: BTreeMap<usize, Vec<usize>>,
) -> Vec<Vec<usize>> {
    let mut groups: BTreeMap<_, Vec<usize>> = roots.pads.iter().map(|&i| (i, vec![])).collect();
    for (root, points) in extra {
        if let Some(group) = groups.get_mut(&root) {
            group.extend(points);
        }
    }
    for (pad, r) in resolve_board_pads(p, lib)
        .iter()
        .filter(|a| a.net.as_deref() == Some(net))
        .zip(&roots.pads)
    {
        let land = pad.land();
        let a = (pad.cx, pad.cy);
        let list = groups.get_mut(r).unwrap();
        visit(&m.g, a, a, pad.w.max(pad.h), |i, q| {
            if land.point_sdf(q.0, q.1) <= 0. {
                for (l, layer) in m.layers.iter().enumerate() {
                    if cleanup::pad_on(pad, layer) {
                        list.push(l * m.n + i);
                    }
                }
            }
        });
    }
    for (t, r) in p
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.as_deref() == Some(net))
        .zip(&roots.traces)
    {
        let Some(list) = groups.get_mut(r) else {
            continue;
        };
        let Some(l) = m.layers.iter().position(|l| l == &t.layer) else {
            continue;
        };
        visit(&m.g, (t.x1, t.y1), (t.x2, t.y2), t.width / 2., |i, q| {
            if point_segment_distance(q.0, q.1, t.x1, t.y1, t.x2, t.y2) <= t.width / 2. {
                list.push(l * m.n + i);
            }
        });
    }
    for (v, r) in p
        .board
        .vias
        .iter()
        .filter(|t| t.net_name.as_deref() == Some(net))
        .zip(&roots.vias)
    {
        let Some(list) = groups.get_mut(r) else {
            continue;
        };
        visit(&m.g, (v.x, v.y), (v.x, v.y), v.diameter / 2., |i, q| {
            for (l, layer) in m.layers.iter().enumerate() {
                if v.connects_layer(layer)
                    && (q.0 - v.x).hypot(q.1 - v.y) < v.diameter_on(layer) / 2.
                {
                    list.push(l * m.n + i);
                }
            }
        });
    }
    groups.remove(&usize::MAX);
    groups
        .into_values()
        .filter_map(|mut list| {
            list.retain(|&u| free(m.track[u], id));
            list.sort_unstable();
            list.dedup();
            (!list.is_empty()).then_some(list)
        })
        .collect()
}

fn connect(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    lengths: &BTreeSet<String>,
    cell: f64,
    prefer_smooth: bool,
    progress: &ProgressReporter,
) -> usize {
    connect_tuned(
        p,
        lib,
        routes,
        lengths,
        cell,
        prefer_smooth,
        progress,
        None,
        &[],
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn connect_tuned(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    lengths: &BTreeSet<String>,
    cell: f64,
    prefer_smooth: bool,
    progress: &ProgressReporter,
    tuning: Option<exchange::Tuning>,
    corridors: &[hdi::reservation::Corridor],
    local_priority: Option<&BTreeSet<String>>,
) -> usize {
    connect_guided(
        p,
        lib,
        routes,
        lengths,
        cell,
        prefer_smooth,
        progress,
        tuning,
        corridors,
        local_priority,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn connect_guided(
    p: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    lengths: &BTreeSet<String>,
    cell: f64,
    prefer_smooth: bool,
    progress: &ProgressReporter,
    tuning: Option<exchange::Tuning>,
    corridors: &[hdi::reservation::Corridor],
    local_priority: Option<&BTreeSet<String>>,
    plan: Option<&hdi::escape::Plan>,
) -> usize {
    let before = board_connectivity(p, lib);
    if before.open_connections.is_empty() || routes.len() >= BLOCK as usize - 1 {
        return 0;
    }
    let mut order: Vec<_> = routes
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            bridge::unconstrained(p, &r.name, lengths)
                && before.open_connections.iter().any(|c| c.net_name == r.name)
        })
        .collect();
    order.sort_by(|(_, a), (_, b)| {
        local_priority
            .is_some_and(|set| set.contains(&b.name))
            .cmp(&local_priority.is_some_and(|set| set.contains(&a.name)))
            .then_with(|| {
                plan.map(|q| q.rank(&a.name).cmp(&q.rank(&b.name)))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then(a.width.total_cmp(&b.width))
            .then(a.anchors.len().cmp(&b.anchors.len()))
    });
    let staged = dense::enabled(p) && plan.is_none();
    let lanes = if staged {
        dense::lanes(routes)
    } else {
        BTreeMap::new()
    };
    if !lanes.is_empty() {
        order.sort_by_key(|(_, r)| lanes.get(&r.name).copied().unwrap_or(usize::MAX));
    }
    let mut trial = p.clone();
    let regions = resolved_copper_regions(p, lib);
    let mut used: BTreeSet<_> = p
        .board
        .traces
        .iter()
        .map(|t| t.id.clone())
        .chain(p.board.vias.iter().map(|v| v.id.clone()))
        .chain(p.board.parts.iter().map(|t| t.id.clone()))
        .chain(p.board.copper_graphics.iter().map(|t| t.id.clone()))
        .chain(p.board.zones.iter().map(|t| t.id.clone()))
        .collect();
    let mut serial = 0;
    let mut next = |prefix: &str| loop {
        serial += 1;
        let key = format!("{prefix}-{serial}");
        if used.insert(key.clone()) {
            break key;
        }
    };
    // Local grids are centred on each net's terminals with 2 mm of
    // detour space. Whole-board passes reuse a map across equal widths.
    let default_via = ripup::via_spec_for_routes(p, routes);
    let mut map: Option<Map> = None;
    let mut added = 0;
    for (idx, r) in order {
        if progress.is_cancelled() {
            return 0;
        }
        progress.report(|slot| {
            slot.step += 1;
            slot.current_net.clone_from(&r.name);
        });
        let spec = if lanes.contains_key(&r.name) {
            dense::launch_spec(p, r, routes)
        } else {
            default_via
        };
        if local_priority.is_some()
            || map.as_ref().is_none_or(|m| {
                m.width != r.width || spec.diameter != m.via.diameter || spec.drill != m.via.drill
            })
        {
            drop(map.take());
            let window = local_priority.map(|_| {
                let mut lo = (f64::INFINITY, f64::INFINITY);
                let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
                for a in &r.anchors {
                    lo = (lo.0.min(a.x - 20.), lo.1.min(a.y - 20.));
                    hi = (hi.0.max(a.x + 20.), hi.1.max(a.y + 20.));
                }
                (lo, hi)
            });
            let aligned = if staged
                && local_priority.is_none()
                && (cell == dense::FINE_CHANNEL || cell == dense::COARSE_CHANNEL)
                && !lanes.is_empty()
            {
                dense::aligned_window(&trial, routes, cell)
            } else {
                None
            };
            let (window, cell) = aligned.map(|(w, c)| (Some(w), c)).unwrap_or((window, cell));
            map = raster_with_via(
                &trial,
                lib,
                routes,
                r.width,
                cell,
                &p.design_rules,
                None,
                window,
                false,
                spec,
            );
            if let Some(m) = &mut map {
                hdi::reservation::paint_map(m, corridors);
            }
        }
        let Some(m) = map.as_mut() else { continue };
        m.prefer_smooth = prefer_smooth;
        m.tuning = tuning;
        let net = &r.name;
        let lane = lanes.get(net);
        if staged {
            m.penalize_jogs = true;
            m.tuning = lane.map(|_| exchange::Tuning::economical());
            m.escape_cost.clear();
            m.launch.clear();
            if let Some(byte) = lane {
                dense::guide(m, *byte);
                dense::launches(m, r, routes);
            }
        }
        if let Some(plan) = plan {
            plan.guide(m, net);
        }
        let id = idx as u16 + 1;
        let roots = pour_pad_components(&trial, lib, &regions, net);
        let mut groups = endpoints(m, &trial, lib, net, id, &roots);
        while groups.len() > 1 {
            if progress.is_cancelled() {
                return 0;
            }
            groups.sort_by_key(|a| Reverse(a.len()));
            let start = groups.pop().unwrap();
            let budget = if staged && cell <= 0.41 {
                850_000
            } else if p.design_rules.hdi_steps.is_some() && cell < 0.7 {
                800_000
            } else {
                350_000
            };
            let Some((j, path)) = m.search(id, &start, &groups, budget) else {
                continue;
            };
            let Some((traces, vias)) = emit(m, &path, net, r.width, &mut next) else {
                continue;
            };
            if staged
                && hdi::reservation::trace_gaps(
                    trial
                        .board
                        .traces
                        .iter()
                        .filter(|t| t.net_name.as_ref() == Some(net))
                        .chain(&traces),
                ) > 0
            {
                continue;
            }
            for t in &traces {
                m.trace(t, id);
            }
            for v in &vias {
                m.hole(v, id);
            }
            trial.board.traces.extend(traces);
            trial.board.vias.extend(vias);
            groups[j].extend(start);
            groups[j].extend(path);
            added += 1;
        }
    }
    drop(map);
    if added == 0 {
        return 0;
    }
    let after = board_connectivity(&trial, lib);
    let gain = before
        .open_connections
        .len()
        .saturating_sub(after.open_connections.len());
    if gain > 0 {
        *p = trial;
    }
    gain
}
// Foreign traces can split a plane after refill. Try all additions together,
// then bisect failing batches by net. The original copper is never removed.
fn protect(
    base: &Project,
    candidate: &mut Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
) {
    if base.board.zones.is_empty() {
        return;
    }
    let regions = resolved_copper_regions(base, lib);
    let zones: BTreeSet<_> = base
        .board
        .zones
        .iter()
        .map(|z| z.net_name.as_str())
        .collect();
    let old: Vec<_> = zones
        .iter()
        .map(|net| (*net, pour_pad_components(base, lib, &regions, net).pads))
        .collect();
    let ok = |p: &Project| {
        let fill = crate::common::pour_geometry::trial_regions(p, lib);
        old.iter().all(|(net, pads)| {
            bridge::preserves_groups(pads, &pour_pad_components(p, lib, &fill, net).pads)
        })
    };
    if ok(candidate) {
        return;
    }
    let t = &candidate.board.traces[base.board.traces.len()..];
    let v = &candidate.board.vias[base.board.vias.len()..];
    let mut groups = BTreeMap::<&str, (Vec<BoardTrace>, Vec<BoardVia>)>::new();
    for trace in t {
        groups
            .entry(trace.net_name.as_deref().unwrap())
            .or_default()
            .0
            .push(trace.clone());
    }
    for via in v {
        groups
            .entry(via.net_name.as_deref().unwrap())
            .or_default()
            .1
            .push(via.clone());
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(net, (ts, vs))| (!zones.contains(net), ts.len() + vs.len()));
    let mut result = base.clone();
    // The whole batch already failed. Split it before the first retry.
    let (left, right) = groups.split_at(groups.len() / 2);
    let mut stack = vec![right, left];
    let mut rejected = 0;
    while let Some(batch) = stack.pop() {
        if batch.is_empty() {
            continue;
        }
        if progress.is_cancelled() {
            return;
        }
        let nt = result.board.traces.len();
        let nv = result.board.vias.len();
        for (_, (ts, vs)) in batch {
            result.board.traces.extend_from_slice(ts);
            result.board.vias.extend_from_slice(vs);
        }
        if !ok(&result) {
            result.board.traces.truncate(nt);
            result.board.vias.truncate(nv);
            if batch.len() > 1 {
                let (left, right) = batch.split_at(batch.len() / 2);
                stack.push(right);
                stack.push(left);
            } else {
                rejected += 1;
            }
        }
    }
    tracing::debug!(rejected, "rejected batches splitting a pour");
    *candidate = result;
}

/// A full-board proposal. Only publish a geometrically verified improvement.
/// The normal negotiated router remains available for constrained jobs and
/// boards for which the fine grid is impractical or cannot make progress.
pub(super) fn candidate(
    base: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
) -> Option<RouteCandidate> {
    // Detours can split a refilled plane. On boards with pours, compare
    // physical opens against the original search before committing to
    // repairs. Keep the existing topology on ties between incomplete routes.
    if progress.is_cancelled() {
        return None;
    }
    if dense::enabled(base) {
        if let Some(result) = dense::route(base, lib, progress) {
            return Some(result);
        }
        if progress.is_cancelled() {
            return None;
        }
    }
    let smooth = initial_candidate(base, lib, progress, true);
    if progress.is_cancelled() {
        return None;
    }
    if smooth
        .as_ref()
        .is_some_and(|c| c.fallbacks == 0 || base.board.zones.is_empty())
    {
        return smooth;
    }
    let conventional = initial_candidate(base, lib, progress, false);
    if progress.is_cancelled() {
        return None;
    }
    let chosen = match (smooth, conventional) {
        (Some(a), Some(b)) if a.fallbacks < b.fallbacks => Some(a),
        (a, b) => b.or(a),
    };
    if let Some(c) = &chosen {
        progress.report(|slot| slot.routed = slot.total_conns.saturating_sub(c.fallbacks));
    }
    chosen
}

fn initial_candidate(
    base: &Project,
    lib: &HashMap<String, ComponentFootprint>,
    progress: &ProgressReporter,
    prefer_smooth: bool,
) -> Option<RouteCandidate> {
    let before = board_connectivity(base, lib);
    let names = before.nets.iter().map(|n| n.net_name.clone()).collect();
    let (routes, _, skipped) = collect_net_routes(base, lib, Some(&names));
    if !skipped.is_empty() || routes.is_empty() {
        return None;
    }
    let mut trial = base.clone();
    let lengths = BTreeSet::new();
    let cells = match base.board.layer_count {
        2 => [1.25, 0.8, 0.65],
        4 => [0.8, 0.8, 0.65],
        _ => [1., 0.8, 0.65],
    };
    if prefer_smooth {
        progress.mark_started(1, before.open_connections.len(), cells.len() * routes.len());
    } else {
        progress.report(|s| {
            s.total_steps += cells.len() * routes.len();
            s.message = "初期配線の接続数を比較中…".into();
        });
    }
    for cell in cells {
        if progress.is_cancelled() {
            return None;
        }
        connect(
            &mut trial,
            lib,
            &routes,
            &lengths,
            cell,
            prefer_smooth,
            progress,
        );
    }
    protect(base, &mut trial, lib, progress);
    if progress.is_cancelled() {
        return None;
    }
    let after = board_connectivity(&trial, lib);
    // Reject a weak first pass rather than displacing the negotiated router.
    let required: usize = before.nets.iter().map(|n| n.required_segments).sum();
    if after.open_connections.len() * 10 > required
        || after.open_connections.len() >= before.open_connections.len()
        || before.nets.iter().any(|n| {
            !after
                .nets
                .iter()
                .any(|a| a.net_name == n.net_name && a.connected_segments >= n.connected_segments)
        })
    {
        return None;
    }
    // Adding copper changes both the count and representative coordinates
    // in BOARD_NET_UNROUTED. Compare physical counts above independently.
    let baseline = cleanup::physical_issue_fingerprints(base, lib);
    if !cleanup::physical_issue_fingerprints(&trial, lib).is_subset(&baseline) {
        return None;
    }
    pack(
        base,
        trial,
        after
            .open_connections
            .into_iter()
            .map(|c| UnroutedConnection {
                net: c.net_name,
                from: c.from,
                to: c.to,
            })
            .collect(),
        routes.len(),
        progress,
    )
}

fn pack(
    base: &Project,
    mut trial: Project,
    unrouted_connections: Vec<UnroutedConnection>,
    nets_routed: usize,
    progress: &ProgressReporter,
) -> Option<RouteCandidate> {
    let traces = trial.board.traces.split_off(base.board.traces.len());
    let vias = trial.board.vias.split_off(base.board.vias.len());
    let wirelength = traces
        .iter()
        .map(|t| (t.x1 - t.x2).hypot(t.y1 - t.y2))
        .sum();
    progress
        .report(|slot| slot.routed = slot.total_conns.saturating_sub(unrouted_connections.len()));
    Some(RouteCandidate {
        traces,
        vias,
        fallbacks: unrouted_connections.len(),
        unrouted_connections,
        wirelength,
        nets_routed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_clearances_are_never_reopened_by_the_last_writer() {
        let mut v = 0;
        paint(&mut v, 1);
        paint(&mut v, 1);
        assert!(free(v, 1) && !free(v, 2));
        paint(&mut v, 2);
        paint(&mut v, 1);
        assert!(!free(v, 1) && !free(v, 2));
    }

    fn test_map(rules: &DesignRulesConfig) -> Map<'_> {
        let g = RouteGrid::new(0., 0., 20., 14., 1.);
        let n = g.cols * g.rows;
        Map {
            g,
            layers: copper_layers(2),
            n,
            track: vec![0; 2 * n],
            barrel: vec![BLOCK; n],
            partial: None,
            laser: None,
            cost: vec![EMPTY; 2 * n],
            parent: vec![EMPTY; 2 * n],
            goal: vec![0; 2 * n],
            rules,
            width: 1.6,
            via: ViaSpec::default(),
            penalize_jogs: true,
            prefer_smooth: true,
            tuning: None,
            history: HashMap::new(),
            escape_cost: Vec::new(),
            launch: Vec::new(),
        }
    }

    #[test]
    fn initial_astar_prefers_a_chamfer_over_an_equal_length_staircase() {
        let rules = Project::default().design_rules;
        let mut m = test_map(&rules);
        m.penalize_jogs = false;
        let cols = m.g.cols;
        let at = |x: usize, y: usize| y * cols + x;
        m.track.fill(BLOCK);
        // The two targets cost the same in distance and bend count.
        // Only the lower-index target returns to the original heading.
        for (x, y) in [
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
            (5, 2),
            (6, 3),
            (7, 3),
            (8, 3),
            (6, 4),
            (6, 5),
        ] {
            m.track[at(x, y)] = 0;
        }
        let goals = [vec![at(8, 3)], vec![at(6, 5)]];
        m.prefer_smooth = false;
        assert_eq!(m.search(1, &[at(1, 1)], &goals, 100).unwrap().0, 0);
        m.prefer_smooth = true;
        let (target, _) = m.search(1, &[at(1, 1)], &goals, 100).unwrap();
        assert_eq!(target, 1);
        m.track[at(6, 4)] = BLOCK;
        assert_eq!(m.search(1, &[at(1, 1)], &goals, 100).unwrap().0, 0);
    }

    #[test]
    fn straight_run_at_one_mm_still_counts_but_a_longer_run_does_not() {
        let rules = Project::default().design_rules;
        let mut m = test_map(&rules);
        let diag = m.g.cols + 1;
        m.parent[diag] = 0;
        for i in 1..=11 {
            m.parent[diag + i] = (diag + i - 1) as u32;
        }
        let short = m.turn_context(diag + 10, true);
        assert_eq!(short.previous, Some(diag as isize));
        assert_eq!(m.turn_context(diag + 11, true).previous, None);
        m.penalize_jogs = false;
        let poured = m.turn_context(diag + 10, true);
        assert!(short.cost(diag as isize, 1, 1) > poured.cost(diag as isize, 1, 1));
    }

    #[test]
    fn turn_memory_observes_physical_length_and_layer_changes() {
        let rules = Project::default().design_rules;
        let mut m = test_map(&rules);
        m.penalize_jogs = false;
        let diag = m.g.cols + 1;
        m.parent[1] = 0;
        for i in 1..=8 {
            m.parent[1 + i * diag] = (1 + (i - 1) * diag) as u32;
        }
        let u = 1 + 7 * diag;
        let turn = m.turn_context(u, true);
        assert!(turn.cost(1, 1, 0) > turn.cost(m.g.cols as isize, 0, 1));
        assert!(turn.cost(-1, -1, 0) > turn.cost(1, 1, 0));
        assert_eq!(turn.cost(diag as isize, 1, 1), 0);
        assert_eq!(m.turn_context(u + diag, true).previous, None);
        assert_eq!(m.turn_context(u, false).cost(1, 1, 0), 32);
        m.parent[u + m.n] = u as u32;
        assert_eq!(m.turn_context(u + m.n, true).cost(1, 1, 0), 0);
    }

    #[test]
    fn a_layer_change_respects_barrel_exclusions_and_reuses_search_storage() {
        let rules = Project::default().design_rules;
        let mut m = test_map(&rules);
        let n = m.n;
        let from = 3 * m.g.cols + 1;
        let goals = [vec![n + from + 10]];
        assert!(m.search(1, &[from], &goals, 500).is_none());
        m.barrel[from + 4] = 0;
        assert!(m.search(1, &[from], &goals, 1).is_none());
        let (_, path) = m.search(1, &[from], &goals, 500).unwrap();
        assert!(path.contains(&(from + 4)) && path.contains(&(from + n + 4)));
        assert!(m.cost.iter().all(|&c| c == EMPTY));
        assert!(m.goal.iter().all(|&c| c == 0));
    }
}

fn emit(
    m: &Map,
    path: &[usize],
    net: &String,
    width: f64,
    next: &mut impl FnMut(&str) -> String,
) -> Option<(Vec<BoardTrace>, Vec<BoardVia>)> {
    let mut traces = vec![];
    let mut vias: Vec<BoardVia> = vec![];
    let mut i = 0;
    while i + 1 < path.len() {
        let u = path[i];
        let a = m.pos(u);
        let step = path[i + 1] as isize - u as isize;
        i += 1;
        if u / m.n != path[i] / m.n {
            if m.rules.hdi_steps.is_some() {
                let (lo, hi, kind) =
                    hdi::transition(m.rules, m.layers.len(), u / m.n, path[i] / m.n)?;
                vias.push(hdi::via(
                    next("arv-hdi"),
                    net,
                    a,
                    &m.layers,
                    lo,
                    hi,
                    kind,
                    m.via,
                ));
            } else {
                vias.push(BoardVia {
                    id: next(&format!("arv-{net}")),
                    x: a.0,
                    y: a.1,
                    diameter: m.via.diameter,
                    drill: m.via.drill,
                    net_name: Some(net.clone()),
                    stack: None,
                });
            }
        } else {
            while i + 1 < path.len() && path[i + 1] as isize - path[i] as isize == step {
                i += 1;
            }
            let b = m.pos(path[i]);
            traces.push(BoardTrace {
                bulge: 0.0,
                id: next("ar-island"),
                layer: m.layers[u / m.n].clone(),
                width,
                net_name: Some(net.clone()),
                x1: a.0,
                y1: a.1,
                x2: b.0,
                y2: b.1,
            });
        }
    }
    let spacing = ripup::via_spacing(
        m.rules,
        (m.via.diameter, m.via.drill),
        (m.via.diameter, m.via.drill),
    );
    if vias.iter().enumerate().any(|(i, v)| {
        vias[..i]
            .iter()
            .any(|w| v.drill_overlaps(w) && (v.x - w.x).hypot(v.y - w.y) < spacing)
    }) {
        return None;
    }

    Some((traces, vias))
}
mod exchange;
pub(super) use exchange::finish;
