// Auto-router submodule: grid.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
use super::*;
use crate::common::footprint::*;
use crate::common::geometry::*;
use crate::common::pad_geometry::Land;
use crate::ComponentFootprint;
use core_rs::{BoardTrace, BoardVia, Project};
use std::collections::{BTreeSet, HashMap};

pub use route_preview_rs::grid::{LayerGrid, RouteGrid};

pub(super) fn is_fixed_pour_stub(trace: &BoardTrace) -> bool {
    trace.id.starts_with("stitch-t-") || trace.id.starts_with("stitch-island-stub-")
}

/// Copper/graphics this run does NOT touch (graphics + untouched nets), used to
/// seed grids and to score a candidate against the whole board.
pub fn collect_kept_traces(
    project: &Project,
    net_filter: Option<&BTreeSet<String>>,
) -> Vec<BoardTrace> {
    project
        .board
        .traces
        .iter()
        .filter(|trace| match &trace.net_name {
            None => true,
            Some(_) if is_fixed_pour_stub(trace) => true,
            Some(net) => net_filter.map(|f| !f.contains(net)).unwrap_or(false),
        })
        .cloned()
        .collect()
}

pub fn collect_kept_vias(
    project: &Project,
    net_filter: Option<&BTreeSet<String>>,
) -> Vec<BoardVia> {
    project
        .board
        .vias
        .iter()
        .filter(|via| {
            if !via.id.starts_with("arv-") {
                return true;
            }
            net_filter
                .map(|f| {
                    let mid = via.id.strip_prefix("arv-").unwrap_or("");
                    let net = mid.rsplit_once('-').map(|(n, _)| n).unwrap_or(mid);
                    !f.contains(net)
                })
                .unwrap_or(false)
        })
        .cloned()
        .collect()
}

/// A non-plated round hole or slot has no copper pad. Its drill dimensions
/// and transformed long axis determine the obstacle on every layer.
pub(super) fn nonplated_drill(flash: &GerberFlash) -> Option<Land> {
    flash.npth.then(|| {
        Land::new(
            flash.cx,
            flash.cy,
            flash.hole_width.max(flash.hole_height),
            flash.hole_width.min(flash.hole_height),
            "oval",
            0.0,
            flash.hole_angle,
        )
    })
}

pub(super) fn block_drill(grid: &mut RouteGrid, drill: Land, margin: f64) {
    let a = drill.world((-drill.hx, 0.0));
    let b = drill.world((drill.hx, 0.0));
    grid.block_segment_with_radius(a.0, a.1, b.0, b.1, drill.r + margin);
}

/// Rasterize the actual rotated land. Track callers add interpolation
/// clearance. A via caller tests its discrete centre and full copper radius.
pub(super) fn block_land(grid: &mut RouteGrid, land: Land, margin: f64) {
    if land.hx == 0.0 && land.hy == 0.0 {
        grid.block_disk_centres(land.x, land.y, land.r + margin);
        return;
    }
    let (hw, hh) = land.world_half_extents();
    let (c0, r0) = grid.cell_of(land.x - hw - margin, land.y - hh - margin);
    let (c1, r1) = grid.cell_of(land.x + hw + margin, land.y + hh + margin);
    for row in r0..=r1 {
        for col in c0..=c1 {
            let (x, y) = grid.center(col, row);
            if land.point_sdf(x, y) < margin {
                grid.set(col, row, true);
            }
        }
    }
}

/// A route-grid cell is a copper centre. Apply the project's edge rule to
/// the copper surface, so a track and a larger via can use different cells.
pub(super) fn block_outline(grid: &mut RouteGrid, outline: &[[f64; 2]], margin: f64) {
    for row in 0..grid.rows {
        for col in 0..grid.cols {
            if grid.is_blocked(col, row) {
                continue;
            }
            let (x, y) = grid.center(col, row);
            if !point_in_polygon(x, y, outline)
                || point_polygon_boundary_distance(x, y, outline) < margin - 1e-6
            {
                grid.set(col, row, true);
            }
        }
    }
}

pub(super) fn track_inside_outline(
    start: (f64, f64),
    end: (f64, f64),
    outline: &[[f64; 2]],
    margin: f64,
) -> bool {
    point_in_polygon(start.0, start.1, outline)
        && point_in_polygon(end.0, end.1, outline)
        && segment_polygon_boundary_distance(start, end, outline) >= margin - 1e-6
}

