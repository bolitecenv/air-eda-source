// Auto-router submodule: pours.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
mod islands;
mod power;
pub use power::{plan_supply_with_layer_search, plan_supply_with_returns};
pub use islands::build_island_stitch_changeset;

use super::*;
use crate::common::footprint::*;
use crate::common::geometry::{
    point_in_polygon, point_rect_distance, point_segment_distance, segment_rect_distance,
    segment_segment_distance,
};
use crate::ComponentFootprint;
use core_rs::{BoardTrace, BoardVia, ChangeSet, ChangeSetOperation, Project};
use std::collections::{BTreeSet, HashMap};

pub struct PourStitchPlan {
    pub changeset: ChangeSet,
    pub trace_ids: Vec<String>,
    pub via_ids: Vec<String>,
    pub skipped: Vec<String>,
}

fn point_in_zone_with_margin(zone: &core_rs::BoardZone, x: f64, y: f64, margin: f64) -> bool {
    point_in_polygon(x, y, &zone.outline)
        && zone.outline.iter().enumerate().all(|(index, start)| {
            let end = zone.outline[(index + 1) % zone.outline.len()];
            crate::common::geometry::point_segment_distance(
                x, y, start[0], start[1], end[0], end[1],
            ) >= margin
        })
}

fn stitch_path_inside_zone(zone: &core_rs::BoardZone, path: &[(f64, f64)]) -> bool {
    path.len() >= 2
        && path.windows(2).all(|segment| {
            let length = (segment[1].0 - segment[0].0).hypot(segment[1].1 - segment[0].1);
            let steps = length.ceil().max(1.0) as usize;
            (0..=steps).all(|step| {
                let ratio = step as f64 / steps as f64;
                point_in_zone_with_margin(
                    zone,
                    segment[0].0 + (segment[1].0 - segment[0].0) * ratio,
                    segment[0].1 + (segment[1].1 - segment[0].1) * ratio,
                    0.0,
                )
            })
        })
}

fn pad_has_direct_zone_stitch(
    project: &Project,
    zone: &core_rs::BoardZone,
    pad: &BoardPad,
    regions: &[crate::common::pour_geometry::CopperRegion],
) -> bool {
    use crate::common::connectivity::{
        trace_touches_pad, traces_touch, via_touches_outer_land, via_touches_trace,
    };

    let layer = if pad.side == "back" { "back_copper" } else { "front_copper" };
    let target: Vec<_> = regions
        .iter()
        .filter(|r| {
            r.layer == zone.layer && r.net_name == zone.net_name && r.zone_ids.contains(&zone.id)
        })
        .collect();
    if target.is_empty() {
        return false;
    }
    let same_layer = layer == zone.layer;
    if same_layer && target.iter().any(|r| {
        r.may_contact(&pad.bounds()) && r.contacts_pad_land(pad.land())
    }) {
        return true;
    }
    let vias: Vec<_> = project.board.vias.iter().filter(|via| {
        via.net_name.as_deref() == Some(zone.net_name.as_str())
            && via.diameter_on(layer) > via.drill
            && via.diameter_on(&zone.layer) > via.drill
    }).collect();
    let lands_in_zone = |via: &BoardVia| target.iter().any(|r| r.contacts_via(via));
    if !same_layer && vias.is_empty() {
        return false;
    }
    if vias.iter().any(|v| via_touches_outer_land(v, pad.land(), layer) && lands_in_zone(v)) {
        return true;
    }
    let traces: Vec<_> = project.board.traces.iter().filter(|t| {
        t.layer == layer && t.net_name.as_deref() == Some(zone.net_name.as_str())
    }).collect();
    let mut visited: Vec<_> = traces.iter().map(|t| trace_touches_pad(t, pad)).collect();
    let mut pending: Vec<_> = (0..traces.len()).filter(|&i| visited[i]).collect();
    while let Some(i) = pending.pop() {
        if (same_layer && target.iter().any(|r| r.contacts_trace(traces[i])))
            || vias.iter().any(|v| via_touches_trace(v, traces[i]) && lands_in_zone(v))
        {
            return true;
        }
        for (j, t) in traces.iter().enumerate() {
            if !visited[j] && traces_touch(traces[i], t) {
                visited[j] = true;
                pending.push(j);
            }
        }
    }
    false
}

