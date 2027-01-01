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

//! `dev/Repositories` (plans/archive/design-dev-aide.md 4.7): every root as `./moq git-status` lists it (kind, path,
//! components, branch, upstream, ahead and behind, changes, last fetch), Fetch all and Pull all root by root (one that
//! fails is reported in its row and the others go on), and Get a component through `moq component-get` (`moq.cmd` on
//! Windows) from the names of `addons.xml` and `myaddons.xml` when this platform can run that launcher. A component got,
//! cloned, made or found that is not loaded is offered to load ([`offer_load`], [`load_made`], `get#FoundComponents`).

// hemp: dev-aide:outline/Repositories
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::deploy::load::{self, Mode};
use moqui_lib::error::Error as LibError;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::audit::{self, Write};
use crate::roots::{self, Root, RootKind};
use crate::tier::Tier;
use crate::workspace::{flag, json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(list_repositories), list_repositories)?;
    registry.service_function(moqui_core::service_location!(fetch_all), fetch_all)?;
    registry.service_function(moqui_core::service_location!(pull_all), pull_all)?;
    registry.service_function(moqui_core::service_location!(get_addons), get_addons)?;
    registry.service_function(moqui_core::service_location!(get_component), get_component)?;
    registry.service_function(
        moqui_core::service_location!(get_found_components),
        get_found_components,
    )
}

