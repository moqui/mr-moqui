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

//! The records a render reads. While a collector runs on the thread, each find notes the records it gave; what the
//! framework reads for itself (entity filters, authorization, a render within the render) is left out with [`pause`].

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_db::sql::Condition;

use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::facet::{listed_name, ListFind};
use super::forms::Form;
use super::grounds::{self, Again, Asked, Rest};
use super::index::ByKey;
use super::key::HashKey;
use super::lists::{Basis, Hold, Holder, LeftOut, Lists};
use super::news::Focus;
use super::ring::Mark;
use super::times::{typed, Times, Unsure};
use super::{HeldLists, Interest, Watches, REPLICA_LAG};

struct Reading {
    watches: Arc<Watches>,
    /// Whose page is made: what is read as another user, that one was not given.
    user: Option<String>,
    mark: Mark,
    /// Each record's entity, and whether the user was given it: by a find with their own authorization, or by the screen's script.
    records: ByKey<(u32, bool)>,
    focus: Vec<Focus>,
    forms: Vec<Form>,
    replica: bool,
    /// The most records noted, and the most of one find.
    most: usize,
    find_rows: usize,
    /// The lists of a page of a tab, and the most of them; none for what no tab will show.
    lists: Vec<Hold>,
    most_lists: usize,
    /// It is a page of a tab where the conf holds no lists at all.
    holds_none: bool,
    /// See [`Seen::unheld`].
    unheld: bool,
    /// While what is read fills the context of the user ([`Setup`]): the entities of its lists.
    setup: Option<Vec<Arc<str>>>,
    /// What it is read by.
    basis: Basis,
    /// Writes are noted from before the first read on.
    interest: Interest,
}

