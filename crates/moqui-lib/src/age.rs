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

//! The [age](https://age-encryption.org/v1) file format for one recipient, streamed: what this writes the `age` and
//! `rage` tools decrypt with the recipient's identity (`age -d -i key.txt`). A host that encrypts holds only the public
//! recipient. [`Decryptor`] reads the same format back as a stream, a database backup's included
//! (plans/archive/Security-Review.md SEC-CLI-114); [`decrypt`] reads a whole small file.
//!
//! A recipient is X25519 (`age1...`) or the hybrid post-quantum MLKEM768-X25519 of the spec (`age1pq1...`, from
//! `age-keygen -pq`, age 1.3 and later): its stanza is HPKE (RFC 9180) base mode with the hybrid KEM (X-Wing,
//! draft-ietf-hpke-pq), HKDF-SHA256 and ChaCha20-Poly1305, from the `hpke` crate. A backup kept for years and sealed
//! to an X25519 recipient is read by whoever breaks X25519 later; one sealed to a hybrid recipient needs ML-KEM-768
//! broken too.

use std::convert::Infallible;
use std::io::{self, Read, Write};

use base64::Engine as _;
use chacha20poly1305::aead::{Aead as _, KeyInit as _};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use hmac::Mac as _;
use hpke::kem::XWing;
use hpke::{Deserializable as _, Kem as _, Serializable as _};
use sha2::Sha256;

use crate::error::Error;

const VERSION_LINE: &str = "age-encryption.org/v1";
const X25519_INFO: &[u8] = b"age-encryption.org/v1/X25519";
/// Plaintext bytes in each payload chunk.
const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
const RECIPIENT_HRP: &str = "age";
const IDENTITY_HRP: &str = "age-secret-key-";
/// The hybrid recipient's stanza type, HPKE `info` and Bech32 prefixes (the spec's "MLKEM768-X25519 recipient type").
const HYBRID_STANZA: &str = "mlkem768x25519";
const HYBRID_INFO: &[u8] = b"age-encryption.org/mlkem768x25519";
const HYBRID_RECIPIENT_HRP: &str = "age1pq";
const HYBRID_IDENTITY_HRP: &str = "age-secret-key-pq-";
/// A hybrid recipient: the ML-KEM-768 encapsulation key (1184 bytes), then the X25519 point.
const HYBRID_PUBLIC: usize = 1216;
/// A hybrid stanza's encapsulated key: the ML-KEM-768 ciphertext (1088 bytes), then the X25519 share.
const HYBRID_ENC: usize = 1120;
/// A stanza's body: the 16-byte file key and its tag.
const WRAPPED: usize = 16 + TAG;

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD_NO_PAD
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("no random bytes: {err}")))?;
    Ok(bytes)
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0_u8; 32];
    // 32 bytes is far below HKDF-SHA-256's limit
    let _ = Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, &mut out);
    out
}

/// The public key a file is encrypted to: `age1...` (X25519), or `age1pq1...` (the hybrid MLKEM768-X25519).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient(Key);

/// A recipient's key, by its type.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    X25519([u8; 32]),
    Hybrid(Box<[u8; HYBRID_PUBLIC]>),
}

impl Recipient {
    /// # Errors
    ///
    /// When `text` is not an `age1...` X25519 recipient or an `age1pq1...` hybrid one.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        let bad = || Error::new("not an age recipient (age1..., or age1pq1... for a post-quantum one)");
        let (hrp, data) = bech32::decode(text).ok_or_else(bad)?;
        if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return Err(bad());
        }
        match hrp.as_str() {
            RECIPIENT_HRP => Ok(Self(Key::X25519(data.try_into().map_err(|_| bad())?))),
            HYBRID_RECIPIENT_HRP => {
                let key: Box<[u8; HYBRID_PUBLIC]> = data.into_boxed_slice().try_into().map_err(|_| bad())?;
                Ok(Self(Key::Hybrid(key)))
            }
            _ => Err(bad()),
        }
    }

    /// Whether this is the hybrid post-quantum recipient (`age1pq1...`).
    #[must_use]
    pub fn is_hybrid(&self) -> bool {
        matches!(self.0, Key::Hybrid(_))
    }
}

impl std::fmt::Display for Recipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Key::X25519(key) => f.write_str(&bech32::encode(RECIPIENT_HRP, key)),
            Key::Hybrid(key) => f.write_str(&bech32::encode(HYBRID_RECIPIENT_HRP, &key[..])),
        }
    }
}

