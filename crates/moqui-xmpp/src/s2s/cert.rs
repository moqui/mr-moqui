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

//! The TLS of server-to-server streams and what a peer's certificate proves (plans/archive/JMP-Chat.md §4.2; RFC 6120 §13.7,
//! RFC 7590, RFC 6125).
//!
//! A TLS handshake does not decide who the peer is: the inbound side asks for a client certificate and takes any
//! chain ([`OfferingVerifier`]), and the outbound side takes any server chain ([`AnyServerCert`]), each still checking
//! that the peer holds the key. Once the peer's domain is known (its stream header's `from`, or the domain dialed)
//! [`valid_for`] checks the chain against the host's roots and the domain as a DNS-ID: valid, SASL EXTERNAL
//! authenticates it; not, dialback does. A peer's certificate is checked for either server or client authentication,
//! since public CAs now issue server-only certificates that servers present as clients too.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::ResolvesClientCert;
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::ResolvesServerCert;
use rustls::sign::CertifiedKey;
use rustls::{DigitallySignedStruct, DistinguishedName, RootCertStore, SignatureScheme};
use tokio_rustls::{TlsAcceptor, TlsConnector};

/// The ALPN protocol of direct TLS to a server (XEP-0368).
pub const ALPN: &[u8] = b"xmpp-server";

/// The TLS of a node's s2s streams.
pub struct Tls {
    /// Inbound, STARTTLS or direct: the host's certificates by SNI, asking for the peer's.
    pub(crate) acceptor: TlsAcceptor,
    /// Outbound direct TLS, with ALPN `xmpp-server`.
    pub(crate) direct: TlsConnector,
    /// Outbound after STARTTLS.
    pub(crate) starttls: TlsConnector,
    /// The roots a peer's certificate is checked against.
    pub(crate) roots: Arc<RootCertStore>,
    /// Whether our certificate is presented outbound, so SASL EXTERNAL is worth trying.
    pub(crate) presents_cert: bool,
}

impl Tls {
    /// TLS with `certs` for inbound streams by SNI, `client_cert` presented on outbound ones (the certificate of the
    /// domain streams are opened from, looked up at each handshake so a renewed one is taken; none leaves them to
    /// dialback), and `roots` to check peers by (the public roots and any the host adds).
    pub fn new(
        certs: Arc<dyn ResolvesServerCert>,
        client_cert: Option<Arc<dyn ResolvesClientCert>>,
        roots: Arc<RootCertStore>,
    ) -> Tls {
        let provider = provider();
        let algorithms = provider.signature_verification_algorithms;
        let mut server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .expect("the XMPP provider supports the default TLS versions")
            .with_client_cert_verifier(Arc::new(OfferingVerifier { algorithms }))
            .with_cert_resolver(certs);
        server.alpn_protocols = vec![ALPN.to_vec()];
        let builder = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("the XMPP provider supports the default TLS versions")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyServerCert { algorithms }));
        let presents_cert = client_cert.is_some();
        let mut client = match client_cert {
            Some(resolver) => builder.with_client_cert_resolver(resolver),
            None => builder.with_no_client_auth(),
        };
        let starttls = TlsConnector::from(Arc::new(client.clone()));
        client.alpn_protocols = vec![ALPN.to_vec()];
        Tls {
            acceptor: TlsAcceptor::from(Arc::new(server)),
            direct: TlsConnector::from(Arc::new(client)),
            starttls,
            roots,
            presents_cert,
        }
    }
}

/// Use the host's provider for the handshake and certificate checks, or AWS-LC before the host installs one.
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
}

/// Whether `chain` (the peer's end-entity certificate first) chains to `roots` and names `domain` as a DNS-ID.
pub fn valid_for(domain: &str, chain: &[CertificateDer<'_>], roots: &RootCertStore) -> bool {
    let Some((end_entity, intermediates)) = chain.split_first() else {
        return false;
    };
    let Ok(name @ ServerName::DnsName(_)) = ServerName::try_from(domain) else {
        return false;
    };
    let algorithms = provider().signature_verification_algorithms;
    let Ok(cert) = webpki::EndEntityCert::try_from(end_entity) else {
        return false;
    };
    let now = UnixTime::now();
    let chains = [webpki::KeyUsage::server_auth(), webpki::KeyUsage::client_auth()]
        .into_iter()
        .any(|usage| {
            cert.verify_for_usage(algorithms.all, &roots.roots, intermediates, now, usage, None, None)
                .is_ok()
        });
    chains && cert.verify_is_valid_for_subject_name(&name).is_ok()
}

/// Asks an inbound peer for its certificate and takes any chain, or none: whether it proves the peer's domain is
/// decided once the stream header names it ([`valid_for`]). The handshake's signature is still checked, so a peer
/// that sent a certificate holds its key.
#[derive(Debug)]
pub struct OfferingVerifier {
    algorithms: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for OfferingVerifier {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Takes any server chain on an outbound stream; [`valid_for`] then says whether it proves the domain dialed. A
/// remote with a certificate that does not is still reached, as dialback allows (XEP-0220 §2.1); its signature is
/// checked as [`OfferingVerifier`]'s is.
#[derive(Debug)]
pub struct AnyServerCert {
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for AnyServerCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// One certificate, presented to every remote server (the tests'; the host looks its domain's up at each handshake).
#[derive(Debug)]
pub struct OneCert(pub Arc<CertifiedKey>);

impl ResolvesClientCert for OneCert {
    fn resolve(&self, _root_hint_subjects: &[&[u8]], _sigschemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }

    fn has_certs(&self) -> bool {
        true
    }
}
