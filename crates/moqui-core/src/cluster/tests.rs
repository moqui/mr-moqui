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

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_lib::env;
use moqui_lib::object::Value;
use moqui_lib::sync;

use super::{Member, Sender};
use crate::context::{Error, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::notify::{self, TopicMessage};
use crate::user::{now_millis, now_value, stamp_value};

const PROPS: &[&str] = &[
    "moqui_conf__instance__id",
    "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
    "moqui_conf__cluster_member__tls_cert",
    "moqui_conf__cluster_member__tls_key",
    "moqui_conf__cluster_member__https_port",
    "moqui_conf__cluster_member__base_url",
    "moqui_conf__edge__public_addresses",
    "moqui_conf__edge__mail_addresses",
];

#[test]
fn the_serialized_cluster_limit_includes_the_envelope_and_accepts_sixteen_mib() {
    let mut message = TopicMessage {
        origin_id: "peer".into(),
        message_id: "message".into(),
        body: serde_json::Value::String(String::new()),
    };
    let overhead = super::payload_bytes(&message).unwrap().len();
    message.body = serde_json::Value::String("x".repeat(super::MAX_CLUSTER_BODY - overhead));
    assert_eq!(super::payload_bytes(&message).unwrap().len(), super::MAX_CLUSTER_BODY);
    message.body = serde_json::Value::String("x".repeat(super::MAX_CLUSTER_BODY - overhead + 1));
    assert!(super::payload_bytes(&message).is_err());
}

#[test]
fn permanent_rejections_are_not_retried_or_counted_as_a_down_peer() {
    struct Refuse(AtomicUsize);
    impl Sender for Refuse {
        fn post(&self, _: &str, _: &str, _: &[u8]) -> Result<super::PostOutcome, Error> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(super::PostOutcome::Rejected(413))
        }
    }
    let refuse = Arc::new(Refuse(AtomicUsize::new(0)));
    let sender: Arc<dyn Sender> = refuse.clone();
    assert!(super::post_batch_with_retry(
        &sender,
        "https://peer",
        &[("collab-update", b"body".to_vec())]
    ));
    assert!(super::post_batch_with_retry(
        &sender,
        "https://peer",
        &[("entity-cache-invalidate", b"next".to_vec())]
    ));
    assert_eq!(refuse.0.load(Ordering::SeqCst), 2);
    assert!(super::PostOutcome::from_status(503).is_err());
}

/// A sender that carries a whole batch in one exchange and answers for the messages up to the first that fails.
struct Batches {
    /// The batches posted, each as its payloads.
    batches: Mutex<Vec<Vec<String>>>,
    /// Payloads that fail (busy) this many more times.
    busy: Mutex<Vec<(&'static str, usize)>>,
}

impl Sender for Batches {
    fn post(&self, _: &str, _: &str, _: &[u8]) -> Result<super::PostOutcome, Error> {
        panic!("a batch sender is posted to by batch")
    }

    fn post_batch(&self, _: &str, messages: &[(&str, &[u8])]) -> super::BatchOutcome {
        let payloads: Vec<String> = messages
            .iter()
            .map(|(_, payload)| String::from_utf8_lossy(payload).into_owned())
            .collect();
        sync::lock(&self.batches).push(payloads.clone());
        let mut outcomes = Vec::new();
        for payload in payloads {
            let mut busy = sync::lock(&self.busy);
            if let Some((_, left)) = busy.iter_mut().find(|(name, left)| *name == payload && *left > 0) {
                *left -= 1;
                return super::BatchOutcome {
                    outcomes,
                    failed: Some(Error::new("busy")),
                };
            }
            drop(busy);
            outcomes.push(super::PostOutcome::Accepted);
        }
        super::BatchOutcome { outcomes, failed: None }
    }
}

fn batches(busy: &[(&'static str, usize)]) -> Arc<Batches> {
    Arc::new(Batches {
        batches: Mutex::new(Vec::new()),
        busy: Mutex::new(busy.to_vec()),
    })
}

fn messages(names: &[&str]) -> Vec<(&'static str, Vec<u8>)> {
    names
        .iter()
        .map(|name| ("collab-update", name.as_bytes().to_vec()))
        .collect()
}

/// The default `post_batch` posts one message after another and stops at the first that fails, so the rest are sent
/// again in order rather than ahead of it.
#[test]
fn the_default_batch_stops_at_the_first_failure() {
    let scripted = Scripted {
        only: "second",
        fails_left: AtomicUsize::new(1),
        calls: AtomicUsize::new(0),
    };
    let outcome = scripted.post_batch(
        "https://peer",
        &[
            ("collab-update", b"first"),
            ("collab-update", b"second"),
            ("collab-update", b"third"),
        ],
    );
    assert_eq!(outcome.outcomes, vec![super::PostOutcome::Accepted]);
    assert!(outcome.failed.is_some());
    let outcome = scripted.post_batch(
        "https://peer",
        &[("collab-update", b"second"), ("collab-update", b"third")],
    );
    assert_eq!(outcome.outcomes.len(), 2);
    assert!(outcome.failed.is_none());
}

/// What a busy peer left unapplied is sent again from where it stopped, in order; each try that gets further starts the
/// count of tries again, and a peer that takes nothing three times running is down.
#[test]
fn a_batch_is_sent_again_from_the_first_unapplied_message() {
    let sender = batches(&[("b", 2), ("d", 1)]);
    let as_sender: Arc<dyn Sender> = sender.clone();
    assert!(super::post_batch_with_retry(
        &as_sender,
        "https://peer",
        &messages(&["a", "b", "c", "d", "e"])
    ));
    let sent = sync::lock(&sender.batches).clone();
    assert_eq!(
        sent,
        vec![
            vec!["a", "b", "c", "d", "e"],
            vec!["b", "c", "d", "e"],
            vec!["b", "c", "d", "e"],
            vec!["d", "e"],
        ]
    );
    let down = batches(&[("x", 3)]);
    let as_sender: Arc<dyn Sender> = down.clone();
    assert!(!super::post_batch_with_retry(
        &as_sender,
        "https://peer",
        &messages(&["x", "y"])
    ));
    assert_eq!(sync::lock(&down.batches).len(), 3);
}

struct Clean;

impl Drop for Clean {
    fn drop(&mut self) {
        for name in PROPS {
            env::clear_property(name);
        }
        env::clear_dotenv();
    }
}

fn lock() -> moqui_lib::sync::MutexGuard<'static, ()> {
    crate::user::session::cookie_property_lock()
}

struct Recording {
    calls: Mutex<Vec<Posted>>,
    /// The next posts that are lost.
    fails_left: AtomicUsize,
}

struct Posted {
    base: String,
    topic: String,
    payload: Vec<u8>,
}

impl Sender for Recording {
    fn post(&self, base_url: &str, topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
        let failed = self
            .fails_left
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1));
        if failed.is_ok() {
            return Err(Error::new("post failed"));
        }
        sync::lock(&self.calls).push(Posted {
            base: base_url.to_string(),
            topic: topic.to_string(),
            payload: payload.to_vec(),
        });
        Ok(super::PostOutcome::Accepted)
    }
}

fn install_recording(factory: &ExecutionContextFactory) -> Arc<Recording> {
    let recording = Arc::new(Recording {
        calls: Mutex::new(Vec::new()),
        fails_left: AtomicUsize::new(0),
    });
    super::install_sender(factory, Arc::clone(&recording) as Arc<dyn Sender>);
    recording
}

/// Counts and fails only posts whose payload names `only`.
struct Scripted {
    only: &'static str,
    fails_left: AtomicUsize,
    calls: AtomicUsize,
}

impl Sender for Scripted {
    fn post(&self, _base_url: &str, _topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
        if !String::from_utf8_lossy(payload).contains(self.only) {
            return Ok(super::PostOutcome::Accepted);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let left = self.fails_left.load(Ordering::SeqCst);
        if left > 0 {
            self.fails_left.fetch_sub(1, Ordering::SeqCst);
            return Err(Error::new("post failed"));
        }
        Ok(super::PostOutcome::Accepted)
    }
}

fn preset(instance_id: &str) {
    let (cert, key) = super::generate_cert_pair().expect("cert pair");
    env::set_property("moqui_conf__instance__id", instance_id);
    env::set_property(
        "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
        "session-key-for-tests",
    );
    env::set_property("moqui_conf__cluster_member__tls_cert", cert);
    env::set_property("moqui_conf__cluster_member__tls_key", key);
    env::set_property("moqui_conf__cluster_member__https_port", "");
    env::set_property("moqui_conf__cluster_member__base_url", "");
}

fn open_facade() -> (crate::context::ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn put_member(
    facade: &EntityFacade,
    instance_id: &str,
    base_url: &str,
    heartbeat: Value,
    session_fp: &str,
    cert_fp: &str,
) {
    super::write_member(
        facade,
        &Member {
            instance_id: instance_id.to_string(),
            base_url: base_url.to_string(),
            heartbeat,
            session_fp: session_fp.to_string(),
            cert_fp: cert_fp.to_string(),
            ssh_fp: String::new(),
            version: String::new(),
            edge_link_url: String::new(),
            edge_member_key: String::new(),
            mail_addresses: String::new(),
            lan_pin: None,
        },
    )
    .unwrap();
}

/// A cached entity, whose writes peers are told of.
const ROW: &str = "moqui.basic.Enumeration";

fn write_row(facade: &EntityFacade, id: &str, commit: bool) {
    facade.begin(ROW, None).unwrap();
    let mut value = facade.make_value(ROW).unwrap();
    value.set("enumId", Value::string(id));
    value.create(facade).unwrap();
    if commit {
        facade.commit(ROW).unwrap();
    } else {
        facade.rollback(ROW).unwrap();
    }
}

/// SEC-CLU-81: a member key the host set before the start is on the row from its first write, and one set after it is
/// written to the row at once; the member report carries it.
#[test]
fn a_member_publishes_its_edge_key_from_the_rows_first_write() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-keyed");
    let (ctx, facade) = open_facade();
    let _recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let first = "ab".repeat(32);
    super::set_edge_member_key(ctx.factory(), &first);
    super::start(ctx.factory()).unwrap();
    let members = super::load_members(&facade).unwrap();
    assert_eq!(members[0].edge_member_key, first, "on the row from the start");
    let second = "cd".repeat(32);
    super::set_edge_member_key(ctx.factory(), &second);
    let members = super::load_members(&facade).unwrap();
    assert_eq!(members[0].edge_member_key, second, "written at once after the start");
    let report = super::member_report(ctx.factory(), &facade).unwrap();
    assert_eq!(report[0].edge_member_key, second);
    moqui_lib::env::set_property(super::EDGE_MEMBER_KEY_PROPERTY, "");
}

/// The pin of a member's LAN path is on its row once the host said it, stays there through a new start until the host
/// says it again, and goes with an empty one; the list has each member's of this cluster once.
#[test]
fn the_pins_of_the_lan_path_are_those_the_members_rows_name() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-lan");
    let (ctx, facade) = open_facade();
    let _recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    super::start(ctx.factory()).unwrap();
    let pins = || super::lan_pins(ctx.factory(), &facade).unwrap();
    assert!(pins().is_empty());
    let (own, other) = ("ab".repeat(32), "cd".repeat(32));
    super::set_lan_pin(ctx.factory(), &own);
    assert_eq!(pins(), vec![own.clone()]);
    // another member with a key of its own, its heartbeat a while ago, and one of another cluster
    let me = super::lock(&super::ClusterState::of(ctx.factory()).member)
        .clone()
        .unwrap();
    for (id, cert, pin) in [
        ("inst-lan-2", me.cert_fp.clone(), other.clone()),
        ("inst-lan-3", me.cert_fp.clone(), own.clone()),
        ("inst-lan-4", "another".to_string(), "ef".repeat(32)),
    ] {
        super::write_member(
            &facade,
            &Member {
                instance_id: id.to_string(),
                heartbeat: super::millis_value(super::db_now(&facade) - 900_000),
                cert_fp: cert,
                lan_pin: Some(pin),
                ..me.clone()
            },
        )
        .unwrap();
    }
    let mut listed = pins();
    listed.sort();
    assert_eq!(listed, vec![own.clone(), other.clone()]);
    // this member starting again: its row keeps the pin until its LAN path is up
    super::start(ctx.factory()).unwrap();
    assert!(pins().contains(&own));
    super::set_lan_pin(ctx.factory(), &"12".repeat(32));
    assert!(pins().contains(&"12".repeat(32)));
}

/// A member of an edge cluster writes the addresses its mail leaves from on its row, `edge@mail-addresses` (else its
/// `edge@public-addresses`, which in the full stack are the front's), and the member report carries them, for its edge
/// node's offer of the mail's sender addresses (plans/archive/Edge-Node2.md E19).
#[test]
fn a_member_row_carries_its_mail_addresses() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-addressed");
    env::set_property("moqui_conf__edge__public_addresses", "203.0.113.80");
    assert_eq!(
        super::mail_addresses(),
        "203.0.113.80",
        "none of its own: the public addresses"
    );
    env::set_property("moqui_conf__edge__mail_addresses", " 198.51.100.11, 2001:db8::11 ");
    let (ctx, facade) = open_facade();
    let _recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    super::start(ctx.factory()).unwrap();
    let report = super::member_report(ctx.factory(), &facade).unwrap();
    assert_eq!(report[0].mail_addresses, "198.51.100.11, 2001:db8::11");
}

/// The SSH transport's properties a test set, cleared however it ends.
struct CleanSsh;

impl Drop for CleanSsh {
    fn drop(&mut self) {
        for name in [
            "moqui_conf__cluster_member__transport",
            super::SSH_ADDRESS_PROPERTY,
            super::SSH_FINGERPRINT_PROPERTY,
        ] {
            env::clear_property(name);
        }
    }
}

