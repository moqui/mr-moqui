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

//! The server's secrets out of `.env` (plans/archive/Sealed-Secrets.md §3.1, S4). A secret has a name: a conf selector
//! (`webapp-list/webapp[webroot]/session-config@cookie-key`) or one of its own (`edge-member-key`, `tls-key/<name>`).
//! The secrets needed before the database opens, the **bootstrap secrets** ([`is_bootstrap`]: the crypt passes, the
//! datasource passwords, the embedded Postgres passwords (the superuser's is the transactional datasource's) and the
//! edge member key), are kept in `seal.json` under a key derived from the root key (`super::bootstrap`); every other
//! one is a `moqui.security.SecretValue` row, sealed with AES-256-GCM under the SecretValue data key with
//! "SecretValue", the name and the generation as associated data. A secret the conf schema marks generated, left at
//! `CHANGEME`, is made on first use into its place, never into `.env`.
//!
//! The rule of a conf secret: a value the conf files, the environment or `runtime/.env` give wins (an operator's, read
//! as before and named in a warning when it is `.env`'s); the store answers when the conf leaves it empty or at
//! `CHANGEME`. Code reads a secret by its handle ([`get`], `ExecutionContextFactory::secret`), a zeroizing value. The
//! conf readers that still take a `String` (`conf_env::setting`, `ExecutionContextFactory::conf_value`) reach the store
//! through a transitional shim in `conf_value` until each moves to the handle.
//!
//! A boot with no seal (an unattended boot of a production instance before `moqui operator init`: a tool, a test, the
//! desktop app) holds its root key in memory only and keeps nothing under it: an operator's put is refused, naming
//! `moqui operator init`; the crypt pass is left unset unless the conf files or the environment give one, so the first
//! encrypt or decrypt of a field fails with that error; and a session or signing key it makes lives in this process's
//! memory only, logged as an error once, never in `.env`. `moqui load` refuses such a boot. A production server never
//! boots so: its gate makes the seal first.
//!
//! The SecretValue rows are read once into memory and read again after [`REFRESH`], so a secret another member put is
//! seen within it. What is kept for the whole process or recorded is read in a transaction of its own ([`read_apart`]):
//! the caller's may see rows that nobody else does. With no connection free for one at once, the values in memory are
//! used on.
//!
//! `seal.json` names the newest generation of each row (`SealFile::secret_generations`), recorded once the row is there:
//! by the member that wrote it, and by the others as they read it. A row of an earlier generation, put back by a writer
//! of the database or by a restored backup, is refused by name until the secret is put again or an operator takes what
//! the database holds ([`operator_accept`]), either of which writes the row above the generation recorded. A secret that
//! is removed leaves a row that says so, of the next generation, so every member refuses the row before it; one whose
//! row is gone (a clean database under a kept seal) is made again above the generation recorded.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use moqui_lib::node::path::{self, AttrPath};
use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::{lock, read, write};
use moqui_vault::keys::Key32;
use moqui_vault::rng::OsRng;
use zeroize::Zeroizing;

use super::settle::RowKeys;
use super::{decode, encode, origin, Keeper};
use crate::context::conf_schema;
use crate::context::{Error, ErrorKind, ExecutionContextFactory};
use crate::entity::{EntityFacade, EntityList};
use crate::transaction::TransactionAttribute;

/// The entity of the stored secrets.
pub const ENTITY: &str = "moqui.security.SecretValue";
/// The field key's pass from before the keyring, a bootstrap secret: without a seal the field key is derived from it,
/// and with one it still decrypts what was written under it.
pub const CRYPT_PASS: &str = "entity-facade@crypt-pass";
/// The decrypt-only alternate pass.
pub const CRYPT_PASS_OLD: &str = "entity-facade@crypt-pass-old";
/// The transactional datasource's password, and on the embedded cluster its superuser's.
pub const DATASOURCE_PASSWORD: &str = "entity-facade/datasource[transactional]@password";
/// A cluster member's own edge link key (plans/archive/Edge-Node2.md §4.11), which each member's `seal.json` holds.
pub const EDGE_MEMBER_KEY: &str = "edge-member-key";
/// The superuser password of a dedicated embedded search cluster (`runtime/db/search`).
pub const SEARCH_CLUSTER_PASSWORD: &str = "search-cluster-password";
/// The password of the embedded cluster's application role, which every pool of the server signs in with (ASVS 13.2.2).
/// The start that runs the postmaster gives the role the seal's, so one put or removed here takes effect there.
pub const EMBEDDED_APP_PASSWORD: &str = "embedded-app-password";
/// The password of the embedded cluster's replication role, which a physical backup signs in with.
pub const EMBEDDED_REPLICATION_PASSWORD: &str = "embedded-replication-password";
/// [`EMBEDDED_APP_PASSWORD`] of a dedicated embedded search cluster.
pub const SEARCH_CLUSTER_APP_PASSWORD: &str = "search-cluster-app-password";
/// [`EMBEDDED_REPLICATION_PASSWORD`] of a dedicated embedded search cluster.
pub const SEARCH_CLUSTER_REPLICATION_PASSWORD: &str = "search-cluster-replication-password";
/// The bootstrap secrets that have a name of their own, not a conf selector. The server makes each again when it is
/// removed; a search cluster's data is rebuilt from the database's.
const OWN_BOOTSTRAP: [&str; 6] = [
    EDGE_MEMBER_KEY,
    SEARCH_CLUSTER_PASSWORD,
    EMBEDDED_APP_PASSWORD,
    EMBEDDED_REPLICATION_PASSWORD,
    SEARCH_CLUSTER_APP_PASSWORD,
    SEARCH_CLUSTER_REPLICATION_PASSWORD,
];
/// The prefix of a TLS private key an operator puts for `runtime/cert/<name>.crt`: `tls-key/<name>`.
pub const TLS_KEY_PREFIX: &str = "tls-key/";
/// The cluster's TLS certificate and key, made together.
pub const CLUSTER_CERT: &str = "cluster-member@tls-cert";
pub const CLUSTER_KEY: &str = "cluster-member@tls-key";

/// How long the opened SecretValue rows are used before they are read again: a secret another member of the cluster
/// put or removed is seen within it.
pub const REFRESH: Duration = Duration::from_secs(30);

/// How long a read of the rows waits for a connection of its own: a thread that waits for a second one while it holds
/// one could, with others that do, keep each of them waiting.
const WAIT: Duration = Duration::from_millis(100);
/// How soon the rows are read again after a read that failed.
const RETRY: Duration = Duration::from_secs(1);
/// The age of the values in use at which a read that fails is logged, once until one works.
const LATE: Duration = Duration::from_secs(90);

/// The opened SecretValue rows of one keeper, cleared when it seals.
#[derive(Default)]
pub(crate) struct Cache {
    values: HashMap<String, Zeroizing<String>>,
    /// Why each row of an earlier generation than `seal.json` names is refused, by the secret's name.
    refused: HashMap<String, String>,
    /// The generation of each row read or written here, by the secret's name.
    generations: HashMap<String, u64>,
    /// When the rows were read: none, and no values, before that.
    loaded_at: Option<Instant>,
    /// No read before then, after one that failed.
    retry_at: Option<Instant>,
    /// The error of a read that found rows of another seal, and until a read works.
    foreign: Option<String>,
    /// That the values are old was logged.
    late: bool,
    /// A thread reads the rows again: the others use the values.
    reading: bool,
    /// Counts what this process changed in the rows or here, so a read that began before a change is not kept over it.
    changes: u64,
}

impl Cache {
    pub(crate) fn clear(&mut self) {
        *self = Self {
            reading: self.reading,
            changes: self.changes + 1,
            ..Self::default()
        };
    }

    /// Take `value` as `name`'s, whose row of `generation` this process just wrote (none: that it was removed), unless
    /// another thread wrote a later one and came here first.
    fn changed(&mut self, name: &str, generation: u64, value: Option<Zeroizing<String>>) {
        self.changes += 1;
        if self.generations.get(name).is_some_and(|held| *held > generation) {
            return;
        }
        self.generations.insert(name.to_string(), generation);
        self.refused.remove(name);
        match value {
            // before the first read, which reads this one too
            Some(value) if self.loaded_at.is_some() => drop(self.values.insert(name.to_string(), value)),
            _ => drop(self.values.remove(name)),
        }
    }

    /// Whether this caller reads the rows now: always before the first read, and then one thread at a time.
    fn due(&self) -> bool {
        if !self.read_before() {
            return true;
        }
        let now = Instant::now();
        let old = self.foreign.is_some() || self.loaded_at.is_none_or(|at| now.duration_since(at) >= REFRESH);
        old && !self.reading && self.retry_at.is_none_or(|retry| now >= retry)
    }

    /// Whether there is an answer from a read before.
    fn read_before(&self) -> bool {
        self.loaded_at.is_some() || self.foreign.is_some()
    }

