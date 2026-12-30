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

//! The pack a push sends, kept in quarantine until the push is accepted, as git's receive-pack does: gix-pack indexes
//! it (completing a thin pack with bases from the repository) into a directory of its own, the push's new objects are
//! read from there with the repository's under them ([`Quarantine`]), every object they refer to must be in one or the
//! other, and only an accepted push moves them into the repository. A rejected or failed push leaves nothing behind.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use gix::objs::Kind;
use gix::odb::pack::cache::lru::MemoryCappedHashmap;
use gix::odb::pack::Bundle;
use gix::ObjectId;

use gix::odb::pack::data::entry::Header;

use crate::ops;
use crate::store::{GitStore, Incoming, RefEdit, RefOutcome};
use moqui_core::context::Error;

/// Memory for decoded delta bases while reading the quarantined pack.
const DELTA_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// A pushed delta is kept as one when its chain is at most `git-server` `db-delta-depth` (50) deep and its object at
/// most `db-delta-max-size` (16 MiB); others are stored whole, as are commits and tags.
fn delta_limits() -> (u32, u64) {
    (
        crate::number_setting("db-delta-depth", 50),
        crate::number_setting("db-delta-max-size", 16 * 1024 * 1024),
    )
}

fn pack_error(what: &str, err: impl std::fmt::Display) -> Error {
    Error::new(format!("{what}: {err}"))
}

/// How the error of a push that refers to an object it does not bring, and that it may not name, begins: the same
/// for an object the store does not have and for one that is not the pusher's to read.
pub(crate) const MISSING_OBJECT: &str = "the push is missing object ";

/// Bases of a thin pack, looked up in the repository. A store error is kept and answered as a missing object, as the
/// lookup can only say yes or no; the caller reports the kept error.
struct StoreFind<'a> {
    store: &'a dyn GitStore,
    failed: Mutex<Option<Error>>,
    /// The first base asked for that the store does not have.
    missing: Mutex<Option<ObjectId>>,
    /// The objects found: the bases the thin pack was completed with.
    found: Mutex<HashSet<ObjectId>>,
}

impl gix::objs::Find for StoreFind<'_> {
    fn try_find<'a>(&self, id: &gix::hash::oid, buffer: &'a mut Vec<u8>) -> gix::Result<Option<gix::objs::Data<'a>>> {
        match self.store.find(&id.to_owned()) {
            Ok(Some((kind, data))) => {
                moqui_lib::sync::lock(&self.found).insert(id.to_owned());
                *buffer = data;
                Ok(Some(gix::objs::Data::new(buffer, kind, gix::hash::Kind::Sha1)))
            }
            Ok(None) => {
                moqui_lib::sync::lock(&self.missing).get_or_insert(id.to_owned());
                Ok(None)
            }
            Err(err) => {
                *moqui_lib::sync::lock(&self.failed) = Some(err);
                Ok(None)
            }
        }
    }
}

/// A received pack, indexed in its quarantine directory, which is removed when this is dropped (after
/// [`Quarantine::accept`] moved the pack out of it, or not).
pub(crate) struct Quarantine<'a> {
    base: &'a dyn GitStore,
    dir: PathBuf,
    /// `None` for a pack of no objects.
    bundle: Option<Bundle>,
    files: Option<(PathBuf, PathBuf)>,
    /// Each object's kind and size, read once from the entry headers ([`read_entries`]).
    kinds: HashMap<ObjectId, (Kind, u64)>,
    cache: Mutex<(gix::zlib::Inflate, MemoryCappedHashmap)>,
    /// The objects of the repository the pushed ones refer to, found by [`Quarantine::check_closure`]: an accepted
    /// push freshens them.
    referenced: Mutex<Vec<ObjectId>>,
    /// Those of them a pushed commit names as a parent or a pushed tag as its target: the history the push builds
    /// on, which must be the repository's own (`crate::reach`).
    linked: Mutex<Vec<ObjectId>>,
    /// The objects of the repository a thin pack was completed with (the bases of its deltas). They are in the
    /// indexed pack and are not the push's: the pusher only named them, so they are checked as what the pushed
    /// objects refer to is.
    bases: HashSet<ObjectId>,
}