/// When `<git dir>/FETCH_HEAD` was last written, in seconds since the epoch: the root's last fetch.
fn last_fetch(context: &Context, path: &Path) -> Option<u64> {
    let git_dir = context.git().read(path, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let modified = std::fs::metadata(PathBuf::from(git_dir.trim()).join("FETCH_HEAD"))
        .and_then(|meta| meta.modified())
        .ok()?;
    Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

/// `list#Repositories`: each root with its git state.
fn list_repositories(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let git_available = context.git().available();
    let rows: Vec<Json> = context
        .roots
        .iter()
        .map(|root| {
            let mut row = json!({
                "rootId": root.id, "label": root.label, "kind": root.kind, "upstream": root.upstream,
                "developed": root.developed, "path": root.path.display().to_string(), "removable": removable(&context, root),
                "components": root.components.iter().map(|component| component.name.as_str()).collect::<Vec<_>>().join(", "),
            });
            if root.kind == RootKind::Git && git_available {
                match context
                    .git()
                    .status(&root.path, &["--branch", "--untracked-files=normal"])
                {
                    Ok(status) => {
                        row["branch"] = json!(status.branch);
                        // the branch it tracks; `upstream` stays the root's ownership (no site component in it)
                        row["tracking"] = json!(status.upstream);
                        row["ahead"] = json!(status.ahead);
                        row["behind"] = json!(status.behind);
                        row["changes"] = json!(status.entries.iter().filter(|entry| entry.index != '!').count());
                        row["lastFetch"] = json!(last_fetch(&context, &root.path));
                    }
                    Err(err) => row["error"] = json!(err.to_string()),
                }
            }
            row
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("repositories".into(), json_value(&rows));
    out.insert("gitAvailable".into(), Value::Bool(git_available));
    out.insert("moqAvailable".into(), Value::Bool(moq(&context).is_some()));
    Ok(out)
}

/// Whether the root is there only because it was added (`store#Root`), so that taking its row away takes it out: not one
/// that the instance found, nor one of the conf, whose row is only what was set of it, nor a session's worktree, which its
/// session ends.
fn removable(context: &Context, root: &Root) -> bool {
    let same = |path: &Path| path.canonicalize().is_ok_and(|path| path == root.path);
    root.kind != RootKind::Hosted
        && !root.discovered
        && root.worktree_of.is_none()
        && !context.settings.roots.iter().any(|(location, _)| same(location))
        && !same(&context.factory.runtime_dir().join("conf"))
        && roots::root_row(&context.facade, &root.path).is_some()
}

/// A network command run on every git root with an upstream, each by itself: its answer or its error in a row.
fn every_root(
    ec: &ExecutionContext,
    service: &ServiceInfo<'_>,
    run: fn(&ExecutionContext, &ServiceInfo<'_>, &Parameters) -> Result<Parameters, LibError>,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let mut results = Vec::new();
    let mut failed = 0_usize;
    let mut affected = 0_i64;
    let mut hemp_affected = 0_i64;
    for root in context.roots.iter().filter(|root| root.kind == RootKind::Git) {
        // a repository with no remote has nothing to fetch or pull: passed over, not a failure
        let remotes = context.git().read(&root.path, &["remote"]).unwrap_or_default();
        if remotes.trim().is_empty() {
            results.push(
                json!({ "rootId": root.id, "label": root.label, "ok": true, "skipped": true,
                "output": "no remote" }),
            );
            continue;
        }
        let mut parameters = Parameters::new();
        parameters.insert("rootId".into(), Value::string(&root.id));
        match run(ec, service, &parameters) {
            Ok(out) => {
                let output = out
                    .get("output")
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default();
                if let Some(Value::I64(count)) = out.get("extensionsAffected") {
                    affected += count;
                }
                if let Some(Value::I64(count)) = out.get("hempLinksAffected") {
                    hemp_affected += count;
                }
                results.push(json!({ "rootId": root.id, "label": root.label, "ok": true,
                    "output": output.trim().lines().last().unwrap_or("") }));
            }
            Err(err) => {
                failed += 1;
                tracing::error!("Dev AIDE: {} failed in {}: {err}", service.name, root.label);
                results.push(json!({ "rootId": root.id, "label": root.label, "ok": false, "error": err.to_string() }));
            }
        }
    }
    let mut out = Parameters::new();
    out.insert("results".into(), json_value(&results));
    out.insert("failed".into(), Value::I64(i64::try_from(failed).unwrap_or(i64::MAX)));
    out.insert("extensionsAffected".into(), Value::I64(affected));
    out.insert("hempLinksAffected".into(), Value::I64(hemp_affected));
    Ok(out)
}

/// `fetch#All`.
fn fetch_all(
    ec: &ExecutionContext,
    service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    every_root(ec, service, crate::vcs::fetch_remote)
}

/// `pull#All`: fast-forward only, root by root, each with its reload and the site's extensions it broke.
fn pull_all(
    ec: &ExecutionContext,
    service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    every_root(ec, service, crate::vcs::pull_remote)
}

/// The runtime's moq, beside the runtime directory, when this platform can run it.
pub(crate) fn moq(context: &Context) -> Option<PathBuf> {
    moq_program(context.factory.runtime_dir().parent()?, cfg!(windows))
}

/// The moq `Command` can start in `checkout`: the `moq` script on Unix, `moq.cmd` on Windows.
///
/// The script is bash. Windows cannot execute it, so a checkout without `moq.cmd` has no launcher there even when
/// `moq` itself is present. `windows` is an argument so both choices can be tested on either platform.
fn moq_program(checkout: &Path, windows: bool) -> Option<PathBuf> {
    let script = checkout.join("moq");
    if !script.is_file() {
        return None;
    }
    if windows {
        let launcher = checkout.join("moq.cmd");
        launcher.is_file().then_some(launcher)
    } else {
        Some(script)
    }
}

/// What `get#Component` says when this platform has no launcher beside the runtime.
fn missing_moq() -> String {
    let file = if cfg!(windows) { "moq.cmd" } else { "./moq" };
    format!("This runtime has no {file} beside it to get components with")
}

/// `get#Addons`: the components `addons.xml` and `myaddons.xml` name, each with whether it is here already.
fn get_addons(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let mut names: Vec<Json> = Vec::new();
    if let Some(base) = context.factory.runtime_dir().parent() {
        for file in ["addons.xml", "myaddons.xml"] {
            let Ok(body) = std::fs::read_to_string(base.join(file)) else {
                continue;
            };
            let Ok(root) = MNode::parse_shared(file, &body) else {
                tracing::warn!("Dev AIDE: {file} does not parse");
                continue;
            };
            for component in root.named_iter("component") {
                let Some(name) = component.attribute("name").filter(|name| !name.is_empty()) else {
                    continue;
                };
                if names.iter().any(|have| have["name"] == name.as_str()) {
                    continue;
                }
                let here = moqui_core::context::layout::Set::ALL
                    .iter()
                    .filter(|set| **set != moqui_core::context::layout::Set::Base)
                    .any(|set| {
                        moqui_core::context::layout::set_dir(context.factory.runtime_dir(), *set)
                            .join(&name)
                            .is_dir()
                    });
                names.push(json!({ "name": name, "here": here, "file": file }));
            }
        }
    }
    let mut out = Parameters::new();
    out.insert("addons".into(), json_value(&names));
    Ok(out)
}

/// `get#Component`: `moq component-get <name>` (`moq.cmd` on Windows, with `--dev` for `runtime/components/dev`), which
/// gets the component and those it depends on. Out: `restart` true when it loads only after a restart, else `loadable`
/// and `componentName` for System › Components' load (see [`offer_load`]). The full tier's, with network git allowed.
fn get_component(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let _authz = ec.disable_authz();
    crate::vcs::network_allowed(&context)?;
    let name = text(parameters, "name");
    if name.is_empty()
        || name.starts_with(['-', '.'])
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(LibError::new(format!("{name} is not a component name")));
    }
    let program = moq(&context).ok_or_else(|| LibError::new(missing_moq()))?;
    let launch = program
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "moq".to_string());
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Process, "moq component-get")?;
    let mut command = Command::new(&program);
    command.arg("component-get");
    if flag(parameters, "dev") {
        command.arg("--dev");
    } else if flag(parameters, "test") {
        command.arg("--test");
    }
    command
        .arg(&name)
        .current_dir(program.parent().unwrap_or(Path::new(".")))
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    let output = run_with_timeout(command, &launch, context.settings.git_network_timeout)?;
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_GIT",
            root: "",
            path: &name,
            detail: Some(json!({
                "command": "component-get",
                "dev": flag(parameters, "dev"),
                "test": flag(parameters, "test"),
                "ok": output.0
            })),
            ..Write::default()
        },
    );
    if !output.0 {
        return Err(LibError::new(format!(
            "{launch} component-get {name}: {}",
            output.1.trim()
        )));
    }
    let mut out = Parameters::new();
    out.insert("output".into(), Value::string(output.1));
    let found =
        moqui_core::context::layout::set_dir(context.factory.runtime_dir(), crate::workspace::placed_set(parameters));
    offer_load(&context, &found.join(&name), &mut out);
    Ok(out)
}

