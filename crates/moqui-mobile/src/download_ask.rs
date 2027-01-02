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

//! Whether a page's download is the person's (docs/ui/Mobile-Client.md, Downloads). One that follows their tap is saved
//! with no question; one tap allows one download. Any other is asked about first, by the app's own dialog, one question
//! at a time: a second waits for the first's answer, and after a no the page's others are refused, and those of the pages
//! of its server that load after it with no tap of the person's, for five minutes ([`NO_HOLDS`]).
//!
//! Another app's own link (`commands::open_external`) goes by the same rule and has its own question and its own no; one
//! question of either is open at a time. A location share extended in the page takes a tap too, with no question here.
//!
//! The tap is the native code's word (`MainActivity.dispatchTouchEvent`), never the page's: a page's script can call the
//! commands itself with any argument.

// Asked on Android only; the rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long after a tap a download still follows it: a page may fetch what it saves first (a CSV export).
const TAP: Duration = Duration::from_secs(10);

/// The taps that allowed a download which are remembered: more than the downloads under way at once.
const USED: usize = 64;

/// How long a no holds with no tap: a page cannot ask again and again, and a person whose taps the phone does not tell (a
/// screen reader) is asked anew.
const NO_HOLDS: Duration = Duration::from_secs(5 * 60);

/// What a page does that is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Download,
    /// Opens another app's own link.
    Link,
}

/// The person's answer to the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Yes,
    No,
    /// It could not be asked: the app is not in front.
    NotAsked,
}

/// When a page's download began, as the gate knew it then: its server may take long to answer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Began {
    page: u64,
    tap: Option<u64>,
}

/// A no to what a page did.
#[derive(Debug)]
struct Refusal {
    act: Act,
    at: Instant,
    server: String,
    page: u64,
    /// The last tap before it.
    tap: u64,
}

#[derive(Default)]
struct State {
    /// The last tap, and when it was.
    tap: u64,
    tapped: Option<Instant>,
    /// The taps that allowed their download.
    used: VecDeque<u64>,
    /// The page shown, counted.
    page: u64,
    /// The person said no on this page, or on one before it, with no tap since: one for an act and a server.
    refused: Vec<Refusal>,
    /// The question is open.
    asking: bool,
}

/// The rule for the one webview's downloads.
#[derive(Default)]
pub(crate) struct Gate {
    state: Mutex<State>,
    changed: Condvar,
}

impl Gate {
    /// The person tapped the page.
    pub(crate) fn tapped(&self, now: Instant) {
        let mut state = moqui_lib::sync::lock(&self.state);
        state.tap += 1;
        state.tapped = Some(now);
        // the person uses the page that came after the no
        let page = state.page;
        state.refused.retain(|no| no.page == page);
    }

    /// A download begins: its request came.
    pub(crate) fn began(&self, now: Instant) -> Began {
        let state = moqui_lib::sync::lock(&self.state);
        let fresh = state.tapped.is_some_and(|at| now.saturating_duration_since(at) <= TAP);
        Began {
            page: state.page,
            tap: fresh.then_some(state.tap),
        }
    }

    /// The page goes to a document that another origin's frame in it may have asked for: the tap may have been in the
    /// frame, so it allows nothing any more, neither this download nor one of a page that sends the person on to it.
    pub(crate) fn not_the_pages(&self, began: Began) -> Began {
        self.take_tap(began);
        Began { tap: None, ..began }
    }

    /// Whether the download follows a tap that allowed none yet, which it now has.
    pub(crate) fn take_tap(&self, began: Began) -> bool {
        take(&mut moqui_lib::sync::lock(&self.state), began)
    }

    /// Whether the download of a page of `server` may be saved, or its link to another app opened: by its tap, else by the answer to `ask`, which is given
    /// the page's number. Waits while another's question is open, so never on the main thread.
    pub(crate) fn allows(&self, act: Act, began: Began, server: &str, ask: impl FnOnce(u64) -> Answer) -> bool {
        self.allows_at(Instant::now, act, began, server, ask)
    }

