//! Automatic component placement and PCB territories.
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::ComponentFootprint;
use core_rs::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Deserialize)]
pub struct AutoPlaceRequest {
    pub origin_x: Option<f64>,
    pub origin_y: Option<f64>,
    /// Board side for newly placed parts.
    pub layer: Option<String>,
    /// Edge-to-edge spacing between footprints (canvas units).
    pub gap: Option<f64>,
    /// Edge-to-edge spacing between module-instance placement territories.
    pub territory_gap: Option<f64>,
    /// Re-place every component: clear existing board placements first so all
    /// parts are laid out fresh (default false = only place unplaced parts).
    pub replace: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct AutoPlaceResponse {
    pub placed: usize,
    pub skipped_unresolved: Vec<String>,
    pub territories: Vec<PcbTerritoryDto>,
}

#[derive(Debug, Serialize)]
pub struct PcbTerritoryDto {
    #[serde(flatten)]
    pub territory: BoardTerritory,
    pub placed: usize,
    pub unplaced: usize,
}

#[derive(Debug, Serialize)]
pub struct PcbTerritoriesResponse {
    pub territories: Vec<PcbTerritoryDto>,
}

pub fn board_territories(project: &Project) -> Vec<PcbTerritoryDto> {
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let persisted: HashMap<&str, &BoardTerritory> = project
        .board
        .territories
        .iter()
        .map(|territory| (territory.path.as_str(), territory))
        .collect();
    project_pcb_territories(&schematic)
        .into_iter()
        .map(|mut territory| {
            if let Some(saved) = persisted.get(territory.path.as_str()) {
                territory.bounds = saved.bounds;
            }
            let placed = territory
                .member_component_paths
                .iter()
                .filter(|path| {
                    project
                        .board
                        .parts
                        .iter()
                        .any(|part| board_part_component_path(part).as_ref() == Ok(*path))
                })
                .count();
            let unplaced = territory.member_component_paths.len() - placed;
            PcbTerritoryDto {
                territory,
                placed,
                unplaced,
            }
        })
        .collect()
}

fn refresh_territory_bounds(project: &mut Project, padding: f64) -> Result<(), ChangeSetError> {
    let mut territories = board_territories(project)
        .into_iter()
        .map(|entry| entry.territory)
        .collect::<Vec<_>>();
    for territory in &mut territories {
        let members: BTreeSet<_> = territory.member_component_paths.iter().cloned().collect();
        let origins = project
            .board
            .parts
            .iter()
            .filter_map(|part| {
                let path = board_part_component_path(part).ok()?;
                members.contains(&path).then_some((part.x, part.y))
            })
            .collect::<Vec<_>>();
        territory.bounds = if origins.is_empty() {
            None
        } else {
            let min_x = origins
                .iter()
                .map(|origin| origin.0)
                .fold(f64::INFINITY, f64::min);
            let max_x = origins
                .iter()
                .map(|origin| origin.0)
                .fold(f64::NEG_INFINITY, f64::max);
            let min_y = origins
                .iter()
                .map(|origin| origin.1)
                .fold(f64::INFINITY, f64::min);
            let max_y = origins
                .iter()
                .map(|origin| origin.1)
                .fold(f64::NEG_INFINITY, f64::max);
            Some(BoardTerritoryBounds {
                x: min_x - padding,
                y: min_y - padding,
                width: (max_x - min_x) + 2.0 * padding,
                height: (max_y - min_y) + 2.0 * padding,
            })
        };
    }
    let projected_paths = territories
        .iter()
        .map(|territory| territory.path.as_str())
        .collect::<BTreeSet<_>>();
    let mut operations = project
        .board
        .territories
        .iter()
        .filter(|territory| !projected_paths.contains(territory.path.as_str()))
        .map(|territory| ChangeSetOperation::RemoveBoardTerritory {
            territory_path: territory.path.clone(),
        })
        .collect::<Vec<_>>();
    operations.extend(
        territories
            .into_iter()
            .map(|territory| ChangeSetOperation::SetBoardTerritory { territory }),
    );
    if operations.is_empty() {
        return Ok(());
    }
    apply_changeset(
        project,
        &ChangeSet {
            id: "refresh-pcb-territories".to_string(),
            author: "auto-place".to_string(),
            rationale: Some("refresh hierarchy territory bounds".to_string()),
            created_at: String::new(),
            operations,
        },
    )
}

/// Split a net's pins ("comp:pin") into (component, pin) pairs.
pub fn net_component_pins(pins: &[String]) -> Vec<(String, String)> {
    pins.iter()
        .filter_map(|p| {
            p.split_once(':')
                .map(|(c, n)| (c.trim().to_string(), n.trim().to_string()))
        })
        .collect()
}

/// Is this net a ground net (by name)?
pub fn net_is_gnd(name: &str) -> bool {
    let u = name.to_uppercase();
    u == "GND" || u == "GROUND" || u == "0" || u.contains("GND")
}

/// World position of a placed part's pin, from footprint geometry + placement.
/// World position of one pin of a placed part. The placement is passed field
/// by field because callers hold it in several different shapes.
#[allow(clippy::too_many_arguments)]
pub fn resolve_pin_world(
    x: f64,
    y: f64,
    rotation: f64,
    flipped: bool,
    footprint: &str,
    pin: &str,
    library: &HashMap<String, ComponentFootprint>,
) -> Option<(f64, f64)> {
    let geom = resolve_part_geometry(footprint, library)?;
    let pad = resolve_pad(&geom.pads, pin)?;
    let (lx, ly) =
        transform_footprint_point(geom.width, geom.height, rotation, flipped, pad.cx, pad.cy);
    Some((x + lx, y + ly))
}

/// Where a decoupling cap should hug: its IC and that IC's power/ground pins.
/// Stores ALL of the IC's power/ground pins so multiple caps can be assigned
/// round-robin to distinct pairs and spread around the perimeter instead of
/// stacking on the single first (power, ground) pair found in net order.
pub struct DecoupTarget {
    pub ic_id: ComponentInstancePath,
    /// Every IC pin on the shared power net (net order).
    pub power_pins: Vec<String>,
    /// Every IC pin on the shared ground net (net order).
    pub gnd_pins: Vec<String>,
}

/// Select the nearest legal courtyard from obstacle-edge coordinates. This
/// deterministic bounded search handles rotated and differently sized caps.
pub fn legalize_cap_placement(
    part: &mut BoardPart,
    occupied: &mut Vec<(f64, f64, f64, f64)>,
    clearance: f64,
    library: &HashMap<String, ComponentFootprint>,
) {
    let Some(bounds) = part_world_bbox(part, library) else {
        return;
    };
    let (width, height) = (bounds.2 - bounds.0, bounds.3 - bounds.1);
    let mut xs = vec![bounds.0];
    let mut ys = vec![bounds.1];
    for &(x0, y0, x1, y1) in occupied.iter() {
        xs.extend([x0 - width - clearance, x1 + clearance]);
        ys.extend([y0 - height - clearance, y1 + clearance]);
    }
    let mut best = None;
    for x in xs {
        for &y in &ys {
            if occupied.iter().any(|&(x0, y0, x1, y1)| {
                x < x1 + clearance - 1e-6
                    && x + width > x0 - clearance + 1e-6
                    && y < y1 + clearance - 1e-6
                    && y + height > y0 - clearance + 1e-6
            }) {
                continue;
            }
            let cost = (x - bounds.0).powi(2) + (y - bounds.1).powi(2);
            if best.is_none_or(|(_, _, best_cost)| cost < best_cost) {
                best = Some((x, y, cost));
            }
        }
    }
    if let Some((x, y, _)) = best {
        part.x += x - bounds.0;
        part.y += y - bounds.1;
        occupied.push((x, y, x + width, y + height));
    }
}

/// Seed the board by placing every not-yet-placed schematic component, packed
/// into rows using each footprint's real bounding box (largest first) so parts
/// don't overlap and the block stays compact — unlike the fixed-pitch grid.
/// Decoupling caps are then pulled next to their IC's power pins. Idempotent.
pub fn plan_auto_place(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
    body: Option<AutoPlaceRequest>,
) -> Result<AutoPlaceResponse, String> {
    let origin_x = body.as_ref().and_then(|b| b.origin_x).unwrap_or(120.0);
    let origin_y = body.as_ref().and_then(|b| b.origin_y).unwrap_or(120.0);
    let gap = body.as_ref().and_then(|b| b.gap).unwrap_or(25.0);
    let territory_gap = body
        .as_ref()
        .and_then(|b| b.territory_gap)
        .unwrap_or(80.0)
        .max(gap);
    let replace = body.as_ref().and_then(|b| b.replace).unwrap_or(false);
    let layer = body
        .as_ref()
        .and_then(|b| b.layer.clone())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "front".to_string());

