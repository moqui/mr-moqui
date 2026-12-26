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

//! The links of a HEMP file's text that take a pin ([`super::pin`]), and what a change of the file does with their pins
//! ([`settle`]): a link the change adds gets one, whatever pin it was written with, a link that was there keeps what it
//! had (with none, it gets none: only a person confirms), and a rename renews those that matched. Pure functions of
//! texts: what an activity says now, where it moved, and which pins a rename renews are the caller's ([`Known`]). Dev
//! AIDE's change sets, its agents' proposals and `moqui check --hemp --pin` ([`super::pin_files`]) write pins by them,
//! each in its attribute alone ([`write`], the lossless XML layer).

use moqui_lib::error::Error;
use moqui_lib::xml_edit::{self, Locator, Op, OutlineNode};

use super::pin::{written_pin, PIN};
use super::{actor_id, registry, Reference};

/// A link of a type that takes a pin, in a HEMP file's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinLink {
    /// Its element's path from the root.
    pub path: Vec<usize>,
    /// The 1-based line and column of its element.
    pub line: usize,
    pub column: usize,
    /// The id of the item it is under, `None` for the file's own link.
    pub item: Option<String>,
    /// The kind of that item, or the file's.
    pub from_kind: &'static str,
    /// Its type (`designs`).
    pub name: &'static str,
    /// What it names, with its component.
    pub target: Reference,
    /// Its pin as written.
    pub pin: Option<String>,
    /// It is a record: in a tombstone (kept for Restore), or in a review's round before its last. It gets no pin, and the
    /// one it has is compared with nothing.
    pub record: bool,
}

impl PinLink {
    /// Whether it is from the same item as `other` and of its type.
    fn beside(&self, other: &Self) -> bool {
        self.item == other.item && self.name == other.name
    }
}

/// The links of a HEMP file of `component` that take a pin, from its outline, in file order: the ones the index reads
/// (§3.3), and those of its tombstones, marked as records, as those of a review's earlier rounds are.
#[must_use]
pub fn links_of(outline: &OutlineNode, component: &str) -> Vec<PinLink> {
    let mut found = Vec::new();
    if let Some(file) = registry::file_of_root(&outline.name) {
        let at = At {
            root: file.root,
            component,
            item: None,
            kind: file.kind,
            named: true,
            record: false,
        };
        collect(outline, &at, &mut found);
    }
    found
}

/// Where a walk of a file's elements is: the item it is in.
#[derive(Clone)]
struct At<'a> {
    root: &'static str,
    component: &'a str,
    item: Option<String>,
    kind: &'static str,
    /// The item has an id: one without cannot be named, and the index leaves its links out.
    named: bool,
    record: bool,
}

fn collect(node: &OutlineNode, at: &At<'_>, found: &mut Vec<PinLink>) {
    let last_round = node
        .children
        .iter()
        .rfind(|child| child.name == registry::ROUND)
        .map(|child| &child.path);
    for child in &node.children {
        if child.name == "link" {
            if at.named {
                found.extend(pin_link(child, at));
            }
            continue;
        }
        let Some(item) = registry::item_of_element(at.root, &child.name) else {
            let earlier = child.name == registry::ROUND && last_round != Some(&child.path);
            let inside = At {
                record: at.record || earlier,
                ..at.clone()
            };
            collect(child, &inside, found);
            continue;
        };
        let id = match item.prefix {
            None => child.attr("name").map(actor_id),
            Some(_) => child.attr("id").map(|id| id.trim().to_string()),
        }
        .filter(|id| !id.is_empty());
        let inside = At {
            named: id.is_some(),
            item: id,
            kind: item.kind,
            record: at.record || child.attr("removed") == Some("true"),
            ..at.clone()
        };
        collect(child, &inside, found);
    }
}

fn pin_link(link: &OutlineNode, at: &At<'_>) -> Option<PinLink> {
    let row = registry::link_type(link.attr("type")?.trim(), at.kind).filter(|row| row.pinned)?;
    Some(PinLink {
        path: link.path.clone(),
        line: link.line,
        column: link.column,
        item: at.item.clone(),
        from_kind: at.kind,
        name: row.name,
        target: Reference::parse(link.attr("ref")?)?.qualified(at.component),
        pin: written_pin(link.attr(PIN)).map(str::to_string),
        record: at.record,
    })
}

/// A pin to write: its link's path in the text, and the pin, "" to take off the one it has.
pub type PinAt = (Vec<usize>, String);

/// `text` with `pins` written, each in its link's `pin` attribute alone: the rest stays byte for byte.
///
/// # Errors
///
/// Returns an error when the text does not parse or a path names no element.
pub fn write(text: &str, pins: &[PinAt]) -> Result<String, Error> {
    let ops: Vec<Op> = pins
        .iter()
        .map(|(path, pin)| {
            let (at, name) = (Locator::Path(path.clone()), PIN.to_string());
            if pin.is_empty() {
                Op::RemoveAttribute { at, name }
            } else {
                Op::SetAttribute {
                    at,
                    name,
                    value: pin.clone(),
                }
            }
        })
        .collect();
    Ok(xml_edit::apply(text, &ops)?.text)
}

