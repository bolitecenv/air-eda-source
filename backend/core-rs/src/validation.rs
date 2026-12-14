use crate::{
    expand_components, ComponentInstancePath, NetEndpoint, PortDirection, Project, SignalType,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSeverity {
    Error,
    Warning,
    Info,
}

/// What an issue is about, so an editor can select it and pan to it. Every
/// part is optional: a netlist rule knows the component and net it fired on but
/// not where they sit, and only a checker that has resolved the sheet geometry
/// can fill in the coordinates.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IssueLocation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_name: Option<String>,
    /// "<component_id>:<pin_number>" when the issue is about one pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// Key of the drawn wire, matching the schematic editor's net line keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_line_key: Option<String>,
    /// Placed part on the board the issue is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
    /// Track on the board the issue is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    /// Via on the board the issue is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_id: Option<String>,
    /// Sheet coordinates, in the schematic editor's units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
}

impl IssueLocation {
    pub fn component(component_id: &str) -> Self {
        Self {
            component_id: Some(component_id.to_string()),
            ..Self::default()
        }
    }

    pub fn net(net_name: &str) -> Self {
        Self {
            net_name: Some(net_name.to_string()),
            ..Self::default()
        }
    }

    pub fn with_component(mut self, component_id: &str) -> Self {
        self.component_id = Some(component_id.to_string());
        self
    }

    pub fn with_net(mut self, net_name: &str) -> Self {
        self.net_name = Some(net_name.to_string());
        self
    }

    pub fn with_pin(mut self, pin: &str) -> Self {
        self.pin = Some(pin.to_string());
        self
    }

    pub fn with_net_line(mut self, net_line_key: &str) -> Self {
        self.net_line_key = Some(net_line_key.to_string());
        self
    }

    pub fn with_part(mut self, part_id: &str) -> Self {
        self.part_id = Some(part_id.to_string());
        self
    }

    pub fn with_trace(mut self, trace_id: &str) -> Self {
        self.trace_id = Some(trace_id.to_string());
        self
    }

    pub fn with_via(mut self, via_id: &str) -> Self {
        self.via_id = Some(via_id.to_string());
        self
    }

    pub fn with_point(mut self, x: f64, y: f64) -> Self {
        self.x = Some(x);
        self.y = Some(y);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub code: String,
    pub severity: ValidationSeverity,
    pub message: String,
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<IssueLocation>,
    /// Machine-readable facts behind the message, for a caller that must act
    /// on the issue without parsing its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<IssueDetail>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IssueDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<IssueCollision>,
    /// Each unmet requirement with the value it has now, kept apart from the
    /// value it needs: a message listing only `field=required` reads as if the
    /// field already held that value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<IssueRequirement>,
}

/// Two copper/placement objects that are too close, both named exactly, so a
/// repair can target the counterpart without searching for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueCollision {
    /// e.g. "track_track", "track_pad", "via_track", "via_pad", "via_via",
    /// "zone_zone", "courtyard", "track_edge".
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    pub subject: IssueObject,
    pub other: IssueObject,
    /// Edge-to-edge distance in mm; 0 or negative means touching/overlapping.
    pub actual_gap_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_gap_mm: Option<f64>,
    /// The design-rule field that set `required_gap_mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// Closest points on the subject and on the other object (canvas units).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_points: Option<[[f64; 2]; 2]>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IssueObject {
    /// "trace" | "via" | "pad" | "part" | "zone" | "board_edge".
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_name: Option<String>,
    /// Placed part owning a pad (or the part itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
    /// "<refdes>.<pin>" for a pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueRequirement {
    pub field: String,
    /// None when the field is not recorded at all.
    pub actual_value: Option<String>,
    pub required_value: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ValidationReport {
    pub issues: Vec<ValidationIssue>,
}

impl ValidationReport {
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| matches!(issue.severity, ValidationSeverity::Error))
    }
}

#[derive(Debug, Clone, Default)]
pub struct ValidationContext {
    /// component_id -> number of pins on the assigned symbol/part
    pub pin_counts: HashMap<String, usize>,
    /// component_id -> the symbol's actual pin numbers. Preferred over
    /// `pin_counts` when the caller has resolved the symbol geometry, because
    /// pin numbers are not always 1..=N ("+", "-", "A1" all occur).
    pub pin_numbers: HashMap<String, Vec<String>>,
}

pub fn run_erc(project: &Project) -> ValidationReport {
    run_erc_with_context(project, &ValidationContext::default())
}

// Legacy top-level nets only list local component pins. Follow an actual
// instance port to a child pin before deciding that a net is a singleton.
fn reaches_child_pin(
    schematic: &crate::Schematic,
    module: &crate::SchematicModule,
    net: &crate::HierarchicalNet,
    seen: &mut HashSet<(String, String)>,
) -> bool {
    net.endpoints.iter().any(|endpoint| {
        let NetEndpoint::InstancePort { instance_id, port_id, selection: crate::PortSelection::Whole } = endpoint else { return false };
        let Some(instance) = module.instances.iter().find(|i| i.id == *instance_id) else { return false };
        let Some(child) = schematic.modules.get(&instance.module_id) else { return false };
        if !child.ports.iter().any(|p| p.id == *port_id && p.width == 1)
            || !seen.insert((child.id.clone(), port_id.clone())) { return false; }
        child.nets.iter().any(|wire| {
            wire.endpoints.iter().any(|e| matches!(e, NetEndpoint::ModulePort {
                port_id: id, selection: crate::PortSelection::Whole
            } if id == port_id)) && (wire.endpoints.iter().any(|e| matches!(e,
                NetEndpoint::ComponentPin { component_id, pin } if !pin.trim().is_empty()
                    && child.components.iter().any(|c| c.id == *component_id)))
                || reaches_child_pin(schematic, child, wire, seen))
        })
    })
}

