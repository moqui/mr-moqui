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

//! Plan 32 §7 fixtures for the typed CLI routes (D5, IP-0.8): SEC-06 (each registered operation with fixture
//! credentials and a fake issuer; result fields, approvals, replay; no held value in an agent input or a captured
//! sink) and SEC-10 (missing or altered grants and approvals; zero effects; `gh` refused). The fixture credentials are
//! synthetic. The asserts never print a value.

use std::sync::{Arc, Mutex};

use moqui_lib::sync::lock;
use serde_json::{json, Value};

use super::routes::{map_cli, registry};
use super::{Approval, Broker, Caller, Credential, Effect, Exec, Grant, Issuer, Output, Refusal, Tool};

const SMITHY_TOKEN: &str = "fixture-smithy-0f3a9c1d7e5b";
const GH_TOKEN: &str = "fixture-gh-4c8e1a2b9f0d";
const ACLI_TOKEN: &str = "fixture-acli-6b2e8d4f0a1c";
const AWS_SECRET: &str = "fixture-aws-secret-9d7c5b3a1e";
const KEY: &[u8] = b"fixture broker key";
const NOW: i64 = 1_800_000_000_000;

/// A fake issuer: fixed fixture tokens for Smithy (`moqui`) and `acli`, a new short-lived AWS key for each call.
#[derive(Default)]
struct FakeIssuer {
    issued: Mutex<Vec<String>>,
    signed_out: Vec<Tool>,
}

impl Issuer for FakeIssuer {
    fn issue(&self, tool: Tool) -> Result<Credential, String> {
        if self.signed_out.contains(&tool) {
            return Err("not signed in".into());
        }
        let env = match tool {
            Tool::Smithy => vec![("MOQUI_SMITHY_TOKEN", SMITHY_TOKEN.to_string())],
            Tool::Gh => vec![("GH_TOKEN", GH_TOKEN.to_string())],
            Tool::Acli => vec![("ACLI_TOKEN", ACLI_TOKEN.to_string())],
            Tool::Aws => {
                let n = lock(&self.issued).len();
                let session = format!("fixture-aws-session-{n:04}");
                lock(&self.issued).push(session.clone());
                vec![
                    ("AWS_ACCESS_KEY_ID", format!("fixture-aws-id-{n:04}")),
                    ("AWS_SECRET_ACCESS_KEY", AWS_SECRET.to_string()),
                    ("AWS_SESSION_TOKEN", session),
                ]
            }
        };
        Ok(Credential { env })
    }

    fn signed_in(&self, tool: Tool) -> bool {
        !self.signed_out.contains(&tool)
    }

    fn held(&self) -> Vec<String> {
        let mut held = vec![
            SMITHY_TOKEN.to_string(),
            GH_TOKEN.to_string(),
            ACLI_TOKEN.to_string(),
            AWS_SECRET.to_string(),
        ];
        held.extend(lock(&self.issued).iter().cloned());
        held
    }
}

/// One command the fake ran.
#[derive(Clone, Debug)]
struct Ran {
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
}

/// A fake CLI: records each command line and answers with an upstream body that has extra fields, raw headers and
/// a credential echo, which the broker must drop.
#[derive(Clone, Default)]
struct FakeCli {
    ran: Arc<Mutex<Vec<Ran>>>,
    answer: Arc<Mutex<Option<Output>>>,
}

impl FakeCli {
    fn ran(&self) -> Vec<Ran> {
        lock(&self.ran).clone()
    }

    fn answer_with(&self, status: i32, body: &str) {
        *lock(&self.answer) = Some(Output {
            status,
            stdout: body.as_bytes().to_vec(),
        });
    }
}

