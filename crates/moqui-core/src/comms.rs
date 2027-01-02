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

//! The comms listeners' switches as the code that serves them reads them (plans/archive/Runtime-Config.md §3.2, §8.2): XMPP serves
//! this node's domain only while `xmpp-server@enabled` is true, so a domain alone no longer turns the server on, and every
//! reader of "this node's XMPP domain" takes it from here.
//!
//! [`XmppLink`] is how code below the host sends a stanza to another server (federation, plans/archive/JMP-Chat.md §4.2):
//! the host installs it while its XMPP node federates, and the chat bridge adapters of `moqui-channels` and the SIP
//! engine send through it without calling up the crate chain.
//!
//! [`BridgeLink`] is a bridge's own client session on another XMPP server (an `sms-jmp-client` bridge, plans/JMP-Chat2.md
//! JC2), which `moqui-channels` installs while it is signed in; a Jingle call's stanzas on that session go to the
//! [`JingleSink`] the SIP engine installs, and its answers go back on the bridge's link.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use moqui_lib::sync;

use crate::context::conf_env;
use crate::context::ExecutionContextFactory;

/// The XMPP server's switch.
pub const XMPP_ENABLED: &str = "xmpp-server@enabled";
/// The domain of its users' JIDs.
pub const XMPP_DOMAIN: &str = "xmpp-server@domain";

/// How much of what comes from outside (other servers' stanzas, the trunks' calls) a service works at once: a quarter of
/// the request workers (`tools@request-pool-max`, whose pool their services run on too), at least 2, so that web requests
/// keep the rest. More waits.
pub fn work_at_once() -> usize {
    (request_workers() / 4).max(2)
}

/// The request workers (`tools@request-pool-max`).
pub fn request_workers() -> usize {
    crate::context::conf_env::setting("tools@request-pool-max")
        .trim()
        .parse()
        .unwrap_or(16)
}

/// This node's XMPP domain, trimmed: `xmpp-server@domain` while `xmpp-server@enabled` is true and the domain is set, read
/// through `factory` ([`conf_env::setting_on`]); `None` otherwise.
#[must_use]
pub fn xmpp_domain(factory: &ExecutionContextFactory) -> Option<String> {
    xmpp_domain_by(&|selector| conf_env::setting_on(factory, selector))
}

/// [`xmpp_domain`] by the settings `setting` gives for a selector: the merged conf before the factory is built (the
/// port check), or the process's ([`conf_env::setting`]) for code with no factory at hand.
#[must_use]
pub fn xmpp_domain_by(setting: &dyn Fn(&str) -> String) -> Option<String> {
    if !conf_env::switch_on(&setting(XMPP_ENABLED)) {
        return None;
    }
    let domain = setting(XMPP_DOMAIN).trim().to_string();
    (!domain.is_empty()).then_some(domain)
}

/// Stanzas to other servers, as the host's XMPP node sends them while it federates.
pub trait XmppLink: Send + Sync {
    /// Send a stanza, an XML element in the `jabber:client` namespace from one of this node's JIDs to another server's:
    /// queued on that server's stream; an error when it cannot be (not well formed, not from here, federation off).
    /// What goes wrong later comes back as a stanza error to its `from`.
    ///
    /// # Errors
    ///
    /// Returns why the stanza cannot be sent.
    fn send(&self, stanza_xml: &str) -> Result<(), String>;

    /// Send an iq of type `get` or `set` and wait up to `timeout` for its result or error, the answer's XML. Blocks:
    /// call it from a service thread, never from an async task.
    ///
    /// # Errors
    ///
    /// Returns why the iq cannot be sent, or that no answer came in time.
    fn request(&self, iq_xml: &str, timeout: Duration) -> Result<String, String>;
}

/// A bridge's client session on another XMPP server, while it is signed in.
pub trait BridgeLink: Send + Sync {
    /// The full JID the session is bound to.
    fn bound(&self) -> String;

    /// Send a stanza (`jabber:client`) on the session.
    ///
    /// # Errors
    ///
    /// Returns why it cannot be sent (not well formed, the session stopped).
    fn send(&self, stanza_xml: &str) -> Result<(), String>;
}

/// Where a Jingle stanza (a Jingle iq or a JMI message) for a number came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JingleFrom {
    /// The server's federation: the stream's authenticated domain; the number is the JID's it went to.
    Federation { domain: String },
    /// Bridge `bridge_id`'s client session (its account's JID on another server), for its number `number`, from the
    /// domain of the stanza's `from`.
    Bridge {
        bridge_id: String,
        number: String,
        domain: String,
    },
}

/// The SIP engine's taker of Jingle stanzas: true when it took one.
pub type JingleSink = fn(&JingleFrom, &str) -> bool;

/// The bridges' links, by bridge id.
static BRIDGE_LINKS: RwLock<BTreeMap<String, Arc<dyn BridgeLink>>> = RwLock::new(BTreeMap::new());
/// The SIP engine's Jingle sink, once it ran.
static JINGLE_SINK: RwLock<Option<JingleSink>> = RwLock::new(None);

/// Install bridge `bridge_id`'s link, in the place of any other.
pub fn install_bridge_link(bridge_id: &str, link: Arc<dyn BridgeLink>) {
    sync::write(&BRIDGE_LINKS).insert(bridge_id.to_string(), link);
}

/// Remove bridge `bridge_id`'s `link`, unless another took its place since.
pub fn remove_bridge_link(bridge_id: &str, link: &Arc<dyn BridgeLink>) {
    let mut links = sync::write(&BRIDGE_LINKS);
    let same = links
        .get(bridge_id)
        .is_some_and(|now| std::ptr::addr_eq(Arc::as_ptr(now), Arc::as_ptr(link)));
    if same {
        links.remove(bridge_id);
    }
}

/// Bridge `bridge_id`'s link on this node, while its session is signed in.
#[must_use]
pub fn bridge_link(bridge_id: &str) -> Option<Arc<dyn BridgeLink>> {
    sync::read(&BRIDGE_LINKS).get(bridge_id).cloned()
}

/// Install the SIP engine's Jingle sink.
pub fn install_jingle_sink(sink: JingleSink) {
    *sync::write(&JINGLE_SINK) = Some(sink);
}

/// Hand a Jingle stanza to the SIP engine: false when none took it (no engine runs here).
#[must_use]
pub fn jingle_to_engine(from: &JingleFrom, stanza_xml: &str) -> bool {
    let sink = *sync::read(&JINGLE_SINK);
    sink.is_some_and(|sink| sink(from, stanza_xml))
}

/// The link the host installed, while its XMPP node federates.
static LINK: RwLock<Option<Arc<dyn XmppLink>>> = RwLock::new(None);

/// Install `link`, in the place of any other: the XMPP node that federates now.
pub fn install_xmpp_link(link: Arc<dyn XmppLink>) {
    *sync::write(&LINK) = Some(link);
}

/// Remove `link`, unless another took its place since (a newer node's).
pub fn remove_xmpp_link(link: &Arc<dyn XmppLink>) {
    let mut installed = sync::write(&LINK);
    let same = installed
        .as_ref()
        .is_some_and(|now| std::ptr::addr_eq(Arc::as_ptr(now), Arc::as_ptr(link)));
    if same {
        *installed = None;
    }
}

/// The link stanzas to other servers go through; `None` while no XMPP node federates.
#[must_use]
pub fn xmpp_link() -> Option<Arc<dyn XmppLink>> {
    sync::read(&LINK).clone()
}

#[cfg(test)]
#[path = "comms_tests.rs"]
mod tests;
