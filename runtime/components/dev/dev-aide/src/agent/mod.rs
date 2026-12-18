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
pub mod artifact;
mod builds;
pub mod check;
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
    ExecutionContext::with_current(|ec| Context::of(ec, least))
        .ok_or_else(|| ToolError::new("no_context", "The dev tools run inside a request of the server."))?
        .map_err(|err| {
            ToolError::new("not_allowed", err.to_string())
                .hint("The dev tools need a dev instance, the dev-aide component and a Dev AIDE permission.")
        })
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
fn context_in(conversation_id: &str, user_id: &str, least: Tier) -> Result<Context, ToolError> {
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
        for (main, worktree) in of(&context, &manager.conversation_id)? {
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

/// The conversation whose tree a run's tools work on, for what is kept of that tree: the worker's manager's.
pub(crate) fn tree_conversation(ctx: &TurnContext<'_>, context: &Context) -> String {
    let Some(run) = ctx.run else {
        return String::new();
    };
    moqui_llm::run::managed_by(&context.facade, &run.conversation_id)
        .ok()
        .flatten()
        .filter(|manager| manager.user_id == ctx.user.user_id)
        .map_or_else(|| run.conversation_id.clone(), |manager| manager.conversation_id)
}

/// Refuse a write in `root` by a session that only reads it: a worktree of its manager's.
pub(crate) fn owned(context: &Context, root: &Root) -> Result<(), ToolError> {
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
    let root = context
        .root(id)
        .map_err(|err| ToolError::new("no_root", err.to_string()))?;
    let root = redirected(context, root);
    session_allows(context, root)?;
    Ok(root.id.clone())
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
                let text = format!("No component {component} is loaded.");
                ToolError::new("no_component", with_found(context, named, text)).hint(site_hint(context))
            })?;
        let full = std::fs::canonicalize(&dir).unwrap_or(dir).join(rest);
        roots::locate(&context.roots, &full).ok_or_else(|| in_no_root(context, named))?
    } else if Path::new(named).is_absolute() {
        roots::locate(&context.roots, Path::new(named)).ok_or_else(|| in_no_root(context, named))?
    } else if let Some((id, rest)) = named.split_once(':') {
        let root = context.root(id).map_err(|_| {
            let ids: Vec<&str> = named_roots(context).map(|root| root.id.as_str()).collect();
            ToolError::new("no_root", with_found(context, named, no_root_text(id, &ids)))
        })?;
        (root, rest.trim_start_matches('/').to_string())
    } else {
        let text = format!("{named}: name the file as component://<component>/<path>, root:path, or an absolute path.");
        return Err(ToolError::new("bad_path", with_found(context, named, text)));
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

/// The refusal of a file `named` that could not be read: where it is, when it is not there and another root has it.
pub(crate) fn not_read(context: &Context, named: &NamedFile<'_>, error: &std::io::Error) -> ToolError {
    let text = format!("{}: {error}", named.shown);
    let text = if named.path.exists() {
        text
    } else {
        with_found(context, &named.shown, text)
    };
    ToolError::new("not_read", text)
}

/// The refusal of `named`, which is in no root.
fn in_no_root(context: &Context, named: &str) -> ToolError {
    let text = format!("{named} is in no root of the Workspace.");
    ToolError::new("no_root", with_found(context, named, text))
}

/// The roots a session may name, as `source` lists them: not a hosted one, which has no files, or one its worktrees keep
/// it from.
pub(crate) fn named_roots(context: &Context) -> impl Iterator<Item = &Root> {
    context
        .roots
        .iter()
        .filter(|root| root.hosted_branch.is_none() && session_allows(context, root).is_ok())
}

/// `text`, and where in the roots the file or folder is that `named` meant, when it is in one: a model that names a file of
/// a repository by its path alone, or in the wrong root, reads it there next.
pub(crate) fn with_found(context: &Context, named: &str, text: String) -> String {
    let roots: Vec<&Root> = named_roots(context).collect();
    let exists = |at: usize, relative: &str| {
        let root = redirected(context, roots[at]);
        context
            .resolve(root, relative)
            .is_ok_and(|resolved| resolved.path.exists())
    };
    let ids: Vec<&str> = roots.iter().map(|root| root.id.as_str()).collect();
    found_text(&ids, named, text, exists)
}

/// `text`, and where in the roots `ids` (`exists` asked of each) the file or folder is that `named` meant.
fn found_text(ids: &[&str], named: &str, text: String, exists: impl Fn(usize, &str) -> bool) -> String {
    match found_in(ids, named, exists) {
        Some((relative, found)) => format!("{text} {relative} is at {found}: name it so."),
        None => text,
    }
}

/// The refusal of a root that is not there, with the roots that are.
fn no_root_text(id: &str, ids: &[&str]) -> String {
    format!("No root is named {id}: the roots are {}.", ids.join(", "))
}

/// The first root, of those `ids` names, where `exists` finds what `named` meant: its path without a scheme or a root,
/// else that path with its first folders left off, one at a time, down to the last two parts. The path and `root:path`.
fn found_in(ids: &[&str], named: &str, exists: impl Fn(usize, &str) -> bool) -> Option<(String, String)> {
    let path = named.strip_prefix("component://").unwrap_or(named);
    // a root's id, not the letter of a drive
    let path = match path.split_once(':') {
        Some((id, rest)) if id.len() > 1 && !id.contains(['/', '\\']) => rest,
        _ => path,
    };
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .collect();
    let last = if parts.len() > 1 { parts.len() - 1 } else { parts.len() };
    (0..last).find_map(|from| {
        let relative = parts[from..].join("/");
        let at = (0..ids.len()).find(|at| exists(*at, &relative))?;
        Some((relative.clone(), format!("{}:{relative}", ids[at])))
    })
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
        for name in ["dev", "dev-explore", "dev-review"] {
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

    /// A file named by a component that is not loaded, by a root that is not there, in the wrong root, by its path alone or
    /// by a full path is found where it is, and its answer names it as `root:path`; one that no root has is not.
    #[test]
    fn an_answer_names_where_the_file_is_that_was_meant() {
        let ids = ["mr-moqui-base", "mr-mantle"];
        let step = "crates/moqui-llm/src/run/step.rs";
        // the files of each root, by index
        let exists = |at: usize, relative: &str| match at {
            0 => [step, "crates", "crates/moqui-llm"].contains(&relative),
            _ => relative == "service/mantle/Order.xml",
        };
        let at_base = format!("{step} is at mr-moqui-base:{step}: name it so.");
        for named in [
            format!("component://{step}"),
            format!("component://dev-aide/{step}"),
            format!("root:{step}"),
            format!("mr-mantle:{step}"),
            step.to_string(),
            format!("../{step}"),
            format!("/home/someone/elsewhere/{step}"),
        ] {
            let text = super::found_text(&ids, &named, "Not here.".to_string(), exists);
            assert_eq!(text, format!("Not here. {at_base}"), "{named}");
        }
        assert_eq!(
            super::found_text(&ids, "root:crates", "No.".to_string(), exists),
            "No. crates is at mr-moqui-base:crates: name it so.",
            "a folder at the top of a root"
        );
        assert_eq!(
            super::found_text(
                &ids,
                "component://mr-mantle/service/mantle/Order.xml",
                "No.".to_string(),
                exists
            ),
            "No. service/mantle/Order.xml is at mr-mantle:service/mantle/Order.xml: name it so."
        );
        for nowhere in ["component://crates/moqui-llm/src/run/gone.rs", "root:", "", "step.rs"] {
            assert_eq!(
                super::found_text(&ids, nowhere, "No.".to_string(), exists),
                "No.",
                "{nowhere}"
            );
        }
        assert_eq!(
            super::no_root_text("root", &ids),
            "No root is named root: the roots are mr-moqui-base, mr-mantle."
        );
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
