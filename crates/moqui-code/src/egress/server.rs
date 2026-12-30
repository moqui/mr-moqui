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

//! Live HTTP/JSON server core for `moqui-egress` (plan 05, 18, 32, D5, D77).
//!
//! Serves:
//! - `GET /healthz`, `GET /readyz`, `POST /v1/drain` (graceful blue/green drain)
//! - `GET /v1/status` (registered Smithy/acli/aws operations, fixture mode, budget ceiling)
//! - `POST /v1/cli` (typed CLI broker over [`super::Broker`], enforcing grant seal, scope, approval, and D77 scan)
//! - `POST /v1/provider/complete` (fixture LLM provider broker enforcing D77 intake/output scans and `CO-BUDGET` caps)

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_lib::sync::lock;
use serde_json::{json, Value};

use super::forge::{ForgeStage, MigrationPreflight};
use super::routes::registry;
use super::{Approval, Broker, Caller, Credential, Exec, Grant, Issuer, Output, Tool};
use crate::limits::Ledger;
use crate::support::now_millis;

/// Maximum request size accepted by the broker HTTP server (matches `egress.server/request-bytes`).
pub const MAX_REQUEST_BYTES: usize = 65_536;

/// Synthetic fixture tokens for the `kind` test environment (never real credentials).
pub const FIXTURE_SMITHY_TOKEN: &str = "lab-fixture-smithy-tok-7f8a9b0c";
pub const FIXTURE_GH_TOKEN: &str = "lab-fixture-gh-tok-3e4f5a6b";
pub const FIXTURE_ACLI_TOKEN: &str = "lab-fixture-acli-tok-1d2e3f4a";
pub const FIXTURE_AWS_SECRET: &str = "lab-fixture-aws-sec-5b6c7d8e";

/// Fixture credential issuer for the `kind` test environment (`MOQUI_EGRESS_FIXTURE_PROVIDERS=true`).
#[derive(Default)]
pub struct LabFixtureIssuer;

impl Issuer for LabFixtureIssuer {
    fn issue(&self, tool: Tool) -> Result<Credential, String> {
        let env = match tool {
            Tool::Smithy => vec![("MOQUI_SMITHY_TOKEN", FIXTURE_SMITHY_TOKEN.to_owned())],
            Tool::Gh => vec![("GH_TOKEN", FIXTURE_GH_TOKEN.to_owned())],
            Tool::Acli => vec![("ACLI_TOKEN", FIXTURE_ACLI_TOKEN.to_owned())],
            Tool::Aws => vec![
                ("AWS_ACCESS_KEY_ID", "lab-fixture-aws-id".to_owned()),
                ("AWS_SECRET_ACCESS_KEY", FIXTURE_AWS_SECRET.to_owned()),
            ],
        };
        Ok(Credential { env })
    }

    fn signed_in(&self, _tool: Tool) -> bool {
        true
    }

    fn held(&self) -> Vec<String> {
        vec![
            FIXTURE_SMITHY_TOKEN.to_owned(),
            FIXTURE_GH_TOKEN.to_owned(),
            FIXTURE_ACLI_TOKEN.to_owned(),
            FIXTURE_AWS_SECRET.to_owned(),
        ]
    }
}

/// Fixture CLI executor for `kind` lab tests — answers Smithy/Jira/S3 calls deterministically with no network access.
#[derive(Default)]
pub struct LabFixtureExec;

