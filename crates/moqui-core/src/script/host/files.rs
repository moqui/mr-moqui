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

//! The parts of `ec.resource` that drives and file browsers use (`org.moqui.resource.FileServices`): change sets, version
//! notes, last changes and change logs, the bytes under a folder, image thumbnails, PDF and spreadsheet previews, the
//! text of a file for search, zip archives, and signed grants. Guide: `docs/data/Revision-Management.md`.
//!
//! ```text
//! ec.resource.makeChangeSet(root)          -> builder: write(path, content, {isNew}), delete(path), move(from, to), mkdir(path),
//!                                             author(userId, date): the versions are by that user at that date,
//!                                             commit(message) -> {versionName, applied, failures: [{path, error}]}
//! ref.putText(text, note), ref.putBytes(bytes, note), ref.putStream(stream, note): a version with a note
//! ec.resource.putContent(location, content, note)  content: text, Uint8Array, an uploaded file or a stream
//! ec.resource.getLastChange(location)      -> {isFile, size, versionName, date, userId, note} or null
//! ec.resource.getChildChanges(location)    -> [{name, isFile, size, versionName, date, userId, note}]
//! ec.resource.getChangeLog(location, limit)-> [{versionName, previousVersionName, versionDate, userId, note, paths}]
//! ec.resource.getTreeSize(location, maxMillis) -> bytes; null when maxMillis is given and they are not counted by then
//! ec.resource.getTreeFileCount(location)   -> files
//! ec.resource.getContentAddress(location)  -> {kind, id, size, tag} or null: what a pinned revision is recorded by
//! ec.resource.getPublicTag(tag)            -> what an address or an ETag has in place of a tag
//! ec.resource.walkChanges(location, {after, limit, sinceVersion})
//!                                          -> {fileList: [{path, size, date, versionName, tag, isDeleted}],
//!                                              problemList: [{path, isFolder, reason}], after, versionName,
//!                                              isWholeTree, wholeTreeNeeded}: a page of the files under a location
//! ec.resource.getUnlisted(location, most)  -> [{name, reason}]: what a listing of the folder leaves out
//! ec.resource.getStorageStatus(location)   -> {available, readOnly, message}: of the storage behind it, not of its file
//! ec.resource.isStorageReadOnly(location)  -> boolean, from the conf alone
//! ec.resource.getDiskRoots()               -> [{name, location, readOnly, available, totalBytes, availableBytes}] of the conf's disk-root elements
//! ec.resource.isDiskWithin(location, folder) -> boolean: a disk:// location is that folder of the server, or in it
//! ec.resource.makeThumbnail(source, target, maxSize) -> {width, height, contentType} or null (not an image)
//! ec.resource.makeStickerThumbnail(source, target, maxSide, thumbSize)
//!                                          -> {format, contentType, width, height, thumbWidth, thumbHeight} or
//!                                             {reasonCode: badType | tooLarge, format, width, height}: a PNG, GIF or WebP
//!                                             (its type read from its bytes), no side over maxSide (read from its header,
//!                                             before it is decoded), decoded within a small memory limit
//! ec.resource.makePdfPreview(source, target, maxSize, page) -> {width, height, pages, contentType} or null (no PDF
//!                                             engine, or the PDF does not open: logged)
//! ec.resource.readSheetPreview(location, sheetName, maxRows, maxCols)
//!                                          -> {sheetNames, sheetName, rows, truncated} or null (not a spreadsheet)
//! ec.resource.readSheet(source, options)   -> {sheetNames, sheetName, rows: [[text]], rowNumbers} or null (not a
//!                                             spreadsheet; an xls is refused):
//!                                             one sheet as a CSV's rows, each cell its saved value as text, within
//!                                             limits that refuse the sheet; source a location, bytes, an uploaded
//!                                             file or a stream
//! ec.resource.extractText(location, cacheKey, maxChars, cacheOnly) -> the text of a PDF, spreadsheet or text file,
//!                                             kept in runtime://tmp/file-text/<cacheKey>.txt; "" when it has none;
//!                                             null with cacheOnly when it was not extracted yet
//! ec.resource.writeZip(target, [{path, location, stored}]) -> {count, size, failures: [{path, error}]}: built in a
//!                                             file, each file read as a stream, never whole in memory; an entry
//!                                             with stored true is not compressed (a file that is already)
//! ec.resource.makeGrant(key, subject, ttlSeconds)  -> token;  ec.resource.checkGrant(key, subject, token) -> boolean
//! ec.resource.writePrivateFile(text, extension) -> runtime://tmp/private/<32 hex>.<extension>: a new file of the
//!                                             server's user alone (0600, in a 0700 directory), for text a job reads
//!                                             and deletes, never its parameters
//! ```

#[cfg(feature = "image")]
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use moqui_lib::object::Value;
use moqui_lib::resource::SizeWalk;

use super::{method, with_ec, Call, HostError, Method, Ret};
use crate::context::{ChangeSource, ResourceChange, VersionAuthor};
use crate::resource::source::{ByteSource, MemorySource};

/// `(function (ec, host) { ... })`: the `ec.resource` functions over the hidden functions.
macro_rules! files_js {
    () => {
        r#"(function (ec, host) {
    // the bytes of a change: text, a Uint8Array or ArrayBuffer, an uploaded file or a stream of the server's (each stays what
    // it is, and is read as it is written)
    const content = (value) => {
        if (value == null) return "";
        if (typeof value === "string") return value;
        if (typeof value.readAllBytes === "function" && typeof value.write !== "function") return value.readAllBytes();
        return value;
    };
    ec.resource.makeChangeSet = function (root) {
        if (root == null || String(root) === "") throw new Error("makeChangeSet needs a root location");
        const changes = [];
        let author = null;
        const builder = {
            root: String(root),
            // isNew: nothing was there, and on a storage that keeps no versions what came since is not written over
            write(path, value, options) {
                changes.push({ op: "write", path: String(path), content: content(value), isNew: !!(options && options.isNew) });
                return builder;
            },
            delete(path) { changes.push({ op: "delete", path: String(path) }); return builder; },
            move(from, to) { changes.push({ op: "move", from: String(from), to: String(to) }); return builder; },
            mkdir(path) { changes.push({ op: "mkdir", path: String(path) }); return builder; },
            // the versions this change set writes are by userId at date (a timestamp or milliseconds), not the current
            // user now: for a version copied with its history; on git the committer stays the current user
            author(userId, date) {
                author = { userId: userId == null || userId === "" ? null : String(userId),
                    date: date == null || date === "" ? null : date };
                return builder;
            },
            size() { return changes.length; },
            commit(message) {
                return host.filesApplyChangeSet(builder.root, changes, message == null ? null : String(message), author);
            }
        };
        return builder;
    };
    ec.resource.putContent = (location, value, note) =>
        host.filesPutContent(String(location), content(value), note == null ? null : String(note));
    ec.resource.getLastChange = (location) => host.filesLastChange(String(location));
    ec.resource.getChildChanges = (location) => host.filesChildChanges(String(location));
    ec.resource.getChangeLog = (location, limit) => host.filesChangeLog(String(location), limit == null ? 100 : Number(limit));
    ec.resource.getTreeSize = (location, maxMillis) =>
        maxMillis == null
            ? host.filesTreeSize(String(location))
            : host.filesTreeSize(String(location), Number(maxMillis));
    ec.resource.getTreeFileCount = (location) => host.filesTreeFileCount(String(location));
    ec.resource.getContentAddress = (location) => host.filesContentAddress(String(location));
    ec.resource.getPublicTag = (tag) => host.filesPublicTag(String(tag));
    ec.resource.walkChanges = (location, options) => {
        const {after, limit, sinceVersion} = options || {};
        return host.filesWalkChanges(String(location), after == null ? null : String(after),
            Number(limit == null ? 0 : limit), sinceVersion == null ? null : String(sinceVersion));
    };
    ec.resource.getUnlisted = (location, most) => host.filesUnlisted(String(location), Number(most == null ? 100 : most));
    ec.resource.getStorageStatus = (location) => host.filesStorageStatus(String(location));
    ec.resource.isStorageReadOnly = (location) => host.filesStorageReadOnly(String(location));
    ec.resource.getDiskRoots = () => host.filesDiskRoots();
    ec.resource.isDiskWithin = (location, folder) => host.filesDiskWithin(String(location), String(folder));
    ec.resource.imageAvailable = host.filesImageAvailable();
    Object.defineProperty(ec.service, "ssoAvailable", {get: () => host.filesSsoAvailable()});
    ec.resource.makeThumbnail = (source, target, maxSize) =>
        host.filesThumbnail(String(source), String(target), maxSize == null ? 256 : Number(maxSize));
    ec.resource.makeStickerThumbnail = (source, target, maxSide, thumbSize) =>
        host.filesStickerThumbnail(String(source), String(target), maxSide == null ? 512 : Number(maxSide), thumbSize == null ? 128 : Number(thumbSize));
    ec.resource.makePdfPreview = (source, target, maxSize, page) =>
        host.filesPdfPreview(String(source), String(target), maxSize == null ? 1024 : Number(maxSize),
            page == null ? 1 : Number(page));
    ec.resource.readSheetPreview = (location, sheetName, maxRows, maxCols) =>
        host.filesSheetPreview(String(location), sheetName == null ? "" : String(sheetName),
            maxRows == null ? 100 : Number(maxRows), maxCols == null ? 26 : Number(maxCols));
    ec.resource.readSheet = (source, options) => {
        const opts = options || {};
        const limit = (value, fallback) => value == null ? fallback : Number(value);
        // a location as it is; the bytes of a Uint8Array, an uploaded file or a stream
        const bytes = source != null && typeof source !== "string" && typeof source.readAllBytes === "function"
            ? source.readAllBytes() : source;
        return host.filesReadSheet(bytes, {
            sheetName: opts.sheetName == null ? "" : String(opts.sheetName),
            sheetIndex: limit(opts.sheetIndex, 0),
            maxBytes: limit(opts.maxBytes, 16 * 1024 * 1024),
            maxRows: limit(opts.maxRows, 10000),
            maxColumns: limit(opts.maxColumns, 200),
            maxCellLength: limit(opts.maxCellLength, 32767),
            maxChars: limit(opts.maxChars, 16 * 1024 * 1024)
        });
    };
    ec.resource.extractText = (location, cacheKey, maxChars, cacheOnly) =>
        host.filesExtractText(String(location), String(cacheKey), maxChars == null ? 100000 : Number(maxChars), cacheOnly === true);
    ec.resource.writeZip = (target, entries) => host.filesWriteZip(String(target), Array.from(entries || []));
    ec.resource.restoreVersion = (location, versionName, note) =>
        host.filesRestoreVersion(String(location), String(versionName), note == null ? null : String(note));
    ec.resource.getVersionBytes = (location, versionName) => host.filesVersionBytes(String(location), String(versionName));
    ec.resource.contentTypeOf = (filename) => host.filesContentType(filename == null ? "" : String(filename));
    // Java's name for it
    ec.resource.getContentType = ec.resource.contentTypeOf;
    ec.resource.makeGrant = (key, subject, ttlSeconds) =>
        host.filesMakeGrant(String(key), String(subject), ttlSeconds == null ? 3600 : Number(ttlSeconds));
    ec.resource.checkGrant = (key, subject, token) =>
        token == null ? false : host.filesCheckGrant(String(key), String(subject), String(token));
    ec.resource.writePrivateFile = (text, extension) =>
        host.filesWritePrivate(text == null ? "" : String(text), String(extension == null ? "" : extension));
})"#
    };
}
pub(super) use files_js;