/// Fresh A* grid seeded with pad obstacles + the kept tracks on `grid_layer`.
/// `layer_index` is the position of this grid in the copper stackup (0 = front,
/// `layer_count - 1` = back); SMD pads block only their own outer layer while
/// through-hole pads block every layer.
/// One copper layer's obstacle grid. Needs the design (project, library,
/// KiCad root), what is being routed (routes, filter) and where in the
/// stackup this layer sits.
#[allow(clippy::too_many_arguments)]
pub fn build_route_grid(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    routes: &[NetRoute],
    net_filter: Option<&BTreeSet<String>>,
    grid_layer: &str,
    layer_index: usize,
    layer_count: usize,
    // Physical pad centres belonging to the route endpoints. Only these
    // flashes are omitted from pad obstacles; all other pads, including a
    // nearby foreign pad whose keepout overlaps an endpoint's keepout, remain
    // hard obstacles.
    endpoint_pad_centres: &[(f64, f64)],
) -> RouteGrid {
    let mut bounds = GerberBounds::default();
    for route in routes {
        for anchor in &route.anchors {
            bounds.add(anchor.x, anchor.y);
            bounds.add(anchor.ex, anchor.ey);
        }
    }
    let flashes = collect_part_pad_flashes(project, library);
    for (flash, _) in &flashes {
        let land = nonplated_drill(flash).unwrap_or_else(|| Land::from_pad(flash));
        let (hw, hh) = land.world_half_extents();
        bounds.add(flash.cx - hw, flash.cy - hh);
        bounds.add(flash.cx + hw, flash.cy + hh);
    }
    let margin = 40.0;
    let max_w = routes
        .iter()
        .map(|r| r.width)
        .fold(project.design_rules.min_track_width, f64::max);
    let min_w = routes
        .iter()
        .map(|r| r.width)
        .reduce(f64::min)
        .unwrap_or(project.design_rules.min_track_width);
    // A fine BGA's legal interstitial via window can be narrower than a grid
    // cell. Preserve its pad-centre phase instead of letting an unrelated
    // connector's bounding box shift every possible layer-change site.
    // This changes candidate sampling only; all copper guards remain active.
    let phase = routes
        .iter()
        .flat_map(|r| &r.anchors)
        .filter(|a| (a.pw - a.ph).abs() < 1e-9 && a.pw < project.design_rules.min_via_diameter)
        .min_by(|a, b| {
            a.pw.total_cmp(&b.pw)
                .then(a.x.total_cmp(&b.x))
                .then(a.y.total_cmp(&b.y))
        });
    // Pick grid resolution from the finest signal width rather than letting a
    // single wide power rail coarsen compact boards to 0.20 mm, while keeping
    // the total cell count L3-cache-friendly on larger multi-layer boards.
    // Stick to clean divisors (1.0 or 2.0) so standard pitches stay phase-aligned.
    let desired_cell = (min_w / 2.0).clamp(1.0, 2.0);
    let span_x = (bounds.max_x - bounds.min_x + 2.0 * margin).max(1.0);
    let span_y = (bounds.max_y - bounds.min_y + 2.0 * margin).max(1.0);
    const MAX_FINE_GRID_CELLS: f64 = 120_000.0;
    let cell = if phase.is_some() || span_x * span_y <= MAX_FINE_GRID_CELLS {
        desired_cell
    } else {
        2.0
    };
    // Explicit offline experiments may resolve a narrow, physically legal
    // diagonal corridor at finer pitch. Production routing is unchanged.
    #[cfg(test)]
    let cell = std::env::var("AIR_EDA_EXPERIMENT_GRID_CELL")
        .ok()
        .map(|v| v.parse::<f64>().expect("offline grid cell"))
        .inspect(|v| {
            assert!((0.25..=2.0).contains(v));
        })
        .unwrap_or(cell);
    #[cfg(test)]
    let phase = if std::env::var_os("AIR_EDA_EXPERIMENT_GRID_CELL").is_some() {
        // An offline functional-via override still belongs to the physical
        // fine-pitch ball. Preserve that ball's sampling phase after fanout.
        let pads = collect_part_pad_flashes(project, library);
        phase.or_else(|| {
            routes.iter().flat_map(|r| &r.anchors).find(|a| {
                pads.iter().any(|(p, _)| {
                    p.w < project.design_rules.min_via_diameter
                        && (p.w - p.h).abs() < 1e-9
                        && matches!(p.shape.as_str(), "circle" | "oval")
                        && p.component_path
                            .as_ref()
                            .is_some_and(|path| format!("{}:{}", path, p.pin) == a.label)
                })
            })
        })
    } else {
        phase
    };
    let align =
        |lower: f64, reference: f64| reference + ((lower - reference) / cell).floor() * cell;
    let min_x = phase.map_or(bounds.min_x - margin, |a| align(bounds.min_x - margin, a.x));
    let min_y = phase.map_or(bounds.min_y - margin, |a| align(bounds.min_y - margin, a.y));
    let mut g = RouteGrid::new(
        min_x,
        min_y,
        bounds.max_x + margin,
        bounds.max_y + margin,
        cell,
    );
    let own_net = match routes {
        [route] => Some(route.name.as_str()),
        _ => None,
    };
    let policy = if project.design_rules.net_classes.is_empty() {
        core_rs::ClearancePolicy::new(
            &project.design_rules,
            project.design_rules.net_class_clearances([]),
        )
    } else {
        let nets = flashes
            .iter()
            .filter_map(|(f, _)| f.net.as_deref())
            .chain(project.board.traces.iter().filter_map(|t| t.net_name.as_deref()))
            .chain(project.board.vias.iter().filter_map(|v| v.net_name.as_deref()))
            .chain(routes.iter().map(|r| r.name.as_str()));
        core_rs::ClearancePolicy::for_nets(&project.design_rules, nets)
    };
    let is_front = layer_index == 0;
    let is_back = layer_index == layer_count.saturating_sub(1);
    let drill_gap = project
        .design_rules
        .min_hole_clearance
        .unwrap_or(project.design_rules.min_clearance);
    for (flash, is_back_pad) in flashes {
        if let Some(drill) = nonplated_drill(&flash) {
            block_drill(&mut g, drill, max_w / 2.0 + drill_gap);
            continue;
        }
        // An SMD pad only blocks its own outer layer; a through-hole pad blocks
        // every copper layer. Inner layers see only through-hole pads, which
        // lets signals run under an IC's SMD pads on inner planes.
        let blocks_this_layer =
            flash.plated || (is_front && !is_back_pad) || (is_back && is_back_pad);
        let is_endpoint_pad = endpoint_pad_centres
            .iter()
            .any(|&(x, y)| (flash.cx - x).hypot(flash.cy - y) < 1e-6);
        if blocks_this_layer && !is_endpoint_pad {
            let pad_margin = max_w / 2.0
                + policy.track_pad(own_net, flash.net.as_deref(), flash.plated)
                + cell * std::f64::consts::FRAC_1_SQRT_2;
            block_land(&mut g, Land::from_pad(&flash), pad_margin);
        }
    }
    let graphics = crate::common::copper_graphics::resolved(project, library);
    for trace in project.board.traces.iter().chain(graphics.iter()) {
        if trace.layer != grid_layer {
            continue;
        }
        // A retained fanout is joinable copper for this net, just like its
        // retained via below. A shared multi-net grid must still keep it hard.
        if own_net.is_some() && trace.net_name.as_deref() == own_net {
            continue;
        }
        let keep = match &trace.net_name {
            None => true,
            Some(_) if is_fixed_pour_stub(trace) => true,
            Some(net) => net_filter.map(|f| !f.contains(net)).unwrap_or(false),
        };
        if keep {
            let (clr, _) = policy.track_track(
                own_net,
                trace.net_name.as_deref(),
                &project.board.diff_pair_constraints,
            );
            g.block_segment_with_radius(
                trace.x1,
                trace.y1,
                trace.x2,
                trace.y2,
                trace.width / 2.0 + max_w / 2.0 + clr,
            );
        }
    }

    // Retained vias occupy the layers their stack reaches.
    // A grid built for one net lets that net through its own vias: they are
    // copper it may join, and a stitch via beside a pad otherwise walls the
    // pad in for the very net it belongs to. A grid shared by several nets
    // cannot tell whose via is whose, so there every retained via blocks.
    for via in collect_kept_vias(project, net_filter)
        .into_iter()
        .filter(|via| {
            via.connects_layer(grid_layer)
                && (own_net.is_none() || via.net_name.as_deref() != own_net)
        })
    {
        let via_diam = via.diameter_on(grid_layer);
        if via_diam <= 0.0 {
            continue;
        }
        let mut via_clr = policy.via_track(via.net_name.as_deref(), own_net);
        if let Some(hole_clr) = policy.hole_to_copper() {
            if via.drill > 0.0 {
                via_clr = via_clr.max(hole_clr - (via_diam - via.drill) / 2.0);
            }
        }
        g.block_segment_with_radius(
            via.x,
            via.y,
            via.x,
            via.y,
            via_diam / 2.0 + max_w / 2.0 + via_clr,
        );
    }

    // Constrain routing to inside the board outline, keeping an edge margin
    // (copper-to-edge + trace half-width) so tracks never leave the board or
    // hug the edge. Cells outside / within the margin become obstacles.
    if let Some(outline) = board_outline_polygon(&project.board) {
        block_outline(
            &mut g,
            &outline,
            project.design_rules.min_edge_clearance + max_w / 2.0,
        );
    }

    g
}

