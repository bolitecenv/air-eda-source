// Auto-router submodule: ripup.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
use super::parallel::*;
use super::*;
use crate::common::drc::*;
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::common::pad_geometry::Land;
use crate::ComponentFootprint;
use core_rs::{BoardTrace, BoardVia, Project};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, VecDeque};
use tracing::info;

#[derive(Debug, Clone, Serialize)]
pub struct UnroutedConnection {
    pub net: String,
    pub from: String,
    pub to: String,
}

/// Route the board in place. In Direct mode each MST edge is a straight track;
/// in Astar mode edges are routed on a grid that avoids pads and prior tracks,
/// falling back to a straight line when no path is found. Existing net-bearing
/// tracks for the routed nets are replaced; graphics (no net_name) are kept.
/// One complete routing pass reduced to what the optimiser scores/keeps.
pub struct RouteCandidate {
    pub traces: Vec<BoardTrace>,
    pub vias: Vec<BoardVia>,
    pub fallbacks: usize,
    pub unrouted_connections: Vec<UnroutedConnection>,
    pub wirelength: f64,
    pub nets_routed: usize,
}

struct StubObstacles<'a> {
    pads: &'a [PadObstacle],
    nonplated_drills: &'a [Land],
    drill_gap: f64,
    traces: &'a [BoardTrace],
    vias: &'a [BoardVia],
    outline: Option<&'a [[f64; 2]]>,
    edge_clearance: f64,
    via_track_gap: f64,
    clearance: f64,
    pad_track_smd: f64,
    pad_track_pth: f64,
    via_pad_gap: f64,
}
impl StubObstacles<'_> {
    fn via_clear(&self, net: &str, x: f64, y: f64, diameter: f64) -> bool {
        let radius = diameter / 2.0;
        if self.outline.is_some_and(|outline| {
            !point_in_polygon(x, y, outline)
                || point_polygon_boundary_distance(x, y, outline)
                    < radius + self.edge_clearance - 1e-6
        }) {
            return false;
        }
        if self
            .nonplated_drills
            .iter()
            .any(|d| d.point_sdf(x, y) < radius + self.drill_gap - 1e-6)
        {
            return false;
        }
        !self.pads.iter().any(|p| {
            p.net.as_deref() != Some(net)
                && p.layers.iter().any(|on| *on)
                && p.land.point_sdf(x, y) < radius + self.via_pad_gap - 1e-6
        }) && !self.traces.iter().any(|t| {
            t.net_name.as_deref() != Some(net)
                && (t.layer == "front_copper"
                    || t.layer == "back_copper"
                    || t.layer.starts_with("in"))
                && point_segment_distance(x, y, t.x1, t.y1, t.x2, t.y2)
                    < radius + t.width / 2.0 + self.via_track_gap - 1e-6
        })
    }
    fn clear(
        &self,
        layer: usize,
        layer_name: &str,
        net: &str,
        width: f64,
        start: (f64, f64),
        end: (f64, f64),
    ) -> bool {
        let half = width / 2.0;
        if self
            .nonplated_drills
            .iter()
            .any(|d| d.line_gap([start.0, start.1], [end.0, end.1], width) < self.drill_gap - 1e-6)
        {
            return false;
        }
        if self.pads.iter().any(|pad| {
            let pad_clr = if pad.is_plated() {
                self.pad_track_pth
            } else {
                self.pad_track_smd
            };
            pad.net.as_deref() != Some(net)
                && pad.layers[layer]
                && pad.within_segment_gap(start, end, half + pad_clr - 1e-6)
        }) {
            return false;
        }
        if self.traces.iter().any(|t| {
            t.layer == layer_name
                && t.net_name.as_deref() != Some(net)
                && segment_segment_distance(start, end, (t.x1, t.y1), (t.x2, t.y2))
                    < half + t.width / 2.0 + self.clearance - 1e-6
        }) {
            return false;
        }
        if self.vias.iter().any(|v| {
            v.net_name.as_deref() != Some(net)
                && point_segment_distance(v.x, v.y, start.0, start.1, end.0, end.1)
                    < half + v.diameter / 2.0 + self.via_track_gap - 1e-6
        }) {
            return false;
        }
        self.outline.is_none_or(|outline| {
            track_inside_outline(start, end, outline, half + self.edge_clearance)
        })
    }
}

/// Direct mode: straight pad-to-pad tracks, one deterministic pass.
pub fn direct_route_pass(routes: &[NetRoute], layer: &str) -> RouteCandidate {
    let mut traces = Vec::new();
    let mut wirelength = 0.0_f64;
    let mut nets_routed = 0usize;
    let mut trace_seq = 0usize;
    for route in routes {
        let edges = mst_edges(&route.anchors);
        if edges.is_empty() {
            continue;
        }
        nets_routed += 1;
        for (i, j) in edges {
            let (x1, y1) = (route.anchors[i].x, route.anchors[i].y);
            let (x2, y2) = (route.anchors[j].x, route.anchors[j].y);
            trace_seq += 1;
            wirelength += (x1 - x2).hypot(y1 - y2);
            traces.push(BoardTrace {
                bulge: 0.0,
                id: format!("ar-{}-{}", route.name, trace_seq),
                layer: layer.to_string(),
                width: route.width,
                net_name: Some(route.name.clone()),
                x1,
                y1,
                x2,
                y2,
            });
        }
    }
    RouteCandidate {
        traces,
        vias: Vec::new(),
        fallbacks: 0,
        unrouted_connections: Vec::new(),
        wirelength,
        nets_routed,
    }
}

/// Score a candidate: (cost, shorts). Shorts dominate, then fallbacks, then
/// wirelength + vias. Shorts come from the P2 copper DRC over kept+candidate.
pub fn score_candidate(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    kept_traces: &[BoardTrace],
    kept_vias: &[BoardVia],
    cand: &RouteCandidate,
) -> (f64, usize) {
    let mut scratch = project.clone();
    scratch.board.traces = kept_traces
        .iter()
        .cloned()
        .chain(cand.traces.iter().cloned())
        .collect();
    scratch.board.vias = kept_vias
        .iter()
        .cloned()
        .chain(cand.vias.iter().cloned())
        .collect();
    let shorts = board_copper_drc(&scratch, library)
        .iter()
        .filter(|i| {
            matches!(
                i.code.as_str(),
                "BOARD_COPPER_SHORT"
                    | "BOARD_VIA_SHORT"
                    | "BOARD_VIA_PAD_SHORT"
                    | "BOARD_VIA_VIA_SHORT"
            )
        })
        .count();
    let cost = shorts as f64 * 1_000_000.0
        + cand.fallbacks as f64 * 100_000.0
        + cand.wirelength
        + cand.vias.len() as f64 * 100.0;
    (cost, shorts)
}

/// Compare emitted copper, including fixed tracks and pours. A grid connection
/// may be redundant or removed by the clearance guard, so counting queue
/// successes alone is insufficient. Lower ranks win.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CopperRank {
    shorts: usize,
    violations: usize,
    open: usize,
    incomplete_nets: usize,
    fallbacks: usize,
    vias: usize,
    segments: usize,
    length: u64,
}

fn copper_rank(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    kept_traces: &[BoardTrace],
    kept_vias: &[BoardVia],
    candidate: &RouteCandidate,
) -> CopperRank {
    let mut scratch = project.clone();
    scratch.board.traces = kept_traces
        .iter()
        .chain(&candidate.traces)
        .cloned()
        .collect();
    scratch.board.vias = kept_vias.iter().chain(&candidate.vias).cloned().collect();
    let violations = board_copper_drc_uncapped(&scratch, library);
    let progress = crate::common::connectivity::board_connectivity(&scratch, library);
    let mut open = 0;
    let mut incomplete_nets = 0;
    for net in progress.nets {
        let missing = net.required_segments.saturating_sub(net.connected_segments);
        open += missing;
        incomplete_nets += usize::from(missing != 0);
    }
    CopperRank {
        shorts: violations
            .iter()
            .filter(|v| v.code.ends_with("_SHORT"))
            .count(),
        violations: violations.len(),
        open,
        incomplete_nets,
        fallbacks: candidate.fallbacks,
        vias: candidate.vias.len(),
        segments: candidate.traces.len(),
        length: (candidate.wirelength * 1000.).round() as u64,
    }
}

// ===================== Rip-up & retry router ===========================
// A negotiated-congestion maze router (Freerouting-style). Connections are
// routed one at a time on a shared two-layer occupancy grid; a via move links
// the layers. A connection is committed only when its centreline crosses no
// other net, so committed copper never shorts. When the cheapest path must
// cross another net (congestion), that net's blocking connections are ripped
// up and re-queued, and the current connection retries. Connections still
// unroutable within the rip-up budget are left unrouted and reported — never
// drawn as a shorting straight line.

pub use route_preview_rs::grid::RRR_VIA_GAP;

pub const RRR_MAX_RIPUP: usize = 6; // per-connection rip-up cap

/// One 2-pin connection (an MST edge of a net).
pub struct Conn {
    pub net: usize,
    pub a: usize, // anchor index in routes[net].anchors
    pub b: usize,
    pub width: f64,
    pub alternatives: Vec<(usize, usize)>,
}

pub fn connection_width(route: &NetRoute, a: usize, b: usize) -> f64 {
    route
        .width
        .min(route.anchors[a].pw.min(route.anchors[a].ph))
        .min(route.anchors[b].pw.min(route.anchors[b].ph))
}

pub(super) fn legal_connection_width(route: &NetRoute, a: usize, b: usize, minimum: f64) -> f64 {
    connection_width(route, a, b).max(minimum)
}

pub struct RoutedConn {
    /// Selected anchor indices within the net (which pads this connection
    /// actually joins). Used to track per-net pad connectivity so the router
    /// never commits a redundant alternative edge that would orphan a pad.
    pub a: usize,
    pub b: usize,
    pub segments: Vec<(Vec<(f64, f64)>, String)>,
    pub vias: Vec<(f64, f64)>,
    pub via_in_pad: Vec<(f64, f64)>,
    pub width: f64,
    pub owned: Vec<(u8, usize)>,
    pub wirelength: f64,
    /// Committed connections of the same net whose copper this connection
    /// physically tapped into (Steiner T-junction). Ripping up any dependency
    /// cascades to rip up this connection too so no floating stub remains.
    pub deps: Vec<usize>,
}

pub const RRR_VIA_DIAMETER: f64 = 6.0;

pub const RRR_VIA_DRILL: f64 = 3.0;

pub const RRR_VIP_DIAMETER: f64 = 4.0;

pub const RRR_VIP_DRILL: f64 = 2.0;

/// The via geometry one routing run places, taken from the project design
/// rules. It travels with the run because the router does not only emit these
/// barrels: it also keeps its paths clear of them, so the keepout maths has to
/// use the same numbers the vias are built with.
#[derive(Debug, Clone, Copy)]
pub struct ViaSpec {
    // Common drill for the thickest laser build-up sheet on either side.
    pub laser_drill: f64,
    /// A normal via between layers.
    pub diameter: f64,
    pub drill: f64,
    /// A via dropped inside a pad, which has to stay within the pad copper and
    /// is therefore built smaller than a free-standing one.
    pub pad_diameter: f64,
    pub pad_drill: f64,
    /// Edge-to-edge clearance gap maintained against existing vias (copper and drill spacing).
    pub via_gap: f64,
}

impl Default for ViaSpec {
    fn default() -> Self {
        Self {
            laser_drill: 1.,
            diameter: RRR_VIA_DIAMETER,
            drill: RRR_VIA_DRILL,
            pad_diameter: RRR_VIP_DIAMETER,
            pad_drill: RRR_VIP_DRILL,
            via_gap: RRR_VIA_GAP,
        }
    }
}

impl ViaSpec {
    pub fn with_stack(mut self, project: &core_rs::Project) -> Self {
        let n = project.board.layer_count;
        if let (Some((first, last)), Some(stack)) =
            (project.design_rules.hdi_core(n), &project.board.stackup)
        {
            let layers = core_rs::copper_layer_names(n);
            for i in (0..first).chain(last..n - 1) {
                if let Some(d) = stack.dielectric_between_mm(&layers[i], &layers[i+1]) {
                    // Round upward to a whole micrometre, including the 1:1 limit.
                    self.laser_drill = self.laser_drill.max((d * 1000. - 1e-8).ceil() / 100.);
                }
            }
        }
        self
    }

    pub fn laser_land(self) -> f64 {
        self.laser_drill + 1.5
    }

    /// Derive the run's via geometry from the project design rules. The default
    /// via is what the rules ask for (never below the stated minimum); the
    /// via-in-pad keeps the same proportion to it that the built-in geometry
    /// has, so a project on the stock rules routes exactly as before.
    pub fn from_rules(rules: &core_rs::DesignRulesConfig) -> Self {
        let diameter = rules
            .default_via_diameter
            .max(rules.min_via_diameter)
            .max(1.0);
        let drill = rules
            .default_via_drill
            .max(rules.min_via_drill)
            .max(0.5)
            .min(diameter - 0.5);
        let pad_diameter =
            (diameter * (RRR_VIP_DIAMETER / RRR_VIA_DIAMETER)).max(rules.min_via_diameter);
        let pad_drill = (drill * (RRR_VIP_DRILL / RRR_VIA_DRILL))
            .max(rules.min_via_drill)
            .min(pad_diameter - 0.5);
        let via_gap = rules
            .min_via_clearance
            .max(rules.min_via_hole_clearance - (diameter - drill))
            .max(0.0);
        Self {
            diameter,
            drill,
            pad_diameter,
            pad_drill,
            laser_drill: 1.,
            via_gap,
        }
    }
}

/// Minimum centre distance for two through vias, including the drilled holes.
pub(super) fn via_spacing(
    rules: &core_rs::DesignRulesConfig,
    (diameter_a, drill_a): (f64, f64),
    (diameter_b, drill_b): (f64, f64),
) -> f64 {
    ((diameter_a + diameter_b) / 2.0 + rules.min_via_clearance)
        .max((drill_a + drill_b) / 2.0 + rules.min_via_hole_clearance)
}

/// A clearance violation found by the geometric verification pass.
pub enum Violation {
    /// Two committed connections' copper is too close on the same layer.
    ConnConn(usize, usize),
    /// A connection's copper is too close to a foreign pad.
    ConnPad {
        victim: usize,
        cx: f64,
        cy: f64,
        hw: f64,
        hh: f64,
        layers: Vec<bool>,
    },
}

impl Violation {
    fn involves(&self, i: usize) -> bool {
        match self {
            Self::ConnConn(a, b) => *a == i || *b == i,
            Self::ConnPad { victim, .. } => *victim == i,
        }
    }
}

pub struct PadObstacle {
    pub net: Option<String>,
    pub land: Land,
    pub layers: Vec<bool>,
}

impl PadObstacle {
    pub fn is_plated(&self) -> bool {
        self.layers.iter().filter(|&&on| on).count() > 1
    }

    fn within_segment_gap(&self, a: (f64, f64), b: (f64, f64), gap: f64) -> bool {
        // The final repair pass compares every routed segment to every pad.
        // Only compute closest points in pad coordinates for nearby segments.
        let l = self.land;
        let extent = l.hx + l.hy + l.r + gap;
        a.0.min(b.0) <= l.x + extent
            && a.0.max(b.0) >= l.x - extent
            && a.1.min(b.1) <= l.y + extent
            && a.1.max(b.1) >= l.y - extent
            && l.line_gap(a.into(), b.into(), 0.) < gap
    }
}

/// Legacy conservative clearance for length-tuning helpers (10 units/mm).
/// Main route grids, stubs and final guards use the project design rules.
pub const RRR_CLEARANCE: f64 = 2.0;

/// Geometric repair rounds after the grid router converges.
pub const RRR_MAX_REPAIR: usize = 10;

/// A tiny union-find over a net's pad indices, used to track which pads are
/// already joined by committed copper so a connection never commits a
/// redundant alternative edge (which would silently orphan another pad).
struct PadUF {
    parent: Vec<usize>,
}

impl PadUF {
    fn new(n: usize) -> Self {
        PadUF {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, x: usize) -> usize {
        let mut root = x;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut cur = x;
        while self.parent[cur] != root {
            let next = self.parent[cur];
            self.parent[cur] = root;
            cur = next;
        }
        root
    }
    fn unite(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[ra] = rb;
        }
    }
    fn connected(&mut self, a: usize, b: usize) -> bool {
        self.find(a) == self.find(b)
    }
}

/// Build the union-find over a net's pads from all currently committed copper.
fn net_pad_uf(
    net: usize,
    conns: &[Conn],
    routes: &[NetRoute],
    routed: &[Option<RoutedConn>],
) -> PadUF {
    let mut uf = PadUF::new(routes[net].anchors.len());
    for (c, slot) in routed.iter().enumerate() {
        if conns[c].net != net {
            continue;
        }
        if let Some(rc) = slot {
            uf.unite(rc.a, rc.b);
        }
    }
    uf
}

/// Are pads `a` and `b` of net `net` already joined by committed copper?
/// A candidate (a,b) is redundant — and must be rejected — when the pads are
/// already reachable through other committed connections of the same net.
/// Rebuilt from the current `routed` set each call so ripped-up connections
/// are correctly dropped from the connectivity.
fn pads_already_connected(
    net: usize,
    a: usize,
    b: usize,
    conns: &[Conn],
    routes: &[NetRoute],
    routed: &[Option<RoutedConn>],
) -> bool {
    let mut uf = net_pad_uf(net, conns, routes, routed);
    uf.connected(a, b)
}

