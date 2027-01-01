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
//! Entity Watch in a cluster. Each member keeps the watches of the tabs whose sockets it has. A member with tabs says so
//! to the others, who then send it the keys of what is committed on them, joined into one message at each turn; with no
//! tabs anywhere else nothing is sent. A request of a tab whose socket is on another member sends what its render read
//! there. No message holds a record's values, but for the key of a row, sealed, where the member that has a list of it may have to
//! ask its database whether a user may see it.
//!
//! The lists of such a part stay with the member that rendered it ([`super::away`]): it says to the one with the socket that the part
//! is to look, and hears from it when the page has moved on. It has tabs too, for that.
//!
//! With its word that it has tabs a member says what the lists of their pages go by ([`Wanted`]): the names of fields, whose keyed
//! hashes the others then send with each row they write.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD_NO_PAD as BASE64;
use base64::Engine as _;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{
    AwayNews, AwayPart, Change, Credential, Focus, Form, Interest, Origin, Part, PeopleNews, Person, Present, Renderer,
    Shared, SharedChange, SharedRow, SharedRows, TabKey, Wanted, Watches,
};
use crate::cluster;
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;
use crate::notify::{self, TopicMessage, ENTITY_WATCH, FORM_DRAFT};

/// A member with tabs says so again this often,
const SAY_EVERY: Duration = Duration::from_secs(30);
/// and is taken to have none when it was not heard for this long.
const HEARD_WITHIN: Duration = Duration::from_secs(95);

/// The records of one message of who is here.
const RECORDS: usize = 500;

/// What this member knows of the others.
#[derive(Default)]
struct Others {
    /// Those with tabs: when each last said so, and the writes noted here for it.
    with_tabs: HashMap<String, (Instant, Interest)>,
    /// What this member last said of its own tabs.
    said: Option<(bool, Instant)>,
    /// The addresses of the live members as of the last turn.
    peers: Vec<String>,
    /// The members that have lists of tabs with sockets here, each with when it was last heard.
    renderers: HashMap<String, Instant>,
    /// Those of `with_tabs` whose last word this member may have missed.
    unheard: HashSet<String>,
    /// This member missed some messages and has not asked yet.
    missed: bool,
}

/// The entities of one member's word: a cluster has not nearly so many, and each costs a little.
const MOST_WANTED: usize = 10_000;

/// Kept with the factory, as its listener is.
struct Sharing {
    others: Mutex<Others>,
    _subscription: Option<notify::Subscription>,
}

/// Listen to the other members of the factory's cluster.
pub(crate) fn install(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    let listener: notify::Listener = Arc::new(move |message| {
        if message.origin_id == notify::origin_id() {
            return;
        }
        if let Some(factory) = weak.upgrade() {
            if let Some(facade) = factory.entity() {
                take(&factory, &facade, message);
            }
        }
    });
    let subscription = notify::subscribe(ENTITY_WATCH, listener)
        .map_err(|err| tracing::error!("Entity Watch hears no other member: {}", err.message()))
        .ok();
    factory.extension(move |_| Sharing {
        others: Mutex::default(),
        _subscription: subscription,
    });
}

fn sharing(factory: &ExecutionContextFactory) -> Option<Arc<Sharing>> {
    factory.extension_if_present::<Sharing>()
}

fn publish(facade: &EntityFacade, body: Json) {
    let message = TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: String::new(),
        body,
    };
    if let Err(err) = cluster::publish(facade, ENTITY_WATCH, &message) {
        tracing::warn!("Entity Watch: not told to the cluster: {}", err.message());
    }
}

/// Tell the member `member` alone what it would miss for good if it were lost. It goes to all as [`publish`] does, which tries
/// again and has a member it did not reach recover ([`cluster::recover_missed`]); the others drop it.
fn answer(facade: &EntityFacade, member: &str, mut body: Json) {
    body["target"] = json!(member);
    publish(facade, body);
}

