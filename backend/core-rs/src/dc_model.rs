//! Saved boundary conditions for the PCB's DC resistive-sheet estimate.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DcAnalysisCase {
    pub id: String,
    pub name: String,
    pub net: String,
    pub source: Option<DcSource>,
    #[serde(default)]
    pub loads: Vec<DcLoad>,
    #[serde(default)]
    pub layers: Vec<DcLayer>,
    pub temperature_c: Option<f64>,
    pub via_plating_um: Option<f64>,
    pub mesh_step_mm: Option<f64>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DcSource {
    /// Physical geometry key from the API; moved/replaced pads invalidate it.
    pub pad_key: String,
    pub voltage_v: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DcLoad {
    pub id: String,
    pub pad_key: String,
    /// Positive current withdrawn to an ideal external return.
    pub current_a: f64,
    pub min_voltage_v: Option<f64>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DcLayer {
    pub layer: String,
    pub copper_um: Option<f64>,
    /// Stack position; required for a net with through barrels.
    pub z_mm: Option<f64>,
}

pub fn validate_dc_analysis_cases(cases: &[DcAnalysisCase]) -> Result<(), String> {
    if cases.len() > 32 {
        return Err("at most 32 DC cases".into());
    }
    let mut ids = std::collections::BTreeSet::new();
    for c in cases {
        if c.id.trim().is_empty()
            || c.id.len() > 100
            || !ids.insert(&c.id)
            || c.name.len() > 200
            || c.net.trim().is_empty()
            || c.net.len() > 200
        {
            return Err("case id/name/net invalid or duplicate".into());
        }
        if c.loads.len() > 64 || c.layers.len() > 20 {
            return Err("at most 64 loads and 20 layers".into());
        }
        let positive =
            |v: Option<f64>, max: f64| v.is_none_or(|v| v.is_finite() && v > 0.0 && v <= max);
        if c.via_plating_um.is_some_and(|v| v < 0.1)
            || !positive(c.via_plating_um, 500.0)
            || !positive(c.mesh_step_mm, 5.0)
            || c.mesh_step_mm.is_some_and(|h| h < 0.005)
            || c.temperature_c
                .is_some_and(|t| !t.is_finite() || !(-50.0..=150.0).contains(&t))
        {
            return Err("invalid temperature, plating or mesh step (0.005..5 mm)".into());
        }
        if c.source.as_ref().is_some_and(|s| {
            s.pad_key.len() > 2000
                || !s.voltage_v.is_finite()
                || s.voltage_v <= 0.0
                || s.voltage_v > 1000.0
        }) {
            return Err("invalid source pad/voltage".into());
        }
        let mut loads = std::collections::BTreeSet::new();
        for l in &c.loads {
            if l.id.trim().is_empty()
                || l.id.len() > 100
                || !loads.insert(&l.id)
                || l.pad_key.len() > 2000
                || !l.current_a.is_finite()
                || l.current_a <= 0.0
                || l.current_a > 10000.0
                || l.min_voltage_v.is_some_and(|v| !v.is_finite() || v < 0.0)
            {
                return Err("invalid or duplicate load".into());
            }
        }
        let mut layers = std::collections::BTreeSet::new();
        for l in &c.layers {
            if l.copper_um.is_some_and(|v| v < 0.1)
                || !layers.insert(&l.layer)
                || !positive(l.copper_um, 1000.0)
                || l.z_mm
                    .is_some_and(|z| !z.is_finite() || !(0.0..=100.0).contains(&z))
            {
                return Err("invalid or duplicate layer condition".into());
            }
        }
    }
    Ok(())
}
