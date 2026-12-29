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

//! The parts of a file that arrives in parts, `moqui.resource.ResourceUpload` (`org.moqui.resource.UploadServices`, whose
//! scripts have the rules: who may write where, how much, and what becomes of the file). Guide: `docs/data/Uploads.md`.
//!
//! **Where the parts are.** On `disk://` a hidden draft on the same disk, which a rename makes the file. For other storage
//! chunks of the content store ([`super::blob`]), which become the file's content blob: a `dbresource://` file, a Git LFS
//! object and a large object of a `db` repository refer to it. Only a git repository on the disk has them copied, into its
//! own object. A disk that takes no draft in the drive's folder has the parts in the database, and a copy at the end.
//!
//! **One part.** The upload's row is locked, so of two requests for one upload the second sees what the first left, on
//! whichever server. The part and the row's `receivedSize` are one transaction; a draft's bytes are on the disk before it. A
//! part that begins at or before what is held adds what is new in it, so one sent again changes nothing; one past it is not
//! taken. The hash of the whole goes on in the row (`hashState`), so nothing is read again for it.
//!
//! Memory: a chunk at a time, at any size of the file.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{basic_convert, is_empty, to_plain_string, Value};

use super::blob::{new_storage_key, BlobInfo, BlobStore, Parts, RunningHash};
use super::source::{ByteSource, Draft, MemorySource};
use crate::context::{conf_env, AuthzGuard, Error, ErrorKind, ExecutionContext, ResourceFacade};
use crate::entity::{EntityFacade, EntityValue};
use crate::native::ResourceProvider;
use crate::script::host::StreamBytes;
use crate::service::rust_services::RustServiceFn;
use crate::transaction::TransactionAttribute;
use crate::web::multipart::UploadedFile;

type Out = Result<BTreeMap<String, Value>, LibError>;

const UPLOAD: &str = "moqui.resource.ResourceUpload";
const EXPIRE_HOURS: &str = "resource-facade/upload-parts@expire-hours";
const PART_BYTES: &str = "resource-facade/upload-parts@part-bytes";
const MIN_PART_BYTES: &str = "resource-facade/upload-parts@min-part-bytes";

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    crate::rust_service!(map, begin_upload_parts)?;
    crate::rust_service!(map, keep_upload_part)?;
    crate::rust_service!(map, open_upload_parts)?;
    crate::rust_service!(map, replace_upload_parts)?;
    crate::rust_service!(map, drop_upload_parts)
}

fn number(selector: &str, default: u64) -> u64 {
    conf_env::setting(selector)
        .parse()
        .ok()
        .filter(|number| *number > 0)
        .unwrap_or(default)
}

/// How long an upload is kept after its last part.
pub(super) fn kept_for() -> Duration {
    Duration::from_secs(number(EXPIRE_HOURS, 72).saturating_mul(3600))
}

fn text(value: Option<&Value>) -> Option<String> {
    value.filter(|value| !is_empty(value)).map(to_plain_string)
}

fn long(value: Option<&Value>) -> Option<u64> {
    match basic_convert(value?, "Long").value {
        Value::I64(number) => u64::try_from(number).ok(),
        _ => None,
    }
}

fn long_value(number: u64) -> Value {
    Value::I64(i64::try_from(number).unwrap_or(i64::MAX))
}

fn localized(text: &str) -> String {
    crate::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

fn bad(message: &str) -> Error {
    Error::of_kind(ErrorKind::BadRequest, localized(message))
}

/// Authorization off for the uploads' rows: each is found by the user it belongs to.
fn rows() -> Option<AuthzGuard> {
    ExecutionContext::with_current(ExecutionContext::disable_authz)
}

fn with_resources<T>(body: impl FnOnce(&ResourceFacade) -> Result<T, Error>) -> Result<T, Error> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| Error::new("an upload needs an execution context"))?;
    body(factory.resource())
}

/// The storage of `draft`, with the checks of a change there.
fn drafts_of(draft: &Draft) -> Result<Arc<dyn ResourceProvider>, Error> {
    with_resources(|resources| resources.draft_provider(&draft.folder))?
        .ok_or_else(|| Error::new(format!("no drafts are kept in {}", draft.folder)))
}

