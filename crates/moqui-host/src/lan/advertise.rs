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

//! The DNS-SD responder of the LAN path: `_moqui._tcp` on every interface, with this server's name and its link key's
//! fingerprint in TXT ([`moqui_lib::lan::txt`]) and the HTTPS listen port, until the listeners stop. An app browses for
//! it only when its configured, remembered and listed addresses all failed, and connects only to the key it pinned,
//! so the answer tells nothing an app on the LAN does not need; it is still off by default in production.

use mdns_sd::{ServiceDaemon, ServiceInfo};
use moqui_lib::tls_pin::hex;
use tokio::sync::watch;

/// The instance and host names of the server whose key is `fingerprint`: its first eight hex digits, so two servers
/// on one LAN do not clash and the names stay the same across restarts.
pub(super) fn names(fingerprint: &[u8; 32]) -> (String, String) {
    let short = &hex(fingerprint)[..8];
    (format!("MR Moqui {short}"), format!("moqui-{short}.local."))
}

/// The answer of the server named `name` whose key is `fingerprint`, on `port`, on every interface's addresses.
pub(super) fn service_info(name: &str, fingerprint: &[u8; 32], port: u16) -> Result<ServiceInfo, mdns_sd::Error> {
    let (instance, host) = names(fingerprint);
    let properties = moqui_lib::lan::txt(name, fingerprint);
    ServiceInfo::new(
        moqui_lib::lan::SERVICE_TYPE,
        &instance,
        &host,
        "",
        port,
        properties.as_slice(),
    )
    .map(ServiceInfo::enable_addr_auto)
}

/// Answer DNS-SD for `_moqui._tcp` as `name` with `fingerprint` on `port` until `shutdown`; a responder that does not
/// start is logged and the server goes on without it.
pub(super) fn start(name: &str, fingerprint: &[u8; 32], port: u16, mut shutdown: watch::Receiver<bool>) {
    let (instance, _) = names(fingerprint);
    let info = match service_info(name, fingerprint, port) {
        Ok(info) => info,
        Err(err) => {
            tracing::error!("LAN path: the DNS-SD answer could not be made: {err}");
            return;
        }
    };
    let daemon = match ServiceDaemon::new() {
        Ok(daemon) => daemon,
        Err(err) => {
            tracing::error!("LAN path: the DNS-SD responder did not start: {err}");
            return;
        }
    };
    if let Err(err) = daemon.register(info) {
        tracing::error!("LAN path: the DNS-SD answer was not registered: {err}");
        let _ = daemon.shutdown();
        return;
    }
    tracing::info!(
        "LAN path: DNS-SD answers {} as \"{instance}\" on port {port}",
        moqui_lib::lan::SERVICE_TYPE
    );
    tokio::spawn(async move {
        let _ = shutdown.wait_for(|stopped| *stopped).await;
        let _ = daemon.shutdown();
    });
}
