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

use std::collections::BTreeMap;
use std::path::Path;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use rusqlite::Connection;
use serde_json::json;

use super::commit::{import_threads, import_transcripts, Outcome, Target, WITHHELD};
use super::state::{self, StateRefusal, MIGRATIONS};
use super::transcript::{convert, is_uuid, Skip, Source};
use super::{checked_path, sanitize_settings, PathRefusal, Refusal, RECEIPT};
use crate::delegate::grant::Principal;
use crate::support::text_of;

const T: i64 = 1_800_000_000_000;
const SESSION: &str = "0b5c7a52-3e0d-4c1a-9f7e-2d8b6a4c1e90";

fn lines(records: &[serde_json::Value]) -> Vec<u8> {
    records
        .iter()
        .map(|r| format!("{r}\n"))
        .collect::<String>()
        .into_bytes()
}

fn ui(user: &str) -> Principal {
    Principal::UserInterface { user_id: user.into() }
}

fn facade() -> EntityFacade {
    let facade = crate::state_lease::tests::facade();
    for (user, role) in [("U", "AgpmMember"), ("W", "AgpmViewer")] {
        let mut member = facade.make_value(crate::automation::PROJECT_MEMBER).unwrap();
        member.set("projectId", Value::string("P1"));
        member.set("userId", Value::string(user));
        member.set("roleEnumId", Value::string(role));
        member.create(&facade).unwrap();
    }
    facade
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("t3import-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn codex_coalesces_event_and_response_copies() {
    let bytes = lines(&[
        json!({"type": "session_meta", "payload": {"id": "codex-1"}}),
        json!({"type": "turn_context", "payload": {"model": "gpt-x"}}),
        json!({"type": "response_item", "timestamp": "2026-01-01T00:00:00Z",
               "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "fix the bug"}]}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "fix the bug"}}),
        json!({"type": "response_item",
               "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "done"}]}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "thanks"}}),
        json!({"type": "response_item",
               "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "thanks"}]}}),
    ]);
    let mut bytes = bytes;
    bytes.extend_from_slice(b"not json\n\xff\xfe\n");
    let t = convert(Source::Codex, "ignored", &bytes).unwrap();
    assert_eq!(t.session_id, "codex-1");
    assert_eq!(t.model.as_deref(), Some("gpt-x"));
    let got: Vec<(&str, &str)> = t.messages.iter().map(|m| (m.role, m.text.as_str())).collect();
    assert_eq!(
        got,
        vec![("user", "fix the bug"), ("assistant", "done"), ("user", "thanks")]
    );
    assert_eq!(t.title, "fix the bug");
    assert_eq!(
        (t.malformed.not_json, t.malformed.not_utf8, t.malformed.total()),
        (1, 1, 2)
    );
    assert_eq!(Source::Codex.kind(), "codex_session");
}

#[test]
fn codex_drops_setup_copies_of_a_proven_turn() {
    let user = |text: &str| {
        json!({"type": "response_item", "payload": {"type": "message", "role": "user",
               "internal_chat_message_metadata_passthrough": {"turn_id": "t1"},
               "content": [{"type": "input_text", "text": text}]}})
    };
    let bytes = lines(&[
        json!({"type": "session_meta", "payload": {"session_id": "codex-2"}}),
        user("<environment_context>setup</environment_context>"),
        user("hello"),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "hello"}}),
    ]);
    let t = convert(Source::Codex, "x", &bytes).unwrap();
    assert_eq!(t.session_id, "codex-2");
    let got: Vec<&str> = t.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(got, vec!["hello"]);
}

#[test]
fn claude_skips_side_records_and_checks_the_session_id() {
    let bytes = lines(&[
        json!({"type": "user", "isMeta": true, "message": {"content": "meta"}}),
        json!({"type": "user", "isSidechain": true, "message": {"content": "side"}}),
        json!({"type": "user", "sessionId": SESSION, "timestamp": "2026-01-01T00:00:00Z",
               "message": {"content": "write tests\nmore"}}),
        json!({"type": "assistant", "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "x"}]}}),
        json!({"type": "assistant", "message": {"model": "claude-a",
               "content": [{"type": "tool_use", "name": "Bash"}, {"type": "text", "text": "ok"}]}}),
        json!({"type": "summary", "summary": "s"}),
    ]);
    let t = convert(Source::Claude, "stem", &bytes).unwrap();
    assert_eq!(t.session_id, SESSION);
    assert_eq!(t.model.as_deref(), Some("claude-a"));
    assert_eq!(t.title, "write tests");
    assert_eq!(t.messages.len(), 3);
    assert_eq!(t.messages[0].created_at.as_deref(), Some("2026-01-01T00:00:00Z"));
    // the file stem is the fallback ID, and it must be a UUID
    let bare = lines(&[json!({"type": "user", "message": {"content": "hi"}})]);
    assert_eq!(convert(Source::Claude, SESSION, &bare).unwrap().session_id, SESSION);
    assert_eq!(
        convert(Source::Claude, "not-a-uuid", &bare).unwrap_err(),
        Skip::NoSessionId
    );
    let no_user = lines(&[json!({"type": "assistant", "message": {"content": "hi"}})]);
    assert_eq!(
        convert(Source::Claude, SESSION, &no_user).unwrap_err(),
        Skip::NoUserMessage
    );
    assert_eq!(convert(Source::Codex, "x", &bare).unwrap_err(), Skip::NoSessionId);
    assert!(is_uuid(SESSION));
    assert!(!is_uuid("0b5c7a52-3e0d-4c1a-9f7e-2d8b6a4c1e9g"));
}

#[test]
fn long_transcripts_keep_the_first_prompt() {
    let mut records = vec![json!({"type": "user", "message": {"content": "first prompt"}})];
    for n in 0..300 {
        records.push(json!({"type": "assistant", "message": {"content": format!("reply {n}")}}));
    }
    let t = convert(Source::Claude, SESSION, &lines(&records)).unwrap();
    assert_eq!(t.messages.len(), super::transcript::MAX_MESSAGES);
    assert_eq!(t.messages[0].text, "first prompt");
    assert_eq!(t.messages.last().unwrap().text, "reply 299");
}

fn state_db(path: &Path, migrations: &[(i64, &str)]) -> Connection {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE effect_sql_migrations (migration_id INTEGER PRIMARY KEY, name TEXT, created_at TEXT);
         CREATE TABLE orchestration_v2_projection_threads (thread_id TEXT PRIMARY KEY, project_id TEXT, title TEXT,
           created_at TEXT, archived_at TEXT, deleted_at TEXT);
         CREATE TABLE orchestration_v2_projection_messages (message_id TEXT PRIMARY KEY, thread_id TEXT, role TEXT,
           payload_json TEXT, streaming INTEGER, created_at TEXT);
         CREATE TABLE projection_threads (thread_id TEXT PRIMARY KEY, project_id TEXT, title TEXT, created_at TEXT,
           deleted_at TEXT);
         CREATE TABLE projection_thread_messages (message_id TEXT PRIMARY KEY, thread_id TEXT, role TEXT, text TEXT,
           is_streaming INTEGER, created_at TEXT);",
    )
    .unwrap();
    for (id, name) in migrations {
        conn.execute(
            "INSERT INTO effect_sql_migrations (migration_id, name) VALUES (?1, ?2)",
            rusqlite::params![id, name],
        )
        .unwrap();
    }
    conn
}

#[test]
fn state_reader_checks_migrations_and_reads_both_shapes() {
    let tables = state::TABLES;
    assert_eq!(tables.len(), 5);
    let dir = scratch("state");
    let source = dir.join("state.sqlite");
    let conn = state_db(&source, &MIGRATIONS);
    conn.execute_batch(
        r#"INSERT INTO orchestration_v2_projection_threads VALUES
             ('th-2', 'p-src', 'Second', '2026-01-02T00:00:00Z', '2026-01-03T00:00:00Z', NULL),
             ('th-gone', 'p-src', 'Gone', '2026-01-01T00:00:00Z', NULL, '2026-01-04T00:00:00Z');
           INSERT INTO orchestration_v2_projection_messages VALUES
             ('m1', 'th-2', 'user', '{"text":"hello"}', 0, '2026-01-02T00:00:01Z'),
             ('m2', 'th-2', 'assistant', '{"text":"partial"}', 1, '2026-01-02T00:00:02Z'),
             ('m3', 'th-2', 'assistant', '{"text":"  "}', 0, '2026-01-02T00:00:03Z');
           INSERT INTO projection_threads VALUES
             ('th-2', 'p-src', 'Second', '2026-01-02T00:00:00Z', NULL),
             ('th-1', 'p-old', 'Old', '2026-01-01T00:00:00Z', NULL);
           INSERT INTO projection_thread_messages VALUES
             ('o1', 'th-1', 'user', 'old prompt', 0, '2026-01-01T00:00:01Z');"#,
    )
    .unwrap();
    drop(conn);
    let snap_dir = dir.join("snap");
    std::fs::create_dir_all(&snap_dir).unwrap();
    let snap = state::snapshot(&source, &snap_dir).unwrap();
    let threads = state::read(&snap).unwrap();
    let got: Vec<(&str, &str, bool, usize)> = threads
        .iter()
        .map(|t| (t.kind, t.source_id.as_str(), t.archived, t.messages.len()))
        .collect();
    assert_eq!(
        got,
        vec![("v2_thread", "th-2", true, 1), ("v1_thread", "th-1", false, 1)]
    );
    assert_eq!(threads[0].messages[0].text, "hello");

    // one missing and one unknown migration refuse the whole database
    let bad = dir.join("bad.sqlite");
    let mut list: Vec<(i64, &str)> = MIGRATIONS[..61].to_vec();
    list.push((63, "FutureMigration"));
    drop(state_db(&bad, &list));
    match state::read(&bad).unwrap_err() {
        StateRefusal::Migrations { missing, unknown } => assert_eq!((missing, unknown), (vec![62], vec![63])),
        other => panic!("{other:?}"),
    }
    let empty = dir.join("empty.sqlite");
    drop(Connection::open(&empty).unwrap());
    assert!(matches!(
        state::read(&empty).unwrap_err(),
        StateRefusal::MissingTable(_)
    ));
    assert!(matches!(
        state::snapshot(&dir.join("none"), &dir).unwrap_err(),
        StateRefusal::Unreadable(_)
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

fn thread(id: &str, project: &str, messages: &[(&str, &str)]) -> state::SourceThread {
    state::SourceThread {
        kind: "v2_thread",
        source_id: id.into(),
        project_id: project.into(),
        title: format!("Thread {id}"),
        created_at: "2026-01-02T00:00:00Z".into(),
        archived: false,
        messages: messages
            .iter()
            .enumerate()
            .map(|(n, (role, text))| state::SourceMessage {
                source_id: format!("{id}-{n}"),
                role: (*role).into(),
                text: (*text).into(),
                created_at: "2026-01-02T00:00:01Z".into(),
            })
            .collect(),
    }
}

fn messages_of(facade: &EntityFacade, thread_id: &str) -> Vec<moqui_core::entity::EntityValue> {
    facade
        .find(crate::run::MESSAGE)
        .unwrap()
        .eq("conversationId", Value::string(thread_id))
        .disable_authz()
        .list()
        .unwrap()
        .into_values()
}

#[test]
fn threads_import_once_and_withhold_secrets() {
    let facade = facade();
    let map: BTreeMap<String, String> = [("p-src".to_string(), "P1".to_string())].into();
    let target = Target {
        environment_key: "env-a",
        owner: "U",
        provider_instance_id: "harness",
        project_map: &map,
    };
    let threads = vec![
        thread(
            "a",
            "p-src",
            &[
                ("user", "hello"),
                ("assistant", "key AKIAABCDEFGHIJKLMNOP here"),
                ("system", "x"),
            ],
        ),
        thread("b", "p-unmapped", &[("user", "hi")]),
    ];
    let report = import_threads(&facade, &ui("U"), &target, &threads, T)
        .unwrap()
        .unwrap();
    assert_eq!((report.messages, report.withheld), (2, 1));
    let Outcome::Committed(id) = report.items[0].2.clone() else {
        panic!("{:?}", report.items[0])
    };
    assert_eq!(report.items[1].2, Outcome::Skipped("unmapped_project"));
    let rows = messages_of(&facade, &id);
    assert_eq!(rows.len(), 2);
    let withheld = rows.iter().find(|m| text_of(m, "metadataJson").is_some()).unwrap();
    assert!(text_of(withheld, "metadataJson").unwrap().contains("withheld"));
    let parts = facade
        .find(crate::run::PART)
        .unwrap()
        .eq(
            "agentMessageId",
            Value::string(text_of(withheld, "agentMessageId").unwrap()),
        )
        .disable_authz()
        .list()
        .unwrap()
        .into_values();
    assert_eq!(text_of(&parts[0], "textValue").as_deref(), Some(WITHHELD));
    let conv = facade
        .find(crate::shell::CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string(&id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&conv, "creationSourceEnumId").as_deref(), Some("AgcsImport"));
    assert_eq!(text_of(&conv, "projectId").as_deref(), Some("P1"));

    // a retry reuses the receipt and writes nothing new
    let again = import_threads(&facade, &ui("U"), &target, &threads, T + 1)
        .unwrap()
        .unwrap();
    assert_eq!(again.items[0].2, Outcome::Reused(id.clone()));
    assert_eq!(again.items[1].2, Outcome::Skipped("unmapped_project"));
    assert_eq!(again.messages, 0);
    assert_eq!(messages_of(&facade, &id).len(), 2);
    let receipts = facade
        .find(RECEIPT)
        .unwrap()
        .disable_authz()
        .list()
        .unwrap()
        .into_values();
    assert_eq!(receipts.len(), 2);

    // only the owner in the UI imports
    for (who, refusal) in [
        (ui("V"), Refusal::Forbidden),
        (Principal::ApiKey { user_id: "U".into() }, Refusal::UserOnly),
        (Principal::Run { run_id: "r1".into() }, Refusal::UserOnly),
    ] {
        assert_eq!(
            import_threads(&facade, &who, &target, &threads, T)
                .unwrap()
                .unwrap_err(),
            refusal
        );
    }
    // a viewer may not import into the project
    let viewer = Target {
        owner: "W",
        environment_key: "env-b",
        ..target
    };
    let report = import_threads(&facade, &ui("W"), &viewer, &threads, T)
        .unwrap()
        .unwrap();
    assert_eq!(report.count(|o| matches!(o, Outcome::Skipped(_))), 2);
}

#[test]
fn transcripts_import_detached() {
    let facade = facade();
    let map = BTreeMap::new();
    let target = Target {
        environment_key: "env-a",
        owner: "U",
        provider_instance_id: "harness",
        project_map: &map,
    };
    let bytes = lines(&[
        json!({"type": "user", "sessionId": SESSION, "timestamp": "2026-01-01T00:00:00Z", "message": {"content": "hi"}}),
        json!({"type": "assistant", "message": {"model": "claude-a", "content": "hello"}}),
    ]);
    let t = convert(Source::Claude, "stem", &bytes).unwrap();
    let ts = [t];
    let report = import_transcripts(&facade, &ui("U"), &target, Some("P1"), &ts, T)
        .unwrap()
        .unwrap();
    assert_eq!(report.messages, 2);
    let receipt = facade
        .find(RECEIPT)
        .unwrap()
        .eq("sourceKind", Value::string("claude_session"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    let detail: serde_json::Value = serde_json::from_str(&text_of(&receipt, "detailJson").unwrap()).unwrap();
    assert_eq!(detail["nativeSessionId"], SESSION);
    assert_eq!(detail["detached"], true);
    assert_eq!(detail["model"], "claude-a");
    assert_eq!(
        import_transcripts(&facade, &ui("W"), &Target { owner: "W", ..target }, Some("P1"), &ts, T)
            .unwrap()
            .unwrap_err(),
        Refusal::Forbidden
    );
    let again = import_transcripts(&facade, &ui("U"), &target, Some("P1"), &ts, T)
        .unwrap()
        .unwrap();
    assert!(matches!(again.items[0].2, Outcome::Reused(_)));
}

#[test]
fn paths_stay_in_the_root_and_settings_are_allow_listed() {
    let dir = scratch("paths");
    let root = dir.join("root");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/a.jsonl"), b"{}\n").unwrap();
    std::fs::write(dir.join("outside.jsonl"), b"{}\n").unwrap();
    assert!(checked_path(&root, "sub/a.jsonl", 100).is_ok());
    assert_eq!(
        checked_path(&root, "../outside.jsonl", 100).unwrap_err(),
        PathRefusal::Escapes
    );
    assert_eq!(checked_path(&root, "sub", 100).unwrap_err(), PathRefusal::NotAFile);
    assert_eq!(
        checked_path(&root, "sub/a.jsonl", 1).unwrap_err(),
        PathRefusal::TooLarge
    );
    assert_eq!(
        checked_path(&root, "missing", 100).unwrap_err(),
        PathRefusal::Unreadable
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("outside.jsonl"), root.join("link.jsonl")).unwrap();
        assert_eq!(
            checked_path(&root, "link.jsonl", 100).unwrap_err(),
            PathRefusal::Escapes
        );
    }
    let _ = std::fs::remove_dir_all(&dir);

    let known = crate::settings::client_settings();
    let (name, value) = known.iter().next().map(|(k, v)| (k.clone(), v.clone())).unwrap();
    let mut source = serde_json::Map::new();
    source.insert(name.clone(), value);
    source.insert("providerApiKey".into(), json!("sk-secret"));
    let (kept, dropped) = sanitize_settings(&source);
    assert!(kept.contains_key(&name));
    assert_eq!(dropped, vec!["providerApiKey".to_string()]);
}
