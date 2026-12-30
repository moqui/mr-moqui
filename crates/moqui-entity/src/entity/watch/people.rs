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

//! Who has a record open. Two tabs of different users that are in view and are about one record see each other. A tab is
//! told that this changed for it, never who is there: it asks, and is answered as its own user. It is told also when
//! something changed and changed back between two turns, as it may have asked in between.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use moqui_lib::sync::lock;

use super::index::ByKey;
use super::news::Focus;
use super::tabs::{Tab, Tabs};
use super::{now, TabKey, Watcher, Watches};

/// The users at one record that are told apart; past it a tab knows that there are many.
const PEOPLE: usize = 64;

/// A user with a record open.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Person {
    pub user: Arc<str>,
    /// Typed something.
    pub editing: bool,
    /// Has a page that had the record to show ([`Focus::read`]).
    pub read: bool,
}

/// The users with a record open, in the order of their ids.
type Here = Vec<Person>;

/// The users of one member of the cluster with the record of `key` open; empty when the last one left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Present {
    pub key: u64,
    pub people: Here,
}

/// A tab for which it changed who else is there, with the records others have open too: none when all have left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleNews {
    pub key: TabKey,
    pub socket: u64,
    /// Each record's entity and id.
    pub records: Vec<(Arc<str>, Arc<str>)>,
}

/// What is to be sent of the people since it was last asked.
#[derive(Debug, Default)]
pub struct People {
    pub tabs: Vec<PeopleNews>,
    /// For the other members of the cluster.
    pub share: Vec<Present>,
}

#[derive(Default)]
pub(super) struct Presence {
    /// The records whose people may have changed.
    pub(super) moved: HashSet<u64>,
    /// The users whose presence or typing at a record changed since the last turn, and whether it did more than once. It may
    /// then be as it was last told, but a tab that asked in between was answered with what is no longer so, and is told in
    /// any case.
    turned: HashMap<(u64, Arc<str>), bool>,
    /// The users at records on each other member of the cluster.
    elsewhere: HashMap<Arc<str>, HashMap<u64, Here>>,
    /// What the other members were last told of each record, as a hash. None: there is none to tell.
    announced: Option<HashMap<u64, u64>>,
    /// Who changed a record that a tab is about last, and when.
    changers: ByKey<(Arc<str>, u64)>,
    /// The agents at work on a record through this member, which have no tab.
    agents: HashMap<u64, Vec<Agent>>,
}

struct Agent {
    /// What it is known by among the users: another once it goes on to another part of the record, so that this is told.
    name: Arc<str>,
    /// Until when it is there, and until when it counts as one who edits: 0 once that is over.
    until: u64,
    edits_until: u64,
}

impl Presence {
    /// About what it takes, the users' ids not counted: they are shared.
    pub(super) fn bytes(&self) -> usize {
        let one = std::mem::size_of::<Person>();
        let elsewhere = self.elsewhere.values().flat_map(HashMap::values);
        elsewhere.map(|here| 48 + here.capacity() * one).sum::<usize>()
            + self.announced.as_ref().map_or(0, |announced| announced.capacity() * 17)
            + self.changers.capacity() * 33
            + self
                .agents
                .values()
                .map(|agents| 48 + agents.capacity() * std::mem::size_of::<Agent>())
                .sum::<usize>()
            + self.moved.capacity() * 9
            + self.turned.capacity() * (std::mem::size_of::<((u64, Arc<str>), bool)>() + 1)
    }

    /// What others see of `user` at the record of `key` changed.
    fn turn(&mut self, key: u64, user: &Arc<str>) {
        self.moved.insert(key);
        let turned = self.turned.entry((key, Arc::clone(user)));
        turned.and_modify(|again| *again = true).or_insert(false);
    }
}

impl Presence {
    /// Those whose time is over are gone, and those who edited nothing lately edit no more.
    fn agents_left(&mut self) {
        if self.agents.is_empty() {
            return;
        }
        let now = now();
        let moved = &mut self.moved;
        self.agents.retain(|key, agents| {
            let count = agents.len();
            agents.retain(|agent| agent.until > now);
            let mut news = agents.len() < count;
            for agent in agents.iter_mut().filter(|agent| (1..=now).contains(&agent.edits_until)) {
                agent.edits_until = 0;
                news = true;
            }
            if news {
                moved.insert(*key);
            }
            !agents.is_empty()
        });
    }
}

