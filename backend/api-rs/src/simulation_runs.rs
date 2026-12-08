//! Circuit simulations an agent asks for, computed in the user's open editor.
//!
//! The server never runs the simulator. A hosted MCP server posts the netlist it
//! built here. The requesting user's editor of that project keeps one request
//! waiting for work (`GET .../simulation/runs`, answered at once when a run
//! arrives and otherwise after about 25 s), claims the run, simulates it in
//! the browser with the same circuit simulator WebAssembly as the editor's Simulate, and
//! posts back the summary. The MCP server polls for it. A run is refused at
//! once when that user has no editor of the project waiting. Runs are kept in
//! memory only.
//!
//! The editor asks rather than being told over the project event stream:
//! the production web server holds a stream's response back, so a stream can
//! be open on the server while nothing reaches the browser. An ordinary
//! request that ends is delivered.
use crate::auth::State;
use crate::AppState;
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The longest an editor's request for work is held open. Below common
/// proxy read timeouts.
const MAX_WAIT: Duration = Duration::from_secs(25);
/// An editor still counts as open this long after its last request for work
/// ended, covering the moment before it asks again.
const EDITOR_GRACE: Duration = Duration::from_secs(15);
/// How long a run may wait for an editor to claim it.
const CLAIM_WAIT: Duration = Duration::from_secs(20);
/// Time an editor gets beyond the run's own timeout to post its result.
const RESULT_GRACE: Duration = Duration::from_secs(30);
/// How long a finished run stays readable.
const KEEP_FINISHED: Duration = Duration::from_secs(600);
const MAX_ACTIVE_PER_ACCOUNT: usize = 2;
const MAX_RUNS: usize = 256;
const MAX_TIMEOUT_S: u64 = 300;
/// Netlist plus its node and element tables.
pub(crate) const REQUEST_BYTES: usize = 4 * 1024 * 1024;
/// The summary an editor posts back (the editor refuses above 8 MiB).
pub(crate) const RESULT_BYTES: usize = 9 * 1024 * 1024;

enum Status {
    Waiting,
    Running { token: String, since: Instant },
    Done(Value),
    Failed(String),
}

struct Run {
    project: String,
    account: String,
    request: Value,
    timeout: Duration,
    created: Instant,
    finished: Option<Instant>,
    status: Status,
}

impl Run {
    fn finish(&mut self, status: Status) {
        self.status = status;
        self.finished = Some(Instant::now());
    }
    fn active(&self) -> bool {
        matches!(self.status, Status::Waiting | Status::Running { .. })
    }
}

/// One user's editors of one project: requests for work now open, and when
/// the last one was seen.
struct Editors {
    waiting: usize,
    seen: Instant,
}

/// Runs, and which users have an editor of which project open.
#[derive(Default)]
pub(crate) struct SimulationRuns {
    runs: HashMap<String, Run>,
    editors: HashMap<(String, String), Editors>,
}

impl SimulationRuns {
    /// Expire runs nobody claimed or answered, and forget old ones.
    fn sweep(&mut self) {
        let now = Instant::now();
        for run in self.runs.values_mut() {
            match &run.status {
                Status::Waiting if now.duration_since(run.created) > CLAIM_WAIT => {
                    run.finish(Status::Failed(format!(
                        "no open editor of this project picked the run up within {} s",
                        CLAIM_WAIT.as_secs()
                    )))
                }
                Status::Running { since, .. }
                    if now.duration_since(*since) > run.timeout + RESULT_GRACE =>
                {
                    run.finish(Status::Failed(
                        "the editor did not return a result in time (closed or stopped?)".into(),
                    ))
                }
                _ => {}
            }
        }
        self.runs.retain(|_, run| {
            run.finished
                .is_none_or(|t| now.duration_since(t) < KEEP_FINISHED)
        });
        self.editors
            .retain(|_, e| e.waiting > 0 || now.duration_since(e.seen) < EDITOR_GRACE);
    }

    fn editor_open(&self, project: &str, account: &str) -> bool {
        self.editors
            .get(&(project.to_owned(), account.to_owned()))
            .is_some_and(|e| e.waiting > 0 || e.seen.elapsed() < EDITOR_GRACE)
    }

