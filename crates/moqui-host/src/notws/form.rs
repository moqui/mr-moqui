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

//! A form filled in by several people together (docs/logic/Entity-Watch.md, Editing a form together): JSON frames with
//! `form` on the notification socket. A tab sends `join`, `set`, `record`, `focus`, `saving`, `saved` and `leave`, and gets
//! `joined` (the draft, and which fields it shares), `set`, `ack`, `peers`, `saving`, `saved`, `open` (others share a form it
//! shows) and `left`. A field with a longer text is sent with the texts it was made of ([`line_of`]), or as what was changed in the
//! last that was answered, and the room alone puts the texts of all together ([`long`]).
//!
//! What a tab may send and is sent goes by what its own page let its user edit, as Entity Watch keeps it
//! ([`moqui_core::watch::Form`]), and for no longer than [`FRESH`] after the page was read with the user's access: the page
//! reads itself again while it shares a form. The others are told of by a mark, which `/watchPeople` names to those who may
//! know them. A draft is in memory alone, and goes to the other members of a cluster on the topic `form-draft`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use moqui_collab::form::{
    allowed, edited, Draft, Edit, Edited, Entry, Heard, Item, Line, Named, NotEdited, Version, LONG, MAX_LINE,
    MAX_VALUE,
};
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::notify::{self, TopicMessage, FORM_DRAFT};
use moqui_core::watch::{cluster, form_number, form_text, valid_tab, Shown, TabKey, Watches};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{push_to_socket, take, Bucket, Slot};

/// How long a page's word on what its user may edit is good for. The page reads itself again every two minutes meanwhile.
const FRESH: Duration = Duration::from_secs(200);
/// How long a room nobody is in keeps its draft, for a tab that comes back from a reload or a lost connection.
const EMPTY_FOR: Duration = Duration::from_secs(45);
/// The longest a save is waited for.
const SAVE_FOR: Duration = Duration::from_secs(20);
/// How often a minute a socket may say that it saved, apart from the rate of its other frames: two a second, for all the
/// forms its pages have open.
const SAVES_PER_MINUTE: u32 = 120;
/// How often a member of the cluster says again who is in its rooms, and how long that holds.
const SAY_EVERY: Duration = Duration::from_secs(10);
const HEARD_WITHIN: Duration = Duration::from_secs(30);
/// The longest a joining tab waits for the draft the other members of the cluster have.
const ASK_FOR: Duration = Duration::from_secs(2);
/// The tabs in one room here.
const MAX_MEMBERS: usize = 50;
/// The places of a longer text one frame may change.
const MAX_PLACES: usize = 300;
/// The bytes of the texts of one line, as so many of the longest.
const MOST_WHOLE: usize = 4;
/// The bytes of one frame: a value and what names it.
const MAX_FRAME: usize = MAX_VALUE * 2;
/// How a value may be written that every page knows. One that knows others says so as it joins (`kinds`): the script of a page
/// that was open over an update has only these, and is told of no field it could not write.
const FIRST_KINDS: [&str; 7] = ["text", "plain", "number", "long", "choice", "choices", "instant"];

/// A tab in a room.
struct Member {
    tab: TabKey,
    socket: u64,
    mark: u64,
    /// The field its user is in; empty for none.
    field: String,
    /// How its page can write a value: the first words of a field's kind.
    kinds: Vec<String>,
    /// Which load of its page it showed as it joined, when it said so.
    load: Option<u64>,
    /// The number of its join, which the answer names.
    join: Option<u64>,
    /// It has the draft: not before the other members of the cluster answered, and not after its queue was full.
    told: bool,
}

/// Those in a room on another member of the cluster, each with the field they are in.
struct Elsewhere {
    peers: Vec<(u64, String)>,
    heard: Instant,
}

struct Room {
    draft: Draft,
    /// When the draft was begun, in milliseconds, after which its versions count: what a tab knows of an earlier one, of
    /// before a restart or a time with nobody in the room, says nothing of this.
    began: u64,
    /// What each short field was saved with, by the version that was: a tab that was away then hears of it.
    saved: BTreeMap<String, (Json, Version)>,
    /// The record the form is about.
    record: u64,
    members: Vec<Member>,
    elsewhere: HashMap<String, Elsewhere>,
    /// The number of the last change each tab made here of each short field, for one that lost its connection before the answer.
    arrived: HashMap<TabKey, BTreeMap<String, u64>>,
    /// Whose save is on its way, from which socket here, and until when it is waited for.
    saving: Option<(u64, Option<u64>, Instant)>,
    /// When the other members were asked for their draft.
    asked: Option<Instant>,
    /// Since when nobody is in it here.
    empty: Option<Instant>,
    said: Instant,
}

impl Room {
    fn new(member: u32, record: u64) -> Self {
        let began = u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or_default();
        Self {
            draft: Draft::new(member).begun_at(began),
            began,
            saved: BTreeMap::new(),
            record,
            members: Vec::new(),
            elsewhere: HashMap::new(),
            arrived: HashMap::new(),
            saving: None,
            asked: None,
            empty: Some(Instant::now()),
            said: Instant::now(),
        }
    }

    fn at(&mut self, tab: &TabKey) -> Option<&mut Member> {
        self.members.iter_mut().find(|member| member.tab == *tab)
    }

    /// The change `no` of a field the tab made is in the draft.
    fn arrives(&mut self, tab: &TabKey, field: &str, no: Option<u64>) {
        let Some(no) = no else { return };
        if self.arrived.len() > MAX_MEMBERS * 4 {
            let members: Vec<&TabKey> = self.members.iter().map(|member| &member.tab).collect();
            self.arrived.retain(|tab, _| members.contains(&tab));
        }
        let fields = self.arrived.entry(tab.clone()).or_default();
        fields.insert(field.to_string(), no);
    }

