//! Incremental supply routing on a fixed placement. Build local return paths
//! before searching each power link, and retain both only as one reviewed edit.
mod fanout;
mod layered;
use super::*;
use crate::board::bus_via::routing_scene;
use crate::common::{
    connectivity::pour_pad_components,
    pour_geometry::{resolved_copper_regions, CopperRegion},
};
use route_preview_rs::drag::next_copper_id;
use route_preview_rs::interactive::complete_power_leg;
use route_preview_rs::{quick_leg, Segment};

type Point = (f64, f64);

fn side(pad: &BoardPad) -> &'static str {
    if pad.side == "back" {
        "back_copper"
    } else {
        "front_copper"
    }
}
fn center(pad: &BoardPad) -> Point {
    (pad.cx, pad.cy)
}
fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn append_segments(
    project: &mut Project,
    net: &str,
    layer: &str,
    width: f64,
    segments: Vec<Segment>,
    prefix: &str,
) {
    for s in segments {
        let b = &mut project.board;
        let id = next_copper_id(&b.traces, &b.vias, prefix);
        b.traces.push(BoardTrace {
            bulge: 0.0,
            id,
            net_name: Some(net.into()),
            layer: layer.into(),
            width,
            x1: s.x1,
            y1: s.y1,
            x2: s.x2,
            y2: s.y2,
        });
    }
}

struct Escape {
    path: Vec<Point>,
    width: f64,
    diameter: f64,
    drill: f64,
}

impl Escape {
    fn add(self, project: &mut Project, pad: &BoardPad, net: &str, prefix: &str) -> Point {
        let end = *self.path.last().unwrap();
        let segments = self
            .path
            .windows(2)
            .filter(|p| p[0] != p[1])
            .map(|p| Segment {
                bulge: 0.0,
                x1: p[0].0,
                y1: p[0].1,
                x2: p[1].0,
                y2: p[1].1,
            })
            .collect();
        append_segments(project, net, side(pad), self.width, segments, prefix);
        let b = &mut project.board;
        let id = next_copper_id(&b.traces, &b.vias, prefix);
        b.vias.push(BoardVia {
            id,
            x: end.0,
            y: end.1,
            diameter: self.diameter,
            drill: self.drill,
            net_name: Some(net.into()),
            stack: None,
        });
        end
    }
}

fn escape(
    project: &Project,
    pads: &[BoardPad],
    pad: &BoardPad,
    net: &str,
    legal_landing: impl Fn(Point) -> bool,
) -> Option<Escape> {
    let (preferred, diameter, drill) = pour_stitch_geometry(project, net);
    let width = pour_stitch_stub_width(project, preferred, pad);
    for (x, y) in pour_stitch_candidates(project, pad, diameter, drill) {
        if !legal_landing((x, y)) {
            continue;
        }
        for path in pour_stitch_candidate_paths(pad, x, y) {
            if stitch_path_clear(
                StitchObstacles {
                    project,
                    pads,
                    planned_traces: &[],
                    planned_vias: &[],
                },
                net,
                pad,
                width,
                diameter,
                drill,
                &path,
            ) {
                return Some(Escape {
                    path,
                    width,
                    diameter,
                    drill,
                });
            }
        }
    }
    None
}

fn reserve_return(
    project: &mut Project,
    pads: &[BoardPad],
    terminal: &BoardPad,
    zones: &[&core_rs::BoardZone],
    regions: &[CopperRegion],
    return_cores: &[CopperRegion],
) {
    let reference = &zones[0].net_name;
    let nearest = pads
        .iter()
        .filter(|p| {
            p.component_id == terminal.component_id
                && p.component_path == terminal.component_path
                && p.net.as_ref() == Some(reference)
        })
        .min_by(|a, b| {
            distance(center(a), center(terminal)).total_cmp(&distance(center(b), center(terminal)))
        });
    let Some(pad) = nearest else { return };
    if pad.plated
        || zones
            .iter()
            .any(|z| z.layer != side(pad) && pad_has_direct_zone_stitch(project, z, pad, regions))
    {
        return;
    }
    let landing = |p: Point| {
        return_cores.iter().any(|r| {
            r.net_name == *reference
                && r.layer != side(pad)
                && r.zone_ids
                    .iter()
                    .any(|id| zones.iter().any(|z| &z.id == id))
                && r.round_gap([p.0, p.1], 0., 0.).is_some_and(|gap| gap < 0.)
        })
    };
    if let Some(stub) = escape(project, pads, pad, reference, landing) {
        stub.add(project, pad, reference, "return-escape");
    }
}

