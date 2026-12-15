use super::*;
use crate::projects::guard_preview_board_ids;
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn quick_drag_route_uses_clear_octilinear_path_and_rejects_obstacles() {
    let mut project = Project::new("quick-drag");
    let resolved = ResolvedInteractiveRoute {
        curve: None,
        net_name: "SIG".into(),
        layer: "front_copper".into(),
        width: 2.0,
        start: InteractiveRoutePoint { x: 100.0, y: 100.0 },
        end: InteractiveRoutePoint { x: 200.0, y: 100.0 },
        end_anchor: None,
        endpoint_pad_centres: vec![],
        end_on_copper: true,
        end_split_trace: None,
    };
    let path = quick_interactive_leg(&project, &[], &resolved).unwrap();
    assert_eq!(path.len(), 1);
    assert_eq!(
        (path[0].x1, path[0].y1, path[0].x2, path[0].y2),
        (100.0, 100.0, 200.0, 100.0)
    );
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "blocker".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("OTHER".into()),
        x1: 150.0,
        y1: 60.0,
        x2: 150.0,
        y2: 140.0,
    });
    assert!(quick_interactive_leg(&project, &[], &resolved).is_none());
    let mut reroute = resolved.clone();
    let (path, complete) =
        interactive_route_segments_on(&project, &[], &mut reroute, true, true).unwrap();
    assert!(complete && path.len() > 1);
    for segment in path {
        assert!(
            segment_segment_distance(
                (segment.x1, segment.y1),
                (segment.x2, segment.y2),
                (150.0, 60.0),
                (150.0, 140.0)
            ) > 2.0
        );
    }
}

#[tokio::test]
async fn bus_route_avoids_obstacles_and_keeps_all_members_connected() {
    let state = via_command_test_state();
    let mut project = Project::new("bus-route-test");
    state.footprints.write().await.insert("Test:Pad".into(),ComponentFootprint {
        footprint_ref:Some("Test:Pad".into()),
        footprint_model:Some(serde_json::from_value(serde_json::json!({"width":10,"height":10,"body":{"x":0,"y":0,"width":10,"height":10},"pads":[{"pin":"1","x":5,"y":5,"width":4,"height":4}]})).unwrap()),
        ..Default::default()
    });
    for (name, y) in [("A", 100.), ("B", 120.)] {
        project.schematic.components.push(serde_json::from_value(serde_json::json!({"id":name,"refdes":name,"value":"test","footprint_ref":"Test:Pad"})).unwrap());
        project.schematic.nets.push(Net {
            name: name.into(),
            pins: vec![format!("{name}:1")],
        });
        project.board.parts.push(BoardPart {
            id: name.into(),
            component_id: name.into(),
            component_path: None,
            source_key: None,
            refdes: name.into(),
            footprint_ref: "Test:Pad".into(),
            x: 55.,
            y: y - 5.,
            rotation: 0.,
            flipped: false,
            layer: "front".into(),
            lock: None,
        });
    }
    let trace = |id: &str, net: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some(net.into()),
        x1,
        y1,
        x2,
        y2,
    };
    project.board.traces = vec![
        trace("a", "A", 60., 100., 100., 100.),
        trace("b", "B", 60., 120., 100., 120.),
        trace("obstacle", "OTHER", 200., 80., 200., 140.),
    ];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let source = |net: &str, tip: &str, y: f64| BusRouteSource {
        component_id: String::new(),
        component_path: None,
        pin: String::new(),
        net_name: net.into(),
        x: 100.,
        y,
        width: 2.,
        tip_trace_id: Some(tip.into()),
        start_via_id: None,
    };
    let request = BusRouteRequest {
        sources: vec![source("A", "a", 100.), source("B", "b", 120.)],
        layer: "front_copper".into(),
        end_x: 300.,
        end_y: 100.,
        destination_pad: false,
    };
    let response = preview_bus_route(
        Path("bus-route-test".into()),
        State(state.clone()),
        Json(request.clone()),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["members"].as_array().unwrap().len(), 2);
    let before = serde_json::to_value(&state.projects.read().await["bus-route-test"]).unwrap();
    let context = bus_route_context(
        Path("bus-route-test".into()),
        State(state.clone()),
        Json(request.clone()),
    )
    .await
    .into_response();
    assert_eq!(context.status(), StatusCode::OK);
    assert_eq!(context.headers()["cache-control"], "no-store");
    let snapshot: route_preview_rs::bus::Snapshot = serde_json::from_slice(
        &axum::body::to_bytes(context.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    let local =
        serde_json::to_value(snapshot.preview(request.end_x, request.end_y).unwrap()).unwrap();
    assert_eq!(local["traces"], body["traces"]);
    assert_eq!(local["members"], body["members"]);
    assert!(local.get("preview").is_none());
    assert!(local.get("candidate_id").is_none());
    assert_eq!(
        serde_json::to_value(&state.projects.read().await["bus-route-test"]).unwrap(),
        before
    );
    let mut stale = request.clone();
    stale.sources[0].tip_trace_id = Some("missing-tip".into());
    let rejected = preview_bus_route(
        Path("bus-route-test".into()),
        State(state.clone()),
        Json(stale),
    )
    .await
    .into_response();
    assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        serde_json::to_value(&state.projects.read().await["bus-route-test"]).unwrap(),
        before
    );
    let routed = body["traces"].as_array().unwrap();
    assert!(routed.len() > 2);
    for t in routed {
        let p = (t["x1"].as_f64().unwrap(), t["y1"].as_f64().unwrap());
        let q = (t["x2"].as_f64().unwrap(), t["y2"].as_f64().unwrap());
        assert!(
            segment_segment_distance(p, q, (200., 80.), (200., 140.)) > 2.0,
            "{t}"
        );
    }
    assert_eq!(
        state.projects.read().await["bus-route-test"]
            .board
            .traces
            .len(),
        3
    );
    let blocked = BusRouteRequest {
        sources: vec![source("A", "a", 100.), source("B", "b", 120.)],
        layer: "front_copper".into(),
        end_x: 200.,
        end_y: 100.,
        destination_pad: false,
    };
    let response = preview_bus_route(
        Path("bus-route-test".into()),
        State(state.clone()),
        Json(blocked),
    )
    .await
    .into_response();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        state.projects.read().await["bus-route-test"]
            .board
            .traces
            .len(),
        3
    );
}

