//! Local-only HTTP routes and live file watcher for folder-backed projects.
//!
//! This module is only compiled into the local/desktop `api-rs` binary (never
//! into the hosted cloud server), and every handler additionally enforces
//! `state.auth.is_none()`.
use crate::{project_archive, project_folder, AppState, ErrorResponse};
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use core_rs::Project;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn new_folder_project_id(seed: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let digest = project_archive::hash(format!("{seed}:{nanos}:{n}:{}", std::process::id()).as_bytes());
    format!("folder-{}", &digest[..16])
}

type ApiResult = Result<Json<Value>, (StatusCode, Json<ErrorResponse>)>;

fn err(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ErrorResponse>) {
    (status, Json(ErrorResponse { error: msg.into() }))
}

fn require_local(state: &AppState) -> Result<(), (StatusCode, Json<ErrorResponse>)> {
    if state.auth.is_some() {
        return Err(err(
            StatusCode::NOT_FOUND,
            "folder sync is only available in local/desktop mode",
        ));
    }
    Ok(())
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/local/folders/browse", get(browse_folders))
        .route("/api/v1/local/folders/mkdir", post(create_subfolder))
        .route("/api/v1/local/folders/open", post(open_folder))
        .route("/api/v1/local/folders/create", post(create_in_folder))
        .route(
            "/api/v1/projects/:id/folder",
            get(get_folder_status).delete(unlink_folder),
        )
        .route("/api/v1/projects/:id/folder/link", post(link_folder))
        .route("/api/v1/projects/:id/folder/sync", post(sync_folder))
}

#[derive(Deserialize)]
struct BrowseQuery {
    path: Option<String>,
}

#[derive(Deserialize)]
struct MkdirRequest {
    parent: String,
    name: String,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

async fn browse_folders(
    State(state): State<AppState>,
    Query(query): Query<BrowseQuery>,
) -> ApiResult {
    require_local(&state)?;
    let requested = query.path.unwrap_or_default();
    let current = if requested.trim().is_empty() {
        home_dir().ok_or_else(|| err(StatusCode::BAD_REQUEST, "ホームフォルダを取得できませんでした。"))?
    } else {
        project_folder::normalize_folder_path(&requested, false)
            .map_err(|e| err(StatusCode::BAD_REQUEST, e))?
    };

    let mut entries = Vec::new();
    let read_dir = std::fs::read_dir(&current)
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("フォルダを読み込めません: {e}")))?;
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let is_dir = file_type.is_dir() || (file_type.is_symlink() && path.is_dir());
        if !is_dir {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let has_project = path.join("manifest.json").is_file();
        let has_git = path.join(".git").exists();
        entries.push(json!({
            "name": name,
            "path": path.to_string_lossy(),
            "has_project": has_project,
            "has_git": has_git,
        }));
    }
    entries.sort_by(|a, b| {
        let a_proj = a["has_project"].as_bool().unwrap_or(false);
        let b_proj = b["has_project"].as_bool().unwrap_or(false);
        b_proj.cmp(&a_proj).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
        })
    });

    let mut shortcuts = Vec::new();
    if let Some(home) = home_dir() {
        let candidates = [
            ("ホーム", "Home", home.clone()),
            ("デスクトップ", "Desktop", home.join("Desktop")),
            ("書類", "Documents", home.join("Documents")),
            ("Development", "Development", home.join("Development")),
            ("Projects", "Projects", home.join("Projects")),
        ];
        for (ja, en, p) in candidates {
            if p.is_dir() {
                shortcuts.push(json!({
                    "label": ja,
                    "english_label": en,
                    "path": p.to_string_lossy(),
                }));
            }
        }
    }

    let parent = current
        .parent()
        .filter(|p| p.parent().is_some())
        .map(|p| p.to_string_lossy().into_owned());

    Ok(Json(json!({
        "path": current.to_string_lossy(),
        "parent": parent,
        "has_project": current.join("manifest.json").is_file(),
        "has_git": current.join(".git").exists(),
        "shortcuts": shortcuts,
        "entries": entries,
    })))
}

