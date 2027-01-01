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

//! Archive and digest helpers for scripts that move data in and out of the system: exports with checksums and imports
//! of operator-supplied archives. Each reads its source as a stream, so a large file is never held in memory whole.
//! Hidden functions of the tools shim, which puts them on `ec.resource`:
//!
//! ```text
//! ec.resource.digest(location, "sha256" | "sha1")            -> lower-case hex of the file's bytes
//! ec.resource.digestText(text, "sha256" | "sha1")            -> lower-case hex of the text's UTF-8 bytes: a stable key
//!     for a value too long to be a key itself
//! ec.resource.hmac(key, message, "hex" | "base64url")         -> HMAC-SHA256 of the message's UTF-8 bytes with the key's,
//!     lower-case hex (or unpadded base64url): the same value for the same key and message, refused without a key
//! ec.resource.gunzip(source, target, maxBytes)                 -> bytes written; refused past maxBytes, before anything is written
//! ec.resource.extractArchive(source, targetDir, limits)        -> {entries: [{path, size}], folders: [path], skipped: [{path, reason}]}
//!     a zip, or a tar, gzip-compressed or not, at a location or as a stream; regular files only, no absolute or parent
//!     paths, a '#' in a name as '_', limits {maxBytes, maxEntries, entries: [path or file name]}: the archive is read
//!     through first, and one past a limit, or with none of the entries asked for, is refused with nothing written;
//!     folders are those it names, which are not made
//! ec.resource.readLines(location, offset, maxLines, maxBytes)  -> {lines, nextOffset, done}
//!     lines from a byte offset, so a long file is read in checkpointed pieces
//! ec.resource.writeTarGz(target, [{path, location}])            -> entries written
//!     a gzip-compressed tar of files, the tar counterpart of writeZip
//! ```

use std::io::Read;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::{method, with_ec, Call, HostError, Method, Ret};
use crate::resource::arrival::{zip_says_files, Seekable};
use crate::resource::source::{ByteSource, SourceReader};

/// The archive functions of the tools shim.
pub(super) static METHODS: &[Method] = &[
    method!("tools", "resourceDigest", [Text, Text], resource_digest),
    method!("tools", "textDigest", [Text, Text], None, leaf, text_digest),
    method!("tools", "textHmac", [Text, Text, Text], None, leaf, text_hmac),
    method!("tools", "resourceGunzip", [Text, Text, Number], resource_gunzip),
    method!(
        "tools",
        "resourceExtractArchive",
        [Value, Text, OptValue],
        resource_extract_archive
    ),
    method!(
        "tools",
        "resourceReadLines",
        [Text, Number, Number, Number],
        resource_read_lines
    ),
    method!("tools", "resourceWriteTarGz", [Text, Value], resource_write_tar_gz),
];

/// The source at a location as a reader from `offset`, or an error naming the location when it is not there.
fn reader_at(location: &str, offset: u64) -> Result<crate::resource::source::SourceReader, HostError> {
    let opened = with_ec(|ec| ec.factory().resource().open(location))?
        .map_err(HostError::Context)?
        .ok_or_else(|| HostError::message(format!("no file at {location}")))?;
    Ok(crate::resource::source::SourceReader::from(opened.source, offset))
}

/// A reader that fails once more than `limit` bytes pass through it, so an archive cannot expand without bound.
struct Limited<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buf)?;
        if count as u64 > self.left {
            return Err(std::io::Error::other("the expanded data passes the size limit"));
        }
        self.left -= count as u64;
        Ok(count)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unknown_digest(other: &str) -> HostError {
    HostError::message(format!("unknown digest {other}: use sha256 or sha1"))
}

fn resource_digest(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use sha2::Digest;
    let location = call.text_or_empty(0);
    let algorithm = call.text_or_empty(1);
    let mut reader = reader_at(&location, 0)?;
    let mut buffer = vec![0u8; 64 * 1024];
    let read = |reader: &mut crate::resource::source::SourceReader, buffer: &mut [u8]| {
        reader
            .read(buffer)
            .map_err(|err| HostError::message(format!("cannot read {location}: {err}")))
    };
    match algorithm.as_str() {
        "sha256" => {
            let mut hasher = sha2::Sha256::new();
            loop {
                let count = read(&mut reader, &mut buffer)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
            }
            Ok(hex(&hasher.finalize()).into())
        }
        "sha1" => {
            let mut hasher = sha1::Sha1::new();
            loop {
                let count = read(&mut reader, &mut buffer)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
            }
            Ok(hex(&hasher.finalize()).into())
        }
        other => Err(unknown_digest(other)),
    }
}

