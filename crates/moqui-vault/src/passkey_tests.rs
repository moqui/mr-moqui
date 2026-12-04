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

//! The passkey authenticator (plans/archive/Autofill-Tools.md §3.13): what WebAuthn reads of a creation and an assertion, a
//! signature a relying party verifies with the COSE key, and a key that opens only for its own item.

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};

use super::*;
use crate::rng::TestRng;

fn item(item_id: &str) -> ItemRef<'_> {
    ItemRef {
        vault_id: "v1",
        item_id,
        key_version: 1,
        label: None,
    }
}

/// The COSE key's x and y, read back from its CBOR.
fn cose_xy(cose: &[u8]) -> (Vec<u8>, Vec<u8>) {
    // {1:2, 3:-7, -1:1, -2: bstr(32), -3: bstr(32)}: the fixed prefix, then the two coordinates
    assert_eq!(&cose[..7], &[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01]);
    assert_eq!(&cose[7..10], &[0x21, 0x58, 0x20]);
    let x = cose[10..42].to_vec();
    assert_eq!(&cose[42..45], &[0x22, 0x58, 0x20]);
    (x, cose[45..77].to_vec())
}

/// `r ‖ s` of a DER signature, each left-padded to 32 bytes.
fn raw_of_der(der: &[u8]) -> Vec<u8> {
    assert_eq!(der[0], 0x30);
    let mut at = 2;
    let mut out = Vec::new();
    for _ in 0..2 {
        assert_eq!(der[at], 0x02);
        let len = der[at + 1] as usize;
        let part = &der[at + 2..at + 2 + len];
        let part = &part[part.len().saturating_sub(32)..];
        out.extend(std::iter::repeat_n(0_u8, 32 - part.len()));
        out.extend_from_slice(part);
        at += 2 + len;
    }
    out
}

#[test]
fn a_creation_is_what_webauthn_reads_and_an_assertion_verifies_with_its_key() {
    let mut rng = TestRng::new("passkey");
    let item_key = Key32::random(&mut rng);
    let created = create(&item_key, item("p1"), "example.com", true, &mut rng);
    assert_eq!(created.credential_id.len(), 16);
    // the authenticator data: the rp id's hash, UP|UV|BE|BS|AT, a zero counter, a zero AAGUID, the id and the key
    let data = &created.authenticator_data;
    assert_eq!(&data[..32], &rp_id_hash("example.com"));
    assert_eq!(data[32], FLAG_UP | FLAG_UV | FLAG_BE | FLAG_BS | FLAG_AT);
    assert_eq!(&data[33..37], &[0, 0, 0, 0]);
    assert_eq!(&data[37..53], &[0_u8; 16]);
    assert_eq!(&data[53..55], &[0, 16]);
    assert_eq!(&data[55..71], created.credential_id.as_slice());
    assert_eq!(&data[71..], created.cose_key.as_slice());
    // the none attestation object
    let mut want = vec![0xa3, 0x63];
    want.extend_from_slice(b"fmt");
    want.push(0x64);
    want.extend_from_slice(b"none");
    want.push(0x67);
    want.extend_from_slice(b"attStmt");
    want.push(0xa0);
    want.push(0x68);
    want.extend_from_slice(b"authData");
    assert!(created.attestation_object.starts_with(&want));
    // the wrapped key is the key under the item key, not the key
    assert_eq!(created.wrapped_key.len(), 12 + 32 + 16);

    let client_data_hash = [7_u8; 32];
    let asserted = assert(
        &item_key,
        item("p1"),
        &created.wrapped_key,
        "example.com",
        &client_data_hash,
        true,
    )
    .unwrap();
    assert_eq!(asserted.authenticator_data.len(), 37);
    assert_eq!(asserted.authenticator_data[32], FLAG_UP | FLAG_UV | FLAG_BE | FLAG_BS);
    // a use the caller did not verify: present, not verified
    let unverified = assert(
        &item_key,
        item("p1"),
        &created.wrapped_key,
        "example.com",
        &client_data_hash,
        false,
    )
    .unwrap();
    assert_eq!(unverified.authenticator_data[32], FLAG_UP | FLAG_BE | FLAG_BS);
    let unverified_made = create(&item_key, item("p3"), "example.com", false, &mut rng);
    assert_eq!(
        unverified_made.authenticator_data[32],
        FLAG_UP | FLAG_BE | FLAG_BS | FLAG_AT
    );
    let (x, y) = cose_xy(&created.cose_key);
    let mut sec1 = vec![0x04];
    sec1.extend_from_slice(&x);
    sec1.extend_from_slice(&y);
    let verifying = VerifyingKey::from_sec1_bytes(&sec1).unwrap();
    let signature = Signature::from_slice(&raw_of_der(&asserted.signature)).unwrap();
    let mut signed = asserted.authenticator_data.clone();
    signed.extend_from_slice(&client_data_hash);
    assert!(verifying.verify(&signed, &signature).is_ok());
    signed[0] ^= 1;
    assert!(verifying.verify(&signed, &signature).is_err());

    // the key opens only for its own item, under its own item key; a short hash is refused
    assert!(assert(
        &item_key,
        item("p2"),
        &created.wrapped_key,
        "example.com",
        &client_data_hash,
        true
    )
    .is_err());
    assert!(assert(
        &Key32::random(&mut rng),
        item("p1"),
        &created.wrapped_key,
        "example.com",
        &client_data_hash,
        true
    )
    .is_err());
    assert!(assert(
        &item_key,
        item("p1"),
        &created.wrapped_key,
        "example.com",
        &[0; 31],
        true
    )
    .is_err());
    // a rewrap to a new item key opens there and no longer under the old
    let new_key = Key32::random(&mut rng);
    let moved = rewrap(&item_key, &new_key, item("p1"), &created.wrapped_key, &mut rng).unwrap();
    assert!(assert(&new_key, item("p1"), &moved, "example.com", &client_data_hash, true).is_ok());
    assert!(assert(&item_key, item("p1"), &moved, "example.com", &client_data_hash, true).is_err());
}