/// The files functions of the tools shim.
pub(super) static METHODS: &[Method] = &[
    method!(
        "tools",
        "filesApplyChangeSet",
        [Text, Value, OptValue, OptValue],
        files_apply_change_set
    ),
    method!("tools", "filesPutContent", [Text, Value, OptValue], files_put_content),
    method!("tools", "filesLastChange", [Text], files_last_change),
    method!("tools", "filesChildChanges", [Text], files_child_changes),
    method!("tools", "filesChangeLog", [Text, Number], files_change_log),
    method!("tools", "filesTreeSize", [Text, OptNumber], files_tree_size),
    method!("tools", "filesTreeFileCount", [Text], files_tree_file_count),
    method!("tools", "filesContentAddress", [Text], files_content_address),
    method!("tools", "filesPublicTag", [Text], files_public_tag),
    method!(
        "tools",
        "filesWalkChanges",
        [Text, NullableText, Number, NullableText],
        files_walk_changes
    ),
    method!("tools", "filesUnlisted", [Text, Number], files_unlisted),
    method!("tools", "filesStorageStatus", [Text], files_storage_status),
    method!("tools", "filesStorageReadOnly", [Text], files_storage_read_only),
    method!("tools", "filesDiskRoots", [], files_disk_roots),
    method!("tools", "filesDiskWithin", [Text, Text], files_disk_within),
    method!("tools", "filesImageAvailable", [], None, leaf, files_image_available),
    method!("tools", "filesSsoAvailable", [], None, leaf, files_sso_available),
    method!("tools", "filesThumbnail", [Text, Text, Number], files_thumbnail),
    method!(
        "tools",
        "filesStickerThumbnail",
        [Text, Text, Number, Number],
        files_sticker_thumbnail
    ),
    method!(
        "tools",
        "filesPdfPreview",
        [Text, Text, Number, Number],
        files_pdf_preview
    ),
    method!(
        "tools",
        "filesSheetPreview",
        [Text, Text, Number, Number],
        files_sheet_preview
    ),
    method!("tools", "filesReadSheet", [Value, Value], files_read_sheet),
    method!(
        "tools",
        "filesExtractText",
        [Text, Text, Number, Bool],
        files_extract_text
    ),
    method!("tools", "filesWriteZip", [Text, Value], files_write_zip),
    method!(
        "tools",
        "filesRestoreVersion",
        [Text, Text, OptValue],
        files_restore_version
    ),
    method!("tools", "filesVersionBytes", [Text, Text], files_version_bytes),
    method!("tools", "filesContentType", [Text], None, leaf, files_content_type),
    method!(
        "tools",
        "filesMakeGrant",
        [Text, Text, Number],
        None,
        leaf,
        files_make_grant
    ),
    method!(
        "tools",
        "filesCheckGrant",
        [Text, Text, Text],
        None,
        leaf,
        files_check_grant
    ),
    method!("tools", "filesWritePrivate", [Text, Text], files_write_private),
];

/// `writePrivateFile(text, extension)`: `text` in a new file of `runtime/tmp/private`, made `0600` with a random name
/// in a directory made `0700`, so no other local account reads it and no name planted there is taken; its
/// `runtime://` location. For text a job reads and deletes, which its parameters would keep (SEC-DAT-96).
fn files_write_private(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use std::io::Write as _;
    let text = call.text_or_empty(0);
    let extension = call.text_or_empty(1);
    if extension.is_empty()
        || extension.len() > 8
        || !extension
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        return Err(HostError::message(
            "writePrivateFile needs an extension of 1 to 8 lower-case letters and digits",
        ));
    }
    no_effect("a private file")?;
    let dir = with_ec(|ec| ec.factory().runtime_dir().join("tmp").join("private"))?;
    moqui_lib::private_fs::create_dir_all(&dir)
        .map_err(|err| HostError::message(format!("the private directory could not be made: {err}")))?;
    for _ in 0..8 {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|err| HostError::message(err.to_string()))?;
        let name: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let name = format!("{name}.{extension}");
        match moqui_lib::private_fs::file_options()
            .write(true)
            .create_new(true)
            .open(dir.join(&name))
        {
            Ok(mut file) => {
                file.write_all(text.as_bytes())
                    .map_err(|err| HostError::message(format!("the private file could not be written: {err}")))?;
                return Ok(Ret::Value(Value::string(format!("runtime://tmp/private/{name}"))));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(HostError::message(format!("the private file could not be made: {err}"))),
        }
    }
    Err(HostError::message("no new private file name"))
}

/// Refuse to write `target` under the read fence or in a sim.
fn no_effect(target: &str) -> Result<(), HostError> {
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, target)
        .map_err(|refused| HostError::message(refused.message()))
}

fn files_image_available(_call: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(cfg!(feature = "image").into())
}

fn files_sso_available(_call: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(crate::sso::client().is_ok().into())
}

fn with_resources<T>(
    body: impl FnOnce(&crate::context::ResourceFacade) -> Result<T, crate::context::Error>,
) -> Result<T, HostError> {
    with_ec(|ec| body(ec.factory().resource()))?.map_err(HostError::Context)
}

/// The bytes of a change's content as the script passed it: text, binary, an uploaded file or a stream. Anything else
/// (an object or a list, such as a stream that lost its bytes on the way) is refused, never written as its text.
fn content_bytes(value: Value) -> Result<Vec<u8>, HostError> {
    let refused = || HostError::message("a file's content is text, bytes, an uploaded file or a stream");
    match value {
        Value::Null => Ok(Vec::new()),
        Value::Bytes(bytes) => Ok(bytes),
        Value::String(text) => Ok(text.into_bytes()),
        Value::Object(object) => {
            if let Some(file) = object.downcast::<crate::web::multipart::UploadedFile>() {
                file.read_bytes().map_err(|err| HostError::message(err.message()))
            } else if let Some(stream) = object.downcast::<super::StreamBytes>() {
                stream.bytes().map_err(|err| HostError::message(err.message()))
            } else {
                Err(refused())
            }
        }
        Value::Map(_) | Value::List(_) => Err(refused()),
        other => Ok(moqui_lib::object::to_plain_string(&other).into_bytes()),
    }
}

/// A change's content that is read as it is written: a stream, or an uploaded file that is not in memory.
pub(super) fn content_source(value: &Value) -> Result<Option<Arc<dyn ByteSource>>, HostError> {
    let Value::Object(object) = value else { return Ok(None) };
    if let Some(stream) = object.downcast::<super::StreamBytes>() {
        return Ok(Some(Arc::clone(&stream.source)));
    }
    match object.downcast::<crate::web::multipart::UploadedFile>() {
        Some(file) if !file.is_in_memory() => {
            let source = file.source().map_err(|err| HostError::message(err.message()))?;
            Ok(Some(source))
        }
        _ => Ok(None),
    }
}

/// The text of a field of a change or an entry, as the script gave it; empty for none.
fn text_field(item: &moqui_lib::object::ValueMap, name: &str) -> String {
    match item.get(name) {
        None | Some(Value::Null) => String::new(),
        Some(value) => moqui_lib::object::to_plain_string(value),
    }
}