    /// The fields were saved as they were at these versions.
    fn save(&mut self, saved: &[(String, Version)]) {
        let held = self.draft.entries().filter_map(|(field, entry)| {
            let (_, version) = saved.iter().find(|(name, _)| name == field)?;
            let value = entry
                .value
                .clone()
                .filter(|_| entry.kind != LONG && entry.version <= *version)?;
            Some((field.to_string(), (value, entry.version)))
        });
        let held: Vec<_> = held.collect();
        self.saved.extend(held);
        self.draft.saved(saved);
    }

    /// What a field was saved with, while nothing was typed in it since.
    fn saved_value(&self, field: &str, entry: &Entry) -> Option<Json> {
        if entry.kind == LONG {
            return self.draft.text(field).filter(|_| entry.value.is_none()).map(Json::from);
        }
        let (value, version) = self.saved.get(field)?;
        (entry.value.is_none() && *version == entry.version).then(|| value.clone())
    }

    fn anyone(&self) -> bool {
        !self.members.is_empty() || self.elsewhere.values().any(|there| !there.peers.is_empty())
    }

    /// Everyone in the room but the tab `except`, each mark with the field they are in.
    fn peers<'a>(&'a self, except: Option<&'a TabKey>) -> impl Iterator<Item = (u64, &'a str)> + 'a {
        let here = self
            .members
            .iter()
            .filter(move |member| Some(&member.tab) != except)
            .map(|member| (member.mark, member.field.as_str()));
        let there = self.elsewhere.values().flat_map(|there| there.peers.iter());
        here.chain(there.map(|(mark, field)| (*mark, field.as_str())))
    }
}

/// The rooms of a factory, by their forms' keys.
#[derive(Default)]
struct Rooms {
    rooms: Mutex<HashMap<u64, Room>>,
    subscription: OnceLock<notify::Subscription>,
}

fn rooms(factory: &ExecutionContextFactory) -> Arc<Rooms> {
    factory.extension(|_| Rooms::default())
}

/// Hear of the other members' drafts for as long as the factory is.
pub(super) fn start(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    let listener: notify::Listener = Arc::new(move |message| {
        if message.origin_id == notify::origin_id() {
            return;
        }
        if let Some(factory) = weak.upgrade() {
            if let Some(facade) = factory.entity() {
                hear(&factory, &facade, message);
            }
        }
    });
    match notify::subscribe(FORM_DRAFT, listener) {
        Ok(subscription) => {
            let _ = rooms(factory).subscription.set(subscription);
        }
        Err(err) => tracing::error!("Forms are not edited together across the cluster: {}", err.message()),
    }
}

/// What a room is worked on with: the registry that says what a tab may edit, and how to reach the cluster.
struct At<'a> {
    factory: &'a ExecutionContextFactory,
    facade: &'a EntityFacade,
    key: u64,
}

