//! What the copper on the board actually connects.
//!
//! A net is routed when every pad on it is reachable from every other through
//! tracks, vias, or a pour tied to that net. Working that out needs the pad
//! geometry the API layer resolves, so it lives here rather than in core-rs —
//! and it lives here rather than in the browser so the editor, the design
//! check, and agents all agree on what "routed" means.

use crate::common::footprint::{
    collect_part_pad_flashes, resolve_board_pads, BoardPad, GerberFlash,
};
use crate::common::geometry::{point_segment_distance, segment_segment_distance};
use crate::common::pour_geometry::{resolved_copper_regions, CopperRegion};
use crate::ComponentFootprint;
use core_rs::Project;
use serde::Serialize;
use std::collections::HashMap;

/// How close a track end has to come to a pad edge to land on it.
const PAD_TOUCH_MARGIN: f64 = 0.6;
/// Geometric comparisons use the stored board coordinates, rather than the
/// editor's endpoint grid. This keeps a via or a T-junction from acquiring a
/// connection merely because it rounds to the same display point.
const GEOMETRY_EPSILON: f64 = 1e-6;

#[derive(Debug, Clone, Serialize)]
pub struct NetProgress {
    pub net_name: String,
    /// Connections the net needs: one fewer than its physical land count.
    pub required_segments: usize,
    /// How many of those the copper already makes.
    pub connected_segments: usize,
    pub completion: f64,
}

