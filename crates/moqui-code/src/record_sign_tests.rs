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

//! Record signatures (plan 06 §8.1, 07 §6.1): spec entries signed by the room and spec role, verified with the
//! registered key list, refused on a revoked key, a foreign domain, a failed signer or tampering.

use std::collections::BTreeSet;
use std::sync::Arc;

use ed25519_dalek::{Signer as _, SigningKey};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use crate::record_sign::{
    check, enroll, revoke, role_domains, sign, statement, RecordSigner, ANCHOR, ANCHOR_DOMAIN, CHANNEL_DOMAIN, KEY,
    ROOM_SPEC,
};
use crate::spec_ledger::{append, delta, lease_id, verify, Append, DOMAIN, ENTRY, LEASE_KIND};
use crate::state_lease::acquire;
use crate::support::text_of;

const T: i64 = 1_800_000_000_000;

/// A vault role stand-in: the sign key stays inside it.
pub(crate) struct KeySigner(pub SigningKey);

impl RecordSigner for KeySigner {
    fn sign(&self, statement: &[u8]) -> Result<Vec<u8>, String> {
        Ok(self.0.sign(statement).to_bytes().to_vec())
    }
}

struct Down;

impl RecordSigner for Down {
    fn sign(&self, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("vault role unreachable".into())
    }
}

/// Enroll a working room and spec signer with seed `seed`. Returns the key ID.
pub(crate) fn enroll_room(facade: &EntityFacade, seed: u8) -> String {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let public = key.verifying_key().to_bytes();
    enroll(facade, ROOM_SPEC, &public, Arc::new(KeySigner(key)), T).unwrap()
}

pub(crate) fn corrupt_changes(facade: &EntityFacade) -> usize {
    facade
        .find(crate::change::CHANGE)
        .unwrap()
        .eq("changeType", Value::string("code.record.corrupt"))
        .disable_authz()
        .list()
        .unwrap()
        .iter()
        .count()
}

fn req(key: &str, body: &str) -> Append {
    Append {
        kind: "rule".into(),
        scope_kind: "root".into(),
        scope_id: "W".into(),
        spec_id: None,
        expected_head: None,
        body: body.into(),
        short_text: "s".into(),
        pinned: false,
        author_user_id: "U1".into(),
        author_run_id: Some("R1".into()),
        source_acl_ids: BTreeSet::from(["acl".to_string()]),
        request_key: key.into(),
    }
}

