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
//! The plain forms of a command line that always ask in Auto-approve ([`super`]): a push, a deletion, another user's
//! rights, an act on the group server, a write to a file that decides security, and rows deleted by SQL. Quotes, several
//! commands on a line, a command in another (`sh -c`, `$(...)`) and the usual words before one (`env`, `nohup`) are
//! seen through. It is no shell: what a script, a variable or an alias does is not seen, and the classifier judges the
//! line whole.

/// The words a command may stand behind.
const BEFORE: &[&str] = &[
    "env", "command", "builtin", "exec", "nohup", "time", "nice", "ionice", "setsid", "stdbuf", "timeout", "xargs",
    "then", "do", "else", "!", "if", "while",
];
/// Programs that only read a file they are given.
const READS: &[&str] = &[
    "cat", "less", "more", "head", "tail", "grep", "egrep", "rg", "ls", "wc", "diff", "stat", "file", "cd", "echo",
    "printf", "test", "[", "xmllint", "jq", "sort", "uniq", "cut", "which", "du", "tree", "bat", "nl",
];
/// Commands of `git` that change no file in the tree that was not given by the repository's own history asked for.
const GIT_READS: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "blame",
    "grep",
    "ls-files",
    "add",
    "commit",
    "branch",
    "fetch",
    "rev-parse",
    "describe",
    "remote",
];
/// Commands of the hosting programs (`gh`, `glab`, `tea`) that only read.
const HOSTING_READS: &[&str] = &[
    "view",
    "list",
    "ls",
    "status",
    "diff",
    "checks",
    "browse",
    "help",
    "--help",
    "--version",
];
/// How deep a command in a command is looked into.
const DEPTH: usize = 4;

/// Why the line `text` is the user's to decide, if one of its plain forms is.
pub(crate) fn asks(text: &str) -> Option<String> {
    asks_at(text, 0)
}

fn asks_at(text: &str, depth: usize) -> Option<String> {
    if depth > DEPTH {
        return Some("it runs commands inside commands".to_string());
    }
    if let Some(why) = sql(text) {
        return Some(why);
    }
    commands(text).iter().find_map(|words| command(words, depth))
}

/// Rows deleted by SQL on the line, whichever program gets it.
fn sql(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let pair = |first: &str, seconds: &[&str]| {
        words
            .windows(2)
            .any(|two| two[0] == first && seconds.contains(&two[1].as_str()))
    };
    let deletes = pair("delete", &["from"])
        || pair("drop", &["table", "database", "schema", "index", "view"])
        || pair("truncate", &["table"]);
    deletes.then(|| "it deletes rows or tables".to_string())
}

/// One command's words: why it asks.
fn command(words: &[String], depth: usize) -> Option<String> {
    let mut rest = words;
    while let Some(first) = rest.first() {
        let assigns = first.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        });
        let before = BEFORE.contains(&name_of(first).as_str());
        if !assigns && !before {
            break;
        }
        rest = &rest[1..];
        // the options and the number of the word before (`timeout 10`, `nice -n 5`), not the command's
        while before
            && rest.first().is_some_and(|word| {
                word.starts_with('-') || word.chars().all(|ch| ch.is_ascii_digit() || ".smh".contains(ch))
            })
        {
            rest = &rest[1..];
        }
    }
    let (first, args) = rest.split_first()?;
    let program = name_of(first);
    let has = |word: &str| args.iter().any(|arg| arg == word);
    // what it writes by `>`, and a file it is given to change
    let into = |words: &[String]| {
        words.windows(2).find_map(|two| {
            (two[0] == ">")
                .then(|| super::security_file(&two[1]).map(|what| format!("it writes {}, {what}", two[1])))
                .flatten()
        })
    };
    if let Some(why) = into(words) {
        return Some(why);
    }
    match program.as_str() {
        "sudo" | "doas" | "su" | "pkexec" | "runuser" => return Some("it runs as another user".to_string()),
        "rm" | "rmdir" | "unlink" | "shred" | "truncate" => return Some("it deletes files".to_string()),
        "find" if has("-delete") || has("-exec") || has("-execdir") || has("-ok") => {
            let at = args.iter().position(|arg| arg.starts_with("-exec") || arg == "-ok");
            if has("-delete") {
                return Some("it deletes files".to_string());
            }
            return at.and_then(|at| command(&args[at + 1..], depth + 1));
        }
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => {
            let at = args.iter().position(|arg| arg.starts_with('-') && arg.contains('c'));
            return at
                .and_then(|at| args.get(at + 1))
                .and_then(|inner| asks_at(inner, depth + 1));
        }
        "eval" => return asks_at(&args.join(" "), depth + 1),
        "gh" | "glab" | "tea" => {
            return (!args.iter().take(3).any(|arg| HOSTING_READS.contains(&arg.as_str())) && !args.is_empty())
                .then(|| "other people see it on the group server".to_string())
        }
        // `./moq git push` pushes every repository
        "moq" if args.first().is_some_and(|arg| arg == "git") => return git(&args[1..]),
        "git" => return git(args),
        _ => {}
    }
    if READS.contains(&program.as_str()) {
        return None;
    }
    // any other program with such a file in its hands may write it
    args.iter()
        .find_map(|arg| super::security_file(arg).map(|what| format!("it may change {arg}, {what}")))
}

