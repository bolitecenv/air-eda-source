//! AIR-eda's circuit simulator: the SPICE subset that `sim-netlist-rs`
//! writes, solved by modified nodal analysis with SPICE's device equations
//! and numerical controls. Results use the vector names of ngspice's shared
//! library (`n_a`, `v_v1#branch`, `@q_q1[ic]`, `time`, `frequency`,
//! `v-sweep`), so the schematic summary reads them unchanged.
//!
//! Pure Rust with no system dependencies; `wasm` exports the engine to the
//! browser and to the MCP server.
use serde::Serialize;

mod devices;
mod engine;
mod models;
mod parse;
mod solve;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use parse::number;

/// Names the engine in results.
pub const ENGINE: &str = "AIR-eda circuit simulator 1";
/// Hash of the sources, embedded at build time.
pub const BUILD: &str = env!("CIRCUIT_SIM_BUILD");

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Complex {
    pub real: f64,
    pub img: f64,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(untagged)]
pub enum Values {
    Real(Vec<f64>),
    Complex(Vec<Complex>),
}

impl Values {
    fn complex(v: Vec<solve::C64>) -> Self {
        Values::Complex(
            v.into_iter()
                .map(|c| Complex {
                    real: c.re,
                    img: c.im,
                })
                .collect(),
        )
    }
    pub fn len(&self) -> usize {
        match self {
            Values::Real(v) => v.len(),
            Values::Complex(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Vector {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub values: Values,
}

impl Vector {
    fn real(name: String, kind: &'static str, values: Vec<f64>) -> Self {
        Self {
            name,
            kind,
            values: Values::Real(values),
        }
    }
}

/// A run's vectors, in the shape of eecircuit-engine's result.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Raw {
    pub header: String,
    pub num_variables: usize,
    pub variable_names: Vec<String>,
    pub num_points: usize,
    pub data_type: &'static str,
    pub data: Vec<Vector>,
}

impl Raw {
    fn new(plot: &str, complex: bool, data: Vec<Vector>) -> Self {
        Self {
            header: format!("{ENGINE}: {plot}"),
            num_variables: data.len(),
            variable_names: data.iter().map(|v| v.name.clone()).collect(),
            num_points: data.first().map_or(0, |v| v.values.len()),
            data_type: if complex { "complex" } else { "real" },
            data,
        }
    }
}

/// Simulate a netlist.
pub fn simulate(netlist: &str) -> Result<Raw, String> {
    let parsed = parse::parse(netlist)?;
    engine::run(&parsed)
}