#[tokio::test]
async fn drag_endpoint_keeps_a_branch_connected_at_its_original_junction() {
    let state = via_command_test_state();
    let mut project = Project::new("endpoint-branch");
    let trace = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.,
        net_name: Some("SIG".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let selected = trace("selected", 100., 100., 200., 100.);
    project.board.traces = vec![
        selected.clone(),
        trace("branch-a", 200., 100., 250., 100.),
        trace("branch-b", 200., 100., 200., 50.),
    ];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let request = DragRouteRequest {
        traces: vec![selected],
        picked_id: "selected".into(),
        grab_x: 200.,
        grab_y: 100.,
        cursor_x: 200.,
        cursor_y: 130.,
        drag_endpoint: Some("end".into()),
    };
    let response = preview_drag_route(
        Path("endpoint-branch".into()),
        State(state.clone()),
        Json(request),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["removed_trace_ids"], serde_json::json!(["selected"]));
    let routes = body["traces"].as_array().unwrap();
    assert!(
        routes.iter().any(|t| t["x1"] == 200. && t["y1"] == 100.),
        "{body}"
    );
    assert_eq!(
        routes
            .iter()
            .filter(|t| t["x2"] == 200. && t["y2"] == 130.)
            .count(),
        2,
        "{body}"
    );
    assert_eq!(
        state.projects.read().await["endpoint-branch"]
            .board
            .traces
            .len(),
        3
    );
}

#[tokio::test]
async fn drag_endpoint_recalculates_both_sides_of_a_corner() {
    let state = via_command_test_state();
    let mut project = Project::new("endpoint-corner");
    let trace = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64, width: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width,
        net_name: Some("SIG".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let selected = trace("selected", 100., 100., 200., 100., 2.);
    project.board.traces = vec![
        selected.clone(),
        trace("adjacent", 200., 100., 250., 150., 3.),
    ];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let request = DragRouteRequest {
        traces: vec![selected],
        picked_id: "selected".into(),
        grab_x: 200.,
        grab_y: 100.,
        cursor_x: 200.,
        cursor_y: 130.,
        drag_endpoint: Some("end".into()),
    };
    let response = preview_drag_route(
        Path("endpoint-corner".into()),
        State(state.clone()),
        Json(request),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["removed_trace_ids"],
        serde_json::json!(["selected", "adjacent"])
    );
    let routes = body["traces"].as_array().unwrap();
    assert!(
        routes
            .iter()
            .any(|t| t["x1"] == 100. && t["y1"] == 100. && t["width"] == 2.),
        "{body}"
    );
    assert!(
        routes
            .iter()
            .any(|t| t["x1"] == 250. && t["y1"] == 150. && t["width"] == 3.),
        "{body}"
    );
    assert_eq!(
        routes
            .iter()
            .filter(|t| t["x2"] == 200. && t["y2"] == 130.)
            .count(),
        2,
        "{body}"
    );
    assert_eq!(
        state.projects.read().await["endpoint-corner"]
            .board
            .traces
            .len(),
        2
    );
}

#[tokio::test]
async fn drag_endpoint_recalculates_both_sides_of_sub_width_offset_corner() {
    let state = via_command_test_state();
    let mut project = Project::new("endpoint-offset-corner");
    let selected = BoardTrace {
        bulge: 0.0,
        id: "selected".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 90.05,
        y1: 181.6,
        x2: 71.85,
        y2: 181.6,
    };
    let adjacent = BoardTrace {
        bulge: 0.0,
        id: "adjacent".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 71.75,
        y1: 181.5,
        x2: 77.75,
        y2: 175.5,
    };
    project.board.traces = vec![selected.clone(), adjacent];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let request = DragRouteRequest {
        traces: vec![selected],
        picked_id: "selected".into(),
        grab_x: 71.85,
        grab_y: 181.6,
        cursor_x: 74.0,
        cursor_y: 184.0,
        drag_endpoint: Some("end".into()),
    };
    let response = preview_drag_route(
        Path("endpoint-offset-corner".into()),
        State(state.clone()),
        Json(request),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["removed_trace_ids"],
        serde_json::json!(["selected", "adjacent"])
    );
    let routes = body["traces"].as_array().unwrap();
    assert!(
        routes.iter().any(|t| t["x1"] == 90.05 && t["y1"] == 181.6),
        "{body}"
    );
    assert!(
        routes.iter().any(|t| t["x1"] == 77.75 && t["y1"] == 175.5),
        "{body}"
    );
    assert_eq!(
        routes
            .iter()
            .filter(|t| {
                (t["x2"].as_f64().unwrap() - 74.0).abs() < 1e-6
                    && (t["y2"].as_f64().unwrap() - 184.0).abs() < 1e-6
            })
            .count(),
        2,
        "{body}"
    );
}

#[tokio::test]
async fn drag_off_grid_pad_corner_across_all_directions_has_zero_dfm_regressions() {
    let state = via_command_test_state();
    let mut project = Project::new("off-grid-pad-corner");
    state.footprints.write().await.insert(
        "Test:J1Pad".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:J1Pad".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 20,
                    "height": 20,
                    "body": {"x": 0, "y": 0, "width": 20, "height": 20},
                    "pads": [{"pin": "A5", "x": 10, "y": 10, "width": 14.5, "height": 3.0}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    state.footprints.write().await.insert(
        "Test:ViaPad".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:ViaPad".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 10,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 10},
                    "pads": [{"pin": "1", "x": 5, "y": 5, "width": 5.0, "height": 5.0, "plated_through": true, "hole_diameter": 2.5}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "J1", "refdes": "J1", "value": "USB", "footprint_ref": "Test:J1Pad"}),
        )
        .unwrap(),
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "R1", "refdes": "R1", "value": "5.1k", "footprint_ref": "Test:ViaPad"}),
        )
        .unwrap(),
    );
    project.schematic.nets.push(Net {
        name: "USB_CC1".into(),
        pins: vec!["J1:A5".into(), "R1:1".into()],
    });
    project.board.parts.push(BoardPart {
        id: "J1".into(),
        component_id: "J1".into(),
        component_path: None,
        source_key: None,
        refdes: "J1".into(),
        footprint_ref: "Test:J1Pad".into(),
        x: 72.80,
        y: 170.1,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.board.parts.push(BoardPart {
        id: "R1".into(),
        component_id: "R1".into(),
        component_path: None,
        source_key: None,
        refdes: "R1".into(),
        footprint_ref: "Test:ViaPad".into(),
        x: 102.5,
        y: 168.0,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.design_rules.min_clearance = 1.5;
    project.board.vias.push(BoardVia {
        id: "v-cc1".into(),
        x: 77.75,
        y: 175.5,
        diameter: 6.0,
        drill: 2.5,
        net_name: Some("USB_CC1".into()),
        stack: None,
    });
    let seg673 = BoardTrace {
        bulge: 0.0,
        id: "ar-USB_CC1-673".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 90.05,
        y1: 181.6,
        x2: 71.85,
        y2: 181.6,
    };
    let seg675 = BoardTrace {
        bulge: 0.0,
        id: "ar-USB_CC1-675".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 71.75,
        y1: 181.5,
        x2: 77.75,
        y2: 175.5,
    };
    let back = BoardTrace {
        bulge: 0.0,
        id: "ar-USB_CC1-back".into(),
        layer: "back_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 77.75,
        y1: 175.5,
        x2: 110.0,
        y2: 175.5,
    };
    let blocker = BoardTrace {
        bulge: 0.0,
        id: "diff-usb_conn_dp_dm-n-branch-0-2".into(),
        layer: "front_copper".into(),
        width: 2.5,
        net_name: Some("USB_CONN_DM".into()),
        x1: 77.0,
        y1: 186.6,
        x2: 90.05,
        y2: 186.6,
    };
    project.board.traces = vec![seg673, seg675.clone(), back, blocker];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    for (label, drag_endpoint, grab_x, grab_y, cursor_x, cursor_y) in [
        ("start-left", Some("start"), 71.75, 181.5, 68.0, 181.5),
        ("start-up-left", Some("start"), 71.75, 181.5, 70.0, 179.0),
        ("start-right", Some("start"), 71.75, 181.5, 75.0, 181.5),
        ("start-down", Some("start"), 71.75, 181.5, 71.75, 184.0),
        ("end-up-right", Some("end"), 77.75, 175.5, 79.0, 174.0),
        ("end-down-left", Some("end"), 77.75, 175.5, 76.0, 177.0),
        ("mid-drag", None, 74.75, 178.5, 72.0, 176.0),
    ] {
        let request = DragRouteRequest {
            traces: vec![seg675.clone()],
            picked_id: "ar-USB_CC1-675".into(),
            grab_x,
            grab_y,
            cursor_x,
            cursor_y,
            drag_endpoint: drag_endpoint.map(Into::into),
        };
        let response = preview_drag_route(
            Path("off-grid-pad-corner".into()),
            State(state.clone()),
            Json(request),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{label}: {body}");
        assert_eq!(body["preview"]["safe_to_apply"], true, "{label}: {body}");
        assert_eq!(
            body["preview"]["regression_issue_count"], 0,
            "{label}: {body}"
        );
    }
}

#[tokio::test]
async fn drag_chained_terminal_stubs_retract_cleanly_toward_via_and_pad() {
    let state = via_command_test_state();
    let mut project = Project::new("chained-terminal-stubs");
    state.footprints.write().await.insert(
        "Test:J1Dual".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:J1Dual".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 20,
                    "height": 20,
                    "body": {"x": 0, "y": 0, "width": 20, "height": 20},
                    "pads": [
                        {"pin": "A5", "x": 10, "y": 10, "width": 14.5, "height": 3.0},
                        {"pin": "B8", "x": 10, "y": 5, "width": 14.5, "height": 3.0}
                    ]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    state.footprints.write().await.insert(
        "Test:ViaPad".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:ViaPad".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 10,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 10},
                    "pads": [{"pin": "1", "x": 5, "y": 5, "width": 5.0, "height": 5.0, "plated_through": true, "hole_diameter": 2.5}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "J1", "refdes": "J1", "value": "USB", "footprint_ref": "Test:J1Dual"}),
        )
        .unwrap(),
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "R1", "refdes": "R1", "value": "5.1k", "footprint_ref": "Test:ViaPad"}),
        )
        .unwrap(),
    );
    project.schematic.nets.push(Net {
        name: "USB_CC1".into(),
        pins: vec!["J1:A5".into(), "R1:1".into()],
    });
    project.board.parts.push(BoardPart {
        id: "J1".into(),
        component_id: "J1".into(),
        component_path: None,
        source_key: None,
        refdes: "J1".into(),
        footprint_ref: "Test:J1Dual".into(),
        x: 72.80,
        y: 170.1,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.board.parts.push(BoardPart {
        id: "R1".into(),
        component_id: "R1".into(),
        component_path: None,
        source_key: None,
        refdes: "R1".into(),
        footprint_ref: "Test:ViaPad".into(),
        x: 102.5,
        y: 168.0,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.design_rules.min_clearance = 1.5;
    project.board.vias.push(BoardVia {
        id: "arv-USB_CC1-74".into(),
        x: 77.75,
        y: 175.5,
        diameter: 6.0,
        drill: 2.5,
        net_name: Some("USB_CC1".into()),
        stack: None,
    });
    let stub_via = BoardTrace {
        bulge: 0.0,
        id: "drag-trace-1".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 77.75,
        y1: 175.5,
        x2: 76.86318902247916,
        y2: 176.3868109775208,
    };
    let seg2 = BoardTrace {
        bulge: 0.0,
        id: "drag-trace-2".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 76.86318902247916,
        y1: 176.3868109775208,
        x2: 76.86318902247916,
        y2: 181.6770998915098,
    };
    let stub_pad = BoardTrace {
        bulge: 0.0,
        id: "drag-trace-3".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 90.05,
        y1: 181.6,
        x2: 89.9729,
        y2: 181.6771,
    };
    let seg4 = BoardTrace {
        bulge: 0.0,
        id: "drag-trace-4".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 89.9729,
        y1: 181.6771,
        x2: 76.86318902247916,
        y2: 181.6770998915098,
    };
    let back = BoardTrace {
        bulge: 0.0,
        id: "ar-clean-193".into(),
        layer: "back_copper".into(),
        width: 1.6,
        net_name: Some("USB_CC1".into()),
        x1: 77.75,
        y1: 175.5,
        x2: 110.0,
        y2: 175.5,
    };
    let blocker = BoardTrace {
        bulge: 0.0,
        id: "diff-usb_conn_dp_dm-n-branch-0-2".into(),
        layer: "front_copper".into(),
        width: 2.5,
        net_name: Some("USB_CONN_DM".into()),
        x1: 77.0,
        y1: 186.6,
        x2: 90.05,
        y2: 186.6,
    };
    project.board.traces = vec![stub_via, seg2.clone(), stub_pad, seg4, back, blocker];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    for (label, ep, cx, cy) in [
        ("end->(78.0, 181.6)", "end", 78.0, 181.6),
        ("end->(80.0, 181.6)", "end", 80.0, 181.6),
        ("end->(82.0, 181.6)", "end", 82.0, 181.6),
        ("end->(80.0, 179.0)", "end", 80.0, 179.0),
        ("end->(77.75, 179.0)", "end", 77.75, 179.0),
        ("end->(77.75, 181.6)", "end", 77.75, 181.6),
        ("end->(71.5, 181.5)", "end", 71.5, 181.5),
        ("end->(72.0, 181.6)", "end", 72.0, 181.6),
        ("start->(77.75, 175.5)", "start", 77.75, 175.5),
        ("start->(75.0, 175.5)", "start", 75.0, 175.5),
        ("start->(72.0, 175.5)", "start", 72.0, 175.5),
    ] {
        let (gx, gy) = if ep == "start" {
            (seg2.x1, seg2.y1)
        } else {
            (seg2.x2, seg2.y2)
        };
        let request = DragRouteRequest {
            traces: vec![seg2.clone()],
            picked_id: "drag-trace-2".into(),
            grab_x: gx,
            grab_y: gy,
            cursor_x: cx,
            cursor_y: cy,
            drag_endpoint: Some(ep.into()),
        };
        let response = preview_drag_route(
            Path("chained-terminal-stubs".into()),
            State(state.clone()),
            Json(request),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{label}: {body}");
        assert_eq!(body["preview"]["safe_to_apply"], true, "{label}: {body}");
        assert_eq!(
            body["preview"]["regression_issue_count"], 0,
            "{label}: {body}"
        );
    }

    for (label, cx, cy) in [
        ("merge-80-179", 80.0, 179.0),
        ("merge-mid", 80.25322513967896, 179.33174245351367),
        ("merge-near-corner", 81.8, 180.88),
    ] {
        let request = DragRouteRequest {
            traces: vec![seg2.clone()],
            picked_id: "drag-trace-2".into(),
            grab_x: seg2.x2,
            grab_y: seg2.y2,
            cursor_x: cx,
            cursor_y: cy,
            drag_endpoint: Some("end".into()),
        };
        let response = preview_drag_route(
            Path("chained-terminal-stubs".into()),
            State(state.clone()),
            Json(request),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{label}: {body}");
        assert_eq!(body["preview"]["safe_to_apply"], true, "{label}: {body}");
        assert_eq!(
            body["preview"]["regression_issue_count"], 0,
            "{label}: {body}"
        );
        let traces = body["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 3, "collinear split should merge: {label}: {body}");
        let has_target_vertex = traces.iter().any(|t| {
            let x1 = t["x1"].as_f64().unwrap();
            let y1 = t["y1"].as_f64().unwrap();
            let x2 = t["x2"].as_f64().unwrap();
            let y2 = t["y2"].as_f64().unwrap();
            (x1 - cx).hypot(y1 - cy) < 1e-3 || (x2 - cx).hypot(y2 - cy) < 1e-3
        });
        assert!(
            !has_target_vertex,
            "merged diagonal must not retain an intermediate vertex at target: {label}: {body}"
        );
    }

    // Also verify dragging an already-split short (< 4.8-unit) diagonal corner
    // merges cleanly without falsely treating the continuation at `far` as a T-junction.
    {
        let split_1 = BoardTrace {
            bulge: 0.0,
            id: "drag-trace-1".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("USB_CC1".into()),
            x1: 90.05,
            y1: 181.6,
            x2: 82.52148268616529,
            y2: 181.6,
        };
        let split_2 = BoardTrace {
            bulge: 0.0,
            id: "drag-trace-2".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("USB_CC1".into()),
            x1: 82.52148268616529,
            y1: 181.6,
            x2: 80.25322513967896,
            y2: 179.33174245351367,
        };
        let split_3 = BoardTrace {
            bulge: 0.0,
            id: "drag-trace-3".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("USB_CC1".into()),
            x1: 77.75,
            y1: 175.5,
            x2: 77.75,
            y2: 176.8285173138347,
        };
        let split_4 = BoardTrace {
            bulge: 0.0,
            id: "drag-trace-4".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("USB_CC1".into()),
            x1: 77.75,
            y1: 176.8285173138347,
            x2: 80.25322513967896,
            y2: 179.33174245351367,
        };
        let mut p = state.projects.write().await;
        let proj = p.get_mut("chained-terminal-stubs").unwrap();
        proj.board
            .traces
            .retain(|t| !t.id.starts_with("drag-trace-"));
        proj.board
            .traces
            .extend([split_1, split_2.clone(), split_3, split_4]);
    }
    for (label, cx, cy) in [
        ("already-split-mid", 80.0, 179.08),
        ("already-split-near-corner", 81.8, 180.88),
    ] {
        let request = DragRouteRequest {
            traces: vec![BoardTrace {
                bulge: 0.0,
                id: "drag-trace-2".into(),
                layer: "front_copper".into(),
                width: 1.6,
                net_name: Some("USB_CC1".into()),
                x1: 82.52148268616529,
                y1: 181.6,
                x2: 80.25322513967896,
                y2: 179.33174245351367,
            }],
            picked_id: "drag-trace-2".into(),
            grab_x: 80.25322513967896,
            grab_y: 179.33174245351367,
            cursor_x: cx,
            cursor_y: cy,
            drag_endpoint: Some("end".into()),
        };
        let response = preview_drag_route(
            Path("chained-terminal-stubs".into()),
            State(state.clone()),
            Json(request),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{label}: {body}");
        assert_eq!(body["preview"]["safe_to_apply"], true, "{label}: {body}");
        assert_eq!(
            body["preview"]["regression_issue_count"], 0,
            "{label}: {body}"
        );
        let removed = body["removed_trace_ids"].as_array().unwrap();
        for expected in ["drag-trace-2", "drag-trace-4", "drag-trace-3"] {
            assert!(
                removed.iter().any(|id| id == expected),
                "missing {expected} in {label}: {body}"
            );
        }
        let traces = body["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 2, "{label}: {body}");
        let has_target_vertex = traces.iter().any(|t| {
            let x1 = t["x1"].as_f64().unwrap();
            let y1 = t["y1"].as_f64().unwrap();
            let x2 = t["x2"].as_f64().unwrap();
            let y2 = t["y2"].as_f64().unwrap();
            (x1 - cx).hypot(y1 - cy) < 1e-3 || (x2 - cx).hypot(y2 - cy) < 1e-3
        });
        assert!(!has_target_vertex, "{label}: {body}");
    }
}

async fn setup_usb_bump_project(id: &str) -> (AppState, Vec<BoardTrace>) {
    let state = via_command_test_state();
    let mut project = Project::new(id);
    state.footprints.write().await.insert(
        "Test:U2Diff".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:U2Diff".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 20,
                    "height": 30,
                    "body": {"x": 0, "y": 0, "width": 20, "height": 30},
                    "pads": [
                        {"pin": "4", "x": 0.0, "y": 0.0, "width": 13.25, "height": 6.0},
                        {"pin": "6", "x": 0.0, "y": 19.0, "width": 13.25, "height": 6.0}
                    ]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    state.footprints.write().await.insert(
        "Test:J1Diff".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:J1Diff".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 20,
                    "height": 20,
                    "body": {"x": 0, "y": 0, "width": 20, "height": 20},
                    "pads": [
                        {"pin": "1", "x": 0.0, "y": 0.0, "width": 6.0, "height": 3.0},
                        {"pin": "2", "x": 0.0, "y": 5.0, "width": 6.0, "height": 3.0}
                    ]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "J1", "refdes": "J1", "value": "USB", "footprint_ref": "Test:J1Diff"}),
        )
        .unwrap(),
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "U2", "refdes": "U2", "value": "ESD", "footprint_ref": "Test:U2Diff"}),
        )
        .unwrap(),
    );
    project.schematic.nets.push(Net {
        name: "USB_CONN_DM".into(),
        pins: vec!["J1:1".into(), "U2:4".into()],
    });
    project.schematic.nets.push(Net {
        name: "USB_CONN_DP".into(),
        pins: vec!["J1:2".into(), "U2:6".into()],
    });
    project.board.parts.push(BoardPart {
        id: "J1".into(),
        component_id: "J1".into(),
        component_path: None,
        source_key: None,
        refdes: "J1".into(),
        footprint_ref: "Test:J1Diff".into(),
        x: 87.05,
        y: 185.1,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.board.parts.push(BoardPart {
        id: "U2".into(),
        component_id: "U2".into(),
        component_path: None,
        source_key: None,
        refdes: "U2".into(),
        footprint_ref: "Test:U2Diff".into(),
        x: 127.0,
        y: 186.75,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.design_rules.min_clearance = 1.5;
    project
        .board
        .diff_pair_constraints
        .push(BoardDiffPairConstraint {
            id: "usb_conn_dp_dm".into(),
            plus_net: "USB_CONN_DP".into(),
            minus_net: "USB_CONN_DM".into(),
            target_impedance_ohms: 90.0,
            spacing: 2.0,
            max_skew: 15.0,
            length_tolerance: 20.0,
            reference_layer: None,
        });
    let dm = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.5,
        net_name: Some("USB_CONN_DM".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let dp = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.5,
        net_name: Some("USB_CONN_DP".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let branch_0_6 = dm(
        "diff-usb_conn_dp_dm-n-branch-0-6",
        119.7,
        184.3,
        125.15,
        189.75,
    );
    let drag_trace_8 = dm(
        "drag-trace-8",
        119.7,
        184.3,
        117.38301432828253,
        186.6169856717175,
    );
    let traces = vec![
        dm("diff-usb_conn_dp_dm-n-branch-0-3", 90.05, 186.6, 98.5, 186.6),
        dm(
            "drag-trace-9",
            117.38301432828253,
            186.6169856717175,
            98.5,
            186.6,
        ),
        drag_trace_8.clone(),
        branch_0_6.clone(),
        dm(
            "diff-usb_conn_dp_dm-n-branch-0-7",
            125.15,
            189.75,
            133.62,
            189.75,
        ),
        dp("diff-usb_conn_dp_dm-p-branch-1-0", 90.05, 191.6, 98.0, 201.6),
        dp("diff-usb_conn_dp_dm-p-branch-1-1", 98.0, 201.6, 105.15, 208.75),
        dp(
            "diff-usb_conn_dp_dm-p-branch-1-2",
            105.15,
            208.75,
            133.62,
            208.75,
        ),
    ];
    project.board.traces = traces;
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    (state, vec![branch_0_6, drag_trace_8])
}

#[tokio::test]
async fn drag_shortening_diagonal_collapses_short_neighbor_and_slides_cleanly() {
    let (state, picked) = setup_usb_bump_project("usb-shorten-diag").await;
    let branch_0_6 = &picked[0];

    for (label, cx, cy) in [
        ("dy-2", 122.425, 185.025),
        ("dy-1", 122.425, 186.025),
        ("dy+0.5", 122.425, 187.525),
        ("dy+1.0", 122.425, 188.025),
        ("dy+2.0", 122.425, 189.025),
        ("dy+3.0", 122.425, 190.025),
        ("dy+4.0", 122.425, 191.025),
        ("dy+5.0", 122.425, 192.025),
        ("dy+6.0", 122.425, 193.025),
        ("dy+8.0", 122.425, 195.025),
        ("down-left", 119.0, 189.5),
    ] {
        let response = preview_drag_route(
            Path("usb-shorten-diag".into()),
            State(state.clone()),
            Json(DragRouteRequest {
                drag_endpoint: None,
                traces: vec![branch_0_6.clone()],
                picked_id: branch_0_6.id.clone(),
                grab_x: 122.425,
                grab_y: 187.025,
                cursor_x: cx,
                cursor_y: cy,
            }),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{label}: {body}");
        assert_eq!(body["preview"]["safe_to_apply"], true, "{label}: {body}");
        assert_eq!(body["preview"]["new_issue_count"], 0, "{label}: {body}");
        assert_eq!(
            body["preview"]["regression_issue_count"], 0,
            "{label}: {body}"
        );
        let traces = body["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 3, "{label}: {body}");
        for t in traces {
            let len = (t["x2"].as_f64().unwrap() - t["x1"].as_f64().unwrap())
                .hypot(t["y2"].as_f64().unwrap() - t["y1"].as_f64().unwrap());
            assert!(len >= 3.0 - 1e-6, "{label} short seg len={len}: {t}");
        }
    }
}

#[tokio::test]
async fn drag_short_bump_segment_collapses_to_clean_corner() {
    let (state, picked) = setup_usb_bump_project("usb-collapse-bump").await;
    let drag_trace_8 = &picked[1];

    for (label, dy) in [("dy+1", 1.0), ("dy+2", 2.0), ("dy+3", 3.0)] {
        let response = preview_drag_route(
            Path("usb-collapse-bump".into()),
            State(state.clone()),
            Json(DragRouteRequest {
                drag_endpoint: None,
                traces: vec![drag_trace_8.clone()],
                picked_id: drag_trace_8.id.clone(),
                grab_x: 118.54,
                grab_y: 185.46,
                cursor_x: 118.54,
                cursor_y: 185.46 + dy,
            }),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{label}: {body}");
        assert_eq!(body["preview"]["safe_to_apply"], true, "{label}: {body}");
        assert_eq!(body["preview"]["new_issue_count"], 0, "{label}: {body}");
        assert_eq!(
            body["preview"]["regression_issue_count"], 0,
            "{label}: {body}"
        );
        let traces = body["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 2, "{label}: {body}");
        for t in traces {
            let len = (t["x2"].as_f64().unwrap() - t["x1"].as_f64().unwrap())
                .hypot(t["y2"].as_f64().unwrap() - t["y1"].as_f64().unwrap());
            assert!(len >= 3.0 - 1e-6, "{label} short seg len={len}: {t}");
        }
    }
}

#[tokio::test]
async fn drag_sliding_extension_respects_obstacle_when_collapsing_short_stub() {
    let (state, picked) = setup_usb_bump_project("usb-ext-obstacle").await;
    let branch_0_6 = &picked[0];
    let obstacle = BoardTrace {
        bulge: 0.0,
        id: "blocker-vbus".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("OTHER".into()),
        x1: 120.0,
        y1: 185.0,
        x2: 120.0,
        y2: 187.5,
    };
    state
        .projects
        .write()
        .await
        .get_mut("usb-ext-obstacle")
        .unwrap()
        .board
        .traces
        .push(obstacle.clone());

    let response = preview_drag_route(
        Path("usb-ext-obstacle".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![branch_0_6.clone()],
            picked_id: branch_0_6.id.clone(),
            grab_x: 122.425,
            grab_y: 187.025,
            cursor_x: 122.425,
            cursor_y: 188.025,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    if status == StatusCode::OK {
        for t in body["traces"].as_array().unwrap() {
            let p = (t["x1"].as_f64().unwrap(), t["y1"].as_f64().unwrap());
            let q = (t["x2"].as_f64().unwrap(), t["y2"].as_f64().unwrap());
            let w = t["width"].as_f64().unwrap();
            let dist = segment_segment_distance(
                p,
                q,
                (obstacle.x1, obstacle.y1),
                (obstacle.x2, obstacle.y2),
            );
            assert!(
                dist >= (w + obstacle.width) / 2.0 + 1.5 - 1e-6,
                "clearance violated ({dist}): {t}"
            );
        }
    }
}

#[tokio::test]
async fn drag_dangling_endpoint_detours_without_leaving_the_old_endpoint() {
    let state = via_command_test_state();
    let mut project = Project::new("endpoint-free");
    let selected = BoardTrace {
        bulge: 0.0,
        id: "selected".into(),
        layer: "front_copper".into(),
        width: 2.,
        net_name: Some("SIG".into()),
        x1: 100.,
        y1: 100.,
        x2: 200.,
        y2: 100.,
    };
    project.board.traces = vec![
        selected.clone(),
        BoardTrace {
            bulge: 0.0,
            id: "obstacle".into(),
            layer: "front_copper".into(),
            width: 2.,
            net_name: Some("OTHER".into()),
            x1: 150.,
            y1: 115.,
            x2: 150.,
            y2: 160.,
        },
    ];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let request = DragRouteRequest {
        traces: vec![selected],
        picked_id: "selected".into(),
        grab_x: 200.,
        grab_y: 100.,
        cursor_x: 200.,
        cursor_y: 150.,
        drag_endpoint: Some("end".into()),
    };
    let response = preview_drag_route(
        Path("endpoint-free".into()),
        State(state.clone()),
        Json(request),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let routes = body["traces"].as_array().unwrap();
    assert!(
        routes.iter().any(|t| t["x2"] == 200. && t["y2"] == 150.),
        "{body}"
    );
    assert_eq!(body["removed_trace_ids"], serde_json::json!(["selected"]));
    for t in routes {
        let a = (t["x1"].as_f64().unwrap(), t["y1"].as_f64().unwrap());
        let b = (t["x2"].as_f64().unwrap(), t["y2"].as_f64().unwrap());
        assert!(
            segment_segment_distance(a, b, (150., 115.), (150., 160.)) > 2.,
            "{t}"
        );
    }
}

#[tokio::test]
async fn drag_dangling_endpoint_connects_to_fine_pitch_pad_between_neighbors() {
    let state = via_command_test_state();
    let mut project = Project::new("fine-pitch-pin20");
    state.footprints.write().await.insert(
        "Test:U1TopRow".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:U1TopRow".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 20,
                    "height": 20,
                    "body": {"x": 0, "y": 0, "width": 20, "height": 20},
                    "pads": [
                        {"pin": "19", "x": 16.0, "y": 0.0, "width": 3.0, "height": 14.75},
                        {"pin": "20", "x": 11.0, "y": 0.0, "width": 3.0, "height": 14.75},
                        {"pin": "21", "x": 6.0, "y": 0.0, "width": 3.0, "height": 14.75}
                    ]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    state.footprints.write().await.insert(
        "Test:R7Pad".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:R7Pad".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 12,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 12},
                    "pads": [{"pin": "1", "x": 0.0, "y": 0.0, "width": 8.0, "height": 9.5}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "U1", "refdes": "U1", "value": "MCU", "footprint_ref": "Test:U1TopRow"}),
        )
        .unwrap(),
    );
    project.schematic.components.push(
        serde_json::from_value(
            serde_json::json!({"id": "R7", "refdes": "R7", "value": "10k", "footprint_ref": "Test:R7Pad"}),
        )
        .unwrap(),
    );
    project.schematic.nets.push(Net {
        name: "PIN_19".into(),
        pins: vec!["U1:19".into()],
    });
    project.schematic.nets.push(Net {
        name: "PIN_20_BOOT1".into(),
        pins: vec!["U1:20".into(), "R7:1".into()],
    });
    project.schematic.nets.push(Net {
        name: "PIN_21".into(),
        pins: vec!["U1:21".into()],
    });
    project.board.parts.push(BoardPart {
        id: "U1".into(),
        component_id: "U1".into(),
        component_path: None,
        source_key: None,
        refdes: "U1".into(),
        footprint_ref: "Test:U1TopRow".into(),
        x: 330.0,
        y: 151.0,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.board.parts.push(BoardPart {
        id: "R7".into(),
        component_id: "R7".into(),
        component_path: None,
        source_key: None,
        refdes: "R7".into(),
        footprint_ref: "Test:R7Pad".into(),
        x: 351.75,
        y: 115.25,
        rotation: 0.,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.design_rules.min_clearance = 1.5;
    let dragged = BoardTrace {
        bulge: 0.0,
        id: "ar-clean-via-4".into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("PIN_20_BOOT1".into()),
        x1: 361.75,
        y1: 111.5,
        x2: 341.75,
        y2: 131.5,
    };
    project.board.traces = vec![
        BoardTrace {
            bulge: 0.0,
            id: "ar-clean-123".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("PIN_20_BOOT1".into()),
            x1: 365.75,
            y1: 111.5,
            x2: 361.75,
            y2: 111.5,
        },
        dragged.clone(),
        BoardTrace {
            bulge: 0.0,
            id: "ar-PIN_19-24".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("PIN_19".into()),
            x1: 347.5,
            y1: 139.75,
            x2: 347.5,
            y2: 158.375,
        },
        BoardTrace {
            bulge: 0.0,
            id: "ar-PIN_21-40".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("PIN_21".into()),
            x1: 333.75,
            y1: 139.5,
            x2: 337.5,
            y2: 143.25,
        },
        BoardTrace {
            bulge: 0.0,
            id: "ar-PIN_21-41".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("PIN_21".into()),
            x1: 337.5,
            y1: 143.25,
            x2: 337.5,
            y2: 158.375,
        },
    ];
    project.board.vias = vec![
        BoardVia {
            id: "arv-PIN_19-5".into(),
            x: 349.75,
            y: 137.5,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("PIN_19".into()),
            stack: None,
        },
        BoardVia {
            id: "arv-PIN_21-8".into(),
            x: 333.75,
            y: 139.5,
            diameter: 6.0,
            drill: 3.0,
            net_name: Some("PIN_21".into()),
            stack: None,
        },
    ];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    let request = DragRouteRequest {
        traces: vec![dragged.clone()],
        picked_id: "ar-clean-via-4".into(),
        grab_x: 341.75,
        grab_y: 131.5,
        cursor_x: 342.5,
        cursor_y: 158.375,
        drag_endpoint: Some("end".into()),
    };
    let response = preview_drag_route(
        Path("fine-pitch-pin20".into()),
        State(state.clone()),
        Json(request.clone()),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["preview"]["safe_to_apply"], true, "{body}");
    assert_eq!(body["preview"]["new_issue_count"], 0, "{body}");
    assert_eq!(body["preview"]["regression_issue_count"], 0, "{body}");
    assert_eq!(body["traces"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(body["traces"][1]["x2"], serde_json::json!(342.5), "{body}");
    assert_eq!(body["traces"][1]["y2"], serde_json::json!(158.375), "{body}");

    // Dragging the dangling endpoint off-axis keeps the prefix through R7.1 intact.
    let off_axis = preview_drag_route(
        Path("fine-pitch-pin20".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            cursor_x: 340.0,
            cursor_y: 118.75,
            ..request.clone()
        }),
    )
    .await
    .into_response();
    let off_axis_status = off_axis.status();
    let off_axis_body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(off_axis.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(off_axis_status, StatusCode::OK, "{off_axis_body}");
    assert_eq!(
        off_axis_body["preview"]["safe_to_apply"], true,
        "{off_axis_body}"
    );
    let off_traces = off_axis_body["traces"].as_array().unwrap();
    assert!(
        off_traces.iter().any(|t| {
            (t["x1"].as_f64().unwrap() - 361.75).abs() < 1e-3
                && (t["y1"].as_f64().unwrap() - 111.5).abs() < 1e-3
                && (t["x2"].as_f64().unwrap() - 354.5).abs() < 1e-3
                && (t["y2"].as_f64().unwrap() - 118.75).abs() < 1e-3
        }),
        "expected preserved prefix through R7.1: {off_axis_body}"
    );

    // Also verify A* detour path when a foreign trace forces routing around an obstacle into U1.20.
    state
        .projects
        .write()
        .await
        .get_mut("fine-pitch-pin20")
        .unwrap()
        .board
        .traces
        .push(BoardTrace {
            bulge: 0.0,
            id: "mid-blocker".into(),
            layer: "front_copper".into(),
            width: 1.6,
            net_name: Some("OTHER".into()),
            x1: 340.0,
            y1: 125.0,
            x2: 356.0,
            y2: 125.0,
        });
    let detour_response = preview_drag_route(
        Path("fine-pitch-pin20".into()),
        State(state.clone()),
        Json(request),
    )
    .await
    .into_response();
    let detour_status = detour_response.status();
    let detour_body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(detour_response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(detour_status, StatusCode::OK, "{detour_body}");
    assert_eq!(
        detour_body["preview"]["safe_to_apply"], true,
        "{detour_body}"
    );
    assert_eq!(
        detour_body["preview"]["new_issue_count"], 0,
        "{detour_body}"
    );
}

#[tokio::test]
async fn drag_retracts_fragment_chain_to_actual_diagonal_intersections() {
    let state = via_command_test_state();
    let mut project = Project::new("fragmented-corners");
    let trace = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "back_copper".into(),
        width: 2.,
        net_name: Some("+5V".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let middle = trace(
        "middle",
        577.8,
        418.22652895277474,
        669.3,
        418.22652895277474,
    );
    project.board.traces = vec![
        middle.clone(),
        trace("l1", 577.8, 418.22652895277474, 577.8, 418.05),
        trace("l2", 577.8, 418.05, 577.8, 427.05),
        trace("l3", 577.8, 427.05, 569.8, 435.05),
        trace("l4", 569.8, 435.05, 549.8, 455.05),
        trace("r1", 669.3, 418.22652895277474, 669.3, 418.05),
        trace("r2", 669.3, 418.05, 669.3, 427.05),
        trace("r3", 669.3, 427.05, 677.3, 435.05),
        trace("r4", 677.3, 435.05, 701.8, 459.55),
    ];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    for (y, x1, x2) in [
        (424., 577.8, 669.3),
        (430., 574.85, 672.25),
        (440., 564.85, 682.25),
    ] {
        let response = preview_drag_route(
            Path("fragmented-corners".into()),
            State(state.clone()),
            Json(DragRouteRequest {
                drag_endpoint: None,
                traces: vec![middle.clone()],
                picked_id: "middle".into(),
                grab_x: 620.,
                grab_y: middle.y1,
                cursor_x: 620.,
                cursor_y: y,
            }),
        )
        .await
        .into_response();
        let status = response.status();
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        let routed = body["traces"].as_array().unwrap();
        assert!(
            routed
                .iter()
                .any(|t| (t["x1"].as_f64().unwrap() - x1).abs() < 1e-6
                    && (t["x2"].as_f64().unwrap() - x2).abs() < 1e-6
                    && (t["y1"].as_f64().unwrap() - y).abs() < 1e-6
                    && (t["y2"].as_f64().unwrap() - y).abs() < 1e-6),
            "{body}"
        );
        assert_eq!(routed.len(), 3, "no dangling fragments: {body}");
        assert!(
            body["removed_trace_ids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == "l1"),
            "{body}"
        );
        assert!(
            body["removed_trace_ids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == "r1"),
            "{body}"
        );
    }
    assert_eq!(
        state.projects.read().await["fragmented-corners"]
            .board
            .traces
            .len(),
        9
    );
}

#[tokio::test]
async fn dragging_segment_slides_diagonal_corners_and_changes_length() {
    let state = via_command_test_state();
    let mut project = Project::new("slide-corners");
    let trace = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.,
        net_name: Some("SIG".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let middle = trace("middle", 100., 100., 300., 100.);
    project.board.traces = vec![
        trace("left", 60., 60., 100., 100.),
        middle.clone(),
        trace("right", 300., 100., 340., 60.),
    ];
    project.board.traces[0].width = 3.;
    project.board.traces[2].width = 4.;
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let response = preview_drag_route(
        Path("slide-corners".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![middle],
            picked_id: "middle".into(),
            grab_x: 200.,
            grab_y: 100.,
            cursor_x: 200.,
            cursor_y: 120.,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let routed = body["traces"].as_array().unwrap();
    assert!(
        routed
            .iter()
            .any(|t| t["x1"] == 120. && t["y1"] == 120. && t["x2"] == 280. && t["y2"] == 120.),
        "{body}"
    );
    assert!(
        routed
            .iter()
            .any(|t| t["x1"] == 60. && t["y1"] == 60. && t["width"] == 3.),
        "{body}"
    );
    assert!(
        routed
            .iter()
            .any(|t| t["x1"] == 340. && t["y1"] == 60. && t["width"] == 4.),
        "{body}"
    );
    assert_eq!(
        state.projects.read().await["slide-corners"]
            .board
            .traces
            .len(),
        3
    );
    let middle = state.projects.read().await["slide-corners"].board.traces[1].clone();
    let response = preview_drag_route(
        Path("slide-corners".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![middle],
            picked_id: "middle".into(),
            grab_x: 200.,
            grab_y: 100.,
            cursor_x: 200.,
            cursor_y: 80.,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["traces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["x1"] == 80. && t["y1"] == 80. && t["x2"] == 320. && t["y2"] == 80.),
        "{body}"
    );
}

#[tokio::test]
async fn dragging_diagonal_toward_parallel_neighbor_hugs_clearance() {
    let state = via_command_test_state();
    state.footprints.write().await.insert(
        "Test:Pad".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:Pad".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 10,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 10},
                    "pads": [{"pin": "1", "x": 5, "y": 5, "width": 3.0, "height": 3.0}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    let mut project = Project::new("hug-clearance");
    project.design_rules.min_clearance = 1.5;
    project.design_rules.jlcdfm_assembly_checks = true;
    for (id, x, y) in [
        ("J_BTN1_A", 268.168, 95.25),
        ("J_BTN1_B", 308.375, 192.5),
        ("J_P27_A", 277.75, 113.5),
        ("J_P27_B", 308.375, 182.5),
    ] {
        project.schematic.components.push(
            serde_json::from_value(
                serde_json::json!({"id": id, "refdes": id, "value": "pad", "footprint_ref": "Test:Pad"}),
            )
            .unwrap(),
        );
        project.board.parts.push(BoardPart {
            id: id.into(),
            component_id: id.into(),
            component_path: None,
            source_key: None,
            refdes: id.into(),
            footprint_ref: "Test:Pad".into(),
            x: x - 5.0,
            y: y - 5.0,
            rotation: 0.,
            flipped: false,
            layer: "front".into(),
            lock: None,
        });
    }
    project.schematic.nets.push(Net {
        name: "BTN1".into(),
        pins: vec!["J_BTN1_A:1".into(), "J_BTN1_B:1".into()],
    });
    project.schematic.nets.push(Net {
        name: "PIN_27".into(),
        pins: vec!["J_P27_A:1".into(), "J_P27_B:1".into()],
    });
    let trace = |id: &str, net: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some(net.into()),
        x1,
        y1,
        x2,
        y2,
    };
    let btn1_diag = trace("btn1-diag", "BTN1", 268.168, 178.070, 282.598, 192.5);
    let pin27_traces = vec![
        trace("pin27-v", "PIN_27", 277.75, 113.5, 277.75, 177.5),
        trace("pin27-d", "PIN_27", 277.75, 177.5, 282.75, 182.5),
        trace("pin27-h", "PIN_27", 282.75, 182.5, 308.375, 182.5),
    ];
    project.board.traces = vec![
        trace("btn1-v", "BTN1", 268.168, 95.25, 268.168, 178.070),
        btn1_diag.clone(),
        trace("btn1-h", "BTN1", 308.375, 192.5, 282.598, 192.5),
    ];
    project.board.traces.extend(pin27_traces.clone());
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    let mx = (btn1_diag.x1 + btn1_diag.x2) / 2.0;
    let my = (btn1_diag.y1 + btn1_diag.y2) / 2.0;
    let response = preview_drag_route(
        Path("hug-clearance".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![btn1_diag.clone()],
            picked_id: btn1_diag.id.clone(),
            grab_x: mx,
            grab_y: my,
            cursor_x: mx + 4.0,
            cursor_y: my - 4.0,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["preview"]["safe_to_apply"], true, "{body}");
    assert_eq!(body["preview"]["regression_issue_count"], 0, "{body}");

    let routed = body["traces"].as_array().unwrap();
    assert_eq!(routed.len(), 3, "{body}");
    let diag = &routed[0];
    let diag_len = (diag["x2"].as_f64().unwrap() - diag["x1"].as_f64().unwrap())
        .hypot(diag["y2"].as_f64().unwrap() - diag["y1"].as_f64().unwrap());
    assert!(diag_len > 24.0, "expected clamped diagonal to lengthen, got {diag_len}: {body}");
    for moved in routed {
        let a = (moved["x1"].as_f64().unwrap(), moved["y1"].as_f64().unwrap());
        let b = (moved["x2"].as_f64().unwrap(), moved["y2"].as_f64().unwrap());
        for neighbor in &pin27_traces {
            let d = segment_segment_distance(
                a,
                b,
                (neighbor.x1, neighbor.y1),
                (neighbor.x2, neighbor.y2),
            );
            assert!(
                d >= 1.6 + 1.5 - 1e-6,
                "clearance to {} violated (dist={d}): {moved}",
                neighbor.id
            );
        }
    }
}

#[tokio::test]
async fn dragging_vertical_pad_trace_toward_neighbor_keeps_pad_exit_and_hugs_below_via() {
    let state = via_command_test_state();
    let fp = |w: f64, h: f64, plated: bool| -> ComponentFootprint {
        ComponentFootprint {
            footprint_ref: Some("Test:Custom".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 10,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 10},
                    "pads": [{"pin": "1", "x": 5, "y": 5, "width": w, "height": h, "plated_through": plated, "hole_diameter": if plated { 1.5 } else { 0.0 }}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        }
    };
    {
        let mut fps = state.footprints.write().await;
        fps.insert("Test:R12".into(), fp(9.5, 8.0, false));
        fps.insert("Test:Pad".into(), fp(3.0, 3.0, false));
        fps.insert("Test:ThtPad".into(), fp(4.0, 4.0, true));
    }
    let mut project = Project::new("btn1-hug-pin27");
    project.design_rules.min_clearance = 1.5;
    project.design_rules.min_via_track_clearance = 2.0;
    project.design_rules.jlcdfm_assembly_checks = true;
    for (id, fp_ref, x, y) in [
        ("R12", "Test:R12", 268.0, 95.25),
        ("SW3", "Test:Pad", 249.0, 76.25),
        ("U1_29", "Test:Pad", 308.375, 192.5),
        ("U1_27", "Test:Pad", 308.375, 182.5),
        ("J4_6", "Test:ThtPad", 277.75, 67.5),
    ] {
        project.schematic.components.push(
            serde_json::from_value(serde_json::json!({
                "id": id, "refdes": id, "value": "p", "footprint_ref": fp_ref
            }))
            .unwrap(),
        );
        project.board.parts.push(BoardPart {
            id: id.into(),
            component_id: id.into(),
            component_path: None,
            source_key: None,
            refdes: id.into(),
            footprint_ref: fp_ref.into(),
            x: x - 5.0,
            y: y - 5.0,
            rotation: 0.,
            flipped: false,
            layer: "front".into(),
            lock: None,
        });
    }
    project.schematic.nets.push(Net {
        name: "BTN1".into(),
        pins: vec!["R12:1".into(), "SW3:1".into(), "U1_29:1".into()],
    });
    project.schematic.nets.push(Net {
        name: "PIN_27".into(),
        pins: vec!["J4_6:1".into(), "U1_27:1".into()],
    });
    let via = BoardVia {
        id: "arv-PIN_27-50".into(),
        x: 277.75,
        y: 113.5,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("PIN_27".into()),
        stack: None,
    };
    project.board.vias.push(via.clone());

    let trace = |id: &str, layer: &str, net: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: layer.into(),
        width: 1.6,
        net_name: Some(net.into()),
        x1,
        y1,
        x2,
        y2,
    };
    let picked = trace("drag-trace-16", "front_copper", "BTN1", 268.168, 95.25, 268.168, 172.304);
    let pin27_front = vec![
        trace("ar-clean-135", "front_copper", "PIN_27", 277.75, 113.5, 277.75, 177.5),
        trace("ar-clean-136", "front_copper", "PIN_27", 277.75, 177.5, 282.75, 182.5),
        trace("ar-clean-137", "front_copper", "PIN_27", 282.75, 182.5, 308.375, 182.5),
    ];
    project.board.traces = vec![
        trace("ar-BTN1-145", "front_copper", "BTN1", 268.0, 95.25, 249.0, 76.25),
        picked.clone(),
        trace("drag-trace-15", "front_copper", "BTN1", 268.168, 172.304, 288.364, 192.5),
        trace("drag-trace-17", "front_copper", "BTN1", 308.375, 192.5, 288.364, 192.5),
        trace("ar-PIN_27-483", "back_copper", "PIN_27", 277.75, 67.5, 277.75, 113.5),
    ];
    project.board.traces.extend(pin27_front.clone());
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    // Case A: dx = 3.0 -> clean 45-degree chamfer from R12.2 pad, zero 90-degree stub across the pad.
    let res_a = preview_drag_route(
        Path("btn1-hug-pin27".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![picked.clone()],
            picked_id: picked.id.clone(),
            grab_x: picked.x1,
            grab_y: 135.0,
            cursor_x: picked.x1 + 3.0,
            cursor_y: 135.0,
        }),
    )
    .await
    .into_response();
    let status_a = res_a.status();
    let body_a: serde_json::Value =
        serde_json::from_slice(&axum::body::to_bytes(res_a.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(status_a, StatusCode::OK, "{body_a}");
    assert_eq!(body_a["preview"]["safe_to_apply"], true, "{body_a}");
    assert_eq!(body_a["preview"]["regression_issue_count"], 0, "{body_a}");
    let routed_a = body_a["traces"].as_array().unwrap();
    assert_eq!(routed_a.len(), 3, "{body_a}");
    assert!(
        !routed_a.iter().any(|t| (t["y1"].as_f64().unwrap() - 95.25).abs() < 1e-3
            && (t["y2"].as_f64().unwrap() - 95.25).abs() < 1e-3),
        "must leave R12.2 at 45° instead of a 90° horizontal pad stub: {body_a}"
    );

    // Case B: dx = 8.0 -> clears arv-PIN_27-50 via, jogs below it, hugs PIN_27 vertical trace at > 274, merges collinear segments.
    let res_b = preview_drag_route(
        Path("btn1-hug-pin27".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![picked.clone()],
            picked_id: picked.id.clone(),
            grab_x: picked.x1,
            grab_y: 135.0,
            cursor_x: picked.x1 + 8.0,
            cursor_y: 135.0,
        }),
    )
    .await
    .into_response();
    let status_b = res_b.status();
    let body_b: serde_json::Value =
        serde_json::from_slice(&axum::body::to_bytes(res_b.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(status_b, StatusCode::OK, "{body_b}");
    assert_eq!(body_b["preview"]["safe_to_apply"], true, "{body_b}");
    assert_eq!(body_b["preview"]["regression_issue_count"], 0, "{body_b}");
    let routed_b = body_b["traces"].as_array().unwrap();
    assert_eq!(routed_b.len(), 4, "collinear vertical legs must be merged: {body_b}");
    let max_vertical_x = routed_b
        .iter()
        .filter(|t| (t["x1"].as_f64().unwrap() - t["x2"].as_f64().unwrap()).abs() < 1e-3)
        .map(|t| t["x1"].as_f64().unwrap())
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_vertical_x > 274.0,
        "expected vertical trace to hug PIN_27 past 274.0, got {max_vertical_x}: {body_b}"
    );
    assert!(
        !routed_b.iter().any(|t| (t["y1"].as_f64().unwrap() - 95.25).abs() < 1e-3
            && (t["y2"].as_f64().unwrap() - 95.25).abs() < 1e-3),
        "must not draw horizontal stub at R12.2: {body_b}"
    );
    for moved in routed_b {
        let a = (moved["x1"].as_f64().unwrap(), moved["y1"].as_f64().unwrap());
        let b = (moved["x2"].as_f64().unwrap(), moved["y2"].as_f64().unwrap());
        for neighbor in &pin27_front {
            let d = segment_segment_distance(
                a,
                b,
                (neighbor.x1, neighbor.y1),
                (neighbor.x2, neighbor.y2),
            );
            assert!(
                d >= 1.6 + 1.5 - 1e-6,
                "clearance to {} violated (dist={d}): {moved}",
                neighbor.id
            );
        }
        let d_via = segment_segment_distance(a, b, (via.x, via.y), (via.x, via.y));
        assert!(
            d_via >= 3.0 + 0.8 + 2.0 - 1e-6,
            "clearance to via violated (dist={d_via}): {moved}"
        );
    }

    // Case C: grab near top (grab_y = 105.0, abreast of via) and drag dx = 8.0 -> still finds clear span below via and hugs PIN_27.
    let res_c = preview_drag_route(
        Path("btn1-hug-pin27".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![picked.clone()],
            picked_id: picked.id.clone(),
            grab_x: picked.x1,
            grab_y: 105.0,
            cursor_x: picked.x1 + 8.0,
            cursor_y: 105.0,
        }),
    )
    .await
    .into_response();
    let status_c = res_c.status();
    let body_c: serde_json::Value =
        serde_json::from_slice(&axum::body::to_bytes(res_c.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(status_c, StatusCode::OK, "{body_c}");
    assert_eq!(body_c["preview"]["safe_to_apply"], true, "{body_c}");
    assert_eq!(body_c["preview"]["regression_issue_count"], 0, "{body_c}");
    let routed_c = body_c["traces"].as_array().unwrap();
    let max_vertical_x_c = routed_c
        .iter()
        .filter(|t| (t["x1"].as_f64().unwrap() - t["x2"].as_f64().unwrap()).abs() < 1e-3)
        .map(|t| t["x1"].as_f64().unwrap())
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_vertical_x_c > 274.0,
        "expected vertical trace grabbed at y=105 to hug PIN_27 past 274.0, got {max_vertical_x_c}: {body_c}"
    );
    assert!(
        !routed_c.iter().any(|t| (t["y1"].as_f64().unwrap() - 95.25).abs() < 1e-3
            && (t["y2"].as_f64().unwrap() - 95.25).abs() < 1e-3),
        "must not draw horizontal stub at R12.2 when grabbed near top: {body_c}"
    );
    for moved in routed_c {
        let a = (moved["x1"].as_f64().unwrap(), moved["y1"].as_f64().unwrap());
        let b = (moved["x2"].as_f64().unwrap(), moved["y2"].as_f64().unwrap());
        for neighbor in &pin27_front {
            let d = segment_segment_distance(
                a,
                b,
                (neighbor.x1, neighbor.y1),
                (neighbor.x2, neighbor.y2),
            );
            assert!(
                d >= 1.6 + 1.5 - 1e-6,
                "Case C clearance to {} violated (dist={d}): {moved}",
                neighbor.id
            );
        }
        let d_via = segment_segment_distance(a, b, (via.x, via.y), (via.x, via.y));
        assert!(
            d_via >= 3.0 + 0.8 + 2.0 - 1e-6,
            "Case C clearance to via violated (dist={d_via}): {moved}"
        );
    }
}

#[test]
fn dragging_keeps_branched_or_pad_bound_corners_fixed() {
    let mut project = Project::new("fixed-corner");
    let trace = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 2.,
        net_name: Some("SIG".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let middle = trace("middle", 100., 100., 300., 100.);
    project.board.traces = vec![
        trace("left", 60., 60., 100., 100.),
        middle.clone(),
        trace("branch", 100., 100., 100., 150.),
    ];
    let selected = BTreeSet::from(["middle".to_string()]);
    assert!(
        drag_sliding_neighbour(&project, &[], &selected, &middle, (100., 100.), (0., 20.))
            .is_none()
    );
    assert!(
        drag_sliding_chain(&project, &[], &selected, &middle, (100., 100.), (0., 20.)).is_none()
    );
    project.board.traces.pop();
    project.board.vias.push(BoardVia {
        id: "anchor".into(),
        net_name: Some("SIG".into()),
        x: 100.,
        y: 100.,
        diameter: 6.,
        drill: 3.,
        stack: None,
    });
    assert!(
        drag_sliding_neighbour(&project, &[], &selected, &middle, (100., 100.), (0., 20.))
            .is_none()
    );
    assert!(
        drag_sliding_chain(&project, &[], &selected, &middle, (100., 100.), (0., 20.)).is_none()
    );
}

#[tokio::test]
async fn drag_route_replans_around_obstacles_on_a_clone() {
    let state = via_command_test_state();
    let mut project = Project::new("drag-route-test");
    let trace = BoardTrace {
        bulge: 0.0,
        id: "selected".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("SIG".into()),
        x1: 100.0,
        y1: 100.0,
        x2: 300.0,
        y2: 100.0,
    };
    let obstacle = BoardTrace {
        bulge: 0.0,
        id: "obstacle".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("OTHER".into()),
        x1: 150.0,
        y1: 105.0,
        x2: 150.0,
        y2: 155.0,
    };
    project.board.traces = vec![trace.clone(), obstacle.clone()];
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let response = preview_drag_route(
        Path("drag-route-test".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![trace],
            picked_id: "selected".into(),
            grab_x: 200.0,
            grab_y: 100.0,
            cursor_x: 200.0,
            cursor_y: 160.0,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let routed = body["traces"].as_array().unwrap();
    assert!(
        routed.iter().any(|t| t["x1"].as_f64().unwrap() < 200.0
            && t["x2"].as_f64().unwrap() > 200.0
            && t["y1"] == 160.0
            && t["y2"] == 160.0),
        "{body}"
    );
    assert!(
        routed
            .iter()
            .all(|t| !(t["x1"] == 200.0 && t["y1"] == 160.0)
                && !(t["x2"] == 200.0 && t["y2"] == 160.0)),
        "{body}"
    );
    for t in routed {
        let p = (t["x1"].as_f64().unwrap(), t["y1"].as_f64().unwrap());
        let q = (t["x2"].as_f64().unwrap(), t["y2"].as_f64().unwrap());
        assert!(
            segment_segment_distance(p, q, (obstacle.x1, obstacle.y1), (obstacle.x2, obstacle.y2))
                > 2.0,
            "{t}"
        );
    }
    assert_eq!(
        state.projects.read().await["drag-route-test"]
            .board
            .traces
            .len(),
        2
    );
    state
        .projects
        .write()
        .await
        .get_mut("drag-route-test")
        .unwrap()
        .board
        .traces
        .retain(|t| t.id != "obstacle");
    let trace = state.projects.read().await["drag-route-test"].board.traces[0].clone();
    let response = preview_drag_route(
        Path("drag-route-test".into()),
        State(state.clone()),
        Json(DragRouteRequest {
            drag_endpoint: None,
            traces: vec![trace],
            picked_id: "selected".into(),
            grab_x: 145.0,
            grab_y: 100.0,
            cursor_x: 145.0,
            cursor_y: 160.0,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let routed = body["traces"].as_array().unwrap();
    assert!(
        routed
            .iter()
            .any(|t| t["x1"] == 100.0 && t["y1"] == 160.0 && t["x2"] == 300.0 && t["y2"] == 160.0),
        "the whole selected line must move in parallel: {body}"
    );
    assert!(
        routed
            .iter()
            .all(|t| !(t["x1"] == 145.0 && t["y1"] == 160.0)
                && !(t["x2"] == 145.0 && t["y2"] == 160.0)),
        "{body}"
    );
}

#[tokio::test]
async fn pad_and_connectivity_responses_carry_their_own_exact_part_pose() {
    let state = via_command_test_state();
    state.footprints.write().await.insert("asymmetric".into(),ComponentFootprint {
        footprint_ref:Some("Test:Asymmetric".into()),
        footprint_model:Some(serde_json::from_value(serde_json::json!({"width":80,"height":40,"body":{"x":20,"y":10,"width":40,"height":20},"pads":[{"pin":"1","x":8,"y":4,"width":4,"height":2}]})).unwrap()),
        ..Default::default()
    });
    let mut project = Project::new("pad-frames");
    project.board.parts.push(BoardPart {
        id: "part-a".into(),
        component_id: "r".into(),
        component_path: None,
        source_key: None,
        refdes: "R1".into(),
        footprint_ref: "Test:Asymmetric".into(),
        x: 100.,
        y: 200.,
        rotation: 90.,
        flipped: true,
        layer: "back".into(),
        lock: None,
    });
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let response = get_board_pads(Path("pad-frames".into()), State(state.clone()))
        .await
        .into_response();
    assert_eq!(response.status(), StatusCode::OK);
    let pads: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(pads["pads"][0]["x"], 155.);
    assert_eq!(pads["pads"][0]["y"], 250.);
    assert_eq!(pads["part_transforms"][0]["rotation"], 90.);
    assert_eq!(pads["part_transforms"][0]["flipped"], true);
    assert_eq!(
        pads["part_transforms"][0]["component_path"],
        pads["pads"][0]["component_path"]
    );
    assert_eq!(pads["part_transforms"][0]["width"], 80.);
    assert_eq!(pads["part_transforms"][0]["height"], 40.);
    state
        .projects
        .write()
        .await
        .get_mut("pad-frames")
        .unwrap()
        .board
        .parts[0]
        .rotation = 180.;
    let response =
        crate::projects::get_board_connectivity(Path("pad-frames".into()), State(state.clone()))
            .await
            .into_response();
    let connectivity: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(connectivity["open_connections"].is_array());
    assert!(connectivity["nets"].is_array());
    assert_eq!(connectivity["part_transforms"][0]["rotation"], 180.);
    assert_eq!(
        pads["part_transforms"][0]["rotation"], 90.,
        "earlier response retains its source pose"
    );
}

#[test]
fn render_frame_carries_the_exact_silkscreen_source_transform() {
    let library = HashMap::from([(
        "asymmetric".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:Asymmetric".into()),
            footprint_model: Some(crate::FootprintModel {
                width: 80.0,
                height: 40.0,
                body: crate::FootprintBody {
                    x: 20.0,
                    y: 10.0,
                    width: 40.0,
                    height: 20.0,
                    round: None,
                },
                pads: vec![],
                silk: vec![crate::common::footprint::KicadSilkDto {
                    side: "front".into(),
                    width: 1.2,
                    points: vec![[10.0, 5.0], [25.0, 5.0]],
                }],
            }),
            ..Default::default()
        },
    )]);
    let mut project = Project::new("silk-transform");
    project.board.parts.push(BoardPart {
        id: "part-a".into(),
        component_id: "r".into(),
        component_path: None,
        source_key: None,
        refdes: "R1".into(),
        footprint_ref: "Test:Asymmetric".into(),
        x: 100.0,
        y: 200.0,
        rotation: 90.0,
        flipped: true,
        layer: "back".into(),
        lock: None,
    });
    let frame = build_board_render_model(&project, &library);
    assert_eq!(frame.part_transforms.len(), 1);
    let placement = &frame.part_transforms[0];
    assert_eq!((placement.width, placement.height), (80.0, 40.0));
    assert_eq!(
        (placement.x, placement.y, placement.rotation),
        (100.0, 200.0, 90.0)
    );
    assert!(placement.flipped);
    assert_eq!(placement.side, "back");
    assert_eq!(frame.silk.len(), 1);
    assert_eq!(frame.silk[0].part_id, "r");
    assert_eq!(frame.silk[0].side, "back");
    for (point, local) in frame.silk[0].points.iter().zip([[10.0, 5.0], [25.0, 5.0]]) {
        let expected = transform_footprint_point(
            placement.width,
            placement.height,
            placement.rotation,
            placement.flipped,
            local[0],
            local[1],
        );
        assert!((point[0] - (placement.x + expected.0)).abs() < 1e-9);
        assert!((point[1] - (placement.y + expected.1)).abs() < 1e-9);
    }
    assert!(serde_json::to_value(&frame).unwrap()["part_transforms"].is_array());
}

fn filled_zone_project() -> Project {
    let mut project = Project::new("saved-fill");
    let edge = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    for i in 0..4 {
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: format!("edge-{i}"),
            layer: "board_outline".into(),
            width: 1.0,
            net_name: None,
            x1: edge[i][0],
            y1: edge[i][1],
            x2: edge[(i + 1) % 4][0],
            y2: edge[(i + 1) % 4][1],
        });
    }
    for (id, x0, x1) in [("left", 0.0, 50.0), ("right", 50.0, 100.0)] {
        project.board.zones.push(BoardZone {
            id: id.into(),
            layer: "front_copper".into(),
            net_name: "GND".into(),
            outline: vec![[x0, 0.0], [x1, 0.0], [x1, 100.0], [x0, 100.0]],
            clearance: 2.5,
            edge_clearance: 0.0,
            thermal_relief: false,
            spoke_width: 2.5,
        });
    }
    project
}

fn track_knockouts(pour: &RenderPour) -> usize {
    pour.knockouts
        .iter()
        .filter(|k| matches!(k, PourKnockout::Track { width, .. } if (*width - 7.0).abs() < 1e-9))
        .count()
}

#[test]
fn a_saved_zone_fill_is_drawn_until_refilled_while_checks_flood_afresh() {
    let mut project = filled_zone_project();
    let library = HashMap::new();
    assert_eq!(refill_native_zones(&mut project, &library, None), 2);
    // A route through the left zone after the fill.
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "sig".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("SIG".into()),
        x1: 10.0,
        y1: 50.0,
        x2: 40.0,
        y2: 50.0,
    });
    let display = build_board_display_model(&project, &library);
    let left = display.pours.iter().find(|p| p.id == "left").unwrap();
    let right = display.pours.iter().find(|p| p.id == "right").unwrap();
    // The editor keeps the fill as flooded and says it is out of date.
    assert_eq!(track_knockouts(left), 0);
    assert!(left.fill_stale);
    // The other zone's inputs include no foreign copper near it... but the
    // board changed, so it is honestly reported too.
    assert!(right.fill_stale);
    // DRC, Gerber and connectivity never use the saved fill.
    let fresh = build_board_render_model(&project, &library);
    let fresh_left = fresh.pours.iter().find(|p| p.id == "left").unwrap();
    assert_eq!(track_knockouts(fresh_left), 1);
    assert!(!fresh_left.fill_stale);

    // B: refill makes the drawn fill current again.
    refill_native_zones(&mut project, &library, None);
    let display = build_board_display_model(&project, &library);
    let left = display.pours.iter().find(|p| p.id == "left").unwrap();
    assert_eq!(track_knockouts(left), 1);
    assert!(display.pours.iter().all(|p| !p.fill_stale));
}

#[test]
fn editing_one_zone_does_not_date_another_zones_fill() {
    let mut project = filled_zone_project();
    let library = HashMap::new();
    refill_native_zones(&mut project, &library, None);
    project.board.zones[0].clearance = 4.0;
    let display = build_board_display_model(&project, &library);
    assert!(
        display
            .pours
            .iter()
            .find(|p| p.id == "left")
            .unwrap()
            .fill_stale
    );
    assert!(
        !display
            .pours
            .iter()
            .find(|p| p.id == "right")
            .unwrap()
            .fill_stale
    );
    // Refilling one zone leaves the other's saved fill alone, and a
    // removed zone's fill is dropped.
    project.board.zones.remove(1);
    assert_eq!(
        refill_native_zones(&mut project, &library, Some(&["left".to_string()])),
        1
    );
    assert_eq!(project.board.zone_fills.len(), 1);
    assert_eq!(project.board.zone_fills[0].zone_id, "left");
}

#[test]
fn a_drawn_zone_outline_is_kept_and_recut_to_the_board_on_refill() {
    let mut project = filled_zone_project();
    let library = HashMap::new();
    let drawn = vec![
        [-20.0, -10.0],
        [130.0, -10.0],
        [130.0, 120.0],
        [-20.0, 120.0],
    ];
    project.board.zones.truncate(1);
    project.board.zones[0].outline = vec![[0.0, 0.0], [50.0, 0.0], [50.0, 100.0], [0.0, 100.0]];
    project
        .board
        .zone_drawn_outlines
        .push(core_rs::ZoneDrawnOutline {
            zone_id: "left".into(),
            outline: drawn.clone(),
        });
    refill_native_zones(&mut project, &library, None);
    // The copper is the drawn rectangle cut to the board; the drawing stays.
    let copper = &project.board.zones[0].outline;
    assert_eq!(copper.len(), 4);
    for corner in [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]] {
        assert!(copper
            .iter()
            .any(|p| (p[0] - corner[0]).abs() < 1e-6 && (p[1] - corner[1]).abs() < 1e-6));
    }
    assert_eq!(project.board.zone_drawn_outlines[0].outline, drawn);
    // A removed zone's drawing goes with it.
    project.board.zones.clear();
    refill_native_zones(&mut project, &library, None);
    assert!(project.board.zone_drawn_outlines.is_empty());
}

#[test]
fn an_unfilled_zone_keeps_its_outline_but_pours_nothing_until_filled_again() {
    let mut project = filled_zone_project();
    let library = HashMap::new();
    project
        .board
        .zone_drawn_outlines
        .push(core_rs::ZoneDrawnOutline {
            zone_id: "left".into(),
            outline: vec![[-10.0, -10.0], [50.0, -10.0], [50.0, 110.0], [-10.0, 110.0]],
        });
    refill_native_zones(&mut project, &library, None);
    assert_eq!(
        unfill_native_zones(&mut project, Some(&["left".to_string()])).unwrap(),
        1
    );
    // No copper: neither the editor nor checks and fabrication see it.
    assert!(project.board.zones.iter().all(|zone| zone.id != "left"));
    assert!(build_board_render_model(&project, &library)
        .pours
        .iter()
        .all(|p| p.id != "left"));
    assert!(build_board_display_model(&project, &library)
        .pours
        .iter()
        .all(|p| p.id != "left"));
    // Its outline and drawing are kept, and survive a refill (B) of the rest.
    refill_native_zones(&mut project, &library, None);
    assert_eq!(project.board.unfilled_zones.len(), 1);
    assert_eq!(project.board.zone_drawn_outlines.len(), 1);
    // Filling it again re-cuts the drawing to the board and floods it.
    assert_eq!(
        restore_unfilled_zones(&mut project, Some(&["left".to_string()])).unwrap(),
        1
    );
    refill_native_zones(&mut project, &library, Some(&["left".to_string()]));
    assert!(project.board.unfilled_zones.is_empty());
    let left = project
        .board
        .zones
        .iter()
        .find(|zone| zone.id == "left")
        .unwrap();
    assert!(left
        .outline
        .iter()
        .all(|p| p[0] >= 0.0 && p[1] >= 0.0 && p[1] <= 100.0));
    assert!(project
        .board
        .zone_fills
        .iter()
        .any(|fill| fill.zone_id == "left"));
}

#[test]
fn a_zone_drawn_around_the_board_is_cut_to_the_board_edge() {
    let board = [[0.0, 0.0], [100.0, 0.0], [100.0, 80.0], [0.0, 80.0]];
    let around = vec![[-20.0, -10.0], [130.0, -10.0], [130.0, 95.0], [-20.0, 95.0]];
    let clipped = resolve_pour_outline(around, &board).unwrap();
    assert_eq!(clipped.len(), 4);
    for corner in board {
        assert!(clipped
            .iter()
            .any(|p| (p[0] - corner[0]).abs() < 1e-6 && (p[1] - corner[1]).abs() < 1e-6));
    }
    // Inside the board, the drawn outline is kept exactly.
    let inside = vec![[10.0, 10.0], [40.0, 10.0], [40.0, 30.0]];
    assert_eq!(
        resolve_pour_outline(inside.clone(), &board).unwrap(),
        inside
    );
    // A cut across a slanted board edge must still pass the outline
    // checks, here and in the ChangeSet engine.
    let chamfered = [
        [15.0, 0.0],
        [100.0, 0.0],
        [100.0, 80.0],
        [0.0, 80.0],
        [0.0, 15.0],
    ];
    let across = vec![[-10.0, -10.0], [60.0, -10.0], [40.0, 50.0], [-10.0, 50.0]];
    let cut = resolve_pour_outline(across, &chamfered).unwrap();
    assert!(cut.len() >= 4);
    let mut project = Project::new("chamfer-cut");
    for i in 0..chamfered.len() {
        let (a, b) = (chamfered[i], chamfered[(i + 1) % chamfered.len()]);
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: format!("edge-{i}"),
            layer: "board_outline".into(),
            width: 1.0,
            net_name: None,
            x1: a[0],
            y1: a[1],
            x2: b[0],
            y2: b[1],
        });
    }
    let zone = BoardZone {
        id: "z".into(),
        layer: "front_copper".into(),
        net_name: "GND".into(),
        outline: cut,
        clearance: 2.5,
        edge_clearance: 2.5,
        thermal_relief: true,
        spoke_width: 2.5,
    };
    apply_changeset(
        &mut project,
        &ChangeSet {
            id: "add".into(),
            author: "test".into(),
            rationale: None,
            created_at: String::new(),
            operations: vec![ChangeSetOperation::AddBoardZone { zone }],
        },
    )
    .unwrap();
    // Entirely off the board there is nothing to pour.
    assert!(resolve_pour_outline(vec![[200.0, 0.0], [300.0, 0.0], [300.0, 50.0]], &board).is_err());
}

#[test]
fn board_edge_clearance_preserves_the_join_between_same_net_pours() {
    let mut project = Project::new("joined-pours");
    let edge = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    for i in 0..4 {
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: format!("edge-{i}"),
            layer: "board_outline".into(),
            width: 1.0,
            net_name: None,
            x1: edge[i][0],
            y1: edge[i][1],
            x2: edge[(i + 1) % 4][0],
            y2: edge[(i + 1) % 4][1],
        });
    }
    for (id, x0, x1) in [("left", 0.0, 50.0), ("right", 50.0, 100.0)] {
        project.board.zones.push(BoardZone {
            id: id.into(),
            layer: "front_copper".into(),
            net_name: "GND".into(),
            outline: vec![[x0, 0.0], [x1, 0.0], [x1, 100.0], [x0, 100.0]],
            clearance: 2.5,
            edge_clearance: 0.0,
            thermal_relief: false,
            spoke_width: 2.5,
        });
    }
    let model = build_board_render_model(&project, &HashMap::new());
    let cleared = |pour: &RenderPour, x: f64, y: f64| {
        pour.knockouts.iter().any(|k| match k {
            PourKnockout::Track {
                x1,
                y1,
                x2,
                y2,
                width,
            } => {
                crate::common::geometry::point_segment_distance(x, y, *x1, *y1, *x2, *y2)
                    < width / 2.0
            }
            _ => false,
        })
    };
    assert_eq!(model.pours.len(), 2);
    for pour in &model.pours {
        assert_eq!(
            pour.edge_clearance, 0.0,
            "do not inset the authored zone again"
        );
        assert!(
            !cleared(pour, 50.0, 50.0),
            "the shared copper seam must conduct"
        );
        assert!(
            cleared(pour, if pour.id == "left" { 1.0 } else { 99.0 }, 50.0),
            "the physical board edge must retain its clearance"
        );
    }
}

fn via_command_test_state() -> AppState {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("air-eda-route-via-{suffix}"));
    let paths = crate::LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    AppState::new(
        paths,
        String::new(),
        Arc::new(crate::db::ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
    )
}

#[test]
fn decoupling_legalization_clears_fixed_parts_and_previous_rotated_caps() {
    let library = HashMap::from([(
        "cap".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:Cap".into()),
            footprint_model: Some(crate::FootprintModel {
                width: 40.0,
                height: 20.0,
                body: crate::FootprintBody {
                    x: 0.0,
                    y: 0.0,
                    width: 40.0,
                    height: 20.0,
                    round: None,
                },
                pads: vec![],
                silk: vec![],
            }),
            ..Default::default()
        },
    )]);
    let mut occupied = vec![(100.0, 100.0, 200.0, 200.0), (70.0, 70.0, 100.0, 100.0)];
    for rotation in [0.0, 90.0, 270.0, 0.0] {
        let mut part = BoardPart {
            lock: None,
            id: "cap".into(),
            component_id: "c1".into(),
            component_path: None,
            source_key: None,
            refdes: "C1".into(),
            footprint_ref: "Test:Cap".into(),
            x: 90.0,
            y: 90.0,
            rotation,
            flipped: false,
            layer: "front".into(),
        };
        legalize_cap_placement(&mut part, &mut occupied, 4.0, &library);
        let a = part_world_bbox(&part, &library).unwrap();
        for b in &occupied[..occupied.len() - 1] {
            assert!(
                a.2 <= b.0 - 4.0 + 1e-6
                    || a.0 >= b.2 + 4.0 - 1e-6
                    || a.3 <= b.1 - 4.0 + 1e-6
                    || a.1 >= b.3 + 4.0 - 1e-6
            );
        }
    }
}

#[test]
fn pour_outline_accepts_a_simple_polygon_inside_the_board() {
    let board = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    let outline = vec![[10.0, 10.0], [90.0, 10.0], [90.0, 90.0], [10.0, 90.0]];
    assert_eq!(validate_pour_outline(&outline, &board), Ok(()));
}

#[test]
fn pour_outline_rejects_invalid_custom_polygons() {
    let board = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    assert!(validate_pour_outline(&[[1.0, 1.0], [2.0, 2.0]], &board).is_err());
    assert!(validate_pour_outline(&[[1.0, 1.0], [f64::NAN, 2.0], [2.0, 2.0]], &board).is_err());
    assert!(validate_pour_outline(
        &[[10.0, 10.0], [90.0, 90.0], [10.0, 90.0], [90.0, 10.0]],
        &board,
    )
    .is_err());
    assert!(validate_pour_outline(&[[10.0, 10.0], [110.0, 10.0], [10.0, 90.0]], &board).is_err());
}

#[test]
fn pour_stitch_prepends_reflow_copper_and_reports_added_ids() {
    let generated_trace = BoardTrace {
        bulge: 0.0,
        id: "generated-stub".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        net_name: Some("GND".to_string()),
        x1: 5.0,
        y1: 5.0,
        x2: 10.0,
        y2: 5.0,
    };
    let extra_trace = BoardTrace {
        bulge: 0.0,
        id: "manual-reflow".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        net_name: Some("ENABLE".to_string()),
        x1: 0.0,
        y1: 0.0,
        x2: 0.0,
        y2: 10.0,
    };
    let mut plan = crate::auto_router::PourStitchPlan {
        changeset: ChangeSet {
            id: "pour-stitch-inner".to_string(),
            author: "pcb-pour".to_string(),
            operations: vec![ChangeSetOperation::AddTrace {
                trace: generated_trace,
            }],
            rationale: None,
            created_at: String::new(),
        },
        trace_ids: vec!["generated-stub".to_string()],
        via_ids: vec![],
        skipped: vec![],
    };

    prepend_pour_stitch_extra_operations(
        &mut plan,
        vec![
            ChangeSetOperation::RemoveTrace {
                trace_id: "blocking-trace".to_string(),
            },
            ChangeSetOperation::AddTrace { trace: extra_trace },
        ],
    );

    assert!(matches!(
        plan.changeset.operations.first(),
        Some(ChangeSetOperation::RemoveTrace { trace_id }) if trace_id == "blocking-trace"
    ));
    assert_eq!(plan.trace_ids, ["manual-reflow", "generated-stub"]);
    assert_eq!(plan.changeset.operations.len(), 3);
}

#[test]
fn pour_stitch_rejects_non_copper_reflow_operations() {
    let placement = [ChangeSetOperation::MovePart {
        part_id: "u1".to_string(),
        x: Some(10.0),
        y: None,
        rotation: None,
        flipped: None,
        layer: None,
    }];
    assert!(validate_pour_stitch_extra_operations(&placement, false).is_err());
    assert!(validate_pour_stitch_extra_operations(&placement, true).is_ok());
    let remove = [ChangeSetOperation::RemoveBoardKeepout {
        keepout_id: "k".into(),
    }];
    assert!(validate_pour_stitch_extra_operations(&remove, true).is_err());
}

#[test]
fn pour_stitch_extra_zone_is_allowed_and_clone_only() {
    let zone = BoardZone {
        id: "zone-5v-front".to_string(),
        layer: "front_copper".to_string(),
        net_name: "+5V".to_string(),
        outline: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]],
        clearance: 2.0,
        edge_clearance: 2.0,
        thermal_relief: false,
        spoke_width: 2.0,
    };
    let extra = vec![ChangeSetOperation::AddBoardZone { zone }];
    validate_pour_stitch_extra_operations(&extra, false).unwrap();
    let original = Project::default();
    let mut clone = original.clone();
    apply_changeset(
        &mut clone,
        &ChangeSet {
            id: "clone-zone".to_string(),
            author: "test".to_string(),
            rationale: None,
            created_at: String::new(),
            operations: extra,
        },
    )
    .unwrap();
    assert!(original.board.zones.is_empty());
    assert_eq!(clone.board.zones[0].id, "zone-5v-front");
}

#[test]
fn pour_stitch_omits_only_exact_generated_copper_ids() {
    let mut plan = crate::auto_router::PourStitchPlan {
        changeset: ChangeSet {
            id: "pour-stitch-inner".to_string(),
            author: "pcb-pour".to_string(),
            operations: vec![
                ChangeSetOperation::AddTrace {
                    trace: BoardTrace {
                        bulge: 0.0,
                        id: "generated-trace".to_string(),
                        layer: "front_copper".to_string(),
                        width: 2.0,
                        net_name: Some("GND".to_string()),
                        x1: 0.0,
                        y1: 0.0,
                        x2: 5.0,
                        y2: 0.0,
                    },
                },
                ChangeSetOperation::AddVia {
                    via: BoardVia {
                        id: "generated-via".to_string(),
                        x: 5.0,
                        y: 0.0,
                        diameter: 6.0,
                        drill: 3.0,
                        net_name: Some("GND".to_string()),
                        stack: None,
                    },
                },
            ],
            rationale: None,
            created_at: String::new(),
        },
        trace_ids: vec!["generated-trace".to_string()],
        via_ids: vec!["generated-via".to_string()],
        skipped: vec![],
    };

    omit_pour_stitch_generated_operations(&mut plan, &["generated-trace".to_string()]).unwrap();
    assert!(plan.trace_ids.is_empty());
    assert_eq!(plan.via_ids, ["generated-via"]);
    assert_eq!(plan.changeset.operations.len(), 1);
    assert!(omit_pour_stitch_generated_operations(&mut plan, &["unknown".to_string()]).is_err());
    assert!(omit_pour_stitch_generated_operations(
        &mut plan,
        &["generated-via".to_string(), "generated-via".to_string()]
    )
    .is_err());
}

#[test]
fn pour_request_deserializes_mcp_object_outline_points() {
    let request: PourRequest = serde_json::from_value(serde_json::json!({
        "net": "GND",
        "outline": [{"x": 10.0, "y": 20.0}, {"x": 30.0, "y": 20.0}, {"x": 20.0, "y": 40.0}]
    }))
    .unwrap();
    let points: Vec<_> = request
        .outline
        .unwrap()
        .into_iter()
        .map(PourOutlinePoint::coordinates)
        .collect();
    assert_eq!(points, [[10.0, 20.0], [30.0, 20.0], [20.0, 40.0]]);
}

#[test]
fn custom_pour_only_knocks_out_foreign_copper_near_its_polygon() {
    let mut project = Project::default();
    project.board.zones.push(BoardZone {
        id: "local-gnd".to_string(),
        layer: "front_copper".to_string(),
        net_name: "GND".to_string(),
        outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
        clearance: 2.5,
        edge_clearance: 2.5,
        thermal_relief: false,
        spoke_width: 2.5,
    });
    for (id, x) in [("near", 50.0), ("far", 200.0)] {
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: id.to_string(),
            layer: "front_copper".to_string(),
            width: 2.0,
            net_name: Some("VCC".to_string()),
            x1: x,
            y1: 20.0,
            x2: x,
            y2: 80.0,
        });
    }
    let model = build_board_render_model(&project, &HashMap::new());
    assert_eq!(model.pours[0].knockouts.len(), 1);
    assert!(matches!(
        model.pours[0].knockouts[0],
        PourKnockout::Track { .. }
    ));
}

#[test]
fn custom_pour_preserves_remote_same_net_traces() {
    let mut board = Board::default();
    board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "remote".to_string(),
        layer: "in2_copper".to_string(),
        width: 5.0,
        net_name: Some("+3V3".to_string()),
        x1: 200.0,
        y1: 200.0,
        x2: 300.0,
        y2: 200.0,
    });
    assert!(redundant_pour_trace_ids(&board, "+3V3", "in2_copper", true).is_empty());
    assert_eq!(
        redundant_pour_trace_ids(&board, "+3V3", "in2_copper", false),
        ["remote"]
    );
}

#[test]
fn inner_pours_only_consider_plated_pads_for_thermals_and_knockouts() {
    let pad = |plated| BoardPad {
        angle: 0.0,
        shape: String::new(),
        roundrect_rratio: 0.25,
        refdes: "J1".to_string(),
        component_id: "component".to_string(),
        component_path: None,
        pin: "1".to_string(),
        net: Some("GND".to_string()),
        cx: 10.0,
        cy: 10.0,
        w: 4.0,
        h: 4.0,
        part_cx: 10.0,
        part_cy: 10.0,
        side: "front".to_string(),
        plated,
        round: false,
    };
    assert!(!pad_on_zone_layer(&pad(false), "in1_copper"));
    assert!(pad_on_zone_layer(&pad(true), "in1_copper"));
    assert!(pad_on_zone_layer(&pad(false), "front_copper"));
    assert!(!pad_on_zone_layer(&pad(false), "back_copper"));
}

#[test]
fn foreign_via_blocks_a_thermal_spoke() {
    let zone = BoardZone {
        id: "gnd".to_string(),
        layer: "in1_copper".to_string(),
        net_name: "GND".to_string(),
        outline: vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]],
        clearance: 2.0,
        edge_clearance: 2.0,
        thermal_relief: true,
        spoke_width: 2.5,
    };
    let spoke = PourSpoke {
        x: 10.0,
        y: 10.0,
        w: 5.0,
        h: 2.5,
    };
    let mut board = Board::default();
    board.vias.push(BoardVia {
        id: "foreign".to_string(),
        x: 12.5,
        y: 11.25,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("VCC".to_string()),
        stack: None,
    });
    assert!(!spoke_is_clear(&spoke, &zone, &board, &[], zone.clearance));
    board.vias[0].net_name = Some("GND".to_string());
    assert!(spoke_is_clear(&spoke, &zone, &board, &[], zone.clearance));
}

#[test]
fn interactive_route_response_exposes_geometry_without_a_trace_id() {
    let response = InteractiveRouteResponse {
        segments: vec![InteractiveRouteSegment {
            bulge: 0.0,
            x1: 1.0,
            y1: 2.0,
            x2: 3.0,
            y2: 4.0,
        }],
        net_name: "SIG".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        start: InteractiveRoutePoint { x: 1.0, y: 2.0 },
        end: InteractiveRoutePoint { x: 3.0, y: 4.0 },
        end_anchor: None,
    };

    let value = serde_json::to_value(response).unwrap();
    assert_eq!(value["segments"][0]["x1"], 1.0);
    assert!(value["segments"][0].get("id").is_none());
    assert!(value["segments"][0].get("layer").is_none());
    assert_eq!(value["net_name"], "SIG");
    assert_eq!(value["layer"], "front_copper");
}

fn route_pad(component_id: &str, pin: &str, net: &str, x: f64, y: f64, side: &str) -> BoardPad {
    BoardPad {
        angle: 0.0,
        shape: String::new(),
        roundrect_rratio: 0.25,
        refdes: component_id.to_uppercase(),
        component_id: component_id.to_string(),
        component_path: None,
        pin: pin.to_string(),
        net: Some(net.to_string()),
        cx: x,
        cy: y,
        w: 8.0,
        h: 8.0,
        part_cx: x,
        part_cy: y,
        side: side.to_string(),
        plated: false,
        round: false,
    }
}

#[test]
fn a_pad_boxed_in_on_every_side_gives_no_candidate_instead_of_failing() {
    let project = Project::default();
    // An 8 x 8 pad hemmed in by foreign pads touching it on all four sides:
    // no stub can leave it, so there is simply no route.
    let mut pads = vec![route_pad("u1", "1", "SIG", 100.0, 100.0, "front")];
    for (x, y) in [
        (108.0, 100.0),
        (92.0, 100.0),
        (100.0, 108.0),
        (100.0, 92.0),
        (108.0, 108.0),
        (92.0, 92.0),
        (108.0, 92.0),
        (92.0, 108.0),
    ] {
        pads.push(route_pad("u2", "1", "GND", x, y, "front"));
    }
    let mut resolved = ResolvedInteractiveRoute {
        curve: None,
        net_name: "SIG".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        start: InteractiveRoutePoint { x: 100.0, y: 100.0 },
        end: InteractiveRoutePoint { x: 160.0, y: 100.0 },
        end_anchor: None,
        endpoint_pad_centres: vec![(100.0, 100.0)],
        end_on_copper: false,
        end_split_trace: None,
    };
    assert!(interactive_route_segments(&project, &pads, &mut resolved).is_none());
}

#[test]
fn interactive_route_resolves_stored_net_width_layer_and_endpoint() {
    let mut project = Project::default();
    project.design_rules.min_track_width = 1.5;
    project.design_rules.default_track_width = 2.0;
    project.board.net_settings.push(BoardNetSetting {
        net_name: "SIG".to_string(),
        trace_width: Some(3.2),
        via_diameter: None,
        via_drill: None,
    });
    let pads = vec![
        route_pad("r1", "1", "SIG", 10.0, 20.0, "front"),
        route_pad("r2", "1", "SIG", 100.0, 20.0, "front"),
    ];
    let request = InteractiveRouteRequest {
        curve: None,
        x1: 10.5,
        y1: 20.5,
        x2: 99.5,
        y2: 20.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: None,
        start_via_id: None,
    };

    let resolved = resolve_interactive_route(&project, &pads, &request).unwrap();

    assert_eq!(resolved.net_name, "SIG");
    assert_eq!(resolved.width, 3.2);
    assert_eq!(resolved.layer, "front_copper");
    assert_eq!((resolved.start.x, resolved.start.y), (10.0, 20.0));
    assert_eq!((resolved.end.x, resolved.end.y), (100.0, 20.0));
    assert_eq!(resolved.end_anchor.unwrap().component_id, "r2");
}

#[test]
fn interactive_route_supports_routing_between_multi_pad_same_pin_pads() {
    let project = Project::default();
    let pads = vec![
        route_pad("sw4", "1", "BTN2", 185.25, 315.25, "front"),
        route_pad("sw4", "1", "BTN2", 226.75, 315.25, "front"),
    ];

    let forward_request = InteractiveRouteRequest {
        curve: None,
        x1: 185.25,
        y1: 315.25,
        x2: 226.75,
        y2: 315.25,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: Some(InteractiveRouteAnchorIntent {
            component_id: "sw4".to_string(),
            component_path: None,
            pin: "1".to_string(),
        }),
        start_is_anchor: true,
        continuation: None,
        start_via_id: None,
    };
    let mut forward_resolved =
        resolve_interactive_route(&project, &pads, &forward_request).unwrap();
    assert_eq!(
        (forward_resolved.start.x, forward_resolved.start.y),
        (185.25, 315.25)
    );
    assert_eq!(
        (forward_resolved.end.x, forward_resolved.end.y),
        (226.75, 315.25)
    );
    let forward_segments = interactive_route_segments(&project, &pads, &mut forward_resolved);
    assert!(
        forward_segments.as_ref().is_some_and(|s| !s.is_empty()),
        "expected valid route from first pin-1 pad to second pin-1 pad"
    );

    let reverse_request = InteractiveRouteRequest {
        curve: None,
        x1: 226.75,
        y1: 315.25,
        x2: 185.25,
        y2: 315.25,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: Some(InteractiveRouteAnchorIntent {
            component_id: "sw4".to_string(),
            component_path: None,
            pin: "1".to_string(),
        }),
        start_is_anchor: true,
        continuation: None,
        start_via_id: None,
    };
    let mut reverse_resolved =
        resolve_interactive_route(&project, &pads, &reverse_request).unwrap();
    assert_eq!(
        (reverse_resolved.start.x, reverse_resolved.start.y),
        (226.75, 315.25)
    );
    assert_eq!(
        (reverse_resolved.end.x, reverse_resolved.end.y),
        (185.25, 315.25)
    );
    let reverse_segments = interactive_route_segments(&project, &pads, &mut reverse_resolved);
    assert!(
        reverse_segments.as_ref().is_some_and(|s| !s.is_empty()),
        "expected valid route from second pin-1 pad to first pin-1 pad"
    );
}

#[test]
fn interactive_route_allows_bend_between_0603_pads_without_snapping_back_to_start() {
    let mut project = Project::default();
    project.design_rules.default_track_width = 2.0;
    project.design_rules.min_clearance = 1.5;

    let mut r7_pin1 = route_pad("r7", "1", "PIN_20_BOOT1", 357.75, 128.0, "front");
    r7_pin1.w = 8.0;
    r7_pin1.h = 9.5;
    let mut r7_pin2 = route_pad("r7", "2", "GND", 374.25, 128.0, "front");
    r7_pin2.w = 8.0;
    r7_pin2.h = 9.5;
    let mut u1_pin20 = route_pad("u1", "20", "PIN_20_BOOT1", 338.5, 154.375, "front");
    u1_pin20.w = 3.0;
    u1_pin20.h = 14.75;
    let pads = vec![r7_pin1, r7_pin2, u1_pin20];

    // Leg 1: start at R7:1 -> bend point cleanly in the gap between R7:1 and R7:2.
    let leg1_request = InteractiveRouteRequest {
        curve: None,
        x1: 357.75,
        y1: 128.0,
        x2: 366.0,
        y2: 128.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: Some(InteractiveRouteAnchorIntent {
            component_id: "r7".to_string(),
            component_path: None,
            pin: "1".to_string(),
        }),
        start_is_anchor: true,
        continuation: None,
        start_via_id: None,
    };
    let mut leg1_resolved = resolve_interactive_route(&project, &pads, &leg1_request).unwrap();
    assert_eq!((leg1_resolved.start.x, leg1_resolved.start.y), (357.75, 128.0));
    assert_eq!((leg1_resolved.end.x, leg1_resolved.end.y), (366.0, 128.0));
    let leg1_native = interactive_route_segments(&project, &pads, &mut leg1_resolved)
        .expect("expected valid leg between R7 pads");
    assert!(!leg1_native.is_empty());
    let leg1_last = leg1_native.last().unwrap();
    assert!((leg1_last.x2 - 366.0).hypot(leg1_last.y2 - 128.0) < 1e-6);

    let leg1_base =
        resolve_interactive_route_with_target(&project, &pads, &leg1_request, false).unwrap();
    let leg1_snapshot = interactive_route_snapshot(&project, &pads, &leg1_base);
    let leg1_local = leg1_snapshot
        .preview(366.0, 128.0)
        .expect("WASM snapshot should return preview for gap between R7 pads");
    assert_eq!(
        serde_json::to_value(&leg1_local).unwrap(),
        serde_json::to_value(&leg1_native).unwrap()
    );

    // Clicking within PAD_TARGET_SNAP of the destination pad edge still snaps to its centre.
    let mut target_pad_request = leg1_request.clone();
    target_pad_request.x2 = 340.5;
    target_pad_request.y2 = 146.5; // inside edge of U1:20 (338.5 +/- 1.5, 154.375 +/- 7.375)
    let resolved_target = resolve_interactive_route(&project, &pads, &target_pad_request).unwrap();
    assert_eq!(
        (resolved_target.end.x, resolved_target.end.y),
        (338.5, 154.375)
    );

    // Leg 2: continue upward from (366.0, 128.0) while still within 14.0 of R7:1.
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "trace-r7-1".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        net_name: Some("PIN_20_BOOT1".to_string()),
        x1: 357.75,
        y1: 128.0,
        x2: 366.0,
        y2: 128.0,
    });
    let mut leg2_pads = pads;
    let mut leg2_request = InteractiveRouteRequest {
        curve: None,
        x1: 366.0,
        y1: 128.0,
        x2: 366.0,
        y2: 118.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: Some(InteractiveRouteContinuation {
            trace_id: "trace-r7-1".to_string(),
            endpoint: "end".to_string(),
            via_id: None,
        }),
        start_via_id: None,
    };
    resolve_route_continuation(&project, &mut leg2_request, &mut leg2_pads).unwrap();
    let mut leg2_resolved = resolve_interactive_route(&project, &leg2_pads, &leg2_request).unwrap();
    assert_eq!((leg2_resolved.end.x, leg2_resolved.end.y), (366.0, 118.0));
    let leg2_native = interactive_route_segments(&project, &leg2_pads, &mut leg2_resolved)
        .expect("expected valid upward continuation from gap between R7 pads");
    assert!(!leg2_native.is_empty());
    let leg2_last = leg2_native.last().unwrap();
    assert!((leg2_last.x2 - 366.0).hypot(leg2_last.y2 - 118.0) < 1e-6);

    let leg2_base =
        resolve_interactive_route_with_target(&project, &leg2_pads, &leg2_request, false).unwrap();
    let leg2_snapshot = interactive_route_snapshot(&project, &leg2_pads, &leg2_base);
    let leg2_local = leg2_snapshot
        .preview(366.0, 118.0)
        .expect("WASM snapshot should return preview for upward continuation");
    assert_eq!(
        serde_json::to_value(&leg2_local).unwrap(),
        serde_json::to_value(&leg2_native).unwrap()
    );
}

#[test]
fn interactive_route_exempts_only_resolved_physical_endpoint_pads() {
    let project = Project::default();
    let mut unconnected = route_pad("r3", "1", "", 60.0, 20.0, "front");
    unconnected.net = None;
    let pads = vec![
        route_pad("r1", "1", "SIG", 10.0, 20.0, "front"),
        route_pad("r2", "1", "SIG", 100.0, 20.0, "front"),
        unconnected,
    ];
    let request = InteractiveRouteRequest {
        curve: None,
        x1: 10.0,
        y1: 20.0,
        // A free click that happens to be at an unconnected pad centre is
        // not a routable endpoint and must not open that pad's keepout.
        x2: 60.0,
        y2: 20.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: None,
        start_via_id: None,
    };
    let free_end = resolve_interactive_route(&project, &pads, &request).unwrap();
    assert_eq!(free_end.endpoint_pad_centres, vec![(10.0, 20.0)]);

    let physical_end = resolve_interactive_route(
        &project,
        &pads,
        &InteractiveRouteRequest {
            curve: None,
            x2: 100.0,
            y2: 20.0,
            ..request
        },
    )
    .unwrap();
    assert_eq!(
        physical_end.endpoint_pad_centres,
        vec![(10.0, 20.0), (100.0, 20.0)]
    );

    // A continuation creates a zero-sized virtual pad solely for the
    // server-side layer/net checks. It is not a physical copper pad to
    // exempt from the grid.
    let mut continued_project = Project::default();
    continued_project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "trace-1".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        net_name: Some("SIG".to_string()),
        x1: 0.0,
        y1: 0.0,
        x2: 20.0,
        y2: 0.0,
    });
    let mut continuation = InteractiveRouteRequest {
        curve: None,
        x1: 999.0,
        y1: 999.0,
        x2: 60.0,
        y2: 20.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: Some(InteractiveRouteContinuation {
            trace_id: "trace-1".to_string(),
            endpoint: "end".to_string(),
            via_id: None,
        }),
        start_via_id: None,
    };
    let mut continuation_unconnected = route_pad("r3", "1", "", 60.0, 20.0, "front");
    continuation_unconnected.net = None;
    let mut continuation_pads = vec![continuation_unconnected];
    resolve_route_continuation(
        &continued_project,
        &mut continuation,
        &mut continuation_pads,
    )
    .unwrap();
    let virtual_start =
        resolve_interactive_route(&continued_project, &continuation_pads, &continuation).unwrap();
    assert!(virtual_start.endpoint_pad_centres.is_empty());
}

fn own_track_project() -> Project {
    let mut project = Project::default();
    project.design_rules.min_track_width = 1.5;
    project.design_rules.default_track_width = 2.0;
    // An existing SIG track, ending off the router's half-unit lattice.
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "t-run".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("SIG".into()),
        x1: 0.3,
        y1: 0.7,
        x2: 50.3,
        y2: 0.7,
    });
    // A second, separate SIG track to join.
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "t-target".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("SIG".into()),
        x1: 100.0,
        y1: -40.0,
        x2: 100.0,
        y2: 40.0,
    });
    project
}

#[tokio::test]
async fn interactive_preview_is_reused_only_for_matching_unchanged_board_and_footprints() {
    async fn run(case: &str) -> serde_json::Value {
        let state = via_command_test_state();
        let mut project = own_track_project();
        project.id = format!("route-cache-{case}");
        let footprint:crate::FootprintModel=serde_json::from_value(serde_json::json!({"width":10,"height":10,"body":{"x":0,"y":0,"width":10,"height":10},"pads":[]})).unwrap();
        state.footprints.write().await.insert(
            "TEST".into(),
            ComponentFootprint {
                footprint_ref: Some("TEST".into()),
                footprint_model: Some(footprint),
                ..Default::default()
            },
        );
        project.board.parts.push(BoardPart {
            id: "p".into(),
            component_id: "c".into(),
            component_path: None,
            source_key: None,
            refdes: "U1".into(),
            footprint_ref: "TEST".into(),
            x: 500.,
            y: 500.,
            rotation: 0.,
            flipped: false,
            layer: "front".into(),
            lock: None,
        });
        let id = project.id.clone();
        state.projects.write().await.insert(id.clone(), project);
        let request = InteractiveRouteRequest {
            curve: None,
            x1: 0.0,
            y1: 0.0,
            x2: 80.3,
            y2: 0.7,
            requested_layer: Some("front_copper".into()),
            width_override: None,
            source_anchor: None,
            start_is_anchor: false,
            continuation: Some(InteractiveRouteContinuation {
                trace_id: "t-run".into(),
                endpoint: "end".into(),
                via_id: None,
            }),
            start_via_id: None,
        };
        let response = preview_interactive_route(
            Path(id.clone()),
            State(state.clone()),
            Json(request.clone()),
        )
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::OK);
        let preview: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(
            !preview["segments"].as_array().unwrap().is_empty(),
            "{preview}"
        );
        let mut actual = request;
        if case == "pointer" {
            actual.x2 = 78.3;
        }
        if case == "board" {
            state
                .projects
                .write()
                .await
                .get_mut(&id)
                .unwrap()
                .board
                .traces
                .push(BoardTrace {
                    bulge: 0.0,
                    id: "foreign".into(),
                    layer: "front_copper".into(),
                    width: 2.,
                    net_name: Some("OTHER".into()),
                    x1: 65.,
                    y1: -5.,
                    x2: 65.,
                    y2: 5.,
                });
        }
        if case == "footprint" {
            state
                .footprints
                .write()
                .await
                .get_mut("TEST")
                .unwrap()
                .footprint_model
                .as_mut()
                .unwrap()
                .width = 11.;
        }
        let response = commit_interactive_route(Path(id), State(state), axum::extract::Query(Default::default()), Json(actual))
            .await
            .into_response();
        let status = response.status();
        let result: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{result}");
        result
    }
    assert_eq!(run("same").await["preview_reused"], true);
    assert_eq!(run("pointer").await["preview_reused"], false);
    assert_eq!(run("board").await["preview_reused"], false);
    assert_eq!(run("footprint").await["preview_reused"], false);
}

fn route_from_run_end(
    project: &Project,
    x2: f64,
    y2: f64,
) -> (ResolvedInteractiveRoute, Vec<InteractiveRouteSegment>) {
    let mut request = InteractiveRouteRequest {
        curve: None,
        x1: 0.0,
        y1: 0.0,
        x2,
        y2,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: Some(InteractiveRouteContinuation {
            trace_id: "t-run".into(),
            endpoint: "end".into(),
            via_id: None,
        }),
        start_via_id: None,
    };
    let mut pads = Vec::new();
    resolve_route_continuation(project, &mut request, &mut pads).unwrap();
    let mut resolved = resolve_interactive_route(project, &pads, &request).unwrap();
    let segments = interactive_route_segments(project, &pads, &mut resolved).unwrap();
    (resolved, segments)
}

#[test]
fn a_leg_from_an_off_grid_track_end_carries_straight_on_without_slivers() {
    let project = own_track_project();
    let (resolved, segments) = route_from_run_end(&project, 80.3, 0.7);
    // One straight run from the exact start: no jog onto the grid, and no
    // stub at the end.
    assert_eq!(segments.len(), 1, "{segments:?}");
    assert_eq!((segments[0].x1, segments[0].y1), (50.3, 0.7));
    assert!((segments[0].y2 - 0.7).abs() < 1e-9);
    assert!(!resolved.end_on_copper);
}

#[test]
fn a_free_leg_ends_at_its_last_corner_rather_than_a_sliver_past_it() {
    let project = own_track_project();
    // Not on a 45° line from the start: the router would finish its
    // diagonal one cell short and add a half-unit stub.
    let (resolved, segments) = route_from_run_end(&project, 70.3, 20.2);
    assert!(
        segments
            .iter()
            .all(|s| (s.x2 - s.x1).hypot(s.y2 - s.y1) > 1.0 + 1e-9),
        "{segments:?}"
    );
    let last = segments.last().unwrap();
    assert_eq!((last.x2, last.y2), (resolved.end.x, resolved.end.y));
}

#[test]
fn a_leg_ending_on_its_own_track_lands_on_it_and_marks_the_split() {
    let project = own_track_project();
    // The cursor is beside the target track, not on its centreline.
    let (resolved, segments) = route_from_run_end(&project, 101.5, 0.7);
    assert!(resolved.end_on_copper);
    assert_eq!(resolved.end_split_trace.as_deref(), Some("t-target"));
    assert_eq!((resolved.end.x, resolved.end.y), (100.0, 0.7));
    let last = segments.last().unwrap();
    assert_eq!((last.x2, last.y2), (100.0, 0.7));
    // Every segment is a real length, not a sliver.
    assert!(
        segments
            .iter()
            .all(|s| (s.x2 - s.x1).hypot(s.y2 - s.y1) > 0.4),
        "{segments:?}"
    );
}

#[test]
fn a_leg_keeps_off_the_track_it_starts_from() {
    let project = own_track_project();
    // A cursor just above the start track, back along it: running along
    // the track first used to lay new copper on top of it.
    let (_, segments) = route_from_run_end(&project, 20.3, 6.7);
    let band = 2.0;
    for s in &segments {
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let (x, y) = (s.x1 + (s.x2 - s.x1) * t, s.y1 + (s.y2 - s.y1) * t);
            if (x - 50.3).hypot(y - 0.7) <= band + 1.5 {
                continue;
            }
            let gap = crate::common::geometry::point_segment_distance(x, y, 0.3, 0.7, 50.3, 0.7);
            assert!(
                gap >= band - 1e-6,
                "({x},{y}) lies on the start track: {segments:?}"
            );
        }
    }
}

#[test]
fn route_continuation_can_change_layers_only_on_a_physical_same_net_through_hole() {
    let mut project = Project::default();
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "lead".into(),
        layer: "front_copper".into(),
        width: 2.,
        net_name: Some("SIG".into()),
        x1: 20.,
        y1: 30.,
        x2: 50.,
        y2: 30.,
    });
    let request = InteractiveRouteRequest {
        curve: None,
        x1: 50.,
        y1: 30.,
        x2: 90.,
        y2: 30.,
        requested_layer: Some("back_copper".into()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: Some(InteractiveRouteContinuation {
            trace_id: "lead".into(),
            endpoint: "end".into(),
            via_id: None,
        }),
        start_via_id: None,
    };
    let mut pad = route_pad("j1", "1", "SIG", 50., 30., "front");
    pad.plated = true;
    let mut through = request.clone();
    let mut pads = vec![pad];
    resolve_route_continuation(&project, &mut through, &mut pads).unwrap();
    assert_eq!(
        resolve_interactive_route(&project, &pads, &through)
            .unwrap()
            .layer,
        "back_copper"
    );
    let mut pad = route_pad("j1", "1", "SIG", 50., 30., "front");
    pad.plated = false;
    let mut smd = request.clone();
    let mut pads = vec![pad];
    resolve_route_continuation(&project, &mut smd, &mut pads).unwrap();
    assert!(resolve_interactive_route(&project, &pads, &smd)
        .err()
        .unwrap()
        .contains("requires front_copper"));
    let mut pad = route_pad("j1", "1", "OTHER", 50., 30., "front");
    pad.plated = true;
    let mut foreign = request;
    let mut pads = vec![pad];
    resolve_route_continuation(&project, &mut foreign, &mut pads).unwrap();
    assert!(resolve_interactive_route(&project, &pads, &foreign)
        .err()
        .unwrap()
        .contains("requires front_copper"));
}

#[tokio::test]
async fn route_layer_change_on_through_hole_never_inserts_a_via() {
    for plated in [true, false] {
        let state = via_command_test_state();
        state.footprints.write().await.insert("Test:Pad".into(),ComponentFootprint {
            footprint_ref:Some("Test:Pad".into()),
            footprint_model:Some(serde_json::from_value(serde_json::json!({"width":10,"height":10,"body":{"x":0,"y":0,"width":10,"height":10},"pads":[{"pin":"1","x":5,"y":5,"width":6,"height":6,"plated_through":plated,"hole_diameter":if plated {3.0} else {0.0}}]})).unwrap()),
            ..Default::default()
        });
        let mut project = Project::new("via-pad");
        project.schematic.components.push(serde_json::from_value(serde_json::json!({"id":"j1","refdes":"J1","value":"test","footprint_ref":"Test:Pad"})).unwrap());
        project.schematic.nets.push(Net {
            name: "SIG".into(),
            pins: vec!["j1:1".into()],
        });
        project.board.parts.push(BoardPart {
            id: "p1".into(),
            component_id: "j1".into(),
            component_path: None,
            source_key: None,
            refdes: "J1".into(),
            footprint_ref: "Test:Pad".into(),
            x: 95.,
            y: 95.,
            rotation: 0.,
            flipped: false,
            layer: "front".into(),
            lock: None,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "lead".into(),
            layer: "front_copper".into(),
            width: 2.,
            net_name: Some("SIG".into()),
            x1: 70.,
            y1: 100.,
            x2: 100.,
            y2: 100.,
        });
        state
            .projects
            .write()
            .await
            .insert(project.id.clone(), project);
        let request = InteractiveRouteViaRequest {
            continuation: InteractiveRouteContinuation {
                trace_id: "lead".into(),
                endpoint: "end".into(),
                via_id: None,
            },
            requested_layer: "back_copper".into(),
        };
        let response = commit_interactive_route_via(
            Path("via-pad".into()),
            State(state.clone()),
            Json(request),
        )
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::OK, "plated={plated}");
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        let projects = state.projects.read().await;
        assert_eq!(
            projects["via-pad"].board.vias.len(),
            if plated { 0 } else { 1 },
            "{body}"
        );
        assert_eq!(body["continuation"]["via_id"].is_null(), plated, "{body}");
    }
}

#[test]
fn interactive_route_starts_from_a_saved_via_on_any_copper_layer() {
    // A via placed on its own, with no trace yet, is a valid route start:
    // the net and centre come from the saved via, and a through via lets
    // the leg leave on whichever copper layer is active.
    let mut project = Project::default();
    project.board.layer_count = 4;
    project.board.vias.push(BoardVia {
        id: "via-7".to_string(),
        x: 50.0,
        y: 30.0,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("SIG".to_string()),
        stack: None,
    });
    for layer in ["front_copper", "in1_copper", "back_copper"] {
        let mut request = InteractiveRouteRequest {
            curve: None,
            // Browser coordinates are only intent; the via centre wins.
            x1: 51.0,
            y1: 29.0,
            x2: 90.0,
            y2: 30.0,
            requested_layer: Some(layer.to_string()),
            width_override: None,
            source_anchor: None,
            start_is_anchor: false,
            continuation: None,
            start_via_id: Some("via-7".to_string()),
        };
        let mut pads = Vec::new();
        resolve_route_continuation(&project, &mut request, &mut pads).unwrap();
        let resolved = resolve_interactive_route(&project, &pads, &request).unwrap();
        assert_eq!(resolved.net_name, "SIG");
        assert_eq!(resolved.layer, layer);
        assert_eq!((resolved.start.x, resolved.start.y), (50.0, 30.0));
        assert!(resolved.endpoint_pad_centres.is_empty());
        let mut resolved = resolved;
        let segments = interactive_route_segments(&project, &pads, &mut resolved).unwrap();
        assert_eq!((segments[0].x1, segments[0].y1), (50.0, 30.0));
    }

    let mut missing = InteractiveRouteRequest {
        curve: None,
        x1: 0.0,
        y1: 0.0,
        x2: 10.0,
        y2: 0.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: None,
        start_via_id: Some("via-404".to_string()),
    };
    assert!(
        resolve_route_continuation(&project, &mut missing, &mut Vec::new())
            .err()
            .unwrap()
            .contains("not persisted")
    );
}

#[test]
fn interactive_route_never_snaps_to_a_foreign_pad_and_rejects_an_invalid_copper_layer() {
    let project = Project::default();
    let pads = vec![
        route_pad("r1", "1", "SIG", 10.0, 20.0, "front"),
        route_pad("r2", "1", "GND", 100.0, 20.0, "front"),
    ];
    let foreign_target = InteractiveRouteRequest {
        curve: None,
        x1: 10.0,
        y1: 20.0,
        x2: 100.0,
        y2: 20.0,
        requested_layer: Some("front_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: None,
        start_via_id: None,
    };
    // A foreign pad under the cursor is not a target: the end stays a free
    // point, and the pad stays out of the exempt endpoint pads, so it
    // remains an obstacle the leg must stop clear of.
    let foreign = resolve_interactive_route(&project, &pads, &foreign_target).unwrap();
    assert!(foreign.end_anchor.is_none());
    assert!(!foreign
        .endpoint_pad_centres
        .iter()
        .any(|&(x, y)| (x - 100.0).abs() < 1e-6 && (y - 20.0).abs() < 1e-6));

    let invalid_layer = InteractiveRouteRequest {
        curve: None,
        requested_layer: Some("silkscreen".to_string()),
        x2: 50.0,
        y2: 20.0,
        ..foreign_target
    };
    let layer_error = resolve_interactive_route(&project, &pads, &invalid_layer)
        .err()
        .unwrap();
    assert!(layer_error.contains("not a copper layer"));
}

#[test]
fn inner_layer_continuation_stays_on_its_trace_layer_until_a_via_is_persisted() {
    let mut project = Project::default();
    project.board.layer_count = 4;
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "trace-1".to_string(),
        layer: "in1_copper".to_string(),
        width: 2.0,
        net_name: Some("SIG".to_string()),
        x1: 0.0,
        y1: 0.0,
        x2: 20.0,
        y2: 0.0,
    });
    let request = InteractiveRouteRequest {
        curve: None,
        x1: 999.0,
        y1: 999.0,
        x2: 40.0,
        y2: 0.0,
        requested_layer: Some("in2_copper".to_string()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: Some(InteractiveRouteContinuation {
            trace_id: "trace-1".to_string(),
            endpoint: "end".to_string(),
            via_id: None,
        }),
        start_via_id: None,
    };
    let mut no_via_request = request.clone();
    let mut pads = Vec::new();
    resolve_route_continuation(&project, &mut no_via_request, &mut pads).unwrap();
    assert!(resolve_interactive_route(&project, &pads, &no_via_request)
        .err()
        .unwrap()
        .contains("requires in1_copper"));

    let mut same_layer_request = request.clone();
    same_layer_request.requested_layer = Some("in1_copper".to_string());
    let mut pads = Vec::new();
    resolve_route_continuation(&project, &mut same_layer_request, &mut pads).unwrap();
    assert_eq!(
        resolve_interactive_route(&project, &pads, &same_layer_request)
            .unwrap()
            .layer,
        "in1_copper"
    );

    let mut implicit_layer_request = same_layer_request.clone();
    implicit_layer_request.requested_layer = None;
    let mut pads = Vec::new();
    resolve_route_continuation(&project, &mut implicit_layer_request, &mut pads).unwrap();
    assert_eq!(
        resolve_interactive_route(&project, &pads, &implicit_layer_request)
            .unwrap()
            .layer,
        "in1_copper"
    );

    project.board.vias.push(BoardVia {
        id: "via-1".to_string(),
        x: 20.0,
        y: 0.0,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("SIG".to_string()),
        stack: None,
    });
    let mut with_via_request = request;
    with_via_request.continuation.as_mut().unwrap().via_id = Some("via-1".to_string());
    let mut pads = Vec::new();
    resolve_route_continuation(&project, &mut with_via_request, &mut pads).unwrap();
    assert_eq!(
        resolve_interactive_route(&project, &pads, &with_via_request)
            .unwrap()
            .layer,
        "in2_copper"
    );
}

#[test]
fn invalid_net_via_pair_falls_back_to_the_valid_design_rule_pair() {
    let mut project = Project::default();
    project.board.net_settings.push(BoardNetSetting {
        net_name: "SIG".to_string(),
        trace_width: None,
        // A client cannot use the two maxima independently: this pair is
        // invalid because the drill exceeds the diameter.
        via_diameter: Some(5.0),
        via_drill: Some(6.0),
    });

    assert_eq!(resolve_via_dimensions(&project, "SIG").unwrap(), (6.0, 3.0));
}

#[test]
fn standalone_via_contact_includes_the_middle_of_saved_copper() {
    let trace = BoardTrace {
        bulge: 0.0,
        id: "trace-1".to_string(),
        layer: "front_copper".to_string(),
        width: 2.0,
        net_name: Some("SIG".to_string()),
        x1: 0.0,
        y1: 0.0,
        x2: 20.0,
        y2: 0.0,
    };
    assert_eq!(point_segment_distance(10.0, 0.0, &trace), 0.0);
    assert!(point_segment_distance(10.0, 1.0, &trace) <= 1.0);
}

#[test]
fn a_route_endpoint_rejects_a_second_via_for_the_same_net() {
    let mut board = Board::default();
    board.vias.push(BoardVia {
        id: "via-1".to_string(),
        x: 20.0,
        y: 0.0,
        diameter: 6.0,
        drill: 3.0,
        net_name: Some("SIG".to_string()),
        stack: None,
    });
    assert!(has_matching_via(&board, "SIG", 20.0, 0.0));
    assert!(!has_matching_via(&board, "GND", 20.0, 0.0));
    assert!(!has_matching_via(&board, "SIG", 20.0, 0.1));
}

#[tokio::test]
async fn route_via_command_adds_then_undoes_once_and_rejects_a_second_add() {
    let state = via_command_test_state();
    let mut project = Project {
        id: "route-via".to_string(),
        name: "Route via".to_string(),
        ..Project::default()
    };
    project.board.layer_count = 4;
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "trace-1".to_string(),
        layer: "in1_copper".to_string(),
        width: 2.0,
        net_name: Some("SIG".to_string()),
        x1: 0.0,
        y1: 0.0,
        x2: 20.0,
        y2: 0.0,
    });
    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);
    let continuation = InteractiveRouteContinuation {
        trace_id: "trace-1".to_string(),
        endpoint: "end".to_string(),
        via_id: None,
    };
    let add = commit_interactive_route_via(
        axum::extract::Path("route-via".to_string()),
        crate::auth::State(state.clone()),
        axum::Json(InteractiveRouteViaRequest {
            continuation: continuation.clone(),
            requested_layer: "in2_copper".to_string(),
        }),
    )
    .await
    .into_response();
    assert_eq!(add.status(), StatusCode::OK);
    let saved = state
        .projects
        .read()
        .await
        .get("route-via")
        .unwrap()
        .board
        .clone();
    assert_eq!(saved.vias.len(), 1);
    let via_id = saved.vias[0].id.clone();

    let duplicate = commit_interactive_route_via(
        axum::extract::Path("route-via".to_string()),
        crate::auth::State(state.clone()),
        axum::Json(InteractiveRouteViaRequest {
            continuation: continuation.clone(),
            requested_layer: "in2_copper".to_string(),
        }),
    )
    .await
    .into_response();
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let undo = undo_interactive_route_via(
        axum::extract::Path("route-via".to_string()),
        crate::auth::State(state.clone()),
        axum::Json(InteractiveRouteContinuation {
            via_id: Some(via_id),
            ..continuation
        }),
    )
    .await
    .into_response();
    assert_eq!(undo.status(), StatusCode::OK);
    let body = axum::body::to_bytes(undo.into_body(), usize::MAX)
        .await
        .unwrap();
    let result: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(result["restored_layer"], "in1_copper");
    assert!(state
        .projects
        .read()
        .await
        .get("route-via")
        .unwrap()
        .board
        .vias
        .is_empty());
}

fn candidate(component_id: &str, occurrence: usize, seed: (f64, f64)) -> SchematicPartCandidate {
    SchematicPartCandidate {
        id: format!("part-{component_id}-{occurrence}"),
        source_key: format!("{component_id}@{occurrence}"),
        legacy_source_key: format!("{component_id}#{occurrence}"),
        component_id: component_id.to_string(),
        component_path: component_id.to_string(),
        refdes: component_id.to_uppercase(),
        footprint_ref: "R_0603".to_string(),
        seed_x: seed.0,
        seed_y: seed.1,
    }
}

fn placed(id: &str, component_id: &str, source_key: Option<&str>, at: (f64, f64)) -> BoardPart {
    BoardPart {
        lock: None,
        id: id.to_string(),
        component_id: component_id.to_string(),
        component_path: None,
        source_key: source_key.map(str::to_string),
        refdes: component_id.to_uppercase(),
        footprint_ref: "R_0603".to_string(),
        x: at.0,
        y: at.1,
        layer: "back".to_string(),
        rotation: 90.0,
        flipped: true,
    }
}

#[test]
fn placed_parts_keep_their_placement_and_new_ones_take_the_sheet_position() {
    let existing = vec![placed("bp-r1", "r1", Some("r1@0"), (500.0, 400.0))];
    let candidates = vec![
        candidate("r1", 0, (10.0, 10.0)),
        candidate("r2", 0, (120.0, 120.0)),
    ];

    let outcome = reconcile_board_parts(&existing, &candidates, PartSyncStrategy::Replace);

    assert_eq!((outcome.added, outcome.kept), (1, 1));
    assert!(outcome.removed.is_empty());
    let r1 = &outcome.parts[0];
    // The board's placement wins over the schematic seed, id included.
    assert_eq!(r1.id, "bp-r1");
    assert_eq!((r1.x, r1.y), (500.0, 400.0));
    assert_eq!(
        (r1.layer.as_str(), r1.rotation, r1.flipped),
        ("back", 90.0, true)
    );
    let r2 = &outcome.parts[1];
    assert_eq!((r2.x, r2.y), (120.0, 120.0));
    assert_eq!(
        (r2.layer.as_str(), r2.rotation, r2.flipped),
        ("front", 0.0, false)
    );
}

#[test]
fn replace_drops_parts_the_schematic_lost_and_merge_keeps_them() {
    let existing = vec![
        placed("bp-r1", "r1", Some("r1@0"), (500.0, 400.0)),
        placed("bp-r9", "r9", Some("r9@0"), (700.0, 400.0)),
    ];
    let candidates = vec![candidate("r1", 0, (10.0, 10.0))];

    let replaced = reconcile_board_parts(&existing, &candidates, PartSyncStrategy::Replace);
    assert_eq!(replaced.parts.len(), 1);
    assert_eq!(replaced.removed.len(), 1);
    assert_eq!(replaced.removed[0].id, "bp-r9");

    let merged = reconcile_board_parts(&existing, &candidates, PartSyncStrategy::Merge);
    assert_eq!(merged.parts.len(), 2);
    assert!(merged.removed.is_empty());
    assert!(merged.parts.iter().any(|part| part.id == "bp-r9"));
}

#[test]
fn legacy_keyed_and_unkeyed_boards_still_match_their_candidate() {
    // A board written before occurrence keys existed carries the index key,
    // and an older one carries no key at all.
    let existing = vec![
        placed("bp-r1", "r1", Some("r1#0"), (500.0, 400.0)),
        placed("bp-r2", "r2", None, (600.0, 400.0)),
    ];
    let candidates = vec![
        candidate("r1", 0, (10.0, 10.0)),
        candidate("r2", 0, (20.0, 20.0)),
    ];

    let outcome = reconcile_board_parts(&existing, &candidates, PartSyncStrategy::Replace);

    assert_eq!((outcome.added, outcome.kept), (0, 2));
    assert_eq!((outcome.parts[0].x, outcome.parts[0].y), (500.0, 400.0));
    assert_eq!((outcome.parts[1].x, outcome.parts[1].y), (600.0, 400.0));
    // Both are re-keyed to the canonical source key on the way through.
    assert_eq!(outcome.parts[0].source_key.as_deref(), Some("r1@0"));
}

#[test]
fn canonical_paths_win_when_hierarchy_changes_occurrence_order() {
    let mut left = placed("left", "r1", Some("r1@0"), (500.0, 400.0));
    let mut right = placed("right", "r1", Some("r1@1"), (700.0, 600.0));
    left.component_path = Some(core_rs::ComponentInstancePath::parse("/top/i/left/c/r1").unwrap());
    right.component_path =
        Some(core_rs::ComponentInstancePath::parse("/top/i/right/c/r1").unwrap());
    let mut first = candidate("r1", 0, (0.0, 0.0));
    let mut second = candidate("r1", 1, (0.0, 0.0));
    first.component_path = "/top/i/right/c/r1".into();
    second.component_path = "/top/i/left/c/r1".into();
    let outcome =
        reconcile_board_parts(&[left, right], &[first, second], PartSyncStrategy::Replace);
    assert_eq!((outcome.added, outcome.kept), (0, 2));
    assert!(outcome.removed.is_empty());
    assert_eq!(
        (
            outcome.parts[0].id.as_str(),
            outcome.parts[0].x,
            outcome.parts[0].y
        ),
        ("right", 700.0, 600.0)
    );
    assert_eq!(
        (
            outcome.parts[1].id.as_str(),
            outcome.parts[1].x,
            outcome.parts[1].y
        ),
        ("left", 500.0, 400.0)
    );
}

#[test]
fn copper_reaching_a_removed_part_goes_with_it() {
    let pad = |component_id: &str, cx: f64| BoardPad {
        angle: 0.0,
        shape: String::new(),
        roundrect_rratio: 0.25,
        refdes: component_id.to_uppercase(),
        component_id: component_id.to_string(),
        component_path: None,
        pin: "1".to_string(),
        net: Some("SIG".to_string()),
        cx,
        cy: 0.0,
        w: 8.0,
        h: 8.0,
        part_cx: cx,
        part_cy: 0.0,
        side: "front".to_string(),
        plated: false,
        round: false,
    };
    let trace = |id: &str, x1: f64, x2: f64, layer: &str| BoardTrace {
        bulge: 0.0,
        id: id.to_string(),
        layer: layer.to_string(),
        width: 2.4,
        net_name: Some("SIG".to_string()),
        x1,
        y1: 0.0,
        x2,
        y2: 0.0,
    };
    let board = Board {
        traces: vec![
            trace("t-to-r9", 100.0, 700.0, "front_copper"),
            trace("t-elsewhere", 100.0, 300.0, "front_copper"),
            // Silkscreen crossing the same pad is not copper and stays.
            trace("t-silk", 100.0, 700.0, "silkscreen"),
        ],
        ..Board::default()
    };
    let pads = vec![pad("r1", 100.0), pad("r9", 700.0)];
    let removed = vec![placed("bp-r9", "r9", Some("r9@0"), (700.0, 0.0))];

    let kept = traces_without_removed_parts(&board, &pads, &removed);

    let ids: Vec<&str> = kept.iter().map(|trace| trace.id.as_str()).collect();
    assert_eq!(ids, vec!["t-elsewhere", "t-silk"]);
}

fn diff_pair_fixture() -> (Project, BoardDiffPairConstraint) {
    let mut project = Project::new("diff-route");
    project.board.layer_count = 4;
    let constraint = BoardDiffPairConstraint {
        id: "usb1-rx".to_string(),
        plus_net: "USB1_RXP".to_string(),
        minus_net: "USB1_RXN".to_string(),
        target_impedance_ohms: 90.0,
        spacing: 2.0,
        max_skew: 5.0,
        length_tolerance: 1.0,
        reference_layer: Some("in1_copper".to_string()),
    };
    project.board.diff_pair_constraints.push(constraint.clone());
    (project, constraint)
}

fn diff_pair_branch_request() -> DiffPairRouteRequest {
    DiffPairRouteRequest {
        centerline: vec![],
        plus_branches: vec![vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 10.0, y: 0.0 },
        ]],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 0.0, y: 4.0 },
            DiffPairRoutePoint { x: 10.0, y: 4.0 },
        ]],
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        layer: "front_copper".to_string(),
        width: 1.5,
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    }
}

#[test]
fn diff_pair_route_selective_trace_removes_are_validated_and_atomic() {
    let (mut project, constraint) = diff_pair_fixture();
    project.board.traces = vec![
        BoardTrace {
            bulge: 0.0,
            id: "plus-old".into(),
            layer: "front_copper".into(),
            width: 1.5,
            net_name: Some(constraint.plus_net.clone()),
            x1: 1.0,
            y1: 1.0,
            x2: 2.0,
            y2: 1.0,
        },
        BoardTrace {
            bulge: 0.0,
            id: "foreign".into(),
            layer: "front_copper".into(),
            width: 1.5,
            net_name: Some("OTHER".into()),
            x1: 1.0,
            y1: 2.0,
            x2: 2.0,
            y2: 2.0,
        },
    ];
    let mut request = diff_pair_branch_request();
    request.remove_trace_ids = vec!["plus-old".into()];
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(report.removed_trace_ids, ["plus-old"]);
    assert_eq!(report.plus_trace_ids.len(), 1);
    assert!(
        matches!(changeset.operations.first(), Some(ChangeSetOperation::RemoveTrace { trace_id }) if trace_id == "plus-old")
    );
    let mut duplicate = diff_pair_branch_request();
    duplicate.remove_trace_ids = vec!["plus-old".into(), "plus-old".into()];
    assert!(
        build_diff_pair_route_changeset(&project, &constraint, &duplicate)
            .unwrap_err()
            .contains("duplicate remove_trace_id")
    );
    apply_changeset(&mut project, &changeset).unwrap();
    assert!(!project
        .board
        .traces
        .iter()
        .any(|trace| trace.id == "plus-old"));
    for ids in [vec!["missing".into()], vec!["foreign".into()]] {
        let mut bad = diff_pair_branch_request();
        bad.remove_trace_ids = ids;
        assert!(build_diff_pair_route_changeset(&project, &constraint, &bad).is_err());
    }
    let mut conflict = diff_pair_branch_request();
    conflict.replace_existing = true;
    conflict.remove_trace_ids = vec!["foreign".into()];
    assert!(
        build_diff_pair_route_changeset(&project, &constraint, &conflict)
            .unwrap_err()
            .contains("cannot be combined")
    );
}

#[test]
fn diff_pair_route_selective_via_removes_are_validated_and_atomic() {
    let (mut project, constraint) = diff_pair_fixture();
    project.board.vias = vec![
        BoardVia {
            id: "plus-old-via".into(),
            x: 1.0,
            y: 1.0,
            diameter: 5.0,
            drill: 2.5,
            net_name: Some(constraint.plus_net.clone()),
            stack: None,
        },
        BoardVia {
            id: "foreign-via".into(),
            x: 2.0,
            y: 2.0,
            diameter: 5.0,
            drill: 2.5,
            net_name: Some("OTHER".into()),
            stack: None,
        },
    ];
    let mut request = diff_pair_branch_request();
    request.remove_via_ids = vec!["plus-old-via".into()];
    request.plus_vias = vec![DiffPairRouteVia {
        x: 1.0,
        y: 1.0,
        diameter: 4.5,
        drill: 2.5,
    }];
    request.minus_vias = vec![DiffPairRouteVia {
        x: 3.0,
        y: 3.0,
        diameter: 4.5,
        drill: 2.5,
    }];
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(report.removed_via_ids, ["plus-old-via"]);
    assert!(
        matches!(changeset.operations.first(), Some(ChangeSetOperation::RemoveVia { via_id }) if via_id == "plus-old-via")
    );
    guard_preview_board_ids(&project, &changeset).unwrap();
    apply_changeset(&mut project, &changeset).unwrap();
    assert!(!project
        .board
        .vias
        .iter()
        .any(|via| via.id == "plus-old-via"));
    for ids in [
        vec!["missing".into()],
        vec!["foreign-via".into()],
        vec!["plus-old-via".into(), "plus-old-via".into()],
    ] {
        let mut bad = diff_pair_branch_request();
        bad.remove_via_ids = ids;
        assert!(build_diff_pair_route_changeset(&project, &constraint, &bad).is_err());
    }
    let mut conflict = diff_pair_branch_request();
    conflict.replace_existing = true;
    conflict.remove_via_ids = vec!["foreign-via".into()];
    assert!(build_diff_pair_route_changeset(&project, &constraint, &conflict).is_err());
    let mut occupied = diff_pair_branch_request();
    occupied.plus_vias = vec![DiffPairRouteVia {
        x: 2.0,
        y: 2.0,
        diameter: 4.5,
        drill: 2.5,
    }];
    assert!(build_diff_pair_route_changeset(&project, &constraint, &occupied).is_err());
}

#[test]
fn routing_summary_includes_explicit_non_suffix_pair_with_lengths() {
    let mut project = Project::new("summary-explicit");
    project
        .board
        .diff_pair_constraints
        .push(BoardDiffPairConstraint {
            id: "cdc-usb2".to_string(),
            plus_net: "CDC_DP_CONN".to_string(),
            minus_net: "CDC_DM_CONN".to_string(),
            target_impedance_ohms: 90.0,
            spacing: 2.0,
            max_skew: 3.0,
            length_tolerance: 3.0,
            reference_layer: Some("in1_copper".to_string()),
        });
    project.board.traces = vec![
        BoardTrace {
            bulge: 0.0,
            id: "dp".to_string(),
            layer: "front_copper".to_string(),
            width: 1.5,
            net_name: Some("CDC_DP_CONN".to_string()),
            x1: 0.0,
            y1: 0.0,
            x2: 3.0,
            y2: 4.0,
        },
        BoardTrace {
            bulge: 0.0,
            id: "dm".to_string(),
            layer: "back_copper".to_string(),
            width: 1.5,
            net_name: Some("CDC_DM_CONN".to_string()),
            x1: 0.0,
            y1: 0.0,
            x2: 6.0,
            y2: 8.0,
        },
    ];

    let summary = board_routing_summary(&project);
    assert_eq!(summary.diff_pairs.len(), 1);
    let pair = &summary.diff_pairs[0];
    assert_eq!(pair.base, "cdc-usb2");
    assert_eq!(pair.plus, "CDC_DP_CONN");
    assert_eq!(pair.minus, "CDC_DM_CONN");
    assert_eq!(pair.len_plus, 5.0);
    assert_eq!(pair.len_minus, 10.0);
}

#[test]
fn routing_summary_does_not_duplicate_explicit_suffix_pair() {
    let mut project = Project::new("summary-no-duplicate");
    project.schematic.nets = vec![
        Net {
            name: "USB_DP".to_string(),
            pins: vec![],
        },
        Net {
            name: "USB_DN".to_string(),
            pins: vec![],
        },
    ];
    project
        .board
        .diff_pair_constraints
        .push(BoardDiffPairConstraint {
            id: "saved-usb".to_string(),
            plus_net: "USB_DP".to_string(),
            minus_net: "USB_DN".to_string(),
            target_impedance_ohms: 90.0,
            spacing: 2.0,
            max_skew: 3.0,
            length_tolerance: 3.0,
            reference_layer: None,
        });

    let summary = board_routing_summary(&project);
    assert_eq!(summary.diff_pairs.len(), 1);
    assert_eq!(summary.diff_pairs[0].base, "saved-usb");
}

#[test]
fn builds_an_atomic_diff_pair_route() {
    let (mut project, constraint) = diff_pair_fixture();
    let request = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 10.0, y: 10.0 },
            DiffPairRoutePoint { x: 40.0, y: 10.0 },
            DiffPairRoutePoint { x: 50.0, y: 20.0 },
        ],
        plus_branches: vec![],
        minus_branches: vec![],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(report.plus_trace_ids.len(), 2);
    assert_eq!(report.minus_trace_ids.len(), 2);
    assert_eq!(changeset.operations.len(), 4);
    apply_changeset(&mut project, &changeset).unwrap();
    assert_eq!(project.board.traces.len(), 4);
    assert!(project
        .board
        .traces
        .iter()
        .any(|trace| { trace.net_name.as_deref() == Some("USB1_RXP") }));
    assert!(project
        .board
        .traces
        .iter()
        .any(|trace| { trace.net_name.as_deref() == Some("USB1_RXN") }));
}

