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

//! The import (plans/archive/Comms-Messaging2.md §2, *The import*): once, when the sync is turned on, and again from the
//! row ("Import again"). The threads are read when it starts (by their last message, the newest first) and each is
//! posted whole, oldest first, before the next: the Kotlin reads the provider a page at a time after the cursor (the
//! thread and the last row's date, kind and id, in the state file, so a stopped import resumes there), and the rows go
//! into the crate's queue ([`crate::queue`]) as it runs low. Pictures of the last 90 days go with their messages.
//!
//! The ids are the live ones, so a second run, or a text the live path posted first, is a duplicate the server
//! drops. `importDone` goes with the operation of the import's last text, or with a check-in when that was posted.

use crate::queue;
use crate::state::{Cursor, Import};
use crate::Ctx;

/// The rows read from the provider at a time.
pub const PAGE: usize = 100;
/// The most pages read in one fetch while none of them gives a text for the server.
const PAGES_PER_FETCH: usize = 50;

/// Start the import from its first thread (again, for "Import again": what the last one left in the queue goes).
///
/// # Errors
///
/// The provider did not list the threads.
pub fn start(ctx: &Ctx<'_>) -> Result<usize, String> {
    let threads = ctx.phone.import_threads()?;
    let count = threads.len();
    ctx.store.with(|state| {
        state.queue.retain(|pending| !pending.import);
        state.import = Some(Import {
            fetched_all: threads.is_empty(),
            threads,
            at: 0,
            cursor: None,
        });
    });
    Ok(count)
}

/// Read the import's next rows into the queue, page by page, until some text is queued or every thread is read: true
/// when something was queued. A thread the provider does not read is logged and left (the rest go).
pub fn fetch(ctx: &Ctx<'_>) -> bool {
    for _ in 0..PAGES_PER_FETCH {
        let Some(import) = ctx.store.read().import.filter(|import| !import.fetched_all) else {
            return false;
        };
        let Some(thread) = import.threads.get(import.at).copied() else {
            ctx.store.with(|state| {
                if let Some(import) = state.import.as_mut() {
                    import.fetched_all = true;
                }
            });
            return false;
        };
        let page = match ctx.phone.import_rows(thread, import.cursor.as_ref(), PAGE) {
            Ok(page) => page,
            Err(err) => {
                log::error!("SIM texts: thread {thread} was not read for the import: {err}");
                ctx.store.with(|state| next_thread(state.import.as_mut()));
                continue;
            }
        };
        let queued = ctx.store.with(|state| {
            let mut queued = 0;
            let last = page.rows.last().map(|row| Cursor {
                date: row.date,
                kind: row.kind.clone(),
                id: row.id,
            });
            for row in &page.rows {
                let recipients = if row.recipients.is_empty() {
                    &page.recipients
                } else {
                    &row.recipients
                };
                let pending = queue::pending_of(row, recipients, state, ctx.now, true);
                queued += pending.len();
                state.queue.extend(pending);
            }
            // the import may have been started again, or stopped, meanwhile
            let Some(import) = state
                .import
                .as_mut()
                .filter(|import| import.threads.get(import.at) == Some(&thread))
            else {
                return queued;
            };
            if page.done || page.rows.is_empty() {
                next_thread(Some(import));
            } else {
                import.cursor = last;
            }
            queued
        });
        if queued > 0 {
            return true;
        }
    }
    false
}

/// The import goes on to its next thread (every thread read after the last).
fn next_thread(import: Option<&mut Import>) {
    if let Some(import) = import {
        import.at += 1;
        import.cursor = None;
        if import.at >= import.threads.len() {
            import.fetched_all = true;
        }
    }
}

/// When every thread is read and none of the import's texts waits in the queue, the server is told the import is done
/// (a check-in with `importDone`), and the import ends.
pub fn finish_if_done(ctx: &Ctx<'_>, account: &str) {
    let state = ctx.store.read();
    let done = state.import.as_ref().is_some_and(|import| import.fetched_all)
        && !state.queue.iter().any(|pending| pending.import);
    if !done {
        return;
    }
    match crate::check_in(ctx, account, Some(true)) {
        Ok(_) => ctx.store.with(|state| state.import = None),
        Err(err) => log::warn!("SIM texts: the import's end was not told to the server: {err}"),
    }
}