/// Members are reached over NOTIFY by the address of their row, which a base URL set beside the transport makes another:
/// what goes only over HTTPS is then sent, and the start says that NOTIFY is not used.
#[test]
fn a_base_url_beside_the_notify_transport_is_the_address() {
    let _lock = lock();
    let _clean = Clean;
    let _clean_ssh = CleanSsh;
    preset("inst-notify");
    env::set_property("moqui_conf__cluster_member__transport", "notify");
    let (ctx, _facade) = open_facade();
    let factory = ctx.factory();
    crate::watch::cluster::with_tabs_for_test(factory);
    let shares = || crate::watch::cluster::drafts_are_shared(factory);
    assert!(super::reached_by_notify(factory) && !super::notify_is_not_used(factory) && !shares());
    env::set_property("moqui_conf__cluster_member__base_url", "https://127.0.0.1:18443");
    assert!(!super::reached_by_notify(factory) && super::notify_is_not_used(factory) && shares());
}

/// An SSH server that binds again while the server runs has this member's row rewritten with its new address, the
/// base URL of `transport="ssh"`, and its host key (plans/archive/Runtime-Config.md §3.4, RC3); nothing is written before the
/// start, which writes the row itself.
#[test]
fn a_refreshed_member_names_its_new_ssh_address_and_host_key() {
    let _lock = lock();
    let _clean = Clean;
    let _clean_ssh = CleanSsh;
    preset("inst-ssh-refresh");
    env::set_property("moqui_conf__cluster_member__transport", "ssh");
    env::set_property(super::SSH_ADDRESS_PROPERTY, "127.0.0.1:2222");
    env::set_property(super::SSH_FINGERPRINT_PROPERTY, "SHA256:first");
    let (ctx, facade) = open_facade();
    let _recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let row = || {
        super::load_members(&facade)
            .unwrap()
            .into_iter()
            .find(|member| member.instance_id == "inst-ssh-refresh")
            .map(|member| (member.base_url, member.ssh_fp))
    };
    super::refresh_member(ctx.factory());
    assert_eq!(row(), None, "no row before the start");
    super::start(ctx.factory()).unwrap();
    let first = ("ssh://127.0.0.1:2222".to_string(), "SHA256:first".to_string());
    assert_eq!(row(), Some(first));
    env::set_property(super::SSH_ADDRESS_PROPERTY, "127.0.0.1:2223");
    env::set_property(super::SSH_FINGERPRINT_PROPERTY, "SHA256:second");
    super::refresh_member(ctx.factory());
    let second = ("ssh://127.0.0.1:2223".to_string(), "SHA256:second".to_string());
    assert_eq!(row(), Some(second.clone()));
    // the SSH server off: no base URL can be made, so the row keeps the one it has
    env::set_property(super::SSH_ADDRESS_PROPERTY, "");
    super::refresh_member(ctx.factory());
    assert_eq!(row(), Some(second));
}

#[test]
fn first_start_upserts_one_member_and_does_not_post() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-first");
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    super::start(ctx.factory()).unwrap();
    super::start(ctx.factory()).unwrap();
    let members = super::load_members(&facade).unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].instance_id, "inst-first");
    assert_eq!(members[0].base_url, "https://127.0.0.1:8444");
    assert!(sync::lock(&recording.calls).is_empty());
}

#[test]
fn commit_posts_once_and_remote_apply_does_not_repost() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-local");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    put_member(
        &facade,
        "inst-peer",
        "https://peer.example:8444/",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::start(ctx.factory()).unwrap();
    super::start(ctx.factory()).unwrap();
    assert_eq!(super::load_members(&facade).unwrap().len(), 2);
    write_row(&facade, "V1", false);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(sync::lock(&recording.calls).is_empty());
    write_row(&facade, "V2", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let calls = sync::lock(&recording.calls);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].base, "https://peer.example:8444");
    assert_eq!(calls[0].topic, "entity-cache-invalidate");
    assert_eq!(
        format!("{}/cluster/{}", calls[0].base, calls[0].topic),
        "https://peer.example:8444/cluster/entity-cache-invalidate"
    );
    let json: serde_json::Value = serde_json::from_slice(&calls[0].payload).unwrap();
    assert_eq!(json["origin_id"], notify::origin_id());
    assert!(!json["message_id"].as_str().unwrap_or("").is_empty());
    assert_eq!(json["body"]["entityName"], ROW);
    assert_eq!(json["body"]["primaryKey"]["enumId"], "V2");
    let message = TopicMessage {
        origin_id: json["origin_id"].as_str().unwrap().to_string(),
        message_id: json["message_id"].as_str().unwrap().to_string(),
        body: json["body"].clone(),
    };
    drop(calls);
    super::apply_remote(&facade, "entity-cache-invalidate", &message).unwrap();
    super::apply_remote(&facade, "entity-cache-invalidate", &message).unwrap();
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(sync::lock(&recording.calls).len(), 1);
    let err = super::apply_remote(&facade, "not-a-topic", &message).unwrap_err();
    assert!(err.to_string().contains("unknown topic"));
}

/// Ending another session of the user by its visit posts `session-end` to the peers, which may hold it live; applied
/// on a peer it is not posted again.
#[test]
fn ending_a_session_by_its_visit_posts_session_end_once() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-end");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    put_member(
        &facade,
        "inst-end-peer",
        "https://end-peer.example:8444/",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::start(ctx.factory()).unwrap();
    {
        let _authz = ctx.disable_authz();
        let mut visit = facade.make_value("moqui.server.Visit").unwrap();
        visit.set("visitId", Value::string("END_VISIT"));
        visit.set("userId", Value::string("END_USER"));
        visit.create(&facade).unwrap();
        let mut row = facade.make_value("moqui.server.HttpSession").unwrap();
        row.set("sessionId", Value::string("END_SESSION"));
        row.set("visitId", Value::string("END_VISIT"));
        row.set("userId", Value::string("END_USER"));
        row.create(&facade).unwrap();
    }
    crate::user::session::set_user("END_USER", "end-user");
    assert_eq!(crate::user::session::end_user_visit("END_VISIT").unwrap(), 1);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let session_ends = |recording: &Recording| -> Vec<serde_json::Value> {
        sync::lock(&recording.calls)
            .iter()
            .filter(|call| call.topic == notify::SESSION_END)
            .map(|call| serde_json::from_slice(&call.payload).unwrap())
            .collect()
    };
    let posted = session_ends(&recording);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0]["body"]["sessionIds"], serde_json::json!(["END_SESSION"]));
    let message = TopicMessage {
        origin_id: "inst-end-peer-origin".to_string(),
        message_id: posted[0]["message_id"].as_str().unwrap().to_string(),
        body: posted[0]["body"].clone(),
    };
    super::apply_remote(&facade, notify::SESSION_END, &message).unwrap();
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(session_ends(&recording).len(), 1, "a remote apply is not posted again");
}

/// A message published without a `message_id` (as co-editing's updates were) is posted with one: a peer refuses a
/// post without it.
#[test]
fn a_message_without_an_id_is_posted_with_one() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-noid");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    put_member(
        &facade,
        "inst-noid-peer",
        "https://noid-peer.example:8444/",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::start(ctx.factory()).unwrap();
    let message = TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: String::new(),
        body: serde_json::json!({ "doc": "D1" }),
    };
    super::publish(&facade, notify::COLLAB_UPDATE, &message).unwrap();
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let posted: Vec<serde_json::Value> = sync::lock(&recording.calls)
        .iter()
        .filter(|call| call.topic == notify::COLLAB_UPDATE)
        .map(|call| serde_json::from_slice(&call.payload).unwrap())
        .collect();
    assert_eq!(posted.len(), 1);
    assert!(!posted[0]["message_id"].as_str().unwrap_or_default().is_empty());
    assert_eq!(posted[0]["body"]["doc"], "D1");
}

#[test]
fn a_second_factory_does_not_post_through_the_first_ones_sender() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-two");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (first, first_facade) = open_facade();
    let first_recording = install_recording(first.factory());
    let (second, second_facade) = open_facade();
    let second_recording = install_recording(second.factory());
    for (ctx, facade, peer) in [
        (&first, &first_facade, "https://first-peer.example:8444"),
        (&second, &second_facade, "https://second-peer.example:8444"),
    ] {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        put_member(
            facade,
            "inst-two-peer",
            peer,
            now_value(),
            &fingerprints.session,
            &fingerprints.cert,
        );
        super::start(ctx.factory()).unwrap();
    }
    {
        let _entered = second.enter();
        let _authz = second.disable_authz();
        write_row(&second_facade, "TWO-V1", true);
    }
    assert!(super::wait_for_sends(first.factory(), Duration::from_secs(5)));
    assert!(super::wait_for_sends(second.factory(), Duration::from_secs(5)));
    assert!(sync::lock(&first_recording.calls).is_empty());
    let calls = sync::lock(&second_recording.calls);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].base, "https://second-peer.example:8444");
}

#[test]
fn a_live_peer_with_a_different_fingerprint_fails_start() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-mismatch");
    let fingerprints = super::configured_fingerprints().unwrap();
    let cert = env::get_prop_or_env("moqui_conf__cluster_member__tls_cert");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    put_member(
        &facade,
        "inst-other-session",
        "https://peer.example:8444",
        now_value(),
        "different-session",
        &fingerprints.cert,
    );
    let err = super::start(ctx.factory()).unwrap_err();
    let shown = format!("{err}");
    assert!(shown.contains("session-config cookie-key"));
    assert!(!shown.contains("session-key-for-tests"));
    assert!(!shown.contains(&cert));

    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    put_member(
        &facade,
        "inst-other-cert",
        "https://peer.example:8444",
        now_value(),
        &fingerprints.session,
        "different-cert",
    );
    let err = super::start(ctx.factory()).unwrap_err();
    let shown = format!("{err}");
    assert!(shown.contains("cluster-member@tls-cert"));
    assert!(!shown.contains(&cert));
    assert!(!shown.contains("session-key-for-tests"));
}

#[test]
fn a_stale_peer_is_not_posted() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-stale");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    let stale = now_millis() - 4 * 60 * 1000;
    put_member(
        &facade,
        "inst-old",
        "https://old.example:8443",
        stamp_value(stale),
        &fingerprints.session,
        &fingerprints.cert,
    );
    put_member(
        &facade,
        "inst-null",
        "https://null.example:8443",
        Value::Null,
        &fingerprints.session,
        &fingerprints.cert,
    );
    write_row(&facade, "V3", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(sync::lock(&recording.calls).is_empty());
}

fn heartbeat_of(facade: &EntityFacade, instance_id: &str) -> Option<i64> {
    super::load_members(facade)
        .unwrap()
        .into_iter()
        .find(|member| member.instance_id == instance_id)
        .and_then(|member| member.heartbeat)
}

fn delete_member_row(facade: &EntityFacade, instance_id: &str) {
    let mut row = facade.make_value(super::MEMBER).unwrap();
    row.set("instanceId", Value::string(instance_id));
    row.delete(facade).unwrap();
    assert!(heartbeat_of(facade, instance_id).is_none());
}

#[test]
fn a_heartbeat_moves_the_member_and_a_tick_runs_the_stand_in() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-tick");
    let pools = crate::service::ServicePools::bounded(1, 4);
    let ctx = ExecutionContextFactory::test_context_with("", pools);
    let hit = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&hit);
    ctx.factory()
        .service_pools()
        .add_tick_hook(move || flag.store(true, Ordering::SeqCst));
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    super::start(ctx.factory()).unwrap();
    let before = heartbeat_of(&facade, "inst-tick").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    ctx.factory().service_pools().tick();
    assert!(hit.load(Ordering::SeqCst));
    super::heartbeat(ctx.factory());
    let after = heartbeat_of(&facade, "inst-tick").unwrap();
    assert!(after > before, "heartbeat {before} did not move to {after}");
}

/// Peers delete the row of a member whose heartbeat stopped for ten windows; its next heartbeat writes it again, with
/// the fingerprints and base URL it started with.
#[test]
fn a_member_whose_row_was_deleted_registers_again_on_the_next_heartbeat() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-gone");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    let started = super::load_members(&facade).unwrap();
    delete_member_row(&facade, "inst-gone");
    super::heartbeat(ctx.factory());
    let members = super::load_members(&facade).unwrap();
    let again = members.iter().find(|member| member.instance_id == "inst-gone").unwrap();
    let first = started.iter().find(|member| member.instance_id == "inst-gone").unwrap();
    assert!(again.heartbeat.is_some());
    assert_eq!(again.base_url, first.base_url);
    assert_eq!(again.session_fp, first.session_fp);
    assert_eq!(again.cert_fp, first.cert_fp);
}

/// A registry with one SSH listener on, for the member summary.
struct OneListener;

impl crate::listeners::ListenerControl for OneListener {
    fn listeners(&self) -> Vec<crate::listeners::ListenerInfo> {
        vec![crate::listeners::ListenerInfo {
            name: "SSH".to_string(),
            state: crate::startup::State::on("tcp 127.0.0.1:2222"),
            since: None,
            cause: None,
            address: Some("127.0.0.1:2222".to_string()),
            live: true,
            pending: None,
            last_error: None,
            connections: None,
            dependents: Vec::new(),
            selectors: Vec::new(),
        }]
    }

    fn reconcile(
        &self,
        _request: crate::listeners::ReconcileRequest,
        _wait: Duration,
    ) -> Result<Vec<crate::listeners::Outcome>, String> {
        Ok(Vec::new())
    }

    fn reconcile_later(&self, _request: crate::listeners::ReconcileRequest, _delay: Duration) {}

    fn check_port(&self, _name: &str, _host: Option<&str>, _port: u16) -> Result<(), String> {
        Ok(())
    }
}

