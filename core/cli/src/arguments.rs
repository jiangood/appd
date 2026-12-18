//! The command line. A few commands with positional arguments, so it is
//! parsed by hand rather than with an argument-parsing crate.

use std::ffi::OsString;

pub const USAGE: &str = "\
Usage: appd <command>

Commands:
  projects                     List every Project
  ps [project] [-a]            List Services that are running (with -a, all)
  status <project>             Show which Services of a Project are running
  stats [project] [service…]   Show CPU and memory use of running Services
  logs <project> [service]     Print the output of the latest Run of a Project's Services
  start <project> [service…]   Start Services in the background
  stop <project> [service…]    Stop a Project's Services, or some of them
  restart <project> [service…] Restart Services
  up <project> [service…]      Run a Project's Services in the foreground until Ctrl-C
  down [project]               Stop every Service of a Project, or of all Projects

A Project or Service is matched by its name, or by letters in order:
`appd up ashop web` finds Project `acme-shop` and its Service `web`.

Options:
  -h, --help       Show this help
  -V, --version    Show the version
  -a, --all        With ps: include Services that are not running
  --no-stream      With stats: print one snapshot and exit";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Projects,
    Ps {
        project: Option<String>,
        all: bool,
    },
    Status {
        project: String,
    },
    Stats {
        project: Option<String>,
        services: Vec<String>,
        no_stream: bool,
    },
    Logs {
        project: String,
        service: Option<String>,
    },
    Start {
        project: String,
        services: Vec<String>,
    },
    Stop {
        project: String,
        services: Vec<String>,
    },
    Restart {
        project: String,
        services: Vec<String>,
    },
    Up {
        project: String,
        services: Vec<String>,
    },
    Down {
        project: Option<String>,
    },
    /// The shared core of a storage root, which the app starts when it
    /// isn't running: not for people, so not in the usage.
    Daemon {
        storage_root: String,
    },
    /// Holds the Runs a background `appd start` launched: not for people,
    /// so not in the usage.
    Hold {
        project: String,
        services: Vec<String>,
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
        "projects" if rest.is_empty() => Ok(Command::Projects),
        "projects" | "-h" | "--help" | "help" | "-V" | "--version" => Err(format!("`{command}` takes no arguments.")),
        "ps" => parse_ps(&rest),
        "status" => match rest.as_slice() {
            [project] => Ok(Command::Status { project: project.clone() }),
            _ => Err("Usage: appd status <project>".into()),
        },
        "stats" => parse_stats(&rest),
        "logs" => match rest.as_slice() {
            [project] => Ok(Command::Logs { project: project.clone(), service: None }),
            [project, service] => Ok(Command::Logs { project: project.clone(), service: Some(service.clone()) }),
            _ => Err("Usage: appd logs <project> [service]".into()),
        },
        "start" | "stop" | "restart" => parse_lifecycle(command, &rest),
        "up" => match rest.split_first() {
            Some((project, services)) => Ok(Command::Up { project: project.clone(), services: services.to_vec() }),
            None => Err("Usage: appd up <project> [service…]".into()),
        },
        "down" => match rest.as_slice() {
            [] => Ok(Command::Down { project: None }),
            [project] => Ok(Command::Down { project: Some(project.clone()) }),
            _ => Err("Usage: appd down [project]".into()),
        },
        "daemon" => match rest.as_slice() {
            [storage_root] => Ok(Command::Daemon { storage_root: storage_root.clone() }),
            _ => Err("Usage: appd daemon <storage root>".into()),
        },
        "hold" => match rest.split_first() {
            Some((project, services)) => Ok(Command::Hold { project: project.clone(), services: services.to_vec() }),
            None => Err("Usage: appd hold <project> [service…]".into()),
        },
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
        [] => Ok(Command::Ps { project: None, all }),
        [project] => Ok(Command::Ps { project: Some(project.clone()), all }),
        _ => Err("Usage: appd ps [project] [-a]".into()),
    }
}

fn parse_stats(rest: &[String]) -> Result<Command, String> {
    let mut no_stream = false;
    let mut positional = Vec::new();
    for argument in rest {
        match argument.as_str() {
            "--no-stream" => no_stream = true,
            _ => positional.push(argument.clone()),
        }
    }
    Ok(match positional.split_first() {
        Some((project, services)) => {
            Command::Stats { project: Some(project.clone()), services: services.to_vec(), no_stream }
        }
        None => Command::Stats { project: None, services: Vec::new(), no_stream },
    })
}