async fn create_subfolder(
    State(state): State<AppState>,
    Json(req): Json<MkdirRequest>,
) -> ApiResult {
    require_local(&state)?;
    let parent = project_folder::normalize_folder_path(&req.parent, false)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let name = req.name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "有効なフォルダ名を入力してください。",
        ));
    }
    let child = parent.join(name);
    if child.exists() {
        return Err(err(
            StatusCode::CONFLICT,
            "同じ名前のフォルダまたはファイルがすでに存在します。",
        ));
    }
    std::fs::create_dir(&child)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("フォルダを作成できませんでした: {e}")))?;
    let canonical = std::fs::canonicalize(&child).unwrap_or(child);
    Ok(Json(json!({
        "name": name,
        "path": canonical.to_string_lossy(),
    })))
}

#[derive(Deserialize)]
struct OpenFolderRequest {
    path: String,
}

#[derive(Deserialize)]
struct CreateFolderRequest {
    #[serde(default)]
    via_in_pad_plan: core_rs::model::ViaInPadPlan,
    fabrication_profile: Option<core_rs::fabrication::FabricationProfile>,
    path: String,
    name: String,
}

#[derive(Deserialize)]
struct LinkFolderRequest {
    path: String,
}

/// Reload a linked project from disk into SQLite and memory WITHOUT writing
/// back to disk (keeps `git status` clean after `git checkout` / `git pull`).
pub(crate) async fn reload_linked_project_from_disk(
    state: &AppState,
    project_id: &str,
    folder_path: &str,
    last_synced_hash: &str,
) -> Result<(bool, String), String> {
    let folder = PathBuf::from(folder_path);
    let (mut project, disk_digest) = project_folder::read_project_from_folder(&folder)?;
    if disk_digest == last_synced_hash {
        return Ok((false, disk_digest));
    }
    // Preserve AIR-eda's internal project ID so open editor tabs and history
    // remain attached to the same project across branch switches or clones.
    project.id = project_id.to_string();
    project_archive::pin_library(&mut project, &state.paths.root);
    state.project_db.upsert(&project)?;
    state
        .project_db
        .set_folder(project_id, folder_path, &disk_digest)?;
    {
        let mut projects = state.projects.write().await;
        projects.insert(project_id.to_string(), project.clone());
    }
    state.announce_revision(&project);
    Ok((true, disk_digest))
}

/// Sync all folder-backed projects from disk once on server startup.
pub(crate) async fn sync_all_from_disk(state: &AppState) {
    if state.auth.is_some() {
        return;
    }
    let Ok(links) = state.project_db.all_folders() else {
        return;
    };
    for (project_id, link) in links {
        if !PathBuf::from(&link.folder_path).join("manifest.json").is_file() {
            continue;
        }
        match reload_linked_project_from_disk(
            state,
            &project_id,
            &link.folder_path,
            &link.last_synced_hash,
        )
        .await
        {
            Ok((true, _)) => {
                tracing::info!(
                    "reloaded project {} from updated folder {}",
                    project_id,
                    link.folder_path
                );
            }
            Ok((false, _)) => {}
            Err(error) => {
                tracing::warn!(
                    "skipped startup folder sync for {} ({}): {}",
                    project_id,
                    link.folder_path,
                    error
                );
            }
        }
    }
}

