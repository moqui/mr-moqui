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

//! `./moq release-tag`: tags `v<version>` in each repository of the release (the Governance proposal's Addendum 2,
//! step 3), and for a major or minor release makes its `release<major>.<minor>` branch there. It refuses, tagging
//! nothing, unless every one of those repositories is clean, on its default branch, even with its upstream (as of the
//! last fetch), without the tag yet, and the audit's version checks pass. It pushes only when asked.

use std::fmt::Write as _;
use std::path::Path;

use crate::cmd::git;
use crate::report::{Report, Status};
use crate::repos::{self, Repo};
use crate::versions;

pub struct Options {
    /// The version to tag; the workspace's when not given.
    pub version: Option<String>,
    pub push: bool,
    pub sign: bool,
}

/// A repository of the release and the name its tag message gives it.
#[derive(Debug)]
pub struct Target {
    pub repo: Repo,
    pub version: String,
}

/// The repositories at the version: the root when the framework is at it, each helper and each component of the release
/// (`versions::in_release`) that is a repository of its own when it is; the others listed with their own versions.
pub fn targets(root: &Path, version: &str) -> (Vec<Target>, Vec<String>) {
    let framework = versions::workspace_version(root).unwrap_or_default();
    let (components, _) = versions::components(root);
    let listed = versions::listed_addons(root);
    let helpers = versions::helper_crates(root);
    let mut chosen = Vec::new();
    let mut others = Vec::new();
    for repo in repos::discover(root) {
        let component = components.iter().find(|c| c.dir == repo.path);
        if component.is_some_and(|c| !versions::in_release(c, listed.as_deref())) {
            others.push(format!("{} (not in addons.xml)", repo.rel));
            continue;
        }
        let own = if repo.rel == "." {
            Some(framework.clone())
        } else if let Some(c) = component {
            c.version.clone()
        } else {
            helpers
                .iter()
                .find(|h| repo.path.join("Cargo.toml").ends_with(&h.file))
                .map(|h| h.version.clone())
        };
        match own {
            Some(v) if v == version => chosen.push(Target { repo, version: v }),
            Some(v) => others.push(format!("{} (at {v})", repo.rel)),
            None => others.push(format!("{} (no version)", repo.rel)),
        }
    }
    (chosen, others)
}

/// The branch a major or minor release makes: `release<major>.<minor>` when the patch is 0 and it is no prerelease.
pub fn release_branch(version: &semver::Version) -> Option<String> {
    (version.patch == 0 && version.pre.is_empty()).then(|| format!("release{}.{}", version.major, version.minor))
}

/// Every reason the release cannot be tagged; empty when it can.
pub fn refusals(root: &Path, targets: &[Target], tag: &str, branch: Option<&str>) -> Vec<String> {
    let mut refusals = Vec::new();
    let mut report = Report::default();
    versions::audit(root, &mut report);
    for check in report.checks.iter().filter(|c| c.status == Status::Fail) {
        refusals.push(format!("version check {}: {}", check.name, check.detail));
    }
    for target in targets {
        let rel = &target.repo.rel;
        let st = match repos::state(&target.repo.path) {
            Ok(st) => st,
            Err(e) => {
                refusals.push(format!("{rel}: {e}"));
                continue;
            }
        };
        if !st.clean() {
            refusals.push(format!("{rel}: {} uncommitted changes", st.changes.len()));
        }
        match (&st.branch, &st.default_branch) {
            (Some(b), Some(d)) if b == d => {}
            (b, d) => refusals.push(format!(
                "{rel}: on {}, not its default branch {}",
                b.as_deref().unwrap_or("a detached HEAD"),
                d.as_deref().unwrap_or("(unknown)")
            )),
        }
        match &st.upstream {
            None => refusals.push(format!("{rel}: no upstream to compare with")),
            Some(up) => {
                if st.ahead > 0 {
                    refusals.push(format!("{rel}: {} commits not pushed to {up}", st.ahead));
                }
                if st.behind > 0 {
                    refusals.push(format!("{rel}: {} commits behind {up}: pull first", st.behind));
                }
            }
        }
        if repos::tag_exists(&target.repo.path, tag) {
            refusals.push(format!("{rel}: {tag} exists already"));
        }
        if let Some(branch) = branch {
            if git(
                &target.repo.path,
                &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")],
            )
            .is_ok()
            {
                refusals.push(format!("{rel}: the branch {branch} exists already"));
            }
        }
    }
    refusals
}

