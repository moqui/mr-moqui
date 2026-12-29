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

//! The module's chunked streaming cipher calls ([`crate::stream`]): a browser, an app or a command seals and opens
//! binary objects piece by piece through `ops::Session`, and reads byte ranges of them.
//!
//! The session holds the encryptor and the decryptor. A start answers the stream's id, which each call after it names:
//! `stream_encrypt_start`, `_update` as often as wanted and `_finish`, and the same for `stream_decrypt`. So a header is
//! made with its encryptor and is for that one pass: no call takes a header to seal with, and none names a chunk. A
//! stream is out of the session once it finished, a call that names it failed, `stream_drop` was called, the session
//! locked or its vault key was forgotten, or [`MAX_OPEN`] others were used since; dropping it clears its keys and what it
//! kept of the plaintext. It cannot be taken up again: what is sealed again begins with a new header.
//!
//! Callers supply either a direct 32-byte hex `"key"` (scrubbed after the call) or an open vault
//! item reference (`vault_id`, `key_version`, `item_id`, `wrapped_item_key`, optional `label`) so
//! the item key stays inside the module's memory.
//!
//! `aad` says what the stream is (which file of which record, and its version): the server that keeps the
//! streams of one key could give one for another, and only what `aad` names tells them apart.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::shapes::{bytes_of, label_of, str_of, u64_of};
use super::Session;
use crate::keys::Key32;
use crate::rng::Rng;
use crate::stream::{self, ChunkedDecryptor, ChunkedEncryptor, StreamHeader, DEFAULT_CHUNK_SIZE, HEADER_LEN, TAG_LEN};
use crate::text::{hex, unhex};
use crate::vault::{self, ItemRef};
use crate::Error;

/// The streams a session holds side by side, each with at most one chunk. A start past them gives up the one not used
/// for the longest: a page that left a stream half way is not kept from beginning others.
pub(super) const MAX_OPEN: usize = 16;

/// What a call is told that names a stream the session does not hold.
pub const NO_STREAM: &str = "that stream is not open: it ended or failed, or the vault locked. Begin a new one";

/// The vault key version a stream's item key was opened by.
type Slot = (String, u64);

/// A stream under way, on the heap, so its keys stay where they are cleared when it is dropped.
enum Pass {
    Encrypt(Box<ChunkedEncryptor>),
    Decrypt(Box<ChunkedDecryptor>),
}

struct Held {
    pass: Pass,
    slot: Option<Slot>,
    used: u64,
}

/// The session's streams under way, by id.
#[derive(Default)]
pub(super) struct Streams {
    held: BTreeMap<String, Held>,
    /// Counts the calls, for which stream was used last.
    calls: u64,
}

impl Streams {
    /// Holds a new stream; answers its id, random so that no id of an earlier stream names it.
    fn add(&mut self, pass: Pass, slot: Option<Slot>, rng: &mut dyn Rng) -> String {
        while self.held.len() >= MAX_OPEN {
            let oldest = self.held.iter().min_by_key(|(_, held)| held.used);
            let Some(id) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            self.held.remove(&id);
        }
        let mut id = [0_u8; 16];
        rng.fill(&mut id);
        let id = hex(&id);
        self.put(id.clone(), Held { pass, slot, used: 0 });
        id
    }

    fn put(&mut self, id: String, mut held: Held) {
        self.calls += 1;
        held.used = self.calls;
        self.held.insert(id, held);
    }

    /// Takes a stream out for one call, which puts it back only when it went well.
    fn take(&mut self, args: &Value) -> Result<(String, Held), Error> {
        self.held
            .remove_entry(str_of(args, "stream")?)
            .ok_or(Error::Refused(NO_STREAM))
    }

    /// Drops the streams whose item key a vault key version opened.
    pub(super) fn forget(&mut self, slot: &Slot) {
        self.held.retain(|_, held| held.slot.as_ref() != Some(slot));
    }

    pub(super) fn clear(&mut self) {
        self.held.clear();
    }
}

