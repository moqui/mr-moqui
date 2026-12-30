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

//! The keeper of the agents' watches, a thread of every server. Each holds all the watches in force in its registry of
//! Entity Watch, so a change is found where it was made, once in a cluster; the row says the rest.
//!
//! - **A change** waits until nothing else came for a while ([`Settings::quiet`], [`Settings::longest_quiet`]), so many edits
//!   are one telling. Then the target is looked at as the watch's user, and is recorded for the agent when it is another
//!   than the row's mark says. A target the user may not see any more ends its watch.
//! - **An agent's own change**, made by a run of the watch's conversation, moves the mark and is not told. One of another
//!   agent of the same user, and of the user by hand, is.
//! - **A page edited together** is told as people type. The version saved of it says what it was made from, and is no change.
//! - **What no server told of** (its server went down, or something wrote around the entity facade) is found by comparing
//!   the marks: when a server first holds the watch, and every [`CHECK`] by one of them. A screen is another by itself when
//!   a day passes, so its mark is only brought up to what it shows then.
//! - **One record of a screen** is told of by its own changes. Those of the other records the screen reads move the mark,
//!   so that what differs at a change of the one is by that change.
//!
//! What it waits with is not kept: a server that stops leaves it to that comparison, which cannot say who it was.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::watch::{NewsOf, StandingNews};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::target::{self, look, Look, Seen, Target};
use super::{
    add_change, as_watcher, end, endpoint, on_row, outside, wake, EndReason, Settings, Told, WatchRow, Who, PEOPLE,
    WATCH,
};
use crate::run::{engine, load_run, now_millis, quietly, stamp};

/// How long the keeper waits for a change before it looks at what is due.
const TICK: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 250 });
/// How often the rows in force are read again.
const RELOAD: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 30_000 });
/// How often a target is compared with its mark though nothing was heard of it.
const CHECK: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 300 });
/// The longest pause after a look that failed.
const RETRY: Duration = Duration::from_secs(300);
/// How long changes wait that could not be taken in.
const LEFT: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 2 });
/// The most looks between two waits for changes, as one may render a screen.
const LOOKS: usize = 20;
/// The most watches a server holds, the oldest of those in force.
const MOST: i64 = if cfg!(test) { 60 } else { 20_000 };
/// How many times the quiet seconds a list is left alone, by the looks that found nothing.
const IDLE: [u32; 3] = [1, 3, 12];
const DAY: i64 = 86_400_000;
/// How long an ended watch is kept.
const ENDED: i64 = DAY;
/// The days it is kept at most when an agent outside is still to be woken for what came of it.
pub(super) const ENDED_UNTOLD_DAYS: i64 = 30;
/// The runs whose conversation is remembered.
const RUNS: usize = 2_000;

/// What others leave for the keeper of a server: conversations whose run ended, and what they watch may start one.
#[derive(Default)]
pub(crate) struct Nudges(Mutex<HashSet<String>>);

/// The run of `conversation_id` ended: changes that came at its end start another, where a watch asked for it.
pub(crate) fn run_ended(factory: &ExecutionContextFactory, conversation_id: &str) {
    let Some(facade) = factory.entity().filter(|facade| facade.watches().any_standing()) else {
        return;
    };
    lock(&engine(factory).watch_nudges().0).insert(conversation_id.to_string());
    facade.watches().stop_waiting();
}

/// Start the keeper of this server.
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    if let Err(error) = factory.spawn_background("moqui-agent-watch", move || keep(&weak)) {
        tracing::error!("the keeper of the agents' watches did not start: {error}");
    }
}

fn keep(weak: &Weak<ExecutionContextFactory>) {
    let mut keeper = Keeper::default();
    while let Some(factory) = weak.upgrade().filter(|factory| !factory.is_shutting_down()) {
        let Some(facade) = factory.entity() else { return };
        let news = if facade.watches().any_standing() {
            facade.watches().wait_standing(TICK)
        } else {
            drop(factory);
            if ExecutionContextFactory::sleep_while_running(weak, TICK * 4).is_none() {
                return;
            }
            Vec::new()
        };
        let Some(factory) = weak.upgrade().filter(|factory| !factory.is_shutting_down()) else {
            return;
        };
        let turn = std::panic::AssertUnwindSafe(|| {
            let context = factory.new_context();
            let _entered = context.enter();
            keeper.turn(&factory, &facade, news);
        });
        if std::panic::catch_unwind(turn).is_err() {
            tracing::error!("the keeper of the agents' watches failed unexpectedly and goes on");
        }
    }
}

