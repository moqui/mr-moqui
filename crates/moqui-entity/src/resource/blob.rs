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

//! Large content in the database: a `moqui.resource.ContentBlob` per content, by its SHA-256 (so the same bytes are
//! stored once), its bytes `ContentBlobChunk` rows of `resource-facade` `blob-chunk-size` (1 MiB). Git LFS objects (but
//! for those a repository on disk keeps in its directory), the large objects of `db` git repositories and the binary
//! files of `dbresource://` are blobs; a row refers to one by its `blobId`.
//! No Java counterpart. Guide: `docs/interfaces/Git-Hosting.md`, Storage.
//!
//! A blob is written as a stream, each chunk in a transaction of its own (so a large file is not one transaction),
//! under an upload's own `storageKey` (`ContentBlobUpload`): inserting the `ContentBlob` row publishes it. Two
//! uploads of the same bytes at once, or of bytes already stored, end with one blob: the later one drops its chunks.
//! An upload a crash cut short is cleaned up by `gc#ContentBlobs`, which also deletes the blobs no row refers to (by a
//! relationship to `ContentBlob`; one whose `storageKind` is `disk` does not) and that were not written or referenced
//! again since its cutoff.
//!
//! A file that arrives in parts ([`BlobStore::append`]) is chunks under a key of its own too, which its owner's row names
//! (`moqui.resource.ResourceUpload`, `moqui_core::resource::upload`) and takes away; [`BlobStore::publish`] makes them the
//! blob. Its hash goes on from one part to the next ([`RunningHash`]), on whichever server the part comes to.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;

use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, to_plain_string, Value};
use sha2::digest::common::hazmat::{SerializableState, SerializedState};
use sha2::{Digest, Sha256};

use super::source::ByteSource;
use crate::entity::{Condition, EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;

pub const CONTENT_BLOB: &str = "moqui.resource.ContentBlob";
pub const CONTENT_BLOB_CHUNK: &str = "moqui.resource.ContentBlobChunk";
pub const CONTENT_BLOB_UPLOAD: &str = "moqui.resource.ContentBlobUpload";

/// The field of a row that names content by its SHA-256, and says where the content is.
const STORAGE_KIND: &str = "storageKind";

/// Its value where the content is a file on disk, and no blob (`moqui.resource.GitLfsObject`).
const ELSEWHERE: &str = "disk";

/// Whether the content of a blob, whose rows all say that it is elsewhere, is whole in each of those places: asked before
/// the blob goes ([`BlobStore::collect_with`]).
pub type IsElsewhere = dyn Fn(&BlobInfo) -> bool + Send + Sync;

/// A blob referenced again is freshened when its stamp is older than this.
const FRESHEN_AFTER_MILLIS: i64 = 60 * 60 * 1000;

/// An upload with no chunk written for this long is abandoned.
const ABANDONED_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// What [`BlobStore::collect`] deleted, or would delete in a dry run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlobGc {
    /// Blobs no row refers to.
    pub blobs: u64,
    /// The bytes of those blobs.
    pub bytes: u64,
    /// Abandoned uploads cleaned up.
    pub uploads: u64,
}

/// A stored blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobInfo {
    /// The SHA-256 of the content, in lowercase hex.
    pub id: String,
    pub size: u64,
    storage_key: String,
    chunk_size: u64,
}

/// What an upload must turn out to be.
#[derive(Clone, Debug, Default)]
pub struct Expected {
    /// The SHA-256 in hex.
    pub id: Option<String>,
    pub size: Option<u64>,
}

/// The blob store of an entity facade.
#[derive(Clone)]
pub struct BlobStore {
    entity: EntityFacade,
    chunk_size: usize,
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

fn stamp(millis: i64) -> Value {
    basic_convert(&Value::I64(millis), "Timestamp").value
}

fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        value => Some(to_plain_string(value)).filter(|text| !text.is_empty()),
    }
}

