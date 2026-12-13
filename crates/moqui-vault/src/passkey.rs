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

//! The vault as a passkey provider (plans/archive/Autofill-Tools.md §3.13, AT8): a WebAuthn authenticator whose credentials
//! are `passkey` items. The private key (ES256, P-256) is made in the module and kept in the item's body wrapped under
//! the item key with its own purpose ([`Purpose::PasskeyKey`]), so the body may be opened, listed and edited (its
//! name, its notes) like any item's while the key never leaves the module: only [`create`] and [`assert`] unwrap it.
//! An item key made again (the first write after a key-version change) has the key rewrapped by `item_seal`
//! ([`rewrap`]); a passkey copied to another vault does not open there.
//!
//! What the module makes is what WebAuthn asks of an authenticator: the authenticator data (the relying party id's
//! SHA-256, the flags, a signature counter of zero, as synced passkeys have it, and at a creation the credential with
//! its COSE key and a zero AAGUID), the `none` attestation, and the ES256 signature of an assertion over the
//! authenticator data and the client data's hash. The relying party id is checked against the item's own; checking it
//! against the page's origin is the host's (`fill::app::rp_id_valid`), which reads the origin from the browser.

use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::SecretKey;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::names::{Names, Purpose};
use crate::rng::Rng;
use crate::vault::ItemRef;
use crate::{aead, Error, Key32};

/// The item type of a passkey.
pub const PASSKEY_TYPE: &str = "passkey";
/// The field of a passkey's body that holds its wrapped private key.
pub const KEY_FIELD: &str = "privateKey";

/// User present.
pub const FLAG_UP: u8 = 0x01;
/// User verified (the unlocked vault).
pub const FLAG_UV: u8 = 0x04;
/// Backup eligible, and backed up: the vault is synced.
pub const FLAG_BE: u8 = 0x08;
pub const FLAG_BS: u8 = 0x10;
/// Attested credential data follows (a creation).
pub const FLAG_AT: u8 = 0x40;

/// A new credential: its id, its private key wrapped for the body, its COSE public key, and what the page is answered.
pub struct Created {
    pub credential_id: Vec<u8>,
    pub wrapped_key: Vec<u8>,
    pub cose_key: Vec<u8>,
    /// The public key as a SubjectPublicKeyInfo (DER), what `getPublicKey()` gives a page.
    pub spki: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub attestation_object: Vec<u8>,
}

/// An assertion: the authenticator data and its ES256 signature, DER.
pub struct Asserted {
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
}

fn key_names<'a>(item: ItemRef<'a>) -> Vec<Vec<u8>> {
    // the key version is not in its names, as a body's is not: the key opens across a rotation's rewrap of the item key
    Names::new(Purpose::PasskeyKey, item.vault_id, item.item_id, 0)
        .with_label(item.label)
        .parts(&[])
}

fn refs(parts: &[Vec<u8>]) -> Vec<&[u8]> {
    parts.iter().map(Vec::as_slice).collect()
}

/// The private scalar wrapped under the item key, for the item `item`.
pub fn wrap(item_key: &Key32, item: ItemRef, scalar: &[u8; 32], rng: &mut dyn Rng) -> Vec<u8> {
    aead::seal(item_key, &refs(&key_names(item)), scalar, rng)
}

/// The private scalar of a wrapped key; one of another item, vault or purpose does not open.
pub fn unwrap(item_key: &Key32, item: ItemRef, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let scalar = aead::open(item_key, &refs(&key_names(item)), wrapped)?;
    if scalar.len() != 32 {
        return Err(Error::Format("a passkey's key is 32 bytes"));
    }
    Ok(scalar)
}

/// A wrapped key moved from the item key `old` to `new` (the item's first write after a key-version change).
pub fn rewrap(old: &Key32, new: &Key32, item: ItemRef, wrapped: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
    let scalar = unwrap(old, item, wrapped)?;
    let mut fixed = Zeroizing::new([0_u8; 32]);
    fixed.copy_from_slice(&scalar);
    Ok(wrap(new, item, &fixed, rng))
}

/// A new P-256 private key from the module's random source: a scalar drawn again until it is one (`n` is close to
/// 2^256, so almost never).
fn new_secret(rng: &mut dyn Rng) -> (SecretKey, Zeroizing<[u8; 32]>) {
    loop {
        let mut bytes = Zeroizing::new([0_u8; 32]);
        rng.fill(bytes.as_mut());
        if let Ok(secret) = SecretKey::from_slice(bytes.as_ref()) {
            return (secret, bytes);
        }
    }
}

