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

//! Which journeys a change runs (`moqui journey run --changed`, `--dependents-of`): a changed file maps to its
//! component, and a component to its own journeys and those of the components that depend on it, by the
//! `depends-on` of each `component.xml`. Docs run nothing. The framework's code, the base components, a
//! `component.xml` or a `MoquiConf.xml` run every journey, and so does a change with no list of files (the default
//! branch, a tag, or a base that could not be read): detection fails open.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What a change runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    /// Every journey, and why.
    All(String),
    /// The journeys of these components.
    Components(BTreeSet<String>),
}

/// The paths whose change runs every journey: what every component runs on.
const EVERYTHING: [&str; 2] = ["crates/", "runtime/components/base/"];

/// The selection of `changed` (the paths changed since the merge base, or `None` with no list). `dirs` are the
/// components by name with their directory relative to the repository root (empty for a component that is the
/// repository); `repository_component` (`MOQUI_CI_REPOSITORY_COMPONENT`) takes a path no directory holds; `depends`
/// is each component's `depends-on` names.
pub(crate) fn select(
    changed: Option<&[String]>,
    dirs: &[(String, String)],
    repository_component: Option<&str>,
    depends: &BTreeMap<String, Vec<String>>,
) -> Selection {
    let Some(changed) = changed else {
        return Selection::All("no list of changed files (the default branch, or no base to compare with)".to_string());
    };
    let mut picked = BTreeSet::new();
    for path in changed
        .iter()
        .map(|path| path.trim().trim_start_matches("./"))
        .filter(|path| !path.is_empty())
    {
        if path.ends_with(".md") || path.starts_with("docs/") {
            continue;
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        if EVERYTHING.iter().any(|prefix| path.starts_with(prefix))
            || file == "component.xml"
            || file == "MoquiConf.xml"
        {
            return Selection::All(format!("{path} changed"));
        }
        let owner = dirs
            .iter()
            .filter(|(_, dir)| dir.is_empty() || path.starts_with(&format!("{}/", dir.trim_end_matches('/'))))
            .max_by_key(|(_, dir)| dir.len())
            .map(|(name, _)| name.as_str())
            .or(repository_component.filter(|name| !name.is_empty()));
        match owner {
            Some(name) => {
                picked.insert(name.to_string());
            }
            None => return Selection::All(format!("{path} is in no component")),
        }
    }
    let mut with_dependents = picked.clone();
    for name in &picked {
        with_dependents.extend(dependents_of(depends, name));
    }
    Selection::Components(with_dependents)
}

/// A component's directory below the repository's (`cwd`) as [`select`] takes it: empty when it is the repository, `None`
/// when it is not in it (another repository's component, whose files this change does not list).
pub(crate) fn relative_dir(cwd: &Path, dir: &Path) -> Option<String> {
    let relative = dir.strip_prefix(cwd).ok()?;
    Some(relative.to_string_lossy().replace('\\', "/"))
}

/// The components that depend on `name`, directly or not, by `depends` (each component's `depends-on` names); not
/// `name` itself.
pub(crate) fn dependents_of(depends: &BTreeMap<String, Vec<String>>, name: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut queue = vec![name.to_string()];
    while let Some(next) = queue.pop() {
        for (component, needs) in depends {
            if needs.contains(&next) && component != name && found.insert(component.clone()) {
                queue.push(component.clone());
            }
        }
    }
    found
}