impl At<'_> {
    fn watches(&self) -> &Watches {
        self.facade.watches()
    }

    /// The form as the tab shows it, when what its user may edit was read lately.
    fn shown(&self, tab: &TabKey, socket: u64) -> Option<Shown> {
        let shown = self.watches().form_of(tab, socket, self.key)?;
        (u128::from(shown.age) < FRESH.as_millis()).then_some(shown)
    }

    fn own(&self) -> String {
        moqui_core::cluster::member_id(self.facade).unwrap_or_default()
    }

    /// Tell the other members of the cluster.
    fn publish(&self, mut body: Json) {
        if cluster::drafts_are_shared(self.factory) {
            body["key"] = json!(self.key);
            body["from"] = json!(self.own());
            cluster::publish_draft(self.facade, body);
        }
    }

    /// Send the frame `body` answers for each tab in the room but `except`, when it answers one. A tab that no longer
    /// shows the form, or whose user's access was not read again, is out; one whose queue is full is told all when it
    /// can be.
    fn send(&self, room: &mut Room, except: Option<&TabKey>, body: impl Fn(&Member, &Shown) -> Option<Json>) {
        let mut out = Vec::new();
        for member in &mut room.members {
            if !member.told || Some(&member.tab) == except {
                continue;
            }
            match self.shown(&member.tab, member.socket) {
                Some(shown) => {
                    if let Some(frame) = body(member, &shown) {
                        member.told = self.push(member.socket, &member.tab, frame);
                    }
                }
                None => out.push(member.tab.clone()),
            }
        }
        for tab in out {
            self.out(room, &tab, "lapsed");
        }
    }

    fn push(&self, socket: u64, tab: &TabKey, mut frame: Json) -> bool {
        frame["tab"] = json!(&*tab.tab);
        frame["key"] = json!(form_text(self.key));
        push_to_socket(socket, frame.to_string())
    }

    /// The tab leaves the room, told why unless it said so itself.
    fn out(&self, room: &mut Room, tab: &TabKey, why: &str) {
        let Some(at) = room.members.iter().position(|member| member.tab == *tab) else {
            return;
        };
        let member = room.members.remove(at);
        if !why.is_empty() {
            self.push(member.socket, tab, json!({ "form": "left", "why": why }));
        }
        if room.saving.is_some_and(|(_, socket, _)| socket == Some(member.socket)) {
            self.save_over(room);
        }
        if room.members.is_empty() {
            room.empty = Some(Instant::now());
        }
        self.tell_peers(room);
    }

    /// The save that was waited for is over, with nothing said of it.
    fn save_over(&self, room: &mut Room) {
        room.saving = None;
        self.send(room, None, |_, _| {
            Some(json!({ "form": "saved", "ok": false, "fields": {} }))
        });
        self.publish(json!({ "op": "saved", "ok": false, "fields": {} }));
    }

    /// Who is in the room, to those in it and to the other members of the cluster.
    fn tell_peers(&self, room: &mut Room) {
        self.tell_peers_here(room);
        self.say_peers(room);
    }

    fn tell_peers_here(&self, room: &mut Room) {
        let all: Vec<(Option<TabKey>, u64, String)> = room
            .members
            .iter()
            .map(|member| (Some(member.tab.clone()), member.mark, member.field.clone()))
            .chain(
                room.elsewhere
                    .values()
                    .flat_map(|there| there.peers.iter())
                    .map(|(mark, field)| (None, *mark, field.clone())),
            )
            .collect();
        self.send(room, None, |member, shown| {
            let others = all.iter().filter(|(tab, ..)| tab.as_ref() != Some(&member.tab));
            let peers = others.map(|(_, mark, field)| peer(shown, *mark, field));
            Some(json!({ "form": "peers", "peers": peers.collect::<Vec<Json>>() }))
        });
    }

    fn say_peers(&self, room: &mut Room) {
        room.said = Instant::now();
        let peers: Vec<Json> = room
            .members
            .iter()
            .map(|member| json!([member.mark, member.field]))
            .collect();
        self.publish(json!({ "op": "peers", "record": room.record, "peers": peers }));
    }

    /// Give a tab in the room the draft, as far as its user may edit it.
    fn give(&self, room: &mut Room, tab: &TabKey) {
        let Some(at) = room.members.iter().position(|member| member.tab == *tab) else {
            return;
        };
        let socket = room.members[at].socket;
        let Some(shown) = self.shown(tab, socket) else {
            self.out(room, tab, "lapsed");
            return;
        };
        let kinds = &room.members[at].kinds;
        let knows = |kind: &str| kinds.iter().any(|one| Some(one.as_str()) == kind.split(' ').next());
        let fields: BTreeMap<&str, &str> = shown
            .form
            .fields
            .iter()
            .map(|(name, kind)| (&**name, &**kind))
            .filter(|(_, kind)| knows(kind))
            .collect();
        let shares = |field: &str, entry: &Entry| fields.get(field) == Some(&entry.kind.as_str());
        let values: BTreeMap<&str, Json> = room
            .draft
            .unsaved()
            .filter(|(field, _, entry)| shares(field, entry))
            .map(|(field, value, entry)| (field, json!([value, entry.version.to_string()])))
            .collect();
        // what is saved, which a tab that comes back is not to send as unsaved, by name and with the value it was saved with
        let is_saved = |(field, entry): &(&str, &Entry)| entry.value.is_none() && shares(field, entry);
        let saved: Vec<&str> = room.draft.entries().filter(is_saved).map(|(field, _)| field).collect();
        let kept: BTreeMap<&str, Json> = room
            .draft
            .entries()
            .filter(is_saved)
            .filter_map(|(field, entry)| {
                let value = room.saved_value(field, entry)?;
                Some((field, json!([value, entry.version.to_string()])))
            })
            .collect();
        let arrived = room.arrived.get(tab);
        let peers: Vec<Json> = room
            .peers(Some(tab))
            .map(|(mark, field)| peer(&shown, mark, field))
            .collect();
        // one who comes again while their own save is on its way does not wait for it
        let saving = room.saving.filter(|(mark, ..)| *mark != room.members[at].mark);
        let saving = saving.map(|(mark, ..)| form_text(mark));
        let frame = json!({
            "form": "joined", "mark": form_text(room.members[at].mark), "fields": fields, "values": values, "saved": saved, "peers": peers,
            "saving": saving, "kept": kept, "arrived": arrived, "draft": room.began.to_string(), "old": shown.is_old(room.members[at].load),
            "join": room.members[at].join,
        });
        room.members[at].told = self.push(socket, tab, frame);
    }

    /// Tell each tab here that shows the form and is not in its room that others share it.
    fn offer(&self, room: &Room, tabs: &[(TabKey, u64)]) {
        for (tab, socket) in tabs {
            if room.members.iter().any(|member| member.tab == *tab) {
                continue;
            }
            let marks: Vec<String> = room.peers(None).map(|(mark, _)| form_text(mark)).collect();
            self.push(*socket, tab, json!({ "form": "open", "peers": marks }));
        }
    }

    fn offer_to_all(&self, room: &Room) {
        self.offer(room, &self.watches().tabs_with_form(self.key));
    }

    /// Send a value to those in the room who may edit its field.
    fn send_value(&self, room: &mut Room, except: Option<&TabKey>, field: &str, entry: &Entry, mark: Option<u64>) {
        self.send(room, except, |_, shown| {
            (shown.form.kind(field) == Some(entry.kind.as_str())).then(|| {
                json!({ "form": "set", "field": field, "value": entry.value, "version": entry.version.to_string(),
                    "by": mark.map(form_text) })
            })
        });
    }

    /// Tell those in the room what was saved. The `tab` that says so is told what of that holds (`own`).
    fn send_saved(&self, room: &mut Room, tab: Option<&TabKey>, mark: u64, ok: bool, saved: &[(String, Version)]) {
        self.send(room, None, |member, shown| {
            let own = Some(&member.tab) == tab;
            let fields: BTreeMap<&str, String> = saved
                .iter()
                .filter(|(field, _)| shown.form.kind(field).is_some())
                .map(|(field, version)| (field.as_str(), version.to_string()))
                .collect();
            let frame = json!({ "form": "saved", "ok": ok, "own": own, "by": form_text(mark), "fields": fields });
            (!own || !saved.is_empty()).then_some(frame)
        });
    }
}