/// The relying party id's SHA-256, the first part of the authenticator data.
pub fn rp_id_hash(rp_id: &str) -> [u8; 32] {
    Sha256::digest(rp_id.as_bytes()).into()
}

/// The COSE_Key of a P-256 public key (RFC 9053): `{1: 2 (EC2), 3: -7 (ES256), -1: 1 (P-256), -2: x, -3: y}`, its keys
/// in CBOR's canonical order.
pub fn cose_key(secret: &SecretKey) -> Vec<u8> {
    let point = secret.public_key().to_sec1_bytes();
    // the uncompressed point: 0x04, x, y
    let (x, y) = (&point[1..33], &point[33..65]);
    let mut out = Vec::new();
    cbor::head(&mut out, 5, 5);
    cbor::int(&mut out, 1);
    cbor::int(&mut out, 2);
    cbor::int(&mut out, 3);
    cbor::int(&mut out, -7);
    cbor::int(&mut out, -1);
    cbor::int(&mut out, 1);
    cbor::int(&mut out, -2);
    cbor::bytes(&mut out, x);
    cbor::int(&mut out, -3);
    cbor::bytes(&mut out, y);
    out
}

/// The SubjectPublicKeyInfo (DER) of a P-256 public key: the id-ecPublicKey and prime256v1 algorithm identifier, then
/// the uncompressed point.
pub fn spki(secret: &SecretKey) -> Vec<u8> {
    const PREFIX: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
        0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let mut out = PREFIX.to_vec();
    out.extend_from_slice(&secret.public_key().to_sec1_bytes());
    out
}

/// The client data a browser makes for a WebAuthn request (`webauthn.create` or `webauthn.get`), with its members in
/// the order browsers write them, and its SHA-256, which the authenticator signs. The host makes it, with the origin
/// the browser reports, never one the page names.
pub fn client_data(kind: &str, challenge: &str, origin: &str) -> (String, [u8; 32]) {
    let quote = |text: &str| -> String {
        let mut out = String::from('"');
        for ch in text.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
                ch => out.push(ch),
            }
        }
        out.push('"');
        out
    };
    let json = format!(
        "{{\"type\":{},\"challenge\":{},\"origin\":{},\"crossOrigin\":false}}",
        quote(kind),
        quote(challenge),
        quote(origin)
    );
    let hash = Sha256::digest(json.as_bytes()).into();
    (json, hash)
}

/// The authenticator data: the relying party id's hash, the flags, a counter of zero, and at a creation the attested
/// credential data (a zero AAGUID, the credential id's length and the id, the COSE key).
pub fn authenticator_data(rp_id: &str, flags: u8, credential: Option<(&[u8], &[u8])>) -> Vec<u8> {
    let mut out = Vec::with_capacity(37 + credential.map_or(0, |(id, key)| 18 + id.len() + key.len()));
    out.extend_from_slice(&rp_id_hash(rp_id));
    out.push(flags | if credential.is_some() { FLAG_AT } else { 0 });
    out.extend_from_slice(&0_u32.to_be_bytes());
    if let Some((id, key)) = credential {
        out.extend_from_slice(&[0_u8; 16]);
        out.extend_from_slice(&(id.len() as u16).to_be_bytes());
        out.extend_from_slice(id);
        out.extend_from_slice(key);
    }
    out
}

/// The `none` attestation object: `{"fmt": "none", "attStmt": {}, "authData": …}`, canonically ordered.
pub fn attestation_object(authenticator_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    cbor::head(&mut out, 5, 3);
    cbor::text(&mut out, "fmt");
    cbor::text(&mut out, "none");
    cbor::text(&mut out, "attStmt");
    cbor::head(&mut out, 5, 0);
    cbor::text(&mut out, "authData");
    cbor::bytes(&mut out, authenticator_data);
    out
}

/// The flags of an authenticator data of a synced vault's passkey: a present user always (the person's pick), a
/// verified one only when `verified` (the caller verified the person at this use), backed up and eligible for it.
pub fn flags(verified: bool) -> u8 {
    FLAG_UP | if verified { FLAG_UV } else { 0 } | FLAG_BE | FLAG_BS
}

