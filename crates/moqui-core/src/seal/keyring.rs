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

//! The keyring (plans/Sealed-Secrets.md §3.1, S1): versioned data keys, one per purpose, kept as
//! `moqui.security.SecretKeyring` rows in the database. Each row's key is wrapped (AES-256-GCM) under the keyring key,
//! with its id, purpose, state and generation as associated data, so a writer of the database can neither change a
//! row's state nor move it to another purpose. `seal.json` keeps the keyring key, wrapped by the root key, and the
//! newest generation of each purpose ([`super::file::KeyringSeal`]): a row dropped, or put back to an older one, is seen
//! at the next load.
//!
//! The first purpose is `field`, the data key of the encrypted entity fields: [`KeyringSource`] gives it to the entity
//! facade, made as generation 1 the first time it is asked for. Until a keyring row exists (a boot with no seal, a
//! test) the facade takes the field key from the crypt pass.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::object::{to_plain_string, Value};
use moqui_vault::keys::Key32;
use moqui_vault::rng::OsRng;

use super::bootstrap::root_as_key;
use super::file::{self, KeyringSeal, SealedValue};
use super::{decode, encode, Keeper, RootKey};
use crate::context::Error;
use crate::entity::crypto::FieldKeys;
use crate::entity::{EntityFacade, FieldKeySource};
use crate::transaction::TransactionAttribute;
use moqui_db::sql::{Condition, FieldRef};

/// The entity of the keyring's rows.
pub const ENTITY: &str = "moqui.security.SecretKeyring";
/// The purpose of the encrypted entity fields' data key.
pub const FIELD: &str = "field";
/// A version new values are written under.
pub const ACTIVE: &str = "active";
/// A version that only decrypts, until the rewrap has moved every value off it.
pub const DECRYPT_ONLY: &str = "decrypt-only";
/// A version no value uses, kept until the next backup.
pub const RETIRED: &str = "retired";

fn keyring_key_ad(generation: u64) -> [Vec<u8>; 2] {
    [b"moqui-seal keyring-key".to_vec(), generation.to_be_bytes().to_vec()]
}

fn seal_keyring_key(root: &RootKey, generation: u64, key: &Key32) -> SealedValue {
    let ad = keyring_key_ad(generation);
    let parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    SealedValue {
        generation,
        sealed: encode(&moqui_vault::aead::seal(
            &root_as_key(root),
            &parts,
            key.as_bytes(),
            &mut OsRng,
        )),
    }
}

fn open_keyring_key(root: &RootKey, sealed: &SealedValue) -> Result<Key32, Error> {
    let ad = keyring_key_ad(sealed.generation);
    let parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    let opened = moqui_vault::aead::open(&root_as_key(root), &parts, &decode(&sealed.sealed)?)
        .map_err(|_| Error::new("the keyring key does not open under this root key"))?;
    Key32::from_slice(&opened).map_err(|err| Error::new(format!("the keyring key: {err}")))
}

/// The keyring part of a new seal: a new id and keyring key, no generations yet.
pub(super) fn initial(root: &RootKey) -> KeyringSeal {
    let mut id = [0u8; 12];
    moqui_vault::rng::Rng::fill(&mut OsRng, &mut id);
    KeyringSeal {
        id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
        key: seal_keyring_key(root, 1, &Key32::random(&mut OsRng)),
        generations: BTreeMap::new(),
    }
}

/// `old`, open under `old_root`, wrapped under `new_root` (`rekey`, `rotate-root`). The rows stay as they are: they are
/// under the keyring key, which this keeps.
pub(super) fn rewrap(old: &KeyringSeal, old_root: &RootKey, new_root: &RootKey) -> Result<KeyringSeal, Error> {
    let key = open_keyring_key(old_root, &old.key)?;
    Ok(KeyringSeal {
        id: old.id.clone(),
        key: seal_keyring_key(new_root, old.key.generation, &key),
        generations: old.generations.clone(),
    })
}

