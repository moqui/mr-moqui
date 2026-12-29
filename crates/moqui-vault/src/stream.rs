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

//! Generic chunked streaming AEAD file cipher for large binary objects.
//!
//! Each stream starts with a fixed 40-byte self-describing binary header (`StreamHeader`):
//!
//! - `magic` (8 bytes): `b"MQVSTRM\0"`
//! - `version` (1 byte): `1`
//! - `flags` (1 byte): bit 0 (`0x01`) set when `total_plaintext_len` is committed in the header;
//!   all other bits must be zero
//! - `reserved` (2 bytes): `[0, 0]`
//! - `chunk_size` (4 bytes, big-endian `u32`): plaintext bytes per full chunk, in
//!   [`MIN_CHUNK_SIZE`]..=[`MAX_CHUNK_SIZE`] (default [`DEFAULT_CHUNK_SIZE`])
//! - `base_nonce` (16 bytes): random stream salt/nonce
//! - `total_plaintext_len` (8 bytes, big-endian `u64`): exact plaintext byte length when flag bit 0
//!   is set, otherwise `0`
//!
//! From `(key, base_nonce)`, HKDF-SHA256 derives an independent 256-bit stream AES-GCM key and a
//! 96-bit base IV. Chunk `i` uses nonce `base_iv XOR (0u32 || i.to_be_bytes())`, so no two chunks
//! of a stream have the same nonce. That holds while a header is for one pass over one plaintext, so
//! no function outside this crate takes a header to seal with: a [`ChunkedEncryptor`] makes its own,
//! goes over the plaintext once from its start, and is ended by its finish or its first error.
//! Whatever is sealed again, changed or not, takes a new one. A chunk authenticates the length-prefixed associated data
//! `("moqui-vault/stream/v1/chunk", header_bytes, external_aad, chunk_index, is_final)`.
//!
//! Every non-final chunk has exact plaintext length `chunk_size` (ciphertext `chunk_size + 16`).
//! The final chunk has plaintext length `1..=chunk_size`, except for an empty 0-byte stream which
//! emits one authenticated 0-byte final chunk (16-byte tag). Because every full chunk has a fixed
//! ciphertext stride `chunk_size + 16`, callers can compute exact ciphertext byte ranges for
//! random-access plaintext seeks without decrypting the whole stream.

use std::fmt;
use std::io::{Read, Write};

use aes_gcm::aead::{Aead as _, KeyInit as _, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize as _, Zeroizing};

use crate::aead::{self, NONCE_LEN};
use crate::keys::Key32;
use crate::rng::Rng;
use crate::Error;

/// Fixed 8-byte header magic identifying a `moqui-vault` chunked stream.
pub const HEADER_MAGIC: [u8; 8] = *b"MQVSTRM\0";
/// Current binary header format version.
pub const FORMAT_VERSION: u8 = 1;
/// Fixed encoded header length in bytes.
pub const HEADER_LEN: usize = 40;
/// Flag bit indicating that `total_plaintext_len` is committed in the header.
pub const FLAG_HAS_PLAINTEXT_LEN: u8 = 0x01;
/// Length of the per-stream random salt/nonce in bytes.
pub const BASE_NONCE_LEN: usize = 16;
/// AES-256-GCM authentication tag length per chunk in bytes.
pub const TAG_LEN: usize = aead::TAG_LEN;
/// Default plaintext chunk size: 64 KiB.
pub const DEFAULT_CHUNK_SIZE: u32 = 64 * 1024;
/// Minimum allowed plaintext chunk size: 4 KiB.
pub const MIN_CHUNK_SIZE: u32 = 4 * 1024;
/// Maximum allowed plaintext chunk size: 4 MiB.
pub const MAX_CHUNK_SIZE: u32 = 4 * 1024 * 1024;

const STREAM_KEY_INFO: &[u8] = b"moqui-vault/stream/v1/key";
const STREAM_NONCE_INFO: &[u8] = b"moqui-vault/stream/v1/nonce";
const STREAM_AAD_DOMAIN: &[u8] = b"moqui-vault/stream/v1/chunk";

/// Error returned by `std::io::Read`/`Write` streaming helpers.
#[derive(Debug)]
pub enum StreamIoError {
    /// A cryptographic or format error from the stream cipher.
    Crypto(Error),
    /// An I/O error from the underlying reader or writer.
    Io(std::io::Error),
}

impl fmt::Display for StreamIoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StreamIoError::Crypto(err) => err.fmt(f),
            StreamIoError::Io(err) => err.fmt(f),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for StreamIoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StreamIoError::Crypto(err) => Some(err),
            StreamIoError::Io(err) => Some(err),
        }
    }
}

impl From<Error> for StreamIoError {
    fn from(err: Error) -> Self {
        StreamIoError::Crypto(err)
    }
}

impl From<std::io::Error> for StreamIoError {
    fn from(err: std::io::Error) -> Self {
        StreamIoError::Io(err)
    }
}

