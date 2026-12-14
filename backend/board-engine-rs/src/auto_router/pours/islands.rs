//! Join pad-connected components through filled regions with legal drill and trace sites.
use super::*;
use crate::common::{
    connectivity::pour_pad_components,
    geometry::{
        board_outline_polygon, point_polygon_boundary_distance, segment_polygon_boundary_distance,
    },
    pad_geometry::Land,
    pour_geometry::{resolved_copper_regions, CopperRegion},
};

struct BridgeScene<'a> {
    project: &'a Project,
    outline: &'a [[f64; 2]],
    lands: &'a [Land],
    diameter: f64,
    drill: f64,
}

impl BridgeScene<'_> {
    fn clear(&self, x: f64, y: f64, traces: &[BoardTrace], planned: &[BoardVia]) -> bool {
        let rules = &self.project.design_rules;
        let radius = self.diameter / 2.0;
        if !point_in_polygon(x, y, self.outline)
            || point_polygon_boundary_distance(x, y, self.outline)
                < radius + rules.min_edge_clearance
        {
            return false;
        }
        if self
            .project
            .board
            .keepouts
            .iter()
            .filter(|k| k.forbid_vias)
            .any(|k| {
                point_in_polygon(x, y, &k.outline)
                    || point_polygon_boundary_distance(x, y, &k.outline) <= radius
            })
        {
            return false;
        }
        // A plane bridge needs no via in a pad, regardless of net or layer.
        if self
            .lands
            .iter()
            .any(|p| p.point_sdf(x, y) < radius + rules.min_via_pad_clearance)
        {
            return false;
        }
        if self.project.board.traces.iter().chain(traces).any(|t| {
            point_segment_distance(x, y, t.x1, t.y1, t.x2, t.y2)
                < radius + t.width / 2.0 + rules.min_via_track_clearance
        }) {
            return false;
        }
        !self.project.board.vias.iter().chain(planned).any(|v| {
            (v.x - x).hypot(v.y - y)
                < (radius + v.diameter / 2.0 + rules.min_via_clearance)
                    .max((self.drill + v.drill) / 2.0 + rules.min_via_hole_clearance)
        })
    }

    fn inside_routing_area(&self, layer: &str, width: f64, path: &[(f64, f64)]) -> bool {
        path.windows(2).all(|pair| {
            let (a, b) = (pair[0], pair[1]);
            point_in_polygon(a.0, a.1, self.outline)
                && segment_polygon_boundary_distance(a, b, self.outline)
                    >= width / 2.0 + self.project.design_rules.min_edge_clearance
                && !self.project.board.keepouts.iter().any(|k| {
                    k.forbid_traces
                        && k.layers.iter().any(|l| l == layer)
                        && (point_in_polygon(a.0, a.1, &k.outline)
                            || segment_polygon_boundary_distance(a, b, &k.outline) <= width / 2.0)
                })
        })
    }

    /// Reach an offset filled island with a short trace on its own layer.
    fn landing_stub(
        &self,
        region: &CopperRegion,
        via: (f64, f64),
        width: f64,
        obstacles: StitchObstacles<'_>,
    ) -> Option<(f64, f64)> {
        let reach = 2.0 * self.diameter;
        let gap = region.round_gap([via.0, via.1], 0.0, reach)?;
        if gap < 0.0 || gap + width / 2.0 > reach {
            return None;
        }
        for length in [gap + width, gap + self.diameter, reach] {
            if length > reach {
                continue;
            }
            for sector in 0..16 {
                let angle = std::f64::consts::TAU * sector as f64 / 16.0;
                let tip = (via.0 + length * angle.cos(), via.1 + length * angle.sin());
                let path = [via, tip];
                if region
                    .round_gap([tip.0, tip.1], 0.0, 0.0)
                    .is_some_and(|g| g <= -width / 2.0)
                    && self.inside_routing_area(&region.layer, width, &path)
                    && stitch_trace_path_clear(
                        obstacles,
                        &region.net_name,
                        &region.layer,
                        width,
                        &path,
                    )
                {
                    return Some(tip);
                }
            }
        }
        None
    }

    fn site(
        &self,
        a: &CopperRegion,
        b: &CopperRegion,
        overlap: [f64; 4],
        traces: &[BoardTrace],
        planned: &[BoardVia],
    ) -> Option<(f64, f64)> {
        let [x0, y0, x1, y1] = overlap;
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let steps = |span: f64| (span / (self.diameter / 2.0)).ceil().clamp(1.0, 32.0) as usize;
        let nx = steps(x1 - x0);
        let ny = steps(y1 - y0);
        let mut best = None;
        let mut best_depth = 0.0;
        let mut consider = |x, y, best: &mut Option<(f64, f64)>| {
            let Some(first) = a.round_gap([x, y], 0.0, 0.0) else {
                return;
            };
            if -first <= best_depth {
                return;
            }
            if let Some(second) = b.round_gap([x, y], 0.0, 0.0) {
                let depth = (-first).min(-second);
                if depth > best_depth && self.clear(x, y, traces, planned) {
                    *best = Some((x, y));
                    best_depth = depth;
                }
            }
        };
        for row in 0..ny {
            for col in 0..nx {
                consider(
                    x0 + (x1 - x0) * (col as f64 + 0.5) / nx as f64,
                    y0 + (y1 - y0) * (row as f64 + 0.5) / ny as f64,
                    &mut best,
                );
            }
        }
        // Keep established sites when the grid already found a safe bridge.
        // Otherwise probe the copper overlap itself, with the same checks.
        if best.is_none() {
            for [x, y] in a.overlap_interior_points(b) {
                consider(x, y, &mut best);
            }
        }
        best
    }
}

