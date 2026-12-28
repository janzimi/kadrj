//! Hybrid `UndoSnapshot` storage (`<= 16 MiB` in RAM, `> 16 MiB..=512 MiB` in RAII session
//! temp files) and streaming atomic restore with `0..100%` progress and cooperative cancellation.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, SystemTime};

use kadrj_resizer::fs_ops::{commit_temp_file, next_temp_path, to_fs_path};
use kadrj_viewer::{SaveError, with_file_save_lock};

pub(crate) const MAX_MEMORY_UNDO_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const MAX_DISK_UNDO_BYTES: u64 = 512 * 1024 * 1024;
const STREAM_COPY_BUF_BYTES: usize = 256 * 1024;
const STALE_UNDO_MAX_AGE: Duration = Duration::from_hours(12);

static TEMP_UNDO_COUNTER: AtomicU64 = AtomicU64::new(1);
static STALE_CLEANUP: Once = Once::new();

#[derive(Debug)]
pub(crate) struct TempUndoFile {
    path: PathBuf,
    byte_len: u64,
}

impl Drop for TempUndoFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(to_fs_path(&self.path));
    }
}

#[derive(Debug, Clone)]
pub(crate) enum UndoSnapshot {
    Memory(Arc<Vec<u8>>),
    TempFile(Arc<TempUndoFile>),
}

impl UndoSnapshot {
    pub(crate) fn byte_len(&self) -> u64 {
        match self {
            Self::Memory(bytes) => bytes.len() as u64,
            Self::TempFile(file) => file.byte_len,
        }
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        match self {
            Self::Memory(bytes) => bytes.len(),
            Self::TempFile(_) => 0,
        }
    }

    pub(crate) fn temp_file_bytes(&self) -> u64 {
        match self {
            Self::Memory(_) => 0,
            Self::TempFile(file) => file.byte_len,
        }
    }

    #[cfg(test)]
    fn temp_path(&self) -> Option<&Path> {
        match self {
            Self::Memory(_) => None,
            Self::TempFile(file) => Some(file.path.as_path()),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DiskReplaceUndo {
    pub(crate) active_path: PathBuf,
    pub(crate) original_path: PathBuf,
    pub(crate) snapshot: UndoSnapshot,
    pub(crate) replaced_in_place: bool,
}

#[cfg(any(not(windows), test))]
fn sanitize_undo_user_tag(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        }
        if out.len() >= 32 {
            break;
        }
    }
    if out.is_empty() {
        "user".to_string()
    } else {
        out
    }
}

fn undo_temp_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::temp_dir().join("kadrj-undo")
    }
    #[cfg(not(windows))]
    {
        let raw = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_default();
        let tag = sanitize_undo_user_tag(&raw);
        std::env::temp_dir().join(format!("kadrj-undo-{tag}"))
    }
}

fn next_undo_temp_path(dir: &Path) -> PathBuf {
    let seq = TEMP_UNDO_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    dir.join(format!("undo-{pid}-{seq}.tmp"))
}

fn cleanup_stale_files_in_dir(dir: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(to_fs_path(dir)) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let entry_path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let is_stale = meta
            .modified()
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok())
            .is_some_and(|age| age >= max_age);
        if is_stale {
            let _ = fs::remove_file(entry_path);
        }
    }
}

fn cleanup_stale_temp_files_once(dir: &Path) {
    STALE_CLEANUP.call_once(|| {
        cleanup_stale_files_in_dir(dir, STALE_UNDO_MAX_AGE);
    });
}