/// Self-describing 40-byte header for an authenticated chunked stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamHeader {
    pub version: u8,
    pub chunk_size: u32,
    pub base_nonce: [u8; BASE_NONCE_LEN],
    pub total_plaintext_len: Option<u64>,
}

impl StreamHeader {
    /// Creates a new stream header with a fresh random `base_nonce`, for one encryptor.
    pub(crate) fn new(chunk_size: u32, total_plaintext_len: Option<u64>, rng: &mut dyn Rng) -> Result<Self, Error> {
        let mut base_nonce = [0u8; BASE_NONCE_LEN];
        rng.fill(&mut base_nonce);
        Self::with_base_nonce(chunk_size, base_nonce, total_plaintext_len)
    }

    /// Creates a stream header with an explicit `base_nonce` (useful for deterministic vectors).
    pub(crate) fn with_base_nonce(
        chunk_size: u32,
        base_nonce: [u8; BASE_NONCE_LEN],
        total_plaintext_len: Option<u64>,
    ) -> Result<Self, Error> {
        let header = Self {
            version: FORMAT_VERSION,
            chunk_size,
            base_nonce,
            total_plaintext_len,
        };
        header.validate()?;
        Ok(header)
    }

    /// Validates header fields against format bounds.
    pub fn validate(&self) -> Result<(), Error> {
        if self.version != FORMAT_VERSION {
            return Err(Error::Format("unsupported stream format version"));
        }
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&self.chunk_size) {
            return Err(Error::Format("stream chunk_size out of bounds (4 KiB..=4 MiB)"));
        }
        Ok(())
    }

    /// Encodes the header into its canonical 40-byte binary form.
    pub fn to_bytes(&self) -> Result<[u8; HEADER_LEN], Error> {
        self.validate()?;
        let mut out = [0u8; HEADER_LEN];
        out[0..8].copy_from_slice(&HEADER_MAGIC);
        out[8] = self.version;
        let (flags, len_val) = match self.total_plaintext_len {
            Some(len) => (FLAG_HAS_PLAINTEXT_LEN, len),
            None => (0u8, 0u64),
        };
        out[9] = flags;
        // bytes 10..12 remain zero (reserved)
        out[12..16].copy_from_slice(&self.chunk_size.to_be_bytes());
        out[16..32].copy_from_slice(&self.base_nonce);
        out[32..40].copy_from_slice(&len_val.to_be_bytes());
        Ok(out)
    }

    /// Parses a canonical 40-byte binary header.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::Format("stream header shorter than 40 bytes"));
        }
        if bytes[0..8] != HEADER_MAGIC {
            return Err(Error::Format("bad stream header magic"));
        }
        let version = bytes[8];
        if version != FORMAT_VERSION {
            return Err(Error::Format("unsupported stream format version"));
        }
        let flags = bytes[9];
        if flags & !FLAG_HAS_PLAINTEXT_LEN != 0 {
            return Err(Error::Format("unknown stream header flags"));
        }
        if bytes[10..12] != [0, 0] {
            return Err(Error::Format("non-zero reserved bytes in stream header"));
        }
        let chunk_size = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let mut base_nonce = [0u8; BASE_NONCE_LEN];
        base_nonce.copy_from_slice(&bytes[16..32]);
        let raw_len = u64::from_be_bytes([
            bytes[32], bytes[33], bytes[34], bytes[35], bytes[36], bytes[37], bytes[38], bytes[39],
        ]);
        let total_plaintext_len = if flags & FLAG_HAS_PLAINTEXT_LEN != 0 {
            Some(raw_len)
        } else {
            if raw_len != 0 {
                return Err(Error::Format("streaming header carries non-zero plaintext length"));
            }
            None
        };
        Self::with_base_nonce(chunk_size, base_nonce, total_plaintext_len)
    }

    /// Ciphertext byte stride of each full chunk (`chunk_size + TAG_LEN`).
    pub fn ciphertext_chunk_stride(&self) -> u64 {
        u64::from(self.chunk_size) + TAG_LEN as u64
    }

    /// Total number of chunks when `total_plaintext_len` is committed in the header.
    pub fn chunk_count(&self) -> Option<u64> {
        let total = self.total_plaintext_len?;
        Some(chunk_count_for_plaintext_len(self.chunk_size, total))
    }

    /// Exact total ciphertext length (including the 40-byte header) when `total_plaintext_len` is committed.
    pub fn ciphertext_len(&self) -> Option<u64> {
        let total = self.total_plaintext_len?;
        let chunks = chunk_count_for_plaintext_len(self.chunk_size, total);
        let tags = chunks.checked_mul(TAG_LEN as u64)?;
        (HEADER_LEN as u64).checked_add(total)?.checked_add(tags)
    }
}

/// Number of chunks produced for a plaintext of `total_plaintext_len` bytes.
/// An empty 0-byte stream always produces 1 final chunk.
pub fn chunk_count_for_plaintext_len(chunk_size: u32, total_plaintext_len: u64) -> u64 {
    if total_plaintext_len == 0 {
        1
    } else {
        (total_plaintext_len - 1) / u64::from(chunk_size) + 1
    }
}

