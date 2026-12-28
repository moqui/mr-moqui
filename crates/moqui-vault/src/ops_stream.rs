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

//! The module's chunked streaming cipher calls ([`crate::stream`]): allows browser and CLI clients
//! to encrypt, decrypt, and range-seek chunked binary objects through `ops::Session`.
//!
//! Callers supply either a direct 32-byte hex `"key"` (scrubbed after the call) or an open vault
//! item reference (`vault_id`, `key_version`, `item_id`, `wrapped_item_key`, optional `label`) so
//! the item key stays inside the module's memory.
//!
//! `aad` says what the stream is (which file of which record, and its version): the server that keeps the
//! streams of one key could give one for another, and only what `aad` names tells them apart.

use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::shapes::{bytes_of, label_of, str_of, u64_of};
use super::Session;
use crate::keys::Key32;
use crate::rng::Rng;
use crate::stream::{self, StreamHeader, DEFAULT_CHUNK_SIZE, HEADER_LEN};
use crate::text::{hex, unhex};
use crate::vault::{self, ItemRef};
use crate::Error;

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

fn bool_of(args: &Value, name: &'static str) -> Result<bool, Error> {
    args.get(name).and_then(Value::as_bool).ok_or(Error::Format(name))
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
    /// Resolves a 32-byte key from either an explicit hex `"key"` or an open vault item key.
    fn resolve_stream_key(&self, args: &Value) -> Result<Key32, Error> {
        if args.get("key").is_some() {
            let raw = Zeroizing::new(bytes_of(args, "key")?);
            return Key32::from_slice(&raw);
        }
        let item = ItemRef {
            vault_id: str_of(args, "vault_id")?,
            item_id: str_of(args, "item_id")?,
            key_version: u64_of(args, "key_version")?,
            label: label_of(args)?,
        };
        let vault_key = self.vault_key(item.vault_id, item.key_version)?;
        vault::unwrap_item_key(vault_key, &bytes_of(args, "wrapped_item_key")?, item)
    }

    /// `stream_encrypt`: encrypts a byte blob into `header || chunks`.
    pub(super) fn stream_encrypt(&self, args: &Value, rng: &mut dyn Rng) -> Result<Value, Error> {
        let key = self.resolve_stream_key(args)?;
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
        let key = self.resolve_stream_key(args)?;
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

    /// `stream_encrypt_chunk`: encrypts one chunk at `chunk_index` for a header of `stream_header_new`. A header is
    /// for one pass over one plaintext, each index sealed once: what is sealed again takes a new header
    /// ([`stream::encrypt_chunk_at`]).
    pub(super) fn stream_encrypt_chunk(&self, args: &Value) -> Result<Value, Error> {
        let key = self.resolve_stream_key(args)?;
        let header = StreamHeader::from_bytes(&bytes_of(args, "header")?)?;
        let aad = optional_aad(args)?;
        let chunk_index = u64_of(args, "chunk_index")?;
        let plaintext = Zeroizing::new(bytes_of(args, "plaintext")?);
        let is_final = bool_of(args, "is_final")?;
        let ciphertext = stream::encrypt_chunk_at(&header, &key, &aad, chunk_index, &plaintext, is_final)?;
        Ok(json!({ "ciphertext": hex(&ciphertext) }))
    }

    /// `stream_decrypt_chunk`: decrypts and authenticates one chunk at `chunk_index`.
    pub(super) fn stream_decrypt_chunk(&self, args: &Value) -> Result<Value, Error> {
        let key = self.resolve_stream_key(args)?;
        let header = StreamHeader::from_bytes(&bytes_of(args, "header")?)?;
        let aad = optional_aad(args)?;
        let chunk_index = u64_of(args, "chunk_index")?;
        let ciphertext = bytes_of(args, "ciphertext")?;
        let is_final = bool_of(args, "is_final")?;
        let plaintext = stream::decrypt_chunk_at(&header, &key, &aad, chunk_index, &ciphertext, is_final)?;
        Ok(json!({ "plaintext": hex(&plaintext) }))
    }
}

/// `stream_header_new`: creates a fresh random header for chunk-by-chunk encryption.
pub(super) fn stream_header_new(args: &Value, rng: &mut dyn Rng) -> Result<Value, Error> {
    let chunk_size = optional_chunk_size(args)?;
    let total_plaintext_len = optional_u64(args, "total_plaintext_len")?;
    let header = StreamHeader::new(chunk_size, total_plaintext_len, rng)?;
    header_json(&header)
}

/// `stream_header_parse`: parses a 40-byte stream header (or full stream prefix) into metadata.
pub(super) fn stream_header_parse(args: &Value) -> Result<Value, Error> {
    let header = StreamHeader::from_bytes(&bytes_of(args, "header")?)?;
    header_json(&header)
}

/// `stream_range`: translates a plaintext byte range `[offset, offset + len)` to ciphertext chunks and byte offsets.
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
    }))
}
