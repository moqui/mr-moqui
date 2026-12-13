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

//! The activities a commit delivers (plans/Dev-HEMP.md H21, §3.5): `VcsServices.get#PublishActivities`, the activities
//! Publish offers from what changed in a root's site components ([`offer`]), which `publish#Site` writes as
//! `Activity:` trailers ([`crate::git::with_trailers`]); and `VcsServices.get#ActivityCommits`, the commits of every
//! root's history that name a story's activities, for the story editor's rows ([`commits`]). Nothing is kept outside
//! git, and a commit never changes an activity's state.

pub(crate) mod commits;
pub(crate) mod offer;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::autodoc::source::DbSource;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::json;

use crate::git;
use crate::roots::{Root, RootKind};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

use self::offer::{Changed, Input, Sources};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(
        moqui_core::service_location!(get_publish_activities),
        get_publish_activities,
    )?;
    registry.service_function(
        moqui_core::service_location!(get_activity_commits),
        get_activity_commits,
    )
}

/// The most bytes of a diff read for the offer.
const MAX_DIFF_BYTES: usize = 8 << 20;
/// The largest file read for its tags.
const MAX_FILE_BYTES: u64 = 2 << 20;

/// The changed files of the root's site components: the diff of the work tree and the index against HEAD by hunk, and
/// the untracked files (and every file of a root with no commit yet) whole; and whether the diff was cut.
fn changed_files(context: &Context, root: &Root, dirs: &[String]) -> Result<(Vec<Changed>, bool), LibError> {
    let git = context.git();
    let mut status_args = vec!["status", "--porcelain=v2", "-z", "--untracked-files=all", "--"];
    status_args.extend(dirs.iter().map(String::as_str));
    let entries = git::parse_status(&git.read(&root.path, &status_args)?).entries;
    let has_head = git
        .read(&root.path, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .is_ok_and(|head| !head.trim().is_empty());
    let mut changed: Vec<Changed> = Vec::new();
    let mut cut = false;
    if has_head {
        // Git::run passes core.quotepath=off, so a path of other than ASCII is written as it is, as status writes it
        let mut diff_args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "-U0",
            "HEAD",
            "--",
        ];
        diff_args.extend(dirs.iter().map(String::as_str));
        let (output, capped) = git.read_capped(&root.path, &diff_args, MAX_DIFF_BYTES)?;
        cut = capped;
        changed = offer::parse_diff(&output.stdout);
    }
    for entry in entries.into_iter().filter(|entry| entry.index != '!') {
        if !changed.iter().any(|have| have.path == entry.path) {
            changed.push(Changed {
                path: entry.path,
                whole: true,
                ..Changed::default()
            });
        }
    }
    Ok((changed, cut))
}

/// A changed file as the offer reads it: its file (canonical, as the index names it) and the component it is in. A
/// symbolic link, or a path that leads out of the root, is no file here (empty): it is neither read nor looked up.
fn input_of(root: &Root, changed: Changed) -> Input {
    let joined = root.path.join(&changed.path);
    let link = std::fs::symlink_metadata(&joined).is_ok_and(|meta| meta.file_type().is_symlink());
    let file = match std::fs::canonicalize(&joined) {
        Ok(real) if !link && crate::confine::inside(&real, &root.path) => real,
        // a deleted file: its path, which is read as nothing
        Err(_) if !link => joined,
        _ => PathBuf::new(),
    };
    // the component whose directory holds the path, the deepest
    let component = root
        .components
        .iter()
        .filter(|component| {
            component.path.is_empty()
                || changed.path == component.path
                || changed.path.starts_with(&format!("{}/", component.path))
        })
        .max_by_key(|component| component.path.len());
    Input {
        file,
        component: component.map(|component| component.name.clone()).unwrap_or_default(),
        component_dir: component.map(|component| component.path.clone()).unwrap_or_default(),
        changed,
    }
}

/// A file's text for its tags, unless it is large or not a plain file ([`input_of`] confined it to the root).
fn read_small(path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_FILE_BYTES).then(|| std::fs::read_to_string(path).ok())?
}

/// `get#PublishActivities`: the activities Publish offers for the root's unpublished site changes, each with why
/// (file:line, the artifact, the activity), and the changed files that gave none.
fn get_publish_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = crate::vcs::git_root(&context, parameters)?;
    let dirs = crate::vcs::site_dirs(root)?;
    let (changed, cut) = changed_files(&context, root, &dirs)?;
    let inputs: Vec<Input> = changed.into_iter().map(|changed| input_of(root, changed)).collect();
    let factory = Arc::clone(&context.factory);
    let index = DbSource::new(Arc::clone(&factory));
    let of_file = |path: &Path| {
        if path.as_os_str().is_empty() {
            return Vec::new();
        }
        moqui_devkit::index::of_file(&factory, &path.display().to_string()).unwrap_or_else(|err| {
            tracing::debug!("Publish's activities: no index rows of {}: {err}", path.display());
            Vec::new()
        })
    };
    let sources = Sources {
        index: &index,
        of_file: &of_file,
        read: &read_small,
    };
    let mut found = offer::offer(&inputs, &sources);
    found.truncated |= cut;
    let activities: Vec<serde_json::Value> = found
        .activities
        .iter()
        .map(|offered| {
            let why_text: Vec<String> = offered
                .why
                .iter()
                .map(|why| format!("{}:{} → {}", why.path, why.line, why.artifact))
                .collect();
            json!({
                "reference": offered.reference,
                "sentence": offered.sentence,
                "why": offered.why,
                "whyText": why_text.join("; "),
            })
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("activities".into(), json_value(&activities));
    out.insert(
        "unmatchedCount".into(),
        Value::I64(i64::try_from(found.unmatched.len()).unwrap_or(i64::MAX)),
    );
    out.insert("unmatched".into(), json_value(&found.unmatched));
    out.insert(
        "files".into(),
        Value::I64(i64::try_from(found.files).unwrap_or(i64::MAX)),
    );
    out.insert("truncated".into(), Value::Bool(found.truncated));
    Ok(out)
}

/// `get#ActivityCommits`: the commits of every root's history that name the activity `activity`, or any activity of the
/// story `story` (a story's reference with its component), by activity; `truncated` when some root's history was
/// longer than was read.
fn get_activity_commits(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let story = text(parameters, "story").trim().to_string();
    let activity = text(parameters, "activity").trim().to_string();
    if story.is_empty() && activity.is_empty() {
        return Err(LibError::new("the commits of a story or of an activity"));
    }
    let prefix = format!("{story}#");
    let git = context.git();
    let mut truncated = false;
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut roots: Vec<(String, Arc<Vec<commits::Named>>)> = Vec::new();
    for root in context
        .roots
        .iter()
        .filter(|root| root.kind == RootKind::Git && root.hosted_branch.is_none())
    {
        if seen.contains(&root.path) {
            continue;
        }
        seen.push(root.path.clone());
        let (named, cut) = commits::of_root(&git, &root.path);
        truncated |= cut;
        roots.push((root.label.clone(), named));
    }
    let wanted =
        |name: &str| (!activity.is_empty() && name == activity) || (!story.is_empty() && name.starts_with(&prefix));
    let found = commits::by_activity(&roots, &wanted);
    let mut out = Parameters::new();
    out.insert("commits".into(), json_value(&found));
    out.insert("truncated".into(), Value::Bool(truncated));
    Ok(out)
}
