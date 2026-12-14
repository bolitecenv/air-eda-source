//! Current-carrying evaluation of the board's recorded power paths.
//!
//! Full connectivity and a clean DRC say nothing about whether 5 A heats a
//! track or drops too much voltage. For each recorded path this estimates,
//! per net: the track width IPC-2221 asks for at the path current and allowed
//! temperature rise, every segment narrower than that (the necks), each
//! segment's DC drop, the current one via barrel carries, and whether a pour
//! carries current that this estimate cannot see. A shunt's sense nets are
//! checked to land on the shunt's own pads (Kelvin), not tap the power copper.
//!
//! It is a geometric estimate, labelled as one. Missing conditions (copper
//! weight, temperature rise) leave the path `unverified`; nothing is assumed.
use crate::auth::State;
use crate::common::footprint::resolve_board_pads;
use crate::{AppState, ComponentFootprint};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{PowerPath, Project};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;

/// Copper resistivity at 20 °C, Ω·m.
const RHO_CU: f64 = 1.72e-8;
/// 1 oz/ft² copper, mm.
const OZ_MM: f64 = 0.035;
/// Via barrel plating assumed when estimating its current, mm.
const VIA_PLATING_MM: f64 = 0.025;
const MIL_PER_MM: f64 = 39.370_078_74;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PathStatus {
    Pass,
    Fail,
    Unverified,
}

/// IPC-2221 cross-section (mil²) for `current` at `rise` °C.
fn ipc_area_mil2(current: f64, rise: f64, outer: bool) -> f64 {
    let k = if outer { 0.048 } else { 0.024 };
    (current / (k * rise.powf(0.44))).powf(1.0 / 0.725)
}

/// IPC-2221 current for a copper cross-section (mm²) at `rise` °C.
fn ipc_current(area_mm2: f64, rise: f64, outer: bool) -> f64 {
    let k = if outer { 0.048 } else { 0.024 };
    k * rise.powf(0.44) * (area_mm2 * MIL_PER_MM * MIL_PER_MM).powf(0.725)
}

fn round(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}