/// Each heartbeat writes what this member's listeners are doing on its row, from its registry's published snapshot
/// (plans/archive/Runtime-Config.md §3.6, RC10): none where no listeners run in the process, and a row written again after
/// peers deleted it keeps it. A start writes none, so a row a previous run left says nothing stale.
#[test]
fn a_heartbeat_writes_the_members_listener_summary() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-summary");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let summary = || {
        let rows = facade.find(super::MEMBER).unwrap().disable_authz().list().unwrap();
        let text = |row: &crate::entity::EntityValue, name: &str| match row.get(name) {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        rows.values()
            .iter()
            .find(|row| text(row, "instanceId") == "inst-summary")
            .map(|row| text(row, "listenerSummary"))
    };
    super::start(ctx.factory()).unwrap();
    assert_eq!(summary().as_deref(), Some(""));
    super::heartbeat(ctx.factory());
    assert_eq!(summary().as_deref(), Some(""), "no listeners run in this process");
    crate::listeners::install(ctx.factory(), Arc::new(OneListener));
    super::heartbeat(ctx.factory());
    assert_eq!(summary().as_deref(), Some("SSH on 2222"));
    delete_member_row(&facade, "inst-summary");
    super::heartbeat(ctx.factory());
    assert_eq!(summary().as_deref(), Some("SSH on 2222"), "written again with the row");
    super::start(ctx.factory()).unwrap();
    assert_eq!(
        summary().as_deref(),
        Some(""),
        "a start says nothing until its first heartbeat"
    );
}

/// The members of this member's own cluster, as a change made for every member counts them and its receiver checks the
/// sender (plans/archive/Runtime-Config.md §3.6): live rows of this member's material only, so another cluster's member on the
/// same database is none, though every live row counts for `live_member_count`.
#[test]
fn a_live_cluster_member_is_one_of_this_members_material() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-own");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    put_member(
        &facade,
        "inst-same",
        "https://same.example:8444",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    put_member(
        &facade,
        "inst-other",
        "https://other.example:8444",
        now_value(),
        "another session key",
        "another certificate",
    );
    assert_eq!(super::live_member_count(ctx.factory(), &facade).unwrap(), 3);
    assert_eq!(super::live_cluster_member_count(ctx.factory(), &facade).unwrap(), 2);
    assert!(super::is_live_cluster_member(ctx.factory(), &facade, "inst-same").unwrap());
    assert!(!super::is_live_cluster_member(ctx.factory(), &facade, "inst-other").unwrap());
    assert!(super::is_live_member(ctx.factory(), &facade, "inst-other").unwrap());
}

/// How long a member is gone counts from its last heartbeat, and only once it is no longer live; one whose row was
/// cleaned up is gone for as long as a dead row is kept.
#[test]
fn a_member_is_gone_since_its_last_heartbeat() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-asks");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let gone = |id: &str| super::member_gone_millis(&facade, id).unwrap();
    assert_eq!(
        (super::member_id(&facade), gone("inst-dead")),
        (None, None),
        "in no cluster"
    );
    super::start(ctx.factory()).unwrap();
    assert_eq!(super::member_id(&facade).as_deref(), Some("inst-asks"));
    let window = super::window_millis(ctx.factory());
    let put = |id: &str, heartbeat: i64| {
        let at = crate::user::stamp_value(heartbeat);
        put_member(
            &facade,
            id,
            "https://m.example:8444",
            at,
            "a session key",
            "a certificate",
        );
    };
    let now = crate::user::now_millis();
    put("inst-live", now);
    put("inst-dead", now - 2 * window);
    assert_eq!((gone("inst-asks"), gone("inst-live")), (None, None));
    let since = gone("inst-dead").unwrap();
    assert!(since >= 2 * window - 5_000 && since < 3 * window, "{since}");
    assert_eq!(gone("inst-never"), Some(window * super::DEAD_WINDOWS));
}

/// The heartbeat has a thread of its own: a scheduler hook that does not return (a long job pass, a slow session
/// flush) does not stop it. The row is deleted while the hook is held, so only a heartbeat brings it back.
#[test]
fn the_heartbeat_runs_while_a_scheduler_hook_is_blocked() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-busy");
    let pools = crate::service::ServicePools::bounded(1, 4);
    let ctx = ExecutionContextFactory::test_context_with("", pools);
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    ctx.factory().service_pools().add_tick_hook(move || {
        let _ = entered_tx.send(());
        let _ = sync::lock(&release_rx).recv();
    });
    super::set_heartbeat_interval(ctx.factory(), Duration::from_millis(50));
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    let ticking = {
        let factory = Arc::clone(ctx.factory());
        std::thread::spawn(move || {
            factory.service_pools().tick();
        })
    };
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    delete_member_row(&facade, "inst-busy");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while heartbeat_of(&facade, "inst-busy").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "no heartbeat while the hook was held"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    release_tx.send(()).unwrap();
    ticking.join().unwrap();
}

#[test]
fn a_sender_retries_three_times_and_an_always_failing_sender_does_not_panic() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-retry");
    let fingerprints = super::configured_fingerprints().unwrap();
    let scripted = Arc::new(Scripted {
        only: "RETRY-V4",
        fails_left: AtomicUsize::new(2),
        calls: AtomicUsize::new(0),
    });
    let (ctx, facade) = open_facade();
    super::install_sender(ctx.factory(), Arc::clone(&scripted) as Arc<dyn Sender>);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    put_member(
        &facade,
        "inst-retry-peer",
        "https://retry.example:8443",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    write_row(&facade, "RETRY-V4", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(scripted.calls.load(Ordering::SeqCst), 3);

    let always = Arc::new(Scripted {
        only: "RETRY-V5",
        fails_left: AtomicUsize::new(9),
        calls: AtomicUsize::new(0),
    });
    super::install_sender(ctx.factory(), Arc::clone(&always) as Arc<dyn Sender>);
    write_row(&facade, "RETRY-V5", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(always.calls.load(Ordering::SeqCst), 3);

    *super::lock(&super::ClusterState::of(ctx.factory()).sender) = None;
    write_row(&facade, "RETRY-V6", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
}

#[test]
fn many_writes_in_one_wait_reach_a_peer_as_one_invalidation_covering_them_all_and_the_commit_does_not_wait() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-batch");
    let fingerprints = super::configured_fingerprints().unwrap();
    // A peer that takes a while to answer: the commit returns long before the posts are done.
    struct Slow(Mutex<Vec<String>>);
    impl Sender for Slow {
        fn post(&self, _base_url: &str, _topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
            std::thread::sleep(Duration::from_millis(200));
            sync::lock(&self.0).push(String::from_utf8_lossy(payload).to_string());
            Ok(super::PostOutcome::Accepted)
        }
    }
    let slow = Arc::new(Slow(Mutex::new(Vec::new())));
    let (ctx, facade) = open_facade();
    super::install_sender(ctx.factory(), Arc::clone(&slow) as Arc<dyn Sender>);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    put_member(
        &facade,
        "inst-batch-peer",
        "https://batch.example:8443",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    let started = std::time::Instant::now();
    facade.begin(ROW, None).unwrap();
    for index in 0..200 {
        let mut value = facade.make_value(ROW).unwrap();
        value.set("enumId", Value::string(format!("BATCH-{index}")));
        value.create(&facade).unwrap();
    }
    facade.commit(ROW).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the commit waited on the peer: {:?}",
        started.elapsed()
    );
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(10)));
    let posted = sync::lock(&slow.0);
    let bodies: Vec<serde_json::Value> = posted
        .iter()
        .map(|text| serde_json::from_str::<serde_json::Value>(text).unwrap()["body"].clone())
        .filter(|body| body["entityName"] == ROW)
        .collect();
    // The first commit callback may be taken alone before the rest are queued; the rest arrive together.
    assert!((1..=2).contains(&bodies.len()), "{} posts for 200 writes", bodies.len());
    // Every write is covered: by its key, or by a message for the whole entity (past the keys one message carries).
    let whole = bodies
        .iter()
        .any(|body| body.get("primaryKey").is_none() && body.get("primaryKeys").is_none());
    let mut keys: std::collections::HashSet<String> = std::collections::HashSet::new();
    for body in &bodies {
        if let Some(key) = body["primaryKey"]["enumId"].as_str() {
            keys.insert(key.to_string());
        }
        for key in body["primaryKeys"].as_array().into_iter().flatten() {
            keys.insert(key["enumId"].as_str().unwrap().to_string());
        }
    }
    assert!(
        whole || (0..200).all(|index| keys.contains(&format!("BATCH-{index}"))),
        "not every write is covered: {bodies:?}"
    );
    assert!(
        whole,
        "200 keys are past what one message carries, so the entity goes whole"
    );
}

/// Peers are posted to at once: one that is slow to answer does not hold up the others. Two peers that each take
/// 600 ms are both done in well under the 1.2 s one after the other would take, whichever is first.
#[test]
fn a_slow_peer_does_not_hold_up_the_others() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-parallel");
    let fingerprints = super::configured_fingerprints().unwrap();
    struct Timed {
        started: std::time::Instant,
        posts: Mutex<Vec<(String, Duration)>>,
    }
    impl Sender for Timed {
        fn post(&self, base_url: &str, _topic: &str, _payload: &[u8]) -> Result<super::PostOutcome, Error> {
            std::thread::sleep(Duration::from_millis(600));
            sync::lock(&self.posts).push((base_url.to_string(), self.started.elapsed()));
            Ok(super::PostOutcome::Accepted)
        }
    }
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    for (id, url) in [
        ("inst-par-one", "https://one.example:8444"),
        ("inst-par-two", "https://two.example:8444"),
    ] {
        put_member(&facade, id, url, now_value(), &fingerprints.session, &fingerprints.cert);
    }
    super::start(ctx.factory()).unwrap();
    let timed = Arc::new(Timed {
        started: std::time::Instant::now(),
        posts: Mutex::new(Vec::new()),
    });
    super::install_sender(ctx.factory(), Arc::clone(&timed) as Arc<dyn Sender>);
    write_row(&facade, "PAR-V1", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let posts = sync::lock(&timed.posts);
    let visitor: Vec<&(String, Duration)> = posts.iter().collect();
    assert_eq!(visitor.len(), 2, "{posts:?}");
    let last = visitor.iter().map(|(_, at)| *at).max().unwrap_or_default();
    assert!(
        last < Duration::from_millis(1_100),
        "the peers were posted to one after the other: {posts:?}"
    );
}

#[test]
fn cluster_tls_pair_is_stable_and_a_cert_without_a_key_fails() {
    let _lock = lock();
    let _clean = Clean;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let _env = ConfGuard;
    let _example = crate::testing::ExampleOff::new();
    let before = repo_env_stamp(&root);
    let temp = TempRuntime::new("cluster-cert");
    crate::context::layout::link_base_set(&root.join("runtime/components/base"), temp.path()).unwrap();
    let framework = root.join("runtime/components/base/framework");
    // a dev instance makes its dev seal, and the pair is a SecretValue every member reads from the shared database
    // (plans/archive/Sealed-Secrets.md §3.4, S4), never a line of .env
    let _purpose = PurposeGuard::dev();
    let database = crate::testing::open();
    let factory = ExecutionContextFactory::boot_with_framework(temp.path(), &framework).unwrap();
    factory.set_entity(database.clone());
    let cert = factory
        .secret(crate::seal::secrets::CLUSTER_CERT)
        .unwrap()
        .unwrap()
        .to_string();
    let key = factory
        .secret(crate::seal::secrets::CLUSTER_KEY)
        .unwrap()
        .unwrap()
        .to_string();
    assert_one_line_der(&cert);
    assert_one_line_der(&key);
    assert_ne!(cert, key);
    let env_text = std::fs::read_to_string(temp.path().join(".env")).unwrap_or_default();
    assert!(
        !env_text.contains("tls_cert") && !env_text.contains("tls_key"),
        "{env_text}"
    );
    super::start(&factory).unwrap();
    let instance = super::instance_id(&factory).unwrap();
    assert!(env::get_prop_or_env("moqui_conf__instance__id").is_empty());
    assert_eq!(instance.len(), 36);
    assert!(instance.contains('-'));
    drop(factory);
    env::clear_dotenv();
    let again = ExecutionContextFactory::boot_with_framework(temp.path(), &framework).unwrap();
    again.set_entity(database.clone());
    assert_eq!(
        again
            .secret(crate::seal::secrets::CLUSTER_CERT)
            .unwrap()
            .unwrap()
            .as_str(),
        cert
    );
    assert_eq!(
        again
            .secret(crate::seal::secrets::CLUSTER_KEY)
            .unwrap()
            .unwrap()
            .as_str(),
        key
    );
    // The instance id is the instance's own, in runtime/db, not in the .env the members share.
    assert!(!std::fs::read_to_string(temp.path().join(".env"))
        .unwrap_or_default()
        .contains("moqui_conf__instance__id"));
    assert_eq!(
        std::fs::read_to_string(temp.path().join("db/instance_id"))
            .unwrap()
            .trim(),
        instance
    );
    super::start(&again).unwrap();
    assert_eq!(super::instance_id(&again).unwrap(), instance);
    drop(again);
    env::clear_dotenv();

    let blocked = TempRuntime::new("cluster-half");
    crate::context::layout::link_base_set(&root.join("runtime/components/base"), blocked.path()).unwrap();
    env::set_property("moqui_conf__cluster_member__tls_cert", "configured-cert-value");
    let err = match ExecutionContextFactory::boot_with_framework(blocked.path(), &framework) {
        Ok(_) => panic!("boot succeeded with a certificate and no key"),
        Err(err) => err,
    };
    let shown = format!("{err} {err:?}");
    assert!(shown.contains("cluster-member@tls-cert"));
    assert!(shown.contains("cluster-member@tls-key"));
    assert!(!shown.contains("CHANGEME"));
    assert!(!shown.contains("configured-cert-value"));
    assert_eq!(repo_env_stamp(&root), before);
}

fn assert_one_line_der(text: &str) {
    assert!(!text.is_empty());
    assert!(!text.contains('\n'));
    assert!(!text.contains('\r'));
    assert!(text.chars().all(|ch| !ch.is_whitespace()));
    assert!(!text.contains("CHANGEME"));
    let der = STANDARD.decode(text).unwrap();
    assert!(!der.is_empty());
    assert_eq!(der[0], 0x30);
}

/// The instance purpose `dev` as a process property until dropped.
struct PurposeGuard;

impl PurposeGuard {
    fn dev() -> Self {
        env::set_property("moqui_conf__instance__purpose", "dev".to_string());
        PurposeGuard
    }
}

impl Drop for PurposeGuard {
    fn drop(&mut self) {
        env::clear_property("moqui_conf__instance__purpose");
    }
}

