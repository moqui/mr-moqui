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

//! What a session keeps of a request for a later one: the parameters of the page to come back to, those of a failed form,
//! those a response saves, and the messages of an answer that redirects. A session stays in memory, and in its row, for the
//! whole idle time, and one is made for anybody who sends a request, so each of these has a limit. None holds a secret:
//! the row is not encrypted, and what is kept can come back in a URL.

use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};

/// The page to come back to: its path and parameters together, as they go back in a URL. Past it the path is kept alone.
pub(super) const PAGE: usize = 8 << 10;

/// The messages a session holds for its next page, and one of them, which is cut.
const MESSAGES: usize = 64 << 10;
const MESSAGE: usize = 8 << 10;

/// What each kept text counts beside its own length.
const EACH: usize = 64;

/// The most bytes of one parameter, and of all a session keeps at once.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    value: usize,
    all: usize,
}

/// The largest value that every session keeps, also one nobody is signed in to.
pub(crate) const VALUE: usize = 16 << 10;

impl Room {
    /// The parameters kept for a user's session, or for one nobody is signed in to.
    pub(super) fn of(signed_in: bool) -> Self {
        if signed_in {
            Self {
                value: 512 << 10,
                all: 1 << 20,
            }
        } else {
            Self {
                value: VALUE,
                all: 64 << 10,
            }
        }
    }
}

/// Whether the parameter `name` may be kept: not one that names a secret, nor the body as it came, which holds every field
/// again. The answer to a form leaves the same out. A statement typed at the SQL page is on the list of what logs leave out
/// and is no secret of its own: the page shows a failed one again.
pub(crate) fn keeps(name: &str) -> bool {
    name.eq_ignore_ascii_case("sql") || !(name.starts_with("_requestBody") || crate::context::secret_parameter(name))
}

/// The text of `value` as a session keeps it: a plain value's or a list of them. Not a map's, whose fields could have the
/// name of a secret, nor an upload.
fn text_of(value: &Value) -> Option<String> {
    let plain = |value: &Value| !matches!(value, Value::Map(_) | Value::List(_) | Value::Object(_));
    let kept = match value {
        Value::List(items) => items.iter().all(plain),
        value => plain(value),
    };
    kept.then(|| to_plain_string(value))
}

/// Those of `given` a session keeps beside the parameters it `has` ([`Room`]). What is too large is left out and named in
/// the log.
pub(super) fn parameters(
    has: &BTreeMap<String, String>,
    given: impl IntoIterator<Item = (String, Value)>,
    room: Room,
    what: &str,
) -> BTreeMap<String, String> {
    let weight = |name: &str, text: &str| name.len() + text.len() + EACH;
    let mut used: usize = has.iter().map(|(name, text)| weight(name, text)).sum();
    let mut kept = BTreeMap::new();
    let mut left_out = Vec::new();
    for (name, value) in given {
        if !keeps(&name) {
            continue;
        }
        let Some(text) = text_of(&value) else {
            continue;
        };
        let size = weight(&name, &text);
        if text.len() > room.value || used + size > room.all {
            if left_out.len() < 10 {
                left_out.push(moqui_lib::geo::truncated(&name, 80).to_string());
            }
            continue;
        }
        used += size;
        kept.insert(name, text);
    }
    if !left_out.is_empty() {
        tracing::info!(parameters = ?left_out, "Not kept in the session, too large: {what}");
    }
    kept
}

/// Whether the page at `path` with `parameters` has room as the one to come back to.
pub(super) fn page_fits(path: &str, parameters: &BTreeMap<String, String>) -> bool {
    let size: usize = parameters.iter().map(|(name, text)| name.len() + text.len() + 2).sum();
    path.len() + size <= PAGE
}

/// The room a session has for messages: each one is cut to [`MESSAGE`], and past [`MESSAGES`] the rest is left out.
pub(super) struct Messages {
    used: usize,
    left_out: usize,
}

impl Messages {
    /// With the texts a session has.
    pub(super) fn beside<'a>(has: impl Iterator<Item = &'a str>) -> Self {
        Self {
            used: has.map(|text| text.len() + EACH).sum(),
            left_out: 0,
        }
    }

    /// `text` as it is kept, None when there is no room for it.
    pub(super) fn take(&mut self, text: &str) -> Option<String> {
        let text = moqui_lib::geo::truncated(text, MESSAGE);
        let size = text.len() + EACH;
        if self.used + size > MESSAGES {
            self.left_out += 1;
            return None;
        }
        self.used += size;
        Some(text.to_string())
    }
}

impl Drop for Messages {
    fn drop(&mut self) {
        if self.left_out > 0 {
            tracing::info!(
                "{} messages not kept in the session for its next page: it has no room",
                self.left_out
            );
        }
    }
}