/// The secret key that decrypts: `AGE-SECRET-KEY-1...` (X25519), or `AGE-SECRET-KEY-PQ-1...`, the 32-byte seed of a
/// hybrid key.
pub struct Identity {
    secret: [u8; 32],
    hybrid: bool,
}

impl Identity {
    /// A new X25519 identity.
    ///
    /// # Errors
    ///
    /// When the system has no random bytes.
    pub fn generate() -> Result<Self, Error> {
        Ok(Self {
            secret: random()?,
            hybrid: false,
        })
    }

    /// A new hybrid (MLKEM768-X25519) identity, as `age-keygen -pq` makes.
    ///
    /// # Errors
    ///
    /// When the system has no random bytes.
    pub fn generate_hybrid() -> Result<Self, Error> {
        Ok(Self {
            secret: random()?,
            hybrid: true,
        })
    }

    /// # Errors
    ///
    /// When `text` is not an `AGE-SECRET-KEY-1...` or `AGE-SECRET-KEY-PQ-1...` identity.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        let bad = || Error::new("not an age identity (AGE-SECRET-KEY-1..., or AGE-SECRET-KEY-PQ-1...)");
        let (hrp, data) = bech32::decode(text).ok_or_else(bad)?;
        if text.bytes().any(|byte| byte.is_ascii_lowercase()) {
            return Err(bad());
        }
        let hybrid = match hrp.as_str() {
            IDENTITY_HRP => false,
            HYBRID_IDENTITY_HRP => true,
            _ => return Err(bad()),
        };
        Ok(Self {
            secret: data.try_into().map_err(|_| bad())?,
            hybrid,
        })
    }

    #[must_use]
    pub fn recipient(&self) -> Recipient {
        if self.hybrid {
            let public = XWing::sk_to_pk(&self.hybrid_secret());
            let mut key = Box::new([0_u8; HYBRID_PUBLIC]);
            key.copy_from_slice(&public.to_bytes());
            Recipient(Key::Hybrid(key))
        } else {
            Recipient(Key::X25519(MontgomeryPoint::mul_base_clamped(self.secret).to_bytes()))
        }
    }

    /// The `AGE-SECRET-KEY-1...` or `AGE-SECRET-KEY-PQ-1...` text.
    #[must_use]
    pub fn secret_text(&self) -> String {
        let hrp = if self.hybrid { HYBRID_IDENTITY_HRP } else { IDENTITY_HRP };
        bech32::encode(hrp, &self.secret).to_ascii_uppercase()
    }

    /// The hybrid private key this identity's seed is.
    fn hybrid_secret(&self) -> <XWing as hpke::Kem>::PrivateKey {
        <XWing as hpke::Kem>::PrivateKey::from_bytes(&self.secret).expect("a hybrid private key is its 32-byte seed")
    }
}

/// The system's random bytes as the generator the hpke crate takes. That one cannot fail, so a failure is kept here
/// and its bytes left zero: [`hybrid_stanza`] drops what was made with them.
struct SealRng {
    failed: bool,
}

impl hpke::rand_core::TryRng for SealRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0_u8; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0_u8; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), Infallible> {
        if getrandom::fill(out).is_err() {
            self.failed = true;
            out.fill(0);
        }
        Ok(())
    }
}

impl hpke::rand_core::TryCryptoRng for SealRng {}

/// The X25519 stanza that wraps `file_key` to `recipient`.
fn x25519_stanza(recipient: &[u8; 32], file_key: &[u8; 16]) -> Result<String, Error> {
    let ephemeral: [u8; 32] = random()?;
    let share = MontgomeryPoint::mul_base_clamped(ephemeral).to_bytes();
    let shared = MontgomeryPoint(*recipient).mul_clamped(ephemeral).to_bytes();
    if shared == [0; 32] {
        return Err(Error::new("the age recipient is a low-order point"));
    }
    let mut salt = [0_u8; 64];
    salt[..32].copy_from_slice(&share);
    salt[32..].copy_from_slice(recipient);
    let wrap_key = hkdf(&salt, &shared, X25519_INFO);
    let wrapped = ChaCha20Poly1305::new(&wrap_key.into())
        .encrypt(&Nonce::default(), &file_key[..])
        .map_err(|_| Error::new("could not wrap the age file key"))?;
    // the wrapped key is 32 bytes, 43 base64 characters: one stanza line, shorter than 64
    Ok(format!("-> X25519 {}\n{}", b64().encode(share), b64().encode(&wrapped)))
}

