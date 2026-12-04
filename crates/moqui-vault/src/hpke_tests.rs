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

use super::*;
use crate::names::{ItemLabel, Purpose};
use crate::rng::TestRng;
use crate::text::unhex;

/// A generator that gives back fixed bytes: the RFC vector's ephemeral input keying material.
pub(crate) struct FixedRng(pub Vec<u8>);

impl Rng for FixedRng {
    fn fill(&mut self, out: &mut [u8]) {
        assert!(out.len() <= self.0.len(), "fixed bytes run out");
        let rest = self.0.split_off(out.len());
        out.copy_from_slice(&self.0);
        self.0 = rest;
    }
}

/// The suite's sizes, and a key pair and a seal that are the same for the same input keying material and randomness
/// (the answer itself is pinned in `testdata/vectors.json`, `hpke_hybrid`).
#[test]
fn a_hybrid_key_and_seal_are_of_the_suites_sizes_and_repeat_for_the_same_inputs() {
    let ikm_r = unhex("dac33b0e9db1b59dbbea58d59a14e7b5896e9bdf98fad6891e99d1686492b9ee").unwrap();
    let recipient = SecretKey::derive(&ikm_r);
    let public = recipient.public().unwrap();
    assert_eq!(public.as_bytes().len(), 1216);
    assert_eq!(SecretKey::derive(&ikm_r).public().unwrap(), public);

    let random = vec![7u8; 64];
    let sealed = seal_raw(&public, b"info", b"aad", b"plain", &mut FixedRng(random.clone())).unwrap();
    assert_eq!(sealed.len(), 1120 + b"plain".len() + 16);
    let again = seal_raw(&public, b"info", b"aad", b"plain", &mut FixedRng(random)).unwrap();
    assert_eq!(sealed, again);
    assert_eq!(&open_raw(&recipient, b"info", b"aad", &sealed).unwrap()[..], b"plain");
    assert_eq!(open_raw(&recipient, b"info", b"other", &sealed), Err(Error::Open));
}

/// Keys and wraps of the X25519-only suite before the hybrid one are refused with an error that says what they are:
/// there is no migration.
#[test]
fn a_key_or_wrap_from_before_the_hybrid_key_exchange_is_refused_by_name() {
    let Err(Error::Format(why)) = PublicKey::from_bytes(&[9u8; 32]) else {
        panic!("a 32-byte public key is not read");
    };
    assert!(why.contains("before the hybrid key exchange"), "{why}");
    let secret = SecretKey::random(&mut TestRng::new("hpke-old"));
    // an old wrap of a 32-byte key: enc (32), the key (32) and the tag (16)
    let Err(Error::Format(why)) = open_raw(&secret, b"", b"", &[5u8; 80]) else {
        panic!("an old wrap is not opened");
    };
    assert!(why.contains("before the hybrid key exchange"), "{why}");
    assert_eq!(
        open_raw(&secret, b"", b"", &[5u8; 20]),
        Err(Error::Format("wrap shorter than its encapsulated key"))
    );
}

#[test]
fn a_wrap_opens_only_with_its_key_and_names() {
    let mut rng = TestRng::new("hpke");
    let secret = SecretKey::random(&mut rng);
    let public = secret.public().unwrap();
    let names = Names::new(Purpose::VaultKey, "vault-1", "", 3);
    let sealed = wrap(&public, &names, &[], b"the vault key", &mut rng).unwrap();
    assert_eq!(&unwrap(&secret, &names, &[], &sealed).unwrap()[..], b"the vault key");

    let other = SecretKey::random(&mut rng);
    assert_eq!(unwrap(&other, &names, &[], &sealed), Err(Error::Open));
    for moved in [
        Names::new(Purpose::VaultKey, "vault-2", "", 3),
        Names::new(Purpose::VaultKey, "vault-1", "", 4),
        Names::new(Purpose::ItemKey, "vault-1", "", 3),
        Names::new(Purpose::VaultKey, "vault-1", "item-1", 3),
        names.with_label(Some(ItemLabel {
            item_type: "t",
            binding: "b",
            name: "n",
        })),
    ] {
        assert_eq!(unwrap(&secret, &moved, &[], &sealed), Err(Error::Open), "{moved:?}");
    }
    assert_eq!(unwrap(&secret, &names, &[b"extra"], &sealed), Err(Error::Open));
    let mut tampered = sealed.clone();
    tampered[ENC_LEN + 1] ^= 1;
    assert_eq!(unwrap(&secret, &names, &[], &tampered), Err(Error::Open));
}

#[test]
fn bytes_that_are_not_a_public_key_are_refused() {
    let mut rng = TestRng::new("hpke-not-a-key");
    // every ML-KEM-768 coefficient out of range
    let out_of_range = PublicKey::from_bytes(&[0xffu8; PUBLIC_LEN]).unwrap();
    assert!(seal_raw(&out_of_range, b"", b"", b"x", &mut rng).is_err());
    assert!(PublicKey::from_bytes(&[1u8; PUBLIC_LEN - 1]).is_err());
}

#[test]
fn debug_hides_the_private_key() {
    let mut rng = TestRng::new("hpke-debug");
    assert_eq!(format!("{:?}", SecretKey::random(&mut rng)), "SecretKey(redacted)");
}