/// Send `body` to the member `member` alone, once.
fn send(facade: &EntityFacade, member: &str, mut body: Json) -> bool {
    body["target"] = json!(member);
    let message = TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: crate::entity::uuid_v4().unwrap_or_default(),
        body,
    };
    // one that is not there: the tab's next socket is with another member, which finds the part missing
    let sent = cluster::send_to(facade, member, ENTITY_WATCH, &message);
    if let Err(err) = &sent {
        tracing::debug!("Entity Watch: not sent to {member}: {}", err.message());
    }
    sent.is_ok()
}

/// Tell the other members what there is to tell. For the host's turn, each time something waits and every few seconds.
pub fn turn(factory: &ExecutionContextFactory) {
    let (Some(facade), Some(sharing)) = (factory.entity(), sharing(factory)) else {
        return;
    };
    let watches = facade.watches();
    let peers = cluster::peer_addresses(factory);
    let Some(own) = cluster::member_id(&facade).filter(|_| !peers.is_empty()) else {
        let mut others = lock(&sharing.others);
        if others.said.is_some() || !others.with_tabs.is_empty() || !others.renderers.is_empty() {
            let gone = std::mem::take(&mut *others);
            watches.share(false);
            left(watches, gone.with_tabs.keys(), true);
            gone.with_tabs.keys().for_each(|member| watches.home_gone(member));
            gone.renderers
                .keys()
                .for_each(|member| watches.renderer_gone(member, None));
        }
        watches.among_others(false);
        return;
    };
    let tabs = watches.has_tabs();
    watches.among_others(tabs);
    let is_private = cluster::is_private_way(&peers);
    let (say, joins, missed) = {
        let mut others = lock(&sharing.others);
        let unheard = |heard: &Instant| heard.elapsed() >= HEARD_WITHIN;
        let gone: Vec<String> = others
            .with_tabs
            .iter()
            .filter(|(_, (heard, _))| unheard(heard))
            .map(|(member, _)| member.clone())
            .collect();
        others.with_tabs.retain(|member, _| !gone.contains(member));
        watches.share(!others.with_tabs.is_empty());
        left(watches, gone.iter(), others.with_tabs.is_empty());
        gone.iter().for_each(|member| watches.home_gone(member));
        others.renderers.retain(|member, heard| {
            let is_gone = unheard(heard);
            if is_gone {
                watches.renderer_gone(member, None);
            }
            !is_gone
        });
        // one that came, or came back, does not know of the tabs here
        let came = peers.iter().any(|peer| !others.peers.contains(peer));
        others.peers = peers;
        let joins = others.said.is_none();
        let say = match others.said {
            Some((said, at)) => said != tabs || (tabs && (came || at.elapsed() >= SAY_EVERY)),
            None => true,
        };
        if say {
            others.said = Some((tabs, Instant::now()));
        }
        (say, joins, std::mem::take(&mut others.missed))
    };
    // what the lists of a page go by that nobody else had yet is said at once
    let wants = watches.wants(say);
    if say || wants.is_some() {
        let mut word = json!({ "from": own, "tabs": tabs });
        if let Some(wants) = wants {
            word["lists"] = wants_json(&wants);
        }
        if joins {
            // the others may hold it for the one it was before it was started again, so it asks who has tabs
            word["asks"] = json!(true);
            if missed {
                // its tabs look again already
                word["again"] = json!(true);
            }
        }
        publish(&facade, word);
    }
    if let Some(shared) = watches.take_shared(is_private) {
        publish(&facade, shared_body(&own, &shared));
    }
}

/// This member missed some messages of others: it asks again who has tabs and what their lists go by, and says to those of whose lists
/// it did not know that, as it may have written rows of theirs meanwhile.
pub(crate) fn missed_some(factory: &ExecutionContextFactory) {
    if let Some(sharing) = sharing(factory) {
        let mut others = lock(&sharing.others);
        if others.with_tabs.is_empty() {
            // one that is heard of for the first time has its tabs look again anyway
            return;
        }
        others.said = None;
        others.missed = true;
        others.unheard = others.with_tabs.keys().cloned().collect();
    }
}

