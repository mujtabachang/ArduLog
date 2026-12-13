//! The local folder of downloaded logs, with a cached summary of each.

use crate::analysis::{Analysis, Summary};
use crate::dataflash::Log;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Raised when the summary gains fields or its meaning changes, so old caches are rebuilt.
const CACHE_VERSION: u32 = 2;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folder: PathBuf,
    /// Last map style chosen; empty until the user picks one, so nothing is downloaded before.
    pub map: String,
}

impl Default for Settings {
    fn default() -> Self {
        // Directly in the home folder: macOS asks for permission before letting apps use Documents.
        Settings { folder: dirs::home_dir().unwrap_or_default().join("ArduPilot Logs"), map: String::new() }
    }
}

fn app_file(name: &str) -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("ArduLog").join(name))
}

fn read_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(app_file(name)?).ok()?).ok()
}

fn write_json<T: Serialize>(name: &str, value: &T) {
    let Some(path) = app_file(name) else { return };
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    if let Ok(json) = serde_json::to_vec_pretty(value) {
        let _ = std::fs::write(path, json);
    }
}

impl Settings {
    pub fn load() -> Self {
        read_json("settings.json").unwrap_or_default()
    }
    pub fn save(&self) {
        write_json("settings.json", self);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub size: u64,
    pub modified: u64,
    pub summary: Result<Summary, String>,
}

impl Entry {
    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    version: u32,
    entries: HashMap<PathBuf, Entry>,
}

/// Lists the logs in a folder, newest first. Only new or changed files are parsed.
pub fn scan(folder: &Path) -> Result<Vec<Entry>, String> {
    if !folder.exists() {
        return Ok(Vec::new());
    }
    let mut cache: Cache = read_json("library.json").filter(|c: &Cache| c.version == CACHE_VERSION).unwrap_or_default();
    let files = std::fs::read_dir(folder).map_err(|e| format!("Cannot read {}: {e}", folder.display()))?;
    let mut entries = Vec::new();
    let mut changed = cache.version != CACHE_VERSION;
    for file in files.flatten() {
        let path = file.path();
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin")) {
            continue;
        }
        let Ok(meta) = file.metadata() else { continue };
        let modified =
            meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let known = cache.entries.get(&path).filter(|e| e.size == meta.len() && e.modified == modified);
        entries.push(known.cloned().unwrap_or_else(|| {
            changed = true;
            let summary = std::fs::read(&path)
                .map_err(|e| format!("Cannot read this file: {e}"))
                .and_then(Log::parse)
                .map(|log| Analysis::new(&log).summary);
            Entry { path, size: meta.len(), modified, summary }
        }));
    }
    let date = |e: &Entry| e.summary.as_ref().ok().and_then(|s| s.start_utc).unwrap_or(0);
    entries.sort_by(|a, b| (date(b), b.name()).cmp(&(date(a), a.name())));
    if changed {
        cache.version = CACHE_VERSION;
        // Forget files that left this folder, but keep what is known about other folders.
        cache.entries.retain(|p, _| p.parent() != Some(folder));
        cache.entries.extend(entries.iter().map(|e| (e.path.clone(), e.clone())));
        write_json("library.json", &cache);
    }
    Ok(entries)
}