thread_local! {
    static READING: RefCell<Option<Reading>> = const { RefCell::new(None) };
    static ON: Cell<bool> = const { Cell::new(false) };
    /// See [`primary_only`].
    static PRIMARY: Cell<bool> = const { Cell::new(false) };
    /// See [`begin_request`].
    static RIGHTS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// What a render read, to register as its watches ([`super::Watches::register`]).
#[derive(Debug)]
pub struct Seen {
    pub(super) records: Vec<(u64, u32)>,
    pub(super) focus: Vec<Focus>,
    pub(super) forms: Vec<Arc<Form>>,
    pub(super) mark: Mark,
    /// How long before the mark what was changed may still not be in it, in milliseconds: in a read of a replica, or of another member.
    pub(super) lag: Option<u64>,
    /// The lists, each by its condition. They go with this when no tab takes it.
    pub(super) lists: Vec<Hold>,
    /// It has a list that is not held, for whatever reason, or one with rows that are told to nobody ([`Hold::is_untold`]): nobody
    /// will say what comes into it, so its page looks by the clock ([`super::Watches::unheld`]).
    pub(super) unheld: bool,
    /// What it was read by; none for what no render here read.
    pub(super) basis: Option<Basis>,
    /// Writes are noted until it is registered, with no other page open too.
    pub(super) _interest: Option<Interest>,
}

impl Seen {
    /// The records read, each once.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Each record's key and its entity's number.
    #[must_use]
    pub fn records(&self) -> &[(u64, u32)] {
        &self.records
    }

    #[must_use]
    pub fn focus(&self) -> &[Focus] {
        &self.focus
    }

    #[must_use]
    pub fn forms(&self) -> &[Arc<Form>] {
        &self.forms
    }

    /// Take the lists that it shows, for a watch that stands with no tab ([`super::Watches::stand_lists`]).
    #[must_use]
    pub fn take_lists(&mut self) -> HeldLists {
        HeldLists::of(self)
    }

    /// Take the lists that it shows and what they were read by, for the member that has the tab's socket is told of its records
    /// alone ([`super::Watches::register_for`]).
    #[must_use]
    pub fn split_lists(&mut self) -> Self {
        Self {
            records: Vec::new(),
            focus: Vec::new(),
            forms: Vec::new(),
            mark: self.mark,
            lag: self.lag,
            lists: std::mem::take(&mut self.lists),
            unheld: self.unheld,
            basis: self.basis.take(),
            _interest: self._interest.take(),
        }
    }

    #[must_use]
    pub fn is_unheld(&self) -> bool {
        self.unheld
    }

    /// With `unheld`, a list of it is not held.
    #[must_use]
    pub fn or_unheld(mut self, unheld: bool) -> Self {
        self.unheld |= unheld;
        self
    }

    #[must_use]
    pub fn with_forms(mut self, forms: Vec<Arc<Form>>) -> Self {
        self.forms = forms;
        self
    }
}

/// A collector on this thread, until it is finished or dropped.
#[must_use = "what is read is noted only while the reader lives"]
pub struct Reader {
    /// The collector it took the place of.
    before: Option<Reading>,
    was_on: bool,
    /// The collector is this thread's.
    _thread: std::marker::PhantomData<*const ()>,
}

/// A request begins on this thread, and nothing of its user is known yet: what its page is read by counts from here on, until
/// this is dropped. For a user whose rights are taken away while they are looked up.
#[must_use = "the request ends with this"]
pub struct Request {
    before: Option<u64>,
    _thread: std::marker::PhantomData<*const ()>,
}

pub fn begin_request(facade: &EntityFacade) -> Request {
    let rights = facade.watches().lists.rights();
    Request {
        before: RIGHTS.with(|held| held.replace(Some(rights))),
        _thread: std::marker::PhantomData,
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        RIGHTS.with(|held| held.set(self.before));
    }
}

/// [`start`] for a part of a tab's page, whose lists are watched by their conditions too ([`list`]).
pub fn start_page(facade: &EntityFacade) -> Option<Reader> {
    let reader = start(facade)?;
    let most = facade.watches().settings().max_tab_lists;
    set_most_lists(most);
    set_holds_none(most == 0);
    Some(reader)
}

/// Note what the finds of `facade` on this thread read from now on. None when the conf turns watching off.
pub fn start(facade: &EntityFacade) -> Option<Reader> {
    let watches = facade.watches();
    let settings = watches.settings();
    if !settings.enabled {
        return None;
    }
    let interest = watches.take_interest();
    let rights = RIGHTS.with(Cell::get).unwrap_or_else(|| watches.lists.rights());
    let user = (crate::hooks::get().user_id)();
    let reading = Reading {
        watches: Arc::clone(watches),
        basis: Basis {
            user: Arc::from(user.as_deref().unwrap_or_default()),
            rights,
            grounds: Vec::new(),
            until: None,
        },
        user,
        mark: watches.mark(),
        records: ByKey::default(),
        focus: Vec::new(),
        forms: Vec::new(),
        replica: false,
        most: settings.max_tab_records,
        find_rows: settings.max_find_rows,
        lists: Vec::new(),
        most_lists: 0,
        holds_none: false,
        unheld: false,
        setup: None,
        interest,
    };
    let before = READING.with(|slot| slot.borrow_mut().replace(reading));
    let was_on = ON.with(|on| on.replace(true));
    Some(Reader {
        before,
        was_on,
        _thread: std::marker::PhantomData,
    })
}

impl Reader {
    /// End the collector and answer what it noted.
    #[must_use]
    pub fn finish(self) -> Seen {
        let reading = READING.with(|slot| slot.borrow_mut().take());
        match reading {
            Some(mut reading) => Seen {
                lists: {
                    reading.lists.shrink_to_fit();
                    reading.lists
                },
                unheld: reading.unheld,
                focus: {
                    for focus in &mut reading.focus {
                        focus.read |= reading.records.get(&focus.key).is_some_and(|(_, own)| *own);
                    }
                    reading.focus
                },
                records: reading
                    .records
                    .into_iter()
                    .map(|(key, (entity, _))| (key, entity))
                    .collect(),
                // one whose fields nobody named is edited by its own user alone
                forms: reading
                    .forms
                    .into_iter()
                    .filter(|form| !form.fields.is_empty())
                    .map(Arc::new)
                    .collect(),
                mark: reading.mark,
                lag: reading.replica.then_some(REPLICA_LAG),
                basis: Some(reading.basis),
                _interest: Some(reading.interest),
            },
            // cleared with the thread's other state: nothing is known, so nothing is watched
            None => Seen {
                records: Vec::new(),
                focus: Vec::new(),
                forms: Vec::new(),
                mark: Mark { number: 0, at: 0 },
                lag: None,
                lists: Vec::new(),
                unheld: false,
                basis: None,
                _interest: None,
            },
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let before = self.before.take();
        READING.with(|slot| *slot.borrow_mut() = before);
        ON.with(|on| on.set(self.was_on));
    }
}

/// Reads on this thread are not noted while it lives.
#[must_use = "reads are left out only while the guard lives"]
pub struct Paused {
    was_on: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

pub fn pause() -> Paused {
    Paused {
        was_on: ON.with(|on| on.replace(false)),
        _thread: std::marker::PhantomData,
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        ON.with(|on| on.set(self.was_on));
    }
}

/// Whether what is read on this thread is noted.
#[inline]
#[must_use]
pub fn on() -> bool {
    ON.with(Cell::get)
}

/// The rows of one find to note; 0 when none are.
pub(crate) fn find_rows() -> usize {
    if !on() {
        return 0;
    }
    READING.with(|slot| slot.borrow().as_ref().map_or(0, |reading| reading.find_rows))
}

/// Whether a find made now is held to the authorization of the user whose page is made: it is not disabled, and the find is
/// not made as another user or as none (`runAsLogin`, `runAsSystem`, `internalLoginUser`).
pub(crate) fn own() -> bool {
    let hooks = crate::hooks::get();
    if (hooks.authz_disabled)() {
        return false;
    }
    let user = (hooks.user_id)();
    READING.with(|slot| slot.borrow().as_ref().is_some_and(|reading| reading.user == user))
}

/// Whether a list of `name` found now is watched: for a page of a tab, by a find held to its user's own authorization. Any other of
/// a page is counted by its entity: its user is not told of a row that comes into it.
pub(crate) fn wants_lists(facade: &EntityFacade, name: &str) -> bool {
    if !on() {
        return false;
    }
    let of_user = |reading: &Reading| {
        reading
            .user
            .is_some()
            .then_some((reading.most_lists, reading.holds_none))
    };
    let (most, holds_none) = READING
        .with(|slot| slot.borrow().as_ref().and_then(of_user))
        .unwrap_or_default();
    if most == 0 {
        if holds_none && listed_name(facade, name).is_some() {
            note_unheld();
        }
        return false;
    }
    if in_setup() {
        // followed as a ground, and whether the page rests on it is known when the setup is over
        if let Some(full_name) = listed_name(facade, name) {
            with_reading(|reading| {
                reading.setup.get_or_insert_default().push(full_name);
                true
            });
        }
        return false;
    }
    let is_own = own();
    if !is_own {
        if let Some(full_name) = listed_name(facade, name) {
            facade.watches().lists.count_not_own(full_name);
            note_unheld();
        }
    }
    is_own
}

/// The page made on this thread has a list that is not held. Said only of one with an entity that is watched: of any other
/// nothing is told, nor looked for.
fn note_unheld() {
    with_reading(|reading| {
        reading.unheld = true;
        true
    });
}

/// A list of `name` that a page is about to read in a way that no write is judged by: it is counted.
pub(crate) fn not_followed(facade: &EntityFacade, name: &str) {
    if wants_lists(facade, name) {
        if let Some(full_name) = listed_name(facade, name) {
            facade.watches().lists.leave_out(&full_name, LeftOut::NotFollowed);
            note_unheld();
        }
    }
}

/// The context of the user is being filled on this thread for a page of a tab: with the organizations, the facilities and the
/// projects that the maps of their entity filters name. The page rests on what that reads, as on what such a map reads
/// ([`super::grounds`]): where one of its finds answers otherwise the filters may be others, and the page is read again. So
/// those rows are no records of the page but where the user's own authorization gave them, as a row says nothing to the page
/// that the answers do not. Of a facility of another organization the setup reads the owner alone, and its new name is no
/// change.
#[must_use = "what is read is the setup's only while this lives"]
pub struct Setup {
    making: Option<grounds::Making>,
    /// The records noted before it.
    before: ByKey<(u32, bool)>,
}

/// Follow what is read on this thread from now on as what fills the user's context. None where no page is made, and within
/// another setup or a map, which follow it with what they read themselves. Nor where reads are left out ([`pause`]): what the page
/// read before stays its own.
pub fn begin_setup() -> Option<Setup> {
    if grounds::making() || !on() {
        return None;
    }
    let making = grounds::begin()?;
    let mut before = ByKey::default();
    with_reading(|reading| {
        reading.setup = Some(Vec::new());
        before = std::mem::take(&mut reading.records);
        true
    });
    Some(Setup {
        making: Some(making),
        before,
    })
}

fn in_setup() -> bool {
    READING.with(|slot| slot.borrow().as_ref().is_some_and(|reading| reading.setup.is_some()))
}

impl Setup {
    /// The context is filled.
    pub fn end(mut self) {
        let rests = self.making.take().is_some_and(grounds::Making::end_setup);
        self.put_back(rests);
    }

    /// Where the page does not rest on all that was read, that is records of it as any others, and it looks by the clock for
    /// the rows that come.
    fn put_back(&mut self, rests: bool) {
        let before = std::mem::take(&mut self.before);
        READING.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(reading) = slot.as_mut() else {
                return;
            };
            let names = reading.setup.take().unwrap_or_default();
            let read = std::mem::replace(&mut reading.records, before);
            for (key, (entity, given)) in read {
                if (given || !rests) && (reading.records.len() < reading.most || reading.records.contains_key(&key)) {
                    reading.records.entry(key).or_insert((entity, false)).1 |= given;
                }
            }
            if !rests {
                reading.unheld |= !names.is_empty();
                for name in names {
                    reading.watches.lists.count_not_own(name);
                }
            }
        });
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(making) = self.making.take() {
            // it failed
            drop(making);
            self.put_back(false);
        }
    }
}

/// The lists of the page made on this thread are not held while it lives; its records are.
#[must_use = "lists are left out only while the guard lives"]
pub(crate) struct ListsPaused {
    most: usize,
    holds_none: bool,
}

pub(crate) fn pause_lists() -> ListsPaused {
    ListsPaused {
        most: set_most_lists(0),
        holds_none: set_holds_none(false),
    }
}

impl Drop for ListsPaused {
    fn drop(&mut self) {
        set_most_lists(self.most);
        set_holds_none(self.holds_none);
    }
}

fn set_holds_none(holds_none: bool) -> bool {
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.as_mut()
            .is_some_and(|reading| std::mem::replace(&mut reading.holds_none, holds_none))
    })
}

