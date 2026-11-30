use super::{ChangeSetError, ChangeSetOperation, ReplacePartPayload};
use crate::model::{Component, NetEndpoint, Project};

/// The part fields `ReplacePart` / `ReplaceModuleComponentPart` must carry to
/// restore `component` to its prior value.
pub(super) fn part_replacement_payload(component: &Component) -> ReplacePartPayload {
    ReplacePartPayload {
        value: Some(component.value.clone()),
        footprint_ref: component.footprint_ref.clone(),
        symbol_ref: component.symbol_ref.clone(),
        normalized_part: None,
    }
}

/// Net that a module component pin is currently attached to, if any.
pub(super) fn module_component_pin_net(
    project: &Project,
    module_id: &str,
    component_id: &str,
    pin: &str,
) -> Option<String> {
    let endpoint = NetEndpoint::ComponentPin {
        component_id: component_id.to_string(),
        pin: pin.to_string(),
    };
    project
        .schematic
        .modules
        .get(module_id)?
        .nets
        .iter()
        .find(|net| {
            net.endpoints
                .iter()
                .any(|candidate| endpoint_matches(candidate, &endpoint))
        })
        .map(|net| net.name.clone())
}

pub(super) fn validate_schematic_wire(wire: &crate::SchematicWire) -> Result<(), ChangeSetError> {
    if wire.id.trim().is_empty() {
        return Err(ChangeSetError::InvalidSchematicWire {
            wire_id: wire.id.clone(),
            reason: "id must not be empty",
        });
    }
    if wire.points.len() < 2 {
        return Err(ChangeSetError::InvalidSchematicWire {
            wire_id: wire.id.clone(),
            reason: "needs at least two points",
        });
    }
    if wire
        .points
        .iter()
        .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Err(ChangeSetError::InvalidSchematicWire {
            wire_id: wire.id.clone(),
            reason: "points must be finite",
        });
    }
    Ok(())
}

pub(super) fn is_hierarchy_operation(operation: &ChangeSetOperation) -> bool {
    matches!(
        operation,
        ChangeSetOperation::CreateModule { .. }
            | ChangeSetOperation::RestoreModuleDefinition { .. }
            | ChangeSetOperation::UpdateModule { .. }
            | ChangeSetOperation::RemoveModule { .. }
            | ChangeSetOperation::AddModulePort { .. }
            | ChangeSetOperation::UpdateModulePort { .. }
            | ChangeSetOperation::RemoveModulePort { .. }
            | ChangeSetOperation::InstantiateModule { .. }
            | ChangeSetOperation::RemoveModuleInstance { .. }
            | ChangeSetOperation::AcceptModuleInstanceInterfaceVersion { .. }
            | ChangeSetOperation::ExtractModule { .. }
            | ChangeSetOperation::ConnectModuleEndpoint { .. }
            | ChangeSetOperation::DisconnectModuleEndpoint { .. }
            | ChangeSetOperation::AddSchematicWire { .. }
            | ChangeSetOperation::RemoveSchematicWire { .. }
            | ChangeSetOperation::UpdateSchematicWire { .. }
            | ChangeSetOperation::PatchModuleLayout { .. }
            | ChangeSetOperation::SetNetStyle { .. }
            | ChangeSetOperation::SetNoConnect { .. }
            | ChangeSetOperation::AddModuleComponent { .. }
            | ChangeSetOperation::RemoveModuleComponent { .. }
            | ChangeSetOperation::ConnectModuleComponentPin { .. }
            | ChangeSetOperation::SetModuleComponentPinNet { .. }
            | ChangeSetOperation::ReconnectModuleComponentPin { .. }
            | ChangeSetOperation::ReplaceModuleComponentPart { .. }
    )
}

/// `PatchModuleLayout` is presentation-only and must retain the hierarchy
/// netlist verbatim rather than rebuilding it from the flat compatibility view.
pub(super) fn requires_legacy_merge(operation: &ChangeSetOperation) -> bool {
    is_hierarchy_operation(operation)
        && !matches!(operation, ChangeSetOperation::PatchModuleLayout { .. })
}

/// Legacy projects begin with only the flat projection populated.  Hydrate an
/// empty top module once before a presentation patch, without round-tripping
/// an already-hierarchical netlist through that lossy projection.
pub(super) fn needs_legacy_hydration(schematic: &crate::Schematic) -> bool {
    !schematic.components.is_empty()
        && schematic
            .modules
            .get(&schematic.top_module_id)
            .is_some_and(|top| top.components.is_empty())
}

