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

//! Field encryption. The `known_gap_` tests pin weaknesses the threat model names
//! (docs/security/Attack-Surface-Data.md, "Threat model: stored secrets"); the gaps S1 closed are control tests now. The
//! Java formats are read for data written by Moqui Java, and still checked here.

use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;

use super::{
    decrypt, decrypt_with_alts, encrypt, open_v2, pass_field_key, seal_v2, CryptConfig, FieldAd, FieldKeys,
    REFUSED_PASS_PREFIX,
};

const PASS: &str = "MoquiDefaultPassword:CHANGEME";
const PLAIN: &str = "TestEntityFieldValue";
// Java 21 javax.crypto. Plaintext TestEntityFieldValue, password MoquiDefaultPassword:CHANGEME.
const AES_STORED: &str = ":YWMS3u2Ct95vQrzfkJnX0ujHZwEyoTeuiqWrUb9dlEw=";
const AES_HEX: &str = "616312DEED82B7DE6F42BCDF9099D7D2E8C7670132A137AE8AA5AB51BF5D944C";
const DES_STORED: &str = ":4aCNeen38Bw6G6CBQ2Dq-v7RQgjSEz_9";
const AES_CUSTOM_IV: &str = "MDEyMzQ1Njc4OWFiY2RlZg==:zAixLdnc1FPnFALiPFMnDqlT92pLaOPbQmkxEQEJXOE=";

