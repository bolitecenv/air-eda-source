use super::*;


fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-10,
        "actual {actual}, expected {expected}"
    );
}

#[test]
fn review_branched_loads_obey_independent_kcl_and_power_values() {
    // 10 mΩ common trunk, then 20 mΩ at 1 A and 30 mΩ at 2 A.
    // Nodes 4/5 are a separate floating copper island.
    let edges = [
        Edge {
            a: 0,
            b: 1,
            g: 100.0,
        },
        Edge {
            a: 1,
            b: 2,
            g: 50.0,
        },
        Edge {
            a: 1,
            b: 3,
            g: 1.0 / 0.03,
        },
        Edge {
            a: 4,
            b: 5,
            g: 100.0,
        },
    ];
    let (v, _, _) = solve(6, &edges, 0, &[(2, 1.0), (3, 2.0)]).unwrap();
    near(v[0], 0.0);
    near(v[1], -0.03);
    near(5.0 + v[2], 4.95);
    near(5.0 + v[3], 4.91);
    let currents: Vec<_> = edges.iter().map(|e| e.g * (v[e.a] - v[e.b])).collect();
    near(currents[0], 3.0);
    near(currents[1], 1.0);
    near(currents[2], 2.0);
    near(currents[3], 0.0);
    let losses: f64 = edges.iter().zip(currents).map(|(e, i)| i * i / e.g).sum();
    near(losses, 0.23);
    near(15.0 - (4.95 + 2.0 * 4.91), losses);
}

#[test]
fn review_parallel_copper_paths_divide_current_inversely_to_resistance() {
    // Two paths: 10+10 mΩ and 20+20 mΩ, both from node 0 to load 3.
    let edges = [
        Edge {
            a: 0,
            b: 1,
            g: 100.0,
        },
        Edge {
            a: 1,
            b: 3,
            g: 100.0,
        },
        Edge {
            a: 0,
            b: 2,
            g: 50.0,
        },
        Edge {
            a: 2,
            b: 3,
            g: 50.0,
        },
    ];
    let (v, _, _) = solve(4, &edges, 0, &[(3, 3.0)]).unwrap();
    near(v[3], -0.04);
    near(100.0 * (v[0] - v[1]), 2.0);
    near(50.0 * (v[0] - v[2]), 1.0);
    let (scaled, _, _) = solve(4, &edges, 0, &[(3, 7.5)]).unwrap();
    for (a, b) in scaled.iter().zip(&v) {
        near(*a, 2.5 * b);
    }
}

#[test]
fn review_disconnected_load_has_no_voltage_result() {
    let edges = [
        Edge {
            a: 0,
            b: 1,
            g: 100.0,
        },
        Edge {
            a: 2,
            b: 3,
            g: 100.0,
        },
    ];
    assert!(solve(4, &edges, 0, &[(3, 1.0)]).is_err());
}

fn rectangle(x0: i64, y0: i64, x1: i64, y1: i64) -> Shape {
    vec![vec![
        IntPoint::new(x0, y0),
        IntPoint::new(x1, y0),
        IntPoint::new(x1, y1),
        IntPoint::new(x0, y1),
    ]]
}
fn cell(gx: i64, shape: Shape) -> Cell {
    Cell {
        shape,
        layer: 0,
        gx,
        gy: 0,
        x: 0.0,
        y: 0.0,
    }
}

#[test]
fn review_sub_cell_slit_does_not_create_a_conducting_face() {
    // The 0.0002 mm slit is far narrower than the 1 mm grid.
    let a = cell(0, rectangle(0, 0, 9999, 10000));
    let b = cell(1, rectangle(10001, 0, 20000, 10000));
    near(face_width(&a, &b, 0, 10000), 0.0);
    let intact_a = cell(0, rectangle(0, 0, 10000, 10000));
    let intact_b = cell(1, rectangle(10000, 0, 20000, 10000));
    near(face_width(&intact_a, &intact_b, 0, 10000), 1.0);
}

