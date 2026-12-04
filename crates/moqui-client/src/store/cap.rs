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

//! The size cap: the cached reads (answers, rooms with their events, mail threads with their messages) are evicted,
//! least recently read first, until they fit beside what is never evicted (the outbox, drafts, files, mail folders).
//! The cached reads always keep a share of the cap ([`READS_FLOOR`]), so a large queued attachment does not empty
//! them on every write.
//!
//! The sizes are running totals, so a check reads them and measures nothing: the rows' in a table of the connection's
//! own (`temp.store_size`), which triggers of the connection keep as rows are written, replaced and removed (a unit
//! undone undoes them too), and the files' in memory, as the store writes and removes them ([`Store::count_sizes`]).
//! Both are measured once, when the store opens.

use super::{failed, Store, ROW_BYTES};
use moqui_lib::error::Error;

/// The share of the cap (1/n) the cached reads may keep however much is pinned.
const READS_FLOOR: i64 = 4;

/// The tables the cap counts: each with whether it is pinned (never evicted) and a row's bytes, of `{row}`'s columns
/// (`ROW` the fixed overhead of a row, [`ROW_BYTES`]). A row whose bytes are null counts none, as SQL's sum leaves it.
const COUNTED: [(&str, bool, &str); 8] = [
    ("answer", false, "{row}.size"),
    ("chat_room", false, "{row}.size"),
    ("chat_event", false, "{row}.size"),
    ("mail_thread", false, "{row}.size"),
    ("mail_message", false, "{row}.size"),
    ("mail_folder", true, "{row}.size"),
    (
        "outbox",
        true,
        "ROW + LENGTH(CAST({row}.payload AS BLOB)) + LENGTH(CAST({row}.files AS BLOB))
            + COALESCE(LENGTH(CAST({row}.error AS BLOB)), 0)",
    ),
    (
        "draft",
        true,
        "ROW + LENGTH(CAST({row}.key AS BLOB)) + LENGTH(CAST({row}.value AS BLOB)) + LENGTH(CAST({row}.files AS BLOB))",
    ),
];

/// A counted row's bytes ([`COUNTED`]) with the fixed overhead in it.
fn row_bytes(row: &str) -> String {
    row.replace("ROW", &ROW_BYTES.to_string())
}

/// The bytes the cap counts, apart.
pub(super) struct Bytes {
    /// The cached reads, which may be evicted.
    pub(super) reads: i64,
    /// The outbox, drafts, files and mail folders, which are not.
    pub(super) pinned: i64,
}

impl Store {
    /// The bytes the size cap counts: the rows as [`ROW_BYTES`] and their text, and the files.
    pub fn size_bytes(&self) -> u64 {
        let bytes = self.bytes();
        u64::try_from(bytes.reads.saturating_add(bytes.pinned)).unwrap_or(0)
    }

    /// Evict the least recently read cached reads until they fit in the cap beside what is pinned, but keeping at least
    /// a quarter of the cap for them: answers, rooms with their events, and threads with their messages (events and
    /// messages of no kept room or thread first). Gives how many were evicted. Writes call it as they add up, so a
    /// caller needs it only after changing the cap.
    ///
    /// # Errors
    ///
    /// Returns an error when the candidates cannot be read or one cannot be removed (what was removed before it stays).
    pub fn trim(&self) -> Result<usize, Error> {
        self.written.set(0);
        self.flush_reads();
        let mut evicted = 0;
        // A thread in two folders counts its messages in both, so one pass can stop short: a few more passes settle it.
        for _ in 0..4 {
            let bytes = self.bytes();
            let room = (self.max_bytes - bytes.pinned).max(self.max_bytes / READS_FLOOR);
            if bytes.reads <= room {
                break;
            }
            let removed = self.atomic(|store| store.evict(bytes.reads - room))?;
            if removed == 0 {
                break;
            }
            evicted += removed;
        }
        if evicted > 0 {
            if let Err(err) = self.conn.execute_batch("PRAGMA incremental_vacuum") {
                tracing::warn!("Client store {}: not vacuumed: {err}", self.account);
            }
        }
        Ok(evicted)
    }

