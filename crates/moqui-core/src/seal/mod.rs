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

//! The sealed start (plans/archive/Sealed-Secrets.md §3.1, §3.3, §3.5): a root key made once at `init`, kept wrapped in
//! `seal.json` (`file`) and in memory only while the server is unsealed, in a [`Keeper`] per runtime directory. The
//! states are sealed, unsealing (shares being entered) and unsealed, and back to sealed on `seal`, which drops the key.
//!
//! The factory runs the gate ([`GateRequest`]) right after the conf is merged, before the generated secrets, the
//! database and every listener. A server boot passes the host's hook, which opens the operator socket and waits there
//! while sealed; any other boot (a test, `moqui load`) opens the seal unattended ([`open_unattended`]). The first start
//! with no `seal.json` (§6): a purpose other than `production` makes the `dev` seal by itself; a production instance
//! waits for `moqui operator init`, unless `seal@method` names an automatic method, which then makes its seal and holds
//! the recovery shares in memory until `moqui operator init --take-shares` reads them once. The method recorded in
//! `seal.json` wins over the conf, and the `dev` seal is refused on a production instance (§3.8). The purpose those rules
//! take is the conf files' when an environment name or `runtime/.env` would lower it ([`seal_purpose`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use moqui_lib::node::MNode;
use moqui_lib::sync::{lock, read, write};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::Digest as _;
use zeroize::Zeroizing;

use crate::context::conf_env::{conf_attribute, same_selector, Override, Source, PURPOSE};
use crate::context::Error;

mod bootstrap;
pub mod export;
pub mod file;
pub mod keyring;
pub mod memory;
pub mod methods;
mod origin;
mod recovery;
pub mod report;
pub mod rotate;
pub mod secrets;
pub mod settle;
pub mod terminal;
pub mod v2_only;

pub use file::SealFile;
pub use methods::{Method, MethodKind};
pub use rotate::{Rekey, RekeyAuth, RotateRoot, SharesAuth};

/// The settings of the `seal` conf element (plans/archive/Sealed-Secrets.md §3.3), read at the gate from the merged conf.
#[derive(Clone, Debug)]
pub struct SealConf {
    /// `seal@method`: the method `init` uses when none is named, and on a production instance's first start an
    /// automatic one makes its seal by itself. Empty for none. Once `seal.json` exists its method wins.
    pub method: String,
    /// `seal@shares` and `seal@threshold`: the recovery shares made at init, and those of the `shamir` method.
    pub shares: u8,
    pub threshold: u8,
    /// `seal@systemd-creds-command`: the `systemd-creds` program of the `tpm` method, an absolute path; empty for the
    /// first of [`methods::tpm::PROGRAMS`] there is.
    pub systemd_creds_command: String,
    /// `seal@socket`: where a server with no socket handed to it by root binds its own operator socket (a development
    /// instance; not a protection boundary). Empty for `db/operator.sock` in the runtime.
    pub socket: String,
    /// `seal@unseal-max-delay-seconds`: the longest wait the doubling delay after a wrong passphrase or share reaches.
    pub unseal_max_delay: Duration,
    /// `instance@purpose` as the seal takes it ([`seal_purpose`]).
    pub purpose: String,
    /// What names the database a recovery bundle goes with: `instance@id` and the transactional datasource's
    /// database conf, host, name and schema (never its password).
    pub database_identity: Value,
    /// The `kms` and `transit` methods' settings (S11), from the conf files only.
    pub cloud: methods::CloudConf,
    /// `seal@zone` (plans/archive/Sealed-Secrets.md §1, S6): the zone `init` records, from the conf files only. Once
    /// `seal.json` exists its zone wins.
    pub zone: Zone,
}

/// A node's zone (plans/archive/Sealed-Secrets.md §1): each zone has its own keyring, and an outer node holds no inner key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Zone {
    /// BOSS: the system of record.
    Inner,
    /// PASS or an edge node, facing the internet.
    Outer,
    /// Both in one process, with one keyring (a seal written before zones is one).
    #[default]
    AllInOne,
}

impl Zone {
    /// The zone a conf or seal.json names: `inner`, `outer` or `all-in-one`.
    ///
    /// # Errors
    ///
    /// Another name.
    pub fn parse(name: &str) -> Result<Self, Error> {
        match name {
            "inner" => Ok(Self::Inner),
            "outer" => Ok(Self::Outer),
            "" | "all-in-one" => Ok(Self::AllInOne),
            other => Err(Error::new(format!(
                "the zone {other:?} is not inner, outer or all-in-one"
            ))),
        }
    }

    /// Its name, as the conf and seal.json write it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Inner => "inner",
            Self::Outer => "outer",
            Self::AllInOne => "all-in-one",
        }
    }
}

impl SealConf {
    /// The settings from a merged conf, with no environment names applied over it.
    ///
    /// # Errors
    ///
    /// As [`Self::from_gate`].
    pub fn from_conf(conf: &MNode) -> Result<Self, Error> {
        Self::from_gate(conf, &[], &[])
    }

    /// The settings from the merged conf of a boot, the environment names it applied and the conf `files` it merged. The
    /// settings that place the socket, pace the unseal attempts, say how many shares are made and how many open, name
    /// the program the `tpm` method runs, and say where the `kms` and `transit` methods send the root key and whose
    /// credential they send come only from the conf files (the server's user can write `runtime/.env`, and its children
    /// set the environment): one an environment name or `runtime/.env` set is ignored, with an error logged, and what
    /// the files say is used. The purpose is the conf files' when one of those would lower it ([`seal_purpose`]), also
    /// with an error logged.
    ///
    /// # Errors
    ///
    /// Share counts that are not numbers, a threshold under 2 or over the shares, a method that is none, or a
    /// `systemd-creds` program that is not an absolute path.
    pub fn from_gate(conf: &MNode, overrides: &[Override], files: &[crate::context::ConfFile]) -> Result<Self, Error> {
        let protected = |selector: &str| -> String {
            let set_outside = overrides.iter().any(|applied| {
                applied.applied()
                    && applied.selector.as_deref() == Some(selector)
                    && matches!(applied.source, Source::Environment | Source::DotEnv)
            });
            if set_outside {
                tracing::error!(
                    "{selector} is set by an environment name or runtime/.env, which the server's own user can write: \
                     it is ignored and the conf files' value used; set it in a conf file \
                     (plans/archive/Sealed-Secrets.md §3.3)"
                );
                return files_attribute(files, selector);
            }
            conf_attribute(conf, selector)
        };
        let number = |selector: &str, default: u64, text: String| -> Result<u64, Error> {
            if text.is_empty() {
                return Ok(default);
            }
            text.parse()
                .map_err(|_| Error::new(format!("{selector} is {text:?}, not a whole number")))
        };
        let shares = u8::try_from(number("seal@shares", 5, protected("seal@shares"))?).unwrap_or(u8::MAX);
        let threshold = u8::try_from(number("seal@threshold", 3, protected("seal@threshold"))?).unwrap_or(u8::MAX);
        if threshold < 2 || threshold > shares {
            return Err(Error::new(format!(
                "seal@threshold {threshold} must be at least 2 and at most seal@shares {shares}"
            )));
        }
        let method = conf_attribute(conf, "seal@method");
        if !method.is_empty() {
            MethodKind::parse(&method).map_err(|err| Error::new(format!("seal@method: {err}")))?;
        }
        let command = protected("seal@systemd-creds-command");
        if !command.is_empty() && !Path::new(&command).is_absolute() {
            return Err(Error::new(format!(
                "seal@systemd-creds-command {command:?} is not an absolute path"
            )));
        }
        let max_delay = protected("seal@unseal-max-delay-seconds");
        let purpose = seal_purpose(conf, overrides, files);
        let merged_purpose = conf_attribute(conf, PURPOSE);
        if purpose != merged_purpose {
            tracing::error!(
                "{PURPOSE} is {merged_purpose:?} by an environment name or runtime/.env, which the server's own user can \
                 write: the seal takes the conf files' {purpose:?} (plans/archive/Sealed-Secrets.md §3.8); set the purpose \
                 in a conf file"
            );
        }
        let cloud = methods::CloudConf {
            kms_provider: protected("seal@kms-provider"),
            kms_key: protected("seal@kms-key"),
            kms_region: protected("seal@kms-region"),
            kms_endpoint: protected("seal@kms-endpoint"),
            kms_token_endpoint: protected("seal@kms-token-endpoint"),
            kms_credentials: methods::Credentials::parse("seal@kms-credentials", &protected("seal@kms-credentials"))?,
            transit_url: protected("seal@transit-url"),
            transit_mount: Some(protected("seal@transit-mount"))
                .filter(|mount| !mount.is_empty())
                .unwrap_or_else(|| "transit".to_string()),
            transit_key: protected("seal@transit-key"),
            transit_namespace: protected("seal@transit-namespace"),
            transit_ca_file: protected("seal@transit-ca-file"),
            transit_token: match protected("seal@transit-token").as_str() {
                "" => methods::Credentials::Metadata,
                given => methods::Credentials::parse("seal@transit-token", given)?,
            },
        };
        Ok(Self {
            method,
            shares,
            threshold,
            systemd_creds_command: command,
            socket: protected("seal@socket"),
            unseal_max_delay: Duration::from_secs(number("seal@unseal-max-delay-seconds", 300, max_delay)?),
            purpose,
            database_identity: database_identity(conf),
            cloud,
            zone: Zone::parse(&protected("seal@zone")).map_err(|err| Error::new(format!("seal@zone: {err}")))?,
        })
    }

