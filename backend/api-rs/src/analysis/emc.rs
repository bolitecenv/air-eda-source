//! Bare-board FDTD adapter. No inferred switching activity or compliance verdict.
//!
//! Version 2 solves with AIR-eda's own FDTD (`emc-fdtd-rs`) inside the
//! analysis process. The extension ID keeps its historical name so saved
//! conditions and 1.x results stay readable; 1.x results name openEMS in
//! their `solver` field.
use super::types::{JobParameters, Layer, Snapshot};
use crate::{
    common::pour_geometry::contour_area2,
    dc_analysis::{overlay, rect, Shape},
};
use core_rs::Project;
use i_overlay::core::overlay_rule::OverlayRule;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
pub const ID: &str = "emc-radiation-openems";
pub const VERSION: &str = "2.1.0";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshConvergence {
    pub enabled: bool,
    pub max_levels: u32,
    pub refinement_factor: f64,
    #[serde(default = "default_time_budget")]
    pub time_budget_seconds: u32,
}
fn default_time_budget() -> u32 {
    1800
}
impl Default for MeshConvergence {
    fn default() -> Self {
        Self {
            enabled: true,
            max_levels: 3,
            refinement_factor: 1.5,
            time_budget_seconds: default_time_budget(),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dielectric {
    pub epsilon_r: f64,
    pub conductivity_s_m: f64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub signal_net: String,
    pub reference_net: String,
    pub signal_layer: String,
    pub reference_layer: String,
    pub x_mm: f64,
    pub y_mm: f64,
    pub resistance_ohm: f64,
    pub incident_power_w: f64,
    // Old snapshots keep their point feed; never silently change excitation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture_mm: Option<f64>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parameters {
    pub layers: Vec<Layer>,
    pub dielectrics: Vec<Dielectric>,
    pub port: Port,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_xy_mm: Option<[f64; 2]>,
    pub frequencies_mhz: Vec<f64>,
    pub mesh_step_mm: f64,
    pub air_padding_mm: f64,
    pub distance_m: f64,
    pub angular_step_deg: u32,
    pub max_timesteps: u32,
    pub end_criteria: f64,
    pub via_plating_um: f64,
    // Missing in 1.0 snapshots means a single mesh, never an implicit rerun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_convergence: Option<MeshConvergence>,
}
impl Parameters {
    pub fn defaults(p: &Project) -> Self {
        let layers = super::types::Parameters::defaults(p).layers;
        Self {
            dielectrics: (1..layers.len())
                .map(|_| Dielectric {
                    epsilon_r: 4.3,
                    conductivity_s_m: 0.,
                })
                .collect(),
            output_xy_mm: None,
            port: Port {
                signal_net: String::new(),
                reference_net: String::new(),
                signal_layer: layers[0].layer.clone(),
                reference_layer: layers.last().unwrap().layer.clone(),
                x_mm: 0.,
                y_mm: 0.,
                resistance_ohm: 50.,
                incident_power_w: 0.001,
                aperture_mm: Some(1.),
            },
            layers,
            frequencies_mhz: vec![1000.],
            mesh_step_mm: 1.,
            air_padding_mm: 40.,
            distance_m: 3.,
            angular_step_deg: 10,
            max_timesteps: 200000,
            end_criteria: 1e-5,
            via_plating_um: 25.,
            mesh_convergence: Some(MeshConvergence::default()),
        }
    }
    pub fn validate(&self, p: &Project) -> Result<(), String> {
        if self.mesh_convergence.as_ref().is_some_and(|c| {
            !(3..=6).contains(&c.max_levels)
                || ![1.25, 1.5, 2.0].contains(&c.refinement_factor)
                || !(300..=43200).contains(&c.time_budget_seconds)
        }) {
            return Err(
                "EMC mesh study requires 3..6 levels, refinement factor 1.25/1.5/2 and time budget 300..43200 seconds".into(),
            );
        }
        let ok = |x: f64, a: f64, b: f64| x.is_finite() && x >= a && x <= b;
        let names = crate::auto_router::copper_layers(p.board.layer_count);
        if self.layers.len() < 2
            || self.layers.len() > 20
            || self.layers.iter().map(|l| &l.layer).ne(names.iter())
            || self.dielectrics.len() + 1 != self.layers.len()
        {
            return Err("EMC stack must contain every copper layer in front-to-back order and one dielectric per gap".into());
        }
        for (i, l) in self.layers.iter().enumerate() {
            if !ok(l.z_mm, 0., 20.)
                || !ok(l.copper_um, 1., 500.)
                || (i > 0 && l.z_mm - self.layers[i - 1].z_mm <= 0.05)
            {
                return Err("EMC copper plane z must increase with gaps >0.05 mm".into());
            }
        }
        if self
            .dielectrics
            .iter()
            .any(|d| !ok(d.epsilon_r, 1., 100.) || !ok(d.conductivity_s_m, 0., 10.))
        {
            return Err("invalid dielectric relative permittivity or conductivity".into());
        }
        let q = &self.port;
        if q.aperture_mm.is_none() && self.mesh_convergence.as_ref().is_some_and(|c| c.enabled) {
            return Err("specify a finite feed aperture in mm before automatic mesh comparison; legacy point feeds change effective size with the grid".into());
        }
        if q.signal_net.trim().is_empty()
            || q.reference_net.trim().is_empty()
            || q.signal_net == q.reference_net
            || q.signal_layer == q.reference_layer
            || !names.contains(&q.signal_layer)
            || !names.contains(&q.reference_layer)
            || !ok(q.x_mm, -10000., 10000.)
            || !ok(q.y_mm, -10000., 10000.)
            || !ok(q.resistance_ohm, 0.1, 10000.)
            || !ok(q.incident_power_w, 1e-12, 10000.)
            || q.aperture_mm.is_some_and(|v| !ok(v, 0.1, 10.))
        {
            return Err("specify a vertical lumped port between different signal/reference nets and layers, with positive impedance and incident power".into());
        }
        if let Some([x, y]) = self.output_xy_mm {
            let aperture = q
                .aperture_mm
                .ok_or("two-port analysis requires a finite aperture")?;
            if !ok(x, -10000., 10000.)
                || !ok(y, -10000., 10000.)
                || (x - q.x_mm).abs().max((y - q.y_mm).abs()) <= aperture
            {
                return Err("output port must be finite and clear of the input aperture".into());
            }
            if self.mesh_convergence.as_ref().is_some_and(|c| c.enabled) {
                return Err("compare two-port spectra on separate meshes; automatic far-field convergence does not test S21".into());
            }
        }
        if self.frequencies_mhz.is_empty()
            || self.frequencies_mhz.len() > 9
            || self.frequencies_mhz.iter().any(|f| !ok(*f, 10., 10000.))
            || self.frequencies_mhz.windows(2).any(|w| w[0] >= w[1])
        {
            return Err("provide 1..9 strictly increasing frequencies in 10..10000 MHz".into());
        }
        if !ok(self.mesh_step_mm, 0.05, 5.)
            || !ok(self.air_padding_mm, 5., 1000.)
            || !ok(self.distance_m, 0.1, 10000.)
            || ![5, 10, 15, 30].contains(&self.angular_step_deg)
            || !(1000..=1000000).contains(&self.max_timesteps)
            || !ok(self.end_criteria, 1e-7, 1e-3)
            || !ok(self.via_plating_um, 1., 200.)
        {
            return Err("invalid EMC mesh, padding, distance, angles or time-domain limits".into());
        }
        Ok(())
    }
}
type Triangle = [[f64; 2]; 3];
fn triangles(shape: &Shape) -> Result<Vec<Triangle>, String> {
    let mut out = Vec::new();
    // Overlay provides disjoint outer + hole groups. Earcut keeps holes rather
    // than approximating copper planes by their bounding rectangles.
    for group in overlay(shape, &vec![], OverlayRule::Subject) {
        let mut xy = Vec::new();
        let mut holes = Vec::new();
        for (i, c) in group.iter().enumerate() {
            if i > 0 {
                holes.push(xy.len() / 2);
            }
            for p in c {
                xy.extend([p.x as f64 / 10000., p.y as f64 / 10000.]);
            }
        }
        let indices = earcutr::earcut(&xy, &holes, 2).map_err(|e| e.to_string())?;
        let mut total = 0.;
        for t in indices.as_chunks::<3>().0 {
            let v = t.map_array(&xy);
            total += ((v[1][0] - v[0][0]) * (v[2][1] - v[0][1])
                - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]))
                .abs()
                / 2.;
            out.push(v);
        }
        let expected = group.iter().map(|c| contour_area2(c)).sum::<i128>().abs() as f64 / 2e8;
        if (total - expected).abs() > 1e-7_f64.max(expected * 1e-8) {
            return Err("EMC triangulation failed area conservation".into());
        }
        if out.len() > 50000 {
            return Err("EMC geometry exceeds 50000 triangles".into());
        }
    }
    Ok(out)
}
trait TriangleIndices {
    fn map_array(&self, xy: &[f64]) -> Triangle;
}
impl TriangleIndices for [usize] {
    fn map_array(&self, xy: &[f64]) -> Triangle {
        [
            [xy[2 * self[0]], xy[2 * self[0] + 1]],
            [xy[2 * self[1]], xy[2 * self[1] + 1]],
            [xy[2 * self[2]], xy[2 * self[2] + 1]],
        ]
    }
}
fn contains(shape: &Shape, x: f64, y: f64) -> bool {
    // Require a 0.002 mm contact patch entirely inside the named conductor.
    let patch = rect(
        (x * 10000.).round() as i64 - 10,
        (y * 10000.).round() as i64 - 10,
        20,
    );
    overlay(&patch, shape, OverlayRule::Difference).is_empty()
}
fn intersects(shape: &Shape, x: f64, y: f64) -> bool {
    let patch = rect(
        (x * 10000.).round() as i64 - 10,
        (y * 10000.).round() as i64 - 10,
        20,
    );
    !overlay(&patch, shape, OverlayRule::Intersect).is_empty()
}
pub(super) fn prepare(s: &Snapshot) -> Result<Value, String> {
    let JobParameters::Emc(p) = &s.parameters else {
        return Err("EMC parameters required".into());
    };
    p.validate(&s.project)?;
    let g = super::geometry::geometry(s, &p.layers, p.via_plating_um)?;
    let mut solid_barrels = Vec::new();
    for barrel in &g.barrels {
        // The external PEC boundary is retained. The inside of plated drills is
        // filled PEC: fields inside the hole and conductor losses are excluded.
        if let Some(outer) = barrel.first() {
            solid_barrels.push(outer.clone());
        }
    }
    let mut ports = vec![p.port.clone()];
    if let Some([x_mm, y_mm]) = p.output_xy_mm {
        ports.push(Port {
            x_mm,
            y_mm,
            ..p.port.clone()
        });
    }
    for q in &ports {
        let feed_patch = q.aperture_mm.map(|size| {
            rect(
                ((q.x_mm - size / 2.) * 10000.).round() as i64,
                ((q.y_mm - size / 2.) * 10000.).round() as i64,
                (size * 10000.).round() as i64,
            )
        });
        for (net, layer) in [
            (&q.signal_net, &q.signal_layer),
            (&q.reference_net, &q.reference_layer),
        ] {
            if !g.regions.iter().any(|r| {
                &r.net_name == net && &r.layer == layer && contains(r.dc_contours(), q.x_mm, q.y_mm)
            }) {
                return Err(format!(
                    "port ({}, {}) mm is not inside {net} copper on {layer}",
                    q.x_mm, q.y_mm
                ));
            }
            if let Some(patch) = &feed_patch {
                let mut contact = Shape::new();
                for r in &g.regions {
                    if &r.net_name == net && &r.layer == layer {
                        contact.extend(r.dc_contours().iter().cloned());
                    }
                    if &r.layer == layer
                        && &r.net_name != net
                        && !overlay(patch, r.dc_contours(), OverlayRule::Intersect).is_empty()
                    {
                        return Err("feed aperture overlaps foreign-net copper".into());
                    }
                }
                if !overlay(patch, &contact, OverlayRule::Difference).is_empty() {
                    return Err("entire feed aperture must fit inside both signal and reference copper; reduce aperture or move port".into());
                }
            }
        }
        for (net, layer) in [
            (&q.signal_net, &q.signal_layer),
            (&q.reference_net, &q.reference_layer),
        ] {
            if g.regions.iter().any(|r| {
                &r.layer == layer
                    && &r.net_name != net
                    && intersects(r.dc_contours(), q.x_mm, q.y_mm)
            }) {
                return Err("port contact overlaps foreign-net copper".into());
            }
        }
        let si = p
            .layers
            .iter()
            .position(|l| l.layer == q.signal_layer)
            .unwrap();
        let ri = p
            .layers
            .iter()
            .position(|l| l.layer == q.reference_layer)
            .unwrap();
        if intersects(&solid_barrels, q.x_mm, q.y_mm)
            || (si.min(ri) + 1..si.max(ri)).any(|i| intersects(&g.copper[i], q.x_mm, q.y_mm))
            || feed_patch.as_ref().is_some_and(|patch| {
                !overlay(patch, &solid_barrels, OverlayRule::Intersect).is_empty()
                    || (si.min(ri) + 1..si.max(ri))
                        .any(|i| !overlay(patch, &g.copper[i], OverlayRule::Intersect).is_empty())
            })
        {
            return Err("port passes through a plated barrel or intermediate conductor; choose an unobstructed vertical feed".into());
        }
    }
    let substrate = triangles(&g.substrate)?;
    let copper = g
        .copper
        .iter()
        .map(triangles)
        .collect::<Result<Vec<_>, _>>()?;
    let barrels = triangles(&solid_barrels)?;
    if substrate.len() + copper.iter().map(Vec::len).sum::<usize>() + barrels.len() > 50000 {
        return Err("EMC geometry exceeds 50000 total triangles".into());
    }
    let points = substrate
        .iter()
        .chain(copper.iter().flatten())
        .chain(barrels.iter())
        .flatten();
    let mut bbox = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for v in points {
        bbox[0] = bbox[0].min(v[0]);
        bbox[1] = bbox[1].min(v[1]);
        bbox[2] = bbox[2].max(v[0]);
        bbox[3] = bbox[3].max(v[1]);
    }
    if !bbox.iter().all(|v| v.is_finite()) {
        return Err("empty EMC geometry".into());
    }
    // Physical sizing guides, resolved in the same world coordinates as copper.
    // Long straight tracks need transverse resolution, not a globally tiny grid.
    let mut mesh_features = Vec::new();
    let mut guide = |id: String, bounds: [f64; 4], steps: [f64; 2]| {
        mesh_features.push(json!({"id":id,"bounds_mm":bounds,"max_step_mm":steps}));
    };
    for t in s
        .project
        .board
        .traces
        .iter()
        .filter(|t| t.layer.ends_with("copper") && t.width > 0.)
    {
        let (x1, y1, x2, y2, w) = (
            t.x1 / 10.,
            t.y1 / 10.,
            t.x2 / 10.,
            t.y2 / 10.,
            t.width / 10.,
        );
        let dx = (x2 - x1).abs();
        let dy = (y2 - y1).abs();
        guide(
            format!("track:{}", t.id),
            [
                x1.min(x2) - w / 2.,
                y1.min(y2) - w / 2.,
                x1.max(x2) + w / 2.,
                y1.max(y2) + w / 2.,
            ],
            [
                if dy < 1e-8 { 0. } else { w / 2.5 },
                if dx < 1e-8 { 0. } else { w / 2.5 },
            ],
        );
        for (i, (x, y)) in [(x1, y1), (x2, y2)].into_iter().enumerate() {
            guide(
                format!("track-end:{}:{i}", t.id),
                [x - w / 2., y - w / 2., x + w / 2., y + w / 2.],
                [w / 2.5; 2],
            );
        }
    }
    for (pad, _) in crate::common::footprint::collect_part_pad_flashes(&s.project, &s.library) {
        let (x, y, w, h) = (pad.cx / 10., pad.cy / 10., pad.w / 10., pad.h / 10.);
        if w > 0. && h > 0. {
            guide(
                format!("pad:{}:{}", pad.refdes, pad.pin),
                [x - w / 2., y - h / 2., x + w / 2., y + h / 2.],
                [w / 2.5, h / 2.5],
            );
        }
        if pad.npth {
            let (w, h) = (pad.hole_width / 10., pad.hole_height / 10.);
            guide(
                format!("hole:{}:{}", pad.refdes, pad.pin),
                [x - w / 2., y - h / 2., x + w / 2., y + h / 2.],
                [w / 2.5, h / 2.5],
            );
        }
    }
    for (i, ring) in solid_barrels.iter().enumerate() {
        let xs: Vec<_> = ring.iter().map(|p| p.x as f64 / 10000.).collect();
        let ys: Vec<_> = ring.iter().map(|p| p.y as f64 / 10000.).collect();
        let (x0, x1) = (
            xs.iter().copied().fold(f64::INFINITY, f64::min),
            xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        let (y0, y1) = (
            ys.iter().copied().fold(f64::INFINITY, f64::min),
            ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        guide(
            format!("barrel:{i}"),
            [x0, y0, x1, y1],
            [(x1 - x0) / 2.5, (y1 - y0) / 2.5],
        );
    }
    let min_feature = s
        .project
        .board
        .traces
        .iter()
        .filter(|t| t.layer.ends_with("copper") && t.width > 0.)
        .map(|t| t.width / 10.)
        .chain(s.project.board.vias.iter().map(|v| v.drill / 10.))
        .fold(p.mesh_step_mm * 2., f64::min);
    Ok(
        json!({"parameters":p,"substrate":substrate,"copper":copper,"barrels":barrels,"bbox_mm":bbox,"minimum_trace_or_drill_mm":min_feature,"mesh_features":mesh_features}),
    )
}
/// Threads for one solve: `AIR_EDA_EMC_THREADS`, else four.
fn threads() -> usize {
    std::env::var("AIR_EDA_EMC_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n: &usize| (1..=256).contains(n))
        .unwrap_or(4)
}

pub fn analyze(s: &Snapshot) -> Result<Value, String> {
    let model = prepare(s)?;
    let work = std::env::current_dir().map_err(|e| e.to_string())?;
    fs::write(
        work.join("emc-model.json"),
        serde_json::to_vec(&model).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let options = emc_fdtd_rs::study::StudyOptions {
        threads: threads(),
        cache_dir: std::env::var_os("AIR_EDA_EMC_CACHE_DIR").map(std::path::PathBuf::from),
        solver_build: emc_fdtd_rs::BUILD.into(),
        max_wall_seconds: emc_fdtd_rs::study::MAX_WALL_SECONDS,
    };
    match emc_fdtd_rs::study::run(&model, &work.join("emc-result.json"), &options) {
        Ok(result) => Ok(result),
        Err(failure) => {
            if let Some(result) = interrupted_result(&work, failure.reason) {
                return Ok(result);
            }
            Err(failure.detail)
        }
    }
}

/// Only complete numerical levels may survive a killed native solve. A timeout
/// is never a successful convergence check, even if a checkpoint was passing.
pub(super) fn interrupted_result(work: &std::path::Path, reason: &str) -> Option<Value> {
    let path = work.join("emc-result.json");
    if std::fs::metadata(&path).ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut report: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if report["convergence"]["mesh_check"]["levels"]
        .as_array()?
        .is_empty()
        || report["samples"].as_array()?.is_empty()
    {
        return None;
    }
    report["status"] = json!("unverified");
    report["convergence"]["mesh_verified"] = json!(false);
    report["convergence"]["mesh_check"]["state"] = json!("incomplete");
    report["convergence"]["mesh_check"]["stop_reason"] = json!(reason);
    Some(report)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn triangulation_keeps_holes_and_islands() {
        let mut shape = rect(0, 0, 100000);
        let mut hole = rect(20000, 20000, 20000);
        hole[0].reverse();
        shape.extend(hole);
        shape.extend(rect(120000, 0, 10000));
        let t = triangles(&shape).unwrap();
        let area: f64 = t
            .iter()
            .map(|v| {
                ((v[1][0] - v[0][0]) * (v[2][1] - v[0][1])
                    - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]))
                    .abs()
                    / 2.
            })
            .sum();
        assert!((area - 97.).abs() < 1e-8);
        assert!(!contains(&shape, 3., 3.));
        assert!(contains(&shape, 1., 1.));
    }
    #[test]
    fn defaults_require_explicit_excitation() {
        let p = Project::new("emc");
        let mut v = Parameters::defaults(&p);
        assert!(v.validate(&p).is_err());
        v.port.signal_net = "signal".into();
        v.port.reference_net = "GND".into();
        assert!(v.validate(&p).is_ok());
        v.frequencies_mhz = vec![1000., 900.];
        assert!(v.validate(&p).is_err());
    }
    #[test]
    fn old_point_feed_is_preserved_but_cannot_claim_mesh_convergence() {
        let p = Project::new("legacy-emc");
        let mut v = Parameters::defaults(&p);
        v.port.signal_net = "signal".into();
        v.port.reference_net = "GND".into();
        let mut old = serde_json::to_value(&v).unwrap();
        old["port"].as_object_mut().unwrap().remove("aperture_mm");
        let mut legacy: Parameters = serde_json::from_value(old).unwrap();
        assert!(legacy.port.aperture_mm.is_none());
        assert!(legacy
            .validate(&p)
            .unwrap_err()
            .contains("finite feed aperture"));
        legacy.mesh_convergence = None;
        assert!(legacy.validate(&p).is_ok());
        legacy.port.aperture_mm = Some(0.);
        assert!(legacy.validate(&p).is_err());
    }
}