fn wants_json(wants: &[Wanted]) -> Json {
    let names = |names: &[Arc<str>]| names.iter().map(|name| Json::from(&**name)).collect::<Vec<Json>>();
    let wants = wants
        .iter()
        .map(|one| json!([&*one.entity, names(&one.fields), names(&one.seen_by), one.asks]));
    wants.collect()
}

fn wants_of(list: &[Json]) -> Vec<Wanted> {
    let names = |value: Option<&Json>| {
        let names = value.and_then(Json::as_array).into_iter().flatten();
        names.filter_map(Json::as_str).map(Arc::from).collect()
    };
    let wants = list.iter().take(MOST_WANTED).filter_map(|one| {
        Some(Wanted {
            entity: Arc::from(one.get(0)?.as_str()?),
            fields: names(one.get(1)),
            seen_by: names(one.get(2)),
            asks: one.get(3).and_then(Json::as_bool).unwrap_or_default(),
        })
    });
    wants.collect()
}

/// The members `gone` have no tabs any more; with none left nobody is told who is here.
fn left<'a>(watches: &Watches, gone: impl Iterator<Item = &'a String>, none_left: bool) {
    let mut any = false;
    for member in gone {
        watches.nobody_at(member);
        any = true;
    }
    if any && none_left {
        watches.announce_people(false);
    }
}

/// Take who has which record open since this was last asked: the other members are told of the people here, and the tabs
/// to tell are answered. For the host's turn.
#[must_use]
pub fn people(factory: &ExecutionContextFactory) -> Vec<PeopleNews> {
    let Some(facade) = factory.entity() else {
        return Vec::new();
    };
    let people = facade.watches().take_people();
    if let Some(own) = cluster::member_id(&facade).filter(|_| !people.share.is_empty()) {
        for present in people.share.chunks(RECORDS) {
            let list: Vec<Json> = present
                .iter()
                .map(|one| {
                    let users: Vec<Json> = one
                        .people
                        .iter()
                        .map(|one| json!([&*one.user, one.editing, one.read]))
                        .collect();
                    json!([one.key, users])
                })
                .collect();
            publish(&facade, json!({ "from": own, "people": list }));
        }
    }
    people.tabs
}

/// The records and people of another member's message.
fn present(list: &[Json]) -> Vec<Present> {
    list.iter()
        .filter_map(|one| {
            let users = one.get(1)?.as_array()?.iter();
            let people = users.filter_map(|user| {
                Some(Person {
                    user: Arc::from(user.get(0)?.as_str()?),
                    editing: user.get(1)?.as_bool()?,
                    read: user.get(2)?.as_bool()?,
                })
            });
            Some(Present {
                key: one.get(0)?.as_u64()?,
                people: people.collect(),
            })
        })
        .collect()
}

/// Whether the socket of the tab of `part` is with the member `member`, and that is another. Not when the factory is in no cluster,
/// and not of a terminal client's link, whose channel is in this process, whatever the member it was told before.
pub(super) fn is_elsewhere(facade: &EntityFacade, member: &str, part: &Part) -> bool {
    let is_link = matches!(part.credential, Credential::Link(_));
    !is_link && !member.is_empty() && cluster::member_id(facade).is_some_and(|own| own != member)
}

/// Send what a render here read to the member `member`, which has the tab's socket ([`is_elsewhere`]); `holds` is whether lists of
/// it are held here. False when that member is not there.
pub(super) fn send_part(
    facade: &EntityFacade,
    member: &str,
    part: &Part,
    seen: &super::read::Seen,
    holds: bool,
) -> bool {
    let watches = facade.watches();
    let mut records: HashMap<u32, Vec<u64>> = HashMap::new();
    for (key, entity) in seen.records() {
        records.entry(*entity).or_default().push(*key);
    }
    let records: Vec<Json> = records
        .into_iter()
        .map(|(entity, keys)| json!([&*watches.name(entity), keys]))
        .collect();
    let (session, key) = match &part.credential {
        Credential::Session(id) => (Some(&**id), None),
        Credential::LoginKey(hash) => (None, Some(&**hash)),
        Credential::Link(_) => return false,
    };
    let body = json!({
        "user": &*part.key.user, "tab": &*part.key.tab, "session": session, "key": key,
        "scope": &*part.scope, "load": part.load, "age": watches.age_of(seen), "records": records,
        "focus": seen.focus().iter()
            .map(|focus| json!([&*focus.entity, &*focus.id, focus.key, focus.viewers, focus.read]))
            .collect::<Vec<Json>>(),
        "forms": seen.forms().iter().map(|form| form_json(form)).collect::<Vec<Json>>(),
        "from": cluster::member_id(facade), "holds": holds, "unheld": seen.is_unheld(),
    });
    send(facade, member, body)
}

