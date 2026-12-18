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

//! P7s device hosts (plan 08 §6): signed inventory with pins, signed cleanup, revocation quarantines the host's slots,
//! install receipt checks, the log tail cap and recording limits.

use ed25519_dalek::{Signer as _, SigningKey};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use crate::device::{
    close, open, ready, CleanupRefusal, CommandRefusal, OpenRefusal, OpenSpec, Platform, Status, HOST, SLOT,
};
use crate::device_host::{
    check_install, interrupt_recordings, limit, list_devices, report_cleanup, report_inventory, start_recording,
    stop_recording, tail_logs, Availability, InstallInput, InstallRefusal, LogLine, RecordingRefusal, ReportRefusal,
    ARTIFACT, CLEANUP_PATH, INVENTORY_PATH, INVENTORY_TTL_MS, LOG_TAIL_MAX, RECORDING, RECORDING_MAX_BYTES,
    RECORDING_MAX_MS,
};
use crate::link::keys::{request_statement, revoke, SignedRequest};
use crate::link::{HostKind, Refusal, KEY};
use crate::support::{stamp, text_of};

const T0: i64 = 1_800_000_000_000;

fn signer(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn host(f: &EntityFacade, id: &str, key: &SigningKey, pins: serde_json::Value) {
    let mut h = f.make_value(HOST).unwrap();
    h.set("deviceHostId", Value::string(id));
    h.set("kindEnumId", Value::string("ssh"));
    h.set("statusId", Value::string("active"));
    h.set("enabled", Value::string("Y"));
    h.set("generation", Value::I64(1));
    h.set("scopesJson", Value::string(json!(["device"]).to_string()));
    h.set("settingsJson", Value::string(json!({ "pins": pins }).to_string()));
    h.create(f).unwrap();
    let mut k = f.make_value(KEY).unwrap();
    k.set("hostKeyId", Value::string(format!("k-{id}")));
    k.set("hostKindEnumId", Value::string(HostKind::DeviceHost.enum_id()));
    k.set("hostId", Value::string(id));
    k.set(
        "publicKey",
        Value::string(crate::link::b64(&key.verifying_key().to_bytes())),
    );
    k.set("statusId", Value::string(crate::link::ACTIVE));
    k.set("validFromDate", stamp(T0 - 1));
    k.set("validThruDate", stamp(T0 + 86_400_000));
    k.create(f).unwrap();
}

fn facade() -> EntityFacade {
    let f = crate::state_lease::tests::facade();
    host(&f, "mac1", &signer(1), json!({"xcode": "26.2", "runtime": "iOS 26.2"}));
    host(&f, "mac2", &signer(2), json!({}));
    f
}

struct Req {
    host: String,
    key_id: String,
    path: &'static str,
    body: Vec<u8>,
    ts: i64,
    nonce: String,
    sig: Vec<u8>,
}

impl Req {
    fn new(host: &str, key: &SigningKey, path: &'static str, body: &serde_json::Value, ts: i64, nonce: &str) -> Self {
        let mut r = Self {
            host: host.into(),
            key_id: format!("k-{host}"),
            path,
            body: body.to_string().into_bytes(),
            ts,
            nonce: nonce.into(),
            sig: vec![],
        };
        r.sig = key.sign(&request_statement(&r.signed())).to_bytes().to_vec();
        r
    }

    fn signed(&self) -> SignedRequest<'_> {
        SignedRequest {
            kind: HostKind::DeviceHost,
            host_id: &self.host,
            key_id: &self.key_id,
            method: "POST",
            path: self.path,
            body: &self.body,
            timestamp_ms: self.ts,
            nonce: &self.nonce,
            signature: &self.sig,
        }
    }
}

fn inventory(xcode: &str) -> serde_json::Value {
    json!({
        "pins": {"xcode": xcode, "runtime": "iOS 26.2"},
        "devices": [
            {"platform": "ios", "deviceRef": "iphone-17", "name": "iPhone 17", "version": "26.2"},
            {"platform": "ios", "deviceRef": "ipad-air", "name": "iPad Air", "version": "26.2"}
        ]
    })
}

fn spec(device: &str, request: &str) -> OpenSpec {
    OpenSpec {
        host_id: "mac1".into(),
        platform: Platform::Ios,
        device_ref: device.into(),
        user_id: "ana".into(),
        run_id: "run1".into(),
        request_id: request.into(),
    }
}

