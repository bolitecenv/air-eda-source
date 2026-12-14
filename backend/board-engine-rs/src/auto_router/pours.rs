// Auto-router submodule: pours.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
mod islands;
pub mod necks;
mod power;
pub use power::{plan_supply_with_layer_search, plan_supply_with_returns};
pub use islands::build_island_stitch_changeset;

use super::*;
use crate::common::footprint::*;
use crate::common::geometry::{point_in_polygon, point_segment_distance, segment_segment_distance};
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

fn same_net_smd_via_min_sdf(
    dr: &core_rs::DesignRulesConfig,
    diameter: f64,
    drill: f64,
) -> f64 {
    // Keep a full via-to-pad clearance (solder-mask dam) between an SMD pad
    // and its stitch via, and keep the via drill edge >= 0.16 mm (1.6 canvas
    // units) from the SMD copper edge so JLCPCB DFM_VIA_TO_PAD does not fire.
    (diameter / 2.0 + dr.min_via_pad_clearance).max(drill / 2.0 + 1.6)
}

fn pad_site_key(pad: &BoardPad) -> (i64, i64, String) {
    (
        (pad.cx * 1000.0).round() as i64,
        (pad.cy * 1000.0).round() as i64,
        pad.side.clone(),
    )
}

fn pour_stitch_candidates(
    project: &Project,
    pad: &BoardPad,
    via_diameter: f64,
    via_drill: f64,
) -> Vec<(f64, f64)> {
    let min_sdf = same_net_smd_via_min_sdf(&project.design_rules, via_diameter, via_drill);
    let step = via_diameter + project.design_rules.min_via_clearance;
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let (c22, s22) = (0.923_879_532_5, 0.382_683_432_4);
    let mut directions = vec![
        (1.0, 0.0, false),
        (-1.0, 0.0, false),
        (0.0, 1.0, false),
        (0.0, -1.0, false),
        (d, d, false),
        (d, -d, false),
        (-d, d, false),
        (-d, -d, false),
        (c22, s22, true),
        (c22, -s22, true),
        (-c22, s22, true),
        (-c22, -s22, true),
        (s22, c22, true),
        (s22, -c22, true),
        (-s22, c22, true),
        (-s22, -c22, true),
    ];
    let outward = (pad.cx - pad.part_cx, pad.cy - pad.part_cy);
    directions.sort_by(|a, b| {
        let a_dot = a.0 * outward.0 + a.1 * outward.1;
        let b_dot = b.0 * outward.0 + b.1 * outward.1;
        a.2.cmp(&b.2).then_with(|| b_dot.total_cmp(&a_dot))
    });
    let land = pad.land();
    let (hx, hy, eff_sdf) = if land.right_triangle {
        (pad.w / 2.0, pad.h / 2.0, min_sdf)
    } else {
        (land.hx, land.hy, land.r + min_sdf)
    };
    let (sin_a, cos_a) = pad.angle.to_radians().sin_cos();
    let mut candidates = Vec::with_capacity(96);
    for ring in 0..6 {
        for &(ux, uy, _) in &directions {
            let lux = (ux * cos_a + uy * sin_a).abs();
            let luy = (-ux * sin_a + uy * cos_a).abs();
            let base_dist = if lux > 1e-9 && ((hx + eff_sdf) / lux) * luy <= hy + 1e-9 {
                (hx + eff_sdf) / lux
            } else if luy > 1e-9 && ((hy + eff_sdf) / luy) * lux <= hx + 1e-9 {
                (hy + eff_sdf) / luy
            } else {
                let b = hx * lux + hy * luy;
                let c = hx * hx + hy * hy - eff_sdf * eff_sdf;
                b + (b * b - c).max(0.0).sqrt()
            };
            let distance = base_dist + ring as f64 * step;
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
    drill: f64,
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
    let smd_same_net_sdf = same_net_smd_via_min_sdf(dr, diameter, drill);
    if pads.iter().chain(std::iter::once(pad)).any(|other| {
        let land = other.land();
        if other.net.as_deref() != Some(net) {
            (pad_on_layer(other, layer)
                && path.windows(2).any(|segment| {
                    land.line_gap(
                        [segment[0].0, segment[0].1],
                        [segment[1].0, segment[1].1],
                        width,
                    ) < dr.pad_track_clearance(other.plated) - 1e-6
                }))
                || land.point_sdf(vx, vy) < diameter / 2.0 + dr.min_via_pad_clearance - 1e-6
        } else if other.plated {
            land.point_sdf(vx, vy) < diameter / 2.0 + dr.min_via_pad_clearance - 1e-6
        } else {
            land.point_sdf(vx, vy) < smd_same_net_sdf - 1e-6
        }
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
                < (via.diameter / 2.0 + diameter / 2.0 + dr.min_via_clearance)
                    .max((via.drill + dr.default_via_drill) / 2.0 + dr.min_via_hole_clearance)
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
                other.land().line_gap(
                    [segment[0].0, segment[0].1],
                    [segment[1].0, segment[1].1],
                    width,
                ) < dr.pad_track_clearance(other.plated) - 1e-6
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

#[cfg(test)]
fn stitch_candidate_clear(
    StitchObstacles {
        project,
        pads,
        planned_traces,
        planned_vias,
    }: StitchObstacles<'_>,
    zone: &core_rs::BoardZone,
    pad: &BoardPad,
    width: f64,
    diameter: f64,
    vx: f64,
    vy: f64,
) -> bool {
    let drill = project.design_rules.min_via_drill.min(diameter - 0.5).max(0.0);
    stitch_path_clear(
        StitchObstacles {
            project,
            pads,
            planned_traces,
            planned_vias,
        },
        &zone.net_name,
        pad,
        width,
        diameter,
        drill,
        &[(pad.cx, pad.cy), (vx, vy)],
    )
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
        let mut stitched_sites: BTreeSet<(i64, i64, String)> = BTreeSet::new();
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
            let site_key = pad_site_key(pad);
            if stitched_sites.contains(&site_key) {
                skipped.push(format!(
                    "{}/{}@{:.3},{:.3}: already stitched",
                    zone.id, occurrence, pad.cx, pad.cy
                ));
                continue;
            }
            let has_path = pad_has_direct_zone_stitch(project, zone, pad, &fill);
            if has_path {
                stitched_sites.insert(site_key);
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
            let Some(path) = pour_stitch_candidates(project, pad, via_diameter, via_drill)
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
                            via_drill,
                            path,
                        )
                })
            else {
                pending.push((pad_index, pad, occurrence, width));
                continue;
            };
            stitched_sites.insert(site_key);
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
                        bulge: 0.0,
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
            let site_key = pad_site_key(pad);
            if stitched_sites.contains(&site_key) {
                skipped.push(format!(
                    "{}/{}@{:.3},{:.3}: already stitched",
                    zone.id, occurrence, pad.cx, pad.cy
                ));
                continue;
            }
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
            let detour_path = pour_stitch_candidates(project, pad, via_diameter, via_drill)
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
                            via_drill,
                            path,
                        )
                });
            if let Some(path) = detour_path {
                stitched_sites.insert(site_key);
                let base = pour_stitch_id_base(zone, pad, pad_index);
                let (vx, vy) = *path.last().expect("detour paths are non-empty");
                let via_id = format!("{base}-via");
                via_ids.push(via_id.clone());
                for (segment_index, segment) in path.windows(2).enumerate() {
                    let trace_id = format!("{base}-detour-{segment_index}");
                    trace_ids.push(trace_id.clone());
                    operations.push(ChangeSetOperation::AddTrace {
                        trace: BoardTrace {
                            bulge: 0.0,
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
                let fallback_path =
                    pour_stitch_candidates(project, pad, fallback_diameter, fallback_drill)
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
                                    fallback_drill,
                                    path,
                                )
                        });
                if let Some(path) = fallback_path {
                    stitched_sites.insert(site_key);
                    let base = pour_stitch_id_base(zone, pad, pad_index);
                    let (vx, vy) = *path.last().expect("fallback paths are non-empty");
                    let via_id = format!("{base}-neckdown-via");
                    via_ids.push(via_id.clone());
                    for (segment_index, segment) in path.windows(2).enumerate() {
                        let trace_id = format!("{base}-neckdown-{segment_index}");
                        trace_ids.push(trace_id.clone());
                        operations.push(ChangeSetOperation::AddTrace {
                            trace: BoardTrace {
                                bulge: 0.0,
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
            stitched_sites.insert(site_key);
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
                        bulge: 0.0,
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
    let mut stitched_sites: BTreeSet<(String, i64, i64, String)> = BTreeSet::new();

    for pad in pads {
        let Some(net_name) = &pad.net else {
            continue;
        };
        let Some(zones) = net_zones.get(net_name) else { continue };
        if pad.plated {
            continue;
        }
        let (cx_q, cy_q, side_key) = pad_site_key(pad);
        let site_key = (net_name.clone(), cx_q, cy_q, side_key);
        if stitched_sites.contains(&site_key) {
            continue;
        }
        if zones.iter().any(|zone| pad_has_direct_zone_stitch(project, zone, pad, fill)) {
            stitched_sites.insert(site_key);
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
                    drill,
                    path,
                )
        };
        let found = zones.iter()
            .filter(|zone| zone.layer != pad_layer)
            .find_map(|zone| {
                let candidates = pour_stitch_candidates(project, pad, diameter, drill);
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
        stitched_sites.insert(site_key);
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
                bulge: 0.0,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::geometry::point_rect_distance;

    pub(super) fn test_zone() -> core_rs::BoardZone {
        core_rs::BoardZone {
            id: "zone-vcc-in1".to_string(),
            layer: "in1_copper".to_string(),
            net_name: "VCC".to_string(),
            outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
            clearance: 2.0,
            edge_clearance: 2.0,
            thermal_relief: false,
            spoke_width: 2.5,
        }
    }

    pub(super) fn test_pad() -> BoardPad {
        BoardPad {
            angle: 0.0,
            shape: String::new(),
            roundrect_rratio: 0.25,
            refdes: "U1".to_string(),
            component_id: "u1".to_string(),
            component_path: Some("/top/i/a/c/u1".to_string()),
            pin: "1".to_string(),
            net: Some("VCC".to_string()),
            cx: 20.0,
            cy: 20.0,
            w: 8.0,
            h: 4.0,
            part_cx: 20.0,
            part_cy: 20.0,
            side: "front".to_string(),
            plated: false,
            round: false,
        }
    }

    fn stitch_project(zone_outline: Vec<[f64; 2]>) -> Project {
        let mut project = Project::default();
        project.board.layer_count = 4;
        let mut zone = test_zone();
        zone.outline = zone_outline;
        project.board.zones.push(zone);
        project
    }

    #[test]
    fn plane_stitch_via_clears_a_foreign_pad_on_the_far_side() {
        let project = stitch_project(vec![[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]]);
        // A back-side GND pad sits exactly where a straight +x escape would drill.
        let foreign = BoardPad {
            angle: 0.0,
            shape: String::new(),
            roundrect_rratio: 0.25,
            refdes: "C9".to_string(),
            component_id: "c9".to_string(),
            component_path: Some("/top/c/c9".to_string()),
            net: Some("GND".to_string()),
            cx: 34.0,
            cy: 20.0,
            w: 10.0,
            h: 10.0,
            part_cx: 34.0,
            part_cy: 20.0,
            side: "back".to_string(),
            ..test_pad()
        };
        let pads = [test_pad(), foreign];
        let foreign = &pads[1];
        let fill = crate::common::pour_geometry::resolved_copper_regions(&project, &HashMap::new());
        let (vias, traces) = plan_plane_stitches(&project, &pads, &fill);
        assert_eq!(vias.len(), 1);
        assert!(!traces.is_empty());
        let via = &vias[0];
        let rules = &project.design_rules;
        assert!(
            point_rect_distance(
                via.x,
                via.y,
                foreign.cx,
                foreign.cy,
                foreign.w / 2.0,
                foreign.h / 2.0
            ) >= via.diameter / 2.0 + rules.min_via_pad_clearance
        );
        assert!(point_in_polygon(
            via.x,
            via.y,
            &project.board.zones[0].outline
        ));
    }

    #[test]
    fn plane_stitch_skips_a_pad_whose_plane_does_not_reach_it() {
        let project = stitch_project(vec![
            [500.0, 0.0],
            [600.0, 0.0],
            [600.0, 100.0],
            [500.0, 100.0],
        ]);
        let fill = crate::common::pour_geometry::resolved_copper_regions(&project, &HashMap::new());
        let (vias, traces) = plan_plane_stitches(&project, &[test_pad()], &fill);
        assert!(vias.is_empty());
        assert!(traces.is_empty());
    }

    #[test]
    fn plane_stitch_keeps_drawn_copper_and_replaces_only_its_own() {
        let mut project =
            stitch_project(vec![[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]]);
        let trace = |id: &str| BoardTrace {
            bulge: 0.0,
            id: id.to_string(),
            layer: "front_copper".to_string(),
            width: 2.0,
            net_name: Some("VCC".to_string()),
            x1: 10.0,
            y1: 10.0,
            x2: 30.0,
            y2: 10.0,
        };
        project.board.traces.push(trace("kelvin-sense"));
        project.board.traces.push(trace("stitch-t-VCC-1"));
        project.board.vias.push(BoardVia {
            id: "stitch-VCC-1".to_string(),
            x: 30.0,
            y: 10.0,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("VCC".to_string()),
            stack: None,
        });
        stitch_pour_vias(&mut project, &HashMap::new());
        let ids: Vec<_> = project.board.traces.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["kelvin-sense"]);
        assert!(project.board.vias.is_empty());
    }

    #[test]
    fn whole_board_reroute_preserves_an_island_bridge_and_its_stubs() {
        let mut project = Project::default();
        let stub = BoardTrace {
            bulge: 0.0,
            id: "stitch-island-stub-0".into(),
            layer: "front_copper".into(),
            net_name: Some("GND".into()),
            width: 2.0,
            x1: 40.0,
            y1: 40.0,
            x2: 60.0,
            y2: 40.0,
        };
        let via = BoardVia {
            id: "stitch-island-via-0".into(),
            net_name: Some("GND".into()),
            x: 60.0,
            y: 40.0,
            diameter: 6.0,
            drill: 3.0,
            stack: None,
        };
        project.board.traces.push(stub.clone());
        project.board.vias.push(via.clone());
        let library = HashMap::new();
        for _ in 0..2 {
            autoroute_project(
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
                &ProgressReporter::new(None, "reroute".into()),
            );
            assert_eq!(
                serde_json::json!(project.board.traces),
                serde_json::json!([stub])
            );
            assert_eq!(
                serde_json::json!(project.board.vias),
                serde_json::json!([via])
            );
        }
    }

    #[test]
    fn pad_fanout_skips_an_id_used_by_an_island_via() {
        let mut project =
            stitch_project(vec![[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]]);
        let net = "island-via";
        project.board.zones[0].net_name = net.into();
        project.board.vias.push(BoardVia {
            id: "stitch-island-via-1".into(),
            net_name: Some(net.into()),
            x: 170.0,
            y: 50.0,
            diameter: 6.0,
            drill: 3.0,
            stack: None,
        });
        let pad = BoardPad {
            net: Some(net.into()),
            ..test_pad()
        };
        let fill = crate::common::pour_geometry::resolved_copper_regions(&project, &HashMap::new());
        let (vias, traces) = plan_plane_stitches(&project, &[pad], &fill);
        assert_eq!(vias[0].id, "stitch-island-via-2");
        project.board.vias.extend(vias);
        project.board.traces.extend(traces);
        stitch_pour_vias(&mut project, &HashMap::new());
        assert_eq!(project.board.vias.len(), 1);
        assert_eq!(project.board.vias[0].id, "stitch-island-via-1");
    }

    #[test]
    fn custom_stitch_builder_is_read_only_and_empty_without_copper_zones() {
        let project = Project::default();
        let plan = build_pour_stitch_changeset(&project, &HashMap::new(), None).unwrap();
        assert!(plan.changeset.operations.is_empty());
        assert!(plan.trace_ids.is_empty());
        assert!(plan.via_ids.is_empty());
        assert!(project.board.traces.is_empty());
        assert!(project.board.vias.is_empty());
    }

    #[test]
    fn explicit_stitch_zone_order_is_preserved_and_duplicates_are_rejected() {
        let mut project = Project::default();
        project.board.layer_count = 4;
        let mut zone_b = test_zone();
        zone_b.id = "zone-b".to_string();
        let mut zone_a = test_zone();
        zone_a.id = "zone-a".to_string();
        zone_a.layer = "in2_copper".to_string();
        project.board.zones = vec![zone_b, zone_a];

        let requested = ["zone-b".to_string(), "zone-a".to_string()];
        let selected = selected_stitch_zones(&project, Some(&requested)).unwrap();
        assert_eq!(
            selected
                .iter()
                .map(|zone| zone.id.as_str())
                .collect::<Vec<_>>(),
            ["zone-b", "zone-a"]
        );
        let selected = selected_stitch_zones(&project, None).unwrap();
        assert_eq!(
            selected
                .iter()
                .map(|zone| zone.id.as_str())
                .collect::<Vec<_>>(),
            ["zone-a", "zone-b"]
        );
        let duplicates = ["zone-a".to_string(), "zone-a".to_string()];
        assert!(selected_stitch_zones(&project, Some(&duplicates)).is_err());
    }

    #[test]
    fn outer_copper_zone_is_selected_for_smd_dogbone_stitching() {
        let mut project = Project::default();
        let mut zone = test_zone();
        zone.id = "zone-5v-front".to_string();
        zone.layer = "front_copper".to_string();
        zone.net_name = "+5V".to_string();
        project.board.zones.push(zone);

        let requested = ["zone-5v-front".to_string()];
        let selected = selected_stitch_zones(&project, Some(&requested)).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].layer, "front_copper");
        assert_eq!(selected[0].net_name, "+5V");
    }

    #[test]
    fn explicit_stitch_zones_reject_unknown_and_non_copper_layers() {
        let mut project = Project::default();
        let mut non_copper = test_zone();
        non_copper.id = "zone-silk".to_string();
        non_copper.layer = "front_silkscreen".to_string();
        project.board.zones.push(non_copper);

        let unknown = ["zone-missing".to_string()];
        assert_eq!(
            selected_stitch_zones(&project, Some(&unknown)).unwrap_err(),
            "zone_ids must name existing copper zones in the board stackup"
        );
        let requested_non_copper = ["zone-silk".to_string()];
        assert_eq!(
            selected_stitch_zones(&project, Some(&requested_non_copper)).unwrap_err(),
            "zone_ids must name existing copper zones in the board stackup"
        );
    }

    #[test]
    fn disconnected_surface_zone_keeps_the_inner_plane_escape() {
        let mut project = stitch_project(test_zone().outline);
        let mut surface = test_zone();
        surface.layer = "front_copper".into();
        surface.id = "surface".into();
        surface.outline = vec![[50., 0.], [100., 0.], [100., 100.], [50., 100.]];
        project.board.zones.push(surface);
        let pads = [test_pad()];
        let planned = |p: &Project| {
            let fill = crate::common::pour_geometry::resolved_copper_regions(p, &HashMap::new());
            plan_plane_stitches(p, &pads, &fill).0.len()
        };
        assert_eq!(planned(&project), 1);
        project.board.zones[1].outline = test_zone().outline;
        assert_eq!(planned(&project), 0);
    }

    #[test]
    fn outer_stitch_uses_contact_with_selected_fill_or_a_connected_trace() {
        let mut zone = test_zone();
        zone.layer = "front_copper".into();
        let mut project = stitch_project(zone.outline.clone());
        project.board.zones = vec![zone.clone()];
        let stitched = |p: &Project, pad: &BoardPad| {
            let fill = crate::common::pour_geometry::resolved_copper_regions(p, &HashMap::new());
            pad_has_direct_zone_stitch(p, &zone, pad, &fill)
        };
        let pad = test_pad();
        assert!(stitched(&project, &pad));
        assert!(!stitched(&project, &BoardPad { side: "back".into(), ..test_pad() }));
        project.board.zones[0].id = "other".into();
        assert!(!stitched(&project, &pad));
        project.board.zones[0].id = zone.id.clone();
        project.board.zones[0].outline = vec![[36., 0.], [100., 0.], [100., 100.], [36., 100.]];
        assert!(!stitched(&project, &pad));
        for (id, x1, x2) in [("pad-stub", 20., 30.), ("to-zone", 30., 50.)] {
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: id.into(), layer: zone.layer.clone(), net_name: Some("VCC".into()),
                x1, x2, y1: 20., y2: 20., width: 2.,
            });
        }
        assert!(stitched(&project, &pad));
        project.board.traces[1].x1 = 34.;
        assert!(!stitched(&project, &pad));
    }

    #[test]
    fn bare_trace_into_zone_is_not_an_existing_pour_stitch() {
        let mut project = stitch_project(test_zone().outline);
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "stub".to_string(),
            layer: "front_copper".to_string(),
            width: 2.0,
            net_name: Some("VCC".to_string()),
            x1: 20.0,
            y1: 20.0,
            x2: 40.0,
            y2: 20.0,
        });
        assert!(!pad_has_direct_zone_stitch(
            &project,
            &test_zone(),
            &test_pad(),
            &crate::common::pour_geometry::resolved_copper_regions(&project, &HashMap::new()),
        ));
    }

    #[test]
    fn direct_pad_trace_and_via_is_an_existing_inner_stitch() {
        let mut project = stitch_project(test_zone().outline);
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "stub".to_string(),
            layer: "front_copper".to_string(),
            width: 2.0,
            net_name: Some("VCC".to_string()),
            x1: 20.0,
            y1: 20.0,
            x2: 40.0,
            y2: 20.0,
        });
        project.board.vias.push(BoardVia {
            id: "via".to_string(),
            x: 40.0,
            y: 20.0,
            diameter: 8.0,
            drill: 4.0,
            net_name: Some("VCC".to_string()),
            stack: None,
        });
        assert!(pad_has_direct_zone_stitch(
            &project,
            &test_zone(),
            &test_pad(),
            &crate::common::pour_geometry::resolved_copper_regions(&project, &HashMap::new()),
        ));
    }

    #[test]
    fn dogleg_trace_chain_and_via_is_an_existing_inner_stitch() {
        let mut project = stitch_project(test_zone().outline);
        for (id, x1, y1, x2, y2) in [
            ("stub-0", 20.0, 20.0, 30.0, 20.0),
            ("stub-1", 30.0, 20.0, 30.0, 30.0),
        ] {
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: id.to_string(),
                layer: "front_copper".to_string(),
                width: 2.0,
                net_name: Some("VCC".to_string()),
                x1,
                y1,
                x2,
                y2,
            });
        }
        project.board.vias.push(BoardVia {
            id: "via".to_string(),
            x: 30.0,
            y: 30.0,
            diameter: 8.0,
            drill: 4.0,
            net_name: Some("VCC".to_string()),
            stack: None,
        });
        assert!(pad_has_direct_zone_stitch(
            &project,
            &test_zone(),
            &test_pad(),
            &crate::common::pour_geometry::resolved_copper_regions(&project, &HashMap::new()),
        ));
    }

    #[test]
    fn existing_stitch_requires_pad_side_and_target_fill_contact() {
        let zone = test_zone();
        let mut project = stitch_project(zone.outline.clone());
        let mut pad = test_pad();
        pad.w = 2.;
        pad.h = 18.;
        pad.angle = 90.;
        project.board.vias.push(BoardVia {
            id: "offset".into(),
            // On the long axis of the rotated pad.
            x: pad.cx + 7.,
            y: pad.cy,
            diameter: 4.,
            drill: 2.,
            net_name: Some(zone.net_name.clone()),
            stack: None,
        });
        let stitched = |project: &Project| {
            let fill = crate::common::pour_geometry::resolved_copper_regions(project, &HashMap::new());
            pad_has_direct_zone_stitch(project, &zone, &pad, &fill)
        };
        assert!(stitched(&project));
        let via = &mut project.board.vias[0];
        via.stack = Some(core_rs::ViaStack {
            kind: core_rs::ViaKind::Blind,
            start_layer: "in1_copper".into(),
            end_layer: "back_copper".into(),
            layer_diameters: Default::default(),
            filling: None,
            capping: None,
        });
        assert!(!stitched(&project));
        project.board.vias[0].stack = None;
        // The zone outline still contains the via, but a foreign rail's
        // clearance void on the target layer separates it from the fill.
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "foreign-rail".into(),
            net_name: Some("GND".into()),
            layer: zone.layer.clone(),
            width: 12.,
            x1: 12., y1: 20., x2: 42., y2: 20.,
        });
        assert!(!stitched(&project));
    }

    #[test]
    fn stitch_geometry_prefers_per_net_settings() {
        let mut project = Project::default();
        project.board.net_settings.push(core_rs::BoardNetSetting {
            net_name: "VCC".to_string(),
            trace_width: Some(7.0),
            via_diameter: Some(10.0),
            via_drill: Some(5.0),
        });
        assert_eq!(pour_stitch_geometry(&project, "VCC"), (7.0, 10.0, 5.0));
    }

    #[test]
    fn stitch_fallback_via_uses_manufacturing_minimum_only_when_smaller() {
        let mut project = Project::default();
        project.design_rules.min_via_diameter = 4.5;
        project.design_rules.min_via_drill = 2.5;
        assert_eq!(
            pour_stitch_fallback_via_geometry(&project, 8.0),
            Some((4.5, 2.5))
        );
        assert_eq!(pour_stitch_fallback_via_geometry(&project, 4.5), None);
        assert_eq!(pour_stitch_fallback_via_geometry(&project, 4.0), None);
    }

    #[test]
    fn stitch_stub_necks_down_to_the_smd_pad() {
        let mut project = Project::default();
        project.design_rules.min_track_width = 1.5;
        let pad = test_pad();
        assert_eq!(pour_stitch_stub_width(&project, 7.0, &pad), 4.0);
        assert_eq!(pour_stitch_stub_width(&project, 2.0, &pad), 2.0);
    }

    #[test]
    fn stitch_candidates_expand_deterministically_beyond_local_obstacles() {
        let project = Project::default();
        let pad = test_pad();
        let candidates = pour_stitch_candidates(&project, &pad, 5.0, project.design_rules.min_via_drill);
        assert_eq!(candidates.len(), 96);
        assert_eq!(
            candidates[0],
            (
                20.0 + pad.w / 2.0 + 2.5 + project.design_rules.min_via_pad_clearance,
                20.0
            )
        );
        assert!(candidates[16].0 > candidates[0].0);
        assert!(candidates[4].0 > pad.cx && candidates[4].1 > pad.cy);
        let paths = pour_stitch_candidate_paths(&pad, candidates[4].0, candidates[4].1);
        assert_eq!(paths.len(), 9);
        assert_eq!(paths[1][1], (candidates[4].0, pad.cy));
        assert_eq!(paths[2][1], (pad.cx, candidates[4].1));
        assert_eq!(paths[3].len(), 4);
        assert_eq!(paths[4].len(), 4);
    }

    #[test]
    fn stitch_detours_are_deterministic_and_escape_the_endpoint_rectangle() {
        let pad = test_pad();
        let paths = pour_stitch_detour_paths(&pad, 40.0, 20.0);
        assert_eq!(paths.len(), 16);
        assert_eq!(
            paths[0],
            [(20.0, 20.0), (20.0, 14.0), (40.0, 14.0), (40.0, 20.0)]
        );
        assert_eq!(
            paths[1],
            [(20.0, 20.0), (20.0, 26.0), (40.0, 26.0), (40.0, 20.0)]
        );
    }

    #[test]
    fn stitch_zone_path_sampling_rejects_a_concave_notch_crossing() {
        let mut zone = test_zone();
        zone.outline = vec![
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 100.0],
            [80.0, 100.0],
            [80.0, 40.0],
            [70.0, 40.0],
            [70.0, 100.0],
            [0.0, 100.0],
        ];
        let path = [(10.0, 80.0), (90.0, 80.0)];
        assert!(point_in_polygon(path[0].0, path[0].1, &zone.outline));
        assert!(point_in_polygon(path[1].0, path[1].1, &zone.outline));
        assert!(point_in_polygon(50.0, 80.0, &zone.outline));
        assert!(!stitch_path_inside_zone(&zone, &path));
    }

    #[test]
    fn stitch_detour_can_clear_a_short_foreign_trace_wall() {
        let mut project = Project::default();
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "short-wall".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("OTHER".into()),
            x1: 30.0,
            y1: 14.0,
            x2: 30.0,
            y2: 26.0,
        });
        let pad = test_pad();
        assert!(pour_stitch_detour_paths(&pad, 40.0, 20.0)
            .iter()
            .any(|path| stitch_path_clear(
                StitchObstacles {
                    project: &project,
                    pads: &[],
                    planned_traces: &[],
                    planned_vias: &[]
                },
                &test_zone().net_name,
                &pad,
                2.0,
                5.0,
                3.0,
                path
            )));
    }

    #[test]
    fn stitch_preflight_uses_the_second_candidate_when_the_first_is_blocked() {
        let mut project = Project::default();
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "foreign".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("OTHER".into()),
            x1: 28.5,
            y1: 10.0,
            x2: 28.5,
            y2: 30.0,
        });
        let pad = test_pad();
        assert!(!stitch_candidate_clear(
            StitchObstacles {
                project: &project,
                pads: &[],
                planned_traces: &[],
                planned_vias: &[]
            },
            &test_zone(),
            &pad,
            2.0,
            5.0,
            28.5,
            20.0
        ));
        assert!(stitch_candidate_clear(
            StitchObstacles {
                project: &project,
                pads: &[],
                planned_traces: &[],
                planned_vias: &[]
            },
            &test_zone(),
            &pad,
            2.0,
            5.0,
            11.5,
            20.0
        ));
    }

    #[test]
    fn stitch_preflight_skips_when_every_candidate_is_blocked() {
        let mut project = Project::default();
        for (id, x1, y1, x2, y2) in [
            ("r", 28.5, 10.0, 28.5, 30.0),
            ("l", 11.5, 10.0, 11.5, 30.0),
            ("b", 10.0, 28.5, 30.0, 28.5),
            ("t", 10.0, 11.5, 30.0, 11.5),
        ] {
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: id.into(),
                layer: "front_copper".into(),
                width: 2.0,
                net_name: Some("OTHER".into()),
                x1,
                y1,
                x2,
                y2,
            });
        }
        let pad = test_pad();
        assert!([(28.5, 20.0), (11.5, 20.0), (20.0, 28.5), (20.0, 11.5)]
            .into_iter()
            .all(|(x, y)| !stitch_candidate_clear(
                StitchObstacles {
                    project: &project,
                    pads: &[],
                    planned_traces: &[],
                    planned_vias: &[]
                },
                &test_zone(),
                &pad,
                2.0,
                5.0,
                x,
                y
            )));
    }

    #[test]
    fn stitch_preflight_checks_candidate_via_against_other_layers_and_pads() {
        let mut project = Project::default();
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "back-foreign".into(),
            layer: "back_copper".into(),
            width: 2.0,
            net_name: Some("OTHER".into()),
            x1: 32.0,
            y1: 10.0,
            x2: 32.0,
            y2: 30.0,
        });
        let pad = test_pad();
        assert!(!stitch_candidate_clear(
            StitchObstacles {
                project: &project,
                pads: &[],
                planned_traces: &[],
                planned_vias: &[]
            },
            &test_zone(),
            &pad,
            2.0,
            5.0,
            28.5,
            20.0
        ));

        project.board.traces.clear();
        let mut foreign_pad = test_pad();
        foreign_pad.net = Some("OTHER".into());
        foreign_pad.cx = 32.0;
        foreign_pad.side = "back".into();
        assert!(!stitch_candidate_clear(
            StitchObstacles {
                project: &project,
                pads: &[foreign_pad],
                planned_traces: &[],
                planned_vias: &[]
            },
            &test_zone(),
            &pad,
            2.0,
            5.0,
            28.5,
            20.0
        ));
    }

    #[test]
    fn stitch_preflight_allows_same_net_planned_copper_contacts() {
        let project = Project::default();
        let pad = test_pad();
        let planned_trace = BoardTrace {
            bulge: 0.0,
            id: "planned".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("VCC".into()),
            x1: 30.0,
            y1: 10.0,
            x2: 30.0,
            y2: 30.0,
        };
        let planned_via = BoardVia {
            id: "planned-via".into(),
            x: 25.0,
            y: 20.0,
            diameter: 5.0,
            drill: 3.0,
            net_name: Some("VCC".into()),
            stack: None,
        };
        assert!(stitch_candidate_clear(
            StitchObstacles {
                project: &project,
                pads: &[],
                planned_traces: &[planned_trace],
                planned_vias: &[planned_via]
            },
            &test_zone(),
            &pad,
            2.0,
            5.0,
            40.0,
            20.0
        ));
    }

    #[test]
    fn stitch_fanin_accepts_same_net_target_and_rejects_foreign_barrier() {
        let mut project = Project::default();
        let pad = test_pad();
        let path = [(pad.cx, pad.cy), (40.0, 20.0)];
        let same_net_target = BoardTrace {
            bulge: 0.0,
            id: "target".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("VCC".into()),
            x1: 40.0,
            y1: 20.0,
            x2: 50.0,
            y2: 20.0,
        };
        assert!(stitch_trace_path_clear(
            StitchObstacles {
                project: &project,
                pads: &[],
                planned_traces: std::slice::from_ref(&same_net_target),
                planned_vias: &[]
            },
            "VCC",
            "front_copper",
            2.0,
            &path
        ));
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "barrier".into(),
            layer: "front_copper".into(),
            width: 2.0,
            net_name: Some("OTHER".into()),
            x1: 30.0,
            y1: 10.0,
            x2: 30.0,
            y2: 30.0,
        });
        assert!(!stitch_trace_path_clear(
            StitchObstacles {
                project: &project,
                pads: &[],
                planned_traces: &[same_net_target],
                planned_vias: &[]
            },
            "VCC",
            "front_copper",
            2.0,
            &path
        ));
    }

    #[test]
    fn stitch_ids_are_unique_for_duplicate_pin_descriptors() {
        let zone = test_zone();
        let pad = test_pad();
        let first = pour_stitch_id_base(&zone, &pad, 0);
        let second = pour_stitch_id_base(&zone, &pad, 1);
        assert_ne!(first, second);
        assert!(first.contains("p0"));
        assert!(second.contains("p1"));
    }

    #[test]
    fn pour_stitch_candidates_maintain_full_clearance_on_diagonal_rays() {
        let project = Project::default();
        let min_sdf = same_net_smd_via_min_sdf(&project.design_rules, 6.0, 3.0);
        let variants = [
            BoardPad {
                cx: 90.05,
                cy: 161.60,
                w: 14.5,
                h: 6.0,
                part_cx: 82.0,
                part_cy: 194.1,
                ..test_pad()
            },
            BoardPad {
                angle: 30.0,
                w: 14.5,
                h: 6.0,
                part_cx: 15.0,
                part_cy: 18.0,
                ..test_pad()
            },
            BoardPad {
                angle: 90.0,
                w: 14.5,
                h: 6.0,
                part_cx: 20.0,
                part_cy: 25.0,
                ..test_pad()
            },
            BoardPad {
                shape: "roundrect".into(),
                roundrect_rratio: 0.25,
                angle: 25.0,
                w: 12.0,
                h: 5.0,
                part_cx: 18.0,
                part_cy: 22.0,
                ..test_pad()
            },
            BoardPad {
                shape: "oval".into(),
                round: true,
                angle: 45.0,
                w: 10.0,
                h: 4.0,
                part_cx: 20.0,
                part_cy: 15.0,
                ..test_pad()
            },
        ];
        for pad in variants {
            let candidates = pour_stitch_candidates(&project, &pad, 6.0, 3.0);
            let land = pad.land();
            for &(vx, vy) in &candidates {
                let sdf = land.point_sdf(vx, vy);
                assert!(
                    sdf >= min_sdf - 1e-6,
                    "candidate ({vx:.3}, {vy:.3}) infringed pad SDF {sdf:.4} < {min_sdf:.4} (shape={}, angle={})",
                    pad.shape,
                    pad.angle
                );
            }
            for &(vx, vy) in &candidates[..8] {
                let dx = (vx - pad.cx).abs();
                let dy = (vy - pad.cy).abs();
                assert!(
                    dx < 1e-6 || dy < 1e-6 || (dx - dy).abs() < 1e-6,
                    "ring-0 first-8 candidate ({vx:.3}, {vy:.3}) from ({:.3}, {:.3}) is not octilinear",
                    pad.cx,
                    pad.cy
                );
            }
        }
    }

    #[test]
    fn stitch_via_clears_same_net_tht_shield_and_deduplicates_coincident_pads() {
        use crate::{ComponentFootprint, FootprintBody, FootprintModel, FootprintPad};

        let mut project = Project::default();
        project.schematic.components.push(
            serde_json::from_value(serde_json::json!({
                "id": "j1",
                "refdes": "J1",
                "value": "USB-C",
                "footprint_ref": "USB_C_TEST"
            }))
            .unwrap(),
        );
        project.schematic.nets.push(
            serde_json::from_value(serde_json::json!({
                "name": "GND",
                "pins": ["j1:A1", "j1:B12", "j1:S1"]
            }))
            .unwrap(),
        );
        project.board.zones.push(core_rs::BoardZone {
            id: "zone-GND-back_copper".into(),
            layer: "back_copper".into(),
            net_name: "GND".into(),
            outline: vec![[0.0, 100.0], [200.0, 100.0], [200.0, 260.0], [0.0, 260.0]],
            clearance: 2.0,
            edge_clearance: 2.0,
            thermal_relief: false,
            spoke_width: 2.5,
        });
        // Place J1 so local (0,0) = world (80, 150):
        // S1 at (80.90, 150.90), A1 & B12 both at (90.05, 161.60).
        project.board.parts.push(core_rs::BoardPart {
            id: "part-j1".into(),
            component_id: "j1".into(),
            component_path: None,
            source_key: None,
            refdes: "J1".into(),
            footprint_ref: "USB_C_TEST".into(),
            x: 80.0,
            y: 150.0,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
            lock: None,
        });
        let fp = ComponentFootprint {
            id: "usb-c-test".into(),
            supplier: String::new(),
            supplier_part_number: String::new(),
            manufacturer: None,
            mpn: None,
            symbol_ref: None,
            footprint_ref: Some("USB_C_TEST".into()),
            model_3d_ref: None,
            origin: None,
            model_3d: None,
            source_footprint: None,
            footprint_model: Some(FootprintModel {
                width: 40.0,
                height: 80.0,
                body: FootprintBody {
                    x: -10.0,
                    y: -10.0,
                    width: 40.0,
                    height: 80.0,
                    round: None,
                },
                pads: vec![
                    FootprintPad {
                        pin: "S1".into(),
                        x: 0.90 - 10.5,
                        y: 0.90 - 5.0,
                        width: 21.0,
                        height: 10.0,
                        round: None,
                        shape: Some("oval".into()),
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: Some(true),
                        hole_diameter: Some(12.0),
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    },
                    FootprintPad {
                        pin: "A1".into(),
                        x: 10.05 - 7.25,
                        y: 11.60 - 3.0,
                        width: 14.5,
                        height: 6.0,
                        round: None,
                        shape: Some("rect".into()),
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: Some(false),
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    },
                    FootprintPad {
                        pin: "B12".into(),
                        x: 10.05 - 7.25,
                        y: 11.60 - 3.0,
                        width: 14.5,
                        height: 6.0,
                        round: None,
                        shape: Some("rect".into()),
                        angle: None,
                        roundrect_rratio: None,
                        plated_through: Some(false),
                        hole_diameter: None,
                        hole_shape: None,
                        hole_width: None,
                        hole_height: None,
                        opposite_side: None,
                    },
                ],
                silk: vec![],
            }),
            pins: vec![],
            added_at: String::new(),
        };
        let library = HashMap::from([("USB_C_TEST".to_string(), fp)]);
        let pads = resolve_board_pads(&project, &library);
        let s1 = pads.iter().find(|p| p.pin == "S1").unwrap();
        let a1 = pads.iter().find(|p| p.pin == "A1").unwrap();
        let fill = crate::common::pour_geometry::resolved_copper_regions(&project, &library);

        // 1. Auto-router plane stitching path.
        let (vias, _) = plan_plane_stitches(&project, &pads, &fill);
        assert_eq!(vias.len(), 1, "coincident A1/B12 pads must produce 1 via");
        let via = &vias[0];
        let dr = &project.design_rules;
        assert!(
            s1.land().point_sdf(via.x, via.y) >= via.diameter / 2.0 + dr.min_via_pad_clearance - 1e-6,
            "plane stitch via ({:.2}, {:.2}) overlaps same-net THT shield S1 (sdf={:.3})",
            via.x,
            via.y,
            s1.land().point_sdf(via.x, via.y)
        );
        let min_smd_sdf = same_net_smd_via_min_sdf(dr, via.diameter, via.drill);
        assert!(
            a1.land().point_sdf(via.x, via.y) >= min_smd_sdf - 1e-6,
            "plane stitch via ({:.2}, {:.2}) infringes own SMD pad A1 (sdf={:.3} < {:.3})",
            via.x,
            via.y,
            a1.land().point_sdf(via.x, via.y),
            min_smd_sdf
        );

        // 2. Explicit pour stitch changeset path.
        let plan = build_pour_stitch_changeset(&project, &library, None).unwrap();
        assert_eq!(plan.via_ids.len(), 1, "coincident A1/B12 pads must produce 1 changeset via");
        let cs_via = plan
            .changeset
            .operations
            .iter()
            .find_map(|op| match op {
                ChangeSetOperation::AddVia { via } => Some(via),
                _ => None,
            })
            .unwrap();
        assert!(
            s1.land().point_sdf(cs_via.x, cs_via.y)
                >= cs_via.diameter / 2.0 + dr.min_via_pad_clearance - 1e-6,
            "changeset via overlaps same-net THT shield S1 (sdf={:.3})",
            s1.land().point_sdf(cs_via.x, cs_via.y)
        );
        assert!(
            a1.land().point_sdf(cs_via.x, cs_via.y)
                >= same_net_smd_via_min_sdf(dr, cs_via.diameter, cs_via.drill) - 1e-6,
            "changeset via infringes own SMD pad A1 (sdf={:.3})",
            a1.land().point_sdf(cs_via.x, cs_via.y)
        );
    }
}