fn merge_stitched_roots(pads: &mut [usize], regions: &mut [Option<usize>], from: usize, to: usize) {
    for root in pads {
        if *root == from {
            *root = to;
        }
    }
    for root in regions {
        if *root == Some(from) {
            *root = Some(to);
        }
    }
}

fn next_id(ids: &mut BTreeSet<String>, prefix: &str, mut index: usize) -> String {
    loop {
        let id = format!("{prefix}-{index}");
        if ids.insert(id.clone()) {
            return id;
        }
        index += 1;
    }
}

pub fn build_island_stitch_changeset(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    zone_ids: Option<&[String]>,
) -> Result<PourStitchPlan, String> {
    let zones = selected_stitch_zones(project, zone_ids)?;
    let regions = resolved_copper_regions(project, library);
    let nets: BTreeSet<_> = zones.iter().map(|zone| zone.net_name.as_str()).collect();
    let cores = return_cores(
        project,
        regions
            .iter()
            .filter(|r| nets.contains(r.net_name.as_str())),
    )?;
    stitch_regions(project, library, &zones, &cores)
}

/// A native pour can touch through a sliver that disappears at refill. Require
/// a minimum-width corridor when planning returns. Imported positive copper
/// has already been filled by its source tool and retains its exact shape.
pub(super) fn return_cores<'a>(
    project: &Project,
    regions: impl Iterator<Item = &'a CopperRegion>,
) -> Result<Vec<CopperRegion>, String> {
    let imported: BTreeSet<_> = project
        .board
        .imported_zone_fills
        .iter()
        .filter(|_| crate::common::imported_zones::valid(project))
        .flat_map(|fills| fills.zones.iter().map(|z| z.zone_id.as_str()))
        .collect();
    let radius_mm =
        crate::common::pour_neck::minimum_neck_radius_mm(project.design_rules.min_track_width);
    let mut cores = Vec::new();
    for region in regions {
        if radius_mm <= 0.0
            || (!region.zone_ids.is_empty()
                && region
                    .zone_ids
                    .iter()
                    .all(|id| imported.contains(id.as_str())))
        {
            cores.push(region.clone());
        } else {
            cores.extend(region.eroded(radius_mm)?);
        }
    }
    Ok(cores)
}