/// What a load of the component `name`, found and not loaded, would be on this server (the load's preview,
/// `moqui_devkit::deploy::load`): `loadable` now, or at the `nextStart`, the `reasons` it is not loadable now, the
/// components it depends on that load first, and whether part of its conf waits for a restart (`restartNeeded`), which
/// does not keep the rest from loading now.
fn load_offer(context: &Context, name: &str) -> Json {
    match load::preview(&context.factory, name) {
        Ok(preview) => {
            let reasons = preview.blocked(Mode::Now);
            json!({
                "loadable": reasons.is_empty(), "nextStart": preview.refusals.is_empty(), "reasons": reasons,
                "loadsFirst": preview.loads_first, "restartNeeded": preview.restart_needed,
            })
        }
        Err(err) => json!({
            "loadable": false, "nextStart": false, "reasons": [err.to_string()], "loadsFirst": [], "restartNeeded": false,
        }),
    }
}

/// Whether the component just placed at `location` can be loaded on this server now (plans/archive/design-dev-aide.md 4.7),
/// in `out`: `loadable`, else `restart` with `restartReasons`; and its `componentName`, `loadsFirst` and `restartNeeded`
/// ([`load_offer`]).
pub(crate) fn offer_load(context: &Context, location: &Path, out: &mut Parameters) {
    let same = |other: &Path| match (std::fs::canonicalize(other), std::fs::canonicalize(location)) {
        (Ok(other), Ok(location)) => other == location,
        _ => other == location,
    };
    let found = load::scan(&context.factory)
        .ok()
        .and_then(|found| found.into_iter().find(|component| same(Path::new(&component.location))));
    let offer = match &found {
        Some(component) => load_offer(context, &component.name),
        None => json!({
            "loadable": false, "loadsFirst": [], "restartNeeded": false,
            "reasons": ["it is not in a component directory this server reads, or a component it depends on is not there"],
        }),
    };
    if let Some(component) = found {
        out.insert("componentName".into(), Value::string(component.name));
    }
    let loadable = offer["loadable"] == true;
    out.insert("loadable".into(), Value::Bool(loadable));
    out.insert("restart".into(), Value::Bool(!loadable));
    out.insert("restartReasons".into(), json_value(&offer["reasons"]));
    out.insert("loadsFirst".into(), json_value(&offer["loadsFirst"]));
    out.insert("restartNeeded".into(), json_value(&offer["restartNeeded"]));
}