pub use route_preview_rs::layers::{copper_layers, layer_index};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bga_grid_phase_is_not_shifted_by_unrelated_connector_bounds() {
        let project = Project::default();
        let mut routes = vec![NetRoute {
            name: "BGA_SIGNAL".into(),
            width: 1.5,
            anchors: vec![
                RouteAnchor {
                    label: "B18".into(),
                    x: 399.1,
                    y: 296.0,
                    ex: 412.4,
                    ey: 296.0,
                    pw: 2.6,
                    ph: 2.6,
                    layer: PadLayer::Front,
                },
                RouteAnchor {
                    label: "J1.33".into(),
                    x: 232.0,
                    y: 108.5,
                    ex: 232.0,
                    ey: 95.5,
                    pw: 5.0,
                    ph: 11.0,
                    layer: PadLayer::Front,
                },
            ],
        }];
        for offset in [0.0, 0.3, 0.7] {
            routes[0].anchors[1].x = 232.0 + offset;
            for layer in 0..2 {
                let grid = build_route_grid(
                    &project,
                    &HashMap::new(),
                    &routes,
                    None,
                    if layer == 0 {
                        "front_copper"
                    } else {
                        "back_copper"
                    },
                    layer,
                    2,
                    &[],
                );
                let cell = grid.cell_of(403.1, 300.0);
                let centre = grid.center(cell.0, cell.1);
                assert!((centre.0 - 403.1).abs() < 1e-9);
                assert!((centre.1 - 300.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn circle_pad_via_grid_preserves_legal_bga_interstitial_site() {
        let mut grid = RouteGrid::new(-8.0, -8.0, 16.0, 16.0, 0.5);
        // 0.8 mm pitch, 0.26 mm lands, 0.45 mm via, 0.20 mm gap.
        for (x, y) in [(0.0, 0.0), (8.0, 0.0), (0.0, 8.0), (8.0, 8.0)] {
            grid.block_disk_centres(x, y, 1.3 + 2.25 + 2.0);
        }
        assert!(!grid.is_blocked_at(4.0, 4.0));
        assert!(grid.is_blocked_at(3.5, 4.0));
        assert!(grid.is_blocked_at(0.0, 0.0));
    }
    use crate::{ComponentFootprint, FootprintBody, FootprintModel, FootprintPad};
    use core_rs::BoardPart;

    fn test_library() -> HashMap<String, ComponentFootprint> {
        HashMap::from([(
            "endpoint-test".to_string(),
            ComponentFootprint {
                id: "endpoint-test".to_string(),
                supplier: String::new(),
                supplier_part_number: String::new(),
                manufacturer: None,
                mpn: None,
                symbol_ref: None,
                footprint_ref: Some("ENDPOINT_TEST".to_string()),
                model_3d_ref: None,
                origin: None,
                model_3d: None,
                source_footprint: None,
                footprint_model: Some(FootprintModel {
                    width: 20.0,
                    height: 20.0,
                    body: FootprintBody {
                        x: 0.0,
                        y: 0.0,
                        width: 20.0,
                        height: 20.0,
                        round: None,
                    },
                    pads: vec![FootprintPad {
                        pin: "1".to_string(),
                        x: 6.0,
                        y: 6.0,
                        width: 8.0,
                        height: 8.0,
                        round: None,
                        shape: None,
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: None,
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    }],
                    silk: vec![],
                }),
                pins: vec![],
                added_at: String::new(),
            },
        )])
    }

    fn part(id: &str, x: f64, y: f64) -> BoardPart {
        BoardPart {
            lock: None,
            id: id.to_string(),
            component_id: id.to_string(),
            component_path: None,
            source_key: None,
            refdes: id.to_uppercase(),
            footprint_ref: "ENDPOINT_TEST".to_string(),
            x,
            y,
            layer: "front".to_string(),
            rotation: 0.0,
            flipped: false,
        }
    }

    #[test]
    fn nonplated_drill_blocks_all_layers_even_at_an_endpoint() {
        let mut project = Project::default();
        let mut library = test_library();
        let pad = &mut library
            .get_mut("endpoint-test")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .pads[0];
        // The nominal pad is only 0.8 mm across. The actual slot is 4 x 1 mm.
        pad.hole_width = Some(40.0);
        pad.hole_height = Some(10.0);
        pad.angle = Some(45.0);
        project.board.parts = vec![part("mount", 100.0, 100.0)];
        project.design_rules.min_hole_clearance = Some(5.0);
        project.design_rules.min_track_width = 2.0;
        let endpoint = (110.0, 110.0);
        for (layer, name) in ["front_copper", "in1_copper", "in2_copper", "back_copper"]
            .iter()
            .enumerate()
        {
            let g = build_route_grid(&project, &library, &[], None, name, layer, 4, &[endpoint]);
            assert!(g.is_blocked_at(110.0, 110.0));
            assert!(g.is_blocked_at(127.0, 127.0));
            assert!(!g.is_blocked_at(127.0, 93.0));
        }
    }

    #[test]
    fn excluding_an_endpoint_pad_keeps_a_nearby_foreign_pad_blocked() {
        let mut project = Project::default();
        // Pad centres are (110, 110) and (122, 110): their keepouts overlap.
        // This guards against reopening a rectangular endpoint portal after
        // grid construction, which used to clear both pads at once.
        project.board.parts = vec![part("source", 100.0, 100.0), part("foreign", 112.0, 100.0)];
        let routes = vec![NetRoute {
            name: "SIG".to_string(),
            width: 2.0,
            anchors: vec![
                RouteAnchor {
                    label: "source".to_string(),
                    x: 110.0,
                    y: 110.0,
                    ex: 110.0,
                    ey: 110.0,
                    layer: PadLayer::Front,
                    pw: 8.0,
                    ph: 8.0,
                },
                RouteAnchor {
                    label: "target".to_string(),
                    x: 200.0,
                    y: 110.0,
                    ex: 200.0,
                    ey: 110.0,
                    layer: PadLayer::Front,
                    pw: 8.0,
                    ph: 8.0,
                },
            ],
        }];
        let grid = build_route_grid(
            &project,
            &test_library(),
            &routes,
            None,
            "front_copper",
            0,
            2,
            &[(110.0, 110.0)],
        );

        let source = grid.cell_of(110.0, 110.0);
        let foreign = grid.cell_of(122.0, 110.0);
        assert!(!grid.is_blocked(source.0, source.1));
        assert!(grid.is_blocked(foreign.0, foreign.1));
    }

    #[test]
    fn round_via_envelope_keeps_a_clear_diagonal_corner_open() {
        let mut grid = RouteGrid::new(0.0, 0.0, 100.0, 100.0, 1.0);
        grid.block_segment_with_radius(50.0, 50.0, 50.0, 50.0, 5.0);
        assert!(grid.is_blocked_at(54.0, 50.0));
        assert!(!grid.is_blocked_at(54.0, 55.0));
        let margin = 5.0 + std::f64::consts::FRAC_1_SQRT_2;
        for row in 40..60 {
            for col in 40..60 {
                if !grid.is_blocked(col, row) {
                    let (x, y) = grid.center(col, row);
                    assert!((x - 50.0).hypot(y - 50.0) >= margin);
                }
            }
        }
    }

    #[test]
    fn routing_can_escape_its_own_pad_without_erasing_fixed_obstacles() {
        let mut project = Project::default();
        project.board.layer_count = 2;
        project.board.parts = vec![part("source", 100.0, 100.0), part("target", 200.0, 100.0)];
        for id in ["source", "target"] {
            project.schematic.components.push(core_rs::Component {
                id: id.into(),
                refdes: id.to_uppercase(),
                value: "test".into(),
                footprint_ref: Some("ENDPOINT_TEST".into()),
                symbol_ref: None,
            });
        }
        project.schematic.nets.push(core_rs::Net {
            name: "SIG".into(),
            pins: vec!["source:1".into(), "target:1".into()],
        });
        // No via fits these pads: success must include a real surface escape.
        project.design_rules.default_via_diameter = 15.0;
        project.design_rules.min_via_diameter = 15.0;
        let library = test_library();
        let progress = ProgressReporter::new(None, "test".into());
        let outcome = autoroute_project(
            &mut project,
            &library,
            None,
            "front_copper",
            RouteMode::Astar,
            true,
            false,
            1,
            None,
            None,
            &progress,
        );
        assert_eq!(outcome.nets_routed, 1);
        assert!(outcome.unrouted_connections.is_empty());
        assert!(crate::common::drc::board_copper_drc(&project, &library).is_empty());
    }

    #[test]
    fn a_single_net_grid_lets_the_net_through_its_own_vias_only() {
        let mut project = Project::default();
        project.design_rules.min_clearance = 0.9;
        project.board.parts = vec![part("source", 100.0, 100.0)];
        let via = |id: &str, x: f64, net: &str| BoardVia {
            id: id.to_string(),
            x,
            y: 160.0,
            diameter: 4.5,
            drill: 2.5,
            net_name: Some(net.to_string()),
            stack: None,
        };
        project.board.vias = vec![
            via("stitch-own", 140.0, "SIG"),
            via("stitch-foreign", 180.0, "GND"),
        ];
        project.board.traces = vec![
            BoardTrace {
                bulge: 0.0,
                id: "retained-own".into(),
                layer: "front_copper".into(),
                width: 2.0,
                net_name: Some("SIG".into()),
                x1: 130.0,
                y1: 145.0,
                x2: 150.0,
                y2: 145.0,
            },
            BoardTrace {
                bulge: 0.0,
                id: "retained-foreign".into(),
                layer: "front_copper".into(),
                width: 2.0,
                net_name: Some("GND".into()),
                x1: 170.0,
                y1: 145.0,
                x2: 190.0,
                y2: 145.0,
            },
        ];
        let anchor = |x: f64| RouteAnchor {
            label: "a".to_string(),
            x,
            y: 160.0,
            ex: x,
            ey: 160.0,
            layer: PadLayer::Front,
            pw: 0.0,
            ph: 0.0,
        };
        let route = |name: &str| NetRoute {
            name: name.to_string(),
            width: 2.0,
            anchors: vec![anchor(120.0), anchor(200.0)],
        };
        let filter = BTreeSet::new(); // retain all copper, including own fanout
        let single = build_route_grid(
            &project,
            &test_library(),
            &[route("SIG")],
            Some(&filter),
            "front_copper",
            0,
            2,
            &[],
        );
        assert!(
            !single.is_blocked_at(140.0, 160.0),
            "own via must not wall the net in"
        );
        assert!(
            single.is_blocked_at(180.0, 160.0),
            "a foreign via still blocks"
        );
        assert!(
            !single.is_blocked_at(140.0, 145.0),
            "own retained trace must remain joinable"
        );
        assert!(
            single.is_blocked_at(180.0, 145.0),
            "foreign retained trace still blocks"
        );
        assert!(
            !single.is_blocked_at(180.0, 149.0),
            "legal lane uses the saved trace clearance, not a hard-coded larger gap"
        );

        // Several nets share one grid: every retained via stays an obstacle.
        let shared = build_route_grid(
            &project,
            &test_library(),
            &[route("SIG"), route("OTHER")],
            Some(&filter),
            "front_copper",
            0,
            2,
            &[],
        );
        assert!(shared.is_blocked_at(140.0, 160.0));
        assert!(
            shared.is_blocked_at(140.0, 145.0),
            "shared grids cannot discard a net's fanout"
        );
    }
}