    /// [`Gate::allows`], with the time by `clock`.
    fn allows_at(
        &self,
        clock: impl Fn() -> Instant,
        act: Act,
        began: Began,
        server: &str,
        ask: impl FnOnce(u64) -> Answer,
    ) -> bool {
        let mut state = moqui_lib::sync::lock(&self.state);
        if take(&mut state, began) {
            return true;
        }
        while state.asking && state.page == began.page {
            state = moqui_lib::sync::wait(&self.changed, state);
        }
        let now = clock();
        state
            .refused
            .retain(|no| now.saturating_duration_since(no.at) < NO_HOLDS);
        if state.page != began.page || state.refused.iter().any(|no| no.act == act && no.server == server) {
            return false;
        }
        state.asking = true;
        let tap = state.tap;
        drop(state);
        // a question that panics is over too, or the rest would wait for ever
        let answer =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ask(began.page))).unwrap_or(Answer::NotAsked);
        let mut state = moqui_lib::sync::lock(&self.state);
        state.asking = false;
        if answer == Answer::No {
            // also when the page went with the question open, as one that loads itself again does
            state.refused.push(Refusal {
                act,
                // from the answer, as the question may be open for long
                at: clock(),
                server: server.to_string(),
                page: began.page,
                tap,
            });
        }
        self.changed.notify_all();
        state.page == began.page && answer == Answer::Yes
    }

    /// Another page loads: a no is forgotten when the person tapped since, and what waits for the page before is
    /// refused. The new page's number.
    pub(crate) fn page_gone(&self) -> u64 {
        let mut state = moqui_lib::sync::lock(&self.state);
        state.page += 1;
        let tap = state.tap;
        state.refused.retain(|no| no.tap == tap);
        self.changed.notify_all();
        state.page
    }
}

fn take(state: &mut State, began: Began) -> bool {
    let Some(tap) = began.tap.filter(|tap| !state.used.contains(tap)) else {
        return false;
    };
    if state.used.len() == USED {
        state.used.pop_front();
    }
    state.used.push_back(tap);
    true
}

/// The webview's.
pub(crate) fn gate() -> &'static Gate {
    static GATE: OnceLock<Gate> = OnceLock::new();
    GATE.get_or_init(Gate::default)
}

/// What the page is asked before a download that a frame in it started is saved: whether the frame is one of the page's
/// own origin that is not sandboxed. The WebView names no frame, so a page with a sandboxed frame or another origin's
/// anywhere in it vouches only for a frame whose `src` is the download's address, `url`.
pub(crate) fn frame_script(url: &str) -> String {
    let url = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "((wanted) => {{ try {{\n\
         let others = false, own = false, boxed = false;\n\
         const look = (page) => page.querySelectorAll('iframe, frame').forEach((frame) => {{\n\
         let inner = null;\n\
         try {{ inner = frame.contentDocument; }} catch (err) {{ inner = null; }}\n\
         const named = frame.src === wanted;\n\
         if (frame.hasAttribute('sandbox') || !inner) {{ others = true; boxed = boxed || named; }}\n\
         else {{ own = own || named; look(inner); }}\n\
         }});\n\
         look(document);\n\
         return !others || (own && !boxed);\n\
         }} catch (err) {{ return false; }} }})({url})"
    )
}

/// A request's address as the page of `origin` has it: the patched wry hands the scheme's own, `moqui-app://localhost/`.
pub(crate) fn page_address(origin: &str, uri: &tauri::http::Uri) -> String {
    format!("{origin}{}", uri.path_and_query().map_or("/", |path| path.as_str()))
}

/// Whether a document of `origin` started a request with this `Referer`. A sandboxed frame's document, a `data:` one and
/// another origin's send none of the page's origin; nor does a link with `rel="noreferrer"` or a page whose policy is
/// `no-referrer`.
pub(crate) fn own_referer(referer: Option<&str>, origin: &str) -> bool {
    referer
        .and_then(|referer| tauri::Url::parse(referer).ok())
        .is_some_and(|url| url.origin().ascii_serialization() == origin)
}

#[cfg(test)]
#[path = "download_ask_tests.rs"]
mod tests;
