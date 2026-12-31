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

//! Entity Watch (docs/logic/Entity-Watch.md): which records each open browser tab shows, so a tab is told when one of them is
//! changed elsewhere, and who else has a record open is known.
//!
//! A request that renders a part of a tab's screen reads with a collector on its thread ([`read::start`]), which notes
//! each record a find gives it; when the render is done they are registered as the watch set of that part
//! ([`Watches::register`]). Each write notes the record's key in its transaction ([`note`]), and the commit looks the
//! keys up ([`Watches::publish`]) and leaves news for the tabs that show them, which the host sends over their sockets
//! ([`Watches::take_news`]). News say that something changed, never what to: the tab reads its screen again, as its own
//! user.
//!
//! The lists a page shows are held by their conditions ([`lists`]): a row that another write puts into one or takes out is
//! news as well, judged from the values the write has ([`written`], [`answer`]).
//!
//! All of it counts for as long as what the page was read by does: the rights of its user ([`rights`]) and what their entity
//! filters were made of ([`grounds`]). Then the tab is told only to read it again ([`Watches::take_news`]).
//!
//! With no tab open and no collector running, a write costs one atomic load ([`Watches::noting`]).

mod answer;
mod ask;
mod away;
mod column;
mod facet;
mod forms;
pub mod grounds;
mod index;
mod key;
mod lists;
mod news;
pub(crate) mod note;
mod people;
pub(crate) mod plan;
pub mod read;
pub(crate) mod rights;
mod ring;
pub(crate) mod rows;
mod sealed;
mod settings;
mod share;
mod standing;
mod standing_lists;
mod tabs;
mod times;
mod wanted;
pub(crate) mod written;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};
use std::time::Instant;

use moqui_lib::node::MNode;
use moqui_lib::sync::{lock, read as read_lock, write as write_lock};
use moqui_vault::keys::Key32;

pub use away::{AwayNews, AwayPart, AwayWord, Renderer};
pub use forms::{Form, Shown};
pub use key::HashKey;
pub use lists::{LeftOut, ListCounters, Silent};
pub use news::{Change, Focus, FocusChange, Origin, ScopeNews, TabNews};
pub use note::note_changed;
pub use people::{People, PeopleNews, Person, Present};
pub use plan::{record_key, shown_record, ShownRecord};
pub use ring::Mark;
pub use settings::{Settings, BYTES_PER_WATCH};
pub use share::{Shared, SharedChange, SharedRow, SharedRows};
pub use standing::{NewsOf, StandingNews};
pub use standing_lists::HeldLists;
pub use tabs::{Counters, Credential, Live, TabKey};
pub use wanted::Wanted;

use answer::Judging;
use ask::Asks;
pub(crate) use facet::groups;
use facet::List;
use index::Index;
use lists::{Basis, Lists, Validity, Waited};
use ring::{Record, Ring};
use share::{ForOthers, Outgoing};
use standing::Standing;
use tabs::{Batch, Check, Limits, NewSet, Tabs, Why};
use written::ListNews;

/// For each user the grounds that their news wait for, with the questions asked before those news were closed.
type WaitedBy = HashMap<Arc<str>, Vec<(u64, u64)>>;

/// How long a change is kept for a render that began before it: longer than any transaction or request runs.
const RING_AGE: u64 = 15 * 60_000;
/// The checks a minute that are not counted as a user's own requests, over all their tabs ([`Watches::may_check`]).
const CHECKS_PER_MINUTE: u32 = 120;
/// How far a replica may be behind the database a change was committed to.
const REPLICA_LAG: u64 = 30_000;
/// News that wait longer than this, in milliseconds, for what a user's filters were made of are counted.
const LATE: u64 = 5_000;
/// What ends within this time, in milliseconds, is not left to the host's next turn without news.
const ENDS_SOON: u64 = 5_000;
/// How long what another member rendered may be on its way here.
const MEMBER_LAG: u64 = 3_000;
/// The steps ([`Judging`]) that a page whose lists a replica gave may take to look for what that did not have.
const BEHIND_STEPS: usize = 500_000;

/// Milliseconds on a clock that only goes forward.
fn now() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    // from one minute, so a time a minute ago is never before the start
    u64::try_from(START.elapsed().as_millis()).unwrap_or(u64::MAX - 60_000) + 60_000
}

struct InForce {
    settings: Settings,
    memory_limit: Option<u64>,
    limits: Limits,
}

impl InForce {
    fn new(settings: Settings, memory_limit: Option<u64>) -> Self {
        let records = settings.record_limit(memory_limit);
        // as much memory again as the watches of records may take
        let watched = records.saturating_mul(usize::try_from(BYTES_PER_WATCH).unwrap_or(usize::MAX));
        let list_bytes = match settings.max_records {
            Some(_) => watched,
            None => watched.max(settings::LEAST_LIST_BYTES),
        };
        let limits = Limits {
            records,
            user_records: (records / 100).saturating_mul(settings.max_user_percent).max(1),
            tab_records: settings.max_tab_records,
            tab_lists: settings.max_tab_lists,
            list_bytes,
            user_list_bytes: (list_bytes / 100).saturating_mul(settings.max_user_percent),
            user_tabs: settings.max_user_tabs,
            expire: settings.expire_minutes.saturating_mul(60_000),
        };
        Self {
            settings,
            memory_limit,
            limits,
        }
    }
}

/// The numbers of the entities, given as each is first used.
#[derive(Default)]
struct Entities {
    names: Vec<Arc<str>>,
    numbers: HashMap<Arc<str>, u32>,
}