    /// The bytes the cap counts now, from the running totals: none are measured.
    pub(super) fn bytes(&self) -> Bytes {
        let rows = self
            .conn
            .query_row("SELECT reads, pinned FROM temp.store_size", [], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            });
        let (reads, pinned) = rows.unwrap_or_else(|err| {
            tracing::warn!("Client store {}: size not read: {err}", self.account);
            (0, 0)
        });
        Bytes {
            reads,
            pinned: pinned.saturating_add(self.files_total.get()),
        }
    }

    /// The bytes the cap counts, measured: every counted row and every file read again. What the running totals
    /// start from ([`Self::count_sizes`]), and what they keep to.
    pub(super) fn measure(&self) -> Result<Bytes, Error> {
        let sum =
            |table: &str, row: &str| format!("(SELECT COALESCE(SUM({}), 0) FROM {table})", row.replace("{row}.", ""));
        let part = |pinned: bool| {
            COUNTED
                .iter()
                .filter(|(_, counted_pinned, _)| *counted_pinned == pinned)
                .map(|(table, _, row)| sum(table, &row_bytes(row)))
                .collect::<Vec<_>>()
                .join(" + ")
        };
        let (reads, pinned) = self
            .conn
            .query_row(&format!("SELECT {}, {}", part(false), part(true)), [], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(failed("size not measured"))?;
        Ok(Bytes {
            reads,
            pinned: pinned.saturating_add(i64::try_from(self.measure_files()).unwrap_or(i64::MAX)),
        })
    }

    /// The bytes of the files on disk, read from the directory.
    pub(super) fn measure_files(&self) -> u64 {
        std::fs::read_dir(&self.files)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok()?.metadata().ok())
                    .filter(std::fs::Metadata::is_file)
                    .map(|meta| meta.len())
                    .sum()
            })
            .unwrap_or(0)
    }

    /// Start the running totals, as the store opens: the rows and the files measured once, and the connection's own
    /// triggers to keep the rows' total (temporary, so the file's schema is not changed and an older client opens it).
    ///
    /// # Errors
    ///
    /// Returns an error when the totals cannot be measured or their table or triggers made.
    pub(super) fn count_sizes(&self) -> Result<(), Error> {
        let mut sql = String::from("CREATE TEMP TABLE store_size (reads INTEGER NOT NULL, pinned INTEGER NOT NULL);");
        for (table, pinned, row) in COUNTED {
            let column = if pinned { "pinned" } else { "reads" };
            let of = |which: &str| format!("COALESCE({}, 0)", row_bytes(row).replace("{row}", which));
            let (new, old) = (of("NEW"), of("OLD"));
            // unqualified in the bodies (SQLite's rule for a trigger's writes): a temporary trigger finds temp first
            sql.push_str(&format!(
                "CREATE TEMP TRIGGER size_{table}_insert AFTER INSERT ON main.{table}
                    BEGIN UPDATE store_size SET {column} = {column} + {new}; END;
                CREATE TEMP TRIGGER size_{table}_delete AFTER DELETE ON main.{table}
                    BEGIN UPDATE store_size SET {column} = {column} - {old}; END;
                CREATE TEMP TRIGGER size_{table}_update AFTER UPDATE ON main.{table}
                    BEGIN UPDATE store_size SET {column} = {column} + {new} - {old}; END;"
            ));
        }
        // a REPLACE's removal of the row it replaces fires the delete trigger only with this on
        sql.push_str("PRAGMA recursive_triggers = ON;");
        self.conn.execute_batch(&sql).map_err(failed("size totals not made"))?;
        let measured = self.measure()?;
        let files = i64::try_from(self.measure_files()).unwrap_or(i64::MAX);
        self.files_total.set(files);
        self.conn
            .execute(
                "INSERT INTO temp.store_size (reads, pinned) VALUES (?1, ?2)",
                [measured.reads, measured.pinned.saturating_sub(files)],
            )
            .map_err(failed("size totals not made"))?;
        Ok(())
    }

    /// A file of `bytes` was written to the store's files ([`Self::save_file`]).
    pub(super) fn file_added(&self, bytes: u64) {
        let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
        self.files_total.set(self.files_total.get().saturating_add(bytes));
    }

    /// A file of `bytes` was removed from the store's files.
    pub(super) fn file_removed(&self, bytes: u64) {
        let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
        self.files_total
            .set(self.files_total.get().saturating_sub(bytes).max(0));
    }

    /// Evict the least recently read until `over` bytes are gone; how many were.
    fn evict(&self, mut over: i64) -> Result<usize, Error> {
        let candidates = {
            let mut statement = self
                .conn
                .prepare(
                    "SELECT 'answer', key, '', size, read_ms FROM answer
                    UNION ALL SELECT 'room', r.chat_room_id, '', r.size
                        + COALESCE((SELECT SUM(e.size) FROM chat_event e WHERE e.chat_room_id = r.chat_room_id), 0),
                        r.read_ms FROM chat_room r
                    UNION ALL SELECT 'room', e.chat_room_id, '', SUM(e.size), 0 FROM chat_event e
                        WHERE NOT EXISTS (SELECT 1 FROM chat_room r WHERE r.chat_room_id = e.chat_room_id)
                        GROUP BY e.chat_room_id
                    UNION ALL SELECT 'thread', t.folder_id, t.thread_id, t.size
                        + COALESCE((SELECT SUM(m.size) FROM mail_message m WHERE m.thread_id = t.thread_id), 0),
                        t.read_ms FROM mail_thread t
                    UNION ALL SELECT 'thread', '', m.thread_id, SUM(m.size), 0 FROM mail_message m
                        WHERE NOT EXISTS (SELECT 1 FROM mail_thread t WHERE t.thread_id = m.thread_id)
                        GROUP BY m.thread_id
                    ORDER BY 5",
                )
                .map_err(failed("eviction not read"))?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                })
                .map_err(failed("eviction not read"))?;
            let mut candidates = Vec::new();
            for row in rows {
                match row {
                    Ok(candidate) => candidates.push(candidate),
                    Err(err) => tracing::warn!("Client store {}: an eviction candidate not read: {err}", self.account),
                }
            }
            candidates
        };
        let mut evicted = 0;
        for (kind, first, second, size) in candidates {
            if over <= 0 {
                break;
            }
            match kind.as_str() {
                "answer" => {
                    self.conn
                        .execute("DELETE FROM answer WHERE key = ?1", [&first])
                        .map_err(failed("answer not evicted"))?;
                }
                "room" => self.remove_chat_room(&first)?,
                _ => self.remove_mail_thread(&first, &second)?,
            }
            over -= size;
            evicted += 1;
        }
        Ok(evicted)
    }
}