pub(super) fn apply_part_replacement(component: &mut Component, replacement: &ReplacePartPayload) {
    if let Some(value) = &replacement.value {
        component.value = value.clone();
    }
    if let Some(footprint_ref) = &replacement.footprint_ref {
        component.footprint_ref = Some(footprint_ref.clone());
    }
    if let Some(symbol_ref) = &replacement.symbol_ref {
        component.symbol_ref = Some(symbol_ref.clone());
    }
    if let Some(normalized_part) = &replacement.normalized_part {
        if component.value.is_empty() {
            component.value = normalized_part
                .mpn
                .clone()
                .unwrap_or_else(|| normalized_part.supplier_part_number.clone());
        }
        if component.footprint_ref.is_none() {
            component.footprint_ref = normalized_part.footprint_ref.clone();
        }
    }
}

pub(super) fn connect_module_component_pin(
    schematic: &mut crate::Schematic,
    module_id: &str,
    net_name: &str,
    component_id: &str,
    pin: &str,
    replace_existing: bool,
) -> Result<(), ChangeSetError> {
    let module = schematic
        .modules
        .get_mut(module_id)
        .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.to_string()))?;
    if !module
        .components
        .iter()
        .any(|component| component.id == component_id)
    {
        return Err(ChangeSetError::ComponentNotFound(component_id.to_string()));
    }
    let endpoint = NetEndpoint::ComponentPin {
        component_id: component_id.to_string(),
        pin: pin.to_string(),
    };
    if replace_existing {
        for net in &mut module.nets {
            if net.name != net_name {
                net.endpoints
                    .retain(|existing| !endpoint_matches(existing, &endpoint));
            }
        }
    }
    if !net_name.trim().is_empty() {
        if let Some(net) = module.nets.iter_mut().find(|net| net.name == net_name) {
            if !net
                .endpoints
                .iter()
                .any(|existing| endpoint_matches(existing, &endpoint))
            {
                net.endpoints.push(endpoint);
            }
        } else {
            module.nets.push(crate::HierarchicalNet {
                name: net_name.to_string(),
                endpoints: vec![endpoint],
            });
        }
    }
    module.nets.retain(|net| !net.endpoints.is_empty());
    Ok(())
}

pub(super) fn reconnect_module_component_pin(
    schematic: &mut crate::Schematic,
    module_id: &str,
    net_name: &str,
    old_component_id: &str,
    old_pin: &str,
    new_component_id: &str,
    new_pin: &str,
) -> Result<(), ChangeSetError> {
    let module = schematic
        .modules
        .get_mut(module_id)
        .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.to_string()))?;
    if !module
        .components
        .iter()
        .any(|component| component.id == new_component_id)
    {
        return Err(ChangeSetError::ComponentNotFound(
            new_component_id.to_string(),
        ));
    }
    let old_endpoint = NetEndpoint::ComponentPin {
        component_id: old_component_id.to_string(),
        pin: old_pin.to_string(),
    };
    let new_endpoint = NetEndpoint::ComponentPin {
        component_id: new_component_id.to_string(),
        pin: new_pin.to_string(),
    };
    let target_index = module
        .nets
        .iter()
        .position(|net| net.name == net_name)
        .ok_or_else(|| ChangeSetError::EndpointNotFound(format!("net {net_name}")))?;
    if !module.nets[target_index]
        .endpoints
        .iter()
        .any(|endpoint| endpoint_matches(endpoint, &old_endpoint))
    {
        return Err(ChangeSetError::EndpointNotFound(format!(
            "{module_id}:{net_name}:{old_component_id}:{old_pin}"
        )));
    }

    for net in &mut module.nets {
        net.endpoints
            .retain(|endpoint| !endpoint_matches(endpoint, &new_endpoint));
    }
    let target = &mut module.nets[target_index];
    target
        .endpoints
        .retain(|endpoint| !endpoint_matches(endpoint, &old_endpoint));
    target.endpoints.push(new_endpoint);
    module.nets.retain(|net| !net.endpoints.is_empty());
    Ok(())
}

