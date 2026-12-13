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

use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use moqui_core::edge::{EdgeInfo, LinkStatus};
use moqui_lib::sync::lock;
use tokio::sync::watch;
use tonic::Request;

use super::{
    keep_media_node, offers_changed, role_matches, take_update, update_fits, work_factory, EdgeUpdate, FixedMember,
    Follow, LocalService, MediaRows, Rows, Shared,
};
use crate::edge_link::proto::local_link_server::LocalLink as _;
use crate::edge_link::proto::{DelegateRequest, DeliverRequest};
use crate::edge_link::LocalConfig;

/// A front pairing reaches a front node and an edge pairing anything else; the other way round is refused, naming
/// the node's role, so the operator pairs again (plans/archive/Edge-Node2.md §4.7).
#[test]
fn a_pairing_links_only_to_a_node_of_its_kind() {
    let mut config = LocalConfig::new("https://front.example.com", "key", "pin", "local-1");
    config.front = true;
    assert!(role_matches(&config, "front").is_ok());
    let refused = role_matches(&config, "front_edge").unwrap_err();
    assert!(
        refused.contains("not a front node (its role is front_edge)"),
        "{refused}"
    );
    assert!(role_matches(&config, "").unwrap_err().contains("not told"));
    config.front = false;
    for role in ["front_edge", "edge", "all-in-one", ""] {
        assert!(role_matches(&config, role).is_ok(), "{role}");
    }
    let refused = role_matches(&config, "front").unwrap_err();
    assert!(refused.contains("is a front node"), "{refused}");
}

/// A front pairing's down connection takes no queued item and no delegated call: it serves no server for them.
#[tokio::test]
async fn a_front_pairings_down_connection_takes_no_work() {
    assert!(work_factory(Some(Weak::new()), true).is_none());
    assert!(work_factory(Some(Weak::new()), false).is_some());
    let service = LocalService {
        current: Arc::new(AtomicU64::new(7)),
        hello: Default::default(),
        factory: work_factory(Some(Weak::new()), true),
        edge_node: "front-1".to_string(),
        member: FixedMember::new("local-1"),
        stopping: Arc::new(AtomicBool::new(false)),
    };
    let delivered = service
        .deliver(Request::new(DeliverRequest {
            generation: 7,
            item: Some(Default::default()),
        }))
        .await
        .unwrap_err();
    assert_eq!(delivered.code(), tonic::Code::Unavailable, "{delivered:?}");
    assert!(delivered.message().contains("no queue or delegated calls"));
    let delegated = service
        .delegate(Request::new(DelegateRequest {
            generation: 7,
            service: "moqui.test.Anything.run#Service".to_string(),
            ..Default::default()
        }))
        .await
        .unwrap_err();
    assert_eq!(delegated.code(), tonic::Code::Unavailable, "{delegated:?}");
}

/// The rows a keeper wrote, in order: the row as written and which rows were live.
type Writes = Arc<Mutex<Vec<(EdgeInfo, Rows)>>>;

