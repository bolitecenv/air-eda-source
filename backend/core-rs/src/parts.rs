use serde::{Deserialize, Serialize};

/// A part as the design refers to it, independent of where it came from.
///
/// This is the only shape the domain knows: `ChangeSetOperation::ReplacePart`
/// carries one. Turning an external catalog into these is an offline job —
/// `api-rs build-library` reads KiCad's libraries and writes the component
/// files the server serves — so there is no provider adapter in the running
/// system, and no vendor payload shape reaches this layer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedPart {
    pub part_id: String,
    pub manufacturer: Option<String>,
    pub mpn: Option<String>,
    pub supplier: String,
    pub supplier_part_number: String,
    pub symbol_ref: Option<String>,
    pub footprint_ref: Option<String>,
    pub cad_source_url: Option<String>,
    pub lifecycle: Option<String>,
    pub compliance: Vec<String>,
}
