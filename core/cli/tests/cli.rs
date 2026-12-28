//! The `appd` command, run as a real process against a temporary home
//! folder, so it finds its storage the way it does on a user's machine.
//! Its Apps are shell command lines, stopped with Unix signals.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine::lan::RemoteConn;
use engine::{AppLibrary, Id};
use serde_json::{Value, json};
use tempfile::TempDir;

/// How long a test waits for something before failing instead of hanging.
const PATIENCE: Duration = Duration::from_secs(20);

/// A home folder for the command, removed when dropped.
struct Home {
    directory: TempDir,
}

impl Home {
    fn new() -> Home {
        Home { directory: tempfile::tempdir().unwrap() }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    /// Where the command looks for its data under this home folder.
    fn storage_root(&self) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.path().join("Library/Application Support/appd")
        } else {
            self.path().join("data/appd")
        }
    }

    fn library(&self) -> AppLibrary {
        AppLibrary::open(&self.storage_root()).unwrap()
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_appd"));
        command
            .args(arguments)
            .current_dir(self.path())
            .env("HOME", self.path())
            .env("XDG_DATA_HOME", self.path().join("data"))
            .env("XDG_CONFIG_HOME", self.path().join("config"))
            .env("SHELL", "/bin/sh")
            .env_remove("APPD_STORAGE_ROOT")
            .env_remove("NO_COLOR");
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    /// Runs `appd serve` in the background, keeping the shared core alive for
    /// the lifecycle commands.
    fn serve(&self) -> Serve {
        let password_file = self.path().join("lan-password");
        std::fs::write(&password_file, "secret\n").unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let port_text = port.to_string();
        let password = password_file.to_string_lossy().into_owned();
        let mut child = self
            .command(&["serve", "--bind", "127.0.0.1", "--port", &port_text, "--password-file", &password])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = Arc::new(Mutex::new(String::new()));
        collect_output(&mut child, output.clone());
        let serve = Serve { child, output, port };
        serve.wait_for_output("serving LAN clients on");
        serve
    }

    /// Waits for the file an App writes when it has started, and returns
    /// its contents: the App shell's pid, which is its process group.
    fn wait_for_pid(&self, name: &str) -> i32 {
        let path = self.path().join(name);
        wait_until(|| std::fs::read_to_string(&path).is_ok_and(|text| text.ends_with('\n')), name);
        std::fs::read_to_string(&path).unwrap().trim().parse().unwrap()
    }

    fn add(&self, key: &str, command_line: &str) {
        let working = self.path().to_string_lossy().into_owned();
        let output = self.run(&["add", key, "--working-directory", &working, "--command", command_line]);
        assert_eq!(output.status.code(), Some(0), "{key}: {}", stderr(&output));
    }

    fn add_long_running(&self, key: &str, pid_file: &str) -> Id {
        self.add(key, &long_running(self, pid_file));
        self.library().apps().into_iter().find(|app| app.key.as_str() == key).unwrap().id
    }
}

fn collect_output(child: &mut Child, output: Arc<Mutex<String>>) {
    for stream in
        [Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(child.stderr.take().unwrap())]
    {
        let output = output.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let mut output = output.lock().unwrap();
                output.push_str(&line);
                output.push('\n');
            }
        });
    }
}

/// A running `appd serve`.
struct Serve {
    child: Child,
    output: Arc<Mutex<String>>,
    port: u16,
}

impl Serve {
    fn output(&self) -> String {
        self.output.lock().unwrap().clone()
    }

