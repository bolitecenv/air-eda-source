use crate::{AppState, ComponentFootprint};
use axum::http::StatusCode;
use std::collections::HashMap;

use crate::{FootprintBody, FootprintModel, FootprintPad};
use axum::body::Body;
use axum::http::Request;
use core_rs::{BoardPart, BoardTrace, Component, Net, Project};
use serde_json::{json, Value};
use tower::ServiceExt;

fn library() -> HashMap<String, ComponentFootprint> {
    HashMap::from([(
        "TEST_PAD".to_string(),
        ComponentFootprint {
            id: "TEST_PAD".to_string(),
            footprint_ref: Some("TEST_PAD".into()),
            footprint_model: Some(FootprintModel {
                width: 40.0,
                height: 40.0,
                body: FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: 40.0,
                    height: 40.0,
                    round: None,
                },
                pads: vec![FootprintPad {
                    pin: "1".to_string(),
                    x: 15.0,
                    y: 15.0,
                    width: 10.0,
                    height: 10.0,
                    round: None,
                    shape: None,
                    angle: None,
                    roundrect_rratio: None,
                    plated_through: None,
                    hole_diameter: None,
                    hole_shape: None,
                    hole_width: None,
                    hole_height: None,
                    opposite_side: None,
                }],
                silk: vec![],
            }),
            ..Default::default()
        },
    )])
}

async fn state() -> AppState {
    let root = std::env::temp_dir().join(format!(
        "air-eda-project-preview-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let paths = crate::LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    let state = AppState::new(
        paths,
        String::new(),
        std::sync::Arc::new(crate::db::ProjectDb::open(&root.join("p.sqlite")).unwrap()),
    );
    *state.footprints.write().await = library();
    let mut project = Project::new("remap");
    for id in ["r1", "r2"] {
        project.schematic.components.push(Component {
            id: id.into(),
            refdes: id.to_uppercase(),
            value: "x".into(),
            footprint_ref: Some("TEST_PAD".into()),
            symbol_ref: None,
        });
        project.board.parts.push(BoardPart {
            lock: None,
            id: format!("bp-{id}"),
            component_id: id.into(),
            component_path: None,
            source_key: None,
            refdes: id.to_uppercase(),
            footprint_ref: "TEST_PAD".into(),
            x: if id == "r1" { 0.0 } else { 200.0 },
            y: 0.0,
            layer: "front".into(),
            rotation: 0.0,
            flipped: false,
        });
    }
    project.schematic.nets.push(Net {
        name: "A".into(),
        pins: vec!["r1:1".into(), "r2:1".into()],
    });
    project.schematic.synchronize_top_module_from_legacy_view();
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "a-1".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("A".into()),
        x1: 20.0,
        y1: 20.0,
        x2: 220.0,
        y2: 20.0,
    });
    state.projects.write().await.insert("remap".into(), project);
    state
}

