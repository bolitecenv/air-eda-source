//! Bidirectional sync between a local project folder (Git-friendly JSON tree)
//! and AIR-eda's SQLite working store.
//!
//! Only active in local/desktop mode (`state.auth.is_none()`). Files outside
//! `manifest.json` (such as `.git/`, `README.md`, or SolidCraft `.sc` files)
//! are never touched or deleted.
use crate::{project_archive, AppState};
use core_rs::Project;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Validate and normalize an existing or newly-created absolute directory path.
#[allow(dead_code)] // Used by local/desktop folder routes; not mounted on hosted cloud.
pub(crate) fn normalize_folder_path(raw: &str, create_if_missing: bool) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("folder path must not be empty".into());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err("folder path must be an absolute path".into());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("folder path must not contain '..'".into());
    }
    if path.parent().is_none() {
        return Err("cannot use the filesystem root as a project folder".into());
    }
    if create_if_missing && !path.exists() {
        fs::create_dir_all(&path)
            .map_err(|e| format!("failed to create folder {}: {e}", path.display()))?;
    }
    let canonical = fs::canonicalize(&path)
        .map_err(|e| format!("cannot access folder {}: {e}", path.display()))?;
    if !canonical.is_dir() {
        return Err(format!("not a directory: {}", canonical.display()));
    }
    if canonical.parent().is_none() {
        return Err("cannot use the filesystem root as a project folder".into());
    }
    Ok(canonical)
}

fn ensure_within(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if !project_archive::safe_relative_path(rel) {
        return Err(format!("unsafe relative path: {rel}"));
    }
    Ok(root.join(rel))
}

fn atomic_write(target: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    if let Ok(existing) = fs::read(target) {
        if existing == content {
            return Ok(());
        }
    }
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let temp = target.with_file_name(format!(".{file_name}.air-tmp.{}", std::process::id()));
    fs::write(&temp, content).map_err(|e| format!("write {}: {e}", temp.display()))?;
    fs::rename(&temp, target).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("rename {} -> {}: {e}", temp.display(), target.display())
    })?;
    Ok(())
}

