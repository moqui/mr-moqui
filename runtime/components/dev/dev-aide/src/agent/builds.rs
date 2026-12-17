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

//! What `container` makes of a build: whether a command line is one, the errors in what it printed, and what to do when a crate
//! is not there.

use std::path::Path;

/// The programs that build.
const BUILDERS: [&str; 3] = ["cargo", "rustc", "cargo-clippy"];
/// Words that may stand before a program, which is then the next one.
const BEFORE: [&str; 9] = ["!", "{", "if", "then", "else", "elif", "while", "until", "do"];
/// Programs that run the one named behind their options, whatever those are.
const RUNNERS: [&str; 13] = [
    "time", "timeout", "env", "nice", "ionice", "exec", "command", "nohup", "setsid", "stdbuf", "xargs", "chrt",
    "taskset",
];
/// The most lines of one error.
const ERROR_LINES: usize = 60;
/// The last lines, which say how many errors there are.
const LAST_LINES: usize = 4;

/// Whether `command`, a line of a shell, runs cargo or rustc itself: one of them is the program of one of its commands, or a
/// word behind one of [`RUNNERS`]. One that
/// a script runs is not seen. A word too many only gives a command the limits of a build.
pub(super) fn builds(command: &str) -> bool {
    command.split(['\n', ';', '&', '|', '(', ')', '`']).any(|part| {
        let assigns = |word: &str| word.split_once('=').is_some_and(|(name, _)| is_name(name));
        let mut words = part
            .split_whitespace()
            .skip_while(|word| BEFORE.contains(word) || assigns(word))
            .filter_map(|word| word.trim_matches(['"', '\'']).rsplit('/').next());
        match words.next() {
            Some(program) if RUNNERS.contains(&program) => words.any(|word| BUILDERS.contains(&word)),
            program => program.is_some_and(|program| BUILDERS.contains(&program)),
        }
    })
}

/// Whether `name` may be a variable of a shell's.
fn is_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The errors in what cargo printed, the first first, as far as they come to `most` characters, and its last lines: each
/// error of rustc or clippy whole, and what each test that failed printed. `None` when there are none.
pub(super) fn errors_of(output: &str, most: usize) -> Option<String> {
    let lines: Vec<&str> = output.lines().collect();
    let mut blocks: Vec<String> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let of_a_test = line.starts_with("---- ") && line.ends_with(" ----");
        if !(of_a_test || line.starts_with("error:") || line.starts_with("error[")) {
            at += 1;
            continue;
        }
        let ends = |line: &str| {
            if of_a_test {
                line.starts_with("---- ") || line == "failures:"
            } else {
                line.trim().is_empty()
            }
        };
        let rest = &lines[at + 1..];
        let length = 1 + rest.iter().position(|line| ends(line)).unwrap_or(rest.len());
        let block = &lines[at..at + length];
        let mut text = block[..length.min(ERROR_LINES)].join("\n").trim_end().to_string();
        if length > ERROR_LINES {
            text.push_str(&format!("\n… ({} more lines)", length - ERROR_LINES));
        }
        // a crate is compiled for its library and again for its tests, with the same errors
        if !blocks.contains(&text) {
            blocks.push(text);
        }
        at += length;
    }
    if blocks.is_empty() {
        return None;
    }
    let last = lines[lines.len().saturating_sub(LAST_LINES)..].join("\n");
    let mut room = most.saturating_sub(last.chars().count());
    let (mut text, all) = (String::new(), blocks.len());
    for (count, block) in blocks.into_iter().enumerate() {
        let length = block.chars().count() + 2;
        if length > room {
            if count == 0 {
                text.extend(block.chars().take(room));
                text.push('\n');
            }
            text.push_str(&format!("… ({} more errors)\n\n", all - count.max(1)));
            break;
        }
        room -= length;
        text.push_str(&block);
        text.push_str("\n\n");
    }
    text.push_str(&last);
    Some(text)
}

/// `output` without the lines in which cargo says what it compiles, some hundreds in a first build.
pub(super) fn without_progress(output: &str) -> String {
    let progress = |line: &&str| {
        let word = line.strip_prefix("  ").map(|line| line.trim_start().split(' ').next());
        matches!(word, Some(Some("Compiling" | "Checking" | "Fresh" | "Blocking")))
    };
    let left: Vec<&str> = output.lines().filter(|line| !progress(line)).collect();
    left.join("\n")
}

/// What to do when cargo did not find a crate, from what it printed; `None` when it did. `main` is the main tree that was built,
/// and `worktree` the session's of it. cargo is started in the main tree: it reads the `.cargo/config.toml` of the folder it
/// starts in, where an agent may have named a program for the user to run.
pub(super) fn missing_crate(output: &str, main: &Path, worktree: Option<&Path>) -> Option<String> {
    const SAYS: [&str; 5] = [
        "offline mode (via `--offline`)",
        "--offline was specified",
        "you are in the offline mode",
        "failed to unpack package",
        "failed to download",
    ];
    if !SAYS.iter().any(|said| output.contains(said)) {
        return None;
    }
    let quoted = |path: &Path| crate::local_run::quoted(&path.display().to_string());
    let manifest = worktree.map(|worktree| format!(" --manifest-path {}", quoted(&worktree.join("Cargo.toml"))));
    Some(format!(
        "A crate that this build needs is not on this machine, and the container has no network. Nothing in the container gets \
         it: ask the user to run `cd {} && cargo fetch{}`, or run it with terminal, which asks them. Run it there and not in \
         the worktree, whose .cargo/config.toml may name a program. Then run this again.",
        quoted(main),
        manifest.unwrap_or_default()
    ))
}

#[cfg(test)]
#[path = "builds_tests.rs"]
mod tests;