impl Exec for LabFixtureExec {
    fn run(&self, program: &str, args: &[String], _env: &[(String, String)]) -> Result<Output, String> {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        let body = match (program, words.as_slice()) {
            ("moqui", ["smithy", "mr", "view", ..] | ["smithy", "issue", "view", ..]) => json!({
                "number": 7,
                "title": "Lab Smithy MR #7",
                "state": "OPEN",
                "author": { "login": "smithy-dev", "email": "dropped@lab.local" },
                "url": "https://smithy.lab.local/acme/app/mr/7",
                "isDraft": false,
                "unregisteredExtra": "must-be-dropped"
            })
            .to_string(),
            ("moqui", ["smithy", "mr", "list", ..]) => json!([
                {"number": 7, "title": "Lab Smithy MR #7", "state": "OPEN", "url": "https://smithy.lab.local/acme/app/mr/7"}
            ])
            .to_string(),
            ("moqui", ["smithy", "mr", "comment", ..]) => {
                "https://smithy.lab.local/acme/app/mr/7#comment-1\n".to_owned()
            }
            ("gh", ["pr", "view", ..] | ["issue", "view", ..]) => json!({
                "number": 11,
                "title": "Lab GitHub PR #11",
                "state": "OPEN",
                "author": { "login": "gh-dev", "email": "dropped@github.local" },
                "url": "https://github.com/acme/gh-app/pull/11",
                "isDraft": false,
                "unregisteredExtra": "must-be-dropped"
            })
            .to_string(),
            ("gh", ["pr", "list", ..]) => json!([
                {"number": 11, "title": "Lab GitHub PR #11", "state": "OPEN", "url": "https://github.com/acme/gh-app/pull/11"}
            ])
            .to_string(),
            ("gh", ["pr", "checks", ..]) => json!([
                {"name": "ci/build", "state": "SUCCESS", "link": "https://github.com/acme/gh-app/actions/runs/1"}
            ])
            .to_string(),
            ("gh", ["pr", "comment", ..]) => {
                "https://github.com/acme/gh-app/pull/11#issuecomment-1\n".to_owned()
            }
            ("acli", ["jira", "workitem", "view", ..]) => json!({
                "key": "ENG-12",
                "fields": {
                    "summary": "Lab issue",
                    "status": { "name": "Open" },
                    "assignee": { "displayName": "Lab User" },
                    "issuetype": { "name": "Task" }
                }
            })
            .to_string(),
            ("aws", ["s3api", "list-objects-v2", ..]) => json!({
                "Contents": [{ "Key": "logs/lab.txt", "Size": 12, "LastModified": "2026-12-10T00:00:00Z" }],
                "IsTruncated": false
            })
            .to_string(),
            _ => return Err("unsupported fixture command".into()),
        };
        Ok(Output {
            status: 0,
            stdout: body.into_bytes(),
        })
    }
}

/// Shared state of a running `moqui-egress` server.
pub struct EgressState {
    pub env: String,
    pub fixture_providers: bool,
    pub broker: Broker,
    pub draining: AtomicBool,
    pub budget_cap_micros: u64,
    pub budget_used_micros: AtomicU64,
    held_secrets: Mutex<Vec<String>>,
}

impl EgressState {
    #[must_use]
    pub fn new_lab(env: impl Into<String>, key: Vec<u8>, fixture_providers: bool, budget_cap_micros: u64) -> Self {
        let limits = Arc::new(Ledger::seed().expect("seed ResourceLimit catalog"));
        let issuer = LabFixtureIssuer;
        let held = issuer.held();
        let broker = Broker::new(key, Box::new(issuer), Box::new(LabFixtureExec), limits);
        // Seed dual-repo chunked migration fixtures: `acme/app` on Smithy, `acme/gh-app` on GitHub.
        let now = now_millis();
        broker.forge().set_stage("acme/app", ForgeStage::Smithy, None, now);
        broker.forge().set_stage(
            "acme/gh-app",
            ForgeStage::Github,
            Some("https://smithy.lab.local/acme/gh-app.git".into()),
            now,
        );
        Self {
            env: env.into(),
            fixture_providers,
            broker,
            draining: AtomicBool::new(false),
            budget_cap_micros,
            budget_used_micros: AtomicU64::new(0),
            held_secrets: Mutex::new(held),
        }
    }

