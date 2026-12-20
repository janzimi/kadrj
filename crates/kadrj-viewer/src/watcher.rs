//! Non-blocking folder watcher with supported-format filtering and RAII pause guard.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::formats::is_supported_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    FolderChanged,
    FileModified(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchError {
    pub message: String,
}

impl fmt::Display for WatchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "folder watcher error: {}", self.message)
    }
}

impl Error for WatchError {}

#[must_use]
pub fn classify_notify_event(event: &Event, paused: bool) -> Option<WatchEvent> {
    if paused {
        return None;
    }

    let relevant_paths: Vec<&PathBuf> = event
        .paths
        .iter()
        .filter(|path| is_supported_path(path))
        .collect();

    if relevant_paths.is_empty() {
        return None;
    }

    match event.kind {
        EventKind::Create(_)
        | EventKind::Remove(_)
        | EventKind::Modify(notify::event::ModifyKind::Name(_)) => Some(WatchEvent::FolderChanged),
        EventKind::Modify(_) => Some(WatchEvent::FileModified(relevant_paths[0].clone())),
        _ => None,
    }
}

pub struct WatchPauseGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for WatchPauseGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct FolderWatcher {
    _watcher: RecommendedWatcher,
    rx: mpsc::Receiver<WatchEvent>,
    pause_counter: Arc<AtomicUsize>,
    watched_dir: PathBuf,
}

impl FolderWatcher {
    pub fn watch(dir: &Path) -> Result<Self, WatchError> {
        let pause_counter = Arc::new(AtomicUsize::new(0));
        let callback_counter = Arc::clone(&pause_counter);
        let (tx, rx) = mpsc::channel();

        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(event) = res else {
                return;
            };
            let paused = callback_counter.load(Ordering::Acquire) > 0;
            if let Some(watch_event) = classify_notify_event(&event, paused) {
                let _ = tx.send(watch_event);
            }
        })
        .map_err(|err| WatchError {
            message: err.to_string(),
        })?;

        watcher
            .watch(dir, RecursiveMode::NonRecursive)
            .map_err(|err| WatchError {
                message: err.to_string(),
            })?;

        Ok(Self {
            _watcher: watcher,
            rx,
            pause_counter,
            watched_dir: dir.to_path_buf(),
        })
    }

    #[must_use]
    pub fn watched_dir(&self) -> &Path {
        &self.watched_dir
    }

    #[must_use]
    pub fn pause(&self) -> WatchPauseGuard {
        self.pause_counter.fetch_add(1, Ordering::AcqRel);
        WatchPauseGuard {
            counter: Arc::clone(&self.pause_counter),
        }
    }

    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.pause_counter.load(Ordering::Acquire) > 0
    }

    #[must_use]
    pub fn poll_events(&self) -> Vec<WatchEvent> {
        let mut out = Vec::new();
        let mut saw_folder_change = false;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                WatchEvent::FolderChanged => {
                    if !saw_folder_change {
                        saw_folder_change = true;
                        out.push(WatchEvent::FolderChanged);
                    }
                }
                WatchEvent::FileModified(path) => {
                    if !out.iter().any(
                        |existing| matches!(existing, WatchEvent::FileModified(p) if p == &path),
                    ) {
                        out.push(WatchEvent::FileModified(path));
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use notify::event::{CreateKind, DataChange, ModifyKind, RenameMode};
    use notify::{Event, EventKind};

    use super::{WatchEvent, WatchPauseGuard, classify_notify_event};

    #[test]
    fn classify_notify_event_filters_unsupported_files_and_honors_pause() {
        let jpg_create = Event {
            kind: EventKind::Create(CreateKind::File),
            paths: vec![PathBuf::from("photo.jpg")],
            attrs: notify::event::EventAttributes::new(),
        };
        assert_eq!(
            classify_notify_event(&jpg_create, false),
            Some(WatchEvent::FolderChanged)
        );
        assert_eq!(classify_notify_event(&jpg_create, true), None);

        let txt_create = Event {
            kind: EventKind::Create(CreateKind::File),
            paths: vec![PathBuf::from("notes.txt")],
            attrs: notify::event::EventAttributes::new(),
        };
        assert_eq!(classify_notify_event(&txt_create, false), None);

        let rename_event = Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            paths: vec![PathBuf::from("a.png"), PathBuf::from("b.png")],
            attrs: notify::event::EventAttributes::new(),
        };
        assert_eq!(
            classify_notify_event(&rename_event, false),
            Some(WatchEvent::FolderChanged)
        );

        let data_modify = Event {
            kind: EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            paths: vec![PathBuf::from("scan.tif")],
            attrs: notify::event::EventAttributes::new(),
        };
        assert_eq!(
            classify_notify_event(&data_modify, false),
            Some(WatchEvent::FileModified(PathBuf::from("scan.tif")))
        );
    }

    #[test]
    fn nested_raii_pause_guards_restore_active_state_on_drop() {
        let counter = Arc::new(AtomicUsize::new(0));
        assert_eq!(counter.load(Ordering::Acquire), 0);

        counter.fetch_add(1, Ordering::AcqRel);
        let outer = WatchPauseGuard {
            counter: Arc::clone(&counter),
        };
        assert_eq!(counter.load(Ordering::Acquire), 1);

        {
            counter.fetch_add(1, Ordering::AcqRel);
            let _inner = WatchPauseGuard {
                counter: Arc::clone(&counter),
            };
            assert_eq!(counter.load(Ordering::Acquire), 2);
        }

        assert_eq!(counter.load(Ordering::Acquire), 1);
        drop(outer);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }
}