fn long(value: Option<&Value>) -> Option<i64> {
    match basic_convert(value?, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

fn i64_of(value: u64) -> Value {
    Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

/// Whether `id` is a SHA-256 in lowercase hex.
pub fn is_blob_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The SHA-256 of `data` in hex: the id it is stored by.
pub fn blob_id(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The SHA-256 of content that arrives in parts, which a row keeps between them.
#[derive(Clone, Default)]
pub struct RunningHash(Sha256);

impl RunningHash {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// What [`Self::parse`] reads.
    pub fn to_text(&self) -> String {
        hex(&self.0.serialize())
    }

    /// The hash as it was kept; none when the text is not one.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes: Option<Vec<u8>> = (0..text.len() / 2)
            .map(|at| u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok())
            .collect();
        let state = SerializedState::<Sha256>::try_from(bytes?.as_slice()).ok()?;
        Sha256::deserialize(&state).ok().map(Self)
    }

    /// The id a blob of the content has.
    pub fn id(&self) -> String {
        hex(&self.0.clone().finalize())
    }
}

/// A new key for the chunks of an upload.
pub fn new_storage_key() -> Result<String, Error> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|err| Error::new(format!("could not read random bytes: {err}")))?;
    Ok(hex(&random))
}

/// The chunks under an upload's key, of which `size` bytes count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts {
    pub key: String,
    pub size: u64,
    pub chunk_size: u64,
}

/// Authorization off for the store's own rows: the caller checked access to what refers to them.
fn guard() -> Option<crate::hooks::Guard> {
    (crate::hooks::get().disable_authz)()
}

impl Parts {
    /// The chunks as the blob they may become.
    fn info(&self) -> BlobInfo {
        BlobInfo {
            id: String::new(),
            size: self.size,
            storage_key: self.key.clone(),
            chunk_size: self.chunk_size.max(1),
        }
    }
}

impl BlobStore {
    pub fn new(entity: EntityFacade) -> Self {
        let chunk_size = crate::hooks::resource_setting("blob-chunk-size")
            .parse::<usize>()
            .ok()
            .filter(|size| *size >= 4096)
            .unwrap_or(1024 * 1024);
        Self { entity, chunk_size }
    }

    /// In a transaction of its own, whatever the caller's.
    fn own_tx<T>(&self, body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        self.entity
            .transactions_for(CONTENT_BLOB)?
            .run(TransactionAttribute::ForceNew, None, body)
    }

    fn info_of(row: &EntityValue) -> Option<BlobInfo> {
        Some(BlobInfo {
            id: text(row.get("blobId"))?,
            size: u64::try_from(long(row.get("blobSize"))?).ok()?,
            storage_key: text(row.get("storageKey"))?,
            chunk_size: u64::try_from(long(row.get("chunkSize")).unwrap_or(1))
                .unwrap_or(1)
                .max(1),
        })
    }

    /// The blob `id`, when it is stored.
    pub fn stat(&self, id: &str) -> Result<Option<BlobInfo>, Error> {
        let _guard = guard();
        if !is_blob_id(id) {
            return Ok(None);
        }
        Ok(self
            .entity
            .find(CONTENT_BLOB)?
            .eq("blobId", Value::string(id))
            .one()?
            .as_ref()
            .and_then(Self::info_of))
    }

    /// Note that `id` is referenced again, so a collection running now keeps it. False when it is not stored.
    pub fn freshen(&self, id: &str) -> Result<bool, Error> {
        let _guard = guard();
        let Some(row) = self.entity.find(CONTENT_BLOB)?.eq("blobId", Value::string(id)).one()? else {
            return Ok(false);
        };
        let old = basic_convert(row.get("lastUpdatedStamp").unwrap_or(&Value::Null), "Long").value;
        if matches!(old, Value::I64(old) if old >= now_millis() - FRESHEN_AFTER_MILLIS) {
            return Ok(true);
        }
        Ok(self.set_stamp(id, now_millis())? > 0)
    }

    /// Set the stamp of the blob `id` (an entity update of the stamp alone writes nothing, as in Java).
    fn set_stamp(&self, id: &str, millis: i64) -> Result<u64, Error> {
        let condition = Condition::equals("blobId", Value::string(id));
        let statement = self.entity.with_entity(CONTENT_BLOB, |definition, dialect, _| {
            moqui_db::sql::update(definition, dialect, &["lastUpdatedStamp"], Some(&condition))
        })?;
        let mut params = vec![stamp(millis)];
        params.extend(statement.params);
        let tx = self.entity.transactions_for(CONTENT_BLOB)?;
        self.own_tx(|| crate::entity::exec::execute_tx(&tx, &statement.sql, &params))
    }

    /// Start an upload of a blob.
    pub fn begin(&self) -> Result<BlobWriter, Error> {
        let _guard = guard();
        let key = new_storage_key()?;
        self.own_tx(|| {
            let mut row = EntityValue::make(&self.entity, CONTENT_BLOB_UPLOAD)?;
            row.set("storageKey", Value::string(&key));
            row.set("status", Value::string("open"));
            row.set("startedDate", stamp(now_millis()));
            row.set("lastActivityDate", stamp(now_millis()));
            if let Some(user) = (crate::hooks::get().user_id)() {
                row.set("userId", Value::string(user));
            }
            row.create(&self.entity)
        })?;
        Ok(BlobWriter {
            store: self.clone(),
            key,
            hasher: Sha256::new(),
            pending: Vec::with_capacity(self.chunk_size),
            seq: 0,
            received: 0,
            max: u64::MAX,
            done: false,
        })
    }

