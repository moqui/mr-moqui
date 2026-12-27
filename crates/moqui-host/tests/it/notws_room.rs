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
//! Rooms): they see each other move while a notification comes through, one without the grant is not let in, and where anyone was
//! is in no table and no line of the log.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use std::fmt::Write as _;
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::driver::DbConnection;
use moqui_core::notify::NotificationMessage;
use moqui_host::db::postgres::PostgresDriver;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

/// Found nowhere else, so that a search finds whatever kept it.
const PLACE: &str = "gate/hall-q7x9";
const WAIT: Duration = Duration::from_secs(10);

const CONF: &str = r#"<screen-facade><shell-providers>
    <socket-room name="gate" service="gate.Room.admit#Person"/>
</shell-providers></screen-facade>"#;

const SERVICES: &str = r#"<services>
    <service verb="admit" noun="Person">
        <implements service="org.moqui.comms.ProviderInterfaces.socket#Room"/>
        <actions><script><![CDATA[
            admitted = name == "hall-q7x9"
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

/// Keeps each line of the log above debug.
struct Lines(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Lines {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() <= tracing::Level::INFO
    }
    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                let _ = write!(self.0, "{}={value:?} ", field.name());
            }
        }
        let mut text = Text(String::new());
        event.record(&mut text);
        self.0.lock().unwrap().push(text.0);
    }
    fn enter(&self, _span: &tracing::span::Id) {}
    fn exit(&self, _span: &tracing::span::Id) {}
}

fn socket_of(address: SocketAddr, username: &str) -> Ws {
    let form = format!("username={username}&password=moqui");
    let form_type = [("Content-Type", "application/x-www-form-urlencoded")];
    let request = crate::common::http_request("POST", "/rest/login", &form_type, &form);
    let (status, headers, body) = crate::common::exchange(address, &request);
    assert_eq!(status, 200, "{body}");
    let session = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
        .find_map(|(_, value)| value.split(';').next()?.trim().strip_prefix("moqui.session="))
        .expect("a session cookie");
    let uri: tungstenite::http::Uri = format!("ws://{address}/notws").parse().unwrap();
    let request = ClientRequestBuilder::new(uri).with_header("Cookie", format!("moqui.session={session}"));
    let (mut socket, _) = connect(request).unwrap();
    if let MaybeTlsStream::Plain(tcp) = socket.get_mut() {
        tcp.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    }
    send(&mut socket, "subscribe:ALL");
    socket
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
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::set_global_default(Lines(Arc::clone(&lines))).unwrap();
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
    let join = |at: f64| format!(r#"{{"room":"join","place":"{PLACE}","at":[{at},2],"turn":0,"no":1}}"#);
    let mut ada = socket_of(address, "room.ada");
    let mut bob = socket_of(address, "room.bob");
    let mut cy = socket_of(address, "room.cy");
    send(&mut ada, &join(1.0));
    let joined = next(&mut ada, "joined", is("joined"));
    assert_eq!((&joined["shown"], &joined["people"]), (&json!(true), &json!([])));
    send(&mut cy, &join(2.0));
    assert_eq!(
        next(&mut cy, "left", is("left"))["why"],
        "refused",
        "no grant to the service"
    );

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
    // his page goes, with no word
    drop(bob);
    next(&mut ada, "that he went", |frame| {
        is("people")(frame) && frame["out"] == json!([his])
    });

    // what the server still writes of the requests is written
    drop((ada, cy));
    std::thread::sleep(Duration::from_secs(2));
    let kept: Vec<String> = lines
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.contains("hall-q7x9"))
        .cloned()
        .collect();
    assert!(!lines.lock().unwrap().is_empty() && kept.is_empty(), "{kept:?}");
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
        query(&with("hall-q7x9")),
        Vec::<String>::new(),
        "tables that kept where they were"
    );
}
