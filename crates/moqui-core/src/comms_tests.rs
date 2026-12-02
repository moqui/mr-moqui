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

use super::xmpp_domain_by;

/// The domain counts only while the switch is on (plans/archive/Runtime-Config.md §3.2): off, or on with none, there is no XMPP
/// domain.
#[test]
fn the_xmpp_domain_is_the_servers_only_while_its_switch_is_on() {
    let conf = |enabled: &'static str, domain: &'static str| {
        move |selector: &str| match selector {
            "xmpp-server@enabled" => enabled.to_string(),
            "xmpp-server@domain" => domain.to_string(),
            _ => String::new(),
        }
    };
    assert_eq!(
        xmpp_domain_by(&conf("true", " chat.example.com ")).as_deref(),
        Some("chat.example.com")
    );
    assert_eq!(
        xmpp_domain_by(&conf("TRUE", "chat.example.com")).as_deref(),
        Some("chat.example.com")
    );
    assert_eq!(xmpp_domain_by(&conf("false", "chat.example.com")), None);
    assert_eq!(xmpp_domain_by(&conf("", "chat.example.com")), None);
    assert_eq!(xmpp_domain_by(&conf("true", " ")), None);
}

/// A stand-in link that answers every request with its own name.
struct Named(&'static str);

impl super::XmppLink for Named {
    fn send(&self, _stanza_xml: &str) -> Result<(), String> {
        Ok(())
    }

    fn request(&self, _iq_xml: &str, _timeout: std::time::Duration) -> Result<String, String> {
        Ok(self.0.to_string())
    }
}

/// The link is the last node's that installed it: an older node's removal leaves a newer one's in place.
#[test]
fn an_older_nodes_removal_leaves_the_newer_link() {
    use std::sync::Arc;
    use std::time::Duration;
    let old: Arc<dyn super::XmppLink> = Arc::new(Named("old"));
    let new: Arc<dyn super::XmppLink> = Arc::new(Named("new"));
    super::install_xmpp_link(Arc::clone(&old));
    super::install_xmpp_link(Arc::clone(&new));
    super::remove_xmpp_link(&old);
    let answer = super::xmpp_link().map(|link| link.request("", Duration::ZERO));
    assert_eq!(answer, Some(Ok("new".to_string())));
    super::remove_xmpp_link(&new);
    assert!(super::xmpp_link().is_none());
}