fn text_digest(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use sha2::Digest;
    let text = call.text_or_empty(0);
    match call.text(1).unwrap_or_default() {
        "sha256" => Ok(hex(&sha2::Sha256::digest(text.as_bytes())).into()),
        "sha1" => Ok(hex(&sha1::Sha1::digest(text.as_bytes())).into()),
        other => Err(unknown_digest(other)),
    }
}

/// HMAC-SHA256 (RFC 2104) of `message` with `key`.
fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    use hmac::{KeyInit, Mac};
    // HMAC takes a key of any length, so making the MAC cannot fail
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

fn text_hmac(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use base64::Engine;
    let key = call.text_or_empty(0);
    if key.is_empty() {
        return Err(HostError::message("an hmac needs a key"));
    }
    let tag = hmac_sha256(key.as_bytes(), call.text_or_empty(1).as_bytes());
    match call.text(2).unwrap_or_default() {
        "" | "hex" => Ok(hex(&tag).into()),
        "base64url" => Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(tag).into()),
        other => Err(HostError::message(format!(
            "unknown encoding {other}: use hex or base64url"
        ))),
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn resource_gunzip(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let source = call.text_or_empty(0);
    let target = call.text_or_empty(1);
    let max_bytes = call.number(2).unwrap_or_default();
    let limit = max_bytes.max(0.0) as u64;
    let expanded = || -> Result<_, HostError> {
        Ok(Limited {
            inner: flate2::read::GzDecoder::new(reader_at(&source, 0)?),
            left: limit,
        })
    };
    // a gzip stream does not say how large it is: read through once, so one past the limit writes nothing
    std::io::copy(&mut expanded()?, &mut std::io::sink())
        .map_err(|err| HostError::message(format!("cannot expand {source}: {err}")))?;
    let mut limited = expanded()?;
    let written = with_ec(|ec| ec.factory().resource().write_from(&target, &mut limited, None))?;
    written.map_err(|err| HostError::message(format!("cannot expand {source}: {}", err.message())))?;
    Ok(Value::F64((limit - limited.left) as f64).into())
}

/// Whether Windows takes a part of a path for something else than a file of that name: a stream of another file
/// (`a.txt:b`), a device whatever the extension (`nul.txt`), or the name without the dots and spaces at its end.
fn windows_misreads(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = ["COM", "LPT"]
        .iter()
        .filter_map(|device| stem.strip_prefix(device))
        .any(|number| number.len() == 1 && number.bytes().all(|byte| byte.is_ascii_digit()));
    part.contains(':')
        || part.ends_with(['.', ' '])
        || numbered
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
}

/// The relative path of an archive's entry when it is safe to write under the target: plain names only.
fn safe_path(path: &std::path::Path) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            std::path::Component::Normal(name) => {
                let name = name.to_str()?;
                if cfg!(windows) && windows_misreads(name) {
                    return None;
                }
                parts.push(name.to_string());
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// The number a value is, as a script number reads: none for anything else.
#[allow(clippy::cast_precision_loss)]
fn number_of(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::I32(number) => Some(f64::from(*number)),
        Value::I64(number) => Some(*number as f64),
        Value::F64(number) => Some(*number),
        _ => None,
    }
}

/// The content of an archive, by its location or as a stream, and what to call it in an error.
fn archive_content(call: &Call<'_>) -> Result<(String, Arc<dyn ByteSource>), HostError> {
    let given = call.value_or_null(0);
    if let Some(source) = super::files::content_source(&given)? {
        return Ok(("the archive".to_string(), source));
    }
    let location = moqui_lib::object::to_plain_string(&given);
    let opened = with_ec(|ec| ec.factory().resource().open(&location))?
        .map_err(HostError::Context)?
        .ok_or_else(|| HostError::message(format!("no file at {location}")))?;
    Ok((location, opened.source))
}

/// The tar a content is, gunzipped when it starts as a gzip does whatever its name, which fails past `max_bytes`.
fn tar_of(content: &Arc<dyn ByteSource>, is_gzip: bool, max_bytes: u64) -> tar::Archive<Limited<Box<dyn Read>>> {
    let reader = SourceReader::new(Arc::clone(content));
    let inner: Box<dyn Read> = if is_gzip {
        Box::new(flate2::read::GzDecoder::new(reader))
    } else {
        Box::new(reader)
    };
    tar::Archive::new(Limited { inner, left: max_bytes })
}

fn tar_entries<'a>(
    source: &str,
    archive: &'a mut tar::Archive<Limited<Box<dyn Read>>>,
) -> Result<tar::Entries<'a, Limited<Box<dyn Read>>>, HostError> {
    archive
        .entries()
        .map_err(|err| HostError::message(format!("{source} is not a tar archive: {err}")))
}