/// An upload's row, as far as its parts go.
struct Held {
    user_id: String,
    upload_id: String,
    total: u64,
    received: u64,
    /// The size of what is kept, once it is not what arrived.
    content: Option<u64>,
    /// The chunks' key, or the draft's; none once they are the content blob or are gone.
    key: Option<String>,
    chunk_size: u64,
    /// The folder of a draft.
    draft_folder: Option<String>,
    blob_id: Option<String>,
    hash: RunningHash,
    is_open: bool,
}

impl Held {
    fn of(row: &EntityValue) -> Self {
        Self {
            user_id: text(row.get("userId")).unwrap_or_default(),
            upload_id: text(row.get("uploadId")).unwrap_or_default(),
            total: long(row.get("totalSize")).unwrap_or(0),
            received: long(row.get("receivedSize")).unwrap_or(0),
            content: long(row.get("contentSize")),
            key: text(row.get("storageKey")),
            chunk_size: long(row.get("chunkSize")).unwrap_or(1).max(1),
            draft_folder: text(row.get("draftLocation")),
            blob_id: text(row.get("blobId")),
            hash: text(row.get("hashState"))
                .and_then(|state| RunningHash::parse(&state))
                .unwrap_or_default(),
            is_open: text(row.get("status")).as_deref() == Some("open"),
        }
    }

    fn row(
        entity: &EntityFacade,
        user_id: &str,
        upload_id: &str,
        for_update: bool,
    ) -> Result<Option<EntityValue>, Error> {
        Ok(entity
            .find(UPLOAD)?
            .eq("userId", Value::string(user_id))
            .eq("uploadId", Value::string(upload_id))
            .for_update(for_update)
            .one()?)
    }

    fn draft(&self) -> Option<Draft> {
        Some(Draft {
            folder: self.draft_folder.clone()?,
            key: self.key.clone()?,
        })
    }

    fn parts(&self) -> Option<Parts> {
        if self.draft_folder.is_some() {
            return None;
        }
        Some(Parts {
            key: self.key.clone()?,
            size: self.content.unwrap_or(self.received),
            chunk_size: self.chunk_size,
        })
    }
}

/// The upload the parameters name: its user's own, the current one's unless a job names another.
fn named(parameters: &BTreeMap<String, Value>) -> Result<(String, String), Error> {
    let user_id = match text(parameters.get("userId")) {
        Some(user_id) => user_id,
        None => crate::user::current_user_id()
            .ok()
            .flatten()
            .filter(|user_id| !user_id.is_empty())
            .ok_or_else(|| Error::of_kind(ErrorKind::AuthenticationRequired, "No user"))?,
    };
    let upload_id = text(parameters.get("uploadId")).ok_or_else(|| Error::new("no uploadId"))?;
    Ok((user_id, upload_id))
}

/// `begin#UploadParts`: where the parts of a new upload are kept, for its row.
fn begin_upload_parts(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let key = new_storage_key()?;
    let folder = text(parameters.get("rootLocation")).unwrap_or_default();
    let draft = Draft {
        folder: folder.clone(),
        key: key.clone(),
    };
    let begun = with_resources(|resources| match resources.draft_provider(&folder)? {
        Some(provider) => {
            crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, &folder)?;
            provider.begin_draft(&draft)
        }
        None => Ok(false),
    });
    let has_draft = begun.unwrap_or_else(|err| {
        tracing::warn!("the parts of an upload are kept in the database, and copied at its end: {err}");
        false
    });
    Ok(BTreeMap::from([
        ("storageKey".to_string(), Value::string(key)),
        (
            "draftLocation".to_string(),
            if has_draft { Value::string(folder) } else { Value::Null },
        ),
        (
            "chunkSize".to_string(),
            long_value(BlobStore::new(facade.clone()).chunk_size()),
        ),
    ]))
}

/// The bytes of a part: an uploaded file, bytes, or a text.
fn part_source(value: Option<&Value>) -> Result<Option<Arc<dyn ByteSource>>, Error> {
    Ok(match value {
        Some(Value::List(parts)) => return part_source(parts.first()),
        Some(Value::Bytes(bytes)) => Some(Arc::new(MemorySource::new(bytes.clone()))),
        Some(Value::String(text)) => Some(Arc::new(MemorySource::new(text.clone().into_bytes()))),
        Some(Value::Object(object)) => {
            if let Some(file) = object.downcast::<UploadedFile>() {
                Some(file.source()?)
            } else {
                object
                    .downcast::<StreamBytes>()
                    .map(|stream| Arc::clone(&stream.source))
            }
        }
        _ => None,
    })
}

