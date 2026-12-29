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
        "stageStateJson",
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
    completed(&bed, &run_id);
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
        [json!({"name": "bob", "screen": true})],
        "and the chat names it"
    );

    let artifacts = bed
        .facade
        .find("moqui.agent.AgentArtifact")
        .unwrap()
        .disable_authz()
        .list()
        .unwrap();
    let picture = format!("F{}", text(artifacts.values().first().unwrap(), "agentArtifactId"));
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
    // the person's own no holds whatever the stage says
    let bobs = ("callParticipantId", "CL2-P-bob");
    set(facade, PARTICIPANT, bobs, "assistLookOff", "Y");
    assert!(why("ann").contains("turned off Assist's looking"));
    set(facade, PARTICIPANT, bobs, "assistLookOff", "N");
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
            &[
                ("callAssistLookId", &id),
                ("callSessionId", "CL2"),
                ("agentRunId", "other"),
            ],
        );
    }
    let now = moqui_core::user::stamp_value(run::now_millis());
    let all = facade.find(LOOK).unwrap().disable_authz();
    all.update_all([("askedDate".to_string(), now)]).unwrap();
    assert!(none().unwrap().contains("a few times in the last minute"));
    set(facade, "moqui.call.CallSession", session, "statusId", "CssEnded");
    assert!(why("ann").contains("The call is over"));
}

/// Ann asks in the chat of `call_id`, and her run now waits for bob's page. Out: the run and the request.
fn ask(bed: &Bed, call_id: &str, replies: Vec<fake::Reply>) -> (String, String) {
    fake::script(&bed.endpoint, replies);
    login("ann");
    let request = run::StartRequest {
        user_id: "ann".to_string(),
        surface: crate::prompt::Surface::Chat,
        text: "What is the error?".to_string(),
        extra_caps: offer(&bed.facade, call_id, "ann").caps,
        ..run::StartRequest::default()
    };
    let started = run::start_run(&bed.factory, &request).unwrap();
    let state = run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
    assert_eq!(state, RunState::InputRequired);
    let paused = run::load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    assert!(observe::settle(&bed.factory, WAIT));
    (started.run_id, paused.pause_ref.unwrap())
}