/// A HEMP file as it was before a change: its component and its text.
#[derive(Clone, Copy, Debug)]
pub struct Before<'a> {
    pub component: &'a str,
    pub text: &'a str,
}

/// What [`settle`] asks of the change a file is part of. Every reference has its component.
pub struct Known<'a> {
    /// Where the item or file a reference named before the change is after it (itself when it did not move).
    pub moved: &'a dyn Fn(&Reference) -> Reference,
    /// Where the activity is that a reference names by an earlier one (its `was`), itself for any other.
    pub present: &'a dyn Fn(&Reference) -> Reference,
    /// Whether the change takes a link to the activity with the pin given out of its item, in this file or another
    /// ([`taken`]): the link that has the pin now is that one.
    pub had: &'a dyn Fn(&Reference, &str) -> bool,
    /// The pin of what the activity says after the change, `None` for one that is not there or removed.
    pub now: &'a dyn Fn(&Reference) -> Option<String>,
    /// The new pin of a link that was there, to the activity (as it is named after the change) and with the pin given,
    /// when the change is a rename that this pin survives: it matched before. `None` leaves the pin.
    pub renewed: &'a dyn Fn(&Reference, &str) -> Option<String>,
}

/// The pins a change of a file of `component` from `before` (`None`: a new file) to `after` writes in the new text:
///
/// - a link the change adds gets the pin of what its activity says after the change, also when it was written with a pin
///   (a line copied from another link has that one's), which is taken off when there is no such activity;
/// - but one that has the pin of a link to the same activity that the change takes from another item or file keeps it:
///   its item only has a new id, is moved, or is in a file written anew under another name, and an activity that changed
///   since is not confirmed by that. One that is copied, the first staying, gets its own;
/// - a link that was there and lost its pin (its item was written anew) has it back;
/// - a link that was there and matched its activity gets the new pin when the change is a rename;
/// - any other link stays as it is: one with no pin gets none, and one that is changed since stays so.
///
/// A link was there when the same item had a link of the same type to the same activity, where that moved to, by its
/// present reference or an earlier one.
///
/// # Errors
///
/// Returns an error when a text does not parse.
pub fn settle(
    before: Option<Before<'_>>,
    after: &str,
    component: &str,
    known: &Known<'_>,
) -> Result<Vec<PinAt>, Error> {
    let links = links_of(&xml_edit::outline(after)?, component);
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let mut earlier = match before {
        Some(before) => links_of(&xml_edit::outline(before.text)?, before.component),
        None => Vec::new(),
    };
    for link in &mut earlier {
        link.target = (known.moved)(&link.target);
    }
    let mut pins = Vec::new();
    for link in links {
        // read only for a link that no earlier one names alike
        let present = |target: &Reference| (known.present)(target) == (known.present)(&link.target);
        // a link written twice is matched twice: each earlier one answers for one
        let prior = earlier
            .iter()
            .position(|prior| prior.beside(&link) && prior.target == link.target)
            .or_else(|| {
                earlier
                    .iter()
                    .position(|prior| prior.beside(&link) && present(&prior.target))
            })
            .map(|at| earlier.swap_remove(at));
        let wanted = match (&link.pin, &prior) {
            (_, None) if link.record => None,
            (None, None) => (known.now)(&link.target),
            (Some(pin), None) if (known.had)(&link.target, pin) => (known.renewed)(&link.target, pin),
            (Some(_), None) => Some((known.now)(&link.target).unwrap_or_default()),
            (pin, Some(prior)) => pin
                .clone()
                .or_else(|| prior.pin.clone())
                .map(|pin| (known.renewed)(&link.target, &pin).unwrap_or(pin)),
        };
        if let Some(wanted) = wanted.filter(|wanted| link.pin.as_ref() != Some(wanted)) {
            pins.push((link.path, wanted));
        }
    }
    Ok(pins)
}

/// The links that a change takes out of their items: those of `before`, a file's links before it (each with its target
/// where that is after the change), of which `after`, the file's links then, has none of the same item and type to the
/// same activity (`same`). One whose item is only a record after the change, a tombstone, is taken out too.
pub fn taken(
    mut before: Vec<PinLink>,
    after: &[PinLink],
    same: &dyn Fn(&Reference, &Reference) -> bool,
) -> Vec<PinLink> {
    for link in after {
        let stays = before.iter().position(|prior| {
            prior.beside(link) && (prior.record || !link.record) && same(&prior.target, &link.target)
        });
        if let Some(at) = stays {
            before.swap_remove(at);
        }
    }
    before
}

#[cfg(test)]
#[path = "pinned_tests.rs"]
mod tests;
