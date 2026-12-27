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

//! `org.moqui.devaide.VcsServices`: the git of a root (plans/archive/design-dev-aide.md 4.5 and 4.6): status, diffs and the log;
//! stage, unstage and discard by file; commit with the current task's trailer and the `Activity:` trailers of the
//! activities it delivers (plans/archive/Dev-HEMP.md H21), on a shared dev server the user as author and the server's
//! git identity as committer, on one developer's the repository's git identity as both;
//! fetch, pull (fast-forward only) and push; switch and create a branch; and Publish (D18): the site component's
//! changes staged, committed and pushed, to the publish branch when one is set (question 15), with the activities
//! offered from what changed (`crate::activity`).
//! Network commands answer git's own message on failure; in shared mode they are off until an admin enables them.

// hemp: dev-aide:outline/Changes
use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::audit::{self, Write};
use crate::git::{self, Mode};
use crate::roots::{Root, RootKind};
use crate::tier::Tier;
use crate::workspace::{flag, json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_status), get_status)?;
    registry.service_function(moqui_core::service_location!(get_diff), get_diff)?;
    registry.service_function(moqui_core::service_location!(get_log), get_log)?;
    registry.service_function(moqui_core::service_location!(get_commit), get_commit)?;
    registry.service_function(moqui_core::service_location!(stage_files), stage_files)?;
    registry.service_function(moqui_core::service_location!(unstage_files), unstage_files)?;
    registry.service_function(moqui_core::service_location!(discard_files), discard_files)?;
    registry.service_function(moqui_core::service_location!(commit_changes), commit_changes)?;
    registry.service_function(moqui_core::service_location!(fetch_remote), fetch_remote)?;
    registry.service_function(moqui_core::service_location!(pull_remote), pull_remote)?;
    registry.service_function(moqui_core::service_location!(push_remote), push_remote)?;
    registry.service_function(moqui_core::service_location!(switch_branch), switch_branch)?;
    registry.service_function(moqui_core::service_location!(create_branch), create_branch)?;
    registry.service_function(moqui_core::service_location!(init_repository), init_repository)?;
    registry.service_function(moqui_core::service_location!(publish_site), publish_site)?;
    registry.service_function(moqui_core::service_location!(set_current_task), set_current_task)
}

/// The preference with a root's current task (`DEV_AIDE_CURRENT_TASK.<rootId>`), whose trailer a commit gets.
pub const CURRENT_TASK: &str = "DEV_AIDE_CURRENT_TASK";
/// The publish branch an admin set for a user (question 15), a name or a pattern with `{user}`.
pub const PUBLISH_BRANCH: &str = "DEV_AIDE_PUBLISH_BRANCH";

pub(crate) fn git_root<'a>(context: &'a Context, parameters: &Parameters) -> Result<&'a Root, LibError> {
    let root = context.root(&text(parameters, "rootId"))?;
    if root.kind != RootKind::Git {
        return Err(LibError::new(format!("{} is not a git repository", root.label)));
    }
    Ok(root)
}

/// The git repository a write goes to: for the extend tier, a site component's, as it writes only inside site components
/// (plans/archive/design-dev-aide.md 3.4); `what` names the write in the refusal.
pub(crate) fn git_write_root<'a>(
    context: &'a Context,
    parameters: &Parameters,
    what: &str,
) -> Result<&'a Root, LibError> {
    let root = git_root(context, parameters)?;
    if context.tier == Tier::Extend && root.upstream {
        return Err(LibError::new(format!(
            "{} is upstream; the extend tier {what} only in site components",
            root.label
        )));
    }
    Ok(root)
}

