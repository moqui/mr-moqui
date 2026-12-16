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

//! `preview`: pictures of a screen for the agent that made it, in light, dark and at 390 px, so it sees its layout before it
//! says the screen is done (docs/tools/Dev-AIDE.md, "Dev Assist"). The page is drawn by the server's own browser as the user
//! under the read fence ([`moqui_llm::tools::page_looks`]): with the files as saved, or with `files` as `propose_edit` takes
//! them standing in place, which is what a change set's Preview shows. Those are kept as a buffer of the user's
//! ([`crate::buffers`]) for as long as the pictures take, and nothing is written.

use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::time::Instant;

use moqui_devkit::{Problem, Severity};
use moqui_lib::sync::lock;
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::schema::{object, Property};
use moqui_llm::tools::{caps, page_looks, AgentTool, Classification, ToolOutcome, ToolSpec};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value as Json};

use super::try_service::sim_refusal;
use super::{arg, session_context};
use crate::buffers::{self, BufferFile};
use crate::tier::Tier;

pub struct PreviewTool(ToolSpec);

impl Default for PreviewTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "preview",
            "Pictures of an app page you built or changed, in light, in dark and 390 px wide (a phone), to check its \
             layout before you say it is done. It shows the saved files, or with files a proposal in place, not saved. \
             Nothing is written. Not for a service or an entity: try_service and run_specs check those.",
            object(&[
                Property::required(
                    "path",
                    "string",
                    "The page: /apps/<app>/<screen>?<parameters>, with the ids it needs; or the screen's \
                     component:// location when it needs none",
                ),
                Property::optional(
                    "files",
                    "array",
                    "Proposed files as propose_edit takes them ([{file, ops?, edits?, text?}]), to see them before you \
                     propose them",
                ),
            ]),
            Classification::Read,
        )
        .needs(&[caps::DEV]);
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for PreviewTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let path = arg(args, "path")?;
        Some(match proposal(args) {
            Some(_) => format!("{path} as proposed"),
            None => path.to_string(),
        })
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        run(ctx, &args).unwrap_or_else(|error| error.outcome())
    }
}

/// The proposed files of a call, if it names any.
fn proposal(args: &Json) -> Option<&Json> {
    args.get("files")
        .filter(|files| !files.is_null() && files.as_array().is_none_or(|files| !files.is_empty()))
}

/// A buffer of the user's, gone with the call.
struct Staged((String, String));

impl Drop for Staged {
    fn drop(&mut self) {
        lock(buffers::store()).remove(&self.0, None);
    }
}

/// The services a screen's text names where drawing it may call them: outside its transitions, which a press runs. The fence
/// refuses them when they are called all the same, by whatever name or way; this says so before anything runs.
fn services_drawn(text: &str) -> BTreeSet<String> {
    static TRANSITION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->|<transition\b[^>]*?[^/]>.*?</transition>").expect("a pattern"));
    static SERVICE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b[a-z]\w*(?:\.\w+)*\.[A-Z]\w*\.[a-z]\w*#\w+").expect("a pattern"));
    let drawn = TRANSITION.replace_all(text, "");
    SERVICE
        .find_iter(&drawn)
        .map(|name| name.as_str().to_string())
        .collect()
}

fn run(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    let path = arg(args, "path").ok_or_else(|| ToolError::new("no_path", "Name the page to look at."))?;
    let files = proposal(args);
    // proposed text is code the server runs, so it needs the tier that proposes it, as a Try of it does (SEC-DEV-02)
    let context = session_context(ctx, if files.is_some() { Tier::Extend } else { Tier::View })?;
    let path = match path.strip_prefix("component://") {
        None => path.to_string(),
        Some(_) => {
            let base = match path.split_once("/screen-extend/") {
                Some((_, rest)) => format!("component://{rest}"),
                None => path.to_string(),
            };
            crate::screens::path_of(&context.factory, &base).ok_or_else(|| {
                ToolError::new("no_page", format!("No app has a page of {path}."))
                    .hint("Name the page itself: /apps/<app>/<screen>.")
            })?
        }
    };
    let Some(files) = files else {
        let shows = match context.redirect.is_empty() {
            true => "They show the files as saved.",
            false => {
                "They show the main tree as saved, not this session's worktree: give files to see a change of yours."
            }
        };
        return Ok(page_looks::take(ctx, &path, None, shows));
    };
    let set = super::propose::ChangeSet::deserialize(&json!({ "files": files })).map_err(|err| {
        ToolError::new("bad_arguments", format!("The files do not read: {err}"))
            .hint("files is a list of {file, ops | edits | text}, as propose_edit takes it.")
    })?;
    let proposed = crate::try_overlay::proposed_files(&context, &set)
        .map_err(|err| ToolError::new("does_not_apply", err.to_string()))?;
    // what would not draw is said here: the page itself would only not finish loading
    let problems: Vec<Problem> = proposed
        .iter()
        .flat_map(|file| super::check::problems_of(&context, &file.path, &file.text))
        .filter(|problem| problem.severity == Severity::Error)
        .collect();
    if !problems.is_empty() {
        return Ok(super::json(&json!({
            "pictures": 0,
            "instruction": "No picture was taken: fix these problems and look again.",
            "problems": problems,
        })));
    }
    for file in &proposed {
        if let Some(why) = services_drawn(&file.text).iter().find_map(|name| sim_refusal(name)) {
            return Err(
                ToolError::new("not_in_preview", format!("{}: {why}", file.location)).hint(
                    "A page that is only drawn calls nothing that acts: call it from a transition, which a press runs.",
                ),
            );
        }
    }
    let staged: Vec<BufferFile> = proposed
        .into_iter()
        .map(|file| BufferFile {
            root_id: String::new(),
            path: file.path.to_string_lossy().into_owned(),
            location: file.location,
            text: file.text,
            base_hash: String::new(),
            load: false,
        })
        .collect();
    let id = format!(
        "look-{}",
        moqui_core::user::random_string(16).map_err(|err| ToolError::new("no_id", err.to_string()))?
    );
    let key = (ctx.user.user_id.clone(), id.clone());
    lock(buffers::store()).replace(key.clone(), staged, Instant::now());
    let _staged = Staged(key);
    Ok(page_looks::take(
        ctx,
        &path,
        Some(&format!("buffer:{id}")),
        "They show the proposed screens in place, which are not saved; services and entities are as saved.",
    ))
}

moqui_llm::submit_tool!(PreviewTool);

#[cfg(test)]
mod tests {
    use super::services_drawn;

    /// What drawing a screen calls, and not what a press does.
    #[test]
    fn the_services_of_a_transition_are_not_drawn() {
        let text = r#"<screen><transition name="a"><service-call name="x.Y.save#File"/></transition>
            <transition name="b"/><!-- x.Y.old#Thing --><actions><service-call name="org.x.Y.save#ConfFile"/>
            <script>ec.service.sync().name('org.x.Y.remove#Component').call()</script></actions></screen>"#;
        let names: Vec<String> = services_drawn(text).into_iter().collect();
        assert_eq!(names, ["org.x.Y.remove#Component", "org.x.Y.save#ConfFile"]);
    }
}