pub fn run_erc_with_context(project: &Project, context: &ValidationContext) -> ValidationReport {
    let mut issues = run_hierarchy_validation(&project.schematic).issues;

    let mut seen_refdes: HashSet<&str> = HashSet::new();
    let mut reported_refdes: HashSet<&str> = HashSet::new();
    for component in &project.schematic.components {
        let refdes = component.refdes.as_str();
        if !seen_refdes.insert(refdes) && reported_refdes.insert(refdes) {
            issues.push(ValidationIssue {
                detail: None,
                code: "ERC_DUPLICATE_REFDES".to_string(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Reference designator {} is used by multiple components",
                    refdes
                ),
                hint: Some("Rename components so every refdes is unique".to_string()),
                location: Some(IssueLocation::component(&component.id)),
            });
        }
    }

    for net in &project.schematic.nets {
        let unique_pins: HashSet<&String> = net.pins.iter().collect();
        if unique_pins.len() == 1 {
            if let Some(top) = project.schematic.modules.get(&project.schematic.top_module_id) {
                if top.nets.iter().any(|wire| wire.name == net.name
                    && wire.endpoints.iter().any(|e| matches!(e,
                        NetEndpoint::ComponentPin{ component_id, pin }
                            if format!("{component_id}:{pin}") == net.pins[0]))
                    && reaches_child_pin(&project.schematic, top, wire, &mut HashSet::new())) {
                    continue;
                }
            }
            issues.push(ValidationIssue {
                detail: None,
                code: "ERC_SINGLE_PIN_NET".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!("Net {} connects only one pin", net.name),
                hint: Some("Connect at least two pins or remove the net".to_string()),
                location: Some(IssueLocation::net(&net.name)),
            });
        }
    }

    let no_connects = &project.schematic.layout.no_connects;
    for component in &project.schematic.components {
        // The symbol's own pin numbers when the caller knows them, otherwise
        // the assumption that a part with N pins numbers them 1..=N.
        let expected: Vec<String> = match context.pin_numbers.get(&component.id) {
            Some(numbers) if !numbers.is_empty() => numbers.clone(),
            _ => match context.pin_counts.get(&component.id) {
                Some(&pin_count) if pin_count > 0 => {
                    (1..=pin_count).map(|number| number.to_string()).collect()
                }
                _ => continue,
            },
        };

        let mut connected: HashSet<String> = HashSet::new();
        for net in &project.schematic.nets {
            for pin in &net.pins {
                if let Some((component_id, pin_number)) = pin.split_once(':') {
                    if component_id == component.id {
                        connected.insert(pin_number.trim().to_string());
                    }
                }
            }
        }

        // A no-connect flag says "nothing goes here". Something going there
        // anyway means either the flag or the wiring is wrong.
        for pin_number in &connected {
            let token = format!("{}:{}", component.id, pin_number);
            if no_connects.contains(&token) {
                issues.push(ValidationIssue {
                    detail: None,
                    code: "ERC_NO_CONNECT_CONNECTED".to_string(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Pin {} of {} has a no-connect flag but is connected to a net",
                        token, component.refdes
                    ),
                    hint: Some(
                        "Remove the no-connect flag, or disconnect the pin".to_string(),
                    ),
                    location: Some(IssueLocation::component(&component.id).with_pin(&token)),
                });
            }
        }

        // With real symbol pin numbers (not a guessed 1..=N range), a wire
        // can also be wrong the other way: pointing at a pin number that no
        // longer exists on the assigned symbol, typically left behind by
        // `replace_part` swapping in a symbol with a different pinout. That
        // case is otherwise invisible — the loop below only ever looks for
        // symbol pins with nothing connected, never the reverse.
        if context.pin_numbers.contains_key(&component.id) {
            let expected_set: HashSet<&str> = expected.iter().map(String::as_str).collect();
            for pin_number in &connected {
                if !expected_set.contains(pin_number.as_str()) {
                    issues.push(ValidationIssue {
                        detail: None,
                        code: "ERC_UNKNOWN_PIN_CONNECTION".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Net wiring references pin {}:{} of {}, which does not exist on its current symbol",
                            component.id, pin_number, component.refdes
                        ),
                        hint: Some(
                            "The part was likely replaced with a different pinout; reconnect this net to a real pin or remove the stale connection".to_string(),
                        ),
                        location: Some(
                            IssueLocation::component(&component.id)
                                .with_pin(&format!("{}:{}", component.id, pin_number)),
                        ),
                    });
                }
            }
        }

        // Guessed 1..=N numbering can't be matched against pad names like
        // "+" / "-", so a fully wired part is taken at its word.
        if !context.pin_numbers.contains_key(&component.id) && connected.len() >= expected.len() {
            continue;
        }

        for pin_number in expected {
            if !connected.contains(&pin_number) && !no_connects.contains(&format!("{}:{}", component.id, pin_number)) {
                issues.push(ValidationIssue {
                    detail: None,
                    code: "ERC_UNCONNECTED_PIN".to_string(),
                    severity: ValidationSeverity::Warning,
                    message: format!(
                        "Pin {}:{} of {} is not connected to any net",
                        component.id, pin_number, component.refdes
                    ),
                    hint: Some(
                        "Connect the pin, or mark it as deliberately unused with a no-connect flag".to_string(),
                    ),
                    location: Some(
                        IssueLocation::component(&component.id)
                            .with_pin(&format!("{}:{}", component.id, pin_number)),
                    ),
                });
            }
        }
    }

    for component in &project.schematic.components {
        let prefix = format!("{}:", component.id);
        let connected = project.schematic.nets.iter().any(|net| {
            net.pins.iter().any(|pin| pin.starts_with(&prefix))
        }) || no_connects.iter().any(|pin| pin.starts_with(&prefix));

        if !connected {
            issues.push(ValidationIssue {
                detail: None,
                code: "ERC_UNCONNECTED_COMPONENT".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Component {} ({}) is not connected to any net",
                    component.refdes, component.id
                ),
                hint: Some("Connect at least one pin to a net (example: cmp-1:1)".to_string()),
                location: Some(IssueLocation::component(&component.id)),
            });
        }
    }

    let has_power_net = project.schematic.nets.iter().any(is_obvious_power_net)
        || project.schematic.modules.values().any(|module| {
            module.nets.iter().any(is_obvious_hierarchical_power_net)
                || module
                    .ports
                    .iter()
                    .any(|port| matches!(&port.signal_type, SignalType::Power | SignalType::Ground))
        });

    if !has_power_net {
        issues.push(ValidationIssue {
            detail: None,
            code: "ERC_POWER_NET_MISSING".to_string(),
            severity: ValidationSeverity::Info,
            message: "No obvious power net found (VCC/GND/VBUS)".to_string(),
            hint: Some("Add power nets if this project needs powered circuitry".to_string()),
            location: None,
        });
    }

    ValidationReport { issues }
}

fn is_obvious_power_net(net: &crate::Net) -> bool {
    let normalized = net.name.to_ascii_uppercase();
    normalized.contains("VCC") || normalized.contains("GND") || normalized.contains("VBUS")
}

fn is_obvious_hierarchical_power_net(net: &crate::HierarchicalNet) -> bool {
    let normalized = net.name.to_ascii_uppercase();
    normalized.contains("VCC") || normalized.contains("GND") || normalized.contains("VBUS")
}