/// Clears the `.env` table a boot test loaded.
struct ConfGuard;

impl Drop for ConfGuard {
    fn drop(&mut self) {
        env::clear_dotenv();
    }
}

struct TempRuntime(PathBuf);

impl TempRuntime {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("moqui-cluster-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(path.join("conf")).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRuntime {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo_env_stamp(root: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(root.join("runtime/.env")).ok()?;
    Some((meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
}

#[test]
fn a_direct_send_goes_to_its_member_only_and_to_this_member_locally() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-direct");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    for (id, url) in [
        ("inst-direct-media", "https://media.example:8444"),
        ("inst-direct-other", "https://other.example:8444"),
    ] {
        put_member(&facade, id, url, now_value(), &fingerprints.session, &fingerprints.cert);
    }
    put_member(
        &facade,
        "inst-direct-stale",
        "https://stale.example:8444",
        Value::I64(1),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::start(ctx.factory()).unwrap();
    let local = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&local);
    let _subscription = notify::subscribe(
        notify::RTC_SIGNAL,
        Arc::new(move |message: &TopicMessage| sync::lock(&seen).push(message.body.clone())),
    )
    .unwrap();
    let message = |target: &str| TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: crate::entity::uuid_v4().unwrap(),
        body: serde_json::json!({ "target": target, "kind": "frame" }),
    };
    super::send_to(
        &facade,
        "inst-direct-media",
        notify::RTC_SIGNAL,
        &message("inst-direct-media"),
    )
    .unwrap();
    super::send_to(&facade, "inst-direct", notify::RTC_SIGNAL, &message("inst-direct")).unwrap();
    assert!(super::send_to(
        &facade,
        "inst-direct-stale",
        notify::RTC_SIGNAL,
        &message("inst-direct-stale")
    )
    .is_err());
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while sync::lock(&recording.calls)
        .iter()
        .all(|c| c.topic != notify::RTC_SIGNAL)
        && std::time::Instant::now() < until
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    let posted: Vec<String> = sync::lock(&recording.calls)
        .iter()
        .filter(|c| c.topic == notify::RTC_SIGNAL)
        .map(|c| c.base.clone())
        .collect();
    assert_eq!(posted, vec!["https://media.example:8444".to_string()]);
    let local = sync::lock(&local).clone();
    assert_eq!(local.len(), 1, "{local:?}");
    assert_eq!(local[0]["target"], "inst-direct");
    assert!(super::for_this_member(ctx.factory(), &message("inst-direct")));
    assert!(!super::for_this_member(ctx.factory(), &message("inst-direct-media")));
}

/// Of what changes all the time a member gets the newest: one of a key that waits takes the place of the one before. A member
/// whose posts are slow or fail holds up neither the others nor what is sent directly, and is sent nothing for a while.
#[test]
fn the_newest_of_a_key_is_sent_and_a_slow_member_holds_up_no_other() {
    /// Holds the posts to one member until it is let go, and fails those to another.
    struct Slow {
        posts: Mutex<Vec<(String, serde_json::Value)>>,
        held: Mutex<std::sync::mpsc::Receiver<()>>,
    }
    impl Sender for Slow {
        fn post(&self, base_url: &str, _topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
            let body: serde_json::Value = serde_json::from_slice(payload).unwrap();
            sync::lock(&self.posts).push((base_url.to_string(), body["body"]["n"].clone()));
            if base_url.contains("slow") {
                let _ = sync::lock(&self.held).recv();
            }
            if base_url.contains("down") {
                return Err(Error::new("down"));
            }
            Ok(super::PostOutcome::Accepted)
        }
    }
    let _lock = lock();
    let _clean = Clean;
    preset("inst-latest");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let (release, held) = std::sync::mpsc::channel();
    let sender = Arc::new(Slow {
        posts: Mutex::default(),
        held: Mutex::new(held),
    });
    super::install_sender(ctx.factory(), Arc::clone(&sender) as Arc<dyn Sender>);
    let _entered = ctx.enter();
    for name in ["slow", "well", "down"] {
        let (id, url) = (format!("inst-latest-{name}"), format!("https://{name}.example:8444"));
        put_member(
            &facade,
            &id,
            &url,
            now_value(),
            &fingerprints.session,
            &fingerprints.cert,
        );
    }
    super::start(ctx.factory()).unwrap();
    let send = |member: &str, key: &str, n: u32| {
        let message = TopicMessage {
            origin_id: notify::origin_id().to_string(),
            message_id: format!("latest-{member}-{key}-{n}"),
            body: serde_json::json!({ "n": n }),
        };
        let member = format!("inst-latest-{member}");
        super::send_latest(&facade, &member, notify::ROOM_PRESENCE, key, &message).unwrap();
    };
    let sent = |name: &str| -> Vec<u64> {
        let posts = sync::lock(&sender.posts);
        let to = posts.iter().filter(|(base, _)| base.contains(name));
        to.filter_map(|(_, n)| n.as_u64()).collect()
    };
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(std::time::Instant::now() < until, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    send("slow", "hall", 1);
    wait("the first post", &|| sent("slow") == [1]);
    for n in 2..=9 {
        send("slow", "hall", n);
        send("slow", "yard", n + 100);
    }
    send("well", "hall", 1);
    wait("the other member", &|| sent("well") == [1]);
    release.send(()).unwrap();
    wait("the newest of the first key", &|| sent("slow") == [1, 9]);
    release.send(()).unwrap();
    wait("the newest of the second", &|| sent("slow") == [1, 9, 109]);
    drop(release);
    send("down", "hall", 1);
    wait("the failed post", &|| sent("down") == [1]);
    std::thread::sleep(Duration::from_millis(50));
    send("down", "hall", 2);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(sent("down"), [1], "not at once again");
    assert!(super::send_latest(
        &facade,
        "inst-latest-none",
        notify::ROOM_PRESENCE,
        "hall",
        &TopicMessage {
            origin_id: String::new(),
            message_id: String::new(),
            body: serde_json::json!({}),
        }
    )
    .is_err());
}

fn invalidation(entity: &str, key: Option<&str>) -> TopicMessage {
    let primary_key = key.map_or_else(|| serde_json::json!({}), |id| serde_json::json!({ "enumId": id }));
    TopicMessage {
        origin_id: "peer".into(),
        message_id: format!("m-{entity}-{}", key.unwrap_or("")),
        body: serde_json::json!({ "entityName": entity, "primaryKey": primary_key }),
    }
}

/// HL-017: an invalidation joins the one waiting for its entity and carries every key, up to the cap; past it, or
/// with a write that had no usable key, the whole entity. Past the entities bound the invalidations become one clear of
/// every entity cache, which covers what comes after; other topics are bounded apart and do not push invalidations out.
#[test]
fn queued_invalidations_keep_every_key_and_widen_past_their_bounds() {
    let limits = super::Limits {
        others: 1,
        entities: 2,
        keys: 2,
    };
    let mut queue = super::Queue::default();
    let take =
        |queue: &mut super::Queue, topic, message| assert_eq!(queue.push(topic, message, limits), super::Queued::Taken);
    take(&mut queue, "collab-update", invalidation("doc", None));
    assert_eq!(
        queue.push("collab-update", invalidation("doc2", None), limits),
        super::Queued::Dropped,
        "other topics are bounded on their own"
    );
    take(&mut queue, "entity-cache-invalidate", invalidation("E1", Some("A")));
    take(&mut queue, "entity-cache-invalidate", invalidation("E1", Some("B")));
    take(&mut queue, "entity-cache-invalidate", invalidation("E1", Some("A")));
    take(&mut queue, "entity-cache-invalidate", invalidation("E2", None));
    take(&mut queue, "entity-cache-invalidate", invalidation("E2", Some("C")));
    let bodies: Vec<serde_json::Value> = queue.messages.iter().map(|(_, message)| message.body.clone()).collect();
    assert_eq!(bodies.len(), 3);
    assert_eq!(
        bodies[1]["primaryKeys"],
        serde_json::json!([{ "enumId": "A" }, { "enumId": "B" }])
    );
    assert!(bodies[1].get("primaryKey").is_none());
    assert!(
        bodies[2].get("primaryKey").is_none() && bodies[2].get("primaryKeys").is_none(),
        "a write with no key makes the entity whole, and a later key does not narrow it: {}",
        bodies[2]
    );
    take(&mut queue, "entity-cache-invalidate", invalidation("E1", Some("D")));
    let e1 = &queue.messages[1].1.body;
    assert!(
        e1.get("primaryKeys").is_none(),
        "past the cap the entity goes whole: {e1}"
    );
    // A third entity is past the entities bound.
    take(&mut queue, "entity-cache-invalidate", invalidation("E3", Some("X")));
    take(&mut queue, "entity-cache-invalidate", invalidation("E4", Some("Y")));
    let batch = queue.take();
    assert_eq!(batch.len(), 2, "the other topic and one clear of every entity cache");
    assert_eq!(batch[0].0, "collab-update");
    assert_eq!(batch[1].1.body, serde_json::json!({ "clearAll": true }));
    assert!(queue.messages.is_empty() && queue.invalidations.is_empty() && queue.clear_all.is_none());
}

/// HL-033: a bulk delete's invalidation carries its chunk's keys in `primaryKeys`; it joins a waiting one with each
/// of them, up to the cap, and one past the cap invalidates the entity whole.
#[test]
fn an_invalidation_of_several_keys_joins_with_each_key() {
    let limits = super::Limits {
        others: 1,
        entities: 2,
        keys: 4,
    };
    let several = |ids: &[&str]| TopicMessage {
        origin_id: "peer".into(),
        message_id: format!("m-{}", ids.join(",")),
        body: serde_json::json!({
            "entityName": "E1",
            "primaryKeys": ids.iter().map(|id| serde_json::json!({ "enumId": id })).collect::<Vec<_>>(),
        }),
    };
    let mut queue = super::Queue::default();
    assert_eq!(
        queue.push("entity-cache-invalidate", invalidation("E1", Some("A")), limits),
        super::Queued::Taken
    );
    queue.push("entity-cache-invalidate", several(&["B", "A", "C"]), limits);
    assert_eq!(
        queue.messages[0].1.body["primaryKeys"],
        serde_json::json!([{ "enumId": "A" }, { "enumId": "B" }, { "enumId": "C" }])
    );
    queue.push("entity-cache-invalidate", several(&["D", "E"]), limits);
    let body = &queue.messages[0].1.body;
    assert!(
        body.get("primaryKeys").is_none() && body.get("primaryKey").is_none(),
        "past the cap the entity goes whole: {body}"
    );
    // A first invalidation of several keys is queued as it is.
    let mut queue = super::Queue::default();
    queue.push("entity-cache-invalidate", several(&["A", "B"]), limits);
    assert_eq!(
        queue.messages[0].1.body["primaryKeys"],
        serde_json::json!([{ "enumId": "A" }, { "enumId": "B" }])
    );
    // The body a chunk's deletes make: every key, or past the cap none.
    let pk = ["enumId".to_string()];
    let keys: Vec<Arc<crate::entity::FieldMap>> = ["A", "B", "A"]
        .iter()
        .map(|id| Arc::new(std::iter::once((Arc::from("enumId"), Value::string(*id))).collect()))
        .collect();
    assert_eq!(
        super::keys_body("E1", &pk, &keys, 2),
        serde_json::json!({ "entityName": "E1", "primaryKeys": [{ "enumId": "A" }, { "enumId": "B" }] })
    );
    assert_eq!(
        super::keys_body("E1", &pk, &keys, 1),
        serde_json::json!({ "entityName": "E1" })
    );
}

/// The peer: a facade of its own, whose database the test changes directly, as a shared database is changed by the
/// sending member, so only the invalidations it is sent keep its cache fresh.
struct Remote {
    facade: EntityFacade,
}

impl Remote {
    fn new() -> Self {
        Self {
            facade: crate::testing::open(),
        }
    }

    /// The row's description as a cached find reads it.
    fn cached(&self, id: &str) -> Option<String> {
        self.facade
            .find(ROW)
            .unwrap()
            .eq("enumId", Value::string(id))
            .use_cache(true)
            .one()
            .unwrap()
            .map(|row| row.get("description").and_then(Value::as_str).unwrap_or("").to_string())
    }

    /// Write the row in the database without this facade's cache knowing.
    fn put(&self, id: &str, description: &str) {
        let condition = moqui_db::sql::Condition::equals("enumId", Value::string(id));
        let (insert, update) = self
            .facade
            .with_entity(ROW, |entity, dialect, _| {
                Ok((
                    moqui_db::sql::insert(entity, dialect, &["enumId", "description"])?,
                    moqui_db::sql::update(entity, dialect, &["description"], Some(&condition))?,
                ))
            })
            .unwrap();
        let tx = self.facade.transactions_for(ROW).unwrap();
        let updated =
            crate::entity::exec::execute_tx(&tx, &update.sql, &[Value::string(description), Value::string(id)])
                .unwrap();
        if updated == 0 {
            crate::entity::exec::execute_tx(&tx, &insert, &[Value::string(id), Value::string(description)]).unwrap();
        }
    }

    fn apply(&self, topic: &str, body: serde_json::Value) {
        let message = TopicMessage {
            origin_id: "peer".into(),
            message_id: crate::entity::uuid_v4().unwrap(),
            body,
        };
        super::apply_remote(&self.facade, topic, &message).unwrap();
    }
}

/// HL-017: a joined invalidation applied on a peer evicts each key's cached find, a cached miss of a row then
/// inserted among them, and leaves another entity's alone.
#[test]
fn a_joined_invalidation_keeps_every_key_fresh_on_the_peer() {
    let remote = Remote::new();
    remote.put("J2", "old");
    assert_eq!(remote.cached("J1"), None);
    assert_eq!(remote.cached("J2").as_deref(), Some("old"));
    let mut queue = super::Queue::default();
    for id in ["J1", "J2"] {
        queue.push("entity-cache-invalidate", invalidation(ROW, Some(id)), super::LIMITS);
    }
    let batch = queue.take();
    assert_eq!(batch.len(), 1);
    remote.put("J1", "new");
    remote.put("J2", "new");
    assert_eq!(remote.cached("J1"), None, "stale until the invalidation");
    remote.apply("entity-cache-invalidate", batch[0].1.body.clone());
    assert_eq!(remote.cached("J1").as_deref(), Some("new"));
    assert_eq!(remote.cached("J2").as_deref(), Some("new"));
    // A clear of every entity cache, as a peer that missed invalidations is sent.
    remote.put("J2", "newer");
    assert_eq!(remote.cached("J2").as_deref(), Some("new"));
    remote.apply("entity-cache-invalidate", serde_json::json!({ "clearAll": true }));
    assert_eq!(remote.cached("J2").as_deref(), Some("newer"));
}

/// Applies what it is posted to the remote facade, unless failing or held.
struct Deliver {
    remote: EntityFacade,
    fail: AtomicBool,
    hold: AtomicBool,
    /// Posts waiting on `hold` now: a test waits for the sender to be held ([`Deliver::wait_held`]) before it queues
    /// what must wait behind the held post.
    held: AtomicUsize,
    bodies: Mutex<Vec<serde_json::Value>>,
}

impl Deliver {
    /// Wait until the sender is held in a post.
    fn wait_held(&self) {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while self.held.load(Ordering::SeqCst) == 0 {
            assert!(std::time::Instant::now() < until, "the sender was not held");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Sender for Deliver {
    fn post(&self, _base_url: &str, topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
        if self.hold.load(Ordering::SeqCst) {
            self.held.fetch_add(1, Ordering::SeqCst);
            while self.hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.held.fetch_sub(1, Ordering::SeqCst);
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(Error::new("peer unreachable"));
        }
        let json: serde_json::Value = serde_json::from_slice(payload).unwrap();
        sync::lock(&self.bodies).push(json["body"].clone());
        let message = TopicMessage {
            origin_id: json["origin_id"].as_str().unwrap_or("").to_string(),
            message_id: json["message_id"].as_str().unwrap_or("").to_string(),
            body: json["body"].clone(),
        };
        super::apply_remote(&self.remote, topic, &message)?;
        Ok(super::PostOutcome::Accepted)
    }
}

/// A started member over `facade` with one live peer, `remote`, posted to through a [`Deliver`].
fn deliver_to(
    ctx: &crate::context::ExecutionContext,
    facade: &EntityFacade,
    remote: &Remote,
    peer_live: bool,
) -> Arc<Deliver> {
    let fingerprints = super::configured_fingerprints().unwrap();
    let deliver = Arc::new(Deliver {
        remote: remote.facade.clone(),
        fail: AtomicBool::new(false),
        hold: AtomicBool::new(false),
        held: AtomicUsize::new(0),
        bodies: Mutex::new(Vec::new()),
    });
    super::install_sender(ctx.factory(), Arc::clone(&deliver) as Arc<dyn Sender>);
    super::start(ctx.factory()).unwrap();
    let heartbeat = if peer_live {
        now_value()
    } else {
        stamp_value(now_millis() - 4 * 60 * 1000)
    };
    put_member(
        facade,
        "inst-remote",
        PEER,
        heartbeat,
        &fingerprints.session,
        &fingerprints.cert,
    );
    deliver
}

const PEER: &str = "https://remote.example:8443";

/// A write here, with the same change made to the peer's database.
fn write_both(facade: &EntityFacade, remote: &Remote, id: &str, description: &str) {
    remote.put(id, description);
    let mut value = facade.make_value(ROW).unwrap();
    value.set("enumId", Value::string(id));
    value.set("description", Value::string(description));
    value.create_or_update(facade).unwrap();
}

/// The backoff of a peer whose posts failed is over, as it is after `PEER_BACKOFF`.
fn end_backoff(ctx: &crate::context::ExecutionContext) {
    super::lock(&super::ClusterState::of(ctx.factory()).peers)
        .down_until
        .clear();
}

/// HL-017: two rows written in one transaction while a batch is on its way are both fresh on the peer, a cached miss
/// among them; a write of an entity no member caches is not posted.
#[test]
fn two_rows_changed_in_one_batch_are_both_fresh_on_the_peer() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-cover");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let remote = Remote::new();
    let deliver = deliver_to(&ctx, &facade, &remote, true);
    write_both(&facade, &remote, "C2", "old");
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("C1"), None);
    assert_eq!(remote.cached("C2").as_deref(), Some("old"));
    // The sender is held on another write, so the two below wait together: once it is in that write's post, else it
    // may take that write and the two below as one batch.
    deliver.hold.store(true, Ordering::SeqCst);
    write_both(&facade, &remote, "C0", "first");
    deliver.wait_held();
    facade.begin(ROW, None).unwrap();
    write_both(&facade, &remote, "C1", "new");
    write_both(&facade, &remote, "C2", "new");
    facade.commit(ROW).unwrap();
    deliver.hold.store(false, Ordering::SeqCst);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("C1").as_deref(), Some("new"));
    assert_eq!(remote.cached("C2").as_deref(), Some("new"));
    let bodies = sync::lock(&deliver.bodies).clone();
    assert!(
        bodies
            .iter()
            .any(|body| body["primaryKeys"] == serde_json::json!([{ "enumId": "C1" }, { "enumId": "C2" }])),
        "{bodies:?}"
    );
    // `Visitor` is `cache="never"` and in no cacheable view: its writes are not posted.
    let before = bodies.len();
    let mut visitor = facade.make_value("moqui.server.Visitor").unwrap();
    visitor.set("visitorId", Value::string("NEVER-V1"));
    visitor.create(&facade).unwrap();
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(sync::lock(&deliver.bodies).len(), before);
}

/// HL-018: a peer whose posts failed every try is sent a clear of every entity cache once it answers again, by the
/// heartbeat, with no other write.
#[test]
fn a_peer_that_missed_invalidations_on_failed_posts_is_cleared_without_another_write() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-gap-retry");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let remote = Remote::new();
    let deliver = deliver_to(&ctx, &facade, &remote, true);
    assert_eq!(remote.cached("R1"), None);
    deliver.fail.store(true, Ordering::SeqCst);
    write_both(&facade, &remote, "R1", "lost");
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("R1"), None, "the invalidation was lost");
    deliver.fail.store(false, Ordering::SeqCst);
    end_backoff(&ctx);
    super::heartbeat(ctx.factory());
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("R1").as_deref(), Some("lost"));
    assert!(super::lock(&super::ClusterState::of(ctx.factory()).peers)
        .dirty
        .is_empty());
}

