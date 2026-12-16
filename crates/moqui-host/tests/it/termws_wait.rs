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

//! A run of the dev agent that waits on a command in a shell (docs/ai/Assist.md "Long waits"), with a real bash and the
//! command's end after the server started again. The rest of a wait is in moqui-llm's `run/waits_tests.rs`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "tui"))]

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_llm::provider::fake::{self, Reply};
use moqui_llm::run::{self, state::RunState};
use moqui_llm::tools::PauseKind;
use serde_json::json;

use crate::termws::{
    integrated_bash_on_path, terminal_call, terminal_service, tool_gate, tool_results, tool_run, waiting_on, Page,
    TOOL_ENDPOINT,
};

/// The state of run `run_id` once it is one of `wanted`.
fn reaches(factory: &Arc<ExecutionContextFactory>, run_id: &str, wanted: impl Fn(&run::RunRow) -> bool) -> run::RunRow {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        run::wait_for(factory, run_id, Duration::from_secs(30)).unwrap();
        let row = run::load_run(&factory.entity().unwrap(), run_id).unwrap().unwrap();
        if wanted(&row) {
            return row;
        }
        assert!(Instant::now() < deadline, "{row:?}: {:?}", tool_results());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_run_waits_out_a_long_command_over_a_restart() {
    if !crate::common::own_process() || !integrated_bash_on_path() {
        return;
    }
    let gate = tool_gate("termws-wait");
    let factory = Arc::clone(gate.server.factory());
    let page = Page::signed_in(gate.server.address(), "john.doe");
    factory.flush_sessions().unwrap();
    let opened = page.call(
        "open",
        Some(json!({"kind": "host", "profileName": "ib", "cols": 80, "rows": 24})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let context = factory.new_context();
    let entered = context.enter();
    fake::clear(TOOL_ENDPOINT);

    // a command still going at its timeout, until the test says: the run waits it out, over a restart of the server
    let over = std::env::temp_dir().join(format!("moqui-termws-wait-{}", std::process::id()));
    let _ = std::fs::remove_file(&over);
    let line = format!(
        "until [ -e {} ]; do sleep 0.1; done; (echo late-$((2+3)); exit 5)",
        over.display()
    );
    let (run_id, _) = tool_run(
        &factory,
        vec![
            terminal_call(
                "l1",
                json!({"action": "run", "sessionId": id, "text": line, "timeoutSeconds": 1}),
            ),
            Reply::text("It failed."),
        ],
    );
    page.decide(&waiting_on(&factory, &run_id).approval_id, "approve");
    let waits = reaches(&factory, &run_id, |run| run.pause_kind == Some(PauseKind::Wait));
    assert!(waits.lease_owner.is_none());
    let key = waits.pause_ref.unwrap();
    let from = key
        .strip_prefix(&format!("{id}:"))
        .and_then(|rest| rest.split('@').next())
        .unwrap_or_else(|| panic!("{key}"));
    drop(entered);
    drop(context);
    drop(factory);
    let gate = gate.restart();
    let factory = Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();
    // the server knows of no send now: a wait goes on from its count, and the line typed there is not its output
    let look = |pattern: &str| {
        let parameters = [
            ("sessionId", id.as_str()),
            ("fromCount", from),
            ("pattern", pattern),
            ("timeoutSeconds", "0"),
        ];
        terminal_service(&gate, "john.doe", "wait#TerminalSession", &parameters).0
    };
    let typed = look("late-");
    assert_eq!(
        (&typed["timedOut"], &typed["matched"]),
        (&json!(true), &json!("")),
        "{typed}"
    );
    std::fs::write(&over, "").unwrap();
    let done = reaches(&factory, &run_id, |run| run.state.is_terminal());
    assert_eq!(done.state, RunState::Completed);
    let results = tool_results();
    let said = results.last().map(String::as_str).unwrap_or_default();
    assert!(
        said.contains("exit status 5") && said.contains(">late-5<"),
        "{results:?}"
    );
    assert_eq!(look("^late-5$")["matched"], "pattern");
    let _ = std::fs::remove_file(&over);
    terminal_service(&gate, "john.doe", "close#TerminalSession", &[("sessionId", &id)]);
}