fn prune_empty_ancestors(root: &Path, mut dir: Option<&Path>) {
    while let Some(current) = dir {
        if current == root || !current.starts_with(root) {
            break;
        }
        match fs::read_dir(current) {
            Ok(mut entries) => {
                if entries.next().is_none() {
                    if fs::remove_dir(current).is_err() {
                        break;
                    }
                    dir = current.parent();
                } else {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

/// Write a project's canonical JSON files to `folder`.
/// Returns the deterministic digest of the written files (`files_digest`).
/// Never deletes files that were not previously owned by `manifest.json`.
pub(crate) fn write_project_to_folder(
    project: &Project,
    folder: &Path,
    previous_digest: Option<&str>,
) -> Result<(String, bool), String> {
    let files = project_archive::project_files(project)?;
    let digest = project_archive::files_digest(&files);
    if previous_digest == Some(digest.as_str()) && folder.join("manifest.json").is_file() {
        return Ok((digest, false));
    }

    let previous_owned: BTreeSet<String> = fs::read_to_string(folder.join("manifest.json"))
        .ok()
        .and_then(|raw| project_archive::manifest_owned_paths(&raw).ok())
        .unwrap_or_default();

    fs::create_dir_all(folder)
        .map_err(|e| format!("create folder {}: {e}", folder.display()))?;

    // Write payload files first, then manifest.json last so readers never see a
    // manifest referencing files that have not yet been written.
    for (rel, content) in &files {
        if rel == "manifest.json" {
            continue;
        }
        let target = ensure_within(folder, rel)?;
        atomic_write(&target, content.as_bytes())?;
    }
    if let Some(manifest) = files.get("manifest.json") {
        atomic_write(&folder.join("manifest.json"), manifest.as_bytes())?;
    }

    // Remove only files that used to belong to AIR-eda's manifest and were
    // dropped in this update (e.g. removed module or unused pinned part).
    for old_rel in previous_owned {
        if !files.contains_key(&old_rel) {
            if let Ok(stale) = ensure_within(folder, &old_rel) {
                if stale.is_file() {
                    let _ = fs::remove_file(&stale);
                    prune_empty_ancestors(folder, stale.parent());
                }
            }
        }
    }

    Ok((digest, true))
}

/// Read an AIR-eda project from `folder` (only reading `manifest.json` and the
/// paths declared inside it). Returns `(Project, raw_files_digest)`.
#[allow(dead_code)] // Used by local/desktop folder routes; not mounted on hosted cloud.
pub(crate) fn read_project_from_folder(folder: &Path) -> Result<(Project, String), String> {
    let manifest_path = folder.join("manifest.json");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("manifest.json を読み込めません ({}): {e}", manifest_path.display()))?;
    let owned_paths = project_archive::manifest_owned_paths(&manifest_raw)?;

    let mut files = project_archive::Files::new();
    files.insert("manifest.json".to_string(), manifest_raw);
    for rel in owned_paths {
        let full = ensure_within(folder, &rel)?;
        let content = fs::read_to_string(&full)
            .map_err(|e| format!("{rel} を読み込めません: {e}"))?;
        files.insert(rel, content);
    }
    let raw_digest = project_archive::files_digest(&files);
    let project = project_archive::files_project_relaxed(&files)?;
    Ok((project, raw_digest))
}

/// Fast metadata fingerprint for change detection (no JSON parsing unless mtime
/// or file size changes).
#[allow(dead_code)] // Used by local/desktop folder watcher; not mounted on hosted cloud.
pub(crate) fn folder_stat_fingerprint(folder: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let manifest_path = folder.join("manifest.json");
    let manifest_meta = fs::metadata(&manifest_path).ok()?;
    let manifest_raw = fs::read_to_string(&manifest_path).ok()?;
    let owned_paths = project_archive::manifest_owned_paths(&manifest_raw).ok()?;

    let mut hasher = Sha256::new();
    let feed = |hasher: &mut Sha256, label: &str, meta: &fs::Metadata| {
        hasher.update(label.as_bytes());
        hasher.update([0u8]);
        hasher.update(meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified() {
            if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                hasher.update(dur.as_secs().to_le_bytes());
                hasher.update(dur.subsec_nanos().to_le_bytes());
            }
        }
    };
    feed(&mut hasher, "manifest.json", &manifest_meta);
    for rel in owned_paths {
        let Ok(full) = ensure_within(folder, &rel) else {
            return None;
        };
        let meta = fs::metadata(&full).ok()?;
        feed(&mut hasher, &rel, &meta);
    }
    Some(format!("{:x}", hasher.finalize()))
}

/// Called from `AppState::finish_store` in local/desktop mode after SQLite
/// persistence succeeds. Mirrors the updated project into its linked folder if
/// one is configured.
pub(crate) fn sync_project_to_linked_folder(state: &AppState, project: &Project) {
    if state.auth.is_some() {
        return;
    }
    let Ok(Some(link)) = state.project_db.get_folder(&project.id) else {
        return;
    };
    let folder = PathBuf::from(&link.folder_path);
    match write_project_to_folder(project, &folder, Some(&link.last_synced_hash)) {
        Ok((digest, wrote)) => {
            if wrote {
                if let Err(err) = state
                    .project_db
                    .set_folder(&project.id, &link.folder_path, &digest)
                {
                    tracing::warn!(
                        "failed to update folder sync hash for {}: {}",
                        project.id,
                        err
                    );
                }
            }
        }
        Err(err) => {
            tracing::warn!(
                "failed to sync project {} to folder {}: {}",
                project.id,
                link.folder_path,
                err
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_rs::{BoardTrace, Component, Project};

    fn temp_dir(label: &str) -> PathBuf {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("air-eda-folder-{label}-{suffix}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_and_read_preserves_git_and_solidcraft_files() {
        let dir = temp_dir("coexist");
        fs::write(dir.join("enclosure.sc"), "solidcraft-cad-v1\n").unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(dir.join("README.md"), "# My hardware project\n").unwrap();

        let mut project = Project {
            id: "proj-git-1".to_string(),
            name: "MagSafe Debugger".to_string(),
            ..Project::default()
        };
        project.schematic.components.push(Component {
            id: "cmp-1".to_string(),
            refdes: "R1".to_string(),
            value: "10k".to_string(),
            footprint_ref: None,
            symbol_ref: None,
        });
        project.board.traces.push(BoardTrace {
            bulge: 0.0,
            id: "tr-1".to_string(),
            net_name: Some("VCC".to_string()),
            layer: "front_copper".to_string(),
            width: 2.5,
            x1: 10.0,
            y1: 20.0,
            x2: 40.0,
            y2: 20.0,
        });

        let (digest1, wrote1) = write_project_to_folder(&project, &dir, None).unwrap();
        assert!(wrote1);
        assert!(dir.join("manifest.json").is_file());
        assert!(dir.join("board.json").is_file());

        // Writing again with the same digest is a no-op.
        let (digest2, wrote2) =
            write_project_to_folder(&project, &dir, Some(&digest1)).unwrap();
        assert!(!wrote2);
        assert_eq!(digest1, digest2);

        // Non-AIR-eda files remain untouched.
        assert_eq!(
            fs::read_to_string(dir.join("enclosure.sc")).unwrap(),
            "solidcraft-cad-v1\n"
        );
        assert_eq!(
            fs::read_to_string(dir.join("README.md")).unwrap(),
            "# My hardware project\n"
        );
        assert_eq!(
            fs::read_to_string(dir.join(".git").join("HEAD")).unwrap(),
            "ref: refs/heads/main\n"
        );

        // Round-trip read reconstructs the project cleanly.
        let (loaded, loaded_digest) = read_project_from_folder(&dir).unwrap();
        assert_eq!(loaded.id, "proj-git-1");
        assert_eq!(loaded.name, "MagSafe Debugger");
        assert_eq!(loaded.board.traces.len(), 1);
        assert_eq!(loaded.board.traces[0].net_name.as_deref(), Some("VCC"));
        assert_eq!(loaded_digest, digest1);

        // Simulate a Git merge editing board.json without recomputing manifest.json hashes.
        let board_raw = fs::read_to_string(dir.join("board.json")).unwrap();
        let edited_board = board_raw.replace("\"VCC\"", "\"VBUS_5V\"");
        fs::write(dir.join("board.json"), edited_board).unwrap();

        let (merged, merged_digest) = read_project_from_folder(&dir).unwrap();
        assert_eq!(merged.board.traces[0].net_name.as_deref(), Some("VBUS_5V"));
        assert_ne!(merged_digest, digest1);

        let _ = fs::remove_dir_all(dir);
    }
}