/// Who changed a record last, by its key, and when.
pub(super) type Changer = (u64, (Arc<str>, u64));

impl Presence {
    /// Those of the records of `focus`, for a set that takes the place of one of theirs ([`Self::keep_changers`]).
    pub(super) fn changers_of(&self, focus: &[Focus]) -> Vec<Changer> {
        let held = focus.iter().map(|focus| focus.key);
        held.filter_map(|key| Some((key, self.changers.get(&key)?.clone())))
            .collect()
    }

    /// The records are still open: who changed them stays known, though for a moment no tab was about them.
    pub(super) fn keep_changers(&mut self, held: Vec<Changer>) {
        for (key, changer) in held {
            self.changers.entry(key).or_insert(changer);
        }
    }
}

fn hash_of(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    // 0 stands for nobody
    hasher.finish().max(1)
}

impl Tab {
    /// Whether the user has the tab before them, as far as is known.
    fn in_view(&self) -> bool {
        self.socket.is_some() && self.live.as_ref().is_some_and(|live| live.visible)
    }

    fn editing(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.editing)
    }
}

impl Tabs {
    /// What others see of the tab at `place` changed: whether it is in view or typed in.
    pub(super) fn moved(&mut self, place: u32) {
        let keys = self.shown_keys(place);
        if let Some(tab) = self.tabs.get(place) {
            for key in keys {
                self.presence.turn(key, &tab.key.user);
            }
        }
    }

    /// The records whose people the tab at `place` shows, each once, however many parts of its screen are about it.
    fn shown_keys(&self, place: u32) -> HashSet<u64> {
        let sets = self.tabs.get(place).into_iter().flat_map(|tab| &tab.sets);
        let sets = sets.filter_map(|set| self.sets.get(*set));
        let shown = sets.flat_map(|set| set.focus.iter()).filter(|focus| focus.viewers);
        shown.map(|focus| focus.key).collect()
    }

    /// A tab about the record of `key` was told of a change by `user`.
    pub(super) fn changed_by(&mut self, key: u64, user: Option<&Arc<str>>) {
        match user {
            Some(user) => {
                self.presence.changers.insert(key, (Arc::clone(user), now()));
            }
            None => {
                self.presence.changers.remove(&key);
            }
        }
    }

    /// No tab here is about the record of `key` any more.
    pub(super) fn unfocused(&mut self, key: u64) {
        self.presence.changers.remove(&key);
    }

    /// The users here with the record of `key` in view.
    fn here(&self, key: u64) -> Here {
        let mut here = Here::new();
        for set in self.focus.get(&key).into_iter().flatten() {
            let Some(set) = self.sets.get(*set) else {
                continue;
            };
            let Some(focus) = set.focus.iter().find(|focus| focus.key == key && focus.viewers) else {
                continue;
            };
            if let Some(tab) = self.tabs.get(set.tab).filter(|tab| tab.in_view()) {
                join(&mut here, &tab.key.user, tab.editing(), focus.read);
            }
        }
        for agent in self.presence.agents.get(&key).into_iter().flatten() {
            join(&mut here, &agent.name, agent.edits_until > 0, true);
        }
        here.sort_unstable();
        here
    }

    /// The users with the record of `key` in view, on every member of the cluster.
    fn everywhere(&self, key: u64) -> Here {
        let mut all = self.here(key);
        for there in self.presence.elsewhere.values().filter_map(|member| member.get(&key)) {
            for one in there {
                join(&mut all, &one.user, one.editing, one.read);
            }
        }
        all.sort_unstable();
        all.truncate(PEOPLE);
        all
    }