/// What the registry holds, for its gauges and the status page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub tabs: usize,
    pub sets: usize,
    pub watches: usize,
    /// The records watched, each counted once.
    pub records: usize,
    pub limit: usize,
    /// The conditions of lists held, each counted once.
    pub lists: usize,
    /// About how much memory it all takes.
    pub bytes: usize,
    pub counters: Counters,
    pub of_lists: ListCounters,
}

/// The part of a tab's screen a set of watches is for.
#[derive(Debug, Clone)]
pub struct Part {
    pub key: TabKey,
    pub credential: Credential,
    pub scope: Arc<str>,
    pub load: u64,
}

/// Who watches a record a screen is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watcher {
    /// With an empty tab for a user at another member of the cluster.
    pub key: TabKey,
    pub scope: Arc<str>,
    pub visible: bool,
    pub editing: bool,
    /// The screen lets its viewers be shown.
    pub shown: bool,
    /// The user's page had the record to show ([`Focus::read`]), and did not only name it.
    pub read: bool,
}

type Waker = Arc<dyn Fn() + Send + Sync>;

/// The registry of one entity facade ([`super::EntityFacade::watches`]).
pub struct Watches {
    in_force: RwLock<Arc<InForce>>,
    /// Tabs, collectors at work, standing watches and cluster members with tabs: with none, writes note nothing.
    interest: AtomicUsize,
    /// None: nothing is watched.
    hash_key: OnceLock<Option<HashKey>>,
    /// What the keys of rows are sealed with for the other members of a cluster ([`sealed`]).
    seal_key: OnceLock<Key32>,
    entities: RwLock<Entities>,
    index: Index,
    // the order of the locks: tabs, then a shard of the index, the ring or those of the lists; never the other way
    tabs: Mutex<Tabs>,
    ring: Mutex<Ring>,
    /// Entities of which some records changed and which ones is not known, resolved when the news are taken.
    wide: Mutex<HashMap<u32, Arc<Change>>>,
    waker: RwLock<Option<Waker>>,
    /// The changes committed here, for the members of the cluster that have tabs ([`Watches::share`]).
    outgoing: Mutex<Option<Outgoing>>,
    sharing: AtomicBool,
    standing: Standing,
    /// The lists of the pages, by their conditions.
    lists: Arc<Lists>,
    /// The rows the database is to be asked for ([`Watches::answer_asks`]).
    asks: Mutex<Asks>,
    /// The checks of each user that were not counted: when the minute they are in began, and how many.
    checks: Mutex<HashMap<Arc<str>, (u64, u32)>>,
}

impl Default for Watches {
    fn default() -> Self {
        Self {
            in_force: RwLock::new(Arc::new(InForce::new(Settings::default(), None))),
            interest: AtomicUsize::new(0),
            hash_key: OnceLock::new(),
            seal_key: OnceLock::new(),
            entities: RwLock::default(),
            index: Index::default(),
            tabs: Mutex::default(),
            ring: Mutex::default(),
            wide: Mutex::default(),
            waker: RwLock::new(None),
            outgoing: Mutex::new(None),
            sharing: AtomicBool::new(false),
            standing: Standing::default(),
            lists: Arc::default(),
            asks: Mutex::default(),
            checks: Mutex::default(),
        }
    }
}

impl Watches {
    /// Take the settings of the merged conf; one that turns the watches off drops them all.
    pub fn configure(&self, conf: &MNode) {
        let settings = Settings::from_conf(conf);
        let memory_limit = read_lock(&self.in_force).memory_limit;
        let enabled = settings.enabled;
        *write_lock(&self.in_force) = Arc::new(InForce::new(settings, memory_limit));
        if !enabled {
            self.clear_all();
        }
    }

    /// The memory this process may use, which an unset `max-records` is a share of.
    pub fn set_memory_limit(&self, bytes: Option<u64>) {
        let mut held = write_lock(&self.in_force);
        *held = Arc::new(InForce::new(held.settings.clone(), bytes));
    }

    #[must_use]
    pub fn settings(&self) -> Settings {
        read_lock(&self.in_force).settings.clone()
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        read_lock(&self.in_force).settings.enabled
    }

    /// Set the key the records are hashed with, before the first is: one for the cluster. Whether it is the one in force:
    /// once a record was hashed another changes nothing.
    pub fn set_hash_key(&self, key: HashKey) -> bool {
        *self.hash_key.get_or_init(|| Some(key)) == Some(key)
    }

    fn hash_key(&self) -> Option<HashKey> {
        *self.hash_key.get_or_init(HashKey::random)
    }

    /// Set the key that the keys of rows are sealed with: one for the cluster, and for nothing else. With none they are not sent.
    pub fn set_seal_key(&self, key: Key32) {
        // the first counts
        let _ = self.seal_key.set(key);
    }

    fn seal_key(&self) -> Option<&Key32> {
        self.seal_key.get()
    }

    /// What is called when there are news after there were none.
    pub fn set_waker(&self, waker: Option<Waker>) {
        *write_lock(&self.waker) = waker;
    }

