//! What the person has selected in the web editor, shared with an AI agent.
//!
//! The editor reports its selection here as it changes, and the MCP server's
//! `get_selection` reads it back, so a person can point at parts instead of
//! spelling out refdes. It is presence, not design data: held in memory only,
//! never persisted, never part of the project revision, and never announced on
//! the revision stream — a selection change must not make editors refetch.
use crate::auth::State;
use crate::common::footprint::{resolve_board_pads, BoardPad};
use crate::{AppState, ErrorResponse};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{
    board_part_component_path, expand_components, Board, ComponentInstancePath, ExpandedComponent,
    NetEndpoint, Schematic,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// More than any real gesture selects; a marquee over a whole board of traces
/// is cut here rather than shipped to the agent whole.
const MAX_ITEMS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SelectionView {
    Pcb,
    Schematic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SelectionItem {
    /// PCB: "part" | "trace" | "via" | "drawing" | "text". Schematic: "component" | "module_instance".
    pub(crate) kind: String,
    pub(crate) id: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PutSelectionRequest {
    /// Identifies the editor tab, so an agent can tell two tabs apart.
    #[serde(default)]
    pub(crate) client_id: Option<String>,
    pub(crate) view: SelectionView,
    /// The schematic sheet shown. Schematic ids are local to it.
    #[serde(default)]
    pub(crate) module_id: Option<String>,
    #[serde(default)]
    pub(crate) items: Vec<SelectionItem>,
    /// PCB: the board side the person is looking at ("front" / "back").
    #[serde(default)]
    pub(crate) active_side: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct EditorSelection {
    client_id: Option<String>,
    view: SelectionView,
    module_id: Option<String>,
    items: Vec<SelectionItem>,
    truncated: bool,
    updated_at_ms: u64,
    /// Bumped on every change, so an agent acting on "the selection" can
    /// confirm it is still the one the instruction was given about.
    seq: u64,
    active_side: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn not_found(id: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("project not found: {}", id),
        }),
    )
        .into_response()
}

/// PUT /api/v1/projects/:id/selection — the last tab to write wins. An empty
/// `items` is kept, not dropped: "nothing selected" differs from "no editor".
pub(crate) async fn put_selection(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<PutSelectionRequest>,
) -> Response {
    if !state.projects.read().await.contains_key(&id) {
        return not_found(&id);
    }
    let mut items = request.items;
    let mut seen = BTreeSet::new();
    items.retain(|item| seen.insert((item.kind.clone(), item.id.clone())));
    let truncated = items.len() > MAX_ITEMS;
    items.truncate(MAX_ITEMS);
    if let Ok(mut selections) = state.editor_selections.lock() {
        let seq = selections.get(&id).map_or(1, |previous| previous.seq + 1);
        selections.insert(
            id,
            EditorSelection {
                client_id: request.client_id,
                view: request.view,
                module_id: request.module_id,
                items,
                truncated,
                updated_at_ms: now_ms(),
                seq,
                active_side: request.active_side,
            },
        );
    }
    StatusCode::NO_CONTENT.into_response()
}

/// GET /api/v1/projects/:id/selection — the selection resolved against the
/// current project, so the agent gets refdes, values, positions and nets in
/// one read. Ids that no longer exist are listed under `missing`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct SelectionQuery {
    /// Refuse (409) unless the selection is still this one.
    #[serde(default)]
    expect_seq: Option<u64>,
}

pub(crate) async fn get_selection(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<SelectionQuery>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return not_found(&id);
    };
    let selection = state
        .editor_selections
        .lock()
        .ok()
        .and_then(|selections| selections.get(&id).cloned());
    let Some(selection) = selection else {
        return Json(json!({ "selection": null })).into_response();
    };
    if query
        .expect_seq
        .is_some_and(|expected| expected != selection.seq)
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "the selection changed since that instruction; read it again and confirm the target",
                "expected_seq": query.expect_seq,
                "current_seq": selection.seq,
            })),
        )
            .into_response();
    }
    let library = state.project_footprints(project).await;
    let pads = if selection.view == SelectionView::Pcb
        && selection.items.iter().any(|item| item.kind == "part")
    {
        resolve_board_pads(project, &library)
    } else {
        Vec::new()
    };
    // The top sheet's edits live in the flat compatibility view until saved;
    // fold them in so every sheet resolves the same way.
    let mut schematic = project.schematic.clone();
    schematic.synchronize_top_module_from_legacy_view();
    let expanded = expand_components(&schematic).components;
    let module_id = selection
        .module_id
        .clone()
        .unwrap_or_else(|| schematic.top_module_id.clone());

    let pin_nets = crate::common::footprint::resolve_schematic_pin_nets(project);
    let mut items = Vec::new();
    let mut missing = Vec::new();
    for item in &selection.items {
        let resolved = match selection.view {
            SelectionView::Pcb => {
                resolve_pcb_item(&project.board, &expanded, &pads, item).map(|mut value| {
                    if matches!(item.kind.as_str(), "trace" | "via") {
                        explain_connection(
                            project, &library, &expanded, &pin_nets, item, &mut value,
                        );
                    }
                    value
                })
            }
            SelectionView::Schematic => {
                resolve_schematic_item(&schematic, &project.board, &expanded, &module_id, item)
            }
        };
        match resolved {
            Some(value) => items.push(value),
            None => missing.push(item.clone()),
        }
    }
    let now = now_ms();
    Json(json!({
        "selection": {
            "view": selection.view,
            "module_id": (selection.view == SelectionView::Schematic).then_some(&module_id),
            "client_id": selection.client_id,
            "updated_at_ms": selection.updated_at_ms,
            "seq": selection.seq,
            "active_side": selection.active_side,
            "age_seconds": now.saturating_sub(selection.updated_at_ms) as f64 / 1000.0,
            "count": items.len(),
            "truncated": selection.truncated,
            "items": items,
            "missing": missing,
        }
    }))
    .into_response()
}

