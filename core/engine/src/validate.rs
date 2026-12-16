//! Field validation and normalization shared by Project and Service edits
//! and Project files.

use crate::paths::{expand_tilde, standardize_posix, standardize_windows};
use crate::{AppdError, ExecutionTarget};

pub(crate) fn name(raw: &str) -> Result<String, AppdError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(AppdError::InvalidName);
    }
    Ok(name.to_string())
}

/// An absolute path on the target, standardized: POSIX, or on Windows
/// itself a drive's or a share's (`C:\Code\shop`). A leading `~` is
/// expanded on this machine only: a distro's home folder isn't known here.
pub(crate) fn project_path(raw: &str, target: &ExecutionTarget) -> Result<String, AppdError> {
    let invalid = || AppdError::InvalidProjectPath(raw.to_string());
    match target {
        ExecutionTarget::ThisMachine if cfg!(windows) => {
            standardize_windows(&expand_tilde(raw.trim())).ok_or_else(invalid)
        }
        ExecutionTarget::ThisMachine => posix_path(&expand_tilde(raw.trim())).ok_or_else(invalid),
        ExecutionTarget::Wsl { .. } => posix_path(raw.trim()).ok_or_else(invalid),
    }
}

/// A Project path on this machine, as `project_path` makes it, that is an
/// existing folder. Only a Project added without a folder picker is checked:
/// an imported one may come from another machine.
pub fn existing_project_folder(raw: &str) -> Result<String, AppdError> {
    let path = project_path(raw, &ExecutionTarget::ThisMachine)?;
    if !std::path::Path::new(&path).is_dir() {
        return Err(AppdError::ProjectFolderMissing(path));
    }
    Ok(path)
}

fn posix_path(path: &str) -> Option<String> {
    path.starts_with('/').then(|| standardize_posix(path))
}

/// The target with its distro name trimmed. WSL distro names are letters,
/// digits, `.`, `-` and `_`.
pub(crate) fn execution_target(target: ExecutionTarget) -> Result<ExecutionTarget, AppdError> {
    match target {
        ExecutionTarget::ThisMachine => Ok(ExecutionTarget::ThisMachine),
        ExecutionTarget::Wsl { distro } => {
            let name = distro.trim();
            let is_valid = !name.is_empty()
                && name.chars().all(|character| character.is_ascii_alphanumeric() || ".-_".contains(character));
            if !is_valid {
                return Err(AppdError::InvalidDistroName(distro));
            }
            Ok(ExecutionTarget::Wsl { distro: name.to_string() })
        }
    }
}

/// A path relative to the Project, e.g. `web` or `../shared`; empty means `.`.
/// Kept with `/`, which Windows takes too; there `web\api` is `web/api`.
pub(crate) fn working_directory(raw: &str) -> Result<String, AppdError> {
    working_directory_on(raw, cfg!(windows))
}

fn working_directory_on(raw: &str, windows: bool) -> Result<String, AppdError> {
    let trimmed = if windows { raw.trim().replace('\\', "/") } else { raw.trim().to_string() };
    // On Windows, `C:` starts a path on a drive: `C:web` too.
    let is_on_a_drive = windows && trimmed.get(1..2) == Some(":");
    if trimmed.starts_with('/') || trimmed.starts_with('~') || is_on_a_drive {
        return Err(AppdError::InvalidWorkingDirectory(raw.to_string()));
    }
    let components: Vec<&str> = trimmed.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    Ok(if components.is_empty() { ".".into() } else { components.join("/") })
}

pub(crate) fn command_line(raw: &str) -> Result<String, AppdError> {
    let command_line = raw.trim();
    if command_line.is_empty() {
        return Err(AppdError::EmptyCommandLine);
    }
    Ok(command_line.to_string())
}

/// Trimmed text; blank means none.
pub(crate) fn optional_text(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
}

