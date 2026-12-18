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

//! The typed operations an agent can ask the broker for, in place of a CLI that holds a credential (plan 32 §3,
//! D67, D68, D70). The agent never gets the credential, a generic command or a proxy. It names a registered
//! operation and gives typed arguments. The broker:
//!
//! 1. finds the operation in the registry ([`routes::registry`]); an unknown name has no route;
//! 2. checks the grant: its seal, its run and attempt (as the supervisor saw them, not as the caller says), its expiry,
//!    the operation and the scope of each argument;
//! 3. checks a write's approval: one use, bound to the operation, the argument digest, the run, the attempt and an
//!    expiry;
//! 4. gets a credential from the issuer, builds the exact command line and runs it with an environment of fixed
//!    literals and that credential only;
//! 5. keeps only the registered result fields, drops the error output, and withholds a result or an argument that
//!    holds a credential value ([`scan`]).
//!
//! A CLI line from an agent maps to an operation in [`routes::map_cli`]; a line with no safe mapping is held and
//! names the missing operation.
//!
//! Plan 32 puts the registry in `crates/moqui-host/src/egress/`. It is here, with no transport, until the run channel
//! exists (decision row 56).

pub mod forge;
pub mod intake;
pub mod lease;
pub mod routes;
pub mod scan;
pub mod server;
pub mod vault_issuer;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};

use moqui_lib::sigv4::{hex, hmac, sha256_hex};
use moqui_lib::sync::lock;
use serde_json::{json, Map, Value};

/// A CLI the broker runs for an agent (`moqui` for Smithy, `gh` for per-repo GitHub chunks, `acli` for Jira, `aws` for S3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tool {
    Smithy,
    Gh,
    Acli,
    Aws,
}

impl Tool {
    /// The program name. The broker's `PATH` is fixed, so the name finds the pinned build.
    #[must_use]
    pub fn program(self) -> &'static str {
        match self {
            Self::Smithy => "moqui",
            Self::Gh => "gh",
            Self::Acli => "acli",
            Self::Aws => "aws",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "moqui" | "smithy" => Some(Self::Smithy),
            "gh" | "github" => Some(Self::Gh),
            "acli" => Some(Self::Acli),
            "aws" => Some(Self::Aws),
            _ => None,
        }
    }
}

/// What an operation does outside MR Moqui.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Reads only. The broker can run it again.
    Read,
    /// Changes something people outside the run see. Needs an approval and runs once per approval.
    Write,
}

/// The kinds of argument values. Each kind has a fixed check, so no value can become a flag, a path out of its scope
/// or a second command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `owner/name`, a Smithy repository.
    Repo,
    /// A positive whole number below 10^9.
    Number,
    /// A Jira work item key, `ABC-123`.
    JiraKey,
    /// An S3 bucket name.
    Bucket,
    /// An S3 key prefix.
    Prefix,
    /// A Smithy merge request or issue state: `open`, `closed`, `merged` or `all`.
    State,
    /// Free text up to 4000 characters, such as a comment body. It is passed as one `--flag=value` element.
    Text,
    /// A tool name: `moqui` (Smithy), `acli` or `aws`.
    Tool,
}

