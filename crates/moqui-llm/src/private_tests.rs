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

//! A private conversation on the scripted provider: `assist` on `<bed>-a`, elsewhere, with a local model `<bed>-near` that
//! the tests turn off.

use super::*;
use crate::approval::{decide, Channel, Decider, Decision};
use crate::provider::fake;
use crate::run::model::tests::{asked, bed, down, ended, row, rows, set, start, turn_in, worker_run, Bed, USER};
use crate::run::tasks::tests::{calls, give, last_sent, run_of};
use crate::run::{start_run, RunRow, RunState, StartRequest, RUN};

const BINDS: &str = r#"<bind feature="assist" model="NAME-a"/>"#;
const SECRET: &str = "SEVERANCE-5512";

/// A conversation with one answer on `<bed>-a`.
fn begun(bed: &Bed, name: &str) -> RunRow {
    fake::script(&format!("{name}-a"), vec![fake::Reply::text("Hello")]);
    let run_id = start(bed);
    assert_eq!(ended(bed, &run_id), RunState::Completed);
    run_of(bed, &run_id)
}

fn no_local(bed: &Bed, name: &str, off: bool) {
    let model = format!("{name}-near");
    set(
        bed,
        "moqui.llm.LlmModel",
        ("modelId", &model),
        "disabled",
        if off { "Y" } else { "N" },
    );
}

fn field(bed: &Bed, conversation_id: &str, name: &str) -> Option<String> {
    text_of(&rows(bed, CONVERSATION, "conversationId", conversation_id)[0], name)
}

fn error_of(bed: &Bed, run_id: &str) -> (String, String) {
    let run = &rows(bed, RUN, "agentRunId", run_id)[0];
    (
        text_of(run, "errorCode").unwrap_or_default(),
        text_of(run, "errorText").unwrap_or_default(),
    )
}

/// While a local model can answer it does, whatever the agent is bound to, and taken back the conversation stays there.
#[test]
fn a_private_conversation_goes_to_a_local_model() {
    let bed = bed("privlocal", BINDS);
    let _entered = bed.ctx.enter();
    let first = begun(&bed, "privlocal");
    make(&bed.facade, &first.conversation_id, None).unwrap();
    fake::script(
        "privlocal-near",
        vec![fake::Reply::text("Here"), fake::Reply::text("Still")],
    );
    let turn = turn_in(&bed, &first, SECRET);
    assert_eq!(ended(&bed, &turn), RunState::Completed);
    assert_eq!((asked("privlocal-a"), asked("privlocal-near")), (1, 1));

    take_back(&bed.facade, &first.conversation_id).unwrap();
    assert!(!is_private(&bed.facade, &first.conversation_id));
    let turn = turn_in(&bed, &first, "And now?");
    assert_eq!(ended(&bed, &turn), RunState::Completed);
    assert_eq!((asked("privlocal-a"), asked("privlocal-near")), (1, 2));
}

/// With none it sends nothing until its user was told where it goes, then goes there and nowhere else.
#[test]
fn with_no_local_model_its_user_is_told_before_anything_is_sent() {
    let bed = bed("privtold", BINDS);
    let _entered = bed.ctx.enter();
    let first = begun(&bed, "privtold");
    no_local(&bed, "privtold", true);
    make(&bed.facade, &first.conversation_id, None).unwrap();
    let turn = turn_in(&bed, &first, SECRET);
    assert_eq!(ended(&bed, &turn), RunState::Failed);
    let (code, text) = error_of(&bed, &turn);
    assert_eq!(code, TOLD_CODE);
    assert!(text.contains("Nothing was sent"), "{text}");
    assert_eq!(asked("privtold-a"), 1, "only the answer from before");

    fake::script("privtold-a", vec![fake::Reply::text("Yes")]);
    let turn = turn_in(&bed, &first, "Go on");
    assert_eq!(ended(&bed, &turn), RunState::Completed);
    assert!(last_sent("privtold-a").contains(SECRET), "the message kept is sent now");

    // bound to another endpoint since: told again
    set(
        &bed,
        "moqui.llm.LlmFeatureBinding",
        ("featureId", "assist"),
        "modelId",
        "privtold-b",
    );
    let turn = turn_in(&bed, &first, "And there?");
    assert_eq!((ended(&bed, &turn), asked("privtold-b")), (RunState::Failed, 0));

    // it went out as its user was told, so taking it back holds it to nothing
    take_back(&bed.facade, &first.conversation_id).unwrap();
    assert_eq!(field(&bed, &first.conversation_id, "localOnly"), None);
}

/// A local model that does not answer is as none: its user is told, and the next message goes on.
#[test]
fn a_local_model_that_is_gone_later_is_told_too() {
    let bed = bed("privgone", BINDS);
    let _entered = bed.ctx.enter();
    let first = begun(&bed, "privgone");
    make(&bed.facade, &first.conversation_id, None).unwrap();
    fake::script("privgone-near", down());
    let turn = turn_in(&bed, &first, SECRET);
    assert_eq!(ended(&bed, &turn), RunState::Failed);
    assert_eq!((error_of(&bed, &turn).0.as_str(), asked("privgone-a")), (TOLD_CODE, 1));
    fake::script("privgone-near", down());
    fake::script("privgone-a", vec![fake::Reply::text("Yes")]);
    let turn = turn_in(&bed, &first, "Go on");
    assert_eq!((ended(&bed, &turn), asked("privgone-a")), (RunState::Completed, 2));
}