/// The hybrid stanza that wraps `file_key` to `recipient`: HPKE SealBase, the encapsulated key as the stanza's
/// argument and the sealed file key as its body.
fn hybrid_stanza(recipient: &[u8; HYBRID_PUBLIC], file_key: &[u8; 16]) -> Result<String, Error> {
    let not_a_key = || Error::new("the age recipient is not a hybrid public key");
    let public = <XWing as hpke::Kem>::PublicKey::from_bytes(recipient).map_err(|_| not_a_key())?;
    let mut rng = SealRng { failed: false };
    let (enc, wrapped) = hpke::single_shot_seal_with_rng::<hpke::aead::ChaCha20Poly1305, hpke::kdf::HkdfSha256, XWing>(
        &hpke::OpModeS::Base,
        &public,
        HYBRID_INFO,
        &file_key[..],
        &[],
        &mut rng,
    )
    .map_err(|_| not_a_key())?;
    if rng.failed {
        return Err(Error::new("no random bytes"));
    }
    // as the X25519 one, the body is 32 bytes: one stanza line, shorter than 64
    Ok(format!(
        "-> {HYBRID_STANZA} {}\n{}",
        b64().encode(enc.to_bytes()),
        b64().encode(&wrapped)
    ))
}

/// The header for a fresh file key and the MAC that ends it: `age-encryption.org/v1`, the recipient's one stanza,
/// `--- mac`.
fn header(recipient: &Recipient, file_key: &[u8; 16]) -> Result<Vec<u8>, Error> {
    let stanza = match &recipient.0 {
        Key::X25519(key) => x25519_stanza(key, file_key)?,
        Key::Hybrid(key) => hybrid_stanza(key, file_key)?,
    };
    let mut text = format!("{VERSION_LINE}\n{stanza}\n---");
    let mac_key = hkdf(&[], file_key, b"header");
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(&mac_key).map_err(|_| Error::new("bad header MAC key"))?;
    mac.update(text.as_bytes());
    text.push(' ');
    text.push_str(&b64().encode(mac.finalize().into_bytes()));
    text.push('\n');
    Ok(text.into_bytes())
}

fn chunk_nonce(counter: u64, last: bool) -> Nonce {
    let mut nonce = Nonce::default();
    nonce[3..11].copy_from_slice(&counter.to_be_bytes());
    nonce[11] = u8::from(last);
    nonce
}

/// Encrypts what is written to it into `inner`. [`finish`](Self::finish) writes the last chunk; a file dropped
/// before that does not decrypt.
pub struct Encryptor<W: Write> {
    inner: W,
    cipher: ChaCha20Poly1305,
    buffer: Vec<u8>,
    counter: u64,
}

impl<W: Write> Encryptor<W> {
    /// Write the header and the payload nonce to `inner`.
    ///
    /// # Errors
    ///
    /// When the system has no random bytes or `inner` fails.
    pub fn new(mut inner: W, recipient: &Recipient) -> Result<Self, Error> {
        let file_key: [u8; 16] = random()?;
        let nonce: [u8; 16] = random()?;
        let io = |err| Error::new("could not write the age header").with_source(err);
        inner.write_all(&header(recipient, &file_key)?).map_err(io)?;
        inner.write_all(&nonce).map_err(io)?;
        let payload_key = hkdf(&nonce, &file_key, b"payload");
        Ok(Self {
            inner,
            cipher: ChaCha20Poly1305::new(&payload_key.into()),
            buffer: Vec::with_capacity(CHUNK + TAG),
            counter: 0,
        })
    }

    fn seal(&mut self, last: bool) -> io::Result<()> {
        let sealed = self
            .cipher
            .encrypt(&chunk_nonce(self.counter, last), self.buffer.as_slice())
            .map_err(|_| io::Error::other("age chunk encryption failed"))?;
        self.inner.write_all(&sealed)?;
        self.buffer.clear();
        self.counter += 1;
        Ok(())
    }

