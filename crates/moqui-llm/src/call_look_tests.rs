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

//! A picture of a screen shared in a call: asked for by someone who may, taken once by the sharer's own page, and refused in
//! each other case with why.

use std::time::Duration;

use moqui_core::web::multipart::UploadedFile;

use super::*;
use crate::call_assist::tests::{bed, call, call_with_assist, field, install, login, row, set, Bed};
use crate::provider::fake::{self, Step};
use crate::run::{observe, RunState};

const WAIT: Duration = Duration::from_secs(10);

fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    ::image::RgbImage::from_pixel(80, 50, ::image::Rgb([200, 30, 30]))
        .write_to(&mut out, ::image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// A call whose host ann lets Assist look, with bob sharing his screen; the model sees images.
fn shared(name: &str, call_id: &str) -> Bed {
    let bed = bed(name);
    bed.facade.assume_db_tables();
    let entered = bed.ctx.enter();
    install();
    let call_services = moqui_core::context::framework_dir().join("service/org/moqui/call");
    let failures = moqui_core::service::lint(&[
        call_services.join("CallCaptionServices.xml"),
        call_services.join("CallServices.xml"),
    ])
    .unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    call_with_assist(&bed.facade, call_id);
    set(
        &bed.facade,
        "moqui.call.CallCaptions",
        ("callSessionId", call_id),
        "assistLookOn",
        "Y",
    );
    stage(&bed, call_id, "screen", "bob", "on");
    crate::registry::store_verdict(
        &bed.facade,
        &bed.endpoint,
        "vision",
        crate::registry::Verdict::Yes,
        crate::registry::VerdictSource::Admin,
        None,
    )
    .unwrap();
    drop(entered);
    bed
}

fn stage(bed: &Bed, call_id: &str, kind: &str, user: &str, look: &str) {
    let state = json!({"kind": kind, "callLegId": format!("{call_id}-{user}"), "requests": [], "inkEpoch": 5,
        "assistLook": look});
    let session = ("callSessionId", call_id);
    set(
        &bed.facade,
        "moqui.call.CallSession",
        session,
        "stageState",
        &state.to_string(),
    );
}

fn looks(bed: &Bed) -> Vec<EntityValue> {
    let find = bed.facade.find(LOOK).unwrap().disable_authz();
    find.list().unwrap().iter().cloned().collect()
}

fn look_call(id: &str) -> fake::Reply {
    fake::Reply::steps(vec![
        Step::Tool {
            id: id.to_string(),
            name: "call_screen".to_string(),
            arguments: "{}".to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

/// `user`'s page answers the request `request` of run `run_id` with a picture.
fn answer(user: &str, run_id: &str, request: &str) -> bool {
    login(user);
    let file = UploadedFile::in_memory("frameFile", "frame.png", "image/png", png()).into_value();
    let parameters = [
        ("runId", Value::string(run_id)),
        ("requestId", Value::string(request)),
        ("frameFile", file),
    ];
    let out = call("org.moqui.call.CallCaptionServices.answer#AssistLook", &parameters);
    field(&out, "taken") == "true"
}

/// Ann asks aloud; bob's page alone is asked and its one picture reaches her model; it is hers alone; the call is told of it;
/// and the same request gets no second one.
#[test]
fn a_shared_screen_is_looked_at_once_at_a_directors_request() {
    let bed = shared("look", "CL1");
    let _entered = bed.ctx.enter();
    let replies = vec![
        look_call("l1"),
        look_call("l2"),
        fake::Reply::text("It says the disk is full."),
    ];
    fake::script(&bed.endpoint, replies);
    login("ann");
    let heard = call(
        "org.moqui.call.CallCaptionServices.hear#CallAssist",
        &[
            ("callSessionId", Value::string("CL1")),
            ("callLegId", Value::string("CL1-ann")),
            ("text", Value::string("Assist, what is the error here?")),
        ],
    );
    let run_id = field(&heard, "runId");
    assert_eq!(
        run::wait_for(&bed.factory, &run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    assert!(observe::settle(&bed.factory, WAIT));
    let paused = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    let request = paused.pause_ref.clone().unwrap();
    let asked = looks(&bed);
    assert_eq!(asked.len(), 1, "the sharer's page was asked");
    assert_eq!(
        (text(&asked[0], "callLegId"), text(&asked[0], "askedByUserId")),
        ("CL1-bob".into(), "ann".into())
    );
    assert!(text(&asked[0], "takenDate").is_empty());
    let told = fake::requests(&bed.endpoint)[0].to_string();
    assert!(told.contains("bob shares a screen in this call"), "{told}");

    assert!(!answer("ann", &run_id, &request), "not the asker's page");
    assert!(!answer("carl", &run_id, &request), "nor another's");
    assert!(
        !answer("bob", &run_id, "look:cCL1:CL1-bob:5:other@1"),
        "nor for another request"
    );
    assert!(answer("bob", &run_id, &request));
    assert!(!answer("bob", &run_id, &request), "taken once");
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(observe::settle(&bed.factory, WAIT));

    let sent = fake::requests(&bed.endpoint);
    let messages = sent.last().unwrap()["messages"].as_array().unwrap().clone();
    let results: Vec<&Json> = messages.iter().filter(|message| message["role"] == "tool").collect();
    assert_eq!(results.len(), 2, "{messages:?}");
    assert_eq!(results[0]["images"].as_array().map(Vec::len), Some(1), "{}", results[0]);
    assert!(
        results[0].to_string().contains("bob's shared screen, 80 x 50"),
        "{}",
        results[0]
    );
    assert!(results[1].to_string().contains("has had its picture"), "{}", results[1]);
    assert!(!text(&looks(&bed)[0], "takenDate").is_empty(), "everyone is told of it");
    assert_eq!(
        names_of_run(&bed.facade, &run_id),
        ["bob's shared screen"],
        "and the chat names it"
    );

    let artifacts = bed
        .facade
        .find("moqui.agent.AgentArtifact")
        .unwrap()
        .disable_authz()
        .list()
        .unwrap();
    let picture = format!("F{}", text(artifacts.values().first().unwrap(), "artifactId"));
    let of = |user: &str| store::of_conversation(&bed.facade, user, &paused.conversation_id, &picture).unwrap();
    assert!(of("ann").is_some() && of("bob").is_none() && of("carl").is_none());
}

/// Each reason for no picture, said so that it can be told.
#[test]
fn a_share_that_may_not_be_looked_at_says_why() {
    let bed = shared("look-rules", "CL2");
    let _entered = bed.ctx.enter();
    let facade = &bed.facade;
    let why = |user: &str| share_of(facade, "CL2", user).unwrap().expect_err("no share to look at");
    let share = share_of(facade, "CL2", "ann").unwrap().unwrap();
    assert_eq!(
        (share.leg.as_str(), share.user.as_str(), share.epoch),
        ("CL2-bob", "bob", 5)
    );
    assert_eq!(
        Asked::of(&format!("{}@17", Asked::key(&share, "t:1"))).unwrap().leg,
        "CL2-bob"
    );
    assert!(crate::tools::page::Asked::of(&format!("{}@17", Asked::key(&share, "t1"))).is_none());

    // whoever may not ask Assist in the call gets no tool for it, and no word of it
    assert!(why("bob").contains("may not ask Assist there"));
    assert_eq!(offer(facade, "CL2", "bob"), Offer::default());
    assert_eq!(offer(facade, "CL2", "gus"), Offer::default(), "a guest");
    let room = text(
        &one(facade, "moqui.call.CallSession", "callSessionId", "CL2")
            .unwrap()
            .unwrap(),
        "chatRoomId",
    );
    let offered = offer_in_room(facade, &room, "carl");
    assert_eq!(offered.caps, ["call.look", "call:CL2"], "asked in the call's chat");

    for (kind, sharer, look, expected) in [
        ("browser", "bob", "on", "presenter's own browser"),
        ("follow", "bob", "on", "presents a screen of this system"),
        ("board", "bob", "on", "A whiteboard"),
        ("screen", "nobody", "on", "Nobody shares"),
        ("screen", "gus", "on", "a guest's screen"),
        ("screen", "bob", "off", "turned off Assist's looking"),
    ] {
        stage(&bed, "CL2", kind, sharer, look);
        let said = why("ann");
        assert!(said.contains(expected), "{kind}: {said}");
    }
    stage(&bed, "CL2", "screen", "bob", "on");
    set(facade, LEG, ("callLegId", "CL2-bob"), "legTypeEnumId", "CltScreen");
    assert!(why("ann").contains("shares from a phone"));
    set(facade, LEG, ("callLegId", "CL2-bob"), "legTypeEnumId", "CltWeb");

    let session = ("callSessionId", "CL2");
    set(facade, "moqui.call.CallCaptions", session, "assistLookOn", "N");
    assert!(why("ann").contains("No host of the call lets Assist look"));
    let offered = offer(facade, "CL2", "ann");
    assert!(offered.caps.is_empty() && offered.line.unwrap().contains("which you cannot see"));
    set(facade, "moqui.call.CallCaptions", session, "assistLookOn", "Y");
    set(facade, "moqui.call.CallSession", session, "encryptionMode", "sframe");
    assert!(why("ann").contains("end-to-end encrypted"));
    set(facade, "moqui.call.CallSession", session, "encryptionMode", "dtls-srtp");
    set(facade, LEG, ("callLegId", "CL2-ann"), "statusId", "ClsLeft");
    assert!(why("ann").contains("not in the call now"));

    // a few a minute in a call, whoever asks
    let none = || too_many(facade, "CL2", "R1").unwrap();
    assert_eq!(none(), None);
    for at in 0..A_MINUTE {
        let id = format!("look-{at}");
        row(
            facade,
            LOOK,
            &[("callAssistLookId", &id), ("callSessionId", "CL2"), ("runId", "other")],
        );
    }
    let now = moqui_core::user::stamp_value(run::now_millis());
    let all = facade.find(LOOK).unwrap().disable_authz();
    all.update_all([("askedDate".to_string(), now)]).unwrap();
    assert!(none().unwrap().contains("a few times in the last minute"));
    set(facade, "moqui.call.CallSession", session, "statusId", "CssEnded");
    assert!(why("ann").contains("The call is over"));
}

/// The sharer's no, and a page that says nothing, come to the model as an answer it can give.
#[test]
fn a_sharers_no_and_a_silent_page_are_answers_too() {
    let bed = shared("look-no", "CL3");
    let _entered = bed.ctx.enter();
    let mut told = Vec::new();
    for says_no in [true, false] {
        fake::script(
            &bed.endpoint,
            vec![look_call("l1"), fake::Reply::text("I cannot see it.")],
        );
        login("ann");
        let request = run::StartRequest {
            user_id: "ann".to_string(),
            surface: crate::prompt::Surface::Chat,
            text: "What is the error?".to_string(),
            extra_caps: offer(&bed.facade, "CL3", "ann").caps,
            ..run::StartRequest::default()
        };
        let started = run::start_run(&bed.factory, &request).unwrap();
        assert_eq!(
            run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
            RunState::InputRequired
        );
        let paused = run::load_run(&bed.facade, &started.run_id).unwrap().unwrap();
        if says_no {
            login("bob");
            let parameters = [
                ("runId", Value::string(&started.run_id)),
                ("requestId", Value::string(paused.pause_ref.unwrap())),
                ("problem", Value::string("off")),
            ];
            let out = call("org.moqui.call.CallCaptionServices.answer#AssistLook", &parameters);
            assert_eq!(field(&out, "taken"), "true");
        }
        let until = std::time::Instant::now() + WAIT;
        while run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap() != RunState::Completed {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
        told.push(fake::requests(&bed.endpoint).last().unwrap().to_string());
    }
    assert!(told[0].contains("The sharer turned off"), "{}", told[0]);
    assert!(told[1].contains("gave no picture in 1 seconds"), "{}", told[1]);
    assert!(
        looks(&bed).iter().all(|look| text(look, "takenDate").is_empty()),
        "nobody is told that it looked"
    );
}
