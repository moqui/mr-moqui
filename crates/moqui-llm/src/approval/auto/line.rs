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
//! rights, an act on the group server, a write to a file that decides security, and rows deleted by SQL.
//!
//! A parser reads what it is sure of: quotes, several commands on a line, redirections, where a `cd` leads, and the
//! words a command may stand behind ([`THROUGH`]), whatever options those have. Where it is not sure (a substitution, a
//! here-document, a variable, a comment, a quote left open, a shell or an interpreter that gets its text otherwise) the
//! raw text is searched too for the same acts as words anywhere, comments and strings included ([`scan`]). An ask too
//! many is fine there, a miss is not. It is still no shell: what a script or an alias does is not seen, and the
//! classifier judges the line whole.

/// The words a command may stand behind: each word after one of them may begin a command, so no option of theirs needs
/// to be known.
const THROUGH: &[&str] = &[
    "env",
    "command",
    "builtin",
    "exec",
    "nohup",
    "time",
    "nice",
    "ionice",
    "setsid",
    "stdbuf",
    "timeout",
    "xargs",
    "parallel",
    "watch",
    "busybox",
    "chroot",
    "nsenter",
    "unshare",
    "strace",
    "ltrace",
    "script",
    "flock",
    "caffeinate",
    "systemd-run",
    "ssh",
    "docker",
    "podman",
    "nerdctl",
    "kubectl",
    "npx",
    "find",
    "then",
    "do",
    "else",
    "elif",
    "if",
    "while",
    "until",
    "!",
    "coproc",
    "trap",
];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish", "eval"];
/// What runs a script of its own language: the script it is given is run, not changed.
const INTERPRETERS: &[&str] = &["python", "python3", "node", "deno", "bun", "perl", "ruby", "php", "lua"];
const DELETES: &[&str] = &["rm", "rmdir", "unlink", "shred", "truncate", "srm", "rimraf", "rmtree"];
const AS_ANOTHER: &[&str] = &["sudo", "doas", "su", "pkexec", "runuser", "sudoedit"];
const HOSTING: &[&str] = &["gh", "glab", "tea"];
const SENDS: &[&str] = &["push", "publish", "deploy", "send-pack", "send-email"];
/// Programs that only read a file they are given.
const READS: &[&str] = &[
    "cat", "less", "more", "head", "tail", "grep", "egrep", "rg", "ls", "wc", "diff", "stat", "file", "echo", "printf",
    "test", "[", "cd", "pushd", "popd", "jq", "cut", "which", "du", "bat", "nl",
];
/// Commands of `git` that change no file of the tree.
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
/// Commands of the hosting programs that only read.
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

const DELETES_FILES: &str = "it deletes files";
const PUSHES: &str = "other people get what is pushed";
const OTHER_USER: &str = "it runs as another user";
const GROUP_SERVER: &str = "other people see it on the group server";

/// Why the line `text` is the user's to decide, if one of its plain forms is; `dir` is the directory it is typed in, or
/// empty.
pub(crate) fn asks(text: &str, dir: &str) -> Option<String> {
    let mut sure = true;
    sql(text)
        .or_else(|| Reader { sure: &mut sure }.line(text, dir, 0))
        .or_else(|| if sure { None } else { scan(text) })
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

/// The acts as words anywhere in `text`, as it is and with its quotes and backslashes taken off.
fn scan(text: &str) -> Option<String> {
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    let bare: String = joined.chars().filter(|ch| !matches!(ch, '\'' | '"' | '\\')).collect();
    [joined, bare].iter().find_map(|text| {
        let words: Vec<&str> = text
            .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/' | '~')))
            .filter(|word| !word.is_empty())
            .collect();
        words.iter().find_map(|word| {
            let name = name_of(word);
            let is = |names: &[&str]| names.contains(&name.as_str());
            let why = if is(DELETES) || *word == "-delete" {
                DELETES_FILES
            } else if is(AS_ANOTHER) {
                OTHER_USER
            } else if is(SENDS) {
                PUSHES
            } else if is(HOSTING) {
                GROUP_SERVER
            } else if is(&["clean"]) && words.iter().any(|other| name_of(other) == "git") {
                DELETES_FILES
            } else {
                return writes(word, "");
            };
            Some(why.to_string())
        })
    })
}

/// Why a write of the file `named`, from the directory `dir`, asks.
fn writes(named: &str, dir: &str) -> Option<String> {
    // `--out=.env` and `of=.env` name a file after the sign
    let named = named.rsplit_once('=').map_or(named, |(_, file)| file);
    if named.is_empty() || named.starts_with('-') {
        return None;
    }
    let there = if dir.is_empty() || named.starts_with(['/', '~']) {
        named.to_string()
    } else {
        format!("{dir}/{named}")
    };
    super::security_file(&there).map(|what| format!("it may change {named}, {what}"))
}

/// A program by its name alone: `/usr/bin/git` is `git`.
fn name_of(word: &str) -> String {
    word.rsplit('/').next().unwrap_or(word).to_string()
}

/// Reads a line, and says when it was not sure of one.
struct Reader<'a> {
    sure: &'a mut bool,
}

