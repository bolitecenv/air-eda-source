use super::*;
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

fn state() -> AppState {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("air-eda-simruns-{suffix}"));
    let paths = crate::LibraryPaths::new(root.join("library"));
    paths.ensure_dirs().unwrap();
    AppState::new(
        paths,
        String::new(),
        Arc::new(crate::ProjectDb::open(&root.join("t.sqlite")).unwrap()),
    )
}

async fn with_project(state: &AppState, id: &str) {
    let mut p = core_rs::Project::new(id);
    p.id = id.into();
    state.projects.write().await.insert(id.into(), p);
}

async fn call(state: &AppState, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let app = crate::router::build_router().with_state(state.clone());
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(if method == "GET" {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4_000_000)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn request() -> Value {
    json!({
        "netlist": "* test\nV1 1 0 5\nR1 1 0 1k\n.op\n.end\n",
        "netlist_info": {"nodes": [{"node": "1", "net": "VCC"}], "elements": []},
        "analysis": {"kind": "operating_point"},
        "max_samples": 50,
        "timeout_s": 60
    })
}

const RUNS: &str = "/api/v1/projects/p/simulation/runs";

#[tokio::test]
async fn without_an_open_editor_the_run_is_refused_and_nothing_is_computed() {
    let state = state();
    with_project(&state, "p").await;
    let (status, body) = call(&state, "POST", RUNS, request()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "NO_EDITOR");
    assert!(state.simulation_runs.lock().unwrap().runs.is_empty());
    // Another user's editor of the project does not count.
    let other = EditorPresence::join(state.simulation_runs.clone(), "p", "someone-else");
    let (status, _) = call(&state, "POST", RUNS, request()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    drop(other);
}

#[tokio::test]
async fn the_users_editor_claims_the_run_and_returns_the_summary() {
    let state = state();
    with_project(&state, "p").await;
    let editor = EditorPresence::join(
        state.simulation_runs.clone(),
        "p",
        &state.workspace.account.id,
    );
    let mut announced = state.simulation_requests.subscribe();
    let (status, body) = call(&state, "POST", RUNS, request()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let run = body["run_id"].as_str().unwrap().to_owned();
    let (project, account, announced_run) = announced.try_recv().unwrap();
    assert_eq!(
        (project.as_str(), account.as_str(), announced_run.as_str()),
        ("p", state.workspace.account.id.as_str(), run.as_str())
    );

    let at = format!("{RUNS}/{run}");
    assert_eq!(
        call(&state, "GET", &at, Value::Null).await.1["status"],
        "waiting"
    );
    let (status, claimed) = call(&state, "POST", &format!("{at}/claim"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(claimed["request"]["netlist"], request()["netlist"]);
    assert_eq!(claimed["request"]["analysis"]["kind"], "operating_point");
    assert_eq!(claimed["timeout_s"], 60);
    // A second editor tab cannot take it too.
    let (status, _) = call(&state, "POST", &format!("{at}/claim"), Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        call(&state, "GET", &at, Value::Null).await.1["status"],
        "running"
    );

    let wrong = json!({"claim_token": "nope", "result": {"node_voltages": {}}});
    let (status, _) = call(&state, "POST", &format!("{at}/result"), wrong).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let summary = json!({"analysis": "operating_point", "node_voltages": {"VCC": 5.0}});
    let done = json!({"claim_token": claimed["claim_token"], "result": summary});
    let (status, _) = call(&state, "POST", &format!("{at}/result"), done.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let (_, finished) = call(&state, "GET", &at, Value::Null).await;
    assert_eq!(finished["status"], "completed");
    assert_eq!(finished["result"], summary);
    // A result is accepted once.
    let (status, _) = call(&state, "POST", &format!("{at}/result"), done).await;
    assert_eq!(status, StatusCode::CONFLICT);
    drop(editor);
}

#[tokio::test]
async fn another_user_can_neither_see_nor_take_a_run() {
    let state = state();
    with_project(&state, "p").await;
    let _editor = EditorPresence::join(
        state.simulation_runs.clone(),
        "p",
        &state.workspace.account.id,
    );
    let (_, body) = call(&state, "POST", RUNS, request()).await;
    let at = format!("{RUNS}/{}", body["run_id"].as_str().unwrap());
    let mut other = state.clone();
    other.workspace.account.id = "someone-else".into();
    assert_eq!(
        call(&other, "GET", &at, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&other, "POST", &format!("{at}/claim"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // Nor through another project's path.
    let elsewhere = at.replace("/projects/p/", "/projects/q/");
    assert_eq!(
        call(&state, "GET", &elsewhere, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn limits_expiry_and_a_closed_editor() {
    let state = state();
    with_project(&state, "p").await;
    let editor = EditorPresence::join(
        state.simulation_runs.clone(),
        "p",
        &state.workspace.account.id,
    );
    let mut bad = request();
    bad["timeout_s"] = json!(301);
    assert_eq!(
        call(&state, "POST", RUNS, bad).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let mut empty = request();
    empty["netlist"] = json!("");
    assert_eq!(
        call(&state, "POST", RUNS, empty).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let (_, first) = call(&state, "POST", RUNS, request()).await;
    let (_, second) = call(&state, "POST", RUNS, request()).await;
    assert!(second["run_id"].is_string());
    let (status, body) = call(&state, "POST", RUNS, request()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");

    // Unclaimed past the wait: failed, and its slot is free again.
    let first = first["run_id"].as_str().unwrap().to_owned();
    state
        .simulation_runs
        .lock()
        .unwrap()
        .runs
        .get_mut(&first)
        .unwrap()
        .created -= CLAIM_WAIT + Duration::from_secs(1);
    let (_, expired) = call(&state, "GET", &format!("{RUNS}/{first}"), Value::Null).await;
    assert_eq!(expired["status"], "failed");
    assert!(expired["error"]
        .as_str()
        .unwrap()
        .contains("no open editor"));
    assert_eq!(
        call(&state, "POST", RUNS, request()).await.0,
        StatusCode::ACCEPTED
    );

    // A claimed run whose editor never answers fails after its timeout.
    let second = second["run_id"].as_str().unwrap().to_owned();
    call(
        &state,
        "POST",
        &format!("{RUNS}/{second}/claim"),
        Value::Null,
    )
    .await;
    if let Status::Running { since, .. } = &mut state
        .simulation_runs
        .lock()
        .unwrap()
        .runs
        .get_mut(&second)
        .unwrap()
        .status
    {
        *since -= Duration::from_secs(60) + RESULT_GRACE + Duration::from_secs(1);
    }
    let (_, late) = call(&state, "GET", &format!("{RUNS}/{second}"), Value::Null).await;
    assert_eq!(late["status"], "failed");

    // An editor that stopped asking still counts for a moment, then not.
    drop(editor);
    state.simulation_runs.lock().unwrap().runs.clear();
    assert_eq!(
        call(&state, "POST", RUNS, request()).await.0,
        StatusCode::ACCEPTED
    );
    state.simulation_runs.lock().unwrap().runs.clear();
    age_editors(&state, EDITOR_GRACE + Duration::from_secs(1));
    assert_eq!(
        call(&state, "POST", RUNS, request()).await.0,
        StatusCode::CONFLICT
    );
}

fn age_editors(state: &AppState, by: Duration) {
    for editors in state.simulation_runs.lock().unwrap().editors.values_mut() {
        editors.seen -= by;
    }
}

#[tokio::test]
async fn an_editor_waiting_for_work_is_open_and_gets_the_run_at_once() {
    let state = state();
    with_project(&state, "p").await;
    // Nothing waiting: the editor's request ends empty after its wait.
    let started = std::time::Instant::now();
    let (status, body) = call(&state, "GET", &format!("{RUNS}?wait_s=1"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["runs"], json!([]));
    assert!(started.elapsed() >= Duration::from_millis(900));

    // While an editor's request is open, a run is accepted and handed to it
    // straight away rather than at the end of its wait.
    age_editors(&state, EDITOR_GRACE + Duration::from_secs(1));
    let waiter = {
        let state = state.clone();
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let reply = call(&state, "GET", &format!("{RUNS}?wait_s=25"), Value::Null).await;
            (reply, started.elapsed())
        })
    };
    let mut open = false;
    for _ in 0..200 {
        let waiting = {
            let runs = state.simulation_runs.lock().unwrap();
            runs.editors.values().any(|e| e.waiting > 0)
        };
        if waiting {
            open = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(open, "the editor's request never registered");
    let (status, started) = call(&state, "POST", RUNS, request()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let ((status, body), took) = waiter.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["runs"], json!([started["run_id"]]));
    assert!(took < Duration::from_secs(5), "{took:?}");

    // Asked again before claiming, the run is still listed; once claimed, not.
    let (_, again) = call(&state, "GET", &format!("{RUNS}?wait_s=0"), Value::Null).await;
    assert_eq!(again["runs"], json!([started["run_id"]]));
    let run = started["run_id"].as_str().unwrap();
    call(&state, "POST", &format!("{RUNS}/{run}/claim"), Value::Null).await;
    let (_, after) = call(&state, "GET", &format!("{RUNS}?wait_s=0"), Value::Null).await;
    assert_eq!(after["runs"], json!([]));
}

#[tokio::test]
async fn an_editor_is_not_given_another_users_or_projects_runs() {
    let state = state();
    with_project(&state, "p").await;
    with_project(&state, "q").await;
    let _editor = EditorPresence::join(
        state.simulation_runs.clone(),
        "p",
        &state.workspace.account.id,
    );
    let (_, mine) = call(&state, "POST", RUNS, request()).await;
    assert!(mine["run_id"].is_string());

    let mut other = state.clone();
    other.workspace.account.id = "someone-else".into();
    let (_, theirs) = call(&other, "GET", &format!("{RUNS}?wait_s=0"), Value::Null).await;
    assert_eq!(theirs["runs"], json!([]));
    let elsewhere = RUNS.replace("/projects/p/", "/projects/q/");
    let (_, there) = call(&state, "GET", &format!("{elsewhere}?wait_s=0"), Value::Null).await;
    assert_eq!(there["runs"], json!([]));
    let (status, _) = call(
        &state,
        "GET",
        "/api/v1/projects/missing/simulation/runs?wait_s=0",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
