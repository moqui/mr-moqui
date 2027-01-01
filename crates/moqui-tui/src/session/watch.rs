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
//! Entity Watch in the terminal (docs/logic/Entity-Watch.md, "The terminal"): the session tells the server which parts it
//! shows, looks at one again when the server says that something it read was changed, and says on the title line that the
//! screen changed and who else has it open. What others changed is not loaded without the user: every dialog takes the keys, so
//! there is none, and F5 reads the changes. What the browser does is `WebrootWatch.js`; the terms are the same.
//!
//! Three things are shown without F5. A body with a text that others may be writing (a Knowledge page): what they write is shown
//! as it comes ([`FOLLOW`]). A part the server let go because something the user may see ended ("lapsed"), when it is another
//! now: it is read again without a word, and one they may not see any more is gone. And a list that does not show what this
//! session saved. None of these comes under the user's hands ([`Session::is_in_hand`]).
//!
//! A part with a list that the server cannot tell of ([`Part::every`]) is looked at by the clock too, while the session is in
//! use. When goes by the time of its last look and by chance alone, never by anything that was written: that would tell the user
//! of rows they may not see. Such a look says nothing before it found something, and leaves the waits after news as they are.
//!
//! A part is what one request loads: the leaf level, a level above it, the body of a dynamic container. Each has a scope (a
//! name the server knows it by) and the number of the load it shows. Requests are marked as they go out
//! ([`Session::take_requests`]), so whatever asks for a part needs to know nothing of this.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};

use super::{Overlay, Session, Timer};
use crate::components::ComponentState;
use crate::forms::{ComponentInfo, FormInfo, LinkInfo};
use crate::keys::Action;
use crate::link::{LinkCall, LinkError, Reply};
use crate::model::{Node, ScreenModel, Widget};
use crate::nav::level_path;
use crate::state::{Confirm, ConfirmKind, Purpose, Request, Save, TypedOver};
use crate::watch::{Look, Mark, TabAsk, Watched, Window};

/// The seconds before a part is looked at again while changes to it go on.
const WAITS: [u64; 4] = [0, 5, 15, 60];
/// After a look at a part that long ago the waits start over.
const CALM: Duration = Duration::from_secs(120);
/// A terminal with no key for so long asks for nothing that only ran out.
const IDLE: Duration = Duration::from_secs(300);
/// How long before the server lets a part go it is registered again.
const RENEW_BEFORE: Duration = Duration::from_secs(120);
/// How long the server keeps what a load registered, until it says.
const EXPIRE: Duration = Duration::from_secs(900);
/// The parts the server takes from one tab.
const MAX_PARTS: usize = 64;
/// How often a look that failed is tried again.
const RETRIES: u8 = 3;
/// The wait before a failed one is.
const RETRY: Duration = Duration::from_secs(15);
/// The server takes a part's word on what its user may edit in a form for a little over three minutes.
const RENEW_SHARED: Duration = Duration::from_secs(110);
/// The parameters of a level's request that are of the terminal's size (`Session::level_call`).
const SIZED: [&str; 2] = ["pageSize", "_uiType"];
/// A body whose text others write is read again no sooner than this after the last time.
const FOLLOW: Duration = Duration::from_secs(2);
/// After a look that the user's own save made another, news of others' changes that may be in it are waited for this long:
/// the server tells of a change within half a second.
const HEAR: Duration = Duration::from_secs(1);
/// A look by the clock comes up to this part of its period early, in percent and by chance: the server's tabs do not look all at
/// once, also after it was started again.
const EARLY: u32 = 25;
/// Where a look by the clock finds other numbers and nothing else, they may be of a clock that runs, as the hours that someone
/// works now: they are looked at again after this long, in which hours with two decimals are others.
const RUNS: Duration = Duration::from_secs(40);
/// How often in a row a list may be another at each of two looks before the clock lets the part be.
const ROUNDS: u8 = 3;
/// The people named on the title line.
const NAMED: usize = 3;
/// The records of one change kept to say who made it.
const MAX_RECORDS: usize = 20;

/// What of the screen one request loads.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Leaf,
    /// A level above the leaf, by its path.
    Parent(String),
    /// The body of a dynamic container or dialog, by its id.
    Fragment(String),
}

/// Who changed a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// The user, in another tab.
    You,
    User,
    System,
}

/// What the server said of a part since it was looked at last.
#[derive(Clone, Debug, Default)]
struct Told {
    changed: bool,
    /// By what this session saved.
    own: bool,
    /// Nobody told: it is looked at by the clock.
    by_clock: bool,
    /// The records the screen is about that were changed: entity and id.
    records: Vec<((String, String), By)>,
}

impl Told {
    fn add(&mut self, more: Told) {
        self.changed |= more.changed;
        self.own |= more.own;
        self.by_clock &= more.by_clock;
        self.records.extend(more.records);
        let over = self.records.len().saturating_sub(MAX_RECORDS);
        self.records.drain(..over);
    }
}

/// Why the server tells of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    News,
    /// It let the part go: a right the part was shown with ended, or the time of what was registered.
    Lapsed,
    /// It knows nothing of the part, as after its restart.
    Missing,
}

#[derive(Clone, Debug)]
struct Part {
    scope: String,
    load: u64,
    /// The load that what is shown is of, as far as is known: a look by the clock that left something out is a later one.
    shown: u64,
    /// When the server registered it last.
    registered: Instant,
    mark: Mark,
    /// What the user sees of it.
    look: Option<Look>,
    /// When it was registered.
    at: Instant,
    told: Option<Told>,
    /// When it is looked at again.
    due: Option<Instant>,
    /// The server let it go, and it was not looked at since: when it is another it is shown as it is, without a word.
    lapsed: bool,
    step: usize,
    looked: Option<Instant>,
    failed: u8,
    /// It is another by the user's own save, as far as is known: until when news are waited for ([`HEAR`]) before it is shown,
    /// and the load that others' changes in it may be told of.
    own_until: Option<(Instant, u64)>,
    /// Another look than the one shown, to be seen a second time before it counts: some screens are another each time.
    doubt: Option<Look>,
    /// How often in a row it was another at each look after news that name no record. From [`ROUNDS`] on such news say nothing.
    restless: u8,
    /// So by the clock, which lets it be from then on: news of it count as before.
    rounds: u8,
    /// The most time between two looks by the clock, of a part with a list that is not held, and the part of it in percent that
    /// the next comes early ([`EARLY`]).
    every: Option<Duration>,
    early: u32,
    /// Its numbers run on by themselves, as far as is known: how it was at the last look by the clock, which goes by the rest.
    runs: Option<Look>,
    /// It writes as it is made, so it cannot be looked at, nor registered again.
    refuses: bool,
    /// The look that is on its way is to register it again before its time is up.
    renews: bool,
    /// What waits for F5.
    changed: Option<Told>,
    /// What the terminal's size added to the request ([`SIZED`]).
    sized: BTreeMap<String, String>,
    /// A body with a text that others write while it is shown: what they changed is shown by itself.
    live: bool,
}

impl Part {
    fn new(flown: Flown, watched: Watched, live: bool, now: Instant) -> Self {
        let Flown { scope, load, sized, .. } = flown;
        Self {
            scope,
            load,
            shown: load,
            registered: now,
            sized,
            live,
            mark: watched.mark,
            look: watched.look,
            at: now,
            told: None,
            due: None,
            lapsed: false,
            step: 0,
            looked: None,
            failed: 0,
            own_until: None,
            doubt: None,
            restless: 0,
            rounds: 0,
            every: None,
            early: some_percent(),
            runs: None,
            refuses: false,
            renews: false,
            changed: None,
        }
    }