    // Re-place mode: drop existing placements so every component is laid out
    // fresh, and drop the copper routing (which would dangle after a re-place).
    // The board outline and other non-copper graphics are kept — they don't
    // depend on component placement.
    if replace {
        // Locked parts are fixtures the layout is built around; they stay.
        project.board.parts.retain(|part| part.lock.is_some());
        project.board.traces.retain(|t| {
            let layer = t.layer.as_str();
            layer != "front_copper"
                && layer != "back_copper"
                && !(layer.starts_with("in") && layer.ends_with("_copper"))
        });
        project.board.vias.clear();
    }

    let placed: BTreeSet<ComponentInstancePath> = project
        .board
        .parts
        .iter()
        .filter_map(|part| board_part_component_path(part).ok())
        .collect();

    // Candidates: real components (skip power/# symbols) not already placed.
    struct Cand {
        component_path: ComponentInstancePath,
        territory_path: String,
        definition_module_id: String,
        component_id: String,
        /// `{component_id}@{occurrence}` — the schematic board-part source key.
        source_key: String,
        refdes: String,
        footprint_ref: String,
        w: f64,
        h: f64,
    }
    let mut cands: Vec<Cand> = Vec::new();
    let mut skipped_unresolved: Vec<String> = Vec::new();
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let mut occurrence_by_id: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for occurrence in expand_components(&schematic).components {
        if occurrence.refdes.starts_with('#') || placed.contains(&occurrence.component_path) {
            continue;
        }
        let footprint_ref = occurrence
            .footprint_ref
            .clone()
            .unwrap_or_else(|| "UNKNOWN_FOOTPRINT".to_string());
        let (w, h) = match resolve_part_geometry(&footprint_ref, library) {
            Some(geom) => (geom.width, geom.height),
            None => {
                skipped_unresolved
                    .push(format!("{} ({})", occurrence.component_path, footprint_ref));
                (60.0, 60.0)
            }
        };
        let territory_path = territory_path(occurrence.component_path.instance_ids());
        let occurrence_value = occurrence_by_id
            .entry(occurrence.component_id.clone())
            .or_insert(0usize);
        let source_key = format!("{}@{}", occurrence.component_id, occurrence_value);
        *occurrence_value += 1;
        cands.push(Cand {
            component_path: occurrence.component_path,
            territory_path,
            definition_module_id: occurrence.definition_module_id,
            component_id: occurrence.component_id,
            source_key,
            refdes: occurrence.refdes,
            footprint_ref,
            w,
            h,
        });
    }

