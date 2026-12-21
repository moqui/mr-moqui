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

use super::*;
use crate::conf::{ModelConf, ReasoningLevel};
use crate::registry::{Model, Want};

pub(crate) fn registry() -> Registry {
    let mut r = Registry::default();
    let model = ModelConf::new("mh-chat", POOL, "chat");
    r.models.insert(
        "mh-chat".into(),
        Model {
            conf: model,
            source: Source::Database,
        },
    );
    for id in ["cloud", "office", "spare"] {
        let mut endpoint = EndpointConf::new(id, ProtocolId::ChatCompletions, format!("https://{id}.example"));
        endpoint.helper_id = Some(id.into());
        endpoint.local = id != "cloud";
        endpoint.max_concurrent = Some(2);
        r.managed.insert(
            id.into(),
            Endpoint {
                conf: endpoint.clone(),
                source: Source::Database,
            },
        );
        r.pools.entry("mh-chat".to_string()).or_default().push(Member {
            endpoint,
            priority: 1,
            weight: 1,
            load: 0,
            vision: false,
        });
    }
    r
}

#[test]
fn locality_is_applied_to_every_candidate_before_affinity_and_failover() {
    let mut r = registry();
    let want = Want {
        model: Some("mh-chat"),
        local_only: true,
        ..Want::default()
    };
    let mut t = r.resolve(&want).unwrap();
    let route = |t: &Target| ordered(t, Some("conversation"));
    let first = route(&t);
    assert_eq!(first.len(), 2);
    assert_eq!(first, route(&t));
    assert!(first.iter().all(|e| e.local));
    let preferred = &first[0].id;
    for member in &mut t.endpoint.members {
        if member.endpoint.id == *preferred {
            member.load = 1;
        }
    }
    assert_eq!(&route(&t)[0].id, preferred);
    t.model.behavior.max_concurrency = Some(1);
    assert_ne!(&route(&t)[0].id, preferred);
    r.pools.get_mut("mh-chat").unwrap().retain(|m| !m.endpoint.local);
    assert!(r.resolve(&want).is_err());
    assert_eq!(
        r.resolve_model("mh-chat", ReasoningLevel::Low).unwrap().endpoint.id,
        "cloud"
    );
}

#[test]
fn pool_respects_priority_and_affinity_is_independent_of_discovery_order() {
    let mut t = registry().resolve_model("mh-chat", ReasoningLevel::Low).unwrap();
    t.endpoint.members[0].priority = 2;
    let first = ordered(&t, Some("chat-a"));
    assert_eq!(first.last().unwrap().id, "cloud");
    t.endpoint.members.reverse();
    assert_eq!(first, ordered(&t, Some("chat-a")));
    t.endpoint.members[1].load = 1;
    assert_eq!(ordered(&t, None)[0].id, "spare");
}

#[test]
fn a_connection_failure_can_change_helpers_but_an_accepted_stream_never_does() {
    use crate::provider::{call, CallOptions, Message, ModelRequest};
    use crate::usage::CallSource;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let _turn = moqui_core::user::session::cookie_property_lock();
    moqui_core::outbound::clear_http_sender();
    let broken = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = broken.local_addr().unwrap();
    let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let mut target = registry().resolve_model("mh-chat", ReasoningLevel::Low).unwrap();
    target.endpoint.members.truncate(2);
    for (m, url) in target.endpoint.members.iter_mut().zip([dead, address]) {
        m.endpoint.url = format!("http://{url}");
        m.endpoint.connect_timeout = 1;
    }
    let responder = std::thread::spawn(move || {
        let (mut conn, _) = broken.accept().unwrap();
        let mut bytes = [0u8; 8192];
        assert!(conn.read(&mut bytes).unwrap() > 0);
        let body = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"started\"}}]}\n\n";
        write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 4096\r\nConnection: close\r\n\r\n{body}").unwrap();
    });
    let mut options = CallOptions::new(CallSource::Test);
    options.deadline = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    let request = ModelRequest {
        history: vec![Message::user("hello")],
        ..Default::default()
    };
    let reply = call(&target, &request, &mut options);
    assert_eq!(reply.attempts, 2, "{reply:?}");
    assert_eq!(reply.http_status, Some(200), "{reply:?}");
    responder.join().unwrap();
}