fn pour_stitch_geometry(project: &Project, net_name: &str) -> (f64, f64, f64) {
    let default_via = ViaSpec::from_rules(&project.design_rules);
    let setting = project
        .board
        .net_settings
        .iter()
        .find(|setting| setting.net_name == net_name);
    let width = super::nets::preferred_trace_width(
        project,
        net_name,
        project.design_rules.default_track_width,
    );
    let diameter = setting
        .and_then(|setting| setting.via_diameter)
        .unwrap_or(default_via.diameter)
        .max(project.design_rules.min_via_diameter);
    let drill = setting
        .and_then(|setting| setting.via_drill)
        .unwrap_or(default_via.drill)
        .max(project.design_rules.min_via_drill)
        .min(diameter - 0.5);
    (width, diameter, drill)
}

fn pour_stitch_stub_width(project: &Project, preferred_width: f64, pad: &BoardPad) -> f64 {
    preferred_width
        .min(pad.w.min(pad.h))
        .max(project.design_rules.min_track_width)
}

fn pour_stitch_fallback_via_geometry(
    project: &Project,
    preferred_diameter: f64,
) -> Option<(f64, f64)> {
    let diameter = project.design_rules.min_via_diameter;
    if diameter + 1e-9 >= preferred_diameter {
        return None;
    }
    let drill = project.design_rules.min_via_drill.min(diameter - 0.5);
    (diameter > 0.5 && drill > 0.0 && drill < diameter).then_some((diameter, drill))
}

fn pour_stitch_candidates(
    project: &Project,
    pad: &BoardPad,
    via_diameter: f64,
) -> Vec<(f64, f64)> {
    let via_radius = via_diameter / 2.0;
    let step = via_diameter + project.design_rules.min_via_clearance;
    // The pad, dogbone and via are the same net. Plane clearance belongs at
    // the zone boundary, not between these connected features; using it here
    // pushed dense paired power pads into their neighbours. Leave only a
    // small fabrication gap before the annulus, bridged by the trace.
    let dogbone_gap = project.design_rules.min_track_width / 2.0;
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let (c22, s22) = (0.923_879_532_5, 0.382_683_432_4);
    let mut directions = vec![
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (d, d),
        (d, -d),
        (-d, d),
        (-d, -d),
        (c22, s22),
        (c22, -s22),
        (-c22, s22),
        (-c22, -s22),
        (s22, c22),
        (s22, -c22),
        (-s22, c22),
        (-s22, -c22),
    ];
    let outward = (pad.cx - pad.part_cx, pad.cy - pad.part_cy);
    directions.sort_by(|a, b| {
        let a_dot = a.0 * outward.0 + a.1 * outward.1;
        let b_dot = b.0 * outward.0 + b.1 * outward.1;
        b_dot.total_cmp(&a_dot)
    });
    let mut candidates = Vec::with_capacity(96);
    for ring in 0..6 {
        for (ux, uy) in &directions {
            let x_exit = if ux.abs() > 1e-9 {
                pad.w / 2.0 / ux.abs()
            } else {
                f64::INFINITY
            };
            let y_exit = if uy.abs() > 1e-9 {
                pad.h / 2.0 / uy.abs()
            } else {
                f64::INFINITY
            };
            let distance = x_exit.min(y_exit) + via_radius + dogbone_gap + ring as f64 * step;
            candidates.push((pad.cx + ux * distance, pad.cy + uy * distance));
        }
    }
    candidates
}

fn pour_stitch_candidate_paths(pad: &BoardPad, vx: f64, vy: f64) -> Vec<Vec<(f64, f64)>> {
    let start = (pad.cx, pad.cy);
    let end = (vx, vy);
    let mut paths = vec![vec![start, end]];
    if (vx - pad.cx).abs() > 1e-6 && (vy - pad.cy).abs() > 1e-6 {
        paths.push(vec![start, (vx, pad.cy), end]);
        paths.push(vec![start, (pad.cx, vy), end]);
        for fraction in [0.25, 0.5, 0.75] {
            let mid_x = pad.cx + (vx - pad.cx) * fraction;
            let mid_y = pad.cy + (vy - pad.cy) * fraction;
            paths.push(vec![start, (mid_x, pad.cy), (mid_x, vy), end]);
            paths.push(vec![start, (pad.cx, mid_y), (vx, mid_y), end]);
        }
    }
    paths
}

