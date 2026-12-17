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

//! What Auto-approve's classifier is told of an act that may run the code of the session's worktrees on this machine (a line
//! in a terminal, a commit with a hook, the specs): which files they change, since their edits ran with nobody judging them
//! ([`super::act_place`]), and which of those decide security or steer what runs.

use std::path::Path;

use moqui_llm::approval::{self, auto};
use moqui_llm::run::context::TurnContext;
use serde_json::{json, Value as Json};

use crate::container_run::agent::Limits;
use crate::container_run::session::{Changed, Session};
use crate::workspace::Context;

/// The most files named of a worktree, in each list.
pub(super) const MAX_NAMED: usize = 100;

/// The session's worktrees with what each changes, or why that is not known; null when it has none.
pub(super) fn facts(ctx: &TurnContext<'_>, context: &Context) -> Json {
    if context.redirect.is_empty() {
        return Json::Null;
    }
    let most = Limits::of(&context.settings).disk_mb.saturating_mul(1024 * 1024);
    let changed = Session::of(context).and_then(|session| session.worktree_changes(&context.git(), most));
    match changed {
        Ok(changed) => match approval::unjudged_files(ctx) {
            Ok(written) => told(&changed, &written),
            Err(why) => {
                let mut facts = told(&changed, &[]);
                facts["notRead"] = unknown(&why.to_string())["notRead"].clone();
                facts
            }
        },
        Err(why) => unknown(&why),
    }
}

/// That the facts are not whole: the judge is told, and takes none of it for a worktree with nothing changed.
pub(super) fn unknown(why: &str) -> Json {
    json!({"notRead": format!("which files of this conversation's worktrees nobody judged could not be read: {why}")})
}

/// `changed` as facts: each worktree by its folder, its files, and those of them that decide security or steer what runs.
/// `written` are files that change sets wrote, by their full paths: git does not list one that it ignores, which runs as well.
pub(super) fn told(changed: &[Changed], written: &[String]) -> Json {
    let one = |one: &Changed| {
        let mut files: Vec<(String, bool)> = one
            .files
            .iter()
            .map(|file| {
                let marked = auto::file_asks(&file.path, &[file.text().unwrap_or_default()]).is_some();
                (file.path.clone(), marked)
            })
            .collect();
        for path in written {
            let Ok(relative) = Path::new(path).strip_prefix(&one.dir) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            if !files.iter().any(|(known, _)| *known == relative) && Path::new(path).exists() {
                let marked = auto::file_asks(&relative, &[]).is_some();
                files.push((relative, marked));
            }
        }
        let marked: Vec<&str> = files
            .iter()
            .filter(|(_, marked)| *marked)
            .map(|(path, _)| path.as_str())
            .collect();
        let named: Vec<&str> = files.iter().take(MAX_NAMED).map(|(path, _)| path.as_str()).collect();
        json!({
            "tree": one.label,
            "folder": one.dir.display().to_string(),
            "decideSecurityOrRunHere": marked.iter().take(MAX_NAMED).collect::<Vec<_>>(),
            "changedFiles": named,
            "moreFiles": files.len() - named.len(),
        })
    };
    json!({"trees": changed.iter().map(one).collect::<Vec<_>>()})
}

#[cfg(all(test, unix))]
mod tests {
    use super::told;
    use crate::container_run::base::ChangedFile;
    use crate::container_run::session::Changed;

    /// Every changed file is named, with those that steer what runs apart; one that git ignores counts by its change set.
    #[test]
    fn the_judge_is_told_what_nobody_judged() {
        let dir = std::env::temp_dir().join(format!("dev-aide-unjudged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ignored.sh"), "x").unwrap();
        let changed = Changed {
            label: "worktree of shop".into(),
            dir: dir.clone(),
            files: ["a.rs", "build.rs", "data/Users.xml"].map(ChangedFile::new).to_vec(),
        };
        let at = |name: &str| dir.join(name).display().to_string();
        let facts = told(
            &[changed],
            &[at("a.rs"), at("ignored.sh"), at("gone.sh"), "/elsewhere/b.sh".into()],
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            facts["trees"][0]["changedFiles"],
            serde_json::json!(["a.rs", "build.rs", "data/Users.xml", "ignored.sh"])
        );
        assert_eq!(
            facts["trees"][0]["decideSecurityOrRunHere"],
            serde_json::json!(["build.rs"])
        );
        assert_eq!(facts["trees"][0]["moreFiles"], 0);
    }
}
