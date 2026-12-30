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

//! K6d server gates (plan 08 §12, P6s): pairing, peer links, rotation, revocation, forwarding and SSH launch.

use std::path::Path;

use ed25519_dalek::{Signer as _, SigningKey};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use super::forward::{admit, choose, complete, confirm_address, in_scope, stream_live, Admission, Balance, Candidate};
use super::keys::{
    promote_due, request_statement, revoke, rotate, rotate_statement, rotation_due, verify, SignedRequest, Verified,
};
use super::pairing::{create_code, decide, enroll_statement, redeem, view, Enrolled, Offer};
use super::ssh::{launch, Mode};
use super::{HostKind, Refusal, ACTIVE, KEY, NEXT, PROMOTE_MS, REVOKED, ROTATE_AT_MS};
use crate::support::text_of;

const T: i64 = 1_800_000_000_000;

fn facade(links: bool) -> EntityFacade {
    let facade = crate::state_lease::tests::facade();
    if links {
        crate::settings::set_server(&facade, "linkedEnvironmentsEnabled", &json!(true), "A").unwrap();
    }
    facade
}

fn signer(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn offer<'a>(code: &'a str, kind: HostKind, key: &SigningKey, proof: &'a [u8], scopes: &[&str]) -> Offer<'a> {
    Offer {
        code,
        kind,
        label: "build-box",
        public_key: key.verifying_key().to_bytes(),
        proof,
        scopes: scopes.iter().map(|s| (*s).to_string()).collect(),
        remote_environment_id: Some("ENV-B"),
        urls: vec!["https://b.example".into()],
    }
}

fn proof_for(code: &str, kind: HostKind, key: &SigningKey, scopes: &[&str]) -> Vec<u8> {
    let scopes: Vec<String> = scopes.iter().map(|s| (*s).to_string()).collect();
    let statement = enroll_statement(code, kind, &key.verifying_key().to_bytes(), "build-box", &scopes);
    key.sign(&statement).to_bytes().to_vec()
}

/// Pair and approve a host with `key`.
fn enroll(facade: &EntityFacade, kind: HostKind, key: &SigningKey, scopes: &[&str]) -> Enrolled {
    let code = create_code(facade, "A", true, kind, scopes, T).unwrap().unwrap();
    let proof = proof_for(&code.code, kind, key, scopes);
    let id = redeem(facade, &offer(&code.code, kind, key, &proof, scopes), T)
        .unwrap()
        .unwrap();
    decide(facade, "A", true, &id, true, T).unwrap().unwrap().unwrap()
}

struct Req {
    kind: HostKind,
    host: String,
    key_id: String,
    path: String,
    body: Vec<u8>,
    ts: i64,
    nonce: String,
    sig: Vec<u8>,
}

impl Req {
    fn new(kind: HostKind, host: &str, key_id: &str, key: &SigningKey, body: &[u8], ts: i64, nonce: &str) -> Self {
        let mut req = Self {
            kind,
            host: host.into(),
            key_id: key_id.into(),
            path: "/rpc".into(),
            body: body.to_vec(),
            ts,
            nonce: nonce.into(),
            sig: vec![],
        };
        req.sig = key.sign(&request_statement(&req.signed())).to_bytes().to_vec();
        req
    }

    fn signed(&self) -> SignedRequest<'_> {
        SignedRequest {
            kind: self.kind,
            host_id: &self.host,
            key_id: &self.key_id,
            method: "POST",
            path: &self.path,
            body: &self.body,
            timestamp_ms: self.ts,
            nonce: &self.nonce,
            signature: &self.sig,
        }
    }
}