/// What the keeper knows of a watch it holds.
struct Held {
    conversation_id: String,
    /// The connection of an agent outside, whose own changes are not told.
    caller: Option<String>,
    target: Target,
    /// The one record it is told of, where it is a screen's.
    only: Option<u64>,
    /// When its records were last found, epoch milliseconds.
    looked: i64,
    /// How many looks one after the other found nothing where only its lists were told of.
    idle: usize,
}

impl Held {
    fn of(facade: &EntityFacade, row: &WatchRow, looked: i64) -> Result<Self, Error> {
        Ok(Self {
            conversation_id: row.conversation_id.clone(),
            caller: row.caller.clone().filter(|_| !row.own),
            target: row.target.clone(),
            only: quietly(|| target::only(facade, &row.target))?,
            looked,
            idle: 0,
        })
    }
}

/// The changes of a watch that wait to be looked into.
struct Pending {
    first: Instant,
    last: Instant,
    /// Epoch milliseconds of the last.
    last_at: i64,
    who: Vec<Who>,
    times: usize,
    fields: Vec<String>,
    /// When someone else first changed one of its records, epoch milliseconds of the commit.
    others: Option<i64>,
    /// The conversation's own agent did, or it was a record that is not told of.
    own: bool,
    /// One of its records was changed, and not a list alone, whose rows may be none that the screen shows.
    of_record: bool,
    /// Looks that failed, and when the next is made.
    failed: u32,
    again: Option<Instant>,
}

impl Pending {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            first: now,
            last: now,
            last_at: now_millis(),
            who: Vec::new(),
            times: 0,
            fields: Vec::new(),
            others: None,
            own: false,
            of_record: false,
            failed: 0,
            again: None,
        }
    }

    /// Whether it is time to look. A list that others write all the time is looked at less often each time that nothing was found.
    fn due(&self, settings: &Settings, idle: usize) -> bool {
        let longer = if self.of_record { 1 } else { IDLE[idle.min(IDLE.len() - 1)] };
        match self.again {
            Some(again) => again <= Instant::now(),
            None => self.last.elapsed() >= settings.quiet * longer || self.first.elapsed() >= settings.longest_quiet,
        }
    }
}

#[derive(Default)]
struct Keeper {
    held: HashMap<String, Held>,
    pending: HashMap<String, Pending>,
    /// Changes that could not be taken in, as a read failed, and when they are tried again.
    left: Vec<StandingNews>,
    left_until: Option<Instant>,
    loaded: Option<Instant>,
    /// More are in force than it holds, which was logged.
    over: bool,
    cleaned: Option<Instant>,
    /// Watches to be looked at for the first time here.
    fresh: Vec<WatchRow>,
    /// Watches whose lists are held no more, to be looked at again.
    lapsed: HashSet<String>,
    /// The conversation and the agent of a run.
    runs: HashMap<Arc<str>, Option<(String, String)>>,
    /// The OAuth grant of a login key that made a change.
    grants: HashMap<Arc<str>, Option<String>>,
}