/// Tell the members with the sockets of tabs whose lists are here what there is to say of those, and the members with lists of the
/// tabs here which parts are gone. For the host's turn, after [`Watches::take_news`].
pub fn tell_away(factory: &ExecutionContextFactory) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let word = facade.watches().take_away();
    let Some(own) = cluster::member_id(&facade).filter(|_| !word.is_empty()) else {
        return;
    };
    for (home, news) in by_member(word.news) {
        for news in news.chunks(RECORDS) {
            let looks: Vec<Json> = news.iter().map(look_json).collect();
            answer(&facade, &home, json!({ "from": own, "looks": looks }));
        }
    }
    for (member, parts) in by_member(word.left) {
        for parts in parts.chunks(RECORDS) {
            // when it is lost they go at their time
            let left: Vec<Json> = parts.iter().map(away_json).collect();
            send(&facade, &member, json!({ "from": own, "left": left }));
        }
    }
}

fn by_member<T>(said: Vec<(Arc<str>, T)>) -> HashMap<Arc<str>, Vec<T>> {
    let mut out: HashMap<Arc<str>, Vec<T>> = HashMap::new();
    for (member, one) in said {
        out.entry(member).or_default().push(one);
    }
    out
}

fn away_json(part: &AwayPart) -> Json {
    json!([&*part.key.user, &*part.key.tab, &*part.scope, part.load])
}

fn away_of(part: &Json) -> Option<AwayPart> {
    let text = |at: usize| part.get(at).and_then(Json::as_str).map(Arc::from);
    Some(AwayPart {
        key: TabKey {
            user: text(0)?,
            tab: text(1)?,
        },
        scope: text(2)?,
        load: part.get(3)?.as_u64()?,
    })
}

/// The part, what there is to say of it (1 changed, 2 by the tab itself, 4 watched no more) and the documents that were saved.
fn look_json(news: &AwayNews) -> Json {
    let said = u8::from(news.changed) | (u8::from(news.own) << 1) | (u8::from(news.lapsed) << 2);
    let documents: Vec<Json> = news.documents.iter().map(|name| Json::from(&**name)).collect();
    json!([away_json(&news.part), said, documents])
}

fn look_of(look: &Json) -> Option<AwayNews> {
    let said = look.get(1)?.as_u64()?;
    let documents = look.get(2).and_then(Json::as_array).into_iter().flatten();
    Some(AwayNews {
        part: away_of(look.get(0)?)?,
        changed: said & 1 != 0,
        own: said & 2 != 0,
        lapsed: said & 4 != 0,
        documents: documents.filter_map(Json::as_str).map(Arc::from).collect(),
    })
}

pub(crate) fn form_json(form: &Form) -> Json {
    let fields: Vec<Json> = form
        .fields
        .iter()
        .map(|(name, kind)| json!([&**name, &**kind]))
        .collect();
    json!([form.key, form.record, &*form.entity, &*form.id, fields])
}

fn form_of(form: &Json) -> Option<Form> {
    let text = |value: &Json| value.as_str().map(Arc::from);
    let fields = form.get(4)?.as_array()?.iter();
    Some(Form {
        key: form.get(0)?.as_u64()?,
        record: form.get(1)?.as_u64()?,
        entity: text(form.get(2)?)?,
        id: text(form.get(3)?)?,
        fields: fields
            .filter_map(|field| Some((text(field.get(0)?)?, text(field.get(1)?)?)))
            .collect(),
    })
}