fn route_link(
    project: &mut Project,
    pads: &[BoardPad],
    a: &BoardPad,
    b: &BoardPad,
    net: &str,
    layer: &str,
    grid_search: bool,
) -> bool {
    let width = pour_stitch_geometry(project, net).0;
    let mut ends = [center(a), center(b)];
    for (i, p) in [a, b].iter().enumerate() {
        if !p.plated && side(p) != layer {
            let Some(stub) = escape(project, pads, p, net, |_| true) else {
                return false;
            };
            ends[i] = stub.add(project, p, net, "supply-escape");
        }
    }
    let scene = routing_scene(project, pads, net, width, layer);
    let segments = if grid_search {
        complete_power_leg(&scene, ends[0], ends[1])
    } else {
        quick_leg(&scene, ends[0], ends[1])
    };
    let Some(segments) = segments else {
        return false;
    };
    append_segments(project, net, layer, width, segments, "supply-link");
    true
}

// Work in append-only drafts. The caller's full board preview judges each link
// and the final combined change is previewed again against the base revision.
fn added(from: &Project, to: &Project) -> ChangeSet {
    let operations = to.board.traces[from.board.traces.len()..]
        .iter()
        .cloned()
        .map(|trace| ChangeSetOperation::AddTrace { trace })
        .chain(
            to.board.vias[from.board.vias.len()..]
                .iter()
                .cloned()
                .map(|via| ChangeSetOperation::AddVia { via }),
        )
        .collect();
    ChangeSet {
        id: "supply-with-return".into(),
        author: "pcb-router".into(),
        created_at: "preview".into(),
        rationale: Some("Reserve local return paths before routing supply connections".into()),
        operations,
    }
}

