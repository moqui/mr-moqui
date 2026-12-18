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

//! The registered operations for Smithy (`moqui`), per-repo GitHub migration chunks (`gh`), `acli` and `aws`
//! (plan 32 §3, D5, plan 17 SC-1), and the map from a CLI line to one of them. Credential-reading and raw-API
//! commands stay in `NO_ROUTE`. Per-repo forge routing in [`super::forge::ForgeRouter`] refuses `gh.*` on any repo
//! in `smithy` stage (the default) and refuses `smithy.*` on any repo in `github` stage.

use serde_json::{json, Map, Value};

use super::{Arg, Args, Effect, Kind, Operation, Run, Tool};

const fn arg(name: &'static str, kind: Kind, required: bool) -> Arg {
    Arg { name, kind, required }
}

const REPO_NUMBER: &[Arg] = &[arg("repo", Kind::Repo, true), arg("number", Kind::Number, true)];

fn smithy_mr_view(a: &Args) -> Vec<String> {
    let repo = a.str("repo");
    vec![
        "smithy".into(),
        "mr".into(),
        "view".into(),
        a.num("number"),
        "--repo".into(),
        repo.into(),
        "--json".into(),
        "number,title,state,author,url,isDraft".into(),
    ]
}

fn smithy_mr_list(a: &Args) -> Vec<String> {
    let state = if a.has("state") { a.str("state") } else { "open" };
    vec![
        "smithy".into(),
        "mr".into(),
        "list".into(),
        "--repo".into(),
        a.str("repo").into(),
        "--state".into(),
        state.into(),
        "--limit".into(),
        "100".into(),
        "--json".into(),
        "number,title,state,url".into(),
    ]
}

fn smithy_issue_view(a: &Args) -> Vec<String> {
    vec![
        "smithy".into(),
        "issue".into(),
        "view".into(),
        a.num("number"),
        "--repo".into(),
        a.str("repo").into(),
        "--json".into(),
        "number,title,state,author,url".into(),
    ]
}

fn smithy_mr_comment(a: &Args) -> Vec<String> {
    vec![
        "smithy".into(),
        "mr".into(),
        "comment".into(),
        a.num("number"),
        "--repo".into(),
        a.str("repo").into(),
        format!("--body={}", a.str("body")),
    ]
}

fn gh_pr_view(a: &Args) -> Vec<String> {
    vec![
        "pr".into(),
        "view".into(),
        a.num("number"),
        "--repo".into(),
        a.str("repo").into(),
        "--json".into(),
        "number,title,state,author,url,isDraft".into(),
    ]
}

fn gh_pr_list(a: &Args) -> Vec<String> {
    let state = if a.has("state") { a.str("state") } else { "open" };
    vec![
        "pr".into(),
        "list".into(),
        "--repo".into(),
        a.str("repo").into(),
        "--state".into(),
        state.into(),
        "--limit".into(),
        "100".into(),
        "--json".into(),
        "number,title,state,url".into(),
    ]
}

fn gh_pr_checks(a: &Args) -> Vec<String> {
    vec![
        "pr".into(),
        "checks".into(),
        a.num("number"),
        "--repo".into(),
        a.str("repo").into(),
        "--json".into(),
        "name,state,link".into(),
    ]
}

fn gh_issue_view(a: &Args) -> Vec<String> {
    vec![
        "issue".into(),
        "view".into(),
        a.num("number"),
        "--repo".into(),
        a.str("repo").into(),
        "--json".into(),
        "number,title,state,author,url".into(),
    ]
}

fn gh_pr_comment(a: &Args) -> Vec<String> {
    vec![
        "pr".into(),
        "comment".into(),
        a.num("number"),
        "--repo".into(),
        a.str("repo").into(),
        format!("--body={}", a.str("body")),
    ]
}

fn jira_view(a: &Args) -> Vec<String> {
    vec![
        "jira".into(),
        "workitem".into(),
        "view".into(),
        a.str("key").into(),
        "--json".into(),
    ]
}

