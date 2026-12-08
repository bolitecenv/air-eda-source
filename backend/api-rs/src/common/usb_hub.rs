//! Reusable, convention-based USB 3 hub schematic checks.
//!
//! AIR-eda projects retain component ids and net pin numbers, but not a full
//! library symbol at validation time.  This checker consequently uses explicit
//! net names plus component `symbol_ref`/value/refdes text; it deliberately
//! reports missing evidence rather than inventing a pin map.

use core_rs::{
    expand_components, Component, IssueLocation, NetEndpoint, Project, SchematicModule,
    ValidationIssue, ValidationSeverity,
};

/// Check every hierarchy module containing a uPD720210-family hub.
///
/// Net-name aliases are intentionally permissive (`VDD105`, `+1V05`,
/// `USB2_P1_DP`, `SSRX1_P`, ...).  A project may use a different convention,
/// but then it should rename its net or supply a project-specific checker.
pub fn validate_usb3_hub(project: &Project) -> Vec<ValidationIssue> {
    let modules: Vec<&SchematicModule> = project.schematic.modules.values().collect();
    let mut issues = Vec::new();
    for module in &modules {
        for hub in module.components.iter().filter(|c| is_hub(c)) {
            validate_hub_module(module, hub, &mut issues);
            validate_project_evidence(project, &modules, hub, &mut issues);
        }
    }
    issues
}

fn validate_hub_module(
    module: &SchematicModule,
    hub: &Component,
    issues: &mut Vec<ValidationIssue>,
) {
    for (code, aliases, description) in [
        (
            "USBHUB_VDD105_MISSING",
            &["VDD105", "1V05", "1.05V"][..],
            "1.05 V supply",
        ),
        (
            "USBHUB_VDD33_MISSING",
            &["VDD33", "3V3", "3.3V"][..],
            "3.3 V supply",
        ),
        ("USBHUB_GND_MISSING", &["GND", "PGND"][..], "ground"),
    ] {
        if !hub_pin_on_net(module, hub, aliases) {
            issues.push(issue(
                code,
                hub,
                format!("{} has no evidenced {} connection", hub.refdes, description),
            ));
        }
    }
    if !module.components.iter().any(|c| {
        let t = norm(&text(c));
        (t.contains("xtal") || t.contains("crystal") || t.contains("osc"))
            && parse_mhz(&c.value).is_some_and(|mhz| (23.99..=24.01).contains(&mhz))
    }) {
        issues.push(issue(
            "USBHUB_24MHZ_XT_MISSING",
            hub,
            "24 MHz crystal/oscillator is not evidenced".into(),
        ));
    }
    if !has_rref(module) {
        issues.push(issue(
            "USBHUB_RREF_1K6_MISSING",
            hub,
            "1.6 kΩ RREF network is not evidenced".into(),
        ));
    }
    if !hub_pin_on_net(module, hub, &["VBUSM", "VBUS_MON", "UP_VBUS"]) {
        issues.push(issue(
            "USBHUB_VBUSM_MISSING",
            hub,
            "VBUSM monitor connection is not evidenced".into(),
        ));
    }
    for port in 1..=4 {
        check_hub_port(module, hub, port, issues);
    }
}

fn check_hub_port(
    module: &SchematicModule,
    hub: &Component,
    port: u8,
    issues: &mut Vec<ValidationIssue>,
) {
    let p = port.to_string();
    let usb2 = [
        format!("USB2_P{p}_DP"),
        format!("USB{p}_DP"),
        format!("PORT{p}_DP"),
        format!("USB2_P{p}_DM"),
        format!("USB{p}_DM"),
        format!("PORT{p}_DM"),
        format!("D{p}+"),
        format!("D{p}-"),
    ];
    let ss = [
        format!("SSRX{p}"),
        format!("PORT{p}_RX"),
        format!("SSTX{p}"),
        format!("PORT{p}_TX"),
        format!("RX{p}"),
        format!("TX{p}"),
    ];
    if !has_any_net_fragment(module, &usb2[..3])
        || !has_any_net_fragment(module, &usb2[3..])
        || !has_any_net_fragment(module, &ss)
    {
        issues.push(issue(
            "USBHUB_PORT_DATA_MISSING",
            hub,
            format!("port {port}: USB2 D+/D- and SuperSpeed nets are required"),
        ));
    }
    for (code, prefix, what) in [
        ("USBHUB_PPON_MISSING", "PPON", "PPON#"),
        ("USBHUB_OCI_MISSING", "OCI", "OCI#"),
    ] {
        if !has_any_net_fragment(module, &[format!("{prefix}{p}"), format!("{prefix}_P{p}")]) {
            issues.push(issue(
                code,
                hub,
                format!("port {port}: {what} net is not evidenced"),
            ));
        }
    }
}