impl Keeper {
    fn turn(&mut self, factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, news: Vec<StandingNews>) {
        self.take_all(facade, news);
        let settings = Settings::now();
        if !settings.enabled || !facade.watches().settings().enabled {
            self.let_go(facade);
            return;
        }
        if self.loaded.is_none_or(|loaded| loaded.elapsed() >= RELOAD) {
            self.loaded = Some(Instant::now());
            if let Err(error) = self.reload(factory, facade) {
                tracing::error!("the watches of agents could not be read: {error}");
            }
        }
        if let Err(error) = self.look_again(facade) {
            tracing::warn!("the watches of agents to be looked at again could not be read, so it is tried again: {error}");
        }
        for row in self.fresh.split_off(self.fresh.len().saturating_sub(LOOKS)) {
            if let Err(error) = self.hold(factory, facade, &row) {
                tracing::warn!(
                    "agent watch {} was not looked at, so it is tried again: {error}",
                    row.watch_id
                );
            }
        }
        let idle = |watch: &str| self.held.get(watch).map_or(0, |held| held.idle);
        let due = self.pending.iter();
        let due = due.filter(|(watch, pending)| pending.due(&settings, idle(watch)));
        let due: Vec<String> = due.map(|(watch, _)| watch.clone()).take(LOOKS).collect();
        for watch in due {
            let Some(mut pending) = self.pending.remove(&watch) else {
                continue;
            };
            if let Err(error) = self.settle(factory, facade, &watch, &pending) {
                if pending.failed == 0 {
                    tracing::warn!("what changed of agent watch {watch} was not found, so it is tried again: {error}");
                }
                pending.failed += 1;
                let pause = settings.quiet.max(TICK) * (1 << pending.failed.min(8));
                pending.again = Some(Instant::now() + pause.min(RETRY));
                self.pending.insert(watch, pending);
            }
        }
        let nudged = std::mem::take(&mut *lock(&engine(factory).watch_nudges().0));
        for conversation_id in nudged {
            self.wake(factory, facade, &conversation_id);
        }
    }

    /// Watching was turned off: the registry holds nothing, and the rows stay until they expire.
    fn let_go(&mut self, facade: &EntityFacade) {
        for watch in facade.watches().standing() {
            facade.watches().stand_down(&watch);
        }
        (self.held, self.pending, self.loaded) = (HashMap::new(), HashMap::new(), None);
        self.lapsed.clear();
    }

    /// Those whose lists are held no more, as what they were read by is another or they were held for long, are looked at as those
    /// that are compared with their mark: nothing is told for that alone.
    fn look_again(&mut self, facade: &EntityFacade) -> Result<(), Error> {
        for watch in self.lapsed.clone().into_iter().take(LOOKS) {
            if let Some(row) = row_of(facade, &watch)?.filter(|row| row.ended.is_none()) {
                self.fresh.push(row);
            }
            self.lapsed.remove(&watch);
        }
        Ok(())
    }

    /// Whose run it is: its conversation and its agent.
    fn run_of(&mut self, facade: &EntityFacade, run_id: &Arc<str>) -> Result<Option<(String, String)>, Error> {
        if let Some(known) = self.runs.get(run_id) {
            return Ok(known.clone());
        }
        if self.runs.len() >= RUNS {
            self.runs.clear();
        }
        let run = quietly(|| load_run(facade, run_id))?.map(|run| (run.conversation_id, run.agent_id));
        self.runs.insert(Arc::clone(run_id), run.clone());
        Ok(run)
    }

    /// Whether the change came over the connection `caller` of an agent outside.
    fn came_over(&mut self, facade: &EntityFacade, caller: &str, login_key: &Arc<str>) -> Result<bool, Error> {
        if outside::is_by(caller, login_key) {
            return Ok(true);
        }
        let Some(of) = outside::grant_of(caller) else {
            return Ok(false);
        };
        // an OAuth client has a new key each hour, of the one grant
        let grant = match self.grants.get(login_key) {
            Some(known) => known.clone(),
            None => {
                if self.grants.len() >= RUNS {
                    self.grants.clear();
                }
                let grant = quietly(|| crate::mcp::oauth::grant_with_key(facade, login_key))?;
                self.grants.insert(Arc::clone(login_key), grant.clone());
                grant
            }
        };
        Ok(grant.as_deref() == Some(of))
    }

    /// Take in the changes that came. Those whose watch or run cannot be read now are kept and tried again.
    fn take_all(&mut self, facade: &EntityFacade, news: Vec<StandingNews>) {
        self.left.extend(news);
        if self.left.is_empty() || self.left_until.is_some_and(|until| until > Instant::now()) {
            return;
        }
        let mut news = std::mem::take(&mut self.left).into_iter();
        while let Some(one) = news.next() {
            if let Err(error) = self.take(facade, &one) {
                if self.left_until.is_none() {
                    tracing::error!(
                        "a change of agent watch {} was not taken in, so it is tried again: {error}",
                        one.watch
                    );
                }
                self.left.push(one);
                self.left.extend(news);
                self.left_until = Some(Instant::now() + LEFT);
                return;
            }
        }
        self.left_until = None;
    }