    fn wake(&self) {
        let waker = read_lock(&self.waker).clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Whether a write is to be noted.
    #[inline]
    #[must_use]
    pub fn noting(&self) -> bool {
        self.interest.load(Ordering::Relaxed) != 0
    }

    /// Note writes from now on for as long as the guard lives: a collector is at work, or a cluster member has tabs.
    pub fn take_interest(self: &Arc<Self>) -> Interest {
        self.interest.fetch_add(1, Ordering::SeqCst);
        Interest(Arc::clone(self))
    }

    /// Work on the tabs, counting those opened and gone in the interest.
    fn with_tabs<R>(&self, body: impl FnOnce(&mut Tabs) -> R) -> R {
        let mut tabs = lock(&self.tabs);
        let before = tabs.tabs.len();
        let waits = |tabs: &Tabs| !tabs.presence.moved.is_empty() || tabs.forms.any_new();
        let waited = waits(&tabs);
        let out = body(&mut tabs);
        let after = tabs.tabs.len();
        let moved = !waited && waits(&tabs);
        if after > before {
            self.interest.fetch_add(after - before, Ordering::SeqCst);
        } else {
            self.interest.fetch_sub(before - after, Ordering::SeqCst);
        }
        drop(tabs);
        if moved || (before == 0 && after > 0) {
            // people came or left, or the first tab: the other members of the cluster are to send their changes
            self.wake();
        }
        out
    }

    #[must_use]
    pub fn has_tabs(&self) -> bool {
        lock(&self.tabs).tabs.len() > 0
    }

    /// The number of `entity` (its full name) in this process.
    pub fn number(&self, entity: &str) -> u32 {
        if let Some(number) = read_lock(&self.entities).numbers.get(entity) {
            return *number;
        }
        let mut entities = write_lock(&self.entities);
        if let Some(number) = entities.numbers.get(entity) {
            return *number;
        }
        let number = u32::try_from(entities.names.len()).unwrap_or(u32::MAX);
        let name: Arc<str> = Arc::from(entity);
        entities.names.push(Arc::clone(&name));
        entities.numbers.insert(name, number);
        number
    }

    /// The full name of the entity with the number `entity`.
    #[must_use]
    pub fn name(&self, entity: u32) -> Arc<str> {
        read_lock(&self.entities)
            .names
            .get(entity as usize)
            .cloned()
            .unwrap_or_default()
    }

    fn mark(&self) -> Mark {
        lock(&self.ring).mark(now())
    }

    /// Records to register that no render read: each one's key ([`record_key`]) and its entity's number, true as of now.
    #[must_use]
    pub fn seen_now(&self, records: Vec<(u64, u32)>, focus: Vec<Focus>) -> read::Seen {
        read::Seen {
            records,
            focus,
            forms: Vec::new(),
            mark: self.mark(),
            lag: None,
            lists: Vec::new(),
            unheld: false,
            basis: None,
            _interest: None,
        }
    }

    /// The most memory of the lists held, and of those of one user.
    fn list_limits(&self) -> (usize, usize) {
        let limits = &read_lock(&self.in_force).limits;
        (limits.list_bytes, limits.user_list_bytes)
    }

    /// What `users` may see may have changed, or with none what everyone may: their groups, the filters, their active
    /// organization. Their pages are told nothing more but to be read again, as a filter counts as it is now. Said after the
    /// change is committed and what is kept of rights elsewhere is dropped.
    pub fn rights_moved(&self, users: Option<&[Arc<str>]>) {
        self.lists.rights_moved(users, now());
        if self.noting() {
            self.wake();
        }
    }

    /// Whether filters were made of records of `entity` (its full name).
    fn has_grounds(&self, entity: &str) -> bool {
        // one that has no number is of no list
        let number = || read_lock(&self.entities).numbers.get(entity).copied();
        self.has_any_grounds() && number().is_some_and(|number| self.lists.grounds_of(number).is_some())
    }

    fn has_any_grounds(&self) -> bool {
        self.lists.has_grounds()
    }

    /// What filters were made of may be another now: these finds, or all of the entity with the number `entity`.
    fn doubt(&self, grounds: &[Arc<List>]) {
        if !grounds.is_empty() {
            self.lists.doubt(grounds, 0);
            self.wake();
        }
    }

    fn doubt_all(&self, entity: u32) {
        if self.lists.grounds_of(entity).is_some() {
            self.lists.doubt_all(entity, 0);
            self.wake();
        }
    }

    fn begin_prints(&self) {
        lock(&self.ring).begin_prints(now());
    }

    /// The fields of `entity` that lists go by, for a write of many rows that reads no more than it needs.
    pub(crate) fn list_fields(&self, entity: u32) -> Arc<[Arc<str>]> {
        self.lists.values(entity).unwrap_or_default()
    }

    /// Register what a render read as the watches of `part`, in the place of what it had. False when the tab left that
    /// part meanwhile, or watching is off. What was committed since the render began is news at once.
    pub fn register(&self, part: Part, seen: read::Seen) -> bool {
        self.register_as(part, seen, None, None)
    }

    /// So for the tab of `part` here, or with `home` at the member with that id, which has its socket; `renderer` is the member that
    /// rendered it and has its lists, when that is another ([`away`]).
    fn register_as(&self, part: Part, seen: read::Seen, home: Option<Arc<str>>, renderer: Option<Renderer>) -> bool {
        let in_force = Arc::clone(&read_lock(&self.in_force));
        if !in_force.settings.enabled {
            return false;
        }
        let behind = self.lists_behind(&seen);
        let is_unsaid = self.is_unsaid(&seen);
        let basis = seen.basis.unwrap_or_else(|| Basis {
            user: Arc::clone(&part.key.user),
            // as of when it was read, if the rights are the same since
            rights: self.lists.rights_at(&part.key.user, seen.mark.at),
            grounds: Vec::new(),
            until: None,
        });
        let mut entities: Vec<u32> = seen.records.iter().map(|(_, entity)| *entity).collect();
        entities.sort_unstable();
        entities.dedup();
        let set = self.with_tabs(|tabs| {
            let now = now();
            // what waited to be said of the page as it was, by what may hold no more: this one was read since
            let before = tabs.find(&part.key).and_then(|place| {
                let set = tabs.sets.get(tabs.set_of(place, &part.scope)?)?;
                let holds = self.lists.validity(&set.basis, now, self.lists.asked()) == Validity::Holds;
                let (scope, is_unheld) = (Arc::clone(&set.scope), set.unheld);
                // This may be a look by the clock, which leaves what is another in a record to the news of it: those are not to go.
                let is_lost = is_unheld && tabs.keep_news(place, &scope, holds);
                (!holds).then_some((place, scope, is_lost))
            });
            let set = tabs.register(
                NewSet {
                    key: part.key,
                    credential: part.credential,
                    scope: part.scope,
                    load: part.load,
                    records: seen.records,
                    focus: seen.focus,
                    forms: seen.forms,
                    made: seen.mark.at,
                    lists: seen.lists,
                    unheld: seen.unheld,
                    basis,
                    home,
                    renderer,
                },
                now,
                &in_force.limits,
                &self.index,
            );
            if let Some((set, (place, scope, is_lost))) = set.zip(before) {
                if let Some(tab) = tabs.tabs.get_mut(place) {
                    tab.news.remove(&scope);
                }
                if is_lost {
                    // whether its user may hear of that is not known: only that the page is to be read again
                    tabs.end_later(&[(set, Why::Grounds)], now);
                }
            }
            set
        });
        let Some(set) = set else {
            return false;
        };
        // in the index first, then the changes: a commit puts its changes there first and looks in the index after
        let missed = {
            let ring = lock(&self.ring);
            let changes = ring.since(seen.mark, seen.lag).map(|entries| {
                entries
                    .map(|entry| (entry.record, Arc::clone(&entry.change)))
                    .collect::<Vec<(Record, Arc<Change>)>>()
            });
            changes.ok()
        };
        let told = self.with_tabs(|tabs| match missed {
            Some(changes) => changes.iter().fold(false, |told, (record, change)| match record {
                Record::Key(key) => tell(tabs, set, Some(*key), change) || told,
                Record::AnyOf(entity) => {
                    (entities.binary_search(entity).is_ok() && tell(tabs, set, None, change))
                        || tell_list(tabs, set, |list| list.wide.contains(entity), change)
                        || told
                }
                Record::List(key) => tell_list(tabs, set, |list| list.key == *key, change) || told,
            }),
            None => tell(tabs, set, None, &Arc::default()),
        });
        let told = behind.iter().fold(told, |told, (key, change)| {
            self.with_tabs(|tabs| tell_list(tabs, set, |list| list.key == *key, change)) || told
        });
        // it may have been read by what holds no more already
        let gone = lock(&self.tabs)
            .sets
            .get(set)
            .is_some_and(|held| self.is_gone(&held.basis).is_some());
        if gone {
            self.lists.note_moved();
        } else if is_unsaid {
            self.with_tabs(|tabs| tabs.end_later(&[(set, Why::Unsaid)], now()));
        }
        if told || gone || is_unsaid {
            self.wake();
        }
        true
    }

    /// Whether what a page was read by is known to hold no more, and why.
    fn is_gone(&self, basis: &Basis) -> Option<Why> {
        if self.lists.has_other_rights(basis) {
            Some(Why::Rights)
        } else if self.lists.has_other_grounds(basis) || basis.is_over(now()) {
            Some(Why::Grounds)
        } else {
            None
        }
    }

    /// The lists of `seen` that were read as they were a while ago, from a replica, and that a row written since or a little
    /// before may be of. Judged by the prints of the rows, so where only the database can say whether the user may
    /// see one nothing is told.
    fn lists_behind(&self, seen: &read::Seen) -> Vec<(u64, Arc<Change>)> {
        let mut behind = seen.lists.iter().filter(|hold| hold.behind).peekable();
        if behind.peek().is_none() {
            return Vec::new();
        }
        let prints = lock(&self.ring).prints_since(seen.mark, REPLICA_LAG);
        let judging = Judging::new(BEHIND_STEPS);
        let mut out = Vec::new();
        for hold in behind {
            let facets = self.lists.facets(hold.list.key);
            let of_it = |print: &&written::Print| {
                let of_entity = facets.iter().filter(|(entity, _)| *entity == print.entity);
                of_entity.into_iter().any(|(_, facet)| print.tells(facet, &judging))
            };
            let found = prints
                .iter()
                .flatten()
                .flat_map(|prints| prints.iter())
                .take_while(|_| judging.takes(1))
                .find(of_it);
            match found {
                Some(print) => out.push((hold.list.key, Arc::clone(print.change()))),
                // which rows were written is not known: as for an entity some records of which changed
                None if (prints.is_none() || judging.steps() == 0) && !hold.list.wide.is_empty() => {
                    out.push((hold.list.key, Arc::default()));
                }
                None => {}
            }
        }
        out
    }

    /// Say what a commit did to the lists of pages: which of them are to be told, and which rows the database is asked for.
    /// `is_elsewhere` is whether another member of the cluster made it.
    fn publish_lists(&self, news: ListNews, is_elsewhere: bool) {
        if !news.prints.is_empty() {
            lock(&self.ring).push_prints(now(), news.prints);
        }
        for (why, count) in Silent::ALL.into_iter().zip(news.silent) {
            self.lists.count_silent(why, count);
        }
        self.tell_lists(&news.told, is_elsewhere);
        self.keep_asks(news.asks);
    }

    /// Tell the tabs that show the lists with these keys, each of its change, and the watches that stand of what was committed
    /// here: every member of a cluster has those, and each tells of its own.
    fn tell_lists(&self, told_of: &[(u64, Arc<Change>)], is_elsewhere: bool) {
        if told_of.is_empty() {
            return;
        }
        {
            // for a page that is still being made
            let now = now();
            let mut ring = lock(&self.ring);
            for (key, change) in told_of {
                ring.push(now, Record::List(*key), change);
            }
        }
        let mut hits: Vec<(u32, u64, &Arc<Change>)> = Vec::new();
        let mut sets = Vec::new();
        for (key, change) in told_of {
            sets.clear();
            self.lists.sets(*key, &mut sets);
            hits.extend(sets.iter().map(|set| (*set, *key, change)));
        }
        let told = !hits.is_empty()
            && self.with_tabs(|tabs| {
                hits.iter().fold(false, |told, (set, key, change)| {
                    tell_list(tabs, *set, |list| list.key == *key, change) || told
                })
            });
        if (!is_elsewhere && self.tell_standing_lists(told_of)) || told {
            self.wake();
        }
    }

    /// Who is to be told when a row of the list `key` is found, with none a page that is still being made: the tabs whose page was
    /// told nothing yet, and that was not read by what is known to hold no more. None when nobody is. Where that is in doubt the
    /// row is asked for all the same, and the news of it wait ([`Self::sayable`]).
    fn askers(&self, key: u64, is_elsewhere: bool) -> Option<Vec<u32>> {
        let mut sets = Vec::new();
        let (being_made, stands) = self.lists.sets(key, &mut sets);
        let mut out = Vec::new();
        let tabs = lock(&self.tabs);
        for held in sets.iter().filter_map(|set| tabs.sets.get(*set)) {
            let is_of_it = !held.told && held.lists.iter().any(|hold| hold.list.key == key);
            if is_of_it && !out.contains(&held.tab) && self.is_gone(&held.basis).is_none() {
                out.push(held.tab);
            }
        }
        (being_made || (stands && !is_elsewhere) || !out.is_empty()).then_some(out)
    }

    /// Say that these records changed, each with its change, after the commit; `entity` is the number of the one written.
    fn publish(&self, changes: &[(Record, Arc<Change>)], entity: u32) {
        self.put_out(changes, entity, ForOthers::Unknown);
        self.tell(changes);
    }

    /// So to those that are here.
    fn tell(&self, changes: &[(Record, Arc<Change>)]) {
        self.apply(changes);
        self.tell_standing(changes);
    }

    /// Tell the tabs of this server of `changes`, committed here or on another member of its cluster.
    fn apply(&self, changes: &[(Record, Arc<Change>)]) {
        if changes.is_empty() {
            return;
        }
        {
            let now = now();
            let mut ring = lock(&self.ring);
            for (record, change) in changes {
                ring.push(now, *record, change);
            }
        }
        let mut hits: Vec<(u32, u64, &Arc<Change>)> = Vec::new();
        let mut wide = false;
        let mut sets = Vec::new();
        for (record, change) in changes {
            match record {
                Record::Key(key) => {
                    sets.clear();
                    self.index.sets(*key, &mut sets);
                    hits.extend(sets.iter().map(|set| (*set, *key, change)));
                }
                Record::AnyOf(entity) => {
                    lock(&self.wide).insert(*entity, Arc::clone(change));
                    wide = true;
                }
                // told by `tell_lists`
                Record::List(_) => {}
            }
        }
        let told = !hits.is_empty()
            && self.with_tabs(|tabs| {
                hits.iter().fold(false, |told, (set, key, change)| {
                    tell(tabs, *set, Some(*key), change) || told
                })
            });
        if told || wide {
            self.wake();
        }
    }

    /// What the tabs with a socket are to be told, once. Of a part that was read by rights or filters that hold no more that
    /// it is to be read again, and nothing else; where that is in doubt, what there is to say waits for the database.
    #[must_use]
    pub fn take_news(&self) -> Vec<TabNews> {
        self.take_news_at(now())
    }

    /// What they are to be told in a while: for a test, which does not wait until a page is told to be read again.
    #[doc(hidden)]
    #[must_use]
    pub fn take_news_after(&self, millis: u64) -> Vec<TabNews> {
        self.take_news_at(now() + millis)
    }

    fn take_news_at(&self, now: u64) -> Vec<TabNews> {
        let wide = std::mem::take(&mut *lock(&self.wide));
        let mut sets = Vec::new();
        let mut hits: Vec<(u32, Arc<Change>)> = Vec::new();
        let mut lists: Vec<(u32, u32, Arc<Change>)> = Vec::new();
        for (entity, change) in wide {
            sets.clear();
            self.index.sets_of_entity(entity, &mut sets);
            hits.extend(sets.iter().map(|set| (*set, Arc::clone(&change))));
            // those with no filter: of any other it is not known whether its user may see a row of them
            sets.clear();
            for key in self.lists.unfiltered(entity).0 {
                self.lists.sets(key, &mut sets);
            }
            lists.extend(sets.iter().map(|set| (*set, entity, Arc::clone(&change))));
        }
        let is_moved = self.lists.take_moved();
        let mut waited = WaitedBy::new();
        let standing_ends = self.turn_standing(now, is_moved, &mut waited);
        let (news, ends_soon) = self.with_tabs(|tabs| {
            for (set, change) in &hits {
                tell(tabs, *set, None, change);
            }
            for (set, entity, change) in &lists {
                tell_list(tabs, *set, |list| list.wide.contains(entity), change);
            }
            self.end_gone(tabs, now, is_moved);
            let ready: Vec<u32> = tabs
                .tabs
                .iter()
                .filter(|(_, tab)| tab.is_heard_by_any() && !(tab.news.is_empty() && tab.waits.is_empty()))
                .map(|(place, _)| place)
                .collect();
            let news = ready
                .into_iter()
                .filter_map(|place| {
                    let scopes = self.sayable(tabs, place, now, &mut waited);
                    if scopes.is_empty() {
                        return None;
                    }
                    let tab = tabs.tabs.get_mut(place)?;
                    if let Some(home) = &tab.home {
                        tabs.away.say(home, &tab.key, scopes);
                        return None;
                    }
                    tab.may_check(scopes.iter().map(|scope| &scope.scope));
                    tab.sent += 1;
                    Some(TabNews {
                        user: Arc::clone(&tab.key.user),
                        tab: Arc::clone(&tab.key.tab),
                        socket: tab.socket?,
                        number: tab.sent,
                        scopes,
                    })
                })
                .collect();
            self.wait_for(waited);
            (news, tabs.next_end().is_some_and(|next| next < now + ENDS_SOON))
        });
        if ends_soon || standing_ends || self.lists.has_doubts(now) || self.lists.has_moved() {
            // some wait for the database, for their time, or to be told that a date came
            self.wake();
        }
        news
    }

    /// End the parts of pages that were read by what holds no more, each at its time.
    fn end_gone(&self, tabs: &mut Tabs, now: u64, is_moved: bool) {
        if is_moved {
            let gone = tabs.sets.iter().filter(|(_, held)| held.ends.is_none());
            let gone: Vec<(u32, Why)> = gone
                .filter_map(|(set, held)| Some((set, self.is_gone(&held.basis)?)))
                .collect();
            tabs.end_later(&gone, now);
        }
        self.lists.count_ended(tabs.end(now, &self.index));
    }

    /// The next questions are for the news that wait, for those of each user in the order they were closed.
    fn wait_for(&self, waited: WaitedBy) {
        let in_order = |mut keys: Vec<(u64, u64)>| {
            keys.sort_by_key(|(asked, _)| *asked);
            keys.into_iter().map(|(_, key)| key).collect()
        };
        let waited: Waited = waited.into_iter().map(|(user, keys)| (user, in_order(keys))).collect();
        self.lists.wait_for(waited);
    }

    /// Of the news that wait and of those that came after them (`waits` and `fresh`) those that may be said, as what their page was
    /// read by, `basis`, was so at their commits. What is left there waits on; nothing is when it is known to be so no more.
    /// `asked` is the number of questions asked after all of them came.
    fn may_say<N>(
        &self,
        basis: &Basis,
        (now, asked): (u64, u64),
        (waits, fresh): (&mut Option<Batch<N>>, &mut Option<N>),
        waited: &mut WaitedBy,
    ) -> Vec<N> {
        let mut said = Vec::new();
        let close = |news| Batch {
            news,
            asked,
            since: now,
            is_late: false,
        };
        while let Some(mut next) = waits.take().or_else(|| fresh.take().map(close)) {
            match self.lists.validity(basis, now, next.asked) {
                Validity::Holds => said.push(next.news),
                Validity::Waits(keys) => {
                    let of_user = waited.entry(Arc::clone(&basis.user)).or_default();
                    of_user.extend(keys.into_iter().map(|key| (next.asked, key)));
                    if !next.is_late && next.since + LATE < now {
                        next.is_late = true;
                        self.lists.count_late(1);
                    }
                    *waits = Some(next);
                    break;
                }
                Validity::Gone => {
                    *fresh = None;
                    return Vec::new();
                }
            }
        }
        said
    }

    /// Take what the tab at `place` is to be told: of the parts of its page that were read by what held when that was written.
    fn sayable(&self, tabs: &mut Tabs, place: u32, now: u64, waited: &mut WaitedBy) -> Vec<ScopeNews> {
        let Some(tab) = tabs.tabs.get_mut(place) else {
            return Vec::new();
        };
        let (mut news, mut waits) = (std::mem::take(&mut tab.news), std::mem::take(&mut tab.waits));
        // all that is in the news was committed before this
        let asked = self.lists.asked();
        let mut scopes: Vec<Arc<str>> = news.keys().chain(waits.keys()).cloned().collect();
        scopes.sort_unstable();
        scopes.dedup();
        let mut out = Vec::new();
        for scope in scopes {
            let mut fresh = news.remove(&scope);
            let Some(held) = tabs.set_of(place, &scope).and_then(|set| tabs.sets.get(set)) else {
                // with its watches what its user may hear of it is gone too
                let lapsed = fresh.filter(|news| news.lapsed);
                out.extend(lapsed.map(|news| ScopeNews::lapse(&scope, news.load)));
                continue;
            };
            let mut batch = waits.remove(&scope);
            let said = self.may_say(&held.basis, (now, asked), (&mut batch, &mut fresh), waited);
            out.extend(said.into_iter().reduce(|mut said, more| {
                said.join(more);
                said
            }));
            if let Some(batch) = batch {
                waits.insert(Arc::clone(&scope), batch);
            }
            if let Some(fresh) = fresh {
                news.insert(scope, fresh);
            }
        }
        if let Some(tab) = tabs.tabs.get_mut(place) {
            (tab.news, tab.waits) = (news, waits);
        }
        out
    }

    /// Keep news that could not be sent for the next time they are taken.
    pub fn put_back(&self, news: TabNews) {
        self.with_tabs(|tabs| {
            let key = TabKey {
                user: news.user,
                tab: news.tab,
            };
            let Some(tab) = tabs.find(&key).and_then(|place| tabs.tabs.get_mut(place)) else {
                return;
            };
            for scope in news.scopes {
                match tab.news.get_mut(&scope.scope) {
                    Some(held) => held.join(scope),
                    None => {
                        tab.news.insert(Arc::clone(&scope.scope), scope);
                    }
                }
            }
        });
    }

    /// Whether the tab `key` was told to read `scope` again and has not since: the check it then makes is the server's
    /// doing, and is not counted as the user's own requests are. True once for each time it was told, and for no more than
    /// [`CHECKS_PER_MINUTE`] of a user's: a tab is told to read each part it says it shows and nothing is held for, and
    /// what it says is its own word. So is the look by the clock at a part with a list that is not held ([`Self::unheld`]), when
    /// most of its period is over, and one more after that: what is another is looked at twice.
    #[must_use]
    pub fn may_check(&self, key: &TabKey, scope: &str) -> bool {
        self.may_check_at(key, scope, now())
    }

    fn may_check_at(&self, key: &TabKey, scope: &str, now: u64) -> bool {
        let period = self.settings().unheld_look_seconds * 1_000;
        // a client looks between three quarters of the period and all of it
        let least = (period > 0).then_some(period / 4 * 3);
        let why = {
            let mut tabs = lock(&self.tabs);
            tabs.find(key)
                .and_then(|place| tabs.may_check(place, scope, now, least))
        };
        match why {
            None => return false,
            Some(Check::Clock) => self.lists.count_clock_look(),
            Some(Check::Told | Check::Again) => {}
        }
        let mut checks = lock(&self.checks);
        let (began, count) = checks.entry(Arc::clone(&key.user)).or_insert((now, 0));
        if *began + 60_000 <= now {
            (*began, *count) = (now, 0);
        }
        *count = count.saturating_add(1);
        *count <= CHECKS_PER_MINUTE
    }

    /// Take what the tab `key` says it shows, over its socket `socket`: its watches for anything else go. Answers the
    /// parts it is to read again: those no watches are held for, and all of them when it opened a new socket and did not
    /// hear the last news sent over the one before.
    pub fn show(&self, key: TabKey, credential: Credential, socket: u64, live: Live) -> Vec<Arc<str>> {
        let in_force = Arc::clone(&read_lock(&self.in_force));
        if !in_force.settings.enabled {
            return Vec::new();
        }
        self.with_tabs(|tabs| {
            let now = now();
            let place = tabs.tab(key, credential, None, now, &in_force.limits, &self.index);
            tabs.show(place, socket, live, now, &self.index)
        })
    }

    /// The parts of the tab `key` with a list that is not held: its user could be told nothing of what comes into that, as
    /// nobody can say whether they may see it, or a limit left it out. So a tab in use looks at them by itself, and when it does
    /// goes by nothing but the time it looked last and the setting `unheld-look-seconds`: no write, no condition and no count of
    /// rows is in it, as that would say what the user is not told. Empty when that is 0.
    #[must_use]
    pub fn unheld(&self, key: &TabKey) -> Vec<Arc<str>> {
        if self.settings().unheld_look_seconds == 0 {
            return Vec::new();
        }
        let tabs = lock(&self.tabs);
        let sets = tabs
            .find(key)
            .and_then(|place| tabs.tabs.get(place))
            .map(|tab| &tab.sets);
        let sets = sets.into_iter().flatten().filter_map(|set| tabs.sets.get(*set));
        sets.filter(|set| set.unheld)
            .map(|set| Arc::clone(&set.scope))
            .collect()
    }

    /// The parts of `scopes` the tab `key` has no watches for.
    #[must_use]
    pub fn missing(&self, key: &TabKey, scopes: &[Arc<str>]) -> Vec<Arc<str>> {
        let tabs = lock(&self.tabs);
        let held: Vec<&Arc<str>> = tabs
            .find(key)
            .and_then(|place| tabs.tabs.get(place))
            .map(|tab| {
                tab.sets
                    .iter()
                    .filter_map(|set| tabs.sets.get(*set))
                    .map(|set| &set.scope)
                    .collect()
            })
            .unwrap_or_default();
        scopes.iter().filter(|scope| !held.contains(scope)).cloned().collect()
    }

    /// The socket is closed. One closed because its session or key ended takes the tab with it; any other leaves the tab
    /// for a minute, so a page that loads again or lost its connection keeps its watches.
    pub fn socket_closed(&self, socket: u64, signed_out: bool) {
        self.with_tabs(|tabs| {
            if signed_out {
                tabs.remove_tabs(&self.index, |tab| tab.socket == Some(socket));
                return;
            }
            let now = now();
            let places: Vec<u32> = tabs
                .tabs
                .iter()
                .filter(|(_, tab)| tab.socket == Some(socket))
                .map(|(place, _)| place)
                .collect();
            for place in places {
                tabs.moved(place);
                if let Some(tab) = tabs.tabs.get_mut(place) {
                    tab.socket = None;
                    tab.seen = now;
                }
            }
        });
    }

    pub fn clear_tab(&self, key: &TabKey) {
        self.with_tabs(|tabs| {
            if let Some(place) = tabs.find(key) {
                tabs.remove_tab(place, &self.index);
            }
        });
    }

    pub fn clear_scope(&self, key: &TabKey, scope: &str) {
        self.with_tabs(|tabs| {
            let sets: Vec<u32> = tabs
                .find(key)
                .and_then(|place| tabs.tabs.get(place))
                .map(|tab| tab.sets.clone())
                .unwrap_or_default();
            for set in sets {
                if tabs.sets.get(set).is_some_and(|held| &*held.scope == scope) {
                    tabs.remove_set(set, &self.index);
                }
            }
        });
    }

    /// Drop the tabs of a session that ended. Answers how many there were.
    pub fn clear_session(&self, session: &str) -> usize {
        self.clear_where(|credential, _| matches!(credential, Credential::Session(id) if &**id == session))
    }

    /// Drop the tabs of a login key, by its hash, that is no longer good.
    pub fn clear_login_key(&self, hash: &str) -> usize {
        self.clear_where(|credential, _| matches!(credential, Credential::LoginKey(held) if &**held == hash))
    }

    /// Drop the tabs of a terminal client's link that is let go.
    pub fn clear_link(&self, link: &str) -> usize {
        self.clear_where(|credential, _| matches!(credential, Credential::Link(id) if &**id == link))
    }

    pub fn clear_user(&self, user: &str) -> usize {
        self.clear_where(|_, key| &*key.user == user)
    }

    pub fn clear_all(&self) -> usize {
        self.clear_where(|_, _| true)
    }

    fn clear_where(&self, gone: impl Fn(&Credential, &TabKey) -> bool) -> usize {
        // no tab here: nothing to do, and none of the ends of sessions waits for the lock
        if !self.noting() {
            return 0;
        }
        self.with_tabs(|tabs| tabs.remove_tabs(&self.index, |tab| gone(&tab.credential, &tab.key)))
    }

    /// The session goes on under another id, for the same user.
    pub fn move_session(&self, from: &str, to: &str) {
        self.with_tabs(|tabs| {
            let to: Arc<str> = Arc::from(to);
            let places: Vec<u32> = tabs
                .tabs
                .iter()
                .filter(|(_, tab)| matches!(&tab.credential, Credential::Session(id) if &**id == from))
                .map(|(place, _)| place)
                .collect();
            for place in places {
                if let Some(tab) = tabs.tabs.get_mut(place) {
                    tab.credential = Credential::Session(Arc::clone(&to));
                }
            }
        });
    }

    /// Drop what is past its time. For a timer of the host, every few seconds.
    pub fn sweep(&self) {
        self.sweep_at(now());
    }

    fn sweep_at(&self, now: u64) {
        self.with_tabs(|tabs| tabs.sweep(now, &self.index));
        lock(&self.ring).trim(now, RING_AGE);
        // no list is held for longer than a render takes and its watch lasts
        let expire = read_lock(&self.in_force).limits.expire;
        self.lists.forget_rights(now.saturating_sub(expire + RING_AGE));
        if self.lists.end_prints(now.saturating_sub(expire + RING_AGE)) {
            lock(&self.ring).end_prints();
        }
        lock(&self.checks).retain(|_, (began, _)| *began + 60_000 > now);
        self.index.shrink();
    }

    /// How many lists of pages were read without the authorization of their user since the start, by the full names of their
    /// entities, the most first: a row that comes into one is told to nobody.
    #[must_use]
    pub fn lists_without_authz(&self) -> Vec<(Arc<str>, u64)> {
        self.lists.not_own()
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        let limit = read_lock(&self.in_force).limits.records;
        let (records, index) = (self.index.records(), self.index.bytes());
        let ring = lock(&self.ring).bytes();
        let mut of_lists = self.lists.counters();
        let tabs = lock(&self.tabs);
        of_lists.add_left_out(LeftOut::TabLists, tabs.counters.lists_left_out);
        Stats {
            tabs: tabs.tabs.len(),
            sets: tabs.sets.len(),
            watches: tabs.watches(),
            records,
            limit,
            lists: self.lists.len(),
            bytes: index + ring + tabs.bytes() + self.lists.bytes(),
            counters: tabs.counters,
            of_lists,
        }
    }
}

/// Leave the change of the record `key` (none: of some record of an entity it holds) for the tab of `set`. False when the
/// set does not hold the record: its place was given to another set meanwhile.
fn tell(tabs: &mut Tabs, set: u32, key: Option<u64>, change: &Arc<Change>) -> bool {
    let Some(held) = tabs.sets.get_mut(set) else {
        return false;
    };
    if key.is_some_and(|key| held.keys.binary_search(&key).is_err()) {
        return false;
    }
    if held.forms.iter().any(|form| key.is_none_or(|key| key == form.record)) {
        let key = tabs.tabs.get(held.tab).map(|tab| &tab.key);
        let own = |key: &TabKey| {
            change.origin.tab.as_ref() == Some(&key.tab) && change.origin.user.as_ref() == Some(&key.user)
        };
        let is_own = key.is_some_and(own);
        held.old = !is_own;
        held.passed |= is_own;
    }
    held.told |= !change.is_seen_by(tabs.tabs.get(held.tab).map(|tab| &tab.key));
    let Some(held) = tabs.sets.get(set) else {
        return false;
    };
    let focus = key.and_then(|key| tabs.focus_of(held.tab, key)).cloned();
    let Some(tab) = tabs.tabs.get_mut(held.tab) else {
        return false;
    };
    let news = tab
        .news
        .entry(Arc::clone(&held.scope))
        .or_insert_with(|| ScopeNews::of(&held.scope, held.load));
    news.load = held.load;
    news.add(&tab.key.user, &tab.key.tab, change, focus.as_ref());
    if let Some(focus) = focus {
        tabs.changed_by(focus.key, change.origin.user.as_ref());
    }
    true
}

/// Leave a change for the tab of `set`, which shows a list that `is_it`: of no record its screen is about, so the tab only
/// looks whether it shows something else now. False when the set holds no such list, or when the tab is to read the page again
/// already.
fn tell_list(tabs: &mut Tabs, set: u32, is_it: impl Fn(&List) -> bool, change: &Arc<Change>) -> bool {
    let Some(held) = tabs.sets.get_mut(set) else {
        return false;
    };
    if held.told || !held.lists.iter().any(|hold| is_it(&hold.list)) {
        return false;
    }
    let Some(tab) = tabs.tabs.get_mut(held.tab) else {
        return false;
    };
    held.told = !change.is_seen_by(Some(&tab.key));
    let news = tab
        .news
        .entry(Arc::clone(&held.scope))
        .or_insert_with(|| ScopeNews::of(&held.scope, held.load));
    news.load = held.load;
    news.add(&tab.key.user, &tab.key.tab, change, None);
    true
}

/// See [`Watches::take_interest`].
#[must_use = "writes are noted only while the guard lives"]
pub struct Interest(Arc<Watches>);

impl std::fmt::Debug for Interest {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Interest")
    }
}

impl Drop for Interest {
    fn drop(&mut self) {
        self.0.interest.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
