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

//! People in one place on the notification socket, with a component's service, real sockets and a database (docs/tools/Comms.md,
//! Rooms): they see each other move while a notification comes through, one without the grant is not let in, who signs out is out,
//! and where anyone was is in no table and no line of the log, also when the service fails and says it. Where calls are built
//! they talk to each other there, until one blocks the other, and that is kept nowhere either.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::driver::DbConnection;
use moqui_core::notify::NotificationMessage;
use moqui_core::user;
use moqui_host::db::postgres::PostgresDriver;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

/// Found nowhere else, so that a search finds whatever kept it.
const PLACE: &str = "gate/hall-q7x9";
/// The places whose service fails, by a throw and by an error message, each with the place and the person in its text; it
/// writes a line of its own as well.
const FAILS: [&str; 2] = ["gate/throws-q7x9", "gate/errs-q7x9"];
const WAIT: Duration = Duration::from_secs(10);

const CONF: &str = r#"<screen-facade><shell-providers>
    <socket-room name="gate" service="gate.Room.admit#Person"/>
    <socket-room name="open" service="gate.Room.admit#Anybody"/>
</shell-providers></screen-facade>"#;

const SERVICES: &str = r#"<services>
    <service verb="admit" noun="Person">
        <implements service="org.moqui.comms.ProviderInterfaces.socket#Room"/>
        <actions><script><![CDATA[
            if (name != "hall-q7x9") {
                const text = `no ${place} for ${ec.user.username}`
                ec.logger.warn("a line of its own: " + text)
                if (name.startsWith("throws")) throw new Error(text)
                ec.message.addError(text)
            }
            admitted = true
            shown = true
            figure = {body: "round"}
            publicName = "A chosen name"
            const chosen = ec.entity.find("moqui.security.UserStatus").condition("userId", ec.user.userId).disableAuthz().one()
            status = chosen && chosen.statusEnumId === "UpsDnd" ? "busy" : "available"
            bounds = [0, 0, 10, 10]
            zones = [{id: "all", boxes: [[0, 0, 10, 10]], sees: "full", enters: true, sound: "sound-q7x9"}]
        ]]></script></actions>
    </service>
    <service verb="admit" noun="Anybody">
        <implements service="org.moqui.comms.ProviderInterfaces.socket#Room"/>
        <actions><script>
            admitted = shown = true
            publicName = "Nobody's guest"
            bounds = [0, 0, 10, 10]
            zones = [{id: "all", boxes: [[0, 0, 10, 10]], sees: "full", enters: true}]
        </script></actions>
    </service>
</services>"#;

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserGroup userGroupId="ROOM_IN" description="May be in the hall"/>
    <moqui.security.UserGroup userGroupId="ROOM_OUTSIDE" description="From outside"/>
    <moqui.security.UserGroupPermission userGroupPermissionId="ROOM_OUTSIDE" userGroupId="ROOM_OUTSIDE" userPermissionId="EXTERNAL_USER" fromDate="0"/>
    <moqui.security.ArtifactGroup artifactGroupId="ROOM_GATE" description="The hall"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ROOM_GATE" artifactName="gate.Room.admit#Person"
        artifactTypeEnumId="AT_SERVICE" nameIsPattern="N" inheritAuthz="Y"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="ROOM_GATE" userGroupId="ROOM_IN" artifactGroupId="ROOM_GATE"
        authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_ALL"/>
    <moqui.security.ArtifactGroup artifactGroupId="ROOM_OPEN" description="A place that is everybody's"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ROOM_OPEN" artifactName="gate.Room.admit#Anybody"
        artifactTypeEnumId="AT_SERVICE" nameIsPattern="N" inheritAuthz="Y"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="ROOM_OPEN" userGroupId="ALL_USERS" artifactGroupId="ROOM_OPEN"
        authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_ALL"/>
</entity-facade-xml>"#;

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// A socket of `username`, signed in for it, and the session it stands on.
fn socket_of(address: SocketAddr, username: &str) -> (Ws, String) {
    let session = sign_in(address, username);
    (open(address, &session), session)
}