/// A message of `topic` with `body`, from this member.
fn topic_message(body: serde_json::Value) -> TopicMessage {
    TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: crate::entity::uuid_v4().unwrap(),
        body,
    }
}

/// Whether the peer was sent a clear of every entity cache.
fn sent_clear_all(deliver: &Deliver) -> bool {
    sync::lock(&deliver.bodies)
        .iter()
        .any(|body| body["clearAll"] == serde_json::json!(true))
}

/// HL-018: a failed post of another topic (a session end) marks the peer as well as one of an invalidation: once it
/// answers it gets a clear of every entity cache (which retires the sessions whose end it missed), with no write.
#[test]
fn a_peer_that_missed_another_topic_on_failed_posts_is_sent_its_clear() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-gap-topic");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let remote = Remote::new();
    let deliver = deliver_to(&ctx, &facade, &remote, true);
    deliver.fail.store(true, Ordering::SeqCst);
    let ended = topic_message(serde_json::json!({ "sessionIds": ["S-LOST"] }));
    super::publish(&facade, notify::SESSION_END, &ended).unwrap();
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(
        super::lock(&super::ClusterState::of(ctx.factory()).peers)
            .dirty
            .contains_key(PEER),
        "the lost session end marks the peer"
    );
    deliver.fail.store(false, Ordering::SeqCst);
    end_backoff(&ctx);
    super::heartbeat(ctx.factory());
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(sent_clear_all(&deliver));
    assert!(super::lock(&super::ClusterState::of(ctx.factory()).peers)
        .dirty
        .is_empty());
}

/// HL-018: a message of another topic dropped from a full queue reaches no peer, so every peer is marked and gets a
/// clear of every entity cache ahead of its next batch.
#[test]
fn a_message_dropped_from_a_full_queue_marks_every_peer() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-gap-drop");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let remote = Remote::new();
    let deliver = deliver_to(&ctx, &facade, &remote, true);
    // the sender is held on the first, having read its peers, while the queue fills
    deliver.hold.store(true, Ordering::SeqCst);
    let state = super::ClusterState::of(ctx.factory());
    super::publish(
        &facade,
        notify::NOTIFICATION_MESSAGE,
        &topic_message(serde_json::json!({})),
    )
    .unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while super::lock(&state.peers).urls.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    for n in 0..=super::OUTBOX_LIMIT {
        super::publish(
            &facade,
            notify::NOTIFICATION_MESSAGE,
            &topic_message(serde_json::json!({ "n": n })),
        )
        .unwrap();
    }
    // the peer has its own queue, which the sender thread fills
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while state.dropped.load(Ordering::Relaxed) == 0 {
        assert!(std::time::Instant::now() < until, "one too many was not dropped");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        super::lock(&state.peers).dirty.contains_key(PEER),
        "a dropped message marks the peer"
    );
    deliver.hold.store(false, Ordering::SeqCst);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(30)));
    assert!(sent_clear_all(&deliver));
    assert!(super::lock(&state.peers).dirty.is_empty());
}

/// Holds each post to `slow` as long as `hold` says, and keeps what each peer took.
struct Hanging {
    hold: AtomicBool,
    held: AtomicUsize,
    heard: Mutex<Vec<(String, serde_json::Value)>>,
}

const SLOW: &str = "https://slow.example:8444";
const QUICK: &str = "https://quick.example:8444";

impl Sender for Hanging {
    fn post(&self, base_url: &str, _topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
        if base_url == SLOW && self.hold.load(Ordering::SeqCst) {
            self.held.fetch_add(1, Ordering::SeqCst);
            while self.hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let body = serde_json::from_slice::<serde_json::Value>(payload).unwrap()["body"].clone();
        sync::lock(&self.heard).push((base_url.to_string(), body));
        Ok(super::PostOutcome::Accepted)
    }
}

/// A started member with two peers, one of which hangs in its first post.
fn beside_one_that_hangs(id: &str, body: impl FnOnce(&crate::context::ExecutionContext, &EntityFacade, &Hanging)) {
    let _lock = lock();
    let _clean = Clean;
    preset(id);
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let sender = Arc::new(Hanging {
        hold: AtomicBool::new(true),
        held: AtomicUsize::new(0),
        heard: Mutex::default(),
    });
    super::install_sender(ctx.factory(), Arc::clone(&sender) as Arc<dyn Sender>);
    for (id, url) in [("inst-slow", SLOW), ("inst-quick", QUICK)] {
        put_member(&facade, id, url, now_value(), &fingerprints.session, &fingerprints.cert);
    }
    super::start(ctx.factory()).unwrap();
    body(&ctx, &facade, &sender);
    sender.hold.store(false, Ordering::SeqCst);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(20)));
}

impl Hanging {
    fn numbers(&self, base: &str) -> Vec<u64> {
        let heard = sync::lock(&self.heard);
        let of_it = heard.iter().filter(|(of, _)| of == base);
        of_it.filter_map(|(_, body)| body["n"].as_u64()).collect()
    }