/// One of the others as a tab is told of them: the field they are in only when it may edit that one too.
fn peer(shown: &Shown, mark: u64, field: &str) -> Json {
    json!([
        form_text(mark),
        if shown.form.kind(field).is_some() { field } else { "" }
    ])
}

/// Take the text frame `text` when it is a tab's word on a form filled in together.
pub(super) fn handle(factory: &Arc<ExecutionContextFactory>, slot: &Arc<Slot>, text: &str) -> bool {
    if !text.starts_with("{\"form\":") || text.len() > MAX_FRAME {
        return false;
    }
    let Ok(message) = serde_json::from_str::<Json>(text) else {
        return false;
    };
    take_message(factory, slot.id, &slot.user_id, &message)
}

/// Take a tab's word on a form, from the socket or the terminal's link `id` of the user `user_id`. False when it is none.
pub(super) fn take_message(factory: &Arc<ExecutionContextFactory>, id: u64, user_id: &str, message: &Json) -> bool {
    let word = |name: &str| message.get(name).and_then(Json::as_str);
    let (Some(kind), Some(tab), Some(key)) = (
        word("form"),
        word("tab").filter(|tab| valid_tab(tab)),
        word("key").and_then(form_number),
    ) else {
        return false;
    };
    let Some(facade) = factory.entity() else {
        return true;
    };
    let tab = TabKey {
        user: Arc::from(user_id),
        tab: Arc::from(tab),
    };
    let at = At {
        factory,
        facade: &facade,
        key,
    };
    let caps = super::PresenceCaps::of(factory);
    static UPDATES: OnceLock<Mutex<HashMap<u64, Bucket>>> = OnceLock::new();
    static SAVES: OnceLock<Mutex<HashMap<u64, Bucket>>> = OnceLock::new();
    let may = match kind {
        "join" => super::join_allowed(id, user_id, &caps),
        // what ends something is always taken
        "leave" => true,
        "saved" => take(SAVES.get_or_init(Default::default), &id, SAVES_PER_MINUTE),
        _ => take(UPDATES.get_or_init(Default::default), &id, caps.updates_per_minute),
    };
    if !may {
        at.push(id, &tab, json!({ "form": "busy", "field": word("field") }));
        return true;
    }
    if !facade.watches().enabled() || !facade.watches().settings().co_edit {
        at.push(id, &tab, json!({ "form": "left", "why": "off" }));
        return true;
    }
    let held = rooms(factory);
    let mut held = lock(&held.rooms);
    if kind == "join" {
        let kinds = message.get("kinds").and_then(Json::as_array);
        let kinds = kinds.map(|kinds| {
            kinds
                .iter()
                .filter_map(Json::as_str)
                .take(50)
                .map(str::to_string)
                .collect()
        });
        let kinds = kinds.unwrap_or_else(|| FIRST_KINDS.map(str::to_string).into());
        let member = Member {
            tab,
            socket: id,
            mark: 0,
            field: String::new(),
            kinds,
            load: message.get("load").and_then(Json::as_u64),
            join: message.get("no").and_then(Json::as_u64),
            told: false,
        };
        join(&at, &mut held, member);
        return true;
    }
    let Some(room) = held.get_mut(&key) else {
        at.push(id, &tab, json!({ "form": "left", "why": "gone" }));
        return true;
    };
    // the tab's own place in the room, taken on this socket
    if !room
        .members
        .iter()
        .any(|member| member.tab == tab && member.socket == id)
    {
        at.push(id, &tab, json!({ "form": "left", "why": "gone" }));
        return true;
    }
    match kind {
        "set" => set(&at, room, &tab, id, message),
        "record" => of_record(&at, room, &tab, id, message),
        "focus" => {
            if let Some(member) = room.at(&tab) {
                member.field = word("field").unwrap_or_default().chars().take(200).collect();
                at.tell_peers(room);
            }
        }
        "saving" => {
            if let Some(mark) = room.at(&tab).map(|member| member.mark) {
                room.saving = Some((mark, Some(id), Instant::now() + SAVE_FOR));
                at.send(room, Some(&tab), |_, _| {
                    Some(json!({ "form": "saving", "by": form_text(mark) }))
                });
                at.publish(json!({ "op": "saving", "mark": mark }));
            }
        }
        "saved" => saved(&at, room, &tab, id, message),
        "leave" => at.out(room, &tab, ""),
        _ => {}
    }
    true
}

fn join(at: &At<'_>, held: &mut HashMap<u64, Room>, member: Member) {
    let (tab, socket) = (member.tab.clone(), member.socket);
    let Some(shown) = at.shown(&tab, socket) else {
        at.push(socket, &tab, json!({ "form": "left", "why": "unknown" }));
        return;
    };
    let Some(mark) = at.watches().mark_of(&tab.user, shown.about) else {
        return;
    };
    let room = held
        .entry(at.key)
        .or_insert_with(|| Room::new(own_number(at), shown.form.record));
    room.record = shown.form.record;
    let began = !room.anyone();
    let field = room
        .at(&tab)
        .map(|member| std::mem::take(&mut member.field))
        .unwrap_or_default();
    room.members.retain(|member| member.tab != tab);
    if room.members.len() >= MAX_MEMBERS {
        at.push(socket, &tab, json!({ "form": "left", "why": "full" }));
        return;
    }
    // the draft of the other members first, so what this tab brings is not taken for the later value
    let ask = room.members.is_empty() && room.elsewhere.values().any(|there| !there.peers.is_empty());
    if ask && room.asked.is_none() {
        room.asked = Some(Instant::now());
        at.publish(json!({ "op": "ask" }));
    }
    room.empty = None;
    room.members.push(Member { mark, field, ..member });
    if room.asked.is_none() {
        at.give(room, &tab);
    }
    at.tell_peers(room);
    if began {
        at.offer_to_all(room);
    }
}