/// The paths of a `paths` parameter (a list, or comma-separated text), each confined to the root.
pub(crate) fn paths(context: &Context, root: &Root, parameters: &Parameters) -> Result<Vec<String>, LibError> {
    let listed: Vec<String> = match parameters.get("paths") {
        Some(Value::List(items)) => items.iter().map(moqui_lib::object::to_plain_string).collect(),
        Some(other) => moqui_lib::object::to_plain_string(other)
            .split(',')
            .map(|path| path.trim().to_string())
            .collect(),
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for path in listed.into_iter().filter(|path| !path.is_empty()) {
        out.push(context.resolve(root, &path)?.relative);
    }
    if out.is_empty() {
        return Err(LibError::new("no paths"));
    }
    Ok(out)
}

/// The author of a commit. On a shared dev server, the logged-in user's name and email (D19: a shared server names who
/// made each commit); on a dev instance of one developer, none, so git takes the repository's own identity
/// (`user.name`, `user.email`): the developer's, which a release's author audit knows, where the signed-in user may be a
/// demo account. [`user_author`] decides.
pub(crate) fn author_env(context: &Context) -> Vec<(&'static str, String)> {
    if !context.settings.shared {
        return Vec::new();
    }
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let row = context
        .facade
        .find("moqui.security.UserAccount")
        .and_then(|find| find.eq("userId", Value::string(&user)).one())
        .ok()
        .flatten();
    let field = |name: &str| {
        row.as_ref()
            .and_then(|row| row.get(name))
            .map(moqui_lib::object::to_plain_string)
            .filter(|value| !value.is_empty())
    };
    user_author(
        context.settings.shared,
        field("userFullName").or_else(|| field("username")),
        field("emailAddress"),
    )
}

/// The name and email of a `git var GIT_AUTHOR_IDENT` line (`Name <email> 1700000000 +0000`), when it reads.
fn ident_parts(line: &str) -> Option<(String, String)> {
    let (name, rest) = line.trim().split_once(" <")?;
    let (email, _) = rest.split_once('>')?;
    Some((name.trim().to_string(), email.to_string()))
}

/// The author environment for git: the user's `name` and `email` on a `shared` dev server, else nothing (git's own
/// identity of the repository).
fn user_author(shared: bool, name: Option<String>, email: Option<String>) -> Vec<(&'static str, String)> {
    if !shared {
        return Vec::new();
    }
    let mut env = Vec::new();
    if let Some(name) = name {
        env.push(("GIT_AUTHOR_NAME", name));
    }
    if let Some(email) = email {
        env.push(("GIT_AUTHOR_EMAIL", email));
    }
    env
}

pub(crate) fn network_allowed(context: &Context) -> Result<(), LibError> {
    if context.settings.shared && !context.settings.network_git {
        return Err(LibError::new(
            "Network git commands are off on this shared dev server until an admin enables them in Dev AIDE Settings",
        ));
    }
    Ok(())
}

/// The environment variables stored tokens reach git's credential helpers by, never their argv: the root's token, then
/// the group servers' the user let git have (plans/archive/design-dev-aide.md 21.2), each for its own host.
const TOKEN_USER_ENVS: [&str; 4] = [
    "MOQUI_DEV_AIDE_GIT_USERNAME",
    "MOQUI_DEV_AIDE_GIT_USERNAME_2",
    "MOQUI_DEV_AIDE_GIT_USERNAME_3",
    "MOQUI_DEV_AIDE_GIT_USERNAME_4",
];
const TOKEN_ENVS: [&str; 4] = [
    "MOQUI_DEV_AIDE_GIT_TOKEN",
    "MOQUI_DEV_AIDE_GIT_TOKEN_2",
    "MOQUI_DEV_AIDE_GIT_TOKEN_3",
    "MOQUI_DEV_AIDE_GIT_TOKEN_4",
];

/// A stored HTTPS token and the remote it is for.
struct StoredToken {
    username: String,
    token: String,
    /// The scheme, host and port it is for ([`url_prefix`]); empty when stored without one.
    url_prefix: String,
}

/// A shared server's token for `root` (D19, `DevAideCredential`): the user's own HTTPS token, else the root's deploy
/// token; `None` when an admin set neither, and git's own helpers and SSH agent answer.
fn stored_token(context: &Context, root: &Root) -> Option<StoredToken> {
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    // `Some(None)`: one is stored that could not be decrypted (logged), so no other is used in its place
    let find = |user_id: Option<&str>| {
        let mut find = context
            .facade
            .find("moqui.dev.DevAideCredential")
            .ok()?
            .eq("rootId", Value::string(&root.id));
        find = match user_id {
            Some(user_id) => find.eq("userId", Value::string(user_id)),
            None => find.eq("userId", Value::Null),
        };
        let row = find.list().ok()?.into_values().into_iter().next()?;
        let field = |name: &str| {
            row.get(name)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        let token = match row.secret_text("token") {
            Ok(token) => token?,
            Err(err) => {
                tracing::error!("Dev AIDE git token for {}: {err}", root.id);
                return Some(None);
            }
        };
        Some(Some(StoredToken {
            username: field("username"),
            token,
            url_prefix: field("urlPrefix"),
        }))
    };
    (!user.is_empty())
        .then(|| find(Some(&user)))
        .flatten()
        .or_else(|| find(None))
        .flatten()
}

/// The group server tokens of the current user that Connect let git have (`useForGit`), each with its host.
fn server_tokens(context: &Context) -> Vec<StoredToken> {
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    if user.is_empty() {
        return Vec::new();
    }
    let rows = context
        .facade
        .find("moqui.dev.DevAideCredential")
        .and_then(|find| {
            find.eq("userId", Value::string(&user))
                .eq("useForGit", Value::string("Y"))
                .list()
        })
        .map(|rows| rows.into_values())
        .unwrap_or_default();
    rows.iter()
        .filter(|row| !moqui_lib::object::to_plain_string(row.get("serverId").unwrap_or(&Value::Null)).is_empty())
        .filter_map(|row| {
            let field = |name: &str| {
                row.get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let token = row.secret_text("token").unwrap_or_else(|err| {
                tracing::error!("Dev AIDE git token for {}: {err}", field("urlPrefix"));
                None
            })?;
            Some(StoredToken {
                username: Some(field("username"))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| moqui_core::user::current_username().ok().flatten().unwrap_or_default()),
                token,
                url_prefix: field("urlPrefix"),
            })
        })
        .filter(|stored| !stored.url_prefix.is_empty())
        .collect()
}

/// The arguments before a network command and its environment: with stored tokens, git's credential helpers are
/// replaced by one per token that answers it from the environment for its host only (`!` helpers run in git's own
/// shell, on Windows too): the root's token, then the group servers'.
fn credential_args(context: &Context, root: &Root) -> (Vec<String>, Vec<(&'static str, String)>) {
    let mut tokens = Vec::new();
    match stored_token(context, root) {
        Some(stored) if !stored.url_prefix.is_empty() => tokens.push(stored),
        Some(_) => tracing::warn!(
            "Dev AIDE git token for {} has no remote it is for: store it again to use it",
            root.id
        ),
        None => {}
    }
    tokens.extend(server_tokens(context));
    let (mut argv, mut env) = (Vec::new(), Vec::new());
    for (index, stored) in tokens.into_iter().take(TOKEN_ENVS.len()).enumerate() {
        let (args, vars) = token_helper(&stored.url_prefix, stored.username, stored.token, index);
        if argv.is_empty() {
            argv.extend(args);
        } else {
            // the reset of the helpers is once, before the first
            argv.extend(args.into_iter().skip(2));
        }
        env.extend(vars);
    }
    (argv, env)
}

/// A web URL a token may go to, parsed by the `url` crate: `https`, or `http` only to a loopback IP literal
/// (`127.0.0.1`, `[::1]`; not a name such as `localhost`, which a hosts file or a resolver may send elsewhere), and no
/// `\` anywhere (which a browser and git read as `/` and a hand-written split may not). A user part is left for the
/// caller to refuse or strip.
pub(crate) fn web_url(text: &str) -> Option<url::Url> {
    let text = text.trim();
    if text.contains('\\') || text.chars().any(char::is_control) {
        return None;
    }
    let parsed = url::Url::parse(text).ok()?;
    let loopback = match parsed.host()? {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(_) => false,
    };
    (parsed.scheme() == "https" || (parsed.scheme() == "http" && loopback)).then_some(parsed)
}

/// [`web_url`] with no user part: what a server hands back to be stored, shown or given to git.
pub(crate) fn checked_url(text: &str) -> Result<url::Url, LibError> {
    let parsed = web_url(text).ok_or_else(|| {
        LibError::new(format!(
            "{} is not an https address (http only for 127.0.0.1)",
            hide_logins(text)
        ))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LibError::new(format!("{} carries a user part", hide_logins(text))));
    }
    Ok(parsed)
}

/// The forms of a remote URL [`checked_remote`] takes, as regular expressions over the whole text, and the same ones
/// moq's `template_remote` (scripts/moq/components.sh) matches with `[[ =~ ]]`: a user is letters, digits, `.`, `_` and
/// `-`, not first a `-` or a `.`; a host a dotted name or an IPv4 address (not first a `-`; `[::1]` for a scheme
/// form); a path letters, digits and `._~/:@+-`, first a letter, a digit or one of `._~+` (or `/` in the scp-like
/// form). No `%`, `?`, `#`,
/// whitespace or `\` anywhere, so what git is given is what was checked.
pub(crate) const REMOTE_FORMS: [&str; 4] = [
    // https, no user part: a user part would be a credential kept in .git/config
    r"^https://([A-Za-z0-9][A-Za-z0-9-]*(\.[A-Za-z0-9-]+)+|\[::1\])(:[0-9]+)?/[A-Za-z0-9._~+][A-Za-z0-9._~/:@+-]*$",
    // http only to the loopback IP literals, as web_url
    r"^http://(127\.0\.0\.1|\[::1\])(:[0-9]+)?/[A-Za-z0-9._~+][A-Za-z0-9._~/:@+-]*$",
    // ssh and git, with an optional SSH user (the account, not a secret) and no password
    r"^(ssh|git)://([A-Za-z0-9_][A-Za-z0-9._-]*@)?([A-Za-z0-9][A-Za-z0-9-]*(\.[A-Za-z0-9-]+)+|\[::1\])(:[0-9]+)?/[A-Za-z0-9._~+][A-Za-z0-9._~/:@+-]*$",
    // scp-like [user@]host:path
    r"^([A-Za-z0-9_][A-Za-z0-9._-]*@)?[A-Za-z0-9][A-Za-z0-9-]*(\.[A-Za-z0-9-]+)+:[A-Za-z0-9._~/+][A-Za-z0-9._~/:@+-]*$",
];

/// A remote URL a new repository may start with as `origin` (create#Component's `gitRemote`), trimmed: one of
/// [`REMOTE_FORMS`], with no `::` outside `[::1]` (git's `<transport>::<address>`, where `ext::` runs a command), and,
/// for a scheme form, a URL the `url` crate parses to the same scheme with no password (and for https and http one
/// [`web_url`] takes, with no user part). Never an option, a local path, `file:` or a credential.
pub(crate) fn checked_remote(text: &str) -> Result<String, LibError> {
    let text = text.trim();
    let refuse = || {
        LibError::new(format!(
            "{} is not a remote URL a new repository takes: https://host/path with no user part, ssh://, git:// or \
             user@host:path",
            hide_logins(text)
        ))
    };
    static FORMS: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    let forms = FORMS.get_or_init(|| {
        REMOTE_FORMS
            .iter()
            .filter_map(|form| regex::Regex::new(form).ok())
            .collect()
    });
    if forms.len() != REMOTE_FORMS.len()
        || text.replace("[::1]", "").contains("::")
        || !forms.iter().any(|form| form.is_match(text))
    {
        return Err(refuse());
    }
    if let Some((scheme, _)) = text.split_once("://") {
        let parsed = url::Url::parse(text).map_err(|_| refuse())?;
        if parsed.scheme() != scheme || parsed.password().is_some() || parsed.host_str().is_none_or(str::is_empty) {
            return Err(refuse());
        }
        if matches!(scheme, "https" | "http") && web_url(text).is_none_or(|web| !web.username().is_empty()) {
            return Err(refuse());
        }
    }
    Ok(text.to_string())
}

/// A remote URL without its user part (`https://ann:secret@h/a.git` is `https://h/a.git`), to send to a server.
pub(crate) fn without_userinfo(text: &str) -> String {
    match url::Url::parse(text.trim()) {
        Ok(mut parsed) if parsed.has_host() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        // an scp-like SSH remote (`ann@host:a.git`): the account is the SSH user, not a secret
        _ => text.trim().to_string(),
    }
}

/// `text` with no sign-in in the URLs in it (`https://ann:secret@h/a.git` is `https://h/a.git`), for an answer, a message or
/// an audit row. The account of an SSH remote stays, as it is no secret.
pub(crate) fn hide_logins(text: &str) -> String {
    static LOGIN: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    let login = LOGIN.get_or_init(|| regex::Regex::new(r#"([A-Za-z][A-Za-z0-9+.-]*://)([^/\s'"<>]*)@"#).ok());
    let Some(login) = login else {
        return String::new();
    };
    login
        .replace_all(text, |found: &regex::Captures<'_>| {
            if found[1].eq_ignore_ascii_case("ssh://") && !found[2].contains(':') {
                found[0].to_string()
            } else {
                found[1].to_string()
            }
        })
        .into_owned()
}

/// The scheme, host and port of an HTTPS remote URL (`https://user@git.example.com:8443/a/b.git` is
/// `https://git.example.com:8443`): what a stored token is for. `http` only for a loopback IP literal ([`web_url`]).
pub(crate) fn url_prefix(url: &str) -> Option<String> {
    let parsed = web_url(url)?;
    let host = parsed.host_str()?;
    let port = parsed.port().map(|port| format!(":{port}")).unwrap_or_default();
    Some(format!("{}://{host}{port}", parsed.scheme()))
}

/// The arguments and environment that answer git's credential request with `username` and `token`, for the remotes at
/// `prefix` only: a remote moved to another host, or a redirect there, gets nothing.
fn token_helper(
    prefix: &str,
    username: String,
    token: String,
    index: usize,
) -> (Vec<String>, Vec<(&'static str, String)>) {
    let (user_env, token_env) = (TOKEN_USER_ENVS[index], TOKEN_ENVS[index]);
    let helper = format!(
        "credential.{prefix}.helper=!f() {{ test \"$1\" = get && echo \"username=${user_env}\" && echo \"password=${token_env}\"; }}; f"
    );
    let username = Some(username)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "x-access-token".into());
    (
        vec!["-c".into(), "credential.helper=".into(), "-c".into(), helper],
        vec![(user_env, username), (token_env, token)],
    )
}

/// Run a network command with the stored token when there is one, its progress sent to the user as `DevGitProgress`
/// notifications when the page named an operation (`operationId`), and Cancel by that id.
pub(crate) fn run_network_with(
    context: &Context,
    root: &Root,
    args: &[&str],
    operation: Option<&str>,
) -> Result<crate::git::Output, LibError> {
    let (mut argv, env) = credential_args(context, root);
    let progress = operation.filter(|id| !id.is_empty()).map(|id| progress(context, id));
    let mut args: Vec<&str> = args.to_vec();
    if progress.is_some() && matches!(args.first(), Some(&("fetch" | "pull" | "push" | "clone"))) {
        args.insert(1, "--progress");
    }
    let credentials = argv.len();
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    let by_agent = args.first() == Some(&"push") && moqui_core::user::withhold::agent_at_work().is_some();
    if by_agent {
        // the server then runs the rules of the push as an agent's work (moqui_git::server::AGENT_OPTION)
        let option = ["--push-option", moqui_git::server::AGENT_OPTION].map(str::to_string);
        argv.splice(credentials + 1..credentials + 1, option);
    }
    let run = |argv: &[String], progress| {
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        context
            .git()
            .run_with(&root.path, Mode::Network, &argv, &env, None, progress)
    };
    let mut output = run(&argv, progress)?;
    if by_agent && !output.success() && output.stderr.contains(NO_PUSH_OPTIONS) {
        // a server that takes no options, which sent nothing
        argv.drain(credentials + 1..credentials + 3);
        output = run(&argv, None)?;
    }
    // git may name the remote as it is configured, a sign-in in its address with it
    output.stdout = hide_logins(&output.stdout);
    output.stderr = hide_logins(&output.stderr);
    Ok(output)
}

/// What git says, before it sends anything, of a server that takes no push options.
const NO_PUSH_OPTIONS: &str = "does not support push options";

/// The progress of operation `id`, each line to the current user.
pub(crate) fn progress(context: &Context, id: &str) -> crate::git::Progress {
    let factory = std::sync::Arc::clone(&context.factory);
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let operation = id.to_string();
    crate::git::Progress {
        id: operation_key(&user, id),
        sink: Box::new(move |line: &str| {
            crate::notify::send_progress(&factory, &user, &operation, &hide_logins(line));
        }),
    }
}

/// The key a running operation is cancelled by: the user's own, so no one else stops it.
pub(crate) fn operation_key(user: &str, id: &str) -> String {
    format!("{user}\u{1}{id}")
}

pub(crate) fn audit_git(context: &Context, root: &Root, command: &str, detail: serde_json::Value) {
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_GIT",
            root: &root.id,
            path: "",
            detail: Some(serde_json::json!({ "command": command, "detail": detail })),
            ..Write::default()
        },
    );
}

/// `get#Status`: the branch, upstream, ahead and behind, the changed files grouped as the Changes tab shows them, the
/// branches and remotes, and the author and committer identities.
fn get_status(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = git_root(&context, parameters)?;
    let git = context.git();
    let status = git.status(&root.path, &["--branch", "--untracked-files=all"])?;
    let branches = git::parse_branches(
        &git.read(&root.path, &["for-each-ref", git::BRANCH_FORMAT, "refs/heads"])
            .unwrap_or_default(),
    );
    let remotes = git::parse_remotes(&git.read(&root.path, &["remote", "-v"]).unwrap_or_default());
    let config = |key: &str| {
        git.read(&root.path, &["config", "--get", key])
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    };
    let entries: Vec<serde_json::Value> = status
        .entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "path": entry.path, "original": entry.original, "letter": entry.letter().to_string(),
                "index": entry.index.to_string(), "worktree": entry.worktree.to_string(),
                "staged": entry.staged(), "unstaged": entry.unstaged(), "conflicted": entry.conflicted,
                "untracked": entry.index == '?',
                // touched, and its filter is not run to look at it: whether it is changed is not known
                "filtered": entry.filtered,
                "site": root.is_site_path(&entry.path),
            })
        })
        .collect();
    let author: std::collections::BTreeMap<&str, String> = author_env(&context).into_iter().collect();
    let task = moqui_core::user::get_preference(&format!("{CURRENT_TASK}.{}", root.id))
        .ok()
        .flatten();
    let mut out = Parameters::new();
    out.insert("branch".into(), status.branch.map_or(Value::Null, Value::string));
    out.insert("upstream".into(), status.upstream.map_or(Value::Null, Value::string));
    out.insert("ahead".into(), Value::I64(i64::from(status.ahead)));
    out.insert("behind".into(), Value::I64(i64::from(status.behind)));
    out.insert("entries".into(), json_value(&entries));
    out.insert("branches".into(), json_value(&branches));
    out.insert(
        "remotes".into(),
        json_value(
            &remotes
                .iter()
                .map(|(name, url)| serde_json::json!({"name": name, "url": hide_logins(url)}))
                .collect::<Vec<_>>(),
        ),
    );
    // what git will use where the user is not the author: its own identity, from the environment or the config
    let ident = |var: &str| {
        let line = git.read(&root.path, &["var", var]).unwrap_or_default();
        ident_parts(&line).unwrap_or_else(|| (config("user.name"), config("user.email")))
    };
    let (git_author_name, git_author_email) = ident("GIT_AUTHOR_IDENT");
    let (committer_name, committer_email) = ident("GIT_COMMITTER_IDENT");
    out.insert(
        "authorName".into(),
        Value::string(author.get("GIT_AUTHOR_NAME").cloned().unwrap_or(git_author_name)),
    );
    out.insert(
        "authorEmail".into(),
        Value::string(author.get("GIT_AUTHOR_EMAIL").cloned().unwrap_or(git_author_email)),
    );
    out.insert("committerName".into(), Value::string(committer_name));
    out.insert("committerEmail".into(), Value::string(committer_email));
    out.insert("currentTask".into(), task.map_or(Value::Null, Value::string));
    let conflicted = status.entries.iter().any(|entry| entry.conflicted);
    out.insert(
        "operation".into(),
        crate::repo::operation(&context, root, conflicted).map_or(Value::Null, Value::string),
    );
    out.insert("writeQueued".into(), Value::Bool(git::write_queued(&root.path)));
    Ok(out)
}