/// Computes the exact plaintext byte length of a stream from its header and total ciphertext length.
///
/// Validates that the ciphertext length falls on a valid chunk boundary and matches
/// `header.total_plaintext_len` when present.
pub fn plaintext_len_from_ciphertext_len(header: &StreamHeader, ciphertext_len: u64) -> Result<u64, Error> {
    header.validate()?;
    let min_len = (HEADER_LEN + TAG_LEN) as u64;
    if ciphertext_len < min_len {
        return Err(Error::Format("ciphertext shorter than header and final tag"));
    }
    let body_len = ciphertext_len - HEADER_LEN as u64;
    let stride = header.ciphertext_chunk_stride();
    let full_chunks = body_len / stride;
    let rem = body_len % stride;
    let pt_len = if rem == 0 {
        full_chunks
            .checked_mul(u64::from(header.chunk_size))
            .ok_or(Error::Format("plaintext length overflow"))?
    } else {
        if rem < TAG_LEN as u64 {
            return Err(Error::Format("truncated final ciphertext chunk"));
        }
        if full_chunks > 0 && rem == TAG_LEN as u64 {
            return Err(Error::Format("empty final chunk after non-empty stream"));
        }
        full_chunks
            .checked_mul(u64::from(header.chunk_size))
            .and_then(|v| v.checked_add(rem - TAG_LEN as u64))
            .ok_or(Error::Format("plaintext length overflow"))?
    };
    if let Some(expected) = header.total_plaintext_len {
        if pt_len != expected {
            return Err(Error::Format(
                "ciphertext length does not match header plaintext length",
            ));
        }
    }
    Ok(pt_len)
}

/// Ciphertext chunk and byte range required to decrypt a plaintext byte range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CiphertextRange {
    /// Zero-based index of the first chunk containing requested plaintext bytes.
    pub first_chunk: u64,
    /// Zero-based inclusive index of the last chunk containing requested plaintext bytes.
    pub last_chunk: u64,
    /// Inclusive starting byte offset in the ciphertext stream (header included).
    pub byte_offset_start: u64,
    /// Exclusive ending byte offset in the ciphertext stream (exact when `total_plaintext_len` is
    /// known; upper bound covering `last_chunk` in streaming mode).
    pub byte_offset_end: u64,
    /// Byte offset within `first_chunk`'s decrypted plaintext where the requested slice begins.
    pub plaintext_offset_in_first_chunk: usize,
    /// Number of plaintext bytes requested.
    pub plaintext_len: u64,
}

impl CiphertextRange {
    /// Returns `(first_chunk, last_chunk, byte_offset_start, byte_offset_end)`.
    pub fn as_tuple(&self) -> (u64, u64, u64, u64) {
        (
            self.first_chunk,
            self.last_chunk,
            self.byte_offset_start,
            self.byte_offset_end,
        )
    }
}

/// Translates a plaintext byte range `[offset, offset + len)` to the ciphertext chunks and byte range
/// `[byte_offset_start, byte_offset_end)` needed to decrypt it.
pub fn ciphertext_range_for_plaintext_range(
    header: &StreamHeader,
    offset: u64,
    len: u64,
) -> Result<CiphertextRange, Error> {
    header.validate()?;
    if len == 0 {
        return Err(Error::Format("plaintext range length must be non-zero"));
    }
    let end = offset
        .checked_add(len)
        .ok_or(Error::Format("plaintext range overflow"))?;
    if let Some(total) = header.total_plaintext_len {
        if end > total {
            return Err(Error::Format("plaintext range exceeds stream length"));
        }
    }
    let cs = u64::from(header.chunk_size);
    let stride = header.ciphertext_chunk_stride();
    let first_chunk = offset / cs;
    let last_chunk = (end - 1) / cs;
    let byte_offset_start = first_chunk
        .checked_mul(stride)
        .and_then(|v| v.checked_add(HEADER_LEN as u64))
        .ok_or(Error::Format("ciphertext range start overflow"))?;
    let byte_offset_end = match header.total_plaintext_len {
        Some(total) => {
            let total_chunks = chunk_count_for_plaintext_len(header.chunk_size, total);
            if last_chunk + 1 == total_chunks {
                let last_pt = total - last_chunk * cs;
                last_chunk
                    .checked_mul(stride)
                    .and_then(|v| v.checked_add(HEADER_LEN as u64))
                    .and_then(|v| v.checked_add(last_pt))
                    .and_then(|v| v.checked_add(TAG_LEN as u64))
                    .ok_or(Error::Format("ciphertext range end overflow"))?
            } else {
                last_chunk
                    .checked_add(1)
                    .and_then(|v| v.checked_mul(stride))
                    .and_then(|v| v.checked_add(HEADER_LEN as u64))
                    .ok_or(Error::Format("ciphertext range end overflow"))?
            }
        }
        None => last_chunk
            .checked_add(1)
            .and_then(|v| v.checked_mul(stride))
            .and_then(|v| v.checked_add(HEADER_LEN as u64))
            .ok_or(Error::Format("ciphertext range end overflow"))?,
    };
    let plaintext_offset_in_first_chunk = usize::try_from(offset % cs).expect("chunk offset fits in usize");
    Ok(CiphertextRange {
        first_chunk,
        last_chunk,
        byte_offset_start,
        byte_offset_end,
        plaintext_offset_in_first_chunk,
        plaintext_len: len,
    })
}

