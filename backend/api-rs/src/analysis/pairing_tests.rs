use super::{policy::BUILD, store::Store};
use crate::AppState;
use axum::http::StatusCode;
use serde_json::{json, Value};
use tower::ServiceExt;
async fn req(
    s: &AppState,
    method: &str,
    path: &str,
    body: Value,
    origin: Option<&str>,
    bearer: bool,
) -> (StatusCode, Value) {
    let mut b = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost")
        .header("content-type", "application/json");
    if let Some(o) = origin {
        b = b.header("origin", o);
    }
    if bearer {
        b = b.header("authorization", "Bearer not-a-browser");
    }
    let r = crate::router::workspace_router(s.clone())
        .oneshot(b.body(axum::body::Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
#[tokio::test]
async fn pairing_requires_browser_approval_and_consumes_device_secret_once() {
    let s = super::runner_tests::state().await;
    let (code, pair) = req(
        &s,
        "POST",
        "/api/v1/analysis/pc/start",
        json!({"project_id":"thermal-test","build":BUILD}),
        None,
        false,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert!(pair.get("token").is_none());
    let poll = json!({"device_code":pair["device_code"]});
    assert_eq!(
        req(
            &s,
            "POST",
            "/api/v1/analysis/pc/poll",
            poll.clone(),
            None,
            false
        )
        .await
        .1["status"],
        "pending"
    );
    let path = format!(
        "/api/v1/projects/thermal-test/analysis/pc-pair/{}",
        pair["pair_id"].as_str().unwrap()
    );
    assert_eq!(
        req(
            &s,
            "POST",
            &path,
            json!({"allow":true}),
            Some("https://evil.example"),
            false
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let origin = url::Url::parse(pair["verification_uri"].as_str().unwrap())
        .unwrap()
        .origin()
        .ascii_serialization();
    assert_eq!(
        req(
            &s,
            "POST",
            &path,
            json!({"allow":true}),
            Some(&origin),
            true
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        req(
            &s,
            "POST",
            &path,
            json!({"allow":true}),
            Some(&origin),
            false
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        req(
            &s,
            "POST",
            &path,
            json!({"allow":true}),
            Some(&origin),
            false
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (code, approved) = req(
        &s,
        "POST",
        "/api/v1/analysis/pc/poll",
        poll.clone(),
        None,
        false,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(approved["config"]["project_id"], "thermal-test");
    assert_eq!(approved["config"]["token"].as_str().unwrap().len(), 64);
    assert_eq!(
        req(&s, "POST", "/api/v1/analysis/pc/poll", poll, None, false)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let store = Store::open(&s.analysis_dir).unwrap();
    assert_eq!(
        store
            .conn
            .query_row("select count(*) from runners", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[tokio::test]
async fn expired_or_revoked_permissions_cannot_finish_pairing() {
    let s = super::runner_tests::state().await;
    assert_eq!(
        req(
            &s,
            "POST",
            "/api/v1/analysis/pc/start",
            json!({"project_id":"thermal-test","build":"old"}),
            None,
            false
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let pair = req(
        &s,
        "POST",
        "/api/v1/analysis/pc/start",
        json!({"project_id":"thermal-test","build":BUILD}),
        None,
        false,
    )
    .await
    .1;
    let store = Store::open(&s.analysis_dir).unwrap();
    store
        .conn
        .execute("UPDATE pc_pairings SET owner='outsider'", [])
        .unwrap();
    assert_eq!(
        req(
            &s,
            "POST",
            "/api/v1/analysis/pc/poll",
            json!({"device_code":pair["device_code"]}),
            None,
            false
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    store
        .conn
        .execute("UPDATE pc_pairings SET expires=0", [])
        .unwrap();
    assert_eq!(
        req(
            &s,
            "POST",
            "/api/v1/analysis/pc/poll",
            json!({"device_code":pair["device_code"]}),
            None,
            false
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
}