/// A number of this member's own, which settles whose value stands when two were set at once.
fn own_number(at: &At<'_>) -> u32 {
    let own = at.own();
    let number = at.watches().mark_of(&own, 0).filter(|_| !own.is_empty());
    number.map_or(0, |number| u32::try_from(number >> 32).unwrap_or_default())
}

fn set(at: &At<'_>, room: &mut Room, tab: &TabKey, socket: u64, message: &Json) {
    let field = message.get("field").and_then(Json::as_str).unwrap_or_default();
    let Some(shown) = at.shown(tab, socket) else {
        at.out(room, tab, "lapsed");
        return;
    };
    // only what the user's own page let them edit
    let kind = shown.form.kind(field).map(ToString::to_string);
    if kind.as_deref() == Some(LONG) {
        let load = |of: &str| message.get(of).and_then(Json::as_u64);
        let is_saved = load("saved").is_some_and(|load| !shown.is_old(Some(load)));
        // with its save the page says what that made of the record
        let is_now = |load| shown.is_as_read(load) || (is_saved && !shown.is_old(Some(load)));
        long(
            at,
            room,
            tab,
            socket,
            message,
            (load("load").is_some_and(is_now), is_saved),
        );
        return;
    }
    let value = message.get("value").filter(|value| allowed(value));
    let version = match (&kind, value) {
        (Some(kind), Some(value)) => room.draft.set(field, value.clone(), kind),
        _ => None,
    };
    let no = message.get("no").cloned().unwrap_or_default();
    let mark = room.at(tab).map(|member| member.mark);
    let (Some(kind), Some(value), Some(version)) = (kind, value, version) else {
        at.push(
            socket,
            tab,
            json!({ "form": "ack", "field": field, "no": no, "refused": true }),
        );
        return;
    };
    let entry = Entry {
        value: Some(value.clone()),
        version,
        kind,
    };
    room.arrives(tab, field, no.as_u64());
    at.push(
        socket,
        tab,
        json!({ "form": "ack", "field": field, "no": no, "version": version.to_string() }),
    );
    at.send_value(room, Some(tab), field, &entry, mark);
    at.publish(json!({ "op": "set", "mark": mark, "entries": [entry_json(field, &entry)] }));
}

/// A longer text of the user's. Of the version `base` of it, which the page was sent, it is what was changed (`edit`: from, how many
/// out, what is put, for each place, the last first). Else it comes with the texts it was made of ([`line_of`]). The answer has
/// the text (`value`) when it is another than the page's; `again`: the page is to send its line, as the version is not here any
/// more; `shown`: the room knows now what the record has.
fn long(at: &At<'_>, room: &mut Room, tab: &TabKey, socket: u64, message: &Json, (is_now, is_saved): (bool, bool)) {
    let word = |name: &str| message.get(name).and_then(Json::as_str);
    let field = word("field").unwrap_or_default();
    let no = message.get("no").and_then(Json::as_u64);
    let mut answer = json!({ "form": "ack", "field": field, "no": no });
    let page = format!("{} {}", tab.tab, tab.user);
    let base: Option<Version> = word("base").and_then(|base| base.parse().ok());
    let made = if let (Some(base), Some(edits), Some(no)) = (base, edits_of(message.get("edit")), no) {
        room.draft.edit(field, edits, base, (&page, no))
    } else if let Some(line) = line_of(message, page, (is_now, is_saved)) {
        answer["shown"] = json!(line.shows.is_some());
        room.draft.line(field, &line)
    } else {
        Err(NotEdited::Refused)
    };
    match made {
        Ok(edited) => {
            answer["version"] = json!(edited.entry.version.to_string());
            if edited.merged {
                answer["value"] = json!(edited.text);
            }
            at.push(socket, tab, answer);
            tell_long(at, room, tab, field, edited);
        }
        Err(NotEdited::Elsewhere) => {
            at.publish(json!({ "op": "ask" }));
            // it is sent again in a moment
            at.push(socket, tab, json!({ "form": "busy", "field": field }));
        }
        Err(why) => {
            answer[if why == NotEdited::Again { "again" } else { "refused" }] = json!(true);
            at.push(socket, tab, answer);
        }
    }
}

/// What came of a longer text goes to the others in the room, and to the other members of the cluster.
fn tell_long(at: &At<'_>, room: &mut Room, tab: &TabKey, field: &str, edited: Edited) {
    let mark = room.at(tab).map(|member| member.mark);
    if edited.changed {
        let entry = Entry {
            value: Some(Json::from(edited.text.as_str())),
            ..edited.entry.clone()
        };
        at.send_value(room, Some(tab), field, &entry, mark);
    }
    if edited.changed || edited.began.is_some() || !edited.news.is_null() {
        at.publish(
            json!({ "op": "edit", "field": field, "mark": mark, "version": edited.entry.version.to_string(), "seed": edited.seed,
            "from": edited.began, "update": b64().encode(&edited.update), "news": edited.news }),
        );
    }
    if edited.saved {
        let saved = [(field.to_string(), edited.entry.version)];
        at.send_saved(room, Some(tab), mark.unwrap_or_default(), true, &saved);
        at.publish(json!({ "op": "saved", "ok": true, "mark": mark, "fields": versions(&saved) }));
    }
}

