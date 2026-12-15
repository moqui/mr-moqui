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

use moqui_llm::approval::mode::{self, PlanAllows};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use serde_json::Value as Json;

use super::propose::Prepared;
use crate::roots::{self, Root};
use crate::workspace::{sha256, Context};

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
        let root = file.named.root;
        // a session's worktree is of its main root
        let main = root
            .worktree_of
            .as_deref()
            .and_then(|id| roots::find(&context.roots, id))
            .unwrap_or(root);
        let framework = main.developed
            && std::fs::canonicalize(context.factory.framework_dir()).is_ok_and(|dir| dir.starts_with(&main.path));
        // a link in the way, or the file itself one, leads somewhere else: the path must be where it says
        let straight = context
            .resolve(root, &file.named.relative)
            .is_ok_and(|resolved| resolved.real == file.named.relative)
            && !std::fs::symlink_metadata(root.path.join(&file.named.relative)).is_ok_and(|meta| meta.is_symlink());
        if !straight || !is_plan_of(root, &file.named.relative, framework) {
            return Err(mode::refusal(ctx).hint(format!(
                "Plan writes only a plan's own .md file: in {COMPONENT_FOLDER}/ of a site component or one developed \
                 here{}. {} is not one. A short plan needs no file.",
                if framework {
                    format!(", or in {FRAMEWORK_FOLDER}/ of the framework")
                } else {
                    String::new()
                },
                file.named.shown
            )));
        }
    }
    let written = mode::files_written(ctx);
    let own = prepared.iter().all(|file| match &file.current {
        None => true,
        Some(now) => written
            .iter()
            .rev()
            .find(|entry| entry["file"].as_str() == Some(file.named.shown.as_str()))
            .is_some_and(|entry| entry["hash"].as_str() == Some(sha256(now.as_bytes()).as_str())),
    });
    Ok(if own {
        PlanAllows::OwnPlanFile
    } else {
        PlanAllows::PlanFile
    })
}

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
    use super::{is_plan, is_plan_of};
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