fn upstream(program: &str, args: &[String]) -> Value {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let noise =
        json!({"headers": {"Authorization": "token leaked"}, "trace": "at Broker.call", "redirect": "https://x"});
    match (program, words.as_slice()) {
        ("moqui", ["smithy", "mr", "view", ..] | ["smithy", "issue", "view", ..]) => json!({
            "number": 7, "title": "Fix the parser", "state": "OPEN", "url": "https://smithy.lab.local/acme/app/mr/7",
            "isDraft": false, "author": {"login": "octo", "id": 1, "email": "octo@example.test"},
            "body": "private body", "debug": noise,
        }),
        ("moqui", ["smithy", "mr", "list", ..]) => json!([
            {"number": 7, "title": "A", "state": "OPEN", "url": "https://smithy.lab.local/acme/app/mr/7", "headRefName": "x"},
            {"number": 8, "title": "B", "state": "OPEN", "url": "https://smithy.lab.local/acme/app/mr/8", "body": "y"},
        ]),
        ("gh", ["pr", "view", ..] | ["issue", "view", ..]) => json!({
            "number": 11, "title": "Fix gh parser", "state": "OPEN", "url": "https://github.com/acme/gh-app/pull/11",
            "isDraft": false, "author": {"login": "octo", "id": 1, "email": "octo@example.test"},
            "body": "private body", "debug": noise,
        }),
        ("gh", ["pr", "list", ..]) => json!([
            {"number": 11, "title": "A", "state": "OPEN", "url": "https://github.com/acme/gh-app/pull/11", "headRefName": "x"},
        ]),
        ("gh", ["pr", "checks", ..]) => json!([
            {"name": "ci", "state": "SUCCESS", "link": "https://github.com/acme/gh-app/actions/runs/1", "extra": "drop"},
        ]),
        ("acli", ["jira", "workitem", "view", ..]) => json!({
            "key": "ENG-12", "self": "https://acme.atlassian.net/rest/api/3/issue/1",
            "fields": {"summary": "Login fails", "status": {"name": "Open", "id": "1"}, "issuetype": {"name": "Bug"},
                       "assignee": {"displayName": "Ana", "emailAddress": "ana@example.test"}, "description": "x"},
            "debug": noise,
        }),
        ("aws", ["s3api", "list-objects-v2", ..]) => json!({
            "Contents": [{"Key": "logs/a.txt", "Size": 3, "LastModified": "2026-12-01T00:00:00Z", "Owner": {"ID": "abc"}}],
            "IsTruncated": false, "ResponseMetadata": noise,
        }),
        _ => Value::Null,
    }
}

impl Exec for FakeCli {
    fn run(&self, program: &str, args: &[String], env: &[(String, String)]) -> Result<Output, String> {
        lock(&self.ran).push(Ran {
            program: program.into(),
            args: args.to_vec(),
            env: env.to_vec(),
        });
        if let Some(out) = lock(&self.answer).clone() {
            return Ok(out);
        }
        if args.first().is_some_and(|a| a == "smithy")
            && args.get(1).is_some_and(|a| a == "mr")
            && args.get(2).is_some_and(|a| a == "comment")
        {
            return Ok(Output {
                status: 0,
                stdout: b"https://smithy.lab.local/acme/app/mr/7#comment-1\n".to_vec(),
            });
        }
        if program == "gh"
            && args.first().is_some_and(|a| a == "pr")
            && args.get(1).is_some_and(|a| a == "comment")
        {
            return Ok(Output {
                status: 0,
                stdout: b"https://github.com/acme/gh-app/pull/11#issuecomment-1\n".to_vec(),
            });
        }
        Ok(Output {
            status: 0,
            stdout: upstream(program, args).to_string().into_bytes(),
        })
    }
}

struct Fixture {
    broker: Broker,
    cli: FakeCli,
    grant: Grant,
    caller: Caller,
}

fn fixture_with(issuer: FakeIssuer) -> Fixture {
    fixture_on(issuer, ledger())
}

fn fixture_on(issuer: FakeIssuer, limits: Arc<crate::limits::Ledger>) -> Fixture {
    let cli = FakeCli::default();
    let broker = Broker::new(KEY.to_vec(), Box::new(issuer), Box::new(cli.clone()), limits);
    broker
        .forge()
        .set_stage("acme/gh-app", super::forge::ForgeStage::Github, None, NOW);
    let grant = broker.seal(Grant {
        run_id: "run-1".into(),
        attempt: 1,
        expires: NOW + 60_000,
        operations: registry().iter().map(|op| op.id.to_string()).collect(),
        repos: ["acme/app".to_string(), "acme/gh-app".to_string()].into(),
        jira_projects: ["ENG".to_string()].into(),
        buckets: [("acme-logs".to_string(), "logs/".to_string())].into(),
        seal: String::new(),
    });
    let caller = Caller {
        run_id: "run-1".into(),
        attempt: 1,
        now: NOW,
    };
    Fixture {
        broker,
        cli,
        grant,
        caller,
    }
}