    fn take_people(&mut self) -> People {
        let moved = std::mem::take(&mut self.presence.moved);
        let mut again: HashMap<u64, Vec<Arc<str>>> = HashMap::new();
        for ((key, user), more) in std::mem::take(&mut self.presence.turned) {
            if more {
                again.entry(key).or_default().push(user);
            }
        }
        let mut out = People::default();
        if self.presence.announced.is_some() {
            let here: Vec<Present> = moved
                .iter()
                .map(|key| Present {
                    key: *key,
                    people: self.here(*key),
                })
                .collect();
            if let Some(announced) = &mut self.presence.announced {
                out.share = here
                    .into_iter()
                    .filter(|present| announce(announced, present))
                    .collect();
            }
        }
        let mut places: Vec<u32> = moved
            .iter()
            .filter_map(|key| self.focus.get(key))
            .flatten()
            .filter_map(|set| Some(self.sets.get(*set)?.tab))
            .collect();
        places.sort_unstable();
        places.dedup();
        let mut known: HashMap<u64, Here> = HashMap::new();
        for place in places {
            let Some(tab) = self.tabs.get(place).filter(|tab| tab.in_view()) else {
                continue;
            };
            let mut records = Vec::new();
            let mut state = Vec::new();
            let mut went_back = false;
            for focus in tab
                .sets
                .iter()
                .filter_map(|set| self.sets.get(*set))
                .flat_map(|set| set.focus.iter())
            {
                if !focus.viewers {
                    continue;
                }
                let all = known.entry(focus.key).or_insert_with(|| self.everywhere(focus.key));
                let others: Vec<&Person> = all.iter().filter(|one| one.user != tab.key.user).collect();
                let record = (Arc::clone(&focus.entity), Arc::clone(&focus.id));
                if !others.is_empty() && !records.contains(&record) {
                    state.push(hash_of((focus.key, others)));
                    records.push(record);
                    let mut turned = again.get(&focus.key).into_iter().flatten();
                    // past the most that are told apart, a user is among the many
                    let last = all.last().filter(|_| all.len() >= PEOPLE);
                    went_back |= turned.any(|user| *user != tab.key.user && last.is_none_or(|last| *user <= last.user));
                }
            }
            state.sort_unstable();
            let state = if state.is_empty() { 0 } else { hash_of(state) };
            let Some(socket) = tab.socket.filter(|_| state != tab.people || went_back) else {
                continue;
            };
            out.tabs.push(PeopleNews {
                key: tab.key.clone(),
                socket,
                records,
            });
            if let Some(tab) = self.tabs.get_mut(place) {
                tab.people = state;
            }
        }
        out
    }
}

/// Note what is told of a record. False when that is what was told of it last.
fn announce(announced: &mut HashMap<u64, u64>, present: &Present) -> bool {
    if present.people.is_empty() {
        return announced.remove(&present.key).is_some();
    }
    let state = hash_of(&present.people);
    announced.insert(present.key, state) != Some(state)
}

fn join(here: &mut Here, user: &Arc<str>, editing: bool, read: bool) {
    match here.iter_mut().find(|held| held.user == *user) {
        Some(held) => {
            held.editing |= editing;
            held.read |= read;
        }
        None => here.push(Person {
            user: Arc::clone(user),
            editing,
            read,
        }),
    }
}

impl Watches {
    /// What is to be told of the people since this was last asked, once.
    #[must_use]
    pub fn take_people(&self) -> People {
        let mut tabs = lock(&self.tabs);
        tabs.presence.agents_left();
        if tabs.presence.moved.is_empty() {
            return People::default();
        }
        tabs.take_people()
    }

    /// The tab could not be told: it is with the next turn.
    pub fn people_not_told(&self, news: &PeopleNews) {
        self.with_tabs(|tabs| {
            let Some(place) = tabs.find(&news.key) else {
                return;
            };
            if let Some(tab) = tabs.tabs.get_mut(place) {
                // what no state is, so the next turn tells it whatever there is
                tab.people = u64::MAX;
            }
            // nothing about its user changed: the others are not told
            let keys = tabs.shown_keys(place);
            tabs.presence.moved.extend(keys);
        });
    }

    /// Tell the other members of the cluster of the people here from now on, all of them first; or, `to_tell` false, no
    /// more.
    pub fn announce_people(&self, to_tell: bool) {
        self.with_tabs(|tabs| {
            tabs.presence.announced = to_tell.then(HashMap::new);
            if to_tell {
                let keys: Vec<u64> = tabs.focus.keys().chain(tabs.presence.agents.keys()).copied().collect();
                tabs.presence.moved.extend(keys);
            }
        });
    }