fn closest_point_on_segment(
    px: f64,
    py: f64,
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
) -> (f64, f64) {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-12 {
        return (ax, ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    (ax + t * dx, ay + t * dy)
}

/// Collect grid cells sitting directly on already-committed copper (tracks and
/// vias) belonging to `target_root`'s connected component of `net`, so another
/// branch of the same net can T-junction straight into existing copper instead
/// of laying a parallel redundant track back to a pad.
#[allow(clippy::too_many_arguments)]
fn collect_component_copper(
    net: usize,
    target_root: usize,
    exclude_conn: usize,
    min_width: f64,
    uf: &mut PadUF,
    conns: &[Conn],
    routed: &[Option<RoutedConn>],
    grid: &LayerGrid,
    layer_names: &[String],
    net_name: &str,
    stub_obstacles: &StubObstacles<'_>,
) -> HashMap<(usize, usize, usize), SteinerTap> {
    let mut out: HashMap<(usize, usize, usize), (f64, SteinerTap)> = HashMap::new();
    let max_dist = grid.cell * 0.75 + 1e-6;
    for (k, slot) in routed.iter().enumerate() {
        if k == exclude_conn || conns[k].net != net {
            continue;
        }
        let Some(rc) = slot else {
            continue;
        };
        if rc.width + 1e-6 < min_width || uf.find(rc.a) != target_root {
            continue;
        }
        for (pts, layer_name) in &rc.segments {
            let l = layer_index(layer_name, layer_names.len());
            for w in pts.windows(2) {
                let (s0, s1) = (w[0], w[1]);
                if (s1.0 - s0.0).hypot(s1.1 - s0.1) < 1e-6 {
                    continue;
                }
                for (cc, rr) in grid.seg_cells(s0.0, s0.1, s1.0, s1.1) {
                    if grid.is_hard(l, cc, rr) {
                        continue;
                    }
                    let center = grid.center(cc, rr);
                    let pt = closest_point_on_segment(center.0, center.1, s0.0, s0.1, s1.0, s1.1);
                    let dist = (center.0 - pt.0).hypot(center.1 - pt.1);
                    if dist > max_dist {
                        continue;
                    }
                    if !stub_obstacles.clear(l, layer_name, net_name, min_width, center, pt) {
                        continue;
                    }
                    let key = (cc, rr, l);
                    let tap = SteinerTap {
                        dep_conn: k,
                        point: pt,
                        segment: Some((s0, s1)),
                    };
                    match out.get(&key) {
                        Some(&(prev_dist, _)) if prev_dist <= dist => {}
                        _ => {
                            out.insert(key, (dist, tap));
                        }
                    }
                }
            }
        }
        for &(vx, vy) in &rc.vias {
            let (vc, vr) = grid.cell_of(vx, vy);
            let center = grid.center(vc, vr);
            let dist = (center.0 - vx).hypot(center.1 - vy);
            if dist > max_dist {
                continue;
            }
            for (l, layer_name) in layer_names.iter().enumerate() {
                if grid.is_hard(l, vc, vr) {
                    continue;
                }
                if !stub_obstacles.clear(l, layer_name, net_name, min_width, center, (vx, vy)) {
                    continue;
                }
                let key = (vc, vr, l);
                let tap = SteinerTap {
                    dep_conn: k,
                    point: (vx, vy),
                    segment: None,
                };
                match out.get(&key) {
                    Some(&(prev_dist, _)) if prev_dist <= dist => {}
                    _ => {
                        out.insert(key, (dist, tap));
                    }
                }
            }
        }
    }
    out.into_iter().map(|(k, (_, tap))| (k, tap)).collect()
}

struct SelectedRoute {
    rank: (usize, usize, usize),
    a: usize,
    b: usize,
    end_a: PathEndpoint,
    end_b: PathEndpoint,
    via_in_pad: Vec<(f64, f64)>,
    path: CellPath,
}

/// Rip up `roots` and transitively rip up any committed connection whose
/// Steiner T-junction physically depended on them, releasing their grid cells
/// and returning every ripped connection index (only committed ones unless
/// `include_uncommitted` is true).
fn rip_up_cascade(
    roots: impl IntoIterator<Item = usize>,
    routed: &mut [Option<RoutedConn>],
    grid: &mut LayerGrid,
    include_uncommitted: bool,
) -> Vec<usize> {
    let mut stack: Vec<usize> = roots.into_iter().collect();
    let mut seen: BTreeSet<usize> = stack.iter().copied().collect();
    let mut ripped: Vec<usize> = Vec::new();
    while let Some(k) = stack.pop() {
        let was_routed = if let Some(rc) = routed[k].take() {
            grid.release(k as i32, &rc.owned);
            true
        } else {
            false
        };
        if was_routed || include_uncommitted {
            ripped.push(k);
        }
        if was_routed {
            for (d, slot) in routed.iter().enumerate() {
                if !seen.contains(&d) && slot.as_ref().is_some_and(|rc| rc.deps.contains(&k)) {
                    seen.insert(d);
                    stack.push(d);
                }
            }
        }
    }
    ripped
}

// Pad and self violations have only one possible victim. For pairwise
// conflicts, drop a high-degree connection first, then remove its incident
// edges so an already resolved pair never costs a second connection.
fn clearance_victims(
    violations: &[Violation],
    count: usize,
    protect: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut conflicts = vec![BTreeSet::new(); count];
    let mut forced = BTreeSet::new();
    for violation in violations {
        match *violation {
            Violation::ConnConn(a, b) if a != b => {
                conflicts[a].insert(b);
                conflicts[b].insert(a);
            }
            Violation::ConnConn(victim, _) | Violation::ConnPad { victim, .. } => {
                forced.insert(victim);
            }
        }
    }
    let mut victims = Vec::new();
    while let Some(v) = forced.pop_first().or_else(|| {
        conflicts
            .iter()
            .enumerate()
            .filter(|(_, set)| !set.is_empty())
            .max_by_key(|(i, set)| (set.len(), !protect(*i), std::cmp::Reverse(*i)))
            .map(|(i, _)| i)
    }) {
        victims.push(v);
        for neighbor in std::mem::take(&mut conflicts[v]) {
            conflicts[neighbor].remove(&v);
        }
    }
    victims
}

/// Exact-geometry verification of committed connections: reports copper that is
/// closer than the clearance to another net's track or to a foreign pad. This
/// catches sub-cell violations the grid's cell-resolution bookkeeping misses
/// (tight parallel runs, via rings, stubs clipping a neighbour pad).
pub fn rrr_find_violations(
    routed: &[Option<RoutedConn>],
    conns: &[Conn],
    routes: &[NetRoute],
    pads: &[PadObstacle],
    layer_count: usize,
    via_spec: ViaSpec,
    rules: &core_rs::DesignRulesConfig,
) -> Vec<Violation> {
    let committed: Vec<usize> = (0..routed.len()).filter(|&i| routed[i].is_some()).collect();
    let mut out: Vec<Violation> = Vec::new();
    let geometry = |rc: &RoutedConn, x: f64, y: f64| {
        if rc
            .via_in_pad
            .iter()
            .any(|&(vx, vy)| (vx - x).hypot(vy - y) < 0.01)
        {
            (via_spec.pad_diameter, via_spec.pad_drill)
        } else {
            (via_spec.diameter, via_spec.drill)
        }
    };

    // Connection vs connection (same layer) — parallel pair scan over Rayon.
    let conn_conn: Vec<Violation> = committed
        .par_iter()
        .enumerate()
        .flat_map(|(ii, &x)| {
            let mut hits = Vec::new();
            for &y in &committed[ii + 1..] {
                if conns[x].net == conns[y].net {
                    continue;
                }
                let rx = routed[x].as_ref().unwrap();
                let ry = routed[y].as_ref().unwrap();
                let need = rx.width / 2.0 + ry.width / 2.0 + rules.min_clearance;
                let mut hit = false;
                'pair: for (sx, lx) in &rx.segments {
                    for (sy, ly) in &ry.segments {
                        if lx != ly {
                            continue;
                        }
                        for wa in sx.windows(2) {
                            for wb in sy.windows(2) {
                                if segment_segment_distance(wa[0], wa[1], wb[0], wb[1]) < need {
                                    hit = true;
                                    break 'pair;
                                }
                            }
                        }
                    }
                }
                if hit {
                    hits.push(Violation::ConnConn(x, y));
                }
            }
            hits
        })
        .collect();
    out.extend(conn_conn);

    // Via vs via — barrels must not collide, even on the same net (two drills in
    // the same spot is not manufacturable). Checked pairwise, plus each
    // connection against its own vias. Parallel per committed connection.
    let via_violations: Vec<Violation> = committed
        .par_iter()
        .enumerate()
        .flat_map(|(ii, &x)| {
            let mut hits = Vec::new();
            let rx = routed[x].as_ref().unwrap();
            for (i, &(ax, ay)) in rx.vias.iter().enumerate() {
                for &(bx, by) in rx.vias.iter().skip(i + 1) {
                    if (ax - bx).hypot(ay - by)
                        < via_spacing(rules, geometry(rx, ax, ay), geometry(rx, bx, by))
                    {
                        hits.push(Violation::ConnConn(x, x));
                    }
                }
            }
            for &y in &committed[ii + 1..] {
                let ry = routed[y].as_ref().unwrap();
                let mut hit = false;
                'via: for &(ax, ay) in &rx.vias {
                    for &(bx, by) in &ry.vias {
                        if (ax - bx).hypot(ay - by)
                            < via_spacing(rules, geometry(rx, ax, ay), geometry(ry, bx, by))
                        {
                            hit = true;
                            break 'via;
                        }
                    }
                }
                // A barrel spans every layer, so it must clear the other
                // net's tracks whatever layer they are on.
                if !hit && conns[x].net != conns[y].net {
                    let barrel_hits = |source: &RoutedConn, other: &RoutedConn| {
                        source.vias.iter().any(|&(vx, vy)| {
                            other.segments.iter().any(|(segment, _)| {
                                segment.windows(2).any(|w| {
                                    point_segment_distance(vx, vy, w[0].0, w[0].1, w[1].0, w[1].1)
                                        < geometry(source, vx, vy).0 / 2.0
                                            + other.width / 2.0
                                            + rules.min_via_track_clearance
                                })
                            })
                        })
                    };
                    hit = barrel_hits(rx, ry) || barrel_hits(ry, rx);
                }
                if hit {
                    hits.push(Violation::ConnConn(x, y));
                }
            }
            hits
        })
        .collect();
    out.extend(via_violations);

    // Connection vs foreign pad — parallel per committed connection.
    let pad_violations: Vec<Violation> = committed
        .par_iter()
        .flat_map(|&x| {
            let mut hits = Vec::new();
            let rx = routed[x].as_ref().unwrap();
            for pad in pads {
                if pad.net.as_deref() == Some(routes[conns[x].net].name.as_str()) {
                    continue;
                }
                let need = rx.width / 2.0 + rules.pad_track_clearance(pad.is_plated());
                let mut hit = false;
                'seg: for (segment, layer) in &rx.segments {
                    if !pad.layers[layer_index(layer, layer_count)] {
                        continue;
                    }
                    for window in segment.windows(2) {
                        if pad.within_segment_gap(window[0], window[1], need) {
                            hit = true;
                            break 'seg;
                        }
                    }
                }
                // Vias drill through the pad's side whichever layers the
                // connection's tracks use.
                if !hit && pad.layers.iter().any(|on| *on) {
                    hit = rx.vias.iter().any(|&(vx, vy)| {
                        pad.land.point_sdf(vx, vy)
                            < geometry(rx, vx, vy).0 / 2.0 + rules.min_via_pad_clearance
                    });
                }
                if hit {
                    let (hw, hh) = pad.land.world_half_extents();
                    hits.push(Violation::ConnPad {
                        victim: x,
                        cx: pad.land.x,
                        cy: pad.land.y,
                        hw,
                        hh,
                        layers: pad.layers.clone(),
                    });
                }
            }
            hits
        })
        .collect();
    out.extend(pad_violations);

    out
}

/// Orderings of connection indices that define routing patterns. Index 0 is
/// always the baseline longest-first order (the classic router); then a
/// shortest-first order; then a spectrum of perturbations. The baseline order
/// is empirically the most robust (it routes the constrained nets before the
/// easy ones fill the channels), so instead of burning trials on pure random
/// permutations we explore *around* the winner: mild adjacent-pair swaps, then
/// contiguous block reversals, then fully random permutations. Different
/// orders make rip-up & retry converge on different layouts, and the optimizer
/// keeps the best-scoring one.
fn build_orderings(conns: &[Conn], base_order: Vec<usize>, max_trials: usize) -> Vec<Vec<usize>> {
    let trials = max_trials.clamp(1, 8);
    let mut orderings = Vec::with_capacity(trials);
    orderings.push(base_order.clone()); // baseline: longest-first
    if trials > 1 {
        let mut reversed = base_order.clone(); // shortest-first
        reversed.reverse();
        orderings.push(reversed);
    }
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15 ^ (conns.len() as u64);
    let mut rng = move || {
        // xorshift64* PRNG for deterministic, cheap randomness.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for i in 2..trials {
        // Trial 2..: mild local perturbations of the winning baseline; later
        // trials grow more aggressive until they become full random perms.
        match i {
            2 | 3 => {
                // k adjacent-pair swaps (1 or 2): stays very close to baseline.
                let mut perm = base_order.clone();
                let swaps = if i == 2 { 1 } else { 2 };
                for _ in 0..swaps {
                    let idx = (rng() % (perm.len() as u64 - 1)) as usize;
                    perm.swap(idx, idx + 1);
                }
                orderings.push(perm);
            }
            4 | 5 => {
                // Reverse a random contiguous block: jump to a distinct region
                // of the ordering space without destroying the ordering's tail.
                let mut perm = base_order.clone();
                let len = perm.len();
                if len > 1 {
                    let a = (rng() % len as u64) as usize;
                    let b = (rng() % len as u64) as usize;
                    let (lo, hi) = (a.min(b), a.max(b));
                    perm[lo..=hi].reverse();
                }
                orderings.push(perm);
            }
            _ => {
                // Full Fisher–Yates shuffle for diversity.
                let mut perm = base_order.clone();
                for k in (1..perm.len()).rev() {
                    let j = (rng() % (k as u64 + 1)) as usize;
                    perm.swap(k, j);
                }
                orderings.push(perm);
            }
        }
    }
    orderings
}

/// Convert the committed connections into a RouteCandidate (traces + vias +
/// stats). Used for the final result and for the live partial copper that is
/// shipped to the editor while routing is still running.
fn assemble_candidate(
    routed: &[Option<RoutedConn>],
    conns: &[Conn],
    routes: &[NetRoute],
    nets_routed: usize,
    via: ViaSpec,
) -> RouteCandidate {
    assemble_filtered(routed, conns, routes, nets_routed, via, &BTreeSet::new())
}

// Apply the same dependency cascade as an actual rip-up without modifying
// the live occupancy grid, queue, history or via mask.
fn excluded_branches(routed: &[Option<RoutedConn>], victims: Vec<usize>) -> BTreeSet<usize> {
    let mut excluded: BTreeSet<_> = victims.into_iter().collect();
    if !excluded.is_empty() {
        loop {
            let before = excluded.len();
            for (i, rc) in routed.iter().enumerate() {
                if rc
                    .as_ref()
                    .is_some_and(|r| r.deps.iter().any(|d| excluded.contains(d)))
                {
                    excluded.insert(i);
                }
            }
            if excluded.len() == before {
                break;
            }
        }
    }
    excluded
}

fn assemble_filtered(
    routed: &[Option<RoutedConn>],
    conns: &[Conn],
    routes: &[NetRoute],
    nets_routed: usize,
    via: ViaSpec,
    excluded: &BTreeSet<usize>,
) -> RouteCandidate {
    let mut traces: Vec<BoardTrace> = Vec::new();
    let mut out_vias: Vec<BoardVia> = Vec::new();
    let mut trace_seq = 0usize;
    let mut via_seq = 0usize;
    let mut unrouted = 0usize;
    let mut unrouted_connections = Vec::new();
    for (c, slot) in routed.iter().enumerate() {
        let Some(rc) = slot.as_ref().filter(|_| !excluded.contains(&c)) else {
            unrouted += 1;
            let conn = &conns[c];
            unrouted_connections.push(UnroutedConnection {
                net: routes[conn.net].name.clone(),
                from: routes[conn.net].anchors[conn.a].label.clone(),
                to: routes[conn.net].anchors[conn.b].label.clone(),
            });
            continue;
        };
        let name = routes[conns[c].net].name.clone();
        let width = rc.width;
        for (pts, seg_layer) in &rc.segments {
            for pair in pts.windows(2) {
                let (x1, y1) = pair[0];
                let (x2, y2) = pair[1];
                if (x1 - x2).abs() < 0.01 && (y1 - y2).abs() < 0.01 {
                    continue;
                }
                trace_seq += 1;
                traces.push(BoardTrace {
                    bulge: 0.0,
                    id: format!("ar-{}-{}", name, trace_seq),
                    layer: seg_layer.clone(),
                    width,
                    net_name: Some(name.clone()),
                    x1,
                    y1,
                    x2,
                    y2,
                });
            }
        }
        for &(vx, vy) in &rc.vias {
            via_seq += 1;
            let is_via_in_pad = rc
                .via_in_pad
                .iter()
                .any(|&(px, py)| (px - vx).hypot(py - vy) < 0.01);
            out_vias.push(BoardVia {
                id: format!("arv-{}-{}", name, via_seq),
                x: vx,
                y: vy,
                diameter: if is_via_in_pad {
                    via.pad_diameter
                } else {
                    via.diameter
                },
                drill: if is_via_in_pad {
                    via.pad_drill
                } else {
                    via.drill
                },
                net_name: Some(name.clone()),
                stack: None,
            });
        }
    }
    let traces = merge_overlapping_collinear_traces(traces);
    let wirelength = traces
        .iter()
        .map(|t| (t.x1 - t.x2).hypot(t.y1 - t.y2))
        .sum();
    RouteCandidate {
        traces,
        vias: out_vias,
        fallbacks: unrouted,
        unrouted_connections,
        wirelength,
        nets_routed,
    }
}

/// Merge collinear overlapping trace segments of the same net, layer, and width
/// so multi-pin nets sharing a pad escape stub do not emit duplicate stacked tracks.
fn merge_overlapping_collinear_traces(mut traces: Vec<BoardTrace>) -> Vec<BoardTrace> {
    let mut i = 0;
    while i < traces.len() {
        let mut merged_any = false;
        let mut j = i + 1;
        while j < traces.len() {
            if traces[i].net_name != traces[j].net_name
                || traces[i].layer != traces[j].layer
                || (traces[i].width - traces[j].width).abs() > 1e-6
            {
                j += 1;
                continue;
            }
            let (ax, ay, bx, by) = (traces[i].x1, traces[i].y1, traces[i].x2, traces[i].y2);
            let (cx, cy, dx, dy) = (traces[j].x1, traces[j].y1, traces[j].x2, traces[j].y2);
            let len_a = (bx - ax).hypot(by - ay);
            let len_b = (dx - cx).hypot(dy - cy);
            if len_a < 1e-6 || len_b < 1e-6 {
                j += 1;
                continue;
            }
            let (ux, uy) = ((bx - ax) / len_a, (by - ay) / len_a);
            let perp_c = ((cx - ax) * uy - (cy - ay) * ux).abs();
            let perp_d = ((dx - ax) * uy - (dy - ay) * ux).abs();
            // Require parallel headings as well as collinearity of endpoints.
            let cross_dir = ((dx - cx) * uy - (dy - cy) * ux).abs() / len_b;
            if perp_c < 1e-3 && perp_d < 1e-3 && cross_dir < 1e-3 {
                let sc = (cx - ax) * ux + (cy - ay) * uy;
                let sd = (dx - ax) * ux + (dy - ay) * uy;
                let (s_min, s_max) = (sc.min(sd), sc.max(sd));
                // Merge when the two collinear segments overlap by > 0.001 units.
                if s_max > 1e-3 && s_min < len_a - 1e-3 {
                    let u_min = 0.0_f64.min(s_min);
                    let u_max = len_a.max(s_max);
                    traces[i].x1 = ax + u_min * ux;
                    traces[i].y1 = ay + u_min * uy;
                    traces[i].x2 = ax + u_max * ux;
                    traces[i].y2 = ay + u_max * uy;
                    traces.remove(j);
                    merged_any = true;
                    continue;
                }
            }
            j += 1;
        }
        if !merged_any {
            i += 1;
        }
    }
    traces
}

/// A shared routing run must meet every selected net's via preference. A
/// single-net run uses that net's explicit values, clamped by manufacturing
/// minima; mixed runs use the largest requested geometry conservatively.
pub(super) fn via_spec_for_routes(project: &Project, routes: &[NetRoute]) -> ViaSpec {
    let mut rules = project.design_rules.clone();
    if !routes.is_empty() {
        rules.default_via_diameter = routes
            .iter()
            .map(|r| {
                project
                    .board
                    .net_settings
                    .iter()
                    .find(|s| s.net_name == r.name)
                    .and_then(|s| s.via_diameter)
                    .unwrap_or(project.design_rules.default_via_diameter)
            })
            .fold(rules.min_via_diameter, f64::max);
        rules.default_via_drill = routes
            .iter()
            .map(|r| {
                project
                    .board
                    .net_settings
                    .iter()
                    .find(|s| s.net_name == r.name)
                    .and_then(|s| s.via_drill)
                    .unwrap_or(project.design_rules.default_via_drill)
            })
            .fold(rules.min_via_drill, f64::max);
    }
    ViaSpec::from_rules(&rules)
}