/// Wider orthogonal escapes used only after the compact dogbone search fails.
/// The compact paths stay fast for ordinary pads; these routes can go around a
/// short row of pins or a local trace wall instead of remaining inside the
/// start/end bounding rectangle.
fn pour_stitch_detour_paths(pad: &BoardPad, vx: f64, vy: f64) -> Vec<Vec<(f64, f64)>> {
    let start = (pad.cx, pad.cy);
    let end = (vx, vy);
    let min_x = start.0.min(end.0);
    let max_x = start.0.max(end.0);
    let min_y = start.1.min(end.1);
    let max_y = start.1.max(end.1);
    let mut paths = Vec::with_capacity(16);
    for offset in [6.0, 12.0, 24.0, 40.0] {
        for detour_y in [min_y - offset, max_y + offset] {
            paths.push(vec![start, (start.0, detour_y), (end.0, detour_y), end]);
        }
        for detour_x in [min_x - offset, max_x + offset] {
            paths.push(vec![start, (detour_x, start.1), (detour_x, end.1), end]);
        }
    }
    for path in &mut paths {
        path.dedup_by(|a, b| (a.0 - b.0).abs() <= 1e-9 && (a.1 - b.1).abs() <= 1e-9);
    }
    paths.retain(|path| path.len() >= 2);
    paths
}

fn pad_on_layer(pad: &BoardPad, layer: &str) -> bool {
    match layer {
        "front_copper" => pad.on_side("front"),
        "back_copper" => pad.on_side("back"),
        _ => pad.plated,
    }
}

fn pour_stitch_id_base(zone: &core_rs::BoardZone, pad: &BoardPad, pad_index: usize) -> String {
    let occurrence = format!(
        "{}-{}",
        pad.component_path.as_deref().unwrap_or(&pad.component_id),
        pad.pin
    );
    format!(
        "pour-stitch-{}-{}",
        zone.id,
        format!("{}-p{pad_index}-x{:.3}-y{:.3}", occurrence, pad.cx, pad.cy)
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-")
    )
}

#[derive(Clone, Copy)]
struct StitchObstacles<'a> {
    project: &'a Project,
    pads: &'a [BoardPad],
    planned_traces: &'a [BoardTrace],
    planned_vias: &'a [BoardVia],
}

fn stitch_path_clear(
    StitchObstacles {
        project,
        pads,
        planned_traces,
        planned_vias,
    }: StitchObstacles<'_>,
    net: &str,
    pad: &BoardPad,
    width: f64,
    diameter: f64,
    path: &[(f64, f64)],
) -> bool {
    let Some(&(vx, vy)) = path.last() else {
        return false;
    };
    if path.len() < 2 {
        return false;
    }
    let layer = if pad.side == "back" {
        "back_copper"
    } else {
        "front_copper"
    };
    let dr = &project.design_rules;
    let foreign_trace = |trace: &BoardTrace| {
        trace.net_name.as_deref() != Some(net)
            && ((trace.layer == layer
                && path.windows(2).any(|segment| {
                    segment_segment_distance(
                        segment[0],
                        segment[1],
                        (trace.x1, trace.y1),
                        (trace.x2, trace.y2),
                    ) < width / 2.0 + trace.width / 2.0 + dr.min_clearance
                }))
                || point_segment_distance(vx, vy, trace.x1, trace.y1, trace.x2, trace.y2)
                    < diameter / 2.0 + trace.width / 2.0 + dr.min_via_track_clearance)
    };
    if project.board.traces.iter().any(foreign_trace)
        || planned_traces.iter().any(|trace| {
            trace.net_name.as_deref() != Some(net)
                && ((trace.layer == layer
                    && path.windows(2).any(|segment| {
                        segment_segment_distance(
                            segment[0],
                            segment[1],
                            (trace.x1, trace.y1),
                            (trace.x2, trace.y2),
                        ) < width / 2.0 + trace.width / 2.0 + dr.min_clearance
                    }))
                    || point_segment_distance(vx, vy, trace.x1, trace.y1, trace.x2, trace.y2)
                        < diameter / 2.0 + trace.width / 2.0 + dr.min_via_track_clearance)
        })
    {
        return false;
    }
    if pads.iter().any(|other| {
        other.net.as_deref() != Some(net)
            && ((pad_on_layer(other, layer)
                && path.windows(2).any(|segment| {
                    segment_rect_distance(
                        segment[0],
                        segment[1],
                        other.cx,
                        other.cy,
                        other.w / 2.0,
                        other.h / 2.0,
                    ) < width / 2.0 + dr.pad_track_clearance(other.plated)
                }))
                || point_rect_distance(vx, vy, other.cx, other.cy, other.w / 2.0, other.h / 2.0)
                    < diameter / 2.0 + dr.min_via_pad_clearance)
    }) {
        return false;
    }
    let mut vias = project.board.vias.iter().chain(planned_vias.iter());
    !vias.any(|via| {
        (via.net_name.as_deref() != Some(net)
            && path.windows(2).any(|segment| {
                point_segment_distance(
                    via.x,
                    via.y,
                    segment[0].0,
                    segment[0].1,
                    segment[1].0,
                    segment[1].1,
                ) < via.diameter / 2.0 + width / 2.0 + dr.min_via_track_clearance
            }))
            || (via.x - vx).hypot(via.y - vy)
                < via.diameter / 2.0 + diameter / 2.0 + dr.min_via_clearance
    })
}

