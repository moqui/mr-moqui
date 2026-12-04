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

use serde_json::json;

use super::line::{default_line, offered, Called, Line, Sim};
use super::recents::{groups, merge, number_key, plain_number, Source};
use super::screen::{in_emergency_window, look, verdict, Look, Verdict};
use super::*;

fn sim(sub_id: i64, slot: i64, handle: &str) -> Sim {
    Sim {
        sub_id,
        slot,
        carrier: format!("Carrier {slot}"),
        number: String::new(),
        country_iso: "us".to_string(),
        handle: handle.to_string(),
    }
}

fn called(key: &str, line: Line) -> Called {
    Called {
        key: key.to_string(),
        line: Some(line),
    }
}

/// A phone call log row as `SimCalls.log` gives it.
fn phone(id: i64, number: &str, date: i64, kind: &str, account: &str) -> Value {
    json!({ "id": id, "number": number, "date": date, "duration": 30, "type": kind, "accountId": account,
        "new": kind == "missed", "name": null })
}

/// A server row as `find#Calls` gives it.
fn server(id: &str, started: i64, numbers: &[&str], users: &[&str], role: &str) -> Value {
    json!({ "callSessionId": id, "outcome": if role == "caller" { "placed" } else { "answered" }, "role": role,
        "kind": if numbers.is_empty() { "direct" } else { "phone" }, "startedDate": started, "durationSeconds": 60,
        "unseen": false, "otherUserIdList": users, "otherNames": ["Server name"], "otherNumberList": numbers })
}

#[test]
fn a_posted_answer_reads_its_status_and_json() {
    let posted = Posted {
        status: 200,
        content_type: "application/json".to_string(),
        body: br#"{"blockedList":[]}"#.to_vec(),
    };
    assert!(posted.ok());
    assert_eq!(posted.json()["blockedList"], json!([]));
    let lost = Posted {
        status: 0,
        content_type: String::new(),
        body: Vec::new(),
    };
    assert!(!lost.ok());
    assert_eq!(lost.json(), Value::Null);
}

#[test]
fn the_built_crate_says_so_and_its_entry_points_answer_on_the_desktop() {
    let state = state(None);
    assert_eq!(state["built"], true);
    assert_eq!(state["held"], false);
    // no phone here: the role is not asked, and no SIM places a call
    assert_eq!(
        role_request(None, &json!({ "role": "dialer" })).unwrap(),
        json!({ "unavailable": true })
    );
    assert_eq!(lines(None, &json!({})).unwrap(), json!({ "simList": [] }));
    assert_eq!(
        call_log(Some("a"), &json!({})).unwrap(),
        json!({ "calls": [], "before": null })
    );
}

#[test]
fn a_moqui_call_is_offered_only_when_a_user_was_picked() {
    let sims = [sim(7, 2, "h7"), sim(3, 1, "h3")];
    let numbers = ["+18015550100".to_string()];
    assert_eq!(
        offered(&sims, &numbers, None),
        [
            Line::Sim(7),
            Line::Sim(3),
            Line::Number(Some("+18015550100".to_string()))
        ]
    );
    assert_eq!(offered(&sims, &numbers, Some("")), offered(&sims, &numbers, None));
    assert_eq!(offered(&[], &[], Some("EX_JOHN_DOE")), [Line::Moqui]);
    // the SIMs of the native code come by slot
    let listed =
        Sim::list_of(&json!([{ "subId": 7, "slot": 2 }, { "subId": 3, "slot": 1, "carrier": "Mint" }, { "slot": 3 }]));
    assert_eq!(listed.iter().map(|sim| sim.sub_id).collect::<Vec<_>>(), [3, 7]);
    assert_eq!(listed[0].carrier, "Mint");
}

