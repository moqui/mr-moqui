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

//! What a change set does to each part of an XML file, for its card ([`super::propose::change_card`]): each service,
//! transition, form, field or rule whose own text differs, with what of it does (its attributes, its script, its
//! content), and the parts that came or went. All that differs but comments and white space is in one of them, so a card
//! that names some parts of a file names every one.

use std::collections::HashMap;

use moqui_lib::node::MNode;

/// What became of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Added,
    Removed,
    Changed {
        attributes: bool,
        script: bool,
        content: bool,
    },
}

/// A part of a file that a change set changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Part {
    /// As the artifact index names its kind where it has one (`service`, `form`, `field`); empty for the file itself.
    pub kind: &'static str,
    pub name: String,
    /// The part it is in, its kind and its name; none for one at the top.
    pub parent: Option<(&'static str, String)>,
    pub change: Change,
}

impl Part {
    /// The entity it is, or is in, by its short name.
    pub fn entity(&self) -> Option<String> {
        let own = (self.kind, &self.name);
        let held = self.parent.as_ref().map(|(kind, name)| (*kind, name));
        std::iter::once(own)
            .chain(held)
            .find(|(kind, _)| matches!(*kind, "entity" | "view-entity" | "extend-entity"))
            .map(|(_, name)| short(name))
    }

    /// What the card says of it: `transition save: its script changed`, `− section Notes`; of an entity or a part of one,
    /// which the card names itself, without the entity's name.
    pub fn said(&self) -> String {
        let of = match &self.parent {
            Some((kind, name)) if self.entity().is_none() => format!(" of {kind} {name}"),
            _ => String::new(),
        };
        let Change::Changed {
            attributes,
            script,
            content,
        } = self.change
        else {
            let sign = if self.change == Change::Added { '+' } else { '−' };
            return format!("{sign} {} {}{of}", self.kind, self.name);
        };
        let what: Vec<&str> = [(attributes, "attributes"), (script, "script"), (content, "content")]
            .iter()
            .filter(|(is, _)| *is)
            .map(|(_, what)| *what)
            .collect();
        let what = match what.as_slice() {
            [most @ .., last] if !most.is_empty() => format!("its {} and {last} changed", most.join(", ")),
            _ => format!("its {} changed", what.concat()),
        };
        if self.kind.is_empty() || (self.parent.is_none() && self.entity().is_some()) {
            what
        } else {
            format!("{} {}{of}: {what}", self.kind, self.name)
        }
    }
}

/// The kind of part an element is, and none for one that is content of the part it is in.
fn kind_of(node: &MNode) -> Option<&'static str> {
    // a link and a call have parameters too, which are what they are given
    let declares = |parent: MNode| {
        parent.with_name(|name| {
            matches!(
                name,
                "in-parameters" | "out-parameters" | "parameter" | "screen" | "screen-extend" | "transition"
            )
        })
    };
    if node.has_name("parameter") && !node.parent().is_some_and(declares) {
        return None;
    }
    node.with_name(|name| {
        Some(match name {
            "service" => "service",
            "entity" => "entity",
            "view-entity" => "view-entity",
            "extend-entity" => "extend-entity",
            "field" => "field",
            "parameter" => "parameter",
            "relationship" => "relationship",
            "index" => "index",
            "seca" => "seca",
            "eeca" => "eeca",
            "emeca" => "emeca",
            "giteca" => "giteca",
            "resource" => "resource",
            "id" => "path id",
            "method" => "method",
            "transition" | "transition-include" => "transition",
            "subscreens-item" => "subscreen",
            "form-single" | "form-list" => "form",
            "section" | "section-iterate" | "section-include" => "section",
            "agent-tool" | "agent-tool-include" => "agent-tool",
            "ext-action" => "ext-action",
            "ext-panel" => "ext-panel",
            _ => return None,
        })
    })
}

/// The name of a part, by the attributes that say which one it is.
fn name_of(node: &MNode, kind: &str) -> String {
    let text = |name: &str| node.attribute(name).unwrap_or_default();
    match kind {
        "service" => match text("noun") {
            noun if noun.is_empty() => text("verb"),
            noun => format!("{}#{noun}", text("verb")),
        },
        "entity" | "view-entity" | "extend-entity" => text("entity-name"),
        "method" => text("type"),
        "relationship" => match text("title") {
            title if title.is_empty() => short(&text("related")),
            title => format!("{title}#{}", short(&text("related"))),
        },
        "seca" | "eeca" | "emeca" | "giteca" => {
            let on = ["id", "service", "entity", "rule-name", "repository"].map(text);
            on.into_iter().find(|on| !on.is_empty()).unwrap_or_default()
        }
        _ => text("name"),
    }
}

fn short(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).to_string()
}

/// The elements that run something, by themselves: what they hold is a part's script.
fn is_script(node: &MNode) -> bool {
    node.with_name(|name| {
        matches!(
            name,
            "actions"
                | "pre-actions"
                | "always-actions"
                | "actions-extend"
                | "row-actions"
                | "script"
                | "service-call"
                | "condition"
        )
    })
}

