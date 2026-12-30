//! Direct upgrade: downloads the Windows installer from an appd release,
//! checks its checksum when GitHub gives one, and starts a detached helper.
//! The helper waits until appd and its shared core have exited, runs the
//! installer silently, then opens the updated appd.

use engine::AppdError;

use crate::bridge::{CommandError, CommandResult};

fn failed(reason: &str) -> CommandError {
    AppdError::UpdateFailed(reason.into()).into()
}

#[tauri::command]
#[specta::specta]
pub async fn install_update(app: tauri::AppHandle, url: String, sha256: Option<String>) -> CommandResult {
    #[cfg(windows)]
    {
        installer::install(&url, sha256.as_deref()).await?;
        crate::lifecycle::exit(&app, engine::Origin::MainWindow);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (&app, &url, &sha256);
        Err(failed("direct upgrade is only available on Windows."))
    }
}

#[cfg(windows)]
mod installer {
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::time::Duration;

    use super::failed;
    use crate::bridge::CommandResult;

    const RELEASE_DOWNLOAD: &str = "https://github.com/jiangood/appd/releases/download/";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    pub(super) async fn install(url: &str, sha256: Option<&str>) -> CommandResult {
        let file_name = validate_url(url)?;
        let sha256 = validate_sha256(sha256)?;
        let update_dir = std::env::temp_dir().join("appd-update");
        if update_dir.exists() {
            std::fs::remove_dir_all(&update_dir).map_err(|_| failed("the temporary folder couldn’t be cleared."))?;
        }
        let extract_dir = update_dir.join("extracted");
        std::fs::create_dir_all(&extract_dir).map_err(|_| failed("the temporary folder couldn’t be created."))?;

        let download = update_dir.join(file_name);
        let download_script = std::env::temp_dir().join("appd-update-download.ps1");
        std::fs::write(&download_script, DOWNLOAD_SCRIPT).map_err(|_| failed("the download couldn’t be started."))?;
        let output = tokio::process::Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&download_script)
            .arg("-Url")
            .arg(url)
            .arg("-Destination")
            .arg(&download)
            .arg("-Sha256")
            .arg(sha256.as_deref().unwrap_or(""))
            .arg("-ExtractTo")
            .arg(&extract_dir)
            .output()
            .await
            .map_err(|_| failed("PowerShell couldn’t be started to download the update."))?;
        let _ = std::fs::remove_file(&download_script);
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&update_dir);
            if output.status.code() == Some(2) {
                return Err(failed("the download didn’t match its checksum."));
            }
            return Err(failed("the download failed. Check your connection and try again."));
        }

        let installer = find_installer(&download, &extract_dir)?;
        let relaunch = std::env::current_exe().map_err(|_| failed("appd’s own location couldn’t be found."))?;
        let install_script = std::env::temp_dir().join("appd-update-install.ps1");
        std::fs::write(&install_script, INSTALL_SCRIPT).map_err(|_| failed("the installer couldn’t be prepared."))?;
        let mut helper = std::process::Command::new("powershell.exe");
        helper
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&install_script)
            .arg("-Installer")
            .arg(&installer)
            .arg("-Relaunch")
            .arg(&relaunch)
            .arg("-UpdateDir")
            .arg(&update_dir)
            .arg("-WaitPid")
            .arg(std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        helper.spawn().map_err(|_| failed("the installer couldn’t be started."))?;
        // Give the helper a moment to load the script before the app exits.
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(())
    }

    fn validate_url(url: &str) -> Result<&str, crate::bridge::CommandError> {
        let Some(rest) = url.strip_prefix(RELEASE_DOWNLOAD) else {
            return Err(failed("the download link is not an appd release."));
        };
        let Some((tag, file)) = rest.split_once('/') else {
            return Err(failed("the download link is not an appd release."));
        };
        let safe = |text: &str| {
            !text.is_empty()
                && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        };
        let lower = file.to_ascii_lowercase();
        if !safe(tag) || !safe(file) || !(lower.ends_with("-setup.zip") || lower.ends_with("-setup.exe")) {
            return Err(failed("the download link is not an appd installer."));
        }
        Ok(file)
    }

    fn validate_sha256(sha256: Option<&str>) -> Result<Option<String>, crate::bridge::CommandError> {
        match sha256.map(str::trim).filter(|value| !value.is_empty()) {
            None => Ok(None),
            Some(value) if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
                Ok(Some(value.to_ascii_lowercase()))
            }
            Some(_) => Err(failed("the update checksum is not valid.")),
        }
    }

    fn find_installer(download: &Path, extract_dir: &Path) -> Result<PathBuf, crate::bridge::CommandError> {
        if download.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe")) {
            return Ok(download.to_path_buf());
        }
        let entries = std::fs::read_dir(extract_dir).map_err(|_| failed("the downloaded update couldn’t be read."))?;
        let installers: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file() && path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            })
            .collect();
        match installers.as_slice() {
            [installer] => Ok(installer.clone()),
            _ => Err(failed("the download didn’t contain an appd installer.")),
        }
    }

    const DOWNLOAD_SCRIPT: &str = r#"param(
  [Parameter(Mandatory=$true)][string]$Url,
  [Parameter(Mandatory=$true)][string]$Destination,
  [string]$Sha256 = '',
  [Parameter(Mandatory=$true)][string]$ExtractTo
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}
try {
  Invoke-WebRequest -Uri $Url -OutFile $Destination -UseBasicParsing
  Unblock-File -LiteralPath $Destination -ErrorAction SilentlyContinue
  if ($Sha256 -ne '') {
    $actual = (Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $Sha256.ToLowerInvariant()) { exit 2 }
  }
  if ($Destination.ToLowerInvariant().EndsWith('.zip')) {
    Expand-Archive -LiteralPath $Destination -DestinationPath $ExtractTo -Force
    Get-ChildItem -LiteralPath $ExtractTo -File -Recurse | Unblock-File -ErrorAction SilentlyContinue
  }
} catch {
  [Console]::Error.WriteLine($_.Exception.Message)
  exit 1
}
"#;

    const INSTALL_SCRIPT: &str = r#"param(
  [Parameter(Mandatory=$true)][string]$Installer,
  [Parameter(Mandatory=$true)][string]$Relaunch,
  [Parameter(Mandatory=$true)][string]$UpdateDir,
  [Parameter(Mandatory=$true)][int]$WaitPid
)
$ErrorActionPreference = 'SilentlyContinue'
while (Get-Process -Id $WaitPid -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 300 }
$name = [IO.Path]::GetFileNameWithoutExtension($Relaunch)
while (Get-Process -Name $name -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 500 }
Start-Process -FilePath $Installer -ArgumentList '/S' -Wait
if (-not (Test-Path -LiteralPath $Relaunch)) {
  $Relaunch = Join-Path $env:LOCALAPPDATA 'appd\appd-app.exe'
}
if (Test-Path -LiteralPath $Relaunch) { Start-Process -FilePath $Relaunch }
Start-Sleep -Seconds 2
Remove-Item -LiteralPath $UpdateDir -Recurse -Force
Remove-Item -LiteralPath $PSCommandPath -Force
"#;

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn accepts_only_appd_release_installers() {
            assert_eq!(
                validate_url("https://github.com/jiangood/appd/releases/download/v0.15.0/appd_0.15.0_x64-setup.zip")
                    .unwrap(),
                "appd_0.15.0_x64-setup.zip"
            );
            assert_eq!(
                validate_url("https://github.com/jiangood/appd/releases/download/v0.15.0/appd_0.15.0_x64-setup.exe")
                    .unwrap(),
                "appd_0.15.0_x64-setup.exe"
            );
            for bad in [
                "http://github.com/jiangood/appd/releases/download/v0.15.0/appd_0.15.0_x64-setup.zip",
                "https://example.com/jiangood/appd/releases/download/v0.15.0/appd_0.15.0_x64-setup.zip",
                "https://github.com/jiangood/appd/releases/download/v0.15.0/setup.exe",
                "https://github.com/jiangood/appd/releases/download/v0.15.0/a/b-setup.zip",
                "https://github.com/jiangood/appd/releases/download/v0.15.0/appd-setup.zip?x=1",
            ] {
                assert!(validate_url(bad).is_err(), "{bad}");
            }
        }

        #[test]
        fn checks_the_sha256_shape() {
            let hash = "A".repeat(64);
            assert_eq!(validate_sha256(Some(&hash)).unwrap().unwrap(), "a".repeat(64));
            assert!(validate_sha256(None).unwrap().is_none());
            assert!(validate_sha256(Some("")).unwrap().is_none());
            assert!(validate_sha256(Some("not-a-hash")).is_err());
        }
    }
}
