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

//! The tools a manager agent works with its workers by (docs/ai/Assist.md "Workers"): [`DelegateTask`], [`TaskStatus`],
//! [`TaskWait`], [`TaskSend`] and [`TaskCancel`], offered to a run whose agent names agents in `allowedWorkers`
//! ([`super::caps::WORKERS`]). What they do to the record is [`crate::run::tasks`]'s, the workers' runs
//! [`crate::run::workers`]'s.
//!
//! `delegate_task` starts a worker and answers at once with the task's id, so several in one reply all start. What a
//! worker leaves comes to the manager by itself as its run goes on: no tool here answers with it. `task_wait` pauses the
//! manager until it comes, with no thread held.
//!
//! Giving a task is as much a write as its worker may do: in Plan only a worker whose policy does nothing but read is
//! given one. It asks for no approval, since each write of the worker's does.

use std::sync::Arc;

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{fence, EntityFacade};
use serde_json::{json, Value as Json};

use super::format::ToolError;
use super::schema::{object, Property};
use super::{caps, AgentTool, Classification, ToolInput, ToolOutcome, ToolPolicy, ToolSpec};
use crate::approval::mode;
use crate::run::context::TurnContext;
use crate::run::tasks::{self, Task, TaskStart, TaskState, Until};
use crate::run::waits::{self, Ended, Why};
use crate::run::{quietly, workers, AgentDef, RunLimits};
use crate::text_of;

/// The longest task or message a manager gives a worker, and the longest title.
const TEXT_MAX: usize = 64_000;
const TITLE_MAX: usize = 200;
/// The most paths of a task.
const PATHS_MAX: usize = 50;

/// What a component adds to the tasks of some workers, so that they get it from the server and not in their manager's words: a
/// reviewer's change, which the development tools (dev-aide) read from the tree. This crate knows nothing of what it is.
pub trait TaskAdds: Send + Sync {
    /// What goes after the task or message that the run of `ctx` gives its worker `worker_id`; `None` for a worker that gets
    /// nothing more.
    ///
    /// # Errors
    ///
    /// Why the worker could not do the task without it, for the model: it is not started then.
    fn adds(&self, ctx: &TurnContext<'_>, worker_id: &str) -> Result<Option<Added>, ToolError>;

    /// What goes after the task that starts the worker `worker_id`'s conversation, and after no later message: what it
    /// needs to know of where it works.
    ///
    /// # Errors
    ///
    /// Why the worker could not do the task without it, for the model: it is not started then.
    fn starts(&self, _ctx: &TurnContext<'_>, _worker_id: &str) -> Result<Option<Added>, ToolError> {
        Ok(None)
    }

    /// Whether the worker in the conversation `worker` can go on with one more message.
    ///
    /// # Errors
    ///
    /// Why not, for the model: it needs a new task.
    fn goes_on(&self, _ctx: &TurnContext<'_>, _worker: &str) -> Result<(), ToolError> {
        Ok(())
    }

    /// Make ready for `giving` before it is given: for a worker that writes, the manager's own tree that its work begins from.
    /// Out: what the manager is told of it, if anything.
    ///
    /// # Errors
    ///
    /// Why the task is not given, for the model.
    fn prepares(&self, _ctx: &TurnContext<'_>, _giving: &Giving<'_>) -> Result<Option<String>, ToolError> {
        Ok(None)
    }

    /// The paths of a task as they are compared with those of others: each as the repository it is in and its path there,
    /// so that two names of one file meet. `None` from a component that does not know them.
    ///
    /// # Errors
    ///
    /// Why a path names nothing, for the model.
    fn resolves(&self, _ctx: &TurnContext<'_>, _giving: &Giving<'_>) -> Result<Option<Vec<String>>, ToolError> {
        Ok(None)
    }

    /// `giving` was given as the task `task_id` to the worker in the conversation `worker`, whose run has not begun: make
    /// what it works in. Called again for a call made again, where what was made before is kept. Out: `text`, where it
    /// works, for the task's record; `said`, that for the manager.
    ///
    /// # Errors
    ///
    /// Why it cannot work: the task is canceled then.
    fn begun(
        &self,
        _ctx: &TurnContext<'_>,
        _giving: &Giving<'_>,
        _task_id: &str,
        _worker: &str,
    ) -> Result<Option<Added>, ToolError> {
        Ok(None)
    }
}

/// A task as `delegate_task` gives it, for [`TaskAdds::prepares`] and [`TaskAdds::begun`].
#[derive(Clone, Copy, Debug)]
pub struct Giving<'a> {
    pub worker_id: &'a str,
    /// The worker's rules let it change something.
    pub writes: bool,
    /// It keeps to local models and its manager does not: it writes nothing then ([`crate::run::wall`]).
    pub walled: bool,
    /// The files or components it changes, as the manager named them.
    pub paths: &'a [String],
}

