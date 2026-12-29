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

//! The key of the server an app is built for (MASVS-NETWORK-2, docs/security/proofs/clients/README.md): a build's
//! `<client-conf pin-host="erp.example.com" pin-keys="..."/>` names the server and the SHA-256 of each public key
//! (SubjectPublicKeyInfo) its certificate may have, at least two: the one in use and a backup, so a lost key does not cut
//! the apps off. The certificate is checked as always, by the OS trust store and for the server's name, and its key must
//! then be one of these too: an authority that signs a certificate for the server's name to someone else does not get
//! between the app and the server. With no pin nothing changes.
//!
//! [`tls_config`] is the one place the crate makes the TLS settings of a connection to a server by its name: every
//! request ([`crate::http`]: sign-in, single sign-on, the pages' proxy, the outbox and mirror, the vault, the contacts,
//! push registration), every socket ([`crate::socket`]) and the check that the name answers again ([`crate::lan`]). A local
//! address has its own pin, the server's link key, which the app learns over the name and so under this pin.
//!
//! What a pin says wrong (a host that is none, one key alone, a key that is no SHA-256, one attribute without the other)
//! refuses the connections it may be for: an app whose maker meant a pin never goes on without one.

use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use moqui_lib::error::Error;
use moqui_lib::remote_login::{BAD_PIN, WRONG_KEY};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

/// The fewest keys a pin names: the one in use and a backup.
const LEAST_KEYS: usize = 2;

/// The keys a server may have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pins {
    /// The server's host name in lower case, or none where the pin names none that is one: every server then.
    host: Option<String>,
    /// The SHA-256 of each key; none when the pin is not set right, which takes no key.
    keys: Vec<[u8; 32]>,
}

impl Pins {
    /// The pin of a build's `pin-host` and `pin-keys`; none when both are empty.
    #[must_use]
    pub fn of(host: &str, keys: &str) -> Option<Self> {
        let texts: Vec<&str> = keys
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|key| !key.is_empty())
            .collect();
        if host.trim().is_empty() && texts.is_empty() {
            return None;
        }
        let Some(host) = host_name(host) else {
            return Some(Self::broken("pin-host is not the name of a host"));
        };
        let mut found: Vec<[u8; 32]> = Vec::new();
        for text in &texts {
            let Some(key) = key_of(text) else {
                return Some(Self::broken_at(
                    host,
                    "a key of pin-keys is not a SHA-256 in hex or base64",
                ));
            };
            if !found.contains(&key) {
                found.push(key);
            }
        }
        if found.len() < LEAST_KEYS {
            return Some(Self::broken_at(
                host,
                "pin-keys needs two keys or more, one of them a backup",
            ));
        }
        Some(Self {
            host: Some(host),
            keys: found,
        })
    }

    /// A pin that is not set right and does not say for which server: no server is taken.
    pub(crate) fn broken(why: &str) -> Self {
        tracing::error!("client-conf: {why}: the app connects to no server");
        Self {
            host: None,
            keys: Vec::new(),
        }
    }

    /// A pin of `host` that is not set right: that server is not taken.
    fn broken_at(host: String, why: &str) -> Self {
        tracing::error!("client-conf: {why}: the app does not connect to {host}");
        Self {
            host: Some(host),
            keys: Vec::new(),
        }
    }

    /// Whether the server `name` may present `certificate`.
    fn check(&self, name: &str, certificate: &CertificateDer<'_>) -> Result<(), Refused> {
        if self.host.as_ref().is_some_and(|host| *host != plain(name)) {
            return Ok(());
        }
        if self.keys.is_empty() {
            return Err(Refused(BAD_PIN));
        }
        match moqui_lib::tls_pin::public_key_sha256(certificate) {
            Some(key) if self.keys.contains(&key) => Ok(()),
            _ => Err(Refused(WRONG_KEY)),
        }
    }
}

/// A host name as it is compared: in lower case, with no dot at its end and no brackets of an IPv6 address.
fn plain(name: &str) -> String {
    name.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// `pin-host` as a host name or address; none for a URL, a port or anything else.
fn host_name(host: &str) -> Option<String> {
    let host = plain(host);
    ServerName::try_from(host.clone()).ok().map(|_| host)
}

/// A SHA-256 in hex, or in base64 as `openssl` and other pin settings write it, `sha256/` before it or not.
fn key_of(text: &str) -> Option<[u8; 32]> {
    let text = text.strip_prefix("sha256/").unwrap_or(text);
    moqui_lib::tls_pin::parse_hex(text).or_else(|| {
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()?
            .try_into()
            .ok()
    })
}

/// Why a pin refused a certificate; the same text for people and for a log.
#[derive(Clone, Copy)]
struct Refused(&'static str);

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::fmt::Debug for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for Refused {}

/// Whether a transport's error is a pin's refusal.
pub(crate) fn refused(text: &str) -> bool {
    text.contains(WRONG_KEY) || text.contains(BAD_PIN)
}

/// Gives the build's pin, once its settings are read.
pub(crate) type Source = Box<dyn Fn() -> Option<Pins> + Send + Sync>;

static SOURCE: OnceLock<Source> = OnceLock::new();

/// Set where the build's pin comes from, once for the process (an app has one client, [`crate::app::Client`]). It is asked
/// at a handshake, so the settings may still be read when the first request is made, which waits for them.
pub(crate) fn set_source(source: Source) {
    let _ = SOURCE.set(source);
}

/// The TLS settings of a connection to a server by its name, with `alpn` offered: the OS trust store and the server's name
/// (in a debug build the development root for this device too), then the build's pin.
///
/// # Errors
///
/// Returns an error when the OS verifier cannot be made.
pub(crate) fn tls_config(alpn: &[&[u8]]) -> Result<rustls::ClientConfig, Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    #[cfg(debug_assertions)]
    let local = moqui_lib::dev_ca::platform_verifier(&provider)?;
    #[cfg(not(debug_assertions))]
    let local: Option<Arc<dyn ServerCertVerifier>> = None;
    // a development server speaks HTTP/1.1 to its clients, as moqui_lib::dev_ca::builder has it
    let alpn = if local.is_some() && alpn.len() > 1 {
        &alpn[alpn.len() - 1..]
    } else {
        alpn
    };
    let usual = match local {
        Some(local) => local,
        None => Arc::new(
            rustls_platform_verifier::Verifier::new(Arc::clone(&provider))
                .map_err(|err| Error::new(format!("TLS: {err}")))?,
        ),
    };
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| Error::new(format!("TLS: {err}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier { usual }))
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|name| name.to_vec()).collect();
    Ok(config)
}

/// The usual check of a certificate, and after it the build's pin.
#[derive(Debug)]
struct PinnedVerifier {
    usual: Arc<dyn ServerCertVerifier>,
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let taken = self.usual.verify_server_cert(certificate, chain, name, ocsp, now)?;
        if let Some(pins) = SOURCE.get().and_then(|source| source()) {
            pins.check(&name.to_str(), certificate).map_err(|refused| {
                tracing::error!("{}: {refused}", name.to_str());
                rustls::Error::InvalidCertificate(rustls::CertificateError::Other(rustls::OtherError(Arc::new(
                    refused,
                ))))
            })?;
        }
        Ok(taken)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.usual.verify_tls12_signature(message, certificate, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.usual.verify_tls13_signature(message, certificate, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.usual.supported_verify_schemes()
    }
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