    /// Seal a default lab grant for `run_id` / `attempt` (used by lab harness & tests).
    #[must_use]
    pub fn seal_lab_grant(&self, run_id: &str, attempt: u32, expires: i64) -> Grant {
        self.broker.seal(Grant {
            run_id: run_id.to_owned(),
            attempt,
            expires,
            operations: registry().iter().map(|op| op.id.to_owned()).collect(),
            repos: ["acme/app".to_owned(), "acme/gh-app".to_owned()].into_iter().collect(),
            jira_projects: ["ENG".to_owned()].into_iter().collect(),
            buckets: [("acme-logs".to_owned(), "logs/".to_owned())].into_iter().collect(),
            seal: String::new(),
        })
    }
}

/// Handle one HTTP request (`method`, `path`, `body`) and return `(status_code, json_body)`.
#[must_use]
pub fn handle_request(state: &EgressState, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    match (method, path) {
        ("GET", "/healthz") => (
            200,
            json!({
                "ok": true,
                "service": "moqui-egress",
                "env": state.env,
            }),
        ),
        ("GET", "/readyz") => {
            if state.draining.load(Ordering::Relaxed) {
                (503, json!({ "ready": false, "draining": true }))
            } else {
                (
                    200,
                    json!({
                        "ready": true,
                        "service": "moqui-egress",
                        "fixtureProviders": state.fixture_providers,
                        "operations": registry().iter().map(|op| op.id).collect::<Vec<_>>(),
                    }),
                )
            }
        }
        ("POST", "/v1/drain") => {
            state.draining.store(true, Ordering::Relaxed);
            (200, json!({ "draining": true }))
        }
        ("GET", "/v1/status") => (
            200,
            json!({
                "env": state.env,
                "fixtureProviders": state.fixture_providers,
                "operations": registry().iter().map(|op| op.id).collect::<Vec<_>>(),
                "budgetCapMicros": state.budget_cap_micros,
                "budgetUsedMicros": state.budget_used_micros.load(Ordering::Relaxed),
                "draining": state.draining.load(Ordering::Relaxed),
            }),
        ),
        ("POST", "/v1/cli") => handle_cli(state, body),
        ("POST", "/v1/provider/complete") => handle_provider_complete(state, body),
        ("GET", "/v1/forge/repos") => {
            let repos: Vec<Value> = state.broker.forge().list().iter().map(|p| p.to_json()).collect();
            (200, json!({ "ok": true, "repos": repos }))
        }
        ("POST", "/v1/forge/set") => handle_forge_set(state, body),
        ("POST", "/v1/forge/promote") => handle_forge_promote(state, body),
        ("POST", "/v1/forge/rollback") => handle_forge_rollback(state, body),
        _ => (404, json!({ "error": "not_found" })),
    }
}

