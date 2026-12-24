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
//! which are kept here for a while ([`ask`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use serde_json::Value as Json;

use crate::context::ExecutionContext;
use crate::screen::agent_tools::ASSIST_EDITOR;
use crate::service::call::{sync_checked, CallOptions};

const NAMES: &str = "org.moqui.ui.WatchServices.get#UserNames";
/// How long a name is used before it is asked again, by the next one to open a document with that person.
const FRESH: Duration = Duration::from_secs(600);
/// The most names kept; past it all are forgotten and asked again.
const MOST: usize = 10_000;

struct Name {
    name: String,
    at: Instant,
}

/// By who is told and who is named.
fn kept() -> &'static Mutex<HashMap<(String, String), Name>> {
    static KEPT: OnceLock<Mutex<HashMap<(String, String), Name>>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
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
    if viewer.is_empty() {
        return;
    }
    let wanted: BTreeSet<&str> = {
        let kept = lock(kept());
        let others = others.into_iter().map(person);
        others
            .filter(|other| !other.is_empty() && *other != viewer)
            .filter(|other| {
                let known = kept.get(&(viewer.to_string(), (*other).to_string()));
                known.is_none_or(|name| name.at.elapsed() > FRESH)
            })
            .collect()
    };
    if wanted.is_empty() {
        return;
    }
    let ids = wanted.iter().copied().map(Value::string).collect();
    let parameters = BTreeMap::from([("userIdList".to_string(), Value::List(ids))]);
    let answer = crate::user::as_user(viewer, || sync_checked(NAMES, &parameters, &CallOptions::default()));
    let names = match answer {
        Some(Ok(mut out)) => out.remove("nameMap"),
        Some(Err(err)) => {
            tracing::warn!("The names {viewer} sees were not found: {}", err.message());
            None
        }
        None => None,
    };
    let Some(Value::Map(names)) = names else { return };
    let mut kept = lock(kept());
    if kept.len() + wanted.len() > MOST {
        kept.clear();
    }
    for other in wanted {
        let name = names.get(other).map(to_plain_string).unwrap_or_default();
        let at = Instant::now();
        kept.insert((viewer.to_string(), other.to_string()), Name { name, at });
    }
}

/// Let `viewer` be told that `other` is called `name`.
#[cfg(any(test, feature = "test-support"))]
pub fn put_for_test(viewer: &str, other: &str, name: &str) {
    let (name, at) = (name.to_string(), Instant::now());
    lock(kept()).insert((viewer.to_string(), other.to_string()), Name { name, at });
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
        let name = lock(kept()).get(&key).map(|known| known.name.clone())?;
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