/// One argument of an operation.
#[derive(Clone, Copy, Debug)]
pub struct Arg {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

/// What the broker does to answer an operation.
#[derive(Clone, Copy)]
pub enum Run {
    /// Run the tool with the command line `argv` builds from the checked arguments. Its standard output is JSON.
    Json(fn(&Args) -> Vec<String>),
    /// As [`Run::Json`], but the output is one URL under `prefix`, returned as `{"url": …}`.
    Url(fn(&Args) -> Vec<String>, &'static str),
    /// Answer from the issuer: is the broker signed in for the tool. No command runs.
    Status,
}

/// One registered operation (plan 32 §3): its request schema, scope, effect, result projection, retry rule and cost.
#[derive(Clone, Copy)]
pub struct Operation {
    pub id: &'static str,
    pub tool: Tool,
    pub effect: Effect,
    pub args: &'static [Arg],
    pub run: Run,
    /// The result fields the agent gets, as paths: `title`, `author.login`, `Contents[].Key`, `[].number` (a list
    /// at the top). A path ends at a string, number, boolean or null; any other value there is dropped.
    pub fields: &'static [&'static str],
    /// The broker may run the same call again after a failure that did not reach the tool.
    pub retry: bool,
    /// Units charged to the run's budget for one call.
    pub cost: u32,
}

impl fmt::Debug for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Operation")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Checked argument values, by name.
#[derive(Clone, Debug, Default)]
pub struct Args(BTreeMap<&'static str, Value>);

impl Args {
    /// A string argument; empty when it is not set.
    #[must_use]
    pub fn str(&self, name: &str) -> &str {
        self.0.get(name).and_then(Value::as_str).unwrap_or("")
    }

    /// A number argument as text; empty when it is not set.
    #[must_use]
    pub fn num(&self, name: &str) -> String {
        self.0
            .get(name)
            .and_then(Value::as_u64)
            .map(|n| n.to_string())
            .unwrap_or_default()
    }

    /// Is the argument set.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

/// The run that sends a call, as the supervisor saw it on the run channel. The caller cannot set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub run_id: String,
    pub attempt: u32,
    /// Milliseconds since the epoch, from the broker's clock.
    pub now: i64,
}

/// What one run may ask the broker for. Only the broker seals it ([`Broker::seal`]); a change after the seal fails
/// the check.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grant {
    pub run_id: String,
    pub attempt: u32,
    /// Milliseconds since the epoch.
    pub expires: i64,
    pub operations: BTreeSet<String>,
    /// `owner/name` repositories.
    pub repos: BTreeSet<String>,
    /// Jira project keys.
    pub jira_projects: BTreeSet<String>,
    /// `(bucket, prefix)`: a key prefix must start with the granted prefix.
    pub buckets: BTreeSet<(String, String)>,
    pub seal: String,
}

impl Grant {
    fn canonical(&self) -> String {
        let set = |s: &BTreeSet<String>| Value::from(s.iter().cloned().collect::<Vec<_>>()).to_string();
        let buckets: Vec<Value> = self.buckets.iter().map(|(b, p)| json!([b, p])).collect();
        format!(
            "grant\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            Value::from(self.run_id.as_str()),
            self.attempt,
            self.expires,
            set(&self.operations),
            set(&self.repos),
            set(&self.jira_projects),
            Value::from(buckets),
        )
    }
}

/// A person's approval of one write (plan 32 §6). In production a paired device signs it; here the broker's key
/// seals it (decision row 57). It is good for one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub operation: String,
    /// SHA-256 of the canonical arguments.
    pub digest: String,
    pub run_id: String,
    pub attempt: u32,
    pub nonce: String,
    pub expires: i64,
    pub seal: String,
}

impl Approval {
    fn canonical(&self) -> String {
        format!(
            "approval\n{}\n{}\n{}\n{}\n{}\n{}",
            Value::from(self.operation.as_str()),
            self.digest,
            Value::from(self.run_id.as_str()),
            self.attempt,
            Value::from(self.nonce.as_str()),
            self.expires
        )
    }
}

/// A credential for one call: the environment entries the tool reads, and every secret value in them.
#[derive(Clone)]
pub struct Credential {
    pub env: Vec<(&'static str, String)>,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.env.iter().map(|(name, _)| *name).collect();
        f.debug_struct("Credential").field("env", &names).finish()
    }
}

/// Where the broker gets credentials: a vault lease or a short-lived issuer in production, a fake issuer in tests.
pub trait Issuer: Send + Sync {
    /// A credential for one call with the tool.
    ///
    /// # Errors
    /// The tool has no credential, or the issuer failed. The text holds no secret value.
    fn issue(&self, tool: Tool) -> Result<Credential, String>;

    /// Is the broker signed in for the tool.
    fn signed_in(&self, tool: Tool) -> bool;

    /// Every value this issuer gave out that is still live, to withhold from results.
    fn held(&self) -> Vec<String>;
}

/// The result of a command.
#[derive(Clone, Debug, Default)]
pub struct Output {
    pub status: i32,
    pub stdout: Vec<u8>,
}

/// How the broker runs a command line: a process in production ([`Spawn`]), a fake in tests.
pub trait Exec: Send + Sync {
    /// Runs `program` with `args` and exactly the environment `env`.
    ///
    /// # Errors
    /// The command did not start.
    fn run(&self, program: &str, args: &[String], env: &[(String, String)]) -> Result<Output, String>;
}