/// Derives the per-stream AES-256-GCM key and 96-bit base IV from `(key, base_nonce)`.
fn derive_stream_material(key: &Key32, base_nonce: &[u8; BASE_NONCE_LEN]) -> (Key32, Zeroizing<[u8; NONCE_LEN]>) {
    let hk = Hkdf::<Sha256>::new(Some(base_nonce), key.as_bytes());
    let mut stream_key = Key32::zeroed();
    hk.expand(STREAM_KEY_INFO, stream_key.bytes_mut())
        .expect("32 bytes is within HKDF-SHA256 output limit");
    let mut base_iv = Zeroizing::new([0u8; NONCE_LEN]);
    hk.expand(STREAM_NONCE_INFO, &mut *base_iv)
        .expect("12 bytes is within HKDF-SHA256 output limit");
    (stream_key, base_iv)
}

/// Derives the unique 96-bit nonce for `chunk_index` from the stream's `base_iv`.
pub(crate) fn derive_chunk_nonce(base_iv: &[u8; NONCE_LEN], chunk_index: u64) -> [u8; NONCE_LEN] {
    let mut nonce = *base_iv;
    let idx = chunk_index.to_be_bytes();
    for i in 0..8 {
        nonce[4 + i] ^= idx[i];
    }
    nonce
}

/// Builds the length-prefixed associated data binding header, external AAD, chunk index, and finality.
pub(crate) fn chunk_aad(
    header_bytes: &[u8; HEADER_LEN],
    external_aad: &[u8],
    chunk_index: u64,
    is_final: bool,
) -> Result<Vec<u8>, Error> {
    if u32::try_from(external_aad.len()).is_err() {
        return Err(Error::Format("external aad exceeds 4 GiB"));
    }
    let idx_bytes = chunk_index.to_be_bytes();
    let final_byte = [u8::from(is_final)];
    Ok(aead::associated_data(&[
        STREAM_AAD_DOMAIN,
        header_bytes,
        external_aad,
        &idx_bytes,
        &final_byte,
    ]))
}

fn seal_chunk_raw(
    cipher: &Aes256Gcm,
    base_iv: &[u8; NONCE_LEN],
    header_bytes: &[u8; HEADER_LEN],
    external_aad: &[u8],
    chunk_index: u64,
    plaintext_chunk: &[u8],
    is_final: bool,
) -> Result<Vec<u8>, Error> {
    let nonce = derive_chunk_nonce(base_iv, chunk_index);
    let aad = chunk_aad(header_bytes, external_aad, chunk_index, is_final)?;
    cipher
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: plaintext_chunk,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Format("chunk encryption failed"))
}

