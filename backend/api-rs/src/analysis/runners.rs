//! Project/user-scoped pull protocol. Tokens cannot edit designs or run code on the API.
use super::{
    policy::{Policy, BUILD},
    store::{now, Store},
};
use crate::auth::State;
use crate::AppState;
use axum::{
    extract::Path,
    http::{HeaderMap, StatusCode},
    Json,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
type Api = Result<Json<Value>, (StatusCode, Json<Value>)>;
fn err(code: StatusCode, message: impl ToString) -> (StatusCode, Json<Value>) {
    (code, Json(json!({"error":message.to_string()})))
}
fn internal(e: impl ToString) -> (StatusCode, Json<Value>) {
    err(StatusCode::INTERNAL_SERVER_ERROR, e)
}
fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
#[derive(Clone)]
pub(super) struct Runner {
    pub id: String,
    pub project: String,
    pub owner: String,
}
impl Store {
    pub(super) fn create_runner(&mut self, project: &str, owner: &str) -> Result<Value, String> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM runners WHERE project=?1 AND owner=?2 AND revoked=0 AND expires>?3",params![project,owner,now()],|r|r.get(0)).map_err(|e|e.to_string())?;
        if count >= 3 {
            return Err(
                "接続キーはプロジェクトごとに3件までです。不要なキーを解除してください。".into(),
            );
        }
        let token = secret()?;
        let id = secret()?;
        tx.execute("INSERT INTO runners(id,project,owner,token_hash,created,expires) VALUES (?1,?2,?3,?4,?5,?6)",params![id,project,owner,crate::project_archive::hash(token.as_bytes()),now(),now()+30*86400]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(
            json!({"id":id,"token":token,"project_id":project,"expires":now()+30*86400,"protocol":1,"build":BUILD}),
        )
    }
    pub(super) fn runner(&self, token: &str) -> Result<Option<Runner>, String> {
        if token.len() != 64 {
            return Ok(None);
        }
        self.conn.query_row("SELECT id,project,owner FROM runners WHERE token_hash=?1 AND revoked=0 AND expires>?2",params![crate::project_archive::hash(token.as_bytes()),now()],|r|Ok(Runner{id:r.get(0)?,project:r.get(1)?,owner:r.get(2)?})).optional().map_err(|e|e.to_string())
    }
    pub(super) fn runners(&self, project: &str, owner: &str) -> Result<Vec<Value>, String> {
        let mut q = self.conn.prepare("SELECT id,created,expires,heartbeat,(SELECT extensions FROM runner_capabilities WHERE runner=runners.id) FROM runners WHERE project=?1 AND owner=?2 AND revoked=0 AND expires>?3 ORDER BY created DESC").map_err(|e|e.to_string())?;
        let rows = q.query_map(params![project,owner,now()],|r| { let h:i64=r.get(3)?; Ok(json!({"id":r.get::<_,String>(0)?,"created":r.get::<_,i64>(1)?,"expires":r.get::<_,i64>(2)?,"extensions":r.get::<_,Option<String>>(4)?.and_then(|s|serde_json::from_str::<Value>(&s).ok()),"connected":h>=now()-40})) }).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
        Ok(rows)
    }
    pub(super) fn revoke_runner(
        &mut self,
        project: &str,
        owner: &str,
        id: &str,
    ) -> Result<bool, String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let changed = tx
            .execute(
                "UPDATE runners SET revoked=1 WHERE id=?1 AND project=?2 AND owner=?3",
                params![id, project, owner],
            )
            .map_err(|e| e.to_string())?
            > 0;
        if changed {
            tx.execute("UPDATE jobs SET status='cancelled',finished=?1,error='Runner key revoked' WHERE status='running' AND id IN (SELECT job_id FROM job_policy WHERE runner=?2)",params![now(),id]).map_err(|e|e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }
    pub(super) fn local_available(&self, project: &str, owner: &str) -> Result<bool, String> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM runners WHERE project=?1 AND owner=?2 AND revoked=0 AND expires>?3 AND heartbeat>=?4)",params![project,owner,now(),now()-40],|r|r.get(0)).map_err(|e|e.to_string())
    }
    #[cfg(test)]
    pub(super) fn remote_claim(&mut self, r: &Runner, p: &Policy) -> Result<Value, String> {
        self.remote_claim_supported(r, p, None)
    }
    fn remote_claim_supported(
        &mut self,
        r: &Runner,
        p: &Policy,
        extensions: Option<&[String]>,
    ) -> Result<Value, String> {
        self.maintain(p)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let live: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runners WHERE id=?1 AND revoked=0 AND expires>?2)",
                params![r.id, now()],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !live {
            return Err("runner key revoked or expired".into());
        }
        tx.execute(
            "UPDATE runners SET heartbeat=?2 WHERE id=?1",
            params![r.id, now()],
        )
        .map_err(|e| e.to_string())?;
        if let Some(extensions) = extensions {
            tx.execute("INSERT INTO runner_capabilities VALUES (?1,?2) ON CONFLICT(runner) DO UPDATE SET extensions=excluded.extensions",params![r.id,serde_json::to_string(extensions).unwrap()]).map_err(|e|e.to_string())?;
        }
        let running: i64 = tx.query_row("SELECT COUNT(*) FROM jobs j JOIN job_policy m ON j.id=m.job_id WHERE j.status='running' AND m.owner=?1",[&r.owner],|row|row.get(0)).map_err(|e|e.to_string())?;
        let own: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM jobs j JOIN job_policy m ON j.id=m.job_id WHERE j.status='running' AND m.runner=?1)",[&r.id],|row|row.get(0)).map_err(|e|e.to_string())?;
        let row: Option<(String, String, u64)> = if running >= p.max_active_per_user || own {
            None
        } else {
            tx.query_row("SELECT j.id,j.input,m.timeout FROM jobs j JOIN job_policy m ON j.id=m.job_id WHERE j.status='queued' AND m.execution='local' AND m.owner=?1 AND j.project_id=?2 AND (?3 IS NULL OR j.extension IN (SELECT value FROM json_each(?3))) ORDER BY j.created,j.rowid LIMIT 1",params![r.owner,r.project,extensions.map(|v|serde_json::to_string(v).unwrap())],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).optional().map_err(|e|e.to_string())?
        };
        let result = if let Some((id, input, timeout)) = row {
            let claim = secret()?;
            tx.execute(
                "UPDATE jobs SET status='running',started=?2,lease=?3,claim=?4 WHERE id=?1",
                params![id, now(), now() + 60, claim],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE job_policy SET runner=?2 WHERE job_id=?1",
                params![id, r.id],
            )
            .map_err(|e| e.to_string())?;
            json!({"job":{"id":id,"claim":claim,"input":serde_json::from_str::<Value>(&input).map_err(|e|e.to_string())?,"timeout_seconds":timeout,"max_result_bytes":p.max_result_bytes,"build":BUILD}})
        } else {
            json!({"job":null})
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }
    fn owned_claim(&self, r: &Runner, id: &str, claim: &str) -> Result<bool, String> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM jobs j JOIN job_policy m ON m.job_id=j.id WHERE j.id=?1 AND j.claim=?2 AND j.project_id=?3 AND m.owner=?4 AND m.runner=?5)",params![id,claim,r.project,r.owner,r.id],|row|row.get(0)).map_err(|e|e.to_string())
    }
}
fn open(state: &AppState) -> Result<Store, (StatusCode, Json<Value>)> {
    Store::open(&state.analysis_dir).map_err(internal)
}
fn require_edit(
    state: &AppState,
    project: &str,
    user: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    if !crate::workspace::can_run_analysis(state, project, user).map_err(internal)? {
        return Err(err(
            StatusCode::FORBIDDEN,
            "project editing permission required",
        ));
    }
    Ok(())
}
fn authenticate(
    state: &AppState,
    store: &Store,
    headers: &HeaderMap,
) -> Result<Runner, (StatusCode, Json<Value>)> {
    let token = headers
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    let r = store
        .runner(token)
        .map_err(internal)?
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "runner key invalid or expired"))?;
    require_edit(state, &r.project, &r.owner)?;
    if state.analysis_policy.mode != "local" {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "PC解析は無効です。"));
    }
    Ok(r)
}
pub async fn create(
    Path(id): Path<String>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    // Fetch Metadata survives reverse proxies that rewrite Host. A browser
    // cannot forge Sec-Fetch-Site; non-browser clients still need the existing
    // authenticated deployment boundary. Older browsers fall back to Origin.
    match headers.get("sec-fetch-site").and_then(|h| h.to_str().ok()) {
        Some("same-origin" | "none") => {}
        Some(_) => {
            return Err(err(
                StatusCode::FORBIDDEN,
                "runner keys must be issued from the same origin",
            ))
        }
        None => {
            if let Some(origin) = headers.get("origin") {
                let host = headers
                    .get("host")
                    .and_then(|h| h.to_str().ok())
                    .unwrap_or("");
                let origin = origin.to_str().unwrap_or("");
                if host.is_empty()
                    || (origin != format!("https://{host}") && origin != format!("http://{host}"))
                {
                    return Err(err(
                        StatusCode::FORBIDDEN,
                        "runner keys must be issued from the same origin",
                    ));
                }
            }
        }
    }
    require_edit(&state, &id, &state.workspace.account.id)?;
    if state.analysis_policy.mode != "local" {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "PC解析は無効です。"));
    }
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(
            open(&state)?
                .create_runner(&id, &state.workspace.account.id)
                .map_err(|e| err(StatusCode::CONFLICT, e))?,
        ),
    ))
}
pub async fn list(Path(id): Path<String>, State(state): State<AppState>) -> Api {
    require_edit(&state, &id, &state.workspace.account.id)?;
    let store = open(&state)?;
    store.maintain(&state.analysis_policy).map_err(internal)?;
    Ok(Json(
        json!({"runners":store.runners(&id,&state.workspace.account.id).map_err(internal)?,"policy":state.analysis_policy,"build":BUILD}),
    ))
}
pub async fn revoke(
    Path((id, runner)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Api {
    require_edit(&state, &id, &state.workspace.account.id)?;
    Ok(Json(
        json!({"revoked":open(&state)?.revoke_runner(&id,&state.workspace.account.id,&runner).map_err(internal)?}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    build: String,
    #[serde(default)]
    extensions: Option<Vec<String>>,
}
pub async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Claim>,
) -> Api {
    if req
        .extensions
        .as_ref()
        .is_some_and(|v| v.len() > 16 || v.iter().any(|id| id.len() > 100))
    {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "invalid extensions"));
    }
    let mut store = open(&state)?;
    let r = authenticate(&state, &store, &headers)?;
    if req.build != BUILD {
        return Err(err(
            StatusCode::CONFLICT,
            "解析ランナーのバージョンがサーバーと異なります。対応する解析アプリへ更新してください。",
        ));
    }
    Ok(Json(
        store
            .remote_claim_supported(&r, &state.analysis_policy, req.extensions.as_deref())
            .map_err(internal)?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renew {
    job: String,
    claim: String,
    progress: Option<Value>,
}
pub async fn renew(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Renew>,
) -> Api {
    let store = open(&state)?;
    let r = authenticate(&state, &store, &headers)?;
    if !store
        .owned_claim(&r, &req.job, &req.claim)
        .map_err(internal)?
    {
        return Err(err(StatusCode::NOT_FOUND, "job claim not found"));
    }
    if req
        .progress
        .as_ref()
        .is_some_and(|v| v.to_string().len() > 128 * 1024)
    {
        return Err(err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "progress exceeds 128 KiB",
        ));
    }
    store.maintain(&state.analysis_policy).map_err(internal)?;
    let active=store.conn.execute("UPDATE jobs SET lease=?3 WHERE id=?1 AND claim=?2 AND status='running' AND lease>=?4 AND started+(SELECT timeout FROM job_policy WHERE job_id=?1)>=?4",params![req.job,req.claim,now()+60,now()]).map_err(internal)?>0;
    if active {
        store
            .conn
            .execute(
                "UPDATE runners SET heartbeat=?2 WHERE id=?1",
                params![r.id, now()],
            )
            .map_err(internal)?;
        store
            .conn
            .execute(
                "UPDATE job_policy SET progress=?2 WHERE job_id=?1",
                params![req.job, req.progress.map(|v| v.to_string())],
            )
            .map_err(internal)?;
    }
    Ok(Json(json!({"active":active})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    job: String,
    claim: String,
    result: Option<Box<serde_json::value::RawValue>>,
    error: Option<String>,
    metrics: Option<Value>,
}
fn validate_result(extension: &str, raw: &str) -> Result<(), String> {
    // Ignore mesh entries while parsing: no tree of hundreds of thousands of
    // Value allocations on the API for a result computed on a user's PC.
    #[derive(Deserialize)]
    struct Header {
        status: String,
        case_id: Option<String>,
        fingerprint: Option<String>,
        manufacturing_release: Option<bool>,
        cells: Option<Vec<serde::de::IgnoredAny>>,
        layers: Option<Vec<String>>,
        max_temperature_c: Option<f64>,
        dc_reports: Option<Vec<serde::de::IgnoredAny>>,
        samples: Option<Vec<serde::de::IgnoredAny>>,
        convergence: Option<std::collections::BTreeMap<String, serde::de::IgnoredAny>>,
        mesh: Option<std::collections::BTreeMap<String, serde::de::IgnoredAny>>,
    }
    let h: Header = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if !matches!(h.status.as_str(), "estimated" | "unverified")
        || h.manufacturing_release == Some(true)
    {
        return Err("invalid analysis result status/release claim".into());
    }
    let valid = match extension {
        super::types::THERMAL => {
            h.cells.is_some() && h.layers.is_some() && h.max_temperature_c.is_some()
        }
        super::types::DC => h.dc_reports.is_some(),
        super::types::DC_FIELD => {
            h.case_id.is_some() && h.fingerprint.is_some() && h.layers.is_some()
        }
        super::emc::ID => h.samples.is_some() && h.convergence.is_some() && h.mesh.is_some(),
        _ => false,
    };
    if !valid {
        return Err("result does not match the job's extension".into());
    }
    Ok(())
}
pub async fn finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<Finish>,
) -> Api {
    let store = open(&state)?;
    let r = authenticate(&state, &store, &headers)?;
    if !store
        .owned_claim(&r, &req.job, &req.claim)
        .map_err(internal)?
    {
        return Err(err(StatusCode::NOT_FOUND, "job claim not found"));
    }
    if req.result.is_some() == req.error.is_some() {
        return Err(err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "provide exactly one of result or error",
        ));
    }
    if req
        .metrics
        .as_ref()
        .is_some_and(|v| v.to_string().len() > 4096)
        || req.error.as_ref().is_some_and(|e| e.len() > 4096)
    {
        return Err(err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "metrics/error too large",
        ));
    }
    let (extension, status, saved, error): (String, String, Option<String>, Option<String>) = store
        .conn
        .query_row(
            "SELECT extension,status,result,error FROM jobs WHERE id=?1",
            [&req.job],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(internal)?;
    if let Some(result) = &req.result {
        if result.get().len() > state.analysis_policy.max_result_bytes {
            return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "result exceeds limit"));
        }
        validate_result(&extension, result.get())
            .map_err(|e| err(StatusCode::UNPROCESSABLE_ENTITY, e))?;
    }
    // Lost HTTP response may be retried, but a finished result can never change.
    if ["succeeded", "failed"].contains(&status.as_str()) {
        return Ok(Json(
            json!({"accepted":saved.as_deref()==req.result.as_ref().map(|v|v.get()) && error==req.error}),
        ));
    }
    let result = req
        .result
        .map(|r| r.get().to_owned())
        .ok_or_else(|| req.error.unwrap_or_else(|| "runner failed".into()));
    let accepted = store
        .finish_raw(&req.job, &req.claim, result)
        .map_err(internal)?;
    if accepted {
        store
            .conn
            .execute(
                "UPDATE job_policy SET metrics=?2,progress=NULL WHERE job_id=?1",
                params![req.job, req.metrics.map(|m| m.to_string())],
            )
            .map_err(internal)?;
    }
    Ok(Json(json!({"accepted":accepted})))
}
