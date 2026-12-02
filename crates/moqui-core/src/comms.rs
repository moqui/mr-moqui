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

use std::sync::{Arc, RwLock};
use std::time::Duration;

use moqui_lib::sync;

use crate::context::conf_env;
use crate::context::ExecutionContextFactory;

/// The XMPP server's switch.
pub const XMPP_ENABLED: &str = "xmpp-server@enabled";
/// The domain of its users' JIDs.
pub const XMPP_DOMAIN: &str = "xmpp-server@domain";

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
