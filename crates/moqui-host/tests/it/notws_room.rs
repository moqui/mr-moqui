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
//! and where anyone was is in no table and no line of the log, also when the service fails and says it.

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
            bounds = [0, 0, 10, 10]
            zones = [{id: "all", boxes: [[0, 0, 10, 10]], sees: "full", enters: true}]
        ]]></script></actions>
    </service>
</services>"#;

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserGroup userGroupId="ROOM_IN" description="May be in the hall"/>
    <moqui.security.ArtifactGroup artifactGroupId="ROOM_GATE" description="The hall"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ROOM_GATE" artifactName="gate.Room.admit#Person"
        artifactTypeEnumId="AT_SERVICE" nameIsPattern="N" inheritAuthz="Y"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="ROOM_GATE" userGroupId="ROOM_IN" artifactGroupId="ROOM_GATE"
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
    moqui_host::set_recheck_for_tests(Duration::from_secs(1));
    let files = [
        (
            "components/addon/roomgate/component.xml",
            r#"<component name="roomgate"/>"#,
        ),
        ("components/addon/roomgate/service/gate/Room.xml", SERVICES),
    ];
    let gate = crate::common::start_with_conf_files("notws-room", Some(DATA), CONF, &[], &files);
    let (address, factory) = (gate.server.address(), Arc::clone(gate.server.factory()));
    {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        for name in ["ada", "bob", "cy"] {
            let id = format!("ROOM_{}", name.to_uppercase());
            crate::common::add_user_like_john(&facade, &id, &format!("room.{name}"));
            if name != "cy" {
                let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
                member.set("userGroupId", Value::string("ROOM_IN"));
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

    send(&mut bob, &join(3.0));
    let his = next(&mut bob, "joined", is("joined"))["me"].clone();
    assert_eq!(his.as_u64().map(|_| ()), Some(()));
    let came = next(&mut ada, "people", |frame| {
        is("people")(frame) && frame["in"][0]["id"] == his
    });
    assert_eq!(came["in"][0]["figure"], json!({ "body": "round" }));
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
    // he signs out in another page: this one, which says nothing of it, is asked about and ends, and he is out
    let cookie = format!("moqui.session={bobs}");
    let request = crate::common::http_request("GET", "/Login/logout", &[("Cookie", &cookie)], "");
    let (status, _, body) = crate::common::exchange(address, &request);
    assert!(status < 400, "{status} {body}");
    next(&mut ada, "that he went", |frame| {
        is("people")(frame) && frame["out"] == json!([his])
    });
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
    std::thread::sleep(Duration::from_secs(2));
    let lines: Vec<String> = lines.try_iter().collect();
    let kept: Vec<&String> = lines.iter().filter(|line| line.contains("q7x9")).collect();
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
}
