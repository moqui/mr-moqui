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

//! Where the story or the activity is that a reference names by an earlier one (its `was`, plans/archive/Dev-HEMP.md
//! §3.2), as the artifact index resolves it: what is at a reference itself goes before what was there once. A link may
//! keep an earlier reference where a rename could not write its file (an upstream one under the lock) or came by a
//! pull, and it counts as any other.

use std::collections::{HashMap, HashSet};

use moqui_lib::xml_edit::OutlineNode;

use crate::hemp::Reference;

/// The present reference of each earlier one of the stories known ([`Present::add`]), every reference with its component.
#[derive(Debug, Default)]
pub struct Present {
    /// The stories and activities that are there, the deleted ones too: an earlier reference of another is not used.
    there: HashSet<String>,
    now: HashMap<String, String>,
}

impl Present {
    /// Know the story `story` of `component`, its `was` as written, and its activities, the deleted ones too: each its id
    /// and its `was` as written. An earlier reference of two of them is the first's.
    pub fn add<'a>(
        &mut self,
        component: &str,
        story: &str,
        was: &str,
        activities: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) {
        let earlier = |was: &str| -> Vec<Reference> {
            was.split_whitespace()
                .filter_map(Reference::parse)
                .map(|reference| reference.qualified(component))
                .collect()
        };
        let files: Vec<Reference> = earlier(was).into_iter().filter(|file| file.id.is_none()).collect();
        for file in &files {
            self.now.entry(file.to_string()).or_insert_with(|| story.to_string());
        }
        for (id, was) in activities {
            let activity = format!("{story}#{id}");
            for own in earlier(was) {
                self.now.entry(own.to_string()).or_insert_with(|| activity.clone());
            }
            for file in &files {
                self.now
                    .entry(format!("{file}#{id}"))
                    .or_insert_with(|| activity.clone());
            }
            self.there.insert(activity);
        }
        self.there.insert(story.to_string());
    }

    /// Know the story `story` (with its component) of the outline `outline`.
    pub fn add_outline(&mut self, story: &Reference, outline: &OutlineNode) {
        let mut activities = Vec::new();
        let mut left = vec![outline];
        while let Some(node) = left.pop() {
            if node.name == "activity" {
                activities.extend(node.attr("id").map(|id| (id, node.attr("was").unwrap_or_default())));
            }
            // in the order of the file
            left.extend(node.children.iter().rev());
        }
        self.add(
            story.component.as_deref().unwrap_or_default(),
            &story.to_string(),
            outline.attr("was").unwrap_or_default(),
            activities,
        );
    }

    /// Whether no story or activity known has an earlier reference.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.now.is_empty()
    }

    /// Where what `reference` names by an earlier reference is now; `None` when something is at it, or never was.
    #[must_use]
    pub fn of(&self, reference: &str) -> Option<&str> {
        if self.there.contains(reference) {
            return None;
        }
        self.now.get(reference).map(String::as_str)
    }
}

#[cfg(test)]
#[path = "present_tests.rs"]
mod tests;
