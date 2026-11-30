//! Input and output shapes. The input is already flattened: the caller resolves
//! the module hierarchy and library symbols, so this crate never reads a
//! project, a database or the filesystem.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimCircuit {
    pub components: Vec<SimComponent>,
}

/// One concrete component occurrence.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimComponent {
    /// Canonical component path; the key for per-component overrides.
    pub path: String,
    /// Occurrence reference, e.g. `R1` or `U3/R1` for a nested instance.
    pub refdes: String,
    pub value: String,
    /// Library category (`resistor`, `transistor`, `ic`, …).
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub designator_prefix: Option<String>,
    /// Library symbol name (`Q_NPN`, `LED`, …), when the symbol has one.
    #[serde(default)]
    pub symbol_name: Option<String>,
    #[serde(default)]
    pub mpn: Option<String>,
    /// Library part name and description; only used to read an explicit
    /// polarity ("NPN", "P-channel") when no model or symbol name gives one.
    #[serde(default)]
    pub description: Option<String>,
    pub pins: Vec<SimPin>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimPin {
    pub number: String,
    /// Symbol pin name (`B`, `C`, `E`, `A`, `K`, …).
    #[serde(default)]
    pub name: Option<String>,
    /// Resolved schematic net; `None` when the pin is unconnected.
    #[serde(default)]
    pub net: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The netlist must not be simulated.
    Error,
    /// Simulated, but the result departs from the schematic in a stated way.
    Warning,
    /// Expected simplification (connectors, power symbols).
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimDiagnostic {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refdes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementKind {
    Resistor,
    Capacitor,
    Inductor,
    Diode,
    Bjt,
    Mosfet,
    VoltageSource,
    CurrentSource,
}

/// One emitted SPICE element and where it came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimElement {
    /// SPICE instance name (`R_R1`, `V_VIN`); result vectors use it, lowercased.
    pub name: String,
    pub kind: ElementKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refdes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// SPICE terminal order, as schematic net names.
    pub nets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

/// SPICE node name ↔ schematic net name. Ground is node `0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeMapping {
    pub node: String,
    pub net: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetlistResult {
    /// No `Error` diagnostic. Only then may the netlist be simulated.
    pub ok: bool,
    pub netlist: String,
    pub nodes: Vec<NodeMapping>,
    pub elements: Vec<SimElement>,
    pub models_used: Vec<String>,
    pub diagnostics: Vec<SimDiagnostic>,
}
