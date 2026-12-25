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

//! The dev tools of the agents (plans/archive/design-dev-aide.md 13.2): `artifact`, `source` and `check` read the index, the
//! files and the checks; `propose_edit` proposes a change set the user accepts; `try_service` runs a service in sim;
//! `vcs` reads and writes git. Each needs the `dev.aide` capability, which a run has only on a dev instance with the
//! dev-aide loaded for a user with one of its permissions, and checks the instance, the component and the user's tier
//! again when called. The read tools are listed over MCP too (13.6). `terminal` reads and drives the user's command
//! lines and shells after an approval per session per run (plans/archive/Terminal-Fancy2.md §4.3).

mod act_place;
pub(crate) mod agents_file;
pub mod artifact;
mod builds;
mod card_parts;
pub mod check;
pub mod clean_build;
pub mod container;
mod container_files;
pub mod hosting;
mod land;
mod landing;
mod place;
mod plan_files;
pub mod preview;
pub mod propose;
pub mod source;
pub mod specs;
mod specs_output;
pub mod terminal;
pub mod try_service;
mod unjudged;
pub mod vcs;
mod worked;
pub(crate) mod workers;

use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContext;
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::ToolOutcome;
use serde_json::Value as Json;

use crate::roots::{self, Root};
use crate::tier::Tier;
use crate::workspace::Context;

/// The dev-aide's context for a tool call that needs `least`, or the error the model reads.
pub(crate) fn context(least: Tier) -> Result<Context, ToolError> {
    let context = ExecutionContext::with_current(|ec| Context::of(ec, least))
        .ok_or_else(|| ToolError::new("no_context", "The dev tools run inside a request of the server."))?
        .map_err(|err| {
            ToolError::new("not_allowed", err.to_string())
                .hint("The dev tools need a dev instance, the dev-aide component and a Dev AIDE permission.")
        })?;
    // what an agent writes is its tier's and its approvals' to allow: no person is there to sign in again
    Ok(Context { asks: false, ..context })
}

/// [`context`] for a tool call of an agent's session: the conversation's worktrees (21.8, `crate::worktree`) stand in
/// for their main trees, so the session's file and git tools are rooted in them. A worker's session has those of its
/// manager's conversation too, where it has none of its own: the manager gives its task about what is there. They are the
/// same user's, and the worker writes nothing in them ([`owned`]).
pub(crate) fn session_context(ctx: &TurnContext<'_>, least: Tier) -> Result<Context, ToolError> {
    match ctx.run {
        Some(run) => context_in(&run.conversation_id, &ctx.user.user_id, least),
        None => context(least),
    }
}

/// [`session_context`] of the conversation `conversation_id` for `user_id`, the current user.
pub(crate) fn context_in(conversation_id: &str, user_id: &str, least: Tier) -> Result<Context, ToolError> {
    let mut context = context(least)?;
    let fault = |err: moqui_lib::error::Error| ToolError::new("no_worktree", err.to_string());
    let of = |context: &Context, conversation_id: &str| {
        crate::worktree::session_redirects(context, conversation_id, user_id).map_err(fault)
    };
    context.redirect = of(&context, conversation_id)?;
    let manager = moqui_llm::run::managed_by(&context.facade, conversation_id).map_err(fault)?;
    if let Some(manager) = manager.filter(|manager| manager.user_id == user_id) {
        if let Some(gone) = tree_gone(&context, &manager.conversation_id, conversation_id)? {
            return Err(gone
                .hint("Answer with what you found before, and say that its tree is gone; the rest needs a new task."));
        }
        context.worker = true;
        context.manager = of(&context, &manager.conversation_id)?;
        for (main, worktree) in context.manager.clone() {
            if !context.redirect.iter().any(|(own, _)| *own == main) {
                context.borrowed.push(worktree.clone());
                context.redirect.push((main, worktree));
            }
        }
    }
    Ok(context)
}

/// The refusal of the conversation `worker`, which the conversation `manager` gave a task, when the worktree that the task is
/// about was removed since: where the manager works now is another tree.
pub(crate) fn tree_gone(context: &Context, manager: &str, worker: &str) -> Result<Option<ToolError>, ToolError> {
    let gone = crate::worktree::gone_since(context, manager, worker)
        .map_err(|err| ToolError::new("no_worktree", err.to_string()))?;
    Ok(gone.map(|location| {
        ToolError::new(
            "tree_gone",
            format!(
                "The worktree {location} that this task began with is gone: it was removed since, and nothing is read in \
                 another tree in its place."
            ),
        )
    }))
}