    /// The settings with their defaults, for a purpose.
    #[must_use]
    pub fn with_purpose(purpose: &str) -> Self {
        Self {
            method: String::new(),
            shares: 5,
            threshold: 3,
            systemd_creds_command: String::new(),
            socket: String::new(),
            unseal_max_delay: Duration::from_secs(300),
            purpose: purpose.to_string(),
            database_identity: Value::Null,
            cloud: methods::CloudConf::default(),
            zone: Zone::AllInOne,
        }
    }

    /// Whether the instance's purpose is `production`, as the seal treats it: a test run's runtimes are not
    /// ([`set_test_run`]).
    #[must_use]
    pub fn production(&self) -> bool {
        self.purpose == "production" && !TEST_RUN.load(Ordering::SeqCst)
    }

    /// The method `seal@method` names, if any.
    #[must_use]
    pub fn method_kind(&self) -> Option<MethodKind> {
        MethodKind::parse(&self.method).ok()
    }
}

/// The bundle's database identity from a merged conf.
fn database_identity(conf: &MNode) -> Value {
    let datasource =
        |attribute: &str| conf_attribute(conf, &format!("entity-facade/datasource[transactional]@{attribute}"));
    serde_json::json!({
        "instance_id": conf_attribute(conf, "instance@id"),
        "database_conf_name": datasource("database-conf-name"),
        "schema_name": datasource("schema-name"),
        "host": conf_attribute(conf, "entity-facade/datasource[transactional]/inline-other@host"),
        "database": conf_attribute(conf, "entity-facade/datasource[transactional]/inline-other@database"),
    })
}

/// Set by a test run ([`set_test_run`]).
static TEST_RUN: AtomicBool = AtomicBool::new(false);

/// Make this process a test run (`moqui test`, `moqui test-client`, and the servers they start): its runtimes take the
/// `dev` seal at their first start, as a dev instance's do, whatever their purpose, so a test server on a production
/// purpose keeps its crypt pass and generated keys in its scratch runtime's seal rather than refusing them as a
/// production boot with no seal does (plans/archive/Sealed-Secrets.md S4). Never set by a server or a production tool.
pub fn set_test_run() {
    TEST_RUN.store(true, Ordering::SeqCst);
}

/// Whether this process is a test run ([`set_test_run`]): its runtimes are not production ones, whatever their purpose.
#[must_use]
pub fn test_run() -> bool {
    TEST_RUN.load(Ordering::SeqCst)
}

/// The root key: 256 random bits, in memory only while unsealed, cleared when dropped. `Debug` shows nothing of it.
pub struct RootKey(Box<Zeroizing<[u8; 32]>>);

impl RootKey {
    /// A new random key.
    ///
    /// # Errors
    ///
    /// The system has no random bytes.
    pub fn random() -> Result<Self, Error> {
        let mut key = Box::new(Zeroizing::new([0_u8; 32]));
        getrandom::fill(key.as_mut().as_mut())
            .map_err(|err| Error::new(format!("no random bytes for a root key: {err}")))?;
        memory::lock_pages(key.as_ref().as_ref());
        Ok(Self(key))
    }

    /// A key from its 32 bytes.
    ///
    /// # Errors
    ///
    /// Not 32 bytes.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, Error> {
        let array: [u8; 32] = bytes
            .try_into()
            .map_err(|_| Error::new(format!("a root key is 32 bytes, not {}", bytes.len())))?;
        let key = Box::new(Zeroizing::new(array));
        memory::lock_pages(key.as_ref().as_ref());
        Ok(Self(key))
    }

    /// The key's bytes, for a method that wraps it.
    #[must_use]
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// Names the key without giving it: the first 16 bytes of SHA-256 over a label and the key, hex.
    #[must_use]
    pub fn id(&self) -> String {
        let mut digest = sha2::Sha256::new();
        digest.update(b"moqui-seal root id\0");
        digest.update(self.0.as_ref());
        digest.finalize()[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// The seed of the Ed25519 key a managed instance proves with, on each link to its manager, that it holds its root key
/// (plans/archive/Vault-Instances.md §4.4, "Unsealed" after M6): derived from the root key, so a holder of the instance's link
/// key alone cannot make it, and the manager derives the same from the root key it sees at a transit unseal.
#[must_use]
pub fn unsealed_proof_seed(root: &RootKey) -> moqui_vault::keys::Key32 {
    moqui_vault::kdf::hkdf_sha256(root.expose(), b"moqui-seal", b"unsealed-proof/1")
}

impl std::fmt::Debug for RootKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RootKey(..)")
    }
}

/// Bytes as the base64 seal.json keeps them in.
#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Bytes from seal.json's base64.
///
/// # Errors
///
/// Text that is not base64.
pub fn decode(text: &str) -> Result<Vec<u8>, Error> {
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|err| Error::new(format!("not base64: {err}")))
}

/// The three states (§3.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Sealed,
    Unsealing,
    Unsealed,
}

impl State {
    /// The state's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sealed => "sealed",
            Self::Unsealing => "unsealing",
            Self::Unsealed => "unsealed",
        }
    }
}

/// What `moqui operator status` shows: nothing secret.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub state: State,
    /// Whether this runtime has a `seal.json`.
    pub initialized: bool,
    /// The method `seal.json` records, empty before init.
    pub method: String,
    /// Shares entered so far while unsealing, and how many are needed.
    pub entered: usize,
    pub needed: usize,
    /// Which shares are being entered: `method` (the `shamir` method's) or `recovery`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entering: Option<&'static str>,
    /// The recovery shares' threshold and count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<(u8, u8)>,
    /// Why the server is sealed, when there is more to say (`auto-unseal failed: ...`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// How long until the next unseal attempt is taken, after a wrong passphrase or share.
    pub retry_after_ms: u64,
    /// Wrong passphrases or shares since the last unseal.
    pub failures: u32,
    /// An automatic init holds recovery shares that `moqui operator init --take-shares` has not read.
    pub shares_waiting: bool,
    /// The seal's generation and root id (both public).
    pub generation: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub root_id: String,
    /// The boot runs with a root key in memory only, no seal made (an unattended production boot with no seal.json).
    pub ephemeral: bool,
}

/// What an operator enters at `unseal`.
pub enum UnsealInput {
    /// An automatic method's unseal, after `seal` or a failed start.
    Automatic,
    /// The `passphrase` method's passphrase.
    Passphrase(Zeroizing<String>),
    /// One share of the `shamir` method.
    Share(Zeroizing<String>),
    /// One recovery share, which opens any method's seal.
    Recovery(Zeroizing<String>),
}

