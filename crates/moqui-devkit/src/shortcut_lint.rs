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

//! The screen action keys of `moqui lint --screens` (plans/archive/MR-Upgrade-Framework.md F2): a `shortcut` on a `link`, a
//! `container-dialog`, a `dynamic-dialog` or a `submit`, or a key of a `status-bar`'s `shortcuts`, that never acts. It
//! is not one character, it takes a key the clients keep ([`moqui_lib::shortcut::RESERVED`]), it is in a form-list row,
//! where it is left out, or an earlier element of the same scope (the screen, a dialog, a button menu) has the key.
//!
//! Across files ([`across`], round 2 of the plan): a screen draws with the screens above it in its path (a record's header
//! screen above each of its subscreens), and the browser's screen keys are those of the whole page, the first of a key
//! acting; so a screen's key that a screen above it (its parent by directory, `Order.xml` over `Order/Items.xml`, or by a
//! `subscreens-item` location) also has is reported on the screen below, where it never acts in the browser. A parent counts
//! only when it draws its subscreens (`subscreens-active` or `subscreens-panel`; one that does not opens them alone, as a
//! dynamic dialog's screen), and a `standalone="true"` screen is drawn alone: nothing above it counts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use moqui_lib::node::MNode;

/// The elements that take a `shortcut`.
const KEYED: &[&str] = &["link", "container-dialog", "dynamic-dialog", "submit"];

/// Where a key acts: the screen, the dialog it is in, or the button menu whose item it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Scope {
    dialog: String,
    menu: String,
}

/// Each `shortcut` that never acts, with its line.
pub(crate) fn scan(root: &MNode, out: &mut Vec<(u32, String)>) {
    let mut seen = BTreeMap::new();
    walk(root, &Scope::default(), false, &mut seen, out);
}

/// The keys of a screen's own scope that act (one character, not reserved, not in a list row, the first of each), with
/// their lines: what the page has of this screen, for [`across`].
pub(crate) fn screen_keys(root: &MNode) -> Vec<(char, u32)> {
    let mut seen = BTreeMap::new();
    let mut ignored = Vec::new();
    walk(root, &Scope::default(), false, &mut seen, &mut ignored);
    seen.into_iter()
        .filter(|((scope, _), _)| *scope == Scope::default())
        .map(|((_, key), line)| (key, line))
        .collect()
}

/// The `location`s of a screen's `subscreens-item`s.
pub(crate) fn subscreen_locations(root: &MNode) -> Vec<String> {
    let mut out = Vec::new();
    for child in root.child_iter() {
        if child.name() == "subscreens" {
            for item in child.child_iter() {
                if item.name() == "subscreens-item" {
                    if let Some(location) = item.attribute("location").filter(|location| !location.is_empty()) {
                        out.push(location);
                    }
                }
            }
        }
    }
    out
}

/// One screen file for [`across`]: its path, its screen keys and its `subscreens-item` locations, whether it draws its
/// subscreens in itself, and whether it is drawn alone (`standalone="true"`).
pub(crate) struct ScreenKeys<'a> {
    pub path: &'a Path,
    pub keys: &'a [(char, u32)],
    pub subscreens: &'a [String],
    pub draws_subscreens: bool,
    pub standalone: bool,
}

/// Whether a screen draws its subscreens in itself: its widgets hold a `subscreens-active` or `subscreens-panel`.
pub(crate) fn draws_subscreens(root: &MNode) -> bool {
    fn holds(node: &MNode) -> bool {
        node.child_iter().any(|child| {
            let name = child.name();
            name == "subscreens-active" || name == "subscreens-panel" || holds(&child)
        })
    }
    root.child_iter()
        .filter(|child| child.has_name("widgets"))
        .any(|widgets| holds(&widgets))
}

/// Each component's directory by its name, from the paths of its screens (`.../<name>/screen/...`), for `component://` locations.
pub(crate) fn component_dirs<'a>(paths: impl Iterator<Item = &'a Path>) -> BTreeMap<String, PathBuf> {
    let mut components: BTreeMap<String, PathBuf> = BTreeMap::new();
    for path in paths {
        let parts: Vec<_> = path.components().collect();
        if let Some(at) = parts.iter().rposition(|part| part.as_os_str() == "screen") {
            if at > 0 {
                let dir: PathBuf = parts[..at].iter().collect();
                let name = parts[at - 1].as_os_str().to_string_lossy().into_owned();
                components.entry(name).or_insert(dir);
            }
        }
    }
    components
}