/// What is added to a task.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Added {
    /// What goes after the manager's text.
    pub text: String,
    /// That in a few words, for the line of the call that its user sees and for the manager: `with the change of 3 files`.
    pub said: String,
}

/// What adds to tasks, submitted with [`submit_task_adds!`](crate::submit_task_adds).
pub struct TaskAddsRegistration {
    pub adds: &'static dyn TaskAdds,
}

inventory::collect!(TaskAddsRegistration);

/// Register what adds to workers' tasks (a static) from a linked crate.
#[macro_export]
macro_rules! submit_task_adds {
    ($adds:expr) => {
        $crate::tools::submit! {
            $crate::tools::tasks::TaskAddsRegistration { adds: $adds }
        }
    };
}

/// `text` with what the server adds to it for the worker `worker_id`, the task that `starts` its conversation with more, and
/// that in a few words.
fn with_added(ctx: &TurnContext<'_>, worker_id: &str, text: String, starts: bool) -> Result<Added, ToolOutcome> {
    let (mut text, mut said) = (text, String::new());
    for registered in inventory::iter::<TaskAddsRegistration> {
        let mut added = vec![registered.adds.adds(ctx, worker_id)];
        if starts {
            added.push(registered.adds.starts(ctx, worker_id));
        }
        for added in added {
            let Some(added) = added.map_err(|error| error.outcome())? else {
                continue;
            };
            text.push_str("\n\n");
            text.push_str(&added.text);
            if !added.said.is_empty() {
                said.push_str(&format!(", {}", added.said));
            }
        }
    }
    Ok(Added { text, said })
}

/// The agents `agent` may give tasks to: those its `allowedWorkers` names that are there and not disabled, and not itself.
pub(crate) fn workers_of(facade: &EntityFacade, agent: &AgentDef) -> Vec<AgentDef> {
    let mut out: Vec<AgentDef> = Vec::new();
    for worker_id in &agent.allowed_workers {
        if *worker_id == agent.agent_id || out.iter().any(|worker| worker.agent_id == *worker_id) {
            continue;
        }
        match quietly(|| AgentDef::load(facade, worker_id)) {
            Ok(Some(worker)) if !worker.disabled => out.push(worker),
            Ok(_) => tracing::warn!(
                "agent {} names worker {worker_id}, which is not an enabled agent",
                agent.agent_id
            ),
            Err(error) => tracing::error!("worker {worker_id} of agent {} was not read: {error}", agent.agent_id),
        }
    }
    out
}

/// Whether the worker's tool policy lets it do nothing but read. One that cannot be read does not say so.
fn only_reads(facade: &EntityFacade, worker_id: &str) -> bool {
    quietly(|| ToolPolicy::load(facade, worker_id)).is_ok_and(|policy| policy.only_reads())
}

/// The tools of a run of `agent` that say what is its own: `delegate_task` with the agents it may name, and which of them
/// keep to local models where the run itself does not (`keeps_local`).
///
/// They are what the workers are: a read where each of them only reads, else a write. An agent whose `policy` caps it at
/// reads has the workers that only read.
pub(crate) fn of_agent(
    facade: &EntityFacade,
    agent: &AgentDef,
    policy: &ToolPolicy,
    keeps_local: bool,
) -> Vec<Arc<dyn AgentTool>> {
    let mut workers = workers_of(facade, agent);
    if !policy.rule_as(DELEGATE, Classification::Write).offered {
        workers.retain(|worker| only_reads(facade, &worker.agent_id));
    }
    if workers.is_empty() {
        return Vec::new();
    }
    let class = if workers.iter().all(|worker| only_reads(facade, &worker.agent_id)) {
        Classification::Read
    } else {
        Classification::Write
    };
    let registry = ExecutionContext::with_current(|ec| crate::facade(ec.factory()).registry(facade));
    let walled = |worker: &AgentDef| {
        let feature = crate::run::model::worker_feature(worker);
        !keeps_local
            && registry
                .as_ref()
                .is_some_and(|registry| registry.local_only(Some(feature), worker.local_only))
    };
    let workers: Vec<(AgentDef, bool)> = workers
        .into_iter()
        .map(|worker| {
            let walled = walled(&worker);
            (worker, walled)
        })
        .collect();
    vec![
        Arc::new(DelegateTask::naming(&workers, class)),
        Arc::new(TaskSend::of(class)),
        Arc::new(TaskCancel::of(class)),
    ]
}

