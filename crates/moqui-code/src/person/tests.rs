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

//! K6f server gates (plan 08 §12, P8s): secret requests, guest share, voice, usage and keybindings.

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use super::secret::{answer, consume, request, revoke_run, tool_result, Answer, Ask};
use super::{guest, keybindings, usage, voice, Refusal, MESSAGE, PART, RUN, SECRET_SOURCE, VOICE_MODEL};
use crate::delegate::grant::Principal;
use crate::support::{stamp, text_of};

const T: i64 = 1_800_000_000_000;
const OWNER: &str = "A";

fn facade() -> EntityFacade {
    crate::state_lease::tests::facade()
}

fn send(facade: &EntityFacade, user: &str, id: &str, mut command: serde_json::Value) -> serde_json::Value {
    command["commandId"] = json!(id);
    command["threadId"] = json!("C1");
    crate::command::dispatch(facade, user, &command, false)
        .map(|r| r.result)
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
}

/// A harness thread `C1` of `OWNER` with one run; returns the run ID.
fn thread_with_run(facade: &EntityFacade) -> String {
    send(
        facade,
        OWNER,
        "c-create",
        json!({"type": "thread.create", "title": "t", "modelSelection": {"instanceId": "codex", "model": "m"}}),
    );
    let result = send(
        facade,
        OWNER,
        "c-run",
        json!({"type": "message.dispatch", "text": "hello"}),
    );
    result["runId"].as_str().unwrap().to_string()
}

fn runs(facade: &EntityFacade) -> usize {
    facade
        .find(RUN)
        .unwrap()
        .disable_authz()
        .list()
        .unwrap()
        .into_values()
        .len()
}

fn ui(user: &str) -> Principal {
    Principal::UserInterface { user_id: user.into() }
}

fn ask<'a>(run_id: &'a str, client: &'a str, delivery: &'a str) -> Ask<'a> {
    Ask {
        run_id,
        client_request_id: client,
        label: "Deploy token",
        reason: "push the release",
        fields: &["token"],
        delivery,
    }
}

