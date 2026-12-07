//! Browser-approved device pairing. MCP receives download metadata, never runner keys.
use super::{
    policy::BUILD,
    store::{now, Store},
};
use crate::{auth::State, AppState};
use axum::{
    extract::{Path, Query},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
fn error(code: StatusCode, message: impl ToString) -> Response {
    (code, Json(json!({"error":message.to_string()}))).into_response()
}
fn reply(v: Value) -> Response {
    ([("cache-control", "no-store")], Json(v)).into_response()
}
fn random() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|v| format!("{v:02x}")).collect())
}
fn open(state: &AppState) -> Result<Store, String> {
    let s = Store::open(&state.analysis_dir)?;
    s.conn.execute_batch("CREATE TABLE IF NOT EXISTS pc_pairings(id TEXT PRIMARY KEY,device_hash TEXT UNIQUE NOT NULL,project TEXT NOT NULL,expires INTEGER NOT NULL,owner TEXT,build TEXT NOT NULL);").map_err(|e|e.to_string())?;
    s.conn
        .execute("DELETE FROM pc_pairings WHERE expires<?1", [now()])
        .map_err(|e| e.to_string())?;
    Ok(s)
}
fn origin(state: &AppState) -> Result<String, String> {
    let origin = crate::edition::origin(state);
    let raw = origin.or_else(|| std::env::var("AIR_EDA_PUBLIC_ORIGIN").ok())
        .unwrap_or_else(|| "http://127.0.0.1:15173".into());
    super::pc_app::valid_server(&raw)
}
fn editable(state: &AppState, id: &str) -> bool {
    crate::workspace::can_run_analysis(state, id, &state.workspace.account.id).unwrap_or(false)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    project_id: String,
    build: String,
}
pub async fn start(State(state): State<AppState>, Json(req): Json<Start>) -> Response {
    if state.analysis_policy.mode != "local" {
        return error(StatusCode::SERVICE_UNAVAILABLE, "PC解析は無効です。");
    }
    if req.build != BUILD {
        return error(StatusCode::CONFLICT, "解析アプリを更新してください。");
    }
    if !crate::workspace::valid_id(&req.project_id) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid project id");
    }
    let result = (|| -> Result<Value, String> {
        let mut s = open(&state)?;
        let tx = s
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM pc_pairings", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if count >= 32 {
            return Err("接続待ちが多いため、数分後に再試行してください。".into());
        }
        let device = random()?;
        let id = random()?[..24].to_string();
        let expires = now() + 600;
        tx.execute(
            "INSERT INTO pc_pairings VALUES (?1,?2,?3,?4,NULL,?5)",
            params![
                id,
                crate::project_archive::hash(device.as_bytes()),
                req.project_id,
                expires,
                BUILD
            ],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        let mut url = url::Url::parse(&origin(&state)?).map_err(|e| e.to_string())?;
        url.query_pairs_mut()
            .append_pair("project", &req.project_id)
            .append_pair("pc_pair", &id);
        Ok(
            json!({"device_code":device,"pair_id":id,"verification_uri":url.as_str(),"expires":expires,"interval":3}),
        )
    })();
    match result {
        Ok(v) => reply(v),
        Err(e) => error(StatusCode::TOO_MANY_REQUESTS, e),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Poll {
    device_code: String,
}
pub async fn poll(State(state): State<AppState>, Json(req): Json<Poll>) -> Response {
    if req.device_code.len() != 64 {
        return error(StatusCode::UNAUTHORIZED, "invalid device code");
    }
    if state.analysis_policy.mode != "local" {
        return error(StatusCode::SERVICE_UNAVAILABLE, "PC解析は無効です。");
    }
    let result = (|| -> Result<Value, String> {
        let mut s = open(&state)?;
        let tx = s
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let row:Option<(String,String,Option<String>,String)>=tx.query_row("SELECT id,project,owner,build FROM pc_pairings WHERE device_hash=?1 AND expires>?2",params![crate::project_archive::hash(req.device_code.as_bytes()),now()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|e|e.to_string())?;
        let (pair, project, owner, build) =
            row.ok_or("接続要求が失効しました。アプリから再接続してください。")?;
        if build != BUILD {
            return Err("解析アプリを更新してください。".into());
        }
        let Some(owner) = owner else {
            return Ok(json!({"status":"pending"}));
        };
        if !crate::workspace::can_run_analysis(&state, &project, &owner)? {
            return Err("プロジェクトの編集権限がありません。".into());
        }
        let count:i64=tx.query_row("SELECT COUNT(*) FROM runners WHERE project=?1 AND owner=?2 AND revoked=0 AND expires>?3",params![project,owner,now()],|r|r.get(0)).map_err(|e|e.to_string())?;
        if count >= 3 {
            return Err("接続は3台までです。Webで不要な接続を解除してください。".into());
        }
        let id = random()?;
        let token = random()?;
        let expires = now() + 30 * 86400;
        tx.execute("INSERT INTO runners(id,project,owner,token_hash,created,expires) VALUES (?1,?2,?3,?4,?5,?6)",params![id,project,owner,crate::project_archive::hash(token.as_bytes()),now(),expires]).map_err(|e|e.to_string())?;
        tx.execute("DELETE FROM pc_pairings WHERE id=?1", [pair])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(
            json!({"status":"approved","config":{"server":origin(&state)?,"project_id":project,"id":id,"token":token,"expires":expires,"protocol":1,"build":BUILD}}),
        )
    })();
    match result {
        Ok(v) => reply(v),
        Err(e) => error(StatusCode::CONFLICT, e),
    }
}
pub async fn details(
    Path((id, pair)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Response {
    if !editable(&state, &id) {
        return error(StatusCode::FORBIDDEN, "プロジェクトの編集権限が必要です。");
    }
    let result = (|| -> Result<Value, String> {
        let s = open(&state)?;
        let row: Option<(i64, bool)> = s
            .conn
            .query_row(
                "SELECT expires,owner IS NOT NULL FROM pc_pairings WHERE id=?1 AND project=?2",
                params![pair, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let (expires, approved) =
            row.ok_or("接続要求が失効しました。アプリから再接続してください。")?;
        Ok(json!({"project_id":id,"pair_id":pair,"expires":expires,"approved":approved}))
    })();
    match result {
        Ok(v) => reply(v),
        Err(e) => error(StatusCode::NOT_FOUND, e),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    allow: bool,
}
pub async fn decide(
    Path((id, pair)): Path<(String, String)>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Decision>,
) -> Response {
    // A tool bearer token cannot silently approve another credential, even with write scope.
    if headers.contains_key("authorization") || state.mcp_scopes.is_some() {
        return error(StatusCode::FORBIDDEN, "Web画面で許可してください。");
    }
    let same_origin = origin(&state).ok();
    if headers.get("origin").and_then(|h| h.to_str().ok()) != same_origin.as_deref() {
        return error(StatusCode::FORBIDDEN, "invalid authorization origin");
    }
    if !editable(&state, &id) {
        return error(StatusCode::FORBIDDEN, "プロジェクトの編集権限が必要です。");
    }
    if state.analysis_policy.mode != "local" {
        return error(StatusCode::SERVICE_UNAVAILABLE, "PC解析は無効です。");
    }
    let result = (|| -> Result<usize, String> {
        let s = open(&state)?;
        if req.allow {s.conn.execute("UPDATE pc_pairings SET owner=?3 WHERE id=?1 AND project=?2 AND owner IS NULL AND build=?4",params![pair,id,state.workspace.account.id,BUILD])}
  else {s.conn.execute("DELETE FROM pc_pairings WHERE id=?1 AND project=?2 AND owner IS NULL",params![pair,id])}.map_err(|e|e.to_string())
    })();
    match result {
        Ok(1) => reply(json!({"approved":req.allow})),
        Ok(_) => error(
            StatusCode::CONFLICT,
            "接続要求は承認済み、または失効しています。",
        ),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
#[derive(Deserialize)]
pub struct PackageQuery {
    platform: Option<String>,
}
pub async fn package(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(q): Query<PackageQuery>,
) -> Response {
    if !editable(&state, &id) {
        return error(StatusCode::FORBIDDEN, "プロジェクトの編集権限が必要です。");
    }
    let result = (|| -> Result<Value, String> {
        let path = std::env::var("AIR_EDA_PC_APP_MANIFEST")
            .map_err(|_| "解析アプリはまだ配布されていません。")?;
        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        let manifest: Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        if manifest["build"] != BUILD {
            return Err("解析アプリの配布を更新中です。".into());
        }
        let base = origin(&state)?;
        let packages: Vec<Value> = manifest["packages"]
            .as_array()
            .ok_or("invalid app manifest")?
            .iter()
            .filter(|p| {
                q.platform
                    .as_ref()
                    .is_none_or(|platform| p["platform"] == *platform)
            })
            .map(|p| {
                let mut v = p.clone();
                v["url"] = json!(format!(
                    "{}/downloads/analysis/{}",
                    base,
                    p["filename"].as_str().unwrap_or_default()
                ));
                v
            })
            .collect();
        let mut link = url::Url::parse("air-eda-analysis://connect").unwrap();
        link.query_pairs_mut()
            .append_pair("server", &base)
            .append_pair("project", &id);
        Ok(
            json!({"build":BUILD,"version":manifest["version"],"packages":packages,"server":base,"project_id":id,"launch_url":link.as_str(),"connect_arguments":["pc-app","connect","--server",base,"--project",id],"approval":"The user must approve in the browser. Never approve on their behalf or put runner credentials in chat.","instructions":"Download the matching package on the USER PC, verify SHA-256, extract it, then run its executable with connect_arguments. Use local OS execution permissions. Do not run on the MCP server. Check get_analysis_pc_status for connection. Unsupported platforms have no package."}),
        )
    })();
    match result {
        Ok(v) => reply(v),
        Err(e) => error(StatusCode::SERVICE_UNAVAILABLE, e),
    }
}