#[test]
fn the_default_line_is_the_persons_latest_then_the_users_latest_then_the_first_sim() {
    let number = "+18015550100".to_string();
    let lines = offered(&[sim(3, 1, "h3"), sim(7, 2, "h7")], std::slice::from_ref(&number), None);
    let ana = vec!["tel:+18015550142".to_string()];
    let log = [
        called("tel:+18015550199", Line::Sim(3)),
        called("tel:+18015550142", Line::Sim(7)),
        called("tel:+18015550142", Line::Sim(3)),
    ];
    // the latest call with that person
    assert_eq!(default_line(&log, &ana, &lines), Some(Line::Sim(7)));
    // none with them: the user's latest call
    let bo = vec!["tel:+18015550111".to_string()];
    assert_eq!(default_line(&log, &bo, &lines), Some(Line::Sim(3)));
    // a provider call the server did not say the number of is the user's first number
    let provider = [called("tel:+18015550111", Line::Number(None))];
    assert_eq!(
        default_line(&provider, &bo, &lines),
        Some(Line::Number(Some(number.clone())))
    );
    // no log: the first SIM; no SIM: the first line offered
    assert_eq!(default_line(&[], &bo, &lines), Some(Line::Sim(3)));
    let numbers_only = offered(&[], std::slice::from_ref(&number), None);
    assert_eq!(default_line(&[], &bo, &numbers_only), Some(Line::Number(Some(number))));
    assert_eq!(default_line(&[], &bo, &[]), None);
}

#[test]
fn a_typed_number_never_defaults_to_a_moqui_call() {
    let lines = offered(&[sim(3, 1, "h3")], &[], None);
    // the user's latest call was a Moqui call, and the number typed is the same person's: not offered, so not chosen
    let log = [
        called("user:EX_JOHN_DOE", Line::Moqui),
        called("tel:+18015550142", Line::Moqui),
    ];
    let typed = vec!["tel:+18015550142".to_string()];
    assert_eq!(default_line(&log, &typed, &lines), Some(Line::Sim(3)));
    // picked as a user, the Moqui call is offered and is the person's latest
    let picked = offered(&[sim(3, 1, "h3")], &[], Some("EX_JOHN_DOE"));
    let john = vec!["user:EX_JOHN_DOE".to_string()];
    assert_eq!(default_line(&log, &john, &picked), Some(Line::Moqui));
}

#[test]
fn a_line_reads_from_its_json_and_back() {
    for line in [
        Line::Sim(3),
        Line::Number(Some("+18015550100".to_string())),
        Line::Number(None),
        Line::Moqui,
    ] {
        assert_eq!(Line::of(&line.to_json()), Some(line));
    }
    assert_eq!(Line::of(&json!({ "kind": "carrier" })), None);
    assert_eq!(Line::of(&json!({ "kind": "sim" })), None);
    assert_eq!(Line::of(&json!({ "kind": "number", "number": 5 })), None);
}

#[test]
fn numbers_are_keyed_as_one_person_however_written() {
    assert_eq!(plain_number("+1 (801) 555-0142"), "+18015550142");
    assert_eq!(plain_number("0044 20 7946 0000"), "+442079460000");
    assert_eq!(plain_number("555-0142"), "5550142");
    assert_eq!(plain_number(""), "");
    assert_eq!(number_key("+1 801 555 0142"), "tel:+18015550142");
    assert_eq!(number_key("  "), "private");
}

#[test]
fn the_merge_keeps_both_logs_newest_first_and_a_provider_and_a_sim_call_of_one_number_as_one_person() {
    let sims = [sim(3, 1, "h3"), sim(7, 2, "89014103211118510720")];
    let phone_rows = [
        phone(1, "+1 801 555 0142", 9_000, "in", "h3"),
        phone(2, "+18015550199", 7_000, "missed", "89014103211118510720"),
        phone(3, "", 4_000, "rejected", "7"),
    ];
    let server_rows = [
        server("CS1", 8_000, &["+18015550142"], &[], "caller"),
        server("CS2", 5_000, &[], &["EX_JOHN_DOE"], "callee"),
    ];
    let merged = merge(&server_rows, &phone_rows, &sims, None, 30);
    let keys: Vec<&str> = merged.calls.iter().map(|call| call.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "tel:+18015550142",
            "tel:+18015550142",
            "tel:+18015550199",
            "user:EX_JOHN_DOE",
            "private"
        ]
    );
    assert_eq!(merged.before, None, "neither side was full: the end of both");
    assert_eq!(merged.calls[0].source, Source::Phone);
    assert_eq!(merged.calls[0].line, Some(Line::Sim(3)));
    assert_eq!(merged.calls[1].source, Source::Server);
    assert_eq!(merged.calls[1].line, Some(Line::Number(None)));
    assert_eq!(merged.calls[1].direction, "out");
    // the call log names its SIM by the handle's id, or on some phones by the subscription id
    assert_eq!(merged.calls[2].line, Some(Line::Sim(7)));
    assert!(merged.calls[2].unseen);
    assert_eq!(merged.calls[3].line, Some(Line::Moqui));
    assert_eq!(merged.calls[4].line, Some(Line::Sim(7)));
    assert_eq!(merged.calls[4].outcome, "declined");

    let rows = groups(&merged.calls);
    assert_eq!(rows.len(), 4, "the two calls in a row of one number are one row");
    assert_eq!(rows[0]["count"], 2);
    assert_eq!(rows[0]["name"], "Server name");
    assert_eq!(rows[0]["calls"][0]["line"], json!({ "kind": "sim", "subId": 3 }));
    assert_eq!(rows[0]["calls"][1]["line"], json!({ "kind": "number", "number": null }));
    assert_eq!(rows[0]["calls"][1]["callSessionId"], "CS1");
    assert_eq!(rows[2]["userId"], "EX_JOHN_DOE");
    assert_eq!(rows[1]["unseen"], true);
}