    fn wait(&self, what: &str, is_so: impl Fn(&Self) -> bool) {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !is_so(self) {
            assert!(std::time::Instant::now() < until, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// A member that hangs holds up no other: what is told to all, and what is sent to one alone, reach the others at once. It gets what
/// waited for it in order when it goes on.
#[test]
fn a_member_that_hangs_holds_up_no_other() {
    beside_one_that_hangs("inst-hang", |ctx, facade, sender| {
        let tell = |n: u64| {
            let message = topic_message(serde_json::json!({ "n": n }));
            super::publish(facade, notify::NOTIFICATION_MESSAGE, &message).unwrap();
        };
        tell(1);
        sender.wait("the slow one is not posted to", |sender| {
            sender.held.load(Ordering::SeqCst) == 1
        });
        (2..=20).for_each(tell);
        let all: Vec<u64> = (1..=20).collect();
        sender.wait("the quick one waits for the slow one", |sender| {
            sender.numbers(QUICK) == all
        });
        assert!(sender.numbers(SLOW).is_empty());

        for (n, member) in [(21, "inst-slow"), (22, "inst-quick")] {
            let message = topic_message(serde_json::json!({ "target": member, "n": n }));
            super::send_to(facade, member, notify::RTC_SIGNAL, &message).unwrap();
        }
        sender.wait("so for one member alone", |sender| sender.numbers(QUICK).contains(&22));

        sender.hold.store(false, Ordering::SeqCst);
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        let heard: Vec<u64> = sender.numbers(SLOW).into_iter().filter(|n| *n <= 20).collect();
        assert_eq!(heard, all);
    });
}

/// What waits for a member that hangs has a limit in bytes. Past it messages are dropped and counted, and the member is told first
/// that it missed some; the others miss nothing.
#[test]
fn a_member_that_takes_nothing_in_is_told_that_it_missed_some() {
    beside_one_that_hangs("inst-behind", |ctx, facade, sender| {
        let text = "x".repeat(200 * 1024);
        let tell = |n: u64| {
            let message = topic_message(serde_json::json!({ "n": n, "text": text }));
            super::publish(facade, notify::NOTIFICATION_MESSAGE, &message).unwrap();
        };
        tell(1);
        sender.wait("the slow one is not posted to", |sender| {
            sender.held.load(Ordering::SeqCst) == 1
        });
        // one after the other, as the quick one has the same limit
        for n in 2..=8 {
            tell(n);
            sender.wait("the quick one waits for the slow one", |sender| {
                sender.numbers(QUICK).last() == Some(&n)
            });
        }
        let state = super::ClusterState::of(ctx.factory());
        sender.wait("nothing is dropped", |_| state.dropped.load(Ordering::Relaxed) == 2);
        sender.hold.store(false, Ordering::SeqCst);
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(10)));
        assert_eq!(sender.numbers(SLOW), [1, 2, 3, 4, 5, 6]);
        let heard = sync::lock(&sender.heard);
        let mut of_slow = heard.iter().filter(|(of, _)| of == SLOW).map(|(_, body)| body);
        assert_eq!(of_slow.next().unwrap()["n"], 1, "it was on its way");
        assert_eq!(of_slow.next().unwrap()["clearAll"], true);
        assert!(heard.iter().all(|(of, body)| of == SLOW || body["clearAll"].is_null()));
        drop(heard);
        assert!(super::lock(&state.peers).dirty.is_empty());
    });
}

/// What is sent to one member alone has a limit in bytes too, and one message may always wait.
#[test]
fn what_waits_for_one_member_alone_has_a_limit_in_bytes() {
    beside_one_that_hangs("inst-alone", |_, facade, sender| {
        let tell = |member: &str, size: usize| {
            let message = topic_message(serde_json::json!({ "target": member, "n": 1, "text": "x".repeat(size) }));
            super::send_to(facade, member, notify::RTC_SIGNAL, &message)
        };
        tell("inst-slow", 10).unwrap();
        sender.wait("the slow one is not posted to", |sender| {
            sender.held.load(Ordering::SeqCst) == 1
        });
        tell("inst-slow", 2 * super::PEER_BYTES).unwrap();
        assert_eq!(tell("inst-slow", 10).unwrap_err().message(), "overloaded");
        tell("inst-quick", 10).unwrap();
        sender.wait("the quick one waits for the slow one", |sender| {
            sender.numbers(QUICK).len() == 1
        });
    });
}

/// Panics in its first post, and then sends as [`Recording`] does.
struct Panics {
    then: Arc<Recording>,
    has: AtomicBool,
}

impl Sender for Panics {
    fn post(&self, base_url: &str, topic: &str, payload: &[u8]) -> Result<super::PostOutcome, Error> {
        assert!(self.has.swap(true, Ordering::SeqCst), "the first post panics");
        self.then.post(base_url, topic, payload)
    }
}

/// A member that lost a batch by a post that panicked, or a message that could not be made, clears its caches.
#[test]
fn a_member_is_told_of_what_no_post_brought_it() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-panic");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    put_member(
        &facade,
        "inst-panic-peer",
        QUICK,
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::start(ctx.factory()).unwrap();
    let state = super::ClusterState::of(ctx.factory());
    let topics = || {
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        let calls = std::mem::take(&mut *sync::lock(&recording.calls));
        calls.into_iter().map(|call| call.topic).collect::<Vec<_>>()
    };
    let panics = Panics {
        then: Arc::clone(&recording),
        has: AtomicBool::new(false),
    };
    super::install_sender(ctx.factory(), Arc::new(panics));
    let message = topic_message(serde_json::json!({}));
    super::publish(&facade, notify::NOTIFICATION_MESSAGE, &message).unwrap();
    assert!(topics().is_empty());
    super::heartbeat(ctx.factory());
    assert_eq!(topics(), [notify::ENTITY_CACHE_INVALIDATE]);

    // too long, which nothing that waits is
    let mut waiting = super::Outgoing::default();
    let long = topic_message(serde_json::json!({ "text": "x".repeat(super::MAX_CLUSTER_BODY) }));
    for message in [long, topic_message(serde_json::json!({}))] {
        assert!(waiting.push(notify::NOTIFICATION_MESSAGE, &Arc::new(message), 1));
    }
    super::post_to_peer(&state, QUICK, waiting);
    assert_eq!(
        topics(),
        [notify::ENTITY_CACHE_INVALIDATE, notify::NOTIFICATION_MESSAGE]
    );
    assert!(super::lock(&state.peers).dirty.is_empty());
}

/// A member whose process stood still for some seconds takes it that it missed what the others said: one that was stopped meanwhile
/// took that with it.
#[test]
fn a_member_that_stood_still_clears_its_caches() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-still");
    let remote = Remote::new();
    let ctx = ExecutionContextFactory::test_context_with("", crate::service::ServicePools::inline());
    ctx.factory().set_entity(remote.facade.clone());
    install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    let state = super::ClusterState::of(ctx.factory());
    remote.put("S1", "old");
    assert_eq!(remote.cached("S1").as_deref(), Some("old"));
    remote.put("S1", "new");
    let after = |in_cluster: bool, seconds: u64| {
        super::membership::after_sleep(&state, in_cluster, Duration::from_secs(seconds));
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        remote.cached("S1").unwrap()
    };
    assert_eq!(after(true, 1), "old", "a moment");
    assert_eq!(after(false, 60), "old", "nobody has anything to say to it");
    assert_eq!(after(true, 5), "new");
}

/// The sealed keys of rows go to no member that is reached over the database, also when that came after the message was made: it is
/// told that it missed something.
#[test]
fn sealed_keys_go_to_no_member_that_is_reached_over_the_database() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-salt");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    for (id, url) in [("inst-salt-tls", QUICK), ("inst-salt-notify", super::NOTIFY_BASE_URL)] {
        put_member(&facade, id, url, now_value(), &fingerprints.session, &fingerprints.cert);
    }
    super::start(ctx.factory()).unwrap();
    let sent = |salt: Option<&str>| {
        let message = topic_message(serde_json::json!({ "from": "inst-salt", "changes": [], "salt": salt }));
        super::publish(&facade, notify::ENTITY_WATCH, &message).unwrap();
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        let calls = std::mem::take(&mut *sync::lock(&recording.calls));
        let of = |base: &str| {
            let of_it = calls.iter().filter(|call| call.base == base);
            of_it.map(|call| call.topic.clone()).collect::<Vec<_>>()
        };
        (of(QUICK), of(super::NOTIFY_BASE_URL))
    };
    let watch = || vec![notify::ENTITY_WATCH.to_string()];
    let clear = vec![notify::ENTITY_CACHE_INVALIDATE.to_string()];
    assert_eq!(sent(None), (watch(), watch()));
    assert_eq!(sent(Some("c2FsdA")), (watch(), clear));
    assert_eq!(
        super::ClusterState::of(ctx.factory()).dropped.load(Ordering::Relaxed),
        1
    );
}

/// HL-018: a write while the peer is in its backoff is not posted to it; the peer gets its clear when the backoff ends.
#[test]
fn a_write_during_a_peers_backoff_is_recovered_without_another_write() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-gap-backoff");
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let remote = Remote::new();
    let deliver = deliver_to(&ctx, &facade, &remote, true);
    write_both(&facade, &remote, "B0", "seen");
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("B1"), None);
    super::mark_peer_down(&super::ClusterState::of(ctx.factory()), PEER);
    let posted = sync::lock(&deliver.bodies).len();
    write_both(&facade, &remote, "B1", "skipped");
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(
        sync::lock(&deliver.bodies).len(),
        posted,
        "nothing is posted to a peer in backoff"
    );
    super::heartbeat(ctx.factory());
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("B1"), None, "still in backoff");
    end_backoff(&ctx);
    super::heartbeat(ctx.factory());
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("B1").as_deref(), Some("skipped"));
}

/// HL-018: a peer out of the live set misses what is written meanwhile; when it is back, the heartbeat that finds it
/// sends it a clear of every entity cache.
#[test]
fn a_peer_back_in_the_live_set_is_cleared_without_another_write() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-gap-member");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let remote = Remote::new();
    let deliver = deliver_to(&ctx, &facade, &remote, false);
    assert_eq!(remote.cached("M1"), None);
    write_both(&facade, &remote, "M1", "while out");
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(sync::lock(&deliver.bodies).is_empty(), "a stale peer is not posted to");
    put_member(
        &facade,
        "inst-remote",
        PEER,
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::heartbeat(ctx.factory());
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert_eq!(remote.cached("M1").as_deref(), Some("while out"));
}

/// A read that found no peer is trusted only briefly: a member that joins after it gets the next write here, with a
/// clear of every entity cache first as a newly seen peer, without waiting for the heartbeat.
#[test]
fn a_peer_that_joins_after_an_empty_read_gets_the_next_write() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-alone");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    write_row(&facade, "ALONE-1", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(sync::lock(&recording.calls).is_empty(), "no peer yet");
    put_member(
        &facade,
        "inst-joined",
        "https://joined.example:8443",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    std::thread::sleep(Duration::from_millis(super::EMPTY_PEERS_TRUSTED_MS as u64 + 50));
    write_row(&facade, "ALONE-2", true);
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let bodies: Vec<serde_json::Value> = sync::lock(&recording.calls)
        .iter()
        .map(|call| serde_json::from_slice::<serde_json::Value>(&call.payload).unwrap()["body"].clone())
        .collect();
    assert_eq!(
        bodies.first(),
        Some(&serde_json::json!({ "clearAll": true })),
        "{bodies:?}"
    );
    assert!(
        bodies.iter().any(|body| body["primaryKey"]["enumId"] == "ALONE-2"),
        "{bodies:?}"
    );
}

/// A live member with another SSH host key is named; one with none, a stale one, this member and a member with the
/// same key are not; nothing is named while this member has no SSH server.
#[test]
fn a_live_member_with_another_ssh_host_key_is_named() {
    let member = |id: &str, heartbeat: Option<i64>, ssh_fp: &str| super::LoadedMember {
        instance_id: id.to_string(),
        base_url: String::new(),
        heartbeat,
        session_fp: String::new(),
        cert_fp: String::new(),
        ssh_fp: ssh_fp.to_string(),
        version: String::new(),
        edge_link_url: String::new(),
        edge_member_key: String::new(),
        mail_addresses: String::new(),
        lan_pin: String::new(),
    };
    let members = [
        member("self", Some(1_000), "SHA256:a"),
        member("same", Some(1_000), "SHA256:a"),
        member("other", Some(1_000), "SHA256:b"),
        member("none", Some(1_000), ""),
        member("stale", Some(1), "SHA256:c"),
    ];
    assert_eq!(
        super::ssh_key_differs(&members, "self", "SHA256:a", 1_100, 500),
        ["other"]
    );
    assert!(super::ssh_key_differs(&members, "self", "", 1_100, 500).is_empty());
}

/// A row with another session key or cluster certificate gets no cluster message (SEC-CLU-04).
#[test]
fn messages_go_only_to_a_row_of_this_members_material() {
    let row = |session_fp: &str, cert_fp: &str| super::LoadedMember {
        instance_id: "peer".to_string(),
        base_url: "ssh://198.51.100.9:22".to_string(),
        heartbeat: Some(1_000),
        session_fp: session_fp.to_string(),
        cert_fp: cert_fp.to_string(),
        ssh_fp: String::new(),
        version: String::new(),
        edge_link_url: String::new(),
        edge_member_key: String::new(),
        mail_addresses: String::new(),
        lan_pin: String::new(),
    };
    let own = super::Member {
        instance_id: "self".to_string(),
        base_url: String::new(),
        heartbeat: Value::Null,
        session_fp: "S".to_string(),
        cert_fp: "C".to_string(),
        ssh_fp: String::new(),
        version: String::new(),
        edge_link_url: String::new(),
        edge_member_key: String::new(),
        mail_addresses: String::new(),
        lan_pin: None,
    };
    assert!(super::same_material(&row("S", "C"), Some(&own)));
    assert!(!super::same_material(&row("S", "other"), Some(&own)));
    assert!(!super::same_material(&row("other", "C"), Some(&own)));
    assert!(!super::same_material(&row("", ""), Some(&own)));
    assert!(super::same_material(&row("", ""), None), "before this member started");
}

/// SEC-CLU-89: a heartbeat is live within a window before the database's now, and not more than a window after it, so a
/// row with a heartbeat set in the future is not a member for ever.
#[test]
fn a_heartbeat_in_the_future_is_not_live() {
    let (now, window) = (1_000_000, 180_000);
    assert!(super::is_live(Some(now), now, window));
    assert!(super::is_live(Some(now - window), now, window));
    assert!(!super::is_live(Some(now - window - 1), now, window));
    assert!(super::is_live(Some(now + 1_000), now, window), "a clock a little ahead");
    assert!(!super::is_live(Some(now + window + 1), now, window));
    assert!(!super::is_live(Some(i64::MAX), now, window));
    assert!(!super::is_live(None, now, window));
}

/// A cluster is detected from a read that finds a live peer until one that finds no other member's row left
/// (plans/archive/Runtime-Config.md §3.5): rows whose heartbeats fell behind keep it as it was, so the cluster port does not
/// close under a peer that is late, nor open for rows of members long gone. A read that began before the last one
/// applied is dropped.
#[test]
fn a_cluster_lasts_from_the_first_live_peer_until_no_row_is_left() {
    use super::membership::{cluster_after, newest, set_cluster};
    for was in [false, true] {
        assert!(cluster_after(was, true, true), "a live peer makes one");
        assert!(!cluster_after(was, false, false), "no row left ends it");
        assert_eq!(cluster_after(was, false, true), was, "rows behind keep it as it was");
    }
    let mut peers = super::PeerCache::default();
    assert_eq!(set_cluster(&mut peers, false, true), None, "stale rows alone make none");
    assert_eq!(set_cluster(&mut peers, true, true), Some(true));
    assert_eq!(set_cluster(&mut peers, true, true), None, "told once");
    assert_eq!(set_cluster(&mut peers, false, true), None);
    assert_eq!(set_cluster(&mut peers, false, false), Some(false));
    assert_eq!(set_cluster(&mut peers, false, false), None);
    // reads 1 and 2 begin; 2 is applied first, so 1, older, is dropped
    assert!(newest(&mut peers, 2));
    assert!(!newest(&mut peers, 1), "an older read applied last is dropped");
    assert!(!newest(&mut peers, 2));
    assert!(newest(&mut peers, 3));
}

