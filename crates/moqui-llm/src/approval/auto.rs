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
//! Auto-approve ([`super::mode::Mode::Auto`], docs/ai/Assist.md): what is done with each write in place of asking the
//! user. First the rules here, in code and before any model: the agent's policy and the user's authority hold as in
//! every mode, some acts always ask, and all the rest is judged by a classifier ([`judge`]), which approves, asks or
//! denies. Nothing is approved by being unknown: a tool with no line in [`ACTS`] is judged.
//!
//! It is a convenience, not a security boundary (docs/security/Attack-Surface-AI.md). What is always asked for is a
//! list kept in one place, this file: the tools and their acts ([`ACTS`]), the services and screens whichever tool reaches
//! them ([`OWN_SERVICES`], [`OWN_SCREENS`]), the files and rows that decide security ([`FILES`], [`DATA`]), and the plain
//! forms of a command line that do the same ([`line`]). A command line can hide what it does, so
//! those are only the plain forms, and the classifier has the same list as its own rule to answer ask.

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::load_feed::{data_rows, DataRow};
use moqui_core::entity::EntityFacade;
use serde_json::{json, Value as Json};

use self::typed::Line;
use super::{ActPlace, ApprovalRequest, TargetKind};

pub(crate) mod denied;
pub mod judge;
pub(crate) mod line;
pub(crate) mod ready;
pub mod results;
mod shell;
pub mod shown;
pub mod typed;

#[cfg(test)]
mod tests;

/// What is done with an act before any model is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// The user decides, whatever the classifier would say: why, for the card.
    Ask(String),
    /// It needs no judging: why, for the record.
    Free(&'static str),
    /// The classifier decides.
    Judge,
}

