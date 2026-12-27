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

//! What an activity says, and its pin (plans/archive/Dev-HEMP.md §3.3): a short hash that a link to the activity
//! carries (`pin="1a2b3c4d"`), made when the link was made or last confirmed. When the activity says something else
//! now, the link is "changed since": a mark beside the derived state, which it never changes. A link with no pin is not
//! reported.
//!
//! This is the one place the hash is made ([`Said::pin`]) and compared ([`is_changed`]): the index keeps it with each
//! activity ([`crate::index::hemp::pin_of`]) and the pin of each link as written ([`crate::index::RefRow::pin`]), and
//! the check, the trace, the command and Dev AIDE read those. Which link types take a pin is their registry row's
//! `pinned` ([`super::registry::LinkType`]). The links of a file's text and their pins are [`super::pinned`].

use moqui_lib::node::MNode;
use moqui_lib::xml_edit::OutlineNode;
use sha2::{Digest, Sha256};

/// The hex digits of a pin.
pub const PIN_LENGTH: usize = 8;

/// The attribute of a `<link>` that has its pin.
pub const PIN: &str = "pin";

/// What the index keeps in place of the pin of a link that is a record, whether it has one or not: one of a review's
/// earlier round ([`super::registry::ROUND`]). It is compared with nothing.
pub const RECORD: &str = "-";

/// What an activity says: its actors, its condition and its action, as its sentence shows them. Its `detail`, phase,
/// period, notes and place in the story are not in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// The actors' ids in their order, without their component.
    pub actors: Vec<String>,
    /// The condition with its white space made single spaces, without the `,` or `.` it ends with.
    pub condition: String,
    /// The action with its white space made single spaces, without the `.` it ends with.
    pub action: String,
}

/// `text` with its white space made single spaces, without the `ends` it ends with.
fn plain(text: &str, ends: &[char]) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.trim_end_matches(ends).trim_end().to_string()
}

impl Said {
    /// What an activity of the attribute `actors` and the texts `condition` and `action` says.
    #[must_use]
    pub fn new(actors: &str, condition: &str, action: &str) -> Self {
        Self {
            actors: actors
                .split_whitespace()
                .map(|actor| actor.rsplit(':').next().unwrap_or(actor).to_string())
                .collect(),
            condition: plain(condition, &[',', '.']),
            action: plain(action, &['.']),
        }
    }

    /// What the `<activity>` `node` says.
    #[must_use]
    pub fn of(node: &MNode) -> Self {
        let text = |name: &str| {
            node.first_named(name)
                .and_then(|child| child.text())
                .unwrap_or_default()
        };
        Self::new(
            &node.attribute("actors").unwrap_or_default(),
            &text("condition"),
            &text("action"),
        )
    }

    /// What the `<activity>` `node` of a text's outline says.
    #[must_use]
    pub fn of_outline(node: &OutlineNode) -> Self {
        let text = |name: &str| {
            node.children
                .iter()
                .find(|child| child.name == name)
                .and_then(|child| child.text.as_deref())
                .unwrap_or_default()
        };
        Self::new(
            node.attr("actors").unwrap_or_default(),
            text("condition"),
            text("action"),
        )
    }

    /// The activity as Coarchy reads it: "When all items are picked, Packer packs the shipment." (§3); empty when it
    /// says nothing.
    #[must_use]
    pub fn sentence(&self) -> String {
        let actors = match self.actors.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        let mut sentence = String::new();
        if !self.condition.is_empty() {
            sentence.push_str(&self.condition);
            sentence.push_str(", ");
        }
        sentence.push_str(&actors);
        if !self.action.is_empty() {
            if !actors.is_empty() {
                sentence.push(' ');
            }
            sentence.push_str(&self.action);
        }
        let sentence = sentence.trim();
        if sentence.is_empty() {
            String::new()
        } else {
            format!("{sentence}.")
        }
    }

    /// The pin of what it says: the first [`PIN_LENGTH`] hex digits of the SHA-256 of its actors, condition and action,
    /// each on a line of its own. No field has a line break, so a word that moves from one to another changes it.
    #[must_use]
    pub fn pin(&self) -> String {
        let said = format!("{}\n{}\n{}", self.actors.join(" "), self.condition, self.action);
        let mut pin: String = Sha256::digest(said.as_bytes())
            .iter()
            .take(PIN_LENGTH.div_ceil(2))
            .map(|byte| format!("{byte:02x}"))
            .collect();
        pin.truncate(PIN_LENGTH);
        pin
    }
}

/// The pin `written` on a link, `None` for one not there or empty.
#[must_use]
pub fn written_pin(written: Option<&str>) -> Option<&str> {
    written.map(str::trim).filter(|pin| !pin.is_empty())
}

/// Whether a link pinned `written` (`None`: it has no pin) to an activity whose pin is `now` (`None`: it is not there,
/// or removed) is changed since: only when both are known and differ, and the link is no [`RECORD`].
#[must_use]
pub fn is_changed(written: Option<&str>, now: Option<&str>) -> bool {
    matches!((written_pin(written), now), (Some(written), Some(now)) if written != now && written != RECORD)
}

#[cfg(test)]
#[path = "pin_tests.rs"]
mod tests;
