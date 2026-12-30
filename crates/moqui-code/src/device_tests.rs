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

//! P7s device hosts and sessions (plan 08 §6, §12): concurrent opens yield one controller, an old fence fails, the
//! lease expires without renewal, cleanup comes before reuse, and the platform action map refuses early.

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use crate::device::{
    admit_action, check, cleanup, close, deep_link_allowed, expire, open, ready, renew, Action, CleanupRefusal,
    CleanupReport, CommandRefusal, OpenRefusal, OpenSpec, Platform, Status, HOST, LEASE_MS,
};

const T0: i64 = 1_765_270_800_000;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    let f = moqui_core::testing::open_groups_with_components("logging", &[dir]);
    for (id, status) in [("mac1", "active"), ("gone", "revoked")] {
        let mut h = f.make_value(HOST).unwrap();
        h.set("deviceHostId", Value::string(id));
        h.set("kindEnumId", Value::string("ssh"));
        h.set("statusId", Value::string(status));
        h.create(&f).unwrap();
    }
    f
}

fn spec(user: &str, request: &str) -> OpenSpec {
    OpenSpec {
        host_id: "mac1".into(),
        platform: Platform::Ios,
        device_ref: "iphone-17".into(),
        user_id: user.into(),
        run_id: "run1".into(),
        request_id: request.into(),
    }
}

#[test]
fn device_open_one_controller_and_replay() {
    let f = facade();
    let a = open(&f, &spec("ana", "r1"), T0).unwrap().unwrap();
    assert_eq!(a.status, Status::Opening);
    assert_eq!(open(&f, &spec("ana", "r1"), T0 + 1).unwrap().unwrap(), a);
    assert_eq!(
        open(&f, &spec("bo", "r2"), T0 + 2).unwrap(),
        Err(OpenRefusal::Busy(a.session_id.clone()))
    );
    let mut gone = spec("ana", "r3");
    gone.host_id = "gone".into();
    assert_eq!(open(&f, &gone, T0).unwrap(), Err(OpenRefusal::Host));
    // Ready waits for boot: commands before ready refuse.
    assert_eq!(
        check(&f, &a.session_id, a.fence, "ana", T0 + 3).unwrap(),
        Err(CommandRefusal::NotReady)
    );
    ready(&f, &a.session_id, a.fence, "udid-1", T0 + 4).unwrap().unwrap();
    assert!(check(&f, &a.session_id, a.fence, "ana", T0 + 5).unwrap().is_ok());
    assert_eq!(
        check(&f, &a.session_id, a.fence, "bo", T0 + 5).unwrap(),
        Err(CommandRefusal::NotController)
    );
}

#[test]
fn device_fence_expiry_cleanup_before_reuse() {
    let f = facade();
    let a = open(&f, &spec("ana", "r1"), T0).unwrap().unwrap();
    ready(&f, &a.session_id, a.fence, "udid-1", T0).unwrap().unwrap();
    // Renew is a no-op before 30 s of use, then moves the end.
    assert_eq!(
        renew(&f, &a.session_id, a.fence, "ana", T0 + 10_000)
            .unwrap()
            .unwrap()
            .expires,
        T0 + LEASE_MS
    );
    let r = renew(&f, &a.session_id, a.fence, "ana", T0 + 40_000).unwrap().unwrap();
    assert_eq!(r.expires, T0 + 40_000 + LEASE_MS);
    // A dropped host stops at expiry.
    let end = r.expires;
    assert_eq!(
        check(&f, &a.session_id, a.fence, "ana", end).unwrap(),
        Err(CommandRefusal::Expired)
    );
    assert_eq!(expire(&f, end).unwrap(), vec![a.session_id.clone()]);
    // The old fence fails; the slot is held through cleanup.
    assert_eq!(
        check(&f, &a.session_id, a.fence, "ana", end).unwrap(),
        Err(CommandRefusal::StaleFence)
    );
    assert_eq!(
        open(&f, &spec("bo", "r2"), end + 1).unwrap(),
        Err(OpenRefusal::CleanupPending(a.session_id.clone()))
    );
    let closing = a.fence + 1;
    let report = |fence, backend: &str, clean| CleanupReport {
        session_id: a.session_id.clone(),
        fence,
        backend_ref: backend.into(),
        clean,
    };
    assert_eq!(
        cleanup(&f, &report(a.fence, "udid-1", true), end).unwrap(),
        Err(CleanupRefusal::StaleFence)
    );
    assert_eq!(
        cleanup(&f, &report(closing, "udid-x", true), end).unwrap(),
        Err(CleanupRefusal::WrongBackend)
    );
    assert_eq!(
        cleanup(&f, &report(closing, "udid-1", true), end).unwrap(),
        Ok(Status::Closed)
    );
    assert_eq!(
        cleanup(&f, &report(closing, "udid-1", true), end).unwrap(),
        Ok(Status::Closed)
    );
    // The next owner gets a newer fence.
    let b = open(&f, &spec("bo", "r2"), end + 2).unwrap().unwrap();
    assert!(b.fence > closing);
    assert_ne!(b.session_id, a.session_id);
}

#[test]
fn device_close_retry_and_quarantine() {
    let f = facade();
    let a = open(&f, &spec("ana", "r1"), T0).unwrap().unwrap();
    assert_eq!(
        close(&f, &a.session_id, a.fence, "bo", T0).unwrap(),
        Err(CommandRefusal::NotController)
    );
    let c = close(&f, &a.session_id, a.fence, "ana", T0 + 1).unwrap().unwrap();
    assert_eq!(c.status, Status::Closing);
    assert_eq!(close(&f, &a.session_id, a.fence, "ana", T0 + 2).unwrap().unwrap(), c);
    let failed = CleanupReport {
        session_id: a.session_id.clone(),
        fence: c.fence,
        backend_ref: String::new(),
        clean: false,
    };
    assert_eq!(cleanup(&f, &failed, T0 + 3).unwrap(), Ok(Status::CleanupFailed));
    assert_eq!(
        open(&f, &spec("bo", "r2"), T0 + 4).unwrap(),
        Err(OpenRefusal::Quarantined)
    );
}

#[test]
fn device_action_platform_map() {
    for p in [Platform::Ios, Platform::Android] {
        for a in [
            Action::SetAppearance,
            Action::OpenUrl,
            Action::LaunchApp,
            Action::TerminateApp,
        ] {
            assert!(admit_action(p, a).is_ok());
        }
        assert_eq!(admit_action(p, Action::Shake), Err("unsupported"));
        assert!(admit_action(p, Action::SetToggle("reduceMotion")).is_ok());
    }
    assert!(admit_action(Platform::Ios, Action::SendPush).is_ok());
    assert!(admit_action(Platform::Android, Action::SendPush).is_err());
    assert!(admit_action(Platform::Android, Action::SetOrientation).is_ok());
    assert!(admit_action(Platform::Ios, Action::SetOrientation).is_err());
    assert!(admit_action(Platform::Ios, Action::SetToggle("voiceOver")).is_ok());
    assert!(admit_action(Platform::Android, Action::SetToggle("voiceOver")).is_err());
    assert!(admit_action(Platform::Android, Action::SetToggle("networkEnabled")).is_ok());
    assert!(deep_link_allowed("fixture://route/a", &["fixture"]));
    assert!(!deep_link_allowed("file:///etc/passwd", &["file"]));
    assert!(!deep_link_allowed("other://x", &["fixture"]));
    assert!(!deep_link_allowed("fixture:", &["fixture"]));
}