pub(crate) fn analyze_path(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    path: &PowerPath,
) -> Value {
    let board = &project.board;
    let current = path.current_a;
    let rise = path.max_temp_rise_c;
    let mut missing = Vec::new();
    let mut unverified = Vec::new();
    let mut failures = Vec::new();
    if rise.is_none() {
        missing.push("max_temp_rise_c");
    }

    let mut nets = Vec::new();
    for net in &path.nets {
        let traces: Vec<_> = board
            .traces
            .iter()
            .filter(|t| t.net_name.as_deref() == Some(net.as_str()) && t.layer.ends_with("_copper"))
            .collect();
        let outer_used = traces
            .iter()
            .any(|t| t.layer == "front_copper" || t.layer == "back_copper");
        let inner_used = traces
            .iter()
            .any(|t| t.layer != "front_copper" && t.layer != "back_copper");
        if outer_used && path.outer_copper_oz.is_none() && !missing.contains(&"outer_copper_oz") {
            missing.push("outer_copper_oz");
        }
        if inner_used && path.inner_copper_oz.is_none() && !missing.contains(&"inner_copper_oz") {
            missing.push("inner_copper_oz");
        }
        let mut necks = Vec::new();
        let mut worst_drop = 0.0f64;
        let mut sum_drop = 0.0f64;
        let mut required_by_layer = serde_json::Map::new();
        for trace in &traces {
            let outer = trace.layer == "front_copper" || trace.layer == "back_copper";
            let Some(oz) = (if outer {
                path.outer_copper_oz
            } else {
                path.inner_copper_oz
            }) else {
                continue;
            };
            let thickness = oz * OZ_MM;
            let width = trace.width / 10.0;
            let length = (trace.x2 - trace.x1).hypot(trace.y2 - trace.y1) / 10.0;
            let drop_mv = current * RHO_CU * (length / 1000.0)
                / ((width / 1000.0) * (thickness / 1000.0))
                * 1000.0;
            worst_drop = worst_drop.max(drop_mv);
            sum_drop += drop_mv;
            if let Some(rise) = rise {
                let required =
                    ipc_area_mil2(current, rise, outer) / (thickness * MIL_PER_MM) / MIL_PER_MM;
                required_by_layer.insert(trace.layer.clone(), json!(round(required, 3)));
                if width + 1e-9 < required {
                    necks.push(json!({
                        "trace_id": trace.id,
                        "layer": trace.layer,
                        "width_mm": round(width, 3),
                        "required_width_mm": round(required, 3),
                        "length_mm": round(length, 3),
                        "carries_a": round(ipc_current(width * thickness, rise, outer), 2),
                    }));
                }
            }
        }
        necks.sort_by(|a, b| {
            a["width_mm"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["width_mm"].as_f64().unwrap_or(0.0))
        });

        let vias: Vec<_> = board
            .vias
            .iter()
            .filter(|v| v.net_name.as_deref() == Some(net.as_str()))
            .collect();
        let via_note = match (vias.iter().map(|v| v.drill).reduce(f64::min), rise) {
            (Some(drill), Some(rise)) => {
                let barrel_mm2 = std::f64::consts::PI * (drill / 10.0) * VIA_PLATING_MM;
                let per_via = ipc_current(barrel_mm2, rise, false);
                let needed = (current / per_via).ceil() as usize;
                if vias.len() < needed {
                    unverified.push(format!(
                        "{net}: {} via(s) on the net; one layer change at {current} A needs {needed} in parallel",
                        vias.len()
                    ));
                }
                json!({ "count": vias.len(), "smallest_drill_mm": round(drill / 10.0, 3),
                        "per_via_a": round(per_via, 2), "needed_per_transition": needed })
            }
            (Some(_), None) => json!({ "count": vias.len() }),
            (None, _) => json!({ "count": 0 }),
        };
        let pours: Vec<_> = board
            .zones
            .iter()
            .filter(|z| z.net_name == *net)
            .map(|z| z.id.clone())
            .collect();
        if !pours.is_empty() {
            unverified.push(format!(
                "{net}: pour(s) {} carry current this track estimate cannot see",
                pours.join(", ")
            ));
        }
        if traces.is_empty() && pours.is_empty() {
            unverified.push(format!("{net}: no copper on the net"));
        }
        if !necks.is_empty() {
            failures.push(format!(
                "{net}: {} segment(s) narrower than IPC-2221 asks at {current} A",
                necks.len()
            ));
        }
        if let Some(limit) = path.max_drop_mv {
            if worst_drop > limit {
                failures.push(format!(
                    "{net}: one segment alone drops {:.1} mV (limit {limit} mV)",
                    worst_drop
                ));
            } else if sum_drop > limit {
                unverified.push(format!(
                    "{net}: all segments in series would drop {:.1} mV; confirm the actual path is shorter",
                    sum_drop
                ));
            }
        }
        nets.push(json!({
            "net": net,
            "traces": traces.len(),
            "required_width_mm": required_by_layer,
            "necks": necks,
            "largest_segment_drop_mv": round(worst_drop, 2),
            "series_upper_bound_drop_mv": round(sum_drop, 2),
            "vias": via_note,
            "pours": pours,
        }));
    }

    let shunt = path.shunt.as_ref().map(|shunt| {
        let pads = resolve_board_pads(project, library);
        let refdes = board
            .parts
            .iter()
            .find(|p| p.id == shunt.part_id)
            .map(|p| p.refdes.clone())
            .unwrap_or_default();
        let shunt_pads: Vec<_> = pads.iter().filter(|pad| pad.refdes == refdes).collect();
        let sense: Vec<Value> = shunt
            .sense_nets
            .iter()
            .map(|sense| {
                let at_pad = board.traces.iter().any(|t| {
                    t.net_name.as_deref() == Some(sense.as_str())
                        && shunt_pads.iter().any(|pad| {
                            [(t.x1, t.y1), (t.x2, t.y2)].iter().any(|(x, y)| {
                                (x - pad.cx).abs() <= pad.w / 2.0
                                    && (y - pad.cy).abs() <= pad.h / 2.0
                            })
                        })
                });
                let is_power = path.nets.contains(sense);
                if !at_pad {
                    unverified.push(format!("sense net {sense} does not end on a {refdes} pad"));
                }
                if is_power {
                    failures.push(format!(
                        "sense net {sense} is also a high-current net: not a Kelvin connection"
                    ));
                }
                json!({ "net": sense, "ends_on_shunt_pad": at_pad, "is_power_net": is_power })
            })
            .collect();
        json!({ "part": refdes, "pads": shunt_pads.len(), "sense": sense })
    });

    if !missing.is_empty() {
        unverified.insert(0, format!("conditions not entered: {}", missing.join(", ")));
    }
    let status = if !failures.is_empty() {
        PathStatus::Fail
    } else if !unverified.is_empty() {
        PathStatus::Unverified
    } else {
        PathStatus::Pass
    };
    json!({
        "id": path.id,
        "name": path.name,
        "status": status,
        "current_a": current,
        "conditions": {
            "outer_copper_oz": path.outer_copper_oz, "inner_copper_oz": path.inner_copper_oz,
            "max_temp_rise_c": rise, "max_drop_mv": path.max_drop_mv,
        },
        "missing_conditions": missing,
        "failures": failures,
        "unverified": unverified,
        "nets": nets,
        "shunt": shunt,
        "method": "IPC-2221 width estimate and 20 °C DC resistance per segment; not a thermal simulation",
    })
}

