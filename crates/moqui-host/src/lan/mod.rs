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

//! The apps' LAN path (plans/archive/Chat-Mesh.md §4.8): with the public name out of reach (the provider down, the LAN
//! up) an app connects to one of this server's local addresses, offering the ALPN `moqui-lan/1` beside `http/1.1`, and
//! checks the key presented there against the pin it learned over the public name. On the HTTPS listener a ClientHello
//! that offers `moqui-lan/1` gets the certificate of this node's link key (`edge@link-key`, generated on every node; on
//! an edge node the same key its links present) through [`WebCerts`]; the connection is then served as HTTP/1.1 like
//! any other, through the same guard, sign-in throttle and rate limits as a direct connection (it is one).
//!
//! [`start`] loads that certificate when the listener starts, publishes the pin and the local addresses for
//! `/qapps/clientConfig` (`moqui_core::service::client_lan`, given to the apps' device keys alone), and starts the
//! DNS-SD responder ([`advertise`]) when `client-lan@discovery` is on (`dev` by default: a dev instance whose listeners
//! other machines reach). The addresses are `client-lan@addresses`, and the host's own interface addresses only when
//! that is set or DNS-SD is on.
//! `client-lan@enabled="false"` turns the path off: no certificate for the ALPN, no pin, no responder.
//!
//! The nodes behind one name may each present a key of their own: the client config lists the pins of all of a
//! cluster's members and an app keeps those, and the nodes may share `edge@link-key` so that one pin covers them all.

mod addresses;
mod advertise;

use std::sync::{Arc, RwLock};

use moqui_core::context::ExecutionContextFactory;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use tokio::sync::watch;

use crate::link::Identity;
use crate::tls_pin::parse_hex;

/// The conf element of the LAN path's settings.
const CONF: &str = "client-lan";

/// The certificate the HTTPS listener presents for `moqui-lan/1`, once [`start`] loaded it.
#[derive(Default)]
pub(crate) struct LanCert(RwLock<Option<Arc<CertifiedKey>>>);

impl LanCert {
    fn set(&self, key: Arc<CertifiedKey>) {
        *moqui_lib::sync::write(&self.0) = Some(key);
    }

    fn get(&self) -> Option<Arc<CertifiedKey>> {
        moqui_lib::sync::read(&self.0).clone()
    }
}

/// The HTTPS listener's certificates: the link key's for a client that offers `moqui-lan/1` while the path is on, the
/// store's by name otherwise.
pub(crate) struct WebCerts {
    pub inner: Arc<dyn ResolvesServerCert>,
    pub lan: Arc<LanCert>,
}

impl std::fmt::Debug for WebCerts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("WebCerts").finish_non_exhaustive()
    }
}

impl ResolvesServerCert for WebCerts {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let lan = hello
            .alpn()
            .is_some_and(|mut offered| offered.any(|protocol| protocol == moqui_lib::lan::ALPN));
        if lan {
            if let Some(key) = self.lan.get() {
                return Some(key);
            }
        }
        self.inner.resolve(hello)
    }
}

/// The link key's certificate as rustls serves it.
fn certified(identity: &Identity) -> Result<Arc<CertifiedKey>, String> {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let key = provider
        .key_provider
        .load_private_key(identity.key_der())
        .map_err(|err| format!("the link key does not load: {err}"))?;
    Ok(Arc::new(CertifiedKey::new(vec![identity.cert()], key)))
}

