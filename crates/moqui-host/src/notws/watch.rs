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

//! Entity Watch over the notification socket (docs/logic/Entity-Watch.md). A tab says what it shows, and is answered with what
//! it is to read again:
//!
//! ```text
//! -> {"watch": "live", "tab", "visible", "editing", "scopes": [[scope, load], ..], "upTo", "heard"}
//! <- {"watch": "hold", "tab", "member", "expire", "missing": [scope, ..], "look": {scope: seconds, ..}}     or {"watch": "off"}
//! ```
//!
//! where `look`, left out when there is none, has the parts with a list that nobody can be told of: a tab in use looks at each by
//! itself, that many seconds after it did last at the most.
//!
//! and then told of each part something was changed in, without what:
//!
//! ```text
//! <- {"watch": "news", "tab", "number", "scopes": [{"scope", "load", "changed", "own", "lapsed", "documents",
//!     "records": [{"entity", "id", "by": "you"|"user"|"system"}]}]}
//! ```
//!
//! and, when others come to a record its screen is about, start to type or leave, of which records others have open:
//!
//! ```text
//! <- {"watch": "people", "tab", "records": [[entity, id], ..]}
//! ```
//!
//! Who they are the tab asks as its own user (`org.moqui.ui.WatchServices.get#People`).
//!
//! The news of all tabs go out at most twice a second ([`run`]), so a save of many rows is one message.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::watch::{self, valid_scope, valid_tab, Live, PeopleNews, ScopeNews, TabKey, TabNews};
use serde_json::{json, Value as Json};

use super::{push_to_socket, take, Bucket, Credential, Slot};

/// News are joined for this long before they are sent.
const JOIN: Duration = Duration::from_millis(500);
/// How often what is past its time goes, and the other members of a cluster are told again that there are tabs.
const SWEEP: Duration = Duration::from_secs(10);
/// The parts of one page.
const MAX_SCOPES: usize = 64;
/// The bytes of one message of a tab.
const MAX_MESSAGE: usize = 32 * 1024;
/// The messages of one socket a minute; more are not taken.
const LIVE_PER_MINUTE: u32 = 240;

/// Take the text frame `text` when it is a tab's word on what it shows.
pub(super) fn handle(
    factory: &Arc<ExecutionContextFactory>,
    slot: &Arc<Slot>,
    credential: &mut Credential,
    text: &str,
) -> bool {
    if !text.starts_with('{') || text.len() > MAX_MESSAGE {
        return false;
    }
    let Ok(message) = serde_json::from_str::<Json>(text) else {
        return false;
    };
    if message.get("watch").and_then(Json::as_str).is_none() {
        return false;
    }
    let signed_in = || {
        credential.follow(factory);
        credential.watched()
    };
    take_message(factory, slot.id, &slot.user_id, signed_in, &message);
    true
}

/// Take a tab's word on what it shows, from the socket or the terminal's link `id`, whose user is signed in by `credential`.
pub(super) fn take_message(
    factory: &Arc<ExecutionContextFactory>,
    id: u64,
    user_id: &str,
    credential: impl FnOnce() -> watch::Credential,
    message: &Json,
) {
    static SOCKETS: OnceLock<Mutex<HashMap<u64, Bucket>>> = OnceLock::new();
    if !take(SOCKETS.get_or_init(Default::default), &id, LIVE_PER_MINUTE) {
        return;
    }
    let (Some(facade), Some((tab, live))) = (factory.entity(), live_of(message)) else {
        return;
    };
    let watches = facade.watches();
    if !watches.enabled() {
        push_to_socket(id, json!({ "watch": "off" }).to_string());
        return;
    }
    let key = TabKey {
        user: Arc::from(user_id),
        tab: Arc::clone(&tab),
    };
    let missing = watches.show(key.clone(), credential(), id, live);
    let settings = watches.settings();
    let mut answer = json!({
        "watch": "hold",
        "tab": &*tab,
        "member": moqui_core::cluster::member_id(&facade).unwrap_or_default(),
        "expire": settings.expire_minutes,
        "missing": missing.iter().map(|scope| &**scope).collect::<Vec<&str>>(),
    });
    let unheld = watches.unheld(&key);
    if !unheld.is_empty() {
        let seconds = Json::from(settings.unheld_look_seconds);
        answer["look"] = unheld
            .iter()
            .map(|scope| (scope.to_string(), seconds.clone()))
            .collect();
    }
    push_to_socket(id, answer.to_string());
}