/// Lightweight polling watcher (every 2 seconds) that checks file mtime/size
/// fingerprints of linked folders and reloads externally modified projects
/// (e.g. after `git pull` or `git checkout`).
pub(crate) fn start_watcher(state: AppState) {
    if state.auth.is_some() {
        return;
    }
    tokio::spawn(async move {
        let mut seen_stats: HashMap<String, String> = HashMap::new();
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let Ok(links) = state.project_db.all_folders() else {
                continue;
            };
            seen_stats.retain(|id, _| links.contains_key(id));
            for (project_id, link) in links {
                let folder = PathBuf::from(&link.folder_path);
                let Some(fp) = project_folder::folder_stat_fingerprint(&folder) else {
                    continue;
                };
                if seen_stats.get(&project_id).map(String::as_str) == Some(fp.as_str()) {
                    continue;
                }
                seen_stats.insert(project_id.clone(), fp);
                match reload_linked_project_from_disk(
                    &state,
                    &project_id,
                    &link.folder_path,
                    &link.last_synced_hash,
                )
                .await
                {
                    Ok((true, _)) => {
                        tracing::info!(
                            "live-reloaded project {} from external folder change {}",
                            project_id,
                            link.folder_path
                        );
                    }
                    Ok((false, _)) => {}
                    Err(error) => {
                        tracing::debug!(
                            "folder watcher skipped {} ({}): {}",
                            project_id,
                            link.folder_path,
                            error
                        );
                    }
                }
            }
        }
    });
}

async fn open_folder(
    State(state): State<AppState>,
    Json(req): Json<OpenFolderRequest>,
) -> ApiResult {
    require_local(&state)?;
    let folder = project_folder::normalize_folder_path(&req.path, false)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let folder_str = folder.to_string_lossy().into_owned();

    if !folder.join("manifest.json").is_file() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "このフォルダには AIR-eda のプロジェクト（manifest.json）が見つかりません。",
        ));
    }

    // If this folder is already linked, sync latest changes from disk and return it.
    if let Some(existing) = state
        .project_db
        .find_project_by_folder(&folder_str)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        if state.project_db.contains(&existing.project_id) {
            let (updated, hash) = reload_linked_project_from_disk(
                &state,
                &existing.project_id,
                &folder_str,
                &existing.last_synced_hash,
            )
            .await
            .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            let name = state
                .projects
                .read()
                .await
                .get(&existing.project_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| existing.project_id.clone());
            return Ok(Json(json!({
                "id": existing.project_id,
                "name": name,
                "folder_path": folder_str,
                "created": false,
                "updated": updated,
                "last_synced_hash": hash,
            })));
        }
    }

    let (mut project, disk_digest) = project_folder::read_project_from_folder(&folder)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    // Reuse manifest's project_id when available and unused; otherwise allocate
    // a new UUID so opening a cloned repository never overwrites an existing DB project.
    if !crate::project_id::valid_id(&project.id) || state.project_db.contains(&project.id) {
        project.id = new_folder_project_id(&folder_str);
    }
    if project.name.trim().is_empty() {
        project.name = folder
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&project.id)
            .to_string();
    }

    project_archive::pin_library(&mut project, &state.paths.root);
    state
        .project_db
        .upsert(&project)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    state
        .project_db
        .set_folder(&project.id, &folder_str, &disk_digest)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    {
        let mut projects = state.projects.write().await;
        projects.insert(project.id.clone(), project.clone());
    }
    state.announce_revision(&project);

    Ok(Json(json!({
        "id": project.id,
        "name": project.name,
        "folder_path": folder_str,
        "created": true,
        "updated": true,
        "last_synced_hash": disk_digest,
    })))
}

async fn create_in_folder(
    State(state): State<AppState>,
    Json(req): Json<CreateFolderRequest>,
) -> ApiResult {
    require_local(&state)?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "プロジェクト名を入力してください。",
        ));
    }
    let folder = project_folder::normalize_folder_path(&req.path, true)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let folder_str = folder.to_string_lossy().into_owned();

    if folder.join("manifest.json").exists() {
        return Err(err(
            StatusCode::CONFLICT,
            "このフォルダにはすでに AIR-eda プロジェクトが存在します。「フォルダを開く」から開いてください。",
        ));
    }
    if state
        .project_db
        .find_project_by_folder(&folder_str)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .is_some()
    {
        return Err(err(
            StatusCode::CONFLICT,
            "このフォルダはすでに別のプロジェクトに紐づいています。",
        ));
    }

    let mut project = Project {
        id: new_folder_project_id(&folder_str),
        name: name.to_string(),
        ..Project::default()
    };
    project.design_rules.via_in_pad_plan = req.via_in_pad_plan;
    if let Some(profile) = req.fabrication_profile {
        project.initialize_fabrication(profile).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    }
    project_archive::pin_library(&mut project, &state.paths.root);
    let (digest, _) = project_folder::write_project_to_folder(&project, &folder, None)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    state
        .project_db
        .upsert(&project)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    state
        .project_db
        .set_folder(&project.id, &folder_str, &digest)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    {
        let mut projects = state.projects.write().await;
        projects.insert(project.id.clone(), project.clone());
    }
    state.announce_revision(&project);

    Ok(Json(json!({
        "id": project.id,
        "name": project.name,
        "folder_path": folder_str,
        "last_synced_hash": digest,
    })))
}