fn set_most_lists(most: usize) -> usize {
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.as_mut()
            .map_or(0, |reading| std::mem::replace(&mut reading.most_lists, most))
    })
}

/// A list that a page is about to read.
pub(crate) struct Listed<'a> {
    pub(crate) name: &'a str,
    pub(crate) own: Option<Condition>,
    /// The entity filter of the user.
    pub(crate) filter: Option<Condition>,
    pub(crate) order: Vec<&'a str>,
    /// For a distinct find or one of groups, the fields its rows show; with none of them all.
    pub(crate) distinct: Option<Vec<String>>,
    /// The members of its view that it reads; none where that is not known.
    pub(crate) members: Option<BTreeSet<String>>,
    /// It may be read as it was a while ago: from a replica.
    pub(crate) behind: bool,
}

/// A list held for a page that does not show it yet: gone when it is dropped.
#[must_use = "the list is let go with this"]
pub(crate) struct HeldList(Hold);

/// Whose page is made on this thread, when its lists are watched, and how many more it may have.
fn page() -> Option<(Arc<Watches>, Arc<str>, usize)> {
    READING.with(|slot| {
        let slot = slot.borrow();
        let reading = slot.as_ref().filter(|reading| reading.most_lists > 0)?;
        reading.user.as_ref()?;
        Some((
            Arc::clone(&reading.watches),
            Arc::clone(&reading.basis.user),
            reading.most_lists.saturating_sub(reading.lists.len()),
        ))
    })
}