/// The keyring as `seal.json` holds it, opened.
pub struct OpenKeyring {
    pub id: String,
    pub key: Key32,
    pub generations: BTreeMap<String, u64>,
}

impl Keeper {
    /// The keyring, its key opened; one is made and kept in `seal.json` for a seal from before the keyring (warned
    /// about: a recovery bundle exported before it does not hold it).
    ///
    /// # Errors
    ///
    /// The server is sealed, has no seal file, or the file cannot be written.
    pub fn keyring(&self) -> Result<OpenKeyring, Error> {
        let mut inner = self.inner();
        if inner.root.is_none() || inner.file.is_none() {
            return Err(Error::new("sealed, or no seal yet: the keyring opens once unsealed"));
        }
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let (Some(root), Some(seal)) = (inner.root.as_ref(), inner.file.as_ref()) else {
            return Err(Error::new("sealed, or no seal yet: the keyring opens once unsealed"));
        };
        if let Some(keyring) = &seal.keyring {
            return Ok(OpenKeyring {
                id: keyring.id.clone(),
                key: open_keyring_key(root, &keyring.key)?,
                generations: keyring.generations.clone(),
            });
        }
        let keyring = initial(root);
        let opened = OpenKeyring {
            id: keyring.id.clone(),
            key: open_keyring_key(root, &keyring.key)?,
            generations: BTreeMap::new(),
        };
        let mut seal = seal.clone();
        seal.keyring = Some(keyring);
        file::stage(&self.path, &seal)?.commit()?;
        inner.file = Some(seal);
        tracing::warn!(
            "Made the keyring of a seal from before it (plans/Sealed-Secrets.md S1): export the recovery bundle again \
             (moqui operator export-seal), as one made before holds no keyring key"
        );
        Ok(opened)
    }

    /// Record `generation` as the newest of `purpose` in `seal.json`, when it is newer than the one there.
    ///
    /// # Errors
    ///
    /// The server is sealed, has no keyring yet, or the file cannot be written.
    pub fn note_keyring_generation(&self, purpose: &str, generation: u64) -> Result<(), Error> {
        let mut inner = self.inner();
        if inner.root.is_none() || inner.file.is_none() {
            return Err(Error::new("sealed, or no seal yet: the keyring is kept once unsealed"));
        }
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let Some(seal) = inner.file.as_ref() else {
            return Err(Error::new("no seal yet: the keyring is kept once unsealed"));
        };
        let Some(keyring) = seal.keyring.as_ref() else {
            return Err(Error::new("this seal has no keyring yet"));
        };
        if keyring.generations.get(purpose).is_some_and(|held| *held >= generation) {
            return Ok(());
        }
        let mut seal = seal.clone();
        if let Some(keyring) = seal.keyring.as_mut() {
            keyring.generations.insert(purpose.to_string(), generation);
        }
        file::stage(&self.path, &seal)?.commit()?;
        inner.file = Some(seal);
        Ok(())
    }

    /// Record `generation` as the newest of `purpose` in `seal.json`, lower than the one there too: a reset of the
    /// purpose's keys, which the database lost (a clean database under a kept seal, or a reset an operator accepted).
    ///
    /// # Errors
    ///
    /// The server is sealed, has no keyring yet, or the file cannot be written.
    pub fn reset_keyring_generation(&self, purpose: &str, generation: u64) -> Result<(), Error> {
        let mut inner = self.inner();
        if inner.root.is_none() || inner.file.is_none() {
            return Err(Error::new("sealed, or no seal yet: the keyring is kept once unsealed"));
        }
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let Some(seal) = inner.file.as_ref() else {
            return Err(Error::new("no seal yet: the keyring is kept once unsealed"));
        };
        if seal.keyring.is_none() {
            return Err(Error::new("this seal has no keyring yet"));
        }
        let mut seal = seal.clone();
        if let Some(keyring) = seal.keyring.as_mut() {
            keyring.generations.insert(purpose.to_string(), generation);
        }
        file::stage(&self.path, &seal)?.commit()?;
        inner.file = Some(seal);
        Ok(())
    }
}