    fn take(&mut self, facade: &EntityFacade, news: &StandingNews) -> Result<(), Error> {
        let watch = news.watch.to_string();
        if news.of == NewsOf::Lapse {
            self.lapsed.insert(watch);
            return Ok(());
        }
        if !self.held.contains_key(&watch) {
            let Some(row) = row_of(facade, &watch)? else {
                return Ok(());
            };
            self.held.insert(watch.clone(), Held::of(facade, &row, now_millis())?);
        }
        let origin = &news.change.origin;
        let run = match &origin.run {
            Some(run_id) => self.run_of(facade, run_id)?,
            None => None,
        };
        let caller = self.held.get(&watch).and_then(|held| held.caller.clone());
        let over = match (&caller, &origin.login_key) {
            (Some(caller), Some(login_key)) => self.came_over(facade, caller, login_key)?,
            _ => false,
        };
        let Some(held) = self.held.get(&watch) else {
            return Ok(());
        };
        // a version of a page edited together: its edits were told as they were made
        if origin.document.is_some() && origin.document.as_deref() == held.target.document_key().as_deref() {
            return Ok(());
        }
        // another record of a screen of which one is told: what the screen shows is to be known as it is after that
        let beside = held.only.is_some() && news.key.is_some() && news.key != held.only;
        let own = beside
            || over
            || run
                .as_ref()
                .is_some_and(|(conversation_id, _)| *conversation_id == held.conversation_id);
        let pending = self.pending.entry(watch).or_insert_with(Pending::new);
        (pending.last, pending.last_at) = (Instant::now(), now_millis());
        if pending.failed == 0 && pending.again.take().is_some() {
            // it waited for this server or another to hear of what a comparison found
            pending.first = Instant::now();
        }
        pending.of_record |= news.of == NewsOf::Record;
        if own {
            pending.own = true;
            return Ok(());
        }
        pending.times += news.times;
        // that some record of the entity changed says nothing of this one
        if news.key.is_some() {
            pending.others = Some(pending.others.map_or(news.at, |at| at.min(news.at)));
        }
        let who = Who {
            user: origin.user.as_deref().map(str::to_string),
            agent: run.map(|(_, agent_id)| agent_id),
        };
        if who != Who::default() && pending.who.len() < PEOPLE && !pending.who.contains(&who) {
            pending.who.push(who);
        }
        for field in &news.change.fields {
            if pending.fields.len() < 100 && !pending.fields.iter().any(|known| **known == **field) {
                pending.fields.push(field.to_string());
            }
        }
        Ok(())
    }

    /// Look at a watch whose changes have settled, and record them for its agent.
    fn settle(
        &mut self,
        factory: &Arc<ExecutionContextFactory>,
        facade: &EntityFacade,
        watch: &str,
        pending: &Pending,
    ) -> Result<(), Error> {
        let Some(row) = row_of(facade, watch)?.filter(|row| row.ended.is_none()) else {
            self.drop_watch(facade, watch);
            return Ok(());
        };
        let began = now_millis();
        let Some(mut seen) = self.see(factory, facade, &row)? else {
            return Ok(());
        };
        let told = record(facade, &row, &seen, pending, began)?;
        self.hold_seen(facade, &row, &mut seen)?;
        if let Some(held) = self.held.get_mut(watch) {
            held.idle = match (told, pending.of_record) {
                (true, _) => 0,
                (false, true) => held.idle,
                (false, false) => held.idle + 1,
            };
        }
        if told {
            self.told(factory, facade, &row);
        }
        Ok(())
    }

    /// Look at a watch as its user. None when it ended with that: they may not see it any more.
    fn see(
        &mut self,
        factory: &Arc<ExecutionContextFactory>,
        facade: &EntityFacade,
        row: &WatchRow,
    ) -> Result<Option<Box<Seen>>, Error> {
        let looked = as_watcher(factory, facade, &row.asker(), |who| {
            look(factory, facade, &row.target, &row.watch_id, who)
        })?;
        let why = match looked {
            Some(Ok(Look::Seen(seen))) => return Ok(Some(seen)),
            Some(Ok(Look::Refused(why))) => {
                tracing::debug!("agent watch {} ended: {why}", row.watch_id);
                EndReason::Refused
            }
            Some(Err(error)) => return Err(error),
            None => EndReason::Closed,
        };
        if end(facade, &row.watch_id, why)? {
            self.told(factory, facade, row);
        }
        self.drop_watch(facade, &row.watch_id);
        Ok(None)
    }