    fn find(&self, name: &str) -> Result<Found, Error> {
        if let Some(foreign) = &self.foreign {
            return Err(Error::new(foreign.as_str()));
        }
        Ok(match self.refused.get(name) {
            Some(refused) => Found::Refused(refused.clone()),
            None => Found::Value(self.values.get(name).cloned()),
        })
    }
}

/// What the store holds of one name.
enum Found {
    /// The secret; none when there is no row of it, or one that says it was removed.
    Value(Option<Zeroizing<String>>),
    /// Why the row is refused: it is of an earlier generation than `seal.json` names.
    Refused(String),
}

impl Found {
    fn value(self) -> Result<Option<Zeroizing<String>>, Error> {
        match self {
            Self::Value(value) => Ok(value),
            Self::Refused(why) => Err(Error::new(why)),
        }
    }
}

/// The turn of the thread that reads the rows again ([`Cache::reading`]), given back however the read ends.
struct Turn<'a>(&'a Keeper);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        lock(&self.0.secret_values).reading = false;
    }
}

/// One generation of a stored secret at a time in this process: the database decides between members.
static GENERATING: Mutex<()> = Mutex::new(());

/// The generated secrets of the boots with no seal, in this process's memory only, by name. A process: two runtimes
/// in one process (a test's gate and its member) share them, as a cluster's members share their store.
static EPHEMERAL: LazyLock<Mutex<HashMap<String, Zeroizing<String>>>> = LazyLock::new(Mutex::default);

/// Drop the secrets a boot with no seal held in memory: `seal` drops every key.
pub(crate) fn clear_ephemeral() {
    lock(&EPHEMERAL).clear();
}

/// Every secret name this process has seen in a store, lower case, for the scripts' `System.getProperty`, which
/// answers none of them ([`is_secret_name`]).
static NAMES: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(RwLock::default);

fn note_name(name: &str) {
    let lower = name.trim().to_ascii_lowercase();
    if !read(&NAMES).contains(&lower) {
        write(&NAMES).insert(lower);
    }
}

/// Whether `name` names a stored secret: a bootstrap secret, a TLS key, or a name a store of this process holds. A
/// script's `System.getProperty` answers none of them (SEC-SCR-03).
#[must_use]
pub fn is_secret_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.starts_with(TLS_KEY_PREFIX) || is_bootstrap(&lower) || read(&NAMES).contains(&lower)
}

/// A secret's name as it is kept: a selector in its canonical spelling, else the name trimmed.
#[must_use]
pub fn canonical(name: &str) -> String {
    let name = name.trim();
    if name.contains('@') {
        if let Ok(parsed) = AttrPath::parse(name) {
            return parsed.selector();
        }
    }
    name.to_string()
}

/// The name an operator gives a secret, trimmed: one with an `=` or white space in it, as `NAME=VALUE` or a value in
/// the name's place has, is refused, by a text that does not repeat it.
///
/// # Errors
///
/// No name, or such a one.
pub fn given_name(name: &str) -> Result<&str, Error> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::new("name the secret: secret put|rm|accept <name>"));
    }
    if name.contains(|ch: char| ch == '=' || ch.is_whitespace() || ch.is_control()) {
        return Err(Error::new(
            "a secret's name has no \"=\" and no white space: give the name alone; its value is asked for, or read from \
             the standard input or with --file, never from the command line",
        ));
    }
    Ok(name)
}

/// Whether `name` is a bootstrap secret, kept in `seal.json` (§6 "What the root key wraps before S1"): the crypt
/// passes, a datasource's password (the embedded cluster's superuser's is the transactional one's), the passwords of
/// the embedded clusters' other roles and the edge member key.
#[must_use]
pub fn is_bootstrap(name: &str) -> bool {
    let name = canonical(name);
    if has_own_name(&name) {
        return true;
    }
    let Ok(parsed) = AttrPath::parse(&name) else {
        return false;
    };
    let steps: Vec<&str> = parsed.steps.iter().map(|step| step.element.as_str()).collect();
    match steps.as_slice() {
        ["entity-facade"] => matches!(parsed.attribute.as_str(), "crypt-pass" | "crypt-pass-old"),
        ["entity-facade", "datasource"] => parsed.attribute == "password",
        _ => false,
    }
}

fn has_own_name(name: &str) -> bool {
    OWN_BOOTSTRAP.iter().any(|own| name.eq_ignore_ascii_case(own))
}

/// How a generated secret is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Made {
    /// 32 random bytes, base64.
    Random,
    /// The cluster's TLS certificate and key, together.
    ClusterPair,
}

/// How the secret `name` is made when the conf leaves it at `CHANGEME`: the conf schema marks it generated, or it is
/// half of the cluster pair. Never a bootstrap secret, which the boot makes.
fn made(name: &str) -> Option<Made> {
    if name == CLUSTER_CERT || name == CLUSTER_KEY {
        return Some(Made::ClusterPair);
    }
    if is_bootstrap(name) {
        return None;
    }
    let parsed = AttrPath::parse(name).ok()?;
    let steps: Vec<&str> = parsed.steps.iter().map(|step| step.element.as_str()).collect();
    conf_schema::unit(&steps)?
        .secrets
        .iter()
        .any(|(attribute, mark)| *attribute == parsed.attribute && *mark == conf_schema::Secret::Generated)
        .then_some(Made::Random)
}

/// Whether a conf value leaves its secret to the store: empty, or the `CHANGEME` placeholder.
#[must_use]
pub fn left_to_store(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || value.ends_with("CHANGEME")
}

/// What `moqui operator init` is needed for, in an error.
fn no_seal(what: &str) -> Error {
    Error::new(format!(
        "{what}: this boot has no seal (a production instance before `moqui operator init`) and holds its root key in \
         memory only, so it keeps no secret; start the server and run `moqui operator init`, or give the value in the \
         environment (plans/archive/Sealed-Secrets.md S4)"
    ))
}

fn ad(name: &str, generation: u64) -> [Vec<u8>; 3] {
    [
        b"SecretValue".to_vec(),
        name.as_bytes().to_vec(),
        generation.to_be_bytes().to_vec(),
    ]
}

/// What the associated data of a removed secret's row ends with.
const REMOVED: &[u8] = b"removed";

/// `value` sealed under `key` as the row `name` of `generation` keeps it, base64; none, that the secret was removed.
fn seal_value(key: &Key32, name: &str, generation: u64, value: Option<&str>) -> String {
    let ad = ad(name, generation);
    let mut parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    if value.is_none() {
        parts.push(REMOVED);
    }
    encode(&moqui_vault::aead::seal(
        key,
        &parts,
        value.unwrap_or_default().as_bytes(),
        &mut OsRng,
    ))
}

/// The value a row keeps; none in one that says the secret was removed.
fn open_value(keys: &RowKeys, name: &str, generation: u64, sealed: &str) -> Result<Option<Zeroizing<String>>, Error> {
    let ad = ad(name, generation);
    let mut parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    let sealed = decode(sealed)?;
    if let Some(opened) = keys.open(&parts, &sealed) {
        return text(opened).map(Some);
    }
    parts.push(REMOVED);
    match keys.open(&parts, &sealed) {
        Some(_) => Ok(None),
        None => Err(Error::new(format!(
            "the SecretValue {name} does not open (moved, changed, or of another root key)"
        ))),
    }
}

/// [`open_value`] of the row `row`.
fn open_row(keys: &RowKeys, row: &crate::entity::EntityValue) -> Result<Option<Zeroizing<String>>, Error> {
    open_value(
        keys,
        &field(row, "secretName"),
        generation_of(row),
        &field(row, "sealedValue"),
    )
}

/// Refuse the row `name` of `generation` when `seal.json` names a later one, `recorded`.
fn check_generation(name: &str, generation: u64, recorded: Option<u64>) -> Result<(), Error> {
    match recorded.filter(|recorded| generation < *recorded) {
        None => Ok(()),
        Some(recorded) => Err(Error::new(format!(
            "the stored secret {name} in the database is generation {generation}, and this server's seal.json names \
             generation {recorded}: its row was put back to an earlier one, and is not used. Put the secret again \
             (moqui operator secret put {name}); or, where you restored the database from a backup, take the one it \
             holds (moqui operator secret accept {name}, or all)"
        ))),
    }
}

impl Keeper {
    /// The newest generation of each `SecretValue` row that `seal.json` names, as this keeper read it last
    /// ([`Keeper::secret_value_key`] reads it again).
    fn secret_generations(&self) -> BTreeMap<String, u64> {
        self.inner()
            .file
            .as_ref()
            .map(|seal| seal.secret_generations.clone())
            .unwrap_or_default()
    }

