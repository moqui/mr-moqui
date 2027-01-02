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

//! A picture of a page as its user (docs/ai/Assist.md, "Screenshots"): what the `page` tool asks for
//! ([`crate::tools::page`]) and the [`PagePictures`] provider the host installs, which opens the page in a Chromium of the
//! server's, signed in as the user by a key good once, under the read fence. The provider hides what may not go to AI
//! before it takes the picture, and gives none when it could not tell.

use std::sync::Arc;

use moqui_lib::sync::{Abort, InstallSlot};
use serde_json::Value as Json;

use crate::browser::BrowserSize;

/// One way to look at a page: a window, in light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub size: BrowserSize,
    pub dark: bool,
}

/// A page to picture.
#[derive(Clone, Debug)]
pub struct PageRequest {
    /// Whose page: the browser is signed in as them and no one else.
    pub user_id: String,
    /// A screen path and its query (`/apps/…?…`), checked already as one the user lets agents see.
    pub path: String,
    pub size: BrowserSize,
    /// The long side of the picture at most, in pixels.
    pub side: u32,
    /// What the user's tab said of their page: `{dark, locale, timeZone, right, scroll, dialogs, forms, target}`
    /// (`moqui-host`'s `browser_worker/picture.rs` reads it).
    pub view: Json,
    /// The page from its top to its end, once in each of these, in place of one picture as `size` and `view` say.
    pub looks: Vec<Look>,
    /// The conf's `redact-keys`, for [`secret_spans`] where the conf is not.
    pub redact_keys: Vec<String>,
    /// Ends it at once when the user pressed Stop.
    pub stop: Abort,
}

/// The picture, and what it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PagePicture {
    /// A PNG.
    pub bytes: Vec<u8>,
    /// Those of the other looks asked for ([`PageRequest::looks`]), in their order.
    pub more: Vec<Vec<u8>>,
    pub path: String,
    pub title: String,
    /// The screens loaded in what it shows, beside the page's own; an empty one is not known.
    pub screens: Vec<String>,
    /// What its gray blocks are.
    pub left: Vec<String>,
    /// The fields with the user's unsaved input put back, and what could not be.
    pub fields: Vec<String>,
    pub missing: Vec<String>,
    /// The element asked for is on the page.
    pub found: bool,
}

/// Why there is no picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PictureError {
    /// The page is kept from agents.
    Kept(String),
    /// What may be shown of it could not be told.
    Unproved(String),
    /// This server has no browser for it.
    NoBrowser(String),
    /// Others are being taken.
    Busy,
    /// The server's browser did not get to the page as the user.
    Unopened(String),
    /// The user pressed Stop.
    Stopped,
    Failed(String),
}

/// A page's text as its outline gives it to an agent, with the secrets it names or shows replaced.
#[must_use]
pub fn as_read(text: &str, redact_keys: &[String]) -> String {
    crate::tools::title::without_secrets(text, redact_keys)
}

/// The parts of a page's text that hold a secret, by the one rule for what a page shows (`without_secrets`, which the
/// outline of a page goes through): from and to, in UTF-16 units as the page counts. None exactly when the rule changes
/// nothing in the text, and also where a line ends with a secret's name and a colon and the next has its value, whatever that
/// is (`Token:` over it).
#[must_use]
pub fn secret_spans(text: &str, redact_keys: &[String]) -> Vec<(usize, usize)> {
    let clean = |line: &str| as_read(line, redact_keys);
    let units = |text: &str| text.encode_utf16().count();
    let mut spans = Vec::new();
    let (mut at, mut named) = (0, false);
    let mut labels = crate::tools::title::Labels::new(redact_keys);
    for line in text.split('\n') {
        let length = units(line);
        let cleaned = labels.clean(&crate::usage::redact(line, redact_keys));
        if cleaned != line {
            // from the first character that the rule changes to the last
            let ahead = |(one, other): &(char, char)| one == other;
            let same = line.chars().zip(cleaned.chars()).take_while(ahead).count();
            let after = line.chars().rev().zip(cleaned.chars().rev()).take_while(ahead).count();
            let count = line.chars().count();
            let (from, to) = if same + after < count {
                (same, count - after)
            } else {
                // the marker's own characters at an end of the value: what is around it too
                (
                    same.min(count - after).saturating_sub(1),
                    (same.max(count - after) + 1).min(count),
                )
            };
            let unit = |chars: usize| line.chars().take(chars).map(char::len_utf16).sum::<usize>();
            spans.push((at + unit(from), at + unit(to)));
        }
        let shown = line.trim();
        if !shown.is_empty() {
            if named && cleaned == line && !shown.starts_with(crate::usage::REDACTED) {
                spans.push((at, at + length));
            }
            let probe = format!("{} probe", line.trim_end());
            named = cleaned == line && clean(&probe) != probe;
        }
        at += length + 1;
    }
    spans
}

/// The server's browser for pictures of pages (the host's `presenter/picture.rs`).
pub trait PagePictures: Send + Sync {
    /// Take the picture; blocks until it is there, for less than a minute.
    ///
    /// # Errors
    ///
    /// [`PictureError`]. The browser and its sign-in are gone then, as after a picture.
    fn take(&self, request: &PageRequest) -> Result<PagePicture, PictureError>;
}

static PICTURES: InstallSlot<dyn PagePictures> = InstallSlot::new();

/// Use `pictures` for the `page` tool in this process.
pub fn install_page_pictures(pictures: Arc<dyn PagePictures>) {
    PICTURES.install(pictures);
}

/// Remove the installed provider.
pub fn clear_page_pictures() {
    PICTURES.clear();
}

/// The installed provider.
pub fn pictures() -> Option<Arc<dyn PagePictures>> {
    PICTURES.get()
}

#[cfg(test)]
#[path = "picture_tests.rs"]
mod tests;
