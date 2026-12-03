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

use moqui_client::account::Account;
use serde_json::{json, Value};

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn asked(id: &str) -> Asked {
    Asked {
        account: Account {
            id: id.to_string(),
            server: format!("https://{id}.example.com"),
            username: "joe".to_string(),
            ..Default::default()
        },
        key: format!("key-{id}"),
        comms_root: "/qapps/BasicComms".to_string(),
    }
}

/// What a server answers a post.
type Answered = Result<(u16, Value), String>;

/// Answers each account's server from a table.
struct Servers(Vec<(&'static str, Answered)>);

impl Poster for Servers {
    fn post(&self, account: &Account, key: &str, path: &str, form: &[(&str, &str)]) -> Result<(u16, Value), String> {
        assert_eq!(
            (key, path, form.len()),
            (format!("key-{}", account.id).as_str(), SCREENING_PATH, 0)
        );
        self.0
            .iter()
            .find(|(id, _)| *id == account.id)
            .map_or(Err("no answer".to_string()), |(_, answer)| answer.clone())
    }
}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-mobile-screening-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn numbers_are_made_e164_and_entries_are_numbers_or_prefixes() {
    assert_eq!(e164("+1 (555) 123-4567").as_deref(), Some("+15551234567"));
    assert_eq!(e164("0044 7700 900123").as_deref(), Some("+447700900123"));
    assert_eq!(e164("+44.7700.900123").as_deref(), Some("+447700900123"));
    // a national number, a short code, letters: the phone makes them E.164 first, or they match nothing
    for number in ["5551234567", "72345", "+0123", "+1", "+1234567890123456", "AMAZON", ""] {
        assert_eq!(e164(number), None, "{number}");
    }
    assert_eq!(entry("+1555*").as_deref(), Some("+1555*"));
    assert_eq!(entry(" +1 555 123 4567 ").as_deref(), Some("+15551234567"));
    for raw in ["1555*", "+*", "+12345678901234567*", "+1-555*", "x:amazon"] {
        assert_eq!(entry(raw), None, "{raw}");
    }
    assert!(matches("+1555*", "+15551234567"));
    assert!(!matches("+1555*", "+15561234567"));
    assert!(matches("+15551234567", "+15551234567"));
    assert!(!matches("+15551234567", "+155512345678"));
}

#[test]
fn a_number_on_any_signed_in_accounts_list_is_blocked_and_unknown_callers_silenced_by_any() {
    let a = AccountCopy::of(
        &json!({ "blockedList": [{ "phoneNumber": "+15551234567", "name": "Spam" }, { "phoneNumber": "+1800*" },
            { "phoneNumber": "not a number" }], "silenceUnknown": false }),
        NOW,
    )
    .unwrap();
    assert_eq!(a.blocked, ["+15551234567", "+1800*"]);
    let b = AccountCopy::of(&json!({ "blockedList": [], "silenceUnknown": true }), NOW).unwrap();
    let mut copies = Copies::default();
    copies.accounts.insert("a".to_string(), a);
    copies.accounts.insert("b".to_string(), b);
    let both = ["a".to_string(), "b".to_string()];
    assert_eq!(
        screened(&copies, &both, "+1 555 123 4567"),
        Screened {
            blocked: true,
            silence_unknown: true
        }
    );
    assert!(screened(&copies, &both, "+18005550100").blocked, "by the prefix");
    // a known number rings: only the silence holds
    assert_eq!(
        screened(&copies, &both, "+15550000000"),
        Screened {
            blocked: false,
            silence_unknown: true
        }
    );
    // an account signed out has no say
    assert_eq!(
        screened(&copies, &["b".to_string()], "+15551234567"),
        Screened {
            blocked: false,
            silence_unknown: true
        }
    );
    assert_eq!(screened(&copies, &[], "+15551234567"), Screened::default());
    // a short code is blocked by no entry
    assert!(!screened(&copies, &both, "72345").blocked);
    assert_eq!(AccountCopy::of(&json!({ "errors": "no" }), NOW), None);
}

#[test]
fn the_copy_is_kept_per_account_and_a_server_that_does_not_answer_keeps_its_own() {
    let dir = dir("refresh");
    let servers = Servers(vec![
        (
            "a",
            Ok((
                200,
                json!({ "blockedList": [{ "phoneNumber": "+15551234567" }], "silenceUnknown": false }),
            )),
        ),
        (
            "b",
            Ok((
                200,
                json!({ "blockedList": [{ "phoneNumber": "+447700900123" }], "silenceUnknown": true }),
            )),
        ),
    ]);
    assert_eq!(refresh(&dir, &[asked("a"), asked("b")], &servers, NOW), 2);
    let kept = Copies::load(&dir);
    assert_eq!(kept.accounts["a"].blocked, ["+15551234567"]);
    assert_eq!(kept.accounts["b"].fetched_ms, NOW);
    let signed_in = ["a".to_string(), "b".to_string()];
    assert!(screened_in(&dir, &signed_in, "+447700900123").blocked);

    // b's server is down, a's refuses the key, c's answers: a and b keep theirs, c is added
    let servers = Servers(vec![
        ("a", Ok((403, Value::Null))),
        ("c", Ok((200, json!({ "blockedList": [{ "phoneNumber": "+33*" }] })))),
    ]);
    assert_eq!(
        refresh(&dir, &[asked("a"), asked("b"), asked("c")], &servers, NOW + 1),
        1
    );
    let kept = Copies::load(&dir);
    assert_eq!(kept.accounts["a"].blocked, ["+15551234567"]);
    assert_eq!(kept.accounts["b"].fetched_ms, NOW);
    assert_eq!(kept.accounts["c"].blocked, ["+33*"]);

    // b signed out: its copy goes
    refresh(&dir, &[asked("a"), asked("c")], &Servers(Vec::new()), NOW + 2);
    let kept = Copies::load(&dir);
    assert_eq!(kept.accounts.keys().collect::<Vec<_>>(), ["a", "c"]);
    let _ = std::fs::remove_dir_all(&dir);
}