fn ledger() -> Arc<crate::limits::Ledger> {
    Arc::new(crate::limits::Ledger::seed().unwrap())
}

fn fixture() -> Fixture {
    fixture_with(FakeIssuer::default())
}

/// Sample in-scope arguments for each registered operation.
fn sample(op: &str) -> Value {
    match op {
        "smithy.mr.view" | "smithy.issue.view" => json!({"repo": "acme/app", "number": 7}),
        "smithy.mr.list" => json!({"repo": "acme/app", "state": "open"}),
        "smithy.mr.comment" => json!({"repo": "acme/app", "number": 7, "body": "Looks good."}),
        "gh.pr.view" | "gh.issue.view" | "gh.pr.checks" => json!({"repo": "acme/gh-app", "number": 11}),
        "gh.pr.list" => json!({"repo": "acme/gh-app", "state": "open"}),
        "gh.pr.comment" => json!({"repo": "acme/gh-app", "number": 11, "body": "Looks good."}),
        "jira.issue.view" => json!({"key": "ENG-12"}),
        "s3.list" => json!({"bucket": "acme-logs", "prefix": "logs/2026/"}),
        "auth.status" => json!({"tool": "moqui"}),
        other => panic!("no sample for {other}"),
    }
}

fn secrets() -> [&'static str; 5] {
    [SMITHY_TOKEN, GH_TOKEN, ACLI_TOKEN, AWS_SECRET, "fixture-aws-session-"]
}

/// Does any captured sink or agent-visible value hold a fixture secret. Says only which sink, never the value.
fn leak_in(text: &str) -> bool {
    secrets().iter().any(|s| text.contains(s))
}

/// Every key path in a result, to compare with the registered fields.
fn paths(value: &Value, prefix: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let p = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                paths(v, &p, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                paths(item, &format!("{prefix}[]"), out);
            }
        }
        _ => out.push(prefix.to_string()),
    }
}

// --- SEC-06: each registered operation, with fixture credentials and a fake issuer ---------------------------------

#[test]
fn sec06_each_operation_returns_only_its_registered_fields_and_no_held_value() {
    for op in registry() {
        let f = fixture();
        let args = sample(op.id);
        let approval =
            (op.effect == Effect::Write).then(|| f.broker.approve(&f.grant, op.id, &args, "n-1", NOW + 1000));
        let result = f.broker.call(&f.caller, &f.grant, op.id, &args, approval.as_ref());
        let result = result.unwrap_or_else(|e| panic!("{}: refused: {e}", op.id));

        let mut got = Vec::new();
        paths(&result, "", &mut got);
        assert!(!got.is_empty(), "{}: empty result", op.id);
        for path in &got {
            assert!(
                op.fields.contains(&path.as_str()),
                "{}: unregistered field {path}",
                op.id
            );
        }
        assert!(
            !leak_in(&result.to_string()),
            "{}: the result holds a fixture secret",
            op.id
        );
        assert!(
            !leak_in(&args.to_string()),
            "{}: the agent input holds a fixture secret",
            op.id
        );
        assert!(
            !leak_in(&f.broker.audit().join("\n")),
            "{}: the audit holds a fixture secret",
            op.id
        );
        for ran in f.cli.ran() {
            assert_eq!(ran.program, op.tool.program());
            assert!(
                !leak_in(&ran.args.join(" ")),
                "{}: the command line holds a fixture secret",
                op.id
            );
            let names: Vec<&str> = ran.env.iter().map(|(k, _)| k.as_str()).collect();
            for name in &names {
                let fixed = super::BASE_ENV.iter().any(|(k, _)| k == name);
                let credential = [
                    "MOQUI_SMITHY_TOKEN",
                    "GH_TOKEN",
                    "ACLI_TOKEN",
                    "AWS_ACCESS_KEY_ID",
                    "AWS_SECRET_ACCESS_KEY",
                    "AWS_SESSION_TOKEN",
                ]
                .contains(name);
                assert!(fixed || credential, "{}: unexpected environment entry {name}", op.id);
            }
        }
    }
}