fn aes_config() -> CryptConfig {
    CryptConfig {
        pass: PASS.to_string(),
        salt: "20201202".to_string(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
    }
}

fn des_config() -> CryptConfig {
    CryptConfig {
        pass: PASS.to_string(),
        salt: "SkcorIuqom".to_string(),
        iterations: 10,
        algorithm: "PBEWithMD5AndDES".to_string(),
    }
}

/// The ciphertext bytes of a stored `:<base64url>` value.
fn ciphertext(stored: &str) -> Vec<u8> {
    URL_SAFE.decode(stored.strip_prefix(':').unwrap()).unwrap()
}

#[test]
fn a_pass_phrase_that_is_not_ascii_is_an_error() {
    let mut config = aes_config();
    config.pass = "Moqui\u{e9}Pass".to_string();
    assert_eq!(encrypt("x", &config).unwrap_err().to_string(), "Password is not ASCII");
}

#[test]
fn debug_leaves_out_the_pass() {
    let shown = format!("{:?}", aes_config());
    assert!(!shown.contains(PASS) && shown.contains("20201202"), "{shown}");
}

#[test]
fn encrypt_matches_java_aes_and_des() {
    assert_eq!(encrypt(PLAIN, &aes_config()).unwrap(), AES_STORED);
    assert_eq!(encrypt(PLAIN, &des_config()).unwrap(), DES_STORED);
    let mut default_algo = aes_config();
    default_algo.algorithm.clear();
    assert_eq!(encrypt(PLAIN, &default_algo).unwrap(), AES_STORED);
}

#[test]
fn decrypt_java_des_hex_and_custom_iv() {
    assert_eq!(decrypt(AES_STORED, &aes_config()).unwrap(), PLAIN);
    assert_eq!(decrypt(DES_STORED, &des_config()).unwrap(), PLAIN);
    assert_eq!(decrypt(AES_HEX, &aes_config()).unwrap(), PLAIN);
    assert_eq!(decrypt(&AES_HEX.to_ascii_lowercase(), &aes_config()).unwrap(), PLAIN);
    assert_eq!(decrypt(AES_CUSTOM_IV, &aes_config()).unwrap(), PLAIN);
}

#[test]
fn wrong_or_empty_pass_fails() {
    let mut wrong = aes_config();
    wrong.pass = "wrong-pass".to_string();
    let err = decrypt(AES_STORED, &wrong).unwrap_err();
    assert!(err
        .message()
        .contains("Encryption error with algo PBEWithHmacSHA256AndAES_128"));

    let mut empty = aes_config();
    empty.pass.clear();
    assert_eq!(
        encrypt(PLAIN, &empty).unwrap_err().message(),
        "No entity-facade.@crypt-pass setting found, NOT doing encryption"
    );
}

#[test]
fn decrypt_with_alts_keeps_the_original_error() {
    let aes = aes_config();
    let des = des_config();
    assert_eq!(
        decrypt_with_alts(DES_STORED, &aes, std::slice::from_ref(&des)).unwrap(),
        PLAIN
    );
    assert_eq!(
        decrypt_with_alts(AES_STORED, &aes, std::slice::from_ref(&des)).unwrap(),
        PLAIN
    );

    let mut wrong_aes = aes.clone();
    wrong_aes.pass = "wrong-pass".to_string();
    let mut wrong_des = des.clone();
    wrong_des.pass = "wrong-pass".to_string();
    let original = decrypt(DES_STORED, &wrong_aes).unwrap_err();
    let from_alts = decrypt_with_alts(DES_STORED, &wrong_aes, &[wrong_des]).unwrap_err();
    assert_eq!(from_alts.message(), original.message());
    assert!(from_alts.message().contains("PBEWithHmacSHA256AndAES_128"));
    assert!(!from_alts.message().contains("PBEWithMD5AndDES"));

    let mut empty = des.clone();
    empty.pass.clear();
    assert_eq!(decrypt_with_alts(DES_STORED, &empty, &[des]).unwrap(), PLAIN);
    let err = decrypt_with_alts(DES_STORED, &empty, &[]).unwrap_err();
    assert_eq!(
        err.message(),
        "No entity-facade.@crypt-pass setting found, NOT doing encryption"
    );
}

/// A stolen database without the pass shows no plaintext: neither the stored text nor its bytes hold it.
#[test]
fn a_stored_value_does_not_hold_its_plaintext() {
    let secret = "smtp-password-Zq7!smtp-password-Zq7!";
    let stored = encrypt(secret, &aes_config()).unwrap();
    assert!(
        !stored.contains(secret) && !stored.contains("smtp-password"),
        "{stored}"
    );
    let bytes = ciphertext(&stored);
    assert!(!bytes.windows(4).any(|window| window == b"smtp"));
    // PKCS7: whole blocks, with at least one byte of padding
    assert_eq!(bytes.len(), (secret.len() / 16 + 1) * 16);
    assert_eq!(decrypt(&stored, &aes_config()).unwrap(), secret);
}

/// Another install's pass, or the right pass with another salt or iteration count, does not decrypt.
#[test]
fn only_the_same_pass_salt_and_iterations_decrypt() {
    let stored = encrypt("refresh-token-0001", &aes_config()).unwrap();
    let mut other_pass = aes_config();
    other_pass.pass = "AnotherInstallsGeneratedPass==".to_string();
    let mut other_salt = aes_config();
    other_salt.salt = "20201203".to_string();
    let mut other_count = aes_config();
    other_count.iterations = 11;
    for config in [other_pass, other_salt, other_count] {
        assert_ne!(
            decrypt(&stored, &config).ok().as_deref(),
            Some("refresh-token-0001"),
            "{config:?}"
        );
    }
}

fn field_keys() -> FieldKeys {
    let (id, key) = pass_field_key("q3J0b2tlbi1nZW5lcmF0ZWQtYnktc3RhcnR1cC0zMmI=").unwrap();
    FieldKeys::new(id, key).unwrap()
}

fn ad<'a>(entity: &'a str, field: &'a str, pk: &'a [String]) -> FieldAd<'a> {
    FieldAd { entity, field, pk }
}

/// The body of a `v2` value: its nonce and its ciphertext with the tag.
fn v2_parts(stored: &str) -> (Vec<u8>, Vec<u8>) {
    let parts: Vec<&str> = stored.splitn(4, ':').collect();
    (
        URL_SAFE_NO_PAD.decode(parts[2]).unwrap(),
        URL_SAFE_NO_PAD.decode(parts[3]).unwrap(),
    )
}

