//! Schematic circuit simulation: saved stimulus/analysis and SPICE netlisting.
//!
//! The server owns translation (hierarchy, library pins, nets); the browser
//! simulates the returned netlist. Saving settings goes through a
//! ChangeSet so it is undoable and announced like any other edit.
use crate::app_state::AppState;
use crate::ErrorResponse;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use core_rs::{
    expand_components, ChangeSet, ChangeSetOperation, CircuitSimulationSettings, Project,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sim_netlist_rs::{build_netlist, ModelLibrary, SimCircuit, SimComponent, SimPin};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const MODEL_INDEX: &str = include_str!("../../data/spice-models/index.json");

/// Built-in generic models plus the curated vendor index. A malformed index is
/// a build defect; it is reported on every request rather than silently
/// dropping vendor models.
fn model_library() -> Result<&'static ModelLibrary, String> {
    static LIBRARY: OnceLock<Result<ModelLibrary, String>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| ModelLibrary::with_index_json(MODEL_INDEX))
        .as_ref()
        .map_err(|e| format!("data/spice-models/index.json: {e}"))
}

fn error(status: StatusCode, message: impl ToString) -> Response {
    (
        status,
        Json(ErrorResponse {
            error: message.to_string(),
        }),
    )
        .into_response()
}

fn hierarchy_view(project: &Project) -> Project {
    let mut project = project.clone();
    if !project.schematic.components.is_empty() || !project.schematic.nets.is_empty() {
        project.schematic.synchronize_top_module_from_legacy_view();
    }
    project
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Flatten the schematic into concrete occurrences with library pin names and
/// resolved nets.
pub(crate) fn sim_circuit(project: &Project, library_root: &std::path::Path) -> SimCircuit {
    let view = hierarchy_view(project);
    let mut pins_by_path: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (token, net) in crate::common::footprint::resolve_schematic_pin_nets(&view) {
        if let Some((path, pin)) = token.rsplit_once(':') {
            pins_by_path
                .entry(path.to_string())
                .or_default()
                .insert(pin.to_string(), net);
        }
    }
    let mut components = Vec::new();
    for occurrence in expand_components(&view.schematic).components {
        let path = occurrence.component_path.to_string();
        let symbol_ref = view
            .schematic
            .modules
            .get(&occurrence.definition_module_id)
            .and_then(|module| {
                module
                    .components
                    .iter()
                    .find(|component| component.id == occurrence.component_id)
            })
            .and_then(|component| component.symbol_ref.as_deref())
            .and_then(|symbol| symbol.split('#').next())
            .map(str::trim)
            .filter(|symbol| !symbol.is_empty())
            .map(str::to_string);
        let record = symbol_ref
            .as_deref()
            .and_then(|id| crate::project_archive::component_record(&view, library_root, id));
        let symbol = record.as_ref().and_then(|r| r.get("symbol"));
        let mut nets = pins_by_path.remove(&path).unwrap_or_default();
        let mut pins: Vec<SimPin> = Vec::new();
        let mut seen = BTreeSet::new();
        for library_pin in symbol
            .and_then(|s| s.get("pins"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(number) = text(library_pin, "number") else {
                continue;
            };
            if !seen.insert(number.clone()) {
                continue;
            }
            pins.push(SimPin {
                net: nets.remove(&number),
                name: text(library_pin, "name"),
                number,
            });
        }
        // Connected pins the library record does not list keep their net, so
        // a missing record can never silently disconnect a part.
        pins.extend(nets.into_iter().map(|(number, net)| SimPin {
            number,
            name: None,
            net: Some(net),
        }));
        let mut refdes: Vec<&str> = occurrence
            .instance_chain
            .iter()
            .map(|instance| instance.refdes.as_str())
            .collect();
        refdes.push(occurrence.refdes.as_str());
        components.push(SimComponent {
            path,
            refdes: refdes.join("/"),
            value: occurrence.value.clone(),
            category: record.as_ref().and_then(|r| text(r, "category")),
            designator_prefix: symbol.and_then(|s| text(s, "designator_prefix")),
            symbol_name: symbol.and_then(|s| text(s, "name")),
            mpn: record.as_ref().and_then(|r| text(r, "mpn")),
            description: record.as_ref().map(|r| {
                [text(r, "name"), text(r, "description")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" — ")
            }),
            pins,
        });
    }
    SimCircuit { components }
}

fn model_list(library: &ModelLibrary) -> Vec<Value> {
    library
        .models()
        .iter()
        .map(|model| {
            json!({
                "id": model.id,
                "kind": model.kind,
                "generic": model.generic,
                "aliases": model.aliases,
                "description": model.description,
                "source": model.source,
            })
        })
        .collect()
}

fn simulation_view(
    project: &Project,
    library_root: &std::path::Path,
    settings: &CircuitSimulationSettings,
) -> Result<Value, String> {
    let library = model_library()?;
    let circuit = sim_circuit(project, library_root);
    let nets: BTreeSet<&str> = circuit
        .components
        .iter()
        .flat_map(|c| c.pins.iter().filter_map(|pin| pin.net.as_deref()))
        .collect();
    let result = build_netlist(&circuit, settings, library);
    Ok(json!({
        "revision": crate::project_revision(project).to_string(),
        "saved": project.simulation.is_some(),
        "settings": settings,
        "nets": nets,
        "models": model_list(library),
        "netlist": result,
    }))
}

pub(crate) async fn get_simulation(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    let settings = project.simulation.clone().unwrap_or_default();
    match simulation_view(&project, &state.paths.root, &settings) {
        Ok(view) => Json(view).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
pub(crate) struct PreviewRequest {
    settings: CircuitSimulationSettings,
}

/// Netlist for unsaved settings, so the editor can show diagnostics while the
/// user is still typing. Never writes.
pub(crate) async fn preview_netlist(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<PreviewRequest>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    match simulation_view(&project, &state.paths.root, &req.settings) {
        Ok(view) => Json(view).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
pub(crate) struct SaveRequest {
    expected_revision: String,
    settings: Option<CircuitSimulationSettings>,
}

pub(crate) async fn save_simulation(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<SaveRequest>,
) -> Response {
    if let Some(settings) = &req.settings {
        if let Err(e) = core_rs::validate_circuit_simulation(settings) {
            return error(StatusCode::UNPROCESSABLE_ENTITY, e);
        }
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    if crate::project_revision(project).to_string() != req.expected_revision {
        return error(
            StatusCode::CONFLICT,
            "design changed; reload the simulation setup before saving",
        );
    }
    let before = project.clone();
    let mut candidate = before.clone();
    let changeset = ChangeSet {
        id: format!("sim-{}", req.expected_revision),
        author: "circuit-simulation".into(),
        created_at: String::new(),
        rationale: Some("Save circuit simulation setup only".into()),
        operations: vec![ChangeSetOperation::SetCircuitSimulation {
            settings: req.settings,
        }],
    };
    if let Err(e) = core_rs::apply_changeset(&mut candidate, &changeset) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    if let Err(e) = state.project_db.upsert(&candidate) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    *project = candidate;
    let revision = state.announce_revision(project);
    state
        .project_history
        .write()
        .await
        .entry(id)
        .or_default()
        .record(before, project.clone(), changeset);
    let settings = project.simulation.clone().unwrap_or_default();
    match simulation_view(project, &state.paths.root, &settings) {
        Ok(view) => (crate::revision_header(revision), Json(view)).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_model_index_parses() {
        model_library().unwrap();
    }

    #[test]
    fn library_pin_names_and_hierarchy_reach_the_circuit() {
        let root = std::env::temp_dir().join(format!("air-sim-api-{}", std::process::id()));
        let mut project: Project = serde_json::from_value(json!({
            "id": "sim", "name": "sim",
            "schematic": {"components": [
                {"id":"q1","refdes":"Q1","value":"Q","footprint_ref":null,"symbol_ref":"npn_test"},
                {"id":"r1","refdes":"R1","value":"1k","footprint_ref":null,"symbol_ref":"res_test"}
            ], "nets": [
                {"name":"BASE","pins":["q1:1","r1:2"]},
                {"name":"GND","pins":["q1:2"]},
                {"name":"OUT","pins":["q1:3"]},
                {"name":"IN","pins":["r1:1"]}
            ]},
            "board": {}, "constraints": {"rules": []}
        }))
        .unwrap();
        project.library.components.insert(
            "npn_test".into(),
            json!({"category":"transistor","symbol":{"designator_prefix":"Q","name":"Q_NPN","pins":[
                {"number":"1","name":"B"},{"number":"2","name":"E"},{"number":"3","name":"C"}]}}),
        );
        project.library.components.insert(
            "res_test".into(),
            json!({"category":"resistor","symbol":{"designator_prefix":"R","pins":[
                {"number":"1","name":""},{"number":"2","name":""}]}}),
        );
        let circuit = sim_circuit(&project, &root);
        let q1 = circuit
            .components
            .iter()
            .find(|c| c.refdes == "Q1")
            .unwrap();
        let pins: Vec<_> = q1
            .pins
            .iter()
            .map(|p| (p.number.as_str(), p.name.as_deref(), p.net.as_deref()))
            .collect();
        assert_eq!(
            pins,
            vec![
                ("1", Some("B"), Some("BASE")),
                ("2", Some("E"), Some("GND")),
                ("3", Some("C"), Some("OUT")),
            ]
        );
        assert_eq!(q1.symbol_name.as_deref(), Some("Q_NPN"));
        let r1 = circuit
            .components
            .iter()
            .find(|c| c.refdes == "R1")
            .unwrap();
        assert_eq!(r1.pins[0].name, None);
        assert_eq!(r1.pins[1].net.as_deref(), Some("BASE"));
    }
}
