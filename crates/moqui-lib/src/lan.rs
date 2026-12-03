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

//! What the server and the apps share of the LAN path (plans/archive/Chat-Mesh.md §4.8): an app that cannot reach its
//! server by the public name connects to one of the server's local addresses, offering the ALPN [`ALPN`] beside
//! `http/1.1`; the server presents its link key's certificate for that ALPN on the same listener, and the app checks
//! the key against the pin it learned over the public name ([`client_config`]). The server answers DNS-SD for
//! [`SERVICE_TYPE`] with its name and that key's fingerprint in TXT ([`txt`], [`fingerprint_in`]).

use std::sync::Arc;

use crate::tls_pin::{hex, parse_hex, PinVerifier};

/// The ALPN an app offers on a local address, which picks the link key's certificate on the server's HTTPS listener.
pub const ALPN: &[u8] = b"moqui-lan/1";

/// The DNS-SD service type the server answers on its LAN.
pub const SERVICE_TYPE: &str = "_moqui._tcp.local.";

/// The TXT key of the server's link key fingerprint (SHA-256 of its SubjectPublicKeyInfo, hex).
pub const TXT_FINGERPRINT: &str = "fp";

/// The TXT key of the server's name, as an app may show it.
pub const TXT_NAME: &str = "name";

/// TLS settings for a local address of a server whose link key is one of `pins` (the nodes behind one name may each
/// have a key of their own): the key is checked, not a name or an authority, and the ALPN offers [`ALPN`] then
/// `http/1.1`, so the server presents its link key and serves HTTP/1.1.
///
/// # Errors
///
/// Returns rustls's error when the protocol versions cannot be set (never with the default provider).
pub fn client_config(pins: &[[u8; 32]]) -> Result<rustls::ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = PinVerifier::any_public_key(pins, &provider);
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

/// The TXT properties of the server's DNS-SD answer: its name (cut to 200 bytes on a character boundary, as a TXT
/// string holds 255) and its link key's fingerprint.
#[must_use]
pub fn txt(name: &str, fingerprint: &[u8; 32]) -> Vec<(String, String)> {
    let mut end = name.len().min(200);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    vec![
        (TXT_NAME.to_string(), name[..end].to_string()),
        (TXT_FINGERPRINT.to_string(), hex(fingerprint)),
    ]
}

/// The fingerprint a DNS-SD answer's TXT properties give, if one parses.
pub fn fingerprint_in<'a>(properties: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<[u8; 32]> {
    properties
        .into_iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(TXT_FINGERPRINT))
        .and_then(|(_, value)| parse_hex(value))
}

#[cfg(test)]
#[path = "lan_tests.rs"]
mod tests;
