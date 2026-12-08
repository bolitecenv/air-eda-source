//! Live edits are durable, named work with content-addressed recovery points.
//! The project row, snapshots, ledger and activity cursor commit in one SQLite
//! transaction. A stopped or stale AI activity can never commit another edit.
use crate::auth::State;
use crate::{project_versions::failure, AppState};
use axum::{
    extract::{Path, Query, Request},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use core_rs::Project;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

/// Store, project ID, failure message, and the durable sequence to restore.
type ActivityFailure = (AppState, String, String, i64);

#[derive(Clone, Default)]
pub(crate) struct WriteContext {
    activity_id: Option<String>,
    project_id: Option<String>,
    source: String,
    title: String,
    /// The hand-routed track this write belongs to, when the editor names one.
    route_session: Option<String>,
    failure: Arc<Mutex<Option<ActivityFailure>>>,
    history_before: Arc<Mutex<BTreeMap<String, crate::projects::ProjectHistory>>>,
}
tokio::task_local! { pub(crate) static WRITE_CONTEXT: WriteContext; }

pub(crate) fn capture_context() -> WriteContext {
    WRITE_CONTEXT.try_with(Clone::clone).unwrap_or_default()
}
/// History key shared by every write of one hand-routed track (its legs, a
/// via, taking that via back), so one undo takes the whole track back. Each
/// click and layer change used to be its own step, and undoing through a via
/// that had been placed and removed put it back before removing it again.
pub(crate) fn route_merge_key() -> Option<String> {
    WRITE_CONTEXT
        .try_with(|context| context.route_session.clone())
        .ok()
        .flatten()
        .map(|session| format!("interactive-route:{session}"))
}
pub(crate) fn remember_history(id: &str, history: &crate::projects::ProjectHistory) {
    let _ = WRITE_CONTEXT.try_with(|context| {
        context
            .history_before
            .lock()
            .unwrap()
            .entry(id.to_string())
            .or_insert_with(|| history.clone());
    });
}
/// The editor's missing-placement fallback is a consequence of the current
/// edit, not a manual intervention. Bind it to live work before planning so a
/// subsequent Stop/manual edit still rejects the eventual commit.
pub(crate) fn automatic_layout_context(state: &AppState, id: &str) -> Result<WriteContext, String> {
    let mut context = capture_context();
    if context.source != "automatic" {
        return Ok(context);
    }
    let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
    let current = sequence(&conn, id)?;
    let group: Option<(String,String,i64)> = conn.query_row(
        "SELECT id,status,last_seq FROM project_activity_groups WHERE project_id=?1 ORDER BY rowid DESC LIMIT 1",
        [id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|e|e.to_string())?;
    match group {
        Some((group, status, last)) if status == "running" && last == current => {
            context.activity_id = Some(group);
            context.source = "ai".into();
        }
        Some((_, status, last))
            if status == "running" || (status == "stopped" && last == current) =>
        {
            return Err("activity automatic layout is paused; no edit applied".into());
        }
        _ => {
            context.activity_id = None;
            context.source = "system".into();
        }
    }
    Ok(context)
}
pub(crate) fn persistence_failed(state: AppState, id: &str, error: String) {
    let baseline = state
        .project_db
        .conn
        .lock()
        .ok()
        .and_then(|conn| sequence(&conn, id).ok())
        .unwrap_or(-1);
    let _ = WRITE_CONTEXT.try_with(|c| {
        *c.failure.lock().unwrap() = Some((state, id.to_string(), error, baseline));
    });
}

pub(crate) async fn request_context(req: Request, next: Next) -> Response {
    let context = {
        let header = |name: &str| {
            req.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string()
        };
        let activity_id = header("x-air-eda-activity");
        let route_session = header("x-air-eda-route-session");
        let route_session_valid = !route_session.is_empty()
            && route_session.len() <= 80
            && route_session
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        let title = header("x-air-eda-title");
        let title = if title.is_empty() {
            operation_title(req.uri().path()).to_string()
        } else {
            String::from_utf8(hex_decode(&title).unwrap_or_default())
                .unwrap_or_default()
                .chars()
                .take(600)
                .collect()
        };
        let source = match header("x-air-eda-source").as_str() {
            "ai" => "ai",
            "automatic" if req.uri().path().ends_with("/schematic/auto-layout") => "automatic",
            _ => "user",
        };
        let project_id = req
            .uri()
            .path()
            .strip_prefix("/api/v1/projects/")
            .and_then(|p| p.split('/').next())
            .map(|p| p.to_string());
        WriteContext {
            activity_id: (!activity_id.is_empty()).then_some(activity_id),
            project_id,
            source: source.into(),
            title,
            route_session: route_session_valid.then_some(route_session),
            ..Default::default()
        }
    };
    WRITE_CONTEXT
        .scope(context, async {
            let response = next.run(req).await;
            let failed = WRITE_CONTEXT.with(|c| c.failure.lock().unwrap().take());
            if let Some((state, id, error, baseline)) = failed {
                // Legacy write handlers return the project even on a persistence
                // failure. Never report a successful live edit or retain its undo.
                // Some legacy routes persist a local clone after installing it
                // in the cache. Rehydrate under the project lock as well. Read
                // the latest DB state, never overwrite a later accepted edit.
                let mut projects = state.projects.write().await;
                if let Ok(saved) = state.project_db.get(&id) {
                    if let Some(saved) = saved {
                        projects.insert(id.clone(), saved);
                    } else {
                        projects.remove(&id);
                    }
                }
                let unchanged = state
                    .project_db
                    .conn
                    .lock()
                    .ok()
                    .and_then(|conn| sequence(&conn, &id).ok())
                    == Some(baseline);
                let before = WRITE_CONTEXT
                    .with(|context| context.history_before.lock().unwrap().remove(&id));
                if let Some(before) = before {
                    let mut histories = state.project_history.write().await;
                    if unchanged {
                        histories.insert(id, before);
                    } else {
                        histories.remove(&id);
                    } // durable recovery history is retained
                }
                return failure(
                    if error.starts_with("activity ") {
                        StatusCode::CONFLICT
                    } else {
                        StatusCode::INTERNAL_SERVER_ERROR
                    },
                    error,
                );
            }
            response
        })
        .await
}
fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() > 4800 || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}
fn operation_title(path: &str) -> &'static str {
    if path.ends_with("/restore") {
        "保存した状態へ復元"
    } else if path.contains("/interactive-route/") || path.ends_with("/board/via") {
        // Taking back a just-placed via (`.../via/undo`) is a step of routing
        // a track, not the editor's Undo.
        "配線を更新"
    } else if path.ends_with("/undo") {
        "変更を取り消し"
    } else if path.ends_with("/redo") {
        "変更をやり直し"
    } else if path.contains("arrange") {
        "部品配置を整理"
    } else if path.contains("route") {
        "配線を更新"
    } else if path.contains("layout") {
        "配置を更新"
    } else if path.contains("connect") || path.contains("wire") {
        "接続を更新"
    } else if path.ends_with("/board/outline") {
        "基板外形を更新"
    } else if path.contains("board") {
        "基板を更新"
    } else {
        "設計を更新"
    }
}

