use crate::{common::footprint::*, ComponentFootprint};
use core_rs::*;
use route_preview_rs::bus::{bus_lane_candidates, BusRouteSource};
use route_preview_rs::layers::copper_layers;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
fn bus_tip_heading(board: &Board, tip: &BoardTrace) -> (f64, f64) {
    route_preview_rs::bus::bus_tip_heading(&board.traces, tip)
}
fn next_board_id(board: &Board, prefix: &str) -> String {
    route_preview_rs::drag::next_copper_id(&board.traces, &board.vias, prefix)
}
#[derive(Serialize)]
pub struct ViaCandidate {
    pub operations: Vec<ChangeSetOperation>,
    pub traces: Vec<BoardTrace>,
    pub vias: Vec<BoardVia>,
    pub members: Vec<serde_json::Value>,
}
#[derive(Deserialize)]
pub struct BusViaRequest {
    pub sources: Vec<BusRouteSource>,
    pub layer: String,
    pub next_layer: String,
}

pub fn resolve_via_dimensions(project: &Project, net_name: &str) -> Result<(f64, f64), String> {
    let valid = |diameter: f64, drill: f64| {
        diameter.is_finite()
            && drill.is_finite()
            && diameter >= project.design_rules.min_via_diameter
            && drill >= project.design_rules.min_via_drill
            && drill < diameter
    };
    if let Some(setting) = project
        .board
        .net_settings
        .iter()
        .find(|setting| setting.net_name == net_name)
    {
        if let (Some(diameter), Some(drill)) = (setting.via_diameter, setting.via_drill) {
            if valid(diameter, drill) {
                return Ok((diameter, drill));
            }
        }
    }
    let diameter = project.design_rules.default_via_diameter;
    let drill = project.design_rules.default_via_drill;
    valid(diameter, drill)
        .then_some((diameter, drill))
        .ok_or_else(|| "design rules do not define a valid via diameter/drill pair".to_string())
}
pub(crate) fn routing_scene(
    project: &Project,
    pads: &[BoardPad],
    net: &str,
    width: f64,
    layer: &str,
) -> route_preview_rs::Scene {
    let layers = project.board.layer_count.clamp(2, 20);
    route_preview_rs::Scene {
        keepouts: route_preview_rs::copper::collect(
            pads.iter().map(|p| route_preview_rs::copper::PadCopper {
                land: p.land().routing_land(),
                cx: p.cx,
                cy: p.cy,
                w: p.w,
                h: p.h,
                net: p.net.as_deref(),
                side: &p.side,
                plated: p.plated,
            }),
            &project.board.traces,
            &project.board.vias,
            &project.board.diff_pair_constraints,
            &project.design_rules,
            net,
            layer,
            width,
            &[],
            route_preview_rs::layers::layer_index(layer, layers),
            layers,
        ),
        outline: crate::common::geometry::board_outline_polygon(&project.board),
        edge: width / 2. + project.design_rules.min_edge_clearance,
        own_copper: project
            .board
            .traces
            .iter()
            .filter(|t| t.layer == layer && t.net_name.as_deref() == Some(net))
            .map(|t| route_preview_rs::OwnCopper {
                a: (t.x1, t.y1),
                b: (t.x2, t.y2),
                radius: (t.width + width) / 2.,
            })
            .collect(),
    }
}
pub fn plan_bus_via(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    request: &BusViaRequest,
    mut accept: impl FnMut(&ViaCandidate) -> Result<(), String>,
) -> Result<ViaCandidate, String> {
    let count = request.sources.len();
    if !(2..=32).contains(&count) {
        return Err("invalid bus via request".into());
    }
    let stackup = copper_layers(project.board.layer_count);
    if !stackup.contains(&request.layer)
        || !stackup.contains(&request.next_layer)
        || request.layer == request.next_layer
    {
        return Err("invalid copper layer".into());
    }
    let pads = resolve_board_pads(project, library);
    let mut nets = BTreeSet::new();
    let mut dims: Vec<(f64, f64)> = Vec::new();
    let mut lead_direction: Option<(f64, f64)> = None;
    for source in &request.sources {
        if !nets.insert(source.net_name.clone())
            || ![source.x, source.y, source.width]
                .iter()
                .all(|v| v.is_finite())
            || source.width < project.design_rules.min_track_width
        {
            return Err("invalid or duplicate bus member".into());
        }
        let Some(tip_id) = &source.tip_trace_id else {
            return Err("route the bus away from its pads before changing layer".into());
        };
        let Some(tip) = project.board.traces.iter().find(|t| {
            &t.id == tip_id
                && t.net_name.as_deref() == Some(source.net_name.as_str())
                && t.layer == request.layer
                && (t.x2 - source.x).hypot(t.y2 - source.y) < 1e-6
        }) else {
            return Err("bus continuation changed".into());
        };
        let (hx, hy) = bus_tip_heading(&project.board, tip);
        let (sum_x, sum_y) = lead_direction.unwrap_or((0.0, 0.0));
        lead_direction = Some((sum_x + hx, sum_y + hy));
        {
            let pair = resolve_via_dimensions(project, &source.net_name)?;
            dims.push(pair)
        }
    }
    // Which way the bus is heading: across the row its tips form, on the side
    // the members have been travelling. A tip's own last segment is no guide,
    // it can be a sliver left by the router's final step.
    let Some(heading) = lead_direction else {
        return Err("bus tip has no direction".into());
    };
    if heading.0.hypot(heading.1) < 1e-6 {
        return Err("bus tip has no direction".into());
    }
    let (mut far_a, mut far_b, mut far) = (0usize, 0usize, 0.0f64);
    for i in 0..count {
        for j in (i + 1)..count {
            let gap = (request.sources[i].x - request.sources[j].x)
                .hypot(request.sources[i].y - request.sources[j].y);
            if gap > far {
                far = gap;
                far_a = i;
                far_b = j;
            }
        }
    }
    let raw = if far > 1e-6 {
        let row = (
            (request.sources[far_b].x - request.sources[far_a].x) / far,
            (request.sources[far_b].y - request.sources[far_a].y) / far,
        );
        let across = (-row.1, row.0);
        if across.0 * heading.0 + across.1 * heading.1 >= 0.0 {
            across
        } else {
            (-across.0, -across.1)
        }
    } else {
        heading
    };
    // One of the eight routing directions, so the fan-out stays octilinear.
    let eighth = std::f64::consts::FRAC_PI_4;
    let angle = (raw.1.atan2(raw.0) / eighth).round() * eighth;
    let d = (angle.cos(), angle.sin());
    // Across the bus: where each member is now, and where its via goes.
    let n = (-d.1, d.0);
    let lateral: Vec<f64> = request
        .sources
        .iter()
        .map(|s| s.x * n.0 + s.y * n.1)
        .collect();
    let along = request
        .sources
        .iter()
        .map(|s| s.x * d.0 + s.y * d.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let mut ranked: Vec<usize> = (0..count).collect();
    ranked.sort_by(|a, b| lateral[*a].total_cmp(&lateral[*b]));
    let widest = dims.iter().map(|pair| pair.0).fold(0.0, f64::max);
    let widest_drill = dims.iter().map(|pair| pair.1).fold(0.0, f64::max);
    let copper_pitch = widest
        + project
            .design_rules
            .min_via_clearance
            .max(project.design_rules.min_via_track_clearance);
    let hole_pitch = widest_drill + project.design_rules.min_via_hole_clearance;
    let pitch = copper_pitch.max(hole_pitch) + 0.5;
    let centre = (lateral[ranked[0]] + lateral[ranked[count - 1]]) / 2.0;
    let half = (count as f64 - 1.0) / 2.0;
    let mut slot_lateral = vec![0.0; count];
    // A bus already spread wider than the vias need keeps its spacing: each
    // member gets its via straight ahead.
    let already_spaced = ranked
        .windows(2)
        .all(|pair| lateral[pair[1]] - lateral[pair[0]] >= pitch - 1e-6);
    for (rank, index) in ranked.iter().enumerate() {
        slot_lateral[*index] = if already_spaced {
            lateral[*index]
        } else {
            centre + (rank as f64 - half) * pitch
        };
    }
    // Far enough ahead for the widest sideways move, plus a straight run in.
    let shift = (0..count)
        .map(|i| (slot_lateral[i] - lateral[i]).abs())
        .fold(0.0, f64::max);
    let advance = along + shift + 2.0 * pitch;
    let slots: Vec<(f64, f64)> = slot_lateral
        .iter()
        .map(|l| (d.0 * advance + n.0 * l, d.1 * advance + n.1 * l))
        .collect();

    let mut last_error = String::from("no room for the via row");
    for reverse in [false, true] {
        let mut working = project.clone();
        let mut operations = Vec::new();
        let mut output = Vec::new();
        let mut placed = Vec::new();
        let mut members = Vec::new();
        let indices: Vec<usize> = if reverse {
            (0..count).rev().collect()
        } else {
            (0..count).collect()
        };
        let mut failed = false;
        for index in indices {
            let source = &request.sources[index];
            let target = slots[index];
            let scene = routing_scene(
                &working,
                &pads,
                &source.net_name,
                source.width,
                &request.layer,
            );
            let start = (source.x, source.y);
            let segments = route_preview_rs::leg_through(
                &scene,
                start,
                target,
                bus_lane_candidates(start, target),
            )
            .or_else(|| route_preview_rs::quick_leg(&scene, start, target));
            let Some(segments) = segments.filter(|s| !s.is_empty()) else {
                last_error = format!("no clear route for {}", source.net_name);
                failed = true;
                break;
            };
            let mut tip_id = String::new();
            for segment in segments {
                let trace = BoardTrace {
                    bulge: 0.0,
                    id: next_board_id(&working.board, "bus-trace"),
                    layer: request.layer.clone(),
                    width: source.width,
                    net_name: Some(source.net_name.clone()),
                    x1: segment.x1,
                    y1: segment.y1,
                    x2: segment.x2,
                    y2: segment.y2,
                };
                tip_id = trace.id.clone();
                working.board.traces.push(trace.clone());
                operations.push(ChangeSetOperation::AddTrace {
                    trace: trace.clone(),
                });
                output.push(trace);
            }
            let (diameter, drill) = dims[index];
            if let Err(err) = crate::common::via_clearance_scene::check_via_placement(
                &working,
                &pads,
                &source.net_name,
                target.0,
                target.1,
                diameter,
                drill,
            ) {
                last_error = err;
                failed = true;
                break;
            }
            let via = BoardVia {
                id: next_board_id(&working.board, "via"),
                x: target.0,
                y: target.1,
                diameter,
                drill,
                net_name: Some(source.net_name.clone()),
                stack: None,
            };
            working.board.vias.push(via.clone());
            operations.push(ChangeSetOperation::AddVia { via: via.clone() });
            members.push(serde_json::json!({"net_name":source.net_name,"tip_trace_id":tip_id,"via_id":via.id,"end_x":target.0,"end_y":target.1}));
            placed.push(via);
        }
        if failed {
            continue;
        }
        let candidate = ViaCandidate {
            operations,
            traces: output,
            vias: placed,
            members,
        };
        match accept(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) => last_error = e,
        }
    }
    Err(last_error)
}