#[test]
fn a_page_holds_the_rows_past_the_oldest_kept_for_the_next_page() {
    let sims = [sim(3, 1, "h3")];
    // the server's page is full and newer than most of the phone's: the phone's older rows wait
    let server_rows: Vec<Value> = (0..3)
        .map(|at| server(&format!("CS{at}"), 10_000 - at * 100, &["+18015550142"], &[], "caller"))
        .collect();
    let phone_rows: Vec<Value> = (0..3)
        .map(|at| phone(at, "+18015550199", 9_950 - at * 1_000, "in", "h3"))
        .collect();
    let first = merge(&server_rows, &phone_rows, &sims, None, 3);
    let times: Vec<i64> = first.calls.iter().map(|call| call.time).collect();
    assert_eq!(times, [10_000, 9_950, 9_900]);
    // the server's page was full at 9 800: that millisecond may go on past its fetch, so it comes again, all of it
    assert_eq!(first.before, Some(9_801));
    // the next page: each side's rows before it, those left out of the first page among them
    let server_next: Vec<Value> = server_rows
        .iter()
        .filter(|row| row["startedDate"].as_i64().unwrap() < 9_801)
        .cloned()
        .collect();
    let phone_next: Vec<Value> = phone_rows
        .iter()
        .filter(|row| row["date"].as_i64().unwrap() < 9_801)
        .cloned()
        .collect();
    let second = merge(&server_next, &phone_next, &sims, first.before, 3);
    let times: Vec<i64> = second.calls.iter().map(|call| call.time).collect();
    assert_eq!(times, [9_800, 8_950, 7_950]);
    assert_eq!(second.before, None);
    // rows of one millisecond on both sides of a side's fetch limit: the phone gave two of its three rows (500, 400; a
    // second 400 past its fetch), so 400 waits and comes again, both rows, in the next page
    let tied = [
        phone(1, "+1", 500, "in", ""),
        phone(2, "+2", 400, "in", ""),
        phone(3, "+3", 400, "in", ""),
    ];
    let page = merge(&[], &tied[..2], &sims, None, 2);
    assert_eq!(page.calls.iter().map(|call| call.time).collect::<Vec<_>>(), [500]);
    assert_eq!(page.before, Some(401));
    let next = merge(&[], &tied[1..], &sims, page.before, 2);
    assert_eq!(next.calls.len(), 2, "both rows of 400");
    // more of one millisecond than a page: kept as they came, and the page moves past them
    assert_eq!(next.before, Some(400));
    // neither side full but more than a page: the newest limit with the whole of the oldest kept one's millisecond
    let server_rows = [
        server("CS1", 1_000, &["+1"], &[], "caller"),
        server("CS2", 990, &["+2"], &[], "caller"),
        server("CS3", 990, &["+3"], &[], "caller"),
    ];
    let phone_rows = [phone(1, "+4", 995, "in", ""), phone(2, "+5", 980, "in", "")];
    let page = merge(&server_rows, &phone_rows, &sims, None, 4);
    assert_eq!(
        page.calls.iter().map(|call| call.time).collect::<Vec<_>>(),
        [1_000, 995, 990, 990]
    );
    assert_eq!(page.before, Some(990));
    let page = merge(&server_rows[..2], &phone_rows, &sims, None, 3);
    assert_eq!(
        page.calls.iter().map(|call| call.time).collect::<Vec<_>>(),
        [1_000, 995, 990]
    );
    assert_eq!(page.before, Some(990));
    // a row at or after before is not this page's
    assert!(merge(&[], &tied, &sims, Some(400), 10).calls.is_empty());
}