fn open_chunk_raw(
    cipher: &Aes256Gcm,
    base_iv: &[u8; NONCE_LEN],
    header_bytes: &[u8; HEADER_LEN],
    external_aad: &[u8],
    chunk_index: u64,
    ciphertext_chunk: &[u8],
    is_final: bool,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let nonce = derive_chunk_nonce(base_iv, chunk_index);
    let aad = chunk_aad(header_bytes, external_aad, chunk_index, is_final)?;
    cipher
        .decrypt(
            &Nonce::from(nonce),
            Payload {
                msg: ciphertext_chunk,
                aad: &aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| Error::Open)
}

/// Decrypts and authenticates a single ciphertext chunk at `chunk_index` for `header`, for a read at any place. Whether
/// the stream is whole is not known from a chunk: [`ChunkedDecryptor`] reads one from its start to its end.
pub fn decrypt_chunk_at(
    header: &StreamHeader,
    key: &Key32,
    external_aad: &[u8],
    chunk_index: u64,
    ciphertext_chunk: &[u8],
    is_final: bool,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let header_bytes = header.to_bytes()?;
    let stride = header.chunk_size as usize + TAG_LEN;
    if ciphertext_chunk.len() < TAG_LEN {
        return Err(Error::Format("ciphertext chunk shorter than tag"));
    }
    if ciphertext_chunk.len() > stride {
        return Err(Error::Format("ciphertext chunk exceeds header chunk_size"));
    }
    if !is_final && ciphertext_chunk.len() != stride {
        return Err(Error::Format("non-final ciphertext chunk must equal full stride"));
    }
    if is_final && chunk_index > 0 && ciphertext_chunk.len() == TAG_LEN {
        return Err(Error::Format("empty final chunk is only valid at chunk 0"));
    }
    let (stream_key, base_iv) = derive_stream_material(key, &header.base_nonce);
    let cipher = Aes256Gcm::new(stream_key.as_bytes().into());
    open_chunk_raw(
        &cipher,
        &base_iv,
        &header_bytes,
        external_aad,
        chunk_index,
        ciphertext_chunk,
        is_final,
    )
}

/// Decrypts a plaintext byte range `[offset, offset + len)` from the ciphertext slice covering
/// `[range.byte_offset_start, actual_end)` returned by [`ciphertext_range_for_plaintext_range`].
///
/// `last_chunk_is_final` must be `true` when `range.last_chunk` is the final chunk of the stream.
/// When `header.total_plaintext_len` is committed, this function also verifies that
/// `last_chunk_is_final` and `ciphertext_slice.len()` agree with the header.
pub fn decrypt_plaintext_range(
    header: &StreamHeader,
    key: &Key32,
    external_aad: &[u8],
    offset: u64,
    len: u64,
    ciphertext_slice: &[u8],
    last_chunk_is_final: bool,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let range = ciphertext_range_for_plaintext_range(header, offset, len)?;
    if let Some(total) = header.total_plaintext_len {
        let total_chunks = chunk_count_for_plaintext_len(header.chunk_size, total);
        if last_chunk_is_final != (range.last_chunk + 1 == total_chunks) {
            return Err(Error::Format("last_chunk_is_final disagrees with header length"));
        }
        let expected_ct_len = usize::try_from(range.byte_offset_end - range.byte_offset_start)
            .map_err(|_| Error::Format("ciphertext range too large"))?;
        if ciphertext_slice.len() != expected_ct_len {
            return Err(Error::Format("ciphertext slice length disagrees with header range"));
        }
    }
    let header_bytes = header.to_bytes()?;
    let stride = header.chunk_size as usize + TAG_LEN;
    let num_chunks = range.last_chunk - range.first_chunk + 1;
    let full_prefix_chunks = usize::try_from(num_chunks - 1).map_err(|_| Error::Format("range has too many chunks"))?;
    let prefix_bytes = full_prefix_chunks
        .checked_mul(stride)
        .ok_or(Error::Format("ciphertext range overflow"))?;
    if ciphertext_slice.len() < prefix_bytes + TAG_LEN {
        return Err(Error::Format("ciphertext slice shorter than required chunks"));
    }
    let last_ct_len = ciphertext_slice.len() - prefix_bytes;
    if last_ct_len > stride {
        return Err(Error::Format("ciphertext slice longer than required chunks"));
    }
    if !last_chunk_is_final && last_ct_len != stride {
        return Err(Error::Format("non-final ciphertext chunk must equal full stride"));
    }
    if last_chunk_is_final && range.last_chunk > 0 && last_ct_len == TAG_LEN {
        return Err(Error::Format("empty final chunk is only valid at chunk 0"));
    }

    let (stream_key, base_iv) = derive_stream_material(key, &header.base_nonce);
    let cipher = Aes256Gcm::new(stream_key.as_bytes().into());
    let out_len = usize::try_from(len).map_err(|_| Error::Format("plaintext range too large"))?;
    let mut out = Zeroizing::new(Vec::with_capacity(out_len));
    let mut ct_pos = 0usize;
    let mut remaining_to_take = out_len;

    for offset_idx in 0..num_chunks {
        let chunk_index = range.first_chunk + offset_idx;
        let is_last_in_range = offset_idx + 1 == num_chunks;
        let chunk_ct_len = if is_last_in_range { last_ct_len } else { stride };
        let is_final = is_last_in_range && last_chunk_is_final;
        let pt_chunk = open_chunk_raw(
            &cipher,
            &base_iv,
            &header_bytes,
            external_aad,
            chunk_index,
            &ciphertext_slice[ct_pos..ct_pos + chunk_ct_len],
            is_final,
        )?;
        ct_pos += chunk_ct_len;
        let slice_start = if offset_idx == 0 {
            range.plaintext_offset_in_first_chunk
        } else {
            0
        };
        if slice_start > pt_chunk.len() {
            return Err(Error::Format("plaintext range starts past end of chunk"));
        }
        let available = pt_chunk.len() - slice_start;
        let take = available.min(remaining_to_take);
        out.extend_from_slice(&pt_chunk[slice_start..slice_start + take]);
        remaining_to_take -= take;
    }
    if remaining_to_take != 0 {
        return Err(Error::Format("plaintext range extends past end of stream"));
    }
    Ok(out)
}

/// Incremental bounded-memory chunked stream encryptor: one pass over one plaintext, under a header of its own. An error
/// ends it, and so does [`Self::finish`]: it seals nothing after, and what is left of the plaintext in it is cleared.
pub struct ChunkedEncryptor {
    header: StreamHeader,
    header_bytes: [u8; HEADER_LEN],
    cipher: Aes256Gcm,
    base_iv: Zeroizing<[u8; NONCE_LEN]>,
    external_aad: Vec<u8>,
    chunk_index: u64,
    bytes_written: u64,
    buf: Zeroizing<Vec<u8>>,
    ended: bool,
}

impl ChunkedEncryptor {
    /// Creates a new encryptor with a random stream `base_nonce`.
    pub fn new(
        key: &Key32,
        external_aad: &[u8],
        chunk_size: u32,
        total_plaintext_len: Option<u64>,
        rng: &mut dyn Rng,
    ) -> Result<Self, Error> {
        let header = StreamHeader::new(chunk_size, total_plaintext_len, rng)?;
        Self::with_header(header, key, external_aad)
    }

    /// Creates a new encryptor from an explicit `StreamHeader`, one that has sealed nothing yet.
    pub(crate) fn with_header(header: StreamHeader, key: &Key32, external_aad: &[u8]) -> Result<Self, Error> {
        if u32::try_from(external_aad.len()).is_err() {
            return Err(Error::Format("external aad exceeds 4 GiB"));
        }
        let header_bytes = header.to_bytes()?;
        let (stream_key, base_iv) = derive_stream_material(key, &header.base_nonce);
        let cipher = Aes256Gcm::new(stream_key.as_bytes().into());
        Ok(Self {
            header,
            header_bytes,
            cipher,
            base_iv,
            external_aad: external_aad.to_vec(),
            chunk_index: 0,
            bytes_written: 0,
            buf: Zeroizing::new(Vec::with_capacity(header.chunk_size as usize)),
            ended: false,
        })
    }

    /// Returns the stream header.
    pub fn header(&self) -> &StreamHeader {
        &self.header
    }

    /// Returns the canonical 40-byte encoded header to write at the start of the stream.
    pub fn header_bytes(&self) -> &[u8; HEADER_LEN] {
        &self.header_bytes
    }

    /// Accepts plaintext bytes, appending any complete non-final ciphertext chunks to `out`.
    pub fn update(&mut self, plaintext: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        self.step(|encryptor| encryptor.seal_full(plaintext, out))
    }

    /// Finalizes the stream, emitting the authenticated final chunk into `out`.
    pub fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        let done = self.step(|encryptor| encryptor.seal_last(out));
        self.end();
        done
    }

    /// One step of a pass that has not ended; an error ends it.
    fn step(&mut self, step: impl FnOnce(&mut Self) -> Result<(), Error>) -> Result<(), Error> {
        if self.ended {
            return Err(Error::Format("stream encryptor already ended"));
        }
        let done = step(self);
        if done.is_err() {
            self.end();
        }
        done
    }

    fn end(&mut self) {
        self.ended = true;
        self.buf.zeroize();
    }

    /// Seals each chunk that more plaintext follows, and keeps the rest.
    fn seal_full(&mut self, mut plaintext: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        let new_total = self
            .bytes_written
            .checked_add(plaintext.len() as u64)
            .ok_or(Error::Format("stream length overflow"))?;
        if let Some(expected) = self.header.total_plaintext_len {
            if new_total > expected {
                return Err(Error::Format("plaintext exceeds header total_plaintext_len"));
            }
        }
        let cs = self.header.chunk_size as usize;
        while !plaintext.is_empty() {
            if self.buf.len() == cs {
                let ct = seal_chunk_raw(
                    &self.cipher,
                    &self.base_iv,
                    &self.header_bytes,
                    &self.external_aad,
                    self.chunk_index,
                    &self.buf,
                    false,
                )?;
                out.extend_from_slice(&ct);
                self.buf.clear();
                self.chunk_index = self
                    .chunk_index
                    .checked_add(1)
                    .ok_or(Error::Format("chunk index overflow"))?;
            }
            let take = (cs - self.buf.len()).min(plaintext.len());
            self.buf.extend_from_slice(&plaintext[..take]);
            plaintext = &plaintext[take..];
        }
        self.bytes_written = new_total;
        Ok(())
    }

    /// Seals what is kept as the final chunk.
    fn seal_last(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        if let Some(expected) = self.header.total_plaintext_len {
            if self.bytes_written != expected {
                return Err(Error::Format("plaintext shorter than header total_plaintext_len"));
            }
        }
        let ct = seal_chunk_raw(
            &self.cipher,
            &self.base_iv,
            &self.header_bytes,
            &self.external_aad,
            self.chunk_index,
            &self.buf,
            true,
        )?;
        out.extend_from_slice(&ct);
        Ok(())
    }
}