/// The items of a list argument that are objects.
fn entries_of(value: Value) -> Vec<moqui_lib::object::ValueMap> {
    match value {
        Value::List(items) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::Map(map) => Some(map),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A note or message argument: its text, none for null or not passed.
fn note_of(value: Option<&Value>) -> Option<String> {
    match value {
        None | Some(Value::Null) => None,
        Some(value) => Some(moqui_lib::object::to_plain_string(value)),
    }
}

/// The `author(userId, date)` of a change set builder as a version author: the date a timestamp or milliseconds.
fn version_author_of(value: Option<&Value>) -> Result<Option<VersionAuthor>, HostError> {
    let Some(Value::Map(map)) = value else {
        return Ok(None);
    };
    let user_id = map
        .get("userId")
        .filter(|value| !matches!(value, Value::Null))
        .map(moqui_lib::object::to_plain_string)
        .filter(|user_id| !user_id.is_empty());
    let date = match map.get("date") {
        None | Some(Value::Null) => None,
        Some(Value::I64(millis)) => Some(*millis),
        #[allow(clippy::cast_possible_truncation)]
        Some(Value::F64(millis)) if millis.is_finite() => Some(*millis as i64),
        Some(other) => match moqui_lib::object::basic_convert(other, "Timestamp").value {
            Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
            _ => {
                return Err(HostError::message(
                    "a change set author's date is a timestamp or milliseconds",
                ))
            }
        },
    };
    Ok((user_id.is_some() || date.is_some()).then_some(VersionAuthor { user_id, date }))
}

/// `commit(message)` of a change set builder: `{versionName, applied, failures: [{path, error}]}`.
fn files_apply_change_set(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let root = call.text_or_empty(0);
    let list = entries_of(call.value_or_null(1));
    let mut changes = Vec::with_capacity(list.len());
    for mut item in list {
        let op = text_field(&item, "op");
        changes.push(match op.as_str() {
            "write" => {
                let content = item.swap_remove("content").unwrap_or(Value::Null);
                let path = text_field(&item, "path");
                let is_new = matches!(item.get("isNew"), Some(Value::Bool(true)));
                match content_source(&content)? {
                    Some(content) => ResourceChange::WriteFrom {
                        path,
                        content: ChangeSource(content),
                        is_new,
                    },
                    None if is_new => ResourceChange::WriteFrom {
                        path,
                        content: ChangeSource(Arc::new(MemorySource::new(content_bytes(content)?))),
                        is_new,
                    },
                    None => ResourceChange::Write {
                        path,
                        bytes: content_bytes(content)?,
                    },
                }
            }
            "delete" => ResourceChange::Delete {
                path: text_field(&item, "path"),
            },
            "mkdir" => ResourceChange::MakeDirectory {
                path: text_field(&item, "path"),
            },
            "move" => ResourceChange::Move {
                from: text_field(&item, "from"),
                to: text_field(&item, "to"),
            },
            other => return Err(HostError::message(format!("unknown change {other}"))),
        });
    }
    let message = note_of(call.value(2));
    let author = version_author_of(call.value(3))?;
    let outcome = with_resources(|resources| {
        crate::context::with_version_author(author, || {
            resources.apply_change_set(&root, &changes, message.as_deref())
        })
    })?;
    let mut map = indexmap::IndexMap::default();
    map.insert(
        "versionName".to_string(),
        outcome.version_name.map_or(Value::Null, Value::string),
    );
    map.insert(
        "applied".to_string(),
        Value::List(outcome.applied.into_iter().map(Value::string).collect()),
    );
    map.insert(
        "failures".to_string(),
        Value::List(
            outcome
                .failures
                .into_iter()
                .map(|(path, error)| {
                    let mut failure = indexmap::IndexMap::default();
                    failure.insert("path".to_string(), Value::string(path));
                    failure.insert("error".to_string(), Value::string(error));
                    Value::Map(failure)
                })
                .collect(),
        ),
    );
    Ok(Ret::Value(Value::Map(map)))
}

/// `putContent(location, content, note)` and the `put*` methods of a reference given a note.
fn files_put_content(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let bytes = content_bytes(call.value_or_null(1))?;
    let note = note_of(call.value(2));
    with_resources(|resources| resources.write_bytes_noted(&location, &bytes, note.as_deref()))?;
    Ok(Ret::Undefined)
}

fn files_last_change(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let change = with_resources(|resources| resources.last_change(&location))?;
    Ok(Ret::Value(change.map_or(Value::Null, |change| change.to_value())))
}

fn files_child_changes(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let changes = with_resources(|resources| resources.child_changes(&location))?;
    let list = changes
        .into_iter()
        .map(|(name, change)| {
            let Value::Map(mut map) = change.to_value() else {
                return Value::Null;
            };
            map.insert_before(0, "name".to_string(), Value::string(name));
            Value::Map(map)
        })
        .collect();
    Ok(Ret::Value(Value::List(list)))
}

fn files_change_log(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let limit = call.number(1).unwrap_or_default();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let limit = if limit.is_finite() && limit > 0.0 {
        limit as usize
    } else {
        100
    };
    let entries = with_resources(|resources| resources.change_log(&location, limit))?;
    let list = entries
        .into_iter()
        .map(|entry| {
            let version = entry.version;
            let mut map = indexmap::IndexMap::default();
            map.insert("versionName".to_string(), Value::string(version.version_name));
            map.insert(
                "previousVersionName".to_string(),
                version.previous_version_name.map_or(Value::Null, Value::string),
            );
            map.insert("versionDate".to_string(), version.version_date);
            map.insert("userId".to_string(), version.user_id.map_or(Value::Null, Value::string));
            map.insert("note".to_string(), version.note.map_or(Value::Null, Value::string));
            map.insert(
                "paths".to_string(),
                Value::List(entry.paths.into_iter().map(Value::string).collect()),
            );
            Value::Map(map)
        })
        .collect();
    Ok(Ret::Value(Value::List(list)))
}

/// `restoreVersion(location, versionName, note)`: that version written back as the newest; the new version's name.
fn files_restore_version(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let version_name = call.text_or_empty(1);
    let note = note_of(call.value(2));
    let made = with_resources(|resources| resources.restore_version(&location, &version_name, note.as_deref()))?;
    Ok(Ret::Value(made.map_or(Value::Null, Value::string)))
}

/// `getVersionBytes(location, versionName)`: the bytes of a version as a `Uint8Array`, or null.
fn files_version_bytes(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let version_name = call.text_or_empty(1);
    let bytes = with_resources(|resources| resources.read_version(&location, &version_name))?;
    Ok(Ret::Value(bytes.map_or(Value::Null, Value::Bytes)))
}

/// `contentTypeOf(filename)`: the content type of a file name's extension, or null.
fn files_content_type(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let filename = call.text_or_empty(0);
    Ok(Ret::Value(
        moqui_lib::resource::content_type_for_name(&filename).map_or(Value::Null, Value::string),
    ))
}

/// `getTreeSize(location, maxMillis)`: the bytes of every file under a location. When there are too many files to count
/// that is an error, so a quota is never judged by part of a drive; with `maxMillis` it is null, as it is when they were
/// not counted in that time, for a page that shows the size.
fn files_tree_size(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let within = call.number(1);
    // a minute is the longest a page waits
    let until = within.map(|millis| Instant::now() + Duration::from_millis(millis.clamp(0.0, 60_000.0) as u64));
    let mut walk = SizeWalk::new(SizeWalk::MAX_ENTRIES, until);
    let size = with_resources(|resources| resources.tree_size_within(&location, &mut walk));
    if within.is_some() && size.is_err() && walk.stopped() {
        return Ok(Ret::Value(Value::Null));
    }
    Ok(Ret::Value(Value::I64(i64::try_from(size?).unwrap_or(i64::MAX))))
}

fn files_tree_file_count(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let count = with_resources(|resources| resources.tree_file_count(&location))?;
    Ok(Ret::Value(Value::I64(i64::try_from(count).unwrap_or(i64::MAX))))
}

/// `getContentAddress(location)`: what the storage names the content by, for a reader to pin
/// (`ResourceFacade::content_address`): `{kind, id, size, tag}`, or null where it has no such address (a file on disk)
/// or nothing is there.
fn files_content_address(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let Some(address) = with_resources(|resources| resources.content_address(&location))? else {
        return Ok(Ret::Value(Value::Null));
    };
    let mut map = indexmap::IndexMap::default();
    map.insert("kind".to_string(), Value::string(address.kind.name()));
    map.insert("id".to_string(), Value::string(address.id));
    map.insert(
        "size".to_string(),
        Value::I64(i64::try_from(address.size).unwrap_or(i64::MAX)),
    );
    map.insert("tag".to_string(), Value::string(address.tag));
    Ok(Ret::Value(Value::Map(map)))
}

/// `getPublicTag(tag)`: what an address or an `ETag` has in place of a content's tag (`resource::disk::public_tag`).
fn files_public_tag(call: &mut Call<'_>) -> Result<Ret, HostError> {
    crate::resource::disk::public_tag(&call.text_or_empty(0))
        .map(Ret::from)
        .map_err(|err| HostError::message(err.message()))
}

/// `walkChanges(location, {after, limit, sinceVersion})`: a page of the files under a location
/// (`ResourceFacade::walk_changes`).
fn files_walk_changes(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let request = crate::resource::walk::WalkRequest {
        after: call.opt_text(1),
        limit: call.number(2).filter(|limit| *limit >= 1.0).map(|limit| limit as usize),
        since_version: call.opt_text(3),
    };
    let page = with_resources(|resources| resources.walk_changes(&location, &request))?;
    let text = |text: Option<String>| text.map_or(Value::Null, Value::string);
    let map = |entries: Vec<(&str, Value)>| {
        Value::Map(
            entries
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect(),
        )
    };
    let files = page.files.into_iter().map(|file| {
        map(vec![
            ("path", Value::string(file.path)),
            ("size", file.size.map_or(Value::Null, |size| Value::I64(size as i64))),
            ("date", file.date.map_or(Value::Null, Value::I64)),
            ("versionName", text(file.version_name)),
            ("tag", text(file.tag)),
            ("isDeleted", Value::Bool(file.is_deleted)),
        ])
    });
    let files = files.collect();
    let problems = page.problems.into_iter().map(|problem| {
        map(vec![
            ("path", Value::string(problem.path)),
            ("isFolder", Value::Bool(problem.is_folder)),
            ("reason", Value::string(problem.reason)),
        ])
    });
    let problems = problems.collect();
    Ok(Ret::Value(map(vec![
        ("fileList", Value::List(files)),
        ("problemList", Value::List(problems)),
        ("after", text(page.after)),
        ("versionName", text(page.version_name)),
        ("isWholeTree", Value::Bool(page.is_whole_tree)),
        ("wholeTreeNeeded", Value::Bool(page.whole_tree_needed)),
    ])))
}

/// `getUnlisted(location, most)`: what a listing of the folder leaves out (`ResourceFacade::unlisted`).
fn files_unlisted(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let most = call.number(1).unwrap_or(0.0).clamp(1.0, 10_000.0) as usize;
    let found = with_resources(|resources| resources.unlisted(&location, most))?;
    let list = found
        .into_iter()
        .map(|(name, reason)| {
            let mut map = indexmap::IndexMap::default();
            map.insert("name".to_string(), Value::string(name));
            map.insert("reason".to_string(), Value::string(reason));
            Value::Map(map)
        })
        .collect();
    Ok(Ret::Value(Value::List(list)))
}

/// `getStorageStatus(location)`: whether the storage behind a location can be reached from this server
/// (`ResourceFacade::storage_status`): `{available, readOnly, message}`, the message null when it can.
fn files_storage_status(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let status = with_resources(|resources| resources.storage_status(&location))?;
    let mut map = indexmap::IndexMap::default();
    map.insert("available".to_string(), Value::Bool(status.unavailable.is_none()));
    map.insert("readOnly".to_string(), Value::Bool(status.read_only));
    map.insert(
        "message".to_string(),
        status.unavailable.map_or(Value::Null, Value::string),
    );
    Ok(Ret::Value(Value::Map(map)))
}

fn files_storage_read_only(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    Ok(with_resources(|resources| resources.storage_read_only(&location))?.into())
}

/// `getDiskRoots()`: the folders of this server that `disk://` locations may be in, never with their paths.
fn files_disk_roots(_call: &mut Call<'_>) -> Result<Ret, HostError> {
    let roots = with_ec(|ec| crate::resource::disk::disk_roots(ec.factory()))?;
    let list = roots
        .into_iter()
        .map(|root| {
            let mut map = indexmap::IndexMap::default();
            map.insert("name".to_string(), Value::string(root.name));
            map.insert("location".to_string(), Value::string(root.location));
            map.insert("readOnly".to_string(), Value::Bool(root.read_only));
            map.insert("available".to_string(), Value::Bool(root.available));
            let bytes = |of: Option<u64>| of.and_then(|of| i64::try_from(of).ok()).map_or(Value::Null, Value::I64);
            map.insert("totalBytes".to_string(), bytes(root.space.map(|space| space.total)));
            map.insert(
                "availableBytes".to_string(),
                bytes(root.space.map(|space| space.available)),
            );
            Value::Map(map)
        })
        .collect();
    Ok(Ret::Value(Value::List(list)))
}

/// `isDiskWithin(location, folder)`: whether a `disk://` location is that folder of this server, or in it.
fn files_disk_within(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let (location, folder) = (call.text_or_empty(0), call.text_or_empty(1));
    let within = with_ec(|ec| crate::resource::disk::is_within(ec.factory(), &location, &folder))?;
    Ok(within.map_err(HostError::Context)?.into())
}

/// A PNG thumbnail of the image at `source`, no side longer than `max_size`, written to `target`. Null when the file is
/// not an image this build decodes, or is past the image services' limits.
fn files_thumbnail(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let source = call.text_or_empty(0);
    let target = call.text_or_empty(1);
    let max_size = call.number(2).unwrap_or_default();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let max = if max_size.is_finite() && max_size >= 1.0 {
        (max_size as u32).min(4096)
    } else {
        256
    };
    let Some(Thumbnail { width, height, png }) = thumbnail_at(&source, max)? else {
        return Ok(Ret::Value(Value::Null));
    };
    with_resources(|resources| resources.write_bytes(&target, &png))?;
    let mut map = indexmap::IndexMap::default();
    map.insert("width".to_string(), Value::I64(i64::from(width)));
    map.insert("height".to_string(), Value::I64(i64::from(height)));
    map.insert("contentType".to_string(), Value::string("image/png"));
    Ok(Ret::Value(Value::Map(map)))
}

/// `makeStickerThumbnail` (plans/archive/Comms-Messaging.md §18.3 phase 20): a sticker's picture checked before it is decoded,
/// so a small file that claims huge sides (a decompression bomb) is refused from its header: its format guessed from its
/// bytes (PNG, GIF or WebP only, whatever the name or the browser said), its sides at most `maxSide`, then decoded within
/// [`STICKER_MAX_ALLOC`] and its still thumbnail written to `target`.
fn files_sticker_thumbnail(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let source = call.text_or_empty(0);
    let target = call.text_or_empty(1);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = |number: f64, default: u32| {
        if number.is_finite() && number >= 1.0 {
            (number as u32).min(4096)
        } else {
            default
        }
    };
    let max_side = side(call.number(2).unwrap_or_default(), 512);
    let thumb_size = side(call.number(3).unwrap_or_default(), 128);
    let bytes = with_resources(|resources| resources.get(&source)?.read_bytes())?;
    let checked = sticker_thumbnail(&bytes, max_side, thumb_size);
    let mut map = indexmap::IndexMap::default();
    match checked {
        Sticker::Refused {
            reason,
            format,
            width,
            height,
        } => {
            map.insert("reasonCode".to_string(), Value::string(reason));
            map.insert("format".to_string(), format.map(Value::string).unwrap_or(Value::Null));
            map.insert(
                "width".to_string(),
                width.map_or(Value::Null, |w| Value::I64(i64::from(w))),
            );
            map.insert(
                "height".to_string(),
                height.map_or(Value::Null, |h| Value::I64(i64::from(h))),
            );
        }
        Sticker::Made {
            format,
            width,
            height,
            thumb,
        } => {
            with_resources(|resources| resources.write_bytes(&target, &thumb.png))?;
            map.insert("format".to_string(), Value::string(format));
            map.insert("contentType".to_string(), Value::string(format!("image/{format}")));
            map.insert("width".to_string(), Value::I64(i64::from(width)));
            map.insert("height".to_string(), Value::I64(i64::from(height)));
            map.insert("thumbWidth".to_string(), Value::I64(i64::from(thumb.width)));
            map.insert("thumbHeight".to_string(), Value::I64(i64::from(thumb.height)));
        }
    }
    Ok(Ret::Value(Value::Map(map)))
}

/// The memory one sticker's decode may take: a 512 px RGBA frame is 1 MiB; a GIF or WebP decodes its first frame.
#[cfg(feature = "image")]
pub(crate) const STICKER_MAX_ALLOC: u64 = 16 * 1024 * 1024;

/// What a sticker's check found.
pub(crate) enum Sticker {
    Refused {
        reason: &'static str,
        format: Option<&'static str>,
        width: Option<u32>,
        height: Option<u32>,
    },
    /// Made only with an image decoder (the `image` feature).
    #[cfg_attr(not(feature = "image"), allow(dead_code))]
    Made {
        format: &'static str,
        width: u32,
        height: u32,
        thumb: Thumbnail,
    },
}

/// The work's name ([`crate::apart`]).
#[cfg(feature = "image")]
pub(crate) const APART_STICKER: &str = "sticker";

/// [`sticker_here`] in a process of its own, where there is one; one that gives no answer refuses the sticker.
#[cfg(feature = "image")]
pub(crate) fn sticker_thumbnail(bytes: &[u8], max_side: u32, thumb_size: u32) -> Sticker {
    if !crate::apart::on() {
        return sticker_here(bytes, max_side, thumb_size);
    }
    let args = serde_json::json!({"maxSide": max_side, "thumbSize": thumb_size});
    let time = std::time::Duration::from_secs(20);
    let read = || -> Result<Sticker, moqui_lib::error::Error> {
        let mut reading = crate::apart::read(APART_STICKER, &args, bytes, time, None)?;
        let answer = reading.answer()?;
        let side = |name: &str| answer[name].as_u64().and_then(|side| u32::try_from(side).ok());
        let format = ["png", "gif", "webp"]
            .into_iter()
            .find(|known| answer["format"] == *known);
        let (width, height) = (side("width"), side("height"));
        match (format, width, height, side("thumbWidth"), side("thumbHeight")) {
            (Some(format), Some(width), Some(height), Some(thumb_width), Some(thumb_height)) => Ok(Sticker::Made {
                format,
                width,
                height,
                thumb: Thumbnail {
                    width: thumb_width,
                    height: thumb_height,
                    png: reading.bytes()?,
                },
            }),
            _ => Ok(Sticker::Refused {
                reason: if answer["reason"] == "tooLarge" {
                    "tooLarge"
                } else {
                    "badType"
                },
                format,
                width,
                height,
            }),
        }
    };
    read().unwrap_or(Sticker::Refused {
        reason: "badType",
        format: None,
        width: None,
        height: None,
    })
}

/// The other side: check and scale the sticker in this process.
#[cfg(feature = "image")]
pub(crate) fn sticker_apart(
    args: &serde_json::Value,
    file: &[u8],
    out: &mut moqui_helper::process::apart::Frames<'_>,
) -> std::io::Result<()> {
    let side = |name: &str| {
        args[name]
            .as_u64()
            .and_then(|side| u32::try_from(side).ok())
            .unwrap_or_default()
    };
    match sticker_here(file, side("maxSide"), side("thumbSize")) {
        Sticker::Refused {
            reason,
            format,
            width,
            height,
        } => crate::apart::answer(
            out,
            &serde_json::json!({"reason": reason, "format": format, "width": width, "height": height}),
        ),
        Sticker::Made {
            format,
            width,
            height,
            thumb,
        } => {
            crate::apart::answer(
                out,
                &serde_json::json!({"format": format, "width": width, "height": height, "thumbWidth": thumb.width,
                    "thumbHeight": thumb.height}),
            )?;
            out.send(&thumb.png)
        }
    }
}

/// A sticker's picture: its format from its bytes, its sides from its header, and only then its decode, within limits.
#[cfg(feature = "image")]
fn sticker_here(bytes: &[u8], max_side: u32, thumb_size: u32) -> Sticker {
    use ::image::{ImageFormat, ImageReader, Limits};
    let refused = |reason, format, width, height| Sticker::Refused {
        reason,
        format,
        width,
        height,
    };
    let reader = match ImageReader::new(Cursor::new(bytes)).with_guessed_format() {
        Ok(reader) => reader,
        Err(_) => return refused("badType", None, None, None),
    };
    let format = match reader.format() {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Gif) => "gif",
        Some(ImageFormat::WebP) => "webp",
        _ => return refused("badType", None, None, None),
    };
    let (width, height) = match reader.into_dimensions() {
        Ok(sides) => sides,
        Err(_) => return refused("badType", Some(format), None, None),
    };
    if width == 0 || height == 0 || width > max_side || height > max_side {
        return refused("tooLarge", Some(format), Some(width), Some(height));
    }
    let mut reader = match ImageReader::new(Cursor::new(bytes)).with_guessed_format() {
        Ok(reader) => reader,
        Err(_) => return refused("badType", Some(format), None, None),
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(STICKER_MAX_ALLOC);
    reader.limits(limits);
    let Ok(image) = reader.decode() else {
        return refused("badType", Some(format), Some(width), Some(height));
    };
    let small = if image.width() > thumb_size || image.height() > thumb_size {
        image.thumbnail(thumb_size, thumb_size)
    } else {
        image
    };
    let mut out = Cursor::new(Vec::new());
    if small.write_to(&mut out, ImageFormat::Png).is_err() {
        return refused("badType", Some(format), Some(width), Some(height));
    }
    Sticker::Made {
        format,
        width,
        height,
        thumb: Thumbnail {
            width: small.width(),
            height: small.height(),
            png: out.into_inner(),
        },
    }
}

/// No image decoder in this build (the `image` feature): no sticker.
#[cfg(not(feature = "image"))]
pub(crate) fn sticker_thumbnail(_bytes: &[u8], _max_side: u32, _thumb_size: u32) -> Sticker {
    Sticker::Refused {
        reason: "badType",
        format: None,
        width: None,
        height: None,
    }
}

/// A scaled image as PNG, with its size.
pub(crate) struct Thumbnail {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) png: Vec<u8>,
}

/// The image at `location` as [`thumbnail_png`]. It is read and decoded within the limits of `convert#Image`, so an
/// image claiming huge sides is refused rather than allocated (SEC-SCR-09), and a file that is no image is not read
/// whole.
#[cfg(feature = "image")]
fn thumbnail_at(location: &str, max: u32) -> Result<Option<Thumbnail>, HostError> {
    let image = with_resources(|resources| crate::service::decode_image(resources, location))?;
    Ok(image.and_then(|image| thumbnail_png(image, max)))
}

/// `image` scaled to fit `max` by `max` (never up), as PNG.
#[cfg(feature = "image")]
fn thumbnail_png(image: ::image::DynamicImage, max: u32) -> Option<Thumbnail> {
    let small = if image.width() > max || image.height() > max {
        image.thumbnail(max, max)
    } else {
        image
    };
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, ::image::ImageFormat::Png).ok()?;
    Some(Thumbnail {
        width: small.width(),
        height: small.height(),
        png: out.into_inner(),
    })
}