pub fn run_hierarchy_validation(schematic: &crate::Schematic) -> ValidationReport {
    let mut issues = vec![];
    if !schematic.modules.contains_key(&schematic.top_module_id) {
        issues.push(ValidationIssue {
            detail: None,
            code: "HIER_TOP_MODULE_MISSING".to_string(),
            severity: ValidationSeverity::Error,
            message: format!(
                "Top module {} is not present in the schematic module definitions",
                schematic.top_module_id
            ),
            hint: Some(
                "Set top_module_id to an existing module or restore the missing module".to_string(),
            ),
            location: None,
        });
    }

    for module in schematic.modules.values() {
        let mut port_ids = HashSet::new();
        for port in &module.ports {
            if !port_ids.insert(port.id.as_str()) {
                issues.push(hierarchy_issue(
                    "HIER_DUPLICATE_PORT_ID",
                    format!("Module {} has duplicate port id {}", module.id, port.id),
                    "Give every port in a module a unique id",
                ));
            }
            if port.required
                && !module.nets.iter().any(|net| {
                    net.endpoints.iter().any(|endpoint| {
                        matches!(endpoint, NetEndpoint::ModulePort { port_id, .. } if port_id == &port.id)
                    })
                })
            {
                issues.push(hierarchy_issue(
                    "HIER_UNCONNECTED_REQUIRED_PORT",
                    format!("Required port {} in module {} is not connected", port.id, module.id),
                    "Connect the module port to an internal net",
                ));
            }
        }

        let mut refdeses = HashSet::new();
        for instance in &module.instances {
            if !refdeses.insert(instance.refdes.as_str()) {
                issues.push(hierarchy_issue(
                    "HIER_DUPLICATE_INSTANCE_REFDES",
                    format!(
                        "Module {} has duplicate instance reference designator {}",
                        module.id, instance.refdes
                    ),
                    "Rename module instances so every refdes is unique within the module",
                ));
            }
            if !schematic.modules.contains_key(&instance.module_id) {
                issues.push(ValidationIssue {
                    detail: None,
                    code: "HIER_MODULE_REFERENCE_MISSING".to_string(),
                    severity: ValidationSeverity::Error,
                    message: format!(
                        "Module instance {} in {} references missing module {}",
                        instance.id, module.id, instance.module_id
                    ),
                    hint: Some(
                        "Create the referenced module or update the instance module_id".to_string(),
                    ),
                    location: None,
                });
            } else if let Some(child) = schematic.modules.get(&instance.module_id) {
                if instance.expected_interface_version != child.interface_version {
                    issues.push(hierarchy_issue(
                        "HIER_INTERFACE_VERSION_MISMATCH",
                        format!(
                            "Instance {} in module {} expects interface version {} but {} is version {}",
                            instance.id,
                            module.id,
                            instance.expected_interface_version,
                            child.id,
                            child.interface_version,
                        ),
                        "Accept the child module's current interface version after reviewing its port changes",
                    ));
                }
                for port in child.ports.iter().filter(|port| port.required) {
                    if !module.nets.iter().any(|net| {
                        net.endpoints.iter().any(|endpoint| {
                            matches!(endpoint, NetEndpoint::InstancePort { instance_id, port_id, .. }
                                if instance_id == &instance.id && port_id == &port.id)
                        })
                    }) {
                        issues.push(hierarchy_issue(
                            "HIER_UNCONNECTED_REQUIRED_PORT",
                            format!(
                                "Required port {} on instance {} in module {} is not connected",
                                port.id, instance.id, module.id
                            ),
                            "Connect the instance port to a module-local net",
                        ));
                    }
                }
            }
        }

        for net in &module.nets {
            let mut ports = vec![];
            let mut effective_widths = vec![];
            for endpoint in &net.endpoints {
                match endpoint {
                    NetEndpoint::ComponentPin { component_id, .. } => {
                        effective_widths.push(1);
                        if !module
                            .components
                            .iter()
                            .any(|component| component.id == *component_id)
                        {
                            issues.push(hierarchy_issue(
                                "HIER_DANGLING_ENDPOINT",
                                format!(
                                    "Net {} in module {} references missing component {}",
                                    net.name, module.id, component_id
                                ),
                                "Create the component or remove the endpoint",
                            ));
                        }
                    }
                    NetEndpoint::ModulePort { port_id, selection } => {
                        if let Some(port) = module.ports.iter().find(|port| port.id == *port_id) {
                            ports.push(port);
                            match selection.expand(port.width) {
                                Ok(bits) => effective_widths.push(bits.len() as u32),
                                Err(error) => issues.push(hierarchy_issue(
                                    "HIER_BUS_SELECTION_INVALID",
                                    format!("Net {} in module {} has invalid selection on port {}: {}", net.name, module.id, port_id, error),
                                    "Use whole, bit(index), or an ascending inclusive range within the port width",
                                )),
                            }
                        } else {
                            issues.push(hierarchy_issue(
                                "HIER_DANGLING_ENDPOINT",
                                format!(
                                    "Net {} in module {} references missing port {}",
                                    net.name, module.id, port_id
                                ),
                                "Create the port or remove the endpoint",
                            ));
                        }
                    }
                    NetEndpoint::InstancePort {
                        instance_id,
                        port_id,
                        selection,
                    } => {
                        let Some(instance) = module
                            .instances
                            .iter()
                            .find(|instance| instance.id == *instance_id)
                        else {
                            issues.push(hierarchy_issue(
                                "HIER_DANGLING_ENDPOINT",
                                format!(
                                    "Net {} in module {} references missing instance {}",
                                    net.name, module.id, instance_id
                                ),
                                "Create the instance or remove the endpoint",
                            ));
                            continue;
                        };
                        let Some(child) = schematic.modules.get(&instance.module_id) else {
                            continue;
                        };
                        if let Some(port) = child.ports.iter().find(|port| port.id == *port_id) {
                            ports.push(port);
                            match selection.expand(port.width) {
                                Ok(bits) => effective_widths.push(bits.len() as u32),
                                Err(error) => issues.push(hierarchy_issue(
                                    "HIER_BUS_SELECTION_INVALID",
                                    format!("Net {} in module {} has invalid selection on instance {} port {}: {}", net.name, module.id, instance_id, port_id, error),
                                    "Use whole, bit(index), or an ascending inclusive range within the port width",
                                )),
                            }
                        } else {
                            issues.push(hierarchy_issue(
                                "HIER_DANGLING_ENDPOINT",
                                format!(
                                    "Net {} in module {} references missing port {} on instance {}",
                                    net.name, module.id, port_id, instance_id
                                ),
                                "Create the port or remove the endpoint",
                            ));
                        }
                    }
                }
            }

            if ports
                .iter()
                .filter(|port| is_driver(&port.direction))
                .count()
                > 1
            {
                issues.push(hierarchy_issue(
                    "HIER_DIRECTION_CONFLICT",
                    format!(
                        "Net {} in module {} connects multiple driving ports",
                        net.name, module.id
                    ),
                    "Connect at most one output or power_out port to a net",
                ));
            }
            let signal_types: HashSet<&str> = ports
                .iter()
                .filter_map(|port| signal_type_name(&port.signal_type))
                .collect();
            if signal_types.len() > 1 {
                issues.push(hierarchy_issue(
                    "HIER_SIGNAL_TYPE_MISMATCH",
                    format!(
                        "Net {} in module {} connects incompatible signal types",
                        net.name, module.id
                    ),
                    "Connect ports with matching signal types or use unspecified where appropriate",
                ));
            }
            let widths: HashSet<u32> = effective_widths.into_iter().collect();
            if widths.len() > 1 {
                issues.push(hierarchy_issue(
                    "HIER_BUS_WIDTH_MISMATCH",
                    format!(
                        "Net {} in module {} connects endpoints with different effective widths",
                        net.name, module.id
                    ),
                    "Connect selections with matching effective widths",
                ));
            }
        }
    }

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    for module_id in schematic.modules.keys() {
        if hierarchy_has_cycle(schematic, module_id, &mut visiting, &mut visited) {
            issues.push(hierarchy_issue(
                "HIER_RECURSIVE_INSTANCE",
                format!(
                    "Module instance graph contains a recursive reference through {}",
                    module_id
                ),
                "Remove the recursive module instance reference",
            ));
            break;
        }
    }

    ValidationReport { issues }
}

