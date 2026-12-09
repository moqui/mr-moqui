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

//! K6a "Board delete and lease fencing" and "Spec lease after run kill": the lease part.

use std::path::PathBuf;

use super::{acquire, check, release, renew, revoke_holder, LeaseRefusal, LEASE_MS};

pub(crate) fn facade() -> moqui_core::entity::EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

const T: i64 = 1_800_000_000_000;

#[test]
fn a_lease_moves_its_generation_on_each_grant_and_refuses_another_writer() {
    let facade = facade();
    let a = acquire(&facade, "board", "b1", "run:A", T).unwrap().unwrap();
    assert_eq!(a.generation, 1);
    // the holder gets the same token again
    assert_eq!(acquire(&facade, "board", "b1", "run:A", T + 1).unwrap().unwrap(), a);
    assert_eq!(
        acquire(&facade, "board", "b1", "user:U", T + 2).unwrap(),
        Err(LeaseRefusal::Busy {
            expire_ms: T + LEASE_MS
        })
    );
    assert_eq!(check(&facade, &a, T + 3).unwrap(), Ok(()));
    // renew extends from now
    let a = renew(&facade, &a, T + 10_000).unwrap().unwrap();
    assert_eq!(a.expire_ms, T + 10_000 + LEASE_MS);
    // release advances the generation: the old token is stale, the next writer gets 3
    release(&facade, &a, T + 11_000).unwrap().unwrap();
    assert_eq!(check(&facade, &a, T + 11_001).unwrap(), Err(LeaseRefusal::Stale));
    let u = acquire(&facade, "board", "b1", "user:U", T + 11_002).unwrap().unwrap();
    assert_eq!(u.generation, 3);
}

#[test]
fn an_expired_lease_is_stale_and_goes_to_the_next_writer() {
    let facade = facade();
    let a = acquire(&facade, "spec-scope", "root:W", "run:A", T).unwrap().unwrap();
    assert_eq!(check(&facade, &a, T + LEASE_MS).unwrap(), Err(LeaseRefusal::Stale));
    assert_eq!(renew(&facade, &a, T + LEASE_MS).unwrap(), Err(LeaseRefusal::Stale));
    let b = acquire(&facade, "spec-scope", "root:W", "run:B", T + LEASE_MS)
        .unwrap()
        .unwrap();
    assert_eq!(b.generation, 2);
    assert_eq!(check(&facade, &a, T + LEASE_MS + 1).unwrap(), Err(LeaseRefusal::Stale));
}

#[test]
fn a_kill_advances_every_lease_the_run_holds() {
    let facade = facade();
    let one = acquire(&facade, "board", "b1", "run:K", T).unwrap().unwrap();
    let two = acquire(&facade, "board", "b2", "run:K", T).unwrap().unwrap();
    let other = acquire(&facade, "board", "b3", "run:O", T).unwrap().unwrap();
    assert_eq!(revoke_holder(&facade, "run:K").unwrap(), 2);
    // a delayed write of the killed run loses, inside the lease time
    assert_eq!(check(&facade, &one, T + 1).unwrap(), Err(LeaseRefusal::Stale));
    assert_eq!(check(&facade, &two, T + 1).unwrap(), Err(LeaseRefusal::Stale));
    assert_eq!(check(&facade, &other, T + 1).unwrap(), Ok(()));
    // a replacement writer gets a new generation at once
    let next = acquire(&facade, "board", "b1", "run:R", T + 2).unwrap().unwrap();
    assert_eq!(next.generation, 3);
}