#[tokio::test]
async fn provenance_reparenting_retains_findings_without_hiding_changes() {
    let state = state().await;
    let before = state.projects.read().await["remap"].clone();
    let mut after = before.clone();
    let top_id = after.schematic.top_module_id.clone();
    let mut child = after.schematic.modules[&top_id].clone();
    child.id = "child".into();
    child.components.retain(|c| c.id == "r1");
    child.nets.clear();
    child.layout = Default::default();
    after.schematic.modules.insert("child".into(), child);
    let top = after.schematic.modules.get_mut(&top_id).unwrap();
    top.components.retain(|c| c.id != "r1");
    top.instances.push(
        serde_json::from_value(json!({
            "id":"sub", "refdes":"SUB", "module_id":"child", "expected_interface_version":1
        }))
        .unwrap(),
    );
    after.schematic.synchronize_legacy_view_from_top();
    let old: core_rs::ValidationIssue = serde_json::from_value(json!({
        "code":"MFG_CRITICAL_PART_UNVERIFIED", "severity":"error",
        "message":"R1 pending", "hint":null, "location":{"component_id":"/top/c/r1"}
    }))
    .unwrap();
    let mut moved = old.clone();
    moved.location.as_mut().unwrap().component_id = Some("/top/i/sub/c/r1".into());
    let baseline =
        super::relocated_provenance_baseline(&before, &after, std::slice::from_ref(&old));
    assert!(super::new_issues(&baseline, &[moved.clone()]).is_empty());
    let mut changed_finding = moved.clone();
    changed_finding.message = "R1 missing evidence".into();
    assert_eq!(super::new_issues(&baseline, &[changed_finding]).len(), 1);
    after.schematic.modules.get_mut("child").unwrap().components[0].footprint_ref =
        Some("OTHER".into());
    let baseline =
        super::relocated_provenance_baseline(&before, &after, std::slice::from_ref(&old));
    assert_eq!(super::new_issues(&baseline, &[moved.clone()]).len(), 1);
    after.schematic.modules.get_mut("child").unwrap().components[0].footprint_ref =
        Some("TEST_PAD".into());
    let mut duplicate = after.schematic.modules[&top_id].instances[0].clone();
    duplicate.id = "second".into();
    after
        .schematic
        .modules
        .get_mut(&top_id)
        .unwrap()
        .instances
        .push(duplicate);
    let baseline = super::relocated_provenance_baseline(&before, &after, &[old]);
    assert_eq!(super::new_issues(&baseline, &[moved]).len(), 1);
}