/// No image decoder in this build (the `image` feature): no thumbnail.
#[cfg(not(feature = "image"))]
fn thumbnail_at(_location: &str, _max: u32) -> Result<Option<Thumbnail>, HostError> {
    Ok(None)
}

/// A whole number argument from a script, clamped to `min..=max`, else `default`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn bounded(number: f64, min: usize, max: usize, default: usize) -> usize {
    if number.is_finite() && number >= 1.0 {
        (number as usize).clamp(min, max)
    } else {
        default
    }
}

/// Log once per process that there is no PDF engine, so PDFs get no preview and no text.
fn log_no_pdf_engine() {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!("PDF files get no preview and no extracted text: there is no PDF engine (Chromium)");
    }
}

/// `makePdfPreview(source, target, maxSize, page)`: a page of the PDF at `source`, from 1 (the first by default), as a
/// PNG at `target`, no side longer than `maxSize`. Null, with no error, when there is no PDF engine or the PDF does not
/// open (logged by location). A page the PDF does not have writes nothing and is 0 by 0, with the pages there are.
fn files_pdf_preview(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let source = call.text_or_empty(0);
    let target = call.text_or_empty(1);
    let max_size = call.number(2).unwrap_or_default();
    let page = u32::try_from(bounded(call.number(3).unwrap_or_default(), 1, 1_000_000, 1)).unwrap_or(1);
    if !crate::screen::PdfRenderer::available() {
        log_no_pdf_engine();
        return Ok(Ret::Value(Value::Null));
    }
    let bytes = match read_at_most(&source, crate::document::max_bytes() as u64) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::error!(location = %source, "PDF preview not made: {err:?}");
            return Ok(Ret::Value(Value::Null));
        }
    };
    let max = u32::try_from(bounded(max_size, 16, 4096, 1024)).unwrap_or(1024);
    let preview = match pdf_page(&bytes, page, max) {
        Ok(preview) if !preview.png.is_empty() || page > preview.pages && preview.pages > 0 => preview,
        Ok(_) => {
            tracing::error!(location = %source, "PDF preview not made: the PDF has no pages");
            return Ok(Ret::Value(Value::Null));
        }
        Err(err) => {
            tracing::error!(location = %source, "PDF preview not made: {err}");
            return Ok(Ret::Value(Value::Null));
        }
    };
    if !preview.png.is_empty() {
        with_resources(|resources| resources.write_bytes(&target, &preview.png))?;
    }
    let mut map = indexmap::IndexMap::default();
    map.insert("width".to_string(), Value::I64(i64::from(preview.width)));
    map.insert("height".to_string(), Value::I64(i64::from(preview.height)));
    map.insert("pages".to_string(), Value::I64(i64::from(preview.pages)));
    map.insert("contentType".to_string(), Value::string("image/png"));
    Ok(Ret::Value(Value::Map(map)))
}