/// The keys of each screen that a screen drawn above it on the same page also has: (file index, line, detail).
pub(crate) fn across(files: &[ScreenKeys<'_>]) -> Vec<(usize, u32, String)> {
    let index: BTreeMap<&Path, usize> = files.iter().enumerate().map(|(at, file)| (file.path, at)).collect();
    let components = component_dirs(files.iter().map(|file| file.path));
    // each screen's parents: the screen whose directory holds it, and each screen that names it in a subscreens-item
    let mut parents: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); files.len()];
    for (at, file) in files.iter().enumerate() {
        if let (Some(dir), Some(_)) = (file.path.parent(), file.path.file_name()) {
            if let Some(&parent) = index.get(dir.with_extension("xml").as_path()) {
                if parent != at && files[parent].draws_subscreens && !file.standalone {
                    parents[at].insert(parent);
                }
            }
        }
        for location in file.subscreens {
            let Some(rest) = location.strip_prefix("component://") else {
                continue;
            };
            let Some((name, inner)) = rest.split_once('/') else {
                continue;
            };
            if let Some(&child) = components
                .get(name)
                .and_then(|dir| index.get(dir.join(inner).as_path()))
            {
                if child != at && file.draws_subscreens && !files[child].standalone {
                    parents[child].insert(at);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (at, file) in files.iter().enumerate() {
        if file.keys.is_empty() {
            continue;
        }
        // every screen above this one, nearest first (breadth first), each once
        let mut above = Vec::new();
        let mut queue: std::collections::VecDeque<usize> = parents[at].iter().copied().collect();
        let mut seen = BTreeSet::from([at]);
        while let Some(next) = queue.pop_front() {
            if seen.insert(next) {
                above.push(next);
                queue.extend(parents[next].iter().copied());
            }
        }
        for (key, line) in file.keys {
            if let Some((other, other_line)) = above.iter().find_map(|&up| {
                files[up]
                    .keys
                    .iter()
                    .find(|(own, _)| own == key)
                    .map(|(_, line)| (up, *line))
            }) {
                let name = files[other]
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.push((
                    at,
                    *line,
                    format!(
                        "shortcut=\"{key}\": {name} line {other_line}, a screen above this one on the same page, has the key; in the \
                         browser the first on the page acts (choose another, or one key for one action across the app)"
                    ),
                ));
            }
        }
    }
    out
}

fn walk(
    node: &MNode,
    scope: &Scope,
    in_list: bool,
    seen: &mut BTreeMap<(Scope, char), u32>,
    out: &mut Vec<(u32, String)>,
) {
    for child in node.child_iter() {
        let name = child.name();
        if KEYED.contains(&name.as_str()) {
            if let Some(text) = child.attribute("shortcut") {
                check(&child, &name, &text, scope, in_list, seen, out);
            }
        }
        // a status-bar's keys, one per status it moves to
        if name == "status-bar" {
            if let Some(text) = child.attribute("shortcuts") {
                for pair in moqui_lib::shortcut::pairs(&text) {
                    match pair {
                        Some((status, key)) if key.trim().is_empty() => out.push((
                            child.line(),
                            format!(
                                "<status-bar shortcuts=\"{text}\">: {status} has no key (status:key), so it never acts"
                            ),
                        )),
                        Some((status, key)) => {
                            check(&child, &format!("status-bar {status}"), key, scope, in_list, seen, out)
                        }
                        None => out.push((
                            child.line(),
                            format!("<status-bar shortcuts=\"{text}\">: a pair with no status never acts (status:key)"),
                        )),
                    }
                }
            }
        }
        let mut inner = scope.clone();
        if name == "container-dialog" {
            // each dialog is a scope of its own, one without an id too
            inner = Scope {
                dialog: format!("{}:{}", child.line(), child.attribute("id").unwrap_or_default()),
                menu: String::new(),
            };
        } else if name == "button-menu" {
            inner.menu = format!("{}:{}", child.line(), child.attribute("text").unwrap_or_default());
        }
        walk(&child, &inner, in_list || name == "form-list", seen, out);
    }
}

fn check(
    node: &MNode,
    name: &str,
    text: &str,
    scope: &Scope,
    in_list: bool,
    seen: &mut BTreeMap<(Scope, char), u32>,
    out: &mut Vec<(u32, String)>,
) {
    let line = node.line();
    let Some(key) = moqui_lib::shortcut::parse(text) else {
        out.push((
            line,
            format!("<{name} shortcut=\"{text}\">: a shortcut is one character with no Ctrl or Alt, so it never acts"),
        ));
        return;
    };
    if in_list {
        out.push((
            line,
            format!("<{name} shortcut=\"{key}\"> is in a form-list row, where every row would have it: it is left out"),
        ));
        return;
    }
    if let Some(what) = moqui_lib::shortcut::reserved(key) {
        out.push((
            line,
            format!("<{name} shortcut=\"{key}\"> takes a key the clients keep ({what}): it never acts; choose another"),
        ));
        return;
    }
    match seen.get(&(scope.clone(), key)) {
        Some(first) => out.push((
            line,
            format!("<{name} shortcut=\"{key}\">: line {first} has the key in the same scope, and the first acts"),
        )),
        None => {
            seen.insert((scope.clone(), key), line);
        }
    }
}

#[cfg(test)]
#[path = "shortcut_lint_tests.rs"]
mod tests;