/// Whether another member of the cluster has tabs open that may share a form's draft with those here: none over the notify
/// transport ([`notify::FORM_DRAFT`]).
#[must_use]
pub fn drafts_are_shared(factory: &ExecutionContextFactory) -> bool {
    let with_tabs = sharing(factory).is_some_and(|sharing| !lock(&sharing.others).with_tabs.is_empty());
    with_tabs && !cluster::reached_by_notify(factory)
}

/// Take it that another member has tabs, as after its word, for a test of what is sent to it.
#[cfg(any(test, feature = "test-support"))]
pub fn with_tabs_for_test(factory: &Arc<ExecutionContextFactory>) {
    if sharing(factory).is_none() {
        install(factory);
    }
    if let (Some(facade), Some(sharing)) = (factory.entity(), sharing(factory)) {
        let interest = facade.watches().take_interest();
        lock(&sharing.others)
            .with_tabs
            .insert("another".to_string(), (Instant::now(), interest));
    }
}

/// Send `body` of a form's draft to the other members.
pub fn publish_draft(facade: &EntityFacade, body: Json) {
    let message = TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: String::new(),
        body,
    };
    if let Err(err) = cluster::publish(facade, FORM_DRAFT, &message) {
        tracing::warn!("A form's draft was not told to the cluster: {}", err.message());
    }
}

fn shared_body(own: &str, shared: &Shared) -> Json {
    let changes: Vec<Json> = shared
        .changes
        .iter()
        .map(|one| {
            let Change { origin, fields } = &*one.change;
            let names = |names: &[Arc<str>]| names.iter().map(|name| Json::from(&**name)).collect::<Vec<Json>>();
            json!({
                "user": origin.user.as_deref(), "tab": origin.tab.as_deref(), "document": origin.document.as_deref(),
                "run": origin.run.as_deref(), "loginKey": origin.login_key.as_deref(),
                "fields": names(fields), "keys": one.keys, "entities": names(&one.entities),
                "written": names(&one.written), "unknown": names(one.unknown.as_deref().unwrap_or_default()),
                "rows": one.rows.iter().map(rows_json).collect::<Vec<Json>>(),
            })
        })
        .collect();
    let salt = shared.salt.as_ref().map(|salt| BASE64.encode(salt));
    json!({ "from": own, "all": shared.all, "changes": changes, "salt": salt })
}

/// A row takes a place for its record's key, one for what was done to it, the hashes, and its own key where that is sent. A hash that
/// is not sure is in a list of its own.
fn rows_json(of: &SharedRows) -> Json {
    let names = |names: &[Arc<str>]| names.iter().map(|name| Json::from(&**name)).collect::<Vec<Json>>();
    let hash = |hash: &Option<(u64, bool)>| match hash {
        None => Json::Null,
        Some((hash, true)) => json!(hash),
        Some((hash, false)) => json!([hash]),
    };
    let hashes = |of: &[Option<(u64, bool)>]| of.iter().map(hash).collect::<Vec<Json>>();
    let row = |row: &SharedRow| {
        let done = u8::from(row.made) | (u8::from(row.gone) << 1);
        let mut out = json!([row.record, done, hashes(&row.is), hashes(&row.was)]);
        if let (Some(key), Json::Array(out)) = (&row.key, &mut out) {
            out.push(Json::from(BASE64.encode(key)));
        }
        out
    };
    json!({
        "entity": &*of.entity, "written": of.written.as_deref().map(names), "fields": names(&of.fields),
        "rows": of.rows.iter().map(row).collect::<Vec<Json>>(),
    })
}