/// The conversation whose tree a run's tools work on, for what is kept of that tree: the worker's manager's, or its own for a
/// worker with a worktree of its own.
pub(crate) fn tree_conversation(ctx: &TurnContext<'_>, context: &Context) -> String {
    let Some(run) = ctx.run else {
        return String::new();
    };
    if context.worker
        && context
            .redirect
            .iter()
            .any(|(_, tree)| !context.borrowed.contains(tree))
    {
        return run.conversation_id.clone();
    }
    moqui_llm::run::managed_by(&context.facade, &run.conversation_id)
        .ok()
        .flatten()
        .filter(|manager| manager.user_id == ctx.user.user_id)
        .map_or_else(|| run.conversation_id.clone(), |manager| manager.conversation_id)
}

/// Refuse a write in `root` by a session that only reads it: a worktree of its manager's, or for a worker any tree but its own
/// worktrees.
pub(crate) fn owned(context: &Context, root: &Root) -> Result<(), ToolError> {
    let own = context.redirect.iter().any(|(_, tree)| *tree == root.id);
    if context.worker && !own {
        return Err(ToolError::new(
            "not_yours",
            format!(
                "{} is not a worktree of yours: you change files only in the worktree made for your task. Say in your answer \
                 what else should change.",
                root.label
            ),
        ));
    }
    if !context.borrowed.contains(&root.id) {
        return Ok(());
    }
    Err(ToolError::new(
        "not_yours",
        format!(
            "{} is the worktree of the agent that gave you this task: you read it, and change nothing there. Say in your \
             answer what should change.",
            root.label
        ),
    ))
}

/// The file a tool of `conversation_id`'s session reaches by `named` (as `source`, `check` and `propose_edit` name
/// one): in the session's worktree of its root when it has one. Public for the tests of `moqui-host`; called as the user.
///
/// # Errors
///
/// Why the name leads nowhere.
pub fn session_file(conversation_id: &str, named: &str) -> Result<PathBuf, String> {
    let mut context = context(Tier::View).map_err(|error| error.instruction)?;
    let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    context.redirect =
        crate::worktree::session_redirects(&context, conversation_id, &user).map_err(|err| err.to_string())?;
    file(&context, named)
        .map(|found| found.path)
        .map_err(|error| error.instruction)
}

/// The root a session's tool works in for the root `id` names: its worktree when the session has one.
pub(crate) fn session_root(context: &Context, id: &str) -> Result<String, ToolError> {
    let id = id.trim();
    if id.is_empty() {
        return Err(ToolError::new("no_root", "Name the root."));
    }
    // a loaded component's name stands for the root that holds it, where no root has that id
    let root = match context.root(id) {
        Ok(root) => root,
        Err(err) => component_root(context, id).ok_or_else(|| ToolError::new("no_root", err.to_string()))?,
    };
    let root = redirected(context, root);
    session_allows(context, root)?;
    Ok(root.id.clone())
}

/// The root that holds the loaded component `name`.
fn component_root<'a>(context: &'a Context, name: &str) -> Option<&'a Root> {
    let components = context.factory.components();
    let dir = &components.iter().find(|info| info.name == name)?.location;
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
    roots::locate(&context.roots, &dir).map(|(root, _)| root)
}

/// Refuse a root a session with worktrees may not reach (`crate::worktree::session_refusal`).
fn session_allows(context: &Context, root: &Root) -> Result<(), ToolError> {
    match crate::worktree::session_refusal(&context.roots, &context.redirect, root) {
        Some(why) => Err(ToolError::new("not_this_session", why)),
        None => Ok(()),
    }
}

/// `root`, or the session's worktree of it.
pub(crate) fn redirected<'a>(context: &'a Context, root: &'a Root) -> &'a Root {
    context
        .redirect
        .iter()
        .find(|(main, _)| *main == root.id)
        .and_then(|(_, worktree)| context.root(worktree).ok())
        .unwrap_or(root)
}