/// Wait until the run ended, as it must.
fn completed(bed: &Bed, run_id: &str) {
    let latest = std::time::Instant::now() + WAIT;
    while run::wait_for(&bed.factory, run_id, WAIT).unwrap() != RunState::Completed {
        assert!(std::time::Instant::now() < latest);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn last_told(bed: &Bed) -> String {
    fake::requests(&bed.endpoint).last().unwrap().to_string()
}

fn taken(bed: &Bed) -> usize {
    let looks = looks(bed);
    looks.iter().filter(|look| !text(look, "takenDate").is_empty()).count()
}

/// A page that says nothing or could not draw gives an answer that says that there is no picture, and why; it does not use
/// the request up, so the same run may ask again and gets one.
#[test]
fn a_try_with_no_picture_says_so_and_leaves_the_request_its_picture() {
    let bed = shared("look-no", "CL3");
    let _entered = bed.ctx.enter();
    let (run_id, _) = ask(
        &bed,
        "CL3",
        vec![look_call("l1"), fake::Reply::text("I cannot see it.")],
    );
    completed(&bed, &run_id);
    let told = last_told(&bed);
    assert!(
        told.contains("No picture was taken") && told.contains("did not answer in 4 seconds"),
        "{told}"
    );

    let replies = vec![look_call("l2"), look_call("l3"), fake::Reply::text("The disk is full.")];
    let (run_id, first) = ask(&bed, "CL3", replies);
    login("bob");
    let parameters = [
        ("runId", Value::string(&run_id)),
        ("requestId", Value::string(&first)),
        ("problem", Value::string("failed")),
    ];
    let out = call("org.moqui.call.CallCaptionServices.answer#AssistLook", &parameters);
    assert_eq!(field(&out, "taken"), "true");
    let latest = std::time::Instant::now() + WAIT;
    let second = loop {
        assert!(std::time::Instant::now() < latest, "it asks again");
        let run = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
        let paused = run.state.is_paused();
        match run.pause_ref.filter(|request| paused && *request != first) {
            Some(request) => break request,
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    assert!(observe::settle(&bed.factory, WAIT));
    assert!(answer("bob", &run_id, &second));
    completed(&bed, &run_id);
    let told = last_told(&bed);
    assert!(
        told.contains("No picture was taken") && told.contains("could not take it"),
        "{told}"
    );
    assert!(told.contains("bob's shared screen, 80 x 50"), "{told}");
    assert_eq!(taken(&bed), 1, "only the one that came is told to the call");
}

/// Whatever is turned off or changes between the ask and the post, the picture that comes is not kept, and nobody is told
/// that Assist looked.
#[test]
fn a_picture_that_comes_after_a_no_is_not_kept() {
    let bed = shared("look-late", "CL4");
    let _entered = bed.ctx.enter();
    let facade = &bed.facade;
    let this = ("callSessionId", "CL4");
    let (session, captions) = ("moqui.call.CallSession", "moqui.call.CallCaptions");
    let share = |leg: &str, epoch: i64| {
        json!({"kind": "screen", "callLegId": leg, "requests": [], "inkEpoch": epoch, "assistLook": "on"}).to_string()
    };
    let (ours, next, carls) = (share("CL4-bob", 5), share("CL4-bob", 6), share("CL4-carl", 5));
    let (ann, bob) = (("callParticipantId", "CL4-P-ann"), ("callParticipantId", "CL4-P-bob"));
    // a field, then its value meanwhile and its value before
    type Change<'a> = (&'a str, (&'a str, &'a str), &'a str, &'a str, &'a str);
    let changes: [Change<'_>; 12] = [
        (captions, this, "assistLookOn", "N", "Y"),
        (captions, this, "assistOn", "N", "Y"),
        (captions, this, "captionsOn", "N", "Y"),
        (session, this, "stageStateJson", "{}", &ours),
        (session, this, "stageStateJson", &next, &ours),
        (session, this, "stageStateJson", &carls, &ours),
        (session, this, "encryptionMode", "sframe", "dtls-srtp"),
        (PARTICIPANT, bob, "assistLookOff", "Y", "N"),
        (PARTICIPANT, ann, "roleEnumId", "CprMember", "CprHost"),
        (LEG, ("callLegId", "CL4-ann"), "statusId", "ClsLeft", "ClsAnswered"),
        (LEG, ("callLegId", "CL4-bob"), "statusId", "ClsLeft", "ClsAnswered"),
        (session, this, "statusId", "CssEnded", "CssActive"),
    ];
    for (entity, key, name, meanwhile, before) in changes {
        let (run_id, request) = ask(
            &bed,
            "CL4",
            vec![look_call("l1"), fake::Reply::text("I cannot see it.")],
        );
        set(facade, entity, key, name, meanwhile);
        answer("bob", &run_id, &request);
        completed(&bed, &run_id);
        set(facade, entity, key, name, before);
        let told = last_told(&bed);
        assert!(
            told.contains("No picture was taken") && !told.contains("80 x 50"),
            "{name} {meanwhile}: {told}"
        );
        assert!(
            !told.contains("did not answer"),
            "the post was refused: {name} {meanwhile}"
        );
        let artifacts = facade.find("moqui.agent.AgentArtifact").unwrap().disable_authz();
        assert_eq!((artifacts.count().unwrap(), taken(&bed)), (0, 0), "{name} {meanwhile}");
        facade.find(LOOK).unwrap().disable_authz().delete_all().unwrap();
    }
    // and with all as it was it is
    let (run_id, request) = ask(
        &bed,
        "CL4",
        vec![look_call("l1"), fake::Reply::text("The disk is full.")],
    );
    assert!(answer("bob", &run_id, &request));
    completed(&bed, &run_id);
    assert_eq!(taken(&bed), 1);
}

/// A look for a request in the chat is said aloud in a call with someone on a phone line, who reads nothing.
#[test]
fn a_look_asked_in_the_chat_is_said_to_the_phones() {
    let bed = shared("look-phone", "CL5");
    let _entered = bed.ctx.enter();
    let said = || -> Vec<String> {
        let said = moqui_lib::sync::lock(&crate::call_assist::TEST_SAID);
        let here = said.iter().filter(|(leg, ..)| leg == "CL5-AG");
        here.map(|(_, _, text)| text.clone()).collect()
    };
    for phone in [false, true] {
        if phone {
            set(&bed.facade, LEG, ("callLegId", "CL5-gus"), "legTypeEnumId", "CltPstn");
        }
        let (run_id, request) = ask(
            &bed,
            "CL5",
            vec![look_call("l1"), fake::Reply::text("The disk is full.")],
        );
        assert!(answer("bob", &run_id, &request));
        completed(&bed, &run_id);
        let latest = std::time::Instant::now() + WAIT;
        while phone && said().is_empty() && std::time::Instant::now() < latest {
            std::thread::sleep(Duration::from_millis(20));
        }
        let line = "I looked at the screen bob shares: ann asked in the chat.";
        assert_eq!(said(), if phone { vec![line] } else { Vec::new() });
    }
}