#[test]
fn p8s_secret_requests_are_user_only_one_use_and_hold_no_value() {
    let facade = facade();
    let run = thread_with_run(&facade);
    // legacy file delivery is refused
    assert_eq!(
        request(&facade, &ask(&run, "q1", "file"), T).unwrap(),
        Err(Refusal::Unsupported)
    );
    let first = request(&facade, &ask(&run, "q1", "ref"), T).unwrap().unwrap();
    assert!(!first.replayed);
    let again = request(&facade, &ask(&run, "q1", "ref"), T + 1).unwrap().unwrap();
    assert!(again.replayed);
    assert_eq!(again.request_id, first.request_id);
    // a runner, an API key or a peer may not answer
    let save = Answer::Save {
        vault_item_ref: "vault:item-1",
    };
    let run_principal = Principal::Run { run_id: run.clone() };
    assert_eq!(
        answer(&facade, &run_principal, &first.request_id, &save, T).unwrap(),
        Err(Refusal::UserOnly)
    );
    let key = Principal::ApiKey { user_id: OWNER.into() };
    assert_eq!(
        answer(&facade, &key, &first.request_id, &save, T).unwrap(),
        Err(Refusal::UserOnly)
    );
    assert_eq!(
        answer(&facade, &ui("B"), &first.request_id, &save, T).unwrap(),
        Err(Refusal::Forbidden)
    );
    // the owner saves; the reference goes to the tool once and the UI sees status only
    let saved = answer(&facade, &ui(OWNER), &first.request_id, &save, T)
        .unwrap()
        .unwrap();
    let secret_ref = saved.secret_ref.clone().unwrap();
    assert_eq!(saved.to_json(), json!({"status": "saved"}));
    assert_eq!(tool_result(&saved)["secretRef"], json!(secret_ref));
    assert_eq!(
        answer(&facade, &ui(OWNER), &first.request_id, &save, T).unwrap(),
        Err(Refusal::Decided)
    );
    let row = facade
        .find(super::SECRET_REQUEST)
        .unwrap()
        .eq("requestId", Value::string(&first.request_id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert!(text_of(&row, "secretRef").is_none());
    assert_ne!(text_of(&row, "secretRefHash").as_deref(), Some(secret_ref.as_str()));
    // consume is bound to the run, replays by receipt and is spent for a new operation
    assert_eq!(
        consume(&facade, "other", &secret_ref, "push", "r1", T).unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        consume(&facade, &run, &secret_ref, "push", "r1", T).unwrap().unwrap(),
        "vault:item-1"
    );
    assert_eq!(
        consume(&facade, &run, &secret_ref, "push", "r1", T + 5)
            .unwrap()
            .unwrap(),
        "vault:item-1"
    );
    assert_eq!(
        consume(&facade, &run, &secret_ref, "tag", "r2", T + 5).unwrap(),
        Err(Refusal::Spent)
    );
    // decline gives no reference
    let second = request(&facade, &ask(&run, "q2", "ref"), T).unwrap().unwrap();
    let declined = answer(&facade, &ui(OWNER), &second.request_id, &Answer::Decline, T)
        .unwrap()
        .unwrap();
    assert_eq!(declined.secret_ref, None);
    assert_eq!(tool_result(&declined), json!({"status": "declined"}));
    // a reference must be the acting user's own source
    for (id, owner) in [("src-a", OWNER), ("src-b", "B")] {
        let mut src = facade.make_value(SECRET_SOURCE).unwrap();
        src.set("secretSourceId", Value::string(id));
        src.set("kindEnumId", Value::string("vault"));
        src.set("ownerUserId", Value::string(owner));
        src.set("vaultItemRef", Value::string(format!("vault:{id}")));
        src.create(&facade).unwrap();
    }
    let third = request(&facade, &ask(&run, "q3", "ref"), T).unwrap().unwrap();
    let peer = Answer::Reference {
        secret_source_id: "src-b",
    };
    assert_eq!(
        answer(&facade, &ui(OWNER), &third.request_id, &peer, T).unwrap(),
        Err(Refusal::Forbidden)
    );
    let own = Answer::Reference {
        secret_source_id: "src-a",
    };
    let referenced = answer(&facade, &ui(OWNER), &third.request_id, &own, T)
        .unwrap()
        .unwrap();
    assert_eq!(referenced.status, "referenced");
    // expiry: a late answer, a late replay and a late consume all fail
    let fourth = request(&facade, &ask(&run, "q4", "ref"), T).unwrap().unwrap();
    let late = T + super::secret::REQUEST_TTL_MS;
    assert_eq!(
        answer(&facade, &ui(OWNER), &fourth.request_id, &save, late).unwrap(),
        Err(Refusal::Expired)
    );
    assert_eq!(
        request(&facade, &ask(&run, "q4", "ref"), late).unwrap(),
        Err(Refusal::Expired)
    );
    let unused = referenced.secret_ref.unwrap();
    let ref_late = T + super::secret::REF_TTL_MS;
    assert_eq!(
        consume(&facade, &run, &unused, "x", "r", ref_late).unwrap(),
        Err(Refusal::Expired)
    );
    // revoke cancels what is still open
    let fifth = request(&facade, &ask(&run, "q5", "ref"), T).unwrap().unwrap();
    let fifth_ref = answer(&facade, &ui(OWNER), &fifth.request_id, &save, T)
        .unwrap()
        .unwrap()
        .secret_ref
        .unwrap();
    assert!(revoke_run(&facade, &run, T + 1).unwrap() >= 2);
    assert_eq!(
        consume(&facade, &run, &fifth_ref, "x", "r", T + 2).unwrap(),
        Err(Refusal::Revoked)
    );
}

fn add_message(facade: &EntityFacade, id: &str, seq: i64, role: &str, parts: &[(&str, &str, Option<&str>)]) {
    let mut msg = facade.make_value(MESSAGE).unwrap();
    msg.set("agentMessageId", Value::string(id));
    msg.set("conversationId", Value::string("C1"));
    msg.set("messageSeq", Value::I64(seq));
    msg.set("role", Value::string(role));
    msg.set("createdDate", stamp(T));
    msg.create(facade).unwrap();
    for (n, (kind, text, meta)) in parts.iter().enumerate() {
        let mut part = facade.make_value(PART).unwrap();
        part.set("agentMessageId", Value::string(id));
        part.set("partSeq", Value::I64(i64::try_from(n).unwrap() + 1));
        part.set("partKindEnumId", Value::string(*kind));
        part.set("textValue", Value::string(*text));
        if *kind == "AgpkFile" {
            part.set("fileName", Value::string("notes.txt"));
            part.set("fileLocation", Value::string(format!("dbresource://{id}/{n}")));
        }
        if let Some(meta) = meta {
            part.set("metadataJson", Value::string(*meta));
        }
        part.create(facade).unwrap();
    }
}

#[test]
fn p8s_guest_share_redeems_once_filters_output_and_only_the_owner_starts_runs() {
    let facade = facade();
    thread_with_run(&facade);
    assert_eq!(guest::create(&facade, OWNER, "C1", T).unwrap(), Err(Refusal::Disabled));
    crate::settings::set_server(&facade, "guestSharingEnabled", &json!(true), "A").unwrap();
    assert_eq!(guest::create(&facade, "B", "C1", T).unwrap(), Err(Refusal::Forbidden));
    let share = guest::create(&facade, OWNER, "C1", T).unwrap().unwrap();
    let id = share.share_id.clone();
    assert_eq!(
        guest::redeem(&facade, &format!("{id}.wrong"), "br1", T).unwrap(),
        Err(Refusal::NotFound)
    );
    assert_eq!(guest::redeem(&facade, &share.token, "br1", T).unwrap().unwrap(), id);
    assert_eq!(guest::redeem(&facade, &share.token, "br1", T + 1).unwrap().unwrap(), id);
    assert_eq!(
        guest::redeem(&facade, &share.token, "br2", T + 1).unwrap(),
        Err(Refusal::Spent)
    );
    // projection: tool and run-only output become placeholders
    add_message(
        &facade,
        "M1",
        101,
        "assistant",
        &[
            ("AgpkText", "visible", None),
            ("AgpkToolCall", "rm -rf secret", None),
            ("AgpkText", "private", Some(r#"{"runOnly":true}"#)),
            ("AgpkFile", "", None),
        ],
    );
    let view = guest::projection(&facade, &id, "br1", T).unwrap().unwrap();
    let parts = &view.iter().find(|m| m["messageId"] == "M1").unwrap()["parts"];
    assert_eq!(parts[0], json!({"kind": "text", "text": "visible"}));
    assert_eq!(parts[1], json!({"kind": guest::PLACEHOLDER}));
    assert_eq!(parts[2], json!({"kind": guest::PLACEHOLDER}));
    assert_eq!(parts[3]["kind"], "file");
    assert!(!view
        .to_vec()
        .iter()
        .any(|m| m.to_string().contains("rm -rf") || m.to_string().contains("private")));
    assert_eq!(
        guest::projection(&facade, &id, "br2", T).unwrap(),
        Err(Refusal::Forbidden)
    );
    // attachment reads: only a visible file of the shared thread
    assert!(guest::attachment(&facade, &id, "br1", "M1", "4", T).unwrap().is_ok());
    assert_eq!(
        guest::attachment(&facade, &id, "br1", "M1", "2", T).unwrap(),
        Err(Refusal::NotFound)
    );
    assert_eq!(
        guest::attachment(&facade, &id, "br2", "M1", "4", T).unwrap(),
        Err(Refusal::Forbidden)
    );
    // stream scope: this thread only
    assert!(guest::stream_scope(&facade, &id, "br1", "C1", T).unwrap());
    assert!(!guest::stream_scope(&facade, &id, "br1", "C2", T).unwrap());
    // one pending draft; Dismiss starts nothing; a repeated Send starts one run
    let before = runs(&facade);
    let draft = guest::submit(&facade, &id, "br1", "please check", &[], T)
        .unwrap()
        .unwrap();
    assert_eq!(
        guest::submit(&facade, &id, "br1", "again", &[], T).unwrap(),
        Err(Refusal::Conflict)
    );
    guest::dismiss(&facade, OWNER, &draft, T).unwrap().unwrap();
    assert_eq!(runs(&facade), before);
    let draft = guest::submit(&facade, &id, "br1", "run the tests", &[], T)
        .unwrap()
        .unwrap();
    assert_eq!(guest::send(&facade, "B", &draft, T).unwrap(), Err(Refusal::Forbidden));
    let run = guest::send(&facade, OWNER, &draft, T).unwrap().unwrap();
    assert_eq!(guest::send(&facade, OWNER, &draft, T + 1).unwrap().unwrap(), run);
    assert_eq!(runs(&facade), before + 1);
    assert_eq!(
        guest::dismiss(&facade, OWNER, &draft, T).unwrap(),
        Err(Refusal::Decided)
    );
    // ending the share stops reads and streams; a session also expires
    guest::end(&facade, OWNER, &id, T + 2).unwrap().unwrap();
    assert!(!guest::stream_scope(&facade, &id, "br1", "C1", T + 3).unwrap());
    assert_eq!(
        guest::projection(&facade, &id, "br1", T + 3).unwrap(),
        Err(Refusal::Revoked)
    );
    let next = guest::create(&facade, OWNER, "C1", T).unwrap().unwrap();
    guest::redeem(&facade, &next.token, "br9", T).unwrap().unwrap();
    let after = T + guest::SESSION_TTL_MS;
    assert_eq!(
        guest::projection(&facade, &next.share_id, "br9", after).unwrap(),
        Err(Refusal::Expired)
    );
}

#[test]
fn p8s_voice_streams_expire_models_need_admin_and_language_is_per_user() {
    let facade = facade();
    thread_with_run(&facade);
    assert_eq!(
        voice::clean_transcript("  hello [BLANK_AUDIO]\n world  (silence) "),
        "hello world"
    );
    // preference scope
    assert_eq!(voice::language(&facade, OWNER).unwrap(), "en");
    assert_eq!(
        voice::set_language(&facade, OWNER, "B", "de").unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        voice::set_language(&facade, OWNER, OWNER, "Deutsch").unwrap(),
        Err(Refusal::Invalid("language"))
    );
    voice::set_language(&facade, OWNER, OWNER, "de-DE").unwrap().unwrap();
    assert_eq!(voice::language(&facade, OWNER).unwrap(), "de-DE");
    assert_eq!(voice::language(&facade, "B").unwrap(), "en");
    // upload: owner only, engine gets the language, text comes back clean
    let engine = |audio: &[u8], lang: &str| -> Result<String, String> {
        Ok(format!("[MUSIC] {} bytes  in {lang}", audio.len()))
    };
    assert_eq!(
        voice::upload(&facade, "B", "C1", b"abc", &engine).unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        voice::upload(&facade, OWNER, "C1", b"", &engine).unwrap(),
        Err(Refusal::Invalid("audio"))
    );
    assert_eq!(
        voice::upload(&facade, OWNER, "C1", b"abc", &engine).unwrap().unwrap(),
        "3 bytes in de-DE"
    );
    // streaming grants expire and end
    let grant = voice::open_stream(&facade, OWNER, "C1", T).unwrap().unwrap();
    assert!(voice::deliver(&facade, &grant.grant_id, OWNER, T + 1).unwrap());
    assert!(!voice::deliver(&facade, &grant.grant_id, "B", T + 1).unwrap());
    assert!(!voice::deliver(&facade, &grant.grant_id, OWNER, T + voice::STREAM_TTL_MS).unwrap());
    let other = voice::open_stream(&facade, OWNER, "C1", T).unwrap().unwrap();
    voice::end_stream(&facade, &other.grant_id, OWNER, T + 1)
        .unwrap()
        .unwrap();
    assert!(!voice::deliver(&facade, &other.grant_id, OWNER, T + 2).unwrap());
    // model management
    for (key, state) in [("small", "installed"), ("large", "downloading")] {
        let mut row = facade.make_value(VOICE_MODEL).unwrap();
        row.set("modelKey", Value::string(key));
        row.set("stateEnumId", Value::string(state));
        row.set("tierEnumId", Value::string("cpu"));
        row.create(&facade).unwrap();
    }
    assert_eq!(
        voice::select_model(&facade, false, "small").unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        voice::select_model(&facade, true, "large").unwrap(),
        Err(Refusal::Invalid("state"))
    );
    voice::select_model(&facade, true, "small").unwrap().unwrap();
    let models = voice::models(&facade).unwrap();
    assert_eq!(models.iter().filter(|m| m["selected"] == json!(true)).count(), 1);
}

fn day<'a>(date: &'a str, model: &'a str, account: &'a str, input: i64, cost: Option<f64>) -> usage::Day<'a> {
    usage::Day {
        date,
        host_instance_id: "local",
        driver: "codex",
        model,
        account_key: account,
        tokens: [input, 0, 0, input / 2, 0],
        cost,
    }
}

#[test]
fn p8s_usage_history_imports_retains_isolates_and_continues_once() {
    let facade = facade();
    let run = thread_with_run(&facade);
    for user in [OWNER, "B"] {
        let mut row = facade.make_value(super::PROVIDER_ACCOUNT).unwrap();
        row.set("providerInstanceId", Value::string("codex"));
        row.set("userId", Value::string(user));
        row.create(&facade).unwrap();
    }
    let a = usage::account_key("codex", OWNER);
    let b = usage::account_key("codex", "B");
    // 2027-01-15 is after T; old days fall outside the retention
    let now = 1_800_000_000_000 + 30 * 86_400_000;
    crate::settings::set_server(&facade, "usageHistoryRetentionDays", &json!(40), "A").unwrap();
    let days = [
        day("2027-01-20", "m1", &a, 1000, Some(0.5)),
        day("2027-01-21", "m1", &b, 4000, Some(2.0)),
        day("2026-11-01", "m1", &a, 9999, None),
    ];
    let imported = usage::import_daily(&facade, &days, now).unwrap().unwrap();
    assert_eq!(imported.written, 2);
    // a repeated day replaces, not adds
    let again = usage::import_daily(&facade, &[day("2027-01-20", "m1", &a, 2000, Some(1.0))], now)
        .unwrap()
        .unwrap();
    assert_eq!(again.written, 1);
    let mine = usage::summary(&facade, OWNER, false, 0).unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["inputTokens"], 2000);
    assert_eq!(mine[0]["costPerMillionTokens"], json!(1.0 * 1_000_000.0 / 3000.0));
    let all = usage::summary(&facade, "admin", true, 0).unwrap();
    assert_eq!(all[0]["inputTokens"], 6000);
    assert!(usage::summary(&facade, "C", false, 0).unwrap().is_empty());
    assert_eq!(
        usage::import_daily(&facade, &[day("bad", "m", &a, 1, None)], now).unwrap(),
        Err(Refusal::Invalid("day"))
    );
    // retention prunes a day once it ages out
    let later = now + 45 * 86_400_000;
    assert_eq!(usage::import_daily(&facade, &[], later).unwrap().unwrap().pruned, 2);
    // continuation waits for the reset, then starts once
    assert_eq!(
        usage::continuation(&facade, OWNER, &run, T).unwrap(),
        Err(Refusal::Invalid("limit"))
    );
    let mut row = facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&run))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    row.set("limitResetDate", stamp(T + 1000));
    row.update(&facade).unwrap();
    assert_eq!(
        usage::continuation(&facade, "B", &run, T + 2000).unwrap(),
        Err(Refusal::Forbidden)
    );
    assert_eq!(
        usage::continuation(&facade, OWNER, &run, T).unwrap(),
        Err(Refusal::NotYet)
    );
    let before = runs(&facade);
    let next = usage::continuation(&facade, OWNER, &run, T + 2000).unwrap().unwrap();
    assert_eq!(
        usage::continuation(&facade, OWNER, &run, T + 3000).unwrap().unwrap(),
        next
    );
    assert_eq!(runs(&facade), before + 1);
    let next_row = facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&next))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&next_row, "continuationOfRunId").as_deref(), Some(run.as_str()));
}

