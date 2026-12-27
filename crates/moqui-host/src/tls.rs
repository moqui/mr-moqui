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

//! Certificates for the public HTTPS listener, looked up by the domain a client asks for (SNI) in `runtime/cert`, and
//! for the SMTP listener's STARTTLS ([`smtp_server_config`]).
//!
//! Layouts, per domain `example.com`:
//! - nginx-proxy: `example.com.crt` (or `.pem`, `.cer`; extra certificates in the file are the chain) and
//!   `example.com.key`. `dhparam.pem` and `example.com.dhparam.pem` are ignored: rustls only does ECDHE.
//! - certbot and acme-companion: `example.com/fullchain.pem` (or `cert.pem`) and `example.com/privkey.pem` (or
//!   `key.pem`).
//! - mkcert: `example.com.pem` and `example.com-key.pem`.
//!
//! A request for `shop.example.com` tries `shop.example.com`, then `_wildcard.example.com` (mkcert's name for
//! `*.example.com`), then `example.com` (nginx-proxy's name for a wildcard), then `default`, which also serves a client
//! that sends no name, such as one connecting by IP address. A wildcard covers one label (RFC 6125 6.4.3), so no
//! higher parent is tried. With none of them the handshake is refused. Keys may be PKCS#8, PKCS#1 or SEC1 PEM.
//!
//! The directory is read again at most every [`RECHECK`], so a renewed or added certificate is served without a
//! restart. A pair whose files changed but do not load keeps serving the one loaded before.
//!
//! In dev (`moqui_conf__instance__purpose=dev`) a fresh runtime gets a managed localhost leaf and constrained intermediate, also served as `default`.
//!
//! Any other instance gets a self-signed one, `self-signed.crt` and `self-signed.key` ([`ensure_self_signed`],
//! plans/archive/Runtime-Config.md §3.3), so its HTTPS listener answers at its first start: made while HTTPS's switch is on, by
//! the pass that finds it on ([`CertStore::switch`]), and checked daily while it stays on. The HTTPS listener's store
//! ([`CertStore::serving`]) serves it for every name while no other pair loads; once one does (a certificate installed,
//! or one set up with ACME) each name gets its own, a name with none is refused, and the self-signed one answers only a
//! client that sends no name (a health check or monitor that connects by IP address) unless a `default` pair does, so a
//! probe by address keeps working without being shown the names of the certificates of its own. It is never served by
//! its own name, by the other stores (XMPP, TURN, SMTP), to an edge node's pairing or on gRPC's own port
//! ([`CertStore::without_self_signed`], [`Material::grpc_config`]) or in the certificates' expiry readings
//! ([`certificate_expiries`]).
//!
//! A key need not be a file (plans/archive/Sealed-Secrets.md §3.1, S4): a certificate whose key file is not there is served
//! with a key held in memory, an ACME certificate's from its encrypted row ([`hold_key`]) or one an operator put with
//! `moqui operator secret put tls-key/<name>`; the development certificate's key is put there too. A key file that is
//! there still serves, and is named once in a warning: it is a usable key on disk.
//!
//! The SMTP listener looks up the name the gateway asks for, then its own `smtp-server` `hostname` (a gateway that
//! connects by address sends no name), then `default`; or it serves the files `tls-cert-file` and `tls-key-file` name,
//! read again when they change.

// A host built with inbound-smtp but not axum has STARTTLS and no HTTPS listener.
#![cfg_attr(not(feature = "axum"), allow(dead_code))]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Once, RwLock, TryLockError};
use std::time::{Duration, Instant, SystemTime};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use moqui_lib::error::Error;
use moqui_lib::sync;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use sha2::Digest as _;

/// What sets the port this process listens on, for its messages: the webroot webapp's `https-listen-port`. Its
/// `https-port` is the port clients see in generated URLs, which differs behind a reverse proxy.
const LISTEN_PORT: &str = "https-listen-port";
/// The listener's switch (plans/archive/Runtime-Config.md §3.2).
const LISTEN_ENABLED: &str = "https-listen-enabled";
/// How long the directory listing is trusted before it is read again.
const RECHECK: Duration = Duration::from_secs(5);
/// One warning about a name with no certificate in this time; the others go to debug, as scanners send many.
const MISS_WARNING_EVERY: Duration = Duration::from_secs(60);
const CERT_EXTENSIONS: [&str; 3] = ["crt", "pem", "cer"];
/// The name of the self-signed pair in `runtime/cert`, which tells it apart: `self-signed.crt` and `self-signed.key`.
pub(crate) const SELF_SIGNED: &str = "self-signed";
/// The self-signed certificate's subject, which a browser's warning shows.
const SELF_SIGNED_SUBJECT: &str = "MR Moqui self-signed certificate";
/// How long a self-signed certificate is valid, in days, and how close to its end it is made again.
const SELF_SIGNED_DAYS: u64 = 365;
const SELF_SIGNED_RENEW_DAYS: u64 = 30;
const DAY_SECONDS: u64 = 86_400;

/// What the HTTPS listener answers handshakes with (plans/archive/Runtime-Config.md §3.3, §8.3): built once at boot whenever
/// the server has a web bind, even with HTTPS off, so the listener can be turned on while the server runs. Where it
/// binds is read from the conf at each start (`crate::listeners`), not here.
pub(crate) struct Material {
    pub config: Arc<rustls::ServerConfig>,
    /// The same certificates without the self-signed one, for gRPC's own port when it serves TLS
    /// ([`CertStore::without_self_signed`]): a gRPC client checks what it is served, so a name with no certificate of
    /// its own, or a client that sends none, is refused there.
    pub grpc_config: Arc<rustls::ServerConfig>,
    /// The certificates `config` serves, the self-signed one among them while no other loads; an edge node's link
    /// settings share them without it (`edge_link`, [`CertStore::without_self_signed`]). With none loading the
    /// listener binds only while ACME wants it, and then answers only its challenges (`crate::acme`); a local node's
    /// passthrough tunnel uses `config` the same way.
    pub certs: Arc<CertStore>,
    /// The link key's certificate `config` presents for the apps' ALPN `moqui-lan/1` once the LAN path loaded it
    /// (`crate::lan`, plans/archive/Chat-Mesh.md §4.8).
    #[cfg(feature = "lan")]
    pub lan: Arc<crate::lan::LanCert>,
}

/// The webroot webapp's HTTPS listener settings: its switch and its port (plans/archive/Runtime-Config.md §3.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listen {
    pub enabled: bool,
    /// `https-listen-port` as written: digits, 0 for a port of the kernel's choosing.
    pub port: String,
}

impl Listen {
    /// The settings as `webroot` reads the webroot webapp's attributes.
    pub(crate) fn of(webroot: &dyn Fn(&str) -> String) -> Self {
        Self {
            enabled: moqui_core::context::conf_env::switch_on(&webroot(LISTEN_ENABLED)),
            port: webroot(LISTEN_PORT),
        }
    }