    /// Store what `input` gives, at most `max` bytes, checked against `expected`.
    pub fn put(&self, input: &mut dyn Read, expected: &Expected, max: u64) -> Result<BlobInfo, Error> {
        let mut writer = self.begin()?;
        writer.max = max;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let count = input
                .read(&mut buf)
                .map_err(|err| Error::new(format!("reading the content of a blob: {err}")))?;
            if count == 0 {
                break;
            }
            writer.write(&buf[..count])?;
        }
        writer.finish(expected)
    }

    pub fn put_bytes(&self, data: &[u8]) -> Result<BlobInfo, Error> {
        self.put(&mut &data[..], &Expected::default(), u64::MAX)
    }

    /// The content of a stored blob, read a chunk at a time.
    pub fn source(&self, info: &BlobInfo) -> Arc<dyn ByteSource> {
        Arc::new(BlobSource {
            store: self.clone(),
            info: info.clone(),
        })
    }

    /// The chunks `first..=last` of a blob, in order.
    fn chunks(&self, info: &BlobInfo, first: u64, last: u64) -> Result<Vec<Vec<u8>>, Error> {
        let _guard = guard();
        let seqs: Vec<Value> = (first..=last).map(i64_of).collect();
        let rows = self
            .entity
            .find(CONTENT_BLOB_CHUNK)?
            .eq("storageKey", Value::string(&info.storage_key))
            .condition(Condition::is_in("chunkSeq", seqs))
            .list()?;
        let mut by_seq: HashMap<u64, Vec<u8>> = HashMap::new();
        for row in rows.iter() {
            let seq = u64::try_from(long(row.get("chunkSeq")).unwrap_or(-1)).unwrap_or(u64::MAX);
            let data = match basic_convert(row.get("chunkData").unwrap_or(&Value::Null), "Blob").value {
                Value::Bytes(bytes) => bytes,
                _ => Vec::new(),
            };
            by_seq.insert(seq, data);
        }
        (first..=last)
            .map(|seq| {
                by_seq
                    .remove(&seq)
                    .ok_or_else(|| Error::new(format!("chunk {seq} of blob {} is missing", info.id)))
            })
            .collect()
    }

    /// Up to `max` bytes of a blob from `offset`.
    pub fn read_range(&self, info: &BlobInfo, offset: u64, max: usize) -> Result<Vec<u8>, Error> {
        if offset >= info.size || max == 0 {
            return Ok(Vec::new());
        }
        let end = info.size.min(offset.saturating_add(max as u64));
        let first = offset / info.chunk_size;
        let last = (end - 1) / info.chunk_size;
        let mut out = Vec::with_capacity(usize::try_from(end - offset).unwrap_or(0));
        // a few chunks per query
        let mut seq = first;
        while seq <= last {
            let to = last.min(seq + 7);
            for (index, chunk) in self.chunks(info, seq, to)?.into_iter().enumerate() {
                let chunk_start = (seq + index as u64) * info.chunk_size;
                let from = usize::try_from(offset.saturating_sub(chunk_start))
                    .unwrap_or(0)
                    .min(chunk.len());
                let until = usize::try_from(end - chunk_start)
                    .unwrap_or(usize::MAX)
                    .min(chunk.len());
                out.extend_from_slice(&chunk[from..until.max(from)]);
            }
            seq = to + 1;
        }
        Ok(out)
    }

    /// All of a blob, for one small enough to hold.
    pub fn read(&self, id: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(info) = self.stat(id)? else {
            return Ok(None);
        };
        let size = usize::try_from(info.size).map_err(|_| Error::new("a blob too large for memory"))?;
        let data = self.read_range(&info, 0, size)?;
        if data.len() != size {
            return Err(Error::new(format!("blob {id} has {} of its {size} bytes", data.len())));
        }
        Ok(Some(data))
    }

    /// The size of the chunks of a new blob.
    pub fn chunk_size(&self) -> u64 {
        self.chunk_size as u64
    }

    /// Add what `input` has from `from` on to the chunks of `parts`, in the transaction that is there, holding one chunk at a
    /// time. The caller keeps others from the same key and adds the bytes to the size it keeps.
    pub fn append(
        &self,
        parts: &Parts,
        input: &dyn ByteSource,
        from: u64,
        hash: &mut RunningHash,
    ) -> Result<(), Error> {
        let _guard = guard();
        let whole = usize::try_from(parts.chunk_size.max(1)).unwrap_or(1);
        let mut seq = parts.size / parts.chunk_size.max(1);
        let held = usize::try_from(parts.size % parts.chunk_size.max(1)).unwrap_or(0);
        let mut chunk = Vec::with_capacity(whole);
        if held > 0 {
            chunk = self.chunks(&parts.info(), seq, seq)?.pop().unwrap_or_default();
            if chunk.len() < held {
                return Err(Error::new(format!("chunk {seq} of upload {} is cut short", parts.key)));
            }
            chunk.truncate(held);
        }
        let mut is_there = held > 0;
        let mut at = from;
        while at < input.len() {
            let window = input.read_at(at, whole - chunk.len())?;
            if window.is_empty() {
                return Err(Error::new(format!("a part ended at {at} of {} bytes", input.len())));
            }
            hash.update(&window);
            at += window.len() as u64;
            chunk.extend_from_slice(&window);
            if chunk.len() < whole && at < input.len() {
                continue;
            }
            let mut row = EntityValue::make(&self.entity, CONTENT_BLOB_CHUNK)?;
            row.set("storageKey", Value::string(&parts.key));
            row.set("chunkSeq", i64_of(seq));
            row.set("chunkData", Value::Bytes(std::mem::take(&mut chunk)));
            if is_there {
                row.update(&self.entity)?;
            } else {
                row.create(&self.entity)?;
            }
            is_there = false;
            seq += 1;
        }
        Ok(())
    }

    /// The content of `parts`, read a chunk at a time.
    pub fn parts_source(&self, parts: &Parts) -> Arc<dyn ByteSource> {
        self.source(&parts.info())
    }

    /// Make `parts`, all of them, the blob of the content whose SHA-256 is `id`, and have `owner` note it in the same
    /// transaction: from then on the chunks are the blob's. Content that is stored already is that blob, and the chunks go.
    pub fn publish(
        &self,
        parts: &Parts,
        id: &str,
        owner: &dyn Fn(&BlobInfo) -> Result<(), Error>,
    ) -> Result<BlobInfo, Error> {
        let _guard = guard();
        let take = |existing: BlobInfo| -> Result<BlobInfo, Error> {
            self.own_tx(|| owner(&existing))?;
            if let Err(err) = self.delete_chunks(&parts.key) {
                tracing::warn!("the chunks of upload {} were not deleted: {}", parts.key, err.message());
            }
            Ok(existing)
        };
        // a collection may have removed an old blob since it was looked for: only one that was freshened counts
        if let Some(existing) = if self.freshen(id)? { self.stat(id)? } else { None } {
            return take(existing);
        }
        let info = BlobInfo {
            id: id.to_string(),
            ..parts.info()
        };
        let published = self.own_tx(|| {
            let mut row = EntityValue::make(&self.entity, CONTENT_BLOB)?;
            row.set("blobId", Value::string(id));
            row.set("blobSize", i64_of(parts.size));
            row.set("storageKind", Value::string("db"));
            row.set("storageKey", Value::string(&parts.key));
            row.set("chunkSize", i64_of(parts.chunk_size));
            row.set("chunkCount", i64_of(parts.size.div_ceil(parts.chunk_size.max(1))));
            row.set("createdDate", stamp(now_millis()));
            row.create(&self.entity)?;
            owner(&info)
        });
        match published {
            Ok(()) => Ok(info),
            // another upload of the same content published first
            Err(err) => match self.stat(id)? {
                Some(existing) if existing.storage_key != parts.key => take(existing),
                Some(ours) => Ok(ours),
                None => Err(err),
            },
        }
    }

    /// Delete the chunks of `key`, whose owner keeps the key no more.
    pub fn delete_chunks(&self, key: &str) -> Result<(), Error> {
        crate::entity::fence::check_write(CONTENT_BLOB_CHUNK, "delete")?;
        let _guard = guard();
        let condition = Condition::equals("storageKey", Value::string(key));
        let statement = self.entity.with_entity(CONTENT_BLOB_CHUNK, |definition, dialect, _| {
            moqui_db::sql::delete(definition, dialect, Some(&condition))
        })?;
        let tx = self.entity.transactions_for(CONTENT_BLOB_CHUNK)?;
        self.own_tx(|| {
            crate::entity::exec::execute_tx(&tx, &statement.sql, &statement.params)?;
            Ok(())
        })
    }

    fn delete_upload(&self, key: &str) -> Result<(), Error> {
        let _guard = guard();
        self.own_tx(|| {
            self.entity
                .find(CONTENT_BLOB_UPLOAD)?
                .eq("storageKey", Value::string(key))
                .delete_all()?;
            Ok(())
        })
    }

    /// The fields that refer to a blob: every relationship of an entity to `ContentBlob`, and whether the entity has a
    /// `storageKind`, where a row that says `disk` ([`ELSEWHERE`]) names content that is no blob.
    fn references(&self) -> Vec<(String, String, bool)> {
        self.entity.with_model(|model| {
            let mut found = Vec::new();
            for entity in model.entities() {
                for relationship in &entity.relationships {
                    if relationship.related_entity_name == CONTENT_BLOB || relationship.related == CONTENT_BLOB {
                        if let Some((field, _)) = relationship.key_pairs.first() {
                            let kinds = entity.fields.iter().any(|field| field.name == STORAGE_KIND);
                            found.push((entity.full_name.clone(), field.clone(), kinds));
                        }
                    }
                }
            }
            found
        })
    }

    /// `gc#ContentBlobs`: delete the blobs no row refers to that were not written or referenced since `cutoff`
    /// (milliseconds), and the chunks of uploads abandoned for a day. A blob whose rows say that the content is elsewhere
    /// now ([`ELSEWHERE`]) stays: [`BlobStore::collect_with`] asks who has it there.
    pub fn collect(&self, cutoff: i64, dry_run: bool) -> Result<BlobGc, Error> {
        self.collect_with(cutoff, dry_run, None)
    }

    /// [`BlobStore::collect`], with who answers for the content that rows say is elsewhere: such a blob may be the only
    /// good copy there is, so it goes only when `is_there` has read each of the others. A dry run counts it unread.
    pub fn collect_with(
        &self,
        cutoff: i64,
        dry_run: bool,
        is_there: Option<&(dyn Fn(&BlobInfo) -> bool + Send + Sync)>,
    ) -> Result<BlobGc, Error> {
        if !dry_run {
            crate::entity::fence::check_write(CONTENT_BLOB, "delete")?;
        }
        let _guard = guard();
        let references = self.references();
        let mut gc = BlobGc::default();
        let mut after: Option<String> = None;
        loop {
            let mut find = self
                .entity
                .find(CONTENT_BLOB)?
                .condition(Condition::less("lastUpdatedStamp", stamp(cutoff)))
                .order_by("blobId", false)
                .limit(500);
            if let Some(after) = &after {
                find = find.condition(Condition::greater("blobId", Value::string(after)));
            }
            let page = find.list()?;
            if page.is_empty() {
                break;
            }
            let infos: Vec<BlobInfo> = page.iter().filter_map(Self::info_of).collect();
            after = infos.last().map(|info| info.id.clone());
            let ids: Vec<Value> = infos.iter().map(|info| Value::string(&info.id)).collect();
            let mut used: HashSet<String> = HashSet::new();
            let mut elsewhere: HashSet<String> = HashSet::new();
            for (entity, field, kinds) in &references {
                if !self.entity.table_ready(entity) {
                    continue;
                }
                let mut find = self
                    .entity
                    .find(entity)?
                    .condition(Condition::is_in(field.as_str(), ids.clone()))
                    .select_field(field);
                if *kinds {
                    find = find.select_field(STORAGE_KIND);
                }
                for row in find.list()?.iter() {
                    if *kinds && text(row.get(STORAGE_KIND)).as_deref() == Some(ELSEWHERE) {
                        elsewhere.extend(text(row.get(field)));
                        continue;
                    }
                    used.extend(text(row.get(field)));
                }
            }
            for info in infos.into_iter().filter(|info| !used.contains(&info.id)) {
                if elsewhere.contains(&info.id) && !is_there.is_some_and(|is_there| dry_run || is_there(&info)) {
                    continue;
                }
                if dry_run {
                    gc.blobs += 1;
                    gc.bytes += info.size;
                    continue;
                }
                // the row first, only while it is still old (a reference made meanwhile freshened it); then its
                // chunks
                let condition = Condition::and(vec![
                    Condition::equals("blobId", Value::string(&info.id)),
                    Condition::less("lastUpdatedStamp", stamp(cutoff)),
                ]);
                let statement = self.entity.with_entity(CONTENT_BLOB, |definition, dialect, _| {
                    moqui_db::sql::delete(definition, dialect, Some(&condition))
                })?;
                let tx = self.entity.transactions_for(CONTENT_BLOB)?;
                let gone = self.own_tx(|| crate::entity::exec::execute_tx(&tx, &statement.sql, &statement.params));
                match gone {
                    Ok(1) => {
                        self.delete_chunks(&info.storage_key)?;
                        gc.blobs += 1;
                        gc.bytes += info.size;
                    }
                    Ok(_) => {}
                    // a row that refers to it now (a foreign key) keeps it
                    Err(err) => tracing::warn!("blob {} was not deleted: {}", info.id, err.message()),
                }
            }
        }
        let abandoned = self
            .entity
            .find(CONTENT_BLOB_UPLOAD)?
            .condition(Condition::less(
                "lastActivityDate",
                stamp(now_millis() - ABANDONED_MILLIS),
            ))
            .list()?;
        for row in abandoned.iter() {
            let Some(key) = text(row.get("storageKey")) else {
                continue;
            };
            // an upload that published its blob and stopped before forgetting its row keeps its chunks
            let published = self
                .entity
                .find(CONTENT_BLOB)?
                .eq("storageKey", Value::string(&key))
                .one()?
                .is_some();
            if !dry_run {
                if !published {
                    self.delete_chunks(&key)?;
                }
                self.delete_upload(&key)?;
            }
            gc.uploads += 1;
        }
        Ok(gc)
    }
}

