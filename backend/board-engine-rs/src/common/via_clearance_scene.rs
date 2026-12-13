use crate::common::footprint::BoardPad;
use crate::common::geometry::board_outline_polygon;
use core_rs::{same_net, ClearancePolicy, Project};
use route_preview_rs::layers::layer_index;
use route_preview_rs::via_clearance::{
    ViaCheckPad, ViaCheckTrace, ViaCheckVia, ViaClearanceScene,
};

/// Build a single-via clearance obstacle scene for `net_name` using `ClearancePolicy`,
/// covering copper clearances, drilled hole-to-hole spacing (`min_via_hole_clearance`),
/// hole-to-copper spacing (`min_hole_clearance`), and board outline clearance.
pub fn build_via_clearance_scene(
    project: &Project,
    pads: &[BoardPad],
    net_name: &str,
    via_diameter: f64,
    via_drill: f64,
    span: (usize, usize),
) -> ViaClearanceScene {
    let dr = &project.design_rules;
    let layer_count = project.board.layer_count.clamp(2, 20);
    let max_layer_idx = layer_count.saturating_sub(1);
    let policy = if dr.net_classes.is_empty() {
        ClearancePolicy::new(dr, dr.net_class_clearances([]))
    } else {
        let nets = pads
            .iter()
            .filter_map(|p| p.net.as_deref())
            .chain(
                project
                    .board
                    .traces
                    .iter()
                    .filter_map(|t| t.net_name.as_deref()),
            )
            .chain(
                project
                    .board
                    .vias
                    .iter()
                    .filter_map(|v| v.net_name.as_deref()),
            )
            .chain(std::iter::once(net_name));
        ClearancePolicy::for_nets(dr, nets)
    };

    let via_pads = pads
        .iter()
        .filter_map(|p| {
            let land = (p.w.is_finite() && p.h.is_finite() && p.w > 0.0 && p.h > 0.0)
                .then(|| p.land().routing_land())?;
            let is_same = same_net(p.net.as_deref(), Some(net_name));
            let clearance =
                policy.via_pad_for(Some(net_name), p.net.as_deref(), span == (0, max_layer_idx));
            Some(ViaCheckPad {
                land,
                same_net: is_same,
                plated: p.plated,
                side: p.side.clone(),
                clearance,
                label: Some(format!("{}.{}", p.refdes, p.pin)),
            })
        })
        .collect();

    let via_traces = project
        .board
        .traces
        .iter()
        .filter(|t| t.layer.ends_with("_copper") && !same_net(t.net_name.as_deref(), Some(net_name)))
        .map(|t| {
            let clearance = policy
                .via_track(Some(net_name), t.net_name.as_deref())
                .max(dr.via_trace_gap(via_diameter, via_drill));
            ViaCheckTrace {
                x1: t.x1,
                y1: t.y1,
                x2: t.x2,
                y2: t.y2,
                width: t.width,
                layer_index: layer_index(&t.layer, layer_count),
                clearance,
                label: t.net_name.clone(),
            }
        })
        .collect();

    let via_vias = project
        .board
        .vias
        .iter()
        .map(|v| {
            let is_same = same_net(v.net_name.as_deref(), Some(net_name));
            let clearance = policy.via_via_copper(Some(net_name), v.net_name.as_deref());
            let (lo, hi) = v.layer_span();
            ViaCheckVia {
                x: v.x,
                y: v.y,
                diameter: v.max_diameter(),
                drill: v.drill,
                same_net: is_same,
                min_layer: lo.min(max_layer_idx),
                max_layer: hi.min(max_layer_idx),
                clearance,
                label: v.net_name.clone(),
            }
        })
        .collect();

    ViaClearanceScene {
        via_diameter,
        via_drill,
        layer_count,
        min_layer: span.0.min(max_layer_idx),
        max_layer: span.1.min(max_layer_idx),
        edge_clearance: if dr.hdi_steps.is_some() {
            policy.edge().max(3.5 - (via_diameter - via_drill) / 2.)
        } else {
            policy.edge()
        },
        same_net_hole_clearance: dr.hdi_steps.map(|_| dr.via_hole_gap(true)),
        min_via_hole_clearance: policy.via_via_hole(),
        min_hole_clearance: policy.hole_to_copper(),
        pads: via_pads,
        traces: via_traces,
        vias: via_vias,
    }
}

/// Validate placement of a candidate through-hole via against `board` copper, drills, and outline.
pub fn check_via_placement(
    project: &Project,
    pads: &[BoardPad],
    net_name: &str,
    x: f64,
    y: f64,
    diameter: f64,
    drill: f64,
) -> Result<(), String> {
    let layer_count = project.board.layer_count.clamp(2, 20);
    let span = (0, layer_count.saturating_sub(1));
    let scene = build_via_clearance_scene(project, pads, net_name, diameter, drill, span);
    let outline = board_outline_polygon(&project.board);
    if let Some(violation) = scene.check(x, y, outline.as_deref()) {
        return Err(violation.format_message());
    }
    Ok(())
}
