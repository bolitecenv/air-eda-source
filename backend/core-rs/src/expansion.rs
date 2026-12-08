use crate::model::percent_encode_segment;
use crate::{
    Board, BoardPart, BoardTerritory, Component, ComponentInstancePath, ComponentPathError,
    Schematic,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpandedInstance {
    pub instance_id: String,
    pub refdes: String,
    pub module_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpandedComponent {
    pub component_path: ComponentInstancePath,
    pub definition_module_id: String,
    pub component_id: String,
    pub refdes: String,
    pub value: String,
    pub footprint_ref: Option<String>,
    pub instance_chain: Vec<ExpandedInstance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HierarchyExpansionIssue {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HierarchyExpansion {
    pub components: Vec<ExpandedComponent>,
    pub issues: Vec<HierarchyExpansionIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PcbTerritoryError {
    #[error("component path {0} belongs to multiple PCB territories")]
    DuplicateMembership(ComponentInstancePath),
    #[error("persisted PCB territory {0} has members that do not match the schematic expansion")]
    MembershipMismatch(String),
    #[error("persisted PCB territory {0} has bounds that do not contain placed component {1}")]
    BoundsExcludePart(String, ComponentInstancePath),
}

/// Project concrete expanded component occurrences into deterministic PCB
/// territories. Every module occurrence owns only its direct components: a
/// parent instance's own components are distinct from nested child instances.
pub fn project_pcb_territories(schematic: &Schematic) -> Vec<BoardTerritory> {
    let mut territories = std::collections::BTreeMap::<String, BoardTerritory>::new();
    for component in expand_components(schematic).components {
        let ids = component.component_path.instance_ids();
        let path = territory_path(ids);
        let entry = territories
            .entry(path.clone())
            .or_insert_with(|| BoardTerritory {
                name: if component.instance_chain.is_empty() {
                    "Top".to_string()
                } else {
                    component
                        .instance_chain
                        .iter()
                        .map(|instance| instance.refdes.clone())
                        .collect::<Vec<_>>()
                        .join(" / ")
                },
                path,
                refdes_chain: component
                    .instance_chain
                    .iter()
                    .map(|instance| instance.refdes.clone())
                    .collect(),
                member_component_paths: Vec::new(),
                bounds: None,
            });
        entry.member_component_paths.push(component.component_path);
    }
    for territory in territories.values_mut() {
        territory.member_component_paths.sort();
    }
    territories.into_values().collect()
}

pub fn territory_path(instance_ids: &[String]) -> String {
    let mut path = String::from("/top");
    for id in instance_ids {
        path.push_str("/i/");
        path.push_str(&percent_encode_segment(id));
    }
    path
}

/// One board part the schematic implies: the stable identity and the footprint
/// it should be placed with. Positions stay with the editor's layout; the
/// backend decides *which* components become parts and *how* each is keyed and
/// footprinted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BoardPartCandidate {
    /// `part-{component_id}-{occurrence}` — stable across re-syncs.
    pub id: String,
    /// `{component_id}@{occurrence}` — matches the editor's per-part source key.
    pub source_key: String,
    /// `{component_id}#{index}` — the legacy index-based layout key.
    pub legacy_source_key: String,
    pub component_id: String,
    pub refdes: String,
    pub footprint_ref: String,
}

/// Decide which schematic components become board parts and how they are keyed.
/// Power ports (`#PWR` / `#FLG`) are schematic-only net labels and never become
/// a part. A component's own explicit footprint wins; otherwise the symbol's
/// majority footprint from the library is used; otherwise `UNKNOWN_FOOTPRINT`.
/// Mirrors the editor's previous local resolution so re-syncs are stable.
pub fn schematic_board_parts(
    components: &[Component],
    symbol_footprint: &HashMap<String, String>,
) -> Vec<BoardPartCandidate> {
    let mut occurrence_by_id = HashMap::<String, usize>::new();
    let mut candidates = Vec::new();
    for (index, component) in components.iter().enumerate() {
        // Power ports are schematic-only net labels — no board part.
        if component.refdes.starts_with('#') {
            continue;
        }
        let occurrence = occurrence_by_id.entry(component.id.clone()).or_default();
        let occurrence_value = *occurrence;
        *occurrence += 1;
        let source_key = format!("{}@{}", component.id, occurrence_value);
        let legacy_source_key = format!("{}#{}", component.id, index);
        let explicit = component
            .footprint_ref
            .as_deref()
            .filter(|value| *value != "UNKNOWN_FOOTPRINT");
        // Footprint comes from the component's own symbol mapping — never from
        // a refdes guess.
        let symbol_key = component
            .symbol_ref
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_uppercase);
        let mapped = symbol_key
            .as_ref()
            .and_then(|key| symbol_footprint.get(key))
            .map(|value| value.as_str());
        let footprint = explicit
            .or(mapped)
            .unwrap_or("UNKNOWN_FOOTPRINT")
            .to_string();
        candidates.push(BoardPartCandidate {
            id: format!("part-{}-{}", component.id, occurrence_value),
            source_key,
            legacy_source_key,
            component_id: component.id.clone(),
            refdes: component.refdes.clone(),
            footprint_ref: footprint,
        });
    }
    candidates
}

/// Majority footprint per symbol across library parts, ties broken by the
/// lexicographically smallest footprint (same rule the editor used). Maps
/// uppercase symbol keys.
pub fn symbol_footprint_map(parts: &[(&str, &str)]) -> HashMap<String, String> {
    let mut votes: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for (symbol, footprint) in parts {
        let symbol = symbol.trim().to_uppercase();
        let footprint = footprint.trim().to_string();
        if symbol.is_empty() || footprint.is_empty() {
            continue;
        }
        *votes
            .entry(symbol)
            .or_default()
            .entry(footprint)
            .or_default() += 1;
    }
    votes
        .into_iter()
        .map(|(symbol, mut counts)| {
            let best = counts
                .drain()
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
                .map(|(footprint, _)| footprint)
                .unwrap_or_default();
            (symbol, best)
        })
        .collect()
}

/// Validate persisted territory identity, membership, and (when present)
/// territory bounds against concrete board placements.
pub fn validate_pcb_territories(
    schematic: &Schematic,
    board: &Board,
) -> Result<(), PcbTerritoryError> {
    let projected = project_pcb_territories(schematic);
    let expected = projected
        .iter()
        .map(|territory| {
            (
                territory.path.clone(),
                territory.member_component_paths.clone(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut owner = std::collections::BTreeSet::new();
    for territory in &board.territories {
        let Some(members) = expected.get(&territory.path) else {
            return Err(PcbTerritoryError::MembershipMismatch(
                territory.path.clone(),
            ));
        };
        if &territory.member_component_paths != members {
            return Err(PcbTerritoryError::MembershipMismatch(
                territory.path.clone(),
            ));
        }
        for component_path in members {
            if !owner.insert(component_path.clone()) {
                return Err(PcbTerritoryError::DuplicateMembership(
                    component_path.clone(),
                ));
            }
        }
        if let Some(bounds) = territory.bounds {
            for part in &board.parts {
                let Ok(component_path) = board_part_component_path(part) else {
                    continue;
                };
                if members.binary_search(&component_path).is_ok()
                    && (part.x < bounds.x
                        || part.x > bounds.x + bounds.width
                        || part.y < bounds.y
                        || part.y > bounds.y + bounds.height)
                {
                    return Err(PcbTerritoryError::BoundsExcludePart(
                        territory.path.clone(),
                        component_path,
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Expands reusable module definitions into concrete component occurrences.
/// Modules, instances, and components are visited by stable IDs. Broken references
/// and recursive edges are reported while all reachable non-recursive occurrences
/// continue to be returned.
pub fn expand_components(schematic: &Schematic) -> HierarchyExpansion {
    let mut expansion = HierarchyExpansion::default();
    let mut visiting = BTreeSet::new();
    let mut paths = HashSet::new();
    expand_module(
        schematic,
        &schematic.top_module_id,
        &[],
        &[],
        &mut visiting,
        &mut paths,
        &mut expansion,
    );
    expansion
}

/// Resolves a board part's identity without ever treating a nested occurrence
/// as a bare component ID. Stored legacy parts are always interpreted as top-level.
pub fn board_part_component_path(
    part: &BoardPart,
) -> Result<ComponentInstancePath, ComponentPathError> {
    part.component_path.clone().map(Ok).unwrap_or_else(|| {
        ComponentInstancePath::new(Vec::<String>::new(), part.component_id.clone())
    })
}

fn expand_module(
    schematic: &Schematic,
    module_id: &str,
    instance_ids: &[String],
    instance_chain: &[ExpandedInstance],
    visiting: &mut BTreeSet<String>,
    paths: &mut HashSet<ComponentInstancePath>,
    expansion: &mut HierarchyExpansion,
) {
    let Some(module) = schematic.modules.get(module_id) else {
        expansion.issues.push(HierarchyExpansionIssue {
            code: "HIER_EXPANSION_MODULE_REFERENCE_MISSING".to_string(),
            message: format!("Module reference {} is missing", module_id),
        });
        return;
    };
    if !visiting.insert(module_id.to_string()) {
        expansion.issues.push(HierarchyExpansionIssue {
            code: "HIER_EXPANSION_RECURSIVE_INSTANCE".to_string(),
            message: format!("Module instance graph recurses through {}", module_id),
        });
        return;
    }

    let mut components = module.components.iter().collect::<Vec<_>>();
    components.sort_by(|left, right| left.id.cmp(&right.id).then(left.refdes.cmp(&right.refdes)));
    for component in components {
        match ComponentInstancePath::new(instance_ids.iter().cloned(), component.id.clone()) {
            Ok(component_path) => {
                if !paths.insert(component_path.clone()) {
                    expansion.issues.push(HierarchyExpansionIssue {
                        code: "HIER_EXPANSION_DUPLICATE_COMPONENT_PATH".to_string(),
                        message: format!("Component path {} is not unique", component_path),
                    });
                }
                expansion.components.push(ExpandedComponent {
                    component_path,
                    definition_module_id: module.id.clone(),
                    component_id: component.id.clone(),
                    refdes: component.refdes.clone(),
                    value: component.value.clone(),
                    footprint_ref: component.footprint_ref.clone(),
                    instance_chain: instance_chain.to_vec(),
                });
            }
            Err(error) => expansion.issues.push(HierarchyExpansionIssue {
                code: "HIER_EXPANSION_INVALID_COMPONENT_PATH".to_string(),
                message: format!(
                    "Cannot create path for component {}: {}",
                    component.id, error
                ),
            }),
        }
    }

    let mut instances = module.instances.iter().collect::<Vec<_>>();
    instances.sort_by(|left, right| {
        left.id
            .cmp(&right.id)
            .then(left.refdes.cmp(&right.refdes))
            .then(left.module_id.cmp(&right.module_id))
    });
    for instance in instances {
        if !schematic.modules.contains_key(&instance.module_id) {
            expansion.issues.push(HierarchyExpansionIssue {
                code: "HIER_EXPANSION_MODULE_REFERENCE_MISSING".to_string(),
                message: format!(
                    "Instance {} in module {} references missing module {}",
                    instance.id, module.id, instance.module_id
                ),
            });
            continue;
        }
        if visiting.contains(&instance.module_id) {
            expansion.issues.push(HierarchyExpansionIssue {
                code: "HIER_EXPANSION_RECURSIVE_INSTANCE".to_string(),
                message: format!(
                    "Instance {} in module {} recurses into {}",
                    instance.id, module.id, instance.module_id
                ),
            });
            continue;
        }
        let mut child_ids = instance_ids.to_vec();
        child_ids.push(instance.id.clone());
        let mut child_chain = instance_chain.to_vec();
        child_chain.push(ExpandedInstance {
            instance_id: instance.id.clone(),
            refdes: instance.refdes.clone(),
            module_id: instance.module_id.clone(),
        });
        expand_module(
            schematic,
            &instance.module_id,
            &child_ids,
            &child_chain,
            visiting,
            paths,
            expansion,
        );
    }
    visiting.remove(module_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Board, BoardPart, BoardTerritoryBounds, Component, ModuleInstance, SchematicModule,
    };
    use std::collections::BTreeMap;

    fn component(id: &str) -> Component {
        Component {
            id: id.to_string(),
            refdes: id.to_ascii_uppercase(),
            value: "value".to_string(),
            footprint_ref: Some("footprint".to_string()),
            symbol_ref: None,
        }
    }

    fn child_module(id: &str, component_id: &str) -> SchematicModule {
        SchematicModule {
            id: id.to_string(),
            name: id.to_string(),
            interface_version: 1,
            description: None,
            ports: vec![],
            components: vec![component(component_id)],
            instances: vec![],
            nets: vec![],
            layout: Default::default(),
        }
    }

    #[test]
    fn canonical_top_path_round_trips_and_escapes_separators() {
        let path = ComponentInstancePath::new(Vec::<String>::new(), "cmp/a".to_string()).unwrap();
        assert_eq!(path.to_string(), "/top/c/cmp%2Fa");
        assert_eq!(
            ComponentInstancePath::parse(&path.to_string()).unwrap(),
            path
        );
        assert!(ComponentInstancePath::parse("/top/c/cmp%2fa").is_err());
    }

    #[test]
    fn schematic_board_parts_skips_power_ports_and_keys_occurrences_stably() {
        let components = vec![
            component("r1"),
            Component {
                id: "pwr".to_string(),
                refdes: "#PWR".to_string(),
                value: "GND".to_string(),
                footprint_ref: None,
                symbol_ref: None,
            },
            component("r1"), // second occurrence of the same component id
        ];
        let map = HashMap::from([("DEVICE:R".to_string(), "R_0603".to_string())]);
        let parts = schematic_board_parts(&components, &map);

        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].id, "part-r1-0");
        assert_eq!(parts[0].source_key, "r1@0");
        assert_eq!(parts[0].legacy_source_key, "r1#0");
        assert_eq!(parts[0].footprint_ref, "footprint");
        assert_eq!(parts[1].id, "part-r1-1");
        assert_eq!(parts[1].source_key, "r1@1");
        assert_eq!(parts[1].legacy_source_key, "r1#2");
    }

    #[test]
    fn schematic_board_parts_resolves_footprint_via_symbol_map_and_falls_back() {
        let components = vec![
            Component {
                id: "c1".to_string(),
                refdes: "C1".to_string(),
                value: "10k".to_string(),
                footprint_ref: None,
                symbol_ref: Some("Device:R".to_string()),
            },
            Component {
                id: "c2".to_string(),
                refdes: "C2".to_string(),
                value: "?".to_string(),
                footprint_ref: None,
                symbol_ref: None,
            },
        ];
        let map = HashMap::from([("DEVICE:R".to_string(), "R_0603".to_string())]);
        let parts = schematic_board_parts(&components, &map);

        assert_eq!(parts[0].footprint_ref, "R_0603");
        assert_eq!(parts[1].footprint_ref, "UNKNOWN_FOOTPRINT");
    }

    #[test]
    fn symbol_footprint_map_takes_majority_and_breaks_ties_alphabetically() {
        let parts = [
            ("Device:R", "R_0603"),
            ("Device:R", "R_0603"),
            ("Device:R", "R_0805"),
            ("Device:C", "C_0402"),
        ];
        let map = symbol_footprint_map(&parts);
        assert_eq!(map.get("DEVICE:R"), Some(&"R_0603".to_string()));
        assert_eq!(map.get("DEVICE:C"), Some(&"C_0402".to_string()));
    }

    #[test]
    fn repeated_module_instances_expand_to_distinct_paths_in_order() {
        let mut schematic = Schematic::default();
        let top = schematic.modules.get_mut(&schematic.top_module_id).unwrap();
        top.instances = vec![
            ModuleInstance {
                id: "inst-b".to_string(),
                refdes: "B".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            },
            ModuleInstance {
                id: "inst-a".to_string(),
                refdes: "A".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            },
        ];
        schematic
            .modules
            .insert("child".to_string(), child_module("child", "cmp-r1"));

        let expansion = expand_components(&schematic);
        let paths: Vec<String> = expansion
            .components
            .iter()
            .map(|component| component.component_path.to_string())
            .collect();
        assert_eq!(
            paths,
            vec!["/top/i/inst-a/c/cmp-r1", "/top/i/inst-b/c/cmp-r1"]
        );
    }

    #[test]
    fn nested_instances_include_the_full_chain() {
        let mut schematic = Schematic::default();
        schematic
            .modules
            .get_mut(&schematic.top_module_id)
            .unwrap()
            .instances
            .push(ModuleInstance {
                id: "inst-parent".to_string(),
                refdes: "P".to_string(),
                module_id: "parent".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            });
        let mut parent = child_module("parent", "cmp-parent");
        parent.instances.push(ModuleInstance {
            id: "inst-leaf".to_string(),
            refdes: "L".to_string(),
            module_id: "leaf".to_string(),
            expected_interface_version: 1,
            parameters: BTreeMap::new(),
        });
        schematic.modules.insert("parent".to_string(), parent);
        schematic
            .modules
            .insert("leaf".to_string(), child_module("leaf", "cmp-leaf"));

        let expansion = expand_components(&schematic);
        let leaf = expansion
            .components
            .iter()
            .find(|component| component.component_id == "cmp-leaf")
            .unwrap();
        assert_eq!(
            leaf.component_path.to_string(),
            "/top/i/inst-parent/i/inst-leaf/c/cmp-leaf"
        );
        assert_eq!(leaf.instance_chain.len(), 2);
    }

    #[test]
    fn missing_references_and_cycles_are_reported_without_recursing() {
        let mut schematic = Schematic::default();
        let top = schematic.modules.get_mut(&schematic.top_module_id).unwrap();
        top.instances = vec![
            ModuleInstance {
                id: "missing".to_string(),
                refdes: "M".to_string(),
                module_id: "nope".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            },
            ModuleInstance {
                id: "loop".to_string(),
                refdes: "L".to_string(),
                module_id: "loop".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            },
        ];
        let mut loop_module = child_module("loop", "cmp-loop");
        loop_module.instances.push(ModuleInstance {
            id: "back".to_string(),
            refdes: "B".to_string(),
            module_id: schematic.top_module_id.clone(),
            expected_interface_version: 1,
            parameters: BTreeMap::new(),
        });
        schematic.modules.insert("loop".to_string(), loop_module);

        let expansion = expand_components(&schematic);
        assert_eq!(expansion.components.len(), 1);
        assert!(expansion
            .issues
            .iter()
            .any(|issue| issue.code == "HIER_EXPANSION_MODULE_REFERENCE_MISSING"));
        assert!(expansion
            .issues
            .iter()
            .any(|issue| issue.code == "HIER_EXPANSION_RECURSIVE_INSTANCE"));
    }

    #[test]
    fn pcb_territories_keep_repeated_and_nested_instances_distinct() {
        let mut schematic = Schematic::default();
        let top = schematic.modules.get_mut(&schematic.top_module_id).unwrap();
        top.instances = vec![
            ModuleInstance {
                id: "inst-a".to_string(),
                refdes: "A".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            },
            ModuleInstance {
                id: "inst-b".to_string(),
                refdes: "B".to_string(),
                module_id: "child".to_string(),
                expected_interface_version: 1,
                parameters: BTreeMap::new(),
            },
        ];
        schematic
            .modules
            .insert("child".to_string(), child_module("child", "cmp-r1"));
        let territories = project_pcb_territories(&schematic);
        assert_eq!(
            territories
                .iter()
                .map(|territory| territory.path.as_str())
                .collect::<Vec<_>>(),
            vec!["/top/i/inst-a", "/top/i/inst-b"]
        );
        assert!(territories
            .iter()
            .all(|territory| territory.member_component_paths.len() == 1));

        let board = Board {
            territories: vec![territories[0].clone(), territories[0].clone()],
            ..Board::default()
        };
        assert!(matches!(
            validate_pcb_territories(&schematic, &board),
            Err(PcbTerritoryError::DuplicateMembership(_))
        ));

        let mut board = Board::default();
        let mut territory = territories[0].clone();
        territory.bounds = Some(BoardTerritoryBounds {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        });
        board.territories = vec![territory.clone()];
        board.parts.push(BoardPart {
            lock: None,
            id: "bp-r1".to_string(),
            component_id: "cmp-r1".to_string(),
            component_path: Some(territory.member_component_paths[0].clone()),
            source_key: None,
            refdes: "R1".to_string(),
            footprint_ref: "R_0603".to_string(),
            x: 20.0,
            y: 20.0,
            layer: "front".to_string(),
            rotation: 0.0,
            flipped: false,
        });
        assert!(matches!(
            validate_pcb_territories(&schematic, &board),
            Err(PcbTerritoryError::BoundsExcludePart(_, _))
        ));
    }
}