fn rows_of(body: &Json) -> Option<SharedRows> {
    let hash = |hash: &Json| match hash {
        Json::Array(one) => one.first().and_then(Json::as_u64).map(|hash| (hash, false)),
        hash => hash.as_u64().map(|hash| (hash, true)),
    };
    let hashes = |of: Option<&Json>| {
        let of = of.and_then(Json::as_array).into_iter().flatten();
        of.map(hash).collect()
    };
    let rows = list(body, "rows").iter().filter_map(|row| {
        let done = row.get(1)?.as_u64()?;
        Some(SharedRow {
            record: row.get(0)?.as_u64()?,
            made: done & 1 != 0,
            gone: done & 2 != 0,
            is: hashes(row.get(2)),
            was: hashes(row.get(3)),
            key: row
                .get(4)
                .and_then(Json::as_str)
                .and_then(|key| BASE64.decode(key).ok()),
        })
    });
    Some(SharedRows {
        entity: text(body, "entity")?,
        written: body
            .get("written")
            .filter(|names| names.is_array())
            .map(|_| names(body, "written")),
        fields: names(body, "fields"),
        rows: rows.collect(),
    })
}

fn text(body: &Json, name: &str) -> Option<Arc<str>> {
    body.get(name).and_then(Json::as_str).map(Arc::from)
}

fn list<'a>(body: &'a Json, name: &str) -> &'a [Json] {
    body.get(name).and_then(Json::as_array).map_or(&[], Vec::as_slice)
}

fn names(body: &Json, name: &str) -> Vec<Arc<str>> {
    list(body, name)
        .iter()
        .filter_map(Json::as_str)
        .map(Arc::from)
        .collect()
}

fn keys(values: &[Json]) -> impl Iterator<Item = u64> + '_ {
    values.iter().filter_map(Json::as_u64)
}

/// Take another member's message.
fn take(factory: &ExecutionContextFactory, facade: &EntityFacade, message: &TopicMessage) {
    let body = &message.body;
    let watches = facade.watches();
    if body.get("target").is_some() && !cluster::for_this_member(factory, message) {
        return;
    }
    // a member that was started again is another one to the lists that it had
    let renderer = text(body, "from").map(|member| Renderer {
        member,
        run: Arc::from(&*message.origin_id),
    });
    if body.get("scope").is_some() {
        let holds = body.get("holds").and_then(Json::as_bool).unwrap_or_default();
        let renderer = renderer.filter(|_| holds);
        if let (Some(renderer), Some(sharing)) = (&renderer, sharing(factory)) {
            let member = renderer.member.to_string();
            lock(&sharing.others).renderers.insert(member, Instant::now());
        }
        take_part(watches, body, renderer);
        return;
    }
    let Some(renderer) = renderer else {
        return;
    };
    if body.get("looks").is_some() {
        let looks = list(body, "looks").iter().filter_map(look_of).collect();
        let refused = watches.hear_away(&renderer, looks);
        if refused > 0 {
            tracing::warn!(
                "Entity Watch: refused what {} says of {refused} parts of pages that it did not render",
                renderer.member
            );
        }
        return;
    }
    if body.get("left").is_some() {
        let left: Vec<AwayPart> = list(body, "left").iter().filter_map(away_of).collect();
        watches.let_go(&renderer.member, &left);
        return;
    }
    if body.get("unheard").is_some() {
        watches.unheard(&names(body, "unheard"));
        return;
    }
    let from = Arc::clone(&renderer.member);
    if let (Some(tabs), Some(sharing)) = (body.get("tabs").and_then(Json::as_bool), sharing(factory)) {
        let is = |name: &str| body.get(name).and_then(Json::as_bool).unwrap_or_default();
        let (asks, again) = (is("asks"), is("again"));
        watches.renderer_gone(&from, Some(&renderer.run));
        let (new, is_unheard) = {
            let mut others = lock(&sharing.others);
            if let Some(heard) = others.renderers.get_mut(&*from) {
                *heard = Instant::now();
            }
            if tabs {
                let heard = (Instant::now(), watches.take_interest());
                let is_unheard = others.unheard.remove(&*from);
                let new = others.with_tabs.insert(from.to_string(), heard).is_none();
                watches.share(true);
                if new || is_unheard {
                    watches.announce_people(true);
                }
                (new, is_unheard)
            } else {
                let gone = others.with_tabs.remove_entry(&*from).map(|(member, _)| member);
                watches.share(!others.with_tabs.is_empty());
                left(watches, gone.iter(), others.with_tabs.is_empty());
                (false, false)
            }
        };
        // of one of an earlier version nothing is known
        let unknown = match tabs {
            true => watches.wanted_by(facade, &from, wants_of(list(body, "lists"))),
            false => Vec::new(),
        };
        let own = cluster::member_id(facade).unwrap_or_default();
        if new || (tabs && asks && !again) {
            // what was committed here before its word came was kept for nobody
            answer(facade, &from, json!({ "from": own, "all": true }));
        } else if is_unheard && !unknown.is_empty() {
            answer(
                facade,
                &from,
                json!({ "from": own, "unheard": unknown.iter().map(|name| &**name).collect::<Vec<&str>>() }),
            );
        }
        if asks && watches.has_tabs() {
            let wants = wants_json(&watches.wanted());
            answer(facade, &from, json!({ "from": own, "tabs": true, "lists": wants }));
        }
        return;
    }
    if body.get("people").is_some() {
        watches.people_elsewhere(&from, present(list(body, "people")));
        return;
    }
    let changes = list(body, "changes").iter().map(|one| SharedChange {
        change: Arc::new(Change {
            origin: Origin {
                user: text(one, "user"),
                tab: text(one, "tab"),
                document: text(one, "document"),
                run: text(one, "run"),
                login_key: text(one, "loginKey"),
            },
            fields: names(one, "fields"),
        }),
        keys: keys(list(one, "keys")).collect(),
        entities: names(one, "entities"),
        // none from a member of an earlier version
        written: names(one, "written"),
        rows: list(one, "rows").iter().filter_map(rows_of).collect(),
        unknown: one.get("unknown").map(|_| names(one, "unknown")),
    });
    let shared = Shared {
        changes: changes.collect(),
        salt: text(body, "salt").and_then(|salt| BASE64.decode(&*salt).ok()),
        all: body.get("all").and_then(Json::as_bool).unwrap_or_default(),
    };
    watches.receive(facade, &shared);
}