    /// The agent known as `agent` works on the part `part` of the record of `key` for `millis` milliseconds more, and is one who
    /// edits for `edits_millis` of them: it is among the people there, as `<agent>:<part>`.
    pub fn agent_at(&self, key: u64, (agent, part): (&str, &str), millis: u64, edits_millis: u64) {
        let now = now();
        let until = |millis: u64| if millis == 0 { 0 } else { now.saturating_add(millis) };
        self.with_tabs(|tabs| {
            let agents = tabs.presence.agents.entry(key).or_default();
            agents.retain(|known| known.name.rsplit_once(':').is_none_or(|(known, _)| known != agent));
            agents.push(Agent {
                name: Arc::from(format!("{agent}:{part}")),
                until: until(millis),
                edits_until: until(edits_millis),
            });
            tabs.presence.moved.insert(key);
        });
    }

    /// Take what the member `member` of the cluster says of its people.
    pub fn people_elsewhere(&self, member: &str, present: Vec<Present>) {
        self.with_tabs(|tabs| {
            let held = tabs.presence.elsewhere.entry(Arc::from(member)).or_default();
            let mut turned: Vec<(u64, Arc<str>)> = Vec::new();
            let mut keys = Vec::new();
            for one in present {
                keys.push(one.key);
                let before = held.remove(&one.key).unwrap_or_default();
                // both are in order, as `Here` is
                let not_in = |list: &Here, one: &Person| list.binary_search(one).is_err();
                let users = before.iter().filter(|held| not_in(&one.people, held));
                let users = users.chain(one.people.iter().filter(|now| not_in(&before, now)));
                let users: HashSet<&Arc<str>> = users.map(|person| &person.user).collect();
                turned.extend(users.into_iter().map(|user| (one.key, Arc::clone(user))));
                if !one.people.is_empty() {
                    held.insert(one.key, one.people);
                }
            }
            tabs.presence.moved.extend(keys);
            for (key, user) in turned {
                tabs.presence.turn(key, &user);
            }
        });
    }

    /// The member `member` has no tabs any more, or is gone.
    pub fn nobody_at(&self, member: &str) {
        self.wanted_by_no_more(member);
        self.renderer_gone(member, None);
        self.with_tabs(|tabs| {
            if let Some(held) = tabs.presence.elsewhere.remove(member) {
                tabs.presence.moved.extend(held.into_keys());
            }
        });
    }

    /// The tabs with a screen about the record of `key` ([`super::plan::record_key`]), and the users at it on other
    /// members of the cluster, each with no tab.
    #[must_use]
    pub fn watchers_of(&self, key: u64) -> Vec<Watcher> {
        let tabs = lock(&self.tabs);
        let sets = tabs.focus.get(&key).into_iter().flatten();
        let mut out: Vec<Watcher> = sets
            .filter_map(|set| {
                let set = tabs.sets.get(*set)?;
                let tab = tabs.tabs.get(set.tab)?;
                let focus = set.focus.iter().find(|focus| focus.key == key)?;
                Some(Watcher {
                    key: tab.key.clone(),
                    scope: Arc::clone(&set.scope),
                    visible: tab.in_view(),
                    editing: tab.editing(),
                    shown: focus.viewers,
                    read: focus.read,
                })
            })
            .collect();
        let no_tab = |user: &Arc<str>, editing: bool, read: bool| Watcher {
            key: TabKey {
                user: Arc::clone(user),
                tab: Arc::default(),
            },
            scope: Arc::default(),
            visible: true,
            editing,
            shown: true,
            read,
        };
        let agents = tabs.presence.agents.get(&key).into_iter().flatten();
        out.extend(agents.map(|agent| no_tab(&agent.name, agent.edits_until > 0, true)));
        for there in tabs.presence.elsewhere.values().filter_map(|member| member.get(&key)) {
            out.extend(there.iter().map(|one| no_tab(&one.user, one.editing, one.read)));
        }
        out
    }

    /// Who made the last change of the record of `key` that a tab about it was told of, and how many milliseconds ago.
    /// None when no user did.
    #[must_use]
    pub fn last_change(&self, key: u64) -> Option<(Arc<str>, u64)> {
        let tabs = lock(&self.tabs);
        let (user, at) = tabs.presence.changers.get(&key)?;
        Some((Arc::clone(user), now().saturating_sub(*at)))
    }
}