    /// The port to bind, or `None` when the listener is off.
    pub(crate) fn port(&self) -> Result<Option<u16>, Error> {
        if !self.enabled {
            return Ok(None);
        }
        let raw = self.port.trim();
        raw.parse::<u16>().map(Some).map_err(|_| {
            Error::new(format!(
                "{LISTEN_PORT} \"{raw}\" is not a port (set {LISTEN_ENABLED}=\"false\" to keep the listener closed)"
            ))
        })
    }
}

/// The HTTPS listener's TLS material for `runtime_dir`: a dev instance's certificate made and checked daily, the
/// certificates of `runtime/cert` and the settings that serve them. Any other instance's store makes the self-signed
/// certificate (for `localhost` and the loopback addresses alone) when a pass finds HTTPS's switch on ([`CertStore::switch`]), not here,
/// so a server whose HTTPS is off writes no key. With no certificate at all (the self-signed one could not be made, or
/// a certificate file there does not load) the listener binds only while ACME wants it (`crate::listeners`), so a name
/// with no certificate gets no HTTPS.
pub(crate) fn material(runtime_dir: &Path) -> Result<Material, Error> {
    material_on(runtime_dir, moqui_core::context::conf_env::instance_purpose() == "dev")
}

/// [`material`] on an instance that is a dev one (`dev`), or not.
fn material_on(runtime_dir: &Path, dev: bool) -> Result<Material, Error> {
    let dir = runtime_dir.join("cert");
    if dev {
        if let Err(err) = ensure_dev_cert(&dir) {
            tracing::warn!(
                "Could not generate a development certificate in {}: {err}",
                dir.display()
            );
        }
        check_daily(&dir, "the development certificate", ensure_dev_cert);
    }
    // a dev instance's store has no self-signed certificate: one an earlier production run left is not served if the
    // development certificate could not be made
    let certs = Arc::new(if dev {
        CertStore::new(dir)
    } else {
        CertStore::serving(dir)
    });
    #[cfg(feature = "lan")]
    let lan = Arc::new(crate::lan::LanCert::default());
    #[cfg(feature = "lan")]
    let config = config_on(Arc::new(crate::lan::WebCerts {
        inner: Arc::clone(&certs) as Arc<dyn ResolvesServerCert>,
        lan: Arc::clone(&lan),
    }))?;
    #[cfg(not(feature = "lan"))]
    let config = server_config(Arc::clone(&certs))?;
    Ok(Material {
        config: Arc::new(config),
        grpc_config: Arc::new(config_on(certs.without_self_signed())?),
        certs,
        #[cfg(feature = "lan")]
        lan,
    })
}

/// The port the HTTPS listener binds at the start, for the port check: its port while it is on, since a certificate
/// is there by then (a dev instance makes its own, any other a self-signed one when it has none, in the web pass).
pub(crate) fn planned_port(listen: &Listen) -> Result<Option<u16>, Error> {
    listen.port()
}

/// The listener's TLS settings on `store`, which may be shared: an edge node's link (ALPN `moqui-edge/1`) has settings
/// of its own on the same certificates, chosen by the ClientHello before the handshake (`edge_link`), so a browser is
/// never asked for a client certificate. ALPN offers `h2` then `http/1.1` ([`web_alpn`]); the connection is served as
/// the protocol the handshake chose (`crate::http::serve`).
// with `lan` the HTTPS listener's own goes through the LAN path's resolver ([`material`]): TURN's and XMPP's TLS and
// the tests use this one
#[cfg_attr(all(feature = "lan", not(any(feature = "rtc", feature = "xmpp"))), allow(dead_code))]
pub(crate) fn server_config(store: impl Into<Arc<CertStore>>) -> Result<rustls::ServerConfig, Error> {
    let store: Arc<CertStore> = store.into();
    config_on(store)
}

/// [`server_config`] on any resolver of the store's certificates (its own only: [`CertStore::without_self_signed`]).
fn config_on(store: Arc<dyn ResolvesServerCert>) -> Result<rustls::ServerConfig, Error> {
    config_with(store, tls12_enabled())
}

/// [`config_on`] with TLS 1.2 beside 1.3 (rustls's default versions) or TLS 1.3 alone.
fn config_with(store: Arc<dyn ResolvesServerCert>, tls12: bool) -> Result<rustls::ServerConfig, Error> {
    let versions: &[&rustls::SupportedProtocolVersion] = if tls12 {
        rustls::DEFAULT_VERSIONS
    } else {
        &[&rustls::version::TLS13]
    };
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(versions)
        .map_err(|err| Error::new(format!("could not set up the HTTPS listener: {err}")))?
        .with_no_client_auth()
        .with_cert_resolver(store);
    config.alpn_protocols = web_alpn(http2_enabled());
    // the server's order, the provider's (AES-256-GCM first), not the client's: a client that lists AES-128-GCM first
    // still gets AES-256-GCM when it offers both (SEC-WEB-88, ASVS v5.0.0-12.1.2)
    config.ignore_client_order = true;
    Ok(config)
}

/// The webroot webapp's `tls12`: TLS 1.2 beside 1.3 on the HTTPS listener and on TURN's and XMPP's TLS, which take its
/// settings; on unless `false`. TLS 1.2 has no hybrid post-quantum key exchange, so with it off no connection is
/// without one a client could have asked for.
pub(crate) fn tls12_enabled() -> bool {
    !moqui_core::context::conf_env::webroot_setting("tls12").eq_ignore_ascii_case("false")
}

/// The webroot webapp's `http2`: HTTP/2 on the HTTPS listener, on unless `false`.
pub(crate) fn http2_enabled() -> bool {
    !moqui_core::context::conf_env::webroot_setting("http2").eq_ignore_ascii_case("false")
}

/// The HTTPS listener's ALPN: `h2` first when `http2`, then `http/1.1`. A client that offers none gets HTTP/1.1.
pub(crate) fn web_alpn(http2: bool) -> Vec<Vec<u8>> {
    if http2 {
        vec![b"h2".to_vec(), b"http/1.1".to_vec()]
    } else {
        vec![b"http/1.1".to_vec()]
    }
}

/// The pairs in the directory by lowercase name, as of `read`. Lookups never touch the file system, so a name a
/// client makes up costs no file access and no memory.
struct Index {
    pairs: HashMap<String, Pair>,
    /// The self-signed pair, apart from the others so no client gets it by its name; read only by a store that serves
    /// it ([`CertStore::serving`]).
    self_signed: Option<Pair>,
    read: Instant,
}

impl Index {
    /// Whether a pair other than the self-signed one loads: then the self-signed one gives way.
    fn has_own(&self) -> bool {
        self.pairs.values().any(|pair| pair.loaded.is_some())
    }

    /// The pair of the first of `server_name`'s candidates that has one loaded.
    fn own(&self, server_name: Option<&str>) -> Option<Arc<CertifiedKey>> {
        candidates(server_name)
            .iter()
            .find_map(|name| self.pairs.get(name)?.loaded.clone())
    }