/// The text of `spec` (`HEAD:path`, `:0:path` for the index), empty when it is not there. The index's always names its stage:
/// git would take a stage from the start of the path else.
pub(crate) fn show(context: &Context, root: &Root, spec: &str) -> String {
    context.git().read(&root.path, &["show", spec]).unwrap_or_default()
}

/// `get#Diff`: the two sides of a file's change: the work tree against the index, the index against HEAD with
/// `staged`, or a commit against its parent with `commitId`.
fn get_diff(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = git_root(&context, parameters)?;
    let resolved = context.resolve(root, &text(parameters, "path"))?;
    let path = &resolved.relative;
    let commit = text(parameters, "commitId");
    let (original, modified) = if !commit.is_empty() {
        if !commit.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(LibError::new("a commit id is hexadecimal"));
        }
        (
            show(&context, root, &format!("{commit}^:{path}")),
            show(&context, root, &format!("{commit}:{path}")),
        )
    } else if flag(parameters, "staged") {
        (
            show(&context, root, &format!("HEAD:{path}")),
            show(&context, root, &format!(":0:{path}")),
        )
    } else {
        let index = context
            .git()
            .run(&root.path, Mode::Read, &["show", &format!(":0:{path}")], &[], None)?;
        let original = if index.success() {
            index.stdout
        } else {
            show(&context, root, &format!("HEAD:{path}"))
        };
        (original, std::fs::read_to_string(&resolved.path).unwrap_or_default())
    };
    let mut out = Parameters::new();
    out.insert("original".into(), Value::string(original));
    out.insert("modified".into(), Value::string(modified));
    Ok(out)
}

