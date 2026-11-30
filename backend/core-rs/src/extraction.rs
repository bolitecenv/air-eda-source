use crate::{
    HierarchicalNet, ModuleInstance, ModuleInstancePlacement, ModulePort, NetEndpoint,
    PortDirection, Project, SchematicModule, SignalType,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleExtractionRequest {
    pub parent_module_id: String,
    pub component_ids: Vec<String>,
    pub module_id: String,
    pub module_name: String,
    pub instance_id: String,
    pub instance_refdes: String,
    /// Exact source and request fingerprint returned by the API preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_fingerprint: Option<String>,
    /// Optional reviewed boundary types, keyed by the original net name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub port_types: BTreeMap<String, ExtractionPortType>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionPortType {
    pub direction: PortDirection,
    pub signal_type: SignalType,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleExtractionPreview {
    pub selected_components: Vec<String>,
    pub internal_nets: Vec<String>,
    pub boundary_nets: Vec<BoundaryNetPreview>,
    pub parent_instance: ParentInstancePreview,
    pub validation_issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoundaryNetPreview {
    pub name: String,
    pub port: ModulePort,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParentInstancePreview {
    pub id: String,
    pub refdes: String,
    pub module_id: String,
}

#[derive(Debug, Error)]
pub enum ModuleExtractionError {
    #[error("parent module not found: {0}")]
    ParentNotFound(String),
    #[error("select at least one component")]
    EmptySelection,
    #[error("component not found in parent module: {0}")]
    ComponentNotFound(String),
    #[error("module already exists: {0}")]
    ModuleExists(String),
    #[error("module id cannot equal the parent module id")]
    RecursiveModule,
    #[error("module id, instance id, and instance refdes are required")]
    MissingIdentifier,
    #[error("duplicate module instance id or refdes in parent module")]
    DuplicateInstance,
    #[error("module extraction cannot yet preserve drawn wires or net labels; create the hierarchy before drawing connections, or keep this circuit on its current sheet")]
    DrawnConnectivityUnsupported,
    #[error("extraction would leave an invalid hierarchy: {0}")]
    InvalidHierarchy(String),
}

#[derive(Debug, Clone)]
struct PlannedExtraction {
    child: SchematicModule,
    instance: ModuleInstance,
    parent_nets: Vec<HierarchicalNet>,
    child_layout_components: BTreeMap<String, crate::SymbolPlacement>,
    child_routes: BTreeMap<String, crate::WireRoute>,
    instance_placement: ModuleInstancePlacement,
}

pub fn preview_module_extraction(
    project: &Project,
    request: &ModuleExtractionRequest,
) -> Result<ModuleExtractionPreview, ModuleExtractionError> {
    preview_structure(project, request, false)
}

/// For the API's geometry-aware planner only. This is not an applicable edit:
/// the caller must migrate drawing geometry and validate the complete candidate.
pub fn preview_module_extraction_structure(
    project: &Project,
    request: &ModuleExtractionRequest,
) -> Result<ModuleExtractionPreview, ModuleExtractionError> {
    preview_structure(project, request, true)
}

fn preview_structure(project: &Project, request: &ModuleExtractionRequest, geometry_planner: bool)
    -> Result<ModuleExtractionPreview, ModuleExtractionError> {
    let plan = plan(project, request, geometry_planner)?;
    let parent = project
        .schematic
        .modules
        .get(&request.parent_module_id)
        .ok_or_else(|| ModuleExtractionError::ParentNotFound(request.parent_module_id.clone()))?;
    let selected: BTreeSet<_> = request.component_ids.iter().cloned().collect();
    let internal_nets = parent
        .nets
        .iter()
        .filter(|net| is_internal(net, &selected))
        .map(|net| net.name.clone())
        .collect();
    let boundary_nets = plan
        .child
        .nets
        .iter()
        .filter_map(|net| {
            net.endpoints.iter().find_map(|endpoint| match endpoint {
                NetEndpoint::ModulePort { port_id, .. } => plan
                    .child
                    .ports
                    .iter()
                    .find(|port| port.id == *port_id)
                    .cloned()
                    .map(|port| BoundaryNetPreview {
                        name: net.name.clone(),
                        port,
                    }),
                _ => None,
            })
        })
        .collect();
    Ok(ModuleExtractionPreview {
        selected_components: plan
            .child
            .components
            .iter()
            .map(|component| component.id.clone())
            .collect(),
        internal_nets,
        boundary_nets,
        parent_instance: ParentInstancePreview {
            id: plan.instance.id,
            refdes: plan.instance.refdes,
            module_id: plan.instance.module_id,
        },
        validation_issues: vec![],
    })
}

pub fn apply_module_extraction(
    project: &mut Project,
    request: &ModuleExtractionRequest,
) -> Result<(), ModuleExtractionError> {
    let mut updated = project.clone();
    apply_module_extraction_in_place(&mut updated, request, false)?;
    *project = updated;
    Ok(())
}

/// Clone-only intermediate for the geometry-aware API planner. Never persist
/// this intermediate: its drawing and PCB identities still need migration.
pub fn module_extraction_structure_candidate(
    project: &Project,
    request: &ModuleExtractionRequest,
) -> Result<Project, ModuleExtractionError> {
    let mut candidate = project.clone();
    apply_module_extraction_in_place(&mut candidate, request, true)?;
    candidate.schematic.synchronize_legacy_view_from_top();
    Ok(candidate)
}

fn apply_module_extraction_in_place(
    project: &mut Project,
    request: &ModuleExtractionRequest,
    geometry_planner: bool,
) -> Result<(), ModuleExtractionError> {
    let plan = plan(project, request, geometry_planner)?;
    let selected: BTreeSet<_> = request.component_ids.iter().cloned().collect();
    let parent = project
        .schematic
        .modules
        .get_mut(&request.parent_module_id)
        .ok_or_else(|| ModuleExtractionError::ParentNotFound(request.parent_module_id.clone()))?;
    parent
        .components
        .retain(|component| !selected.contains(&component.id));
    let mut moved_units=BTreeMap::new();
    for component_id in &selected {
        parent.layout.components.remove(component_id);
        if let Some(units)=parent.layout.symbol_units.remove(component_id) {
            for unit in &units {parent.layout.components.remove(&crate::symbol_unit_key(component_id,&format!("unit-{unit}")));}
            moved_units.insert(component_id.clone(),units);
        }
    }
    // A no-connect flag belongs to the pin, so it goes where the part goes.
    let (moved_no_connects, kept_no_connects): (BTreeSet<String>, BTreeSet<String>) = parent
        .layout
        .no_connects
        .iter()
        .cloned()
        .partition(|pin| {
            pin.split_once(':')
                .is_some_and(|(component_id, _)| selected.contains(component_id))
        });
    parent.layout.no_connects = kept_no_connects;
    parent.nets = plan.parent_nets;
    parent.instances.push(plan.instance.clone());
    parent
        .layout
        .instances
        .insert(plan.instance.id.clone(), plan.instance_placement);

    let mut child = plan.child;
    child.layout.components = plan.child_layout_components;
    child.layout.symbol_units = moved_units;
    child.layout.routes = plan.child_routes;
    child.layout.no_connects = moved_no_connects;
    project.schematic.modules.insert(child.id.clone(), child);

    let report = crate::run_hierarchy_validation(&project.schematic);
    if let Some(issue) = report.issues.iter().find(|issue| {
        matches!(
            issue.code.as_str(),
            "HIER_DANGLING_ENDPOINT" | "HIER_RECURSIVE_INSTANCE"
        )
    }) {
        return Err(ModuleExtractionError::InvalidHierarchy(
            issue.message.clone(),
        ));
    }
    Ok(())
}

fn plan(
    project: &Project,
    request: &ModuleExtractionRequest,
    geometry_planner: bool,
) -> Result<PlannedExtraction, ModuleExtractionError> {
    if request.component_ids.is_empty() {
        return Err(ModuleExtractionError::EmptySelection);
    }
    if [
        &request.module_id,
        &request.module_name,
        &request.instance_id,
        &request.instance_refdes,
    ]
    .iter()
    .any(|value| value.trim().is_empty())
    {
        return Err(ModuleExtractionError::MissingIdentifier);
    }
    if request.module_id == request.parent_module_id {
        return Err(ModuleExtractionError::RecursiveModule);
    }
    if project.schematic.modules.contains_key(&request.module_id) {
        return Err(ModuleExtractionError::ModuleExists(
            request.module_id.clone(),
        ));
    }
    let parent = project
        .schematic
        .modules
        .get(&request.parent_module_id)
        .ok_or_else(|| ModuleExtractionError::ParentNotFound(request.parent_module_id.clone()))?;
    let selected: BTreeSet<_> = request.component_ids.iter().cloned().collect();
    if selected.len() != request.component_ids.len()
        || selected.iter().any(|id| {
            !parent
                .components
                .iter()
                .any(|component| &component.id == id)
        })
    {
        return Err(ModuleExtractionError::ComponentNotFound(
            request
                .component_ids
                .iter()
                .find(|id| {
                    !parent
                        .components
                        .iter()
                        .any(|component| component.id == **id)
                })
                .cloned()
                .unwrap_or_else(|| "duplicate component id".to_string()),
        ));
    }
    if parent.instances.iter().any(|instance| {
        instance.id == request.instance_id || instance.refdes == request.instance_refdes
    }) {
        return Err(ModuleExtractionError::DuplicateInstance);
    }

    // The extraction planner moves logical endpoints and symbol placements,
    // but does not remap geometric wires/labels to the new instance terminals.
    // Leaving those figures on the parent lets the API's geometry solver drop
    // boundary connections or attach stale labels to unrelated pins. Reject
    // both preview and apply until that geometric migration is implemented.
    if !geometry_planner && (!parent.layout.wires.is_empty()
        || !parent.layout.labels.is_empty()
        || !parent.layout.label_nets.is_empty()
        || !parent.layout.wire_links.is_empty()
        || !parent.layout.routes.is_empty())
    {
        return Err(ModuleExtractionError::DrawnConnectivityUnsupported);
    }

    let mut used_port_ids = BTreeSet::new();
    let mut used_port_names = BTreeSet::new();
    let mut ports = vec![];
    let mut child_nets = vec![];
    let mut parent_nets = vec![];
    for net in &parent.nets {
        let selected_endpoints: Vec<_> = net
            .endpoints
            .iter()
            .filter(|endpoint| matches!(endpoint, NetEndpoint::ComponentPin { component_id, .. } if selected.contains(component_id)))
            .cloned()
            .collect();
        if selected_endpoints.is_empty() {
            parent_nets.push(net.clone());
        } else if is_internal(net, &selected) {
            child_nets.push(net.clone());
        } else {
            let mut port = generated_port(&net.name, &mut used_port_ids, &mut used_port_names);
            if let Some(reviewed) = request.port_types.get(&net.name) {
                port.direction = reviewed.direction.clone();
                port.signal_type = reviewed.signal_type.clone();
            }
            let mut child_endpoints = selected_endpoints;
            child_endpoints.push(NetEndpoint::ModulePort {
                port_id: port.id.clone(),
                selection: Default::default(),
            });
            child_nets.push(HierarchicalNet {
                name: net.name.clone(),
                endpoints: child_endpoints,
            });
            let mut parent_endpoints: Vec<_> = net.endpoints.iter().filter(|endpoint| {
                !matches!(endpoint, NetEndpoint::ComponentPin { component_id, .. } if selected.contains(component_id))
            }).cloned().collect();
            parent_endpoints.push(NetEndpoint::InstancePort {
                instance_id: request.instance_id.clone(),
                port_id: port.id.clone(),
                selection: Default::default(),
            });
            parent_nets.push(HierarchicalNet {
                name: net.name.clone(),
                endpoints: parent_endpoints,
            });
            ports.push(port);
        }
    }
    let components = parent
        .components
        .iter()
        .filter(|component| selected.contains(&component.id))
        .cloned()
        .collect();
    let child_layout_components = parent
        .layout
        .components
        .iter()
        .filter(|(id, _)| selected.contains(*id) || selected.iter().any(|component_id|parent.layout.symbol_units.get(component_id).is_some_and(|units|units.iter().any(|unit|**id==crate::symbol_unit_key(component_id,&format!("unit-{unit}"))))))
        .map(|(id, placement)| (id.clone(), placement.clone()))
        .collect();
    let internal_net_names: BTreeSet<_> = parent
        .nets
        .iter()
        .filter(|net| is_internal(net, &selected))
        .map(|net| net.name.clone())
        .collect();
    let child_routes = parent
        .layout
        .routes
        .iter()
        .filter(|(name, _)| internal_net_names.contains(*name))
        .map(|(name, route)| (name.clone(), route.clone()))
        .collect();
    let placement = average_placement(&parent.layout.components, &selected);
    if request.port_types.keys().any(|name| !child_nets.iter().any(|net| {
        &net.name == name && net.endpoints.iter().any(|endpoint| matches!(endpoint, NetEndpoint::ModulePort { .. }))
    })) {
        return Err(ModuleExtractionError::InvalidHierarchy("port_types must name boundary nets".into()));
    }
    Ok(PlannedExtraction {
        child: SchematicModule {
            id: request.module_id.clone(),
            name: request.module_name.clone(),
            interface_version: 1,
            description: None,
            ports,
            components,
            instances: vec![],
            nets: child_nets,
            layout: Default::default(),
        },
        instance: ModuleInstance {
            id: request.instance_id.clone(),
            refdes: request.instance_refdes.clone(),
            module_id: request.module_id.clone(),
            expected_interface_version: 1,
            parameters: BTreeMap::new(),
        },
        parent_nets,
        child_layout_components,
        child_routes,
        instance_placement: placement,
    })
}

fn is_internal(net: &HierarchicalNet, selected: &BTreeSet<String>) -> bool {
    !net.endpoints.is_empty() && net.endpoints.iter().all(|endpoint| matches!(endpoint, NetEndpoint::ComponentPin { component_id, .. } if selected.contains(component_id)))
}

fn generated_port(
    net_name: &str,
    ids: &mut BTreeSet<String>,
    names: &mut BTreeSet<String>,
) -> ModulePort {
    let signal_type = if net_name.eq_ignore_ascii_case("gnd")
        || net_name.to_ascii_lowercase().contains("ground")
    {
        SignalType::Ground
    } else if net_name.starts_with('+')
        || net_name.to_ascii_uppercase().contains("VCC")
        || net_name.to_ascii_uppercase().contains("VDD")
    {
        SignalType::Power
    } else {
        SignalType::Unspecified
    };
    let direction = match signal_type {
        SignalType::Power | SignalType::Ground => PortDirection::PowerIn,
        _ => PortDirection::Bidirectional,
    };
    let base = net_name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "net" } else { base };
    let mut suffix = 1usize;
    let (id, name) = loop {
        let candidate = if suffix == 1 {
            base.to_string()
        } else {
            format!("{}-{}", base, suffix)
        };
        let id = format!("port-{}", candidate);
        if ids.insert(id.clone()) && names.insert(candidate.clone()) {
            break (id, candidate);
        }
        suffix += 1;
    };
    ModulePort {
        id,
        name,
        direction,
        signal_type,
        width: 1,
        required: false,
        description: None,
    }
}

fn average_placement(
    placements: &BTreeMap<String, crate::SymbolPlacement>,
    selected: &BTreeSet<String>,
) -> ModuleInstancePlacement {
    let values: Vec<_> = selected
        .iter()
        .filter_map(|id| placements.get(id))
        .collect();
    if values.is_empty() {
        return ModuleInstancePlacement {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 80.0,
        };
    }
    ModuleInstancePlacement {
        x: values.iter().map(|placement| placement.x).sum::<f64>() / values.len() as f64,
        y: values.iter().map(|placement| placement.y).sum::<f64>() / values.len() as f64,
        width: 120.0,
        height: 80.0,
    }
}