fn row_ad(key_id: &str, purpose: &str, state: &str, generation: u64) -> [Vec<u8>; 5] {
    [
        b"moqui-keyring".to_vec(),
        key_id.as_bytes().to_vec(),
        purpose.as_bytes().to_vec(),
        state.as_bytes().to_vec(),
        generation.to_be_bytes().to_vec(),
    ]
}

/// A data key wrapped as its row keeps it, base64.
fn wrap_row(keyring_key: &Key32, key_id: &str, purpose: &str, state: &str, generation: u64, key: &Key32) -> String {
    let ad = row_ad(key_id, purpose, state, generation);
    let parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    encode(&moqui_vault::aead::seal(
        keyring_key,
        &parts,
        key.as_bytes(),
        &mut OsRng,
    ))
}

/// A row as read: its id, generation and state, and its key opened.
struct Version {
    key_id: String,
    generation: u64,
    state: String,
    key: Key32,
}

fn text(row: &crate::entity::EntityValue, name: &str) -> String {
    row.get(name).map(to_plain_string).unwrap_or_default()
}

/// The id of a purpose's data key of a generation.
fn key_id(purpose: &str, generation: u64) -> String {
    format!("{purpose}.{generation}")
}

/// Run `body` with authorization off: the keyring is the server's own, whoever's request reads a field.
fn unchecked<T>(body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let _authz = (moqui_entity::hooks::get().disable_authz)();
    body()
}

/// The rows of `purpose` as read: how many there are and their highest generation, opened or not, and the versions
/// that open and are not retired. A row that does not open is logged and left out (failure tolerance): it counts for
/// nothing but the generation a new version is made above.
struct Read {
    rows: usize,
    highest: u64,
    opened: Vec<Version>,
}

impl Read {
    /// The newest generation among the versions that open: the only one `seal.json` may record, so a row a writer of
    /// the database adds that does not open cannot move the record (plans/Sealed-Secrets.md §3.2).
    fn newest(&self) -> u64 {
        self.opened.iter().map(|version| version.generation).max().unwrap_or(0)
    }
}

fn read_versions(keyring_key: &Key32, facade: &EntityFacade, purpose: &str) -> Result<Read, Error> {
    let rows = unchecked(|| {
        Ok(facade
            .find(ENTITY)?
            .eq("purpose", Value::string(purpose))
            .use_cache(false)
            .list()?)
    })?;
    let mut read = Read {
        rows: rows.len(),
        highest: 0,
        opened: Vec::new(),
    };
    for row in rows.iter() {
        let key_id = text(row, "keyId");
        let generation: u64 = text(row, "generation").trim().parse().unwrap_or(0);
        let state = text(row, "state");
        read.highest = read.highest.max(generation);
        if state == RETIRED {
            continue;
        }
        let ad = row_ad(&key_id, purpose, &state, generation);
        let parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
        let opened = decode(&text(row, "wrappedKey"))
            .ok()
            .and_then(|sealed| moqui_vault::aead::open(keyring_key, &parts, &sealed).ok())
            .and_then(|bytes| Key32::from_slice(&bytes).ok());
        match opened {
            Some(key) => read.opened.push(Version {
                key_id,
                generation,
                state,
                key,
            }),
            None => tracing::error!(
                "the {ENTITY} row {key_id} ({purpose}, generation {generation}, {state}) does not open under this \
                 server's keyring (changed, or of another seal); it is left out"
            ),
        }
    }
    Ok(read)
}

