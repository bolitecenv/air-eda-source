//! Isolated, durable agent work with reviewed whole-design promotion.
use crate::auth::State;
use crate::{project_archive as archive, project_versions as versions, AppState};
use axum::{
    extract::Path,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::Project;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use versions::{
    checksum, failure, prepared, read_versions, snapshot, write_project, write_snapshot,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct WorkingCopy {
    pub project_id: String,
    pub identity: String,
    pub source_project_id: String,
    pub source_identity: String,
    pub base_version: i64,
    pub base_hash: String,
    pub created_at: i64,
    pub applied_version: Option<i64>,
    #[serde(default)]
    pub applied_review: Option<Value>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Review {
    token: String,
    copy: WorkingCopy,
    source_hash: String,
    copy_hash: String,
    validation: Value,
    requires_issue_acknowledgement: bool,
}
fn nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    archive::hash(
        format!(
            "{:?}-{}-{}",
            std::time::SystemTime::now(),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
        .as_bytes(),
    )
}
fn metadata(state: &AppState, id: &str) -> Result<Option<WorkingCopy>, String> {
    let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
    let data: Option<String> = conn
        .query_row(
            "SELECT data FROM project_working_copies WHERE project_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    data.map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
        .transpose()
}
fn identity(state: &AppState, id: &str) -> Result<Option<String>, String> {
    let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT identity FROM project_identities WHERE project_id=?1",
        [id],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}
fn normalized(project: &Project, source_id: &str) -> Result<archive::Files, String> {
    let mut p = project.clone();
    p.id = source_id.into();
    archive::project_files(&p)
}
fn changes(before: &archive::Files, after: &archive::Files) -> Vec<Value> {
    let paths: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).collect();
    paths.into_iter().filter(|p| before.get(*p) != after.get(*p)).map(|p| json!({"path":p,"kind":if !before.contains_key(p){"added"}else if !after.contains_key(p){"removed"}else{"modified"},"before":before.get(p),"after":after.get(p)})).collect()
}
async fn checks(state: &AppState, p: &Project) -> Value {
    let general = crate::projects::project_validation_report(state, p).await;
    let library = state.project_footprints(p).await;
    let board = crate::projects::board_design_check_issues(p, &library, &state.paths.root);
    let connectivity = crate::common::connectivity::board_connectivity(p, &library);
    let signal = crate::common::signal_power::analyze_usb_signal_integrity_with_library(
        p,
        &connectivity,
        &library,
    );
    let mut result = json!({"validation":general,"board_design_check":{"issues":board},"signal_integrity":signal});
    // Checkers may walk hash maps; a review compares evidence, not iteration order.
    for name in ["validation", "board_design_check", "signal_integrity"] {
        if let Some(issues) = result[name]["issues"].as_array_mut() {
            issues.sort_by_cached_key(|v| archive::pretty(v).unwrap());
        }
    }
    if let Some(pairs) = result["signal_integrity"]["pairs"].as_array_mut() {
        pairs.sort_by_cached_key(|v| archive::pretty(v).unwrap());
    }
    result
}
fn has_issues(validation: &Value) -> bool {
    ["validation", "board_design_check", "signal_integrity"]
        .iter()
        .any(|name| {
            validation["candidate"][name]["issues"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        })
}

pub async fn list(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    if !state.projects.read().await.contains_key(&id) {
        return failure(StatusCode::NOT_FOUND, "project not found");
    }
    let result = (|| -> Result<Value, String> {
        let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT data FROM project_working_copies ORDER BY project_id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut copies = Vec::new();
        let mut own = None;
        for row in rows {
            let c: WorkingCopy = serde_json::from_str(&row.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            if c.project_id == id {
                own = Some(c.clone());
            }
            if c.source_project_id == id {
                copies.push(c);
            }
        }
        let mut stmt = conn.prepare("SELECT data FROM project_copy_applications WHERE source_project_id=?1 ORDER BY source_version DESC").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([&id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let applications: Vec<Value> = rows
            .map(|row| {
                serde_json::from_str(&row.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
            })
            .collect::<Result<_, String>>()?;
        Ok(json!({"working_copy":own,"copies":copies,"applications":applications}))
    })();
    match result {
        Ok(v) => Json(v).into_response(),
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
#[derive(Deserialize)]
pub struct CreateRequest {
    project_id: String,
}
pub async fn create(
    Path((id, version)): Path<(String, i64)>,
    State(state): State<AppState>,
    Json(req): Json<CreateRequest>,
) -> Response {
    if req.project_id.trim().is_empty()
        || req.project_id.len() > 200
        || req.project_id.chars().any(char::is_control)
        || req.project_id.contains(['/', '\\'])
    {
        return failure(StatusCode::BAD_REQUEST, "invalid working copy project id");
    }
    let mut projects = state.projects.write().await;
    if !projects.contains_key(&id) {
        return failure(StatusCode::NOT_FOUND, "source project not found");
    }
    if projects.contains_key(&req.project_id) || state.project_db.contains(&req.project_id) {
        return failure(
            StatusCode::CONFLICT,
            "project id already exists; use a new working copy id",
        );
    }
    let result = (|| -> Result<(Project, WorkingCopy), String> {
        let saved = read_versions(&state.project_db, &id)?;
        let base = saved
            .iter()
            .find(|s| s.meta.version == version)
            .ok_or("base version not found")?;
        let mut project = archive::files_project(&base.files)?;
        project.id = req.project_id.clone();
        let copy = WorkingCopy {
            project_id: project.id.clone(),
            identity: nonce(),
            source_project_id: id.clone(),
            source_identity: identity(&state, &id)?.unwrap_or_else(nonce),
            base_version: version,
            base_hash: base.meta.content_hash.clone(),
            created_at: crate::db::now_secs(),
            applied_version: None,
            applied_review: None,
        };
        let initial = snapshot(
            archive::project_files(&project)?,
            None,
            format!("Working copy of {id} v{version}"),
        );
        let mut conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR IGNORE INTO project_identities(project_id,identity) VALUES(?1,?2)",
            params![id, copy.source_identity],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO project_identities(project_id,identity) VALUES(?1,?2)",
            params![project.id, copy.identity],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO project_working_copies(project_id,data) VALUES(?1,?2)",
            params![project.id, archive::pretty(&copy)?],
        )
        .map_err(|e| e.to_string())?;
        write_project(&tx, &project)?;
        write_snapshot(&tx, &project.id, &initial)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((project, copy))
    })();
    match result {
        Ok((project, copy)) => {
            let revision = state.announce_revision(&project);
            projects.insert(project.id.clone(), project);
            (
                StatusCode::CREATED,
                crate::revision_header(revision),
                Json(copy),
            )
                .into_response()
        }
        Err(e) => failure(
            if e == "base version not found" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            },
            e,
        ),
    }
}

// Clone under the project lock; validation runs without holding that global lock.
async fn observed(state: &AppState, c: &WorkingCopy) -> Result<(Project, Project), String> {
    let projects = state.projects.read().await;
    let source = projects
        .get(&c.source_project_id)
        .ok_or("source project no longer exists")?;
    let copy = projects
        .get(&c.project_id)
        .ok_or("working copy no longer exists")?;
    let _libraries = state.library_write.lock().await;
    Ok((prepared(state, source)?.0, prepared(state, copy)?.0))
}
fn hashes(source: &Project, copy: &Project) -> Result<(String, String), String> {
    Ok((
        checksum(&archive::project_files(source)?),
        checksum(&normalized(copy, &source.id)?),
    ))
}
fn verify_identity(state: &AppState, c: &WorkingCopy) -> Result<(), String> {
    if identity(state, &c.source_project_id)?.as_deref() != Some(&c.source_identity)
        || identity(state, &c.project_id)?.as_deref() != Some(&c.identity)
    {
        return Err(
            "project identity changed; the source or working copy was deleted/recreated".into(),
        );
    }
    let live = metadata(state, &c.project_id)?.ok_or("working copy no longer exists")?;
    if live.identity != c.identity
        || live.base_hash != c.base_hash
        || live.base_version != c.base_version
        || live.applied_version.is_some()
    {
        return Err("working copy already applied or changed".into());
    }
    Ok(())
}
pub async fn review(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    let c = match metadata(&state, &id) {
        Ok(Some(c)) => c,
        Ok(None) => return failure(StatusCode::NOT_FOUND, "working copy not found"),
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err(e) = verify_identity(&state, &c) {
        return failure(StatusCode::CONFLICT, e);
    }
    let (source, copy) = match observed(&state, &c).await {
        Ok(p) => p,
        Err(e) => return failure(StatusCode::CONFLICT, e),
    };
    let (source_hash, copy_hash) = match hashes(&source, &copy) {
        Ok(h) => h,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    let validation = json!({"source":checks(&state,&source).await,"candidate":checks(&state,&{let mut candidate=copy.clone();candidate.id=source.id.clone();candidate}).await});
    let candidate = match normalized(&copy, &source.id) {
        Ok(f) => f,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    let saved = match read_versions(&state.project_db, &source.id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(base) = saved
        .iter()
        .find(|v| v.meta.version == c.base_version && v.meta.content_hash == c.base_hash)
    else {
        return failure(StatusCode::CONFLICT, "base version no longer matches");
    };
    let r = Review {
        token: nonce(),
        copy: c.clone(),
        source_hash,
        copy_hash,
        requires_issue_acknowledgement: has_issues(&validation),
        validation,
    };
    let projects = state.projects.read().await;
    let _libraries = state.library_write.lock().await;
    let current = projects
        .get(&source.id)
        .zip(projects.get(&copy.id))
        .and_then(|(s, c)| prepared(&state, s).ok().zip(prepared(&state, c).ok()))
        .and_then(|(s, c)| hashes(&s.0, &c.0).ok());
    if current != Some((r.source_hash.clone(), r.copy_hash.clone())) {
        return failure(
            StatusCode::CONFLICT,
            "project changed during review; review again",
        );
    }
    if let Err(e) = verify_identity(&state, &c) {
        return failure(StatusCode::CONFLICT, e);
    }
    let result = (|| -> Result<(), String> {
        let mut conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM project_copy_reviews WHERE project_id=?1",
            [&id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO project_copy_reviews(token,project_id,data) VALUES(?1,?2,?3)",
            params![r.token, id, archive::pretty(&r)?],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        return failure(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    Json(json!({"review_token":r.token,"working_copy":c,"source_hash":r.source_hash,"copy_hash":r.copy_hash,"can_apply":r.source_hash==c.base_hash,"conflict":if r.source_hash!=c.base_hash {Some("source changed since the selected base version; create a new working copy and rework changes")}else{None},"files":changes(&base.files,&candidate),"validation":r.validation,"requires_issue_acknowledgement":r.requires_issue_acknowledgement,"manufacturing_release":false})).into_response()
}
#[derive(Deserialize)]
pub struct ApplyRequest {
    review_token: String,
    #[serde(default)]
    acknowledge_issues: bool,
}
pub async fn apply(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<ApplyRequest>,
) -> Response {
    let result = (|| -> Result<Option<Review>, String> {
        let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let data: Option<String> = conn
            .query_row(
                "SELECT data FROM project_copy_reviews WHERE token=?1 AND project_id=?2",
                params![req.review_token, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        data.map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .transpose()
    })();
    let r = match result {
        Ok(Some(r)) => r,
        Ok(None) => {
            return failure(
                StatusCode::CONFLICT,
                "review token missing or consumed; review again",
            )
        }
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err(e) = verify_identity(&state, &r.copy) {
        return failure(StatusCode::CONFLICT, e);
    }
    if r.source_hash != r.copy.base_hash {
        return failure(
            StatusCode::CONFLICT,
            "source changed since base version; whole-design promotion refused",
        );
    }
    if r.requires_issue_acknowledgement && !req.acknowledge_issues {
        return failure(StatusCode::UNPROCESSABLE_ENTITY,"review the remaining validation issues and explicitly acknowledge them; promotion is not manufacturing release");
    }
    let (source, copy) = match observed(&state, &r.copy).await {
        Ok(p) => p,
        Err(e) => return failure(StatusCode::CONFLICT, e),
    };
    if hashes(&source, &copy).ok() != Some((r.source_hash.clone(), r.copy_hash.clone())) {
        return failure(
            StatusCode::CONFLICT,
            "source or working copy changed after review; review again",
        );
    }
    let validation = json!({"source":checks(&state,&source).await,"candidate":checks(&state,&{let mut candidate=copy.clone();candidate.id=source.id.clone();candidate}).await});
    if validation != r.validation {
        return failure(
            StatusCode::CONFLICT,
            "validation evidence changed after review; review again",
        );
    }
    let mut projects = state.projects.write().await;
    let _libraries = state.library_write.lock().await;
    let current = projects
        .get(&source.id)
        .zip(projects.get(&copy.id))
        .and_then(|(s, c)| prepared(&state, s).ok().zip(prepared(&state, c).ok()))
        .and_then(|(s, c)| hashes(&s.0, &c.0).ok());
    if current != Some((r.source_hash.clone(), r.copy_hash.clone())) {
        return failure(
            StatusCode::CONFLICT,
            "source or working copy changed after review; review again",
        );
    }
    if let Err(e) = verify_identity(&state, &r.copy) {
        return failure(StatusCode::CONFLICT, e);
    }
    let result = (|| -> Result<(Project, Value), String> {
        let source_versions = read_versions(&state.project_db, &source.id)?;
        let copy_versions = read_versions(&state.project_db, &copy.id)?;
        let source_files = archive::project_files(&source)?;
        let mut candidate = copy.clone();
        candidate.id = source.id.clone();
        let mut parent = source_versions.first().map(|v| v.meta.version);
        let mut additions = Vec::new();
        if source_versions
            .first()
            .is_none_or(|v| v.meta.content_hash != r.source_hash)
        {
            let s = snapshot(
                source_files,
                parent,
                "Before working copy promotion (automatic checkpoint)".into(),
            );
            parent = Some(s.meta.version);
            additions.push(s);
        }
        let promoted = snapshot(
            archive::project_files(&candidate)?,
            parent,
            format!("Applied working copy {} from v{}", id, r.copy.base_version),
        );
        let copy_checkpoint = snapshot(
            archive::project_files(&copy)?,
            copy_versions.first().map(|v| v.meta.version),
            format!(
                "Reviewed and applied to {} v{}",
                source.id, promoted.meta.version
            ),
        );
        let mut c = r.copy.clone();
        c.applied_version = Some(promoted.meta.version);
        c.applied_review = Some(
            json!({"working_copy_id":id,"source_project_id":source.id,"source_identity":c.source_identity,"base_version":c.base_version,"base_hash":c.base_hash,"review_token":r.token,"source_version":promoted.meta,"copy_version":copy_checkpoint.meta,"source_hash":r.source_hash,"copy_hash":r.copy_hash,"validation":r.validation,"acknowledge_issues":req.acknowledge_issues,"applied_at":crate::db::now_secs(),"manufacturing_release":false}),
        );
        let response = json!({"source_project_id":source.id,"source_version":promoted.meta,"copy_version":copy_checkpoint.meta,"working_copy":c,"manufacturing_release":false});
        additions.push(promoted);
        let mut conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let live: Option<String> = tx
            .query_row(
                "SELECT data FROM project_copy_reviews WHERE token=?1 AND project_id=?2",
                params![r.token, id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if live.as_deref() != Some(archive::pretty(&r)?.as_str()) {
            return Err("review token no longer live; review again".into());
        }
        for s in &additions {
            write_snapshot(&tx, &source.id, s)?;
        }
        write_snapshot(&tx, &copy.id, &copy_checkpoint)?;
        write_project(&tx, &candidate)?;
        write_project(&tx, &copy)?;
        tx.execute(
            "UPDATE project_working_copies SET data=?1 WHERE project_id=?2",
            params![archive::pretty(&c)?, id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO project_copy_applications(source_project_id,source_identity,source_version,data) VALUES(?1,?2,?3,?4)",params![source.id,c.source_identity,c.applied_version,archive::pretty(&c.applied_review)?]).map_err(|e|e.to_string())?;
        tx.execute(
            "DELETE FROM project_copy_reviews WHERE project_id=?1",
            [&id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((candidate, response))
    })();
    match result {
        Ok((candidate, response)) => {
            let revision = state.announce_revision(&candidate);
            state.announce_revision(&copy);
            projects.insert(candidate.id.clone(), candidate);
            projects.insert(copy.id.clone(), copy);
            state.project_history.write().await.remove(&source.id);
            (crate::revision_header(revision), Json(response)).into_response()
        }
        Err(e) => failure(
            if e == "review token no longer live; review again" {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            },
            e,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    fn state() -> AppState {
        let root = std::env::temp_dir().join(format!("air-eda-working-copies-{}", nonce()));
        let paths = crate::LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        AppState::new(
            paths,
            String::new(),
            std::sync::Arc::new(crate::db::ProjectDb::open(&root.join("projects.db")).unwrap()),
        )
    }
    async fn request(
        state: &AppState,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let response = crate::build_router()
            .with_state(state.clone())
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), archive::MAX_BYTES)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }
    async fn setup() -> AppState {
        let state = state();
        let fixture = crate::project_archive::tests::fixture();
        state
            .projects
            .write()
            .await
            .insert(fixture.id.clone(), fixture);
        let (_, h) = request(
            &state,
            "GET",
            "/api/v1/projects/portable-test/versions",
            Value::Null,
        )
        .await;
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/projects/portable-test/versions",
            json!({"message":"base","expected_hash":h["current_hash"]}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        state
    }
    async fn create_copy(state: &AppState) -> Value {
        let (status, c) = request(
            state,
            "POST",
            "/api/v1/projects/portable-test/versions/1/working-copies",
            json!({"project_id":"agent-copy"}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{c}");
        c
    }
    async fn review_copy(state: &AppState) -> Value {
        let (status, r) = request(
            state,
            "POST",
            "/api/v1/projects/agent-copy/working-copy/review",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r
    }
    async fn apply_copy(state: &AppState, r: &Value, ack: bool) -> (StatusCode, Value) {
        request(
            state,
            "POST",
            "/api/v1/projects/agent-copy/working-copy/apply",
            json!({"review_token":r["review_token"],"acknowledge_issues":ack}),
        )
        .await
    }
    async fn edit(state: &AppState, id: &str) {
        state
            .projects
            .write()
            .await
            .get_mut(id)
            .unwrap()
            .design_rules
            .min_clearance += 0.2;
    }
    #[tokio::test]
    async fn working_copy_is_isolated_normalized_and_durable() {
        let state = setup().await;
        let before = archive::project_files(&state.projects.read().await["portable-test"]).unwrap();
        let c = create_copy(&state).await;
        let r = review_copy(&state).await;
        assert_eq!(r["files"], json!([]));
        assert_eq!(r["can_apply"], true);
        assert_eq!(r["source_hash"], c["base_hash"]);
        assert_eq!(r["copy_hash"], c["base_hash"]);
        edit(&state, "agent-copy").await;
        assert_eq!(
            archive::project_files(&state.projects.read().await["portable-test"]).unwrap(),
            before
        );
        let db =
            crate::db::ProjectDb::open(&state.paths.root.parent().unwrap().join("projects.db"))
                .unwrap();
        assert!(db
            .get("agent-copy")
            .unwrap()
            .unwrap()
            .library
            .components
            .contains_key("test_r"));
        let loaded = AppState::new(state.paths.clone(), String::new(), std::sync::Arc::new(db));
        assert_eq!(
            metadata(&loaded, "agent-copy").unwrap().unwrap().identity,
            c["identity"]
        );
        assert_eq!(
            read_versions(&loaded.project_db, "agent-copy")
                .unwrap()
                .len(),
            1
        );
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/projects/portable-test/versions/1/working-copies",
            json!({"project_id":"agent-copy"}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    #[tokio::test]
    async fn working_copy_promotion_preserves_both_histories_evidence_and_issue_ack() {
        let state = setup().await;
        create_copy(&state).await;
        edit(&state, "agent-copy").await;
        let r = review_copy(&state).await;
        assert!(r["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["path"] == "design-rules.json"));
        assert_eq!(r["requires_issue_acknowledgement"], true);
        assert_eq!(
            apply_copy(&state, &r, false).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let (status, response) = apply_copy(&state, &r, true).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let projects = state.projects.read().await;
        assert_eq!(
            normalized(&projects["agent-copy"], "portable-test").unwrap(),
            archive::project_files(&projects["portable-test"]).unwrap()
        );
        drop(projects);
        assert_eq!(
            read_versions(&state.project_db, "portable-test")
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            read_versions(&state.project_db, "agent-copy")
                .unwrap()
                .len(),
            2
        );
        assert_eq!(apply_copy(&state, &r, true).await.0, StatusCode::CONFLICT);
        assert_eq!(
            request(
                &state,
                "POST",
                "/api/v1/projects/agent-copy/working-copy/review",
                Value::Null
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let db =
            crate::db::ProjectDb::open(&state.paths.root.parent().unwrap().join("projects.db"))
                .unwrap();
        assert_eq!(
            archive::project_files(&db.get("portable-test").unwrap().unwrap()).unwrap(),
            archive::project_files(&state.projects.read().await["portable-test"]).unwrap()
        );
        let loaded = AppState::new(state.paths.clone(), String::new(), std::sync::Arc::new(db));
        let c = metadata(&loaded, "agent-copy").unwrap().unwrap();
        assert_eq!(c.applied_version, Some(2));
        let e = c.applied_review.unwrap();
        assert_eq!(e["validation"], r["validation"]);
        assert_eq!(e["review_token"], r["review_token"]);
        assert_eq!(e["acknowledge_issues"], true);
        assert_eq!(e["source_version"], response["source_version"]);
        assert_eq!(e["copy_version"], response["copy_version"]);
        let (_, list) = request(
            &state,
            "GET",
            "/api/v1/projects/portable-test/working-copies",
            Value::Null,
        )
        .await;
        assert_eq!(list["copies"][0]["applied_review"], e);
        state.project_db.delete("agent-copy").unwrap();
        state.projects.write().await.remove("agent-copy");
        let (_, list) = request(
            &state,
            "GET",
            "/api/v1/projects/portable-test/working-copies",
            Value::Null,
        )
        .await;
        assert_eq!(list["copies"], json!([]));
        assert_eq!(list["applications"][0], e);
        assert_eq!(
            read_versions(&state.project_db, "portable-test")
                .unwrap()
                .len(),
            2
        );
        state.project_db.delete("portable-test").unwrap();
        let count: i64 = state
            .project_db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM project_copy_applications",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }
    #[tokio::test]
    async fn working_copy_stale_reviews_conflicts_and_latest_token_are_enforced() {
        let state = setup().await;
        create_copy(&state).await;
        let old = review_copy(&state).await;
        let current = review_copy(&state).await;
        assert_eq!(apply_copy(&state, &old, true).await.0, StatusCode::CONFLICT);
        edit(&state, "agent-copy").await;
        assert_eq!(
            apply_copy(&state, &current, true).await.0,
            StatusCode::CONFLICT
        );
        let current = review_copy(&state).await;
        edit(&state, "portable-test").await;
        assert_eq!(
            apply_copy(&state, &current, true).await.0,
            StatusCode::CONFLICT
        );
        let conflicted = review_copy(&state).await;
        assert_eq!(conflicted["can_apply"], false);
        assert!(conflicted["conflict"].is_string());
        assert_eq!(
            apply_copy(&state, &conflicted, true).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            read_versions(&state.project_db, "portable-test")
                .unwrap()
                .len(),
            1
        );
    }
    #[tokio::test]
    async fn working_copy_source_and_copy_recreation_invalidate_old_reviews() {
        let state = setup().await;
        create_copy(&state).await;
        let r = review_copy(&state).await;
        state.project_db.delete("portable-test").unwrap();
        state.projects.write().await.remove("portable-test");
        let recreated = crate::project_archive::tests::fixture();
        state.project_db.upsert(&recreated).unwrap();
        state
            .projects
            .write()
            .await
            .insert(recreated.id.clone(), recreated);
        assert_eq!(apply_copy(&state, &r, true).await.0, StatusCode::CONFLICT);
        let state = setup().await;
        create_copy(&state).await;
        let r = review_copy(&state).await;
        state.project_db.delete("agent-copy").unwrap();
        state.projects.write().await.remove("agent-copy");
        create_copy(&state).await;
        assert_eq!(apply_copy(&state, &r, true).await.0, StatusCode::CONFLICT);
    }
    #[tokio::test]
    async fn working_copy_database_failure_rolls_back_all_promotion_state() {
        let state = setup().await;
        create_copy(&state).await;
        edit(&state, "agent-copy").await;
        let r = review_copy(&state).await;
        let before = archive::project_files(&state.projects.read().await["portable-test"]).unwrap();
        state.project_db.conn.lock().unwrap().execute_batch("CREATE TRIGGER fail_copy_checkpoint BEFORE INSERT ON project_versions WHEN NEW.project_id='agent-copy' AND NEW.version=2 BEGIN SELECT RAISE(FAIL,'injected checkpoint failure'); END;").unwrap();
        let (status, e) = apply_copy(&state, &r, true).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{e}");
        assert_eq!(
            archive::project_files(&state.projects.read().await["portable-test"]).unwrap(),
            before
        );
        assert_eq!(
            archive::project_files(&state.project_db.get("portable-test").unwrap().unwrap())
                .unwrap(),
            before
        );
        assert_eq!(
            read_versions(&state.project_db, "portable-test")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            read_versions(&state.project_db, "agent-copy")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            metadata(&state, "agent-copy")
                .unwrap()
                .unwrap()
                .applied_version,
            None
        );
        state
            .project_db
            .conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_copy_checkpoint")
            .unwrap();
        assert_eq!(apply_copy(&state, &r, true).await.0, StatusCode::OK);
    }
    #[tokio::test]
    async fn working_copy_token_invalidated_during_checks_cannot_be_applied() {
        use std::{future::Future, task::Poll};
        let state = setup().await;
        create_copy(&state).await;
        let r = review_copy(&state).await;
        let footprints = state.footprints.write().await;
        let mut pending = Box::pin(apply_copy(&state, &r, true));
        // The first poll reads the token and clones the designs, then waits on
        // footprint access during validation. Invalidate it at that exact point.
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        state
            .project_db
            .conn
            .lock()
            .unwrap()
            .execute(
                "DELETE FROM project_copy_reviews WHERE project_id='agent-copy'",
                [],
            )
            .unwrap();
        drop(footprints);
        let (status, error) = pending.await;
        assert_eq!(status, StatusCode::CONFLICT, "{error}");
        assert_eq!(
            read_versions(&state.project_db, "portable-test")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            metadata(&state, "agent-copy")
                .unwrap()
                .unwrap()
                .applied_version,
            None
        );
    }
    #[tokio::test]
    async fn working_copy_create_failure_leaves_no_project_metadata_or_identity() {
        let state = setup().await;
        state.project_db.conn.lock().unwrap().execute_batch("CREATE TRIGGER fail_new_copy BEFORE INSERT ON project_versions WHEN NEW.project_id='agent-copy' BEGIN SELECT RAISE(FAIL,'injected create failure'); END;").unwrap();
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/projects/portable-test/versions/1/working-copies",
            json!({"project_id":"agent-copy"}),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!state.projects.read().await.contains_key("agent-copy"));
        assert!(!state.project_db.contains("agent-copy"));
        assert!(metadata(&state, "agent-copy").unwrap().is_none());
        assert!(identity(&state, "agent-copy").unwrap().is_none());
        assert!(identity(&state, "portable-test").unwrap().is_none());
    }
    #[tokio::test]
    async fn working_copy_review_reports_incomplete_saved_differential_connectivity() {
        let state = setup().await;
        create_copy(&state).await;
        state
            .projects
            .write()
            .await
            .get_mut("agent-copy")
            .unwrap()
            .board
            .diff_pair_constraints
            .push(
                serde_json::from_value(
                    json!({"id":"pair","plus_net":"DP","minus_net":"DM","spacing":2.0}),
                )
                .unwrap(),
            );
        {
            let mut projects = state.projects.write().await;
            let p = projects.get_mut("agent-copy").unwrap();
            let template =
                p.schematic.modules[core_rs::IMPLICIT_TOP_MODULE_ID].components[0].clone();
            let module = p
                .schematic
                .modules
                .get_mut(core_rs::IMPLICIT_TOP_MODULE_ID)
                .unwrap();
            module.components.clear();
            for (index, id) in ["r1", "r2", "r3", "r4"].iter().enumerate() {
                let mut component = template.clone();
                component.id = id.to_string();
                component.refdes = format!("R{}", index + 1);
                module.components.push(component);
                p.board.parts.push(serde_json::from_value(json!({"id":format!("part-{id}"),"component_id":id,"refdes":format!("R{}",index+1),"footprint_ref":"Test:R","x":30.0+index as f64*40.0,"y":30.0})).unwrap());
            }
            module.nets = [("DP", ["r1", "r2"]), ("DM", ["r3", "r4"])]
                .into_iter()
                .map(|(name, ids)| core_rs::HierarchicalNet {
                    name: name.into(),
                    endpoints: ids
                        .into_iter()
                        .map(|id| core_rs::NetEndpoint::ComponentPin {
                            component_id: id.into(),
                            pin: "1".into(),
                        })
                        .collect(),
                })
                .collect();
            p.schematic.synchronize_legacy_view_from_top();
        }
        let r = review_copy(&state).await;
        assert!(r["validation"]["candidate"]["signal_integrity"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "SIGPAIR_INCOMPLETE_CONNECTIVITY"));
    }
}