    /// Whether the self-signed pair loads.
    fn self_signed_loads(&self) -> bool {
        self.self_signed.as_ref().is_some_and(|pair| pair.loaded.is_some())
    }

    /// The self-signed certificate for a handshake that asked for `server_name` and found no pair of its own: while it
    /// loads, for every name while no other pair loads, and always for a client that sends no name (a probe by IP
    /// address), which is then shown none of the names of the pairs of its own.
    fn fallback(&self, server_name: Option<&str>) -> Option<Arc<CertifiedKey>> {
        let named = server_name.is_some_and(|name| !name.trim().is_empty());
        if named && self.has_own() {
            return None;
        }
        self.self_signed.as_ref()?.loaded.clone()
    }
}

/// What the HTTPS listener's certificates serve now (plans/archive/Runtime-Config.md §3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Serves {
    /// No pair loads: the listener stands by until ACME wants it.
    Nothing,
    /// The self-signed certificate alone, for every name.
    SelfSigned,
    /// A certificate installed or set up with ACME: each name gets its own, and one with none is refused; a client that
    /// sends no name gets the self-signed one, while it loads, unless a `default` pair answers it.
    Certificates,
}

struct Pair {
    cert: PathBuf,
    /// The key file; empty for a key held in memory.
    key: PathBuf,
    stamp: Stamp,
    /// SHA-256 of a key held in memory, to notice a new one.
    held: Option<[u8; 32]>,
    /// `None` when the files have never loaded.
    loaded: Option<Arc<CertifiedKey>>,
}

/// Modification time and length of the certificate and key files, to notice a renewal.
type Stamp = [Option<(SystemTime, u64)>; 2];

pub(crate) struct CertStore {
    dir: PathBuf,
    /// The self-signed certificate, which answers while no other pair loads: the HTTPS listener's store only.
    self_signed: Option<Arc<SelfSignedPlan>>,
    index: RwLock<Arc<Index>>,
    /// Held by the one handshake that reads the directory again; the others use the index they have.
    refreshing: Mutex<()>,
    last_miss_warning: Mutex<Option<Instant>>,
}

/// How the HTTPS listener's store makes its self-signed certificate: whether HTTPS's switch was on at the last pass, the
/// daily check, started the first time it is made, and whether the directory took a write (a read-only one, such as a
/// mounted secret, is told once).
struct SelfSignedPlan {
    on: AtomicBool,
    unwritable: AtomicBool,
    daily: Once,
}

impl std::fmt::Debug for CertStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertStore")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl CertStore {
    /// The certificates of `dir` by name, without the self-signed one: XMPP's, TURN's, SMTP's, a dev instance's HTTPS
    /// and the checks'.
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self::with(dir, None)
    }

    /// The HTTPS listener's certificates of `dir` on an instance that is not a dev one: by name, and the self-signed
    /// one, made while HTTPS's switch is on ([`CertStore::switch`]), for every name while no other pair
    /// loads (plans/archive/Runtime-Config.md §3.3).
    pub(crate) fn serving(dir: PathBuf) -> Self {
        Self::with(
            dir,
            Some(Arc::new(SelfSignedPlan {
                on: AtomicBool::new(false),
                unwritable: AtomicBool::new(false),
                daily: Once::new(),
            })),
        )
    }

    fn with(dir: PathBuf, self_signed: Option<Arc<SelfSignedPlan>>) -> Self {
        let index = scan(&dir, None, self_signed.is_some());
        Self {
            dir,
            self_signed,
            index: RwLock::new(Arc::new(index)),
            refreshing: Mutex::new(()),
            last_miss_warning: Mutex::new(None),
        }
    }

    /// HTTPS's switch as a pass reads it, before the pass asks what the store serves: when it turns on, and while it
    /// is on without the self-signed certificate loaded (none made yet, one removed, or a certificate of its own that
    /// has come to load since), the self-signed certificate is made ([`ensure_self_signed`]), and from the first time
    /// on it is checked daily while the switch stays on. Off, nothing is made. A store without the self-signed
    /// certificate does nothing. Call it on a plain thread: it may write files.
    pub(crate) fn switch(&self, on: bool) {
        let Some(plan) = &self.self_signed else {
            return;
        };
        let was = plan.on.swap(on, Ordering::SeqCst);
        if !on || (was && self.index().self_signed_loads()) {
            return;
        }
        plan.daily.call_once(|| {
            let plan = Arc::clone(plan);
            check_daily(&self.dir, "the self-signed certificate", move |dir| {
                if plan.on.load(Ordering::SeqCst) && !plan.unwritable.load(Ordering::SeqCst) {
                    ensure_self_signed(dir).map(|_| ())
                } else {
                    Ok(())
                }
            });
        });
        // a directory that took no write (a read-only mount of the certificates) is told once, not at every pass
        if plan.unwritable.load(Ordering::SeqCst) {
            return;
        }
        let outcome = ensure_self_signed(&self.dir);
        if outcome.as_ref().is_err() && !writable(&self.dir) {
            plan.unwritable.store(true, Ordering::SeqCst);
            tracing::warn!(
                "{} takes no write (a read-only mount?): no self-signed certificate is made there, so HTTPS answers only \
                 the names of its own certificates and refuses a client that sends no name",
                self.dir.display()
            );
            return;
        }
        let mut own = false;
        if matches!(outcome, Ok(SelfSigned::Made | SelfSigned::Kept)) {
            // read now, not at the next re-read: this pass serves it
            let index = Arc::clone(&sync::read(&self.index));
            let fresh = Arc::new(scan(&self.dir, Some(&index), true));
            own = fresh.has_own();
            *sync::write(&self.index) = fresh;
        }
        log_self_signed(&self.dir, outcome, own);
    }

    /// What the store serves, as of the last read (at most [`RECHECK`] old). It reads the directory again when that is
    /// older: call it off an async thread.
    pub(crate) fn serves(&self) -> Serves {
        let index = self.index();
        if index.has_own() {
            Serves::Certificates
        } else if index.self_signed_loads() {
            Serves::SelfSigned
        } else {
            Serves::Nothing
        }
    }

    /// The certificate for a requested name, or `None` (the handshake then fails): its own, else the self-signed one
    /// while no other pair loads, or for a client that sends no name ([`Index::fallback`]).
    fn lookup(&self, server_name: Option<&str>) -> Option<Arc<CertifiedKey>> {
        let index = self.index();
        index.own(server_name).or_else(|| index.fallback(server_name))
    }

    /// The store's own certificate for `name`, never the self-signed one: what XMPP federation presents to another
    /// server as its domain's (`xmpp/s2s.rs`), looked up at each handshake so a renewed one is taken.
    #[cfg(feature = "xmpp")]
    pub(crate) fn own_for(&self, name: &str) -> Option<Arc<CertifiedKey>> {
        self.index().own(Some(name))
    }

    /// The store's certificates without the self-signed one, for an edge node's pairing, which a self-signed
    /// certificate does not count for (plans/archive/Runtime-Config.md §3.3), and gRPC's own port: a name with none of its
    /// own, and a client that sends none with no `default` pair, is refused.
    pub(crate) fn without_self_signed(self: &Arc<Self>) -> Arc<dyn ResolvesServerCert> {
        Arc::new(OwnOnly(Arc::clone(self)))
    }

    /// The certificate for a requested name, else for `fallback`, else `default`.
    #[cfg(feature = "inbound-smtp")]
    fn lookup_or(&self, server_name: Option<&str>, fallback: &str) -> Option<Arc<CertifiedKey>> {
        let index = self.index();
        let mut names = candidates(server_name);
        names.retain(|name| name != "default");
        names.extend(candidates(Some(fallback)));
        names.iter().find_map(|name| index.pairs.get(name)?.loaded.clone())
    }

    fn index(&self) -> Arc<Index> {
        let index = Arc::clone(&sync::read(&self.index));
        if index.read.elapsed() < RECHECK {
            return index;
        }
        let _refreshing = match self.refreshing.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return index,
        };
        // Another handshake may have just read it.
        let index = Arc::clone(&sync::read(&self.index));
        if index.read.elapsed() < RECHECK {
            return index;
        }
        let fresh = Arc::new(scan(&self.dir, Some(&index), self.self_signed.is_some()));
        *sync::write(&self.index) = Arc::clone(&fresh);
        fresh
    }

    fn log_miss(&self, name: &str) {
        let mut last = sync::lock(&self.last_miss_warning);
        if last.is_some_and(|at| at.elapsed() < MISS_WARNING_EVERY) {
            tracing::debug!(
                "No certificate in {} for {name}; refusing the TLS handshake",
                self.dir.display()
            );
        } else {
            *last = Some(Instant::now());
            tracing::warn!(
                "No certificate in {} for {name}; refusing the TLS handshake (others in the next minute are logged at debug)",
                self.dir.display()
            );
        }
    }

    /// Read the directory again now, however recent the last read: a key just held in memory ([`hold_key`]) counts at
    /// once, as the start needs (`crate::acme::load`). It reads the directory: call it off an async thread.
    #[cfg(feature = "axum")]
    pub(crate) fn read_again(&self) {
        let _refreshing = sync::lock(&self.refreshing);
        let index = Arc::clone(&sync::read(&self.index));
        *sync::write(&self.index) = Arc::new(scan(&self.dir, Some(&index), self.self_signed.is_some()));
    }
}