#[test]
fn diff_pair_route_preserves_collinear_split_trace_ids_and_coordinates() {
    let (project, constraint) = diff_pair_fixture();
    let request = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 10.0, y: 0.0 },
            DiffPairRoutePoint { x: 20.0, y: 0.0 },
        ],
        plus_branches: vec![],
        minus_branches: vec![],
        layer: "front_copper".to_string(),
        width: 2.0,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(
        report.plus_trace_ids,
        ["diff-usb1-rx-p-0", "diff-usb1-rx-p-1"]
    );
    let ChangeSetOperation::AddTrace { trace } = &changeset.operations[0] else {
        panic!()
    };
    assert_eq!(
        (trace.x1, trace.y1, trace.x2, trace.y2),
        (0.0, 2.0, 10.0, 2.0)
    );
    let ChangeSetOperation::AddTrace { trace } = &changeset.operations[1] else {
        panic!()
    };
    assert_eq!(
        (trace.x1, trace.y1, trace.x2, trace.y2),
        (10.0, 2.0, 20.0, 2.0)
    );
}

#[test]
fn diff_pair_route_rejects_invalid_layer_and_geometry() {
    let (project, constraint) = diff_pair_fixture();
    let invalid_layer = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 10.0, y: 0.0 },
        ],
        plus_branches: vec![],
        minus_branches: vec![],
        layer: "in3_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    assert!(build_diff_pair_route_changeset(&project, &constraint, &invalid_layer).is_err());

    let invalid_geometry = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
        ],
        plus_branches: vec![],
        minus_branches: vec![],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    assert!(build_diff_pair_route_changeset(&project, &constraint, &invalid_geometry).is_err());
}