    /// Seal the last chunk and return `inner`, flushed.
    ///
    /// # Errors
    ///
    /// When `inner` fails.
    pub fn finish(mut self) -> io::Result<W> {
        self.seal(true)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for Encryptor<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // a full chunk is sealed only once more follows, so the one `finish` seals is the last and not empty
        if self.buffer.len() == CHUNK && !data.is_empty() {
            self.seal(false)?;
        }
        let take = data.len().min(CHUNK - self.buffer.len());
        self.buffer.extend_from_slice(&data[..take]);
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The longest age header read: a file has one stanza here, a few hundred bytes; one from another tool may have a few.
const HEADER_MAX: usize = 64 * 1024;

fn bad(what: &str) -> Error {
    Error::new(format!("not a readable age file: {what}"))
}

/// The header of an age file, read from `input` to the end of its `---` line, at most [`HEADER_MAX`] bytes.
fn read_header(input: &mut dyn Read) -> Result<Vec<u8>, Error> {
    let mut header = Vec::with_capacity(256);
    let mut line_start = 0;
    let mut byte = [0_u8; 1];
    loop {
        let read = input
            .read(&mut byte)
            .map_err(|err| Error::new("could not read the age file").with_source(err))?;
        if read == 0 {
            return Err(bad("header"));
        }
        header.push(byte[0]);
        if byte[0] == b'\n' {
            if header[line_start..].starts_with(b"---") {
                return Ok(header);
            }
            line_start = header.len();
        }
        if header.len() > HEADER_MAX {
            return Err(bad("header too long"));
        }
    }
}

/// The file key `header` (its lines to the `---` one) wraps for `identity`, its MAC checked.
fn file_key_of(identity: &Identity, header: &[u8]) -> Result<[u8; 16], Error> {
    let text = std::str::from_utf8(header).map_err(|_| bad("header"))?;
    let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(text).split('\n').collect();
    if lines.first() != Some(&VERSION_LINE) {
        return Err(bad("version"));
    }
    let mut file_key: Option<[u8; 16]> = None;
    let mut index = 1;
    while index + 1 < lines.len() {
        let args: Vec<&str> = lines[index].split(' ').collect();
        if args.first() != Some(&"->") {
            return Err(bad("stanza"));
        }
        // a body runs to its first line shorter than 64 characters
        let mut body = String::new();
        index += 1;
        while index + 1 < lines.len() {
            let line = lines[index];
            body.push_str(line);
            index += 1;
            if line.len() < 64 {
                break;
            }
        }
        // a stanza of another type than the identity's is not for it (the spec: ignored)
        let kind = if identity.hybrid { HYBRID_STANZA } else { "X25519" };
        if args.get(1) != Some(&kind) || file_key.is_some() {
            continue;
        }
        file_key = if identity.hybrid {
            open_hybrid(identity, &args, &body)?
        } else {
            open_x25519(identity, &args, &body)?
        };
    }
    let file_key = file_key.ok_or_else(|| bad("no stanza for this identity"))?;
    let mac_line = lines.last().copied().unwrap_or("");
    let mac = b64()
        .decode(mac_line.strip_prefix("--- ").unwrap_or(""))
        .map_err(|_| bad("MAC"))?;
    // the MAC covers the header up to and with the `---` of its last line
    let covered = header.len() - 1 - mac_line.len() + 3;
    let mut check = hmac::Hmac::<Sha256>::new_from_slice(&hkdf(&[], &file_key, b"header")).map_err(|_| bad("MAC"))?;
    check.update(&header[..covered]);
    check.verify_slice(&mac).map_err(|_| bad("header MAC"))?;
    Ok(file_key)
}

/// The file key an X25519 stanza (its arguments and body) wraps for `identity`; none when it is another recipient's.
fn open_x25519(identity: &Identity, args: &[&str], body: &str) -> Result<Option<[u8; 16]>, Error> {
    let share: [u8; 32] = b64()
        .decode(args.get(2).copied().unwrap_or(""))
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("stanza"))?;
    let wrapped = b64().decode(body).map_err(|_| bad("stanza"))?;
    let shared = MontgomeryPoint(share).mul_clamped(identity.secret).to_bytes();
    // the spec's rule: a low-order share gives a key anyone can compute
    if shared == [0; 32] {
        return Err(bad("stanza with a low-order share"));
    }
    let mut salt = [0_u8; 64];
    salt[..32].copy_from_slice(&share);
    salt[32..].copy_from_slice(&MontgomeryPoint::mul_base_clamped(identity.secret).to_bytes());
    let wrap_key = hkdf(&salt, &shared, X25519_INFO);
    Ok(ChaCha20Poly1305::new(&wrap_key.into())
        .decrypt(&Nonce::default(), wrapped.as_slice())
        .ok()
        .and_then(|key| <[u8; 16]>::try_from(key.as_slice()).ok()))
}

/// The file key a hybrid stanza wraps for `identity`; none when it is another recipient's. The spec's rules: exactly
/// two arguments, the second the canonical base64 of 1120 bytes, and a body of exactly 32 bytes, checked before
/// anything is decrypted.
fn open_hybrid(identity: &Identity, args: &[&str], body: &str) -> Result<Option<[u8; 16]>, Error> {
    let [_, _, enc] = args else {
        return Err(bad("stanza"));
    };
    let enc: [u8; HYBRID_ENC] = b64()
        .decode(enc)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("stanza"))?;
    let wrapped: [u8; WRAPPED] = b64()
        .decode(body)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("stanza"))?;
    let enc = <XWing as hpke::Kem>::EncappedKey::from_bytes(&enc).map_err(|_| bad("stanza"))?;
    Ok(
        hpke::single_shot_open::<hpke::aead::ChaCha20Poly1305, hpke::kdf::HkdfSha256, XWing>(
            &hpke::OpModeR::Base,
            &identity.hybrid_secret(),
            &enc,
            HYBRID_INFO,
            &wrapped,
            &[],
        )
        .ok()
        .and_then(|key| <[u8; 16]>::try_from(key.as_slice()).ok()),
    )
}