    /// When it is looked at by the clock.
    fn by_clock(&self) -> Option<Instant> {
        let every = self.every.filter(|_| self.rounds < ROUNDS && !self.refuses)?;
        Some(self.at + every * (100 - self.early) / 100)
    }

    /// What a look by the clock found, which nobody told of: only what is another beside the forms counts, seen twice.
    fn found_by_clock(&mut self, look: Look) -> Found {
        let before = self.doubt.take();
        let Some(shown) = &self.look else {
            return Found::Nothing;
        };
        let is_numbers = shown.alike_beside_numbers(&look);
        if shown.alike_beside_forms(&look) {
            self.rounds = 0;
            return Found::Nothing;
        }
        if let Some(last) = self.runs.as_mut().filter(|_| is_numbers) {
            // a clock that runs does not stand still from one look to the next: they were changes, of which this is the last
            let is_long = self.every.is_some_and(|every| every * (100 - EARLY) / 100 >= RUNS);
            if is_long && last.alike_beside_forms(&look) {
                self.runs = None;
                return Found::Another;
            }
            *last = look;
            return Found::Nothing;
        }
        let Some(before) = before else {
            self.doubt = Some(look);
            return Found::Again(if is_numbers { RUNS } else { Duration::ZERO });
        };
        if before.alike_beside_forms(&look) {
            self.rounds = 0;
            return Found::Another;
        }
        if before.alike_beside_numbers(&look) {
            self.rounds = 0;
            self.runs = Some(look);
            return if is_numbers { Found::Nothing } else { Found::Another };
        }
        if shown.alike_beside_numbers(&before) {
            // a row came between the two
            self.doubt = Some(look);
            return Found::Again(Duration::ZERO);
        }
        // two that came within a moment, or a screen that is another each time: the next look says which
        self.rounds = self.rounds.saturating_add(1);
        Found::Nothing
    }

    fn is_watched(&self) -> bool {
        matches!(self.mark, Mark::Watched | Mark::Once)
    }

    /// It was told of: it is looked at within `spread`, later while changes go on.
    fn tell(&mut self, told: Told, why: Why, spread: Duration, now: Instant) {
        self.told.get_or_insert_default().add(told);
        self.lapsed |= why == Why::Lapsed;
        if self.live {
            let spread = if why == Why::News {
                Duration::from_millis(300)
            } else {
                spread
            };
            let due = (self.at + FOLLOW).max(now) + part_of(spread);
            self.due = Some(self.due.map_or(due, |set| set.min(due)));
            return;
        }
        if self.looked.is_some_and(|looked| now.duration_since(looked) > CALM) {
            self.step = 0;
        }
        let waited = self.looked.map(|looked| looked + Duration::from_secs(WAITS[self.step]));
        let due = waited.map_or(now, |at| at.max(now)) + Duration::from_millis(200) + part_of(spread);
        self.due = Some(self.due.map_or(due, |set| set.min(due)));
    }
}

/// What a look by the clock comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    /// It is looked at once more, after that long.
    Again(Duration),
    Another,
}

/// A request on its way that loads or looks at a part.
#[derive(Clone, Debug)]
struct Flown {
    key: Key,
    scope: String,
    load: u64,
    /// For a look, the load the part showed as it was asked.
    looks: Option<u64>,
    sized: BTreeMap<String, String>,
}

/// One of the others at a record.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Person {
    name: String,
    editing: bool,
    /// What the server calls them where they fill in a form together.
    marks: Vec<String>,
}

/// What the title line says of the screen: the whole text, and what is left of it where there is no room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub short: String,
    /// What the user may do about it, after the text where there is room for both.
    pub hint: String,
}

#[derive(Clone, Debug)]
pub(super) struct Watch {
    /// The session has a channel to the server, and neither the server nor the user turned watching off.
    on: bool,
    tab: String,
    /// The cluster member with the session's channel, as it said.
    member: String,
    expire: Duration,
    parts: BTreeMap<Key, Part>,
    flying: BTreeMap<u64, Flown>,
    /// The part that is looked at now.
    looking: Option<Key>,
    loads: u64,
    scopes: u64,
    heard: Option<u64>,
    /// What the server was told last; None to tell it again.
    said: Option<Json>,
    /// Something was said since the watch began.
    spoke: bool,
    used: Instant,
    /// The records others have open too, and who they are.
    people_at: Json,
    people_due: bool,
    people: Vec<Person>,
    more: u64,
    /// Whose change waits, and the records that were asked for it.
    changer: String,
    changer_at: Json,
    /// A form is saved though its screen changed.
    save_anyway: bool,
    /// The parts with a form filled in together, which are read again soon enough that the server knows the user may.
    shared: BTreeSet<Key>,
    /// How often a text that others write was shown anew.
    followed: u64,
    /// When a part was looked at last.
    looked: Option<Instant>,
    /// The page the session is in is out of view: nothing is looked at by the clock.
    hidden: bool,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            on: false,
            tab: String::new(),
            member: String::new(),
            expire: EXPIRE,
            parts: BTreeMap::new(),
            flying: BTreeMap::new(),
            looking: None,
            loads: 0,
            scopes: 0,
            heard: None,
            said: None,
            spoke: false,
            used: Instant::now(),
            people_at: Json::Null,
            people_due: false,
            people: Vec::new(),
            more: 0,
            changer: String::new(),
            changer_at: Json::Null,
            save_anyway: false,
            shared: BTreeSet::new(),
            followed: 0,
            looked: None,
            hidden: false,
        }
    }
}

/// 24 hex digits, another each time.
fn new_tab() -> String {
    let number = || RandomState::new().build_hasher().finish();
    let text = format!("{:016x}{:016x}", number(), number());
    text[..24].to_string()
}

/// A part of `spread` by chance, so that all who are told at once do not ask at once.
fn part_of(spread: Duration) -> Duration {
    let millis = u64::try_from(spread.as_millis()).unwrap_or(0);
    Duration::from_millis(RandomState::new().build_hasher().finish() % (millis + 1))
}

fn some_percent() -> u32 {
    let number = RandomState::new().build_hasher().finish() % u64::from(EARLY + 1);
    u32::try_from(number).unwrap_or(0)
}

pub(super) fn text_of(value: &Json, name: &str) -> String {
    value.get(name).and_then(Json::as_str).unwrap_or_default().to_string()
}

fn flag_of(value: &Json, name: &str) -> bool {
    value.get(name).and_then(Json::as_bool).unwrap_or_default()
}

/// How a person is called: by a name this user may see, or not at all. As the browser's `personName`.
fn person_name(person: &Json) -> String {
    let named = [text_of(person, "name"), text_of(person, "username")]
        .into_iter()
        .find(|name| !name.is_empty());
    let agent = text_of(person, "agent");
    if !agent.is_empty() {
        return match named {
            _ if flag_of(person, "own") => format!("{agent} for you"),
            Some(name) => format!("{agent} for {name}"),
            None => agent,
        };
    }
    named.unwrap_or_else(|| {
        if flag_of(person, "outside") {
            "Someone in another organization".to_string()
        } else {
            "Someone".to_string()
        }
    })
}

/// The field a key of the edits is of: one of a find field's parts has its own.
fn node_of(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}