#[test]
fn replacing_a_diff_pair_removes_both_old_members_in_the_same_changeset() {
    let (mut project, constraint) = diff_pair_fixture();
    for (id, net_name) in [("old-p", "USB1_RXP"), ("old-n", "USB1_RXN")] {
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: id.to_string(),
            layer: "front_copper".to_string(),
            width: 1.5,
            net_name: Some(net_name.to_string()),
            x1: 0.0,
            y1: 0.0,
            x2: 5.0,
            y2: 0.0,
        });
    }
    let request = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 10.0, y: 10.0 },
            DiffPairRoutePoint { x: 40.0, y: 10.0 },
        ],
        plus_branches: vec![],
        minus_branches: vec![],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: true,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, _) = build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(
        changeset
            .operations
            .iter()
            .filter(|operation| matches!(operation, ChangeSetOperation::RemoveTrace { .. }))
            .count(),
        2
    );
    apply_changeset(&mut project, &changeset).unwrap();
    assert!(!project.board.traces.iter().any(|trace| trace.id == "old-p"));
    assert!(!project.board.traces.iter().any(|trace| trace.id == "old-n"));
}

#[test]
fn diff_pair_route_adds_member_branches_atomically() {
    let (mut project, constraint) = diff_pair_fixture();
    let request = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 10.0, y: 0.0 },
        ],
        plus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: 1.0 },
            DiffPairRoutePoint { x: 20.0, y: 1.0 },
        ]],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: -1.0 },
            DiffPairRoutePoint { x: 20.0, y: -1.0 },
        ]],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(changeset.operations.len(), 4);
    assert!(report
        .plus_trace_ids
        .contains(&"diff-usb1-rx-p-branch-0-0".to_string()));
    assert!(report
        .minus_trace_ids
        .contains(&"diff-usb1-rx-n-branch-0-0".to_string()));
    assert_eq!(report.plus_length, 20.0);
    assert_eq!(report.minus_length, 20.0);
    apply_changeset(&mut project, &changeset).unwrap();
    assert_eq!(project.board.traces.len(), 4);
}