    fn drop_watch(&mut self, facade: &EntityFacade, watch: &str) {
        self.held.remove(watch);
        self.pending.remove(watch);
        facade.watches().stand_down(watch);
    }

    /// Hold what a look found the watch to be of, in the place of what it was before.
    fn hold_seen(&mut self, facade: &EntityFacade, row: &WatchRow, seen: &mut Seen) -> Result<(), Error> {
        let watches = facade.watches();
        watches.stand_on(&row.watch_id, &seen.records, seen.since);
        watches.stand_lists(&row.watch_id, std::mem::take(&mut seen.lists), seen.since);
        let mut held = Held::of(facade, row, now_millis())?;
        held.idle = self.held.get(&row.watch_id).map_or(0, |held| held.idle);
        self.held.insert(row.watch_id.clone(), held);
        Ok(())
    }

    /// Hold a watch that this server did not, or whose screen reads other records by now, and compare it with its mark.
    fn hold(
        &mut self,
        factory: &Arc<ExecutionContextFactory>,
        facade: &EntityFacade,
        row: &WatchRow,
    ) -> Result<(), Error> {
        let first = !self.held.contains_key(&row.watch_id);
        let began = now_millis();
        let Some(mut seen) = self.see(factory, facade, row)? else {
            return Ok(());
        };
        self.hold_seen(facade, row, &mut seen)?;
        if row.mark.restless || same(&seen, row) {
            return Ok(());
        }
        if !first && matches!(row.target, Target::Screen { .. }) {
            // another by the day, and no change to tell; but a change that comes is to be compared with this
            if !self.pending.contains_key(&row.watch_id) {
                let mut pending = Pending::new();
                pending.own = true;
                record(facade, row, &seen, &pending, began)?;
            }
        } else {
            // not told yet: another server may be about to, and says who it was
            let margin = Settings::now().longest_quiet + RELOAD;
            let pending = self.pending.entry(row.watch_id.clone()).or_insert_with(|| {
                let mut pending = Pending::new();
                pending.again = Some(Instant::now() + margin);
                pending
            });
            pending.last_at = now_millis();
        }
        Ok(())
    }

    /// Read the watches in force: hold the new ones, let go of those that ended, end those past their time, and pick those
    /// that are to be compared with their mark.
    fn reload(&mut self, factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade) -> Result<(), Error> {
        let rows = quietly(|| {
            facade
                .find(WATCH)?
                .condition(Condition::is_null("endedDate"))
                .order_by("agentWatchId", false)
                .limit(MOST + 1)
                .disable_authz()
                .list()
        })?;
        let most = usize::try_from(MOST).unwrap_or(usize::MAX);
        let over = rows.values().len() > most;
        if over && !self.over {
            tracing::error!(
                "more than {MOST} agent watches are in force, the most a server holds: the newest are told of nothing until older \
                 ones end"
            );
        }
        self.over = over;
        let rows: Vec<WatchRow> = rows.values().iter().take(most).map(WatchRow::of).collect();
        let ids: HashSet<&str> = rows.iter().map(|row| row.watch_id.as_str()).collect();
        let standing = facade.watches().standing();
        // one that began a moment ago may stand before its row is read
        let gone: Vec<String> = self
            .held
            .keys()
            .filter(|id| !ids.contains(id.as_str()))
            .cloned()
            .collect();
        for watch in gone {
            self.drop_watch(facade, &watch);
        }
        let now = now_millis();
        let (mut fresh, mut news) = (Vec::new(), HashSet::new());
        for row in rows {
            if row.expires <= now {
                // what has not settled is told before that it ended
                if let Some(pending) = self.pending.remove(&row.watch_id) {
                    if let Err(error) = self.settle(factory, facade, &row.watch_id, &pending) {
                        tracing::warn!(
                            "the last changes of agent watch {} were not told: {error}",
                            row.watch_id
                        );
                    }
                }
                if end(facade, &row.watch_id, EndReason::Expired)? {
                    self.told(factory, facade, &row);
                }
                self.drop_watch(facade, &row.watch_id);
                continue;
            }
            if row.wake && row.caller.is_none() && row.has_news() {
                news.insert(row.conversation_id.clone());
            }
            match self.held.get(&row.watch_id) {
                // the tool that began it here holds it
                None if standing.iter().any(|id| **id == *row.watch_id) => {
                    self.held.insert(row.watch_id.clone(), Held::of(facade, &row, now)?);
                }
                None => fresh.push(row),
                Some(held) => {
                    // another server found it changed: its screen may read others now
                    let moved = matches!(row.target, Target::Screen { .. }) && row.mark_date > held.looked;
                    let millis = i64::try_from(CHECK.as_millis()).unwrap_or(i64::MAX);
                    if moved || (row.checked < now - millis && claim_check(facade, &row, now)?) {
                        fresh.push(row);
                    }
                }
            }
        }
        fresh.reverse();
        self.fresh = fresh;
        for conversation_id in news {
            self.wake(factory, facade, &conversation_id);
        }
        endpoint::retry(factory, facade);
        if self
            .cleaned
            .is_none_or(|cleaned| cleaned.elapsed() >= Duration::from_secs(3600))
        {
            self.cleaned = Some(Instant::now());
            clean(facade, now)?;
        }
        Ok(())
    }