/// What a message of the server says of a part.
fn told_of(news: &Json) -> Told {
    let documents = news
        .get("documents")
        .and_then(Json::as_array)
        .is_some_and(|documents| !documents.is_empty());
    let records = news.get("records").and_then(Json::as_array).into_iter().flatten();
    Told {
        // the terminal shows no document as it is written, so a save of one is a change
        changed: flag_of(news, "changed") || documents,
        own: flag_of(news, "own"),
        by_clock: false,
        records: records
            .map(|record| {
                let by = match record.get("by").and_then(Json::as_str) {
                    Some("you") => By::You,
                    Some("user") => By::User,
                    _ => By::System,
                };
                ((text_of(record, "entity"), text_of(record, "id")), by)
            })
            .collect(),
    }
}

impl Watch {
    fn begin(&mut self) {
        *self = Self {
            on: true,
            tab: new_tab(),
            ..Self::default()
        };
    }

    /// The header of a request for `part`: its scope and load.
    fn header(&self, part: Option<(&str, u64)>) -> String {
        match part {
            Some((scope, load)) => format!("{};{};{scope};{load}", self.tab, self.member),
            None => format!("{};{};;", self.tab, self.member),
        }
    }

    /// Mark a request as this session's, and one that loads a part with the part and the number of the load.
    /// `navigates`: the level it asks for is another screen, a part of its own.
    fn send(&mut self, request: &mut Request, navigates: bool) {
        let key = match &request.purpose {
            Purpose::Login | Purpose::AdminSetup => return,
            Purpose::Level => Some(Key::Leaf),
            Purpose::Parent(path) => Some(Key::Parent(path.clone())),
            Purpose::Fragment(id) => Some(Key::Fragment(id.clone())),
            Purpose::Watch => self.looking.clone(),
            _ => None,
        };
        let check = request.purpose == Purpose::Watch;
        let Some(key) = key else {
            request.tab = Some(TabAsk {
                header: self.header(None),
                ..TabAsk::default()
            });
            return;
        };
        self.loads += 1;
        let load = self.loads;
        let shown = self.parts.get(&key).filter(|_| !navigates);
        let looks = shown.filter(|_| check).map(|part| part.load);
        // what a look by the clock finds is said, not shown
        let by_clock = |part: &Part| part.told.as_ref().is_some_and(|told| told.by_clock);
        let live = check && shown.is_some_and(|part| part.live && !by_clock(part));
        let scope = match shown {
            Some(part) => part.scope.clone(),
            None => {
                self.scopes += 1;
                format!("t{}", self.scopes)
            }
        };
        request.tab = Some(TabAsk {
            header: self.header(Some((&scope, load))),
            check,
            live,
        });
        let mut sized = BTreeMap::new();
        if let LinkCall::Level { parameters, .. } = &request.call {
            sized.clone_from(parameters);
            sized.retain(|name, _| SIZED.contains(&name.as_str()));
        }
        let flown = Flown {
            key,
            scope,
            load,
            looks,
            sized,
        };
        self.flying.insert(request.id, flown);
    }

    /// The first part that is due, or that is to be registered again, and when.
    fn next(&self, now: Instant) -> Option<(Key, Instant)> {
        let idle = now.duration_since(self.used) > IDLE;
        let renew = |part: &Part| {
            let from = if part.refuses { part.registered } else { part.at };
            let renew = from + self.expire.saturating_sub(RENEW_BEFORE);
            let by_clock = part.by_clock().filter(|_| !self.hidden);
            by_clock.map_or(renew, |at| at.min(renew))
        };
        // a page others write may be in two parts, as the dialog that edits it: both reads of it are not at once
        let live = self.parts.values().any(|part| part.live);
        let from = self.looked.filter(|_| live).map(|last| last + FOLLOW);
        self.parts
            .iter()
            .filter(|(_, part)| part.is_watched())
            .filter_map(|(key, part)| {
                if part.mark == Mark::Watched && part.due.is_none() && self.shared.contains(key) {
                    return Some((key.clone(), part.at + RENEW_SHARED));
                }
                let at = match part.due {
                    Some(due) if !(idle && part.lapsed) => due,
                    // what a screen gives once cannot be asked again
                    None if !idle && part.mark == Mark::Watched => renew(part),
                    _ => return None,
                };
                Some((key.clone(), from.map_or(at, |from| at.max(from))))
            })
            .min_by_key(|(_, at)| *at)
    }

    /// The dialogs of a list's rows have these ids now; none for one that is gone.
    pub(super) fn rename_bodies(&mut self, ids: &BTreeMap<&String, &Option<String>>) {
        let renamed = |(key, part): (Key, Part)| match &key {
            Key::Fragment(id) => match ids.get(id) {
                Some(to) => to.as_ref().map(|to| (Key::Fragment(to.clone()), part)),
                None => Some((key, part)),
            },
            _ => Some((key, part)),
        };
        self.parts = std::mem::take(&mut self.parts)
            .into_iter()
            .filter_map(renamed)
            .collect();
    }

    /// The bodies of dialogs and containers whose change waits for F5.
    fn changed_bodies(&self) -> impl Iterator<Item = &String> {
        self.parts.iter().filter_map(|(key, part)| match key {
            Key::Fragment(id) if part.changed.is_some() => Some(id),
            _ => None,
        })
    }

    /// The records whose change waits for F5, and who made them.
    fn waiting(&self) -> Option<Vec<&((String, String), By)>> {
        let mut changed = self.parts.values().filter_map(|part| part.changed.as_ref()).peekable();
        changed.peek()?;
        Some(changed.flat_map(|told| &told.records).collect())
    }
}

impl Session {
    // ---- the loop's side ----

    /// Mark the requests that go out: which tab they are of, and which part of its screen they load.
    pub(super) fn watch_requests(&mut self, requests: &mut [Request]) {
        if !self.watch.on {
            return;
        }
        for request in requests {
            let navigates = matches!(
                self.intents.get(&request.id),
                Some((super::Intent::Navigate { .. }, _)) if request.purpose == Purpose::Level
            );
            self.watch.send(request, navigates);
        }
    }

    /// The channel to the server is there (or gone): the session watches from its first request on, unless the shell data
    /// says that the user turned it off.
    pub(super) fn watch_channel(&mut self, on: bool) {
        if on && self.shell.entity_watch != Some(false) {
            if !self.watch.on {
                self.watch.begin();
                self.watch.hidden = self.window != Window::Shown;
            }
        } else {
            self.watch_end();
        }
    }

    /// The server or the user turned it off.
    fn watch_end(&mut self) {
        if !self.watch.on {
            return;
        }
        let last = self.watch.spoke.then(|| self.watch.nothing());
        self.watch = Watch::default();
        self.timers.remove(&Timer::Watch);
        self.timers.remove(&Timer::WatchPeople);
        self.lanes.cancel(&Purpose::Watch);
        if self.frames {
            self.frames_out.extend(last);
        }
    }

    /// What the server is to be told, when it is another than the last: the parts on screen.
    pub(super) fn watch_say(&mut self) -> Option<Json> {
        if !self.watch.on {
            return None;
        }
        self.watch_keep_shown();
        let editing = self.has_own_edits();
        let watch = &mut self.watch;
        let mut live: Vec<&Part> = watch.parts.values().filter(|part| part.is_watched()).collect();
        if live.is_empty() && !watch.spoke {
            return None;
        }
        live.sort_by_key(|part| std::cmp::Reverse(part.load));
        let scopes: Vec<Json> = live
            .iter()
            .take(MAX_PARTS)
            .map(|part| json!([part.scope, part.load]))
            .collect();
        let mut message = watch.nothing();
        message["visible"] = Json::Bool(self.window == Window::Shown);
        message["editing"] = Json::Bool(editing);
        message["scopes"] = Json::Array(scopes);
        if watch.said.as_ref() == Some(&message) {
            return None;
        }
        watch.said = Some(message.clone());
        watch.spoke = true;
        Some(message)
    }

