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
//! The files Plan may write (docs/ai/Assist.md, Modes): a Markdown file in `plan/` or `plans/` of a project of the
//! instance's own work, a site component, one developed here, or the top of a repository developed here (the
//! framework's). `propose_edit` takes nothing else in Plan. Such a file is written with no card, recorded with the
//! decision channel `mode`, when it is new or as Plan wrote it earlier in the conversation; any other asks first, and so does
//! one whose name decides something wherever it is, such as an `AGENTS.md` ([`steers`]).
//!
//! The plans of Plan are for work at hand and mostly pass, so by default they have a folder of their own: `plans/assist/`
//! of the project the plan is about when it has a `plans/` folder, else `plan/assist/` ([`default_folder`]). A plan
//! presented as text goes there ([`PlanFolder`]), and so does a file named with no folder: it outlives its approval,
//! shows in git status, and the user may edit it.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContextFactory;
use moqui_llm::approval::auto;
use moqui_llm::approval::mode::{self, PlanAllows};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::plan::{PlanFile, PlanKeeper};
use serde_json::Value as Json;

use super::propose::Prepared;
use super::NamedFile;
use crate::roots::Root;
use crate::tier::Tier;
use crate::workspace::{save_text, sha256, Context};

/// The plan folders of a project, the one looked for first first, and the folder in it of the plans made here.
const FOLDERS: [&str; 2] = ["plans", "plan"];
const ASSIST: &str = "assist";

/// Whether `inside` (a path in a project) is a Markdown file in one of its plan folders.
fn is_plan(inside: &str) -> bool {
    FOLDERS.iter().any(|folder| {
        inside
            .strip_prefix(folder)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| {
                name.ends_with(".md") && !name.split('/').any(|part| part.is_empty() || part.starts_with('.'))
            })
    })
}

/// Whether the file at `relative` in `root` is a plan's: of a component that is the instance's own work, or of a root
/// developed here.
fn is_plan_of(root: &Root, relative: &str) -> bool {
    let inside = root
        .component_of(relative)
        .filter(|_| root.is_own_path(relative))
        .and_then(|component| relative.strip_prefix(&component.path));
    inside.is_some_and(|inside| is_plan(inside.trim_start_matches('/'))) || (root.developed && is_plan(relative))
}

/// Where the plans made in Plan go in the project at `project`; the folder may not be there yet.
fn default_folder(project: &Path) -> PathBuf {
    // a link is no folder of the project's
    let plans = project.join(FOLDERS[0]);
    let there = std::fs::symlink_metadata(&plans).is_ok_and(|meta| meta.is_dir());
    let folder = if there { plans } else { project.join(FOLDERS[1]) };
    folder.join(ASSIST)
}

/// Whether `root` is the framework's repository.
fn is_framework(context: &Context, root: &Root) -> bool {
    std::fs::canonicalize(context.factory.framework_dir()).is_ok_and(|dir| dir.starts_with(&root.path))
}

/// Whether `file` is a plan's: in a plan folder of the instance's own work, with no link in the way.
fn is_plan_file(context: &Context, file: &NamedFile<'_>) -> bool {
    // a link on the way, or the file itself one, leads somewhere else, a link to nothing too: the path must be where it
    // says
    let mut at = file.root.path.clone();
    let linked = file.relative.split('/').any(|part| {
        at.push(part);
        std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.is_symlink())
    });
    let straight = !linked
        && context
            .resolve(file.root, &file.relative)
            .is_ok_and(|resolved| resolved.real == file.relative);
    straight && is_plan_of(file.root, &file.relative)
}

/// Whether the file `shown` has a name that decides something wherever it is, such as the instructions that an agent reads
/// from a folder ([`auto::security_file`]): the user is asked for one.
fn steers(shown: &str) -> bool {
    auto::security_file(shown).is_some()
}

