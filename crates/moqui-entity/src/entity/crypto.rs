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

//! Field encryption, no database. New values are written in the `v2` format: AES-256-GCM under a field key with the
//! entity, field and primary key as associated data (plans/archive/Sealed-Secrets.md §3.2, [`seal_v2`]). The formats of Java's
//! `EntityJavaUtil.enDeCrypt` (AES-128-CBC with a constant IV, and DES) are read for data written by Moqui Java.

use aes::Aes128;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use cbc::{Decryptor, Encryptor};
use des::Des;
use md5::{Digest, Md5};
use moqui_lib::error::Error;
use moqui_vault::aead;
use moqui_vault::kdf::hkdf_sha256;
use moqui_vault::keys::Key32;
use moqui_vault::rng::OsRng;
use sha2::Sha256;

const CONSTANT_IV: &str = "WeNeedAtLeast32CharactersFor256BitBlockSizeToHaveAConstantIVForQueryByEncryptedValue";
const _: () = assert!(CONSTANT_IV.len() >= 16);

const SALT_LEN: usize = 8;
const SALT_PAD: u8 = 0x45;
const DEFAULT_SALT: &str = "default1";
const DEFAULT_ALGO: &str = "PBEWithHmacSHA256AndAES_128";
const DES_ALGO: &str = "PBEWithMD5AndDES";
const AES_KEY_LEN: usize = 16;
const AES_BLOCK: usize = 16;
const DES_BLOCK: usize = 8;
const MISSING_PASS: &str = "No entity-facade.@crypt-pass setting found, NOT doing encryption";
/// A crypt pass that starts so refuses every encrypt and decrypt with the rest as the error: what the framework installs
/// when no pass may be used yet (a production boot before its seal is made, plans/archive/Sealed-Secrets.md S4), so a field is
/// neither written under a throwaway key nor in the clear.
pub const REFUSED_PASS_PREFIX: &str = "\u{0}refused:";

#[derive(Clone)]
pub struct CryptConfig {
    pub pass: String,
    pub salt: String,
    pub iterations: u32,
    pub algorithm: String,
}

/// The pass phrase is cleared when the config drops (plans/archive/Sealed-Secrets.md §3.5): a facade's crypt pass and every copy
/// of it leave no plain text behind in freed memory.
impl Drop for CryptConfig {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.pass);
    }
}

/// Leaves out the pass phrase.
impl std::fmt::Debug for CryptConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CryptConfig")
            .field("pass", &"<redacted>")
            .field("salt", &self.salt)
            .field("iterations", &self.iterations)
            .field("algorithm", &self.algorithm)
            .finish()
    }
}

pub fn encrypt(plain: &str, config: &CryptConfig) -> Result<String, Error> {
    let material = load(config)?;
    let iv = constant_iv(material.scheme);
    let ciphertext = crypt_bytes(&material, true, iv, plain.as_bytes())?;
    let encoded = URL_SAFE.encode(ciphertext);
    Ok(format!(":{encoded}"))
}

pub fn decrypt(stored: &str, config: &CryptConfig) -> Result<String, Error> {
    let material = load(config)?;
    let (iv, ciphertext) = decode_stored(stored, material.scheme, material.algorithm)?;
    let plain = crypt_bytes(&material, false, &iv, &ciphertext)?;
    String::from_utf8(plain).map_err(|err| crypt_error(material.algorithm).with_source(err))
}

pub fn decrypt_with_alts(stored: &str, primary: &CryptConfig, alts: &[CryptConfig]) -> Result<String, Error> {
    let original = match decrypt(stored, primary) {
        Ok(plain) => return Ok(plain),
        Err(err) => err,
    };
    for alt in alts {
        if let Ok(plain) = decrypt(stored, alt) {
            return Ok(plain);
        }
    }
    Err(original)
}

#[derive(Clone, Copy)]
enum Scheme {
    Aes,
    Des,
}

struct Loaded<'a> {
    password: Vec<u8>,
    salt: [u8; SALT_LEN],
    iterations: u32,
    algorithm: &'a str,
    scheme: Scheme,
}

