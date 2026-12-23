//! Per-file remembered viewer state (`file_states.json`) with LRU eviction (`MAX_FILE_STATES = 200`)
//! and atomic persistence.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

pub const MAX_FILE_STATES: usize = 200;

static STATE_TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedZoomMode {
    #[default]
    FitWindow,
    FitWidth,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileViewState {
    pub zoom_mode: SavedZoomMode,
    pub manual_scale: f64,
    pub pan_x: f64,
    pub pan_y: f64,
    pub pdf_scroll_x: f32,
    pub pdf_scroll_y: f32,
    pub page_index: usize,
    pub quarter_turns_cw: u8,
    pub flip_x: bool,
    pub last_opened_secs: u64,
}

impl Default for FileViewState {
    fn default() -> Self {
        Self {
            zoom_mode: SavedZoomMode::FitWindow,
            manual_scale: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            pdf_scroll_x: 0.0,
            pdf_scroll_y: 0.0,
            page_index: 0,
            quarter_turns_cw: 0,
            flip_x: false,
            last_opened_secs: 0,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct FileStateFile {
    entries: BTreeMap<String, FileViewState>,
}

#[derive(Debug)]
pub struct FileStateStore {
    path: PathBuf,
    entries: BTreeMap<String, FileViewState>,
    dirty: bool,
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_secs())
}

#[must_use]
pub fn normalize_file_state_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        stripped.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

fn evict_lru(entries: &mut BTreeMap<String, FileViewState>, limit: usize) {
    while entries.len() > limit {
        let oldest_key = entries
            .iter()
            .min_by_key(|(key, val)| (val.last_opened_secs, *key))
            .map(|(key, _)| key.clone());
        let Some(victim) = oldest_key else {
            break;
        };
        entries.remove(&victim);
    }
}

impl FileStateStore {
    #[must_use]
    pub fn default_path() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("", "", "KadrJ") {
            dirs.config_dir().join("file_states.json")
        } else {
            PathBuf::from("file_states.json")
        }
    }

    #[must_use]
    pub fn load_default() -> Self {
        Self::load_from(Self::default_path())
    }

    #[must_use]
    pub fn load_from(path: PathBuf) -> Self {
        let mut entries = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| {
                let clean = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
                serde_json::from_str::<FileStateFile>(clean).ok()
            })
            .map_or_else(BTreeMap::new, |file| file.entries);
        evict_lru(&mut entries, MAX_FILE_STATES);
        Self {
            path,
            entries,
            dirty: false,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn get(&self, file_path: &Path) -> Option<&FileViewState> {
        let key = normalize_file_state_key(file_path);
        self.entries.get(&key)
    }

    pub fn upsert(&mut self, file_path: &Path, mut state: FileViewState) {
        if state.last_opened_secs == 0 {
            state.last_opened_secs = current_unix_secs();
        }
        state.quarter_turns_cw %= 4;
        let key = normalize_file_state_key(file_path);
        self.entries.insert(key, state);
        evict_lru(&mut self.entries, MAX_FILE_STATES);
        self.dirty = true;
    }

    pub fn remove(&mut self, file_path: &Path) -> bool {
        let key = normalize_file_state_key(file_path);
        if self.entries.remove(&key).is_some() {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) -> io::Result<()> {
        self.entries.clear();
        self.dirty = true;
        self.save()
    }

    pub fn save_if_dirty(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        self.save()
    }

    pub fn save(&mut self) -> io::Result<()> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let payload = FileStateFile {
            entries: self.entries.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

        let file_name = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file_states.json");
        let seq = STATE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
        let tmp_path = match self.path.parent() {
            Some(parent) => parent.join(tmp_name),
            None => PathBuf::from(tmp_name),
        };

        if let Err(err) = fs::write(&tmp_path, json) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = fs::rename(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{FileStateStore, FileViewState, MAX_FILE_STATES, SavedZoomMode};

    static FILE_STATE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_state_path(label: &str) -> PathBuf {
        let seq = FILE_STATE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("kadrj_fstate_{label}_{}_{seq}", std::process::id()))
            .join("file_states.json")
    }

    #[test]
    fn roundtrip_and_clear_persist_atomically() {
        let path = temp_state_path("roundtrip");
        let mut store = FileStateStore::load_from(path.clone());
        assert!(store.is_empty());

        let target = PathBuf::from("sample_doc.pdf");
        store.upsert(
            &target,
            FileViewState {
                zoom_mode: SavedZoomMode::Manual,
                manual_scale: 1.75,
                page_index: 4,
                quarter_turns_cw: 1,
                flip_x: true,
                last_opened_secs: 100,
                ..FileViewState::default()
            },
        );
        store.save_if_dirty().unwrap();

        let mut reloaded = FileStateStore::load_from(path.clone());
        let got = reloaded.get(&target).unwrap();
        assert_eq!(got.zoom_mode, SavedZoomMode::Manual);
        assert!((got.manual_scale - 1.75).abs() < 1e-6);
        assert_eq!(got.page_index, 4);
        assert_eq!(got.quarter_turns_cw, 1);
        assert!(got.flip_x);

        reloaded.clear().unwrap();
        let cleared = FileStateStore::load_from(path.clone());
        assert!(cleared.is_empty());

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn lru_evicts_oldest_entries_above_limit() {
        let path = temp_state_path("lru");
        let mut store = FileStateStore::load_from(path.clone());
        for idx in 0..(MAX_FILE_STATES + 15) {
            let item_path = PathBuf::from(format!("file_{idx:03}.jpg"));
            store.upsert(
                &item_path,
                FileViewState {
                    page_index: idx,
                    last_opened_secs: (idx as u64) + 10,
                    ..FileViewState::default()
                },
            );
        }
        assert_eq!(store.len(), MAX_FILE_STATES);
        assert!(store.get(&PathBuf::from("file_000.jpg")).is_none());
        assert!(store.get(&PathBuf::from("file_014.jpg")).is_none());
        assert!(store.get(&PathBuf::from("file_015.jpg")).is_some());
        assert!(
            store
                .get(&PathBuf::from(format!(
                    "file_{:03}.jpg",
                    MAX_FILE_STATES + 14
                )))
                .is_some()
        );
    }
}
