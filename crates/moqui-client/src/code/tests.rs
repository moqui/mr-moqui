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

use std::path::PathBuf;

use serde_json::{json, Value};

use super::outbox::{uuid_v7, Outbox, Receipt, Refused};
use super::reducer::{Effect, Shell, Status, ThreadView};
use super::sync::{Action, Engine, Key};

fn vectors() -> Vec<(String, Value)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/agent-code/reducer");
    let mut found: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            (path.display().to_string(), serde_json::from_str(&text).unwrap())
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn effect_name(effect: &Effect) -> &'static str {
    match effect {
        Effect::None => "none",
        Effect::Resubscribe => "resubscribe",
    }
}

/// CL-REDUCER, Rust half: each vector gives its expected state, resume parameters and effects.
#[test]
fn cl_reducer_every_vector_gives_its_expected_state() {
    let all = vectors();
    assert!(all.len() >= 10, "the vectors are missing");
    for (path, vector) in all {
        let steps = vector["steps"].as_array().unwrap();
        let (state, resume) = match vector["reducer"].as_str().unwrap() {
            "shell" => {
                let mut shell = Shell::default();
                for (n, step) in steps.iter().enumerate() {
                    let effect = shell.apply(&step["item"]);
                    let want = step.get("effect").and_then(Value::as_str).unwrap_or("none");
                    assert_eq!(effect_name(&effect), want, "{path} step {n}");
                }
                (shell.to_json(), shell.resume())
            }
            "thread" => {
                let mut view = ThreadView::new(vector["threadId"].as_str().unwrap());
                for step in steps {
                    view.apply(&step["item"]);
                }
                (view.to_json(), view.resume())
            }
            other => panic!("{path}: no reducer {other}"),
        };
        assert_eq!(state, vector["expect"]["state"], "{path}");
        assert_eq!(resume, vector["expect"]["resume"], "{path}");
    }
}

#[test]
fn a_uuid_v7_has_its_version_variant_and_time_order() {
    let a = uuid_v7(1_700_000_000_000, [0xff; 10]);
    let b = uuid_v7(1_700_000_000_001, [0x00; 10]);
    assert_eq!(a.len(), 36);
    assert_eq!(&a[14..15], "7");
    assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"), "{a}");
    assert!(a < b, "{a} {b}");
}

fn known(id: &str) -> bool {
    id.starts_with('t')
}

fn ids() -> impl FnMut() -> String {
    let mut n = 0u8;
    move || {
        n += 1;
        uuid_v7(1_700_000_000_000, [n; 10])
    }
}

#[test]
fn the_outbox_sends_in_order_per_thread_and_resends_a_lost_reply_unchanged() {
    let mut outbox = Outbox::default();
    let mut id = ids();
    let message = |thread: &str, text: &str| json!({"type": "message.dispatch", "threadId": thread, "text": text});
    let a1 = outbox.enqueue(message("t1", "one"), false, known, &mut id).unwrap();
    let a2 = outbox.enqueue(message("t1", "two"), false, known, &mut id).unwrap();
    let b1 = outbox.enqueue(message("t2", "other"), false, known, &mut id).unwrap();
    let due: Vec<_> = outbox.due().iter().map(|e| e.command_id.clone()).collect();
    assert_eq!(due, vec![a1.clone(), b1.clone()]);
    let first = outbox.entries()[0].command.clone();
    outbox.sent(&a1);
    outbox.sent(&b1);
    assert!(
        outbox.due().is_empty(),
        "nothing is due while each head waits for its reply"
    );
    outbox.reply_lost();
    let again = outbox.due();
    assert_eq!(again[0].command_id, a1);
    assert_eq!(again[0].command, first, "the same id and payload");
    outbox.receipt(&a1, Receipt::Accepted(json!({"ok": true})));
    assert_eq!(outbox.receipt_of(&a1), Some(&json!({"ok": true})));
    assert_eq!(outbox.due()[0].command_id, a2);
}

#[test]
fn a_refused_command_becomes_a_draft_and_a_removed_thread_takes_no_more() {
    let mut outbox = Outbox::default();
    let mut id = ids();
    let a = outbox
        .enqueue(
            json!({"type": "message.dispatch", "threadId": "t1", "text": "hi"}),
            true,
            known,
            &mut id,
        )
        .unwrap();
    outbox.receipt(
        &a,
        Receipt::Rejected {
            code: "conflict".into(),
            message: "the run ended".into(),
        },
    );
    assert!(outbox.entries().is_empty());
    assert_eq!(outbox.drafts()[0].text, "hi");
    assert_eq!(outbox.drafts()[0].reason, "conflict: the run ended");
    let b = outbox
        .enqueue(
            json!({"type": "message.dispatch", "threadId": "t2", "text": "later"}),
            false,
            known,
            &mut id,
        )
        .unwrap();
    outbox.thread_removed("t2");
    assert!(outbox.entries().iter().all(|e| e.command_id != b));
    assert_eq!(outbox.drafts()[1].reason, "the thread was deleted");
    assert_eq!(
        outbox.enqueue(
            json!({"type": "message.dispatch", "threadId": "t2", "text": "x"}),
            true,
            known,
            &mut id
        ),
        Err(Refused::Removed)
    );
}