impl std::fmt::Debug for Quarantine<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Quarantine").field("dir", &self.dir).finish()
    }
}

impl Drop for Quarantine<'_> {
    fn drop(&mut self) {
        // the bundle maps files in the directory; unmap them first
        self.bundle = None;
        if let Err(err) = std::fs::remove_dir_all(&self.dir) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("cannot remove the git quarantine {}: {err}", self.dir.display());
            }
        }
    }
}

/// What one received pack may cost beyond its bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PackLimits {
    /// The memory of one object or delta result.
    pub max_object: Option<usize>,
    /// The most deltas from an object to a whole one.
    pub max_depth: u32,
}

impl PackLimits {
    /// The conf's: `git-server` `max-object-size` (512 MiB) and `max-delta-depth` (4095, the deepest git writes); for
    /// a `viewer` (who has no push right and pushes for review only) `review-max-object-size` (32 MiB) and
    /// `review-max-delta-depth` (250), when lower.
    pub(crate) fn of(viewer: bool) -> Self {
        let max_object = super::max_object_size();
        let max_depth = Some(crate::number_setting("max-delta-depth", 4095u32))
            .filter(|depth| *depth > 0)
            .unwrap_or(4095);
        if !viewer {
            return Self { max_object, max_depth };
        }
        let review_object = Some(crate::number_setting("review-max-object-size", 32usize * 1024 * 1024))
            .filter(|size| *size > 0)
            .unwrap_or(32 * 1024 * 1024);
        let review_depth = Some(crate::number_setting("review-max-delta-depth", 250u32))
            .filter(|depth| *depth > 0)
            .unwrap_or(250);
        Self {
            max_object: Some(max_object.map_or(review_object, |most| most.min(review_object))),
            max_depth: max_depth.min(review_depth),
        }
    }
}

/// Read a pack from `input` into the new directory `dir`, completing a thin pack from `base`. `limits` caps the
/// memory of one object and the depth of a delta chain: a deeper one is refused (`GitDeltaTooDeep`).
pub(crate) fn receive<'a>(
    base: &'a dyn GitStore,
    input: &mut dyn BufRead,
    dir: &Path,
    limits: PackLimits,
    threads: Option<usize>,
) -> Result<Quarantine<'a>, Error> {
    let max_object = limits.max_object;
    // `dir` may be in the repository's own directory, which is not made anew where a disk was
    base.still_there()?;
    std::fs::create_dir_all(dir).map_err(|err| pack_error(&format!("cannot create {}", dir.display()), err))?;
    let mut quarantine = Quarantine {
        base,
        dir: dir.to_path_buf(),
        bundle: None,
        files: None,
        kinds: HashMap::new(),
        cache: Mutex::new((
            gix::zlib::Inflate::default(),
            MemoryCappedHashmap::new(DELTA_CACHE_BYTES),
        )),
        referenced: Mutex::new(Vec::new()),
        linked: Mutex::new(Vec::new()),
        bases: HashSet::new(),
    };
    let lookup = StoreFind {
        store: base,
        failed: Mutex::new(None),
        missing: Mutex::new(None),
        found: Mutex::new(HashSet::new()),
    };
    let interrupt = AtomicBool::new(false);
    let written = Bundle::write_to_directory(
        input,
        Some(dir),
        &mut gix::progress::Discard,
        &interrupt,
        Some(&lookup),
        gix::hash::Kind::Sha1,
        gix::odb::pack::bundle::write::Options {
            thread_limit: threads,
            iteration_mode: gix::odb::pack::data::input::Mode::Verify,
            index_version: gix::odb::pack::index::Version::default(),
            alloc_limit_bytes: max_object,
            compression: gix::zlib::Compression::BEST_SPEED,
            shared_repository_permissions: Default::default(),
        },
    );
    if let Some(err) = moqui_lib::sync::lock(&lookup.failed).take() {
        return Err(err);
    }
    let written = match (written, *moqui_lib::sync::lock(&lookup.missing)) {
        (Ok(written), _) => written,
        // a delta whose base is neither in the pack nor in the repository
        (Err(err), Some(missing)) => {
            tracing::debug!("a pushed pack was not read: {err}");
            return Err(Error::new(format!(
                "{MISSING_OBJECT}{missing}, which a pushed object refers to"
            )));
        }
        (Err(err), None) => return Err(pack_error("reading the pushed pack", err)),
    };
    quarantine.bases = std::mem::take(&mut *moqui_lib::sync::lock(&lookup.found));
    if let Some(keep) = &written.keep_path {
        let _ = std::fs::remove_file(keep);
    }
    if let (Some(data), Some(index)) = (written.data_path.clone(), written.index_path.clone()) {
        let bundle =
            Bundle::at(&index, gix::hash::Kind::Sha1).map_err(|err| pack_error("opening the pushed pack", err))?;
        quarantine.files = Some((data, index));
        quarantine.kinds = read_entries(&bundle, limits.max_depth)?;
        quarantine.bundle = Some(bundle);
    }
    Ok(quarantine)
}

