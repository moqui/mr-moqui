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

//! The Comms apps of a server (docs/tools/Comms.md, "Links to Comms"): an app root that mounts the BasicComms screens under
//! their own names says so with `comms` on its `shell-providers`, and a link to a room, a call, a mail or a board goes to the one the
//! person who follows it may open. A server may have several, one for each [suite](super::suites).
//!
//! - For the current user ([`own`]): the one of the page's suite, else one of no suite, else any they may open.
//! - For others ([`links`]): the same path under each, in an order that prefers the suite of the room it is about where that is known
//!   ([`room_links`]); each recipient gets the first they may open ([`crate::notify::links`]).
//!
//! The setting `comms@app-root` says which goes first where no suite decides, and is the answer for who may open none. It counts too
//! when its app does not say that it is a Comms app. For others, with one app nobody is asked anything.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::string::url_encode;

use crate::context::{conf_env, ExecutionContext, ExecutionContextFactory};
use crate::notify::opens_link;

/// The setting (basic-comms's own conf element).
const SETTING: &str = "comms@app-root";
/// The service that says which suite a room is of; empty for none.
const ROOM_SUITE_SETTING: &str = "comms@room-suite-service";
/// The Comms app when the setting is empty.
const DEFAULT: &str = "/qapps/BasicComms";

/// A Comms app: its link path (`/qapps/BasicComms`) and the suite it is of, empty for every one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommsRoot {
    pub(crate) path: String,
    pub(crate) suite: String,
}

/// The path the setting names, with no slash at its end.
fn configured(factory: &ExecutionContextFactory) -> String {
    let path = conf_env::setting_on(factory, SETTING);
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        DEFAULT.to_string()
    } else {
        path.to_string()
    }
}

/// Every Comms app of the server, whoever may open it: the setting's first, then in menu order, and last those the launcher
/// hides.
fn registered(factory: &Arc<ExecutionContextFactory>) -> Vec<CommsRoot> {
    let first = configured(factory);
    let mut roots: Vec<CommsRoot> = super::shell::comms_apps(factory)
        .into_iter()
        .map(|(name, suite)| CommsRoot {
            path: format!("/qapps/{}", super::url::encode_path_name(&name)),
            suite,
        })
        .collect();
    // /apps and /qapps are one place
    let place = first.strip_prefix("/apps/").map(|rest| format!("/qapps/{rest}"));
    let place = place.unwrap_or_else(|| first.clone());
    match roots.iter().position(|root| root.path == place) {
        Some(at) => roots[..=at].rotate_right(1),
        None => roots.insert(
            0,
            CommsRoot {
                path: first,
                suite: String::new(),
            },
        ),
    }
    roots
}

/// `roots` for a page or a room of `suite`: those of the suite, then those of none, then the others.
fn prefer(roots: &mut [CommsRoot], suite: &str) {
    if !suite.is_empty() {
        roots.sort_by_key(|root| match root.suite.as_str() {
            own if own == suite => 0,
            "" => 1,
            _ => 2,
        });
    }
}

/// The path of the Comms app for the links the current user follows, the setting's for who may open none; and all they may open, the
/// one for the page they are on first. It is asked of their own grants, also where the caller has turned authorization off.
pub(crate) fn own(factory: &Arc<ExecutionContextFactory>) -> (String, Vec<CommsRoot>) {
    let mut roots = registered(factory);
    let fallback = roots[0].path.clone();
    let suite = ExecutionContext::with_current(ExecutionContext::page_suite).flatten();
    prefer(&mut roots, &suite.unwrap_or_default());
    let _checked = ExecutionContext::with_current(ExecutionContext::require_authz);
    roots.retain(|root| opens_link(factory, &root.path));
    (roots.first().map_or(fallback, |root| root.path.clone()), roots)
}