/// Create the version `generation` of `purpose`, active, in a transaction of its own: false when its row is there
/// already (another member or thread made it at the same time; the caller reads it). Never in a simulation, whose
/// rows go when it ends while `seal.json` would keep the generation.
fn create_version(keyring_key: &Key32, facade: &EntityFacade, purpose: &str, generation: u64) -> Result<bool, Error> {
    if facade.sim_active() {
        return Err(Error::new(format!(
            "the keyring's {purpose} key is not made in a simulation: it is made at the server's first real use"
        )));
    }
    let id = key_id(purpose, generation);
    let made = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let held = facade
                .find(ENTITY)?
                .eq("keyId", Value::string(id.as_str()))
                .use_cache(false)
                .count()?;
            if held > 0 {
                return Ok(false);
            }
            let key = Key32::random(&mut OsRng);
            let mut row = facade.make_value(ENTITY)?;
            row.set("keyId", Value::string(id.as_str()));
            row.set("purpose", Value::string(purpose));
            row.set("generation", Value::I64(i64::try_from(generation).unwrap_or(i64::MAX)));
            row.set("state", Value::string(ACTIVE));
            row.set(
                "wrappedKey",
                Value::string(wrap_row(keyring_key, &id, purpose, ACTIVE, generation, &key)),
            );
            row.set("createdDate", Value::Timestamp(jiff::Timestamp::now()));
            row.create(facade)?;
            Ok(true)
        });
    match made {
        Ok(made) => Ok(made),
        // most often a duplicate key, another member's row, which the caller reads; logged so a database that refuses
        // the write (one writer at a time, a missing table) is not left as only "no active key opens"
        Err(err) => {
            tracing::warn!(error = %err, "the {purpose} key {id} was not made here");
            Ok(false)
        }
    }
}

/// Whether the database holds a value a lost key row of `purpose` could have written. For `field`, any encrypted
/// field that is not null, counted by an entity find that reads no encrypted value (a raw scan for `v2:` text would
/// tell a value of the keyring from one in a Java format, which the crypt pass still reads, but a find refuses a
/// condition on an encrypted field other than null, and the in-memory test database runs no raw SQL). An entity that
/// cannot be counted counts as holding one, so a reset is refused rather than made over values it could not see. The
/// other purposes hold no value in the database that a reset would lose.
fn holds_values(facade: &EntityFacade, purpose: &str) -> bool {
    if purpose != FIELD {
        return false;
    }
    let encrypted: Vec<(String, Vec<String>)> = facade.with_model(|model| {
        model
            .entities()
            .iter()
            .filter(|entity| !entity.is_view)
            .filter_map(|entity| {
                let fields: Vec<String> = entity
                    .fields
                    .iter()
                    .filter(|field| field.encrypt)
                    .map(|field| field.name.clone())
                    .collect();
                (!fields.is_empty()).then(|| (entity.full_name.clone(), fields))
            })
            .collect()
    });
    for (entity, fields) in encrypted {
        let held = unchecked(|| {
            let any = Condition::Or(
                fields
                    .iter()
                    .map(|field| Condition::IsNotNull(FieldRef::new(field.as_str())))
                    .collect(),
            );
            Ok(facade.find(&entity)?.condition(any).use_cache(false).count()?)
        });
        match held {
            Ok(0) => {}
            Ok(_) => return true,
            Err(err) => {
                tracing::error!(error = %err, "{entity} could not be counted for encrypted values");
                return true;
            }
        }
    }
    false
}

/// A refusal of the keyring's: logged as an alert, and the error.
fn refused(message: String) -> Error {
    tracing::error!("Alert: {message}");
    Error::new(message)
}