/// What unpacking writes to, and what it says it did.
struct Unpacking {
    source: String,
    base: String,
    max_bytes: u64,
    max_entries: usize,
    /// The entries to unpack, each a path or a file name; all of them when empty.
    wanted: Vec<String>,
    written: Vec<Value>,
    folders: indexmap::IndexSet<String>,
    skipped: Vec<Value>,
}

impl Unpacking {
    /// The path of an entry as it is written: a `#`, where a location would stop, is `_`, as in an uploaded file's name.
    fn path(path: &std::path::Path) -> Option<String> {
        safe_path(path).map(|path| path.replace('#', "_"))
    }

    /// Whether an entry is one to unpack, by its path or its file name: as the archive has it, or as it is written.
    fn is_wanted(&self, raw: &str, path: Option<&str>) -> bool {
        let is_named = |name: &str| {
            let file_name = name.rsplit('/').next().unwrap_or(name);
            self.wanted.iter().any(|want| want == name || want == file_name)
        };
        self.wanted.is_empty() || is_named(raw) || path.is_some_and(is_named)
    }

    /// Refuse an archive with none of the entries asked for: `is_found` when it has one, `is_usable` when one can be written.
    fn check_wanted(&self, is_found: bool, is_usable: bool) -> Result<(), HostError> {
        if self.wanted.is_empty() || is_usable {
            return Ok(());
        }
        let usable = if is_found { "usable " } else { "" };
        Err(HostError::message(format!(
            "{} has no {usable}entry named {}",
            self.source,
            self.wanted.join(", ")
        )))
    }

    /// The name of a tar's entry, and the path it is written to when it is safe.
    fn tar_names(entry: &tar::Entry<'_, impl Read>) -> (String, Option<String>) {
        let path = entry.path().ok();
        let raw = path.as_ref().map(|path| path.to_string_lossy().to_string());
        (raw.unwrap_or_default(), path.and_then(|path| Self::path(&path)))
    }

    fn skip(&mut self, path: String, reason: &str) {
        let mut map = indexmap::IndexMap::default();
        map.insert("path".to_string(), Value::String(path));
        map.insert("reason".to_string(), Value::string(reason));
        self.skipped.push(Value::Map(map));
    }

    #[allow(clippy::cast_possible_wrap)]
    fn write(&mut self, path: String, content: &mut dyn Read, size: u64) -> Result<(), HostError> {
        let location = format!("{}/{path}", self.base);
        with_ec(|ec| ec.factory().resource().write_from(&location, content, Some(size)))?
            .map_err(|err| HostError::message(format!("cannot write {path}: {}", err.message())))?;
        let mut map = indexmap::IndexMap::default();
        map.insert("path".to_string(), Value::String(path));
        map.insert("size".to_string(), Value::I64(size as i64));
        self.written.push(Value::Map(map));
        Ok(())
    }

    fn unreadable(&self, err: impl std::fmt::Display) -> HostError {
        HostError::message(format!("cannot read {}: {err}", self.source))
    }

    fn too_many(&self) -> HostError {
        HostError::message(format!(
            "{} is not unpacked: it has more than {} files",
            self.source, self.max_entries
        ))
    }