#[test]
fn diff_pair_route_rejects_short_or_duplicate_branches() {
    let (project, constraint) = diff_pair_fixture();
    for branch in [
        vec![DiffPairRoutePoint { x: 1.0, y: 1.0 }],
        vec![
            DiffPairRoutePoint { x: 1.0, y: 1.0 },
            DiffPairRoutePoint { x: 1.0, y: 1.0 },
        ],
    ] {
        let request = DiffPairRouteRequest {
            centerline: vec![
                DiffPairRoutePoint { x: 0.0, y: 0.0 },
                DiffPairRoutePoint { x: 10.0, y: 0.0 },
            ],
            plus_branches: vec![branch],
            minus_branches: vec![],
            layer: "front_copper".to_string(),
            width: 1.5,
            plus_layered_branches: vec![],
            minus_layered_branches: vec![],
            plus_vias: vec![],
            minus_vias: vec![],
            replace_existing: false,
            remove_trace_ids: vec![],
            remove_via_ids: vec![],
        };
        assert!(build_diff_pair_route_changeset(&project, &constraint, &request).is_err());
    }
}

#[test]
fn diff_pair_route_allows_branch_only_atomic_extension() {
    let (mut project, constraint) = diff_pair_fixture();
    let request = DiffPairRouteRequest {
        centerline: vec![],
        plus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: 1.0 },
            DiffPairRoutePoint { x: 20.0, y: 1.0 },
        ]],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: -1.0 },
            DiffPairRoutePoint { x: 20.0, y: -1.0 },
        ]],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(changeset.operations.len(), 2);
    assert_eq!(report.plus_trace_ids, ["diff-usb1-rx-p-branch-0-0"]);
    assert_eq!(report.minus_trace_ids, ["diff-usb1-rx-n-branch-0-0"]);
    assert_eq!((report.plus_length, report.minus_length), (10.0, 10.0));
    apply_changeset(&mut project, &changeset).unwrap();
    assert_eq!(project.board.traces.len(), 2);
}

