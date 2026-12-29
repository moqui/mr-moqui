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

//! The terminal client in this process (`moqui tui`, SSH, the browser's terminal) as one of those who watch for changes and
//! fill in forms together (Entity Watch). It has no notification socket: its link has a place beside the sockets, under an
//! id of the same count, that takes the same messages ([`super::watch`], [`super::form`]) and is handed theirs. What it
//! registered ends with it, as with a socket whose user signed out.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::watch::Credential;
use moqui_lib::sync::lock;
use serde_json::Value as Json;

/// A link as what is sent to it finds it.
struct Place {
    /// The link's user, as its calls last found it.
    user: Arc<Mutex<Option<String>>>,
    /// Who it last spoke as: what is of their tabs is not for another who signed in on the link since.
    spoke: Mutex<Option<String>>,
    deliver: Box<dyn Fn(&Json) + Send + Sync>,
}

fn links() -> &'static Mutex<HashMap<u64, Arc<Place>>> {
    static LINKS: OnceLock<Mutex<HashMap<u64, Arc<Place>>>> = OnceLock::new();
    LINKS.get_or_init(Default::default)
}

/// Hand `text` to the link `id`. False when there is none.
pub(super) fn push(id: u64, text: &str) -> bool {
    // not under the lock: what is handed over may send again
    let Some(place) = lock(links()).get(&id).map(Arc::clone) else {
        return false;
    };
    // one after the other, as the link's calls hold the first
    let user = lock(&place.user).clone();
    if *lock(&place.spoke) != user {
        return true;
    }
    match serde_json::from_str::<Json>(text) {
        Ok(frame) => (place.deliver)(&frame),
        Err(err) => tracing::error!("Entity Watch: a message for a terminal is no JSON: {err}"),
    }
    true
}

/// A link's place, until it is dropped.
#[cfg_attr(not(feature = "tui"), allow(dead_code))] // the in-process link is its only maker
pub(crate) struct LinkWatch {
    factory: Weak<ExecutionContextFactory>,
    id: u64,
    /// What signs the link's requests in, for the registry ([`moqui_core::watch::of_link`]).
    link: Arc<str>,
    place: Arc<Place>,
}

#[cfg_attr(not(feature = "tui"), allow(dead_code))]
impl LinkWatch {
    pub(crate) fn start(
        factory: Weak<ExecutionContextFactory>,
        link: Arc<str>,
        user: Arc<Mutex<Option<String>>>,
        deliver: Box<dyn Fn(&Json) + Send + Sync>,
    ) -> Self {
        let id = super::NEXT_SOCKET.fetch_add(1, Ordering::Relaxed);
        let place = Arc::new(Place {
            user,
            spoke: Mutex::new(None),
            deliver,
        });
        lock(links()).insert(id, Arc::clone(&place));
        Self {
            factory,
            id,
            link,
            place,
        }
    }

    /// The host serves the sockets, so it sends the news too.
    pub(crate) const TAKES: bool = true;

    /// Whether `frame` is one of those it takes: a word on what the terminal shows, or on a form filled in together.
    pub(crate) fn takes(frame: &Json) -> bool {
        frame.get("watch").is_some() || frame.get("form").is_some()
    }

    /// Take one frame. False once the server stops, or with nobody signed in.
    pub(crate) fn send(&self, frame: &Json) -> bool {
        let (Some(factory), Some(user)) = (self.factory.upgrade(), lock(&self.place.user).clone()) else {
            return false;
        };
        let before = lock(&self.place.spoke).replace(user.clone());
        if before.is_some_and(|before| before != user) {
            self.leave(&factory);
        }
        if frame.get("watch").is_some() {
            super::watch::take_message(
                &factory,
                self.id,
                &user,
                || Credential::Link(Arc::clone(&self.link)),
                frame,
            );
        } else {
            super::form::take_message(&factory, self.id, &user, frame);
        }
        true
    }
}

#[cfg_attr(not(feature = "tui"), allow(dead_code))]
impl LinkWatch {
    /// What the link's user registered ends, and the forms they fill in are left.
    fn leave(&self, factory: &Arc<ExecutionContextFactory>) {
        super::watch::socket_closed(factory, self.id, true);
        super::form::socket_closed(factory, self.id);
    }
}

impl Drop for LinkWatch {
    fn drop(&mut self) {
        lock(links()).remove(&self.id);
        if let Some(factory) = self.factory.upgrade() {
            self.leave(&factory);
            // and what it loaded and had not spoken of yet
            if let Some(facade) = factory.entity() {
                facade.watches().clear_link(&self.link);
            }
        }
    }
}