/// Each object's kind and size from the pack's entry headers, each entry read once: a delta's kind is its base's,
/// kept by offset, so a chain of N deltas costs N header reads, not N²/2 (SEC-GIT-05), and its size is the result
/// size that begins its delta. A chain deeper than `max_depth` is refused.
fn read_entries(bundle: &Bundle, max_depth: u32) -> Result<HashMap<ObjectId, (Kind, u64)>, Error> {
    let mut entries: Vec<(u64, ObjectId)> = bundle
        .index
        .iter()
        .map(|entry| (entry.pack_offset, entry.oid))
        .collect();
    entries.sort_unstable_by_key(|(offset, _)| *offset);
    let end = bundle.pack.pack_end() as u64;
    let read = |offset: u64, id: &ObjectId| {
        bundle
            .pack
            .entry(offset)
            .map_err(|err| pack_error(&format!("reading {id} from the pushed pack"), err))
    };
    let too_deep = |id: &ObjectId| {
        Error::new(format!(
            "GitDeltaTooDeep: pushed object {id} is a chain of more than {max_depth} deltas; repack with a smaller \
             --depth"
        ))
    };
    // the kind and the chain depth of each entry seen, by its offset
    let mut known: HashMap<u64, (Kind, u32)> = HashMap::with_capacity(entries.len());
    let mut out = HashMap::with_capacity(entries.len());
    for (position, (offset, id)) in entries.iter().enumerate() {
        let entry = read(*offset, id)?;
        let size = match entry.header {
            Header::OfsDelta { .. } | Header::RefDelta { .. } => {
                let next = entries.get(position + 1).map_or(end, |(next, _)| *next);
                delta_result_size(bundle, &entry, next)
                    .ok_or_else(|| Error::new(format!("pushed object {id} is a delta whose sizes cannot be read")))?
            }
            _ => entry.decompressed_size,
        };
        let mut chain = Vec::new();
        let mut at = entry;
        let (kind, mut depth) = loop {
            let here = at.pack_offset();
            if let Some(found) = known.get(&here) {
                break *found;
            }
            let base = match at.header {
                Header::OfsDelta { base_distance } => at
                    .checked_base_pack_offset(base_distance)
                    .ok_or_else(|| Error::new(format!("pushed object {id} has a delta base before the pack")))?,
                Header::RefDelta { base_id } => {
                    let index = bundle.index.lookup(base_id).ok_or_else(|| {
                        Error::new(format!("{MISSING_OBJECT}{base_id}, which a pushed object refers to"))
                    })?;
                    bundle.index.pack_offset_at_index(index)
                }
                whole => {
                    let kind = whole
                        .as_kind()
                        .ok_or_else(|| Error::new(format!("pushed object {id} has no kind")))?;
                    known.insert(here, (kind, 0));
                    break (kind, 0);
                }
            };
            chain.push(here);
            // also what ends a cycle of deltas
            if chain.len() > max_depth as usize {
                return Err(too_deep(id));
            }
            at = read(base, id)?;
        };
        for here in chain.into_iter().rev() {
            depth += 1;
            if depth > max_depth {
                return Err(too_deep(id));
            }
            known.insert(here, (kind, depth));
        }
        out.insert(*id, (kind, size));
    }
    Ok(out)
}