impl Reader<'_> {
    fn line(&mut self, text: &str, dir: &str, depth: usize) -> Option<String> {
        if depth > DEPTH {
            return Some("it runs commands inside commands".to_string());
        }
        let mut dir = dir.to_string();
        for words in self.commands(text) {
            if let Some(why) = self.command(&words, &dir, depth, true) {
                return Some(why);
            }
            if let [cd, to, ..] = &words[..] {
                if matches!(cd.as_str(), "cd" | "pushd") {
                    dir = if to.starts_with(['/', '~']) || dir.is_empty() {
                        to.clone()
                    } else {
                        format!("{dir}/{to}")
                    };
                }
            }
        }
        None
    }

    /// One command's words: why it asks. `through` looks behind a word of [`THROUGH`], each word after it once.
    fn command(&mut self, words: &[String], dir: &str, depth: usize, through: bool) -> Option<String> {
        // what is written by `>`
        if let Some(why) = words
            .windows(2)
            .find_map(|two| if two[0] == ">" { writes(&two[1], dir) } else { None })
        {
            return Some(why);
        }
        let assigns = |word: &String| {
            word.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            })
        };
        let start = words.iter().position(|word| !assigns(word))?;
        let (first, args) = words[start..].split_first()?;
        // an option, a number or a signal's name behind a word of THROUGH is no program
        let behind = !through && first.starts_with(|ch: char| ch.is_ascii_digit());
        if behind
            || first.starts_with('-')
            || !first.chars().any(char::is_lowercase) && first.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '.')
        {
            return None;
        }
        let program = name_of(first);
        let is = |names: &[&str]| names.contains(&program.as_str());
        if is(AS_ANOTHER) {
            return Some(OTHER_USER.to_string());
        }
        if is(DELETES) || (program == "find" && args.iter().any(|arg| arg == "-delete")) {
            return Some(DELETES_FILES.to_string());
        }
        if args.iter().any(|arg| arg.to_ascii_lowercase().contains("hookspath")) {
            return Some("it sets which hooks run".to_string());
        }
        if is(SHELLS) {
            // the commands it is given, wherever among its options; with none it reads them from somewhere else
            if !args.iter().any(|arg| !arg.starts_with('-')) {
                *self.sure = false;
            }
            return args.iter().find_map(|arg| self.line(arg, dir, depth + 1));
        }
        if is(THROUGH) {
            if !through {
                return None;
            }
            let behind = (0..args.len()).find_map(|at| {
                let inner = if args[at].contains(char::is_whitespace) {
                    self.line(&args[at], dir, depth + 1)
                } else {
                    None
                };
                inner.or_else(|| self.command(&args[at..], dir, depth, false))
            });
            // `docker push`
            let sends = args.iter().take(2).any(|arg| SENDS.contains(&arg.as_str()));
            return behind.or_else(|| sends.then(|| PUSHES.to_string()));
        }
        if is(HOSTING) {
            let reads = args.iter().take(3).any(|arg| HOSTING_READS.contains(&arg.as_str()));
            return (!reads && !args.is_empty()).then(|| GROUP_SERVER.to_string());
        }
        if program == "git" {
            return git(args, dir);
        }
        if program == "moq" {
            // `./moq git push` pushes every repository, and some tasks release
            return match args.first().map(String::as_str) {
                Some("git") => git(&args[1..], dir),
                Some(task) if task.contains("release") || SENDS.iter().any(|sends| task.contains(sends)) => {
                    Some(PUSHES.to_string())
                }
                _ => None,
            };
        }
        if is(READS) {
            return None;
        }
        // `docker push`, `npm publish`, `cargo publish`
        if args.iter().take(4).any(|arg| SENDS.contains(&arg.as_str())) {
            return Some(PUSHES.to_string());
        }
        let mut given = args;
        if is(INTERPRETERS) || matches!(program.as_str(), "source" | ".") {
            match args.iter().position(|arg| !arg.starts_with('-')) {
                // a program in an argument (`-e`, `-c`) or from the input is not read here
                Some(at) if at == 0 || args[..at].iter().all(|arg| arg.starts_with("--")) => given = &args[at + 1..],
                _ => {
                    *self.sure = false;
                    given = &[];
                }
            }
        }
        // any other program with such a file in its hands may write it
        given.iter().find_map(|arg| writes(arg, dir))
    }

    /// The commands of a line, each as its words with the quotes taken off: split where a shell begins another command. A
    /// redirection is the word `>` and the file.
    fn commands(&mut self, text: &str) -> Vec<Vec<String>> {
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
            // what these come to is not known here: the words are read on as they stand, and the raw text is searched
            let unknown = match ch {
                '\'' | '\\' => false,
                '$' | '`' => quote != Some('\''),
                '{' | '}' | '*' | '?' => quote.is_none() && out.last().is_some_and(Vec::is_empty),
                '#' => quote.is_none() && word.is_empty(),
                '<' => quote.is_none() && matches!(next, Some('<' | '(')),
                '>' => quote.is_none() && next == Some('('),
                ch => ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'),
            };
            if unknown {
                *self.sure = false;
            }
            match (quote, ch) {
                (Some('\''), '\'') | (Some('"'), '"') => quote = None,
                (Some('\''), _) => word.push(ch),
                (_, '\\') => {
                    // an escaped character is itself, and an escaped line end is nothing
                    if let Some(next) = next.filter(|next| *next != '\n' && *next != '\r') {
                        word.push(next);
                    } else {
                        *self.sure = false;
                    }
                    at += 1;
                }
                (Some(_), _) => word.push(ch),
                (None, '\'' | '"') => {
                    quote = Some(ch);
                    open = true;
                }
                (None, ';' | '|' | '&' | '\n' | '\r' | '(' | ')' | '`') => {
                    // `2>&1` and `&>` are no new command
                    let sends = out
                        .last()
                        .and_then(|words| words.last())
                        .is_some_and(|last| last == ">");
                    if ch == '&' && next == Some('>') {
                        end(&mut word, &mut open, &mut out, false);
                        word.push('>');
                        end(&mut word, &mut open, &mut out, false);
                        at += 1;
                    } else if ch != '&' || !sends || !word.is_empty() {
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
        if quote.is_some() {
            *self.sure = false;
        }
        end(&mut word, &mut open, &mut out, false);
        // a group's braces are no words of its commands
        for words in &mut out {
            words.retain(|word| word != "{" && word != "}");
        }
        out.retain(|words| !words.is_empty());
        out
    }
}

/// `git` with `args`, the options before its command left out.
fn git(args: &[String], dir: &str) -> Option<String> {
    let mut args = args;
    while let Some(first) = args.first().filter(|arg| arg.starts_with('-')) {
        let takes = matches!(
            first.as_str(),
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--exec-path"
                | "--config-env"
                | "--super-prefix"
        );
        args = args.get(if takes { 2 } else { 1 }..).unwrap_or_default();
    }
    let (first, rest) = args.split_first()?;
    match first.as_str() {
        sends if SENDS.contains(&sends) => Some(PUSHES.to_string()),
        "clean" | "rm" => Some(DELETES_FILES.to_string()),
        // `git subtree push`, `git lfs push`
        "subtree" | "lfs" | "svn" if rest.iter().any(|arg| SENDS.contains(&arg.as_str())) => Some(PUSHES.to_string()),
        read if GIT_READS.contains(&read) => None,
        _ => rest.iter().find_map(|arg| writes(arg, dir)),
    }
}