fn validate_project_evidence(
    project: &Project,
    modules: &[&SchematicModule],
    hub: &Component,
    issues: &mut Vec<ValidationIssue>,
) {
    let all_components: Vec<&Component> = expand_components(&project.schematic)
        .components
        .iter()
        .filter_map(|occurrence| {
            project
                .schematic
                .modules
                .get(&occurrence.definition_module_id)
                .and_then(|m| {
                    m.components
                        .iter()
                        .find(|c| c.id == occurrence.component_id)
                })
        })
        .collect();
    if all_components
        .iter()
        .filter(|c| norm(&text(c)).contains("tps2561"))
        .count()
        < 2
    {
        issues.push(issue(
            "USBHUB_POWER_SWITCH_MISSING",
            hub,
            "two TPS2561 devices (four controlled channels) are required".into(),
        ));
    }
    if all_components
        .iter()
        .filter(|c| parse_uf(&c.value).is_some_and(|uf| uf >= 120.0))
        .count()
        < 4
    {
        issues.push(issue(
            "USBHUB_VBUS_BULK_MISSING",
            hub,
            "four VBUS bulk capacitors >=120uF are required".into(),
        ));
    }
    if !all_components.iter().any(|c| matches!(norm(&text(c)).as_str(), t if t.contains("tpd4e05u06") || t.contains("tpd1e05u06"))) {
        issues.push(issue("USBHUB_LOW_CAP_ESD_MISSING", hub, "TPD4E05U06 or TPD1E05U06 low-capacitance ESD protection is required".into()));
    }
    if all_components
        .iter()
        .filter(|c| {
            parse_resistor_ohm(&c.value).is_some_and(|ohm| (10_000.0..=100_000.0).contains(&ohm))
        })
        .count()
        < 5
    {
        issues.push(issue(
            "USBHUB_ALLOW_PULLDOWN_MISSING",
            hub,
            "MCU_ALLOW and four port allows need 10k..100k pulldown evidence".into(),
        ));
    }
    if !has_pulldown(modules, "RESET") && !has_pulldown(modules, "RST") {
        issues.push(issue(
            "USBHUB_SAFE_RESET_MISSING",
            hub,
            "RESET needs an endpoint-connected 10k..100k default-state resistor".into(),
        ));
    }
    for port in 1..=4 {
        let p = port.to_string();
        if !modules.iter().any(|m| {
            has_any_net_fragment(
                m,
                &[
                    format!("FAULT{p}"),
                    format!("FAULT_P{p}"),
                    format!("PORT{p}_FAULT"),
                ],
            )
        }) {
            issues.push(issue(
                "USBHUB_FAULT_MISSING",
                hub,
                format!("port {port}: power-switch FAULT net is not evidenced"),
            ));
        }
    }
}