    fn wait_for_output(&self, text: &str) {
        wait_until(|| self.output().contains(text), &format!("{text:?} in:\n{}", self.output()));
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A command started by a test, killed when dropped.
struct Running {
    child: Child,
    output: Arc<Mutex<String>>,
}

impl Running {
    fn start(home: &Home, arguments: &[&str]) -> Running {
        let mut child =
            home.command(arguments).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let output = Arc::new(Mutex::new(String::new()));
        collect_output(&mut child, output.clone());
        Running { child, output }
    }

    fn output(&self) -> String {
        self.output.lock().unwrap().clone()
    }

    fn wait_for_output(&self, text: &str) {
        wait_until(|| self.output().contains(text), &format!("{text:?} in:\n{}", self.output()));
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_until(condition: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + PATIENCE;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn process_group_exists(group: i32) -> bool {
    #[cfg(target_os = "linux")]
    {
        // Ignore zombies, as the core does: a container's init may not reap
        // children left behind by the run's shell.
        let Ok(entries) = std::fs::read_dir("/proc") else { return false };
        entries.flatten().any(|entry| {
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<i32>().ok()) else {
                return false;
            };
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { return false };
            let Some(after) = stat.rfind(')').map(|index| &stat[index + 1..]) else { return false };
            let fields: Vec<&str> = after.split_whitespace().collect();
            fields.first().is_some_and(|state| *state != "Z")
                && fields.get(2).and_then(|field| field.parse::<i32>().ok()) == Some(group)
        })
    }
    #[cfg(not(target_os = "linux"))]
    unsafe {
        libc::kill(-group, 0) == 0
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A command line that records its shell's pid in `name`, then stays up
/// with a grandchild, as most dev servers do.
fn long_running(home: &Home, name: &str) -> String {
    format!("echo started {name}; sleep 1000 & echo $$ > '{}'; wait", home.path().join(name).display())
}

fn ls_json(home: &Home) -> Vec<Value> {
    let output = home.run(&["ls", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    serde_json::from_str(&stdout(&output)).unwrap()
}

fn state_of(home: &Home, key: &str) -> Option<String> {
    ls_json(home)
        .into_iter()
        .find(|entry| entry["key"] == key)
        .and_then(|entry| entry["state"].as_str().map(str::to_string))
}

fn wait_for_state(home: &Home, key: &str, state: &str) {
    wait_until(|| state_of(home, key).as_deref() == Some(state), &format!("{key} to be {state}: {:?}", ls_json(home)));
}

// MARK: Usage and info

#[test]
fn without_a_command_it_prints_usage_and_fails() {
    let output = Home::new().run(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("Usage: appd <command>"), "{}", stderr(&output));
}

#[test]
fn help_lists_the_headless_commands_and_not_the_removed_ones() {
    let output = Home::new().run(&["--help"]);
    assert_eq!(output.status.code(), Some(0));
    for command in [
        "ls [app] [--json] [--stats] [--watch]",
        "logs <app>",
        "start [app…]",
        "stop [app…]",
        "restart [app…]",
        "add <key>",
        "edit <key>",
        "remove <key>",
        "info",
        "serve",
        "service install|uninstall|status",
    ] {
        assert!(stdout(&output).contains(command), "{command} in {}", stdout(&output));
    }
    for removed in ["  up ", "  down ", "  hold ", "  apps ", "  ps ", "  status ", "  stats "] {
        assert!(!stdout(&output).contains(removed), "{removed} still in {}", stdout(&output));
    }
}

#[test]
fn version_and_info_name_the_version_storage_and_config_path() {
    let home = Home::new();
    for arguments in [&["--version"][..], &["version"], &["info"]] {
        let output = home.run(arguments);
        assert_eq!(output.status.code(), Some(0), "{arguments:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains(&format!("appd {}", engine::VERSION)), "{arguments:?}: {text}");
        assert!(text.contains(&home.storage_root().display().to_string()), "{arguments:?}: {text}");
        assert!(text.contains(&home.storage_root().join("config.json").display().to_string()), "{arguments:?}: {text}");
    }
}

#[test]
fn removed_commands_and_bad_arguments_are_usage_errors() {
    let home = Home::new();
    for arguments in [
        &["up"][..],
        &["down"],
        &["apps"],
        &["ps"],
        &["status"],
        &["stats"],
        &["bogus"],
        &["logs"],
        &["logs", "a", "b"],
        &["ls", "a", "b"],
        &["info", "extra"],
        &["serve"],
        &["service", "bogus"],
    ] {
        let output = home.run(arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}: {}", stderr(&output));
        assert!(stderr(&output).contains("appd --help"), "{arguments:?}: {}", stderr(&output));
    }
}

// MARK: Configuration

#[test]
fn add_and_edit_change_the_one_config_file() {
    let home = Home::new();
    let working = home.path().to_string_lossy().into_owned();
    home.add("db", "sleep 100");

    let output = home.run(&[
        "add",
        "web",
        "--working-directory",
        &working,
        "--command",
        "npm run dev",
        "--port",
        "3000",
        "--depends-on",
        "db",
        "--manual",
        "--run-before",
        "echo setup",
        "--restart-time",
        "03:00",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "Added web.\n");
    let apps = home.library().apps();
    let db = apps.iter().find(|app| app.key.as_str() == "db").unwrap();
    let web = apps.iter().find(|app| app.key.as_str() == "web").unwrap();
    assert_eq!(web.working_directory, working);
    assert_eq!(web.command_line, "npm run dev");
    assert_eq!(web.port, Some(3000));
    assert!(web.manual);
    assert_eq!(web.run_before.as_deref(), Some("echo setup"));
    assert_eq!(web.restart_time.as_deref(), Some("03:00"));
    assert_eq!(web.dependencies, vec![db.id]);

    let output = home.run(&[
        "edit",
        "web",
        "--key",
        "site",
        "--working-directory",
        &working,
        "--command",
        "echo bye",
        "--no-port",
        "--no-dependencies",
        "--no-manual",
        "--no-run-before",
        "--no-restart-time",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "Updated site.\n");
    let apps = home.library().apps();
    let site = apps.iter().find(|app| app.key.as_str() == "site").unwrap();
    assert_eq!(site.command_line, "echo bye");
    assert_eq!(site.port, None);
    assert!(site.dependencies.is_empty());
    assert!(!site.manual);
    assert_eq!(site.run_before, None);
    assert_eq!(site.restart_time, None);
    assert!(!apps.iter().any(|app| app.key.as_str() == "web"));

    // The notification reached a running shared core.
    let serve = home.serve();
    let output = home.run(&["edit", "site", "--command", "echo again"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let output = home.run(&["ls", "site", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    drop(serve);
}

#[test]
fn add_and_edit_reject_invalid_input_in_the_cores_words() {
    let home = Home::new();
    let working = home.path().to_string_lossy().into_owned();
    home.add("db", "sleep 100");

    let duplicate = home.run(&["add", "db", "--working-directory", &working, "--command", "true"]);
    assert_eq!(duplicate.status.code(), Some(1));
    assert!(stderr(&duplicate).contains("already uses the key"), "{}", stderr(&duplicate));

    let missing_dependency =
        home.run(&["add", "web", "--working-directory", &working, "--command", "true", "--depends-on", "gone"]);
    assert_eq!(missing_dependency.status.code(), Some(1));
    assert!(stderr(&missing_dependency).contains("no app has that key"), "{}", stderr(&missing_dependency));

    let bad_port = home.run(&["add", "web", "--working-directory", &working, "--command", "true", "--port", "0"]);
    assert_eq!(bad_port.status.code(), Some(1));
    assert!(stderr(&bad_port).contains("not a valid port"), "{}", stderr(&bad_port));

    let nothing = home.run(&["edit", "db"]);
    assert_eq!(nothing.status.code(), Some(1));
    assert!(stderr(&nothing).contains("Nothing to change"), "{}", stderr(&nothing));
}

#[test]
fn remove_stops_the_app_then_deletes_its_configuration_and_logs() {
    let home = Home::new();
    let serve = home.serve();
    let app_id = home.add_long_running("web", "web.pid");
    let logs = home.storage_root().join("logs").join(app_id.to_string());
    let started = home.run(&["start", "web"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    let group = home.wait_for_pid("web.pid");
    wait_until(|| logs.is_dir(), "the App's logs directory");

    let removed = home.run(&["remove", "web"]);
    assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
    assert_eq!(stdout(&removed), "Removed web.\n");
    wait_until(|| !process_group_exists(group), "the removed App's process group");
    assert!(!home.library().apps().iter().any(|app| app.key.as_str() == "web"));
    assert!(!logs.exists());
    drop(serve);
}

// MARK: Lifecycle and status

#[test]
fn start_stop_and_restart_drive_the_shared_core() {
    let home = Home::new();
    let serve = home.serve();
    home.add_long_running("web", "web.pid");
    home.add_long_running("api", "api.pid");

    let started = home.run(&["start", "web"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    let first = home.wait_for_pid("web.pid");
    assert!(process_group_exists(first));

    let again = home.run(&["start", "web"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(stderr(&again).contains("already running"), "{}", stderr(&again));

    let restarted = home.run(&["restart", "web"]);
    assert_eq!(restarted.status.code(), Some(0), "{}", stderr(&restarted));
    wait_until(
        || {
            std::fs::read_to_string(home.path().join("web.pid")).is_ok_and(|text| {
                text.trim().parse::<i32>().is_ok_and(|second| second != first && text.ends_with('\n'))
            })
        },
        "the restarted web",
    );
    let second: i32 = std::fs::read_to_string(home.path().join("web.pid")).unwrap().trim().parse().unwrap();
    wait_until(|| !process_group_exists(first), "the old web process group");
    assert!(process_group_exists(second));

    let started_api = home.run(&["start", "api"]);
    assert_eq!(started_api.status.code(), Some(0), "{}", stderr(&started_api));
    let api = home.wait_for_pid("api.pid");

    let stopped = home.run(&["stop", "web"]);
    assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
    wait_until(|| !process_group_exists(second), "the stopped web process group");
    assert!(process_group_exists(api));

    let stopped_all = home.run(&["stop"]);
    assert_eq!(stopped_all.status.code(), Some(0), "{}", stderr(&stopped_all));
    wait_until(|| !process_group_exists(api), "the stopped api process group");
    drop(serve);
}

#[test]
fn start_keeps_an_app_running_without_another_client() {
    let home = Home::new();
    home.add_long_running("web", "web.pid");

    let started = home.run(&["start", "web"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    let group = home.wait_for_pid("web.pid");
    wait_for_state(&home, "web", "running");
    assert!(process_group_exists(group));

    let stopped = home.run(&["stop", "web"]);
    assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
    wait_until(|| !process_group_exists(group), "the stopped web process group");
}

#[test]
fn a_start_that_cannot_launch_says_why() {
    let home = Home::new();
    let _serve = home.serve();
    home.add("broken", "echo hi");
    let missing = home.path().join("missing").to_string_lossy().into_owned();
    let output = home.run(&["edit", "broken", "--working-directory", &missing]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));

    let output = home.run(&["start", "broken"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stderr(&output).to_lowercase().contains("working directory"), "{}", stderr(&output));
}

#[test]
fn ls_shows_states_pids_ports_and_stats() {
    let home = Home::new();
    let serve = home.serve();
    let db = home.add_long_running("db", "db.pid");
    let output = home.run(&["edit", "db", "--port", "54321"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    home.add("once", "echo done");
    home.add("broken", "echo nope; exit 3");

    let output = home.run(&["ls"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let first = stdout(&output);
    let header = first.lines().next().unwrap();
    for column in ["APP", "STATE", "PORT", "PID", "UPTIME"] {
        assert!(header.contains(column), "{header}");
    }
    assert!(first.contains("db") && first.contains("stopped"), "{first}");

    let started = home.run(&["start", "once"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    wait_for_state(&home, "once", "exited");

    let failed = home.run(&["start", "broken"]);
    assert_eq!(failed.status.code(), Some(0), "{}", stderr(&failed));
    wait_for_state(&home, "broken", "failed");

    let started = home.run(&["start", "db"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    let group = home.wait_for_pid("db.pid");
    wait_for_state(&home, "db", "running");

    let output = home.run(&["ls", "db"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    let row: Vec<&str> = text.lines().nth(1).unwrap().split_whitespace().collect();
    assert_eq!(&row[..4], ["db", "running", "54321", &group.to_string()], "{text}");

    let json = ls_json(&home);
    let once = json.iter().find(|entry| entry["key"] == "once").unwrap();
    assert_eq!(once["state"], "exited");
    let broken = json.iter().find(|entry| entry["key"] == "broken").unwrap();
    assert_eq!(broken["state"], "failed");
    assert!(broken["detail"].as_str().unwrap_or_default().contains("Exited with code 3"), "{broken}");
    let db_entry = json.iter().find(|entry| entry["key"] == "db").unwrap();
    assert_eq!(db_entry["state"], "running");
    assert_eq!(db_entry["port"], 54321);
    assert_eq!(db_entry["pid"], group);

    let output = home.run(&["ls", "db", "--json", "--stats"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let stats: Vec<Value> = serde_json::from_str(&stdout(&output)).unwrap();
    let stats = stats[0]["stats"].as_object().expect("stats are sampled");
    assert!(stats["memoryBytes"].as_u64().unwrap() > 0);
    assert!(stats["processCount"].as_u64().unwrap() >= 1);

    let output = home.run(&["ls", "db", "--stats"]);
    let header = stdout(&output);
    let header = header.lines().next().unwrap();
    for column in ["CPU %", "MEM", "PIDS"] {
        assert!(header.contains(column), "{header}");
    }

    let watch = Running::start(&home, &["ls", "--watch", "--json", "db"]);
    watch.wait_for_output("\"key\":\"db\"");
    drop(watch);

    let stopped = home.run(&["stop", "db"]);
    assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
    wait_until(|| !process_group_exists(group), "the stopped db process group");
    wait_for_state(&home, "db", "stopped");
    let _ = db;
    drop(serve);
}

// MARK: Logs

#[test]
fn logs_tail_clear_and_follow() {
    let home = Home::new();
    let serve = home.serve();
    home.add("web", "echo one; sleep 0.2; echo two");
    let started = home.run(&["start", "web"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    wait_for_state(&home, "web", "exited");

    let output = home.run(&["logs", "web"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let printed = stdout(&output);
    assert!(printed.contains("one"), "{printed}");
    assert!(printed.contains("two"), "{printed}");

    let output = home.run(&["logs", "web", "--lines", "2"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let printed = stdout(&output);
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines.len(), 2, "{lines:?}");

    let cleared = home.run(&["logs", "web", "--clear"]);
    assert_eq!(cleared.status.code(), Some(0), "{}", stderr(&cleared));
    assert_eq!(stdout(&cleared), "");

    let output = home.run(&["logs", "never"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("No App matches"), "{}", stderr(&output));

    home.add("follow", "echo hello-follow; sleep 1000");
    let started = home.run(&["start", "follow"]);
    assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
    let follow = Running::start(&home, &["logs", "follow", "--follow"]);
    follow.wait_for_output("hello-follow");
    drop(follow);
    let stopped = home.run(&["stop", "follow"]);
    assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
    drop(serve);
}

// MARK: Headless LAN server

#[test]
fn serve_accepts_desktop_lan_commands_and_reports_desktop_only_ones() {
    let home = Home::new();
    let serve = home.serve();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let wrong = runtime.block_on(RemoteConn::connect("127.0.0.1", serve.port, "wrong"));
    assert!(wrong.is_err());

    let conn = runtime
        .block_on(RemoteConn::connect("127.0.0.1", serve.port, "secret"))
        .expect("sign in with the password file");
    let working = home.path().to_string_lossy().into_owned();
    let command = long_running(&home, "lan.pid");
    let app: Value = runtime
        .block_on(conn.call(
            "add_app",
            json!({
                "app": {
                    "key": "lanapp",
                    "workingDirectory": working.clone(),
                    "commandLine": command.clone(),
                    "port": "",
                    "variables": [],
                    "dependencies": [],
                    "manual": false,
                    "runBefore": "",
                    "restartTime": "",
                }
            }),
        ))
        .expect("add_app over LAN");
    let app_id: Id = serde_json::from_value(app["id"].clone()).unwrap();
    assert!(home.library().apps().iter().any(|candidate| candidate.id == app_id));

    let snapshot: Value = runtime.block_on(conn.call("subscribe", json!({}))).expect("subscribe over LAN");
    assert!(snapshot["apps"].as_array().unwrap().iter().any(|app| app["key"] == "lanapp"), "{snapshot}");
    assert!(snapshot.get("environment").is_none(), "{snapshot}");
    assert!(snapshot["statuses"].is_array(), "{snapshot}");

    let edited: Value = runtime
        .block_on(conn.call(
            "edit_app",
            json!({
                "app_id": app_id,
                "app": {
                    "key": "lanapp",
                    "workingDirectory": working.clone(),
                    "commandLine": command.clone(),
                    "port": "",
                    "variables": [],
                    "dependencies": [],
                    "manual": false,
                    "runBefore": "",
                    "restartTime": "",
                }
            }),
        ))
        .expect("edit_app over LAN");
    assert!(edited.is_null(), "{edited}");

    let stats: Value = runtime
        .block_on(conn.call("start_app", json!({ "app_id": app_id, "port": null })))
        .expect("start_app over LAN");
    assert!(stats.is_null());
    let group = home.wait_for_pid("lan.pid");
    let stats: Value = runtime
        .block_on(conn.call("run_stats", json!({ "app_id": app_id, "previous": null })))
        .expect("run_stats over LAN");
    assert!(stats["memoryBytes"].as_u64().unwrap() > 0, "{stats}");

    let (stream, mut batches) = runtime
        .block_on(conn.open_log::<Value, Value>(json!({ "kind": "apps", "appIds": [app_id] })))
        .expect("open_log over LAN");
    let batch = runtime
        .block_on(async { tokio::time::timeout(PATIENCE, batches.recv()).await })
        .expect("a log batch in time")
        .expect("a log batch");
    assert!(batch["lines"].is_array(), "{batch}");
    conn.close_log_stream(stream);

    runtime.block_on(conn.call::<Value>("stop_app", json!({ "app_id": app_id }))).expect("stop_app over LAN");
    wait_until(|| !process_group_exists(group), "the LAN-stopped process group");

    let unsupported = runtime.block_on(conn.call::<Value>("fs_places", json!({})));
    let error = unsupported.expect_err("desktop-only commands are refused");
    assert!(error.message.contains("headless"), "{}", error.message);
    drop(serve);
}

#[test]
fn serve_needs_a_readable_nonempty_password_file() {
    let home = Home::new();
    let missing = home.path().join("missing-password");
    let output = home.run(&["serve", "--bind", "127.0.0.1", "--password-file", &missing.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("password file"), "{}", stderr(&output));
    let empty = home.path().join("empty-password");
    std::fs::write(&empty, "\n").unwrap();
    let output = home.run(&["serve", "--bind", "127.0.0.1", "--password-file", &empty.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("empty"), "{}", stderr(&output));
}

// MARK: Service

#[cfg(target_os = "linux")]
#[test]
fn service_status_reports_a_missing_user_unit() {
    let home = Home::new();
    let output = home.run(&["service", "status", "--user"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("not installed"), "{}", stdout(&output));
}
