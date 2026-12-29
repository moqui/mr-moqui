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

//! HEMP, a component's requirements and designs as files under its `hemp/` directory (plans/archive/Dev-HEMP.md §3).
//! This module is the contract the index, the check, the trace and Dev AIDE's HEMP services share: the file and item
//! kinds and their ids ([`registry::FILES`], [`registry::ITEMS`], §3.2), the link registry ([`registry::LINKS`], §3.3,
//! H29), and the one form of reference ([`Reference`], §3.1, H27). The schema is `mr-hemp.xsd`. The trace over the
//! index's HEMP links is [`trace`] (§3.5), and the check of links, tags, ids and loops [`check`] (§3.5, §8). What an
//! activity says and its pin on the links made from it are [`pin`], the pins of a file's text [`pinned`], and those of
//! the files of the sets loaded, for the command line, [`pin_files`]. The reader of process stories is [`story`]. What
//! looks like a secret in a deployment plan is [`secret`].

pub mod check;
pub mod owner;
pub mod pin;
pub mod pin_files;
pub mod pinned;
pub mod registry;
pub mod secret;
pub mod story;
pub mod trace;
pub mod trace_text;

use std::fmt;

/// The directory of a component that holds its HEMP set.
pub const HEMP_DIR: &str = "hemp";

/// The scheme of a link to a HEMP item on a board, and of a tag in code (`hemp: my-site:outline/Pack#e3m9`).
pub const HEMP_SCHEME: &str = "hemp";

/// The scheme of a link to an implementation artifact on a board (`artifact:entity:mantle.order.OrderHeader`).
pub const ARTIFACT_SCHEME: &str = "artifact";

/// The prefix of every HEMP reference type in the artifact index (`hemp-designs`).
pub const REF_TYPE_PREFIX: &str = "hemp-";

/// A reference to a HEMP file or item (§3.1): `<component>:<dir>/<Name>#<id>`, the component left out only inside a
/// `hemp/*.xml` file for an item of the same component. `path` is the path under `hemp/` without `.xml`
/// (`story/FulfilOrder`, or `actors` for a single file).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Reference {
    pub component: Option<String>,
    pub path: String,
    pub id: Option<String>,
}

impl Reference {
    /// Parses a reference, with or without its component and id. `None` for an empty path, a path with an empty
    /// segment or a `.`/`..` segment, or an empty id after `#`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (component, rest) = match text.split_once(':') {
            Some((component, rest)) => (Some(component), rest),
            None => (None, text),
        };
        if let Some(component) = component {
            if component.is_empty() || component.contains('/') || component.contains('#') {
                return None;
            }
        }
        let (path, id) = match rest.split_once('#') {
            Some((path, id)) => (path, Some(id)),
            None => (rest, None),
        };
        if path.is_empty()
            || path
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        {
            return None;
        }
        if let Some(id) = id {
            if id.is_empty() || id.contains(['#', '/', ':']) {
                return None;
            }
        }
        Some(Self {
            component: component.map(str::to_string),
            path: path.trim_end_matches(".xml").to_string(),
            id: id.map(str::to_string),
        })
    }

    /// The reference with its component, `component` filling in one left out.
    pub fn qualified(&self, component: &str) -> Self {
        Self {
            component: Some(self.component.clone().unwrap_or_else(|| component.to_string())),
            ..self.clone()
        }
    }

    /// The reference to the file the item is in.
    pub fn file(&self) -> Self {
        Self {
            id: None,
            ..self.clone()
        }
    }

    /// The directory under `hemp/` (`story`), or `None` for one of the single files.
    pub fn dir(&self) -> Option<&str> {
        self.path.split_once('/').map(|(dir, _)| dir)
    }

    /// The file's name without its directory (`FulfilOrder`, `actors`).
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The artifact index id of the item: the reference, with its component, behind its kind
    /// (`activity:my-site:story/FulfilOrder#a7k2`).
    pub fn index_id(&self, kind: &str, component: &str) -> String {
        format!("{kind}:{}", self.qualified(component))
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(component) = &self.component {
            write!(f, "{component}:")?;
        }
        f.write_str(&self.path)?;
        if let Some(id) = &self.id {
            write!(f, "#{id}")?;
        }
        Ok(())
    }
}

/// The id of an actor: its name without whitespace (`Business Analyst` is `BusinessAnalyst`), as a story's file name
/// is its title's.
pub fn actor_id(name: &str) -> String {
    name.split_whitespace().collect()
}

/// Whether `id` has the form of an item id of the kind whose letter is `prefix`: the letter and four lowercase letters
/// or digits.
pub fn is_item_id(id: &str, prefix: char) -> bool {
    let mut chars = id.chars();
    chars.next() == Some(prefix) && id.len() == 5 && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// The references a tag names (§3.4): the text of a comment that is `hemp:` and one or more references separated by
/// whitespace or commas, each with its component. `None` when the comment is not a tag; a tag's reference written
/// without its component is left out, since outside a `hemp/` file it is always written.
pub fn tag_references(comment: &str) -> Option<Vec<Reference>> {
    let rest = comment.trim().strip_prefix("hemp:")?;
    let refs: Vec<Reference> = rest
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .filter_map(Reference::parse)
        .filter(|reference| reference.component.is_some())
        .collect();
    Some(refs)
}

#[cfg(test)]
#[path = "hemp_tests.rs"]
mod tests;