#[test]
fn the_dialers_lines_default_from_the_merged_log() {
    let sims = [sim(3, 1, "h3"), sim(7, 2, "h7")];
    let phone_rows = [phone(1, "+18015550142", 9_000, "out", "h7")];
    let args = json!({ "for": "dial", "numbers": ["+18015550100"], "person": { "number": "+1 801 555 0142" },
        "serverCalls": [server("CS1", 8_000, &["+18015550142"], &[], "caller")] });
    let answer = dial_lines(&sims, &phone_rows, &args);
    assert_eq!(answer["defaultLine"], json!({ "kind": "sim", "subId": 7 }));
    assert_eq!(answer["lineList"].as_array().unwrap().len(), 3);
    assert_eq!(answer["simList"][0]["subId"], 3);
    let john = json!({ "for": "dial", "numbers": [], "person": { "userId": "EX_JOHN_DOE" },
        "serverCalls": [server("CS2", 9_500, &[], &["EX_JOHN_DOE"], "caller")] });
    let answer = dial_lines(&sims, &phone_rows, &john);
    assert_eq!(answer["defaultLine"], json!({ "kind": "moqui" }));
    assert_eq!(
        answer["lineList"].as_array().unwrap().last().unwrap(),
        &json!({ "kind": "moqui" })
    );
}

#[test]
fn the_host_places_no_call_without_a_number_or_a_line_and_leaves_the_rest_to_the_page() {
    assert_eq!(dial_number(" +1 (801) 555-0142 "), Some("+18015550142".to_string()));
    assert_eq!(dial_number("*67 911"), Some("*67911".to_string()));
    assert_eq!(dial_number("1-800-FLOWERS"), None);
    assert_eq!(dial_number("#"), None);
    assert_eq!(dial_number("1+2"), None);
    let reason = |args: Value| dial(None, &args).unwrap()["reason"].clone();
    assert_eq!(reason(json!({ "number": "abc" })), "noNumber");
    assert_eq!(reason(json!({})), "noNumber");
    assert_eq!(
        reason(json!({ "number": "911", "line": { "kind": "pigeon" } })),
        Value::Null
    );
    assert_eq!(
        dial(
            None,
            &json!({ "number": "+18015550142", "line": { "kind": "number", "number": "+18015550100" } })
        )
        .unwrap(),
        json!({ "state": "goOn" })
    );
    assert_eq!(
        dial(None, &json!({ "number": "+18015550142", "line": { "kind": "moqui" } })).unwrap(),
        json!({ "state": "goOn" })
    );
    // the desktop has no SIM, and no call screen
    assert_eq!(
        dial(
            None,
            &json!({ "number": "+18015550142", "line": { "kind": "sim", "subId": 3 } })
        )
        .unwrap(),
        json!({ "state": "refused", "emergency": false, "reason": "noSim" })
    );
    assert_eq!(reason(json!({ "open": "callScreen" })), "noCall");
}