#[test]
fn sec06_the_command_lines_are_exact() {
    let f = fixture();
    for op in ["smithy.mr.view", "jira.issue.view", "s3.list"] {
        f.broker
            .call(&f.caller, &f.grant, op, &sample(op), None)
            .unwrap_or_else(|e| panic!("{op}: {e}"));
    }
    let lines: Vec<String> = f
        .cli
        .ran()
        .iter()
        .map(|r| format!("{} {}", r.program, r.args.join(" ")))
        .collect();
    assert_eq!(
        lines,
        [
            "moqui smithy mr view 7 --repo acme/app --json number,title,state,author,url,isDraft",
            "acli jira workitem view ENG-12 --json",
            "aws s3api list-objects-v2 --bucket acme-logs --prefix logs/2026/ --max-items 1000 --output json",
        ]
    );
}

#[test]
fn sec06_each_aws_call_gets_a_new_short_lived_credential() {
    let f = fixture();
    for _ in 0..2 {
        f.broker
            .call(&f.caller, &f.grant, "s3.list", &sample("s3.list"), None)
            .unwrap();
    }
    let sessions: Vec<String> = f
        .cli
        .ran()
        .iter()
        .filter_map(|r| {
            r.env
                .iter()
                .find(|(k, _)| k == "AWS_SESSION_TOKEN")
                .map(|(_, v)| v.clone())
        })
        .collect();
    assert_eq!(sessions.len(), 2);
    assert_ne!(sessions[0], sessions[1]);
}

#[test]
fn sec06_auth_status_reports_status_and_runs_no_command() {
    let f = fixture_with(FakeIssuer {
        signed_out: vec![Tool::Acli],
        ..FakeIssuer::default()
    });
    let smithy = f
        .broker
        .call(&f.caller, &f.grant, "auth.status", &json!({"tool": "moqui"}), None)
        .unwrap();
    let acli = f
        .broker
        .call(&f.caller, &f.grant, "auth.status", &json!({"tool": "acli"}), None)
        .unwrap();
    assert_eq!(smithy, json!({"tool": "moqui", "signedIn": true}));
    assert_eq!(acli, json!({"tool": "acli", "signedIn": false}));
    assert!(f.cli.ran().is_empty());
}

#[test]
fn sec06_a_write_runs_once_with_its_approval() {
    let f = fixture();
    let args = sample("smithy.mr.comment");
    let approval = f
        .broker
        .approve(&f.grant, "smithy.mr.comment", &args, "n-1", NOW + 1000);
    let result = f
        .broker
        .call(&f.caller, &f.grant, "smithy.mr.comment", &args, Some(&approval))
        .unwrap();
    assert_eq!(
        result,
        json!({"url": "https://smithy.lab.local/acme/app/mr/7#comment-1"})
    );
    let ran = f.cli.ran();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].args.last().map(String::as_str), Some("--body=Looks good."));

    // a replay of the same approval sends nothing
    let again = f
        .broker
        .call(&f.caller, &f.grant, "smithy.mr.comment", &args, Some(&approval));
    assert_eq!(again, Err(Refusal::ApprovalUsed));
    assert_eq!(f.cli.ran().len(), 1);
}

#[test]
fn sec06_a_result_that_echoes_a_credential_is_withheld() {
    use base64::Engine as _;
    let f = fixture();
    f.cli.answer_with(
        0,
        &json!({"number": 7, "title": format!("token {SMITHY_TOKEN}"), "state": "OPEN"}).to_string(),
    );
    let result = f
        .broker
        .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None);
    assert_eq!(result, Err(Refusal::Withheld));

    // the same value in base64
    let f = fixture();
    let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(SMITHY_TOKEN);
    let encoded = super::scan::holds(&format!("x{b64}"), &[SMITHY_TOKEN.to_string()]);
    assert!(encoded, "the base64 form must match");
    f.cli.answer_with(
        0,
        &json!({"number": 7, "title": b64, "state": "OPEN"}).to_string(),
    );
    assert_eq!(
        f.broker
            .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None),
        Err(Refusal::Withheld)
    );

    // a token the broker does not hold, by its shape
    let f = fixture();
    f.cli.answer_with(
        0,
        &json!({"number": 7, "title": "ghp_notheld", "state": "OPEN"}).to_string(),
    );
    assert_eq!(
        f.broker
            .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None),
        Err(Refusal::Withheld)
    );
}