/// The size of the object a delta entry (its data up to `next`) makes: the second of the two sizes that begin a
/// delta, the base's and the result's, from the first bytes inflated.
fn delta_result_size(bundle: &Bundle, entry: &gix::odb::pack::data::Entry, next: u64) -> Option<u64> {
    let data = bundle.pack.entry_slice(entry.data_offset..next)?;
    let mut head = [0u8; 20];
    let mut inflate = flate2::Decompress::new(true);
    let _ = inflate.decompress(data, &mut head, flate2::FlushDecompress::None);
    let head = &head[..usize::try_from(inflate.total_out()).ok()?.min(head.len())];
    let size = |bytes: &[u8]| -> Option<(u64, usize)> {
        let mut value = 0u64;
        for (at, byte) in bytes.iter().enumerate().take(10) {
            value |= u64::from(byte & 0x7f) << (7 * at);
            if byte & 0x80 == 0 {
                return Some((value, at + 1));
            }
        }
        None
    };
    let (_, used) = size(head)?;
    size(&head[used..]).map(|(result, _)| result)
}

impl Quarantine<'_> {
    /// The ids of the objects the pack holds.
    pub(crate) fn ids(&self) -> Vec<ObjectId> {
        self.bundle
            .as_ref()
            .map(|bundle| bundle.index.iter().map(|entry| entry.oid).collect())
            .unwrap_or_default()
    }

    /// The bytes of the objects the push brought, as each is inflated (not the bases a thin pack was completed with):
    /// what a push for review counts toward its caps beside [`Quarantine::pack_bytes`].
    pub(crate) fn inflated_bytes(&self) -> u64 {
        self.kinds
            .iter()
            .filter(|(id, _)| !self.bases.contains(*id))
            .map(|(_, (_, size))| *size)
            .fold(0u64, u64::saturating_add)
    }

    /// The size of the pack file in quarantine, in bytes: what the push adds to a `local` repository, and close to
    /// what it adds to a `db` one. 0 for a pack of no objects.
    pub(crate) fn pack_bytes(&self) -> u64 {
        self.files
            .as_ref()
            .and_then(|(data, _)| std::fs::metadata(data).ok())
            .map_or(0, |meta| meta.len())
    }

    fn find_in_pack(&self, id: &ObjectId) -> Result<Option<(Kind, Vec<u8>)>, Error> {
        let Some(bundle) = &self.bundle else {
            return Ok(None);
        };
        if bundle.index.lookup(id).is_none() {
            return Ok(None);
        }
        let mut buf = Vec::new();
        let mut cache = moqui_lib::sync::lock(&self.cache);
        let (inflate, decoded) = &mut *cache;
        let found = bundle
            .find(id, &mut buf, inflate, decoded)
            .map_err(|err| pack_error(&format!("reading {id} from the pushed pack"), err))?;
        Ok(found.map(|(data, _)| (data.kind, data.data.to_vec())))
    }

    /// Check that the pushed objects are whole: each parses as its kind, and every object one refers to (a commit's
    /// tree and parents, a tree's entries, a tag's target) is in the pack or the repository. A parent that is in
    /// `shallow` (the pushing client is a shallow clone) may be missing; it is still one the push builds on
    /// ([`Quarantine::linked`]), as a client says what is shallow. Submodule entries are passed over. An object
    /// the thin pack was completed with is the repository's, not the push's.
    pub(crate) fn check_closure(&self, shallow: &HashSet<ObjectId>) -> Result<(), Error> {
        let ids = self.ids();
        let in_pack: HashSet<ObjectId> = ids.iter().filter(|id| !self.bases.contains(*id)).copied().collect();
        let mut outside: HashSet<ObjectId> = HashSet::new();
        let mut linked: HashSet<ObjectId> = HashSet::new();
        let need = |id: ObjectId, outside: &mut HashSet<ObjectId>| {
            if !in_pack.contains(&id) {
                outside.insert(id);
            }
        };
        for id in &ids {
            if self.bases.contains(id) || self.kinds.get(id).map(|(kind, _)| *kind) == Some(Kind::Blob) {
                continue;
            }
            let (kind, data) = self
                .find_in_pack(id)?
                .ok_or_else(|| Error::new(format!("object {id} is listed in the pushed pack but cannot be read")))?;
            match kind {
                Kind::Commit => {
                    let commit = gix::objs::CommitRef::from_bytes(&data, ops::HASH)
                        .map_err(|err| pack_error(&format!("pushed commit {id} is malformed"), err))?;
                    need(commit.tree(), &mut outside);
                    for parent in commit.parents() {
                        if !shallow.contains(&parent) {
                            need(parent, &mut outside);
                        }
                        if !in_pack.contains(&parent) {
                            linked.insert(parent);
                        }
                    }
                }
                Kind::Tree => {
                    let tree = gix::objs::TreeRef::from_bytes(&data, ops::HASH)
                        .map_err(|err| pack_error(&format!("pushed tree {id} is malformed"), err))?;
                    for entry in tree.entries {
                        if !entry.mode.is_commit() {
                            need(entry.oid.to_owned(), &mut outside);
                        }
                    }
                }
                Kind::Tag => {
                    let tag = gix::objs::TagRef::from_bytes(&data, ops::HASH)
                        .map_err(|err| pack_error(&format!("pushed tag {id} is malformed"), err))?;
                    need(tag.target(), &mut outside);
                    if !in_pack.contains(&tag.target()) {
                        linked.insert(tag.target());
                    }
                }
                Kind::Blob => {}
            }
        }
        let outside: Vec<ObjectId> = outside.into_iter().collect();
        for chunk in outside.chunks(500) {
            let present = self.base.contains_many(chunk)?;
            if let Some(missing) = chunk.iter().find(|id| !present.contains(*id)) {
                return Err(Error::new(format!(
                    "{MISSING_OBJECT}{missing}, which a pushed object refers to"
                )));
            }
        }
        *moqui_lib::sync::lock(&self.referenced) = outside;
        *moqui_lib::sync::lock(&self.linked) = linked.into_iter().collect();
        Ok(())
    }

    /// Have the malware scanner look at each file the pack brings, when one is set ([`super::scan`]); `place` says where
    /// they were to go.
    ///
    /// # Errors
    ///
    /// What the sender is told of the first file refused; none of the pack is to be accepted then.
    pub(crate) fn scan(&self, place: &str) -> Result<(), Error> {
        if !moqui_core::resource::malware::is_on() {
            return Ok(());
        }
        let brought: Vec<ObjectId> = self
            .kinds
            .keys()
            .filter(|id| !self.bases.contains(*id))
            .copied()
            .collect();
        super::scan::scan_files(&brought, &|id| self.find_in_pack(id), place)
    }

    /// The objects outside the pack that a pushed commit names as a parent or a pushed tag as its target, as
    /// [`Quarantine::check_closure`] found them.
    pub(crate) fn linked(&self) -> Vec<ObjectId> {
        moqui_lib::sync::lock(&self.linked).clone()
    }

    /// Whether the push itself brought the object (not one its thin pack was completed with).
    pub(crate) fn holds(&self, id: &ObjectId) -> bool {
        !self.bases.contains(id)
            && self
                .bundle
                .as_ref()
                .is_some_and(|bundle| bundle.index.lookup(id).is_some())
    }

    /// Every object of the repository the push names and did not bring: what its objects refer to outside the
    /// pack, as [`Quarantine::check_closure`] found them, and the bases its thin pack was completed with.
    pub(crate) fn named(&self) -> Vec<ObjectId> {
        let mut named: HashSet<ObjectId> = moqui_lib::sync::lock(&self.referenced).iter().copied().collect();
        named.extend(self.bases.iter().copied());
        named.into_iter().collect()
    }

    /// Move the pushed objects into the repository: the pack files into its `objects/pack` on disk, or each object
    /// into the store otherwise. How many objects.
    pub(crate) fn accept(&mut self) -> Result<usize, Error> {
        let ids = self.ids();
        let Some((data, index)) = self.files.clone() else {
            return Ok(0);
        };
        if let Some(repository) = self.base.disk_path() {
            self.base.still_there()?;
            let pack_dir = repository.join("objects").join("pack");
            std::fs::create_dir_all(&pack_dir)
                .map_err(|err| pack_error(&format!("cannot create {}", pack_dir.display()), err))?;
            // the pack before its index: a reader finds a pack by its index
            for file in [&data, &index] {
                let name = file
                    .file_name()
                    .ok_or_else(|| Error::new(format!("pushed pack file {} has no name", file.display())))?;
                let target = pack_dir.join(name);
                if target.exists() {
                    // it may have come moments ago, with a push that ended before it was forced
                    crate::durable::file(&target)?;
                    continue;
                }
                crate::durable::take(file, &target)?;
            }
            // before a ref names what is in it
            crate::durable::names(&pack_dir)?;
            return Ok(ids.len());
        }
        let referenced = std::mem::take(&mut *moqui_lib::sync::lock(&self.referenced));
        self.base.freshen(&referenced)?;
        self.store_entries()?;
        Ok(ids.len())
    }

    /// Store the pushed objects as the pack has them, in its order (a delta's base is before it): a whole object's
    /// compressed entry as it is, a delta as a delta against its base, unless it is a commit or tag, its object is
    /// large or its chain deep (stored whole then). Objects the repository has already are freshened.
    fn store_entries(&self) -> Result<(), Error> {
        let Some(bundle) = &self.bundle else {
            return Ok(());
        };
        let (max_depth, max_size) = delta_limits();
        let mut entries: Vec<(u64, ObjectId)> = bundle
            .index
            .iter()
            .map(|entry| (entry.pack_offset, entry.oid))
            .collect();
        entries.sort_unstable_by_key(|(offset, _)| *offset);
        let by_offset: HashMap<u64, ObjectId> = entries.iter().map(|(offset, id)| (*offset, *id)).collect();
        let ids: Vec<ObjectId> = entries.iter().map(|(_, id)| *id).collect();
        let existing = self.base.meta_many(&ids)?;
        self.base.freshen(&existing.keys().copied().collect::<Vec<_>>())?;
        // how deep each stored object's delta chain is
        let mut depths: HashMap<ObjectId, u32> = existing.iter().map(|(id, meta)| (*id, meta.depth)).collect();
        let end = bundle.pack.pack_end() as u64;
        let mut at = 0;
        let mut objects = std::iter::from_fn(|| {
            while at < entries.len() {
                let (offset, id) = entries[at];
                let next = entries.get(at + 1).map_or(end, |(offset, _)| *offset);
                at += 1;
                if existing.contains_key(&id) {
                    continue;
                }
                return Some(self.incoming(bundle, offset, next, id, &by_offset, &mut depths, max_depth, max_size));
            }
            None
        });
        self.base.store_objects(&mut objects)?;
        Ok(())
    }

    /// The pushed object `id` whose entry is at `offset` (up to `next`), to store.
    #[allow(clippy::too_many_arguments)]
    fn incoming<'b>(
        &self,
        bundle: &'b Bundle,
        offset: u64,
        next: u64,
        id: ObjectId,
        by_offset: &HashMap<u64, ObjectId>,
        depths: &mut HashMap<ObjectId, u32>,
        max_depth: u32,
        max_size: u64,
    ) -> Result<Incoming<'b>, Error> {
        let read_error = |err: &dyn std::fmt::Display| pack_error(&format!("reading {id} from the pushed pack"), err);
        let entry = bundle.pack.entry(offset).map_err(|err| read_error(&err))?;
        let data = bundle
            .pack
            .entry_slice(entry.data_offset..next)
            .ok_or_else(|| Error::new(format!("the entry of {id} is outside the pushed pack")))?;
        let base = match entry.header {
            Header::Commit | Header::Tree | Header::Blob | Header::Tag => {
                depths.insert(id, 0);
                return Ok(Incoming::Zlib {
                    id,
                    kind: entry.header.as_kind().unwrap_or(Kind::Blob),
                    size: entry.decompressed_size,
                    data: std::borrow::Cow::Borrowed(data),
                });
            }
            Header::OfsDelta { base_distance } => offset
                .checked_sub(base_distance)
                .and_then(|base| by_offset.get(&base))
                .copied(),
            Header::RefDelta { base_id } => Some(base_id),
        };
        let delta_size = entry.decompressed_size;
        // read once for the pack, by offset ([`read_entries`])
        let (kind, object_size) = *self
            .kinds
            .get(&id)
            .ok_or_else(|| Error::new(format!("object {id} of the pushed pack was not read")))?;
        let depth = base.and_then(|base| depths.get(&base)).map(|depth| depth + 1);
        let keep = matches!(kind, Kind::Tree | Kind::Blob)
            && object_size <= max_size
            && depth.is_some_and(|depth| depth <= max_depth);
        match (keep, base, depth) {
            (true, Some(base), Some(depth)) => {
                depths.insert(id, depth);
                Ok(Incoming::Delta {
                    id,
                    kind,
                    size: object_size,
                    base,
                    depth,
                    delta_size,
                    data: std::borrow::Cow::Borrowed(data),
                })
            }
            _ => {
                // a whole object; a delta whose base comes later in the pack (allowed for a REF_DELTA) too
                let (kind, data) = self
                    .find_in_pack(&id)?
                    .ok_or_else(|| Error::new(format!("object {id} of the pushed pack cannot be read")))?;
                depths.insert(id, 0);
                Ok(Incoming::Content { kind, data })
            }
        }
    }
}