/// Route the board with rip-up & retry. Produces a RouteCandidate whose copper
/// is guaranteed short-free; `fallbacks` counts connections left unrouted.
/// When `optimize` is true, several connection orderings are tried in parallel
/// (Rayon) and the best-scoring pattern is kept.
/// The rip-up-and-retry router. This is the top of the routing engine, so it
/// takes the whole job: design, what to route, stackup, effort and targets.
#[allow(clippy::too_many_arguments)]
// A completed SMD fanout ends at an existing through-via. Start its long
// connection on an inner layer instead of exhaustively searching the crowded
// pad surface first. This is only a preference: unchanged physical guards and
// the unrestricted fallback still decide whether a route exists.
fn preferred_connection_layer(
    index: usize,
    layer_count: usize,
    net: &str,
    a: &RouteAnchor,
    b: &RouteAnchor,
    fixed_vias: &[core_rs::BoardVia],
) -> usize {
    #[cfg(test)]
    if let Ok(value) = std::env::var("AIR_EDA_EXPERIMENT_PREFERRED_LAYER") {
        let layer = value.parse::<usize>().expect("offline preferred layer");
        assert!(layer < layer_count);
        return layer;
    }
    let retained_fanout = |anchor: &RouteAnchor| {
        matches!(anchor.layer, PadLayer::Both)
            && fixed_vias.iter().any(|v| {
                v.net_name.as_deref() == Some(net) && (v.x - anchor.x).hypot(v.y - anchor.y) < 1e-6
            })
    };
    if layer_count > 2 && retained_fanout(a) && retained_fanout(b) {
        1 + index % (layer_count - 2)
    } else {
        index % layer_count
    }
}

fn set_comparison_ids(traces: &mut [BoardTrace], vias: &mut [BoardVia]) {
    // The normal IDs contain global serials. Inserting a single edge
    // would renumber unrelated tracks and vias in DRC fingerprints.
    for t in traces {
        t.id = format!(
            "trial-t-{}-{}-{:x}-{:x}-{:x}-{:x}-{:x}",
            t.net_name.as_deref().unwrap_or_default(),
            t.layer,
            t.width.to_bits(),
            t.x1.to_bits(),
            t.y1.to_bits(),
            t.x2.to_bits(),
            t.y2.to_bits()
        );
    }
    for v in vias {
        v.id = format!(
            "trial-v-{}-{:x}-{:x}-{:x}-{:x}",
            v.net_name.as_deref().unwrap_or_default(),
            v.x.to_bits(),
            v.y.to_bits(),
            v.diameter.to_bits(),
            v.drill.to_bits()
        );
    }
}

// A replacement can miss a same-net branch or divide a fill even when
// it has no geometric conflicts. Compare actual pad connectivity.
fn improves_swap(
    before: &Project,
    after: &Project,
    library: &HashMap<String, ComponentFootprint>,
    gap: &str,
    affected: &BTreeSet<&str>,
) -> bool {
    use crate::common::connectivity::{board_connectivity, pour_pad_components};
    use crate::common::pour_geometry::resolved_copper_regions;
    let old = board_connectivity(before, library);
    let new = board_connectivity(after, library);
    if !old.nets.iter().any(|n| n.net_name == gap)
        || !old.nets.iter().all(|n| {
            new.nets.iter().any(|m| {
                m.net_name == n.net_name
                    && m.required_segments == n.required_segments
                    && m.connected_segments >= n.connected_segments + usize::from(n.net_name == gap)
            })
        })
    {
        return false;
    }
    let old_regions = resolved_copper_regions(before, library);
    let new_regions = resolved_copper_regions(after, library);
    for net in affected {
        let a = pour_pad_components(before, library, &old_regions, net);
        let b = pour_pad_components(after, library, &new_regions, net);
        if !super::bridge::preserves_groups(&a.pads, &b.pads) {
            return false;
        }
    }
    super::cleanup::routing_issue_fingerprints(after, library)
        .is_subset(&super::cleanup::routing_issue_fingerprints(before, library))
}

// The queue belongs exclusively to a swap until it commits or rolls back.
struct LocalSwap {
    gap: usize,
    originals: Vec<(usize, RoutedConn)>,
}

impl LocalSwap {
    fn start(
        gap: usize,
        blockers: &[usize],
        routed: &mut [Option<RoutedConn>],
        grid: &mut LayerGrid,
    ) -> Self {
        let mut originals = Vec::with_capacity(blockers.len());
        for &i in blockers {
            let old = routed[i].take().expect("validated blocker");
            grid.release(i as i32, &old.owned);
            originals.push((i, old));
        }
        Self { gap, originals }
    }

    fn completed_prefix(&self, remaining: usize, routed: &[Option<RoutedConn>]) -> bool {
        let attempted = 1 + self.originals.len() - remaining;
        self.members().take(attempted).all(|i| routed[i].is_some())
    }

    fn members(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(self.gap).chain(self.originals.iter().map(|(i, _)| *i))
    }

    fn rollback(self, routed: &mut [Option<RoutedConn>], grid: &mut LayerGrid) {
        // Release every provisional claim first: a replacement may occupy
        // the other blocker's former cells.
        for i in self.members() {
            if let Some(rc) = routed[i].take() {
                grid.release(i as i32, &rc.owned);
            }
        }
        for (i, old) in self.originals {
            grid.restore(i as i32, &old.owned);
            routed[i] = Some(old);
        }
    }
}

fn independent_blocker(i: usize, conns: &[Conn], routed: &[Option<RoutedConn>]) -> bool {
    let Some(rc) = &routed[i] else {
        return false;
    };
    let edge = &conns[i];
    rc.deps.is_empty()
        && !routed.iter().flatten().any(|r| r.deps.contains(&i))
        && ((rc.a, rc.b) == (edge.a, edge.b) || (rc.b, rc.a) == (edge.a, edge.b))
}

// Count occupied cells along pad-to-escape stubs, preferring the traces that
// close off several exits. Ties use the connection index for reproducibility.
const MAX_BLOCKERS: usize = 2;
// Two retry orders for each of the first 96 independent pairs. This
// also bounds the extra work when no user timeout is configured.
const MAX_PAIR_GAPS: usize = 96;

fn escape_blockers(
    grid: &LayerGrid,
    conn: &Conn,
    route: &NetRoute,
    via: ViaSpec,
    conns: &[Conn],
) -> Vec<usize> {
    let mut hits = HashMap::<usize, usize>::new();
    for a in [&route.anchors[conn.a], &route.anchors[conn.b]] {
        for (x, y) in pad_escape_cells(grid, a, via) {
            let (ex, ey) = grid.center(x, y);
            for l in pad_layer_indexes(a.layer, grid.layer_count) {
                for (c, r) in grid.seg_cells(a.x, a.y, ex, ey) {
                    let owner = grid.owner(l, c, r);
                    if owner >= 0 && conns[owner as usize].net != conn.net {
                        *hits.entry(owner as usize).or_default() += 1;
                    }
                }
            }
        }
    }
    let mut blockers: Vec<_> = hits.into_iter().collect();
    blockers.sort_by_key(|&(i, n)| (std::cmp::Reverse(n), i));
    blockers
        .into_iter()
        .take(MAX_BLOCKERS)
        .map(|(i, _)| i)
        .collect()
}

// Limits count priority-queue pops, not wall time. This keeps the same
// search effort across native and WASM, even when a worker is preempted.
const SHORT_PROBE: usize = 24_000;
const LONG_PROBE: usize = 180_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Probe {
    Forward,
    Refine,
    Fanout,
    Tap,
    Reverse,
    Bridge { last_gap: bool },
}

impl Probe {
    fn limit(self) -> usize {
        match self {
            Self::Tap | Self::Forward | Self::Bridge { last_gap: false } => SHORT_PROBE,
            Self::Fanout | Self::Refine | Self::Reverse | Self::Bridge { last_gap: true } => {
                LONG_PROBE
            }
        }
    }
}

// Both primary directions have already been probed before the bridge pass.
// Alternatives are sorted by length and span the original MST cut.
fn candidate_edges(conn: &Conn, probe: Option<Probe>) -> impl Iterator<Item = (usize, usize)> + '_ {
    let primary = match probe {
        Some(Probe::Reverse) => Some((conn.b, conn.a)),
        Some(Probe::Bridge { .. }) => None,
        _ => Some((conn.a, conn.b)),
    };
    let count = match probe {
        None => conn.alternatives.len(),
        Some(Probe::Bridge { last_gap: true }) => 5,
        Some(Probe::Fanout | Probe::Bridge { last_gap: false }) => 2,
        _ => 0,
    };
    primary
        .into_iter()
        .chain(conn.alternatives.iter().copied().take(count))
}

// Smaller jobs benefit from completing difficult nets before nearby channels fill.
const MIN_PROBE_CONNECTIONS: usize = 256;

// Recount after the first pass. A large fan-out net can now be just one
// edge away from completion. Keep the distance order within each group.
fn completion_order(
    order: &[usize],
    net_count: usize,
    net: impl Fn(usize) -> usize,
    committed: impl Fn(usize) -> bool,
    distance: impl Fn(usize) -> f64,
) -> (Vec<usize>, Vec<usize>) {
    let mut gaps = vec![0usize; net_count];
    let mut pending = Vec::new();
    for &c in order {
        if !committed(c) {
            gaps[net(c)] += 1;
            pending.push(c);
        }
    }
    pending.sort_by(|&a, &b| {
        (gaps[net(a)] != 1).cmp(&(gaps[net(b)] != 1))
            .then_with(|| distance(a).total_cmp(&distance(b)))
    });
    (pending, gaps)
}

pub struct RetryOptions {
    pub optimize: bool,
    pub max_trials: usize,
    pub layer_count: usize,
}