/// The session cookie's value of `username`, signed in with their password.
fn sign_in(address: SocketAddr, username: &str) -> String {
    let form = format!("username={username}&password=moqui");
    let form_type = [("Content-Type", "application/x-www-form-urlencoded")];
    let request = crate::common::http_request("POST", "/rest/login", &form_type, &form);
    let (status, headers, body) = crate::common::exchange(address, &request);
    assert_eq!(status, 200, "{body}");
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
        .find_map(|(_, value)| value.split(';').next()?.trim().strip_prefix("moqui.session="))
        .expect("a session cookie")
        .to_string()
}

/// A socket on the web session of a cookie.
fn open(address: SocketAddr, session: &str) -> Ws {
    let uri: tungstenite::http::Uri = format!("ws://{address}/notws").parse().unwrap();
    let request = ClientRequestBuilder::new(uri).with_header("Cookie", format!("moqui.session={session}"));
    let (mut socket, _) = connect(request).unwrap();
    if let MaybeTlsStream::Plain(tcp) = socket.get_mut() {
        tcp.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    }
    send(&mut socket, "subscribe:ALL");
    socket
}

/// The cookie of the session `session` once `change` is made in a request of it.
fn changed(factory: &Arc<ExecutionContextFactory>, session: &str, change: impl FnOnce()) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    let guard = user::bind(factory, Some(session), None, false).unwrap();
    change();
    let cookie = user::format_session_cookie(&guard.session_id(), false).unwrap();
    let (_, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
    value.to_string()
}

/// Call media and TURN on this machine, for the voices of the place.
const MEDIA: [(&str, &str); 6] = [
    ("moqui_conf__media_server__enabled", "true"),
    ("moqui_conf__media_server__port", "0"),
    ("moqui_conf__media_server__turn_server__enabled", "true"),
    ("moqui_conf__media_server__turn_server__port", "0"),
    (
        "moqui_conf__media_server__turn_server__auth_secret",
        "notws-room-test-secret",
    ),
    ("moqui_conf__media_server__turn_server__relay_ports", "51200-51300"),
];

