//! The packaged desktop API owns the worker's stdin. Closing or crashing the
//! app stops the worker and its guarded solver subprocess, including on Windows.
use super::{pc_app, policy::BUILD, store::Store};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};

static WORKER: Mutex<Option<Child>> = Mutex::new(None);

pub fn ensure_worker(dir: &Path) -> Result<(), String> {
    let mut slot = WORKER.lock().map_err(|e| e.to_string())?;
    if let Some(child) = slot.as_mut() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Ok(());
        }
    }
    *slot = Some(
        Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("desktop-analysis-worker")
            .env("AIR_EDA_ANALYSIS_DIR", dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("解析プログラムを起動できません: {e}"))?,
    );
    Ok(())
}

pub fn resume(dir: &Path) -> Result<(), String> {
    let store = Store::open(dir)?;
    let pending: bool = store.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM jobs j JOIN job_policy m ON j.id=m.job_id WHERE j.status='queued' AND m.execution='desktop')",
        [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if pending {
        ensure_worker(dir)?;
    }
    Ok(())
}

pub fn work(dir: &Path) -> Result<(), String> {
    pc_app::stop_with_parent();
    let root = dir.join("desktop-worker");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut store = Store::open(dir)?;
    while !pc_app::stopping(&root) {
        let Some((id, claim, input)) = store.claim_for("desktop")? else {
            std::thread::sleep(Duration::from_millis(350));
            continue;
        };
        let result = (|| {
            let snapshot: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
            let timeout: u64 = store
                .conn
                .query_row(
                    "SELECT timeout FROM job_policy WHERE job_id=?1",
                    [&id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            let job = json!({"id":id,"input":snapshot,"timeout_seconds":timeout,"build":BUILD});
            pc_app::solve(&root, &job, |progress| {
                let active = store.renew(&id, &claim)?;
                if let Some(value) = progress.filter(|_| active) {
                    store
                        .conn
                        .execute(
                            "UPDATE job_policy SET progress=?2 WHERE job_id=?1",
                            params![id, value.to_string()],
                        )
                        .map_err(|e| e.to_string())?;
                }
                Ok(active)
            })
        })();
        store.finish(&id, &claim, result)?;
    }
    Ok(())
}