/// Reads an age file encrypted to an identity's recipient as its plain text, one chunk in memory at a time. Each
/// chunk is checked before any of it is handed on, so what it gives was written by the file's author; a file cut
/// short at a chunk's end is an error at that end, not a shorter text.
pub struct Decryptor<R: Read> {
    inner: R,
    cipher: ChaCha20Poly1305,
    counter: u64,
    /// The plain text of the chunk being handed on, and how much of it was.
    plain: Vec<u8>,
    at: usize,
    /// A byte read past a full chunk, the first of the next one.
    next: Option<u8>,
    done: bool,
}

impl<R: Read> Decryptor<R> {
    /// Read the header and the payload nonce from `inner` and open the file key with `identity`.
    ///
    /// # Errors
    ///
    /// When the file is not age v1 with a stanza for `identity`, its header MAC does not hold, or it cannot be
    /// read.
    pub fn new(mut inner: R, identity: &Identity) -> Result<Self, Error> {
        let header = read_header(&mut inner)?;
        let file_key = file_key_of(identity, &header)?;
        let mut nonce = [0_u8; 16];
        inner.read_exact(&mut nonce).map_err(|_| bad("nonce"))?;
        Ok(Self {
            inner,
            cipher: ChaCha20Poly1305::new(&hkdf(&nonce, &file_key, b"payload").into()),
            counter: 0,
            plain: Vec::new(),
            at: 0,
            next: None,
            done: false,
        })
    }

    /// Read and open the next chunk into `plain`; false at the end of the file.
    fn next_chunk(&mut self) -> io::Result<bool> {
        if self.done {
            return Ok(false);
        }
        let mut sealed = Vec::with_capacity(CHUNK + TAG);
        if let Some(byte) = self.next.take() {
            sealed.push(byte);
        }
        let mut filled = sealed.len();
        sealed.resize(CHUNK + TAG, 0);
        while filled < sealed.len() {
            let read = self.inner.read(&mut sealed[filled..])?;
            if read == 0 {
                break;
            }
            filled += read;
        }
        sealed.truncate(filled);
        // a full chunk is the last one only when nothing follows it
        let mut last = filled < CHUNK + TAG;
        if !last {
            let mut byte = [0_u8; 1];
            let read = loop {
                match self.inner.read(&mut byte) {
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                    other => break other?,
                }
            };
            if read == 0 {
                last = true;
            } else {
                self.next = Some(byte[0]);
            }
        }
        let cut = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "not a readable age file: payload changed or cut short",
            )
        };
        if sealed.is_empty() {
            return Err(cut());
        }
        let plain = self
            .cipher
            .decrypt(&chunk_nonce(self.counter, last), sealed.as_slice())
            .map_err(|_| cut())?;
        // only a file's one chunk may be empty
        if plain.is_empty() && self.counter > 0 {
            return Err(cut());
        }
        self.counter += 1;
        self.done = last;
        self.plain = plain;
        self.at = 0;
        Ok(true)
    }
}

