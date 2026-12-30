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

//! The looks that cost a browser more the deeper they are in each other, and the plain form of an element that is too deep in them.
//!
//! A browser lays out a box of its own kind (a table, one that floats) more than once for each that it is in, so some twenty deep are
//! more work than any page: in all [`MOST_BOXES`] stay. So it is with text that is turned about, and with first lines and first letters, of
//! which none is within another's. What is deeper is still there, as a block or as plain text.
//!
//! What has such a look is said by the page itself and by its style sheets, those that it takes in too; so [`Looks`] of the sheets go
//! with a page that is cleaned.

use serde::{Deserialize, Serialize};

use super::selectors::{split, Index, WITHIN};
use super::tree::{Attr, Element, Space, Tree, What};
use super::Fault;

/// The boxes that are neither block nor inline, and the changes of direction, that are in each other.
pub(super) const MOST_BOXES: u32 = 8;
pub(super) const MOST_TURNED: u32 = 20;
/// The looks at a selector for an element.
const MOST_LOOKS: u64 = 5_000_000;

const PLAIN_BOX: &str =
    "display:block!important;float:none!important;position:static!important;overflow:visible!important;";
const PLAIN_TEXT: &str = "direction:inherit!important;unicode-bidi:normal!important;";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum Look {
    /// A box that is neither block nor inline: a table, one that floats or is placed, one that scrolls.
    Box,
    /// Text that is turned about.
    Turned,
    /// A first line or a first letter.
    First,
    /// A line in dashes, each of which is drawn by itself; it is so for all that is within.
    Dashed,
}

/// The selectors of the rules that give each look.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Looks(Vec<(Look, String)>);

impl Looks {
    /// A rule was written.
    pub(super) fn rule(&mut self, head: &str, block: &str) {
        let lower = head.to_ascii_lowercase();
        if lower.contains(":first-l")
            && split(&lower, b',')
                .iter()
                .any(|one| one.ends_with(":first-line") || one.ends_with(":first-letter"))
        {
            self.0.push((Look::First, head.to_string()));
        }
        self.0
            .extend(looks_of(block).into_iter().map(|look| (look, head.to_string())));
    }

    /// Those of `other` too, each once.
    pub(super) fn add(&mut self, other: Self) {
        self.0.extend(other.0);
        self.0.sort_unstable();
        self.0.dedup();
    }

    /// Give each element of `tree` that is too deep in others its plain form. Answers which nodes have their lines in dashes.
    ///
    /// # Errors
    ///
    /// [`Fault::TooComplicated`]: there are too many rules for so many elements.
    pub(super) fn settle(&self, tree: &mut Tree, ids: &[usize]) -> Result<Vec<bool>, Fault> {
        let mut index = Index::default();
        for (look, head) in &self.0 {
            index.add(head, look);
        }
        let mut room = MOST_LOOKS;
        let mut within = vec![Within::default(); tree.nodes.len()];
        for id in ids {
            let parent = tree.nodes[*id].parent.unwrap_or_default();
            let mut is_in = within[parent];
            let Some(element) = tree.element(*id) else {
                within[*id] = is_in;
                continue;
            };
            let mut looks = index.of(tree, *id, &mut room).ok_or(Fault::TooComplicated)?;
            looks.extend(element.attr("style").map(looks_of).unwrap_or_default());
            let is_part = is_part(element);
            let is_box = looks.contains(&Look::Box) || is_box(element) || (is_part && !is_in.table);
            let is_turned = looks.contains(&Look::Turned)
                || element.attr("dir").is_some()
                || matches!(element.name.as_str(), "bdi" | "bdo");
            let is_first = looks.contains(&Look::First);
            is_in.table = is_part || is_box;
            let mut plain = String::new();
            if is_box && is_in.boxes >= MOST_BOXES {
                plain.push_str(PLAIN_BOX);
                is_in.table = false;
            } else if is_box {
                is_in.boxes += 1;
            }
            if is_turned && is_in.turned >= MOST_TURNED {
                plain.push_str(PLAIN_TEXT);
            } else if is_turned {
                is_in.turned += 1;
            }
            let dashes = element.attr("stroke-dasharray");
            is_in.dashed |= looks.contains(&Look::Dashed) || dashes.is_some_and(|dashes| dashes.trim() != "none");
            let marks = is_first && is_in.first;
            is_in.first |= is_first;
            within[*id] = is_in;
            if let What::Element(element) = &mut tree.nodes[*id].what {
                if !plain.is_empty() {
                    style(element, &plain);
                }
                if marks && element.attr(WITHIN).is_none() {
                    element.attrs.push(own(WITHIN, String::new()));
                }
            }
        }
        Ok(within.into_iter().map(|within| within.dashed).collect())
    }
}

/// What an element is in.
#[derive(Clone, Copy, Debug, Default)]
struct Within {
    boxes: u32,
    turned: u32,
    first: bool,
    dashed: bool,
    /// Whether the parent is a table or a part of one: its own parts are then no boxes of their own.
    table: bool,
}

fn is_box(element: &Element) -> bool {
    match element.space {
        Space::Html => matches!(element.name.as_str(), "table" | "ruby" | "fieldset"),
        // the outermost
        Space::Svg => element.name == "svg",
        Space::Math => element.name == "math",
        _ => false,
    }
}

fn is_part(element: &Element) -> bool {
    let is_one = |name: &str| {
        matches!(
            name,
            "caption"
                | "col"
                | "colgroup"
                | "rb"
                | "rp"
                | "rt"
                | "rtc"
                | "tbody"
                | "td"
                | "tfoot"
                | "th"
                | "thead"
                | "tr"
        )
    };
    element.space == Space::Html && is_one(&element.name)
}

/// The looks that the declarations of `block` give.
fn looks_of(block: &str) -> Vec<Look> {
    let mut looks = Vec::new();
    for declaration in split(block, b';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.to_ascii_lowercase();
        let has = |words: &[&str]| {
            let mut own = value.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
            own.any(|word| words.contains(&word))
        };
        let look = match property.as_str() {
            "display" if !has(&["block", "inline", "list-item", "none"]) => Look::Box,
            "float" if !has(&["none"]) => Look::Box,
            "position" if has(&["absolute", "fixed"]) => Look::Box,
            "overflow" | "overflow-x" | "overflow-y" if has(&["auto", "scroll"]) => Look::Box,
            "direction" | "unicode-bidi" => Look::Turned,
            "stroke-dasharray" if !has(&["none"]) => Look::Dashed,
            _ => continue,
        };
        if !looks.contains(&look) {
            looks.push(look);
        }
    }
    looks
}

fn own(name: &str, value: String) -> Attr {
    Attr {
        space: Space::None,
        name: name.to_string(),
        value,
    }
}

/// Say `declarations` last in the element's own style, so that they count before any other.
pub(super) fn style(element: &mut Element, declarations: &str) {
    match element
        .attrs
        .iter_mut()
        .find(|attr| attr.space == Space::None && attr.name == "style")
    {
        Some(style) => style.value = format!("{};{declarations}", style.value.trim_end_matches(';')),
        None => element.attrs.push(own("style", declarations.to_string())),
    }
}