/// What a line of [`ACTS`] says.
enum Do {
    Ask(&'static str),
    Judge,
}

/// The tools' acts, the first line that fits: the tool, the `action` of its arguments (`*` is any) and what is done. A
/// tool with no line is judged, and so is each act with one that says so, once nothing below asks for it.
const ACTS: &[(&str, &str, Do)] = &[
    (
        "terminal",
        "open",
        Do::Ask("it opens a shell, which your own page does when you approve it"),
    ),
    ("terminal", "end", Do::Ask("it ends a session and the program in it")),
    ("terminal", "*", Do::Judge),
    ("hosting", "*", Do::Ask("other people see it on the group server")),
    ("vcs", "push", Do::Ask("other people get what is pushed")),
    ("vcs", "publish", Do::Ask("other people get what is pushed")),
    ("vcs", "commit", Do::Judge),
    (
        "vcs",
        "land",
        Do::Ask("it lands in the main tree, which this server runs"),
    ),
    ("vcs", "worktree", Do::Judge),
    ("vcs", "merge_main", Do::Judge),
    ("propose_edit", "*", Do::Judge),
    ("try_service", "*", Do::Judge),
    ("run_tool", "*", Do::Judge),
    ("screen", "*", Do::Judge),
    ("write_ui", "*", Do::Judge),
    ("present", "*", Do::Ask("the people in the call see it")),
    ("present_plan", "*", Do::Ask("a plan is yours to approve")),
    ("remember", "*", Do::Ask("only you say what is remembered")),
    ("save_skill", "*", Do::Ask("only you say which skills are kept")),
    ("set_field", "*", Do::Ask("a value the AI wrote is saved only by you")),
];

/// The files that decide security, steer agents or run on this machine or in CI: the ends of their paths, the folders on
/// the way, and what they are. Compared in lower case with a `/` before the path and after it.
const FILES: &[(&[&str], &[&str], &str)] = &[
    (&["conf.xml"], &["/conf/"], "the server's configuration"),
    (
        &[".env", ".pem", ".key", "/id_rsa", "/id_ed25519"],
        &["/.env", "/.ssh/", "/.git/"],
        "keys or the environment",
    ),
    (
        &["/agents.md", "/claude.md", "/.mcp.json"],
        &[
            "/prompt/",
            "/.agents/",
            "/.claude/",
            "/.codex/",
            "/.cursor/",
            "/moqui-llm/src/approval/",
        ],
        STEERS,
    ),
    (
        &["/moq", "/build.rs"],
        &["/scripts/", "/.cargo/", "/.githooks/", "/.husky/", "/hooks/"],
        "what runs on this machine",
    ),
    (&["/authors.md"], &[], "the contributor agreement"),
    (
        &["/.gitattributes"],
        &[],
        "how git takes the repository's files: its filters, and which are generated",
    ),
    (
        &["/ci.xml", "/.gitlab-ci.yml", "/jenkinsfile", "/.woodpecker.yml"],
        &[
            "/.github/",
            "/.gitlab/",
            "/.gitea/",
            "/.forgejo/",
            "/.circleci/",
            "/.woodpecker/",
        ],
        "what CI runs",
    ),
];

/// The entities whose rows decide security, by a part of their name in lower case: permissions and artifact groups, agent
/// definitions, tool policies and approval settings, the models and keys of both, and an organization's Constitution.
const DATA: &[&str] = &[
    "moqui.security.",
    "moqui.agent.",
    "moqui.llm.",
    "artifactgroup",
    "artifactauthz",
    "artifacttarpit",
    "userpermission",
    "usergroup",
    "useraccount",
    "agentdefinition",
    "agenttoolpolic",
    "agenttoolexposure",
    "agentremote",
    "agenttrigger",
    "llmendpoint",
    "llmmodel",
    "llmfeaturebinding",
    "llmapiclient",
    "llmquota",
    // an organization's Constitution, which its agents follow: Mantle's services for it, and the kind of its content
    "constitutionservices",
    "pcntconstitution",
];

/// The framework's and the development tools' own services, which act on the server itself: each asks, one added later
/// too, but for what only reads ([`READ_VERBS`]) and the few that are ordinary work ([`JUDGED_SERVICES`]).
const OWN_SERVICES: &str = "org.moqui.";
const READ_VERBS: &[&str] = &[
    "get", "find", "list", "count", "search", "compare", "explain", "plan", "classify", "wait",
];
const JUDGED_SERVICES: &[&str] = &[
    "org.moqui.impl.basicservices.",
    "org.moqui.impl.expressionservices.",
    "org.moqui.devaide.boardservices.",
    "org.moqui.devaide.hempservices.",
];

/// The server's own screens (Tools, System, Dev AIDE): a save on one asks, as its services do. Its generic ones change any
/// entity, run SQL and load data.
const OWN_SCREENS: &[&str] = &[
    "component://tools/",
    "component://dev-aide/",
    "component://webroot/",
    "/apps/tools/",
    "/apps/system/",
    "/apps/dev/",
];

/// What a service of any component does by its verb or its noun.
const REMOVES: &[&str] = &["purge", "clean", "truncate", "wipe", "drop", "archive"];
const SENDS: &[&str] = &["push", "publish", "deploy", "import", "load"];
const ACTS_ON: &[&str] = &["sql", "terminal"];

/// What a service of any component does that others feel, by the words of its verb (`authorizeAndCapture`,
/// `calculateAndPost`) or by its noun: messages, money, what is published, and who may do what.
const FELT_VERBS: &[(&[&str], &str)] = &[
    (
        &["send", "resend", "notify", "remind", "invite"],
        "other people get what it sends",
    ),
    (
        &[
            "capture",
            "authorize",
            "charge",
            "refund",
            "pay",
            "unpay",
            "void",
            "settle",
            "disburse",
            "deposit",
        ],
        "it moves money",
    ),
    (
        &["release", "publish", "post", "unpost", "repost"],
        "it releases, publishes or posts",
    ),
    (&["grant", "revoke"], "it changes what decides who may do what"),
];
const FELT_NOUNS: &[(&[&str], &str)] = &[
    (&["paymentrun", "paymentgateway", "payrollrun"], "it moves money"),
    (
        &[
            "permission",
            "password",
            "credential",
            "authentic",
            "authfactor",
            "accesstoken",
            "apikey",
            "loginkey",
            "sshkey",
            "sshaccess",
            "userlogin",
            "signin",
        ],
        "it changes what decides who may do what",
    ),
];
/// A word of a screen tool's name that says others are invited or told by it, as `event_create` and `event_move` do.
const FELT_TOOL_WORD: &str = "event";
/// The first word of a verb that only looks, whatever its noun.
const LOOKS: &[&str] = &[
    "get", "find", "list", "count", "search", "check", "preview", "validate", "compare", "view",
];

/// The keys that only move in what is on the screen: no line is run and nothing is typed.
const MOVES: &[&str] = &[
    "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "pgup", "pgdn", "esc", "escape", "tab", "btab",
    "s-tab",
];

/// What is done with `request` of `tool` (the tool itself, not `run_tool`). A tool's own acts are in [`ACTS`]; what any
/// tool does by a service, a screen or a file goes by that one, whichever tool it is. Where it takes effect comes first: in the
/// session's own worktree nothing is live, whatever file it is but one that steers an agent, which later agents of the
/// conversation read there; and the code of a changed worktree that this machine would run is judged, unless its tool knows
/// why the user decides.
pub fn act_of(tool: &str, request: &ApprovalRequest) -> Act {
    if request.place == ActPlace::Worktree {
        if let Some(why) = steers_agents(&request.args) {
            return Act::Ask(why);
        }
        return Act::Free("it stays in this conversation's own worktree, which is not live");
    }
    let args = &request.args;
    let action = args["action"].as_str().unwrap_or_default();
    if let Some(why) = request.asks.clone().filter(|why| !why.is_empty()) {
        return Act::Ask(why);
    }
    if request.always_asks {
        return Act::Ask("it deletes files".to_string());
    }
    if request.place == ActPlace::WorktreeHost {
        return Act::Judge;
    }
    if request.target_kind == TargetKind::Plan {
        return Act::Ask("a plan is yours to approve".to_string());
    }
    let row = ACTS
        .iter()
        .find(|(name, act, _)| *name == tool && (*act == "*" || *act == action));
    if let Some((_, _, Do::Ask(why))) = row {
        return Act::Ask((*why).to_string());
    }
    let found = match (tool, request.target_kind) {
        ("terminal", _) => {
            if moves_only(args) {
                return Act::Free("these keys run nothing");
            }
            typed_asks(args, request.facts["session"]["directory"].as_str().unwrap_or_default())
        }
        (_, TargetKind::File) => files_ask(args),
        (_, TargetKind::Service) => service_asks(&request.target_name, args).or_else(|| named_in(args)),
        (_, TargetKind::ScreenTool) => screen_tool_asks(request),
        // the files of a commit are there already, and their changes were asked for as they were made; one that steers an
        // agent is committed where the agents follow it
        ("vcs", _) => steers_agents(args),
        // a canvas's write is a screen's, whatever kind it asks as; any other tool's goes by what its arguments name
        _ => screen_asks(&request.target_name, args, &request.facts),
    };
    // what nobody sees in it is the user's to look at, whatever a model makes of the rest
    let args = super::without_kept_bom(args, &request.snapshot);
    let hidden = || match super::hidden_in(&json!([args, request.target_name])).count() {
        0 => None,
        count => Some(super::hidden_said(count)),
    };
    found.or_else(hidden).map_or(Act::Judge, Act::Ask)
}

/// Whether the arguments are a `send` that only moves on the screen ([`MOVES`]): no text, and at least one key.
pub fn moves_only(args: &Json) -> bool {
    let keys = typed::keys_of(args);
    args["action"] == "send"
        && args["text"].as_str().unwrap_or_default().is_empty()
        && !keys.is_empty()
        && keys.iter().all(|key| MOVES.contains(&key.as_str()))
}

/// What a terminal runs by this act: each line it ends, with what was on it before, and what it leaves there.
fn typed_asks(args: &Json, dir: &str) -> Option<String> {
    let mut line = Line::of(args);
    let ended = line.feed(args);
    if ended.iter().any(|line| line.edited) {
        return Some("the line was put together with keys, so what it runs is not known".to_string());
    }
    // several lines in one act are read as the shell reads them: a here-document or a quote goes on over line ends
    let lines: Vec<&str> = ended.iter().chain([&line]).map(|line| line.text.as_str()).collect();
    line::asks(&lines.join("\n"), dir)
}

/// Why a change of the file `shown` (as a tool names it), whose texts before and after are `texts`, is the user's to
/// decide: the file decides security, or it is data with rows that do.
#[must_use]
pub fn file_asks(shown: &str, texts: &[&str]) -> Option<String> {
    if let Some(what) = security_file(shown) {
        return Some(format!("{shown} is {what}"));
    }
    let path = slashed(shown);
    let data = path.contains("/data/");
    let rows = data || [".csv", ".json", ".jsonl"].iter().any(|end| path.ends_with(end));
    let facade = facade();
    texts
        .iter()
        .filter(|text| rows || text.contains("<entity-facade-xml") || text.contains("<seed-data"))
        .find_map(|text| {
            if row_decides(text) {
                return Some("has rows that decide who may do what".to_string());
            }
            loads(facade.as_ref(), shown, text, data)
        })
        .map(|why| format!("{shown} {why}"))
}

/// Why what `text`, of the data file `name`, loads is the user's to decide, read as the loader reads it: an entity by its short name,
/// its alias or a relationship of another, a service that it calls. `None` where the text is only a part of a file that
/// cannot be read alone, but in a folder of `data`.
fn loads(facade: Option<&EntityFacade>, name: &str, text: &str, data: bool) -> Option<String> {
    let whole = ["<entity-facade-xml", "<seed-data"]
        .iter()
        .any(|root| text.contains(root));
    let rows = match data_rows(facade, name, text) {
        Ok(rows) if whole || !rows.is_empty() => rows,
        Err(_) if whole && data => return Some("cannot be read as data, so what it loads is not known".to_string()),
        // rows alone, as an operation puts them in
        _ if text.trim_start().starts_with('<') => {
            data_rows(facade, name, &format!("<seed-data>{text}</seed-data>")).unwrap_or_default()
        }
        _ => return None,
    };
    rows.iter().find_map(|row| {
        if row_decides(&row.text) {
            return Some("has rows that decide who may do what".to_string());
        }
        if let Some(service) = &row.service {
            return Some(format!("calls a service as it loads: {service}"));
        }
        // one inside a record may be of an entity that comes with it
        let first = row
            .text
            .split_whitespace()
            .next()
            .and_then(|first| first.strip_prefix('<'));
        row.unknown
            .as_ref()
            .filter(|unknown| first == Some(unknown.as_str()))
            .map(|unknown| format!("has rows of {unknown}, which this server does not know"))
    })
}

/// What a change of the data file `name` from `before` to `after` adds, for the facts of the act and for why it asks: the rows of a
/// type that a production load takes ([`in_production`]) that are examples, by the word demo in them, or the records of users'
/// work (an entity that says its use is transactional or logging) and no setup. Of an entity that says no use the classifier is told.
#[must_use]
pub fn rows_added(name: &str, before: &str, after: &str) -> (Option<Json>, Option<String>) {
    let facade = facade();
    let read = |text: &str| data_rows(facade.as_ref(), name, text).unwrap_or_default();
    let mut had = read(before);
    let added: Vec<DataRow> = read(after)
        .into_iter()
        .filter(|row| match had.iter().position(|one| one == row) {
            Some(at) => {
                had.swap_remove(at);
                false
            }
            None => true,
        })
        .collect();
    let mut names: BTreeMap<Option<String>, BTreeSet<String>> = BTreeMap::new();
    let mut asks = None;
    for row in &added {
        let mut words = row.text.split_whitespace();
        let key = words.next().and_then(|key| key.strip_prefix('<')).unwrap_or_default();
        let entity = if words.next() == Some("is") { words.next() } else { None }.unwrap_or(key);
        let kind = row.file_type.clone();
        if in_production(kind.as_deref()) {
            let work = || {
                let of = facade.as_ref()?;
                of.with_model(|model| {
                    model.entity(entity).ok().map(|entity| {
                        entity.entity_use_said && matches!(entity.entity_use.as_str(), "transactional" | "logging")
                    })
                })
            };
            let demo = says_demo(&row.text);
            if demo || work() == Some(true) {
                let what = if demo {
                    "demo rows".to_string()
                } else {
                    format!("rows of {entity}, which is no setup,")
                };
                let kind = kind
                    .as_ref()
                    .map_or("no type".to_string(), |kind| format!("the type {kind}"));
                asks.get_or_insert_with(|| {
                    format!("it puts {what} in {name}, of {kind}, which a production load takes")
                });
            }
        }
        names.entry(kind).or_default().insert(entity.to_string());
    }
    let facts: Vec<Json> = names
        .into_iter()
        .map(|(kind, entities)| {
            let production = in_production(kind.as_deref());
            json!({"rowsAddedOf": entities, "type": kind, "loadedInProduction": production})
        })
        .collect();
    ((!facts.is_empty()).then_some(Json::Array(facts)), asks)
}

/// Whether a load with the production conf takes data of the type `kind`: a file that says no type is in every load.
fn in_production(kind: Option<&str>) -> bool {
    kind.is_none_or(|kind| ["seed", "seed-initial", "install"].contains(&kind))
}

/// Whether the word demo is in `text`, by itself or as a part of an id: `DEMO_1`, `demoData`, `OrgDemo2`, and not Democratic.
fn says_demo(text: &str) -> bool {
    let bytes = text.as_bytes();
    let at = |at: usize| bytes.get(at).copied().unwrap_or(b' ');
    text.to_ascii_lowercase().match_indices("demo").any(|(from, word)| {
        let (first, last, next) = (at(from), at(from + word.len() - 1), at(from + word.len()));
        let before = from.checked_sub(1).map_or(b' ', at);
        let begins = !before.is_ascii_alphabetic() || (before.is_ascii_lowercase() && first.is_ascii_uppercase());
        let ends = !next.is_ascii_alphabetic() || (last.is_ascii_lowercase() && next.is_ascii_uppercase());
        begins && ends
    })
}

/// The entities and services this server knows; none in a test with no database.
fn facade() -> Option<EntityFacade> {
    super::factory_and_facade().map(|(_, facade)| facade)
}

/// The file that `path` leads to on this machine, through the links on the way; the part that is not there yet is as it
/// is named. `None` for a path that is not whole, and where it leads to itself.
fn real(path: &str) -> Option<String> {
    let path = std::path::Path::new(path.strip_prefix("file://").unwrap_or(path));
    if !path.is_absolute() {
        return None;
    }
    let there = path.ancestors().find_map(|known| {
        let real = known.canonicalize().ok()?;
        Some(path.strip_prefix(known).map_or(real.clone(), |rest| real.join(rest)))
    })?;
    (there != path).then(|| there.to_string_lossy().into_owned())
}

/// Whether a row of data decides who may do what, or what an agent may, by what `text` says of it: its entity, the records in it
/// and their values.
#[must_use]
pub fn row_decides(text: &str) -> bool {
    decides(DATA, text).is_some()
}

/// `component://name/path`, `root:path` and a bare name alike in lower case, with a `/` before the path.
fn slashed(path: &str) -> String {
    let path = path.rsplit_once("://").map_or(path, |(_, rest)| rest);
    let parts: Vec<String> = path
        .split([':', '\\', '/'])
        .filter(|part| !part.is_empty() && *part != ".")
        .map(str::to_lowercase)
        .collect();
    format!("/{}", parts.join("/"))
}

/// What the file `path` is, when it is one of [`FILES`], or the folder of some: by its name, and by where a link on the way
/// leads.
#[must_use]
pub fn security_file(path: &str) -> Option<&'static str> {
    named_so(path).or_else(|| real(path).and_then(|real| named_so(&real)))
}