/// One page of a PDF as a PNG that fits `max` pixels, with its size and the page count; no PNG for a page it does not
/// have.
fn pdf_page(bytes: &[u8], page: u32, max: u32) -> Result<crate::screen::PdfPreview, crate::context::Error> {
    use crate::screen::{PdfPageRange, PdfRenderer, PdfStop};
    if page <= 1 {
        return PdfRenderer::preview(bytes, true, max, 0, 0);
    }
    let range = PdfPageRange {
        from: page,
        to: page,
        images: 1,
        draw_all: true,
    };
    let stop: PdfStop = std::sync::Arc::new(|| false);
    // one character of its text: with none the engine reads no page
    let mut read = PdfRenderer::pages(bytes, range, max, 1, &stop)?;
    if let Some(drawn) = read.list.pop() {
        (read.width, read.height) = png_size(&drawn.png).unwrap_or_default();
        read.png = drawn.png;
    }
    Ok(read)
}

/// The sides of a PNG by its header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let side = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    Some((side(16)?, side(20)?))
}

/// `readSheetPreview(location, sheetName, maxRows, maxCols)`: the first rows of a sheet of the spreadsheet at
/// `location`. Null when it is not a spreadsheet this build reads (logged by location).
fn files_sheet_preview(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let sheet_name = call.text_or_empty(1);
    let max_rows = call.number(2).unwrap_or_default();
    let max_cols = call.number(3).unwrap_or_default();
    let bytes = match read_at_most(&location, SHEET_MAX_BYTES as u64) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::error!(location = %location, "spreadsheet preview not made: {err:?}");
            return Ok(Ret::Value(Value::Null));
        }
    };
    let (max_rows, max_cols) = (bounded(max_rows, 1, 1000, 100), bounded(max_cols, 1, 200, 26));
    match sheet_preview(&bytes, &sheet_name, max_rows, max_cols) {
        Ok(preview) => Ok(Ret::Value(preview)),
        Err(err) => {
            tracing::error!(location = %location, "spreadsheet preview not made: {err}");
            Ok(Ret::Value(Value::Null))
        }
    }
}

#[cfg(feature = "xlsx")]
fn sheet_preview(bytes: &[u8], sheet_name: &str, max_rows: usize, max_cols: usize) -> Result<Value, String> {
    let preview = crate::service::spreadsheet::preview_rows(bytes, sheet_name, max_rows, max_cols)
        .map_err(|err| err.message().to_string())?;
    let mut map = indexmap::IndexMap::default();
    map.insert(
        "sheetNames".to_string(),
        Value::List(preview.sheet_names.into_iter().map(Value::String).collect()),
    );
    map.insert("sheetName".to_string(), Value::string(preview.sheet_name));
    map.insert(
        "rows".to_string(),
        Value::List(preview.rows.into_iter().map(Value::List).collect()),
    );
    map.insert("truncated".to_string(), Value::Bool(preview.truncated));
    Ok(Value::Map(map))
}

#[cfg(not(feature = "xlsx"))]
fn sheet_preview(_bytes: &[u8], _sheet_name: &str, _max_rows: usize, _max_cols: usize) -> Result<Value, String> {
    Err("this build reads no spreadsheets (the xlsx feature)".to_string())
}

/// The hard limits of `readSheet`, whatever its options ask: a workbook's own (1,048,576 rows, 16,384 columns, 32,767
/// characters a cell), and 64 MiB of bytes and of text.
const SHEET_MAX_ROWS: usize = 1_048_576;
const SHEET_MAX_COLUMNS: usize = 16_384;
const SHEET_MAX_CELL: usize = 32_767;
const SHEET_MAX_BYTES: usize = 64 * 1024 * 1024;