/// A file a tool names: by a component location (`component://my-site/entity/SiteEntities.xml`), an absolute path,
/// or a root's id and a path in it (`my-site:entity/SiteEntities.xml`).
pub(crate) struct NamedFile<'a> {
    pub root: &'a Root,
    pub relative: String,
    pub path: PathBuf,
    /// `component://...` when the file is in a loaded component, else the path.
    pub shown: String,
}

pub(crate) fn file<'a>(context: &'a Context, named: &str) -> Result<NamedFile<'a>, ToolError> {
    let named = named.trim();
    if named.is_empty() {
        return Err(ToolError::new(
            "no_path",
            "Name the file: component://<component>/<path>, or root:path.",
        ));
    }
    let (root, relative) = if let Some(location) = named.strip_prefix("component://") {
        let (component, rest) = location.split_once('/').unwrap_or((location, ""));
        let dir = context
            .factory
            .components()
            .iter()
            .find(|info| info.name == component)
            .map(|info| info.location.clone())
            .ok_or_else(|| {
                // the whole location, else the path after the component, as a root of that name has it
                let text = format!("No component {component} is loaded.");
                let found = meant(context, location, None, text.clone());
                let found = if found == text {
                    meant(context, rest, None, text)
                } else {
                    found
                };
                ToolError::new("no_component", found).hint(site_hint(context))
            })?;
        let full = std::fs::canonicalize(&dir).unwrap_or(dir).join(rest);
        roots::locate(&context.roots, &full)
            .ok_or_else(|| ToolError::new("no_root", format!("{named} is in no root of the Workspace.")))?
    } else if Path::new(named).is_absolute() {
        roots::locate(&context.roots, Path::new(named))
            .ok_or_else(|| ToolError::new("no_root", format!("{named} is in no root of the Workspace.")))?
    } else if let Some((id, rest)) = named.split_once(':') {
        let root = context.root(id).map_err(|_| {
            let ids: Vec<&str> = named_roots(context).map(|root| root.id.as_str()).collect();
            ToolError::new("no_root", meant(context, rest, None, no_root_text(id, &ids)))
        })?;
        (root, rest.trim_start_matches('/').to_string())
    } else {
        let text = format!("{named}: name the file as component://<component>/<path>, root:path, or an absolute path.");
        return Err(ToolError::new("bad_path", meant(context, named, None, text)));
    };
    // in a session with a worktree of this root, the worktree's file at the same place
    let root = redirected(context, root);
    session_allows(context, root)?;
    let resolved = context
        .resolve(root, &relative)
        .map_err(|err| ToolError::new("bad_path", err.to_string()))?;
    let shown = location_of(context, &resolved.path).unwrap_or_else(|| resolved.path.display().to_string());
    Ok(NamedFile {
        root,
        relative: resolved.relative,
        path: resolved.path,
        shown,
    })
}

/// The refusal of a file `named` that could not be read: where a file at the same path is, when it is not there and another
/// root has one.
pub(crate) fn not_read(context: &Context, named: &NamedFile<'_>, error: &std::io::Error) -> ToolError {
    let text = format!("{}: {error}", named.shown);
    let text = if named.path.exists() {
        text
    } else {
        meant(context, &named.relative, Some(named.root), text)
    };
    ToolError::new("not_read", text)
}

/// The roots a session may name, as `source` lists them: not a hosted one, which has no files, one its worktrees keep it
/// from, or the worktree of another session or user.
pub(crate) fn named_roots(context: &Context) -> impl Iterator<Item = &Root> {
    let own = |root: &Root| context.redirect.iter().any(|(_, worktree)| *worktree == root.id);
    context.roots.iter().filter(move |root| {
        root.hosted_branch.is_none()
            && session_allows(context, root).is_ok()
            && (root.worktree_of.is_none() || own(root))
    })
}