async fn get_folder_status(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> ApiResult {
    require_local(&state)?;
    if !state.project_db.contains(&id) {
        return Err(err(StatusCode::NOT_FOUND, "project not found"));
    }
    match state
        .project_db
        .get_folder(&id)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        Some(link) => {
            let folder = PathBuf::from(&link.folder_path);
            let exists = folder.is_dir() && folder.join("manifest.json").is_file();
            Ok(Json(json!({
                "linked": true,
                "folder_path": link.folder_path,
                "last_synced_hash": link.last_synced_hash,
                "last_synced_at": link.last_synced_at,
                "exists": exists,
            })))
        }
        None => Ok(Json(json!({ "linked": false }))),
    }
}

async fn link_folder(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<LinkFolderRequest>,
) -> ApiResult {
    require_local(&state)?;
    let mut project = {
        let projects = state.projects.read().await;
        projects
            .get(&id)
            .cloned()
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "project not found"))?
    };
    let folder = project_folder::normalize_folder_path(&req.path, true)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let folder_str = folder.to_string_lossy().into_owned();

    if let Some(other) = state
        .project_db
        .find_project_by_folder(&folder_str)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        if other.project_id != id {
            return Err(err(
                StatusCode::CONFLICT,
                "このフォルダはすでに別のプロジェクトに紐づいています。",
            ));
        }
    }
    if folder.join("manifest.json").exists() {
        let already_same = state
            .project_db
            .get_folder(&id)
            .ok()
            .flatten()
            .is_some_and(|l| l.folder_path == folder_str);
        if !already_same {
            return Err(err(
                StatusCode::CONFLICT,
                "指定したフォルダにはすでに manifest.json が存在します。空のフォルダを選ぶか、「フォルダを開く」を使ってください。",
            ));
        }
    }

    project_archive::pin_library(&mut project, &state.paths.root);
    let (digest, _) = project_folder::write_project_to_folder(&project, &folder, None)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let link = state
        .project_db
        .set_folder(&id, &folder_str, &digest)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(json!({
        "linked": true,
        "folder_path": link.folder_path,
        "last_synced_hash": link.last_synced_hash,
        "last_synced_at": link.last_synced_at,
        "exists": true,
    })))
}

async fn sync_folder(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> ApiResult {
    require_local(&state)?;
    let link = state
        .project_db
        .get_folder(&id)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "このプロジェクトはフォルダに紐づいていません。"))?;

    let (updated, hash) = reload_linked_project_from_disk(
        &state,
        &id,
        &link.folder_path,
        &link.last_synced_hash,
    )
    .await
    .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;

    Ok(Json(json!({
        "linked": true,
        "updated": updated,
        "folder_path": link.folder_path,
        "last_synced_hash": hash,
        "exists": true,
    })))
}

