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

/// An absolute working directory, standardized: POSIX, or on Windows a
/// drive's or a share's (`C:\Code\shop`). A leading `~` is expanded.
pub(crate) fn working_directory(raw: &str) -> Result<String, AppdError> {
    let trimmed = raw.trim();
    let invalid = || AppdError::InvalidWorkingDirectory(trimmed.to_string());
    if trimmed.is_empty() {
        return Err(invalid());
    }
    let expanded = expand_tilde(trimmed);
    if cfg!(windows) {
        standardize_windows(&expanded).ok_or_else(invalid)
    } else if expanded.starts_with('/') {
        Ok(standardize_posix(&expanded))
    } else {
        Err(invalid())
    }
}

pub(crate) fn command_line(raw: &str) -> Result<String, AppdError> {
    let command_line = raw.trim();
    if command_line.is_empty() {
        return Err(AppdError::EmptyCommandLine);
    }
    Ok(command_line.to_string())
}

/// A Compose-style command list (`["uvicorn", "app:app"]`) as the one
/// command line appd runs through the login shell.
pub(crate) fn command_line_from_parts(parts: &[String]) -> Result<String, AppdError> {
    if parts.is_empty() {
        return Err(AppdError::EmptyCommandLine);
    }
    let joined = parts.iter().map(|part| quote_argument(part)).collect::<Vec<_>>().join(" ");
    command_line(&joined)
}

#[cfg(not(windows))]
fn quote_argument(argument: &str) -> String {
    let is_safe =
        !argument.is_empty() && argument.chars().all(|c| c.is_ascii_alphanumeric() || "_./:=@%+,-".contains(c));
    if is_safe { argument.to_string() } else { format!("'{}'", argument.replace('\'', "'\\''")) }
}

#[cfg(windows)]
fn quote_argument(argument: &str) -> String {
    let is_safe =
        !argument.is_empty() && argument.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:=@+,".contains(c));
    if is_safe { argument.to_string() } else { format!("\"{}\"", argument.replace('"', "\\\"")) }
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
    #[cfg(unix)]
    fn working_directories_are_absolute_posix_paths() {
        assert_eq!(working_directory(" /srv/app/../web/ "), Ok("/srv/web".into()));
        let home = crate::paths::home_directory().to_string_lossy().into_owned();
        assert_eq!(working_directory("~/web/"), Ok(format!("{home}/web")));
        for invalid in ["", "web", "../shared", r"C:\web"] {
            assert!(working_directory(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn working_directories_are_absolute_windows_paths() {
        assert_eq!(working_directory(r" c:\Code\app\..\web\ "), Ok(r"C:\Code\web".into()));
        assert_eq!(working_directory(r"\\server\share\web"), Ok(r"\\server\share\web".into()));
        let home = crate::paths::home_directory().to_string_lossy().into_owned();
        assert_eq!(working_directory(r"~\web"), Ok(format!(r"{home}\web")));
        for invalid in ["", "web", "/srv/web", r"C:web"] {
            assert!(working_directory(invalid).is_err(), "{invalid}");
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

    #[test]
    fn a_command_list_becomes_one_shell_command_line() {
        let parts = ["uvicorn", "app:app", "--port", "8000"].map(String::from);
        assert_eq!(command_line_from_parts(&parts), Ok("uvicorn app:app --port 8000".into()));
        let spaced = ["sh", "-c", "echo hi"].map(String::from);
        #[cfg(not(windows))]
        assert_eq!(command_line_from_parts(&spaced), Ok("sh -c 'echo hi'".into()));
        #[cfg(windows)]
        assert_eq!(command_line_from_parts(&spaced), Ok("sh -c \"echo hi\"".into()));
        assert_eq!(command_line_from_parts(&[]), Err(AppdError::EmptyCommandLine));
    }
}