fn parse_lifecycle(command: &str, rest: &[String]) -> Result<Command, String> {
    let Some((project, services)) = rest.split_first() else {
        return Err(format!("Usage: appd {command} <project> [service…]"));
    };
    let services = services.to_vec();
    Ok(match command {
        "start" => Command::Start { project: project.clone(), services },
        "stop" => Command::Stop { project: project.clone(), services },
        _ => Command::Restart { project: project.clone(), services },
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
        assert_eq!(parsed(&["projects"]), Ok(Command::Projects));
        assert_eq!(parsed(&["ps"]), Ok(Command::Ps { project: None, all: false }));
        assert_eq!(parsed(&["ps", "acme", "-a"]), Ok(Command::Ps { project: Some("acme".into()), all: true }));
        assert_eq!(parsed(&["status", "acme"]), Ok(Command::Status { project: "acme".into() }));
        assert_eq!(
            parsed(&["stats", "--no-stream", "acme", "web"]),
            Ok(Command::Stats { project: Some("acme".into()), services: vec!["web".into()], no_stream: true })
        );
        assert_eq!(parsed(&["stats"]), Ok(Command::Stats { project: None, services: vec![], no_stream: false }));
        assert_eq!(parsed(&["logs", "acme"]), Ok(Command::Logs { project: "acme".into(), service: None }));
        assert_eq!(
            parsed(&["logs", "acme", "web"]),
            Ok(Command::Logs { project: "acme".into(), service: Some("web".into()) })
        );
        assert_eq!(parsed(&["start", "acme"]), Ok(Command::Start { project: "acme".into(), services: vec![] }));
        assert_eq!(
            parsed(&["stop", "acme", "web"]),
            Ok(Command::Stop { project: "acme".into(), services: vec!["web".into()] })
        );
        assert_eq!(
            parsed(&["restart", "acme", "web"]),
            Ok(Command::Restart { project: "acme".into(), services: vec!["web".into()] })
        );
        assert_eq!(parsed(&["up", "acme"]), Ok(Command::Up { project: "acme".into(), services: vec![] }));
        assert_eq!(
            parsed(&["up", "acme", "web", "api"]),
            Ok(Command::Up { project: "acme".into(), services: vec!["web".into(), "api".into()] })
        );
        assert_eq!(parsed(&["down"]), Ok(Command::Down { project: None }));
        assert_eq!(parsed(&["down", "acme"]), Ok(Command::Down { project: Some("acme".into()) }));
        assert_eq!(parsed(&["daemon", "/tmp/root"]), Ok(Command::Daemon { storage_root: "/tmp/root".into() }));
        assert_eq!(
            parsed(&["hold", "acme", "web"]),
            Ok(Command::Hold { project: "acme".into(), services: vec!["web".into()] })
        );
        assert!(parsed(&["remote"]).is_err());
        assert_eq!(parsed(&["--help"]), Ok(Command::Help));
        assert_eq!(parsed(&["-V"]), Ok(Command::Version));
    }

    #[test]
    fn names_may_contain_spaces_and_look_like_options() {
        assert_eq!(parsed(&["status", "Acme Shop"]), Ok(Command::Status { project: "Acme Shop".into() }));
        assert_eq!(parsed(&["status", "-x"]), Ok(Command::Status { project: "-x".into() }));
    }

    #[test]
    fn rejects_unknown_commands_and_wrong_argument_counts() {
        assert_eq!(parsed(&["bogus", "acme"]), Err("Unknown command `bogus`.".into()));
        assert_eq!(parsed(&["status"]), Err("Usage: appd status <project>".into()));
        assert_eq!(parsed(&["logs", "a", "b", "c"]), Err("Usage: appd logs <project> [service]".into()));
        assert_eq!(parsed(&["up"]), Err("Usage: appd up <project> [service…]".into()));
        assert_eq!(parsed(&["start"]), Err("Usage: appd start <project> [service…]".into()));
        assert_eq!(parsed(&["down", "a", "b"]), Err("Usage: appd down [project]".into()));
        assert_eq!(parsed(&["ps", "a", "b"]), Err("Usage: appd ps [project] [-a]".into()));
        assert_eq!(parsed(&["projects", "extra"]), Err("`projects` takes no arguments.".into()));
        assert!(parsed(&[]).unwrap_err().starts_with("Usage: appd <command>"));
    }
}