impl ResolvesServerCert for CertStore {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let name = hello.server_name();
        let found = self.lookup(name);
        if found.is_none() {
            self.log_miss(name.unwrap_or("(no server name)"));
        }
        found
    }
}

/// A store's own certificates, never the self-signed one ([`CertStore::without_self_signed`]).
#[derive(Debug)]
struct OwnOnly(Arc<CertStore>);

impl ResolvesServerCert for OwnOnly {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let name = hello.server_name();
        let found = self.0.index().own(name);
        if found.is_none() {
            self.0.log_miss(name.unwrap_or("(no server name)"));
        }
        found
    }
}

/// The SMTP listener's TLS (STARTTLS): the explicit `cert_file` and `key_file` (absolute, or under the runtime
/// directory), or else `runtime/cert` by the name the client asks for or `hostname`. No ALPN. With no certificate it is
/// an error, and the listener does not start: STARTTLS that cannot finish would leave the mail unprotected.
#[cfg(feature = "inbound-smtp")]
pub(crate) fn smtp_server_config(
    runtime_dir: &Path,
    hostname: &str,
    cert_file: &str,
    key_file: &str,
) -> Result<rustls::ServerConfig, Error> {
    let resolver: Arc<dyn ResolvesServerCert> = if cert_file.is_empty() && key_file.is_empty() {
        let dir = runtime_dir.join("cert");
        if moqui_core::context::conf_env::instance_purpose() == "dev" {
            if let Err(err) = ensure_dev_cert(&dir) {
                tracing::warn!(
                    "Could not generate a development certificate in {}: {err}",
                    dir.display()
                );
            }
        }
        let store = CertStore::new(dir.clone());
        if store.lookup_or(None, hostname).is_none() {
            return Err(Error::new(format!(
                "no certificate for {hostname} or default in {}; add {hostname}.crt and {hostname}.key there, or set \
                 smtp-server tls-cert-file and tls-key-file",
                dir.display()
            )));
        }
        Arc::new(SmtpCerts {
            store,
            hostname: hostname.to_string(),
        })
    } else {
        if cert_file.is_empty() || key_file.is_empty() {
            return Err(Error::new(
                "smtp-server tls-cert-file and tls-key-file are set together or not at all",
            ));
        }
        let path = |file: &str| {
            let file = file.strip_prefix("runtime://").unwrap_or(file);
            let path = Path::new(file);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                runtime_dir.join(path)
            }
        };
        Arc::new(FilePair::new(path(cert_file), path(key_file))?)
    };
    rustls::ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|err| Error::new(format!("could not set up the SMTP listener's TLS: {err}")))
        .map(|builder| builder.with_no_client_auth().with_cert_resolver(resolver))
}

/// `runtime/cert` for the SMTP listener: the name asked for, then the listener's hostname.
#[cfg(feature = "inbound-smtp")]
#[derive(Debug)]
struct SmtpCerts {
    store: CertStore,
    hostname: String,
}

#[cfg(feature = "inbound-smtp")]
impl ResolvesServerCert for SmtpCerts {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let name = hello.server_name();
        let found = self.store.lookup_or(name, &self.hostname);
        if found.is_none() {
            self.store.log_miss(name.unwrap_or(&self.hostname));
        }
        found
    }
}

/// A certificate and key by path, read again (at most every [`RECHECK`]) when a file changed; a change that does not
/// load keeps serving the pair loaded before.
#[cfg(feature = "inbound-smtp")]
#[derive(Debug)]
struct FilePair {
    cert: PathBuf,
    key: PathBuf,
    loaded: RwLock<Loaded>,
}

#[cfg(feature = "inbound-smtp")]
#[derive(Debug)]
struct Loaded {
    stamp: Stamp,
    checked: Instant,
    key: Arc<CertifiedKey>,
}

#[cfg(feature = "inbound-smtp")]
impl FilePair {
    fn new(cert: PathBuf, key: PathBuf) -> Result<Self, Error> {
        let stamp = [stamp(&cert), stamp(&key)];
        let loaded = read_certified_key(&cert, &KeyFrom::File(key.clone()))?;
        Ok(Self {
            cert,
            key,
            loaded: RwLock::new(Loaded {
                stamp,
                checked: Instant::now(),
                key: Arc::new(loaded),
            }),
        })
    }

