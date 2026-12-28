//! The command line. A few commands with positional arguments and flags,
//! so it is parsed by hand rather than with an argument-parsing crate.

use std::ffi::OsString;

pub const USAGE: &str = "\
Usage: appd <command>

Commands:
  ls [app] [--json] [--stats] [--watch]
                              List Apps and their state
  logs <app> [--follow|-f] [--lines|-n N] [--clear]
                              Show an App's latest Run output; -f follows it
  start [app…]                Start Apps in the background
  stop [app…]                 Stop Apps
  restart [app…]              Restart Apps
  add <key> --working-directory <dir> --command <line> [options]
                              Add an App
  edit <key> [options]        Edit an App
  remove <key>                Stop an App, then remove it and its logs
  info                        Show the version, storage root and config.json path
  serve [options]             Serve LAN clients from this machine
  service install|uninstall|status [options]
                              Install appd serve as a systemd service

An App is matched by its key, or by letters in order:
`appd start web` finds App `web`.

With no App names, start acts on every App that is not Manual; stop and
restart act on every App.

Add options:
  --working-directory <dir>   Absolute working directory
  --command <line>            Command line
  --port <N>                  TCP port
  --depends-on <key>…         App Keys it starts after
  --manual                    Start All skips this App
  --run-before <line>         Command line run first
  --restart-time <HH:MM>      Daily local restart time

Edit options (any of):
  --key <new-key>
  --working-directory <dir>
  --command <line>
  --port <N> | --no-port
  --depends-on <key>… | --no-dependencies
  --manual | --no-manual
  --run-before <line> | --no-run-before
  --restart-time <HH:MM> | --no-restart-time

Serve options:
  --port <N>                  TCP port (default 47820)
  --bind <address>            Address to bind (default 0.0.0.0)
  --password-file <file>      File holding the password

Service options:
  --user                      Install a systemd user unit instead of a system unit
  (install also takes the Serve options)

