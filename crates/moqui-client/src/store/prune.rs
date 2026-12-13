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

//! A personal account's store held to `mirror-days` (`client-conf`, plans/archive/Mobile-Desktop.md §6, MD4 check 9):
//! the mirror reads rooms and mail back to that bound, and after each of its runs what an earlier run kept from before
//! it goes, so lowering the setting shortens what this computer keeps, not only what it reads next. As the mirror reads
//! them, a room's newest events and a folder's newest threads (its first page of each) stay however old. Chat keeps
//! its stretches honest: a range that reached past what went now starts after it, so a page read offline stops there as
//! at a gap and older pages come from the server. What the user wrote and has not sent (drafts, the outbox, files) is
//! never touched; the size cap ([`super::cap`]) still evicts by last read.

use rusqlite::params;

use super::{failed, Store};
use moqui_lib::error::Error;

/// What [`Store::prune_mirror`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Chat events (messages, a thread's replies).
    pub events: usize,
    /// Mail threads' rows in their folders (a thread's messages go with its last row).
    pub threads: usize,
}

impl Store {
    /// Remove what is older than `cutoff_ms` (ms since the epoch): in each room, its events up to the newest one sent
    /// before it, but never its newest `keep_events` (by seq, as a timeline is held: an event with no date sets no
    /// bound, and one before the bound goes with it); and each folder's threads sorted before it but its newest
    /// `keep_threads`.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be read or written; nothing is removed then.
    pub fn prune_mirror(&self, cutoff_ms: i64, keep_events: u32, keep_threads: u32) -> Result<Pruned, Error> {
        self.atomic(|store| {
            let mut pruned = Pruned::default();
            // each room's newest event that goes: sent before the bound, and older than its newest `keep_events`
            let throughs: Vec<(String, i64)> = {
                let mut statement = store
                    .conn
                    .prepare(
                        "SELECT e.chat_room_id, MAX(e.event_seq) FROM chat_event e
                        WHERE CAST(json_extract(e.event, '$.sentDate') AS INTEGER) < ?1
                            AND e.event_seq < COALESCE((SELECT k.event_seq FROM chat_event k
                                WHERE k.chat_room_id = e.chat_room_id ORDER BY k.event_seq DESC LIMIT 1 OFFSET ?2), -1)
                        GROUP BY e.chat_room_id",
                    )
                    .map_err(failed("chat not pruned"))?;
                let rows = statement
                    .query_map(params![cutoff_ms, i64::from(keep_events.max(1)) - 1], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                    })
                    .map_err(failed("chat not pruned"))?;
                rows.collect::<Result<_, _>>().map_err(failed("chat not pruned"))?
            };
            for (room, through) in throughs {
                let run = |sql: &str| {
                    store
                        .conn
                        .execute(sql, params![room, through])
                        .map_err(failed("chat not pruned"))
                };
                pruned.events += run("DELETE FROM chat_event WHERE chat_room_id = ?1 AND event_seq <= ?2")?;
                run("DELETE FROM chat_range WHERE chat_room_id = ?1 AND high <= ?2")?;
                // older events are still on the server: the stretch held starts after what went, not at the start
                run("UPDATE chat_range SET low = ?2 + 1 WHERE chat_room_id = ?1 AND low <= ?2")?;
            }
            // each folder's threads sorted before the bound, past its newest `keep_threads`
            let threads: Vec<(String, String)> = {
                let mut statement = store
                    .conn
                    .prepare(
                        "SELECT folder_id, thread_id FROM (SELECT folder_id, thread_id, sort_ms,
                            ROW_NUMBER() OVER (PARTITION BY folder_id ORDER BY sort_ms DESC, thread_id) AS place
                            FROM mail_thread)
                        WHERE place > ?2 AND sort_ms < ?1",
                    )
                    .map_err(failed("mail not pruned"))?;
                let rows = statement
                    .query_map(params![cutoff_ms, i64::from(keep_threads)], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(failed("mail not pruned"))?;
                rows.collect::<Result<_, _>>().map_err(failed("mail not pruned"))?
            };
            for (folder, thread) in &threads {
                store.remove_mail_thread(folder, thread)?;
            }
            pruned.threads = threads.len();
            Ok(pruned)
        })
    }
}
