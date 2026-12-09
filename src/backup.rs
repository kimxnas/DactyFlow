//! Config backup & restore helpers (`.bak` plus timestamped snapshots).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::config::Config;

/// Directory holding timestamped config snapshots.
pub fn backup_dir() -> PathBuf {
    Config::default_config_dir().join("backups")
}

/// Snapshot the live `config.yml` (when present) into a `.bak` copy and a
/// timestamped snapshot, then prune snapshots down to the `keep` most recent.
///
/// Returns `0` when there was nothing to back up, otherwise the number of
/// snapshots written (always `1`).
pub fn backup_config(keep: usize) -> Result<usize> {
    let config_path = Config::default_path();
    if !config_path.exists() {
        return Ok(0);
    }

    let dir = backup_dir();
    std::fs::create_dir_all(&dir).context("failed to create backup directory")?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let snapshot = dir.join(format!("config_{ts}.yml"));
    let bak = config_path.with_extension("yml.bak");

    std::fs::copy(&config_path, &bak)
        .with_context(|| format!("failed to write {}", bak.display()))?;
    std::fs::copy(&config_path, &snapshot)
        .with_context(|| format!("failed to write {}", snapshot.display()))?;

    prune_snapshots(keep);
    Ok(1)
}

/// List available backups, newest first, with the live `.bak` copy first.
pub fn list_backups() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let bak = Config::default_path().with_extension("yml.bak");
    if bak.exists() {
        out.push(bak);
    }

    let dir = backup_dir();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut snaps: Vec<PathBuf> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| is_snapshot(p))
            .collect();
        snaps.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        out.extend(snaps);
    }
    out
}

/// Restore a backup file over the live `config.yml`.
pub fn restore(src: impl AsRef<Path>) -> Result<()> {
    let config_path = Config::default_path();
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).context("failed to create config directory")?;
    }
    std::fs::copy(src.as_ref(), &config_path)
        .with_context(|| format!("failed to restore {}", config_path.display()))?;
    Ok(())
}

fn is_snapshot(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("config_") && n.ends_with(".yml"))
}

fn prune_snapshots(keep: usize) {
    let dir = backup_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut snaps: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| is_snapshot(p))
        .collect();
    if snaps.len() <= keep {
        return;
    }
    snaps.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for old in snaps.into_iter().skip(keep) {
        let _ = std::fs::remove_file(old);
    }
}