    /// Record the generations `seen` in `seal.json`, each when it is newer than the one there; never lowered.
    pub(super) fn record_secret_generations(&self, seen: &[(String, u64)]) -> Result<(), Error> {
        let raise = |held: &mut BTreeMap<String, u64>| {
            let mut raised = false;
            for (name, generation) in seen {
                if held.get(name).is_none_or(|held| held < generation) {
                    held.insert(name.clone(), *generation);
                    raised = true;
                }
            }
            raised
        };
        let mut inner = self.inner();
        let Some(seal) = inner.file.as_ref() else {
            return Err(Error::new("no seal yet: the stored secrets are kept once unsealed"));
        };
        if !raise(&mut seal.secret_generations.clone()) {
            return Ok(());
        }
        let held = super::file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let Some(mut seal) = inner.file.clone() else {
            return Err(Error::new("no seal yet: the stored secrets are kept once unsealed"));
        };
        if raise(&mut seal.secret_generations) {
            self.write(&inner, &mut seal)?;
            inner.file = Some(seal);
        }
        Ok(())
    }
}

/// Record the generations `seen` in the database, once they are committed there. A failure is logged, as the rows are
/// kept: the next read of them tries again, and it is answered for the operator who put one. Not in a simulation, whose
/// rows go when it ends.
fn record(keeper: &Keeper, facade: &EntityFacade, seen: &[(String, u64)]) -> Option<String> {
    if seen.is_empty() || facade.sim_active() {
        return None;
    }
    let err = keeper.record_secret_generations(seen).err()?;
    let said = format!(
        "seal.json does not name the newest generation of the stored secrets yet: {err}. The server tries again each time \
         it reads them, and until then an earlier row put back in the database would be taken for the current one: look at \
         the owner, the mode and the free space of runtime/db"
    );
    tracing::error!("{said}");
    Some(said)
}

fn text(bytes: Zeroizing<Vec<u8>>) -> Result<Zeroizing<String>, Error> {
    match std::str::from_utf8(&bytes) {
        Ok(text) => Ok(Zeroizing::new(text.to_string())),
        Err(_) => Err(Error::new("a stored secret is not text")),
    }
}

fn field(row: &crate::entity::EntityValue, name: &str) -> String {
    row.get(name).map(to_plain_string).unwrap_or_default()
}

fn generation_of(row: &crate::entity::EntityValue) -> u64 {
    field(row, "generation").trim().parse().unwrap_or(0)
}

/// Run `body` with authorization off: the store is the server's own, whoever's request reads a secret.
fn unchecked<T>(body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let _authz = (moqui_entity::hooks::get().disable_authz)();
    body()
}

/// Read rows as the database holds them committed, in a transaction of their own: what a caller's reads may be of a
/// snapshot, of an earlier find it repeats, or its own and rolled back later. An error of kind `Unavailable` when no
/// connection is free within [`WAIT`].
fn read_apart<T>(facade: &EntityFacade, read: impl FnOnce() -> Result<T, moqui_lib::error::Error>) -> Result<T, Error> {
    let read = || {
        let _authz = (moqui_entity::hooks::get().disable_authz)();
        read()
    };
    Ok(facade.transactions_for(ENTITY)?.run_apart(WAIT, read)?)
}

/// The rows of the store as [`open_rows`] opened them.
#[derive(Default)]
struct Loaded {
    values: HashMap<String, Zeroizing<String>>,
    /// [`Cache::refused`].
    refused: HashMap<String, String>,
    /// The generation of each row that opens, for [`record`].
    generations: Vec<(String, u64)>,
    /// The names that `seal.json` has a generation of, and the database no row.
    missing: Vec<String>,
}

/// The names that were logged as recorded and missing, once in a process: the rows are read again and again.
fn note_missing(names: &[String]) {
    static LOGGED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut logged = lock(&LOGGED);
    let new: Vec<&str> = names
        .iter()
        .filter(|name| logged.insert((*name).clone()))
        .map(String::as_str)
        .collect();
    if !new.is_empty() {
        tracing::error!(
            "Alert: seal.json names the stored secrets {}, and the database holds no row of them: they were deleted \
             there, or this is another database, or a cleaned one. Put each again (moqui operator secret put NAME), or \
             restore the database from a backup; one that the server makes itself is made again as it is used",
            new.join(", ")
        );
    }
}

/// Every row of the store, opened, by name. A row that does not open is logged and left out (failure tolerance): the
/// others still serve; one of an earlier generation than `recorded` names is logged and refused by name.
///
/// When there are rows and none opens, this member's seal is not the cluster's (a member that made a seal of its own
/// against a shared database): that is refused, with an alert, so it neither makes secrets of its own beside the
/// cluster's nor writes fields under another crypt pass. Not when an operator gave the database to this seal
/// ([`origin::take_over`]), as `ours` tells: what is left there of the one before counts as not there.
fn open_rows(
    key: &RowKeys,
    recorded: &BTreeMap<String, u64>,
    rows: &EntityList,
    ours: impl FnOnce() -> bool,
) -> Result<Loaded, Error> {
    let mut out = Loaded::default();
    let mut there = BTreeSet::new();
    for row in rows.iter() {
        let (name, generation) = (field(row, "secretName"), generation_of(row));
        there.insert(name.clone());
        let value = match open_row(key, row) {
            Ok(value) => value,
            Err(err) => {
                tracing::error!("{err}; it is left out");
                continue;
            }
        };
        note_name(&name);
        if let Err(err) = check_generation(&name, generation, recorded.get(&name).copied()) {
            out.refused.insert(name.clone(), err.to_string());
        } else if let Some(value) = value {
            out.values.insert(name.clone(), value);
        }
        out.generations.push((name, generation));
    }
    if out.generations.is_empty() && !rows.is_empty() && !ours() {
        let message = format!(
            "none of the {} {ENTITY} rows opens under this server's seal: its seal is not the one this database's \
             secrets were kept under (a cluster member that made a seal of its own). Start it from the first member's \
             recovery bundle (moqui operator init --from) and rekey (plans/archive/Sealed-Secrets.md S4)",
            rows.len()
        );
        tracing::error!("Alert: {message}");
        return Err(Error::new(message));
    }
    out.missing = recorded.keys().filter(|name| !there.contains(*name)).cloned().collect();
    for refused in out.refused.values() {
        tracing::error!("Alert: {refused}");
    }
    note_missing(&out.missing);
    Ok(out)
}

/// How many rows the store holds, and whether one of them opens under `keys`.
pub(super) fn opens_any(keys: &RowKeys, facade: &EntityFacade) -> Result<(usize, bool), Error> {
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    let any = rows.iter().any(|row| open_row(keys, row).is_ok());
    Ok((rows.len(), any))
}

/// The names of the stored secrets that do not open under `keys`.
pub(super) fn unopened(keys: &RowKeys, facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    Ok(rows
        .iter()
        .filter(|row| open_row(keys, row).is_err())
        .map(|row| field(row, "secretName"))
        .collect())
}

/// The secret `name` from its row in the database now, and the row's generation when it was read apart
/// ([`read_apart`]), and so may be kept for the process. In a simulation, and with no connection free for that, the row
/// is the one the caller's transaction sees: good for this call alone, and nothing is recorded of it.
fn read_row(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<(Found, Option<u64>), Error> {
    let row = || facade.find(ENTITY)?.eq("secretName", Value::string(name)).one();
    if !facade.sim_active() {
        let key = keeper.secret_value_key()?;
        // before the row, which is written before it is recorded
        let recorded = keeper.secret_generations().get(name).copied();
        match read_apart(facade, row) {
            Ok(row) => {
                let found = open_found(&key, recorded, name, row.as_ref())?;
                if let (Found::Value(_), Some(row)) = (&found, &row) {
                    record(keeper, facade, &[(name.to_string(), generation_of(row))]);
                }
                return Ok((found, row.as_ref().map(generation_of)));
            }
            Err(err) if ErrorKind::of(&err) == ErrorKind::Unavailable => {}
            Err(err) => return Err(err),
        }
    }
    Ok((read_here(keeper, facade, name)?, None))
}

/// The secret `name` from the row that the caller's transaction sees, on the connection it has.
fn read_here(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Found, Error> {
    let key = keeper.secret_value_key()?;
    let recorded = keeper.secret_generations().get(name).copied();
    let row = unchecked(|| Ok(facade.find(ENTITY)?.eq("secretName", Value::string(name)).one()?))?;
    open_found(&key, recorded, name, row.as_ref())
}

fn open_found(
    key: &RowKeys,
    recorded: Option<u64>,
    name: &str,
    row: Option<&crate::entity::EntityValue>,
) -> Result<Found, Error> {
    let Some(row) = row else {
        return Ok(Found::Value(None));
    };
    let value = open_row(key, row)?;
    Ok(match check_generation(name, generation_of(row), recorded) {
        Ok(()) => Found::Value(value),
        Err(refused) => Found::Refused(refused.to_string()),
    })
}

/// Move every row under an earlier one of `keys` to the one written now, each in a transaction of its own: how many were
/// moved, and how many were not, each logged.
pub(super) fn move_rows(keys: &RowKeys, facade: &EntityFacade) -> Result<(usize, usize), Error> {
    let written = keys.written();
    let open = |keys: &RowKeys, row: &crate::entity::EntityValue| open_row(keys, row).ok();
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.list()?))?;
    let (mut moved, mut left) = (0, 0);
    for row in rows.iter() {
        // one that opens under no key is another seal's, or changed: each load of the rows says so
        if open(&written, row).is_some() || open(keys, row).is_none() {
            continue;
        }
        let name = field(row, "secretName");
        let done = facade
            .transactions_for(ENTITY)?
            .run(TransactionAttribute::ForceNew, None, || {
                let _authz = (moqui_entity::hooks::get().disable_authz)();
                let Some(mut row) = facade
                    .find(ENTITY)?
                    .eq("secretName", Value::string(name.as_str()))
                    .for_update(true)
                    .one()?
                else {
                    return Ok(false);
                };
                if open(&written, &row).is_some() {
                    return Ok(false);
                }
                let Some(value) = open(keys, &row) else {
                    return Ok(false);
                };
                let value = value.as_deref().map(String::as_str);
                let sealed = seal_value(&keys.write, &name, generation_of(&row), value);
                row.set("sealedValue", Value::string(sealed));
                row.update(facade)?;
                Ok(true)
            });
        match done {
            Ok(done) => moved += usize::from(done),
            Err(err) => {
                left += 1;
                tracing::error!(error = %err, "the {ENTITY} row {name} was not moved to the new root key's keys");
            }
        }
    }
    Ok((moved, left))
}