/// How a manager elsewhere works with a worker that keeps to local models ([`crate::run::wall`]).
const WALLED: &str = "\nOne that keeps to local models reads what must not reach yours. You are told when it ended; the user \
reads its answer, and you get of it what they send on. So ask for a small answer in a fixed form that a person can judge \
at a glance: a number, a yes or no, a list of three. What the user wants to read themselves need not pass by you: say so \
in the task, and tell them it is on the task's card. Such a worker only reads, and changes nothing.";

const DELEGATE: &str = "delegate_task";

fn spec(name: &str, description: &str, parameters: Json, class: Classification) -> ToolSpec {
    ToolSpec::new(name, description, parameters, class).needs(&[caps::WORKERS])
}

/// An argument's text, trimmed.
fn text(args: &Json, key: &str) -> String {
    args.get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn fails(code: &str, text: impl Into<String>) -> ToolOutcome {
    ToolError::new(code, text.into()).outcome()
}

/// The run of a call and the database, or why there is none.
fn place(ctx: &TurnContext<'_>) -> Result<(String, String, EntityFacade), ToolOutcome> {
    let run = ctx
        .run
        .ok_or_else(|| fails("no_run", "A worker is called only from a run."))?;
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .ok_or_else(|| fails("unavailable", "The database is not open."))?;
    Ok((run.run_id.clone(), run.conversation_id.clone(), facade))
}

fn unread(error: &moqui_lib::error::Error) -> ToolOutcome {
    tracing::error!("the tasks of a run could not be read: {error}");
    fails("unavailable", "The tasks could not be read now. Try again.")
}

/// The refusal in Plan of a worker that may change something.
fn refused_in_plan(ctx: &TurnContext<'_>, facade: &EntityFacade, worker_id: &str) -> Option<ToolOutcome> {
    if !mode::planning(ctx) {
        return None;
    }
    (!only_reads(facade, worker_id)).then(|| mode::refuse(ctx)).flatten()
}

/// The refusal of work for a worker whose policy lets it write by now, by a tool that is a read of `class`
/// ([`of_agent`]).
fn refused_to_read(class: Classification, facade: &EntityFacade, worker_id: &str) -> Option<ToolOutcome> {
    (class.is_read() && !only_reads(facade, worker_id)).then(|| {
        fails(
            "not_allowed",
            format!("{worker_id} may change something, and you may only read: give it nothing to do."),
        )
    })
}

/// `delegate_task`: start a worker. With the workers that keep to local models where their manager does not
/// ([`crate::run::wall`]).
pub struct DelegateTask(ToolSpec, Vec<String>);

impl DelegateTask {
    fn naming(workers: &[(AgentDef, bool)], class: Classification) -> Self {
        let mut about = String::from(
            "Give a task to another agent, a worker, which works on it alone while you go on. Answers at once with the \
             task's id; what the worker finds comes to you by itself when it ends. Give several in one reply to have them \
             done at the same time. Use it for separate questions, a wide search or a fresh look at finished work, not for \
             what you can do in a call or two.",
        );
        if !workers.is_empty() {
            about.push_str("\nThe agents:");
        }
        for (worker, walled) in workers {
            let says = worker.row.as_ref().and_then(|row| text_of(row, "description"));
            let name = if worker.name.is_empty() {
                &worker.agent_id
            } else {
                &worker.name
            };
            let says = says.unwrap_or_else(|| name.clone());
            about.push_str(&format!(
                "\n- {}: {}",
                worker.agent_id,
                crate::prompt::one_line(&says, 300)
            ));
            if *walled {
                about.push_str(" (keeps to local models)");
            }
        }
        let walled = workers
            .iter()
            .filter(|(_, walled)| *walled)
            .map(|(worker, _)| worker.agent_id.clone())
            .collect();
        if workers.iter().any(|(_, walled)| *walled) {
            about.push_str(WALLED);
        }
        let mut spec = spec(
            DELEGATE,
            &about,
            object(&[
                Property::required("agent", "string", "The worker's agent id"),
                Property::required("title", "string", "A few words for the user, who sees the task by them"),
                Property::required(
                    "task",
                    "string",
                    "The task, with everything it needs and the form of answer you want: the worker sees nothing else of \
                     this conversation",
                ),
                Property::optional(
                    "mode",
                    "string",
                    "async (default): you go on at once. wait: you go on when it ended",
                ),
                Property::optional("documents","array","Explicit linked document refs, e.g. [D7]. The worker must have access and receives new references."),
                Property::optional(
                    "paths",
                    "array",
                    "For a worker that changes files: the files or components it changes (component://... or root:path), \
                     its own; another open task with one of them is refused",
                ),
            ]),
            class,
        );
        spec.title = "Give a task".to_string();
        spec.may_pause = true;
        Self(spec, walled)
    }
}

impl Default for DelegateTask {
    fn default() -> Self {
        Self::naming(&[], Classification::Write)
    }
}

/// The `paths` of a call: at most [`PATHS_MAX`], each trimmed and not empty.
fn paths_of(args: &Json) -> Result<Vec<String>, ToolOutcome> {
    let given = args.get("paths").and_then(Json::as_array).cloned().unwrap_or_default();
    let paths: Vec<String> = given
        .iter()
        .filter_map(Json::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect();
    if paths.len() > PATHS_MAX || paths.iter().any(|path| path.chars().count() > TITLE_MAX * 2) {
        return Err(fails(
            "arguments",
            format!("Name at most {PATHS_MAX} paths, a component or a folder for many files."),
        ));
    }
    Ok(paths)
}

impl AgentTool for DelegateTask {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let (agent, title) = (text(args, "agent"), text(args, "title"));
        (!title.is_empty()).then(|| format!("{agent}: {title}"))
    }

    /// It finds the task it started by its own id.
    fn runs_again(&self, _args: &Json) -> bool {
        true
    }

    /// A worker that only reads is for Plan too; the call refuses another there.
    fn plans(&self) -> bool {
        true
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let (manager_id, conversation_id, facade) = match place(ctx) {
            Ok(place) => place,
            Err(outcome) => return outcome,
        };
        let (agent_id, title, task) = (text(&args, "agent"), text(&args, "title"), text(&args, "task"));
        let paths = match paths_of(&args) {
            Ok(paths) => paths,
            Err(outcome) => return outcome,
        };
        if title.is_empty() || task.is_empty() || task.chars().count() > TEXT_MAX {
            return fails(
                "arguments",
                format!("Call delegate_task with agent, title and task, everything the worker needs (at most {TEXT_MAX} characters)."),
            );
        }
        let waits = text(&args, "mode") == "wait";
        let workers = workers_of(&facade, ctx.agent);
        let Some(worker) = workers.iter().find(|worker| worker.agent_id == agent_id) else {
            let names: Vec<&str> = workers.iter().map(|worker| worker.agent_id.as_str()).collect();
            return fails(
                "unknown_agent",
                format!("You have no worker {agent_id}. Your workers are: {}.", names.join(", ")),
            );
        };
        let call_id = ctx.call.tool_call_id.clone();
        let known = match quietly(|| tasks::of_call(&facade, &call_id)) {
            Ok(known) => known,
            Err(error) => return unread(&error),
        };
        let mut said = String::new();
        let giving = Giving {
            worker_id: &worker.agent_id,
            writes: !only_reads(&facade, &worker.agent_id),
            walled: self.1.contains(&worker.agent_id),
            paths: &paths,
        };
        let found = match known {
            Some(task) => {
                // a call made again after a crash between the start and what the worker works in, whose run nobody handed on
                if task.held && task.state == TaskState::Working {
                    match made_for(ctx, &facade, &giving, &task) {
                        Ok(made) => said.push_str(&made),
                        // as the first call ends it: held with no tree, nothing would ever run it or let its paths go
                        Err(outcome) => {
                            ended_unmade(&facade, &manager_id, &task);
                            return outcome;
                        }
                    }
                    hand_on(&facade, &task);
                }
                task
            }
            None => {
                let refused = refused_in_plan(ctx, &facade, &worker.agent_id);
                let class = self.0.classification;
                if let Some(refused) = refused.or_else(|| refused_to_read(class, &facade, &worker.agent_id)) {
                    return refused;
                }
                let mut keys = paths.clone();
                for registered in inventory::iter::<TaskAddsRegistration> {
                    match registered.adds.resolves(ctx, &giving) {
                        Ok(Some(resolved)) => keys = resolved,
                        Ok(None) => {}
                        Err(error) => return error.outcome(),
                    }
                }
                match quietly(|| tasks::sharing(&facade, &conversation_id, &keys)) {
                    Ok(shared) => {
                        if let Some((other, path)) = shared.first() {
                            return fails(
                                "paths_taken",
                                format!(
                                    "Task {} ({}) has {path}: give each worker files or a component of its own, or wait \
                                     until that task ended and its work was taken (vcs take) or dropped (vcs drop).",
                                    other.task_id, other.title
                                ),
                            );
                        }
                    }
                    Err(error) => return unread(&error),
                }
                let mut notes = Vec::new();
                for registered in inventory::iter::<TaskAddsRegistration> {
                    match registered.adds.prepares(ctx, &giving) {
                        Ok(note) => notes.extend(note),
                        Err(error) => return error.outcome(),
                    }
                }
                // what was made stays if the task is not given after all, and the manager is told so then too
                let made = notes.join(". ");
                for note in &notes {
                    said.push_str(&format!(". {note}"));
                }
                let task = match with_added(ctx, &worker.agent_id, task, true) {
                    Ok(added) => {
                        said.push_str(&added.said);
                        added.text
                    }
                    Err(outcome) => return with_notes(outcome, &made),
                };
                // the run of the worker is the runtime's own record, also where the tool is a read
                let _lifted = fence::lift();
                let ask = workers::Ask {
                    worker_id: &worker.agent_id,
                    text: &task,
                    conversation_id: None,
                    task: TaskStart {
                        tool_call_id: call_id.clone(),
                        title: crate::prompt::one_line(&title, TITLE_MAX),
                        waits,
                        again: None,
                        paths: keys.clone(),
                        held: giving.writes,
                    },
                };
                let documents = if let Some(refs) = args["documents"].as_array() {
                    let max = crate::tools::apps::factory()
                        .ok()
                        .and_then(|f| usize::try_from(crate::facade(&f).conf().assist.max_attachments).ok())
                        .unwrap_or_default();
                    if refs.len() > max
                        || !matches!(
                            ctx.surface,
                            crate::prompt::Surface::Drawer | crate::prompt::Surface::Tui | crate::prompt::Surface::Job
                        )
                    {
                        return with_notes(fails("arguments", "Too many documents or unsupported surface."), &made);
                    }
                    match crate::assist::documents::transfer(&facade, &ctx.user.user_id, &conversation_id, refs) {
                        Ok(parts) => parts,
                        Err(_) => {
                            return with_notes(
                                fails(
                                    "unavailable",
                                    "Only linked documents of this conversation may be given to the worker.",
                                ),
                                &made,
                            )
                        }
                    }
                } else {
                    Vec::new()
                };
                let begun = match workers::start_with_documents(&manager_id, &ask, limits_of(ctx), documents) {
                    Ok(begun) => begun,
                    Err(why) => return with_notes(fails("worker", why), &made),
                };
                let task = match quietly(|| tasks::of_call(&facade, &call_id)) {
                    Ok(Some(task)) => task,
                    Ok(None) => return with_notes(fails("worker", "The worker could not start."), &made),
                    Err(error) => return with_notes(unread(&error), &made),
                };
                if giving.writes {
                    match made_for(ctx, &facade, &giving, &task) {
                        Ok(tree) => said.push_str(&tree),
                        Err(outcome) => {
                            ended_unmade(&facade, &manager_id, &task);
                            return with_notes(outcome, &made);
                        }
                    }
                    if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
                        if let Err(error) = crate::run::submit_started(&factory, &begun) {
                            tracing::error!("the run of task {} was not handed on: {error}", task.task_id);
                        }
                    }
                }
                ctx.events
                    .emit("worker.started", started(&manager_id, &task, &worker.name));
                task
            }
        };
        if waits {
            return wait_for(&facade, &manager_id, &Until::Task(found.task_id.clone()));
        }
        ToolOutcome::text(format!(
            "Task {} is with {}{said}: {}. Go on with your own work; what it leaves comes to you when it ends.",
            found.task_id, found.agent_id, found.title
        ))
        .with_brief(format!("task {}{said}", found.task_id))
    }

    fn resume(&self, _ctx: &mut TurnContext<'_>, _args: Json, input: &ToolInput) -> ToolOutcome {
        waited(input)
    }
}

