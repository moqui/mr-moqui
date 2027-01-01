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
//! The plain forms of a command line that always ask in Auto-approve ([`super`]): a push, a deletion, work thrown away,
//! another user's rights, what the machine runs by itself, an act on the group server, a write to a file that decides
//! security, and rows deleted by SQL.
//!
//! [`shell`](super::shell) reads the line into its commands. A command is understood only when its program has a row in
//! [`PROGRAMS`] and each of its options is in that row: then it asks or not by what the row says it does. Any other
//! program or option is not understood, and the text of that command is searched for the same acts as words anywhere
//! ([`scan`]); the whole line is, when what it gets comes from elsewhere on the line (a variable, a pipe). So a new way to
//! hide an act needs no line here. An ask too many is fine there, a miss is not. It is still no shell: what a script or
//! an alias made before does is not seen, and the classifier judges the line whole with the same list.

use super::shell::{self, Command, Word};

/// What a program of [`PROGRAMS`] does with what it is given.
#[derive(Clone, Copy)]
enum Does {
    /// It only reads: no option in its row writes a file or runs anything.
    Reads,
    /// It may write each file it is given.
    Writes,
    /// It only reads, but for the files these options name.
    WritesBy(&'static [&'static str]),
    /// It runs the command behind its options and this many words more.
    Runs(usize),
    /// It runs the words behind it as a line of the shell.
    RunsLine,
    /// It runs the line its `-c` gives, or the script it is given.
    Shell,
    /// It runs the script it is given.
    Script,
    /// It always asks.
    Asks(&'static str),
    Sed,
    Awk,
    Find,
    Git,
    Moq,
    Hosting,
    /// It asks but for these words, which only read.
    But(&'static [&'static str], &'static str),
}

/// A program the rules understand.
struct Program {
    names: &'static [&'static str],
    /// The letters of its options, `*` for any option at all.
    flags: &'static str,
    /// Those that take a value.
    takes: &'static str,
    /// Its long options, with a `=` at the end for one that takes a value.
    long: &'static [&'static str],
    does: Does,
}

const fn row(
    names: &'static [&'static str],
    flags: &'static str,
    takes: &'static str,
    long: &'static [&'static str],
    does: Does,
) -> Program {
    Program {
        names,
        flags,
        takes,
        long,
        does,
    }
}

const DELETES_FILES: &str = "it deletes files";
const DISCARDS: &str = "it throws away work that is not committed";
const PUSHES: &str = "other people get what is pushed";
const OTHER_USER: &str = "it runs as another user";
const GROUP_SERVER: &str = "other people see it on the group server";
const BY_ITSELF: &str = "it changes what this machine runs by itself";

const DELETES: &[&str] = &["rm", "rmdir", "unlink", "shred", "truncate", "srm", "rimraf", "rmtree"];
const AS_ANOTHER: &[&str] = &["sudo", "doas", "su", "pkexec", "runuser", "sudoedit"];
const HOSTING: &[&str] = &["gh", "glab", "tea"];
const SENDS: &[&str] = &["push", "publish", "deploy", "send-pack", "send-email"];
/// Git's commands that move a branch or HEAD to other commits: in a main tree (a worktree's are free before a line is read)
/// they change what is committed at its head, whose AGENTS.md the agents follow, so they ask as `land` does. A new commit
/// of the tree's own (`commit`, `revert`) is judged, and a new branch at HEAD moves nothing.
const MOVES_HEAD: &[&str] = &["merge", "cherry-pick", "rebase", "update-ref", "am"];
const MOVES: &str = "it moves a branch or HEAD of a main tree, whose committed AGENTS.md the agents follow";
const MACHINE: &[&str] = &["crontab", "systemctl"];