/// The keys a row is written with now: refused where the rows are under a root key this seal does not have, as no other
/// server would open the one written here ([`origin::claim`]).
fn writing_keys(keeper: &Keeper, facade: &EntityFacade) -> Result<RowKeys, Error> {
    if keeper.seal_file().is_none() {
        return Err(no_seal("no secret is kept"));
    }
    origin::claim(keeper, facade)?;
    keeper.secret_value_key()
}

/// The row `name`, locked until the transaction it is read in ends.
fn locked_row(
    facade: &EntityFacade,
    name: &str,
) -> Result<Option<crate::entity::EntityValue>, moqui_lib::error::Error> {
    facade
        .find(ENTITY)?
        .eq("secretName", Value::string(name))
        .for_update(true)
        .one()
}

/// The generation above `recorded` and above that of `held`, a row that opens: one that does not says nothing.
fn next_generation(keys: &RowKeys, held: Option<&crate::entity::EntityValue>, recorded: Option<u64>) -> u64 {
    held.filter(|row| open_row(keys, row).is_ok())
        .map_or(0, generation_of)
        .max(recorded.unwrap_or(0))
        .saturating_add(1)
}

/// Write `value` (none: that the secret was removed) as the row `name` of `generation`, over the row `held` if any.
fn put_row(
    keys: &RowKeys,
    facade: &EntityFacade,
    held: bool,
    name: &str,
    generation: u64,
    value: Option<&str>,
) -> Result<(), moqui_lib::error::Error> {
    let mut row = facade.make_value(ENTITY)?;
    row.set("secretName", Value::string(name));
    row.set("generation", Value::I64(i64::try_from(generation).unwrap_or(i64::MAX)));
    row.set(
        "sealedValue",
        Value::string(seal_value(&keys.write, name, generation, value)),
    );
    if held {
        row.update(facade)
    } else {
        row.create(facade)
    }
}

/// Write `value` as the row `name`, its generation above the row's and the one `seal.json` names, in a transaction of
/// its own, and record it: the generation, and what [`record`] says of it.
fn write_row(keeper: &Keeper, facade: &EntityFacade, name: &str, value: &str) -> Result<(u64, Option<String>), Error> {
    let keys = writing_keys(keeper, facade)?;
    let recorded = keeper.secret_generations().get(name).copied();
    let generation = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let held = locked_row(facade, name)?;
            let generation = next_generation(&keys, held.as_ref(), recorded);
            put_row(&keys, facade, held.is_some(), name, generation, Some(value))?;
            Ok(generation)
        })?;
    let warning = record(keeper, facade, &[(name.to_string(), generation)]);
    note_name(name);
    Ok((generation, warning))
}

/// Create the rows of one generated secret (both halves of the cluster pair together) in one transaction, and give
/// their generations in the order of `rows`: none of them, and none, when any is there already, but for one that says
/// its secret was removed, which is replaced. A row another member creates at the same time fails the whole transaction
/// (a duplicate key), which the caller reads as a lost race.
fn create_rows(
    keeper: &Keeper,
    facade: &EntityFacade,
    rows: &[(String, Zeroizing<String>)],
) -> Result<Option<Vec<u64>>, Error> {
    let keys = writing_keys(keeper, facade)?;
    let recorded = keeper.secret_generations();
    let mut made = Vec::with_capacity(rows.len());
    let created = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            for (name, _) in rows {
                let recorded = recorded.get(name).copied();
                let held = locked_row(facade, name)?;
                let free = held.as_ref().is_none_or(|row| {
                    matches!(open_row(&keys, row), Ok(None))
                        && check_generation(name, generation_of(row), recorded).is_ok()
                });
                if !free {
                    return Ok(false);
                }
                made.push((held.is_some(), next_generation(&keys, held.as_ref(), recorded)));
            }
            for ((name, value), (held, generation)) in rows.iter().zip(&made) {
                put_row(&keys, facade, *held, name, *generation, Some(value))?;
            }
            Ok(true)
        })?;
    if created {
        let seen: Vec<(String, u64)> = rows
            .iter()
            .zip(&made)
            .map(|((name, _), (_, generation))| (name.clone(), *generation))
            .collect();
        for (name, generation) in seen.iter().filter(|(name, _)| recorded.contains_key(name)) {
            tracing::warn!(
                "The stored secret {name} was made again, as generation {generation}: its row was removed, or the \
                 database is a new or cleaned one under a kept seal"
            );
        }
        record(keeper, facade, &seen);
    }
    for (name, _) in rows {
        note_name(name);
    }
    Ok(created.then(|| made.into_iter().map(|(_, generation)| generation).collect()))
}

