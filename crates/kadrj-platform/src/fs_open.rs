//! Safe whitelist-checked URL opening and local file/folder launching (`ShellExecuteW` / `xdg-open`).

use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

pub const DEFAULT_ALLOWED_URL_HOSTS: &[&str] = &["github.com", "gitverse.ru"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    InvalidUrl(&'static str),
    DisallowedHost(String),
    InvalidPath(&'static str),
    PathNotFound(PathBuf),
    LaunchFailed(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(reason) => write!(formatter, "invalid URL: {reason}"),
            Self::DisallowedHost(host) => write!(formatter, "URL host is not whitelisted: {host}"),
            Self::InvalidPath(reason) => write!(formatter, "invalid local path: {reason}"),
            Self::PathNotFound(path) => {
                write!(formatter, "path does not exist: {}", path.display())
            }
            Self::LaunchFailed(reason) => {
                write!(formatter, "failed to launch OS handler: {reason}")
            }
        }
    }
}

impl Error for OpenError {}

fn extract_https_host(url: &str) -> Result<String, OpenError> {
    if url.is_empty() || url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(OpenError::InvalidUrl(
            "URL contains whitespace or control characters",
        ));
    }

    let Some(rest) = url.strip_prefix("https://") else {
        return Err(OpenError::InvalidUrl("only https:// URLs are allowed"));
    };

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(OpenError::InvalidUrl("malformed URL authority"));
    }

    let host = if let Some((host_part, port_part)) = authority.split_once(':') {
        if port_part.is_empty() || !port_part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(OpenError::InvalidUrl("malformed URL port"));
        }
        host_part
    } else {
        authority
    };

    if host.is_empty()
        || host
            .split('.')
            .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
    {
        return Err(OpenError::InvalidUrl("malformed URL host"));
    }

    Ok(host.to_ascii_lowercase())
}

fn host_matches_whitelist(host: &str, allowed_hosts: &[&str]) -> bool {
    allowed_hosts.iter().any(|allowed| {
        let candidate = allowed.trim().to_ascii_lowercase();
        if candidate.is_empty() {
            return false;
        }
        host == candidate
            || host
                .strip_suffix(&candidate)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

pub fn validate_url(url: &str, allowed_hosts: &[&str]) -> Result<(), OpenError> {
    let host = extract_https_host(url)?;
    if host_matches_whitelist(&host, allowed_hosts) {
        Ok(())
    } else {
        Err(OpenError::DisallowedHost(host))
    }
}

pub fn validate_allowed_url(url: &str) -> Result<(), OpenError> {
    validate_url(url, DEFAULT_ALLOWED_URL_HOSTS)
}

pub fn validate_local_path(path: &Path) -> Result<PathBuf, OpenError> {
    if path.as_os_str().is_empty() {
        return Err(OpenError::InvalidPath("empty path"));
    }
    if path.to_string_lossy().chars().any(char::is_control) {
        return Err(OpenError::InvalidPath("path contains control characters"));
    }

    // Resolving to an absolute path ensures xdg-open never misinterprets leading '-' or URI schemes.
    let resolved = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if !resolved.exists() {
        return Err(OpenError::PathNotFound(resolved));
    }

    Ok(resolved)
}

#[cfg(windows)]
fn shell_open_target(target: &OsStr) -> Result<(), OpenError> {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};

    let wide: Vec<u16> = target.encode_wide().chain(std::iter::once(0)).collect();

    // SAFETY: `wide` is NUL-terminated UTF-16 and lives for the duration of the synchronous call.
    let instance = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    if instance.0.addr() > 32 {
        Ok(())
    } else {
        Err(OpenError::LaunchFailed(format!(
            "ShellExecuteW failed with code {}",
            instance.0.addr()
        )))
    }
}

#[cfg(not(windows))]
fn shell_open_target(target: &OsStr) -> Result<(), OpenError> {
    use std::process::{Command, Stdio};

    let mut child = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| OpenError::LaunchFailed(err.to_string()))?;

    let _ = std::thread::Builder::new()
        .name("kadrj-xdg-open-reaper".to_string())
        .spawn(move || {
            let _ = child.wait();
        });

    Ok(())
}

pub fn open_url_with_whitelist(url: &str, allowed_hosts: &[&str]) -> Result<(), OpenError> {
    validate_url(url, allowed_hosts)?;
    shell_open_target(OsStr::new(url))
}

pub fn open_allowed_url(url: &str) -> Result<(), OpenError> {
    open_url_with_whitelist(url, DEFAULT_ALLOWED_URL_HOSTS)
}

pub fn open_local_path(path: &Path) -> Result<(), OpenError> {
    let resolved = validate_local_path(path)?;
    shell_open_target(resolved.as_os_str())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{OpenError, validate_allowed_url, validate_local_path, validate_url};

    static OPEN_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = OPEN_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_open_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn validate_allowed_url_accepts_whitelisted_hosts_and_subdomains() {
        assert_eq!(
            validate_allowed_url("https://github.com/janzimi/kadrj/releases/latest"),
            Ok(())
        );
        assert_eq!(
            validate_allowed_url("https://api.github.com/repos/janzimi/kadrj"),
            Ok(())
        );
        assert_eq!(
            validate_allowed_url("https://gitverse.ru/1oblivka/kadrj"),
            Ok(())
        );
    }

    #[test]
    fn validate_allowed_url_rejects_schemes_spoofing_and_unknown_hosts() {
        assert!(matches!(
            validate_allowed_url("http://github.com/janzimi/kadrj"),
            Err(OpenError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_allowed_url("file:///etc/passwd"),
            Err(OpenError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_allowed_url("javascript:alert(1)"),
            Err(OpenError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_allowed_url("https://github.com@evil.example/payload"),
            Err(OpenError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_allowed_url("https://a..github.com/janzimi/kadrj"),
            Err(OpenError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_allowed_url("https://-bad.github.com/janzimi/kadrj"),
            Err(OpenError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_allowed_url("https://evilgithub.com/janzimi/kadrj"),
            Err(OpenError::DisallowedHost(_))
        ));
        assert!(matches!(
            validate_url("https://example.org", &["github.com"]),
            Err(OpenError::DisallowedHost(_))
        ));
    }

    #[test]
    fn validate_local_path_checks_existence_and_rejects_control_chars() {
        let dir = TempDir::new("local");
        let file = dir.path.join("log.txt");
        fs::write(&file, "ok").unwrap();

        let validated = validate_local_path(&file).unwrap();
        assert!(validated.is_absolute());
        assert!(validated.is_file());

        let missing = dir.path.join("missing.txt");
        assert!(matches!(
            validate_local_path(&missing),
            Err(OpenError::PathNotFound(_))
        ));
        assert!(matches!(
            validate_local_path(Path::new("")),
            Err(OpenError::InvalidPath(_))
        ));
        assert!(matches!(
            validate_local_path(Path::new("bad\nname.txt")),
            Err(OpenError::InvalidPath(_))
        ));
    }
}