/// An upload of a blob in progress: [`BlobWriter::write`] the content, then [`BlobWriter::finish`]. Dropped before it
/// finishes, it deletes what it wrote.
pub struct BlobWriter {
    store: BlobStore,
    key: String,
    hasher: Sha256,
    pending: Vec<u8>,
    seq: u64,
    received: u64,
    max: u64,
    done: bool,
}

impl BlobWriter {
    /// Refuse more than `max` bytes.
    pub fn limit(mut self, max: u64) -> Self {
        self.max = max;
        self
    }

    /// The bytes written so far.
    pub fn received(&self) -> u64 {
        self.received
    }

    pub fn write(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        self.received += bytes.len() as u64;
        if self.received > self.max {
            return Err(Error::new(format!(
                "the content is over the limit of {} bytes",
                self.max
            )));
        }
        self.hasher.update(bytes);
        while !bytes.is_empty() {
            let room = self.store.chunk_size - self.pending.len();
            let take = room.min(bytes.len());
            self.pending.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.pending.len() == self.store.chunk_size {
                self.flush()?;
            }
        }
        Ok(())
    }

    /// Write the chunk gathered so far, in a transaction of its own.
    fn flush(&mut self) -> Result<(), Error> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let _guard = guard();
        let data = std::mem::replace(&mut self.pending, Vec::with_capacity(self.store.chunk_size));
        let (entity, key, seq) = (&self.store.entity, &self.key, self.seq);
        let chunk_size = self.store.chunk_size as u64;
        self.store.own_tx(|| {
            let mut chunk = EntityValue::make(entity, CONTENT_BLOB_CHUNK)?;
            chunk.set("storageKey", Value::string(key));
            chunk.set("chunkSeq", i64_of(seq));
            chunk.set("chunkData", Value::Bytes(data));
            chunk.create(entity)?;
            // now and then, so a collection sees the upload is alive
            if seq % 16 == 15 {
                if let Some(mut upload) = entity
                    .find(CONTENT_BLOB_UPLOAD)?
                    .eq("storageKey", Value::string(key))
                    .one()?
                {
                    upload.set("lastActivityDate", stamp(now_millis()));
                    upload.set("receivedSize", i64_of((seq + 1) * chunk_size));
                    upload.update(entity)?;
                }
            }
            Ok(())
        })?;
        self.seq += 1;
        Ok(())
    }

    /// Publish the blob, checked against `expected`: its id and size. When the same content is stored already, that
    /// blob (freshened), and what this upload wrote is deleted.
    pub fn finish(mut self, expected: &Expected) -> Result<BlobInfo, Error> {
        self.flush()?;
        let id = hex(&std::mem::take(&mut self.hasher).finalize());
        if let Some(size) = expected.size.filter(|size| *size != self.received) {
            return Err(Error::new(format!(
                "the content is {} bytes, not {size}",
                self.received
            )));
        }
        if let Some(want) = expected.id.as_deref().filter(|want| !want.eq_ignore_ascii_case(&id)) {
            return Err(Error::new(format!("the content's SHA-256 is {id}, not {want}")));
        }
        let store = self.store.clone();
        let parts = Parts {
            key: self.key.clone(),
            size: self.received,
            chunk_size: store.chunk_size as u64,
        };
        let info = store.publish(&parts, &id, &|_| Ok(()))?;
        self.done = true;
        if let Err(err) = store.delete_upload(&self.key) {
            tracing::warn!("the upload of blob {id} was not forgotten: {}", err.message());
        }
        Ok(info)
    }

    /// Delete what this upload wrote.
    fn discard(&mut self) {
        self.done = true;
        if let Err(err) = self.store.delete_chunks(&self.key) {
            tracing::warn!("the chunks of upload {} were not deleted: {}", self.key, err.message());
        }
        if let Err(err) = self.store.delete_upload(&self.key) {
            tracing::warn!("the upload {} was not forgotten: {}", self.key, err.message());
        }
    }
}