fn parse_grant(v: &Value) -> Grant {
    let str_set = |key: &str| -> BTreeSet<String> {
        v[key]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
            .unwrap_or_default()
    };
    let buckets = v["buckets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|pair| {
                    let arr = pair.as_array()?;
                    Some((arr.first()?.as_str()?.to_owned(), arr.get(1)?.as_str()?.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    Grant {
        run_id: v["runId"].as_str().unwrap_or_default().to_owned(),
        attempt: v["attempt"].as_u64().unwrap_or(0) as u32,
        expires: v["expires"].as_i64().unwrap_or(0),
        operations: str_set("operations"),
        repos: str_set("repos"),
        jira_projects: str_set("jiraProjects"),
        buckets,
        seal: v["seal"].as_str().unwrap_or_default().to_owned(),
    }
}

fn parse_approval(v: &Value) -> Option<Approval> {
    if v.is_null() {
        return None;
    }
    Some(Approval {
        operation: v["operation"].as_str()?.to_owned(),
        digest: v["digest"].as_str()?.to_owned(),
        run_id: v["runId"].as_str()?.to_owned(),
        attempt: v["attempt"].as_u64()? as u32,
        nonce: v["nonce"].as_str()?.to_owned(),
        expires: v["expires"].as_i64()?,
        seal: v["seal"].as_str()?.to_owned(),
    })
}

fn handle_forge_set(state: &EgressState, body: &[u8]) -> (u16, Value) {
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({ "ok": false, "error": "invalid_json" }));
    };
    let Some(repo) = req["repo"].as_str() else {
        return (400, json!({ "ok": false, "error": "missing_repo" }));
    };
    let Some(stage_str) = req["stage"].as_str() else {
        return (400, json!({ "ok": false, "error": "missing_stage" }));
    };
    let stage = match ForgeStage::parse(stage_str) {
        Ok(s) => s,
        Err(e) => return (400, json!({ "ok": false, "error": e })),
    };
    let mirror = req["mirrorUrl"].as_str().map(ToOwned::to_owned);
    let policy = state.broker.forge().set_stage(repo, stage, mirror, now_millis());
    (200, json!({ "ok": true, "policy": policy.to_json() }))
}

fn handle_forge_promote(state: &EgressState, body: &[u8]) -> (u16, Value) {
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({ "ok": false, "error": "invalid_json" }));
    };
    let Some(repo) = req["repo"].as_str() else {
        return (400, json!({ "ok": false, "error": "missing_repo" }));
    };
    let preflight = MigrationPreflight {
        mirror_lag_commits: req["mirrorLagCommits"].as_u64().unwrap_or(0),
        target_ci_green: req["targetCiGreen"].as_bool().unwrap_or(true),
    };
    match state.broker.forge().promote(repo, &preflight, now_millis()) {
        Ok(policy) => (200, json!({ "ok": true, "policy": policy.to_json() })),
        Err(e) => (409, json!({ "ok": false, "error": e })),
    }
}

fn handle_forge_rollback(state: &EgressState, body: &[u8]) -> (u16, Value) {
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({ "ok": false, "error": "invalid_json" }));
    };
    let Some(repo) = req["repo"].as_str() else {
        return (400, json!({ "ok": false, "error": "missing_repo" }));
    };
    match state.broker.forge().rollback(repo, now_millis()) {
        Ok(policy) => (200, json!({ "ok": true, "policy": policy.to_json() })),
        Err(e) => (409, json!({ "ok": false, "error": e })),
    }
}

fn handle_cli(state: &EgressState, body: &[u8]) -> (u16, Value) {
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({ "error": "invalid_json" }));
    };
    let Some(operation) = req["operation"].as_str() else {
        return (400, json!({ "error": "missing_operation" }));
    };
    let caller = Caller {
        run_id: req["caller"]["runId"].as_str().unwrap_or_default().to_owned(),
        attempt: req["caller"]["attempt"].as_u64().unwrap_or(0) as u32,
        now: req["caller"]["now"].as_i64().unwrap_or_else(now_millis),
    };
    let grant = if req["grant"].is_null() && state.fixture_providers && req["labAutoGrant"].as_bool() == Some(true) {
        state.seal_lab_grant(&caller.run_id, caller.attempt, caller.now + 60_000)
    } else {
        parse_grant(&req["grant"])
    };
    let approval = parse_approval(&req["approval"]);
    let args = &req["args"];
    match state.broker.call(&caller, &grant, operation, args, approval.as_ref()) {
        Ok(result) => (200, json!({ "ok": true, "result": result })),
        Err(refusal) => (403, json!({ "ok": false, "refused": refusal.to_string() })),
    }
}

