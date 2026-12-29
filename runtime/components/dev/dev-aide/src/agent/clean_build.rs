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

//! A clean build as proof for a landing (docs/tools/Dev-AIDE.md, Dev Assist): from the card of a landing that waits for them,
//! a person has the server build `moqui` from the session's tree, which is what would land, itself, in a volume made for that
//! build alone ([`crate::container_run::clean`]), and run on it the specs that the card names. A `moqui` that an agent built
//! is its word, as its commands could change it; this one no command of an agent's ever had. Each run is kept as a spec run of
//! a clean build (`DevAideSpecRun.moquiOf` `clean`) with the hash of the tree it was given, and counts on the card as a run on
//! the server's own `moqui` does, the Rust that lands with it.
//!
//! What a build is doing and what came of it is kept in memory, one for each user ([`BUILDS`]): it is of the process that runs
//! it, which a restart ends, and what counts on the card is in the kept spec runs, which the card reads again.

// hemp: dev-aide:process/CleanBuild
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_llm::approval::{self, ApprovalStatus, ApprovalView, TargetKind};
use serde_json::{json, Value as Json};

use super::specs::{self, progress_line, Again};
use super::{builds, land};
use crate::container_run::agent::{self as container, AgentRun, Ended, Limits, Refused, Whose};
use crate::container_run::clean::CleanVolume;
use crate::container_run::session::{moqui_hash, Session, SpecText};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

/// What builds `moqui` in a clean build's container, as an agent's `container` build does.
const BUILD: [&str; 6] = ["cargo", "build", "-p", "moqui", "--bin", "moqui"];
/// The most characters of a failed build's errors that are told.
const ERROR_CHARS: usize = 4_000;
/// Why a second build of a user's does not start.
const RUNS: &str = "A clean build of yours is running: one runs at a time. Stop it, or wait for its end.";

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(start_clean_build), start_clean_build)?;
    registry.service_function(moqui_core::service_location!(get_clean_build), get_clean_build)?;
    registry.service_function(moqui_core::service_location!(stop_clean_build), stop_clean_build)
}

// ---- what a build is doing ----

/// A user's clean build, running or ended.
#[derive(Clone, Debug)]
struct Build {
    approval: String,
    started: i64,
    ended: Option<i64>,
    /// What it does now, while it runs.
    line: String,
    /// `running`, then `passed`, `failed` (a spec failed or did not run), `stopped`, or `error` (no `moqui` was built).
    state: &'static str,
    error: Option<String>,
    /// Each group of specs that ran: `{line, passed}`.
    ran: Vec<Json>,
    notes: Vec<String>,
    stop: Arc<AtomicBool>,
}

/// The clean build of each user, the last one: one runs at a time for a user.
static BUILDS: Mutex<BTreeMap<String, Build>> = Mutex::new(BTreeMap::new());

/// Begin a clean build of `user`'s for the landing approval `approval`, which `notes` go with, while fewer than `most` of
/// anyone's run (`agent-build-slots`: each has a volume as large as a build slot): what stops it.
///
/// # Errors
///
/// That one of theirs runs, or as many as may.
fn claim(user: &str, approval: &str, notes: Vec<String>, most: usize) -> Result<Arc<AtomicBool>, String> {
    claim_in(&mut lock(&BUILDS), user, approval, notes, most)
}

/// [`claim`] in `all`.
fn claim_in(
    all: &mut BTreeMap<String, Build>,
    user: &str,
    approval: &str,
    notes: Vec<String>,
    most: usize,
) -> Result<Arc<AtomicBool>, String> {
    if all.get(user).is_some_and(|build| build.ended.is_none()) {
        return Err(RUNS.to_string());
    }
    let running = all.values().filter(|build| build.ended.is_none()).count();
    if running >= most.max(1) {
        return Err(format!(
            "{running} clean builds are running on this server, which is as many as may at once (dev-aide \
             agent-build-slots): try again when one has ended"
        ));
    }
    let stop = Arc::new(AtomicBool::new(false));
    all.insert(
        user.to_string(),
        Build {
            approval: approval.to_string(),
            started: moqui_core::user::now_millis(),
            ended: None,
            line: "Starting".to_string(),
            state: "running",
            error: None,
            ran: Vec::new(),
            notes,
            stop: Arc::clone(&stop),
        },
    );
    Ok(stop)
}