fn key_status(facade: &EntityFacade, id: &str) -> String {
    let row = facade
        .find(KEY)
        .unwrap()
        .eq("hostKeyId", Value::string(id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    text_of(&row, "statusId").unwrap()
}

#[test]
fn p6s_pairing_is_single_use_user_bound_and_needs_a_human_decision() {
    let off = facade(false);
    assert_eq!(
        create_code(&off, "A", true, HostKind::Link, &["read"], T).unwrap(),
        Err(Refusal::Disabled)
    );
    let facade = facade(true);
    assert_eq!(
        create_code(&facade, "A", false, HostKind::Link, &["read"], T).unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        create_code(&facade, "A", true, HostKind::Link, &["device"], T).unwrap(),
        Err(Refusal::Invalid("scope"))
    );
    let key = signer(1);
    let code = create_code(&facade, "A", true, HostKind::Link, &["read"], T)
        .unwrap()
        .unwrap();
    assert_eq!(code.expire_ms, T + 10 * 60_000);
    let proof = proof_for(&code.code, HostKind::Link, &key, &["read"]);

    // a wrong secret counts; the right code with another key's proof fails without spending it
    let (id, _) = code.code.split_once('.').unwrap();
    let wrong = format!("{id}.00");
    assert_eq!(
        redeem(&facade, &offer(&wrong, HostKind::Link, &key, &proof, &["read"]), T).unwrap(),
        Err(Refusal::BadCode)
    );
    let other = proof_for(&code.code, HostKind::Link, &signer(2), &["read"]);
    assert_eq!(
        redeem(&facade, &offer(&code.code, HostKind::Link, &key, &other, &["read"]), T).unwrap(),
        Err(Refusal::BadProof)
    );
    // more scope than the code grants
    let wide = proof_for(&code.code, HostKind::Link, &key, &["read", "delegate"]);
    assert_eq!(
        redeem(
            &facade,
            &offer(&code.code, HostKind::Link, &key, &wide, &["read", "delegate"]),
            T
        )
        .unwrap(),
        Err(Refusal::Scope)
    );
    // the wrong kind of host
    assert_eq!(
        redeem(
            &facade,
            &offer(&code.code, HostKind::DeviceHost, &key, &proof, &["read"]),
            T
        )
        .unwrap(),
        Err(Refusal::BadCode)
    );
    let enrollment = redeem(&facade, &offer(&code.code, HostKind::Link, &key, &proof, &["read"]), T)
        .unwrap()
        .unwrap();
    // one use
    assert_eq!(
        redeem(&facade, &offer(&code.code, HostKind::Link, &key, &proof, &["read"]), T).unwrap(),
        Err(Refusal::Spent)
    );
    // the card shows host, fingerprint and scope to the code's user only
    let card = view(&facade, "A", &enrollment).unwrap().unwrap();
    assert_eq!(card["fingerprint"], super::fingerprint(&key.verifying_key().to_bytes()));
    assert_eq!(card["scopes"], json!(["read"]));
    assert_eq!(view(&facade, "B", &enrollment).unwrap(), Err(Refusal::NotFound));
    // no key exists before the decision
    assert_eq!(facade.find(KEY).unwrap().disable_authz().count().unwrap(), 0);
    assert_eq!(
        decide(&facade, "B", true, &enrollment, true, T).unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        decide(&facade, "A", false, &enrollment, true, T).unwrap(),
        Err(Refusal::Forbidden)
    );
    let done = decide(&facade, "A", true, &enrollment, true, T)
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(key_status(&facade, &done.key_id), ACTIVE);
    assert_eq!(
        decide(&facade, "A", true, &enrollment, false, T).unwrap(),
        Err(Refusal::Decided)
    );

    // expiry, and five wrong secrets spend a code
    let late = create_code(&facade, "A", true, HostKind::Link, &["read"], T)
        .unwrap()
        .unwrap();
    let late_proof = proof_for(&late.code, HostKind::Link, &key, &["read"]);
    let o = offer(&late.code, HostKind::Link, &key, &late_proof, &["read"]);
    assert_eq!(redeem(&facade, &o, T + 10 * 60_000).unwrap(), Err(Refusal::Expired));
    let (late_id, _) = late.code.split_once('.').unwrap();
    let bad = format!("{late_id}.ff");
    for _ in 0..5 {
        assert_eq!(
            redeem(&facade, &offer(&bad, HostKind::Link, &key, &late_proof, &["read"]), T).unwrap(),
            Err(Refusal::BadCode)
        );
    }
    assert_eq!(redeem(&facade, &o, T).unwrap(), Err(Refusal::Spent));
    // a denied enrollment makes no host
    let d = create_code(&facade, "A", true, HostKind::DeviceHost, &["device"], T)
        .unwrap()
        .unwrap();
    let dp = proof_for(&d.code, HostKind::DeviceHost, &key, &["device"]);
    let de = redeem(
        &facade,
        &offer(&d.code, HostKind::DeviceHost, &key, &dp, &["device"]),
        T,
    )
    .unwrap()
    .unwrap();
    assert_eq!(decide(&facade, "A", true, &de, false, T).unwrap(), Ok(None));
    assert_eq!(facade.find(KEY).unwrap().disable_authz().count().unwrap(), 1);
}

#[test]
fn p6s_signed_requests_reject_skew_replay_and_foreign_keys() {
    let facade = facade(true);
    let key = signer(3);
    let host = enroll(&facade, HostKind::Link, &key, &["read"]);
    let ok = Req::new(HostKind::Link, &host.host_id, &host.key_id, &key, b"{}", T, "n1");
    let v = verify(&facade, &ok.signed(), T + 1000).unwrap().unwrap();
    assert_eq!((v.generation, v.scopes.clone()), (1, vec!["read".to_string()]));
    // the same nonce again
    assert_eq!(verify(&facade, &ok.signed(), T + 2000).unwrap(), Err(Refusal::Replay));
    // skew over 60 s
    let old = Req::new(
        HostKind::Link,
        &host.host_id,
        &host.key_id,
        &key,
        b"{}",
        T - 61_000,
        "n2",
    );
    assert_eq!(verify(&facade, &old.signed(), T).unwrap(), Err(Refusal::Skew));
    // a changed body or path fails the signature
    let mut tampered = Req::new(HostKind::Link, &host.host_id, &host.key_id, &key, b"{}", T, "n3");
    tampered.body = b"{\"x\":1}".to_vec();
    assert_eq!(
        verify(&facade, &tampered.signed(), T).unwrap(),
        Err(Refusal::BadSignature)
    );
    let mut moved = Req::new(HostKind::Link, &host.host_id, &host.key_id, &key, b"{}", T, "n4");
    moved.path = "/admin".into();
    assert_eq!(verify(&facade, &moved.signed(), T).unwrap(), Err(Refusal::BadSignature));
    // another host's key, or the wrong kind
    let other = enroll(&facade, HostKind::DeviceHost, &signer(4), &["device"]);
    let cross = Req::new(HostKind::Link, &host.host_id, &other.key_id, &signer(4), b"{}", T, "n5");
    assert_eq!(verify(&facade, &cross.signed(), T).unwrap(), Err(Refusal::UnknownKey));
    // a nonce older than 10 minutes is pruned; the skew check still refuses its old request
    let fresh = Req::new(
        HostKind::Link,
        &host.host_id,
        &host.key_id,
        &key,
        b"{}",
        T + 11 * 60_000,
        "n1",
    );
    assert!(verify(&facade, &fresh.signed(), T + 11 * 60_000).unwrap().is_ok());
    // the key expires after 90 days
    let end = T + super::KEY_VALID_MS;
    let late = Req::new(HostKind::Link, &host.host_id, &host.key_id, &key, b"{}", end, "n6");
    assert_eq!(verify(&facade, &late.signed(), end).unwrap(), Err(Refusal::KeyExpired));
}

#[test]
fn p6s_rotation_promotes_on_first_use_or_after_a_day_and_old_keys_fail() {
    let facade = facade(true);
    let old = signer(5);
    let host = enroll(&facade, HostKind::Link, &old, &["read"]);
    assert!(!rotation_due(&facade, &host.key_id, T).unwrap());
    assert!(rotation_due(&facade, &host.key_id, T + ROTATE_AT_MS).unwrap());
    let by = verify(
        &facade,
        &Req::new(HostKind::Link, &host.host_id, &host.key_id, &old, b"rot", T, "r1").signed(),
        T,
    )
    .unwrap()
    .unwrap();
    let new = signer(6);
    let new_pub = new.verifying_key().to_bytes();
    // the proof must come from the new key
    let forged = old
        .sign(&rotate_statement(HostKind::Link, &host.host_id, &host.key_id, &new_pub))
        .to_bytes();
    assert_eq!(
        rotate(&facade, &by, new_pub, &forged, T).unwrap(),
        Err(Refusal::BadProof)
    );
    let proof = new
        .sign(&rotate_statement(HostKind::Link, &host.host_id, &host.key_id, &new_pub))
        .to_bytes();
    let next = rotate(&facade, &by, new_pub, &proof, T).unwrap().unwrap();
    assert_eq!(key_status(&facade, &next), NEXT);
    // only one next key
    let third = signer(7);
    let p3 = third.sign(&rotate_statement(
        HostKind::Link,
        &host.host_id,
        &host.key_id,
        &third.verifying_key().to_bytes(),
    ));
    assert_eq!(
        rotate(&facade, &by, third.verifying_key().to_bytes(), &p3.to_bytes(), T).unwrap(),
        Err(Refusal::Conflict)
    );
    // the old key still works until the next key is used
    assert!(verify(
        &facade,
        &Req::new(HostKind::Link, &host.host_id, &host.key_id, &old, b"", T, "r2").signed(),
        T
    )
    .unwrap()
    .is_ok());
    assert!(verify(
        &facade,
        &Req::new(HostKind::Link, &host.host_id, &next, &new, b"", T, "r3").signed(),
        T
    )
    .unwrap()
    .is_ok());
    assert_eq!(
        (key_status(&facade, &host.key_id), key_status(&facade, &next)),
        (REVOKED.into(), ACTIVE.into())
    );
    let stale = Req::new(HostKind::Link, &host.host_id, &host.key_id, &old, b"", T, "r4");
    assert_eq!(verify(&facade, &stale.signed(), T).unwrap(), Err(Refusal::Revoked));

    // with no request, the next key is promoted at the 24 h deadline
    let by2 = verify(
        &facade,
        &Req::new(HostKind::Link, &host.host_id, &next, &new, b"", T, "r5").signed(),
        T,
    )
    .unwrap()
    .unwrap();
    let p = third.sign(&rotate_statement(
        HostKind::Link,
        &host.host_id,
        &next,
        &third.verifying_key().to_bytes(),
    ));
    let next2 = rotate(&facade, &by2, third.verifying_key().to_bytes(), &p.to_bytes(), T)
        .unwrap()
        .unwrap();
    assert!(!promote_due(&facade, HostKind::Link, &host.host_id, T + PROMOTE_MS - 1).unwrap());
    let at = T + PROMOTE_MS;
    let late_old = Req::new(HostKind::Link, &host.host_id, &next, &new, b"", at, "r6");
    assert_eq!(verify(&facade, &late_old.signed(), at).unwrap(), Err(Refusal::Revoked));
    assert_eq!(key_status(&facade, &next2), ACTIVE);
    // two key-revoked changes went out
    let revoked = facade
        .find("moqui.agent.code.AgentCodeChange")
        .unwrap()
        .eq("changeType", Value::string("code.host.key.revoked"))
        .disable_authz()
        .count()
        .unwrap();
    assert_eq!(revoked, 2);
}

fn link_task(facade: &EntityFacade, id: &str, link: &str) {
    let mut row = facade.make_value(crate::delegate::TASK).unwrap();
    row.set("taskId", Value::string(id));
    row.set("mode", Value::string("code"));
    row.set("linkId", Value::string(link));
    row.set("statusId", Value::string("running"));
    row.create(facade).unwrap();
}

#[test]
fn p6s_forwarding_is_scoped_starts_once_and_unlink_fences_everything() {
    let facade = facade(true);
    let key = signer(8);
    let host = enroll(&facade, HostKind::Link, &key, &["read", "delegate"]);
    let v = verify(
        &facade,
        &Req::new(HostKind::Link, &host.host_id, &host.key_id, &key, b"b", T, "f1").signed(),
        T,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        admit(&facade, &v, "device.open", "q0", b"b", T).unwrap(),
        Err(Refusal::Scope)
    );
    assert_eq!(
        admit(&facade, &v, "delegate.create", "q1", b"b", T).unwrap(),
        Ok(Admission::Fresh)
    );
    // a retry while running, a retry with another body, then the replay after completion
    assert_eq!(
        admit(&facade, &v, "delegate.create", "q1", b"b", T).unwrap(),
        Ok(Admission::InFlight)
    );
    assert_eq!(
        admit(&facade, &v, "delegate.create", "q1", b"c", T).unwrap(),
        Err(Refusal::Conflict)
    );
    assert!(complete(&facade, &v, "q1", &json!({"taskId": "X"})).unwrap());
    assert!(!complete(&facade, &v, "q1", &json!({"taskId": "Y"})).unwrap());
    assert_eq!(
        admit(&facade, &v, "delegate.create", "q1", b"b", T).unwrap(),
        Ok(Admission::Replayed(json!({"taskId": "X"})))
    );
    // the address check before credentials
    assert_eq!(confirm_address(&facade, &host.host_id, "ENV-B").unwrap(), Ok(()));
    assert_eq!(
        confirm_address(&facade, &host.host_id, "ENV-X").unwrap(),
        Err(Refusal::Mismatch)
    );
    // the setting off denies forwarding
    crate::settings::set_server(&facade, "linkedEnvironmentsEnabled", &json!(false), "A").unwrap();
    assert_eq!(
        admit(&facade, &v, "thread.list", "q2", b"", T).unwrap(),
        Err(Refusal::Disabled)
    );
    crate::settings::set_server(&facade, "linkedEnvironmentsEnabled", &json!(true), "A").unwrap();

    // unlink: tasks fail with LinkRevoked, the old generation and key fail
    link_task(&facade, "t1", &host.host_id);
    link_task(&facade, "t2", "other");
    assert!(stream_live(&facade, HostKind::Link, &host.host_id, 1).unwrap());
    assert_eq!(
        revoke(&facade, false, HostKind::Link, &host.host_id, T).unwrap(),
        Err(Refusal::Forbidden)
    );
    let done = revoke(&facade, true, HostKind::Link, &host.host_id, T)
        .unwrap()
        .unwrap();
    assert_eq!((done.keys, done.tasks), (1, 1));
    let task = facade
        .find(crate::delegate::TASK)
        .unwrap()
        .eq("taskId", Value::string("t1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&task, "resultSummary").as_deref(), Some("LinkRevoked"));
    assert_eq!(text_of(&task, "terminalCause").as_deref(), Some("failed"));
    assert!(!stream_live(&facade, HostKind::Link, &host.host_id, 1).unwrap());
    assert_eq!(
        admit(&facade, &v, "thread.list", "q3", b"", T).unwrap(),
        Err(Refusal::Revoked)
    );
    let replayed = Req::new(HostKind::Link, &host.host_id, &host.key_id, &key, b"b", T, "f9");
    assert_eq!(verify(&facade, &replayed.signed(), T).unwrap(), Err(Refusal::Revoked));
    // a stale generation from before a re-enrollment is fenced
    let stale = Verified { generation: 0, ..v };
    assert_eq!(
        admit(&facade, &stale, "thread.list", "q4", b"", T).unwrap(),
        Err(Refusal::Revoked)
    );

    // device host revoke closes its sessions
    let dkey = signer(9);
    let dh = enroll(&facade, HostKind::DeviceHost, &dkey, &["device"]);
    let mut s = facade.make_value(crate::device::SESSION).unwrap();
    s.set("deviceSessionId", Value::string("s1"));
    s.set("deviceHostId", Value::string(&dh.host_id));
    s.set("statusId", Value::string("open"));
    s.create(&facade).unwrap();
    let dv = verify(
        &facade,
        &Req::new(HostKind::DeviceHost, &dh.host_id, &dh.key_id, &dkey, b"", T, "d1").signed(),
        T,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        admit(&facade, &dv, "device.open", "d1", b"", T).unwrap(),
        Ok(Admission::Fresh)
    );
    assert_eq!(
        admit(&facade, &dv, "thread.read", "d2", b"", T).unwrap(),
        Err(Refusal::Scope)
    );
    assert_eq!(
        revoke(&facade, true, HostKind::DeviceHost, &dh.host_id, T)
            .unwrap()
            .unwrap()
            .sessions,
        1
    );
}

#[test]
fn p6s_scope_and_route_choice() {
    let read = vec!["read".to_string()];
    assert!(in_scope(HostKind::Link, &read, "thread.read"));
    assert!(!in_scope(HostKind::Link, &read, "delegate.create"));
    assert!(!in_scope(HostKind::Link, &read, "device.open"));
    assert!(!in_scope(HostKind::DeviceHost, &read, "thread.read"));
    let c = |id: &str, balance, reachable| Candidate {
        link_id: id.into(),
        reachable,
        in_scope: true,
        provider_match: true,
        has_capacity: true,
        balance,
    };
    let all = [
        c("a", Balance::Normal, true),
        c("b", Balance::Prefer, true),
        c("m", Balance::Manual, true),
        c("x", Balance::Prefer, false),
    ];
    // weights 1 and 2: a takes the first third
    assert_eq!(choose(&all, None, 0.2).as_deref(), Some("a"));
    assert_eq!(choose(&all, None, 0.5).as_deref(), Some("b"));
    assert_eq!(choose(&all, None, 0.999).as_deref(), Some("b"));
    // manual only by ID; an unreachable explicit target does not fall back
    assert_eq!(choose(&all, Some("m"), 0.0).as_deref(), Some("m"));
    assert_eq!(choose(&all, Some("x"), 0.0), None);
    assert_eq!(Balance::of(Some("less_often")).weight(), 0.5);
}

#[test]
fn p6s_ssh_launch_needs_a_pinned_key_and_turns_forwarding_off() {
    let facade = facade(false);
    let mut row = facade.make_value(super::SSH_HOST).unwrap();
    row.set("sshHostId", Value::string("s1"));
    row.set("target", Value::string("dev@build.lan"));
    row.set("port", Value::I64(2222));
    row.set("purposeEnumId", Value::string("launch"));
    row.set("identitySecretRef", Value::string("vault:ssh"));
    row.create(&facade).unwrap();
    let kh = Path::new("/run/kh");
    let cmd = vec!["moqui".to_string(), "code".to_string(), "it's".to_string()];
    assert_eq!(
        launch(&facade, "s1", Mode::Command(&cmd), kh).unwrap(),
        Err(Refusal::NotPinned)
    );
    row.set("hostKeyPin", Value::string("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIB"));
    row.update(&facade).unwrap();
    let l = launch(&facade, "s1", Mode::Command(&cmd), kh).unwrap().unwrap();
    assert_eq!(l.known_hosts, "[build.lan]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIB");
    for opt in [
        "StrictHostKeyChecking=yes",
        "BatchMode=yes",
        "ForwardAgent=no",
        "ClearAllForwardings=yes",
        "UserKnownHostsFile=/run/kh",
    ] {
        assert!(l.args.iter().any(|a| a == opt), "{opt}");
    }
    let tail: Vec<&str> = l.args.iter().rev().take(3).map(String::as_str).collect();
    assert_eq!(tail, vec!["'moqui' 'code' 'it'\\''s'", "dev@build.lan", "--"]);
    assert_eq!(l.identity_ref.as_deref(), Some("vault:ssh"));
    let f = launch(
        &facade,
        "s1",
        Mode::Forward {
            local_port: 7000,
            remote_port: 8080,
        },
        kh,
    )
    .unwrap()
    .unwrap();
    assert!(f.args.iter().any(|a| a == "127.0.0.1:7000:127.0.0.1:8080"));
    assert!(!f.args.iter().any(|a| a == "ClearAllForwardings=yes"));
    // an option-shaped target or a bad pin is refused
    row.set("target", Value::string("-oProxyCommand=x"));
    row.update(&facade).unwrap();
    assert_eq!(
        launch(&facade, "s1", Mode::Command(&cmd), kh).unwrap(),
        Err(Refusal::Invalid("target"))
    );
    row.set("target", Value::string("build.lan"));
    row.set("hostKeyPin", Value::string("ssh-ed25519 AAAA\nevil"));
    row.update(&facade).unwrap();
    assert_eq!(
        launch(&facade, "s1", Mode::Command(&cmd), kh).unwrap(),
        Err(Refusal::NotPinned)
    );
}