pub(crate) fn port(port: Option<i64>) -> Result<Option<u16>, AppdError> {
    match port {
        None => Ok(None),
        Some(port) if (1..=65_535).contains(&port) => Ok(Some(port as u16)),
        Some(port) => Err(AppdError::InvalidPort(port)),
    }
}

/// A local time of day as `HH:MM` (24-hour); blank means none.
pub(crate) fn restart_time(raw: Option<&str>) -> Result<Option<String>, AppdError> {
    let Some(time) = raw.map(str::trim).filter(|time| !time.is_empty()) else { return Ok(None) };
    let bytes = time.as_bytes();
    let is_digits =
        |range: std::ops::Range<usize>| bytes.get(range).is_some_and(|part| part.iter().all(u8::is_ascii_digit));
    let valid_shape = bytes.len() == 5 && bytes[2] == b':' && is_digits(0..2) && is_digits(3..5);
    let parsed = valid_shape.then(|| {
        let hour = time[..2].parse::<u32>().ok()?;
        let minute = time[3..].parse::<u32>().ok()?;
        (hour < 24 && minute < 60).then(|| format!("{hour:02}:{minute:02}"))
    });
    parsed.flatten().map(Some).ok_or_else(|| AppdError::InvalidRestartTime(time.to_string()))
}

/// An absolute http(s) URL with a host; blank means none.
pub(crate) fn url(raw: Option<&str>) -> Result<Option<String>, AppdError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None) };
    let invalid = || AppdError::InvalidUrl(trimmed.to_string());
    // Only `scheme://host…` counts: the parser alone would accept `http:host`.
    let (scheme, rest) = trimmed.split_once("://").ok_or_else(invalid)?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") || rest.is_empty() {
        return Err(invalid());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| invalid())?;
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(invalid());
    }
    Ok(Some(trimmed.to_string()))
}