fn handle_provider_complete(state: &EgressState, body: &[u8]) -> (u16, Value) {
    if !state.fixture_providers {
        return (503, json!({ "ok": false, "error": "fixture_providers_disabled" }));
    }
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({ "ok": false, "error": "invalid_json" }));
    };
    let prompt = req["prompt"].as_str().unwrap_or_default();
    let model = req["model"].as_str().unwrap_or("fixture-model");
    let cost_micros = req["costMicros"].as_u64().unwrap_or(500);

    // D77 intake scan: refuse if prompt carries any held broker secret or token shape.
    let held = lock(&state.held_secrets).clone();
    if super::scan::holds(prompt, &held) {
        return (
            403,
            json!({ "ok": false, "error": "withheld_secret_in_intake" }),
        );
    }

    // CO-BUDGET check: atomically reserve spend up to budget_cap_micros.
    let mut prev = state.budget_used_micros.load(Ordering::Relaxed);
    loop {
        let next = prev.saturating_add(cost_micros);
        if next > state.budget_cap_micros {
            return (
                429,
                json!({
                    "ok": false,
                    "error": "budget_exceeded",
                    "budgetCapMicros": state.budget_cap_micros,
                    "budgetUsedMicros": prev,
                }),
            );
        }
        match state
            .budget_used_micros
            .compare_exchange_weak(prev, next, Ordering::SeqCst, Ordering::Relaxed)
        {
            Ok(_) => break,
            Err(actual) => prev = actual,
        }
    }

    let reply = format!("fixture[{model}]: ok ({} chars)", prompt.len());
    let out = json!({
        "ok": true,
        "model": model,
        "output": reply,
        "usage": {
            "inputTokens": (prompt.len() / 4).max(1),
            "outputTokens": 12,
            "costMicros": cost_micros,
        }
    });
    // D77 output scan before returning to runner.
    if super::scan::holds_in(&out, &held) {
        return (403, json!({ "ok": false, "error": "withheld_secret_in_output" }));
    }
    (200, out)
}

/// Serve one HTTP/1.1 connection with strict byte & timeout bounds.
pub fn serve_connection(mut stream: TcpStream, state: &EgressState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let mut header_end = None;
    let mut content_len = 0usize;

    while buf.len() < MAX_REQUEST_BYTES {
        let Ok(n) = stream.read(&mut tmp) else {
            break;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let head = String::from_utf8_lossy(&buf[..pos]);
                for line in head.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if buf.len() >= end.saturating_add(content_len) {
                break;
            }
        }
    }

    let Some(end) = header_end else {
        return;
    };
    let head = String::from_utf8_lossy(&buf[..end - 4]);
    let mut req_line = head.lines().next().unwrap_or_default().split_whitespace();
    let method = req_line.next().unwrap_or("GET");
    let raw_path = req_line.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");
    let body_end = end.saturating_add(content_len).min(buf.len());
    let body = &buf[end..body_end];

    let (status, payload) = handle_request(state, method, path, body);
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let json_bytes = payload.to_string();
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        json_bytes.len(),
        json_bytes
    );
    let _ = stream.write_all(resp.as_bytes());
}