/// Why a selected trace or via is connected where it is: the pads its copper
/// island physically reaches, next to the pins its net has in the schematic.
/// A pin the schematic names but the copper does not reach, or a pad of
/// another net the copper lands on, is listed rather than left to inference.
fn explain_connection(
    project: &core_rs::Project,
    library: &std::collections::HashMap<String, crate::ComponentFootprint>,
    expanded: &[ExpandedComponent],
    pin_nets: &std::collections::HashMap<String, String>,
    item: &SelectionItem,
    value: &mut Value,
) {
    use crate::common::connectivity::{copper_island, IslandSeed};
    let seed = if item.kind == "via" {
        IslandSeed::Via(&item.id)
    } else {
        IslandSeed::Trace(&item.id)
    };
    let Some(island) = copper_island(project, library, seed) else {
        return;
    };
    let placed: BTreeSet<String> = project
        .board
        .parts
        .iter()
        .filter_map(|part| Some(board_part_component_path(part).ok()?.to_string()))
        .collect();
    let refdes_of: std::collections::HashMap<String, String> = expanded
        .iter()
        .map(|component| {
            (
                component.component_path.to_string(),
                component.refdes.clone(),
            )
        })
        .collect();
    let mut schematic_pins = Vec::new();
    let mut unplaced_pins = Vec::new();
    for (pin, net) in pin_nets {
        if *net != island.net_name {
            continue;
        }
        let (path, number) = pin.rsplit_once(':').unwrap_or((pin.as_str(), ""));
        let name = refdes_of
            .get(path)
            .map(|refdes| format!("{refdes}.{number}"))
            .unwrap_or_else(|| pin.clone());
        if !placed.contains(path) {
            unplaced_pins.push(name.clone());
        }
        schematic_pins.push(name);
    }
    schematic_pins.sort();
    schematic_pins.dedup();
    unplaced_pins.sort();
    let unreached: Vec<&String> = schematic_pins
        .iter()
        .filter(|pin| !island.pads_reached.contains(pin))
        .collect();
    value["connection"] = json!({
        "net": island.net_name,
        "schematic_pins": schematic_pins,
        "copper_reaches": island.pads_reached,
        "schematic_pins_not_reached": unreached,
        "schematic_pins_unplaced": unplaced_pins,
        "foreign_pads_touched": island.foreign_pads_touched,
        "island": {
            "traces": island.trace_ids.len(),
            "vias": island.via_ids,
            "zones": island.zone_ids,
        },
    });
}

