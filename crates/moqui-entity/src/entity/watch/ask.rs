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
//! Whether the user of a list may see a row that was written, where the values do not say it: their entity filter goes by
//! another record. The database is asked, once the write is committed and not on its thread: whether it finds the row by its
//! key with the whole condition of the list, the filter in it. The list is told only when it does; past the limits of a turn
//! and of a tab nobody is asked for and nobody is told, never on a guess.

use std::collections::HashMap;
use std::sync::Arc;

use jiff::Timestamp;
use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::super::facade::EntityFacade;
use super::answer::at;
use super::facet::Facet;
use super::news::Change;
use super::written::Ask;
use super::Watches;

/// The rows one question asks for, any of them.
const ROWS: usize = 50;

/// The rows a list may have, by where a page finds them.
struct Waiting {
    facet: Arc<Facet>,
    change: Arc<Change>,
    /// The key values of each, in the order of [`Facet::keys`].
    rows: Vec<Vec<Value>>,
}

/// The questions for the next turn: by the list, and the entity of it whose rows were written.
#[derive(Default)]
pub(super) struct Asks(HashMap<(u64, usize), Waiting>);

impl Asks {
    /// Keep `asks`; answers how many rows are left out, for having no key in the find or being over the limit.
    fn add(&mut self, asks: Vec<Ask>) -> usize {
        let mut left_out = 0;
        for ask in asks {
            let key = ask.facet.keys.as_ref().and_then(|keys| {
                let value = |(field, _): &(String, String)| ask.values.get(field.as_str()).cloned();
                keys.iter().map(value).collect::<Option<Vec<Value>>>()
            });
            let Some(key) = key else {
                left_out += 1;
                continue;
            };
            let place = (ask.facet.list.key, Arc::as_ptr(&ask.facet) as usize);
            let waiting = self.0.entry(place).or_insert_with(|| Waiting {
                facet: ask.facet,
                change: Arc::clone(&ask.change),
                rows: Vec::new(),
            });
            waiting.change = ask.change;
            if waiting.rows.contains(&key) {
                continue;
            }
            if waiting.rows.len() < ROWS {
                waiting.rows.push(key);
            } else {
                left_out += 1;
            }
        }
        left_out
    }
}

impl Watches {
    pub(super) fn keep_asks(&self, asks: Vec<Ask>) {
        if asks.is_empty() {
            return;
        }
        let left_out = lock(&self.asks).add(asks);
        self.lists.count_silent(left_out);
        self.wake();
    }

    /// Whether there is something for [`Self::answer_asks`].
    #[must_use]
    pub fn asks_wait(&self) -> bool {
        !lock(&self.asks).0.is_empty()
    }

    /// Ask the database for the rows written since the last time that a list may have if its user may see them, and tell
    /// the lists of those it finds. For the host, with each of its turns: never on the thread of the write.
    pub fn answer_asks(&self, facade: &EntityFacade) {
        let waiting = std::mem::take(&mut *lock(&self.asks));
        if waiting.0.is_empty() {
            return;
        }
        let settings = self.settings();
        let mut asked = 0;
        // of each tab, in this turn
        let mut of_tab: HashMap<u32, usize> = HashMap::new();
        let mut found: Vec<(u64, Arc<Change>)> = Vec::new();
        for ((list, _), one) in waiting.0 {
            if found.iter().any(|(told, _)| *told == list) {
                continue;
            }
            // the tabs that show it, that were told nothing yet and whose user has the rights the filter was made by
            let Some(tabs) = self.tabs_to_ask_for(list) else {
                continue;
            };
            let within: Vec<u32> = tabs
                .iter()
                .copied()
                .filter(|tab| of_tab.get(tab).is_none_or(|count| *count < settings.max_tab_asks))
                .collect();
            if asked >= settings.max_turn_asks || (within.is_empty() && !tabs.is_empty()) {
                self.lists.count_silent(one.rows.len());
                continue;
            }
            asked += 1;
            for tab in within {
                *of_tab.entry(tab).or_insert(0) += 1;
            }
            let sees = is_there(facade, &one);
            // not with the message, which may name a value
            if sees.is_err() {
                tracing::warn!(
                    "Entity Watch could not ask for the rows of a list of {}",
                    one.facet.list.name
                );
            }
            let sees = sees.unwrap_or(false);
            self.lists.count_asked(sees);
            if sees {
                found.push((list, one.change));
            }
        }
        self.tell_lists(&found);
        // what came while these were asked for
        if self.asks_wait() {
            self.wake();
        }
    }
}

/// Whether the find of the list has one of the rows.
fn is_there(facade: &EntityFacade, asked: &Waiting) -> Result<bool, Error> {
    let list = &asked.facet.list;
    let Some(keys) = &asked.facet.keys else {
        return Ok(false);
    };
    let row = |values: &Vec<Value>| {
        let named = keys.iter().zip(values);
        let equal = named.map(|((_, name), value)| Condition::Equals(FieldRef::new(name.as_str()), value.clone()));
        Condition::And(equal.collect())
    };
    let mut find = facade
        .find(&list.name)?
        .use_cache(false)
        .disable_authz()
        .condition(Condition::Or(asked.rows.iter().map(row).collect()));
    let now = Timestamp::now();
    for condition in [&list.own, &list.filter].into_iter().flatten() {
        find = find.condition(at(condition, now));
    }
    for (_, name) in keys {
        find = find.select_field(name);
    }
    Ok(!find.limit(1).list()?.is_empty())
}