/// Variable names must be portable shell names: `[A-Za-z_][A-Za-z0-9_]*`.
pub(crate) fn is_valid_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_distros_project_paths_are_absolute_posix_paths_without_a_tilde() {
        let wsl = ExecutionTarget::Wsl { distro: "Ubuntu".into() };
        assert_eq!(project_path(" /home/me/app/../shop/ ", &wsl), Ok("/home/me/shop".into()));
        assert_eq!(project_path("~/shop", &wsl), Err(AppdError::InvalidProjectPath("~/shop".into())));
    }

    #[test]
    #[cfg(unix)]
    fn this_machines_project_paths_are_absolute_and_expand_a_tilde() {
        assert!(project_path("~/shop", &ExecutionTarget::ThisMachine).unwrap().ends_with("/shop"));
        assert!(project_path("shop", &ExecutionTarget::ThisMachine).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn this_machines_project_paths_are_on_a_drive_or_a_share_and_expand_a_tilde() {
        let this_machine = ExecutionTarget::ThisMachine;
        assert_eq!(project_path(r" c:\Code\app\..\shop\ ", &this_machine), Ok(r"C:\Code\shop".into()));
        assert_eq!(project_path(r"\\server\share\shop", &this_machine), Ok(r"\\server\share\shop".into()));
        let home = crate::paths::home_directory().to_string_lossy().into_owned();
        assert_eq!(project_path(r"~\shop", &this_machine), Ok(format!(r"{home}\shop")));
        assert_eq!(project_path("~/shop", &this_machine), Ok(format!(r"{home}\shop")));
        for invalid in ["shop", "/home/me/shop", r"C:shop"] {
            assert_eq!(project_path(invalid, &this_machine), Err(AppdError::InvalidProjectPath(invalid.into())));
        }
    }

    #[test]
    fn an_existing_project_folder_is_an_absolute_path_to_a_folder() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_str().unwrap();
        assert_eq!(existing_project_folder(path), project_path(path, &ExecutionTarget::ThisMachine));
        let missing = folder.path().join("missing");
        assert!(matches!(existing_project_folder(missing.to_str().unwrap()), Err(AppdError::ProjectFolderMissing(_))));
        let file = folder.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(existing_project_folder(file.to_str().unwrap()), Err(AppdError::ProjectFolderMissing(_))));
        assert!(matches!(existing_project_folder("relative"), Err(AppdError::InvalidProjectPath(_))));
    }

    #[test]
    fn working_directories_are_relative() {
        for windows in [false, true] {
            assert_eq!(working_directory_on(" ./apps//web/ ", windows), Ok("apps/web".into()));
            assert_eq!(working_directory_on("", windows), Ok(".".into()));
            assert_eq!(working_directory_on("../shared", windows), Ok("../shared".into()));
            for invalid in ["/srv/web", "~/web"] {
                assert!(working_directory_on(invalid, windows).is_err(), "{invalid}");
            }
        }
        assert_eq!(working_directory_on(r"apps\web", true), Ok("apps/web".into()));
        assert_eq!(working_directory_on(r"apps\web", false), Ok(r"apps\web".into()));
        for invalid in [r"\web", r"C:\web", "C:web"] {
            assert!(working_directory_on(invalid, true).is_err(), "{invalid}");
        }
    }

    #[test]
    fn distro_names_are_trimmed_and_checked() {
        let wsl = |distro: &str| ExecutionTarget::Wsl { distro: distro.into() };
        assert_eq!(execution_target(wsl(" Ubuntu-24.04 ")), Ok(wsl("Ubuntu-24.04")));
        assert_eq!(execution_target(wsl("")), Err(AppdError::InvalidDistroName("".into())));
        assert_eq!(execution_target(wsl("my distro")), Err(AppdError::InvalidDistroName("my distro".into())));
    }

    #[test]
    fn urls_need_http_and_a_host() {
        assert_eq!(url(Some(" http://localhost:3000/admin ")), Ok(Some("http://localhost:3000/admin".into())));
        assert_eq!(url(Some("HTTPS://example.com")), Ok(Some("HTTPS://example.com".into())));
        assert_eq!(url(Some("  ")), Ok(None));
        assert_eq!(url(None), Ok(None));
        for bad in ["localhost:3000", "ftp://example.com", "http://", "http:example.com", "mailto:a@b.c"] {
            assert_eq!(url(Some(bad)), Err(AppdError::InvalidUrl(bad.into())), "{bad}");
        }
    }

    #[test]
    fn ports_are_1_to_65535() {
        assert_eq!(port(Some(1)), Ok(Some(1)));
        assert_eq!(port(Some(65_535)), Ok(Some(65_535)));
        assert_eq!(port(Some(0)), Err(AppdError::InvalidPort(0)));
        assert_eq!(port(Some(65_536)), Err(AppdError::InvalidPort(65_536)));
    }

    #[test]
    fn restart_times_are_daily_24_hour_times() {
        assert_eq!(restart_time(None), Ok(None));
        assert_eq!(restart_time(Some("  ")), Ok(None));
        assert_eq!(restart_time(Some(" 03:05 ")), Ok(Some("03:05".into())));
        assert_eq!(restart_time(Some("23:59")), Ok(Some("23:59".into())));
        assert_eq!(restart_time(Some("00:00")), Ok(Some("00:00".into())));
        for bad in ["3:05", "24:00", "12:60", "12:5", "12-30", "noon", "12:30:00", "１２:３０"] {
            assert_eq!(restart_time(Some(bad)), Err(AppdError::InvalidRestartTime(bad.into())), "{bad}");
        }
    }

    #[test]
    fn variable_names_are_portable_shell_names() {
        for good in ["A", "_OK_1", "api_key", "PORT"] {
            assert!(is_valid_variable_name(good), "{good}");
        }
        for bad in ["", "1PORT", "MY-VAR", "MY VAR", "ÉTÉ"] {
            assert!(!is_valid_variable_name(bad), "{bad}");
        }
    }
}