pub(crate) fn migrate(conn: &Connection) -> Result<(), String> {
    // Keep the original snapshot SQL interface readable for backup and restore
    // tools. Full snapshots remain immutable anchors; splices never form chains.
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='project_activity_snapshots' AND type='table')",
        [], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if legacy {
        tx.execute_batch(
            "ALTER TABLE project_activity_snapshots RENAME TO project_activity_full_snapshots",
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS project_activity_full_snapshots (
        project_id TEXT NOT NULL, hash TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(project_id,hash));
    CREATE TABLE IF NOT EXISTS project_activity_splices (
        project_id TEXT NOT NULL, hash TEXT NOT NULL, base_hash TEXT NOT NULL,
        prefix_len INTEGER NOT NULL, suffix_offset INTEGER NOT NULL, middle BLOB NOT NULL,
        PRIMARY KEY(project_id,hash));
    CREATE VIEW IF NOT EXISTS project_activity_snapshots AS
        SELECT project_id,hash,data FROM project_activity_full_snapshots UNION ALL
        SELECT s.project_id,s.hash,CAST(substr(CAST(f.data AS BLOB),1,s.prefix_len) ||
            s.middle || substr(CAST(f.data AS BLOB),s.suffix_offset+1) AS TEXT)
        FROM project_activity_splices s JOIN project_activity_full_snapshots f
        ON f.project_id=s.project_id AND f.hash=s.base_hash;
    CREATE TRIGGER IF NOT EXISTS project_activity_snapshot_insert INSTEAD OF INSERT ON project_activity_snapshots
    BEGIN INSERT OR IGNORE INTO project_activity_full_snapshots(project_id,hash,data)
        SELECT NEW.project_id,NEW.hash,NEW.data WHERE NOT EXISTS
        (SELECT 1 FROM project_activity_splices WHERE project_id=NEW.project_id AND hash=NEW.hash); END;
    CREATE TRIGGER IF NOT EXISTS project_activity_snapshot_delete INSTEAD OF DELETE ON project_activity_snapshots
    BEGIN DELETE FROM project_activity_splices WHERE project_id=OLD.project_id AND hash=OLD.hash;
        DELETE FROM project_activity_full_snapshots WHERE project_id=OLD.project_id AND hash=OLD.hash; END;
    CREATE TABLE IF NOT EXISTS project_activity_groups (
        project_id TEXT NOT NULL, id TEXT NOT NULL, title TEXT NOT NULL, status TEXT NOT NULL,
        detail TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
        before_hash TEXT NOT NULL, start_seq INTEGER NOT NULL, last_seq INTEGER NOT NULL,
        PRIMARY KEY(project_id,id));
    CREATE TABLE IF NOT EXISTS project_activity_entries (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL, activity_id TEXT,
        title TEXT NOT NULL, source TEXT NOT NULL, created_at INTEGER NOT NULL,
        before_hash TEXT NOT NULL, after_hash TEXT NOT NULL, summary TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS project_activity_entries_project ON project_activity_entries(project_id,seq);
    CREATE INDEX IF NOT EXISTS project_activity_entries_group ON project_activity_entries(project_id,activity_id,seq);
    UPDATE project_activity_groups SET status='interrupted', detail='サーバーが再起動しました。反映済みの変更は保存されています。' WHERE status='running';")
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

fn canonical(mut value: Value) -> Result<String, String> {
    crate::project_versions::strip_legacy_projection(&mut value);
    serde_json::to_string(&value).map_err(|e| e.to_string())
}
fn raw_project(p: &Project) -> Result<String, String> {
    canonical(serde_json::to_value(p).map_err(|e| e.to_string())?)
}
fn matches_project_path(encoded: &str, id: &str) -> bool {
    let mut bytes = Vec::new();
    let mut input = encoded.as_bytes().iter();
    while let Some(&b) = input.next() {
        if b == b'%' {
            let (Some(&a), Some(&b)) = (input.next(), input.next()) else {
                return false;
            };
            let digits = [a, b];
            let Ok(s) = std::str::from_utf8(&digits) else {
                return false;
            };
            let Ok(value) = u8::from_str_radix(s, 16) else {
                return false;
            };
            bytes.push(value);
        } else {
            bytes.push(b);
        }
    }
    bytes == id.as_bytes()
}
fn hash(raw: &str) -> String {
    crate::project_archive::hash(raw.as_bytes())
}
fn sequence(conn: &Connection, id: &str) -> Result<i64, String> {
    conn.query_row(
        "SELECT COALESCE(MAX(seq),0) FROM project_activity_entries WHERE project_id=?1",
        [id],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}
fn save_snapshot(tx: &Transaction<'_>, id: &str, raw: &str) -> Result<String, String> {
    let h = hash(raw);
    tx.execute(
        "INSERT OR IGNORE INTO project_activity_snapshots(project_id,hash,data) VALUES(?1,?2,?3)",
        params![id, h, raw],
    )
    .map_err(|e| e.to_string())?;
    Ok(h)
}

/// A small edit to a large document only needs the changed range. Store the
/// exact UTF-8 bytes; SQLite reconstructs the same canonical text even if a
/// boundary falls inside a multi-byte character.
fn save_edited_snapshot(
    tx: &Transaction<'_>,
    id: &str,
    before_hash: &str,
    before: &str,
    after: &str,
) -> Result<String, String> {
    if after.len() < 64 * 1024 {
        return save_snapshot(tx, id, after);
    }
    let anchor: Option<(String, String)> = tx.query_row(
        "SELECT f.hash,f.data FROM project_activity_splices s JOIN project_activity_full_snapshots f
         ON f.project_id=s.project_id AND f.hash=s.base_hash WHERE s.project_id=?1 AND s.hash=?2",
        params![id,before_hash], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    let (base_hash, base) = anchor
        .as_ref()
        .map(|(h, s)| (h.as_str(), s.as_str()))
        .unwrap_or((before_hash, before));
    let a = base.as_bytes();
    let b = after.as_bytes();
    let block = 256;
    let front = a
        .chunks_exact(block)
        .zip(b.chunks_exact(block))
        .take_while(|(x, y)| x == y)
        .count()
        * block;
    let prefix = front
        + a[front..]
            .iter()
            .zip(&b[front..])
            .take_while(|(x, y)| x == y)
            .count();
    let back = a[prefix..]
        .rchunks_exact(block)
        .zip(b[prefix..].rchunks_exact(block))
        .take_while(|(x, y)| x == y)
        .count()
        * block;
    let suffix = back
        + a[prefix..a.len() - back]
            .iter()
            .rev()
            .zip(b[prefix..b.len() - back].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
    let middle = &b[prefix..b.len() - suffix];
    if middle.len() > b.len() / 4 {
        return save_snapshot(tx, id, after);
    }
    let h = hash(after);
    tx.execute("INSERT OR IGNORE INTO project_activity_splices(project_id,hash,base_hash,prefix_len,suffix_offset,middle)
        SELECT ?1,?2,?3,?4,?5,?6 WHERE NOT EXISTS(SELECT 1 FROM project_activity_full_snapshots WHERE project_id=?1 AND hash=?2)",
        params![id,h,base_hash,prefix,a.len()-suffix,middle],
    ).map_err(|e| e.to_string())?;
    Ok(h)
}

/// Prepare an imported large board on first open. Only rewrite the physical JSON
/// when its existing canonical bytes match the editor's snapshot. This operation
/// has no design change, timestamp, activity entry or revision notification.
pub(crate) fn prepare_board(
    db: &crate::db::ProjectDb,
    id: &str,
    board: &crate::projects::board_snapshot::EncodedBoard,
) -> Result<(), String> {
    let mut conn = db.conn.lock().map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let needed: bool = tx
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM project_activity_full_snapshots WHERE project_id=?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !needed {
        return Ok(());
    }
    let previous: String = tx
        .query_row("SELECT data FROM projects WHERE id=?1", [id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let previous = canonical(serde_json::from_str(&previous).map_err(|e| e.to_string())?)?;
    save_snapshot(&tx, id, &previous)?;
    if board.raw == previous {
        tx.execute(
            "UPDATE projects SET data=?2 WHERE id=?1",
            params![id, board.storage],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

pub(crate) fn record_write(
    tx: &Transaction<'_>,
    project: &Project,
    raw: &str,
    unchanged_summary_from: Option<&str>,
) -> Result<(), String> {
    let mut context = capture_context();
    if context
        .project_id
        .as_deref()
        .is_some_and(|id| !matches_project_path(id, &project.id))
    {
        context.activity_id = None;
    }
    let current_seq = sequence(tx, &project.id)?;
    if let Some(group) = &context.activity_id {
        let state: Option<(String, i64)> = tx
            .query_row(
                "SELECT status,last_seq FROM project_activity_groups WHERE project_id=?1 AND id=?2",
                params![project.id, group],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match state {
            Some((status, last)) if status == "running" && last == current_seq => {},
            Some((status, _)) if status != "running" => return Err(format!("activity {group} is {status}; no edit applied")),
            Some(_) => return Err(format!("activity {group} is stale after another edit; re-read the project and begin a new activity")),
            None => return Err(format!("activity {group} does not exist for this project")),
        }
    }
    let previous: Option<String> = tx
        .query_row(
            "SELECT data FROM projects WHERE id=?1",
            [&project.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(previous) = previous else {
        save_snapshot(tx, &project.id, raw)?;
        return Ok(());
    };
    // PCB storage may reserve whitespace between board fields so a growing
    // collection need not move megabytes of unchanged SQLite overflow pages.
    let previous = if previous.contains('\n') {
        previous
            .split('\n')
            .filter(|line| !line.bytes().all(|b| b == b' '))
            .collect()
    } else {
        previous
    };
    if previous == raw {
        save_snapshot(tx, &project.id, raw)?;
        return Ok(());
    }
    let previous_hash = hash(&previous);
    let canonical_row: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_activity_snapshots WHERE project_id=?1 AND hash=?2)",
        params![project.id, previous_hash], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    let (before_hash, previous) = if canonical_row {
        (previous_hash, previous)
    } else {
        let previous: Value = serde_json::from_str(&previous).map_err(|e| e.to_string())?;
        let before = canonical(previous)?;
        (save_snapshot(tx, &project.id, &before)?, before)
    };
    if previous == raw {
        return Ok(());
    }
    let after_hash = save_edited_snapshot(tx, &project.id, &before_hash, &previous, raw)?;
    let summary = if unchanged_summary_from == Some(&before_hash) {
        json!({"counts":{}, "targets":[], "other_changes":true})
    } else {
        summarize_canonical(&previous, raw)?
    };
    tx.execute("INSERT INTO project_activity_entries(project_id,activity_id,title,source,created_at,before_hash,after_hash,summary) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![project.id,context.activity_id,if context.title.is_empty(){"設計を更新"}else{&context.title},if context.source.is_empty(){"api"}else{&context.source},crate::db::now_secs(),before_hash,after_hash,summary.to_string()]).map_err(|e|e.to_string())?;
    let seq = tx.last_insert_rowid();
    if let Some(group) = context.activity_id {
        tx.execute("UPDATE project_activity_groups SET last_seq=?3,updated_at=?4 WHERE project_id=?1 AND id=?2",params![project.id,group,seq,crate::db::now_secs()]).map_err(|e|e.to_string())?;
    }
    Ok(())
}

// Compare canonical JSON slices first. E.g. moving one via shouldn't allocate
// thousands of JSON objects for unchanged tracks, components and geometry.
fn summarize_canonical(before: &str, after: &str) -> Result<Value, String> {
    use serde_json::value::RawValue;
    type Fields<'a> = BTreeMap<&'a str, &'a RawValue>;
    fn fields(raw: &str) -> Result<Fields<'_>, String> {
        serde_json::from_str(raw).map_err(|e| e.to_string())
    }
    fn section<'a>(map: &Fields<'a>, name: &str) -> &'a str {
        map.get(name).map_or("{}", |raw| raw.get())
    }
    let old = fields(before)?;
    let new = fields(after)?;
    let mut b = json!({"board":{},"schematic":{}});
    let mut a = b.clone();
    for (group, keys) in [
        (
            "board",
            &["parts", "traces", "vias", "zones", "outline"][..],
        ),
        ("schematic", &["modules"][..]),
    ] {
        let left = section(&old, group);
        let right = section(&new, group);
        if left == right {
            continue;
        }
        let left = fields(left)?;
        let right = fields(right)?;
        for &key in keys {
            let prev = left.get(key).map(|raw| raw.get());
            let next = right.get(key).map(|raw| raw.get());
            if prev == next {
                continue;
            }
            if let Some(raw) = prev {
                b[group][key] = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            }
            if let Some(raw) = next {
                a[group][key] = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(summarize(&b, &a))
}

#[cfg(test)]
mod summary_tests {
    use super::*;
    #[test]
    fn old_and_spliced_snapshots_remain_exact_after_migration_and_reopen() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE project_activity_snapshots(project_id TEXT NOT NULL,hash TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(project_id,hash))").unwrap();
        let a = format!("{}漢字{}", "a".repeat(66000), "z".repeat(1000));
        let b = a.replace("漢字", "漢語");
        let c = b.replace("漢語", "漢語😊");
        let a_hash = hash(&a);
        conn.execute(
            "INSERT INTO project_activity_snapshots VALUES('p',?1,?2)",
            params![a_hash, a],
        )
        .unwrap();
        migrate(&conn).unwrap();
        let tx = conn.transaction().unwrap();
        let b_hash = save_edited_snapshot(&tx, "p", &a_hash, &a, &b).unwrap();
        let c_hash = save_edited_snapshot(&tx, "p", &b_hash, &b, &c).unwrap();
        assert_eq!(save_snapshot(&tx, "p", &b).unwrap(), b_hash);
        tx.commit().unwrap();
        migrate(&conn).unwrap();
        for (h, expected) in [(a_hash, &a), (b_hash, &b), (c_hash, &c)] {
            let data: String = conn
                .query_row(
                    "SELECT data FROM project_activity_snapshots WHERE project_id='p' AND hash=?1",
                    [&h],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(&data, expected);
            assert_eq!(hash(&data), h);
        }
        let counts: (usize,usize) = conn.query_row("SELECT (SELECT count(*) FROM project_activity_full_snapshots),(SELECT count(*) FROM project_activity_splices)", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(counts, (1, 2));
    }
    #[test]
    fn partial_summary_matches_full_history_for_mixed_edits() {
        let before = json!({"board":{"vias":[{"id":"v1","x":0}],"traces":[{"id":"t1"}],"outline":[0]},
                            "schematic":{"modules":{"top":{"components":[{"id":"c1"}]}}}});
        let after = json!({"board":{"vias":[{"id":"v1","x":4}],"traces":[{"id":"t2"}],"outline":[]},
                           "schematic":{"modules":{"top":{"components":[{"id":"c2"}]}}}});
        for (a, b) in [(&before, &after), (&after, &before), (&before, &before)] {
            assert_eq!(
                summarize_canonical(&a.to_string(), &b.to_string()).unwrap(),
                summarize(a, b)
            );
        }
    }
}

fn summarize(before: &Value, after: &Value) -> Value {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut targets = Vec::new();
    let mut compare = |kind: &str, module: Option<&str>, b: Option<&Value>, a: Option<&Value>| {
        if b == a {
            return;
        }
        fn keyed(v: Option<&Value>) -> BTreeMap<&str, &Value> {
            v.and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.get("id")?.as_str().map(|id| (id, v)))
                .collect()
        }
        let b = keyed(b);
        let a = keyed(a);
        for id in b
            .keys()
            .chain(a.keys())
            .collect::<std::collections::BTreeSet<_>>()
        {
            if b.get(id) != a.get(id) {
                *counts.entry(kind.to_string()).or_default() += 1;
                if targets.len() < 64 {
                    targets.push(json!({"kind":kind,"id":id,"module_id":module,"removed":!a.contains_key(id)}));
                }
            }
        }
    };
    for (kind, key) in [
        ("part", "parts"),
        ("trace", "traces"),
        ("via", "vias"),
        ("zone", "zones"),
    ] {
        compare(
            kind,
            None,
            before.get("board").and_then(|v| v.get(key)),
            after.get("board").and_then(|v| v.get(key)),
        );
    }
    let b = before
        .pointer("/schematic/modules")
        .and_then(Value::as_object);
    let a = after
        .pointer("/schematic/modules")
        .and_then(Value::as_object);
    for id in b
        .into_iter()
        .flat_map(|m| m.keys())
        .chain(a.into_iter().flat_map(|m| m.keys()))
        .collect::<std::collections::BTreeSet<_>>()
    {
        compare(
            "component",
            Some(id),
            b.and_then(|m| m.get(id)).and_then(|m| m.get("components")),
            a.and_then(|m| m.get(id)).and_then(|m| m.get("components")),
        );
    }
    if before.pointer("/board/outline") != after.pointer("/board/outline") {
        counts.insert("outline".into(), 1);
    }
    json!({"counts":counts,"targets":targets,"other_changes":counts.is_empty()})
}

#[derive(Serialize)]
struct Group {
    id: String,
    title: String,
    status: String,
    detail: String,
    created_at: i64,
    updated_at: i64,
}
#[derive(Serialize)]
struct Entry {
    seq: i64,
    activity_id: Option<String>,
    title: String,
    source: String,
    created_at: i64,
    summary: Value,
}
#[derive(Deserialize)]
pub(crate) struct ListQuery {
    before: Option<i64>,
}
pub(crate) async fn list(
    Path(id): Path<String>,
    Query(q): Query<ListQuery>,
    State(state): State<AppState>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let result = (|| -> Result<Value, String> {
        let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt=conn.prepare("SELECT id,title,status,detail,created_at,updated_at FROM project_activity_groups WHERE project_id=?1 ORDER BY created_at DESC,rowid DESC LIMIT 100").map_err(|e|e.to_string())?;
        let groups = stmt
            .query_map([&id], |r| {
                Ok(Group {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    status: r.get(2)?,
                    detail: r.get(3)?,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut stmt=conn.prepare("SELECT seq,activity_id,title,source,created_at,summary FROM project_activity_entries WHERE project_id=?1 AND seq<?2 ORDER BY seq DESC LIMIT 100").map_err(|e|e.to_string())?;
        let entries = stmt
            .query_map(params![id, q.before.unwrap_or(i64::MAX)], |r| {
                Ok(Entry {
                    seq: r.get(0)?,
                    activity_id: r.get(1)?,
                    title: r.get(2)?,
                    source: r.get(3)?,
                    created_at: r.get(4)?,
                    summary: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or(Value::Null),
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(
            json!({"current_hash":hash(&raw_project(project)?),"current_sequence":sequence(&conn,&id)?,"next_before":if entries.len()==100{entries.last().map(|e|e.seq)}else{None},"groups":groups,"entries":entries}),
        )
    })();
    match result {
        Ok(v) => Json(v).into_response(),
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
pub(crate) struct BeginRequest {
    id: String,
    title: String,
}
pub(crate) async fn begin(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<BeginRequest>,
) -> Response {
    if req.id.is_empty()
        || req.id.len() > 200
        || req.title.trim().is_empty()
        || req.title.len() > 2000
    {
        return failure(
            StatusCode::BAD_REQUEST,
            "activity id and title are required (max 200/2000 bytes)",
        );
    }
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    // Pin definitions before the first checkpoint, so restoration is independent
    // of subsequent shared-library edits. Do not create a working copy.
    crate::project_archive::pin_library(project, &state.paths.root);
    let result = (|| -> Result<Value, String> {
        let mut conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let current_seq = sequence(&tx, &id)?;
        tx.execute("UPDATE project_activity_groups SET status='interrupted',detail='別の編集が入りました。最新の設計から新しい作業を開始します。' WHERE project_id=?1 AND status='running' AND last_seq<?2",params![id,current_seq]).map_err(|e|e.to_string())?;
        let active:i64=tx.query_row("SELECT COUNT(*) FROM project_activity_groups WHERE project_id=?1 AND status='running'",[&id],|r|r.get(0)).map_err(|e|e.to_string())?;
        if active > 0 {
            return Err(
                "activity already running; finish or stop it before beginning another".into(),
            );
        }
        crate::project_versions::write_project(&tx, project)?;
        let h = save_snapshot(&tx, &id, &raw_project(project)?)?;
        let seq = sequence(&tx, &id)?;
        tx.execute("INSERT INTO project_activity_groups(project_id,id,title,status,detail,created_at,updated_at,before_hash,start_seq,last_seq) VALUES(?1,?2,?3,'running','',?4,?4,?5,?6,?6)",params![id,req.id,req.title.trim(),crate::db::now_secs(),h,seq]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(json!({"activity_id":req.id,"status":"running","current_hash":h,"current_sequence":seq}))
    })();
    match result {
        Ok(v) => {
            state.project_db.notify_activity(&id);
            Json(v).into_response()
        }
        Err(e) => failure(StatusCode::CONFLICT, e),
    }
}
#[derive(Deserialize)]
pub(crate) struct UpdateRequest {
    status: String,
    #[serde(default)]
    detail: String,
}
pub(crate) async fn update(
    Path((id, activity)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(req): Json<UpdateRequest>,
) -> Response {
    if !["running", "completed", "stopped", "failed"].contains(&req.status.as_str())
        || req.detail.len() > 4000
    {
        return failure(StatusCode::BAD_REQUEST, "invalid activity status or detail");
    }
    let result = (|| -> Result<usize, String> {
        let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        // Terminal work cannot silently resume over a manual edit. A new named
        // activity establishes a fresh baseline after re-observation.
        conn.execute("UPDATE project_activity_groups SET status=?3,detail=?4,updated_at=?5 WHERE project_id=?1 AND id=?2 AND status='running'",params![id,activity,req.status,req.detail,crate::db::now_secs()]).map_err(|e|e.to_string())
    })();
    match result {
        Ok(0) => failure(
            StatusCode::CONFLICT,
            "activity is missing or no longer running",
        ),
        Ok(_) => {
            state.project_db.notify_activity(&id);
            Json(json!({"activity_id":activity,"status":req.status})).into_response()
        }
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct RestoreRequest {
    entry_id: Option<i64>,
    activity_id: Option<String>,
    position: String,
    expected_hash: Option<String>,
    expected_sequence: Option<i64>,
}
struct Target {
    raw: String,
    hash: String,
    boundary: i64,
    title: String,
}
fn target(conn: &Connection, id: &str, req: &RestoreRequest) -> Result<Target, String> {
    if !["before", "after"].contains(&req.position.as_str())
        || req.entry_id.is_some() == req.activity_id.is_some()
    {
        return Err("select exactly one entry or activity, with position before/after".into());
    }
    let (h, boundary, title): (String, i64, String) = if let Some(seq) = req.entry_id {
        conn.query_row(if req.position=="before" {"SELECT before_hash,seq-1,title FROM project_activity_entries WHERE project_id=?1 AND seq=?2"}else{"SELECT after_hash,seq,title FROM project_activity_entries WHERE project_id=?1 AND seq=?2"},params![id,seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e|e.to_string())?
    } else {
        let g = req.activity_id.as_deref().unwrap();
        if req.position == "before" {
            conn.query_row("SELECT before_hash,start_seq,title FROM project_activity_groups WHERE project_id=?1 AND id=?2",params![id,g],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e|e.to_string())?
        } else {
            conn.query_row("SELECT COALESCE((SELECT after_hash FROM project_activity_entries WHERE project_id=?1 AND activity_id=?2 ORDER BY seq DESC LIMIT 1),before_hash),last_seq,title FROM project_activity_groups WHERE project_id=?1 AND id=?2",params![id,g],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e|e.to_string())?
        }
    };
    let raw: String = conn
        .query_row(
            "SELECT data FROM project_activity_snapshots WHERE project_id=?1 AND hash=?2",
            params![id, h],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if hash(&raw) != h {
        return Err("Stored activity snapshot does not match its recovery hash".into());
    }
    Ok(Target {
        raw,
        hash: h,
        boundary,
        title,
    })
}
pub(crate) async fn preview_restore(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<RestoreRequest>,
) -> Response {
    let projects = state.projects.read().await;
    let Some(project) = projects.get(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let result = (|| -> Result<Value, String> {
        let conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let t = target(&conn, &id, &req)?;
        let (later,manual):(i64,i64)=conn.query_row("SELECT COUNT(*),COALESCE(SUM(CASE WHEN source IN ('user','api') THEN 1 ELSE 0 END),0) FROM project_activity_entries WHERE project_id=?1 AND seq>?2",params![id,t.boundary],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|e|e.to_string())?;
        Ok(
            json!({"target":req,"title":t.title,"target_hash":t.hash,"current_hash":hash(&raw_project(project)?),"current_sequence":sequence(&conn,&id)?,"later_change_count":later,"manual_change_count":manual,"summary":summarize(&serde_json::to_value(project).unwrap(),&serde_json::from_str::<Value>(&t.raw).map_err(|e|e.to_string())?)}),
        )
    })();
    match result {
        Ok(v) => Json(v).into_response(),
        Err(e) => failure(StatusCode::BAD_REQUEST, e),
    }
}
pub(crate) async fn restore(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<RestoreRequest>,
) -> Response {
    let mut projects = state.projects.write().await;
    let Some(project) = projects.get_mut(&id) else {
        return failure(StatusCode::NOT_FOUND, "project not found");
    };
    let result = (|| -> Result<Project, String> {
        let mut conn = state.project_db.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        if req.expected_hash.as_deref() != Some(hash(&raw_project(project)?).as_str())
            || req.expected_sequence != Some(sequence(&tx, &id)?)
        {
            return Err("project changed; review the restore range again".into());
        }
        let t = target(&tx, &id, &req)?;
        let candidate: Project = serde_json::from_str(&t.raw).map_err(|e| e.to_string())?;
        tx.execute("UPDATE project_activity_groups SET status='stopped',detail='履歴から復元したため停止しました',updated_at=?2 WHERE project_id=?1 AND status='running'",params![id,crate::db::now_secs()]).map_err(|e|e.to_string())?;
        let context = WriteContext {
            source: "user".into(),
            title: format!(
                "{}の{}へ復元",
                t.title,
                if req.position == "before" {
                    "開始前"
                } else {
                    "反映後"
                }
            ),
            ..Default::default()
        };
        WRITE_CONTEXT.sync_scope(context, || {
            crate::project_versions::write_project(&tx, &candidate)
        })?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(candidate)
    })();
    match result {
        Ok(candidate) => {
            *project = candidate;
            state.project_history.write().await.remove(&id);
            let revision = state.announce_revision(project);
            state.project_db.notify_activity(&id);
            (
                StatusCode::OK,
                crate::revision_header(revision),
                Json(json!({"project":project,"restored":true})),
            )
                .into_response()
        }
        Err(e) => failure(StatusCode::CONFLICT, e),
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

    fn state() -> (AppState, std::path::PathBuf) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "air-eda-activity-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = crate::LibraryPaths::new(root.join("library"));
        paths.ensure_dirs().unwrap();
        let db = root.join("projects.db");
        (
            AppState::new(
                paths,
                String::new(),
                Arc::new(crate::db::ProjectDb::open(&db).unwrap()),
            ),
            db,
        )
    }
    async fn seed(state: &AppState) {
        let p = Project::new("live");
        state.project_db.upsert(&p).unwrap();
        state.projects.write().await.insert("live".into(), p);
    }
    async fn request(
        state: &AppState,
        method: &str,
        path: &str,
        body: Value,
        activity: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("/api/v1/projects/live{path}"))
            .header("content-type", "application/json");
        if let Some(id) = activity {
            req = req
                .header("x-air-eda-activity", id)
                .header("x-air-eda-source", "ai");
        }
        let response = crate::build_router()
            .with_state(state.clone())
            .oneshot(
                req.body(if method == "GET" {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw":String::from_utf8_lossy(&bytes)}));
        (status, value)
    }
    async fn edit(state: &AppState, rule: &str, group: Option<&str>) -> (StatusCode, Value) {
        request(state,"POST","/changesets",json!({"id":rule,"author":"test","operations":[{"op":"update_constraint","rule":rule}],"rationale":rule,"created_at":""}),group).await
    }
    async fn start(state: &AppState, id: &str) {
        let (s, v) = request(
            state,
            "POST",
            "/activity",
            json!({"id":id,"title":"電源回路を作成"}),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    async fn ledger(state: &AppState) -> Value {
        let (s, v) = request(state, "GET", "/activity", Value::Null, None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    async fn recovery(state: &AppState, target: Value) -> Value {
        let (s, v) = request(state, "POST", "/activity/restore-preview", target, None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    async fn apply_recovery(state: &AppState, p: &Value) -> (StatusCode, Value) {
        let mut req = p["target"].clone();
        req["expected_hash"] = p["current_hash"].clone();
        req["expected_sequence"] = p["current_sequence"].clone();
        request(state, "POST", "/activity/restore", req, None).await
    }
    #[tokio::test]
    async fn live_work_rewinds_as_a_group_and_restore_itself_is_reversible_after_reopen() {
        let (state, db_path) = state();
        seed(&state).await;
        start(&state, "power").await;
        let baseline = raw_project(&state.projects.read().await["live"]).unwrap();
        assert_eq!(
            edit(&state, "rule-one", Some("power")).await.0,
            StatusCode::OK
        );
        assert_eq!(
            edit(&state, "rule-two", Some("power")).await.0,
            StatusCode::OK
        );
        let current = raw_project(&state.projects.read().await["live"]).unwrap();
        let l = ledger(&state).await;
        assert_eq!(l["entries"].as_array().unwrap().len(), 2);
        assert_eq!(l["entries"][0]["activity_id"], "power");
        let p = recovery(&state, json!({"activity_id":"power","position":"before"})).await;
        assert_eq!(p["later_change_count"], 2);
        assert_eq!(p["manual_change_count"], 0);
        let (s, v) = apply_recovery(&state, &p).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            baseline
        );
        assert_eq!(ledger(&state).await["groups"][0]["status"], "stopped");
        let l = ledger(&state).await;
        let restore_seq = l["entries"][0]["seq"].as_i64().unwrap();
        let paths = state.paths.clone();
        drop(state);
        let reopened = AppState::new(
            paths,
            String::new(),
            Arc::new(crate::db::ProjectDb::open(&db_path).unwrap()),
        );
        let saved = reopened.project_db.get("live").unwrap().unwrap();
        reopened.projects.write().await.insert("live".into(), saved);
        let p = recovery(
            &reopened,
            json!({"entry_id":restore_seq,"position":"before"}),
        )
        .await;
        assert_eq!(apply_recovery(&reopened, &p).await.0, StatusCode::OK);
        assert_eq!(
            raw_project(&reopened.projects.read().await["live"]).unwrap(),
            current
        );
    }
    #[tokio::test]
    async fn stopped_and_stale_activities_cannot_overwrite_manual_edits_or_announce_success() {
        let (state, _) = state();
        seed(&state).await;
        start(&state, "power").await;
        assert_eq!(
            edit(&state, "ai-rule", Some("power")).await.0,
            StatusCode::OK
        );
        assert_eq!(edit(&state, "manual-rule", None).await.0, StatusCode::OK);
        let before = raw_project(&state.projects.read().await["live"]).unwrap();
        let seq = ledger(&state).await["current_sequence"].clone();
        let mut revisions = state.revision_broadcast.subscribe();
        let (s, v) = edit(&state, "stale-rule", Some("power")).await;
        assert_eq!(s, StatusCode::CONFLICT, "{v}");
        assert!(v["error"].as_str().unwrap().contains("stale"));
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            before
        );
        assert_eq!(ledger(&state).await["current_sequence"], seq);
        assert!(revisions.try_recv().is_err());
        let p = recovery(&state, json!({"activity_id":"power","position":"before"})).await;
        assert_eq!(p["manual_change_count"], 1);
        assert_eq!(
            request(
                &state,
                "PUT",
                "/activity/power",
                json!({"status":"stopped"}),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            edit(&state, "stopped-rule", Some("power")).await.0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            before
        );
    }
    #[tokio::test]
    async fn restore_checks_hash_and_sequence_and_failed_storage_is_atomic() {
        let (state, _) = state();
        seed(&state).await;
        start(&state, "power").await;
        assert_eq!(edit(&state, "first", Some("power")).await.0, StatusCode::OK);
        let p = recovery(&state, json!({"activity_id":"power","position":"before"})).await;
        assert_eq!(edit(&state, "manual", None).await.0, StatusCode::OK);
        assert_eq!(apply_recovery(&state, &p).await.0, StatusCode::CONFLICT);
        let l = ledger(&state).await;
        state.project_db.conn.lock().unwrap().execute_batch("CREATE TRIGGER fail_activity BEFORE INSERT ON project_activity_entries BEGIN SELECT RAISE(ABORT,'disk failure'); END;").unwrap();
        let before = raw_project(&state.projects.read().await["live"]).unwrap();
        let (s, v) = edit(&state, "failed", None).await;
        assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR, "{v}");
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            before
        );
        assert_eq!(
            raw_project(&state.project_db.get("live").unwrap().unwrap()).unwrap(),
            before
        );
        assert_eq!(
            ledger(&state).await["current_sequence"],
            l["current_sequence"]
        );
    }
    #[tokio::test]
    async fn restart_marks_active_work_interrupted_and_progress_does_not_create_design_edits() {
        let (state, db) = state();
        seed(&state).await;
        start(&state, "power").await;
        let seq = ledger(&state).await["current_sequence"].clone();
        assert_eq!(
            request(
                &state,
                "PUT",
                "/activity/power",
                json!({"status":"running","detail":"配線を検証中"}),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
        let l = ledger(&state).await;
        assert_eq!(l["current_sequence"], seq);
        assert_eq!(l["groups"][0]["detail"], "配線を検証中");
        let paths = state.paths.clone();
        drop(state);
        let reopened = AppState::new(
            paths,
            String::new(),
            Arc::new(crate::db::ProjectDb::open(&db).unwrap()),
        );
        let project = reopened.project_db.get("live").unwrap().unwrap();
        reopened
            .projects
            .write()
            .await
            .insert("live".into(), project);
        assert_eq!(
            ledger(&reopened).await["groups"][0]["status"],
            "interrupted"
        );
    }
    #[tokio::test]
    async fn first_edit_is_recoverable_and_ensure_is_idempotent() {
        let (state, _) = state();
        let (status, _) = request(&state, "POST", "/ensure", json!({}), None).await;
        assert_eq!(status, StatusCode::OK);
        let initial = raw_project(&state.projects.read().await["live"]).unwrap();
        assert!(state.project_db.contains("live"));
        assert_eq!(edit(&state, "first", None).await.0, StatusCode::OK);
        let l = ledger(&state).await;
        assert_eq!(l["entries"].as_array().unwrap().len(), 1);
        let seq = l["entries"][0]["seq"].as_i64().unwrap();
        let preview = recovery(&state, json!({"entry_id":seq,"position":"before"})).await;
        assert_eq!(apply_recovery(&state, &preview).await.0, StatusCode::OK);
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            initial
        );
        let seq = ledger(&state).await["current_sequence"].clone();
        request(&state, "POST", "/ensure", json!({}), None).await;
        assert_eq!(ledger(&state).await["current_sequence"], seq);
    }

    #[tokio::test]
    async fn a_preview_is_stale_even_when_an_intervening_edit_is_undone() {
        let (state, _) = state();
        seed(&state).await;
        start(&state, "power").await;
        assert_eq!(edit(&state, "first", Some("power")).await.0, StatusCode::OK);
        let preview = recovery(&state, json!({"activity_id":"power","position":"before"})).await;
        assert_eq!(edit(&state, "manual", None).await.0, StatusCode::OK);
        assert_eq!(
            request(&state, "POST", "/undo", json!({}), None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            ledger(&state).await["current_hash"],
            preview["current_hash"]
        );
        assert_ne!(
            ledger(&state).await["current_sequence"],
            preview["current_sequence"]
        );
        assert_eq!(
            apply_recovery(&state, &preview).await.0,
            StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn a_stopped_activity_rejects_an_already_running_background_commit() {
        let (state, _) = state();
        seed(&state).await;
        start(&state, "power").await;
        let mut candidate = state.projects.read().await["live"].clone();
        candidate.name = "must not land".to_string();
        let db = state.project_db.clone();
        let context = WriteContext {
            activity_id: Some("power".into()),
            project_id: Some("live".into()),
            source: "ai".into(),
            ..Default::default()
        };
        let (go, wait) = std::sync::mpsc::channel();
        let task = tokio::task::spawn_blocking(move || {
            WRITE_CONTEXT.sync_scope(context, || {
                wait.recv().unwrap();
                db.upsert(&candidate)
            })
        });
        assert_eq!(
            request(
                &state,
                "PUT",
                "/activity/power",
                json!({"status":"stopped"}),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
        go.send(()).unwrap();
        assert!(task.await.unwrap().unwrap_err().contains("stopped"));
        assert_ne!(
            state.project_db.get("live").unwrap().unwrap().name,
            "must not land"
        );
        assert_eq!(ledger(&state).await["current_sequence"], 0);
    }

    #[tokio::test]
    async fn progress_is_pushed_on_sse_without_a_design_revision() {
        use tokio_stream::StreamExt;
        let (state, _) = state();
        seed(&state).await;
        start(&state, "power").await;
        let response = crate::build_router()
            .with_state(state.clone())
            .oneshot(
                Request::get("/api/v1/projects/live/events")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let mut stream = response.into_body().into_data_stream();
        let first = stream.next().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&first).contains("event: revision"));
        request(
            &state,
            "PUT",
            "/activity/power",
            json!({"status":"running","detail":"検証中"}),
            None,
        )
        .await;
        let next = tokio::time::timeout(std::time::Duration::from_millis(500), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&next).contains("event: activity"));
    }
    #[tokio::test]
    async fn failed_edit_preserves_prior_keyboard_undo_and_redo() {
        let (state, _) = state();
        seed(&state).await;
        assert_eq!(edit(&state, "one", None).await.0, StatusCode::OK);
        let one = raw_project(&state.projects.read().await["live"]).unwrap();
        assert_eq!(edit(&state, "two", None).await.0, StatusCode::OK);
        let two = raw_project(&state.projects.read().await["live"]).unwrap();
        state.project_db.conn.lock().unwrap().execute_batch("CREATE TRIGGER fail_activity BEFORE INSERT ON project_activity_entries BEGIN SELECT RAISE(ABORT,'disk failure'); END;").unwrap();
        assert_eq!(
            edit(&state, "three", None).await.0,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        state
            .project_db
            .conn
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_activity")
            .unwrap();
        assert_eq!(
            request(&state, "POST", "/undo", json!({}), None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            one
        );
        assert_eq!(
            request(&state, "POST", "/redo", json!({}), None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            raw_project(&state.projects.read().await["live"]).unwrap(),
            two
        );
    }
    #[tokio::test]
    async fn editor_auto_layout_stays_in_ai_work_and_respects_stop() {
        let (state, _) = state();
        seed(&state).await;
        start(&state, "power").await;
        let body = json!({"id":"add","author":"ai","rationale":"add regulator","created_at":"","operations":[{"op":"add_component","component":{"id":"r1","refdes":"R1","value":"10k","footprint_ref":null,"symbol_ref":null}}]});
        let (status, value) = request(&state, "POST", "/changesets", body, Some("power")).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let app = crate::build_router().with_state(state.clone());
        let req = || {
            Request::post("/api/v1/projects/live/schematic/auto-layout")
                .header("x-air-eda-source", "automatic")
                .body(Body::empty())
                .unwrap()
        };
        let response = app.clone().oneshot(req()).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
        );
        let l = ledger(&state).await;
        assert_eq!(l["entries"][0]["activity_id"], "power");
        assert_eq!(l["entries"][0]["source"], "ai");
        assert_eq!(
            edit(&state, "after-layout", Some("power")).await.0,
            StatusCode::OK
        );
        request(
            &state,
            "PUT",
            "/activity/power",
            json!({"status":"stopped"}),
            None,
        )
        .await;
        assert_eq!(
            app.oneshot(req()).await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }
}