/// A pair of pads on one net that copper does not yet join. This is the
/// ratsnest: the editor draws a line between the two pads, but which pairs are
/// still open is decided here.
#[derive(Debug, Clone, Serialize)]
pub struct OpenConnection {
    pub net_name: String,
    /// "<component_id>:<pin>" of each end.
    pub from: String,
    pub to: String,
    pub from_x: f64,
    pub from_y: f64,
    pub to_x: f64,
    pub to_y: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoardConnectivity {
    pub nets: Vec<NetProgress>,
    pub open_connections: Vec<OpenConnection>,
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(size: usize) -> Self {
        Self {
            parent: (0..size).collect(),
        }
    }

    fn find(&mut self, value: usize) -> usize {
        let mut root = value;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut cursor = value;
        while self.parent[cursor] != cursor {
            let next = self.parent[cursor];
            self.parent[cursor] = root;
            cursor = next;
        }
        root
    }

    fn unite(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn point_key(x: f64, y: f64) -> (u64, u64) {
    // Electrical nodes must not inherit the editor's 0.2 mm display snap.
    // Normalize signed zero; actual copper contact is checked geometrically.
    (
        if x == 0.0 { 0 } else { x.to_bits() },
        if y == 0.0 { 0 } else { y.to_bits() },
    )
}

pub(crate) fn pad_token(pad: &BoardPad) -> String {
    let component = pad
        .component_path
        .as_deref()
        .unwrap_or(pad.component_id.as_str());
    format!("{component}:{}", pad.pin.trim())
}

/// Does a track end land anywhere on the pad's face? Tracks attach across the
/// whole pad, not only at its centre, so matching centres alone would miss
/// connections the copper really makes.
fn end_touches_pad(x: f64, y: f64, pad: &BoardPad) -> bool {
    pad.land().point_sdf(x, y) <= PAD_TOUCH_MARGIN
}

/// Imported tracks may cross a land without ending inside it. The entire
/// copper capsule contacts the land, including its width and rotated shape.
pub(crate) fn trace_touches_pad(trace: &core_rs::BoardTrace, pad: &BoardPad) -> bool {
    pad_on_zone_layer(pad, &trace.layer)
        && pad
            .land()
            .line_gap([trace.x1, trace.y1], [trace.x2, trace.y2], trace.width)
            <= GEOMETRY_EPSILON
}

pub(crate) fn traces_touch(a: &core_rs::BoardTrace, b: &core_rs::BoardTrace) -> bool {
    a.layer == b.layer
        && segment_segment_distance((a.x1, a.y1), (a.x2, a.y2), (b.x1, b.y1), (b.x2, b.y2))
            <= (a.width + b.width) / 2.0 + GEOMETRY_EPSILON
}

pub(crate) fn via_touches_trace(via: &core_rs::BoardVia, trace: &core_rs::BoardTrace) -> bool {
    // A blind, buried or micro via carries no land on layers outside its span.
    let diameter = via.diameter_on(&trace.layer);
    diameter > via.drill && via.drill > 0.0
        && point_segment_distance(via.x, via.y, trace.x1, trace.y1, trace.x2, trace.y2)
            <= (diameter + trace.width) / 2.0 + GEOMETRY_EPSILON
        // A tiny trace wholly inside the drill void is not annular copper.
        && (trace.x1 - via.x).hypot(trace.y1 - via.y)
            .max((trace.x2 - via.x).hypot(trace.y2 - via.y)) + trace.width / 2.0
            >= via.drill / 2.0 - GEOMETRY_EPSILON
}

/// A via land touching an SMD land on that land's outer layer is a direct
/// electrical contact, even when no track exists there: the same physical
/// rule as a track crossing a land (`trace_touches_pad`). A via-in-pad whose
/// land overhangs a small BGA ball pad therefore still connects. Use the
/// emitted land shape, not the endpoint snap margin or the pad's bounding box.
pub fn via_touches_smd_land(via: &core_rs::BoardVia, pad: &GerberFlash, layer: &str) -> bool {
    !pad.plated && !pad.npth && via_touches_outer_land(via, super::pad_geometry::Land::from_pad(pad), layer)
}

pub(crate) fn via_touches_outer_land(via: &core_rs::BoardVia, land: super::pad_geometry::Land, layer: &str) -> bool {
    let diameter = via.diameter_on(layer);
    via.drill > 0.0 && diameter > via.drill
        && land.point_sdf(via.x, via.y) - diameter / 2.0 <= GEOMETRY_EPSILON
}

fn pad_on_zone_layer(pad: &BoardPad, layer: &str) -> bool {
    match layer {
        "front_copper" => pad.on_side("front"),
        "back_copper" => pad.on_side("back"),
        // Inner copper has no SMD pad surface. Only a through-hole pad can
        // meet it, as with a via.
        _ => pad.plated,
    }
}

fn same_physical_land(land: &GerberFlash, pad: &BoardPad) -> bool {
    land.component_path == pad.component_path
        && land.refdes == pad.refdes
        && land.pin == pad.pin
        && land.net == pad.net
        && land.plated == pad.plated
        && (land.cx - pad.cx).abs() < GEOMETRY_EPSILON
        && (land.cy - pad.cy).abs() < GEOMETRY_EPSILON
        && (land.w - pad.w).abs() < GEOMETRY_EPSILON
        && (land.h - pad.h).abs() < GEOMETRY_EPSILON
}

fn pads_touch(a: &BoardPad, b: &BoardPad) -> bool {
    (a.side == b.side || a.plated || b.plated) && a.land().gap(b.land()) <= GEOMETRY_EPSILON
}

fn region_reaches_pad(
    region: &CopperRegion,
    pad: &BoardPad,
    lands: &[(GerberFlash, bool)],
) -> bool {
    pad_on_zone_layer(pad, &region.layer)
        && lands
            .iter()
            .any(|(land, _)| same_physical_land(land, pad) && region.contacts_land(land))
}

/// Axis-aligned bounds of a copper body, `[min_x, min_y, max_x, max_y]`.
type Bounds = [f64; 4];

/// Every contact test below is a distance test against the copper bodies'
/// true outlines, so two bodies whose bounds (each grown by this slack) do not
/// meet cannot touch. The slack covers `GEOMETRY_EPSILON` with room for
/// floating-point error; the bounds only decide which pairs are worth the
/// exact test, never the answer.
const BOUNDS_SLACK: f64 = 1e-4;

fn bounds_meet(a: &Bounds, b: &Bounds) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

fn trace_bounds(trace: &core_rs::BoardTrace) -> Bounds {
    let r = trace.width / 2.0 + BOUNDS_SLACK;
    [
        trace.x1.min(trace.x2) - r,
        trace.y1.min(trace.y2) - r,
        trace.x1.max(trace.x2) + r,
        trace.y1.max(trace.y2) + r,
    ]
}

/// Two vias join where both carry a land on one copper layer and those lands
/// meet: a stacked microvia on the buried via below it, or overlapping
/// through vias. Vias with no common layer never join, even at one point.
pub(super) fn vias_touch(a: &core_rs::BoardVia, b: &core_rs::BoardVia) -> bool {
    if !a.shares_layer_with(b) {
        return false;
    }
    let distance = (a.x - b.x).hypot(a.y - b.y);
    let (a0, a1) = a.layer_span();
    let (b0, b1) = b.layer_span();
    let (lo, hi) = (a0.max(b0), a1.min(b1));
    let in_shared =
        |layer: &str| core_rs::copper_layer_order(layer).is_some_and(|o| (lo..=hi).contains(&o));
    let meets = |layer: &str| {
        distance <= (a.diameter_on(layer) + b.diameter_on(layer)) / 2.0 + GEOMETRY_EPSILON
    };
    // Layers with an individual land size are checked exactly.
    let named: std::collections::BTreeSet<&String> = [a, b]
        .iter()
        .filter_map(|v| v.stack.as_ref())
        .flat_map(|s| s.layer_diameters.keys())
        .filter(|l| in_shared(l))
        .collect();
    if named.iter().any(|l| meets(l)) {
        return true;
    }
    // Every other shared layer uses both default lands. The shared span is
    // finite unless it reaches the back; then the back layer itself is free
    // unless it was named.
    let finite_unnamed = hi != usize::MAX && (hi - lo + 1) > named.len();
    let back_unnamed = hi == usize::MAX && !named.iter().any(|l| l.as_str() == "back_copper");
    (finite_unnamed || back_unnamed)
        && distance <= (a.diameter + b.diameter) / 2.0 + GEOMETRY_EPSILON
}

/// The outer copper layer an SMD land sits on.
fn pad_outer_layer(pad: &BoardPad) -> &'static str {
    if pad.on_side("back") {
        "back_copper"
    } else {
        "front_copper"
    }
}

fn via_bounds(via: &core_rs::BoardVia) -> Bounds {
    let r = via.max_diameter() / 2.0 + BOUNDS_SLACK;
    [via.x - r, via.y - r, via.x + r, via.y + r]
}

/// Every land shape (rect, rounded, oval, circle) at any rotation lies inside
/// the circle through its w x h rectangle's corners. Using that circle keeps
/// the bounds valid for a flash that is the same physical land as the pad but
/// carries a different shape or angle.
fn pad_bounds(pad: &BoardPad) -> Bounds {
    let r = pad.w.abs().hypot(pad.h.abs()) / 2.0 + BOUNDS_SLACK;
    [pad.cx - r, pad.cy - r, pad.cx + r, pad.cy + r]
}

pub fn board_connectivity(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> BoardConnectivity {
    board_connectivity_with_fill_validity(project, library, None)
}

/// `board_connectivity` for a caller that already knows whether the imported
/// KiCad fills are valid for `project`; see `build_board_pours_with_fill_validity`.
pub fn board_connectivity_with_fill_validity(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    known_fill_validity: Option<bool>,
) -> BoardConnectivity {
    let linear = project.linear_copper();
    let project = linear.as_ref();
    let regions = super::pour_geometry::resolved_copper_regions_with_fill_validity(
        project,
        library,
        known_fill_validity,
    );
    connectivity_from_regions(project, library, &regions, None, None)
}

/// Pad-bearing electrical component for each positive fill of a single net,
/// in the same order as the supplied regions. Other copper may already join
/// distant regions, so geometric disjointness alone is insufficient.
#[derive(Default)]
pub(crate) struct PourPadComponents {
    pub regions: Vec<Option<usize>>,
    pub pads: Vec<usize>,
    /// In net trace order, using the same component IDs as pads.
    pub traces: Vec<usize>,
    pub vias: Vec<usize>,
}

pub(crate) fn pour_pad_components(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    regions: &[CopperRegion],
    net: &str,
) -> PourPadComponents {
    let mut roots = PourPadComponents::default();
    connectivity_from_regions(project, library, regions, Some(net), Some(&mut roots));
    roots
}

fn connectivity_from_regions<'a>(
    project: &'a Project,
    library: &HashMap<String, ComponentFootprint>,
    resolved_regions: &[CopperRegion],
    only_net: Option<&str>,
    mut region_roots: Option<&mut PourPadComponents>,
) -> BoardConnectivity {
    let pads = resolve_board_pads(project, library);
    let land_flashes = collect_part_pad_flashes(project, library);
    let board = &project.board;

    // Every physical land is a node. Repeated pin numbers may be overlapping
    // SMD/thermal-hole lands or separate connector pads. Discarding them loses
    // layer transitions; joining them by name alone hides missing copper.
    let mut by_net: HashMap<String, Vec<BoardPad>> = HashMap::new();
    for pad in pads {
        let Some(net) = pad.net.clone() else {
            continue;
        };
        if only_net.is_some_and(|name| name != net) {
            continue;
        }
        let bucket = by_net.entry(net).or_default();
        bucket.push(pad);
    }

    // Bucket the board's copper by net once, instead of rescanning every
    // trace, via and pour for each net. Board order is kept inside a bucket.
    let mut traces_by_net: HashMap<&str, Vec<&core_rs::BoardTrace>> = HashMap::new();
    for trace in &board.traces {
        if let Some(net) = trace.net_name.as_deref() {
            traces_by_net.entry(net).or_default().push(trace);
        }
    }
    let mut vias_by_net: HashMap<&str, Vec<&core_rs::BoardVia>> = HashMap::new();
    for via in &board.vias {
        if let Some(net) = via.net_name.as_deref() {
            vias_by_net.entry(net).or_default().push(via);
        }
    }
    let mut zones_by_net: HashMap<&str, Vec<&CopperRegion>> = HashMap::new();
    for zone in resolved_regions {
        zones_by_net
            .entry(zone.net_name.as_str())
            .or_default()
            .push(zone);
    }
    // Emitted lands by identity, so a pad finds its own flashes without
    // comparing against every land on the board.
    let mut lands_by_pin: HashMap<(&str, &str), Vec<&GerberFlash>> = HashMap::new();
    for (land, _) in &land_flashes {
        lands_by_pin
            .entry((land.refdes.as_str(), land.pin.as_str()))
            .or_default()
            .push(land);
    }

    let mut nets: Vec<NetProgress> = Vec::new();
    let mut open_connections: Vec<OpenConnection> = Vec::new();

    let mut net_names: Vec<String> = by_net.keys().cloned().collect();
    net_names.sort();

    for net_name in net_names {
        let pads = &by_net[&net_name];
        let required = pads.len().saturating_sub(1);
        if required == 0 {
            nets.push(NetProgress {
                net_name,
                required_segments: 0,
                connected_segments: 0,
                completion: 1.0,
            });
            continue;
        }

        let net_traces: &[&core_rs::BoardTrace] = traces_by_net
            .get(net_name.as_str())
            .map_or(&[], Vec::as_slice);
        let net_vias: &[&core_rs::BoardVia] = vias_by_net
            .get(net_name.as_str())
            .map_or(&[], Vec::as_slice);
        let net_zones: &[&CopperRegion] = zones_by_net
            .get(net_name.as_str())
            .map_or(&[], Vec::as_slice);
        let pad_lands: Vec<Vec<&GerberFlash>> = pads
            .iter()
            .map(|pad| {
                lands_by_pin
                    .get(&(pad.refdes.as_str(), pad.pin.as_str()))
                    .map(|lands| {
                        lands
                            .iter()
                            .copied()
                            .filter(|land| same_physical_land(land, pad))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let trace_box: Vec<Bounds> = net_traces.iter().map(|t| trace_bounds(t)).collect();
        let via_box: Vec<Bounds> = net_vias.iter().map(|v| via_bounds(v)).collect();
        let pad_box: Vec<Bounds> = pads.iter().map(pad_bounds).collect();

        // Segment ends on different layers are not connected merely by
        // sharing a coordinate. A via below explicitly joins traces on
        // its point; same-layer crossings and T-junctions do connect.
        //
        // Node ids: each trace's two end points (shared between traces that
        // end on the same stored coordinate and layer), then each via, then
        // each pour region, then each pad.
        let mut point_ids: HashMap<(&str, u64, u64), usize> = HashMap::new();
        let mut point_count = 0usize;
        let mut id_of = |layer: &'a str, key: (u64, u64), count: &mut usize| -> usize {
            *point_ids.entry((layer, key.0, key.1)).or_insert_with(|| {
                let id = *count;
                *count += 1;
                id
            })
        };
        let mut trace_start: Vec<usize> = Vec::with_capacity(net_traces.len());
        let mut edges: Vec<(usize, usize)> = Vec::with_capacity(net_traces.len());
        for trace in net_traces {
            let a = id_of(
                &trace.layer,
                point_key(trace.x1, trace.y1),
                &mut point_count,
            );
            let b = id_of(
                &trace.layer,
                point_key(trace.x2, trace.y2),
                &mut point_count,
            );
            trace_start.push(a);
            edges.push((a, b));
        }
        // Each via is its own node: vias at one point join only where they
        // share a land layer (see `vias_touch`).
        let via_ids: Vec<usize> = net_vias
            .iter()
            .map(|_| {
                let id = point_count;
                point_count += 1;
                id
            })
            .collect();
        let zone_ids: Vec<usize> = (0..net_zones.len())
            .map(|_| {
                let id = point_count;
                point_count += 1;
                id
            })
            .collect();
        let pad_id = |index: usize| point_count + index;

        // One structure over track points and pads: a pad and the copper on
        // it end in the same group. Union order cannot change the groups, so
        // the cheap joins run first and every expensive contact test is
        // skipped when its two nodes are already joined.
        let mut copper = UnionFind::new(point_count + pads.len());
        for (a, b) in edges {
            copper.unite(a, b);
        }
        for left in 0..pads.len() {
            for right in left + 1..pads.len() {
                if bounds_meet(&pad_box[left], &pad_box[right])
                    && copper.find(pad_id(left)) != copper.find(pad_id(right))
                    && pads_touch(&pads[left], &pads[right])
                {
                    copper.unite(pad_id(left), pad_id(right));
                }
            }
        }
        for (index, pad) in pads.iter().enumerate() {
            for (t, trace) in net_traces.iter().enumerate() {
                if bounds_meet(&pad_box[index], &trace_box[t])
                    && copper.find(pad_id(index)) != copper.find(trace_start[t])
                    && trace_touches_pad(trace, pad)
                {
                    copper.unite(pad_id(index), trace_start[t]);
                }
            }
        }
        {
            // Sweep in x so only traces whose bounds overlap are compared.
            let mut order: Vec<usize> = (0..net_traces.len()).collect();
            order.sort_by(|a, b| trace_box[*a][0].total_cmp(&trace_box[*b][0]));
            for (position, &left) in order.iter().enumerate() {
                for &right in &order[position + 1..] {
                    if trace_box[right][0] > trace_box[left][2] {
                        break;
                    }
                    if bounds_meet(&trace_box[left], &trace_box[right])
                        && copper.find(trace_start[left]) != copper.find(trace_start[right])
                        && traces_touch(net_traces[left], net_traces[right])
                    {
                        copper.unite(trace_start[left], trace_start[right]);
                    }
                }
            }
        }
        {
            let mut order: Vec<usize> = (0..net_vias.len()).collect();
            order.sort_by(|a, b| via_box[*a][0].total_cmp(&via_box[*b][0]));
            for (position, &left) in order.iter().enumerate() {
                for &right in &order[position + 1..] {
                    if via_box[right][0] > via_box[left][2] {
                        break;
                    }
                    if bounds_meet(&via_box[left], &via_box[right])
                        && copper.find(via_ids[left]) != copper.find(via_ids[right])
                        && vias_touch(net_vias[left], net_vias[right])
                    {
                        copper.unite(via_ids[left], via_ids[right]);
                    }
                }
            }
        }
        for (v, via) in net_vias.iter().enumerate() {
            for (t, trace) in net_traces.iter().enumerate() {
                if bounds_meet(&via_box[v], &trace_box[t])
                    && copper.find(via_ids[v]) != copper.find(trace_start[t])
                    && via_touches_trace(via, trace)
                {
                    copper.unite(via_ids[v], trace_start[t]);
                }
            }
            for index in 0..pads.len() {
                if bounds_meet(&via_box[v], &pad_box[index])
                    && copper.find(via_ids[v]) != copper.find(pad_id(index))
                    && pad_lands[index]
                        .iter()
                        .any(|land| via_touches_smd_land(via, land, pad_outer_layer(&pads[index])))
                {
                    copper.unite(via_ids[v], pad_id(index));
                }
            }
        }
        for (zone_index, zone) in net_zones.iter().enumerate() {
            let zone_id = zone_ids[zone_index];
            for (pad_index, pad) in pads.iter().enumerate() {
                if zone.may_contact(&pad_box[pad_index])
                    && copper.find(zone_id) != copper.find(pad_id(pad_index))
                    && pad_on_zone_layer(pad, &zone.layer)
                    && pad_lands[pad_index]
                        .iter()
                        .any(|land| zone.contacts_land(land))
                {
                    copper.unite(zone_id, pad_id(pad_index));
                }
            }
            for (v, via) in net_vias.iter().enumerate() {
                if zone.may_contact(&via_box[v])
                    && copper.find(zone_id) != copper.find(via_ids[v])
                    && zone.contacts_via(via)
                {
                    copper.unite(zone_id, via_ids[v]);
                }
            }
            for (t, trace) in net_traces.iter().enumerate() {
                if trace.layer == zone.layer
                    && zone.may_contact(&trace_box[t])
                    && copper.find(zone_id) != copper.find(trace_start[t])
                    && zone.contacts_trace(trace)
                {
                    copper.unite(zone_id, trace_start[t]);
                }
            }
        }

        // Every extra group beyond the first is one connection still missing;
        // the open pairs chain the groups together, which is what the editor
        // draws as the ratsnest. Each group is represented by its first pad.
        let mut seen_roots: Vec<usize> = Vec::new();
        let mut representatives: Vec<usize> = Vec::new();
        for index in 0..pads.len() {
            let root = copper.find(pad_id(index));
            if !seen_roots.contains(&root) {
                seen_roots.push(root);
                representatives.push(index);
            }
        }
        if let Some(roots) = region_roots.as_deref_mut() {
            roots
                .pads
                .extend((0..pads.len()).map(|index| copper.find(pad_id(index))));
            roots.traces.extend(trace_start.iter().map(|&id| copper.find(id)));
            roots.vias.extend(via_ids.iter().map(|&id| copper.find(id)));
            roots.regions.extend(zone_ids.iter().map(|&id| {
                let root = copper.find(id);
                seen_roots.contains(&root).then_some(root)
            }));
        }
        let connected = required + 1 - representatives.len();

        for window in representatives.windows(2) {
            let from = &pads[window[0]];
            let to = &pads[window[1]];
            open_connections.push(OpenConnection {
                net_name: net_name.clone(),
                from: pad_token(from),
                to: pad_token(to),
                from_x: from.cx,
                from_y: from.cy,
                to_x: to.cx,
                to_y: to.cy,
            });
        }

        nets.push(NetProgress {
            net_name,
            required_segments: required,
            connected_segments: connected,
            completion: connected as f64 / required as f64,
        });
    }

    BoardConnectivity {
        nets,
        open_connections,
    }
}

/// The copper island one trace or via belongs to: every pad of its net that
/// the copper physically reaches, under the same joining rules as
/// `board_connectivity`, plus any foreign-net pad an island end lands on.
#[derive(Debug, Clone, Serialize)]
pub struct CopperIsland {
    pub net_name: String,
    /// "refdes.pin" of every same-net pad the island reaches.
    pub pads_reached: Vec<String>,
    /// Physical instance and pin identities; refdes can repeat in hierarchy.
    #[serde(skip)]
    pub pad_keys: Vec<String>,
    pub trace_ids: Vec<String>,
    pub via_ids: Vec<String>,
    pub zone_ids: Vec<String>,
    /// Pads of other nets an island trace end or via sits on: a short, or copper
    /// left behind by a schematic change.
    pub foreign_pads_touched: Vec<String>,
}

pub enum IslandSeed<'a> {
    Trace(&'a str),
    Via(&'a str),
}

pub fn copper_island(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    seed: IslandSeed<'_>,
) -> Option<CopperIsland> {
    let board = &project.board;
    let net_name = match seed {
        IslandSeed::Trace(id) => board.traces.iter().find(|t| t.id == id)?.net_name.clone()?,
        IslandSeed::Via(id) => board.vias.iter().find(|v| v.id == id)?.net_name.clone()?,
    };
    let all_pads = resolve_board_pads(project, library);
    let traces: Vec<_> = board
        .traces
        .iter()
        .filter(|t| {
            t.net_name.as_deref() == Some(net_name.as_str()) && t.layer.ends_with("_copper")
        })
        .collect();
    let vias: Vec<_> = board
        .vias
        .iter()
        .filter(|v| v.net_name.as_deref() == Some(net_name.as_str()))
        .collect();
    let resolved_regions = resolved_copper_regions(project, library);
    let land_flashes = collect_part_pad_flashes(project, library);
    let zones: Vec<_> = resolved_regions
        .iter()
        .filter(|z| z.net_name == net_name)
        .collect();
    let pads: Vec<_> = all_pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net_name.as_str()))
        .collect();

    // Nodes: traces, then vias, then zones, then pads.
    let (nt, nv, nz) = (traces.len(), vias.len(), zones.len());
    let mut groups = UnionFind::new(nt + nv + nz + pads.len());
    for left in 0..pads.len() {
        for right in left + 1..pads.len() {
            if pads_touch(pads[left], pads[right]) {
                groups.unite(nt + nv + nz + left, nt + nv + nz + right);
            }
        }
    }
    for v in 0..nv {
        for w in (v + 1)..nv {
            if vias_touch(vias[v], vias[w]) {
                groups.unite(nt + v, nt + w);
            }
        }
    }
    for i in 0..nt {
        for j in (i + 1)..nt {
            let (a, b) = (traces[i], traces[j]);
            if traces_touch(a, b) {
                groups.unite(i, j);
            }
        }
        for (v, via) in vias.iter().enumerate() {
            let t = traces[i];
            if via_touches_trace(via, t) {
                groups.unite(i, nt + v);
            }
        }
        for (p, pad) in pads.iter().enumerate() {
            let t = traces[i];
            if trace_touches_pad(t, pad) {
                groups.unite(i, nt + nv + nz + p);
            }
        }
    }
    for (z, zone) in zones.iter().enumerate() {
        let zone_node = nt + nv + z;
        for (i, t) in traces.iter().enumerate() {
            if t.layer == zone.layer && zone.contacts_trace(t) {
                groups.unite(zone_node, i);
            }
        }
        for (v, via) in vias.iter().enumerate() {
            if zone.contacts_via(via) {
                groups.unite(zone_node, nt + v);
            }
        }
        for (p, pad) in pads.iter().enumerate() {
            if region_reaches_pad(zone, pad, &land_flashes) {
                groups.unite(zone_node, nt + nv + nz + p);
            }
        }
    }
    let pad_lands: Vec<Vec<&GerberFlash>> = pads
        .iter()
        .map(|pad| {
            land_flashes
                .iter()
                .map(|(land, _)| land)
                .filter(|land| same_physical_land(land, pad))
                .collect()
        })
        .collect();
    for (v, via) in vias.iter().enumerate() {
        for (p, pad) in pads.iter().enumerate() {
            if pad_lands[p]
                .iter()
                .any(|land| via_touches_smd_land(via, land, pad_outer_layer(pad)))
            {
                groups.unite(nt + v, nt + nv + nz + p);
            }
        }
    }
    let seed_node = match seed {
        IslandSeed::Trace(id) => traces.iter().position(|t| t.id == id)?,
        IslandSeed::Via(id) => nt + vias.iter().position(|v| v.id == id)?,
    };
    let root = groups.find(seed_node);
    let mut member = |node: usize| groups.find(node) == root;
    let trace_ids: Vec<String> = (0..nt)
        .filter(|i| member(*i))
        .map(|i| traces[i].id.clone())
        .collect();
    let via_ids: Vec<String> = (0..nv)
        .filter(|v| member(nt + v))
        .map(|v| vias[v].id.clone())
        .collect();
    let mut zone_ids: Vec<String> = (0..nz)
        .filter(|z| member(nt + nv + z))
        .flat_map(|z| zones[z].zone_ids.clone())
        .collect();
    zone_ids.sort();
    zone_ids.dedup();
    let mut pads_reached: Vec<String> = (0..pads.len())
        .filter(|p| member(nt + nv + nz + p))
        .map(|p| format!("{}.{}", pads[p].refdes, pads[p].pin))
        .collect();
    pads_reached.sort();
    pads_reached.dedup();
    let mut pad_keys: Vec<String> = (0..pads.len())
        .filter(|p| member(nt + nv + nz + p))
        .map(|p| pad_token(pads[p]))
        .collect();
    pad_keys.sort();
    pad_keys.dedup();

    let island_traces: Vec<_> = traces
        .iter()
        .filter(|t| trace_ids.contains(&t.id))
        .collect();
    let island_vias: Vec<_> = vias.iter().filter(|v| via_ids.contains(&v.id)).collect();
    let mut foreign: Vec<String> = all_pads
        .iter()
        .filter(|pad| pad.net.as_deref() != Some(net_name.as_str()))
        .filter(|pad| {
            island_traces.iter().any(|t| trace_touches_pad(t, pad))
                || island_vias.iter().any(|v| end_touches_pad(v.x, v.y, pad))
        })
        .map(|pad| {
            format!(
                "{}.{} ({})",
                pad.refdes,
                pad.pin,
                pad.net.as_deref().unwrap_or("no net")
            )
        })
        .collect();
    foreign.sort();
    foreign.dedup();
    Some(CopperIsland {
        net_name,
        pads_reached,
        pad_keys,
        trace_ids,
        via_ids,
        zone_ids,
        foreign_pads_touched: foreign,
    })
}