/// Validate one module definition and its immediate interface relationships.
/// This intentionally omits flat-schematic ERC and board DRC checks.
pub fn run_module_hierarchy_validation(
    schematic: &crate::Schematic,
    module_id: &str,
) -> Option<ValidationReport> {
    let module = schematic.modules.get(module_id)?;
    let mut issues = vec![];
    let mut port_ids = HashSet::new();

    for port in &module.ports {
        if !port_ids.insert(port.id.as_str()) {
            issues.push(hierarchy_issue(
                "HIER_DUPLICATE_PORT_ID",
                format!("Module {} has duplicate port id {}", module.id, port.id),
                "Give every port in a module a unique id",
            ));
        }
        if port.required
            && !module.nets.iter().any(|net| {
                net.endpoints.iter().any(|endpoint| {
                    matches!(endpoint, NetEndpoint::ModulePort { port_id, .. } if port_id == &port.id)
                })
            })
        {
            issues.push(hierarchy_issue(
                "HIER_UNCONNECTED_REQUIRED_PORT",
                format!(
                    "Required port {} in module {} is not connected",
                    port.id, module.id
                ),
                "Connect the module port to an internal net",
            ));
        }
    }

    let mut refdeses = HashSet::new();
    for instance in &module.instances {
        if !refdeses.insert(instance.refdes.as_str()) {
            issues.push(hierarchy_issue(
                "HIER_DUPLICATE_INSTANCE_REFDES",
                format!(
                    "Module {} has duplicate instance reference designator {}",
                    module.id, instance.refdes
                ),
                "Rename module instances so every refdes is unique within the module",
            ));
        }
        if !schematic.modules.contains_key(&instance.module_id) {
            issues.push(ValidationIssue {
                detail: None,
                code: "HIER_MODULE_REFERENCE_MISSING".to_string(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Module instance {} in {} references missing module {}",
                    instance.id, module.id, instance.module_id
                ),
                hint: Some(
                    "Create the referenced module or update the instance module_id".to_string(),
                ),
                location: None,
            });
        } else if let Some(child) = schematic.modules.get(&instance.module_id) {
            if instance.expected_interface_version != child.interface_version {
                issues.push(hierarchy_issue(
                    "HIER_INTERFACE_VERSION_MISMATCH",
                    format!(
                        "Instance {} in module {} expects interface version {} but {} is version {}",
                        instance.id,
                        module.id,
                        instance.expected_interface_version,
                        child.id,
                        child.interface_version,
                    ),
                    "Accept the child module's current interface version after reviewing its port changes",
                ));
            }
            for port in child.ports.iter().filter(|port| port.required) {
                if !module.nets.iter().any(|net| {
                    net.endpoints.iter().any(|endpoint| {
                        matches!(endpoint, NetEndpoint::InstancePort { instance_id, port_id, .. }
                            if instance_id == &instance.id && port_id == &port.id)
                    })
                }) {
                    issues.push(hierarchy_issue(
                        "HIER_UNCONNECTED_REQUIRED_PORT",
                        format!(
                            "Required port {} on instance {} in module {} is not connected",
                            port.id, instance.id, module.id
                        ),
                        "Connect the instance port to a module-local net",
                    ));
                }
            }
        }
    }

    for net in &module.nets {
        let mut ports = vec![];
        let mut effective_widths = vec![];
        for endpoint in &net.endpoints {
            match endpoint {
                NetEndpoint::ComponentPin { component_id, .. } => {
                    effective_widths.push(1);
                    if !module
                        .components
                        .iter()
                        .any(|component| component.id == *component_id)
                    {
                        issues.push(hierarchy_issue(
                            "HIER_DANGLING_ENDPOINT",
                            format!(
                                "Net {} in module {} references missing component {}",
                                net.name, module.id, component_id
                            ),
                            "Create the component or remove the endpoint",
                        ));
                    }
                }
                NetEndpoint::ModulePort { port_id, selection } => {
                    if let Some(port) = module.ports.iter().find(|port| port.id == *port_id) {
                        ports.push(port);
                        match selection.expand(port.width) {
                            Ok(bits) => effective_widths.push(bits.len() as u32),
                            Err(error) => issues.push(hierarchy_issue(
                                "HIER_BUS_SELECTION_INVALID",
                                format!("Net {} in module {} has invalid selection on port {}: {}", net.name, module.id, port_id, error),
                                "Use whole, bit(index), or an ascending inclusive range within the port width",
                            )),
                        }
                    } else {
                        issues.push(hierarchy_issue(
                            "HIER_DANGLING_ENDPOINT",
                            format!(
                                "Net {} in module {} references missing port {}",
                                net.name, module.id, port_id
                            ),
                            "Create the port or remove the endpoint",
                        ));
                    }
                }
                NetEndpoint::InstancePort {
                    instance_id,
                    port_id,
                    selection,
                } => {
                    let Some(instance) = module
                        .instances
                        .iter()
                        .find(|instance| instance.id == *instance_id)
                    else {
                        issues.push(hierarchy_issue(
                            "HIER_DANGLING_ENDPOINT",
                            format!(
                                "Net {} in module {} references missing instance {}",
                                net.name, module.id, instance_id
                            ),
                            "Create the instance or remove the endpoint",
                        ));
                        continue;
                    };
                    if let Some(child) = schematic.modules.get(&instance.module_id) {
                        if let Some(port) = child.ports.iter().find(|port| port.id == *port_id) {
                            ports.push(port);
                            match selection.expand(port.width) {
                                Ok(bits) => effective_widths.push(bits.len() as u32),
                                Err(error) => issues.push(hierarchy_issue(
                                    "HIER_BUS_SELECTION_INVALID",
                                    format!("Net {} in module {} has invalid selection on instance {} port {}: {}", net.name, module.id, instance_id, port_id, error),
                                    "Use whole, bit(index), or an ascending inclusive range within the port width",
                                )),
                            }
                        } else {
                            issues.push(hierarchy_issue(
                                "HIER_DANGLING_ENDPOINT",
                                format!(
                                    "Net {} in module {} references missing port {} on instance {}",
                                    net.name, module.id, port_id, instance_id
                                ),
                                "Create the port or remove the endpoint",
                            ));
                        }
                    }
                }
            }
        }
        if ports
            .iter()
            .filter(|port| is_driver(&port.direction))
            .count()
            > 1
        {
            issues.push(hierarchy_issue(
                "HIER_DIRECTION_CONFLICT",
                format!(
                    "Net {} in module {} connects multiple driving ports",
                    net.name, module.id
                ),
                "Connect at most one output or power_out port to a net",
            ));
        }
        let signal_types: HashSet<&str> = ports
            .iter()
            .filter_map(|port| signal_type_name(&port.signal_type))
            .collect();
        if signal_types.len() > 1 {
            issues.push(hierarchy_issue(
                "HIER_SIGNAL_TYPE_MISMATCH",
                format!(
                    "Net {} in module {} connects incompatible signal types",
                    net.name, module.id
                ),
                "Connect ports with matching signal types or use unspecified where appropriate",
            ));
        }
        let widths: HashSet<u32> = effective_widths.into_iter().collect();
        if widths.len() > 1 {
            issues.push(hierarchy_issue(
                "HIER_BUS_WIDTH_MISMATCH",
                format!(
                    "Net {} in module {} connects endpoints with different effective widths",
                    net.name, module.id
                ),
                "Connect selections with matching effective widths",
            ));
        }
    }

    if hierarchy_has_cycle(
        schematic,
        module_id,
        &mut HashSet::new(),
        &mut HashSet::new(),
    ) {
        issues.push(hierarchy_issue(
            "HIER_RECURSIVE_INSTANCE",
            format!(
                "Module instance graph contains a recursive reference through {}",
                module_id
            ),
            "Remove the recursive module instance reference",
        ));
    }

    Some(ValidationReport { issues })
}

fn hierarchy_issue(code: &str, message: String, hint: &str) -> ValidationIssue {
    ValidationIssue {
        detail: None,
        code: code.to_string(),
        severity: ValidationSeverity::Error,
        message,
        hint: Some(hint.to_string()),
        location: None,
    }
}

fn hierarchy_has_cycle(
    schematic: &crate::Schematic,
    module_id: &str,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
) -> bool {
    if !visiting.insert(module_id.to_string()) {
        return true;
    }
    if !visited.insert(module_id.to_string()) {
        visiting.remove(module_id);
        return false;
    }
    let has_cycle = schematic.modules.get(module_id).is_some_and(|module| {
        module.instances.iter().any(|instance| {
            schematic.modules.contains_key(&instance.module_id)
                && hierarchy_has_cycle(schematic, &instance.module_id, visiting, visited)
        })
    });
    visiting.remove(module_id);
    has_cycle
}

fn is_driver(direction: &PortDirection) -> bool {
    matches!(direction, PortDirection::Output | PortDirection::PowerOut)
}

fn signal_type_name(signal_type: &SignalType) -> Option<&'static str> {
    match signal_type {
        SignalType::Digital => Some("digital"),
        SignalType::Analog => Some("analog"),
        SignalType::Clock => Some("clock"),
        SignalType::Reset => Some("reset"),
        SignalType::Power => Some("power"),
        SignalType::Ground => Some("ground"),
        SignalType::Unspecified => None,
    }
}