/// Whether a page is made on this thread whose lists are watched.
pub(super) fn is_page() -> bool {
    page().is_some()
}

/// The find of `listed` made ready, for a list or for what a filter is made of (`again`).
fn find_of<'a>(facade: &EntityFacade, listed: Listed<'a>, again: Option<Again>) -> ListFind<'a> {
    let now = jiff::Timestamp::now();
    let own = typed(facade, listed.name, listed.own);
    let filter = typed(facade, listed.name, listed.filter);
    let marked = |condition: &Option<Condition>, times: &Times, unsure| {
        let condition = condition.as_ref();
        condition.map(|condition| times.marked(condition, unsure))
    };
    let mut readings = None;
    let (own, filter) = if again.is_none() {
        // the page looks for itself, and only what its user may see is to be sure
        let own = marked(&own, &Times::of(Vec::new(), now, now), Unsure::Since);
        (own, marked(&filter, &grounds::made_filter().times(now), Unsure::Narrow))
    } else {
        let times = grounds::made_so_far().times(now);
        let read = |unsure| (marked(&own, &times, unsure), marked(&filter, &times, unsure));
        let (given, as_now) = (read(Unsure::Given), read(Unsure::Now));
        if given == as_now {
            given
        } else {
            readings = Some(Box::new([given, as_now]));
            read(Unsure::Wide)
        }
    };
    ListFind {
        name: listed.name,
        own,
        filter,
        order: listed.order,
        distinct: listed.distinct.filter(|_| again.is_none()),
        members: listed.members.filter(|_| again.is_none()),
        now,
        ground: again,
        readings,
    }
}