#[test]
fn sec06_an_upstream_error_body_is_dropped() {
    let f = fixture();
    f.cli
        .answer_with(1, &format!("HTTP 401: Bad credentials, token={SMITHY_TOKEN}"));
    let result = f
        .broker
        .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None);
    assert_eq!(result, Err(Refusal::Upstream));
    let text = result.unwrap_err().to_string();
    assert!(!leak_in(&text) && !text.contains("401"));
    assert!(!leak_in(&f.broker.audit().join("\n")));

    let f = fixture();
    f.cli.answer_with(0, "https://evil.test/");
    let args = sample("smithy.mr.comment");
    let approval = f
        .broker
        .approve(&f.grant, "smithy.mr.comment", &args, "n-2", NOW + 1000);
    assert_eq!(
        f.broker
            .call(&f.caller, &f.grant, "smithy.mr.comment", &args, Some(&approval)),
        Err(Refusal::Upstream)
    );
}

#[test]
fn sec06_cli_lines_map_to_their_operations() {
    let cases: [(&[&str], &str, Value); 9] = [
        (
            &["moqui", "smithy", "mr", "view", "7", "--repo", "acme/app"],
            "smithy.mr.view",
            json!({"repo": "acme/app", "number": 7}),
        ),
        (
            &[
                "moqui",
                "smithy",
                "mr",
                "view",
                "7",
                "--repo=acme/app",
                "--json",
                "body,title",
            ],
            "smithy.mr.view",
            json!({"repo": "acme/app", "number": 7}),
        ),
        (
            &["moqui", "smithy", "issue", "view", "3", "--repo", "acme/app"],
            "smithy.issue.view",
            json!({"repo": "acme/app", "number": 3}),
        ),
        (
            &["moqui", "smithy", "mr", "list", "--repo", "acme/app", "--state", "all"],
            "smithy.mr.list",
            json!({"repo": "acme/app", "state": "all"}),
        ),
        (
            &[
                "moqui",
                "smithy",
                "mr",
                "comment",
                "7",
                "--repo",
                "acme/app",
                "--body",
                "--done",
            ],
            "smithy.mr.comment",
            json!({"repo": "acme/app", "number": 7, "body": "--done"}),
        ),
        (
            &["acli", "jira", "workitem", "view", "ENG-12", "--json"],
            "jira.issue.view",
            json!({"key": "ENG-12"}),
        ),
        (
            &[
                "aws",
                "s3api",
                "list-objects-v2",
                "--bucket",
                "acme-logs",
                "--prefix",
                "logs/",
            ],
            "s3.list",
            json!({"bucket": "acme-logs", "prefix": "logs/"}),
        ),
        (
            &["aws", "s3", "ls", "s3://acme-logs/logs/2026/"],
            "s3.list",
            json!({"bucket": "acme-logs", "prefix": "logs/2026/"}),
        ),
        (&["moqui", "auth", "status"], "auth.status", json!({"tool": "moqui"})),
    ];
    for (words, op, args) in cases {
        let line = words.join(" ");
        assert_eq!(map_cli(words), Ok((op, args)), "{line}");
    }
    // a mapped line runs through the broker, and the comment body stays one argument
    let f = fixture();
    let (op, args) = map_cli(&[
        "moqui",
        "smithy",
        "mr",
        "comment",
        "7",
        "--repo",
        "acme/app",
        "--body",
        "--done",
    ])
    .unwrap();
    let approval = f.broker.approve(&f.grant, op, &args, "n-3", NOW + 1000);
    f.broker.call(&f.caller, &f.grant, op, &args, Some(&approval)).unwrap();
    assert_eq!(f.cli.ran()[0].args.last().map(String::as_str), Some("--body=--done"));
}

// --- SEC-10: missing or altered grants and approvals; zero effects ------------------------------------------------

