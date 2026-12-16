//! Local MCP coordination. Leases prevent accidental cross-project edits, not
//! authentication. GUI edits are still possible and invalidate old previews.
use crate::{preview_candidates, AppState};
use axum::{
    extract::{Path, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, RequestExt, Router,
};
use core_rs::{ChangeSet, ChangeSetOperation as Op, Project};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
type Writer = tokio::sync::Mutex<()>;
type Failure = (StatusCode, Json<Value>);
fn conflict(reason: impl ToString) -> Failure {
    (
        StatusCode::CONFLICT,
        Json(json!({"error":reason.to_string()})),
    )
}
#[derive(Default, Clone)]
struct Registry {
    writers: Arc<Mutex<HashMap<String, Weak<Writer>>>>,
    leases: Arc<Mutex<HashMap<String, Lease>>>,
}
const TTL: Duration = Duration::from_secs(120);
impl Registry {
    fn writer(&self, id: &str) -> Arc<Writer> {
        let mut map = self.writers.lock().unwrap();
        map.retain(|_, v| v.strong_count() > 0);
        if let Some(w) = map.get(id).and_then(Weak::upgrade) {
            return w;
        }
        let w = Arc::new(Writer::new(()));
        map.insert(id.to_owned(), Arc::downgrade(&w));
        w
    }
    fn active(&self) -> std::sync::MutexGuard<'_, HashMap<String, Lease>> {
        let mut map = self.leases.lock().unwrap();
        map.retain(|_, l| l.busy > 0 || l.seen.elapsed() < TTL);
        map
    }
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Scope {
    #[serde(default)]
    nets: BTreeSet<String>,
    #[serde(default)]
    area: Option<[f64; 4]>,
}
impl Scope {
    fn shared(&self) -> bool {
        !self.nets.is_empty() || self.area.is_some()
    }
    fn overlaps(&self, other: &Self) -> bool {
        if !self.nets.is_empty() && !other.nets.is_empty() && self.nets.is_disjoint(&other.nets) {
            return false;
        }
        match (self.area, other.area) {
            (Some([a, b, c, d]), Some([x, y, u, v])) => a < u && x < c && b < v && y < d,
            _ => true,
        }
    }
    fn validate(&self, project: &Project, ops: &[Op]) -> Result<(), Failure> {
        if !self.shared() || ops.is_empty() || ops.len() > 1024 {
            return Err(conflict(
                "Expected a scoped assignment and 1–1024 additions",
            ));
        }
        let mut ids: BTreeSet<&str> = project
            .board
            .traces
            .iter()
            .map(|t| t.id.as_str())
            .chain(project.board.vias.iter().map(|v| v.id.as_str()))
            .collect();
        for op in ops {
            let (id, net, width, ends) =
                match op {
                    Op::AddTrace { trace: t } if t.bulge == 0.0 => {
                        (&t.id, &t.net_name, t.width, [(t.x1, t.y1), (t.x2, t.y2)])
                    }
                    Op::AddVia { via: v }
                        if v.stack.is_none() && v.drill > 0.0 && v.drill < v.diameter =>
                    {
                        (&v.id, &v.net_name, v.diameter, [(v.x, v.y); 2])
                    }
                    _ => return Err(conflict(
                        "Scoped changes permit only new straight copper traces and through vias",
                    )),
                };
            if id.trim().is_empty() || !ids.insert(id) || width <= 0.0 {
                return Err(conflict("Duplicate or invalid copper ID or width"));
            }
            let Some(net) = net.as_deref().filter(|n| !n.trim().is_empty()) else {
                return Err(conflict("A named net is required"));
            };
            if !self.nets.is_empty() && !self.nets.contains(net) {
                return Err(conflict("Net outside assignment"));
            }
            if !known_net(project, net) {
                return Err(conflict("Unknown net"));
            }
            if let Some([left, top, right, bottom]) = self.area {
                let r = width / 2.;
                if ends
                    .iter()
                    .any(|(x, y)| x - r < left || x + r > right || y - r < top || y + r > bottom)
                {
                    return Err(conflict("Copper extends outside assigned rectangle"));
                }
            }
        }
        Ok(())
    }
}
fn known_net(p: &Project, n: &str) -> bool {
    p.schematic.nets.iter().any(|net| net.name == n)
        || p.board
            .traces
            .iter()
            .any(|t| t.net_name.as_deref() == Some(n))
        || p.board
            .vias
            .iter()
            .any(|v| v.net_name.as_deref() == Some(n))
}
struct Lease {
    project: String,
    agent: String,
    scope: Scope,
    seen: Instant,
    busy: usize,
    last: String,
    candidate: Option<String>,
}
#[derive(Clone)]
struct Session(String);
struct Activity(Registry, String);
impl Drop for Activity {
    fn drop(&mut self) {
        if let Some(l) = self.0.active().get_mut(&self.1) {
            l.busy -= 1;
            l.seen = Instant::now();
        }
    }
}
pub(super) fn mount(router: Router<AppState>) -> Router<AppState> {
    let registry = Registry::default();
    router
        .route("/api/v1/agent-sessions", get(status))
        .route("/api/v1/projects/:id/agents/bind", post(bind))
        .route("/api/v1/projects/:id/agents/ping", post(ping))
        .route("/api/v1/projects/:id/agents/release", post(release))
        .route("/api/v1/projects/:id/agents/preview", post(preview))
        .route("/api/v1/projects/:id/agents/merge", post(merge))
        .layer(axum::middleware::from_fn_with_state(
            registry.clone(),
            guard,
        ))
        .layer(Extension(registry))
}

async fn guard(State(reg): State<Registry>, mut req: Request, next: Next) -> Response {
    let session = req
        .headers()
        .get("x-air-session")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let path = req.uri().path().to_owned();
    let Some(rest) = path.strip_prefix("/api/v1/projects/") else {
        return next.run(req).await;
    };
    let Ok(Path(params)) = req.extract_parts::<Path<HashMap<String, String>>>().await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(id) = params.get("id") else {
        return next.run(req).await;
    };
    let tail = rest.split_once('/').map_or("", |v| v.1);
    let write = req.method() != Method::GET && req.method() != Method::HEAD;
    let agent_route = tail.starts_with("agents/");
    let _lock = if write && !matches!(tail, "agents/ping" | "agents/preview" | "autoroute/cancel") {
        Some(reg.writer(id).lock_owned().await)
    } else {
        None
    };
    let mut _activity = None;
    if let Some(key) = session {
        if key.is_empty() || key.len() > 96 {
            return StatusCode::BAD_REQUEST.into_response();
        }
        if tail != "agents/bind" {
            let mut map = reg.active();
            let Some(l) = map.get_mut(&key) else {
                return conflict("Agent assignment expired. Reconnect and bind again")
                    .into_response();
            };
            if l.project != *id || l.scope.shared() && write && !agent_route {
                return conflict("Operation outside agent assignment").into_response();
            }
            l.seen = Instant::now();
            if tail != "agents/ping" && tail != "agents/release" {
                l.busy += 1;
                l.last = format!("{} {}", req.method(), tail);
                _activity = Some(Activity(reg.clone(), key.clone()));
            }
        }
        req.extensions_mut().insert(Session(key));
    } else if agent_route {
        return StatusCode::BAD_REQUEST.into_response();
    } else if write
        && (req.headers().contains_key("x-air-mcp")
            || req
                .headers()
                .get("x-air-eda-source")
                .is_some_and(|v| v == "ai"))
        && reg.active().values().any(|l| l.project == *id)
    {
        return conflict("This project is reserved. Bind an available scope first").into_response();
    }
    next.run(req).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bind {
    agent: String,
    scope: Scope,
}
async fn bind(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Extension(reg): Extension<Registry>,
    Extension(Session(key)): Extension<Session>,
    Json(Bind { agent, scope }): Json<Bind>,
) -> Result<Json<Value>, Failure> {
    let projects = state.projects.read().await;
    let p = projects
        .get(&id)
        .ok_or_else(|| conflict("Project not found"))?;
    if agent.trim().is_empty()
        || agent.len() > 128
        || scope.area.is_some_and(|[l, t, r, b]| l >= r || t >= b)
        || scope
            .nets
            .iter()
            .any(|n| n.trim().is_empty() || !known_net(p, n))
    {
        return Err(conflict("Invalid agent, rectangle or unknown net"));
    }
    if state
        .autoroute_progress
        .lock()
        .unwrap()
        .get(&id)
        .is_some_and(|p| p.running)
    {
        return Err(conflict(
            "Wait until the routing job finishes before claiming this board",
        ));
    }
    let revision = crate::project_revision(p);
    let mut map = reg.active();
    if let Some(l) = map.get(&key) {
        if l.project != id || l.agent != agent || l.scope != scope {
            return Err(conflict("Session already assigned"));
        }
    } else {
        if map.len() >= 256
            || map
                .values()
                .any(|l| l.project == id && l.scope.overlaps(&scope))
        {
            return Err(conflict("Project, net or region already assigned"));
        }
        map.insert(
            key,
            Lease {
                project: id.clone(),
                agent: agent.clone(),
                scope: scope.clone(),
                seen: Instant::now(),
                busy: 0,
                last: "".into(),
                candidate: None,
            },
        );
    }
    Ok(Json(
        json!({"project_id":id,"agent":agent,"scope":scope,"revision":revision.to_string(),"ttl_seconds":TTL.as_secs()}),
    ))
}
async fn ping() -> StatusCode {
    StatusCode::NO_CONTENT
}
async fn release(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Extension(reg): Extension<Registry>,
    Extension(Session(key)): Extension<Session>,
) -> Result<Json<Value>, Failure> {
    let routing = state
        .autoroute_progress
        .lock()
        .unwrap()
        .get(&id)
        .is_some_and(|p| p.running);
    let mut map = reg.active();
    if map.get(&key).is_some_and(|l| l.busy > 0) || routing {
        return Err(conflict("Session busy"));
    }
    map.remove(&key);
    Ok(Json(json!({"released":true})))
}
async fn status(State(state): State<AppState>, Extension(reg): Extension<Registry>) -> Json<Value> {
    let progress = state.autoroute_progress.lock().unwrap();
    let rows: Vec<_> = reg
        .active()
        .iter()
        .map(|(key, l)| {
            let routing = progress.get(&l.project).is_some_and(|v| v.running);
            json!({
                "session": &crate::project_archive::hash(key.as_bytes())[..12],
                "agent": l.agent, "project_id": l.project, "scope": l.scope,
                "busy": l.busy > 0 || routing, "last": if routing { "A*" } else { &l.last },
                "age_seconds": l.seen.elapsed().as_secs()
            })
        })
        .collect();
    Json(json!({"sessions":rows,"compute":state.server_load.capacity()}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    operations: Vec<Op>,
    base_revision: String,
}
async fn preview(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Extension(reg): Extension<Registry>,
    Extension(Session(key)): Extension<Session>,
    admission: Option<Extension<crate::server_load::SearchAdmission>>,
    Json(input): Json<Proposal>,
) -> Result<Json<Value>, Failure> {
    let (scope, agent) = {
        let mut map = reg.active();
        let l = map
            .get_mut(&key)
            .ok_or_else(|| conflict("Expired session"))?;
        l.candidate = None;
        (l.scope.clone(), l.agent.clone())
    };
    let snapshot = state
        .projects
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or_else(|| conflict("Missing project"))?;
    scope.validate(&snapshot, &input.operations)?;
    let library = state.project_footprints(&snapshot).await;
    let slot = admission.and_then(|a| a.take());
    let root = state.paths.root.clone();
    let (mut response, project, change, fingerprint) = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let change = ChangeSet {
            id: format!(
                "agent-{}",
                crate::project_archive::hash(&serde_json::to_vec(&input.operations).unwrap())
            ),
            operations: input.operations,
            author: agent,
            rationale: Some("Scoped routing proposal".into()),
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .to_string(),
        };
        let fingerprint = preview_candidates::geometry_fingerprint(&snapshot, &change, &library)?;
        let response = crate::projects::preview_board_changeset_for_project(
            &snapshot, &library, &root, &change,
        )?;
        Ok::<_, String>((response, snapshot, change, fingerprint))
    })
    .await
    .map_err(|_| conflict("Preview worker failed"))?
    .map_err(conflict)?;
    let revision = crate::project_revision(&project).to_string();
    if response.safe_to_apply && response.regression_issue_count == 0 && response.would_apply {
        let (candidate, _) = preview_candidates::register_with_geometry(
            &state,
            &project,
            &change,
            true,
            Some(fingerprint),
        );
        reg.active()
            .get_mut(&key)
            .ok_or_else(|| conflict("Expired session"))?
            .candidate = Some(candidate.clone());
        response.candidate_id = Some(candidate);
    }
    response.base_revision = Some(revision.clone());
    Ok(Json(
        json!({"rebased":input.base_revision!=revision,"preview":response}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Merge {
    candidate_id: String,
}
async fn merge(
    Path(id): Path<String>,
    state: State<AppState>,
    Extension(reg): Extension<Registry>,
    Extension(Session(key)): Extension<Session>,
    Json(Merge { candidate_id }): Json<Merge>,
) -> Result<Response, Failure> {
    {
        let mut map = reg.active();
        let l = map
            .get_mut(&key)
            .ok_or_else(|| conflict("Expired session"))?;
        if l.candidate.as_ref() != Some(&candidate_id) {
            return Err(conflict("Only your latest safe preview can be merged"));
        }
        l.candidate = None;
    }
    Ok(preview_candidates::apply_preview_candidate(Path((id, candidate_id)), state).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn independent_writers_and_cleanup() {
        let r = Registry::default();
        let a = r.writer("A").lock_owned().await;
        assert!(r.writer("B").try_lock().is_ok());
        assert!(r.writer("A").try_lock().is_err());
        drop(a);
        assert!(r.writer("C").try_lock().is_ok());
        assert_eq!(r.writers.lock().unwrap().len(), 1);
    }
    #[test]
    fn reservations_intersect_by_net_and_area() {
        let a = Scope {
            nets: BTreeSet::from(["GND".into()]),
            area: Some([0., 0., 10., 10.]),
        };
        assert!(a.overlaps(&Scope::default()));
        assert!(a.overlaps(&a));
        assert!(!a.overlaps(&Scope {
            area: Some([10., 0., 12., 10.]),
            ..a.clone()
        }));
        assert!(!a.overlaps(&Scope {
            nets: BTreeSet::from(["VCC".into()]),
            ..a.clone()
        }));
        let mut p = Project::new("test");
        p.schematic.nets.push(core_rs::Net {
            name: "GND".into(),
            pins: vec![],
        });
        let trace = |x| Op::AddTrace {
            trace: core_rs::BoardTrace {
                id: "new".into(),
                layer: "front_copper".into(),
                net_name: Some("GND".into()),
                width: 2.,
                x1: x,
                y1: 2.,
                x2: 6.,
                y2: 2.,
                bulge: 0.,
            },
        };
        assert!(a.validate(&p, &[trace(1.)]).is_ok());
        assert!(a.validate(&p, &[trace(0.99)]).is_err());
        assert!(a.validate(&p, &[trace(2.), trace(3.)]).is_err());
    }
    #[test]
    fn expired_leases_are_pruned_after_work() {
        let r = Registry::default();
        let key = "dead".to_string();
        r.active().insert(
            key.clone(),
            Lease {
                agent: "a".into(),
                scope: Scope::default(),
                project: "A".into(),
                seen: Instant::now() - TTL,
                busy: 1,
                last: String::new(),
                candidate: None,
            },
        );
        assert_eq!(r.active().len(), 1);
        r.active().get_mut(&key).unwrap().busy = 0;
        assert!(r.active().is_empty());
    }
}