impl<R: Read> Read for Decryptor<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.plain.len() {
            if !self.next_chunk()? {
                return Ok(0);
            }
        }
        let take = out.len().min(self.plain.len() - self.at);
        out[..take].copy_from_slice(&self.plain[self.at..self.at + take]);
        self.at += take;
        Ok(take)
    }
}

/// Decrypt a whole age file encrypted to `identity`'s recipient.
///
/// # Errors
///
/// When the file is not age v1 with a stanza for `identity`, or it was changed or cut short.
pub fn decrypt(identity: &Identity, input: &mut dyn Read) -> Result<Vec<u8>, Error> {
    let mut reader = Decryptor::new(input, identity)?;
    let mut out = Vec::new();
    reader
        .read_to_end(&mut out)
        .map_err(|err| bad(&err.to_string().replace("not a readable age file: ", "")))?;
    Ok(out)
}

/// Bech32 (BIP 173, not bech32m) of 8-bit data, as age writes its keys; no length limit.
mod bech32 {
    const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    const GEN: [u32; 5] = [0x3b6a_57b2, 0x2650_8e6d, 0x1ea1_19fa, 0x3d42_33dd, 0x2a14_62b3];

    fn polymod(values: impl Iterator<Item = u8>) -> u32 {
        let mut chk = 1_u32;
        for value in values {
            let top = chk >> 25;
            chk = ((chk & 0x01ff_ffff) << 5) ^ u32::from(value);
            for (bit, generator) in GEN.iter().enumerate() {
                if (top >> bit) & 1 == 1 {
                    chk ^= generator;
                }
            }
        }
        chk
    }

    fn hrp_expand(hrp: &str) -> Vec<u8> {
        let bytes = hrp.as_bytes();
        let mut out: Vec<u8> = bytes.iter().map(|byte| byte >> 5).collect();
        out.push(0);
        out.extend(bytes.iter().map(|byte| byte & 31));
        out
    }

    fn regroup(data: &[u8], from: u32, to: u32, pad: bool) -> Option<Vec<u8>> {
        let mut acc = 0_u32;
        let mut bits = 0_u32;
        let mut out = Vec::new();
        let max = (1_u32 << to) - 1;
        for value in data {
            acc = (acc << from) | u32::from(*value);
            bits += from;
            while bits >= to {
                bits -= to;
                out.push(((acc >> bits) & max) as u8);
            }
        }
        if pad {
            if bits > 0 {
                out.push(((acc << (to - bits)) & max) as u8);
            }
        } else if bits >= from || (acc << (to - bits)) & max != 0 {
            return None;
        }
        Some(out)
    }

    pub(super) fn encode(hrp: &str, data: &[u8]) -> String {
        let values = regroup(data, 8, 5, true).unwrap_or_default();
        let checked = polymod(hrp_expand(hrp).into_iter().chain(values.iter().copied()).chain([0; 6])) ^ 1;
        let mut out = format!("{hrp}1");
        for value in values
            .iter()
            .copied()
            .chain((0..6).map(|i| ((checked >> (5 * (5 - i))) & 31) as u8))
        {
            out.push(char::from(CHARSET[usize::from(value)]));
        }
        out
    }

    /// The lowercase human-readable part and the data, when the checksum holds. Mixed case is refused.
    pub(super) fn decode(text: &str) -> Option<(String, Vec<u8>)> {
        if text.bytes().any(|byte| byte.is_ascii_lowercase()) && text.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return None;
        }
        let lower = text.to_ascii_lowercase();
        let split = lower.rfind('1')?;
        let (hrp, rest) = (&lower[..split], &lower[split + 1..]);
        if hrp.is_empty() || rest.len() < 6 {
            return None;
        }
        let values: Vec<u8> = rest
            .bytes()
            .map(|byte| CHARSET.iter().position(|c| *c == byte).map(|at| at as u8))
            .collect::<Option<_>>()?;
        if polymod(hrp_expand(hrp).into_iter().chain(values.iter().copied())) != 1 {
            return None;
        }
        let data = regroup(&values[..values.len() - 6], 5, 8, false)?;
        Some((hrp.to_string(), data))
    }
}

#[cfg(test)]
#[path = "age_tests.rs"]
mod tests;
