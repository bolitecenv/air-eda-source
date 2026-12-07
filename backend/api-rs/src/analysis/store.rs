//! Durable queue shared by API and worker; only claim-token owners can finish.
use super::types::{Parameters, Snapshot};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
pub fn unique() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    crate::project_archive::hash(
        format!(
            "{}:{}:{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )
        .as_bytes(),
    )
}
#[derive(serde::Serialize)]
pub struct RawJob {
    #[serde(flatten)]
    pub metadata: Value,
    pub result: Option<Box<serde_json::value::RawValue>>,
}
pub struct Store {
    pub(super) conn: Connection,
    pub dir: PathBuf,
}
type Result<T> = std::result::Result<T, String>;
impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let conn = Connection::open(dir.join("analysis.sqlite3")).map_err(|e| e.to_string())?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS extension_conditions(project_id TEXT NOT NULL,extension TEXT NOT NULL,parameters TEXT NOT NULL,PRIMARY KEY(project_id,extension));
            CREATE TABLE IF NOT EXISTS conditions(project_id TEXT PRIMARY KEY, parameters TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS analysis_view(project_id TEXT PRIMARY KEY, selection TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY,project_id TEXT NOT NULL,extension TEXT NOT NULL,fingerprint TEXT NOT NULL,revision TEXT NOT NULL,input TEXT NOT NULL,status TEXT NOT NULL,created INTEGER NOT NULL,started INTEGER,finished INTEGER,lease INTEGER,claim TEXT,result TEXT,error TEXT);
            CREATE INDEX IF NOT EXISTS jobs_project ON jobs(project_id,created DESC);
            CREATE INDEX IF NOT EXISTS jobs_status ON jobs(status,created);
            CREATE TABLE IF NOT EXISTS worker(id TEXT PRIMARY KEY,heartbeat INTEGER NOT NULL);").map_err(|e|e.to_string())?;
        let store = Self {
            conn,
            dir: dir.to_owned(),
        };
        store.init_managed()?;
        Ok(store)
    }
    pub fn conditions(&self, id: &str) -> Result<Option<Parameters>> {
        self.conn
            .query_row(
                "SELECT parameters FROM conditions WHERE project_id=?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .transpose()
    }
    pub fn view(&self, project: &str) -> Result<Option<Value>> {
        self.conn
            .query_row(
                "SELECT selection FROM analysis_view WHERE project_id=?1",
                [project],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .map(|raw| serde_json::from_str(&raw).map_err(|e| e.to_string()))
            .transpose()
    }
    pub fn save_view(&self, project: &str, selection: &Value) -> Result<()> {
        self.conn.execute("INSERT INTO analysis_view VALUES (?1,?2) ON CONFLICT(project_id) DO UPDATE SET selection=excluded.selection", params![project, selection.to_string()]).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn save(&self, id: &str, p: &Parameters) -> Result<()> {
        self.conn.execute("INSERT INTO conditions VALUES (?1,?2) ON CONFLICT(project_id) DO UPDATE SET parameters=excluded.parameters",params![id,serde_json::to_string(p).map_err(|e|e.to_string())?]).map_err(|e|e.to_string())?;
        Ok(())
    }
    pub fn extension_conditions(&self, id: &str, extension: &str) -> Result<Option<Value>> {
        self.conn
            .query_row(
                "SELECT parameters FROM extension_conditions WHERE project_id=?1 AND extension=?2",
                params![id, extension],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .map(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .transpose()
    }
    pub fn save_extension(&self, id: &str, extension: &str, p: &Value) -> Result<()> {
        self.conn.execute("INSERT INTO extension_conditions VALUES (?1,?2,?3) ON CONFLICT(project_id,extension) DO UPDATE SET parameters=excluded.parameters",params![id,extension,p.to_string()]).map_err(|e|e.to_string())?;
        Ok(())
    }
    pub fn list(&self, project: &str) -> Result<Vec<Value>> {
        let mut stmt=self.conn.prepare("SELECT id,extension,fingerprint,revision,status,created,started,finished,error FROM jobs WHERE project_id=?1 ORDER BY created DESC,rowid DESC LIMIT 200").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([project], Self::row)
            .map_err(|e| e.to_string())?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    fn row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
        Ok(
            json!({"id":r.get::<_,String>(0)?,"extension":r.get::<_,String>(1)?,"fingerprint":r.get::<_,String>(2)?,"revision":r.get::<_,String>(3)?,"status":r.get::<_,String>(4)?,"created":r.get::<_,i64>(5)?,"started":r.get::<_,Option<i64>>(6)?,"finished":r.get::<_,Option<i64>>(7)?,"error":r.get::<_,Option<String>>(8)?}),
        )
    }
    pub fn get(&self, project: &str, id: &str) -> Result<Option<Value>> {
        self.get_raw(project, id)?
            .map(|job| {
                let mut value = job.metadata;
                value["result"] = job
                    .result
                    .map(|r| serde_json::from_str(r.get()).map_err(|e| e.to_string()))
                    .transpose()?
                    .unwrap_or(Value::Null);
                Ok(value)
            })
            .transpose()
    }
    pub fn get_raw(&self, project: &str, id: &str) -> Result<Option<RawJob>> {
        let row=self.conn.query_row("SELECT id,extension,fingerprint,revision,status,created,started,finished,error,input,result,claim FROM jobs WHERE project_id=?1 AND id=?2",params![project,id],|r|Ok((Self::row(r)?,r.get::<_,String>(9)?,r.get::<_,Option<String>>(10)?,r.get::<_,Option<String>>(11)?))).optional().map_err(|e|e.to_string())?;
        row.map(|(mut v, input, result, claim)| {
            let s: Snapshot = serde_json::from_str(&input).map_err(|e| e.to_string())?;
            if s.extension == super::emc::ID && v["status"] == "running" {
                if let Some(token) = claim {
                    let progress = self
                        .dir
                        .join(format!("work-{id}-{token}"))
                        .join("emc-progress.json");
                    if std::fs::metadata(&progress).is_ok_and(|m| m.len() <= 128 * 1024) {
                        if let Ok(bytes) = std::fs::read(progress) {
                            if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                                v["progress"] = value;
                            }
                        }
                    }
                }
            }
            let metadata = self.metadata(id)?;
            for (key, value) in metadata.as_object().unwrap() {
                if !value.is_null() {
                    v[key] = value.clone();
                }
            }
            v["parameters"] = json!(s.parameters);
            v["extension_version"] = json!(s.extension_version);
            Ok(RawJob {
                metadata: v,
                result: result
                    .map(serde_json::value::RawValue::from_string)
                    .transpose()
                    .map_err(|e| e.to_string())?,
            })
        })
        .transpose()
    }
    pub fn cancel(&self, project: &str, id: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE jobs SET status='cancelled',finished=?3 WHERE project_id=?1 AND id=?2 AND status IN ('queued','running')",params![project,id,now()]).map_err(|e|e.to_string())?>0)
    }
    pub fn delete(&self, project: &str, id: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM jobs WHERE project_id=?1 AND id=?2 AND status NOT IN ('queued','running')",params![project,id]).map_err(|e|e.to_string())?>0)
    }
    pub fn clean_abandoned_work(&self) -> Result<()> {
        for entry in std::fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let parts: Vec<_> = name.split('-').collect();
            if parts.len() != 3
                || parts[0] != "work"
                || parts[1..]
                    .iter()
                    .any(|s| s.len() != 64 || !s.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                continue;
            }
            let live:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1 AND claim=?2 AND status='running' AND lease>=?3)",params![parts[1],parts[2],now()],|r|r.get(0)).map_err(|e|e.to_string())?;
            if !live {
                std::fs::remove_dir_all(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    pub fn heartbeat(&self, worker: &str) -> Result<()> {
        self.conn.execute("INSERT INTO worker VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET heartbeat=excluded.heartbeat",params![worker,now()]).map_err(|e|e.to_string())?;
        self.conn
            .execute("DELETE FROM worker WHERE heartbeat<?1", [now() - 3600])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn available(&self) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM worker WHERE heartbeat>=?1)",
                [now() - 20],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }
    pub fn claim(&mut self) -> Result<Option<(String, String, String)>> {
        self.claim_for("server")
    }
    pub(super) fn claim_for(
        &mut self,
        execution: &str,
    ) -> Result<Option<(String, String, String)>> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        tx.execute("UPDATE jobs SET status='failed',finished=?1,error='Worker interrupted or lease expired; submit a new job' WHERE status='running' AND lease<?1",[now()]).map_err(|e|e.to_string())?;
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT j.id,j.input FROM jobs j LEFT JOIN job_policy m ON m.job_id=j.id WHERE j.status='queued' AND COALESCE(m.execution,'server')=?1 AND (m.owner IS NULL OR (SELECT COUNT(*) FROM jobs active JOIN job_policy a ON a.job_id=active.id WHERE a.owner=m.owner AND active.status='running')<m.max_active) ORDER BY j.created,j.rowid LIMIT 1",
                [execution],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let result = if let Some((id, input)) = row {
            let token = unique();
            tx.execute(
                "UPDATE jobs SET status='running',started=?2,lease=?3,claim=?4 WHERE id=?1",
                params![id, now(), now() + 30, token],
            )
            .map_err(|e| e.to_string())?;
            Some((id, token, input))
        } else {
            None
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub fn renew(&self, id: &str, token: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE jobs SET lease=?3 WHERE id=?1 AND claim=?2 AND status='running' AND lease>=?4 AND (NOT EXISTS(SELECT 1 FROM job_policy WHERE job_id=?1) OR started+(SELECT timeout FROM job_policy WHERE job_id=?1)>=?4)",params![id,token,now()+30,now()]).map_err(|e|e.to_string())?>0)
    }
    pub fn finish(&self, id: &str, token: &str, result: Result<Value>) -> Result<bool> {
        self.finish_raw(
            id,
            token,
            result.and_then(|v| serde_json::to_string(&v).map_err(|e| e.to_string())),
        )
    }
    pub(super) fn finish_raw(&self, id: &str, token: &str, result: Result<String>) -> Result<bool> {
        let result = result.and_then(|v| {
            if v.len() > 32 * 1024 * 1024 {
                Err("result exceeds 32 MiB limit".into())
            } else {
                Ok(v)
            }
        });
        let (status, value, error) = match result {
            Ok(v) => ("succeeded", Some(v), None),
            Err(e) => ("failed", None, Some(e)),
        };
        Ok(self.conn.execute("UPDATE jobs SET status=?3,result=?4,error=?5,finished=?6 WHERE id=?1 AND claim=?2 AND status='running' AND lease>=?6 AND (NOT EXISTS(SELECT 1 FROM job_policy WHERE job_id=?1) OR started+(SELECT timeout FROM job_policy WHERE job_id=?1)>=?6)",params![id,token,status,value,error,now()]).map_err(|e|e.to_string())?>0)
    }
}