/// `text`, and the roots that have a file or folder at `path` (after the root or component that was named): one that
/// leads nowhere is answered with where to find it. With `named`, the root named, which has none there, a file at the same
/// path in another is only said to be there, as it may be another file. A path the tools may not open is in none.
pub(crate) fn meant(context: &Context, path: &str, named: Option<&Root>, text: String) -> String {
    let relative = clean(path);
    if relative.is_empty() {
        return text;
    }
    let named = named.map(|root| redirected(context, root).id.as_str());
    let mut found: Vec<&str> = Vec::new();
    for root in named_roots(context).map(|root| redirected(context, root)) {
        let there = || {
            context
                .resolve(root, &relative)
                .is_ok_and(|resolved| resolved.path.exists())
        };
        if named != Some(root.id.as_str()) && !found.contains(&root.id.as_str()) && there() {
            found.push(&root.id);
        }
    }
    match (found.as_slice(), named.is_some()) {
        ([], _) => text,
        (found, true) => format!("{text} A file at {relative} is in {}.", found.join(", ")),
        ([one], false) => format!("{text} {relative} is at {one}:{relative}: name it so."),
        (found, false) => {
            let all: Vec<String> = found.iter().map(|id| format!("{id}:{relative}")).collect();
            format!(
                "{text} There is a {relative} in more than one root: {}.",
                all.join(", ")
            )
        }
    }
}

/// A path as a root has it: `/` between its parts, none empty, and none that is `.` or `..` at its start.
fn clean(path: &str) -> String {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    let start = parts
        .iter()
        .position(|part| *part != "." && *part != "..")
        .unwrap_or(parts.len());
    parts[start..].join("/")
}

/// The refusal of a root that is not there, with the roots that are.
fn no_root_text(id: &str, ids: &[&str]) -> String {
    format!("No root is named {id}: the roots are {}.", ids.join(", "))
}

/// `component://<component>/<path>` of a file in a loaded component.
pub(crate) fn location_of(context: &Context, path: &Path) -> Option<String> {
    context.factory.components().iter().find_map(|component| {
        let dir = std::fs::canonicalize(&component.location).unwrap_or_else(|_| component.location.clone());
        path.strip_prefix(&dir).ok().map(|relative| {
            format!(
                "component://{}/{}",
                component.name,
                relative.to_string_lossy().replace('\\', "/")
            )
        })
    })
}

/// The site component an extension goes in by default: the first of Settings that is loaded.
pub(crate) fn loaded_site(context: &Context) -> Option<String> {
    split_sites(&context.settings.site_components, &loaded_names(context))
        .0
        .into_iter()
        .next()
}

/// The names of the loaded components.
pub(crate) fn loaded_names(context: &Context) -> Vec<String> {
    context
        .factory
        .components()
        .iter()
        .map(|info| info.name.clone())
        .collect()
}

/// Where an extension goes, for an answer about artifacts: of the site components of Settings (`sites`), those that
/// are `loaded` (`siteComponents`, the first the default), so the model names the site component without asking the
/// user; when none is, or one Settings names is not loaded, `siteNote` says so and what the user does.
pub(crate) fn sites_into(sites: &[String], loaded: &[String], out: &mut serde_json::Map<String, Json>) {
    let (usable, missing) = split_sites(sites, loaded);
    out.insert("siteComponents".to_string(), serde_json::json!(usable));
    if let Some(note) = site_note(&usable, &missing) {
        out.insert("siteNote".to_string(), Json::String(note));
    }
}

/// The site components that are loaded, and those Settings names that are not.
fn split_sites(sites: &[String], loaded: &[String]) -> (Vec<String>, Vec<String>) {
    sites.iter().cloned().partition(|site| loaded.contains(site))
}

/// What the model tells the user when there is no loaded site component, or one Settings names is not loaded (an
/// extension written there would not load, and naming it again only fails again).
fn site_note(usable: &[String], missing: &[String]) -> Option<String> {
    match (usable.is_empty(), missing.is_empty()) {
        (true, true) => Some(NO_SITE.to_string()),
        (_, false) => Some(format!(
            "Settings names {} as a site component, which is not loaded: the user creates it in Repositories or loads it.",
            missing.join(", ")
        )),
        (false, true) => None,
    }
}

/// What the model tells the user when the instance has no site component.
const NO_SITE: &str = "No site component is set: the user names one in Settings or creates one in Repositories.";

/// The site components, as a hint of an answer that named a component that is not there: only loaded ones.
fn site_hint(context: &Context) -> String {
    site_hint_of(&context.settings.site_components, &loaded_names(context))
}

