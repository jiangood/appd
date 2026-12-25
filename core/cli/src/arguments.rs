//! The command line. A few commands with positional arguments, so it is
//! parsed by hand rather than with an argument-parsing crate.

use std::ffi::OsString;

pub const USAGE: &str = "\
Usage: appd <command>

Commands:
  apps                       List every App
  ps [app] [-a]              List Apps that are running (with -a, all)
  status [app]               Show which Apps are running
  stats [app…] [--no-stream] Show CPU and memory use of running Apps
  logs <app>                 Print the output of the latest Run of an App
  start [app…]               Start Apps in the background
  stop [app…]                Stop Apps
  restart [app…]             Restart Apps
  up [app…]                  Run Apps in the foreground until Ctrl-C
  down [app]                 Stop one App, or every App

An App is matched by its key, or by letters in order:
`appd up web` finds App `web`.

With no App names, start and up act on every App that is not excluded
from Start All; stop, restart and down act on every App.

Options:
  -h, --help       Show this help
  -V, --version    Show the version
  -a, --all        With ps: include Apps that are not running
  --no-stream      With stats: print one snapshot and exit";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Apps,
    Ps {
        app: Option<String>,
        all: bool,
    },
    Status {
        app: Option<String>,
    },
    Stats {
        apps: Vec<String>,
        no_stream: bool,
    },
    Logs {
        app: String,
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
    Up {
        apps: Vec<String>,
    },
    Down {
        app: Option<String>,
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
        "-V" | "--version" if rest.is_empty() => Ok(Command::Version),
        "apps" if rest.is_empty() => Ok(Command::Apps),
        "apps" | "-h" | "--help" | "help" | "-V" | "--version" => Err(format!("`{command}` takes no arguments.")),
        "ps" => parse_ps(&rest),
        "status" => match rest.as_slice() {
            [] => Ok(Command::Status { app: None }),
            [app] => Ok(Command::Status { app: Some(app.clone()) }),
            _ => Err("Usage: appd status [app]".into()),
        },
        "stats" => parse_stats(&rest),
        "logs" => match rest.as_slice() {
            [app] => Ok(Command::Logs { app: app.clone() }),
            _ => Err("Usage: appd logs <app>".into()),
        },
        "start" | "stop" | "restart" => parse_lifecycle(command, &rest),
        "up" => Ok(Command::Up { apps: rest }),
        "down" => match rest.as_slice() {
            [] => Ok(Command::Down { app: None }),
            [app] => Ok(Command::Down { app: Some(app.clone()) }),
            _ => Err("Usage: appd down [app]".into()),
        },
        "daemon" => match rest.as_slice() {
            [storage_root] => Ok(Command::Daemon { storage_root: storage_root.clone() }),
            _ => Err("Usage: appd daemon <storage root>".into()),
        },
        "hold" => Ok(Command::Hold { apps: rest }),
        _ => Err(format!("Unknown command `{command}`.")),
    }
}

fn parse_ps(rest: &[String]) -> Result<Command, String> {
    let mut all = false;
    let mut positional = Vec::new();
    for argument in rest {
        match argument.as_str() {
            "-a" | "--all" => all = true,
            _ => positional.push(argument.clone()),
        }
    }
    match positional.as_slice() {
        [] => Ok(Command::Ps { app: None, all }),
        [app] => Ok(Command::Ps { app: Some(app.clone()), all }),
        _ => Err("Usage: appd ps [app] [-a]".into()),
    }
}

fn parse_stats(rest: &[String]) -> Result<Command, String> {
    let mut no_stream = false;
    let mut apps = Vec::new();
    for argument in rest {
        match argument.as_str() {
            "--no-stream" => no_stream = true,
            _ => apps.push(argument.clone()),
        }
    }
    Ok(Command::Stats { apps, no_stream })
}