    let top_component_paths: HashMap<String, ComponentInstancePath> = cands
        .iter()
        .filter(|candidate| candidate.component_path.instance_ids().is_empty())
        .map(|candidate| {
            (
                candidate.component_id.clone(),
                candidate.component_path.clone(),
            )
        })
        .collect();

    // ---- identify decoupling caps: a 2-net capacitor whose nets are {power, GND}
    // and which shares both nets with a multi-pin IC → it should hug that IC. ----
    let mut decoup: HashMap<ComponentInstancePath, DecoupTarget> = HashMap::new();
    for cand in &cands {
        if !cand.component_path.instance_ids().is_empty()
            || !cand.refdes.to_uppercase().starts_with('C')
        {
            continue;
        }
        let cnets: Vec<&core_rs::Net> = project
            .schematic
            .nets
            .iter()
            .filter(|net| {
                net.pins
                    .iter()
                    .any(|p| p.split(':').next() == Some(cand.component_id.as_str()))
            })
            .collect();
        if cnets.len() != 2 {
            continue;
        }
        let (gnd_net, pwr_net) = match (net_is_gnd(&cnets[0].name), net_is_gnd(&cnets[1].name)) {
            (true, false) => (cnets[0], cnets[1]),
            (false, true) => (cnets[1], cnets[0]),
            _ => continue,
        };
        let pwr_comps: BTreeSet<ComponentInstancePath> = net_component_pins(&pwr_net.pins)
            .into_iter()
            .filter_map(|(component_id, _)| top_component_paths.get(&component_id).cloned())
            .collect();
        let gnd_comps: BTreeSet<ComponentInstancePath> = net_component_pins(&gnd_net.pins)
            .into_iter()
            .filter_map(|(component_id, _)| top_component_paths.get(&component_id).cloned())
            .collect();
        // The IC shared by both nets with the most pads (excluding the cap itself).
        let mut best_ic: Option<(ComponentInstancePath, usize, String)> = None;
        for cid in pwr_comps.intersection(&gnd_comps) {
            if *cid == cand.component_path {
                continue;
            }
            let fp = project
                .schematic
                .components
                .iter()
                .find(|component| component.id == cid.component_id())
                .and_then(|c| c.footprint_ref.clone());
            let pads = fp
                .as_ref()
                .and_then(|f| resolve_part_geometry(f, library))
                .map(|g| g.pads.len())
                .unwrap_or(0);
            if pads >= 3 && best_ic.as_ref().map(|(_, p, _)| pads > *p).unwrap_or(true) {
                if let Some(f) = fp {
                    best_ic = Some((cid.clone(), pads, f));
                }
            }
        }
        if let Some((ic_id, _, _)) = best_ic {
            let power_pins: Vec<String> = net_component_pins(&pwr_net.pins)
                .into_iter()
                .filter_map(|(component_id, pin)| {
                    (top_component_paths.get(&component_id) == Some(&ic_id)).then_some(pin)
                })
                .collect();
            let gnd_pins: Vec<String> = net_component_pins(&gnd_net.pins)
                .into_iter()
                .filter_map(|(component_id, pin)| {
                    (top_component_paths.get(&component_id) == Some(&ic_id)).then_some(pin)
                })
                .collect();
            if !power_pins.is_empty() && !gnd_pins.is_empty() {
                decoup.insert(
                    cand.component_path.clone(),
                    DecoupTarget {
                        ic_id,
                        power_pins,
                        gnd_pins,
                    },
                );
            }
        }
    }