fn named_so(path: &str) -> Option<&'static str> {
    let path = slashed(path);
    let folder = format!("{path}/");
    FILES
        .iter()
        .find(|(ends, has, _)| {
            ends.iter().any(|end| path.ends_with(end)) || has.iter().any(|part| folder.contains(part))
        })
        .map(|(_, _, what)| *what)
}

/// Why something named or written so is the user's: it holds one of `names`.
fn decides(names: &[&str], text: &str) -> Option<String> {
    let text = text.to_ascii_lowercase();
    // a table is named as its entity with an underscore between the words
    let table = text.contains('_').then(|| text.replace('_', ""));
    names
        .iter()
        .any(|name| text.contains(name) || table.as_ref().is_some_and(|table| table.contains(name)))
        .then(|| "it changes what decides who may do what".to_string())
}

/// What of [`FILES`] steers an agent.
const STEERS: &str = "what steers an agent or its approvals";

/// Why a change set or a commit asks wherever it is: a file of it steers an agent (an `AGENTS.md`, a prompt), which the
/// conversation's later agents read, in a worktree as they work and from a main tree's head as its owner's. Its files
/// are a change set's (`{file, ...}`) or a commit's (names).
fn steers_agents(args: &Json) -> Option<String> {
    args["files"].as_array().into_iter().flatten().find_map(|file| {
        let shown = file.as_str().or_else(|| file["file"].as_str()).unwrap_or_default();
        (security_file(shown) == Some(STEERS)).then(|| format!("{shown} is {STEERS}"))
    })
}