/// `get#Log`: a page of the branch's commits, or a path's.
fn get_log(ec: &ExecutionContext, _service: &ServiceInfo<'_>, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = git_root(&context, parameters)?;
    let size: usize = text(parameters, "pageSize").parse().unwrap_or(50).clamp(1, 500);
    let index: usize = text(parameters, "pageIndex").parse().unwrap_or(0);
    let skip = (index * size).to_string();
    let count = size.to_string();
    let mut args = vec!["log", git::LOG_FORMAT, "--skip", &skip, "-n", &count];
    let path = text(parameters, "path");
    let resolved;
    if !path.is_empty() {
        resolved = context.resolve(root, &path)?.relative;
        args.extend(["--", resolved.as_str()]);
    }
    // a repository with no commit yet has no log
    let output = context.git().run(&root.path, Mode::Read, &args, &[], None)?;
    let commits = if output.success() {
        git::parse_log(&output.stdout)
    } else {
        Vec::new()
    };
    let mut out = Parameters::new();
    out.insert("commits".into(), json_value(&commits));
    Ok(out)
}

/// `get#Commit`: a commit's message and the files it changed.
fn get_commit(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = git_root(&context, parameters)?;
    let id = text(parameters, "commitId");
    if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(LibError::new("a commit id is hexadecimal"));
    }
    let git = context.git();
    let commit = git::parse_log(&git.read(&root.path, &["show", "-s", git::LOG_FORMAT, &id])?);
    let body = git
        .read(&root.path, &["show", "-s", "--format=%B", &id])
        .unwrap_or_default();
    let files: Vec<serde_json::Value> = git
        .read(&root.path, &["show", "--format=", "--name-status", "-z", &id])
        .unwrap_or_default()
        .split('\0')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .chunks(2)
        .filter(|pair| pair.len() == 2)
        .map(|pair| serde_json::json!({ "status": pair[0].get(..1).unwrap_or(pair[0]), "path": pair[1] }))
        .collect();
    let mut out = Parameters::new();
    out.insert("commit".into(), commit.first().map_or(Value::Null, json_value));
    out.insert("message".into(), Value::string(body.trim_end()));
    out.insert("files".into(), json_value(&files));
    Ok(out)
}

/// Run a write command over paths and answer git's output.
pub(crate) fn write_paths(
    context: &Context,
    root: &Root,
    args: &[&str],
    paths: &[String],
    what: &str,
) -> Result<Parameters, LibError> {
    let mut argv: Vec<&str> = args.to_vec();
    argv.push("--");
    argv.extend(paths.iter().map(String::as_str));
    let output = context
        .git()
        .run(&root.path, Mode::Write, &argv, &[], None)?
        .checked(what)?;
    audit_git(context, root, what, serde_json::json!(paths));
    let mut out = Parameters::new();
    out.insert(
        "output".into(),
        Value::string(format!("{}{}", output.stdout, output.stderr)),
    );
    Ok(out)
}

/// `stage#Files`.
fn stage_files(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_write_root(&context, parameters, "stages")?;
    let paths = paths(&context, root, parameters)?;
    write_paths(&context, root, &["add", "-A"], &paths, "add")
}