/// `readSheet(source, options)`: one sheet of the spreadsheet `source` (a location, bytes, an uploaded file or a
/// stream) as rows of text ([`crate::service::spreadsheet::sheet_text_rows`]), refused past `maxBytes` of file and the
/// row, column, cell and text limits of `options`. Null when it is not a spreadsheet this build reads.
fn files_read_sheet(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let options = match call.value_or_null(1) {
        Value::Map(map) => map,
        _ => indexmap::IndexMap::default(),
    };
    let text = |name: &str| {
        options
            .get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let number = |name: &str, max: usize| {
        let given = options
            .get(name)
            .and_then(|value| moqui_lib::object::to_plain_string(value).parse::<f64>().ok())
            .unwrap_or(0.0);
        bounded(given, 1, max, max)
    };
    let sheet_index = options
        .get("sheetIndex")
        .and_then(|value| moqui_lib::object::to_plain_string(value).parse::<f64>().ok())
        .filter(|index| index.is_finite() && *index >= 0.0)
        .map_or(0, |index| index as usize);
    let max_bytes = number("maxBytes", SHEET_MAX_BYTES);
    let bytes = match call.value_or_null(0) {
        Value::String(location) => read_at_most(&location, max_bytes as u64)?,
        other => content_bytes(other)?,
    };
    if bytes.len() > max_bytes {
        return Err(HostError::message(format!(
            "The spreadsheet is larger than {} KiB",
            max_bytes / 1024
        )));
    }
    let limits = crate::service::spreadsheet::TextLimits {
        max_rows: number("maxRows", SHEET_MAX_ROWS),
        max_columns: number("maxColumns", SHEET_MAX_COLUMNS),
        max_cell_chars: number("maxCellLength", SHEET_MAX_CELL),
        max_chars: number("maxChars", SHEET_MAX_BYTES),
    };
    let read = crate::service::spreadsheet::sheet_text_rows(&bytes, &text("sheetName"), sheet_index, limits)
        .map_err(|err| HostError::message(err.message()))?;
    let Some(read) = read else {
        return Ok(Ret::Value(Value::Null));
    };
    let mut map = indexmap::IndexMap::default();
    map.insert(
        "sheetNames".to_string(),
        Value::List(read.sheet_names.into_iter().map(Value::String).collect()),
    );
    map.insert("sheetName".to_string(), Value::string(read.sheet_name));
    map.insert(
        "rows".to_string(),
        Value::List(
            read.rows
                .into_iter()
                .map(|row| Value::List(row.into_iter().map(Value::String).collect()))
                .collect(),
        ),
    );
    map.insert(
        "rowNumbers".to_string(),
        Value::List(
            read.row_numbers
                .into_iter()
                .map(|row| Value::I64(i64::from(row)))
                .collect(),
        ),
    );
    Ok(Ret::Value(Value::Map(map)))
}

/// The bytes at `location`, read as a stream and refused once they pass `max`, so a large file is never read whole.
fn read_at_most(location: &str, max: u64) -> Result<Vec<u8>, HostError> {
    let bytes = read_prefix(location, max.saturating_add(1))?;
    if bytes.len() as u64 > max {
        return Err(HostError::message(format!(
            "The file is larger than {} KiB",
            max / 1024
        )));
    }
    Ok(bytes)
}

/// Read only a bounded prefix, even when storage gives no length.
fn read_prefix(location: &str, max: u64) -> Result<Vec<u8>, HostError> {
    use std::io::Read as _;
    let opened = with_ec(|ec| ec.factory().resource().open(location))?
        .map_err(HostError::Context)?
        .ok_or_else(|| HostError::message(format!("No file at {location}")))?;
    let mut bytes = Vec::new();
    crate::resource::source::SourceReader::from(opened.source, 0)
        .take(max)
        .read_to_end(&mut bytes)
        .map_err(|err| HostError::message(format!("{location} could not be read: {err}")))?;
    Ok(bytes)
}

fn text_prefix(location: &str, max_chars: usize) -> Result<String, HostError> {
    let bytes = read_prefix(location, (max_chars as u64).saturating_mul(4))?;
    Ok(String::from_utf8_lossy(&bytes).chars().take(max_chars).collect())
}

/// The extensions of the spreadsheets [`files_extract_text`] reads. An xls is not read (`spreadsheet_guard.rs`).
const SHEET_EXTENSIONS: [&str; 4] = ["xlsx", "xlsm", "xlsb", "ods"];
/// The pages of a PDF whose text is extracted.
const TEXT_PAGES: u32 = 50;

/// The key a file's text is kept by. A tighter input policy must apply even to a cache-only lookup, and a text that an
/// older reader gave is not used. A period is never part of a caller-supplied key, so an unscoped lookup cannot name
/// this entry.
fn text_key(cache_key: &str, extension: &str, max_chars: usize) -> String {
    let most = crate::document::max_bytes();
    if crate::document::office_text(extension) {
        format!("{cache_key}.{most}.{max_chars}.r{}", crate::document::TEXT_VERSION)
    } else if extension == "pdf" {
        format!("{cache_key}.{most}.{max_chars}")
    } else {
        cache_key.to_string()
    }
}

/// `extractText(location, cacheKey, maxChars, cacheOnly)`: the text of the PDF, spreadsheet or text file at
/// `location`, at most `maxChars`. It is kept in `runtime://tmp/file-text/<cacheKey>.txt`, or a `.none` marker when
/// the file has none or could not be read (logged by location), so it is extracted once; a spreadsheet not read for want
/// of a slot throws and keeps nothing, for the next index run to read; `clean#DriveTempFiles` removes
/// old ones. `""` when there is no text or the file is of another kind; with `cacheOnly`, null when nothing is kept yet.
fn files_extract_text(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let location = call.text_or_empty(0);
    let cache_key = call.text_or_empty(1);
    let max_chars = call.number(2).unwrap_or_default();
    let cache_only = call.bool(3).unwrap_or_default();
    if cache_key.is_empty()
        || cache_key.len() > 128
        || !cache_key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(HostError::message(
            "extractText needs a cacheKey of letters, digits, - and _",
        ));
    }
    let max_chars = bounded(max_chars, 1, 1_000_000, 100_000);
    let name = location.rsplit('/').next().unwrap_or("");
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    let limited = extension == "pdf" || crate::document::office_text(&extension);
    let cache_key = text_key(&cache_key, &extension, max_chars);
    let kept = format!("runtime://tmp/file-text/{cache_key}.txt");
    let none = format!("runtime://tmp/file-text/{cache_key}.none");
    let exists = |location: &str| with_ec(|ec| ec.factory().resource().get(location).is_ok_and(|found| found.exists()));
    if exists(&kept)? {
        if let Ok(text) = text_prefix(&kept, max_chars) {
            return Ok(Ret::Value(Value::string(text)));
        }
    }
    if exists(&none)? {
        return Ok(Ret::Value(Value::string("")));
    }
    if cache_only {
        return Ok(Ret::Value(Value::Null));
    }
    let extracted: Result<String, String> = if extension == "pdf" {
        if crate::screen::PdfRenderer::available() {
            let bytes = read_at_most(&location, crate::document::max_bytes() as u64)?;
            // A browser failure is temporary. Leave no marker so a later job can retry.
            let preview = crate::screen::PdfRenderer::preview(&bytes, false, 0, TEXT_PAGES, max_chars)
                .map_err(HostError::Context)?;
            Ok(preview.text)
        } else {
            log_no_pdf_engine();
            // The engine may become available later. Do not leave a negative cache entry.
            return Ok(Ret::Value(Value::string("")));
        }
    } else if SHEET_EXTENSIONS.contains(&extension.as_str()) {
        let bytes = read_at_most(&location, SHEET_MAX_BYTES as u64)?;
        match sheet_text(&bytes, max_chars) {
            Ok(text) => Ok(text),
            Err(SheetTextError::Busy(err)) => {
                // not read for want of a slot: nothing is kept, so the next index run reads it again
                return Err(HostError::message(format!(
                    "extractText: {location} not read now: {err}"
                )));
            }
            Err(SheetTextError::Unreadable(err)) => Err(err),
        }
    } else if crate::document::office_text(&extension) {
        let bytes = read_at_most(&location, crate::document::max_bytes() as u64)?;
        match crate::document::extracted_text(name, "", &bytes, max_chars) {
            Err(reason @ ("busy" | "timeout" | "canceled" | "limit")) => {
                return Err(HostError::message(format!(
                    "extractText: {location} not read now: {reason}"
                )))
            }
            result => result.map_err(str::to_owned),
        }
    } else if moqui_lib::resource::is_editable_text_name(name) {
        Ok(text_prefix(&location, max_chars)?)
    } else {
        return Ok(Ret::Value(Value::string("")));
    };
    let text = match extracted {
        Ok(text) if limited || SHEET_EXTENSIONS.contains(&extension.as_str()) => text.trim().to_string(),
        // Plain text previews preserve indentation and line breaks.
        Ok(text) => text,
        Err(err) => {
            tracing::error!(location = %location, "text not extracted: {err}");
            String::new()
        }
    };
    let (target, bytes) = if text.is_empty() {
        (&none, Vec::new())
    } else {
        (&kept, text.as_bytes().to_vec())
    };
    if let Err(err) = with_ec(|ec| ec.factory().resource().write_bytes(target, &bytes))? {
        tracing::warn!(location = %location, "extracted text not kept at {target}: {err}");
    }
    Ok(Ret::Value(Value::string(text)))
}

/// Why a spreadsheet's text was not read: for want of a slot (`Busy`: try again later, record nothing), or because the
/// file does not read (`Unreadable`: it has no text to find).
#[derive(Debug)]
pub(super) enum SheetTextError {
    // a build without spreadsheets reads none, so is never short of a slot
    #[cfg_attr(not(feature = "xlsx"), allow(dead_code))]
    Busy(String),
    Unreadable(String),
}