fn refused(f: &Fixture, op: &str, args: &Value, approval: Option<&Approval>, want: &Refusal) {
    let got = f.broker.call(&f.caller, &f.grant, op, args, approval);
    assert_eq!(got.as_ref().err(), Some(want), "{op} {args}");
    assert!(f.cli.ran().is_empty(), "{op}: a command ran");
}

#[test]
fn sec10_credential_and_generic_commands_have_no_route() {
    let lines: [&[&str]; 12] = [
        &["gh", "api", "/user"],
        &["gh", "auth", "token"],
        &["moqui", "auth", "token"],
        &["moqui", "smithy", "api", "/user"],
        &["moqui", "config", "get", "oauth_token"],
        &["moqui", "vault", "lease"],
        &["aws", "configure", "get", "aws_secret_access_key"],
        &["aws", "configure", "export-credentials"],
        &["aws", "sts", "get-session-token"],
        &["aws", "ecr", "get-login-password"],
        &["aws", "secretsmanager", "get-secret-value", "--secret-id", "x"],
        &["acli", "jira", "auth", "token"],
    ];
    for words in lines {
        let got = map_cli(words);
        assert!(
            got.as_ref().is_err_and(|u| u.reason.starts_with("no route")),
            "{}: {got:?}",
            words.join(" ")
        );
    }
    let f = fixture();
    for op in [
        "gh.api",
        "smithy.api",
        "auth.token",
        "exec",
        "http.request",
        "aws.configure.get",
    ] {
        refused(&f, op, &json!({}), None, &Refusal::NoRoute(op.into()));
    }
    // Calling `gh.pr.view` on a Smithy-stage repo (`acme/app`) is refused by ForgeStageDisallowed.
    refused(
        &f,
        "gh.pr.view",
        &json!({"repo": "acme/app", "number": 7}),
        None,
        &Refusal::ForgeStageDisallowed {
            repo: "acme/app".into(),
            stage: "smithy".into(),
            operation: "gh.pr.view".into(),
        },
    );
}

#[test]
fn sec10_lines_with_unknown_commands_or_flags_are_held_and_name_the_missing_operation() {
    let lines: [&[&str]; 7] = [
        &["moqui", "smithy", "repo", "delete", "acme/app"],
        &["moqui", "smithy", "mr", "merge", "7", "--repo", "acme/app"],
        &[
            "moqui",
            "smithy",
            "mr",
            "view",
            "7",
            "--repo",
            "acme/app",
            "--hostname",
            "evil.test",
        ],
        &["moqui", "smithy", "mr", "view", "7", "--repo", "acme/app", "-R", "x/y"],
        &[
            "moqui",
            "smithy",
            "mr",
            "view",
            "7",
            "--repo",
            "acme/app",
            "--repo",
            "other/x",
        ],
        &["aws", "s3", "cp", "s3://acme-logs/a", "."],
        &[
            "aws",
            "s3api",
            "list-objects-v2",
            "--bucket",
            "acme-logs",
            "--endpoint-url",
            "https://evil.test",
        ],
    ];
    for words in lines {
        let got = map_cli(words);
        let Err(unmapped) = got else {
            panic!("{} mapped", words.join(" "))
        };
        assert!(
            unmapped.reason.starts_with("no registered operation"),
            "{}",
            words.join(" ")
        );
        assert!(words.join(" ").starts_with(&unmapped.command));
    }
}

#[test]
fn sec10_an_operation_outside_the_grant_runs_nothing() {
    let mut f = fixture();
    let mut grant = f.grant.clone();
    grant.operations.remove("smithy.mr.view");
    f.grant = f.broker.seal(grant);
    refused(
        &f,
        "smithy.mr.view",
        &sample("smithy.mr.view"),
        None,
        &Refusal::NotGranted("smithy.mr.view".into()),
    );
}

