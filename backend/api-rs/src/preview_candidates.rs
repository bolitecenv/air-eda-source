//! Board previews remembered as candidates, so the change that is applied is
//! the change that was reviewed.
//!
//! Every successful board-changeset preview is stored under a candidate id
//! derived from the project revision it was computed against and its exact
//! operations. Applying by that id sends the stored operations — the caller
//! never rebuilds them — and refuses only when the project or footprint geometry
//! has changed since the preview (optimistic concurrency). Like the editor
//! selection this is session state: in memory only, never persisted.
use crate::auth::State;
use crate::projects::{apply_changeset_to_project, ChangeSetApplyResponse};
use crate::{project_revision, AppState};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::{ChangeSet, Project};
use serde_json::json;
use std::collections::{HashMap, VecDeque};

/// Enough for a long review loop across a few projects; the oldest goes first.
const MAX_CANDIDATES: usize = 256;

#[derive(Debug, Clone)]
pub(crate) struct PreviewCandidate {
    project_id: String,
    base_revision: u64,
    changeset: ChangeSet,
    #[allow(dead_code)]
    safe_to_apply: bool,
    geometry_fingerprint: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct PreviewCandidateStore {
    entries: HashMap<String, PreviewCandidate>,
    order: VecDeque<String>,
}

impl PreviewCandidateStore {
    fn insert(&mut self, id: String, candidate: PreviewCandidate) {
        if self.entries.insert(id.clone(), candidate).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > MAX_CANDIDATES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }

    fn take(&mut self, id: &str) -> Option<PreviewCandidate> {
        self.order.retain(|entry| entry != id);
        self.entries.remove(id)
    }
}

/// Identity of a preview: the project, the revision it saw, and its operations.
/// The changeset id, author and rationale are labels, not content, so the same
/// operations previewed twice on the same revision are the same candidate.
fn candidate_id(project_id: &str, base_revision: u64, changeset: &ChangeSet) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    project_id.hash(&mut hasher);
    base_revision.hash(&mut hasher);
    serde_json::to_string(&changeset.operations)
        .unwrap_or_default()
        .hash(&mut hasher);
    format!("bcand-{:016x}", hasher.finish())
}

/// Remember a preview just computed against `project`, returning its id and
/// base revision for the preview response.
pub(crate) fn register(
    state: &AppState,
    project: &Project,
    changeset: &ChangeSet,
    safe_to_apply: bool,
) -> (String, u64) {
    register_with_geometry(state, project, changeset, safe_to_apply, None)
}

pub(crate) fn register_with_geometry(
    state: &AppState,
    project: &Project,
    changeset: &ChangeSet,
    safe_to_apply: bool,
    geometry_fingerprint: Option<String>,
) -> (String, u64) {
    let base_revision = project_revision(project);
    let id = candidate_id(&project.id, base_revision, changeset);
    if let Ok(mut store) = state.preview_candidates.lock() {
        store.insert(
            id.clone(),
            PreviewCandidate {
                project_id: project.id.clone(),
                base_revision,
                changeset: changeset.clone(),
                safe_to_apply,
                geometry_fingerprint,
            },
        );
    }
    (id, base_revision)
}

/// Include newly selected footprint models, not only the old placed shapes.
pub(crate) fn geometry_fingerprint(
    project: &Project,
    changeset: &ChangeSet,
    library: &HashMap<String, crate::ComponentFootprint>,
) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut names: std::collections::BTreeSet<_> = project
        .board
        .parts
        .iter()
        .map(|p| p.footprint_ref.clone())
        .collect();
    for op in &changeset.operations {
        if let core_rs::ChangeSetOperation::PlacePart { part } = op {
            names.insert(part.footprint_ref.clone());
        }
    }
    let mut models = std::collections::BTreeMap::new();
    for name in names {
        let model = library
            .get(&name)
            .and_then(|f| f.footprint_model.as_ref())
            .ok_or_else(|| format!("unresolved footprint: {name}"))?;
        models.insert(
            name,
            serde_json::to_value(model).map_err(|e| e.to_string())?,
        );
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&models)
        .map_err(|e| e.to_string())?
        .hash(&mut h);
    Ok(format!("footprints-{:016x}", h.finish()))
}