#[test]
fn diff_pair_route_adds_layered_branches_and_member_vias_atomically() {
    let (mut project, constraint) = diff_pair_fixture();
    let request = DiffPairRouteRequest {
        centerline: vec![],
        plus_branches: vec![],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 0.0, y: -1.0 },
            DiffPairRoutePoint { x: 10.0, y: -1.0 },
        ]],
        plus_layered_branches: vec![DiffPairLayeredBranch {
            layer: "back_copper".to_string(),
            points: vec![
                DiffPairRoutePoint { x: 0.0, y: 1.0 },
                DiffPairRoutePoint { x: 10.0, y: 1.0 },
            ],
        }],
        minus_layered_branches: vec![],
        plus_vias: vec![DiffPairRouteVia {
            x: 0.0,
            y: 1.0,
            diameter: 5.0,
            drill: 2.5,
        }],
        minus_vias: vec![DiffPairRouteVia {
            x: 0.0,
            y: -1.0,
            diameter: 5.0,
            drill: 2.5,
        }],
        layer: "front_copper".to_string(),
        width: 1.5,
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, report) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(report.changeset_id, "route-diff-pair-usb1-rx");
    assert_eq!(changeset.id, report.changeset_id);
    assert_eq!(report.plus_trace_ids, ["diff-usb1-rx-p-branch-0-0"]);
    assert_eq!(report.minus_trace_ids, ["diff-usb1-rx-n-branch-0-0"]);
    assert_eq!(report.plus_via_ids, ["diff-usb1-rx-p-via-0"]);
    assert_eq!(report.minus_via_ids, ["diff-usb1-rx-n-via-0"]);
    let preview = crate::projects::preview_board_changeset_for_project(
        &project,
        &HashMap::new(),
        std::path::Path::new("."),
        &changeset,
    )
    .unwrap();
    assert!(preview.would_apply);
    assert!(project.board.traces.is_empty());
    assert!(project.board.vias.is_empty());
    apply_changeset(&mut project, &changeset).unwrap();
    assert_eq!(project.board.traces.len(), 2);
    assert_eq!(project.board.vias.len(), 2);
    assert_eq!(project.board.traces[0].layer, "back_copper");

    let (_, appended) = build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(appended.plus_trace_ids, ["diff-usb1-rx-p-branch-1-0"]);
    assert_eq!(appended.minus_trace_ids, ["diff-usb1-rx-n-branch-1-0"]);
    assert_eq!(appended.plus_via_ids, ["diff-usb1-rx-p-via-1"]);
    assert_eq!(appended.minus_via_ids, ["diff-usb1-rx-n-via-1"]);
}

