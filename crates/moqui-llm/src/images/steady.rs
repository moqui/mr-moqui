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
//! An image a model was shown goes to it with the same bytes in every later call of its conversation. A provider binds
//! the reasoning a model gives back to everything before it, so other bytes (another size, the line of a model that no
//! longer sees, a file that is gone) with that reasoning still sent would be refused.
//!
//! So each reply keeps the [`form`] its request's images had, with its model's reasoning ([`crate::window`], the
//! message's `imageForm`). Before a call, [`settle`] compares: when an administrator changed the model's side or its
//! `vision` verdict, the images go in the new form, and the reasoning made with the old one is stripped, as a
//! compaction strips what follows a change. An image whose file is gone for good is marked lost the same way, once. The
//! form is with the reply, so each node sees it, and a fallback model has its own.

use serde_json::Value as Json;

use super::send::Key;
use super::{side_of, Gone};
use crate::provider::{Message, Role};
use crate::registry::Target;
use crate::window::History;

/// The metadata of an assistant message that has the form its request's images had.
pub const FORM: &str = "imageForm";

/// How `target` is sent images now: the long side, or that it is sent none.
pub fn form(target: &Target) -> String {
    if target.sees_images() {
        side_of(target.model.behavior.image_max_side).to_string()
    } else {
        "unseen".to_string()
    }
}

/// Whether `messages` have an image still sent.
pub fn has_images(messages: &[Message]) -> bool {
    messages
        .iter()
        .flat_map(|message| &message.images)
        .any(|image| image.gone.is_none())
}

/// Make ready the images of `history` for a call to `target`, where the files of `lost` are gone: those are marked so,
/// with the reasoning after the first of them left out, and so is the reasoning `target` made when its images had
/// another form. Out: whether anything changed, to be stored ([`crate::window::persist`]) before the call.
pub fn settle(history: &mut History, target: &Target, lost: &[Key]) -> bool {
    let mut any = false;
    for entry in &mut history.entries {
        for image in &mut entry.message.images {
            if image.gone.is_none() && lost.contains(&image.key()) {
                image.gone = Some(Gone::Lost);
                entry.dirty = true;
                any = true;
            }
        }
    }
    if any {
        crate::window::strip_reasoning_after_change(history);
    }
    let now = form(target);
    let mut image_before = false;
    let mut changed = false;
    for entry in history.entries.iter_mut().filter(|entry| !entry.compacted) {
        image_before = image_before || entry.message.images.iter().any(|image| image.gone.is_none());
        let bound = entry.message.role == Role::Assistant
            && !entry.reasoning_stripped
            && entry.message.replay.as_ref().is_some_and(|bag| bag.is_for(target));
        if !image_before || !bound {
            continue;
        }
        changed = changed || entry.metadata.get(FORM).and_then(Json::as_str) != Some(now.as_str());
        if changed {
            entry.reasoning_stripped = true;
            entry.dirty = true;
            any = true;
        }
    }
    any
}
