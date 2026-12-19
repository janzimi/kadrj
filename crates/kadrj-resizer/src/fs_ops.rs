//! Filesystem helpers: Windows long paths, Read-Only handling, atomic writes, and UTC logs.

use std::any::Any;
use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::hash::BuildHasher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::settings::{MessageLocale, ResizerSettings};

static TEMP_FILE_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
#[must_use]
pub fn to_fs_path(path: &Path) -> Cow<'_, Path> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::Component;

    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if abs.components().any(|c| matches!(c, Component::ParentDir)) {
        return Cow::Borrowed(path);
    }

    let wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
    if wide.len() < 200 {
        return Cow::Borrowed(path);
    }

    let backslash = u16::from(b'\\');
    let qmark = u16::from(b'?');
    let dot = u16::from(b'.');
    let colon = u16::from(b':');

    if wide.len() >= 4
        && wide[0] == backslash
        && wide[1] == backslash
        && (wide[2] == qmark || wide[2] == dot)
        && wide[3] == backslash
    {
        return Cow::Owned(abs);
    }

    if wide.len() >= 2 && wide[0] == backslash && wide[1] == backslash {
        let mut pref: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        pref.extend_from_slice(&wide[2..]);
        return Cow::Owned(PathBuf::from(OsString::from_wide(&pref)));
    }

    if wide.len() >= 2 && wide[1] == colon {
        let mut pref: Vec<u16> = r"\\?\".encode_utf16().collect();
        pref.extend_from_slice(&wide);
        return Cow::Owned(PathBuf::from(OsString::from_wide(&pref)));
    }

    Cow::Owned(abs)
}

#[cfg(not(windows))]
#[must_use]
pub fn to_fs_path(path: &Path) -> Cow<'_, Path> {
    Cow::Borrowed(path)
}

#[must_use]
pub fn normalize_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy().replace('/', "\\");
        let trimmed = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            s
        };
        trimmed.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
}

#[must_use]
pub fn is_same_extension(path: &Path, target_ext: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(target_ext))
}

#[must_use]
pub fn is_jpeg_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("jpg")
            || ext.eq_ignore_ascii_case("jpeg")
            || ext.eq_ignore_ascii_case("jpe")
            || ext.eq_ignore_ascii_case("jfif")
    })
}

#[must_use]
pub fn clear_readonly(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let mut perms = meta.permissions();
    if !perms.readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(not(unix))]
    {
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "Windows Read-Only attribute must be cleared before overwriting or deleting user-selected files"
        )]
        perms.set_readonly(false);
    }
    fs::set_permissions(path, perms).is_ok()
}

pub fn remove_file_force(path: &Path) -> io::Result<()> {
    let fs_path = to_fs_path(path);
    match fs::remove_file(&fs_path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied && clear_readonly(&fs_path) => {
            fs::remove_file(&fs_path)
        }
        Err(err) => Err(err),
    }
}

#[must_use]
pub fn next_temp_path(parent: &Path) -> PathBuf {
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".kadrj_tmp_{}_{}", std::process::id(), seq))
}

pub fn commit_temp_file(tmp_path: &Path, target_path: &Path) -> io::Result<()> {
    let fs_tmp = to_fs_path(tmp_path);
    let fs_target = to_fs_path(target_path);

    if let Err(err) = fs::rename(&fs_tmp, &fs_target) {
        let retry = if err.kind() == io::ErrorKind::PermissionDenied && clear_readonly(&fs_target) {
            fs::rename(&fs_tmp, &fs_target)
        } else {
            Err(err)
        };
        if let Err(err) = retry {
            let _ = fs::remove_file(&fs_tmp);
            return Err(err);
        }
    }

    Ok(())
}

pub fn save_bytes_atomic(bytes: &[u8], target_path: &Path) -> io::Result<()> {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let tmp_path = next_temp_path(parent);
    let fs_tmp = to_fs_path(&tmp_path);

    if let Err(err) = fs::write(&fs_tmp, bytes) {
        let _ = fs::remove_file(&fs_tmp);
        return Err(err);
    }

    commit_temp_file(&tmp_path, target_path)
}

#[must_use]
pub fn reserve_named_output_path<S: BuildHasher>(
    parent: &Path,
    stem: &str,
    ext: &str,
    reserved: &Mutex<HashSet<String, S>>,
) -> PathBuf {
    let mut guard = reserved.lock().unwrap_or_else(PoisonError::into_inner);
    let mut candidate = parent.join(format!("{stem}.{ext}"));
    let mut counter = 1u32;

    loop {
        let key = normalize_key(&candidate);
        if !to_fs_path(&candidate).exists() && !guard.contains(&key) {
            guard.insert(key);
            return candidate;
        }
        candidate = parent.join(format!("{stem} ({counter}).{ext}"));
        counter += 1;
    }
}

#[must_use]
pub fn reserve_output_path<S: BuildHasher>(
    file_path: &Path,
    settings: &ResizerSettings,
    reserved: &Mutex<HashSet<String, S>>,
) -> PathBuf {
    let ext = settings.format.extension();

    if settings.delete_originals && is_same_extension(file_path, ext) {
        return file_path.to_path_buf();
    }

    let parent = file_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = file_path
        .file_stem()
        .map_or_else(|| "image".to_string(), |s| s.to_string_lossy().into_owned());

    reserve_named_output_path(parent, &stem, ext, reserved)
}