/// A value is written with a random nonce: equal plaintexts in one row and field give different stored values, so a
/// reader of the database does not see which secrets are equal (was `known_gap_equal_plaintexts_give_equal_ciphertext`;
/// plans/archive/Sealed-Secrets.md S1).
#[test]
fn equal_plaintexts_give_different_stored_values() {
    let keys = field_keys();
    let pk = ["H1".to_string()];
    let ad = ad("moqui.test.Entity", "secret", &pk);
    let first = seal_v2(&keys, &ad, "hunter2-hunter2");
    let second = seal_v2(&keys, &ad, "hunter2-hunter2");
    assert!(first.starts_with(&format!("v2:{}:", keys.active_id())), "{first}");
    assert_ne!(first, second);
    assert_eq!(open_v2(&keys, &ad, &first).unwrap(), "hunter2-hunter2");
    assert_eq!(open_v2(&keys, &ad, &second).unwrap(), "hunter2-hunter2");
}

/// Two values that share their first 16 bytes share no part of their stored form: the nonce differs, and with it every
/// byte of the ciphertext (was `known_gap_a_shared_16_byte_prefix_gives_a_shared_first_block`).
#[test]
fn values_with_a_shared_prefix_share_no_ciphertext() {
    let keys = field_keys();
    let pk = ["H1".to_string()];
    let ad = ad("moqui.test.Entity", "secret", &pk);
    let (nonce_a, body_a) = v2_parts(&seal_v2(&keys, &ad, "https://api.example/a-token-1"));
    let (nonce_b, body_b) = v2_parts(&seal_v2(&keys, &ad, "https://api.example/b-token-2"));
    assert_ne!(nonce_a, nonce_b);
    assert_ne!(body_a[..16], body_b[..16]);
}

/// A value is authenticated with its entity, field and primary key: a changed byte, a cut value, or a value moved to
/// another row, field or entity does not open, and neither does one under a key the server does not hold (was
/// `known_gap_a_changed_ciphertext_is_not_detected`; §4 S1, a swapped ciphertext fails).
#[test]
fn a_changed_cut_or_moved_value_does_not_open() {
    let keys = field_keys();
    let pk = ["H1".to_string()];
    let other_pk = ["H2".to_string()];
    let here = ad("moqui.test.Entity", "secret", &pk);
    let stored = seal_v2(&keys, &here, "role=user;limit=00000100;note=kept");
    assert_eq!(
        open_v2(&keys, &here, &stored).unwrap(),
        "role=user;limit=00000100;note=kept"
    );

    let (nonce, mut body) = v2_parts(&stored);
    body[0] ^= 0x01;
    let changed = format!(
        "v2:{}:{}:{}",
        keys.active_id(),
        URL_SAFE_NO_PAD.encode(&nonce),
        URL_SAFE_NO_PAD.encode(&body)
    );
    let cut = format!(
        "v2:{}:{}:{}",
        keys.active_id(),
        URL_SAFE_NO_PAD.encode(&nonce),
        URL_SAFE_NO_PAD.encode(&body[16..])
    );
    for refused in [
        changed.as_str(),
        cut.as_str(),
        "v2:",
        "v2:x:y",
        ":YWMS3u2Ct95vQrzfkJnX0ujHZwEyoTeuiqWrUb9dlEw=",
    ] {
        assert!(open_v2(&keys, &here, refused).is_err(), "{refused}");
    }
    // the same value put in another row, field or entity
    for moved in [
        ad("moqui.test.Entity", "secret", &other_pk),
        ad("moqui.test.Entity", "otherSecret", &pk),
        ad("moqui.test.Other", "secret", &pk),
    ] {
        assert!(open_v2(&keys, &moved, &stored).is_err());
    }
    // under another install's key, which names another key id
    let (id, key) = pass_field_key("AnotherInstallsGeneratedPass==").unwrap();
    let other = FieldKeys::new(id, key).unwrap();
    let err = open_v2(&other, &here, &stored).unwrap_err();
    assert!(err.message().contains("which this server does not hold"), "{err}");
}

