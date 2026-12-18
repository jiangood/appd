//! Starting an `appd` process of our own that outlives this command: the
//! session that holds the Services `appd start` launched.

use std::fs::OpenOptions;
use std::path::Path;
use std::process::{Child, Command, Stdio};

pub fn spawn(cwd: &Path, log: &Path, arguments: &[String]) -> std::io::Result<Child> {
    let executable = std::env::current_exe()?;
    let file = OpenOptions::new().create(true).append(true).open(log)?;
    let errors = file.try_clone()?;
    let mut command = Command::new(executable);
    command.args(arguments).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::from(file)).stderr(Stdio::from(errors));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` is async-signal-safe; nothing else runs before exec.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        command.spawn()
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
        match command.spawn() {
            // A job that doesn't allow breaking away.
            Err(error) if error.raw_os_error() == Some(5) => {
                command.creation_flags(CREATE_NO_WINDOW);
                command.spawn()
            }
            other => other,
        }
    }
}