fn optional_aad(args: &Value) -> Result<Vec<u8>, Error> {
    match args.get("aad") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(text)) => unhex(text),
        Some(_) => Err(Error::Format("aad")),
    }
}

fn optional_chunk_size(args: &Value) -> Result<u32, Error> {
    match args.get("chunk_size") {
        None | Some(Value::Null) => Ok(DEFAULT_CHUNK_SIZE),
        Some(val) => {
            let n = val.as_u64().ok_or(Error::Format("chunk_size"))?;
            u32::try_from(n).map_err(|_| Error::Format("chunk_size"))
        }
    }
}

fn optional_u64(args: &Value, name: &'static str) -> Result<Option<u64>, Error> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(val) => Ok(Some(val.as_u64().ok_or(Error::Format(name))?)),
    }
}

/// The bytes of `name`, none when the call leaves it out.
fn optional_bytes(args: &Value, name: &'static str) -> Result<Vec<u8>, Error> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(_) => bytes_of(args, name),
    }
}

fn header_json(header: &StreamHeader) -> Result<Value, Error> {
    let encoded = header.to_bytes()?;
    Ok(json!({
        "header": hex(&encoded),
        "version": header.version,
        "chunk_size": header.chunk_size,
        "base_nonce": hex(&header.base_nonce),
        "total_plaintext_len": header.total_plaintext_len,
        "header_len": HEADER_LEN,
        "ciphertext_chunk_stride": header.ciphertext_chunk_stride(),
        "chunk_count": header.chunk_count(),
        "ciphertext_len": header.ciphertext_len(),
    }))
}

impl Session {
    /// Resolves a 32-byte key from either an explicit hex `"key"` or an open vault item key, then with the vault key
    /// version that opened it.
    fn resolve_stream_key(&self, args: &Value) -> Result<(Key32, Option<Slot>), Error> {
        if args.get("key").is_some() {
            let raw = Zeroizing::new(bytes_of(args, "key")?);
            return Ok((Key32::from_slice(&raw)?, None));
        }
        let item = ItemRef {
            vault_id: str_of(args, "vault_id")?,
            item_id: str_of(args, "item_id")?,
            key_version: u64_of(args, "key_version")?,
            label: label_of(args)?,
        };
        let vault_key = self.vault_key(item.vault_id, item.key_version)?;
        let key = vault::unwrap_item_key(vault_key, &bytes_of(args, "wrapped_item_key")?, item)?;
        Ok((key, Some((item.vault_id.to_string(), item.key_version))))
    }

    /// `stream_encrypt_start`: a new stream to seal, with its new header, which goes in front of the ciphertext.
    pub(super) fn stream_encrypt_start(&mut self, args: &Value, rng: &mut dyn Rng) -> Result<Value, Error> {
        let (key, slot) = self.resolve_stream_key(args)?;
        let aad = optional_aad(args)?;
        let total = optional_u64(args, "total_plaintext_len")?;
        let encryptor = Box::new(ChunkedEncryptor::new(
            &key,
            &aad,
            optional_chunk_size(args)?,
            total,
            rng,
        )?);
        let mut answer = header_json(encryptor.header())?;
        answer["stream"] = Value::String(self.streams.add(Pass::Encrypt(encryptor), slot, rng));
        Ok(answer)
    }

    /// `stream_encrypt_update`: the next bytes of the plaintext, as many as the caller has; answers the chunks they fill.
    pub(super) fn stream_encrypt_update(&mut self, args: &Value) -> Result<Value, Error> {
        let (id, mut held) = self.streams.take(args)?;
        let ciphertext = seal_next(&mut held.pass, &Zeroizing::new(bytes_of(args, "plaintext")?))?;
        self.streams.put(id, held);
        Ok(json!({ "ciphertext": hex(&ciphertext) }))
    }