pub(super) fn module_port_is_connected(
    schematic: &crate::Schematic,
    module_id: &str,
    port_id: &str,
) -> bool {
    schematic.modules.values().any(|module| {
        module.nets.iter().any(|net| {
            net.endpoints.iter().any(|endpoint| match endpoint {
                NetEndpoint::ModulePort {
                    port_id: endpoint_port_id,
                    ..
                } => module.id == module_id && endpoint_port_id == port_id,
                NetEndpoint::InstancePort {
                    instance_id,
                    port_id: endpoint_port_id,
                    ..
                } => module.instances.iter().any(|instance| {
                    instance.id == *instance_id
                        && instance.module_id == module_id
                        && endpoint_port_id == port_id
                }),
                NetEndpoint::ComponentPin { .. } => false,
            })
        })
    })
}

pub(super) fn validate_module_endpoint(
    schematic: &crate::Schematic,
    module_id: &str,
    endpoint: &NetEndpoint,
) -> Result<(), ChangeSetError> {
    let module = schematic
        .modules
        .get(module_id)
        .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.to_string()))?;
    match endpoint {
        NetEndpoint::ComponentPin { component_id, .. } => {
            if !module
                .components
                .iter()
                .any(|component| component.id == *component_id)
            {
                return Err(ChangeSetError::EndpointNotFound(component_id.clone()));
            }
        }
        NetEndpoint::ModulePort { port_id, selection } => {
            if !module.ports.iter().any(|port| port.id == *port_id) {
                return Err(ChangeSetError::PortNotFound {
                    module_id: module_id.to_string(),
                    port_id: port_id.clone(),
                });
            }
            let port = module
                .ports
                .iter()
                .find(|port| port.id == *port_id)
                .unwrap();
            selection
                .expand(port.width)
                .map_err(|error| ChangeSetError::EndpointNotFound(error.to_string()))?;
        }
        NetEndpoint::InstancePort {
            instance_id,
            port_id,
            selection,
        } => {
            let instance = module
                .instances
                .iter()
                .find(|instance| instance.id == *instance_id)
                .ok_or_else(|| ChangeSetError::EndpointNotFound(instance_id.clone()))?;
            let child = schematic
                .modules
                .get(&instance.module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(instance.module_id.clone()))?;
            if !child.ports.iter().any(|port| port.id == *port_id) {
                return Err(ChangeSetError::PortNotFound {
                    module_id: child.id.clone(),
                    port_id: port_id.clone(),
                });
            }
            let port = child.ports.iter().find(|port| port.id == *port_id).unwrap();
            selection
                .expand(port.width)
                .map_err(|error| ChangeSetError::EndpointNotFound(error.to_string()))?;
        }
    }
    Ok(())
}

pub(super) fn endpoint_matches(left: &NetEndpoint, right: &NetEndpoint) -> bool {
    match (left, right) {
        (
            NetEndpoint::ComponentPin {
                component_id: left_component,
                pin: left_pin,
            },
            NetEndpoint::ComponentPin {
                component_id: right_component,
                pin: right_pin,
            },
        ) => left_component == right_component && left_pin == right_pin,
        (
            NetEndpoint::InstancePort {
                instance_id: left_instance,
                port_id: left_port,
                selection: left_selection,
            },
            NetEndpoint::InstancePort {
                instance_id: right_instance,
                port_id: right_port,
                selection: right_selection,
            },
        ) => {
            left_instance == right_instance
                && left_port == right_port
                && left_selection == right_selection
        }
        (
            NetEndpoint::ModulePort {
                port_id: left_port,
                selection: left_selection,
            },
            NetEndpoint::ModulePort {
                port_id: right_port,
                selection: right_selection,
            },
        ) => left_port == right_port && left_selection == right_selection,
        _ => false,
    }
}

/// Human-readable form of an endpoint for error messages (not a canonical key).
pub(super) fn describe_endpoint(endpoint: &NetEndpoint) -> String {
    match endpoint {
        NetEndpoint::ComponentPin { component_id, pin } => {
            format!("component {component_id} pin {pin}")
        }
        NetEndpoint::ModulePort { port_id, selection } => {
            format!("module port {port_id} ({selection:?})")
        }
        NetEndpoint::InstancePort {
            instance_id,
            port_id,
            selection,
        } => format!("instance {instance_id} port {port_id} ({selection:?})"),
    }
}
