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

//! P2 work roots (IP-2.3) and `AgentCodeAccess` (agent-code 15: two users, two projects; every route and tool refuses
//! the other user's thread).

use std::fs;
use std::path::{Path, PathBuf};

use moqui_core::entity::EntityFacade;
use moqui_core::terminal::ThreadOpening;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::*;
use crate::command::{command_types, dispatch};
use crate::scopes::{Grant, METHODS};
use crate::ws::{Env, Session};

const SECRET: &str = "u1-secret-text";

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn temp(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("moqui-workroot-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn repo(name: &str) -> PathBuf {
    let root = temp(name);
    checkpoint::git(&root, None, &["init", "-q", "-b", "main"]).unwrap();
    root
}

fn command(facade: &EntityFacade, user: &str, command: &Json) -> Result<Json, String> {
    dispatch(facade, user, command, false)
        .map(|receipt| receipt.to_json())
        .map_err(|err| err.code.to_string())
}

/// Project `project` at `root` with `user` as its member.
fn project(facade: &EntityFacade, project: &str, user: &str, root: &Path) {
    let mut row = facade.make_value(PROJECT).unwrap();
    row.set("projectId", Value::string(project));
    row.set("title", Value::string(project));
    row.set("rootLocation", Value::string(root.to_string_lossy()));
    row.set("ownerUserId", Value::string(user));
    row.create(facade).unwrap();
    let mut member = facade.make_value("moqui.agent.code.AgentProjectMember").unwrap();
    member.set("projectId", Value::string(project));
    member.set("userId", Value::string(user));
    member.set("roleEnumId", Value::string("AgpmOwner"));
    member.create(facade).unwrap();
}

fn thread(facade: &EntityFacade, user: &str, thread: &str, title: &str, project: Option<&str>) {
    let mut create = json!({"type": "thread.create", "commandId": format!("c-{thread}"), "threadId": thread,
                            "title": title, "modelSelection": {"instanceId": "codex", "model": "m"}});
    if let Some(project) = project {
        create["projectId"] = json!(project);
    }
    command(facade, user, &create).unwrap();
}

#[test]
fn a_turn_diff_reads_the_checkpoint_refs_of_an_owned_thread() {
    let facade = facade();
    let root = repo("diff");
    project(&facade, "P1", "U1", &root);
    thread(&facade, "U1", "t1", "one", Some("P1"));
    fs::write(root.join("a.txt"), "one\n").unwrap();
    checkpoint::capture(&root, &checkpoint::ref_name("t1", 0)).unwrap();
    fs::write(root.join("a.txt"), format!("one\n{SECRET}\n")).unwrap();
    checkpoint::capture(&root, &checkpoint::ref_name("t1", 1)).unwrap();

    let diff = turn_diff(&facade, "U1", "t1", 0, 1).unwrap().unwrap();
    assert_eq!(
        (diff["fromTurnCount"].clone(), diff["truncated"].clone()),
        (json!(0), json!(false))
    );
    assert!(diff["diff"].as_str().unwrap().contains(&format!("+{SECRET}")), "{diff}");
    assert_eq!(
        turn_diff(&facade, "U2", "t1", 0, 1).unwrap(),
        Err(Refusal::NotFound("there is no thread t1".into()))
    );
    assert!(matches!(
        turn_diff(&facade, "U1", "t1", 0, 2).unwrap(),
        Err(Refusal::NotFound(_))
    ));
    assert!(matches!(
        turn_diff(&facade, "U1", "t1", 2, 1).unwrap(),
        Err(Refusal::Invalid(_))
    ));
    let (text, cut_off) = cut("aé".repeat(3), 4);
    assert_eq!((text.as_str(), cut_off), ("aéa", true));
}

#[test]
fn a_scratch_root_is_made_once_and_bound_to_its_thread() {
    let facade = facade();
    let home = temp("scratch-home");
    thread(&facade, "U1", "s1", "Try a quick idea here now", None);
    let now = 1_796_083_200_000;
    let made = ensure_scratch(&facade, "U1", "s1", &home, now).unwrap().unwrap();
    assert_eq!(made["created"], true);
    let location = PathBuf::from(made["location"].as_str().unwrap());
    assert!(location.is_dir());
    let name = location.file_name().unwrap().to_string_lossy().to_string();
    assert!(name.starts_with("2026-12-01-try-a-quick-idea-"), "{name}");
    assert_eq!(location.parent().unwrap(), home.join("scratch"));
    let again = ensure_scratch(&facade, "U1", "s1", &home, now + 5).unwrap().unwrap();
    assert_eq!(
        (again["created"].clone(), again["workRootId"].clone()),
        (json!(false), made["workRootId"].clone())
    );
    assert!(matches!(
        ensure_scratch(&facade, "U2", "s1", &home, now).unwrap(),
        Err(Refusal::NotFound(_))
    ));
    // the terminal opens in it
    let opening = ThreadOpening {
        conversation_id: "s1".into(),
        ..ThreadOpening::default()
    };
    let plan = terminal_plan(&facade, "U1", &opening).unwrap();
    assert_eq!(plan.directory, location.canonicalize().unwrap());
    assert!(plan.needs_dev_instance && plan.run_as.is_none());
}

#[test]
fn files_viewed_marks_are_per_user_and_thread() {
    let facade = facade();
    thread(&facade, "U1", "v1", "view", None);
    let key = "thread:v1";
    let paths = vec!["src/a.rs".to_string(), "b.txt".to_string()];
    let now = 1_796_083_200_000;
    let marked = set_files_viewed(&facade, "U1", key, &paths, true, Some("abc"), now)
        .unwrap()
        .unwrap();
    let files = marked["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(
        (files[0]["path"].clone(), files[0]["headSha"].clone()),
        (json!("b.txt"), json!("abc"))
    );
    let unmarked = set_files_viewed(&facade, "U1", key, &paths[..1], false, None, now)
        .unwrap()
        .unwrap();
    assert_eq!(unmarked["files"].as_array().unwrap().len(), 1);
    assert!(matches!(
        files_viewed(&facade, "U2", key).unwrap(),
        Err(Refusal::NotFound(_))
    ));
    assert!(matches!(
        set_files_viewed(&facade, "U2", key, &paths, true, None, now).unwrap(),
        Err(Refusal::NotFound(_))
    ));
    assert!(matches!(
        files_viewed(&facade, "U1", "pr:1").unwrap(),
        Err(Refusal::Invalid(_))
    ));
    assert!(matches!(
        set_files_viewed(&facade, "U1", key, &[], true, None, now).unwrap(),
        Err(Refusal::Invalid(_))
    ));
}

#[test]
fn a_thread_terminal_stays_in_the_work_directory() {
    let facade = facade();
    let root = temp("term-root");
    let outside = temp("term-outside");
    fs::create_dir_all(root.join("sub")).unwrap();
    project(&facade, "P1", "U1", &root);
    thread(&facade, "U1", "t1", "one", Some("P1"));
    let open = |user: &str, directory: &str, work_root: &str| {
        terminal_plan(
            &facade,
            user,
            &ThreadOpening {
                conversation_id: "t1".into(),
                directory: directory.into(),
                work_root_id: work_root.into(),
                ..ThreadOpening::default()
            },
        )
    };
    let canon = root.canonicalize().unwrap();
    assert_eq!(open("U1", "", "").unwrap().directory, canon);
    assert_eq!(open("U1", "sub", "").unwrap().directory, canon.join("sub"));
    assert_eq!(
        open("U1", "", "").unwrap().env,
        vec![("MOQUI_CODE_THREAD_ID".to_string(), "t1".to_string())]
    );
    assert!(open("U1", "../", "").is_err(), "a parent");
    assert!(open("U1", &outside.to_string_lossy(), "").is_err(), "another folder");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        assert!(open("U1", "link", "").is_err(), "a link out");
    }
    assert!(open("U1", "", "WR-other").is_err(), "another work root");
    assert_eq!(open("U2", "", ""), Err("there is no thread t1".to_string()));
}