    /// `stream_encrypt_finish`: the last bytes, if any are left; answers the last chunks and ends the stream.
    pub(super) fn stream_encrypt_finish(&mut self, args: &Value) -> Result<Value, Error> {
        let (_, mut held) = self.streams.take(args)?;
        let mut ciphertext = seal_next(&mut held.pass, &Zeroizing::new(optional_bytes(args, "plaintext")?))?;
        if let Pass::Encrypt(encryptor) = &mut held.pass {
            encryptor.finish(&mut ciphertext)?;
        }
        Ok(json!({ "ciphertext": hex(&ciphertext) }))
    }

    /// `stream_decrypt_start`: a stream to open from its first chunk on, by its header.
    pub(super) fn stream_decrypt_start(&mut self, args: &Value, rng: &mut dyn Rng) -> Result<Value, Error> {
        let (key, slot) = self.resolve_stream_key(args)?;
        let aad = optional_aad(args)?;
        let header = bytes_of(args, "header")?;
        let decryptor = Box::new(ChunkedDecryptor::new(&header, &key, &aad)?);
        let mut answer = header_json(decryptor.header())?;
        answer["stream"] = Value::String(self.streams.add(Pass::Decrypt(decryptor), slot, rng));
        Ok(answer)
    }

    /// `stream_decrypt_update`: the next bytes of the ciphertext after the header, as many as the caller has; answers the
    /// plaintext of the chunks they fill. It is the stream's beginning, and all of it only once the finish went well.
    pub(super) fn stream_decrypt_update(&mut self, args: &Value) -> Result<Value, Error> {
        let (id, mut held) = self.streams.take(args)?;
        let plaintext = open_next(&mut held.pass, &bytes_of(args, "ciphertext")?)?;
        self.streams.put(id, held);
        Ok(json!({ "plaintext": hex(&plaintext) }))
    }

    /// `stream_decrypt_finish`: the last bytes, if any are left; answers the rest of the plaintext and ends the stream. A
    /// stream cut short, or with more after its last chunk, is refused.
    pub(super) fn stream_decrypt_finish(&mut self, args: &Value) -> Result<Value, Error> {
        let (_, mut held) = self.streams.take(args)?;
        let mut plaintext = open_next(&mut held.pass, &optional_bytes(args, "ciphertext")?)?;
        if let Pass::Decrypt(decryptor) = &mut held.pass {
            decryptor.finish(&mut plaintext)?;
        }
        Ok(json!({ "plaintext": hex(&plaintext) }))
    }

    /// `stream_drop`: gives up a stream; answers whether the session held it.
    pub(super) fn stream_drop(&mut self, args: &Value) -> Result<Value, Error> {
        let dropped = self.streams.held.remove(str_of(args, "stream")?).is_some();
        Ok(json!({ "dropped": dropped }))
    }

    /// `stream_encrypt`: encrypts a byte blob into `header || chunks`.
    pub(super) fn stream_encrypt(&self, args: &Value, rng: &mut dyn Rng) -> Result<Value, Error> {
        let (key, _) = self.resolve_stream_key(args)?;
        let aad = optional_aad(args)?;
        let chunk_size = optional_chunk_size(args)?;
        let plaintext = Zeroizing::new(bytes_of(args, "plaintext")?);
        let ciphertext = stream::encrypt_bytes(&key, &aad, chunk_size, &plaintext, rng)?;
        let header = StreamHeader::from_bytes(&ciphertext[..HEADER_LEN])?;
        Ok(json!({
            "header": hex(&ciphertext[..HEADER_LEN]),
            "ciphertext": hex(&ciphertext),
            "chunk_size": header.chunk_size,
            "total_plaintext_len": header.total_plaintext_len,
        }))
    }

    /// `stream_decrypt`: decrypts a complete `header || chunks` blob.
    pub(super) fn stream_decrypt(&self, args: &Value) -> Result<Value, Error> {
        let (key, _) = self.resolve_stream_key(args)?;
        let aad = optional_aad(args)?;
        let ciphertext = bytes_of(args, "ciphertext")?;
        let header = StreamHeader::from_bytes(&ciphertext)?;
        let plaintext = stream::decrypt_bytes(&key, &aad, &ciphertext)?;
        Ok(json!({
            "plaintext": hex(&plaintext),
            "chunk_size": header.chunk_size,
            "total_plaintext_len": header.total_plaintext_len,
        }))
    }