/// A new credential for `rp_id` in the item `item` under `item_key`: the flags of a present user of a synced vault,
/// verified when `verified` ([`flags`]).
pub fn create(item_key: &Key32, item: ItemRef, rp_id: &str, verified: bool, rng: &mut dyn Rng) -> Created {
    let (secret, scalar) = new_secret(rng);
    let mut credential_id = vec![0_u8; 16];
    rng.fill(&mut credential_id);
    let cose = cose_key(&secret);
    let data = authenticator_data(rp_id, flags(verified), Some((&credential_id, &cose)));
    Created {
        spki: spki(&secret),
        wrapped_key: wrap(item_key, item, &scalar, rng),
        attestation_object: attestation_object(&data),
        authenticator_data: data,
        cose_key: cose,
        credential_id,
    }
}

/// An assertion for `rp_id` by the key wrapped in an item: the authenticator data and the ES256 signature of it and
/// `client_data_hash` (the SHA-256 of the client data the host made), DER as WebAuthn has it; the user verified only
/// when `verified` ([`flags`]).
pub fn assert(
    item_key: &Key32,
    item: ItemRef,
    wrapped: &[u8],
    rp_id: &str,
    client_data_hash: &[u8],
    verified: bool,
) -> Result<Asserted, Error> {
    if client_data_hash.len() != 32 {
        return Err(Error::Format("the client data's hash is 32 bytes"));
    }
    let scalar = unwrap(item_key, item, wrapped)?;
    let secret = SecretKey::from_slice(&scalar).map_err(|_| Error::Format("a passkey's key is a P-256 key"))?;
    let data = authenticator_data(rp_id, flags(verified), None);
    let mut signed = data.clone();
    signed.extend_from_slice(client_data_hash);
    let signature: Signature = SigningKey::from(&secret).sign(&signed);
    Ok(Asserted {
        authenticator_data: data,
        signature: der(&signature.to_bytes()),
    })
}

/// An ECDSA signature's `r ‖ s` (64 bytes) as the DER `SEQUENCE { INTEGER r, INTEGER s }` WebAuthn sends.
pub fn der(raw: &[u8]) -> Vec<u8> {
    let integer = |part: &[u8]| -> Vec<u8> {
        let start = part.iter().position(|b| *b != 0).unwrap_or(part.len() - 1);
        let mut value = part[start..].to_vec();
        if value[0] & 0x80 != 0 {
            value.insert(0, 0);
        }
        let mut out = vec![0x02, value.len() as u8];
        out.extend_from_slice(&value);
        out
    };
    let (r, s) = raw.split_at(raw.len() / 2);
    let body: Vec<u8> = integer(r).into_iter().chain(integer(s)).collect();
    let mut out = vec![0x30, body.len() as u8];
    out.extend_from_slice(&body);
    out
}

/// Base64url with no padding, as WebAuthn's JSON has bytes.
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// The bytes of base64url (with or without padding); `None` for anything else.
pub fn from_base64url(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        })
    };
    let text = text.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0_u32, 0_u32);
    for c in text.bytes() {
        acc = (acc << 6) | value(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    (text.len() % 4 != 1).then_some(out)
}

/// The few CBOR items (RFC 8949) WebAuthn's creation answer needs: a head, an integer, bytes, text.
pub mod cbor {
    /// The head of an item of `major` type with `value` (its length, or the number).
    pub fn head(out: &mut Vec<u8>, major: u8, value: u64) {
        let major = major << 5;
        match value {
            0..=23 => out.push(major | value as u8),
            24..=0xff => out.extend_from_slice(&[major | 24, value as u8]),
            0x100..=0xffff => {
                out.push(major | 25);
                out.extend_from_slice(&(value as u16).to_be_bytes());
            }
            0x1_0000..=0xffff_ffff => {
                out.push(major | 26);
                out.extend_from_slice(&(value as u32).to_be_bytes());
            }
            _ => {
                out.push(major | 27);
                out.extend_from_slice(&value.to_be_bytes());
            }
        }
    }

    pub fn int(out: &mut Vec<u8>, value: i64) {
        if value >= 0 {
            head(out, 0, value as u64);
        } else {
            head(out, 1, (-1 - value) as u64);
        }
    }

    pub fn bytes(out: &mut Vec<u8>, value: &[u8]) {
        head(out, 2, value.len() as u64);
        out.extend_from_slice(value);
    }

    pub fn text(out: &mut Vec<u8>, value: &str) {
        head(out, 3, value.len() as u64);
        out.extend_from_slice(value.as_bytes());
    }
}

#[cfg(test)]
#[path = "passkey_tests.rs"]
mod tests;