/// The emergency rule (plans/archive/Comms-Messaging2.md §3, Emergency numbers): whatever line was picked, a bad one or none,
/// the number reaches the native `place`, whose emergency check comes before anything else; a line that does not parse
/// is no SIM. Only a SIM line of a dial number carries its subscription.
#[test]
fn an_emergency_number_reaches_place_with_any_line_a_bad_line_or_none() {
    let placed = |args: Value| {
        let mut seen = None;
        let answer = dial_with(&args, |number, sub_id| {
            seen = Some((number.to_string(), sub_id));
            Ok(json!({ "state": "placed", "emergency": true }).to_string())
        })
        .unwrap();
        assert_eq!(answer["state"], "placed", "{args}");
        seen.unwrap()
    };
    for line in [
        Value::Null,
        json!({ "kind": "sim", "subId": -3 }),
        json!({ "kind": "sim" }),
        json!({ "kind": "pigeon" }),
        json!("SIM 1"),
        json!({ "kind": "number", "number": "+18015550100" }),
        json!({ "kind": "moqui" }),
    ] {
        for number in ["911", "112", " 1 1 2 ", "000"] {
            let (seen, sub_id) = placed(json!({ "number": number, "line": line }));
            assert_eq!(seen, number.replace(' ', ""));
            assert_eq!(sub_id, -1, "{line}");
        }
    }
    assert_eq!(placed(json!({ "number": "911" })).1, -1);
    // a SIM line keeps its subscription: SimCalls.place still checks the number first
    assert_eq!(
        placed(json!({ "number": "112", "line": { "kind": "sim", "subId": 3 } })).1,
        3
    );
    // a text that is not a dial number still reaches place, never on a SIM, and its goOn is noNumber
    let (seen, sub_id) = placed(json!({ "number": "SOS 112", "line": { "kind": "sim", "subId": 3 } }));
    assert_eq!((seen.as_str(), sub_id), ("SOS 112", -1));
    let named = dial_with(&json!({ "number": "Ana" }), |_, _| {
        Ok(json!({ "state": "goOn" }).to_string())
    })
    .unwrap();
    assert_eq!(named["reason"], "noNumber");
    // Android refused (no CALL_PHONE without the role): the phone's own dialer opened with the number, which the page shows
    let dialer = dial_with(&json!({ "number": "112" }), |_, _| {
        Ok(json!({ "state": "dialer", "emergency": true }).to_string())
    })
    .unwrap();
    assert_eq!(dialer["state"], "dialer");
}

/// The Dialer's long 1 (`sim_dial` with `{voicemail: true}`): the SIM's voicemail on the SIM line picked, else on the
/// default voice SIM (-1); never the number the page sent, and never `place` with it.
#[test]
fn the_long_1_calls_the_voicemail_of_the_sim_line_picked_or_the_default_sim() {
    let called = |args: Value| {
        let mut seen = None;
        let answer = voicemail_with(&args, |sub_id| {
            seen = Some(sub_id);
            Ok(json!({ "state": "placed", "emergency": false, "reason": null }).to_string())
        })
        .unwrap();
        assert_eq!(answer["state"], "placed", "{args}");
        seen.unwrap()
    };
    assert_eq!(
        called(json!({ "voicemail": true, "line": { "kind": "sim", "subId": 2 } })),
        2
    );
    for line in [
        Value::Null,
        json!({ "kind": "sim", "subId": -1 }),
        json!({ "kind": "number", "number": "+18015550100" }),
        json!({ "kind": "moqui" }),
        json!("SIM 1"),
    ] {
        assert_eq!(
            called(json!({ "voicemail": true, "line": line, "number": "+18015550142" })),
            -1,
            "{line}"
        );
    }
    // the SIM has none: the page says so
    let none = voicemail_with(&json!({ "voicemail": true }), |_| {
        Ok(json!({ "state": "refused", "emergency": false, "reason": "noVoicemail" }).to_string())
    })
    .unwrap();
    assert_eq!(none["reason"], "noVoicemail");
    assert!(voicemail_with(&json!({ "voicemail": true }), |_| Ok("not json".to_string())).is_err());
    // the desktop has no SIM
    assert_eq!(dial(None, &json!({ "voicemail": true })).unwrap()["reason"], "noSim");
}