/// What `init` makes the seal with.
pub struct Init {
    pub method: MethodKind,
    /// The `passphrase` method's passphrase.
    pub passphrase: Option<Zeroizing<String>>,
}

/// What `init`, `rekey` and `rotate-root` hand out once: printed to the operator, never stored on the server.
#[derive(Default)]
pub struct Issued {
    /// The recovery shares (made at init only; `rekey` and `rotate-root` keep them).
    pub recovery_shares: Vec<Zeroizing<String>>,
    /// The `shamir` method's shares.
    pub method_shares: Vec<Zeroizing<String>>,
}

impl std::fmt::Debug for Issued {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Issued")
            .field("recovery_shares", &self.recovery_shares.len())
            .field("method_shares", &self.method_shares.len())
            .finish()
    }
}

/// What a start comes to.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    /// The root key is in memory.
    Unsealed,
    /// The server waits for an operator, for this reason.
    Waiting(String),
}

/// Who opens the seal at a start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A boot with no operator socket (a test, `moqui load`): an automatic method or nothing. A production instance with
    /// no seal runs with a root key in memory only, and none is made: the server's start makes it.
    Unattended,
    /// A server boot: the host's socket is open and the boot waits there while sealed.
    Operator,
    /// A server boot where there is no operator socket (not a Unix host): as unattended, but a production instance
    /// with no seal, or a seal that needs an operator, does not start.
    NoSocket,
}

/// A callback run when the keeper is sealed ([`Keeper::on_seal`]).
pub type SealCallback = Arc<dyn Fn() + Send + Sync>;

/// The keeper of one runtime directory's seal: its file, its state and, while unsealed, the root key.
pub struct Keeper {
    path: PathBuf,
    conf: RwLock<SealConf>,
    inner: Mutex<Inner>,
    /// What `status` shows, published whenever the state changes, so `status` never waits on a slow unseal
    /// (Argon2id, `systemd-creds`) that holds `inner`.
    snapshot: RwLock<(Status, Option<Instant>)>,
    /// Whether the root key is in memory, and whether the wait for it is given up: read with no lock, by the signal
    /// path among others.
    unsealed: AtomicBool,
    abandoned: AtomicBool,
    /// The mutex `changed` waits with.
    wake: Mutex<()>,
    changed: Condvar,
    /// One unseal attempt at a time (§3.3, Unseal attempts).
    attempt: Mutex<()>,
    /// The first wait after a wrong passphrase or share; it doubles with each one after.
    base_delay: Mutex<Duration>,
    watchers: Mutex<Vec<(u64, SealCallback)>>,
    next_watch: AtomicU64,
    /// The SecretValue rows opened so far (S4, [`secrets`]), dropped at `seal`.
    secret_values: Mutex<secrets::Cache>,
    /// Whether [`settle::start`] runs for this seal.
    settling: AtomicBool,
    /// The wrap of the root key this process last looked up in the database ([`origin::beat`]).
    told_wrap: Mutex<Option<String>>,
}

#[derive(Default)]
struct Inner {
    file: Option<SealFile>,
    root: Option<RootKey>,
    /// Shares entered toward an unseal, and which kind.
    entered: Vec<Zeroizing<String>>,
    entering: Option<&'static str>,
    failures: u32,
    retry_at: Option<Instant>,
    reason: String,
    /// The recovery shares an automatic init made, until `init --take-shares` reads them.
    held_shares: Option<Vec<Zeroizing<String>>>,
    /// The unsealed proof seed of the root key a rotate-root of this process replaced, until the manager pins the new
    /// one ([`Keeper::previous_proof_seed`]).
    previous_proof: Option<moqui_vault::keys::Key32>,
    /// `seal` ran: a start waits for `unseal` even with an automatic method. Kept on disk beside seal.json
    /// ([`Keeper::marker`]), so a restart stays sealed too.
    operator_sealed: bool,
    ephemeral: bool,
}

/// The keeper's state, locked; publishes what `status` shows when dropped.
struct InnerGuard<'a> {
    keeper: &'a Keeper,
    guard: MutexGuard<'a, Inner>,
}

impl std::ops::Deref for InnerGuard<'_> {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.guard
    }
}

impl std::ops::DerefMut for InnerGuard<'_> {
    fn deref_mut(&mut self) -> &mut Inner {
        &mut self.guard
    }
}

impl Drop for InnerGuard<'_> {
    fn drop(&mut self) {
        let status = self.keeper.status_of(&self.guard);
        self.keeper.unsealed.store(self.guard.root.is_some(), Ordering::SeqCst);
        *write(&self.keeper.snapshot) = (status, self.guard.retry_at);
    }
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The keepers of this process, by runtime directory.
static KEEPERS: LazyLock<Mutex<HashMap<PathBuf, Arc<Keeper>>>> = LazyLock::new(Mutex::default);

/// The keeper of `runtime_dir`, made on first use with `conf`; a later call gives it the newer conf.
///
/// # Errors
///
/// An existing `seal.json` that cannot be read.
pub fn keeper_for(runtime_dir: &Path, conf: SealConf) -> Result<Arc<Keeper>, Error> {
    memory::before_seal(conf.production());
    let mut keepers = lock(&KEEPERS);
    if let Some(keeper) = keepers.get(runtime_dir) {
        *write(&keeper.conf) = conf;
        return Ok(Arc::clone(keeper));
    }
    let keeper = Arc::new(Keeper::open(&file::path_in(runtime_dir), conf)?);
    keepers.insert(runtime_dir.to_path_buf(), Arc::clone(&keeper));
    Ok(keeper)
}

/// `instance@purpose` as the seal's rules take it (plans/archive/Sealed-Secrets.md §3.8: the dev seal made at a first
/// start, and refused on production): the merged conf's, unless an environment name or `runtime/.env` set it, which the
/// server's own user can write; then the conf `files`' own (the last that sets it, `production` when none is known), so
/// neither can lower a production instance to one that takes the dev seal. A process property (`-D`) is the operator's
/// and stands, and an outside `production` stands too, since it lowers nothing.
#[must_use]
pub fn seal_purpose(conf: &MNode, overrides: &[Override], files: &[crate::context::ConfFile]) -> String {
    let merged = conf_attribute(conf, PURPOSE);
    let outside = overrides.iter().any(|applied| {
        applied.applied()
            && applied
                .selector
                .as_deref()
                .is_some_and(|selector| same_selector(selector, PURPOSE))
            && matches!(applied.source, Source::Environment | Source::DotEnv)
    });
    if !outside || merged == "production" {
        return merged;
    }
    Some(files_attribute(files, PURPOSE))
        .filter(|purpose| !purpose.is_empty())
        .unwrap_or_else(|| "production".to_string())
}

/// What the conf `files` themselves say of the attribute `selector`: the last that sets it, empty when none does.
fn files_attribute(files: &[crate::context::ConfFile], selector: &str) -> String {
    files
        .iter()
        .rev()
        .filter_map(|file| MNode::parse_file(&file.path).ok())
        .map(|node| conf_attribute(&node, selector))
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

/// The keeper of `runtime_dir` for a process that works on its seal with no server and no boot (`moqui operator` on the
/// files): the conf merged as a boot merges it ([`crate::context::gate_conf`]), with the conf it was made from. Its
/// writes take the seal file's lock as a server's do; it is never opened unattended here, so a production runtime with
/// no seal makes none, and the dev seal is not opened.
///
/// # Errors
///
/// The conf does not merge, its seal settings do not parse, or an existing `seal.json` cannot be read.
pub fn offline_keeper(
    runtime_dir: &Path,
    framework_dir: &Path,
) -> Result<(Arc<Keeper>, crate::context::GateConf), Error> {
    let gate = crate::context::gate_conf(framework_dir, runtime_dir)?;
    let keeper = keeper_for(
        runtime_dir,
        SealConf::from_gate(&gate.conf, &gate.overrides, &gate.files)?,
    )?;
    Ok((keeper, gate))
}

/// The keeper of `runtime_dir`, when a gate has made one in this process.
#[must_use]
pub fn keeper_of(runtime_dir: &Path) -> Option<Arc<Keeper>> {
    let keepers = lock(&KEEPERS);
    keepers.get(runtime_dir).cloned().or_else(|| {
        // the factory keys its keeper by the canonical directory
        let canonical = std::fs::canonicalize(runtime_dir).ok()?;
        keepers.get(&canonical).cloned()
    })
}

/// What the factory's gate is given: the runtime directory, the merged conf, the environment names applied over it, and
/// the conf files merged (in merge order, for [`report`]).
pub struct GateRequest<'a> {
    pub runtime_dir: &'a Path,
    pub conf: &'a MNode,
    pub overrides: &'a [Override],
    pub conf_files: &'a [crate::context::ConfFile],
}

