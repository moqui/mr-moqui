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

//! The programs the release tools run (git, cargo, cargo-deny, the toolchain's version commands), each one's output
//! and status kept so a check that cannot run says why instead of stopping the audit.

use std::path::Path;
use std::process::{Command, Stdio};

/// What a program wrote and how it ended.
#[derive(Debug, Default)]
pub struct Output {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// The output as an error message: stderr, else stdout, its last lines.
    pub fn error_text(&self) -> String {
        let text = if self.stderr.trim().is_empty() {
            &self.stdout
        } else {
            &self.stderr
        };
        let lines: Vec<&str> = text.trim().lines().collect();
        let start = lines.len().saturating_sub(6);
        let tail = lines[start..].join("\n");
        match self.code {
            Some(code) if tail.is_empty() => format!("exit {code}"),
            Some(code) => format!("exit {code}: {tail}"),
            None => tail,
        }
    }
}

/// Runs a program in a directory. A program that cannot start is an error naming it.
pub fn run(dir: &Path, program: &str, args: &[&str]) -> Result<Output, String> {
    run_env(dir, program, args, &[])
}

/// As [`run`], with environment variables added.
pub fn run_env(dir: &Path, program: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output, String> {
    let mut command = Command::new(program);
    command.args(args).current_dir(dir).stdin(Stdio::null());
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command
        .output()
        .map_err(|e| format!("{program} could not start: {e}"))?;
    Ok(Output {
        ok: output.status.success(),
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// git in a repository, with no pager and no prompt; stdout when it succeeds, else its error.
pub fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["--no-pager", "-C"];
    let dir = repo.to_string_lossy();
    all.push(&dir);
    all.extend_from_slice(args);
    let out = run_env(repo, "git", &all, &[("GIT_TERMINAL_PROMPT", "0")])?;
    if out.ok {
        Ok(out.stdout)
    } else {
        Err(format!("git {}: {}", args.join(" "), out.error_text()))
    }
}

/// The first line of a program's version output, run in a directory (where rust-toolchain.toml picks rustc's), or
/// None when it is not there.
pub fn tool_version(dir: &Path, program: &str, args: &[&str]) -> Option<String> {
    let out = run(dir, program, args).ok()?;
    if !out.ok {
        return None;
    }
    out.stdout
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
}
