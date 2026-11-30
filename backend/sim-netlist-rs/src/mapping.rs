//! Component → SPICE element classification.
//!
//! Terminal roles come from symbol *pin names* (B/C/E, D/G/S, A/K), never from
//! pin numbers: SOT-23 numbering differs between vendors. Polarity comes from
//! the chosen model, the part number, or the symbol name, in that order. A
//! part whose behaviour cannot be determined is excluded or flagged; it is
//! never guessed into the circuit.
use crate::models::{
    ModelKind, ModelLibrary, SpiceModel, GENERIC_DIODE, GENERIC_LED, GENERIC_NMOS, GENERIC_NPN,
    GENERIC_PMOS, GENERIC_PNP, GENERIC_SCHOTTKY,
};
use crate::types::{ElementKind, Severity, SimComponent, SimPin};
use crate::values::{parse_value, Quantity};
use core_rs::ComponentSimSettings;
use std::collections::BTreeMap;

/// Resistance used for parts that are electrically a short at DC.
pub const SHORT_OHMS: f64 = 1e-3;

#[derive(Debug, Clone)]
pub struct Classified {
    pub kind: ElementKind,
    /// Schematic nets in SPICE terminal order.
    pub nets: Vec<String>,
    pub value: Option<f64>,
    pub model: Option<SpiceModel>,
    pub notes: Vec<Note>,
}

