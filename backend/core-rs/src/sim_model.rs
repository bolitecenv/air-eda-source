//! Saved conditions for the schematic circuit simulation (SPICE).
//!
//! Stimulus lives here, attached to schematic nets, rather than as source
//! symbols on the sheet: a source symbol would be a component, and components
//! flow into board sync and the BOM. Keeping stimulus out of the component list
//! means a simulation setup can never place a part on the PCB.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Upper bound on transient/sweep points a saved setup may request. The
/// browser-side solver holds every point in memory.
pub const MAX_SIMULATION_POINTS: f64 = 1_000_000.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CircuitSimulationSettings {
    /// Net that becomes SPICE node 0.
    #[serde(default = "default_ground_net")]
    pub ground_net: String,
    #[serde(default)]
    pub sources: Vec<SimSource>,
    /// Per-occurrence overrides keyed by canonical component path
    /// (`/top/(i/<instance>)*/c/<component>`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<String, ComponentSimSettings>,
    #[serde(default)]
    pub analysis: SimAnalysis,
}

fn default_ground_net() -> String {
    "GND".into()
}

impl Default for CircuitSimulationSettings {
    fn default() -> Self {
        Self {
            ground_net: default_ground_net(),
            sources: Vec::new(),
            components: BTreeMap::new(),
            analysis: SimAnalysis::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimSourceKind {
    Voltage,
    Current,
}

/// An ideal stimulus between two schematic nets. `negative_net = None` means
/// the configured ground net. A current source pushes current out of its
/// positive terminal into `positive_net` (SPICE convention reversed for
/// readability; the netlist writer handles the sign).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimSource {
    pub id: String,
    pub name: String,
    pub kind: SimSourceKind,
    pub positive_net: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative_net: Option<String>,
    pub waveform: SourceWaveform,
    /// Small-signal magnitude for AC analysis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_magnitude: Option<f64>,
}

/// Units: volts or amperes, seconds, hertz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum SourceWaveform {
    Dc {
        value: f64,
    },
    Pulse {
        initial: f64,
        pulsed: f64,
        delay_s: f64,
        rise_s: f64,
        fall_s: f64,
        width_s: f64,
        period_s: f64,
    },
    Sine {
        offset: f64,
        amplitude: f64,
        frequency_hz: f64,
        #[serde(default)]
        delay_s: f64,
    },
    /// Piecewise-linear `(time_s, value)` points, strictly increasing in time.
    Pwl {
        points: Vec<[f64; 2]>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComponentSimSettings {
    /// Leave the part out; its pins become open circuits.
    #[serde(default)]
    pub exclude: bool,
    /// Model id from the SPICE model library, replacing MPN/generic lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Simulation-only value replacing the schematic Value (e.g. "4.7k").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SimAnalysis {
    #[default]
    OperatingPoint,
    Transient {
        step_s: f64,
        stop_s: f64,
        #[serde(default)]
        start_s: f64,
    },
    DcSweep {
        source_id: String,
        start: f64,
        stop: f64,
        step: f64,
    },
    Ac {
        points_per_decade: u32,
        start_hz: f64,
        stop_hz: f64,
    },
}

fn finite(label: &str, value: f64) -> Result<(), String> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(format!("{label} must be a finite number"))
    }
}

fn positive(label: &str, value: f64) -> Result<(), String> {
    finite(label, value)?;
    if value > 0.0 {
        Ok(())
    } else {
        Err(format!("{label} must be greater than zero"))
    }
}

fn non_negative(label: &str, value: f64) -> Result<(), String> {
    finite(label, value)?;
    if value >= 0.0 {
        Ok(())
    } else {
        Err(format!("{label} must not be negative"))
    }
}

fn validate_waveform(source: &str, waveform: &SourceWaveform) -> Result<(), String> {
    match waveform {
        SourceWaveform::Dc { value } => finite(&format!("{source}: value"), *value),
        SourceWaveform::Pulse {
            initial,
            pulsed,
            delay_s,
            rise_s,
            fall_s,
            width_s,
            period_s,
        } => {
            finite(&format!("{source}: initial"), *initial)?;
            finite(&format!("{source}: pulsed"), *pulsed)?;
            non_negative(&format!("{source}: delay"), *delay_s)?;
            positive(&format!("{source}: rise time"), *rise_s)?;
            positive(&format!("{source}: fall time"), *fall_s)?;
            non_negative(&format!("{source}: width"), *width_s)?;
            positive(&format!("{source}: period"), *period_s)?;
            if rise_s + width_s + fall_s > *period_s {
                return Err(format!(
                    "{source}: rise + width + fall must fit within the period"
                ));
            }
            Ok(())
        }
        SourceWaveform::Sine {
            offset,
            amplitude,
            frequency_hz,
            delay_s,
        } => {
            finite(&format!("{source}: offset"), *offset)?;
            finite(&format!("{source}: amplitude"), *amplitude)?;
            positive(&format!("{source}: frequency"), *frequency_hz)?;
            non_negative(&format!("{source}: delay"), *delay_s)
        }
        SourceWaveform::Pwl { points } => {
            if points.is_empty() {
                return Err(format!("{source}: PWL needs at least one point"));
            }
            let mut previous: Option<f64> = None;
            for [time, value] in points {
                non_negative(&format!("{source}: PWL time"), *time)?;
                finite(&format!("{source}: PWL value"), *value)?;
                if previous.is_some_and(|before| *time <= before) {
                    return Err(format!("{source}: PWL times must strictly increase"));
                }
                previous = Some(*time);
            }
            Ok(())
        }
    }
}

/// Structural validation only. Whether the nets exist in the schematic is a
/// netlisting diagnostic, because the schematic can change after saving.
pub fn validate_circuit_simulation(settings: &CircuitSimulationSettings) -> Result<(), String> {
    if settings.ground_net.trim().is_empty() {
        return Err("ground net must not be empty".into());
    }
    let mut ids = BTreeSet::new();
    for source in &settings.sources {
        if source.id.trim().is_empty() {
            return Err("source id must not be empty".into());
        }
        if !ids.insert(source.id.as_str()) {
            return Err(format!("duplicate source id {}", source.id));
        }
        if source.positive_net.trim().is_empty() {
            return Err(format!("{}: positive net must not be empty", source.id));
        }
        let negative = source
            .negative_net
            .as_deref()
            .unwrap_or(settings.ground_net.as_str());
        if negative.trim().is_empty() {
            return Err(format!("{}: negative net must not be empty", source.id));
        }
        if negative == source.positive_net {
            return Err(format!(
                "{}: positive and negative nets must differ",
                source.id
            ));
        }
        validate_waveform(&source.id, &source.waveform)?;
        if let Some(magnitude) = source.ac_magnitude {
            finite(&format!("{}: AC magnitude", source.id), magnitude)?;
        }
    }
    match &settings.analysis {
        SimAnalysis::OperatingPoint => {}
        SimAnalysis::Transient {
            step_s,
            stop_s,
            start_s,
        } => {
            positive("transient step", *step_s)?;
            positive("transient stop time", *stop_s)?;
            non_negative("transient start time", *start_s)?;
            if start_s >= stop_s {
                return Err("transient start time must be before the stop time".into());
            }
            if step_s > stop_s {
                return Err("transient step must not exceed the stop time".into());
            }
            if (stop_s - start_s) / step_s > MAX_SIMULATION_POINTS {
                return Err(format!(
                    "transient analysis would exceed {MAX_SIMULATION_POINTS} points"
                ));
            }
        }
        SimAnalysis::DcSweep {
            source_id,
            start,
            stop,
            step,
        } => {
            if !settings.sources.iter().any(|source| &source.id == source_id) {
                return Err(format!("DC sweep source {source_id} is not defined"));
            }
            finite("DC sweep start", *start)?;
            finite("DC sweep stop", *stop)?;
            finite("DC sweep step", *step)?;
            if *step == 0.0 || (stop - start) * step < 0.0 {
                return Err("DC sweep step must move from start toward stop".into());
            }
            if ((stop - start) / step).abs() > MAX_SIMULATION_POINTS {
                return Err(format!(
                    "DC sweep would exceed {MAX_SIMULATION_POINTS} points"
                ));
            }
        }
        SimAnalysis::Ac {
            points_per_decade,
            start_hz,
            stop_hz,
        } => {
            if !(1..=1000).contains(points_per_decade) {
                return Err("AC points per decade must be between 1 and 1000".into());
            }
            positive("AC start frequency", *start_hz)?;
            positive("AC stop frequency", *stop_hz)?;
            if start_hz >= stop_hz {
                return Err("AC start frequency must be below the stop frequency".into());
            }
            if !settings
                .sources
                .iter()
                .any(|source| source.ac_magnitude.is_some_and(|m| m != 0.0))
            {
                return Err("AC analysis needs a source with a nonzero AC magnitude".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dc(id: &str, net: &str, value: f64) -> SimSource {
        SimSource {
            id: id.into(),
            name: id.into(),
            kind: SimSourceKind::Voltage,
            positive_net: net.into(),
            negative_net: None,
            waveform: SourceWaveform::Dc { value },
            ac_magnitude: None,
        }
    }

    #[test]
    fn default_settings_are_valid_and_round_trip() {
        let settings = CircuitSimulationSettings::default();
        validate_circuit_simulation(&settings).unwrap();
        let json = serde_json::to_string(&settings).unwrap();
        let back: CircuitSimulationSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(settings, back);
        let empty: CircuitSimulationSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.ground_net, "GND");
    }

    #[test]
    fn rejects_sources_shorted_to_ground_and_duplicate_ids() {
        let mut settings = CircuitSimulationSettings::default();
        settings.sources.push(dc("v1", "GND", 5.0));
        assert!(validate_circuit_simulation(&settings).is_err());
        settings.sources[0].positive_net = "VCC".into();
        settings.sources.push(dc("v1", "IN", 1.0));
        assert!(validate_circuit_simulation(&settings)
            .unwrap_err()
            .contains("duplicate"));
    }

    #[test]
    fn rejects_unbounded_or_inverted_analyses() {
        let mut settings = CircuitSimulationSettings {
            analysis: SimAnalysis::Transient {
                step_s: 1e-12,
                stop_s: 1.0,
                start_s: 0.0,
            },
            ..Default::default()
        };
        assert!(validate_circuit_simulation(&settings).is_err());
        settings.analysis = SimAnalysis::DcSweep {
            source_id: "missing".into(),
            start: 0.0,
            stop: 5.0,
            step: 0.1,
        };
        assert!(validate_circuit_simulation(&settings).is_err());
        settings.sources.push(dc("v1", "VCC", 5.0));
        settings.analysis = SimAnalysis::DcSweep {
            source_id: "v1".into(),
            start: 0.0,
            stop: 5.0,
            step: -0.1,
        };
        assert!(validate_circuit_simulation(&settings).is_err());
        settings.analysis = SimAnalysis::Ac {
            points_per_decade: 10,
            start_hz: 10.0,
            stop_hz: 1e6,
        };
        assert!(validate_circuit_simulation(&settings)
            .unwrap_err()
            .contains("AC magnitude"));
    }

    #[test]
    fn pulse_must_fit_its_period() {
        let mut settings = CircuitSimulationSettings::default();
        let mut source = dc("v1", "IN", 0.0);
        source.waveform = SourceWaveform::Pulse {
            initial: 0.0,
            pulsed: 5.0,
            delay_s: 0.0,
            rise_s: 1e-6,
            fall_s: 1e-6,
            width_s: 1e-3,
            period_s: 1e-3,
        };
        settings.sources.push(source);
        assert!(validate_circuit_simulation(&settings)
            .unwrap_err()
            .contains("period"));
    }
}
