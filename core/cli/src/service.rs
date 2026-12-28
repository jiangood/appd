//! `appd service install|uninstall|status`: the headless Linux host as a
//! systemd unit that runs `appd serve`, so it starts at boot and keeps the
//! shared core and LAN access running in the background.

#[cfg(any(target_os = "linux", test))]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::Command;

use crate::arguments::{ServeArgs, ServiceAction};
use crate::context::Context;

#[cfg(target_os = "linux")]
const UNIT_NAME: &str = "appd.service";

pub fn run(context: &Context, action: ServiceAction, user: bool, serve: Option<ServeArgs>) -> Result<(), String> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (context, action, user, serve);
        Err("appd service is only available on Linux with systemd.".into())
    }
    #[cfg(target_os = "linux")]
    {
        let unit_path = unit_path(user)?;
        match action {
            ServiceAction::Install => install(context, user, &unit_path, serve.expect("install parses serve options")),
            ServiceAction::Uninstall => uninstall(user, &unit_path),
            ServiceAction::Status => status(user, &unit_path),
        }
    }
}

#[cfg(target_os = "linux")]
pub fn unit_path(user: bool) -> Result<PathBuf, String> {
    if user {
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        let Some(config_home) = config_home else {
            return Err("Couldn't find your home folder for the user systemd unit.".into());
        };
        Ok(config_home.join("systemd/user").join(UNIT_NAME))
    } else {
        Ok(PathBuf::from("/etc/systemd/system").join(UNIT_NAME))
    }
}

#[cfg(any(target_os = "linux", test))]
pub fn unit_text(
    executable: &Path,
    storage_root: &Path,
    serve: &ServeArgs,
    password_file: &Path,
    user: bool,
) -> String {
    let wanted_by = if user { "default.target" } else { "multi-user.target" };
    format!(
        "[Unit]\n\
         Description=appd background App server\n\
         After=network.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         Environment=\"APPD_STORAGE_ROOT={}\"\n\
         ExecStart={} serve --bind {} --port {} --password-file {}\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         \n\
         [Install]\n\
         WantedBy={wanted_by}\n",
        escape_value(&storage_root.to_string_lossy()),
        quote_path(executable),
        serve.bind,
        serve.port,
        quote_path(password_file),
    )
}

#[cfg(any(target_os = "linux", test))]
fn quote_path(path: &Path) -> String {
    quote_value(&path.to_string_lossy())
}

#[cfg(any(target_os = "linux", test))]
fn quote_value(raw: &str) -> String {
    format!("\"{}\"", escape_value(raw))
}

#[cfg(any(target_os = "linux", test))]
fn escape_value(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%")
}

#[cfg(target_os = "linux")]
fn install(context: &Context, user: bool, unit_path: &Path, serve: ServeArgs) -> Result<(), String> {
    let password = std::fs::read_to_string(&serve.password_file)
        .map_err(|error| format!("Couldn't read the password file {}: {error}", serve.password_file))?;
    if password.trim_end_matches(['\r', '\n']).is_empty() {
        return Err(format!("The password file {} is empty.", serve.password_file));
    }
    let password_file =
        std::fs::canonicalize(&serve.password_file).unwrap_or_else(|_| PathBuf::from(&serve.password_file));
    let executable = std::env::current_exe().map_err(|error| format!("Couldn't find appd: {error}"))?;
    let text = unit_text(&executable, context.storage_root(), &serve, &password_file, user);
    if let Some(parent) = unit_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("Couldn't create {}: {error}", parent.display()))?;
    }
    std::fs::write(unit_path, text).map_err(|error| {
        let advice = if user { String::new() } else { " Run with sudo for a system service, or use --user.".into() };
        format!("Couldn't write {}: {error}.{advice}", unit_path.display())
    })?;
    run_systemctl(user, &["daemon-reload"])?;
    run_systemctl(user, &["enable", "--now", UNIT_NAME])?;
    context.terminal().print(&format!("Installed and started {UNIT_NAME} at {}.", unit_path.display()));
    if user && let Ok(user_name) = std::env::var("USER") {
        match Command::new("loginctl").args(["enable-linger", &user_name]).status() {
            Ok(status) if status.success() => {}
            _ => context
                .terminal()
                .print("Run `loginctl enable-linger` so the user service starts at boot without signing in."),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn uninstall(user: bool, unit_path: &Path) -> Result<(), String> {
    if !unit_path.exists() {
        return Err(format!("{UNIT_NAME} is not installed ({} does not exist).", unit_path.display()));
    }
    run_systemctl(user, &["disable", "--now", UNIT_NAME])?;
    std::fs::remove_file(unit_path).map_err(|error| format!("Couldn't remove {}: {error}", unit_path.display()))?;
    run_systemctl(user, &["daemon-reload"])?;
    println!("Removed {UNIT_NAME}.");
    Ok(())
}

#[cfg(target_os = "linux")]
fn status(user: bool, unit_path: &Path) -> Result<(), String> {
    if !unit_path.exists() {
        println!("{UNIT_NAME} is not installed ({} does not exist).", unit_path.display());
        return Ok(());
    }
    let active = systemctl_output(user, &["is-active", UNIT_NAME]);
    let enabled = systemctl_output(user, &["is-enabled", UNIT_NAME]);
    println!("Unit: {}", unit_path.display());
    println!("Active: {active}");
    println!("Enabled: {enabled}");
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_systemctl(user: bool, arguments: &[&str]) -> Result<(), String> {
    let mut command = Command::new("systemctl");
    if user {
        command.arg("--user");
    }
    let output = command.args(arguments).output().map_err(|error| format!("Couldn't run systemctl: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let reason = if !stderr.is_empty() { stderr } else { stdout };
    Err(format!("systemctl {} failed: {reason}", arguments.join(" ")))
}

#[cfg(target_os = "linux")]
fn systemctl_output(user: bool, arguments: &[&str]) -> String {
    let mut command = Command::new("systemctl");
    if user {
        command.arg("--user");
    }
    match command.args(arguments).output() {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout).trim().to_string(),
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if text.is_empty() { "inactive".into() } else { text }
        }
        Err(_) => "unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_unit_that_runs_serve_with_our_storage_and_password_file() {
        let serve = ServeArgs { port: 5000, bind: "127.0.0.1".into(), password_file: "/run/appd.pw".into() };
        let text = unit_text(
            Path::new("/usr/bin/appd"),
            Path::new("/home/me/.local/share/appd"),
            &serve,
            Path::new("/run/appd.pw"),
            false,
        );
        assert!(text.contains("Environment=\"APPD_STORAGE_ROOT=/home/me/.local/share/appd\""), "{text}");
        assert!(
            text.contains(
                "ExecStart=\"/usr/bin/appd\" serve --bind 127.0.0.1 --port 5000 --password-file \"/run/appd.pw\""
            ),
            "{text}"
        );
        assert!(text.contains("WantedBy=multi-user.target"), "{text}");
        let user = unit_text(
            Path::new("/usr/bin/appd"),
            Path::new("/home/me/.local/share/appd"),
            &serve,
            Path::new("/run/appd.pw"),
            true,
        );
        assert!(user.contains("WantedBy=default.target"), "{user}");
    }
}