#[test]
fn review_adjacent_copper_with_nonoverlapping_faces_is_disconnected() {
    let a = cell(0, rectangle(0, 0, 10000, 4000));
    let b = cell(1, rectangle(10000, 6000, 20000, 10000));
    near(face_width(&a, &b, 0, 10000), 0.0);
}

#[test]
fn review_hole_is_excluded_from_copper_face_intervals() {
    let mut shape = rectangle(0, 0, 10000, 10000);
    let mut hole = rectangle(4000, 4000, 6000, 6000).remove(0);
    hole.reverse();
    shape.push(hole);
    assert_eq!(
        intervals(&shape, 0, 5000.0),
        vec![(0.0, 4000.0), (6000.0, 10000.0)]
    );
}

#[test]
fn review_plane_slit_inside_a_mesh_cell_does_not_short_disjoint_regions() {
    let (mut p, library, case) = super::tests::fixture();
    let mut right = p.board.zones[0].clone();
    p.board.zones[0].outline = vec![[0., 0.], [60.299, 0.], [60.299, 100.], [0., 100.]];
    right.id = "right".into();
    right.outline = vec![[60.301, 0.], [120., 0.], [120., 100.], [60.301, 100.]];
    p.board.zones.push(right);
    // Both disjoint shapes occupy the same cell; a center-point mesh would
    // easily bridge this 0.2 micrometre slit inside a 0.5 mm cell.
    let result = analyze(&p, &library, &case);
    assert!(
        result["result"].is_null(),
        "must not invent conduction across a slit"
    );
    assert!(
        result["reason"].as_str().unwrap().contains("disconnected"),
        "{result}"
    );
}

#[test]
fn review_floating_copper_is_not_colored_as_source_voltage() {
    let (mut p, library, case) = super::tests::fixture();
    let mut island = p.board.zones[0].clone();
    island.id = "floating".into();
    island.outline = vec![[150., 0.], [160., 0.], [160., 10.], [150., 10.]];
    p.board.zones.push(island);
    let result = analyze(&p, &library, &case);
    let cells = result["result"]["cells"]
        .as_array()
        .expect("main rail remains solvable");
    let island_cells: Vec<_> = cells
        .iter()
        .filter(|c| c["x"].as_f64().unwrap() > 140.)
        .collect();
    assert!(!island_cells.is_empty());
    for c in island_cells {
        assert!(c["voltage_v"].is_null());
        assert!(c["drop_mv"].is_null());
        assert!(c["current_density_a_mm2"].is_null());
    }
}

#[test]
fn review_entered_temperature_scales_resistance_without_changing_current() {
    let (p, library, mut case) = super::tests::fixture();
    let cold = analyze(&p, &library, &case);
    case.temperature_c = Some(120.0);
    let hot = analyze(&p, &library, &case);
    let cold_drop = cold["result"]["loads"][0]["drop_mv"].as_f64().unwrap();
    let hot_drop = hot["result"]["loads"][0]["drop_mv"].as_f64().unwrap();
    near(hot_drop / cold_drop, 1.393);
    assert!((hot["result"]["source"]["current_a"].as_f64().unwrap() - 5.0).abs() < 1e-8);
}

#[test]
fn review_physical_short_blocks_net_isolated_dc_estimate() {
    let (mut p, library, case) = super::tests::fixture();
    p.board.traces = vec![
        core_rs::BoardTrace {
            bulge: 0.0,
            id: "supply".into(),
            net_name: Some("VCC".into()),
            layer: "front_copper".into(),
            width: 2.0,
            x1: 50.,
            y1: 50.,
            x2: 70.,
            y2: 50.,
        },
        core_rs::BoardTrace {
            bulge: 0.0,
            id: "foreign".into(),
            net_name: Some("OTHER".into()),
            layer: "front_copper".into(),
            width: 2.0,
            x1: 60.,
            y1: 40.,
            x2: 60.,
            y2: 60.,
        },
    ];
    let result = analyze(&p, &library, &case);
    assert!(result["result"].is_null());
    assert!(
        result["reason"]
            .as_str()
            .unwrap()
            .contains("physical shorts"),
        "{result}"
    );
}

