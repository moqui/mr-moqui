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

//! `run#TerminalCommand` in real shells (docs/ui/Terminal.md "Driving a session"): bash with the shell integration,
//! whose marks say where a command starts and ends, and a plain sh, which has none.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "tui"))]

use crate::termws::{helper_property, integrated_bash_on_path, read_messages_until, terminal_service, Page};
use serde_json::json;
use tungstenite::Message;

/// A run answers its command's exit status and its own output alone: of a subshell, a failure, a line that does not
/// parse, a comment, and one still going when the time runs out, which a run with no text goes on with. While it runs
/// another is refused, as are several lines, and a shell with no marks is refused by name.
#[test]
fn a_run_answers_a_commands_status_and_its_own_output() {
    if !crate::common::own_process() || !integrated_bash_on_path() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_properties(
        "termws-run",
        None,
        r#"<terminal><host-profile name="plain" command="sh"/>
            <host-profile name="ib" command="bash" integration="true"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
    );
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    let open = |profile: &str| {
        let opened = page.call("open", Some(json!({"kind": "host", "profileName": profile})));
        opened["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("{opened}"))
            .to_string()
    };
    let id = open("ib");
    let run = |parameters: &[(&str, &str)]| {
        let mut all = vec![("sessionId", id.as_str()), ("timeoutSeconds", "20")];
        all.retain(|(name, _)| !parameters.iter().any(|(given, _)| given == name));
        all.extend_from_slice(parameters);
        terminal_service(&gate, "john.doe", "run#TerminalCommand", &all).0
    };
    // at once after the open: the first prompt is waited for
    let first = run(&[("text", "echo run-$((4+5))")]);
    assert_eq!(
        (&first["finished"], &first["exitStatus"], &first["output"]),
        (&json!(true), &json!(0), &json!("run-9")),
        "{first}"
    );
    let failed = run(&[("text", "(echo in-a-subshell; exit 3)")]);
    assert_eq!(
        (&failed["exitStatus"], &failed["output"]),
        (&json!(3), &json!("in-a-subshell")),
        "{failed}"
    );
    let unparsed = run(&[("text", "echo )")]);
    assert_eq!(unparsed["exitStatus"], 2, "{unparsed}");
    assert!(
        unparsed["output"]
            .as_str()
            .is_some_and(|output| output.contains("syntax error")),
        "{unparsed}"
    );
    let comment = run(&[("text", "# nothing")]);
    assert_eq!(
        (&comment["finished"], &comment["started"], &comment["exitStatus"]),
        (&json!(true), &json!(false), &serde_json::Value::Null),
        "{comment}"
    );
    // a `<` is the shell's, not HTML
    let redirected = run(&[("text", "sort < /dev/null && echo '<b>'")]);
    assert_eq!(
        (&redirected["exitStatus"], &redirected["output"]),
        (&json!(0), &json!("<b>")),
        "{redirected}"
    );
    // a history expansion that fails draws the prompt again with no mark of its own, and the next run goes on
    let expanded = run(&[("text", "echo \"!nosuch\"")]);
    assert_eq!(
        (&expanded["finished"], &expanded["started"], &expanded["exitStatus"]),
        (&json!(true), &json!(false), &serde_json::Value::Null),
        "{expanded}"
    );
    assert!(
        expanded["output"]
            .as_str()
            .is_some_and(|output| output.ends_with("event not found")),
        "{expanded}"
    );
    // what the user has half typed is not joined
    let mut window = page.attach(&id, None);
    window.send(Message::Binary(b"echo half ".to_vec().into())).unwrap();
    read_messages_until(&mut window, "echo half ").unwrap();
    let joined = run(&[("text", "typed")]);
    assert_eq!(joined["reasonCode"], "busy", "{joined}");
    window.send(Message::Binary(b"\x03".to_vec().into())).unwrap();
    let slow = run(&[
        ("text", "echo begun; read -r answer; echo got $answer"),
        ("timeoutSeconds", "1"),
    ]);
    assert_eq!(
        (&slow["timedOut"], &slow["output"]),
        (&json!(true), &json!("begun")),
        "{slow}"
    );
    assert_eq!(run(&[("text", "pwd")])["reasonCode"], "busy");
    assert_eq!(run(&[("text", "cd /\nls")])["reasonCode"], "badInput");
    terminal_service(
        &gate,
        "john.doe",
        "send#TerminalInput",
        &[("sessionId", &id), ("text", "yes"), ("keys", "Enter")],
    );
    let from = slow["from"].to_string();
    let went_on = run(&[("fromCount", &from)]);
    assert_eq!(went_on["exitStatus"], 0, "{went_on}");
    assert_eq!(went_on["output"], "begun\nyes\ngot yes", "{went_on}");
    // the line that ends the shell: the session's own end is its answer
    let ended = run(&[("text", "echo bye; exit 4")]);
    assert_eq!(
        (&ended["finished"], &ended["state"], &ended["exitStatus"]),
        (&json!(true), &json!("ended"), &json!(4)),
        "{ended}"
    );
    assert!(
        ended["output"].as_str().is_some_and(|output| output.starts_with("bye")),
        "{ended}"
    );

    let plain = open("plain");
    let unmarked = run(&[("sessionId", &plain), ("text", "echo hi")]);
    assert_eq!(unmarked["reasonCode"], "noMarks", "{unmarked}");
    page.call("close", Some(json!({"sessionId": plain})));
}