    /// The agent of a watch has something to be told: end its wait, or start a turn.
    fn told(&mut self, factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, row: &WatchRow) {
        if row.caller.is_some() {
            outside::came();
            endpoint::wake_logged(factory, facade, &row.watch_id);
            return;
        }
        crate::run::waits::watch_moved(factory, facade, &row.conversation_id);
        self.wake(factory, facade, &row.conversation_id);
    }

    fn wake(&mut self, factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, conversation_id: &str) {
        match wake::wake(factory, facade, conversation_id) {
            Ok(wake::Woke::Held) => wake::say_held(factory, facade, conversation_id),
            Ok(wake::Woke::Not | wake::Woke::Started) => {}
            Err(error) => tracing::warn!("conversation {conversation_id} was not woken for a change: {error}"),
        }
    }
}

fn row_of(facade: &EntityFacade, watch: &str) -> Result<Option<WatchRow>, Error> {
    let row = quietly(|| {
        let find = facade.find(WATCH)?.eq("agentWatchId", Value::string(watch));
        find.disable_authz().one()
    })?;
    Ok(row.as_ref().map(WatchRow::of))
}

/// Remove the watches that ended more than [`ENDED`] before `now`. One written since stays, as an agent that was woken for it
/// only then is about to ask what came; and one whose wake is still held back stays for [`ENDED_UNTOLD_DAYS`], as that
/// wake alone has a routine start its watch again.
///
/// # Errors
///
/// When the rows cannot be read or removed.
pub(crate) fn clean(facade: &EntityFacade, now: i64) -> Result<(), Error> {
    let before = now - ENDED;
    quietly(|| {
        let held = endpoint::held_back_of_ended(facade, now - ENDED_UNTOLD_DAYS * DAY, before)?;
        facade
            .find(WATCH)?
            .condition(Condition::less("endedDate", stamp(before)))
            .condition(Condition::less("lastUpdatedStamp", stamp(before)))
            .condition(Condition::not_in("agentWatchId", held))
            .delete_all()
    })?;
    Ok(())
}

fn same(seen: &Seen, row: &WatchRow) -> bool {
    let restless = row.mark.restless;
    seen.mark.whole == row.mark.whole
        && seen.mark.sections == row.mark.sections
        && seen.mark.taken_since(&row.mark).is_empty()
        && seen.mark.gone == row.mark.gone
        && !restless
}

/// Whether this server is the one that compares the watch with its mark this time.
fn claim_check(facade: &EntityFacade, row: &WatchRow, now: i64) -> Result<bool, Error> {
    let claimed = on_row(facade, &row.watch_id, |stored, present| {
        if present.checked != row.checked {
            return Ok(false);
        }
        stored.set("checkedDate", stamp(now));
        stored.update(facade)?;
        Ok(true)
    })?;
    Ok(claimed.unwrap_or(false))
}