/// Change `user`'s running build.
fn with_build(user: &str, change: impl FnOnce(&mut Build)) {
    if let Some(build) = lock(&BUILDS).get_mut(user).filter(|build| build.ended.is_none()) {
        change(build);
    }
}

/// What came of a build.
struct Came {
    error: Option<String>,
    stopped: bool,
}

/// End `user`'s running build with what came of it.
fn end(user: &str, came: &Came) {
    with_build(user, |build| {
        let failed = build.ran.iter().any(|run| run["passed"] != true);
        build.state = match (&came.error, came.stopped) {
            (_, true) => "stopped",
            (Some(_), false) => "error",
            (None, false) if failed || !build.notes.is_empty() || build.ran.is_empty() => "failed",
            (None, false) => "passed",
        };
        build.error.clone_from(&came.error);
        build.line = String::new();
        build.ended = Some(moqui_core::user::now_millis());
    });
}

/// Ends the build of its user however its thread ends, a panic too.
struct Ends(String);

impl Drop for Ends {
    fn drop(&mut self) {
        end(
            &self.0,
            &Came {
                error: Some("The clean build ended before it was done".to_string()),
                stopped: false,
            },
        );
    }
}

// ---- where it runs ----

/// A test's stand-in for the containers of a clean build ([`stand_in`]): the tests of `moqui-host` have no container engine.
/// It stands in for the commands alone: the trees, their hashes and the kept runs are the server's as in a real build.
pub trait StandIn: Send + Sync {
    /// The build of `moqui`; what it printed when it failed.
    ///
    /// # Errors
    ///
    /// That it failed.
    fn build(&self) -> Result<(), String>;

    /// The clean `moqui` with the words of `argv` after it: its exit code and what it printed.
    fn run(&self, argv: &[String]) -> (i64, String);
}

static STAND_IN: Mutex<Option<Arc<dyn StandIn>>> = Mutex::new(None);

/// Put `stand_in` in place of the containers for the clean builds that start from now on, or with `None` the containers back.
/// For the tests of `moqui-host` alone, which have no container engine.
#[doc(hidden)]
pub fn stand_in(stand_in: Option<Arc<dyn StandIn>>) {
    *lock(&STAND_IN) = stand_in;
}

fn stood_in() -> Option<Arc<dyn StandIn>> {
    lock(&STAND_IN).clone()
}

/// Why no clean build runs here, as far as it is known without starting a container; `None` when it does, or when the first
/// build is to find out.
fn unavailable(context: &Context) -> Option<String> {
    if stood_in().is_some() {
        return None;
    }
    match container::check(&context.settings, context.factory.runtime_dir(), container::Ask::Never) {
        Ok(image) => container::no_builds(&context.settings, &image),
        Err(why) if why == container::NOT_ASKED => None,
        Err(why) => Some(why),
    }
}

/// Where a clean build runs its commands.
enum Runner {
    /// In containers, with the volume made for it.
    Containers(Arc<CleanVolume>),
    StandIn(Arc<dyn StandIn>),
}

/// The words of a refusal.
fn refused(why: Refused) -> String {
    match why {
        Refused::Unavailable(why) | Refused::Failed(why) => why,
        Refused::Canceled => "Stopped".to_string(),
    }
}

impl Runner {
    /// The containers of `user`'s build, with a new volume on the engine that holds the image.
    fn of(context: &Context, user: &str, canceled: &dyn Fn() -> bool) -> Result<Self, String> {
        if let Some(stand_in) = stood_in() {
            return Ok(Runner::StandIn(stand_in));
        }
        let image = container::image(context, canceled).map_err(refused)?;
        if let Some(why) = container::no_builds(&context.settings, &image) {
            return Err(why);
        }
        let volume = CleanVolume::make(&image.engine, context.factory.runtime_dir(), user)?;
        Ok(Runner::Containers(Arc::new(volume)))
    }