/// Hold the find of `listed`, for a list or for what a filter is made of (`again`).
fn hold(
    facade: &EntityFacade,
    (watches, user): (&Arc<Watches>, Arc<str>),
    listed: Listed<'_>,
    again: Option<Again>,
) -> Result<(Hold, HashKey), Option<LeftOut>> {
    let key = watches.hash_key().ok_or(None)?;
    let behind = listed.behind;
    let find = find_of(facade, listed, again);
    let (bytes, user_bytes) = watches.list_limits();
    let settings = watches.settings();
    let holder = Holder {
        user,
        behind,
        most: settings.max_entity_lists,
        user_most: (settings.max_entity_lists * settings.max_user_percent / 100).max(1),
        bytes,
        user_bytes,
    };
    Ok((watches.lists.hold(facade, key, &find, &holder)?, key))
}

/// Hold a list for the page made on this thread. Before its query: of a row that is committed later its tab is told, and one
/// committed before is among those it reads.
pub(crate) fn list(facade: &EntityFacade, listed: Listed<'_>) -> Option<HeldList> {
    // the collector is not held while the condition is made ready, which may evaluate an expression
    let (watches, user, room) = page()?;
    let name = listed.name;
    // not a find that makes no list at all, which no limit leaves out
    let leave_out = |why| {
        if let Some(full_name) = listed_name(facade, name) {
            watches.lists.leave_out(&full_name, why);
            note_unheld();
        }
    };
    if room == 0 {
        let list = watches
            .hash_key()
            .map(|key| Lists::key_of(key, &find_of(facade, listed, None)));
        if !list.is_some_and(shows) {
            leave_out(LeftOut::TabLists);
        }
        return None;
    }
    if let Some(why) = grounds::filter_lost() {
        leave_out(why);
        return None;
    }
    if listed.behind && watches.lists.keep_prints(super::now()) {
        watches.begin_prints();
    }
    match hold(facade, (&watches, user), listed, None) {
        Ok((hold, _)) => Some(HeldList(hold)),
        Err(why) => {
            if let Some(why) = why {
                leave_out(why);
            }
            None
        }
    }
}

/// Hold a find that the map of a filter makes on this thread, so before its query too. None when it is not followed, which is
/// noted.
pub(crate) fn ground(facade: &EntityFacade, listed: Listed<'_>, again: Again) -> Option<Asked> {
    let selected = again.selected.clone();
    let held = page()
        .filter(|_| !listed.behind)
        .ok_or(None)
        .and_then(|(watches, user, _)| hold(facade, (&watches, user), listed, Some(again)));
    match held {
        Ok((hold, key)) => Some(Asked::new(hold, key, selected)),
        Err(why) => {
            // the lists with the filter are counted under the name of the limit
            let why = why.unwrap_or(LeftOut::NotFollowed);
            grounds::lose_for(why, &format!("a find that is not held ({})", why.name()));
            None
        }
    }
}

/// The page made on this thread rests on `rest` too. False when that is more than is followed.
pub(super) fn rest_on(rest: &Rest) -> bool {
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        slot.as_mut()
            .is_none_or(|reading| reading.basis.add(&rest.grounds, rest.until))
    })
}

/// Whether the page made on this thread shows the list with the key `list` already.
fn shows(list: u64) -> bool {
    READING.with(|slot| {
        let slot = slot.borrow();
        slot.as_ref()
            .is_some_and(|reading| reading.lists.iter().any(|held| held.is_of(list)))
    })
}

/// The page made on this thread shows the list.
pub(crate) fn show_list(list: Option<HeldList>) {
    let Some(HeldList(hold)) = list else {
        return;
    };
    with_reading(|reading| {
        reading.unheld |= hold.is_untold();
        if !reading.lists.iter().any(|held| held.same_as(&hold)) {
            reading.lists.push(hold);
        }
        true
    });
}

/// Note the records of `keys`, all of the entity with the number `entity`; `own`, when the user's own authorization gave them.
pub(crate) fn records(entity: u32, own: bool, keys: impl Iterator<Item = u64>) {
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(reading) = slot.as_mut() else {
            return;
        };
        for key in keys {
            if reading.records.len() >= reading.most {
                return;
            }
            reading.records.entry(key).or_insert((entity, false)).1 |= own;
        }
    });
}

