use super::apply::apply_changeset;
use super::schematic::{module_component_pin_net, part_replacement_payload};
use super::{ChangeSet, ChangeSetError, ChangeSetOperation, NetStyle};
use crate::model::{NetEndpoint, Project};

/// Build the ChangeSet that exactly reverses `changeset`, using the project
/// state *before* it was applied as the context for every operation's inverse.
///
/// Undo therefore runs through the same ChangeSet engine as every other edit:
/// the server keeps the applied ChangeSets in a history and replays the inverse
/// on undo, re-applies the original on redo. Operations whose inverse cannot be
/// expressed as ChangeSet operations (notably `ExtractModule`) return
/// `NotInvertible`; the history treats those as an undo boundary.
pub fn invert_change_set(
    before: &Project,
    changeset: &ChangeSet,
) -> Result<ChangeSet, ChangeSetError> {
    // Replay each operation against a clone of the pre-apply project so the
    // inverse is computed from the exact state that operation saw.
    let mut state = before.clone();
    let mut inverses: Vec<Vec<ChangeSetOperation>> = Vec::with_capacity(changeset.operations.len());
    for operation in &changeset.operations {
        inverses.push(invert_operation(&state, operation)?);
        let single = ChangeSet {
            id: String::new(),
            author: String::new(),
            operations: vec![operation.clone()],
            rationale: None,
            created_at: String::new(),
        };
        apply_changeset(&mut state, &single)?;
    }

    // A stack of operations inverts in reverse order.
    let mut operations = Vec::new();
    for inverse in inverses.into_iter().rev() {
        operations.extend(inverse);
    }
    Ok(ChangeSet {
        id: format!("inverse:{}", changeset.id),
        author: changeset.author.clone(),
        operations,
        rationale: Some(format!("inverse of {}", changeset.id)),
        created_at: changeset.created_at.clone(),
    })
}

