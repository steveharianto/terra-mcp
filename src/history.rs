use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::wld::backup_file_once;

const MAX_HISTORY_ENTRIES: usize = 15;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u32,
    pub timestamp_unix: u64,
    pub action: String,
    pub has_twld: bool,
}

fn history_dir(wld_path: &Path) -> PathBuf {
    let parent = wld_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = wld_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("world");
    parent.join(".terra-mcp-history").join(stem)
}

fn manifest_path(dir: &Path) -> PathBuf {
    dir.join("history.json")
}

fn snap_wld_path(dir: &Path, id: u32) -> PathBuf {
    dir.join(format!("{id:04}.wld"))
}

fn snap_twld_path(dir: &Path, id: u32) -> PathBuf {
    dir.join(format!("{id:04}.twld"))
}

fn load_manifest(dir: &Path) -> Vec<HistoryEntry> {
    let p = manifest_path(dir);
    let Ok(text) = fs::read_to_string(&p) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_manifest(dir: &Path, entries: &[HistoryEntry]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Failed to create history dir: {e}"))?;
    let text = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
    fs::write(manifest_path(dir), text).map_err(|e| format!("Failed to write history manifest: {e}"))
}

/// Save a snapshot of the current `.wld` (and sibling `.twld` if present) before a mutation.
/// Also ensures the one-time `.terra-mcp.bak` safety backup exists.
pub fn push_snapshot(wld_path: &Path, action: &str) -> Result<HistoryEntry, String> {
    if !wld_path.is_file() {
        return Err(format!("World file not found: {}", wld_path.display()));
    }
    let _ = backup_file_once(wld_path);
    let sidecar_ext = if wld_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("plr"))
        == Some(true)
    {
        "tplr"
    } else {
        "twld"
    };
    let twld_path = wld_path.with_extension(sidecar_ext);
    let has_twld = twld_path.is_file();
    if has_twld {
        let _ = backup_file_once(&twld_path);
    }

    let dir = history_dir(wld_path);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create history dir: {e}"))?;

    let mut entries = load_manifest(&dir);
    let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    let timestamp_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    fs::copy(wld_path, snap_wld_path(&dir, next_id))
        .map_err(|e| format!("Failed to snapshot .wld: {e}"))?;
    if has_twld {
        fs::copy(&twld_path, snap_twld_path(&dir, next_id))
            .map_err(|e| format!("Failed to snapshot .twld: {e}"))?;
    }

    let entry = HistoryEntry {
        id: next_id,
        timestamp_unix,
        action: action.to_string(),
        has_twld,
    };
    entries.push(entry.clone());

    while entries.len() > MAX_HISTORY_ENTRIES {
        let old = entries.remove(0);
        let _ = fs::remove_file(snap_wld_path(&dir, old.id));
        let _ = fs::remove_file(snap_twld_path(&dir, old.id));
    }

    save_manifest(&dir, &entries)?;
    Ok(entry)
}

/// List saved undo snapshots for a world (oldest first).
pub fn list_history(wld_path: &Path) -> Vec<HistoryEntry> {
    load_manifest(&history_dir(wld_path))
}

/// Restore a world from its latest snapshot (or a specific `snapshot_id`).
/// Restoring the latest pops it; restoring an older ID restores it and truncates newer snapshots.
pub fn undo(wld_path: &Path, snapshot_id: Option<u32>) -> Result<HistoryEntry, String> {
    let dir = history_dir(wld_path);
    let mut entries = load_manifest(&dir);
    if entries.is_empty() {
        return Err("No undo history snapshots found for this world.".to_string());
    }

    let idx = match snapshot_id {
        None => entries.len() - 1,
        Some(target_id) => entries
            .iter()
            .position(|e| e.id == target_id)
            .ok_or_else(|| format!("Snapshot ID {target_id} not found in history."))?,
    };

    let entry = entries[idx].clone();
    let sw = snap_wld_path(&dir, entry.id);
    if !sw.is_file() {
        return Err(format!("Snapshot file missing: {}", sw.display()));
    }
    fs::copy(&sw, wld_path).map_err(|e| format!("Failed to restore .wld snapshot: {e}"))?;

    if entry.has_twld {
        let st = snap_twld_path(&dir, entry.id);
        let sidecar_ext = if wld_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("plr"))
            == Some(true)
        {
            "tplr"
        } else {
            "twld"
        };
        if st.is_file() {
            fs::copy(&st, wld_path.with_extension(sidecar_ext))
                .map_err(|e| format!("Failed to restore .{sidecar_ext} snapshot: {e}"))?;
        }
    }

    // Remove the restored snapshot and any newer snapshots after it
    let removed: Vec<HistoryEntry> = entries.drain(idx..).collect();
    for old in removed {
        let _ = fs::remove_file(snap_wld_path(&dir, old.id));
        let _ = fs::remove_file(snap_twld_path(&dir, old.id));
    }
    save_manifest(&dir, &entries)?;

    Ok(entry)
}