#[test]
fn diff_pair_route_rejects_invalid_layered_branch_or_via() {
    let (project, constraint) = diff_pair_fixture();
    let request = DiffPairRouteRequest {
        centerline: vec![],
        plus_branches: vec![],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 0.0, y: -1.0 },
            DiffPairRoutePoint { x: 10.0, y: -1.0 },
        ]],
        plus_layered_branches: vec![DiffPairLayeredBranch {
            layer: "in3_copper".to_string(),
            points: vec![
                DiffPairRoutePoint { x: 0.0, y: 1.0 },
                DiffPairRoutePoint { x: 10.0, y: 1.0 },
            ],
        }],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        layer: "front_copper".to_string(),
        width: 1.5,
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    assert!(build_diff_pair_route_changeset(&project, &constraint, &request).is_err());
    let request = DiffPairRouteRequest {
        plus_layered_branches: vec![DiffPairLayeredBranch {
            layer: "front_copper".to_string(),
            points: vec![
                DiffPairRoutePoint { x: 0.0, y: 1.0 },
                DiffPairRoutePoint { x: 10.0, y: 1.0 },
            ],
        }],
        plus_vias: vec![DiffPairRouteVia {
            x: 0.0,
            y: 1.0,
            diameter: 4.0,
            drill: 4.0,
        }],
        ..request
    };
    assert!(build_diff_pair_route_changeset(&project, &constraint, &request).is_err());
}

#[test]
fn diff_pair_route_preview_is_read_only_and_matches_route_ids_and_metrics() {
    let (mut project, constraint) = diff_pair_fixture();
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "diff-usb1-rx-p-branch-0-0".to_string(),
        layer: "front_copper".to_string(),
        width: 1.5,
        net_name: Some(constraint.plus_net.clone()),
        x1: 0.0,
        y1: 2.0,
        x2: 10.0,
        y2: 2.0,
    });
    let request = DiffPairRouteRequest {
        centerline: vec![],
        plus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: 1.0 },
            DiffPairRoutePoint { x: 20.0, y: 1.0 },
        ]],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: -1.0 },
            DiffPairRoutePoint { x: 20.0, y: -1.0 },
        ]],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, route) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(route.plus_trace_ids, ["diff-usb1-rx-p-branch-1-0"]);
    assert_eq!(route.minus_trace_ids, ["diff-usb1-rx-n-branch-0-0"]);
    let trace_count = project.board.traces.len();
    let preview = crate::projects::preview_board_changeset_for_project(
        &project,
        &HashMap::new(),
        std::path::Path::new("."),
        &changeset,
    )
    .unwrap();
    assert!(preview.would_apply);
    assert_eq!(project.board.traces.len(), trace_count);
    assert!(!project
        .board
        .traces
        .iter()
        .any(|trace| trace.id == route.plus_trace_ids[0]));
    let affected: BTreeSet<_> = preview
        .affected_nets
        .iter()
        .map(|net| net.net_name.as_str())
        .collect();
    assert_eq!(affected, BTreeSet::from(["USB1_RXN", "USB1_RXP"]));
    let (_, applied_route) =
        build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert_eq!(route.plus_trace_ids, applied_route.plus_trace_ids);
    assert_eq!(route.minus_trace_ids, applied_route.minus_trace_ids);
    assert_eq!(route.skew, applied_route.skew);
}

#[test]
fn replacing_a_diff_pair_reuses_branch_ids_from_zero() {
    let (mut project, constraint) = diff_pair_fixture();
    for (id, net_name) in [
        ("diff-usb1-rx-p-branch-4-0", constraint.plus_net.as_str()),
        ("diff-usb1-rx-n-branch-7-0", constraint.minus_net.as_str()),
    ] {
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: id.to_string(),
            layer: "front_copper".to_string(),
            width: 1.5,
            net_name: Some(net_name.to_string()),
            x1: 0.0,
            y1: 0.0,
            x2: 1.0,
            y2: 0.0,
        });
    }
    let request = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 10.0, y: 0.0 },
        ],
        plus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: 1.0 },
            DiffPairRoutePoint { x: 20.0, y: 1.0 },
        ]],
        minus_branches: vec![vec![
            DiffPairRoutePoint { x: 10.0, y: -1.0 },
            DiffPairRoutePoint { x: 20.0, y: -1.0 },
        ]],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: true,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (_, route) = build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert!(route
        .plus_trace_ids
        .contains(&"diff-usb1-rx-p-branch-0-0".to_string()));
    assert!(route
        .minus_trace_ids
        .contains(&"diff-usb1-rx-n-branch-0-0".to_string()));
}

#[test]
fn diff_pair_route_rejects_implicit_existing_trace_id_replacement() {
    let (mut project, constraint) = diff_pair_fixture();
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "diff-usb1-rx-p-0".to_string(),
        layer: "front_copper".to_string(),
        width: 1.5,
        net_name: Some(constraint.plus_net.clone()),
        x1: 0.0,
        y1: 1.0,
        x2: 10.0,
        y2: 1.0,
    });
    let request = DiffPairRouteRequest {
        centerline: vec![
            DiffPairRoutePoint { x: 0.0, y: 0.0 },
            DiffPairRoutePoint { x: 10.0, y: 0.0 },
        ],
        plus_branches: vec![],
        minus_branches: vec![],
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    let (changeset, _) = build_diff_pair_route_changeset(&project, &constraint, &request).unwrap();
    assert!(guard_preview_board_ids(&project, &changeset).is_err());
}

#[test]
fn diff_pair_route_rejects_invalid_branch_only_requests() {
    let (project, constraint) = diff_pair_fixture();
    let branch = vec![vec![
        DiffPairRoutePoint { x: 0.0, y: 1.0 },
        DiffPairRoutePoint { x: 10.0, y: 1.0 },
    ]];
    for (plus_branches, minus_branches, replace_existing) in [
        (branch.clone(), vec![], false),
        (branch.clone(), branch.clone(), true),
    ] {
        let request = DiffPairRouteRequest {
            centerline: vec![],
            plus_branches,
            minus_branches,
            layer: "front_copper".to_string(),
            width: 1.5,
            plus_layered_branches: vec![],
            minus_layered_branches: vec![],
            plus_vias: vec![],
            minus_vias: vec![],
            replace_existing,
            remove_trace_ids: vec![],
            remove_via_ids: vec![],
        };
        assert!(build_diff_pair_route_changeset(&project, &constraint, &request).is_err());
    }
    let request = DiffPairRouteRequest {
        centerline: vec![DiffPairRoutePoint { x: 0.0, y: 0.0 }],
        plus_branches: branch.clone(),
        minus_branches: branch,
        layer: "front_copper".to_string(),
        width: 1.5,
        plus_layered_branches: vec![],
        minus_layered_branches: vec![],
        plus_vias: vec![],
        minus_vias: vec![],
        replace_existing: false,
        remove_trace_ids: vec![],
        remove_via_ids: vec![],
    };
    assert!(build_diff_pair_route_changeset(&project, &constraint, &request).is_err());
}

#[test]
fn a_leg_is_not_laid_again_over_its_own_track() {
    let mut project = Project::new("own-copper-leg");
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "t1".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("SIG".into()),
        x1: 0.0,
        y1: 0.0,
        x2: 100.0,
        y2: 0.0,
    });
    let leg = vec![
        InteractiveRouteSegment {
            bulge: 0.0,
            x1: 0.0,
            y1: 0.0,
            x2: 60.0,
            y2: 0.0,
        },
        InteractiveRouteSegment {
            bulge: 0.0,
            x1: 60.0,
            y1: 0.0,
            x2: 60.0,
            y2: 40.0,
        },
    ];
    // The first segment runs along the saved track; the second leaves it.
    assert_eq!(
        leading_segments_on_own_copper(&project.board, &leg, "front_copper", "SIG", 2.0),
        1
    );
    // Another net's copper, another layer, or a narrower track hides nothing.
    assert_eq!(
        leading_segments_on_own_copper(&project.board, &leg, "front_copper", "OTHER", 2.0),
        0
    );
    assert_eq!(
        leading_segments_on_own_copper(&project.board, &leg, "back_copper", "SIG", 2.0),
        0
    );
    assert_eq!(
        leading_segments_on_own_copper(&project.board, &leg, "front_copper", "SIG", 3.0),
        0
    );
    // A leg always lays its last segment.
    assert_eq!(
        leading_segments_on_own_copper(&project.board, &leg[..1], "front_copper", "SIG", 2.0),
        0
    );
}

#[test]
fn bus_lanes_offer_a_diagonal_at_every_position_between_two_rows() {
    // A 0.5 mm row on the left to a 0.8 mm row on the right, lower down.
    let lanes = bus_lane_candidates((100.0, 200.0), (400.0, 360.0));
    assert!(lanes.len() > 100);
    for lane in &lanes {
        assert_eq!(lane.first(), Some(&(100.0, 200.0)));
        assert_eq!(lane.last(), Some(&(400.0, 360.0)));
        for pair in lane.windows(2) {
            let (dx, dy) = ((pair[1].0 - pair[0].0).abs(), (pair[1].1 - pair[0].1).abs());
            // Every piece runs along an axis or at 45 degrees.
            assert!(dx < 1e-6 || dy < 1e-6 || (dx - dy).abs() < 1e-6, "{pair:?}");
        }
    }
    // The first lanes leave along the row's axis and differ only in where the
    // diagonal sits, so neighbours can take neighbouring lanes.
    assert_eq!(lanes[0][1], (100.0, 200.0));
    assert_eq!(lanes[1][1], (100.5, 200.0));
    assert_eq!(lanes[1][2], (260.5, 360.0));
    // Points in a straight line need no lane.
    assert!(bus_lane_candidates((0.0, 0.0), (50.0, 0.0)).is_empty());
}

#[test]
fn browser_route_snapshot_matches_native_search_and_copper_snapping() {
    let mut project = Project::new("browser-route");
    let pads = vec![
        route_pad("a", "1", "SIG", 50.0, 50.0, "front"),
        route_pad("b", "1", "SIG", 200.0, 100.0, "back"),
        route_pad("obstacle", "1", "OTHER", 100.0, 100.0, "front"),
    ];
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "own".into(),
        x1: 130.,
        y1: 140.,
        x2: 210.,
        y2: 140.,
        width: 2.,
        layer: "front_copper".into(),
        net_name: Some("SIG".into()),
    });
    let mut request = InteractiveRouteRequest {
        curve: None,
        x1: 50.,
        y1: 50.,
        x2: 50.,
        y2: 50.,
        requested_layer: Some("front_copper".into()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: true,
        continuation: None,
        start_via_id: None,
    };
    let base = resolve_interactive_route(&project, &pads, &request).unwrap();
    let snapshot = interactive_route_snapshot(&project, &pads, &base);
    let mut offloaded = 0;
    for x in (30..250).step_by(17) {
        for y in (30..200).step_by(19) {
            request.x2 = x as f64;
            request.y2 = y as f64;
            if let Some(local) = snapshot.preview(request.x2, request.y2) {
                offloaded += 1;
                let Ok(mut resolved) = resolve_interactive_route(&project, &pads, &request) else {
                    assert!(local.is_empty(), "wrong-layer pad must block locally");
                    continue;
                };
                let native =
                    interactive_route_segments(&project, &pads, &mut resolved).unwrap_or_default();
                assert_eq!(
                    serde_json::to_value(local).unwrap(),
                    serde_json::to_value(native).unwrap()
                );
            }
        }
    }
    assert!(offloaded > 30);
    assert!(
        snapshot.preview(200., 100.).unwrap().is_empty(),
        "opposite-layer target is rejected locally"
    );
    let path = snapshot.preview(170., 141.).unwrap();
    let last = path.last().unwrap();
    assert_eq!(
        (last.x2, last.y2),
        (170., 140.),
        "same-net track projection runs locally"
    );
}

#[tokio::test]
async fn browser_route_context_is_read_only_and_resolves_saved_continuations() {
    let state = via_command_test_state();
    let project = own_track_project();
    let id = project.id.clone();
    let before = serde_json::to_value(&project).unwrap();
    state.projects.write().await.insert(id.clone(), project);
    let request = InteractiveRouteRequest {
        curve: None,
        x1: 0.,
        y1: 0.,
        x2: 80.3,
        y2: 40.,
        requested_layer: Some("front_copper".into()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: Some(InteractiveRouteContinuation {
            trace_id: "t-run".into(),
            endpoint: "end".into(),
            via_id: None,
        }),
        start_via_id: None,
    };
    let response = interactive_route_context(
        Path(id.clone()),
        State(state.clone()),
        Json(request.clone()),
    )
    .await
    .into_response();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[axum::http::header::CACHE_CONTROL],
        "no-store"
    );
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let snapshot: route_preview_rs::Snapshot = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(snapshot.engine_build, route_preview_rs::ENGINE_BUILD);
    assert!(snapshot.preview(80.3, 40.).is_some());
    assert_eq!(
        serde_json::to_value(state.projects.read().await.get(&id).unwrap()).unwrap(),
        before
    );
    assert!(state.interactive_route_cache.lock().unwrap().is_empty());
    let mut invalid = request;
    invalid.continuation.as_mut().unwrap().trace_id = "missing".into();
    assert_eq!(
        interactive_route_context(Path(id), State(state), Json(invalid))
            .await
            .into_response()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[test]
fn browser_pad_snap_matches_native_across_layers_and_obstacles() {
    let mut compared = 0;
    for layer in ["front_copper", "back_copper", "in1_copper"] {
        for layout in ["clear", "wall", "coincident", "enclosed"] {
            let mut project = Project::new("pad-parity");
            project.board.layer_count = 4;
            let mut pads = vec![
                route_pad("source", "1", "SIG", 50., 50., "front"),
                route_pad("front", "1", "SIG", 150., 50., "front"),
                route_pad("back", "1", "SIG", 150., 60., "back"),
                route_pad("through", "1", "SIG", 150., 100., "front"),
                route_pad("foreign", "1", "OTHER", 150., 130., "front"),
            ];
            pads[0].plated = true;
            pads[3].plated = true;
            if layout == "coincident" {
                let mut foreign = route_pad("overlap", "1", "OTHER", 150., 100., "front");
                foreign.plated = true;
                pads.push(foreign);
            }
            let walls = match layout {
                "wall" => vec![(100., 25., 100., 115.)],
                "enclosed" => vec![
                    (135., 85., 165., 85.),
                    (165., 85., 165., 115.),
                    (165., 115., 135., 115.),
                    (135., 115., 135., 85.),
                ],
                _ => vec![],
            };
            for (i, (x1, y1, x2, y2)) in walls.into_iter().enumerate() {
                project.board.traces.push(BoardTrace {
                    bulge: 0.0,
                    id: format!("wall-{i}"),
                    x1,
                    y1,
                    x2,
                    y2,
                    width: 2.,
                    layer: layer.into(),
                    net_name: Some("OTHER".into()),
                });
            }
            // A pad wins over same-net copper even when the cursor is on it.
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: "own".into(),
                x1: 150.,
                y1: 100.,
                x2: 180.,
                y2: 100.,
                width: 2.,
                layer: layer.into(),
                net_name: Some("SIG".into()),
            });
            let mut request = InteractiveRouteRequest {
                curve: None,
                x1: 50.,
                y1: 50.,
                x2: 50.,
                y2: 50.,
                requested_layer: Some(layer.into()),
                width_override: None,
                source_anchor: None,
                start_is_anchor: true,
                continuation: None,
                start_via_id: None,
            };
            let base =
                resolve_interactive_route_with_target(&project, &pads, &request, false).unwrap();
            let snapshot = interactive_route_snapshot(&project, &pads, &base);
            for (x, y) in [
                (150., 50.),
                (150., 55.),
                (150., 60.),
                (150., 100.),
                (164., 100.),
                (164.0001, 101.),
                (150., 130.),
                (149.7, 99.9),
            ] {
                request.x2 = x;
                request.y2 = y;
                let Some(local) = snapshot.preview(x, y) else {
                    continue;
                };
                compared += 1;
                match resolve_interactive_route(&project, &pads, &request) {
                    Err(_) => assert!(local.is_empty(), "{layer} {layout} {x},{y}"),
                    Ok(mut resolved) => {
                        let native = interactive_route_segments(&project, &pads, &mut resolved)
                            .unwrap_or_default();
                        assert_eq!(
                            serde_json::to_value(local).unwrap(),
                            serde_json::to_value(native).unwrap(),
                            "{layer} {layout} {x},{y}"
                        );
                    }
                }
            }
            assert!(
                snapshot.preview(150., 100.).is_some(),
                "pad must take precedence over own copper"
            );
        }
    }
    assert!(compared >= 80);
}

