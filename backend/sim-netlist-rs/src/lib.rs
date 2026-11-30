//! Schematic → SPICE netlist for AIR-eda circuit simulation.
//!
//! Pure translation: a flattened circuit plus saved simulation settings in, a
//! netlist with a node/element map and diagnostics out. The netlist is the
//! SPICE subset circuit-sim-rs reads (and ngspice accepts). Nothing here runs
//! a simulator.
pub mod mapping;
pub mod models;
pub mod sources;
pub mod topology;
pub mod types;
pub mod values;

use core_rs::{CircuitSimulationSettings, SimSourceKind};
use mapping::{classify, Outcome};
pub use models::{ModelKind, ModelLibrary, SpiceModel};
use std::collections::{BTreeMap, BTreeSet};
pub use types::*;
use values::spice_number;

/// SPICE-safe identifier: ASCII alphanumerics and `_` only.
pub fn sanitize(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if cleaned.is_empty() {
        "X".into()
    } else {
        cleaned
    }
}

fn letter(kind: ElementKind) -> char {
    match kind {
        ElementKind::Resistor => 'R',
        ElementKind::Capacitor => 'C',
        ElementKind::Inductor => 'L',
        ElementKind::Diode => 'D',
        ElementKind::Bjt => 'Q',
        ElementKind::Mosfet => 'M',
        ElementKind::VoltageSource => 'V',
        ElementKind::CurrentSource => 'I',
    }
}

#[derive(Default)]
struct Names {
    used: BTreeSet<String>,
}

impl Names {
    fn claim(&mut self, base: String) -> String {
        let mut candidate = base.clone();
        let mut suffix = 2;
        // SPICE names are case-insensitive.
        while !self.used.insert(candidate.to_ascii_lowercase()) {
            candidate = format!("{base}_{suffix}");
            suffix += 1;
        }
        candidate
    }
}

struct Pending {
    element: SimElement,
    line_tail: String,
}

fn diagnostic(
    severity: Severity,
    code: &str,
    message: impl Into<String>,
    component: Option<&SimComponent>,
    net: Option<&str>,
) -> SimDiagnostic {
    SimDiagnostic {
        severity,
        code: code.into(),
        message: message.into(),
        component_path: component.map(|c| c.path.clone()),
        refdes: component.map(|c| c.refdes.clone()),
        net: net.map(str::to_string),
    }
}