/// The path of the Comms app of `user_id`, who need not be the caller: the first they may open, on no page.
pub(crate) fn root_of(factory: &Arc<ExecutionContextFactory>, user_id: &str) -> String {
    let roots = registered(factory);
    let found = (roots.len() > 1)
        .then(|| {
            crate::user::as_user_whole(user_id, || {
                roots.iter().position(|root| opens_link(factory, &root.path))
            })
        })
        .flatten()
        .flatten();
    roots[found.unwrap_or(0)].path.clone()
}

/// The links of `tail` (`/Chat?chatRoomId=R1`) under each Comms app, for [`crate::notify::NotificationMessage::links`] and the pushes:
/// those of `suite` first, then those of none, then the others.
pub(crate) fn links(factory: &Arc<ExecutionContextFactory>, tail: &str, suite: &str) -> Vec<String> {
    let mut roots = registered(factory);
    prefer(&mut roots, suite);
    roots.into_iter().map(|root| format!("{}{tail}", root.path)).collect()
}

/// Those of `links` that every one of `users` may open, for a text they all read; with one link, that one. A closed account reads
/// nothing, and is not asked.
pub(crate) fn for_all(factory: &Arc<ExecutionContextFactory>, mut links: Vec<String>, users: &[String]) -> Vec<String> {
    if links.len() < 2 {
        return links;
    }
    for user_id in users {
        let open = crate::user::as_user_whole(user_id, || {
            links
                .iter()
                .filter(|link| opens_link(factory, link))
                .cloned()
                .collect::<Vec<_>>()
        });
        links = open.unwrap_or(links);
        if links.is_empty() {
            break;
        }
    }
    links
}

/// What the service that `comms@room-suite-service` names says of a room: the suite it is of, empty where that is not known, and the page
/// parameters of its page in the apps of that suite.
#[derive(Default)]
struct RoomPlace {
    suite: String,
    page_parameters: Vec<(String, String)>,
}

/// The place of the room `room_id`. A service that fails is logged, and the room's is not known.
fn place_of_room(factory: &ExecutionContextFactory, room_id: &str) -> RoomPlace {
    let service = conf_env::setting_on(factory, ROOM_SUITE_SETTING);
    if service.is_empty() || room_id.is_empty() {
        return RoomPlace::default();
    }
    let options = crate::service::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    let parameters = BTreeMap::from([("chatRoomId".to_string(), Value::string(room_id))]);
    match crate::service::shell::call_tolerant_with(&service, &parameters, &options) {
        Ok(out) => RoomPlace {
            suite: text_of(out.get("suite")).unwrap_or_default(),
            page_parameters: match out.get("pageParameters") {
                Some(Value::Map(named)) => named
                    .iter()
                    .filter_map(|(name, value)| Some((name.clone(), text_of(Some(value))?)))
                    .collect(),
                _ => Vec::new(),
            },
        },
        Err(err) => {
            tracing::error!(service, error = %err, "The suite of a chat room was not found out");
            RoomPlace::default()
        }
    }
}

fn text_of(value: Option<&Value>) -> Option<String> {
    value
        .filter(|value| !value.is_null())
        .map(to_plain_string)
        .filter(|text| !text.is_empty())
}

/// [`links`] of a room's path, its suite's first, those with its page parameters.
pub(crate) fn room_links(factory: &Arc<ExecutionContextFactory>, tail: &str, room_id: &str) -> Vec<String> {
    let RoomPlace { suite, page_parameters } = place_of_room(factory, room_id);
    let mut roots = registered(factory);
    prefer(&mut roots, &suite);
    let query: String = page_parameters
        .iter()
        .map(|(name, value)| format!("&{}={}", url_encode(name), url_encode(value)))
        .collect();
    let there = match tail.contains('?') {
        true => format!("{tail}{query}"),
        false => format!("{tail}{}", query.replacen('&', "?", 1)),
    };
    let tail_in = |root: &CommsRoot| if !suite.is_empty() && root.suite == suite { &there } else { tail };
    roots.iter().map(|root| format!("{}{}", root.path, tail_in(root))).collect()
}