#[test]
fn review_impossible_current_load_keeps_negative_voltage_and_reports_it() {
    let (p, library, mut case) = super::tests::fixture();
    case.source.as_mut().unwrap().voltage_v = 0.001;
    case.loads[0].min_voltage_v = None;
    let result = analyze(&p, &library, &case);
    assert!(result["result"]["loads"][0]["voltage_v"].as_f64().unwrap() < 0.0);
    assert_eq!(result["result"]["loads"][0]["nonpositive_voltage"], true);
    assert!(result["result"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("cannot be maintained")));
}

#[test]
fn review_fingerprint_tracks_resolved_alias_geometry_and_ignores_unused_library() {
    let (mut p, mut library, _) = super::tests::fixture();
    p.library.footprints.clear();
    let used = library.remove("Test:R").unwrap();
    library.insert("legacy-part-key".into(), used.clone());
    let before = design_fingerprint(&p, &library);
    let mut unused = used;
    unused.footprint_ref = Some("Unused:Package".into());
    library.insert("unrelated".into(), unused);
    assert_eq!(before, design_fingerprint(&p, &library));
    library
        .get_mut("legacy-part-key")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads[0]
        .width += 0.5;
    assert_ne!(before, design_fingerprint(&p, &library));
}

#[test]
fn review_two_physical_loads_share_a_plane_and_preserve_each_boundary_current() {
    let (mut p, mut library, mut case) = super::tests::fixture();
    let mut sink_shape = library["Test:R"].clone();
    sink_shape.footprint_ref = Some("Test:Load".into());
    let geometry = sink_shape.footprint_model.as_mut().unwrap();
    geometry.height = 40.;
    geometry.body.height = 40.;
    geometry.pads[0].height = 40.;
    library.insert("Test:Load".into(), sink_shape);
    p.board.parts[1].footprint_ref = "Test:Load".into();
    let mut third = p.board.parts[1].clone();
    third.id = "r3".into();
    third.component_id = "r3".into();
    third.refdes = "R3".into();
    third.y = 60.;
    p.board.parts.push(third);
    let module = p
        .schematic
        .modules
        .get_mut(core_rs::IMPLICIT_TOP_MODULE_ID)
        .unwrap();
    module.components[1].footprint_ref = Some("Test:Load".into());
    let mut component = module.components[1].clone();
    component.id = "r3".into();
    component.refdes = "R3".into();
    module.components.push(component);
    module.nets[0]
        .endpoints
        .push(core_rs::NetEndpoint::ComponentPin {
            component_id: "r3".into(),
            pin: "1".into(),
        });
    p.schematic.synchronize_legacy_view_from_top();
    let pads = pad_list(&p, &library);
    case.loads[0].pad_key = pads[1]["key"].as_str().unwrap().into();
    case.loads[0].current_a = 2.;
    case.loads.push(core_rs::DcLoad {
        id: "load-2".into(),
        pad_key: pads[2]["key"].as_str().unwrap().into(),
        current_a: 3.,
        min_voltage_v: None,
    });
    let result = analyze(&p, &library, &case);
    assert_eq!(result["status"], "estimated", "{result}");
    let values = &result["result"];
    assert_eq!(values["loads"].as_array().unwrap().len(), 2);
    assert!((values["source"]["current_a"].as_f64().unwrap() - 5.).abs() < 1e-8);
    assert_eq!(values["loads"][0]["current_a"], 2.);
    assert_eq!(values["loads"][1]["current_a"], 3.);
    for load in values["loads"].as_array().unwrap() {
        assert!(load["drop_mv"].as_f64().unwrap() > 0.);
        assert!(load["voltage_v"].as_f64().unwrap() > 4.9);
    }
    assert!(values["power_balance_error_w"].as_f64().unwrap() < 1e-8);
}