    fn tar(&mut self, content: &Arc<dyn ByteSource>, is_gzip: bool) -> Result<(), HostError> {
        // the whole archive is read once for its count and size, so one past a limit has written nothing (ASVS 5.2.3)
        let mut count = 0_usize;
        let (mut is_found, mut is_usable) = (false, false);
        let mut archive = tar_of(content, is_gzip, self.max_bytes);
        for entry in tar_entries(&self.source, &mut archive)? {
            let entry = entry.map_err(|err| self.unreadable(err))?;
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                continue;
            }
            count += 1;
            if count > self.max_entries {
                return Err(self.too_many());
            }
            let (raw, path) = Self::tar_names(&entry);
            if self.is_wanted(&raw, path.as_deref()) {
                is_found = true;
                is_usable |= kind.is_file() && path.is_some();
            }
        }
        self.check_wanted(is_found, is_usable)?;
        let mut archive = tar_of(content, is_gzip, self.max_bytes);
        for entry in tar_entries(&self.source, &mut archive)? {
            let mut entry = entry.map_err(|err| self.unreadable(err))?;
            let (raw, path) = Self::tar_names(&entry);
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                if self.wanted.is_empty() {
                    self.folders.extend(path);
                }
            } else if !self.is_wanted(&raw, path.as_deref()) {
                // not asked for
            } else if !kind.is_file() {
                self.skip(raw, "not a regular file");
            } else if let Some(path) = path {
                let size = entry.size();
                self.write(path, &mut entry, size)?;
            } else {
                self.skip(raw, "an absolute or parent path");
            }
        }
        Ok(())
    }

    /// As a tar: what the zip says of itself first, then each file is read through, and only then is one written.
    fn zip(&mut self, content: &Arc<dyn ByteSource>) -> Result<(), HostError> {
        // the directory is held in memory, so how long it says it is comes first; folders are entries of it too
        let said = zip_says_files(content).map_err(|err| self.unreadable(err))?;
        if said > (self.max_entries as u64).saturating_mul(2) {
            return Err(self.too_many());
        }
        let mut archive = zip::ZipArchive::new(Seekable::buffered(content)).map_err(|err| self.unreadable(err))?;
        if archive.has_duplicate_names() {
            return Err(self.unreadable("two of its files have one name"));
        }
        let mut files: indexmap::IndexMap<String, (usize, u64)> = indexmap::IndexMap::new();
        let mut total = 0_u64;
        let mut is_found = false;
        for at in 0..archive.len() {
            let entry = archive.by_index_data(at).map_err(|err| self.unreadable(err))?;
            // some programs of Windows write its own separator
            let raw = entry.name().map_err(|err| self.unreadable(err))?.replace('\\', "/");
            let path = Self::path(std::path::Path::new(&raw));
            if !self.wanted.is_empty() {
                if raw.ends_with('/') || !self.is_wanted(&raw, path.as_deref()) {
                    continue;
                }
                is_found = true;
            }
            if entry.is_symlink() {
                self.skip(raw, "not a regular file");
            } else if raw.ends_with('/') {
                self.folders.extend(path);
            } else if entry.encrypted() {
                return Err(self.unreadable("it is protected by a password"));
            } else if let Some(path) = path {
                total = total.saturating_add(entry.size());
                if files.insert(path, (at, entry.size())).is_some() {
                    return Err(self.unreadable("two of its files have one name"));
                }
            } else {
                self.skip(raw, "an absolute or parent path");
            }
        }
        self.check_wanted(is_found, !files.is_empty())?;
        if files.len() > self.max_entries {
            return Err(self.too_many());
        }
        if total > self.max_bytes {
            return Err(self.unreadable("the expanded data passes the size limit"));
        }
        let mut left = self.max_bytes;
        for (at, size) in files.values() {
            let inner = archive.by_index(*at).map_err(|err| self.unreadable(err))?;
            let mut limited = Limited { inner, left };
            let read = std::io::copy(&mut limited, &mut std::io::sink()).map_err(|err| self.unreadable(err))?;
            if read != *size {
                return Err(self.unreadable("a file is not as long as it says"));
            }
            left = limited.left;
        }
        for (path, (at, size)) in files {
            let mut entry = archive.by_index(at).map_err(|err| self.unreadable(err))?;
            self.write(path, &mut entry, size)?;
        }
        Ok(())
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn resource_extract_archive(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let (source, content) = archive_content(call)?;
    let target = call.text_or_empty(1);
    let limits = match call.value(2) {
        Some(Value::Map(map)) => Some(map.clone()),
        _ => None,
    };
    let limit = |name: &str, default: f64| number_of(limits.as_ref().and_then(|map| map.get(name))).unwrap_or(default);
    let wanted = match limits.as_ref().and_then(|map| map.get("entries")) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::List(names)) => names.iter().map(moqui_lib::object::to_plain_string).collect(),
        Some(_) => return Err(HostError::message("the entries to unpack must be a list of names")),
    };
    let mut unpacking = Unpacking {
        source,
        base: target.trim_end_matches('/').to_string(),
        max_bytes: limit("maxBytes", 4.0 * 1024.0 * 1024.0 * 1024.0).max(0.0) as u64,
        max_entries: limit("maxEntries", 1_000_000.0).max(0.0) as usize,
        wanted,
        written: Vec::new(),
        folders: indexmap::IndexSet::new(),
        skipped: Vec::new(),
    };
    let head = content
        .read_at(0, 4)
        .map_err(|err| unpacking.unreadable(err.message()))?;
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        unpacking.zip(&content)?;
    } else {
        unpacking.tar(&content, head.starts_with(&[0x1f, 0x8b]))?;
    }
    let folders = unpacking.folders.into_iter().map(Value::String).collect();
    let mut result = indexmap::IndexMap::default();
    result.insert("entries".to_string(), Value::List(unpacking.written));
    result.insert("folders".to_string(), Value::List(folders));
    result.insert("skipped".to_string(), Value::List(unpacking.skipped));
    Ok(Value::Map(result).into())
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_possible_wrap)]
fn resource_read_lines(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use std::io::BufRead;
    let location = call.text_or_empty(0);
    let start = call.number(1).unwrap_or_default().max(0.0) as u64;
    let max_lines = call.number(2).unwrap_or_default().max(1.0) as usize;
    let max_bytes = call.number(3).unwrap_or_default().max(1.0) as u64;
    let mut reader = reader_at(&location, start)?;
    let mut lines = Vec::new();
    let mut current = Vec::new();
    let mut consumed = 0u64;
    let mut done = false;
    let mut buffered = std::io::BufReader::with_capacity(256 * 1024, &mut reader);
    'read: loop {
        let available = buffered
            .fill_buf()
            .map_err(|err| HostError::message(format!("cannot read {location}: {err}")))?;
        if available.is_empty() {
            if !current.is_empty() {
                lines.push(Value::String(String::from_utf8_lossy(&current).into_owned()));
                current.clear();
            }
            done = true;
            break;
        }
        let mut used = 0;
        for &b in available {
            used += 1;
            if b == b'\n' {
                if current.last() == Some(&b'\r') {
                    current.pop();
                }
                lines.push(Value::String(String::from_utf8_lossy(&current).into_owned()));
                current.clear();
                if lines.len() >= max_lines || consumed + used as u64 >= max_bytes {
                    buffered.consume(used);
                    consumed += used as u64;
                    break 'read;
                }
            } else {
                current.push(b);
                // One line may not grow without bound: a file with no line breaks is refused, not read whole.
                if current.len() as u64 > max_bytes {
                    return Err(HostError::message(format!(
                        "a line of {location} passes the {max_bytes}-byte limit"
                    )));
                }
            }
        }
        buffered.consume(used);
        consumed += used as u64;
    }
    let mut result = indexmap::IndexMap::default();
    result.insert("lines".to_string(), Value::List(lines));
    result.insert("nextOffset".to_string(), Value::I64((start + consumed) as i64));
    result.insert("done".to_string(), Value::Bool(done));
    Ok(Value::Map(result).into())
}