fn stitch_trace_path_clear(
    StitchObstacles {
        project,
        pads,
        planned_traces,
        planned_vias,
    }: StitchObstacles<'_>,
    net: &str,
    layer: &str,
    width: f64,
    path: &[(f64, f64)],
) -> bool {
    if path.len() < 2 {
        return false;
    }
    let dr = &project.design_rules;
    let hits_foreign_trace = |trace: &BoardTrace| {
        trace.layer == layer
            && trace.net_name.as_deref() != Some(net)
            && path.windows(2).any(|segment| {
                segment_segment_distance(
                    segment[0],
                    segment[1],
                    (trace.x1, trace.y1),
                    (trace.x2, trace.y2),
                ) < width / 2.0 + trace.width / 2.0 + dr.min_clearance
            })
    };
    if project.board.traces.iter().any(hits_foreign_trace)
        || planned_traces.iter().any(hits_foreign_trace)
    {
        return false;
    }
    if pads.iter().any(|other| {
        other.net.as_deref() != Some(net)
            && pad_on_layer(other, layer)
            && path.windows(2).any(|segment| {
                segment_rect_distance(
                    segment[0],
                    segment[1],
                    other.cx,
                    other.cy,
                    other.w / 2.0,
                    other.h / 2.0,
                ) < width / 2.0 + dr.pad_track_clearance(other.plated)
            })
    }) {
        return false;
    }
    !project
        .board
        .vias
        .iter()
        .chain(planned_vias.iter())
        .any(|via| {
            via.net_name.as_deref() != Some(net)
                && path.windows(2).any(|segment| {
                    point_segment_distance(
                        via.x,
                        via.y,
                        segment[0].0,
                        segment[0].1,
                        segment[1].0,
                        segment[1].1,
                    ) < via.diameter / 2.0 + width / 2.0 + dr.min_via_track_clearance
                })
        })
}


fn selected_stitch_zones<'a>(
    project: &'a Project,
    zone_ids: Option<&[String]>,
) -> Result<Vec<&'a core_rs::BoardZone>, String> {
    let wanted = zone_ids.map(|ids| ids.iter().collect::<BTreeSet<_>>());
    if zone_ids.is_some_and(|ids| wanted.as_ref().is_some_and(|set| set.len() != ids.len())) {
        return Err("zone_ids must not contain duplicates".to_string());
    }
    let mut zones: Vec<_> = project
        .board
        .zones
        .iter()
        .filter(|zone| copper_layers(project.board.layer_count).contains(&zone.layer))
        .filter(|zone| wanted.as_ref().is_none_or(|ids| ids.contains(&zone.id)))
        .collect();
    if let Some(ids) = wanted.as_ref() {
        if ids.len() != zones.len() {
            return Err(
                "zone_ids must name existing copper zones in the board stackup".to_string(),
            );
        }
        let order: HashMap<_, _> = zone_ids
            .expect("wanted is present only when zone_ids is present")
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect();
        zones.sort_by_key(|zone| order[zone.id.as_str()]);
    } else {
        zones.sort_by(|a, b| a.id.cmp(&b.id));
    }
    Ok(zones)
}