pub fn build_netlist(
    circuit: &SimCircuit,
    settings: &CircuitSimulationSettings,
    library: &ModelLibrary,
) -> NetlistResult {
    let mut diagnostics = Vec::new();
    let mut names = Names::default();
    let mut pending: Vec<Pending> = Vec::new();
    let mut models: BTreeMap<String, String> = BTreeMap::new();
    let ground = settings.ground_net.as_str();

    if let Err(message) = core_rs::validate_circuit_simulation(settings) {
        diagnostics.push(diagnostic(Severity::Error, "SIM_SETTINGS_INVALID", message, None, None));
    }

    let schematic_nets: BTreeSet<&str> = circuit
        .components
        .iter()
        .flat_map(|c| c.pins.iter().filter_map(|pin| pin.net.as_deref()))
        .collect();

    let mut components: Vec<&SimComponent> = circuit.components.iter().collect();
    components.sort_by(|a, b| a.refdes.cmp(&b.refdes).then(a.path.cmp(&b.path)));
    for component in components {
        match classify(component, settings.components.get(&component.path), library) {
            Outcome::Silent => {}
            Outcome::Excluded(note) => diagnostics.push(diagnostic(
                note.severity,
                note.code,
                note.message,
                Some(component),
                None,
            )),
            Outcome::Element(classified) => {
                for note in classified.notes {
                    diagnostics.push(diagnostic(
                        note.severity,
                        note.code,
                        note.message,
                        Some(component),
                        None,
                    ));
                }
                let name = names.claim(format!(
                    "{}_{}",
                    letter(classified.kind),
                    sanitize(&component.refdes)
                ));
                let line_tail = match (&classified.model, classified.value) {
                    (Some(model), _) => {
                        models.insert(model.spice_name(), model.model_line());
                        model.spice_name()
                    }
                    (None, Some(value)) => spice_number(value),
                    (None, None) => unreachable!("passives carry a value, devices a model"),
                };
                pending.push(Pending {
                    element: SimElement {
                        name,
                        kind: classified.kind,
                        component_path: Some(component.path.clone()),
                        refdes: Some(component.refdes.clone()),
                        source_id: None,
                        nets: classified.nets,
                        model: classified.model.map(|model| model.id),
                        value: classified.value,
                    },
                    line_tail,
                });
            }
        }
    }

    let mut source_names = BTreeMap::new();
    for source in &settings.sources {
        let negative = source.negative_net.as_deref().unwrap_or(ground);
        let missing: Vec<&str> = [source.positive_net.as_str(), negative]
            .into_iter()
            .filter(|net| !schematic_nets.contains(net))
            .collect();
        if !missing.is_empty() {
            diagnostics.push(diagnostic(
                Severity::Error,
                "SIM_SOURCE_NET_UNKNOWN",
                format!(
                    "source {} refers to net {} that no schematic pin uses",
                    source.name,
                    missing.join(", ")
                ),
                None,
                missing.first().copied(),
            ));
            continue;
        }
        let kind = match source.kind {
            SimSourceKind::Voltage => ElementKind::VoltageSource,
            SimSourceKind::Current => ElementKind::CurrentSource,
        };
        let name = names.claim(format!("{}_{}", letter(kind), sanitize(&source.name)));
        source_names.insert(source.id.clone(), name.clone());
        let mut tail = sources::waveform(&source.waveform);
        if let Some(magnitude) = source.ac_magnitude {
            tail.push_str(&format!(" AC {}", spice_number(magnitude)));
        }
        // SPICE current flows from n+ through the source to n-; a current
        // source "into positive_net" is therefore written negative-first.
        let nets = match kind {
            ElementKind::CurrentSource => vec![negative.to_string(), source.positive_net.clone()],
            _ => vec![source.positive_net.clone(), negative.to_string()],
        };
        pending.push(Pending {
            element: SimElement {
                name,
                kind,
                component_path: None,
                refdes: None,
                source_id: Some(source.id.clone()),
                nets,
                model: None,
                value: None,
            },
            line_tail: tail,
        });
    }

    if settings.sources.is_empty() {
        diagnostics.push(diagnostic(
            Severity::Warning,
            "SIM_NO_SOURCES",
            "no stimulus is defined, so every node will sit at 0 V; add a source to a net",
            None,
            None,
        ));
    }

    let elements: Vec<SimElement> = pending.iter().map(|p| p.element.clone()).collect();
    if elements.is_empty() {
        diagnostics.push(diagnostic(
            Severity::Error,
            "SIM_EMPTY",
            "no component can be simulated",
            None,
            None,
        ));
    } else if !elements.iter().any(|e| e.nets.iter().any(|net| net == ground)) {
        diagnostics.push(diagnostic(
            Severity::Error,
            "SIM_NO_GROUND",
            format!("ground net {ground} is not connected to any simulated component"),
            None,
            Some(ground),
        ));
    } else {
        let report = topology::check(&elements, ground);
        for net in &report.floating {
            diagnostics.push(diagnostic(
                Severity::Error,
                "SIM_FLOATING_NODE",
                format!("net {net} has no DC path to {ground} (add a bias/bleed resistor or a source)"),
                None,
                Some(net),
            ));
        }
        for name in &report.voltage_loops {
            diagnostics.push(diagnostic(
                Severity::Error,
                "SIM_VOLTAGE_LOOP",
                format!("{name} closes a loop of voltage sources and inductors"),
                None,
                None,
            ));
        }
    }

    let used_nets: BTreeSet<&str> = elements
        .iter()
        .flat_map(|e| e.nets.iter().map(String::as_str))
        .collect();
    let mut node_names = Names::default();
    node_names.claim("0".into());
    let mut nodes = vec![NodeMapping {
        node: "0".into(),
        net: ground.to_string(),
    }];
    let mut node_of: BTreeMap<&str, String> = BTreeMap::from([(ground, "0".to_string())]);
    for net in used_nets.iter().filter(|net| **net != ground) {
        let node = node_names.claim(format!("N_{}", sanitize(net)));
        node_of.insert(net, node.clone());
        nodes.push(NodeMapping {
            node,
            net: net.to_string(),
        });
    }

    let analysis = match sources::analysis_card(&settings.analysis, |id| source_names.get(id).cloned()) {
        Ok(card) => card,
        Err(message) => {
            diagnostics.push(diagnostic(Severity::Error, "SIM_ANALYSIS_INVALID", message, None, None));
            String::new()
        }
    };

    let mut text = String::from("* AIR-eda circuit simulation\n");
    text.push_str(&format!("* ground net {ground} = node 0\n"));
    for line in models.values() {
        text.push_str(line);
        text.push('\n');
    }
    for Pending { element, line_tail } in &pending {
        let origin = element
            .refdes
            .as_deref()
            .map(|refdes| format!("{refdes} {}", element.component_path.as_deref().unwrap_or_default()))
            .or_else(|| element.source_id.as_deref().map(|id| format!("source {id}")))
            .unwrap_or_default();
        text.push_str(&format!("* {origin}\n"));
        let terminals: Vec<&str> = element.nets.iter().map(|net| node_of[net.as_str()].as_str()).collect();
        text.push_str(&format!("{} {} {}\n", element.name, terminals.join(" "), line_tail));
    }
    if !analysis.is_empty() {
        text.push_str(&analysis);
        text.push('\n');
    }
    text.push_str(".end\n");

    diagnostics.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.refdes.cmp(&b.refdes))
            .then_with(|| a.code.cmp(&b.code))
    });
    NetlistResult {
        ok: !diagnostics.iter().any(|d| d.severity == Severity::Error),
        netlist: text,
        nodes,
        elements,
        models_used: models.keys().cloned().collect(),
        diagnostics,
    }
}