/// The field key is 256 bits, from HKDF-SHA256 (of the crypt pass where there is no keyring, plans/archive/Sealed-Secrets.md
/// §3.1), and each field has its own key from it by the label `field:<entity>.<field>`; the value is AES-256-GCM (was
/// `known_gap_the_key_is_aes_128_from_10_pbkdf2_iterations_and_a_fixed_salt`).
#[test]
fn the_field_key_is_256_bits_from_hkdf_with_a_key_for_each_field() {
    let pass = "q3J0b2tlbi1nZW5lcmF0ZWQtYnktc3RhcnR1cC0zMmI=";
    let keys = field_keys();
    let pk = ["H1".to_string()];
    let ad = ad("moqui.test.Entity", "secret", &pk);
    let stored = seal_v2(&keys, &ad, PLAIN);
    let data_key = moqui_vault::kdf::hkdf_sha256(pass.as_bytes(), b"moqui-entity field-key", b"field");
    let subkey = moqui_vault::kdf::hkdf_sha256(
        data_key.as_bytes(),
        b"moqui-field v2",
        b"field:moqui.test.Entity.secret",
    );
    assert_eq!(subkey.as_bytes().len(), 32);
    let (nonce, body) = v2_parts(&stored);
    let sealed: Vec<u8> = nonce.into_iter().chain(body).collect();
    let id = keys.active_id().to_string();
    let parts: [&[u8]; 5] = [b"moqui-field v2", id.as_bytes(), b"moqui.test.Entity", b"secret", b"H1"];
    let opened = moqui_vault::aead::open(&subkey, &parts, &sealed).unwrap();
    assert_eq!(&opened[..], PLAIN.as_bytes());
    // the data key itself, or another field's key, does not open it
    assert!(moqui_vault::aead::open(&data_key, &parts, &sealed).is_err());
    let other = moqui_vault::kdf::hkdf_sha256(data_key.as_bytes(), b"moqui-field v2", b"field:moqui.test.Entity.other");
    assert!(moqui_vault::aead::open(&other, &parts, &sealed).is_err());
}

/// A key id names its version in the stored form, so it is never empty and holds no colon; a refused pass is an error
/// with its reason, and an empty one names the missing setting.
#[test]
fn key_ids_and_refused_passes() {
    assert!(FieldKeys::new("", moqui_vault::keys::Key32::from_bytes([1; 32])).is_err());
    assert!(FieldKeys::new("a:b", moqui_vault::keys::Key32::from_bytes([1; 32])).is_err());
    let refused = format!("{REFUSED_PASS_PREFIX}no seal yet");
    assert_eq!(pass_field_key(&refused).unwrap_err().message(), "no seal yet");
    assert_eq!(
        pass_field_key("").unwrap_err().message(),
        "No entity-facade.@crypt-pass setting found, NOT doing encryption"
    );
    let (one, _) = pass_field_key("one").unwrap();
    let (two, _) = pass_field_key("two").unwrap();
    assert_ne!(one, two);
    let keys = field_keys();
    let shown = format!("{keys:?}");
    assert!(shown.contains(keys.active_id()) && !shown.contains("Key32"), "{shown}");
}

/// PBEWithMD5AndDES (56-bit DES, MD5 key derivation) still decrypts through the alternates, so a value written as DES
/// stays readable and is not refused.
///
/// When this is fixed, this test fails: update the threat model in Attack-Surface-Data.md.
#[test]
fn known_gap_des_ciphertext_still_decrypts_through_the_alternates() {
    assert_eq!(
        decrypt_with_alts(DES_STORED, &aes_config(), &[des_config()]).unwrap(),
        PLAIN
    );
    assert_eq!(encrypt(PLAIN, &des_config()).unwrap(), DES_STORED);
}

/// Only a whole `v2` envelope counts as sealed: a caller's text that only starts with `v2:` is a value like any other
/// (plans/archive/Sealed-Secrets.md §3.10).
#[test]
fn only_a_whole_envelope_looks_sealed() {
    let keys = field_keys();
    let pk = ["R1".to_string()];
    let stored = seal_v2(&keys, &ad("moqui.test.TestSecret", "secretText", &pk), "plain");
    assert!(super::looks_sealed(&stored), "{stored}");
    for text in [
        "v2:",
        "v2:hello",
        "v2:field.1:short:body",
        "v2:a b:AAAAAAAAAAAAAAAA:AAAAAAAAAAAAAAAAAAAAAA",
        "plain",
    ] {
        assert!(!super::looks_sealed(text), "{text}");
    }
}