/// The secret `name` of a store: a bootstrap secret from `seal.json`, else a SecretValue row (all rows are read once
/// and kept in memory until the keeper seals). `None` when there is none.
///
/// # Errors
///
/// The server is sealed, or the store cannot be read.
pub fn read_from(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Option<Zeroizing<String>>, Error> {
    let name = canonical(name);
    if is_bootstrap(&name) {
        return keeper.bootstrap_secret(&name)?.map(text).transpose();
    }
    if keeper.is_ephemeral() {
        return Ok(lock(&EPHEMERAL).get(&name).cloned());
    }
    find(keeper, facade, &name)?.value()
}

/// The SecretValue row `name`, from the rows in memory, read again when they are due.
fn find(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Found, Error> {
    if !keeper.is_unsealed() {
        return Err(Error::new("sealed: the stored secrets open only once unsealed"));
    }
    if facade.sim_active() {
        return read_here(keeper, facade, name);
    }
    let (changes, _turn) = {
        let mut cache = lock(&keeper.secret_values);
        if !cache.due() {
            return cache.find(name);
        }
        let again = cache.read_before();
        cache.reading |= again;
        (cache.changes, again.then(|| Turn(keeper)))
    };
    // the data key first (it takes the keeper's state, which `seal` holds before the cache), and the rows read with no
    // lock held
    let key = keeper.secret_value_key()?;
    // before the rows, each of which is written before it is recorded
    let recorded = keeper.secret_generations();
    let rows = match read_apart(facade, || facade.find(ENTITY)?.list()) {
        Ok(rows) => rows,
        Err(err) => return not_read(keeper, facade, name, err),
    };
    let mut loaded = match open_rows(&key, &recorded, &rows, || origin::check(keeper, facade).is_ok()) {
        Ok(loaded) => loaded,
        Err(err) => {
            // the other callers get the same until the rows are read again
            let mut cache = lock(&keeper.secret_values);
            if cache.changes == changes {
                cache.foreign = Some(err.to_string());
                cache.retry_at = Some(Instant::now() + RETRY);
            }
            return Err(err);
        }
    };
    record(keeper, facade, &loaded.generations);
    let mut cache = lock(&keeper.secret_values);
    if cache.changes == changes {
        cache.values = loaded.values;
        cache.refused = loaded.refused;
        cache.generations = loaded.generations.into_iter().collect();
        cache.loaded_at = Some(Instant::now());
        cache.retry_at = None;
        cache.foreign = None;
        cache.late = false;
        cache.changes += 1;
    } else if !cache.read_before() {
        // sealed, or a secret written, since the read began: the next one reads it
        return Ok(match loaded.refused.remove(name) {
            Some(refused) => Found::Refused(refused),
            None => Found::Value(loaded.values.remove(name)),
        });
    }
    cache.find(name)
}

/// The secret `name` when the rows could not be read (`err`): the value in memory, used on until a read works; before
/// the first read, with no connection free, the row as the caller sees it.
fn not_read(keeper: &Keeper, facade: &EntityFacade, name: &str, err: Error) -> Result<Found, Error> {
    let mut cache = lock(&keeper.secret_values);
    if cache.foreign.is_some() {
        cache.retry_at = Some(Instant::now() + RETRY);
        return cache.find(name);
    }
    let Some(loaded_at) = cache.loaded_at else {
        drop(cache);
        return match ErrorKind::of(&err) {
            ErrorKind::Unavailable => read_here(keeper, facade, name),
            _ => Err(err),
        };
    };
    cache.retry_at = Some(Instant::now() + RETRY);
    let late = !cache.late && loaded_at.elapsed() >= LATE;
    cache.late |= late;
    let found = cache.find(name);
    drop(cache);
    if late {
        tracing::warn!(
            "The stored secrets were last read {} seconds ago and are used as they were then: {err}. They are read as \
             soon as that works; one that another member of a cluster put or removed since is not seen until then. \
             When no connection is free for long, look for what holds them, or raise pool-maxsize of the \
             transactional datasource",
            loaded_at.elapsed().as_secs()
        );
    }
    found
}

/// The secret `name` read from its row now (not the opened rows kept in memory); none when there is no row.
///
/// # Errors
///
/// A bootstrap secret's name, sealed, a boot with no seal, or a row that does not open.
pub fn row_value(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Option<Zeroizing<String>>, Error> {
    let name = canonical(name);
    if name.is_empty() || is_bootstrap(&name) {
        return Err(Error::new(format!("{name} is not the name of a SecretValue row")));
    }
    if keeper.is_ephemeral() {
        return Err(no_seal(&format!("the secret {name} is not kept")));
    }
    if !keeper.is_unsealed() {
        return Err(Error::new("sealed: the stored secrets open only once unsealed"));
    }
    read_row(keeper, facade, &name)?.0.value()
}

/// Why the row of the secret `name` is refused, when it is of an earlier generation than `seal.json` names.
pub(crate) fn refused(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Option<Error> {
    if keeper.is_ephemeral() || is_bootstrap(name) {
        return None;
    }
    match find(keeper, facade, name) {
        Ok(Found::Refused(why)) => Some(Error::new(why)),
        _ => None,
    }
}

/// The secret `name`, read from its row now (not the opened rows kept in memory), or made by `make` and created when
/// there is no row: create-only, so a row another cluster member made meanwhile wins and is read. A row that does not
/// open, or is of an earlier generation than `seal.json` names, is an error and is never replaced (a key that cannot be
/// replaced, such as a managed instance's transit key, Vault-Instances M6), and a boot with no seal keeps nothing.
///
/// # Errors
///
/// A bootstrap secret's name, sealed, a boot with no seal, or a row that does not open or cannot be read or written.
pub fn row_or_create(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    make: impl FnOnce() -> Zeroizing<String>,
) -> Result<Zeroizing<String>, Error> {
    let name = canonical(name);
    if name.is_empty() || is_bootstrap(&name) {
        return Err(Error::new(format!("{name} is not the name of a SecretValue row")));
    }
    if keeper.is_ephemeral() {
        return Err(no_seal(&format!("the secret {name} is not kept")));
    }
    if !keeper.is_unsealed() {
        return Err(Error::new("sealed: the stored secrets open only once unsealed"));
    }
    let kept = || read_row(keeper, facade, &name)?.0.value();
    if let Some(kept) = kept()? {
        return Ok(kept);
    }
    // refused before a value is made
    writing_keys(keeper, facade)?;
    let value = make();
    if let Ok(Some(generations)) = create_rows(keeper, facade, &[(name.clone(), value.clone())]) {
        if let Some(generation) = generations.first() {
            // the rows in memory have it too, for a reader before they are read again
            keep(keeper, facade, &name, *generation, Some(value.clone()));
        }
        return Ok(value);
    }
    // a row another member made at the same time: its value, which is the one kept
    kept()?.ok_or_else(|| Error::new(format!("the secret {name} was neither made nor found")))
}

/// Keep `value` as the secret `name`: a bootstrap secret in `seal.json`, else a SecretValue row.
///
/// # Errors
///
/// The server is sealed or has no seal, or the store cannot be written.
pub fn write_to(keeper: &Keeper, facade: Option<&EntityFacade>, name: &str, value: &str) -> Result<(), Error> {
    write_warned(keeper, facade, name, value).map(drop)
}

/// [`write_to`], with what the one who put it should know: that `seal.json` could not record it.
fn write_warned(
    keeper: &Keeper,
    facade: Option<&EntityFacade>,
    name: &str,
    value: &str,
) -> Result<Option<String>, Error> {
    let name = canonical(name);
    if name.is_empty() {
        return Err(Error::new("a secret has a name"));
    }
    if keeper.is_ephemeral() {
        return Err(no_seal(&format!("the secret {name} is not kept")));
    }
    if is_bootstrap(&name) {
        keeper.set_bootstrap_secret(&name, value.as_bytes())?;
        note_name(&name);
        return Ok(None);
    }
    let facade = facade.ok_or_else(|| Error::new(format!("the secret {name} is kept once the database is open")))?;
    let (generation, warning) = write_row(keeper, facade, &name, value)?;
    let value = Zeroizing::new(value.to_string());
    keep(keeper, facade, &name, generation, Some(value));
    Ok(warning)
}

/// [`Cache::changed`], but not for a simulation, whose rows this thread alone sees.
fn keep(keeper: &Keeper, facade: &EntityFacade, name: &str, generation: u64, value: Option<Zeroizing<String>>) {
    if !facade.sim_active() {
        lock(&keeper.secret_values).changed(name, generation, value);
    }
}

/// Whether `name` is a pass the database's encrypted fields or its connection depend on: the crypt passes and the
/// datasource passwords, which an operator neither removes nor replaces unknowingly.
fn guarded(name: &str) -> bool {
    is_bootstrap(name) && !has_own_name(name)
}

/// `moqui operator secret put`: [`write_to`], refusing to replace the crypt pass unless `force`, and then keeping the
/// pass it replaces as `entity-facade@crypt-pass-old`, so the fields written under it still read. A warning
/// is for the operator: the secret is kept.
///
/// # Errors
///
/// As [`write_to`], or the crypt pass with no `force`.
pub fn operator_put(
    keeper: &Keeper,
    facade: Option<&EntityFacade>,
    name: &str,
    value: &str,
    force: bool,
) -> Result<Option<String>, Error> {
    let name = canonical(name);
    if name == CRYPT_PASS {
        if let Some(old) = keeper.bootstrap_secret(CRYPT_PASS)?.map(text).transpose()? {
            if old.as_str() != value {
                if !force {
                    return Err(Error::new(
                        "entity-facade@crypt-pass is the key of every encrypted field: a new one needs --force, and \
                         the one it replaces becomes entity-facade@crypt-pass-old (run the rewrap after)",
                    ));
                }
                write_to(keeper, facade, CRYPT_PASS_OLD, &old)?;
            }
        }
    }
    write_warned(keeper, facade, &name, value)
}

/// `moqui operator secret rm`: [`remove_from`], refused for a crypt pass or a datasource password, which the encrypted
/// fields and the database connection depend on. Whether there was one, and a warning for the operator: it is removed.
///
/// # Errors
///
/// As [`remove_from`], or a guarded name.
pub fn operator_remove(
    keeper: &Keeper,
    facade: Option<&EntityFacade>,
    name: &str,
) -> Result<(bool, Option<String>), Error> {
    let name = canonical(name);
    if guarded(&name) {
        return Err(Error::new(format!(
            "{name} is not removed: the encrypted fields or the database connection depend on it (put another with \
             `moqui operator secret put`)"
        )));
    }
    remove_warned(keeper, facade, &name)
}

/// A stored secret that waits for an operator: its row is of an earlier generation than `seal.json` names, as in a
/// database restored from a backup ([`waiting`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Waiting {
    pub name: String,
    /// The generation of the row, and the one `seal.json` names.
    pub held: u64,
    pub recorded: u64,
    /// When the row's value was written, in UTC.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub written: String,
    /// The row says that the secret was removed: taken, there is none.
    pub removed: bool,
}

/// The stored secrets that wait for an operator to take them ([`operator_accept`]): `name`, or `all`.
///
/// # Errors
///
/// The server is sealed or has no seal, the store cannot be read, or `name` does not wait so.
pub fn waiting(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Vec<Waiting>, Error> {
    let name = canonical(name);
    if keeper.is_ephemeral() {
        return Err(no_seal("no secret is kept"));
    }
    let keys = keeper.secret_value_key()?;
    let recorded = keeper.secret_generations();
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.list()?))?;
    let mut out = Vec::new();
    for row in rows.iter() {
        let one = field(row, "secretName");
        if name != "all" && one != name {
            continue;
        }
        let held = generation_of(row);
        // one that does not open is not used whichever it is
        let opened = open_row(&keys, row);
        match recorded.get(&one).filter(|recorded| held < **recorded) {
            Some(recorded) if name != "all" || opened.is_ok() => out.push(Waiting {
                held,
                recorded: *recorded,
                written: match row.get("lastUpdatedStamp") {
                    Some(Value::Timestamp(at)) => at.strftime("%Y-%m-%d %H:%M UTC").to_string(),
                    _ => String::new(),
                },
                removed: opened?.is_none(),
                name: one,
            }),
            None if name != "all" => return Err(nothing_to_accept(&name)),
            _ => {}
        }
    }
    if name != "all" && out.is_empty() {
        return Err(Error::new(format!("the database holds no secret {name}")));
    }
    out.sort_unstable_by(|one, other| one.name.cmp(&other.name));
    Ok(out)
}

fn nothing_to_accept(name: &str) -> Error {
    Error::new(format!(
        "the stored secret {name} is in use as the database holds it: there is nothing to accept"
    ))
}

/// What [`operator_accept`] did, by name.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    pub taken: Vec<String>,
    /// Why each other was not taken.
    pub failed: Vec<String>,
    /// For the operator, once: `seal.json` could not record those that were taken.
    pub warning: Option<String>,
}

/// `moqui operator secret accept`: take the rows that a restored database holds, each `listed` with the generation that
/// the operator was shown ([`waiting`]): each is written again above the generation `seal.json` names, so every member
/// of a cluster takes it, and a removed one stays removed.
///
/// # Errors
///
/// The server is sealed or has no seal, or the store cannot be read.
pub fn operator_accept(keeper: &Keeper, facade: &EntityFacade, listed: &[(String, u64)]) -> Result<Accepted, Error> {
    if keeper.is_ephemeral() {
        return Err(no_seal("no secret is kept"));
    }
    let keys = writing_keys(keeper, facade)?;
    let recorded = keeper.secret_generations();
    let mut out = Accepted::default();
    for (one, held) in listed {
        let one = canonical(one);
        match accept_row(&keys, facade, &one, *held, recorded.get(&one).copied()) {
            Ok((generation, value)) => {
                out.warning = record(keeper, facade, &[(one.clone(), generation)]).or(out.warning);
                keep(keeper, facade, &one, generation, value);
                out.taken.push(one);
            }
            Err(err) => out.failed.push(format!("{one}: {err}")),
        }
    }
    out.taken.sort_unstable();
    out.failed.sort_unstable();
    if !out.taken.is_empty() {
        crate::security_events::note(
            crate::security_events::SECRETS_ACCEPTED,
            &format!(
                "{}, as the database holds them, accepted by an operator",
                out.taken.join(", ")
            ),
        );
    }
    Ok(out)
}

/// Write the row `name`, of the generation `held` and an earlier one than `recorded`, again above it, in a transaction
/// of its own: the generation written and the secret, none when the row says that it was removed. The row keeps the
/// date its value was written.
fn accept_row(
    keys: &RowKeys,
    facade: &EntityFacade,
    name: &str,
    held: u64,
    recorded: Option<u64>,
) -> Result<(u64, Option<Zeroizing<String>>), Error> {
    let written = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let Some(mut row) = locked_row(facade, name)? else {
                return Ok(Err(Error::new(format!("the database holds no secret {name}"))));
            };
            let value = match open_row(keys, &row) {
                Ok(value) => value,
                Err(err) => return Ok(Err(err)),
            };
            if generation_of(&row) != held {
                return Ok(Err(Error::new(
                    "its row changed since it was listed: run the command again",
                )));
            }
            if check_generation(name, generation_of(&row), recorded).is_ok() {
                return Ok(Err(nothing_to_accept(name)));
            }
            let generation = next_generation(keys, Some(&row), recorded);
            row.set("generation", Value::I64(i64::try_from(generation).unwrap_or(i64::MAX)));
            let text = value.as_deref().map(String::as_str);
            row.set(
                "sealedValue",
                Value::string(seal_value(&keys.write, name, generation, text)),
            );
            row.update(facade)?;
            Ok(Ok((generation, value)))
        })?;
    written
}