fn open_unique_temp_file(undo_dir: &Path) -> Option<(PathBuf, File)> {
    for _ in 0..32 {
        let candidate = next_undo_temp_path(undo_dir);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to_fs_path(&candidate))
        {
            Ok(file) => return Some((candidate, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

fn copy_to_temp_undo(
    source: &Path,
    undo_dir: &Path,
    max_bytes: u64,
    cancel: Option<&AtomicBool>,
) -> Option<UndoSnapshot> {
    fs::create_dir_all(to_fs_path(undo_dir)).ok()?;
    let mut reader = File::open(to_fs_path(source)).ok()?;
    let (tmp_path, mut writer) = open_unique_temp_file(undo_dir)?;
    let mut buf = vec![0u8; STREAM_COPY_BUF_BYTES];
    let mut copied: u64 = 0;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            drop(writer);
            let _ = fs::remove_file(to_fs_path(&tmp_path));
            return None;
        }
        let Ok(read_len) = reader.read(&mut buf) else {
            drop(writer);
            let _ = fs::remove_file(to_fs_path(&tmp_path));
            return None;
        };
        if read_len == 0 {
            break;
        }
        copied = copied.saturating_add(read_len as u64);
        if copied > max_bytes || writer.write_all(&buf[..read_len]).is_err() {
            drop(writer);
            let _ = fs::remove_file(to_fs_path(&tmp_path));
            return None;
        }
    }
    if writer.flush().is_err() {
        drop(writer);
        let _ = fs::remove_file(to_fs_path(&tmp_path));
        return None;
    }
    drop(writer);
    Some(UndoSnapshot::TempFile(Arc::new(TempUndoFile {
        path: tmp_path,
        byte_len: copied,
    })))
}

fn snapshot_original_in_dir(
    source: &Path,
    undo_dir: &Path,
    mem_threshold: u64,
    max_bytes: u64,
    cancel: Option<&AtomicBool>,
) -> Option<UndoSnapshot> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return None;
    }
    let fs_src = to_fs_path(source);
    let meta = fs::metadata(&fs_src).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    if meta.len() <= mem_threshold {
        let bytes = fs::read(&fs_src).ok()?;
        if (bytes.len() as u64) > max_bytes {
            return None;
        }
        if (bytes.len() as u64) <= mem_threshold {
            return Some(UndoSnapshot::Memory(Arc::new(bytes)));
        }
    }
    copy_to_temp_undo(source, undo_dir, max_bytes, cancel)
}

pub(crate) fn snapshot_original_for_undo(source: &Path) -> Option<UndoSnapshot> {
    let dir = undo_temp_dir();
    cleanup_stale_temp_files_once(&dir);
    snapshot_original_in_dir(
        source,
        &dir,
        MAX_MEMORY_UNDO_BYTES,
        MAX_DISK_UNDO_BYTES,
        None,
    )
}

pub(crate) fn snapshot_original_for_undo_cancellable(
    source: &Path,
    cancel: &AtomicBool,
) -> Option<UndoSnapshot> {
    let dir = undo_temp_dir();
    cleanup_stale_temp_files_once(&dir);
    snapshot_original_in_dir(
        source,
        &dir,
        MAX_MEMORY_UNDO_BYTES,
        MAX_DISK_UNDO_BYTES,
        Some(cancel),
    )
}

fn write_chunks_with_progress<R: Read>(
    reader: &mut R,
    writer: &mut File,
    total_bytes: u64,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(u8),
) -> Result<u64, SaveError> {
    let mut buf = vec![0u8; STREAM_COPY_BUF_BYTES];
    let mut written: u64 = 0;
    let mut last_pct: u8 = 5;
    on_progress(last_pct);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(SaveError::Cancelled);
        }
        let count = reader
            .read(&mut buf)
            .map_err(|err| SaveError::IoFailed(err.to_string()))?;
        if count == 0 {
            break;
        }
        writer
            .write_all(&buf[..count])
            .map_err(|err| SaveError::IoFailed(err.to_string()))?;
        written = written.saturating_add(count as u64);
        if let Some(scaled) = written.saturating_mul(90).checked_div(total_bytes) {
            let pct = (5 + scaled).min(95) as u8;
            if pct > last_pct {
                last_pct = pct;
                on_progress(pct);
            }
        }
    }
    writer
        .flush()
        .map_err(|err| SaveError::IoFailed(err.to_string()))?;
    Ok(written)
}

