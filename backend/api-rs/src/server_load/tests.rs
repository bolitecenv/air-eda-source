use super::*;
use axum::{body::Body, routing::post, Extension, Router};
use std::sync::atomic::AtomicBool;
use tokio::sync::{oneshot, Notify};
use tower::ServiceExt;

fn state(slots: usize) -> AppState {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("air-eda-load-{suffix}"));
    let paths = crate::LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    let mut state = AppState::new(
        paths,
        String::new(),
        Arc::new(crate::ProjectDb::open(&root.join("t.sqlite")).unwrap()),
    );
    state.server_load = Arc::new(ServerLoad::new(slots));
    state
}

fn post_to(path: &str) -> Request {
    Request::builder()
        .method("POST")
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

#[test]
fn only_searches_take_a_slot() {
    for path in [
        "/api/v1/projects/p/autoroute",
        "/api/v1/projects/p/fix-shorts",
        "/api/v1/projects/p/board/auto-place",
        "/api/v1/projects/p/board/bga-fanout-plan",
        "/api/v1/projects/p/board/pour/neck-repair-preview",
        "/api/v1/projects/p/board/pour/island-stitch-preview",
        "/api/v1/projects/p/autoroute/match-lengths",
    ] {
        assert!(is_search(&Method::POST, path), "{path}");
    }
    for (method, path) in [
        (Method::GET, "/api/v1/projects/p/autoroute/progress"),
        (Method::POST, "/api/v1/projects/p/autoroute/cancel"),
        (Method::POST, "/api/v1/projects/p/board/changeset-preview"),
        (Method::GET, "/api/v1/projects/p/board/design-check"),
        (Method::POST, "/api/v1/projects/p/board/compute/validate"),
        (Method::GET, "/api/v1/projects/p/autoroute"),
        (
            Method::POST,
            "/api/v1/projects/p/autoroute/length-tune/commit",
        ),
        (Method::POST, "/api/v1/projects/autoroute"),
    ] {
        assert!(!is_search(&method, path), "{method} {path}");
    }
}

#[test]
fn only_the_editor_wait_is_exempt_from_request_tracking() {
    assert!(is_editor_wait(
        &Method::GET,
        "/api/v1/projects/p/simulation/runs"
    ));
    for (method, path) in [
        (Method::POST, "/api/v1/projects/p/simulation/runs"),
        (Method::GET, "/api/v1/projects/p/simulation/runs/abc"),
        (Method::GET, "/api/v1/projects/p/simulation"),
        (Method::GET, "/api/v1/projects/simulation/runs"),
    ] {
        assert!(!is_editor_wait(&method, path), "{method} {path}");
    }
}

/// A search route that waits until released, and a check route beside it.
fn app(state: AppState, gate: Arc<Notify>) -> Router {
    Router::new()
        .route(
            "/api/v1/projects/:id/autoroute",
            post(move || {
                let gate = gate.clone();
                async move {
                    gate.notified().await;
                    "routed"
                }
            }),
        )
        .route(
            "/api/v1/projects/:id/board/changeset-preview",
            post(|| async { "checked" }),
        )
        .layer(axum::middleware::from_fn_with_state(state.clone(), track))
        .with_state(state)
}

#[tokio::test]
async fn a_full_server_refuses_searches_but_never_checks() {
    let state = state(1);
    let gate = Arc::new(Notify::new());
    let app = app(state.clone(), gate.clone());
    let first = tokio::spawn(app.clone().oneshot(post_to("/api/v1/projects/a/autoroute")));
    while state.server_load.describe().is_empty() {
        tokio::task::yield_now().await;
    }
    let refused = app
        .clone()
        .oneshot(post_to("/api/v1/projects/b/autoroute"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()[header::RETRY_AFTER], "30");
    let body = axum::body::to_bytes(refused.into_body(), 10_000)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["code"], "COMPUTE_BUSY");
    // The refusal names no other user's project.
    assert!(!body.to_string().contains("/projects/a"));

    let check = app
        .clone()
        .oneshot(post_to("/api/v1/projects/b/board/changeset-preview"))
        .await
        .unwrap();
    assert_eq!(check.status(), StatusCode::OK);

    let running = state.server_load.describe();
    assert_eq!(running.len(), 1);
    assert!(running[0].starts_with("search POST /api/v1/projects/a/autoroute"));

    gate.notify_one();
    assert_eq!(first.await.unwrap().unwrap().status(), StatusCode::OK);
    assert!(state.server_load.describe().is_empty());
    gate.notify_one();
    let again = app
        .oneshot(post_to("/api/v1/projects/b/autoroute"))
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_search_that_outlives_its_response_keeps_its_slot() {
    let state = state(1);
    let (release, released) = oneshot::channel::<()>();
    let released = Arc::new(Mutex::new(Some(released)));
    let app = Router::new()
        .route(
            "/api/v1/projects/:id/autoroute",
            post(move |Extension(admission): Extension<SearchAdmission>| {
                let released = released.clone();
                async move {
                    let held = admission.take();
                    let wait = released.lock().unwrap().take().unwrap();
                    tokio::spawn(async move {
                        let _held = held;
                        let _ = wait.await;
                    });
                    StatusCode::ACCEPTED
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(state.clone(), track))
        .with_state(state.clone());
    let started = app
        .clone()
        .oneshot(post_to("/api/v1/projects/a/autoroute"))
        .await
        .unwrap();
    assert_eq!(started.status(), StatusCode::ACCEPTED);
    assert_eq!(state.server_load.describe().len(), 1);
    let refused = app
        .clone()
        .oneshot(post_to("/api/v1/projects/b/autoroute"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    release.send(()).unwrap();
    while !state.server_load.describe().is_empty() {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn no_slots_means_no_limit() {
    let state = state(0);
    let gate = Arc::new(Notify::new());
    let app = app(state.clone(), gate.clone());
    let a = tokio::spawn(app.clone().oneshot(post_to("/api/v1/projects/a/autoroute")));
    let b = tokio::spawn(app.clone().oneshot(post_to("/api/v1/projects/b/autoroute")));
    while state.server_load.describe().len() < 2 {
        tokio::task::yield_now().await;
    }
    gate.notify_waiters();
    assert_eq!(a.await.unwrap().unwrap().status(), StatusCode::OK);
    assert_eq!(b.await.unwrap().unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn cancelling_one_project_leaves_another_running() {
    let state = state(0);
    let a = Arc::new(AtomicBool::new(false));
    let b = Arc::new(AtomicBool::new(false));
    {
        let mut flags = state.autoroute_cancel.lock().unwrap();
        flags.insert("a".into(), a.clone());
        flags.insert("b".into(), b.clone());
    }
    let app = crate::router::build_router().with_state(state);
    let response = app
        .oneshot(post_to("/api/v1/projects/a/autoroute/cancel"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(a.load(Ordering::SeqCst));
    assert!(!b.load(Ordering::SeqCst));
}

#[test]
fn the_process_reports_its_cpu_time() {
    let before = cpu_seconds();
    let mut x = 0u64;
    for i in 0..20_000_000u64 {
        x = x.wrapping_mul(31).wrapping_add(i);
    }
    std::hint::black_box(x);
    assert!(cpu_seconds() > before);
}