fn load(config: &CryptConfig) -> Result<Loaded<'_>, Error> {
    if let Some(why) = config.pass.strip_prefix(REFUSED_PASS_PREFIX) {
        return Err(Error::new(why.to_string()));
    }
    if config.pass.is_empty() {
        return Err(Error::new(MISSING_PASS));
    }
    let algorithm = if config.algorithm.is_empty() {
        DEFAULT_ALGO
    } else {
        config.algorithm.as_str()
    };
    if config.iterations == 0 {
        return Err(crypt_error(algorithm));
    }
    Ok(Loaded {
        password: password_bytes(&config.pass)?,
        salt: salt_bytes(&config.salt),
        iterations: config.iterations,
        algorithm,
        scheme: scheme_for(algorithm)?,
    })
}

fn scheme_for(algorithm: &str) -> Result<Scheme, Error> {
    if algorithm.eq_ignore_ascii_case(DEFAULT_ALGO) {
        Ok(Scheme::Aes)
    } else if algorithm.eq_ignore_ascii_case(DES_ALGO) {
        Ok(Scheme::Des)
    } else {
        Err(crypt_error(algorithm))
    }
}

fn crypt_error(algorithm: &str) -> Error {
    Error::new(format!("Encryption error with algo {algorithm}"))
}

/// As Java's `PBEKey`: the pass phrase must be printable ASCII, not truncated to bytes.
fn password_bytes(pass: &str) -> Result<Vec<u8>, Error> {
    if pass.bytes().any(|byte| !(0x20..=0x7e).contains(&byte)) {
        return Err(Error::new("Password is not ASCII"));
    }
    Ok(pass.as_bytes().to_vec())
}

fn salt_bytes(salt: &str) -> [u8; SALT_LEN] {
    let source = if salt.is_empty() { DEFAULT_SALT } else { salt };
    let raw = source.as_bytes();
    let mut out = [SALT_PAD; SALT_LEN];
    let n = raw.len().min(SALT_LEN);
    out[..n].copy_from_slice(&raw[..n]);
    out
}

fn constant_iv(scheme: Scheme) -> &'static [u8] {
    match scheme {
        Scheme::Aes => &CONSTANT_IV.as_bytes()[..AES_BLOCK],
        Scheme::Des => &CONSTANT_IV.as_bytes()[..DES_BLOCK],
    }
}

fn decode_stored(stored: &str, scheme: Scheme, algorithm: &str) -> Result<(Vec<u8>, Vec<u8>), Error> {
    if let Some((prefix, body)) = stored.split_once(':') {
        let iv = if prefix.is_empty() {
            constant_iv(scheme).to_vec()
        } else {
            URL_SAFE
                .decode(prefix)
                .map_err(|err| crypt_error(algorithm).with_source(err))?
        };
        let ciphertext = URL_SAFE
            .decode(body)
            .map_err(|err| crypt_error(algorithm).with_source(err))?;
        return Ok((iv, ciphertext));
    }
    let ciphertext = parse_hex(stored).ok_or_else(|| crypt_error(algorithm))?;
    Ok((constant_iv(scheme).to_vec(), ciphertext))
}

