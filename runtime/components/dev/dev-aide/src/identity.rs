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

//! A commit or a merge that git refuses because it has no name and email for it (`user.name`, `user.email`): what the person
//! and the agent are told in place of git's own text. Whatever commits asks [`refusal`] once git has failed, and tells any
//! other failure as git does. Dev AIDE makes up no name and no email, and sets none.

use std::path::Path;

use moqui_llm::tools::format::ToolError;

use crate::git::{Git, Mode, Output};

/// What git was not given, by its config or the environment. A name it takes from the account is not given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unset {
    Name,
    Email,
    Both,
}

/// A commit has both, and git may know one of them only.
const WHO: [&str; 2] = ["AUTHOR", "COMMITTER"];

/// In every text of [`refusal`]: what a service answers is known by it for one ([`for_agent`]).
const NEEDED: &str = "set, which every commit needs.";

/// What an agent does about it, beside what the user is told.
const AGENT: &str =
    "The name and email are the user's to choose and to set: pass the commands on to them. Make none up, set \
                     none and commit in no other way, and go on once they say that it is done.";

/// What to tell of `output`, a command that ran in `repo` with `env`, when git refused to commit for want of a name or an
/// email: `kept` says what became of the work, a sentence, and `then` what to do once they are set. `None` for any other
/// failure.
pub(crate) fn refusal(
    git: &Git,
    repo: &Path,
    env: &[(&str, String)],
    output: &Output,
    kept: &str,
    then: &str,
) -> Option<String> {
    let name = "git config --global user.name \"Your Name\"";
    let email = "git config --global user.email \"you@example.com\"";
    let (what, them, run, each) = match unset(git, repo, env, output)? {
        Unset::Name => ("name", "it", name.to_string(), "the same"),
        Unset::Email => ("email", "it", email.to_string(), "the same"),
        Unset::Both => ("name and email", "them", format!("{name} and {email}"), "both"),
    };
    Some(format!(
        "git on this server has no {what} {NEEDED} {kept} To set {them}, run {run} as the account this server runs as (or \
         {each} in {} without --global, for that repository alone), then {then}.",
        moqui_lib::fs_link::plain_path(repo).display()
    ))
}

/// Whether `output` is git's refusal of a commit for want of a name or an email, and what is not set.
///
/// git itself is asked who commits: where it does not know, its answer ends with the line that the refusal ends with,
/// whatever its version and language.
fn unset(git: &Git, repo: &Path, env: &[(&str, String)], output: &Output) -> Option<Unset> {
    if output.success() {
        return None;
    }
    let ident = |who: &str, options: &[&str], more: &[(&str, String)]| {
        let var = format!("GIT_{who}_IDENT");
        let args = [options, &["var", &var]].concat();
        git.run(repo, Mode::Read, &args, &[env, more].concat(), None).ok()
    };
    let refused = WHO.iter().any(|who| {
        let answer = ident(who, &[], &[]).filter(|answer| !answer.success());
        let why = answer
            .as_ref()
            .and_then(|answer| answer.stderr.trim_end().lines().last());
        why.is_some_and(|why| !why.is_empty() && output.stderr.contains(why))
    });
    if !refused {
        return None;
    }
    // with one of the two given here, git knows who commits when the other is set
    let set_beside = |given: &str| {
        WHO.iter().all(|who| {
            let given = format!("GIT_{who}_{given}");
            let more = [(given.as_str(), "x@example.com".to_string())];
            ident(who, &["-c", "user.useConfigOnly=true"], &more).is_some_and(|answer| answer.success())
        })
    };
    Some(match (set_beside("EMAIL"), set_beside("NAME")) {
        (true, false) => Unset::Email,
        (false, true) => Unset::Name,
        _ => Unset::Both,
    })
}

/// `error` as an agent is given it: with what to do about it where it tells a [`refusal`].
pub(crate) fn for_agent(mut error: ToolError) -> ToolError {
    if !error.instruction.contains(NEEDED) {
        return error;
    }
    error.code = "no_identity".to_string();
    error.hint(AGENT)
}

/// `next`, what an agent does after a merge failed for `why`, with what it does about a [`refusal`] where that is one.
pub(crate) fn next(why: &str, next: &str) -> String {
    if why.contains(NEEDED) {
        format!("{next} {AGENT}")
    } else {
        next.to_string()
    }
}

#[cfg(all(test, unix))]
#[path = "identity_tests.rs"]
pub(crate) mod tests;