/// Bind and serve `moqui-egress` on `addr` (e.g. `"0.0.0.0:8443"`).
pub fn serve(addr: &str, state: Arc<EgressState>) -> std::io::Result<()> {
    // limit: egress.server (bounded request bytes + single-connection accept loop)
    let listener = TcpListener::bind(addr)?;
    for incoming in listener.incoming() {
        let Ok(stream) = incoming else {
            continue;
        };
        serve_connection(stream, &state);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn egress_server_cli_provider_budget_d77_and_drain() {
        let state = EgressState::new_lab("lab", b"lab-key".to_vec(), true, 1_000);

        let (code, body) = handle_request(&state, "GET", "/readyz", b"");
        assert_eq!(code, 200);
        assert_eq!(body["ready"], json!(true));
        let ops = body["operations"].as_array().unwrap();
        assert!(ops.iter().any(|o| o == "smithy.mr.view"));
        assert!(ops.iter().any(|o| o == "gh.pr.view"));

        // Smithy CLI route works on Smithy-stage repo (`acme/app`) and strips extra upstream fields.
        let cli_req = json!({
            "caller": { "runId": "r1", "attempt": 1, "now": 1_800_000_000_000i64 },
            "labAutoGrant": true,
            "operation": "smithy.mr.view",
            "args": { "repo": "acme/app", "number": 7 }
        });
        let (code, body) = handle_request(&state, "POST", "/v1/cli", cli_req.to_string().as_bytes());
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["result"]["number"], json!(7));
        assert!(body["result"]["unregisteredExtra"].is_null());

        // `gh.pr.view` on a Smithy-stage repo (`acme/app`) is refused by ForgeStageDisallowed.
        let gh_on_smithy = json!({
            "caller": { "runId": "r1", "attempt": 1, "now": 1_800_000_000_000i64 },
            "labAutoGrant": true,
            "operation": "gh.pr.view",
            "args": { "repo": "acme/app", "number": 7 }
        });
        let (code, body) = handle_request(&state, "POST", "/v1/cli", gh_on_smithy.to_string().as_bytes());
        assert_eq!(code, 403, "{body}");

        // `gh.pr.view` on a GitHub-stage repo (`acme/gh-app`) succeeds, while `smithy.mr.view` is refused.
        let gh_on_gh = json!({
            "caller": { "runId": "r1", "attempt": 1, "now": 1_800_000_000_000i64 },
            "labAutoGrant": true,
            "operation": "gh.pr.view",
            "args": { "repo": "acme/gh-app", "number": 11 }
        });
        let (code, body) = handle_request(&state, "POST", "/v1/cli", gh_on_gh.to_string().as_bytes());
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["result"]["number"], json!(11));

        // Chunked promote github -> dual_github_primary -> dual_smithy_primary -> smithy and rollback.
        for want in ["dual_github_primary", "dual_smithy_primary", "smithy"] {
            let p = json!({ "repo": "acme/gh-app", "mirrorLagCommits": 0, "targetCiGreen": true });
            let (code, body) = handle_request(&state, "POST", "/v1/forge/promote", p.to_string().as_bytes());
            assert_eq!(code, 200, "{body}");
            assert_eq!(body["policy"]["stage"], json!(want));
        }
        // Now `gh.pr.view` on `acme/gh-app` is refused!
        let (code, _) = handle_request(&state, "POST", "/v1/cli", gh_on_gh.to_string().as_bytes());
        assert_eq!(code, 403);
        // Roll back one step to `dual_smithy_primary` -> read `gh.pr.view` works again.
        let rb = json!({ "repo": "acme/gh-app" });
        let (code, body) = handle_request(&state, "POST", "/v1/forge/rollback", rb.to_string().as_bytes());
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["policy"]["stage"], json!("dual_smithy_primary"));
        let (code, _) = handle_request(&state, "POST", "/v1/cli", gh_on_gh.to_string().as_bytes());
        assert_eq!(code, 200);

        // Provider complete blocks held secret on intake (D77).
        let leak_req = json!({ "prompt": format!("leak: {FIXTURE_SMITHY_TOKEN}"), "costMicros": 100 });
        let (code, body) = handle_request(&state, "POST", "/v1/provider/complete", leak_req.to_string().as_bytes());
        assert_eq!(code, 403);
        assert_eq!(body["error"], json!("withheld_secret_in_intake"));

        // Provider complete enforces CO-BUDGET ceiling.
        let ok_req = json!({ "prompt": "hello smithy", "costMicros": 600 });
        let (code, _) = handle_request(&state, "POST", "/v1/provider/complete", ok_req.to_string().as_bytes());
        assert_eq!(code, 200);
        let (code, body) = handle_request(&state, "POST", "/v1/provider/complete", ok_req.to_string().as_bytes());
        assert_eq!(code, 429);
        assert_eq!(body["error"], json!("budget_exceeded"));

        // Drain flips /readyz to 503.
        let (code, _) = handle_request(&state, "POST", "/v1/drain", b"");
        assert_eq!(code, 200);
        let (code, _) = handle_request(&state, "GET", "/readyz", b"");
        assert_eq!(code, 503);
    }
}