#[cfg(feature = "xlsx")]
pub(super) fn sheet_text(bytes: &[u8], max_chars: usize) -> Result<String, SheetTextError> {
    crate::service::spreadsheet::sheet_text(bytes, max_chars).map_err(|err| {
        if crate::service::spreadsheet::is_slot_busy(&err) {
            SheetTextError::Busy(err.message().to_string())
        } else {
            SheetTextError::Unreadable(err.message().to_string())
        }
    })
}

#[cfg(not(feature = "xlsx"))]
pub(super) fn sheet_text(_bytes: &[u8], _max_chars: usize) -> Result<String, SheetTextError> {
    Err(SheetTextError::Unreadable(
        "this build reads no spreadsheets (the xlsx feature)".to_string(),
    ))
}

/// A zip of the files at the entries' locations, each under its `path`, written to `target`. An entry that cannot be
/// read is reported and left out; the others are still written.
/// `writeZip(target, entries)`: the zip is built in a file under `runtime/tmp/drive-zip/.building`, each entry copied
/// from its source a window at a time, so neither a file nor the archive is ever whole in memory (SEC-BOS-83: a share
/// link's folder zip). A `runtime://` target is the part file renamed into place, so a reader never sees a part-written
/// zip and nothing is copied; another target is written from the file. The part file never stays. A file that cannot
/// be read is left out and reported.
fn files_write_zip(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let target = call.text_or_empty(0);
    no_effect(&target)?;
    let files: Vec<(String, String, bool)> = entries_of(call.value_or_null(1))
        .iter()
        .map(|item| {
            let stored = matches!(item.get("stored"), Some(Value::Bool(true))) || text_field(item, "stored") == "true";
            (text_field(item, "path"), text_field(item, "location"), stored)
        })
        .collect();
    // the part files' folder, through the facade's resolution of runtime://
    let building = with_resources(|resources| resources.get(BUILDING))?
        .file_path()
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| HostError::message(format!("writing the zip: {BUILDING} is not a folder on disk")))?;
    let (count, size, failures) = with_part_file(&building, |part| {
        let (count, failures) = write_zip_file(part, files, |location| {
            match with_ec(|ec| ec.factory().resource().open(location)) {
                Ok(Ok(found)) => Ok(found.map(|opened| (opened.stat.size, opened.source))),
                Ok(Err(err)) => Err(err.message().to_string()),
                Err(_) => Err(format!("no execution context to read {location}")),
            }
        })?;
        let size = std::fs::metadata(part).map_err(|err| zip_error(&err))?.len();
        let name = part.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        deliver_zip(part, &format!("{BUILDING}/{name}"), &target, size)?;
        Ok((count, size, failures))
    })?;
    let mut map = indexmap::IndexMap::default();
    map.insert("count".to_string(), Value::I64(count));
    map.insert("size".to_string(), Value::I64(i64::try_from(size).unwrap_or(i64::MAX)));
    map.insert(
        "failures".to_string(),
        Value::List(
            failures
                .into_iter()
                .map(|(path, error)| {
                    let mut failure = indexmap::IndexMap::default();
                    failure.insert("path".to_string(), Value::string(path));
                    failure.insert("error".to_string(), Value::string(error));
                    Value::Map(failure)
                })
                .collect(),
        ),
    );
    Ok(Ret::Value(Value::Map(map)))
}

fn zip_error(err: &dyn std::fmt::Display) -> HostError {
    HostError::message(format!("writing the zip: {err}"))
}

/// Run `body` with a new part file's path under `dir` (made when missing), and remove the part file afterwards whatever
/// the body did, unless the body moved it away.
fn with_part_file<T>(
    dir: &std::path::Path,
    body: impl FnOnce(&std::path::Path) -> Result<T, HostError>,
) -> Result<T, HostError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    std::fs::create_dir_all(dir).map_err(|err| zip_error(&err))?;
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = dir.join(format!("{}-{number}.part", std::process::id()));
    let result = body(&part);
    if let Err(err) = std::fs::remove_file(&part) {
        if err.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(part = %part.display(), "a zip's part file was not removed: {err}");
        }
    }
    result
}

/// Where a zip's part files are built: under the runtime directory, which `clean#DriveTempFiles` sweeps.
const BUILDING: &str = "runtime://tmp/drive-zip/.building";

/// The built zip at `part` (`part_location` its `runtime://` location) to `target`: a `runtime://` target by the
/// resource facade's rename, which resolves both paths and keeps its checks (a `#` refused, the effect fence, a WebDAV
/// lock on the target); anything else, or a rename that fails, written from the file.
fn deliver_zip(part: &std::path::Path, part_location: &str, target: &str, size: u64) -> Result<(), HostError> {
    if target.starts_with("runtime://") {
        match with_resources(|resources| resources.rename(part_location, target)) {
            Ok(()) => return Ok(()),
            Err(err) => tracing::warn!(target = %target, "a zip was not renamed into place, so it is written: {err:?}"),
        }
    }
    let mut file = std::fs::File::open(part).map_err(|err| zip_error(&err))?;
    with_resources(|resources| resources.write_from(target, &mut file, Some(size)))
}

/// Whether an entry of `size` bytes needs zip64: past `u32::MAX`, the size a plain entry header holds.
fn needs_zip64(size: u64) -> bool {
    size > u64::from(u32::MAX)
}

/// A source to read into a zip: its size and bytes, `None` when nothing is at the location, or an error.
type ZipSource = Result<Option<(u64, std::sync::Arc<dyn crate::resource::source::ByteSource>)>, String>;

