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

//! Whom the service of a place is asked about, in which order, and the asking. A join is asked for one at a time a person,
//! the last one of a page alone, and only while it still stands; who is in a place already is asked for on workers of their
//! own, so no crowd of joins can make their time run out.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::user;
use moqui_core::watch::names;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::page::Word;
use super::rights::Rights;
use super::{come, valid_place, CoreError, Joining, Member, Place, Rooms, Todo, Unnamed};

/// The joins asked for at once, of all places together, and beside them the answers asked again.
const JOINS_AT_ONCE: usize = 4;
const AGAIN_AT_ONCE: usize = 4;

/// The service's answer: none for one it refused, an error for no good answer.
pub(super) type Right = Result<Option<Rights>, String>;

/// Whom to ask of the service, for a join or, `again`, to go on.
#[derive(Clone, Debug)]
pub(super) struct Ask {
    pub(super) visit: u64,
    pub(super) socket: u64,
    pub(super) place: Arc<str>,
    pub(super) user: Arc<str>,
    pub(super) session: String,
    pub(super) again: bool,
}

#[derive(Default)]
pub(super) struct Asking {
    /// The sockets with a join nobody asked for yet.
    joins: VecDeque<u64>,
    /// Those a join is being asked for.
    users: HashSet<Arc<str>>,
    again: VecDeque<Ask>,
    asked_again: usize,
}

impl Asking {
    pub(super) fn join(&mut self, socket: u64) {
        if !self.joins.contains(&socket) {
            self.joins.push_back(socket);
        }
    }

    pub(super) fn again(&mut self, ask: Ask) {
        self.again.push_back(ask);
    }

    /// `ask` was answered.
    pub(super) fn done(&mut self, ask: &Ask) {
        if ask.again {
            self.asked_again = self.asked_again.saturating_sub(1);
        } else {
            self.users.remove(&ask.user);
        }
    }

    /// What is to be asked now, of what still stands.
    pub(super) fn next(
        &mut self,
        joining: &HashMap<u64, Joining>,
        places: &mut HashMap<Arc<str>, Place>,
        todo: &mut Todo,
    ) {
        while self.asked_again < AGAIN_AT_ONCE {
            let Some(ask) = self.again.pop_front() else { break };
            if places
                .get_mut(&ask.place)
                .is_some_and(|place| place.at(ask.visit).is_some())
            {
                self.asked_again += 1;
                todo.asks.push(ask);
            }
        }
        let users = &mut self.users;
        self.joins.retain(|socket| {
            let Some(joining) = joining.get(socket) else {
                return false;
            };
            if users.len() >= JOINS_AT_ONCE || users.contains(joining.slot.user_id.as_str()) {
                return true;
            }
            let user: Arc<str> = Arc::from(joining.slot.user_id.as_str());
            users.insert(Arc::clone(&user));
            todo.asks.push(Ask {
                visit: joining.visit,
                socket: *socket,
                place: Arc::clone(&joining.place),
                user,
                session: joining.slot.session_id.clone(),
                again: false,
            });
            false
        });
    }
}

/// Ask the service of the place for one who joins or stays, on a request worker.
pub(super) async fn ask_service(factory: Arc<ExecutionContextFactory>, rooms: Arc<Rooms>, ask: Ask) {
    let (with, asked_for) = (Arc::clone(&rooms), ask.clone());
    let asked = Instant::now();
    let of = Arc::clone(&factory);
    let answer = super::super::on_pool(&factory, move || Ok(right_of(&of, &with, &asked_for))).await;
    let right = answer.unwrap_or_else(|err: CoreError| Err(err.message().to_string()));
    if let Err(why) = &right {
        let provider = ask.place.split_once('/').map_or("", |(provider, _)| provider);
        // not who, nor where; what the service itself said may have either
        tracing::warn!("The socket-room provider {provider} gave no good answer; the reason is logged at debug");
        tracing::debug!("The socket-room provider {provider}: {why}");
    }
    if rooms.inbox.put(Word::Answer { ask, asked, right }) {
        come(&factory, &rooms);
    }
    drop(rooms);
    crate::worker::release(factory);
}

/// Whether the person of `session` is at the socket themselves. The service runs as the user, in a context of its own, and
/// cannot see who opened the socket: a session of someone who signed in as another user (Login as) and one of a presenter
/// are in no place. A login key that opens a socket is the account's own (`KeyScope::Account`), and an agent has none.
fn is_themselves(factory: &ExecutionContextFactory, session: &str) -> bool {
    session == super::super::LOGIN_KEY || user::session_is_own(factory, &user::session::current_id(factory, session))
}

/// The service's answer for `ask`, and with it what its user is told the others there are called.
fn right_of(factory: &ExecutionContextFactory, rooms: &Rooms, ask: &Ask) -> Right {
    if !is_themselves(factory, &ask.session) {
        return Ok(None);
    }
    let Some((provider, name)) = valid_place(&ask.place) else {
        return Ok(None);
    };
    let session_places: HashSet<Arc<str>> = {
        let held = lock(&rooms.held);
        let of_session = |member: &&Member| *member.person.user == *ask.user && member.slot.session_id == ask.session;
        let places = held.places.iter();
        places
            .filter(|(_, place)| place.members.iter().any(|member| of_session(&member)))
            .map(|(name, _)| Arc::clone(name))
            .collect()
    };
    let parameters = BTreeMap::from([
        ("place".to_string(), Value::string(&*ask.place)),
        ("name".to_string(), Value::string(name)),
        (
            "sessionPlaces".to_string(),
            Value::List(session_places.iter().map(|place| Value::string(&**place)).collect()),
        ),
    ]);
    let answer = moqui_core::screen::shell::ask_room(provider, &ask.user, &parameters);
    let right = match answer {
        Ok(Some(answer)) => Rights::of(&answer, user::is_outside_account(&ask.user))?,
        Ok(None) => None,
        Err(err) => return Err(err.message().to_string()),
    };
    if right.is_some() {
        let others: HashSet<Arc<str>> = {
            let held = lock(&rooms.held);
            let place = held.places.get(&ask.place).into_iter();
            let there = place.flat_map(Place::people).filter(|person| person.is_there());
            there.map(|person| Arc::clone(&person.user)).collect()
        };
        names::ask_people(&ask.user, others.iter().map(|other| &**other));
        if let Some(place) = lock(&rooms.held).places.get_mut(&ask.place) {
            if let Some(member) = place.at(ask.visit) {
                member.names.retain(|user, _| others.contains(user));
                member.name(others);
                place.changed = true;
            }
        }
    }
    Ok(right)
}

pub(super) async fn ask_names(factory: Arc<ExecutionContextFactory>, rooms: Arc<Rooms>, unnamed: Vec<Unnamed>) {
    // one worker at a time, and not for long
    let mut unnamed = unnamed.into_iter().peekable();
    while unnamed.peek().is_some() {
        let some: Vec<Unnamed> = unnamed.by_ref().take(20).collect();
        let with = Arc::clone(&rooms);
        let asked = super::super::on_pool(&factory, move || {
            for one in &some {
                names::ask_people(&one.viewer, one.others.iter().map(|other| &**other));
            }
            let mut held = lock(&with.held);
            for one in some {
                let Some(place) = held.places.get_mut(&one.place) else {
                    continue;
                };
                if let Some(member) = place.at(one.visit) {
                    member.name(one.others);
                    place.changed = true;
                }
            }
            Ok(())
        });
        if let Err(err) = asked.await {
            tracing::warn!("Rooms: the names of those in a place were not asked: {}", err.message());
        }
    }
}