    // Hierarchical module nets use local component IDs. Resolve them only
    // through candidates in the same territory, never through a project-wide
    // bare-ID lookup that could accidentally join repeated module instances.
    let territory_component_paths: HashMap<(String, String), ComponentInstancePath> = cands
        .iter()
        .map(|candidate| {
            (
                (
                    candidate.territory_path.clone(),
                    candidate.component_id.clone(),
                ),
                candidate.component_path.clone(),
            )
        })
        .collect();
    for cand in cands.iter().filter(|candidate| {
        !candidate.component_path.instance_ids().is_empty()
            && candidate.refdes.to_uppercase().starts_with('C')
    }) {
        let Some(module) = project.schematic.modules.get(&cand.definition_module_id) else {
            continue;
        };
        let local_nets: Vec<_> = module
            .nets
            .iter()
            .filter(|net| net.endpoints.iter().any(|endpoint| {
                matches!(endpoint, NetEndpoint::ComponentPin { component_id, .. } if component_id == &cand.component_id)
            }))
            .collect();
        if local_nets.len() != 2 {
            continue;
        }
        let (gnd_net, pwr_net) = match (
            net_is_gnd(&local_nets[0].name),
            net_is_gnd(&local_nets[1].name),
        ) {
            (true, false) => (local_nets[0], local_nets[1]),
            (false, true) => (local_nets[1], local_nets[0]),
            _ => continue,
        };
        let local_members = |net: &HierarchicalNet| -> BTreeSet<ComponentInstancePath> {
            net.endpoints
                .iter()
                .filter_map(|endpoint| match endpoint {
                    NetEndpoint::ComponentPin { component_id, .. } => territory_component_paths
                        .get(&(cand.territory_path.clone(), component_id.clone()))
                        .cloned(),
                    _ => None,
                })
                .collect()
        };
        let power_members = local_members(pwr_net);
        let ground_members = local_members(gnd_net);
        let mut best_ic: Option<(ComponentInstancePath, usize, String)> = None;
        for component_path in power_members.intersection(&ground_members) {
            if component_path == &cand.component_path {
                continue;
            }
            let Some(ic) = cands
                .iter()
                .find(|item| item.component_path == *component_path)
            else {
                continue;
            };
            let pads = resolve_part_geometry(&ic.footprint_ref, library)
                .map(|geometry| geometry.pads.len())
                .unwrap_or(0);
            if pads >= 3
                && best_ic
                    .as_ref()
                    .map(|(_, count, _)| pads > *count)
                    .unwrap_or(true)
            {
                best_ic = Some((component_path.clone(), pads, ic.footprint_ref.clone()));
            }
        }
        let Some((ic_id, _, _)) = best_ic else {
            continue;
        };
        let local_pins = |net: &HierarchicalNet| -> Vec<String> {
            net.endpoints
                .iter()
                .filter_map(|endpoint| match endpoint {
                    NetEndpoint::ComponentPin { component_id, pin }
                        if territory_component_paths
                            .get(&(cand.territory_path.clone(), component_id.clone()))
                            == Some(&ic_id) =>
                    {
                        Some(pin.clone())
                    }
                    _ => None,
                })
                .collect()
        };
        let power_pins = local_pins(pwr_net);
        let gnd_pins = local_pins(gnd_net);
        if !power_pins.is_empty() && !gnd_pins.is_empty() {
            decoup.insert(
                cand.component_path.clone(),
                DecoupTarget {
                    ic_id,
                    power_pins,
                    gnd_pins,
                },
            );
        }
    }