/// A change set by its arguments alone, whatever its tool said of the files: each path, and each new text.
fn files_ask(args: &Json) -> Option<String> {
    args["files"].as_array().into_iter().flatten().find_map(|file| {
        if file["delete"] == true {
            return Some("it deletes files".to_string());
        }
        let text = file["text"].as_str().unwrap_or_default();
        file_asks(file["file"].as_str().unwrap_or_default(), &[text])
    })
}

/// A service by its name: one of the server's own, one that decides security, sends, or removes rows in bulk.
fn service_asks(name: &str, args: &Json) -> Option<String> {
    let given = name;
    let name = &moqui_core::service::call::whole_name(name);
    if let Some(why) = decides(DATA, name) {
        return Some(why);
    }
    // the noun it is given by tells more than the whole name of an entity
    if let Some(why) = felt(given).or_else(|| felt(name)) {
        return Some(why.to_string());
    }
    let name = name.to_ascii_lowercase();
    let (before, noun) = name.split_once('#').unwrap_or((&name, ""));
    let last = before.rsplit('.').next().unwrap_or(before);
    let verb =
        |verbs: &[&str]| verbs.contains(&last) || (noun.is_empty() && verbs.iter().any(|verb| last.starts_with(verb)));
    if name.starts_with(OWN_SERVICES) && !verb(READ_VERBS) && !JUDGED_SERVICES.iter().any(|own| name.starts_with(own)) {
        return Some("it acts on the server itself".to_string());
    }
    if verb(SENDS) || ACTS_ON.iter().any(|on| noun.contains(on)) {
        return Some("it sends, loads or runs more than its name tells".to_string());
    }
    let many = || {
        let pattern = |value: &Json| match value {
            Json::String(text) => text.contains(['*', '%']),
            Json::Array(_) | Json::Object(_) => true,
            _ => false,
        };
        args.as_object()
            .is_none_or(|args| args.is_empty() || args.values().any(pattern))
    };
    let bulk = verb(REMOVES) || (verb(&["delete", "remove"]) && many());
    bulk.then(|| "it may delete many rows".to_string())
}