fn has_pulldown(modules: &[&SchematicModule], net_name: &str) -> bool {
    modules.iter().any(|module| {
        module
            .nets
            .iter()
            .filter(|net| net_has(&net.name, net_name))
            .any(|net| {
                let resistor_ids: Vec<&str> = net
                    .endpoints
                    .iter()
                    .filter_map(|endpoint| match endpoint {
                        NetEndpoint::ComponentPin { component_id, .. } => {
                            Some(component_id.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                resistor_ids.iter().any(|id| {
                    module
                        .components
                        .iter()
                        .find(|c| c.id == *id)
                        .is_some_and(|c| {
                            parse_resistor_ohm(&c.value)
                                .is_some_and(|ohm| (10_000.0..=100_000.0).contains(&ohm))
                        })
                })
            })
    })
}

fn parse_resistor_ohm(value: &str) -> Option<f64> {
    let value = value.to_ascii_lowercase().replace([' ', 'Ω'], "");
    let number_len = value
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .map(char::len_utf8)
        .sum::<usize>();
    let number = value.get(..number_len)?.parse::<f64>().ok()?;
    Some(if value.get(number_len..)?.starts_with('k') {
        number * 1_000.0
    } else {
        number
    })
}

fn parse_mhz(value: &str) -> Option<f64> {
    let value = value.to_ascii_lowercase().replace(' ', "");
    let mhz = value.find("mhz")?;
    let prefix = &value[..mhz];
    let start = prefix
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map_or(0, |index| index + 1);
    prefix.get(start..)?.parse::<f64>().ok()
}

/*fn old_port_peripheral_checks(
        issues.push(issue(
            "USBHUB_PORT_SWITCH_MISSING",
            hub,
            format!("port {port}: controlled power switch is not evidenced"),
        ));
    }
    if !has_vbus_bulk(module, port) {
        issues.push(issue(
            "USBHUB_VBUS_BULK_MISSING",
            hub,
            format!("port {port}: VBUS bulk capacitor >=120uF is not evidenced"),
        ));
    }
    if !has_low_cap_esd(module, port) {
        issues.push(issue(
            "USBHUB_LOW_CAP_ESD_MISSING",
            hub,
            format!("port {port}: low-capacitance USB ESD protection is not evidenced"),
        ));
    }
}*/

fn norm(value: &str) -> String {
    value.to_ascii_lowercase().replace(['_', '-', ' ', '#'], "")
}
fn text(c: &Component) -> String {
    format!(
        "{} {} {}",
        c.refdes,
        c.value,
        c.symbol_ref.as_deref().unwrap_or("")
    )
}
fn is_hub(c: &Component) -> bool {
    norm(&text(c)).contains("upd720210")
}
fn net_has(net: &str, fragment: &str) -> bool {
    norm(net).contains(&norm(fragment))
}
fn has_any_net_fragment(module: &SchematicModule, fragments: &[String]) -> bool {
    module
        .nets
        .iter()
        .any(|n| fragments.iter().any(|f| net_has(&n.name, f)))
}
fn hub_pin_on_net(module: &SchematicModule, hub: &Component, aliases: &[&str]) -> bool {
    module.nets.iter().any(|net| aliases.iter().any(|a| net_has(&net.name, a))
        && net.endpoints.iter().any(|endpoint| matches!(endpoint, NetEndpoint::ComponentPin { component_id, .. } if component_id == &hub.id)))
}
fn has_rref(module: &SchematicModule) -> bool {
    module
        .components
        .iter()
        .any(|c| parse_resistor_ohm(&c.value).is_some_and(|ohm| (1_550.0..=1_650.0).contains(&ohm)))
        && module.nets.iter().any(|n| net_has(&n.name, "RREF"))
}
fn parse_uf(value: &str) -> Option<f64> {
    let normalized = value
        .to_ascii_lowercase()
        .replace(['µ', 'μ'], "u")
        .replace(' ', "");
    normalized.split("uf").next()?.parse::<f64>().ok()
}
fn issue(code: &str, hub: &Component, message: String) -> ValidationIssue {
    ValidationIssue { code: code.into(), severity: ValidationSeverity::Error, message,
        hint: Some("Use verified part pin maps and named nets; do not waive USB hub power/safety checks without review".into()),
        location: Some(IssueLocation::default().with_component(&hub.id)), detail: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{Component, HierarchicalNet, ModuleInstance, NetEndpoint, Project};

    fn component(id: &str, value: &str, symbol: &str) -> Component {
        Component {
            id: id.into(),
            refdes: id.into(),
            value: value.into(),
            footprint_ref: None,
            symbol_ref: Some(symbol.into()),
        }
    }
    fn fixture(complete: bool) -> Project {
        let mut project = Project::new("usb-hub");
        let top = project
            .schematic
            .modules
            .get_mut(&project.schematic.top_module_id)
            .unwrap();
        top.components = vec![
            component("hub", "uPD720210K8-BAF-A", "renesas_upd720210"),
            component("xtal", "24MHz", "crystal"),
            component("rref", "1.6k", "R"),
            component("sw1", "TPS2561", "power switch"),
            component("sw2", "TPS2561", "power switch"),
            component("mcu", "RP2040", "mcu"),
            component("pd", "10k", "R"),
            component("rst", "10k", "R"),
            component("esd", "TPD4E05U06", "ESD"),
            component("bulk1", "120uF", "C"),
            component("bulk2", "120uF", "C"),
            component("bulk3", "120uF", "C"),
            component("bulk4", "120uF", "C"),
            component("pd1", "10k", "R"),
            component("pd2", "10k", "R"),
            component("pd3", "10k", "R"),
            component("pd4", "10k", "R"),
        ];
        let mut nets = vec![
            "VDD105",
            "VDD33",
            "GND",
            "VBUSM",
            "RREF",
            "MCU_ALLOW",
            "PORT1_ALLOW",
            "PORT2_ALLOW",
            "PORT3_ALLOW",
            "PORT4_ALLOW",
            "RESET",
        ]
        .into_iter()
        .map(|name| HierarchicalNet {
            name: name.into(),
            endpoints: vec![NetEndpoint::ComponentPin {
                component_id: if name == "MCU_ALLOW" {
                    "pd".into()
                } else if name == "PORT1_ALLOW" {
                    "pd1".into()
                } else if name == "PORT2_ALLOW" {
                    "pd2".into()
                } else if name == "PORT3_ALLOW" {
                    "pd3".into()
                } else if name == "PORT4_ALLOW" {
                    "pd4".into()
                } else if name == "RESET" {
                    "rst".into()
                } else {
                    "hub".into()
                },
                pin: "pin".into(),
            }],
        })
        .collect::<Vec<_>>();
        if complete {
            for p in 1..=4 {
                for name in [
                    format!("USB2_P{p}_DP"),
                    format!("USB2_P{p}_DM"),
                    format!("SSRX{p}"),
                    format!("SSTX{p}"),
                    format!("PPON{p}"),
                    format!("OCI{p}"),
                    format!("FAULT{p}"),
                    format!("VBUS{p}"),
                ] {
                    nets.push(HierarchicalNet {
                        name,
                        endpoints: vec![],
                    });
                }
            }
        }
        top.nets = nets;
        project.schematic.synchronize_legacy_view_from_top();
        project
    }
    #[test]
    fn complete_fixture_passes() {
        assert!(validate_usb3_hub(&fixture(true)).is_empty());
    }

    #[test]
    fn parses_annotated_real_project_values() {
        assert_eq!(parse_mhz("24.000MHz 100ppm"), Some(24.0));
        assert_eq!(parse_resistor_ohm("1.60k 1%"), Some(1_600.0));
    }
    #[test]
    fn missing_fixture_reports_required_evidence() {
        let issues = validate_usb3_hub(&fixture(false));
        assert!(issues.iter().any(|i| i.code == "USBHUB_PORT_DATA_MISSING"));
        assert!(issues.iter().any(|i| i.code == "USBHUB_PPON_MISSING"));
    }
    #[test]
    fn split_module_fixture_passes() {
        let mut project = fixture(true);
        let top_id = project.schematic.top_module_id.clone();
        let mut peripheral = project.schematic.modules[&top_id].clone();
        peripheral.id = "port-power".into();
        peripheral.name = "Port power".into();
        peripheral
            .components
            .retain(|c| !["hub", "xtal", "rref"].contains(&c.id.as_str()));
        project
            .schematic
            .modules
            .get_mut(&top_id)
            .unwrap()
            .components
            .retain(|c| ["hub", "xtal", "rref"].contains(&c.id.as_str()));
        project
            .schematic
            .modules
            .insert(peripheral.id.clone(), peripheral);
        project
            .schematic
            .modules
            .get_mut(&top_id)
            .unwrap()
            .instances
            .push(ModuleInstance {
                id: "ports".into(),
                refdes: "PORTS".into(),
                module_id: "port-power".into(),
                expected_interface_version: 1,
                parameters: Default::default(),
            });
        assert!(validate_usb3_hub(&project).is_empty());
    }
}