/// Incremental bounded-memory chunked stream decryptor: the chunks in their order, from the first. What
/// [`Self::update`] gives is authentic, and is the beginning of the stream; that it is all of it, only
/// [`Self::finish`] says. An error ends it, as [`Self::finish`] does.
pub struct ChunkedDecryptor {
    header: StreamHeader,
    header_bytes: [u8; HEADER_LEN],
    cipher: Aes256Gcm,
    base_iv: Zeroizing<[u8; NONCE_LEN]>,
    external_aad: Vec<u8>,
    chunk_index: u64,
    bytes_decrypted: u64,
    buf: Vec<u8>,
    ended: bool,
}

impl ChunkedDecryptor {
    /// Creates a decryptor by parsing a 40-byte stream header.
    pub fn new(header_bytes: &[u8], key: &Key32, external_aad: &[u8]) -> Result<Self, Error> {
        let header = StreamHeader::from_bytes(header_bytes)?;
        Self::from_header(header, key, external_aad)
    }

    /// Creates a decryptor from a parsed `StreamHeader`.
    pub fn from_header(header: StreamHeader, key: &Key32, external_aad: &[u8]) -> Result<Self, Error> {
        if u32::try_from(external_aad.len()).is_err() {
            return Err(Error::Format("external aad exceeds 4 GiB"));
        }
        let header_bytes = header.to_bytes()?;
        let (stream_key, base_iv) = derive_stream_material(key, &header.base_nonce);
        let cipher = Aes256Gcm::new(stream_key.as_bytes().into());
        let stride = header.chunk_size as usize + TAG_LEN;
        Ok(Self {
            header,
            header_bytes,
            cipher,
            base_iv,
            external_aad: external_aad.to_vec(),
            chunk_index: 0,
            bytes_decrypted: 0,
            buf: Vec::with_capacity(stride),
            ended: false,
        })
    }