/// One held to local models by a rule still fails with none, private or not.
#[test]
fn a_held_conversation_never_goes_out() {
    let bed = bed("privheld", BINDS);
    let _entered = bed.ctx.enter();
    let first = begun(&bed, "privheld");
    crate::run::model::hold_local(&bed.facade, &first.conversation_id).unwrap();
    make(&bed.facade, &first.conversation_id, None).unwrap();
    no_local(&bed, "privheld", true);
    for _ in 0..2 {
        let turn = turn_in(&bed, &first, SECRET);
        assert_eq!(ended(&bed, &turn), RunState::Failed);
        assert_eq!(error_of(&bed, &turn).0, "no_model");
    }
    assert_eq!(asked("privheld-a"), 1);
}

/// A worker's conversation is private while its manager's is, and its calls stay local as well.
#[test]
fn a_worker_of_a_private_conversation_is_private() {
    let bed = bed(
        "privwork",
        r#"<bind feature="assist" model="NAME-a"/><bind feature="explore" model="NAME-b"/>"#,
    );
    let _entered = bed.ctx.enter();
    let first = begun(&bed, "privwork");
    make(&bed.facade, &first.conversation_id, None).unwrap();
    fake::script("privwork-near", {
        let mut replies = vec![calls(&[give("explore")])];
        replies.extend((0..4).map(|_| fake::Reply::text("Done")));
        replies
    });
    let turn = turn_in(&bed, &first, "Have it looked at");
    ended(&bed, &turn);
    let worker = run_of(&bed, &worker_run(&bed, &turn, "explore"));
    assert!(is_private(&bed.facade, &worker.conversation_id));
    assert!(run_is_private(&bed.facade, &worker.run_id));
    assert_eq!((asked("privwork-a"), asked("privwork-b")), (1, 0));
    take_back(&bed.facade, &first.conversation_id).unwrap();
    assert!(!is_private(&bed.facade, &worker.conversation_id));
}

/// A read of another system asks its user, in Auto-approve too, and sends nothing before; elsewhere it does not ask.
#[test]
fn a_call_to_another_system_asks_each_time() {
    use crate::tools::remote_tests::{mcp_fixture, server_row, tool_row};
    let server = mcp_fixture();
    let bed = bed("privout", BINDS);
    let _entered = bed.ctx.enter();
    crate::mcp::client::forget_lists();
    let url = format!("http://127.0.0.1:{}/mcp", server.port);
    for (entity, fields) in [server_row("files", &url), tool_row("files", "read_file", "AgclRead")] {
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
        row(&bed.facade, entity, &fields);
    }
    let told = || {
        let seen = moqui_lib::sync::lock(&server.seen);
        seen.iter().map(|one| one.json().to_string()).collect::<String>()
    };
    let read = |path: &str| {
        calls(&[(
            "run_tool",
            json!({"name": "mcp__files__read_file", "parameters": {"path": path}}),
        )])
    };
    fake::script("privout-a", vec![read("open.txt"), fake::Reply::text("Read")]);
    let caps = vec![crate::tools::caps::APPROVAL_INLINE.to_string()];
    let ask = |conversation_id: Option<String>, text: &str| StartRequest {
        user_id: USER.to_string(),
        conversation_id,
        text: text.to_string(),
        client_caps: Some(caps.clone()),
        mode: Some(crate::approval::mode::Mode::Auto),
        ..StartRequest::default()
    };
    let first = start_run(&bed.factory, &ask(None, "Read it")).unwrap();
    assert_eq!(ended(&bed, &first.run_id), RunState::Completed);
    assert!(told().contains("open.txt"));

    make(&bed.facade, &first.conversation_id, None).unwrap();
    for (path, yes) in [("secret-1.txt", true), ("secret-2.txt", false), ("secret-3.txt", true)] {
        fake::script("privout-near", vec![read(path), fake::Reply::text("Read")]);
        let turn = start_run(&bed.factory, &ask(Some(first.conversation_id.clone()), "Another")).unwrap();
        crate::run::model::tests::until(|| run_of(&bed, &turn.run_id).state.is_paused());
        assert!(!told().contains(path), "nothing goes before the yes");
        let card = &rows(&bed, crate::approval::APPROVAL, "agentRunId", &turn.run_id)[0];
        assert!(text_of(card, "argumentsJson").unwrap().contains(path));
        let decision = if yes {
            Decision::Approve { arguments: None }
        } else {
            Decision::Reject {
                feedback: "No".to_string(),
                pasted: Vec::new(),
            }
        };
        let id = text_of(card, "agentApprovalId").unwrap();
        decide(&bed.factory, &id, &Decider::scripted(USER, Channel::Drawer), &decision).unwrap();
        ended(&bed, &turn.run_id);
        assert_eq!(told().contains(path), yes, "{path}");
    }

    // an image is of a feature's model, held as the conversation's other model calls are: nobody is asked
    let paint = calls(&[(
        "run_tool",
        json!({"name": "make_image", "parameters": {"prompt": "A fox"}}),
    )]);
    fake::script("privout-near", vec![paint, fake::Reply::text("No image model here")]);
    let turn = start_run(&bed.factory, &ask(Some(first.conversation_id), "Paint a fox")).unwrap();
    assert_eq!(ended(&bed, &turn.run_id), RunState::Completed);
    assert!(rows(&bed, crate::approval::APPROVAL, "agentRunId", &turn.run_id).is_empty());
}
