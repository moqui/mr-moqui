/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! A helper process started: the real program ([`CommandSpawn`]) with a scrubbed environment in a process group of its
//! own, or a test's fake over in-memory pipes (moqui-mesh's and moqui-media's `fake`).

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

/// The server's environment the helper keeps (and every `LC_*`): nothing else reaches it, so no secret of the server's
/// environment does.
pub const KEPT_ENV: [&str; 4] = ["PATH", "HOME", "LANG", "RUST_LOG"];

/// A helper process as it runs: its pipes and a handle to end it.
pub struct HelperProcess {
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub child: Box<dyn HelperChild>,
}

/// The handle of a running helper.
pub trait HelperChild: Send {
    /// Its exit, when it has ended: `Some(code)`, `Some(None)` for one ended by a signal; `None` while it runs.
    fn try_exit(&mut self) -> Option<Option<i32>>;
    /// Ends it now.
    fn kill(&mut self);
    /// Its process id, for a layer that reads the process's own figures (the media layer's resident memory on a system
    /// that does not enforce its limit); none for a fake.
    fn id(&self) -> Option<u32> {
        None
    }
}

/// Starts a helper: the real program ([`CommandSpawn`]), or a test's fake.
pub trait Spawn: Send + Sync {
    /// Starts it with `args`.
    ///
    /// # Errors
    ///
    /// The program could not be started (`NotFound` when it is not installed).
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess>;
    /// The program, for the log (`moqui-gpl-helper`).
    fn program(&self) -> String;
}

/// The program the operator installed, found on the `PATH` or by its path: a program alone, never a command line (no
/// arguments are read from it).
#[derive(Clone, Debug)]
pub struct CommandSpawn {
    pub program: String,
    /// What it is given in its environment beside the server's own [`KEPT_ENV`].
    pub env: Vec<(String, std::path::PathBuf)>,
}

struct ProcessChild(std::process::Child);

impl HelperChild for ProcessChild {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        match self.0.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) => None,
            // nothing more is known of it: as ended
            Err(_) => Some(None),
        }
    }

    /// Its whole process group (it leads one of its own, `process_group(0)`), so nothing it started outlives it. The
    /// group is signalled only while the child is not reaped: once reaped its pid, and so its group id, may be another
    /// process's.
    fn kill(&mut self) {
        #[cfg(unix)]
        if matches!(self.0.try_wait(), Ok(None)) {
            // The child was found not reaped just now, and nothing else reaps it (the `Child` is ours alone):
            // running, or a zombie, its pid stays reserved, so its group is still its own, never another's.
            if let Some(pid) = i32::try_from(self.0.id())
                .ok()
                .filter(|pid| *pid > 1)
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }

    fn id(&self) -> Option<u32> {
        Some(self.0.id())
    }
}

impl Spawn for CommandSpawn {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        let mut command = Command::new(&self.program);
        // the server's environment is not the helper's: only the path, home, locale and log filter
        command.env_clear();
        for (name, value) in std::env::vars_os() {
            let kept = name
                .to_str()
                .is_some_and(|name| KEPT_ENV.contains(&name) || name.starts_with("LC_"));
            if kept {
                command.env(name, value);
            }
        }
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // its own process group: a terminal's interrupt reaches the server, which closes the helper's input itself
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("the helper's pipes were not opened"));
        };
        let stderr = child
            .stderr
            .take()
            .map(|stderr| Box::new(stderr) as Box<dyn Read + Send>);
        Ok(HelperProcess {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr,
            child: Box::new(ProcessChild(child)),
        })
    }

    fn program(&self) -> String {
        self.program.clone()
    }
}
