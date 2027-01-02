//! Quantitative PCB placement diagnostics for AI agents and human reviewers.
//!
//! Evaluates placed parts using ground-truth resolved pad coordinates:
//! decoupling proximity, territory coherence/fragmentation, passive satellite
//! distances, ratsnest HPWL & crossings, placement-group spans, and IC
//! cardinal rotation hints.

use crate::board::placement::{board_territories, net_is_gnd};
use crate::board::placement_tools::{is_likely_edge_connector, origin_for_center};
use crate::common::footprint::{
    courtyard_bounds, courtyard_signed_gap, part_world_bbox, resolve_board_pads,
    resolve_part_geometry, resolved_courtyard_corners, BoardPad,
};
use crate::common::geometry::{
    board_outline_polygon, point_in_polygon, segment_polygon_boundary_distance,
    transform_footprint_point,
};
use crate::ComponentFootprint;
use core_rs::{board_part_component_path, Project};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const CANVAS_PER_MM: f64 = 10.0;
const DECOUP_GOOD_MM: f64 = 2.5;
const DECOUP_WARN_MM: f64 = 4.5;
const SATELLITE_WARN_MM: f64 = 5.0;
const COURTYARD_CLEARANCE_WARN_MM: f64 = 0.30;
const EDGE_CLEARANCE_WARN_MM: f64 = 0.50;

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[derive(Debug, Clone, Serialize)]
pub struct PlacementAnalysisSummary {
    pub placed_parts: usize,
    pub locked_parts: usize,
    pub placement_groups_count: usize,
    pub keepouts_count: usize,
    pub total_hpwl_mm: f64,
    pub signal_hpwl_mm: f64,
    pub ratsnest_crossings: usize,
    pub decoupling_caps_checked: usize,
    pub decoupling_caps_warn: usize,
    pub decoupling_caps_far: usize,
    pub worst_decoupling_mm: Option<f64>,
    pub territory_count: usize,
    pub territory_outliers_count: usize,
    pub territory_overlaps_count: usize,
    pub tight_courtyard_pairs_count: usize,
    pub edge_clearance_warnings_count: usize,
    pub parts_outside_outline_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DecouplingCheck {
    pub refdes: String,
    pub part_id: String,
    pub net: String,
    pub target_ic: String,
    pub target_pin: String,
    pub distance_mm: f64,
    pub status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct TerritoryOutlier {
    pub refdes: String,
    pub part_id: String,
    pub distance_from_centroid_mm: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TerritoryMetric {
    pub path: String,
    pub refdes_chain: Vec<String>,
    pub placed: usize,
    pub unplaced: usize,
    pub bbox_mm: Option<[f64; 4]>,
    pub width_mm: Option<f64>,
    pub height_mm: Option<f64>,
    pub centroid_mm: Option<[f64; 2]>,
    pub outliers: Vec<TerritoryOutlier>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TerritoryOverlap {
    pub a: String,
    pub b: String,
    pub overlap_area_mm2: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetHpwlMetric {
    pub net: String,
    pub hpwl_mm: f64,
    pub pad_count: usize,
    pub refdes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SatellitePeer {
    pub net: String,
    pub peer_refdes: String,
    pub peer_pin: String,
    pub distance_mm: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PassiveSatelliteCheck {
    pub refdes: String,
    pub part_id: String,
    pub max_peer_distance_mm: f64,
    pub peers: Vec<SatellitePeer>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlacementGroupMetric {
    pub id: String,
    pub name: String,
    pub member_count: usize,
    pub current_span_mm: f64,
    pub max_span_mm: Option<f64>,
    pub exceeds_limit: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CourtyardGapCheck {
    pub part_a: String,
    pub refdes_a: String,
    pub part_b: String,
    pub refdes_b: String,
    pub gap_mm: f64,
    pub overlap: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartEdgeClearanceCheck {
    pub part_id: String,
    pub refdes: String,
    pub edge_gap_mm: f64,
    pub outside: bool,
    pub edge_connector: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct IcRotationOption {
    pub rotation: f64,
    pub wire_mm: f64,
    pub crossings: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct IcRotationComparison {
    pub refdes: String,
    pub part_id: String,
    pub current_rotation: f64,
    pub best_rotation: f64,
    pub options: Vec<IcRotationOption>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RotationHint {
    pub refdes: String,
    pub part_id: String,
    pub kind: &'static str,
    pub current_rotation: f64,
    pub suggested_rotation: f64,
    pub current_wire_mm: f64,
    pub suggested_wire_mm: f64,
    pub saving_mm: f64,
    pub crossings_saved: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlacementAnalysisReport {
    pub summary: PlacementAnalysisSummary,
    pub decoupling_checks: Vec<DecouplingCheck>,
    pub territories: Vec<TerritoryMetric>,
    pub territory_overlaps: Vec<TerritoryOverlap>,
    pub longest_nets: Vec<NetHpwlMetric>,
    pub distant_satellites: Vec<PassiveSatelliteCheck>,
    pub placement_groups: Vec<PlacementGroupMetric>,
    pub tight_courtyard_pairs: Vec<CourtyardGapCheck>,
    pub edge_clearances: Vec<PartEdgeClearanceCheck>,
    pub rotation_hints: Vec<RotationHint>,
    pub ic_rotation_comparisons: Vec<IcRotationComparison>,
}

fn seg_crosses(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    const EPS: f64 = 1e-4;
    let same = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < EPS && (p.1 - q.1).abs() < EPS;
    if same(a, c) || same(a, d) || same(b, c) || same(b, d) {
        return false;
    }
    if a.0.max(b.0) < c.0.min(d.0) - EPS
        || c.0.max(d.0) < a.0.min(b.0) - EPS
        || a.1.max(b.1) < c.1.min(d.1) - EPS
        || c.1.max(d.1) < a.1.min(b.1) - EPS
    {
        return false;
    }
    let cross = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let o1 = cross(a, b, c);
    let o2 = cross(a, b, d);
    let o3 = cross(c, d, a);
    let o4 = cross(c, d, b);
    ((o1 > EPS && o2 < -EPS) || (o1 < -EPS && o2 > EPS))
        && ((o3 > EPS && o4 < -EPS) || (o3 < -EPS && o4 > EPS))
}

/// Prim MST edges over a net's pads (used for compact ratsnest crossing estimate).
fn mst_edges(pts: &[(f64, f64)]) -> Vec<((f64, f64), (f64, f64))> {
    let n = pts.len();
    if n < 2 {
        return Vec::new();
    }
    let mut in_tree = vec![false; n];
    let mut min_dist = vec![f64::INFINITY; n];
    let mut parent = vec![0usize; n];
    in_tree[0] = true;
    for j in 1..n {
        min_dist[j] = (pts[0].0 - pts[j].0).hypot(pts[0].1 - pts[j].1);
    }
    let mut edges = Vec::with_capacity(n - 1);
    for _ in 1..n {
        let mut best = None;
        for j in 0..n {
            if !in_tree[j] && best.is_none_or(|(_, d)| min_dist[j] < d) {
                best = Some((j, min_dist[j]));
            }
        }
        let Some((u, _)) = best else {
            break;
        };
        in_tree[u] = true;
        edges.push((pts[parent[u]], pts[u]));
        for j in 0..n {
            if !in_tree[j] {
                let d = (pts[u].0 - pts[j].0).hypot(pts[u].1 - pts[j].1);
                if d < min_dist[j] {
                    min_dist[j] = d;
                    parent[j] = u;
                }
            }
        }
    }
    edges
}

fn refdes_prefix(refdes: &str) -> String {
    refdes
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase()
}

pub(crate) fn net_is_power(name: &str) -> bool {
    if net_is_gnd(name) {
        return true;
    }
    let u = name.to_ascii_uppercase();
    u.starts_with('+')
        || u.starts_with("VCC")
        || u.starts_with("VDD")
        || u.starts_with("VBUS")
        || u.starts_with("VIN")
        || u.starts_with("VOUT")
        || u.starts_with("VBAT")
        || u.starts_with("VREG")
        || u.starts_with("VTARG")
        || u.starts_with("AVDD")
        || u.starts_with("DVDD")
        || u.starts_with("IOVDD")
        || u == "3V3"
        || u == "5V"
        || u == "12V"
        || u == "1V8"
        || u == "1V1"
}

pub fn analyze_board_placement(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> PlacementAnalysisReport {
    let pads = resolve_board_pads(project, library);

    // Map component_path -> BoardPart index, refdes -> part_id, etc.
    let mut part_by_path: HashMap<String, usize> = HashMap::new();
    let mut part_by_id: HashMap<&str, usize> = HashMap::new();
    let mut part_centers_mm: HashMap<usize, (f64, f64)> = HashMap::new();
    for (idx, part) in project.board.parts.iter().enumerate() {
        part_by_id.insert(part.id.as_str(), idx);
        if let Ok(path) = board_part_component_path(part) {
            part_by_path.insert(path.to_string(), idx);
        }
        if let Some((x0, y0, x1, y1)) = part_world_bbox(part, library) {
            part_centers_mm.insert(
                idx,
                (
                    (x0 + x1) / (2.0 * CANVAS_PER_MM),
                    (y0 + y1) / (2.0 * CANVAS_PER_MM),
                ),
            );
        } else {
            part_centers_mm.insert(idx, (part.x / CANVAS_PER_MM, part.y / CANVAS_PER_MM));
        }
    }

    // Group pads by component_path (fallback refdes) and by net.
    let pad_owner_key = |p: &BoardPad| -> String {
        p.component_path
            .clone()
            .unwrap_or_else(|| format!("ref:{}", p.refdes))
    };
    let mut pads_by_part: HashMap<String, Vec<&BoardPad>> = HashMap::new();
    let mut pads_by_net: BTreeMap<String, Vec<&BoardPad>> = BTreeMap::new();
    for pad in &pads {
        pads_by_part.entry(pad_owner_key(pad)).or_default().push(pad);
        if let Some(net) = &pad.net {
            if !net.is_empty() {
                pads_by_net.entry(net.clone()).or_default().push(pad);
            }
        }
    }

    // Territory membership map: component_path -> territory_path
    let territory_dtos = board_territories(project);
    let mut territory_of_path: HashMap<String, String> = HashMap::new();
    for t in &territory_dtos {
        for member in &t.territory.member_component_paths {
            territory_of_path.insert(member.to_string(), t.territory.path.clone());
        }
    }

    // 1. Net HPWL + ratsnest crossings (signal nets only, skip high-fanout power rails > 10 pads for crossings)
    let mut total_hpwl_mm = 0.0_f64;
    let mut signal_hpwl_mm = 0.0_f64;
    let mut net_metrics: Vec<NetHpwlMetric> = Vec::new();
    type SignalEdge = (String, (f64, f64), (f64, f64));
    let mut signal_edges: Vec<SignalEdge> = Vec::new();

    for (net, net_pads) in &pads_by_net {
        if net_pads.len() < 2 {
            continue;
        }
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut refdes_set = BTreeSet::new();
        for p in net_pads {
            min_x = min_x.min(p.cx);
            max_x = max_x.max(p.cx);
            min_y = min_y.min(p.cy);
            max_y = max_y.max(p.cy);
            refdes_set.insert(p.refdes.clone());
        }
        let hpwl_mm = ((max_x - min_x) + (max_y - min_y)) / CANVAS_PER_MM;
        total_hpwl_mm += hpwl_mm;
        if !net_is_gnd(net) {
            signal_hpwl_mm += hpwl_mm;
            net_metrics.push(NetHpwlMetric {
                net: net.clone(),
                hpwl_mm: round1(hpwl_mm),
                pad_count: net_pads.len(),
                refdes: refdes_set.into_iter().take(8).collect(),
            });
            // Only count crossings on point-to-point / low-fanout signal nets (not global rails)
            if net_pads.len() <= 8 {
                let pts: Vec<(f64, f64)> = net_pads
                    .iter()
                    .map(|p| (p.cx / CANVAS_PER_MM, p.cy / CANVAS_PER_MM))
                    .collect();
                for e in mst_edges(&pts) {
                    signal_edges.push((net.clone(), e.0, e.1));
                }
            }
        }
    }
    net_metrics.sort_by(|a, b| {
        b.hpwl_mm
            .partial_cmp(&a.hpwl_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.net.cmp(&b.net))
    });
    let longest_nets: Vec<NetHpwlMetric> = net_metrics.into_iter().take(12).collect();

    let mut ratsnest_crossings = 0usize;
    let edge_cap = signal_edges.len().min(300);
    for i in 0..edge_cap {
        for j in (i + 1)..edge_cap {
            if seg_crosses(
                signal_edges[i].1,
                signal_edges[i].2,
                signal_edges[j].1,
                signal_edges[j].2,
            ) {
                ratsnest_crossings += 1;
            }
        }
    }

    // Identify multi-pin ICs (non-connector, >= 3 pads)
    let is_ic_owner = |_owner: &str, owner_pads: &[&BoardPad]| -> bool {
        if owner_pads.len() < 3 {
            return false;
        }
        let pfx = refdes_prefix(&owner_pads[0].refdes);
        matches!(pfx.as_str(), "U" | "IC" | "Q" | "VR" | "REG")
            || (!matches!(pfx.as_str(), "J" | "P" | "CN" | "H" | "TP" | "SW" | "S" | "MH")
                && owner_pads.len() >= 4
                && !matches!(pfx.as_str(), "Y" | "X"))
    };

    let ic_owners: BTreeSet<String> = pads_by_part
        .iter()
        .filter(|(owner, owner_pads)| is_ic_owner(owner, owner_pads))
        .map(|(owner, _)| owner.clone())
        .collect();

    // 2. Decoupling capacitor proximity check
    let mut decoupling_checks: Vec<DecouplingCheck> = Vec::new();
    for (owner, cap_pads) in &pads_by_part {
        if cap_pads.is_empty() || refdes_prefix(&cap_pads[0].refdes) != "C" {
            continue;
        }
        let nets: BTreeSet<&str> = cap_pads
            .iter()
            .filter_map(|p| p.net.as_deref())
            .filter(|n| !n.is_empty())
            .collect();
        if nets.len() != 2 {
            continue;
        }
        let mut gnd_present = false;
        let mut pwr_net = None;
        for n in nets {
            if net_is_gnd(n) {
                gnd_present = true;
            } else {
                pwr_net = Some(n);
            }
        }
        let (true, Some(pwr_net)) = (gnd_present, pwr_net) else {
            continue;
        };
        let Some(cap_pwr_pad) = cap_pads
            .iter()
            .find(|p| p.net.as_deref() == Some(pwr_net))
        else {
            continue;
        };
        let cap_territory = territory_of_path.get(owner);
        let Some(net_pads) = pads_by_net.get(pwr_net) else {
            continue;
        };
        // Skip crystal load capacitors (caps sharing their non-GND net with a crystal Y*/X*).
        if net_pads
            .iter()
            .any(|peer| matches!(refdes_prefix(&peer.refdes).as_str(), "Y" | "X"))
        {
            continue;
        }

        // Find nearest IC pad on this net (preferring same territory if any IC exists in same territory).
        let mut best_same_terr: Option<(f64, &BoardPad)> = None;
        let mut best_any: Option<(f64, &BoardPad)> = None;
        for peer in net_pads {
            let peer_owner = pad_owner_key(peer);
            if peer_owner == *owner || !ic_owners.contains(&peer_owner) {
                continue;
            }
            let d_mm = (cap_pwr_pad.cx - peer.cx).hypot(cap_pwr_pad.cy - peer.cy) / CANVAS_PER_MM;
            if best_any.is_none_or(|(bd, _)| d_mm < bd) {
                best_any = Some((d_mm, peer));
            }
            if cap_territory.is_some() && territory_of_path.get(&peer_owner) == cap_territory
                && best_same_terr.is_none_or(|(bd, _)| d_mm < bd)
            {
                best_same_terr = Some((d_mm, peer));
            }
        }
        // Only prefer same-territory IC when it's reasonably close to overall nearest,
        // otherwise pick true nearest IC pad on that rail.
        let chosen = match (best_same_terr, best_any) {
            (Some((ds, ps)), Some((da, pa))) => {
                if ds <= da * 1.5 + 2.0 {
                    Some((ds, ps))
                } else {
                    Some((da, pa))
                }
            }
            (Some(s), None) => Some(s),
            (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        if let Some((d_mm, peer)) = chosen {
            let status = if d_mm <= DECOUP_GOOD_MM {
                "good"
            } else if d_mm <= DECOUP_WARN_MM {
                "warn"
            } else {
                "far"
            };
            let part_id = part_by_path
                .get(owner)
                .map(|&idx| project.board.parts[idx].id.clone())
                .unwrap_or_else(|| cap_pads[0].refdes.clone());
            decoupling_checks.push(DecouplingCheck {
                refdes: cap_pads[0].refdes.clone(),
                part_id,
                net: pwr_net.to_string(),
                target_ic: peer.refdes.clone(),
                target_pin: peer.pin.clone(),
                distance_mm: round1(d_mm),
                status,
            });
        }
    }
    decoupling_checks.sort_by(|a, b| {
        b.distance_mm
            .partial_cmp(&a.distance_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.refdes.cmp(&b.refdes))
    });

    // 3. Passive satellites (R, L, Y, X, D) whose connected non-GND peer is far
    let mut distant_satellites: Vec<PassiveSatelliteCheck> = Vec::new();
    for (owner, part_pads) in &pads_by_part {
        if part_pads.is_empty() {
            continue;
        }
        let pfx = refdes_prefix(&part_pads[0].refdes);
        if !matches!(pfx.as_str(), "R" | "L" | "Y" | "X" | "D" | "FB") {
            continue;
        }
        let mut peers: Vec<SatellitePeer> = Vec::new();
        let mut seen_nets: BTreeSet<String> = BTreeSet::new();
        for p in part_pads {
            let Some(net) = &p.net else { continue };
            if net.is_empty() || net_is_gnd(net) || !seen_nets.insert(net.clone()) {
                continue;
            }
            let Some(net_pads) = pads_by_net.get(net) else {
                continue;
            };
            let mut nearest: Option<(f64, &BoardPad)> = None;
            for q in net_pads {
                if pad_owner_key(q) == *owner {
                    continue;
                }
                let d_mm = (p.cx - q.cx).hypot(p.cy - q.cy) / CANVAS_PER_MM;
                if nearest.is_none_or(|(bd, _)| d_mm < bd) {
                    nearest = Some((d_mm, q));
                }
            }
            if let Some((d_mm, q)) = nearest {
                peers.push(SatellitePeer {
                    net: net.clone(),
                    peer_refdes: q.refdes.clone(),
                    peer_pin: q.pin.clone(),
                    distance_mm: round1(d_mm),
                });
            }
        }
        let max_peer = peers
            .iter()
            .map(|p| p.distance_mm)
            .fold(0.0_f64, f64::max);
        if max_peer > SATELLITE_WARN_MM {
            let part_id = part_by_path
                .get(owner)
                .map(|&idx| project.board.parts[idx].id.clone())
                .unwrap_or_else(|| part_pads[0].refdes.clone());
            distant_satellites.push(PassiveSatelliteCheck {
                refdes: part_pads[0].refdes.clone(),
                part_id,
                max_peer_distance_mm: round1(max_peer),
                peers,
            });
        }
    }
    distant_satellites.sort_by(|a, b| {
        b.max_peer_distance_mm
            .partial_cmp(&a.max_peer_distance_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.refdes.cmp(&b.refdes))
    });
    distant_satellites.truncate(15);

    // 4. Territory coherence, bounding boxes, outliers, and overlaps
    struct TerritoryMember {
        refdes: String,
        part_id: String,
        center: (f64, f64),
        bbox: [f64; 4],
    }
    let mut territories: Vec<TerritoryMetric> = Vec::new();
    let mut territory_boxes: Vec<(String, [f64; 4])> = Vec::new();
    for dto in &territory_dtos {
        let mut members: Vec<TerritoryMember> = Vec::new();
        for member_path in &dto.territory.member_component_paths {
            let key = member_path.to_string();
            let Some(&idx) = part_by_path.get(&key) else {
                continue;
            };
            let part = &project.board.parts[idx];
            let center = part_centers_mm
                .get(&idx)
                .copied()
                .unwrap_or((part.x / CANVAS_PER_MM, part.y / CANVAS_PER_MM));
            let bbox = part_world_bbox(part, library)
                .map(|(x0, y0, x1, y1)| {
                    [
                        x0 / CANVAS_PER_MM,
                        y0 / CANVAS_PER_MM,
                        x1 / CANVAS_PER_MM,
                        y1 / CANVAS_PER_MM,
                    ]
                })
                .unwrap_or([center.0, center.1, center.0, center.1]);
            members.push(TerritoryMember {
                refdes: part.refdes.clone(),
                part_id: part.id.clone(),
                center,
                bbox,
            });
        }

        if members.is_empty() {
            territories.push(TerritoryMetric {
                path: dto.territory.path.clone(),
                refdes_chain: dto.territory.refdes_chain.clone(),
                placed: dto.placed,
                unplaced: dto.unplaced,
                bbox_mm: None,
                width_mm: None,
                height_mm: None,
                centroid_mm: None,
                outliers: Vec::new(),
            });
            continue;
        }

        let mut x0 = f64::INFINITY;
        let mut y0 = f64::INFINITY;
        let mut x1 = f64::NEG_INFINITY;
        let mut y1 = f64::NEG_INFINITY;
        let mut sx = 0.0_f64;
        let mut sy = 0.0_f64;
        for m in &members {
            x0 = x0.min(m.bbox[0]);
            y0 = y0.min(m.bbox[1]);
            x1 = x1.max(m.bbox[2]);
            y1 = y1.max(m.bbox[3]);
            sx += m.center.0;
            sy += m.center.1;
        }
        let n = members.len() as f64;
        let centroid = (sx / n, sy / n);
        let mut dists: Vec<f64> = members
            .iter()
            .map(|m| (m.center.0 - centroid.0).hypot(m.center.1 - centroid.1))
            .collect();
        dists.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = dists[dists.len() / 2];
        let outlier_threshold = (median * 1.8).max(15.0);
        let mut outliers: Vec<TerritoryOutlier> = members
            .iter()
            .filter_map(|m| {
                let d = (m.center.0 - centroid.0).hypot(m.center.1 - centroid.1);
                (d > outlier_threshold).then_some(TerritoryOutlier {
                    refdes: m.refdes.clone(),
                    part_id: m.part_id.clone(),
                    distance_from_centroid_mm: round1(d),
                })
            })
            .collect();
        outliers.sort_by(|a, b| {
            b.distance_from_centroid_mm
                .partial_cmp(&a.distance_from_centroid_mm)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let bbox_mm = [round1(x0), round1(y0), round1(x1), round1(y1)];
        territory_boxes.push((dto.territory.path.clone(), [x0, y0, x1, y1]));
        territories.push(TerritoryMetric {
            path: dto.territory.path.clone(),
            refdes_chain: dto.territory.refdes_chain.clone(),
            placed: dto.placed,
            unplaced: dto.unplaced,
            bbox_mm: Some(bbox_mm),
            width_mm: Some(round1(x1 - x0)),
            height_mm: Some(round1(y1 - y0)),
            centroid_mm: Some([round1(centroid.0), round1(centroid.1)]),
            outliers,
        });
    }

    let mut territory_overlaps: Vec<TerritoryOverlap> = Vec::new();
    for i in 0..territory_boxes.len() {
        for j in (i + 1)..territory_boxes.len() {
            let (ref a_path, a) = territory_boxes[i];
            let (ref b_path, b) = territory_boxes[j];
            let ow = a[2].min(b[2]) - a[0].max(b[0]);
            let oh = a[3].min(b[3]) - a[1].max(b[1]);
            if ow > 0.0 && oh > 0.0 {
                let area = ow * oh;
                if area > 2.0 {
                    territory_overlaps.push(TerritoryOverlap {
                        a: a_path.clone(),
                        b: b_path.clone(),
                        overlap_area_mm2: round1(area),
                    });
                }
            }
        }
    }

    // 5. Placement group spans
    let mut placement_groups: Vec<PlacementGroupMetric> = Vec::new();
    for group in &project.board.placement_groups {
        let centers: Vec<(f64, f64)> = group
            .part_ids
            .iter()
            .filter_map(|pid| part_by_id.get(pid.as_str()).and_then(|idx| part_centers_mm.get(idx)).copied())
            .collect();
        let mut span = 0.0_f64;
        for i in 0..centers.len() {
            for j in (i + 1)..centers.len() {
                span = span.max((centers[i].0 - centers[j].0).hypot(centers[i].1 - centers[j].1));
            }
        }
        let exceeds = group.max_span_mm.is_some_and(|limit| span > limit + 1e-6);
        placement_groups.push(PlacementGroupMetric {
            id: group.id.clone(),
            name: group.name.clone(),
            member_count: group.part_ids.len(),
            current_span_mm: round1(span),
            max_span_mm: group.max_span_mm.map(round2),
            exceeds_limit: exceeds,
        });
    }

    // 6. Tight courtyard spacing (< 0.30 mm) and board outline / chamfer clearance checks (< 0.50 mm)
    type ResolvedCourtyard<'a> = (&'a core_rs::BoardPart, bool, [(f64, f64); 4], (f64, f64, f64, f64));
    let resolved_courtyards: Vec<ResolvedCourtyard<'_>> =
        project
            .board
            .parts
            .iter()
            .filter_map(|p| {
                let geom = resolve_part_geometry(&p.footprint_ref, library)?;
                let through = geom.pads.iter().any(|pad| pad.plated);
                let corners = resolved_courtyard_corners(p, &geom);
                let bounds = courtyard_bounds(&corners);
                Some((p, through, corners, bounds))
            })
            .collect();

    let mut tight_courtyard_pairs: Vec<CourtyardGapCheck> = Vec::new();
    let warn_canvas = COURTYARD_CLEARANCE_WARN_MM * CANVAS_PER_MM;
    for i in 0..resolved_courtyards.len() {
        for j in (i + 1)..resolved_courtyards.len() {
            let (pa, through_a, corners_a, ba) = &resolved_courtyards[i];
            let (pb, through_b, corners_b, bb) = &resolved_courtyards[j];
            if pa.layer != pb.layer && !through_a && !through_b {
                continue;
            }
            if ba.2 + warn_canvas < bb.0
                || bb.2 + warn_canvas < ba.0
                || ba.3 + warn_canvas < bb.1
                || bb.3 + warn_canvas < ba.1
            {
                continue;
            }
            let gap_mm = courtyard_signed_gap(corners_a, corners_b) / CANVAS_PER_MM;
            if gap_mm < COURTYARD_CLEARANCE_WARN_MM - 1e-4 {
                tight_courtyard_pairs.push(CourtyardGapCheck {
                    part_a: pa.id.clone(),
                    refdes_a: pa.refdes.clone(),
                    part_b: pb.id.clone(),
                    refdes_b: pb.refdes.clone(),
                    gap_mm: round2(gap_mm),
                    overlap: gap_mm < -1e-4,
                });
            }
        }
    }
    tight_courtyard_pairs.sort_by(|a, b| {
        a.gap_mm
            .total_cmp(&b.gap_mm)
            .then_with(|| a.refdes_a.cmp(&b.refdes_a))
            .then_with(|| a.refdes_b.cmp(&b.refdes_b))
    });
    let tight_courtyard_pairs_count = tight_courtyard_pairs.len();
    tight_courtyard_pairs.truncate(50);

    let mut edge_clearances: Vec<PartEdgeClearanceCheck> = Vec::new();
    if let Some(poly) = board_outline_polygon(&project.board) {
        for (part, _, corners, _) in &resolved_courtyards {
            let outside = !corners
                .iter()
                .all(|&(x, y)| point_in_polygon(x, y, &poly));
            let mut min_dist = f64::INFINITY;
            for i in 0..4 {
                let d = segment_polygon_boundary_distance(corners[i], corners[(i + 1) % 4], &poly);
                min_dist = min_dist.min(d);
            }
            let gap_mm = if outside { -min_dist } else { min_dist } / CANVAS_PER_MM;
            if outside || gap_mm < EDGE_CLEARANCE_WARN_MM - 1e-4 {
                edge_clearances.push(PartEdgeClearanceCheck {
                    part_id: part.id.clone(),
                    refdes: part.refdes.clone(),
                    edge_gap_mm: round2(gap_mm),
                    outside,
                    edge_connector: is_likely_edge_connector(part),
                });
            }
        }
    }
    edge_clearances.sort_by(|a, b| {
        a.edge_gap_mm
            .total_cmp(&b.edge_gap_mm)
            .then_with(|| a.refdes.cmp(&b.refdes))
    });
    let edge_clearance_warnings_count = edge_clearances
        .iter()
        .filter(|e| !e.edge_connector)
        .count();
    let parts_outside_outline_count = edge_clearances
        .iter()
        .filter(|e| e.outside && !e.edge_connector)
        .count();

    // 7. Cardinal rotation hints & 4-way IC comparisons (including crossing deltas) + 2-pin passive 180° hints
    let mut rotation_hints: Vec<RotationHint> = Vec::new();
    let mut ic_rotation_comparisons: Vec<IcRotationComparison> = Vec::new();

    for part in &project.board.parts {
        let Ok(cpath) = board_part_component_path(part) else {
            continue;
        };
        let owner = cpath.to_string();
        let Some(owner_pads) = pads_by_part.get(&owner) else {
            continue;
        };
        let Some(geom) = resolve_part_geometry(&part.footprint_ref, library) else {
            continue;
        };
        let Some((bx0, by0, bx1, by1)) = part_world_bbox(part, library) else {
            continue;
        };
        let body_cx = (bx0 + bx1) / 2.0;
        let body_cy = (by0 + by1) / 2.0;

        let is_ic = ic_owners.contains(&owner) && owner_pads.len() >= 4;
        let pfx = refdes_prefix(&part.refdes);
        let is_two_pin_passive = !is_ic
            && owner_pads.len() == 2
            && matches!(pfx.as_str(), "R" | "C" | "L" | "D" | "FB");
        if !is_ic && !is_two_pin_passive {
            continue;
        }

        type PinTargets = (String, String, Vec<(f64, f64)>);
        let mut pin_targets: Vec<PinTargets> = Vec::new();
        let mut owned_nets: BTreeSet<String> = BTreeSet::new();
        for p in owner_pads {
            let Some(net) = &p.net else { continue };
            if net.is_empty() || net_is_power(net) {
                continue;
            }
            let Some(net_pads) = pads_by_net.get(net) else {
                continue;
            };
            if net_pads.len() > 8 {
                continue;
            }
            let targets: Vec<(f64, f64)> = net_pads
                .iter()
                .filter(|q| pad_owner_key(q) != owner)
                .map(|q| (q.cx, q.cy))
                .collect();
            if !targets.is_empty() {
                owned_nets.insert(net.clone());
                pin_targets.push((p.pin.clone(), net.clone(), targets));
            }
        }
        if is_ic && pin_targets.len() < 2 {
            continue;
        }
        if is_two_pin_passive && pin_targets.is_empty() {
            continue;
        }

        let external_edges: Vec<((f64, f64), (f64, f64))> = signal_edges
            .iter()
            .take(edge_cap)
            .filter(|(net, _, _)| !owned_nets.contains(net))
            .map(|(_, a, b)| (*a, *b))
            .collect();

        let eval_rot = |rot: f64| -> (f64, usize) {
            let (ox, oy) = origin_for_center(part, Some(&geom), rot, part.flipped, body_cx, body_cy);
            let mut total = 0.0_f64;
            let mut local_edges: Vec<((f64, f64), (f64, f64))> = Vec::new();
            for (pin, _, targets) in &pin_targets {
                let Some(pad) = geom.pads.iter().find(|gp| gp.pin.trim() == pin.trim()) else {
                    continue;
                };
                let (lx, ly) = transform_footprint_point(
                    geom.width,
                    geom.height,
                    rot,
                    part.flipped,
                    pad.cx,
                    pad.cy,
                );
                let px = ox + lx;
                let py = oy + ly;
                if let Some(&(tx, ty)) = targets.iter().min_by(|a, b| {
                    let da = (px - a.0).hypot(py - a.1);
                    let db = (px - b.0).hypot(py - b.1);
                    da.total_cmp(&db)
                }) {
                    total += ((px - tx).abs() + (py - ty).abs()) / CANVAS_PER_MM;
                    local_edges.push((
                        (px / CANVAS_PER_MM, py / CANVAS_PER_MM),
                        (tx / CANVAS_PER_MM, ty / CANVAS_PER_MM),
                    ));
                }
            }
            let mut crossings = 0usize;
            for i in 0..local_edges.len() {
                for j in (i + 1)..local_edges.len() {
                    if seg_crosses(
                        local_edges[i].0,
                        local_edges[i].1,
                        local_edges[j].0,
                        local_edges[j].1,
                    ) {
                        crossings += 1;
                    }
                }
                for &(ea, eb) in &external_edges {
                    if seg_crosses(local_edges[i].0, local_edges[i].1, ea, eb) {
                        crossings += 1;
                    }
                }
            }
            (total, crossings)
        };

        let cur_rot = part.rotation.rem_euclid(360.0);
        let (cur_cost, cur_crossings) = eval_rot(cur_rot);
        let candidates: Vec<f64> = if is_ic {
            vec![0.0, 90.0, 180.0, 270.0]
        } else {
            vec![(cur_rot + 180.0).rem_euclid(360.0)]
        };

        let mut options: Vec<IcRotationOption> = Vec::new();
        if is_ic {
            options.push(IcRotationOption {
                rotation: cur_rot,
                wire_mm: round1(cur_cost),
                crossings: cur_crossings,
            });
        }

        let mut best_rot = cur_rot;
        let mut best_cost = cur_cost;
        let mut best_crossings = cur_crossings;
        let mut best_score = cur_cost + (cur_crossings as f64) * 3.0;
        for cand in candidates {
            if (cand - cur_rot).abs() < 1e-3 {
                continue;
            }
            let (c_cost, c_cross) = eval_rot(cand);
            if is_ic {
                options.push(IcRotationOption {
                    rotation: cand,
                    wire_mm: round1(c_cost),
                    crossings: c_cross,
                });
            }
            let c_score = c_cost + (c_cross as f64) * 3.0;
            if c_score < best_score - 1e-6 {
                best_score = c_score;
                best_cost = c_cost;
                best_rot = cand;
                best_crossings = c_cross;
            }
        }

        if is_ic {
            options.sort_by(|a, b| a.rotation.total_cmp(&b.rotation));
            ic_rotation_comparisons.push(IcRotationComparison {
                refdes: part.refdes.clone(),
                part_id: part.id.clone(),
                current_rotation: cur_rot,
                best_rotation: best_rot,
                options,
            });
        }

        let saving = cur_cost - best_cost;
        let crossings_saved = cur_crossings as i32 - best_crossings as i32;
        let emit = if is_ic {
            crossings_saved >= 2
                || (saving >= 2.0 && cur_cost > 1e-6 && saving / cur_cost >= 0.10)
        } else {
            crossings_saved >= 1 || (saving >= 1.5 && crossings_saved >= 0)
        };
        if emit && (best_rot - cur_rot).abs() >= 1e-3 {
            rotation_hints.push(RotationHint {
                refdes: part.refdes.clone(),
                part_id: part.id.clone(),
                kind: if is_ic { "ic" } else { "passive" },
                current_rotation: cur_rot,
                suggested_rotation: best_rot,
                current_wire_mm: round1(cur_cost),
                suggested_wire_mm: round1(best_cost),
                saving_mm: round1(saving),
                crossings_saved,
            });
        }
    }
    rotation_hints.sort_by(|a, b| {
        b.crossings_saved
            .cmp(&a.crossings_saved)
            .then_with(|| b.saving_mm.total_cmp(&a.saving_mm))
    });

    let decoupling_caps_warn = decoupling_checks
        .iter()
        .filter(|c| c.status == "warn")
        .count();
    let decoupling_caps_far = decoupling_checks
        .iter()
        .filter(|c| c.status == "far")
        .count();
    let worst_decoupling_mm = decoupling_checks.first().map(|c| c.distance_mm);
    let territory_outliers_count = territories.iter().map(|t| t.outliers.len()).sum();

    PlacementAnalysisReport {
        summary: PlacementAnalysisSummary {
            placed_parts: project.board.parts.len(),
            locked_parts: project
                .board
                .parts
                .iter()
                .filter(|p| p.lock.is_some())
                .count(),
            placement_groups_count: project.board.placement_groups.len(),
            keepouts_count: project.board.keepouts.len(),
            total_hpwl_mm: round1(total_hpwl_mm),
            signal_hpwl_mm: round1(signal_hpwl_mm),
            ratsnest_crossings,
            decoupling_caps_checked: decoupling_checks.len(),
            decoupling_caps_warn,
            decoupling_caps_far,
            worst_decoupling_mm,
            territory_count: territories.len(),
            territory_outliers_count,
            territory_overlaps_count: territory_overlaps.len(),
            tight_courtyard_pairs_count,
            edge_clearance_warnings_count,
            parts_outside_outline_count,
        },
        decoupling_checks,
        territories,
        territory_overlaps,
        longest_nets,
        distant_satellites,
        placement_groups,
        tight_courtyard_pairs,
        edge_clearances,
        rotation_hints,
        ic_rotation_comparisons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FootprintBody, FootprintModel, FootprintPad};
    use core_rs::{BoardPart, Component, Net};

    fn make_fp(name: &str, w: f64, h: f64, pads: Vec<(&str, f64, f64)>) -> ComponentFootprint {
        ComponentFootprint {
            id: name.to_string(),
            footprint_ref: Some(name.to_string()),
            footprint_model: Some(FootprintModel {
                width: w,
                height: h,
                body: FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: w,
                    height: h,
                    round: None,
                },
                pads: pads
                    .into_iter()
                    .map(|(pin, x, y)| FootprintPad {
                        pin: pin.to_string(),
                        x,
                        y,
                        width: 6.0,
                        height: 6.0,
                        round: Some(false),
                        shape: None,
                        angle: Some(0.0),
                        roundrect_rratio: None,
                        plated_through: Some(false),
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    })
                    .collect(),
                silk: Vec::new(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn flags_far_decoupling_cap_and_suggests_ic_rotation() {
        let mut lib = HashMap::new();
        // 6-pin IC: pins 1-3 on left (x=5), pins 4-6 on right (x=55)
        lib.insert(
            "ic6".to_string(),
            make_fp(
                "ic6",
                60.0,
                40.0,
                vec![
                    ("1", 5.0, 10.0),
                    ("2", 5.0, 20.0),
                    ("3", 5.0, 30.0),
                    ("4", 55.0, 10.0),
                    ("5", 55.0, 20.0),
                    ("6", 55.0, 30.0),
                ],
            ),
        );
        lib.insert(
            "c0603".to_string(),
            make_fp("c0603", 16.0, 8.0, vec![("1", 3.0, 4.0), ("2", 13.0, 4.0)]),
        );
        lib.insert(
            "r0603".to_string(),
            make_fp("r0603", 16.0, 8.0, vec![("1", 3.0, 4.0), ("2", 13.0, 4.0)]),
        );

        let mut project = Project::new("placement-analysis-test");
        project.schematic.components = vec![
            Component {
                id: "u1".into(),
                refdes: "U1".into(),
                value: "IC".into(),
                footprint_ref: Some("ic6".into()),
                symbol_ref: None,
            },
            Component {
                id: "c1".into(),
                refdes: "C1".into(),
                value: "100nF".into(),
                footprint_ref: Some("c0603".into()),
                symbol_ref: None,
            },
            Component {
                id: "r1".into(),
                refdes: "R1".into(),
                value: "10k".into(),
                footprint_ref: Some("r0603".into()),
                symbol_ref: None,
            },
            Component {
                id: "r2".into(),
                refdes: "R2".into(),
                value: "10k".into(),
                footprint_ref: Some("r0603".into()),
                symbol_ref: None,
            },
        ];
        // U1 pins 1,2 are on the LEFT, but R1 & R2 sit far to the RIGHT → rotating U1 by 180° saves wire!
        project.schematic.nets = vec![
            Net {
                name: "+3V3".into(),
                pins: vec!["u1:3".into(), "c1:1".into()],
            },
            Net {
                name: "GND".into(),
                pins: vec!["u1:6".into(), "c1:2".into(), "r1:2".into(), "r2:2".into()],
            },
            Net {
                name: "SIG_A".into(),
                pins: vec!["u1:1".into(), "r1:1".into()],
            },
            Net {
                name: "SIG_B".into(),
                pins: vec!["u1:2".into(), "r2:1".into()],
            },
        ];
        project.board.parts = vec![
            BoardPart {
                id: "p-u1".into(),
                component_id: "u1".into(),
                component_path: None,
                source_key: None,
                refdes: "U1".into(),
                footprint_ref: "ic6".into(),
                x: 100.0,
                y: 100.0,
                rotation: 0.0,
                layer: "front".into(),
                flipped: false,
                lock: None,
            },
            // C1 placed 8.5 mm away from U1.3
            BoardPart {
                id: "p-c1".into(),
                component_id: "c1".into(),
                component_path: None,
                source_key: None,
                refdes: "C1".into(),
                footprint_ref: "c0603".into(),
                x: 20.0,
                y: 126.0,
                rotation: 0.0,
                layer: "front".into(),
                flipped: false,
                lock: None,
            },
            // R1 & R2 to the right of U1
            BoardPart {
                id: "p-r1".into(),
                component_id: "r1".into(),
                component_path: None,
                source_key: None,
                refdes: "R1".into(),
                footprint_ref: "r0603".into(),
                x: 220.0,
                y: 105.0,
                rotation: 0.0,
                layer: "front".into(),
                flipped: false,
                lock: None,
            },
            BoardPart {
                id: "p-r2".into(),
                component_id: "r2".into(),
                component_path: None,
                source_key: None,
                refdes: "R2".into(),
                footprint_ref: "r0603".into(),
                x: 220.0,
                y: 120.0,
                rotation: 0.0,
                layer: "front".into(),
                flipped: false,
                lock: None,
            },
        ];

        let report = analyze_board_placement(&project, &lib);
        assert_eq!(report.summary.decoupling_caps_checked, 1);
        assert_eq!(report.summary.decoupling_caps_far, 1);
        assert_eq!(report.decoupling_checks[0].refdes, "C1");
        assert_eq!(report.decoupling_checks[0].target_ic, "U1");
        assert_eq!(report.decoupling_checks[0].status, "far");
        assert!(report.decoupling_checks[0].distance_mm > 7.5);
        assert_eq!(report.rotation_hints.len(), 1);
        assert_eq!(report.rotation_hints[0].refdes, "U1");
        assert_eq!(report.rotation_hints[0].suggested_rotation, 180.0);
        assert!(report.rotation_hints[0].saving_mm >= 6.0);
        assert_eq!(report.ic_rotation_comparisons.len(), 1);
        assert_eq!(report.ic_rotation_comparisons[0].options.len(), 4);
    }

    #[test]
    fn reports_tight_courtyards_chamfer_edges_and_passive_flip_crossings() {
        use core_rs::{BoardOutline, OutlineCorner, OutlineVertex};
        let mut lib = HashMap::new();
        lib.insert(
            "r2".into(),
            make_fp("r2", 20.0, 10.0, vec![("1", 2.0, 2.0), ("2", 12.0, 2.0)]),
        );
        let mut p = Project::new("tight-edge-passive");
        // Chamfered rectangle [0,0]..[100,100] with 20-unit (2 mm) corner chamfer
        p.board.outline = Some(BoardOutline::Polygon {
            vertices: vec![
                OutlineVertex { point: [0.0, 0.0], corner: OutlineCorner::Chamfer { size: 20.0 } },
                OutlineVertex { point: [100.0, 0.0], corner: OutlineCorner::Sharp },
                OutlineVertex { point: [100.0, 100.0], corner: OutlineCorner::Sharp },
                OutlineVertex { point: [0.0, 100.0], corner: OutlineCorner::Sharp },
            ],
        });
        p.schematic.components = vec![
            Component { id: "r1".into(), refdes: "R1".into(), value: "1k".into(), footprint_ref: Some("r2".into()), symbol_ref: None },
            Component { id: "r2".into(), refdes: "R2".into(), value: "1k".into(), footprint_ref: Some("r2".into()), symbol_ref: None },
            Component { id: "r3".into(), refdes: "R3".into(), value: "1k".into(), footprint_ref: Some("r2".into()), symbol_ref: None },
        ];
        // R1 sits near top-left chamfered corner; R2 sits 0.1 mm (1.0 canvas unit) right of R1.
        // R3 is flipped 180 deg relative to R1's signal pins -> rotating R3 180 deg removes the crossing!
        p.schematic.nets = vec![
            Net { name: "SIG1".into(), pins: vec!["r1:1".into(), "r3:1".into()] },
            Net { name: "SIG2".into(), pins: vec!["r1:2".into(), "r3:2".into()] },
        ];
        p.schematic.synchronize_top_module_from_legacy_view();
        p.board.parts = vec![
            BoardPart { id: "p1".into(), component_id: "r1".into(), component_path: None, source_key: None, refdes: "R1".into(), footprint_ref: "r2".into(), x: 5.0, y: 5.0, rotation: 0.0, layer: "front".into(), flipped: false, lock: None },
            BoardPart { id: "p2".into(), component_id: "r2".into(), component_path: None, source_key: None, refdes: "R2".into(), footprint_ref: "r2".into(), x: 26.0, y: 5.0, rotation: 0.0, layer: "front".into(), flipped: false, lock: None },
            BoardPart { id: "p3".into(), component_id: "r3".into(), component_path: None, source_key: None, refdes: "R3".into(), footprint_ref: "r2".into(), x: 40.0, y: 60.0, rotation: 180.0, layer: "front".into(), flipped: false, lock: None },
        ];

        let report = analyze_board_placement(&p, &lib);
        assert!(report.summary.tight_courtyard_pairs_count >= 1);
        assert_eq!(report.tight_courtyard_pairs[0].gap_mm, 0.1);
        assert!(!report.tight_courtyard_pairs[0].overlap);
        assert!(report.edge_clearances.iter().any(|e| e.refdes == "R1" && e.outside));
        assert!(report.rotation_hints.iter().any(|h| h.kind == "passive" && h.crossings_saved >= 1));
    }
}