    fn current(&self) -> Arc<CertifiedKey> {
        {
            let loaded = sync::read(&self.loaded);
            if loaded.checked.elapsed() < RECHECK {
                return Arc::clone(&loaded.key);
            }
        }
        let mut loaded = sync::write(&self.loaded);
        if loaded.checked.elapsed() >= RECHECK {
            loaded.checked = Instant::now();
            let stamp = [stamp(&self.cert), stamp(&self.key)];
            if stamp != loaded.stamp {
                loaded.stamp = stamp;
                match read_certified_key(&self.cert, &KeyFrom::File(self.key.clone())) {
                    Ok(key) => {
                        tracing::info!(
                            "The SMTP listener serves the changed certificate {}",
                            self.cert.display()
                        );
                        loaded.key = Arc::new(key);
                    }
                    Err(err) => tracing::warn!(
                        "Certificate {} is not usable: {err}; still serving the one loaded before",
                        self.cert.display()
                    ),
                }
            }
        }
        Arc::clone(&loaded.key)
    }
}

#[cfg(feature = "inbound-smtp")]
impl ResolvesServerCert for FilePair {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current())
    }
}

/// The names to try for a requested host, best first.
fn candidates(server_name: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    let host = server_name
        .map(|name| name.trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default();
    if !host.is_empty() {
        let parent = host
            .split_once('.')
            .map(|(_, parent)| parent.to_string())
            .filter(|parent| parent.contains('.'));
        names.push(host);
        if let Some(parent) = parent {
            names.push(format!("_wildcard.{parent}"));
            names.push(parent);
        }
    }
    names.push("default".to_string());
    names
}

/// The pairs in `dir`, with the self-signed one apart when `self_signed`. One whose files are unchanged since
/// `previous` keeps its loaded key without a read, and one whose files changed but do not load keeps the key loaded
/// before.
fn scan(dir: &Path, previous: Option<&Index>, self_signed: bool) -> Index {
    let mut pairs = HashMap::new();
    for name in pair_names(dir) {
        let Some((cert, from)) = find_pair(dir, &name) else {
            continue;
        };
        // a key file the dev issuer wrote for its loopback leaves is no key for the seal (dev_issuer's module doc), as
        // the self-signed one below is not: only another key file is named in the warning
        if let KeyFrom::File(key) = &from {
            let dev_leaf = std::fs::read_to_string(key).is_ok_and(|pem| dev_issuer::manages_key(dir, &pem));
            if !dev_leaf {
                warn_key_file(key, &name);
            }
        }
        let name = name.to_ascii_lowercase();
        let before = previous.and_then(|index| index.pairs.get(&name));
        pairs.insert(name, load_pair(cert, &from, before));
    }
    // its key is a file, written by this server with mode 0600 and named in no warning: a placeholder no client
    // trusts, which a certificate installed or set up with ACME replaces, not a key to keep in the seal
    let self_signed = self_signed
        .then(|| find_files(dir, SELF_SIGNED))
        .flatten()
        .map(|(cert, key)| {
            let before = previous.and_then(|index| index.self_signed.as_ref());
            load_pair(cert, &KeyFrom::File(key), before)
        });
    Index {
        pairs,
        self_signed,
        read: Instant::now(),
    }
}

/// The pair of `cert` and its key `from`: as `before` when its files are unchanged, else read now, keeping the key
/// `before` loaded when the files changed but do not load.
fn load_pair(cert: PathBuf, from: &KeyFrom, before: Option<&Pair>) -> Pair {
    let (key, held) = match from {
        KeyFrom::File(key) => (key.clone(), None),
        KeyFrom::Held(pem) => (PathBuf::new(), Some(sha2::Sha256::digest(pem.as_bytes()).into())),
    };
    let stamp = [stamp(&cert), stamp(&key)];
    let loaded = match before {
        Some(before) if before.stamp == stamp && before.cert == cert && before.key == key && before.held == held => {
            before.loaded.clone()
        }
        _ => match read_certified_key(&cert, from) {
            Ok(loaded) => Some(Arc::new(loaded)),
            Err(err) => {
                let kept = before.and_then(|before| before.loaded.clone());
                let serving = if kept.is_some() {
                    "; still serving the one loaded before"
                } else {
                    ""
                };
                tracing::warn!("Certificate {} is not usable: {err}{serving}", cert.display());
                kept
            }
        },
    };
    Pair {
        cert,
        key,
        stamp,
        held,
        loaded,
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// The names in `dir` that may have a pair: each `<name>.key`, `<name>-key.pem`, certificate file and subdirectory.
/// The self-signed pair is not among them ([`SELF_SIGNED`]): it is no name's own.
fn pair_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            if file == "dev-ca" || file.starts_with(".dev-ca") {
                return None;
            }
            let name = if entry.path().is_dir() {
                file
            } else {
                file.strip_suffix(".key")
                    .or_else(|| file.strip_suffix("-key.pem"))
                    .or_else(|| {
                        CERT_EXTENSIONS
                            .iter()
                            .find_map(|extension| file.strip_suffix(&format!(".{extension}")))
                    })?
                    .to_string()
            };
            (!name.eq_ignore_ascii_case(SELF_SIGNED)).then_some(name)
        })
        .collect::<HashSet<String>>()
        .into_iter()
        .collect()
}

/// The private keys held in memory by certificate directory and lower-case name: an ACME certificate's, from its
/// encrypted row, which is never written to the directory.
static HELD: LazyLock<RwLock<HeldKeys>> = LazyLock::new(RwLock::default);

/// The held keys' PEMs by directory and name.
type HeldKeys = HashMap<(PathBuf, String), zeroize::Zeroizing<String>>;

/// The slot of `dir`'s pair `name` in [`HELD`]: the directory as the file system resolves it (one spelling may go through
/// a link, as `/var` does on macOS), the name in lower case.
fn held_slot(dir: &Path, name: &str) -> (PathBuf, String) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    (dir, name.to_ascii_lowercase())
}

/// Drop every key held in memory: the seal drops the keys (plans/archive/Sealed-Secrets.md §3.5); the next unsealed start's
/// ACME sync holds them again from their rows. The operator gate is the only caller, and it is Unix.
#[cfg(all(unix, feature = "axum", any(feature = "postgres", feature = "mysql")))]
pub(crate) fn drop_held_keys() {
    sync::write(&HELD).clear();
}

/// Hold `key_pem` as the key of `dir`'s pair `name` (whose certificate is a file there), or with `None` drop it.
pub(crate) fn hold_key(dir: &Path, name: &str, key_pem: Option<&str>) {
    let slot = held_slot(dir, name);
    match key_pem {
        Some(pem) => {
            sync::write(&HELD).insert(slot, zeroize::Zeroizing::new(pem.to_string()));
        }
        None => {
            sync::write(&HELD).remove(&slot);
        }
    }
}

/// The key of `dir`'s pair `name` that is not a file: held ([`hold_key`]), else the secret `tls-key/<name>` an operator
/// put.
fn held_key(dir: &Path, name: &str) -> Option<zeroize::Zeroizing<String>> {
    let slot = held_slot(dir, name);
    if let Some(held) = sync::read(&HELD).get(&slot) {
        return Some(held.clone());
    }
    moqui_core::seal::secrets::named(&format!("{}{name}", moqui_core::seal::secrets::TLS_KEY_PREFIX))
}