/// [`site_hint`] of the site components `sites` with the components `loaded`.
fn site_hint_of(sites: &[String], loaded: &[String]) -> String {
    let (usable, missing) = split_sites(sites, loaded);
    if usable.is_empty() && !missing.is_empty() {
        return site_note(&usable, &missing).unwrap_or_default();
    }
    if usable.is_empty() {
        return format!("The loaded components are {}.", loaded.join(", "));
    }
    format!("The site component is {}: an extension goes there.", usable.join(", "))
}

/// A tool's answer as compact JSON for the model.
pub(crate) fn json(value: &Json) -> ToolOutcome {
    ToolOutcome::text(serde_json::to_string(value).unwrap_or_default())
}

pub(crate) fn arg<'a>(args: &'a Json, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// A list argument given as a list or a comma separated text.
pub(crate) fn list_arg(args: &Json, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Json::Array(items)) => items.iter().filter_map(Json::as_str).map(str::to_string).collect(),
        Some(Json::String(text)) => text
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[path = "title_tests.rs"]
mod title_tests;

#[cfg(test)]
mod tests {
    /// The instructions of the dev agent and its workers fit the prompt's agent section whole: one over its cap is cut at a
    /// line, and the dev agent lost its last rules so (an eval run logged the cut on every task).
    #[test]
    fn the_dev_agents_instructions_fit_their_cap() {
        for name in ["dev", "dev-explore", "dev-review", "dev-implement"] {
            let file = format!("{}/prompt/{name}.md", env!("CARGO_MANIFEST_DIR"));
            let text = std::fs::read_to_string(file).unwrap();
            let length = format!("## Instructions for this agent\n{}", text.trim())
                .chars()
                .count();
            let cap = moqui_llm::prompt::caps::AGENT_INSTRUCTIONS;
            assert!(length <= cap, "{name}: {length} characters, over {cap}");
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_string()).collect()
    }

    /// An artifact answer names the loaded site components, and says so when there is none or one is not loaded.
    #[test]
    fn an_answer_names_the_loaded_site_components() {
        let loaded = names(&["framework", "tools", "example"]);
        let mut out = serde_json::Map::new();
        super::sites_into(&names(&["example"]), &loaded, &mut out);
        assert_eq!(out["siteComponents"], serde_json::json!(["example"]));
        assert!(!out.contains_key("siteNote"));

        let mut out = serde_json::Map::new();
        super::sites_into(&[], &loaded, &mut out);
        assert_eq!(out["siteComponents"], serde_json::json!([]));
        assert!(out["siteNote"].as_str().unwrap().contains("Settings"), "{out:?}");

        let mut out = serde_json::Map::new();
        super::sites_into(&names(&["my-site", "example"]), &loaded, &mut out);
        assert_eq!(out["siteComponents"], serde_json::json!(["example"]));
        assert!(out["siteNote"].as_str().unwrap().contains("my-site"), "{out:?}");
    }