fn s3_list(a: &Args) -> Vec<String> {
    let mut argv = vec![
        "s3api".into(),
        "list-objects-v2".into(),
        "--bucket".into(),
        a.str("bucket").into(),
    ];
    if a.has("prefix") {
        argv.extend(["--prefix".into(), a.str("prefix").into()]);
    }
    argv.extend(["--max-items".into(), "1000".into(), "--output".into(), "json".into()]);
    argv
}

const REGISTRY: &[Operation] = &[
    Operation {
        id: "smithy.mr.view",
        tool: Tool::Smithy,
        effect: Effect::Read,
        args: REPO_NUMBER,
        run: Run::Json(smithy_mr_view),
        fields: &["number", "title", "state", "author.login", "url", "isDraft"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "smithy.mr.list",
        tool: Tool::Smithy,
        effect: Effect::Read,
        args: &[arg("repo", Kind::Repo, true), arg("state", Kind::State, false)],
        run: Run::Json(smithy_mr_list),
        fields: &["[].number", "[].title", "[].state", "[].url"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "smithy.issue.view",
        tool: Tool::Smithy,
        effect: Effect::Read,
        args: REPO_NUMBER,
        run: Run::Json(smithy_issue_view),
        fields: &["number", "title", "state", "author.login", "url"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "smithy.mr.comment",
        tool: Tool::Smithy,
        effect: Effect::Write,
        args: &[
            arg("repo", Kind::Repo, true),
            arg("number", Kind::Number, true),
            arg("body", Kind::Text, true),
        ],
        run: Run::Url(smithy_mr_comment, "https://smithy."),
        fields: &["url"],
        retry: false,
        cost: 1,
    },
    Operation {
        id: "gh.pr.view",
        tool: Tool::Gh,
        effect: Effect::Read,
        args: REPO_NUMBER,
        run: Run::Json(gh_pr_view),
        fields: &["number", "title", "state", "author.login", "url", "isDraft"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "gh.pr.list",
        tool: Tool::Gh,
        effect: Effect::Read,
        args: &[arg("repo", Kind::Repo, true), arg("state", Kind::State, false)],
        run: Run::Json(gh_pr_list),
        fields: &["[].number", "[].title", "[].state", "[].url"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "gh.pr.checks",
        tool: Tool::Gh,
        effect: Effect::Read,
        args: REPO_NUMBER,
        run: Run::Json(gh_pr_checks),
        fields: &["[].name", "[].state", "[].link"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "gh.issue.view",
        tool: Tool::Gh,
        effect: Effect::Read,
        args: REPO_NUMBER,
        run: Run::Json(gh_issue_view),
        fields: &["number", "title", "state", "author.login", "url"],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "gh.pr.comment",
        tool: Tool::Gh,
        effect: Effect::Write,
        args: &[
            arg("repo", Kind::Repo, true),
            arg("number", Kind::Number, true),
            arg("body", Kind::Text, true),
        ],
        run: Run::Url(gh_pr_comment, "https://github.com/"),
        fields: &["url"],
        retry: false,
        cost: 1,
    },
    Operation {
        id: "jira.issue.view",
        tool: Tool::Acli,
        effect: Effect::Read,
        args: &[arg("key", Kind::JiraKey, true)],
        run: Run::Json(jira_view),
        fields: &[
            "key",
            "fields.summary",
            "fields.status.name",
            "fields.assignee.displayName",
            "fields.issuetype.name",
        ],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "s3.list",
        tool: Tool::Aws,
        effect: Effect::Read,
        args: &[arg("bucket", Kind::Bucket, true), arg("prefix", Kind::Prefix, false)],
        run: Run::Json(s3_list),
        fields: &[
            "Contents[].Key",
            "Contents[].Size",
            "Contents[].LastModified",
            "IsTruncated",
        ],
        retry: true,
        cost: 1,
    },
    Operation {
        id: "auth.status",
        tool: Tool::Smithy,
        effect: Effect::Read,
        args: &[arg("tool", Kind::Tool, true)],
        run: Run::Status,
        fields: &["tool", "signedIn"],
        retry: true,
        cost: 0,
    },
];

/// Every registered operation.
#[must_use]
pub fn registry() -> &'static [Operation] {
    REGISTRY
}

/// The registered operation with this id.
#[must_use]
pub fn find(id: &str) -> Option<&'static Operation> {
    REGISTRY.iter().find(|op| op.id == id)
}

/// A CLI line with no operation: it is held, and `missing` names the operation review must add first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmapped {
    /// The command words, with no argument values.
    pub command: String,
    pub reason: &'static str,
}

/// Lines that read, print, mint or forward a credential or send a raw request the agent built. They never get a route.
const NO_ROUTE: &[&[&str]] = &[
    &["gh", "auth", "token"],
    &["gh", "auth", "login"],
    &["gh", "auth", "refresh"],
    &["gh", "api"],
    &["gh", "config"],
    &["gh", "secret"],
    &["gh", "ssh-key"],
    &["gh", "gpg-key"],
    &["moqui", "auth", "token"],
    &["moqui", "auth", "login"],
    &["moqui", "auth", "refresh"],
    &["moqui", "smithy", "api"],
    &["moqui", "config"],
    &["moqui", "secret"],
    &["moqui", "vault"],
    &["aws", "configure"],
    &["aws", "sts"],
    &["aws", "sso"],
    &["aws", "ecr", "get-login-password"],
    &["aws", "secretsmanager"],
    &["aws", "ssm"],
    &["acli", "jira", "auth", "login"],
    &["acli", "jira", "auth", "token"],
    &["acli", "rovodev"],
];

/// Flags parsed from a CLI line: name to value. A flag given twice, or one with no value, makes the line unmapped.
struct Flags {
    positional: Vec<String>,
    named: Map<String, Value>,
}

fn parse(words: &[&str]) -> Option<Flags> {
    let mut flags = Flags {
        positional: Vec::new(),
        named: Map::new(),
    };
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        if let Some(flag) = word.strip_prefix("--") {
            let (name, value) = match flag.split_once('=') {
                Some((name, value)) => (name, value.to_string()),
                None => {
                    i += 1;
                    (flag, (*words.get(i)?).to_string())
                }
            };
            if flags.named.insert(name.to_string(), Value::from(value)).is_some() {
                return None;
            }
        } else if word.starts_with('-') {
            return None;
        } else {
            flags.positional.push(word.to_string());
        }
        i += 1;
    }
    Some(flags)
}

impl Flags {
    /// Takes the named flags; any other flag left over makes the line unmapped.
    fn only(mut self, allowed: &[&str], ignored: &[&str]) -> Option<(Vec<String>, Map<String, Value>)> {
        for name in ignored {
            self.named.remove(*name);
        }
        if self.named.keys().any(|k| !allowed.contains(&k.as_str())) {
            return None;
        }
        Some((self.positional, self.named))
    }
}

fn number(word: &str) -> Value {
    word.parse::<u64>().map_or_else(|_| Value::from(word), Value::from)
}

/// Maps a CLI line (split into words, with no shell) to a registered operation and its arguments. The broker still
/// checks the arguments and the grant. `--json` field lists are dropped: the registry fixes the result fields.
///
/// # Errors
/// [`Unmapped`]: the line has no safe mapping. It is held.
pub fn map_cli(words: &[&str]) -> Result<(&'static str, Value), Unmapped> {
    let head = |n: usize| words.iter().take(n).copied().collect::<Vec<_>>().join(" ");
    if NO_ROUTE.iter().any(|prefix| words.starts_with(prefix)) {
        return Err(Unmapped {
            command: head(3),
            reason: "no route: it reads or forwards a credential, a raw request, or a dropped host",
        });
    }
    let unmapped = || Unmapped {
        command: head(4),
        reason: "no registered operation for this command and its flags",
    };
    let rest = |n: usize| parse(words.get(n..).unwrap_or_default());
    let mapped = match words {
        ["moqui", "smithy", "mr", "view", ..] => rest(4)
            .and_then(|f| f.only(&["repo"], &["json"]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some(("smithy.mr.view", json!({"repo": named.get("repo")?, "number": number(n)})))
            }),
        ["moqui", "smithy", "issue", "view", ..] => rest(4)
            .and_then(|f| f.only(&["repo"], &["json"]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some((
                    "smithy.issue.view",
                    json!({"repo": named.get("repo")?, "number": number(n)}),
                ))
            }),
        ["moqui", "smithy", "mr", "list", ..] => {
            rest(4)
                .and_then(|f| f.only(&["repo", "state"], &["json"]))
                .and_then(|(pos, named)| {
                    if !pos.is_empty() {
                        return None;
                    }
                    let mut args = json!({"repo": named.get("repo")?});
                    if let Some(state) = named.get("state") {
                        args["state"] = state.clone();
                    }
                    Some(("smithy.mr.list", args))
                })
        }
        ["moqui", "smithy", "mr", "comment", ..] => rest(4)
            .and_then(|f| f.only(&["repo", "body"], &[]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some((
                    "smithy.mr.comment",
                    json!({"repo": named.get("repo")?, "number": number(n), "body": named.get("body")?}),
                ))
            }),
        ["moqui", "auth", "status"] => Some(("auth.status", json!({"tool": "moqui"}))),
        ["gh", "auth", "status"] => Some(("auth.status", json!({"tool": "gh"}))),
        ["gh", "pr", "view", ..] => rest(3)
            .and_then(|f| f.only(&["repo"], &["json"]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some(("gh.pr.view", json!({"repo": named.get("repo")?, "number": number(n)})))
            }),
        ["gh", "issue", "view", ..] => rest(3)
            .and_then(|f| f.only(&["repo"], &["json"]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some(("gh.issue.view", json!({"repo": named.get("repo")?, "number": number(n)})))
            }),
        ["gh", "pr", "list", ..] => rest(3)
            .and_then(|f| f.only(&["repo", "state"], &["json"]))
            .and_then(|(pos, named)| {
                if !pos.is_empty() {
                    return None;
                }
                let mut args = json!({"repo": named.get("repo")?});
                if let Some(state) = named.get("state") {
                    args["state"] = state.clone();
                }
                Some(("gh.pr.list", args))
            }),
        ["gh", "pr", "checks", ..] => rest(3)
            .and_then(|f| f.only(&["repo"], &["json"]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some(("gh.pr.checks", json!({"repo": named.get("repo")?, "number": number(n)})))
            }),
        ["gh", "pr", "comment", ..] => rest(3)
            .and_then(|f| f.only(&["repo", "body"], &[]))
            .and_then(|(pos, named)| {
                let [n] = pos.as_slice() else { return None };
                Some((
                    "gh.pr.comment",
                    json!({"repo": named.get("repo")?, "number": number(n), "body": named.get("body")?}),
                ))
            }),
        ["acli", "jira", "auth", "status"] => Some(("auth.status", json!({"tool": "acli"}))),
        ["acli", "jira", "workitem", "view", tail @ ..] => {
            // `--json` is a switch with no value here; the registry fixes the result fields
            let tail: Vec<&str> = tail.iter().copied().filter(|w| *w != "--json").collect();
            parse(&tail).and_then(|f| f.only(&[], &[])).and_then(|(pos, _)| {
                let [key] = pos.as_slice() else { return None };
                Some(("jira.issue.view", json!({"key": key})))
            })
        }
        ["aws", "s3api", "list-objects-v2", ..] => rest(3)
            .and_then(|f| f.only(&["bucket", "prefix"], &["output"]))
            .and_then(|(pos, named)| {
                if !pos.is_empty() {
                    return None;
                }
                let mut args = json!({"bucket": named.get("bucket")?});
                if let Some(prefix) = named.get("prefix") {
                    args["prefix"] = prefix.clone();
                }
                Some(("s3.list", args))
            }),
        ["aws", "s3", "ls", url] => url.strip_prefix("s3://").map(|path| {
            let (bucket, prefix) = path.split_once('/').unwrap_or((path, ""));
            let mut args = json!({"bucket": bucket});
            if !prefix.is_empty() {
                args["prefix"] = Value::from(prefix);
            }
            ("s3.list", args)
        }),
        _ => None,
    };
    mapped.ok_or_else(unmapped)
}