/// `unstage#Files`.
fn unstage_files(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_write_root(&context, parameters, "unstages")?;
    let paths = paths(&context, root, parameters)?;
    let has_head = context
        .git()
        .run(
            &root.path,
            Mode::Read,
            &["rev-parse", "--verify", "-q", "HEAD"],
            &[],
            None,
        )?
        .success();
    if has_head {
        write_paths(&context, root, &["restore", "--staged"], &paths, "restore --staged")
    } else {
        write_paths(&context, root, &["rm", "--cached", "-r", "-q"], &paths, "rm --cached")
    }
}

/// `discard#Files`: the work tree's changes of tracked files thrown away, and untracked files deleted; each must be
/// writable by the user.
fn discard_files(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_root(&context, parameters)?;
    crate::worktree::may_discard(root)?;
    let paths = paths(&context, root, parameters)?;
    for path in &paths {
        context.may_write(root, path)?;
    }
    let status = context
        .git()
        .status(&root.path, &["--untracked-files=all", "--", "."])?;
    let (untracked, tracked): (Vec<String>, Vec<String>) = paths.into_iter().partition(|path| {
        status
            .entries
            .iter()
            .any(|entry| entry.path == *path && entry.index == '?')
    });
    for path in &untracked {
        let resolved = context.resolve(root, path)?;
        crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, path)?;
        crate::workspace::delete_entry(&resolved).map_err(|err| LibError::new(format!("{path}: {err}")))?;
    }
    let mut out = if tracked.is_empty() {
        Parameters::new()
    } else {
        write_paths(&context, root, &["restore", "--worktree"], &tracked, "restore")?
    };
    let changed: Vec<std::path::PathBuf> = untracked
        .iter()
        .chain(tracked.iter())
        .map(|path| root.path.join(path))
        .collect();
    let report = moqui_devkit::reload_paths(&context.factory, &changed);
    out.insert("reload".into(), json_value(&report));
    Ok(out)
}

/// The message of a commit: a summary and a body, with the root's current task and the activities as trailers.
fn message_of(root: &Root, parameters: &Parameters) -> Result<String, LibError> {
    let summary = text(parameters, "summary");
    if summary.trim().is_empty() {
        return Err(LibError::new("a commit needs a summary"));
    }
    let body = text(parameters, "body");
    let message = if body.trim().is_empty() {
        summary
    } else {
        format!("{}\n\n{}", summary.trim_end(), body.trim_end())
    };
    let task = Some(text(parameters, "task"))
        .filter(|task| !task.is_empty())
        .or_else(|| {
            moqui_core::user::get_preference(&format!("{CURRENT_TASK}.{}", root.id))
                .ok()
                .flatten()
        });
    if task.as_deref().is_some_and(|task| !git::task_key_valid(task)) {
        return Err(LibError::new("a task key is one short line"));
    }
    Ok(git::with_trailers(&message, task.as_deref(), &activities(parameters)?))
}

/// The activities of an `activities` parameter (a list, or text separated by commas or whitespace), each an
/// activity's reference with its component, for the commit's `Activity:` trailers (plans/archive/Dev-HEMP.md H21).
pub(crate) fn activities(parameters: &Parameters) -> Result<Vec<String>, LibError> {
    let written: Vec<String> = match parameters.get("activities") {
        Some(Value::List(items)) => items.iter().map(moqui_lib::object::to_plain_string).collect(),
        Some(other) => vec![moqui_lib::object::to_plain_string(other)],
        None => Vec::new(),
    };
    let mut out: Vec<String> = Vec::new();
    let each = written.iter().flat_map(|text| text.split([',', ' ', '\n', '\r', '\t']));
    for activity in each.map(str::trim).filter(|activity| !activity.is_empty()) {
        if !git::activity_reference_valid(activity) {
            return Err(LibError::new(format!(
                "{activity} is not an activity's reference (<component>:story/<Name>#<id>)"
            )));
        }
        if !out.iter().any(|have| have == activity) {
            out.push(activity.to_string());
        }
    }
    Ok(out)
}