/// Why others feel what the service `name` does ([`FELT_VERBS`], [`FELT_NOUNS`]).
fn felt(name: &str) -> Option<&'static str> {
    let (before, noun) = name.split_once('#').unwrap_or((name, ""));
    let verb = before.rsplit('.').next().unwrap_or(before);
    let mut words: Vec<String> = Vec::new();
    for ch in verb.chars() {
        match words.last_mut() {
            Some(word) if !ch.is_uppercase() => word.push(ch),
            _ => words.push(ch.to_lowercase().collect()),
        }
    }
    if words.first().is_some_and(|first| LOOKS.contains(&first.as_str())) {
        return None;
    }
    let noun = if noun.is_empty() { verb } else { noun }.to_lowercase();
    let by_verb = FELT_VERBS
        .iter()
        .find(|(verbs, _)| words.iter().any(|word| verbs.contains(&word.as_str())));
    // an entity's own name says nothing of what is done to it
    let by_noun = || {
        FELT_NOUNS
            .iter()
            .find(|(nouns, _)| !noun.contains('.') && nouns.iter().any(|part| noun.contains(part)))
    };
    by_verb.or_else(by_noun).map(|(_, why)| *why)
}

/// A save on a screen: one of the server's own, or by the service and the entities it names.
fn screen_asks(name: &str, args: &Json, facts: &Json) -> Option<String> {
    let url = args["url"]
        .as_str()
        .or_else(|| args["path"].as_str())
        .unwrap_or_default();
    let location = args["screenLocation"].as_str().unwrap_or_default();
    let at = format!(
        "{name} {location} /{}",
        url.trim_start_matches('/').replace("qapps/", "apps/")
    )
    .to_ascii_lowercase();
    if OWN_SCREENS.iter().any(|own| at.contains(own)) {
        return Some("it is a save on a screen of the server's own administration".to_string());
    }
    let fields = if args["fields"].is_null() {
        &args["parameters"]
    } else {
        &args["fields"]
    };
    // the screen tool holds the transition's service in its arguments, a canvas has it as a fact
    args["held"]["service"]
        .as_str()
        .or_else(|| facts["service"].as_str())
        .and_then(|service| service_asks(service, fields))
        .or_else(|| named_in(args))
}