fn resolve_pcb_item(
    board: &Board,
    expanded: &[ExpandedComponent],
    pads: &[BoardPad],
    item: &SelectionItem,
) -> Option<Value> {
    match item.kind.as_str() {
        "part" => {
            let part = board.parts.iter().find(|part| part.id == item.id)?;
            let path = board_part_component_path(part).ok();
            let path_text = path.as_ref().map(|path| path.to_string());
            let value = path.as_ref().and_then(|path| {
                expanded
                    .iter()
                    .find(|component| &component.component_path == path)
                    .map(|component| component.value.clone())
            });
            let part_pads: Vec<_> = pads
                .iter()
                .filter(|pad| match (&pad.component_path, &path_text) {
                    (Some(pad_path), Some(path)) => pad_path == path,
                    _ => pad.component_id == part.component_id,
                })
                .collect();
            // A pin with several pads (a thermal tab, a duplicated connector
            // pin) is listed once.
            let pins: BTreeSet<(&str, Option<&str>)> = part_pads
                .iter()
                .map(|pad| (pad.pin.as_str(), pad.net.as_deref()))
                .collect();
            let pins: Vec<Value> = pins
                .into_iter()
                .map(|(pin, net)| json!({ "pin": pin, "net": net }))
                .collect();
            let nets: BTreeSet<&str> = part_pads
                .iter()
                .filter_map(|pad| pad.net.as_deref())
                .collect();
            Some(json!({
                "kind": "part",
                "id": part.id,
                "refdes": part.refdes,
                "value": value,
                "component_path": path_text,
                "footprint_ref": part.footprint_ref,
                "x": part.x,
                "y": part.y,
                "rotation": part.rotation,
                "side": part.layer,
                "nets": nets,
                "pins": pins,
            }))
        }
        "text" => {
            let text = board.texts.iter().find(|text| text.id == item.id)?;
            Some(
                json!({"kind":"text","id":text.id,"text":text.shown_text,"layer":text.layer,"position":text.position,"rotation":text.rotation,"size":text.size,"thickness":text.thickness,"owner_part_id":text.owner_part_id}),
            )
        }
        "trace" | "drawing" => {
            let trace = board.traces.iter().find(|trace| trace.id == item.id)?;
            Some(json!({
                "kind": item.kind,
                "id": trace.id,
                "layer": trace.layer,
                "width": trace.width,
                "net": trace.net_name,
                "x1": trace.x1,
                "y1": trace.y1,
                "x2": trace.x2,
                "y2": trace.y2,
                "length": (trace.x2 - trace.x1).hypot(trace.y2 - trace.y1),
            }))
        }
        "via" => {
            let via = board.vias.iter().find(|via| via.id == item.id)?;
            Some(json!({
                "kind": "via",
                "id": via.id,
                "x": via.x,
                "y": via.y,
                "diameter": via.diameter,
                "drill": via.drill,
                "net": via.net_name,
            }))
        }
        _ => None,
    }
}