    /// Three roots in a directory of their own: `base` has `crates/…/step.rs`, `docs/README.md` and what no tool opens
    /// (`.git`, `target`, the runtime's `log`), `mantle` a `docs/README.md` too, and `home` neither.
    fn three_roots(name: &str) -> (std::path::PathBuf, Vec<super::Root>) {
        let dir = std::env::temp_dir().join(format!("meant-{name}-{}", std::process::id()));
        for (root, file) in [
            ("base", "crates/moqui-llm/src/run/step.rs"),
            ("base", "docs/README.md"),
            ("base", ".git/config"),
            ("base", "target/x"),
            ("base", "runtime/log/x"),
            ("base", "runtime/conf/MoquiDevConf.xml"),
            ("mantle", "docs/README.md"),
            ("home", "service/Home.xml"),
        ] {
            let path = dir.join(root).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let roots = ["base", "home", "mantle"]
            .iter()
            .map(|id| crate::workspace::Context::root_at(id, &dir.join(id)))
            .collect();
        (dir, roots)
    }

    /// A file named by a component that is not loaded, a root that is not there or a path alone is answered with where
    /// the file is, by its whole path, and with all the roots that have it; in a root that has no such file, a file at
    /// the same path elsewhere is only said to be there. What no tool opens is found nowhere.
    #[test]
    fn an_answer_names_where_the_file_is_that_was_meant() {
        let (dir, roots) = three_roots("found");
        let (_ec, context) = crate::workspace::Context::of_roots(roots);
        let step = "crates/moqui-llm/src/run/step.rs";
        let refused = |named: &str| super::file(&context, named).err().unwrap().instruction;
        assert_eq!(
            refused(&format!("component://{step}")),
            format!("No component crates is loaded. {step} is at base:{step}: name it so.")
        );
        assert_eq!(
            refused(&format!("root:{step}")),
            format!("No root is named root: the roots are base, home, mantle. {step} is at base:{step}: name it so.")
        );
        assert!(refused(&format!("../{step}")).ends_with(&format!("{step} is at base:{step}: name it so.")));
        assert_eq!(
            refused("component://home/service/Home.xml"),
            "No component home is loaded. service/Home.xml is at home:service/Home.xml: name it so.",
            "the path after a component that is the name of a root"
        );
        assert!(
            refused("docs/README.md").ends_with(
                "There is a docs/README.md in more than one root: base:docs/README.md, mantle:docs/README.md."
            ),
            "{}",
            refused("docs/README.md")
        );
        // a root that is there and has no such file: another's is said to be there, not to be the one meant
        let named = super::file(&context, "home:docs/README.md").unwrap();
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let text = super::not_read(&context, &named, &gone).instruction;
        assert!(text.ends_with("A file at docs/README.md is in base, mantle."), "{text}");
        let named = super::file(&context, "home:service/Home.xml").unwrap();
        assert!(
            !super::not_read(&context, &named, &gone).instruction.contains("is in"),
            "it is there"
        );
        for hidden in [
            ".git/config",
            "runtime/log/x",
            "target/x",
            "runtime/conf/MoquiDevConf.xml",
            "run/step.rs",
        ] {
            let text = super::meant(&context, hidden, None, "No.".to_string());
            assert_eq!(text, "No.", "{hidden}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The roots a session names, and those a hint searches, have no worktree but its own: not another session's or
    /// user's, with a worktree of its own or with none.
    #[test]
    fn the_roots_named_have_no_other_sessions_worktree() {
        let (dir, mut roots) = three_roots("worktrees");
        for (id, of) in [("base-1", "base"), ("base-2", "base")] {
            std::fs::create_dir_all(dir.join(id).join("crates/moqui-llm/src/run")).unwrap();
            std::fs::write(dir.join(id).join("crates/moqui-llm/src/run/gone.rs"), "x").unwrap();
            let mut worktree = crate::workspace::Context::root_at(id, &dir.join(id));
            worktree.worktree_of = Some(of.to_string());
            roots.push(worktree);
        }
        let (_ec, mut context) = crate::workspace::Context::of_roots(roots);
        let ids = |context: &crate::workspace::Context| -> Vec<String> {
            super::named_roots(context).map(|root| root.id.clone()).collect()
        };
        let gone = "crates/moqui-llm/src/run/gone.rs";
        assert_eq!(ids(&context), ["base", "home", "mantle"]);
        assert_eq!(super::meant(&context, gone, None, "No.".to_string()), "No.");
        context.redirect = vec![("base".to_string(), "base-1".to_string())];
        // its worktree stands for the main tree, which it no longer reaches
        assert_eq!(ids(&context), ["home", "mantle", "base-1"]);
        let text = super::meant(&context, gone, None, "No.".to_string());
        assert!(text.contains("base-1:") && !text.contains("base-2"), "{text}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A component that is not there answers with the loaded site component, never one Settings names that is not
    /// loaded (the model would name it again and fail again); with no site component, with the loaded components.
    #[test]
    fn the_hint_names_only_a_loaded_site_component() {
        let loaded = names(&["framework", "example"]);
        assert_eq!(
            super::site_hint_of(&names(&["example"]), &loaded),
            "The site component is example: an extension goes there."
        );
        let hint = super::site_hint_of(&names(&["my-site"]), &loaded);
        assert!(hint.contains("my-site") && hint.contains("not loaded"), "{hint}");
        assert_eq!(
            super::site_hint_of(&[], &loaded),
            "The loaded components are framework, example."
        );
    }
}