/// The versions of `purpose`: the active one first (the newest generation that opens, which must be active), then the
/// ones that only decrypt. The first version is made when the purpose has none and `seal.json` records none.
///
/// A database with no row of a purpose `seal.json` records is a reset when it holds no encrypted value (a clean database under a kept seal, `./moq clean-dev`): the version is made again and recorded, with a
/// warning. With values it is refused, as is a newest version older than the record (a row dropped or put back): the
/// rows come back from a backup, or an operator accepts the loss ([`accept_reset`]).
///
/// # Errors
///
/// Sealed, the keyring cannot be read or written, or no active version opens.
fn versions(keeper: &Keeper, facade: &EntityFacade, purpose: &str) -> Result<Vec<(String, Key32)>, Error> {
    let keyring = keeper.keyring()?;
    let recorded = keyring.generations.get(purpose).copied().unwrap_or(0);
    let mut read = read_versions(&keyring.key, facade, purpose)?;
    if read.rows == 0 {
        if recorded > 0 {
            if holds_values(facade, purpose) {
                return Err(refused(format!(
                    "the database holds no {purpose} key of the keyring, but holds encrypted values, and this \
                     server's seal.json names generation {recorded}: restore the {ENTITY} rows from a backup, or accept \
                     losing those values (moqui operator keyring-reset {purpose} --accept) (plans/Sealed-Secrets.md §3.2)"
                )));
            }
            tracing::warn!(
                "the database holds no {purpose} key of the keyring and no value written under one, while seal.json \
                 names generation {recorded}: a new or cleaned database under a kept seal; the {purpose} key is made \
                 again"
            );
            if !create_version(&keyring.key, facade, purpose, 1)? {
                return Err(Error::new(format!("the {purpose} key was not made again; try again")));
            }
            keeper.reset_keyring_generation(purpose, 1)?;
            return versions(keeper, facade, purpose);
        }
        create_version(&keyring.key, facade, purpose, 1)?;
        read = read_versions(&keyring.key, facade, purpose)?;
    }
    let newest = read.newest();
    if newest < recorded {
        return Err(refused(format!(
            "the keyring's newest {purpose} key in the database that opens is generation {newest}, but this server's \
             seal.json names generation {recorded}: a key row was dropped or put back to an older one; restore the \
             {ENTITY} rows from a backup (plans/Sealed-Secrets.md §3.2)"
        )));
    }
    if newest > recorded {
        keeper.note_keyring_generation(purpose, newest)?;
    }
    let mut opened = read.opened;
    opened.sort_by_key(|version| std::cmp::Reverse(version.generation));
    let Some(first) = opened.first() else {
        return Err(Error::new(format!(
            "no active {purpose} key of the keyring opens under this server's seal"
        )));
    };
    if first.state != ACTIVE {
        return Err(refused(format!(
            "the keyring's newest {purpose} key that opens, {}, is {}, not active: no active {purpose} key of the \
             keyring opens under this server's seal",
            first.key_id, first.state
        )));
    }
    Ok(opened
        .into_iter()
        .filter(|version| version.state == DECRYPT_ONLY || version.state == ACTIVE)
        .map(|version| (version.key_id, version.key))
        .collect())
}

/// Accept the loss of `purpose`'s keys: an operator's answer to a database that lost its key rows (or holds rows of
/// another seal) while values written under them remain. A new active version is made above every row there, and
/// `seal.json` records it; values under the lost keys stay unreadable (`_DECRYPT_FAILED_`). Returns the new key id.
///
/// # Errors
///
/// Sealed, or the keyring cannot be read or written.
pub fn accept_reset(keeper: &Keeper, facade: &EntityFacade, purpose: &str) -> Result<String, Error> {
    let keyring = keeper.keyring()?;
    let recorded = keyring.generations.get(purpose).copied().unwrap_or(0);
    let read = read_versions(&keyring.key, facade, purpose)?;
    // above every row and every generation recorded, so the new key's id names no value written under a lost one
    let generation = read.highest.max(recorded) + 1;
    if !create_version(&keyring.key, facade, purpose, generation)? {
        return Err(Error::new(format!(
            "the {purpose} key of generation {generation} was not made; try again"
        )));
    }
    keeper.reset_keyring_generation(purpose, generation)?;
    tracing::warn!(
        "Alert: an operator accepted a reset of the keyring's {purpose} key: generation {generation} was made, and \
         values written under the earlier keys that do not open stay unreadable"
    );
    changed();
    if purpose == FIELD {
        facade.clear_field_keys();
    }
    Ok(key_id(purpose, generation))
}