/// The text of a field of an entry, as the script gave it.
fn entry_text(entry: &Value, name: &str) -> String {
    match entry {
        Value::Map(map) => map
            .get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn resource_write_tar_gz(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let target = call.text_or_empty(0);
    let entries = match call.value(1) {
        Some(Value::List(items)) => items.clone(),
        _ => Vec::new(),
    };
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let mut count = 0f64;
    for item in &entries {
        let path = entry_text(item, "path");
        let location = entry_text(item, "location");
        let Some(path) = safe_path(std::path::Path::new(&path)) else {
            return Err(HostError::message(format!("{path} is not a relative path")));
        };
        let bytes = with_ec(|ec| ec.factory().resource().get(&location))?
            .and_then(|found| found.read_bytes())
            .map_err(HostError::Context)?;
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, &path, bytes.as_slice())
            .map_err(|err| HostError::message(format!("cannot add {path}: {err}")))?;
        count += 1.0;
    }
    let encoder = builder
        .into_inner()
        .map_err(|err| HostError::message(format!("cannot finish the archive: {err}")))?;
    let bytes = encoder
        .finish()
        .map_err(|err| HostError::message(format!("cannot finish the archive: {err}")))?;
    let written = with_ec(|ec| ec.factory().resource().write_bytes(&target, &bytes))?;
    written.map_err(|err| HostError::message(err.message()))?;
    Ok(Value::F64(count).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231's HMAC-SHA256 test cases 1, 2 and 6 (a key longer than the block).
    #[test]
    fn hmac_sha256_matches_rfc_4231() {
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    /// A part of a path that Windows would write somewhere else is known there; an ordinary name is not taken for one.
    #[test]
    fn names_windows_reads_as_something_else() {
        for name in ["a.txt:b", "nul.txt", "Com1", "LPT9.log", "a.", "a "] {
            assert!(windows_misreads(name), "{name}");
        }
        for name in ["a.txt", "console.log", "com10", "comma", ".hidden", "null", "é1"] {
            assert!(!windows_misreads(name), "{name}");
        }
    }
}