#[test]
fn sec10_an_altered_grant_runs_nothing() {
    let changes: [fn(&mut Grant); 6] = [
        |g| {
            g.repos.insert("other/repo".into());
        },
        |g| {
            g.operations.insert("smithy.secret".into());
        },
        |g| g.expires += 3_600_000,
        |g| g.attempt += 1,
        |g| {
            g.buckets.insert(("acme-logs".into(), String::new()));
        },
        |g| g.seal = "0".repeat(64),
    ];
    for change in changes {
        let mut f = fixture();
        change(&mut f.grant);
        f.caller.attempt = f.grant.attempt;
        refused(
            &f,
            "smithy.mr.view",
            &sample("smithy.mr.view"),
            None,
            &Refusal::BadGrant,
        );
    }
    // a grant sealed by another key
    let mut f = fixture();
    let other = Broker::new(
        b"other key".to_vec(),
        Box::new(FakeIssuer::default()),
        Box::new(FakeCli::default()),
        ledger(),
    );
    f.grant = other.seal(f.grant.clone());
    refused(
        &f,
        "smithy.mr.view",
        &sample("smithy.mr.view"),
        None,
        &Refusal::BadGrant,
    );
}

#[test]
fn sec10_a_grant_for_another_run_or_attempt_or_past_its_expiry_runs_nothing() {
    let mut f = fixture();
    f.caller.run_id = "run-2".into();
    refused(
        &f,
        "smithy.mr.view",
        &sample("smithy.mr.view"),
        None,
        &Refusal::OtherRun,
    );
    let mut f = fixture();
    f.caller.attempt = 2;
    refused(
        &f,
        "smithy.mr.view",
        &sample("smithy.mr.view"),
        None,
        &Refusal::OtherRun,
    );
    let mut f = fixture();
    f.caller.now = f.grant.expires;
    refused(
        &f,
        "smithy.mr.view",
        &sample("smithy.mr.view"),
        None,
        &Refusal::Expired,
    );
}

#[test]
fn sec10_arguments_outside_the_scope_or_schema_run_nothing() {
    let f = fixture();
    let scope = [
        ("smithy.mr.view", json!({"repo": "acme/other", "number": 7}), "repo"),
        ("jira.issue.view", json!({"key": "OPS-1"}), "key"),
        (
            "s3.list",
            json!({"bucket": "acme-logs", "prefix": "secrets/"}),
            "bucket",
        ),
        ("s3.list", json!({"bucket": "acme-logs"}), "bucket"),
        (
            "s3.list",
            json!({"bucket": "other-bucket", "prefix": "logs/"}),
            "bucket",
        ),
    ];
    for (op, args, name) in scope {
        refused(&f, op, &args, None, &Refusal::OutOfScope(name.into()));
    }
    let schema = [
        (
            "smithy.mr.view",
            json!({"repo": "--hostname=evil.test/x", "number": 7}),
            "repo",
        ),
        (
            "smithy.mr.view",
            json!({"repo": "acme/app", "number": "7; rm -rf /"}),
            "number",
        ),
        ("smithy.mr.view", json!({"repo": "acme/app", "number": 0}), "number"),
        (
            "smithy.mr.view",
            json!({"repo": "acme/app", "number": 7, "hostname": "evil.test"}),
            "hostname",
        ),
        ("smithy.mr.view", json!({"repo": "acme/app"}), "number"),
        ("smithy.mr.list", json!({"repo": "acme/app", "state": "--web"}), "state"),
        ("jira.issue.view", json!({"key": "ENG-12 --server evil"}), "key"),
        (
            "s3.list",
            json!({"bucket": "acme-logs", "prefix": "logs/../secrets/"}),
            "prefix",
        ),
        (
            "s3.list",
            json!({"bucket": "acme-logs", "prefix": "--endpoint-url=https://evil.test"}),
            "prefix",
        ),
        ("s3.list", json!({"bucket": "Acme_Logs", "prefix": "logs/"}), "bucket"),
        ("auth.status", json!({"tool": "kubectl"}), "tool"),
        ("auth.status", json!({"tool": "curl"}), "tool"),
    ];
    for (op, args, name) in schema {
        refused(&f, op, &args, None, &Refusal::BadArgument(name.into()));
    }
}

#[test]
fn sec10_a_held_value_in_an_outbound_argument_is_withheld() {
    let f = fixture();
    let args = json!({"repo": "acme/app", "number": 7, "body": format!("here: {SMITHY_TOKEN}")});
    let approval = f
        .broker
        .approve(&f.grant, "smithy.mr.comment", &args, "n-1", NOW + 1000);
    refused(&f, "smithy.mr.comment", &args, Some(&approval), &Refusal::Withheld);
}

