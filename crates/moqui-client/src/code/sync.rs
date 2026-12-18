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

//! The sync engine (plan 14 §2.2): one namespace per environment and account. Each namespace holds its shell
//! projection, its followed thread views and its outbox.
//!
//! | Event | Rule |
//! |---|---|
//! | Sign-in of another account | Hide the old namespace, lock its outbox, then open the new one. |
//! | Sign-in of the same account | Unlock its outbox. |
//! | Auth expired | Lock the outbox until the same account signs in. |
//! | Sign-out | Close and remove the namespace: projections, drafts and outbox. |
//! | Unfollow | Stop the thread stream and drop its view. |
//! | `thread.removed` | Drop the thread view; its outbox entries become drafts. |
//! | Another generation | Drop the projections and subscribe again with no cursor. |

use std::collections::BTreeMap;

use serde_json::Value;

use super::outbox::Outbox;
use super::reducer::{Effect, Shell, ThreadView};

/// The scope of local records.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub environment_id: String,
    pub account_id: String,
}

impl Key {
    #[must_use]
    pub fn new(environment_id: impl Into<String>, account_id: impl Into<String>) -> Self {
        Self {
            environment_id: environment_id.into(),
            account_id: account_id.into(),
        }
    }
}

/// One account's local state on one environment.
#[derive(Debug, Clone, Default)]
pub struct Namespace {
    pub shell: Shell,
    pub threads: BTreeMap<String, ThreadView>,
    pub outbox: Outbox,
}

/// What the socket layer must do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Open or open again the shell stream with these parameters.
    SubscribeShell(Value),
    /// Open the thread stream with these parameters.
    SubscribeThread(Value),
    /// Cancel the thread stream.
    CancelThread(String),
    /// Close the socket of the old account.
    Close,
}

#[derive(Debug, Default)]
pub struct Engine {
    active: Option<Key>,
    spaces: BTreeMap<Key, Namespace>,
}

impl Engine {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The active namespace, `None` when no account is signed in. Hidden namespaces are not readable.
    #[must_use]
    pub fn active(&self) -> Option<&Namespace> {
        self.active.as_ref().and_then(|key| self.spaces.get(key))
    }

    fn active_mut(&mut self) -> Option<&mut Namespace> {
        let key = self.active.clone()?;
        self.spaces.get_mut(&key)
    }

    /// The outbox of the active namespace.
    pub fn outbox(&mut self) -> Option<&mut Outbox> {
        self.active_mut().map(|space| &mut space.outbox)
    }

    /// `key` signed in. Another active account is hidden first and its outbox locked.
    pub fn sign_in(&mut self, key: Key) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Some(old) = self.active.take() {
            if old != key {
                if let Some(space) = self.spaces.get_mut(&old) {
                    space.outbox.lock();
                }
                actions.push(Action::Close);
            }
        }
        let space = self.spaces.entry(key.clone()).or_default();
        space.outbox.unlock();
        actions.push(Action::SubscribeShell(space.shell.resume()));
        for view in space.threads.values() {
            actions.push(Action::SubscribeThread(view.resume()));
        }
        self.active = Some(key);
        actions
    }

    /// The sign-in expired: lock the outbox until the same account signs in again.
    pub fn auth_expired(&mut self) {
        if let Some(space) = self.active_mut() {
            space.outbox.lock();
        }
    }

    /// Sign out: close the socket and remove the namespace's content.
    pub fn sign_out(&mut self) -> Vec<Action> {
        match self.active.take() {
            Some(key) => {
                self.spaces.remove(&key);
                vec![Action::Close]
            }
            None => Vec::new(),
        }
    }

    /// Follow a thread: open its view.
    pub fn follow(&mut self, thread_id: &str) -> Vec<Action> {
        let Some(space) = self.active_mut() else {
            return Vec::new();
        };
        if space.shell.removed.contains(thread_id) {
            return Vec::new();
        }
        let view = space
            .threads
            .entry(thread_id.to_string())
            .or_insert_with(|| ThreadView::new(thread_id));
        vec![Action::SubscribeThread(view.resume())]
    }

    /// The follow entry was removed: stop the stream and drop the view.
    pub fn unfollow(&mut self, thread_id: &str) -> Vec<Action> {
        let dropped = self
            .active_mut()
            .is_some_and(|space| space.threads.remove(thread_id).is_some());
        if dropped {
            vec![Action::CancelThread(thread_id.to_string())]
        } else {
            Vec::new()
        }
    }

    /// A shell stream item.
    pub fn on_shell(&mut self, item: &Value) -> Vec<Action> {
        let Some(space) = self.active_mut() else {
            return Vec::new();
        };
        let before = space.shell.removed.clone();
        let effect = space.shell.apply(item);
        let mut actions = Vec::new();
        for thread_id in space.shell.removed.difference(&before) {
            space.outbox.thread_removed(thread_id);
            if let Some(mut view) = space.threads.remove(thread_id) {
                view.end();
                actions.push(Action::CancelThread(thread_id.clone()));
            }
        }
        if effect == Effect::Resubscribe {
            for view in space.threads.values_mut() {
                *view = ThreadView::new(view.thread_id.clone());
            }
            actions.push(Action::SubscribeShell(space.shell.resume()));
            for view in space.threads.values() {
                actions.push(Action::SubscribeThread(view.resume()));
            }
        }
        actions
    }

    /// A thread stream item, or `{"end": true}`.
    pub fn on_thread(&mut self, thread_id: &str, item: &Value) {
        let Some(space) = self.active_mut() else {
            return;
        };
        let ended = item.get("end").and_then(Value::as_bool) == Some(true);
        if let Some(view) = space.threads.get_mut(thread_id) {
            view.apply(item);
        }
        if ended {
            space.threads.remove(thread_id);
        }
    }
}