pub fn rip_up_retry_route(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    net_filter: Option<&BTreeSet<String>>,
    RetryOptions {
        optimize,
        max_trials,
        layer_count,
    }: RetryOptions,
    length_targets: Option<&HashMap<String, f64>>,
    progress: &ProgressReporter,
) -> RouteCandidate {
    let via_spec = via_spec_for_routes(project, routes);
    let minimum_width = project.design_rules.min_track_width;
    let fixed_traces = collect_kept_traces(project, net_filter);
    let fixed_vias = collect_kept_vias(project, net_filter);
    let outline = board_outline_polygon(&project.board);
    // Build the connection list (MST edges per net) and net ownership.
    let mut conns: Vec<Conn> = Vec::new();
    let mut conn_net: Vec<i32> = Vec::new();
    // Total direct pad-to-pad distance per net, used to split a length target
    // across the net's connections proportionally.
    let mut net_direct_total: Vec<f64> = vec![0.0; routes.len()];
    let mut nets_routed = 0;
    for (ni, route) in routes.iter().enumerate() {
        let tree = mst_edges(&route.anchors);
        if !tree.is_empty() {
            nets_routed += 1;
        }
        for &(a, b) in &tree {
            conns.push(Conn {
                net: ni,
                a,
                b,
                width: legal_connection_width(route, a, b, minimum_width),
                alternatives: nets::alternatives_for_tree_edge(&route.anchors, &tree, (a, b)),
            });
            conn_net.push(ni as i32);
            let direct = (route.anchors[a].x - route.anchors[b].x)
                .hypot(route.anchors[a].y - route.anchors[b].y);
            net_direct_total[ni] += direct;
        }
    }

    // Routing patterns to try: longest-first (baseline), then shortest-first
    // and seeded random permutations when optimizing — each ordering makes the
    // rip-up & retry engine converge on a different layout, and the best wins.
    let mut base_order: Vec<usize> = (0..conns.len()).collect();
    let conn_len = |c: &Conn| {
        let a = &routes[c.net].anchors[c.a];
        let b = &routes[c.net].anchors[c.b];
        (a.x - b.x).hypot(a.y - b.y)
    };
    base_order.sort_by(|&i, &j| conn_len(&conns[j]).total_cmp(&conn_len(&conns[i])));
    let orderings = build_orderings(&conns, base_order, if optimize { max_trials } else { 1 });

    let rules = &project.design_rules;
    let pad_via_keepouts: Vec<_> = fixed_vias
        .iter()
        .map(|v| {
            let spacing = via_spacing(
                rules,
                (via_spec.pad_diameter, via_spec.pad_drill),
                (v.diameter, v.drill),
            );
            (v.x, v.y, spacing)
        })
        .collect();
    // A shortest-path probe cannot enforce a requested length target.
    let staged =
        conns.len() >= MIN_PROBE_CONNECTIONS && length_targets.is_none_or(HashMap::is_empty);
    let extra_passes = if staged { 6 + 2 * MAX_BLOCKERS } else { 0 };
    let budget = conns.len() * (RRR_MAX_RIPUP + 4 + RRR_MAX_REPAIR * 4 + extra_passes)
        + 32
        + if staged { 6 * MAX_PAIR_GAPS } else { 0 };

    info!(
        "rrr: start conns={} budget={} nets_routed={} trials={}",
        conns.len(),
        budget,
        nets_routed,
        orderings.len()
    );
    progress.mark_started(super::parallel::threads(), conns.len(), budget);
    progress.report(|p| {
        p.trials = orderings.len();
        p.trial = 1;
    });

    // One rip-up & retry pass for a given connection ordering. Each trial builds
    // its own occupancy grid, so trials are fully independent and can be run in
    // parallel (the optimizer below). Only locals are mutated here; the shared
    // connection data above is captured immutably.
    let layer_names = copper_layers(layer_count);
    let nonplated_drills: Vec<_> = collect_part_pad_flashes(project, library)
        .iter()
        .filter_map(|(flash, _)| nonplated_drill(flash))
        .collect();
    let drill_gap = project
        .design_rules
        .min_hole_clearance
        .unwrap_or(project.design_rules.min_clearance);
    let rank = |candidate: &RouteCandidate| {
        copper_rank(project, library, &fixed_traces, &fixed_vias, candidate)
    };
    let route_with_order = |order: &[usize],
                            report_partial: bool,
                            time_limit: Option<std::time::Duration>|
     -> RouteCandidate {
        let hard_layers: Vec<RouteGrid> = layer_names
            .iter()
            .enumerate()
            .map(|(li, name)| {
                build_route_grid(
                    project,
                    library,
                    routes,
                    net_filter,
                    name,
                    li,
                    layer_names.len(),
                    &[],
                )
            })
            .collect();
        let mut grid = LayerGrid::from_hard(&hard_layers);
        grid.cancellation = progress.cancellation_flag();
        let pad_obstacles = resolve_board_pads(project, library)
            .into_iter()
            .map(|pad| {
                let mut layers = vec![false; layer_names.len()];
                if pad.plated {
                    for layer in layers.iter_mut() {
                        *layer = true;
                    }
                } else if pad.side == "back" {
                    if let Some(last) = layers.last_mut() {
                        *last = true;
                    }
                } else if let Some(first) = layers.first_mut() {
                    *first = true;
                }
                PadObstacle {
                    land: pad.land(),
                    net: pad.net,
                    layers,
                }
            })
            .collect::<Vec<_>>();
        // A track-clear grid cell is not necessarily a via-clear cell: the
        // normal via is wider and drills through every layer. Use its real
        // radius against fixed pads/tracks instead of testing only the centre
        // against the signal-track halo.
        let mut via_grid = RouteGrid::new(
            grid.min_x,
            grid.min_y,
            grid.min_x + (grid.cols - 1) as f64 * grid.cell,
            grid.min_y + (grid.rows - 1) as f64 * grid.cell,
            grid.cell,
        );
        for &drill in &nonplated_drills {
            block_drill(&mut via_grid, drill, via_spec.diameter / 2.0 + drill_gap);
        }
        let pad_gap = project.design_rules.min_via_pad_clearance;
        for p in &pad_obstacles {
            block_land(&mut via_grid, p.land, via_spec.diameter / 2.0 + pad_gap);
        }
        let own_net = if routes.len() == 1 {
            Some(routes[0].name.as_str())
        } else {
            None
        };
        for t in &fixed_traces {
            if own_net.is_some() && t.net_name.as_deref() == own_net {
                continue;
            }
            if t.layer == "front_copper" || t.layer == "back_copper" || t.layer.starts_with("in") {
                via_grid.block_segment_with_radius(
                    t.x1,
                    t.y1,
                    t.x2,
                    t.y2,
                    via_spec.diameter / 2.0
                        + t.width / 2.0
                        + project.design_rules.min_via_track_clearance,
                );
            }
        }
        for v in &fixed_vias {
            let spacing = via_spacing(
                rules,
                (via_spec.diameter, via_spec.drill),
                (v.diameter, v.drill),
            );
            via_grid.block_disk_centres(v.x, v.y, spacing);
        }
        if let Some(boundary) = outline.as_deref() {
            block_outline(
                &mut via_grid,
                boundary,
                rules.min_edge_clearance + via_spec.diameter / 2.0,
            );
        }
        grid.via_blocked = std::mem::take(&mut via_grid.blocked);
        // During the append-only probes a new barrel must clear every
        // committed track, including stubs. Return to the fixed mask before
        // negotiated routing, where those tracks may be ripped up.
        let mut fixed_via_mask = staged.then(|| grid.via_blocked.clone());
        let cell = grid.cell;
        let via_halo = |track_halo: i64, width: f64| {
            let clearance = (via_spec.diameter + width) / 2.0 + rules.min_via_track_clearance;
            (track_halo + 1).max((clearance / cell).ceil() as i64)
        };
        let mut reserve_via_sites = |grid: &mut LayerGrid, rc: &RoutedConn| {
            let radius = (via_spec.diameter + rc.width) / 2.0 + rules.min_via_track_clearance;
            std::mem::swap(&mut grid.via_blocked, &mut via_grid.blocked);
            for (points, _) in &rc.segments {
                for w in points.windows(2) {
                    via_grid.block_segment_with_radius(w[0].0, w[0].1, w[1].0, w[1].1, radius);
                }
            }
            std::mem::swap(&mut grid.via_blocked, &mut via_grid.blocked);
        };
        let stub_obstacles = StubObstacles {
            pads: &pad_obstacles,
            nonplated_drills: &nonplated_drills,
            drill_gap,
            traces: &fixed_traces,
            vias: &fixed_vias,
            outline: outline.as_deref(),
            edge_clearance: rules.min_edge_clearance,
            via_track_gap: project.design_rules.min_via_track_clearance,
            clearance: project.design_rules.min_clearance,
            pad_track_smd: project.design_rules.pad_track_clearance(false),
            pad_track_pth: project.design_rules.pad_track_clearance(true),
            via_pad_gap: project.design_rules.min_via_pad_clearance,
        };

        let mut routed: Vec<Option<RoutedConn>> = (0..conns.len()).map(|_| None).collect();
        let mut ripups = vec![0usize; conns.len()];
        let prioritize = |routed: &[Option<RoutedConn>]| {
            completion_order(
                order,
                routes.len(),
                |i| conns[i].net,
                |i| routed[i].is_some(),
                |i| conn_len(&conns[i]),
            )
        };
        let mut queue = VecDeque::new();
        if staged {
            let (pending, _) = prioritize(&routed);
            queue.extend(pending.into_iter().map(|i| (i, Some(Probe::Forward))));
        } else {
            queue.extend(order.iter().map(|&i| (i, None)));
        }
        enum Stage {
            Reverse,
            Bridge,
            FindBlockers,
            Swap,
            Refine,
            Pairs,
            RetryPairs,
            Negotiated,
        }
        let mut stage = if staged {
            Stage::Reverse
        } else {
            Stage::Negotiated
        };
        let mut swaps = VecDeque::new();
        let mut pairs: VecDeque<(usize, [usize; 2])> = VecDeque::new();
        let mut pair_baseline = None;
        let mut stable_mask = None;
        let mut variable = BTreeSet::new();

        let snapshot = |routed: &[Option<RoutedConn>], hits: &[Violation]| {
            // Match the final clearance guard: uncommittable copper cannot
            // count towards either side of the connectivity comparison.
            let victims = clearance_victims(hits, conns.len(), |i| {
                routes[conns[i].net].anchors.len() == 2
            });
            let removed = excluded_branches(routed, victims);
            let mut candidate =
                assemble_filtered(routed, &conns, routes, nets_routed, via_spec, &removed);
            set_comparison_ids(&mut candidate.traces, &mut candidate.vias);
            let mut scratch = project.clone();
            scratch.board.traces = fixed_traces
                .iter()
                .cloned()
                .chain(candidate.traces)
                .collect();
            scratch.board.vias = fixed_vias.iter().cloned().chain(candidate.vias).collect();
            scratch
        };
        let mut hints = vec![Vec::new(); conns.len()];
        let mut trial: Option<LocalSwap> = None;
        let mut refinement: Option<usize> = None;
        let mut failed = vec![false; conns.len()];
        let mut steps = 0usize;
        let mut halo_bonus: i64 = 0;
        let rrr_start = super::clock::Instant::now();
        let mut last_partial_emit = rrr_start;
        let mut last_partial_routed = 0usize;
        let is_timed_out =
            || time_limit.is_some_and(|limit| rrr_start.elapsed() >= limit);

        // Checkpoint before refinement and destructive changes. Pure retries that
        // haven't added any copper since the last removal need no new scan.
        let mut best: Option<(CopperRank, RouteCandidate)> = None;
        let mut dirty = false;
        let mut checkpoint = |routed: &[Option<RoutedConn>], violations: &[Violation]| {
            let victims = clearance_victims(violations, conns.len(), |c| {
                routes[conns[c].net].anchors.len() == 2
            });
            let excluded = excluded_branches(routed, victims);
            let candidate = assemble_filtered(
                routed, &conns, routes, nets_routed, via_spec, &excluded,
            );
            let key = rank(&candidate);
            if best.as_ref().is_none_or(|(old, _)| key < *old) {
                info!("rrr: checkpoint {:?}", key);
                best = Some((key, candidate));
            }
        };

        for repair_round in 0..=RRR_MAX_REPAIR {
            // Drain the queue: route (and rip-up/retry) every pending connection.
            loop {
                // Grid occupancy can miss sub-cell conflicts. A final pad retry
                // is additive: discard its new copper if it would force a
                // previously committed trace or dependent branch off the board.
                // Resolve this even if cancellation arrived during the search.
                if let Some(i) = refinement.take() {
                    if let Some(rc) = &routed[i] {
                        let hits = rrr_find_violations(
                            &routed, &conns, routes, &pad_obstacles, layer_count, via_spec, rules,
                        );
                        if hits.iter().any(|v| v.involves(i)) {
                            grid.release(i as i32, &rc.owned);
                            routed[i] = None;
                        } else {
                            reserve_via_sites(&mut grid, rc);
                        }
                    }
                }
                // No partial trial is published. A multi-route trial rebuilds
                // via exclusions from fixed copper before each ordering.
                if steps >= budget || is_timed_out() || progress.is_cancelled() {
                    if let Some(t) = trial.take() {
                        t.rollback(&mut routed, &mut grid);
                        if let Some(mask) = fixed_via_mask.take() {
                            grid.via_blocked = mask;
                        }
                    }
                    break;
                }
                if let Some(t) = trial.take() {
                    if !queue.is_empty() && t.completed_prefix(queue.len(), &routed) {
                        trial = Some(t);
                    } else {
                        let pair: Vec<_> = t.members().collect();
                        let complete = pair.iter().all(|&i| routed[i].is_some());
                        let hits = if complete {
                            rrr_find_violations(
                                &routed,
                                &conns,
                                routes,
                                &pad_obstacles,
                                layer_count,
                                via_spec,
                                rules,
                            )
                        } else {
                            Vec::new()
                        };
                        let valid =
                            complete && hits.iter().all(|v| !pair.iter().any(|&i| v.involves(i)));
                        let valid = valid
                            && (pair.len() == 2 || {
                                let after = snapshot(&routed, &hits);
                                let name = |i: usize| routes[conns[i].net].name.as_str();
                                let affected = pair.iter().map(|&i| name(i)).collect();
                                if improves_swap(
                                    pair_baseline.as_ref().unwrap(),
                                    &after,
                                    library,
                                    name(t.gap),
                                    &affected,
                                ) {
                                    info!(
                                        "rrr: committed multi-swap net={} edges={:?}",
                                        name(t.gap),
                                        pair
                                    );
                                    pair_baseline = Some(after);
                                    true
                                } else {
                                    false
                                }
                            });
                        if valid {
                            // Keep the old via exclusion conservatively until negotiated
                            // routing restores the fixed mask. Other tracks may share it.
                            dirty = true;
                            if pair.len() == 2 {
                                for i in pair {
                                    reserve_via_sites(&mut grid, routed[i].as_ref().unwrap());
                                }
                            }
                        } else {
                            // Changing only the blocker order cannot rescue a
                            // failed first search for the gap itself.
                            if pair.len() == 3
                                && routed[t.gap].is_none()
                                && pairs.front().is_some_and(|(gap, _)| *gap == t.gap)
                            {
                                pairs.pop_front();
                            }
                            queue.clear();
                            t.rollback(&mut routed, &mut grid);
                        }
                    }
                }
                while queue.is_empty() {
                    match stage {
                        Stage::Reverse => {
                            let (pending, _) = prioritize(&routed);
                            queue.extend(pending.into_iter().map(|i| (i, Some(Probe::Reverse))));
                            stage = Stage::Bridge;
                        }
                        Stage::Bridge => {
                            let (pending, gaps) = prioritize(&routed);
                            for i in pending {
                                let conn = &conns[i];
                                if !conn.alternatives.is_empty() {
                                    let last_gap = gaps[conn.net] == 1;
                                    queue.push_back((i, Some(Probe::Bridge { last_gap })));
                                }
                            }
                            stage = Stage::FindBlockers;
                        }
                        Stage::FindBlockers => {
                            let (pending, _) = prioritize(&routed);
                            for i in pending {
                                let conn = &conns[i];
                                for b in escape_blockers(&grid, conn, &routes[conn.net], via_spec, &conns) {
                                    swaps.push_back((i, b));
                                }
                            }
                            stage = Stage::Swap;
                        }
                        Stage::Swap => {
                            let Some((gap, blocker)) = swaps.pop_front() else {
                                // The swaps established new trunks. Try joining each
                                // remaining multi-pad edge to its connected copper once.
                                let (pending, _) = prioritize(&routed);
                                for i in pending {
                                    if !conns[i].alternatives.is_empty() {
                                        queue.push_back((i, Some(Probe::Tap)));
                                    }
                                }
                                stage = Stage::Refine;
                                continue;
                            };
                            if routed[gap].is_some() {
                                continue;
                            }
                            if !independent_blocker(blocker, &conns, &routed) {
                                continue;
                            }
                            let swap = LocalSwap::start(gap, &[blocker], &mut routed, &mut grid);
                            queue.extend(swap.members().map(|i| (i, Some(Probe::Reverse))));
                            trial = Some(swap);
                        }
                        Stage::Refine => {
                            // Keep the fast result. Extra copper may split an existing
                            // pour even if every new track passes the grid checks.
                            let (pending, _) = prioritize(&routed);
                            if dirty && !pending.is_empty() {
                                let violations = rrr_find_violations(
                                    &routed,
                                    &conns,
                                    routes,
                                    &pad_obstacles,
                                    layer_count,
                                    via_spec,
                                    rules,
                                );
                                checkpoint(&routed, &violations);
                                dirty = false;
                            }
                            queue.extend(pending.into_iter().map(|i| (i, Some(Probe::Refine))));
                            stage = Stage::Pairs;
                        }
                        Stage::Pairs => {
                            let (pending, _) = prioritize(&routed);
                            let protected = |i: usize| {
                                let name = &routes[conns[i].net].name;
                                project
                                    .board
                                    .diff_pair_constraints
                                    .iter()
                                    .any(|p| p.plus_net == *name || p.minus_net == *name)
                                    || project
                                        .board
                                        .power_paths
                                        .iter()
                                        .any(|p| p.nets.contains(name))
                            };
                            for gap in pending {
                                if protected(gap) {
                                    continue;
                                }
                                let edge = &conns[gap];
                                let mut blockers = std::mem::take(&mut hints[gap]);
                                for i in escape_blockers(
                                    &grid,
                                    edge,
                                    &routes[edge.net],
                                    via_spec,
                                    &conns,
                                ) {
                                    if !blockers.contains(&i) {
                                        blockers.push(i);
                                    }
                                }
                                if blockers.len() < 2 {
                                    continue;
                                }
                                let (a, b) = (blockers[0], blockers[1]);
                                if [a, b].into_iter().any(|i| {
                                    protected(i) || !independent_blocker(i, &conns, &routed)
                                }) {
                                    continue;
                                }
                                pairs.push_back((gap, [a, b]));
                                pairs.push_back((gap, [b, a]));
                                if pairs.len() >= 2 * MAX_PAIR_GAPS {
                                    break;
                                }
                            }
                            if !pairs.is_empty() {
                                let violations = rrr_find_violations(
                                    &routed,
                                    &conns,
                                    routes,
                                    &pad_obstacles,
                                    layer_count,
                                    via_spec,
                                    rules,
                                );
                                if dirty {
                                    checkpoint(&routed, &violations);
                                    dirty = false;
                                }
                                pair_baseline = Some(snapshot(&routed, &violations));
                            }

                            // Only members of a scheduled swap can change. Rasterize
                            // all other tracks once, retaining overlapping keepouts.
                            if !pairs.is_empty() {
                                for &(gap, [a, b]) in &pairs {
                                    variable.extend([gap, a, b]);
                                }
                                grid.via_blocked
                                    .clone_from(fixed_via_mask.as_ref().unwrap());
                                for (i, rc) in routed.iter().enumerate() {
                                    if !variable.contains(&i) {
                                        if let Some(rc) = rc {
                                            reserve_via_sites(&mut grid, rc);
                                        }
                                    }
                                }
                                stable_mask = Some(grid.via_blocked.clone());
                            }
                            stage = Stage::RetryPairs;
                        }
                        Stage::RetryPairs => {
                            let Some((gap, blockers)) = pairs.pop_front() else {
                                pair_baseline = None;
                                stable_mask = None;
                                // Rebuild the via exclusions even if the last swap
                                // failed, before adding any more copper.
                                let (pending, _) = prioritize(&routed);
                                if !pending.is_empty() {
                                    if dirty {
                                        let hits = rrr_find_violations(
                                            &routed,
                                            &conns,
                                            routes,
                                            &pad_obstacles,
                                            layer_count,
                                            via_spec,
                                            rules,
                                        );
                                        checkpoint(&routed, &hits);
                                        dirty = false;
                                    }
                                    grid.via_blocked
                                        .clone_from(fixed_via_mask.as_ref().unwrap());
                                    for rc in routed.iter().flatten() {
                                        reserve_via_sites(&mut grid, rc);
                                    }
                                    queue.extend(
                                        pending.into_iter().map(|i| (i, Some(Probe::Fanout))),
                                    );
                                }
                                queue.extend(order.iter().map(|&i| (i, None)));
                                stage = Stage::Negotiated;
                                continue;
                            };
                            if routed[gap].is_some()
                                || !blockers
                                    .iter()
                                    .all(|&i| independent_blocker(i, &conns, &routed))
                            {
                                continue;
                            }

                            // Do not let the old copper of either blocker
                            // prevent a via on the newly released path.
                            let swap = LocalSwap::start(gap, &blockers, &mut routed, &mut grid);
                            grid.via_blocked.clone_from(stable_mask.as_ref().unwrap());
                            for &i in &variable {
                                if let Some(rc) = &routed[i] {
                                    reserve_via_sites(&mut grid, rc);
                                }
                            }
                            queue.extend(swap.members().map(|i| (i, Some(Probe::Refine))));
                            trial = Some(swap);
                        }
                        Stage::Negotiated => break,
                    }
                }
                let Some((c, probe)) = queue.pop_front() else {
                    break;
                };
                let probe_limit = probe.map(Probe::limit);
                let quick = probe.is_some();
                let multi = trial.as_ref().is_some_and(|s| s.originals.len() == 2);
                let fanout = probe == Some(Probe::Fanout);
                let verify = trial.is_none() && (fanout || probe == Some(Probe::Refine));
                let reserve_now = multi || (quick && trial.is_none() && !verify);
                if !quick {
                    if let Some(mask) = fixed_via_mask.take() {
                        grid.via_blocked = mask;
                    }
                }
                steps += 1;
                if routed[c].is_some() || failed[c] {
                    continue;
                }
                if verify {
                    refinement = Some(c);
                }
                // Report progress every step (cheap write; the web editor polls it).
                // Periodically ship the copper committed so far so the web editor
                // can render the wiring progressively as it is being built.
                let routed_count = routed.iter().filter(|r| r.is_some()).count();
                let mut live_partial: Option<(Vec<BoardTrace>, Vec<BoardVia>)> = None;
                if report_partial && trial.is_none()
                    && routed_count > 0
                    && routed_count != last_partial_routed
                    && (last_partial_routed == 0
                        || last_partial_emit.elapsed()
                            >= std::time::Duration::from_millis(150))
                {
                    let partial =
                        assemble_candidate(&routed, &conns, routes, nets_routed, via_spec);
                    live_partial = Some((partial.traces, partial.vias));
                    last_partial_routed = routed_count;
                    last_partial_emit = super::clock::Instant::now();
                }
                if report_partial && trial.is_none() {
                    progress.report(|p| {
                        p.step = steps;
                        p.routed = routed_count;
                        p.current_net = routes[conns[c].net].name.clone();
                        p.elapsed_ms = rrr_start.elapsed().as_millis() as u64;
                        if let Some((traces, vias)) = &live_partial {
                            p.partial_traces = traces.clone();
                            p.partial_vias = vias.clone();
                        }
                    });
                }
                let conn = &conns[c];
                let route = &routes[conn.net];
                // Check the actual path out of the pad against live copper.
                // Ownership of the escape cell alone is not sufficient, and
                // assembling the entire merged board here is quadratic.
                let live_clear = |routed: &[Option<RoutedConn>],
                                  layer: &str,
                                  width: f64,
                                  a: (f64, f64),
                                  b: (f64, f64)| {
                    if !multi && !fanout {
                        return true;
                    }
                    routed.iter().enumerate().all(|(i, slot)| {
                        let Some(other) = slot else {
                            return true;
                        };
                        if conns[i].net == conn.net {
                            return true;
                        }
                        let gap = (width + other.width) / 2. + rules.min_clearance - 1e-6;
                        other.segments.iter().all(|(pts, l)| {
                            l != layer
                                || pts.windows(2).all(|w| {
                                    w[0].0.min(w[1].0) > a.0.max(b.0) + gap
                                        || w[0].0.max(w[1].0) < a.0.min(b.0) - gap
                                        || w[0].1.min(w[1].1) > a.1.max(b.1) + gap
                                        || w[0].1.max(w[1].1) < a.1.min(b.1) - gap
                                        || segment_segment_distance(a, b, w[0], w[1]) >= gap
                                })
                        }) && other.vias.iter().all(|&(x, y)| {
                            let diameter = if other
                                .via_in_pad
                                .iter()
                                .any(|&(px, py)| (px - x).hypot(py - y) < 0.01)
                            {
                                via_spec.pad_diameter
                            } else {
                                via_spec.diameter
                            };
                            point_segment_distance(x, y, a.0, a.1, b.0, b.1)
                                >= (diameter + width) / 2. + rules.min_via_track_clearance - 1e-6
                        })
                    })
                };
                let anchor_a = &route.anchors[conn.a];
                let anchor_b = &route.anchors[conn.b];
                if !pads_already_connected(conn.net, conn.a, conn.b, &conns, routes, &routed) {
                    let mut linked = false;
                    for layer_try in 0..layer_names.len() {
                        if let Some((points, layer_name)) =
                            local_pad_link(anchor_a, anchor_b, layer_names.len(), layer_try)
                        {
                            let layer = layer_index(&layer_name, layer_names.len());
                            let cells = points
                                .windows(2)
                                .flat_map(|pair| {
                                    grid.seg_cells(pair[0].0, pair[0].1, pair[1].0, pair[1].1)
                                })
                                .collect::<Vec<_>>();
                            let crosses_foreign = cells.iter().any(|&(cc, rr)| {
                                let owner = grid.owner(layer, cc, rr);
                                owner >= 0 && conn_net[owner as usize] != conn.net as i32
                            });
                            let clear_obstacles = points.windows(2).all(|pair| {
                                live_clear(&routed, &layer_name, conn.width, pair[0], pair[1])
                                    && stub_obstacles.clear(
                                        layer,
                                        &layer_name,
                                        &route.name,
                                        conn.width,
                                        pair[0],
                                        pair[1],
                                    )
                            });
                            if !crosses_foreign && clear_obstacles {
                                let hr =
                                    (((conn.width / 2.0 + 3.0) / grid.cell).ceil() as i64).max(2);
                                let wirelength = points
                                    .windows(2)
                                    .map(|pair| {
                                        (pair[0].0 - pair[1].0).hypot(pair[0].1 - pair[1].1)
                                    })
                                    .sum();
                                let mut owned = Vec::new();
                                for (cc, rr) in cells {
                                    grid.mark(layer, cc, rr, hr, c as i32, &mut owned);
                                }
                                routed[c] = Some(RoutedConn {
                                    a: conn.a,
                                    b: conn.b,
                                    segments: vec![(points, layer_name.to_string())],
                                    vias: Vec::new(),
                                    via_in_pad: Vec::new(),
                                    width: conn.width,
                                    owned,
                                    wirelength,
                                    deps: Vec::new(),
                                });
                                linked = true;
                                break;
                            }
                        }
                    }
                    if linked {
                        dirty |= trial.is_none();
                        if reserve_now {
                            reserve_via_sites(&mut grid, routed[c].as_ref().unwrap());
                        }
                        continue;
                    }
                }
                // Fixed vias are already in the grid and pad-via keepouts.
                // These vias belong to connections that rip-up can still change.
                let via_keepout: Vec<(f64, f64, f64)> = routed
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != c)
                    .filter_map(|(_, slot)| slot.as_ref())
                    .flat_map(|rc| {
                        rc.vias.iter().map(|&(x, y)| {
                            let diameter = if rc
                                .via_in_pad
                                .iter()
                                .any(|&(px, py)| (px - x).hypot(py - y) < 0.01)
                            {
                                via_spec.pad_diameter
                            } else {
                                via_spec.diameter
                            };
                            (x, y, diameter)
                        })
                    })
                    .collect();
                // Try the MST edge first, then the alternative re-connecting edges.
                // Candidates whose pads are already joined by committed copper of
                // this net are redundant and rejected — otherwise a 3+-pad net can
                // end up with two identical edges while a third pad is silently
                // orphaned (still reported as 0 unrouted). If every candidate is
                // redundant the connection is already satisfied by other copper.
                let candidate_pairs: Vec<_> = candidate_edges(conn, probe)
                    .filter(|&(a, b)| {
                        !pads_already_connected(conn.net, a, b, &conns, routes, &routed)
                    })
                    .collect();
                if candidate_pairs.is_empty() {
                    // A partial list of alternatives cannot prove connectivity.
                    if trial.is_some() || matches!(probe, Some(Probe::Bridge { .. })) {
                        continue;
                    }
                    // Every pad pair is already joined through other committed
                    // copper: this connection needs no new track.
                    routed[c] = Some(RoutedConn {
                        a: conn.a,
                        b: conn.b,
                        segments: Vec::new(),
                        vias: Vec::new(),
                        via_in_pad: Vec::new(),
                        width: conn.width,
                        owned: Vec::new(),
                        wirelength: 0.0,
                        deps: Vec::new(),
                    });
                    continue;
                }
                // Length-specified routing: when this net has a target length,
                // distribute it across its connections proportionally to their
                // direct pad-to-pad distance, so each connection routes at least
                // its share (or the shortest path if the board is too cramped).
                let min_length = length_targets.and_then(|targets| {
                    targets.get(&route.name).map(|&target| {
                        let direct = (route.anchors[conn.a].x - route.anchors[conn.b].x)
                            .hypot(route.anchors[conn.a].y - route.anchors[conn.b].y);
                        direct * target / net_direct_total[conn.net]
                    })
                });
                let mut uf = net_pad_uf(conn.net, &conns, routes, &routed);
                let mut copper_cache: HashMap<(usize, u64), SteinerTapMap> = HashMap::new();
                let mut tested_copper_bridges: BTreeSet<(usize, usize, u64)> = BTreeSet::new();
                let mut selected: Option<SelectedRoute> = None;
                for (a, b) in candidate_pairs {
                    if progress.is_cancelled() {
                        break;
                    }
                    let width = legal_connection_width(route, a, b, minimum_width);
                    let clear = |anchor: &RouteAnchor, end, layer: usize| {
                        let mut points = pad_attach(
                            (anchor.x, anchor.y),
                            (anchor.pw / 2.0, anchor.ph / 2.0),
                            end,
                        );
                        points.push(end);
                        points.windows(2).all(|w| {
                            live_clear(&routed, &layer_names[layer], width, w[0], w[1])
                                && stub_obstacles.clear(
                                    layer,
                                    &layer_names[layer],
                                    &route.name,
                                    width,
                                    w[0],
                                    w[1],
                                )
                        })
                    };
                    // Test each pad escape independently. A Cartesian product
                    // repeats the same exact geometry checks for both pads.
                    let prepared = if fanout {
                        let exits = |anchor: &RouteAnchor| {
                            let mut states = vec![];
                            let layers = pad_layer_indexes(anchor.layer, layer_count);
                            for (x, y) in pad_escape_cells(&grid, anchor, via_spec)
                                .into_iter()
                                .chain(alternate_exits(&grid, anchor))
                            {
                                for &l in &layers {
                                    let owner = grid.owner(l, x, y);
                                    if grid.is_hard(l, x, y)
                                        || (owner >= 0
                                            && conn_net[owner as usize] != conn.net as i32)
                                        || states.contains(&(x, y, l))
                                    {
                                        continue;
                                    }
                                    let end = grid.center(x, y);
                                    // Match the crossing check on the attachment in connection_search.
                                    if grid.seg_cells(anchor.x, anchor.y, end.0, end.1).iter().any(
                                        |&(cx, cy)| {
                                            let owner = grid.owner(l, cx, cy);
                                            owner >= 0
                                                && conn_net[owner as usize] != conn.net as i32
                                        },
                                    ) {
                                        continue;
                                    }
                                    if clear(anchor, end, l) {
                                        states.push((x, y, l));
                                    }
                                }
                            }
                            states
                        };
                        let starts = exits(&route.anchors[a]);
                        if starts.is_empty() {
                            continue;
                        }
                        let goals = exits(&route.anchors[b]);
                        if goals.is_empty() {
                            continue;
                        }
                        Some((starts, goals))
                    } else {
                        None
                    };
                    let path_is_clear = |attempt: &RouteAttempt, path: &CellPath| {
                        if !attempt.via_in_pad.iter().all(|&(x, y)| {
                            stub_obstacles.via_clear(&route.name, x, y, via_spec.pad_diameter)
                                && pad_via_keepouts.iter().all(|&(vx, vy, spacing)| {
                                    (x - vx).hypot(y - vy) >= spacing - 1e-6
                                })
                        }) {
                            return false;
                        }
                        let (aex, aey) = grid.center(attempt.a_cell.0, attempt.a_cell.1);
                        let (bex, bey) = grid.center(attempt.b_cell.0, attempt.b_cell.1);
                        let sl = path.first().map(|p| p.2).unwrap_or(0);
                        let el = path.last().map(|p| p.2).unwrap_or(0);
                        if let Some(outline) = stub_obstacles.outline {
                            // Pad-axis snapping can move emitted copper off the cell centreline.
                            let source = &route.anchors[a];
                            let dest = &route.anchors[b];
                            let (segments, _, _, _) = rrr_path_geometry(
                                &grid,
                                path,
                                (source.x, source.y),
                                (source.pw / 2., source.ph / 2.),
                                (dest.x, dest.y),
                                (dest.pw / 2., dest.ph / 2.),
                                &conn_net,
                                conn.net as i32,
                            );
                            if !segments.iter().all(|(points, _)| {
                                points.windows(2).all(|leg| {
                                    track_inside_outline(
                                        leg[0],
                                        leg[1],
                                        outline,
                                        rules.min_edge_clearance + width / 2.0,
                                    )
                                })
                            }) {
                                return false;
                            }
                        }
                        clear(&route.anchors[a], (aex, aey), sl)
                            && clear(&route.anchors[b], (bex, bey), el)
                    };
                    let pref_layer = preferred_connection_layer(
                        c,
                        layer_count,
                        &route.name,
                        &route.anchors[a],
                        &route.anchors[b],
                        &fixed_vias,
                    );
                    // Only force an inner/alternate layer on multi-layer boards when both
                    // endpoints already reach that layer (through-hole pads / retained fanout
                    // vias). Forcing SMD pads onto another layer adds two gratuitous vias and
                    // prevents same-net branches from sharing a surface trunk.
                    let pads_reach_pref_without_via =
                        pad_layer_indexes(route.anchors[a].layer, layer_count)
                            .contains(&pref_layer)
                            && pad_layer_indexes(route.anchors[b].layer, layer_count)
                                .contains(&pref_layer);
                    let initial_force_layer = if quick {
                        None
                    } else if (layer_count > 2 && pads_reach_pref_without_via)
                        || (cfg!(test)
                            && std::env::var("AIR_EDA_EXPERIMENT_PREFERRED_LAYER").is_ok())
                    {
                        Some(pref_layer)
                    } else {
                        None
                    };
                    let pad_candidate = if probe == Some(Probe::Tap) {
                        None
                    } else {
                        connection_search(
                            &grid,
                            &route.anchors[a],
                            &route.anchors[b],
                            conn.net as i32,
                            &conn_net,
                            &via_keepout,
                            min_length,
                            c,
                            initial_force_layer,
                            via_spec,
                            &path_is_clear,
                            probe_limit,
                            fanout || probe == Some(Probe::Refine),
                            prepared,
                        )
                        // Fall back to unrestricted routing if force_layer fails.
                        .or_else(|| {
                            initial_force_layer?;
                            best_connection_attempt(
                                &grid,
                                &route.anchors[a],
                                &route.anchors[b],
                                conn.net as i32,
                                &conn_net,
                                &via_keepout,
                                min_length,
                                c,
                                None,
                                via_spec,
                                &path_is_clear,
                            )
                        })
                    };
                    if let Some((crossings, diversity, wire_cost, attempt, path)) = pad_candidate {
                        let rank = (crossings, diversity, wire_cost);
                        if selected.as_ref().is_none_or(|best| rank < best.rank) {
                            selected = Some(SelectedRoute {
                                rank,
                                a,
                                b,
                                end_a: PathEndpoint::Pad {
                                    xy: (route.anchors[a].x, route.anchors[a].y),
                                    half: (route.anchors[a].pw / 2.0, route.anchors[a].ph / 2.0),
                                },
                                end_b: PathEndpoint::Pad {
                                    xy: (route.anchors[b].x, route.anchors[b].y),
                                    half: (route.anchors[b].pw / 2.0, route.anchors[b].ph / 2.0),
                                },
                                via_in_pad: attempt.via_in_pad,
                                path,
                            });
                        }
                    }

                    // Steiner T-junction / trunk-sharing search: when either side of (a, b)
                    // already has committed copper of this net, allow tapping directly into
                    // the closest copper cell rather than running a parallel track all the
                    // way back to a pad.
                    let try_tap = match probe {
                        None | Some(Probe::Tap) => true,
                        Some(Probe::Forward) => selected.as_ref().is_some_and(|best| {
                            best.path.windows(2).any(|w| w[0].2 != w[1].2)
                        }),
                        _ => false,
                    };
                    if try_tap && min_length.is_none() && !progress.is_cancelled() {
                        let root_a = uf.find(a);
                        let root_b = uf.find(b);
                        let w_bits = width.to_bits();
                        copper_cache.entry((root_a, w_bits)).or_insert_with(|| {
                            collect_component_copper(
                                conn.net,
                                root_a,
                                c,
                                width,
                                &mut uf,
                                &conns,
                                &routed,
                                &grid,
                                &layer_names,
                                &route.name,
                                &stub_obstacles,
                            )
                        });
                        copper_cache.entry((root_b, w_bits)).or_insert_with(|| {
                            collect_component_copper(
                                conn.net,
                                root_b,
                                c,
                                width,
                                &mut uf,
                                &conns,
                                &routed,
                                &grid,
                                &layer_names,
                                &route.name,
                                &stub_obstacles,
                            )
                        });
                        let comp_a_copper = &copper_cache[&(root_a, w_bits)];
                        let comp_b_copper = &copper_cache[&(root_b, w_bits)];
                        let both_have_copper =
                            !comp_a_copper.is_empty() && !comp_b_copper.is_empty();
                        let bridge_key = (root_a.min(root_b), root_a.max(root_b), w_bits);
                        let should_try_steiner = (!comp_a_copper.is_empty()
                            || !comp_b_copper.is_empty())
                            && (!both_have_copper || tested_copper_bridges.insert(bridge_key));
                        if should_try_steiner {
                            let steiner_clear =
                                |end_a: PathEndpoint,
                                 end_b: PathEndpoint,
                                 via_in_pad: &[(f64, f64)],
                                 path: &CellPath| {
                                    if !via_in_pad.iter().all(|&(x, y)| {
                                        stub_obstacles.via_clear(
                                            &route.name,
                                            x,
                                            y,
                                            via_spec.pad_diameter,
                                        ) && pad_via_keepouts.iter().all(|&(vx, vy, spacing)| {
                                            (x - vx).hypot(y - vy) >= spacing - 1e-6
                                        })
                                    }) {
                                        return false;
                                    }
                                    let (segments, _, _, _) = rrr_path_geometry_endpoints(
                                        &grid,
                                        path,
                                        end_a,
                                        end_b,
                                        &conn_net,
                                        conn.net as i32,
                                    );
                                    for (seg_idx, (points, layer_name)) in
                                        segments.iter().enumerate()
                                    {
                                        let l = layer_index(layer_name, layer_names.len());
                                        let leg_count = points.len().saturating_sub(1);
                                        for (leg_idx, leg) in points.windows(2).enumerate() {
                                            if let Some(outline) = stub_obstacles.outline {
                                                if !track_inside_outline(
                                                    leg[0],
                                                    leg[1],
                                                    outline,
                                                    rules.min_edge_clearance + width / 2.0,
                                                ) {
                                                    return false;
                                                }
                                            }
                                            // Verify endpoint attach/T-junction legs against
                                            // exact sub-cell obstacles.
                                            let is_endpoint_leg = (seg_idx == 0 && leg_idx <= 1)
                                                || (seg_idx + 1 == segments.len()
                                                    && leg_idx + 2 >= leg_count);
                                            if is_endpoint_leg
                                                && !stub_obstacles.clear(
                                                    l,
                                                    layer_name,
                                                    &route.name,
                                                    width,
                                                    leg[0],
                                                    leg[1],
                                                )
                                            {
                                                return false;
                                            }
                                        }
                                    }
                                    true
                                };
                            if let Some(cand) = steiner_search(
                                &grid,
                                &route.anchors[a],
                                &route.anchors[b],
                                comp_a_copper,
                                comp_b_copper,
                                conn.net as i32,
                                &conn_net,
                                &via_keepout,
                                via_spec,
                                &steiner_clear,
                                probe_limit,
                            ) {
                                if selected.as_ref().is_none_or(|best| cand.rank < best.rank) {
                                    selected = Some(SelectedRoute {
                                        rank: cand.rank,
                                        a,
                                        b,
                                        end_a: cand.end_a,
                                        end_b: cand.end_b,
                                        via_in_pad: cand.via_in_pad,
                                        path: cand.path,
                                    });
                                }
                            }
                        }
                    }
                    // Once the primary MST edge (or Steiner copper bridge) finds a clean
                    // 0-crossing, 0-via-in-pad route with either 0 vias or a Steiner tap,
                    // skip testing further (longer) alternative pad pairs.
                    if let Some(ref best) = selected {
                        let used_steiner = matches!(best.end_a, PathEndpoint::Copper(_))
                            || matches!(best.end_b, PathEndpoint::Copper(_));
                        let path_vias = best
                            .path
                            .windows(2)
                            .filter(|pair| pair[0].2 != pair[1].2)
                            .count();
                        if best.rank.0 == 0 && best.rank.1 == 0 && (used_steiner || path_vias == 0)
                        {
                            break;
                        }
                    }
                }
                let Some(SelectedRoute {
                    a: selected_a,
                    b: selected_b,
                    end_a,
                    end_b,
                    via_in_pad,
                    path,
                    ..
                }) = selected
                else {
                    if quick {
                        // Defer, never mark a bounded miss as unroutable.
                        continue;
                    }
                    failed[c] = true;
                    info!(
                        "rrr: FAIL no-path net={} {} -> {}",
                        route.name,
                        routes[conn.net].anchors[conn.a].label,
                        routes[conn.net].anchors[conn.b].label,
                    );
                    continue;
                };
                let selected_width =
                    legal_connection_width(route, selected_a, selected_b, minimum_width);
                let (segments, mut vias, mut crossed, wire) = rrr_path_geometry_endpoints(
                    &grid,
                    &path,
                    end_a,
                    end_b,
                    &conn_net,
                    conn.net as i32,
                );
                vias.extend(via_in_pad.iter().copied());

                for &(vx, vy) in &via_in_pad {
                    let (vc, vr) = grid.cell_of(vx, vy);
                    for layer in 0..layer_count {
                        let owner = grid.owner(layer, vc, vr);
                        if owner >= 0 && conn_net[owner as usize] != conn.net as i32 {
                            crossed.insert(owner as usize);
                        }
                    }
                }

                // The endpoint→grid stubs are not part of the A* path, but they occupy
                // copper too — check them for crossings and reserve them on commit so
                // they can't short against neighbouring nets.
                let first_cell = path.first().copied().unwrap_or((0, 0, 0));
                let last_cell = path.last().copied().unwrap_or((0, 0, 0));
                let sl = first_cell.2;
                let el = last_cell.2;
                let (aex, aey) = grid.center(first_cell.0, first_cell.1);
                let (bex, bey) = grid.center(last_cell.0, last_cell.1);
                let start_pt = match end_a {
                    PathEndpoint::Pad { xy, .. } => xy,
                    PathEndpoint::Copper(tap) => tap.point,
                };
                let end_pt = match end_b {
                    PathEndpoint::Pad { xy, .. } => xy,
                    PathEndpoint::Copper(tap) => tap.point,
                };
                let stub_cells: Vec<(usize, usize, usize)> = grid
                    .seg_cells(start_pt.0, start_pt.1, aex, aey)
                    .into_iter()
                    .map(|(c, r)| (c, r, sl))
                    .chain(
                        grid.seg_cells(bex, bey, end_pt.0, end_pt.1)
                            .into_iter()
                            .map(|(c, r)| (c, r, el)),
                    )
                    .collect();
                for &(cc, rr, ll) in &stub_cells {
                    let o = grid.owner(ll, cc, rr);
                    if o >= 0 && conn_net[o as usize] != conn.net as i32 {
                        crossed.insert(o as usize);
                    }
                }

                if crossed.is_empty() {
                    // Commit: claim cells (centreline + stubs + clearance halo) so other
                    // nets keep real spacing. Halo sized for trace width + clearance;
                    // repair rounds widen it (halo_bonus). Vias get an extra ring for
                    // their annular copper.
                    let hr = (((selected_width / 2.0 + 3.0) / grid.cell).ceil() as i64).max(2)
                        + halo_bonus;
                    let hr_via = via_halo(hr, selected_width);
                    let mut owned: Vec<(u8, usize)> = Vec::new();
                    for &(cc, rr, ll) in &path {
                        grid.mark(ll, cc, rr, hr, c as i32, &mut owned);
                    }
                    for &(cc, rr, ll) in &stub_cells {
                        grid.mark(ll, cc, rr, hr, c as i32, &mut owned);
                    }
                    for &(vx, vy) in &vias {
                        let (vc, vr) = grid.cell_of(vx, vy);
                        for layer in 0..layer_count {
                            grid.mark(layer, vc, vr, hr_via, c as i32, &mut owned);
                        }
                    }
                    let mut deps = Vec::new();
                    if let PathEndpoint::Copper(tap) = end_a {
                        deps.push(tap.dep_conn);
                    }
                    if let PathEndpoint::Copper(tap) = end_b {
                        if !deps.contains(&tap.dep_conn) {
                            deps.push(tap.dep_conn);
                        }
                    }
                    dirty |= trial.is_none();
                    routed[c] = Some(RoutedConn {
                        a: selected_a,
                        b: selected_b,
                        segments,
                        vias,
                        via_in_pad,
                        width: selected_width,
                        owned,
                        wirelength: wire,
                        deps,
                    });
                    if reserve_now {
                        reserve_via_sites(&mut grid, routed[c].as_ref().unwrap());
                    }
                } else if quick {
                    if probe == Some(Probe::Refine) && trial.is_none() && crossed.len() <= 2 {
                        hints[c] = crossed.into_iter().collect();
                    }
                    continue;
                } else if ripups[c] >= RRR_MAX_RIPUP {
                    // Out of rip-up budget for this connection: leave it unrouted,
                    // but mark the region it kept crossing so repair rounds and any
                    // later re-route take a different (possibly layer-hopping) path.
                    failed[c] = true;
                    for &(cc, rr, ll) in path.iter().chain(stub_cells.iter()) {
                        grid.bump_hist(ll, cc, rr, 2, 3);
                    }
                    info!(
                        "rrr: FAIL ripup-exhausted net={} {} -> {} crossed={} vias={}",
                        route.name,
                        routes[conn.net].anchors[conn.a].label,
                        routes[conn.net].anchors[conn.b].label,
                        crossed.len(),
                        vias.len(),
                    );
                } else {
                    // Negotiated-congestion history: every cell this attempt had to
                    // cross (or its pad→escape stubs) accumulates a penalty, so the
                    // next attempt detours around the congested channel instead of
                    // re-crossing it forever.
                    for &(cc, rr, ll) in path.iter().chain(stub_cells.iter()) {
                        grid.bump_hist(ll, cc, rr, 1, 1);
                    }
                    // Rip up the blockers (and any Steiner branches tapping them),
                    // re-queue them, and retry this connection.
                    if dirty {
                        let violations = rrr_find_violations(
                            &routed, &conns, routes, &pad_obstacles, layer_count, via_spec, rules,
                        );
                        checkpoint(&routed, &violations);
                        dirty = false;
                    }
                    for b in rip_up_cascade(crossed, &mut routed, &mut grid, false) {
                        queue.push_back((b, None));
                    }
                    ripups[c] += 1;
                    queue.push_front((c, None));
                }
            }

            // Geometric verification & repair: find committed copper that is closer
            // than the clearance to another net or a foreign pad (sub-cell issues
            // the grid missed — via rings, tight parallels, stubs clipping a pad).
            // Rip those connections up, widen the halo / grow the pad keep-out, and
            // re-route them. Stops when clean or the repair budget is exhausted.
            if repair_round == RRR_MAX_REPAIR
                || steps >= budget
                || is_timed_out()
                || progress.is_cancelled()
            {
                break;
            }
            let violations = rrr_find_violations(
                &routed,
                &conns,
                routes,
                &pad_obstacles,
                layer_names.len(),
                via_spec,
                &project.design_rules,
            );
            if violations.is_empty() {
                break;
            }
            info!(
                "rrr: repair_round={} steps={} violations={} elapsed={:.2}s",
                repair_round,
                steps,
                violations.len(),
                rrr_start.elapsed().as_secs_f64(),
            );
            if dirty {
                checkpoint(&routed, &violations);
                dirty = false;
            }
            halo_bonus += 1;
            let mut victims: BTreeSet<usize> = BTreeSet::new();
            for v in violations {
                match v {
                    Violation::ConnConn(x, y) => {
                        victims.insert(x);
                        victims.insert(y);
                    }
                    Violation::ConnPad {
                        victim,
                        cx,
                        cy,
                        hw,
                        hh,
                        layers,
                    } => {
                        victims.insert(victim);
                        for (l, on) in layers.iter().enumerate() {
                            if *on {
                                grid.block_hard_rect(
                                    l,
                                    cx,
                                    cy,
                                    hw + project.design_rules.min_clearance + 2.0,
                                    hh + project.design_rules.min_clearance + 2.0,
                                );
                            }
                        }
                    }
                }
            }
            for v in rip_up_cascade(victims, &mut routed, &mut grid, true) {
                failed[v] = false;
                ripups[v] = 0;
                queue.push_back((v, None));
            }
        }

        // Final guarantee: if any committed copper still violates clearance (e.g. a
        // fixed pad→escape stub that clips a neighbour pad and cannot be rerouted),
        // drop the offending connection so the output is short-free. It is reported
        // as unrouted rather than drawn as a short.
        for _ in 0..conns.len() + 1 {
            let violations = rrr_find_violations(
                &routed,
                &conns,
                routes,
                &pad_obstacles,
                layer_names.len(),
                via_spec,
                &project.design_rules,
            );
            if violations.is_empty() {
                break;
            }
            let victims = clearance_victims(&violations, conns.len(), |c| {
                routes[conns[c].net].anchors.len() == 2
            });
            let dropped = rip_up_cascade(victims, &mut routed, &mut grid, false);
            if dropped.is_empty() {
                break;
            }
            for c in dropped {
                let conn = &conns[c];
                info!(
                    "rrr: FAIL dropped-final-guard net={} {} -> {}",
                    routes[conn.net].name,
                    routes[conn.net].anchors[conn.a].label,
                    routes[conn.net].anchors[conn.b].label,
                );
            }
        }

        // Zero-history polish pass: negotiated-congestion history (`grid.hist`)
        // accumulates along channels that had temporary blockers during earlier
        // rip-up iterations, causing A* to weave in unnecessary sawtooths around
        // empty copper. Re-route complex non-branching segments once with `hist`
        // cleared, accepting any replacement that reduces via count, bends, or
        // wirelength with zero crossings and zero new DRC violations.
        if !progress.is_cancelled() && !is_timed_out() && routed.iter().any(Option::is_some) {
            // A locally shorter route can lose an incidental same-net contact.
            // Keep the verified pre-polish result for the final comparison.
            checkpoint(&routed, &[]);
            grid.clear_hist();
            let mut has_dependent = vec![false; conns.len()];
            for rc in routed.iter().flatten() {
                for &dep in &rc.deps {
                    if dep < has_dependent.len() {
                        has_dependent[dep] = true;
                    }
                }
            }
            for c in 0..conns.len() {
                if progress.is_cancelled() || is_timed_out() {
                    break;
                }
                if has_dependent[c] {
                    continue;
                }
                let Some(old_ref) = routed[c].as_ref() else {
                    continue;
                };
                if !old_ref.deps.is_empty() {
                    continue;
                }
                let conn = &conns[c];
                let route = &routes[conn.net];
                if length_targets.and_then(|t| t.get(&route.name)).is_some() {
                    continue;
                }
                let old_legs: usize = old_ref
                    .segments
                    .iter()
                    .map(|(pts, _)| pts.len().saturating_sub(1))
                    .sum();
                if old_legs <= 2 && old_ref.vias.is_empty() {
                    continue;
                }

                let old = routed[c].take().unwrap();
                grid.release(c as i32, &old.owned);

                let via_keepout: Vec<(f64, f64, f64)> = routed
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != c)
                    .filter_map(|(_, slot)| slot.as_ref())
                    .flat_map(|rc| {
                        rc.vias.iter().map(|&(x, y)| {
                            let diameter = if rc
                                .via_in_pad
                                .iter()
                                .any(|&(px, py)| (px - x).hypot(py - y) < 0.01)
                            {
                                via_spec.pad_diameter
                            } else {
                                via_spec.diameter
                            };
                            (x, y, diameter)
                        })
                    })
                    .collect();

                let a = old.a;
                let b = old.b;
                let width = old.width;
                let path_is_clear = |attempt: &RouteAttempt, path: &CellPath| {
                    if !attempt.via_in_pad.iter().all(|&(x, y)| {
                        stub_obstacles.via_clear(&route.name, x, y, via_spec.pad_diameter)
                            && pad_via_keepouts.iter().all(|&(vx, vy, spacing)| {
                                (x - vx).hypot(y - vy) >= spacing - 1e-6
                            })
                    }) {
                        return false;
                    }
                    let (aex, aey) = grid.center(attempt.a_cell.0, attempt.a_cell.1);
                    let (bex, bey) = grid.center(attempt.b_cell.0, attempt.b_cell.1);
                    let sl = path.first().map(|p| p.2).unwrap_or(0);
                    let el = path.last().map(|p| p.2).unwrap_or(0);
                    if let Some(outline) = stub_obstacles.outline {
                        let source = &route.anchors[a];
                        let dest = &route.anchors[b];
                        let (segments, _, _, _) = rrr_path_geometry(
                            &grid,
                            path,
                            (source.x, source.y),
                            (source.pw / 2., source.ph / 2.),
                            (dest.x, dest.y),
                            (dest.pw / 2., dest.ph / 2.),
                            &conn_net,
                            conn.net as i32,
                        );
                        if !segments.iter().all(|(points, _)| {
                            points.windows(2).all(|leg| {
                                track_inside_outline(
                                    leg[0],
                                    leg[1],
                                    outline,
                                    rules.min_edge_clearance + width / 2.0,
                                )
                            })
                        }) {
                            return false;
                        }
                    }
                    let clear = |anchor: &RouteAnchor, end, layer: usize| {
                        let mut points = pad_attach(
                            (anchor.x, anchor.y),
                            (anchor.pw / 2.0, anchor.ph / 2.0),
                            end,
                        );
                        points.push(end);
                        points.windows(2).all(|w| {
                            stub_obstacles.clear(
                                layer,
                                &layer_names[layer],
                                &route.name,
                                width,
                                w[0],
                                w[1],
                            )
                        })
                    };
                    clear(&route.anchors[a], (aex, aey), sl)
                        && clear(&route.anchors[b], (bex, bey), el)
                };

                let mut accepted_new = false;
                if let Some((0, _, _, attempt, path)) = best_connection_attempt(
                    &grid,
                    &route.anchors[a],
                    &route.anchors[b],
                    conn.net as i32,
                    &conn_net,
                    &via_keepout,
                    None,
                    c,
                    None,
                    via_spec,
                    &path_is_clear,
                ) {
                    let end_a = PathEndpoint::Pad {
                        xy: (route.anchors[a].x, route.anchors[a].y),
                        half: (route.anchors[a].pw / 2.0, route.anchors[a].ph / 2.0),
                    };
                    let end_b = PathEndpoint::Pad {
                        xy: (route.anchors[b].x, route.anchors[b].y),
                        half: (route.anchors[b].pw / 2.0, route.anchors[b].ph / 2.0),
                    };
                    let (segments, mut vias, mut crossed, wire) = rrr_path_geometry_endpoints(
                        &grid,
                        &path,
                        end_a,
                        end_b,
                        &conn_net,
                        conn.net as i32,
                    );
                    vias.extend(attempt.via_in_pad.iter().copied());
                    for &(vx, vy) in &attempt.via_in_pad {
                        let (vc, vr) = grid.cell_of(vx, vy);
                        for layer in 0..layer_count {
                            let owner = grid.owner(layer, vc, vr);
                            if owner >= 0 && conn_net[owner as usize] != conn.net as i32 {
                                crossed.insert(owner as usize);
                            }
                        }
                    }
                    let first_cell = path.first().copied().unwrap_or((0, 0, 0));
                    let last_cell = path.last().copied().unwrap_or((0, 0, 0));
                    let (aex, aey) = grid.center(first_cell.0, first_cell.1);
                    let (bex, bey) = grid.center(last_cell.0, last_cell.1);
                    let stub_cells: Vec<(usize, usize, usize)> = grid
                        .seg_cells(route.anchors[a].x, route.anchors[a].y, aex, aey)
                        .into_iter()
                        .map(|(cc, rr)| (cc, rr, first_cell.2))
                        .chain(
                            grid.seg_cells(bex, bey, route.anchors[b].x, route.anchors[b].y)
                                .into_iter()
                                .map(|(cc, rr)| (cc, rr, last_cell.2)),
                        )
                        .collect();
                    for &(cc, rr, ll) in &stub_cells {
                        let o = grid.owner(ll, cc, rr);
                        if o >= 0 && conn_net[o as usize] != conn.net as i32 {
                            crossed.insert(o as usize);
                        }
                    }

                    let new_legs: usize = segments
                        .iter()
                        .map(|(pts, _)| pts.len().saturating_sub(1))
                        .sum();
                    let improved = crossed.is_empty()
                        && vias.len() <= old.vias.len()
                        && (vias.len(), new_legs, (wire * 2.0).round() as i64)
                            < (old.vias.len(), old_legs, (old.wirelength * 2.0).round() as i64);

                    if improved {
                        let hr = (((width / 2.0 + 3.0) / grid.cell).ceil() as i64).max(2)
                            + halo_bonus;
                        let hr_via = via_halo(hr, width);
                        let mut new_owned: Vec<(u8, usize)> = Vec::new();
                        for &(cc, rr, ll) in &path {
                            grid.mark(ll, cc, rr, hr, c as i32, &mut new_owned);
                        }
                        for &(cc, rr, ll) in &stub_cells {
                            grid.mark(ll, cc, rr, hr, c as i32, &mut new_owned);
                        }
                        for &(vx, vy) in &vias {
                            let (vc, vr) = grid.cell_of(vx, vy);
                            for layer in 0..layer_count {
                                grid.mark(layer, vc, vr, hr_via, c as i32, &mut new_owned);
                            }
                        }
                        let verify_owned = new_owned.clone();
                        routed[c] = Some(RoutedConn {
                            a,
                            b,
                            segments,
                            vias,
                            via_in_pad: attempt.via_in_pad,
                            width,
                            owned: new_owned,
                            wirelength: wire,
                            deps: Vec::new(),
                        });
                        if rrr_find_violations(
                            &routed,
                            &conns,
                            routes,
                            &pad_obstacles,
                            layer_names.len(),
                            via_spec,
                            &project.design_rules,
                        )
                        .is_empty()
                        {
                            accepted_new = true;
                        } else {
                            routed[c] = None;
                            grid.release(c as i32, &verify_owned);
                        }
                    }
                }
                if !accepted_new {
                    grid.restore(c as i32, &old.owned);
                    routed[c] = Some(old);
                }
            }
        }

        // Assemble the candidate from committed connections (also used for the
        // live partial rendering shipped during routing).
        let mut candidate = assemble_candidate(&routed, &conns, routes, nets_routed, via_spec);
        if let Some((saved_rank, saved)) = best {
            let final_rank = rank(&candidate);
            if saved_rank < final_rank {
                info!("rrr: restored {:?} over {:?}", saved_rank, final_rank);
                candidate = saved;
            }
        }
        let routed_count = conns.len() - candidate.fallbacks;
        if report_partial {
            progress.report(|p| {
                p.routed = routed_count;
                p.step = steps;
                p.elapsed_ms = rrr_start.elapsed().as_millis() as u64;
                p.partial_traces = candidate.traces.clone();
                p.partial_vias = candidate.vias.clone();
            });
        }

        info!(
            "rrr: trial steps={} budget={} routed={} failed={} wire={:.0} vias={} elapsed={:.2}s",
            steps,
            budget,
            routed_count,
            routed.iter().filter(|r| r.is_none()).count(),
            candidate.wirelength,
            candidate.vias.len(),
            rrr_start.elapsed().as_secs_f64(),
        );
        candidate
    };

    let overall_start = super::clock::Instant::now();
    #[cfg(target_arch = "wasm32")]
    let total_time_limit = Some(std::time::Duration::from_secs(90));
    #[cfg(not(target_arch = "wasm32"))]
    let total_time_limit: Option<std::time::Duration> = None;
    #[cfg(target_arch = "wasm32")]
    let baseline_time_limit = Some(std::time::Duration::from_secs(if orderings.len() > 1 {
        60
    } else {
        90
    }));
    #[cfg(not(target_arch = "wasm32"))]
    let baseline_time_limit: Option<std::time::Duration> = None;

    if orderings.len() <= 1 {
        return route_with_order(&orderings[0], true, baseline_time_limit);
    }

    // ── Early convergence ──
    // Run the baseline (longest-first) trial alone first.  On a board that
    // the single-pass router can solve cleanly there is no point in burning
    // minutes on permutation trials that cannot improve on 0 shorts / 0
    // unrouted.
    let baseline_candidate = route_with_order(&orderings[0], true, baseline_time_limit);
    let baseline_cost = rank(&baseline_candidate);
    if baseline_cost.shorts == 0 && baseline_cost.open == 0 && baseline_candidate.fallbacks == 0 {
        return baseline_candidate;
    }

    // ── Optimiser ──
    // Use the same copper ordering within and across independent trials.
    let remaining = &orderings[1..];
    if remaining.is_empty()
        || progress.is_cancelled()
        || total_time_limit
            .is_some_and(|limit| overall_start.elapsed() + std::time::Duration::from_secs(5) >= limit)
    {
        return baseline_candidate;
    }
    let mut best = baseline_candidate;
    let mut best_cost = baseline_cost;

    // Collect each remaining trial's result and compare serially, which lets us
    // short-circuit when a later trial beats the running best but also keeps the
    // code simple (no shared mutable state across rayon tasks).
    #[cfg(target_arch = "wasm32")]
    let candidates: Vec<_> = {
        let mut out = Vec::with_capacity(remaining.len());
        for (i, order) in remaining.iter().enumerate() {
            if progress.is_cancelled() {
                break;
            }
            if let Some(limit) = total_time_limit {
                let elapsed = overall_start.elapsed();
                if elapsed + std::time::Duration::from_secs(4) >= limit {
                    break;
                }
                let trial_limit = limit.saturating_sub(elapsed);
                progress.report(|p| {
                    p.trial = i + 2; // trial 1 was baseline above
                    p.current_net = String::new();
                });
                let candidate = route_with_order(order, true, Some(trial_limit));
                let cost = rank(&candidate);
                out.push((candidate, cost));
            }
        }
        out
    };
    #[cfg(not(target_arch = "wasm32"))]
    let candidates: Vec<_> = remaining
        .par_iter()
        .enumerate()
        .map(|(i, order)| {
            progress.report(|p| {
                p.trial = i + 2; // trial 1 was baseline above
                p.current_net = String::new();
            });
            let candidate = route_with_order(order, i == 0, None);
            let cost = rank(&candidate);
            (candidate, cost)
        })
        .collect();

    for (candidate, cost) in candidates {
        if cost < best_cost {
            best = candidate;
            best_cost = cost;
        }
    }
    info!("rrr: optimizer kept best of {} trial(s)", orderings.len());
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_prefer_clean_then_connected_then_complete_then_simple() {
        let base = || CopperRank {
            shorts: 0,
            violations: 0,
            open: 2,
            incomplete_nets: 1,
            fallbacks: 3,
            vias: 4,
            segments: 8,
            length: 5000,
        };
        assert!(
            base()
                < CopperRank {
                    shorts: 1,
                    open: 0,
                    ..base()
                }
        );
        assert!(
            base()
                < CopperRank {
                    violations: 1,
                    open: 0,
                    ..base()
                }
        );
        assert!(
            base()
                < CopperRank {
                    open: 3,
                    fallbacks: 0,
                    vias: 0,
                    ..base()
                }
        );
        assert!(
            base()
                < CopperRank {
                    incomplete_nets: 2,
                    vias: 0,
                    ..base()
                }
        );
        assert!(
            base()
                < CopperRank {
                    vias: 5,
                    length: 1,
                    ..base()
                }
        );
    }

    #[test]
    fn checkpoint_does_not_emit_orphaned_taps_or_modify_live_routes() {
        let edge = |deps| {
            Some(RoutedConn {
                a: 0,
                b: 1,
                segments: vec![],
                vias: vec![],
                via_in_pad: vec![],
                width: 1.5,
                owned: vec![],
                wirelength: 0.,
                deps,
            })
        };
        let routed = [edge(vec![1]), edge(vec![3]), edge(vec![]), edge(vec![])];
        assert_eq!(
            excluded_branches(&routed, vec![3]),
            BTreeSet::from([0, 1, 3])
        );
        assert!(routed.iter().all(Option::is_some));
        assert!(excluded_branches(&routed, vec![]).is_empty());
    }

    #[test]
    fn refinement_conflicts_are_specific_to_the_added_edge() {
        let conflicts = [
            Violation::ConnConn(3, 1),
            Violation::ConnConn(2, 2),
            Violation::ConnPad {
                victim: 4,
                cx: 0.,
                cy: 0.,
                hw: 1.,
                hh: 1.,
                layers: vec![true, false],
            },
        ];
        let affected = |i| conflicts.iter().any(|v| v.involves(i));
        assert!(!affected(0));
        assert!((1..=4).all(affected));
        assert!(!affected(5));
    }

    #[test]
    fn final_guard_drops_one_shared_blocker_and_keeps_resolved_neighbors() {
        use Violation::ConnConn;
        let pairs = [
            ConnConn(0, 2),
            ConnConn(1, 2),
            ConnConn(2, 3),
            ConnConn(2, 3),
        ];
        assert_eq!(clearance_victims(&pairs, 4, |_| false), [2]);
        let forced = [ConnConn(0, 1), ConnConn(1, 1), ConnConn(1, 2)];
        assert_eq!(clearance_victims(&forced, 3, |_| false), [1]);
        assert_eq!(clearance_victims(&[ConnConn(0, 1)], 2, |i| i == 0), [1]);
    }

    #[test]
    fn bridge_probes_only_try_nearby_alternatives_and_keep_full_retry_intact() {
        let conn = Conn {
            net: 0,
            a: 0,
            b: 1,
            width: 1.5,
            alternatives: (2..10).map(|i| (0, i)).collect(),
        };
        let edges = |probe| candidate_edges(&conn, probe).collect::<Vec<_>>();
        assert_eq!(edges(Some(Probe::Forward)), [(0, 1)]);
        assert_eq!(edges(Some(Probe::Reverse)), [(1, 0)]);
        for (last_gap, count) in [(true, 5), (false, 2)] {
            let probe = Probe::Bridge { last_gap };
            assert_eq!(edges(Some(probe)), conn.alternatives[..count]);
            assert_eq!(probe.limit(), if last_gap { LONG_PROBE } else { SHORT_PROBE });
        }
        let all = edges(None);
        assert_eq!(all[0], (0, 1));
        assert_eq!(all[1..], conn.alternatives);
    }

    #[test]
    fn last_gap_priority_includes_partially_routed_fanout() {
        let order = [0, 1, 2, 3, 4];
        let (pending, gaps) = completion_order(
            &order,
            3,
            |i| [0, 0, 1, 1, 2][i],
            |i| i == 0,
            |i| [20., 50., 10., 30., 40.][i],
        );
        assert_eq!(pending, [4, 1, 2, 3]);
        assert_eq!(gaps, [1, 2, 1]);
    }

    #[test]
    fn retained_fanout_prefers_inner_without_reclassifying_foreign_or_smd_anchors() {
        let mut a = anchor(10.0, 20.0);
        let mut b = anchor(60.0, 80.0);
        a.layer = PadLayer::Both;
        b.layer = PadLayer::Both;
        let vias = [(&a, "SIG"), (&b, "SIG")]
            .into_iter()
            .enumerate()
            .map(|(i, (p, net))| BoardVia {
                id: format!("fanout-{i}"),
                x: p.x,
                y: p.y,
                diameter: 4.5,
                drill: 2.5,
                net_name: Some(net.into()),
                stack: None,
            })
            .collect::<Vec<_>>();
        assert_eq!(preferred_connection_layer(0, 4, "SIG", &a, &b, &vias), 1);
        assert_eq!(preferred_connection_layer(1, 4, "SIG", &a, &b, &vias), 2);
        assert_eq!(preferred_connection_layer(0, 2, "SIG", &a, &b, &vias), 0);
        assert_eq!(preferred_connection_layer(0, 4, "OTHER", &a, &b, &vias), 0);
        assert_eq!(
            preferred_connection_layer(0, 4, "SIG", &a, &b, &vias[..1]),
            0
        );
        a.layer = PadLayer::Front;
        assert_eq!(preferred_connection_layer(0, 4, "SIG", &a, &b, &vias), 0);
    }

    #[test]
    fn edge_routing_uses_project_clearance_and_each_copper_radius() {
        let outline = [[0., 0.], [40., 0.], [40., 40.], [0., 40.]];
        for (edge_clearance, track_fits) in [(2.031, true), (3.02, false)] {
            let obstacles = StubObstacles {
                pads: &[],
                nonplated_drills: &[],
                traces: &[],
                vias: &[],
                drill_gap: 0.,
                clearance: 0.,
                pad_track_smd: 0.,
                pad_track_pth: 0.,
                via_track_gap: 0.,
                via_pad_gap: 0.,
                outline: Some(&outline),
                edge_clearance,
            };
            assert_eq!(
                obstacles.clear(0, "front_copper", "SIG", 2., (3.5, 8.), (3.5, 18.)),
                track_fits
            );
            assert!(!obstacles.via_clear("SIG", 3.5, 8., 5.));
            assert!(obstacles.via_clear("SIG", edge_clearance + 2.5, 8., 5.));
            let mut project = Project::default();
            project.board.outline = Some(core_rs::BoardOutline::rectangle(
                0.,
                0.,
                40.,
                40.,
                Default::default(),
            ));
            project.design_rules.min_edge_clearance = edge_clearance;
            project.design_rules.min_track_width = 2.;
            let routes = [NetRoute {
                name: "SIG".into(),
                width: 2.,
                anchors: vec![anchor(3.5, 8.), anchor(3.5, 18.)],
            }];
            let grid = build_route_grid(
                &project,
                &HashMap::new(),
                &routes,
                None,
                "front_copper",
                0,
                2,
                &[],
            );
            assert_eq!(grid.is_blocked_at(3.5, 8.), !track_fits);
            let result = rip_up_retry_route(
                &project,
                &HashMap::new(),
                &routes,
                None,
                RetryOptions {
                    optimize: false,
                    max_trials: 1,
                    layer_count: 2,
                },
                None,
                &ProgressReporter::new(None, "edge".into()),
            );
            assert_eq!(!result.traces.is_empty(), track_fits);
        }
        // Both endpoints are inside, but the segment cuts across a concave notch.
        let notched = [
            [0., 0.],
            [40., 0.],
            [40., 40.],
            [21., 40.],
            [21., 16.],
            [19., 16.],
            [19., 40.],
            [0., 40.],
        ];
        assert!(!track_inside_outline((12., 20.), (28., 20.), &notched, 2.));
    }

    #[test]
    fn cross_layer_route_requires_room_for_the_via_annulus() {
        for (gap, fits) in [(2.0, true), (3.1, false)] {
            let mut project = Project::default();
            project.board.outline = Some(core_rs::BoardOutline::rectangle(
                0.,
                0.,
                12.,
                80.,
                Default::default(),
            ));
            project.design_rules.min_edge_clearance = gap;
            project.design_rules.min_via_diameter = 6.;
            project.design_rules.default_via_diameter = 6.;
            project.design_rules.min_track_width = 2.;
            let mut back = anchor(6., 65.);
            back.layer = PadLayer::Back;
            let routes = [NetRoute {
                name: "SIG".into(),
                width: 2.,
                anchors: vec![anchor(6., 15.), back],
            }];
            let result = rip_up_retry_route(
                &project,
                &HashMap::new(),
                &routes,
                None,
                RetryOptions {
                    optimize: false,
                    max_trials: 1,
                    layer_count: 2,
                },
                None,
                &ProgressReporter::new(None, "annulus".into()),
            );
            assert_eq!(!result.vias.is_empty(), fits);
            for via in result.vias {
                assert!(via.x.min(12. - via.x) - via.diameter / 2.0 >= gap - 1e-6);
            }
        }
    }

    #[test]
    fn rotated_custom_pad_edge_blocks_its_copper_and_leaves_the_notch_open() {
        // A diagonal primitive on a custom pad, as resolved by the KiCad importer.
        let pads = [PadObstacle {
            net: Some("OTHER".into()),
            layers: vec![true, false],
            land: Land::new(0., 0., 30., 2., "oval", 0., 45.),
        }];
        let obs = StubObstacles {
            pads: &pads,
            nonplated_drills: &[],
            drill_gap: 2.,
            traces: &[],
            vias: &[],
            outline: None,
            edge_clearance: 2.0,
            via_track_gap: 2.,
            clearance: 2.,
            pad_track_smd: 2.,
            pad_track_pth: 2.,
            via_pad_gap: 2.,
        };
        let mut grid = RouteGrid::new(-20., -20., 20., 20., 1.);
        block_land(&mut grid, pads[0].land, 3.);
        assert!(grid.is_blocked_at(9., 9.));
        assert!(!grid.is_blocked_at(9., -2.));
        assert!(!obs.clear(0, "front_copper", "SIG", 2., (9., 8.), (9., 10.)));
        assert!(obs.clear(0, "front_copper", "SIG", 2., (9., -3.), (9., -1.)));
        assert!(obs.clear(1, "back_copper", "SIG", 2., (9., 8.), (9., 10.)));
        assert!(!obs.via_clear("SIG", 9., 9., 4.));
        assert!(obs.via_clear("SIG", 9., -2., 4.));
    }

    #[test]
    fn mounting_hole_checks_trace_and_via_copper_radii() {
        let drills = [Land::new(0.0, 0.0, 21.0, 21.0, "oval", 0.0, 0.0)];
        let obstacles = StubObstacles {
            nonplated_drills: &drills,
            drill_gap: 2.5,
            pads: &[],
            traces: &[],
            vias: &[],
            outline: None,
            edge_clearance: 2.0,
            via_track_gap: 2.0,
            clearance: 2.0,
            pad_track_smd: 2.0,
            pad_track_pth: 2.0,
            via_pad_gap: 2.0,
        };
        // At the same centre distance a 0.15 mm stub fits but a 0.60 mm via does not.
        assert!(obstacles.clear(1, "back_copper", "SIG", 1.5, (-15.0, 14.0), (15.0, 14.0)));
        assert!(!obstacles.clear(0, "front_copper", "SIG", 1.5, (-15.0, 13.0), (15.0, 13.0)));
        assert!(!obstacles.via_clear("SIG", 0.0, 14.0, 6.0));
        assert!(obstacles.via_clear("SIG", 0.0, 16.0, 6.0));
    }

    #[test]
    fn circle_pad_stub_guard_accepts_only_clear_bga_dogbone() {
        let mut pads: Vec<_> = [(0.0, 0.0), (8.0, 0.0), (0.0, 8.0), (8.0, 8.0)]
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| PadObstacle {
                net: Some(if i == 0 { "SIG" } else { "OTHER" }.into()),
                land: Land::new(x, y, 2.6, 2.6, "circle", 0., 0.),
                layers: vec![true, false],
            })
            .collect();
        let check = |pads: &[PadObstacle], x, y| {
            StubObstacles {
                nonplated_drills: &[],
                drill_gap: 2.0,
                pads,
                traces: &[],
                vias: &[],
                outline: None,
                edge_clearance: 2.0,
                via_track_gap: 2.0,
                clearance: 2.0,
                pad_track_smd: 2.0,
                pad_track_pth: 2.0,
                via_pad_gap: 2.0,
            }
            .via_clear("SIG", x, y, 4.5)
        };
        assert!(check(&pads, 4.0, 4.0));
        assert!(!check(&pads, 4.5, 4.0));
        let obstacles = StubObstacles {
            nonplated_drills: &[],
            drill_gap: 2.0,
            pads: &pads,
            traces: &[],
            vias: &[],
            outline: None,
            edge_clearance: 2.0,
            via_track_gap: 2.0,
            clearance: 2.0,
            pad_track_smd: 2.0,
            pad_track_pth: 2.0,
            via_pad_gap: 2.0,
        };
        assert!(obstacles.clear(0, "front_copper", "SIG", 1.5, (0.0, 0.0), (4.0, 4.0)));
        for pad in &mut pads {
            pad.land = Land::new(pad.land.x, pad.land.y, 2.6, 2.6, "rect", 0., 0.);
        }
        assert!(!check(&pads, 4.0, 4.0));
    }
    use crate::common::footprint::PadLayer;
    use core_rs::DesignRulesConfig;

    #[test]
    fn bga_escape_uses_project_clearances_without_a_fixed_floor() {
        // A64: 0.65 mm pitch, 0.30 mm lands, 0.327 mm dogbone via.
        let pads: Vec<_> = [(0.0, 0.0), (6.5, 0.0), (0.0, 6.5), (6.5, 6.5)]
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| PadObstacle {
                net: Some(if i == 0 { "SIG" } else { "OTHER" }.into()),
                land: Land::new(x, y, 3.0, 3.0, "circle", 0., 0.),
                layers: vec![true, false],
            })
            .collect();
        let narrow = StubObstacles {
            nonplated_drills: &[],
            drill_gap: 2.0,
            pads: &pads,
            traces: &[],
            vias: &[],
            outline: None,
            edge_clearance: 2.0,
            clearance: 1.0668,
            pad_track_smd: 1.0668,
            pad_track_pth: 1.0668,
            via_pad_gap: 1.0668,
            via_track_gap: 1.0668,
        };
        assert!(narrow.via_clear("SIG", 3.25, 3.25, 3.27));
        assert!(narrow.clear(0, "front_copper", "SIG", 1.27, (0.0, 0.0), (3.25, 3.25)));
        let strict = StubObstacles {
            via_pad_gap: 2.0,
            ..narrow
        };
        assert!(!strict.via_clear("SIG", 3.25, 3.25, 3.27));
        // Exact final guard must agree, including stricter custom rules.
        let routes = vec![NetRoute {
            name: "SIG".into(),
            width: 1.27,
            anchors: vec![],
        }];
        let conns = vec![Conn {
            net: 0,
            a: 0,
            b: 1,
            width: 1.27,
            alternatives: vec![],
        }];
        let routed = vec![Some(RoutedConn {
            a: 0,
            b: 1,
            segments: vec![],
            vias: vec![(3.25, 3.25)],
            via_in_pad: vec![],
            width: 1.27,
            owned: vec![],
            wirelength: 0.0,
            deps: vec![],
        })];
        let spec = ViaSpec {
            diameter: 3.27,
            drill: 2.0,
            pad_diameter: 3.27,
            pad_drill: 2.0,
            via_gap: RRR_VIA_GAP,
            ..Default::default()
        };
        let mut rules = DesignRulesConfig {
            min_via_pad_clearance: 1.0668,
            ..Default::default()
        };
        assert!(rrr_find_violations(&routed, &conns, &routes, &pads, 2, spec, &rules).is_empty());
        rules.min_via_pad_clearance = 2.0;
        assert!(!rrr_find_violations(&routed, &conns, &routes, &pads, 2, spec, &rules).is_empty());
    }

    fn anchor(x: f64, y: f64) -> RouteAnchor {
        RouteAnchor {
            label: format!("pad-{x}-{y}"),
            x,
            y,
            ex: x,
            ey: y,
            layer: PadLayer::Front,
            pw: 8.0,
            ph: 8.0,
        }
    }

    #[test]
    fn escape_stub_is_rejected_when_it_crosses_a_hard_obstacle() {
        let pads = vec![
            PadObstacle {
                net: Some("SIG".into()),
                land: Land::new(0.0, 20.0, 8.0, 8.0, "rect", 0., 0.),
                layers: vec![true, false],
            },
            PadObstacle {
                net: Some("OTHER".into()),
                land: Land::new(20.0, 20.0, 8.0, 8.0, "rect", 0., 0.),
                layers: vec![true, false],
            },
        ];
        let obstacles = StubObstacles {
            nonplated_drills: &[],
            drill_gap: 2.0,
            pads: &pads,
            traces: &[],
            vias: &[],
            outline: None,
            edge_clearance: 2.0,
            via_track_gap: 2.0,
            clearance: 2.0,
            pad_track_smd: 2.0,
            pad_track_pth: 2.0,
            via_pad_gap: 2.0,
        };
        assert!(!obstacles.clear(0, "front_copper", "SIG", 2.0, (0.0, 20.0), (40.0, 20.0)));
        assert!(obstacles.clear(0, "front_copper", "SIG", 2.0, (0.0, 20.0), (10.0, 20.0)));
        let fixed_trace = BoardTrace {
            bulge: 0.0,
            id: "barrier".into(),
            layer: "front_copper".into(),
            net_name: Some("OTHER".into()),
            width: 2.0,
            x1: 5.0,
            y1: 0.0,
            x2: 5.0,
            y2: 40.0,
        };
        let traces = [fixed_trace];
        let obstacles_with_trace = StubObstacles {
            traces: &traces,
            ..obstacles
        };
        assert!(!obstacles_with_trace.via_clear("SIG", 5.0, 20.0, 4.5));
        assert!(obstacles_with_trace.via_clear("SIG", -1.0, 20.0, 4.5));
        let obstacles = StubObstacles {
            traces: &traces,
            ..obstacles
        };
        assert!(!obstacles.clear(0, "front_copper", "SIG", 2.0, (0.0, 20.0), (10.0, 20.0)));
        let vias = [BoardVia {
            id: "barrel".into(),
            net_name: Some("OTHER".into()),
            x: 5.0,
            y: 20.0,
            diameter: 6.0,
            drill: 3.0,
            stack: None,
        }];
        let obstacles = StubObstacles {
            traces: &[],
            vias: &vias,
            ..obstacles
        };
        assert!(!obstacles.clear(1, "back_copper", "SIG", 2.0, (0.0, 20.0), (10.0, 20.0)));
    }

    #[test]
    fn clearance_guard_uses_the_emitted_via_in_pad_radius() {
        let routes = vec![NetRoute {
            name: "SIG".into(),
            width: 1.5,
            anchors: vec![anchor(0.0, 0.0), anchor(50.0, 0.0)],
        }];
        let conns = vec![Conn {
            net: 0,
            a: 0,
            b: 1,
            width: 1.5,
            alternatives: vec![],
        }];
        let mut routed = vec![Some(RoutedConn {
            a: 0,
            b: 1,
            segments: vec![],
            vias: vec![(0.0, 0.0)],
            via_in_pad: vec![(0.0, 0.0)],
            width: 1.5,
            owned: vec![],
            wirelength: 0.0,
            deps: vec![],
        })];
        let pads = vec![PadObstacle {
            net: Some("OTHER".into()),
            land: Land::new(6.8, 0.0, 4.0, 4.0, "rect", 0., 0.),
            layers: vec![true, false],
        }];
        let spec = ViaSpec {
            diameter: 6.0,
            drill: 3.0,
            pad_diameter: 4.5,
            pad_drill: 2.5,
            via_gap: RRR_VIA_GAP,
            ..Default::default()
        };
        assert!(rrr_find_violations(
            &routed,
            &conns,
            &routes,
            &pads,
            2,
            spec,
            &DesignRulesConfig::default()
        )
        .is_empty());
        routed[0].as_mut().unwrap().via_in_pad.clear();
        assert!(!rrr_find_violations(
            &routed,
            &conns,
            &routes,
            &pads,
            2,
            spec,
            &DesignRulesConfig::default()
        )
        .is_empty());
    }

    #[test]
    fn selected_net_via_geometry_overrides_default_but_not_minimum() {
        let mut p = Project::default();
        p.design_rules.min_via_diameter = 4.5;
        p.design_rules.min_via_drill = 2.5;
        p.board.net_settings = vec![
            core_rs::BoardNetSetting {
                net_name: "SIG".into(),
                trace_width: Some(1.5),
                via_diameter: Some(4.5),
                via_drill: Some(2.5),
            },
            core_rs::BoardNetSetting {
                net_name: "POWER".into(),
                trace_width: Some(20.0),
                via_diameter: Some(8.0),
                via_drill: Some(4.0),
            },
        ];
        let route = |name: &str| NetRoute {
            name: name.into(),
            width: 1.5,
            anchors: vec![],
        };
        let small = via_spec_for_routes(&p, &[route("SIG")]);
        assert_eq!((small.diameter, small.drill), (4.5, 2.5));
        let mixed = via_spec_for_routes(&p, &[route("SIG"), route("POWER")]);
        assert_eq!((mixed.diameter, mixed.drill), (8.0, 4.0));
        p.board.net_settings[0].via_diameter = Some(1.0);
        p.board.net_settings[0].via_drill = Some(0.5);
        let minimum = via_spec_for_routes(&p, &[route("SIG")]);
        assert_eq!(minimum.diameter, p.design_rules.min_via_diameter);
        assert_eq!(minimum.drill, p.design_rules.min_via_drill);
    }

    #[test]
    fn via_spec_follows_the_project_design_rules() {
        let defaults = DesignRulesConfig::default();
        let stock = ViaSpec::from_rules(&defaults);
        assert_eq!(stock.diameter, RRR_VIA_DIAMETER);
        assert_eq!(stock.drill, RRR_VIA_DRILL);
        assert_eq!(
            stock.pad_diameter,
            RRR_VIP_DIAMETER.max(defaults.min_via_diameter)
        );
        assert_eq!(stock.pad_drill, RRR_VIP_DRILL.max(defaults.min_via_drill));

        // A bigger default via scales the via-in-pad with it.
        let rules = DesignRulesConfig {
            default_via_diameter: 12.0,
            default_via_drill: 6.0,
            ..DesignRulesConfig::default()
        };
        let big = ViaSpec::from_rules(&rules);
        assert_eq!(big.diameter, 12.0);
        assert_eq!(big.drill, 6.0);
        assert_eq!(big.pad_diameter, 8.0);
        assert_eq!(big.pad_drill, 4.0);

        // A default below the stated minimum is lifted to the minimum, and the
        // drill always stays inside the barrel.
        let tight = DesignRulesConfig {
            default_via_diameter: 1.0,
            default_via_drill: 9.0,
            min_via_diameter: 5.0,
            min_via_drill: 3.0,
            ..DesignRulesConfig::default()
        };
        let clamped = ViaSpec::from_rules(&tight);
        assert_eq!(clamped.diameter, 5.0);
        assert!(
            clamped.drill < clamped.diameter,
            "drill outside the barrel: {clamped:?}"
        );
    }

    #[test]
    fn routed_vias_are_built_to_the_run_geometry() {
        let routes = vec![NetRoute {
            name: "SIG".into(),
            width: 2.4,
            anchors: vec![anchor(0.0, 0.0), anchor(100.0, 0.0)],
        }];
        let conns = vec![Conn {
            net: 0,
            a: 0,
            b: 1,
            width: 2.4,
            alternatives: Vec::new(),
        }];
        let routed = vec![Some(RoutedConn {
            a: 0,
            b: 1,
            segments: Vec::new(),
            // One free-standing via and one dropped into a pad.
            vias: vec![(50.0, 0.0), (0.0, 0.0)],
            via_in_pad: vec![(0.0, 0.0)],
            width: 2.4,
            owned: Vec::new(),
            wirelength: 0.0,
            deps: Vec::new(),
        })];
        let via = ViaSpec {
            diameter: 12.0,
            drill: 6.0,
            pad_diameter: 8.0,
            pad_drill: 4.0,
            via_gap: RRR_VIA_GAP,
            ..Default::default()
        };

        let candidate = assemble_candidate(&routed, &conns, &routes, 1, via);

        let free = candidate
            .vias
            .iter()
            .find(|v| v.x == 50.0)
            .expect("free-standing via");
        assert_eq!((free.diameter, free.drill), (12.0, 6.0));
        let in_pad = candidate
            .vias
            .iter()
            .find(|v| v.x == 0.0)
            .expect("via in pad");
        assert_eq!((in_pad.diameter, in_pad.drill), (8.0, 4.0));
    }

    #[test]
    fn repair_checks_drill_spacing_even_for_two_legs_of_one_net() {
        let routes = [NetRoute {
            name: "SIG".into(),
            width: 1.5,
            anchors: vec![anchor(0., 0.), anchor(10., 0.), anchor(20., 0.)],
        }];
        let conns = [0, 1].map(|a| Conn {
            net: 0,
            a,
            b: a + 1,
            width: 1.5,
            alternatives: vec![],
        });
        let rules = DesignRulesConfig {
            min_via_clearance: 1.,
            min_via_hole_clearance: 5.,
            ..Default::default()
        };
        let spec = ViaSpec {
            diameter: 6.,
            drill: 4.,
            pad_diameter: 4.,
            pad_drill: 2.,
            via_gap: RRR_VIA_GAP,
            ..Default::default()
        };
        let check = |distance: f64| {
            let routed = [0, 1].map(|a| {
                let point = (a as f64 * distance, 0.);
                Some(RoutedConn {
                    a,
                    b: a + 1,
                    width: 1.5,
                    segments: vec![],
                    vias: vec![point],
                    via_in_pad: if a == 0 { vec![point] } else { vec![] },
                    owned: vec![],
                    wirelength: 0.,
                    deps: vec![],
                })
            });
            rrr_find_violations(&routed, &conns, &routes, &[], 2, spec, &rules)
        };
        // Lands need six units centre-to-centre; the two drills need eight.
        assert!(matches!(check(7.9).as_slice(), [Violation::ConnConn(0, 1)]));
        assert!(check(8.).is_empty());
    }

    #[test]
    fn via_barrels_are_checked_on_every_layer() {
        let routes = vec![
            NetRoute {
                name: "SIG".into(),
                width: 2.0,
                anchors: vec![anchor(0.0, 0.0), anchor(100.0, 0.0)],
            },
            NetRoute {
                name: "OTHER".into(),
                width: 2.0,
                anchors: vec![anchor(0.0, 50.0), anchor(100.0, 50.0)],
            },
        ];
        let conn = |net| Conn {
            net,
            a: 0,
            b: 1,
            width: 2.0,
            alternatives: Vec::new(),
        };
        let conns = vec![conn(0), conn(1)];
        let routed_conn = |segments: Vec<(Vec<(f64, f64)>, String)>, vias| RoutedConn {
            a: 0,
            b: 1,
            segments,
            vias,
            via_in_pad: Vec::new(),
            width: 2.0,
            owned: Vec::new(),
            wirelength: 0.0,
            deps: Vec::new(),
        };
        // SIG drops from F.Cu to In1.Cu at (50, 0); OTHER runs on B.Cu through
        // that point, and a back-only GND pad sits under the via too.
        let routed = vec![
            Some(routed_conn(
                vec![
                    (vec![(0.0, 0.0), (50.0, 0.0)], "front_copper".into()),
                    (vec![(50.0, 0.0), (100.0, 0.0)], "in1_copper".into()),
                ],
                vec![(50.0, 0.0)],
            )),
            Some(routed_conn(
                vec![(vec![(50.0, -40.0), (50.0, 40.0)], "back_copper".into())],
                Vec::new(),
            )),
        ];
        let pad = PadObstacle {
            net: Some("GND".into()),
            land: Land::new(50.0, 0.0, 6.0, 6.0, "rect", 0., 0.),
            layers: vec![false, false, false, true],
        };

        let violations = rrr_find_violations(
            &routed,
            &conns,
            &routes,
            &[pad],
            4,
            ViaSpec::default(),
            &DesignRulesConfig::default(),
        );

        assert!(violations
            .iter()
            .any(|v| matches!(v, Violation::ConnConn(0, 1) | Violation::ConnConn(1, 0))));
        assert!(violations
            .iter()
            .any(|v| matches!(v, Violation::ConnPad { victim: 0, .. })));
    }

    #[test]
    fn bounded_taps_preserve_dependencies_and_respect_limits_and_obstacles() {
        let mut grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 60., 60., 1.)]);
        let pad = anchor(30., 40.);
        let trunk = SteinerTapMap::from([(
            (30, 10, 0),
            SteinerTap {
                dep_conn: 4,
                point: (30., 10.),
                segment: Some(((10., 10.), (50., 10.))),
            },
        )]);
        let empty = SteinerTapMap::new();
        let run = |grid: &LayerGrid, reverse, limit, clear| {
            let (a, b) = if reverse {
                (&empty, &trunk)
            } else {
                (&trunk, &empty)
            };
            steiner_search(
                grid,
                &pad,
                &pad,
                a,
                b,
                0,
                &[1],
                &[],
                ViaSpec::default(),
                &|_, _, _, _| clear,
                Some(limit),
            )
        };
        for reverse in [false, true] {
            assert!(run(&grid, reverse, 1, true).is_none());
            assert!(run(&grid, reverse, 10_000, false).is_none());
            let best = run(&grid, reverse, 10_000, true).unwrap();
            let tap = if reverse { best.end_b } else { best.end_a };
            assert!(matches!(tap, PathEndpoint::Copper(t) if t.dep_conn == 4));
            assert!(best.via_in_pad.is_empty());
        }
        for x in 0..grid.cols {
            let idx = grid.idx(x, 15);
            grid.own[0][idx] = 0;
        }
        assert!(run(&grid, false, 10_000, true).is_none());
    }

    #[test]
    fn steiner_t_junction_taps_existing_trunk_instead_of_parallel_return() {
        let mut project = Project::default();
        project.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.0,
            0.0,
            160.0,
            80.0,
            Default::default(),
        ));
        // Horizontal trunk pads P0=(15, 20) and P1=(135, 20), plus a branch pad
        // P2=(90, 50) directly below the trunk (MST edge is P1->P2 length 54,
        // whereas tapping straight up onto P0-P1 trunk is only 30 units).
        let routes = vec![NetRoute {
            name: "VBUS_5V".into(),
            width: 4.0,
            anchors: vec![anchor(15.0, 20.0), anchor(135.0, 20.0), anchor(90.0, 50.0)],
        }];
        let result = rip_up_retry_route(
            &project,
            &HashMap::new(),
            &routes,
            None,
            RetryOptions {
                optimize: false,
                max_trials: 1,
                layer_count: 4,
            },
            None,
            &ProgressReporter::new(None, "steiner".into()),
        );
        assert_eq!(result.fallbacks, 0);
        // Without Steiner T-junction, wirelength is ~177+ (120 + 57).
        // With Steiner T-junction, wirelength is ~150 (120 + 30).
        assert!(
            result.wirelength < 160.0,
            "expected Steiner T-junction wirelength < 160, got {:.1} ({:?})",
            result.wirelength,
            result.traces
        );
        assert!(
            result.vias.is_empty(),
            "front SMD pads on open 4-layer board should not drop gratuitous vias: {:?}",
            result.vias
        );
    }

    #[test]
    fn four_layer_smd_pads_avoid_gratuitous_via_in_pad_splits() {
        let mut project = Project::default();
        project.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.0,
            0.0,
            200.0,
            80.0,
            Default::default(),
        ));
        let routes = vec![NetRoute {
            name: "VBUS_5V".into(),
            width: 4.0,
            anchors: vec![
                anchor(20.0, 40.0),
                anchor(75.0, 40.0),
                anchor(130.0, 40.0),
                anchor(180.0, 40.0),
            ],
        }];
        let result = rip_up_retry_route(
            &project,
            &HashMap::new(),
            &routes,
            None,
            RetryOptions {
                optimize: false,
                max_trials: 1,
                layer_count: 4,
            },
            None,
            &ProgressReporter::new(None, "four-layer-smd".into()),
        );
        assert_eq!(result.fallbacks, 0);
        assert!(
            result.vias.is_empty(),
            "collinear front SMD pads should stay on front_copper with 0 vias, got {}",
            result.vias.len()
        );
        assert!(result
            .traces
            .iter()
            .all(|t| t.layer == "front_copper"));
    }

    #[test]
    fn rip_up_cascade_releases_transitive_steiner_dependents() {
        let g = RouteGrid::new(0.0, 0.0, 20.0, 20.0, 2.0);
        let mut grid = LayerGrid::from_hard(&[g]);
        let mut owned0 = Vec::new();
        let mut owned1 = Vec::new();
        let mut owned2 = Vec::new();
        grid.mark(0, 1, 1, 0, 0, &mut owned0);
        grid.mark(0, 3, 3, 0, 1, &mut owned1);
        grid.mark(0, 5, 5, 0, 2, &mut owned2);
        let mk = |a, b, owned, deps| {
            Some(RoutedConn {
                a,
                b,
                segments: Vec::new(),
                vias: Vec::new(),
                via_in_pad: Vec::new(),
                width: 2.0,
                owned,
                wirelength: 0.0,
                deps,
            })
        };
        let mut routed = vec![
            mk(0, 1, owned0, vec![]),
            mk(1, 2, owned1, vec![0]),
            mk(2, 3, owned2, vec![1]),
        ];
        let ripped = rip_up_cascade([0], &mut routed, &mut grid, false);
        assert_eq!(ripped.len(), 3);
        assert!(routed.iter().all(Option::is_none));
        assert_eq!(grid.owner(0, 1, 1), -1);
        assert_eq!(grid.owner(0, 3, 3), -1);
        assert_eq!(grid.owner(0, 5, 5), -1);
    }

    #[test]
    fn escape_blockers_skip_own_net_and_rank_foreign_stubs() {
        let mut grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 100., 100., 1.)]);
        let route = NetRoute {
            name: "SIG".into(),
            anchors: vec![anchor(25., 25.), anchor(75., 75.)],
            width: 1.5,
        };
        let conns: Vec<_> = [0, 0, 1, 2, 3]
            .into_iter()
            .map(|net| Conn {
                net,
                a: 0,
                b: 1,
                width: 1.5,
                alternatives: vec![],
            })
            .collect();
        let mut owned = vec![];
        grid.mark(0, 25, 25, 4, 1, &mut owned);
        grid.mark(0, 75, 64, 1, 2, &mut owned);
        grid.mark(0, 85, 75, 2, 3, &mut owned);
        grid.mark(0, 75, 86, 0, 4, &mut owned);
        let hits = escape_blockers(&grid, &conns[0], &route, ViaSpec::default(), &conns);
        assert_eq!(hits, [3, 2]);
    }

    #[test]
    fn comparison_ids_follow_copper_instead_of_route_order() {
        let make = |id: &str, y| BoardTrace {
            bulge: 0.0,
            id: id.into(),
            layer: "front_copper".into(),
            net_name: Some("Net-(U39-BST1)".into()),
            x1: 1.,
            y1: y,
            x2: 2.,
            y2: y,
            width: 1.6,
        };
        let mut traces = [
            make("ar-Net-(U39-BST1)-23", 1.),
            make("ar-Net-(U39-BST1)-21", 1.),
            make("ar-Net-(U39-BST1)-23", 2.),
        ];
        set_comparison_ids(&mut traces, &mut []);
        assert_eq!(traces[0].id, traces[1].id);
        assert_ne!(traces[1].id, traces[2].id);
    }

    #[test]
    fn multi_swap_restores_each_partial_order_without_losing_cells() {
        for order in [[1usize, 2], [2, 1]] {
            for completed in 0..=3 {
                let mut grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 30., 30., 1.)]);
                let place = |g: &mut LayerGrid, id: usize, x: usize| {
                    let mut owned = vec![];
                    g.mark(0, x, 5, 1, id as i32, &mut owned);
                    RoutedConn {
                        a: 0,
                        b: 1,
                        segments: vec![],
                        vias: vec![],
                        via_in_pad: vec![],
                        width: 1.5,
                        owned,
                        wirelength: x as f64,
                        deps: vec![],
                    }
                };
                let mut routed = vec![
                    None,
                    Some(place(&mut grid, 1, 5)),
                    Some(place(&mut grid, 2, 10)),
                    Some(place(&mut grid, 3, 15)),
                ];
                let before = grid.own.clone();
                let trial = LocalSwap::start(0, &order, &mut routed, &mut grid);
                for (i, x) in trial.members().zip([5, 10, 20]).take(completed) {
                    routed[i] = Some(place(&mut grid, i, x));
                }
                assert!(trial.completed_prefix(3 - completed, &routed));
                if completed < 3 {
                    assert!(!trial.completed_prefix(2 - completed, &routed));
                }
                trial.rollback(&mut routed, &mut grid);
                assert_eq!(grid.own, before);
                assert!(routed[0].is_none());
                for (offset, route) in routed[1..=3].iter().enumerate() {
                    assert_eq!(route.as_ref().unwrap().wirelength, ((offset + 1) * 5) as f64);
                }
            }
        }
    }

    #[test]
    fn failed_swap_restores_only_the_old_copper_even_when_interrupted() {
        for replaced in [false, true] {
            let mut grid = LayerGrid::from_hard(&[RouteGrid::new(0., 0., 20., 20., 1.)]);
            let place = |grid: &mut LayerGrid, id, x| {
                let mut owned = vec![];
                grid.mark(0, x, 5, 1, id, &mut owned);
                RoutedConn {
                    a: 0,
                    b: 1,
                    segments: vec![],
                    vias: vec![],
                    via_in_pad: vec![],
                    width: 1.5,
                    owned,
                    wirelength: x as f64,
                    deps: vec![],
                }
            };
            let mut routed = vec![
                None,
                Some(place(&mut grid, 1, 4)),
                Some(place(&mut grid, 2, 12)),
            ];
            let before = grid.own.clone();
            let original = routed[1].take().unwrap();
            grid.release(1, &original.owned);
            let trial = LocalSwap {
                gap: 0,
                originals: vec![(1, original)],
            };
            routed[0] = Some(place(&mut grid, 0, 4));
            if replaced {
                routed[1] = Some(place(&mut grid, 1, 8));
            }
            trial.rollback(&mut routed, &mut grid);
            assert_eq!(grid.own, before);
            assert!(routed[0].is_none());
            assert_eq!(routed[1].as_ref().unwrap().wirelength, 4.);
            assert_eq!(routed[2].as_ref().unwrap().wirelength, 12.);
        }
    }

    #[test]
    fn layer_grid_clear_hist_and_restore() {
        let mut grid = LayerGrid::from_hard(&[
            RouteGrid::new(0.0, 0.0, 20.0, 20.0, 2.0),
            RouteGrid::new(0.0, 0.0, 20.0, 20.0, 2.0),
        ]);
        let mut owned = Vec::new();
        grid.mark(0, 2, 2, 1, 7, &mut owned);
        grid.bump_hist(0, 2, 2, 2, 4);
        assert!(grid.hist[0][grid.idx(2, 2)] > 0);
        grid.clear_hist();
        assert!(grid.hist.iter().all(|layer| layer.iter().all(|&h| h == 0)));
        grid.release(7, &owned);
        assert_eq!(grid.owner(0, 2, 2), -1);
        grid.restore(7, &owned);
        assert_eq!(grid.owner(0, 2, 2), 7);
    }

    #[test]
    fn zero_history_polish_produces_clean_routes_under_crossings() {
        let mut project = Project::default();
        project.board.layer_count = 2;
        let routes = vec![
            NetRoute {
                name: "N_H".into(),
                width: 1.6,
                anchors: vec![anchor(10.0, 50.0), anchor(90.0, 50.0)],
            },
            NetRoute {
                name: "N_V1".into(),
                width: 1.6,
                anchors: vec![anchor(40.0, 10.0), anchor(40.0, 90.0)],
            },
            NetRoute {
                name: "N_V2".into(),
                width: 1.6,
                anchors: vec![anchor(60.0, 10.0), anchor(60.0, 90.0)],
            },
        ];
        let result = rip_up_retry_route(
            &project,
            &HashMap::new(),
            &routes,
            None,
            RetryOptions {
                optimize: false,
                max_trials: 1,
                layer_count: 2,
            },
            None,
            &ProgressReporter::new(None, "polish-crossing".into()),
        );
        assert!(result.unrouted_connections.is_empty());
        let h_traces: Vec<_> = result
            .traces
            .iter()
            .filter(|t| t.net_name.as_deref() == Some("N_H"))
            .collect();
        assert!(
            h_traces.len() <= 3,
            "crossing route should stay clean after polish pass, got {} segments: {:?}",
            h_traces.len(),
            h_traces
        );
    }
}
