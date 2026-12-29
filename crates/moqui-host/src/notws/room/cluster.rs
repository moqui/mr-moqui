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
//! The people of a place on the other members of a cluster (the topic `room-presence`). A member with people somewhere says so
//! to the others every [`SAY_EVERY`], and as that changes; one that has people in the same place too is then sent those who are
//! shown there, each with the zone they were found in, as they move. It goes to that member alone, the newest in place of what
//! was not sent yet ([`moqui_core::cluster::send_latest`]), and never through the database.
//!
//! Each member decides itself what its own pages are sent, by the answers it has for them. Of the others it believes who is
//! where, in which zone, whose people of which zones may be told of them, how they look, whether their account is one from outside
//! and what they are called then, and that they are shown.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::notify::{self, TopicMessage, ROOM_PRESENCE};
use serde_json::{json, Value as Json};

use super::page::valid_tab;
use super::rights::{Look, ZONES};
use super::{figures, plain, valid_place, Held, Limits, Person, Place, Said, Spot, Todo};

/// How often a member says where it has people, and how long that holds.
const SAY_EVERY: Duration = Duration::from_secs(10);
const HEARD_WITHIN: Duration = Duration::from_secs(30);

/// The people of another member in a place.
pub(super) struct Elsewhere {
    pub(super) people: Vec<Person>,
    /// The number of the message they are from; an earlier one that comes later is not taken.
    number: u64,
    heard: Instant,
}

/// Where another member has people, each place with which opening of it that is.
struct Other {
    places: HashMap<Arc<str>, u64>,
    /// The number of the message that said so. All numbers of a member grow, those of its openings too.
    number: u64,
    heard: Instant,
}

/// What this member knows of the others, and told them.
#[derive(Default)]
pub(super) struct Others {
    members: HashMap<String, Other>,
    said: Option<(BTreeMap<Arc<str>, u64>, Instant)>,
}

/// What is to be sent: to one member, or to all of them with none named.
pub(super) struct Post {
    pub(super) to: Option<String>,
    /// What it takes the place of.
    pub(super) key: String,
    pub(super) body: Json,
}

/// How this member reaches the others: by its id, none when there are none.
#[derive(Default)]
pub(super) struct Reach {
    pub(super) own: Option<String>,
}

impl Reach {
    pub(super) fn of(factory: &ExecutionContextFactory) -> Self {
        let own = (is_shared() && moqui_core::cluster::has_live_peers(factory))
            .then(|| moqui_core::cluster::member_id(&factory.entity()?))
            .flatten();
        Self { own }
    }
}

/// Where somebody is does not go through the database, as the `notify` transport would have it.
pub(super) fn is_shared() -> bool {
    moqui_core::context::conf_env::setting("cluster-member@transport") != "notify"
}

/// A number greater than the one before, also after this server was started again.
pub(super) fn number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = u64::try_from(jiff::Timestamp::now().as_microsecond()).unwrap_or_default();
    let last = LAST.fetch_max(now, Ordering::Relaxed);
    if last < now {
        return now;
    }
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl Others {
    /// The members that were not heard for long have nobody anywhere.
    pub(super) fn forget(&mut self, places: &mut HashMap<Arc<str>, Place>, now: Instant) {
        let late = |heard: Instant| now.saturating_duration_since(heard) >= HEARD_WITHIN;
        self.members.retain(|_, other| !late(other.heard));
        for place in places.values_mut() {
            let before = place.elsewhere.len();
            place.elsewhere.retain(|_, there| !late(there.heard));
            place.changed |= place.elsewhere.len() != before;
            place.told.retain(|member| self.members.contains_key(member));
        }
    }

    /// Nobody is told any more that there are people here.
    pub(super) fn is_quiet(&self) -> bool {
        self.said.is_none()
    }

    /// Tell the others where there are people here, and those that have some in the same place who and where they are.
    pub(super) fn share(
        &mut self,
        places: &mut HashMap<Arc<str>, Place>,
        reach: &Reach,
        now: Instant,
        todo: &mut Todo,
    ) {
        let Some(own) = &reach.own else {
            self.said = None;
            return;
        };
        let mine = places.iter().filter(|(_, place)| !place.members.is_empty());
        let mine: BTreeMap<Arc<str>, u64> = mine.map(|(name, place)| (Arc::clone(name), place.born)).collect();
        let again = match &self.said {
            Some((said, at)) => *said != mine || now.saturating_duration_since(*at) >= SAY_EVERY,
            None => !mine.is_empty(),
        };
        if again {
            todo.posts.push(Post {
                to: None,
                key: "places".to_string(),
                body: json!({ "from": own, "n": number(), "places": mine.iter().map(|(name, born)| (&**name, *born)).collect::<BTreeMap<_, _>>() }),
            });
            // what was lost on its way is told again with it
            places.values_mut().for_each(|place| place.changed_here = true);
        }
        if again || self.said.is_some() {
            self.said = (!mine.is_empty()).then(|| {
                let at = self.said.as_ref().filter(|_| !again).map_or(now, |(_, at)| *at);
                (mine, at)
            });
        }
        for (name, place) in places {
            let changed = std::mem::take(&mut place.changed_here);
            for (member, other) in &self.members {
                let new = !place.told.contains(member);
                if !other.places.contains_key(name) || !(changed || new) {
                    continue;
                }
                place.told.insert(member.clone());
                let people = figures(place.members.iter().map(|member| &member.person));
                let people: Vec<Json> = people.into_iter().filter_map(person_json).collect();
                todo.posts.push(Post {
                    to: Some(member.clone()),
                    key: name.to_string(),
                    body: json!({ "from": own, "place": &**name, "n": number(), "people": people }),
                });
            }
        }
    }

    /// Tell a short message to the members with people in the place.
    pub(super) fn post_say(&self, place: &str, said: &Said, todo: &mut Todo) {
        for (member, _) in self
            .members
            .iter()
            .filter(|(_, other)| other.places.contains_key(place))
        {
            todo.posts.push(Post {
                to: Some(member.clone()),
                // each on its own
                key: format!("say {}", number()),
                body: json!({ "place": place, "say": {
                    "id": said.id, "user": &*said.user, "zone": &*said.zone, "what": said.what, "to": said.to, "at": said.at,
                    "text": said.text, "crosses": said.crosses,
                } }),
            });
        }
    }
}

