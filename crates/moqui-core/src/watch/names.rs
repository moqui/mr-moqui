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

//! What one person is told another is called where they edit a document together (docs/logic/Entity-Watch.md, Names). The
//! frames of a document go to all who have it open, so they carry the name anyone may see ([`public`]); each socket's are
//! given the names its own user may see ([`told`]), which `org.moqui.ui.WatchServices.get#UserNames` says as that user and
//! which are kept here for a while ([`ask`]). The people of a room of the notification socket are named so too ([`known`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value, ValueMap};
use moqui_lib::sync::lock;
use serde_json::Value as Json;

use crate::context::ExecutionContext;
use crate::screen::agent_tools::ASSIST_EDITOR;
use crate::service::call::{sync_checked, CallOptions};

const NAMES: &str = "org.moqui.ui.WatchServices.get#UserNames";
/// How long a name is used before it is asked again, by the next one to open a document with that person.
const FRESH: Duration = Duration::from_secs(600);
/// How long the word that one may start a chat with the other is used before it is asked again ([`ask_people`]).
const CHAT_FRESH: Duration = Duration::from_secs(60);
/// How long it holds when it was not asked again: past it nobody may be started a chat with.
const CHAT_HOLDS: Duration = Duration::from_secs(120);
/// The people one call asks of, the most the service takes.
const ASKED_AT_ONCE: usize = 200;
/// The most names kept; past it all are forgotten and asked again. A room of two hundred people needs forty thousand.
const MOST: usize = 100_000;

#[derive(Default)]
struct Who {
    name: String,
    /// Empty for one whose username they are not told.
    username: String,
    /// One of the two blocked the other in the chat.
    apart: bool,
}

struct Name {
    who: Who,
    at: Instant,
    /// Whether the viewer may start a chat with them, when that was asked, and when.
    chat: Option<(bool, Instant)>,
}

/// What one person is told of another who is in the same place ([`known`]).
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// Empty for one who is not named to them.
    pub name: String,
    /// The username of one they may be told it of, when that was asked ([`ask_people`]).
    pub username: String,
    /// One of the two blocked the other in the chat: neither is told of the other where they would meet. It stays so when it
    /// cannot be asked again.
    pub apart: bool,
    /// They may start a chat with the other, so they may be given the other's user id.
    pub may_chat: bool,
    /// When that and the block were asked ([`Known::holds`]).
    pub asked: Option<Instant>,
}

/// The same is told, whenever it was asked.
impl PartialEq for Known {
    fn eq(&self, other: &Self) -> bool {
        let told = |known: &Self| (known.apart, known.may_chat);
        (&self.name, &self.username, told(self)) == (&other.name, &other.username, told(other))
    }
}

impl Known {
    /// Whether it was asked so lately that what needs a word on a block may stand on it.
    #[must_use]
    pub fn holds(&self, now: Instant) -> bool {
        self.asked
            .is_some_and(|at| now.saturating_duration_since(at) < CHAT_HOLDS)
    }
}

/// By who is told and who is named.
fn kept() -> &'static Mutex<HashMap<(String, String), Name>> {
    static KEPT: OnceLock<Mutex<HashMap<(String, String), Name>>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
}

/// The pairs that were forgotten, by who is told and who is named, and when: an answer to what was asked before says nothing.
fn forgotten() -> &'static Mutex<HashMap<(String, String), Instant>> {
    static FORGOTTEN: OnceLock<Mutex<HashMap<(String, String), Instant>>> = OnceLock::new();
    FORGOTTEN.get_or_init(Mutex::default)
}

/// How often something was forgotten.
static TIMES_FORGOTTEN: AtomicU64 = AtomicU64::new(0);

/// Forget what the two are told of each other, as one blocked the other in the chat or no longer does: it is asked anew before
/// either is told of the other where they meet. Who keeps a copy of [`known`] sees by [`times_forgotten`] that it is old.
pub fn forget(one: &str, other: &str) {
    let now = Instant::now();
    let mut kept = lock(kept());
    let mut forgotten = lock(forgotten());
    forgotten.retain(|_, at| now.saturating_duration_since(*at) < FRESH);
    for key in [
        (one.to_string(), other.to_string()),
        (other.to_string(), one.to_string()),
    ] {
        kept.remove(&key);
        forgotten.insert(key, now);
    }
    TIMES_FORGOTTEN.fetch_add(1, Ordering::Release);
}

/// A number that is another one after each [`forget`].
#[must_use]
pub fn times_forgotten() -> u64 {
    TIMES_FORGOTTEN.load(Ordering::Acquire)
}

fn person(user_id: &str) -> &str {
    user_id.strip_prefix(ASSIST_EDITOR).unwrap_or(user_id)
}

