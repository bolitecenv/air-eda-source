//! Native copper neck repair. Automatic search works on a private snapshot.
//! The legacy slide-only planner requires nominated single-leg escapes.
//! Neither path changes the design rules or grants manufacturing approval.
mod automatic;
pub use automatic::plan_neck_repair;

use crate::common::{
    drc::board_manufacturing_drc,
    pour_geometry::{resolved_copper_regions, with_board_copper},
    pour_neck,
};
use crate::{common::footprint::collect_part_pad_flashes, ComponentFootprint};
use core_rs::Project;
use core_rs::{ValidationIssue, ValidationSeverity};
use std::collections::{BTreeSet, HashMap};

type Library = HashMap<String, ComponentFootprint>;
type Plane = (String, String);

fn necks(p: &Project, lib: &Library) -> Result<BTreeSet<Plane>, String> {
    let pads = collect_part_pad_flashes(p, lib);
    let regions = resolved_copper_regions(p, lib);
    let copper = with_board_copper(p, &pads, &regions);
    pour_neck::issues(p, &pads, &regions, &copper)
        .into_iter()
        .map(|i| {
            let n = i.location.and_then(|l| l.net_name);
            let layer = i
                .detail
                .and_then(|d| d.requirements.into_iter().find(|r| r.field == "layer"))
                .and_then(|r| r.actual_value);
            n.zip(layer).ok_or(i.message)
        })
        .collect()
}

// A displaced landing must still serve the same terminal, retain its
// qualification status, and contain the entire drill on the same side.
fn sites(issues: &[ValidationIssue]) -> Result<Vec<String>, String> {
    let mut keys = vec![];
    for i in issues {
        if i.code == "DFM_VIA_IN_PAD_PROCESS" {
            let d = i.detail.as_ref().ok_or(&i.message)?;
            let c = d.collision.as_ref().ok_or(&i.message)?;
            let spec = d
                .requirements
                .iter()
                .find(|r| r.field == "via_in_pad_process")
                .ok_or(&i.message)?;
            if spec.actual_value.as_deref() != Some("contained") {
                return Err(i.message.clone());
            }
            keys.push(
                serde_json::json!([
                    c.subject.id,
                    c.other.part_id,
                    c.other.pad,
                    c.other.net_name,
                    spec.required_value,
                    d.requirements
                        .iter()
                        .filter(|r| r.field == "dfm_process_approval"
                            || r.field == "dfm_owner_process_acceptance")
                        .map(|r| (&r.field, &r.actual_value))
                        .collect::<Vec<_>>(),
                    i.severity
                ])
                .to_string(),
            );
        } else if !matches!(i.severity, ValidationSeverity::Info) && i.code != "DFM_POUR_NECK" {
            return Err(i.message.clone());
        }
    }
    keys.sort();
    Ok(keys)
}

// Component steps in board units. Stay on the original straight leg.
// Widen past the probe by 3 µm to allow for polygonal circle expansion.
fn displacement(a: [f64; 2], b: [f64; 2], dir: [f64; 2], gap: f64, limit: f64) -> Option<[f64; 2]> {
    let (x, y) = (a[0] - b[0], a[1] - b[1]);
    let d = x.hypot(y);
    let k = dir[0].hypot(dir[1]);
    if d >= gap || k == 0. {
        return None;
    }
    let dot = x * dir[0] + y * dir[1];
    let step = (((dot.abs().powi(2) + k * k * ((gap + 0.03).powi(2) - d * d)).sqrt() - dot.abs())
        / (k * k)
        * 100.
        - 1e-8)
        .ceil()
        / 100.;
    (step * k <= limit).then(|| [step * dir[0] * dot.signum(), step * dir[1] * dot.signum()])
}

fn slide(p: &mut Project, id: &str, planes: &BTreeSet<Plane>, limit: f64) -> bool {
    let Some(v) = p.board.vias.iter().find(|v| v.id == id) else {
        return false;
    };
    let Some(net) = v.net_name.clone() else {
        return false;
    };
    if net.trim().is_empty()
        || v.is_through()
        || p.board
            .diff_pair_constraints
            .iter()
            .any(|c| c.plus_net == net || c.minus_net == net)
    {
        return false;
    }
    let (x, y) = (v.x, v.y);
    let stack: Vec<_> = p
        .board
        .vias
        .iter()
        .filter(|u| u.net_name == v.net_name && u.x == x && u.y == y)
        .collect();
    if stack.iter().any(|other| other.is_through()) {
        return false;
    }
    let mut legs = p.board.traces.iter().enumerate().filter(|(_, t)| {
        t.net_name == v.net_name
            && stack.iter().any(|u| u.connects_layer(&t.layer))
            && ((t.x1 - x).hypot(t.y1 - y) < 1e-7 || (t.x2 - x).hypot(t.y2 - y) < 1e-7)
    });
    let Some((index, t)) = legs.next() else {
        return false;
    };
    if legs.next().is_some() || t.bulge != 0. {
        return false;
    }
    let (dx, dy) = (t.x2 - t.x1, t.y2 - t.y1);
    let span = dx.abs().max(dy.abs());
    if span < 1e-7 {
        return false;
    }
    let start = (t.x1 - x).hypot(t.y1 - y) < 1e-7;
    let mut best = None;
    for zone in &p.board.zones {
        if zone.net_name == net || !planes.contains(&(zone.net_name.clone(), zone.layer.clone())) {
            continue;
        }
        let diameter = stack
            .iter()
            .map(|u| u.diameter_on(&zone.layer))
            .fold(0., f64::max);
        if diameter <= 0. {
            continue;
        }
        for u in &p.board.vias {
            let other = u.diameter_on(&zone.layer);
            if other <= 0.
                || (u.x == x && u.y == y)
                || u.net_name.as_deref() == Some(&zone.net_name)
            {
                continue;
            }
            let edge = (diameter + other) * 0.5 + zone.clearance * 2.;
            if (x - u.x).hypot(y - u.y) <= edge {
                continue;
            }
            if let Some(m) = displacement(
                [x, y],
                [u.x, u.y],
                [dx / span, dy / span],
                edge + p.design_rules.min_track_width,
                limit.min(t.length() * 0.5),
            ) {
                // Only shorten an escape. In a regular BGA row either
                // neighbour may be equally close, independent of ID order.
                if (m[0] * dx + m[1] * dy > 0.) != start {
                    continue;
                }
                if best.is_none_or(|b: [f64; 2]| m[0].hypot(m[1]) < b[0].hypot(b[1])) {
                    best = Some(m)
                }
            }
        }
    }
    let Some([mx, my]) = best else { return false };
    for u in &mut p.board.vias {
        if u.net_name.as_ref() == Some(&net) && u.x == x && u.y == y {
            u.x += mx;
            u.y += my;
        }
    }
    let t = &mut p.board.traces[index];
    if start {
        t.x1 = x + mx;
        t.y1 = y + my;
    } else {
        t.x2 = x + mx;
        t.y2 = y + my;
    }
    true
}