    /// Forget the parts that are not on screen any more.
    fn watch_keep_shown(&mut self) {
        let paths: Vec<&str> = self
            .nav
            .parents()
            .iter()
            .map(|level| level.model.screen.path.as_str())
            .collect();
        let open = self.dialogs_open();
        let shown = |id: &String| {
            open.contains(&id.as_str())
                || (self.fragments.contains_key(id) && self.index.dynamic.get(id).is_some_and(|info| !info.dialog))
        };
        let gone: Vec<Key> = self
            .watch
            .parts
            .keys()
            .filter(|key| match key {
                Key::Leaf => false,
                Key::Parent(path) => !paths.contains(&path.as_str()),
                Key::Fragment(id) => !shown(id),
            })
            .cloned()
            .collect();
        for key in gone {
            self.watch.parts.remove(&key);
        }
    }

    /// The answer to request `id` came: what it says of the part it loads, taken out of its model. None for a request that
    /// loads none, and for a look.
    pub(super) fn watch_landed(&mut self, id: u64, reply: &mut Reply) -> Option<Landed> {
        let flown = self.watch.flying.remove(&id)?;
        if flown.looks.is_some() {
            // the part is looked at no more, whatever the answer
            self.watch.looking = None;
            return Some(Landed(flown, None));
        }
        // of a body alone: a screen has fields and lists that are not to change under the user's hands
        let is_body = matches!(flown.key, Key::Fragment(_));
        let (Reply::Level(Ok(model)) | Reply::Fragment(Ok(model))) = reply else {
            return None;
        };
        let watched = model.watched.take().map(|watched| *watched).unwrap_or_default();
        Some(Landed(flown, Some((watched, is_body && has_live(&model.c)))))
    }

    /// The part a request loaded is on screen.
    pub(super) fn watch_shown(&mut self, landed: Landed) {
        let Landed(flown, Some((watched, live))) = landed else {
            return;
        };
        let now = Instant::now();
        let key = flown.key.clone();
        self.watch.parts.insert(key, Part::new(flown, watched, live, now));
        self.watch_keep_shown();
        self.watch_name_changer();
        self.watch_schedule();
    }

    // ---- what the server says ----

    /// A message of Entity Watch.
    pub(super) fn watch_push(&mut self, message: &Json) {
        if !self.watch.on {
            return;
        }
        let kind = text_of(message, "watch");
        match kind.as_str() {
            // the channel is there, or there again
            "open" => {
                self.watch.said = None;
                self.together_lost(Instant::now());
            }
            "off" => {
                self.watch.spoke = false;
                self.watch_end();
            }
            _ if text_of(message, "tab") != self.watch.tab => {}
            "hold" => {
                self.watch.member = text_of(message, "member");
                if let Some(minutes) = message
                    .get("expire")
                    .and_then(Json::as_u64)
                    .filter(|minutes| *minutes > 0)
                {
                    self.watch.expire = Duration::from_secs(minutes * 60);
                }
                for part in self.watch.parts.values_mut() {
                    let seconds = message.get("look").and_then(|look| look.get(&part.scope)?.as_u64());
                    part.every = seconds.filter(|seconds| *seconds > 0).map(Duration::from_secs);
                }
                // what the server has nothing for: after its restart every terminal asks, so not all at once
                for scope in message.get("missing").and_then(Json::as_array).into_iter().flatten() {
                    let told = Told {
                        changed: true,
                        ..Told::default()
                    };
                    self.watch_tell(
                        scope.as_str().unwrap_or_default(),
                        0,
                        told,
                        Why::Missing,
                        Duration::from_secs(5),
                    );
                }
            }
            "news" => {
                self.watch.heard = message.get("number").and_then(Json::as_u64);
                for news in message.get("scopes").and_then(Json::as_array).into_iter().flatten() {
                    let load = news.get("load").and_then(Json::as_u64).unwrap_or(0);
                    let spread = Duration::from_millis(1500);
                    let lapsed = flag_of(news, "lapsed");
                    self.watch_tell(
                        &text_of(news, "scope"),
                        load,
                        told_of(news),
                        if lapsed { Why::Lapsed } else { Why::News },
                        spread,
                    );
                }
            }
            "people" => {
                let records = message.get("records").cloned().unwrap_or_default();
                let any = records.as_array().is_some_and(|records| !records.is_empty());
                self.watch.people_due = any;
                self.watch.people_at = records;
                if any {
                    self.set_timer(
                        Timer::WatchPeople,
                        Instant::now() + Duration::from_millis(200) + part_of(Duration::from_secs(1)),
                    );
                } else {
                    self.timers.remove(&Timer::WatchPeople);
                    self.watch.people.clear();
                    self.watch.more = 0;
                }
            }
            _ => {}
        }
        self.watch_schedule();
    }

    /// The part `scope` was told of. `load` is the load the news are of: one shown since then has it already; 0 for what the
    /// server has none for.
    fn watch_tell(&mut self, scope: &str, load: u64, told: Told, why: Why, spread: Duration) {
        let now = Instant::now();
        let part = self
            .watch
            .parts
            .values_mut()
            .find(|part| part.scope == scope && part.is_watched());
        // the server has nothing for one it let go, which it said before
        let part = part.filter(|part| !(why == Why::Missing && part.lapsed));
        let Some(part) = part else {
            return;
        };
        let others = told.changed;
        if load == 0 || load >= part.shown {
            part.tell(told, why, spread, now);
        } else if others && part.own_until.is_some_and(|(_, from)| load >= from) {
            // of the load before the look, which has the change in it
            part.told.get_or_insert_default().add(told);
        } else {
            return;
        }
        if others && part.own_until.take().is_some() {
            part.due = Some(now);
        }
    }

    /// The page the session is in was hidden, closed or shown again. The user is among the people at a record while they see
    /// it, and fills in a form with others while there is a window to do it in. What is watched is watched on, so that a
    /// window that comes back is up to date.
    pub fn set_window(&mut self, window: Window) {
        let before = std::mem::replace(&mut self.window, window);
        if before != window && (before == Window::Gone || window == Window::Gone) {
            self.together_window(Instant::now());
        }
        if before != window && self.watch.on {
            self.watch.hidden = window != Window::Shown;
            self.watch_schedule();
        }
    }

    // ---- the looks ----

    /// A key was pressed, text pasted or the mouse used.
    pub(super) fn watch_used(&mut self) {
        if !self.watch.on {
            return;
        }
        let now = Instant::now();
        let back = now.duration_since(self.watch.used) > IDLE;
        self.watch.used = now;
        if back {
            self.watch_schedule();
            if self.watch.people_due {
                self.set_timer(Timer::WatchPeople, now);
            }
        }
    }

    fn watch_schedule(&mut self) {
        match self.watch.next(Instant::now()) {
            Some((_, at)) => self.set_timer(Timer::Watch, at),
            None => {
                self.timers.remove(&Timer::Watch);
            }
        }
    }

