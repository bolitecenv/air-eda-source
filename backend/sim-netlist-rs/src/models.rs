//! SPICE device models.
//!
//! Built-in models are deliberately *generic*: round-number textbook
//! parameters, not any manufacturer's device. Every use of one is reported as a
//! warning. Vendor models are loaded from `data/spice-models/index.json` and
//! carry their source; this crate does not ship vendor parameters from memory.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Diode,
    Npn,
    Pnp,
    Nmos,
    Pmos,
}

impl ModelKind {
    pub fn spice_type(self) -> &'static str {
        match self {
            ModelKind::Diode => "D",
            ModelKind::Npn => "NPN",
            ModelKind::Pnp => "PNP",
            ModelKind::Nmos => "NMOS",
            ModelKind::Pmos => "PMOS",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpiceModel {
    /// Library id, also the `.model` name after sanitising.
    pub id: String,
    pub kind: ModelKind,
    /// Part numbers this model stands for (`MMBT3904`, `2N3904`). Matched by
    /// normalised prefix, longest alias first.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Text inside `TYPE( … )`, e.g. `Is=1e-14 Bf=100`.
    pub parameters: String,
    #[serde(default)]
    pub generic: bool,
    /// Where the parameters came from (URL, document, revision).
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

impl SpiceModel {
    pub fn spice_name(&self) -> String {
        crate::sanitize(&self.id).to_ascii_uppercase()
    }

    pub fn model_line(&self) -> String {
        format!(
            ".model {} {}({})",
            self.spice_name(),
            self.kind.spice_type(),
            self.parameters
        )
    }
}

/// Parameters are `name=value` tokens only: no newline, no dot command, no
/// parentheses that could close the model early.
fn validate_parameters(id: &str, parameters: &str) -> Result<(), String> {
    for token in parameters.split_whitespace() {
        let Some((name, value)) = token.split_once('=') else {
            return Err(format!("model {id}: parameter \"{token}\" is not name=value"));
        };
        let name_ok = !name.is_empty()
            && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let value_ok = !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'));
        if !name_ok || !value_ok {
            return Err(format!("model {id}: parameter \"{token}\" is not allowed"));
        }
    }
    Ok(())
}

fn normalise_part(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct ModelLibrary {
    models: Vec<SpiceModel>,
}

#[derive(Debug, Deserialize)]
struct ModelIndex {
    #[serde(default)]
    models: Vec<SpiceModel>,
}

pub const GENERIC_DIODE: &str = "air_generic_diode";
pub const GENERIC_SCHOTTKY: &str = "air_generic_schottky";
pub const GENERIC_LED: &str = "air_generic_led";
pub const GENERIC_NPN: &str = "air_generic_npn";
pub const GENERIC_PNP: &str = "air_generic_pnp";
pub const GENERIC_NMOS: &str = "air_generic_nmos";
pub const GENERIC_PMOS: &str = "air_generic_pmos";

fn generic(id: &str, kind: ModelKind, parameters: &str, description: &str) -> SpiceModel {
    SpiceModel {
        id: id.into(),
        kind,
        aliases: Vec::new(),
        parameters: parameters.into(),
        generic: true,
        source: None,
        description: Some(description.into()),
    }
}

impl ModelLibrary {
    pub fn builtin() -> Self {
        Self {
            models: vec![
                generic(
                    GENERIC_DIODE,
                    ModelKind::Diode,
                    "Is=1e-14 N=1 Rs=0.1 Cjo=2e-12",
                    "Generic small-signal silicon diode (~0.65 V at 1 mA)",
                ),
                generic(
                    GENERIC_SCHOTTKY,
                    ModelKind::Diode,
                    "Is=5e-7 N=1.05 Rs=0.1 Cjo=50e-12",
                    "Generic Schottky diode (~0.3 V at 10 mA)",
                ),
                generic(
                    GENERIC_LED,
                    ModelKind::Diode,
                    "Is=1e-19 N=1.8 Rs=2",
                    "Generic red LED (~1.85 V at 10 mA)",
                ),
                generic(
                    GENERIC_NPN,
                    ModelKind::Npn,
                    "Is=1e-14 Bf=100 Vaf=100 Cje=5e-12 Cjc=3e-12 Tf=0.3e-9",
                    "Generic small-signal NPN (beta 100)",
                ),
                generic(
                    GENERIC_PNP,
                    ModelKind::Pnp,
                    "Is=1e-14 Bf=100 Vaf=100 Cje=5e-12 Cjc=3e-12 Tf=0.3e-9",
                    "Generic small-signal PNP (beta 100)",
                ),
                generic(
                    GENERIC_NMOS,
                    ModelKind::Nmos,
                    "Level=1 Vto=2 Kp=0.1 Lambda=0.01",
                    "Generic enhancement N-channel MOSFET (Vth 2 V)",
                ),
                generic(
                    GENERIC_PMOS,
                    ModelKind::Pmos,
                    "Level=1 Vto=-2 Kp=0.1 Lambda=0.01",
                    "Generic enhancement P-channel MOSFET (Vth -2 V)",
                ),
            ],
        }
    }

    /// Built-ins plus the models of a `data/spice-models/index.json` document.
    /// A malformed or duplicate model rejects the whole document.
    pub fn with_index_json(json: &str) -> Result<Self, String> {
        let index: ModelIndex = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut library = Self::builtin();
        for model in index.models {
            library.add(model)?;
        }
        Ok(library)
    }

    pub fn add(&mut self, model: SpiceModel) -> Result<(), String> {
        validate_parameters(&model.id, &model.parameters)?;
        if model.id.trim().is_empty() {
            return Err("model id must not be empty".into());
        }
        let name = model.spice_name();
        if self.models.iter().any(|existing| existing.spice_name() == name) {
            return Err(format!("duplicate model {}", model.id));
        }
        self.models.push(model);
        Ok(())
    }

    pub fn models(&self) -> &[SpiceModel] {
        &self.models
    }

    pub fn get(&self, id: &str) -> Option<&SpiceModel> {
        self.models.iter().find(|model| model.id == id)
    }

    /// Longest alias that prefixes the normalised part number (`MMBT3904LT1G`
    /// matches `MMBT3904`). Generic models have no aliases and never match.
    pub fn find_by_part(&self, part: &str) -> Option<&SpiceModel> {
        let part = normalise_part(part);
        if part.is_empty() {
            return None;
        }
        self.models
            .iter()
            .flat_map(|model| model.aliases.iter().map(move |alias| (model, normalise_part(alias))))
            .filter(|(_, alias)| !alias.is_empty() && part.starts_with(alias.as_str()))
            .max_by_key(|(_, alias)| alias.len())
            .map(|(model, _)| model)
    }
}