const PROGRAMS: &[Program] = &[
    row(
        &[
            "cat",
            "head",
            "tail",
            "grep",
            "egrep",
            "fgrep",
            "ls",
            "wc",
            "diff",
            "stat",
            "echo",
            "test",
            "[",
            "[[",
            "cd",
            "pushd",
            "popd",
            "pwd",
            "jq",
            "cut",
            "which",
            "type",
            "du",
            "df",
            "nl",
            "tac",
            "tr",
            "true",
            "false",
            ":",
            "basename",
            "dirname",
            "realpath",
            "readlink",
            "cmp",
            "comm",
            "paste",
            "join",
            "column",
            "fold",
            "od",
            "strings",
            "md5sum",
            "sha256sum",
            "cksum",
            "ps",
            "pgrep",
            "free",
            "uname",
            "whoami",
            "id",
            "date",
            "sleep",
            "seq",
            "wait",
            "set",
            "shift",
            "exit",
            "return",
            "break",
            "continue",
            "for",
            "done",
            "fi",
        ],
        "*",
        "",
        &[],
        Does::Reads,
    ),
    row(&["printf"], "", "", &[], Does::Reads),
    row(&["less", "more"], "EFGINQRSXeginrs", "", &[], Does::Reads),
    row(
        &["rg"],
        "FHILNPSUacilnopqsuvwx.0",
        "ABCEMTegjmrt",
        &[
            "files",
            "hidden",
            "no-ignore",
            "json",
            "stats",
            "color=",
            "glob=",
            "type=",
            "count",
            "ignore-case",
            "line-number",
            "fixed-strings",
            "word-regexp",
            "files-with-matches",
            "no-heading",
            "multiline",
            "max-count=",
            "context=",
            "version",
            "help",
        ],
        Does::Reads,
    ),
    row(
        &["sort"],
        "CMRVbcdfghimnrsuz",
        "STkot",
        &[
            "reverse",
            "unique",
            "numeric-sort",
            "output=",
            "key=",
            "field-separator=",
        ],
        Does::WritesBy(&["o", "output"]),
    ),
    row(
        &["xmllint"],
        "",
        "o",
        &[
            "noout", "format", "nonet", "xpath=", "schema=", "relaxng=", "encode=", "output=", "xinclude", "valid",
            "huge", "recover", "version",
        ],
        Does::WritesBy(&["o", "output"]),
    ),
    row(
        &["sed"],
        "Enrsuz",
        "e",
        &["quiet", "silent", "regexp-extended", "expression=", "in-place"],
        Does::Sed,
    ),
    row(&["awk", "gawk", "mawk"], "", "Fv", &[], Does::Awk),
    row(&["find"], "", "", &[], Does::Find),
    row(
        &["cp", "mv", "ln", "touch", "mkdir", "tee", "uniq"],
        "HLPTacdfilnprsuvR",
        "St",
        &[
            "parents",
            "recursive",
            "force",
            "no-clobber",
            "verbose",
            "append",
            "symbolic",
            "target-directory=",
        ],
        Does::Writes,
    ),
    row(
        &["chmod", "chown"],
        "RXcfrstvwx",
        "",
        &["recursive", "verbose"],
        Does::Writes,
    ),
    row(&["env"], "i0", "u", &["ignore-environment", "unset="], Does::Runs(0)),
    row(&["nohup", "setsid", "builtin"], "", "", &[], Does::Runs(0)),
    row(&["command", "exec", "time"], "p", "", &[], Does::Runs(0)),
    row(&["nice"], "", "n", &["adjustment="], Does::Runs(0)),
    row(&["ionice"], "t", "cn", &["class=", "classdata="], Does::Runs(0)),
    row(&["stdbuf"], "", "eio", &["input=", "output=", "error="], Does::Runs(0)),
    row(
        &["timeout"],
        "v",
        "ks",
        &["signal=", "kill-after=", "foreground", "preserve-status", "verbose"],
        Does::Runs(1),
    ),
    row(
        &["xargs"],
        "0prtx",
        "EILPadns",
        &[
            "null",
            "no-run-if-empty",
            "max-args=",
            "max-procs=",
            "delimiter=",
            "verbose",
        ],
        Does::Runs(0),
    ),
    row(
        &["then", "do", "else", "elif", "if", "while", "until", "!"],
        "",
        "",
        &[],
        Does::Runs(0),
    ),
    row(
        &["watch"],
        "bcdegtx",
        "n",
        &["interval=", "differences", "no-title"],
        Does::RunsLine,
    ),
    row(&["eval"], "", "", &[], Does::RunsLine),
    row(
        &["sh", "bash", "zsh", "dash", "ksh", "fish"],
        "eilnuvx",
        "c",
        &["norc", "noprofile", "login"],
        Does::Shell,
    ),
    row(&["source", "."], "", "", &[], Does::Script),
    row(
        &["python", "python3"],
        "BEIOVsu",
        "",
        &["version", "help"],
        Does::Script,
    ),
    row(&["node"], "v", "", &["version", "help", "check", "test"], Does::Script),
    row(
        &["deno", "bun", "perl", "ruby", "php", "lua"],
        "v",
        "",
        &["version", "help"],
        Does::Script,
    ),
    row(DELETES, "*", "", &[], Does::Asks(DELETES_FILES)),
    row(AS_ANOTHER, "*", "", &[], Does::Asks(OTHER_USER)),
    row(&["crontab"], "*", "", &[], Does::But(&["-l"], BY_ITSELF)),
    row(
        &["systemctl"],
        "*",
        "",
        &[],
        Does::But(
            &[
                "status",
                "show",
                "cat",
                "list-units",
                "list-timers",
                "list-unit-files",
                "is-active",
                "is-enabled",
                "is-failed",
            ],
            BY_ITSELF,
        ),
    ),
    row(HOSTING, "*", "", &[], Does::Hosting),
    row(
        &["git"],
        "PpC",
        "C",
        &["no-pager", "git-dir=", "work-tree=", "version", "help"],
        Does::Git,
    ),
    row(&["moq"], "*", "", &[], Does::Moq),
];