#[test]
fn p8s_keybindings_and_settings_reject_malformed_and_cross_user_writes() {
    let facade = facade();
    let good = json!([{"key": "mod+k", "command": "commandPalette.toggle"}, {"key": "mod+j", "command": "-terminal.toggle", "when": "terminalFocus"}]);
    assert_eq!(
        keybindings::set(&facade, OWNER, "B", &good).unwrap(),
        Err(Refusal::Forbidden)
    );
    for bad in [
        json!({"key": "x"}),
        json!([{"key": "", "command": "a"}]),
        json!([{"key": "x", "command": "rm -rf"}]),
        json!([{"key": "x", "command": "a", "extra": 1}]),
        json!([{"key": "x", "command": "a", "when": 3}]),
        serde_json::Value::Array(vec![json!({"key": "x", "command": "a"}); keybindings::MAX_RULES + 1]),
        serde_json::Value::Array(vec![json!({"key": "x", "command": "a".repeat(120)}); 40]),
    ] {
        assert!(keybindings::set(&facade, OWNER, OWNER, &bad).unwrap().is_err(), "{bad}");
    }
    assert_eq!(keybindings::get(&facade, OWNER).unwrap(), json!([]));
    keybindings::set(&facade, OWNER, OWNER, &good).unwrap().unwrap();
    assert_eq!(keybindings::get(&facade, OWNER).unwrap(), good);
    assert_eq!(keybindings::get(&facade, "B").unwrap(), json!([]));
    // server settings refuse malformed values
    use crate::settings::{check, Kind};
    assert!(check(Kind::Server, "usageHistoryRetentionDays", &json!(0)).is_err());
    assert!(check(Kind::Server, "guestSharingEnabled", &json!("yes")).is_err());
    assert!(check(Kind::Server, "usageHistoryRetentionDays", &json!(30)).is_ok());
}