// A pad or crossing can constrain only part of a rail. Keep the original
// centreline and narrow necks while widening the clearance-checked spans.
fn trunk_spans(
    scene: &route_preview_rs::Scene,
    a: Point,
    b: Point,
    width: f64,
) -> Vec<(Point, Point, bool)> {
    let length = distance(a, b);
    if length < width {
        return Vec::new();
    }
    let clear = |p, q| route_preview_rs::leg_through(scene, p, q, vec![vec![p, q]]).is_some();
    if clear(a, b) {
        return vec![(a, b, true)];
    }
    // Bound the number of exact segment checks on long diagonals. Adjacent
    // legal spans are merged, producing one wide track across an open run.
    let count = (length / (2. * width)).floor().min(32.) as usize;
    if count < 2 {
        return Vec::new();
    }
    let mut runs: Vec<(Point, Point, bool)> = Vec::new();
    let mut p = a;
    for i in 1..=count {
        let f = i as f64 / count as f64;
        let q = if i == count {
            b
        } else {
            (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
        };
        let wide = clear(p, q);
        if let Some(last) = runs.last_mut().filter(|run| run.2 == wide) {
            last.1 = q;
        } else {
            runs.push((p, q, wide));
        }
        p = q;
    }
    if runs.iter().any(|r| r.2) {
        runs
    } else {
        Vec::new()
    }
}

fn widen_trunks(
    board: &mut Project,
    first: usize,
    pads: &[BoardPad],
    net: &str,
    width: f64,
) -> bool {
    let mut changed = false;
    let end = board.board.traces.len();
    for layer in copper_layers(board.board.layer_count) {
        let mut scene = routing_scene(board, pads, net, width, &layer);
        scene.own_copper.clear();
        for i in first..end {
            let t = &board.board.traces[i];
            if t.layer != layer || t.net_name.as_deref() != Some(net) || t.width >= width {
                continue;
            }
            let spans = trunk_spans(&scene, (t.x1, t.y1), (t.x2, t.y2), width);
            if spans.is_empty() {
                continue;
            }
            let source = t.clone();
            for (index, (a, b, wide)) in spans.into_iter().enumerate() {
                let mut segment = source.clone();
                (segment.x1, segment.y1) = a;
                (segment.x2, segment.y2) = b;
                if wide {
                    segment.width = width;
                }
                if index == 0 {
                    board.board.traces[i] = segment;
                } else {
                    segment.id =
                        next_copper_id(&board.board.traces, &board.board.vias, "supply-width");
                    board.board.traces.push(segment);
                }
            }
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod trunk_tests {
    use super::*;
    #[test]
    fn widens_a_rail_on_both_sides_of_a_constricted_section() {
        let scene = route_preview_rs::Scene {
            outline: None,
            edge: 0.,
            own_copper: vec![],
            keepouts: vec![(
                route_preview_rs::CopperShape::Capsule {
                    a: (60., 2.),
                    b: (60., 2.),
                    r: 0.5,
                },
                4.0,
            )],
        };
        let (a, b) = ((0., 0.), (120., 0.));
        assert_eq!(
            trunk_spans(&scene, a, (8., 0.), 6.),
            vec![(a, (8., 0.), true)]
        );
        let spans = trunk_spans(&scene, a, b, 6.);
        assert_eq!(
            spans.iter().map(|r| r.2).collect::<Vec<_>>(),
            vec![true, false, true]
        );
        assert_eq!(spans[0].0, a);
        assert_eq!(spans[2].1, b);
        assert_eq!(spans[0].1, spans[1].0);
        assert_eq!(spans[1].1, spans[2].0);
        assert!(spans[1].0 .0 < 60. && spans[1].1 .0 > 60.);
        assert!(trunk_spans(&scene, (55., 0.), (65., 0.), 6.).is_empty());
    }
}

fn preserves_pad_groups(before: &[usize], after: &[usize]) -> bool {
    let mut mapping = HashMap::new();
    before.len() == after.len()
        && before
            .iter()
            .zip(after)
            .all(|(old, new)| mapping.insert(*old, *new).is_none_or(|id| id == *new))
}

#[derive(Clone, Copy, PartialEq)]
enum Search {
    Corners,
    Surface,
    Layered,
    LocalEscape,
    RefinedEscape,
    InnerLayers,
}

impl Search {
    fn layered(self) -> bool {
        matches!(
            self,
            Self::Layered | Self::LocalEscape | Self::RefinedEscape | Self::InnerLayers
        )
    }
}

pub fn plan_supply_with_returns(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    net: &str,
    zone_ids: &[String],
    accept: impl FnMut(&Project, &ChangeSet) -> bool,
) -> Result<PourStitchPlan, String> {
    plan_supply_with_layer_search(project, library, net, zone_ids, false, accept)
}

pub fn plan_supply_with_layer_search(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    net: &str,
    zone_ids: &[String],
    search_inner_transitions: bool,
    mut accept: impl FnMut(&Project, &ChangeSet) -> bool,
) -> Result<PourStitchPlan, String> {
    let zones = selected_stitch_zones(project, Some(zone_ids))?;
    let reference = zones
        .first()
        .ok_or("select return plane zones")?
        .net_name
        .as_str();
    if net.trim().is_empty() || net == reference || zones.iter().any(|z| z.net_name != reference) {
        return Err("select one return net and a distinct supply net".into());
    }
    let pads = resolve_board_pads(project, library);
    let pins: Vec<_> = pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net))
        .collect();
    if !(2..=128).contains(&pins.len()) {
        return Err("supply search requires 2..128 resolved physical pads".into());
    }
    let simplify = |draft: &mut Project| {
        crate::common::routing_quality::simplify_supply_draft(
            draft,
            library,
            &pads,
            project.board.traces.len(),
            net,
        )
    };
    let mut scratch = project.clone();
    let mut regions = resolved_copper_regions(&scratch, library);
    let pad_groups = |board: &Project, cores: &[CopperRegion], rail: &str| {
        pour_pad_components(board, library, cores, rail).pads
    };
    // New power copper can also cut rails on an opposite layer.
    let other_rails: BTreeSet<_> = project
        .board
        .zones
        .iter()
        .map(|z| z.net_name.as_str())
        .filter(|&rail| rail != net && rail != reference)
        .collect();
    let other_groups = |board: &Project, cores: &[CopperRegion]| {
        other_rails
            .iter()
            .map(|rail| pad_groups(board, cores, rail))
            .collect::<Vec<_>>()
    };
    let keep_rails = |before: &[Vec<usize>], after: &[Vec<usize>]| {
        before.len() == after.len()
            && before
                .iter()
                .zip(after)
                .all(|(a, b)| preserves_pad_groups(a, b))
    };
    let mut cores = super::islands::return_cores(&scratch, regions.iter())?;
    let mut protected_groups = pad_groups(&scratch, &cores, reference);
    let mut protected_rails = other_groups(&scratch, &cores);
    let mut groups = pad_groups(&scratch, &cores, net);
    let mut edges = Vec::new();
    for (i, a) in pins.iter().enumerate() {
        for (j, b) in pins.iter().enumerate().skip(i + 1) {
            if groups[i] != groups[j] {
                edges.push((distance(center(a), center(b)), i, j));
            }
        }
    }
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut checks = 0;
    let layers = copper_layers(project.board.layer_count);
    let mut searches = vec![
        Search::Corners,
        Search::Surface,
        Search::Layered,
        Search::LocalEscape,
        Search::RefinedEscape,
    ];
    if search_inner_transitions && layers.len() > 2 {
        searches.push(Search::InnerLayers);
    }
    // Keep part of the existing search budget for layer changes. On a dense
    // rail, trying every pad pair on every layer can exhaust it on corners alone.
    let grid_limit = 96;
    let corner_limit = 2048 - (searches.len() - 1) * grid_limit;
    'search: for search in searches {
        let grid_search = search != Search::Corners;
        let limit = if grid_search {
            grid_limit
        } else {
            corner_limit
        };
        let mut attempts = 0;
        for &(_, i, j) in &edges {
            if attempts >= limit {
                break;
            }
            if groups[i] == groups[j] {
                continue;
            }
            let (a, b) = (pins[i], pins[j]);
            let mut reserved = scratch.clone();
            for p in [a, b] {
                reserve_return(&mut reserved, &pads, p, &zones, &regions, &cores);
            }

            for layer in std::iter::once(side(a))
                .chain(layers.iter().map(String::as_str).filter(|&l| l != side(a)))
            {
                if checks >= 128 {
                    break 'search;
                }

                if search.layered() && layer != side(a) {
                    continue;
                }
                if attempts >= limit {
                    break;
                }
                attempts += 1;
                let mut draft = reserved.clone();
                let reached = if search.layered() {
                    layered::route(&mut draft, &pads, a, b, net, search)
                } else {
                    route_link(&mut draft, &pads, a, b, net, layer, grid_search)
                };
                if !reached {
                    continue;
                }
                // Finishing the rail can expose redundant fanout from earlier links.
                // If those drafts change, preview the entire proposal against the input.
                let last_link = groups.iter().all(|&g| g == groups[i] || g == groups[j]);
                let baseline = if last_link && simplify(&mut draft) {
                    project
                } else {
                    &scratch
                };
                // Power copper can cut the plane between terminals even when
                // each local escape survives. Repair the refilled reference
                // islands in this same draft before running the acceptance gate.
                let mut fill = resolved_copper_regions(&draft, library);
                let mut draft_cores = super::islands::return_cores(&draft, fill.iter())?;
                let mut draft_groups = pad_groups(&draft, &draft_cores, reference);
                if !preserves_pad_groups(&protected_groups, &draft_groups) {
                    let repair =
                        super::islands::stitch_regions(&draft, library, &zones, &draft_cores)?;
                    if repair.changeset.operations.is_empty() {
                        continue;
                    }
                    if core_rs::apply_changeset(&mut draft, &repair.changeset).is_err() {
                        continue;
                    }
                    fill = resolved_copper_regions(&draft, library);
                    draft_cores = super::islands::return_cores(&draft, fill.iter())?;
                    draft_groups = pad_groups(&draft, &draft_cores, reference);
                    if !preserves_pad_groups(&protected_groups, &draft_groups) {
                        continue;
                    }
                }
                let next_groups = pad_groups(&draft, &draft_cores, net);
                if next_groups[i] != next_groups[j] || !preserves_pad_groups(&groups, &next_groups)
                {
                    continue;
                }
                let other = other_groups(&draft, &draft_cores);
                if !keep_rails(&protected_rails, &other) {
                    continue;
                }
                checks += 1;
                let change = added(baseline, &draft);
                if accept(baseline, &change) {
                    scratch = draft;
                    regions = fill;
                    cores = draft_cores;
                    protected_groups = draft_groups;
                    groups = next_groups;
                    protected_rails = other;
                    break;
                }
            }
        }
    }
    let configured_width = project
        .board
        .net_settings
        .iter()
        .find(|s| s.net_name == net)
        .and_then(|s| s.trace_width)
        .or_else(|| {
            project
                .design_rules
                .net_class_value(Some(net), |c| c.track_width)
        });
    if configured_width.is_none() && scratch.board.traces.len() > project.board.traces.len() {
        let (width, diameter, _) = pour_stitch_geometry(project, net);
        // A wide span on one side of the board says nothing about the gap
        // between two pads elsewhere. Retain accepted spans while trying the
        // narrower widths in the remaining channels.
        for trunk in [
            2. * diameter,
            diameter,
            (width + diameter) / 2.,
            (3. * width + diameter) / 4.,
        ] {
            let mut wider = scratch.clone();
            if !widen_trunks(&mut wider, project.board.traces.len(), &pads, net, trunk) {
                continue;
            }
            simplify(&mut wider);
            let fill = resolved_copper_regions(&wider, library);
            let cores = super::islands::return_cores(&wider, fill.iter())?;
            let supply_after = pad_groups(&wider, &cores, net);
            let reference_after = pad_groups(&wider, &cores, reference);
            let others_after = other_groups(&wider, &cores);
            if preserves_pad_groups(&protected_groups, &reference_after)
                && preserves_pad_groups(&groups, &supply_after)
                && keep_rails(&protected_rails, &others_after)
                && accept(project, &added(project, &wider))
            {
                groups = supply_after;
                protected_groups = reference_after;
                protected_rails = others_after;
                scratch = wider;
            }
        }
    }
    if groups.windows(2).any(|pair| pair[0] != pair[1]) {
        // The last manual escape may complete this rail later. Leave no
        // contained fanout for that later closure to inherit.
        let mut trimmed = scratch.clone();
        if crate::common::routing_quality::trim_contained_supply_tracks(
            &mut trimmed,
            project.board.traces.len(),
            net,
        ) {
            let fill = resolved_copper_regions(&trimmed, library);
            let trimmed_cores = super::islands::return_cores(&trimmed, fill.iter())?;
            let trimmed_supply = pad_groups(&trimmed, &trimmed_cores, net);
            if preserves_pad_groups(&groups, &trimmed_supply)
                && preserves_pad_groups(
                    &protected_groups,
                    &pad_groups(&trimmed, &trimmed_cores, reference),
                )
                && keep_rails(&protected_rails, &other_groups(&trimmed, &trimmed_cores))
                && accept(project, &added(project, &trimmed))
            {
                groups = trimmed_supply;
                scratch = trimmed;
            }
        }
    }
    let group_count = groups.iter().collect::<BTreeSet<_>>().len();
    let skipped = if group_count > 1 {
        vec![format!(
            "{net}: {} connections remain after {checks} candidate checks",
            group_count - 1
        )]
    } else {
        vec![]
    };
    Ok(PourStitchPlan {
        changeset: added(project, &scratch),
        skipped,
        trace_ids: scratch.board.traces[project.board.traces.len()..]
            .iter()
            .map(|t| t.id.clone())
            .collect(),
        via_ids: scratch.board.vias[project.board.vias.len()..]
            .iter()
            .map(|v| v.id.clone())
            .collect(),
    })
}