fn resolve_schematic_item(
    schematic: &Schematic,
    board: &Board,
    expanded: &[ExpandedComponent],
    module_id: &str,
    item: &SelectionItem,
) -> Option<Value> {
    let module = schematic.modules.get(module_id)?;
    match item.kind.as_str() {
        "component" => {
            let component = module
                .components
                .iter()
                .find(|component| component.id == item.id)?;
            let mut pins: Vec<Value> = module
                .nets
                .iter()
                .flat_map(|net| {
                    net.endpoints
                        .iter()
                        .filter_map(move |endpoint| match endpoint {
                            NetEndpoint::ComponentPin { component_id, pin }
                                if component_id == &item.id =>
                            {
                                Some(json!({ "pin": pin, "net": net.name }))
                            }
                            _ => None,
                        })
                })
                .collect();
            pins.sort_by(|a, b| a["pin"].as_str().cmp(&b["pin"].as_str()));
            // Every placement of this sheet's component: one per module instance.
            let paths: BTreeSet<&ComponentInstancePath> = expanded
                .iter()
                .filter(|c| c.definition_module_id == module_id && c.component_id == item.id)
                .map(|c| &c.component_path)
                .collect();
            let board_parts: Vec<Value> = board
                .parts
                .iter()
                .filter_map(|part| {
                    let path = board_part_component_path(part).ok()?;
                    paths.contains(&path).then(|| {
                        json!({ "id": part.id, "refdes": part.refdes, "component_path": path.to_string() })
                    })
                })
                .collect();
            Some(json!({
                "kind": "component",
                "id": component.id,
                "refdes": component.refdes,
                "value": component.value,
                "footprint_ref": component.footprint_ref,
                "symbol_ref": component.symbol_ref,
                "pins": pins,
                "board_parts": board_parts,
            }))
        }
        "module_instance" => {
            let instance = module
                .instances
                .iter()
                .find(|instance| instance.id == item.id)?;
            Some(json!({
                "kind": "module_instance",
                "id": instance.id,
                "refdes": instance.refdes,
                "module_id": instance.module_id,
                "module_name": schematic.modules.get(&instance.module_id).map(|m| &m.name),
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::db::ProjectDb;
    use crate::{build_router, project_revision, AppState, LibraryPaths};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use core_rs::{Component, Net, Project};
    use serde_json::{json, Value};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tower::ServiceExt;

    fn state_with_project() -> AppState {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("air-eda-selection-{suffix}"));
        let paths = LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let state = AppState::new(
            paths,
            String::new(),
            Arc::new(ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
        );
        let mut project = Project::new("sel");
        for (id, refdes) in [("c1", "R1"), ("c2", "R2")] {
            project.schematic.components.push(Component {
                id: id.into(),
                refdes: refdes.into(),
                value: "10k".into(),
                footprint_ref: Some("R_0603".into()),
                symbol_ref: Some("Device:R".into()),
            });
        }
        project.schematic.nets.push(Net {
            name: "N1".into(),
            pins: vec!["c1:2".into(), "c2:1".into()],
        });
        project.board.parts.push(
            serde_json::from_value(json!({
                "id": "bp1", "component_id": "c1", "refdes": "R1",
                "footprint_ref": "R_0603", "x": 10.0, "y": 20.0, "rotation": 90.0
            }))
            .unwrap(),
        );
        project.board.traces.push(
            serde_json::from_value(json!({
                "id": "t1", "layer": "front_copper", "width": 2.0, "net_name": "N1",
                "x1": 0.0, "y1": 0.0, "x2": 30.0, "y2": 40.0
            }))
            .unwrap(),
        );
        state
            .projects
            .try_write()
            .unwrap()
            .insert("sel".into(), project);
        state
    }

    async fn get_selection(app: &axum::Router) -> Value {
        let response = app
            .clone()
            .oneshot(
                Request::get("/api/v1/projects/sel/selection")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    async fn put_selection(app: &axum::Router, body: Value) -> StatusCode {
        app.clone()
            .oneshot(
                Request::put("/api/v1/projects/sel/selection")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn a_pcb_selection_is_read_back_resolved_without_touching_the_revision() {
        let state = state_with_project();
        let app = build_router().with_state(state.clone());
        let before = project_revision(&state.projects.read().await["sel"]);

        assert_eq!(get_selection(&app).await, json!({ "selection": null }));

        let status = put_selection(
            &app,
            json!({
                "client_id": "tab-1",
                "view": "pcb",
                "items": [
                    { "kind": "part", "id": "bp1" },
                    { "kind": "trace", "id": "t1" },
                    { "kind": "part", "id": "bp1" },
                    { "kind": "via", "id": "gone" }
                ]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let selection = get_selection(&app).await["selection"].clone();
        assert_eq!(selection["view"], "pcb");
        assert_eq!(selection["client_id"], "tab-1");
        assert_eq!(selection["count"], 2, "the duplicate part is listed once");
        assert_eq!(selection["items"][0]["refdes"], "R1");
        assert_eq!(selection["items"][0]["value"], "10k");
        assert_eq!(selection["items"][0]["rotation"], 90.0);
        assert_eq!(selection["items"][1]["net"], "N1");
        assert_eq!(selection["items"][1]["length"], 50.0);
        assert_eq!(
            selection["missing"],
            json!([{ "kind": "via", "id": "gone" }])
        );

        assert_eq!(
            project_revision(&state.projects.read().await["sel"]),
            before
        );
    }

    #[tokio::test]
    async fn a_schematic_component_carries_its_nets_and_board_placements() {
        let state = state_with_project();
        let app = build_router().with_state(state);
        let status = put_selection(
            &app,
            json!({ "view": "schematic", "items": [{ "kind": "component", "id": "c1" }] }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let item = get_selection(&app).await["selection"]["items"][0].clone();
        assert_eq!(item["refdes"], "R1");
        assert_eq!(item["pins"], json!([{ "pin": "2", "net": "N1" }]));
        assert_eq!(item["board_parts"][0]["id"], "bp1");
    }

    #[tokio::test]
    async fn an_empty_selection_is_kept_and_an_unknown_project_is_refused() {
        let state = state_with_project();
        let app = build_router().with_state(state);
        assert_eq!(
            put_selection(&app, json!({ "view": "pcb", "items": [] })).await,
            StatusCode::NO_CONTENT
        );
        let selection = get_selection(&app).await["selection"].clone();
        assert_eq!(selection["count"], 0);

        let response = app
            .oneshot(
                Request::put("/api/v1/projects/nope/selection")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({ "view": "pcb" }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_changed_selection_is_refused_and_a_trace_explains_its_net() {
        let state = state_with_project();
        let app = build_router().with_state(state);
        let body = json!({ "view": "pcb", "active_side": "back", "items": [{ "kind": "trace", "id": "t1" }] });
        assert_eq!(
            put_selection(&app, body.clone()).await,
            StatusCode::NO_CONTENT
        );
        let first = get_selection(&app).await;
        let seq = first["selection"]["seq"].as_u64().unwrap();
        assert_eq!(first["selection"]["active_side"], "back");
        let connection = &first["selection"]["items"][0]["connection"];
        assert_eq!(connection["net"], "N1");
        assert_eq!(connection["schematic_pins"], json!(["R1.2", "R2.1"]));
        // No footprint geometry here, so the copper reaches no pad: both listed,
        // and R2 is not on the board at all.
        assert_eq!(
            connection["schematic_pins_not_reached"],
            json!(["R1.2", "R2.1"])
        );
        assert_eq!(connection["schematic_pins_unplaced"], json!(["R2.1"]));

        // The person selects something else; the old instruction must not apply.
        assert_eq!(put_selection(&app, body).await, StatusCode::NO_CONTENT);
        let stale = app
            .clone()
            .oneshot(
                Request::get(format!("/api/v1/projects/sel/selection?expect_seq={seq}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stale.status(), StatusCode::CONFLICT);
    }
}