/// Open and boot a session; returns (session, fence).
fn booted(f: &EntityFacade, device: &str, request: &str, now: i64) -> (String, i64) {
    let lease = open(f, &spec(device, request), now).unwrap().unwrap();
    ready(f, &lease.session_id, lease.fence, &format!("udid-{device}"), now)
        .unwrap()
        .unwrap();
    (lease.session_id, lease.fence)
}

#[test]
fn device_host_signed_inventory_pins_and_list() {
    let f = facade();
    let key = signer(1);
    let ok = Req::new("mac1", &key, INVENTORY_PATH, &inventory("26.2"), T0, "n1");
    assert_eq!(report_inventory(&f, &ok.signed(), T0).unwrap(), Ok(2));
    // a replayed nonce, the wrong path, another key and a mismatched pin all refuse
    assert_eq!(
        report_inventory(&f, &ok.signed(), T0).unwrap(),
        Err(ReportRefusal::Host(Refusal::Replay))
    );
    let wrong_path = Req::new("mac1", &key, CLEANUP_PATH, &inventory("26.2"), T0, "n2");
    assert_eq!(
        report_inventory(&f, &wrong_path.signed(), T0).unwrap(),
        Err(ReportRefusal::Path)
    );
    let forged = Req::new("mac1", &signer(9), INVENTORY_PATH, &inventory("26.2"), T0, "n3");
    assert_eq!(
        report_inventory(&f, &forged.signed(), T0).unwrap(),
        Err(ReportRefusal::Host(Refusal::BadSignature))
    );
    let old_xcode = Req::new("mac1", &key, INVENTORY_PATH, &inventory("26.1"), T0, "n4");
    assert_eq!(
        report_inventory(&f, &old_xcode.signed(), T0).unwrap(),
        Err(ReportRefusal::Pin("xcode".into()))
    );
    let bad = Req::new(
        "mac1",
        &key,
        INVENTORY_PATH,
        &json!({"devices": [{"platform": "tv"}]}),
        T0,
        "n5",
    );
    assert_eq!(
        report_inventory(&f, &bad.signed(), T0).unwrap(),
        Err(ReportRefusal::Body("device"))
    );

    // list: only allowed hosts; a held slot is busy; a stale inventory is offline
    booted(&f, "iphone-17", "r1", T0);
    let list = list_devices(&f, &["mac1"], Some(Platform::Ios), T0 + 1).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].availability, Availability::Busy);
    assert_eq!(list[1].availability, Availability::Free);
    assert_eq!(list[1].name, "iPad Air");
    assert!(list_devices(&f, &["mac1"], Some(Platform::Android), T0)
        .unwrap()
        .is_empty());
    assert!(list_devices(&f, &["mac2", "nohost"], None, T0).unwrap().is_empty());
    let stale = list_devices(&f, &["mac1"], None, T0 + INVENTORY_TTL_MS + 1).unwrap();
    assert!(stale.iter().all(|d| d.availability == Availability::Offline));

    // a revoked host is absent and its key cannot report inventory
    revoke(&f, true, HostKind::DeviceHost, "mac1", T0 + 2).unwrap().unwrap();
    assert!(list_devices(&f, &["mac1"], None, T0 + 3).unwrap().is_empty());
    let after = Req::new("mac1", &key, INVENTORY_PATH, &inventory("26.2"), T0 + 3, "n6");
    assert_eq!(
        report_inventory(&f, &after.signed(), T0 + 3).unwrap(),
        Err(ReportRefusal::Host(Refusal::Revoked))
    );
}

