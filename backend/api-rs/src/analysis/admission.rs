//! Admission, deterministic reuse and bounded retention for managed jobs.
use super::{
    policy::{Policy, BUILD},
    store::{now, unique, Store},
    types::Snapshot,
};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
impl Store {
    pub(super) fn init_managed(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "PRAGMA foreign_keys=ON;
          CREATE TABLE IF NOT EXISTS job_policy(
            job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
            owner TEXT NOT NULL, execution TEXT NOT NULL, cache_key TEXT NOT NULL,
            timeout INTEGER NOT NULL, max_active INTEGER NOT NULL, runner TEXT,
            progress TEXT, metrics TEXT, result_reserve INTEGER NOT NULL);
          CREATE INDEX IF NOT EXISTS job_policy_cache ON job_policy(owner,cache_key);
          CREATE TABLE IF NOT EXISTS runners(
            id TEXT PRIMARY KEY, project TEXT NOT NULL, owner TEXT NOT NULL,
            token_hash TEXT UNIQUE NOT NULL, created INTEGER NOT NULL, expires INTEGER NOT NULL,
            heartbeat INTEGER NOT NULL DEFAULT 0, revoked INTEGER NOT NULL DEFAULT 0);
          CREATE INDEX IF NOT EXISTS runners_scope ON runners(project,owner);
          CREATE TABLE IF NOT EXISTS runner_capabilities(runner TEXT PRIMARY KEY REFERENCES runners(id) ON DELETE CASCADE,extensions TEXT NOT NULL);",
            )
            .map_err(|e| e.to_string())
    }
    pub(super) fn maintain(&self, p: &Policy) -> Result<(), String> {
        self.conn.execute("UPDATE jobs SET status='failed',finished=?1,error='Runner disconnected or computation deadline expired; submit a new job' WHERE status='running' AND (lease<?1 OR id IN (SELECT job_id FROM job_policy WHERE started+timeout<?1))", [now()]).map_err(|e|e.to_string())?;
        self.conn.execute("UPDATE jobs SET status='failed',finished=?1,error='Queued job expired before a runner connected' WHERE status='queued' AND created<?2 AND id IN (SELECT job_id FROM job_policy)", params![now(),now()-p.queue_ttl_seconds]).map_err(|e|e.to_string())?;
        // A selected visualization stays available; quotas still bound its size.
        self.conn.execute("DELETE FROM jobs WHERE status NOT IN ('queued','running') AND finished<?1 AND id IN (SELECT job_id FROM job_policy) AND id NOT IN (SELECT COALESCE(json_extract(selection,'$.job_id'),'') FROM analysis_view)", [now()-p.retention_days*86400]).map_err(|e|e.to_string())?;
        self.conn.execute("DELETE FROM runners WHERE (expires<?1 OR revoked=1) AND id NOT IN (SELECT COALESCE(runner,'') FROM job_policy)", [now()-86400]).map_err(|e|e.to_string())?;
        Ok(())
    }
    pub(super) fn enqueue_for(
        &mut self,
        s: &Snapshot,
        owner: &str,
        p: &Policy,
    ) -> Result<Value, String> {
        if p.mode == "disabled" {
            return Err("解析の新規実行は無効です。保存済みの結果は閲覧できます。".into());
        }
        let timeout = p.timeout(s)?;
        // Value's sorted maps also canonicalize the footprint HashMap.
        let canonical = serde_json::to_value(s).map_err(|e| e.to_string())?;
        let input = canonical.to_string();
        if input.len() > p.max_snapshot_bytes {
            return Err("snapshot exceeds 64 MiB limit".into());
        }
        let cache_key =
            crate::project_archive::hash(format!("{BUILD}:{}:{input}", p.mode).as_bytes());
        self.maintain(p)?;
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        if s.extension == super::emc::ID {
            tx.execute("INSERT INTO extension_conditions VALUES (?1,?2,?3) ON CONFLICT(project_id,extension) DO UPDATE SET parameters=excluded.parameters",params![s.project.id,s.extension,serde_json::to_string(&s.parameters).map_err(|e|e.to_string())?]).map_err(|e|e.to_string())?;
        } else if matches!(&s.parameters, super::types::JobParameters::Thermal(_)) {
            tx.execute("INSERT INTO conditions VALUES (?1,?2) ON CONFLICT(project_id) DO UPDATE SET parameters=excluded.parameters",params![s.project.id,serde_json::to_string(&s.parameters).map_err(|e|e.to_string())?]).map_err(|e|e.to_string())?;
        }
        let existing: Option<(String,String)> = tx.query_row("SELECT j.id,j.status FROM jobs j JOIN job_policy m ON m.job_id=j.id WHERE m.owner=?1 AND m.cache_key=?2 AND j.project_id=?3 AND j.status IN ('queued','running','succeeded') ORDER BY j.created DESC LIMIT 1",params![owner,cache_key,s.project.id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|e|e.to_string())?;
        if let Some((id, status)) = existing {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(json!({"id":id,"status":status,"reused":true}));
        }
        let count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM jobs WHERE status IN ('queued','running')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let personal: i64 = tx.query_row("SELECT COUNT(*) FROM jobs j JOIN job_policy m ON m.job_id=j.id WHERE m.owner=?1 AND j.status IN ('queued','running')",[owner],|r|r.get(0)).map_err(|e|e.to_string())?;
        if count >= p.max_pending || personal >= p.max_pending_per_user {
            return Err(
                "解析の待ち行列が上限です。完了を待つか、不要なジョブを中止してください。".into(),
            );
        }
        let retained: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM jobs WHERE project_id=?1",
                [&s.project.id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if retained >= 200 {
            return Err(
                "200 retained jobs for this project; delete old completed jobs first".into(),
            );
        }
        let bytes: i64 = tx.query_row("SELECT COALESCE(SUM(length(CAST(input AS BLOB))+COALESCE(length(CAST(result AS BLOB)),0)),0) FROM jobs",[],|r|r.get(0)).map_err(|e|e.to_string())?;
        let reserved: i64 = tx.query_row("SELECT COALESCE(SUM(m.result_reserve),0) FROM job_policy m JOIN jobs j ON j.id=m.job_id WHERE j.status IN ('queued','running')",[],|r|r.get(0)).map_err(|e|e.to_string())?;
        if bytes + reserved + input.len() as i64 + p.max_result_bytes as i64 > p.max_storage_bytes {
            return Err("解析の保存容量が上限です。不要な履歴を削除してください。".into());
        }
        let personal_bytes: i64 = tx.query_row("SELECT COALESCE(SUM(length(CAST(j.input AS BLOB))+COALESCE(length(CAST(j.result AS BLOB)),0)+CASE WHEN j.status IN ('queued','running') THEN m.result_reserve ELSE 0 END),0) FROM jobs j JOIN job_policy m ON m.job_id=j.id WHERE m.owner=?1",[owner],|r|r.get(0)).map_err(|e|e.to_string())?;
        if personal_bytes + input.len() as i64 + p.max_result_bytes as i64
            > p.max_storage_per_user_bytes
        {
            return Err(
                "利用者ごとの解析保存容量が上限です。不要な履歴を削除してください。".into(),
            );
        }
        let id = unique();
        tx.execute("INSERT INTO jobs(id,project_id,extension,fingerprint,revision,input,status,created) VALUES (?1,?2,?3,?4,?5,?6,'queued',?7)", params![id,s.project.id,s.extension,s.fingerprint,s.revision,input,now()]).map_err(|e|e.to_string())?;
        tx.execute("INSERT INTO job_policy(job_id,owner,execution,cache_key,timeout,max_active,result_reserve) VALUES (?1,?2,?3,?4,?5,?6,?7)",params![id,owner,p.mode,cache_key,timeout,p.max_active_per_user,p.max_result_bytes]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(json!({"id":id,"status":"queued","reused":false,"execution":p.mode}))
    }
    pub(super) fn metadata(&self, id: &str) -> Result<Value, String> {
        self.conn.query_row("SELECT execution,owner,metrics,progress FROM job_policy WHERE job_id=?1",[id],|r|{
            Ok(json!({"execution":r.get::<_,String>(0)?,"submitted_by":r.get::<_,String>(1)?,"metrics":r.get::<_,Option<String>>(2)?.and_then(|s|serde_json::from_str::<Value>(&s).ok()),"progress":r.get::<_,Option<String>>(3)?.and_then(|s|serde_json::from_str::<Value>(&s).ok())}))
        }).optional().map(|v|v.unwrap_or(json!({"execution":"server"}))).map_err(|e|e.to_string())
    }
}