/// The commands of `git` that change nothing but the repository's own record, with the options they are understood with.
const GIT: &[Program] = &[
    row(
        &["commit"],
        "Saenpqsv",
        "CFmtc",
        &[
            "all",
            "amend",
            "no-edit",
            "no-verify",
            "signoff",
            "allow-empty",
            "dry-run",
            "quiet",
            "only",
            "message=",
            "file=",
            "author=",
            "date=",
            "fixup=",
        ],
        Does::Reads,
    ),
    row(
        &[
            "status",
            "diff",
            "log",
            "show",
            "blame",
            "shortlog",
            "ls-files",
            "rev-parse",
            "describe",
            "add",
            "rev-list",
        ],
        "0123456789ACDMNRSabcfhimopqrstuvwz",
        "GLSUn",
        &[
            "all",
            "author=",
            "branch",
            "cached",
            "check",
            "decorate",
            "diff-filter=",
            "first-parent",
            "follow",
            "format=",
            "graph",
            "grep=",
            "ignored",
            "max-count=",
            "merges",
            "name-only",
            "name-status",
            "no-color",
            "no-merges",
            "no-patch",
            "numstat",
            "oneline",
            "others",
            "patch",
            "porcelain",
            "pretty=",
            "reverse",
            "short",
            "since=",
            "staged",
            "stat",
            "shortstat",
            "until=",
            "update",
            "verify",
            "word-diff",
            "abbrev-ref",
            "show-toplevel",
            "color",
            "exclude-standard",
            "count",
            "tags",
        ],
        Does::Reads,
    ),
    row(
        &["grep"],
        "EFGHILPWachilnopqvw",
        "ABCefm",
        &[
            "cached",
            "untracked",
            "line-number",
            "ignore-case",
            "count",
            "name-only",
            "and",
            "or",
            "not",
        ],
        Does::Reads,
    ),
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
    "version",
];

/// The tasks of `moq` that delete, release or load into production, and the old names of some. The table of `moq` names
/// each task here or in [`MOQ_TASKS`]: a test holds the two to it.
pub(super) const MOQ_ASKS: &[(&str, &str)] = &[
    ("load-production", "it loads data with the production conf"),
    ("load-seed", "it loads data with the production conf"),
    ("load-seed-initial", "it loads data with the production conf"),
    ("load-save", "it deletes the instance's data first"),
    ("reload-save", "it deletes the instance's data first"),
    ("clean-db", "it deletes the instance's data"),
    ("clean-dev", "it deletes the instance's data"),
    ("clean-all", "it deletes the instance's data and what was built"),
    ("clean-log", DELETES_FILES),
    ("clean-js", DELETES_FILES),
    ("clean", DELETES_FILES),
    ("clean-desktop", DELETES_FILES),
    ("clean-mobile", DELETES_FILES),
    ("tidy-cargo", DELETES_FILES),
    ("release-version", "it makes a release"),
    ("release-tag", "it makes a release"),
    (
        "release-archives",
        "it makes a release's downloads, the Android app signed with the release key",
    ),
    (
        "release-known-issues",
        "it writes what a project's public issues say into a file of the release",
    ),
    (
        "signing",
        "it writes the settings that release builds are signed by, and may make the key",
    ),
    ("trust-dev-cert", "it changes which certificates this machine trusts"),
    (
        "import-rehearsal",
        "it reads another database with the credentials its settings name",
    ),
    (
        "gate",
        "it copies production data, with the account tokens in it, and runs each of its jobs",
    ),
    ("old-writers", "it runs the prior release's binary it is given"),
    ("one-build", "it runs the command it is given"),
    (
        "test-limits",
        "it may serve test users with known passwords on this machine's own network address",
    ),
];
pub(super) const MOQ_TASKS: &[&str] = &[
    "build",
    "reuse-build",
    "run",
    "run-production",
    "load",
    "test",
    "test-client",
    "test-load",
    "test-apps",
    "test-framework",
    "test-baseline",
    "test-all",
    "test-clients",
    "update-app-locks",
    "deny-apps",
    "accept",
    "accept-all",
    "autodoc",
    "save-db",
    "build-js",
    "verify-js",
    "add-js",
    "update-js",
    "outdated-js",
    "audit-js",
    "fonts-download",
    "opensearch-download",
    "opensearch-start",
    "opensearch-stop",
    "chromium-download",
    "git",
    "git-status",
    "git-pull",
    "component-get",
    "component-depends",
    "component-create",
    "component-zip",
    "source-archive",
    "archive",
    "desktop",
    "android",
    "release-audit",
    "release-test",
    "mirror-sets",
    "sbom",
    "advisories",
    "compat-check",
    "completion",
    "help",
];

/// How deep a command in a command is looked into.
const DEPTH: usize = 4;

/// How a command that does not ask was read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    /// It is understood, and the words it is given are a message: nothing else on the line gets them.
    Message,
    Understood,
    /// It is not understood: its own text is searched.
    Unknown,
    /// Nor is what it gets, which comes from elsewhere on the line: the whole line is searched.
    Open,
    /// It runs a program that it gets from elsewhere.
    Input,
}

/// Why the line `text` is the user's to decide, if one of its plain forms is; `dir` is the directory it is typed in, or
/// empty.
pub(crate) fn asks(text: &str, dir: &str) -> Option<String> {
    line(text, dir, 0).err()
}