/// `keep#UploadPart`: what is new in a part that begins at or before what is held.
fn keep_upload_part(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let (user_id, upload_id) = named(parameters)?;
    let offset = long(parameters.get("offset")).ok_or_else(|| bad("A part needs its offset"))?;
    let part = part_source(parameters.get("part"))?.filter(|part| !part.is_empty());
    let part = part.ok_or_else(|| bad("The part is empty"))?;
    let size = part.len();
    if size > number(PART_BYTES, 8 * 1024 * 1024) {
        return Err(bad("The part is larger than a part may be").into());
    }
    let _rows = rows();
    let answer = |found: bool, accepted: bool, received: u64, total: u64| {
        BTreeMap::from([
            ("found".to_string(), Value::Bool(found)),
            ("accepted".to_string(), Value::Bool(accepted)),
            ("receivedSize".to_string(), long_value(received)),
            ("totalSize".to_string(), long_value(total)),
        ])
    };
    let transactions = facade.transactions_for(UPLOAD)?;
    transactions.run(TransactionAttribute::ForceNew, None, || {
        let Some(mut row) = Held::row(facade, &user_id, &upload_id, true)? else {
            return Ok(answer(false, false, 0, 0));
        };
        let mut held = Held::of(&row);
        // whole already, or no more to be sent
        let end = offset.saturating_add(size);
        if !held.is_open || (offset <= held.received && end <= held.received) {
            return Ok(answer(true, held.is_open, held.received, held.total));
        }
        if end > held.total {
            return Err(bad("The part goes past the size of the file").into());
        }
        if offset > held.received {
            return Ok(answer(true, false, held.received, held.total));
        }
        if end < held.total && size < number(MIN_PART_BYTES, 256 * 1024) {
            return Err(bad("The part is smaller than a part may be").into());
        }
        let from = held.received - offset;
        if let Some(draft) = held.draft() {
            let hash = &mut held.hash;
            drafts_of(&draft)?.write_draft(&draft, held.received, &mut |out| {
                copy_from(part.as_ref(), from, out, hash).map_err(|err| Error::new(err.message().to_string()))
            })?;
        } else {
            let parts = held
                .parts()
                .ok_or_else(|| LibError::new(format!("upload {upload_id} has no place for its parts")))?;
            BlobStore::new(facade.clone()).append(&parts, part.as_ref(), from, &mut held.hash)?;
        }
        row.set("receivedSize", long_value(end));
        row.set("hashState", Value::string(held.hash.to_text()));
        row.set("lastPartDate", crate::user::now_effective_value());
        row.update(facade)?;
        Ok(answer(true, true, end, held.total))
    })
}

/// What `part` has from `at` on, into `out` and the hash.
fn copy_from(part: &dyn ByteSource, mut at: u64, out: &mut dyn Write, hash: &mut RunningHash) -> Result<(), LibError> {
    while at < part.len() {
        let window = part.read_at(at, super::source::READ_WINDOW)?;
        if window.is_empty() {
            return Err(LibError::new(format!("a part ended at {at} of {} bytes", part.len())));
        }
        out.write_all(&window)
            .map_err(|err| LibError::new(format!("a part was not written: {err}")))?;
        hash.update(&window);
        at += window.len() as u64;
    }
    Ok(())
}

/// The content of an upload that is whole, which its storage takes without a copy where it can.
struct Arrived {
    entity: EntityFacade,
    held: Held,
    content: Arc<dyn ByteSource>,
}