/// The text of a page with those it was made of (`line`), the first of which the page has from the record or a draft and the last
/// of which it shows: for each its name, the text or what was changed in the one before it, and `p` when it was sent to be
/// saved, `k` when the user kept it over the record's. `shows`: the text of the record, or its place in the line, which holds
/// when it `is_now`.
fn line_of(message: &Json, tab: String, (is_now, is_saved): (bool, bool)) -> Option<Line> {
    let mut items: Vec<Item> = Vec::new();
    // counted before any is compared, as a few bytes may say as much as the longest text: all other forms wait for that
    let line = message.get("line")?.as_array().filter(|line| line.len() <= MAX_LINE)?;
    let mut left = MAX_VALUE * MOST_WHOLE;
    for one in line {
        let name = match one.get(0)? {
            Json::Number(no) => Named::Own(no.as_u64()?),
            Json::String(name) if name.is_empty() => Named::Read,
            Json::String(name) => match name.split_once('/') {
                Some((draft, version)) => Named::Before(draft.parse().ok()?, version.parse().ok()?),
                None => Named::Draft(name.parse().ok()?),
            },
            _ => return None,
        };
        let text = match one.get(1)? {
            Json::String(text) => text.clone(),
            edits => edited(&items.last()?.text, &edits_of(Some(edits))?)?,
        };
        left = left.checked_sub(text.len())?;
        let flags = one.get(2).and_then(Json::as_str).unwrap_or_default();
        items.push(Item {
            name,
            text,
            posted: flags.contains('p'),
            keeps: flags.contains('k'),
        });
    }
    let shows = match message.get("shows") {
        Some(Json::String(text)) => Some(text.clone()),
        Some(Json::Number(at)) => items
            .get(usize::try_from(at.as_u64()?).ok()?)
            .map(|item| item.text.clone()),
        _ => None,
    };
    let shows = shows.filter(|_| is_now);
    // a page is to know that the room does not have what somebody saved
    if shows.as_ref().is_some_and(|text| text.len() > MAX_VALUE) {
        return None;
    }
    Some(Line {
        tab,
        items,
        shows,
        saved: message.get("saved").is_some(),
        stands: is_saved,
    })
}

/// The value of a short field as the tab read it in the record. When it is what the draft has, that is saved. A tab whose screen may
/// be older than the record is not taken at its word, and says it again when it has read that. What the record has of a longer text
/// comes with that ([`long`]).
fn of_record(at: &At<'_>, room: &mut Room, tab: &TabKey, socket: u64, message: &Json) {
    let field = message.get("field").and_then(Json::as_str).unwrap_or_default();
    let Some(shown) = at.shown(tab, socket) else {
        return;
    };
    let is_known = shown.form.kind(field).is_some_and(|kind| kind != LONG);
    if !is_known || shown.is_old(message.get("load").and_then(Json::as_u64)) {
        return;
    }
    let held = room.draft.unsaved().find(|(name, ..)| *name == field);
    let held = held.filter(|(_, held, _)| message.get("value") == Some(held));
    let mark = room
        .members
        .iter()
        .find(|member| member.tab == *tab)
        .map(|member| member.mark);
    if let (Some((.., entry)), Some(mark)) = (held, mark) {
        let saved = [(field.to_string(), entry.version)];
        room.save(&saved);
        at.send_saved(room, Some(tab), mark, true, &saved);
        at.publish(json!({ "op": "saved", "ok": true, "mark": mark, "fields": versions(&saved) }));
    }
}