/// Commit what is staged, with the user as author; the hooks run unless `skipHooks`. Answers the new commit and git's
/// output (the hooks' too).
fn commit(
    context: &Context,
    root: &Root,
    message: &str,
    parameters: &Parameters,
) -> Result<(String, String), LibError> {
    let mut args = vec!["commit", "-F", "-"];
    if flag(parameters, "amend") {
        args.push("--amend");
    }
    if flag(parameters, "signOff") {
        args.push("--signoff");
    }
    if flag(parameters, "skipHooks") {
        args.push("--no-verify");
    }
    if flag(parameters, "unsigned") {
        args.push("--no-gpg-sign");
    }
    let env = author_env(context);
    let output = context.git().run(&root.path, Mode::Write, &args, &env, Some(message))?;
    let shown = format!("{}{}", output.stdout, output.stderr);
    if !output.success() {
        let kept = "Nothing is lost: what was staged still is.";
        if let Some(why) = crate::identity::refusal(&context.git(), &root.path, &env, &output, kept, "try again") {
            return Err(LibError::new(format!("Not committed: {why}")));
        }
        return Err(LibError::new(format!("git commit: {}", shown.trim())));
    }
    let id = context
        .git()
        .read(&root.path, &["rev-parse", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_string();
    audit_git(context, root, "commit", serde_json::json!({ "commit": id }));
    Ok((id, shown))
}

/// `commit#Changes`.
fn commit_changes(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_write_root(&context, parameters, "commits")?;
    let message = message_of(root, parameters)?;
    let (id, output) = commit(&context, root, &message, parameters)?;
    let mut out = Parameters::new();
    out.insert("commitId".into(), Value::string(id));
    out.insert("output".into(), Value::string(output));
    Ok(out)
}

/// The git arguments of a network command, from the context and the root.
pub(crate) type Argv = dyn Fn(&Context, &Root) -> Result<Vec<String>, LibError>;

pub(crate) fn network(
    ec: &ExecutionContext,
    parameters: &Parameters,
    build: &Argv,
    what: &str,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_root(&context, parameters)?;
    network_allowed(&context)?;
    if context.tier == Tier::Extend && root.upstream && what != "fetch" {
        return Err(LibError::new(format!(
            "{} is upstream; the extend tier publishes only site components",
            root.label
        )));
    }
    let args = build(&context, root)?;
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = run_network_with(&context, root, &argv, Some(&text(parameters, "operationId")))?;
    let shown = format!("{}{}", output.stdout, output.stderr);
    // its arguments name the remote, the branch and a force push; no token is ever among them
    audit_git(
        &context,
        root,
        what,
        serde_json::json!({ "ok": output.success(), "args": args }),
    );
    if !output.success() {
        return Err(LibError::new(format!(
            "git {what}: {} (the server's git uses its own credential helper and SSH agent; nothing prompts, so a \
             remote that asks for a password fails: set up a credential helper or an SSH key, or run it in a terminal)",
            shown.trim()
        )));
    }
    let mut out = Parameters::new();
    out.insert("output".into(), Value::string(shown));
    // what a pull or a switch changes on disk, the file watcher reloads
    Ok(out)
}

/// `fetch#Remote`.
pub(crate) fn fetch_remote(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let out = network(
        ec,
        parameters,
        &|context, root| {
            // git fetches nothing and says nothing in a repository with no remote, which read as a fetch done
            if git::parse_remotes(&context.git().read(&root.path, &["remote", "-v"]).unwrap_or_default()).is_empty() {
                return Err(LibError::new(
                    "the repository has no remote to fetch from (Settings: add one)",
                ));
            }
            Ok(vec!["fetch".into(), "--prune".into()])
        },
        "fetch",
    )?;
    // the hosted repository asked again (plans/archive/design-dev-aide.md 21.3), as the rights or the rules may have changed
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    if let Ok(root) = git_root(&context, parameters) {
        crate::hosting::review::refresh_after_fetch(&context, root);
    }
    Ok(out)
}

/// `pull#Remote`: fast-forward only.
///
/// The files the pull changed are reloaded at once (the watcher then passes over them), which keeps the artifact index
/// current, and the answer names the site's extensions whose targets the pull removed (`extensionsAffected`, the
/// upgrade checklist of plans/archive/design-dev-aide.md 4.7), and beside them the HEMP links and tags whose targets it
/// removed or renamed (`hempLinksAffected`, `brokenHempLinks`; plans/archive/Dev-HEMP.md §3.5, H32).
pub(crate) fn pull_remote(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let head = |context: &Context, root: &Root| {
        context
            .git()
            .read(&root.path, &["rev-parse", "-q", "--verify", "HEAD"])
            .map(|out| out.trim().to_string())
            .unwrap_or_default()
    };
    let before = {
        let context = Context::of(ec, Tier::Extend)?;
        let root = git_root(&context, parameters)?;
        head(&context, root)
    };
    let mut out = network(
        ec,
        parameters,
        &|_, _| Ok(vec!["pull".into(), "--ff-only".into()]),
        "pull",
    )?;
    let context = Context::of(ec, Tier::Extend)?;
    let root = git_root(&context, parameters)?;
    let after = head(&context, root);
    if before.is_empty() || before == after {
        return Ok(out);
    }
    let changed: Vec<std::path::PathBuf> = context
        .git()
        .read(&root.path, &["diff", "--name-only", "-z", &before, &after])
        .unwrap_or_default()
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| root.path.join(path))
        .collect();
    let (report, affected) = reload_changed(&context, &changed);
    out.insert("reload".into(), json_value(&report));
    out.extend(affected);
    Ok(out)
}

/// Reload the files `changed` that git brought at once, and name what they broke: the HEMP links and tags whose target is
/// removed or renamed (plans/archive/Dev-HEMP.md §3.5, H32), and the site's extensions whose targets are.
pub(crate) fn reload_changed(
    context: &Context,
    changed: &[std::path::PathBuf],
) -> (moqui_devkit::reload::ReloadReport, Parameters) {
    let mut out = Parameters::new();
    let report = moqui_devkit::reload_paths(&context.factory, changed);
    let broken = moqui_devkit::index::take_broken_links(&context.factory, changed);
    out.insert(
        "hempLinksAffected".into(),
        Value::I64(i64::try_from(broken.len()).unwrap_or(i64::MAX)),
    );
    out.insert("brokenHempLinks".into(), json_value(&broken));
    match crate::artifacts::customizations(context) {
        Ok((extensions, broken)) => {
            let affected: Vec<&serde_json::Value> = extensions
                .iter()
                .filter(|extension| extension["state"] == "broken")
                .collect();
            out.insert(
                "extensionsAffected".into(),
                Value::I64(i64::try_from(broken).unwrap_or(0)),
            );
            out.insert("brokenExtensions".into(), json_value(&affected));
        }
        Err(err) => tracing::error!("Dev AIDE: the extensions were not checked after git changed files: {err}"),
    }
    (report, out)
}

/// The current branch, which a push needs.
pub(crate) fn current_branch(context: &Context, root: &Root) -> Result<String, LibError> {
    let branch = context
        .git()
        .read(&root.path, &["symbolic-ref", "--short", "-q", "HEAD"])
        .unwrap_or_default();
    let branch = branch.trim();
    if branch.is_empty() {
        return Err(LibError::new("HEAD is detached; switch to a branch first"));
    }
    Ok(branch.to_string())
}

/// The remote a push goes to: the branch's, else origin, else the only one.
pub(crate) fn push_remote_name(context: &Context, root: &Root, branch: &str) -> Result<String, LibError> {
    let configured = context
        .git()
        .read(&root.path, &["config", "--get", &format!("branch.{branch}.remote")])
        .unwrap_or_default();
    if !configured.trim().is_empty() {
        return Ok(configured.trim().to_string());
    }
    let remotes = git::parse_remotes(&context.git().read(&root.path, &["remote", "-v"]).unwrap_or_default());
    remotes
        .iter()
        .find(|(name, _)| name == "origin")
        .or_else(|| remotes.first())
        .map(|(name, _)| name.clone())
        .ok_or_else(|| LibError::new("the repository has no remote to push to (Settings: add one)"))
}

/// `push#Remote`: the current branch to its upstream, set on the first push.
///
/// With `forceWithLease` (the full tier's, question 8) it overwrites the remote branch, but only while the remote has
/// what this repository last fetched of it, and only when `confirmRef` names the remote branch (`origin/main`), typed
/// back on the page's confirm.
fn push_remote(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let force = flag(parameters, "forceWithLease");
    let confirm = text(parameters, "confirmRef");
    if force && Context::of(ec, Tier::Full).is_err() {
        return Err(LibError::new("A force push needs the full tier of Dev AIDE"));
    }
    let mut out = network(
        ec,
        parameters,
        &move |context, root| {
            if root.publish_branch_required {
                return Err(LibError::new(format!(
                    "{} publishes to its publish branch: use Publish",
                    root.label
                )));
            }
            let branch = current_branch(context, root)?;
            let remote = push_remote_name(context, root, &branch)?;
            if force {
                let target = format!("{remote}/{branch}");
                if confirm != target {
                    return Err(LibError::new(format!(
                        "A force push overwrites {target}: type {target} to confirm"
                    )));
                }
                return Ok(vec!["push".into(), "--force-with-lease".into(), remote, branch]);
            }
            Ok(vec!["push".into(), "-u".into(), remote, branch])
        },
        "push",
    )?;
    // Push and open a merge request of the branch on its hosted repository (plans/archive/design-dev-aide.md 21.4)
    if flag(parameters, "openMergeRequest") {
        let context = Context::of(ec, Tier::Extend)?;
        let _authz = ec.disable_authz();
        let root = git_write_root(&context, parameters, "opens merge requests")?;
        let opening = crate::hosting::review::Opening {
            source: current_branch(&context, root)?,
            target: text(parameters, "targetBranch"),
            title: text(parameters, "title"),
            description: text(parameters, "description"),
            ..crate::hosting::review::Opening::default()
        };
        let opening = crate::hosting::review::Opening {
            title: if opening.title.trim().is_empty() {
                context
                    .git()
                    .read(&root.path, &["log", "-1", "--format=%s"])
                    .map(|summary| summary.trim().to_string())
                    .unwrap_or_default()
            } else {
                opening.title.clone()
            },
            ..opening
        };
        // the push stands: a merge request that is not opened is said, not the push's failure (21.4)
        match crate::hosting::review::open(&context, root, &opening) {
            Ok(made) => {
                out.insert("mergeRequest".into(), json_value(&made));
            }
            Err(err) => {
                out.insert("mergeRequestError".into(), Value::string(err.to_string()));
                out.insert(
                    "message".into(),
                    Value::string(format!(
                        "Pushed {}; the merge request was not opened: {err}",
                        opening.source
                    )),
                );
            }
        }
    }
    Ok(out)
}

/// `switch#Branch`: refused with git's message when local changes conflict.
fn switch_branch(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let root = git_root(&context, parameters)?;
    let name = text(parameters, "branch");
    valid_branch(&name)?;
    let output = context
        .git()
        .run(&root.path, Mode::Write, &["switch", &name], &[], None)?
        .checked("switch")?;
    audit_git(&context, root, "switch", serde_json::json!({ "branch": name }));
    let mut out = Parameters::new();
    out.insert(
        "output".into(),
        Value::string(format!("{}{}", output.stdout, output.stderr)),
    );
    // the file watcher reloads what changed; a changed entity or conf file still takes a restart
    out.insert("restart".into(), Value::Bool(true));
    Ok(out)
}

/// `create#Branch`: a branch from the current commit, switched to unless `switch` is false.
fn create_branch(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_write_root(&context, parameters, "makes branches")?;
    let name = text(parameters, "branch");
    valid_new_branch(&name)?;
    let switch = text(parameters, "switch") != "false";
    let start = text(parameters, "startPoint");
    let mut args: Vec<&str> = if switch {
        vec!["switch", "-c", &name]
    } else {
        vec!["branch", &name]
    };
    if !start.is_empty() {
        crate::repo::valid_rev(&start)?;
        args.push(&start);
    }
    let output = context
        .git()
        .run(&root.path, Mode::Write, &args, &[], None)?
        .checked("branch")?;
    audit_git(&context, root, "branch", serde_json::json!({ "branch": name }));
    let mut out = Parameters::new();
    out.insert(
        "output".into(),
        Value::string(format!("{}{}", output.stdout, output.stderr)),
    );
    Ok(out)
}

/// `set#CurrentTask`: the task whose trailer this root's commits get (plans/archive/design-dev-aide.md 14), kept as the user's
/// `DEV_AIDE_CURRENT_TASK.<rootId>` preference; empty clears it.
fn set_current_task(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let root = context.root(&text(parameters, "rootId"))?;
    let task = text(parameters, "task").trim().to_string();
    if !task.is_empty() && !git::task_key_valid(&task) {
        return Err(LibError::new("a task key is one short line"));
    }
    moqui_core::user::set_preference(
        &format!("{CURRENT_TASK}.{}", root.id),
        (!task.is_empty()).then_some(task.as_str()),
    )?;
    Ok(Parameters::new())
}

/// [`valid_branch`] for one that is made: not called like a commit's short id, which git would take for the branch.
pub(crate) fn valid_new_branch(name: &str) -> Result<(), LibError> {
    if name.len() >= 7 && name.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(LibError::new(format!(
            "{name} reads as a commit's id: name the branch otherwise"
        )));
    }
    valid_branch(name)
}