pub fn run_drc(project: &Project) -> ValidationReport {
    let mut issues = vec![];

    for component in &project.schematic.components {
        if component.footprint_ref.is_none() {
            issues.push(ValidationIssue {
                detail: None,
                code: "DRC_COMPONENT_FOOTPRINT_MISSING".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Component {} ({}) has no footprint",
                    component.refdes, component.id
                ),
                hint: Some("Assign a footprint_ref before board implementation".to_string()),
                location: Some(IssueLocation::component(&component.id)),
            });
        }
    }

    let mut pin_to_net: HashMap<String, String> = HashMap::new();
    let mut unknown_component_pins: HashSet<String> = HashSet::new();

    for net in &project.schematic.nets {
        let mut seen_in_net: HashMap<&str, usize> = HashMap::new();

        for pin in &net.pins {
            let counter = seen_in_net.entry(pin.as_str()).or_insert(0);
            *counter += 1;

            if *counter > 1 {
                issues.push(ValidationIssue {
                    detail: None,
                    code: "DRC_DUPLICATE_PIN_IN_NET".to_string(),
                    severity: ValidationSeverity::Warning,
                    message: format!("Pin {} appears multiple times in net {}", pin, net.name),
                    hint: Some("Remove duplicate pin entries in the net list".to_string()),
                    location: Some(
                        IssueLocation::net(&net.name)
                            .with_component(pin.split(':').next().unwrap_or_default()),
                    ),
                });
            }

            if let Some((component_id, _pin_name)) = pin.split_once(':') {
                let component_exists = project
                    .schematic
                    .components
                    .iter()
                    .any(|component| component.id == component_id);

                if !component_exists && unknown_component_pins.insert(pin.clone()) {
                    issues.push(ValidationIssue {
                        detail: None,
                        code: "DRC_UNKNOWN_COMPONENT_PIN".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Pin {} references unknown component {}",
                            pin, component_id
                        ),
                        hint: Some(
                            "Create the component first or fix pin reference format".to_string(),
                        ),
                        location: None,
                    });
                }
            }

            if let Some(existing_net) = pin_to_net.insert(pin.clone(), net.name.clone()) {
                if existing_net != net.name {
                    issues.push(ValidationIssue {
                        detail: None,
                        code: "DRC_PIN_ASSIGNED_MULTIPLE_NETS".to_string(),
                        severity: ValidationSeverity::Error,
                        message: format!(
                            "Pin {} is assigned to multiple nets: {} and {}",
                            pin, existing_net, net.name
                        ),
                        hint: Some("Split the net or fix pin assignment conflict".to_string()),
                        location: Some(
                            IssueLocation::net(&net.name)
                                .with_component(pin.split(':').next().unwrap_or_default()),
                        ),
                    });
                }
            }
        }
    }

    ValidationReport { issues }
}

/// The layer count a named manufacturing preset was written for, so it can be
/// compared against what the board is actually set to. `None` for a preset
/// this function doesn't recognize (e.g. "Custom") — nothing to compare against.
fn expected_layer_count_for_preset(preset: &str) -> Option<usize> {
    match preset {
        "JLCPCB 2-layer" => Some(2),
        "JLCPCB 4-layer" => Some(4),
        _ => None,
    }
}

/// Board-level checks over the PCB layout (placed parts, tracks, vias), plus
/// the layer-count/design-rules coherence check, which runs regardless of
/// whether anything is placed yet.
pub fn run_board_drc(project: &Project) -> ValidationReport {
    let mut issues = vec![];
    let board = &project.board;

    if let Some(outline)=&board.outline {
        if board.traces.iter().any(|trace|trace.layer=="board_outline") {issues.push(ValidationIssue{code:"BOARD_OUTLINE_INVALID".into(),severity:ValidationSeverity::Error,message:"Native outline and legacy Edge.Cuts must not coexist".into(),hint:Some("Replace the complete outline with the board outline tool".into()),location:None,detail:None});}
        if let Err(error)=outline.validate(){issues.push(ValidationIssue{code:"BOARD_OUTLINE_INVALID".into(),severity:ValidationSeverity::Error,message:error,hint:Some("Repair the board outline before fabrication".into()),location:None,detail:None});}
    }
    let rules = &project.design_rules;
    let problem = rules.fabrication_profile.and_then(|profile| {
        profile.check(board.layer_count, rules, board.stackup.as_ref()).err()
    }).or_else(|| {
        let layers = board.layer_count;
        let invalid = (rules.preset == "JLCPCB Standard Multilayer" && (!(4..=20).contains(&layers) || layers % 2 != 0))
            || (rules.hdi_steps.is_some() && rules.hdi_core(layers).is_none());
        invalid.then(|| "Layer count is incompatible with this manufacturing process".to_string())
    });
    let problem = problem.or_else(|| {
        (rules.fabrication_profile.is_some_and(|p| p.hdi_steps == 0) &&
            board.vias.iter().any(|v| !v.is_through()))
            .then(|| "Standard JLCPCB profile cannot specify blind or buried vias".to_string())
    });
    if let Some(message) = problem {
        issues.push(ValidationIssue {
            code: "BOARD_FABRICATION_PROFILE_INVALID".into(), severity: ValidationSeverity::Error,
            message, detail: None, location: None, hint: Some("Review the fabrication profile in Design Rules".into()),
        });
    }
    // Config coherence, independent of whether anything is placed yet:
    // `apply_design_rules_preset` and the board's `layer_count` are set
    // independently, so nothing stops them from disagreeing (e.g. a 4-layer
    // board left on the default 2-layer preset's via/clearance minimums).
    if let Some(expected_layers) = expected_layer_count_for_preset(&project.design_rules.preset) {
        if board.layer_count != expected_layers {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_DESIGN_RULES_LAYER_MISMATCH".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Board is set to {} layer(s) but design rules use the \"{}\" preset, which assumes {} layer(s)",
                    board.layer_count, project.design_rules.preset, expected_layers
                ),
                hint: Some(format!(
                    "Apply a design-rule preset matching {} layer(s), or update the board's layer_count to {}",
                    board.layer_count, expected_layers
                )),
                location: None,
            });
        }
    }

    if board.parts.is_empty() {
        return ValidationReport { issues };
    }

    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let expansion = expand_components(&schematic);
    let expanded_components: HashMap<ComponentInstancePath, _> = expansion
        .components
        .into_iter()
        .map(|component| (component.component_path.clone(), component))
        .collect();

    // Board parts must map to real component occurrences; part and occurrence
    // identities must each be unique.
    let mut seen_part_ids: HashSet<&str> = HashSet::new();
    let mut realized_paths: HashSet<ComponentInstancePath> = HashSet::new();
    for part in &board.parts {
        if !seen_part_ids.insert(part.id.as_str()) {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_DUPLICATE_PART_ID".to_string(),
                severity: ValidationSeverity::Error,
                message: format!("Board part id {} is used more than once", part.id),
                hint: Some("Give each placed footprint a unique id".to_string()),
                location: None,
            });
        }

        let component_path = part.component_path.clone().or_else(|| {
            ComponentInstancePath::new(Vec::<String>::new(), part.component_id.clone()).ok()
        });
        let Some(component_path) = component_path else {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_PART_UNKNOWN_COMPONENT".to_string(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Board part {} has an invalid component identity {}",
                    part.id, part.component_id
                ),
                hint: Some(
                    "Use a canonical component_path or a valid top-level component_id".to_string(),
                ),
                location: None,
            });
            continue;
        };
        if !expanded_components.contains_key(&component_path) {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_PART_UNKNOWN_COMPONENT".to_string(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Board part {} references unknown component occurrence {}",
                    part.id, component_path
                ),
                hint: Some(
                    "Place parts only for expanded schematic component occurrences".to_string(),
                ),
                location: None,
            });
        } else if !realized_paths.insert(component_path.clone()) {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_DUPLICATE_COMPONENT_REALIZATION".to_string(),
                severity: ValidationSeverity::Error,
                message: format!(
                    "Multiple board parts realize component occurrence {}",
                    component_path
                ),
                hint: Some(
                    "Keep one board part for each concrete component occurrence".to_string(),
                ),
                location: None,
            });
        }

        if part.footprint_ref.trim().is_empty()
            || part.footprint_ref.eq_ignore_ascii_case("UNKNOWN_FOOTPRINT")
        {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_PART_FOOTPRINT_MISSING".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Board part {} ({}) has no resolved footprint",
                    part.refdes, part.id
                ),
                hint: Some("Assign a footprint_ref before routing".to_string()),
                location: None,
            });
        }

        if !matches!(part.layer.as_str(), "front" | "back") {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_PART_INVALID_LAYER".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Board part {} is on unexpected side '{}'",
                    part.id, part.layer
                ),
                hint: Some("Board side should be 'front' or 'back'".to_string()),
                location: None,
            });
        }
    }

    // Every non-power schematic component should eventually be placed.
    for component in expanded_components.values() {
        if component.refdes.starts_with('#') {
            continue; // power/flag symbols are schematic-only
        }
        if !realized_paths.contains(&component.component_path) {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_COMPONENT_NOT_PLACED".to_string(),
                severity: ValidationSeverity::Info,
                message: format!(
                    "Component {} ({}) is not placed on the board",
                    component.refdes, component.component_path
                ),
                hint: Some("Place its footprint or run auto placement".to_string()),
                location: None,
            });
        }
    }

    for trace in &board.traces {
        if trace.width <= 0.0 {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_TRACE_NONPOSITIVE_WIDTH".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!("Trace {} has non-positive width {}", trace.id, trace.width),
                hint: Some("Set a trace width greater than 0".to_string()),
                location: None,
            });
        }
    }

    for via in &board.vias {
        if via.drill > 0.0 && via.diameter > 0.0 && via.drill >= via.diameter {
            issues.push(ValidationIssue {
                detail: None,
                code: "BOARD_VIA_DRILL_TOO_LARGE".to_string(),
                severity: ValidationSeverity::Warning,
                message: format!(
                    "Via {} drill {} is not smaller than its diameter {}",
                    via.id, via.drill, via.diameter
                ),
                hint: Some("Drill must be smaller than the annular ring diameter".to_string()),
                location: None,
            });
        }
    }

    ValidationReport { issues }
}