/// The heartbeat thread wakes for a short check every `lone-check-seconds`, or for the heartbeat when that is sooner.
/// The setting is whole seconds, 1 or more, and empty is 15.
#[test]
fn the_heartbeat_thread_wakes_for_a_short_check_at_its_own_interval() {
    use super::membership::{lone_check_seconds, next_wake};
    let (minute, second) = (Duration::from_secs(60), Duration::from_secs(1));
    assert_eq!(next_wake(minute, Duration::from_secs(15)), Duration::from_secs(15));
    assert_eq!(next_wake(second, Duration::from_secs(15)), second);
    assert_eq!(lone_check_seconds(""), Ok(Duration::from_secs(15)));
    assert_eq!(lone_check_seconds(" 1 "), Ok(second));
    for refused in ["0", "-1", "1.5", "soon"] {
        let err = lone_check_seconds(refused).unwrap_err();
        assert!(err.contains("cluster-member@lone-check-seconds"), "{err}");
    }
}

/// A short check reads the member table only while this member is alone under `auto` (here `on`, so it reads nothing for
/// a second member), and sends a peer that is owed a clear of every entity cache its clear whatever the mode, with no
/// write to carry it.
#[test]
fn a_short_check_sends_an_owed_clear_and_reads_the_table_only_alone_under_auto() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-short");
    let fingerprints = super::configured_fingerprints().unwrap();
    let ctx =
        ExecutionContextFactory::test_context_with_conf(r#"<moqui-conf><cluster-member listen="on"/></moqui-conf>"#);
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    put_member(
        &facade,
        "inst-short-peer",
        "https://short.example:8444",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::membership::short_check(ctx.factory());
    assert!(
        !super::cluster_detected(ctx.factory()),
        "under on no read for a second member"
    );
    super::heartbeat(ctx.factory());
    assert!(
        super::cluster_detected(ctx.factory()),
        "the heartbeat reads it in every mode"
    );
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    assert!(sync::lock(&recording.calls).is_empty(), "nothing owed, nothing sent");
    // a post to it failed: it is owed a clear, which the next short check sends
    let state = super::ClusterState::of(ctx.factory());
    sync::lock(&state.peers).mark_dirty("https://short.example:8444");
    super::membership::short_check(ctx.factory());
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let calls = sync::lock(&recording.calls);
    let bodies: Vec<serde_json::Value> = calls
        .iter()
        .map(|call| serde_json::from_slice::<serde_json::Value>(&call.payload).unwrap()["body"].clone())
        .collect();
    assert_eq!(bodies, [serde_json::json!({ "clearAll": true })]);
    assert_eq!(calls[0].base, "https://short.example:8444");
}

/// A row with this member's own base URL is not a peer (a previous run of it under another id), except the one NOTIFY
/// address every notify member shares.
#[test]
fn a_row_with_this_members_own_address_is_not_a_peer() {
    use super::membership::is_own_address;
    assert!(is_own_address("https://10.0.0.1:8444", "https://10.0.0.1:8444"));
    assert!(!is_own_address("https://10.0.0.2:8444", "https://10.0.0.1:8444"));
    assert!(!is_own_address("pg-notify:", "pg-notify:"));
    assert!(
        !is_own_address("https://10.0.0.1:8444", ""),
        "before this member has a base URL"
    );
}

/// The membership hook is told when a read of the member table changes whether this member is in a cluster, and only
/// then: not at a start alone, once when a live peer appears, not while its row is behind, once when its row is gone. A
/// live row with this member's own base URL makes none. Joining a cluster clears this member's own caches, since a
/// write the other member made meanwhile could not be told to it.
#[test]
fn the_membership_hook_is_told_of_each_change_only() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-membership");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let told = Arc::new(Mutex::new(Vec::new()));
    {
        let told = Arc::clone(&told);
        super::on_membership(ctx.factory(), Arc::new(move |cluster| sync::lock(&told).push(cluster)));
    }
    let taken = || std::mem::take(&mut *sync::lock(&told));
    super::start(ctx.factory()).unwrap();
    assert!(!super::cluster_detected(ctx.factory()));
    assert_eq!(taken(), Vec::<bool>::new(), "alone at the start");
    let row = |id: &str, base_url: &str, heartbeat: Value| {
        put_member(
            &facade,
            id,
            base_url,
            heartbeat,
            &fingerprints.session,
            &fingerprints.cert,
        );
    };
    // a previous run of this member, under another id, at its own address: not a peer
    row("inst-membership-before", "https://127.0.0.1:8444", now_value());
    super::heartbeat(ctx.factory());
    assert!(
        !super::cluster_detected(ctx.factory()),
        "this member's own address is no peer"
    );
    delete_member_row(&facade, "inst-membership-before");
    // what this member cached while alone, changed meanwhile without its knowing
    let local = Remote { facade: facade.clone() };
    local.put("MEMBERSHIP-1", "old");
    assert_eq!(local.cached("MEMBERSHIP-1").as_deref(), Some("old"));
    local.put("MEMBERSHIP-1", "new");
    assert_eq!(local.cached("MEMBERSHIP-1").as_deref(), Some("old"), "cached");
    let peer = |heartbeat: Value| row("inst-membership-peer", "https://peer.example:8444", heartbeat);
    peer(now_value());
    super::heartbeat(ctx.factory());
    assert!(super::cluster_detected(ctx.factory()));
    assert_eq!(taken(), [true]);
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while local.cached("MEMBERSHIP-1").as_deref() != Some("new") {
        assert!(
            std::time::Instant::now() < until,
            "joining cleared this member's caches"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    super::membership::short_check(ctx.factory());
    super::heartbeat(ctx.factory());
    assert_eq!(taken(), Vec::<bool>::new(), "no change, nothing told");
    // its heartbeat falls behind, its row is still there
    peer(stamp_value(now_millis() - 4 * 60 * 1000));
    super::heartbeat(ctx.factory());
    assert!(super::cluster_detected(ctx.factory()));
    assert_eq!(taken(), Vec::<bool>::new());
    delete_member_row(&facade, "inst-membership-peer");
    super::heartbeat(ctx.factory());
    assert!(!super::cluster_detected(ctx.factory()));
    assert_eq!(taken(), [false]);
    // a member that starts with a live peer is in a cluster from its start, which is told too
    peer(now_value());
    super::start(ctx.factory()).unwrap();
    assert!(super::cluster_detected(ctx.factory()));
    assert_eq!(taken(), [true]);
}

/// A peer whose posts failed is skipped for the backoff a test sets in place of five seconds, then posted to again.
#[test]
fn a_test_sets_the_backoff_of_a_peer_whose_posts_failed() {
    let _lock = lock();
    let _clean = Clean;
    preset("inst-backoff");
    let (ctx, _facade) = open_facade();
    let state = super::ClusterState::of(ctx.factory());
    super::mark_peer_down(&state, "https://down.example:8444");
    assert!(
        super::peer_down(&state, "https://down.example:8444"),
        "five seconds by default"
    );
    super::set_peer_backoff(ctx.factory(), Duration::from_millis(50));
    super::mark_peer_down(&state, "https://down.example:8444");
    assert!(super::peer_down(&state, "https://down.example:8444"));
    std::thread::sleep(Duration::from_millis(80));
    assert!(!super::peer_down(&state, "https://down.example:8444"));
}

/// Entity Watch: every member hashes a record to the same key, though the secret the key is made of can be read only once
/// the member has its database, as a stored secret is.
#[test]
fn members_hash_a_record_to_one_key() {
    let _lock = lock();
    let _clean = Clean;
    let key_of = |instance: &str, cookie_key: &str| {
        let (ctx, facade) = open_facade();
        preset(instance);
        env::set_property(
            "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
            cookie_key,
        );
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        super::start(ctx.factory()).unwrap();
        let mut values = crate::entity::FieldMap::new();
        values.insert("printJobId".into(), Value::string("W1"));
        crate::entity::watch::record_key(&facade, "moqui.basic.print.PrintJob", &values)
            .unwrap()
            .expect("a watched record")
    };
    let [one, other] = [
        "b25lIGNsdXN0ZXIncyBzZXNzaW9uIGNvb2tpZSBrZXk=",
        "YW5vdGhlciBjbHVzdGVyJ3Mgc2Vzc2lvbiBrZXkuLi4=",
    ];
    let first = key_of("inst-watch-one", one);
    assert_eq!(key_of("inst-watch-two", one), first);
    assert_ne!(key_of("inst-watch-three", other), first);
}

/// Entity Watch: a member says what the lists of its pages go by, and one that hears it sends with each row that it writes the
/// hashes of that, and the row's key, sealed, where a filter goes by more: over TLS and SSH, and not where a message may be stored.
#[test]
fn members_tell_each_other_what_their_lists_go_by() {
    use crate::watch;
    const JOB: &str = "moqui.basic.print.PrintJob";
    let _lock = lock();
    let _clean = Clean;
    preset("inst-lists");
    env::set_property(
        "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
        "b25lIGNsdXN0ZXIncyBzZXNzaW9uIGNvb2tpZSBrZXk=",
    );
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    let peer = |address: &str| {
        put_member(
            &facade,
            "inst-lists-peer",
            address,
            now_value(),
            &fingerprints.session,
            &fingerprints.cert,
        );
        super::heartbeat(ctx.factory());
    };
    peer("https://lists-peer.example:8444/");
    let turn = || {
        watch::cluster::turn(ctx.factory());
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        let sent = std::mem::take(&mut *sync::lock(&recording.calls));
        let of_watch = sent.iter().filter(|call| call.topic == notify::ENTITY_WATCH);
        of_watch
            .map(|call| serde_json::from_slice::<serde_json::Value>(&call.payload).unwrap()["body"].clone())
            .collect::<Vec<_>>()
    };
    let hear = |body: serde_json::Value| {
        let message = TopicMessage {
            origin_id: "inst-lists-peer-origin".to_string(),
            message_id: crate::entity::uuid_v4().unwrap(),
            body,
        };
        super::apply_remote(&facade, notify::ENTITY_WATCH, &message).unwrap();
    };
    let write = |id: &str, name: &str| {
        let mut job = facade.make_value(JOB).unwrap();
        job.set("printJobId", Value::string(id));
        job.set("jobName", Value::string(name));
        job.create(&facade).unwrap();
        turn()
    };
    turn();
    hear(serde_json::json!({ "from": "inst-lists-peer", "tabs": true, "lists": [[JOB, ["jobName"], [], false]] }));
    turn();
    let told = write("J1", "one");
    let of = &told[0]["changes"][0];
    let rows = &of["rows"][0];
    assert_eq!(rows["entity"], JOB);
    assert_eq!(
        (&rows["fields"], &rows["written"]),
        (&serde_json::json!(["jobName"]), &serde_json::Value::Null)
    );
    let row = rows["rows"][0].as_array().unwrap();
    let hash = row[2][0].as_u64().unwrap();
    assert_eq!(
        (row.len(), &row[0], &row[1], &row[3]),
        (4, &of["keys"][0], &serde_json::json!(1), &serde_json::json!([]))
    );
    assert_eq!(
        write("J2", "one")[0]["changes"][0]["rows"][0]["rows"][0][2][0].as_u64(),
        Some(hash)
    );
    assert_ne!(
        write("J3", "two")[0]["changes"][0]["rows"][0]["rows"][0][2][0].as_u64(),
        Some(hash)
    );

    // a filter that hashes do not decide: the key goes along, unless a member is reached over the database
    hear(serde_json::json!({ "from": "inst-lists-peer", "tabs": true, "lists": [[JOB, ["jobName"], [], true]] }));
    let key_of = |told: Vec<serde_json::Value>| told[0]["changes"][0]["rows"][0]["rows"][0].get(4).cloned();
    let sent = key_of(write("J4-secret", "one")).expect("over TLS");
    assert!(!sent.as_str().unwrap().contains("J4"));
    peer("ssh://lists-peer.example:2222");
    assert!(key_of(write("J5", "one")).is_some());
    peer("pg-notify:");
    assert_eq!(key_of(write("J6", "one")), None);

    // what is sent is read as it was meant
    let before = facade.watches().stats().of_lists;
    hear(told[0].clone());
    assert_eq!(facade.watches().stats().of_lists, before, "no page here has a list");
}

/// Entity Watch: the lists of a page stay with the member that rendered it. That says to the one with the tab's socket only that the
/// part is to look, and hears when the page has moved on; what a member says of a part that it did not render is refused; and
/// when it was started again its parts are to be read again.
#[test]
fn a_member_says_of_a_part_that_it_rendered_that_it_is_to_look() {
    use crate::watch::{self, read, Credential, Live, Part, TabKey};
    const JOB: &str = "moqui.basic.print.PrintJob";
    let _lock = lock();
    let _clean = Clean;
    preset("inst-away");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let create = |name: &str, fields: &[(&str, &str)]| {
        let _authz = ctx.disable_authz();
        let mut row = facade.make_value(name).unwrap();
        for (field, value) in fields {
            row.set(*field, Value::string(*value));
        }
        row.create(&facade).unwrap();
    };
    // anybody may see the jobs
    create("moqui.security.ArtifactGroup", &[("artifactGroupId", "JOBS")]);
    let of_jobs = [
        ("artifactGroupId", "JOBS"),
        ("artifactName", JOB),
        ("artifactTypeEnumId", "AT_ENTITY"),
    ];
    create("moqui.security.ArtifactGroupMember", &of_jobs);
    let of_all = [
        ("artifactAuthzId", "JOBS_ALL"),
        ("userGroupId", "ALL_USERS"),
        ("artifactGroupId", "JOBS"),
        ("authzTypeEnumId", "AUTHZT_ALWAYS"),
        ("authzActionEnumId", "AUTHZA_VIEW"),
    ];
    create("moqui.security.ArtifactAuthz", &of_all);
    super::start(ctx.factory()).unwrap();
    put_member(
        &facade,
        "inst-away-peer",
        "https://away-peer.example:8444/",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::heartbeat(ctx.factory());
    // it joins, and forgets what it knew of rights: what is read before that is only to be read again
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let watches = facade.watches();
    // the host's turn, with the news of the tabs here
    let turn = || {
        watch::cluster::turn(ctx.factory());
        let news = watches.take_news();
        watch::cluster::tell_away(ctx.factory());
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        let sent = std::mem::take(&mut *sync::lock(&recording.calls));
        let of_watch = sent.iter().filter(|call| call.topic == notify::ENTITY_WATCH);
        let bodies =
            of_watch.map(|call| serde_json::from_slice::<serde_json::Value>(&call.payload).unwrap()["body"].clone());
        let told = bodies.filter(|body| body.get("looks").or(body.get("left")).is_some());
        (news, told.collect::<Vec<_>>())
    };
    let hear = |run: &str, body: serde_json::Value| {
        let message = TopicMessage {
            origin_id: run.to_string(),
            message_id: crate::entity::uuid_v4().unwrap(),
            body,
        };
        super::apply_remote(&facade, notify::ENTITY_WATCH, &message).unwrap();
    };
    let part = |load: u64| Part {
        key: TabKey {
            user: Arc::from("ada"),
            tab: Arc::from("t1"),
        },
        credential: Credential::Session(Arc::from("S1")),
        scope: Arc::from("s1"),
        load,
    };

    // rendered here for a tab of the peer's
    crate::user::session::set_user("ada", "ada");
    let reader = read::start_page(&facade).unwrap();
    facade.find(JOB).unwrap().use_cache(false).list().unwrap();
    let lists = reader.finish().split_lists();
    assert!(watches.register_for("inst-away-peer", part(3), lists));
    create(JOB, &[("printJobId", "A1")]);
    let look = |load: u64| serde_json::json!([["ada", "t1", "s1", load], 1, []]);
    let looks = |target: &str, from: &str, load: u64| serde_json::json!({ "target": target, "from": from, "looks": [look(load)] });
    let (news, told) = turn();
    assert_eq!((news.len(), told), (0, vec![looks("inst-away-peer", "inst-away", 3)]));
    let left = |target: &str, from: &str, load: u64| serde_json::json!({ "target": target, "from": from, "left": [["ada", "t1", "s1", load]] });
    hear("run-1", left("inst-away", "inst-away-peer", 2));
    assert_eq!(watches.stats().lists, 1, "another load of it");
    hear("run-1", left("inst-away", "inst-away-peer", 3));
    assert_eq!(watches.stats().lists, 0);

    // and the other way
    let live = |load: u64| Live {
        visible: true,
        scopes: vec![(Arc::from("s1"), load)],
        up_to: load,
        ..Live::default()
    };
    let shows = |load: u64| watches.show(part(load).key, part(load).credential, 1, live(load));
    let rendered = |load: u64, holds: bool| {
        let body = serde_json::json!({ "target": "inst-away", "from": "inst-away-peer", "user": "ada", "tab": "t1", "session": "S1",
            "scope": "s1", "load": load, "age": 50, "records": [], "focus": [], "forms": [], "holds": holds });
        hear("run-1", body);
        assert!(shows(load).is_empty());
    };
    // joining, this member forgot what it knew of rights: a page read before that is only to be read again
    std::thread::sleep(Duration::from_millis(100));
    shows(4);
    rendered(4, true);
    // what was missed before the join may be of the last half minute
    turn();
    hear("run-1", looks("inst-away", "inst-away-other", 4));
    assert!(turn().0.is_empty(), "another member did not render it");
    hear("run-1", looks("inst-away", "inst-away-peer", 4));
    let (news, _) = turn();
    assert!(
        news.len() == 1 && news[0].scopes[0].changed && news[0].scopes[0].load == 4,
        "{news:?}"
    );
    shows(5);
    // that goes to the one member alone, by a thread of its own
    let until = std::time::Instant::now() + Duration::from_secs(5);
    let mut told = turn().1;
    while told.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
        told = turn().1;
    }
    assert_eq!(told, [left("inst-away-peer", "inst-away", 4)], "the page has moved on");
    rendered(5, false);
    shows(6);
    assert!(turn().1.is_empty(), "no lists of it were there");
    rendered(6, true);
    let word = serde_json::json!({ "from": "inst-away-peer", "tabs": true, "lists": [] });
    hear("run-1", word.clone());
    turn();
    assert!(watches
        .take_news_after(60_001)
        .iter()
        .all(|news| !news.scopes[0].lapsed));
    hear("run-2", word);
    assert!(
        watches.take_news_after(60_001)[0].scopes[0].lapsed,
        "it has none of them any more"
    );
    crate::user::session::reset_session();
}

/// Entity Watch: a member that joins asks who has tabs, and one says when it has them; one that hears of another's has it
/// look again, as what was committed before was kept for nobody, and sends it the keys of what is committed; it tells its own
/// tabs of what another committed; a render for a tab of another member is registered there; and a gap in
/// the messages has every tab look again.
#[test]
fn members_tell_each_other_what_their_tabs_are_to_look_at() {
    use crate::watch::{self, Credential, Live, Part, TabKey};
    const JOB: &str = "moqui.basic.print.PrintJob";
    let _lock = lock();
    let _clean = Clean;
    preset("inst-watch");
    let fingerprints = super::configured_fingerprints().unwrap();
    let (ctx, facade) = open_facade();
    let recording = install_recording(ctx.factory());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::start(ctx.factory()).unwrap();
    put_member(
        &facade,
        "inst-watch-peer",
        "https://watch-peer.example:8444/",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::heartbeat(ctx.factory());
    // it joins, and forgets what it knew of rights: what is read before that is only to be read again
    assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
    let sent = || {
        assert!(super::wait_for_sends(ctx.factory(), Duration::from_secs(5)));
        std::mem::take(&mut *sync::lock(&recording.calls))
            .iter()
            .filter(|call| call.topic == notify::ENTITY_WATCH)
            .map(|call| serde_json::from_slice::<serde_json::Value>(&call.payload).unwrap()["body"].clone())
            .collect::<Vec<_>>()
    };
    let turn = || {
        watch::cluster::turn(ctx.factory());
        sent()
    };
    let hear = |body: serde_json::Value| {
        let message = TopicMessage {
            origin_id: "inst-watch-peer-origin".to_string(),
            message_id: crate::entity::uuid_v4().unwrap(),
            body,
        };
        super::apply_remote(&facade, notify::ENTITY_WATCH, &message).unwrap();
    };
    let write = |id: &str| {
        let mut job = facade.make_value(JOB).unwrap();
        job.set("printJobId", Value::string(id));
        job.create(&facade).unwrap();
    };
    // what is said to the peer alone
    let look = serde_json::json!({ "target": "inst-watch-peer", "from": "inst-watch", "all": true });
    let tabs = serde_json::json!({ "target": "inst-watch-peer", "from": "inst-watch", "tabs": true, "lists": [] });
    let watches = facade.watches();
    let joins = serde_json::json!({ "from": "inst-watch", "tabs": false, "asks": true });
    assert_eq!(turn(), [joins], "whom it hears of may have tabs since before");
    write("W0");
    assert_eq!(turn(), Vec::<serde_json::Value>::new(), "no member has tabs");

    let key = TabKey {
        user: Arc::from("ada"),
        tab: Arc::from("t1"),
    };
    let session = || Credential::Session(Arc::from("S1"));
    let record = |id: &str| {
        let values = [(Arc::from("printJobId"), Value::string(id))].into();
        watch::record_key(&facade, JOB, &values).unwrap().unwrap()
    };
    let part = Part {
        key: key.clone(),
        credential: session(),
        scope: Arc::from("s1"),
        load: 1,
    };
    let seen = watches.seen_now(vec![(record("W1"), watches.number(JOB))], Vec::new());
    assert!(watches.register(part, seen));
    let live = |load| Live {
        visible: true,
        scopes: vec![(Arc::from("s1"), load)],
        up_to: load,
        ..Live::default()
    };
    assert!(watches.show(key.clone(), session(), 1, live(1)).is_empty());
    assert_eq!(
        turn(),
        [serde_json::json!({ "from": "inst-watch", "tabs": true, "lists": [] })]
    );
    write("W2");
    assert!(turn().is_empty(), "said a moment ago, and the peer has no tabs");

    // it is said again when it is lost: the peer is known from here on, and would not be told of W2 any more
    recording.fails_left.store(1, Ordering::SeqCst);
    hear(serde_json::json!({ "from": "inst-watch-peer", "tabs": true }));
    assert_eq!(sent(), std::slice::from_ref(&look), "W2 was kept for nobody");
    assert_eq!(recording.fails_left.load(Ordering::SeqCst), 0);
    hear(serde_json::json!({ "from": "inst-watch-peer", "tabs": true }));
    // a peer that was started again is not known for a new one, and asks
    hear(serde_json::json!({ "from": "inst-watch-peer", "tabs": true, "asks": true }));
    assert_eq!(sent(), [look.clone(), tabs]);
    write("W3");
    let told = turn();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["changes"][0]["keys"], serde_json::json!([record("W3")]));
    assert!(watches.take_news().is_empty());
    let changed = serde_json::json!({ "from": "inst-watch-peer", "all": false, "changes":
        [{ "user": "bob", "tab": "t9", "fields": ["jobName"], "keys": [record("W1")], "entities": [] }] });
    // joining, this member forgot what it knew of rights: a page read before that is only to be read again
    std::thread::sleep(Duration::from_millis(100));
    hear(changed.clone());
    let news = watches.take_news();
    assert!(news.len() == 1 && news[0].scopes[0].changed, "{news:?}");

    // what a render on the peer read for the tab here, before the change above
    let rendered = |target: &str, load: u64| {
        serde_json::json!({ "target": target, "user": "ada", "tab": "t1", "session": "S1", "scope": "s1", "load": load,
            "age": 50, "records": [[JOB, [record("W1")]]], "focus": [[JOB, "W1", record("W1"), true, true]],
            "forms": [[77, record("W1"), JOB, "W1", [["jobName", "text"]]]] })
    };
    hear(rendered("inst-other", 2));
    assert!(watches.watchers_of(record("W1")).is_empty(), "for another member");
    hear(rendered("inst-watch", 3));
    assert_eq!(watches.watchers_of(record("W1")).len(), 1);
    // by whom is not known: joining the cluster, this member forgot what it had kept, as it may have missed some
    assert!(watches.take_news()[0].scopes[0].changed, "changed since it was read");
    assert!(watches.show(key.clone(), session(), 1, live(3)).is_empty());
    // with the form it drew, as this member would say it of its own render
    let shown = watches.form_of(&key, 1, 77).unwrap();
    assert!(shown.form.kind("jobName") == Some("text") && shown.age >= 50);
    assert_eq!(
        watch::cluster::form_json(&shown.form),
        serde_json::json!([77, record("W1"), JOB, "W1", [["jobName", "text"]]])
    );

    // who has the record open is told both ways
    let people = || {
        let tabs = watch::cluster::people(ctx.factory());
        let sent = sent().into_iter().map(|mut body| body["people"].take());
        let sent = sent.collect::<Vec<_>>();
        (tabs.iter().map(|tab| tab.records.len()).collect::<Vec<_>>(), sent)
    };
    let (told, sent) = people();
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(sent, [serde_json::json!([[record("W1"), [["ada", false, true]]]])]);
    hear(serde_json::json!({ "from": "inst-watch-peer", "people": [[record("W1"), [["bob", true, true]]]] }));
    assert_eq!(people(), (vec![1], Vec::new()));
    assert_eq!(watches.watchers_of(record("W1")).len(), 2);

    // after a gap the rights may be others too, so every page is to be read again, within a minute
    super::recover_missed(Some(ctx.factory()), &facade).unwrap();
    assert!(watches.take_news_after(60_001)[0].scopes[0].lapsed);
    std::thread::sleep(Duration::from_millis(100));
    hear(rendered("inst-watch", 4));
    assert!(watches.show(key.clone(), session(), 1, live(4)).is_empty());
    drop((watches.take_news(), people()));
    // what the peer said meanwhile may be lost: it is asked, and hears of the lists that were not known here
    let asks = serde_json::json!({ "from": "inst-watch", "tabs": true, "lists": [], "asks": true, "again": true });
    assert_eq!(turn(), [asks]);
    let word = |fields: &[&str]| serde_json::json!({ "from": "inst-watch-peer", "tabs": true, "lists": [[JOB, fields, [], false]] });
    hear(word(&["jobName"]));
    let unheard = serde_json::json!({ "target": "inst-watch-peer", "from": "inst-watch", "unheard": [JOB] });
    assert_eq!(turn(), [unheard]);
    hear(word(&["jobName", "statusId"]));
    assert!(turn().is_empty(), "nothing was missed since");
    super::recover_missed(Some(ctx.factory()), &facade).unwrap();
    turn();
    hear(word(&["statusId"]));
    assert!(turn().is_empty(), "nothing that was not known");
    // nor is one that missed some told to look: it did that
    hear(serde_json::json!({ "from": "inst-watch-peer", "tabs": true, "asks": true, "again": true }));
    assert!(turn().iter().all(|body| body.get("all").is_none()));
    std::thread::sleep(Duration::from_millis(100));
    drop(watches.take_news_after(200_000));
    hear(rendered("inst-watch", 5));
    assert!(watches.show(key.clone(), session(), 1, live(5)).is_empty());
    drop((watches.take_news(), people()));
    for (target, told) in [("inst-other", 0), ("inst-watch", 1)] {
        hear(serde_json::json!({ "target": target, "from": "inst-watch-peer", "all": true }));
        assert_eq!(watches.take_news_after(300_000).len(), told, "{target}");
    }
    hear(rendered("inst-watch", 6));
    assert!(watches.show(key.clone(), session(), 1, live(6)).is_empty());
    drop((watches.take_news(), people()));
    hear(serde_json::json!({ "from": "inst-watch-peer", "tabs": false }));
    assert_eq!(people(), (vec![0], Vec::new()), "he is not seen any more");
    write("W4");
    assert!(turn().is_empty(), "the peer's tabs are closed");
    // one that comes to a running cluster is told of the tabs, as is every other
    put_member(
        &facade,
        "inst-watch-new",
        "https://watch-new.example:8444/",
        now_value(),
        &fingerprints.session,
        &fingerprints.cert,
    );
    super::heartbeat(ctx.factory());
    let word = serde_json::json!({ "from": "inst-watch", "tabs": true, "lists": [] });
    assert_eq!(turn(), [word.clone(), word]);
    assert!(turn().is_empty());
}
