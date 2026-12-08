//! Durable checkpoints and portable import/export share one canonical snapshot.
use crate::auth::State;
use crate::{
    project_archive::{self as archive, Files},
    AppState, ErrorResponse,
};
use axum::{
    body::Bytes,
    extract::{Path, Query},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use core_rs::Project;
use rusqlite::{params, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Version {
    pub version: i64,
    pub parent: Option<i64>,
    pub created_at: i64,
    pub message: String,
    pub content_hash: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub(crate) meta: Version,
    pub(crate) files: Files,
}
pub(crate) fn failure(status: StatusCode, error: impl ToString) -> Response {
    (
        status,
        Json(ErrorResponse {
            error: error.to_string(),
        }),
    )
        .into_response()
}
pub(crate) fn checksum(files: &Files) -> String {
    archive::hash(archive::pretty(files).unwrap().as_bytes())
}
pub(crate) fn read_versions(db: &crate::db::ProjectDb, id: &str) -> Result<Vec<Snapshot>, String> {
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let mut stmt=conn.prepare("SELECT version,parent,created_at,message,content_hash,data FROM project_versions WHERE project_id=?1 ORDER BY version DESC").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([id], |r| {
            Ok((
                Version {
                    version: r.get(0)?,
                    parent: r.get(1)?,
                    created_at: r.get(2)?,
                    message: r.get(3)?,
                    content_hash: r.get(4)?,
                },
                r.get::<_, String>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    rows.map(|r| {
        let (meta, data) = r.map_err(|e| e.to_string())?;
        Ok(Snapshot {
            meta,
            files: serde_json::from_str(&data).map_err(|e| e.to_string())?,
        })
    })
    .collect()
}
pub(crate) fn write_project(tx: &Transaction<'_>, project: &Project) -> Result<(), String> {
    let mut value = serde_json::to_value(project).map_err(|e| e.to_string())?;
    strip_legacy_projection(&mut value);
    let raw = serde_json::to_string(&value).map_err(|e| e.to_string())?;
    write_encoded_project(tx, project, &raw, &raw, None)
}

pub(crate) fn strip_legacy_projection(value: &mut Value) {
    if let Some(s) = value["schematic"].as_object_mut() {
        s.remove("components");
        s.remove("nets");
        if let Some(l) = s.get_mut("layout").and_then(Value::as_object_mut) {
            l.remove("components");
            l.remove("instances");
        }
    }
}

pub(crate) fn write_encoded_project(
    tx: &Transaction<'_>,
    project: &Project,
    raw: &str,
    storage: &str,
    unchanged_summary_from: Option<&str>,
) -> Result<(), String> {
    crate::edition::record_creation(tx, &project.id)?;
    crate::project_activity::record_write(tx, project, raw, unchanged_summary_from)?;
    tx.execute("INSERT INTO projects(id,data,updated_at) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET data=excluded.data,updated_at=excluded.updated_at",params![project.id,storage,crate::db::now_secs()]).map_err(|e|e.to_string())?;
    Ok(())
}
pub(crate) fn write_snapshot(tx: &Transaction<'_>, id: &str, s: &Snapshot) -> Result<(), String> {
    let m = &s.meta;
    tx.execute("INSERT INTO project_versions(project_id,version,parent,created_at,message,content_hash,data) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,m.version,m.parent,m.created_at,m.message,m.content_hash,archive::pretty(&s.files)?]).map_err(|e|e.to_string())?;
    Ok(())
}
fn commit(
    db: &crate::db::ProjectDb,
    project: &Project,
    snapshots: &[Snapshot],
) -> Result<(), String> {
    let mut conn = db.conn.lock().map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for s in snapshots {
        write_snapshot(&tx, &project.id, s)?;
    }
    write_project(&tx, project)?;
    tx.commit().map_err(|e| e.to_string())
}
pub(crate) fn snapshot(files: Files, parent: Option<i64>, message: String) -> Snapshot {
    Snapshot {
        meta: Version {
            version: parent.unwrap_or(0) + 1,
            parent,
            created_at: crate::db::now_secs(),
            message,
            content_hash: checksum(&files),
        },
        files,
    }
}
pub(crate) fn prepared(state: &AppState, project: &Project) -> Result<(Project, Files), String> {
    let mut project = project.clone();
    archive::pin_library(&mut project, &state.paths.root);
    let files = archive::project_files(&project)?;
    let project = archive::files_project(&files)?;
    Ok((project, files))
}
#[derive(Deserialize)]
pub struct CheckpointRequest {
    pub message: String,
    pub expected_hash: String,
}
pub async fn list_versions(Path(id): Path<String>, State(state): State<AppState>) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let _libraries = state.library_write.lock().await;
    let working = prepared(&state, project);
    let versions = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let current_hash = working.as_ref().ok().map(|(_, f)| checksum(f));
    Json(json!({"versions":versions.iter().map(|s|&s.meta).collect::<Vec<_>>(),"current_hash":current_hash,"snapshot_error":working.err(),"has_changes":versions.first().is_none_or(|s|Some(&s.meta.content_hash)!=current_hash.as_ref())})).into_response()
}
pub async fn create_version(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<CheckpointRequest>,
) -> Response {
    if req.message.trim().is_empty() || req.message.len() > 2000 {
        return failure(
            StatusCode::BAD_REQUEST,
            "message must contain 1..2000 bytes",
        );
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let _libraries = state.library_write.lock().await;
    let (candidate, files) = match prepared(&state, project) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    if req.expected_hash != checksum(&files) {
        return failure(
            StatusCode::CONFLICT,
            "project changed; reload versions before saving",
        );
    }
    let versions = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let next = snapshot(
        files,
        versions.first().map(|s| s.meta.version),
        req.message.trim().into(),
    );
    if let Err(e) = commit(&state.project_db, &candidate, std::slice::from_ref(&next)) {
        return failure(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    *project = candidate;
    let revision = state.announce_revision(project);
    (
        StatusCode::CREATED,
        crate::revision_header(revision),
        Json(next.meta),
    )
        .into_response()
}
#[derive(Deserialize, Default)]
pub struct DownloadQuery {
    pub version: Option<i64>,
    #[serde(default)]
    pub include_history: bool,
}
pub async fn download_project(
    Path(id): Path<String>,
    Query(q): Query<DownloadQuery>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let _libraries = state.library_write.lock().await;
    let versions = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut files = if let Some(n) = q.version {
        match versions.iter().find(|s| s.meta.version == n) {
            Some(s) => s.files.clone(),
            None => return failure(StatusCode::NOT_FOUND, "version not found"),
        }
    } else {
        match prepared(&state, project) {
            Ok((_, f)) => f,
            Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
        }
    };
    let archive_hash = checksum(&files);
    if q.include_history {
        let history: Vec<_> = versions.iter().rev().collect();
        files.insert(
            "history/index.json".into(),
            archive::pretty(&history.iter().map(|s| &s.meta).collect::<Vec<_>>()).unwrap(),
        );
        for s in history {
            for (p, raw) in &s.files {
                files.insert(format!("history/v{}/{p}", s.meta.version), raw.clone());
            }
        }
    }
    if files.len() > archive::MAX_FILES
        || files.values().map(String::len).sum::<usize>() > archive::MAX_BYTES
    {
        return failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            "package exceeds import limits; download a single version",
        );
    }
    match archive::zip_files(&files) {
        Ok(bytes) => {
            let suffix = q
                .version
                .map(|n| format!("-v{n}"))
                .unwrap_or_else(|| "-working".into());
            let name: String = id
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(80)
                .collect();
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "application/zip".to_string()),
                    (header::ETAG, format!("\"{archive_hash}\"")),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename=\"{name}{suffix}.air-eda.zip\""),
                    ),
                ],
                bytes,
            )
                .into_response()
        }
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
#[derive(Deserialize)]
pub struct ImportQuery {
    pub transfer_receipt: Option<String>,
    pub project_id: Option<String>,
    /// Bind the uploaded KiCad board to this project's schematic instead of
    /// reconstructing one from pad nets. The source project is only read.
    pub bind_schematic: Option<String>,
    /// Saved version of `bind_schematic`; omitted = its working state.
    /// Strings, because a flattened query cannot parse numbers or booleans.
    pub bind_version: Option<String>,
    /// Module the board realises when it is not the schematic's top.
    pub bind_root: Option<String>,
    /// content_hash of that version, or current_hash of the working state.
    pub bind_expected_hash: Option<String>,
    /// Comma-separated refdes whose board footprint the schematic lacks.
    pub bind_accept_board_footprints: Option<String>,
    /// "true": report whether the board binds; create nothing.
    pub dry_run: Option<String>,
    #[serde(flatten)]
    pub options: crate::workspace::CreateOptions,
}

/// The schematic project a board binds to, exactly as the caller reviewed it.
fn binding_schematic(
    state: &AppState,
    projects: &std::collections::HashMap<String, Project>,
    q: &ImportQuery,
    source: &str,
) -> Result<(Project, String, String), (StatusCode, String)> {
    let readable = crate::workspace::can_read_project(state, source, &state.workspace.account.id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if !readable || !projects.contains_key(source) {
        return Err((StatusCode::NOT_FOUND, "schematic project not found".into()));
    }
    let (files, label) = match q.bind_version.as_deref() {
        Some(raw) => {
            let version: i64 = raw.parse().map_err(|_| {
                (
                    StatusCode::BAD_REQUEST,
                    "bind_version must be a version number".into(),
                )
            })?;
            let history = read_versions(&state.project_db, source)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
            let snapshot = history
                .into_iter()
                .find(|s| s.meta.version == version)
                .ok_or_else(|| {
                    (
                        StatusCode::NOT_FOUND,
                        format!("version {version} not found"),
                    )
                })?;
            (snapshot.files, format!("v{version}"))
        }
        None => {
            let (_, files) = prepared(state, &projects[source])
                .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))?;
            (files, "working state".to_string())
        }
    };
    let hash = checksum(&files);
    if q.bind_expected_hash.as_deref() != Some(hash.as_str()) {
        return Err((
            StatusCode::CONFLICT,
            format!("bind_expected_hash does not match {source} {label} ({hash}); review that state and retry"),
        ));
    }
    let schematic =
        archive::files_project(&files).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let schematic = crate::schematic_binding::rooted(&schematic, q.bind_root.as_deref())
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok((schematic, hash, label))
}
pub async fn import_project(
    Query(q): Query<ImportQuery>,
    State(state): State<AppState>,
    bytes: Bytes,
) -> Response {
    let access = match crate::workspace::creation_access(&state, &q.options) {
        Ok(access) => access,
        Err(error) => return error.into_response(),
    };
    let mut zipped_board = None;
    // KiCad 6+ keeps net classes and board constraints in `<stem>.kicad_pro`
    // and custom rules in `<stem>.kicad_dru`, beside the board.
    let mut zipped_rules: (Option<String>, Option<String>) = (None, None);
    if bytes.starts_with(b"PK") {
        if let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(&bytes)) {
            let names: Vec<String> = zip
                .file_names()
                .filter(|n| n.ends_with(".kicad_pcb"))
                .map(str::to_owned)
                .collect();
            if names.len() > 1 {
                return failure(
                    StatusCode::BAD_REQUEST,
                    "ZIP contains multiple KiCad boards; upload a single .kicad_pcb",
                );
            }
            if let Some(name) = names.first() {
                use std::io::Read;
                let mut text = String::new();
                if let Err(e) = zip
                    .by_name(name)
                    .unwrap()
                    .take(64 * 1024 * 1024 + 1)
                    .read_to_string(&mut text)
                {
                    return failure(StatusCode::BAD_REQUEST, e);
                }
                if text.len() > 64 * 1024 * 1024 {
                    return failure(StatusCode::BAD_REQUEST, "KiCad board exceeds 64 MiB");
                }
                zipped_board = Some(text);
                let stem = name.trim_end_matches(".kicad_pcb").to_string();
                for (extension, slot) in [
                    (".kicad_pro", &mut zipped_rules.0),
                    (".kicad_dru", &mut zipped_rules.1),
                ] {
                    let Ok(entry) = zip.by_name(&format!("{stem}{extension}")) else {
                        continue;
                    };
                    let mut text = String::new();
                    if let Err(e) = entry.take(8 * 1024 * 1024 + 1).read_to_string(&mut text) {
                        return failure(StatusCode::BAD_REQUEST, e);
                    }
                    if text.len() > 8 * 1024 * 1024 {
                        return failure(
                            StatusCode::BAD_REQUEST,
                            format!("KiCad {extension} exceeds 8 MiB"),
                        );
                    }
                    *slot = Some(text);
                }
            }
        }
    }
    let raw_board = zipped_board.as_deref().or_else(|| {
        std::str::from_utf8(&bytes)
            .ok()
            .filter(|s| s.trim_start().starts_with("(kicad_pcb"))
    });
    let dry_run = match q.dry_run.as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => return failure(StatusCode::BAD_REQUEST, "dry_run must be true or false"),
    };
    if q.bind_schematic.is_none()
        && (dry_run
            || q.bind_version.is_some()
            || q.bind_root.is_some()
            || q.bind_expected_hash.is_some()
            || q.bind_accept_board_footprints.is_some())
    {
        return failure(
            StatusCode::BAD_REQUEST,
            "binding options need bind_schematic",
        );
    }
    if q.bind_schematic.is_some() && raw_board.is_none() {
        return failure(
            StatusCode::BAD_REQUEST,
            "bind_schematic needs a KiCad board (.kicad_pcb or a ZIP containing one)",
        );
    }
    let mut bound_message = None;
    let mut files = if let Some(content) = raw_board {
        let board = match crate::kicad_import::read_with_project(
            content,
            zipped_rules.0.as_deref(),
            zipped_rules.1.as_deref(),
        ) {
            Ok(v) => v,
            Err(e) => return failure(StatusCode::BAD_REQUEST, e),
        };
        let board = if let Some(source) = q.bind_schematic.as_deref() {
            let (schematic, hash, label) = {
                let projects = state.projects.read().await;
                let _libraries = state.library_write.lock().await;
                match binding_schematic(&state, &projects, &q, source) {
                    Ok(v) => v,
                    Err((status, message)) => return failure(status, message),
                }
            };
            let accept: Vec<String> = q
                .bind_accept_board_footprints
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_string)
                .collect();
            let (report, bound) = crate::schematic_binding::bind(&schematic, &board, &accept);
            let summary = json!({"bindable": report.bindable, "schematic": source, "schematic_state": label, "schematic_hash": hash, "root": schematic.schematic.top_module_id, "report": report});
            if dry_run {
                return Json(summary).into_response();
            }
            let Some(bound) = bound else {
                let mut body = summary;
                body["error"] =
                    json!("the board does not bind to this schematic; nothing was created");
                return (StatusCode::UNPROCESSABLE_ENTITY, Json(body)).into_response();
            };
            bound_message = Some(format!(
                "Bound KiCad board to {source} {label} (root {}, schematic {hash})",
                schematic.schematic.top_module_id
            ));
            bound
        } else {
            board
        };
        match archive::project_files(&board) {
            Ok(v) => v,
            Err(e) => return failure(StatusCode::BAD_REQUEST, e),
        }
    } else {
        match archive::unzip_files(&bytes) {
            Ok(v) => v,
            Err(e) => return failure(StatusCode::BAD_REQUEST, e),
        }
    };
    let mut imported_history = Vec::new();
    if let Some(index) = files.remove("history/index.json") {
        let metas: Vec<Version> = match serde_json::from_str(&index) {
            Ok(v) => v,
            Err(e) => return failure(StatusCode::BAD_REQUEST, e),
        };
        let mut parent = None;
        for meta in metas {
            if meta.version != parent.unwrap_or(0) + 1
                || meta.parent != parent
                || meta.message.len() > 2000
            {
                return failure(StatusCode::BAD_REQUEST, "invalid history chain");
            }
            let prefix = format!("history/v{}/", meta.version);
            let paths: Vec<_> = files
                .keys()
                .filter(|p| p.starts_with(&prefix))
                .cloned()
                .collect();
            let history_files: Files = paths
                .into_iter()
                .map(|p| {
                    let raw = files.remove(&p).unwrap();
                    (p[prefix.len()..].into(), raw)
                })
                .collect();
            if checksum(&history_files) != meta.content_hash {
                return failure(StatusCode::BAD_REQUEST, "history checksum mismatch");
            }
            if let Err(e) = archive::files_project(&history_files) {
                return failure(StatusCode::BAD_REQUEST, e);
            }
            parent = Some(meta.version);
            imported_history.push(Snapshot {
                meta,
                files: history_files,
            });
        }
    }
    let mut project = match archive::files_project(&files) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::BAD_REQUEST, e),
    };
    let source_id = project.id.clone();
    let id = q.project_id.unwrap_or_else(|| {
        format!(
            "import-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )
    });
    if id.trim().is_empty()
        || id.len() > 200
        || id.chars().any(char::is_control)
        || id.contains(['/', '\\'])
    {
        return failure(StatusCode::BAD_REQUEST, "invalid project id");
    }
    project.id = id.clone();
    crate::design_routes::official_3d::pin(&mut project);
    for s in &mut imported_history {
        let mut p = archive::files_project(&s.files).unwrap();
        if p.id != source_id {
            return failure(
                StatusCode::BAD_REQUEST,
                "history belongs to a different project",
            );
        }
        p.id = id.clone();
        s.files = archive::project_files(&p).unwrap();
        s.meta.content_hash = checksum(&s.files);
    }
    let mut projects = state.projects.write().await;
    if projects.contains_key(&id) || state.project_db.contains(&id) {
        return failure(
            StatusCode::CONFLICT,
            "project id already exists; import using a new id",
        );
    }
    if imported_history.is_empty() {
        imported_history.push(snapshot(
            archive::project_files(&project).unwrap(),
            None,
            bound_message.unwrap_or_else(|| {
                if q.transfer_receipt.as_deref() == Some("1") {
                    format!("Desktop transfer {}", checksum(&files))
                } else {
                    format!("Imported from {source_id}")
                }
            }),
        ));
    }
    if let Err(e) = crate::workspace::with_creation(access, || {
        commit(&state.project_db, &project, &imported_history)
    }) {
        return failure(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let imported_hash = checksum(&archive::project_files(&project).unwrap());
    let revision = state.announce_revision(&project);
    projects.insert(id.clone(), project);
    (
        StatusCode::CREATED,
        crate::revision_header(revision),
        Json(json!({"id":id,"source_id":source_id,"version_count":imported_history.len(),"current_hash":imported_hash})),
    )
        .into_response()
}
/// Upgrade an untouched board-first import without deleting its identity/history or schematic layout.
/// A refresh redraws imported text with AIR-eda's stroke fonts. Text that an
/// earlier import drew with KiCad's own font, and whose attributes are
/// unchanged (same identity and shown text), keeps that geometry. The import
/// report then counts only the texts actually redrawn.
fn keep_kicad_text_geometry(
    current: &[core_rs::BoardText],
    refreshed: &mut [core_rs::BoardText],
    report: Option<&mut core_rs::CadImportReport>,
) {
    for text in refreshed.iter_mut() {
        if let Some(old) = current.iter().find(|old| {
            old.id == text.id
                && old.shown_text == text.shown_text
                && old.geometry_engine.starts_with("KiCad ")
                && !old.strokes.is_empty()
        }) {
            text.strokes = old.strokes.clone();
            text.geometry_engine = old.geometry_engine.clone();
        }
    }
    let redrawn = refreshed
        .iter()
        .filter(|t| t.geometry_engine == stroke_text_rs::ENGINE && !t.strokes.is_empty())
        .count();
    if let Some(report) = report {
        if redrawn == 0 {
            report
                .findings
                .retain(|f| f.code != "TEXT_FONT_SUBSTITUTED");
        } else if let Some(finding) = report
            .findings
            .iter_mut()
            .find(|f| f.code == "TEXT_FONT_SUBSTITUTED")
        {
            finding.count = redrawn;
        }
    }
}

/// Edits to the imported board/library must be merged explicitly, never overwritten by re-import.
#[derive(Deserialize)]
pub struct RefreshKicadQuery {
    pub expected_hash: String,
}
pub async fn refresh_kicad_import(
    Path(id): Path<String>,
    Query(q): Query<RefreshKicadQuery>,
    State(state): State<AppState>,
    bytes: Bytes,
) -> Response {
    let content = match std::str::from_utf8(&bytes) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::BAD_REQUEST, e),
    };
    let source = match crate::kicad_import::read_with_text(content) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::BAD_REQUEST, e),
    };
    let mut projects = state.projects.write().await;
    let Some(current) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let _libraries = state.library_write.lock().await;
    let (current, files) = match prepared(&state, current) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    if checksum(&files) != q.expected_hash {
        return failure(
            StatusCode::CONFLICT,
            "project changed; reload before refreshing the import",
        );
    }
    let history = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(first) = history
        .iter()
        .filter(|s| {
            s.meta.message == "Imported from kicad-import"
                || s.meta.message == "Refresh KiCad graphics and import evidence"
        })
        .max_by_key(|s| s.meta.version)
    else {
        return failure(
            StatusCode::CONFLICT,
            "only original KiCad board imports can be refreshed",
        );
    };
    let mut base = match archive::files_project(&first.files) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    crate::design_routes::official_3d::pin(&mut base);
    let equal = |a: &Value, b: &Value| a == b;
    let current_value = serde_json::to_value(&current).unwrap();
    let base_value = serde_json::to_value(&base).unwrap();
    let source_value = serde_json::to_value(&source).unwrap();
    if !equal(&current_value["design_rules"], &base_value["design_rules"])
        || !equal(&current_value["board"], &base_value["board"])
        || !equal(&current_value["library"], &base_value["library"])
        || !equal(
            &current_value["schematic"]["components"],
            &base_value["schematic"]["components"],
        )
        || !equal(
            &current_value["schematic"]["nets"],
            &base_value["schematic"]["nets"],
        )
    {
        return failure(StatusCode::CONFLICT,"imported board, library or connectivity was edited; automatic refresh would overwrite edits");
    }
    // For legacy imports without a recorded source hash, prove every original physical object.
    for field in ["parts", "vias", "zones", "keepouts"] {
        if current_value["board"][field] != source_value["board"][field] {
            return failure(
                StatusCode::CONFLICT,
                format!("source {field} differs from the original import"),
            );
        }
    }
    if current_value["schematic"]["components"] != source_value["schematic"]["components"]
        || current_value["schematic"]["nets"] != source_value["schematic"]["nets"]
    {
        return failure(
            StatusCode::CONFLICT,
            "source connectivity differs from the original import",
        );
    }
    if current.import_report.as_ref().is_some_and(|r| {
        Some(&r.source_sha256) != source.import_report.as_ref().map(|r| &r.source_sha256)
    }) {
        return failure(
            StatusCode::CONFLICT,
            "source hash differs from the original import",
        );
    }
    for (key, fp) in &current.library.footprints {
        if source
            .library
            .footprints
            .get(key)
            .is_none_or(|new| new["pads"] != fp["pads"])
        {
            return failure(
                StatusCode::CONFLICT,
                "source pads differ from the original import",
            );
        }
    }
    let canonical_layer = |s: &str| match s {
        "silkscreen" | "F.SilkS" => "front_silkscreen".to_string(),
        "silkscreen_back" | "B.SilkS" => "back_silkscreen".to_string(),
        _ => s.to_string(),
    };
    for old in &current.board.traces {
        let Some(new) = source.board.traces.iter().find(|t| t.id == old.id) else {
            return failure(
                StatusCode::CONFLICT,
                "source omits an existing imported trace",
            );
        };
        let mut normalized = old.clone();
        normalized.layer = canonical_layer(&old.layer);
        if serde_json::to_value(&normalized).unwrap() != serde_json::to_value(new).unwrap() {
            return failure(
                StatusCode::CONFLICT,
                "source trace geometry differs from the original import",
            );
        }
    }
    if source
        .board
        .traces
        .iter()
        .filter(|t| t.net_name.is_some())
        .count()
        != current
            .board
            .traces
            .iter()
            .filter(|t| t.net_name.is_some())
            .count()
    {
        return failure(
            StatusCode::CONFLICT,
            "source copper differs from the original import",
        );
    }
    let mut updated = current.clone();
    if source.board.texts.len() < current.board.texts.len()
        || source.board.mask_graphics.len() < current.board.mask_graphics.len()
        || (current.board.imported_zone_fills.is_some()
            && source.board.imported_zone_fills.is_none())
    {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "native conversion would lose retained source geometry; refresh was not applied",
        );
    }
    if current
        .board
        .copper_graphics
        .iter()
        .any(|g| !source.board.copper_graphics.iter().any(|s| s == g))
    {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "native conversion would change or lose retained footprint copper",
        );
    }
    updated.board.traces = source.board.traces;
    updated.board.texts = source.board.texts;
    let mut import_report = source.import_report;
    keep_kicad_text_geometry(
        &current.board.texts,
        &mut updated.board.texts,
        import_report.as_mut(),
    );
    updated.board.mask_graphics = source.board.mask_graphics;
    updated.board.copper_graphics = source.board.copper_graphics;
    updated.board.imported_zone_fills = source.board.imported_zone_fills;
    updated.design_rules = source.design_rules;
    updated.board.soldermask_expansion = source.board.soldermask_expansion;
    for rule in &mut updated.constraints.rules {
        if rule == crate::kicad_import::LEGACY_IMPORT_RULE {
            *rule = crate::kicad_import::IMPORT_RULE.into();
        }
    }
    updated.library = source.library;
    updated.import_report = import_report;
    updated
        .constraints
        .rules
        .retain(|r| !r.starts_with("KiCad board import:"));
    updated.constraints.rules.extend(source.constraints.rules);
    let mut snapshots = Vec::new();
    let mut parent = history.iter().map(|s| s.meta.version).max();
    if history
        .iter()
        .max_by_key(|s| s.meta.version)
        .is_none_or(|s| s.meta.content_hash != checksum(&files))
    {
        snapshots.push(snapshot(
            files,
            parent,
            "Before KiCad importer refresh".into(),
        ));
        parent = Some(snapshots.last().unwrap().meta.version);
    }
    let updated_files = match archive::project_files(&updated) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    snapshots.push(snapshot(
        updated_files,
        parent,
        "Refresh KiCad graphics and import evidence".into(),
    ));
    if let Err(e) = commit(&state.project_db, &updated, &snapshots) {
        return failure(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let revision = state.announce_revision(&updated);
    let version = snapshots.last().unwrap().meta.version;
    projects.insert(id.clone(), updated);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(json!({"id":id,"version":version,"refreshed":true})),
    )
        .into_response()
}
#[derive(Deserialize)]
pub struct DiffQuery {
    pub to: Option<i64>,
}
pub async fn diff_version(
    Path((id, n)): Path<(String, i64)>,
    Query(q): Query<DiffQuery>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let _libraries = state.library_write.lock().await;
    let versions = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(base) = versions.iter().find(|s| s.meta.version == n) else {
        return failure(StatusCode::NOT_FOUND, "version not found");
    };
    let target = if let Some(n) = q.to {
        match versions.iter().find(|s| s.meta.version == n) {
            Some(s) => s.files.clone(),
            None => return failure(StatusCode::NOT_FOUND, "target version not found"),
        }
    } else {
        match prepared(&state, project) {
            Ok((_, f)) => f,
            Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
        }
    };
    let paths: std::collections::BTreeSet<_> = base.files.keys().chain(target.keys()).collect();
    let changes:Vec<_>=paths.into_iter().filter(|p|base.files.get(*p)!=target.get(*p)).map(|path|json!({"path":path,"kind":if !base.files.contains_key(path){"added"}else if !target.contains_key(path){"removed"}else{"modified"},"before":base.files.get(path),"after":target.get(path)})).collect();
    Json(json!({"from":n,"to":q.to,"current_hash":checksum(&target),"files":changes}))
        .into_response()
}
#[derive(Deserialize)]
pub struct RestoreRequest {
    pub expected_hash: String,
}
pub async fn restore_version(
    Path((id, n)): Path<(String, i64)>,
    State(state): State<AppState>,
    Json(req): Json<RestoreRequest>,
) -> Response {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let _libraries = state.library_write.lock().await;
    let (_, working) = match prepared(&state, project) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    if req.expected_hash != checksum(&working) {
        return failure(
            StatusCode::CONFLICT,
            "project changed; review differences again before restoring",
        );
    }
    let versions = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let Some(old) = versions.iter().find(|s| s.meta.version == n) else {
        return failure(StatusCode::NOT_FOUND, "version not found");
    };
    let candidate = match archive::files_project(&old.files) {
        Ok(p) => p,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    replace_snapshot(
        &state,
        project,
        candidate,
        working,
        old.files.clone(),
        &versions,
        "Before version restore (automatic checkpoint)",
        format!("Restored from v{n}"),
    )
    .await
}

pub async fn receive_archive(
    Path(id): Path<String>,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    bytes: Bytes,
) -> Response {
    let Some(expected) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok()) else {
        return failure(StatusCode::PRECONDITION_REQUIRED, "If-Match is required");
    };
    let mut candidate =
        match archive::unzip_files(&bytes).and_then(|files| archive::files_project(&files)) {
            Ok(p) => p,
            Err(e) => return failure(StatusCode::BAD_REQUEST, e),
        };
    candidate.id = id.clone();
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    if let Err((status, why)) = crate::edition::check_transfer_target(&state, &id, &headers) {
        return failure(status, why);
    }
    let _libraries = state.library_write.lock().await;
    let (_, working) = match prepared(&state, project) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    let (candidate, files) = match prepared(&state, &candidate) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    let working_hash = checksum(&working);
    if checksum(&files) == working_hash {
        return Json(json!({"version":{"content_hash":working_hash}})).into_response();
    }
    if expected != format!("\"{}\"", working_hash) {
        return failure(
            StatusCode::PRECONDITION_FAILED,
            "更新先が変更されています。別のコピーとして取り込んでください。",
        );
    }
    let versions = match read_versions(&state.project_db, &id) {
        Ok(v) => v,
        Err(e) => return failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    replace_snapshot(
        &state,
        project,
        candidate,
        working,
        files,
        &versions,
        "Before project transfer",
        "Transferred project archive".into(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn replace_snapshot(
    state: &AppState,
    project: &mut Project,
    candidate: Project,
    working: Files,
    files: Files,
    versions: &[Snapshot],
    checkpoint_message: &str,
    message: String,
) -> Response {
    let mut parent = versions.first().map(|s| s.meta.version);
    let mut added = Vec::new();
    if versions
        .first()
        .is_none_or(|s| s.meta.content_hash != checksum(&working))
    {
        let saved = snapshot(working, parent, checkpoint_message.into());
        parent = Some(saved.meta.version);
        added.push(saved);
    }
    let restored = snapshot(files, parent, message);
    let meta = restored.meta.clone();
    added.push(restored);
    if let Err(e) = commit(&state.project_db, &candidate, &added) {
        return failure(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    *project = candidate;
    state.project_history.write().await.remove(&project.id);
    let revision = state.announce_revision(project);
    (
        StatusCode::OK,
        crate::revision_header(revision),
        Json(json!({"version":meta,"project":project})),
    )
        .into_response()
}
pub async fn get_project_component(
    Path((id, component)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(p) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    match archive::component_record(p, &state.paths.root, &component) {
        Some(v) => Json(v).into_response(),
        None => failure(StatusCode::NOT_FOUND, "component not found"),
    }
}
#[derive(Deserialize)]
pub struct FootprintQuery {
    pub r#ref: String,
}
pub async fn get_project_footprint(
    Path(id): Path<String>,
    Query(q): Query<FootprintQuery>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(p) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    if let Some(v) = p.library.footprints.get(&q.r#ref) {
        return Json(v.clone()).into_response();
    }
    match state.footprint_geometry.read().await.get(&q.r#ref) {
        Some(v) => Json(v.clone()).into_response(),
        None => failure(StatusCode::NOT_FOUND, "footprint not found"),
    }
}
