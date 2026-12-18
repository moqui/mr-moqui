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

//! C4: the TUI and CLI views on every shared reducer vector, and on a full thread snapshot.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::{
    board, cli_threads, cluster_panel, groups, header, landing_panel, mr_links_panel, thread, thread_list, threads,
    NO_PROJECT,
};
use crate::layout::display_width;

fn vectors() -> Vec<Value> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/agent-code/reducer");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .expect("the reducer vectors")
        .map(|e| e.expect("an entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| serde_json::from_str(&std::fs::read_to_string(p).expect("a vector")).expect("vector json"))
        .collect()
}

fn fits(lines: &[String], width: usize) {
    for line in lines {
        assert!(display_width(line) <= width, "{line:?} is wider than {width}");
    }
}

#[test]
fn every_vector_state_renders_each_thread_once_and_no_removed_thread() {
    let all = vectors();
    assert!(all.len() >= 10, "the shared vectors are missing");
    for vector in all {
        let name = vector["name"].as_str().unwrap_or("?").to_string();
        let state = &vector["expect"]["state"];
        for width in [24, 80] {
            match vector["reducer"].as_str() {
                Some("shell") => {
                    let list = thread_list(state, width);
                    let cards = board(state, width);
                    fits(&list, width);
                    fits(&cards, width);
                    if state["status"] == "live" {
                        let table = cli_threads(state);
                        assert_eq!(table.lines().count(), threads(state).len(), "{name}");
                        for t in threads(state) {
                            let id = t["id"].as_str().unwrap_or("");
                            assert_eq!(
                                table.lines().filter(|l| l.starts_with(&format!("{id}\t"))).count(),
                                1,
                                "{name}"
                            );
                        }
                    } else {
                        assert_eq!(cli_threads(state), "", "{name}");
                        assert_eq!(list.len(), 2, "{name}: a state that is not live shows no rows");
                    }
                    for removed in state["removed"].as_array().into_iter().flatten() {
                        let id = removed.as_str().unwrap_or("");
                        assert!(
                            !cli_threads(state).contains(&format!("{id}\t")),
                            "{name}: {id} came back"
                        );
                    }
                }
                Some("thread") => {
                    let view = thread(state, width);
                    fits(&view, width);
                    if state["status"] == "ended" {
                        assert!(view[1].contains("ended"), "{name}");
                        assert_eq!(view.len(), 2, "{name}: an ended thread shows no content");
                    }
                }
                other => panic!("{name}: unknown reducer {other:?}"),
            }
        }
    }
}

fn live(threads: Value) -> Value {
    json!({"status": "live", "generation": "g1", "top": 3, "floor": 0, "seen": [], "threads": threads,
           "threadSeq": {}, "removed": []})
}

#[test]
fn the_list_orders_by_newest_update_and_the_connection_shows_only_in_the_header() {
    let state = live(json!({
        "a": {"id": "a", "title": "Old", "updatedAt": "2026-12-01T00:00:00Z"},
        "b": {"id": "b", "title": "New", "updatedAt": "2026-12-08T00:00:00Z", "runStatus": "working"},
    }));
    let list = thread_list(&state, 40);
    assert!(list[0].starts_with("Threads") && list[0].ends_with("[live]"));
    assert_eq!(list[1].trim(), "New  working");
    assert_eq!(list[2].trim(), "Old  idle");
    let resync = json!({"status": "resync", "threads": {}});
    assert!(header("Threads", &resync, 40).ends_with("[resyncing]"));
    assert_eq!(thread_list(&resync, 40)[1], "Reloading the thread list.");
}

#[test]
fn the_board_groups_cards_by_project_with_no_project_last() {
    let state = live(json!({
        "a": {"id": "a", "title": "Fix login", "projectId": "web", "workRootId": "wr1"},
        "b": {"id": "b", "title": "Notes"},
        "c": {"id": "c", "title": "Add API", "projectId": "api", "runStatus": "working"},
    }));
    let lines = board(&state, 60);
    assert_eq!(
        lines[1..],
        [
            "api (1)".to_string(),
            "  [working] Add API".to_string(),
            "web (1)".to_string(),
            "  [idle] Fix login  root wr1".to_string(),
            format!("{NO_PROJECT} (1)"),
            "  [idle] Notes".to_string(),
        ]
    );
}

#[test]
fn the_thread_view_shows_messages_rollbacks_tools_and_pending_approvals() {
    let view = json!({"threadId": "t1", "status": "live", "generation": "g1", "sequence": 4, "snapshot": {
        "thread": {"id": "t1", "title": "Fix login"},
        "messages": [
            {"role": "user", "rolledBack": false, "parts": [{"kind": "text", "text": "Fix it\nplease"}]},
            {"role": "assistant", "rolledBack": true, "parts": [
                {"kind": "reasoning", "text": "look"}, {"kind": "tool", "toolCallId": "c1"}]},
        ],
        "approvals": [{"status": "pending"}, {"status": "decided"}],
    }});
    let lines = thread(&view, 40);
    assert!(lines[0].starts_with("Fix login"));
    assert_eq!(
        lines[1..],
        [
            "user:",
            "  Fix it",
            "  please",
            "assistant (rolled back):",
            "  [thinking] look",
            "  [tool c1]",
            "1 approval(s) wait for you.",
        ]
    );
}

#[test]
fn the_cli_table_keeps_one_line_per_thread_when_a_title_has_tabs() {
    let state = live(json!({"a": {"id": "a", "title": "x\ty\nz", "projectId": "p"}}));
    assert_eq!(cli_threads(&state), "a\tp\tidle\tx y z\n");
}

#[test]
fn the_board_groups_match_the_shared_twin_vector() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/agent-code/views/board-groups.json");
    let vector: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("the vector")).expect("json");
    let got: Vec<Value> = groups(&vector["state"])
        .into_iter()
        .map(|(project, cards)| json!({"project": project, "threads": cards.iter().map(|c| c["id"].clone()).collect::<Vec<_>>()}))
        .collect();
    assert_eq!(Value::Array(got), vector["expect"]);
}

#[test]
fn kernel_panels_render_smithy_landings_mrs_and_cluster_gpus() {
    let landings = vec![json!({
        "landingId": "land-1",
        "status": "AglrVerifying",
        "attempt": 2,
        "candidateCommit": "abcdef1234567890"
    })];
    let l_lines = landing_panel(&landings, 60);
    assert_eq!(l_lines[0], "Landing Queue (Smithy)");
    assert!(l_lines[1].contains("land-1") && l_lines[1].contains("abcdef12"));

    let mrs = vec![json!({
        "displayKey": "acme/app#42",
        "hostKind": "smithy",
        "state": "open",
        "watch": {"until": "merged"}
    })];
    let m_lines = mr_links_panel(&mrs, 60);
    assert!(m_lines[1].contains("acme/app#42 (smithy) open [watching]"));

    let nodes = vec![json!({"name": "gpu-node-01", "ready": true, "heavy": "1", "gpus": 2})];
    let switches = vec![json!({"scope": "cell", "scopeId": "*", "reason": "drill"})];
    let c_lines = cluster_panel(&nodes, &switches, 60);
    assert!(c_lines[1].contains("gpu-node-01") && c_lines[1].contains("gpu=2"));
    assert!(c_lines[2].contains("SWITCH cell:* (drill)"));
}