/// Where a pair's key is.
pub(crate) enum KeyFrom {
    File(PathBuf),
    Held(zeroize::Zeroizing<String>),
}

impl KeyFrom {
    /// The key's PEM.
    pub(crate) fn read(&self) -> Result<zeroize::Zeroizing<Vec<u8>>, Error> {
        match self {
            Self::File(key) => std::fs::read(key)
                .map(zeroize::Zeroizing::new)
                .map_err(|err| Error::new(format!("could not read {}: {err}", key.display()))),
            Self::Held(pem) => Ok(zeroize::Zeroizing::new(pem.as_bytes().to_vec())),
        }
    }
}

/// The certificate and key of `name` in `dir`: a pair of files in any layout ([`find_files`]), else a certificate file
/// whose key is held in memory ([`held_key`]).
pub(crate) fn find_pair(dir: &Path, name: &str) -> Option<(PathBuf, KeyFrom)> {
    if let Some((cert, key)) = find_files(dir, name) {
        return Some((cert, KeyFrom::File(key)));
    }
    let cert = certificate_file(dir, name)?;
    Some((cert, KeyFrom::Held(held_key(dir, name)?)))
}

/// The certificate file of `name` in `dir` in any layout, whether or not its key is there.
fn certificate_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let sub = dir.join(name);
    ["fullchain.pem", "cert.pem"]
        .iter()
        .map(|file| sub.join(file))
        .chain(
            CERT_EXTENSIONS
                .iter()
                .map(|extension| dir.join(format!("{name}.{extension}"))),
        )
        .find(|path| path.is_file())
}

/// Whether `dir` holds a certificate other than the self-signed one, in any layout, whether or not its key is there or
/// loads: an ACME certificate's key is held in memory only once the server reads its row, after the TLS material is
/// built, and one an operator put with `moqui operator secret put` only while the seal is open. A file named as a
/// certificate that holds none (`dhparam.pem`, a key) does not count.
pub(crate) fn has_certificate_file(dir: &Path) -> bool {
    pair_names(dir).iter().any(|name| {
        certificate_file(dir, name)
            .and_then(|cert| std::fs::read(cert).ok())
            .is_some_and(|bytes| {
                bytes
                    .windows(CERTIFICATE_PEM.len())
                    .any(|window| window == CERTIFICATE_PEM)
            })
    })
}

/// What starts a PEM certificate.
const CERTIFICATE_PEM: &[u8] = b"-----BEGIN CERTIFICATE-----";

/// What [`ensure_self_signed`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelfSigned {
    /// Made now: there was none, it did not load, or it was near its end.
    Made,
    /// The one made before loads and has time left.
    Kept,
    /// The directory has a certificate file of its own and none loads (an ACME certificate before its key is held,
    /// a file that does not load): the listener stands by for it, rather than answer every name with a self-signed
    /// one; a self-signed one made before is left as it is.
    NotNeeded,
}

/// Make the self-signed certificate in `dir` (`runtime/cert`), so the HTTPS listener of an instance that is not a dev
/// one answers at its first start (plans/archive/Runtime-Config.md §3.3, §6) and a client that sends no name (a probe by IP
/// address) is answered beside the certificates of its own, or again when the one made before does not load or is
/// within [`SELF_SIGNED_RENEW_DAYS`] of its end; not while a certificate file of its own is there and none loads
/// ([`SelfSigned::NotNeeded`]). It names `localhost` and the loopback addresses alone, for [`SELF_SIGNED_DAYS`]: no
/// client trusts it, so a real name helps none, and a scan of the address that is answered with it learns no name the
/// server serves (an origin behind a CDN or an edge node stays unlinked to its domain), nor the machine's own. Its key is a new P-256 key written with
/// mode 0600 and never logged. Beside a certificate installed or set up with ACME it is renewed the same way, and
/// answers every name again if that certificate goes, rather than leave the listener standing by.
pub(crate) fn ensure_self_signed(dir: &Path) -> Result<SelfSigned, Error> {
    ensure_self_signed_at(dir, SystemTime::now())
}

/// [`ensure_self_signed`] as of `now`.
fn ensure_self_signed_at(dir: &Path, now: SystemTime) -> Result<SelfSigned, Error> {
    if has_certificate_file(dir) && !own_pair_loads(dir) {
        return Ok(SelfSigned::NotNeeded);
    }
    let renew_from = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
        + SELF_SIGNED_RENEW_DAYS * DAY_SECONDS;
    let kept = find_files(dir, SELF_SIGNED).is_some_and(|(cert, key)| {
        read_certified_key(&cert, &KeyFrom::File(key)).is_ok_and(|loaded| {
            loaded
                .cert
                .first()
                .and_then(|leaf| moqui_lib::certificate::not_after(leaf))
                .and_then(|not_after| u64::try_from(not_after).ok())
                .is_some_and(|not_after| not_after > renew_from)
        })
    });
    if kept {
        return Ok(SelfSigned::Kept);
    }
    make_self_signed(dir, now)?;
    Ok(SelfSigned::Made)
}

/// Write a new self-signed certificate and key into `dir`, each staged beside its place and renamed into it.
fn make_self_signed(dir: &Path, now: SystemTime) -> Result<(), Error> {
    use rcgen::{
        CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose, SanType,
    };
    let fail =
        |what: &str, err: &dyn std::fmt::Display| Error::new(format!("the self-signed certificate's {what}: {err}"));
    moqui_lib::private_fs::create_dir_all(dir)
        .map_err(|err| Error::new(format!("could not make {}: {err}", dir.display())))?;
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|err| fail("key", &err))?;
    let mut params = CertificateParams::default();
    params.not_before = (now - Duration::from_secs(300)).into();
    params.not_after = (now + Duration::from_secs(SELF_SIGNED_DAYS * DAY_SECONDS)).into();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, SELF_SIGNED_SUBJECT);
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let localhost = "localhost".try_into().map_err(|err| fail("name", &err))?;
    params.subject_alt_names = vec![
        SanType::DnsName(localhost),
        SanType::IpAddress(std::net::Ipv4Addr::LOCALHOST.into()),
        SanType::IpAddress(std::net::Ipv6Addr::LOCALHOST.into()),
    ];
    let cert = params.self_signed(&key).map_err(|err| fail("signing", &err))?;
    let key_pem = zeroize::Zeroizing::new(pem("PRIVATE KEY", &key.serialize_der()));
    // the key first: a read between the two renames finds a pair that does not match and keeps the one it had
    publish(&dir.join(format!("{SELF_SIGNED}.key")), &key_pem)?;
    publish(&dir.join(format!("{SELF_SIGNED}.crt")), &pem("CERTIFICATE", cert.der()))
}

/// Whether `dir` takes a new file now: a staging file is made and removed. A read-only mount (a Kubernetes secret)
/// does not.
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".{SELF_SIGNED}.probe-{}", std::process::id()));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

