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

//! A listener change made for every member of a cluster (plans/archive/Runtime-Config.md §3.6, RC10): `allMembers` on one
//! member publishes the change on the cluster topic before it applies there, and the other member, reached over the
//! cluster port, makes the same change of itself: kept in its own `runtime/.env`, applied by its own registry, and
//! named on its row and among its recent changes as coming from that member's user over the cluster; the change it
//! got was signed with the cluster's key, which both members hold (a gate's generated secrets are shared). At each member's
//! next heartbeat its `ClusterMember` row says what its listeners do. Each member's `get#Listeners` counts the other as
//! live (`clusterMembers`, RC11), so Services and ports offers the change for every member on both. SSH is the
//! listener, on port 0 for each member so the two in one process do not contend; the service's permission and sign-in
//! checks are `AdminListeners.spec.js`'s.

#![cfg(all(unix, feature = "axum", feature = "embedded-postgres", feature = "ssh"))]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::listeners::{Actor, Change};
use moqui_core::startup::State;
use moqui_lib::object::to_plain_string;

/// The members' SSH host key, from a fixed seed, so neither makes one.
const HOST_SEED: [u8; 32] = [7; 32];

fn wait_until(limit: Duration, what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < until, "{what} within {limit:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `clusterMembers` as `get#Listeners` on `factory` answers it to john.doe (an `ADMIN`).
fn cluster_members(factory: &Arc<ExecutionContextFactory>) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _authz = context.disable_authz();
    let out = moqui_core::service::sync("org.moqui.admin.ListenerServices.get#Listeners", &BTreeMap::new()).unwrap();
    out.get("clusterMembers").map(to_plain_string).unwrap_or_default()
}

/// Each member's `listenerSummary`, by its instance id, as the member table has it.
fn summaries(factory: &ExecutionContextFactory) -> Vec<(String, String)> {
    let facade = factory.entity().unwrap();
    let rows = facade
        .find("moqui.server.ClusterMember")
        .unwrap()
        .disable_authz()
        .list()
        .unwrap();
    rows.values()
        .iter()
        .map(|row| {
            let text = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
            (text("instanceId"), text("listenerSummary"))
        })
        .collect()
}

#[test]
fn a_listener_change_for_all_members_is_made_by_each_member() {
    if !crate::common::own_process() {
        return;
    }
    let port = crate::common::free_port().to_string();
    let seed = base64::engine::general_purpose::STANDARD.encode(HOST_SEED);
    let first = crate::common::start_with_properties(
        "listener-members",
        None,
        &[
            ("moqui_conf__cluster_member__https_port", &port),
            ("moqui_conf__ssh_server__port", "0"),
            ("moqui_conf__ssh_server__host_key", &seed),
        ],
    );
    let (second, _second_runtime) = crate::common::start_member("listener-members-2", &first.cluster_dir, &[]);
    let (one, two) = (Arc::clone(first.server.factory()), Arc::clone(second.factory()));
    assert_eq!(first.server.ssh_address(), None, "SSH starts off on both");
    assert_eq!(second.ssh_address(), None);
    let one_id = moqui_core::cluster::instance_id(&one).unwrap();
    let two_id = moqui_core::cluster::instance_id(&two).unwrap();
    // each counts the other live, so Services and ports offers the change for every member on both
    assert_eq!(cluster_members(&one), "1");
    assert_eq!(cluster_members(&two), "1");

    // SSH on for every member, asked on the first
    let answer = {
        let context = one.new_context();
        let _entered = context.enter();
        // get#Listeners counts live rows directly. The sender can still have the empty peer list
        // from before the second member joined, so refresh it before publishing the one change.
        moqui_core::cluster::heartbeat(&one);
        let change = Change {
            all_members: true,
            reason: "set up the cluster".to_string(),
            ..Change::new("SSH", true)
        };
        let actor = Actor::User {
            username: "john.doe".to_string(),
            user_id: Some("EX_JOHN_DOE".to_string()),
            origin: None,
        };
        moqui_core::listeners::change(&one, &change, &actor).unwrap()
    };
    let published = answer.published.clone().expect("the change was published");
    assert_eq!(published.problem, None);
    assert_eq!(published.members, Some(1), "{published:?}");
    assert_eq!(answer.to_json()["publishedTo"], 1);
    let one_ssh = first.server.ssh_address().expect("SSH on the first member");

    // the second makes it of itself: its own SSH on its own port, kept in its own runtime/.env; the change is among its
    // recent changes once its pass has run and its row is published (its SSH address is set before either)
    wait_until(Duration::from_secs(10), "the change made on the second member", || {
        !moqui_core::listeners::recent(&two).is_empty()
    });
    let two_ssh = second.ssh_address().expect("SSH on the second member");
    assert_ne!(one_ssh, two_ssh);
    let kept = std::fs::read_to_string(two.runtime_dir().join(".env")).unwrap();
    let enabled = moqui_lib::env::parse_dotenv(&kept)
        .into_iter()
        .rev()
        .find(|(name, _)| name == "moqui_conf__ssh_server__enabled")
        .map(|(_, value)| value);
    assert_eq!(enabled.as_deref(), Some("true"), "{kept}");
    // its registry's row and its recent changes name the member and the user it came from, and the cluster
    let who = format!("john.doe on member {one_id} (from the cluster)");
    let row = moqui_core::listeners::control(&two)
        .unwrap()
        .listeners()
        .into_iter()
        .find(|row| row.name == "SSH")
        .unwrap();
    assert!(matches!(row.state, State::On(_)), "{:?}", row.state);
    let cause = row.cause.unwrap_or_default();
    assert!(cause.contains(&who), "{cause}");
    assert!(cause.contains("set up the cluster"), "{cause}");
    let recent = moqui_core::listeners::recent(&two);
    assert_eq!(recent[0]["who"], who.as_str());
    assert_eq!(recent[0]["from"], "off");
    assert_eq!(recent[0]["to"], "on");
    // the first applied its own as any change, with its user
    let recent = moqui_core::listeners::recent(&one);
    assert_eq!(recent[0]["who"], "john.doe");

    // at each member's next heartbeat its row says what its listeners do
    for factory in [&one, &two] {
        let context = factory.new_context();
        let _entered = context.enter();
        moqui_core::cluster::heartbeat(factory);
    }
    let rows = summaries(&one);
    for (id, ssh) in [(&one_id, one_ssh), (&two_id, two_ssh)] {
        let summary = rows
            .iter()
            .find(|(member, _)| member == id)
            .map(|(_, summary)| summary.as_str())
            .unwrap_or_default();
        assert!(
            summary.contains(&format!("SSH on {}", ssh.port())),
            "member {id}: {summary:?} in {rows:?}"
        );
    }
}