pub fn run_validation(project: &Project) -> ValidationReport {
    run_validation_with_context(project, &ValidationContext::default())
}

pub fn run_validation_with_context(
    project: &Project,
    context: &ValidationContext,
) -> ValidationReport {
    let mut issues = run_erc_with_context(project, context).issues;
    issues.extend(run_drc(project).issues);
    issues.extend(run_board_drc(project).issues);
    ValidationReport { issues }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BoardPart, Component, ComponentInstancePath, ModulePort, Net, PortDirection, Schematic,
    };

    fn component(id: &str, refdes: &str) -> Component {
        Component {
            id: id.to_string(),
            refdes: refdes.to_string(),
            value: "10k".to_string(),
            footprint_ref: Some("R_0603".to_string()),
            symbol_ref: Some("R".to_string()),
        }
    }

    fn project(components: Vec<Component>, nets: Vec<Net>) -> Project {
        let schematic = Schematic {
            components,
            nets,
            ..Schematic::default()
        };
        Project {
            id: "proj-test".to_string(),
            name: "test".to_string(),
            schematic,
            ..Project::default()
        }
    }

    fn codes(report: &ValidationReport) -> Vec<&str> {
        report
            .issues
            .iter()
            .map(|issue| issue.code.as_str())
            .collect()
    }

    #[test]
    fn duplicate_refdes_is_reported_once_as_error() {
        let p = project(
            vec![
                component("cmp-1", "R1"),
                component("cmp-2", "R1"),
                component("cmp-3", "R1"),
            ],
            vec![],
        );
        let report = run_erc(&p);
        let duplicates: Vec<_> = report
            .issues
            .iter()
            .filter(|issue| issue.code == "ERC_DUPLICATE_REFDES")
            .collect();
        assert_eq!(duplicates.len(), 1);
        assert!(matches!(duplicates[0].severity, ValidationSeverity::Error));
    }

    #[test]
    fn single_pin_net_is_reported_as_warning() {
        let p = project(
            vec![component("cmp-1", "R1")],
            vec![Net {
                name: "NET1".to_string(),
                pins: vec!["cmp-1:1".to_string()],
            }],
        );
        let report = run_erc(&p);
        assert!(codes(&report).contains(&"ERC_SINGLE_PIN_NET"));
    }

    #[test]
    fn a_child_port_must_reach_an_actual_pin_to_resolve_a_singleton() {
        let mut p = project(vec![component("r", "R1")], vec![Net {
            name: "CLK".into(), pins: vec!["r:1".into()],
        }]);
        p.schematic.synchronize_top_module_from_legacy_view();
        let top = p.schematic.modules.get_mut(&p.schematic.top_module_id).unwrap();
        top.instances.push(serde_json::from_value(serde_json::json!({
            "id":"i", "refdes":"M1", "module_id":"child", "expected_interface_version":1
        })).unwrap());
        top.nets[0].endpoints.push(NetEndpoint::InstancePort {
            instance_id:"i".into(), port_id:"input".into(), selection: Default::default(),
        });
        let child = serde_json::from_value(serde_json::json!({
            "id":"child","name":"sub",
            "ports":[{"id":"input","name":"input","direction":"passive","signal_type":"clock","width":1,"required":true}],
            "components":[component("c","C1")],
            "nets":[{"name":"local","endpoints":[{"kind":"module_port","port_id":"input"}]}]
        })).unwrap();
        p.schematic.modules.insert("child".into(),child);
        assert!(codes(&run_erc(&p)).contains(&"ERC_SINGLE_PIN_NET"));
        p.schematic.modules.get_mut("child").unwrap().nets[0].endpoints.push(
            NetEndpoint::ComponentPin { component_id: "c".into(), pin: "1".into() });
        assert!(!codes(&run_erc(&p)).contains(&"ERC_SINGLE_PIN_NET"));
    }

    #[test]
    fn unconnected_pin_is_reported_with_context() {
        let p = project(
            vec![component("cmp-1", "R1"), component("cmp-2", "R2")],
            vec![Net {
                name: "NET1".to_string(),
                pins: vec!["cmp-1:1".to_string(), "cmp-2:1".to_string()],
            }],
        );
        let mut context = ValidationContext::default();
        context.pin_counts.insert("cmp-1".to_string(), 2);

        let report = run_erc_with_context(&p, &context);
        let unconnected: Vec<_> = report
            .issues
            .iter()
            .filter(|issue| issue.code == "ERC_UNCONNECTED_PIN")
            .collect();
        assert_eq!(unconnected.len(), 1);
        assert!(unconnected[0].message.contains("cmp-1:2"));
    }

    #[test]
    fn no_connect_flag_silences_the_unused_pin_and_flags_a_connected_one() {
        let mut p = project(
            vec![component("cmp-1", "U1"), component("cmp-2", "R2")],
            vec![Net {
                name: "NET1".to_string(),
                pins: vec!["cmp-1:1".to_string(), "cmp-2:1".to_string()],
            }],
        );
        // Pin 2 is deliberately unused; pin 1 is flagged by mistake.
        p.schematic.layout.no_connects.insert("cmp-1:2".to_string());
        p.schematic.layout.no_connects.insert("cmp-1:1".to_string());
        let mut context = ValidationContext::default();
        context
            .pin_numbers
            .insert("cmp-1".to_string(), vec!["1".to_string(), "2".to_string(), "3".to_string()]);

        let report = run_erc_with_context(&p, &context);
        let unused: Vec<_> = report
            .issues
            .iter()
            .filter(|issue| issue.code == "ERC_UNCONNECTED_PIN")
            .map(|issue| issue.message.clone())
            .collect();
        assert_eq!(unused.len(), 1, "{unused:?}");
        assert!(unused[0].contains("cmp-1:3"));
        let flagged: Vec<_> = report
            .issues
            .iter()
            .filter(|issue| issue.code == "ERC_NO_CONNECT_CONNECTED")
            .collect();
        assert_eq!(flagged.len(), 1);
        assert!(flagged[0].message.contains("cmp-1:1"));
    }

    #[test]
    fn stale_pin_connection_is_reported_when_symbol_pins_are_known() {
        // cmp-1 is wired to pin "5", but its currently assigned symbol (as
        // resolved into `pin_numbers`, e.g. after a `replace_part` swap to a
        // smaller footprint) only has pins "1" and "2".
        let p = project(
            vec![component("cmp-1", "U1"), component("cmp-2", "R2")],
            vec![Net {
                name: "NET1".to_string(),
                pins: vec!["cmp-1:5".to_string(), "cmp-2:1".to_string()],
            }],
        );
        let mut context = ValidationContext::default();
        context
            .pin_numbers
            .insert("cmp-1".to_string(), vec!["1".to_string(), "2".to_string()]);

        let report = run_erc_with_context(&p, &context);
        let stale: Vec<_> = report
            .issues
            .iter()
            .filter(|issue| issue.code == "ERC_UNKNOWN_PIN_CONNECTION")
            .collect();
        assert_eq!(stale.len(), 1);
        assert!(stale[0].message.contains("cmp-1:5"));
    }

    #[test]
    fn guessed_pin_numbering_never_reports_a_stale_connection() {
        // Without real symbol geometry, pin identifiers are guessed as
        // 1..=N and can't be trusted to catch non-numeric pad names like
        // "+"/"-", so the stale-connection check must stay off in this mode.
        let p = project(
            vec![component("cmp-1", "U1")],
            vec![Net {
                name: "NET1".to_string(),
                pins: vec!["cmp-1:+".to_string()],
            }],
        );
        let mut context = ValidationContext::default();
        context.pin_counts.insert("cmp-1".to_string(), 2);

        let report = run_erc_with_context(&p, &context);
        assert!(!codes(&report).contains(&"ERC_UNKNOWN_PIN_CONNECTION"));
    }

    #[test]
    fn components_without_pin_counts_are_skipped() {
        let p = project(
            vec![component("cmp-1", "R1"), component("cmp-2", "R2")],
            vec![Net {
                name: "NET1".to_string(),
                pins: vec!["cmp-1:1".to_string(), "cmp-2:1".to_string()],
            }],
        );
        let report = run_erc(&p);
        assert!(!codes(&report).contains(&"ERC_UNCONNECTED_PIN"));
    }

    #[test]
    fn fully_connected_project_has_no_new_erc_issues() {
        let p = project(
            vec![component("cmp-1", "R1"), component("cmp-2", "R2")],
            vec![Net {
                name: "GND".to_string(),
                pins: vec!["cmp-1:1".to_string(), "cmp-2:1".to_string()],
            }],
        );
        let mut context = ValidationContext::default();
        context.pin_counts.insert("cmp-1".to_string(), 1);
        context.pin_counts.insert("cmp-2".to_string(), 1);

        let report = run_erc_with_context(&p, &context);
        let new_codes: Vec<_> = codes(&report)
            .into_iter()
            .filter(|code| {
                code.starts_with("ERC_DUPLICATE")
                    || code.starts_with("ERC_SINGLE")
                    || code.starts_with("ERC_UNCONNECTED_PIN")
            })
            .collect();
        assert!(new_codes.is_empty(), "unexpected: {:?}", new_codes);
    }

    #[test]
    fn hierarchical_power_port_suppresses_flat_power_net_info() {
        let mut p = project(vec![], vec![]);
        p.schematic
            .modules
            .get_mut(&p.schematic.top_module_id)
            .unwrap()
            .ports
            .push(ModulePort {
                id: "vdd".to_string(),
                name: "VDD_3V3".to_string(),
                direction: PortDirection::PowerIn,
                signal_type: SignalType::Power,
                width: 1,
                required: false,
                description: None,
            });

        assert!(!codes(&run_erc(&p)).contains(&"ERC_POWER_NET_MISSING"));
    }

    #[test]
    fn missing_top_module_is_reported_as_hierarchy_error() {
        let mut p = project(vec![], vec![]);
        p.schematic.top_module_id = "missing-top".to_string();

        let report = run_erc(&p);
        let issue = report
            .issues
            .iter()
            .find(|issue| issue.code == "HIER_TOP_MODULE_MISSING")
            .unwrap();
        assert!(matches!(issue.severity, ValidationSeverity::Error));
    }

    #[test]
    fn missing_child_module_reference_is_reported_as_hierarchy_error() {
        let mut p = project(vec![], vec![]);
        p.schematic
            .modules
            .get_mut(&p.schematic.top_module_id)
            .unwrap()
            .instances
            .push(crate::ModuleInstance {
                id: "inst-missing".to_string(),
                refdes: "M1".to_string(),
                module_id: "module-missing".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            });

        let report = run_erc(&p);
        assert!(codes(&report).contains(&"HIER_MODULE_REFERENCE_MISSING"));
    }

    fn port(
        id: &str,
        direction: crate::PortDirection,
        signal_type: crate::SignalType,
        width: u32,
        required: bool,
    ) -> crate::ModulePort {
        crate::ModulePort {
            id: id.to_string(),
            name: id.to_string(),
            direction,
            signal_type,
            width,
            required,
            description: None,
        }
    }

    #[test]
    fn hierarchy_validation_reports_interface_and_endpoint_issues() {
        let mut p = project(vec![], vec![]);
        p.schematic.modules.insert(
            "child".to_string(),
            crate::SchematicModule {
                id: "child".to_string(),
                name: "Child".to_string(),
                interface_version: 1,
                description: None,
                ports: vec![
                    port(
                        "in",
                        crate::PortDirection::Input,
                        crate::SignalType::Digital,
                        1,
                        true,
                    ),
                    port(
                        "out",
                        crate::PortDirection::Output,
                        crate::SignalType::Analog,
                        2,
                        false,
                    ),
                ],
                components: vec![],
                instances: vec![],
                nets: vec![],
                layout: Default::default(),
            },
        );
        let top = p
            .schematic
            .modules
            .get_mut(&p.schematic.top_module_id)
            .unwrap();
        top.ports = vec![
            port(
                "source",
                crate::PortDirection::Output,
                crate::SignalType::Digital,
                1,
                false,
            ),
            port(
                "source",
                crate::PortDirection::Output,
                crate::SignalType::Digital,
                1,
                false,
            ),
            port(
                "other",
                crate::PortDirection::Output,
                crate::SignalType::Digital,
                1,
                false,
            ),
        ];
        top.instances = vec![
            crate::ModuleInstance {
                id: "child-1".to_string(),
                refdes: "M1".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            },
            crate::ModuleInstance {
                id: "child-2".to_string(),
                refdes: "M1".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            },
        ];
        top.nets = vec![crate::HierarchicalNet {
            name: "BUS".to_string(),
            endpoints: vec![
                crate::NetEndpoint::ModulePort {
                    port_id: "source".to_string(),
                    selection: Default::default(),
                },
                crate::NetEndpoint::ModulePort {
                    port_id: "other".to_string(),
                    selection: Default::default(),
                },
                crate::NetEndpoint::InstancePort {
                    instance_id: "child-1".to_string(),
                    port_id: "out".to_string(),
                    selection: Default::default(),
                },
                crate::NetEndpoint::InstancePort {
                    instance_id: "missing".to_string(),
                    port_id: "in".to_string(),
                    selection: Default::default(),
                },
            ],
        }];

        let report = run_hierarchy_validation(&p.schematic);
        for code in [
            "HIER_DUPLICATE_PORT_ID",
            "HIER_DUPLICATE_INSTANCE_REFDES",
            "HIER_UNCONNECTED_REQUIRED_PORT",
            "HIER_DIRECTION_CONFLICT",
            "HIER_SIGNAL_TYPE_MISMATCH",
            "HIER_BUS_WIDTH_MISMATCH",
            "HIER_DANGLING_ENDPOINT",
        ] {
            assert!(codes(&report).contains(&code), "missing {code}");
        }
    }

    #[test]
    fn hierarchy_erc_uses_selected_bus_widths_and_rejects_invalid_bounds() {
        let mut schematic = crate::Schematic::default();
        schematic
            .modules
            .get_mut(crate::IMPLICIT_TOP_MODULE_ID)
            .unwrap()
            .ports = vec![
            port(
                "wide",
                crate::PortDirection::Input,
                crate::SignalType::Digital,
                4,
                false,
            ),
            port(
                "slice",
                crate::PortDirection::Output,
                crate::SignalType::Digital,
                4,
                false,
            ),
        ];
        schematic
            .modules
            .get_mut(crate::IMPLICIT_TOP_MODULE_ID)
            .unwrap()
            .nets = vec![crate::HierarchicalNet {
            name: "BUS".to_string(),
            endpoints: vec![
                crate::NetEndpoint::ModulePort {
                    port_id: "wide".to_string(),
                    selection: crate::PortSelection::Range { start: 1, end: 2 },
                },
                crate::NetEndpoint::ModulePort {
                    port_id: "slice".to_string(),
                    selection: crate::PortSelection::Range { start: 0, end: 1 },
                },
            ],
        }];
        assert!(!codes(&run_hierarchy_validation(&schematic)).contains(&"HIER_BUS_WIDTH_MISMATCH"));
        schematic
            .modules
            .get_mut(crate::IMPLICIT_TOP_MODULE_ID)
            .unwrap()
            .nets[0]
            .endpoints[1] = crate::NetEndpoint::ModulePort {
            port_id: "slice".to_string(),
            selection: crate::PortSelection::Bit { index: 0 },
        };
        assert!(codes(&run_hierarchy_validation(&schematic)).contains(&"HIER_BUS_WIDTH_MISMATCH"));
        schematic
            .modules
            .get_mut(crate::IMPLICIT_TOP_MODULE_ID)
            .unwrap()
            .nets[0]
            .endpoints[1] = crate::NetEndpoint::ModulePort {
            port_id: "slice".to_string(),
            selection: crate::PortSelection::Range { start: 3, end: 1 },
        };
        assert!(
            codes(&run_hierarchy_validation(&schematic)).contains(&"HIER_BUS_SELECTION_INVALID")
        );
    }

    #[test]
    fn recursive_module_instances_are_reported() {
        let mut p = project(vec![], vec![]);
        let top = p
            .schematic
            .modules
            .get_mut(&p.schematic.top_module_id)
            .unwrap();
        top.instances.push(crate::ModuleInstance {
            id: "loop".to_string(),
            refdes: "M1".to_string(),
            module_id: p.schematic.top_module_id.clone(),
            expected_interface_version: 1,
            parameters: Default::default(),
        });

        assert!(codes(&run_hierarchy_validation(&p.schematic)).contains(&"HIER_RECURSIVE_INSTANCE"));
    }

    #[test]
    fn module_validation_excludes_unrelated_module_issues() {
        let mut p = project(vec![], vec![]);
        p.schematic.modules.insert(
            "child".to_string(),
            crate::SchematicModule {
                id: "child".to_string(),
                name: "Child".to_string(),
                interface_version: 1,
                description: None,
                ports: vec![port(
                    "required",
                    crate::PortDirection::Input,
                    crate::SignalType::Digital,
                    1,
                    true,
                )],
                components: vec![],
                instances: vec![],
                nets: vec![],
                layout: Default::default(),
            },
        );

        let report = run_module_hierarchy_validation(&p.schematic, &p.schematic.top_module_id)
            .expect("top module exists");
        assert!(!codes(&report).contains(&"HIER_UNCONNECTED_REQUIRED_PORT"));
    }

    fn placed_part(
        id: &str,
        component_id: &str,
        component_path: Option<ComponentInstancePath>,
    ) -> BoardPart {
        BoardPart {
            lock: None,
            id: id.to_string(),
            component_id: component_id.to_string(),
            component_path,
            source_key: None,
            refdes: "R1".to_string(),
            footprint_ref: "R_0603".to_string(),
            x: 0.0,
            y: 0.0,
            layer: "front".to_string(),
            rotation: 0.0,
            flipped: false,
        }
    }

    #[test]
    fn legacy_board_part_component_id_resolves_to_the_top_path() {
        let mut p = project(vec![component("cmp-r1", "R1")], vec![]);
        p.board.parts.push(placed_part("bp-r1", "cmp-r1", None));

        let report = run_board_drc(&p);
        assert!(!codes(&report).contains(&"BOARD_PART_UNKNOWN_COMPONENT"));
        assert!(!codes(&report).contains(&"BOARD_COMPONENT_NOT_PLACED"));
    }

    #[test]
    fn duplicate_nested_component_path_is_a_board_drc_error() {
        let mut p = project(vec![], vec![]);
        p.schematic.modules.insert(
            "child".to_string(),
            crate::SchematicModule {
                id: "child".to_string(),
                name: "Child".to_string(),
                interface_version: 1,
                description: None,
                ports: vec![],
                components: vec![component("cmp-r1", "R1")],
                instances: vec![],
                nets: vec![],
                layout: Default::default(),
            },
        );
        p.schematic
            .modules
            .get_mut(&p.schematic.top_module_id)
            .unwrap()
            .instances
            .push(crate::ModuleInstance {
                id: "inst-child".to_string(),
                refdes: "M1".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: Default::default(),
            });
        let path = ComponentInstancePath::new(vec!["inst-child".to_string()], "cmp-r1".to_string())
            .unwrap();
        p.board.parts.extend([
            placed_part("bp-1", "cmp-r1", Some(path.clone())),
            placed_part("bp-2", "cmp-r1", Some(path)),
        ]);

        assert!(codes(&run_board_drc(&p)).contains(&"BOARD_DUPLICATE_COMPONENT_REALIZATION"));
    }

    #[test]
    fn layer_count_disagreeing_with_the_design_rules_preset_is_reported() {
        let mut p = project(vec![], vec![]);
        // Default project: "JLCPCB 2-layer" preset, left on a 4-layer board.
        p.board.layer_count = 4;

        assert!(codes(&run_board_drc(&p)).contains(&"BOARD_DESIGN_RULES_LAYER_MISMATCH"));
    }

    #[test]
    fn layer_count_matching_the_design_rules_preset_is_not_reported() {
        let mut p = project(vec![], vec![]);
        p.design_rules = crate::model::DesignRulesConfig::jlcpcb_default();
        p.design_rules.preset = "JLCPCB 4-layer".to_string();
        p.board.layer_count = 4;

        assert!(!codes(&run_board_drc(&p)).contains(&"BOARD_DESIGN_RULES_LAYER_MISMATCH"));
    }

    #[test]
    fn an_unrecognized_preset_is_not_second_guessed() {
        let mut p = project(vec![], vec![]);
        p.design_rules.preset = "Custom".to_string();
        p.board.layer_count = 6;

        assert!(!codes(&run_board_drc(&p)).contains(&"BOARD_DESIGN_RULES_LAYER_MISMATCH"));
    }
}