#[test]
fn device_host_signed_cleanup_and_revoke_quarantine() {
    let f = facade();
    let key = signer(1);
    let (s1, fence1) = booted(&f, "iphone-17", "r1", T0);
    let report =
        |s: &str, fence: i64| json!({"sessionId": s, "fence": fence, "backendRef": "udid-iphone-17", "clean": true});
    // a live session refuses cleanup; another host cannot report for it
    let early = Req::new("mac1", &key, CLEANUP_PATH, &report(&s1, fence1), T0, "c1");
    assert_eq!(
        report_cleanup(&f, &early.signed(), T0).unwrap(),
        Err(ReportRefusal::Cleanup(CleanupRefusal::NotClosing))
    );
    let closed = close(&f, &s1, fence1, "ana", T0 + 1).unwrap().unwrap();
    let other = Req::new(
        "mac2",
        &signer(2),
        CLEANUP_PATH,
        &report(&s1, closed.fence),
        T0 + 2,
        "c2",
    );
    assert_eq!(
        report_cleanup(&f, &other.signed(), T0 + 2).unwrap(),
        Err(ReportRefusal::Session)
    );
    let good = Req::new("mac1", &key, CLEANUP_PATH, &report(&s1, closed.fence), T0 + 2, "c3");
    assert_eq!(report_cleanup(&f, &good.signed(), T0 + 2).unwrap(), Ok(Status::Closed));

    // revocation: the open session fails cleanup, its recording is interrupted, the slot is quarantined
    let (s2, fence2) = booted(&f, "iphone-17", "r2", T0 + 3);
    let rec = start_recording(&f, &s2, fence2, "ana", "rec1", T0 + 3)
        .unwrap()
        .unwrap();
    assert_eq!(
        revoke(&f, true, HostKind::DeviceHost, "mac1", T0 + 4)
            .unwrap()
            .unwrap()
            .sessions,
        1
    );
    let row = f
        .find(crate::device::SESSION)
        .unwrap()
        .eq("deviceSessionId", Value::string(&s2))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "statusId").as_deref(), Some("cleanup_failed"));
    let slot = f
        .find(SLOT)
        .unwrap()
        .eq("deviceHostId", Value::string("mac1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&slot, "quarantined").as_deref(), Some("Y"));
    let r = f
        .find(RECORDING)
        .unwrap()
        .eq("recordingId", Value::string(&rec.recording_id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&r, "statusId").as_deref(), Some("interrupted"));
    // the revoked key cannot report cleanup, and the host cannot open
    let late = Req::new("mac1", &key, CLEANUP_PATH, &report(&s2, fence2 + 1), T0 + 5, "c4");
    assert_eq!(
        report_cleanup(&f, &late.signed(), T0 + 5).unwrap(),
        Err(ReportRefusal::Host(Refusal::Revoked))
    );
    assert_eq!(
        open(&f, &spec("ipad-air", "r3"), T0 + 5).unwrap(),
        Err(OpenRefusal::Host)
    );
}

fn artifact(f: &EntityFacade, id: &str, receipt: Option<serde_json::Value>) {
    let mut a = f.make_value(ARTIFACT).unwrap();
    a.set("agentArtifactId", Value::string(id));
    a.set("artifactKind", Value::string("file"));
    if let Some(r) = receipt {
        a.set("buildReceiptJson", Value::string(r.to_string()));
    }
    a.create(f).unwrap();
}

#[test]
fn device_host_install_checks_receipt_before_install() {
    let f = facade();
    let (s, fence) = booted(&f, "iphone-17", "r1", T0);
    let receipt = json!({"jobKind": "ios-simulator-build", "jobId": "J1", "projectId": "P1", "commit": "abc",
        "platform": "ios", "packageId": "org.moqui.fixture", "digest": "sha256:aa"});
    artifact(&f, "A1", Some(receipt.clone()));
    let mut android = receipt.clone();
    android["platform"] = json!("android");
    artifact(&f, "A2", Some(android));
    let mut untrusted = receipt;
    untrusted["jobKind"] = json!("agent-shell");
    artifact(&f, "A3", Some(untrusted));
    artifact(&f, "A4", None);
    let input = |artifact_id: &'static str| InstallInput {
        session_id: &s,
        fence,
        user: "ana",
        artifact_id,
        project_id: "P1",
        package_id: "org.moqui.fixture",
        staged_digest: "sha256:aa",
        file_name: "Fixture.app.zip",
    };
    assert_eq!(check_install(&f, &input("A1"), T0 + 1).unwrap(), Ok("sha256:aa".into()));
    // altered digest and wrong platform fail before install
    let altered = InstallInput {
        staged_digest: "sha256:bb",
        ..input("A1")
    };
    assert_eq!(
        check_install(&f, &altered, T0 + 1).unwrap(),
        Err(InstallRefusal::Digest)
    );
    assert_eq!(
        check_install(&f, &input("A2"), T0 + 1).unwrap(),
        Err(InstallRefusal::Platform)
    );
    assert_eq!(
        check_install(&f, &input("A3"), T0 + 1).unwrap(),
        Err(InstallRefusal::UntrustedJob)
    );
    assert_eq!(
        check_install(&f, &input("A4"), T0 + 1).unwrap(),
        Err(InstallRefusal::NoReceipt)
    );
    assert_eq!(
        check_install(&f, &input("A9"), T0 + 1).unwrap(),
        Err(InstallRefusal::NoArtifact)
    );
    let pkg = InstallInput {
        package_id: "org.other",
        ..input("A1")
    };
    assert_eq!(check_install(&f, &pkg, T0 + 1).unwrap(), Err(InstallRefusal::Package));
    let proj = InstallInput {
        project_id: "P2",
        ..input("A1")
    };
    assert_eq!(check_install(&f, &proj, T0 + 1).unwrap(), Err(InstallRefusal::Project));
    for name in ["../x.apk", "/tmp/x", ".hidden", "a\\b"] {
        let escaped = InstallInput {
            file_name: name,
            ..input("A1")
        };
        assert_eq!(
            check_install(&f, &escaped, T0 + 1).unwrap(),
            Err(InstallRefusal::Name),
            "{name}"
        );
    }
    let stale = InstallInput {
        fence: fence - 1,
        ..input("A1")
    };
    assert_eq!(
        check_install(&f, &stale, T0 + 1).unwrap(),
        Err(InstallRefusal::Lease(CommandRefusal::StaleFence))
    );
}

