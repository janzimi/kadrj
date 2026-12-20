//! Async-friendly reader for the active file manager sort order
//! (Windows Explorer `IShellWindows` / `IFolderView2` and KDE Dolphin `.directory`).

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use crate::viewer_config::FallbackSortField;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileManagerSortField {
    Name,
    Modified,
    Size,
    Extension,
    Created,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileManagerSort {
    pub field: FileManagerSortField,
    pub descending: bool,
}

impl From<FileManagerSortField> for FallbackSortField {
    fn from(value: FileManagerSortField) -> Self {
        match value {
            FileManagerSortField::Name => Self::NaturalName,
            FileManagerSortField::Modified => Self::Modified,
            FileManagerSortField::Size => Self::Size,
            FileManagerSortField::Extension => Self::Extension,
            FileManagerSortField::Created => Self::Created,
        }
    }
}

#[must_use]
pub fn normalize_dir_key(path: &Path, case_insensitive: bool) -> String {
    let raw = path.to_string_lossy();
    let without_prefix = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let unified = without_prefix.replace('/', "\\");
    let trimmed = if (unified.len() > 3 || (unified.len() > 1 && unified.starts_with('\\')))
        && unified.ends_with('\\')
    {
        unified.trim_end_matches('\\')
    } else {
        &unified
    };
    if case_insensitive {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

#[must_use]
pub fn map_windows_sort_column(
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
    pid: u32,
    direction: i32,
) -> Option<FileManagerSort> {
    const STORAGE_FMTID: (u32, u16, u16, [u8; 8]) = (
        0xB725_F130,
        0x47EF,
        0x101A,
        [0xA5, 0xF1, 0x02, 0x60, 0x8C, 0x9E, 0xEB, 0xAC],
    );
    const FILENAME_FMTID: (u32, u16, u16, [u8; 8]) = (
        0x41CF_5AE0,
        0xF75A,
        0x4806,
        [0xBD, 0x87, 0x59, 0xC7, 0xD9, 0x24, 0x8E, 0xB9],
    );
    const ITEMTYPE_FMTID: (u32, u16, u16, [u8; 8]) = (
        0x2863_6AA6,
        0x953D,
        0x11D2,
        [0xB5, 0xD6, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0],
    );
    const FILEEXT_FMTID: (u32, u16, u16, [u8; 8]) = (
        0xE4F1_0A3C,
        0x49E6,
        0x405D,
        [0x82, 0x88, 0xA2, 0x3B, 0xD4, 0xEE, 0xAA, 0x6C],
    );

    let key = (data1, data2, data3, data4);
    let field = match (key, pid) {
        (STORAGE_FMTID, 10) | (FILENAME_FMTID, 100) => FileManagerSortField::Name,
        (STORAGE_FMTID, 14) => FileManagerSortField::Modified,
        (STORAGE_FMTID, 15) => FileManagerSortField::Created,
        (STORAGE_FMTID, 12) => FileManagerSortField::Size,
        (STORAGE_FMTID, 4) | (ITEMTYPE_FMTID, 11) | (FILEEXT_FMTID, 100) => {
            FileManagerSortField::Extension
        }
        _ => return None,
    };

    Some(FileManagerSort {
        field,
        descending: direction < 0,
    })
}

#[must_use]
pub fn parse_dolphin_directory_ini(content: &str) -> Option<FileManagerSort> {
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut in_dolphin = false;
    let mut role: Option<FileManagerSortField> = None;
    let mut descending: Option<bool> = None;

    for raw_line in clean.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(section) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_dolphin = section.trim().eq_ignore_ascii_case("Dolphin");
            continue;
        }
        if !in_dolphin {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();

        if key.eq_ignore_ascii_case("SortRole") {
            role = match value.to_ascii_lowercase().as_str() {
                "text" | "name" => Some(FileManagerSortField::Name),
                "modificationtime" | "date" => Some(FileManagerSortField::Modified),
                "creationtime" => Some(FileManagerSortField::Created),
                "size" => Some(FileManagerSortField::Size),
                "type" | "extension" => Some(FileManagerSortField::Extension),
                _ => None,
            };
        } else if key.eq_ignore_ascii_case("SortOrder") {
            match value {
                "1" => descending = Some(true),
                "0" => descending = Some(false),
                _ => {}
            }
        }
    }

    if role.is_none() && descending.is_none() {
        return None;
    }

    Some(FileManagerSort {
        field: role.unwrap_or(FileManagerSortField::Name),
        descending: descending.unwrap_or(false),
    })
}

#[cfg(windows)]
mod win_explorer {
    use std::path::{Path, PathBuf};

    use windows::Win32::System::Com::{
        CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        IFolderView2, IPersistFolder2, IShellBrowser, IShellWindows, SHGetNameFromIDList,
        SID_STopLevelBrowser, SIGDN_FILESYSPATH, SORTCOLUMN, ShellWindows,
    };
    use windows::core::{Interface, PWSTR};

    use crate::win_com::ComGuard;

    use super::{FileManagerSort, map_windows_sort_column, normalize_dir_key};

    struct PidlGuard(*mut ITEMIDLIST);

    impl Drop for PidlGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `IPersistFolder2::GetCurFolder` via the COM task allocator.
                unsafe { CoTaskMemFree(Some(self.0.cast())) };
            }
        }
    }

    struct CoStrGuard(PWSTR);

    impl Drop for CoStrGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `SHGetNameFromIDList` via the COM task allocator.
                unsafe { CoTaskMemFree(Some(self.0.0.cast())) };
            }
        }
    }

    fn folder_view_path(folder_view: &IFolderView2) -> Option<PathBuf> {
        // SAFETY: `folder_view` is a valid `IFolderView2` COM interface.
        let persist: IPersistFolder2 = unsafe { folder_view.GetFolder() }.ok()?;
        // SAFETY: `persist` is a valid `IPersistFolder2` COM interface.
        let pidl = unsafe { persist.GetCurFolder() }.ok()?;
        let pidl_guard = PidlGuard(pidl);
        if pidl_guard.0.is_null() {
            return None;
        }
        // SAFETY: `pidl_guard.0` is a valid non-null absolute PIDL.
        let raw_name = unsafe { SHGetNameFromIDList(pidl_guard.0, SIGDN_FILESYSPATH) }.ok()?;
        let name_guard = CoStrGuard(raw_name);
        if name_guard.0.is_null() {
            return None;
        }
        // SAFETY: `SHGetNameFromIDList` returns a NUL-terminated UTF-16 string owned until `CoTaskMemFree`.
        let text = unsafe { name_guard.0.to_string() }.ok()?;
        Some(PathBuf::from(text))
    }

    fn folder_view_primary_sort(folder_view: &IFolderView2) -> Option<FileManagerSort> {
        // SAFETY: `folder_view` is a valid `IFolderView2` COM interface.
        let count = unsafe { folder_view.GetSortColumnCount() }.ok()?;
        if count <= 0 {
            return None;
        }
        let mut column = SORTCOLUMN::default();
        // SAFETY: `folder_view` is a valid `IFolderView2` and the slice points to a writable `SORTCOLUMN`.
        unsafe { folder_view.GetSortColumns(std::slice::from_mut(&mut column)) }.ok()?;
        let fmtid = column.propkey.fmtid;
        map_windows_sort_column(
            fmtid.data1,
            fmtid.data2,
            fmtid.data3,
            fmtid.data4,
            column.propkey.pid,
            column.direction.0,
        )
    }

    pub(super) fn query_explorer_sort(target_dir: &Path) -> Option<FileManagerSort> {
        let _com = ComGuard::init_sta()?;
        let target_key = normalize_dir_key(target_dir, true);

        // SAFETY: COM is initialized on this thread and `ShellWindows` is a standard Windows shell CLSID.
        let shell_windows: IShellWindows =
            unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;
        // SAFETY: `shell_windows` is a valid `IShellWindows` interface.
        let count = unsafe { shell_windows.Count() }.ok()?;

        for index in 0..count {
            let idx_var = VARIANT::from(index);
            // SAFETY: `idx_var` is a valid `VT_I4` `VARIANT` index within `0..count`.
            let Ok(dispatch) = (unsafe { shell_windows.Item(&idx_var) }) else {
                continue;
            };
            let Ok(service_provider) = dispatch.cast::<IServiceProvider>() else {
                continue;
            };
            // SAFETY: `service_provider` is a valid `IServiceProvider` and `SID_STopLevelBrowser` is a valid GUID.
            let Ok(browser) =
                (unsafe { service_provider.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
            else {
                continue;
            };
            // SAFETY: `browser` is a valid `IShellBrowser`.
            let Ok(shell_view) = (unsafe { browser.QueryActiveShellView() }) else {
                continue;
            };
            let Ok(folder_view) = shell_view.cast::<IFolderView2>() else {
                continue;
            };
            let Some(view_path) = folder_view_path(&folder_view) else {
                continue;
            };
            if normalize_dir_key(&view_path, true) == target_key {
                return folder_view_primary_sort(&folder_view);
            }
        }

        None
    }
}

#[cfg(target_os = "linux")]
fn dolphin_global_directory_path() -> Option<PathBuf> {
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|val| !val.is_empty()) {
        return Some(
            PathBuf::from(data_home)
                .join("dolphin")
                .join("view_properties")
                .join("global")
                .join(".directory"),
        );
    }
    std::env::var_os("HOME")
        .filter(|val| !val.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("dolphin")
                .join("view_properties")
                .join("global")
                .join(".directory")
        })
}

