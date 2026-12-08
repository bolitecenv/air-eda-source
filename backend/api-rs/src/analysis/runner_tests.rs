use super::{
    policy::{Policy, BUILD},
    store::Store,
    tests::snapshot,
};
use axum::http::StatusCode;
use serde_json::{json, Value};
fn store() -> Store {
    Store::open(&std::env::temp_dir().join(format!("pc-runner-{}", super::store::unique())))
        .unwrap()
}
#[test]
fn local_jobs_never_run_on_server_and_are_user_project_scoped() {
    let mut db = store();
    let p = Policy::default();
    let s = snapshot();
    let job = db.enqueue_for(&s, "alice", &p).unwrap();
    assert!(db.claim().unwrap().is_none());
    let key = db.create_runner(&s.project.id, "bob").unwrap();
    let bob = db.runner(key["token"].as_str().unwrap()).unwrap().unwrap();
    assert!(db.remote_claim(&bob, &p).unwrap()["job"].is_null());
    let key = db.create_runner("other", "alice").unwrap();
    let other = db.runner(key["token"].as_str().unwrap()).unwrap().unwrap();
    assert!(db.remote_claim(&other, &p).unwrap()["job"].is_null());
    let key = db.create_runner(&s.project.id, "alice").unwrap();
    let alice = db.runner(key["token"].as_str().unwrap()).unwrap().unwrap();
    assert_eq!(db.remote_claim(&alice, &p).unwrap()["job"]["id"], job["id"]);
    assert!(db.remote_claim(&alice, &p).unwrap()["job"].is_null());
}
#[test]
fn duplicate_queue_and_completed_results_reuse_only_exact_owner_input() {
    let mut db = store();
    let p = Policy::default();
    let mut s = snapshot();
    let first = db.enqueue_for(&s, "alice", &p).unwrap();
    assert_eq!(db.enqueue_for(&s, "alice", &p).unwrap()["id"], first["id"]);
    assert_ne!(db.enqueue_for(&s, "bob", &p).unwrap()["id"], first["id"]);
    let key = db.create_runner(&s.project.id, "alice").unwrap();
    let r = db.runner(key["token"].as_str().unwrap()).unwrap().unwrap();
    let claim = db.remote_claim(&r, &p).unwrap()["job"].clone();
    db.finish(
        claim["id"].as_str().unwrap(),
        claim["claim"].as_str().unwrap(),
        Ok(json!({"status":"unverified"})),
    )
    .unwrap();
    let cached = db.enqueue_for(&s, "alice", &p).unwrap();
    assert_eq!(cached["status"], "succeeded");
    assert_eq!(cached["reused"], true);
    s.parameters.thermal_mut().unwrap().ambient_c += 1.;
    assert_ne!(db.enqueue_for(&s, "alice", &p).unwrap()["id"], first["id"]);
    s.extension_version = "new-version".into();
    assert_ne!(db.enqueue_for(&s, "alice", &p).unwrap()["id"], first["id"]);
}
#[test]
fn quotas_reserve_result_space_and_limit_users_across_projects() {
    let mut db = store();
    let mut p = Policy::default();
    let mut s = snapshot();
    p.max_pending_per_user = 1;
    db.enqueue_for(&s, "alice", &p).unwrap();
    s.project.id = "other".into();
    assert!(db.enqueue_for(&s, "alice", &p).is_err());
    assert!(db.enqueue_for(&s, "bob", &p).is_ok());
    p.max_storage_bytes = 1;
    assert!(db.enqueue_for(&s, "charlie", &p).is_err());
    p.mode = "disabled".into();
    assert!(db.enqueue_for(&s, "alice", &p).is_err());
}
#[test]
fn revocation_deadline_expiry_and_cancel_block_late_results() {
    let mut db = store();
    let p = Policy::default();
    let mut s = snapshot();
    let key = db.create_runner(&s.project.id, "alice").unwrap();
    let r = db.runner(key["token"].as_str().unwrap()).unwrap().unwrap();
    for reason in ["cancel", "deadline", "disconnect", "revoke"] {
        s.revision = reason.into();
        db.enqueue_for(&s, "alice", &p).unwrap();
        let job = db.remote_claim(&r, &p).unwrap()["job"].clone();
        let id = job["id"].as_str().unwrap();
        let token = job["claim"].as_str().unwrap();
        match reason {
            "cancel" => {
                db.cancel(&s.project.id, id).unwrap();
            }
            "deadline" => {
                db.conn
                    .execute("UPDATE jobs SET started=0 WHERE id=?1", [id])
                    .unwrap();
            }
            "disconnect" => {
                db.conn
                    .execute("UPDATE jobs SET lease=0 WHERE id=?1", [id])
                    .unwrap();
            }
            _ => {
                db.revoke_runner(&s.project.id, "alice", &r.id).unwrap();
            }
        }
        db.maintain(&p).unwrap();
        assert!(!db.finish(id, token, Ok(json!({}))).unwrap(), "{reason}");
    }
    assert!(db.runner(key["token"].as_str().unwrap()).unwrap().is_none());
}
#[test]
fn retention_reclaims_bytes_but_preserves_selected_result_and_legacy_history() {
    let mut db = store();
    let p = Policy::default();
    let mut s = snapshot();
    let key = db.create_runner(&s.project.id, "alice").unwrap();
    let r = db.runner(key["token"].as_str().unwrap()).unwrap().unwrap();
    let mut ids = Vec::new();
    for i in 0..2 {
        s.revision = i.to_string();
        db.enqueue_for(&s, "alice", &p).unwrap();
        let j = db.remote_claim(&r, &p).unwrap()["job"].clone();
        let id = j["id"].as_str().unwrap();
        db.finish(id, j["claim"].as_str().unwrap(), Ok(json!({})))
            .unwrap();
        ids.push(id.to_string());
    }
    db.save_view(&s.project.id, &json!({"job_id":ids[0]}))
        .unwrap();
    db.conn.execute("UPDATE jobs SET finished=0", []).unwrap();
    db.maintain(&p).unwrap();
    assert!(db.get(&s.project.id, &ids[0]).unwrap().is_some());
    assert!(db.get(&s.project.id, &ids[1]).unwrap().is_none());
    let count: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM job_policy", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}
async fn request(
    state: &crate::AppState,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    use tower::ServiceExt;
    let mut req = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost")
        .header("content-type", "application/json");
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    let response = crate::router::workspace_router(state.clone())
        .oneshot(req.body(axum::body::Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let raw = axum::body::to_bytes(response.into_body(), 40 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&raw).unwrap())
}
pub(crate) async fn state() -> crate::AppState {
    let dir = std::env::temp_dir().join(format!("runner-http-{}", super::store::unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = crate::AppState::new(
        crate::LibraryPaths::new(dir.join("library")),
        String::new(),
        std::sync::Arc::new(crate::ProjectDb::open(&dir.join("projects.db")).unwrap()),
    );
    let s = snapshot();
    state.project_db.upsert(&s.project).unwrap();
    state
        .projects
        .write()
        .await
        .insert(s.project.id.clone(), s.project);
    state
}
#[tokio::test]
async fn protocol_auth_build_check_finish_retry_and_permission_revocation() {
    let state = state().await;
    let base = "/api/v1/projects/thermal-test/analysis";
    let (code, key) = request(&state, "POST", &format!("{base}/runners"), None, json!({})).await;
    assert_eq!(code, StatusCode::OK, "{key}");
    let token = key["token"].as_str().unwrap();
    let route = "/api/v1/analysis/runner/claim";
    assert_eq!(
        request(&state, "POST", route, None, json!({"build":BUILD}))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&state, "POST", route, Some(token), json!({"build":"old"}))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, conditions) = request(
        &state,
        "GET",
        &format!("{base}/conditions"),
        None,
        json!(null),
    )
    .await;
    let s = snapshot();
    let (status,submitted)=request(&state,"POST",&format!("{base}/jobs"),None,json!({"expected_revision":conditions["revision"],"expected_fingerprint":conditions["fingerprint"],"extension":s.extension,"parameters":s.parameters})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{submitted}");
    let (_, claim) = request(&state, "POST", route, Some(token), json!({"build":BUILD})).await;
    let job = &claim["job"];
    let snapshot: super::types::Snapshot = serde_json::from_value(job["input"].clone()).unwrap();
    let result = super::types::run(&snapshot).unwrap();
    let payload = json!({"job":job["id"],"claim":job["claim"],"result":result,"metrics":{"wall_seconds":0.1}});
    let finish = "/api/v1/analysis/runner/finish";
    let (status, done) = request(&state, "POST", finish, Some(token), payload.clone()).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["accepted"], true);
    assert_eq!(
        request(&state, "POST", finish, Some(token), payload.clone())
            .await
            .1["accepted"],
        true
    );
    let mut different = payload;
    different["result"]["max_temperature_c"] = json!(900);
    assert_eq!(
        request(&state, "POST", finish, Some(token), different)
            .await
            .1["accepted"],
        false
    );
    // Project permissions are rechecked on every runner request, not just issuance.
    state.project_db.delete("thermal-test").unwrap();
    assert_eq!(
        request(&state, "POST", route, Some(token), json!({"build":BUILD}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}
#[tokio::test]
async fn disabled_mode_rejects_submissions_and_credentials_but_keeps_history() {
    let mut state = state().await;
    state.analysis_policy.mode = "disabled".into();
    let base = "/api/v1/projects/thermal-test/analysis";
    let (_, c) = request(
        &state,
        "GET",
        &format!("{base}/conditions"),
        None,
        json!(null),
    )
    .await;
    assert_eq!(c["execution"]["mode"], "disabled");
    let s = snapshot();
    let body = json!({"expected_revision":c["revision"],"expected_fingerprint":c["fingerprint"],"extension":s.extension,"parameters":s.parameters});
    assert_eq!(
        request(&state, "POST", &format!("{base}/jobs"), None, body)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        request(&state, "POST", &format!("{base}/runners"), None, json!({}))
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        request(&state, "GET", &format!("{base}/jobs"), None, json!(null))
            .await
            .0,
        StatusCode::OK
    );
}
#[tokio::test]
async fn native_pc_leaves_unsupported_extensions_queued() {
    let state = state().await;
    let mut db = Store::open(&state.analysis_dir).unwrap();
    let job = db
        .enqueue_for(
            &snapshot(),
            &state.workspace.account.id,
            &state.analysis_policy,
        )
        .unwrap();
    let key = db
        .create_runner("thermal-test", &state.workspace.account.id)
        .unwrap();
    let token = key["token"].as_str().unwrap();
    let route = "/api/v1/analysis/runner/claim";
    for extensions in [json!([]), json!(["dc-current-voltage"])] {
        let (code, claim) = request(
            &state,
            "POST",
            route,
            Some(token),
            json!({"build":BUILD,"extensions":extensions}),
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert!(claim["job"].is_null());
    }
    let claim = request(
        &state,
        "POST",
        route,
        Some(token),
        json!({"build":BUILD,"extensions":["thermal-steady-2d5"]}),
    )
    .await
    .1;
    assert_eq!(claim["job"]["id"], job["id"]);
}