fn edits_of(edits: Option<&Json>) -> Option<Vec<Edit>> {
    let edits = edits?
        .as_array()
        .filter(|edits| (1..=MAX_PLACES).contains(&edits.len()))?;
    let edit = |edit: &Json| {
        let number = |at: usize| usize::try_from(edit.get(at)?.as_u64()?).ok();
        Some(Edit {
            at: number(0)?,
            out: number(1)?,
            put: edit.get(2)?.as_str()?.encode_utf16().collect(),
        })
    };
    edits.iter().map(edit).collect()
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn hear_edit(at: &At<'_>, room: &mut Room, body: &Json) {
    let word = |name: &str| body.get(name).and_then(Json::as_str);
    let (Some(field), Some(version), Some(seed), Some(update)) = (
        word("field"),
        word("version").and_then(|version| version.parse().ok()),
        body.get("seed").and_then(Json::as_u64),
        word("update").and_then(|update| b64().decode(update).ok()),
    ) else {
        return;
    };
    let news = body.get("news").unwrap_or(&Json::Null);
    match room
        .draft
        .hear_edit(field, version, (seed, word("from")), &update, news)
    {
        // what only says more of the pages' texts is no news to those here
        Heard::Taken(_) if update.is_empty() && word("from").is_none() => {}
        Heard::Taken(entry) => {
            let value = room.draft.text(field).map(Json::from);
            let entry = Entry { value, ..entry };
            at.send_value(room, None, field, &entry, body.get("mark").and_then(Json::as_u64));
        }
        Heard::Ask => at.publish(json!({ "op": "ask" })),
        Heard::Old => {}
    }
}

fn saved(at: &At<'_>, room: &mut Room, tab: &TabKey, socket: u64, message: &Json) {
    let Some(mark) = room.at(tab).map(|member| member.mark) else {
        return;
    };
    let ok = message.get("ok").and_then(Json::as_bool).unwrap_or_default();
    // a save of fields the user may not edit cannot be
    let shown = at.watches().form_of(tab, socket, at.key);
    // one whose record was saved by another since does not know what that has now
    let load = message.get("load").and_then(Json::as_u64);
    let known = ok && shown.as_ref().is_none_or(|shown| !shown.is_old(load));
    let saved: Vec<(String, Version)> = match (known, message.get("fields").and_then(Json::as_object)) {
        (true, Some(fields)) => fields
            .iter()
            .filter(|(field, _)| {
                shown
                    .as_ref()
                    .is_none_or(|shown| shown.form.kind(field).is_some_and(|kind| kind != LONG))
            })
            .filter_map(|(field, version)| Some((field.clone(), version.as_str()?.parse().ok()?)))
            .collect(),
        _ => Vec::new(),
    };
    room.saving = room.saving.filter(|(by, ..)| *by != mark);
    room.save(&saved);
    at.send_saved(room, Some(tab), mark, ok, &saved);
    at.publish(json!({ "op": "saved", "ok": ok, "mark": mark, "fields": versions(&saved) }));
    let Some(shown) = shown.filter(|_| ok) else {
        return;
    };
    // what another saved since the user saw the field, and this save put an older value over, is the draft's again: all see it,
    // and the next save has it
    for (field, one) in message.get("of").and_then(Json::as_object).into_iter().flatten() {
        let Some(kind) = shown.form.kind(field).filter(|kind| *kind != LONG) else {
            continue;
        };
        let seen: Option<Version> = one
            .get(0)
            .and_then(Json::as_str)
            .and_then(|version| version.parse().ok());
        let held = room.draft.entries().find(|(name, _)| name == field);
        let over = held.filter(|(_, entry)| seen.is_none_or(|seen| seen < entry.version));
        let over = over.and_then(|(_, entry)| room.saved_value(field, entry));
        let Some(value) = over.filter(|value| one.get(1) != Some(value)) else {
            continue;
        };
        if let Some(version) = room.draft.set(field, value.clone(), kind) {
            let entry = Entry {
                value: Some(value),
                version,
                kind: kind.to_string(),
            };
            at.send_value(room, None, field, &entry, None);
            at.publish(json!({ "op": "set", "mark": Json::Null, "entries": [entry_json(field, &entry)] }));
        }
    }
}

fn versions(saved: &[(String, Version)]) -> Json {
    let fields = saved
        .iter()
        .map(|(field, version)| (field.clone(), json!(version.to_string())));
    Json::Object(fields.collect())
}

fn entry_json(field: &str, entry: &Entry) -> Json {
    json!([
        field,
        entry.value.is_some(),
        entry.value,
        entry.version.to_string(),
        entry.kind
    ])
}

fn entry_of(one: &Json) -> Option<(String, Entry)> {
    let text = |at: usize| one.get(at).and_then(Json::as_str);
    let value = one.get(2)?;
    let entry = Entry {
        value: one.get(1)?.as_bool()?.then(|| value.clone()).filter(allowed),
        version: text(3)?.parse().ok()?,
        kind: text(4)?.to_string(),
    };
    Some((text(0)?.to_string(), entry))
}

/// What another member of the cluster says of a room.
fn hear(factory: &ExecutionContextFactory, facade: &EntityFacade, message: &TopicMessage) {
    let body = &message.body;
    let word = |name: &str| body.get(name).and_then(Json::as_str);
    let (Some(op), Some(from), Some(key)) = (word("op"), word("from"), body.get("key").and_then(Json::as_u64)) else {
        return;
    };
    let at = At { factory, facade, key };
    let target = word("target");
    if target.is_some_and(|target| target != at.own()) {
        return;
    }
    let mark = body.get("mark").and_then(Json::as_u64);
    let held = rooms(factory);
    let mut held = lock(&held.rooms);
    if op == "peers" {
        let record = body.get("record").and_then(Json::as_u64).unwrap_or_default();
        hear_peers(&at, &mut held, from, record, body.get("peers"));
        return;
    }
    let Some(room) = held.get_mut(&key) else {
        return;
    };
    match op {
        "ask" => {
            let entries: Vec<Json> = room
                .draft
                .entries()
                .map(|(field, entry)| {
                    let mut one = entry_json(field, entry);
                    if let (Some((seed, state, known)), Some(list)) = (room.draft.document(field), one.as_array_mut()) {
                        // the text is in the document
                        list[2] = Json::Null;
                        list.extend([json!(seed), json!(b64().encode(&state)), known]);
                    }
                    one
                })
                .collect();
            let saved = room.saved.iter();
            let saved: BTreeMap<&str, Json> = saved
                .map(|(field, (value, version))| (field.as_str(), json!([value, version.to_string()])))
                .collect();
            if !room.members.is_empty() {
                at.publish(
                    json!({ "op": "state", "target": from, "entries": entries, "began": room.began, "saved": saved }),
                );
            }
        }
        "set" | "state" => {
            let entries = body.get("entries").and_then(Json::as_array).into_iter().flatten();
            for one in entries {
                let document = |at: usize| {
                    one.get(at)
                        .and_then(Json::as_str)
                        .and_then(|text| b64().decode(text).ok())
                };
                if let (Some(seed), Some(state)) = (one.get(5).and_then(Json::as_u64), document(6)) {
                    let taken = entry_of(one).and_then(|(field, entry)| {
                        let known = one.get(7).unwrap_or(&Json::Null);
                        let entry = room.draft.take_document(&field, &entry, (seed, &state, known))?;
                        Some((field, entry))
                    });
                    if let Some((field, entry)) = taken.filter(|(_, entry)| entry.value.is_some()) {
                        at.send_value(room, None, &field, &entry, mark);
                    }
                    continue;
                }
                let Some((field, entry)) = entry_of(one) else {
                    continue;
                };
                if room.draft.take(&field, entry.clone()) && entry.value.is_some() {
                    at.send_value(room, None, &field, &entry, mark);
                }
            }
            if op == "state" {
                // it is one draft with that member's
                room.began = room
                    .began
                    .min(body.get("began").and_then(Json::as_u64).unwrap_or(room.began));
                for (field, one) in body.get("saved").and_then(Json::as_object).into_iter().flatten() {
                    let version = one
                        .get(1)
                        .and_then(Json::as_str)
                        .and_then(|version| version.parse().ok());
                    let value = one.get(0).filter(|value| allowed(value));
                    if let (Some(value), Some(version)) = (value, version) {
                        let held = room.saved.get(field).is_some_and(|(_, held)| *held >= version);
                        if !held {
                            room.saved.insert(field.clone(), (value.clone(), version));
                        }
                    }
                }
                answered(&at, room);
            }
        }
        "edit" => hear_edit(&at, room, body),
        "saving" => {
            if let Some(mark) = mark {
                room.saving = Some((mark, None, Instant::now() + SAVE_FOR));
                at.send(room, None, |_, _| {
                    Some(json!({ "form": "saving", "by": form_text(mark) }))
                });
            }
        }
        "saved" => {
            let fields = body.get("fields").and_then(Json::as_object).into_iter().flatten();
            let saved: Vec<(String, Version)> = fields
                .filter_map(|(field, version)| {
                    let version = room.draft.saved_elsewhere(field, version.as_str()?.parse().ok()?)?;
                    Some((field.clone(), version))
                })
                .collect();
            let ok = body.get("ok").and_then(Json::as_bool).unwrap_or_default();
            room.saving = room.saving.filter(|(by, ..)| mark.is_some_and(|mark| *by != mark));
            room.save(&saved);
            at.send_saved(room, None, mark.unwrap_or_default(), ok, &saved);
        }
        _ => {}
    }
}

fn hear_peers(at: &At<'_>, held: &mut HashMap<u64, Room>, from: &str, record: u64, peers: Option<&Json>) {
    let peers: Vec<(u64, String)> = peers
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|one| Some((one.get(0)?.as_u64()?, one.get(1)?.as_str()?.to_string())))
        .collect();
    if peers.is_empty() && !held.contains_key(&at.key) {
        return;
    }
    let room = held.entry(at.key).or_insert_with(|| Room::new(own_number(at), record));
    let began = !room.anyone();
    let before = room.elsewhere.insert(
        from.to_string(),
        Elsewhere {
            peers: peers.clone(),
            heard: Instant::now(),
        },
    );
    if before.is_none_or(|before| before.peers != peers) {
        at.tell_peers_here(room);
    }
    if began && !peers.is_empty() {
        at.offer_to_all(room);
    }
}

