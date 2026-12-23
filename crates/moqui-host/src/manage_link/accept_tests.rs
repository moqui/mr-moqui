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

fn conn(pairing: bool, helloed: bool, sealed: bool) -> Conn {
    Conn {
        helloed: AtomicBool::new(helloed),
        sealed: AtomicBool::new(sealed),
        instance: "prod-1".to_string(),
        bundle_key: Vec::new(),
        generation: 1,
        remote: "127.0.0.1:1".parse().unwrap(),
        fingerprint: "fp".to_string(),
        pairing_key: pairing.then(|| "fp".to_string()),
        close: Mutex::new(None),
        challenge: Vec::new(),
        verified: AtomicBool::new(false),
        noted: Mutex::new(String::new()),
        noted_at: AtomicI64::new(0),
    }
}

const CALLS: [Call; 12] = [
    Call::Pair,
    Call::Hello,
    Call::Status,
    Call::Bootstrap,
    Call::Unseal,
    Call::SealedShares,
    Call::Holders,
    Call::Shares,
    Call::ShareConfirmations,
    Call::RotateProof,
    Call::Event,
    Call::Serve,
];

fn allowed(conn: &Conn) -> Vec<Call> {
    CALLS.into_iter().filter(|call| refuse(*call, conn).is_ok()).collect()
}

#[test]
fn the_manager_answers_a_sealed_instance_only_its_sealed_calls() {
    // a pairing connection serves Pair alone
    assert_eq!(allowed(&conn(true, false, true)), [Call::Pair]);
    // a link connection: Hello first
    assert_eq!(allowed(&conn(false, false, true)), [Call::Hello]);
    // sealed: Hello and status, the bootstrap bundle, unseal by transit or by recovery shares
    assert_eq!(
        allowed(&conn(false, true, true)),
        [
            Call::Hello,
            Call::Status,
            Call::Bootstrap,
            Call::Unseal,
            Call::SealedShares
        ]
    );
    let refused = refuse(Call::Serve, &conn(false, true, true)).unwrap_err();
    assert!(refused.message().starts_with("sealed:"), "{refused:?}");
    // unsealed: every call of a link connection
    assert_eq!(
        allowed(&conn(false, true, false)),
        [
            Call::Hello,
            Call::Status,
            Call::Bootstrap,
            Call::Unseal,
            Call::SealedShares,
            Call::Holders,
            Call::Shares,
            Call::ShareConfirmations,
            Call::RotateProof,
            Call::Event,
            Call::Serve
        ]
    );
}

#[test]
fn only_status_and_seal_run_on_a_link_whose_unsealed_the_manager_did_not_take() {
    // M6: a claim of unsealed without the manager's own unseal or the instance's proof is taken as sealed for these
    for kind in [
        CommandKind::Restart,
        CommandKind::Drain,
        CommandKind::Undrain,
        CommandKind::PutSecret,
        CommandKind::DeployComponent,
        CommandKind::ExportSeal,
        CommandKind::SurfaceReport,
        CommandKind::Approvers,
    ] {
        assert!(kind.needs_verified_unseal(), "{kind:?}");
    }
    assert!(!CommandKind::Status.needs_verified_unseal());
    assert!(!CommandKind::Seal.needs_verified_unseal());
}

#[test]
fn a_link_from_a_new_address_waits_for_an_operator_or_the_wait() {
    let (old, new): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
    let wait = Duration::from_secs(300);
    // first seen, or from the same address: taken
    assert!(admit_address(None, None, new, wait, false).is_ok());
    assert!(admit_address(Some(new), None, new, wait, false).is_ok());
    assert!(admit_address(None, Some((new, Duration::from_secs(1))), new, wait, false).is_ok());
    // another address while its link is live, or soon after it went down: refused
    let live = admit_address(Some(old), None, new, wait, false).unwrap_err();
    assert!(live.contains("live from 10.0.0.1"), "{live}");
    assert!(admit_address(None, Some((old, Duration::from_secs(10))), new, wait, false).is_err());
    // after the wait, or once an operator confirmed (or it paired): taken
    assert!(admit_address(None, Some((old, Duration::from_secs(301))), new, wait, false).is_ok());
    assert!(admit_address(Some(old), None, new, wait, true).is_ok());
}

/// The address a new link is compared with is the live link's here, else the row's: live while another member holds it,
/// last once it is down. An instance that never linked has none, and one from its usual address is always taken.
#[test]
fn the_row_stands_in_for_a_link_this_process_does_not_hold() {
    let usual: IpAddr = "192.0.2.7".parse().unwrap();
    let row = |address: Option<IpAddr>, down_millis: Option<i64>| moqui_instance::link::LastLink {
        address,
        down_millis,
        move_allowed: false,
    };
    assert_eq!(last_of(None, &row(None, Some(i64::MAX))), (None, None));
    assert_eq!(last_of(None, &row(Some(usual), None)), (Some(usual), None));
    let down = (usual, Duration::from_secs(2));
    assert_eq!(last_of(None, &row(Some(usual), Some(2000))), (None, Some(down)));
    let here: IpAddr = "192.0.2.8".parse().unwrap();
    assert_eq!(last_of(Some(here), &row(Some(usual), None)), (Some(here), None));
    for known in [
        row(None, Some(i64::MAX)),
        row(Some(usual), None),
        row(Some(usual), Some(0)),
    ] {
        let (live, last) = last_of(None, &known);
        assert!(
            admit_address(live, last, usual, Duration::from_secs(300), false).is_ok(),
            "{known:?}"
        );
    }
}