/// Send what a turn or a message left. Reads the members of the cluster, so not on the socket's own task.
pub(super) fn post(factory: &Arc<ExecutionContextFactory>, posts: Vec<Post>) {
    let Some(facade) = factory.entity().filter(|_| !posts.is_empty()) else {
        return;
    };
    let send = move || {
        let mut all: Option<Vec<String>> = None;
        for Post { to, key, body } in posts {
            let members = match to {
                Some(member) => vec![member],
                None => all
                    .get_or_insert_with(|| moqui_core::cluster::live_peer_ids(&facade))
                    .clone(),
            };
            for member in members {
                let mut body = body.clone();
                body["target"] = json!(member);
                let message = TopicMessage {
                    origin_id: notify::origin_id().to_string(),
                    message_id: moqui_core::entity::uuid_v4().unwrap_or_default(),
                    body,
                };
                // the next one of its place follows
                if let Err(err) = moqui_core::cluster::send_latest(&facade, &member, ROOM_PRESENCE, &key, &message) {
                    tracing::debug!("Rooms: not sent to the member {member}: {}", err.message());
                }
            }
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => drop(runtime.spawn_blocking(send)),
        Err(_) => send(),
    }
}

fn person_json(person: &Person) -> Option<Json> {
    let spot = person.spot.filter(|_| person.shown)?;
    Some(json!({
        "id": person.id, "user": &*person.user, "tab": &*person.tab, "zone": &*person.zone, "veil": person.veil,
        "at": [spot.x, spot.z, spot.turn, spot.gait], "figure": person.look.figure, "status": person.look.status,
        "sees": person.sees.iter().map(|zone| &**zone).collect::<Vec<_>>(),
        "outside": person.look.outside, "publicName": super::told(&person.look.public_name),
    }))
}

/// Somebody of another member, as `before` when they were heard of already.
fn person_of(one: &Json, before: Option<&Person>, now: Instant) -> Option<Person> {
    let text = |name: &str| {
        one.get(name)?
            .as_str()
            .filter(|text| !text.is_empty() && text.len() <= 200)
    };
    let number = |name: &str| u32::try_from(one.get(name)?.as_u64()?).ok();
    let at = one.get("at")?;
    let whole = |index: usize| i32::try_from(at.get(index)?.as_i64()?).ok();
    let spot = Spot {
        x: whole(0)?,
        z: whole(1)?,
        turn: whole(2)?,
        gait: u8::try_from(whole(3)?).ok()?,
    };
    let figure = one.get("figure").filter(|figure| figure.is_object())?.clone();
    // one of whom it is not said would be told of as one of us
    let outside = one.get("outside")?.as_bool()?;
    let public_name = one.get("publicName").and_then(Json::as_str).filter(|_| outside);
    let look = Look {
        figure,
        status: text("status")?.to_string(),
        outside,
        public_name: public_name.map(plain).unwrap_or_default(),
    };
    let (zone, veil) = (text("zone")?, number("veil")?);
    let stayed = before.filter(|before| *before.zone == *zone && before.veil == veil);
    let moved = before
        .filter(|before| before.spot == Some(spot))
        .map_or(now, |before| before.moved);
    let sees = one.get("sees")?.as_array()?.iter().take(ZONES);
    Some(Person {
        id: number("id")?,
        user: Arc::from(text("user")?),
        tab: Arc::from(text("tab").filter(|tab| valid_tab(tab)).unwrap_or_default()),
        look: match before {
            Some(before) if *before.look == look => Arc::clone(&before.look),
            _ => Arc::new(look),
        },
        shown: true,
        spot: Some(spot),
        zone: Arc::from(zone),
        veil,
        crossed: stayed.map_or(now, |before| before.crossed),
        moved,
        used: moved,
        sees: sees.filter_map(Json::as_str).map(Arc::from).collect(),
        voice: None,
    })
}

fn said_of(say: &Json) -> Option<Said> {
    let text = |name: &str| say.get(name).and_then(Json::as_str).filter(|text| text.len() <= 400);
    let number = |name: &str| {
        say.get(name)
            .and_then(Json::as_u64)
            .and_then(|one| u32::try_from(one).ok())
    };
    let at = say.get("at").and_then(Json::as_array).and_then(|at| {
        let whole = |index: usize| i32::try_from(at.get(index)?.as_i64()?).ok();
        Some([whole(0)?, whole(1)?])
    });
    Some(Said {
        id: number("id")?,
        user: Arc::from(text("user")?),
        zone: Arc::from(text("zone")?),
        what: text("what")?.to_string(),
        to: number("to"),
        at,
        text: text("text").map(str::to_string),
        crosses: say.get("crosses").and_then(Json::as_bool).unwrap_or_default(),
    })
}

impl Held {
    /// Take what another member of the cluster says.
    pub(super) fn hear(&mut self, limits: &Limits, body: &Json, now: Instant) {
        let place = body.get("place").and_then(Json::as_str);
        if let Some(said) = body.get("say") {
            let place = place.and_then(|place| self.places.get(place));
            if let (Some(place), Some(said)) = (place, said_of(said)) {
                place.hear_say(&said);
            }
            return;
        }
        let (Some(from), Some(number)) = (
            body.get("from").and_then(Json::as_str),
            body.get("n").and_then(Json::as_u64),
        ) else {
            return;
        };
        if let Some(places) = body.get("places").and_then(Json::as_object) {
            let places = places.iter().filter(|(name, _)| valid_place(name).is_some());
            let places: HashMap<Arc<str>, u64> = places
                .filter_map(|(name, born)| Some((Arc::from(name.as_str()), born.as_u64()?)))
                .collect();
            let before = self.others.members.get(from);
            if before.is_some_and(|before| before.number >= number) {
                return;
            }
            for (name, place) in &mut self.places {
                let now_there = places.get(name);
                if now_there.is_none() {
                    place.changed |= place.elsewhere.remove(from).is_some();
                }
                // it has none of the people here from before it opened the place
                if before.and_then(|before| before.places.get(name)) != now_there {
                    place.told.remove(from);
                }
            }
            let other = Other {
                places,
                number,
                heard: now,
            };
            self.others.members.insert(from.to_string(), other);
            return;
        }
        let (Some(name), Some(people)) = (place, body.get("people").and_then(Json::as_array)) else {
            return;
        };
        // not from before it opened the place, nor from before it said that it has nobody there
        let since = self
            .others
            .members
            .get(from)
            .map(|other| other.places.get(name).copied().unwrap_or(other.number));
        if since.is_none_or(|since| number <= since) {
            return;
        }
        let Some(place) = self.places.get_mut(name) else {
            return;
        };
        let before = place.elsewhere.remove(from);
        if before.as_ref().is_some_and(|before| before.number >= number) {
            place.elsewhere.extend(before.map(|before| (from.to_string(), before)));
            return;
        }
        let known: HashMap<u32, &Person> = before
            .iter()
            .flat_map(|before| before.people.iter())
            .map(|person| (person.id, person))
            .collect();
        let taken: Vec<u32> = place.people().map(|person| person.id).collect();
        let id_of = |one: &Json| {
            one.get("id")
                .and_then(Json::as_u64)
                .and_then(|id| u32::try_from(id).ok())
        };
        let people = people.iter().take(limits.people).filter_map(|one| {
            let id = id_of(one).filter(|id| !taken.contains(id))?;
            person_of(one, known.get(&id).copied(), now)
        });
        let people: Vec<Person> = people.collect();
        place.elsewhere.insert(
            from.to_string(),
            Elsewhere {
                people,
                number,
                heard: now,
            },
        );
        place.changed = true;
    }
}