/// Register what a render on another member read for a tab whose socket is here; `renderer` is that member when it has lists of it.
fn take_part(watches: &Watches, body: &Json, renderer: Option<Renderer>) {
    let number = |name: &str| body.get(name).and_then(Json::as_u64);
    let credential = match (text(body, "session"), text(body, "key")) {
        (Some(id), _) => Credential::Session(id),
        (None, Some(hash)) => Credential::LoginKey(hash),
        (None, None) => return,
    };
    let (Some(user), Some(tab), Some(scope)) = (text(body, "user"), text(body, "tab"), text(body, "scope")) else {
        return;
    };
    let mut records = Vec::new();
    for one in list(body, "records") {
        if let (Some(name), Some(Json::Array(found))) = (one.get(0).and_then(Json::as_str), one.get(1)) {
            let entity = watches.number(name);
            records.extend(keys(found).map(|key| (key, entity)));
        }
    }
    let focus = list(body, "focus").iter().filter_map(|one| {
        Some(Focus {
            entity: Arc::from(one.get(0)?.as_str()?),
            id: Arc::from(one.get(1)?.as_str()?),
            key: one.get(2)?.as_u64()?,
            viewers: one.get(3)?.as_bool()?,
            read: one.get(4)?.as_bool()?,
        })
    });
    let forms = list(body, "forms").iter().filter_map(form_of).map(Arc::new).collect();
    let seen = watches
        .seen_elsewhere(records, focus.collect(), number("age").unwrap_or_default())
        .with_forms(forms)
        .or_unheld(body.get("unheld").and_then(Json::as_bool).unwrap_or_default());
    let part = Part {
        key: TabKey { user, tab },
        credential,
        scope,
        load: number("load").unwrap_or_default(),
    };
    match renderer {
        Some(renderer) => watches.register_from(renderer, part, seen),
        None => watches.register(part, seen),
    };
}