pub(crate) fn valid_branch(name: &str) -> Result<(), LibError> {
    let valid = !name.is_empty()
        && !name.starts_with('-')
        && !name.contains("..")
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '/' | '.'));
    if valid {
        Ok(())
    } else {
        Err(LibError::new(format!(
            "{name} is not a branch name this takes (letters, digits, - _ / .)"
        )))
    }
}

/// `init#Repository`: `git init` in a plain root (Settings, with a confirm).
fn init_repository(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    let root = context.root(&text(parameters, "rootId"))?;
    if root.kind == RootKind::Git {
        return Err(LibError::new(format!("{} is a git repository already", root.label)));
    }
    context
        .git()
        .run(&root.path, Mode::Write, &["init", "-q"], &[], None)?
        .checked("init")?;
    audit_git(&context, root, "init", serde_json::Value::Null);
    Ok(Parameters::new())
}

/// The publish branch of a root for the current user: the root's in Settings, else the one an admin set for the user,
/// `{user}` the username. `None` pushes to the current branch.
fn publish_branch(root: &Root) -> Option<String> {
    let pattern = root
        .publish_branch
        .clone()
        .or_else(|| moqui_core::user::get_preference(PUBLISH_BRANCH).ok().flatten())
        .filter(|pattern| !pattern.trim().is_empty())?;
    let user = moqui_core::user::current_username()
        .ok()
        .flatten()
        .unwrap_or_else(|| "user".into());
    Some(pattern.replace("{user}", &user))
}

/// The directories of the root's site components, which Publish commits (`.` for a root that is one).
pub(crate) fn site_dirs(root: &Root) -> Result<Vec<String>, LibError> {
    let dirs: Vec<String> = root
        .components
        .iter()
        .filter(|component| component.site)
        .map(|component| {
            if component.path.is_empty() {
                ".".to_string()
            } else {
                component.path.clone()
            }
        })
        .collect();
    if dirs.is_empty() {
        return Err(LibError::new(format!("{} holds no site component", root.label)));
    }
    Ok(dirs)
}