    // ---- net-aware placement: row-pack several orderings, keep min HPWL ----
    let n = cands.len();
    let cand_idx: HashMap<ComponentInstancePath, usize> = cands
        .iter()
        .enumerate()
        .map(|(i, c)| (c.component_path.clone(), i))
        .collect();

    // Centres of already-placed parts act as fixed anchors in the HPWL.
    let mut existing_centers: HashMap<ComponentInstancePath, (f64, f64)> = HashMap::new();
    for part in &project.board.parts {
        if let (Ok(component_path), Some((x0, y0, x1, y1))) = (
            board_part_component_path(part),
            part_world_bbox(part, library),
        ) {
            existing_centers.insert(component_path, ((x0 + x1) / 2.0, (y0 + y1) / 2.0));
        }
    }

    // Candidate adjacency (share a net) for the connectivity ordering.
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for net in &project.schematic.nets {
        let members: BTreeSet<usize> = net
            .pins
            .iter()
            .filter_map(|p| p.split(':').next())
            .filter_map(|component_id| top_component_paths.get(component_id))
            .filter_map(|component_path| cand_idx.get(component_path).copied())
            .collect();
        let v: Vec<usize> = members.into_iter().collect();
        for a in 0..v.len() {
            for b in (a + 1)..v.len() {
                adj[v[a]].insert(v[b]);
                adj[v[b]].insert(v[a]);
            }
        }
    }