/// Whether `text` is what Plan wrote to the file `shown` in this conversation, one of `written`
/// ([`mode::files_written`]).
fn is_own(written: &[Json], shown: &str, text: &str) -> bool {
    let hash = sha256(text.as_bytes());
    written
        .iter()
        .any(|entry| entry["file"].as_str() == Some(shown) && entry["hash"].as_str() == Some(hash.as_str()))
}

/// What Plan lets `propose_edit` do with `prepared`: write the files with no card, or ask for them.
///
/// # Errors
///
/// `plan_mode` for a file that is not a plan's.
pub(super) fn allowed(
    ctx: &TurnContext<'_>,
    context: &Context,
    prepared: &[Prepared<'_>],
) -> Result<PlanAllows, ToolError> {
    for file in prepared {
        if !is_plan_file(context, &file.named) {
            return Err(mode::refusal(ctx).hint(format!(
                "Plan writes only a plan's own .md file, in plan/ or plans/ of a site component or a project developed \
                 here. {} is not one. Give the plan's text to present_plan, which keeps it in its file.",
                file.named.shown
            )));
        }
    }
    let written = mode::files_written(ctx);
    if let Some(file) = prepared.iter().find(|file| {
        let own = |now: &str| is_own(&written, &file.named.shown, now);
        file.deleted && !file.current.as_deref().is_some_and(own)
    }) {
        return Err(mode::refusal(ctx).hint(format!(
            "Plan deletes only a plan's file it wrote in this conversation and nobody changed since; {} is not one.",
            file.named.shown
        )));
    }
    let own = prepared.iter().all(|file| {
        !steers(&file.named.shown)
            && file
                .current
                .as_deref()
                .is_none_or(|now| is_own(&written, &file.named.shown, now))
    });
    Ok(if own {
        PlanAllows::OwnPlanFile
    } else {
        PlanAllows::PlanFile
    })
}

/// A project of the instance's own work that a plan may be about.
#[derive(Debug)]
struct Project {
    path: PathBuf,
    /// How often the plan names it.
    named: usize,
    /// The default site component, where an extension goes when nothing else is said.
    site: bool,
}

/// The projects of `root` that are the instance's own work, with how often `text` names each: a site component or one
/// developed here by its location, and the framework's repository, when it is developed here, by its components and its
/// crates, since they are one project. `loaded` are the loaded components and `site` the default site component.
fn projects_of(root: &Root, framework: bool, loaded: &[String], site: Option<&str>, text: &str) -> Vec<Project> {
    let mut projects = Vec::new();
    let mut whole = text.matches("crates/").count();
    for component in &root.components {
        if !(component.site || root.developed) || !loaded.contains(&component.name) {
            continue;
        }
        let named = text.matches(&format!("component://{}/", component.name)).count();
        if framework && !component.site {
            whole += named;
            continue;
        }
        projects.push(Project {
            path: root.path.join(&component.path),
            named,
            site: site == Some(component.name.as_str()),
        });
    }
    // a repository that is no component: the framework's, or one added in Settings
    if root.developed && (framework || root.components.is_empty()) {
        projects.push(Project {
            path: root.path.clone(),
            named: if framework { whole } else { 0 },
            site: false,
        });
    }
    projects
}

/// The default plan folders of the projects a plan of `text` may be about, the best first: the one it names most, then
/// the site component's.
fn folders(context: &Context, text: &str) -> Vec<PathBuf> {
    let loaded = super::loaded_names(context);
    let site = super::loaded_site(context);
    let mut projects: Vec<Project> = context
        .roots
        .iter()
        .filter(|root| !root.read_only && root.worktree_of.is_none() && root.hosted_branch.is_none())
        .flat_map(|root| projects_of(root, is_framework(context, root), &loaded, site.as_deref(), text))
        .collect();
    projects.sort_by_key(|project| (Reverse(project.named), !project.site));
    projects
        .into_iter()
        .map(|project| default_folder(&project.path))
        .collect()
}

/// The file of a change set in Plan that is named with no folder (`Orders.md`): the one Plan wrote by that name, else one
/// in the default folder of the project `text` is about. `None` for a name with a place.
pub(super) fn placed(ctx: &TurnContext<'_>, context: &Context, named: &str, text: &str) -> Option<String> {
    let name = named.trim();
    if name.contains(['/', '\\', ':']) || !name.ends_with(".md") {
        return None;
    }
    if let Some(known) = mode::file_named(&mode::files_written(ctx), name) {
        return Some(known);
    }
    let folder = folders(context, text).into_iter().next()?;
    Some(folder.join(name).display().to_string())
}

/// A plan's file name from its title, as the plans of this repository are named: `Order-Dates` of "Order dates".
fn name_of(title: &str) -> String {
    let words: Vec<String> = title
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word[..1].to_ascii_uppercase() + &word[1..])
        .collect();
    let mut name = String::new();
    for word in words {
        if !name.is_empty() && name.len() + word.len() >= NAME_CHARS {
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(&word.chars().take(NAME_CHARS).collect::<String>());
    }
    if name.is_empty() {
        "Plan".to_string()
    } else {
        name
    }
}

/// The longest file name, and the numbers tried after one that is taken.
const NAME_CHARS: usize = 60;
const NUMBERS: usize = 99;

/// Keeps a presented plan in the user's plan folder ([`PlanKeeper`]), by the confinement of a plan's file that
/// `propose_edit` writes. Nothing is committed: it shows as a change of the working tree.
struct PlanFolder;

impl PlanFolder {
    fn write(
        ctx: &TurnContext<'_>,
        context: &Context,
        file: &NamedFile<'_>,
        base: &str,
        text: &str,
    ) -> Result<PlanFile, String> {
        let resolved = context
            .resolve(file.root, &file.relative)
            .map_err(|error| error.to_string())?;
        let detail = serde_json::json!({"agentRunId": ctx.run.map(|run| run.run_id.clone()),
            "toolCallId": ctx.call.tool_call_id});
        let out =
            save_text(context, file.root, &resolved, text, base, Some(detail)).map_err(|error| error.to_string())?;
        if matches!(out.get("conflict"), Some(moqui_lib::object::Value::Bool(true))) {
            return Err("it changed while it was written".to_string());
        }
        let text = std::fs::read_to_string(&file.path).map_err(|error| error.to_string())?;
        Ok(PlanFile {
            file: file.shown.clone(),
            hash: Some(sha256(text.as_bytes())),
            text,
        })
    }
}

impl PlanKeeper for PlanFolder {
    fn keep(
        &self,
        ctx: &TurnContext<'_>,
        title: &str,
        text: &str,
        earlier: Option<&str>,
    ) -> Result<Option<PlanFile>, ToolError> {
        // a user who may not write files here has their plan in the conversation
        let Ok(context) = super::session_context(ctx, Tier::Extend) else {
            return Ok(None);
        };
        let written = mode::files_written(ctx);
        if let Some(earlier) = earlier {
            if let Ok(file) = super::file(&context, earlier) {
                if let Ok(now) = std::fs::read_to_string(&file.path) {
                    if !is_own(&written, &file.shown, &now) {
                        return Err(ToolError::new(
                            "plan_changed",
                            format!(
                                "Nothing was shown: the user changed {} since you presented it. Read it with present_plan \
                                 action read, then present it with file, after propose_edit for what you would change in it.",
                                file.shown
                            ),
                        ));
                    }
                    if is_plan_file(&context, &file) && !steers(&file.shown) {
                        match Self::write(ctx, &context, &file, &sha256(now.as_bytes()), text) {
                            Ok(kept) => return Ok(Some(kept)),
                            Err(why) => tracing::warn!("the plan {} could not be written again: {why}", file.shown),
                        }
                    }
                }
            }
        }
        let name = name_of(title);
        for folder in folders(&context, text) {
            let names =
                std::iter::once(format!("{name}.md")).chain((2..=NUMBERS).map(|number| format!("{name}-{number}.md")));
            for name in names {
                let path = folder.join(&name);
                let Ok(file) = super::file(&context, &path.display().to_string()) else {
                    break;
                };
                // a link with nothing at its end is there too
                if std::fs::symlink_metadata(&file.path).is_ok() || std::fs::symlink_metadata(&path).is_ok() {
                    continue;
                }
                if steers(&file.shown) {
                    continue;
                }
                if !is_plan_file(&context, &file) || context.may_write(file.root, &file.relative).is_err() {
                    break;
                }
                match Self::write(ctx, &context, &file, "", text) {
                    Ok(kept) => return Ok(Some(kept)),
                    Err(why) => {
                        tracing::warn!("the plan {} could not be written: {why}", file.shown);
                        break;
                    }
                }
            }
        }
        Ok(None)
    }

    fn closing(&self, factory: &ExecutionContextFactory, file: &str) -> Option<String> {
        if !is_in_assist(file) || !path_of(factory, file)?.is_file() {
            return None;
        }
        Some(format!(
            "When each step of the plan is done and its tests ran, delete its file {file} with propose_edit (delete: true), \
             in your last change set where you can, unless the user asked to keep it; ask first if they changed or \
             committed it. If the work stops, changes or is partly done, keep the file and say so."
        ))
    }
}

/// Whether `file` (`component://...` or a path) is in the folder of the plans made here, `plans/assist/` or
/// `plan/assist/`.
fn is_in_assist(file: &str) -> bool {
    FOLDERS.iter().any(|folder| {
        file.rsplit_once('/')
            .is_some_and(|(at, _)| at.ends_with(&format!("/{folder}/{ASSIST}")))
    })
}

/// The path of a file as the tools name it.
fn path_of(factory: &ExecutionContextFactory, file: &str) -> Option<PathBuf> {
    let Some(location) = file.strip_prefix("component://") else {
        return Some(PathBuf::from(file));
    };
    let (component, rest) = location.split_once('/')?;
    let components = factory.components();
    let info = components.iter().find(|info| info.name == component)?;
    Some(info.location.join(rest))
}

moqui_llm::submit_plan_keeper!(&PlanFolder);

/// What the model reads once Plan wrote its files.
pub(super) fn written_text(written: &[Json]) -> String {
    let names = |deleted: bool| -> String {
        let files = written.iter().filter(|entry| (entry["deleted"] == true) == deleted);
        files
            .filter_map(|entry| entry["file"].as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (names(false), names(true)) {
        (files, gone) if files.is_empty() => format!("Deleted: {gone}."),
        (files, gone) => {
            let gone = if gone.is_empty() {
                gone
            } else {
                format!(" Deleted: {gone}.")
            };
            format!("Written: {files}.{gone} Present the plan with present_plan and its file.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{default_folder, is_in_assist, is_plan, is_plan_of, name_of, projects_of, steers};
    use crate::roots::{Root, RootComponent, RootKind};

    fn root(developed: bool) -> Root {
        let component = |name: &str, path: &str, site: bool| RootComponent {
            name: name.to_string(),
            path: path.to_string(),
            site,
        };
        Root {
            id: "r".to_string(),
            label: "r".to_string(),
            path: std::path::PathBuf::from("/r"),
            kind: RootKind::Git,
            components: vec![
                component("framework", "runtime/components/base/framework", false),
                component("my-site", "runtime/components/addon/my-site", true),
            ],
            upstream: false,
            read_only: false,
            developed,
            developed_set: developed,
            publish_branch: None,
            publish_branch_required: false,
            hosted: None,
            worktree_of: None,
            conversation_id: None,
            worktree_user_id: None,
            discovered: false,
            instructions_trusted: None,
            hosted_branch: None,
        }
    }

    /// A plan's file is a Markdown file in its folder and nowhere else.
    #[test]
    fn only_a_markdown_file_of_the_folder_is_a_plans() {
        for plan in ["plan/Orders.md", "plans/Orders.md", "plans/assist/Orders.md"] {
            assert!(is_plan(plan), "{plan}");
        }
        for other in [
            "plan/Orders.xml",
            "plan/Orders.md.sh",
            "plan.md",
            "planning/Orders.md",
            "screen/plan/Orders.md",
            "plan//Orders.md",
            "plan/.git/x.md",
            "plan/../screen/x.md",
        ] {
            assert!(!is_plan(other), "{other}");
        }
    }

    /// Only a plan of the folder of the plans made here is tidied away.
    #[test]
    fn a_plan_elsewhere_is_kept() {
        assert!(is_in_assist("component://my-site/plan/assist/Orders.md"));
        assert!(is_in_assist("/home/a/mr-moqui/plans/assist/Orders.md"));
        for kept in [
            "component://my-site/plan/Orders.md",
            "/r/plans/Orders.md",
            "/r/docs/assist/Orders.md",
        ] {
            assert!(!is_in_assist(kept), "{kept}");
        }
    }

    /// A plan by a name that agents read as instructions is asked for; any other name is a plan's.
    #[test]
    fn a_name_that_steers_agents_is_asked_for() {
        for asked in ["base:plans/AGENTS.md", "component://my-site/plan/assist/Claude.md"] {
            assert!(steers(asked), "{asked}");
        }
        for plan in ["base:plans/Agents-Plan.md", "component://my-site/plan/assist/Orders.md"] {
            assert!(!steers(plan), "{plan}");
        }
    }

    #[test]
    fn a_plan_is_named_from_its_title() {
        assert_eq!(name_of("Add a Badge number (user's)"), "Add-A-Badge-Number-User-S");
        assert_eq!(name_of("../../etc/passwd"), "Etc-Passwd");
        assert_eq!(name_of("é ü"), "Plan");
        assert!(name_of(&"long words ".repeat(20)).len() <= 60);
        assert!(name_of(&"x".repeat(200)).len() <= 60);
    }

    /// A plan is written in a plan folder of a site component, and of a component or a repository only where it is
    /// developed here.
    #[test]
    fn a_plan_is_written_only_in_the_instances_own_work() {
        let site = "runtime/components/addon/my-site/plan/Orders.md";
        let upstream = "runtime/components/base/framework/plans/Orders.md";
        let repository = "plans/Orders.md";
        let installed = root(false);
        assert!(is_plan_of(&installed, site));
        assert!(!is_plan_of(&installed, upstream) && !is_plan_of(&installed, repository));
        let developed = root(true);
        assert!(is_plan_of(&developed, upstream) && is_plan_of(&developed, repository));
        assert!(!is_plan_of(&developed, "docs/plans/Orders.md"));
    }

    /// The plans made here have a folder of their own in the project's plans, `plan/` when it has no `plans/`.
    #[test]
    fn plans_go_in_the_assist_folder_of_the_projects_plans() {
        let dir = std::env::temp_dir().join(format!("moqui-plan-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(default_folder(&dir), dir.join("plan/assist"), "neither is there");
        assert!(!dir.join("plan").exists(), "nothing is made for a plan not written");
        std::fs::create_dir(dir.join("plan")).unwrap();
        assert_eq!(default_folder(&dir), dir.join("plan/assist"));
        std::fs::create_dir(dir.join("plans")).unwrap();
        assert_eq!(default_folder(&dir), dir.join("plans/assist"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The framework's own components and crates are one project, its repository; a site component is its own, and an
    /// upstream repository is none.
    #[test]
    fn a_plan_is_about_the_project_it_names() {
        let loaded = ["framework".to_string(), "my-site".to_string()];
        let text =
            "Change component://framework/entity/A.xml and crates/moqui-llm/src/b.rs, then component://my-site/x.xml";
        let named = |developed: bool| -> Vec<(String, usize, bool)> {
            projects_of(&root(developed), true, &loaded, Some("my-site"), text)
                .into_iter()
                .map(|project| (project.path.display().to_string(), project.named, project.site))
                .collect()
        };
        let site = ("/r/runtime/components/addon/my-site".to_string(), 1, true);
        assert_eq!(named(true), [site.clone(), ("/r".to_string(), 2, false)]);
        assert_eq!(named(false), [site]);
    }
}