/// Make what the worker of `task` works in ([`TaskAdds::begun`]), and keep it on the task. Out: what the manager is told of it.
fn made_for(
    ctx: &TurnContext<'_>,
    facade: &EntityFacade,
    giving: &Giving<'_>,
    task: &Task,
) -> Result<String, ToolOutcome> {
    let (mut text, mut said) = (Vec::new(), String::new());
    for registered in inventory::iter::<TaskAddsRegistration> {
        let made = registered
            .adds
            .begun(ctx, giving, &task.task_id, &task.child_conversation_id)
            .map_err(|error| error.outcome())?;
        if let Some(made) = made {
            text.push(made.text);
            said.push_str(&format!(", {}", made.said));
        }
    }
    let _lifted = fence::lift();
    let text = (!text.is_empty()).then(|| text.join("\n"));
    quietly(|| tasks::made(facade, &task.task_id, text.as_deref())).map_err(|error| unread(&error))?;
    Ok(said)
}

/// `outcome`, a failure, with `made`: what was made for the task before, which stays.
pub(crate) fn with_notes(outcome: ToolOutcome, made: &str) -> ToolOutcome {
    if made.is_empty() {
        return outcome;
    }
    let ToolOutcome::Failed(text) = outcome else {
        return outcome;
    };
    let told = format!("The task was not given; what was made for it stays: {made}.");
    match serde_json::from_str::<Json>(&text) {
        Ok(mut error) if error.get("instruction").is_some_and(Json::is_string) => {
            let instruction = error["instruction"].as_str().unwrap_or_default().to_string();
            error["instruction"] = json!(format!("{instruction} {told}"));
            ToolOutcome::Failed(error.to_string())
        }
        _ => ToolOutcome::Failed(format!("{text} {told}")),
    }
}