/// The emergency rule over voicemail (plans/archive/Comms-Messaging2.md §3, Emergency numbers): anything typed goes to `place`,
/// whose emergency check comes first, whatever else came with it; `voicemail` is asked only with no number.
#[test]
fn a_number_with_voicemail_still_reaches_place_and_voicemail_needs_no_number() {
    for number in ["911", " 112 ", "+18015550142"] {
        let mut placed = None;
        let answer = dial_or_voicemail(
            &json!({ "voicemail": true, "number": number, "line": { "kind": "sim", "subId": 2 } }),
            |number, _| {
                placed = Some(number.to_string());
                Ok(json!({ "state": "placed", "emergency": true }).to_string())
            },
            |_| panic!("voicemail with a number typed: {number}"),
        )
        .unwrap();
        assert_eq!(answer["state"], "placed");
        assert_eq!(placed.as_deref(), Some(number.trim()));
    }
    // a JSON number, not a text: typed all the same, and placed as its digits
    for args in [json!({ "voicemail": true, "number": 911 }), json!({ "number": 112 })] {
        let mut placed = None;
        dial_or_voicemail(
            &args,
            |number, _| {
                placed = Some(number.to_string());
                Ok(json!({ "state": "placed", "emergency": true }).to_string())
            },
            |_| panic!("voicemail with a number sent: {args}"),
        )
        .unwrap();
        assert_eq!(placed.as_deref(), Some(args["number"].to_string().as_str()), "{args}");
    }
    for args in [
        json!({ "voicemail": true }),
        json!({ "voicemail": true, "number": "  " }),
        json!({ "voicemail": true, "number": null }),
    ] {
        let mut asked = false;
        dial_or_voicemail(
            &args,
            |number, _| panic!("place with no number: {number:?}"),
            |_| {
                asked = true;
                Ok(json!({ "state": "placed" }).to_string())
            },
        )
        .unwrap();
        assert!(asked, "{args}");
    }
    // without voicemail, as before
    let mut placed = false;
    dial_or_voicemail(
        &json!({ "number": "911" }),
        |_, _| {
            placed = true;
            Ok(json!({ "state": "placed", "emergency": true }).to_string())
        },
        |_| panic!("voicemail not asked for"),
    )
    .unwrap();
    assert!(placed);
}

#[test]
fn the_screening_refuses_a_blocked_number_and_silences_unknown_callers_only_when_asked() {
    let none = Screening::default();
    let blocked = Screening {
        blocked: true,
        silence_unknown: false,
    };
    let silent = Screening {
        blocked: false,
        silence_unknown: true,
    };
    assert_eq!(look(Some(none), "+18015550142", false), Look::Allow);
    assert_eq!(look(Some(blocked), "+18015550142", false), Look::Block);
    assert_eq!(look(Some(silent), "+18015550142", false), Look::AskKnown);
    assert_eq!(look(Some(silent), "", false), Look::Silence);
    assert_eq!(look(Some(none), "", false), Look::Allow);
    // no copy (the library did not load): every call rings
    assert_eq!(look(None, "+18015550142", false), Look::Allow);
    assert_eq!(verdict(Look::AskKnown, true), Verdict::Allow);
    assert_eq!(verdict(Look::AskKnown, false), Verdict::Silence);
    assert_eq!(verdict(Look::Block, true), Verdict::Block);
    assert_eq!(
        [Look::Allow, Look::Block, Look::AskKnown, Look::Silence].map(Look::code),
        [0, 1, 2, 3]
    );
    // the desktop has no host: every call rings
    assert_eq!(screen_number("+18015550142", false), Look::Allow);
}

/// An emergency callback, or any call within 30 minutes of an emergency call, rings: a Blocked prefix or Silence unknown
/// callers never holds the emergency centre's callback.
#[test]
fn an_emergency_callback_always_rings() {
    let both = Screening {
        blocked: true,
        silence_unknown: true,
    };
    assert_eq!(look(Some(both), "+18015550142", true), Look::Allow);
    assert_eq!(look(Some(both), "", true), Look::Allow);
    assert_eq!(look(Some(both), "+18015550142", false), Look::Block);
    let made = 1_700_000_000_000_i64;
    assert!(in_emergency_window(made, made));
    assert!(in_emergency_window(made, made + 29 * 60_000));
    assert!(!in_emergency_window(made, made + 30 * 60_000));
    assert!(
        !in_emergency_window(made, made - 1),
        "a clock set back is not the window"
    );
    assert!(!in_emergency_window(0, made));
}

#[test]
fn the_page_is_told_a_carrier_calls_state_only_in_its_own_words() {
    let told = told_call(
        &json!({ "state": "active", "startedMs": 1_700_000_000_000_i64, "name": "Ana\u{0}\nB",
        "number": "+1 801 555 0142", "count": 40, "emergency": true, "extra": "x" }),
    )
    .unwrap();
    assert_eq!(
        told,
        json!({ "state": "active", "startedMs": 1_700_000_000_000_i64, "name": "AnaB", "number": "+18015550142",
            "count": 10, "emergency": true })
    );
    assert_eq!(told_call(&json!({ "state": "exploded" })), None);
    assert_eq!(told_call(&json!({})), None);
    assert_eq!(
        told_call(&json!({ "state": "none" })).unwrap()["startedMs"],
        Value::Null
    );
}