/// Build, without mutating the board, deterministic SMD dogbone/via stitches
/// into selected copper zones, including front and back pours. Manual copper
/// is deliberately never removed.
/// Explicit zone order is preserved so callers can prioritize the scarcer
/// plane when two power nets compete for the same dense escape channels.
pub fn build_pour_stitch_changeset(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    zone_ids: Option<&[String]>,
) -> Result<PourStitchPlan, String> {
    let zones = selected_stitch_zones(project, zone_ids)?;
    let fill = crate::common::pour_geometry::resolved_copper_regions(project, library);
    let mut pads = resolve_board_pads(project, library);
    pads.sort_by(|a, b| {
        (
            a.component_path.as_deref().unwrap_or(""),
            a.component_id.as_str(),
            a.pin.as_str(),
        )
            .cmp(&(
                b.component_path.as_deref().unwrap_or(""),
                b.component_id.as_str(),
                b.pin.as_str(),
            ))
            .then_with(|| a.cx.total_cmp(&b.cx))
            .then_with(|| a.cy.total_cmp(&b.cy))
            .then_with(|| a.w.total_cmp(&b.w))
            .then_with(|| a.h.total_cmp(&b.h))
    });
    let mut operations = Vec::new();
    let mut trace_ids = Vec::new();
    let mut via_ids = Vec::new();
    let mut skipped = Vec::new();
    for zone in zones {
        let (preferred_width, via_diameter, via_drill) =
            pour_stitch_geometry(project, &zone.net_name);
        let mut pending = Vec::new();
        for (pad_index, pad) in pads
            .iter()
            .filter(|pad| !pad.plated && pad.net.as_deref() == Some(&zone.net_name))
            .enumerate()
        {
            let occurrence = format!(
                "{}-{}",
                pad.component_path.as_deref().unwrap_or(&pad.component_id),
                pad.pin
            );
            let has_path = pad_has_direct_zone_stitch(project, zone, pad, &fill);
            if has_path {
                skipped.push(format!(
                    "{}/{}@{:.3},{:.3}: already stitched",
                    zone.id, occurrence, pad.cx, pad.cy
                ));
                continue;
            }
            let width = pour_stitch_stub_width(project, preferred_width, pad);
            let planned_traces: Vec<_> = operations
                .iter()
                .filter_map(|op| {
                    if let ChangeSetOperation::AddTrace { trace } = op {
                        Some(trace.clone())
                    } else {
                        None
                    }
                })
                .collect();
            let planned_vias: Vec<_> = operations
                .iter()
                .filter_map(|op| {
                    if let ChangeSetOperation::AddVia { via } = op {
                        Some(via.clone())
                    } else {
                        None
                    }
                })
                .collect();
            let Some(path) = pour_stitch_candidates(project, pad, via_diameter)
                .into_iter()
                .flat_map(|(x, y)| pour_stitch_candidate_paths(pad, x, y))
                .find(|path| {
                    let (x, y) = *path.last().expect("candidate paths are non-empty");
                    point_in_zone_with_margin(zone, x, y, via_diameter / 2.0 + zone.clearance)
                        && stitch_path_inside_zone(zone, path)
                        && stitch_path_clear(
                            StitchObstacles {
                                project,
                                pads: &pads,
                                planned_traces: &planned_traces,
                                planned_vias: &planned_vias,
                            },
                            &zone.net_name,
                            pad,
                            width,
                            via_diameter,
                            path,
                        )
                })
            else {
                pending.push((pad_index, pad, occurrence, width));
                continue;
            };
            let base = pour_stitch_id_base(zone, pad, pad_index);
            let (vx, vy) = *path.last().expect("candidate paths are non-empty");
            let via_id = format!("{base}-via");
            via_ids.push(via_id.clone());
            for (segment_index, segment) in path.windows(2).enumerate() {
                let trace_id = if path.len() == 2 {
                    format!("{base}-stub")
                } else {
                    format!("{base}-stub-{segment_index}")
                };
                trace_ids.push(trace_id.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: BoardTrace {
                        id: trace_id,
                        layer: if pad.side == "back" {
                            "back_copper"
                        } else {
                            "front_copper"
                        }
                        .to_string(),
                        width,
                        net_name: Some(zone.net_name.clone()),
                        x1: segment[0].0,
                        y1: segment[0].1,
                        x2: segment[1].0,
                        y2: segment[1].1,
                    },
                });
            }
            operations.push(ChangeSetOperation::AddVia {
                via: BoardVia {
                    id: via_id,
                    x: vx,
                    y: vy,
                    diameter: via_diameter,
                    drill: via_drill,
                    net_name: Some(zone.net_name.clone()),
                    stack: None,
                },
            });
        }
        for (pad_index, pad, occurrence, width) in pending {
            let planned_traces: Vec<_> = operations
                .iter()
                .filter_map(|op| {
                    if let ChangeSetOperation::AddTrace { trace } = op {
                        Some(trace.clone())
                    } else {
                        None
                    }
                })
                .collect();
            let planned_vias: Vec<_> = operations
                .iter()
                .filter_map(|op| {
                    if let ChangeSetOperation::AddVia { via } = op {
                        Some(via.clone())
                    } else {
                        None
                    }
                })
                .collect();
            let layer = if pad.side == "back" {
                "back_copper"
            } else {
                "front_copper"
            };
            let detour_path = pour_stitch_candidates(project, pad, via_diameter)
                .into_iter()
                .flat_map(|(x, y)| pour_stitch_detour_paths(pad, x, y))
                .find(|path| {
                    let (x, y) = *path.last().expect("detour paths are non-empty");
                    point_in_zone_with_margin(zone, x, y, via_diameter / 2.0 + zone.clearance)
                        && stitch_path_inside_zone(zone, path)
                        && stitch_path_clear(
                            StitchObstacles {
                                project,
                                pads: &pads,
                                planned_traces: &planned_traces,
                                planned_vias: &planned_vias,
                            },
                            &zone.net_name,
                            pad,
                            width,
                            via_diameter,
                            path,
                        )
                });
            if let Some(path) = detour_path {
                let base = pour_stitch_id_base(zone, pad, pad_index);
                let (vx, vy) = *path.last().expect("detour paths are non-empty");
                let via_id = format!("{base}-via");
                via_ids.push(via_id.clone());
                for (segment_index, segment) in path.windows(2).enumerate() {
                    let trace_id = format!("{base}-detour-{segment_index}");
                    trace_ids.push(trace_id.clone());
                    operations.push(ChangeSetOperation::AddTrace {
                        trace: BoardTrace {
                            id: trace_id,
                            layer: layer.to_string(),
                            width,
                            net_name: Some(zone.net_name.clone()),
                            x1: segment[0].0,
                            y1: segment[0].1,
                            x2: segment[1].0,
                            y2: segment[1].1,
                        },
                    });
                }
                operations.push(ChangeSetOperation::AddVia {
                    via: BoardVia {
                        id: via_id,
                        x: vx,
                        y: vy,
                        diameter: via_diameter,
                        drill: via_drill,
                        net_name: Some(zone.net_name.clone()),
                        stack: None,
                    },
                });
                continue;
            }
            if let Some((fallback_diameter, fallback_drill)) =
                pour_stitch_fallback_via_geometry(project, via_diameter)
            {
                let fallback_path = pour_stitch_candidates(project, pad, fallback_diameter)
                    .into_iter()
                    .flat_map(|(x, y)| {
                        let mut paths = pour_stitch_candidate_paths(pad, x, y);
                        paths.extend(pour_stitch_detour_paths(pad, x, y));
                        paths
                    })
                    .find(|path| {
                        let (x, y) = *path.last().expect("fallback paths are non-empty");
                        point_in_zone_with_margin(
                            zone,
                            x,
                            y,
                            fallback_diameter / 2.0 + zone.clearance,
                        ) && stitch_path_inside_zone(zone, path)
                            && stitch_path_clear(
                                StitchObstacles {
                                    project,
                                    pads: &pads,
                                    planned_traces: &planned_traces,
                                    planned_vias: &planned_vias,
                                },
                                &zone.net_name,
                                pad,
                                width,
                                fallback_diameter,
                                path,
                            )
                    });
                if let Some(path) = fallback_path {
                    let base = pour_stitch_id_base(zone, pad, pad_index);
                    let (vx, vy) = *path.last().expect("fallback paths are non-empty");
                    let via_id = format!("{base}-neckdown-via");
                    via_ids.push(via_id.clone());
                    for (segment_index, segment) in path.windows(2).enumerate() {
                        let trace_id = format!("{base}-neckdown-{segment_index}");
                        trace_ids.push(trace_id.clone());
                        operations.push(ChangeSetOperation::AddTrace {
                            trace: BoardTrace {
                                id: trace_id,
                                layer: layer.to_string(),
                                width,
                                net_name: Some(zone.net_name.clone()),
                                x1: segment[0].0,
                                y1: segment[0].1,
                                x2: segment[1].0,
                                y2: segment[1].1,
                            },
                        });
                    }
                    operations.push(ChangeSetOperation::AddVia {
                        via: BoardVia {
                            id: via_id,
                            x: vx,
                            y: vy,
                            diameter: fallback_diameter,
                            drill: fallback_drill,
                            net_name: Some(zone.net_name.clone()),
                            stack: None,
                        },
                    });
                    continue;
                }
            }
            let mut targets: Vec<(f64, f64)> = planned_traces
                .iter()
                .filter(|trace| {
                    trace.layer == layer
                        && trace.net_name.as_deref() == Some(zone.net_name.as_str())
                })
                .flat_map(|trace| [(trace.x1, trace.y1), (trace.x2, trace.y2)])
                .chain(
                    planned_vias
                        .iter()
                        .filter(|via| via.net_name.as_deref() == Some(zone.net_name.as_str()))
                        .map(|via| (via.x, via.y)),
                )
                .filter(|point| (point.0 - pad.cx).hypot(point.1 - pad.cy) >= 3.0)
                .collect();
            targets.sort_by(|a, b| {
                let a_distance = (a.0 - pad.cx).hypot(a.1 - pad.cy);
                let b_distance = (b.0 - pad.cx).hypot(b.1 - pad.cy);
                a_distance
                    .total_cmp(&b_distance)
                    .then_with(|| a.0.total_cmp(&b.0))
                    .then_with(|| a.1.total_cmp(&b.1))
            });
            targets.dedup_by(|a, b| (a.0 - b.0).abs() <= 1e-6 && (a.1 - b.1).abs() <= 1e-6);
            let path = targets.into_iter().find_map(|(x, y)| {
                pour_stitch_candidate_paths(pad, x, y)
                    .into_iter()
                    .find(|path| {
                        stitch_path_inside_zone(zone, path)
                            && stitch_trace_path_clear(
                                StitchObstacles {
                                    project,
                                    pads: &pads,
                                    planned_traces: &planned_traces,
                                    planned_vias: &planned_vias,
                                },
                                &zone.net_name,
                                layer,
                                width,
                                path,
                            )
                    })
            });
            let Some(path) = path else {
                skipped.push(format!(
                    "{}/{}@{:.3},{:.3}: no in-zone dogbone or fan-in",
                    zone.id, occurrence, pad.cx, pad.cy
                ));
                continue;
            };
            let base = pour_stitch_id_base(zone, pad, pad_index);
            for (segment_index, segment) in path.windows(2).enumerate() {
                let trace_id = if path.len() == 2 {
                    format!("{base}-fanin")
                } else {
                    format!("{base}-fanin-{segment_index}")
                };
                trace_ids.push(trace_id.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: BoardTrace {
                        id: trace_id,
                        layer: layer.to_string(),
                        width,
                        net_name: Some(zone.net_name.clone()),
                        x1: segment[0].0,
                        y1: segment[0].1,
                        x2: segment[1].0,
                        y2: segment[1].1,
                    },
                });
            }
        }
    }
    Ok(PourStitchPlan {
        changeset: ChangeSet {
            id: "pour-stitch".to_string(),
            author: "pcb-pour".to_string(),
            rationale: Some("stitch SMD pads to selected copper pours".to_string()),
            created_at: String::new(),
            operations,
        },
        trace_ids,
        via_ids,
        skipped,
    })
}