/// Hand the held run of `task` to the pool, once what its worker works in is made. A failure is logged: the sweep takes it over.
fn hand_on(facade: &EntityFacade, task: &Task) {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return;
    };
    let run = match quietly(|| crate::run::load_run(facade, &task.child_run_id)) {
        Ok(Some(run)) => run,
        Ok(None) => return,
        Err(error) => {
            tracing::error!("the run of task {} was not read: {error}", task.task_id);
            return;
        }
    };
    let started = crate::run::Started {
        run_id: run.run_id,
        conversation_id: run.conversation_id,
        state: run.state,
        queued: false,
        existing: false,
    };
    if let Err(error) = crate::run::submit_started(&factory, &started) {
        tracing::error!("the run of task {} was not handed on: {error}", task.task_id);
    }
}

/// End the task whose worker had nothing made to work in, before its run began. A failure is logged: its run is stopped by the
/// sweep then.
fn ended_unmade(facade: &EntityFacade, manager_id: &str, task: &Task) {
    let _lifted = fence::lift();
    if let Err(error) = quietly(|| tasks::cancel(facade, manager_id, &task.task_id)) {
        tracing::error!("task {} was not ended: {error}", task.task_id);
    }
    if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
        workers::stop(&factory, &task.child_run_id);
    }
}