Options:
  -h, --help       Show this help
  -V, --version    Show the version and config.json path";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Info,
    Ls {
        app: Option<String>,
        json: bool,
        stats: bool,
        watch: bool,
    },
    Logs {
        app: String,
        follow: bool,
        lines: Option<usize>,
        clear: bool,
    },
    Start {
        apps: Vec<String>,
    },
    Stop {
        apps: Vec<String>,
    },
    Restart {
        apps: Vec<String>,
    },
    Add(AddArgs),
    Edit(EditArgs),
    Remove {
        app: String,
    },
    Serve(ServeArgs),
    Service {
        action: ServiceAction,
        user: bool,
        serve: Option<ServeArgs>,
    },
    /// The shared core of a storage root, which the app starts when it
    /// isn't running: not for people, so not in the usage.
    Daemon {
        storage_root: String,
    },
    /// Holds the Runs a background `appd start` launched: not for people,
    /// so not in the usage.
    Hold {
        apps: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceAction {
    Install,
    Uninstall,
    Status,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct AddArgs {
    pub key: String,
    pub working_directory: String,
    pub command: String,
    pub port: Option<i64>,
    pub depends_on: Vec<String>,
    pub manual: bool,
    pub run_before: Option<String>,
    pub restart_time: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct EditArgs {
    pub key: String,
    pub new_key: Option<String>,
    pub working_directory: Option<String>,
    pub command: Option<String>,
    pub port: Option<Option<i64>>,
    pub depends_on: Option<Vec<String>>,
    pub manual: Option<bool>,
    pub run_before: Option<Option<String>>,
    pub restart_time: Option<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServeArgs {
    pub port: u16,
    pub bind: String,
    pub password_file: String,
}

pub const DEFAULT_LAN_PORT: u16 = 47820;
pub const DEFAULT_LAN_BIND: &str = "0.0.0.0";

/// Reads the arguments after the program name. `Err` says what is wrong.
pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let arguments: Vec<String> = arguments
        .into_iter()
        .map(|argument| argument.into_string().map_err(|raw| format!("{} is not valid UTF-8.", raw.display())))
        .collect::<Result<_, _>>()?;
    let Some((command, rest)) = arguments.split_first() else {
        return Err(format!("{USAGE}\n"));
    };
    let rest: Vec<String> = rest.to_vec();
    match command.as_str() {
        "-h" | "--help" | "help" if rest.is_empty() => Ok(Command::Help),
        "help" | "-h" | "--help" => Err(format!("`{command}` takes no arguments.")),
        "-V" | "--version" | "version" | "info" if rest.is_empty() => Ok(Command::Info),
        "version" | "info" | "-V" | "--version" => Err(format!("`{command}` takes no arguments.")),
        "ls" => parse_ls(&rest),
        "logs" => parse_logs(&rest),
        "start" | "stop" | "restart" => Ok(match command.as_str() {
            "start" => Command::Start { apps: rest },
            "stop" => Command::Stop { apps: rest },
            _ => Command::Restart { apps: rest },
        }),
        "add" => parse_add(&rest),
        "edit" => parse_edit(&rest),
        "remove" => match rest.as_slice() {
            [app] => Ok(Command::Remove { app: app.clone() }),
            _ => Err("Usage: appd remove <key>".into()),
        },
        "serve" => Ok(Command::Serve(parse_serve(&rest)?)),
        "service" => parse_service(&rest),
        "daemon" => match rest.as_slice() {
            [storage_root] => Ok(Command::Daemon { storage_root: storage_root.clone() }),
            _ => Err("Usage: appd daemon <storage root>".into()),
        },
        "hold" => Ok(Command::Hold { apps: rest }),
        _ => Err(format!("Unknown command `{command}`.")),
    }
}

fn parse_ls(rest: &[String]) -> Result<Command, String> {
    let mut json = false;
    let mut stats = false;
    let mut watch = false;
    let mut positional = Vec::new();
    for argument in rest {
        match argument.as_str() {
            "--json" => json = true,
            "--stats" => stats = true,
            "--watch" => watch = true,
            _ if argument.starts_with('-') && argument != "-" => {
                return Err(format!("Unknown option `{argument}` for `ls`."));
            }
            _ => positional.push(argument.clone()),
        }
    }
    match positional.as_slice() {
        [] => Ok(Command::Ls { app: None, json, stats, watch }),
        [app] => Ok(Command::Ls { app: Some(app.clone()), json, stats, watch }),
        _ => Err("Usage: appd ls [app] [--json] [--stats] [--watch]".into()),
    }
}

fn parse_logs(rest: &[String]) -> Result<Command, String> {
    let mut follow = false;
    let mut clear = false;
    let mut lines = None;
    let mut positional = Vec::new();
    let mut index = 0;
    while index < rest.len() {
        let argument = &rest[index];
        match argument.as_str() {
            "--follow" | "-f" => follow = true,
            "--clear" => clear = true,
            "--lines" | "-n" => {
                let value = rest.get(index + 1).ok_or_else(|| "`--lines` needs a number.".to_string())?;
                lines = Some(parse_count(value)?);
                index += 1;
            }
            _ if argument.starts_with("--lines=") => {
                lines = Some(parse_count(&argument["--lines=".len()..])?);
            }
            _ if argument.starts_with('-') && argument != "-" => {
                return Err(format!("Unknown option `{argument}` for `logs`."));
            }
            _ => positional.push(argument.clone()),
        }
        index += 1;
    }
    match positional.as_slice() {
        [app] => Ok(Command::Logs { app: app.clone(), follow, lines, clear }),
        _ => Err("Usage: appd logs <app> [--follow|-f] [--lines|-n N] [--clear]".into()),
    }
}

fn parse_count(raw: &str) -> Result<usize, String> {
    raw.parse::<usize>().map_err(|_| format!("The line count must be a non-negative number, not “{raw}”."))
}

fn parse_port_number(flag: &str, raw: &str) -> Result<u16, String> {
    let port = raw
        .parse::<u16>()
        .map_err(|_| format!("The port for {flag} must be a number from 1 to 65535, not “{raw}”."))?;
    if port == 0 {
        return Err(format!("The port for {flag} must be a number from 1 to 65535."));
    }
    Ok(port)
}

fn parse_signed_port(raw: &str) -> Result<i64, String> {
    raw.parse::<i64>().map_err(|_| format!("The port must be a number from 1 to 65535, not “{raw}”."))
}

fn next_value<'a>(rest: &'a [String], index: &mut usize, flag: &str) -> Result<&'a str, String> {
    *index += 1;
    rest.get(*index).map(String::as_str).ok_or_else(|| format!("`{flag}` needs a value."))
}

fn keys_until_option(rest: &[String], index: &mut usize, flag: &str) -> Result<Vec<String>, String> {
    let start = *index + 1;
    let mut end = start;
    while end < rest.len() && !rest[end].starts_with('-') {
        end += 1;
    }
    if end == start {
        return Err(format!("`{flag}` needs at least one App key."));
    }
    *index = end - 1;
    Ok(rest[start..end].to_vec())
}

fn parse_add(rest: &[String]) -> Result<Command, String> {
    let mut args = AddArgs::default();
    let mut key: Option<String> = None;
    let mut working_directory: Option<String> = None;
    let mut command: Option<String> = None;
    let mut index = 0;
    while index < rest.len() {
        let argument = &rest[index];
        match argument.as_str() {
            "--working-directory" => {
                working_directory = Some(next_value(rest, &mut index, "--working-directory")?.to_string());
            }
            "--command" => command = Some(next_value(rest, &mut index, "--command")?.to_string()),
            "--port" => args.port = Some(parse_signed_port(next_value(rest, &mut index, "--port")?)?),
            "--depends-on" => args.depends_on.extend(keys_until_option(rest, &mut index, "--depends-on")?),
            "--manual" => args.manual = true,
            "--run-before" => args.run_before = Some(next_value(rest, &mut index, "--run-before")?.to_string()),
            "--restart-time" => {
                args.restart_time = Some(next_value(rest, &mut index, "--restart-time")?.to_string());
            }
            _ if argument.starts_with('-') => return Err(format!("Unknown option `{argument}` for `add`.")),
            _ if key.is_none() => key = Some(argument.clone()),
            _ => return Err("Usage: appd add <key> --working-directory <dir> --command <line> [options]".into()),
        }
        index += 1;
    }
    args.key =
        key.ok_or_else(|| "Usage: appd add <key> --working-directory <dir> --command <line> [options]".to_string())?;
    args.working_directory =
        working_directory.ok_or_else(|| "`appd add` needs --working-directory <dir>.".to_string())?;
    args.command = command.ok_or_else(|| "`appd add` needs --command <line>.".to_string())?;
    Ok(Command::Add(args))
}

fn parse_edit(rest: &[String]) -> Result<Command, String> {
    let mut args = EditArgs::default();
    let mut key: Option<String> = None;
    let mut depends_on_seen = false;
    let mut no_dependencies_seen = false;
    let mut index = 0;
    while index < rest.len() {
        let argument = &rest[index];
        match argument.as_str() {
            "--key" => args.new_key = Some(next_value(rest, &mut index, "--key")?.to_string()),
            "--working-directory" => {
                args.working_directory = Some(next_value(rest, &mut index, "--working-directory")?.to_string());
            }
            "--command" => args.command = Some(next_value(rest, &mut index, "--command")?.to_string()),
            "--port" => {
                let port = parse_signed_port(next_value(rest, &mut index, "--port")?)?;
                if args.port.is_some() {
                    return Err("Use either --port or --no-port, not both.".into());
                }
                args.port = Some(Some(port));
            }
            "--no-port" => {
                if args.port.is_some() {
                    return Err("Use either --port or --no-port, not both.".into());
                }
                args.port = Some(None);
            }
            "--depends-on" => {
                if no_dependencies_seen {
                    return Err("Use either --depends-on or --no-dependencies, not both.".into());
                }
                let keys = keys_until_option(rest, &mut index, "--depends-on")?;
                if !depends_on_seen {
                    depends_on_seen = true;
                    args.depends_on = Some(Vec::new());
                }
                if let Some(list) = args.depends_on.as_mut() {
                    list.extend(keys);
                }
            }
            "--no-dependencies" => {
                if depends_on_seen {
                    return Err("Use either --depends-on or --no-dependencies, not both.".into());
                }
                no_dependencies_seen = true;
                args.depends_on = Some(Vec::new());
            }
            "--manual" => {
                if args.manual == Some(false) {
                    return Err("Use either --manual or --no-manual, not both.".into());
                }
                args.manual = Some(true);
            }
            "--no-manual" => {
                if args.manual == Some(true) {
                    return Err("Use either --manual or --no-manual, not both.".into());
                }
                args.manual = Some(false);
            }
            "--run-before" => {
                if args.run_before.is_some() {
                    return Err("Use either --run-before or --no-run-before, not both.".into());
                }
                args.run_before = Some(Some(next_value(rest, &mut index, "--run-before")?.to_string()));
            }
            "--no-run-before" => {
                if args.run_before.is_some() {
                    return Err("Use either --run-before or --no-run-before, not both.".into());
                }
                args.run_before = Some(None);
            }
            "--restart-time" => {
                if args.restart_time.is_some() {
                    return Err("Use either --restart-time or --no-restart-time, not both.".into());
                }
                args.restart_time = Some(Some(next_value(rest, &mut index, "--restart-time")?.to_string()));
            }
            "--no-restart-time" => {
                if args.restart_time.is_some() {
                    return Err("Use either --restart-time or --no-restart-time, not both.".into());
                }
                args.restart_time = Some(None);
            }
            _ if argument.starts_with('-') => return Err(format!("Unknown option `{argument}` for `edit`.")),
            _ if key.is_none() => key = Some(argument.clone()),
            _ => return Err("Usage: appd edit <key> [options]".into()),
        }
        index += 1;
    }
    args.key = key.ok_or_else(|| "Usage: appd edit <key> [options]".to_string())?;
    Ok(Command::Edit(args))
}

fn parse_serve(rest: &[String]) -> Result<ServeArgs, String> {
    let mut port = DEFAULT_LAN_PORT;
    let mut bind = DEFAULT_LAN_BIND.to_string();
    let mut password_file: Option<String> = None;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--port" => {
                port = parse_port_number("--port", next_value(rest, &mut index, "--port")?)?;
            }
            "--bind" => bind = next_value(rest, &mut index, "--bind")?.to_string(),
            "--password-file" => {
                password_file = Some(next_value(rest, &mut index, "--password-file")?.to_string());
            }
            argument => return Err(format!("Unknown option `{argument}` for `serve`.")),
        }
        index += 1;
    }
    Ok(ServeArgs {
        port,
        bind,
        password_file: password_file.ok_or_else(|| "`appd serve` needs --password-file <file>.".to_string())?,
    })
}