    /// This user's runs of this project that no editor has taken yet, oldest
    /// first.
    fn waiting_for(&self, project: &str, account: &str) -> Vec<String> {
        let mut waiting: Vec<_> = self
            .runs
            .iter()
            .filter(|(_, r)| {
                r.project == project && r.account == account && matches!(r.status, Status::Waiting)
            })
            .map(|(id, r)| (r.created, id.clone()))
            .collect();
        waiting.sort();
        waiting.into_iter().map(|(_, id)| id).collect()
    }
}

/// Counts one editor's open request for work while it lives; when it ends,
/// the editor stays counted for [`EDITOR_GRACE`].
pub(crate) struct EditorPresence {
    runs: Arc<Mutex<SimulationRuns>>,
    key: (String, String),
}

impl EditorPresence {
    pub(crate) fn join(runs: Arc<Mutex<SimulationRuns>>, project: &str, account: &str) -> Self {
        let key = (project.to_owned(), account.to_owned());
        {
            let mut guard = runs.lock().unwrap();
            let editors = guard.editors.entry(key.clone()).or_insert(Editors {
                waiting: 0,
                seen: Instant::now(),
            });
            editors.waiting += 1;
            editors.seen = Instant::now();
        }
        Self { runs, key }
    }
}

impl Drop for EditorPresence {
    fn drop(&mut self) {
        let mut runs = self.runs.lock().unwrap();
        if let Some(editors) = runs.editors.get_mut(&self.key) {
            editors.waiting = editors.waiting.saturating_sub(1);
            editors.seen = Instant::now();
        }
    }
}

fn error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (status, Json(json!({"error": message.into(), "code": code}))).into_response()
}

fn token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("system random source");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Deserialize)]
pub(crate) struct StartRun {
    /// What the editor needs: `netlist`, `netlist_info` (nodes, elements),
    /// `analysis`, `nets`, `max_samples`. Passed to the editor as given.
    #[serde(flatten)]
    request: serde_json::Map<String, Value>,
    timeout_s: u64,
}

pub(crate) async fn start(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<StartRun>,
) -> Response {
    if !state.projects.read().await.contains_key(&id) {
        return error(StatusCode::NOT_FOUND, "NOT_FOUND", "project not found");
    }
    if !body
        .request
        .get("netlist")
        .is_some_and(|n| n.as_str().is_some_and(|s| !s.is_empty()))
    {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID",
            "netlist is required",
        );
    }
    if !(1..=MAX_TIMEOUT_S).contains(&body.timeout_s) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID",
            format!("timeout_s must be 1..={MAX_TIMEOUT_S}"),
        );
    }
    let account = state.workspace.account.id.clone();
    let run_id = token();
    {
        let mut runs = state.simulation_runs.lock().unwrap();
        runs.sweep();
        if !runs.editor_open(&id, &account) {
            return error(
                StatusCode::CONFLICT,
                "NO_EDITOR",
                "Circuit simulations run in the AIR-eda web editor, not on the server. Open this project in the web editor (signed in as the same user, with automatic update sync on), keep the tab open, and retry.",
            );
        }
        let active = runs
            .runs
            .values()
            .filter(|r| r.account == account && r.active())
            .count();
        if active >= MAX_ACTIVE_PER_ACCOUNT {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                "BUSY",
                format!("{active} simulations are already waiting or running for this user; wait for them to finish"),
            );
        }
        if runs.runs.len() >= MAX_RUNS {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "BUSY",
                "too many simulation runs are being kept; retry shortly",
            );
        }
        runs.runs.insert(
            run_id.clone(),
            Run {
                project: id.clone(),
                account: account.clone(),
                request: Value::Object(body.request),
                timeout: Duration::from_secs(body.timeout_s),
                created: Instant::now(),
                finished: None,
                status: Status::Waiting,
            },
        );
    }
    let _ = state
        .simulation_requests
        .send((id, account, run_id.clone()));
    (
        StatusCode::ACCEPTED,
        Json(json!({"run_id": run_id, "status": "waiting"})),
    )
        .into_response()
}

#[derive(Deserialize)]
pub(crate) struct Wait {
    /// Seconds to hold the request open when nothing is waiting (at most 25).
    wait_s: Option<u64>,
}

