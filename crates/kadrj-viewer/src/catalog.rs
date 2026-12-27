//! Folder catalog, allocation-free natural sorting, loop/page navigation, and PDF spread pairs.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use kadrj_platform::{FallbackSortField, FileManagerSort, FileManagerSortField};

use crate::formats::{
    DetectedFormat, MediaKind, classify_path, classify_path_with_magic, detect_file_format,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogSortField {
    #[default]
    NaturalName,
    Modified,
    Size,
    Extension,
    Created,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CatalogSort {
    pub field: CatalogSortField,
    pub descending: bool,
}

impl From<FileManagerSortField> for CatalogSortField {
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

impl From<FallbackSortField> for CatalogSortField {
    fn from(value: FallbackSortField) -> Self {
        match value {
            FallbackSortField::NaturalName => Self::NaturalName,
            FallbackSortField::Modified => Self::Modified,
            FallbackSortField::Size => Self::Size,
            FallbackSortField::Extension => Self::Extension,
            FallbackSortField::Created => Self::Created,
        }
    }
}

impl From<FileManagerSort> for CatalogSort {
    fn from(value: FileManagerSort) -> Self {
        Self {
            field: value.field.into(),
            descending: value.descending,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub extension: String,
    pub kind: MediaKind,
    pub size_bytes: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
}

impl FolderEntry {
    #[must_use]
    pub fn from_metadata(path: PathBuf, kind: MediaKind, metadata: &fs::Metadata) -> Self {
        let file_name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let extension = path.extension().map_or_else(String::new, |ext| {
            ext.to_string_lossy().to_ascii_lowercase()
        });
        Self {
            path,
            file_name,
            extension,
            kind,
            size_bytes: metadata.len(),
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPage {
    First,
    Last,
    Exact(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigationStep {
    pub file_index: usize,
    pub page: TargetPage,
    pub file_changed: bool,
}

fn take_ascii_digits(text: &str) -> (&str, &str) {
    let end = text
        .bytes()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

fn compare_digit_runs(left: &str, right: &str) -> Ordering {
    let left_trimmed = left.trim_start_matches('0');
    let right_trimmed = right.trim_start_matches('0');
    left_trimmed
        .len()
        .cmp(&right_trimmed.len())
        .then_with(|| left_trimmed.cmp(right_trimmed))
        .then_with(|| left.len().cmp(&right.len()))
}

fn compare_chars_case_insensitive(left: char, right: char) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        return left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase());
    }
    let mut left_lower = left.to_lowercase();
    let mut right_lower = right.to_lowercase();
    loop {
        match (left_lower.next(), right_lower.next()) {
            (Some(lc), Some(rc)) if lc == rc => {}
            (Some(lc), Some(rc)) => return lc.cmp(&rc),
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

#[must_use]
pub fn natural_cmp(left: &str, right: &str) -> Ordering {
    let mut rem_left = left;
    let mut rem_right = right;

    while !rem_left.is_empty() && !rem_right.is_empty() {
        let left_is_digit = rem_left.as_bytes()[0].is_ascii_digit();
        let right_is_digit = rem_right.as_bytes()[0].is_ascii_digit();

        if left_is_digit && right_is_digit {
            let (l_digits, l_rest) = take_ascii_digits(rem_left);
            let (r_digits, r_rest) = take_ascii_digits(rem_right);
            let ord = compare_digit_runs(l_digits, r_digits);
            if ord != Ordering::Equal {
                return ord;
            }
            rem_left = l_rest;
            rem_right = r_rest;
            continue;
        }

        let mut l_chars = rem_left.chars();
        let mut r_chars = rem_right.chars();
        let lc = l_chars.next().unwrap_or_default();
        let rc = r_chars.next().unwrap_or_default();
        let ord = compare_chars_case_insensitive(lc, rc);
        if ord != Ordering::Equal {
            return ord;
        }
        rem_left = l_chars.as_str();
        rem_right = r_chars.as_str();
    }

    rem_left
        .len()
        .cmp(&rem_right.len())
        .then_with(|| left.cmp(right))
}

fn compare_entries(left: &FolderEntry, right: &FolderEntry, sort: CatalogSort) -> Ordering {
    let primary = match sort.field {
        CatalogSortField::NaturalName => natural_cmp(&left.file_name, &right.file_name),
        CatalogSortField::Modified => left.modified.cmp(&right.modified),
        CatalogSortField::Size => left.size_bytes.cmp(&right.size_bytes),
        CatalogSortField::Extension => left
            .extension
            .cmp(&right.extension)
            .then_with(|| natural_cmp(&left.file_name, &right.file_name)),
        CatalogSortField::Created => left.created.cmp(&right.created),
    };

    let ordered = if sort.descending {
        primary.reverse()
    } else {
        primary
    };

    ordered
        .then_with(|| natural_cmp(&left.file_name, &right.file_name))
        .then_with(|| left.path.cmp(&right.path))
}

#[cfg(windows)]
fn paths_match(first: &Path, second: &Path) -> bool {
    first == second
        || kadrj_platform::normalize_dir_key(first, true)
            == kadrj_platform::normalize_dir_key(second, true)
}

#[cfg(not(windows))]
fn paths_match(first: &Path, second: &Path) -> bool {
    first == second
}

#[must_use]
pub fn spread_pairs(page_count: usize, cover_separate: bool) -> Vec<(usize, Option<usize>)> {
    if page_count == 0 {
        return Vec::new();
    }
    let mut pairs = Vec::with_capacity(page_count.div_ceil(2) + usize::from(cover_separate));
    let mut idx = 0usize;
    if cover_separate {
        pairs.push((0, None));
        idx = 1;
    }
    while idx < page_count {
        let second = (idx + 1 < page_count).then_some(idx + 1);
        pairs.push((idx, second));
        idx += 2;
    }
    pairs
}

#[derive(Debug, Clone, Default)]
pub struct FolderCatalog {
    dir: Option<PathBuf>,
    entries: Vec<FolderEntry>,
    current_index: Option<usize>,
    sort: CatalogSort,
}

impl FolderCatalog {
    #[must_use]
    pub fn from_entries(
        dir: Option<PathBuf>,
        mut entries: Vec<FolderEntry>,
        target_path: Option<&Path>,
        sort: CatalogSort,
    ) -> Self {
        entries.sort_by(|a, b| compare_entries(a, b, sort));
        let current_index = if entries.is_empty() {
            None
        } else if let Some(target) = target_path {
            entries
                .iter()
                .position(|entry| paths_match(&entry.path, target))
                .or(Some(0))
        } else {
            Some(0)
        };
        Self {
            dir,
            entries,
            current_index,
            sort,
        }
    }

    pub fn scan_dir(dir: &Path, target_file: Option<&Path>, sort: CatalogSort) -> io::Result<Self> {
        let mut entries = Vec::new();
        for dir_entry in fs::read_dir(dir)? {
            let Ok(dir_entry) = dir_entry else {
                continue;
            };
            let path = dir_entry.path();
            let is_target = target_file.is_some_and(|target| paths_match(&path, target));
            let fast_kind = if is_target {
                None
            } else {
                classify_path(&path)
            };
            if fast_kind.is_none() && !is_target && path.extension().is_some() {
                continue;
            }
            let Ok(metadata) = dir_entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let Some(kind) = fast_kind.or_else(|| {
                if is_target {
                    classify_path_with_magic(&path)
                } else {
                    detect_file_format(&path).map(DetectedFormat::kind)
                }
            }) else {
                continue;
            };
            entries.push(FolderEntry::from_metadata(path, kind, &metadata));
        }
        Ok(Self::from_entries(
            Some(dir.to_path_buf()),
            entries,
            target_file,
            sort,
        ))
    }

    #[must_use]
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    #[must_use]
    pub fn entries(&self) -> &[FolderEntry] {
        &self.entries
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
    pub const fn sort(&self) -> CatalogSort {
        self.sort
    }

    #[must_use]
    pub const fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    #[must_use]
    pub fn current(&self) -> Option<&FolderEntry> {
        let index = self.current_index?;
        self.entries.get(index)
    }

    pub fn apply_sort(&mut self, sort: CatalogSort) {
        self.sort = sort;
        let current_path = self.current().map(|entry| entry.path.clone());
        self.entries.sort_by(|a, b| compare_entries(a, b, sort));
        if let Some(path) = current_path {
            self.current_index = self
                .entries
                .iter()
                .position(|entry| paths_match(&entry.path, &path))
                .or_else(|| (!self.entries.is_empty()).then_some(0));
        }
    }

    pub fn select_index(&mut self, index: usize) -> Option<&FolderEntry> {
        if index >= self.entries.len() {
            return None;
        }
        self.current_index = Some(index);
        self.entries.get(index)
    }

    pub fn select_path(&mut self, path: &Path) -> Option<usize> {
        let pos = self
            .entries
            .iter()
            .position(|entry| paths_match(&entry.path, path))?;
        self.current_index = Some(pos);
        Some(pos)
    }

    pub fn step_file(&mut self, delta: isize, loop_folder: bool) -> Option<usize> {
        let len = self.entries.len();
        if len == 0 || delta == 0 {
            return None;
        }
        let current = self.current_index.unwrap_or(0);
        let len_isize = isize::try_from(len).ok()?;
        let cur_isize = isize::try_from(current).ok()?;
        let raw_next = cur_isize.checked_add(delta)?;

        let next = if loop_folder {
            usize::try_from(raw_next.rem_euclid(len_isize)).ok()?
        } else if raw_next < 0 || raw_next >= len_isize {
            return None;
        } else {
            usize::try_from(raw_next).ok()?
        };

        if next == current && !loop_folder {
            return None;
        }
        if next == current && len == 1 {
            return None;
        }
        self.current_index = Some(next);
        Some(next)
    }

    pub fn step_page_or_file(
        &mut self,
        delta: isize,
        current_page: usize,
        page_count: usize,
        loop_folder: bool,
    ) -> Option<NavigationStep> {
        if self.entries.is_empty() || delta == 0 {
            return None;
        }
        let file_index = self.current_index?;
        let total_pages = page_count.max(1);
        let clamped_page = current_page.min(total_pages - 1);

        if delta > 0 {
            let step = usize::try_from(delta).ok()?;
            if clamped_page.saturating_add(step) < total_pages {
                return Some(NavigationStep {
                    file_index,
                    page: TargetPage::Exact(clamped_page + step),
                    file_changed: false,
                });
            }
            let next_file = self.step_file(1, loop_folder)?;
            return Some(NavigationStep {
                file_index: next_file,
                page: TargetPage::First,
                file_changed: true,
            });
        }

        let back = delta.unsigned_abs();
        if clamped_page >= back {
            return Some(NavigationStep {
                file_index,
                page: TargetPage::Exact(clamped_page - back),
                file_changed: false,
            });
        }

        let prev_file = self.step_file(-1, loop_folder)?;
        Some(NavigationStep {
            file_index: prev_file,
            page: TargetPage::Last,
            file_changed: true,
        })
    }

    pub fn remove_current(&mut self) -> Option<FolderEntry> {
        let index = self.current_index?;
        if index >= self.entries.len() {
            self.current_index = None;
            return None;
        }
        let removed = self.entries.remove(index);
        if self.entries.is_empty() {
            self.current_index = None;
        } else {
            self.current_index = Some(index.min(self.entries.len() - 1));
        }
        Some(removed)
    }

    pub fn sync_entries(&mut self, mut fresh_entries: Vec<FolderEntry>) -> bool {
        fresh_entries.sort_by(|a, b| compare_entries(a, b, self.sort));
        let prev_path = self.current().map(|entry| entry.path.clone());
        let prev_index = self.current_index;
        let list_changed = self.entries != fresh_entries;
        self.entries = fresh_entries;

        self.current_index = if self.entries.is_empty() {
            None
        } else if let Some(path) = prev_path {
            self.entries
                .iter()
                .position(|entry| paths_match(&entry.path, &path))
                .or_else(|| prev_index.map(|idx| idx.min(self.entries.len().saturating_sub(1))))
                .or(Some(0))
        } else {
            Some(0)
        };

        list_changed || self.current_index != prev_index
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::time::{Duration, UNIX_EPOCH};

    use crate::formats::MediaKind;

    use super::{
        CatalogSort, CatalogSortField, FolderCatalog, FolderEntry, NavigationStep, TargetPage,
        natural_cmp, spread_pairs,
    };

    fn make_entry(name: &str, kind: MediaKind, size: u64, modified_secs: u64) -> FolderEntry {
        let path = PathBuf::from("photos").join(name);
        let ext = path
            .extension()
            .map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase());
        FolderEntry {
            path,
            file_name: name.to_string(),
            extension: ext,
            kind,
            size_bytes: size,
            modified: Some(UNIX_EPOCH + Duration::from_secs(modified_secs)),
            created: Some(UNIX_EPOCH + Duration::from_secs(modified_secs)),
        }
    }

    #[test]
    fn natural_cmp_orders_numbers_and_cyrillic_intuitively() {
        assert_eq!(natural_cmp("img2.jpg", "img10.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("img01.jpg", "img1.jpg"), Ordering::Greater);
        assert_eq!(natural_cmp("Фото 2.jpg", "Фото 10.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("Alpha.png", "beta.png"), Ordering::Less);
        assert_eq!(
            natural_cmp("scan_1_page_2.tif", "scan_1_page_10.tif"),
            Ordering::Less
        );
    }

    #[test]
    fn catalog_sorting_preserves_current_file_selection() {
        let entries = vec![
            make_entry("img10.jpg", MediaKind::Raster, 500, 100),
            make_entry("img2.jpg", MediaKind::Raster, 900, 300),
            make_entry("img1.jpg", MediaKind::Raster, 100, 200),
        ];

        let mut catalog = FolderCatalog::from_entries(
            Some(PathBuf::from("photos")),
            entries,
            Some(Path::new("photos/img2.jpg")),
            CatalogSort::default(),
        );
        assert_eq!(catalog.current().unwrap().file_name, "img2.jpg");
        assert_eq!(catalog.current_index(), Some(1));

        catalog.apply_sort(CatalogSort {
            field: CatalogSortField::Size,
            descending: true,
        });
        assert_eq!(catalog.current().unwrap().file_name, "img2.jpg");
        assert_eq!(catalog.current_index(), Some(0));
    }

    #[test]
    fn step_page_or_file_traverses_multipage_boundaries_and_loop_option() {
        let entries = vec![
            make_entry("a.jpg", MediaKind::Raster, 100, 10),
            make_entry("b.tif", MediaKind::MultiPageTiff, 500, 20),
            make_entry("c.pdf", MediaKind::Pdf, 900, 30),
        ];
        let mut catalog = FolderCatalog::from_entries(
            None,
            entries,
            Some(Path::new("photos/b.tif")),
            CatalogSort::default(),
        );

        assert_eq!(
            catalog.step_page_or_file(1, 0, 3, false),
            Some(NavigationStep {
                file_index: 1,
                page: TargetPage::Exact(1),
                file_changed: false,
            })
        );
        assert_eq!(
            catalog.step_page_or_file(1, 2, 3, false),
            Some(NavigationStep {
                file_index: 2,
                page: TargetPage::First,
                file_changed: true,
            })
        );
        assert_eq!(catalog.step_page_or_file(1, 0, 1, false), None);
        assert_eq!(
            catalog.step_page_or_file(1, 0, 1, true),
            Some(NavigationStep {
                file_index: 0,
                page: TargetPage::First,
                file_changed: true,
            })
        );
        assert_eq!(
            catalog.step_page_or_file(-1, 0, 1, true),
            Some(NavigationStep {
                file_index: 2,
                page: TargetPage::Last,
                file_changed: true,
            })
        );
    }

    #[test]
    fn remove_current_and_sync_keep_valid_cursor() {
        let entries = vec![
            make_entry("1.jpg", MediaKind::Raster, 100, 1),
            make_entry("2.jpg", MediaKind::Raster, 100, 2),
            make_entry("3.jpg", MediaKind::Raster, 100, 3),
        ];
        let mut catalog = FolderCatalog::from_entries(
            None,
            entries,
            Some(Path::new("photos/3.jpg")),
            CatalogSort::default(),
        );
        assert_eq!(catalog.remove_current().unwrap().file_name, "3.jpg");
        assert_eq!(catalog.current().unwrap().file_name, "2.jpg");

        let refreshed = vec![
            make_entry("1.jpg", MediaKind::Raster, 100, 1),
            make_entry("2.jpg", MediaKind::Raster, 100, 2),
            make_entry("4.jpg", MediaKind::Raster, 100, 4),
        ];
        assert!(catalog.sync_entries(refreshed));
        assert_eq!(catalog.current().unwrap().file_name, "2.jpg");
    }

    #[test]
    fn spread_pairs_supports_cover_separate_and_paired_modes() {
        assert_eq!(
            spread_pairs(5, true),
            vec![(0, None), (1, Some(2)), (3, Some(4))]
        );
        assert_eq!(
            spread_pairs(5, false),
            vec![(0, Some(1)), (2, Some(3)), (4, None)]
        );
        assert_eq!(spread_pairs(0, true), Vec::new());
    }

    static CATALOG_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn scan_dir_uses_magic_for_target_and_extensionless_files() {
        let seq = CATALOG_TEST_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("kadrj_catalog_magic_{}_{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("subfolder")).unwrap();

        let png_sig = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let normal_jpg = dir.join("a_normal.jpg");
        let ignored_bin = dir.join("b_ignored.bin");
        let target_dat = dir.join("c_target.dat");
        let no_ext_img = dir.join("d_scan");
        let no_ext_txt = dir.join("README");

        // Empty `.jpg` is accepted by extension without reading magic bytes.
        fs::write(&normal_jpg, b"").unwrap();
        fs::write(&ignored_bin, png_sig).unwrap();
        fs::write(&target_dat, b"%PDF-1.7\n").unwrap();
        fs::write(&no_ext_img, png_sig).unwrap();
        fs::write(&no_ext_txt, b"plain text file").unwrap();

        let catalog =
            FolderCatalog::scan_dir(&dir, Some(&target_dat), CatalogSort::default()).unwrap();
        let names: Vec<&str> = catalog
            .entries()
            .iter()
            .map(|entry| entry.file_name.as_str())
            .collect();

        assert_eq!(names, vec!["a_normal.jpg", "c_target.dat", "d_scan"]);
        assert_eq!(catalog.current().unwrap().file_name, "c_target.dat");
        assert_eq!(catalog.current().unwrap().kind, MediaKind::Pdf);
        assert_eq!(
            catalog
                .entries()
                .iter()
                .find(|entry| entry.file_name == "d_scan")
                .map(|entry| entry.kind),
            Some(MediaKind::Raster)
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