/// Runs the tool as a child process. Its environment holds only `env`; stdin is closed and stderr is dropped, so a
/// provider error body never comes back.
#[derive(Debug, Clone)]
pub struct Spawn;

impl Exec for Spawn {
    fn run(&self, program: &str, args: &[String], env: &[(String, String)]) -> Result<Output, String> {
        use std::process::{Command, Stdio};
        // limit: broker.call (reserved in Broker::call before this runs)
        let out = Command::new(program)
            .args(args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("{program} did not start: {}", e.kind()))?;
        Ok(Output {
            status: out.status.code().unwrap_or(-1),
            stdout: out.stdout,
        })
    }
}

/// The fixed environment of every tool run. `HOME` is an empty directory the broker owns, so no stored sign-in is
/// found.
const BASE_ENV: [(&str, &str); 6] = [
    ("PATH", "/usr/local/bin:/usr/bin:/bin"),
    ("HOME", "/var/empty"),
    ("LANG", "C.UTF-8"),
    ("NO_COLOR", "1"),
    ("MOQUI_NO_PROMPT", "1"),
    ("AWS_PAGER", ""),
];

/// Why the broker refused a call. The text names an operation or an argument, never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No registered operation has this name.
    NoRoute(String),
    /// The grant's seal does not match: it was changed or made outside the broker.
    BadGrant,
    /// The grant is for another run or attempt.
    OtherRun,
    Expired,
    /// The grant does not list the operation.
    NotGranted(String),
    BadArgument(String),
    /// The argument's value is outside the grant's scope.
    OutOfScope(String),
    NeedsApproval,
    /// The approval's seal, operation, arguments, run, attempt or expiry does not match.
    BadApproval,
    /// The approval was used before.
    ApprovalUsed,
    /// The issuer gave no credential.
    NoCredential,
    /// The command failed or gave output of the wrong shape. Its output is dropped.
    Upstream,
    /// A result or an argument holds a credential value.
    Withheld,
    /// The limit catalog refused the call (plan 34 section 1): no row, or the run or cell is at its bound.
    Limit(String),
    /// The repository's current forge migration stage does not allow this forge operation (plan 17 SC-1).
    ForgeStageDisallowed {
        repo: String,
        stage: String,
        operation: String,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRoute(op) => write!(f, "no route: {op} is not a registered operation"),
            Self::BadGrant => f.write_str("the grant's seal does not match"),
            Self::OtherRun => f.write_str("the grant is for another run or attempt"),
            Self::Expired => f.write_str("the grant expired"),
            Self::NotGranted(op) => write!(f, "the grant does not allow {op}"),
            Self::BadArgument(name) => write!(f, "argument {name} is not valid"),
            Self::OutOfScope(name) => write!(f, "argument {name} is outside the grant"),
            Self::NeedsApproval => f.write_str("this operation needs an approval"),
            Self::BadApproval => f.write_str("the approval does not match this call"),
            Self::ApprovalUsed => f.write_str("the approval was used before"),
            Self::NoCredential => f.write_str("the broker has no credential for this tool"),
            Self::Upstream => f.write_str("the operation failed"),
            Self::Withheld => f.write_str("the result was withheld: it holds a credential value"),
            Self::Limit(text) => write!(f, "over a resource limit: {text}"),
            Self::ForgeStageDisallowed { repo, stage, operation } => write!(
                f,
                "forge stage {stage} for repo {repo} does not allow {operation}"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// The trusted component that holds the credentials and runs the operations (plan 32 §2, §3).
pub struct Broker {
    key: Vec<u8>,
    issuer: Box<dyn Issuer>,
    exec: Box<dyn Exec>,
    limits: Arc<crate::limits::Ledger>,
    forge: Arc<forge::ForgeRouter>,
    used: Mutex<HashSet<String>>,
    audit: Mutex<Vec<String>>,
}

impl fmt::Debug for Broker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Broker").finish_non_exhaustive()
    }
}

impl Broker {
    /// A broker with its sealing key, issuer, command runner and the ledger that admits each call
    /// ([`crate::limits::BROKER_CALL`]).
    #[must_use]
    pub fn new(key: Vec<u8>, issuer: Box<dyn Issuer>, exec: Box<dyn Exec>, limits: Arc<crate::limits::Ledger>) -> Self {
        Self {
            key,
            issuer,
            exec,
            limits,
            forge: Arc::new(forge::ForgeRouter::default()),
            used: Mutex::default(),
            audit: Mutex::default(),
        }
    }