fn parse_lifecycle(command: &str, rest: &[String]) -> Result<Command, String> {
    let apps = rest.to_vec();
    Ok(match command {
        "start" => Command::Start { apps },
        "stop" => Command::Stop { apps },
        _ => Command::Restart { apps },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(arguments: &[&str]) -> Result<Command, String> {
        parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn reads_each_command_and_its_arguments() {
        assert_eq!(parsed(&["apps"]), Ok(Command::Apps));
        assert_eq!(parsed(&["ps"]), Ok(Command::Ps { app: None, all: false }));
        assert_eq!(parsed(&["ps", "web", "-a"]), Ok(Command::Ps { app: Some("web".into()), all: true }));
        assert_eq!(parsed(&["status"]), Ok(Command::Status { app: None }));
        assert_eq!(parsed(&["status", "web"]), Ok(Command::Status { app: Some("web".into()) }));
        assert_eq!(
            parsed(&["stats", "--no-stream", "web", "api"]),
            Ok(Command::Stats { apps: vec!["web".into(), "api".into()], no_stream: true })
        );
        assert_eq!(parsed(&["stats"]), Ok(Command::Stats { apps: vec![], no_stream: false }));
        assert_eq!(parsed(&["logs", "web"]), Ok(Command::Logs { app: "web".into() }));
        assert_eq!(parsed(&["start"]), Ok(Command::Start { apps: vec![] }));
        assert_eq!(parsed(&["start", "web"]), Ok(Command::Start { apps: vec!["web".into()] }));
        assert_eq!(parsed(&["stop", "web", "api"]), Ok(Command::Stop { apps: vec!["web".into(), "api".into()] }));
        assert_eq!(parsed(&["restart", "web"]), Ok(Command::Restart { apps: vec!["web".into()] }));
        assert_eq!(parsed(&["up"]), Ok(Command::Up { apps: vec![] }));
        assert_eq!(parsed(&["up", "web", "api"]), Ok(Command::Up { apps: vec!["web".into(), "api".into()] }));
        assert_eq!(parsed(&["down"]), Ok(Command::Down { app: None }));
        assert_eq!(parsed(&["down", "web"]), Ok(Command::Down { app: Some("web".into()) }));
        assert_eq!(parsed(&["daemon", "/tmp/root"]), Ok(Command::Daemon { storage_root: "/tmp/root".into() }));
        assert_eq!(parsed(&["hold"]), Ok(Command::Hold { apps: vec![] }));
        assert_eq!(parsed(&["hold", "web"]), Ok(Command::Hold { apps: vec!["web".into()] }));
        assert!(parsed(&["remote"]).is_err());
        assert_eq!(parsed(&["--help"]), Ok(Command::Help));
        assert_eq!(parsed(&["-V"]), Ok(Command::Version));
    }

    #[test]
    fn names_may_contain_spaces_and_look_like_options() {
        assert_eq!(parsed(&["status", "Acme Shop"]), Ok(Command::Status { app: Some("Acme Shop".into()) }));
        assert_eq!(parsed(&["status", "-x"]), Ok(Command::Status { app: Some("-x".into()) }));
    }

    #[test]
    fn rejects_unknown_commands_and_wrong_argument_counts() {
        assert_eq!(parsed(&["bogus", "acme"]), Err("Unknown command `bogus`.".into()));
        assert_eq!(parsed(&["status", "a", "b"]), Err("Usage: appd status [app]".into()));
        assert_eq!(parsed(&["logs"]), Err("Usage: appd logs <app>".into()));
        assert_eq!(parsed(&["logs", "a", "b"]), Err("Usage: appd logs <app>".into()));
        assert_eq!(parsed(&["down", "a", "b"]), Err("Usage: appd down [app]".into()));
        assert_eq!(parsed(&["ps", "a", "b"]), Err("Usage: appd ps [app] [-a]".into()));
        assert_eq!(parsed(&["apps", "extra"]), Err("`apps` takes no arguments.".into()));
        assert!(parsed(&[]).unwrap_err().starts_with("Usage: appd <command>"));
    }
}