impl ByteSource for Arrived {
    fn len(&self) -> u64 {
        self.content.len()
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, LibError> {
        self.content.read_at(offset, max)
    }

    fn needs_context(&self) -> bool {
        true
    }

    /// The parts, made the content blob the upload's row then refers to, in a transaction of its own.
    fn stored_blob(&self) -> Result<Option<BlobInfo>, LibError> {
        let Some(parts) = self.held.parts() else {
            return self.content.stored_blob();
        };
        let _rows = rows();
        let store = BlobStore::new(self.entity.clone());
        let id = self.held.hash.id();
        store
            .publish(&parts, &id, &|info| {
                let mut row = Held::row(&self.entity, &self.held.user_id, &self.held.upload_id, true)?
                    .ok_or_else(|| LibError::new(format!("upload {} is not there any more", self.held.upload_id)))?;
                row.set("blobId", Value::string(&info.id));
                row.set("storageKey", Value::Null);
                row.update(&self.entity)?;
                Ok(())
            })
            .map(Some)
    }

    fn draft(&self) -> Option<Draft> {
        self.content.draft()
    }
}

/// `open#UploadParts`: the content of an upload that is whole, as a stream, and its SHA-256.
fn open_upload_parts(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let (user_id, upload_id) = named(parameters)?;
    let _rows = rows();
    let gone = || {
        Error::of_kind(
            ErrorKind::Conflict,
            localized("What arrived of the file is not there any more. Send it again"),
        )
    };
    let row = Held::row(facade, &user_id, &upload_id, false)?.ok_or_else(gone)?;
    let held = Held::of(&row);
    if held.received != held.total {
        return Err(Error::new(format!("upload {upload_id} is not whole")).into());
    }
    let store = BlobStore::new(facade.clone());
    let content = if let Some(draft) = held.draft() {
        drafts_of(&draft)?.open_draft(&draft)?
    } else if let Some(parts) = held.parts() {
        Some(store.parts_source(&parts))
    } else {
        match &held.blob_id {
            Some(blob_id) => store.stat(blob_id)?.map(|info| store.source(&info)),
            None => None,
        }
    };
    let content = content
        .filter(|content| content.len() == held.content.unwrap_or(held.total))
        .ok_or_else(gone)?;
    let id = held.hash.id();
    let source: Arc<dyn ByteSource> = Arc::new(Arrived {
        entity: facade.clone(),
        held,
        content,
    });
    Ok(BTreeMap::from([
        ("content".to_string(), crate::script::host::upload::stream_value(source)),
        ("contentHash".to_string(), Value::string(id)),
    ]))
}

/// `replace#UploadParts`: other content in place of the parts of an upload that is whole, in chunks of the content store.
fn replace_upload_parts(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let (user_id, upload_id) = named(parameters)?;
    let content = part_source(parameters.get("content"))?.ok_or_else(|| Error::new("no content"))?;
    let _rows = rows();
    let transactions = facade.transactions_for(UPLOAD)?;
    transactions.run(TransactionAttribute::ForceNew, None, || {
        let mut row = Held::row(facade, &user_id, &upload_id, true)?
            .ok_or_else(|| Error::new(format!("upload {upload_id} is not there any more")))?;
        let held = Held::of(&row);
        let store = BlobStore::new(facade.clone());
        let parts = Parts {
            key: new_storage_key()?,
            size: 0,
            chunk_size: store.chunk_size(),
        };
        let mut hash = RunningHash::default();
        store.append(&parts, content.as_ref(), 0, &mut hash)?;
        if let Some(draft) = held.draft() {
            drafts_of(&draft)?.drop_draft(&draft)?;
        } else if let Some(key) = &held.key {
            store.delete_chunks(key)?;
        }
        row.set("storageKey", Value::string(&parts.key));
        row.set("chunkSize", long_value(parts.chunk_size));
        row.set("contentSize", long_value(content.len()));
        row.set("hashState", Value::string(hash.to_text()));
        row.set("draftLocation", Value::Null);
        row.set("blobId", Value::Null);
        row.update(facade)?;
        Ok(BTreeMap::from([("contentHash".to_string(), Value::string(hash.id()))]))
    })
}

/// `drop#UploadParts`: the parts go, and the row names them no more. What became a content blob is the store's.
fn drop_upload_parts(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let (user_id, upload_id) = named(parameters)?;
    let _rows = rows();
    let transactions = facade.transactions_for(UPLOAD)?;
    transactions.run(TransactionAttribute::ForceNew, None, || {
        let Some(mut row) = Held::row(facade, &user_id, &upload_id, true)? else {
            return Ok(BTreeMap::new());
        };
        let held = Held::of(&row);
        let Some(key) = &held.key else {
            return Ok(BTreeMap::new());
        };
        if let Some(draft) = held.draft() {
            drafts_of(&draft)?.drop_draft(&draft)?;
        } else {
            BlobStore::new(facade.clone()).delete_chunks(key)?;
        }
        row.set("storageKey", Value::Null);
        row.update(facade)?;
        Ok(BTreeMap::new())
    })
}