/// Finds on this thread read no replica while it lives: for a read that is to show a change it was just told of.
#[must_use = "replicas are left out only while the guard lives"]
pub struct Primary {
    before: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

pub fn primary_only() -> Primary {
    Primary {
        before: PRIMARY.with(|on| on.replace(true)),
        _thread: std::marker::PhantomData,
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        PRIMARY.with(|on| on.set(self.before));
    }
}

/// Whether [`primary_only`] holds on this thread.
pub(crate) fn reads_primary() -> bool {
    PRIMARY.with(Cell::get)
}

/// The rows of a find came from a replica, which may be behind.
pub(crate) fn from_replica() {
    if on() {
        READING.with(|slot| {
            if let Some(reading) = slot.borrow_mut().as_mut() {
                reading.replica = true;
            }
        });
    }
}

/// How a screen is about a record.
#[derive(Debug, Clone, Copy)]
pub struct About {
    /// Those who have it open may be shown.
    pub viewers: bool,
    /// The screen's script says that the user sees the record; else a find of the page is what shows it ([`Focus::read`]).
    pub read: bool,
}

/// Note the record of `entity_name` with the key values in `values`, whether or not a find read it; with `about`, as one
/// the screen is about. Without, and where that says so ([`About::read`]), the screen's script says that the user sees it. False
/// when nothing is noted on this thread, or the entity's records are not watched.
pub fn record(facade: &EntityFacade, entity_name: &str, values: &FieldMap, about: Option<About>) -> bool {
    if !on() {
        return false;
    }
    let Ok(Some(plan)) = super::super::cache::watch_plan(facade, entity_name) else {
        return false;
    };
    let Some(key) = plan.maker.key(values) else {
        return false;
    };
    let id = plan.maker.id_text(values);
    READING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(reading) = slot.as_mut() else {
            return false;
        };
        // the records a screen is about are watched however many it read
        let given = about.is_none_or(|about| about.read);
        reading.records.entry(key).or_insert((plan.entity, false)).1 |= given;
        let Some(About { viewers, read }) = about else {
            return true;
        };
        let viewers = viewers && plan.full;
        match reading.focus.iter_mut().find(|focus| focus.key == key) {
            // one part of the screen that hides the viewers hides them for the whole
            Some(focus) => {
                focus.viewers = focus.viewers && viewers;
                focus.read |= read;
            }
            None => reading.focus.push(Focus {
                entity: reading.watches.name(plan.entity),
                id: Arc::from(id.as_str()),
                key,
                viewers,
                read,
            }),
        }
        true
    })
}

/// Whether the user of this render was given the record of `key`: by a find with their own authorization, or by the word of the
/// screen's script ([`record`]).
#[must_use]
pub fn was_given(key: u64) -> bool {
    READING.with(|slot| {
        let slot = slot.borrow();
        let records = slot.as_ref().map(|reading| &reading.records);
        records.is_some_and(|records| records.get(&key).is_some_and(|(_, given)| *given))
    })
}

/// The most forms of one part of a page that are edited together.
const MAX_FORMS: usize = 40;
/// The fields of one form.
const MAX_FIELDS: usize = 200;

/// Note that the screen draws the form `form`, its fields still to be named ([`form_fields`]). False when nothing is
/// noted on this thread.
pub fn form(form: Form) -> bool {
    with_reading(|reading| {
        let room = reading.forms.len() < MAX_FORMS && !reading.forms.iter().any(|held| held.key == form.key);
        if room {
            reading.forms.push(form);
        }
        room
    })
}

/// The fields of the form `key` the user may edit, as `fields` answers them for the form's entity.
pub fn form_fields(key: u64, fields: impl FnOnce(&str) -> Vec<(Arc<str>, Arc<str>)>) {
    // not looked up while the collector is held: a look-up may read
    let entity = READING.with(|slot| {
        let reading = slot.borrow();
        let forms = &reading.as_ref()?.forms;
        forms
            .iter()
            .find(|form| form.key == key)
            .map(|form| Arc::clone(&form.entity))
    });
    let Some(mut fields) = entity.map(|entity| fields(&entity)) else {
        return;
    };
    fields.truncate(MAX_FIELDS);
    with_reading(|reading| {
        if let Some(form) = reading.forms.iter_mut().find(|form| form.key == key) {
            form.fields = fields;
        }
        true
    });
}

fn with_reading(body: impl FnOnce(&mut Reading) -> bool) -> bool {
    on() && READING.with(|slot| slot.borrow_mut().as_mut().is_some_and(body))
}