/// The zip of `files` (`(path in the zip, location, stored)`) written to the file at `part`, each source `open` gives
/// read as a stream, deflated or, when stored, as it is (a map archive's tiles are compressed already): the entries
/// written and the `(path, error)` of each left out (a bad or repeated path, a file that is not there or cannot be
/// read, whole or part way, its part taken back out of the zip).
fn write_zip_file(
    part: &std::path::Path,
    files: Vec<(String, String, bool)>,
    mut open: impl FnMut(&str) -> ZipSource,
) -> Result<(i64, Vec<(String, String)>), HostError> {
    let file = std::fs::File::create(part).map_err(|err| zip_error(&err))?;
    let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut failures = Vec::new();
    let mut count = 0i64;
    let mut seen = std::collections::HashSet::new();
    for (path, location, stored) in files {
        let path = path.trim_matches('/').to_string();
        if path.is_empty() || path.split('/').any(|part| part == ".." || part == ".") || !seen.insert(path.clone()) {
            failures.push((path, "bad or repeated path in the zip".to_string()));
            continue;
        }
        let (size, source) = match open(&location) {
            Ok(Some(opened)) => opened,
            Ok(None) => {
                failures.push((path, format!("no file at {location}")));
                continue;
            }
            Err(err) => {
                tracing::error!(location = %location, "cannot read a file for a zip: {err}");
                failures.push((path, err));
                continue;
            }
        };
        let method = if stored {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        writer
            .start_file(
                path.as_str(),
                options.compression_method(method).large_file(needs_zip64(size)),
            )
            .map_err(|err| zip_error(&err))?;
        let mut reader = crate::resource::source::SourceReader::new(source);
        match std::io::copy(&mut reader, &mut writer) {
            Ok(_) => count += 1,
            Err(err) => {
                tracing::error!(location = %location, "cannot read a file for a zip: {err}");
                writer.abort_file().map_err(|err| zip_error(&err))?;
                failures.push((path, err.to_string()));
            }
        }
    }
    writer
        .finish()
        .map_err(|err| zip_error(&err))?
        .into_inner()
        .map_err(|err| zip_error(&err))?
        .sync_all()
        .map_err(|err| zip_error(&err))?;
    Ok((count, failures))
}

type GrantMac = Hmac<Sha256>;

fn grant_tag(key: &str, subject: &str, expires: i64) -> Option<String> {
    let mut mac = GrantMac::new_from_slice(key.as_bytes()).ok()?;
    mac.update(subject.as_bytes());
    mac.update(b"\n");
    mac.update(expires.to_string().as_bytes());
    Some(
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// A grant for `subject` that `check_grant` accepts with the same key until `ttl_seconds` have passed:
/// `<expiry millis>.<HMAC-SHA256 hex of subject and expiry>`. The key is a secret the holder of the grant never sees.
pub(crate) fn make_grant(key: &str, subject: &str, ttl_seconds: i64) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let expires = crate::user::now_millis().saturating_add(ttl_seconds.clamp(1, 7 * 86_400).saturating_mul(1000));
    grant_tag(key, subject, expires).map(|tag| format!("{expires}.{tag}"))
}

/// Whether `token` is a grant for `subject` with `key` that has not expired. Compared in constant time.
pub(crate) fn check_grant(key: &str, subject: &str, token: &str) -> bool {
    let Some((expires, tag)) = token.split_once('.') else {
        return false;
    };
    let Ok(expires) = expires.parse::<i64>() else {
        return false;
    };
    if key.is_empty() || expires < crate::user::now_millis() {
        return false;
    }
    let Some(expected) = grant_tag(key, subject, expires) else {
        return false;
    };
    expected.len() == tag.len()
        && expected
            .bytes()
            .zip(tag.bytes())
            .fold(0u8, |diff, (left, right)| diff | (left ^ right))
            == 0
}

fn files_make_grant(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let key = call.text_or_empty(0);
    let subject = call.text_or_empty(1);
    let ttl_seconds = call.number(2).unwrap_or_default();
    #[allow(clippy::cast_possible_truncation)]
    let ttl = if ttl_seconds.is_finite() {
        ttl_seconds as i64
    } else {
        3600
    };
    make_grant(&key, &subject, ttl)
        .map(Ret::from)
        .ok_or_else(|| HostError::message("a grant needs a key"))
}

fn files_check_grant(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let key = call.text_or_empty(0);
    let subject = call.text_or_empty(1);
    let token = call.text_or_empty(2);
    Ok(check_grant(&key, &subject, &token).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_text_prefix_honors_character_and_stream_limits() {
        let ctx = crate::context::ExecutionContextFactory::test_context();
        let _entered = ctx.enter();
        let dir = ScratchDir::new("file-text");
        let path = dir.0.join("sample.txt");
        let text = "📝é report";
        std::fs::write(&path, text).unwrap();
        let location = format!("file://{}", path.display());
        assert_eq!(text_prefix(&location, 2).unwrap(), "📝é");
        assert_eq!(read_prefix(&location, 4).unwrap(), "📝".as_bytes());
        assert!(read_at_most(&location, 4).is_err());
        assert_eq!(read_at_most(&location, text.len() as u64).unwrap(), text.as_bytes());
    }

    /// A text kept by an older reader of Office files is read anew, and that of a PDF or a workbook is not.
    #[test]
    fn a_kept_office_text_is_of_this_reader() {
        let ctx = crate::context::ExecutionContextFactory::test_context();
        let _entered = ctx.enter();
        let most = crate::document::max_bytes();
        let version = crate::document::TEXT_VERSION;
        for name in ["docx", "odt", "pptx", "odp", "epub", "rtf"] {
            assert_eq!(text_key("k", name, 4000), format!("k.{most}.4000.r{version}"), "{name}");
        }
        assert_eq!(text_key("k", "pdf", 4000), format!("k.{most}.4000"));
        for name in ["xlsx", "txt", ""] {
            assert_eq!(text_key("k", name, 4000), "k", "{name}");
        }
    }

    /// A source whose bytes fail part way, as a file whose storage goes away while it is read.
    struct FailingSource;

    impl crate::resource::source::ByteSource for FailingSource {
        fn len(&self) -> u64 {
            4 * 1024 * 1024
        }

        fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, moqui_lib::error::Error> {
            if offset == 0 {
                Ok(vec![7; max.min(1024 * 1024)])
            } else {
                Err(moqui_lib::error::Error::new("the storage went away"))
            }
        }
    }

    /// A new empty directory of its own under the system temp directory, removed when dropped.
    struct ScratchDir(std::path::PathBuf);

    impl ScratchDir {
        fn new(label: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default();
            let path = std::env::temp_dir().join(format!("moqui-zip-{label}-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn memory(bytes: &[u8]) -> ZipSource {
        let source: std::sync::Arc<dyn crate::resource::source::ByteSource> =
            std::sync::Arc::new(crate::resource::source::MemorySource::new(bytes.to_vec()));
        Ok(Some((bytes.len() as u64, source)))
    }

    /// SEC-BOS-83: a file that fails part way through the list is left out and reported, its part taken back out, and
    /// the files before and after it are in the zip, which is a whole zip.
    #[test]
    fn a_zip_leaves_out_a_file_that_fails_mid_list_and_keeps_the_others() {
        let dir = ScratchDir::new("mid-list");
        let part = dir.0.join("one.part");
        let files = vec![
            ("a.txt".to_string(), "mem:a".to_string(), false),
            ("b.bin".to_string(), "fail:b".to_string(), false),
            ("missing.txt".to_string(), "none:c".to_string(), false),
            ("c.txt".to_string(), "mem:c".to_string(), true),
            ("../out.txt".to_string(), "mem:a".to_string(), false),
        ];
        let (count, failures) = write_zip_file(&part, files, |location| match location {
            "mem:a" => memory(b"alpha"),
            "mem:c" => memory(b"gamma"),
            "fail:b" => {
                let source: std::sync::Arc<dyn crate::resource::source::ByteSource> =
                    std::sync::Arc::new(FailingSource);
                Ok(Some((4 * 1024 * 1024, source)))
            }
            _ => Ok(None),
        })
        .unwrap();
        assert_eq!(count, 2);
        let failed: Vec<&str> = failures.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(failed, ["b.bin", "missing.txt", "../out.txt"]);
        assert!(failures[0].1.contains("the storage went away"), "{failures:?}");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&part).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().unwrap().to_string())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"a.txt".to_string()) && names.contains(&"c.txt".to_string()));
        let mut text = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("c.txt").unwrap(), &mut text).unwrap();
        assert_eq!(text, "gamma");
        // an entry asked stored is not compressed, the others are deflated
        assert_eq!(
            archive.by_name("c.txt").unwrap().compression(),
            zip::CompressionMethod::Stored
        );
        assert_eq!(
            archive.by_name("a.txt").unwrap().compression(),
            zip::CompressionMethod::Deflated
        );
    }

    #[test]
    fn an_entry_past_four_gibibytes_takes_zip64() {
        assert!(!needs_zip64(u64::from(u32::MAX)));
        assert!(needs_zip64(u64::from(u32::MAX) + 1));
    }

    /// The part file never stays: removed after a body that fails as after one that succeeds.
    #[test]
    fn a_part_file_is_removed_whatever_the_build_did() {
        let dir = ScratchDir::new("part");
        let mut seen = None;
        let failed: Result<(), HostError> = with_part_file(&dir.0, |part| {
            std::fs::write(part, b"half").unwrap();
            seen = Some(part.to_path_buf());
            Err(HostError::message("the build failed"))
        });
        assert!(failed.is_err());
        assert!(!seen.unwrap().exists());
        let mut kept = None;
        with_part_file(&dir.0, |part| {
            std::fs::write(part, b"whole").unwrap();
            kept = Some(part.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert!(!kept.unwrap().exists());
    }

    #[test]
    fn a_grant_checks_with_its_key_and_subject_only() {
        let grant = make_grant("secret", "share:1", 60).unwrap();
        assert!(check_grant("secret", "share:1", &grant));
        assert!(!check_grant("other", "share:1", &grant));
        assert!(!check_grant("secret", "share:2", &grant));
        let (expires, tag) = grant.split_once('.').unwrap();
        let later: i64 = expires.parse::<i64>().unwrap() + 1000;
        assert!(
            !check_grant("secret", "share:1", &format!("{later}.{tag}")),
            "a changed expiry fails"
        );
        let past = crate::user::now_millis() - 1000;
        let stale = format!("{past}.{}", grant_tag("secret", "share:1", past).unwrap());
        assert!(!check_grant("secret", "share:1", &stale), "an expired grant fails");
        assert!(make_grant("", "share:1", 60).is_none());
        assert!(!check_grant("secret", "share:1", "nonsense"));
    }

    /// The picture in `format` of a `width` by `height` solid image.
    #[cfg(feature = "image")]
    fn picture(width: u32, height: u32, format: ::image::ImageFormat) -> Vec<u8> {
        let image = ::image::RgbImage::from_pixel(width, height, ::image::Rgb([200, 30, 30]));
        let mut out = Cursor::new(Vec::new());
        ::image::DynamicImage::ImageRgb8(image)
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    /// A sticker's picture (plans/archive/Comms-Messaging.md §18.3 phase 20): its type from its bytes, its sides from its header
    /// before any decode (a tiny PNG claiming 100,000 px a side is refused unread), within the sticker's limits.
    #[cfg(feature = "image")]
    #[test]
    fn a_sticker_is_checked_by_its_bytes_and_its_header_before_it_is_decoded() {
        let Sticker::Made {
            format,
            width,
            height,
            thumb,
        } = sticker_thumbnail(&picture(300, 150, ::image::ImageFormat::Png), 512, 128)
        else {
            panic!("a PNG sticker")
        };
        assert_eq!((format, width, height), ("png", 300, 150));
        assert_eq!((thumb.width, thumb.height), (128, 64));
        assert!(matches!(
            sticker_thumbnail(&picture(8, 8, ::image::ImageFormat::Gif), 512, 128),
            Sticker::Made { format: "gif", .. }
        ));
        // a JPEG or a BMP, whatever it is named, is no sticker
        for format in [::image::ImageFormat::Jpeg, ::image::ImageFormat::Bmp] {
            assert!(matches!(
                sticker_thumbnail(&picture(8, 8, format), 512, 128),
                Sticker::Refused { reason: "badType", .. }
            ));
        }
        assert!(matches!(
            sticker_thumbnail(b"<svg xmlns='http://www.w3.org/2000/svg'/>", 512, 128),
            Sticker::Refused { reason: "badType", .. }
        ));
        assert!(matches!(
            sticker_thumbnail(&picture(600, 10, ::image::ImageFormat::Png), 512, 128),
            Sticker::Refused {
                reason: "tooLarge",
                width: Some(600),
                ..
            }
        ));
        // a decompression bomb: a header claiming 100,000 by 100,000 px and almost no data, refused from its header
        let mut bomb = picture(1, 1, ::image::ImageFormat::Png);
        bomb[16..20].copy_from_slice(&100_000_u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&100_000_u32.to_be_bytes());
        let crc = bomb[12..29].iter().fold(0xffff_ffff_u32, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |c, _| {
                if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                }
            })
        }) ^ 0xffff_ffff;
        bomb[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(bomb.len() < 200, "{}", bomb.len());
        assert!(matches!(
            sticker_thumbnail(&bomb, 512, 128),
            Sticker::Refused {
                reason: "tooLarge",
                width: Some(100_000),
                ..
            }
        ));
    }

    #[cfg(feature = "image")]
    #[test]
    fn a_thumbnail_fits_the_box_and_keeps_the_aspect() {
        let image = ::image::RgbImage::from_pixel(400, 200, ::image::Rgb([10, 120, 200]));
        let made = thumbnail_png(::image::DynamicImage::ImageRgb8(image), 100).unwrap();
        assert_eq!((made.width, made.height), (100, 50));
        assert!(made.png.starts_with(b"\x89PNG"));
    }
}
