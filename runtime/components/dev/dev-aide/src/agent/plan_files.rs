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
//! The files Plan may write (docs/ai/Assist.md, Modes): a Markdown file of a plan folder, `plans/` of the framework's
//! repository when Settings marks it as developed here, or `plan/` of a developed or a site component. `propose_edit`
//! takes nothing else in Plan. Such a file is written with no card, recorded with the decision channel `mode`, when it
//! is new or as Plan wrote it earlier in the conversation; any other asks first.
//!
//! A plan presented as text goes in such a file too, where the user has a folder for it ([`PlanFolder`]): it outlives
//! its approval, shows in git status, and the user may edit it.

use std::cmp::Reverse;
use std::path::PathBuf;

use moqui_llm::approval::mode::{self, PlanAllows};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::plan::{PlanFile, PlanKeeper};
use serde_json::Value as Json;

use super::propose::Prepared;
use super::NamedFile;
use crate::roots::{self, Root};
use crate::tier::Tier;
use crate::workspace::{save_text, sha256, Context};

/// The plan folder of the framework's repository, and that of a component.
const FRAMEWORK_FOLDER: &str = "plans";
const COMPONENT_FOLDER: &str = "plan";

/// Whether `inside` (a path in the folder's parent) is a Markdown file in `folder`.
fn is_plan(inside: &str, folder: &str) -> bool {
    inside
        .strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|name| {
            name.ends_with(".md") && !name.split('/').any(|part| part.is_empty() || part.starts_with('.'))
        })
}

/// Whether the file at `relative` in `root`, the instance's own work, is a plan's: `framework` says the root is the
/// framework's repository, developed here.
fn is_plan_of(root: &Root, relative: &str, framework: bool) -> bool {
    if let Some(component) = root.component_of(relative).filter(|_| root.is_own_path(relative)) {
        let inside = relative.strip_prefix(&component.path).unwrap_or(relative);
        if is_plan(inside.trim_start_matches('/'), COMPONENT_FOLDER) {
            return true;
        }
    }
    framework && is_plan(relative, FRAMEWORK_FOLDER)
}

/// Whether `root` is the framework's repository, developed here (a session's worktree of it too).
fn is_framework(context: &Context, root: &Root) -> bool {
    let main = root
        .worktree_of
        .as_deref()
        .and_then(|id| roots::find(&context.roots, id))
        .unwrap_or(root);
    main.developed
        && std::fs::canonicalize(context.factory.framework_dir()).is_ok_and(|dir| dir.starts_with(&main.path))
}

/// Whether `file` is a plan's: in a plan folder of the instance's own work, with no link in the way.
fn is_plan_file(context: &Context, file: &NamedFile<'_>) -> bool {
    // a link in the way, or the file itself one, leads somewhere else: the path must be where it says
    let straight = context
        .resolve(file.root, &file.relative)
        .is_ok_and(|resolved| resolved.real == file.relative)
        && !std::fs::symlink_metadata(file.root.path.join(&file.relative)).is_ok_and(|meta| meta.is_symlink());
    straight && is_plan_of(file.root, &file.relative, is_framework(context, file.root))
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
                "Plan writes only a plan's own .md file: in {COMPONENT_FOLDER}/ of a site component or one developed \
                 here{}. {} is not one. Give the plan's text to present_plan, which keeps it in its file.",
                if is_framework(context, file.named.root) {
                    format!(", or in {FRAMEWORK_FOLDER}/ of the framework")
                } else {
                    String::new()
                },
                file.named.shown
            )));
        }
    }
    let written = mode::files_written(ctx);
    let own = prepared.iter().all(|file| {
        file.current
            .as_deref()
            .is_none_or(|now| is_own(&written, &file.named.shown, now))
    });
    Ok(if own {
        PlanAllows::OwnPlanFile
    } else {
        PlanAllows::PlanFile
    })
}

/// The plan folders a plan of `text` may go in, the best first: of the component it names most, the framework's when it
/// is there (the plans of the framework's own components go there), the site component's, then those the instance's other
/// own components have, and last the first of them.
fn folders(context: &Context, text: &str) -> Vec<PathBuf> {
    let loaded = super::loaded_names(context);
    let site = super::loaded_site(context);
    let mut ranked: Vec<((u8, Reverse<usize>), PathBuf)> = Vec::new();
    for root in &context.roots {
        if root.read_only || root.worktree_of.is_some() || root.hosted_branch.is_some() {
            continue;
        }
        let framework = is_framework(context, root);
        let plans = root.path.join(FRAMEWORK_FOLDER);
        if framework && plans.is_dir() {
            ranked.push(((1, Reverse(0)), plans));
        }
        for component in &root.components {
            if !(component.site || root.developed) || !loaded.contains(&component.name) {
                continue;
            }
            let folder = root.path.join(&component.path).join(COMPONENT_FOLDER);
            let there = folder.is_dir();
            let named = text.matches(&format!("component://{}/", component.name)).count();
            let rank = if named > 0 && (component.site || there || !framework) {
                0
            } else if site.as_deref() == Some(component.name.as_str()) {
                2
            } else if there {
                3
            } else {
                4
            };
            ranked.push(((rank, Reverse(named)), folder));
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, folder)| folder).collect()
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
                    if is_plan_file(&context, &file) {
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
}

moqui_llm::submit_plan_keeper!(&PlanFolder);

/// What the model reads once Plan wrote its files.
pub(super) fn written_text(written: &[Json]) -> String {
    let files: Vec<&str> = written.iter().filter_map(|entry| entry["file"].as_str()).collect();
    format!(
        "Written: {}. Present the plan with present_plan and its file.",
        files.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::{is_plan, is_plan_of, name_of};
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
            publish_branch: None,
            publish_branch_required: false,
            hosted: None,
            worktree_of: None,
            conversation_id: None,
            worktree_user_id: None,
            hosted_branch: None,
        }
    }

    /// A plan's file is a Markdown file in its folder and nowhere else.
    #[test]
    fn only_a_markdown_file_of_the_folder_is_a_plans() {
        assert!(is_plan("plan/Orders.md", "plan") && is_plan("plan/2026/Orders.md", "plan"));
        for other in [
            "plan/Orders.xml",
            "plan/Orders.md.sh",
            "plans/Orders.md",
            "plan.md",
            "planning/Orders.md",
            "screen/plan/Orders.md",
            "plan//Orders.md",
            "plan/.git/x.md",
            "plan/../screen/x.md",
        ] {
            assert!(!is_plan(other, "plan"), "{other}");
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

    /// A site component's `plan/` is the site's; an upstream one's only where the root is developed here, as the
    /// framework's `plans/` is.
    #[test]
    fn a_plan_is_written_only_in_the_instances_own_work() {
        let site = "runtime/components/addon/my-site/plan/Orders.md";
        let upstream = "runtime/components/base/framework/plan/Orders.md";
        let framework = "plans/Orders.md";
        let installed = root(false);
        assert!(is_plan_of(&installed, site, false));
        assert!(!is_plan_of(&installed, upstream, false));
        assert!(!is_plan_of(&installed, framework, false));
        let developed = root(true);
        assert!(is_plan_of(&developed, upstream, true) && is_plan_of(&developed, framework, true));
        assert!(!is_plan_of(&developed, "docs/plans/Orders.md", true));
    }
}