/// The inverse of one operation, given the project state immediately before it
/// was applied.
fn invert_operation(
    before: &Project,
    operation: &ChangeSetOperation,
) -> Result<Vec<ChangeSetOperation>, ChangeSetError> {
    Ok(match operation {
        ChangeSetOperation::AddComponent { component } => {
            vec![ChangeSetOperation::RemoveComponent {
                component_id: component.id.clone(),
                occurrence: None,
            }]
        }
        ChangeSetOperation::ConnectNet { net_name: _, pin } => {
            // Detach from every net; empty nets are dropped, undoing a creation.
            vec![ChangeSetOperation::SetPinNet {
                net_name: String::new(),
                pin: pin.clone(),
            }]
        }
        ChangeSetOperation::SetPinNet { net_name: _, pin } => {
            let previous = before
                .schematic
                .nets
                .iter()
                .find(|net| net.pins.iter().any(|candidate| candidate == pin))
                .map(|net| net.name.clone())
                .unwrap_or_default();
            vec![ChangeSetOperation::SetPinNet {
                net_name: previous,
                pin: pin.clone(),
            }]
        }
        ChangeSetOperation::SetNoConnect {
            module_id,
            pin,
            no_connect: _,
        } => {
            let resolved = module_id
                .clone()
                .unwrap_or_else(|| before.schematic.top_module_id.clone());
            let was_marked = before
                .schematic
                .modules
                .get(&resolved)
                .is_some_and(|module| module.layout.no_connects.contains(pin));
            vec![ChangeSetOperation::SetNoConnect {
                module_id: module_id.clone(),
                pin: pin.clone(),
                no_connect: was_marked,
            }]
        }
        ChangeSetOperation::SetNetStyle {
            module_id,
            net_name,
            style: _,
        } => {
            let resolved = module_id
                .clone()
                .unwrap_or_else(|| before.schematic.top_module_id.clone());
            let was_label = before
                .schematic
                .modules
                .get(&resolved)
                .is_some_and(|module| module.layout.label_nets.contains(net_name));
            vec![ChangeSetOperation::SetNetStyle {
                module_id: module_id.clone(),
                net_name: net_name.clone(),
                style: if was_label {
                    NetStyle::Label
                } else {
                    NetStyle::Wire
                },
            }]
        }
        ChangeSetOperation::RemoveComponent {
            component_id,
            occurrence,
        } => {
            let index = if let Some(target_occurrence) = occurrence {
                let mut seen = 0usize;
                before
                    .schematic
                    .components
                    .iter()
                    .enumerate()
                    .find_map(|(index, component)| {
                        if component.id == *component_id {
                            if seen == *target_occurrence {
                                return Some(index);
                            }
                            seen += 1;
                        }
                        None
                    })
            } else {
                before
                    .schematic
                    .components
                    .iter()
                    .position(|component| component.id == *component_id)
            };
            let Some(index) = index else {
                return Err(ChangeSetError::ComponentNotFound(component_id.clone()));
            };
            vec![ChangeSetOperation::AddComponent {
                component: before.schematic.components[index].clone(),
            }]
        }
        ChangeSetOperation::ReplacePart {
            target_component_id,
            ..
        } => {
            let component = before
                .schematic
                .components
                .iter()
                .find(|candidate| candidate.id == *target_component_id)
                .ok_or_else(|| ChangeSetError::ComponentNotFound(target_component_id.clone()))?;
            vec![ChangeSetOperation::ReplacePart {
                target_component_id: target_component_id.clone(),
                replacement: part_replacement_payload(component),
            }]
        }
        ChangeSetOperation::AddModuleComponent {
            module_id,
            component,
        } => vec![ChangeSetOperation::RemoveModuleComponent {
            module_id: module_id.clone(),
            component_id: component.id.clone(),
        }],
        ChangeSetOperation::RemoveModuleComponent {
            module_id,
            component_id,
        } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            let component = module
                .components
                .iter()
                .find(|candidate| candidate.id == *component_id)
                .ok_or_else(|| ChangeSetError::ComponentNotFound(component_id.clone()))?;
            vec![ChangeSetOperation::AddModuleComponent {
                module_id: module_id.clone(),
                component: component.clone(),
            }]
        }
        ChangeSetOperation::ConnectModuleComponentPin {
            module_id,
            net_name,
            component_id,
            pin,
        } => vec![ChangeSetOperation::DisconnectModuleEndpoint {
            module_id: module_id.clone(),
            net_name: net_name.clone(),
            endpoint: NetEndpoint::ComponentPin {
                component_id: component_id.clone(),
                pin: pin.clone(),
            },
        }],
        ChangeSetOperation::SetModuleComponentPinNet {
            module_id,
            net_name: _,
            component_id,
            pin,
        } => {
            let previous =
                module_component_pin_net(before, module_id, component_id, pin).unwrap_or_default();
            vec![ChangeSetOperation::SetModuleComponentPinNet {
                module_id: module_id.clone(),
                net_name: previous,
                component_id: component_id.clone(),
                pin: pin.clone(),
            }]
        }
        ChangeSetOperation::ReconnectModuleComponentPin {
            module_id,
            net_name,
            old_component_id,
            old_pin,
            new_component_id,
            new_pin,
        } => vec![ChangeSetOperation::ReconnectModuleComponentPin {
            module_id: module_id.clone(),
            net_name: net_name.clone(),
            old_component_id: new_component_id.clone(),
            old_pin: new_pin.clone(),
            new_component_id: old_component_id.clone(),
            new_pin: old_pin.clone(),
        }],
        ChangeSetOperation::ReplaceModuleComponentPart {
            module_id,
            target_component_id,
            ..
        } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            let component = module
                .components
                .iter()
                .find(|candidate| candidate.id == *target_component_id)
                .ok_or_else(|| ChangeSetError::ComponentNotFound(target_component_id.clone()))?;
            vec![ChangeSetOperation::ReplaceModuleComponentPart {
                module_id: module_id.clone(),
                target_component_id: target_component_id.clone(),
                replacement: part_replacement_payload(component),
            }]
        }
        ChangeSetOperation::UpdateConstraint { rule } => {
            vec![ChangeSetOperation::RemoveConstraint { rule: rule.clone() }]
        }
        ChangeSetOperation::RemoveConstraint { rule } => {
            vec![ChangeSetOperation::UpdateConstraint { rule: rule.clone() }]
        }
        ChangeSetOperation::CreateModule { module } => {
            vec![ChangeSetOperation::RemoveModule {
                module_id: module.id.clone(),
            }]
        }
        ChangeSetOperation::RestoreModuleDefinition { module } => {
            let existing = before
                .schematic
                .modules
                .get(&module.id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module.id.clone()))?;
            vec![ChangeSetOperation::RestoreModuleDefinition {
                module: existing.clone(),
            }]
        }
        ChangeSetOperation::UpdateModule {
            module_id,
            name,
            description,
        } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            vec![ChangeSetOperation::UpdateModule {
                module_id: module_id.clone(),
                name: name.as_ref().map(|_| module.name.clone()),
                description: description.as_ref().map(|_| module.description.clone()),
            }]
        }
        ChangeSetOperation::RemoveModule { module_id } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            vec![ChangeSetOperation::CreateModule {
                module: module.clone(),
            }]
        }
        ChangeSetOperation::AddModulePort { module_id, port } => {
            vec![ChangeSetOperation::RemoveModulePort {
                module_id: module_id.clone(),
                port_id: port.id.clone(),
            }]
        }
        ChangeSetOperation::UpdateModulePort {
            module_id, port_id, ..
        } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            let port = module
                .ports
                .iter()
                .find(|candidate| candidate.id == *port_id)
                .ok_or_else(|| ChangeSetError::PortNotFound {
                    module_id: module_id.clone(),
                    port_id: port_id.clone(),
                })?;
            vec![ChangeSetOperation::UpdateModulePort {
                module_id: module_id.clone(),
                port_id: port_id.clone(),
                port: port.clone(),
            }]
        }
        ChangeSetOperation::RemoveModulePort { module_id, port_id } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            let port = module
                .ports
                .iter()
                .find(|candidate| candidate.id == *port_id)
                .ok_or_else(|| ChangeSetError::PortNotFound {
                    module_id: module_id.clone(),
                    port_id: port_id.clone(),
                })?;
            vec![ChangeSetOperation::AddModulePort {
                module_id: module_id.clone(),
                port: port.clone(),
            }]
        }
        ChangeSetOperation::InstantiateModule {
            parent_module_id,
            instance,
        } => vec![ChangeSetOperation::RemoveModuleInstance {
            parent_module_id: parent_module_id.clone(),
            instance_id: instance.id.clone(),
        }],
        ChangeSetOperation::RemoveModuleInstance {
            parent_module_id,
            instance_id,
        } => {
            let parent = before
                .schematic
                .modules
                .get(parent_module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(parent_module_id.clone()))?;
            let instance = parent
                .instances
                .iter()
                .find(|candidate| candidate.id == *instance_id)
                .ok_or_else(|| ChangeSetError::InstanceNotFound {
                    module_id: parent_module_id.clone(),
                    instance_id: instance_id.clone(),
                })?;
            vec![ChangeSetOperation::InstantiateModule {
                parent_module_id: parent_module_id.clone(),
                instance: instance.clone(),
            }]
        }
        ChangeSetOperation::AcceptModuleInstanceInterfaceVersion {
            parent_module_id,
            instance_id,
            ..
        } => {
            let parent = before
                .schematic
                .modules
                .get(parent_module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(parent_module_id.clone()))?;
            let instance = parent
                .instances
                .iter()
                .find(|candidate| candidate.id == *instance_id)
                .ok_or_else(|| ChangeSetError::InstanceNotFound {
                    module_id: parent_module_id.clone(),
                    instance_id: instance_id.clone(),
                })?;
            vec![ChangeSetOperation::AcceptModuleInstanceInterfaceVersion {
                parent_module_id: parent_module_id.clone(),
                instance_id: instance_id.clone(),
                expected_interface_version: instance.expected_interface_version,
            }]
        }
        ChangeSetOperation::ConnectModuleEndpoint {
            module_id,
            net_name,
            endpoint,
        } => vec![ChangeSetOperation::DisconnectModuleEndpoint {
            module_id: module_id.clone(),
            net_name: net_name.clone(),
            endpoint: endpoint.clone(),
        }],
        ChangeSetOperation::DisconnectModuleEndpoint {
            module_id,
            net_name,
            endpoint,
        } => vec![ChangeSetOperation::ConnectModuleEndpoint {
            module_id: module_id.clone(),
            net_name: net_name.clone(),
            endpoint: endpoint.clone(),
        }],
        ChangeSetOperation::AddSchematicWire { module_id, wire } => {
            vec![ChangeSetOperation::RemoveSchematicWire {
                module_id: module_id.clone(),
                wire_id: wire.id.clone(),
            }]
        }
        ChangeSetOperation::RemoveSchematicWire { module_id, wire_id } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            let wire = module
                .layout
                .wires
                .iter()
                .find(|wire| wire.id == *wire_id)
                .cloned()
                .ok_or_else(|| ChangeSetError::SchematicWireNotFound {
                    module_id: module_id.clone(),
                    wire_id: wire_id.clone(),
                })?;
            vec![ChangeSetOperation::AddSchematicWire {
                module_id: module_id.clone(),
                wire,
            }]
        }
        ChangeSetOperation::UpdateSchematicWire {
            module_id, wire_id, ..
        } => {
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            let wire = module
                .layout
                .wires
                .iter()
                .find(|wire| wire.id == *wire_id)
                .ok_or_else(|| ChangeSetError::SchematicWireNotFound {
                    module_id: module_id.clone(),
                    wire_id: wire_id.clone(),
                })?;
            vec![ChangeSetOperation::UpdateSchematicWire {
                module_id: module_id.clone(),
                wire_id: wire_id.clone(),
                points: wire.points.clone(),
            }]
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
            let module = before
                .schematic
                .modules
                .get(module_id)
                .ok_or_else(|| ChangeSetError::ModuleNotFound(module_id.clone()))?;
            vec![ChangeSetOperation::PatchModuleLayout {
                module_id: module_id.clone(),
                components: components
                    .as_ref()
                    .map(|_| module.layout.components.clone()),
                instances: instances.as_ref().map(|_| module.layout.instances.clone()),
                routes: routes.as_ref().map(|_| module.layout.routes.clone()),
                labels: labels.as_ref().map(|_| module.layout.labels.clone()),
                label_nets: label_nets
                    .as_ref()
                    .map(|_| module.layout.label_nets.clone()),
                label_mirrors: label_mirrors
                    .as_ref()
                    .map(|_| module.layout.label_mirrors.clone()),
                page: page.as_ref().map(|_| module.layout.page.clone()),
                wire_links: wire_links
                    .as_ref()
                    .map(|_| module.layout.wire_links.clone()),
                wires: wires.as_ref().map(|_| module.layout.wires.clone()),
                annotations: annotations
                    .as_ref()
                    .map(|_| module.layout.annotations.clone()),
            }]
        }
        ChangeSetOperation::ExtractModule { .. } => {
            return Err(ChangeSetError::NotInvertible("extract_module".to_string()));
        }
        // ── PCB board layout operations ──
        ChangeSetOperation::PlacePart { part } => {
            if let Some(existing) = before
                .board
                .parts
                .iter()
                .find(|candidate| candidate.id == part.id)
            {
                vec![ChangeSetOperation::PlacePart {
                    part: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveBoardPart {
                    part_id: part.id.clone(),
                }]
            }
        }
        ChangeSetOperation::MovePart { part_id, .. } => {
            let part = before
                .board
                .parts
                .iter()
                .find(|candidate| candidate.id == *part_id)
                .ok_or_else(|| ChangeSetError::BoardPartNotFound(part_id.clone()))?;
            vec![ChangeSetOperation::MovePart {
                part_id: part_id.clone(),
                x: Some(part.x),
                y: Some(part.y),
                rotation: Some(part.rotation),
                flipped: Some(part.flipped),
                layer: Some(part.layer.clone()),
            }]
        }
        ChangeSetOperation::RemoveBoardPart { part_id } => {
            let part = before
                .board
                .parts
                .iter()
                .find(|candidate| candidate.id == *part_id)
                .ok_or_else(|| ChangeSetError::BoardPartNotFound(part_id.clone()))?;
            vec![ChangeSetOperation::PlacePart { part: part.clone() }]
        }
        ChangeSetOperation::SetPartLock { part_id, .. } => {
            let part = before
                .board
                .parts
                .iter()
                .find(|candidate| candidate.id == *part_id)
                .ok_or_else(|| ChangeSetError::BoardPartNotFound(part_id.clone()))?;
            vec![ChangeSetOperation::SetPartLock {
                part_id: part_id.clone(),
                lock: part.lock.clone(),
            }]
        }
        ChangeSetOperation::AddTrace { trace } => {
            if let Some(existing) = before
                .board
                .traces
                .iter()
                .find(|candidate| candidate.id == trace.id)
            {
                vec![ChangeSetOperation::AddTrace {
                    trace: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveTrace {
                    trace_id: trace.id.clone(),
                }]
            }
        }
        ChangeSetOperation::RemoveTrace { trace_id } => {
            let trace = before
                .board
                .traces
                .iter()
                .find(|candidate| candidate.id == *trace_id)
                .ok_or_else(|| ChangeSetError::TraceNotFound(trace_id.clone()))?;
            vec![ChangeSetOperation::AddTrace {
                trace: trace.clone(),
            }]
        }
        ChangeSetOperation::AddVia { via } => {
            if let Some(existing) = before
                .board
                .vias
                .iter()
                .find(|candidate| candidate.id == via.id)
            {
                vec![ChangeSetOperation::AddVia {
                    via: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveVia {
                    via_id: via.id.clone(),
                }]
            }
        }
        ChangeSetOperation::RemoveVia { via_id } => {
            let via = before
                .board
                .vias
                .iter()
                .find(|candidate| candidate.id == *via_id)
                .ok_or_else(|| ChangeSetError::ViaNotFound(via_id.clone()))?;
            vec![ChangeSetOperation::AddVia { via: via.clone() }]
        }
        ChangeSetOperation::SetNetSetting { setting } => {
            if let Some(existing) = before
                .board
                .net_settings
                .iter()
                .find(|candidate| candidate.net_name == setting.net_name)
            {
                vec![ChangeSetOperation::SetNetSetting {
                    setting: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveNetSetting {
                    net_name: setting.net_name.clone(),
                }]
            }
        }
        ChangeSetOperation::RemoveNetSetting { net_name } => {
            return Err(ChangeSetError::NotInvertible(net_name.clone()));
        }
        ChangeSetOperation::SetDiffPairConstraint { constraint } => {
            if let Some(existing) = before
                .board
                .diff_pair_constraints
                .iter()
                .find(|item| item.id == constraint.id)
            {
                vec![ChangeSetOperation::SetDiffPairConstraint {
                    constraint: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveDiffPairConstraint {
                    constraint_id: constraint.id.clone(),
                }]
            }
        }
        ChangeSetOperation::RemoveDiffPairConstraint { constraint_id } => {
            let constraint = before
                .board
                .diff_pair_constraints
                .iter()
                .find(|item| item.id == *constraint_id)
                .ok_or_else(|| ChangeSetError::NotInvertible(constraint_id.clone()))?;
            vec![ChangeSetOperation::SetDiffPairConstraint {
                constraint: constraint.clone(),
            }]
        }
        ChangeSetOperation::AddBoardZone { zone } => {
            if let Some(existing) = before
                .board
                .zones
                .iter()
                .find(|candidate| candidate.id == zone.id)
            {
                vec![ChangeSetOperation::AddBoardZone {
                    zone: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveBoardZone {
                    zone_id: zone.id.clone(),
                }]
            }
        }
        ChangeSetOperation::RemoveBoardZone { zone_id } => {
            let zone = before
                .board
                .zones
                .iter()
                .find(|candidate| candidate.id == *zone_id)
                .ok_or_else(|| ChangeSetError::BoardZoneNotFound(zone_id.clone()))?;
            vec![ChangeSetOperation::AddBoardZone { zone: zone.clone() }]
        }
        ChangeSetOperation::SetBoardTerritory { territory } => {
            if let Some(existing) = before
                .board
                .territories
                .iter()
                .find(|candidate| candidate.path == territory.path)
            {
                vec![ChangeSetOperation::SetBoardTerritory {
                    territory: existing.clone(),
                }]
            } else {
                vec![ChangeSetOperation::RemoveBoardTerritory {
                    territory_path: territory.path.clone(),
                }]
            }
        }
        ChangeSetOperation::RemoveBoardTerritory { territory_path } => {
            let territory = before
                .board
                .territories
                .iter()
                .find(|candidate| candidate.path == *territory_path)
                .ok_or_else(|| ChangeSetError::BoardTerritoryNotFound(territory_path.clone()))?;
            vec![ChangeSetOperation::SetBoardTerritory {
                territory: territory.clone(),
            }]
        }
        ChangeSetOperation::SetDcAnalysisCases { .. } => {
            vec![ChangeSetOperation::SetDcAnalysisCases {
                cases: before.board.dc_analysis_cases.clone(),
            }]
        }
        ChangeSetOperation::SetCircuitSimulation { .. } => {
            vec![ChangeSetOperation::SetCircuitSimulation {
                settings: before.simulation.clone(),
            }]
        }
        ChangeSetOperation::SetSourcingPlan { .. } => {
            vec![ChangeSetOperation::SetSourcingPlan {
                plan: before.sourcing.clone(),
            }]
        }
        ChangeSetOperation::SetBoardLayerCount { .. } => {
            vec![ChangeSetOperation::SetBoardLayerCount {
                layer_count: before.board.layer_count,
            }]
        }
        ChangeSetOperation::AddBoardKeepout { keepout } => {
            match before.board.keepouts.iter().find(|k| k.id == keepout.id) {
                Some(existing) => vec![ChangeSetOperation::AddBoardKeepout {
                    keepout: existing.clone(),
                }],
                None => vec![ChangeSetOperation::RemoveBoardKeepout {
                    keepout_id: keepout.id.clone(),
                }],
            }
        }
        ChangeSetOperation::RemoveBoardKeepout { keepout_id } => {
            let keepout = before
                .board
                .keepouts
                .iter()
                .find(|k| k.id == *keepout_id)
                .ok_or_else(|| ChangeSetError::KeepoutNotFound(keepout_id.clone()))?;
            vec![ChangeSetOperation::AddBoardKeepout {
                keepout: keepout.clone(),
            }]
        }
        ChangeSetOperation::SetPlacementGroup { group } => {
            match before
                .board
                .placement_groups
                .iter()
                .find(|g| g.id == group.id)
            {
                Some(existing) => vec![ChangeSetOperation::SetPlacementGroup {
                    group: existing.clone(),
                }],
                None => vec![ChangeSetOperation::RemovePlacementGroup {
                    group_id: group.id.clone(),
                }],
            }
        }
        ChangeSetOperation::SetPowerPath { path } => {
            match before.board.power_paths.iter().find(|p| p.id == path.id) {
                Some(existing) => vec![ChangeSetOperation::SetPowerPath {
                    path: existing.clone(),
                }],
                None => vec![ChangeSetOperation::RemovePowerPath {
                    path_id: path.id.clone(),
                }],
            }
        }
        ChangeSetOperation::RemovePowerPath { path_id } => {
            let path = before
                .board
                .power_paths
                .iter()
                .find(|p| p.id == *path_id)
                .ok_or_else(|| ChangeSetError::PowerPathNotFound(path_id.clone()))?;
            vec![ChangeSetOperation::SetPowerPath { path: path.clone() }]
        }
        ChangeSetOperation::RemovePlacementGroup { group_id } => {
            let group = before
                .board
                .placement_groups
                .iter()
                .find(|g| g.id == *group_id)
                .ok_or_else(|| ChangeSetError::PlacementGroupNotFound(group_id.clone()))?;
            vec![ChangeSetOperation::SetPlacementGroup {
                group: group.clone(),
            }]
        }
        ChangeSetOperation::SetBoardSilkscreenPolicy { .. } => {
            vec![ChangeSetOperation::SetBoardSilkscreenPolicy {
                policy: before.board.silkscreen_policy.clone(),
            }]
        }
        ChangeSetOperation::SetBoardSoldermaskExpansion { .. } => {
            vec![ChangeSetOperation::SetBoardSoldermaskExpansion {
                expansion: before.board.soldermask_expansion,
            }]
        }
        ChangeSetOperation::SetPartSoldermaskExpansion { component_path, .. } => {
            vec![ChangeSetOperation::SetPartSoldermaskExpansion {
                component_path: component_path.clone(),
                expansion: before
                    .board
                    .part_soldermask_expansions
                    .get(component_path)
                    .map(|v| v.expansion),
            }]
        }
        ChangeSetOperation::SetBoardOutline { .. } => {
            let mut operations = vec![ChangeSetOperation::SetBoardOutline {
                outline: before.board.outline.clone(),
            }];
            operations.extend(
                before
                    .board
                    .traces
                    .iter()
                    .filter(|trace| trace.layer == "board_outline")
                    .map(|trace| ChangeSetOperation::AddTrace {
                        trace: trace.clone(),
                    }),
            );
            operations
        }
        ChangeSetOperation::SetProjectLibraryComponent { id, .. } => {
            vec![ChangeSetOperation::SetProjectLibraryComponent {
                id: id.clone(),
                component: before.library.components.get(id).cloned(),
            }]
        }
        ChangeSetOperation::SetProjectLibraryFootprint { id, .. } => {
            vec![ChangeSetOperation::SetProjectLibraryFootprint {
                id: id.clone(),
                footprint: before.library.footprints.get(id).cloned(),
            }]
        }
        ChangeSetOperation::SetProjectInfo { .. } => vec![ChangeSetOperation::SetProjectInfo {
            name:before.name.clone(),info:Box::new(before.info.clone()),
        }],
        ChangeSetOperation::SetColorSilk { .. } => vec![ChangeSetOperation::SetColorSilk {
            settings: before.board.color_silk.clone(),
        }],
        ChangeSetOperation::SetBoardArtworks { .. } => vec![ChangeSetOperation::SetBoardArtworks {
            artworks: before.board.artworks.clone(),
        }],
        ChangeSetOperation::SetBoardTexts { .. } => {
            vec![ChangeSetOperation::SetBoardTexts {
                texts: before.board.texts.clone(),
            }]
        }
        ChangeSetOperation::SetBoardMaskGraphics { .. } => {
            vec![ChangeSetOperation::SetBoardMaskGraphics {
                graphics: before.board.mask_graphics.clone(),
            }]
        }
    })
}