    /// Build `moqui` of the whole tree of `session`: the hash of the files it is built from, as they were given to the build.
    fn build(
        &self,
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        canceled: &dyn Fn() -> bool,
        show: &mut dyn FnMut(&str),
    ) -> Result<String, String> {
        let volume = match self {
            Runner::StandIn(stand_in) => {
                let hash = session.moqui_hash(&context.git(), context.settings.agent_build.disk_bytes())?;
                return stand_in.build().map(|()| hash);
            }
            Runner::Containers(volume) => volume,
        };
        let mut progress = |progress| show(&progress_line(progress));
        let run =
            AgentRun::prepare_clean_build(context, session, whose, volume, canceled, &mut progress).map_err(refused)?;
        let hash = moqui_hash(run.tree());
        show("Building moqui");
        let argv = BUILD.map(str::to_string);
        let command = container::Command {
            argv: &argv,
            ..container::Command::default()
        };
        let outcome = run.run(&command, canceled, show)?;
        match outcome.ended {
            Ended::Exited(0) => Ok(hash),
            Ended::Exited(code) => {
                let errors = builds::errors_of(&outcome.output, ERROR_CHARS).unwrap_or_else(|| {
                    let all: Vec<char> = outcome.output.chars().collect();
                    all[all.len().saturating_sub(ERROR_CHARS)..].iter().collect()
                });
                // what it printed is the work of the tree's code: the person reads it, no model does
                Err(format!("The build failed with exit code {code}:\n{errors}"))
            }
            other => Err(format!(
                "The build was {}",
                other
                    .stopped(context.settings.agent_build.timeout())
                    .unwrap_or_default()
            )),
        }
    }

    /// Run `group` on the `moqui` built.
    fn run(
        &self,
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        group: &Again,
        canceled: &dyn Fn() -> bool,
        show: &mut dyn FnMut(&str),
    ) -> Result<RanAgain, String> {
        let volume = match self {
            Runner::StandIn(stand_in) => {
                let most = Limits::of(&context.settings).disk_bytes();
                let (tree, _) = session.look(&context.git(), &group.component, most)?;
                let (code, output) = stand_in.run(&group.argv());
                return Ok(RanAgain {
                    hash: session.spec_hash(&tree, &group.component),
                    specs: session.specs_in(&tree, &group.component),
                    code: Some(code),
                    output,
                });
            }
            Runner::Containers(volume) => volume,
        };
        let mut progress = |progress| show(&progress_line(progress));
        let run = AgentRun::prepare_clean(
            context,
            session,
            whose,
            &group.component,
            volume,
            canceled,
            &mut progress,
        )
        .map_err(refused)?;
        let (hash, specs) = (
            session.spec_hash(run.tree(), &group.component),
            session.specs_in(run.tree(), &group.component),
        );
        let command = container::Command {
            argv: &group.argv(),
            browser: group.client,
            ..container::Command::default()
        };
        let outcome = run.run(&command, canceled, show)?;
        let code = match outcome.ended {
            Ended::Exited(code) => Some(code),
            _ => None,
        };
        Ok(RanAgain {
            hash,
            specs,
            code,
            output: outcome.output,
        })
    }
}

/// What came of a group of specs that ran on the `moqui` built.
struct RanAgain {
    /// The hash of the tree it was given, and the spec files of its component there.
    hash: String,
    specs: Vec<SpecText>,
    /// Its exit code, `None` when it was stopped.
    code: Option<i64>,
    /// What it printed.
    output: String,
}

// ---- the build ----