#[test]
fn review_imported_nonpositive_conductor_dimensions_do_not_become_copper() {
    let (mut p, mut library, case) = super::tests::fixture();
    p.board.traces.push(core_rs::BoardTrace {
        bulge: 0.0,
        id: "invalid".into(),
        net_name: Some("VCC".into()),
        layer: "front_copper".into(),
        width: -2.0,
        x1: 20.,
        y1: 50.,
        x2: 100.,
        y2: 50.,
    });
    let negative_trace = analyze(&p, &library, &case);
    assert!(negative_trace["result"].is_null());
    assert!(negative_trace["reason"]
        .as_str()
        .unwrap()
        .contains("board geometry"));
    p.board.traces.clear();
    library
        .get_mut("Test:R")
        .unwrap()
        .footprint_model
        .as_mut()
        .unwrap()
        .pads[0]
        .width = 0.;
    let zero_pad = analyze(&p, &library, &case);
    assert!(zero_pad["result"].is_null());
    assert!(zero_pad["reason"]
        .as_str()
        .unwrap()
        .contains("pad geometry"));
}

async fn http(state: &AppState, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    let response = crate::build_router()
        .with_state(state.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn review_http_dc_save_conflict_durability_undo_and_readonly_analysis() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("air-eda-dc-review-{}-{unique}", std::process::id()));
    let paths = crate::LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    let db_path = root.join("projects.db");
    let state = AppState::new(
        paths,
        String::new(),
        std::sync::Arc::new(crate::db::ProjectDb::open(&db_path).unwrap()),
    );
    let (mut p, _, case) = super::tests::fixture();
    p.board.dc_analysis_cases.clear();
    state.project_db.upsert(&p).unwrap();
    state.projects.write().await.insert(p.id.clone(), p);
    let path = "/api/v1/projects/portable-test/board/dc-analysis";
    let (status, before) = http(&state, "GET", path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["cases"], json!([]));
    assert_eq!(before["pads"].as_array().unwrap().len(), 2);
    let (status, saved) = http(
        &state,
        "PUT",
        path,
        json!({"expected_revision":before["revision"], "cases":[case]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_ne!(saved["revision"], before["revision"]);
    let (status, _) = http(
        &state,
        "PUT",
        path,
        json!({"expected_revision":before["revision"], "cases":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let disk = crate::db::ProjectDb::open(&db_path).unwrap();
    assert_eq!(
        disk.get("portable-test")
            .unwrap()
            .unwrap()
            .board
            .dc_analysis_cases,
        vec![case.clone()]
    );
    let (status, _) = http(
        &state,
        "POST",
        "/api/v1/projects/portable-test/undo",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(state.projects.read().await["portable-test"]
        .board
        .dc_analysis_cases
        .is_empty());
    let (status, _) = http(
        &state,
        "POST",
        "/api/v1/projects/portable-test/redo",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let snapshot =
        crate::project_archive::project_files(&state.projects.read().await["portable-test"])
            .unwrap();
    let (status, result) = http(&state, "POST", &format!("{path}/rail/analyze"), Value::Null).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    assert_eq!(result["status"], "queued", "{result}");
    assert_eq!(result["execution"], "local");
    let (_, result) = http(
        &state,
        "GET",
        &format!(
            "/api/v1/projects/portable-test/analysis/jobs/{}",
            result["id"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert!(
        result["result"].is_null(),
        "API must never solve a PC job inline"
    );
    assert_eq!(result["extension"], "dc-current-voltage");
    assert_eq!(result["fingerprint"].as_str().unwrap().len(), 64);
    let (_, current) = http(&state, "GET", path, Value::Null).await;
    assert_eq!(
        result["fingerprint"], current["fingerprint"],
        "UI freshness check uses the same geometry fingerprint"
    );
    assert_eq!(result["revision"], saved["revision"]);
    assert_eq!(
        crate::project_archive::project_files(&state.projects.read().await["portable-test"])
            .unwrap(),
        snapshot
    );
    assert_eq!(
        crate::project_archive::project_files(&disk.get("portable-test").unwrap().unwrap())
            .unwrap(),
        snapshot
    );
    drop(disk);
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}