impl GateRequest<'_> {
    /// The keeper of this runtime, with the conf's seal settings.
    ///
    /// # Errors
    ///
    /// Settings that do not parse, or a `seal.json` that cannot be read.
    pub fn keeper(&self) -> Result<Arc<Keeper>, Error> {
        keeper_for(
            self.runtime_dir,
            SealConf::from_gate(self.conf, self.overrides, self.conf_files)?,
        )
    }
}

/// The hook in `BootOptions::unseal`: a server's gate, which returns once the seal is open (or the boot is to stop).
pub type UnsealHook = Arc<dyn Fn(&GateRequest<'_>) -> Result<(), Error> + Send + Sync>;

/// The gate of a server boot on a host with no operator socket ([`Mode::NoSocket`]).
///
/// # Errors
///
/// A production instance with no seal, a seal that needs an operator, or a failed automatic unseal.
pub fn open_without_socket(request: &GateRequest<'_>) -> Result<(), Error> {
    match request.keeper()?.start(Mode::NoSocket)? {
        Start::Unsealed => Ok(()),
        Start::Waiting(reason) => Err(Error::new(reason)),
    }
}

/// The gate of a boot with no hook: open the seal with no operator ([`Mode::Unattended`]).
///
/// # Errors
///
/// A seal that needs an operator, a failed automatic unseal, or the `dev` seal on a production instance.
pub fn open_unattended(request: &GateRequest<'_>) -> Result<(), Error> {
    // the browser host keeps no server keys, and its runtime is not a directory it writes
    if cfg!(target_arch = "wasm32") {
        return Ok(());
    }
    match request.keeper()?.start(Mode::Unattended)? {
        Start::Unsealed => Ok(()),
        Start::Waiting(reason) => Err(Error::new(reason)),
    }
}

/// Removes its callback from the keeper when dropped.
#[must_use = "the callback is removed when the watch drops"]
pub struct SealWatch {
    keeper: Arc<Keeper>,
    id: u64,
}

impl Drop for SealWatch {
    fn drop(&mut self) {
        lock(&self.keeper.watchers).retain(|(id, _)| *id != self.id);
    }
}

/// The error of the dev seal on a production instance (§3.8).
fn dev_refused() -> Error {
    Error::new(
        "the dev seal is refused on a production instance (plans/archive/Sealed-Secrets.md §3.8): instance@purpose is \
         production, and this runtime's seal.json is the dev seal, whose file holds its root key. Make its production \
         seal (a new root key, and recovery shares printed once) with `moqui operator rekey --method passphrase` in the \
         runtime directory, with or without a server running; at a terminal, `moqui load` and `moqui` offer to make it. \
         Or set instance@purpose in a conf file when this is not a production instance (an environment name or \
         runtime/.env does not lower it for the seal)",
    )
}

/// Why a production server's start waits with the dev seal: [`dev_refused`], and the way off it.
const DEV_ON_PRODUCTION: &str = "a dev seal on a production instance: `moqui operator rekey --method passphrase` (or \
                                 another method) makes its production seal";

impl Keeper {
    /// A keeper of the seal at `path`, loaded when the file is there.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn open(path: &Path, conf: SealConf) -> Result<Self, Error> {
        file::remove_stale_temps(path);
        let loaded = file::load(path)?;
        let operator_sealed = marker_of(path).exists();
        let keeper = Self {
            path: path.to_path_buf(),
            conf: RwLock::new(conf),
            inner: Mutex::new(Inner {
                file: loaded,
                operator_sealed,
                ..Inner::default()
            }),
            snapshot: RwLock::new((Status::default(), None)),
            unsealed: AtomicBool::new(false),
            abandoned: AtomicBool::new(false),
            wake: Mutex::new(()),
            changed: Condvar::new(),
            attempt: Mutex::new(()),
            base_delay: Mutex::new(Duration::from_secs(1)),
            watchers: Mutex::new(Vec::new()),
            next_watch: AtomicU64::new(1),
            secret_values: Mutex::default(),
            settling: AtomicBool::new(false),
            told_wrap: Mutex::default(),
        };
        drop(keeper.inner());
        Ok(keeper)
    }

    /// The state, locked.
    fn inner(&self) -> InnerGuard<'_> {
        InnerGuard {
            keeper: self,
            guard: lock(&self.inner),
        }
    }

    /// The marker of a seal an operator closed: present, a start waits for `unseal` whatever the method.
    fn marker(&self) -> PathBuf {
        marker_of(&self.path)
    }

    fn told_wrap(&self) -> Option<String> {
        lock(&self.told_wrap).clone()
    }

    fn tell_wrap(&self, wrap: String) {
        *lock(&self.told_wrap) = Some(wrap);
    }

    /// Where the seal file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The seal settings this keeper was last given.
    #[must_use]
    pub fn conf(&self) -> SealConf {
        read(&self.conf).clone()
    }

    /// The first wait after a wrong passphrase or share (one second); tests shorten it.
    #[doc(hidden)]
    pub fn set_base_delay(&self, delay: Duration) {
        *lock(&self.base_delay) = delay;
    }

    /// The state, and what an operator needs to know.
    #[must_use]
    pub fn status(&self) -> Status {
        let (mut status, retry_at) = read(&self.snapshot).clone();
        status.retry_after_ms = retry_at
            .and_then(|at| at.checked_duration_since(Instant::now()))
            .map_or(0, |wait| u64::try_from(wait.as_millis()).unwrap_or(u64::MAX));
        status
    }

    fn status_of(&self, inner: &Inner) -> Status {
        let state = if inner.root.is_some() {
            State::Unsealed
        } else if inner.entered.is_empty() {
            State::Sealed
        } else {
            State::Unsealing
        };
        let needed = match (inner.entering, inner.file.as_ref()) {
            (Some("recovery"), Some(file)) => file.recovery.as_ref().map_or(0, |recovery| recovery.threshold.into()),
            (Some(_), Some(file)) => file
                .method
                .get("threshold")
                .and_then(Value::as_u64)
                .and_then(|threshold| usize::try_from(threshold).ok())
                .unwrap_or(0),
            _ => 0,
        };
        let retry_after_ms = inner
            .retry_at
            .and_then(|at| at.checked_duration_since(Instant::now()))
            .map_or(0, |wait| u64::try_from(wait.as_millis()).unwrap_or(u64::MAX));
        Status {
            state,
            initialized: inner.file.is_some(),
            method: inner
                .file
                .as_ref()
                .map(|file| file.method_kind().to_string())
                .unwrap_or_default(),
            entered: inner.entered.len(),
            needed,
            entering: inner.entering,
            recovery: inner
                .file
                .as_ref()
                .and_then(|file| file.recovery.as_ref())
                .map(|recovery| (recovery.threshold, recovery.shares)),
            reason: inner.reason.clone(),
            retry_after_ms,
            failures: inner.failures,
            shares_waiting: inner.held_shares.is_some(),
            generation: inner.file.as_ref().map_or(0, |file| file.generation),
            root_id: inner.file.as_ref().map(|file| file.root_id.clone()).unwrap_or_default(),
            ephemeral: inner.ephemeral,
        }
    }

    /// Whether the root key is in memory.
    #[must_use]
    pub fn is_unsealed(&self) -> bool {
        self.unsealed.load(Ordering::SeqCst)
    }

    /// Whether this runtime's seal guards its secrets from a writer of `runtime/.env`: unsealed, not a boot with no
    /// seal, and not the `dev` seal, whose own file holds its root key in the clear (a dev checkout's or a test run's
    /// `.env` keeps its values there).
    #[must_use]
    pub fn refuses_dotenv_secrets(&self) -> bool {
        self.is_unsealed()
            && !self.is_ephemeral()
            && self
                .inner()
                .file
                .as_ref()
                .is_some_and(|file| file.method_kind() != MethodKind::Dev.name())
    }

    /// Whether this boot holds a root key in memory only, with no seal to keep anything under it (an unattended boot
    /// of a production instance before `moqui operator init`).
    #[must_use]
    pub fn is_ephemeral(&self) -> bool {
        read(&self.snapshot).0.ephemeral
    }

    /// The seal file as this keeper has it, if any.
    #[must_use]
    pub fn seal_file(&self) -> Option<SealFile> {
        self.inner().file.clone()
    }

    /// Open the seal at a start (§3.3, §6 "A first start with no seal.json").
    ///
    /// # Errors
    ///
    /// The `dev` seal on a production instance, a file that cannot be written, or, unattended, a failed automatic
    /// unseal.
    pub fn start(&self, mode: Mode) -> Result<Start, Error> {
        let conf = self.conf();
        let mut inner = self.inner();
        if inner.root.is_some() {
            return Ok(Start::Unsealed);
        }
        if inner.file.is_none() {
            // a file another process wrote since this keeper was made
            inner.file = file::load(&self.path)?;
        }
        let Some(kind) = inner.file.as_ref().map(|file| file.method_kind().to_string()) else {
            return self.first_start(&mut inner, &conf, mode);
        };
        let kind = MethodKind::parse(&kind).map_err(|err| Error::new(format!("{}: {err}", self.path.display())))?;
        if !conf.method.is_empty() && conf.method != kind.name() {
            tracing::warn!(
                "seal@method names {}, but this runtime's seal.json records {}: the recorded method is used, and only \
                 `moqui operator rekey` changes it (plans/archive/Sealed-Secrets.md §3.3)",
                conf.method,
                kind.name()
            );
        }
        if kind == MethodKind::Dev && conf.production() {
            // the dev seal's file holds its root key: a production server opens nothing with it, and waits for the
            // rekey off it (rotate::RekeyAuth::Dev)
            return match mode {
                Mode::Operator => {
                    inner.reason = DEV_ON_PRODUCTION.to_string();
                    Ok(Start::Waiting(DEV_ON_PRODUCTION.to_string()))
                }
                Mode::Unattended | Mode::NoSocket => Err(dev_refused()),
            };
        }
        if let Some(recorded) = inner.file.as_ref().map(SealFile::zone) {
            if recorded != conf.zone {
                tracing::warn!(
                    "seal@zone names {}, but this runtime's seal.json records {}: the recorded zone is used; a node \
                     moves to another zone only with a new seal (plans/archive/Sealed-Secrets.md §1)",
                    conf.zone.name(),
                    recorded.name()
                );
            }
        }
        if inner.operator_sealed {
            return Ok(Start::Waiting(
                "sealed by `moqui operator seal`: waiting for `moqui operator unseal`".to_string(),
            ));
        }
        if !kind.automatic() {
            return match mode {
                Mode::Operator => Ok(Start::Waiting(format!(
                    "sealed: waiting for `moqui operator unseal` ({})",
                    kind.name()
                ))),
                Mode::Unattended | Mode::NoSocket => Err(Error::new(format!(
                    "this runtime's seal ({}) is opened by an operator on the server's operator socket: start the \
                     server and run `moqui operator unseal`",
                    kind.name()
                ))),
            };
        }
        match self.unwrap_automatic(&inner, kind, &conf) {
            Ok(root) => {
                self.opened(&mut inner, root);
                self.add_mac(&mut inner);
                tracing::info!("Unsealed by the {} method", kind.name());
                Ok(Start::Unsealed)
            }
            Err(err) => {
                inner.reason = format!("auto-unseal failed: {err}");
                tracing::error!(
                    "The {} method did not unseal this server: {err}. It stays sealed; an operator can unseal it with \
                     the recovery shares (moqui operator unseal --recovery)",
                    kind.name()
                );
                match mode {
                    Mode::Operator => Ok(Start::Waiting(inner.reason.clone())),
                    Mode::Unattended | Mode::NoSocket => Err(Error::new(inner.reason.clone())),
                }
            }
        }
    }

    /// A start with no `seal.json`.
    fn first_start(&self, inner: &mut Inner, conf: &SealConf, mode: Mode) -> Result<Start, Error> {
        if !conf.production() {
            if conf.method_kind().is_some_and(|kind| kind != MethodKind::Dev) {
                tracing::info!(
                    "seal@method is {}, but a first start on a {} instance makes the dev seal; `moqui operator rekey` \
                     moves it to another method",
                    conf.method,
                    if conf.purpose.is_empty() {
                        "unset"
                    } else {
                        &conf.purpose
                    }
                );
            }
            return self.init_locked(inner, conf, MethodKind::Dev, None).map(|_| {
                tracing::info!(
                    "Made the dev seal in {} (not a production instance)",
                    self.path.display()
                );
                Start::Unsealed
            });
        }
        // a boot that is not the server's (moqui load, a tool, a test) never makes a production seal: the recovery
        // shares of one made here would end with the process
        if mode == Mode::Unattended {
            inner.root = Some(RootKey::random()?);
            inner.ephemeral = true;
            tracing::info!(
                "No seal.json on this production instance: this boot holds a root key in memory only and makes no \
                 seal; the server's start makes it"
            );
            return Ok(Start::Unsealed);
        }
        if let Some(kind) = conf
            .method_kind()
            .filter(|kind| kind.automatic() && *kind != MethodKind::Dev)
        {
            let issued = self.init_locked(inner, conf, kind, None)?;
            if !issued.recovery_shares.is_empty() {
                inner.held_shares = Some(issued.recovery_shares);
                tracing::error!(
                    "Made the {} seal at this first start: its recovery shares are held in memory until `moqui \
                     operator init --take-shares` reads them, and are lost if the server stops first",
                    kind.name()
                );
            }
            return Ok(Start::Unsealed);
        }
        match mode {
            Mode::Operator => Ok(Start::Waiting(
                "no seal yet: waiting for `moqui operator init` (a production instance)".to_string(),
            )),
            Mode::NoSocket | Mode::Unattended => Err(Error::new(
                "a production server starts only with its seal, and this host has no operator socket to make one: set \
                 seal@method to an automatic method, or make the seal on a Unix host and bring its seal.json",
            )),
        }
    }

    /// Block until the seal is open.
    ///
    /// # Errors
    ///
    /// The wait was given up ([`Self::abandon`]).
    pub fn wait_unsealed(&self) -> Result<(), Error> {
        loop {
            if self.unsealed.load(Ordering::SeqCst) {
                return Ok(());
            }
            if self.abandoned.swap(false, Ordering::SeqCst) {
                return Err(Error::new("stopped while sealed"));
            }
            // a short wait, so a wake that came between the checks and the wait is not missed for long
            let wake = lock(&self.wake);
            drop(moqui_lib::sync::wait_timeout(
                &self.changed,
                wake,
                Duration::from_millis(200),
            ));
        }
    }

    /// Give up a [`Self::wait_unsealed`] in progress: a server stopping while sealed. Takes no lock, so a signal
    /// handler can call it while an unseal attempt runs.
    pub fn abandon(&self) {
        self.abandoned.store(true, Ordering::SeqCst);
        self.changed.notify_all();
    }

    /// Make the seal: a new root key, wrapped by `request.method`, and `seal.json` written where none was.
    ///
    /// # Errors
    ///
    /// The runtime has a seal already, the method cannot wrap, the `dev` seal on a production instance, or the file
    /// cannot be written.
    pub fn init(&self, request: Init) -> Result<Issued, Error> {
        let conf = self.conf();
        let mut inner = self.inner();
        if inner.file.is_none() {
            inner.file = file::load(&self.path)?;
        }
        match inner.file.as_ref().map(SealFile::method_kind) {
            None => self.init_locked(&mut inner, &conf, request.method, request.passphrase),
            // the dev seal holds no secret of its own: making a seal over it is the rekey off it, which keeps its
            // bootstrap secrets and data keys and makes the recovery shares (plans/archive/Sealed-Secrets.md §3.8)
            Some(kind) if kind == MethodKind::Dev.name() && request.method != MethodKind::Dev => {
                drop(inner);
                tracing::info!(
                    "init over the dev seal of {}: rekeyed off it to the {} method",
                    self.path.display(),
                    request.method.name()
                );
                self.rekey(Rekey {
                    auth: RekeyAuth::Dev,
                    method: request.method,
                    passphrase: request.passphrase,
                })
            }
            Some(kind) => Err(Error::new(format!(
                "this runtime has a seal already ({}, method {kind}): `moqui operator rekey --method M` changes its \
                 method",
                self.path.display()
            ))),
        }
    }

    /// Whether `moqui operator seal` closed this seal: a start waits for `unseal` whatever the method.
    #[must_use]
    pub fn operator_sealed(&self) -> bool {
        self.inner().operator_sealed
    }

    fn init_locked(
        &self,
        inner: &mut Inner,
        conf: &SealConf,
        kind: MethodKind,
        passphrase: Option<Zeroizing<String>>,
    ) -> Result<Issued, Error> {
        let root = RootKey::random()?;
        let (method, mut issued) = self.wrap_method(&root, kind, passphrase.as_deref().map(String::as_str), conf)?;
        // recovery shares for every method (§3.3); the dev seal keeps its key in the file, so has nothing to recover
        let recovery = if kind == MethodKind::Dev {
            None
        } else {
            let (recovery, shares) = recovery::make(&root, conf)?;
            issued.recovery_shares = shares;
            Some(recovery)
        };
        let held = file::lock(&self.path)?;
        let mut seal = SealFile {
            format: file::FORMAT.to_string(),
            version: file::VERSION,
            created: jiff::Timestamp::now().to_string(),
            generation: 1,
            root_id: root.id(),
            method,
            recovery,
            // the crypt pass with the seal, so the bundle exported at init carries the key of the fields (S4)
            bootstrap: bootstrap::initial(&root)?,
            // made with the seal, so the bundle exported at init carries it to every member (S4)
            secret_value_key: Some(bootstrap::seal_secret_value_key(
                &root,
                1,
                &moqui_vault::keys::Key32::random(&mut moqui_vault::rng::OsRng),
            )),
            secret_generations: std::collections::BTreeMap::new(),
            // made with the seal too, so the bundle exported at init opens the keyring's rows (S1)
            keyring: Some(keyring::initial(&root)),
            previous: Vec::new(),
            v2_only: std::collections::BTreeSet::new(),
            // fixed here: an outer node never takes another zone's seal (S6)
            zone: Some(conf.zone.name().to_string()),
            // set as it is written
            mac: None,
        };
        if !file::stage(&self.path, &mut seal, &root)?.commit_new(&held)? {
            // another process made this runtime's seal first: use that one
            inner.file = file::load(&self.path)?;
            let other = inner
                .file
                .as_ref()
                .map(|file| file.method_kind().to_string())
                .unwrap_or_default();
            let other = MethodKind::parse(&other)?;
            if other.automatic() {
                let root = self.unwrap_automatic(inner, other, conf)?;
                self.opened(inner, root);
                return Ok(Issued::default());
            }
            return Err(Error::new("another process made this runtime's seal at the same time"));
        }
        inner.file = Some(seal);
        self.opened(inner, root);
        Ok(issued)
    }

    /// Under the seal file's lock: take the file on disk as this keeper's, refusing one whose root key or generation
    /// another process changed (a rekey or rotate-root there), so no write here undoes one there. While the root key is
    /// open the file's MAC is checked too, as at an unseal: a write here signs what was read, and must not sign another
    /// writer's change. A write by another process that holds the root key (an operator command) carries its MAC.
    fn refresh(&self, inner: &mut Inner, _held: &file::FileLock) -> Result<(), Error> {
        let disk = file::load(&self.path)?.ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if let Some(held) = inner.file.as_ref() {
            if held.root_id != disk.root_id || held.generation != disk.generation {
                return Err(refusal(
                    "seal.json was changed by another process (a rekey or rotate-root there): restart this server",
                ));
            }
        }
        if let Some(root) = inner.root.as_ref() {
            check_mac(&disk, root)?;
        }
        inner.file = Some(disk);
        Ok(())
    }

    /// The method's metadata for `root`, with `kind` in it, and the shares a method issues. Every seal is wrapped here,
    /// so this is where a production instance refuses the `dev` seal.
    fn wrap_method(
        &self,
        root: &RootKey,
        kind: MethodKind,
        passphrase: Option<&str>,
        conf: &SealConf,
    ) -> Result<(Map<String, Value>, Issued), Error> {
        let (mut metadata, issued) = match kind {
            MethodKind::Dev if conf.production() => return Err(dev_refused()),
            MethodKind::Passphrase => {
                let passphrase = passphrase
                    .filter(|text| text.chars().count() >= 12)
                    .ok_or_else(|| Error::new("the passphrase method needs a passphrase of at least 12 characters"))?;
                (methods::passphrase::wrap(root, passphrase, conf)?, Issued::default())
            }
            MethodKind::Shamir => {
                let wrapped = methods::shamir::wrap(root, conf)?;
                (
                    wrapped.metadata,
                    Issued {
                        method_shares: wrapped.shares,
                        ..Issued::default()
                    },
                )
            }
            _ => (methods::automatic(kind)?.wrap(root, conf)?, Issued::default()),
        };
        metadata.insert("kind".to_string(), Value::String(kind.name().to_string()));
        Ok((metadata, issued))
    }

    fn unwrap_automatic(&self, inner: &Inner, kind: MethodKind, conf: &SealConf) -> Result<RootKey, Error> {
        let file = inner
            .file
            .as_ref()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        let root = methods::automatic(kind)?.unwrap(&file.method, conf)?;
        check_root(file, &root, OpenedBy::Method)?;
        Ok(root)
    }

    /// The root key is open: keep it, clear what led to it, and wake the waiters.
    fn opened(&self, inner: &mut Inner, root: RootKey) {
        inner.root = Some(root);
        inner.entered.clear();
        inner.entering = None;
        inner.failures = 0;
        inner.retry_at = None;
        inner.reason.clear();
        inner.operator_sealed = false;
        let marker = self.marker();
        if marker.exists() {
            if let Err(err) = std::fs::remove_file(&marker) {
                tracing::error!("Could not remove {}: {err}", marker.display());
            }
        }
        self.unsealed.store(true, Ordering::SeqCst);
        self.changed.notify_all();
        crate::security_events::note(crate::security_events::UNSEAL, "the root key is open");
    }

    /// Write `seal` over this runtime's file, with its MAC under the open root key (`file::stage`); the caller holds the
    /// file's lock.
    ///
    /// # Errors
    ///
    /// Sealed, or the file cannot be written.
    fn write(&self, inner: &Inner, seal: &mut SealFile) -> Result<(), Error> {
        let root = inner
            .root
            .as_ref()
            .ok_or_else(|| Error::new("sealed: seal.json is written only while unsealed"))?;
        file::stage(&self.path, seal, root)?.commit()
    }

    /// Write the open seal's file with its MAC when it has none: a seal written before it, opened as [`check_root`]
    /// lets one be (the dev seal, or by its recovery shares). A failure is logged; the next unseal tries again.
    fn add_mac(&self, inner: &mut Inner) {
        let (Some(root), Some(seal)) = (inner.root.as_ref(), inner.file.as_ref()) else {
            return;
        };
        if seal.mac.is_some() {
            return;
        }
        let mut seal = seal.clone();
        let written = file::lock(&self.path).and_then(|_held| file::stage(&self.path, &mut seal, root)?.commit());
        match written {
            Ok(()) => {
                if seal.method_kind() == MethodKind::Dev.name() {
                    tracing::info!("Wrote the MAC of the dev seal's file, written before it");
                } else {
                    tracing::warn!(
                        "Alert: this seal's file had no MAC (written before it) and was opened by its recovery shares: \
                         it has one now"
                    );
                }
                inner.file = Some(seal);
            }
            Err(err) => tracing::error!("Could not write the MAC of {}: {err}", self.path.display()),
        }
    }

    /// One unseal step: an automatic method's unseal, a passphrase, or a share.
    ///
    /// # Errors
    ///
    /// Another attempt is running, the wait after a wrong entry has not passed, the runtime has no seal, or the entry
    /// is wrong (counted, and the next wait doubles).
    pub fn unseal(&self, input: UnsealInput) -> Result<Status, Error> {
        let Some(_attempt) = moqui_lib::sync::try_lock(&self.attempt) else {
            return Err(Error::new("another unseal attempt is running; try again when it ends"));
        };
        let conf = self.conf();
        let mut inner = self.inner();
        if inner.root.is_some() {
            return Ok(self.status_of(&inner));
        }
        if let Some(wait) = inner.retry_at.and_then(|at| at.checked_duration_since(Instant::now())) {
            return Err(Error::new(format!(
                "wait {:.1} s before the next unseal attempt (after a wrong entry)",
                wait.as_secs_f64()
            )));
        }
        if inner.file.is_none() {
            inner.file = file::load(&self.path)?;
        }
        let kind = match inner.file.as_ref() {
            Some(file) => MethodKind::parse(file.method_kind())?,
            None => {
                return Err(Error::new(
                    "this runtime has no seal yet: `moqui operator init` makes it",
                ))
            }
        };
        if kind == MethodKind::Dev && conf.production() {
            return Err(dev_refused());
        }
        let opened = match input {
            UnsealInput::Automatic if kind.automatic() => self.unwrap_automatic(&inner, kind, &conf).map(Some),
            UnsealInput::Automatic => Err(Error::new(format!(
                "this seal ({}) is opened by an operator: give the passphrase or a share",
                kind.name()
            ))),
            UnsealInput::Passphrase(passphrase) if kind == MethodKind::Passphrase => {
                let file = inner
                    .file
                    .as_ref()
                    .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
                match methods::passphrase::unwrap(&file.method, &passphrase, &conf)? {
                    Some(root) => check_root(file, &root, OpenedBy::Method).map(|()| Some(root)),
                    None => Err(self.wrong_entry(&mut inner, &conf, "passphrase")),
                }
            }
            UnsealInput::Passphrase(_) => Err(Error::new(format!(
                "this seal ({}) takes no passphrase; a recovery share opens any seal (--recovery)",
                kind.name()
            ))),
            UnsealInput::Share(share) if kind == MethodKind::Shamir => {
                self.enter_share(&mut inner, &conf, share, "method")
            }
            UnsealInput::Share(_) => Err(Error::new(format!(
                "this seal ({}) takes no method share; a recovery share opens any seal (--recovery)",
                kind.name()
            ))),
            UnsealInput::Recovery(share) => self.enter_share(&mut inner, &conf, share, "recovery"),
        };
        match opened {
            Ok(Some(root)) => {
                self.opened(&mut inner, root);
                self.add_mac(&mut inner);
                tracing::info!("Unsealed by an operator ({})", kind.name());
            }
            Ok(None) => {}
            Err(err) => return Err(err),
        }
        Ok(self.status_of(&inner))
    }

    /// One share toward an unseal: the `shamir` method's (`kind` `method`) or a recovery share. A share that is not
    /// one of the split's is refused at once and counted; the root key once the threshold is entered.
    fn enter_share(
        &self,
        inner: &mut Inner,
        conf: &SealConf,
        share: Zeroizing<String>,
        kind: &'static str,
    ) -> Result<Option<RootKey>, Error> {
        let file = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        let (salt, hashes, threshold) = if kind == "recovery" {
            let recovery = file
                .recovery
                .as_ref()
                .ok_or_else(|| Error::new("this seal has no recovery shares (the dev seal)"))?;
            (
                recovery.salt.clone(),
                recovery.share_hashes.clone(),
                usize::from(recovery.threshold),
            )
        } else {
            let (salt, hashes) = methods::shamir::hashes(&file.method)?;
            (salt, hashes, methods::shamir::threshold(&file.method)?)
        };
        if inner.entering != Some(kind) {
            // shares of the other kind entered before are dropped: the two do not combine
            inner.entered.clear();
            inner.entering = Some(kind);
        }
        let what = if kind == "recovery" { "recovery share" } else { "share" };
        let Some(checked) = recovery::check(&share, &salt, &hashes)? else {
            if inner.entered.is_empty() {
                inner.entering = None;
            }
            return Err(self.wrong_entry(inner, conf, what));
        };
        for entered in &inner.entered {
            if recovery::check(entered, &salt, &hashes)?.is_some_and(|other| other.index == checked.index) {
                return Err(Error::new(format!("{what} {} is already entered", checked.index)));
            }
        }
        inner.entered.push(share);
        if inner.entered.len() < threshold {
            return Ok(None);
        }
        let mut shares = Vec::with_capacity(inner.entered.len());
        for entered in &inner.entered {
            if let Some(share) = recovery::check(entered, &salt, &hashes)? {
                shares.push(share);
            }
        }
        inner.entered.clear();
        inner.entering = None;
        let root = if kind == "recovery" {
            let recovery = file
                .recovery
                .as_ref()
                .ok_or_else(|| Error::new("this seal has no recovery shares"))?;
            recovery::open_root(&recovery::combine(&shares)?, recovery)?
        } else {
            methods::shamir::unwrap(&file.method, &shares)?
        };
        let by = if kind == "recovery" {
            OpenedBy::Recovery
        } else {
            OpenedBy::Method
        };
        check_root(&file, &root, by)?;
        Ok(Some(root))
    }

    /// Count a wrong passphrase or share: the wait before the next attempt doubles (§3.3), and an alert is logged.
    fn wrong_entry(&self, inner: &mut Inner, conf: &SealConf, what: &str) -> Error {
        inner.failures = inner.failures.saturating_add(1);
        let base = *lock(&self.base_delay);
        let doubled = base.saturating_mul(1_u32 << (inner.failures - 1).min(20));
        let wait = doubled.min(conf.unseal_max_delay.max(base));
        inner.retry_at = Some(Instant::now() + wait);
        tracing::error!(
            "Alert: a wrong {what} was entered to unseal this server ({} in a row); the next attempt waits {:.1} s",
            inner.failures,
            wait.as_secs_f64()
        );
        Error::new(format!(
            "wrong {what}: refused; the next attempt waits {:.1} s",
            wait.as_secs_f64()
        ))
    }

    /// Drop the root key and every share entered from memory now (§3.3, §3.5), and tell the watchers, which close the
    /// listeners. A start then waits for `unseal`, whatever the method.
    pub fn seal(&self) {
        let was_ephemeral;
        {
            let mut inner = self.inner();
            inner.root = None;
            inner.previous_proof = None;
            inner.entered.clear();
            inner.entering = None;
            inner.operator_sealed = true;
            was_ephemeral = inner.ephemeral;
            crate::security_events::note(
                crate::security_events::SEAL,
                "the root key and the opened secrets are dropped",
            );
            inner.ephemeral = false;
            if inner.held_shares.take().is_some() {
                tracing::error!(
                    "Sealed with the recovery shares of this server's first start still unread: they are dropped with \
                     every other key, and no copy is left; once unsealed make new ones as root with `moqui operator \
                     recovery-shares`"
                );
            }
            self.unsealed.store(false, Ordering::SeqCst);
            if inner.file.is_some() {
                let marker = self.marker();
                if let Err(err) = std::fs::write(&marker, "sealed by moqui operator seal\n") {
                    tracing::error!(
                        "Could not write {} ({err}): a restart with an automatic method unseals again",
                        marker.display()
                    );
                }
            }
            self.changed.notify_all();
        }
        // the opened secrets after the state lock is let go: a reader takes the state (the data key) before the cache
        lock(&self.secret_values).clear();
        keyring::forget_cached(self);
        if was_ephemeral {
            secrets::clear_ephemeral();
        }
        tracing::warn!("Sealed by an operator: the root key is dropped from memory and the listeners close");
        let watchers: Vec<_> = lock(&self.watchers)
            .iter()
            .map(|(_, watcher)| Arc::clone(watcher))
            .collect();
        for watcher in watchers {
            watcher();
        }
    }

    /// Run `callback` when the keeper is sealed, until the returned watch drops.
    pub fn on_seal(self: &Arc<Self>, callback: SealCallback) -> SealWatch {
        let id = self.next_watch.fetch_add(1, Ordering::Relaxed);
        lock(&self.watchers).push((id, callback));
        SealWatch {
            keeper: Arc::clone(self),
            id,
        }
    }

    /// The seed of this instance's unsealed proof ([`unsealed_proof_seed`]), while unsealed with a seal (not a boot
    /// whose root key is in memory only, which no manager can have seen).
    ///
    /// # Errors
    ///
    /// Sealed, or a boot with no seal.
    pub fn unsealed_proof_seed(&self) -> Result<moqui_vault::keys::Key32, Error> {
        let inner = self.inner();
        match inner.root.as_ref() {
            Some(_) if inner.ephemeral => Err(Error::new("this boot has no seal: its root key is in memory only")),
            Some(root) => Ok(unsealed_proof_seed(root)),
            None => Err(Error::new("sealed")),
        }
    }

    /// A new set of recovery shares in place of the old one, made but not yet kept: a managed instance whose recovery
    /// holder was replaced (plans/archive/Vault-Instances.md §4.5). The old shares open the seal until
    /// [`Self::commit_recovery_shares`] keeps the new set, which the instance does once its manager took the new
    /// deliveries; dropped, nothing changes.
    ///
    /// # Errors
    ///
    /// Sealed, a boot with no seal, or the dev seal (which has no shares).
    pub fn prepare_recovery_shares(&self) -> Result<(PreparedRecovery, Vec<Zeroizing<String>>), Error> {
        let conf = self.conf();
        let inner = self.inner();
        if inner.ephemeral {
            return Err(Error::new("this boot has no seal: its root key is in memory only"));
        }
        let file = inner
            .file
            .as_ref()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if file.recovery.is_none() {
            return Err(Error::new("this seal has no recovery shares (the dev seal)"));
        }
        let root = inner.root.as_ref().ok_or_else(|| Error::new("sealed"))?;
        let (recovery, shares) = recovery::make(root, &conf)?;
        Ok((
            PreparedRecovery {
                recovery,
                generation: file.generation,
                root_id: file.root_id.clone(),
            },
            shares,
        ))
    }

    /// Keep a prepared set of recovery shares in place of the old one: the old shares no longer open the seal, and
    /// still open a recovery bundle made before. Held ones of an automatic first start ([`Self::held_shares`]) are
    /// dropped. The method, the root key and every key under it stay.
    ///
    /// # Errors
    ///
    /// The seal changed since it was prepared (a rekey, a rotate-root or another set), or the file cannot be written.
    pub fn commit_recovery_shares(&self, prepared: PreparedRecovery) -> Result<(), Error> {
        let mut inner = self.inner();
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let mut seal = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if seal.generation != prepared.generation || seal.root_id != prepared.root_id {
            return Err(Error::new(
                "seal.json changed since the new recovery shares were made: they are dropped",
            ));
        }
        seal.recovery = Some(prepared.recovery);
        seal.generation += 1;
        self.write(&inner, &mut seal)?;
        inner.file = Some(seal);
        inner.held_shares = None;
        tracing::warn!("Kept a new set of recovery shares: the old ones no longer open this seal");
        Ok(())
    }

    /// The recovery shares an automatic init holds, read without taking them: a managed instance keeps them on the
    /// operator socket until its holders confirmed theirs. None when none are held.
    #[must_use]
    pub fn held_shares(&self) -> Option<Vec<Zeroizing<String>>> {
        self.inner().held_shares.clone()
    }

    /// The seed of the unsealed proof of the root key a rotate-root of this process replaced: the instance signs its
    /// new proof key with it, so its manager pins the new one (plans/archive/Vault-Instances.md §4.4). None after
    /// [`Self::forget_previous_proof`], a seal, or a restart.
    #[must_use]
    pub fn previous_proof_seed(&self) -> Option<moqui_vault::keys::Key32> {
        self.inner().previous_proof.clone()
    }

    /// Drop the previous root key's proof seed: the manager pinned the new one.
    pub fn forget_previous_proof(&self) {
        self.inner().previous_proof = None;
    }

    /// The recovery shares an automatic init held in memory, once (§6 "A first start with no seal.json").
    ///
    /// # Errors
    ///
    /// None are held: read already, or this seal was made by `moqui operator init`.
    pub fn take_shares(&self) -> Result<Vec<Zeroizing<String>>, Error> {
        self.inner()
            .held_shares
            .take()
            .ok_or_else(|| Error::new("no recovery shares are held: they were read already, or never held"))
            .inspect(|_| tracing::info!("The recovery shares held since this server's first start were read"))
    }
}