/// Keep what a look at `began` found. Out: whether the agent has something to be told now.
fn record(facade: &EntityFacade, row: &WatchRow, seen: &Seen, pending: &Pending, began: i64) -> Result<bool, Error> {
    let told = on_row(facade, &row.watch_id, |stored, present| {
        if present.ended.is_some() {
            return Ok(false);
        }
        // another server looked later: what this one saw is older than the mark
        if present.mark_date > began {
            return Err(Error::new("another server looked at it meanwhile"));
        }
        let restless = present.mark.restless;
        let moved = !same(seen, &present);
        // someone's change that a look for another's took into the mark before this one was told
        let folded = pending.others.is_some_and(|at| present.mark_date >= at);
        // found by comparing alone, with nobody's name: not told where the agent's own change may be what is found
        let someone = pending.others.is_some() || pending.times > 0 || !pending.own;
        let tell = (moved && someone) || folded;
        let now = now_millis();
        if tell {
            let (sections, removed) = seen.mark.sections_since(&present.mark);
            let fields = pending.fields.iter().filter(|field| seen.fields.contains(field));
            let told = Told {
                // numbered as it is added
                seq: 0,
                from: 0,
                old: 0,
                at: pending.last_at,
                who: pending.who.clone(),
                times: pending.times,
                sections,
                taken: seen.mark.taken_since(&present.mark),
                removed,
                fields: fields.cloned().collect(),
                gone: seen.mark.gone,
            };
            add_change(stored, &present, told)?;
        }
        if moved || seen.mark.taken != present.mark.taken {
            let mut mark = seen.mark.clone();
            mark.restless = restless;
            let text = serde_json::to_string(&mark).map_err(|error| Error::new(error.to_string()))?;
            stored.set("markText", Value::string(text));
            stored.set("markDate", stamp(now));
        }
        stored.set("checkedDate", stamp(now));
        stored.update(facade)?;
        Ok(tell)
    })?;
    Ok(told.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use moqui_core::context::ExecutionContextFactory;

    use super::*;

    /// Past the most a server holds, the watches that are left out are named in the log, once for as long as it is so.
    #[test]
    fn a_server_with_too_many_watches_says_so() {
        let ctx = ExecutionContextFactory::test_context();
        let facade = moqui_core::testing::open();
        facade.assume_db_tables();
        ctx.factory().set_entity(facade.clone());
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        for at in 0..=MOST {
            let mut row = facade.make_value(WATCH).unwrap();
            row.set("agentWatchId", Value::string(format!("W{at:03}")));
            row.set("expireDate", stamp(now_millis() + 3_600_000));
            row.create(&facade).unwrap();
        }
        let lines = Arc::new(Mutex::new(Vec::new()));
        let mut keeper = Keeper::default();
        tracing::subscriber::with_default(moqui_core::testing::LogSubscriber(Arc::clone(&lines)), || {
            for _ in 0..2 {
                keeper.reload(ctx.factory(), &facade).unwrap();
            }
        });
        let said = lock(&lines)
            .iter()
            .filter(|line| line.contains("the most a server holds"))
            .count();
        assert_eq!((said, keeper.fresh.len()), (1, 60));
    }

    /// An ended watch goes a day after it was last written.
    #[test]
    fn a_watch_that_ended_goes_a_day_later() {
        let ctx = ExecutionContextFactory::test_context();
        let facade = moqui_core::testing::open();
        facade.assume_db_tables();
        ctx.factory().set_entity(facade.clone());
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let day_ago = stamp(now_millis() - ENDED - 1000);
        for (id, ended, written) in [
            ("NOW", stamp(now_millis()), Value::Null),
            ("OLD", day_ago.clone(), day_ago.clone()),
            ("WOKEN", day_ago, Value::Null),
        ] {
            let mut row = facade.make_value(WATCH).unwrap();
            row.set("agentWatchId", Value::string(id));
            row.set("endedDate", ended);
            if !written.is_null() {
                row.set("lastUpdatedStamp", written);
            }
            row.create(&facade).unwrap();
        }
        Keeper::default().reload(ctx.factory(), &facade).unwrap();
        let left = facade.find(WATCH).unwrap().order_by("agentWatchId", false);
        let left = left.list().unwrap();
        let left: Vec<_> = left
            .values()
            .iter()
            .filter_map(|row| crate::text_of(row, "agentWatchId"))
            .collect();
        assert_eq!(left, ["NOW", "WOKEN"]);
    }
}