async fn unlink_folder(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> ApiResult {
    require_local(&state)?;
    if !state.project_db.contains(&id) {
        return Err(err(StatusCode::NOT_FOUND, "project not found"));
    }
    state
        .project_db
        .clear_folder(&id)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "linked": false })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LibraryPaths, ProjectDb};
    use axum::body::Body;
    use axum::http::Request;
    use core_rs::BoardTrace;
    use std::fs;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn test_state(label: &str) -> (AppState, PathBuf) {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("air-eda-folder-api-{label}-{suffix}"));
        fs::create_dir_all(&root).unwrap();
        let paths = LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let db = Arc::new(ProjectDb::open(&root.join("air-eda.db")).unwrap());
        (AppState::new(paths, String::new(), db), root)
    }

    async fn json_call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(match body {
                Some(v) => Body::from(v.to_string()),
                None => Body::empty(),
            })
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, val)
    }

    #[tokio::test]
    async fn folder_lifecycle_write_through_external_git_sync_and_unlink() {
        let (state, root) = test_state("lifecycle");
        let repo_dir = root.join("my-hardware-repo");
        let pcb_dir = repo_dir.join("pcb");
        fs::create_dir_all(&pcb_dir).unwrap();
        fs::write(repo_dir.join("enclosure.sc"), "solidcraft-v1\n").unwrap();
        fs::write(pcb_dir.join("README.md"), "# PCB notes\n").unwrap();

        let app = routes().with_state(state.clone());

        // 1. Create a folder-backed project inside my-hardware-repo/pcb
        let (status, created) = json_call(
            &app,
            "POST",
            "/api/v1/local/folders/create",
            Some(json!({ "path": pcb_dir.to_string_lossy(), "name": "Pocket Debugger" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "create failed: {created}");
        let id = created["id"].as_str().unwrap().to_string();
        assert!(pcb_dir.join("manifest.json").is_file());
        assert_eq!(fs::read_to_string(pcb_dir.join("README.md")).unwrap(), "# PCB notes\n");

        // 2. Edit project in AIR-eda -> persist_project automatically writes through to folder
        {
            let mut projects = state.projects.write().await;
            let project = projects.get_mut(&id).unwrap();
            project.board.traces.push(BoardTrace {
                bulge: 0.0,
                id: "tr-sync".into(),
                net_name: Some("VBUS_5V".into()),
                layer: "front_copper".into(),
                width: 3.0,
                x1: 0.0,
                y1: 0.0,
                x2: 50.0,
                y2: 0.0,
            });
            state.persist_project(project);
        }
        let board_on_disk = fs::read_to_string(pcb_dir.join("board.json")).unwrap();
        assert!(board_on_disk.contains("VBUS_5V"));

        // 3. Simulate external git checkout editing board.json on disk
        let manifest_before = fs::read_to_string(pcb_dir.join("manifest.json")).unwrap();
        let edited_board = board_on_disk.replace("VBUS_5V", "VDD_3V3");
        fs::write(pcb_dir.join("board.json"), edited_board).unwrap();

        let (status, synced) = json_call(
            &app,
            "POST",
            &format!("/api/v1/projects/{id}/folder/sync"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "sync failed: {synced}");
        assert_eq!(synced["updated"], true);
        // Reloading from disk must NOT rewrite manifest.json (keeps git status clean)
        assert_eq!(
            fs::read_to_string(pcb_dir.join("manifest.json")).unwrap(),
            manifest_before
        );
        {
            let projects = state.projects.read().await;
            assert_eq!(projects[&id].board.traces[0].net_name.as_deref(), Some("VDD_3V3"));
        }

        // 4. Re-opening the same folder reuses the existing linked project
        let (status, reopened) = json_call(
            &app,
            "POST",
            "/api/v1/local/folders/open",
            Some(json!({ "path": pcb_dir.to_string_lossy() })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reopened["id"], id);
        assert_eq!(reopened["created"], false);

        // 5. Unlink keeps all files on disk intact
        let (status, unlinked) = json_call(
            &app,
            "DELETE",
            &format!("/api/v1/projects/{id}/folder"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(unlinked["linked"], false);
        assert!(pcb_dir.join("manifest.json").is_file());
        assert_eq!(
            fs::read_to_string(repo_dir.join("enclosure.sc")).unwrap(),
            "solidcraft-v1\n"
        );

        let _ = fs::remove_dir_all(root);
    }
}