fn parse_hex(value: &str) -> Option<Vec<u8>> {
    let bytes = value.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn crypt_bytes(material: &Loaded<'_>, encrypting: bool, iv: &[u8], input: &[u8]) -> Result<Vec<u8>, Error> {
    match material.scheme {
        Scheme::Aes => {
            let key = pbes2_aes_key(&material.password, &material.salt, material.iterations);
            let iv = array_from::<AES_BLOCK>(iv, material.algorithm)?;
            if encrypting {
                Ok(aes_encrypt(key, iv, input))
            } else {
                aes_decrypt(key, iv, input, material.algorithm)
            }
        }
        Scheme::Des => {
            let (key, derived_iv) = pbes1_md5_des(&material.password, &material.salt, material.iterations);
            if encrypting {
                Ok(des_encrypt(key, derived_iv, input))
            } else {
                des_decrypt(key, derived_iv, input, material.algorithm)
            }
        }
    }
}

fn array_from<const N: usize>(bytes: &[u8], algorithm: &str) -> Result<[u8; N], Error> {
    <[u8; N]>::try_from(bytes).map_err(|err| crypt_error(algorithm).with_source(err))
}

fn pbes2_aes_key(password: &[u8], salt: &[u8], iterations: u32) -> [u8; AES_KEY_LEN] {
    pbkdf2::pbkdf2_hmac_array::<Sha256, AES_KEY_LEN>(password, salt, iterations)
}

fn pbes1_md5_des(password: &[u8], salt: &[u8], iterations: u32) -> ([u8; DES_BLOCK], [u8; DES_BLOCK]) {
    let mut hasher = Md5::new();
    hasher.update(password);
    hasher.update(salt);
    let mut digest = hasher.finalize();
    for _ in 1..iterations {
        digest = Md5::digest(digest);
    }
    let mut key = [0u8; DES_BLOCK];
    let mut iv = [0u8; DES_BLOCK];
    key.copy_from_slice(&digest[..DES_BLOCK]);
    iv.copy_from_slice(&digest[DES_BLOCK..]);
    (key, iv)
}

fn aes_encrypt(key: [u8; AES_KEY_LEN], iv: [u8; AES_BLOCK], plain: &[u8]) -> Vec<u8> {
    Encryptor::<Aes128>::new(&key.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(plain)
}

fn aes_decrypt(
    key: [u8; AES_KEY_LEN],
    iv: [u8; AES_BLOCK],
    ciphertext: &[u8],
    algorithm: &str,
) -> Result<Vec<u8>, Error> {
    Decryptor::<Aes128>::new(&key.into(), &iv.into())
        .decrypt_padded_vec::<Pkcs7>(ciphertext)
        .map_err(|err| crypt_error(algorithm).with_source(err))
}

fn des_encrypt(key: [u8; DES_BLOCK], iv: [u8; DES_BLOCK], plain: &[u8]) -> Vec<u8> {
    Encryptor::<Des>::new(&key.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(plain)
}

fn des_decrypt(
    key: [u8; DES_BLOCK],
    iv: [u8; DES_BLOCK],
    ciphertext: &[u8],
    algorithm: &str,
) -> Result<Vec<u8>, Error> {
    Decryptor::<Des>::new(&key.into(), &iv.into())
        .decrypt_padded_vec::<Pkcs7>(ciphertext)
        .map_err(|err| crypt_error(algorithm).with_source(err))
}

/// The prefix of a value in the `v2` field format (plans/archive/Sealed-Secrets.md §3.2).
pub const V2_PREFIX: &str = "v2:";
const V2_DOMAIN: &[u8] = b"moqui-field v2";
const PASS_KEY_SALT: &[u8] = b"moqui-entity field-key";

/// The field data keys in memory: the version new values are written under, and the versions that only decrypt
/// (plans/archive/Sealed-Secrets.md §3.1). A key id names its version in each stored value; it is never a secret. `Debug` shows
/// the ids only.
#[derive(Clone)]
pub struct FieldKeys {
    active: (String, Key32),
    /// [`key_tag`] of the active key, which its writes are counted under.
    active_tag: [u8; 8],
    others: Vec<(String, Key32)>,
}

impl std::fmt::Debug for FieldKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FieldKeys")
            .field("active", &self.active.0)
            .field("others", &self.others.iter().map(|(id, _)| id).collect::<Vec<_>>())
            .finish()
    }
}

impl FieldKeys {
    /// The keys with `id` as the version new values are written under.
    ///
    /// # Errors
    ///
    /// An id that is empty or holds a colon, which the stored form could not carry.
    pub fn new(id: impl Into<String>, key: Key32) -> Result<Self, Error> {
        let id = id.into();
        check_key_id(&id)?;
        let active_tag = key_tag(&key);
        Ok(Self {
            active: (id, key),
            active_tag,
            others: Vec::new(),
        })
    }

    /// Add a version that only decrypts; one whose id is already held is left out.
    ///
    /// # Errors
    ///
    /// An id that is empty or holds a colon.
    pub fn add_decrypt_only(&mut self, id: impl Into<String>, key: Key32) -> Result<(), Error> {
        let id = id.into();
        check_key_id(&id)?;
        if self.find(&id).is_none() {
            self.others.push((id, key));
        }
        Ok(())
    }

    /// The id of the version new values are written under.
    #[must_use]
    pub fn active_id(&self) -> &str {
        &self.active.0
    }

    /// The ids of every version held, the active one first.
    #[must_use]
    pub fn ids(&self) -> Vec<&str> {
        std::iter::once(self.active.0.as_str())
            .chain(self.others.iter().map(|(id, _)| id.as_str()))
            .collect()
    }

    fn find(&self, id: &str) -> Option<&Key32> {
        std::iter::once(&self.active)
            .chain(self.others.iter())
            .find(|(held, _)| held == id)
            .map(|(_, key)| key)
    }
}

fn check_key_id(id: &str) -> Result<(), Error> {
    if id.is_empty() || id.contains(':') {
        return Err(Error::new(format!("{id:?} is not a field key id")));
    }
    Ok(())
}

/// The field data key a crypt pass gives where there is no keyring (a boot with no seal, a test): HKDF-SHA256 of the
/// pass, with an id that names it without giving it, so a value written under one pass is told from another's. A pass
/// the framework refused ([`REFUSED_PASS_PREFIX`]) is an error with its reason; an empty one is
/// [`MISSING_PASS`]'s.
///
/// # Errors
///
/// A refused or empty pass.
pub fn pass_field_key(pass: &str) -> Result<(String, Key32), Error> {
    if let Some(why) = pass.strip_prefix(REFUSED_PASS_PREFIX) {
        return Err(Error::new(why.to_string()));
    }
    if pass.is_empty() {
        return Err(Error::new(MISSING_PASS));
    }
    let key = hkdf_sha256(pass.as_bytes(), PASS_KEY_SALT, b"field");
    let tag = hkdf_sha256(key.as_bytes(), PASS_KEY_SALT, b"key-id");
    let id: String = tag.as_bytes()[..6].iter().map(|byte| format!("{byte:02x}")).collect();
    Ok((format!("p{id}"), key))
}

/// What a `v2` value is bound to: its entity, its field and its row's primary key, in definition order
/// (plans/archive/Sealed-Secrets.md §3.2). A value copied into another row, field or entity does not open.
pub struct FieldAd<'a> {
    pub entity: &'a str,
    pub field: &'a str,
    pub pk: &'a [String],
}