/// Pages with a voice: each its line's connection to the media port, beside its notification socket.
#[cfg(feature = "rtc")]
mod voices {
    use std::net::UdpSocket;

    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};

    use super::*;

    pub(super) struct Voice<'a> {
        ws: &'a mut Ws,
        pub(super) line: String,
        /// The state it was told last, and the ids on its slots.
        pub(super) state: Json,
        pub(super) slots: Json,
        udp: UdpSocket,
        rtc: Rtc,
        microphone: Mid,
        pub(super) heard: usize,
        said: Instant,
    }

    impl<'a> Voice<'a> {
        /// The page wants a voice, is given a line with a credential for TURN, connects it and turns its microphone on.
        pub(super) fn new(ws: &'a mut Ws) -> Self {
            send(ws, r#"{"room":"voice","do":"want","listen":true,"no":4}"#);
            let state = next(ws, "a line", |frame| is("voice")(frame) && frame["state"] == "on");
            let line = state["line"].as_str().unwrap().to_string();
            let user = state["ice"][0]["username"].as_str().unwrap();
            assert!(user.ends_with(&line), "{state}");
            let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
            udp.set_nonblocking(true).unwrap();
            let mut rtc = Rtc::builder()
                .clear_codecs()
                .enable_opus(true, false)
                .build(Instant::now());
            rtc.add_local_candidate(Candidate::host(udp.local_addr().unwrap(), "udp").unwrap());
            let mut change = rtc.sdp_api();
            let microphone = change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
            for _ in 0..8 {
                change.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
            }
            let (offer, pending) = change.apply().unwrap();
            let sdp = json!(offer.to_sdp_string());
            assert!(sdp.to_string().len() > 512, "longer than other frames may be");
            send(
                ws,
                &format!(r#"{{"room":"voice","do":"begin","line":"{line}","sdp":{sdp}}}"#),
            );
            let answer = next(ws, "an answer", |frame| {
                is("voice")(frame) && (frame["answer"].is_string() || frame["error"].is_string())
            });
            let answer = SdpAnswer::from_sdp_string(answer["answer"].as_str().expect("no error")).unwrap();
            rtc.sdp_api().accept_answer(pending, answer).unwrap();
            if let MaybeTlsStream::Plain(tcp) = ws.get_mut() {
                tcp.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
            }
            Self {
                ws,
                line,
                state,
                slots: Json::Null,
                udp,
                rtc,
                microphone,
                heard: 0,
                said: Instant::now(),
            }
        }

        fn turn(&mut self) {
            if let Ok(Message::Text(text)) = self.ws.read() {
                let frame: Json = serde_json::from_str(&text).unwrap_or_default();
                if frame["is"] == "connected" {
                    let stay = &self.state["in"];
                    let on = format!(r#"{{"room":"voice","do":"mic","on":true,"in":{stay}}}"#);
                    send(self.ws, &on);
                } else if frame["slots"].is_array() {
                    self.slots = frame["slots"].clone();
                } else if is("voice")(&frame) && frame["state"].is_string() {
                    self.state = frame;
                }
            }
            if self.state["mic"] == true && self.said.elapsed() >= Duration::from_millis(20) {
                self.said = Instant::now();
                let writer = self.rtc.writer(self.microphone).unwrap();
                let pt = writer.payload_params().next().unwrap().pt();
                let time = u64::try_from(self.said.duration_since(START.with(|start| *start)).as_millis()).unwrap();
                let time = MediaTime::new(time * 48, Frequency::FORTY_EIGHT_KHZ);
                let writer = writer.audio_level(-20, true);
                writer.write(pt, self.said, time, vec![1, 2, 3]).unwrap();
            }
            let mut buf = vec![0; 2_000];
            while let Ok((n, source)) = self.udp.recv_from(&mut buf) {
                let Ok(contents) = buf[..n].try_into() else { continue };
                let destination = self.udp.local_addr().unwrap();
                let proto = Protocol::Udp;
                let received = Receive {
                    proto,
                    source,
                    destination,
                    contents,
                };
                self.rtc.handle_input(Input::Receive(Instant::now(), received)).unwrap();
            }
            self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
            loop {
                match self.rtc.poll_output().unwrap() {
                    Output::Timeout(_) => return,
                    Output::Transmit(sent) => {
                        let _ = self.udp.send_to(&sent.contents, sent.destination);
                    }
                    Output::Event(Event::MediaData(_)) => self.heard += 1,
                    Output::Event(_) => {}
                }
            }
        }

        pub(super) fn send(&mut self, text: &str) {
            send(self.ws, text);
        }
    }

    impl Drop for Voice<'_> {
        fn drop(&mut self) {
            if let MaybeTlsStream::Plain(tcp) = self.ws.get_mut() {
                let _ = tcp.set_read_timeout(Some(Duration::from_millis(100)));
            }
        }
    }

    thread_local!(static START: Instant = Instant::now());

    pub(super) fn run(pages: &mut [Voice<'_>], what: &str, done: impl Fn(&[Voice<'_>]) -> bool) {
        let until = Instant::now() + WAIT;
        while !done(pages) {
            assert!(
                Instant::now() < until,
                "not {what}: {:?}",
                pages
                    .iter()
                    .map(|page| (page.heard, &page.slots, &page.state))
                    .collect::<Vec<_>>()
            );
            pages.iter_mut().for_each(Voice::turn);
        }
    }

    /// The two talk to each other, until she blocks him.
    pub(super) fn talk(factory: &Arc<ExecutionContextFactory>, ada: &mut Ws, bob: &mut Ws, his: &Json) -> Vec<String> {
        let mut pages = [Voice::new(ada), Voice::new(bob)];
        run(&mut pages, "both heard", |pages| {
            pages.iter().all(|page| page.heard > 10)
        });
        assert_eq!(&pages[0].slots[0], his);
        // a line of another's
        let lines: Vec<String> = pages.iter().map(|page| page.line.clone()).collect();
        pages[1].send(&format!(r#"{{"room":"voice","do":"again","line":"{}"}}"#, lines[0]));
        {
            let context = factory.new_context();
            let _entered = context.enter();
            user::internal_login_user("room.ada").unwrap();
            let _authz = context.disable_authz();
            let blocked = std::collections::BTreeMap::from([("blockedUserId".to_string(), Value::string("ROOM_BOB"))]);
            moqui_core::service::sync("org.moqui.chat.ChatBlockServices.block#ChatUser", &blocked).unwrap();
        }
        run(&mut pages, "apart", |pages| pages.iter().all(|page| page.slots[0] == 0));
        let heard = [pages[0].heard, pages[1].heard];
        let since = Instant::now();
        run(&mut pages, "a while", |_| since.elapsed() > Duration::from_millis(600));
        assert_eq!([pages[0].heard, pages[1].heard], heard, "not one more");
        assert!(
            pages.iter().all(|page| page.state["mic"] == true),
            "each speaks on, to nobody"
        );
        for page in &mut pages {
            page.send(r#"{"room":"voice","do":"off","no":5}"#);
        }
        run(&mut pages, "off", |pages| {
            pages.iter().all(|page| page.state["state"] == "off")
        });
        {
            let context = factory.new_context();
            let _entered = context.enter();
            user::internal_login_user("room.ada").unwrap();
            let _authz = context.disable_authz();
            let blocked = std::collections::BTreeMap::from([("blockedUserId".to_string(), Value::string("ROOM_BOB"))]);
            moqui_core::service::sync("org.moqui.chat.ChatBlockServices.unblock#ChatUser", &blocked).unwrap();
        }
        lines
    }
}

fn send(socket: &mut Ws, text: &str) {
    socket.send(Message::Text(text.to_string().into())).unwrap();
}

/// The next frame that `wanted` takes; the others are skipped.
fn next(socket: &mut Ws, what: &str, wanted: impl Fn(&Json) -> bool) -> Json {
    let until = Instant::now() + WAIT;
    let mut skipped = Vec::new();
    while Instant::now() < until {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Json = serde_json::from_str(&text).unwrap_or_default();
                if wanted(&frame) {
                    return frame;
                }
                skipped.push(text);
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(err) => panic!("{what}: {err}"),
        }
    }
    panic!("no {what} among {skipped:?}")
}

fn is(kind: &'static str) -> impl Fn(&Json) -> bool {
    move |frame| frame["room"] == kind
}

#[test]
fn people_in_a_place_see_each_other_and_nothing_of_it_is_kept() {
    if !crate::common::own_process() {
        return;
    }
    // the server's own log, each line above debug
    moqui_host::logging::install_without_console();
    let lines = moqui_host::logging::tap_at(100_000, tracing::Level::INFO);
    let files = [
        (
            "components/addon/roomgate/component.xml",
            r#"<component name="roomgate"/>"#,
        ),
        ("components/addon/roomgate/service/gate/Room.xml", SERVICES),
    ];
    let gate = crate::common::start_with_conf_files("notws-room", Some(DATA), CONF, &MEDIA, &files);
    let (address, factory) = (gate.server.address(), Arc::clone(gate.server.factory()));
    {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        for name in ["ada", "bob", "cy", "dee"] {
            let id = format!("ROOM_{}", name.to_uppercase());
            crate::common::add_user_like_john(&facade, &id, &format!("room.{name}"));
            let groups: &[&str] = match name {
                "cy" => &[],
                "dee" => &["ROOM_IN", "ROOM_OUTSIDE"],
                _ => &["ROOM_IN"],
            };
            for group in groups {
                let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
                member.set("userGroupId", Value::string(*group));
                member.set("userId", Value::string(&*id));
                member.set("fromDate", Value::Timestamp(jiff::Timestamp::UNIX_EPOCH));
                member.create(&facade).unwrap();
            }
        }
    }
    // as a page writes them, with the family's own member first
    let join_in =
        |place: &str, at: f64| format!(r#"{{"room":"join","place":"{place}","at":[{at},2],"turn":0,"no":1}}"#);
    let join = |at: f64| join_in(PLACE, at);
    let (mut ada, _) = socket_of(address, "room.ada");
    let (mut bob, bobs) = socket_of(address, "room.bob");
    let (mut cy, _) = socket_of(address, "room.cy");
    for place in FAILS {
        send(&mut ada, &join_in(place, 1.0));
        let left = next(&mut ada, "left", is("left"));
        assert_eq!((&left["place"], &left["why"]), (&json!(place), &json!("refused")));
    }
    send(&mut ada, &join(1.0));
    let joined = next(&mut ada, "joined", is("joined"));
    assert_eq!((&joined["shown"], &joined["people"]), (&json!(true), &json!([])));
    send(&mut cy, &join(2.0));
    assert_eq!(
        next(&mut cy, "left", is("left"))["why"],
        "refused",
        "no grant to the service"
    );
    // who is in it as somebody who may, and no such person: signed in as them, and the presenter of their call
    let as_ada = changed(&factory, &sign_in(address, "room.cy"), || {
        user::internal_login_user("room.ada").unwrap();
    });
    let call = changed(&factory, &sign_in(address, "room.bob"), || {
        user::session::set_presenter_mark("call:P1");
    });
    for (session, who) in [(as_ada, "Login as"), (call, "a presenter")] {
        let mut socket = open(address, &session);
        send(&mut socket, &join(2.0));
        let left = next(&mut socket, "an answer", |frame| {
            is("left")(frame) || is("joined")(frame)
        });
        assert_eq!(left["why"], "refused", "{who}: {left}");
    }

    // one from outside whom the service lets in is told of her, not what she is called, whose username they could be told where
    // people edit a document, and not whether she is busy
    let (mut dee, _) = socket_of(address, "room.dee");
    send(&mut dee, &join(2.0));
    let hers = joined["me"].clone();
    let there = |people: &Json| {
        people
            .as_array()
            .into_iter()
            .flatten()
            .find(|one| one["id"] == hers)
            .cloned()
    };
    let told = next(&mut dee, "her", |frame| {
        there(&frame["people"]).or_else(|| there(&frame["in"])).is_some()
    });
    let card = there(&told["people"]).or_else(|| there(&told["in"])).unwrap();
    assert_eq!(
        card,
        json!({ "id": hers, "name": null, "figure": { "body": "round" }, "status": null })
    );
    // she is told that they are from outside and what they chose to be called, and not who they are
    let come = next(&mut ada, "people", is("people"));
    let visitor = |id: &Json| json!({ "id": id, "name": "A chosen name", "figure": { "body": "round" }, "status": "available", "outside": true });
    assert_eq!(come["in"][0], visitor(&come["in"][0]["id"]));
    drop(dee);
    next(&mut ada, "that they went", |frame| {
        is("people")(frame) && frame["out"] == json!([come["in"][0]["id"]])
    });

    // so is one whom nobody gave anything, in a place that is everybody's
    for ws in [&mut bob, &mut cy] {
        send(ws, &join_in("open/hall-q7x9", 2.0));
    }
    let me = next(&mut cy, "joined", is("joined"));
    assert_eq!((&me["outside"], &me["name"]), (&json!(true), &json!("Nobody's guest")));
    let there = |people: &Json| {
        people
            .as_array()
            .into_iter()
            .flatten()
            .find(|one| one["id"] == me["me"])
            .cloned()
    };
    let told = next(&mut bob, "cy", |frame| {
        there(&frame["people"]).or_else(|| there(&frame["in"])).is_some()
    });
    let card = there(&told["people"]).or_else(|| there(&told["in"])).unwrap();
    assert_eq!(
        (&card["outside"], &card["name"]),
        (&json!(true), &json!("Nobody's guest"))
    );
    send(&mut cy, r#"{"room":"leave"}"#);

    send(&mut bob, &join(3.0));
    let his = next(&mut bob, "joined", |frame| {
        is("joined")(frame) && frame["place"] == PLACE
    })["me"]
        .clone();
    assert_eq!(his.as_u64().map(|_| ()), Some(()));
    let came = next(&mut ada, "people", |frame| {
        is("people")(frame) && frame["in"][0]["id"] == his
    });
    assert_eq!(came["in"][0]["figure"], json!({ "body": "round" }));
    assert_eq!(came["in"][0].get("outside"), None);
    assert_ne!(came["in"][0]["name"], "A chosen name", "that is for those from outside");
    // the notification comes between his steps
    for step in 0..10_u32 {
        let at = 3.0 + f64::from(step) * 0.1;
        send(
            &mut bob,
            &format!(r#"{{"room":"at","at":[{at},4],"turn":90,"gait":1}}"#),
        );
        if step == 5 {
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            let mut note = NotificationMessage::new();
            let note = note.topic("RoomGate").user_id("ROOM_ADA").persist(false);
            note.message_json("{\"n\":1}").send().unwrap();
        }
        std::thread::sleep(Duration::from_millis(110));
    }
    // both, in whichever order
    let mut waited = vec![json!("RoomGate"), json!([his, 390, 400, 90, 1])];
    while !waited.is_empty() {
        let told = |frame: &Json| {
            waited
                .iter()
                .position(|one| [&frame["topic"], &frame["at"][0]].contains(&one))
        };
        let frame = next(&mut ada, "the notification and his last step", |frame| {
            told(frame).is_some()
        });
        let at = told(&frame).unwrap();
        waited.remove(at);
    }
    #[cfg(feature = "rtc")]
    let lines_of_voices = voices::talk(&factory, &mut ada, &mut bob, &his);
    #[cfg(not(feature = "rtc"))]
    let lines_of_voices: Vec<String> = Vec::new();
    // each is told of the other again
    #[cfg(feature = "rtc")]
    next(&mut ada, "that he is there again", |frame| {
        is("people")(frame) && frame["in"][0]["id"] == his
    });
    // his status is another, by what his page here says nothing of: the service is asked again before it would be
    {
        let context = factory.new_context();
        let _entered = context.enter();
        user::internal_login_user("room.bob").unwrap();
        let _authz = context.disable_authz();
        let busy = std::collections::BTreeMap::from([("status".to_string(), Value::string("dnd"))]);
        moqui_core::service::sync("org.moqui.chat.ChatServices.set#UserStatus", &busy).unwrap();
    }
    next(&mut ada, "that he is busy", |frame| {
        is("people")(frame) && frame["in"][0]["status"] == "busy"
    });
    // he signs out in another page: he is out here at once, and not only as this page's socket is looked at within a minute
    let cookie = format!("moqui.session={bobs}");
    let request = crate::common::http_request("GET", "/Login/logout", &[("Cookie", &cookie)], "");
    let (status, _, body) = crate::common::exchange(address, &request);
    assert!(status < 400, "{status} {body}");
    next(&mut ada, "that he went", |frame| {
        is("people")(frame) && frame["out"] == json!([his])
    });
    assert_eq!(next(&mut bob, "left", is("left"))["why"], "refused");
    // nor may he come back on the session that ended
    send(&mut bob, &join(3.0));
    assert_eq!(next(&mut bob, "left", is("left"))["why"], "refused");
    // and one whose page goes, with no word
    let (mut bob, _) = socket_of(address, "room.bob");
    send(&mut bob, &join(3.0));
    let his = next(&mut bob, "joined", is("joined"))["me"].clone();
    next(&mut ada, "people", |frame| {
        is("people")(frame) && frame["in"][0]["id"] == his
    });
    drop(bob);
    next(&mut ada, "that he went again", |frame| {
        is("people")(frame) && frame["out"] == json!([his])
    });

    // what the server still writes of the requests is written
    drop((ada, cy));
    let quiet = Duration::from_millis(500);
    let lines: Vec<String> = std::iter::from_fn(|| lines.recv_timeout(quiet).ok()).collect();
    let kept: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("q7x9") || lines_of_voices.iter().any(|voice| line.contains(voice)))
        .collect();
    assert_eq!(kept, Vec::<&String>::new(), "lines that say where they were");
    let failed = lines
        .iter()
        .filter(|line| line.contains("socket-room provider gate gave no good answer"));
    assert_eq!(failed.count(), FAILS.len(), "{lines:?}");
    let data = std::fs::canonicalize(gate.cluster_dir.join("data")).unwrap();
    let (user, password) = crate::common::app_login(&gate);
    let driver = PostgresDriver::unix_socket(user, "moqui", data).password(password);
    let mut conn = driver.connect_postgres().unwrap();
    let mut query = |sql: &str| -> Vec<String> {
        let rows = conn.query_once(sql, &[]).unwrap();
        rows.iter()
            .filter_map(|row| row.get("name").map(to_plain_string))
            .collect()
    };
    let tables = query(
        "select quote_ident(table_schema) || '.' || quote_ident(table_name) as name from information_schema.tables \
         where table_type = 'BASE TABLE' and table_schema not in ('pg_catalog', 'information_schema')",
    );
    assert!(tables.len() > 100, "{tables:?}");
    let with = |text: &str| {
        let each = tables
            .iter()
            .map(|table| format!("select '{table}' as name from {table} t where t::text like '%{text}%'"));
        each.collect::<Vec<_>>().join(" union ")
    };
    assert!(!query(&with("room.ada")).is_empty(), "the search finds what is kept");
    assert_eq!(
        query(&with("q7x9")),
        Vec::<String>::new(),
        "tables that kept where they were"
    );
    for line in &lines_of_voices {
        assert_eq!(
            query(&with(line)),
            Vec::<String>::new(),
            "tables that kept who had a voice"
        );
    }
}