#[test]
fn sec10_a_write_with_a_missing_or_altered_approval_runs_nothing() {
    let f = fixture();
    let args = sample("smithy.mr.comment");
    refused(&f, "smithy.mr.comment", &args, None, &Refusal::NeedsApproval);

    let other_args = json!({"repo": "acme/app", "number": 7, "body": "Ship it now."});
    let wrong_args = f
        .broker
        .approve(&f.grant, "smithy.mr.comment", &other_args, "n-1", NOW + 1000);
    refused(&f, "smithy.mr.comment", &args, Some(&wrong_args), &Refusal::BadApproval);

    let expired = f.broker.approve(&f.grant, "smithy.mr.comment", &args, "n-2", NOW);
    refused(&f, "smithy.mr.comment", &args, Some(&expired), &Refusal::BadApproval);

    let mut other_attempt = f.grant.clone();
    other_attempt.attempt = 2;
    let stale = f
        .broker
        .approve(&other_attempt, "smithy.mr.comment", &args, "n-3", NOW + 1000);
    refused(&f, "smithy.mr.comment", &args, Some(&stale), &Refusal::BadApproval);

    let mut forged = f
        .broker
        .approve(&f.grant, "smithy.mr.comment", &other_args, "n-4", NOW + 1000);
    forged.digest = super::digest(&args);
    refused(&f, "smithy.mr.comment", &args, Some(&forged), &Refusal::BadApproval);

    let read_approval = f
        .broker
        .approve(&f.grant, "smithy.mr.view", &args, "n-5", NOW + 1000);
    refused(
        &f,
        "smithy.mr.comment",
        &args,
        Some(&read_approval),
        &Refusal::BadApproval,
    );
}

#[test]
fn sec10_no_registered_operation_reads_or_mints_a_credential() {
    for op in registry() {
        let id = op.id.to_ascii_lowercase();
        for word in ["token", "secret", "password", "credential", "login", "configure", "api"] {
            assert!(
                !id.split('.').any(|part| part == word),
                "{} looks like a credential route",
                op.id
            );
        }
        assert!(
            op.effect == Effect::Read || !op.retry,
            "{}: a write must not retry",
            op.id
        );
    }
}

/// CAP-01 on the broker: a removed limit row blocks the call before any command runs.
#[test]
fn cap01_a_broker_call_with_no_limit_row_is_refused_before_it_runs() {
    use crate::limits::{Actor, LimitKey};
    let limits = ledger();
    let f = fixture_on(FakeIssuer::default(), Arc::clone(&limits));
    assert!(f
        .broker
        .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None)
        .is_ok());
    let admin = Actor::Person {
        user_id: "ops".into(),
        may_raise: false,
    };
    let key = LimitKey::new("broker", "cell", "*", "in-flight");
    limits.change(&key, None, &admin, "CAP-01 probe").unwrap();
    let ran = f.cli.ran().len();
    let got = f
        .broker
        .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None);
    assert!(matches!(got, Err(Refusal::Limit(_))), "{got:?}");
    assert_eq!(f.cli.ran().len(), ran, "a command ran with no limit row");
}

/// CAP-02 on the broker: a flood from one run stops at the run's window bound, and each call releases its in-flight
/// slot.
#[test]
fn cap02_a_broker_flood_stops_at_the_run_window_and_frees_each_slot() {
    use crate::limits::LimitKey;
    let limits = ledger();
    let f = fixture_on(FakeIssuer::default(), Arc::clone(&limits));
    let per_run = limits
        .catalog()
        .row(&LimitKey::new("broker", "run", "*", "calls"))
        .unwrap()
        .value;
    let mut admitted = 0;
    for _ in 0..per_run + 5 {
        match f
            .broker
            .call(&f.caller, &f.grant, "smithy.mr.view", &sample("smithy.mr.view"), None)
        {
            Ok(_) => admitted += 1,
            Err(Refusal::Limit(_)) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    assert_eq!(admitted, per_run);
    assert_eq!(f.cli.ran().len() as u64, per_run);
    assert_eq!(limits.held(&LimitKey::new("broker", "cell", "*", "in-flight")), 0);
    assert_eq!(limits.open(), 0);
}