/// Build and run `groups` for `user`'s landing in `conversation`, as that user: what came of it, and of each group in their
/// build. The volume goes when it is done, however it ends.
fn carried_out(user: &str, conversation: &str, groups: &[Again], stop: &AtomicBool) -> Came {
    let canceled = || stop.load(Ordering::Relaxed);
    let mut show = |line: &str| with_build(user, |build| build.line = line.to_string());
    let failed = |error: String| Came {
        error: Some(error),
        stopped: canceled(),
    };
    let context = match super::context_in(conversation, user, Tier::Full) {
        Ok(context) => context,
        Err(error) => return failed(error.instruction),
    };
    let session = match Session::of(&context) {
        Ok(session) => session,
        Err(why) => return failed(why),
    };
    let whose = Whose { user, conversation };
    let runner = match Runner::of(&context, user, &canceled) {
        Ok(runner) => runner,
        Err(why) => return failed(why),
    };
    let built = match runner.build(&context, &session, whose, &canceled, &mut show) {
        Ok(built) => built,
        Err(why) => return failed(why),
    };
    let (git, most) = (context.git(), context.settings.agent_build.disk_bytes());
    // what moqui is built from is as it was built once the run is over, so the run's tree had it too
    let same = || session.moqui_hash(&git, most).is_ok_and(|now| now == built);
    for (at, group) in groups.iter().enumerate() {
        if canceled() {
            break;
        }
        show(&format!("Running {} ({} of {})", group.told(), at + 1, groups.len()));
        let ran = runner.run(&context, &session, whose, group, &canceled, &mut show);
        if ran.is_ok() && !same() {
            let why =
                "a file that moqui is built from changed since it was built, so it is not kept, and nothing more ran";
            with_build(user, |build| build.notes.push(format!("{}: {why}", group.told())));
            break;
        }
        match ran {
            Ok(ran) => {
                let kept = (ran.hash.as_str(), built.as_str(), ran.specs.as_slice());
                let (passed, result) = group.keep(&context, whose, kept, ran.code, &ran.output);
                let line = format!("{}: {result}", group.told());
                with_build(user, |build| build.ran.push(json!({"line": line, "passed": passed})));
            }
            Err(_) if canceled() => break,
            Err(why) => with_build(user, |build| {
                build.notes.push(format!("{} did not run: {why}", group.told()));
            }),
        }
    }
    Came {
        error: None,
        stopped: canceled(),
    }
}

// ---- the services ----

/// The landing approval `approval_id` of `user`'s, and the conversation it is of.
fn landing_of(context: &Context, user: &str, approval_id: &str) -> Result<(ApprovalView, String), LibError> {
    let none = || LibError::new(format!("There is no landing {approval_id} of yours"));
    let view = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        approval::load_for_owner(&context.facade, approval_id, user)
    })
    .unwrap_or_else(|| Err(LibError::new("no request is in progress")))?
    .filter(|view| view.target_kind == TargetKind::Landing)
    .ok_or_else(none)?;
    let run = moqui_llm::run::load_run(&context.facade, &view.run_id)?.ok_or_else(none)?;
    Ok((view, run.conversation_id))
}

fn user_of() -> Result<String, LibError> {
    moqui_core::user::current_user_id()?.ok_or_else(|| LibError::new("No user is logged in"))
}

/// `start#CleanBuild`: begin a clean build for the landing that waits for the user's decision.
fn start_clean_build(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    // as merge#Branch, and land; the tier refuses a request logged in by a header (tier::require)
    let context = Context::of(ec, Tier::Full)?;
    // a person's: never from an agent's fence or a sim
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Process, "start#CleanBuild")?;
    if !moqui_core::devtools::is_dev_instance() {
        return Err(LibError::new("A clean build runs only on a dev instance"));
    }
    let user = user_of()?;
    let approval_id = text(parameters, "approvalId");
    let (view, conversation) = landing_of(&context, &user, &approval_id)?;
    if view.status != ApprovalStatus::Pending {
        return Err(LibError::new(
            "The landing was decided: a clean build is for one that waits",
        ));
    }
    if let Some(why) = unavailable(&context) {
        return Err(LibError::new(why));
    }
    if lock(&BUILDS).get(&user).is_some_and(|build| build.ended.is_none()) {
        return Err(LibError::new(RUNS));
    }
    // the specs the card names, as it would name them now
    let session_context =
        super::context_in(&conversation, &user, Tier::Full).map_err(|error| LibError::new(error.instruction))?;
    let landings = land::look(&session_context, "").map_err(|error| LibError::new(error.instruction))?;
    let named = land::specs_of(&session_context, &user, &conversation, &landings.all);
    let session = Session::of(&session_context).map_err(LibError::new)?;
    let (groups, notes) = specs::again(&session, &named.runs);
    if groups.is_empty() {
        return Err(LibError::new(
            "No specs ran on exactly what lands, so a clean build has none to run: have the agent run them first",
        ));
    }
    let most = context.settings.agent_build.at_once;
    let stop = claim(&user, &approval_id, notes, most).map_err(LibError::new)?;
    let factory = Arc::clone(&context.factory);
    let thread_user = user.clone();
    let work = move || {
        let _ends = Ends(thread_user.clone());
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        let came = moqui_core::user::as_user(&thread_user, || {
            carried_out(&thread_user, &conversation, &groups, &stop)
        });
        if let Some(came) = came {
            end(&thread_user, &came);
        }
    };
    let started = std::thread::Builder::new()
        .name("dev-aide-clean-build".into())
        .spawn(moqui_core::context::framework_thread(work));
    match started {
        Ok(_) => tracing::info!("Dev AIDE: {user} started a clean build for the landing {approval_id}"),
        Err(err) => end(
            &user,
            &Came {
                error: Some(format!("The clean build did not start: {err}")),
                stopped: false,
            },
        ),
    }
    Ok(state_of(&context, &user, &approval_id, false))
}