/// The repository with the quarantined objects over it: what pre-receive rules and checks read before a push is
/// accepted. Read only.
impl GitStore for Quarantine<'_> {
    fn find(&self, id: &ObjectId) -> Result<Option<(Kind, Vec<u8>)>, Error> {
        match self.find_in_pack(id)? {
            Some(found) => Ok(Some(found)),
            None => self.base.find(id),
        }
    }

    fn is_shallow(&self, id: &ObjectId) -> Result<bool, Error> {
        self.base.is_shallow(id)
    }

    fn shallow_commits(&self) -> Result<Vec<ObjectId>, Error> {
        self.base.shallow_commits()
    }

    fn object_size(&self, id: &ObjectId) -> Result<Option<u64>, Error> {
        match self.find_in_pack(id)? {
            Some((_, data)) => Ok(Some(data.len() as u64)),
            None => self.base.object_size(id),
        }
    }

    fn contains_many(&self, ids: &[ObjectId]) -> Result<HashSet<ObjectId>, Error> {
        let bundle = self.bundle.as_ref();
        let (here, rest): (Vec<ObjectId>, Vec<ObjectId>) = ids
            .iter()
            .partition(|id| bundle.is_some_and(|bundle| bundle.index.lookup(*id).is_some()));
        let mut found: HashSet<ObjectId> = here.into_iter().collect();
        found.extend(self.base.contains_many(&rest)?);
        Ok(found)
    }

    fn find_prefix(&self, prefix: &str, limit: usize) -> Result<Vec<ObjectId>, Error> {
        self.base.find_prefix(prefix, limit)
    }

    fn write(&self, _kind: Kind, _data: &[u8]) -> Result<ObjectId, Error> {
        Err(Error::new("a push's quarantine is read only"))
    }

    fn read_ref(&self, name: &str) -> Result<Option<ObjectId>, Error> {
        self.base.read_ref(name)
    }

    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, ObjectId)>, Error> {
        self.base.list_refs(prefix)
    }

    fn update_refs(&self, _edits: &[RefEdit], _atomic: bool) -> Result<Vec<RefOutcome>, Error> {
        Err(Error::new("a push's quarantine is read only"))
    }
}

#[cfg(test)]
#[path = "pack_in_tests.rs"]
mod tests;
