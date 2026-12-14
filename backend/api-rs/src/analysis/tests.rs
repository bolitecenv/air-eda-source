use super::{
    store::{now, unique, Store},
    types::*,
};
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;

// Seed older jobs that predate job_policy records.
impl Store {
    fn enqueue_legacy(&mut self, s: &Snapshot) -> Result<String, String> {
        let input = serde_json::to_string(s).map_err(|e| e.to_string())?;
        if input.len() > 64 * 1024 * 1024 {
            return Err("snapshot exceeds 64 MiB limit".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let queued: i64 = tx
            .query_row(
                "SELECT count(*) FROM jobs WHERE status IN ('queued','running')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if queued >= 32 {
            return Err("analysis queue is full (32 jobs)".into());
        }
        let retained: i64 = tx
            .query_row(
                "SELECT count(*) FROM jobs WHERE project_id=?1",
                [&s.project.id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if retained >= 200 {
            return Err(
                "200 retained jobs for this project; delete old completed jobs first".into(),
            );
        }
        let id = unique();
        tx.execute("INSERT INTO jobs(id,project_id,extension,fingerprint,revision,input,status,created) VALUES (?1,?2,?3,?4,?5,?6,'queued',?7)",params![id,s.project.id,s.extension,s.fingerprint,s.revision,input,now()]).map_err(|e|e.to_string())?;
        if s.extension == super::emc::ID {
            tx.execute("INSERT INTO extension_conditions VALUES (?1,?2,?3) ON CONFLICT(project_id,extension) DO UPDATE SET parameters=excluded.parameters",params![s.project.id,s.extension,serde_json::to_string(&s.parameters).map_err(|e|e.to_string())?]).map_err(|e|e.to_string())?;
        } else if matches!(&s.parameters, super::types::JobParameters::Thermal(_)) {
            tx.execute("INSERT INTO conditions VALUES (?1,?2) ON CONFLICT(project_id) DO UPDATE SET parameters=excluded.parameters",params![s.project.id,serde_json::to_string(&s.parameters).map_err(|e|e.to_string())?]).map_err(|e|e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(id)
    }
}

impl JobParameters {
    pub(super) fn thermal_mut(&mut self) -> Result<&mut Parameters, String> {
        match self {
            Self::Thermal(p) => Ok(p),
            _ => Err("thermal parameters required".into()),
        }
    }
}

pub(super) fn snapshot() -> Snapshot {
    let mut p = core_rs::Project::new("thermal-test");
    p.board.outline=Some(serde_json::from_value(json!({"kind":"polygon","vertices":[{"point":[0.,0.]},{"point":[100.,0.]},{"point":[100.,100.]},{"point":[0.,100.]}]})).unwrap());
    let mut parameters = Parameters::defaults(&p);
    parameters.mesh_step_mm = 2.;
    parameters.sources = vec![
        HeatSource {
            id: "top".into(),
            layer: "front_copper".into(),
            power_w: 0.05,
            x_mm: 5.,
            y_mm: 5.,
            width_mm: 10.,
            height_mm: 10.,
        },
        HeatSource {
            id: "bottom".into(),
            layer: "back_copper".into(),
            power_w: 0.05,
            x_mm: 5.,
            y_mm: 5.,
            width_mm: 10.,
            height_mm: 10.,
        },
    ];
    Snapshot {
        schema_version: 1,
        extension: THERMAL.into(),
        extension_version: VERSION.into(),
        fingerprint: "test".into(),
        revision: "1".into(),
        project: p,
        library: HashMap::new(),
        parameters: parameters.into(),
    }
}
fn number(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap()
}
#[test]
fn uniform_slab_matches_analytic_convection_and_conserves_energy() {
    let s = snapshot();
    let r = run(&s).unwrap();
    assert_eq!(r["status"], "estimated");
    // 0.1 W / (2 * 10 W/m²K * 100 mm²) = 50 K rise.
    for c in r["cells"].as_array().unwrap() {
        assert!((number(c, "temperature_c") - 75.).abs() < 1e-6);
    }
    assert!(number(&r, "energy_balance_error_w").abs() < 1e-10);
    assert!(number(&r["refinement"], "peak_difference_c") < 1e-6);
}
#[test]
fn one_sided_heating_matches_two_layer_series_network() {
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().sources.truncate(1);
    s.parameters.thermal_mut().unwrap().sources[0].power_w = 0.02;
    let r = run(&s).unwrap();
    let g = 10. * 1e-4;
    let v = 0.3 * 1e-4 / 0.0016;
    let top = 25. + 0.02 * (g + v) / (g * (g + 2. * v));
    let bottom = 25. + 0.02 * v / (g * (g + 2. * v));
    for c in r["cells"].as_array().unwrap() {
        let expected = if c["layer_index"] == 0 { top } else { bottom };
        assert!((number(c, "temperature_c") - expected).abs() < 1e-5);
    }
}
#[test]
fn no_heat_returns_ambient_without_singular_solver() {
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().sources.clear();
    let r = run(&s).unwrap();
    assert_eq!(r["max_temperature_c"], 25.);
    assert_eq!(r["generated_w"], 0.);
}
#[test]
fn sources_outside_board_and_missing_outline_are_rejected() {
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().sources[0].x_mm = 0.;
    assert!(run(&s).unwrap_err().contains("outside substrate"));
    s.project.board.outline = None;
    assert!(run(&s).unwrap_err().contains("closed board outline"));
}
#[test]
fn malformed_stack_boundary_and_oversized_grid_are_rejected() {
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().layers[1].z_mm = 0.;
    assert!(run(&s).unwrap_err().contains("invalid stack"));
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().top_h_w_m2k = 0.;
    s.parameters.thermal_mut().unwrap().bottom_h_w_m2k = 0.;
    assert!(run(&s).is_err());
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().mesh_step_mm = 0.05;
    assert!(run(&s).unwrap_err().contains("nodes"));
}
#[test]
fn local_source_spreads_heat_and_refinement_is_reported() {
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().sources.truncate(1);
    s.parameters.thermal_mut().unwrap().sources[0].power_w = 0.001;
    s.parameters.thermal_mut().unwrap().sources[0].width_mm = 2.;
    s.parameters.thermal_mut().unwrap().sources[0].height_mm = 2.;
    let r = run(&s).unwrap();
    assert!(number(&r, "max_temperature_c") > number(&r, "min_temperature_c") + 0.1);
    assert!(r["refinement"]["peak_difference_c"].is_number());
    assert!((number(&r, "generated_w") - 0.001).abs() < 1e-12);
}
#[test]
fn all_layers_and_via_barrels_conduct_heat_and_holes_remove_substrate() {
    let mut s = snapshot();
    s.parameters.thermal_mut().unwrap().sources.truncate(1);
    let source = &mut s.parameters.thermal_mut().unwrap().sources[0];
    source.width_mm = 2.;
    source.height_mm = 2.;
    source.x_mm = 3.;
    source.y_mm = 5.;
    source.power_w = 0.01;
    let baseline = run(&s).unwrap();
    s.project.board.vias.push(
        serde_json::from_value(json!({"id":"v","x":50.,"y":50.,"diameter":10.,"drill":5.}))
            .unwrap(),
    );
    let result = run(&s).unwrap();
    assert!(number(&result, "max_temperature_c") < number(&baseline, "max_temperature_c"));
    let area: f64 = result["cells"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["layer_index"] == 0)
        .map(|c| number(c, "area_mm2"))
        .sum();
    assert!((area - (100. - std::f64::consts::PI * 0.25_f64.powi(2))).abs() < 0.001);
}
#[test]
fn dc_losses_are_spatially_conservative_and_feed_thermal_without_load_power() {
    let (mut p, library, c) = crate::dc_analysis::tests::fixture();
    p.board.outline=Some(serde_json::from_value(json!({"kind":"polygon","vertices":[{"point":[-10.,-10.]},{"point":[130.,-10.]},{"point":[130.,110.]},{"point":[-10.,110.]}]})).unwrap());
    let dc = crate::dc_analysis::analyze(&p, &library, &c);
    assert_eq!(dc["status"], "estimated", "{dc}");
    let loss = number(&dc["result"], "copper_loss_w");
    let sum: f64 = dc["result"]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| number(c, "loss_w"))
        .sum();
    assert!((loss - sum).abs() < 1e-12);
    let mut s = snapshot();
    s.parameters = Parameters::defaults(&p).into();
    s.parameters.thermal_mut().unwrap().dc_case_ids = vec![c.id];
    s.project = p;
    s.library = library;
    let r = run(&s).unwrap();
    assert!((number(&r, "generated_w") - loss).abs() < 1e-9);
    assert!(number(&r, "generated_w") < 0.1); // not 25 W load delivery
}
#[test]
fn queue_survives_reopen_claim_is_exclusive_and_cancel_blocks_late_finish() {
    let dir = std::env::temp_dir().join(format!("analysis-test-{}", super::store::unique()));
    let s = snapshot();
    let id = {
        let mut db = Store::open(&dir).unwrap();
        db.save(&s.project.id, s.parameters.thermal().unwrap())
            .unwrap();
        db.enqueue_legacy(&s).unwrap()
    };
    let mut a = Store::open(&dir).unwrap();
    let mut b = Store::open(&dir).unwrap();
    assert!(a.conditions(&s.project.id).unwrap().is_some());
    let (_, token, input) = a.claim().unwrap().unwrap();
    assert!(b.claim().unwrap().is_none());
    let saved: Snapshot = serde_json::from_str(&input).unwrap();
    assert_eq!(saved.project.id, s.project.id);
    assert!(!a.finish(&id, "wrong-token", Ok(json!({}))).unwrap());
    assert!(b.cancel(&s.project.id, &id).unwrap());
    assert!(!a.renew(&id, &token).unwrap());
    assert!(!a.finish(&id, &token, Ok(json!({}))).unwrap());
    assert_eq!(
        b.get(&s.project.id, &id).unwrap().unwrap()["status"],
        "cancelled"
    );
    assert!(b.get("another-project", &id).unwrap().is_none());
    drop(a);
    drop(b);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn expired_worker_leases_fail_without_replaying_or_accepting_old_result() {
    let dir = std::env::temp_dir().join(format!("analysis-test-{}", super::store::unique()));
    let s = snapshot();
    let mut db = Store::open(&dir).unwrap();
    let id = db.enqueue_legacy(&s).unwrap();
    let (_, token, _) = db.claim().unwrap().unwrap();
    let sql = rusqlite::Connection::open(dir.join("analysis.sqlite3")).unwrap();
    sql.execute("UPDATE jobs SET lease=0 WHERE id=?1", [&id])
        .unwrap();
    assert!(db.claim().unwrap().is_none());
    assert!(!db.finish(&id, &token, Ok(json!({}))).unwrap());
    assert_eq!(
        db.get(&s.project.id, &id).unwrap().unwrap()["status"],
        "failed"
    );
    drop(sql);
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

async fn http(
    state: &crate::AppState,
    method: &str,
    path: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    use tower::ServiceExt;
    let mut state = state.clone();
    state.analysis_policy.mode = "server".into();
    let response = crate::build_router()
        .with_state(state)
        .oneshot(
            axum::http::Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned())),
    )
}
#[tokio::test]
async fn http_snapshot_conflicts_staleness_saved_conditions_and_readonly_project() {
    use axum::http::StatusCode;
    let dir = std::env::temp_dir().join(format!("analysis-http-{}", super::store::unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = crate::AppState::new(
        crate::LibraryPaths::new(dir.join("library")),
        String::new(),
        std::sync::Arc::new(crate::ProjectDb::open(&dir.join("projects.db")).unwrap()),
    );
    let s = snapshot();
    state
        .projects
        .write()
        .await
        .insert(s.project.id.clone(), s.project.clone());
    let path = "/api/v1/projects/thermal-test/analysis";
    let (_, c) = http(&state, "GET", &format!("{path}/conditions"), Value::Null).await;
    let original = serde_json::to_value(state.projects.read().await.get("thermal-test")).unwrap();
    let mut body = json!({"expected_revision":c["revision"],"expected_fingerprint":c["fingerprint"],"extension":THERMAL,"parameters":s.parameters});
    body["expected_revision"] = json!("stale");
    assert_eq!(
        http(&state, "POST", &format!("{path}/jobs"), body.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    body["expected_revision"] = c["revision"].clone();
    body["expected_fingerprint"] = json!("wrong");
    assert_eq!(
        http(&state, "POST", &format!("{path}/jobs"), body.clone())
            .await
            .0,
        StatusCode::CONFLICT
    );
    body["expected_fingerprint"] = c["fingerprint"].clone();
    let (status, j) = http(&state, "POST", &format!("{path}/jobs"), body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{j}");
    let job_path = format!("{path}/jobs/{}", j["id"].as_str().unwrap());
    let mut store = Store::open(&state.analysis_dir).unwrap();
    let (id, token, raw) = store.claim().unwrap().unwrap();
    let saved: Snapshot = serde_json::from_str(&raw).unwrap();
    let result = run(&saved).unwrap();
    assert!(store.finish(&id, &token, Ok(result)).unwrap());
    let (_, job) = http(&state, "GET", &job_path, Value::Null).await;
    assert_eq!(job["stale"], false);
    assert_eq!(job["status"], "succeeded");
    assert_eq!(job["parameters"], json!(s.parameters));
    assert_eq!(
        serde_json::to_value(state.projects.read().await.get("thermal-test")).unwrap(),
        original,
        "analysis must not mutate the board"
    );
    let (_, conditions) = http(&state, "GET", &format!("{path}/conditions"), Value::Null).await;
    assert_eq!(conditions["parameters"], json!(s.parameters));
    state
        .projects
        .write()
        .await
        .get_mut("thermal-test")
        .unwrap()
        .board
        .layer_count = 4;
    let (_, job) = http(&state, "GET", &job_path, Value::Null).await;
    assert_eq!(job["stale"], true);
    assert!((number(&job["result"], "max_temperature_c") - 75.).abs() < 1e-8);
    let (status, _) = http(&state, "DELETE", &job_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    drop(store);
    drop(state);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn snapshot_keeps_resolved_alias_geometry_and_drops_unrelated_library() {
    let (mut p, mut library, _) = crate::dc_analysis::tests::fixture();
    p.library.footprints.clear();
    let shape = library.remove("Test:R").unwrap();
    library.insert("legacy-alias".into(), shape.clone());
    let mut unused = shape;
    unused.footprint_ref = Some("Unused:Package".into());
    library.insert("unused".into(), unused);
    let before = crate::dc_analysis::design_fingerprint(&p, &library);
    let selected = super::subset(&p, library);
    assert_eq!(selected.len(), 1);
    assert!(selected.contains_key("Test:R"));
    assert_eq!(
        before,
        crate::dc_analysis::design_fingerprint(&p, &selected)
    );
}

#[test]
fn abandoned_work_cleanup_preserves_live_claim_and_unrelated_directories() {
    let dir = std::env::temp_dir().join(format!("analysis-cleanup-{}", super::store::unique()));
    let mut store = Store::open(&dir).unwrap();
    let s = snapshot();
    let id = store.enqueue_legacy(&s).unwrap();
    let (_, token, _) = store.claim().unwrap().unwrap();
    let work = dir.join(format!("work-{id}-{token}"));
    std::fs::create_dir(&work).unwrap();
    let unrelated = dir.join("unrelated");
    std::fs::create_dir(&unrelated).unwrap();
    store.clean_abandoned_work().unwrap();
    assert!(work.is_dir());
    assert!(unrelated.is_dir());
    store.cancel(&s.project.id, &id).unwrap();
    store.clean_abandoned_work().unwrap();
    assert!(!work.exists());
    assert!(unrelated.is_dir());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn four_layer_stack_preserves_series_through_plane_resistance() {
    let mut s = snapshot();
    s.project.board.layer_count = 4;
    s.parameters.thermal_mut().unwrap().layers = Parameters::defaults(&s.project).layers;
    s.parameters.thermal_mut().unwrap().sources.truncate(1);
    s.parameters.thermal_mut().unwrap().sources[0].power_w = 0.02;
    let r = run(&s).unwrap();
    assert_eq!(r["layers"].as_array().unwrap().len(), 4);
    let g = 10. * 1e-4;
    let v = 0.3 * 1e-4 / 0.0016;
    let top = 25. + 0.02 * (g + v) / (g * (g + 2. * v));
    let bottom = 25. + 0.02 * v / (g * (g + 2. * v));
    for c in r["cells"].as_array().unwrap() {
        let l = c["layer_index"].as_u64().unwrap() as usize;
        let expected =
            top + (bottom - top) * s.parameters.thermal_mut().unwrap().layers[l].z_mm / 1.6;
        assert!((number(c, "temperature_c") - expected).abs() < 1e-5);
    }
}

#[test]
fn thermal_rejects_duplicate_dc_networks_and_nonphysical_operating_points() {
    let (p, library, c) = crate::dc_analysis::tests::fixture();
    let mut s = snapshot();
    s.project = p;
    s.library = library;
    s.parameters.thermal_mut().unwrap().dc_case_ids = vec![c.id.clone(), c.id.clone()];
    assert!(run(&s).unwrap_err().contains("one operating case"));
    s.parameters.thermal_mut().unwrap().dc_case_ids.truncate(1);
    s.project.board.dc_analysis_cases[0]
        .source
        .as_mut()
        .unwrap()
        .voltage_v = 0.001;
    assert!(run(&s).unwrap_err().contains("nonphysical load voltage"));
}

fn emc_snapshot() -> Snapshot {
    let mut s = snapshot();
    s.extension = super::emc::ID.into();
    for (id, layer, net) in [
        ("signal", "front_copper", "SIG"),
        ("ground", "back_copper", "GND"),
    ] {
        s.project.board.traces.push(core_rs::BoardTrace {
            bulge: 0.0,
            id: id.into(),
            layer: layer.into(),
            net_name: Some(net.into()),
            width: 40.,
            x1: 20.,
            y1: 50.,
            x2: 80.,
            y2: 50.,
        });
    }
    let mut p = super::emc::Parameters::defaults(&s.project);
    p.port.signal_net = "SIG".into();
    p.port.reference_net = "GND".into();
    p.port.x_mm = 5.;
    p.port.y_mm = 5.;
    s.parameters = JobParameters::Emc(p);
    s
}
#[test]
fn two_port_requires_a_distinct_matched_contact_on_the_selected_nets() {
    let mut s = emc_snapshot();
    let JobParameters::Emc(p) = &mut s.parameters else { unreachable!() };
    p.output_xy_mm = Some([7., 5.]);
    assert!(p.validate(&s.project).is_err()); // The far-field convergence criteria do not test S21.
    p.mesh_convergence = None;
    assert!(p.validate(&s.project).is_ok());
    assert!(super::emc::prepare(&s).is_ok());
    let JobParameters::Emc(p) = &mut s.parameters else { unreachable!() };
    p.output_xy_mm = Some([5.1, 5.]);
    assert!(p.validate(&s.project).is_err());
    p.output_xy_mm = Some([7., 20.]);
    assert!(super::emc::prepare(&s).unwrap_err().contains("not inside"));
}

#[test]
fn emc_exports_whole_board_and_checks_feed_contact_and_barrel_shorts() {
    let mut s = emc_snapshot();
    let before = serde_json::to_value(&s.project).unwrap();
    let model = super::emc::prepare(&s).unwrap();
    assert_eq!(model["copper"].as_array().unwrap().len(), 2);
    assert!(!model["copper"][0].as_array().unwrap().is_empty());
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
    if let JobParameters::Emc(p) = &mut s.parameters {
        p.port.signal_net = "WRONG".into();
    }
    assert!(super::emc::prepare(&s).unwrap_err().contains("not inside"));
    if let JobParameters::Emc(p) = &mut s.parameters {
        p.port.signal_net = "SIG".into();
    }
    s.project.board.vias.push(core_rs::BoardVia {
        id: "shorted-feed".into(),
        x: 50.,
        y: 50.,
        diameter: 10.,
        drill: 5.,
        net_name: Some("SIG".into()),
        stack: None,
    });
    assert!(super::emc::prepare(&s).is_err());
    s.project.board.vias[0].x = 65.;
    let model = super::emc::prepare(&s).unwrap();
    assert!(!model["barrels"].as_array().unwrap().is_empty());
    let solid: f64 = model["barrels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let v: [[f64; 2]; 3] = serde_json::from_value(v.clone()).unwrap();
            ((v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]))
                .abs()
                / 2.
        })
        .sum();
    assert!((solid - std::f64::consts::PI * 0.275_f64.powi(2)).abs() < 0.003);
}
#[tokio::test]
async fn emc_parameters_are_isolated_and_snapshots_retain_thermal_compatibility() {
    use axum::http::StatusCode;
    let dir = std::env::temp_dir().join(format!("emc-http-{}", super::store::unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = crate::AppState::new(
        crate::LibraryPaths::new(dir.join("library")),
        String::new(),
        std::sync::Arc::new(crate::ProjectDb::open(&dir.join("projects.db")).unwrap()),
    );
    let s = emc_snapshot();
    state
        .projects
        .write()
        .await
        .insert(s.project.id.clone(), s.project.clone());
    let path = format!("/api/v1/projects/{}/analysis", s.project.id);
    let (_, thermal) = http(&state, "GET", &format!("{path}/conditions"), Value::Null).await;
    let (_, c) = http(
        &state,
        "GET",
        &format!("{path}/conditions?extension={}", super::emc::ID),
        Value::Null,
    )
    .await;
    assert!(c["parameters"]["port"].is_object());
    let body = json!({"expected_revision":c["revision"],"expected_fingerprint":c["fingerprint"],"extension":super::emc::ID,"parameters":s.parameters});
    assert_eq!(
        http(&state, "PUT", &format!("{path}/conditions"), body.clone())
            .await
            .0,
        StatusCode::OK
    );
    let (status, j) = http(&state, "POST", &format!("{path}/jobs"), body.clone()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{j}");
    let (_, saved) = http(
        &state,
        "GET",
        &format!("{path}/conditions?extension={}", super::emc::ID),
        Value::Null,
    )
    .await;
    assert_eq!(saved["parameters"], body["parameters"]);
    let (_, t) = http(&state, "GET", &format!("{path}/conditions"), Value::Null).await;
    assert_eq!(thermal["parameters"], t["parameters"]);
    let mut wrong = body.clone();
    wrong["extension"] = json!(THERMAL);
    assert_eq!(
        http(&state, "POST", &format!("{path}/jobs"), wrong).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (_, job) = http(
        &state,
        "GET",
        &format!("{path}/jobs/{}", j["id"].as_str().unwrap()),
        Value::Null,
    )
    .await;
    assert_eq!(job["parameters"], body["parameters"]);
    assert_eq!(job["stale"], false);
    let legacy = serde_json::to_string(&snapshot()).unwrap();
    let decoded: Snapshot = serde_json::from_str(&legacy).unwrap();
    assert!(run(&decoded).is_ok());
    drop(state);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn emc_legacy_parameters_stay_single_mesh_and_new_defaults_enable_study() {
    let p = core_rs::Project::new("legacy-emc");
    let default = super::emc::Parameters::defaults(&p);
    assert!(default.mesh_convergence.as_ref().unwrap().enabled);
    let mut old = json!(default);
    old.as_object_mut().unwrap().remove("mesh_convergence");
    let decoded: super::emc::Parameters = serde_json::from_value(old).unwrap();
    assert!(decoded.mesh_convergence.is_none());
    let mut legacy = json!(default);
    legacy["mesh_convergence"]
        .as_object_mut()
        .unwrap()
        .remove("time_budget_seconds");
    let decoded: super::emc::Parameters = serde_json::from_value(legacy).unwrap();
    assert_eq!(decoded.mesh_convergence.unwrap().time_budget_seconds, 1800);
    let mut s = emc_snapshot();
    if let JobParameters::Emc(p) = &mut s.parameters {
        p.mesh_convergence.as_mut().unwrap().max_levels = 2;
    }
    assert!(s.parameters.validate(&s.project, super::emc::ID).is_err());
}

#[test]
fn emc_local_mesh_features_and_resource_parameters_are_bounded() {
    let mut s = emc_snapshot();
    let model = super::emc::prepare(&s).unwrap();
    assert!(model["mesh_features"].is_array());
    if let JobParameters::Emc(p) = &mut s.parameters {
        let c = p.mesh_convergence.as_mut().unwrap();
        c.refinement_factor = 1.25;
        c.max_levels = 6;
        c.time_budget_seconds = 43200;
    }
    assert!(s.parameters.validate(&s.project, super::emc::ID).is_ok());
    for budget in [0, 299, 43201, u32::MAX] {
        if let JobParameters::Emc(p) = &mut s.parameters {
            p.mesh_convergence.as_mut().unwrap().time_budget_seconds = budget;
        }
        assert!(s.parameters.validate(&s.project, super::emc::ID).is_err());
    }
}
#[test]
fn emc_progress_is_only_visible_to_live_job_and_timeout_never_claims_convergence() {
    let dir = std::env::temp_dir().join(format!("emc-progress-{}", super::store::unique()));
    let mut store = Store::open(&dir).unwrap();
    let s = emc_snapshot();
    let id = store.enqueue_legacy(&s).unwrap();
    let (_, token, _) = store.claim().unwrap().unwrap();
    let work = dir.join(format!("work-{id}-{token}"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("emc-progress.json"), br#"{"current_level":2}"#).unwrap();
    assert_eq!(
        store.get(&s.project.id, &id).unwrap().unwrap()["progress"]["current_level"],
        2
    );
    assert!(store.get("another-project", &id).unwrap().is_none());
    std::fs::write(work.join("emc-result.json"),br#"{"status":"estimated","samples":[{}],"convergence":{"mesh_verified":true,"mesh_check":{"state":"converged","levels":[{}]}}}"#).unwrap();
    let partial = super::emc::interrupted_result(&work, "time_limit").unwrap();
    assert_eq!(partial["status"], "unverified");
    assert_eq!(partial["convergence"]["mesh_verified"], false);
    assert_eq!(partial["convergence"]["mesh_check"]["state"], "incomplete");
    assert!(store.cancel(&s.project.id, &id).unwrap());
    assert!(store.get(&s.project.id, &id).unwrap().unwrap()["progress"].is_null());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn shared_result_view_guards_quality_staleness_options_and_project_scope() {
    use axum::http::StatusCode;
    let dir = std::env::temp_dir().join(format!("analysis-view-{}", super::store::unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = crate::AppState::new(
        crate::LibraryPaths::new(dir.join("library")),
        String::new(),
        std::sync::Arc::new(crate::ProjectDb::open(&dir.join("projects.db")).unwrap()),
    );
    let mut snap = snapshot();
    snap.fingerprint = crate::dc_analysis::design_fingerprint(&snap.project, &snap.library);
    state
        .projects
        .write()
        .await
        .insert(snap.project.id.clone(), snap.project.clone());
    let original = serde_json::to_value(&snap.project).unwrap();
    let base = "/api/v1/projects/thermal-test/analysis/view";
    assert_eq!(
        http(&state, "GET", base, Value::Null).await.1["selection"],
        Value::Null
    );
    let mut store = Store::open(&state.analysis_dir).unwrap();
    let id = store.enqueue_legacy(&snap).unwrap();
    let mut request = json!({"job_id":id,"opacity":0.6,"layer":"back_copper"});
    assert_eq!(
        http(&state, "PUT", base, request.clone()).await.0,
        StatusCode::CONFLICT
    );
    let (_, token, _) = store.claim().unwrap().unwrap();
    assert!(store
        .finish(
            &id,
            &token,
            Ok(json!({"status":"unverified","warnings":[]}))
        )
        .unwrap());
    assert_eq!(
        http(&state, "PUT", base, request.clone()).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    request["allow_unverified"] = json!(true);
    let (status, accepted) = http(&state, "PUT", base, request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["status"], "requested");
    assert_eq!(accepted["selection"]["extension"], THERMAL);
    assert_eq!(
        http(&state, "GET", base, Value::Null).await.1["selection"],
        accepted["selection"]
    );
    assert_eq!(
        Store::open(&state.analysis_dir)
            .unwrap()
            .view("thermal-test")
            .unwrap()
            .unwrap(),
        accepted["selection"]
    );
    for (key, value) in [
        ("layer", json!("missing")),
        ("frequency_index", json!(0)),
        ("opacity", json!(1.1)),
        ("unknown", json!(true)),
    ] {
        let mut invalid = request.clone();
        invalid[key] = value;
        assert_eq!(
            http(&state, "PUT", base, invalid).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    // Scope is checked in the store, even when both projects exist.
    state
        .projects
        .write()
        .await
        .insert("other".into(), core_rs::Project::new("other"));
    assert_eq!(
        http(
            &state,
            "PUT",
            "/api/v1/projects/other/analysis/view",
            request.clone()
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        serde_json::to_value(state.projects.read().await.get("thermal-test").unwrap()).unwrap(),
        original
    );
    state
        .projects
        .write()
        .await
        .get_mut("thermal-test")
        .unwrap()
        .board
        .layer_count = 4;
    assert_eq!(
        http(&state, "PUT", base, request.clone()).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        http(&state, "GET", base, Value::Null).await.1["selection"],
        accepted["selection"],
        "rejected requests must not replace selection"
    );
    assert_eq!(
        http(&state, "PUT", base, json!({"job_id":null,"visible":false}))
            .await
            .0,
        StatusCode::OK
    );
    state
        .projects
        .write()
        .await
        .insert("thermal-test".into(), snap.project.clone());
    snap.extension = super::emc::ID.into();
    snap.extension_version = super::emc::VERSION.into();
    snap.parameters = JobParameters::Emc(super::emc::Parameters::defaults(&snap.project));
    let emc = store.enqueue_legacy(&snap).unwrap();
    let (_, token, _) = store.claim().unwrap().unwrap();
    store
        .finish(
            &emc,
            &token,
            Ok(json!({"status":"estimated","warnings":[],"samples":[{},{}]})),
        )
        .unwrap();
    assert_eq!(
        http(
            &state,
            "PUT",
            base,
            json!({"job_id":emc,"frequency_index":1})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        http(
            &state,
            "PUT",
            base,
            json!({"job_id":emc,"frequency_index":2})
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        http(
            &state,
            "PUT",
            base,
            json!({"job_id":emc,"layer":"front_copper"})
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    drop(store);
    drop(state);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dc_field_snapshot_runs_on_pc_and_preserves_the_original_solver_report() {
    let (mut project, library, case) = crate::dc_analysis::tests::fixture();
    project.board.dc_analysis_cases = vec![case.clone()];
    let mut expected = crate::dc_analysis::analyze(&project, &library, &case);
    let fingerprint = crate::dc_analysis::design_fingerprint(&project, &library);
    let revision = crate::project_revision(&project).to_string();
    expected["fingerprint"] = json!(fingerprint);
    expected["revision"] = json!(revision);
    let snapshot = Snapshot {
        schema_version: 1,
        extension: DC_FIELD.into(),
        extension_version: VERSION.into(),
        fingerprint,
        revision,
        project,
        library,
        parameters: JobParameters::Dc(DcParameters {
            case_id: case.id.clone(),
        }),
    };
    let directory = std::env::temp_dir().join(format!("dc-pc-test-{}", super::store::unique()));
    let mut store = Store::open(&directory).unwrap();
    let policy = super::policy::Policy::default();
    let thermal = Parameters::defaults(&snapshot.project);
    store.save(&snapshot.project.id, &thermal).unwrap();
    let job = store.enqueue_for(&snapshot, "alice", &policy).unwrap();
    assert_eq!(
        json!(store.conditions(&snapshot.project.id).unwrap().unwrap()),
        json!(thermal)
    );
    assert_eq!(job["execution"], "local");
    assert!(
        store.claim().unwrap().is_none(),
        "server worker cannot take local DC work"
    );
    let key = store.create_runner(&snapshot.project.id, "alice").unwrap();
    let runner = store
        .runner(key["token"].as_str().unwrap())
        .unwrap()
        .unwrap();
    let claim = store.remote_claim(&runner, &policy).unwrap()["job"].clone();
    let input: Snapshot = serde_json::from_value(claim["input"].clone()).unwrap();
    let report = run(&input).unwrap();
    assert_eq!(report, expected);
    assert_eq!(report["status"], "estimated");
    store
        .finish(
            job["id"].as_str().unwrap(),
            claim["claim"].as_str().unwrap(),
            Ok(report),
        )
        .unwrap();
    assert_eq!(
        store
            .get(&snapshot.project.id, job["id"].as_str().unwrap())
            .unwrap()
            .unwrap()["status"],
        "succeeded"
    );
    drop(store);
    std::fs::remove_dir_all(directory).unwrap();
}

/// The adapter's model runs through the Rust FDTD end to end: geometry from
/// the board, mesh, conductor audit, time loop, far field, saved result shape.
#[test]
#[ignore = "about a minute; run with --release --include-ignored"]
fn emc_adapter_model_solves_with_the_rust_fdtd() {
    let mut s = emc_snapshot();
    let JobParameters::Emc(p) = &mut s.parameters else {
        unreachable!()
    };
    p.frequencies_mhz = vec![1000.];
    p.mesh_convergence = None;
    p.max_timesteps = 20000;
    let model = super::emc::prepare(&s).unwrap();
    let dir = std::env::temp_dir().join(format!("emc-e2e-{}", super::store::unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let options = emc_fdtd_rs::study::StudyOptions {
        threads: 4,
        cache_dir: None,
        solver_build: "test".into(),
        max_wall_seconds: emc_fdtd_rs::study::MAX_WALL_SECONDS,
    };
    let r = emc_fdtd_rs::study::run(&model, &dir.join("emc-result.json"), &options).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(r["solver"], emc_fdtd_rs::ENGINE);
    assert_eq!(
        r["topology_check"]["resolved"], true,
        "{}",
        r["topology_check"]
    );
    let sample = &r["samples"][0];
    assert_eq!(sample["e_rms_v_m"].as_array().unwrap().len(), 19);
    assert!(sample["radiated_power_w"].as_f64().unwrap() > 0.);
    assert!(sample["accepted_power_w"].as_f64().unwrap() <= 0.001 * 1.01);
    assert!(r["mesh"]["cells"].as_u64().unwrap() > 0);
}