#[test]
fn der_cbor_and_base64url_are_as_their_standards_write_them() {
    // a high bit gets a zero byte; leading zeros go
    let mut raw = [0_u8; 64];
    raw[0] = 0x80;
    raw[63] = 1;
    assert_eq!(der(&raw)[..5], [0x30, 0x26, 0x02, 0x21, 0x00]);
    assert!(der(&raw).ends_with(&[0x02, 0x01, 0x01]));
    let mut out = Vec::new();
    cbor::int(&mut out, -7);
    cbor::int(&mut out, 24);
    cbor::int(&mut out, 500);
    cbor::text(&mut out, "a");
    assert_eq!(out, [0x26, 0x18, 0x18, 0x19, 0x01, 0xf4, 0x61, b'a']);
    for bytes in [&b""[..], b"f", b"fo", b"foo", b"foob", &[0xff, 0xfe, 0xfd, 0x00]] {
        assert_eq!(from_base64url(&base64url(bytes)).unwrap(), bytes);
    }
    assert_eq!(base64url(b"\xfb\xff"), "-_8");
    assert_eq!(from_base64url("Zm9v=").unwrap(), b"foo");
    assert_eq!(from_base64url("Z"), None);
    assert_eq!(from_base64url("Zm9v!"), None);
}

/// The client data is the JSON a browser makes, its members in order, its strings escaped; the public key a page
/// reads is the SPKI of the COSE key's point.
#[test]
fn the_client_data_and_the_public_key_are_as_a_browser_has_them() {
    let (json, hash) = client_data("webauthn.get", "Y2hhbGxlbmdl", "https://login.example.com");
    assert_eq!(
        json,
        r#"{"type":"webauthn.get","challenge":"Y2hhbGxlbmdl","origin":"https://login.example.com","crossOrigin":false}"#
    );
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["origin"], "https://login.example.com");
    assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(json.as_bytes())));
    let (odd, _) = client_data("webauthn.create", "a\"b\\c\u{1}", "https://x.example");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&odd).unwrap()["challenge"],
        "a\"b\\c\u{1}"
    );
    let mut rng = TestRng::new("passkey spki");
    let created = create(&Key32::random(&mut rng), item("p1"), "example.com", true, &mut rng);
    let (x, y) = cose_xy(&created.cose_key);
    assert_eq!(created.spki.len(), 91);
    assert_eq!(&created.spki[27..59], x.as_slice());
    assert_eq!(&created.spki[59..91], y.as_slice());
    assert!(VerifyingKey::from_sec1_bytes(&created.spki[26..]).is_ok());
}