/// A new recovery split made but not yet kept ([`Keeper::prepare_recovery_shares`]): the seal's generation and root id it
/// was made for. Holds no share.
pub struct PreparedRecovery {
    recovery: file::Recovery,
    generation: u64,
    root_id: String,
}

impl std::fmt::Debug for PreparedRecovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedRecovery")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

/// The marker beside the seal file at `path` that an operator sealed it.
fn marker_of(path: &Path) -> PathBuf {
    path.with_file_name("sealed-by-operator")
}

/// The mark of an error by which the seal or its keyring refuses the keys ([`refusal`]).
#[derive(Debug)]
struct Refusal;

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the seal refuses its keys")
    }
}

impl std::error::Error for Refusal {}

/// An error that refuses the keys: the seal or the keyring's rows say so themselves, so no key read before is used
/// either. Any other error of the keyring (a database that does not answer) says nothing of the keys held.
fn refusal(message: impl Into<String>) -> Error {
    Error::new(message).with_source(Refusal)
}

/// Whether `err` is a [`refusal`].
fn is_refusal(err: &Error) -> bool {
    std::error::Error::source(err).is_some_and(|source| source.is::<Refusal>())
}

/// How a root key was unwrapped, for [`check_root`]: by the seal's method, or by its recovery shares.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenedBy {
    Method,
    Recovery,
}