pub fn reserve_output_dir<S: BuildHasher>(
    file_path: &Path,
    reserved: &Mutex<HashSet<String, S>>,
    locale: MessageLocale,
) -> Result<PathBuf, String> {
    let parent = file_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = file_path.file_stem().map_or_else(
        || "document".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );

    let mut guard = reserved.lock().unwrap_or_else(PoisonError::into_inner);
    let mut candidate = parent.join(&stem);
    let mut counter = 1u32;

    loop {
        let key = normalize_key(&candidate);
        if !to_fs_path(&candidate).exists() && !guard.contains(&key) {
            fs::create_dir_all(to_fs_path(&candidate)).map_err(|e| {
                let prefix = locale.pick(
                    "Не удалось создать папку для страниц PDF",
                    "Failed to create folder for PDF pages",
                );
                format!("{prefix}: {e}")
            })?;
            guard.insert(key);
            return Ok(candidate);
        }
        candidate = parent.join(format!("{stem} ({counter})"));
        counter += 1;
    }
}

#[must_use]
pub fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }

    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[must_use]
pub fn current_utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_utc_timestamp(secs)
}

#[must_use]
pub fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unexpected panic".to_string()
    }
}

#[must_use]
pub fn append_log_entry(
    file_path: &Path,
    msg: &str,
    is_warning: bool,
    locale: MessageLocale,
    fallback_log_dir: Option<&Path>,
) -> Option<PathBuf> {
    let mut candidates = Vec::with_capacity(3);
    if let Some(parent) = file_path.parent()
        && !parent.as_os_str().is_empty()
    {
        candidates.push((parent.join("log.txt"), false));
    }
    if let Some(dir) = fallback_log_dir {
        candidates.push((dir.join("log.txt"), true));
    }
    candidates.push((
        std::env::temp_dir()
            .join("kadrj")
            .join("logs")
            .join("log.txt"),
        true,
    ));

    let ts = current_utc_timestamp();
    let prefix = if is_warning {
        locale.pick("Предупреждение для файла", "Warning for file")
    } else {
        locale.pick("Ошибка с файлом", "Error with file")
    };
    let line = format!("[{ts}] {prefix} {}: {msg}", file_path.display());

    for (log_path, ensure_dir) in candidates {
        if ensure_dir
            && let Some(parent) = log_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(to_fs_path(parent));
        }
        let fs_log = to_fs_path(&log_path);
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&fs_log)
            && writeln!(file, "{line}").is_ok()
        {
            return Some(log_path);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::settings::MessageLocale;

    use super::{
        clear_readonly, format_utc_timestamp, panic_message, reserve_output_dir, save_bytes_atomic,
    };

    static FS_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = FS_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_fs_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            if let Ok(entries) = fs::read_dir(&self.path) {
                for entry in entries.flatten() {
                    let _ = clear_readonly(&entry.path());
                }
            }
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn format_utc_timestamp_known_dates() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_utc_timestamp(1_709_210_096),
            "2024-02-29 12:34:56 UTC"
        );
    }

    #[test]
    fn reserve_output_dir_avoids_existing_folder_collision() {
        let dir = TempDir::new("pdf_dir");
        let pdf_path = dir.path().join("report.pdf");
        fs::create_dir(dir.path().join("report")).unwrap();

        let reserved = Mutex::new(HashSet::new());
        let first = reserve_output_dir(&pdf_path, &reserved, MessageLocale::En).unwrap();
        assert_eq!(first, dir.path().join("report (1)"));
        assert!(first.is_dir());

        let second = reserve_output_dir(&pdf_path, &reserved, MessageLocale::En).unwrap();
        assert_eq!(second, dir.path().join("report (2)"));
        assert!(second.is_dir());
    }

    #[test]
    fn save_bytes_atomic_replaces_readonly_target_without_temp_leftovers() {
        let dir = TempDir::new("atomic_ro");
        let target = dir.path().join("file.bin");
        fs::write(&target, b"initial").unwrap();

        let mut perms = fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&target, perms).unwrap();

        save_bytes_atomic(b"updated", &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"updated");

        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], "file.bin");
    }

    #[test]
    fn panic_message_extracts_str_string_and_fallback() {
        let s: Box<dyn std::any::Any + Send> = Box::new("boom");
        assert_eq!(panic_message(s.as_ref()), "boom");

        let owned: Box<dyn std::any::Any + Send> = Box::new(String::from("owned boom"));
        assert_eq!(panic_message(owned.as_ref()), "owned boom");

        let num: Box<dyn std::any::Any + Send> = Box::new(42u32);
        assert_eq!(panic_message(num.as_ref()), "unexpected panic");
    }

    #[cfg(windows)]
    #[test]
    fn to_fs_path_adds_verbatim_prefix_for_long_paths() {
        use super::to_fs_path;

        let mut deep = PathBuf::from(r"C:\");
        for i in 0..8 {
            deep.push(format!("segment_{i:02}_0123456789abcdef0123456789"));
        }
        deep.push("photo.jpg");
        let converted = to_fs_path(&deep);
        assert!(converted.to_string_lossy().starts_with(r"\\?\"));
    }
}
