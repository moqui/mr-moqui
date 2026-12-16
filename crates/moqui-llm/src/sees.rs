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

//! How Assist sees screens (docs/ai/Assist.md "Settings"), the preference `ASSIST_SCREENS` of a user: `text`, the default, a
//! text rendering of its own with the `screen` tool; `page`, the page the user has open, with the `page` tool; or `auto`,
//! text, and the page for a screen that has no terminal form.
//!
//! The tool list and the prompt are the same in each, as both tools are always there (`page` in the catalog) and a conversation's
//! prompt is frozen: what the setting changes is a line in the context of the user's next message ([`line`]).

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;

/// The user preference that holds the setting.
pub const PREFERENCE: &str = "ASSIST_SCREENS";
/// The values, the default first.
pub const CHOICES: [&str; 3] = ["text", "page", "auto"];

/// `raw` as a setting to keep: `None` for the default (and for none), which clears it.
///
/// # Errors
///
/// When it is no such value.
pub fn clean(raw: &str) -> Result<Option<&'static str>, String> {
    match raw.trim() {
        "" => Ok(None),
        named => CHOICES
            .iter()
            .position(|choice| *choice == named)
            .map(|at| (at > 0).then(|| CHOICES[at]))
            .ok_or_else(|| format!("How Assist sees screens is {}.", CHOICES.join(", "))),
    }
}

/// The user's setting, the default when it is none, or cannot be read (logged).
#[must_use]
pub fn of(user_id: &str) -> &'static str {
    let stored = match moqui_core::user::get_preference_for(PREFERENCE, Some(user_id)) {
        Ok(stored) => stored.unwrap_or_default(),
        Err(error) => {
            tracing::error!("the preference {PREFERENCE} of {user_id} could not be read: {error}");
            String::new()
        }
    };
    clean(&stored).ok().flatten().unwrap_or(CHOICES[0])
}

/// What the context of a message from the page at `path` says of it, for a tab that answers for its page; none with the
/// default, or where Automatic has no need of the page.
#[must_use]
pub fn line(factory: &Arc<ExecutionContextFactory>, user_id: &str, path: Option<&str>) -> Option<&'static str> {
    match of(user_id) {
        "page" => Some(
            "the user's setting: read and work their own page (page, by run_tool) first; screen for what writes and for other \
             screens",
        ),
        "auto" if path.is_some_and(|path| !has_text(factory, path)) => {
            Some("this page has no text rendering: read and work it with page (by run_tool), not screen")
        }
        _ => None,
    }
}

/// Whether the screen at `path` says it renders in the terminal, which is what the `screen` tool shows. A path that does not
/// read as a screen's counts as one that does, as the `screen` tool says what is wrong with it.
fn has_text(factory: &Arc<ExecutionContextFactory>, path: &str) -> bool {
    let bare = path.split(['?', '#']).next().unwrap_or(path);
    moqui_core::screen::allows_render_mode(factory, &crate::screen::root_screen(factory), bare, "tui").unwrap_or(true)
}
