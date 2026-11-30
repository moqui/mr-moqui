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

/// The newest generation among `purpose`'s rows, opened or not, and the rows that open; a row that does not open is
/// logged and left out (failure tolerance).
fn read_versions(keyring_key: &Key32, facade: &EntityFacade, purpose: &str) -> Result<(u64, Vec<Version>), Error> {
    let rows = unchecked(|| {
        Ok(facade
            .find(ENTITY)?
            .eq("purpose", Value::string(purpose))
            .use_cache(false)
            .list()?)
    })?;
    let mut newest = 0;
    let mut out = Vec::new();
    for row in rows.iter() {
        let key_id = text(row, "keyId");
        let generation: u64 = text(row, "generation").trim().parse().unwrap_or(0);
        let state = text(row, "state");
        newest = newest.max(generation);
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
            Some(key) => out.push(Version {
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
    Ok((newest, out))
}

/// Create the first version of `purpose`, generation 1, in a transaction of its own: false when a row of the purpose is
/// there already (another member made it at the same time).
fn create_first(keyring_key: &Key32, facade: &EntityFacade, purpose: &str) -> Result<bool, Error> {
    let made = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let held = facade
                .find(ENTITY)?
                .eq("purpose", Value::string(purpose))
                .use_cache(false)
                .count()?;
            if held > 0 {
                return Ok(false);
            }
            let id = key_id(purpose, 1);
            let key = Key32::random(&mut OsRng);
            let mut row = facade.make_value(ENTITY)?;
            row.set("keyId", Value::string(id.as_str()));
            row.set("purpose", Value::string(purpose));
            row.set("generation", Value::I64(1));
            row.set("state", Value::string(ACTIVE));
            row.set(
                "wrappedKey",
                Value::string(wrap_row(keyring_key, &id, purpose, ACTIVE, 1, &key)),
            );
            row.set("createdDate", Value::Timestamp(jiff::Timestamp::now()));
            row.create(facade)?;
            Ok(true)
        });
    match made {
        Ok(made) => Ok(made),
        // a duplicate key: another member's row, which the caller reads
        Err(err) => {
            tracing::debug!(error = %err, "the first {purpose} key was not made here");
            Ok(false)
        }
    }
}

/// The versions of `purpose`: the active one first (the newest active generation), then the ones that only decrypt.
/// The first version is made when the purpose has none. Refused when `seal.json` names a newer generation than the
/// database holds: a key row was dropped or put back.
///
/// # Errors
///
/// Sealed, the keyring cannot be read or written, or no active version opens.
fn versions(keeper: &Keeper, facade: &EntityFacade, purpose: &str) -> Result<Vec<(String, Key32)>, Error> {
    let keyring = keeper.keyring()?;
    let recorded = keyring.generations.get(purpose).copied().unwrap_or(0);
    let (mut newest, mut opened) = read_versions(&keyring.key, facade, purpose)?;
    // the first version, only for a purpose this seal has never recorded: one recorded and gone is refused below
    if newest == 0 && recorded == 0 {
        create_first(&keyring.key, facade, purpose)?;
        (newest, opened) = read_versions(&keyring.key, facade, purpose)?;
    }
    if newest < recorded {
        let message = format!(
            "the keyring's newest {purpose} key in the database is generation {newest}, but this server's seal.json \
             names generation {recorded}: a key row was dropped or put back to an older one; restore the {ENTITY} rows \
             from a backup (plans/Sealed-Secrets.md §3.2)"
        );
        tracing::error!("Alert: {message}");
        return Err(Error::new(message));
    }
    if newest > recorded {
        keeper.note_keyring_generation(purpose, newest)?;
    }
    opened.sort_by_key(|version| std::cmp::Reverse(version.generation));
    let Some(active) = opened.iter().position(|version| version.state == ACTIVE) else {
        return Err(Error::new(format!(
            "no active {purpose} key of the keyring opens under this server's seal"
        )));
    };
    let first = opened.remove(active);
    let mut out = vec![(first.key_id, first.key)];
    out.extend(
        opened
            .into_iter()
            .filter(|version| version.state == DECRYPT_ONLY || version.state == ACTIVE)
            .map(|version| (version.key_id, version.key)),
    );
    Ok(out)
}

/// The entity facade's field keys from the keyring (plans/Sealed-Secrets.md §3.1), while the keeper is unsealed. A
/// keeper with a memory-only root (a production instance before `moqui operator init`) keeps no keyring: the facade
/// stays on its crypt pass, which the boot refuses there.
pub struct KeyringSource {
    keeper: Arc<Keeper>,
}

impl KeyringSource {
    #[must_use]
    pub fn new(keeper: Arc<Keeper>) -> Self {
        Self { keeper }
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
        let mut versions = versions(&self.keeper, facade, FIELD)?.into_iter();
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