/// The payload of `worker.started`.
fn started(manager_id: &str, task: &Task, agent_name: &str) -> Json {
    json!({"runId": manager_id, "taskId": task.task_id, "title": task.title, "agentId": task.agent_id, "name": agent_name,
        "workerRunId": task.child_run_id, "workerConversationId": task.child_conversation_id, "turn": task.turn})
}

/// What the worker's run may spend beside its own agent's caps: the seconds its manager has left.
fn limits_of(ctx: &TurnContext<'_>) -> RunLimits {
    let left = |max: u64| max.saturating_sub(u64::try_from(ctx.budget.active_ms.max(0) / 1000).unwrap_or(0));
    RunLimits {
        max_run_seconds: ctx.budget.caps.max_run_seconds.map(|max| left(max).max(1)),
        ..RunLimits::default()
    }
}

/// Pause for `until`, or answer at once when it has come.
fn wait_for(facade: &EntityFacade, run_id: &str, until: &Until) -> ToolOutcome {
    match quietly(|| tasks::wait_over(facade, run_id, &until.key())) {
        Ok(true) => ToolOutcome::text(COME),
        Ok(false) => ToolOutcome::Pause(waits::for_tasks(until, None)),
        Err(error) => unread(&error),
    }
}

/// What a wait answers when it is over: the results are told after it, not in it.
const COME: &str = "Nothing is left to wait for. What ended and you have not read follows.";