/// An open editor asking for work: this user's waiting runs of this project,
/// answered as soon as there is one, or an empty list after `wait_s`. While
/// the request is open, and briefly after, the editor counts as open.
pub(crate) async fn waiting(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(wait): Query<Wait>,
) -> Response {
    if !state.projects.read().await.contains_key(&id) {
        return error(StatusCode::NOT_FOUND, "NOT_FOUND", "project not found");
    }
    let account = state.workspace.account.id.clone();
    // Listen before looking, so a run started in between is not missed.
    let mut announced = state.simulation_requests.subscribe();
    let _presence = EditorPresence::join(state.simulation_runs.clone(), &id, &account);
    let pending = || {
        let mut runs = state.simulation_runs.lock().unwrap();
        runs.sweep();
        runs.waiting_for(&id, &account)
    };
    let now = pending();
    if !now.is_empty() {
        return Json(json!({ "runs": now })).into_response();
    }
    let hold = Duration::from_secs(wait.wait_s.unwrap_or(MAX_WAIT.as_secs())).min(MAX_WAIT);
    let deadline = tokio::time::Instant::now() + hold;
    loop {
        match tokio::time::timeout_at(deadline, announced.recv()).await {
            Ok(Ok((project, user, _))) if project == id && user == account => break,
            Ok(Ok(_)) => continue,
            // Lagged: read the table instead. Closed or timed out: answer.
            Ok(Err(_)) | Err(_) => break,
        }
    }
    Json(json!({ "runs": pending() })).into_response()
}

/// Look a run up for its own user and project, after expiring old ones.
fn with_run<T>(
    state: &AppState,
    id: &str,
    run_id: &str,
    f: impl FnOnce(&mut Run) -> T,
) -> Option<T> {
    let mut runs = state.simulation_runs.lock().unwrap();
    runs.sweep();
    let run = runs.runs.get_mut(run_id)?;
    (run.project == id && run.account == state.workspace.account.id).then(|| f(run))
}

pub(crate) async fn status(
    Path((id, run_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    let found = with_run(&state, &id, &run_id, |run| match &run.status {
        Status::Waiting => json!({"status": "waiting"}),
        Status::Running { .. } => json!({"status": "running"}),
        Status::Done(result) => json!({"status": "completed", "result": result}),
        Status::Failed(message) => json!({"status": "failed", "error": message}),
    });
    match found {
        Some(body) => Json(body).into_response(),
        None => error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "simulation run not found",
        ),
    }
}

pub(crate) async fn claim(
    Path((id, run_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    let found = with_run(&state, &id, &run_id, |run| {
        if !matches!(run.status, Status::Waiting) {
            return None;
        }
        let claim = token();
        run.status = Status::Running {
            token: claim.clone(),
            since: Instant::now(),
        };
        Some(json!({
            "claim_token": claim,
            "timeout_s": run.timeout.as_secs(),
            "request": run.request,
        }))
    });
    match found {
        Some(Some(body)) => Json(body).into_response(),
        Some(None) => error(
            StatusCode::CONFLICT,
            "CLAIMED",
            "the run was already taken by another editor or has ended",
        ),
        None => error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "simulation run not found",
        ),
    }
}

#[derive(Deserialize)]
pub(crate) struct Finish {
    claim_token: String,
    result: Option<Value>,
    error: Option<String>,
}

pub(crate) async fn finish(
    Path((id, run_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(body): Json<Finish>,
) -> Response {
    let found = with_run(&state, &id, &run_id, |run| {
        let Status::Running { token, .. } = &run.status else {
            return false;
        };
        if *token != body.claim_token {
            return false;
        }
        run.finish(match (body.result, body.error) {
            (Some(result), None) => Status::Done(result),
            (_, Some(message)) => Status::Failed(message.chars().take(2000).collect()),
            (None, None) => {
                Status::Failed("the editor returned neither a result nor an error".into())
            }
        });
        true
    });
    match found {
        Some(true) => Json(json!({"accepted": true})).into_response(),
        Some(false) => error(
            StatusCode::CONFLICT,
            "NOT_CLAIMED",
            "this editor does not hold the run, or it has already ended",
        ),
        None => error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "simulation run not found",
        ),
    }
}

#[cfg(test)]
#[path = "simulation_runs/tests.rs"]
mod tests;