/// Why a line asks, or whether it needs what is around it to be understood.
fn line(text: &str, dir: &str, depth: usize) -> Result<bool, String> {
    if depth > DEPTH {
        return Err("it runs commands inside commands".to_string());
    }
    let Some(commands) = shell::read(text) else {
        scan(text, "")?;
        return Ok(text.contains(['$', '`']));
    };
    let named =
        |command: &Command, names: &[&str]| command.words.iter().any(|word| names.contains(&name_of(&word.text)));
    let downloads = commands.iter().any(|command| named(command, &["curl", "wget"]));
    let mut dir = dir.to_string();
    let mut reads = Vec::new();
    for command in &commands {
        let mut read = understand(&command.words, command, &dir, depth)?;
        for file in &command.into {
            writes(&file.text, &dir)?;
            if file.open && read == Read::Understood {
                read = Read::Unknown;
            }
        }
        if read == Read::Input && downloads {
            return Err("it runs what it downloads".to_string());
        }
        if !matches!(read, Read::Message | Read::Understood) {
            search(command)?;
            if command.piped || command.words.iter().chain(&command.into).any(|word| word.open) {
                read = Read::Open;
            }
        }
        reads.push(read);
        if let [cd, to, ..] = &command.words[..] {
            if matches!(cd.text.as_str(), "cd" | "pushd") {
                dir = if to.text.starts_with(['/', '~']) || dir.is_empty() {
                    to.text.clone()
                } else {
                    format!("{dir}/{}", to.text)
                };
            }
        }
    }
    let open = reads.iter().any(|read| matches!(read, Read::Open | Read::Input));
    if open {
        for (command, read) in commands.iter().zip(&reads) {
            if *read != Read::Message {
                search(command)?;
            }
        }
    }
    Ok(open)
}

/// Search the text of a command, and what it is given as input.
fn search(command: &Command) -> Result<(), String> {
    // the program itself is run, not changed
    let program = command.words.iter().find(|word| !assigns(&word.text));
    scan(&command.raw, program.map_or("", |word| &word.text))?;
    command.input.as_deref().map_or(Ok(()), |input| scan(input, ""))
}

/// The acts as words anywhere in `text`, as it is and with its quotes and backslashes taken off.
fn scan(text: &str, program: &str) -> Result<(), String> {
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    let bare: String = joined.chars().filter(|ch| !matches!(ch, '\'' | '"' | '\\')).collect();
    for text in [joined, bare] {
        let of = |more: &'static [char]| {
            text.split(move |ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '-' || more.contains(&ch)))
                .filter(|word| !word.is_empty())
        };
        let words: Vec<&str> = of(&[]).collect();
        sql(&words)?;
        let two = |first: &str, seconds: &[&str]| {
            words
                .iter()
                .position(|word| *word == first)
                .is_some_and(|at| words[at..].iter().any(|word| seconds.contains(word)))
        };
        for (at, word) in words.iter().enumerate() {
            let is = |names: &[&str]| names.contains(word);
            let code = ["rmsync", "rmdirsync", "unlinksync", "removedirs"]
                .contains(&word.to_ascii_lowercase().as_str())
                || (*word == "remove" && at > 0 && words[at - 1] == "os");
            let why = if is(DELETES) || code || *word == "-delete" {
                DELETES_FILES
            } else if is(AS_ANOTHER) {
                OTHER_USER
            } else if is(SENDS) {
                PUSHES
            } else if is(HOSTING) {
                GROUP_SERVER
            } else if is(MACHINE) {
                BY_ITSELF
            } else {
                continue;
            };
            return Err(why.to_string());
        }
        if two("git", &["clean"]) {
            return Err(DELETES_FILES.to_string());
        }
        if two("reset", &["--hard"]) || two("stash", &["drop", "clear"]) {
            return Err(DISCARDS.to_string());
        }
        if text.to_ascii_lowercase().contains("hookspath") {
            return Err("it sets which hooks run".to_string());
        }
        for word in of(&['.', '/', '~']).filter(|word| *word != program) {
            writes(word, "")?;
        }
    }
    Ok(())
}

/// Rows or tables deleted by SQL among `words`.
fn sql(words: &[&str]) -> Result<(), String> {
    let is = |word: &str, names: &[&str]| names.iter().any(|name| word.eq_ignore_ascii_case(name));
    let deletes = words.windows(2).any(|two| {
        (is(two[0], &["delete"]) && is(two[1], &["from"]))
            || (is(two[0], &["drop"]) && is(two[1], &["table", "database", "schema", "index", "view"]))
            || (is(two[0], &["truncate"]) && is(two[1], &["table"]))
    });
    if deletes {
        return Err("it deletes rows or tables".to_string());
    }
    Ok(())
}

/// Why a write of the file `named`, from the directory `dir`, asks.
fn writes(named: &str, dir: &str) -> Result<(), String> {
    // `--out=.env` and `of=.env` name a file after the sign
    let named = named.rsplit_once('=').map_or(named, |(_, file)| file);
    if named.is_empty() || named.starts_with('-') {
        return Ok(());
    }
    let there = if dir.is_empty() || named.starts_with(['/', '~']) {
        named.to_string()
    } else {
        format!("{dir}/{named}")
    };
    super::security_file(&there).map_or(Ok(()), |what| Err(format!("it may change {named}, {what}")))
}