#[derive(Debug, Clone)]
pub struct Note {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum Outcome {
    /// Schematic-only symbol (power port); nothing to report.
    Silent,
    Element(Classified),
    Excluded(Note),
}

fn note(severity: Severity, code: &'static str, message: impl Into<String>) -> Note {
    Note {
        severity,
        code,
        message: message.into(),
    }
}

fn lower(text: Option<&str>) -> String {
    text.unwrap_or_default().to_ascii_lowercase()
}

fn pin_order(a: &SimPin, b: &SimPin) -> std::cmp::Ordering {
    match (a.number.parse::<u64>(), b.number.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.number.cmp(&b.number),
    }
}

/// Group pins by role and require every pin of a role to share one net
/// (power MOSFETs repeat S and D across several pins).
fn role_nets(
    component: &SimComponent,
    roles: &[(&'static str, &[&str])],
    optional: &[(&'static str, &[&str])],
) -> Result<BTreeMap<&'static str, String>, Note> {
    let mut assigned: BTreeMap<&str, Vec<&SimPin>> = BTreeMap::new();
    for pin in &component.pins {
        let name = pin.name.as_deref().unwrap_or_default().trim().to_ascii_lowercase();
        let role = roles
            .iter()
            .chain(optional)
            .find(|(_, aliases)| aliases.iter().any(|alias| *alias == name))
            .map(|(role, _)| *role);
        match role {
            Some(role) => assigned.entry(role).or_default().push(pin),
            None if pin.net.is_none() => {}
            None => {
                return Err(note(
                    Severity::Warning,
                    "SIM_PIN_ROLES_UNKNOWN",
                    format!(
                        "pin {} ({}) has no recognised terminal role; part left open",
                        pin.number,
                        pin.name.as_deref().unwrap_or("unnamed")
                    ),
                ))
            }
        }
    }
    let mut nets = BTreeMap::new();
    for (role, _) in roles.iter().chain(optional) {
        let Some(pins) = assigned.get(role) else {
            if roles.iter().any(|(required, _)| required == role) {
                return Err(note(
                    Severity::Warning,
                    "SIM_PIN_ROLES_UNKNOWN",
                    format!("no pin named {role}; part left open"),
                ));
            }
            continue;
        };
        let mut connected = pins.iter().filter_map(|pin| pin.net.as_deref());
        let Some(first) = connected.next() else {
            return Err(note(
                Severity::Warning,
                "SIM_PIN_UNCONNECTED",
                format!("terminal {role} is unconnected; part left open"),
            ));
        };
        if connected.any(|net| net != first) {
            return Err(note(
                Severity::Warning,
                "SIM_PIN_ROLE_SPLIT",
                format!("pins of terminal {role} sit on different nets; part left open"),
            ));
        }
        nets.insert(*role, first.to_string());
    }
    Ok(nets)
}

fn two_terminal_nets(component: &SimComponent) -> Result<Vec<String>, Note> {
    if component.pins.len() != 2 {
        return Err(note(
            Severity::Warning,
            "SIM_UNSUPPORTED_PIN_COUNT",
            format!(
                "expected 2 pins, found {}; part left open",
                component.pins.len()
            ),
        ));
    }
    let mut pins: Vec<&SimPin> = component.pins.iter().collect();
    pins.sort_by(|a, b| pin_order(a, b));
    let nets: Vec<String> = pins.iter().filter_map(|pin| pin.net.clone()).collect();
    if nets.len() != 2 {
        return Err(note(
            Severity::Warning,
            "SIM_PIN_UNCONNECTED",
            "a terminal is unconnected; part left open (it carries no current)",
        ));
    }
    Ok(nets)
}

fn shorted(nets: &[String]) -> bool {
    nets.windows(2).all(|pair| pair[0] == pair[1])
}

fn resolve_model<'a>(
    component: &SimComponent,
    settings: Option<&ComponentSimSettings>,
    library: &'a ModelLibrary,
    allowed: &[ModelKind],
    fallback: Option<&str>,
) -> Result<(&'a SpiceModel, Option<Note>), Note> {
    if let Some(id) = settings.and_then(|s| s.model.as_deref()) {
        let model = library.get(id).ok_or_else(|| {
            note(
                Severity::Error,
                "SIM_MODEL_NOT_FOUND",
                format!("model {id} is not in the SPICE model library"),
            )
        })?;
        if !allowed.contains(&model.kind) {
            return Err(note(
                Severity::Error,
                "SIM_MODEL_KIND_MISMATCH",
                format!(
                    "model {id} is a {} model, which does not fit this symbol",
                    model.kind.spice_type()
                ),
            ));
        }
        return Ok((model, generic_note(model)));
    }
    let by_part = [component.mpn.as_deref(), Some(component.value.as_str())]
        .into_iter()
        .flatten()
        .find_map(|part| library.find_by_part(part))
        .filter(|model| allowed.contains(&model.kind));
    if let Some(model) = by_part {
        return Ok((model, generic_note(model)));
    }
    match fallback.and_then(|id| library.get(id)) {
        Some(model) => Ok((model, generic_note(model))),
        None => Err(note(
            Severity::Error,
            "SIM_MODEL_REQUIRED",
            "no SPICE model matches this part and its type cannot be inferred; choose a model or exclude it",
        )),
    }
}

fn generic_note(model: &SpiceModel) -> Option<Note> {
    model.generic.then(|| {
        note(
            Severity::Warning,
            "SIM_GENERIC_MODEL",
            format!(
                "uses generic model {} ({}), not the real part's characteristics",
                model.id,
                model.description.as_deref().unwrap_or("textbook parameters")
            ),
        )
    })
}

fn passive(
    component: &SimComponent,
    settings: Option<&ComponentSimSettings>,
    kind: ElementKind,
    quantity: Quantity,
) -> Outcome {
    let nets = match two_terminal_nets(component) {
        Ok(nets) => nets,
        Err(note) => return Outcome::Excluded(note),
    };
    let text = settings
        .and_then(|s| s.value.as_deref())
        .unwrap_or(component.value.as_str());
    let value = match parse_value(text, quantity) {
        Ok(value) => value,
        Err(message) => {
            return Outcome::Excluded(note(
                Severity::Error,
                "SIM_VALUE_INVALID",
                format!("{message}; set a simulation value or exclude the part"),
            ))
        }
    };
    let mut notes = Vec::new();
    let (kind, value) = if kind == ElementKind::Resistor && value <= 0.0 {
        notes.push(note(
            Severity::Info,
            "SIM_ZERO_OHM",
            format!("0 Ω part simulated as {SHORT_OHMS} Ω"),
        ));
        (kind, SHORT_OHMS)
    } else if value <= 0.0 {
        return Outcome::Excluded(note(
            Severity::Error,
            "SIM_VALUE_INVALID",
            format!("value \"{}\" must be greater than zero", text.trim()),
        ));
    } else {
        (kind, value)
    };
    if shorted(&nets) {
        return Outcome::Excluded(note(
            Severity::Info,
            "SIM_SELF_SHORTED",
            "both terminals sit on the same net; omitted",
        ));
    }
    Outcome::Element(Classified {
        kind,
        nets,
        value: Some(value),
        model: None,
        notes,
    })
}

fn short(component: &SimComponent, code: &'static str, what: &str) -> Outcome {
    match two_terminal_nets(component) {
        Ok(nets) if shorted(&nets) => Outcome::Silent,
        Ok(nets) => Outcome::Element(Classified {
            kind: ElementKind::Resistor,
            nets,
            value: Some(SHORT_OHMS),
            model: None,
            notes: vec![note(
                Severity::Warning,
                code,
                format!("{what} simulated as a {SHORT_OHMS} Ω short"),
            )],
        }),
        Err(note) => Outcome::Excluded(note),
    }
}

fn diode(
    component: &SimComponent,
    settings: Option<&ComponentSimSettings>,
    library: &ModelLibrary,
) -> Outcome {
    let symbol = lower(component.symbol_name.as_deref());
    let category = lower(component.category.as_deref());
    let nets = match role_nets(
        component,
        &[("a", &["a", "anode"]), ("k", &["k", "cathode"])],
        &[],
    ) {
        Ok(nets) => nets,
        Err(note) => return Outcome::Excluded(note),
    };
    let fallback = if category == "led" || symbol.contains("led") {
        Some(GENERIC_LED)
    } else if symbol.contains("zener") || symbol.contains("tvs") || symbol.contains("bidir") {
        // A generic diode has no breakdown; it would hide exactly what a
        // Zener/TVS is placed for.
        None
    } else if symbol.contains("schottky") {
        Some(GENERIC_SCHOTTKY)
    } else {
        Some(GENERIC_DIODE)
    };
    let (model, generic) =
        match resolve_model(component, settings, library, &[ModelKind::Diode], fallback) {
            Ok(found) => found,
            Err(note) => return Outcome::Excluded(note),
        };
    let nets = vec![nets["a"].clone(), nets["k"].clone()];
    if shorted(&nets) {
        return Outcome::Excluded(note(
            Severity::Info,
            "SIM_SELF_SHORTED",
            "anode and cathode sit on the same net; omitted",
        ));
    }
    Outcome::Element(Classified {
        kind: ElementKind::Diode,
        nets,
        value: None,
        model: Some(model.clone()),
        notes: generic.into_iter().collect(),
    })
}

/// The polarity a text names, if it names exactly one. "NPN/PNP pair" or
/// "N- and P-channel" names two and decides nothing.
fn polarity_of(text: &str) -> Option<ModelKind> {
    let text = text.to_ascii_lowercase();
    let found: Vec<ModelKind> = [
        (ModelKind::Npn, &["npn"][..]),
        (ModelKind::Pnp, &["pnp"][..]),
        (ModelKind::Nmos, &["nmos", "nfet", "n-ch", "n-channel", "n channel"][..]),
        (ModelKind::Pmos, &["pmos", "pfet", "p-ch", "p-channel", "p channel"][..]),
    ]
    .into_iter()
    .filter(|(_, words)| words.iter().any(|word| text.contains(word)))
    .map(|(kind, _)| kind)
    .collect();
    (found.len() == 1).then(|| found[0])
}

/// First text, in priority order, that names a single polarity.
fn polarity_from_text(texts: &[&str]) -> Option<ModelKind> {
    texts.iter().find_map(|text| polarity_of(text))
}

fn transistor(
    component: &SimComponent,
    settings: Option<&ComponentSimSettings>,
    library: &ModelLibrary,
) -> Outcome {
    let names: Vec<String> = component
        .pins
        .iter()
        .map(|pin| lower(pin.name.as_deref()))
        .collect();
    let has = |role: &str| names.iter().any(|name| name == role);
    let polarity = polarity_from_text(&[
        component.symbol_name.as_deref().unwrap_or_default(),
        component.value.as_str(),
        component.description.as_deref().unwrap_or_default(),
    ]);
    if has("b") && has("c") && has("e") {
        let nets = match role_nets(
            component,
            &[("c", &["c"]), ("b", &["b"]), ("e", &["e"])],
            &[],
        ) {
            Ok(nets) => nets,
            Err(note) => return Outcome::Excluded(note),
        };
        let fallback = match polarity {
            Some(ModelKind::Npn) => Some(GENERIC_NPN),
            Some(ModelKind::Pnp) => Some(GENERIC_PNP),
            _ => None,
        };
        let (model, generic) = match resolve_model(
            component,
            settings,
            library,
            &[ModelKind::Npn, ModelKind::Pnp],
            fallback,
        ) {
            Ok(found) => found,
            Err(note) => return Outcome::Excluded(note),
        };
        return Outcome::Element(Classified {
            kind: ElementKind::Bjt,
            nets: vec![nets["c"].clone(), nets["b"].clone(), nets["e"].clone()],
            value: None,
            model: Some(model.clone()),
            notes: generic.into_iter().collect(),
        });
    }
    if has("d") && has("g") && has("s") {
        let nets = match role_nets(
            component,
            &[("d", &["d"]), ("g", &["g"]), ("s", &["s"])],
            &[("bulk", &["b", "bulk", "sub"])],
        ) {
            Ok(nets) => nets,
            Err(note) => return Outcome::Excluded(note),
        };
        let fallback = match polarity {
            Some(ModelKind::Nmos) => Some(GENERIC_NMOS),
            Some(ModelKind::Pmos) => Some(GENERIC_PMOS),
            _ => None,
        };
        let (model, generic) = match resolve_model(
            component,
            settings,
            library,
            &[ModelKind::Nmos, ModelKind::Pmos],
            fallback,
        ) {
            Ok(found) => found,
            Err(note) => return Outcome::Excluded(note),
        };
        let bulk = nets.get("bulk").unwrap_or(&nets["s"]).clone();
        let mut notes: Vec<Note> = generic.into_iter().collect();
        notes.push(note(
            Severity::Info,
            "SIM_MOSFET_NO_BODY_DIODE",
            "level-1 MOSFET model has no separate body diode or gate charge",
        ));
        return Outcome::Element(Classified {
            kind: ElementKind::Mosfet,
            nets: vec![nets["d"].clone(), nets["g"].clone(), nets["s"].clone(), bulk],
            value: None,
            model: Some(model.clone()),
            notes,
        });
    }
    Outcome::Excluded(note(
        Severity::Warning,
        "SIM_PIN_ROLES_UNKNOWN",
        "transistor pins are not named B/C/E or D/G/S; part left open",
    ))
}

/// Classify one component occurrence.
pub fn classify(
    component: &SimComponent,
    settings: Option<&ComponentSimSettings>,
    library: &ModelLibrary,
) -> Outcome {
    if component.refdes.starts_with('#')
        || component.refdes.rsplit('/').next().is_some_and(|r| r.starts_with('#'))
    {
        return Outcome::Silent;
    }
    if settings.is_some_and(|s| s.exclude) {
        return Outcome::Excluded(note(
            Severity::Info,
            "SIM_EXCLUDED_BY_USER",
            "excluded from simulation; its pins are open",
        ));
    }
    let category = lower(component.category.as_deref());
    let prefix = component
        .designator_prefix
        .as_deref()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let symbol = lower(component.symbol_name.as_deref());

    if prefix == "FB" || symbol.contains("ferrite") {
        return short(component, "SIM_FERRITE_AS_SHORT", "ferrite bead");
    }
    if category == "fuse" || prefix == "F" {
        return short(component, "SIM_FUSE_AS_SHORT", "fuse");
    }
    match (category.as_str(), prefix.as_str()) {
        ("resistor", _) | (_, "R") => {
            passive(component, settings, ElementKind::Resistor, Quantity::Resistance)
        }
        ("capacitor", _) | (_, "C") => {
            passive(component, settings, ElementKind::Capacitor, Quantity::Capacitance)
        }
        ("inductor", _) | (_, "L") => {
            passive(component, settings, ElementKind::Inductor, Quantity::Inductance)
        }
        ("diode" | "led", _) | (_, "D" | "LED") => diode(component, settings, library),
        ("transistor", _) | (_, "Q") => transistor(component, settings, library),
        ("connector", _) | (_, "J" | "P" | "CN" | "TP") => Outcome::Excluded(note(
            Severity::Info,
            "SIM_CONNECTOR_OPEN",
            "connector/test point left open; drive its nets with a simulation source",
        )),
        _ => Outcome::Excluded(note(
            Severity::Warning,
            "SIM_NO_MODEL_EXCLUDED",
            format!(
                "{} part has no simulation model yet; its pins are open",
                if category.is_empty() { "this" } else { category.as_str() }
            ),
        )),
    }
}
