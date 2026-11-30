//! Shared presentation request, separate from immutable jobs and board history.
use super::*;
use serde::Serialize;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewRequest {
    pub job_id: Option<String>,
    #[serde(default = "visible")]
    pub visible: bool,
    #[serde(default)]
    pub allow_unverified: bool,
    #[serde(default = "opacity")]
    pub opacity: f64,
    pub layer: Option<String>,
    pub frequency_index: Option<usize>,
}
fn visible() -> bool {
    true
}
fn opacity() -> f64 {
    0.85
}

pub async fn get_view(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    if !state.projects.read().await.contains_key(&id) {
        return error(StatusCode::NOT_FOUND, "project not found");
    }
    match store::Store::open(&state.analysis_dir).and_then(|s| s.view(&id)) {
        Ok(selection) => Json(json!({"selection":selection})).into_response(),
        Err(e) => fail(e),
    }
}

pub async fn set_view(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<ViewRequest>,
) -> Response {
    let Some(project) = state.projects.read().await.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "project not found");
    };
    if !req.opacity.is_finite() || !(0.0..=1.0).contains(&req.opacity) {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "opacity must be between 0 and 1",
        );
    }
    let store = match store::Store::open(&state.analysis_dir) {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    let mut extension = Value::Null;
    if let Some(job_id) = &req.job_id {
        let job = match store.get(&id, job_id) {
            Ok(Some(job)) => job,
            Ok(None) => {
                return error(
                    StatusCode::NOT_FOUND,
                    "analysis job not found in this project",
                )
            }
            Err(e) => return fail(e),
        };
        extension = job["extension"].clone();
        if ![types::THERMAL, types::DC, types::DC_FIELD, emc::ID]
            .contains(&extension.as_str().unwrap_or(""))
        {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "extension has no registered visualization",
            );
        }
        if req.visible {
            if job["status"] != "succeeded" || !job["result"].is_object() {
                return error(StatusCode::CONFLICT, "analysis has no completed result");
            }
            let library = state.project_footprints(&project).await;
            if job["fingerprint"] != crate::dc_analysis::design_fingerprint(&project, &library) {
                return error(
                    StatusCode::CONFLICT,
                    "analysis result is stale; run analysis for the current design",
                );
            }
            if job["result"]["status"] != "estimated" && !req.allow_unverified {
                return error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "unverified result requires allow_unverified=true",
                );
            }
        }
        if let Some(layer) = &req.layer {
            let available = if extension == types::DC_FIELD {
                job["result"]["layers"]
                    .as_array()
                    .is_some_and(|layers| layers.iter().any(|l| l == layer))
            } else {
                job["parameters"]["layers"]
                    .as_array()
                    .is_some_and(|layers| layers.iter().any(|l| l["layer"] == *layer))
            };
            if extension == emc::ID || !available {
                return error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "layer is not available for this result",
                );
            }
        }
        if let Some(index) = req.frequency_index {
            if extension != emc::ID
                || !job["result"]["samples"]
                    .as_array()
                    .is_some_and(|samples| index < samples.len())
            {
                return error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "frequency_index is not available for this result",
                );
            }
        }
    } else if req.visible || req.layer.is_some() || req.frequency_index.is_some() {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "job_id is required to display a result",
        );
    }
    let mut selection = json!(req);
    selection["id"] = json!(store::unique());
    selection["extension"] = extension;
    selection["created"] = json!(store::now());
    match store.save_view(&id, &selection) {
        Ok(()) => Json(json!({"selection":selection,"status":"requested","note":"The web workspace for this project consumes this request. This is not a browser acknowledgement or a validation pass."})).into_response(),
        Err(e) => fail(e),
    }
}
