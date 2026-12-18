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

//! Plan 32 §5: encodings, split frames, bounds, bound evidence and the SEC-08 nightly scan.

use std::path::PathBuf;
use std::time::Duration;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value as Field;
use serde_json::json;

use super::intake::*;
use crate::ops;
use crate::support::text_of;

const SECRET: &str = "fixture-secret-0001-abcdef";

fn matcher() -> Matcher {
    Matcher::new(&[SECRET.to_owned(), "short".to_owned()])
}

fn b64(bytes: &[u8], url: bool) -> String {
    let table: &[u8] = if url {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |acc, (i, &b)| acc | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(table[((n >> (18 - 6 * i)) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

fn secret_hit(text: &str) -> Option<Encoding> {
    match scan_text(&matcher(), text, &Bounds::default()) {
        Err(Withheld::Secret(hits)) => hits
            .iter()
            .find(|h| h.value_hmac == ops::secret_hmac(SECRET))
            .map(|h| h.encoding),
        _ => None,
    }
}

#[test]
fn intake_finds_held_values_in_each_supported_encoding() {
    assert_eq!(secret_hit(&format!("x {SECRET} y")), Some(Encoding::Raw));
    let hex = moqui_lib::codec::hex_encode(SECRET.as_bytes());
    assert_eq!(secret_hit(&hex.to_uppercase()), Some(Encoding::Hex));
    // base64 inside a longer value: each byte alignment
    for prefix in ["", "a", "ab", "abc", "user:"] {
        let embedded = b64(format!("{prefix}{SECRET}!").as_bytes(), false);
        assert_eq!(secret_hit(&embedded), Some(Encoding::Base64), "prefix {prefix:?}");
        let url = b64(format!("{prefix}{SECRET}\u{fb}\u{ff}").as_bytes(), true);
        assert!(secret_hit(&url).is_some(), "url prefix {prefix:?}");
    }
    // a PEM-style wrap at any width
    let wrapped: String = b64(SECRET.as_bytes(), false)
        .as_bytes()
        .chunks(7)
        .map(|c| format!("{}\n", String::from_utf8_lossy(c)))
        .collect();
    assert_eq!(secret_hit(&wrapped), Some(Encoding::Base64));
    let all: String = SECRET.bytes().map(|b| format!("%{b:02X}")).collect();
    assert_eq!(secret_hit(&all), Some(Encoding::Percent));
    assert_eq!(secret_hit("fixture-secret-0002-abcdef"), None);
    assert_eq!(
        scan_text(&matcher(), "a short note", &Bounds::default()),
        Ok(()),
        "short values are not matched"
    );
    assert!(matches!(
        scan_text(&matcher(), "token ghp_abcdef", &Bounds::default()),
        Err(Withheld::Secret(h)) if h[0].encoding == Encoding::Shape
    ));
    assert!(
        !format!("{:?}", matcher()).contains(SECRET),
        "Debug does not show values"
    );
}

#[test]
fn intake_holds_back_split_frames_until_no_match_can_start() {
    let m = matcher();
    let text = format!("before {SECRET} after");
    for cut in 1..text.len() {
        let mut s = Stream::new(&m, &Bounds::default());
        match s.push(&text.as_bytes()[..cut]) {
            // the whole value is in the first frame
            Err(Withheld::Secret(_)) => assert!(cut >= "before ".len() + SECRET.len(), "cut {cut}"),
            Err(other) => panic!("cut {cut}: {other:?}"),
            Ok(released) => {
                assert!(
                    !String::from_utf8_lossy(&released).contains("fixture-secret"),
                    "cut {cut}: a prefix of the value is held back"
                );
                assert!(
                    matches!(s.push(&text.as_bytes()[cut..]), Err(Withheld::Secret(_))),
                    "cut {cut}"
                );
                assert!(
                    matches!(s.push(b"more"), Err(Withheld::Secret(_))),
                    "a stopped stream stays stopped"
                );
            }
        }
    }
    // byte by byte, then clean text all comes out
    let clean = "x".repeat(200) + " plain";
    let mut s = Stream::new(&m, &Bounds::default());
    let mut out = Vec::new();
    for b in clean.as_bytes() {
        out.extend(s.push(&[*b]).unwrap());
    }
    out.extend(s.finish().unwrap());
    assert_eq!(out, clean.as_bytes());
    let mut s = Stream::new(&m, &Bounds::default());
    s.push(b"id AKIAABCDEF").unwrap();
    assert!(s.push(b"GHIJKLMNOP rest").is_err(), "a split token shape is found");
}

#[test]
fn intake_withholds_input_over_a_bound() {
    let m = matcher();
    let tight = Bounds {
        max_bytes: 16,
        max_depth: 3,
        max_time: Duration::from_secs(2),
    };
    assert_eq!(scan_text(&m, &"x".repeat(17), &tight), Err(Withheld::Oversize));
    let mut s = Stream::new(&m, &tight);
    s.push(&[b'x'; 10]).unwrap();
    assert_eq!(
        s.push(&[b'x'; 7]),
        Err(Withheld::Oversize),
        "the reservation comes before the read"
    );
    assert_eq!(
        scan_json(&m, &json!({"a": {"b": {"c": {"d": 1}}}}), &tight),
        Err(Withheld::TooDeep)
    );
    assert_eq!(scan_json(&m, &json!({"a": [1]}), &tight), Ok(()));
    let none = Bounds {
        max_time: Duration::ZERO,
        ..Bounds::default()
    };
    std::thread::yield_now();
    assert_eq!(
        scan_text(&m, "late", &none),
        Err(Withheld::Timeout),
        "an unfinished scan withholds"
    );
    // keys, numbers and JSON inside a string
    let nested = json!({"outer": serde_json::to_string(&json!({"k": SECRET})).unwrap()});
    assert!(matches!(
        scan_json(&m, &nested, &Bounds::default()),
        Err(Withheld::Secret(_))
    ));
    assert!(matches!(
        scan_json(&m, &json!({SECRET: 1}), &Bounds::default()),
        Err(Withheld::Secret(_))
    ));
}

fn subject(epoch: i64, policy: i64) -> Subject {
    Subject {
        source: "repo:p1".to_owned(),
        digest: "sha256:aa".to_owned(),
        owner_epoch: epoch,
        policy_revision: policy,
        sink: "model".to_owned(),
        authorized: true,
    }
}

#[test]
fn intake_gate_binds_evidence_to_epoch_policy_and_sink() {
    let mut gate = Gate::new(matcher(), Bounds::default());
    assert_eq!(gate.admit(&subject(1, 1), "clean text"), Ok(Admission::Scanned));
    assert_eq!(gate.admit(&subject(1, 1), "clean text"), Ok(Admission::Reused));
    assert_eq!(
        gate.admit(&subject(2, 1), "clean text"),
        Ok(Admission::Scanned),
        "a new owner epoch rescans"
    );
    assert_eq!(
        gate.admit(&subject(2, 2), "clean text"),
        Ok(Admission::Scanned),
        "a new policy rescans"
    );
    let other_sink = Subject {
        sink: "client".to_owned(),
        ..subject(2, 2)
    };
    assert_eq!(gate.admit(&other_sink, "clean text"), Ok(Admission::Scanned));
    let revoked = Subject {
        authorized: false,
        ..subject(2, 2)
    };
    assert_eq!(
        gate.admit(&revoked, "clean text"),
        Err(Withheld::NoAuthority),
        "live access wins over evidence"
    );
    let dirty = Subject {
        digest: "sha256:bb".to_owned(),
        ..subject(2, 2)
    };
    assert!(matches!(gate.admit(&dirty, SECRET), Err(Withheld::Secret(_))));
    assert!(
        matches!(gate.admit(&dirty, SECRET), Err(Withheld::Secret(_))),
        "a hit leaves no evidence"
    );
    gate.reset();
    assert_eq!(gate.admit(&subject(2, 2), "clean text"), Ok(Admission::Scanned));
}

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

#[test]
fn intake_sec08_nightly_scan_quarantines_a_late_match_and_recovers() {
    let f = facade();
    for (id, text) in [("m-1", "{\"text\":\"hello\"}"), ("m-2", "{\"text\":\"see below\"}")] {
        let mut row = f.make_value("moqui.agent.AgentMessage").unwrap();
        row.set("agentMessageId", Field::string(id));
        row.set("replayJson", Field::string(text));
        row.create(&f).unwrap();
    }
    let mut late = f.make_value("moqui.agent.AgentRunEvent").unwrap();
    late.set("agentRunId", Field::string("run-1"));
    late.set("eventSeq", Field::I64(7));
    let payload = json!({"tool": "bash", "out": b64(format!("k={SECRET}").as_bytes(), false)});
    late.set("payloadJson", Field::string(payload.to_string()));
    late.create(&f).unwrap();

    let m = matcher();
    let first = nightly(&f, &m, &Bounds::default(), 1000, 10).unwrap();
    assert_eq!(first.rows, 3);
    assert_eq!(first.quarantined.len(), 1, "{first:?}");
    assert_eq!(first.incomplete, 0);
    assert!(quarantined(&f, "moqui.agent.AgentRunEvent", "run-1/7").unwrap());
    assert!(!quarantined(&f, "moqui.agent.AgentMessage", "m-1").unwrap());
    let again = nightly(&f, &m, &Bounds::default(), 1000, 20).unwrap();
    assert!(again.quarantined.is_empty(), "a known exposure is not opened twice");

    let exposure_id = &first.quarantined[0];
    let row = f
        .find(EXPOSURE)
        .unwrap()
        .eq("exposureId", Field::string(exposure_id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "valueHmac").unwrap(), ops::secret_hmac(SECRET));
    assert_eq!(text_of(&row, "encoding").unwrap(), "base64");
    assert!(!format!("{row:?}").contains(SECRET));
    let incident = text_of(&row, "incidentId").unwrap();

    let op = ops::Actor::Operator("ops-1".to_owned());
    assert_eq!(
        resolve(&f, &ops::Actor::Agent("run-1".to_owned()), exposure_id, 30).unwrap(),
        Err(ops::OpsRefusal::NotAuthorized)
    );
    assert_eq!(
        resolve(&f, &op, exposure_id, 30).unwrap(),
        Err(ops::OpsRefusal::RecoveryUnchecked {
            incident_id: incident.clone()
        }),
        "the record stays quarantined until rotation and correction are recorded"
    );
    ops::record_recovery(&f, &op, &incident, 40).unwrap().unwrap();
    resolve(&f, &op, exposure_id, 50).unwrap().unwrap();
    assert!(!quarantined(&f, "moqui.agent.AgentRunEvent", "run-1/7").unwrap());
    assert_eq!(
        ops::close_incident(&f, &op, &incident, 60).unwrap(),
        Err(ops::OpsRefusal::PostmortemMissing),
        "the S0 incident needs its postmortem"
    );

    // An oversize row is an incomplete scan: it is quarantined too.
    let mut big = f.make_value("moqui.agent.AgentInput").unwrap();
    big.set("inputId", Field::string("in-1"));
    big.set("messageText", Field::string("y".repeat(100)));
    big.create(&f).unwrap();
    let tight = Bounds {
        max_bytes: 80,
        ..Bounds::default()
    };
    let third = nightly(&f, &m, &tight, 1000, 70).unwrap();
    assert_eq!(third.incomplete, 1);
    assert!(quarantined(&f, "moqui.agent.AgentInput", "in-1").unwrap());
}