/// The entity facade's field keys from the keyring (plans/Sealed-Secrets.md §3.1), while the keeper is unsealed. A
/// keeper with a memory-only root (a production instance before `moqui operator init`) keeps no keyring: the facade
/// stays on its crypt pass, which the boot refuses there.
pub struct KeyringSource {
    keeper: Arc<Keeper>,
    /// The last refusal and when it was made: given again for [`REFUSAL_HELD`] without reading the keyring, so a
    /// refused keyring does not take the seal's lock and query the database for each field of each row.
    refusal: std::sync::Mutex<Option<(std::time::Instant, u64, String)>>,
}

/// Moved on by each change an operator makes to the keyring ([`accept_reset`], a rotation), so a held refusal from
/// before it is not given again.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn changed() {
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// How long a refusal of the keyring is given again before the keyring is read again.
const REFUSAL_HELD: std::time::Duration = std::time::Duration::from_secs(5);

impl KeyringSource {
    #[must_use]
    pub fn new(keeper: Arc<Keeper>) -> Self {
        Self {
            keeper,
            refusal: std::sync::Mutex::new(None),
        }
    }

    fn held_refusal(&self) -> Option<String> {
        let slot = self.refusal.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let changes = CHANGES.load(std::sync::atomic::Ordering::SeqCst);
        slot.as_ref()
            .filter(|(at, at_changes, _)| at.elapsed() < REFUSAL_HELD && *at_changes == changes)
            .map(|(_, _, message)| message.clone())
    }

    fn hold_refusal(&self, message: Option<String>) {
        let mut slot = self.refusal.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let changes = CHANGES.load(std::sync::atomic::Ordering::SeqCst);
        *slot = message.map(|message| (std::time::Instant::now(), changes, message));
    }
}

impl FieldKeySource for KeyringSource {
    fn field_keys(
        &self,
        facade: &EntityFacade,
        pass_keys: &[(String, Key32)],
    ) -> Result<Option<FieldKeys>, moqui_lib::error::Error> {
        self.load(facade, pass_keys).map_err(Into::into)
    }

    fn still_held(&self) -> bool {
        self.keeper.is_unsealed()
    }
}

impl KeyringSource {
    fn load(&self, facade: &EntityFacade, pass_keys: &[(String, Key32)]) -> Result<Option<FieldKeys>, Error> {
        if self.keeper.is_ephemeral() {
            return Ok(None);
        }
        if !self.keeper.is_unsealed() {
            return Err(Error::new("sealed: the encrypted fields open only once unsealed"));
        }
        if let Some(message) = self.held_refusal() {
            return Err(Error::new(message));
        }
        let versions = match versions(&self.keeper, facade, FIELD) {
            Ok(versions) => {
                self.hold_refusal(None);
                versions
            }
            Err(err) => {
                self.hold_refusal(Some(err.message().to_string()));
                return Err(err);
            }
        };
        let mut versions = versions.into_iter();
        let Some((id, key)) = versions.next() else {
            return Err(Error::new("the keyring gave no field key"));
        };
        let mut keys = FieldKeys::new(id, key)?;
        for (id, key) in versions {
            keys.add_decrypt_only(id, key)?;
        }
        // values written under the crypt pass before the keyring (a development install that made its seal later)
        for (id, key) in pass_keys {
            keys.add_decrypt_only(id.clone(), key.clone())?;
        }
        Ok(Some(keys))
    }
}

/// Have `facade` take its field keys from `keeper`'s keyring.
pub fn install(facade: &EntityFacade, keeper: Arc<Keeper>) {
    facade.set_field_key_source(Arc::new(KeyringSource::new(keeper)));
}

#[cfg(test)]
#[path = "keyring_tests.rs"]
mod tests;