/// Remove the secret `name`: false when there was none. Its row stays, of the next generation, and says that it was
/// removed, so a row from before it is refused on every member of a cluster.
///
/// # Errors
///
/// The server is sealed, or the store cannot be written.
pub fn remove_from(keeper: &Keeper, facade: Option<&EntityFacade>, name: &str) -> Result<bool, Error> {
    Ok(remove_warned(keeper, facade, name)?.0)
}

/// [`remove_from`], with what the one who removed it should know: that `seal.json` could not record it.
fn remove_warned(keeper: &Keeper, facade: Option<&EntityFacade>, name: &str) -> Result<(bool, Option<String>), Error> {
    let name = canonical(name);
    if keeper.is_ephemeral() {
        return Ok((lock(&EPHEMERAL).remove(&name).is_some(), None));
    }
    if is_bootstrap(&name) {
        return Ok((keeper.remove_bootstrap_secret(&name)?, None));
    }
    let facade = facade.ok_or_else(|| Error::new(format!("the secret {name} is removed once the database is open")))?;
    let keys = writing_keys(keeper, facade)?;
    let recorded = keeper.secret_generations().get(&name).copied();
    // the generation written, or that of the row that is there and says it already
    let (removed, held) = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let Some(held) = locked_row(facade, &name)? else {
                return Ok((None, recorded.unwrap_or(0)));
            };
            let current = check_generation(&name, generation_of(&held), recorded).is_ok();
            if current && matches!(open_row(&keys, &held), Ok(None)) {
                return Ok((None, generation_of(&held)));
            }
            let generation = next_generation(&keys, Some(&held), recorded);
            put_row(&keys, facade, true, &name, generation, None)?;
            Ok((Some(generation), generation))
        })?;
    let warning = removed.and_then(|generation| record(keeper, facade, &[(name.clone(), generation)]));
    keep(keeper, facade, &name, held, None);
    Ok((removed.is_some(), warning))
}

/// A stored secret as `moqui operator secret list` shows it: never its value.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Listed {
    pub name: String,
    /// `bootstrap` (in `seal.json`) or `value` (a SecretValue row).
    pub kind: &'static str,
    pub generation: u64,
    /// The generation `seal.json` names, where the row is of an earlier one and is refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded: Option<u64>,
    /// `seal.json` names `generation`, and the database holds no row of it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

/// The stored secrets' names, kinds and generations, by name, with those whose rows are gone from the database.
///
/// # Errors
///
/// The server is sealed, or the store cannot be read.
pub fn list_from(keeper: &Keeper, facade: Option<&EntityFacade>) -> Result<Vec<Listed>, Error> {
    let mut out: BTreeMap<String, Listed> = BTreeMap::new();
    for (name, generation) in keeper.bootstrap_entries()? {
        note_name(&name);
        out.insert(
            name.clone(),
            Listed {
                name,
                kind: "bootstrap",
                generation,
                recorded: None,
                missing: false,
            },
        );
    }
    if let Some(facade) = facade.filter(|_| !keeper.is_ephemeral()) {
        let keys = keeper.secret_value_key()?;
        let recorded = keeper.secret_generations();
        let rows = unchecked(|| Ok(facade.find(ENTITY)?.list()?))?;
        let mut gone = recorded.clone();
        for row in rows.iter() {
            let (name, generation) = (field(row, "secretName"), generation_of(row));
            note_name(&name);
            gone.remove(&name);
            let recorded = recorded.get(&name).copied().filter(|recorded| generation < *recorded);
            if recorded.is_none() && matches!(open_row(&keys, row), Ok(None)) {
                continue;
            }
            out.insert(
                name.clone(),
                Listed {
                    name,
                    kind: "value",
                    generation,
                    recorded,
                    missing: false,
                },
            );
        }
        for (name, generation) in gone {
            out.insert(
                name.clone(),
                Listed {
                    name,
                    kind: "value",
                    generation,
                    recorded: None,
                    missing: true,
                },
            );
        }
    }
    Ok(out.into_values().collect())
}