    /// The time of the next look came: one part at a time.
    pub(super) fn watch_turn(&mut self, now: Instant) {
        if !self.watch.on || self.watch.looking.is_some() {
            return;
        }
        let Some((key, _)) = self.watch.next(now).filter(|(_, at)| *at <= now) else {
            self.watch_schedule();
            return;
        };
        let call = self.watch_call(&key);
        let in_hand = self.is_in_hand();
        let Some(part) = self.watch.parts.get_mut(&key) else {
            return;
        };
        if part.lapsed && in_hand {
            part.due = Some(now + FOLLOW);
            self.watch_schedule();
            return;
        }
        if part.own_until.is_some_and(|(until, _)| until <= now) {
            // nobody else changed it: it is shown as it is
            if in_hand {
                part.due = Some(now + FOLLOW);
            } else {
                (part.own_until, part.told, part.due) = (None, None, None);
                self.watch_redraw(&key);
            }
            self.watch_schedule();
            return;
        }
        let is_told = part.due.take().is_some();
        part.renews = !is_told && now >= part.registered + self.watch.expire.saturating_sub(RENEW_BEFORE);
        if !is_told && part.every.is_some() {
            part.early = some_percent();
            part.told.get_or_insert(Told {
                by_clock: true,
                ..Told::default()
            });
        }
        // the waits are for news alone: after any number of looks by the clock these are looked at as soon
        if is_told && !part.told.as_ref().is_some_and(|told| told.by_clock) {
            part.looked = Some(now);
            part.step = (part.step + 1).min(WAITS.len() - 1);
        }
        // of a screen with something shown once all that is asked is whether the user may still see it
        match call.filter(|_| part.mark == Mark::Watched || part.lapsed) {
            Some(call) => {
                self.watch.looked = Some(now);
                self.watch.looking = Some(key);
                self.lanes.push(Purpose::Watch, call);
            }
            // it cannot be asked again as it was: the user reads it again, or not
            None => {
                part.at = now;
                let told = part.told.take().filter(|told| told.changed);
                self.watch_changed(&key, told);
            }
        }
        self.watch_schedule();
    }

    /// The request that loads the part `key` as it is on screen.
    fn watch_call(&self, key: &Key) -> Option<LinkCall> {
        match key {
            Key::Leaf => {
                let mut location = self.nav.location();
                // of the size it was loaded for, which the terminal may not have any more
                if let Some(part) = self.watch.parts.get(key) {
                    location.parameters.extend(part.sized.clone());
                }
                Some(LinkCall::Level {
                    path: super::shell::terminal_url(&location.path),
                    parameters: location.parameters,
                })
            }
            Key::Parent(path) => {
                let level = self
                    .nav
                    .parents()
                    .iter()
                    .find(|level| level.model.screen.path == *path)?;
                Some(LinkCall::Parent {
                    path: level_path(path),
                    page: self.path().to_string(),
                    parameters: level.parameters.clone(),
                })
            }
            Key::Fragment(id) => Some(LinkCall::Fragment {
                url: self.body_url(id)?,
                parameters: BTreeMap::new(),
            }),
        }
    }

    /// What a look found.
    pub(super) fn watch_looked(&mut self, landed: Option<Landed>, result: Result<Watched, LinkError>) {
        if let Some(Landed(flown, _)) = landed {
            self.watch_compare(&flown, result);
        }
        self.watch_schedule();
    }

    /// What a body with a text that others write is now: it is shown, with the reader where they are.
    pub(super) fn watch_followed(&mut self, landed: Option<Landed>, result: Result<ScreenModel, LinkError>) {
        let Some(Landed(flown, _)) = landed else {
            return self.watch_schedule();
        };
        let mut result = result;
        let watched = match &mut result {
            Ok(model) => Ok(model.watched.take().map(|watched| *watched).unwrap_or_default()),
            Err(err) => Err(err.clone()),
        };
        // one that has no place for a text typed in it is told of, and read with F5
        let keeps = match (&flown.key, &result) {
            (Key::Fragment(id), Ok(model)) => {
                let mut nodes = model.c.clone();
                crate::model::prefix_ids(&mut nodes, &format!("{id}/"));
                !self.loses_typed(id, &nodes)
            }
            _ => false,
        };
        let part = self.watch.parts.get_mut(&flown.key);
        let part = part.filter(|part| keeps && Some(part.load) == flown.looks);
        if let (
            Some(part),
            Key::Fragment(id),
            Ok(model),
            Ok(Watched {
                mark: Mark::Watched,
                look: Some(look),
            }),
        ) = (part, &flown.key, result, &watched)
        {
            let same = part.look.as_ref().is_some_and(|shown| shown.alike(look));
            let now = Instant::now();
            (part.load, part.at, part.look) = (flown.load, now, Some(look.clone()));
            (part.shown, part.registered) = (flown.load, now);
            (part.told, part.changed, part.failed) = (None, None, 0);
            part.live = has_live(&model.c);
            if !same {
                self.watch.followed += 1;
                self.rereading.insert(id.clone());
                let focused = self.focused_text();
                self.fragment_reply(id, Ok(model));
                if let Some((node, link)) = focused.filter(|(node, _)| node.starts_with(&format!("{id}/"))) {
                    self.focus_text_again(&node, link);
                }
            }
        } else {
            self.watch_compare(&flown, watched);
        }
        self.watch_schedule();
    }

    /// The text that has the focus, by its node: on one of its numbered links, or on none.
    fn focused_text(&self) -> Option<(String, Option<(usize, LinkInfo)>)> {
        let Some(item) = self.focus() else {
            return (!self.focus.is_empty()).then(|| (self.focus_kept.clone(), None));
        };
        let (node, number) = item.key.rsplit_once("#ref")?;
        let link = self.index.links.get(&item.key)?.clone();
        Some((node.to_string(), Some((number.parse().ok()?, link))))
    }

    /// The focus stays on the link of the text it was on, which may have another number now; when that is gone, on the text.
    fn focus_text_again(&mut self, node: &str, link: Option<(usize, LinkInfo)>) {
        let nearest = link.and_then(|(number, link)| {
            let numbers = (1..).map(|at| (at, crate::layout::ref_id(node, at)));
            let links = numbers.map_while(|(at, key)| Some((at, self.index.links.get(&key)?)));
            let same = links.filter(|(_, one)| (&one.url, &one.text) == (&link.url, &link.text));
            same.map(|(at, _)| at).min_by_key(|at| at.abs_diff(number))
        });
        if !nearest.is_some_and(|at| self.focus_key(&crate::layout::ref_id(node, at))) {
            self.focus_text(node);
        }
    }

    /// How often a text that others write was shown anew, while there is one on screen.
    pub fn followed(&self) -> Option<u64> {
        let live = self.watch.parts.values().any(|part| part.live);
        live.then_some(self.watch.followed)
    }