pub(crate) fn analyze(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
) -> Vec<Value> {
    project
        .board
        .power_paths
        .iter()
        .map(|path| analyze_path(project, library, path))
        .collect()
}

/// GET /api/v1/projects/:id/board/power-paths
pub(crate) async fn get_power_paths(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("project not found: {id}") })),
        )
            .into_response();
    };
    let library = state.project_footprints(&project).await;
    Json(json!({ "paths": analyze(&project, &library) })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::BoardTrace;

    fn path(rise: Option<f64>, oz: Option<f64>) -> PowerPath {
        PowerPath {
            id: "phase-a".into(),
            name: "Phase A".into(),
            nets: vec!["SW_A".into()],
            current_a: 5.0,
            outer_copper_oz: oz,
            inner_copper_oz: None,
            max_temp_rise_c: rise,
            max_drop_mv: Some(50.0),
            shunt: None,
        }
    }

    fn project(width_mm: f64) -> Project {
        let mut project = Project::default();
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "sw".into(),
            layer: "front_copper".into(),
            width: width_mm * 10.0,
            net_name: Some("SW_A".into()),
            x1: 0.0,
            y1: 0.0,
            x2: 200.0,
            y2: 0.0,
        });
        project
    }

    #[test]
    fn ipc_2221_matches_the_published_chart() {
        // 1 oz outer, 10 °C rise: about 2.6 mm (≈ 100 mil) for 5 A.
        let required = ipc_area_mil2(5.0, 10.0, true) / (OZ_MM * MIL_PER_MM) / MIL_PER_MM;
        assert!((2.3..2.9).contains(&required), "{required}");
        // And the inverse gives the current back.
        let area = required * OZ_MM;
        assert!((ipc_current(area, 10.0, true) - 5.0).abs() < 1e-6);
    }

    #[test]
    fn a_narrow_5a_track_is_a_neck_and_missing_conditions_are_unverified() {
        let library = HashMap::new();
        let narrow = analyze_path(&project(0.5), &library, &path(Some(10.0), Some(1.0)));
        assert_eq!(narrow["status"], "fail");
        assert_eq!(narrow["nets"][0]["necks"][0]["trace_id"], "sw");
        assert!(narrow["nets"][0]["necks"][0]["carries_a"].as_f64().unwrap() < 5.0);

        let wide = analyze_path(&project(3.0), &library, &path(Some(10.0), Some(1.0)));
        assert_eq!(wide["status"], "pass", "{wide}");
        // 20 mm of 3 mm 1 oz copper at 5 A: about 16 mV.
        let drop = wide["nets"][0]["largest_segment_drop_mv"].as_f64().unwrap();
        assert!((14.0..18.0).contains(&drop), "{drop}");

        let unknown = analyze_path(&project(3.0), &library, &path(None, None));
        assert_eq!(unknown["status"], "unverified");
        assert_eq!(
            unknown["missing_conditions"],
            json!(["max_temp_rise_c", "outer_copper_oz"])
        );
    }
}
