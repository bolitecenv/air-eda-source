use super::board_validation::{
    lock_permits, locked_part_error, segment_segment_distance, validate_board_territory,
    validate_board_zone,
};
use super::schematic::{
    apply_part_replacement, connect_module_component_pin, describe_endpoint, endpoint_matches,
    is_hierarchy_operation, module_port_is_connected, needs_legacy_hydration,
    reconnect_module_component_pin, requires_legacy_merge, validate_module_endpoint,
    validate_schematic_wire,
};
use super::{ChangeSet, ChangeSetError, ChangeSetOperation, NetStyle};
use crate::apply_module_extraction;
use crate::model::{NetEndpoint, Project, SchematicPage};
use std::collections::BTreeSet;

pub fn apply_changeset(project: &mut Project, changeset: &ChangeSet) -> Result<(), ChangeSetError> {
    apply_changeset_with_previous(project, changeset).map(drop)
}

/// Apply atomically and transfer the replaced state to callers that keep undo history.
pub fn apply_changeset_with_previous(
    project: &mut Project,
    changeset: &ChangeSet,
) -> Result<Project, ChangeSetError> {
    let mut updated = project.clone();
    apply_changeset_in_place(&mut updated, changeset)?;
    if changeset.operations.iter().any(is_hierarchy_operation) {
        // Layout-only edits must not round-trip the temporary flat view: it
        // cannot represent every hierarchy endpoint, while a layout patch has
        // no electrical intent.
        if changeset.operations.iter().any(requires_legacy_merge)
            || needs_legacy_hydration(&updated.schematic)
        {
            updated.schematic.synchronize_top_module_from_legacy_view();
        }
        updated.schematic.synchronize_legacy_view_from_top();
    }
    Ok(std::mem::replace(project, updated))
}