impl FieldAd<'_> {
    fn parts<'b>(&'b self, key_id: &'b str) -> Vec<&'b [u8]> {
        let mut parts: Vec<&[u8]> = vec![
            V2_DOMAIN,
            key_id.as_bytes(),
            self.entity.as_bytes(),
            self.field.as_bytes(),
        ];
        parts.extend(self.pk.iter().map(String::as_bytes));
        parts
    }
}

/// The key of one field under a data key: HKDF with the label `field:<entity>.<field>`, so a value of one field is
/// never under the key of another.
fn field_subkey(data_key: &Key32, ad: &FieldAd<'_>) -> Key32 {
    let label = format!("field:{}.{}", ad.entity, ad.field);
    hkdf_sha256(data_key.as_bytes(), V2_DOMAIN, label.as_bytes())
}

/// The blind index of `plain` in the field `entity`.`field` under the active key version (plans/archive/Sealed-Secrets.md
/// §3.2, Blind index): `<keyId>:` and a base64url HMAC-SHA256, the field's own column holds it.
#[must_use]
pub fn blind_index(keys: &FieldKeys, entity: &str, field: &str, plain: &str) -> String {
    let (id, data_key) = (&keys.active.0, &keys.active.1);
    blind_index_under(id, data_key, entity, field, plain)
}