/// Write `text` to a staging file of mode 0600 beside `path` ([`write_private`]) and rename it over `path`, which
/// replaces a file or link there without following it.
fn publish(path: &Path, text: &str) -> Result<(), Error> {
    let mut staged = path.as_os_str().to_owned();
    staged.push(".new");
    let staged = PathBuf::from(staged);
    write_private(&staged, text)?;
    std::fs::rename(&staged, path).map_err(|err| {
        let _ = std::fs::remove_file(&staged);
        Error::new(format!("could not write {}: {err}", path.display()))
    })
}

/// Log what [`ensure_self_signed`] did in `dir`, where a certificate of its own loads when `own`.
fn log_self_signed(dir: &Path, outcome: Result<SelfSigned, Error>, own: bool) {
    match outcome {
        Ok(SelfSigned::Made) if own => tracing::info!(
            "Made the self-signed certificate in {} ({SELF_SIGNED}.crt), which HTTPS serves only to a client that sends \
             no name, such as a health check by IP address; each name with a certificate of its own gets that one",
            dir.display()
        ),
        Ok(SelfSigned::Kept) if own => tracing::debug!(
            "The self-signed certificate in {} answers clients that send no name",
            dir.display()
        ),
        Ok(SelfSigned::Made) => tracing::info!(
            "No certificate in {}: made a self-signed one ({SELF_SIGNED}.crt), which HTTPS serves until a certificate is \
             installed there or a name is set up with ACME (System › Certificates); browsers warn of it",
            dir.display()
        ),
        Ok(SelfSigned::Kept) => tracing::info!(
            "No certificate in {}: the self-signed one ({SELF_SIGNED}.crt) serves HTTPS until one is installed or set \
             up with ACME",
            dir.display()
        ),
        Ok(SelfSigned::NotNeeded) => {}
        Err(err) => tracing::warn!(
            "Could not make a self-signed certificate in {}: {err}; HTTPS stands by until a certificate is there",
            dir.display()
        ),
    }
}

/// Name a key file once in a warning: a usable key on disk, which `operator secret put` takes in its place.
fn warn_key_file(key: &Path, name: &str) {
    static WARNED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    if sync::lock(&WARNED).insert(key.to_path_buf()) {
        tracing::warn!(
            "TLS key file {} is a usable key on disk: put it with `moqui operator secret put {}{name} --file {}` and \
             remove the file (plans/archive/Sealed-Secrets.md S4)",
            key.display(),
            moqui_core::seal::secrets::TLS_KEY_PREFIX,
            key.display()
        );
    }
}

/// The certificate and key files for `name`, in any of the layouts.
pub(crate) fn find_files(dir: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    let key = dir.join(format!("{name}.key"));
    if key.is_file() {
        return CERT_EXTENSIONS
            .iter()
            .map(|extension| dir.join(format!("{name}.{extension}")))
            .find(|cert| cert.is_file())
            .map(|cert| (cert, key));
    }
    let key = dir.join(format!("{name}-key.pem"));
    let cert = dir.join(format!("{name}.pem"));
    if key.is_file() && cert.is_file() {
        return Some((cert, key));
    }
    let sub = dir.join(name);
    if sub.is_dir() {
        let cert = ["fullchain.pem", "cert.pem"]
            .iter()
            .map(|f| sub.join(f))
            .find(|p| p.is_file())?;
        let key = ["privkey.pem", "key.pem"]
            .iter()
            .map(|f| sub.join(f))
            .find(|p| p.is_file())?;
        return Some((cert, key));
    }
    None
}

fn read_certified_key(cert: &Path, key: &KeyFrom) -> Result<CertifiedKey, Error> {
    let cert_bytes =
        std::fs::read(cert).map_err(|err| Error::new(format!("could not read {}: {err}", cert.display())))?;
    let chain = CertificateDer::pem_slice_iter(&cert_bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| Error::new(format!("{} has no usable PEM certificate: {err}", cert.display())))?;
    if chain.is_empty() {
        return Err(Error::new(format!("{} has no PEM certificate", cert.display())));
    }
    let key_bytes = key.read()?;
    let der = PrivateKeyDer::from_pem_slice(&key_bytes).map_err(|err| {
        Error::new(format!(
            "the key of {} has no usable PEM private key: {err}",
            cert.display()
        ))
    })?;
    CertifiedKey::from_der(chain, der, &aws_lc_rs::default_provider())
        .map_err(|err| Error::new(format!("{} does not match its key: {err}", cert.display())))
}

/// The leaf certificate of each pair in `dir` and when it expires, for the resource readings
/// (`moqui_core::context::resources`): a pair whose certificate does not read, or has no date this reads, is left out,
/// and so is the self-signed one ([`pair_names`]), which this server renews itself: no expiry alert for it.
pub(crate) fn certificate_expiries(dir: &Path) -> Vec<moqui_core::context::resources::Certificate> {
    let mut found = Vec::new();
    for name in pair_names(dir) {
        let Some((cert, _)) = find_pair(dir, &name) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&cert) else {
            continue;
        };
        let leaf = CertificateDer::pem_slice_iter(&bytes).next().and_then(Result::ok);
        if let Some(not_after) = leaf.and_then(|leaf| moqui_lib::certificate::not_after(&leaf)) {
            found.push(moqui_core::context::resources::Certificate { name, not_after });
        }
    }
    found
}

/// The pair in `dir` a handshake asking for `name` would be served, for System › Certificates: which pair (the name
/// itself, its wildcard or `default`), its files and its leaf, or why it does not load.
#[cfg(feature = "axum")]
#[derive(Clone)]
pub(crate) struct Served {
    /// The pair's name: `name` itself, `_wildcard.<parent>` or `<parent>`, or `default`.
    pub pair: String,
    pub cert: PathBuf,
    pub key: PathBuf,
    /// The leaf certificate, when the pair loads.
    pub leaf: Option<CertificateDer<'static>>,
    /// Why the pair does not load, when it does not; the listener then refuses the name.
    pub problem: Option<String>,
}

/// The pair of its own a handshake for `name` is served (the self-signed one is no name's own: [`self_signed_for`]).
#[cfg(feature = "axum")]
pub(crate) fn served_for(dir: &Path, name: &str) -> Option<Served> {
    candidates(Some(name))
        .into_iter()
        .filter(|pair| !pair.eq_ignore_ascii_case(SELF_SIGNED))
        .find_map(|pair| {
            let (cert, from) = find_pair(dir, &pair)?;
            Some(served(pair, cert, from))
        })
}

/// The pair `pair` of `cert` and its key `from`, read now.
#[cfg(feature = "axum")]
fn served(pair: String, cert: PathBuf, from: KeyFrom) -> Served {
    let (leaf, problem) = match read_certified_key(&cert, &from) {
        Ok(loaded) => (loaded.cert.first().cloned(), None),
        Err(err) => (None, Some(err.to_string())),
    };
    let key = match from {
        KeyFrom::File(key) => key,
        KeyFrom::Held(_) => PathBuf::new(),
    };
    Served {
        pair,
        cert,
        key,
        leaf,
        problem,
    }
}