#[test]
fn browser_context_source_resolution_ignores_unrelated_destination_layer() {
    let project = Project::new("context-source");
    let pads = vec![
        route_pad("source", "1", "SIG", 50., 50., "front"),
        route_pad("other", "1", "SIG", 100., 100., "back"),
    ];
    let request = InteractiveRouteRequest {
        curve: None,
        x1: 100.,
        y1: 100.,
        x2: 100.,
        y2: 100.,
        requested_layer: Some("front_copper".into()),
        width_override: None,
        source_anchor: Some(InteractiveRouteAnchorIntent {
            component_id: "source".into(),
            component_path: None,
            pin: "1".into(),
        }),
        start_is_anchor: false,
        continuation: None,
        start_via_id: None,
    };
    assert!(resolve_interactive_route(&project, &pads, &request).is_err());
    let base = resolve_interactive_route_with_target(&project, &pads, &request, false).unwrap();
    assert!(base.endpoint_pad_centres.is_empty());
    let snapshot = interactive_route_snapshot(&project, &pads, &base);
    assert!(snapshot.preview(100., 100.).unwrap().is_empty());
    assert!(snapshot.preview(120., 120.).is_some());
}

#[test]
fn browser_copper_context_filters_layers_and_nets_and_matches_native_endpoints() {
    let mut project = Project::new("copper-context");
    project.board.layer_count = 4;
    let mut source = route_pad("source", "1", "SIG", 50., 50., "front");
    source.plated = true;
    let pads = vec![source];
    for (id, net, layer, x) in [
        ("front", "SIG", "front_copper", 150.),
        ("back", "SIG", "back_copper", 180.),
        ("inner", "SIG", "in1_copper", 210.),
        ("foreign", "OTHER", "front_copper", 240.),
    ] {
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: id.into(),
            x1: x,
            y1: 80.,
            x2: x,
            y2: 140.,
            width: 2.,
            layer: layer.into(),
            net_name: Some(net.into()),
        });
    }
    for (id, net, x) in [("own-via", "SIG", 100.), ("foreign-via", "OTHER", 250.)] {
        project.board.vias.push(BoardVia {
            id: id.into(),
            x,
            y: 170.,
            diameter: 6.,
            drill: 3.,
            net_name: Some(net.into()),
            stack: None,
        });
    }
    for (layer, trace_id) in [
        ("front_copper", "front"),
        ("back_copper", "back"),
        ("in1_copper", "inner"),
    ] {
        let mut request = InteractiveRouteRequest {
            curve: None,
            x1: 50.,
            y1: 50.,
            x2: 50.,
            y2: 50.,
            requested_layer: Some(layer.into()),
            width_override: None,
            source_anchor: None,
            start_is_anchor: true,
            continuation: None,
            start_via_id: None,
        };
        let base = resolve_interactive_route_with_target(&project, &pads, &request, false).unwrap();
        let snapshot = interactive_route_snapshot(&project, &pads, &base);
        assert_eq!(
            snapshot
                .copper
                .traces
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec![trace_id]
        );
        assert_eq!(snapshot.copper.vias.len(), 1);
        for (x, y) in [
            (103., 170.),
            (153., 80.),
            (153., 100.3),
            (183., 100.3),
            (213., 100.3),
            (243., 100.3),
        ] {
            request.x2 = x;
            request.y2 = y;
            let local = snapshot
                .preview(x, y)
                .expect("copper targets no longer defer to the API");
            let mut resolved = resolve_interactive_route(&project, &pads, &request).unwrap();
            let native =
                interactive_route_segments(&project, &pads, &mut resolved).unwrap_or_default();
            assert_eq!(
                serde_json::to_value(local).unwrap(),
                serde_json::to_value(native).unwrap(),
                "{layer} {x},{y}"
            );
        }
    }
}

#[tokio::test]
async fn drag_context_is_read_only_and_final_preview_rejects_stale_selected_copper() {
    let state = via_command_test_state();
    let project = own_track_project();
    let id = project.id.clone();
    let selected = project
        .board
        .traces
        .iter()
        .find(|t| t.id == "t-run")
        .unwrap()
        .clone();
    let request = DragRouteRequest {
        traces: vec![selected],
        picked_id: "t-run".into(),
        grab_x: 25.,
        grab_y: 0.7,
        cursor_x: 25.,
        cursor_y: 20.7,
        drag_endpoint: None,
    };
    let before = serde_json::to_value(&project).unwrap();
    state.projects.write().await.insert(id.clone(), project);
    let response = drag_route_context(
        Path(id.clone()),
        State(state.clone()),
        Json(request.clone()),
    )
    .await
    .into_response();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[axum::http::header::CACHE_CONTROL],
        "no-store"
    );
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let snapshot: route_preview_rs::drag::Snapshot = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(snapshot.engine_build, route_preview_rs::ENGINE_BUILD);
    let local = snapshot
        .preview(request.cursor_x, request.cursor_y)
        .unwrap();
    let native = preview_drag_route(
        Path(id.clone()),
        State(state.clone()),
        Json(request.clone()),
    )
    .await
    .into_response();
    assert_eq!(native.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(native.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(serde_json::to_value(local.traces).unwrap(), body["traces"]);
    assert_eq!(
        serde_json::to_value(local.removed_trace_ids).unwrap(),
        body["removed_trace_ids"]
    );
    assert_eq!(
        serde_json::to_value(state.projects.read().await.get(&id).unwrap()).unwrap(),
        before
    );
    state
        .projects
        .write()
        .await
        .get_mut(&id)
        .unwrap()
        .board
        .traces
        .iter_mut()
        .find(|t| t.id == "t-run")
        .unwrap()
        .x2 += 1.;
    let changed = serde_json::to_value(state.projects.read().await.get(&id).unwrap()).unwrap();
    assert_eq!(
        preview_drag_route(
            Path(id.clone()),
            State(state.clone()),
            Json(request.clone())
        )
        .await
        .into_response()
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        drag_route_context(Path(id.clone()), State(state.clone()), Json(request))
            .await
            .into_response()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        serde_json::to_value(state.projects.read().await.get(&id).unwrap()).unwrap(),
        changed
    );
}

#[tokio::test]
async fn drag_endpoint_merges_collinear_neighbor_and_skips_pad_interior_sliver() {
    let state = via_command_test_state();
    let fp = |w: f64, h: f64| -> ComponentFootprint {
        ComponentFootprint {
            footprint_ref: Some("Test:Custom".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 10,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 10},
                    "pads": [{"pin": "2", "x": 5, "y": 5, "width": w, "height": h, "plated_through": false, "hole_diameter": 0.0}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        }
    };
    {
        let mut fps = state.footprints.write().await;
        fps.insert("Test:R12".into(), fp(9.5, 8.0));
        fps.insert("Test:Pad".into(), fp(3.0, 3.0));
    }
    let mut project = Project::new("btn1-endpoint-collinear-sliver");
    project.design_rules.min_clearance = 1.5;
    for (id, fp_ref, x, y) in [
        ("R12", "Test:R12", 268.0, 95.25),
        ("SW3", "Test:Pad", 249.0, 76.25),
        ("U1_29", "Test:Pad", 288.3640549782069, 192.50000000000003),
    ] {
        project.schematic.components.push(
            serde_json::from_value(serde_json::json!({
                "id": id, "refdes": id, "value": "p", "footprint_ref": fp_ref
            }))
            .unwrap(),
        );
        project.board.parts.push(BoardPart {
            id: id.into(),
            component_id: id.into(),
            component_path: None,
            source_key: None,
            refdes: id.into(),
            footprint_ref: fp_ref.into(),
            x: x - 5.0,
            y: y - 5.0,
            rotation: 0.,
            flipped: false,
            layer: "front".into(),
            lock: None,
        });
    }
    project.schematic.nets.push(Net {
        name: "BTN1".into(),
        pins: vec!["R12:2".into(), "SW3:2".into(), "U1_29:2".into()],
    });
    let trace = |id: &str, x1: f64, y1: f64, x2: f64, y2: f64| BoardTrace {
        bulge: 0.0,
        id: id.into(),
        layer: "front_copper".into(),
        width: 1.6,
        net_name: Some("BTN1".into()),
        x1,
        y1,
        x2,
        y2,
    };
    let selected = trace(
        "drag-trace-16",
        271.7214670255604,
        98.8030626881731,
        271.7214670255604,
        119.37274027866567,
    );
    project.board.traces = vec![
        trace("ar-BTN1-145", 268.0, 95.25, 249.0, 76.25),
        trace(
            "drag-trace-15",
            274.6295920194017,
            122.28086527250696,
            274.6295920194017,
            178.7655370411948,
        ),
        trace(
            "drag-trace-19",
            288.3640549782069,
            192.50000000000003,
            274.6295920194017,
            178.7655370411948,
        ),
        trace(
            "drag-trace-20",
            274.6295920194017,
            122.28086527250696,
            271.7214670255604,
            119.37274027866567,
        ),
        selected.clone(),
        trace(
            "drag-trace-18",
            268.1684043373873,
            95.25,
            271.7214670255604,
            98.8030626881731,
        ),
    ];
    let project_id = project.id.clone();
    state.projects.write().await.insert(project_id.clone(), project);

    let response = preview_drag_route(
        Path(project_id),
        State(state),
        Json(DragRouteRequest {
            drag_endpoint: Some("start".into()),
            traces: vec![selected],
            picked_id: "drag-trace-16".into(),
            grab_x: 271.7214670255604,
            grab_y: 98.8030626881731,
            cursor_x: 268.0,
            cursor_y: 95.25,
        }),
    )
    .await
    .into_response();
    let status = response.status();
    let body: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["preview"]["safe_to_apply"], true, "{body}");
    assert_eq!(body["preview"]["regression_issue_count"], 0, "{body}");

    let removed: Vec<&str> = body["removed_trace_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(removed.contains(&"drag-trace-16"), "{body}");
    assert!(removed.contains(&"drag-trace-18"), "{body}");
    assert!(removed.contains(&"drag-trace-20"), "{body}");

    let added = body["traces"].as_array().unwrap();
    assert_eq!(added.len(), 2, "expected merged diagonal + vertical only: {body}");
    for seg in added {
        let len = (seg["x2"].as_f64().unwrap() - seg["x1"].as_f64().unwrap())
            .hypot(seg["y2"].as_f64().unwrap() - seg["y1"].as_f64().unwrap());
        assert!(len >= 1.0, "unexpected short sliver generated: {seg}");
    }
    let endpoints: Vec<((f64, f64), (f64, f64))> = added
        .iter()
        .map(|s| {
            (
                (s["x1"].as_f64().unwrap(), s["y1"].as_f64().unwrap()),
                (s["x2"].as_f64().unwrap(), s["y2"].as_f64().unwrap()),
            )
        })
        .collect();
    let has_merged_diag = endpoints.iter().any(|&(a, b)| {
        ((a.0 - 274.6295920194017).hypot(a.1 - 122.28086527250696) < 1e-4
            && (b.0 - 268.0).hypot(b.1 - 115.65127325310527) < 1e-4)
            || ((b.0 - 274.6295920194017).hypot(b.1 - 122.28086527250696) < 1e-4
                && (a.0 - 268.0).hypot(a.1 - 115.65127325310527) < 1e-4)
    });
    let has_vertical = endpoints.iter().any(|&(a, b)| {
        ((a.0 - 268.0).hypot(a.1 - 115.65127325310527) < 1e-4
            && (b.0 - 268.0).hypot(b.1 - 95.25) < 1e-4)
            || ((b.0 - 268.0).hypot(b.1 - 115.65127325310527) < 1e-4
                && (a.0 - 268.0).hypot(a.1 - 95.25) < 1e-4)
    });
    assert!(has_merged_diag, "missing merged diagonal: {body}");
    assert!(has_vertical, "missing vertical leg to R12.2: {body}");
}

#[tokio::test]
async fn interactive_via_and_place_via_reject_0603_inter_pad_clearance_violation() {
    let state = via_command_test_state();
    // Mirror an 0603 SMD resistor (pads at dx = +/-8.0, size 7.5 x 9.0 -> 0.85 mm gap).
    // Placing a 0.6 mm diameter via at the midpoint leaves only 0.125 mm copper-to-pad clearance
    // (failing both min_clearance = 0.127 mm on same-net and min_via_pad_clearance = 0.20 mm).
    state.footprints.write().await.insert(
        "Test:R0603".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:R0603".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 24,
                    "height": 12,
                    "body": {"x": 0, "y": 0, "width": 16, "height": 8},
                    "pads": [
                        {"pin": "1", "x": 0.25, "y": 1.5, "width": 7.5, "height": 9.0, "plated_through": false},
                        {"pin": "2", "x": 16.25, "y": 1.5, "width": 7.5, "height": 9.0, "plated_through": false}
                    ]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    let mut project = Project::new("r8-via-gap");
    project.schematic.components.push(
        serde_json::from_value(serde_json::json!({
            "id": "r8", "refdes": "R8", "value": "10k", "footprint_ref": "Test:R0603"
        }))
        .unwrap(),
    );
    project.schematic.nets.push(Net {
        name: "NET_A".into(),
        pins: vec!["r8:1".into()],
    });
    project.schematic.nets.push(Net {
        name: "NET_B".into(),
        pins: vec!["r8:2".into()],
    });
    project.board.parts.push(BoardPart {
        id: "p-r8".into(),
        component_id: "r8".into(),
        component_path: None,
        source_key: None,
        refdes: "R8".into(),
        footprint_ref: "Test:R0603".into(),
        x: 88.0,
        y: 94.0,
        rotation: 0.0,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    // Trace from pad 1 (92, 100) into the center gap at (100, 100).
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "lead-r8".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("NET_A".into()),
        x1: 92.0,
        y1: 100.0,
        x2: 100.0,
        y2: 100.0,
    });

    let pads = resolve_board_pads(&project, &*state.footprints.read().await);
    let snapshot_req = InteractiveRouteRequest {
        curve: None,
        x1: 92.0,
        y1: 100.0,
        x2: 92.0,
        y2: 100.0,
        requested_layer: Some("front_copper".into()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: None,
        start_via_id: None,
    };
    let resolved = resolve_interactive_route_with_target(&project, &pads, &snapshot_req, false)
        .expect("should resolve snapshot from R8.1");
    let snapshot = interactive_route_snapshot(&project, &pads, &resolved);
    let snap_violation = snapshot
        .check_via(100.0, 100.0)
        .expect("WASM snapshot should flag via in R8 pad gap");
    assert_eq!(
        snap_violation.kind,
        route_preview_rs::via_clearance::ViaViolationKind::PadClearance
    );

    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    // Interactive route via commit at (100, 100) must fail with HTTP 422.
    let via_resp = commit_interactive_route_via(
        Path("r8-via-gap".into()),
        State(state.clone()),
        Json(InteractiveRouteViaRequest {
            continuation: InteractiveRouteContinuation {
                trace_id: "lead-r8".into(),
                endpoint: "end".into(),
                via_id: None,
            },
            requested_layer: "back_copper".into(),
        }),
    )
    .await
    .into_response();
    assert_eq!(via_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Direct place_board_via at (100, 100) must also fail with HTTP 422.
    let direct_resp = place_board_via(
        Path("r8-via-gap".into()),
        State(state.clone()),
        Json(PlaceBoardViaRequest { x: 100.0, y: 100.0 }),
    )
    .await
    .into_response();
    assert_eq!(direct_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn interactive_via_and_place_via_reject_same_net_via_hole_clearance_violation() {
    let state = via_command_test_state();
    state.footprints.write().await.insert(
        "Test:GndPad".into(),
        ComponentFootprint {
            footprint_ref: Some("Test:GndPad".into()),
            footprint_model: Some(
                serde_json::from_value(serde_json::json!({
                    "width": 10,
                    "height": 10,
                    "body": {"x": 0, "y": 0, "width": 10, "height": 10},
                    "pads": [{"pin": "1", "x": 2, "y": 2, "width": 6, "height": 6, "plated_through": false}]
                }))
                .unwrap(),
            ),
            ..Default::default()
        },
    );
    let mut project = Project::new("via-hole-clr");
    project.schematic.components.push(
        serde_json::from_value(serde_json::json!({
            "id": "j-gnd", "refdes": "J1", "value": "GND", "footprint_ref": "Test:GndPad"
        }))
        .unwrap(),
    );
    project.schematic.nets.push(Net {
        name: "GND".into(),
        pins: vec!["j-gnd:1".into()],
    });
    project.board.parts.push(BoardPart {
        id: "p-gnd".into(),
        component_id: "j-gnd".into(),
        component_path: None,
        source_key: None,
        refdes: "J1".into(),
        footprint_ref: "Test:GndPad".into(),
        x: 65.0,
        y: 45.0,
        rotation: 0.0,
        flipped: false,
        layer: "front".into(),
        lock: None,
    });
    project.design_rules.min_via_clearance = 1.0;
    project.design_rules.min_via_hole_clearance = 6.0;
    project.design_rules.default_via_diameter = 5.0;
    project.design_rules.default_via_drill = 4.0;
    project.design_rules.min_via_diameter = 5.0;
    project.design_rules.min_via_drill = 3.0;
    project.board.vias.push(BoardVia {
        id: "existing-via".into(),
        x: 50.0,
        y: 50.0,
        diameter: 5.0,
        drill: 4.0,
        net_name: Some("GND".into()),
        stack: None,
    });
    // Trace ends at (58, 50): copper-to-copper gap = 8 - 5 = 3.0 (>= 1.0 OK!),
    // but drill-to-drill gap = 8 - 4 = 4.0 (< 6.0 min_via_hole_clearance FAIL!).
    project.board.traces.push(BoardTrace {
        bulge: 0.0,
        id: "lead-gnd".into(),
        layer: "front_copper".into(),
        width: 2.0,
        net_name: Some("GND".into()),
        x1: 70.0,
        y1: 50.0,
        x2: 58.0,
        y2: 50.0,
    });

    let pads = resolve_board_pads(&project, &*state.footprints.read().await);
    let snapshot_req = InteractiveRouteRequest {
        curve: None,
        x1: 70.0,
        y1: 50.0,
        x2: 70.0,
        y2: 50.0,
        requested_layer: Some("front_copper".into()),
        width_override: None,
        source_anchor: None,
        start_is_anchor: false,
        continuation: None,
        start_via_id: None,
    };
    let resolved = resolve_interactive_route_with_target(&project, &pads, &snapshot_req, false)
        .expect("should resolve GND snapshot");
    let snapshot = interactive_route_snapshot(&project, &pads, &resolved);
    let snap_violation = snapshot
        .check_via(58.0, 50.0)
        .expect("WASM snapshot should flag same-net via hole spacing violation");
    assert_eq!(
        snap_violation.kind,
        route_preview_rs::via_clearance::ViaViolationKind::ViaHoleClearance
    );

    state
        .projects
        .write()
        .await
        .insert(project.id.clone(), project);

    let via_resp = commit_interactive_route_via(
        Path("via-hole-clr".into()),
        State(state.clone()),
        Json(InteractiveRouteViaRequest {
            continuation: InteractiveRouteContinuation {
                trace_id: "lead-gnd".into(),
                endpoint: "end".into(),
                via_id: None,
            },
            requested_layer: "back_copper".into(),
        }),
    )
    .await
    .into_response();
    assert_eq!(via_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let direct_resp = place_board_via(
        Path("via-hole-clr".into()),
        State(state.clone()),
        Json(PlaceBoardViaRequest { x: 58.0, y: 50.0 }),
    )
    .await
    .into_response();
    assert_eq!(direct_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn hdi_route_via_reaches_only_the_selected_build_up_pair() {
    let mut p = Project::default();
    p.board.layer_count = 10;
    p.design_rules = core_rs::DesignRulesConfig::jlcpcb_hdi(2);
    let base = BoardVia {
        id: "v".into(),
        net_name: Some("CLK".into()),
        x: 20.,
        y: 30.,
        diameter: 6.,
        drill: 3.,
        stack: None,
    };
    let laser = crate::auto_router::hdi_transfer(&p, base, "in1_copper", "front_copper").unwrap();
    assert_eq!((laser.diameter, laser.drill), (2.5, 1.));
    p.board.vias.push(laser);
    for (layer, allowed) in [("front_copper", true), ("in1_copper", true), ("in2_copper", false), ("back_copper", false)] {
        let mut req = InteractiveRouteRequest {
            curve: None,
            x1: 20., y1: 30., x2: 60., y2: 30.,
            requested_layer: Some(layer.into()),
            width_override: None,
            source_anchor: None,
            start_is_anchor: false,
            continuation: None,
            start_via_id: Some("v".into()),
        };
        assert_eq!(resolve_route_continuation(&p, &mut req, &mut Vec::new()).is_ok(), allowed);
    }
}

#[test]
fn manual_curves_match_snapshot_and_preserve_pad_centres() {
    let project = Project::default();
    let pads = vec![
        route_pad("r1", "1", "SIG", 100.0, 100.0, "front"),
        route_pad("r2", "1", "SIG", 200.0, 140.0, "front"),
    ];
    for curve in [
        serde_json::json!({"kind":"arc","sweep_deg":-90.0}),
        serde_json::json!({"kind":"bezier","handles":[[0.3,0.4],[0.7,-0.4]]}),
        serde_json::json!({"kind":"rounded","radius_mm":0.5}),
    ] {
        let request: InteractiveRouteRequest = serde_json::from_value(serde_json::json!({
            "curve":curve, "x1":100.1, "y1":100.0, "x2":199.9, "y2":140.0,
            "requested_layer":"front_copper"
        })).unwrap();
        let mut resolved = resolve_interactive_route(&project, &pads, &request).unwrap();
        let context = resolve_interactive_route_with_target(&project, &pads, &request, false).unwrap();
        let snapshot = interactive_route_snapshot(&project, &pads, &context);
        let preview = snapshot.preview(request.x2, request.y2).unwrap();
        let result = interactive_route_segments(&project, &pads, &mut resolved).unwrap();
        assert_eq!(serde_json::to_value(preview).unwrap(), serde_json::to_value(&result).unwrap());
        assert!(result.iter().any(|s| s.bulge != 0.));
        assert_eq!((result[0].x1, result[0].y1), (100., 100.));
        let end = result.last().unwrap();
        assert_eq!((end.x2, end.y2), (200., 140.));
    }
}