    /// Attach a shared per-repo forge router (`github` ⇄ `smithy` chunked migration).
    #[must_use]
    pub fn with_forge_router(mut self, forge: Arc<forge::ForgeRouter>) -> Self {
        self.forge = forge;
        self
    }

    /// Access the per-repo forge router.
    #[must_use]
    pub fn forge(&self) -> &Arc<forge::ForgeRouter> {
        &self.forge
    }

    fn mac(&self, text: &str) -> String {
        hex(&hmac(&self.key, text))
    }

    /// Seals a grant. Only the trusted side calls this.
    #[must_use]
    pub fn seal(&self, mut grant: Grant) -> Grant {
        grant.seal = self.mac(&grant.canonical());
        grant
    }

    /// Seals an approval of `operation` with `args` for the grant's run and attempt. Only the trusted side calls
    /// this, after a person approves the exact call.
    #[must_use]
    pub fn approve(&self, grant: &Grant, operation: &str, args: &Value, nonce: &str, expires: i64) -> Approval {
        let mut approval = Approval {
            operation: operation.to_string(),
            digest: digest(args),
            run_id: grant.run_id.clone(),
            attempt: grant.attempt,
            nonce: nonce.to_string(),
            expires,
            seal: String::new(),
        };
        approval.seal = self.mac(&approval.canonical());
        approval
    }

    /// The audit lines so far: operation, run, outcome and argument digest. No values.
    #[must_use]
    pub fn audit(&self) -> Vec<String> {
        lock(&self.audit).clone()
    }

    fn record(&self, caller: &Caller, operation: &str, args: &Value, outcome: &str) {
        let line = format!(
            "{operation} run={} attempt={} args={} {outcome}",
            caller.run_id,
            caller.attempt,
            digest(args)
        );
        lock(&self.audit).push(line);
    }

    /// Runs one operation for the caller's run.
    ///
    /// # Errors
    /// A [`Refusal`]: the call had no route, the grant or approval did not allow it, or the result was withheld.
    pub fn call(
        &self,
        caller: &Caller,
        grant: &Grant,
        operation: &str,
        args: &Value,
        approval: Option<&Approval>,
    ) -> Result<Value, Refusal> {
        let result = self.call_inner(caller, grant, operation, args, approval);
        let outcome = match &result {
            Ok(_) => "ok".to_string(),
            Err(refusal) => format!("refused: {refusal}"),
        };
        self.record(caller, operation, args, &outcome);
        result
    }

