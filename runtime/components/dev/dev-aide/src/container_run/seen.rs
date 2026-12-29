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
//! The hashes of files that were read before, for a tree that is only shown ([`super::tree::TreeCopy::recalling`]): a page
//! compares the server's tree with the one an agent tested each time it is opened, and most of its files are as they were. A
//! file is the same when nothing of its inode is another (its number, size, and the times of its content and of itself,
//! which no program sets), and it was not changed just before it was read. Never for a run, a build or a landing, which read
//! each file.

use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use moqui_lib::sync::lock;

/// The most files remembered; past it all are forgotten.
const MOST: usize = 200_000;
/// How old a file's last change is, in seconds, before its hash is remembered: a later change within one tick of the file
/// system's clock would have the same time.
#[cfg(unix)]
const SETTLED: i64 = if cfg!(test) { -1 } else { 2 };

type Hash = [u8; 32];

static SEEN: LazyLock<Mutex<HashMap<PathBuf, (Same, Hash)>>> = LazyLock::new(Mutex::default);

/// What tells a file from the one that was there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Same {
    inode: (u64, u64),
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Same {
    #[cfg(unix)]
    fn of(meta: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            inode: (meta.dev(), meta.ino()),
            size: meta.size(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }

    /// Elsewhere a file has no time that no program sets: each is read.
    #[cfg(not(unix))]
    fn of(_meta: &Metadata) -> Option<Self> {
        None
    }

    #[cfg(unix)]
    fn is_settled(&self) -> bool {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let now = now.map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(0));
        now - self.changed.0.max(self.modified.0) > SETTLED
    }

    #[cfg(not(unix))]
    fn is_settled(&self) -> bool {
        false
    }
}

/// The hash of the file at `path`, which has `meta` now, when it is the one that was remembered.
pub(super) fn recall(path: &Path, meta: &Metadata) -> Option<Hash> {
    let now = Same::of(meta)?;
    let seen = lock(&SEEN);
    seen.get(path).filter(|(then, _)| *then == now).map(|(_, hash)| *hash)
}

/// Remember that the file at `path` had the hash `hash`, read after its `meta` was.
pub(super) fn remember(path: &Path, meta: &Metadata, hash: Hash) {
    let Some(same) = Same::of(meta).filter(Same::is_settled) else {
        return;
    };
    let mut seen = lock(&SEEN);
    if seen.len() >= MOST {
        seen.clear();
    }
    seen.insert(path.to_path_buf(), (same, hash));
}