#[cfg(target_os = "linux")]
fn query_dolphin_sort(dir: &Path) -> Option<FileManagerSort> {
    if let Ok(local_ini) = std::fs::read_to_string(dir.join(".directory"))
        && let Some(sort) = parse_dolphin_directory_ini(&local_ini)
    {
        return Some(sort);
    }
    if let Some(global_path) = dolphin_global_directory_path()
        && let Ok(global_ini) = std::fs::read_to_string(global_path)
    {
        return parse_dolphin_directory_ini(&global_ini);
    }
    None
}

#[must_use]
pub fn query_folder_sort(dir: &Path) -> Option<FileManagerSort> {
    #[cfg(windows)]
    {
        win_explorer::query_explorer_sort(dir)
    }
    #[cfg(target_os = "linux")]
    {
        query_dolphin_sort(dir)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = dir;
        None
    }
}

#[must_use]
pub fn query_folder_sort_async(dir: PathBuf) -> mpsc::Receiver<Option<FileManagerSort>> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("kadrj-fm-sort".to_string())
        .spawn(move || {
            let result = query_folder_sort(&dir);
            let _ = tx.send(result);
        });
    rx
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        FileManagerSort, FileManagerSortField, map_windows_sort_column, normalize_dir_key,
        parse_dolphin_directory_ini,
    };

    #[test]
    fn parse_dolphin_directory_ini_reads_role_and_order() {
        let ini = "\
[Dolphin]
SortOrder=1
SortRole=modificationtime
Timestamp=2026,12,20,9,10,0
";
        assert_eq!(
            parse_dolphin_directory_ini(ini),
            Some(FileManagerSort {
                field: FileManagerSortField::Modified,
                descending: true,
            })
        );

        let descending_name = "\u{feff}[Dolphin]\nSortOrder=1\n";
        assert_eq!(
            parse_dolphin_directory_ini(descending_name),
            Some(FileManagerSort {
                field: FileManagerSortField::Name,
                descending: true,
            })
        );

        assert_eq!(
            parse_dolphin_directory_ini("[Settings]\nSortOrder=1\n"),
            None
        );
    }

    #[test]
    fn map_windows_sort_column_recognizes_standard_explorer_columns() {
        let storage_bytes = [0xA5, 0xF1, 0x02, 0x60, 0x8C, 0x9E, 0xEB, 0xAC];
        assert_eq!(
            map_windows_sort_column(0xB725_F130, 0x47EF, 0x101A, storage_bytes, 10, 1),
            Some(FileManagerSort {
                field: FileManagerSortField::Name,
                descending: false,
            })
        );
        assert_eq!(
            map_windows_sort_column(0xB725_F130, 0x47EF, 0x101A, storage_bytes, 14, -1),
            Some(FileManagerSort {
                field: FileManagerSortField::Modified,
                descending: true,
            })
        );
        assert_eq!(
            map_windows_sort_column(0xB725_F130, 0x47EF, 0x101A, storage_bytes, 12, 1),
            Some(FileManagerSort {
                field: FileManagerSortField::Size,
                descending: false,
            })
        );
        assert_eq!(
            map_windows_sort_column(0xB725_F130, 0x47EF, 0x101A, storage_bytes, 4, -1),
            Some(FileManagerSort {
                field: FileManagerSortField::Extension,
                descending: true,
            })
        );
        assert_eq!(
            map_windows_sort_column(0x1111_2222, 0x3333, 0x4444, [0; 8], 99, 1),
            None
        );
    }

    #[test]
    fn normalize_dir_key_handles_extended_prefix_and_trailing_slashes() {
        assert_eq!(
            normalize_dir_key(Path::new(r"\\?\C:\Photos\Trip\"), true),
            r"c:\photos\trip"
        );
        assert_eq!(
            normalize_dir_key(Path::new("C:/Photos/Trip"), true),
            r"c:\photos\trip"
        );
        assert_eq!(normalize_dir_key(Path::new(r"C:\"), true), r"c:\");
    }
}