/// The blind index of `plain` under every key version held, the active one first: a find by value compares the
/// column with each, so a row written under a version a rewrap has not moved yet is still found.
#[must_use]
pub fn blind_indexes(keys: &FieldKeys, entity: &str, field: &str, plain: &str) -> Vec<String> {
    std::iter::once(&keys.active)
        .chain(keys.others.iter())
        .map(|(id, data_key)| blind_index_under(id, data_key, entity, field, plain))
        .collect()
}

/// The key of a field's blind index under one data key version: HKDF with the label `field-index:<entity>.<field>`,
/// apart from the key its values are encrypted under, and from every other field's.
fn blind_index_under(id: &str, data_key: &Key32, entity: &str, field: &str, plain: &str) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let label = format!("field-index:{entity}.{field}");
    let index_key = hkdf_sha256(data_key.as_bytes(), V2_DOMAIN, label.as_bytes());
    let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(index_key.as_bytes()) else {
        unreachable!("HMAC takes a key of any length")
    };
    mac.update(&aead::associated_data(&[
        b"moqui-field-index v1",
        entity.as_bytes(),
        field.as_bytes(),
        plain.as_bytes(),
    ]));
    format!("{id}:{}", URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

/// The HMAC of an encrypted field's value for its line in the decrypt log (plans/archive/Sealed-Secrets.md §3.10): HMAC-SHA256
/// under a key derived from the active field data key with the label `audit`, apart from every field's own key and
/// blind index, over the entity, the field and the value, prefixed with the key version, so a known value can be
/// matched in the log without the log holding it.
#[must_use]
pub fn audit_hmac(keys: &FieldKeys, entity: &str, field: &str, plain: &str) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let (id, data_key) = (&keys.active.0, &keys.active.1);
    let audit_key = hkdf_sha256(data_key.as_bytes(), V2_DOMAIN, b"audit");
    let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(audit_key.as_bytes()) else {
        unreachable!("HMAC takes a key of any length")
    };
    mac.update(&aead::associated_data(&[
        b"moqui-audit v1",
        entity.as_bytes(),
        field.as_bytes(),
        plain.as_bytes(),
    ]));
    format!("{id}:{}", URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

/// Whether `stored` is in the `v2` format.
#[must_use]
pub fn is_v2(stored: &str) -> bool {
    stored.starts_with(V2_PREFIX)
}

/// Whether `text` is a whole `v2` envelope as [`seal_v2`] writes one: `v2:<key id>:` then a 96-bit nonce
/// and at least a tag, both base64url. A value a caller gives that only starts with `v2:` is not one, so it is sealed as
/// text; one that is, and does not open for its row, is refused rather than sealed again (plans/archive/Sealed-Secrets.md §3.10).
#[must_use]
pub fn looks_sealed(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(V2_PREFIX) else {
        return false;
    };
    let mut parts = rest.splitn(3, ':');
    let (Some(id), Some(nonce), Some(body)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    // a keyring version (`field.2`) or a crypt pass's (`p` and hex)
    let key_id = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_');
    key_id
        && URL_SAFE_NO_PAD
            .decode(nonce)
            .is_ok_and(|nonce| nonce.len() == aead::NONCE_LEN)
        && URL_SAFE_NO_PAD.decode(body).is_ok_and(|body| body.len() >= 16)
}

/// A short tag of `key` that names it among keys of one id: a write count is kept under its key id and this tag, so the
/// keyring adds it only to the row whose key it is, not to a row of the same id in another keyring (two facades of a
/// process, a restore). A truncated SHA-256 of a fixed label and the key: it gives nothing of the key.
#[must_use]
pub fn key_tag(key: &Key32) -> [u8; 8] {
    let mut hash = <Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut hash, b"moqui write count tag v1");
    sha2::Digest::update(&mut hash, key.as_bytes());
    let digest = sha2::Digest::finalize(hash);
    let mut tag = [0u8; 8];
    tag.copy_from_slice(&digest[..8]);
    tag
}

/// Values sealed under one key version since the counts were last taken ([`take_write_counts`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteCount {
    pub key_id: String,
    /// [`key_tag`] of the key the values were sealed under.
    pub tag: [u8; 8],
    pub count: u64,
}

/// The values sealed under each key version since the counts were last taken ([`take_write_counts`]), by key id and
/// [`key_tag`]: the keyring adds them to its rows, so the Keys screen warns well before a version nears the nonce limit
/// of a random 96-bit nonce (about 2^32 values, plans/archive/Sealed-Secrets.md §6). Each field has a subkey of its own, so the
/// count of a version is an upper bound of any one key's.
type Writes = std::collections::HashMap<(String, [u8; 8]), u64>;
static WRITES: std::sync::LazyLock<std::sync::Mutex<Writes>> = std::sync::LazyLock::new(Default::default);

fn note_write(id: &str, tag: [u8; 8]) {
    let mut writes = WRITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match writes.get_mut(&(id.to_string(), tag)) {
        Some(count) => *count = count.saturating_add(1),
        None => {
            writes.insert((id.to_string(), tag), 1);
        }
    }
}

/// The write counts noted since they were last taken, and none noted from now.
#[must_use]
pub fn take_write_counts() -> Vec<WriteCount> {
    std::mem::take(&mut *WRITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
        .into_iter()
        .map(|((key_id, tag), count)| WriteCount { key_id, tag, count })
        .collect()
}

/// Put back counts [`take_write_counts`] gave that could not be kept, so they are added the next time.
pub fn restore_write_counts(counts: Vec<WriteCount>) {
    let mut writes = WRITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for WriteCount { key_id, tag, count } in counts {
        let held = writes.entry((key_id, tag)).or_insert(0);
        *held = held.saturating_add(count);
    }
}

/// `plain` sealed as `v2:<keyId>:<nonce>:<ciphertext and tag>` under the active key: AES-256-GCM with a random 96-bit
/// nonce and `ad` as associated data. Counted for the key version ([`take_write_counts`]).
#[must_use]
pub fn seal_v2(keys: &FieldKeys, ad: &FieldAd<'_>, plain: &str) -> String {
    let (id, data_key) = (&keys.active.0, &keys.active.1);
    note_write(id, keys.active_tag);
    let sealed = aead::seal(&field_subkey(data_key, ad), &ad.parts(id), plain.as_bytes(), &mut OsRng);
    let (nonce, body) = sealed.split_at(aead::NONCE_LEN);
    format!(
        "{V2_PREFIX}{id}:{}:{}",
        URL_SAFE_NO_PAD.encode(nonce),
        URL_SAFE_NO_PAD.encode(body)
    )
}

/// The text a `v2` value holds, opened under the key version its id names with `ad`.
///
/// # Errors
///
/// A value that is not `v2`, names a key version not held, or fails authentication (changed, moved to another row,
/// field or entity, or of another key).
pub fn open_v2(keys: &FieldKeys, ad: &FieldAd<'_>, stored: &str) -> Result<String, Error> {
    let refused = || {
        Error::new(format!(
            "the v2 value of field {} of entity {} does not open",
            ad.field, ad.entity
        ))
    };
    let rest = stored.strip_prefix(V2_PREFIX).ok_or_else(refused)?;
    let mut parts = rest.splitn(3, ':');
    let (Some(id), Some(nonce), Some(body)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(refused());
    };
    let Some(data_key) = keys.find(id) else {
        return Err(Error::new(format!(
            "field {} of entity {} is under key {id}, which this server does not hold",
            ad.field, ad.entity
        )));
    };
    let mut sealed = URL_SAFE_NO_PAD.decode(nonce).map_err(|_| refused())?;
    if sealed.len() != aead::NONCE_LEN {
        return Err(refused());
    }
    sealed.extend(URL_SAFE_NO_PAD.decode(body).map_err(|_| refused())?);
    let plain = aead::open(&field_subkey(data_key, ad), &ad.parts(id), &sealed).map_err(|_| refused())?;
    String::from_utf8(plain.to_vec()).map_err(|_| refused())
}

#[cfg(test)]
#[path = "crypto_tests.rs"]
mod tests;