impl std::io::Write for BlobWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        BlobWriter::write(self, buf).map_err(|err| std::io::Error::other(err.message().to_string()))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for BlobWriter {
    fn drop(&mut self) {
        if !self.done {
            self.discard();
        }
    }
}

/// A stored blob as a [`ByteSource`].
struct BlobSource {
    store: BlobStore,
    info: BlobInfo,
}

impl ByteSource for BlobSource {
    fn len(&self) -> u64 {
        self.info.size
    }

    fn tag(&self) -> Option<String> {
        // chunks that are no blob yet have no id
        (!self.info.id.is_empty()).then(|| format!("sha256-{}", self.info.id))
    }

    fn stored_blob(&self) -> Result<Option<BlobInfo>, Error> {
        if self.info.id.is_empty() || !self.store.freshen(&self.info.id)? {
            return Ok(None);
        }
        self.store.stat(&self.info.id)
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, Error> {
        self.store.read_range(&self.info, offset, max)
    }

    fn needs_context(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> BlobStore {
        let mut store = BlobStore::new(crate::testing::open());
        store.chunk_size = 4096;
        store
    }

    fn rows(store: &BlobStore, entity: &str) -> usize {
        let _guard = guard();
        store.entity.find(entity).unwrap().list().unwrap().len()
    }

    #[test]
    fn blobs_are_stored_once_in_chunks_and_read_in_ranges() {
        let store = store();
        let data: Vec<u8> = (0..20_000u32).map(|n| (n * 7 % 251) as u8).collect();
        let info = store.put_bytes(&data).unwrap();
        assert_eq!(info.id, blob_id(&data));
        assert_eq!(info.size, 20_000);
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 5, "4096-byte chunks");
        assert_eq!(
            rows(&store, CONTENT_BLOB_UPLOAD),
            0,
            "the upload is forgotten once published"
        );
        assert_eq!(store.read(&info.id).unwrap().unwrap(), data);
        for (offset, max) in [
            (0, 10),
            (4090, 20),
            (8192, 4096),
            (19_990, 100),
            (3, 19_000),
            (20_000, 5),
        ] {
            let end = (offset + max).min(data.len());
            assert_eq!(
                store.read_range(&info, offset as u64, max).unwrap(),
                data[offset.min(end)..end],
                "{offset}+{max}"
            );
        }
        let source = store.source(&info);
        assert_eq!(source.tag(), Some(format!("sha256-{}", info.id)));
        assert_eq!(super::super::source::read_all(source.as_ref()).unwrap(), data);

        // the same bytes again are the same blob; the second upload's chunks are dropped
        let again = store.put(&mut &data[..], &Expected::default(), u64::MAX).unwrap();
        assert_eq!(again, info);
        assert_eq!(rows(&store, CONTENT_BLOB), 1);
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 5);

        // empty, an exact multiple of the chunk size, and checks against what was expected
        let empty = store.put_bytes(b"").unwrap();
        assert_eq!(store.read(&empty.id).unwrap().unwrap(), b"");
        let even = vec![9u8; 8192];
        assert_eq!(store.read(&store.put_bytes(&even).unwrap().id).unwrap().unwrap(), even);
        let wrong = Expected {
            id: Some(blob_id(b"something else")),
            size: None,
        };
        assert!(store.put(&mut &b"content"[..], &wrong, u64::MAX).is_err());
        let short = Expected {
            id: None,
            size: Some(3),
        };
        assert!(store.put(&mut &b"content"[..], &short, u64::MAX).is_err());
        assert!(
            store.put(&mut &data[..], &Expected::default(), 1000).is_err(),
            "over the limit"
        );
        assert_eq!(rows(&store, CONTENT_BLOB), 3, "a failed upload publishes nothing");
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 5 + 2, "and leaves no chunks");
        assert_eq!(rows(&store, CONTENT_BLOB_UPLOAD), 0);
    }

    #[test]
    fn parts_of_any_size_become_the_blob_with_no_copy() {
        let store = store();
        let data: Vec<u8> = (0..20_000u32).map(|n| (n * 7 % 251) as u8).collect();
        // as rows keep them between the parts: the size, and the hash as a text
        let arrive = |sizes: &[usize]| {
            let mut parts = Parts {
                key: new_storage_key().unwrap(),
                size: 0,
                chunk_size: store.chunk_size(),
            };
            let mut hash = RunningHash::default().to_text();
            for size in sizes {
                let at = usize::try_from(parts.size).unwrap();
                // the part begins 10 bytes before what is held, as one sent again may
                let from = at.min(10);
                let part = super::super::source::MemorySource::new(data[at - from..at + size].to_vec());
                let mut running = RunningHash::parse(&hash).unwrap();
                store
                    .own_tx(|| store.append(&parts, &part, from as u64, &mut running))
                    .unwrap();
                parts.size += *size as u64;
                hash = running.to_text();
            }
            (parts, RunningHash::parse(&hash).unwrap().id())
        };
        let (parts, id) = arrive(&[5000, 1, 3191, 11_808]);
        assert_eq!(id, blob_id(&data));
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 5);
        let source = store.parts_source(&parts);
        assert!(source.tag().is_none() && source.stored_blob().unwrap().is_none());
        assert_eq!(super::super::source::read_all(source.as_ref()).unwrap(), data);
        let noted = std::cell::RefCell::new(String::new());
        let info = store
            .publish(&parts, &id, &|info| {
                noted.replace(info.id.clone());
                Ok(())
            })
            .unwrap();
        assert_eq!((noted.take(), info.size), (id.clone(), 20_000));
        assert_eq!(store.read(&id).unwrap().unwrap(), data);
        assert_eq!(
            rows(&store, CONTENT_BLOB_CHUNK),
            5,
            "the chunks are the blob's, not a copy"
        );
        assert_eq!(store.source(&info).stored_blob().unwrap(), Some(info.clone()));

        // the same content once more is that blob, and its own chunks go
        let (again, id) = arrive(&[20_000]);
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 10);
        assert_eq!(store.publish(&again, &id, &|_| Ok(())).unwrap(), info);
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 5);
        // an owner that does not note it publishes nothing
        let (other, _) = arrive(&[4000]);
        let refused = store.publish(&other, &blob_id(&data[..4000]), &|_| Err(Error::new("no")));
        assert!(refused.is_err());
        assert_eq!(rows(&store, CONTENT_BLOB), 1);
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 6);
        assert!(RunningHash::parse("00ff").is_none());
    }

    #[test]
    fn a_collection_deletes_blobs_nothing_refers_to() {
        let store = store();
        let kept = store.put_bytes(b"recent").unwrap();
        let old = store.put_bytes(&vec![1u8; 10_000]).unwrap();
        // old enough: stamped long ago
        store.set_stamp(&old.id, now_millis() - 30 * ABANDONED_MILLIS).unwrap();
        // an upload abandoned a day ago
        let mut abandoned = store.begin().unwrap();
        abandoned.write(&vec![2u8; 5000]).unwrap();
        abandoned.flush().unwrap();
        let key = abandoned.key.clone();
        abandoned.done = true;
        drop(abandoned);
        {
            let _guard = guard();
            let mut row = store
                .entity
                .find(CONTENT_BLOB_UPLOAD)
                .unwrap()
                .eq("storageKey", Value::string(&key))
                .one()
                .unwrap()
                .unwrap();
            row.set("lastActivityDate", stamp(now_millis() - 2 * ABANDONED_MILLIS));
            row.update(&store.entity).unwrap();
        }
        let cutoff = now_millis() - ABANDONED_MILLIS;
        let gc = BlobGc {
            blobs: 1,
            bytes: 10_000,
            uploads: 1,
        };
        assert_eq!(store.collect(cutoff, true).unwrap(), gc, "a dry run counts");
        assert_eq!(rows(&store, CONTENT_BLOB), 2);
        assert_eq!(store.collect(cutoff, false).unwrap(), gc);
        assert!(store.stat(&old.id).unwrap().is_none());
        assert!(store.stat(&kept.id).unwrap().is_some());
        assert_eq!(rows(&store, CONTENT_BLOB_CHUNK), 1, "the recent blob's chunk only");
        assert_eq!(rows(&store, CONTENT_BLOB_UPLOAD), 0);
    }
}
