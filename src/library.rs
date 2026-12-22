//! The local folder of downloaded logs, with a cached summary of each.

use crate::analysis::{Analysis, Summary};
use crate::dataflash::Log;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Raised when the summary gains fields or its meaning changes, so old caches are rebuilt.
const CACHE_VERSION: u32 = 3;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folder: PathBuf,
    /// Last map style chosen; empty until the user picks one, so nothing is downloaded before.
    pub map: String,
    pub replay_charts: bool,
    /// None follows the system appearance.
    pub dark: Option<bool>,
    /// User edits live outside the disposable summary cache.
    pub labels: HashMap<PathBuf, Labels>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Labels {
    pub name: String,
    pub tags: Vec<String>,
    pub favorite: bool,
}

impl Labels {
    pub fn new(name: &str, tags: &str, favorite: bool) -> Self {
        let mut unique: Vec<String> = Vec::new();
        for tag in tags.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !unique.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                unique.push(tag.to_string());
            }
        }
        Labels { name: name.trim().into(), tags: unique, favorite }
    }
}

impl Default for Settings {
    fn default() -> Self {
        // Directly in the home folder: macOS asks for permission before letting apps use Documents.
        Settings {
            folder: dirs::home_dir().unwrap_or_default().join("ArduPilot Logs"),
            map: String::new(),
            replay_charts: true,
            dark: None,
            labels: HashMap::new(),
        }
    }
}

fn app_file(name: &str) -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("ArduLog").join(name))
}

fn read_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(app_file(name)?).ok()?).ok()
}

fn write_json<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    let path = app_file(name).ok_or_else(|| std::io::Error::other("No configuration folder available"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(temp, path)
}

impl Settings {
    pub fn load() -> Self {
        read_json("settings.json").unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        write_json("settings.json", self)
    }
    pub fn set_labels(&mut self, path: PathBuf, labels: Labels) {
        if labels == Labels::default() {
            self.labels.remove(&path);
        } else {
            self.labels.insert(path, labels);
        }
    }
    pub fn flight_name(&self, path: &Path) -> Option<&str> {
        self.labels.get(path).map(|l| l.name.as_str()).filter(|s| !s.is_empty())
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

/// Never deletes for good: if the system has no trash for this place, the file stays where it is.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut trash = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        // The default asks Finder to do it, which needs an extra permission from the user.
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        trash.set_delete_method(DeleteMethod::NsFileManager);
    }
    trash.delete(path).map_err(|e| e.to_string())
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
        let _ = write_json("library.json", &cache);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_charts_stay_visible_for_old_settings_until_closed() {
        let mut settings: Settings = serde_json::from_str(r#"{"map":"Hybrid"}"#).unwrap();
        assert!(settings.replay_charts);
        settings.replay_charts = false;
        let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(!restored.replay_charts);
    }

    #[test]
    fn library_edits_round_trip_independently_of_the_cache_and_original_filename() {
        let mut settings: Settings = serde_json::from_str(r#"{"folder":"flights","map":"Hybrid"}"#).unwrap();
        let path = settings.folder.join("log_3_flight.bin");
        settings.set_labels(path.clone(), Labels::new(" First flight ", "test, windy, TEST, ", true));
        let mut restored: Settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let labels = &restored.labels[&path];
        assert_eq!(labels.name, "First flight");
        assert_eq!(labels.tags, ["test", "windy"]);
        assert!(labels.favorite);
        restored.set_labels(path.clone(), Labels::default());
        assert!(!restored.labels.contains_key(&path));
    }
}
