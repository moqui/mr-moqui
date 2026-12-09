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

//! The screen action keys of `moqui lint --screens` (plans/MR-Upgrade-Framework.md F2): a `shortcut` on a `link`, a
//! `container-dialog`, a `dynamic-dialog` or a `submit`, or a key of a `status-bar`'s `shortcuts`, that never acts. It
//! is not one character, it takes a key the clients keep ([`moqui_lib::shortcut::RESERVED`]), it is in a form-list row,
//! where it is left out, or an earlier element of the same scope (the screen, a dialog, a button menu) has the key.

use std::collections::BTreeMap;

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