/// Connect each poured-net pad that sits on a different copper layer than its
/// plane to that plane with a stitching via (plus a short stub from the pad).
/// A through-hole pad already reaches both layers and is left alone.
///
/// The via goes only where it lands inside one of the net's zones and clears
/// every foreign pad (on any side — the barrel goes through), track and via,
/// using the same candidate search as `build_pour_stitch_changeset`. A pad with
/// no legal spot is left unstitched so connectivity reports it, rather than
/// drilled on top of another net. Point-to-point copper the caller drew on a
/// poured net (e.g. a Kelvin sense track) is kept. Idempotent: only copper this
/// pass created earlier is replaced. Returns the via count added.
pub fn stitch_pour_vias(
    project: &mut Project,
    library: &HashMap<String, ComponentFootprint>,
) -> usize {
    // A pad fanout always has at least one stub. Island bridges also use
    // "stitch-" via IDs and must survive both passes of the autorouter.
    let mut pad_vias = HashMap::new();
    project.board.traces.retain(|trace| {
        let Some(net) = trace.net_name.as_deref() else {
            return true;
        };
        let Some(suffix) = trace
            .id
            .strip_prefix("stitch-t-")
            .and_then(|id| id.strip_prefix(net))
            .and_then(|id| id.strip_prefix('-'))
        else {
            return true;
        };
        let mut fields = suffix.split('-');
        let seq = fields.next().unwrap_or_default();
        let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !numeric(seq) || fields.next().is_some_and(|s| !numeric(s)) || fields.next().is_some() {
            return true;
        }
        pad_vias.insert(format!("stitch-{net}-{seq}"), net.to_owned());
        false
    });
    project.board.vias.retain(|v| {
        !pad_vias
            .get(&v.id)
            .is_some_and(|net| Some(net) == v.net_name.as_ref())
    });
    if project.board.zones.is_empty() {
        return 0;
    }
    let pads = resolve_board_pads(project, library);
    let fill = crate::common::pour_geometry::resolved_copper_regions(project, library);
    let (vias, traces) = plan_plane_stitches(project, &pads, &fill);
    let added = vias.len();
    project.board.vias.extend(vias);
    project.board.traces.extend(traces);
    added
}