/// Start the LAN path of the HTTPS listener whose `moqui-lan/1` certificate is `lan` (none with no web TLS): the
/// certificate loaded, the pin and the local addresses published, the DNS-SD responder started when its switch is on,
/// until `shutdown`. `https_on` is whether HTTPS serves at the start; without it the apps get no pin. Each part that
/// fails is logged and the server goes on without the path. A path that is off is said to be
/// (`client_lan::publish_off`), one that failed is not: the apps then keep what they have.
pub(crate) fn start(
    factory: &Arc<ExecutionContextFactory>,
    lan: Option<Arc<LanCert>>,
    https_on: bool,
    shutdown: watch::Receiver<bool>,
) {
    if factory.conf_setting(CONF, "enabled").trim() == "false" {
        tracing::info!("LAN path: client-lan@enabled is false, the apps stay on the public name");
        moqui_core::service::client_lan::publish_off(factory);
        return;
    }
    let Some(lan) = lan else {
        moqui_core::service::client_lan::publish_off(factory);
        return;
    };
    let key = moqui_core::context::conf_env::secret(moqui_core::edge::LINK_KEY).unwrap_or_default();
    let identity = match Identity::from_key(&key, "moqui-lan") {
        Ok(identity) => identity,
        Err(err) => {
            tracing::error!(
                "LAN path: {}: {err}; the apps stay on the public name",
                moqui_core::edge::LINK_KEY
            );
            return;
        }
    };
    match certified(&identity) {
        Ok(key) => lan.set(key),
        Err(err) => {
            tracing::error!("LAN path: {err}; the apps stay on the public name");
            return;
        }
    }
    let listen = crate::tls::Listen::of(&moqui_core::context::conf_env::webroot_setting);
    let port = match (https_on, listen.port()) {
        (true, Ok(Some(port))) if port != 0 => port,
        _ => {
            tracing::info!(
                "LAN path: HTTPS does not serve on a fixed port at the start, so the apps get no pin; moqui-lan/1 is \
                 answered with the link key {} once it does",
                identity.fingerprint
            );
            moqui_core::service::client_lan::publish_off(factory);
            return;
        }
    };
    let discovery = factory.conf_setting(CONF, "discovery");
    // `dev` announces a dev instance that serves the LAN: one whose listeners are kept on this machine (the dev conf's
    // http-bind) is not announced where nothing answers
    let local = on_loopback(&moqui_core::context::conf_env::webroot_setting("http-bind"));
    let discovery_on = switched_on(&discovery, moqui_core::devtools::is_dev_instance() && !local);
    let weak = Arc::downgrade(factory);
    // the host's own interface addresses only where the operator said this server is on a LAN (addresses listed, or
    // DNS-SD on): a cloud server's private and container addresses are no one's business
    let listed: moqui_core::service::client_lan::Addresses = Arc::new(move || {
        let conf = weak
            .upgrade()
            .map(|factory| factory.conf_setting(CONF, "addresses"))
            .unwrap_or_default();
        let own = if discovery_on || !conf.trim().is_empty() {
            addresses::interfaces()
        } else {
            Vec::new()
        };
        addresses::announced(&conf, port, &own)
    });
    let now = listed();
    moqui_core::service::client_lan::publish(factory, identity.fingerprint.clone(), listed);
    tracing::info!(
        "LAN path: moqui-lan/1 on the HTTPS listener with the link key {}; local addresses {}",
        identity.fingerprint,
        if now.is_empty() {
            "none (the host's own are announced only with client-lan@addresses or DNS-SD on)".to_string()
        } else {
            now.join(", ")
        }
    );
    if !discovery_on {
        tracing::info!(
            "LAN path: DNS-SD is off (client-lan@discovery {discovery:?}{})",
            if local {
                ", and the web listeners are on this machine only"
            } else {
                ""
            }
        );
        return;
    }
    let Some(fingerprint) = parse_hex(&identity.fingerprint) else {
        return;
    };
    let name = server_name();
    advertise::start(&name, &fingerprint, port, shutdown);
}

/// `client-lan@discovery`: `dev` on a dev instance the LAN reaches (`dev_instance`), `true` on, `false` off; any other
/// value, empty included, off with an error.
fn switched_on(value: &str, dev_instance: bool) -> bool {
    match value.trim() {
        "dev" => dev_instance,
        "true" => {
            if moqui_core::web::is_production() {
                tracing::info!("LAN path: client-lan@discovery is true on a production instance: DNS-SD answers");
            }
            true
        }
        "false" => false,
        other => {
            tracing::error!("client-lan@discovery=\"{other}\" is not dev, true or false: DNS-SD is off");
            false
        }
    }
}

/// Whether the web listeners' address `bind` (`http-bind`) is this machine's alone.
fn on_loopback(bind: &str) -> bool {
    let bind = bind.trim();
    bind == "localhost"
        || bind
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

/// The name the responder gives in TXT: the webroot's host name, else the product's.
fn server_name() -> String {
    let host = moqui_core::context::conf_env::webroot_setting("http-host");
    let host = host.trim();
    if host.is_empty() || host == "localhost" {
        "MR Moqui".to_string()
    } else {
        host.to_string()
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