#[test]
fn device_host_logs_tail_and_recording_limits() {
    let lines = [
        LogLine {
            app_id: "org.fixture",
            text: "boot",
        },
        LogLine {
            app_id: "org.other",
            text: "secret of another app",
        },
        LogLine {
            app_id: "org.fixture",
            text: "MARKER-7",
        },
    ];
    assert_eq!(
        tail_logs(&lines, "org.fixture", 1_000),
        ("boot\nMARKER-7".into(), false)
    );
    assert_eq!(tail_logs(&lines, "org.fixture", 8), ("MARKER-7".into(), true));
    let big = "é".repeat(LOG_TAIL_MAX + 10);
    let (text, cut) = tail_logs(
        &[LogLine {
            app_id: "a",
            text: &big,
        }],
        "a",
        usize::MAX,
    );
    assert!(cut);
    assert_eq!(text.chars().count(), LOG_TAIL_MAX);

    assert_eq!(limit(0, RECORDING_MAX_MS - 1, RECORDING_MAX_BYTES - 1), None);
    assert_eq!(limit(0, RECORDING_MAX_MS, 0), Some("time"));
    assert_eq!(limit(0, 1, RECORDING_MAX_BYTES), Some("size"));

    let f = facade();
    let (s, fence) = booted(&f, "iphone-17", "r1", T0);
    let a = start_recording(&f, &s, fence, "ana", "q1", T0).unwrap().unwrap();
    // one per session: a replay returns it, another request is refused
    assert_eq!(start_recording(&f, &s, fence, "ana", "q1", T0 + 1).unwrap().unwrap(), a);
    assert_eq!(
        start_recording(&f, &s, fence, "ana", "q2", T0 + 1).unwrap(),
        Err(RecordingRefusal::Taken(a.recording_id.clone()))
    );
    assert_eq!(
        stop_recording(&f, &a.recording_id, "bo", "ART1", 10, T0 + 2).unwrap(),
        Err(RecordingRefusal::NotOwner)
    );
    let done = stop_recording(&f, &a.recording_id, "ana", "ART1", 10, T0 + 2)
        .unwrap()
        .unwrap();
    assert_eq!(
        (done.status.as_str(), done.reason.as_deref()),
        ("succeeded", Some("stop"))
    );
    // a repeat stop returns the same video
    assert_eq!(
        stop_recording(&f, &a.recording_id, "ana", "ART2", 99, T0 + 3)
            .unwrap()
            .unwrap(),
        done
    );
    // past 5 minutes the stop records the limit
    let b = start_recording(&f, &s, fence, "ana", "q3", T0 + 10).unwrap().unwrap();
    let long = stop_recording(&f, &b.recording_id, "ana", "ART3", 1, T0 + 10 + RECORDING_MAX_MS)
        .unwrap()
        .unwrap();
    assert_eq!(
        (long.status.as_str(), long.reason.as_deref()),
        ("limited", Some("time"))
    );
    // close interrupts a running recording
    let c = start_recording(&f, &s, fence, "ana", "q4", T0 + 20).unwrap().unwrap();
    close(&f, &s, fence, "ana", T0 + 21).unwrap().unwrap();
    assert_eq!(interrupt_recordings(&f, &s, T0 + 22).unwrap(), 0);
    let row = f
        .find(RECORDING)
        .unwrap()
        .eq("recordingId", Value::string(&c.recording_id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "endReason").as_deref(), Some("closed"));
    assert_eq!(
        start_recording(&f, &s, fence, "ana", "q5", T0 + 23).unwrap(),
        Err(RecordingRefusal::Lease(CommandRefusal::StaleFence))
    );
}