/// The error code of a socket call, or the answer.
fn call(session: &Session, env: &Env<'_>, method: &str, params: &Json) -> Result<Json, String> {
    session.call(env, method, params).map_err(|frame| {
        let frame: Json = serde_json::from_str(&frame(&json!(1))).unwrap();
        frame["e"]["code"].as_str().unwrap_or_default().to_string()
    })
}

/// `AgentCodeAccess`: users U1 and U2, each a member of one project. U2 reaches none of U1's thread through any command,
/// socket method or stream, and cannot open its terminal. Every method in the table is walked, so a new method is
/// covered when it is added.
#[test]
fn agent_code_access_refuses_the_other_users_thread_on_every_route() {
    let facade = facade();
    let (root1, root2) = (repo("access-1"), repo("access-2"));
    project(&facade, "P1", "U1", &root1);
    project(&facade, "P2", "U2", &root2);
    thread(&facade, "U1", "t1", SECRET, Some("P1"));
    thread(&facade, "U2", "t2", "mine", Some("P2"));
    fs::write(root1.join("a.txt"), "x\n").unwrap();
    checkpoint::capture(&root1, &checkpoint::ref_name("t1", 0)).unwrap();
    fs::write(root1.join("a.txt"), format!("{SECRET}\n")).unwrap();
    checkpoint::capture(&root1, &checkpoint::ref_name("t1", 1)).unwrap();
    set_files_viewed(&facade, "U1", "thread:t1", &["a.txt".into()], true, None, 1)
        .unwrap()
        .unwrap();

    // U2 cannot join U1's project
    assert_eq!(
        command(
            &facade,
            "U2",
            &json!({"type": "thread.create", "commandId": "x-p1", "threadId": "t9",
                                        "projectId": "P1", "modelSelection": {"instanceId": "codex", "model": "m"}})
        ),
        Err("not_found".to_string())
    );
    // every command type on U1's thread
    for kind in command_types() {
        let sent = json!({"type": kind.name, "commandId": format!("x-{}", kind.name), "threadId": "t1",
                          "title": "taken", "modelSelection": {"instanceId": "codex", "model": "m"}});
        let out = command(&facade, "U2", &sent);
        assert!(out.is_err(), "{} answered U2 on t1: {out:?}", kind.name);
    }
    assert_eq!(
        crate::shell::thread_for(&facade, "t1", "U1").unwrap().unwrap()["title"],
        SECRET,
        "t1 unchanged"
    );

    let shell = crate::shell::snapshot(&facade, "U2").unwrap().to_string();
    assert!(!shell.contains(SECRET) && shell.contains("t2"), "{shell}");
    // every socket method and stream with U1's thread in its params
    let runtime = temp("access-runtime");
    let env = Env {
        facade: &facade,
        runtime: &runtime,
    };
    let mut session = Session::new(
        "U2",
        Grant {
            key_scopes: None,
            is_browser_session: true,
        },
    );
    let params = json!({"threadId": "t1", "toTurnCount": 1, "fromTurnCount": 0, "reviewKey": "thread:t1",
                        "paths": ["a.txt"], "command": {"type": "thread.archive", "commandId": "x-ws", "threadId": "t1"}});
    for (n, spec) in METHODS.iter().enumerate() {
        if spec.name.starts_with("settings.update") {
            continue; // no thread; the params are refused as settings
        }
        let text = if spec.stream {
            session
                .open_stream(&env, 100 + n as u64, &json!(100 + n), spec.name, &params)
                .join("\n")
        } else {
            match call(&session, &env, spec.name, &params) {
                Ok(answer) => answer.to_string(),
                Err(code) => {
                    assert!(
                        ["not_found", "invalid_params", "failed"].contains(&code.as_str()),
                        "{}: {code}",
                        spec.name
                    );
                    continue;
                }
            }
        };
        assert!(!text.contains(SECRET), "{} shows U1's thread to U2: {text}", spec.name);
    }
    assert!(
        !runtime.join("agent-code").join("scratch").exists(),
        "no scratch for U2 on t1"
    );
    assert_eq!(
        terminal_plan(
            &facade,
            "U2",
            &ThreadOpening {
                conversation_id: "t1".into(),
                ..ThreadOpening::default()
            }
        ),
        Err("there is no thread t1".to_string())
    );
    // U1 still reads its own thread through the same routes
    let own = Session::new(
        "U1",
        Grant {
            key_scopes: None,
            is_browser_session: true,
        },
    );
    let diff = call(&own, &env, "orchestration.getFullThreadDiff", &params).unwrap();
    assert!(diff["diff"].as_str().unwrap().contains(SECRET));
    let viewed = call(&own, &env, "review.getFilesViewed", &params).unwrap();
    assert_eq!(viewed["files"][0]["path"], "a.txt");
}