    fn call_inner(
        &self,
        caller: &Caller,
        grant: &Grant,
        operation: &str,
        args: &Value,
        approval: Option<&Approval>,
    ) -> Result<Value, Refusal> {
        let op = routes::find(operation).ok_or_else(|| Refusal::NoRoute(operation.to_string()))?;
        if !moqui_lib::codec::constant_time_eq(grant.seal.as_bytes(), self.mac(&grant.canonical()).as_bytes()) {
            return Err(Refusal::BadGrant);
        }
        if grant.run_id != caller.run_id || grant.attempt != caller.attempt {
            return Err(Refusal::OtherRun);
        }
        if caller.now >= grant.expires {
            return Err(Refusal::Expired);
        }
        if !grant.operations.contains(op.id) {
            return Err(Refusal::NotGranted(op.id.to_string()));
        }
        let checked = check_args(op, args)?;
        check_scope(op, &checked, grant)?;
        if matches!(op.tool, Tool::Smithy | Tool::Gh) && checked.has("repo") {
            let repo = checked.str("repo");
            if !self.forge.allows(repo, op.tool, op.effect) {
                return Err(Refusal::ForgeStageDisallowed {
                    repo: repo.to_owned(),
                    stage: self.forge.stage_of(repo).as_str().to_owned(),
                    operation: op.id.to_owned(),
                });
            }
        }
        let held = self.issuer.held();
        if checked
            .0
            .values()
            .filter_map(Value::as_str)
            .any(|v| scan::holds(v, &held))
        {
            return Err(Refusal::Withheld);
        }
        if op.effect == Effect::Write {
            let approval = approval.ok_or(Refusal::NeedsApproval)?;
            self.take_approval(caller, op, args, approval)?;
        }
        let (argv, url_prefix) = match op.run {
            Run::Status => {
                let tool = Tool::parse(checked.str("tool")).ok_or_else(|| Refusal::BadArgument("tool".into()))?;
                return Ok(json!({"tool": tool.program(), "signedIn": self.issuer.signed_in(tool)}));
            }
            Run::Json(argv) => (argv(&checked), None),
            Run::Url(argv, prefix) => (argv(&checked), Some(prefix)),
        };
        // One in-flight slot and one call in the window, for the cell and the run. A write's retry under the same
        // approval reuses its booking.
        let effect_key = approval.map(|a| format!("broker:{}", a.nonce)).unwrap_or_default();
        let chain = [
            crate::limits::Scope::cell(),
            crate::limits::Scope::new("run", &caller.run_id),
        ];
        let asks = [
            crate::limits::Ask::work("in-flight", 1),
            crate::limits::Ask::work("calls", 1),
        ];
        let booking = self
            .limits
            .reserve(&crate::limits::BROKER_CALL, &chain, &asks, &effect_key, caller.now)
            .map_err(|refusal| Refusal::Limit(refusal.to_string()))?;
        let _held = Held(&self.limits, booking.id);
        let credential = self.issuer.issue(op.tool).map_err(|_| Refusal::NoCredential)?;
        let mut held = held;
        held.extend(credential.env.iter().map(|(_, v)| v.clone()));
        let env: Vec<(String, String)> = BASE_ENV
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .chain(credential.env.into_iter().map(|(k, v)| (k.to_string(), v)))
            .collect();
        let out = self
            .exec
            .run(op.tool.program(), &argv, &env)
            .map_err(|_| Refusal::Upstream)?;
        if out.status != 0 {
            return Err(Refusal::Upstream);
        }
        let text = String::from_utf8(out.stdout).map_err(|_| Refusal::Upstream)?;
        let result = match url_prefix {
            Some(prefix) => {
                let url = text.trim();
                if !url.starts_with(prefix) || url.contains(char::is_whitespace) || url.len() > 400 {
                    return Err(Refusal::Upstream);
                }
                json!({"url": url})
            }
            None => {
                let value: Value = serde_json::from_str(&text).map_err(|_| Refusal::Upstream)?;
                project(&value, op.fields)
            }
        };
        if scan::holds_in(&result, &held) {
            return Err(Refusal::Withheld);
        }
        Ok(result)
    }

    fn take_approval(&self, caller: &Caller, op: &Operation, args: &Value, approval: &Approval) -> Result<(), Refusal> {
        let sealed =
            moqui_lib::codec::constant_time_eq(approval.seal.as_bytes(), self.mac(&approval.canonical()).as_bytes());
        if !sealed
            || approval.operation != op.id
            || !moqui_lib::codec::constant_time_eq(approval.digest.as_bytes(), digest(args).as_bytes())
            || approval.run_id != caller.run_id
            || approval.attempt != caller.attempt
            || caller.now >= approval.expires
        {
            return Err(Refusal::BadApproval);
        }
        if !lock(&self.used).insert(approval.nonce.clone()) {
            return Err(Refusal::ApprovalUsed);
        }
        Ok(())
    }
}

/// Releases a broker booking when the call ends.
struct Held<'a>(&'a crate::limits::Ledger, String);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.release(&self.1);
    }
}