    fn watch_compare(&mut self, flown: &Flown, result: Result<Watched, LinkError>) {
        let now = Instant::now();
        let in_hand = self.is_in_hand();
        let Some(part) = self.watch.parts.get_mut(&flown.key) else {
            return;
        };
        if Some(part.load) != flown.looks {
            // loaded again meanwhile, of which the server knows the later request: once more
            if flown.load > part.load {
                part.told.get_or_insert_default();
                part.due = Some(now);
            }
            return;
        }
        let told = part.told.take().unwrap_or_default();
        let lapsed = part.lapsed;
        let watched = match result {
            Ok(watched) => watched,
            // not any more, or it is gone: as it is for one who comes to it now
            Err(LinkError::Refused { text, gone }) if lapsed || !gone => {
                if in_hand {
                    (part.told, part.lapsed, part.due) = (Some(told), true, Some(now + FOLLOW));
                } else {
                    self.watch_refused(&flown.key, &text);
                }
                return;
            }
            Err(_) => {
                // no answer now: what was told is still to be looked at, for a while
                part.failed += 1;
                if part.failed <= RETRIES && told.changed {
                    part.told = Some(told);
                    part.due = Some(now + RETRY.max(Duration::from_secs(WAITS[part.step])));
                }
                // not again before the next use, when it only ran out
                part.at = now;
                return;
            }
        };
        part.failed = 0;
        part.lapsed = false;
        let look = match watched {
            Watched {
                mark: Mark::Watched,
                look: Some(look),
            } => look,
            // a screen that cannot be looked at quietly
            watched => {
                part.at = now;
                part.refuses = watched.mark == Mark::Refused;
                if watched.mark == Mark::Once {
                    (part.load, part.shown, part.registered) = (flown.load, flown.load, now);
                }
                if part.refuses && part.renews {
                    // The server lets it go soon, and would then ask for it as for one that it knows nothing of: that is no
                    // change. It is named no more until it is read again.
                    part.mark = Mark::None;
                }
                let told = Some(told).filter(|told| told.changed);
                self.watch_changed(&flown.key, told);
                return;
            }
        };
        let shown = std::mem::replace(&mut part.load, flown.load);
        (part.at, part.registered) = (now, now);
        let is_same = part.look.as_ref().is_some_and(|shown| shown.alike(&look));
        if is_same || !told.by_clock {
            part.shown = flown.load;
        }
        if is_same {
            part.look = Some(look);
            (part.doubt, part.own_until) = (None, None);
            part.restless = 0;
            // someone took it back
            part.changed = None;
            self.watch_name_changer();
            self.together_looked();
            return;
        }
        if lapsed {
            if in_hand {
                (part.told, part.lapsed, part.due) = (Some(told), true, Some(now + FOLLOW));
            } else {
                self.watch_redraw(&flown.key);
            }
            return;
        }
        if told.by_clock {
            match part.found_by_clock(look) {
                // not taken for seen: news of it are compared with what is shown
                Found::Nothing => {}
                Found::Again(wait) => (part.told, part.due) = (Some(told), Some(now + wait)),
                Found::Another => self.watch_changed(&flown.key, Some(told)),
            }
            return;
        }
        if let Some(changed) = &mut part.changed {
            changed.add(told);
            self.watch_name_changer();
            return;
        }
        if told.own && !told.changed {
            // The user's own save here, and maybe another's change with it that is not told yet. What is not shown is not taken
            // for seen.
            let from = part.own_until.map_or(shown, |(_, from)| from.min(shown));
            (part.told, part.own_until, part.due) = (Some(told), Some((now + HEAR, from)), Some(now + HEAR));
            return;
        }
        part.own_until = None;
        if told.records.is_empty() {
            if part.restless >= ROUNDS {
                return;
            }
            // of something it shows, or of nothing (the server was started again): seen twice before it counts
            let before = part.doubt.take();
            if !before.as_ref().is_some_and(|before| before.alike(&look)) {
                part.restless += u8::from(before.is_some());
                if part.restless < ROUNDS {
                    (part.doubt, part.told, part.due) = (Some(look), Some(told), Some(now));
                }
                return;
            }
            part.restless = 0;
        }
        part.doubt = None;
        self.watch_changed(&flown.key, Some(told));
    }

    /// The part `key` is another than the one shown.
    fn watch_changed(&mut self, key: &Key, told: Option<Told>) {
        let (Some(part), Some(told)) = (self.watch.parts.get_mut(key), told) else {
            return;
        };
        part.changed.get_or_insert_default().add(told);
        self.watch_name_changer();
    }

    // ---- what is shown without F5 ----

    /// Whether the user is at something that a screen shown anew would take from under their hands: a list of choices, a
    /// question, a card they move, or a save or another screen on its way. Not a dialog or a row's editor, which stay with
    /// their record, and not a text.
    fn is_in_hand(&self) -> bool {
        let is_open = |overlay: &Overlay| !matches!(overlay, Overlay::Dialog(_) | Overlay::Row(..));
        let on_its_way = |purpose: &Purpose| matches!(purpose, Purpose::Level | Purpose::Transition | Purpose::Login);
        let is_moving = |(id, info): (&String, &ComponentInfo)| {
            let moves = crate::components::find(&info.name).is_some_and(|component| component.shows_rows());
            moves && self.components.get(id).is_some_and(ComponentState::is_moving)
        };
        self.overlays.iter().any(is_open)
            || self.index.components.iter().any(is_moving)
            || self.lanes.any_waiting(on_its_way)
    }

    /// Read the part `key` again and show it as it is now, without a word.
    fn watch_redraw(&mut self, key: &Key) {
        match key {
            Key::Leaf => self.reload_quietly(),
            Key::Parent(path) => {
                let mut parents = self.nav.parents().iter();
                let level = parents.find(|level| level.model.screen.path == *path);
                if let Some(parameters) = level.map(|level| level.parameters.clone()) {
                    self.reload_parent(path.clone(), parameters);
                }
            }
            Key::Fragment(id) => self.reread_body(id),
        }
    }

    /// The screen did not come again: it is looked at once more later.
    pub(super) fn watch_not_redrawn(&mut self) {
        if let Some(part) = self.watch.parts.get_mut(&Key::Leaf) {
            (part.lapsed, part.due) = (true, Some(Instant::now() + RETRY));
        }
        self.watch_schedule();
    }

    /// The user does not have the part `key` any more, or it is gone: it goes, and what stands in its place is what one who
    /// comes to it now is told. It is not asked for again before they read it again themselves.
    fn watch_refused(&mut self, key: &Key, text: &str) {
        if let Some(part) = self.watch.parts.get_mut(key) {
            (part.mark, part.lapsed, part.changed) = (Mark::None, false, None);
        }
        self.watch_name_changer();
        let typed = self.typed_in();
        match key {
            Key::Leaf => {
                let mut screen = self.model().screen.clone();
                screen.title = screen.path_titles.last().cloned().unwrap_or_default();
                let model = ScreenModel {
                    v: crate::model::MODEL_VERSION,
                    screen,
                    c: vec![Node::Error {
                        id: "#refused".to_string(),
                        text: text.to_string(),
                    }],
                    ..ScreenModel::default()
                };
                let parameters = self.nav.leaf_parameters().clone();
                self.nav.set_leaf(model, parameters);
                self.reindex(true);
                // the menu beside it is of what they have now too
                let path = self.path().to_string();
                self.request_shell(&path);
            }
            Key::Parent(path) => {
                self.nav.drop_parent(path);
                self.reindex(true);
            }
            Key::Fragment(id) => {
                self.rereading.insert(id.clone());
                let text = text.to_string();
                self.fragment_reply(id, Err(LinkError::Refused { text, gone: false }));
            }
        }
        self.close_gone();
        self.tell_kept(typed);
    }

    /// The fields the user typed in, by their keys, with what the screen calls them. Not a password, which is not to be said.
    pub(super) fn typed_in(&self) -> Vec<(String, String)> {
        let named = |key: &String| {
            let field = self.index.fields.get(node_of(key))?;
            if matches!(field.widget, Widget::Password {}) {
                return None;
            }
            let title = if field.title.is_empty() {
                &field.name
            } else {
                &field.title
            };
            Some((key.clone(), title.clone()))
        };
        self.own_edits().filter_map(named).collect()
    }