pub(super) fn stitch_regions(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    zones: &[&core_rs::BoardZone],
    regions: &[CopperRegion],
) -> Result<PourStitchPlan, String> {
    let selected: BTreeSet<_> = zones.iter().map(|z| z.id.as_str()).collect();
    let nets: BTreeSet<_> = zones.iter().map(|z| z.net_name.as_str()).collect();
    let outline = board_outline_polygon(&project.board)
        .ok_or("island stitching needs a closed board outline")?;
    let lands: Vec<_> = collect_part_pad_flashes(project, library)
        .iter()
        .map(|(p, _)| Land::from_pad(p))
        .collect();
    let mut vias = Vec::<BoardVia>::new();
    let mut skipped = Vec::new();
    let mut traces = Vec::new();
    let pads = resolve_board_pads(project, library);
    let mut ids: BTreeSet<_> = project
        .board
        .vias
        .iter()
        .map(|v| v.id.clone())
        .chain(project.board.traces.iter().map(|t| t.id.clone()))
        .collect();
    for net in nets {
        let (_, diameter, drill) = pour_stitch_geometry(project, net);
        let scene = BridgeScene {
            project,
            outline: &outline,
            lands: &lands,
            diameter,
            drill,
        };
        let mut components = pour_pad_components(project, library, regions, net);
        let roots = &mut components.regions;
        let copper: Vec<_> = regions.iter().filter(|r| r.net_name == net).collect();
        let boxes: Vec<_> = copper.iter().map(|r| r.canvas_bounds()).collect();
        let eligible = |i: usize| {
            copper[i]
                .zone_ids
                .iter()
                .any(|id| selected.contains(id.as_str()))
        };
        let overlap = |i: usize, j: usize| {
            let a = boxes[i];
            let b = boxes[j];
            [
                a[0].max(b[0]),
                a[1].max(b[1]),
                a[2].min(b[2]),
                a[3].min(b[3]),
            ]
        };
        let bridge_via = |x, y, id| BoardVia {
            id,
            x,
            y,
            diameter,
            drill,
            net_name: Some(net.into()),
            stack: None,
        };
        for i in 0..roots.len() {
            if !eligible(i) {
                continue;
            }
            for j in i + 1..roots.len() {
                let (Some(left), Some(right)) = (roots[i], roots[j]) else {
                    continue;
                };
                if left == right || !eligible(j) || copper[i].layer == copper[j].layer {
                    continue;
                }
                let Some((x, y)) = scene.site(copper[i], copper[j], overlap(i, j), &traces, &vias)
                else {
                    continue;
                };
                let id = next_id(&mut ids, "stitch-island-via", vias.len());
                vias.push(bridge_via(x, y, id));
                merge_stitched_roots(&mut components.pads, roots, right, left);
            }
        }
        // A small island may have no drillable overlap. Escape one of its
        // actual pads with a short stub into a via on a different component.
        let net_pads: Vec<_> = pads
            .iter()
            .filter(|p| p.net.as_deref() == Some(net))
            .collect();
        let mut order: Vec<_> = (0..components.pads.len()).collect();
        let mut sizes = std::collections::BTreeMap::<usize, usize>::new();
        for root in &components.pads {
            *sizes.entry(*root).or_default() += 1;
        }
        order.sort_by_key(|&i| sizes[&components.pads[i]]);
        for i in order {
            if components.pads.iter().all(|r| *r == components.pads[i]) {
                break;
            }
            let from = components.pads[i];
            let pad = net_pads[i];
            let width = pour_stitch_stub_width(project, pour_stitch_geometry(project, net).0, pad);
            let layer = if pad.side == "back" {
                "back_copper"
            } else {
                "front_copper"
            };
            let mut joined = None;
            let sites = pour_stitch_candidates(project, pad, diameter, drill);
            'sites: for allow_stub in [false, true] {
                for &(x, y) in &sites {
                    if !scene.clear(x, y, &traces, &vias) {
                        continue;
                    }
                    for (j, region) in copper.iter().enumerate() {
                        let Some(to) = roots[j] else { continue };
                        if !eligible(j) || to == from || region.layer == layer {
                            continue;
                        }
                        let obstacles = StitchObstacles {
                            project,
                            pads: &pads,
                            planned_traces: &traces,
                            planned_vias: &vias,
                        };
                        let landing = if allow_stub {
                            let Some(tip) = scene.landing_stub(region, (x, y), width, obstacles)
                            else {
                                continue;
                            };
                            Some(tip)
                        } else if region.round_gap([x, y], 0.0, 0.0).is_some_and(|g| g < 0.0) {
                            None
                        } else {
                            continue;
                        };
                        for path in pour_stitch_candidate_paths(pad, x, y) {
                            if !scene.inside_routing_area(layer, width, &path)
                                || !stitch_path_clear(
                                    obstacles, net, pad, width, diameter, drill, &path,
                                )
                            {
                                continue;
                            }
                            let via_id = next_id(&mut ids, "stitch-island-via", vias.len());
                            vias.push(BoardVia {
                                id: via_id,
                                x,
                                y,
                                diameter,
                                drill,
                                net_name: Some(net.into()),
                                stack: None,
                            });
                            for pair in path.windows(2).filter(|p| p[0] != p[1]) {
                                traces.push(BoardTrace {
                                    bulge: 0.0,
                                    id: next_id(&mut ids, "stitch-island-stub", traces.len()),
                                    net_name: Some(net.into()),
                                    layer: layer.into(),
                                    width,
                                    x1: pair[0].0,
                                    y1: pair[0].1,
                                    x2: pair[1].0,
                                    y2: pair[1].1,
                                });
                            }
                            if let Some((tx, ty)) = landing {
                                traces.push(BoardTrace {
                                    bulge: 0.0,
                                    id: next_id(&mut ids, "stitch-island-stub", traces.len()),
                                    net_name: Some(net.into()),
                                    layer: region.layer.clone(),
                                    width,
                                    x1: x,
                                    y1: y,
                                    x2: tx,
                                    y2: ty,
                                });
                            }
                            joined = Some(to);
                            break 'sites;
                        }
                    }
                }
            }
            // If there is no suitable drill site, a nearby pad-connected fill
            // on a layer carrying this land can accept a short trace directly.
            if joined.is_none() {
                'direct: for &(x, y) in &sites {
                    for (j, region) in copper.iter().enumerate() {
                        let Some(to) = roots[j] else { continue };
                        if to == from || !eligible(j) || !pad_on_layer(pad, &region.layer) {
                            continue;
                        }
                        if !region
                            .round_gap([x, y], 0.0, 0.0)
                            .is_some_and(|g| g <= -width / 2.0)
                        {
                            continue;
                        }
                        let path = [(pad.cx, pad.cy), (x, y)];
                        let obstacles = StitchObstacles {
                            project,
                            pads: &pads,
                            planned_traces: &traces,
                            planned_vias: &vias,
                        };
                        if scene.inside_routing_area(&region.layer, width, &path)
                            && stitch_trace_path_clear(obstacles, net, &region.layer, width, &path)
                        {
                            traces.push(BoardTrace {
                                bulge: 0.0,
                                id: next_id(&mut ids, "stitch-island-stub", traces.len()),
                                net_name: Some(net.into()),
                                layer: region.layer.clone(),
                                width,
                                x1: pad.cx,
                                y1: pad.cy,
                                x2: x,
                                y2: y,
                            });
                            joined = Some(to);
                            break 'direct;
                        }
                    }
                }
            }
            if let Some(to) = joined {
                merge_stitched_roots(&mut components.pads, roots, from, to);
            }
        }
        // A padless fill can carry the return between two pad-connected
        // components. Keep the first via provisional until a second legal
        // through-via on the same continuous core reaches a different root.
        for middle in 0..roots.len() {
            if !components.pads.windows(2).any(|p| p[0] != p[1]) {
                break;
            }
            if roots[middle].is_some() || !eligible(middle) {
                continue;
            }
            let mut anchor = None;
            for j in 0..roots.len() {
                let Some(to) = roots[j] else { continue };
                if Some(to) == anchor || !eligible(j) || copper[j].layer == copper[middle].layer {
                    continue;
                }
                let Some((x, y)) = scene.site(
                    copper[middle],
                    copper[j],
                    overlap(middle, j),
                    &traces,
                    &vias,
                ) else {
                    continue;
                };
                vias.push(bridge_via(x, y, String::new()));
                if let Some(from) = anchor {
                    let last = vias.len() - 1;
                    if roots[middle].is_none() {
                        vias[last - 1].id = next_id(&mut ids, "stitch-island-via", last - 1);
                        roots[middle] = Some(from);
                    }
                    vias[last].id = next_id(&mut ids, "stitch-island-via", last);
                    merge_stitched_roots(&mut components.pads, roots, to, from);
                } else {
                    anchor = Some(to);
                }
            }
            if anchor.is_some() && roots[middle].is_none() {
                vias.pop();
            }
        }
        if components.pads.iter().collect::<BTreeSet<_>>().len() > 1 {
            skipped.push(format!(
                "{net}: the planner could not prove a minimum-width return path between all pad groups"
            ));
        }
    }
    Ok(PourStitchPlan {
        trace_ids: traces.iter().map(|t| t.id.clone()).collect(),
        via_ids: vias.iter().map(|v| v.id.clone()).collect(),
        skipped,
        changeset: ChangeSet {
            id: "stitch-pour-islands".into(),
            author: "pcb-pour".into(),
            created_at: "preview".into(),
            rationale: Some("Join disconnected pad-bearing pour islands across layers".into()),
            operations: traces
                .into_iter()
                .map(|trace| ChangeSetOperation::AddTrace { trace })
                .chain(
                    vias.into_iter()
                        .map(|via| ChangeSetOperation::AddVia { via }),
                )
                .collect(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stitches_a_diagonal_overlap_between_grid_samples_unless_drilling_is_blocked() {
        let mut project = Project::default();
        let mut front = super::super::tests::test_zone();
        front.layer = "front_copper".into();
        front.edge_clearance = 0.0;
        front.clearance = 0.0;
        front.outline = vec![[0., 0.], [400., 0.], [400., 400.], [394., 400.], [0., 6.]];
        let mut back = front.clone();
        back.id = "back".into();
        back.layer = "back_copper".into();
        back.outline = vec![[0., 3.], [397., 400.], [0., 400.]];
        project.board.zones = vec![front, back];
        let regions = resolved_copper_regions(&project, &HashMap::new());
        assert_eq!(regions.len(), 2);
        let outline = [[-10., -10.], [410., -10.], [410., 410.], [-10., 410.]];
        let find = |project: &Project| {
            let scene = BridgeScene {
                project,
                outline: &outline,
                lands: &[],
                diameter: 6.0,
                drill: 3.0,
            };
            scene.site(&regions[0], &regions[1], [0., 3., 397., 400.], &[], &[])
        };
        let (x, y) = find(&project).expect("a plated barrel can join the diagonal overlap");
        assert!(y - x > 3.0 && y - x < 6.0);
        project.board.keepouts.push(core_rs::BoardKeepout {
            id: "no-drill".into(),
            outline: outline.to_vec(),
            layers: vec!["front_copper".into()],
            forbid_parts: false,
            forbid_traces: false,
            forbid_vias: true,
            forbid_pours: false,
            max_component_height_mm: None,
            reason: None,
        });
        assert!(find(&project).is_none());
    }

    #[test]
    fn return_planning_splits_only_subminimum_native_necks() {
        for (width, groups) in [(1.0, 2), (1.5, 1), (2.0, 1)] {
            let mut project = Project::default();
            project.design_rules.min_track_width = 1.5;
            let mut zone = super::super::tests::test_zone();
            zone.edge_clearance = 0.0;
            zone.clearance = 0.0;
            let bottom = 10.0 - width / 2.0;
            let top = 10.0 + width / 2.0;
            zone.outline = vec![
                [0., 0.],
                [20., 0.],
                [20., bottom],
                [40., bottom],
                [40., 0.],
                [60., 0.],
                [60., 20.],
                [40., 20.],
                [40., top],
                [20., top],
                [20., 20.],
                [0., 20.],
            ];
            project.board.zones.push(zone);
            let regions = resolved_copper_regions(&project, &HashMap::new());
            assert_eq!(regions.len(), 1);
            let cores = return_cores(&project, regions.iter()).unwrap();
            assert_eq!(cores.len(), groups, "neck width {width}");
            assert_eq!(
                cores
                    .iter()
                    .any(|r| r.contains_anchor(10., 10.) && r.contains_anchor(50., 10.)),
                groups == 1
            );
        }
    }
}
