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

//! K6a "Signed spec append and delta" and "Spec lease after run kill" (the hash part; signing waits for the signer).

use std::collections::BTreeSet;

use moqui_lib::object::Value;

use super::{append, delta, lease_id, retract, verify, Append, SpecRefusal, ENTRY, LEASE_KIND};
use crate::state_lease::tests::facade;
use crate::state_lease::{acquire, revoke_holder, Lease};

const T: i64 = 1_800_000_000_000;

fn acls(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn req(key: &str, body: &str) -> Append {
    Append {
        kind: "rule".into(),
        scope_kind: "root".into(),
        scope_id: "W".into(),
        spec_id: None,
        expected_head: None,
        body: body.into(),
        short_text: format!("short {body}"),
        pinned: false,
        author_user_id: "U1".into(),
        author_run_id: Some("R1".into()),
        source_acl_ids: acls(&["acl-root"]),
        request_key: key.into(),
    }
}

fn lease(facade: &moqui_core::entity::EntityFacade, holder: &str) -> Lease {
    acquire(facade, LEASE_KIND, &lease_id("root", "W"), holder, T)
        .unwrap()
        .unwrap()
}

#[test]
fn two_supersessions_of_one_head_give_one_success_and_a_retry_replays() {
    let facade = facade();
    let lease = lease(&facade, "run:R1");
    let first = append(&facade, &req("k1", "use tabs"), &lease, T).unwrap().unwrap();
    assert!(first.spec_id.starts_with("rule-"));
    // a lost reply: the same key and body give the same entry, no second write
    assert_eq!(
        append(&facade, &req("k1", "use tabs"), &lease, T).unwrap().unwrap(),
        first
    );
    assert_eq!(
        append(&facade, &req("k1", "other"), &lease, T).unwrap(),
        Err(SpecRefusal::Closed)
    );

    let mut a = req("k2", "use spaces");
    a.spec_id = Some(first.spec_id.clone());
    a.expected_head = Some(first.entry_id.clone());
    let mut b = req("k3", "use two spaces");
    b.spec_id = Some(first.spec_id.clone());
    b.expected_head = Some(first.entry_id.clone());
    let won = append(&facade, &a, &lease, T + 1).unwrap().unwrap();
    assert_eq!(
        append(&facade, &b, &lease, T + 2).unwrap(),
        Err(SpecRefusal::Conflict {
            head: Some(won.entry_id.clone())
        })
    );
    // a supersession keeps the kind
    let mut c = req("k4", "x");
    c.kind = "decision".into();
    c.spec_id = Some(first.spec_id.clone());
    c.expected_head = Some(won.entry_id.clone());
    assert_eq!(append(&facade, &c, &lease, T + 3).unwrap(), Err(SpecRefusal::BadKind));

    // a retraction binds to the head; after it the spec is closed
    let mut r = req("k5", "retracted: wrong");
    r.spec_id = Some(first.spec_id.clone());
    r.expected_head = Some(won.entry_id.clone());
    retract(&facade, &r, &lease, T + 4).unwrap().unwrap();
    let mut late = req("k6", "again");
    late.spec_id = Some(first.spec_id.clone());
    late.expected_head = Some(won.entry_id);
    assert!(matches!(
        append(&facade, &late, &lease, T + 5).unwrap(),
        Err(SpecRefusal::Conflict { .. })
    ));
}

#[test]
fn a_write_after_the_kill_fence_fails() {
    let facade = facade();
    let lease = lease(&facade, "run:R1");
    append(&facade, &req("k1", "before"), &lease, T).unwrap().unwrap();
    revoke_holder(&facade, "run:R1").unwrap();
    assert_eq!(
        append(&facade, &req("k2", "delayed"), &lease, T + 1).unwrap(),
        Err(SpecRefusal::StaleLease)
    );
    // a lease of another scope does not fence this one
    let other = acquire(&facade, LEASE_KIND, &lease_id("root", "X"), "run:R2", T)
        .unwrap()
        .unwrap();
    assert_eq!(
        append(&facade, &req("k3", "x"), &other, T + 1).unwrap(),
        Err(SpecRefusal::StaleLease)
    );
}

#[test]
fn the_delta_pages_every_entry_once_hides_ungranted_ones_and_refuses_tampering() {
    let facade = facade();
    let lease = lease(&facade, "run:R1");
    for n in 0..5 {
        let mut r = req(&format!("k{n}"), &format!("body {n}"));
        if n == 2 {
            r.source_acl_ids = acls(&["acl-root", "acl-private"]);
        }
        append(&facade, &r, &lease, T + n).unwrap().unwrap();
    }
    let viewer = acls(&["acl-root"]);
    let page = delta(&facade, "root", "W", &viewer, 0, 2, None).unwrap();
    assert_eq!(page.high_water, 5);
    // a commit after the first page is not in this walk
    append(&facade, &req("k9", "late"), &lease, T + 9).unwrap().unwrap();
    let mut seen = Vec::new();
    let mut cursor = page.clone();
    seen.extend(cursor.entries.clone());
    while cursor.next < cursor.high_water {
        cursor = delta(&facade, "root", "W", &viewer, cursor.next, 2, Some(cursor.high_water)).unwrap();
        seen.extend(cursor.entries.clone());
    }
    let seqs: Vec<i64> = seen.iter().map(|e| e["sequenceNum"].as_i64().unwrap()).collect();
    assert_eq!(seqs, vec![1, 2, 3, 4, 5]);
    assert_eq!(seen[2]["restricted"], true);
    assert!(seen[2].get("body").is_none());
    assert_eq!(seen[0]["body"], "body 0");

    // tampering with a stored body fails verification on read
    let mut row = facade
        .find(ENTRY)
        .unwrap()
        .eq("sequenceNum", Value::I64(1))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert!(verify(&facade, &row).unwrap());
    row.set("bodyText", Value::string("changed"));
    row.update(&facade).unwrap();
    assert!(delta(&facade, "root", "W", &viewer, 0, 10, None).is_err());
}