/// The tab a message is of and what it says it shows; none for one not in the form the client writes.
fn live_of(message: &Json) -> Option<(Arc<str>, Live)> {
    let tab = message.get("tab")?.as_str().filter(|tab| valid_tab(tab))?;
    let flag = |name: &str| message.get(name).and_then(Json::as_bool).unwrap_or_default();
    let scopes = message.get("scopes")?.as_array()?;
    let scopes = scopes.iter().take(MAX_SCOPES).filter_map(|one| {
        let scope = one.get(0)?.as_str().filter(|scope| valid_scope(scope))?;
        Some((Arc::from(scope), one.get(1)?.as_u64()?))
    });
    let live = Live {
        visible: flag("visible"),
        editing: flag("editing"),
        scopes: scopes.collect(),
        up_to: message.get("upTo").and_then(Json::as_u64).unwrap_or_default(),
        heard: message.get("heard").and_then(Json::as_u64),
    };
    Some((Arc::from(tab), live))
}

/// The socket `id` closed, because its user is no longer signed in with `signed_out`.
pub(super) fn socket_closed(factory: &ExecutionContextFactory, id: u64, signed_out: bool) {
    if let Some(facade) = factory.entity() {
        facade.watches().socket_closed(id, signed_out);
    }
}

/// Send the news of the factory's tabs for as long as the server runs.
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, shutdown: tokio::sync::watch::Receiver<bool>) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let waiting = Arc::new(tokio::sync::Notify::new());
    let waker = Arc::clone(&waiting);
    facade.watches().set_waker(Some(Arc::new(move || waker.notify_one())));
    super::form::start(factory);
    super::room::start(factory);
    tokio::spawn(run(Arc::downgrade(factory), waiting, shutdown));
}

async fn run(
    factory: std::sync::Weak<ExecutionContextFactory>,
    waiting: Arc<tokio::sync::Notify>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let mut swept = tokio::time::Instant::now();
    let mut asking: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
            () = waiting.notified() => {}
            () = tokio::time::sleep(SWEEP) => {}
        }
        tokio::time::sleep(JOIN).await;
        let Some(factory) = factory.upgrade() else {
            return;
        };
        let sweep = swept.elapsed() >= SWEEP;
        if sweep {
            swept = tokio::time::Instant::now();
        }
        // apart from the turn, which waits for no query, and one at a time
        let waits = factory.entity().is_some_and(|facade| facade.watches().asks_wait());
        if waits && asking.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
            let factory = Arc::clone(&factory);
            asking = Some(tokio::task::spawn_blocking(move || ask(&factory)));
        }
        if let Err(err) = tokio::task::spawn_blocking(move || turn(&factory, sweep)).await {
            tracing::error!("Entity Watch: a turn failed: {err}");
        }
    }
}

/// Send what waits: to the other members of the cluster, and to the tabs here.
fn turn(factory: &ExecutionContextFactory, sweep: bool) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let watches = facade.watches();
    if sweep {
        watches.sweep();
    }
    watch::cluster::turn(factory);
    for news in watches.take_news() {
        if !push_to_socket(news.socket, news_text(&news)) {
            // its queue is full, or it just closed: with the next turn, or when the tab is back
            watches.put_back(news);
        }
    }
    watch::cluster::tell_away(factory);
    for news in watch::cluster::people(factory) {
        if !push_to_socket(news.socket, people_text(&news)) {
            watches.people_not_told(&news);
        }
    }
    super::form::turn(factory, sweep);
}

/// Ask the database for the rows that came into a list, where only it can say whether the user may see them. What it finds
/// goes out with a later turn.
fn ask(factory: &ExecutionContextFactory) {
    if let Some(facade) = factory.entity() {
        facade.watches().answer_asks(&facade);
    }
}

fn people_text(news: &PeopleNews) -> String {
    let records: Vec<Json> = news
        .records
        .iter()
        .map(|(entity, id)| json!([&**entity, &**id]))
        .collect();
    json!({ "watch": "people", "tab": &*news.key.tab, "records": records }).to_string()
}

fn news_text(news: &TabNews) -> String {
    json!({
        "watch": "news",
        "tab": &*news.tab,
        "number": news.number,
        "scopes": news.scopes.iter().map(|scope| scope_news(&news.user, scope)).collect::<Vec<Json>>(),
    })
    .to_string()
}

fn scope_news(user: &str, news: &ScopeNews) -> Json {
    let records = news.focus.iter().map(|focus| {
        let by = match focus.change.origin.user.as_deref() {
            Some(by) if by == user => "you",
            Some(_) => "user",
            None => "system",
        };
        json!({ "entity": &*focus.entity, "id": &*focus.id, "by": by })
    });
    json!({
        "scope": &*news.scope,
        "load": news.load,
        "changed": news.changed,
        "own": news.own,
        "lapsed": news.lapsed,
        "documents": news.documents.iter().map(|document| &**document).collect::<Vec<&str>>(),
        "records": records.collect::<Vec<Json>>(),
    })
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
