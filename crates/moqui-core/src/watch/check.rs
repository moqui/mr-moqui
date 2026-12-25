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
//! A check: the request a tab makes to look again at a part of its page that it was told may have changed. It asks what
//! the page asked before, on nobody's behalf but the page's own, so it leaves nothing behind: it runs in the firm read
//! fence, does not keep the web session from going idle, changes nothing in the session (what the session gives once,
//! such as a saved message, is still there for the page it is for), is no page in the user's history, and is not counted
//! as a hit of the user's when the server told the tab to look.

use std::cell::Cell;

use crate::web::WebRequest;

/// The request header that marks a check.
pub const CHECK_HEADER: &str = "X-Moqui-Watch-Check";

thread_local! {
    static CHECKING: Cell<bool> = const { Cell::new(false) };
    static UNCOUNTED: Cell<bool> = const { Cell::new(false) };
}

/// Whether the request on this thread is a check.
pub(crate) fn checking() -> bool {
    CHECKING.with(Cell::get)
}

/// Whether the check on this thread is one the server told the tab to make: it is no hit for the tarpit.
pub(crate) fn uncounted() -> bool {
    UNCOUNTED.with(Cell::get)
}

pub(super) fn set_uncounted() {
    UNCOUNTED.with(|on| on.set(checking()));
}

/// Whether the check on this thread asked for something a check may not do, so what it answers is not the page.
pub(crate) fn refused() -> bool {
    checking() && crate::entity::fence::firm_refused()
}

/// The request on this thread is a check until it is dropped.
#[must_use = "the request is a check only while the guard lives"]
pub(crate) struct Check {
    _primary: super::read::Primary,
    _fence: crate::entity::fence::FenceGuard,
}

/// Begin the check `request` is, when it is marked as one. From before its session is bound.
pub(crate) fn begin(request: &WebRequest) -> Option<Check> {
    request.header(CHECK_HEADER).filter(|mark| !mark.is_empty())?;
    Some(start())
}

/// The request on this thread is a check from here on.
pub(super) fn start() -> Check {
    CHECKING.with(|on| on.set(true));
    Check {
        // a replica may not have the change the tab was told of
        _primary: super::read::primary_only(),
        _fence: crate::entity::fence::enter_firm("a page looking for changes"),
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        CHECKING.with(|on| on.set(false));
        UNCOUNTED.with(|on| on.set(false));
    }
}