/// Stitch copper for `stitch_pour_vias`, planned against the current board
/// without mutating it.
fn plan_plane_stitches(
    project: &Project,
    pads: &[BoardPad],
    fill: &[crate::common::pour_geometry::CopperRegion],
) -> (Vec<BoardVia>, Vec<BoardTrace>) {
    let stackup = copper_layers(project.board.layer_count);
    let mut net_zones = HashMap::new();
    for zone in project
        .board
        .zones
        .iter()
        .filter(|zone| stackup.contains(&zone.layer))
    {
        net_zones.entry(&zone.net_name).or_insert_with(Vec::new).push(zone);
    }
    if net_zones.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut new_vias: Vec<BoardVia> = Vec::new();
    let mut new_traces: Vec<BoardTrace> = Vec::new();
    let mut seq = 0usize;
    let mut ids: BTreeSet<String> = project
        .board
        .vias
        .iter()
        .map(|v| v.id.clone())
        .chain(project.board.traces.iter().map(|t| t.id.clone()))
        .collect();

    for pad in pads {
        let Some(net_name) = &pad.net else {
            continue;
        };
        let Some(zones) = net_zones.get(net_name) else { continue };
        if pad.plated {
            continue;
        }
        if zones.iter().any(|zone| pad_has_direct_zone_stitch(project, zone, pad, fill)) {
            continue;
        }
        let pad_layer = if pad.side == "back" { "back_copper" } else { "front_copper" };
        let (preferred_width, diameter, drill) = pour_stitch_geometry(project, net_name);
        let width = pour_stitch_stub_width(project, preferred_width, pad);
        let lands_clear = |zone: &core_rs::BoardZone, path: &Vec<(f64, f64)>| {
            let (x, y) = *path.last().expect("candidate paths are non-empty");
            point_in_zone_with_margin(zone, x, y, diameter / 2.0 + zone.clearance)
                && stitch_path_clear(
                    StitchObstacles {
                        project,
                        pads,
                        planned_traces: &new_traces,
                        planned_vias: &new_vias,
                    },
                    &zone.net_name,
                    pad,
                    width,
                    diameter,
                    path,
                )
        };
        let found = zones.iter()
            .filter(|zone| zone.layer != pad_layer)
            .find_map(|zone| {
                let candidates = pour_stitch_candidates(project, pad, diameter);
                candidates
                    .iter()
                    .flat_map(|&(x, y)| pour_stitch_candidate_paths(pad, x, y))
                    .chain(
                        candidates
                            .iter()
                            .flat_map(|&(x, y)| pour_stitch_detour_paths(pad, x, y)),
                    )
                    .find(|path| lands_clear(zone, path))
            });
        let Some(path) = found else {
            continue;
        };
        let (via_id, stub_ids) = loop {
            seq += 1;
            let via_id = format!("stitch-{net_name}-{seq}");
            let stub_ids: Vec<_> = (0..path.len() - 1)
                .map(|index| {
                    if path.len() == 2 {
                        format!("stitch-t-{net_name}-{seq}")
                    } else {
                        format!("stitch-t-{net_name}-{seq}-{index}")
                    }
                })
                .collect();
            if !ids.contains(&via_id) && stub_ids.iter().all(|id| !ids.contains(id)) {
                ids.insert(via_id.clone());
                ids.extend(stub_ids.iter().cloned());
                break (via_id, stub_ids);
            }
        };
        let (vx, vy) = *path.last().expect("candidate paths are non-empty");
        new_vias.push(BoardVia {
            id: via_id,
            x: vx,
            y: vy,
            diameter,
            drill,
            net_name: Some(net_name.clone()),
            stack: None,
        });
        for (id, segment) in stub_ids.into_iter().zip(path.windows(2)) {
            new_traces.push(BoardTrace {
                id,
                layer: pad_layer.to_string(),
                width,
                net_name: Some(net_name.clone()),
                x1: segment[0].0,
                y1: segment[0].1,
                x2: segment[1].0,
                y2: segment[1].1,
            });
        }
    }

    (new_vias, new_traces)
}