/// Returns a preview only. Callers must nominate a single via per stack on
/// nets not subject to length tuning. The normal changeset gate still applies.
pub fn plan_neck_slides(
    p: &Project,
    lib: &Library,
    allowed: &BTreeSet<String>,
    max_mm: f64,
) -> Result<Option<Project>, String> {
    if !max_mm.is_finite()
        || max_mm <= 0.
        || !p.design_rules.jlcdfm_assembly_checks
        || p.board.imported_zone_fills.is_some()
    {
        return Err("Require a positive travel limit, assembly checks and native pours".into());
    }
    let before = necks(p, lib)?;
    if before.is_empty() {
        return Ok(None);
    }
    let mut nominated = BTreeSet::new();
    for id in allowed {
        let via = p
            .board
            .vias
            .iter()
            .find(|v| v.id == *id)
            .ok_or_else(|| format!("Unknown via {id}"))?;
        if !nominated.insert((via.x.to_bits(), via.y.to_bits())) {
            return Err("Nominate at most one via per stack".into());
        }
    }
    let mut trial = p.clone();
    let mut moved = false;
    for id in allowed {
        moved |= slide(&mut trial, id, &before, max_mm * 10.);
    }
    if !moved {
        return Ok(None);
    }
    let after = necks(&trial, lib)?;
    if !after.is_empty() {
        return Ok(None);
    }
    crate::auto_router::diagnostics::hdi::validate_drag_connections(p, &trial, lib)?;
    if sites(&board_manufacturing_drc(p, lib))? != sites(&board_manufacturing_drc(&trial, lib))? {
        return Err("Changed via-in-pad coverage or qualification".into());
    }
    Ok(Some(trial))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slide_preserves_the_fixed_end_and_rejects_a_branch() {
        let mut p = Project::new("neck");
        p.board.layer_count = 4;
        p.design_rules.min_track_width = 0.8;
        p.board.zones.push(
            serde_json::from_value(serde_json::json!({
                "id":"plane","layer":"in1_copper","net_name":"GND",
                "outline":[[0,0],[20,0],[20,20],[0,20]],"clearance":0.9
            }))
            .unwrap(),
        );
        for (id, y) in [("moving", 8.6), ("near", 4.)] {
            p.board.vias.push(
                serde_json::from_value(serde_json::json!({
                    "id":id,"x":5.,"y":y,"net_name":id,"drill":0.75,"diameter":2.25,
                    "stack":{"kind":"micro","start_layer":"front_copper","end_layer":"in1_copper"}
                }))
                .unwrap(),
            );
        }
        let t: core_rs::BoardTrace = serde_json::from_value(serde_json::json!({
            "id":"leg","layer":"in1_copper","net_name":"moving","width":0.8,
            "x1":5.,"y1":16.,"x2":5.,"y2":8.6
        }))
        .unwrap();
        p.board.traces.push(t.clone());
        let planes = BTreeSet::from([("GND".into(), "in1_copper".into())]);
        let mut branch = t;
        branch.id = "branch".into();
        branch.x1 = 12.;
        p.board.traces.push(branch);
        assert!(!slide(&mut p, "moving", &planes, 0.4));
        p.board.traces.pop();
        assert!(slide(&mut p, "moving", &planes, 0.4));
        let moved = &p.board.traces[0];
        assert_eq!(moved.y1, 16.);
        assert_eq!(moved.y2, p.board.vias[0].y);
        assert!((moved.y2 - 8.88).abs() < 1e-7);
    }
    #[test]
    fn slide_opens_the_gap_in_either_leg_orientation() {
        for dir in [[1., 1.], [-1., -1.]] {
            let m = displacement([0., 4.6], [0., 0.], dir, 4.85, 0.4).unwrap();
            assert_eq!(m, [0.28, 0.28]);
            assert!(displacement([0., 4.6], [0., 0.], dir, 4.85, 0.3).is_none());
            assert!(displacement([0., 5.], [0., 0.], dir, 4.85, 0.4).is_none());
        }
    }
}