/// When each [`ENTITY`] row was written (epoch milliseconds), by the secret's name: a put and a generation write it, and
/// `rotate-root` does not. A bootstrap secret, in `seal.json`, has no date, and a removed one none any more.
///
/// # Errors
///
/// The server is sealed, or the rows cannot be read.
pub fn ages(keeper: &Keeper, facade: &EntityFacade) -> Result<Vec<(String, i64)>, Error> {
    let keys = keeper.secret_value_key()?;
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    Ok(rows
        .iter()
        .filter(|row| !matches!(open_row(&keys, row), Ok(None)))
        .filter_map(|row| match row.get("lastUpdatedStamp") {
            Some(Value::Timestamp(at)) => Some((field(row, "secretName"), at.as_millisecond())),
            _ => None,
        })
        .collect())
}

/// The secret `name`, made now when the store has none and `conf_value` (the conf's own) leaves it at `CHANGEME`
/// ([`made`]). Under the keeper's cache lock, and checked against the database itself, so two members starting at once
/// keep one value: the second's write finds the first's row and takes it.
fn generate(keeper: &Keeper, facade: &EntityFacade, name: &str, how: Made) -> Result<Option<Zeroizing<String>>, Error> {
    let _one = lock(&GENERATING);
    let read = |name: &str| {
        let (found, generation) = read_row(keeper, facade, name)?;
        let value = found.value()?;
        if let (Some(value), Some(generation)) = (&value, generation) {
            keep(keeper, facade, name, generation, Some(value.clone()));
        }
        Ok::<_, Error>(value)
    };
    match read(name) {
        Ok(Some(found)) => return Ok(Some(found)),
        Ok(None) => {}
        // the start needs the pair, and no value is under it: one of a seal that was given up is made again
        Err(err) if how == Made::ClusterPair && remove_given_up_pair(keeper, facade)? => {
            tracing::warn!("{err}: the pair is of a seal before this one, and is made again");
        }
        Err(err) => return Err(err),
    }
    let made = make(name, how)?;
    let created = create_rows(keeper, facade, &made);
    if let Ok(Some(generations)) = &created {
        for ((made_name, value), generation) in made.iter().zip(generations) {
            tracing::info!("Generated secret {made_name}, kept in {ENTITY} (plans/archive/Sealed-Secrets.md S4)");
            keep(keeper, facade, made_name, *generation, Some(value.clone()));
        }
        return Ok(made
            .into_iter()
            .find(|(made_name, _)| made_name == name)
            .map(|(_, value)| value));
    }
    // another member's made first: its transaction won, and this one's left nothing
    let mut kept = HashMap::with_capacity(made.len());
    for (made_name, _) in &made {
        if let Some(value) = read(made_name)? {
            kept.insert(made_name.clone(), value);
        }
    }
    match created {
        Err(err) if kept.len() < made.len() => Err(err),
        _ => Ok(kept.remove(name)),
    }
}

/// Remove the cluster's pair where neither half opens in a database that is this seal's ([`origin::check`]): whether it
/// was removed.
fn remove_given_up_pair(keeper: &Keeper, facade: &EntityFacade) -> Result<bool, Error> {
    if origin::check(keeper, facade).is_err() {
        return Ok(false);
    }
    let keys = keeper.secret_value_key()?;
    Ok(facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let mut pair = Vec::new();
            for name in [CLUSTER_CERT, CLUSTER_KEY] {
                let row = facade
                    .find(ENTITY)?
                    .eq("secretName", Value::string(name))
                    .use_cache(false)
                    .for_update(true)
                    .one()?;
                pair.extend(row);
            }
            if pair.iter().any(|row| open_row(&keys, row).is_ok()) {
                return Ok(false);
            }
            for row in pair {
                row.delete(facade)?;
            }
            Ok(true)
        })?)
}

/// The values the generated secret `name` is made of, by name: itself, or both halves of the cluster pair.
fn make(name: &str, how: Made) -> Result<Vec<(String, Zeroizing<String>)>, Error> {
    match how {
        Made::Random => Ok(vec![(name.to_string(), random_secret()?)]),
        Made::ClusterPair => cluster_pair(),
    }
}

#[cfg(feature = "cluster-tls")]
fn cluster_pair() -> Result<Vec<(String, Zeroizing<String>)>, Error> {
    let (cert, key) = crate::cluster::generate_cert_pair()?;
    Ok(vec![
        (CLUSTER_CERT.to_string(), Zeroizing::new(cert)),
        (CLUSTER_KEY.to_string(), Zeroizing::new(key)),
    ])
}

// without cluster-tls (the browser build) the pair stays unset; the cluster's start fails on it, nothing else reads it
#[cfg(not(feature = "cluster-tls"))]
fn cluster_pair() -> Result<Vec<(String, Zeroizing<String>)>, Error> {
    Ok(Vec::new())
}

/// 32 random bytes in base64: a generated secret.
///
/// # Errors
///
/// The system has no random bytes.
pub fn random_secret() -> Result<Zeroizing<String>, Error> {
    let mut bytes = Zeroizing::new([0_u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|err| Error::new(format!("no random bytes for a secret: {err}")))?;
    Ok(Zeroizing::new(encode(bytes.as_ref())))
}

/// 32 random bytes in hex: a password that goes into a URL as it is (the embedded cluster's superuser's, which its
/// tools put in a connection URL unencoded), where base64's `/` and `+` would not.
///
/// # Errors
///
/// The system has no random bytes.
pub fn random_password() -> Result<Zeroizing<String>, Error> {
    let mut bytes = Zeroizing::new([0_u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|err| Error::new(format!("no random bytes for a password: {err}")))?;
    Ok(Zeroizing::new(bytes.iter().map(|byte| format!("{byte:02x}")).collect()))
}

/// A generated secret of a boot with no seal: in this process's memory only, made once and logged.
fn ephemeral(name: &str, how: Made) -> Result<Option<Zeroizing<String>>, Error> {
    let mut held = lock(&EPHEMERAL);
    if let Some(found) = held.get(name) {
        return Ok(Some(found.clone()));
    }
    for (made_name, value) in make(name, how)? {
        tracing::error!(
            "Generated secret {made_name} in this process's memory only: this boot has no seal to keep it (a production \
             instance before `moqui operator init`)"
        );
        held.insert(made_name, value);
    }
    Ok(held.get(name).cloned())
}

/// The keeper of `factory`'s runtime, when it has one (a test's factory has none).
fn keeper_of(factory: &ExecutionContextFactory) -> Option<Arc<Keeper>> {
    factory.seal_keeper()
}

/// The handle of the secret `name` (plans/archive/Sealed-Secrets.md §3.1, Secret handles): a bootstrap secret from `seal.json`,
/// else a SecretValue row, made now when the conf schema marks it generated and the conf leaves it at `CHANGEME`. `None`
/// when the store has none, `factory` has no seal (a test's factory), or the database is not open yet. This reads the
/// store only; [`ExecutionContextFactory::secret`] applies the conf rule first.
///
/// # Errors
///
/// The server is sealed, or the store cannot be read or written.
pub fn get(factory: &ExecutionContextFactory, name: &str) -> Result<Option<Zeroizing<String>>, Error> {
    read_or_make(factory, name, true)
}

/// The secret `name` as the store keeps it now, never made there: [`get`] for a reader that must not write, which
/// only shows whether a secret is set (the listener rows of Services and ports, plans/archive/Runtime-Config.md RC8). `None`
/// when the store has none yet, a generated one included.
///
/// # Errors
///
/// The server is sealed, or the store cannot be read.
pub fn stored(factory: &ExecutionContextFactory, name: &str) -> Result<Option<Zeroizing<String>>, Error> {
    read_or_make(factory, name, false)
}

/// [`get`], making a generated secret the store does not hold only when `make`.
fn read_or_make(factory: &ExecutionContextFactory, name: &str, make: bool) -> Result<Option<Zeroizing<String>>, Error> {
    let Some(keeper) = keeper_of(factory) else {
        return Ok(None);
    };
    let name = canonical(name);
    let generated = || {
        made(&name).filter(|_| {
            make && factory
                .conf_value_files(&name)
                .is_some_and(|found| found.value.trim().ends_with("CHANGEME"))
        })
    };
    if keeper.is_ephemeral() {
        if is_bootstrap(&name) {
            // nothing is made under a memory-only root: the conf files or the environment give it, or it is unset
            return Ok(None);
        }
        return match generated() {
            Some(how) => ephemeral(&name, how),
            None => Ok(lock(&EPHEMERAL).get(&name).cloned()),
        };
    }
    let facade = factory.entity();
    if is_bootstrap(&name) {
        return keeper.bootstrap_secret(&name)?.map(text).transpose();
    }
    let Some(facade) = facade else {
        return Ok(None);
    };
    if let Some(found) = read_from(&keeper, &facade, &name)? {
        return Ok(Some(found));
    }
    match generated() {
        Some(how) => generate(&keeper, &facade, &name, how),
        None => Ok(None),
    }
}

/// Keep `value` as the secret `name` of `factory`'s runtime ([`write_to`]).
///
/// # Errors
///
/// `factory` has no seal, the server is sealed, or the store cannot be written.
pub fn put(factory: &ExecutionContextFactory, name: &str, value: &str) -> Result<(), Error> {
    let keeper = keeper_of(factory).ok_or_else(|| Error::new("this factory has no seal to keep a secret under"))?;
    if keeper.is_ephemeral() {
        // what the server's code keeps at run time (a pairing's key) lives as long as this process; only an
        // operator's put is refused ([`write_to`])
        let name = canonical(name);
        tracing::error!(
            "The secret {name} is held in this process's memory only: this boot has no seal to keep it (a production \
             instance before `moqui operator init`)"
        );
        lock(&EPHEMERAL).insert(name, Zeroizing::new(value.to_string()));
        return Ok(());
    }
    write_to(&keeper, factory.entity().as_ref(), name, value)
}

/// Remove the secret `name` of `factory`'s runtime ([`remove_from`]).
///
/// # Errors
///
/// `factory` has no seal, the server is sealed, or the store cannot be written.
pub fn remove(factory: &ExecutionContextFactory, name: &str) -> Result<bool, Error> {
    let keeper = keeper_of(factory).ok_or_else(|| Error::new("this factory has no seal"))?;
    remove_from(&keeper, factory.entity().as_ref(), name)
}

/// The bootstrap secret `name`, made by `make` and kept in `seal.json` when there is none (the crypt pass at the first
/// start, the embedded cluster's password at its first start, a member's edge key).
///
/// # Errors
///
/// A boot with no seal (naming `moqui operator init`: nothing is made under a memory-only root), the server is sealed,
/// or `seal.json` cannot be written.
pub fn bootstrap_or_make(
    keeper: &Keeper,
    name: &str,
    make: impl FnOnce() -> Result<Zeroizing<String>, Error>,
) -> Result<Zeroizing<String>, Error> {
    let name = canonical(name);
    if keeper.is_ephemeral() {
        return Err(no_seal(&format!("the bootstrap secret {name} is not made")));
    }
    let made = keeper.bootstrap_or_init(&name, || make().map(|value| value.as_bytes().to_vec()))?;
    note_name(&name);
    text(made)
}

/// Name of a managed ML helper credential, bound to the original URL. Used by registration,
/// unattended inference and the operational vault's recovery deposit.
pub fn helper_key_name(id: &str, base: &str, purpose: &str) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "ml-helper-{purpose}-{}",
        moqui_lib::codec::hex_encode(&Sha256::digest(format!("{id}\0{base}")))
    )
}