    /// `stream_decrypt_range`: the plaintext bytes `[offset, offset + len)`, of the ciphertext that `stream_range` names. It
    /// reads at any place and tells nothing of the rest of the stream. `is_final` is whether the ciphertext ends with
    /// the stream's last chunk, needed only when the header has no length.
    pub(super) fn stream_decrypt_range(&self, args: &Value) -> Result<Value, Error> {
        let (key, _) = self.resolve_stream_key(args)?;
        let header = StreamHeader::from_bytes(&bytes_of(args, "header")?)?;
        let aad = optional_aad(args)?;
        let (offset, len) = (u64_of(args, "offset")?, u64_of(args, "len")?);
        let ends = match args.get("is_final").and_then(Value::as_bool) {
            Some(ends) => ends,
            None => {
                let range = stream::ciphertext_range_for_plaintext_range(&header, offset, len)?;
                range_ends(&header, range.last_chunk).ok_or(Error::Format("is_final"))?
            }
        };
        let ciphertext = bytes_of(args, "ciphertext")?;
        let plaintext = stream::decrypt_plaintext_range(&header, &key, &aad, offset, len, &ciphertext, ends)?;
        Ok(json!({ "plaintext": hex(&plaintext) }))
    }
}

/// Seals the next bytes of a stream that is being sealed.
fn seal_next(pass: &mut Pass, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
    let Pass::Encrypt(encryptor) = pass else {
        return Err(Error::Refused("that stream is one to open, not to seal"));
    };
    let mut ciphertext = Vec::new();
    encryptor.update(plaintext, &mut ciphertext)?;
    Ok(ciphertext)
}

/// Opens the next bytes of a stream that is being opened, into a buffer that has room for the last chunk too: one that
/// grew would leave its plaintext behind.
fn open_next(pass: &mut Pass, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let Pass::Decrypt(decryptor) = pass else {
        return Err(Error::Refused("that stream is one to seal, not to open"));
    };
    let kept = decryptor.header().chunk_size as usize + TAG_LEN;
    let mut plaintext = Zeroizing::new(Vec::with_capacity(ciphertext.len() + kept));
    decryptor.update(ciphertext, &mut plaintext)?;
    Ok(plaintext)
}

/// Whether `chunk` is the stream's last one; none when the header has no length.
fn range_ends(header: &StreamHeader, chunk: u64) -> Option<bool> {
    header.chunk_count().map(|count| chunk + 1 == count)
}

/// `stream_header_parse`: parses a 40-byte stream header (or full stream prefix) into metadata.
pub(super) fn stream_header_parse(args: &Value) -> Result<Value, Error> {
    let header = StreamHeader::from_bytes(&bytes_of(args, "header")?)?;
    header_json(&header)
}

/// `stream_range`: translates a plaintext byte range `[offset, offset + len)` to ciphertext chunks and byte offsets.
/// `is_final` is whether the range ends with the stream's last chunk, null when the header has no length.
pub(super) fn stream_range(args: &Value) -> Result<Value, Error> {
    let header = StreamHeader::from_bytes(&bytes_of(args, "header")?)?;
    let offset = u64_of(args, "offset")?;
    let len = u64_of(args, "len")?;
    let range = stream::ciphertext_range_for_plaintext_range(&header, offset, len)?;
    Ok(json!({
        "first_chunk": range.first_chunk,
        "last_chunk": range.last_chunk,
        "byte_offset_start": range.byte_offset_start,
        "byte_offset_end": range.byte_offset_end,
        "plaintext_offset_in_first_chunk": range.plaintext_offset_in_first_chunk,
        "plaintext_len": range.plaintext_len,
        "is_final": range_ends(&header, range.last_chunk),
    }))
}

#[cfg(test)]
#[path = "ops_stream_tests.rs"]
mod tests;