/// Wait up to 5 s for the writes to pass `check`.
async fn wait_for(writes: &Writes, what: &str, check: impl Fn(&[(EdgeInfo, Rows)]) -> bool) {
    let started = Instant::now();
    loop {
        if check(&lock(writes)) {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{what}: {:?}", lock(writes));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// An edge member with nothing on, as its Hello names it.
fn edge_off() -> EdgeInfo {
    EdgeInfo {
        instance_id: "edge-1".to_string(),
        role: "front_edge".to_string(),
        link_version: crate::edge_link::LINK_VERSION,
        compatible: true,
        ..EdgeInfo::default()
    }
}

/// The edge member's rows follow its Hello as its Pings tell it again (plans/archive/Runtime-Config.md RC11-b): with call
/// media off at the link no live row (one removal, for a row an earlier link left); turned on, live rows every turn;
/// SIP turned on later is written and stays; a Configure's realm stays over the Hello's; turned off, one removal and
/// then nothing, while the keeper idles rather than ends.
#[tokio::test]
async fn the_media_rows_follow_the_edge_nodes_hello_while_the_link_lasts() {
    let writes: Writes = Arc::default();
    let log = Arc::clone(&writes);
    let write = move |row: EdgeInfo, rows: Rows| {
        lock(&log).push((row, rows));
        std::future::ready(true)
    };
    let none = Rows {
        media: false,
        sip: false,
    };
    let off = edge_off();
    let (edge, edge_rx) = watch::channel(off.clone());
    let (_role, role) = watch::channel(Some(1));
    let shared = Arc::new(Shared::new(1, LinkStatus::default()));
    let every = Duration::from_millis(20);
    let keeper = tokio::spawn(keep_media_node(write, edge_rx, every, Arc::clone(&shared), role));

    // off at the link: no live row, and no more writes while it stays off
    wait_for(&writes, "the removal at the link", |writes| !writes.is_empty()).await;
    tokio::time::sleep(every * 5).await;
    assert_eq!(
        lock(&writes).iter().map(|(_, rows)| *rows).collect::<Vec<_>>(),
        vec![none]
    );

    // call media on: live media rows, kept alive each turn; no SIP row, as the Hello has no SIP engine
    let mut media = off.clone();
    media.media_address = "203.0.113.5:4000".to_string();
    media.media_started_ms = 7;
    edge.send_replace(media.clone());
    wait_for(&writes, "the media row kept alive", |writes| {
        writes.iter().filter(|(_, rows)| rows.media).count() >= 3
    })
    .await;
    assert!(lock(&writes)[1..]
        .iter()
        .all(|(row, rows)| rows.media && !rows.sip && row.media_address == "203.0.113.5:4000"));

    // SIP turned on later while call media is on: written, and no later turn removes it
    let mut sip = media.clone();
    sip.sip_address = "203.0.113.5:5060".to_string();
    sip.sip_domain = "edge.example.com".to_string();
    sip.sip_registrar = true;
    let before = lock(&writes).len();
    edge.send_replace(sip.clone());
    wait_for(&writes, "the SIP row kept alive", |writes| {
        writes[before..].iter().filter(|(_, rows)| rows.sip).count() >= 3
    })
    .await;
    {
        let writes = lock(&writes);
        let first = writes[before..].iter().position(|(_, rows)| rows.sip).unwrap();
        assert!(
            writes[before + first..]
                .iter()
                .all(|(row, rows)| rows.sip && row.sip_domain == "edge.example.com"),
            "{writes:?}"
        );
    }

    // a Configure's realm stays over the Hello's, also over a Hello told again after it
    *lock(&shared.sip_realm) = Some(("pbx.example.com".to_string(), false));
    shared.sip_changed.notify_one();
    let mut moved = sip.clone();
    moved.media_started_ms = 8;
    edge.send_replace(moved);
    wait_for(&writes, "the realm of the Configure", |writes| {
        writes.last().is_some_and(|(row, _)| {
            row.media_started_ms == 8 && row.sip_domain == "pbx.example.com" && !row.sip_registrar
        })
    })
    .await;

    // call media off: one removal of both rows, then nothing while it stays off, the keeper still running
    let before = lock(&writes).len();
    edge.send_replace(off.clone());
    wait_for(&writes, "the removal", |writes| {
        writes.last().is_some_and(|(_, rows)| *rows == none)
    })
    .await;
    tokio::time::sleep(every * 5).await;
    {
        let writes = lock(&writes);
        let removals = writes[before..].iter().filter(|(_, rows)| *rows == none).count();
        assert_eq!(removals, 1, "{writes:?}");
        assert_eq!(writes.last().map(|(_, rows)| *rows), Some(none));
    }
    assert!(!keeper.is_finished(), "the keeper idles while both are off");

    // and on again, it writes again
    edge.send_replace(media);
    wait_for(&writes, "the media row again", |writes| {
        writes.last().is_some_and(|(_, rows)| rows.media)
    })
    .await;
    keeper.abort();
}

/// A Ping's Hello is taken only when it names the link's own edge member, by its instance id and role, at a link version
/// this node speaks (plans/archive/Runtime-Config.md RC11-b); one taken shows in the link's status with a Configure's realm
/// over it, and a front pairing's link keeps no row and no TURN secret.
#[test]
fn a_ping_update_naming_another_node_is_ignored() {
    let link = edge_off();
    assert!(update_fits(&link, &link).is_ok());
    let other = EdgeInfo {
        instance_id: "edge-2".to_string(),
        ..link.clone()
    };
    let refused = update_fits(&link, &other).unwrap_err();
    assert!(refused.contains("\"edge-2\""), "{refused}");
    let front = EdgeInfo {
        role: "front".to_string(),
        ..link.clone()
    };
    assert!(update_fits(&link, &front).unwrap_err().contains("role"));
    let old = EdgeInfo {
        compatible: false,
        message: "more than one version apart".to_string(),
        ..link.clone()
    };
    assert_eq!(update_fits(&link, &old).unwrap_err(), "more than one version apart");

    let shared = Shared::new(1, LinkStatus::default());
    *lock(&shared.sip_realm) = Some(("pbx.example.com".to_string(), true));
    let no_rows = MediaRows {
        task: None,
        follow: None,
    };
    let mut told = link.clone();
    told.media_address = "203.0.113.5:4000".to_string();
    told.sip_address = "203.0.113.5:5060".to_string();
    told.sip_domain = "edge.example.com".to_string();
    take_update(
        "https://edge.example.com",
        &shared,
        &no_rows,
        EdgeUpdate {
            edge: told,
            turn_secret: "not kept on a front pairing".to_string(),
        },
    );
    let peer = lock(&shared.status).peer.clone();
    assert_eq!(peer.media_address, "203.0.113.5:4000");
    assert_eq!(
        (peer.sip_domain.as_str(), peer.sip_registrar),
        ("pbx.example.com", true)
    );
}

/// A removal that was not kept (the database away) is written again every turn while both rows stay off, and the
/// keeper idles only once one was kept (plans/archive/Runtime-Config.md RC11-b).
#[tokio::test]
async fn a_removal_not_kept_is_written_again() {
    let writes: Writes = Arc::default();
    let log = Arc::clone(&writes);
    let write = move |row: EdgeInfo, rows: Rows| {
        let mut writes = lock(&log);
        writes.push((row, rows));
        // the first two are not kept
        std::future::ready(writes.len() > 2)
    };
    let (_edge, edge_rx) = watch::channel(edge_off());
    let (_role, role) = watch::channel(Some(1));
    let shared = Arc::new(Shared::new(1, LinkStatus::default()));
    let every = Duration::from_millis(20);
    let keeper = tokio::spawn(keep_media_node(write, edge_rx, every, shared, role));
    wait_for(&writes, "the removal tried until kept", |writes| writes.len() >= 3).await;
    tokio::time::sleep(every * 5).await;
    assert_eq!(lock(&writes).len(), 3, "idle once a removal was kept");
    keeper.abort();
}

/// A Ping's Hello reaches the edge member's TURN secret on a server's link (plans/archive/Runtime-Config.md RC11-b): a TURN
/// restart with the same URLs keeps the new secret for the member and the pairing, TURN off forgets it, and each update
/// goes to the keeper's watch; a front pairing's link keeps none.
#[test]
fn a_ping_update_keeps_the_new_turn_secret() {
    let context = moqui_core::context::ExecutionContextFactory::test_context();
    let factory = Arc::clone(context.factory());
    let (edge, mut watched) = watch::channel(edge_off());
    let rows = MediaRows {
        task: None,
        follow: Some(Follow {
            factory: Arc::downgrade(&factory),
            pairing_id: "local-a".to_string(),
            edge,
        }),
    };
    let mut turn = edge_off();
    turn.media_address = "203.0.113.5:4000".to_string();
    turn.turn_urls = vec!["turn:edge.example.com:3478?transport=udp".to_string()];
    rows.update(&turn, "secret-3");
    assert_eq!(
        moqui_core::edge::media::turn_secret(&factory, "edge-1").as_deref(),
        Some("secret-3")
    );
    assert!(watched.has_changed().unwrap());
    assert_eq!(watched.borrow_and_update().turn_urls, turn.turn_urls);
    rows.update(&turn, "secret-4");
    assert_eq!(
        moqui_core::edge::media::turn_secret(&factory, "edge-1").as_deref(),
        Some("secret-4"),
        "a TURN restart with the same URLs"
    );
    assert!(
        watched.has_changed().unwrap(),
        "the keeper wakes, and writes the row again"
    );
    rows.update(&edge_off(), "");
    assert_eq!(
        moqui_core::edge::media::turn_secret(&factory, "edge-1"),
        None,
        "TURN off"
    );

    let front = MediaRows {
        task: None,
        follow: None,
    };
    front.update(&turn, "secret-5");
    assert_eq!(moqui_core::edge::media::turn_secret(&factory, "edge-1"), None);
}

/// The operator hears of a Ping's Hello only when the edge member's areas or addresses changed; a TURN or media restart
/// alone is not news.
#[test]
fn only_new_areas_or_addresses_are_news() {
    let before = edge_off();
    let mut after = before.clone();
    after.media_started_ms = 9;
    assert!(!offers_changed(&before, &after), "a media restart at the same address");
    after.media_address = "203.0.113.5:4000".to_string();
    assert!(offers_changed(&before, &after));
    let mut areas = before.clone();
    areas.capabilities.push("mail".to_string());
    assert!(offers_changed(&before, &areas));
}
