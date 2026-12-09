use super::*;
use board_engine_rs::board::step::{Loop2, Placement, StepWriter};

/// A 2 x 1 x 2 mm block (long along X) standing on its origin.
fn block(z0: f64) -> Vec<u8> {
    let mut w = StepWriter::new();
    let solid = w.prism(
        "block",
        &Loop2::rect([-1.0, -0.5], [1.0, 0.5]),
        &[],
        z0,
        z0 + 2.0,
    );
    let p = w.solid_product("block", "block", &[solid]);
    let identity = Placement {
        origin: [0.0; 3],
        z: [0.0, 0.0, 1.0],
        x: [1.0, 0.0, 0.0],
    };
    w.assembly("asm", "asm", &[(p, identity, "block".into())]);
    w.finish("block.step", "test").into_bytes()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

const SOT: [(&str, f64, f64); 3] = [("1", -0.95, -1.1), ("2", 0.95, -1.1), ("3", 0.0, 1.1)];

/// An import's per-instance definition: SOT-23 pads, mirrored for the back.
fn import(r: &str, mirror: bool) -> Value {
    let pads: Vec<Value> = SOT
        .iter()
        .map(|(pin, x, y)| {
            let y = if mirror { -y } else { *y };
            json!({"pin": pin, "x": 50.0 + x * 10.0 - 3.0, "y": 50.0 - y * 10.0 - 3.5, "width": 6.0, "height": 7.0})
        })
        .collect();
    json!({"ref": r, "units": "canvas", "width": 100.0, "height": 100.0, "origin": [50.0, 50.0],
           "body": {"x": 40.0, "y": 40.0, "width": 20.0, "height": 20.0}, "pads": pads})
}

fn project(id: &str) -> Project {
    let mut p = Project::new(id);
    p.id = id.into();
    p.board.outline = Some(core_rs::BoardOutline::rectangle(
        0.0,
        0.0,
        1000.0,
        1000.0,
        Default::default(),
    ));
    p.library
        .footprints
        .insert("KiCad:ki-1".into(), import("KiCad:ki-1", false));
    p.library
        .footprints
        .insert("KiCad:ki-2".into(), import("KiCad:ki-2", true));
    for (id, fp, layer, x) in [
        ("u1", "KiCad:ki-1", "front", 200.0),
        ("u2", "KiCad:ki-2", "back", 500.0),
    ] {
        p.board.parts.push(
            serde_json::from_value(
                json!({"id": id, "component_id": id, "refdes": id.to_uppercase(),
                "footprint_ref": fp, "x": x, "y": 400.0, "layer": layer}),
            )
            .unwrap(),
        );
    }
    p
}

fn local_state() -> AppState {
    let root = std::env::temp_dir().join(format!(
        "air-fpm-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let paths = crate::LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    AppState::new(
        paths,
        String::new(),
        Arc::new(crate::ProjectDb::open(&root.join("t.sqlite")).unwrap()),
    )
}

async fn body(r: Response) -> (StatusCode, Value) {
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 8_000_000)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn run_preview(s: &AppState, id: &str, r: Value) -> (StatusCode, Value) {
    body(
        preview(
            Path(id.into()),
            State(s.clone()),
            Json(serde_json::from_value(r).unwrap()),
        )
        .await,
    )
    .await
}

async fn run_contribute(s: &AppState, id: &str, r: Value) -> (StatusCode, Value) {
    body(
        contribute(
            Path(id.into()),
            State(s.clone()),
            Json(serde_json::from_value(r).unwrap()),
        )
        .await,
    )
    .await
}

fn problems(v: &Value) -> String {
    v["problems"].to_string() + &v["preview"]["problems"].to_string()
}

#[tokio::test]
async fn an_unnamed_import_is_named_then_shared_with_its_mirrored_twin() {
    let s = local_state();
    s.projects.write().await.insert("p".into(), project("p"));
    let step = b64(&block(0.0));
    let name = "Package_TO_SOT_SMD:SOT-23";

    // No recorded name: candidates only, nothing can be contributed.
    let (code, v) = run_preview(
        &s,
        "p",
        json!({"part": "U1", "step_base64": step, "license": "self-made"}),
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert!(problems(&v).contains("no recorded library name"), "{v}");

    // Previewing under a name shows the fit, but asks to record the name.
    let (_, v) = run_preview(
        &s,
        "p",
        json!({"part": "U1", "footprint_name": name, "step_base64": step, "license": "self-made"}),
    )
    .await;
    assert!(problems(&v).contains("record the name first"), "{v}");
    assert_eq!(v["model"]["height_mm"], 2.0);
    assert!(v["model"]["pad_overlap"].as_f64().unwrap() > 0.5);
    assert_eq!(v["instance"]["height_mm"], 2.0);
    assert_eq!(v["parts_with_same_land_pattern"][0]["refdes"], "U2");

    // Record the name on both parts (a project edit).
    let r = name_footprints(
        Path("p".into()),
        State(s.clone()),
        Json(NameRequest {
            parts: vec!["U1".into(), "U2".into()],
            footprint_name: name.into(),
        }),
    )
    .await;
    let (code, v) = body(r).await;
    assert_eq!(code, StatusCode::OK, "{v}");
    assert_eq!(
        s.projects.read().await["p"].library.footprints["KiCad:ki-2"]["source_footprint"],
        name
    );

    // A model without a sharable licence is refused.
    let (code, v) = run_contribute(&s, "p", json!({"part": "U1", "step_base64": step})).await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(problems(&v).contains("license"), "{v}");
    let (code, v) = run_contribute(
        &s,
        "p",
        json!({"part": "U1", "step_base64": step, "license": "vendor-eula"}),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(problems(&v).contains("not accepted"), "{v}");

    // A model sunk into the board would understate the height.
    let (code, v) = run_contribute(
        &s,
        "p",
        json!({"part": "U1", "step_base64": step, "license": "self-made", "offset": [0, 0, -1]}),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(problems(&v).contains("sinks"), "{v}");
    assert_eq!(
        v["preview"]["model"]["suggested_offset"],
        json!([0.0, 0.0, 0.0])
    );

    let (code, v) = run_contribute(
        &s,
        "p",
        json!({"part": "U1", "step_base64": step, "license": "self-made",
        "declared_height": {"mm": 1.9, "document": "SOT-23 package drawing"}}),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{v}");
    let cid = v["contribution"]["ref"].as_str().unwrap().to_string();
    let model_id = v["contribution"]["model"]["model_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        s.footprint_models.read_model(&model_id).unwrap(),
        block(0.0)
    );

    // Both parts now get the model; the back one through the mirror.
    let (_, map) = body(board_models(Path("p".into()), State(s.clone())).await).await;
    for (fp, back) in [("KiCad:ki-1", false), ("KiCad:ki-2", true)] {
        let m = &map["models"][fp];
        assert_eq!(
            (m["model_id"].as_str(), m["source"].as_str()),
            (Some(model_id.as_str()), Some("contributed")),
            "{map}"
        );
        assert_eq!(m["source_back"], back);
    }
    let projects = s.projects.read().await;
    let p = &projects["p"];
    let library = s.project_footprints(p).await;
    let out = mechanical::export(p, &library, Some(&s.server_models()), Default::default())
        .unwrap()
        .json;
    for part in &out.parts {
        assert_eq!(
            (part.geometry, part.height_mm, part.model_source),
            ("model", Some(2.0), Some("contributed")),
            "{}",
            part.refdes
        );
    }
    assert_eq!(out.parts[1].side, "bottom");
    drop(projects);

    // The same request again is an update of the author's own record.
    let (code, v) = run_preview(
        &s,
        "p",
        json!({"part": "U2", "step_base64": step, "license": "self-made"}),
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(v["existing"]["contribution_id"], cid.as_str());
    assert!(v["ok"].as_bool().unwrap(), "{v}");

    // A reloaded store sees it; removal archives it.
    let reloaded = FootprintModelStore::load(s.paths.root.join("footprint-models"));
    assert!(reloaded.get(&cid).is_some());
    let (code, _) = body(delete_one(State(s.clone()), Path(cid.clone())).await).await;
    assert_eq!(code, StatusCode::OK);
    assert!(s.footprint_models.get(&cid).is_none());
    assert!(s
        .paths
        .root
        .join("footprint-models/history")
        .join(&cid)
        .read_dir()
        .unwrap()
        .next()
        .is_some());
}

#[tokio::test]
async fn a_datasheet_height_alone_is_shared_with_its_document() {
    let s = local_state();
    let mut p = project("p");
    for r in ["KiCad:ki-1", "KiCad:ki-2"] {
        p.library.footprints.get_mut(r).unwrap()["source_footprint"] = json!("Vendor:SW");
    }
    s.projects.write().await.insert("p".into(), p);
    let (code, v) = run_contribute(
        &s,
        "p",
        json!({"part": "U1", "declared_height": {"mm": 3.5, "document": ""}}),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(problems(&v).contains("document"), "{v}");
    let (code, v) = run_contribute(&s, "p", json!({"part": "U1", "declared_height": {"mm": 3.5, "document": "SW-123 datasheet rev C", "page": "4"}})).await;
    assert_eq!(code, StatusCode::CREATED, "{v}");
    let projects = s.projects.read().await;
    let library = s.project_footprints(&projects["p"]).await;
    let out = mechanical::export(
        &projects["p"],
        &library,
        Some(&s.server_models()),
        Default::default(),
    )
    .unwrap()
    .json;
    for part in &out.parts {
        assert_eq!(
            (part.geometry, part.height_source, part.height_mm),
            ("box", "declared", Some(3.5))
        );
        assert!(part.body_bounds.unwrap()[1][2] - part.body_bounds.unwrap()[0][2] > 3.4);
    }
}

#[tokio::test]
async fn board_models_and_parametric_model_endpoint_serve_parametric_step() {
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tower::ServiceExt;

    let s = local_state();
    let r_fp = json!({
        "ref": "Resistor_SMD:R_0603_1608Metric",
        "units": "canvas", "width": 30.0, "height": 14.0, "origin": [15.0, 7.0],
        "body": {"x": 0.0, "y": 0.0, "width": 30.0, "height": 14.0},
        "pads": [
            {"pin": "1", "x": 2.0, "y": 2.0, "width": 9.0, "height": 10.0, "shape": "rect"},
            {"pin": "2", "x": 19.0, "y": 2.0, "width": 9.0, "height": 10.0, "shape": "rect"}
        ]
    });
    let mh_fp = json!({
        "ref": "MountingHole:MountingHole_2.2mm_M2",
        "units": "canvas", "width": 44.0, "height": 44.0, "origin": [22.0, 22.0],
        "body": {"x": 0.0, "y": 0.0, "width": 44.0, "height": 44.0},
        "pads": [{"pin": "1", "x": 11.0, "y": 11.0, "width": 22.0, "height": 22.0, "shape": "circle",
                  "plated_through": true, "hole_diameter": 22.0, "hole_width": 22.0, "hole_height": 22.0}]
    });
    let mut p = Project::new("param3d");
    p.board.outline = Some(core_rs::BoardOutline::rectangle(0.0, 0.0, 400.0, 300.0, Default::default()));
    p.board.parts = vec![
        serde_json::from_value(json!({
            "id": "r1", "component_id": "r1", "refdes": "R1",
            "footprint_ref": "Resistor_SMD:R_0603_1608Metric",
            "x": 100.0, "y": 100.0, "layer": "front"
        })).unwrap(),
        serde_json::from_value(json!({
            "id": "h1", "component_id": "h1", "refdes": "H1",
            "footprint_ref": "MountingHole:MountingHole_2.2mm_M2",
            "x": 50.0, "y": 50.0, "layer": "front"
        })).unwrap(),
    ];
    p.library.footprints.insert("Resistor_SMD:R_0603_1608Metric".into(), r_fp);
    p.library.footprints.insert("MountingHole:MountingHole_2.2mm_M2".into(), mh_fp);
    s.projects.write().await.insert("param3d".into(), p);

    let router = crate::build_router().with_state(s);
    let resp = router
        .clone()
        .oneshot(Request::get("/api/v1/projects/param3d/board/models").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&to_bytes(resp.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(body["models"]["Resistor_SMD:R_0603_1608Metric"]["geometry"], "parametric");
    assert_eq!(body["models"]["Resistor_SMD:R_0603_1608Metric"]["parametric_available"], true);
    assert_eq!(body["models"]["MountingHole:MountingHole_2.2mm_M2"]["geometry"], "none");
    assert_eq!(body["models"]["MountingHole:MountingHole_2.2mm_M2"]["parametric_available"], false);

    let step_resp = router
        .clone()
        .oneshot(
            Request::get("/api/v1/projects/param3d/board/parametric-model?footprint=Resistor_SMD%3AR_0603_1608Metric")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(step_resp.status(), StatusCode::OK);
    let step_bytes = to_bytes(step_resp.into_body(), 1_000_000).await.unwrap();
    let step_text = std::str::from_utf8(&step_bytes).unwrap();
    assert!(step_text.starts_with("ISO-10303-21;"));
    assert!(step_text.contains("MANIFOLD_SOLID_BREP"));

    let mh_resp = router
        .oneshot(
            Request::get("/api/v1/projects/param3d/board/parametric-model?footprint=MountingHole%3AMountingHole_2.2mm_M2")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mh_resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn publish_and_import_round_trip_between_desktop_and_cloud() {
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tower::ServiceExt;

    let cloud = local_state();
    let cloud_router = crate::build_router().with_state(cloud.clone());

    let step_bytes = block(0.0);
    let pads: Vec<Value> = SOT
        .iter()
        .map(|(pin, x, y)| json!({"pin": pin, "x": x, "y": y, "w": 0.6, "h": 0.7}))
        .collect();
    let pub_body = json!({
        "footprint_name": "Custom:SolidCraft_SOT23",
        "pads": pads,
        "step_base64": b64(&step_bytes),
        "license": "self-made",
        "source": {"note": "Modelled in SolidCraft from datasheet"}
    });
    let pub_resp = cloud_router
        .clone()
        .oneshot(
            Request::post("/api/v1/footprint-models/publish")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&pub_body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pub_resp.status(), StatusCode::CREATED);
    let published: Value =
        serde_json::from_slice(&to_bytes(pub_resp.into_body(), 1_000_000).await.unwrap()).unwrap();
    let rec = published["contribution"].clone();
    let cid = rec["ref"].as_str().unwrap().to_string();

    // Import into a second desktop AppState
    let desktop = local_state();
    let desktop_router = crate::build_router().with_state(desktop.clone());

    // Tampered STEP bytes must be rejected by SHA-256 check
    let bad_resp = desktop_router
        .clone()
        .oneshot(
            Request::post("/api/v1/footprint-models/import")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "record": rec,
                        "step_base64": b64(b"ISO-10303-21; tampered")
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Valid import succeeds and appears in /api/v1/library/models with sync_origin=cloud
    let ok_resp = desktop_router
        .clone()
        .oneshot(
            Request::post("/api/v1/footprint-models/import")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "record": rec,
                        "step_base64": b64(&step_bytes)
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let ok_val: Value =
        serde_json::from_slice(&to_bytes(ok_resp.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(ok_val["status"], "imported");

    // Re-importing same revision reports up_to_date
    let again_resp = desktop_router
        .clone()
        .oneshot(
            Request::post("/api/v1/footprint-models/import")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({ "record": rec })).unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let again_val: Value =
        serde_json::from_slice(&to_bytes(again_resp.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(again_val["status"], "up_to_date");

    // /api/v1/library/models exposes contribution_id and sync_origin
    let list_resp = desktop_router
        .oneshot(Request::get("/api/v1/library/models").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let rows: Vec<Value> =
        serde_json::from_slice(&to_bytes(list_resp.into_body(), 1_000_000).await.unwrap()).unwrap();
    let hit = rows
        .iter()
        .find(|r| r["contribution_id"].as_str() == Some(cid.as_str()))
        .expect("synced model should be listed");
    assert_eq!(hit["sync_origin"], "cloud");
    assert_eq!(hit["origin"], "クラウド共有モデル");
}