/// A part and its place among those of its kind and name beside it, which tells two of the same name apart.
type Key = (&'static str, String, usize);

/// The parts in `node`, not those in a part of it, in document order.
fn parts_in(node: &MNode) -> Vec<(Key, MNode)> {
    fn gather(node: &MNode, seen: &mut HashMap<(&'static str, String), usize>, found: &mut Vec<(Key, MNode)>) {
        node.for_each_child(|child| match kind_of(child) {
            _ if is_script(child) => {}
            Some(kind) => {
                let name = name_of(child, kind);
                let count = seen.entry((kind, name.clone())).or_default();
                found.push(((kind, name, *count), child.clone()));
                *count += 1;
            }
            None => gather(child, seen, found),
        });
    }
    let mut found = Vec::new();
    gather(node, &mut HashMap::new(), &mut found);
    found
}

/// The text of a part without the parts in it: what it runs, each with the elements it is in, and the rest. A part in it that is on both sides (`both`)
/// stands in the rest by its name alone, so that two in another order show.
#[derive(Default, PartialEq, Eq)]
struct Own {
    script: String,
    rest: String,
}

fn own_of(node: &MNode, both: &[&Key]) -> Own {
    type Seen = HashMap<(&'static str, String), usize>;
    fn walk(node: &MNode, both: &[&Key], at: &str, seen: &mut Seen, own: &mut Own) {
        node.with_text(|text| own.rest.push_str(text.unwrap_or_default().trim()));
        node.for_each_child(|child| {
            if is_script(child) {
                own.script.push_str(at);
                own.script.push_str(&child.write_string());
            } else if let Some(kind) = kind_of(child) {
                let name = name_of(child, kind);
                let count = seen.entry((kind, name.clone())).or_default();
                let key = (kind, name, *count);
                *count += 1;
                if both.contains(&&key) {
                    own.rest.push_str(&format!("<{} {} {}/>", key.0, key.1, key.2));
                }
            } else {
                let mut element = format!("<{}", child.name());
                child.for_each_attribute(|name, value| element.push_str(&format!(" {name}={value:?}")));
                element.push('>');
                own.rest.push_str(&element);
                walk(child, both, &format!("{at}{element}"), seen, own);
                own.rest.push_str("</>");
            }
        });
    }
    let mut own = Own::default();
    walk(node, both, "", &mut HashMap::new(), &mut own);
    own
}

/// The parts of `new` that are not as in `old`, the file itself first; none when either does not parse. A new file is
/// compared with an empty one, and so is a form that a screen extension names first, as the form is there already.
pub(super) fn changed(old: Option<&str>, new: &str) -> Option<Vec<Part>> {
    let new = MNode::parse_text("change", new).ok()?;
    let old = match old {
        Some(old) => MNode::parse_text("change", old).ok()?,
        None => {
            // the attributes of a new file are no news of it
            let empty = MNode::new(new.name());
            empty.copy_attributes_from(&new);
            empty
        }
    };
    let mut found = Vec::new();
    compare(&old, &new, "", String::new(), None, &mut found);
    Some(found)
}

fn compare(
    old: &MNode,
    new: &MNode,
    kind: &'static str,
    name: String,
    parent: Option<(&'static str, String)>,
    found: &mut Vec<Part>,
) {
    let (before, after) = (parts_in(old), parts_in(new));
    let same: HashMap<&Key, &MNode> = before.iter().map(|(key, node)| (key, node)).collect();
    let both: Vec<&Key> = after
        .iter()
        .map(|(key, _)| key)
        .filter(|key| same.contains_key(key))
        .collect();
    let (old_own, new_own) = (own_of(old, &both), own_of(new, &both));
    let attributes = |node: &MNode| {
        let mut all = node.attributes();
        all.sort();
        all
    };
    let change = Change::Changed {
        attributes: attributes(old) != attributes(new) || old.name() != new.name(),
        script: old_own.script != new_own.script,
        content: old_own.rest != new_own.rest,
    };
    let none = Change::Changed {
        attributes: false,
        script: false,
        content: false,
    };
    if change != none {
        found.push(Part {
            kind,
            name: name.clone(),
            parent,
            change,
        });
    }
    let here = (!kind.is_empty()).then_some((kind, name));
    let one = |key: &Key, change: Change| Part {
        kind: key.0,
        name: key.1.clone(),
        parent: here.clone(),
        change,
    };
    for (key, node) in &after {
        match same.get(key) {
            Some(was) => compare(was, node, key.0, key.1.clone(), here.clone(), found),
            None if key.0 == "form" && extension(node) => {
                let empty = MNode::new(node.name());
                empty.copy_attributes_from(node);
                compare(&empty, node, key.0, key.1.clone(), here.clone(), found);
            }
            None => found.push(one(key, Change::Added)),
        }
    }
    let gone = before.iter().filter(|(key, _)| !both.contains(&key));
    found.extend(gone.map(|(key, _)| one(key, Change::Removed)));
}

/// Whether `node` is in a screen extension.
fn extension(node: &MNode) -> bool {
    let mut at = node.parent();
    while let Some(parent) = at {
        if parent.has_name("screen-extend") {
            return true;
        }
        at = parent.parent();
    }
    false
}

#[cfg(test)]
#[path = "card_parts_tests.rs"]
mod tests;
