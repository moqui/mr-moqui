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

use super::{check_protocol, rate_limited};

#[test]
fn the_protocol_check_follows_t3() {
    assert!(check_protocol(None).is_ok());
    assert!(check_protocol(Some(crate::PROTOCOL)).is_ok());
    assert!(check_protocol(Some(0)).unwrap_err().starts_with("client not supported"));
    assert!(check_protocol(Some(crate::PROTOCOL + 1))
        .unwrap_err()
        .starts_with("needs a newer server"));
}

#[test]
fn a_frame_over_the_rate_is_answered_with_its_id() {
    let answer: serde_json::Value = serde_json::from_str(&rate_limited(r#"{"id":7,"m":"x","p":{"a":[1,2]}}"#)).unwrap();
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["e"]["code"], "rate_limited");
    let answer: serde_json::Value = serde_json::from_str(&rate_limited("not json")).unwrap();
    assert!(answer["id"].is_null());
}

/// CL-RESUME (plan 14 §8) on the real `Session` and change feed, with the client's sync engine
/// (`moqui_client::code`): fault frames and replies, expire cursors, move owners, revoke follows, delete threads and
/// switch accounts. After each fault the client's thread list equals the server's snapshot.
mod resume {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use moqui_client::code::outbox::Receipt;
    use moqui_client::code::reducer::Status;
    use moqui_client::code::sync::{Action, Engine, Key};
    use moqui_core::entity::EntityFacade;
    use serde_json::{json, Value};

    use crate::change::{self, ChangeSpec};
    use crate::command::dispatch;
    use crate::scopes::Grant;
    use crate::ws::{Env, Session, BACKLOG_EVENTS};

    const SHELL: u64 = 1;
    const THREAD: u64 = 2;

    fn facade() -> EntityFacade {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
        moqui_core::testing::open_groups_with_components("logging", &[dir])
    }

    fn session(user: &str) -> Session {
        Session::new(
            user,
            Grant {
                key_scopes: None,
                is_browser_session: true,
            },
        )
    }

    fn parse(frames: Vec<String>) -> Vec<Value> {
        frames.iter().map(|f| serde_json::from_str(f).unwrap()).collect()
    }

    fn open_shell(session: &mut Session, env: &Env<'_>, params: &Value) -> Vec<Value> {
        let id = json!(SHELL);
        parse(session.open_stream(env, SHELL, &id, "orchestration.subscribeShell", params))
    }

    fn open_thread(session: &mut Session, env: &Env<'_>, params: &Value) -> Vec<Value> {
        let id = json!(THREAD);
        parse(session.open_stream(env, THREAD, &id, "orchestration.subscribeThread", params))
    }

    fn command(facade: &EntityFacade, user: &str, command: &Value) -> Result<Value, String> {
        dispatch(facade, user, command, false)
            .map(|receipt| receipt.to_json())
            .map_err(|err| format!("{}: {}", err.code, err.message))
    }

    fn create(facade: &EntityFacade, user: &str, thread: &str) {
        command(
            facade,
            user,
            &json!({"type": "thread.create", "commandId": format!("c-{thread}"), "threadId": thread, "title": thread,
                    "modelSelection": {"instanceId": "codex", "model": "m"}}),
        )
        .unwrap();
    }

    fn rename(facade: &EntityFacade, user: &str, thread: &str, title: &str) {
        command(
            facade,
            user,
            &json!({"type": "thread.metadata.update", "commandId": format!("r-{thread}-{title}"), "threadId": thread,
                    "title": title}),
        )
        .unwrap();
    }

    /// The server's truth: the snapshot's threads by id.
    fn truth(facade: &EntityFacade, user: &str) -> BTreeMap<String, Value> {
        let snapshot = crate::shell::snapshot(facade, user).unwrap();
        snapshot["threads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| (t["id"].as_str().unwrap().to_string(), t.clone()))
            .collect()
    }

    fn feed(engine: &mut Engine, frames: &[Value]) -> Vec<Action> {
        frames
            .iter()
            .filter(|f| f["id"] == json!(SHELL) && f.get("i").is_some())
            .flat_map(|f| engine.on_shell(&f["i"]))
            .collect()
    }

    fn client_threads(engine: &Engine) -> BTreeMap<String, Value> {
        engine.active().unwrap().shell.threads.clone()
    }

    fn shell_params(actions: &[Action]) -> Value {
        actions
            .iter()
            .find_map(|a| match a {
                Action::SubscribeShell(p) => Some(p.clone()),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn cl_resume_a_lost_socket_resumes_by_cursor_and_ignores_repeats() {
        let facade = facade();
        let runtime = std::env::temp_dir();
        let env = Env {
            facade: &facade,
            runtime: &runtime,
        };
        create(&facade, "U1", "t1");
        let mut engine = Engine::new();
        let params = shell_params(&engine.sign_in(Key::new("env", "U1")));
        let mut socket = session("U1");
        let frames = open_shell(&mut socket, &env, &params);
        assert_eq!(frames[0]["i"]["reason"], "new");
        feed(&mut engine, &frames);
        assert_eq!(client_threads(&engine), truth(&facade, "U1"));

        // three changes; the socket dies after the first frame reaches the client
        create(&facade, "U1", "t2");
        rename(&facade, "U1", "t1", "one");
        create(&facade, "U1", "t3");
        let frames = parse(socket.on_wake(&env));
        assert_eq!(frames.len(), 3, "{frames:?}");
        feed(&mut engine, &frames[..1]);
        drop(socket);

        // a new socket resumes from the client's cursor: no snapshot, the rest arrives, the repeat is ignored
        let params = engine.active().unwrap().shell.resume();
        let mut socket = session("U1");
        let frames = open_shell(&mut socket, &env, &params);
        assert!(frames.iter().all(|f| f["i"]["kind"] == "change"), "{frames:?}");
        feed(&mut engine, &frames);
        feed(&mut engine, &frames); // a repeated batch changes nothing
        assert_eq!(client_threads(&engine), truth(&facade, "U1"));
        assert_eq!(client_threads(&engine)["t1"]["title"], "one");
    }

    #[test]
    fn cl_resume_a_lost_reply_is_sent_again_with_the_same_id_and_runs_once() {
        let facade = facade();
        let mut engine = Engine::new();
        engine.sign_in(Key::new("env", "U1"));
        create(&facade, "U1", "t1");
        let outbox = engine.outbox().unwrap();
        let id = outbox
            .enqueue(
                json!({"type": "thread.metadata.update", "threadId": "t1", "title": "renamed"}),
                true,
                |_| true,
                || "cmd-1".into(),
            )
            .unwrap();
        let sent = outbox.due()[0].command.clone();
        let first = command(&facade, "U1", &sent).unwrap();
        outbox.sent(&id);
        outbox.reply_lost(); // the reply did not arrive
        let again = outbox.due()[0].command.clone();
        assert_eq!(again, sent);
        let second = command(&facade, "U1", &again).unwrap();
        assert_eq!(first["sequence"], second["sequence"], "one effect: {first} {second}");
        outbox.receipt(&id, Receipt::Accepted(second));
        assert!(outbox.entries().is_empty());
        // the same id with another payload is refused by the server
        let reused = json!({"type": "thread.metadata.update", "commandId": "cmd-1", "threadId": "t1", "title": "x"});
        assert!(command(&facade, "U1", &reused).is_err());
    }

    #[test]
    fn cl_resume_an_expired_cursor_or_a_long_backlog_gets_a_snapshot() {
        let facade = facade();
        let runtime = std::env::temp_dir();
        let env = Env {
            facade: &facade,
            runtime: &runtime,
        };
        create(&facade, "U1", "t1");
        let generation = change::generation(&facade).unwrap();
        let latest = change::latest(&facade).unwrap();

        let ahead = json!({"generation": generation, "afterSequence": latest + 50});
        let frames = open_shell(&mut session("U1"), &env, &ahead);
        assert_eq!(frames[0]["i"]["reason"], "expired", "{frames:?}");

        for n in 0..=BACKLOG_EVENTS {
            change::append(
                &facade,
                &ChangeSpec {
                    change_type: "run.updated".into(),
                    conversation_id: Some("t1".into()),
                    project_id: None,
                    user_id: Some("U1".into()),
                    payload: json!({"n": n}),
                },
            )
            .unwrap();
        }
        let behind = json!({"generation": generation, "afterSequence": latest});
        let frames = open_shell(&mut session("U1"), &env, &behind);
        assert_eq!(frames[0]["i"]["reason"], "backlog");
        assert_eq!(frames.len(), 1, "only the snapshot");
        let mut engine = Engine::new();
        engine.sign_in(Key::new("env", "U1"));
        feed(&mut engine, &frames);
        assert_eq!(client_threads(&engine), truth(&facade, "U1"));
    }

    #[test]
    fn cl_resume_an_owner_move_drops_old_cursors() {
        let facade = facade();
        let runtime = std::env::temp_dir();
        let env = Env {
            facade: &facade,
            runtime: &runtime,
        };
        create(&facade, "U1", "t1");
        let mut engine = Engine::new();
        let params = shell_params(&engine.sign_in(Key::new("env", "U1")));
        let mut socket = session("U1");
        feed(&mut engine, &open_shell(&mut socket, &env, &params));
        engine.follow("t1");
        let view = engine.active().unwrap().threads["t1"].resume();
        for frame in open_thread(&mut socket, &env, &view) {
            engine.on_thread("t1", &frame["i"]);
        }
        let old = engine.active().unwrap().shell.generation.clone().unwrap();

        // the live socket: both streams send a new snapshot of the new generation
        let new = change::rotate_generation(&facade).unwrap();
        create(&facade, "U1", "t2");
        let frames = parse(socket.on_wake(&env));
        let reasons: Vec<_> = frames.iter().map(|f| f["i"]["reason"].clone()).collect();
        assert!(reasons.iter().all(|r| r == "generation"), "{frames:?}");
        feed(&mut engine, &frames);
        for frame in frames.iter().filter(|f| f["id"] == json!(THREAD)) {
            engine.on_thread("t1", &frame["i"]);
        }
        let space = engine.active().unwrap();
        assert_eq!(space.shell.generation.as_deref(), Some(new.as_str()));
        assert_eq!(space.threads["t1"].generation.as_deref(), Some(new.as_str()));
        assert_eq!(client_threads(&engine), truth(&facade, "U1"));

        // a reconnect with the old generation's cursor gets a snapshot
        let stale = json!({"generation": old, "afterSequence": 0});
        let frames = open_shell(&mut session("U1"), &env, &stale);
        assert_eq!(frames[0]["i"]["reason"], "generation");
    }

    #[test]
    fn cl_resume_a_deleted_thread_and_a_revoked_follow_drop_their_content() {
        let facade = facade();
        let runtime = std::env::temp_dir();
        let env = Env {
            facade: &facade,
            runtime: &runtime,
        };
        create(&facade, "U1", "t1");
        create(&facade, "U1", "t2");
        let mut engine = Engine::new();
        let params = shell_params(&engine.sign_in(Key::new("env", "U1")));
        let mut socket = session("U1");
        feed(&mut engine, &open_shell(&mut socket, &env, &params));
        engine.follow("t1");
        for frame in open_thread(&mut socket, &env, &json!({"threadId": "t1"})) {
            engine.on_thread("t1", &frame["i"]);
        }
        assert_eq!(engine.active().unwrap().threads["t1"].status, Status::Live);
        engine
            .outbox()
            .unwrap()
            .enqueue(
                json!({"type": "message.dispatch", "threadId": "t1", "text": "queued"}),
                false,
                |_| true,
                || "q-1".into(),
            )
            .unwrap();

        command(
            &facade,
            "U1",
            &json!({"type": "thread.delete", "commandId": "d-t1", "threadId": "t1"}),
        )
        .unwrap();
        let frames = parse(socket.on_wake(&env));
        assert!(
            frames.iter().any(|f| f["id"] == json!(THREAD) && f["end"] == true),
            "the thread stream ends: {frames:?}"
        );
        let actions = feed(&mut engine, &frames);
        assert!(actions.contains(&Action::CancelThread("t1".into())));
        let space = engine.active().unwrap();
        assert!(!space.threads.contains_key("t1"));
        assert_eq!(space.outbox.drafts()[0].text, "queued");
        assert_eq!(client_threads(&engine), truth(&facade, "U1"));
        // the server refuses commands to the deleted id
        let late = json!({"type": "thread.metadata.update", "commandId": "late", "threadId": "t1", "title": "x"});
        assert!(command(&facade, "U1", &late).is_err());

        // a revoked follow: the client cancels the stream, the socket ends it
        engine.follow("t2");
        assert_eq!(engine.unfollow("t2"), vec![Action::CancelThread("t2".into())]);
        open_thread(&mut socket, &env, &json!({"threadId": "t2"}));
        let end = parse(socket.on_text(&env, &format!(r#"{{"id":{THREAD},"cancel":true}}"#)));
        assert_eq!(end[0]["end"], true);
    }

    #[test]
    fn cl_resume_an_account_switch_shows_only_the_new_accounts_threads() {
        let facade = facade();
        let runtime = std::env::temp_dir();
        let env = Env {
            facade: &facade,
            runtime: &runtime,
        };
        create(&facade, "U1", "a1");
        create(&facade, "U2", "b1");
        let mut engine = Engine::new();
        let params = shell_params(&engine.sign_in(Key::new("env", "U1")));
        feed(&mut engine, &open_shell(&mut session("U1"), &env, &params));
        assert_eq!(client_threads(&engine), truth(&facade, "U1"));
        engine
            .outbox()
            .unwrap()
            .enqueue(
                json!({"type": "message.dispatch", "threadId": "a1", "text": "x"}),
                false,
                |_| true,
                || "u1-1".into(),
            )
            .unwrap();

        let actions = engine.sign_in(Key::new("env", "U2"));
        assert_eq!(actions[0], Action::Close);
        assert!(client_threads(&engine).is_empty(), "U1's list is hidden");
        assert!(engine.outbox().unwrap().due().is_empty(), "U1's sends stop");
        let frames = open_shell(&mut session("U2"), &env, &shell_params(&actions));
        feed(&mut engine, &frames);
        let threads = client_threads(&engine);
        assert_eq!(threads, truth(&facade, "U2"));
        assert!(threads.contains_key("b1") && !threads.contains_key("a1"));
    }
}
