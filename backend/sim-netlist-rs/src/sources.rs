//! Stimulus and analysis cards.
use crate::values::spice_number as n;
use core_rs::{SimAnalysis, SourceWaveform};

pub fn waveform(waveform: &SourceWaveform) -> String {
    match waveform {
        SourceWaveform::Dc { value } => format!("DC {}", n(*value)),
        SourceWaveform::Pulse {
            initial,
            pulsed,
            delay_s,
            rise_s,
            fall_s,
            width_s,
            period_s,
        } => format!(
            "PULSE({} {} {} {} {} {} {})",
            n(*initial),
            n(*pulsed),
            n(*delay_s),
            n(*rise_s),
            n(*fall_s),
            n(*width_s),
            n(*period_s)
        ),
        SourceWaveform::Sine {
            offset,
            amplitude,
            frequency_hz,
            delay_s,
        } => format!(
            "SIN({} {} {} {})",
            n(*offset),
            n(*amplitude),
            n(*frequency_hz),
            n(*delay_s)
        ),
        SourceWaveform::Pwl { points } => {
            let body: Vec<String> = points
                .iter()
                .map(|[time, value]| format!("{} {}", n(*time), n(*value)))
                .collect();
            format!("PWL({})", body.join(" "))
        }
    }
}

/// `source_name` resolves a DC sweep's source id to its SPICE instance name.
pub fn analysis_card(analysis: &SimAnalysis, source_name: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    Ok(match analysis {
        SimAnalysis::OperatingPoint => ".op".into(),
        SimAnalysis::Transient {
            step_s,
            stop_s,
            start_s,
        } => {
            if *start_s > 0.0 {
                format!(".tran {} {} {}", n(*step_s), n(*stop_s), n(*start_s))
            } else {
                format!(".tran {} {}", n(*step_s), n(*stop_s))
            }
        }
        SimAnalysis::DcSweep {
            source_id,
            start,
            stop,
            step,
        } => {
            let name = source_name(source_id)
                .ok_or_else(|| format!("DC sweep source {source_id} is not defined"))?;
            format!(".dc {name} {} {} {}", n(*start), n(*stop), n(*step))
        }
        SimAnalysis::Ac {
            points_per_decade,
            start_hz,
            stop_hz,
        } => format!(".ac dec {points_per_decade} {} {}", n(*start_hz), n(*stop_hz)),
    })
}