pub(crate) fn matches_operations(
    state: &AppState,
    project: &Project,
    id: &str,
    changeset: &ChangeSet,
) -> bool {
    state
        .preview_candidates
        .lock()
        .ok()
        .and_then(|s| s.entries.get(id).cloned())
        .is_some_and(|c| {
            c.project_id == project.id
                && c.base_revision == project_revision(project)
                && c.geometry_fingerprint.is_some()
                && serde_json::to_value(&c.changeset.operations).ok()
                    == serde_json::to_value(&changeset.operations).ok()
        })
}

fn refusal(status: StatusCode, body: serde_json::Value) -> Response {
    (status, Json(body)).into_response()
}

/// POST /api/v1/projects/:id/board/candidates/:candidate_id/apply
pub(crate) async fn apply_preview_candidate(
    Path((id, candidate_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    let candidate = state
        .preview_candidates
        .lock()
        .ok()
        .and_then(|store| store.entries.get(&candidate_id).cloned());
    let Some(candidate) = candidate.filter(|candidate| candidate.project_id == id) else {
        return refusal(
            StatusCode::NOT_FOUND,
            json!({
                "error": format!("unknown or expired preview candidate {candidate_id} for project {id}; preview the changeset again"),
            }),
        );
    };

    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return refusal(
            StatusCode::NOT_FOUND,
            json!({ "error": format!("project not found: {id}") }),
        );
    };
    let current = project_revision(project);
    if current != candidate.base_revision {
        return refusal(
            StatusCode::CONFLICT,
            json!({
                "error": format!("project changed since preview candidate {candidate_id} was computed; preview it again against the current board"),
                "candidate_id": candidate_id,
                "base_revision": candidate.base_revision.to_string(),
                "current_revision": current.to_string(),
            }),
        );
    }
    if let Some(expected) = &candidate.geometry_fingerprint {
        let library = state.project_footprints(project).await;
        match geometry_fingerprint(project, &candidate.changeset, &library) {
            Ok(actual) if &actual == expected => {}
            _ => {
                return refusal(
                    StatusCode::CONFLICT,
                    json!({"error":"footprint geometry changed since preview; preview again", "candidate_id":candidate_id}),
                )
            }
        }
    }
    match apply_changeset_to_project(&state, &id, project, &candidate.changeset).await {
        Ok(revision) => {
            // Single use: the board it was computed for no longer exists.
            if let Ok(mut store) = state.preview_candidates.lock() {
                store.take(&candidate_id);
            }
            (
                StatusCode::OK,
                crate::revision_header(revision),
                Json(json!({
                    "candidate_id": candidate_id,
                    "revision": revision.to_string(),
                    "result": ChangeSetApplyResponse {
                        project: project.clone(),
                        applied_changeset_id: candidate.changeset.id.clone(),
                    },
                })),
            )
                .into_response()
        }
        Err(error) => refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": error, "candidate_id": candidate_id }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ProjectDb;
    use crate::LibraryPaths;
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn state_with_parts(project_id: &str) -> AppState {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("air-eda-candidates-{suffix}"));
        let paths = LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let state = AppState::new(
            paths,
            String::new(),
            Arc::new(ProjectDb::open(&root.join("projects.sqlite")).unwrap()),
        );
        let mut project = Project::new(project_id);
        project.board.parts.push(
            serde_json::from_value(json!({
                "id": "bp-r1", "component_id": "c1", "refdes": "R1",
                "footprint_ref": "R_0603", "x": 100.0, "y": 100.0
            }))
            .unwrap(),
        );
        state
            .projects
            .try_write()
            .unwrap()
            .insert(project_id.into(), project);
        state
    }

    async fn call(
        app: axum::Router,
        method: &str,
        uri: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let response = app
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn move_changeset(x: f64) -> serde_json::Value {
        json!({
            "id": "cs-move",
            "author": "test",
            "operations": [{ "op": "move_part", "part_id": "bp-r1", "x": x }],
            "created_at": "now",
        })
    }

    #[tokio::test]
    async fn removal_candidate_can_apply_despite_connectivity_regression() {
        let state = state_with_parts("remove");
        {
            let mut projects = state.projects.write().await;
            let project = projects.get_mut("remove").unwrap();
            project.board.traces.push(
                serde_json::from_value(json!({
                    "id":"trace-1", "layer":"front", "width":2.0, "net_name":"N",
                    "x1":10.0, "y1":10.0, "x2":20.0, "y2":10.0
                }))
                .unwrap(),
            );
        }
        let cs: ChangeSet = serde_json::from_value(json!({
            "id":"remove-route", "author":"test", "created_at":"now",
            "operations":[{"op":"remove_trace", "trace_id":"trace-1"}]
        }))
        .unwrap();
        let id = {
            let projects = state.projects.read().await;
            register(&state, &projects["remove"], &cs, false).0
        };
        let (status, result) = call(
            crate::build_router().with_state(state),
            "POST",
            &format!("/api/v1/projects/remove/board/candidates/{id}/apply"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(result["result"]["project"]["board"]["traces"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(result["result"]["project"]["board"]["parts"][0]["x"], 100.0);
    }

    #[tokio::test]
    async fn placement_courtyards_match_move_preview_and_page_independently_of_nets() {
        let state = state_with_parts("courts");
        {
            let mut projects = state.projects.write().await;
            let project = projects.get_mut("courts").unwrap();
            for (footprint, plated) in [("R_0603", false), ("Test:Header", true)] {
                project.library.footprints.insert(footprint.into(), json!({
                    "ref": footprint, "name": footprint, "units": "canvas", "width": 20, "height": 10,
                    "body": {"x": -5, "y": 0, "width": 20, "height": 10},
                    "pads": [{"pin": "1", "x": 5, "y": 5, "width": 2, "height": 3, "plated_through": plated}]
                }));
            }
            let parts = &mut project.board.parts;
            let mut other = parts[0].clone();
            other.id = "other".into();
            other.refdes = "J2".into();
            other.layer = "back".into();
            other.flipped = true;
            other.rotation = 45.0;
            other.footprint_ref = "Test:Header".into();
            parts.push(other);
        }
        let app = crate::build_router().with_state(state);
        let url = "/api/v1/projects/courts/board/region?x_min=0&y_min=0&x_max=300&y_max=300&limit=1&net_names=ABSENT";
        let (_, default) = call(app.clone(), "GET", url, json!(null)).await;
        assert!(default.get("courtyards").is_none());
        assert_eq!(default["truncated"], false);

        let url = format!("{url}&include_courtyards=true");
        let (status, first) = call(app.clone(), "GET", &url, json!(null)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(first["total"]["courtyards"], 2);
        assert_eq!(first["next_offset"], 1);
        assert_eq!(first["total"]["pads"], 0);
        let r1 = &first["courtyards"][0];
        assert_eq!(r1["part_id"], "bp-r1");
        assert_eq!(r1["has_plated_pads"], false);
        assert_eq!(r1["bounds"], json!([95.0, 100.0, 115.0, 110.0]));
        let edge = "/api/v1/projects/courts/board/region?x_min=95&x_max=96&y_min=101&y_max=102&include_courtyards=true";
        let (_, edge) = call(app.clone(), "GET", edge, json!(null)).await;
        assert_eq!(edge["total"]["pads"], 0);
        assert_eq!(edge["courtyards"][0]["part_id"], "bp-r1");
        let page = format!(
            "{url}&offset=1&revision={}",
            first["revision"].as_str().unwrap()
        );
        let (_, second) = call(app.clone(), "GET", &page, json!(null)).await;
        assert_eq!(second["courtyards"][0]["refdes"], "J2");
        assert_eq!(second["courtyards"][0]["layer"], "back");
        assert_eq!(second["courtyards"][0]["has_plated_pads"], true);
        assert_eq!(second["truncated"], false);

        let mut moves = move_changeset(150.0);
        moves["operations"].as_array_mut().unwrap().push(json!({
            "op": "move_part", "part_id": "other", "x": 200.0, "layer": "front", "flipped": false
        }));
        let (_, preview) = call(
            app,
            "POST",
            "/api/v1/projects/courts/board/changeset-preview",
            moves,
        )
        .await;
        let part = &preview["moved_parts"][0];
        let header = &preview["moved_parts"][1];
        assert_eq!(header["part_id"], "other");
        for placement in ["before", "after"] {
            assert_eq!(part[placement]["has_plated_pads"], false);
            assert_eq!(header[placement]["has_plated_pads"], true);
        }
        assert_eq!(part["before"]["courtyard_bounds"], r1["bounds"]);
        assert_eq!(
            r1["corners"],
            json!([[95.0, 100.0], [115.0, 100.0], [115.0, 110.0], [95.0, 110.0]])
        );
        assert_eq!(part["before"]["courtyard_corners"], r1["corners"]);
        assert_eq!(
            part["after"]["courtyard_corners"],
            json!([[145.0, 100.0], [165.0, 100.0], [165.0, 110.0], [145.0, 110.0]])
        );
        let rotated = &second["courtyards"][0]["corners"];
        assert_eq!(rotated.as_array().unwrap().len(), 4);
        let point = |i: usize, axis: usize| rotated[i][axis].as_f64().unwrap();
        let projected_edge = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
        for axis in 0..2 {
            assert!((point(0, axis) - point(1, axis) - projected_edge).abs() < 1e-9);
        }
        for (i, dx) in [50.0, 0.0, 50.0, 0.0].iter().enumerate() {
            let expected = r1["bounds"][i].as_f64().unwrap() + dx;
            assert!(
                (part["after"]["courtyard_bounds"][i].as_f64().unwrap() - expected).abs() < 1e-9
            );
        }
    }

    #[tokio::test]
    async fn a_reviewed_candidate_applies_once_and_only_on_its_revision() {
        let state = state_with_parts("cand");
        let app = crate::build_router().with_state(state.clone());

        let (status, preview) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/cand/board/changeset-preview",
            move_changeset(150.0),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let first = preview["candidate_id"].as_str().unwrap().to_string();
        assert!(preview["base_revision"].is_string());
        assert_eq!(preview["moved_parts"][0]["part_id"], "bp-r1");
        assert_eq!(preview["moved_parts"][0]["after"]["x"], 150.0);

        // A second preview that is then superseded by another write goes stale.
        let (_, other) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/cand/board/changeset-preview",
            move_changeset(170.0),
        )
        .await;
        let stale = other["candidate_id"].as_str().unwrap().to_string();

        let (status, applied) = call(
            app.clone(),
            "POST",
            &format!("/api/v1/projects/cand/board/candidates/{first}/apply"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{applied}");
        assert_eq!(
            applied["result"]["project"]["board"]["parts"][0]["x"],
            150.0
        );

        let (status, again) = call(
            app.clone(),
            "POST",
            &format!("/api/v1/projects/cand/board/candidates/{first}/apply"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{again}");

        let (status, conflict) = call(
            app,
            "POST",
            &format!("/api/v1/projects/cand/board/candidates/{stale}/apply"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
        assert_ne!(conflict["base_revision"], conflict["current_revision"]);
    }

    #[tokio::test]
    async fn a_locked_part_move_is_refused_at_preview() {
        let state = state_with_parts("cand-lock");
        {
            let mut projects = state.projects.write().await;
            let project = projects.get_mut("cand-lock").unwrap();
            project.board.parts[0].lock = Some(core_rs::BoardPartLock {
                reason: Some("mounting hole".into()),
                ..Default::default()
            });
        }
        let app = crate::build_router().with_state(state);
        let (status, body) = call(
            app,
            "POST",
            "/api/v1/projects/cand-lock/board/changeset-preview",
            move_changeset(150.0),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(body["error"]
            .as_str()
            .unwrap()
            .contains("is locked (mounting hole)"));
    }
    #[tokio::test]
    async fn qualified_candidate_refuses_changed_footprint_even_through_plain_apply() {
        let state = state_with_parts("geometry");
        let model: crate::FootprintModel=serde_json::from_value(json!({"width":40.0,"height":20.0,"body":{"x":0.0,"y":0.0,"width":40.0,"height":20.0},"pads":[],"silk":[]})).unwrap();
        state.footprints.write().await.insert(
            "R_0603".into(),
            crate::ComponentFootprint {
                footprint_ref: Some("R_0603".into()),
                footprint_model: Some(model),
                ..Default::default()
            },
        );
        let p = state.projects.read().await["geometry"].clone();
        let cs: ChangeSet = serde_json::from_value(move_changeset(120.0)).unwrap();
        let lib = state.project_footprints(&p).await;
        let fingerprint = geometry_fingerprint(&p, &cs, &lib).unwrap();
        let (id, _) = register_with_geometry(&state, &p, &cs, true, Some(fingerprint));
        assert!(matches_operations(&state, &p, &id, &cs));
        let mut other = cs.clone();
        other
            .operations
            .push(core_rs::ChangeSetOperation::SetSourcingPlan { plan: None });
        assert!(!matches_operations(&state, &p, &id, &other));
        state
            .footprints
            .write()
            .await
            .get_mut("R_0603")
            .unwrap()
            .footprint_model
            .as_mut()
            .unwrap()
            .width = 41.0;
        let (status, result) = call(
            crate::build_router().with_state(state.clone()),
            "POST",
            &format!("/api/v1/projects/geometry/board/candidates/{id}/apply"),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{result}");
        assert!(result["error"]
            .as_str()
            .unwrap()
            .contains("footprint geometry changed"));
        assert_eq!(
            state.projects.read().await["geometry"].board.parts[0].x,
            100.0
        );
    }

    #[tokio::test]
    async fn placement_endpoints_preview_delta_and_render_options_work() {
        let state = state_with_parts("ptools");
        {
            let mut projects = state.projects.write().await;
            let project = projects.get_mut("ptools").unwrap();
            project.board.outline = Some(core_rs::BoardOutline::Polygon {
                vertices: vec![
                    core_rs::OutlineVertex { point: [0.0, 0.0], corner: Default::default() },
                    core_rs::OutlineVertex { point: [400.0, 0.0], corner: Default::default() },
                    core_rs::OutlineVertex { point: [400.0, 300.0], corner: Default::default() },
                    core_rs::OutlineVertex { point: [0.0, 300.0], corner: Default::default() },
                ],
            });
            project.library.footprints.insert(
                "R_0603".into(),
                json!({
                    "ref": "R_0603", "name": "R_0603", "units": "canvas", "width": 30, "height": 16,
                    "body": {"x": 2, "y": 2, "width": 26, "height": 12},
                    "pads": [
                        {"pin": "1", "x": 4, "y": 4, "width": 6, "height": 8},
                        {"pin": "2", "x": 20, "y": 4, "width": 6, "height": 8}
                    ]
                }),
            );
            let mut second = project.board.parts[0].clone();
            second.id = "bp-r2".into();
            second.component_id = "r2".into();
            second.source_key = Some("r2@0".into());
            second.refdes = "R2".into();
            second.x = 390.0;
            second.y = 150.0;
            project.board.parts.push(second);
        }
        let app = crate::build_router().with_state(state);

        // Preview move with center anchor
        let (s, mv_prev) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/ptools/board/move-parts",
            json!({
                "parts": [{"part_id": "bp-r1", "center_x": 150.0, "center_y": 150.0, "rotation": 90.0}],
                "preview": true
            }),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{mv_prev}");
        assert_eq!(mv_prev["applied"], 0);
        assert_eq!(mv_prev["moved"][0]["center"], json!([150.0, 150.0]));

        // Apply align-parts
        let (s, aligned) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/ptools/board/align-parts",
            json!({
                "part_ids": ["bp-r1", "bp-r2"],
                "axis": "y",
                "align": "center",
                "distribute": "even_gap",
                "spacing_mm": 1.0,
                "preview": false
            }),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{aligned}");
        assert_eq!(aligned["applied"], 2);

        // Snap to edge + reflow-into-outline preview + changeset-preview placement_delta
        let (s, snapped) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/ptools/board/snap-to-edge",
            json!({ "part_id": "bp-r2", "edge": "right", "overhang_mm": 1.0, "preview": false }),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{snapped}");
        assert!((snapped["moved"][0]["courtyard_bounds"][2].as_f64().unwrap() - 410.0).abs() < 1e-6);

        let (s, reflow) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/ptools/board/reflow-into-outline",
            json!({ "margin_mm": 0.5, "include_edge_connectors": true, "preview": true }),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{reflow}");
        assert_eq!(reflow["moved"].as_array().unwrap().len(), 1);

        let (s, cprev) = call(
            app.clone(),
            "POST",
            "/api/v1/projects/ptools/board/changeset-preview",
            move_changeset(120.0),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{cprev}");
        assert!(cprev["placement_delta"].is_object());

        let (s, ren) = call(
            app,
            "GET",
            "/api/v1/projects/ptools/board/render?show_courtyards=true&show_ratsnest=true",
            json!(null),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{ren}");
        assert!(ren["svg"].as_str().unwrap().contains("class=\"courtyard\""));
    }
}
