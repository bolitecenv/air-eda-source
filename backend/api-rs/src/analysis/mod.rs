//! Versioned analysis adapters, immutable snapshots and a durable worker queue.
mod admission;
#[cfg(feature = "local-web")]
pub(crate) mod desktop;
mod emc;
mod geometry;
mod pc_app;
#[cfg(feature = "local-web")]
pub(crate) use pc_app::open_browser;
pub(crate) mod pc_pair;
mod pc_runtime;
#[cfg(windows)]
mod pc_windows;
pub(crate) mod policy;
#[cfg(test)]
mod pairing_tests;
#[cfg(test)]
pub(crate) mod runner_tests;
pub(crate) mod runners;
mod store;
#[cfg(test)]
pub(crate) mod tests;
mod thermal;
mod types;
mod view;
mod worker;
use crate::auth::State;
use crate::{project_revision, AppState, ComponentFootprint};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf};
use types::{JobParameters, Parameters, Snapshot};
pub use view::{get_view, set_view};

pub fn directory() -> PathBuf {
    std::env::var_os("AIR_EDA_ANALYSIS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::data_dir().join("analysis"))
}
pub fn command(args: &[String]) -> Option<Result<(), String>> {
    match args.first().map(String::as_str) {
        #[cfg(feature = "local-web")]
        Some("desktop-analysis-worker") => Some(desktop::work(&directory())),
        Some("pc-app") => Some(pc_app::command(&args[1..])),
        Some("analysis-capabilities") => Some({
            println!("{}", policy::capabilities());
            Ok(())
        }),
        Some("analysis-worker") => Some(worker::run(&directory())),
        Some("analysis-run") => Some(if args.len() == 3 {
            pc_app::await_solver_gate().and_then(|()| {
                worker::child(
                    std::path::Path::new(&args[1]),
                    std::path::Path::new(&args[2]),
                )
            })
        } else {
            Err("usage: api-rs analysis-run INPUT OUTPUT".into())
        }),
        Some("check-analysis-worker") => Some(store::Store::open(&directory()).and_then(|s| {
            if s.available()? {
                Ok(())
            } else {
                Err("no live analysis worker heartbeat".into())
            }
        })),
        _ => None,
    }
}
fn error(status: StatusCode, message: impl ToString) -> Response {
    (status, Json(json!({"error":message.to_string()}))).into_response()
}
fn fail(message: impl ToString) -> Response {
    error(StatusCode::INTERNAL_SERVER_ERROR, message)
}
pub async fn extensions() -> Json<Value> {
    Json(types::manifests())
}
fn subset(
    project: &core_rs::Project,
    library: HashMap<String, ComponentFootprint>,
) -> HashMap<String, ComponentFootprint> {
    // Resolve before rebuilding the map: preserve the exact definition selected
    // for the fingerprint, even when the shared library has legacy alias keys.
    project
        .board
        .parts
        .iter()
        .filter_map(|part| {
            let reference = part.footprint_ref.trim();
            library
                .get(reference)
                .filter(|shape| shape.footprint_model.is_some())
                .or_else(|| {
                    library.values().find(|shape| {
                        shape.footprint_model.is_some()
                            && shape
                                .footprint_ref
                                .as_deref()
                                .is_some_and(|r| r.eq_ignore_ascii_case(reference))
                    })
                })
                .map(|shape| (reference.to_owned(), shape.clone()))
        })
        .collect()
}
#[derive(Deserialize)]
pub struct ConditionQuery {
    extension: Option<String>,
}
pub async fn conditions(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(q): Query<ConditionQuery>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    let library = state.project_footprints(&project).await;
    let store = match store::Store::open(&state.analysis_dir) {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    if let Err(e) = store.maintain(&state.analysis_policy) {
        return fail(e);
    }
    let available = match state.analysis_policy.mode.as_str() {
        "local" => store.local_available(&id, &state.workspace.account.id),
        "server" => store.available(),
        "desktop" => Ok(true),
        _ => Ok(false),
    }
    .unwrap_or(false);
    if q.extension
        .as_deref()
        .is_some_and(|v| v != emc::ID && v != types::THERMAL && v != types::DC)
    {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown analysis extension",
        );
    }
    if q.extension.as_deref() == Some(emc::ID) {
        return match store.extension_conditions(&id,emc::ID) {
            Ok(saved)=>Json(json!({"revision":project_revision(&project).to_string(),"fingerprint":crate::dc_analysis::design_fingerprint(&project,&library),"parameters":saved.unwrap_or_else(||json!(emc::Parameters::defaults(&project))),"worker_available":available,"execution":state.analysis_policy,"defaults_are_assumptions":true})).into_response(),
            Err(e)=>fail(e)
        };
    }
    let saved = match store.conditions(&id) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };

    Json(json!({"revision":project_revision(&project).to_string(),"fingerprint":crate::dc_analysis::design_fingerprint(&project,&library),"parameters":saved.unwrap_or_else(||Parameters::defaults(&project)),"dc_cases":project.board.dc_analysis_cases,"worker_available":available,"execution":state.analysis_policy,"defaults_are_assumptions":true,"extensions":types::manifests(),"model":"board deposited power, constant materials, one-way DC to thermal coupling"})).into_response()
}
#[derive(Deserialize)]
pub struct Save {
    extension: Option<String>,
    expected_revision: String,
    parameters: JobParameters,
}
pub async fn save_conditions(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<Save>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    if project_revision(project).to_string() != req.expected_revision {
        return error(
            StatusCode::CONFLICT,
            "design changed; reload analysis conditions",
        );
    }
    if let Err(e) = req
        .parameters
        .validate(project, req.extension.as_deref().unwrap_or(types::THERMAL))
    {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    match store::Store::open(&state.analysis_dir).and_then(|s| match &req.parameters {
        JobParameters::Thermal(p) => s.save(&id, p),
        JobParameters::Emc(p) => s.save_extension(&id, emc::ID, &json!(p)),
        JobParameters::Dc(_) => Err("DC conditions are saved through board/dc-analysis".into()),
    }) {
        Ok(()) => Json(json!({"saved":true})).into_response(),
        Err(e) => fail(e),
    }
}
#[derive(Deserialize)]
pub struct Submit {
    expected_revision: String,
    expected_fingerprint: String,
    extension: String,
    parameters: JobParameters,
}
// Preserve the DC endpoint while moving all solving out of the API process.
pub(crate) async fn submit_dc(id: String, case_id: String, state: AppState) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    if !project
        .board
        .dc_analysis_cases
        .iter()
        .any(|c| c.id == case_id)
    {
        return error(StatusCode::NOT_FOUND, "DC case not found");
    }
    let library = state.project_footprints(&project).await;
    let req = Submit {
        expected_revision: project_revision(&project).to_string(),
        expected_fingerprint: crate::dc_analysis::design_fingerprint(&project, &library),
        extension: types::DC_FIELD.into(),
        parameters: JobParameters::Dc(types::DcParameters { case_id }),
    };
    submit(Path(id), State(state), Json(req)).await
}
pub async fn submit(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<Submit>,
) -> Response {
    if state.analysis_policy.mode == "disabled" {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "解析の新規実行は無効です。保存済みの結果は閲覧できます。",
        );
    }
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    let library = subset(&project, state.project_footprints(&project).await);
    let fingerprint = crate::dc_analysis::design_fingerprint(&project, &library);
    if project_revision(&project).to_string() != req.expected_revision
        || fingerprint != req.expected_fingerprint
    {
        return error(
            StatusCode::CONFLICT,
            "design or footprint changed; reload conditions",
        );
    }
    if let Err(e) = req.parameters.validate(&project, &req.extension) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    // Pin the same design until enqueue commits; the worker only reads this snapshot.
    let guard = state.projects.read().await;
    if guard
        .get(&id)
        .is_none_or(|p| project_revision(p).to_string() != req.expected_revision)
    {
        return error(
            StatusCode::CONFLICT,
            "design changed while preparing snapshot",
        );
    }
    let snapshot = Snapshot {
        schema_version: 1,
        extension_version: if req.extension == emc::ID {
            emc::VERSION
        } else {
            types::VERSION
        }
        .into(),
        extension: req.extension,
        fingerprint,
        revision: req.expected_revision,
        project,
        library,
        parameters: req.parameters,
    };
    if let Err(e) = state.analysis_policy.timeout(&snapshot) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, e);
    }
    #[cfg(feature = "local-web")]
    if state.analysis_policy.mode == "desktop" {
        if let Err(e) = desktop::ensure_worker(&state.analysis_dir) {
            return error(StatusCode::SERVICE_UNAVAILABLE, e);
        }
    }
    match store::Store::open(&state.analysis_dir).and_then(|mut s| {
        s.enqueue_for(
            &snapshot,
            &state.workspace.account.id,
            &state.analysis_policy,
        )
    }) {
        Ok(job) => (StatusCode::ACCEPTED, Json(job)).into_response(),
        Err(e) => error(StatusCode::TOO_MANY_REQUESTS, e),
    }
}
pub async fn list(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    if !state.projects.read().await.contains_key(&id) {
        return error(StatusCode::NOT_FOUND, "project not found");
    }
    match store::Store::open(&state.analysis_dir).and_then(|s| {
        s.maintain(&state.analysis_policy)?;
        s.list(&id)
    }) {
        Ok(jobs) => Json(json!({"jobs":jobs})).into_response(),
        Err(e) => fail(e),
    }
}
pub async fn get(
    Path((id, job)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    let library = state.project_footprints(&project).await;
    match store::Store::open(&state.analysis_dir).and_then(|s| {
        s.maintain(&state.analysis_policy)?;
        s.get_raw(&id, &job)
    }) {
        Ok(Some(mut job)) => {
            #[cfg(feature = "local-web")]
            if state.analysis_policy.mode == "desktop" && job.metadata["execution"] == "desktop" && job.metadata["status"] == "queued" {
                if let Err(e) = desktop::ensure_worker(&state.analysis_dir) {
                    return error(StatusCode::SERVICE_UNAVAILABLE, e);
                }
            }
            job.metadata["stale"] = json!(
                job.metadata["fingerprint"]
                    != crate::dc_analysis::design_fingerprint(&project, &library)
            );
            Json(job).into_response()
        }
        Ok(None) => error(StatusCode::NOT_FOUND, "analysis job not found"),
        Err(e) => fail(e),
    }
}
pub async fn cancel(
    Path((id, job)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    match store::Store::open(&state.analysis_dir).and_then(|s| s.cancel(&id, &job)) {
        Ok(changed) => Json(json!({"cancelled":changed})).into_response(),
        Err(e) => fail(e),
    }
}
pub async fn delete(
    Path((id, job)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    match store::Store::open(&state.analysis_dir).and_then(|s| s.delete(&id, &job)) {
        Ok(true) => Json(json!({"deleted":true})).into_response(),
        Ok(false) => error(StatusCode::CONFLICT, "job missing or still queued/running"),
        Err(e) => fail(e),
    }
}