/// The self-signed pair in `dir` ([`ensure_self_signed`]) for System › Certificates, read now; none when there is none.
/// The HTTPS listener's store serves it to a name with none of its own while it loads and no other pair does
/// ([`own_pair_loads`]), and to a client that sends no name while no `default` pair loads ([`no_name_pair_loads`]).
#[cfg(feature = "axum")]
pub(crate) fn self_signed_for(dir: &Path) -> Option<Served> {
    let (cert, key) = find_files(dir, SELF_SIGNED)?;
    Some(served(SELF_SIGNED.to_string(), cert, KeyFrom::File(key)))
}

/// Whether a `default` pair in `dir` loads, read now: then a client that sends no name gets it, not the self-signed one.
#[cfg(feature = "axum")]
pub(crate) fn no_name_pair_loads(dir: &Path) -> bool {
    find_pair(dir, "default").is_some_and(|(cert, from)| read_certified_key(&cert, &from).is_ok())
}

/// Whether a pair in `dir` other than the self-signed one loads, read now: then the self-signed one gives way to it for
/// every name it covers.
pub(crate) fn own_pair_loads(dir: &Path) -> bool {
    pair_names(dir)
        .iter()
        .any(|name| find_pair(dir, name).is_some_and(|(cert, from)| read_certified_key(&cert, &from).is_ok()))
}

/// The names in `dir` with a pair in any layout; the self-signed pair is no name's.
#[cfg(feature = "axum")]
pub(crate) fn pairs_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = pair_names(dir)
        .into_iter()
        .filter(|name| find_pair(dir, name).is_some())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether the directory holds a certificate and key pair in any layout.
fn has_any_pair(dir: &Path) -> bool {
    pair_names(dir).iter().any(|name| find_pair(dir, name).is_some())
}

/// The leaf certificate a handshake asking `dir`'s certificates for `name` is served, as the edge link's XMPP probe
/// pins it (`edge_link::probe`); none when no pair there answers for the name.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn leaf_for(dir: &Path, name: &str) -> Option<CertificateDer<'static>> {
    CertStore::new(dir.to_path_buf())
        .lookup(Some(name))?
        .cert
        .first()
        .cloned()
}

#[path = "dev_issuer.rs"]
mod dev_issuer;

pub(crate) use dev_issuer::Options as DevCertOptions;

/// Issue or renew the development certificate of the dev runtime's `dir` (`runtime/cert`), signed by the shared dev
/// CA in `~/.mr-moqui` when there is one ([`moqui_lib::shared_runtime`]). A unit test of this crate never reaches the
/// developer's shared directory: it uses [`ensure_dev_cert_with`] with none.
pub(crate) fn ensure_dev_cert(dir: &Path) -> Result<(), Error> {
    let shared = if cfg!(test) {
        None
    } else {
        moqui_lib::shared_runtime::directory().map_err(|e| Error::new(e.to_string()))?
    };
    ensure_dev_cert_with(dir, shared)
}

/// [`ensure_dev_cert`] with the shared runtime `shared` (none: the checkout's own CA in `dir/dev-ca`). A self-signed pair
/// an earlier build made is moved aside when there is a shared CA to sign its successor, which `trust-dev-cert` has the
/// browsers trust; without one, and for any other unmanaged pair, what is there is served as it is.
pub(crate) fn ensure_dev_cert_with(dir: &Path, shared: Option<PathBuf>) -> Result<(), Error> {
    if !dir.join("dev-ca/managed-leaves").exists() && has_any_pair(dir) {
        let names: Vec<_> = ["localhost", "default"]
            .into_iter()
            .filter(|stem| find_pair(dir, stem).is_some())
            .collect();
        let shared_signer = shared.as_ref().is_some_and(|s| s.join("cert/dev-ca/signer").is_dir());
        if shared_signer && dev_issuer::only_own_self_signed(dir) {
            let options = DevCertOptions {
                replace: true,
                ..DevCertOptions::default()
            };
            if let Some(aside) = dev_issuer::ensure_with(dir, shared, options)? {
                tracing::info!(
                    "Replaced the self-signed development certificate of an earlier build with one signed by the shared \
                     development CA; the old one is in {}. If a browser still warns, run {}",
                    aside.display(),
                    crate::TRUST_DEV_CERT
                );
            }
            return Ok(());
        }
        if !names.is_empty() {
            tracing::warn!(
                "Unmanaged TLS identities {} in {} (an older self-signed development certificate): they are served as \
                 they are. Run moqui dev-cert --replace to move them aside and issue a managed development certificate \
                 that {} can trust",
                names.join(", "),
                dir.display(),
                crate::TRUST_DEV_CERT
            );
            return Ok(());
        }
    }
    dev_issuer::ensure(dir, shared, false)
}

/// Check `what` (the development certificate, or the self-signed one) of `dir` with `check` once a day while the server
/// runs, so a server that stays up renews it within 30 days of its end, not only at its next boot. One checker per
/// directory.
fn check_daily(dir: &Path, what: &'static str, check: impl Fn(&Path) -> Result<(), Error> + Send + 'static) {
    static WATCHED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    if cfg!(test) || !sync::lock(&WATCHED).insert(dir.to_path_buf()) {
        return;
    }
    let dir = dir.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("cert-renew".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(DAY_SECONDS));
            if let Err(err) = check(&dir) {
                tracing::warn!("Could not renew {what} in {}: {err}", dir.display());
            }
        });
    if let Err(err) = spawned {
        tracing::warn!("Could not start the daily check of {what}: {err}");
    }
}

/// `moqui dev-cert`: issue the development certificate of `dir` with `options`, signed by the shared dev CA (by the one
/// `moqui install` uses when `establish`, which makes it from this checkout's when there is none).
pub(crate) fn prepare_dev_cert(dir: &Path, options: DevCertOptions) -> Result<(), Error> {
    let shared_dir = if options.establish {
        Some(crate::install::shared_dir()?)
    } else {
        moqui_lib::shared_runtime::directory().map_err(|e| Error::new(e.to_string()))?
    };
    if let Some(aside) = dev_issuer::ensure_with(dir, shared_dir, options)? {
        eprintln!("Moved the unmanaged TLS identities aside into {}", aside.display());
    }
    Ok(())
}

/// Write a private key to `path` as a new file of mode `0600` (`moqui_lib::private_fs`). A file or a symbolic link
/// already there (a staging file a stopped write left, or one planted) is removed first, never written into: the
/// mode applies only to a file the open creates, and `create_new` does not follow a link (SEC-OUT-85).
pub(crate) fn write_private(path: &Path, text: &str) -> Result<(), Error> {
    use std::io::Write as _;
    let fail = |err: std::io::Error| Error::new(format!("could not write {}: {err}", path.display()));
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(fail(err)),
        _ => {}
    }
    let mut file = moqui_lib::private_fs::file_options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(fail)?;
    file.write_all(text.as_bytes()).map_err(fail)
}

pub(crate) fn pem(label: &str, der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in body.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

#[cfg(test)]
#[path = "tls_tests.rs"]
pub(crate) mod tests;
