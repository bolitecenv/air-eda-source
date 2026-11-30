use crate::{dc_analysis, ComponentFootprint};
use core_rs::Project;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const VERSION: &str = "1.0.0";
pub const THERMAL: &str = "thermal-steady-2d5";
pub const DC: &str = "dc-loss";
pub const DC_FIELD: &str = "dc-current-voltage";
pub const MAX_NODES: usize = 60_000;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DcParameters {
    pub case_id: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub layer: String,
    pub z_mm: f64,
    pub copper_um: f64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeatSource {
    pub id: String,
    pub layer: String,
    pub power_w: f64,
    pub x_mm: f64,
    pub y_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parameters {
    pub dc_case_ids: Vec<String>,
    pub layers: Vec<Layer>,
    pub ambient_c: f64,
    pub top_h_w_m2k: f64,
    pub bottom_h_w_m2k: f64,
    pub dielectric_k_xy: f64,
    pub dielectric_k_z: f64,
    pub copper_k: f64,
    pub via_plating_um: f64,
    pub mesh_step_mm: f64,
    pub sources: Vec<HeatSource>,
}
impl Parameters {
    pub fn defaults(project: &Project) -> Self {
        let names = crate::auto_router::copper_layers(project.board.layer_count);
        let n = names.len().max(2);
        Self {
            dc_case_ids: vec![],
            layers: names
                .into_iter()
                .enumerate()
                .map(|(i, layer)| Layer {
                    layer,
                    z_mm: 1.6 * i as f64 / (n - 1) as f64,
                    copper_um: 35.,
                })
                .collect(),
            ambient_c: 25.,
            top_h_w_m2k: 10.,
            bottom_h_w_m2k: 10.,
            dielectric_k_xy: 0.3,
            dielectric_k_z: 0.3,
            copper_k: 385.,
            via_plating_um: 25.,
            mesh_step_mm: 2.,
            sources: vec![],
        }
    }
    pub fn validate(&self, project: &Project, extension: &str) -> Result<(), String> {
        if extension != THERMAL && extension != DC {
            return Err("unknown analysis extension".into());
        }
        let pos = |x: f64, min: f64, max: f64| x.is_finite() && x >= min && x <= max;
        if !pos(self.ambient_c, -50., 150.)
            || !pos(self.mesh_step_mm, 0.05, 10.)
            || !pos(self.dielectric_k_xy, 0.01, 100.)
            || !pos(self.dielectric_k_z, 0.01, 100.)
            || !pos(self.copper_k, 1., 1000.)
            || !pos(self.via_plating_um, 1., 200.)
            || !pos(self.top_h_w_m2k, 0., 10000.)
            || !pos(self.bottom_h_w_m2k, 0., 10000.)
            || self.top_h_w_m2k + self.bottom_h_w_m2k <= 0.
            || self.copper_k <= self.dielectric_k_xy.max(self.dielectric_k_z)
        {
            return Err(
                "invalid thermal material, convection, temperature or mesh (0.05..10 mm)".into(),
            );
        }
        let layers = crate::auto_router::copper_layers(project.board.layer_count);
        if self.layers.len() < 2
            || self.layers.len() > 20
            || self.layers.iter().map(|l| &l.layer).ne(layers.iter())
        {
            return Err("thermal stack must list every board copper layer in front-to-back order (at least two)".into());
        }
        for (i, l) in self.layers.iter().enumerate() {
            if !pos(l.z_mm, 0., 20.)
                || !pos(l.copper_um, 1., 500.)
                || (i > 0
                    && l.z_mm - self.layers[i - 1].z_mm
                        <= (l.copper_um + self.layers[i - 1].copper_um) / 2000.)
            {
                return Err("invalid stack: copper centre z must increase, with dielectric between copper layers".into());
            }
        }
        if self.sources.len() > 128 || self.dc_case_ids.len() > 32 {
            return Err("too many sources/DC cases".into());
        }
        let mut ids = HashSet::new();
        for s in &self.sources {
            if s.id.is_empty()
                || s.id.len() > 100
                || !ids.insert(&s.id)
                || !layers.contains(&s.layer)
                || !pos(s.power_w, 0., 10000.)
                || !pos(s.x_mm, -10000., 10000.)
                || !pos(s.y_mm, -10000., 10000.)
                || !pos(s.width_mm, 0.01, 1000.)
                || !pos(s.height_mm, 0.01, 1000.)
            {
                return Err(
                    "invalid/duplicate heat source (coordinates are rectangle centre in mm)".into(),
                );
            }
        }
        let mut nets = HashSet::new();
        for id in &self.dc_case_ids {
            let c = project
                .board
                .dc_analysis_cases
                .iter()
                .find(|c| c.id == *id)
                .ok_or("selected DC case missing")?;
            if !nets.insert(&c.net) {
                return Err(
                    "select only one operating case per net; duplicate losses cannot be added"
                        .into(),
                );
            }
            if extension == THERMAL
                && (c.layers.len() != self.layers.len()
                    || self.layers.iter().any(|l| {
                        !c.layers.iter().any(|d| {
                            d.layer == l.layer
                                && d.copper_um.is_some_and(|v| (v - l.copper_um).abs() < 1e-8)
                                && d.z_mm.is_some_and(|v| (v - l.z_mm).abs() < 1e-8)
                        })
                    })
                    || c.via_plating_um
                        .is_none_or(|v| (v - self.via_plating_um).abs() > 1e-8))
            {
                return Err(format!(
                    "DC case {}: copper thickness, z and plating must match thermal stack",
                    c.name
                ));
            }
        }
        if extension == DC && self.dc_case_ids.is_empty() {
            return Err("select a saved DC case".into());
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub extension: String,
    pub extension_version: String,
    pub fingerprint: String,
    pub revision: String,
    pub project: Project,
    pub library: HashMap<String, ComponentFootprint>,
    pub parameters: JobParameters,
}
pub fn manifests() -> Value {
    json!({"schema_version":1,"extensions":[
        {"id":DC_FIELD,"version":VERSION,"name":"DC current / voltage drop","visualization":{"kind":"board-scalar","quantity":"drop_mv","unit":"mV","coordinates":"canvas-10-per-mm","layer_selection":true},"input":"board-snapshot-v1 + saved DC case","parameters_schema":"dc-current-voltage-v1"},
        {"id":DC,"visualization":{"kind":"board-scalar","quantity":"loss_w","unit":"W / cell","coordinates":"canvas-10-per-mm","layer_selection":true},"version":VERSION,"name":"DC loss distribution","input":"board-snapshot-v1 + saved DC cases","output":"layer/cell loss_w, contours in canvas (10/mm)","parameters_schema":"analysis-parameters-v1"},
        {"id":super::emc::ID,"two_port":{"parameter":"output_xy_mm","quantities":["s11_db","s21_db","ez_rms_v_m"],"coordinates":"pcb-mm"},"visualization":{"kind":"far-field-polar","quantity":"relative_e_db","unit":"dB","coordinates":"azimuth-at-saved-port","frequency_selection":true},"version":super::emc::VERSION,"name":"Bare PCB far field / two-port transmission (FDTD)","parameters_schema":"emc-radiation-v1","timeout_seconds":43260,"default_budget_seconds":1800,"max_cells":12000000},
        {"id":THERMAL,"visualization":{"kind":"board-scalar","quantity":"temperature_c","unit":"°C","coordinates":"canvas-10-per-mm","layer_selection":true},"version":VERSION,"name":"Steady 2.5D thermal","input":"board-snapshot-v1 + analysis-parameters-v1","output":"layer/cell temperature_c, contours in canvas (10/mm)","parameters_schema":"analysis-parameters-v1"}
    ],"limits":{"max_nodes_per_mesh":MAX_NODES,"timeout_seconds":300,"max_queued_jobs":32},"execution":"registered built-in adapters in isolated worker process; no uploaded executable code"})
}
pub fn run(snapshot: &Snapshot) -> Result<Value, String> {
    if snapshot.schema_version != 1
        || !(snapshot.extension_version == VERSION
            || (snapshot.extension == super::emc::ID
                && snapshot.extension_version == super::emc::VERSION))
    {
        return Err("unsupported snapshot/extension version".into());
    }
    snapshot
        .parameters
        .validate(&snapshot.project, &snapshot.extension)?;
    if snapshot.extension == super::emc::ID {
        return super::emc::analyze(snapshot);
    }
    if let JobParameters::Dc(p) = &snapshot.parameters {
        let case = snapshot
            .project
            .board
            .dc_analysis_cases
            .iter()
            .find(|c| c.id == p.case_id)
            .ok_or("DC case missing")?;
        let mut report = dc_analysis::analyze(&snapshot.project, &snapshot.library, case);
        report["revision"] = json!(snapshot.revision);
        report["fingerprint"] = json!(snapshot.fingerprint);
        return Ok(report);
    }
    let parameters = snapshot.parameters.thermal()?;
    let mut reports = Vec::new();
    for id in &parameters.dc_case_ids {
        let case = snapshot
            .project
            .board
            .dc_analysis_cases
            .iter()
            .find(|c| c.id == *id)
            .ok_or("DC case missing")?;
        let report = dc_analysis::analyze(&snapshot.project, &snapshot.library, case);
        if report["result"].is_null() {
            return Err(format!("DC {}: {}", case.name, report["reason"]));
        }
        if snapshot.extension == THERMAL
            && (report["status"] != "estimated"
                || report["result"]["loads"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|l| l["nonpositive_voltage"] == true))
        {
            return Err(format!("DC {} is unverified or has a nonphysical load voltage; refine/fix DC conditions before thermal coupling",case.name));
        }
        reports.push(report);
    }
    if snapshot.extension == DC {
        return Ok(
            json!({"status":if reports.iter().all(|r|r["status"]=="estimated"){"estimated"}else{"unverified"},"dc_reports":reports,"manufacturing_release":false}),
        );
    }
    super::thermal::analyze(snapshot, reports)
}

// Untagged retains the v1 thermal snapshot wire format. Each variant rejects
// unknown fields; validation also binds the variant to its registered adapter.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JobParameters {
    Dc(DcParameters),
    Thermal(Parameters),
    Emc(super::emc::Parameters),
}
impl From<Parameters> for JobParameters {
    fn from(p: Parameters) -> Self {
        Self::Thermal(p)
    }
}
impl JobParameters {
    pub fn thermal(&self) -> Result<&Parameters, String> {
        match self {
            Self::Thermal(p) => Ok(p),
            _ => Err("thermal parameters required".into()),
        }
    }
    pub fn validate(&self, p: &Project, extension: &str) -> Result<(), String> {
        match self {
            Self::Dc(v) if extension == DC_FIELD => {
                let case = p
                    .board
                    .dc_analysis_cases
                    .iter()
                    .find(|c| c.id == v.case_id)
                    .ok_or("DC case missing")?;
                core_rs::dc_model::validate_dc_analysis_cases(std::slice::from_ref(case))
            }
            Self::Thermal(v) => v.validate(p, extension),
            Self::Emc(v) if extension == super::emc::ID => v.validate(p),
            _ => Err("parameter schema does not match extension".into()),
        }
    }
}