/// The draft of the other members is here, or was waited for long enough: those who joined get it.
fn answered(at: &At<'_>, room: &mut Room) {
    if room.asked.take().is_none() {
        return;
    }
    let waiting: Vec<TabKey> = room
        .members
        .iter()
        .filter(|member| !member.told)
        .map(|member| member.tab.clone())
        .collect();
    for tab in waiting {
        at.give(room, &tab);
    }
}

/// The socket `id` closed: its tabs are out of their rooms.
pub(super) fn socket_closed(factory: &ExecutionContextFactory, id: u64) {
    let (Some(facade), Some(held)) = (factory.entity(), factory.extension_if_present::<Rooms>()) else {
        return;
    };
    for (key, room) in lock(&held.rooms).iter_mut() {
        let at = At {
            factory,
            facade: &facade,
            key: *key,
        };
        let gone: Vec<TabKey> = room
            .members
            .iter()
            .filter(|member| member.socket == id)
            .map(|member| member.tab.clone())
            .collect();
        for tab in gone {
            at.out(room, &tab, "");
        }
    }
}

/// Tell the tabs that newly show a form others share, and with `sweep` end what is past its time.
pub(super) fn turn(factory: &ExecutionContextFactory, sweep: bool) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let new = facade.watches().take_new_forms();
    let held = rooms(factory);
    let mut held = lock(&held.rooms);
    if held.is_empty() {
        return;
    }
    let at = |key: u64| At {
        factory,
        facade: &facade,
        key,
    };
    for (tab, form) in new {
        if let Some(room) = held.get(&form.key).filter(|room| room.anyone()) {
            let at = at(form.key);
            let tabs = at.watches().tabs_with_form(form.key);
            let tabs: Vec<(TabKey, u64)> = tabs.into_iter().filter(|(one, _)| *one == tab).collect();
            at.offer(room, &tabs);
        }
    }
    for (key, room) in held.iter_mut() {
        let at = at(*key);
        if room.asked.is_some_and(|asked| asked.elapsed() >= ASK_FOR) {
            answered(&at, room);
        }
        if sweep {
            tidy(&at, room);
        }
    }
    if sweep {
        held.retain(|_, room| room.anyone() || room.empty.is_some_and(|since| since.elapsed() < EMPTY_FOR));
    }
}

fn tidy(at: &At<'_>, room: &mut Room) {
    if room.saving.is_some_and(|(_, _, until)| until <= Instant::now()) {
        at.save_over(room);
    }
    let before = room.elsewhere.len();
    room.elsewhere.retain(|_, there| there.heard.elapsed() < HEARD_WITHIN);
    if room.elsewhere.len() != before {
        at.tell_peers_here(room);
    }
    // those whose page was not read again are out, and one that could not be told is told all
    let tabs: Vec<(TabKey, u64, bool)> = room
        .members
        .iter()
        .map(|member| (member.tab.clone(), member.socket, member.told))
        .collect();
    for (tab, socket, told) in tabs {
        if at.shown(&tab, socket).is_none() {
            at.out(room, &tab, "lapsed");
        } else if !told && room.asked.is_none() {
            at.give(room, &tab);
        }
    }
    if !room.members.is_empty() && room.said.elapsed() >= SAY_EVERY {
        at.say_peers(room);
    }
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;

#[cfg(all(test, feature = "tui"))]
#[path = "form_chance.rs"]
mod chance;
