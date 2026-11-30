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
    // Resolve narrow signal escape wedges at 0.10 mm; wider runs can use
    // a coarser grid. Geometry guards still enforce the same clearances.
    let cell = (max_w / 2.0).clamp(1.0, 2.0);
    // Explicit offline experiments may resolve a narrow, physically legal
    // diagonal corridor at finer pitch. Production routing is unchanged.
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
    // Use the widest actual selected track, not an unrelated power-width
    // floor that can close a legal signal corridor in a dense fanout.
    let pad_margin =
        max_w / 2.0 + project.design_rules.min_clearance + cell * std::f64::consts::FRAC_1_SQRT_2;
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
        // A through-hole pad blocks every copper layer; an SMD pad blocks only
        // the outer layer it sits on.
        let blocks_this_layer =
            flash.plated || (is_front && !is_back_pad) || (is_back && is_back_pad);
        let is_endpoint_pad = endpoint_pad_centres
            .iter()
            .any(|&(x, y)| (flash.cx - x).hypot(flash.cy - y) < 1e-6);
        if blocks_this_layer && !is_endpoint_pad {
            block_land(&mut g, Land::from_pad(&flash), pad_margin);
        }
    }
    let own_net = match routes {
        [route] => Some(route.name.as_str()),
        _ => None,
    };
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
            g.block_segment_with_radius(
                trace.x1,
                trace.y1,
                trace.x2,
                trace.y2,
                trace.width / 2.0 + max_w / 2.0 + project.design_rules.min_clearance,
            );
        }
    }

    // Retained through-vias occupy every copper layer, even if they have no
    // retained trace on this layer (for example a power-plane stitch).
    // A grid built for one net lets that net through its own vias: they are
    // copper it may join, and a stitch via beside a pad otherwise walls the
    // pad in for the very net it belongs to. A grid shared by several nets
    // cannot tell whose via is whose, so there every retained via blocks.
    for via in collect_kept_vias(project, net_filter)
        .into_iter()
        .filter(|via| own_net.is_none() || via.net_name.as_deref() != own_net)
    {
        g.block_segment_with_radius(
            via.x,
            via.y,
            via.x,
            via.y,
            via.diameter / 2.0 + max_w / 2.0 + project.design_rules.min_via_track_clearance,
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

