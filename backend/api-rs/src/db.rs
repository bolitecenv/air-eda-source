//! SQLite-backed durable store for projects (Layer 1 persistence).
//!
//! Projects are kept in memory as the working cache; this store is the durable
//! source of truth. Each project is one row: id + serialized JSON + updated_at.
//! Small, synchronous SQLite calls under a short-lived mutex (never held across
//! an `.await`).

use core_rs::Project;
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFolderLink {
    pub project_id: String,
    pub folder_path: String,
    pub last_synced_hash: String,
    pub last_synced_at: i64,
}

pub struct ProjectDb {
    pub(crate) conn: Mutex<Connection>,
    pub(crate) activity_events: tokio::sync::broadcast::Sender<String>,
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl ProjectDb {
    #[cfg(any(air_eda_local, test))]
    pub(crate) fn file_path(&self) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        conn.path().filter(|path| !path.is_empty()).map(str::to_owned)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|error| error.to_string())?;
        crate::edition::check_database(&conn)?;
        // Large board + history writes share one transaction. Keep dirty pages
        // in cache until commit instead of spilling and syncing mid-transaction.
        conn.pragma_update(None, "cache_size", -32768)
            .map_err(|e| e.to_string())?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                data TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            )",
            [],
        )
        .map_err(|error| error.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS project_versions (
            project_id TEXT NOT NULL,
            version INTEGER NOT NULL,
            parent INTEGER,
            created_at INTEGER NOT NULL,
            message TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            data TEXT NOT NULL,
            PRIMARY KEY (project_id, version)
        );
        CREATE TABLE IF NOT EXISTS project_identities (project_id TEXT PRIMARY KEY, identity TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS project_working_copies (project_id TEXT PRIMARY KEY, data TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS project_copy_reviews (token TEXT PRIMARY KEY, project_id TEXT NOT NULL, data TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS project_copy_applications (source_project_id TEXT NOT NULL, source_identity TEXT NOT NULL, source_version INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY(source_project_id, source_version));",
        )
        .map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS feedback (
            id INTEGER PRIMARY KEY AUTOINCREMENT, created_at INTEGER NOT NULL,
            category TEXT NOT NULL, message TEXT NOT NULL, project_id TEXT
        );
        CREATE TABLE IF NOT EXISTS project_folders (
            project_id TEXT PRIMARY KEY,
            folder_path TEXT NOT NULL UNIQUE,
            last_synced_hash TEXT NOT NULL,
            last_synced_at INTEGER NOT NULL
        );",
        )
        .map_err(|e| e.to_string())?;
        crate::project_activity::migrate(&conn)?;
        crate::edition::migrate(&conn)?;
        Ok(Self {
            activity_events: tokio::sync::broadcast::channel(128).0,
            conn: Mutex::new(conn),
        })
    }

    /// Insert or replace a project by id.
    pub fn upsert(&self, project: &Project) -> Result<(), String> {
        self.upsert_encoded(project, None)
    }

    pub(crate) fn upsert_encoded(
        &self,
        project: &Project,
        raw: Option<&crate::projects::board_snapshot::EncodedBoard>,
    ) -> Result<(), String> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        match raw {
            Some(board) => crate::project_versions::write_encoded_project(
                &tx,
                project,
                &board.raw,
                &board.storage,
                board.unchanged_summary_from.as_deref(),
            )?,
            None => crate::project_versions::write_project(&tx, project)?,
        }
        tx.commit().map_err(|e| e.to_string())?;
        drop(conn);
        self.notify_activity(&project.id);
        Ok(())
    }

    pub(crate) fn notify_activity(&self, id: &str) {
        let _ = self.activity_events.send(id.to_string());
    }

    pub fn get(&self, id: &str) -> Result<Option<Project>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let mut stmt = conn
            .prepare("SELECT data FROM projects WHERE id = ?1")
            .map_err(|error| error.to_string())?;
        let mut rows = stmt.query(params![id]).map_err(|error| error.to_string())?;
        if let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let data: String = row.get(0).map_err(|error| error.to_string())?;
            let project = serde_json::from_str(&data).map_err(|error| error.to_string())?;
            Ok(Some(project))
        } else {
            Ok(None)
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        conn.query_row("SELECT 1 FROM projects WHERE id = ?1", params![id], |_| {
            Ok(())
        })
        .is_ok()
    }

    /// Permanently remove a project. Returns whether a row was actually deleted.
    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM project_versions WHERE project_id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        for table in [
            "project_identities",
            "project_working_copies",
            "project_copy_reviews",
            "project_folders",
        ].into_iter().chain(crate::edition::PROJECT_TABLES.iter().copied()) {
            tx.execute(
                &format!("DELETE FROM {table} WHERE project_id = ?1"),
                params![id],
            )
            .map_err(|e| e.to_string())?;
        }
        for table in [
            "project_activity_entries",
            "project_activity_groups",
            "project_activity_splices",
            "project_activity_full_snapshots",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE project_id=?1"),
                params![id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "DELETE FROM project_copy_applications WHERE source_project_id=?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        let deleted = tx
            .execute("DELETE FROM projects WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(deleted > 0)
    }

    /// Map of project id -> last updated_at (unix seconds). Used to enrich the
    /// project list with a "most recently edited" ordering without deserializing
    /// every project's full JSON body.
    pub fn updated_ats(&self) -> Result<std::collections::HashMap<String, i64>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, updated_at FROM projects")
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|error| error.to_string())?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (id, updated_at) = row.map_err(|error| error.to_string())?;
            map.insert(id, updated_at);
        }
        Ok(map)
    }

    /// Load every stored project (used to warm the in-memory cache on startup).
    pub fn all(&self) -> Result<Vec<Project>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let mut stmt = conn
            .prepare("SELECT data FROM projects")
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut projects = Vec::new();
        for row in rows {
            let data = row.map_err(|error| error.to_string())?;
            match serde_json::from_str::<Project>(&data) {
                Ok(project) => projects.push(project),
                Err(error) => tracing::warn!("skipping unparseable project row: {}", error),
            }
        }
        Ok(projects)
    }

    pub fn get_folder(&self, project_id: &str) -> Result<Option<ProjectFolderLink>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT project_id, folder_path, last_synced_hash, last_synced_at
                 FROM project_folders WHERE project_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query(params![project_id]).map_err(|e| e.to_string())?;
        if let Some(row) = rows.next().map_err(|e| e.to_string())? {
            Ok(Some(ProjectFolderLink {
                project_id: row.get(0).map_err(|e| e.to_string())?,
                folder_path: row.get(1).map_err(|e| e.to_string())?,
                last_synced_hash: row.get(2).map_err(|e| e.to_string())?,
                last_synced_at: row.get(3).map_err(|e| e.to_string())?,
            }))
        } else {
            Ok(None)
        }
    }

    #[allow(dead_code)] // Used by local/desktop folder sync; not mounted on hosted cloud.
    pub fn find_project_by_folder(&self, folder_path: &str) -> Result<Option<ProjectFolderLink>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT project_id, folder_path, last_synced_hash, last_synced_at
                 FROM project_folders WHERE folder_path = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query(params![folder_path]).map_err(|e| e.to_string())?;
        if let Some(row) = rows.next().map_err(|e| e.to_string())? {
            Ok(Some(ProjectFolderLink {
                project_id: row.get(0).map_err(|e| e.to_string())?,
                folder_path: row.get(1).map_err(|e| e.to_string())?,
                last_synced_hash: row.get(2).map_err(|e| e.to_string())?,
                last_synced_at: row.get(3).map_err(|e| e.to_string())?,
            }))
        } else {
            Ok(None)
        }
    }

    #[allow(dead_code)] // Used by local/desktop folder sync; not mounted on hosted cloud.
    pub fn all_folders(&self) -> Result<std::collections::HashMap<String, ProjectFolderLink>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT project_id, folder_path, last_synced_hash, last_synced_at
                 FROM project_folders",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ProjectFolderLink {
                    project_id: row.get(0)?,
                    folder_path: row.get(1)?,
                    last_synced_hash: row.get(2)?,
                    last_synced_at: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let link = row.map_err(|e| e.to_string())?;
            map.insert(link.project_id.clone(), link);
        }
        Ok(map)
    }

    pub fn set_folder(
        &self,
        project_id: &str,
        folder_path: &str,
        last_synced_hash: &str,
    ) -> Result<ProjectFolderLink, String> {
        let now = now_secs();
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        conn.execute(
            "INSERT INTO project_folders (project_id, folder_path, last_synced_hash, last_synced_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(project_id) DO UPDATE SET
               folder_path = excluded.folder_path,
               last_synced_hash = excluded.last_synced_hash,
               last_synced_at = excluded.last_synced_at",
            params![project_id, folder_path, last_synced_hash, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(ProjectFolderLink {
            project_id: project_id.to_string(),
            folder_path: folder_path.to_string(),
            last_synced_hash: last_synced_hash.to_string(),
            last_synced_at: now,
        })
    }

    #[allow(dead_code)] // Used by local/desktop folder sync; not mounted on hosted cloud.
    pub fn clear_folder(&self, project_id: &str) -> Result<bool, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "db mutex poisoned".to_string())?;
        let deleted = conn
            .execute(
                "DELETE FROM project_folders WHERE project_id = ?1",
                params![project_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(deleted > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{Component, HierarchicalNet, NetEndpoint, Project, IMPLICIT_TOP_MODULE_ID};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn upsert_persists_only_hierarchy_and_restores_compatibility_projection() {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("air-eda-project-db-{suffix}.sqlite"));
        let db = ProjectDb::open(&path).unwrap();
        let db_path = db.file_path().unwrap();
        assert!(Path::new(&db_path).is_absolute());
        assert_eq!(std::fs::canonicalize(db_path).unwrap(), path.canonicalize().unwrap());
        let mut project = Project {
            id: "project-persist".to_string(),
            name: "Persist".to_string(),
            ..Project::default()
        };
        project.schematic.components.push(Component {
            id: "cmp-r1".to_string(),
            refdes: "R1".to_string(),
            value: "10k".to_string(),
            footprint_ref: Some("R_0603".to_string()),
            symbol_ref: Some("R".to_string()),
        });
        project
            .schematic
            .modules
            .get_mut(IMPLICIT_TOP_MODULE_ID)
            .unwrap()
            .nets
            .push(HierarchicalNet {
                name: "STATUS".to_string(),
                endpoints: vec![NetEndpoint::ModulePort {
                    port_id: "port-status".to_string(),
                    selection: Default::default(),
                }],
            });

        db.upsert(&project).unwrap();
        let raw: String = db
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT data FROM projects WHERE id = 'project-persist'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let stored: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let schematic = stored["schematic"].as_object().unwrap();
        assert!(!schematic.contains_key("components"));
        assert!(!schematic.contains_key("nets"));
        // `layout` stays, but only for the editor-layer preferences that have no
        // home in the modules. The placements derived from the modules are not
        // persisted a second time.
        let layout = schematic["layout"].as_object().unwrap();
        assert!(!layout.contains_key("components"));
        assert!(!layout.contains_key("instances"));

        let restored = db.get("project-persist").unwrap().unwrap();
        assert_eq!(restored.schematic.components[0].id, "cmp-r1");
        assert_eq!(
            restored.schematic.modules[IMPLICIT_TOP_MODULE_ID].components[0].id,
            "cmp-r1"
        );
        assert!(matches!(
            restored.schematic.modules[IMPLICIT_TOP_MODULE_ID].nets[0].endpoints[0],
            NetEndpoint::ModulePort { .. }
        ));
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
