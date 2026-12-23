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

//! The rustls client configuration of a Postgres server connection, by libpq's `sslmode`, `sslrootcert`, `sslcert` and
//! `sslkey`: the certificate this side shows the server, if any, which
//! authorities are trusted (the `webpki-roots` public ones, or a PEM file of others, as a managed database with its
//! own authority needs) and what of the server's certificate is checked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::entity::datasource::TlsVerify;
use moqui_lib::error::Error;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};

/// What a TLS connection checks, and the authorities it trusts.
#[derive(Clone, Debug, Default)]
pub struct TlsOptions {
    pub verify: TlsVerify,
    /// A PEM file of the authorities to trust. `None` is the `webpki-roots` public ones.
    pub root_cert: Option<PathBuf>,
    /// The PEM files of the certificate this side shows a server that asks for one, with the chain after it, and of its
    /// key: a role the server signs in by certificate then needs no password.
    pub client: Option<(PathBuf, PathBuf)>,
}

impl TlsOptions {
    /// From a conf's `sslmode` reading and `sslrootcert` path (empty for none).
    #[must_use]
    pub fn new(verify: TlsVerify, root_cert: &str) -> Self {
        let root_cert = root_cert.trim();
        Self {
            verify,
            root_cert: (!root_cert.is_empty()).then(|| PathBuf::from(root_cert)),
            client: None,
        }
    }

    /// With the client certificate of a conf's `sslcert` and `sslkey` paths, both empty for none.
    #[must_use]
    pub fn client(mut self, cert: &str, key: &str) -> Self {
        let (cert, key) = (cert.trim(), key.trim());
        self.client = (!cert.is_empty() && !key.is_empty()).then(|| (PathBuf::from(cert), PathBuf::from(key)));
        self
    }

    /// `require` with a root certificate file is `verify-ca`, as in libpq.
    fn effective_verify(&self) -> TlsVerify {
        match (self.verify, &self.root_cert) {
            (TlsVerify::Encrypt, Some(_)) => TlsVerify::Ca,
            (verify, _) => verify,
        }
    }
}

/// The client configuration for `options`.
///
/// # Errors
///
/// Returns an error when the root certificate file, the client's certificate or its key cannot be read or holds none, or
/// rustls refuses the configuration (a key that is not the certificate's).
pub fn client_config(options: &TlsOptions) -> Result<Arc<rustls::ClientConfig>, Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|err| Error::new("postgres TLS configuration").with_source(err))?;
    let roots = || match &options.root_cert {
        Some(path) => root_store(path),
        None => Ok(rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        }),
    };
    let builder = match options.effective_verify() {
        TlsVerify::Full => builder.with_root_certificates(roots()?),
        TlsVerify::Ca => {
            // as libpq: verify-ca trusts the sslrootcert file alone. With the public authorities and no name check,
            // a certificate any of them issued for any domain would pass (SEC-DAT-93).
            let Some(path) = &options.root_cert else {
                return Err(Error::new(
                    "postgres TLS verify-ca trusts only the sslrootcert file, and none is set: set it, or use verify-full",
                ));
            };
            let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(root_store(path)?), Arc::clone(&provider))
                .build()
                .map_err(|err| Error::new("postgres TLS configuration").with_source(err))?;
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AnyName(inner)))
        }
        TlsVerify::Encrypt => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Unchecked(provider.signature_verification_algorithms))),
    };
    let config = match &options.client {
        None => builder.with_no_client_auth(),
        Some((cert, key)) => {
            warn_open_key(key);
            let shown = key.display();
            let key = PrivateKeyDer::from_pem_file(key)
                .map_err(|err| Error::new(format!("postgres TLS client key {shown}: {err}")))?;
            builder
                .with_client_auth_cert(certificates(cert, "client certificate")?, key)
                .map_err(|err| Error::new(format!("postgres TLS client certificate {}: {err}", cert.display())))?
        }
    };
    Ok(Arc::new(config))
}

/// Log a warning, once for each file, when other users of this machine can read the client's key ([`open_to_others`]).
fn warn_open_key(key: &Path) {
    static WARNED: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    if open_to_others(key) && moqui_lib::sync::lock(&WARNED).insert(key.to_path_buf()) {
        tracing::warn!(
            "postgres TLS client key {} can be read by other users of this machine: whoever has it signs in to the \
             database as this server does. Set its mode to 0600",
            key.display()
        );
    }
}

/// Whether a key file's mode lets another user than its owner have it.
fn open_to_others(key: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(key).is_ok_and(|meta| open_mode(meta.mode(), meta.uid()))
    }
    #[cfg(not(unix))]
    {
        let _ = key;
        false
    }
}

/// [`open_to_others`] of a file's mode and owner. As libpq has it, a file of root's may be read by its group, which is
/// how a service gets a key it does not own; any other owner's may not, since that group is not the server alone.
#[cfg(unix)]
fn open_mode(mode: u32, owner: u32) -> bool {
    mode & if owner == 0 { 0o037 } else { 0o077 } != 0
}

/// Every certificate in the PEM file at `path`.
fn root_store(path: &Path) -> Result<rustls::RootCertStore, Error> {
    let mut store = rustls::RootCertStore::empty();
    let (added, _ignored) = store.add_parsable_certificates(certificates(path, "root certificate")?);
    if added == 0 {
        return Err(Error::new(format!(
            "postgres TLS root certificate {} holds no certificate",
            path.display()
        )));
    }
    Ok(store)
}

/// The certificates of the PEM file at `path`, the setting `what`'s.
fn certificates(path: &Path, what: &str) -> Result<Vec<CertificateDer<'static>>, Error> {
    let failed = |err| Error::new(format!("postgres TLS {what} {}: {err}", path.display()));
    let certs = CertificateDer::pem_file_iter(path)
        .map_err(failed)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)?;
    if certs.is_empty() {
        return Err(Error::new(format!(
            "postgres TLS {what} {} holds no certificate",
            path.display()
        )));
    }
    Ok(certs)
}

/// `verify-ca`: the chain to a trusted authority is checked, and the name in the certificate is not.
#[derive(Debug)]
struct AnyName(Arc<WebPkiServerVerifier>);

impl ServerCertVerifier for AnyName {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self
            .0
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
        {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

/// `require`: encrypted, and any certificate accepted. The handshake signatures are still checked, so the session is
/// with the holder of the certificate's key.
#[derive(Debug)]
struct Unchecked(rustls::crypto::WebPkiSupportedAlgorithms);

impl ServerCertVerifier for Unchecked {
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
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    /// The mode of a client's key as libpq judges it: its owner's alone.
    #[test]
    fn a_key_that_others_can_read_is_told_apart() {
        for (mode, owner, open) in [
            (0o600, 501, false),
            (0o400, 501, false),
            (0o640, 501, true),
            (0o620, 501, true),
            (0o604, 501, true),
            (0o600, 0, false),
            (0o640, 0, false),
            (0o660, 0, true),
            (0o644, 0, true),
        ] {
            assert_eq!(open_mode(0o100_000 | mode, owner), open, "{mode:o} of {owner}");
        }
        let key = std::env::temp_dir().join(format!("moqui-open-key-{}", std::process::id()));
        std::fs::write(&key, "k").unwrap();
        for (mode, open) in [(0o600, false), (0o644, true)] {
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(open_to_others(&key), open, "{mode:o}");
        }
        std::fs::remove_file(&key).unwrap();
        assert!(
            !open_to_others(&key),
            "a file that is not there is reported by its read"
        );
    }
}
