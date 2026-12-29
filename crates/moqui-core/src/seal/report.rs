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

//! Why a boot stops or waits at the seal, for the log (before the process ends, when it does) (plans/archive/Sealed-Secrets.md §3.3): every file the
//! decision read, by its full path, and what each holds; the instance's purpose and where it was set; how this boot
//! opens a seal; and the commands that go on from here. Nothing secret: the dev seal's key and every wrapped value stay
//! out of it.

use std::fmt::Write as _;
use std::path::Path;

use moqui_lib::node::MNode;

use super::file::{self, SealFile};
use super::{marker_of, GateRequest, MethodKind};
use crate::context::conf_env::{conf_attribute, PURPOSE};
use crate::context::ConfRole;

/// How the boot that stopped opens a seal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    /// The boot's own hook: a server's operator gate, or the app that started the node.
    Hook,
    /// A command at a terminal, which asked there ([`super::terminal`]).
    Terminal,
    /// A command with no operator: an automatic method, or the dev seal of an instance that is not production.
    Unattended,
}

/// The report of a boot of `request`'s runtime that `opener` stopped, or that waits, with `error`, a line each.
#[must_use]
pub fn report(request: &GateRequest<'_>, opener: Opener, error: &str) -> String {
    let runtime = request.runtime_dir;
    let seal_path = file::path_in(runtime);
    let marker = marker_of(&seal_path);
    let lock = seal_path.with_file_name(format!("{}.lock", file::FILE_NAME));
    let loaded = file::load(&seal_path);
    let purpose = conf_attribute(request.conf, PURPOSE);
    let seal_purpose = super::seal_purpose(request.conf, request.overrides, request.conf_files);
    let production = seal_purpose == "production" && !super::test_run();
    let method = conf_attribute(request.conf, "seal@method");
    let runtime_conf = request
        .conf_files
        .iter()
        .find(|conf| conf.role == ConfRole::Runtime)
        .map(|conf| conf.path.display().to_string());

    let mut out = format!(
        "The seal of {} is not open: {error}\n  Files read:\n",
        runtime.display()
    );
    let _ = writeln!(out, "    {}: {}", seal_path.display(), seal_text(&seal_path, &loaded));
    let _ = writeln!(
        out,
        "    {}: {}",
        marker.display(),
        if marker.exists() {
            "there: `moqui operator seal` closed this seal, and every start waits for `unseal`"
        } else {
            "not there (no operator closed the seal)"
        }
    );
    let _ = writeln!(
        out,
        "    {}: the lock of seal.json, {}",
        lock.display(),
        if lock.exists() { "there" } else { "not there yet" }
    );
    for conf in request.conf_files {
        let _ = writeln!(out, "    {}: {}", conf.path.display(), role_text(&conf.role));
    }
    let _ = writeln!(out, "  Settings:");
    let _ = writeln!(
        out,
        "    {PURPOSE} = {}, {}{}",
        if purpose.is_empty() { "(unset)" } else { &purpose },
        purpose_source(request),
        if purpose == "production" && super::test_run() {
            " (a test run: not production to the seal)".to_string()
        } else if seal_purpose != purpose {
            format!(" (the seal takes the conf files' {seal_purpose}: an environment name or runtime/.env does not lower it)")
        } else {
            String::new()
        }
    );
    let _ = writeln!(
        out,
        "    seal@method = {}",
        if method.is_empty() { "(not set)" } else { &method }
    );
    let _ = writeln!(out, "  This boot: {}", opener_text(request, opener));
    let steps = next_steps(
        &loaded,
        marker.exists(),
        production,
        opener,
        runtime,
        runtime_conf.as_deref(),
    );
    if !steps.is_empty() {
        let _ = writeln!(out, "  To go on:");
        for step in steps {
            let _ = writeln!(out, "    - {step}");
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// What the seal file at `path` holds, or why it could not be read: never a key.
fn seal_text(path: &Path, loaded: &Result<Option<SealFile>, crate::context::Error>) -> String {
    let seal = match loaded {
        Ok(None) => return "not there (no seal yet)".to_string(),
        Err(err) => return format!("cannot be read: {err}"),
        Ok(Some(seal)) => seal,
    };
    let kind = seal.method_kind();
    let what = if kind == MethodKind::Dev.name() {
        "the dev seal (its root key is in the file itself)".to_string()
    } else {
        format!("the {kind} seal")
    };
    let recovery = seal.recovery.as_ref().map_or_else(
        || "no recovery shares".to_string(),
        |recovery| format!("recovery shares {} of {}", recovery.threshold, recovery.shares),
    );
    format!(
        "{what}, made {}, generation {}, root id {}, {}, {recovery}{}",
        seal.created,
        seal.generation,
        seal.root_id,
        if seal.mac.is_some() {
            "with a MAC"
        } else {
            "with no MAC"
        },
        file_facts(path)
    )
}

/// The modification time, owner and mode of the file at `path`, for telling a file copied from elsewhere.
fn file_facts(path: &Path) -> String {
    let Ok(meta) = std::fs::metadata(path) else {
        return String::new();
    };
    let mut facts = String::new();
    if let Some(modified) = meta
        .modified()
        .ok()
        .and_then(|time| jiff::Timestamp::try_from(time).ok())
    {
        let _ = write!(facts, "; file modified {}", modified.strftime("%Y-%m-%d %H:%M:%S UTC"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let _ = write!(facts, ", owner uid {}, mode {:o}", meta.uid(), meta.mode() & 0o7777);
    }
    facts
}

fn role_text(role: &ConfRole) -> String {
    match role {
        ConfRole::Default => "conf merged first (the framework's defaults)".to_string(),
        ConfRole::Component(name) => format!("conf of the component {name}"),
        ConfRole::ComponentTest(name) => format!("test conf of the component {name}"),
        ConfRole::Runtime => "the runtime conf, merged last".to_string(),
    }
}

/// Where `instance@purpose` was set: an environment name, else the last conf file in merge order that sets it.
fn purpose_source(request: &GateRequest<'_>) -> String {
    if let Some(applied) = request
        .overrides
        .iter()
        .find(|applied| applied.applied() && applied.selector.as_deref() == Some(PURPOSE))
    {
        return format!("set by {} in {}", applied.name, applied.source.name());
    }
    let setting = request
        .conf_files
        .iter()
        .rev()
        .find(|conf| MNode::parse_file(&conf.path).is_ok_and(|node| !conf_attribute(&node, PURPOSE).is_empty()));
    match setting {
        Some(conf) => format!("set in {}", conf.path.display()),
        None => "set in no conf file and no environment name".to_string(),
    }
}

fn opener_text(request: &GateRequest<'_>, opener: Opener) -> String {
    match opener {
        Opener::Hook => {
            let socket = conf_attribute(request.conf, "seal@socket");
            format!(
                "a server, which waits sealed on its operator socket ({}) or is opened by the app that started it",
                if socket.is_empty() {
                    request
                        .runtime_dir
                        .join("db")
                        .join("operator.sock")
                        .display()
                        .to_string()
                } else {
                    socket
                }
            )
        }
        Opener::Terminal => "a command at a terminal, which asked there for what the seal needs".to_string(),
        Opener::Unattended => "a command with no operator and no terminal (moqui load, a tool, a service): it opens \
                               only a seal with an automatic method, or the dev seal of an instance that is not \
                               production, and asks nothing"
            .to_string(),
    }
}

/// The commands that go on from the state read, with this runtime's paths.
fn next_steps(
    loaded: &Result<Option<SealFile>, crate::context::Error>,
    operator_sealed: bool,
    production: bool,
    opener: Opener,
    runtime: &Path,
    runtime_conf: Option<&str>,
) -> Vec<String> {
    let dir = runtime.display();
    // how an operator opens a seal for this boot: beside the server that waits, or by running the command again
    let unseal = if opener == Opener::Hook {
        format!("run `moqui operator unseal` beside this server (in {dir}), or enter it at the server's terminal")
    } else {
        format!(
            "run this command at a terminal, which asks for it, or start the server (`moqui` in {dir}) and run `moqui \
             operator unseal` beside it"
        )
    };
    let mut steps = Vec::new();
    match loaded {
        Err(_) => steps.push(format!(
            "Put back the seal.json this runtime's server wrote (from a backup), or on a clean runtime restore its \
             recovery bundle: `moqui operator init --from FILE` in {dir}, then open it with the recovery shares"
        )),
        Ok(None) if production => steps.push(format!(
            "Make the seal: `moqui operator init --method passphrase` in {dir} (no server needs to run), or start \
             `moqui` at a terminal, which asks for a passphrase. The recovery shares are printed once"
        )),
        Ok(None) => {}
        Ok(Some(seal)) if seal.method_kind() == MethodKind::Dev.name() && production => {
            steps.push(format!(
                "Make this runtime's production seal (a new root key, and recovery shares printed once): `moqui \
                 operator rekey --method passphrase` (or `init --method passphrase`) in {dir}, with no server running \
                 or with one; at a terminal, `moqui load` and `moqui` offer to make it"
            ));
            steps.push(format!(
                "Or, if this is not a production instance, set {PURPOSE} (dev or test){}",
                runtime_conf.map_or_else(String::new, |path| format!(" in {path}"))
            ));
            steps.push(format!(
                "This dev seal was made {}: when it came with the runtime from elsewhere (an archive of a development \
                 runtime), its secrets are that runtime's too; once the server serves, `moqui operator rotate all \
                 --emergency` makes new keys",
                seal.created
            ));
        }
        Ok(Some(seal)) => {
            let kind = MethodKind::parse(seal.method_kind()).ok();
            if operator_sealed {
                steps.push(format!(
                    "An operator closed this seal (`moqui operator seal`): to open it, {unseal}"
                ));
            } else if kind.is_some_and(MethodKind::automatic) {
                steps.push(format!(
                    "The {} method did not open the seal (the error above): fix its access, or open it with the \
                     recovery shares: {unseal}, with `--recovery`",
                    seal.method_kind()
                ));
            } else {
                steps.push(format!(
                    "This seal opens with its {}: {unseal}; the recovery shares open it too (`--recovery`)",
                    if seal.method_kind() == MethodKind::Shamir.name() {
                        "holders' shares"
                    } else {
                        "passphrase"
                    }
                ));
            }
        }
    }
    steps
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