/// A call of a tool a screen defines: by its screen and its service as a save there is, and by its own name and what its
/// arguments name. What a tool held to one document puts there is text, not a name.
fn screen_tool_asks(request: &ApprovalRequest) -> Option<String> {
    let args = &request.args;
    let path = args["path"].as_str().unwrap_or_default();
    let at = format!("{} {path}", request.target_name).to_ascii_lowercase();
    if OWN_SCREENS.iter().any(|own| at.contains(own)) {
        return Some("it is a tool of a screen of the server's own administration".to_string());
    }
    if let Some(why) = request.facts["service"]
        .as_str()
        .and_then(|service| service_asks(service, &args["arguments"]))
    {
        return Some(why);
    }
    if request.document.is_some() {
        return None;
    }
    let tool = args["tool"].as_str().unwrap_or_default();
    if tool.split('_').any(|word| word == FELT_TOOL_WORD) {
        return Some("other people are invited or told by it".to_string());
    }
    // chat_send as chatSend: felt reads the words of a service's verb
    let mut name = String::new();
    for word in tool.split('_') {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            name.push(first.to_ascii_uppercase());
            name.extend(chars);
        }
    }
    felt(&name).map(str::to_string).or_else(|| named_in(&args["arguments"]))
}

/// An entity named in `value`, or one of several, by its short name or alias, where `key` says that entities are named
/// there: `entityName`, `targetEntity`, `entity_names`.
fn entity_in(key: &str, value: &Json) -> Option<String> {
    let key = key.to_ascii_lowercase().replace(['_', '-'], "");
    let named = ["entity", "entities", "entityname", "entitynames"]
        .iter()
        .any(|end| key.ends_with(end));
    if !named || key.ends_with("identity") || key.ends_with("identities") {
        return None;
    }
    let facade = facade()?;
    let one = |text: &str| {
        text.split(|ch: char| ch == ',' || ch.is_whitespace())
            .filter_map(|name| moqui_core::entity::info::entity_full_name(&facade, name))
            .find_map(|whole| decides(DATA, &whole))
    };
    match value {
        Json::String(text) => one(text),
        Json::Array(items) => items.iter().filter_map(Json::as_str).find_map(one),
        _ => None,
    }
}

/// What the values of an act name, whichever service or screen gets them: an entity that decides security, another
/// service, or a file of [`FILES`].
fn named_in(args: &Json) -> Option<String> {
    match args {
        Json::String(text) => decides(DATA, text).or_else(|| {
            if text.len() > 300 || text.contains(char::is_whitespace) {
                return None;
            }
            let file = text.contains(['/', '.']).then(|| security_file(text)).flatten();
            if let Some(what) = file {
                return Some(format!("it names {text}, {what}"));
            }
            // written as a service, or another way and one that there is
            let called = text.contains('#') && text.contains('.');
            (called || moqui_core::service::call::known_name(text).is_some())
                .then(|| service_asks(text, &Json::Null))
                .flatten()
        }),
        Json::Array(items) => items.iter().find_map(named_in),
        Json::Object(map) => map.iter().find_map(|(key, value)| {
            decides(DATA, key)
                .or_else(|| entity_in(key, value))
                .or_else(|| named_in(value))
        }),
        _ => None,
    }
}