/// What a call that waited for tasks answers.
fn waited(input: &ToolInput) -> ToolOutcome {
    let Some(ended) = Ended::of(input) else {
        return ToolOutcome::text(COME);
    };
    match ended.why {
        Why::Message => ToolOutcome::text(
            "The user wrote, so the wait ended; the tasks go on. Answer the user, then wait again if you still need to.",
        ),
        _ => ToolOutcome::text(COME).with_brief(format!("{} s", ended.seconds)),
    }
}

/// The task an argument names among those of this conversation.
fn named(facade: &EntityFacade, conversation_id: &str, args: &Json) -> Result<Task, ToolOutcome> {
    let wanted = text(args, "task");
    let all = quietly(|| tasks::of_conversation(facade, conversation_id)).map_err(|error| unread(&error))?;
    let ids: Vec<String> = all.iter().map(|task| task.task_id.clone()).collect();
    all.into_iter().find(|task| task.task_id == wanted).ok_or_else(|| {
        let known = if ids.is_empty() {
            "You gave none yet.".to_string()
        } else {
            format!("Yours are: {}.", ids.join(", "))
        };
        fails("no_task", format!("There is no task {wanted}. {known}"))
    })
}

/// `task_status`: how the tasks of this conversation stand.
pub struct TaskStatus(ToolSpec);

impl Default for TaskStatus {
    fn default() -> Self {
        let mut spec = spec(
            "task_status",
            "How the tasks you gave stand: the state of each, what its worker does now and what it spent. You need not ask \
             to learn that one ended: that is told to you.",
            object(&[Property::optional("task", "string", "One task's id; all of them without it")]),
            Classification::Read,
        );
        spec.title = "Tasks".to_string();
        Self(spec)
    }
}

impl AgentTool for TaskStatus {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let (_, conversation_id, facade) = match place(ctx) {
            Ok(place) => place,
            Err(outcome) => return outcome,
        };
        let shown = if text(&args, "task").is_empty() {
            match quietly(|| tasks::of_conversation(&facade, &conversation_id)) {
                Ok(all) => all,
                Err(error) => return unread(&error),
            }
        } else {
            match named(&facade, &conversation_id, &args) {
                Ok(task) => vec![task],
                Err(outcome) => return outcome,
            }
        };
        if shown.is_empty() {
            return ToolOutcome::text("You gave no tasks yet.");
        }
        let lines: Result<Vec<String>, _> = shown
            .iter()
            .map(|task| quietly(|| tasks::status_line(&facade, task)))
            .collect();
        match lines {
            Ok(lines) => ToolOutcome::text(lines.join("\n")),
            Err(error) => unread(&error),
        }
    }
}

/// `task_wait`: pause until a task, or all, ended.
pub struct TaskWait(ToolSpec);