/// `publish#Site`: the site component's changes in this root staged, committed with `summary` (or "Customize:
/// <files>"), the task trailer and an `Activity:` trailer for each of `activities` (which `get#PublishActivities`
/// offers), and pushed: to the publish branch when one is set, else to the current branch's upstream. The message is
/// made, and its task key and activities checked, before anything is staged.
fn publish_site(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = git_root(&context, parameters)?;
    let site_dirs = site_dirs(root)?;
    let git = context.git();
    let mut status_args = vec!["--untracked-files=all", "--"];
    status_args.extend(site_dirs.iter().map(String::as_str));
    let changed: Vec<String> = git
        .status(&root.path, &status_args)?
        .entries
        .into_iter()
        .filter(|entry| entry.index != '!')
        .map(|entry| entry.path)
        .collect();
    let mut out = Parameters::new();
    if changed.is_empty() {
        out.insert("published".into(), Value::Bool(false));
        out.insert(
            "message".into(),
            Value::string("Nothing to publish: the site components have no changes"),
        );
        return Ok(out);
    }
    let mut parameters = parameters.clone();
    if text(&parameters, "summary").trim().is_empty() {
        let names: Vec<&str> = changed
            .iter()
            .map(|path| path.rsplit('/').next().unwrap_or(path))
            .take(5)
            .collect();
        let more = if changed.len() > 5 {
            format!(" and {} more", changed.len() - 5)
        } else {
            String::new()
        };
        parameters.insert(
            "summary".into(),
            Value::string(format!("Customize: {}{more}", names.join(", "))),
        );
    }
    // the message first, so a task key or an activity it refuses leaves nothing staged
    let message = message_of(root, &parameters)?;
    let mut add = vec!["add".to_string(), "-A".to_string(), "--".to_string()];
    add.extend(site_dirs.iter().cloned());
    let argv: Vec<&str> = add.iter().map(String::as_str).collect();
    git.run(&root.path, Mode::Write, &argv, &[], None)?.checked("add")?;
    let (id, commit_output) = commit(&context, root, &message, &parameters)?;
    network_allowed(&context)?;
    let branch = current_branch(&context, root)?;
    let remote = push_remote_name(&context, root, &branch)?;
    let target = publish_branch(root);
    let refspec = target
        .as_ref()
        .map_or_else(|| branch.clone(), |target| format!("HEAD:refs/heads/{target}"));
    let push_args: Vec<&str> = if target.is_some() {
        vec!["push", &remote, &refspec]
    } else {
        vec!["push", "-u", &remote, &refspec]
    };
    let output = run_network_with(&context, root, &push_args, Some(&text(&parameters, "operationId")))?;
    audit_git(
        &context,
        root,
        "publish",
        serde_json::json!({ "commit": id, "branch": target.clone().unwrap_or_else(|| branch.clone()), "ok": output.success() }),
    );
    out.insert("commitId".into(), Value::string(&id));
    out.insert(
        "output".into(),
        Value::string(format!("{commit_output}{}{}", output.stdout, output.stderr)),
    );
    if !output.success() {
        out.insert("published".into(), Value::Bool(false));
        out.insert(
            "message".into(),
            Value::string(format!(
                "Committed {}; the push failed: {}",
                id.get(..9).unwrap_or(&id),
                output.stderr.trim()
            )),
        );
        return Ok(out);
    }
    out.insert("published".into(), Value::Bool(true));
    out.insert(
        "pushedBranch".into(),
        Value::string(target.clone().unwrap_or_else(|| branch.clone())),
    );
    // to a publish branch on a hosted repository: the merge request into the current branch is opened too (21.4); a
    // failure to open it leaves the push, and says why
    let opened = match &target {
        Some(target) if crate::hosting::review::hosted(&context, root).is_some() => Some(crate::hosting::review::open(
            &context,
            root,
            &crate::hosting::review::Opening {
                source: target.clone(),
                target: branch.clone(),
                title: text(&parameters, "summary"),
                ..crate::hosting::review::Opening::default()
            },
        )),
        _ => None,
    };
    let message = match (&target, &opened) {
        (Some(target), Some(Ok(made))) => {
            out.insert("mergeRequest".into(), json_value(made));
            format!(
                "Published to {remote} {target}, and opened merge request !{} into {branch}",
                made["mergeRequestNum"]
            )
        }
        (Some(target), Some(Err(err))) => {
            format!("Published to {remote} {target}; the merge request into {branch} was not opened: {err}")
        }
        (Some(target), None) => format!("Published to {remote} {target}; merge {target} into {branch} to share it"),
        (None, _) => format!("Published to {remote} {branch}"),
    };
    out.insert("message".into(), Value::string(message));
    out.insert("files".into(), json_value(&changed));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shared dev server names the signed-in user as a commit's author; one developer's leaves the author to the
    /// repository's git identity, so a demo account's name never goes into a commit there.
    #[test]
    fn the_user_is_the_author_only_on_a_shared_dev_server() {
        let user = || (Some("Ann Dev".to_string()), Some("ann@example.com".to_string()));
        let (name, email) = user();
        assert_eq!(
            user_author(true, name, email),
            [
                ("GIT_AUTHOR_NAME", "Ann Dev".to_string()),
                ("GIT_AUTHOR_EMAIL", "ann@example.com".to_string())
            ]
        );
        let (name, email) = user();
        assert!(user_author(false, name, email).is_empty());
        assert_eq!(
            ident_parts("Dev Server <server@example.com> 1700000000 +0000\n"),
            Some(("Dev Server".to_string(), "server@example.com".to_string()))
        );
        assert_eq!(ident_parts("fatal: no identity"), None);
        assert_eq!(
            user_author(true, Some("Ann Dev".to_string()), None),
            [("GIT_AUTHOR_NAME", "Ann Dev".to_string())],
            "no email: git's own for the email"
        );
    }

    /// git's own `credential fill` with the helper for `prefix`, asked for `host`: what it answers.
    fn fill(prefix: &str, host: &str) -> Option<String> {
        let (args, env) = token_helper(prefix, String::new(), "s3cret-token".into(), 0);
        assert!(args.iter().all(|arg| !arg.contains("s3cret")), "{args:?}");
        let mut command = std::process::Command::new("git");
        command
            .args(&args)
            .args(["credential", "fill"])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            // run from a git hook, the outer repository's config would be read: none of it
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_COMMON_DIR")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        for (name, value) in &env {
            command.env(name, value);
        }
        let mut child = command.spawn().ok()?; // no git here
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("protocol=https\nhost={host}\n\n").as_bytes())
            .unwrap();
        Some(String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap())
    }

    /// The helper answers git's own `credential fill` with the token from its environment, which is not in its argv,
    /// for the host it was stored for only.
    #[test]
    fn a_stored_token_answers_the_credential_request_of_its_host() {
        let Some(out) = fill("https://git.example.com", "git.example.com") else {
            return;
        };
        assert!(out.contains("username=x-access-token\n"), "{out}");
        assert!(out.contains("password=s3cret-token\n"), "{out}");
        let elsewhere = fill("https://git.example.com", "evil.example.net").unwrap();
        assert!(!elsewhere.contains("s3cret-token"), "{elsewhere}");
    }

    #[test]
    fn a_text_is_shown_with_no_sign_in_of_its_urls() {
        assert_eq!(
            hide_logins("fatal: 'https://ann:p@ss@h.example.com/a.git' and http://t0k@127.0.0.1:8080/b: no"),
            "fatal: 'https://h.example.com/a.git' and http://127.0.0.1:8080/b: no"
        );
        for kept in [
            "ssh://git@h.example.com/a.git",
            "git@h.example.com:a.git",
            "https://h.example.com/a@b",
            "Ann <ann@example.com>",
        ] {
            assert_eq!(hide_logins(kept), kept);
        }
    }

    #[test]
    fn url_prefixes() {
        assert_eq!(
            url_prefix("https://user@Git.Example.com:8443/a/b.git").as_deref(),
            Some("https://git.example.com:8443")
        );
        assert_eq!(
            url_prefix("http://127.0.0.1:3000/x.git").as_deref(),
            Some("http://127.0.0.1:3000")
        );
        assert_eq!(url_prefix("http://git.example.com/x.git"), None);
        assert_eq!(url_prefix("git@github.com:a/b.git"), None);
        assert_eq!(url_prefix("ssh://git@host/a.git"), None);
        // the IP literal, never a name; no backslash; IPv6 bracketed
        assert_eq!(url_prefix("http://localhost:8080/x.git"), None);
        assert_eq!(url_prefix("https://evil.example.com\\@team.example.com/x"), None);
        assert_eq!(url_prefix("http://[::1]:8080/x").as_deref(), Some("http://[::1]:8080"));
        assert_eq!(
            url_prefix("https://h.example.com:443/x").as_deref(),
            Some("https://h.example.com")
        );
        assert!(checked_url("https://ann:pw@h.example.com/x").is_err());
        assert!(checked_url("https://h.example.com/git/fork.git").is_ok());
        assert_eq!(
            without_userinfo("https://ann:secret@h.example.com/git/a.git"),
            "https://h.example.com/git/a.git"
        );
        assert_eq!(without_userinfo("ann@h.example.com:a.git"), "ann@h.example.com:a.git");
    }

    #[test]
    fn branch_names() {
        for good in [
            "feature/due-date",
            "PROJ-12-due",
            "publish/john.doe",
            "facade",
            "agent/1234567",
        ] {
            assert!(valid_branch(good).is_ok() && valid_new_branch(good).is_ok(), "{good}");
        }
        for id in ["57e19e7af", "ABCDEF0"] {
            assert!(valid_branch(id).is_ok() && valid_new_branch(id).is_err(), "{id}");
        }
        for bad in ["", "-x", "a..b", "a/", "x.lock", "a b", "a;rm"] {
            assert!(valid_branch(bad).is_err(), "{bad}");
        }
    }
}