/// SHA-256 of the arguments' canonical JSON (keys in order).
#[must_use]
pub fn digest(args: &Value) -> String {
    sha256_hex(canonical_json(args).as_bytes())
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| format!("{}:{}", Value::from(k.as_str()), canonical_json(&map[k.as_str()])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(canonical_json).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// Checks the arguments against the operation's schema. An unknown name, a missing required one or a value of the
/// wrong shape is refused.
fn check_args(op: &Operation, args: &Value) -> Result<Args, Refusal> {
    let empty = Map::new();
    let map = match args {
        Value::Object(map) => map,
        Value::Null => &empty,
        _ => return Err(Refusal::BadArgument("(arguments)".into())),
    };
    if let Some(name) = map.keys().find(|k| !op.args.iter().any(|a| a.name == k.as_str())) {
        return Err(Refusal::BadArgument(name.clone()));
    }
    let mut out = Args::default();
    for arg in op.args {
        match map.get(arg.name) {
            None if arg.required => return Err(Refusal::BadArgument(arg.name.into())),
            None => {}
            Some(value) => {
                if !valid(arg.kind, value) {
                    return Err(Refusal::BadArgument(arg.name.into()));
                }
                out.0.insert(arg.name, value.clone());
            }
        }
    }
    Ok(out)
}

fn name_part(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && !s.starts_with(['-', '.'])
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid(kind: Kind, value: &Value) -> bool {
    if kind == Kind::Number {
        return value.as_u64().is_some_and(|n| (1..1_000_000_000).contains(&n));
    }
    let Some(s) = value.as_str() else { return false };
    match kind {
        Kind::Repo => s
            .split_once('/')
            .is_some_and(|(owner, name)| name_part(owner) && name_part(name)),
        Kind::JiraKey => s.split_once('-').is_some_and(|(project, n)| {
            (2..=10).contains(&project.len())
                && project.starts_with(|c: char| c.is_ascii_uppercase())
                && project
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && (1..=9).contains(&n.len())
                && n.chars().all(|c| c.is_ascii_digit())
        }),
        Kind::Bucket => {
            (3..=63).contains(&s.len())
                && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                && s.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
                && !s.contains("..")
        }
        Kind::Prefix => {
            s.len() <= 512
                && !s.starts_with(['-', '/'])
                && !s.split('/').any(|seg| seg == ".." || seg == ".")
                && !s.chars().any(char::is_control)
        }
        Kind::State => matches!(s, "open" | "closed" | "merged" | "all"),
        Kind::Text => !s.is_empty() && s.chars().count() <= 4000 && !s.contains('\0'),
        Kind::Tool => Tool::parse(s).is_some(),
        Kind::Number => false,
    }
}

/// Checks each scoped argument against the grant: the repository, the Jira project, the bucket and prefix.
fn check_scope(op: &Operation, args: &Args, grant: &Grant) -> Result<(), Refusal> {
    for arg in op.args {
        if !args.has(arg.name) {
            continue;
        }
        let ok = match arg.kind {
            Kind::Repo => grant.repos.contains(args.str(arg.name)),
            Kind::JiraKey => args
                .str(arg.name)
                .split_once('-')
                .is_some_and(|(project, _)| grant.jira_projects.contains(project)),
            Kind::Bucket => {
                let bucket = args.str(arg.name);
                let prefix = args.str("prefix");
                grant
                    .buckets
                    .iter()
                    .any(|(b, p)| b == bucket && prefix.starts_with(p.as_str()))
            }
            _ => true,
        };
        if !ok {
            return Err(Refusal::OutOfScope(arg.name.into()));
        }
    }
    Ok(())
}

/// One step of a result path.
#[derive(Default)]
struct Shape(BTreeMap<String, (bool, Shape)>);

impl Shape {
    fn of(paths: &[&str]) -> Self {
        let mut root = Self::default();
        for path in paths {
            let mut node = &mut root;
            for seg in path.split('.') {
                let (key, list) = seg.strip_suffix("[]").map_or((seg, false), |k| (k, true));
                node = &mut node.0.entry(key.to_string()).or_insert((list, Self::default())).1;
            }
        }
        root
    }

    fn apply(&self, value: &Value) -> Option<Value> {
        if self.0.is_empty() {
            return matches!(
                value,
                Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null
            )
            .then(|| value.clone());
        }
        if let Some((true, inner)) = self.0.get("") {
            let Value::Array(items) = value else { return None };
            return Some(Value::Array(
                items.iter().filter_map(|item| inner.apply(item)).collect(),
            ));
        }
        let Value::Object(map) = value else { return None };
        let mut out = Map::new();
        for (key, (list, inner)) in &self.0 {
            let Some(field) = map.get(key) else { continue };
            let picked = if *list {
                let Value::Array(items) = field else { continue };
                Some(Value::Array(
                    items.iter().filter_map(|item| inner.apply(item)).collect(),
                ))
            } else {
                inner.apply(field)
            };
            if let Some(picked) = picked {
                out.insert(key.clone(), picked);
            }
        }
        Some(Value::Object(out))
    }
}

/// Keeps only the registered result fields.
#[must_use]
pub fn project(value: &Value, fields: &[&str]) -> Value {
    Shape::of(fields).apply(value).unwrap_or(Value::Null)
}

#[cfg(test)]
mod intake_tests;
#[cfg(test)]
#[path = "sec_tests.rs"]
mod sec_tests;