impl Default for TaskWait {
    fn default() -> Self {
        let mut spec = spec(
            "task_wait",
            "Wait until your tasks ended, when you can do nothing more without what they find. The user may write meanwhile, \
             which ends the wait.",
            object(&[
                Property::optional("task", "string", "Wait for this task alone"),
                Property::optional("until", "string", "all (default): every task ended. any: the next one did"),
            ]),
            Classification::Read,
        );
        spec.title = "Wait for tasks".to_string();
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for TaskWait {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let (run_id, conversation_id, facade) = match place(ctx) {
            Ok(place) => place,
            Err(outcome) => return outcome,
        };
        let until = if !text(&args, "task").is_empty() {
            match named(&facade, &conversation_id, &args) {
                Ok(task) => Until::Task(task.task_id),
                Err(outcome) => return outcome,
            }
        } else if text(&args, "until") == "any" {
            Until::Any
        } else {
            Until::All
        };
        wait_for(&facade, &run_id, &until)
    }

    fn resume(&self, _ctx: &mut TurnContext<'_>, _args: Json, input: &ToolInput) -> ToolOutcome {
        waited(input)
    }
}

/// `task_send`: one more message to a worker.
pub struct TaskSend(ToolSpec);

impl Default for TaskSend {
    fn default() -> Self {
        Self::of(Classification::Write)
    }
}

impl TaskSend {
    fn of(class: Classification) -> Self {
        let mut spec = spec(
            "task_send",
            "One more message to the worker of a task: it reads it at its next step while it works, and goes on from where \
             it was when it had ended.",
            object(&[
                Property::required("task", "string", "The task's id"),
                Property::required("message", "string", "What the worker is to know or do now"),
            ]),
            class,
        );
        spec.title = "Write to a worker".to_string();
        // it never pauses, but is no read to run beside others
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for TaskSend {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        super::title::text(args, "message").map(|message| format!("{}: {message}", text(args, "task")))
    }

    /// The message has the call's id, so it is sent once.
    fn runs_again(&self, _args: &Json) -> bool {
        true
    }

    fn plans(&self) -> bool {
        true
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let (manager_id, conversation_id, facade) = match place(ctx) {
            Ok(place) => place,
            Err(outcome) => return outcome,
        };
        let message = text(&args, "message");
        if message.is_empty() || message.chars().count() > TEXT_MAX {
            return fails(
                "arguments",
                format!("Call task_send with task and message (at most {TEXT_MAX} characters)."),
            );
        }
        let task = match named(&facade, &conversation_id, &args) {
            Ok(task) => task,
            Err(outcome) => return outcome,
        };
        let refused = refused_in_plan(ctx, &facade, &task.agent_id);
        if let Some(refused) = refused.or_else(|| refused_to_read(self.0.classification, &facade, &task.agent_id)) {
            return refused;
        }
        for registered in inventory::iter::<TaskAddsRegistration> {
            if let Err(error) = registered.adds.goes_on(ctx, &task.child_conversation_id) {
                return error.outcome();
            }
        }
        let message = match with_added(ctx, &task.agent_id, message, false) {
            Ok(added) => added.text,
            Err(outcome) => return outcome,
        };
        let _lifted = fence::lift();
        // a message to its run would be lost with it
        if task.state != TaskState::Working && !task.settled() {
            return fails(
                "stopping",
                format!(
                    "The worker of task {} is still stopping. Send it again in a moment.",
                    task.task_id
                ),
            );
        }
        let ask = workers::Ask {
            worker_id: &task.agent_id,
            text: &message,
            conversation_id: Some(&task.child_conversation_id),
            task: TaskStart {
                tool_call_id: ctx.call.tool_call_id.clone(),
                again: Some(task.task_id.clone()),
                ..TaskStart::default()
            },
        };
        match workers::start(&manager_id, &ask, limits_of(ctx)) {
            Ok(sent) if sent.queued => ToolOutcome::text(format!(
                "The worker of task {} reads it at its next step.",
                task.task_id
            )),
            Ok(sent) => {
                if let Ok(Some(now)) = quietly(|| tasks::of_child(&facade, &sent.run_id)) {
                    ctx.events.emit("worker.started", started(&manager_id, &now, ""));
                }
                ToolOutcome::text(format!(
                    "Task {} is at work again. What it leaves comes to you when it ends.",
                    task.task_id
                ))
            }
            Err(why) => fails("worker", why),
        }
    }
}

/// `task_cancel`: stop a worker.
pub struct TaskCancel(ToolSpec);

impl Default for TaskCancel {
    fn default() -> Self {
        Self::of(Classification::Write)
    }
}

impl TaskCancel {
    fn of(class: Classification) -> Self {
        let mut spec = spec(
            "task_cancel",
            "Stop the worker of a task whose result you no longer need.",
            object(&[Property::required("task", "string", "The task's id")]),
            class,
        );
        spec.title = "Stop a worker".to_string();
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for TaskCancel {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    /// Stopping one twice is stopping it once.
    fn runs_again(&self, _args: &Json) -> bool {
        true
    }

    /// It changes nothing but the run's own work.
    fn plans(&self) -> bool {
        true
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let (run_id, conversation_id, facade) = match place(ctx) {
            Ok(place) => place,
            Err(outcome) => return outcome,
        };
        let task = match named(&facade, &conversation_id, &args) {
            Ok(task) => task,
            Err(outcome) => return outcome,
        };
        let _lifted = fence::lift();
        let (task, ended) = match quietly(|| tasks::cancel(&facade, &run_id, &task.task_id)) {
            Ok(Some(found)) => found,
            // an earlier run's, which ended with it
            Ok(None) => (task, false),
            Err(error) => return unread(&error),
        };
        // a server that stopped after the task was canceled left its worker at work: a call made again stops it
        if ended || task.still_stopping() {
            if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
                workers::stop(&factory, &task.child_run_id);
            }
        }
        if !ended {
            return ToolOutcome::text(format!(
                "Task {} had ended already: {}.",
                task.task_id,
                task.state.as_str()
            ));
        }
        ToolOutcome::text(format!("Task {} is canceled.", task.task_id))
    }
}

crate::submit_tool!(DelegateTask);
crate::submit_tool!(TaskStatus);
crate::submit_tool!(TaskWait);
crate::submit_tool!(TaskSend);
crate::submit_tool!(TaskCancel);