    /// Returns the parsed stream header.
    pub fn header(&self) -> &StreamHeader {
        &self.header
    }

    /// Accepts ciphertext body bytes (after the 40-byte header), appending authenticated non-final
    /// plaintext chunks to `out`.
    pub fn update(&mut self, ciphertext: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        self.step(|decryptor| decryptor.open_full(ciphertext, out))
    }

    /// Finalizes the stream, authenticating the final chunk and verifying total plaintext length.
    pub fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        let done = self.step(|decryptor| decryptor.open_last(out));
        self.ended = true;
        done
    }

    /// One step of a pass that has not ended; an error ends it.
    fn step(&mut self, step: impl FnOnce(&mut Self) -> Result<(), Error>) -> Result<(), Error> {
        if self.ended {
            return Err(Error::Format("stream decryptor already ended"));
        }
        let done = step(self);
        self.ended = done.is_err();
        done
    }

    /// Opens each chunk that more ciphertext follows, and keeps the rest.
    fn open_full(&mut self, mut ciphertext: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        let stride = self.header.chunk_size as usize + TAG_LEN;
        while !ciphertext.is_empty() {
            if self.buf.len() == stride {
                let pt = open_chunk_raw(
                    &self.cipher,
                    &self.base_iv,
                    &self.header_bytes,
                    &self.external_aad,
                    self.chunk_index,
                    &self.buf,
                    false,
                )?;
                self.bytes_decrypted = self
                    .bytes_decrypted
                    .checked_add(pt.len() as u64)
                    .ok_or(Error::Format("stream length overflow"))?;
                if let Some(expected) = self.header.total_plaintext_len {
                    if self.bytes_decrypted > expected {
                        return Err(Error::Open);
                    }
                }
                out.extend_from_slice(&pt);
                self.buf.clear();
                self.chunk_index = self
                    .chunk_index
                    .checked_add(1)
                    .ok_or(Error::Format("chunk index overflow"))?;
            }
            let take = (stride - self.buf.len()).min(ciphertext.len());
            self.buf.extend_from_slice(&ciphertext[..take]);
            ciphertext = &ciphertext[take..];
        }
        Ok(())
    }

    /// Opens what is kept as the final chunk.
    fn open_last(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        if self.buf.len() < TAG_LEN {
            return Err(Error::Format("truncated stream: missing final chunk"));
        }
        if self.chunk_index > 0 && self.buf.len() == TAG_LEN {
            return Err(Error::Format("empty final chunk after non-empty stream"));
        }
        let pt = open_chunk_raw(
            &self.cipher,
            &self.base_iv,
            &self.header_bytes,
            &self.external_aad,
            self.chunk_index,
            &self.buf,
            true,
        )?;
        self.bytes_decrypted = self
            .bytes_decrypted
            .checked_add(pt.len() as u64)
            .ok_or(Error::Format("stream length overflow"))?;
        if let Some(expected) = self.header.total_plaintext_len {
            if self.bytes_decrypted != expected {
                return Err(Error::Open);
            }
        }
        out.extend_from_slice(&pt);
        Ok(())
    }
}

/// Encrypts an in-memory plaintext slice into `header || chunks`, committing `plaintext.len()` in
/// the header.
pub fn encrypt_bytes(
    key: &Key32,
    external_aad: &[u8],
    chunk_size: u32,
    plaintext: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    let header = StreamHeader::new(chunk_size, Some(plaintext.len() as u64), rng)?;
    encrypt_bytes_with_header(header, key, external_aad, plaintext)
}