#[test]
fn approvals_and_thread_creation_need_a_live_connection_and_unknown_threads_are_refused() {
    let mut outbox = Outbox::default();
    let mut id = ids();
    for kind in ["thread.create", "runtime-request.respond"] {
        assert_eq!(
            outbox.enqueue(json!({"type": kind, "threadId": "t1"}), false, known, &mut id),
            Err(Refused::NeedsLive),
            "{kind}"
        );
    }
    assert!(outbox
        .enqueue(
            json!({"type": "thread.create", "threadId": "new"}),
            true,
            known,
            &mut id
        )
        .is_ok());
    assert_eq!(
        outbox.enqueue(
            json!({"type": "message.dispatch", "threadId": "x9"}),
            false,
            known,
            &mut id
        ),
        Err(Refused::NoThread)
    );
    assert_eq!(
        outbox.enqueue(json!({"type": "message.dispatch"}), false, known, &mut id),
        Err(Refused::NoThread)
    );
}

fn snapshot(generation: &str, sequence: i64, threads: &[&str]) -> Value {
    json!({"kind": "snapshot", "cursor": {"generation": generation, "sequence": sequence},
           "snapshot": {"sequence": sequence, "threads": threads.iter().map(|id| json!({"id": id})).collect::<Vec<_>>()}})
}

#[test]
fn an_account_switch_hides_the_old_namespace_and_locks_its_outbox() {
    let mut engine = Engine::new();
    let alice = Key::new("env_1", "alice");
    engine.sign_in(alice.clone());
    engine.on_shell(&snapshot("g1", 3, &["t1"]));
    engine
        .outbox()
        .unwrap()
        .enqueue(
            json!({"type": "message.dispatch", "threadId": "t1", "text": "a"}),
            false,
            known,
            ids(),
        )
        .unwrap();
    let actions = engine.sign_in(Key::new("env_1", "bob"));
    assert_eq!(actions[0], Action::Close);
    assert_eq!(
        actions[1],
        Action::SubscribeShell(json!({})),
        "bob starts from a snapshot"
    );
    assert!(
        engine.active().unwrap().shell.threads.is_empty(),
        "alice's threads are hidden"
    );
    assert!(engine.outbox().unwrap().entries().is_empty());
    // alice again: her outbox unlocks and her cursor resumes
    let actions = engine.sign_in(alice);
    assert_eq!(
        actions[1],
        Action::SubscribeShell(json!({"generation": "g1", "afterSequence": 3}))
    );
    let outbox = engine.outbox().unwrap();
    assert!(!outbox.is_locked());
    assert_eq!(outbox.due().len(), 1);
}

#[test]
fn auth_expiry_locks_the_outbox_and_sign_out_removes_the_namespace() {
    let mut engine = Engine::new();
    let key = Key::new("env_1", "alice");
    engine.sign_in(key.clone());
    engine.on_shell(&snapshot("g1", 3, &["t1"]));
    engine
        .outbox()
        .unwrap()
        .enqueue(
            json!({"type": "message.dispatch", "threadId": "t1", "text": "a"}),
            false,
            known,
            ids(),
        )
        .unwrap();
    engine.auth_expired();
    assert!(engine.outbox().unwrap().due().is_empty());
    assert_eq!(engine.sign_out(), vec![Action::Close]);
    assert!(engine.active().is_none());
    let actions = engine.sign_in(key);
    assert_eq!(
        actions,
        vec![Action::SubscribeShell(json!({}))],
        "nothing of the old content is left"
    );
    assert!(engine.outbox().unwrap().entries().is_empty());
}

#[test]
fn unfollow_and_thread_removal_drop_the_view() {
    let mut engine = Engine::new();
    engine.sign_in(Key::new("env_1", "alice"));
    engine.on_shell(&snapshot("g1", 3, &["t1", "t2"]));
    engine.follow("t1");
    engine.follow("t2");
    let view = json!({"kind": "snapshot", "cursor": {"generation": "g1", "sequence": 3},
                      "snapshot": {"thread": {"id": "t1"}, "sequence": 3}});
    engine.on_thread("t1", &view);
    assert_eq!(engine.active().unwrap().threads["t1"].status, Status::Live);
    assert_eq!(engine.unfollow("t1"), vec![Action::CancelThread("t1".into())]);
    assert!(!engine.active().unwrap().threads.contains_key("t1"));
    engine
        .outbox()
        .unwrap()
        .enqueue(
            json!({"type": "message.dispatch", "threadId": "t2", "text": "q"}),
            false,
            known,
            ids(),
        )
        .unwrap();
    let removed = json!({"kind": "change", "cursor": {"generation": "g1", "sequence": 4},
                         "change": {"sequence": 4, "type": "thread.removed", "threadId": "t2", "payload": {}}});
    assert_eq!(engine.on_shell(&removed), vec![Action::CancelThread("t2".into())]);
    let space = engine.active().unwrap();
    assert!(space.threads.is_empty());
    assert_eq!(space.outbox.drafts()[0].reason, "the thread was deleted");
    assert!(engine.follow("t2").is_empty(), "a removed thread is not followed again");
}

#[test]
fn a_generation_change_resets_every_view_and_resubscribes() {
    let mut engine = Engine::new();
    engine.sign_in(Key::new("env_1", "alice"));
    engine.on_shell(&snapshot("g1", 3, &["t1"]));
    engine.follow("t1");
    let moved = json!({"kind": "change", "cursor": {"generation": "g2", "sequence": 1},
                       "change": {"sequence": 1, "type": "thread.upserted", "threadId": "t1", "payload": {"id": "t1"}}});
    let actions = engine.on_shell(&moved);
    assert_eq!(
        actions,
        vec![
            Action::SubscribeShell(json!({})),
            Action::SubscribeThread(json!({"threadId": "t1"})),
        ]
    );
}