/// The last part of a path: `/usr/bin/git` is `git`.
fn name_of(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The program a command's first word is, by its name alone or from a folder of the system's own (`./cat` may be
/// anything). `moq` is the repository's.
fn program_of(word: &Word) -> Option<&'static Program> {
    if word.open {
        return None;
    }
    let name = name_of(&word.text);
    let folder = word.text[..word.text.len() - name.len()].trim_end_matches('/');
    let known = folder.is_empty() || ["/bin", "/usr/bin", "/usr/local/bin", "/sbin", "/usr/sbin"].contains(&folder);
    (known || name == "moq")
        .then(|| PROGRAMS.iter().find(|row| row.names.contains(&name)))
        .flatten()
}

fn assigns(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
            && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

/// Whether `word` sets a variable by which another program finds what it runs or loads (`PAGER`, `GIT_EDITOR`, `PATH`), but
/// for a pager that only shows.
fn names_program(word: &str) -> bool {
    const PARTS: &[&str] = &[
        "PAGER",
        "EDITOR",
        "VISUAL",
        "BROWSER",
        "ASKPASS",
        "COMMAND",
        "SHELL",
        "PATH",
        "PRELOAD",
        "LIBRARIES",
        "LESSOPEN",
        "LESSCLOSE",
        "STARTUP",
        "OPTIONS",
        "WRAPPER",
        "RUSTC",
        "LINKER",
    ];
    const WHOLE: &[&str] = &[
        "ENV",
        "BASH_ENV",
        "GIT_SSH",
        "GIT_EXTERNAL_DIFF",
        "PERL5OPT",
        "RUBYOPT",
        "IFS",
    ];
    let Some((name, value)) = word.split_once('=') else {
        return false;
    };
    let name = name.to_ascii_uppercase();
    if name.ends_with("PAGER") && ["", "cat", "less", "more"].contains(&value) {
        return false;
    }
    WHOLE.contains(&name.as_str()) || PARTS.iter().any(|part| name.contains(part))
}

/// The options and the other words of a command.
struct Given<'a> {
    options: Vec<(String, Option<&'a Word>, &'a str)>,
    rest: &'a [Word],
    /// Words between the options, where a program allows that.
    more: Vec<&'a Word>,
}

impl<'a> Given<'a> {
    /// Read `args` by the options of `row`; `None` when one is not in it. With `first`, the options end at the first other
    /// word.
    fn read(row: &Program, args: &'a [Word], first: bool) -> Option<Self> {
        let mut given = Self {
            options: Vec::new(),
            rest: &[],
            more: Vec::new(),
        };
        let mut at = 0;
        while let Some(word) = args.get(at) {
            // it may come to an option, or to several words
            if word.open && word.text.starts_with(['$', '`', '*', '?', '[', '{']) && !first {
                return None;
            }
            let text = word.text.as_str();
            if text == "--" {
                given.rest = &args[at + 1..];
                return Some(given);
            }
            at += 1;
            if let Some(long) = text.strip_prefix("--") {
                let (name, value) = long
                    .split_once('=')
                    .map_or((long, None), |(name, value)| (name, Some(value)));
                let takes = row.long.iter().any(|known| known.strip_suffix('=') == Some(name));
                if word.open && value.is_none() || !takes && !row.long.contains(&name) {
                    return None;
                }
                let next = if takes && value.is_none() { args.get(at) } else { None };
                at += usize::from(next.is_some());
                given.options.push((name.to_string(), next, value.unwrap_or_default()));
            } else if text.len() > 1 && text.starts_with('-') {
                for (from, letter) in text.char_indices().skip(1) {
                    if row.takes.contains(letter) {
                        let value = &text[from + letter.len_utf8()..];
                        let next = if value.is_empty() { args.get(at) } else { None };
                        at += usize::from(next.is_some());
                        given.options.push((letter.to_string(), next, value));
                        break;
                    }
                    if !row.flags.contains(letter) {
                        return None;
                    }
                    given.options.push((letter.to_string(), None, ""));
                }
            } else if first {
                given.rest = &args[at - 1..];
                return Some(given);
            } else {
                given.more.push(word);
            }
        }
        Some(given)
    }

    fn has(&self, names: &[&str]) -> bool {
        self.options.iter().any(|(name, _, _)| names.contains(&name.as_str()))
    }

    /// The values of the options `names`, and whether one is not known.
    fn values(&self, names: &[&str]) -> (Vec<&'a str>, bool) {
        let found = || {
            self.options
                .iter()
                .filter(|(name, _, _)| names.contains(&name.as_str()))
        };
        let open = found().any(|(_, next, _)| next.is_some_and(|word| word.open));
        (
            found()
                .map(|(_, next, value)| next.map_or(*value, |word| &word.text))
                .collect(),
            open,
        )
    }

    fn words(&self) -> impl Iterator<Item = &'a Word> + '_ {
        self.more.iter().copied().chain(self.rest)
    }
}

/// Why the command of `words` asks, or how it was read. `command` is the one of the line it is in.
fn understand(words: &[Word], command: &Command, dir: &str, depth: usize) -> Result<Read, String> {
    let start = words.iter().take_while(|word| assigns(&word.text)).count();
    let Some((first, args)) = words[start..].split_first() else {
        // set for the commands after it, of which one may run what it names
        let runs = words.iter().any(|word| names_program(&word.text));
        return Ok(if runs { Read::Unknown } else { Read::Understood });
    };
    let plain = |word: &Word| {
        let value = word.text.split_once('=').map_or("", |(_, value)| value);
        !word.open && value.chars().all(char::is_alphanumeric) && !names_program(&word.text)
    };
    let Some(row) = program_of(first) else {
        return Ok(Read::Unknown);
    };
    let set = &words[..start];
    Ok(match run(row, args, command, dir, depth)? {
        Read::Understood if !set.iter().all(plain) => Read::Unknown,
        Read::Message if set.iter().any(|word| names_program(&word.text)) => Read::Unknown,
        read => read,
    })
}

fn run(row: &Program, args: &[Word], command: &Command, dir: &str, depth: usize) -> Result<Read, String> {
    let first = matches!(
        row.does,
        Does::Runs(_) | Does::RunsLine | Does::Shell | Does::Script | Does::Git
    );
    let program = row.names[0];
    let any = || args.iter().map(|word| word.text.as_str());
    match row.does {
        Does::Asks(why) => return Err(why.to_string()),
        Does::But(reads, why) => {
            return if any()
                .find(|arg| reads.contains(arg) || !arg.starts_with('-'))
                .is_some_and(|arg| reads.contains(&arg))
            {
                Ok(Read::Understood)
            } else {
                Err(why.to_string())
            }
        }
        Does::Hosting => return hosting(args),
        Does::Moq => return moq(args, dir),
        Does::Find => return find(args, command, dir, depth),
        Does::Reads if row.flags == "*" => return Ok(Read::Understood),
        // its options are its own, after its first word too
        Does::Sed if any().any(|arg| arg.starts_with("-i")) => {
            let rest: Vec<Word> = args.iter().filter(|arg| !arg.text.starts_with("-i")).cloned().collect();
            return Given::read(row, &rest, false).map_or(Ok(Read::Unknown), |given| sed(&given, true, dir));
        }
        _ => {}
    }
    let Some(given) = Given::read(row, args, first) else {
        // a shell after a `|` reads what it runs, whatever options it has
        let input = matches!(row.does, Does::Shell) && command.piped;
        return Ok(if input { Read::Input } else { Read::Unknown });
    };
    match row.does {
        Does::Writes => {
            for word in args {
                writes(&word.text, dir)?;
            }
            for (_, _, value) in &given.options {
                writes(value, dir)?;
            }
            Ok(if args.iter().any(|word| word.open) {
                Read::Unknown
            } else {
                Read::Understood
            })
        }
        Does::WritesBy(options) => {
            let (files, open) = given.values(options);
            for file in files {
                writes(file, dir)?;
            }
            Ok(if open { Read::Unknown } else { Read::Understood })
        }
        Does::Sed => sed(&given, given.has(&["in-place"]), dir),
        Does::Awk => {
            // a program of its own may run and write too
            let Some(script) = given.words().next() else {
                return Ok(Read::Unknown);
            };
            let acts = script.open || script.text.contains(['>', '|', '@']);
            let acts = acts
                || ["system", "getline", "close"]
                    .iter()
                    .any(|word| script.text.contains(word));
            Ok(if acts { Read::Unknown } else { Read::Understood })
        }
        Does::Runs(skip) => {
            let mut inner: Vec<Word> = given.rest.get(skip..).unwrap_or_default().to_vec();
            if program == "xargs" {
                let (marks, _) = given.values(&["I"]);
                for word in &mut inner {
                    word.open |= marks.iter().any(|mark| !mark.is_empty() && word.text.contains(mark));
                }
                inner.push(Word {
                    text: "$".to_string(),
                    open: true,
                });
            }
            understand(&inner, command, dir, depth)
        }
        Does::RunsLine => {
            if given.rest.iter().any(|word| word.open) {
                return Ok(Read::Input);
            }
            let text: Vec<&str> = given.rest.iter().map(|word| word.text.as_str()).collect();
            Ok(if line(&text.join(" "), dir, depth + 1)? {
                Read::Open
            } else {
                Read::Understood
            })
        }
        Does::Shell => {
            let (lines, open) = given.values(&["c"]);
            if open {
                return Ok(Read::Input);
            }
            if !lines.is_empty() {
                let mut read = Read::Understood;
                for text in lines {
                    if line(text, dir, depth + 1)? {
                        read = Read::Open;
                    }
                }
                // the words behind are the line's `$0` and on
                return Ok(if given.rest.is_empty() { read } else { Read::Open });
            }
            script(&given, command, dir, depth, true)
        }
        Does::Script => {
            let tells = given.has(&["version", "help", "V", "v"]) && given.rest.is_empty();
            if tells {
                return Ok(Read::Understood);
            }
            script(&given, command, dir, depth, false)
        }
        Does::Git => git(&given, args, dir),
        _ => Ok(Read::Understood),
    }
}

/// A script run with what is behind it. Its name and its words may say what it does.
fn script(given: &Given<'_>, command: &Command, dir: &str, depth: usize, shell: bool) -> Result<Read, String> {
    let Some((file, args)) = given.rest.split_first() else {
        return match &command.input {
            Some(text) if shell => Ok(if line(text, dir, depth + 1)? {
                Read::Open
            } else {
                Read::Understood
            }),
            _ => Ok(Read::Input),
        };
    };
    if file.open || file.text == "-" {
        return Ok(Read::Input);
    }
    scan(name_of(&file.text), name_of(&file.text))?;
    for arg in args {
        scan(&arg.text, "")?;
        writes(&arg.text, dir)?;
    }
    Ok(if args.iter().any(|arg| arg.open) {
        Read::Unknown
    } else {
        Read::Understood
    })
}

/// `sed`, which only reads when its script does and it changes no file `in_place`.
fn sed(given: &Given<'_>, in_place: bool, dir: &str) -> Result<Read, String> {
    let (mut scripts, mut open) = given.values(&["e", "expression"]);
    let mut words = given.words();
    if scripts.is_empty() {
        let Some(script) = words.next() else {
            return Ok(Read::Unknown);
        };
        scripts.push(&script.text);
        open |= script.open && script.text.contains(['$', '`']);
    }
    if in_place {
        for file in words {
            writes(&file.text, dir)?;
            open |= file.open;
        }
    }
    let plain = scripts.iter().all(|script| plain_sed(script));
    Ok(if plain && !open {
        Read::Understood
    } else {
        Read::Unknown
    })
}

/// Whether a script of `sed` only prints, deletes or replaces lines: its `w`, `e` and `r` write, run and read others.
fn plain_sed(script: &str) -> bool {
    let chars: Vec<char> = script.chars().collect();
    let mut at = 0;
    // past the text up to the next `end` that is not escaped
    let past = |at: &mut usize, end: char| {
        while let Some(ch) = chars.get(*at) {
            *at += 1;
            match ch {
                '\\' => *at += 1,
                ch if *ch == end => return true,
                _ => {}
            }
        }
        false
    };
    while let Some(ch) = chars.get(at).copied() {
        at += 1;
        match ch {
            // what selects the lines, and what ends a command
            ch if ch.is_ascii_digit()
                || ch.is_whitespace()
                || matches!(ch, ',' | '$' | '!' | ';' | '{' | '}' | '+') => {}
            '/' => {
                if !past(&mut at, '/') {
                    return false;
                }
            }
            'p' | 'd' | 'q' | '=' | 'n' | 'N' | 'P' | 'D' | 'h' | 'H' | 'g' | 'G' | 'x' | 'l' => {}
            's' | 'y' => {
                let Some(end) = chars.get(at).copied() else {
                    return false;
                };
                at += 1;
                if !past(&mut at, end) || !past(&mut at, end) {
                    return false;
                }
                while chars
                    .get(at)
                    .is_some_and(|ch| matches!(ch, 'g' | 'p' | 'i' | 'I') || ch.is_ascii_digit())
                {
                    at += 1;
                }
                // any other flag is a command of its own or a file
                if chars.get(at).is_some_and(|ch| !matches!(ch, ';' | '}' | ' ' | '\n')) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// `find`, by what it does with the files it finds.
fn find(args: &[Word], command: &Command, dir: &str, depth: usize) -> Result<Read, String> {
    const TESTS: &[&str] = &[
        "-name",
        "-iname",
        "-path",
        "-ipath",
        "-type",
        "-size",
        "-mtime",
        "-mmin",
        "-newer",
        "-maxdepth",
        "-mindepth",
        "-regex",
        "-user",
        "-printf",
    ];
    const ALONE: &[&str] = &[
        "-print", "-print0", "-prune", "-not", "-o", "-a", "-or", "-and", "-empty", "-ls", "-follow", "-L", "-H", "-P",
        "-quit", "-xdev", "!", "(", ")", ",",
    ];
    let mut read = Read::Understood;
    let mut at = 0;
    while let Some(word) = args.get(at) {
        at += 1;
        let text = word.text.as_str();
        match text {
            "-delete" => return Err(DELETES_FILES.to_string()),
            "-exec" | "-execdir" | "-ok" | "-okdir" => {
                let end = args[at..]
                    .iter()
                    .position(|word| matches!(word.text.as_str(), ";" | "+"))
                    .map_or(args.len(), |end| at + end);
                let mut inner = args[at..end].to_vec();
                for word in &mut inner {
                    word.open |= word.text.contains("{}");
                }
                if understand(&inner, command, dir, depth)? != Read::Understood {
                    read = Read::Unknown;
                }
                at = end + 1;
            }
            text if TESTS.contains(&text) => at += 1,
            text if ALONE.contains(&text) => {}
            text if text.starts_with('-') || word.open => read = Read::Unknown,
            _ => {}
        }
    }
    Ok(read)
}

fn hosting(args: &[Word]) -> Result<Read, String> {
    let mut words = args;
    while let Some(first) = words
        .first()
        .filter(|word| matches!(word.text.as_str(), "-R" | "--repo"))
    {
        let _ = first;
        words = words.get(2..).unwrap_or_default();
    }
    let reads = |at: usize| {
        words
            .get(at)
            .is_some_and(|word| HOSTING_READS.contains(&word.text.as_str()))
    };
    if words.is_empty() || reads(0) || reads(1) {
        Ok(Read::Understood)
    } else {
        Err(GROUP_SERVER.to_string())
    }
}

/// `git`, with the options before its command read; `all` are its words as they stand.
fn git(given: &Given<'_>, all: &[Word], dir: &str) -> Result<Read, String> {
    if all
        .iter()
        .any(|word| word.text.to_ascii_lowercase().contains("hookspath"))
    {
        return Err("it sets which hooks run".to_string());
    }
    let Some((sub, args)) = given.rest.split_first() else {
        return Ok(Read::Understood);
    };
    if sub.open {
        return Ok(Read::Unknown);
    }
    let has = |names: &[&str]| args.iter().any(|arg| names.contains(&arg.text.as_str()));
    let lost = || Err(DISCARDS.to_string());
    let open = args.iter().any(|arg| arg.open);
    match sub.text.as_str() {
        sends if SENDS.contains(&sends) => Err(PUSHES.to_string()),
        "clean" | "rm" => Err(DELETES_FILES.to_string()),
        "reset" if has(&["--hard", "--merge", "--keep"]) => lost(),
        "switch" if has(&["-f", "--force", "--discard-changes"]) => lost(),
        moves if MOVES_HEAD.contains(&moves) => Err(MOVES.to_string()),
        "switch" => {
            let named = args.iter().filter(|arg| !arg.text.starts_with('-')).count();
            if has(&["-c", "-C", "--create", "--force-create"]) && named == 1 {
                Ok(if open { Read::Unknown } else { Read::Understood })
            } else {
                Err(MOVES.to_string())
            }
        }
        // to another commit; with none, or HEAD, or only paths after `--`, it unstages
        "reset"
            if has(&["--soft", "--mixed"])
                || args
                    .iter()
                    .take_while(|arg| arg.text != "--")
                    .any(|arg| !arg.text.starts_with('-') && arg.text != "HEAD") =>
        {
            Err(MOVES.to_string())
        }
        "restore" if !has(&["--staged", "-S"]) || has(&["--worktree", "-W"]) => lost(),
        "stash" if has(&["drop", "clear"]) => lost(),
        "checkout" => {
            let makes = has(&["-b", "-B", "--orphan"]);
            let named: Vec<&str> = args
                .iter()
                .map(|arg| arg.text.as_str())
                .filter(|arg| !arg.starts_with('-'))
                .collect();
            // a file has an ending of letters, a branch or a tag none
            let file = |name: &&str| {
                *name == "." || name.ends_with('/') || {
                    let end = name_of(name).rsplit_once('.').map_or("", |(_, end)| end);
                    end.starts_with(|ch: char| ch.is_ascii_alphabetic())
                }
            };
            for name in &named {
                writes(name, dir)?;
            }
            if has(&["--", "-f", "--force", "--theirs", "--ours"])
                || (!makes && (named.len() > 1 || named.iter().any(file)))
            {
                return lost();
            }
            // a branch, a tag or a commit: HEAD moves there; a new branch at HEAD moves nothing
            if !named.is_empty() && !(makes && named.len() == 1) {
                return Err(MOVES.to_string());
            }
            Ok(if open { Read::Unknown } else { Read::Understood })
        }
        "reset" | "restore" | "stash" if !open => Ok(Read::Understood),
        "config" if !open && has(&["--get", "--get-all", "--list", "-l"]) => Ok(Read::Understood),
        name => {
            let Some(row) = GIT.iter().find(|row| row.names.contains(&name)) else {
                return Ok(Read::Unknown);
            };
            Ok(match Given::read(row, args, false) {
                None => Read::Unknown,
                Some(_) if name == "commit" => Read::Message,
                Some(_) => Read::Understood,
            })
        }
    }
}

/// A task of `moq`, found as `moq` finds it: by its name, else by the start of each part of it.
fn moq(args: &[Word], dir: &str) -> Result<Read, String> {
    let Some((task, args)) = args.split_first() else {
        return Ok(Read::Understood);
    };
    if task.open {
        return Ok(Read::Unknown);
    }
    let want = task_name(&task.text);
    let asks = || MOQ_ASKS.iter().map(|(name, _)| *name);
    let exact = MOQ_TASKS.iter().copied().chain(asks()).find(|name| *name == want);
    let fits = |name: &str| {
        let (want, have): (Vec<&str>, Vec<&str>) = (want.split('-').collect(), name.split('-').collect());
        want.len() <= have.len() && want.iter().zip(&have).all(|(want, have)| have.starts_with(want))
    };
    let helps = args
        .first()
        .is_some_and(|arg| matches!(arg.text.as_str(), "-h" | "--help"));
    let why = MOQ_ASKS
        .iter()
        .find(|(name, _)| exact.map_or_else(|| fits(name), |exact| exact == *name));
    if let Some((_, why)) = why.filter(|_| !helps) {
        return Err((*why).to_string());
    }
    let found = exact.or_else(|| MOQ_TASKS.iter().copied().find(|name| fits(name)));
    match found {
        None => Ok(Read::Unknown),
        Some("git") => {
            let row = PROGRAMS.iter().find(|row| row.names.contains(&"git"));
            match row.and_then(|row| Given::read(row, args, true)) {
                Some(given) => git(&given, args, dir),
                None => Ok(Read::Unknown),
            }
        }
        // it hands its words to the server's own commands, SQL among them
        Some("run" | "run-production") => Ok(Read::Unknown),
        Some(_) => {
            for arg in args {
                writes(&arg.text, dir)?;
            }
            Ok(Read::Understood)
        }
    }
}

/// A task's name as `moq` reads it: `cleanDb` and `clean_db` are `clean-db`.
fn task_name(text: &str) -> String {
    let mut name = String::new();
    let mixed = text.contains(|ch: char| ch.is_ascii_lowercase());
    for ch in text.chars() {
        if mixed && ch.is_ascii_uppercase() && !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        name.push(if ch == '_' { '-' } else { ch.to_ascii_lowercase() });
    }
    name
}