/// Check that `root` is the root key `file` names, and that the file is as a keeper holding that key wrote it: its MAC
/// ([`SealFile::mac_for`]) matches. A file with no MAC, written before it, passes only as the dev seal (whose file holds
/// its root key anyway) or opened by its recovery shares; [`Keeper::add_mac`] then writes it.
fn check_root(file: &SealFile, root: &RootKey, by: OpenedBy) -> Result<(), Error> {
    use subtle::ConstantTimeEq as _;
    if !bool::from(root.id().as_bytes().ct_eq(file.root_id.as_bytes())) {
        return Err(Error::new("the unwrapped key is not this seal's root key"));
    }
    if file.mac.is_none() && by == OpenedBy::Recovery {
        return Ok(());
    }
    check_mac(file, root)
}

/// Check that `file`'s MAC matches under the open `root`. Only the dev seal may have none.
fn check_mac(file: &SealFile, root: &RootKey) -> Result<(), Error> {
    match &file.mac {
        Some(mac) if file.mac_matches(mac, root)? => Ok(()),
        Some(_) => {
            tracing::error!(
                "Alert: seal.json does not match its MAC: it was changed by something other than the keeper"
            );
            Err(Error::new(
                "seal.json was changed outside the keeper (its MAC does not match): put back the file the server \
                 wrote, or restore the recovery bundle",
            ))
        }
        None if file.method_kind() == MethodKind::Dev.name() => Ok(()),
        None => Err(Error::new(
            "seal.json has no MAC, written before it: open it once with its recovery shares (`moqui operator unseal \
             --recovery`), which writes it",
        )),
    }
}

#[cfg(test)]
mod tests;