async fn preview(state: &AppState, operations: Value) -> Value {
    let response = crate::build_router()
        .with_state(state.clone())
        .oneshot(
            Request::post("/api/v1/projects/remap/changeset-preview")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "id": "cs", "author": "t", "created_at": "", "operations": operations })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn placement_autoroute_preview_preserves_board_and_returns_candidates() {
    let state = state().await;
    let before = serde_json::to_value(&state.projects.read().await["remap"].board).unwrap();
    for route_field in ["nets", "net_order"] {
        let mut request = json!({
            "operations": [{"op":"move_part", "part_id":"bp-r1", "x":0.0, "y":0.0}],
            "max_iterations":1
        });
        request[route_field] = json!(["A"]);
        let response = crate::build_router()
            .with_state(state.clone())
            .oneshot(
                Request::post("/api/v1/projects/remap/board/placement-autoroute-preview")
                    .header("content-type", "application/json")
                    .body(Body::from(request.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(body["preview"]["candidate_id"].is_string(), "{body}");
        assert!(body["operations"].is_array(), "{body}");
        assert!(body["route"].is_object(), "{body}");
        assert_eq!(
            before,
            serde_json::to_value(&state.projects.read().await["remap"].board).unwrap()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn placement_autoroute_preview_over_http_keeps_project_unchanged() {
    use std::io::{Read, Write};
    let state = state().await;
    let before = serde_json::to_value(&state.projects.read().await["remap"].board).unwrap();
    let app = crate::build_router().with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let response = tokio::task::spawn_blocking(move || {
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        socket.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        let body = json!({
            "operations": [{"op":"move_part", "part_id":"bp-r1", "x":0.0, "y":0.0}],
            "nets":["A"], "max_iterations":1
        }).to_string();
        write!(socket, "POST /api/v1/projects/remap/board/placement-autoroute-preview HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        response
    }).await.unwrap();
    server.abort();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let body: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert!(body["preview"]["candidate_id"].is_string(), "{body}");
    assert_eq!(
        before,
        serde_json::to_value(&state.projects.read().await["remap"].board).unwrap()
    );
}

#[tokio::test]
async fn a_pin_remap_without_its_copper_repair_is_not_safe() {
    let state = state().await;
    let remap = json!({ "op": "set_pin_net", "net_name": "B", "pin": "r1:1" });

    let half = preview(&state, json!([remap])).await;
    assert_eq!(half["safe_to_apply"], false, "{half}");
    assert_eq!(half["stranded_copper"][0]["id"], "a-1");
    assert_eq!(half["stranded_copper"][0]["pad_net"], "B");
    assert!(half["pin_net_changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| change["before"] == "A" && change["after"] == "B"));

    let whole = preview(
        &state,
        json!([remap, { "op": "remove_trace", "trace_id": "a-1" }]),
    )
    .await;
    assert_eq!(whole["stranded_copper"], json!([]), "{whole}");
    assert!(whole["candidate_id"].is_string());
    assert_eq!(whole["safe_to_apply"], true, "{}", whole["blockers"]);

    // Nothing was written by either preview.
    assert_eq!(state.projects.read().await["remap"].board.traces.len(), 1);
}

#[tokio::test]
async fn project_change_allows_relocated_unrouted_marker() {
    let state = state().await;
    state
        .projects
        .write()
        .await
        .get_mut("remap")
        .unwrap()
        .board
        .traces
        .clear();
    let candidate = preview(
        &state,
        json!([{ "op": "move_part", "part_id": "bp-r1", "x": 400.0, "y": 0.0 }]),
    )
    .await;
    assert!(
        candidate["board"]["new_issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["code"] == "BOARD_NET_UNROUTED"),
        "{candidate}"
    );
    assert_eq!(candidate["safe_to_apply"], true, "{candidate}");
    assert!(candidate["board"]["regression_issues"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["code"] != "BOARD_NET_UNROUTED"));
}

#[tokio::test]
async fn placing_a_new_part_reports_unrouted_updates_but_still_blocks_collision() {
    let state = state().await;
    let part = {
        let mut projects = state.projects.write().await;
        let project = projects.get_mut("remap").unwrap();
        project.board.traces.clear();
        let mut component = project.schematic.components[0].clone();
        component.id = "r3".into();
        component.refdes = "R3".into();
        project.schematic.components.push(component);
        project.schematic.nets[0].pins.push("r3:1".into());
        project.schematic.synchronize_top_module_from_legacy_view();
        let mut part = project.board.parts[0].clone();
        part.id = "bp-r3".into();
        part.component_id = "r3".into();
        part.refdes = "R3".into();
        part.x = 400.0;
        part
    };
    let candidate = preview(&state, json!([{ "op": "place_part", "part": part }])).await;
    assert_eq!(candidate["safe_to_apply"], true, "{candidate}");
    assert!(candidate["board"]["new_issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["code"] == "BOARD_NET_UNROUTED"));
    assert!(candidate["board"]["regression_issues"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(candidate["board"]["affected_nets"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["net_name"] == "A"));
    let mut collision = part.clone();
    collision.x = 0.0;
    let rejected = preview(&state, json!([{ "op": "place_part", "part": collision }])).await;
    assert_eq!(rejected["safe_to_apply"], false, "{rejected}");
    assert!(rejected["board"]["regression_issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["code"] != "BOARD_NET_UNROUTED"));
    assert_eq!(state.projects.read().await["remap"].board.parts.len(), 2);
}

#[tokio::test]
async fn a_copper_island_names_the_pads_it_reaches_and_any_foreign_pad() {
    use crate::common::connectivity::{copper_island, IslandSeed};
    let state = state().await;
    let library = library();
    let mut project = state.projects.read().await["remap"].clone();
    let island = copper_island(&project, &library, IslandSeed::Trace("a-1")).unwrap();
    assert_eq!(island.pads_reached, vec!["R1.1", "R2.1"]);
    assert!(island.foreign_pads_touched.is_empty());

    core_rs::apply_changeset(
        &mut project,
        &core_rs::ChangeSet {
            id: "x".into(),
            author: "t".into(),
            rationale: None,
            created_at: String::new(),
            operations: vec![core_rs::ChangeSetOperation::SetPinNet {
                net_name: "B".into(),
                pin: "r1:1".into(),
            }],
        },
    )
    .unwrap();
    let island = copper_island(&project, &library, IslandSeed::Trace("a-1")).unwrap();
    assert_eq!(island.pads_reached, vec!["R2.1"]);
    assert_eq!(island.foreign_pads_touched, vec!["R1.1 (B)"]);
}

#[tokio::test]
async fn a_pinned_project_footprint_is_judged_with_its_own_pads() {
    let state = state().await;
    // The same id as the shared footprint, with pad 1 moved off the track.
    let moved = json!({
        "op": "set_project_library_footprint",
        "id": "TEST_PAD",
        "footprint": {
            "ref": "TEST_PAD", "name": "TEST_PAD", "units": "canvas", "width": 40.0, "height": 40.0,
            "body": {"x": 0.0, "y": 0.0, "width": 40.0, "height": 40.0},
            "pads": [{"pin": "1", "x": 15.0, "y": 32.0, "width": 6.0, "height": 6.0}]
        }
    });
    let result = preview(&state, json!([moved])).await;
    // Judged with the old pads, the track would still join both parts.
    assert_eq!(result["safe_to_apply"], false, "{result}");
    assert!(
        result["board"]["affected_nets"]
            .to_string()
            .contains("\"A\""),
        "{}",
        result["board"]
    );
    let project = &state.projects.read().await["remap"];
    assert!(project.library.footprints.is_empty());
}

/// A module outside the top-level expansion: "side" has no drawing, "edge"
/// has a free GND label, so its nets are rebuilt from geometry.
async fn add_side_modules(state: &AppState) {
    let mut projects = state.projects.write().await;
    let project = projects.get_mut("remap").unwrap();
    for (id, drawn) in [("side", false), ("edge", true)] {
        let mut module: core_rs::SchematicModule = serde_json::from_value(json!({
            "id": id, "name": id, "interface_version": 1, "description": null,
            "ports": [], "components": [{"id": "j1", "refdes": "J1", "value": "x", "footprint_ref": "TEST_PAD", "symbol_ref": null}],
            "instances": [], "nets": [], "layout": {}
        }))
        .unwrap();
        if drawn {
            module.layout.labels.insert(
                "netlabel:0:GND".into(),
                core_rs::WirePoint { x: 500.0, y: 500.0 },
            );
        }
        project.schematic.modules.insert(id.into(), module);
    }
}

async fn post(state: &AppState, path: &str, operations: Value) -> (StatusCode, Value) {
    let response = crate::build_router()
        .with_state(state.clone())
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "id": "cs", "author": "t", "created_at": "", "operations": operations })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_module_pin_connection_the_drawing_drops_is_refused() {
    let state = state().await;
    add_side_modules(&state).await;
    let connect = json!([{"op": "connect_module_component_pin", "module_id": "edge", "net_name": "GND", "component_id": "j1", "pin": "1"}]);
    for path in [
        "/api/v1/projects/remap/changeset-preview",
        "/api/v1/projects/remap/changesets",
    ] {
        let (status, body) = post(&state, path, connect.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {body}");
        let error = body["error"].as_str().unwrap_or_default();
        assert!(error.contains("GND lost edge/j1:1"), "{path}: {error}");
        assert!(error.contains("place the symbol unit"), "{path}: {error}");
    }
    let project = &state.projects.read().await["remap"];
    assert!(project.schematic.modules["edge"].nets.is_empty());
}

#[tokio::test]
async fn module_pin_changes_cover_modules_outside_the_top_expansion() {
    let state = state().await;
    add_side_modules(&state).await;
    let result = preview(
        &state,
        json!([{"op": "connect_module_component_pin", "module_id": "side", "net_name": "N", "component_id": "j1", "pin": "1"}]),
    )
    .await;
    assert_eq!(result["pin_net_changes"], json!([]), "{result}");
    assert_eq!(
        result["module_pin_net_changes"],
        json!([{"module_id": "side", "pin": "j1:1", "before": null, "after": "N"}]),
        "{result}"
    );
    // Connecting then disconnecting in one ChangeSet asks for nothing.
    let (status, body) = post(
        &state,
        "/api/v1/projects/remap/changeset-preview",
        json!([
            {"op": "connect_module_component_pin", "module_id": "edge", "net_name": "GND", "component_id": "j1", "pin": "1"},
            {"op": "disconnect_module_endpoint", "module_id": "edge", "net_name": "GND", "endpoint": {"kind": "component_pin", "component_id": "j1", "pin": "1"}}
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