/// Encrypts an in-memory plaintext slice using an explicit `StreamHeader`, one that has sealed nothing yet.
pub(crate) fn encrypt_bytes_with_header(
    header: StreamHeader,
    key: &Key32,
    external_aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let mut enc = ChunkedEncryptor::with_header(header, key, external_aad)?;
    let chunks = chunk_count_for_plaintext_len(header.chunk_size, plaintext.len() as u64);
    let capacity = HEADER_LEN + plaintext.len() + (chunks as usize) * TAG_LEN;
    let mut out = Vec::with_capacity(capacity);
    out.extend_from_slice(enc.header_bytes());
    enc.update(plaintext, &mut out)?;
    enc.finish(&mut out)?;
    Ok(out)
}

/// Decrypts an in-memory chunked ciphertext (`header || chunks`).
pub fn decrypt_bytes(key: &Key32, external_aad: &[u8], ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if ciphertext.len() < HEADER_LEN {
        return Err(Error::Format("stream ciphertext shorter than header"));
    }
    let (header_bytes, body) = ciphertext.split_at(HEADER_LEN);
    let mut dec = ChunkedDecryptor::new(header_bytes, key, external_aad)?;
    // the bytes that are there bound the plaintext; the header's length is not authenticated yet
    let mut out = Zeroizing::new(Vec::with_capacity(body.len()));
    dec.update(body, &mut out)?;
    dec.finish(&mut out)?;
    Ok(out)
}

/// Encrypts from `reader` to `writer` in bounded memory (at most ~2x `chunk_size`), writing the
/// 40-byte header followed by authenticated ciphertext chunks.
pub fn encrypt_stream<R: Read, W: Write>(
    key: &Key32,
    external_aad: &[u8],
    chunk_size: u32,
    total_plaintext_len: Option<u64>,
    reader: &mut R,
    writer: &mut W,
    rng: &mut dyn Rng,
) -> Result<StreamHeader, StreamIoError> {
    let header = StreamHeader::new(chunk_size, total_plaintext_len, rng)?;
    encrypt_stream_with_header(header, key, external_aad, reader, writer)?;
    Ok(header)
}

/// Encrypts from `reader` to `writer` in bounded memory using an explicit `StreamHeader`, one that has
/// sealed nothing yet.
pub(crate) fn encrypt_stream_with_header<R: Read, W: Write>(
    header: StreamHeader,
    key: &Key32,
    external_aad: &[u8],
    reader: &mut R,
    writer: &mut W,
) -> Result<(), StreamIoError> {
    let mut enc = ChunkedEncryptor::with_header(header, key, external_aad)?;
    writer.write_all(enc.header_bytes())?;
    let cs = header.chunk_size as usize;
    let mut read_buf = Zeroizing::new(vec![0u8; cs]);
    let mut ct_buf = Vec::with_capacity(cs + TAG_LEN);
    loop {
        let n = reader.read(&mut read_buf)?;
        if n == 0 {
            break;
        }
        ct_buf.clear();
        enc.update(&read_buf[..n], &mut ct_buf)?;
        if !ct_buf.is_empty() {
            writer.write_all(&ct_buf)?;
        }
    }
    ct_buf.clear();
    enc.finish(&mut ct_buf)?;
    writer.write_all(&ct_buf)?;
    Ok(())
}

/// Decrypts from `reader` to `writer` in bounded memory (at most ~2x `chunk_size`).
///
/// Callers must treat output written before an error as unverified/incomplete (e.g., discard a
/// temporary file if this function returns an error, because truncation is detected at EOF).
pub fn decrypt_stream<R: Read, W: Write>(
    key: &Key32,
    external_aad: &[u8],
    reader: &mut R,
    writer: &mut W,
) -> Result<StreamHeader, StreamIoError> {
    let mut header_bytes = [0u8; HEADER_LEN];
    let mut read_so_far = 0usize;
    while read_so_far < HEADER_LEN {
        let n = reader.read(&mut header_bytes[read_so_far..])?;
        if n == 0 {
            return Err(Error::Format("stream header shorter than 40 bytes").into());
        }
        read_so_far += n;
    }
    let mut dec = ChunkedDecryptor::new(&header_bytes, key, external_aad)?;
    let header = *dec.header();
    let stride = header.chunk_size as usize + TAG_LEN;
    let mut read_buf = vec![0u8; stride];
    let mut pt_buf = Zeroizing::new(Vec::with_capacity(header.chunk_size as usize));
    loop {
        let n = reader.read(&mut read_buf)?;
        if n == 0 {
            break;
        }
        pt_buf.clear();
        dec.update(&read_buf[..n], &mut pt_buf)?;
        if !pt_buf.is_empty() {
            writer.write_all(&pt_buf)?;
        }
    }
    pt_buf.clear();
    dec.finish(&mut pt_buf)?;
    if !pt_buf.is_empty() {
        writer.write_all(&pt_buf)?;
    }
    Ok(header)
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