fn entry(facade: &EntityFacade, id: &str) -> moqui_core::entity::EntityValue {
    facade
        .find(ENTRY)
        .unwrap()
        .eq("specEntryId", Value::string(id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap()
}

#[test]
fn record_sign_spec_entries_are_signed_and_checked() {
    let facade = crate::state_lease::tests::facade();
    let lease = acquire(&facade, LEASE_KIND, &lease_id("root", "W"), "run:R1", T)
        .unwrap()
        .unwrap();
    // no key and not required: the PoC writes unsigned entries that still verify by hash
    let plain = append(&facade, &req("k0", "unsigned"), &lease, T).unwrap().unwrap();
    assert!(text_of(&entry(&facade, &plain.entry_id), "signature").is_none());
    assert!(verify(&facade, &entry(&facade, &plain.entry_id)).unwrap());

    let k1 = enroll_room(&facade, 3);
    let a = append(&facade, &req("k1", "use tabs"), &lease, T).unwrap().unwrap();
    let row = entry(&facade, &a.entry_id);
    assert_eq!(text_of(&row, "signingKeyId").as_deref(), Some(k1.as_str()));
    assert!(verify(&facade, &row).unwrap());

    // rotation: the new key signs; the retired key still verifies history
    let k2 = enroll_room(&facade, 4);
    let b = append(&facade, &req("k2", "use spaces"), &lease, T + 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        text_of(&entry(&facade, &b.entry_id), "signingKeyId").as_deref(),
        Some(k2.as_str())
    );
    assert!(verify(&facade, &entry(&facade, &a.entry_id)).unwrap());
    let viewer = BTreeSet::from(["acl".to_string()]);
    assert_eq!(
        delta(&facade, "root", "W", &viewer, 0, 10, None).unwrap().entries.len(),
        3
    );

    // once signatures are required, an unsigned entry fails
    crate::settings::set_server(&facade, "signedRecordsRequired", &json!(true), "A").unwrap();
    assert!(!verify(&facade, &entry(&facade, &plain.entry_id)).unwrap());
    assert!(delta(&facade, "root", "W", &viewer, 0, 10, None).is_err());
    assert_eq!(corrupt_changes(&facade), 1);
    assert!(delta(&facade, "root", "W", &viewer, 1, 10, None).is_ok());

    // a revoked key verifies nothing; the read is refused and audited
    assert!(revoke(&facade, &k1, T + 2).unwrap());
    assert!(!revoke(&facade, &k1, T + 2).unwrap());
    assert!(delta(&facade, "root", "W", &viewer, 1, 10, None).is_err());
    assert_eq!(corrupt_changes(&facade), 2);

    // a changed signature fails
    let mut row = entry(&facade, &b.entry_id);
    assert!(verify(&facade, &row).unwrap());
    row.set("signature", Value::string(crate::link::b64(&[7u8; 64])));
    assert!(!verify(&facade, &row).unwrap());
}

#[test]
fn record_sign_refuses_writes_it_cannot_sign() {
    let facade = crate::state_lease::tests::facade();
    let lease = acquire(&facade, LEASE_KIND, &lease_id("root", "W"), "run:R1", T)
        .unwrap()
        .unwrap();
    // required with no key: the append fails and writes nothing
    crate::settings::set_server(&facade, "signedRecordsRequired", &json!(true), "A").unwrap();
    assert!(append(&facade, &req("k1", "x"), &lease, T).is_err());
    let none = facade.find(ENTRY).unwrap().disable_authz().list().unwrap();
    assert_eq!(none.iter().count(), 0);

    // a role that cannot reach its vault refuses the write
    let key = SigningKey::from_bytes(&[5; 32]);
    enroll(&facade, ROOM_SPEC, &key.verifying_key().to_bytes(), Arc::new(Down), T).unwrap();
    assert!(append(&facade, &req("k2", "x"), &lease, T).is_err());
    // a signer that returns another key's signature is caught before the write
    let other = SigningKey::from_bytes(&[6; 32]);
    enroll(
        &facade,
        ROOM_SPEC,
        &key.verifying_key().to_bytes(),
        Arc::new(KeySigner(other)),
        T,
    )
    .unwrap();
    assert!(append(&facade, &req("k3", "x"), &lease, T).is_err());
    assert_eq!(
        facade
            .find(ENTRY)
            .unwrap()
            .disable_authz()
            .list()
            .unwrap()
            .iter()
            .count(),
        0
    );

    // each role holds only its own domains
    assert_eq!(role_domains(ROOM_SPEC), &[CHANNEL_DOMAIN, DOMAIN]);
    assert_eq!(role_domains(ANCHOR), &[ANCHOR_DOMAIN]);
    let anchor = SigningKey::from_bytes(&[8; 32]);
    let anchor_id = enroll(
        &facade,
        ANCHOR,
        &anchor.verifying_key().to_bytes(),
        Arc::new(KeySigner(anchor.clone())),
        T,
    )
    .unwrap();
    assert!(sign(&facade, ANCHOR, CHANNEL_DOMAIN, "m1", "h").is_err());
    let (id, sig) = sign(&facade, ANCHOR, ANCHOR_DOMAIN, "a1", "h").unwrap().unwrap();
    assert_eq!(id, anchor_id);
    assert!(check(&facade, ANCHOR_DOMAIN, "a1", "h", Some(&id), Some(&sig)).unwrap());
    // the signature binds the record ID, the digest and the domain
    assert!(!check(&facade, ANCHOR_DOMAIN, "a2", "h", Some(&id), Some(&sig)).unwrap());
    assert!(!check(&facade, ANCHOR_DOMAIN, "a1", "g", Some(&id), Some(&sig)).unwrap());
    let forged = crate::link::b64(&anchor.sign(&statement(CHANNEL_DOMAIN, "a1", "h")).to_bytes());
    assert!(!check(&facade, CHANNEL_DOMAIN, "a1", "h", Some(&id), Some(&forged)).unwrap());
    // public keys only: the key table has no private material
    let row = facade
        .find(KEY)
        .unwrap()
        .eq("keyId", Value::string(&id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(
        text_of(&row, "publicKey"),
        Some(crate::link::b64(&anchor.verifying_key().to_bytes()))
    );
    assert!(enroll(&facade, "AgskOther", &[0; 32], Arc::new(Down), T).is_err());
}