fn apply_changeset_in_place(
    project: &mut Project,
    changeset: &ChangeSet,
) -> Result<(), ChangeSetError> {
    let existing_modules: BTreeSet<String> = project.schematic.modules.keys().cloned().collect();
    let mut changed_interfaces = BTreeSet::new();
    for operation in &changeset.operations {
        let hierarchy_operation = is_hierarchy_operation(operation);
        if requires_legacy_merge(operation) || needs_legacy_hydration(&project.schematic) {
            project.schematic.synchronize_top_module_from_legacy_view();
        }
        match operation {
            ChangeSetOperation::SetDcAnalysisCases { cases } => {
                crate::dc_model::validate_dc_analysis_cases(cases)
                    .map_err(ChangeSetError::InvalidDcAnalysis)?;
                project.board.dc_analysis_cases = cases.clone();
            }
            ChangeSetOperation::SetCircuitSimulation { settings } => {
                if let Some(settings) = settings {
                    crate::sim_model::validate_circuit_simulation(settings)
                        .map_err(ChangeSetError::InvalidCircuitSimulation)?;
                }
                project.simulation = settings.clone();
            }
            ChangeSetOperation::SetSourcingPlan { plan } => {
                if plan
                    .as_ref()
                    .is_some_and(|p| !(1..=100000).contains(&p.board_quantity))
                {
                    return Err(ChangeSetError::InvalidSourcingQuantity);
                }
                project.sourcing = plan.clone();
            }
            ChangeSetOperation::AddComponent { component } => {
                project.schematic.components.push(component.clone());
            }
            ChangeSetOperation::ConnectNet { net_name, pin } => {
                if let Some(net) = project
                    .schematic
                    .nets
                    .iter_mut()
                    .find(|net| net.name == *net_name)
                {
                    if !net.pins.iter().any(|existing_pin| existing_pin == pin) {
                        net.pins.push(pin.clone());
                    }
                } else {
                    project.schematic.nets.push(crate::model::Net {
                        name: net_name.clone(),
                        pins: vec![pin.clone()],
                    });
                }
            }
            ChangeSetOperation::SetPinNet { net_name, pin } => {
                for net in project.schematic.nets.iter_mut() {
                    if net.name != *net_name {
                        net.pins.retain(|existing| existing != pin);
                    }
                }
                if !net_name.trim().is_empty() {
                    if let Some(net) = project
                        .schematic
                        .nets
                        .iter_mut()
                        .find(|net| net.name == *net_name)
                    {
                        if !net.pins.iter().any(|existing| existing == pin) {
                            net.pins.push(pin.clone());
                        }
                    } else {
                        project.schematic.nets.push(crate::model::Net {
                            name: net_name.clone(),
                            pins: vec![pin.clone()],
                        });
                    }
                }
                project.schematic.nets.retain(|net| !net.pins.is_empty());
            }
            ChangeSetOperation::SetNetStyle {
                module_id,
                net_name,
                style,
            } => {
                let module_id = module_id
                    .clone()
                    .unwrap_or_else(|| project.schematic.top_module_id.clone());
                let module = project
                    .schematic
                    .modules
                    .get_mut(&module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                match style {
                    NetStyle::Label => {
                        module.layout.label_nets.insert(net_name.clone());
                    }
                    NetStyle::Wire => {
                        module.layout.label_nets.remove(net_name);
                    }
                }
            }
            ChangeSetOperation::SetNoConnect {
                module_id,
                pin,
                no_connect,
            } => {
                let module_id = module_id
                    .clone()
                    .unwrap_or_else(|| project.schematic.top_module_id.clone());
                let module = project
                    .schematic
                    .modules
                    .get_mut(&module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if *no_connect {
                    module.layout.no_connects.insert(pin.clone());
                } else {
                    module.layout.no_connects.remove(pin);
                }
            }
            ChangeSetOperation::RemoveComponent {
                component_id,
                occurrence,
            } => {
                let remove_index = if let Some(target_occurrence) = occurrence {
                    let mut seen = 0usize;
                    project.schematic.components.iter().enumerate().find_map(
                        |(index, component)| {
                            if component.id == *component_id {
                                if seen == *target_occurrence {
                                    return Some(index);
                                }
                                seen += 1;
                            }
                            None
                        },
                    )
                } else {
                    project
                        .schematic
                        .components
                        .iter()
                        .position(|component| component.id == *component_id)
                };

                let Some(index) = remove_index else {
                    return Err(ChangeSetError::ComponentNotFound(component_id.clone()));
                };

                project.schematic.components.remove(index);

                let pin_prefix = format!("{}:", component_id);
                for net in &mut project.schematic.nets {
                    net.pins.retain(|pin| !pin.starts_with(&pin_prefix));
                }
                project.schematic.nets.retain(|net| !net.pins.is_empty());
            }
            ChangeSetOperation::ReplacePart {
                target_component_id,
                replacement,
            } => {
                let Some(component) = project
                    .schematic
                    .components
                    .iter_mut()
                    .find(|component| component.id == *target_component_id)
                else {
                    return Err(ChangeSetError::ComponentNotFound(
                        target_component_id.clone(),
                    ));
                };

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
            ChangeSetOperation::AddModuleComponent {
                module_id,
                component,
            } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if module
                    .components
                    .iter()
                    .any(|existing| existing.id == component.id)
                {
                    return Err(ChangeSetError::ComponentAlreadyExists {
                        module_id: module_id.clone(),
                        component_id: component.id.clone(),
                    });
                }
                if module
                    .components
                    .iter()
                    .any(|existing| existing.refdes == component.refdes)
                {
                    return Err(ChangeSetError::ComponentRefdesAlreadyExists {
                        module_id: module_id.clone(),
                        refdes: component.refdes.clone(),
                    });
                }
                module.components.push(component.clone());
            }
            ChangeSetOperation::RemoveModuleComponent {
                module_id,
                component_id,
            } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                let before = module.components.len();
                module
                    .components
                    .retain(|component| component.id != *component_id);
                if module.components.len() == before {
                    return Err(ChangeSetError::ComponentNotFound(component_id.clone()));
                }
                for net in &mut module.nets {
                    net.endpoints.retain(|endpoint| {
                        !matches!(endpoint, NetEndpoint::ComponentPin { component_id: id, .. } if id == component_id)
                    });
                }
                module.nets.retain(|net| !net.endpoints.is_empty());
                module.layout.components.remove(component_id);
                if let Some(units) = module.layout.symbol_units.remove(component_id) {
                    for unit in units {
                        module.layout.components.remove(&crate::symbol_unit_key(
                            component_id,
                            &format!("unit-{unit}"),
                        ));
                    }
                }
            }
            ChangeSetOperation::ConnectModuleComponentPin {
                module_id,
                net_name,
                component_id,
                pin,
            } => connect_module_component_pin(
                &mut project.schematic,
                module_id,
                net_name,
                component_id,
                pin,
                false,
            )?,
            ChangeSetOperation::SetModuleComponentPinNet {
                module_id,
                net_name,
                component_id,
                pin,
            } => connect_module_component_pin(
                &mut project.schematic,
                module_id,
                net_name,
                component_id,
                pin,
                true,
            )?,
            ChangeSetOperation::ReconnectModuleComponentPin {
                module_id,
                net_name,
                old_component_id,
                old_pin,
                new_component_id,
                new_pin,
            } => reconnect_module_component_pin(
                &mut project.schematic,
                module_id,
                net_name,
                old_component_id,
                old_pin,
                new_component_id,
                new_pin,
            )?,
            ChangeSetOperation::ReplaceModuleComponentPart {
                module_id,
                target_component_id,
                replacement,
            } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                let component = module
                    .components
                    .iter_mut()
                    .find(|component| component.id == *target_component_id)
                    .ok_or_else(|| {
                        ChangeSetError::ComponentNotFound(target_component_id.clone())
                    })?;
                apply_part_replacement(component, replacement);
            }
            ChangeSetOperation::UpdateConstraint { rule } => {
                project.constraints.rules.push(rule.clone());
            }
            ChangeSetOperation::CreateModule { module } => {
                if project.schematic.modules.contains_key(&module.id) {
                    return Err(ChangeSetError::ModuleAlreadyExists(module.id.clone()));
                }
                let mut module = module.clone();
                if module.layout.page.is_none() {
                    // Callers construct the layout by hand and rarely think to set a
                    // page; fall back to the same A4 default a fresh project gets so
                    // a new sheet doesn't silently open borderless.
                    module.layout.page = Some(SchematicPage {
                        name: "A4".to_string(),
                        width_mm: 297.0,
                        height_mm: 210.0,
                    });
                }
                project.schematic.modules.insert(module.id.clone(), module);
            }
            ChangeSetOperation::RestoreModuleDefinition { module } => {
                let existing = project
                    .schematic
                    .modules
                    .get_mut(&module.id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module.id.clone()))?;
                *existing = module.clone();
            }
            ChangeSetOperation::UpdateModule {
                module_id,
                name,
                description,
            } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if let Some(name) = name {
                    module.name = name.clone();
                }
                if let Some(description) = description {
                    module.description = description.clone();
                }
            }
            ChangeSetOperation::RemoveModule { module_id } => {
                if *module_id == project.schematic.top_module_id {
                    return Err(ChangeSetError::TopModuleRemoval(module_id.clone()));
                }
                if !project.schematic.modules.contains_key(module_id) {
                    return Err(ChangeSetError::ModuleNotFound(module_id.clone()));
                }
                if project.schematic.modules.values().any(|module| {
                    module
                        .instances
                        .iter()
                        .any(|instance| instance.module_id == *module_id)
                }) {
                    return Err(ChangeSetError::ModuleInUse(module_id.clone()));
                }
                project.schematic.modules.remove(module_id);
            }
            ChangeSetOperation::AddModulePort { module_id, port } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if module.ports.iter().any(|existing| existing.id == port.id) {
                    return Err(ChangeSetError::PortInUse {
                        module_id: module_id.clone(),
                        port_id: port.id.clone(),
                    });
                }
                module.ports.push(port.clone());
                if existing_modules.contains(module_id) {
                    changed_interfaces.insert(module_id.clone());
                }
            }
            ChangeSetOperation::UpdateModulePort {
                module_id,
                port_id,
                port,
            } => {
                if !project.schematic.modules.contains_key(module_id) {
                    return Err(ChangeSetError::ModuleNotFound(module_id.clone()));
                }
                if module_port_is_connected(&project.schematic, module_id, port_id) {
                    return Err(ChangeSetError::PortInUse {
                        module_id: module_id.clone(),
                        port_id: port_id.clone(),
                    });
                }
                let module = project.schematic.modules.get_mut(module_id).unwrap();
                let existing = module
                    .ports
                    .iter_mut()
                    .find(|existing| existing.id == *port_id)
                    .ok_or_else(|| ChangeSetError::PortNotFound {
                        module_id: module_id.clone(),
                        port_id: port_id.clone(),
                    })?;
                *existing = port.clone();
                changed_interfaces.insert(module_id.clone());
            }
            ChangeSetOperation::RemoveModulePort { module_id, port_id } => {
                if !project.schematic.modules.contains_key(module_id) {
                    return Err(ChangeSetError::ModuleNotFound(module_id.clone()));
                }
                if module_port_is_connected(&project.schematic, module_id, port_id) {
                    return Err(ChangeSetError::PortInUse {
                        module_id: module_id.clone(),
                        port_id: port_id.clone(),
                    });
                }
                let module = project.schematic.modules.get_mut(module_id).unwrap();
                let before = module.ports.len();
                module.ports.retain(|port| port.id != *port_id);
                if module.ports.len() == before {
                    return Err(ChangeSetError::PortNotFound {
                        module_id: module_id.clone(),
                        port_id: port_id.clone(),
                    });
                }
                changed_interfaces.insert(module_id.clone());
            }
            ChangeSetOperation::InstantiateModule {
                parent_module_id,
                instance,
            } => {
                let child = project
                    .schematic
                    .modules
                    .get(&instance.module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(instance.module_id.clone()))?;
                let mut instance = instance.clone();
                if instance.expected_interface_version == 0 {
                    instance.expected_interface_version = child.interface_version;
                }
                let parent = project
                    .schematic
                    .modules
                    .get_mut(parent_module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(parent_module_id.clone()))?;
                parent.instances.push(instance);
            }
            ChangeSetOperation::RemoveModuleInstance {
                parent_module_id,
                instance_id,
            } => {
                let parent = project
                    .schematic
                    .modules
                    .get(parent_module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(parent_module_id.clone()))?;
                if !parent
                    .instances
                    .iter()
                    .any(|instance| instance.id == *instance_id)
                {
                    return Err(ChangeSetError::InstanceNotFound {
                        module_id: parent_module_id.clone(),
                        instance_id: instance_id.clone(),
                    });
                }
                if parent.nets.iter().any(|net| {
                    net.endpoints.iter().any(|endpoint| {
                        matches!(endpoint, NetEndpoint::InstancePort { instance_id: endpoint_instance_id, .. } if endpoint_instance_id == instance_id)
                    })
                }) {
                    return Err(ChangeSetError::InstanceInUse {
                        module_id: parent_module_id.clone(),
                        instance_id: instance_id.clone(),
                    });
                }
                project
                    .schematic
                    .modules
                    .get_mut(parent_module_id)
                    .unwrap()
                    .instances
                    .retain(|instance| instance.id != *instance_id);
            }
            ChangeSetOperation::AcceptModuleInstanceInterfaceVersion {
                parent_module_id,
                instance_id,
                expected_interface_version,
            } => {
                let parent = project
                    .schematic
                    .modules
                    .get_mut(parent_module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(parent_module_id.clone()))?;
                let instance = parent
                    .instances
                    .iter_mut()
                    .find(|instance| instance.id == *instance_id)
                    .ok_or_else(|| ChangeSetError::InstanceNotFound {
                        module_id: parent_module_id.clone(),
                        instance_id: instance_id.clone(),
                    })?;
                instance.expected_interface_version = *expected_interface_version;
            }
            ChangeSetOperation::ConnectModuleEndpoint {
                module_id,
                net_name,
                endpoint,
            } => {
                validate_module_endpoint(&project.schematic, module_id, endpoint)?;
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if let Some(net) = module.nets.iter_mut().find(|net| net.name == *net_name) {
                    if !net
                        .endpoints
                        .iter()
                        .any(|existing| endpoint_matches(existing, endpoint))
                    {
                        net.endpoints.push(endpoint.clone());
                    }
                } else {
                    module.nets.push(crate::HierarchicalNet {
                        name: net_name.clone(),
                        endpoints: vec![endpoint.clone()],
                    });
                }
            }
            ChangeSetOperation::DisconnectModuleEndpoint {
                module_id,
                net_name,
                endpoint,
            } => {
                validate_module_endpoint(&project.schematic, module_id, endpoint)?;
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                let target = module
                    .nets
                    .iter_mut()
                    .find(|net| net.name == *net_name)
                    .ok_or_else(|| ChangeSetError::EndpointNotFound(format!("net {net_name}")))?;
                let before = target.endpoints.len();
                target
                    .endpoints
                    .retain(|existing| !endpoint_matches(existing, endpoint));
                if target.endpoints.len() == before {
                    return Err(ChangeSetError::EndpointNotFound(format!(
                        "{module_id}:{net_name}:{}",
                        describe_endpoint(endpoint)
                    )));
                }
                // A net that lost its last endpoint no longer exists.
                module.nets.retain(|net| !net.endpoints.is_empty());
            }
            ChangeSetOperation::AddSchematicWire { module_id, wire } => {
                validate_schematic_wire(wire)?;
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if module
                    .layout
                    .wires
                    .iter()
                    .any(|existing| existing.id == wire.id)
                {
                    return Err(ChangeSetError::SchematicWireAlreadyExists {
                        module_id: module_id.clone(),
                        wire_id: wire.id.clone(),
                    });
                }
                module.layout.wires.push(wire.clone());
            }
            ChangeSetOperation::RemoveSchematicWire { module_id, wire_id } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                let Some(index) = module
                    .layout
                    .wires
                    .iter()
                    .position(|wire| wire.id == *wire_id)
                else {
                    return Err(ChangeSetError::SchematicWireNotFound {
                        module_id: module_id.clone(),
                        wire_id: wire_id.clone(),
                    });
                };
                module.layout.wires.remove(index);
            }
            ChangeSetOperation::UpdateSchematicWire {
                module_id,
                wire_id,
                points,
            } => {
                let candidate = crate::SchematicWire {
                    id: wire_id.clone(),
                    points: points.clone(),
                };
                validate_schematic_wire(&candidate)?;
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                let wire = module
                    .layout
                    .wires
                    .iter_mut()
                    .find(|wire| wire.id == *wire_id)
                    .ok_or_else(|| ChangeSetError::SchematicWireNotFound {
                        module_id: module_id.clone(),
                        wire_id: wire_id.clone(),
                    })?;
                wire.points = points.clone();
            }
            ChangeSetOperation::PatchModuleLayout {
                module_id,
                components,
                instances,
                routes,
                labels,
                label_nets,
                label_mirrors,
                page,
                annotations,
                wire_links,
                wires,
            } => {
                let module = project
                    .schematic
                    .modules
                    .get_mut(module_id)
                    .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
                if let Some(components) = components {
                    module.layout.components = components.clone();
                }
                if let Some(instances) = instances {
                    module.layout.instances = instances.clone();
                }
                if let Some(routes) = routes {
                    module.layout.routes = routes.clone();
                }
                if let Some(labels) = labels {
                    module.layout.labels = labels.clone();
                }
                if let Some(label_nets) = label_nets {
                    module.layout.label_nets = label_nets.clone();
                }
                if let Some(label_mirrors) = label_mirrors {
                    module.layout.label_mirrors = label_mirrors.clone();
                }
                if let Some(page) = page {
                    module.layout.page = page.clone();
                }
                if let Some(annotations) = annotations {
                    module.layout.annotations = annotations.clone();
                }
                if let Some(wire_links) = wire_links {
                    module.layout.wire_links = wire_links.clone();
                }
                if let Some(wires) = wires {
                    module.layout.wires = wires.clone();
                }
            }
            ChangeSetOperation::ExtractModule { request } => {
                apply_module_extraction(project, request)
                    .map_err(|error| ChangeSetError::ModuleExtraction(error.to_string()))?;
            }

            // ── PCB board layout operations ──
            ChangeSetOperation::PlacePart { part } => {
                if let Some(existing) = project
                    .board
                    .parts
                    .iter_mut()
                    .find(|candidate| candidate.id == part.id)
                {
                    let mut part = part.clone();
                    if existing.lock.is_some() {
                        if existing.footprint_ref != part.footprint_ref
                            || !lock_permits(
                                existing,
                                part.x,
                                part.y,
                                part.rotation,
                                part.flipped,
                                &part.layer,
                            )
                        {
                            return Err(locked_part_error(existing));
                        }
                        // Only set_part_lock releases a lock; a re-place that
                        // does not mention it keeps it.
                        if part.lock.is_none() {
                            part.lock = existing.lock.clone();
                        }
                    }
                    *existing = part;
                } else {
                    project.board.parts.push(part.clone());
                }
            }
            ChangeSetOperation::MovePart {
                part_id,
                x,
                y,
                rotation,
                flipped,
                layer,
            } => {
                let Some(part) = project
                    .board
                    .parts
                    .iter_mut()
                    .find(|candidate| candidate.id == *part_id)
                else {
                    return Err(ChangeSetError::BoardPartNotFound(part_id.clone()));
                };
                if part.lock.is_some()
                    && !lock_permits(
                        part,
                        x.unwrap_or(part.x),
                        y.unwrap_or(part.y),
                        rotation.unwrap_or(part.rotation),
                        flipped.unwrap_or(part.flipped),
                        layer.as_deref().unwrap_or(&part.layer),
                    )
                {
                    return Err(locked_part_error(part));
                }
                if let Some(value) = x {
                    part.x = *value;
                }
                if let Some(value) = y {
                    part.y = *value;
                }
                if let Some(value) = rotation {
                    part.rotation = *value;
                }
                if let Some(value) = flipped {
                    part.flipped = *value;
                }
                if let Some(value) = layer {
                    part.layer = value.clone();
                }
            }
            ChangeSetOperation::RemoveBoardPart { part_id } => {
                if let Some(part) = project
                    .board
                    .parts
                    .iter()
                    .find(|part| part.id == *part_id && part.lock.is_some())
                {
                    return Err(locked_part_error(part));
                }
                let before = project.board.parts.len();
                project.board.parts.retain(|part| part.id != *part_id);
                if project.board.parts.len() == before {
                    return Err(ChangeSetError::BoardPartNotFound(part_id.clone()));
                }
            }
            ChangeSetOperation::SetPartLock { part_id, lock } => {
                let Some(part) = project
                    .board
                    .parts
                    .iter_mut()
                    .find(|candidate| candidate.id == *part_id)
                else {
                    return Err(ChangeSetError::BoardPartNotFound(part_id.clone()));
                };
                let mut lock = lock.clone();
                if let Some(lock) = lock.as_mut() {
                    if lock
                        .tolerance_mm
                        .is_some_and(|mm| !mm.is_finite() || mm < 0.0)
                    {
                        return Err(ChangeSetError::InvalidPartLock(part.id.clone()));
                    }
                    if lock.tolerance_mm.is_some() && lock.anchor.is_none() {
                        lock.anchor = Some([part.x, part.y]);
                    }
                }
                part.lock = lock;
            }
            ChangeSetOperation::AddTrace { trace } => {
                if trace.layer == "board_outline" && project.board.outline.is_some() {
                    return Err(ChangeSetError::InvalidBoardOutline(
                        "Use the board outline tool to edit a native profile".into(),
                    ));
                }

                if project
                    .board
                    .copper_graphics
                    .iter()
                    .any(|g| g.id == trace.id)
                {
                    return Err(ChangeSetError::CopperGraphicIdReserved(trace.id.clone()));
                }
                // ── Copper collision guard ──
                // Reject a trace that would create a short with existing copper
                // on the same layer.  The agent that issued the change set is
                // expected to inspect the board render before adding traces;
                // this guard catches the common case where a long blind segment
                // clips an autorouted track.
                if let Some(ref net) = trace.net_name {
                    for existing in &project.board.traces {
                        if existing.id == trace.id || existing.layer != trace.layer {
                            continue;
                        }
                        if existing.net_name.as_deref() == Some(net.as_str()) {
                            continue; // same net — legal overlap
                        }
                        // This guard detects copper-body overlap only. Design
                        // clearance is checked separately by board DRC.
                        let body_radius = (trace.width + existing.width) / 2.0;
                        if copper_overlaps(trace, existing, body_radius) {
                            return Err(ChangeSetError::TraceOverlapsNet {
                                trace_id: trace.id.clone(),
                                layer: trace.layer.clone(),
                                conflict_net: existing.net_name.clone().unwrap_or_default(),
                            });
                        }
                    }
                }

                if let Some(existing) = project
                    .board
                    .traces
                    .iter_mut()
                    .find(|candidate| candidate.id == trace.id)
                {
                    *existing = trace.clone();
                } else {
                    project.board.traces.push(trace.clone());
                }
            }
            ChangeSetOperation::RemoveTrace { trace_id } => {
                let before = project.board.traces.len();
                project.board.traces.retain(|trace| trace.id != *trace_id);
                if project.board.traces.len() == before {
                    return Err(ChangeSetError::TraceNotFound(trace_id.clone()));
                }
            }
            ChangeSetOperation::AddVia { via } => {
                if project.board.copper_graphics.iter().any(|g| g.id == via.id) {
                    return Err(ChangeSetError::CopperGraphicIdReserved(via.id.clone()));
                }
                if let Some(existing) = project
                    .board
                    .vias
                    .iter_mut()
                    .find(|candidate| candidate.id == via.id)
                {
                    *existing = via.clone();
                } else {
                    project.board.vias.push(via.clone());
                }
            }
            ChangeSetOperation::RemoveVia { via_id } => {
                let before = project.board.vias.len();
                project.board.vias.retain(|via| via.id != *via_id);
                if project.board.vias.len() == before {
                    return Err(ChangeSetError::ViaNotFound(via_id.clone()));
                }
            }
            ChangeSetOperation::SetNetSetting { setting } => {
                let rules = &project.design_rules;
                if let Some(value) = setting.trace_width {
                    if value < rules.min_track_width {
                        return Err(ChangeSetError::NetSettingBelowMinimum {
                            net_name: setting.net_name.clone(),
                            field: "trace_width",
                            value,
                            minimum: rules.min_track_width,
                        });
                    }
                }
                if let Some(value) = setting.via_diameter {
                    if value < rules.min_via_diameter {
                        return Err(ChangeSetError::NetSettingBelowMinimum {
                            net_name: setting.net_name.clone(),
                            field: "via_diameter",
                            value,
                            minimum: rules.min_via_diameter,
                        });
                    }
                }
                if let Some(value) = setting.via_drill {
                    if value < rules.min_via_drill {
                        return Err(ChangeSetError::NetSettingBelowMinimum {
                            net_name: setting.net_name.clone(),
                            field: "via_drill",
                            value,
                            minimum: rules.min_via_drill,
                        });
                    }
                }
                if let Some(existing) = project
                    .board
                    .net_settings
                    .iter_mut()
                    .find(|candidate| candidate.net_name == setting.net_name)
                {
                    *existing = setting.clone();
                } else {
                    project.board.net_settings.push(setting.clone());
                }
            }
            ChangeSetOperation::RemoveConstraint { rule } => {
                if let Some(index) = project
                    .constraints
                    .rules
                    .iter()
                    .rposition(|candidate| candidate == rule)
                {
                    project.constraints.rules.remove(index);
                }
            }
            ChangeSetOperation::RemoveNetSetting { net_name } => {
                project
                    .board
                    .net_settings
                    .retain(|setting| setting.net_name != *net_name);
            }
            ChangeSetOperation::SetDiffPairConstraint { constraint } => {
                if constraint.id.trim().is_empty()
                    || constraint.plus_net.trim().is_empty()
                    || constraint.minus_net.trim().is_empty()
                    || constraint.plus_net == constraint.minus_net
                    || !constraint.spacing.is_finite()
                    || constraint.spacing < 0.0
                    || !constraint.max_skew.is_finite()
                    || constraint.max_skew < 0.0
                {
                    return Err(ChangeSetError::NotInvertible(
                        "invalid differential-pair constraint".to_string(),
                    ));
                }
                if let Some(existing) = project
                    .board
                    .diff_pair_constraints
                    .iter_mut()
                    .find(|item| item.id == constraint.id)
                {
                    *existing = constraint.clone();
                } else {
                    project.board.diff_pair_constraints.push(constraint.clone());
                }
            }
            ChangeSetOperation::RemoveDiffPairConstraint { constraint_id } => {
                project
                    .board
                    .diff_pair_constraints
                    .retain(|item| item.id != *constraint_id);
            }
            ChangeSetOperation::AddBoardZone { zone } => {
                validate_board_zone(zone, &project.board)?;
                if let Some(existing) = project
                    .board
                    .zones
                    .iter_mut()
                    .find(|candidate| candidate.id == zone.id)
                {
                    *existing = zone.clone();
                } else {
                    project.board.zones.push(zone.clone());
                }
            }
            ChangeSetOperation::RemoveBoardZone { zone_id } => {
                let before = project.board.zones.len();
                project.board.zones.retain(|zone| zone.id != *zone_id);
                if project.board.zones.len() == before {
                    return Err(ChangeSetError::BoardZoneNotFound(zone_id.clone()));
                }
            }
            ChangeSetOperation::SetBoardTerritory { territory } => {
                validate_board_territory(territory)?;
                if let Some(existing) = project
                    .board
                    .territories
                    .iter_mut()
                    .find(|candidate| candidate.path == territory.path)
                {
                    *existing = territory.clone();
                } else {
                    project.board.territories.push(territory.clone());
                }
            }
            ChangeSetOperation::RemoveBoardTerritory { territory_path } => {
                let before = project.board.territories.len();
                project
                    .board
                    .territories
                    .retain(|territory| territory.path != *territory_path);
                if project.board.territories.len() == before {
                    return Err(ChangeSetError::BoardTerritoryNotFound(
                        territory_path.clone(),
                    ));
                }
            }
            ChangeSetOperation::SetBoardLayerCount { layer_count } => {
                if !(2..=20).contains(layer_count) {
                    return Err(ChangeSetError::InvalidBoardLayerCount(*layer_count));
                }
                project.board.layer_count = *layer_count;
            }
            ChangeSetOperation::AddBoardKeepout { keepout } => {
                let invalid = |reason: &str| ChangeSetError::InvalidKeepout {
                    id: keepout.id.clone(),
                    reason: reason.to_string(),
                };
                if keepout.id.trim().is_empty() {
                    return Err(invalid("id is empty"));
                }
                if keepout.outline.len() < 3
                    || keepout
                        .outline
                        .iter()
                        .any(|p| !p[0].is_finite() || !p[1].is_finite())
                {
                    return Err(invalid("outline needs three or more finite points"));
                }
                if keepout.layers.is_empty()
                    || keepout.layers.iter().any(|l| !l.ends_with("_copper"))
                {
                    return Err(invalid("layers must name one or more copper layers"));
                }
                if let Some(height) = keepout.max_component_height_mm {
                    if !(height.is_finite() && height >= 0.0) {
                        return Err(invalid("max_component_height_mm must be a finite height of zero or more"));
                    }
                }
                if !(keepout.forbid_parts
                    || keepout.forbid_traces
                    || keepout.forbid_vias
                    || keepout.forbid_pours
                    || keepout.max_component_height_mm.is_some())
                {
                    return Err(invalid(
                        "forbids nothing; set at least one forbid_* flag or max_component_height_mm",
                    ));
                }
                match project
                    .board
                    .keepouts
                    .iter_mut()
                    .find(|k| k.id == keepout.id)
                {
                    Some(existing) => *existing = keepout.clone(),
                    None => project.board.keepouts.push(keepout.clone()),
                }
            }
            ChangeSetOperation::RemoveBoardKeepout { keepout_id } => {
                let before = project.board.keepouts.len();
                project.board.keepouts.retain(|k| k.id != *keepout_id);
                if project.board.keepouts.len() == before {
                    return Err(ChangeSetError::KeepoutNotFound(keepout_id.clone()));
                }
            }
            ChangeSetOperation::SetPlacementGroup { group } => {
                let invalid = |reason: String| ChangeSetError::InvalidPlacementGroup {
                    id: group.id.clone(),
                    reason,
                };
                if group.id.trim().is_empty() || group.part_ids.len() < 2 {
                    return Err(invalid("needs an id and two or more parts".into()));
                }
                if let Some(missing) = group
                    .part_ids
                    .iter()
                    .find(|id| !project.board.parts.iter().any(|part| part.id == **id))
                {
                    return Err(invalid(format!("part not on the board: {missing}")));
                }
                if group
                    .max_span_mm
                    .is_some_and(|mm| !mm.is_finite() || mm <= 0.0)
                {
                    return Err(invalid("max_span_mm must be positive".into()));
                }
                match project
                    .board
                    .placement_groups
                    .iter_mut()
                    .find(|g| g.id == group.id)
                {
                    Some(existing) => *existing = group.clone(),
                    None => project.board.placement_groups.push(group.clone()),
                }
            }
            ChangeSetOperation::SetPowerPath { path } => {
                let invalid = |reason: &str| ChangeSetError::InvalidPowerPath {
                    id: path.id.clone(),
                    reason: reason.to_string(),
                };
                if path.id.trim().is_empty() || path.nets.is_empty() {
                    return Err(invalid("needs an id and one or more nets"));
                }
                if !path.current_a.is_finite() || path.current_a <= 0.0 {
                    return Err(invalid("current_a must be positive"));
                }
                let positive = |value: Option<f64>| value.is_none_or(|v| v.is_finite() && v > 0.0);
                if !positive(path.outer_copper_oz)
                    || !positive(path.inner_copper_oz)
                    || !positive(path.max_temp_rise_c)
                    || !positive(path.max_drop_mv)
                {
                    return Err(invalid(
                        "copper weights, temperature rise and drop must be positive when given",
                    ));
                }
                if let Some(shunt) = &path.shunt {
                    if !project
                        .board
                        .parts
                        .iter()
                        .any(|part| part.id == shunt.part_id)
                    {
                        return Err(invalid("shunt part is not on the board"));
                    }
                    if shunt.sense_nets.len() != 2 {
                        return Err(invalid("a shunt has exactly two sense nets"));
                    }
                }
                match project
                    .board
                    .power_paths
                    .iter_mut()
                    .find(|p| p.id == path.id)
                {
                    Some(existing) => *existing = path.clone(),
                    None => project.board.power_paths.push(path.clone()),
                }
            }
            ChangeSetOperation::RemovePowerPath { path_id } => {
                let before = project.board.power_paths.len();
                project.board.power_paths.retain(|p| p.id != *path_id);
                if project.board.power_paths.len() == before {
                    return Err(ChangeSetError::PowerPathNotFound(path_id.clone()));
                }
            }
            ChangeSetOperation::RemovePlacementGroup { group_id } => {
                let before = project.board.placement_groups.len();
                project.board.placement_groups.retain(|g| g.id != *group_id);
                if project.board.placement_groups.len() == before {
                    return Err(ChangeSetError::PlacementGroupNotFound(group_id.clone()));
                }
            }
            ChangeSetOperation::SetBoardSilkscreenPolicy { policy } => {
                if policy.as_ref().is_some_and(|p| !p.is_valid()) {
                    return Err(ChangeSetError::InvalidSilkscreenPolicy);
                }
                project.board.silkscreen_policy = policy.clone();
            }
            ChangeSetOperation::SetBoardSoldermaskExpansion { expansion } => {
                if expansion.is_some_and(|v| !v.is_finite() || v < 0.0) {
                    return Err(ChangeSetError::InvalidSoldermaskExpansion);
                }
                project.board.soldermask_expansion = *expansion;
            }
            ChangeSetOperation::SetPartSoldermaskExpansion {
                component_path,
                expansion,
            } => {
                if expansion.is_some_and(|v| !v.is_finite() || v < 0.0) {
                    return Err(ChangeSetError::InvalidSoldermaskExpansion);
                }
                if let Some(value) = expansion {
                    let matches: Vec<_> = project
                        .board
                        .parts
                        .iter()
                        .filter(|part| {
                            part.component_path
                                .as_ref()
                                .is_some_and(|p| p.to_string() == *component_path)
                        })
                        .collect();
                    if matches.len() != 1 {
                        return Err(ChangeSetError::BoardPartNotFound(component_path.clone()));
                    }
                    project.board.part_soldermask_expansions.insert(
                        component_path.clone(),
                        crate::model::PartSoldermaskExpansion {
                            expansion: *value,
                            footprint_ref: matches[0].footprint_ref.clone(),
                        },
                    );
                } else {
                    project
                        .board
                        .part_soldermask_expansions
                        .remove(component_path);
                }
            }
            ChangeSetOperation::SetProjectLibraryComponent { id, component } => {
                if id.is_empty()
                    || id.contains(['/', '\\'])
                    || id.contains("..")
                    || component.as_ref().is_some_and(|record| {
                        !record.is_object()
                            || record["id"].as_str() != Some(id.as_str())
                            || !record["symbol"].is_object()
                    })
                {
                    return Err(ChangeSetError::InvalidLibraryComponent(id.clone()));
                }
                if let Some(record) = component {
                    project
                        .library
                        .components
                        .insert(id.clone(), record.clone());
                } else {
                    project.library.components.remove(id);
                }
            }
            ChangeSetOperation::SetProjectLibraryFootprint { id, footprint } => {
                let invalid = |reason| ChangeSetError::InvalidLibraryFootprint { id: id.clone(), reason };
                if id.is_empty() || id.contains(['/', '\\']) || id.contains("..") {
                    return Err(invalid("the id must be a non-empty library reference without path separators"));
                }
                match footprint {
                    Some(record) => {
                        if !record.is_object() || record["ref"].as_str() != Some(id.as_str()) {
                            return Err(invalid("the record must be an object whose ref equals the id"));
                        }
                        if !record["pads"].as_array().is_some_and(|pads| !pads.is_empty()) {
                            return Err(invalid("the footprint needs at least one pad"));
                        }
                        project.library.footprints.insert(id.clone(), record.clone());
                    }
                    None => {
                        let in_schematic = project.schematic.modules.values().flat_map(|m| &m.components).chain(&project.schematic.components)
                            .any(|c| c.footprint_ref.as_deref() == Some(id.as_str()));
                        let on_board = project.board.parts.iter().any(|p| p.footprint_ref == *id);
                        if in_schematic || on_board {
                            return Err(invalid("a component or board part still uses this footprint"));
                        }
                        project.library.footprints.remove(id);
                    }
                }
            }
            ChangeSetOperation::SetBoardOutline { outline } => {
                if let Some(outline) = outline {
                    outline
                        .validate()
                        .map_err(ChangeSetError::InvalidBoardOutline)?;
                }
                project
                    .board
                    .traces
                    .retain(|trace| trace.layer != "board_outline");
                project.board.outline = outline.clone();
            }
            ChangeSetOperation::SetProjectInfo { name,info } => {
                if name.trim().is_empty() || name.chars().count()>120 || name.chars().any(char::is_control) {
                    return Err(ChangeSetError::InvalidProjectInfo("Use a name of 1–120 characters"));
                }
                info.validate().map_err(ChangeSetError::InvalidProjectInfo)?;
                project.name=name.clone();
                project.info=info.as_ref().clone();
            }
            ChangeSetOperation::SetColorSilk { settings } => {
                if settings.as_ref().is_some_and(|s| !s.valid()) {
                    return Err(ChangeSetError::InvalidColorSilk);
                }
                project.board.color_silk = settings.clone();
            }
            ChangeSetOperation::SetBoardArtworks { artworks } => {
                let mut ids = BTreeSet::new();
                for a in artworks {
                    if !a.valid() || !ids.insert(&a.id) {
                        return Err(ChangeSetError::InvalidBoardText { id:a.id.clone(), reason:"Invalid artwork or duplicate ID" });
                    }
                }
                project.board.artworks = artworks.clone();
            }
            ChangeSetOperation::SetBoardTexts { texts } => {
                let mut ids = BTreeSet::new();
                for text in texts {
                    let invalid = |reason| ChangeSetError::InvalidBoardText {
                        id: text.id.clone(),
                        reason,
                    };
                    if text.id.trim().is_empty() || !ids.insert(&text.id) {
                        return Err(invalid("IDs must be nonempty and unique"));
                    }
                    // Preserve untouched imported text byte-for-byte, including
                    // hidden source fields whose zero size may be intentional.
                    if project.board.texts.iter().any(|old| old == text) {
                        continue;
                    }
                    if !matches!(
                        text.layer.as_str(),
                        "front_silkscreen"
                            | "back_silkscreen"
                            | "front_fab"
                            | "back_fab"
                            | "user_comments"
                            | "user_drawings"
                            | "front_mask"
                            | "back_mask"
                    ) || text
                        .position
                        .iter()
                        .chain(text.size.iter())
                        .chain([&text.rotation, &text.thickness])
                        .any(|v| !v.is_finite())
                        || text.size.iter().any(|v| *v <= 0.)
                        || text.thickness <= 0.
                        || (!text.hidden
                            && !text.shown_text.trim().is_empty()
                            && text.strokes.is_empty())
                        || text.strokes.iter().any(|s| {
                            !s.width.is_finite()
                                || s.width <= 0.
                                || s.points.len() < 2
                                || s.points.iter().flatten().any(|p| !p.is_finite())
                        })
                    {
                        return Err(invalid(
                            "requires a supported artwork layer and finite, nonempty text vectors",
                        ));
                    }
                    if text
                        .owner_part_id
                        .as_ref()
                        .is_some_and(|id| !project.board.parts.iter().any(|p| &p.id == id))
                    {
                        return Err(invalid("owner part does not exist"));
                    }
                }
                project.board.texts = texts.clone();
            }
            ChangeSetOperation::SetBoardMaskGraphics { graphics } => {
                let mut ids = BTreeSet::new();
                for g in graphics {
                    let invalid = |reason| ChangeSetError::InvalidMaskGraphic {
                        id: g.id.clone(),
                        reason,
                    };
                    if g.id.trim().is_empty() || !ids.insert(&g.id) {
                        return Err(invalid("IDs must be nonempty and unique"));
                    }
                    if !matches!(g.side.as_str(), "front" | "back")
                        || g.points.len() < if g.filled { 3 } else { 2 }
                        || g.points.iter().flatten().any(|v| !v.is_finite())
                        || !g.width.is_finite()
                        || g.width < 0.
                        || (!g.filled && g.width <= 0.)
                    {
                        return Err(invalid(
                            "requires finite points, a board side and valid polygon/stroke width",
                        ));
                    }
                    if g.owner_part_id
                        .as_ref()
                        .is_some_and(|id| !project.board.parts.iter().any(|p| &p.id == id))
                    {
                        return Err(invalid("owner part does not exist"));
                    }
                }
                project.board.mask_graphics = graphics.clone();
            }
        }
        if hierarchy_operation {
            project.schematic.synchronize_legacy_view_from_top();
        }
    }

    for module_id in changed_interfaces {
        let module = project.schematic.modules.get_mut(&module_id).unwrap();
        module.interface_version = module.interface_version.saturating_add(1).max(1);
    }

    Ok(())
}

// The sagitta encloses the sweep relative to the endpoint box. Avoid
// allocating temporary chords for distant copper or straight traces.
fn copper_overlaps(a: &crate::BoardTrace, b: &crate::BoardTrace, radius: f64) -> bool {
    let sag = |t: &crate::BoardTrace| t.bulge.abs() * (t.x2-t.x1).hypot(t.y2-t.y1) * 0.5;
    let reach = radius + sag(a) + sag(b);
    if a.x1.min(a.x2) - reach >= b.x1.max(b.x2)
        || a.x1.max(a.x2) + reach <= b.x1.min(b.x2)
        || a.y1.min(a.y2) - reach >= b.y1.max(b.y2)
        || a.y1.max(a.y2) + reach <= b.y1.min(b.y2)
    {
        return false;
    }
    if a.bulge != 0. {
        return a.chords().iter().any(|s| copper_overlaps(s, b, radius));
    }
    if b.bulge != 0. {
        return b.chords().iter().any(|s| copper_overlaps(a, s, radius));
    }
    segment_segment_distance((a.x1, a.y1), (a.x2, a.y2), (b.x1, b.y1), (b.x2, b.y2)) < radius
}