pub(crate) fn restore_snapshot_to_path_with_progress(
    snapshot: &UndoSnapshot,
    target: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<u64, SaveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(SaveError::Cancelled);
    }
    with_file_save_lock(target, || {
        if cancel.load(Ordering::Relaxed) {
            return Err(SaveError::Cancelled);
        }
        let parent = target.parent().unwrap_or_else(|| Path::new(""));
        let tmp_path = next_temp_path(parent);
        let fs_tmp = to_fs_path(&tmp_path);
        let mut writer =
            File::create(&fs_tmp).map_err(|err| SaveError::IoFailed(err.to_string()))?;
        let total_bytes = snapshot.byte_len();
        let copy_res = match snapshot {
            UndoSnapshot::Memory(bytes) => {
                let mut cursor = io::Cursor::new(bytes.as_slice());
                write_chunks_with_progress(
                    &mut cursor,
                    &mut writer,
                    total_bytes,
                    cancel,
                    &mut on_progress,
                )
            }
            UndoSnapshot::TempFile(temp_file) => match File::open(to_fs_path(&temp_file.path)) {
                Ok(mut reader) => write_chunks_with_progress(
                    &mut reader,
                    &mut writer,
                    total_bytes,
                    cancel,
                    &mut on_progress,
                ),
                Err(err) => Err(SaveError::IoFailed(err.to_string())),
            },
        };
        drop(writer);
        let bytes_written = match copy_res {
            Ok(count) => count,
            Err(err) => {
                let _ = fs::remove_file(&fs_tmp);
                return Err(err);
            }
        };
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(SaveError::Cancelled);
        }
        if let Err(err) = commit_temp_file(&tmp_path, target) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(SaveError::IoFailed(err.to_string()));
        }
        on_progress(100);
        Ok(bytes_written)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use kadrj_viewer::SaveError;

    use super::{
        UndoSnapshot, cleanup_stale_files_in_dir, restore_snapshot_to_path_with_progress,
        sanitize_undo_user_tag, snapshot_original_in_dir,
    };

    fn make_test_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kadrj-undo-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn small_file_uses_memory_snapshot_and_restores_exact_bytes() {
        let root = make_test_dir("mem");
        let undo_dir = root.join("undo");
        let file = root.join("sample.bin");
        let orig = b"hello hybrid undo memory".to_vec();
        fs::write(&file, &orig).unwrap();

        let snap = snapshot_original_in_dir(&file, &undo_dir, 64, 1024, None).unwrap();
        assert!(matches!(snap, UndoSnapshot::Memory(_)));
        assert_eq!(snap.memory_bytes(), orig.len());
        assert_eq!(snap.temp_file_bytes(), 0);

        fs::write(&file, b"modified").unwrap();
        let cancel = AtomicBool::new(false);
        let mut last_pct = 0;
        let restored = restore_snapshot_to_path_with_progress(&snap, &file, &cancel, |pct| {
            last_pct = pct;
        })
        .unwrap();
        assert_eq!(restored, orig.len() as u64);
        assert_eq!(last_pct, 100);
        assert_eq!(fs::read(&file).unwrap(), orig);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn large_file_uses_temp_file_with_zero_ram_and_raii_drop() {
        let root = make_test_dir("temp");
        let undo_dir = root.join("undo");
        let file = root.join("large.tif");
        let orig = vec![0x5Au8; 512];
        fs::write(&file, &orig).unwrap();

        let snap = snapshot_original_in_dir(&file, &undo_dir, 64, 2048, None).unwrap();
        assert!(matches!(snap, UndoSnapshot::TempFile(_)));
        assert_eq!(snap.memory_bytes(), 0);
        assert_eq!(snap.temp_file_bytes(), 512);
        let tmp_path = snap.temp_path().unwrap().to_path_buf();
        assert!(tmp_path.is_file());

        let cloned = snap.clone();
        drop(snap);
        assert!(tmp_path.is_file());

        fs::write(&file, b"overwritten").unwrap();
        let cancel = AtomicBool::new(false);
        let mut last_pct = 0;
        restore_snapshot_to_path_with_progress(&cloned, &file, &cancel, |pct| {
            last_pct = pct;
        })
        .unwrap();
        assert_eq!(last_pct, 100);
        assert_eq!(fs::read(&file).unwrap(), orig);

        drop(cloned);
        assert!(!tmp_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_respects_cooperative_cancel_before_commit() {
        let root = make_test_dir("cancel");
        let undo_dir = root.join("undo");
        let file = root.join("doc.bin");
        fs::write(&file, b"original-data").unwrap();
        let snap = snapshot_original_in_dir(&file, &undo_dir, 4, 1024, None).unwrap();
        fs::write(&file, b"new-data").unwrap();

        let cancel = AtomicBool::new(true);
        let res = restore_snapshot_to_path_with_progress(&snap, &file, &cancel, |_| {});
        assert!(matches!(res, Err(SaveError::Cancelled)));
        assert_eq!(fs::read(&file).unwrap(), b"new-data");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn oversized_file_returns_none_and_stale_cleanup_removes_old_files() {
        let root = make_test_dir("stale");
        let undo_dir = root.join("undo");
        let big = root.join("too-big.bin");
        fs::write(&big, vec![1u8; 256]).unwrap();
        assert!(snapshot_original_in_dir(&big, &undo_dir, 64, 128, None).is_none());

        fs::create_dir_all(&undo_dir).unwrap();
        let leftover = undo_dir.join("undo-old.tmp");
        fs::write(&leftover, b"stale").unwrap();
        cleanup_stale_files_in_dir(&undo_dir, Duration::ZERO);
        assert!(!leftover.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_user_tag_keeps_safe_ascii_and_falls_back() {
        assert_eq!(sanitize_undo_user_tag("teacher_01"), "teacher_01");
        assert_eq!(sanitize_undo_user_tag("../root/a b"), "rootab");
        assert_eq!(sanitize_undo_user_tag("учитель"), "user");
        assert_eq!(sanitize_undo_user_tag(""), "user");
    }
}
