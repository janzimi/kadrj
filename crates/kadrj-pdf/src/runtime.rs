//! Dynamic PDFium loading (`pdfium.dll` / `libpdfium.so`), error types, and safe PDF file reading.

use std::any::Any;
use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use pdfium_render::prelude::{Pdfium, PdfiumError, PdfiumInternalError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    LibraryNotFound,
    Io(String),
    PasswordProtected,
    InvalidDocument(String),
    RenderFailed(String),
    PageOutOfBounds { index: usize, total: usize },
    Panicked(String),
}

impl fmt::Display for PdfError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibraryNotFound => {
                formatter.write_str("PDFium library not found (pdfium.dll / libpdfium.so)")
            }
            Self::Io(reason) => write!(formatter, "failed to read PDF file: {reason}"),
            Self::PasswordProtected => formatter.write_str("PDF document is password-protected"),
            Self::InvalidDocument(reason) => write!(formatter, "invalid PDF document: {reason}"),
            Self::RenderFailed(reason) => write!(formatter, "PDF page render failed: {reason}"),
            Self::PageOutOfBounds { index, total } => {
                write!(formatter, "PDF page index {index} out of bounds ({total})")
            }
            Self::Panicked(reason) => write!(formatter, "PDFium worker panicked: {reason}"),
        }
    }
}

impl Error for PdfError {}

#[must_use]
pub fn map_open_error(err: &PdfiumError) -> PdfError {
    if matches!(
        err,
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
    ) {
        PdfError::PasswordProtected
    } else {
        PdfError::InvalidDocument(err.to_string())
    }
}

#[must_use]
pub fn panic_payload_message(payload: &(dyn Any + Send)) -> String {
    if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_string()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "unexpected panic".to_string()
    }
}

#[must_use]
pub fn pdfium_search_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    for env_key in [
        "KADRJ_PDFIUM_PATH",
        "IMAGERESIZEJ_PDFIUM_PATH",
        "PDFIUM_PATH",
    ] {
        if let Some(env_path) = env::var_os(env_key) {
            let path = PathBuf::from(env_path);
            if path.is_file() {
                candidates.push(path);
            } else if path.is_dir() {
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(&path));
            }
        }
    }

    if let Ok(exe) = env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(exe_dir));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(parent));
            #[cfg(windows)]
            {
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(
                    &parent.join("pdfium").join("win-x64"),
                ));
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(
                    &parent.join("pdfium"),
                ));
            }
            if let Some(grandparent) = parent.parent() {
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(grandparent));
                #[cfg(windows)]
                candidates.push(Pdfium::pdfium_platform_library_name_at_path(
                    &grandparent.join("pdfium").join("win-x64"),
                ));
            }
        }

        #[cfg(target_os = "linux")]
        if let Some(prefix) = exe_dir.parent() {
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(
                &prefix.join("lib64").join("kadrj"),
            ));
            candidates.push(Pdfium::pdfium_platform_library_name_at_path(
                &prefix.join("lib").join("kadrj"),
            ));
        }
    }

    if let Ok(cwd) = env::current_dir() {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(&cwd));
    }

    #[cfg(target_os = "linux")]
    {
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(
            "/usr/lib64/kadrj",
        ));
        candidates.push(Pdfium::pdfium_platform_library_name_at_path(
            "/usr/lib/kadrj",
        ));
    }

    candidates
}

pub fn load_pdfium() -> Result<Pdfium, PdfError> {
    for candidate in pdfium_search_candidates() {
        if candidate.is_file()
            && let Ok(bindings) = Pdfium::bind_to_library(&candidate)
        {
            return Ok(Pdfium::new(bindings));
        }
    }

    if let Ok(bindings) = Pdfium::bind_to_system_library() {
        return Ok(Pdfium::new(bindings));
    }

    Err(PdfError::LibraryNotFound)
}

#[cfg(windows)]
fn resolve_fs_path(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::Component;

    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if abs
        .components()
        .any(|comp| matches!(comp, Component::ParentDir))
    {
        return path.to_path_buf();
    }
    let wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
    if wide.len() < 200 {
        return path.to_path_buf();
    }
    let bs = u16::from(b'\\');
    if wide.len() >= 4
        && wide[0] == bs
        && wide[1] == bs
        && (wide[2] == u16::from(b'?') || wide[2] == u16::from(b'.'))
        && wide[3] == bs
    {
        return abs;
    }
    if wide.len() >= 2 && wide[0] == bs && wide[1] == bs {
        let mut pref: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        pref.extend_from_slice(&wide[2..]);
        return PathBuf::from(OsString::from_wide(&pref));
    }
    if wide.len() >= 2 && wide[1] == u16::from(b':') {
        let mut pref: Vec<u16> = r"\\?\".encode_utf16().collect();
        pref.extend_from_slice(&wide);
        return PathBuf::from(OsString::from_wide(&pref));
    }
    abs
}

#[cfg(not(windows))]
fn resolve_fs_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub fn read_pdf_bytes(path: &Path) -> Result<Vec<u8>, PdfError> {
    fs::read(resolve_fs_path(path)).map_err(|err| PdfError::Io(err.to_string()))
}

#[must_use]
pub fn parse_pdf_header_version(bytes: &[u8]) -> Option<String> {
    let head_len = bytes.len().min(1024);
    let head = &bytes[..head_len];
    let pos = head.windows(5).position(|win| win == b"%PDF-")?;
    let rest = &head[pos + 5..];
    let end = rest
        .iter()
        .position(|byte| !(byte.is_ascii_digit() || *byte == b'.'))
        .unwrap_or(rest.len());
    let version = std::str::from_utf8(&rest[..end]).ok()?.trim();
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

#[cfg(test)]
mod tests {
    use pdfium_render::prelude::{PdfiumError, PdfiumInternalError};

    use super::{PdfError, map_open_error, parse_pdf_header_version};

    #[test]
    fn parse_pdf_header_version_extracts_standard_versions() {
        assert_eq!(
            parse_pdf_header_version(b"%PDF-1.7\n%\xE2\xE3"),
            Some("1.7".to_string())
        );
        assert_eq!(
            parse_pdf_header_version(b"junk%PDF-2.0\r\n"),
            Some("2.0".to_string())
        );
        assert_eq!(parse_pdf_header_version(b"not a pdf"), None);
    }

    #[test]
    fn map_open_error_recognizes_password_protection() {
        let err = PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError);
        assert_eq!(map_open_error(&err), PdfError::PasswordProtected);
    }
}