/// The tag's message: the repository and version, and its release notes' section when there is one.
pub fn message(target: &Target) -> String {
    let mut text = format!("{} {}", target.repo.name, target.version);
    let notes = std::fs::read_to_string(target.repo.path.join("ReleaseNotes.md")).ok();
    if let Some(section) = notes
        .as_deref()
        .and_then(|n| versions::release_notes_section(n, &target.version))
    {
        if !section.is_empty() {
            let _ = write!(text, "\n\n{section}");
        }
    }
    text
}

/// Tags the release, or says why not; what it did and the push commands, for the console.
pub fn run(root: &Path, opts: &Options) -> Result<String, String> {
    let version = match &opts.version {
        Some(v) => v.clone(),
        None => versions::workspace_version(root)?,
    };
    let parsed = versions::parse(&version)?;
    if versions::is_head(&parsed) {
        return Err(format!(
            "{version} is the git head's version, not a release's: set the release's first (./moq release-version)"
        ));
    }
    let tag = format!("v{version}");
    let branch = release_branch(&parsed);
    let (targets, others) = targets(root, &version);
    if targets.is_empty() {
        return Err(format!("no repository is at {version}"));
    }
    let refused = refusals(root, &targets, &tag, branch.as_deref());
    if !refused.is_empty() {
        return Err(format!("not tagged; nothing was changed:\n  {}", refused.join("\n  ")));
    }

    let mut done: Vec<&Target> = Vec::new();
    for target in &targets {
        let msg = message(target);
        let kind = if opts.sign { "-s" } else { "-a" };
        // whitespace cleanup, not strip: release notes' `###` headings are not comments
        let made = git(
            &target.repo.path,
            &["tag", kind, "--cleanup=whitespace", &tag, "-m", &msg],
        )
        .and_then(|_| match &branch {
            Some(b) => git(&target.repo.path, &["branch", b, &tag]).map(|_| ()),
            None => Ok(()),
        });
        if let Err(e) = made {
            // take back what this run made, so a second run starts clean
            for t in done.iter().chain(std::iter::once(&target)) {
                let _ = git(&t.repo.path, &["tag", "-d", &tag]);
                if let Some(b) = &branch {
                    let _ = git(&t.repo.path, &["branch", "-D", b]);
                }
            }
            return Err(format!(
                "{}: {e}; the tags made by this run were deleted",
                target.repo.rel
            ));
        }
        done.push(target);
    }

    let mut out = String::new();
    let refs: Vec<String> = std::iter::once(format!("refs/tags/{tag}"))
        .chain(branch.iter().map(|b| format!("refs/heads/{b}")))
        .collect();
    let _ = writeln!(
        out,
        "Tagged {tag}{} in:",
        branch
            .as_ref()
            .map(|b| format!(" and branched {b}"))
            .unwrap_or_default()
    );
    for target in &targets {
        let _ = writeln!(out, "  {} ({})", target.repo.rel, target.repo.name);
    }
    if !others.is_empty() {
        let _ = writeln!(out, "Not tagged: {}", others.join(", "));
    }
    if opts.push {
        let mut failed = Vec::new();
        for target in &targets {
            let mut args = vec!["push", "--atomic", "origin"];
            args.extend(refs.iter().map(String::as_str));
            match git(&target.repo.path, &args) {
                Ok(_) => {
                    let _ = writeln!(out, "Pushed {} in {}", refs.join(" "), target.repo.rel);
                }
                Err(e) => failed.push(format!("{}: {e}", target.repo.rel)),
            }
        }
        if !failed.is_empty() {
            return Err(format!("{out}Push failed in:\n  {}", failed.join("\n  ")));
        }
    } else {
        let _ = writeln!(out, "Not pushed. To push (a v tag starts CI's release pipeline):");
        for target in &targets {
            let _ = writeln!(
                out,
                "  git -C {} push --atomic origin {}",
                target.repo.path.display(),
                refs.join(" ")
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tag_tests.rs"]
mod tests;