/// `get#CleanBuild`: whether a clean build runs here, and the user's of the landing: what it does, or what came of it with the
/// specs of the card as they are now.
fn get_clean_build(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Full)?;
    let user = user_of()?;
    let approval_id = text(parameters, "approvalId");
    let (view, conversation) = landing_of(&context, &user, &approval_id)?;
    let ended = lock(&BUILDS)
        .get(&user)
        .is_some_and(|build| build.approval == approval_id && build.ended.is_some());
    let mut out = state_of(&context, &user, &approval_id, true);
    if ended && view.status == ApprovalStatus::Pending {
        let card = super::context_in(&conversation, &user, Tier::Full).and_then(|session_context| {
            let landings = land::look(&session_context, "")?;
            Ok(land::specs_of(&session_context, &user, &conversation, &landings.all))
        });
        match card {
            Ok(specs) => out.insert("specs".into(), json_value(&specs.json())),
            Err(error) => out.insert("specsError".into(), Value::string(error.instruction)),
        };
    }
    Ok(out)
}

/// `stop#CleanBuild`: stop the user's clean build of the landing.
fn stop_clean_build(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    // as start#CleanBuild: not by a header login, nor under a fence
    let context = Context::of(ec, Tier::Full)?;
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Process, "stop#CleanBuild")?;
    let user = user_of()?;
    let approval_id = text(parameters, "approvalId");
    let mut stopped = false;
    with_build(&user, |build| {
        if build.approval == approval_id {
            build.stop.store(true, Ordering::Relaxed);
            build.line = "Stopping".to_string();
            stopped = true;
        }
    });
    let mut out = state_of(&context, &user, &approval_id, false);
    out.insert("stopped".into(), Value::Bool(stopped));
    Ok(out)
}

/// What `user`'s clean build of `approval_id` does or came to (`state` `none` when there is none), and with `available` whether
/// one runs here.
fn state_of(context: &Context, user: &str, approval_id: &str, available: bool) -> Parameters {
    let mut out = Parameters::new();
    if available {
        let why = unavailable(context);
        out.insert("available".into(), Value::Bool(why.is_none()));
        if let Some(why) = why {
            out.insert("reason".into(), Value::string(why));
        }
    }
    let build = lock(&BUILDS).get(user).cloned();
    let Some(build) = build.filter(|build| build.approval == approval_id) else {
        out.insert("state".into(), Value::string("none"));
        if lock(&BUILDS).get(user).is_some_and(|build| build.ended.is_none()) {
            out.insert(
                "busy".into(),
                Value::string("A clean build of another landing of yours is running"),
            );
        }
        return out;
    };
    out.insert("state".into(), Value::string(build.state));
    out.insert("line".into(), Value::string(build.line));
    out.insert("started".into(), moqui_core::user::stamp_value(build.started));
    if let Some(ended) = build.ended {
        out.insert("ended".into(), moqui_core::user::stamp_value(ended));
    }
    if let Some(error) = build.error {
        out.insert("error".into(), Value::string(error));
    }
    out.insert("ran".into(), json_value(&json!(build.ran)));
    out.insert("notes".into(), json_value(&json!(build.notes)));
    out
}

#[cfg(test)]
#[path = "clean_build_tests.rs"]
mod tests;