    /// The screen was shown anew without the user: what they had `typed` in fields it does not have any more is told, and kept
    /// while they stay.
    pub(super) fn tell_kept(&mut self, typed: Vec<(String, String)>) {
        let has_no_place = |key: &String| self.edits.is_dirty(key) && !self.index.fields.contains_key(node_of(key));
        let texts: Vec<String> = typed
            .into_iter()
            .filter(|(key, _)| has_no_place(key))
            .map(|(key, title)| format!("{title} {}", self.edits.get(&key)))
            .collect();
        if !texts.is_empty() {
            let text = texts.join(", ");
            self.set_message(
                format!("What you typed has no place here now, and is kept while you stay here: {text}"),
                true,
            );
        }
    }

    /// Close the dialogs and editors of what the screen does not have any more.
    pub(super) fn close_gone(&mut self) {
        let index = &self.index;
        self.overlays.retain(|overlay| match overlay {
            Overlay::Dialog(id) => index.dialogs.contains_key(id),
            Overlay::Row(list, at) => index.lists.get(list).is_some_and(|list| *at < list.rows.len()),
            _ => true,
        });
        self.rebuild_focus();
    }

    // ---- who ----

    /// Ask who made the change that waits, once for its records.
    fn watch_name_changer(&mut self) {
        let mut records: Vec<Json> = Vec::new();
        for ((entity, id), by) in self.watch.waiting().unwrap_or_default() {
            let record = json!([entity, id]);
            if *by == By::User && !records.contains(&record) {
                records.push(record);
            }
        }
        let records = Json::Array(records);
        if records == self.watch.changer_at {
            return;
        }
        self.watch.changer.clear();
        self.watch.changer_at = records.clone();
        self.lanes.cancel(&Purpose::WatchName);
        if records.as_array().is_some_and(|records| !records.is_empty()) {
            self.watch_ask_people(Purpose::WatchName, &records, true);
        }
    }

    fn watch_ask_people(&mut self, purpose: Purpose, records: &Json, last_change: bool) {
        let mut parameters = BTreeMap::from([("records".to_string(), records.to_string())]);
        if last_change {
            parameters.insert("lastChange".to_string(), "true".to_string());
        }
        let call = LinkCall::Json {
            url: "/watchPeople".to_string(),
            method: "get".to_string(),
            parameters,
        };
        self.lanes.push(purpose, call);
    }

    pub(super) fn watch_name_reply(&mut self, result: Result<Json, LinkError>) {
        // no answer: it is someone
        let Ok(value) = result else { return };
        let records = value.get("recordList").and_then(Json::as_array).into_iter().flatten();
        let changer = records
            .filter_map(|record| record.get("changedBy").filter(|by| by.is_object()))
            .next();
        if let Some(changer) = changer {
            self.watch.changer = person_name(changer);
        }
    }

    /// Who the others are is asked soon after they came, by a terminal that is used.
    pub(super) fn watch_people_turn(&mut self) {
        if !self.watch.on || !self.watch.people_due || self.watch.used.elapsed() > IDLE {
            return;
        }
        self.watch.people_due = false;
        let records = self.watch.people_at.clone();
        self.watch_ask_people(Purpose::WatchPeople, &records, false);
    }

    pub(super) fn watch_people_reply(&mut self, result: Result<Json, LinkError>) {
        // what comes after everyone left is not theirs any more
        let any = self
            .watch
            .people_at
            .as_array()
            .is_some_and(|records| !records.is_empty());
        let (Ok(value), true) = (result, any) else {
            return;
        };
        let mut people: Vec<Person> = Vec::new();
        let mut more = 0;
        for record in value.get("recordList").and_then(Json::as_array).into_iter().flatten() {
            more += record.get("more").and_then(Json::as_u64).unwrap_or(0);
            for person in record.get("people").and_then(Json::as_array).into_iter().flatten() {
                let person = Person {
                    name: person_name(person),
                    editing: flag_of(person, "editing"),
                    marks: Some(text_of(person, "mark"))
                        .filter(|mark| !mark.is_empty())
                        .into_iter()
                        .collect(),
                };
                match people.iter_mut().find(|known| known.name == person.name) {
                    Some(known) => {
                        known.editing |= person.editing;
                        known.marks.extend(person.marks);
                    }
                    None => people.push(person),
                }
            }
        }
        self.watch.people = people;
        self.watch.more = more;
    }

    // ---- what the title line says ----

    /// That the screen changed since it was read, and by whom.
    pub fn changed_notice(&self) -> Option<Notice> {
        let records = self.watch.waiting()?;
        let key = self.key_label(Action::Refresh);
        let by = if !self.watch.changer.is_empty() {
            format!(" by {}", self.watch.changer)
        } else if !records.is_empty() && records.iter().all(|(_, by)| *by == By::You) {
            " by you elsewhere".to_string()
        } else {
            String::new()
        };
        Some(Notice {
            text: format!("Changed{by}, {key} reads it"),
            short: format!("Changed ({key})"),
            hint: String::new(),
        })
    }

    /// The key of an action, as the notices name it.
    pub(super) fn key_label(&self, action: Action) -> String {
        let chords = self.keys.chords(action);
        chords
            .first()
            .map_or_else(|| action.title().to_string(), |press| press.label())
    }

    /// Who fills in a form with the user, or offers to, else who else has the screen's records open.
    pub fn people_notice(&self) -> Option<Notice> {
        if let Some(notice) = self.together_notice() {
            return Some(notice);
        }
        let watch = &self.watch;
        if watch.people.is_empty() {
            return None;
        }
        let named: Vec<String> = watch
            .people
            .iter()
            .take(NAMED)
            .map(|person| format!("{}{}", person.name, if person.editing { " (editing)" } else { "" }))
            .collect();
        let count = watch.people.len() + usize::try_from(watch.more).unwrap_or(0);
        let more = match count - named.len() {
            0 => String::new(),
            more => format!(" +{more}"),
        };
        Some(Notice {
            text: format!("Also here: {}{more}", named.join(", ")),
            short: format!("+{count} here"),
            hint: self.together_hint(),
        })
    }

    /// The name of one who fills in a form with the user, when the user may see it.
    pub(super) fn name_of_mark(&self, mark: &str) -> String {
        let person = self
            .watch
            .people
            .iter()
            .find(|person| person.marks.iter().any(|one| one == mark));
        person.map_or_else(|| "Someone".to_string(), |person| person.name.clone())
    }

    // ---- fields and saves ----

    /// The open dialogs whose own body changed since it was read.
    pub(super) fn watch_changed_dialogs(&self) -> Vec<String> {
        let open = self.dialogs_open();
        let changed = self.watch.changed_bodies().filter(|id| open.contains(&id.as_str()));
        changed.cloned().collect()
    }

    /// The screen comes again with `fresh` values: each field typed in whose value is another now is asked about. The text
    /// typed stays until it is answered.
    pub(super) fn ask_typed_over(&mut self, fresh: &BTreeMap<String, String>) {
        let asked: Vec<TypedOver> = self
            .edits
            .changed_under(fresh)
            .into_iter()
            .filter(|key| {
                let now = fresh.get(key).map_or("", String::as_str);
                !self.together_settled(key, now) && !self.was_present(key, now)
            })
            .map(|key| {
                let theirs = fresh.get(&key).map(String::as_str).unwrap_or_default();
                self.typed_over(&key, self.edits.get(&key), theirs, false)
            })
            .collect();
        // the last pushed is the first asked
        for field in asked.into_iter().rev() {
            self.ask_typed(field);
        }
    }

