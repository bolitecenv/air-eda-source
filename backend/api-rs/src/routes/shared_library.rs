//! Shared contributions: server-owned attribution, owner writes and durable prior revisions.
//! All callers hold library_write across this check and the actual replacement.
use super::{components::atomic_write, ApiError};
use crate::AppState;
use axum::http::StatusCode;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub(crate) fn check_scope(state: &AppState) -> Result<(), ApiError> {
    if state
        .mcp_scopes
        .as_ref()
        .is_some_and(|scope| !scope.split_whitespace().any(|s| s == "mcp:library:write"))
    {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "insufficient_scope: mcp:library:write が必要です。AI・MCP接続から再認証して共有ライブラリへの投稿を許可してください。"));
    }
    Ok(())
}

pub(crate) fn prepare(
    state: &AppState,
    path: &Path,
    submitted: &Value,
    create_only: bool,
) -> Result<Value, ApiError> {
    check_scope(state)?;
    let existing = match fs::read(path) {
        Ok(bytes) => Some(serde_json::from_slice::<Value>(&bytes).map_err(|_| {
            ApiError::new(
                StatusCode::CONFLICT,
                "Library record is invalid; it cannot be overwritten",
            )
        })?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Cannot read library record",
            ))
        }
    };
    if let Some(old) = &existing {
        if create_only {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "Library ID already exists. Choose a new ID or update your own contribution.",
            ));
        }
        if old.get("ref") != submitted.get("ref") || old.get("id") != submitted.get("id") {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "Library filename collision. Choose a different ID.",
            ));
        }
        if !crate::auth::is_administrator(state)
            && old["sharing"]["created_by"]["id"].as_str() != Some(&state.workspace.account.id)
        {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "この共有資産を更新できるのは作成者または管理者です。別のIDで新規登録してください。"));
        }
        if submitted["sharing"]["revision"]
            .as_u64()
            .is_some_and(|revision| Some(revision) != old["sharing"]["revision"].as_u64())
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "Library record changed; reload before editing",
            ));
        }
    }
    let mut record = submitted.clone();
    if state.auth.is_none() {
        if (create_only && existing.is_none())
            || existing.as_ref().is_some_and(|r| r["air_eda_created_locally"] == true)
        {
            record["air_eda_created_locally"] = json!(true);
        }
        return Ok(record);
    }
    let account = &state.workspace.account;
    let now = crate::db::now_secs();
    let creator = existing
        .as_ref()
        .map(|old| old["sharing"]["created_by"].clone())
        .unwrap_or_else(|| json!({"id": account.id, "name": account.name}));
    let created_at = existing
        .as_ref()
        .map(|old| old["sharing"]["created_at"].clone())
        .unwrap_or(json!(now));
    let revision = existing
        .as_ref()
        .and_then(|old| old["sharing"]["revision"].as_u64())
        .unwrap_or(0)
        + 1;
    record["sharing"] = json!({
        "visibility": "shared", "created_by": creator, "created_at": created_at,
        "updated_by": {"id": account.id, "name": account.name}, "updated_at": now,
        "revision": revision, "review_status": "unreviewed"
    });
    if record.get("id").is_some() {
        record["version"] = json!(existing
            .as_ref()
            .and_then(|old| old["version"].as_u64())
            .unwrap_or(0)
            .saturating_add(1));
    }
    if let Some(old) = existing {
        let bytes = serde_json::to_vec_pretty(&old).map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Cannot archive library record",
            )
        })?;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let history = path
            .parent()
            .unwrap()
            .join("history")
            .join(path.file_stem().unwrap());
        fs::create_dir_all(&history)
            .and_then(|_| atomic_write(&history.join(format!("{hash}.json")), &bytes))
            .map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Cannot preserve library history; no changes applied",
                )
            })?;
        record["sharing"]["previous_revision"] = json!(hash);
    }
    Ok(record)
}