fn parse_service(rest: &[String]) -> Result<Command, String> {
    let Some(action) = rest.first() else {
        return Err("Usage: appd service install|uninstall|status [options]".into());
    };
    let action = match action.as_str() {
        "install" => ServiceAction::Install,
        "uninstall" => ServiceAction::Uninstall,
        "status" => ServiceAction::Status,
        other => return Err(format!("Unknown service action `{other}`. Use install, uninstall or status.")),
    };
    let mut user = false;
    let mut serve_args = Vec::new();
    for argument in &rest[1..] {
        if argument == "--user" {
            user = true;
        } else {
            serve_args.push(argument.clone());
        }
    }
    let serve = match action {
        ServiceAction::Install => Some(parse_serve(&serve_args)?),
        _ => {
            if let Some(argument) = serve_args.first() {
                return Err(format!("Unknown option `{argument}` for `service`."));
            }
            None
        }
    };
    Ok(Command::Service { action, user, serve })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(arguments: &[&str]) -> Result<Command, String> {
        parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn reads_each_command_and_its_arguments() {
        assert_eq!(parsed(&["help"]), Ok(Command::Help));
        assert_eq!(parsed(&["--help"]), Ok(Command::Help));
        assert_eq!(parsed(&["-V"]), Ok(Command::Info));
        assert_eq!(parsed(&["--version"]), Ok(Command::Info));
        assert_eq!(parsed(&["version"]), Ok(Command::Info));
        assert_eq!(parsed(&["info"]), Ok(Command::Info));
        assert_eq!(parsed(&["ls"]), Ok(Command::Ls { app: None, json: false, stats: false, watch: false }));
        assert_eq!(
            parsed(&["ls", "web", "--json", "--stats", "--watch"]),
            Ok(Command::Ls { app: Some("web".into()), json: true, stats: true, watch: true })
        );
        assert_eq!(
            parsed(&["logs", "web"]),
            Ok(Command::Logs { app: "web".into(), follow: false, lines: None, clear: false })
        );
        assert_eq!(
            parsed(&["logs", "web", "-f", "-n", "20", "--clear"]),
            Ok(Command::Logs { app: "web".into(), follow: true, lines: Some(20), clear: true })
        );
        assert_eq!(
            parsed(&["logs", "web", "--lines=5"]),
            Ok(Command::Logs { app: "web".into(), follow: false, lines: Some(5), clear: false })
        );
        assert_eq!(parsed(&["start"]), Ok(Command::Start { apps: vec![] }));
        assert_eq!(parsed(&["start", "web"]), Ok(Command::Start { apps: vec!["web".into()] }));
        assert_eq!(parsed(&["stop", "web", "api"]), Ok(Command::Stop { apps: vec!["web".into(), "api".into()] }));
        assert_eq!(parsed(&["restart", "web"]), Ok(Command::Restart { apps: vec!["web".into()] }));
        assert_eq!(parsed(&["remove", "web"]), Ok(Command::Remove { app: "web".into() }));
        assert_eq!(parsed(&["daemon", "/tmp/root"]), Ok(Command::Daemon { storage_root: "/tmp/root".into() }));
        assert_eq!(parsed(&["hold"]), Ok(Command::Hold { apps: vec![] }));
        assert_eq!(parsed(&["hold", "web"]), Ok(Command::Hold { apps: vec!["web".into()] }));
        assert!(parsed(&["up"]).is_err());
        assert!(parsed(&["down"]).is_err());
        assert!(parsed(&["apps"]).is_err());
        assert!(parsed(&["ps"]).is_err());
        assert!(parsed(&["status"]).is_err());
        assert!(parsed(&["stats"]).is_err());
    }

    #[test]
    fn reads_add_options() {
        assert_eq!(
            parsed(&[
                "add",
                "web",
                "--working-directory",
                "/srv/web",
                "--command",
                "npm run dev",
                "--port",
                "3000",
                "--depends-on",
                "db",
                "api",
                "--manual",
                "--run-before",
                "nvm use 22",
                "--restart-time",
                "03:00"
            ]),
            Ok(Command::Add(AddArgs {
                key: "web".into(),
                working_directory: "/srv/web".into(),
                command: "npm run dev".into(),
                port: Some(3000),
                depends_on: vec!["db".into(), "api".into()],
                manual: true,
                run_before: Some("nvm use 22".into()),
                restart_time: Some("03:00".into()),
            }))
        );
        assert!(parsed(&["add", "web", "--command", "x"]).is_err());
        assert!(parsed(&["add", "web", "--working-directory", "/w"]).is_err());
    }

    #[test]
    fn reads_edit_options_and_unset_flags() {
        assert_eq!(
            parsed(&[
                "edit",
                "web",
                "--key",
                "site",
                "--working-directory",
                "/srv/site",
                "--command",
                "npm start",
                "--port",
                "3001",
                "--depends-on",
                "db",
                "--manual",
                "--run-before",
                "echo hi",
                "--restart-time",
                "04:30"
            ]),
            Ok(Command::Edit(EditArgs {
                key: "web".into(),
                new_key: Some("site".into()),
                working_directory: Some("/srv/site".into()),
                command: Some("npm start".into()),
                port: Some(Some(3001)),
                depends_on: Some(vec!["db".into()]),
                manual: Some(true),
                run_before: Some(Some("echo hi".into())),
                restart_time: Some(Some("04:30".into())),
            }))
        );
        assert_eq!(
            parsed(&[
                "edit",
                "web",
                "--no-port",
                "--no-dependencies",
                "--no-manual",
                "--no-run-before",
                "--no-restart-time"
            ]),
            Ok(Command::Edit(EditArgs {
                key: "web".into(),
                new_key: None,
                working_directory: None,
                command: None,
                port: Some(None),
                depends_on: Some(vec![]),
                manual: Some(false),
                run_before: Some(None),
                restart_time: Some(None),
            }))
        );
        assert!(parsed(&["edit", "web", "--port", "1", "--no-port"]).is_err());
        assert!(parsed(&["edit", "web", "--manual", "--no-manual"]).is_err());
        assert_eq!(
            parsed(&["edit", "web", "--depends-on", "db", "--depends-on", "api"]),
            Ok(Command::Edit(EditArgs {
                key: "web".into(),
                depends_on: Some(vec!["db".into(), "api".into()]),
                ..Default::default()
            }))
        );
        assert!(parsed(&["edit", "web", "--no-dependencies", "--depends-on", "db"]).is_err());
    }

    #[test]
    fn reads_serve_and_service_options() {
        assert_eq!(
            parsed(&["serve", "--port", "5000", "--bind", "127.0.0.1", "--password-file", "/tmp/pw"]),
            Ok(Command::Serve(ServeArgs { port: 5000, bind: "127.0.0.1".into(), password_file: "/tmp/pw".into() }))
        );
        assert_eq!(
            parsed(&["serve", "--password-file", "/tmp/pw"]),
            Ok(Command::Serve(ServeArgs {
                port: DEFAULT_LAN_PORT,
                bind: DEFAULT_LAN_BIND.into(),
                password_file: "/tmp/pw".into(),
            }))
        );
        assert!(parsed(&["serve"]).is_err());
        assert_eq!(
            parsed(&["service", "install", "--user", "--password-file", "/tmp/pw"]),
            Ok(Command::Service {
                action: ServiceAction::Install,
                user: true,
                serve: Some(ServeArgs {
                    port: DEFAULT_LAN_PORT,
                    bind: DEFAULT_LAN_BIND.into(),
                    password_file: "/tmp/pw".into()
                }),
            })
        );
        assert_eq!(
            parsed(&["service", "status", "--user"]),
            Ok(Command::Service { action: ServiceAction::Status, user: true, serve: None })
        );
        assert!(parsed(&["service", "bogus"]).is_err());
        assert!(parsed(&["service", "install"]).is_err());
    }

    #[test]
    fn names_may_contain_spaces_and_look_like_options() {
        assert_eq!(
            parsed(&["logs", "Acme Shop"]),
            Ok(Command::Logs { app: "Acme Shop".into(), follow: false, lines: None, clear: false })
        );
        assert!(parsed(&["ls", "-x"]).is_err());
    }

    #[test]
    fn rejects_unknown_commands_and_wrong_argument_counts() {
        assert_eq!(parsed(&["bogus", "acme"]), Err("Unknown command `bogus`.".into()));
        assert_eq!(parsed(&["logs"]), Err("Usage: appd logs <app> [--follow|-f] [--lines|-n N] [--clear]".into()));
        assert_eq!(
            parsed(&["logs", "a", "b"]),
            Err("Usage: appd logs <app> [--follow|-f] [--lines|-n N] [--clear]".into())
        );
        assert_eq!(parsed(&["ls", "a", "b"]), Err("Usage: appd ls [app] [--json] [--stats] [--watch]".into()));
        assert_eq!(parsed(&["info", "extra"]), Err("`info` takes no arguments.".into()));
        assert!(parsed(&[]).unwrap_err().starts_with("Usage: appd <command>"));
    }
}