/// Any secret's handle by name from code with no factory at hand (the host's TLS key lookup): the current execution
/// context's factory, else the server factory this process booted last ([`get`]). `None` with neither, or on an error
/// (logged).
#[must_use]
pub fn named(name: &str) -> Option<Zeroizing<String>> {
    let factory = crate::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .or_else(ExecutionContextFactory::running)?;
    get(&factory, name).unwrap_or_else(|err| {
        tracing::debug!("The secret {name} could not be read: {err}");
        None
    })
}

/// [`put`] by the current execution context's factory, else the server factory this process booted last.
///
/// # Errors
///
/// No factory, or as [`put`].
pub fn put_named(name: &str, value: &str) -> Result<(), Error> {
    let factory = crate::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .or_else(ExecutionContextFactory::running)
        .ok_or_else(|| Error::new(format!("no running server to keep the secret {name}")))?;
    put(&factory, name, value)
}

/// The boot's part (in place of writing `.env`): the cluster pair is set together or not at all, and the crypt pass,
/// left at `CHANGEME` by the conf and the environment, is made into `seal.json` at the first start. A conf secret that
/// `runtime/.env` sets is ignored once this runtime has a seal other than the `dev` seal, as the seal's own settings
/// are: the server's user can write `.env`, so it would choose a key; it is put back to `CHANGEME` in `conf`, so the
/// store answers it, and named in an error. Before the seal (a boot with no seal), and under the `dev` seal (a dev
/// checkout's, a test run's), it is still read, and named in a warning; a boot with no seal makes no crypt pass.
/// Nothing is written to `.env`.
///
/// # Errors
///
/// Half a cluster pair, or a crypt pass that cannot be kept.
pub fn prepare_boot(
    conf: &MNode,
    overrides: &[crate::context::conf_env::Override],
    keeper: Option<&Keeper>,
) -> Result<(), Error> {
    use crate::context::conf_env::{conf_attribute, Source};
    let sealed = keeper.is_some_and(Keeper::refuses_dotenv_secrets);
    for item in overrides {
        if !(item.secret && item.applied() && item.source == Source::DotEnv) {
            continue;
        }
        let selector = item.selector.as_deref().unwrap_or_default();
        if sealed {
            tracing::error!(
                "Conf secret {selector} is set in runtime/.env ({}), which the server's own user can write: it is \
                 ignored, and the seal's store answers it; put it with `moqui operator secret put {selector}`, or in \
                 the environment, and remove it from runtime/.env (plans/archive/Sealed-Secrets.md S4)",
                item.name
            );
            if let Ok(parsed) = AttrPath::parse(selector) {
                if let Ok(target) = path::resolve(conf, &parsed, &conf_schema::keying, false) {
                    target
                        .node
                        .set_attribute(target.attribute.clone(), "CHANGEME".to_string());
                }
            }
        } else {
            tracing::warn!(
                "Conf secret {selector} is read from runtime/.env ({}): secrets are kept in seal.json and {ENTITY} \
                 now; once this runtime has its seal, put it with `moqui operator secret put {selector}` and remove it \
                 from runtime/.env",
                item.name
            );
        }
    }
    let (cert, key) = (conf_attribute(conf, CLUSTER_CERT), conf_attribute(conf, CLUSTER_KEY));
    if left_to_store(&cert) != left_to_store(&key) {
        return Err(Error::new(format!(
            "{CLUSTER_CERT} and {CLUSTER_KEY} must be set together"
        )));
    }
    if conf_attribute(conf, CRYPT_PASS).ends_with("CHANGEME") {
        if let Some(keeper) = keeper.filter(|keeper| !keeper.is_ephemeral()) {
            bootstrap_or_make(keeper, CRYPT_PASS, random_secret)?;
        }
    }
    Ok(())
}

/// Whether `factory`'s boot has a memory-only root (a production instance before `moqui operator init`) and no crypt
/// pass the conf files or the environment give: what `moqui load` refuses.
#[must_use]
pub fn unsealed_without_crypt_pass(factory: &ExecutionContextFactory) -> bool {
    keeper_of(factory).is_some_and(|keeper| keeper.is_ephemeral())
        && factory
            .conf_value_files(CRYPT_PASS)
            .is_none_or(|found| left_to_store(&found.value))
}

/// The running conf of `factory` with its bootstrap secrets in place, for the readers that open the database with the
/// conf itself (the entity facade's crypt pass, the datasources' passwords): each the conf leaves empty or at
/// `CHANGEME` is set from `seal.json`. Dropped after use; the factory's own conf keeps none.
///
/// # Errors
///
/// The conf does not parse, or a bootstrap secret does not open.
pub fn conf_with_secrets(factory: &ExecutionContextFactory) -> Result<MNode, Error> {
    let conf = MNode::parse_shared("moqui-conf", &factory.conf_text())?;
    let Some(keeper) = keeper_of(factory).filter(|keeper| keeper.is_unsealed()) else {
        return Ok(conf);
    };
    let entries: Vec<(String, Option<Zeroizing<String>>)> = if keeper.is_ephemeral() {
        // no crypt pass under a memory-only root: the first encrypt or decrypt fails, naming the remedy
        let refused = format!(
            "{}{}",
            crate::entity::crypto::REFUSED_PASS_PREFIX,
            no_seal("entity-facade@crypt-pass is not set").message()
        );
        vec![(CRYPT_PASS.to_string(), Some(Zeroizing::new(refused)))]
    } else {
        keeper
            .bootstrap_entries()?
            .into_iter()
            .map(|(name, _)| (name, None))
            .collect()
    };
    for (name, in_memory) in entries {
        let Ok(parsed) = AttrPath::parse(&name) else {
            continue;
        };
        let Ok(target) = path::resolve(&conf, &parsed, &conf_schema::keying, true) else {
            continue;
        };
        let held = target.node.attribute(&target.attribute).unwrap_or_default();
        if !left_to_store(&held) {
            continue;
        }
        let value = match in_memory {
            Some(value) => Some(value),
            None => keeper.bootstrap_secret(&name)?.map(text).transpose()?,
        };
        if let Some(value) = value {
            target.node.set_attribute(target.attribute.clone(), value.to_string());
        }
    }
    Ok(conf)
}

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;