fn for_agent(user_id: &str, name: String) -> String {
    if user_id.starts_with(ASSIST_EDITOR) && !name.is_empty() {
        format!("Assist for {name}")
    } else {
        name
    }
}

/// The name of `user_id` anyone who edits with them may see: the username, empty when that is an email address. What an
/// agent does for them is named as such.
#[must_use]
pub fn public(user_id: &str) -> String {
    let username = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        let find = ec.factory().entity()?.find("moqui.security.UserAccount").ok()?;
        let account = find.eq("userId", Value::string(person(user_id))).one().ok()??;
        account.get("username").map(to_plain_string)
    })
    .flatten()
    .unwrap_or_default();
    for_agent(
        user_id,
        if username.contains('@') {
            String::new()
        } else {
            username
        },
    )
}

/// Ask what `viewer` is told the others are called, those not asked lately. On a request worker.
pub fn ask<'a>(viewer: &str, others: impl IntoIterator<Item = &'a str>) {
    ask_for(viewer, others, false);
}

/// [`ask`], and whether `viewer` may start a chat with each, by the rule of the chat's own people search and direct rooms.
pub fn ask_people<'a>(viewer: &str, others: impl IntoIterator<Item = &'a str>) {
    ask_for(viewer, others, true);
}

/// What `viewer` is told of `other`, of what was asked last ([`ask_people`]); none when it was never asked.
#[must_use]
pub fn known(viewer: &str, other: &str) -> Option<Known> {
    let kept = lock(kept());
    let name = kept.get(&(viewer.to_string(), person(other).to_string()))?;
    Some(Known {
        name: for_agent(other, name.who.name.clone()),
        username: name.who.username.clone(),
        apart: name.who.apart,
        may_chat: name.chat.is_some_and(|(may, at)| may && at.elapsed() < CHAT_HOLDS),
        asked: name.chat.map(|(_, at)| at),
    })
}

fn ask_for<'a>(viewer: &str, others: impl IntoIterator<Item = &'a str>, chat: bool) {
    if viewer.is_empty() {
        return;
    }
    let others: Vec<&str> = others.into_iter().collect();
    // again when a pair was forgotten while it was asked
    let _ = (0..3).any(|_| ask_once(viewer, &others, chat));
}

/// False when some of the answer was not taken, as it may be of before a [`forget`].
fn ask_once(viewer: &str, others: &[&str], chat: bool) -> bool {
    let began = Instant::now();
    let wanted: BTreeSet<&str> = {
        let kept = lock(kept());
        let others = others.iter().copied().map(person);
        others
            .filter(|other| !other.is_empty() && *other != viewer)
            .filter(|other| {
                let known = kept.get(&(viewer.to_string(), (*other).to_string()));
                known.is_none_or(|name| {
                    name.at.elapsed() > FRESH || (chat && name.chat.is_none_or(|(_, at)| at.elapsed() > CHAT_FRESH))
                })
            })
            // the service answers no more at once; the others are asked the next time
            .take(ASKED_AT_ONCE)
            .collect()
    };
    if wanted.is_empty() {
        return true;
    }
    let ids = wanted.iter().copied().map(Value::string).collect();
    let parameters = BTreeMap::from([
        ("userIdList".to_string(), Value::List(ids)),
        ("chat".to_string(), Value::Bool(chat)),
    ]);
    let answer = crate::user::as_user(viewer, || {
        // who is in a place together is kept nowhere
        let _unrecorded = chat.then(crate::telemetry::unrecorded);
        sync_checked(NAMES, &parameters, &CallOptions::default())
    });
    let answer = match answer {
        Some(Ok(out)) => out,
        Some(Err(err)) => {
            tracing::warn!("The names {viewer} sees were not found: {}", err.message());
            BTreeMap::new()
        }
        None => BTreeMap::new(),
    };
    keep(viewer, &wanted, answer, chat, began)
}

