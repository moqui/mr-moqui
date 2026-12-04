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

//! The share target (plans/Autofill-Tools.md §3.12, AT7): text and links any app shares to MR Moqui, in every build
//! (MainActivity's SEND filter for `text/plain`; the build's own link hosts still open as links, `links.rs`). The text
//! is kept here and the shell is told (`moqui.sim.told("shared", {id, text, subject})`), whose Share to dialog offers
//! Knowledge, a task, a chat room and a mail. A share is told again at each load of the shell for
//! [`KEEP_MS`], so one that came before the shell was ready reaches it; the shell takes each id once. Files and images
//! wait for a way to upload them to the user's Files.

// The share target is Android's; it is tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{json, Value};

/// The longest text taken, in characters.
pub(crate) const TEXT_MAX: usize = 20_000;
/// The most shares kept.
pub(crate) const KEPT_MAX: usize = 4;
/// How long a share is told again at each shell load.
pub(crate) const KEEP_MS: i64 = 120_000;

/// A share kept: its id, the time it came, its text and subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shared {
    pub(crate) id: u64,
    pub(crate) at: i64,
    pub(crate) text: String,
    pub(crate) subject: String,
}

/// The shares kept, and the next id.
#[derive(Default)]
pub(crate) struct Kept {
    next: u64,
    shares: VecDeque<Shared>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    next: 0,
    shares: VecDeque::new(),
});

impl Kept {
    /// A share that came at `at`: kept, unless its text is empty; its text and subject clipped, control characters
    /// but new lines and tabs dropped; the oldest goes past [`KEPT_MAX`].
    pub(crate) fn add(&mut self, text: &str, subject: &str, at: i64) -> Option<Shared> {
        let clean = |text: &str, max: usize| -> String {
            text.chars()
                .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
                .take(max)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let text = clean(text, TEXT_MAX);
        if text.is_empty() {
            return None;
        }
        self.next += 1;
        let shared = Shared {
            id: self.next,
            at,
            text,
            subject: clean(subject, 300),
        };
        self.shares.push_back(shared.clone());
        while self.shares.len() > KEPT_MAX {
            self.shares.pop_front();
        }
        Some(shared)
    }

    /// The shares still to tell at `now`, oldest first; the older ones go.
    pub(crate) fn fresh(&mut self, now: i64) -> Vec<Shared> {
        self.shares.retain(|shared| now - shared.at < KEEP_MS);
        self.shares.iter().cloned().collect()
    }
}

/// What the shell is told of a share.
pub(crate) fn told(shared: &Shared) -> Value {
    json!({ "id": shared.id, "text": shared.text, "subject": shared.subject })
}

fn now() -> i64 {
    moqui_client::vault::now_ms()
}

/// A text shared to the app (`Native.shared`): kept, and the shell told.
pub(crate) fn received(text: &str, subject: &str) {
    let Some(shared) = moqui_lib::sync::lock(&KEPT).add(text, subject, now()) else {
        return;
    };
    tell(&shared);
}

/// The shell loaded: the shares still fresh are told again.
pub(crate) fn shell_loaded() {
    let fresh = moqui_lib::sync::lock(&KEPT).fresh(now());
    for shared in &fresh {
        tell(shared);
    }
}

fn tell(shared: &Shared) {
    match (crate::sim::tell_script("shared", &told(shared)), crate::native::host()) {
        (Some(script), Some(host)) => host.tell_call(&script),
        _ => log::debug!("Share: the shell is not shown yet; told when it loads"),
    }
}

#[cfg(test)]
#[path = "share_tests.rs"]
mod tests;
