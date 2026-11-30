//! Startup settings and migration of legacy project files.
use crate::{routes::normalize_kicad_root_path, ProjectDb};
use core_rs::Project;
use serde::{Deserialize, Serialize};
use std::{ffi::OsStr, fs, path::PathBuf};

pub(crate) const DEFAULT_KICAD_ROOT_PATH: &str =
    "/Applications/KiCad/KiCad.app/Contents/SharedSupport";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct KicadSettingsFile {
    #[serde(default = "default_kicad_root_path")]
    pub root_path: String,
}

fn default_kicad_root_path() -> String {
    DEFAULT_KICAD_ROOT_PATH.to_string()
}

/// One-time migration: import any legacy per-project JSON files (from before the
/// SQLite store) that aren't already in the database. Files are left in place.
pub(crate) fn migrate_project_json_files(storage_dir: &std::path::Path, project_db: &ProjectDb) {
    let Ok(entries) = fs::read_dir(storage_dir) else {
        return;
    };
    let mut migrated = 0usize;
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        if path.extension().and_then(OsStr::to_str) != Some("json") {
            continue;
        }
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(project) = serde_json::from_str::<Project>(&contents) else {
            continue;
        };
        if project_db.contains(&project.id) {
            continue;
        }
        if project_db.upsert(&project).is_ok() {
            migrated += 1;
        }
    }
    if migrated > 0 {
        tracing::info!(
            "migrated {} legacy project JSON file(s) into the database",
            migrated
        );
    }
}

pub(crate) fn load_kicad_settings_from_disk(kicad_settings_path: &PathBuf) -> KicadSettingsFile {
    let Ok(contents) = fs::read_to_string(kicad_settings_path) else {
        return KicadSettingsFile {
            root_path: DEFAULT_KICAD_ROOT_PATH.to_string(),
        };
    };

    match serde_json::from_str::<KicadSettingsFile>(&contents) {
        Ok(settings) => KicadSettingsFile {
            root_path: normalize_kicad_root_path(settings.root_path.as_str()),
        },
        Err(error) => {
            tracing::warn!(
                "failed to parse kicad settings at {}: {}",
                kicad_settings_path.display(),
                error
            );
            KicadSettingsFile {
                root_path: DEFAULT_KICAD_ROOT_PATH.to_string(),
            }
        }
    }
}