    let size_order: Vec<usize> = {
        let mut v: Vec<usize> = (0..n).collect();
        v.sort_by(|&a, &b| {
            (cands[b].w * cands[b].h)
                .partial_cmp(&(cands[a].w * cands[a].h))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        v
    };
    // Connectivity chain: start at the highest-degree part, then keep appending
    // whichever unplaced part is most connected to what's already placed — so
    // parts that share nets end up adjacent in the row layout.
    let chain_order: Vec<usize> = if n == 0 {
        vec![]
    } else {
        let start = (0..n).max_by_key(|&i| adj[i].len()).unwrap();
        let mut placed = vec![false; n];
        let mut order = Vec::with_capacity(n);
        placed[start] = true;
        order.push(start);
        while order.len() < n {
            let mut best = 0usize;
            let mut best_key = (-1i64, 0usize, f64::NEG_INFINITY);
            for i in 0..n {
                if placed[i] {
                    continue;
                }
                let conn = adj[i].iter().filter(|&&j| placed[j]).count() as i64;
                let key = (conn, adj[i].len(), cands[i].w * cands[i].h);
                if key > best_key {
                    best_key = key;
                    best = i;
                }
            }
            placed[best] = true;
            order.push(best);
        }
        order
    };

    let total_area: f64 = cands.iter().map(|c| c.w * c.h).sum();
    let widest = cands.iter().map(|c| c.w).fold(0.0_f64, f64::max);
    let target_width = (total_area.sqrt() * 1.4).max(widest);

    let row_pack = |order: &[usize]| -> HashMap<ComponentInstancePath, (f64, f64)> {
        let mut pos = HashMap::new();
        let mut cx = origin_x;
        let mut cy = origin_y;
        let mut rh = 0.0_f64;
        for &i in order {
            let c = &cands[i];
            if cx > origin_x && (cx - origin_x) + c.w > target_width {
                cx = origin_x;
                cy += rh + gap;
                rh = 0.0;
            }
            pos.insert(c.component_path.clone(), (cx, cy));
            cx += c.w + gap;
            rh = rh.max(c.h);
        }
        pos
    };
    // HPWL: sum of net bounding-box half-perimeters over part centres.
    let hpwl = |pos: &HashMap<ComponentInstancePath, (f64, f64)>| -> f64 {
        let mut total = 0.0;
        for net in &project.schematic.nets {
            let mut xs: Vec<f64> = Vec::new();
            let mut ys: Vec<f64> = Vec::new();
            let mut seen: BTreeSet<ComponentInstancePath> = BTreeSet::new();
            for pin in &net.pins {
                let Some(component_id) = pin.split(':').next() else {
                    continue;
                };
                let Some(component_path) = top_component_paths.get(component_id) else {
                    continue;
                };
                if !seen.insert(component_path.clone()) {
                    continue;
                }
                let center = if let Some(&(px, py)) = pos.get(component_path) {
                    cand_idx
                        .get(component_path)
                        .map(|&i| (px + cands[i].w / 2.0, py + cands[i].h / 2.0))
                } else {
                    existing_centers.get(component_path).copied()
                };
                if let Some((x, y)) = center {
                    xs.push(x);
                    ys.push(y);
                }
            }
            if xs.len() >= 2 {
                let minx = xs.iter().cloned().fold(f64::INFINITY, f64::min);
                let maxx = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                let miny = ys.iter().cloned().fold(f64::INFINITY, f64::min);
                let maxy = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                total += (maxx - minx) + (maxy - miny);
            }
        }
        total
    };

    let mut orders: Vec<Vec<usize>> = vec![chain_order, size_order.clone()];
    let mut rng: u64 = 0xD1B54A32D192ED03;
    for _ in 0..8 {
        let mut o = size_order.clone();
        for i in (1..o.len()).rev() {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let j = (rng % (i as u64 + 1)) as usize;
            o.swap(i, j);
        }
        orders.push(o);
    }

    let mut best_pos = row_pack(&size_order);
    let mut best_h = hpwl(&best_pos);
    for o in &orders {
        let p = row_pack(o);
        let h = hpwl(&p);
        if h < best_h {
            best_h = h;
            best_pos = p;
        }
    }

    // Keep each concrete module occurrence together. The compact local packing
    // is deterministic; only the territory blocks are spread into a grid.
    let mut by_territory: std::collections::BTreeMap<String, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (index, candidate) in cands.iter().enumerate() {
        by_territory
            .entry(candidate.territory_path.clone())
            .or_default()
            .push(index);
    }
    if by_territory.len() > 1 {
        let mut packed = Vec::new();
        let mut max_width = 0.0_f64;
        let mut max_height = 0.0_f64;
        for (path, mut indices) in by_territory {
            indices.sort_by(|left, right| {
                cands[*left].refdes.cmp(&cands[*right].refdes).then(
                    cands[*left]
                        .component_path
                        .cmp(&cands[*right].component_path),
                )
            });
            let local_area: f64 = indices
                .iter()
                .map(|index| cands[*index].w * cands[*index].h)
                .sum();
            let local_target = local_area.sqrt().max(
                indices
                    .iter()
                    .map(|index| cands[*index].w)
                    .fold(0.0_f64, f64::max),
            );
            let mut local = Vec::new();
            let (mut x, mut y, mut row_height, mut width) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
            for index in indices {
                let candidate = &cands[index];
                if x > 0.0 && x + candidate.w > local_target {
                    x = 0.0;
                    y += row_height + gap;
                    row_height = 0.0;
                }
                local.push((index, x, y));
                x += candidate.w + gap;
                width = width.max(x - gap);
                row_height = row_height.max(candidate.h);
            }
            let height = y + row_height;
            max_width = max_width.max(width);
            max_height = max_height.max(height);
            packed.push((path, local));
        }
        let columns = (packed.len() as f64).sqrt().ceil().max(1.0) as usize;
        best_pos.clear();
        for (territory_index, (_, local)) in packed.into_iter().enumerate() {
            let base_x =
                origin_x + (territory_index % columns) as f64 * (max_width + territory_gap);
            let base_y =
                origin_y + (territory_index / columns) as f64 * (max_height + territory_gap);
            for (index, x, y) in local {
                best_pos.insert(
                    cands[index].component_path.clone(),
                    (base_x + x, base_y + y),
                );
            }
        }
    }

    // Placement of any part id: row-packed candidate (rotation 0) or, for an IC
    // already on the board, its existing placement.
    let existing_place: HashMap<ComponentInstancePath, (f64, f64, f64, String)> = project
        .board
        .parts
        .iter()
        .filter_map(|part| {
            let component_path = board_part_component_path(part).ok()?;
            (
                component_path,
                (part.x, part.y, part.rotation, part.footprint_ref.clone()),
            )
                .into()
        })
        .collect();
    let ic_place = |ic_id: &ComponentInstancePath| -> Option<(f64, f64, f64, String)> {
        if let Some(&(x, y)) = best_pos.get(ic_id) {
            let fp = cand_idx
                .get(ic_id)
                .map(|&i| cands[i].footprint_ref.clone())?;
            Some((x, y, 0.0, fp))
        } else {
            existing_place.get(ic_id).cloned()
        }
    };

    let mut placed_count = 0usize;
    let mut new_parts: Vec<BoardPart> = Vec::new();
    // Round-robin power-pin assignment + per-IC-edge slots for decoupling caps,
    // so several caps on one IC spread out instead of stacking on one pair.
    let mut decoup_power_index: HashMap<ComponentInstancePath, usize> = HashMap::new();
    let mut decoup_edge_slots: HashMap<(ComponentInstancePath, u8), usize> = HashMap::new();
    for cand in &cands {
        let (mut x, mut y) = best_pos
            .get(&cand.component_path)
            .copied()
            .unwrap_or((origin_x, origin_y));
        let mut rotation = 0.0;

        // Decoupling cap: pull it right next to the IC's power/ground pins,
        // oriented along the pin axis (so its pads bridge VDD/VSS). Multiple
        // caps on the same IC are assigned round-robin to DIFFERENT power pins
        // (paired with the nearest ground pin) so they spread around the IC
        // perimeter; a per-edge slot counter then offsets any caps that still
        // resolve to the same edge so their courtyards never overlap.
        if let Some(target) = decoup.get(&cand.component_path) {
            if let Some((icx, icy, icrot, icfp)) = ic_place(&target.ic_id) {
                let power_index = decoup_power_index
                    .entry(target.ic_id.clone())
                    .or_insert(0usize);
                let power_pin = target
                    .power_pins
                    .get(*power_index % target.power_pins.len())
                    .cloned();
                *power_index += 1;
                let vdd = power_pin
                    .and_then(|pp| resolve_pin_world(icx, icy, icrot, false, &icfp, &pp, library));
                // Nearest ground pin to the chosen power pin (cap bridges them).
                let vss = vdd.and_then(|vdd_pos| {
                    target
                        .gnd_pins
                        .iter()
                        .filter_map(|gp| {
                            resolve_pin_world(icx, icy, icrot, false, &icfp, gp, library).map(|w| {
                                let d = (w.0 - vdd_pos.0).powi(2) + (w.1 - vdd_pos.1).powi(2);
                                (w, d)
                            })
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(w, _)| w)
                });
                let icgeom = resolve_part_geometry(&icfp, library);
                if let (Some(vdd), Some(vss), Some(icgeom)) = (vdd, vss, icgeom) {
                    let mid = ((vdd.0 + vss.0) / 2.0, (vdd.1 + vss.1) / 2.0);
                    let (ax, ay) = (vdd.0 - vss.0, vdd.1 - vss.1);
                    let pins_vertical = ay.abs() >= ax.abs();
                    rotation = if pins_vertical { 90.0 } else { 0.0 };
                    // IC courtyard and centre.
                    let (ic_x0, ic_y0) = (icx, icy);
                    let (ic_x1, ic_y1) = (icx + icgeom.width, icy + icgeom.height);
                    let ic_center = ((ic_x0 + ic_x1) / 2.0, (ic_y0 + ic_y1) / 2.0);
                    // Outward direction toward the power pins, snapped to the
                    // dominant axis so the cap sits straight off one IC edge.
                    let dx = mid.0 - ic_center.0;
                    let dy = mid.1 - ic_center.1;
                    // Cap extent (after rotation) along each axis.
                    let (ew, eh) = if pins_vertical {
                        (cand.h, cand.w)
                    } else {
                        (cand.w, cand.h)
                    };
                    let clearance = 4.0; // 0.4 mm between courtyards
                                         // Place the cap fully beyond the IC courtyard edge nearest the
                                         // power pins, aligned with the pin midpoint along that edge —
                                         // so its courtyard never overlaps the IC. Consecutive caps
                                         // sharing an edge are marched along it away from the IC centre.
                    let edge_slot =
                        |decoup_edge_slots: &mut HashMap<(ComponentInstancePath, u8), usize>,
                         key: u8| {
                            let slot = decoup_edge_slots
                                .entry((target.ic_id.clone(), key))
                                .or_insert(0usize);
                            let current = *slot;
                            *slot += 1;
                            current
                        };
                    let center = if dx.abs() >= dy.abs() {
                        let (edge_x, dir) = if dx >= 0.0 {
                            (ic_x1, 1.0)
                        } else {
                            (ic_x0, -1.0)
                        };
                        let key = if dx >= 0.0 { 0u8 } else { 1u8 }; // right / left
                        let slot = edge_slot(&mut decoup_edge_slots, key);
                        let y_dir = if mid.1 >= ic_center.1 { 1.0 } else { -1.0 };
                        (
                            edge_x + dir * (clearance + ew / 2.0),
                            mid.1 + y_dir * slot as f64 * (eh + clearance),
                        )
                    } else {
                        let (edge_y, dir) = if dy >= 0.0 {
                            (ic_y1, 1.0)
                        } else {
                            (ic_y0, -1.0)
                        };
                        let key = if dy >= 0.0 { 2u8 } else { 3u8 }; // bottom / top
                        let slot = edge_slot(&mut decoup_edge_slots, key);
                        let x_dir = if mid.0 >= ic_center.0 { 1.0 } else { -1.0 };
                        (
                            mid.0 + x_dir * slot as f64 * (ew + clearance),
                            edge_y + dir * (clearance + eh / 2.0),
                        )
                    };
                    // The footprint centre maps to (w/2,h/2) under any rotation.
                    x = center.0 - cand.w / 2.0;
                    y = center.1 - cand.h / 2.0;
                }
            }
        }

        new_parts.push(BoardPart {
            lock: None,
            id: format!("bp-{}", cand.component_path.to_string().replace('/', "-")),
            component_id: cand.component_id.clone(),
            component_path: Some(cand.component_path.clone()),
            source_key: Some(cand.source_key.clone()),
            refdes: cand.refdes.clone(),
            footprint_ref: cand.footprint_ref.clone(),
            x,
            y,
            layer: layer.clone(),
            rotation,
            flipped: false,
        });
        placed_count += 1;
    }
    // Reserve every fixed/non-cap courtyard before pulling any capacitor in.
    // Per-edge slot counters alone cannot see neighbouring ICs or other edges.
    let mut occupied: Vec<_> = project
        .board
        .parts
        .iter()
        .chain(new_parts.iter().filter(|part| {
            part.component_path
                .as_ref()
                .is_none_or(|path| !decoup.contains_key(path))
        }))
        .filter_map(|part| part_world_bbox(part, library))
        .collect();
    for part in &mut new_parts {
        if part
            .component_path
            .as_ref()
            .is_some_and(|path| decoup.contains_key(path))
        {
            legalize_cap_placement(part, &mut occupied, 4.0, library);
        }
    }
    project.board.parts.extend(new_parts);
    if let Err(error) = refresh_territory_bounds(project, territory_gap / 4.0) {
        return Err(error.to_string());
    }
    let territories = board_territories(project);

    Ok(AutoPlaceResponse {
        placed: placed_count,
        skipped_unresolved,
        territories,
    })
}