    /// Whether a field that came with the time it was made at comes with the present time again, which nobody set.
    fn was_present(&self, key: &str, now: &str) -> bool {
        let was = self
            .present
            .get(key)
            .is_some_and(|came| came == self.edits.original(key));
        was && self
            .index
            .fields
            .get(key)
            .is_some_and(|field| self.is_present(field, now))
    }

    /// Note which of the dates and times in `fresh`, about to be taken, are the present time.
    pub(super) fn note_present(&mut self, fresh: &BTreeMap<String, String>) {
        let mut present = std::mem::take(&mut self.present);
        present.retain(|key, came| fresh.get(key) == Some(came));
        for field in self.index.fields.values() {
            let Some(value) = fresh.get(&field.id) else { continue };
            // one that is what it was before is as old as that
            if self.edits.original(&field.id) != value && self.is_present(field, value) {
                present.insert(field.id.clone(), value.clone());
            }
        }
        self.present = present;
    }

    /// The question about the field `key`, in which the user typed `mine` and another `theirs`. `draft`: it shows the
    /// other's now.
    pub(super) fn typed_over(&self, key: &str, mine: &str, theirs: &str, draft: bool) -> TypedOver {
        let node = key.split('#').next().unwrap_or(key);
        let shown = |value: &str| {
            let choice = self.index.choices(node).iter().find(|choice| choice.value == value);
            let label = choice
                .map(|choice| choice.label.clone())
                .filter(|label| !label.is_empty());
            label.unwrap_or_else(|| value.to_string())
        };
        let field = self.index.fields.get(node);
        let title = field.map(|field| {
            if field.title.is_empty() {
                &field.name
            } else {
                &field.title
            }
        });
        TypedOver {
            key: key.to_string(),
            label: title.cloned().unwrap_or_else(|| node.to_string()),
            mine: shown(mine),
            theirs: shown(theirs),
            draft: draft.then(|| mine.to_string()),
        }
    }

    /// The labels of a field's values came: a question that is open about it says them.
    pub(super) fn relabel_typed_over(&mut self, key: &str) {
        let asked = self.overlays.iter().position(|overlay| match overlay {
            Overlay::Confirm(confirm) => confirm.is_about(key),
            _ => false,
        });
        let Some(Overlay::Confirm(confirm)) = asked.map(|at| &self.overlays[at]) else {
            return;
        };
        let ConfirmKind::Changed(field) = &confirm.kind else {
            return;
        };
        let shown = self.edits.get(key);
        let field = match &field.draft {
            Some(mine) => self.typed_over(key, mine, shown, true),
            None => self.typed_over(key, shown, self.edits.original(key), false),
        };
        if let Some(Overlay::Confirm(confirm)) = asked.and_then(|at| self.overlays.get_mut(at)) {
            confirm.kind = ConfirmKind::Changed(field);
        }
    }

    /// The parts of the screen that `form` is in: one, or for a body within a body both.
    fn parts_of(&self, form: &FormInfo) -> Vec<Key> {
        let within = |id: &str| form.id.strip_prefix(id).is_some_and(|rest| rest.starts_with('/'));
        let bodies: Vec<Key> = self
            .watch
            .parts
            .keys()
            .filter(|key| matches!(key, Key::Fragment(id) if within(id)))
            .cloned()
            .collect();
        if !bodies.is_empty() {
            return bodies;
        }
        let holds = |nodes: &[Node]| {
            let mut found = false;
            // by its fields, as a list's rows are forms with no node of their own
            crate::model::walk(nodes, &mut |node| {
                found |= matches!(node, Node::Field { id, .. } if form.fields.contains(id));
            });
            found
        };
        if let Some(level) = self.nav.parents().iter().find(|level| holds(&level.model.c)) {
            vec![Key::Parent(level.model.screen.path.clone())]
        } else if holds(&self.model().c) {
            vec![Key::Leaf]
        } else {
            Vec::new()
        }
    }

    /// Whether `form` may be saved now. No when the part of the screen it is in changed since it was read: then
    /// the user is asked first.
    pub(super) fn watch_may_save(&mut self, form: &FormInfo, save: impl FnOnce() -> Save) -> bool {
        if std::mem::take(&mut self.watch.save_anyway) || !self.watch.on {
            return true;
        }
        let changed = |key: &Key| self.watch.parts.get(key).is_some_and(|part| part.changed.is_some());
        let stale = self.parts_of(form).iter().any(changed);
        if stale {
            self.overlays.push(Overlay::Confirm(Confirm::stale(save())));
        }
        !stale
    }

    // ---- for the forms filled in together ----

    pub(super) fn watches(&self) -> bool {
        self.watch.on
    }

    pub(super) fn watch_tab(&self) -> &str {
        &self.watch.tab
    }

    /// The load that what the form shows is of; 0 when that is known to be older than the record.
    pub(super) fn watch_load(&self, form: &str) -> u64 {
        let parts = self.index.forms.get(form).map(|form| self.parts_of(form));
        let part = parts.and_then(|parts| self.watch.parts.get(parts.first()?));
        part.filter(|part| part.changed.is_none()).map_or(0, |part| part.load)
    }

    /// The body, of a dialog or a container, that the form is in.
    pub(super) fn form_body(&self, form: &str) -> Option<String> {
        let form = self.index.forms.get(form)?;
        self.parts_of(form).into_iter().find_map(|key| match key {
            Key::Fragment(id) => Some(id),
            _ => None,
        })
    }

    /// These forms are filled in together: their parts are read again while they are.
    pub(super) fn watch_share(&mut self, forms: &[String]) {
        let forms = forms.iter().filter_map(|form| self.index.forms.get(form));
        let shared: BTreeSet<Key> = forms.flat_map(|form| self.parts_of(form)).collect();
        if shared != self.watch.shared {
            self.watch.shared = shared;
            self.watch_schedule();
        }
    }

    /// A form is about to be joined: its part is read again when the server's word on it is an old one.
    pub(super) fn watch_part_is_fresh(&mut self, form: &str, now: Instant) {
        let keys = self
            .index
            .forms
            .get(form)
            .map(|form| self.parts_of(form))
            .unwrap_or_default();
        for key in keys {
            if let Some(part) = self.watch.parts.get_mut(&key) {
                if part.due.is_none() && now.duration_since(part.at) > RENEW_SHARED {
                    part.due = Some(now);
                }
            }
        }
        self.watch_schedule();
    }

    /// The answer to that question was to save anyway.
    pub(super) fn save_anyway(&mut self, save: Save) {
        self.watch.save_anyway = true;
        self.submit_form_with(&save.form, save.then, save.pressed);
        self.watch.save_anyway = false;
    }
}

/// What the answer to a request says of a part, and whether it has a text that others write: nothing for a look, which answers
/// for itself.
pub(super) struct Landed(Flown, Option<(Watched, bool)>);

fn has_live(nodes: &[Node]) -> bool {
    let mut found = false;
    crate::model::walk(nodes, &mut |node| {
        found |= matches!(node, Node::Markdown { live: true, .. })
    });
    found
}

impl Watch {
    /// The word to the server of a session that shows nothing it watches.
    fn nothing(&self) -> Json {
        // a load still on its way is not to be taken for one that was given up
        let up_to = self
            .flying
            .values()
            .map(|flown| flown.load)
            .min()
            .map_or(self.loads, |load| load - 1);
        let mut message = json!({
            "watch": "live", "tab": self.tab, "visible": true, "editing": false, "scopes": [], "upTo": up_to,
        });
        if let Some(heard) = self.heard {
            message["heard"] = Json::from(heard);
        }
        message
    }
}