/// Keep the service's answer on `wanted`, asked for from `began` on. False when some of it was forgotten since.
fn keep(viewer: &str, wanted: &BTreeSet<&str>, answer: BTreeMap<String, Value>, chat: bool, began: Instant) -> bool {
    let users = |name: &str| -> BTreeSet<String> {
        let Some(Value::List(list)) = answer.get(name) else {
            return BTreeSet::new();
        };
        list.iter().map(to_plain_string).collect()
    };
    let (reached, apart) = (users("chatUserIdList"), users("apartUserIdList"));
    let mut kept = lock(kept());
    let Some(Value::Map(names)) = answer.get("nameMap") else {
        // no answer is no word that one may; the name stays, as it did
        for other in wanted.iter().filter(|_| chat) {
            if let Some(name) = kept.get_mut(&(viewer.to_string(), (*other).to_string())) {
                name.chat = None;
            }
        }
        return true;
    };
    if kept.len() + wanted.len() > MOST {
        kept.clear();
    }
    let forgotten = lock(forgotten());
    let mut is_all = true;
    for other in wanted.iter().copied() {
        let key = (viewer.to_string(), other.to_string());
        if forgotten.get(&key).is_some_and(|at| *at >= began) {
            is_all = false;
            continue;
        }
        let text = |map: &ValueMap| map.get(other).map(to_plain_string).unwrap_or_default();
        let (name, at) = (text(names), Instant::now());
        let before = kept.remove(&key);
        let (who, chat) = if chat {
            let username = match answer.get("usernameMap") {
                Some(Value::Map(usernames)) => text(usernames),
                _ => String::new(),
            };
            let apart = apart.contains(other);
            (Who { name, username, apart }, Some((reached.contains(other), at)))
        } else {
            let (who, chat) = before.map(|before| (before.who, before.chat)).unwrap_or_default();
            (Who { name, ..who }, chat)
        };
        kept.insert(key, Name { who, at, chat });
    }
    is_all
}

/// Let the answer to what was asked from `began` on come, that `viewer` may start a chat with `other`: whether it was kept.
#[cfg(test)]
pub(crate) fn answer_for_test(viewer: &str, other: &str, began: Instant) -> bool {
    let names = BTreeMap::from([(other.to_string(), Value::string("named"))]);
    let answer = BTreeMap::from([
        ("nameMap".to_string(), Value::Map(names.into_iter().collect())),
        ("chatUserIdList".to_string(), Value::List(vec![Value::string(other)])),
    ]);
    keep(viewer, &BTreeSet::from([other]), answer, true, began)
}

/// Let `viewer` be told that `other` is called `name`.
#[cfg(any(test, feature = "test-support"))]
pub fn put_for_test(viewer: &str, other: &str, name: &str) {
    put(viewer, other, name, None);
}

#[cfg(any(test, feature = "test-support"))]
fn put(viewer: &str, other: &str, name: &str, may_chat: Option<bool>) {
    let (name, at) = (name.to_string(), Instant::now());
    let who = Who { name, ..Who::default() };
    let key = (viewer.to_string(), other.to_string());
    let chat = may_chat.map(|may| (may, at));
    lock(kept()).insert(key, Name { who, at, chat });
}

/// Let one of the two have blocked the other in the chat, for people named by [`put_person_for_test`].
#[cfg(any(test, feature = "test-support"))]
pub fn put_apart_for_test(viewer: &str, other: &str, username: &str, apart: bool) {
    if let Some(name) = lock(kept()).get_mut(&(viewer.to_string(), other.to_string())) {
        (name.who.username, name.who.apart) = (username.to_string(), apart);
    }
}

/// [`put_for_test`], with whether `viewer` may start a chat with `other`.
#[cfg(any(test, feature = "test-support"))]
pub fn put_person_for_test(viewer: &str, other: &str, name: &str, may_chat: bool) {
    put(viewer, other, name, Some(may_chat));
}

/// Make what `viewer` is told of `other` so much older.
#[cfg(test)]
pub(crate) fn age_for_test(viewer: &str, other: &str, by: Duration) {
    if let Some(name) = lock(kept()).get_mut(&(viewer.to_string(), other.to_string())) {
        let before = |at: Instant| at.checked_sub(by).unwrap_or(at);
        name.at = before(name.at);
        name.chat = name.chat.map(|(may, at)| (may, before(at)));
    }
}

/// `message` with the names `viewer` is told: of the user it is of (`userId`, `name`) and of its `peers`. None when it
/// names nobody they are told another name of.
#[must_use]
pub fn told(viewer: &str, message: &Json) -> Option<Json> {
    let name_of = |one: &Json| {
        let user_id = one.get("userId")?.as_str().filter(|id| !id.is_empty())?;
        // one in a call is called there what the call says
        if one.get("legId").is_some_and(|leg| !leg.is_null()) {
            return None;
        }
        let key = (viewer.to_string(), person(user_id).to_string());
        let name = lock(kept()).get(&key).map(|known| known.who.name.clone())?;
        let name = for_agent(user_id, name);
        (one.get("name").and_then(Json::as_str) != Some(name.as_str())).then_some(name)
    };
    let own = name_of(message);
    let peers = message
        .get("peers")
        .and_then(Json::as_array)
        .map_or(&[][..], Vec::as_slice);
    let names: Vec<_> = peers.iter().map(name_of).collect();
    if own.is_none() && names.iter().all(Option::is_none) {
        return None;
    }
    let mut out = message.clone();
    if let Some(name) = own {
        out["name"] = Json::String(name);
    }
    for (at, name) in names.into_iter().enumerate() {
        if let Some(name) = name {
            out["peers"][at]["name"] = Json::String(name);
        }
    }
    Some(out)
}
