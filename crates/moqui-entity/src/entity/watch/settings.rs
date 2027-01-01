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

//! The settings of the watch registry: the conf's `entity-facade/entity-watch` element, all of them live.

use moqui_lib::node::MNode;

/// What one watch costs in the index and its set, for the limit worked out from the memory limit (measured by the
/// `watch_scale` test).
pub const BYTES_PER_WATCH: u64 = 48;
/// The least that the lists of an instance may take together. One of two equalities takes about 3,000 bytes; a page of lists
/// of work for one whose filter names 50 projects takes 700,000 with all that the filter reads.
pub(super) const LEAST_LIST_BYTES: usize = 16 * 1_024 * 1_024;
/// The shortest `unheld-look-seconds`: each look is a whole request.
pub(super) const LEAST_LOOK_SECONDS: u64 = 30;
/// The bounds of a limit that is worked out (`max-records` empty).
pub const LEAST_RECORDS: usize = 50_000;
pub const MOST_RECORDS: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    /// How long a watch lasts from the read that made it, whatever the tab does.
    pub expire_minutes: u64,
    /// The most watches of the instance; `None` is a share of the memory limit.
    pub max_records: Option<usize>,
    /// The most of them one user may hold, in percent, and of the memory of lists.
    pub max_user_percent: usize,
    pub max_tab_records: usize,
    pub max_user_tabs: usize,
    /// Rows of one find that are watched; the rest of a longer one are not.
    pub max_find_rows: usize,
    /// The lists of one tab watched by their conditions; 0 watches none.
    pub max_tab_lists: usize,
    /// The conditions of one entity judged whole; one more is judged by an equality of it alone.
    pub max_entity_lists: usize,
    /// The questions to the database in one turn, half a second: whether a list's user may see a row, and whether what a
    /// filter was made of is another now. So many of one user may wait for the next.
    pub max_turn_asks: usize,
    /// Those of one tab.
    pub max_tab_asks: usize,
    /// How often, in seconds, a page in use looks by itself at a part with a list that is not held ([`super::Watches::unheld`]); 0
    /// for never.
    pub unheld_look_seconds: u64,
    /// Whether forms are edited together.
    pub co_edit: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            expire_minutes: 15,
            max_records: None,
            max_user_percent: 10,
            max_tab_records: 2_000,
            max_user_tabs: 50,
            max_find_rows: 250,
            max_tab_lists: 100,
            max_entity_lists: 1_000,
            max_turn_asks: 100,
            max_tab_asks: 10,
            unheld_look_seconds: 120,
            co_edit: true,
        }
    }
}

impl Settings {
    /// Read `entity-facade/entity-watch` of the merged conf (the `moqui-conf` root). An attribute that is missing, or
    /// that is no number, has its default.
    #[must_use]
    pub fn from_conf(conf: &MNode) -> Self {
        let standard = Self::default();
        let Some(node) = conf
            .first_named("entity-facade")
            .and_then(|facade| facade.first_named("entity-watch"))
        else {
            return standard;
        };
        let text = |name: &str| node.attribute(name).map(|value| value.trim().to_string());
        let switch = |name: &str, standard: bool| match text(name).as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => standard,
        };
        let number = |name: &str, standard: usize| {
            text(name)
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|value| *value > 0)
                .unwrap_or(standard)
        };
        // 0 is a limit too
        let limit = |name: &str, standard: usize| text(name).and_then(|value| value.parse().ok()).unwrap_or(standard);
        Self {
            enabled: switch("enabled", standard.enabled),
            expire_minutes: number("expire-minutes", 15) as u64,
            max_records: text("max-records").and_then(|value| value.parse().ok()),
            max_user_percent: number("max-user-percent", standard.max_user_percent).min(100),
            max_tab_records: number("max-tab-records", standard.max_tab_records),
            max_user_tabs: number("max-user-tabs", standard.max_user_tabs),
            max_find_rows: number("max-find-rows", standard.max_find_rows),
            max_tab_lists: limit("max-tab-lists", standard.max_tab_lists),
            max_entity_lists: limit("max-entity-lists", standard.max_entity_lists),
            max_turn_asks: limit("max-turn-asks", standard.max_turn_asks),
            max_tab_asks: limit("max-tab-asks", standard.max_tab_asks),
            unheld_look_seconds: match limit("unheld-look-seconds", 120) as u64 {
                0 => 0,
                seconds => seconds.max(LEAST_LOOK_SECONDS),
            },
            co_edit: switch("co-edit", standard.co_edit),
        }
    }

    /// The most watches of the instance, with `memory_limit` the bytes this process may use when that is known.
    #[must_use]
    pub fn record_limit(&self, memory_limit: Option<u64>) -> usize {
        self.max_records.unwrap_or_else(|| {
            let share = memory_limit.unwrap_or(0) / 100 / BYTES_PER_WATCH;
            usize::try_from(share)
                .unwrap_or(MOST_RECORDS)
                .clamp(LEAST_RECORDS, MOST_RECORDS)
        })
    }
}