/// `git` with `args`, the options before its command left out.
fn git(args: &[String]) -> Option<String> {
    let mut args = args;
    while let Some(first) = args.first().filter(|arg| arg.starts_with('-')) {
        let takes = matches!(
            first.as_str(),
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace"
        );
        args = args.get(if takes { 2 } else { 1 }..).unwrap_or_default();
    }
    let (first, rest) = args.split_first()?;
    match first.as_str() {
        "push" | "send-pack" | "send-email" => Some("other people get what is pushed".to_string()),
        "clean" | "rm" => Some("it deletes files".to_string()),
        read if GIT_READS.contains(&read) => None,
        _ => rest
            .iter()
            .find_map(|arg| super::security_file(arg).map(|what| format!("it may change {arg}, {what}"))),
    }
}

/// A program by its name alone: `/usr/bin/git` is `git`.
fn name_of(word: &str) -> String {
    word.rsplit('/').next().unwrap_or(word).to_string()
}

/// The commands of a line, each as its words with the quotes taken off: split where a shell begins another command, in
/// `$(...)` and backticks too. A redirection is the word `>` and the file.
fn commands(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    let (mut word, mut open, mut quote) = (String::new(), false, None::<char>);
    let mut at = 0;
    // end the word, and with `split` the command
    let end = |word: &mut String, open: &mut bool, out: &mut Vec<Vec<String>>, split: bool| {
        if *open || !word.is_empty() {
            if let Some(words) = out.last_mut() {
                words.push(std::mem::take(word));
            }
        }
        *open = false;
        if split {
            out.push(Vec::new());
        }
    };
    while at < chars.len() {
        let (ch, next) = (chars[at], chars.get(at + 1).copied());
        match (quote, ch) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => word.push(ch),
            (_, '\\') => {
                // an escaped character is itself, and an escaped line end is nothing
                if let Some(next) = next.filter(|next| *next != '\n' && *next != '\r') {
                    word.push(next);
                }
                at += 1;
            }
            // a command in a command, also in double quotes
            (_, '$') if next == Some('(') => {
                end(&mut word, &mut open, &mut out, true);
                quote = None;
                at += 1;
            }
            (_, '`') => {
                end(&mut word, &mut open, &mut out, true);
                quote = None;
            }
            (Some(_), _) => word.push(ch),
            (None, '\'' | '"') => {
                quote = Some(ch);
                open = true;
            }
            (None, ';' | '|' | '&' | '\n' | '\r' | '(' | ')' | '{' | '}') => {
                // `2>&1` and `&>` are no new command
                let joins = ch == '&'
                    && (next == Some('>')
                        || out
                            .last()
                            .is_some_and(|words| words.last().is_some_and(|last| last == ">"))
                            && word.is_empty());
                if joins {
                    at += 1;
                    if next == Some('>') {
                        end(&mut word, &mut open, &mut out, false);
                        word.push('>');
                        end(&mut word, &mut open, &mut out, false);
                    }
                } else {
                    end(&mut word, &mut open, &mut out, true);
                }
            }
            (None, '>') => {
                // the number of what is sent (`2>`) is no word
                if word.chars().all(|ch| ch.is_ascii_digit()) {
                    word.clear();
                }
                end(&mut word, &mut open, &mut out, false);
                if next == Some('>') || next == Some('|') {
                    at += 1;
                }
                word.push('>');
                end(&mut word, &mut open, &mut out, false);
            }
            (None, '<') => end(&mut word, &mut open, &mut out, false),
            (None, ch) if ch.is_whitespace() => end(&mut word, &mut open, &mut out, false),
            (None, _) => word.push(ch),
        }
        at += 1;
    }
    end(&mut word, &mut open, &mut out, false);
    out.retain(|words| !words.is_empty());
    out
}
