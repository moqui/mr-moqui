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
//! Where the story or the activity is that a reference names by an earlier one ([`moqui_devkit::hemp::story::Present`]),
//! for what Dev AIDE counts: the derived state and the counts of the Overview ([`resolve`] over the sets read), the links
//! that are changed since ([`super::read::Catalog::present`]), and the pins of a change set ([`super::pins`]).

pub(crate) use moqui_devkit::hemp::story::Present;

use crate::overview::HempSet;

/// Every reference of `sets` to a story or an activity of them, made its present one: read so, the derived state, the
/// links changed since and the Overview's counts need not know of earlier references.
pub(crate) fn resolve(sets: &mut [HempSet]) {
    let mut present = Present::default();
    for set in &*sets {
        for story in &set.stories {
            let activities = story.known.iter().map(|(id, was)| (id.as_str(), was.as_str()));
            present.add(&set.component, &story.reference, &story.was, activities);
        }
    }
    if present.is_empty() {
        return;
    }
    for set in sets {
        set.each_reference(&mut |reference| {
            if let Some(now) = present.of(reference) {
                *reference = now.to_string();
            }
        });
    }
}

#[cfg(test)]
#[path = "present_tests.rs"]
mod tests;
