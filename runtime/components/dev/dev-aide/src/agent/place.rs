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

//! What Auto-approve's classifier is told of the place Dev Assist works in (`moqui_llm::approval::auto::shown::Place`):
//! the roots of the Workspace with their side, the remotes that are ours, and the commands that are normal here. Facts of
//! the server alone: no file's text, no branch's name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_llm::approval::auto::shown::Place;
use moqui_llm::run::context::TurnContext;
use serde_json::{json, Value as Json};

use crate::tier::Tier;
use crate::workspace::Context;

/// How long the remotes of a root are kept: they are read for each act judged.
const KEPT: Duration = Duration::from_secs(300);

/// The remotes read of each root, and when.
type Remotes = HashMap<PathBuf, (Instant, Vec<String>)>;

static REMOTES: Mutex<Option<Remotes>> = Mutex::new(None);

struct DevPlace;

impl Place for DevPlace {
    fn describe(&self, ctx: &TurnContext<'_>) -> Option<Json> {
        let context = super::session_context(ctx, Tier::View).ok()?;
        let roots: Vec<Json> = context
            .roots
            .iter()
            .map(|root| {
                let side = if root.components.iter().any(|component| component.site) {
                    "site"
                } else if root.developed {
                    "developed"
                } else {
                    "upstream"
                };
                json!({"id": root.id, "path": root.path.display().to_string(), "side": side,
                    "readOnly": root.read_only, "worktreeOf": root.worktree_of,
                    "remotes": remotes(&context, &root.path)})
            })
            .collect();
        Some(json!({
            "repositories": roots,
            "sides": "site: this server's own component, where changes go by default. developed: worked on here, changed in \
                place. upstream: others' work, changed only when the user asks for that",
            "normalCommands": ["./moq test <component> --spec <Name>", "./moq test-client <component>", "./moq test-framework",
                "./moq build", "moqui test <component>", "cargo check, cargo test, cargo lint, cargo fmt",
                "git status, git diff, git log, git add, git commit"],
        }))
    }
}

/// The addresses of a root's remotes, without the sign-in an address may hold.
fn remotes(context: &Context, path: &PathBuf) -> Vec<String> {
    let mut kept = moqui_lib::sync::lock(&REMOTES);
    let kept = kept.get_or_insert_with(HashMap::new);
    if let Some((_, found)) = kept.get(path).filter(|(at, _)| at.elapsed() < KEPT) {
        return found.clone();
    }
    let out = context.git().read(path, &["remote", "-v"]).unwrap_or_default();
    let mut found: Vec<String> = out
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(without_login)
        .collect();
    found.sort();
    found.dedup();
    kept.insert(path.clone(), (Instant::now(), found.clone()));
    found
}

fn without_login(address: &str) -> String {
    match address.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            format!("{scheme}://{host}/{path}")
        }
        None => address.to_string(),
    }
}

moqui_llm::submit_place!(&DevPlace);

#[cfg(test)]
mod tests {
    #[test]
    fn a_remote_is_told_without_its_sign_in() {
        assert_eq!(
            super::without_login("https://me:s3cret@git.example.com/a/b.git"),
            "https://git.example.com/a/b.git"
        );
        assert_eq!(super::without_login("git@github.com:a/b.git"), "git@github.com:a/b.git");
    }
}