/// Load the component this server just made from its own template at `location`, with its seed, seed-initial and install
/// data: now, or, where only a restart can (Rust code, a cluster), left for the next start. `out` has `loaded`, and
/// `pendingRestart` and `report`, beside [`offer_load`]'s. The full tier is enough, with no `ADMIN` and no recent sign-in as
/// `load#Component` asks: nothing in it is from outside, and that tier runs code on the server as it is. One that is
/// not loaded stays as it was made, with why in `restartReasons`.
pub(crate) fn load_made(context: &Context, location: &Path, out: &mut Parameters) {
    offer_load(context, location, out);
    out.insert("loaded".into(), Value::Bool(false));
    // a directory has no commit to attest, as load#Component says too
    if moqui_devkit::deploy::require_passed_run(&context.factory) {
        return not_loaded(out, &[moqui_devkit::deploy::GATE_REFUSAL.to_string()]);
    }
    let name = text(out, "componentName");
    if name.is_empty() {
        return;
    }
    let mode = if flag(out, "loadable") {
        Mode::Now
    } else {
        Mode::AtRestart
    };
    let report = load::load(&context.factory, &name, mode, &[]);
    match report.status.as_str() {
        "deployed" => {
            out.insert("loaded".into(), Value::Bool(true));
            out.insert("restart".into(), Value::Bool(false));
        }
        "pending-restart" => {
            out.insert("pendingRestart".into(), Value::Bool(true));
        }
        _ => not_loaded(out, &report.problems),
    }
    out.insert("report".into(), json_value(&report));
}

/// `out` of a component that was not loaded, and `why`.
fn not_loaded(out: &mut Parameters, why: &[String]) {
    out.insert("loadable".into(), Value::Bool(false));
    out.insert("restart".into(), Value::Bool(true));
    out.insert("restartReasons".into(), json_value(&why));
}

/// `get#FoundComponents`: the components in the component directories that are not loaded, each with what a load of it
/// would be ([`load_offer`]), those whose `component.xml` could not be read, and whether this user may load them: they
/// may be anyone's code, so that is `load#Component`'s to say (`ADMIN`).
fn get_found_components(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let _authz = ec.disable_authz();
    let (found, unread) = load::scan_all(&context.factory).map_err(|err| LibError::new(err.to_string()))?;
    // those a load left for the next start
    let pending: Vec<String> = context
        .facade
        .find("moqui.server.DeployedComponent")?
        .condition(moqui_core::entity::Condition::equals(
            "statusId",
            Value::string("DcpPendingRestart"),
        ))
        .list()?
        .into_values()
        .iter()
        .filter_map(|row| row.get("componentName").map(moqui_lib::object::to_plain_string))
        .collect();
    let rows: Vec<Json> = found
        .iter()
        .map(|component| {
            let mut row = load_offer(&context, &component.name);
            row["componentName"] = json!(component.name);
            row["pending"] = json!(pending.contains(&component.name));
            row["version"] = json!(component.version);
            row["location"] = json!(component.location);
            row
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("components".into(), json_value(&rows));
    out.insert("unread".into(), json_value(&unread));
    out.insert(
        "mayLoad".into(),
        Value::Bool(moqui_core::user::is_in_group("ADMIN").unwrap_or(false)),
    );
    Ok(out)
}

/// Run `command`, killed past `timeout`: whether it succeeded and its output, both streams.
/// `program` is the launcher's file name (`moq` or `moq.cmd`), named in the errors.
fn run_with_timeout(mut command: Command, program: &str, timeout: Duration) -> Result<(bool, String), LibError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NEW_PROCESS_GROUP, so `taskkill /T` reaches the bash and git that `moq.cmd` starts.
        command.creation_flags(0x0000_0200);
    }
    let child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| LibError::new(format!("could not run {program}: {err}")))?;
    let id = child.id();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    match receiver.recv_timeout(timeout) {
        Ok(Ok(output)) => Ok((
            output.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )),
        Ok(Err(err)) => Err(LibError::new(format!("{program}: {err}"))),
        Err(_) => {
            #[cfg(unix)]
            let _ = Command::new("kill").arg(id.to_string()).status();
            #[cfg(windows)]
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &id.to_string()])
                .stderr(std::process::Stdio::null())
                .status();
            // `id` is only named above. A host that is neither still has to mention it.
            #[cfg(not(any(unix, windows)))]
            let _ = id;
            Err(LibError::new(format!(
                "{program} ran past {} s and was stopped",
                timeout.as_secs()
            )))
        }
    }
}

#[cfg(test)]
#[path = "repos_tests.rs"]
mod tests;
