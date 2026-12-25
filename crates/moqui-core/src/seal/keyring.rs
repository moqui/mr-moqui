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

//! The keyring (plans/archive/Sealed-Secrets.md §3.1, S1): versioned data keys, one per purpose, kept as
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
use super::origin;
use super::secrets;
use super::settle::{self, RowKeys};
use super::{decode, encode, Keeper, RootKey};
use crate::context::Error;
use crate::entity::crypto::FieldKeys;
use crate::entity::{EntityFacade, FieldKeySource, FieldKeysError};
use crate::transaction::TransactionAttribute;
use moqui_db::sql::{Condition, FieldRef};

/// The entity of the keyring's rows.
pub const ENTITY: &str = "moqui.security.SecretKeyring";
/// The purpose of the encrypted entity fields' data key.
pub const FIELD: &str = "field";
/// A version new values are written under.
pub const ACTIVE: &str = "active";
/// A version that only decrypts, until the rewrap has moved every value off it and an operator destroys it ([`retire`]).
pub const DECRYPT_ONLY: &str = "decrypt-only";
/// A version a rotation made on a member of a cluster, waiting until every live member has loaded it (§3.4): it
/// decrypts and verifies on every member that loaded it, and nothing is written or signed under it until it is active
/// ([`promote_ready`]). A rotation on a server with no live peers makes the new version active at once.
pub const PENDING: &str = "pending";
/// The entity of the members' acknowledgements of a pending version: one row for each member and version.
pub const ACK_ENTITY: &str = "moqui.security.SecretKeyringAck";

/// The purpose of the vault's machine-access key (plans/archive/Vault-Instances.md §3.8).
pub const VAULT_MACHINE: &str = "vault-machine";
/// The purpose of the session cookie's signature.
pub const SESSION: &str = "session";
/// The purpose of a PASS authority session handle's signature.
pub const PASS_HANDLE: &str = "pass-handle";
/// The purpose of an email's view key (its tracking image).
pub const EMAIL_VIEW: &str = "email-view";
/// The purpose of a script's server grants (`ec.user.serverGrant`).
pub const SERVER_GRANT: &str = "server-grant";
/// The purpose of a VERP bounce address's tag.
pub const BOUNCE_TAG: &str = "bounce-tag";
/// The purpose of the MCP server's `requestState`.
pub const MCP_STATE: &str = "mcp-state";
/// The purpose of Git LFS action tokens (`git-server@lfs-token-key` before the keyring).
pub const LFS_TOKEN: &str = "lfs-token";
/// The purpose of the addresses a chat bridge's network fetches a message's files at (`channels@media-key` before the
/// keyring).
pub const CHANNELS_MEDIA: &str = "channels-media";
/// The purpose of the XMPP download tokens of chat files (`xmpp-server/upload@secret` before the keyring).
pub const XMPP_UPLOAD: &str = "xmpp-upload";
/// The purpose of the private keys of the server's mesh radios, kept sealed so a replacement radio is given its key
/// back (plans/archive/Chat-Mesh.md §4.12; moqui-channels `mesh::custody`).
pub const MESH_RADIO_KEY: &str = "mesh-radio-key";

/// How a purpose's previous versions retire (plans/archive/Sealed-Secrets.md §3.11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An encryption key: a previous version stays `decrypt-only` until the rewrap has moved every value off it.
    Encryption,
    /// A signing key: a previous version verifies for `lifetime` after a rotation (the longest life of what it signed),
    /// then no more.
    Signing { lifetime: std::time::Duration },
}

/// A purpose of the keyring: its name, how it retires, and what it protects (the Keys screen's line).
#[derive(Clone, Copy, Debug)]
pub struct Purpose {
    pub name: &'static str,
    pub kind: Kind,
    pub protects: &'static str,
}

const DAY: u64 = 24 * 60 * 60;

/// Every purpose of the keyring. A purpose's first version is made at its first use.
pub const PURPOSES: &[Purpose] = &[
    Purpose {
        name: FIELD,
        kind: Kind::Encryption,
        protects: "the encrypted entity fields",
    },
    Purpose {
        name: VAULT_MACHINE,
        kind: Kind::Encryption,
        protects: "the vault items an environment holds machine access to",
    },
    Purpose {
        name: SESSION,
        kind: Kind::Signing {
            lifetime: std::time::Duration::from_secs(30 * DAY),
        },
        protects: "the session cookies",
    },
    Purpose {
        name: PASS_HANDLE,
        kind: Kind::Signing {
            lifetime: std::time::Duration::from_secs(30 * DAY),
        },
        protects: "the PASS authority's session handles",
    },
    Purpose {
        name: EMAIL_VIEW,
        kind: Kind::Signing {
            lifetime: std::time::Duration::from_secs(365 * DAY),
        },
        protects: "the view keys of sent mail (its tracking image)",
    },
    Purpose {
        name: SERVER_GRANT,
        kind: Kind::Signing {
            lifetime: std::time::Duration::from_secs(7 * DAY),
        },
        protects: "a script's server grants (at most seven days)",
    },
    Purpose {
        name: BOUNCE_TAG,
        kind: Kind::Signing {
            lifetime: std::time::Duration::from_secs(30 * DAY),
        },
        protects: "the tags of VERP bounce addresses",
    },
    Purpose {
        name: MCP_STATE,
        kind: Kind::Signing {
            lifetime: std::time::Duration::from_secs(DAY),
        },
        protects: "the MCP server's requestState of a write waiting for approval",
    },
    Purpose {
        name: LFS_TOKEN,
        kind: Kind::Signing {
            // a token of git-lfs-authenticate lives an hour
            lifetime: std::time::Duration::from_secs(2 * 60 * 60),
        },
        protects: "Git LFS action tokens (an hour at most)",
    },
    Purpose {
        name: CHANNELS_MEDIA,
        kind: Kind::Signing {
            // channels@media-minutes is at most seven days
            lifetime: std::time::Duration::from_secs(7 * DAY),
        },
        protects: "the addresses a chat bridge's network fetches a message's files at",
    },
    Purpose {
        name: XMPP_UPLOAD,
        kind: Kind::Signing {
            // a token names its file by the hash of a row it made, so a rotation changes only the tokens made after it
            lifetime: std::time::Duration::from_secs(DAY),
        },
        protects: "the XMPP download addresses of chat files (each kept as the hash of its row)",
    },
    Purpose {
        name: MESH_RADIO_KEY,
        kind: Kind::Encryption,
        protects: "the private keys of the mesh radios, kept to give a replacement radio",
    },
];

/// The purpose named `name`.
///
/// # Errors
///
/// No purpose of that name.
pub fn purpose(name: &str) -> Result<&'static Purpose, Error> {
    PURPOSES.iter().find(|purpose| purpose.name == name).ok_or_else(|| {
        Error::new(format!(
            "the keyring has no purpose {name:?} (one of {})",
            PURPOSES
                .iter()
                .map(|purpose| purpose.name)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })
}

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
        .map_err(|_| super::refusal("the keyring key does not open under this root key"))?;
    Key32::from_slice(&opened).map_err(|err| super::refusal(format!("the keyring key: {err}")))
}

/// The keyring part of a new seal: a new id and keyring key, no generations yet.
pub(super) fn initial(root: &RootKey) -> KeyringSeal {
    let mut id = [0u8; 12];
    moqui_vault::rng::Rng::fill(&mut OsRng, &mut id);
    KeyringSeal {
        id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
        key: seal_keyring_key(root, 1, &Key32::random(&mut OsRng)),
        generations: BTreeMap::new(),
        floors: BTreeMap::new(),
    }
}

/// The keyring of a new root key: the id, the generations and the floors stay, and its rows get a new key.
pub(super) fn renewed(old: &KeyringSeal, new_root: &RootKey) -> KeyringSeal {
    KeyringSeal {
        id: old.id.clone(),
        key: seal_keyring_key(new_root, old.key.generation + 1, &Key32::random(&mut OsRng)),
        generations: old.generations.clone(),
        floors: old.floors.clone(),
    }
}

/// A keyring key, open under `old_root`, wrapped under `new_root`.
pub(super) fn rewrap_key(sealed: &SealedValue, old_root: &RootKey, new_root: &RootKey) -> Result<SealedValue, Error> {
    Ok(seal_keyring_key(
        new_root,
        sealed.generation,
        &open_keyring_key(old_root, sealed)?,
    ))
}

/// A root key `seal.json` names before its own ([`super::file::PreviousKeys`]), with the keys it holds for that one.
struct NamedRoot {
    root_id: String,
    keyring: Option<Key32>,
    values: Option<Key32>,
}

/// The keyring as `seal.json` holds it, opened.
pub struct OpenKeyring {
    pub id: String,
    /// The id of the root key it is under, which the unseal checked.
    pub(super) root: String,
    /// The root keys the file names before that one, while rows may be under their keys.
    named: Vec<NamedRoot>,
    /// The keys its rows are wrapped under.
    pub key: RowKeys,
    pub generations: BTreeMap<String, u64>,
    /// [`KeyringSeal::floors`].
    pub floors: BTreeMap<String, u64>,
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
            let before = seal
                .previous
                .iter()
                .filter_map(|before| Some((before.keyring.as_ref()?, before.switched.is_some())))
                .map(|(sealed, switched)| Ok((open_keyring_key(root, sealed)?, switched)))
                .collect::<Result<Vec<_>, Error>>()?;
            let named = seal
                .previous
                .iter()
                .map(|before| {
                    let values = before.secret_value_key.as_ref();
                    Ok(NamedRoot {
                        root_id: before.root_id.clone(),
                        keyring: before
                            .keyring
                            .as_ref()
                            .map(|sealed| open_keyring_key(root, sealed))
                            .transpose()?,
                        values: values
                            .map(|sealed| super::bootstrap::open_secret_value_key(root, sealed))
                            .transpose()?,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;
            return Ok(OpenKeyring {
                id: keyring.id.clone(),
                root: seal.root_id.clone(),
                named,
                key: RowKeys::new(open_keyring_key(root, &keyring.key)?, before),
                generations: keyring.generations.clone(),
                floors: keyring.floors.clone(),
            });
        }
        let keyring = initial(root);
        let opened = OpenKeyring {
            id: keyring.id.clone(),
            root: seal.root_id.clone(),
            named: Vec::new(),
            key: RowKeys::new(open_keyring_key(root, &keyring.key)?, Vec::new()),
            generations: BTreeMap::new(),
            floors: BTreeMap::new(),
        };
        let mut seal = seal.clone();
        seal.keyring = Some(keyring);
        file::stage(&self.path, &mut seal, root)?.commit()?;
        inner.file = Some(seal);
        tracing::warn!(
            "Made the keyring of a seal from before it (plans/archive/Sealed-Secrets.md S1): export the recovery bundle again \
             (moqui operator export-seal), as one made before holds no keyring key"
        );
        Ok(opened)
    }

    /// Change the keyring's part of `seal.json` with `edit`, which answers whether it changed anything.
    fn edit_keyring(&self, edit: impl FnOnce(&mut KeyringSeal) -> Result<bool, Error>) -> Result<(), Error> {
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
        let Some(keyring) = seal.keyring.as_mut() else {
            return Err(Error::new("this seal has no keyring yet"));
        };
        if !edit(keyring)? {
            return Ok(());
        }
        self.write(&inner, &mut seal)?;
        inner.file = Some(seal);
        // a version cached from before the change (its floor, its generation) is read again
        changed();
        Ok(())
    }

    /// Record `generation` as the newest of `purpose` in `seal.json`, when it is newer than the one there; the record
    /// is never lowered.
    ///
    /// # Errors
    ///
    /// The server is sealed, has no keyring yet, or the file cannot be written.
    pub fn note_keyring_generation(&self, purpose: &str, generation: u64) -> Result<(), Error> {
        self.edit_keyring(|keyring| {
            if keyring.generations.get(purpose).is_some_and(|held| *held >= generation) {
                return Ok(false);
            }
            keyring.generations.insert(purpose.to_string(), generation);
            Ok(true)
        })
    }

    /// Record a reset of `purpose`'s keys (the database lost them, or an operator accepted their loss): `generation`
    /// becomes the newest, above the one recorded, never below it, so key rows a writer of the database puts back are
    /// older than it; for a signing purpose it is also the floor ([`Self::note_keyring_floor`]), so they verify nothing,
    /// nor does the key from the conf.
    ///
    /// # Errors
    ///
    /// `generation` is not above the one recorded, the server is sealed, has no keyring yet, or the file cannot be
    /// written.
    pub fn record_keyring_reset(&self, purpose: &str, generation: u64) -> Result<(), Error> {
        self.edit_keyring(|keyring| {
            let recorded = keyring.generations.get(purpose).copied().unwrap_or(0);
            if generation <= recorded {
                return Err(Error::new(format!(
                    "a reset of the keyring's {purpose} key to generation {generation} is not above the {recorded}                      seal.json records"
                )));
            }
            keyring.generations.insert(purpose.to_string(), generation);
            if crate::seal::keyring::purpose(purpose).is_ok_and(|def| def.kind != Kind::Encryption) {
                raise_floor(keyring, purpose, generation);
            }
            Ok(true)
        })
    }

    /// Raise the floor of signing purpose `purpose` to `floor` ([`KeyringSeal::floors`]); never lowered.
    ///
    /// # Errors
    ///
    /// The server is sealed, has no keyring yet, or the file cannot be written.
    pub fn note_keyring_floor(&self, purpose: &str, floor: u64) -> Result<(), Error> {
        self.edit_keyring(|keyring| Ok(raise_floor(keyring, purpose, floor)))
    }
}

/// Raise `purpose`'s floor in `keyring` to `floor`, never lowering it; whether it moved.
fn raise_floor(keyring: &mut KeyringSeal, purpose: &str, floor: u64) -> bool {
    if keyring.floors.get(purpose).is_some_and(|held| *held >= floor) {
        return false;
    }
    keyring.floors.insert(purpose.to_string(), floor);
    true
}

/// What a row binds besides its id, purpose, state and generation: for a signing version that only verifies, until
/// when it verifies; for the newest version of a signing key, until when every version before it verifies (epoch
/// milliseconds) and the floor, the lowest generation that may still verify ([`KeyringSeal::floors`]), so a member of a
/// cluster that did not make the version learns its floor from the row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Until {
    verify: Option<i64>,
    previous: Option<i64>,
    floor: Option<u64>,
}

/// A row's associated data: its id, purpose, state and generation, and the times it binds ([`Until`]), so a writer of
/// the database cannot keep an old signing key in use.
fn row_ad(key_id: &str, purpose: &str, state: &str, generation: u64, until: Until) -> Vec<Vec<u8>> {
    let mut ad = vec![
        b"moqui-keyring".to_vec(),
        key_id.as_bytes().to_vec(),
        purpose.as_bytes().to_vec(),
        state.as_bytes().to_vec(),
        generation.to_be_bytes().to_vec(),
    ];
    if let Some(verify) = until.verify {
        ad.push(verify.to_be_bytes().to_vec());
    }
    if let Some(previous) = until.previous {
        ad.push(b"previous-until".to_vec());
        ad.push(previous.to_be_bytes().to_vec());
    }
    if let Some(floor) = until.floor {
        ad.push(b"floor".to_vec());
        ad.push(floor.to_be_bytes().to_vec());
    }
    ad
}

/// A data key wrapped as its row keeps it, base64.
fn wrap_row(
    keyring_key: &Key32,
    key_id: &str,
    purpose: &str,
    state: &str,
    generation: u64,
    until: Until,
    key: &Key32,
) -> String {
    let ad = row_ad(key_id, purpose, state, generation, until);
    let parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    encode(&moqui_vault::aead::seal(
        keyring_key,
        &parts,
        key.as_bytes(),
        &mut OsRng,
    ))
}

/// A version as read: its id, generation and state, until when it verifies (a signing version a rotation left), and its
/// key opened.
#[derive(Clone)]
pub struct Version {
    pub key_id: String,
    pub generation: u64,
    pub state: String,
    pub verify_until: Option<i64>,
    /// For the newest version of a signing key: until when every version before it verifies.
    pub previous_until: Option<i64>,
    /// For the newest version of a signing key: the lowest generation that may still verify.
    pub floor: Option<u64>,
    pub key: Key32,
}

impl Version {
    /// Whether a value may be written or signed under it.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.state == ACTIVE
    }

    /// Whether it still decrypts or verifies at `now` (epoch milliseconds).
    #[must_use]
    pub fn is_usable(&self, now: i64) -> bool {
        match self.state.as_str() {
            // a pending version decrypts and verifies, so a member that already writes under it after its promotion is
            // read by one that has not heard of the promotion yet
            ACTIVE | PENDING => true,
            DECRYPT_ONLY => self.verify_until.is_none_or(|until| now < until),
            _ => false,
        }
    }
}

fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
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
/// that open. A row that does not open is logged and left out (failure tolerance): it counts for
/// nothing but the generation a new version is made above.
struct Read {
    rows: usize,
    highest: u64,
    opened: Vec<Version>,
}

impl Read {
    /// The newest generation among the versions that open: the only one `seal.json` may record, so a row a writer of
    /// the database adds that does not open cannot move the record (plans/archive/Sealed-Secrets.md §3.2).
    fn newest(&self) -> u64 {
        self.opened.iter().map(|version| version.generation).max().unwrap_or(0)
    }
}

/// Read the rows of `purpose` ([`Read`]), in a transaction of its own: the caller's may be marked rollback-only, or
/// failed at the database, and still read an encrypted field to say so.
fn read_versions(keyring_key: &RowKeys, facade: &EntityFacade, purpose: &str) -> Result<Read, Error> {
    let rows = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            facade
                .find(ENTITY)?
                .eq("purpose", Value::string(purpose))
                .use_cache(false)
                .list()
        })?;
    let mut read = Read {
        rows: rows.len(),
        highest: 0,
        opened: Vec::new(),
    };
    for row in rows.iter() {
        let generation: u64 = text(row, "generation").trim().parse().unwrap_or(0);
        read.highest = read.highest.max(generation);
        match open_row(keyring_key, purpose, row) {
            Some(version) => read.opened.push(version),
            None => tracing::error!(
                "the {ENTITY} row {} ({purpose}, generation {generation}, {}) does not open under this server's \
                 keyring (changed, or of another seal); it is left out",
                text(row, "secretKeyringId"),
                text(row, "stateCode")
            ),
        }
    }
    Ok(read)
}

/// A key row of `purpose` opened, or `None` when it opens under none of `keyring_key` with what it says of itself.
fn open_row(keyring_key: &RowKeys, purpose: &str, row: &crate::entity::EntityValue) -> Option<Version> {
    let key_id = text(row, "secretKeyringId");
    let generation: u64 = text(row, "generation").trim().parse().ok()?;
    let state = text(row, "stateCode");
    let until = Until {
        verify: text(row, "verifyUntilMillis").trim().parse().ok(),
        previous: text(row, "previousUntilMillis").trim().parse().ok(),
        floor: text(row, "floorGeneration").trim().parse().ok(),
    };
    let ad = row_ad(&key_id, purpose, &state, generation, until);
    let parts: Vec<&[u8]> = ad.iter().map(Vec::as_slice).collect();
    let key = decode(&text(row, "wrappedKey"))
        .ok()
        .and_then(|sealed| keyring_key.open(&parts, &sealed))
        .and_then(|bytes| Key32::from_slice(&bytes).ok())?;
    Some(Version {
        key_id,
        generation,
        state,
        verify_until: until.verify,
        previous_until: until.previous,
        floor: until.floor,
        key,
    })
}

/// Move every row under an earlier one of `keys` to the one written now, each in a transaction of its own, whatever its
/// purpose and state (a retired one too): how many were moved, and how many were not, each logged.
pub(super) fn move_rows(keys: &RowKeys, facade: &EntityFacade) -> Result<(usize, usize), Error> {
    let written = keys.written();
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    let (mut moved, mut left) = (0, 0);
    for row in rows.iter() {
        let purpose = text(row, "purpose");
        // one that opens under no key is another seal's, or changed: each read of the purpose says so
        if open_row(&written, &purpose, row).is_some() || open_row(keys, &purpose, row).is_none() {
            continue;
        }
        let id = text(row, "secretKeyringId");
        let done = facade
            .transactions_for(ENTITY)?
            .run(TransactionAttribute::ForceNew, None, || {
                let _authz = (moqui_entity::hooks::get().disable_authz)();
                let Some(mut row) = facade
                    .find(ENTITY)?
                    .eq("secretKeyringId", Value::string(id.as_str()))
                    .use_cache(false)
                    .for_update(true)
                    .one()?
                else {
                    return Ok(false);
                };
                let purpose = text(&row, "purpose");
                if open_row(&written, &purpose, &row).is_some() {
                    return Ok(false);
                }
                let Some(version) = open_row(keys, &purpose, &row) else {
                    return Ok(false);
                };
                let until = Until {
                    verify: version.verify_until,
                    previous: version.previous_until,
                    floor: version.floor,
                };
                let wrapped = wrap_row(
                    &keys.write,
                    &version.key_id,
                    &purpose,
                    &version.state,
                    version.generation,
                    until,
                    &version.key,
                );
                row.set("wrappedKey", Value::string(wrapped));
                row.update(facade)?;
                Ok(true)
            });
        match done {
            Ok(done) => moved += usize::from(done),
            Err(err) => {
                left += 1;
                tracing::error!(error = %err, "the {ENTITY} row {id} was not moved to the new root key's keys");
            }
        }
    }
    Ok((moved, left))
}

/// Create the version `generation` of `purpose`, active, in a transaction of its own, binding `previous_until` (for a
/// signing key, until when every version before it verifies) and `floor` (the lowest generation that may still verify):
/// false when its row is there already and opens (another member or thread made it at the same time; the caller reads
/// it). A row of that id that does not open is a writer's (or left from another seal) and is replaced, only when
/// `replace_unopened` (the keyring has made versions of the purpose before, so the id is its own), logged. Never where
/// the rows are under a root key this seal does not have ([`refuse_another_root`]), nor in a simulation, whose rows go
/// when it ends while `seal.json` would keep the generation.
fn create_version(
    keyring: &OpenKeyring,
    facade: &EntityFacade,
    purpose: &str,
    generation: u64,
    previous_until: Option<i64>,
    floor: Option<u64>,
    replace_unopened: bool,
) -> Result<bool, Error> {
    create_version_in(
        keyring,
        facade,
        purpose,
        generation,
        previous_until,
        floor,
        replace_unopened,
        ACTIVE,
    )
}

/// [`create_version`] in `state`: [`ACTIVE`], or [`PENDING`] for a cluster's rotation.
#[allow(clippy::too_many_arguments)]
fn create_version_in(
    keyring: &OpenKeyring,
    facade: &EntityFacade,
    purpose: &str,
    generation: u64,
    previous_until: Option<i64>,
    floor: Option<u64>,
    replace_unopened: bool,
    state: &str,
) -> Result<bool, Error> {
    if facade.sim_active() {
        return Err(Error::new(format!(
            "the keyring's {purpose} key is not made in a simulation: it is made at the server's first real use"
        )));
    }
    let stored_generation = i64::try_from(generation).map_err(|_| {
        refused(format!(
            "the keyring's {purpose} key of generation {generation} is past the largest a row holds: seal.json or the \
             key rows were changed"
        ))
    })?;
    let id = key_id(purpose, generation);
    let roots = keyring.proven_roots(facade)?;
    let mut another = None;
    let made = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let held = facade
                .find(ENTITY)?
                .eq("secretKeyringId", Value::string(id.as_str()))
                .use_cache(false)
                .one()?;
            // read after the row: the mark is there before the first row it speaks of
            another = another_root(&roots, facade)?;
            if another.is_some() {
                return Ok(false);
            }
            if let Some(held) = &held {
                if open_row(&keyring.key, purpose, held).is_some() || !replace_unopened {
                    return Ok(false);
                }
                tracing::error!(
                    "Alert: the {ENTITY} row {id} does not open under this server's keyring (a writer of the \
                     database, or another seal): it is replaced by the version made now"
                );
            }
            let key = Key32::random(&mut OsRng);
            let mut row = match held {
                Some(row) => row,
                None => facade.make_value(ENTITY)?,
            };
            let until = Until {
                verify: None,
                previous: previous_until,
                floor,
            };
            row.set("secretKeyringId", Value::string(id.as_str()));
            row.set("purpose", Value::string(purpose));
            row.set("generation", Value::I64(stored_generation));
            row.set("stateCode", Value::string(state));
            row.set("verifyUntilMillis", Value::Null);
            row.set("previousUntilMillis", previous_until.map_or(Value::Null, Value::I64));
            row.set(
                "floorGeneration",
                floor
                    .and_then(|floor| i64::try_from(floor).ok())
                    .map_or(Value::Null, Value::I64),
            );
            row.set(
                "wrappedKey",
                Value::string(wrap_row(
                    &keyring.key.write,
                    &id,
                    purpose,
                    state,
                    generation,
                    until,
                    &key,
                )),
            );
            row.set("createdDate", Value::Timestamp(jiff::Timestamp::now()));
            row.create_or_update(facade)?;
            Ok(true)
        });
    if let Some(root) = another {
        return Err(refused_for(&root));
    }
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
/// cannot be counted counts as holding one, so a reset is refused rather than made over values it could not see. For
/// `vault-machine` and `mesh-radio-key`, the rows sealed under it (machine access, a radio's kept key). The other
/// purposes hold no value in the database that a reset would lose.
fn holds_values(facade: &EntityFacade, purpose: &str) -> bool {
    if purpose == VAULT_MACHINE {
        return match unchecked(|| Ok(facade.find(MACHINE_ACCESS)?.use_cache(false).count()?)) {
            Ok(held) => held > 0,
            // no vault in this build: nothing sealed under the key
            Err(_) if !moqui_entity::entity::info::is_entity_defined(facade, MACHINE_ACCESS) => false,
            Err(err) => {
                tracing::error!(error = %err, "{MACHINE_ACCESS} could not be counted");
                true
            }
        };
    }
    if purpose == MESH_RADIO_KEY {
        let counted = unchecked(|| {
            Ok(facade
                .find(MESH_RADIO)?
                .condition(Condition::IsNotNull(FieldRef::new("keySealed")))
                .use_cache(false)
                .count()?)
        });
        return match counted {
            Ok(held) => held > 0,
            // no chat in this build: no radio's key kept
            Err(_) if !moqui_entity::entity::info::is_entity_defined(facade, MESH_RADIO) => false,
            Err(err) => {
                tracing::error!(error = %err, "{MESH_RADIO} could not be counted");
                true
            }
        };
    }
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

/// The vault's machine-access rows, sealed under the `vault-machine` key.
const MACHINE_ACCESS: &str = "moqui.security.vault.VaultMachineAccess";
/// The mesh radios, whose kept private keys are sealed under the `mesh-radio-key` key (`keySealed`).
const MESH_RADIO: &str = "moqui.chat.MeshRadio";

/// A refusal of the keyring's: logged as an alert, and the error ([`super::refusal`]).
pub(super) fn refused(message: String) -> Error {
    tracing::error!("Alert: {message}");
    super::refusal(message)
}

/// The refusal where the database's rows are under the root key named `root`, which this seal does not have.
fn refused_for(root: &str) -> Error {
    refused(format!(
        "this server's seal is not of the root key the database's keys and stored secrets are under ({root}): a \
         seal.json from before a new root key, or a database copied from another server or put back from another time. \
         Restore this server's seal from a recovery bundle of that root key: with the server stopped move db/seal.json \
         aside, `moqui operator init --from FILE`, start, `moqui operator unseal --recovery`. With no seal and no \
         bundle of it left anywhere, restore the database's backup from before that root key, which this seal opens"
    ))
}

/// The root key the database's rows are under, when it is none of `roots` (by its id): a row that does not open here is
/// then another server's and in use, not a lost one. A mark in a database with no key and no stored secret names nothing
/// (one loaded from another server's export). Run with authorization off.
fn another_root(roots: &[String], facade: &EntityFacade) -> Result<Option<String>, moqui_lib::error::Error> {
    let Some(root) = rows_root(facade)?.filter(|root| !roots.contains(root)) else {
        return Ok(None);
    };
    for entity in [ENTITY, secrets::ENTITY] {
        if facade.find(entity)?.use_cache(false).count()? > 0 {
            return Ok(Some(root));
        }
    }
    Ok(None)
}

/// Refuse where the database's rows are under a root key this seal does not have ([`OpenKeyring::proven_roots`]): nothing
/// is made or written there with its keys.
pub(super) fn refuse_another_root(keyring: &OpenKeyring, facade: &EntityFacade) -> Result<(), Error> {
    let roots = keyring.proven_roots(facade)?;
    let another = facade
        .transactions_for(ACK_ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            another_root(&roots, facade)
        })?;
    another.map_or(Ok(()), |root| Err(refused_for(&root)))
}

/// The cause of a start that finds no stored secret: this server's seal is not of the root key the database's rows are
/// under, so none of them opens here. None when it is.
pub(crate) fn earlier_seal(keeper: &Keeper, facade: &EntityFacade) -> Option<Error> {
    origin::check(keeper, facade).err().filter(super::is_refusal)
}

impl OpenKeyring {
    /// The root keys this seal has, by their ids: its own, which its unseal checked, and those `seal.json` names before it
    /// where a key it holds for one of them opens a row of the database. With none that does they are only what whoever
    /// wrote the file says, and its MAC proves no more than that they hold the file's own root key. All of them count then,
    /// not that one alone: after two new root keys in a row the database can name the first while no row was moved to its
    /// keys yet.
    ///
    /// While the rows are moved after a new root key (one pass of [`settle::settle`]), those not moved yet open under the
    /// keys from before, so whoever holds the old root key and its file may name the new one until that pass is done.
    pub(super) fn proven_roots(&self, facade: &EntityFacade) -> Result<Vec<String>, Error> {
        let mut roots = vec![self.root.clone()];
        for named in &self.named {
            let keys = |key: &Key32| RowKeys::new(key.clone(), Vec::new());
            let proven = match &named.keyring {
                Some(key) => opens_any(&keys(key), facade)?.1,
                None => false,
            } || match &named.values {
                Some(key) => secrets::opens_any(&keys(key), facade)?.1,
                None => false,
            };
            if proven {
                roots.extend(self.named.iter().map(|named| named.root_id.clone()));
                break;
            }
        }
        Ok(roots)
    }
}

/// A member's start: its `seal.json` is looked at now, not at its first heartbeat, so one that is changed within the first
/// minute is known too ([`origin::beat`]).
pub(crate) fn member_started(keeper: &Keeper, facade: &EntityFacade, instance_id: &str) {
    origin::beat(keeper, facade, instance_id);
}

/// How many key rows the database holds, and whether one of them opens under `keys`; a row that does not is not logged.
pub(super) fn opens_any(keys: &RowKeys, facade: &EntityFacade) -> Result<(usize, bool), Error> {
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    let opens = rows
        .iter()
        .any(|row| open_row(keys, &text(row, "purpose"), row).is_some());
    Ok((rows.len(), opens))
}

/// The versions of `purpose`: the active one first (the newest generation that opens, which must be active), then the
/// ones that still decrypt or verify, newest first; and whether the key from the conf still verifies a value with no
/// key id. The first version is made when the purpose has none and `seal.json` records none.
///
/// A database with no row of a purpose `seal.json` records (or none that opens) is a reset when it holds no value
/// written under one (a clean database under a kept seal, `./moq clean-dev`): a version is made above the generation
/// recorded, never below it, with a warning, and every version before it verifies nothing. No row above that generation
/// is replaced: one that is there and does not open says this seal.json is an older one, and is refused. With values it
/// is refused, as is a newest version older than the record (a row dropped or put back): the rows come back from a
/// backup, or an operator accepts the loss ([`accept_reset`]). Rows under a root key this seal does not have are neither: this is a
/// server with the seal from before a new root key ([`refuse_another_root`]), and it makes no key.
///
/// A version below the newest verifies no longer than the newest one says ([`Version::previous_until`], bound in its
/// wrap), and one still marked active there (put back by a writer of the database, or left by a rotation that failed
/// part way) only decrypts, or for a signing key verifies until then. A signing version below the purpose's floor (the
/// higher of `seal.json`'s and the newest row's, [`KeyringSeal::floors`]) verifies nothing: a version an emergency
/// rotation or a reset refused, or one whose window had ended at the last rotation, put back by a writer of the
/// database. The key from the conf verifies a value with no key id while the floor is at most 1 and the first version
/// still verifies: the same answer on every member of a cluster, whichever made that version.
///
/// # Errors
///
/// Sealed, the keyring cannot be read or written, or no active version opens.
fn versions_of(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<(Vec<Version>, bool), Error> {
    let def = purpose(name)?;
    let keyring = keeper.keyring()?;
    let recorded = keyring.generations.get(name).copied().unwrap_or(0);
    let mut read = read_versions(&keyring.key, facade, name)?;
    if read.opened.is_empty() {
        origin::claim(keeper, facade)?;
        if recorded == 0 {
            if read.rows > 0 {
                return Err(refused(format!(
                    "the database holds {} {name} key rows of a keyring, none of which opens under this server's \
                     seal, and seal.json records none: a database of another seal (restore that seal from its \
                     recovery bundle, or accept losing its values: moqui operator keyring-reset {name} --accept)",
                    read.rows
                )));
            }
            create_version(&keyring, facade, name, 1, None, None, false)?;
            read = read_versions(&keyring.key, facade, name)?;
            if read.opened.is_empty() {
                return Err(Error::new(format!("the {name} key was not made; try again")));
            }
        } else {
            if read.highest > recorded {
                return Err(refused(format!(
                    "the database holds a {name} key of generation {}, which does not open under this server's seal, \
                     and seal.json names generation {recorded}: this seal.json is an older one, or the row is another \
                     seal's. Restore the seal from its newest recovery bundle (with the server stopped move \
                     db/seal.json aside, moqui operator init --from FILE); no key is made over that one. Where the \
                     database is a copy of another server's, to be used under this seal, give up what is under that \
                     key: moqui operator keyring-reset {name} --accept (refused where that server has had a rotate-root, \
                     whose newer root key its rows are under)",
                    read.highest
                )));
            }
            if holds_values(facade, name) {
                return Err(refused(format!(
                    "the database holds no {name} key of the keyring that opens, but holds encrypted values written under one, \
                     and this server's seal.json names generation {recorded}: restore the seal from its newest \
                     recovery bundle where this seal.json is an older one, or from the bundle of its time where the \
                     database is an earlier backup, or the {ENTITY} rows from a backup, or \
                     accept losing those values (moqui operator keyring-reset {name} --accept) \
                     (plans/archive/Sealed-Secrets.md §3.2)"
                )));
            }
            let generation = recorded.saturating_add(1);
            tracing::warn!(
                "Alert: the database holds no {name} key of the keyring that opens and no value written under one, \
                 while seal.json names generation {recorded}: a new or cleaned database under a kept seal; the {name} \
                 key is made again as generation {generation}, and no key before it verifies"
            );
            let signing = def.kind != Kind::Encryption;
            let previous_until = signing.then(now_millis);
            let floor = signing.then_some(generation);
            if !create_version(&keyring, facade, name, generation, previous_until, floor, false)? {
                return Err(Error::new(format!("the {name} key was not made again; try again")));
            }
            keeper.record_keyring_reset(name, generation)?;
            if name == FIELD {
                // the database under the seal was replaced: its rows may hold old-format values again
                keeper.clear_v2_only()?;
            }
            changed();
            return versions_of(keeper, facade, name);
        }
    }
    let newest = read.newest();
    if newest < recorded {
        refuse_another_root(&keyring, facade)?;
        return Err(refused(format!(
            "the keyring's newest {name} key in the database that opens is generation {newest}, but this server's \
             seal.json names generation {recorded}: a key row was dropped or put back to an older one; restore the \
             {ENTITY} rows from a backup (plans/archive/Sealed-Secrets.md §3.2)"
        )));
    }
    if newest > recorded {
        keeper.note_keyring_generation(name, newest)?;
    }
    let mut opened = read.opened;
    opened.sort_by_key(|version| std::cmp::Reverse(version.generation));
    let Some(first) = opened.first() else {
        return Err(Error::new(format!(
            "no active {name} key of the keyring opens under this server's seal"
        )));
    };
    // the version written and signed under: the newest, or with a rotation pending (§3.4) the newest active below it
    let current_id = match first.state.as_str() {
        ACTIVE => first.key_id.clone(),
        PENDING => match opened.iter().find(|version| version.state == ACTIVE) {
            Some(current) => current.key_id.clone(),
            None => {
                return Err(refused(format!(
                    "the keyring's newest {name} key that opens, {}, is pending, and no active {name} key opens \
                     below it",
                    first.key_id
                )))
            }
        },
        _ => {
            return Err(refused(format!(
                "the keyring's newest {name} key that opens, {}, is {}, not active: no active {name} key of the \
                 keyring opens under this server's seal",
                first.key_id, first.state
            )))
        }
    };
    let now = now_millis();
    let previous_until = first.previous_until;
    let newest_id = first.key_id.clone();
    let seal_floor = keyring.floors.get(name).copied().unwrap_or(0);
    let row_floor = first.floor.unwrap_or(0);
    let floor = seal_floor.max(row_floor);
    if def.kind != Kind::Encryption {
        if row_floor > seal_floor {
            // made on another member: its floor holds here too, from now on whatever the rows say
            keeper.note_keyring_floor(name, row_floor)?;
        }
        opened.retain(|version| {
            let kept = version.generation >= floor;
            if !kept {
                tracing::error!(
                    "Alert: the keyring's {name} key {} is below the floor, generation {floor} (put back by a writer                      of the database): it verifies nothing",
                    version.key_id
                );
            }
            kept
        });
    }
    let Some(current) = opened.iter().position(|version| version.key_id == current_id) else {
        return Err(refused(format!(
            "the keyring's active {name} key {current_id} is below the floor, generation {floor}: no active {name} \
             key of the keyring opens under this server's seal"
        )));
    };
    for (index, version) in opened.iter_mut().enumerate().skip(1) {
        if version.state == ACTIVE && index != current {
            tracing::error!(
                "Alert: the keyring's {name} key {} is active below the newest, {newest_id} (put back by a writer of \
                 the database, or left by a rotation that did not finish): it only {}",
                version.key_id,
                if def.kind == Kind::Encryption {
                    "decrypts"
                } else {
                    "verifies as the newest allows"
                }
            );
            version.state = DECRYPT_ONLY.to_string();
            version.verify_until = None;
        }
        if def.kind != Kind::Encryption && index != current {
            // no longer than the newest version says; a newest that says nothing (made with no version before it)
            // leaves none verifying
            let bound = previous_until.unwrap_or(now);
            version.verify_until = Some(version.verify_until.map_or(bound, |own| own.min(bound)));
        }
    }
    if current > 0 {
        // the active version first, as every user of the list takes it (to write and sign under), then the pending one
        let active = opened.remove(current);
        opened.insert(0, active);
    }
    let usable: Vec<Version> = opened.into_iter().filter(|version| version.is_usable(now)).collect();
    let legacy = def.kind != Kind::Encryption && floor <= 1 && usable.iter().any(|version| version.generation == 1);
    Ok((usable, legacy))
}

fn versions(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Vec<Version>, Error> {
    versions_of(keeper, facade, name).map(|(versions, _)| versions)
}

/// Accept the loss of `purpose`'s keys: an operator's answer to a database that lost its key rows (or holds rows of
/// another seal) while values written under them remain. A new active version is made above every generation recorded
/// and every version that opens, at the first id no row has, and `seal.json` records it; the versions before it that
/// still open only decrypt (an encryption key) or verify nothing (a signing key), and values under the lost keys stay
/// unreadable (`_DECRYPT_FAILED_`). A row that does not open stays as it is: it may be the key another server reads this
/// database with, or this one with its seal restored. Returns the new key id.
///
/// # Errors
///
/// Sealed, the rows are under a root key this seal does not have, or the keyring cannot be read or written.
pub fn accept_reset(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<String, Error> {
    let def = purpose(name)?;
    let keyring = keeper.keyring()?;
    let recorded = keyring.generations.get(name).copied().unwrap_or(0);
    let read = read_versions(&keyring.key, facade, name)?;
    // above every generation recorded and every version that opens, so the new key's id names no value written under a
    // lost one; a row that does not open cannot push it further. A signing key's is at least 2, so the key from the conf
    // (which verifies only while the floor is at most 1) verifies nothing after it.
    let signing = def.kind != Kind::Encryption;
    origin::claim_empty(keeper, facade)?;
    let first = read.newest().max(recorded).max(u64::from(signing)).saturating_add(1);
    let now = now_millis();
    let previous_until = signing.then_some(now);
    // as many ids as there are rows can be taken
    let last = first.saturating_add(u64::try_from(read.rows).unwrap_or(0));
    let mut made = None;
    for generation in first..=last {
        let floor = signing.then_some(generation);
        if create_version(&keyring, facade, name, generation, previous_until, floor, false)? {
            made = Some(generation);
            break;
        }
    }
    let Some(generation) = made else {
        return Err(Error::new(format!(
            "the {name} key of generation {first} was not made; try again"
        )));
    };
    origin::take_over(keeper, facade)?;
    keeper.record_keyring_reset(name, generation)?;
    for version in read.opened.iter().filter(|version| version.generation < generation) {
        let until = match def.kind {
            Kind::Encryption if version.is_active() => None,
            Kind::Encryption => continue,
            Kind::Signing { .. } => Some(now),
        };
        if let Err(err) = demote_version(&keyring.key, facade, name, version, until) {
            tracing::error!(error = %err, "the keyring's {name} key {} was not demoted", version.key_id);
        }
    }
    tracing::warn!(
        "Alert: an operator accepted a reset of the keyring's {name} key: generation {generation} was made, and \
         values written under the earlier keys that do not open stay unreadable. Those keys' rows stay: the seal they \
         are of, restored from its recovery bundle, reads them again"
    );
    crate::security_events::note(
        crate::security_events::KEYRING_RESET,
        &format!("{name} to generation {generation}, accepted by an operator"),
    );
    changed();
    forget_cached(keeper);
    if name == FIELD {
        facade.clear_field_keys();
        // the database under the seal was replaced or lost its keys: its rows may hold old-format values again
        keeper.clear_v2_only()?;
    }
    Ok(key_id(name, generation))
}

/// `moqui operator keyring-reset all`: [`accept_reset`] of each purpose with rows in the database of which none opens, and
/// where the keys and stored secrets were another seal's the database is this one's from now on. The new keys' ids, and the
/// names of the stored secrets that do not open, which stay for the seal they are of.
///
/// # Errors
///
/// As [`accept_reset`]; the purposes before the one refused are reset.
pub fn accept_reset_all(keeper: &Keeper, facade: &EntityFacade) -> Result<(Vec<String>, Vec<String>), Error> {
    let keyring = keeper.keyring()?;
    let mut made = Vec::new();
    for def in PURPOSES {
        let read = read_versions(&keyring.key, facade, def.name)?;
        if read.rows > 0 && read.opened.is_empty() {
            made.push(accept_reset(keeper, facade, def.name)?);
        }
    }
    refuse_another_root(&keyring, facade)?;
    origin::take_over(keeper, facade)?;
    Ok((made, unopened_secrets(keeper, facade)?))
}

/// The names of the stored secrets that do not open under this seal, which an operator who gave up another seal's keys is
/// told of.
///
/// # Errors
///
/// Sealed, or the rows cannot be read.
pub fn unopened_secrets(keeper: &Keeper, facade: &EntityFacade) -> Result<Vec<String>, Error> {
    secrets::unopened(&keeper.secret_value_key()?, facade)
}

/// What starts the rewrap of an encryption purpose's values after a rotation (the S1.5 rewrap job registers it): given
/// the facade and the purpose, whether it started one (false: the purpose's values move another way, such as at their
/// next use). With none, the values stay under the version before, which still decrypts.
pub type RewrapStarter = Arc<dyn Fn(&EntityFacade, &str) -> Result<bool, Error> + Send + Sync>;

static REWRAP: std::sync::RwLock<Option<RewrapStarter>> = std::sync::RwLock::new(None);

/// Have `starter` start the rewrap after each rotation of an encryption purpose.
pub fn set_rewrap_starter(starter: RewrapStarter) {
    *REWRAP.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(starter);
}

/// What a rotation made: the new version's id, the versions it left verifying or decrypting, whether the rewrap was
/// started, and on a member of a cluster whether the new version waits for the other live members (`pending`) and
/// which.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Rotated {
    pub purpose: String,
    #[serde(rename = "keyId")]
    pub key_id: String,
    pub previous: Vec<String>,
    #[serde(rename = "rewrapStarted")]
    pub rewrap_started: bool,
    /// The new version is pending: it becomes active once every member in `waiting_for` has loaded it (§3.4).
    pub pending: bool,
    #[serde(rename = "waitingFor")]
    pub waiting_for: Vec<String>,
}

/// Rotate `purpose` (`moqui operator rotate`, plans/archive/Sealed-Secrets.md §3.11): a new version above every generation,
/// recorded in `seal.json`; the version that was active only decrypts (an encryption key, until the rewrap moves its
/// values) or only verifies for the purpose's lifetime (a signing key). With `emergency` a previous signing version
/// verifies nothing from now on, nor does the key from the conf. The new version binds until when the ones before it
/// verify, so one a writer of the database puts back as it was before the rotation verifies no longer. The first
/// version is made first when the purpose has none.
///
/// On a member of a cluster with other live members ([`crate::cluster::live_peers`]) the new version is made
/// [`PENDING`] and becomes active once every live member has loaded it ([`promote_ready`], run by each member's
/// heartbeat, §3.4); every member is told to read the keyring again at once. An emergency rotation is active at once
/// everywhere: the refused version stops verifying on each member as it gets the notice, not a [`RELOAD`] later.
///
/// # Errors
///
/// An unknown purpose, sealed, a rotation of the purpose already pending, or the keyring cannot be read or written.
pub fn rotate(keeper: &Keeper, facade: &EntityFacade, name: &str, emergency: bool) -> Result<Rotated, Error> {
    rotate_with(keeper, facade, name, emergency, false)
}

/// [`rotate`], with `force`: a pending rotation of the purpose becomes active now, without waiting for the members
/// that have not loaded it (recorded as such), and a new one is made active at once.
///
/// # Errors
///
/// As [`rotate`].
pub fn rotate_with(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    emergency: bool,
    force: bool,
) -> Result<Rotated, Error> {
    rotate_settled(
        keeper,
        facade,
        name,
        emergency,
        force,
        crate::cluster::live_peers(facade),
    )
}

/// [`rotate_with`] with the other live members as they were read: the rows go to a new root key's keys first, which
/// needs to know them ([`settle::before_rotation`]); the rotation itself takes a cluster that cannot be read for none.
pub(super) fn rotate_settled(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    emergency: bool,
    force: bool,
    peers: Result<Vec<String>, Error>,
) -> Result<Rotated, Error> {
    purpose(name)?;
    settle::before_rotation(keeper, facade, &peers, name, emergency, force)?;
    let peers = peers.unwrap_or_else(|err| {
        tracing::warn!(error = %err, "the live cluster members were not read");
        Vec::new()
    });
    rotate_among(keeper, facade, name, emergency, force, &peers)
}

/// [`rotate_with`] among `peers`, the other live members of the cluster (none: active at once).
pub(crate) fn rotate_among(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    emergency: bool,
    force: bool,
    peers: &[String],
) -> Result<Rotated, Error> {
    let def = purpose(name)?;
    // the purpose's versions as they are, its first made if it has none; refused as any use is
    let held = versions(keeper, facade, name)?;
    let keyring = keeper.keyring()?;
    let read = read_versions(&keyring.key, facade, name)?;
    if let Some(pending) = read.opened.iter().find(|version| version.state == PENDING) {
        if !(force || emergency) {
            let waiting = waiting_members(facade, &pending.key_id, peers);
            return Err(Error::new(format!(
                "the rotation of {name} to {} is pending, waiting for {}: wait for it, or rotate {name} --force to make \
                 it active now",
                pending.key_id,
                if waiting.is_empty() {
                    "the next heartbeat".to_string()
                } else {
                    waiting.join(", ")
                }
            )));
        }
        if !emergency {
            // forced: the pending version is active now, whoever has not loaded it
            let waiting = waiting_members(facade, &pending.key_id, peers);
            tracing::warn!(
                "Alert: the rotation of {name} to {} is made active by force, before {} loaded it",
                pending.key_id,
                if waiting.is_empty() {
                    "every member".to_string()
                } else {
                    waiting.join(", ")
                }
            );
            let pending = pending.clone();
            return match promote(keeper, facade, name, &pending, &read.opened)? {
                Promoted::Now(previous) => {
                    let rewrap_started = activated(keeper, facade, name, &pending.key_id, false, true);
                    Ok(Rotated {
                        purpose: name.to_string(),
                        key_id: pending.key_id.clone(),
                        previous,
                        rewrap_started,
                        pending: false,
                        waiting_for: Vec::new(),
                    })
                }
                // a heartbeat promoted it meanwhile: active, and what follows was done there
                Promoted::Not => Ok(Rotated {
                    purpose: name.to_string(),
                    key_id: pending.key_id.clone(),
                    previous: Vec::new(),
                    rewrap_started: false,
                    pending: false,
                    waiting_for: Vec::new(),
                }),
            };
        }
    }
    if name == FIELD {
        // the writes under the version that stops being active, counted before it does
        flush_write_counts(keeper, facade);
    }
    let recorded = keyring.generations.get(name).copied().unwrap_or(0);
    let generation = read.newest().max(recorded).saturating_add(1);
    let verify_until = match def.kind {
        Kind::Encryption => None,
        Kind::Signing { .. } if emergency => Some(now_millis()),
        Kind::Signing { lifetime } => {
            Some(now_millis().saturating_add(i64::try_from(lifetime.as_millis()).unwrap_or(i64::MAX)))
        }
    };
    // a signing key's floor: the new version after an emergency; else the oldest version still verifying now, so one
    // whose window has ended verifies nothing if a writer of the database puts it back after this rotation
    let floor = match def.kind {
        Kind::Encryption => None,
        Kind::Signing { .. } if emergency => Some(generation),
        Kind::Signing { .. } => Some(
            held.iter()
                .map(|version| version.generation)
                .min()
                .unwrap_or(generation)
                .max(keyring.floors.get(name).copied().unwrap_or(0)),
        ),
    };
    // a cluster's rotation waits for every live member (§3.4); an emergency, a forced one or a lone server's does not
    let wait = !emergency && !force && !peers.is_empty();
    if wait {
        // a member on a build from before the pending state refuses every keyring use once the newest version is not
        // active, and never loads it: no rotation waits on one
        let behind = members_without_protocol(facade, peers);
        if !behind.is_empty() {
            return Err(Error::new(format!(
                "{} {} not run a build that knows a pending rotation (or has not had a heartbeat since it started): \
                 upgrade every member before rotating {name}, or rotate {name} --force to make the new version active \
                 at once",
                behind.join(", "),
                if behind.len() == 1 { "does" } else { "do" }
            )));
        }
    }
    let state = if wait { PENDING } else { ACTIVE };
    if !create_version_in(&keyring, facade, name, generation, verify_until, floor, true, state)? {
        return Err(Error::new(format!(
            "the {name} key of generation {generation} was not made; try again"
        )));
    }
    let id = key_id(name, generation);
    // the version is in the database now, so what follows it is done though the seal's file cannot be written
    let noted = keeper
        .note_keyring_generation(name, generation)
        .and_then(|()| floor.map_or(Ok(()), |floor| keeper.note_keyring_floor(name, floor)))
        .map_err(|err| {
            Error::new(format!(
                "{id} was made and seal.json does not name it yet, which the next use of the keyring tries again: {}",
                err.message()
            ))
        });
    if wait {
        noted?;
        // this member has it; the others are told to read the keyring again, load it and say so
        acknowledge_version(facade, &id, &own_instance_id(facade));
        changed();
        forget_cached(keeper);
        notify_members(facade, name);
        tracing::warn!(
            "The keyring's {name} key was rotated: {id} is pending until {} loaded it",
            peers.join(", ")
        );
        crate::security_events::note(crate::security_events::ROTATION, &format!("{name} to {id} (pending)"));
        return Ok(Rotated {
            purpose: name.to_string(),
            key_id: id,
            previous: Vec::new(),
            rewrap_started: false,
            pending: true,
            waiting_for: peers.to_vec(),
        });
    }
    let previous = demote_before(keeper, facade, name, generation, emergency, verify_until, &read.opened);
    if emergency && name == XMPP_UPLOAD {
        revoke_derived_uploads(facade);
    }
    let rewrap_started = activated(keeper, facade, name, &id, emergency, force);
    tracing::warn!(
        "The keyring's {name} key was rotated{}: {id} is active, {} left to {}",
        if emergency { " in an emergency" } else { "" },
        if previous.is_empty() {
            "none".to_string()
        } else {
            previous.join(", ")
        },
        match def.kind {
            Kind::Encryption => "decrypt only",
            Kind::Signing { .. } if emergency => "verify nothing",
            Kind::Signing { .. } => "verify for its lifetime",
        }
    );
    noted?;
    Ok(Rotated {
        purpose: name.to_string(),
        key_id: id,
        previous,
        rewrap_started,
        pending: false,
        waiting_for: Vec::new(),
    })
}

/// Finish a rotation of `name` that stopped once its version was written, as when the server ended: a version before the
/// newest active one is still active. It is left only decrypting, or verifying as the newest version allows, and what
/// follows an activation is done ([`activated`]). Returns whether the rewrap started; none when there was nothing to finish.
///
/// # Errors
///
/// An unknown purpose, sealed, or the keyring cannot be read.
pub(crate) fn finish(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Option<bool>, Error> {
    purpose(name)?;
    let keyring = keeper.keyring()?;
    let read = read_versions(&keyring.key, facade, name)?;
    let active = || read.opened.iter().filter(|version| version.is_active());
    let Some(newest) = active().max_by_key(|version| version.generation) else {
        return Ok(None);
    };
    if active().count() < 2 {
        return Ok(None);
    }
    // the bound the newest was made with: an emergency's is not made longer
    let until = newest.previous_until;
    let previous = demote_before(keeper, facade, name, newest.generation, false, until, &read.opened);
    tracing::warn!(
        "The rotation of the keyring's {name} key to {} had stopped and is finished: {} no longer active",
        newest.key_id,
        previous.join(", ")
    );
    Ok(Some(activated(keeper, facade, name, &newest.key_id, false, false)))
}

/// Leave the versions before `generation` that were active (and after an emergency, a signing key's that still
/// verified) only decrypting or verifying, each in a transaction of its own; one that fails is logged and the others go
/// on. Returns the ids demoted.
fn demote_before(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    generation: u64,
    emergency: bool,
    verify_until: Option<i64>,
    opened: &[Version],
) -> Vec<String> {
    let Ok(def) = purpose(name) else {
        return Vec::new();
    };
    let Ok(keyring) = keeper.keyring() else {
        return Vec::new();
    };
    let mut previous = Vec::new();
    for version in opened.iter().filter(|version| version.generation < generation) {
        // a version left pending below the new one (an emergency during a cluster's rotation) is never made active
        let demote = version.is_active()
            || version.state == PENDING
            || (emergency && version.state == DECRYPT_ONLY && matches!(def.kind, Kind::Signing { .. }));
        if !demote {
            continue;
        }
        let until = match def.kind {
            Kind::Encryption => None,
            // an earlier window ends no later than it did
            Kind::Signing { .. } => match (version.verify_until, verify_until) {
                (Some(held), Some(new)) => Some(held.min(new)),
                (_, new) => new,
            },
        };
        // the new version's bound already holds for this one; a demote that fails is logged and the others go on
        match demote_version(&keyring.key, facade, name, version, until) {
            Ok(()) => previous.push(version.key_id.clone()),
            Err(err) => tracing::error!(error = %err, "the keyring's {name} key {} was not demoted", version.key_id),
        }
    }
    previous
}

/// What follows a version becoming active, here and on every member: the held keys read again, the other members told
/// to read the keyring at once, the rewrap started for an encryption key, the members' acknowledgements of it dropped,
/// and the security event. Returns whether the rewrap started.
fn activated(keeper: &Keeper, facade: &EntityFacade, name: &str, id: &str, emergency: bool, forced: bool) -> bool {
    changed();
    if name == FIELD {
        facade.clear_field_keys();
    }
    forget_cached(keeper);
    notify_members(facade, name);
    drop_acknowledgements(facade, id);
    let mut rewrap_started = false;
    if purpose(name).is_ok_and(|def| def.kind == Kind::Encryption) {
        let starter = REWRAP.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        match starter {
            Some(starter) => match starter(facade, name) {
                Ok(started) => {
                    rewrap_started = started;
                    if !started {
                        tracing::info!(
                            "no rewrap job for {name}: its values move to the new version at their next use"
                        );
                    }
                }
                Err(err) => tracing::error!(error = %err, "the rewrap after rotating {name} did not start"),
            },
            None => tracing::warn!(
                "no rewrap job: the {name} values stay under the versions before {id}, which still decrypt"
            ),
        }
    }
    crate::security_events::note(
        crate::security_events::ROTATION,
        &format!(
            "{name} to {id}{}{}",
            if emergency { " (emergency)" } else { "" },
            if forced { " (forced)" } else { "" }
        ),
    );
    rewrap_started
}

/// What [`promote`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Promoted {
    /// The version is active now; the ids of the versions left only decrypting or verifying.
    Now(Vec<String>),
    /// Nothing: another member promoted it first, an emergency left it only decrypting, or its row is gone. What
    /// follows an activation ([`activated`]) is not done again.
    Not,
}

/// Make the pending `version` of `name` active, and the versions that were active before it only decrypt or verify
/// for the purpose's lifetime from now. The row is read again under a lock in its own transaction: when it is no
/// longer pending, nothing is done ([`Promoted::Not`]).
///
/// A signing version's bound on the versions before it ([`Version::previous_until`]) is written again as now plus the
/// purpose's lifetime: made when the rotation began, it could have passed while the version waited, and what the
/// version before signed up to now would stop verifying at once.
pub(crate) fn promote(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    version: &Version,
    opened: &[Version],
) -> Result<Promoted, Error> {
    let def = purpose(name)?;
    let keyring = keeper.keyring()?;
    let verify_until = match def.kind {
        Kind::Encryption => None,
        Kind::Signing { lifetime } => {
            Some(now_millis().saturating_add(i64::try_from(lifetime.as_millis()).unwrap_or(i64::MAX)))
        }
    };
    // never shorter than the bound it was made with
    let previous_until = match (version.previous_until, verify_until) {
        (Some(made), Some(now)) => Some(made.max(now)),
        (made, now) => now.or(made),
    };
    let promoted = facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let Some(mut row) = facade
                .find(ENTITY)?
                .eq("secretKeyringId", Value::string(version.key_id.as_str()))
                .use_cache(false)
                .for_update(true)
                .one()?
            else {
                return Ok(false);
            };
            if text(&row, "stateCode") != PENDING {
                return Ok(false);
            }
            row.set("stateCode", Value::string(ACTIVE));
            row.set(
                "wrappedKey",
                Value::string(wrap_row(
                    &keyring.key.write,
                    &version.key_id,
                    name,
                    ACTIVE,
                    version.generation,
                    Until {
                        verify: None,
                        previous: previous_until,
                        floor: version.floor,
                    },
                    &version.key,
                )),
            );
            row.set("previousUntilMillis", previous_until.map_or(Value::Null, Value::I64));
            row.update(facade)?;
            Ok(true)
        })?;
    if !promoted {
        return Ok(Promoted::Not);
    }
    Ok(Promoted::Now(demote_before(
        keeper,
        facade,
        name,
        version.generation,
        false,
        verify_until,
        opened,
    )))
}

/// This member's instance id in `facade`'s cluster (empty with no cluster).
fn own_instance_id(facade: &EntityFacade) -> String {
    crate::cluster::linked_instance_id(facade).unwrap_or_default()
}

/// Tell the other members of `facade`'s cluster to read the keyring again now ([`reload_notice`]). Nothing with no
/// cluster; a notice that cannot be sent is logged, and the members read it within [`RELOAD`] or at their heartbeat.
fn notify_members(facade: &EntityFacade, name: &str) {
    if !crate::cluster::is_linked(facade) {
        return;
    }
    let sent = crate::cluster::prepare_message(serde_json::json!({"purpose": name}))
        .and_then(|message| crate::cluster::publish(facade, crate::notify::KEYRING_RELOAD, &message));
    if let Err(err) = sent {
        tracing::error!(error = %err, "the other members were not told the {name} key changed");
    }
}

/// A member's notice that the keyring changed (a rotation, a promotion, an emergency; [`crate::notify::KEYRING_RELOAD`])
/// or a cluster recovery: every key held from the keyring here is read again at its next use, so a version refused in
/// an emergency stops verifying at once.
pub fn reload_notice() {
    changed();
}

/// Record that `instance_id` loaded the version `key_id`; a write that fails is logged (the next heartbeat tries again).
pub(super) fn acknowledge_version(facade: &EntityFacade, key_id: &str, instance_id: &str) {
    if instance_id.is_empty() {
        return;
    }
    let made = unchecked(|| {
        let mut row = facade.make_value(ACK_ENTITY)?;
        row.set("secretKeyringId", Value::string(key_id));
        row.set("instanceId", Value::string(instance_id));
        row.set("ackDate", Value::Timestamp(jiff::Timestamp::now()));
        row.create_or_update(facade)?;
        Ok(())
    });
    if let Err(err) = made {
        tracing::warn!(error = %err, "the load of {key_id} by {instance_id} was not recorded");
    }
}

/// The members that acknowledged `key_id`.
pub(super) fn acknowledged(facade: &EntityFacade, key_id: &str) -> Vec<String> {
    unchecked(|| {
        Ok(facade
            .find(ACK_ENTITY)?
            .eq("secretKeyringId", Value::string(key_id))
            .use_cache(false)
            .list()?)
    })
    .map(|rows| rows.iter().map(|row| text(row, "instanceId")).collect())
    .unwrap_or_else(|err| {
        tracing::warn!(error = %err, "the loads of {key_id} were not read");
        Vec::new()
    })
}

/// The members of `members` that have not acknowledged `key_id`.
pub(super) fn waiting_members(facade: &EntityFacade, key_id: &str, members: &[String]) -> Vec<String> {
    let acked = acknowledged(facade, key_id);
    members
        .iter()
        .filter(|member| !acked.contains(member))
        .cloned()
        .collect()
}

/// The mark a member running a build that knows a pending rotation writes at each heartbeat, as an acknowledgement row
/// of this id: a member without a fresh one (an older build during a rolling upgrade) would refuse every keyring use
/// while a version is pending, so a rotation does not wait on it.
pub(crate) const PROTOCOL_MARK: &str = "keyring-protocol.2";

/// How fresh a member's [`PROTOCOL_MARK`] must be: a few heartbeats.
const PROTOCOL_FRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The members of `members` with no fresh [`PROTOCOL_MARK`]; all of them when the marks cannot be read.
fn members_without_protocol(facade: &EntityFacade, members: &[String]) -> Vec<String> {
    let since = now_millis().saturating_sub(i64::try_from(PROTOCOL_FRESH.as_millis()).unwrap_or(i64::MAX));
    let marked: Vec<String> = match unchecked(|| {
        Ok(facade
            .find(ACK_ENTITY)?
            .eq("secretKeyringId", Value::string(PROTOCOL_MARK))
            .use_cache(false)
            .list()?)
    }) {
        Ok(rows) => rows
            .iter()
            .filter(|row| matches!(row.get("ackDate"), Some(Value::Timestamp(at)) if at.as_millisecond() >= since))
            .map(|row| text(row, "instanceId"))
            .collect(),
        Err(err) => {
            tracing::warn!(error = %err, "the members' keyring builds were not read");
            Vec::new()
        }
    };
    members
        .iter()
        .filter(|member| !marked.contains(member))
        .cloned()
        .collect()
}

/// The mark that names the root key the database's rows are under since the last new one, written before the first row
/// moves to its keys ([`settle`]): an acknowledgement row of this start and the root key's id, with [`ROWS_HOLDER`] for
/// the member, the one such row there is. So a server with the seal from before knows the rows are not lost.
pub(super) const ROWS_MARK: &str = "rows.";
pub(super) const ROWS_HOLDER: &str = "database";

/// The root key [`mark_rows`] named last; none in a database no new root key was made for. Run with authorization off.
fn rows_root(facade: &EntityFacade) -> Result<Option<String>, moqui_lib::error::Error> {
    Ok(facade
        .find(ACK_ENTITY)?
        .eq("instanceId", Value::string(ROWS_HOLDER))
        .order_by("ackDate", true)
        .use_cache(false)
        .list()?
        .iter()
        .find_map(|row| text(row, "secretKeyringId").strip_prefix(ROWS_MARK).map(str::to_string)))
}

/// Name `root_id` as the root key the database's rows are under, in place of the one named before.
pub(super) fn mark_rows(facade: &EntityFacade, root_id: &str) -> Result<(), Error> {
    mark_database(facade, &format!("{ROWS_MARK}{root_id}"))
}

/// The marks of the database itself, not of a member ([`ROWS_HOLDER`]), the earliest first.
pub(super) fn database_marks(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let marks = member_marks(facade, ROWS_HOLDER, "")?;
    Ok(marks.into_iter().rev().map(|(mark, _)| mark).collect())
}

/// Make `mark` the database's only one.
pub(super) fn mark_database(facade: &EntityFacade, mark: &str) -> Result<(), Error> {
    facade
        .transactions_for(ACK_ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let held = facade
                .find(ACK_ENTITY)?
                .eq("instanceId", Value::string(ROWS_HOLDER))
                .use_cache(false)
                .list()?;
            if held.len() == 1 && held.iter().all(|row| text(row, "secretKeyringId") == mark) {
                return Ok(());
            }
            for row in held.iter() {
                row.clone().delete(facade)?;
            }
            let mut row = facade.make_value(ACK_ENTITY)?;
            row.set("secretKeyringId", Value::string(mark));
            row.set("instanceId", Value::string(ROWS_HOLDER));
            row.set("ackDate", Value::Timestamp(jiff::Timestamp::now()));
            row.create(facade)?;
            Ok(())
        })?;
    Ok(())
}

/// The marks of `instance_id` that start so, each with its time (epoch milliseconds), the newest first; of one time, the
/// later id.
pub(super) fn member_marks(facade: &EntityFacade, instance_id: &str, start: &str) -> Result<Vec<(String, i64)>, Error> {
    let rows = unchecked(|| {
        Ok(facade
            .find(ACK_ENTITY)?
            .eq("instanceId", Value::string(instance_id))
            .use_cache(false)
            .list()?)
    })?;
    let mut marks: Vec<(String, i64)> = rows
        .iter()
        .map(|row| {
            let at = match row.get("ackDate") {
                Some(Value::Timestamp(at)) => at.as_millisecond(),
                _ => 0,
            };
            (text(row, "secretKeyringId"), at)
        })
        .filter(|(mark, _)| mark.starts_with(start))
        .collect();
    marks.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    Ok(marks)
}

/// Write `mark` of `instance_id`, at the time now but no earlier than `after` (epoch milliseconds).
pub(super) fn put_member_mark(facade: &EntityFacade, mark: &str, instance_id: &str, after: i64) -> Result<(), Error> {
    let at = jiff::Timestamp::from_millisecond(now_millis().max(after))
        .map_err(|err| Error::new(format!("the time of a seal's mark: {err}")))?;
    facade
        .transactions_for(ACK_ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let mut row = facade.make_value(ACK_ENTITY)?;
            row.set("secretKeyringId", Value::string(mark));
            row.set("instanceId", Value::string(instance_id));
            row.set("ackDate", Value::Timestamp(at));
            row.create_or_update(facade)?;
            Ok(())
        })?;
    Ok(())
}

/// Drop the marks `old` says are of a root key replaced since ([`settle`]); what cannot be deleted is logged.
pub(super) fn drop_marks(facade: &EntityFacade, old: impl Fn(&str) -> bool) {
    let dropped = unchecked(|| {
        for row in facade.find(ACK_ENTITY)?.use_cache(false).list()?.iter() {
            if old(&text(row, "secretKeyringId")) {
                row.clone().delete(facade)?;
            }
        }
        Ok(())
    });
    if let Err(err) = dropped {
        tracing::warn!(error = %err, "the marks of an earlier root key were not cleared");
    }
}

/// How many versions of `purpose` open under `keys`.
#[cfg(test)]
pub(super) fn opened_with(keys: &RowKeys, facade: &EntityFacade, purpose: &str) -> usize {
    read_versions(keys, facade, purpose).unwrap().opened.len()
}

/// Drop the acknowledgements of `key_id`, once it is active; one that cannot be deleted is logged.
fn drop_acknowledgements(facade: &EntityFacade, key_id: &str) {
    let dropped = unchecked(|| {
        for row in facade
            .find(ACK_ENTITY)?
            .eq("secretKeyringId", Value::string(key_id))
            .use_cache(false)
            .list()?
            .iter()
        {
            row.clone().delete(facade)?;
        }
        Ok(())
    });
    if let Err(err) = dropped {
        tracing::warn!(error = %err, "the loads of {key_id} were not cleared");
    }
}

/// How long a pending version waits for every live member before each heartbeat names those it waits for.
pub const PENDING_WARN: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// When each pending version was last named as waiting, so the warning comes once per [`PENDING_WARN`].
static WARNED: std::sync::Mutex<BTreeMap<String, std::time::Instant>> = std::sync::Mutex::new(BTreeMap::new());

/// The active and pending key ids of each purpose the database holds, from the rows' plain columns: what a heartbeat
/// compares with what it saw last.
static SEEN: std::sync::Mutex<BTreeMap<std::path::PathBuf, BTreeMap<String, String>>> =
    std::sync::Mutex::new(BTreeMap::new());

/// One member's keyring step of the cluster heartbeat (§3.4), each part failure tolerant:
///
/// 1. the keyring rows changed since the last heartbeat (another member rotated, promoted or reset, and its notice did
///    not come): every key held here is read again before the next write ([`reload_notice`]);
/// 2. this member says it holds the keys of its root key ([`settle::acknowledge`]), and each pending version it opens
///    is acknowledged as loaded by `instance_id`;
/// 3. each pending version every member of `live` (this one among them) acknowledged becomes active; one that waits
///    past [`PENDING_WARN`] names the members it waits for.
pub fn cluster_beat(keeper: &Keeper, facade: &EntityFacade, instance_id: &str, live: &[String]) {
    if keeper.is_ephemeral() || !keeper.is_unsealed() || facade.sim_active() {
        return;
    }
    // this member's build knows a pending rotation: a rotation may wait on it
    acknowledge_version(facade, PROTOCOL_MARK, instance_id);
    settle::acknowledge(keeper, facade, instance_id);
    origin::beat(keeper, facade, instance_id);
    let rows = match unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?)) {
        Ok(rows) => rows,
        Err(err) => {
            tracing::warn!(error = %err, "the keyring was not read at the heartbeat");
            return;
        }
    };
    let mut now_seen: BTreeMap<String, String> = BTreeMap::new();
    let mut pending: Vec<(String, String, Option<jiff::Timestamp>)> = Vec::new();
    for row in rows.iter() {
        let state = text(row, "stateCode");
        if state == ACTIVE || state == PENDING {
            let entry = now_seen.entry(text(row, "purpose")).or_default();
            entry.push_str(&text(row, "secretKeyringId"));
            entry.push(' ');
        }
        if state == PENDING {
            let created = match row.get("createdDate") {
                Some(Value::Timestamp(at)) => Some(*at),
                _ => None,
            };
            pending.push((text(row, "purpose"), text(row, "secretKeyringId"), created));
        }
    }
    {
        let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = seen.entry(keeper.path().to_path_buf()).or_default();
        if *held != now_seen {
            if !held.is_empty() {
                reload_notice();
            }
            *held = now_seen;
        }
    }
    for (name, id, created) in pending {
        let versions = match versions(keeper, facade, &name) {
            Ok(versions) => versions,
            Err(err) => {
                tracing::warn!(error = %err, "the pending {name} key {id} was not loaded here");
                continue;
            }
        };
        let Some(version) = versions.iter().find(|version| version.key_id == id).cloned() else {
            tracing::warn!("the pending {name} key {id} does not open here");
            continue;
        };
        if !acknowledged(facade, &id).iter().any(|member| member == instance_id) {
            // loaded: what this member verifies and decrypts with from now holds it
            reload_notice();
            acknowledge_version(facade, &id, instance_id);
        }
        let waiting = waiting_members(facade, &id, live);
        if waiting.is_empty() {
            let opened = match keeper
                .keyring()
                .and_then(|keyring| read_versions(&keyring.key, facade, &name))
            {
                Ok(read) => read.opened,
                Err(err) => {
                    tracing::warn!(error = %err, "the pending {name} key {id} was not made active");
                    continue;
                }
            };
            match promote(keeper, facade, &name, &version, &opened) {
                // another member's heartbeat promoted it first, or an emergency overtook it
                Ok(Promoted::Not) => {}
                Ok(Promoted::Now(previous)) => {
                    activated(keeper, facade, &name, &id, false, false);
                    tracing::warn!(
                        "The keyring's {name} key {id} is active: every live member loaded it{}",
                        if previous.is_empty() {
                            String::new()
                        } else {
                            format!("; {} left to only decrypt or verify", previous.join(", "))
                        }
                    );
                }
                Err(err) => tracing::warn!(error = %err, "the pending {name} key {id} was not made active"),
            }
        } else if created.is_some_and(|created| {
            jiff::Timestamp::now()
                .as_millisecond()
                .saturating_sub(created.as_millisecond())
                > i64::try_from(PENDING_WARN.as_millis()).unwrap_or(i64::MAX)
        }) {
            let mut warned = WARNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let due = warned.get(&id).is_none_or(|at| at.elapsed() >= PENDING_WARN);
            if due {
                warned.insert(id.clone(), std::time::Instant::now());
                tracing::warn!(
                    "Alert: the rotation of {name} to {id} is still pending: {} have not loaded it (moqui operator \
                     rotate {name} --force makes it active without them)",
                    waiting.join(", ")
                );
            }
        }
    }
}

/// After an emergency rotation of `xmpp-upload`: delete the XMPP file rows whose token was derived from the key
/// (a chat file's, `chatAttachmentId` set), so a token computed with the refused key opens nothing. A row is made again
/// under the new key the next time its file is sent to an XMPP client; an upload slot's token is random and stays. A row
/// that cannot be deleted is logged and the others go on.
fn revoke_derived_uploads(facade: &EntityFacade) {
    const UPLOAD: &str = "moqui.xmpp.XmppUpload";
    let rows = unchecked(|| {
        Ok(facade
            .find(UPLOAD)?
            .condition(Condition::IsNotNull("chatAttachmentId".into()))
            .use_cache(false)
            .list()?)
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(err) => {
            tracing::error!(error = %err, "the XMPP file addresses of the refused upload key were not revoked");
            return;
        }
    };
    let mut revoked = 0usize;
    for row in rows.iter() {
        let deleted = unchecked(|| Ok(row.clone().delete(facade)?));
        match deleted {
            Ok(()) => revoked += 1,
            Err(err) => tracing::error!(
                error = %err,
                "the XMPP file address {} was not revoked",
                text(row, "xmppUploadId")
            ),
        }
    }
    tracing::warn!("{revoked} XMPP file addresses made with the refused upload key were revoked");
}

/// Rotate every purpose the database holds a version of (`rotate all`); one that fails is logged and the others go on.
///
/// # Errors
///
/// Sealed, or the keyring cannot be read.
pub fn rotate_all(
    keeper: &Keeper,
    facade: &EntityFacade,
    emergency: bool,
) -> Result<Vec<Result<Rotated, String>>, Error> {
    rotate_all_with(keeper, facade, emergency, false)
}

/// [`rotate_all`] with `force` ([`rotate_with`]).
///
/// # Errors
///
/// Sealed, or the keyring cannot be read.
pub fn rotate_all_with(
    keeper: &Keeper,
    facade: &EntityFacade,
    emergency: bool,
    force: bool,
) -> Result<Vec<Result<Rotated, String>>, Error> {
    let held = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    let mut out = Vec::new();
    for def in PURPOSES {
        if !held.iter().any(|row| text(row, "purpose") == def.name) {
            continue;
        }
        out.push(rotate_with(keeper, facade, def.name, emergency, force).map_err(|err| {
            tracing::error!(error = %err, "the keyring's {} key was not rotated", def.name);
            format!("{}: {}", def.name, err.message())
        }));
    }
    Ok(out)
}

/// A version's row wrapped again in a state that only decrypts or verifies (until `verify_until` for a signing key),
/// in a transaction of its own.
fn demote_version(
    keyring_key: &RowKeys,
    facade: &EntityFacade,
    purpose: &str,
    version: &Version,
    verify_until: Option<i64>,
) -> Result<(), Error> {
    facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let Some(mut row) = facade
                .find(ENTITY)?
                .eq("secretKeyringId", Value::string(version.key_id.as_str()))
                .use_cache(false)
                .one()?
            else {
                return Err(moqui_lib::error::Error::new(format!(
                    "the key row {} is gone",
                    version.key_id
                )));
            };
            row.set("stateCode", Value::string(DECRYPT_ONLY));
            row.set("verifyUntilMillis", verify_until.map_or(Value::Null, Value::I64));
            row.set("previousUntilMillis", Value::Null);
            row.set("floorGeneration", Value::Null);
            row.set(
                "wrappedKey",
                Value::string(wrap_row(
                    &keyring_key.write,
                    &version.key_id,
                    purpose,
                    DECRYPT_ONLY,
                    version.generation,
                    Until {
                        verify: verify_until,
                        previous: None,
                        floor: None,
                    },
                    &version.key,
                )),
            );
            row.update(facade)?;
            Ok(())
        })
        .map_err(Into::into)
}

/// How long after the rotation that replaced it, and after the last write counted under it, a version may be destroyed:
/// by then every member has read the keyring again, the transactions that wrote under it have ended, and a daily backup
/// has its successor.
const RETIRE_AFTER: std::time::Duration = std::time::Duration::from_secs(DAY);

/// Destroy the version `key_id` (`field.1`) that nothing uses any more (`moqui operator retire`): its row, the only
/// place its key is kept, is deleted. A backup from before still holds it, wrapped under the keyring key. Refused for
/// a version that is active or pending, for one replaced less than [`RETIRE_AFTER`] ago, for a signing key while it
/// still verifies, and for an encryption key while the database holds a value under it, or one that cannot be read to
/// know. A value in a table this server has no entity for is not seen.
///
/// # Errors
///
/// Those refusals, an unknown version, or sealed.
pub fn retire(keeper: &Keeper, facade: &EntityFacade, key_id: &str) -> Result<(), Error> {
    retire_after(keeper, facade, key_id, RETIRE_AFTER)
}

fn retire_after(keeper: &Keeper, facade: &EntityFacade, key_id: &str, wait: std::time::Duration) -> Result<(), Error> {
    let name = key_id.rsplit_once('.').map_or(key_id, |(name, _)| name);
    let def = purpose(name)?;
    if name == FIELD {
        flush_write_counts(keeper, facade);
    }
    // refused as any use of the keyring is; and the versions that still decrypt or verify
    let held = versions(keeper, facade, name)?;
    let keyring = keeper.keyring()?;
    let read = read_versions(&keyring.key, facade, name)?;
    let Some(version) = read.opened.iter().find(|version| version.key_id == key_id) else {
        return Err(Error::new(format!("the keyring holds no key {key_id} that opens")));
    };
    if version.state != DECRYPT_ONLY {
        return Err(Error::new(format!(
            "{key_id} is {}: only a key that a rotation replaced can be destroyed",
            version.state
        )));
    }
    if def.kind == Kind::Encryption {
        if let Some(place) = first_value_under(facade, name, version, &held)? {
            return Err(Error::new(format!(
                "{key_id} is still in use, by a value of {place}: it is destroyed once no value is under it"
            )));
        }
    } else if held.iter().any(|version| version.key_id == key_id) {
        return Err(Error::new(format!("{key_id} still verifies what was signed under it")));
    }
    facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let row = facade
                .find(ENTITY)?
                .eq("secretKeyringId", Value::string(key_id))
                .use_cache(false)
                .for_update(true)
                .one()?;
            let Some(row) = row.filter(|row| text(row, "stateCode") == DECRYPT_ONLY) else {
                return Err(moqui_lib::error::Error::new(format!(
                    "the key row {key_id} changed meanwhile"
                )));
            };
            let changed_at = match row.get("lastUpdatedStamp") {
                Some(Value::Timestamp(at)) => at.as_millisecond(),
                _ => i64::MAX,
            };
            let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
            if now_millis().saturating_sub(changed_at) < wait {
                return Err(moqui_lib::error::Error::new(format!(
                    "{key_id} was replaced or written under less than {} hours ago: destroy it later, once every \
                     server has the new key and a backup holds it",
                    wait / 3_600_000
                )));
            }
            row.clone().delete(facade)?;
            Ok(())
        })?;
    changed();
    if name == FIELD {
        facade.clear_field_keys();
    }
    forget_cached(keeper);
    notify_members(facade, name);
    tracing::warn!("The keyring's {name} key {key_id} was destroyed: no value was under it");
    crate::security_events::note(crate::security_events::ROTATION, &format!("{key_id} destroyed"));
    Ok(())
}

/// Where the database holds a value under `version` of the encryption purpose `name`, if it does. The rows of the
/// vault's machine access do not name their key: one that does not open under the active version (`held`'s first)
/// counts, a stale one too.
fn first_value_under(
    facade: &EntityFacade,
    name: &str,
    version: &Version,
    held: &[Version],
) -> Result<Option<String>, Error> {
    let defined = |entity: &str| moqui_entity::entity::info::is_entity_defined(facade, entity);
    match name {
        FIELD => Ok(moqui_entity::entity::rewrap::first_value_under(
            facade,
            &version.key_id,
        )?),
        MESH_RADIO_KEY if defined(MESH_RADIO) => {
            let under = Condition::Begins(
                FieldRef::new("keySealed"),
                Value::string(format!("{}:", version.key_id)),
            );
            let count = unchecked(|| Ok(facade.find(MESH_RADIO)?.condition(under).use_cache(false).count()?))?;
            Ok((count > 0).then(|| MESH_RADIO.to_string()))
        }
        VAULT_MACHINE if defined(MACHINE_ACCESS) => {
            // the label of moqui-vault-server's machine key is the purpose's name
            let active = held
                .first()
                .map(|active| moqui_vault::kdf::hkdf_sha256(active.key.as_bytes(), b"", VAULT_MACHINE.as_bytes()));
            let rows = unchecked(|| Ok(facade.find(MACHINE_ACCESS)?.use_cache(false).list()?))?;
            let elsewhere = rows.iter().any(|row| {
                let ids = ["environmentId", "vaultId", "vaultItemId"].map(|id| text(row, id));
                let sealed = moqui_vault::text::unhex(&text(row, "sealedItemKey")).unwrap_or_default();
                !active
                    .as_ref()
                    .is_some_and(|key| moqui_vault::machine::open(key, &ids[0], &ids[1], &ids[2], &sealed).is_ok())
            });
            Ok(elsewhere.then(|| MACHINE_ACCESS.to_string()))
        }
        MESH_RADIO_KEY | VAULT_MACHINE => Ok(None),
        // an encryption purpose added without saying where its values are
        _ => Ok(Some(format!(
            "the purpose {name}, whose values this command does not know"
        ))),
    }
}

/// One purpose's versions, read for each use of a key from code (a session's signature on each request): kept for
/// [`RELOAD`], or until the keyring changes here.
#[derive(Clone)]
struct Cached {
    /// When they are read again.
    reload_at: std::time::Instant,
    changes: u64,
    versions: Arc<Vec<Version>>,
    legacy: bool,
}

static CACHE: std::sync::Mutex<BTreeMap<(std::path::PathBuf, String), Cached>> = std::sync::Mutex::new(BTreeMap::new());

/// Drop the versions held for `keeper`: after a change of the keyring, and at a seal.
pub(super) fn forget_cached(keeper: &Keeper) {
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|(path, _), _| path != keeper.path());
}

/// `purpose`'s versions for code that signs, verifies or seals with them: the active one first, then the ones that
/// still verify or decrypt; held for [`RELOAD`].
///
/// # Errors
///
/// Sealed, an unknown purpose, or a refused keyring.
pub fn purpose_versions(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<Arc<Vec<Version>>, Error> {
    cached_versions(keeper, facade, name).map(|(versions, _)| versions)
}

/// [`purpose_versions`] with whether the key from the conf still verifies.
fn cached_versions(keeper: &Keeper, facade: &EntityFacade, name: &str) -> Result<(Arc<Vec<Version>>, bool), Error> {
    purpose(name)?;
    if !keeper.is_unsealed() {
        return Err(Error::new(format!("sealed: the {name} key opens only once unsealed")));
    }
    let slot = (keeper.path().to_path_buf(), name.to_string());
    let changes = CHANGES.load(std::sync::atomic::Ordering::SeqCst);
    // a version read before a change of the keyring is not used after it: an emergency may have refused it
    let held = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&slot)
        .filter(|held| held.changes == changes)
        .cloned();
    if let Some(held) = &held {
        if std::time::Instant::now() < held.reload_at {
            return Ok((Arc::clone(&held.versions), held.legacy));
        }
    }
    let (versions, legacy, reload) = match (versions_of(keeper, facade, name), held) {
        (Ok((versions, legacy)), _) => (versions, legacy, RELOAD),
        // the keyring could not be read (the database did not answer), which says nothing against the ones held: they
        // stay in use, each until its own time, and are read again soon
        (Err(err), Some(held)) if keeper.is_unsealed() && !super::is_refusal(&err) => {
            tracing::warn!(error = %err, "The {name} keys could not be read again now: the ones held stay in use");
            let now = now_millis();
            let versions: Vec<Version> = held
                .versions
                .iter()
                .filter(|version| version.is_usable(now))
                .cloned()
                .collect();
            (versions, held.legacy, REFUSAL_HELD)
        }
        (Err(err), _) => return Err(err),
    };
    let versions = Arc::new(versions);
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // read before a seal and held after it, they would stay in the memory of a sealed server
    if keeper.is_unsealed() {
        cache.insert(
            slot,
            Cached {
                reload_at: std::time::Instant::now() + reload,
                changes,
                versions: Arc::clone(&versions),
                legacy,
            },
        );
    }
    Ok((versions, legacy))
}

/// The keyring of the server code runs in: the keeper and the entity facade of the current execution context's
/// factory, else of the server this process booted last. `None` with no factory, or one with no keyring (no seal, or a
/// memory-only one): its keys then come from the conf as before the keyring.
pub struct Ring {
    pub keeper: Arc<Keeper>,
    pub facade: EntityFacade,
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_RING: std::cell::RefCell<Option<(Arc<Keeper>, EntityFacade)>> = const { std::cell::RefCell::new(None) };
}

/// Use `keeper` and `facade` as this thread's keyring while `body` runs (a test of code that finds its keyring itself).
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn with_test_ring<T>(keeper: Arc<Keeper>, facade: EntityFacade, body: impl FnOnce() -> T) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            TEST_RING.with(|ring| ring.borrow_mut().take());
        }
    }
    TEST_RING.with(|ring| *ring.borrow_mut() = Some((keeper, facade)));
    let _clear = Clear;
    body()
}

/// The keyring of the server code runs in ([`Ring`]).
#[must_use]
pub fn ring() -> Option<Ring> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some((keeper, facade)) = TEST_RING.with(|ring| ring.borrow().clone()) {
        return Some(Ring { keeper, facade });
    }
    let factory = crate::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .or_else(crate::context::ExecutionContextFactory::running)?;
    let keeper = factory.seal_keeper()?;
    if keeper.is_ephemeral() {
        return None;
    }
    let facade = factory.entity()?;
    Some(Ring { keeper, facade })
}

/// The keys of a signing purpose for code: the one to sign with and its generation, and the ones a signature is
/// verified with, each a key of its own for `label` (HKDF of the version's key, plans/archive/Sealed-Secrets.md §3.1). With no
/// keyring (no seal), the one key `legacy` gives, with no generation, as before the keyring. With a keyring, `legacy`
/// still verifies while the purpose's first version does and `seal.json` marks the purpose for it (from the first
/// version's making until a reset or an emergency rotation): a value signed before the keyring stays good for as long
/// as a value of the first version (§3.11).
pub struct SigningKeys {
    sign: (Option<u64>, zeroize::Zeroizing<Vec<u8>>),
    verify: Vec<(Option<u64>, zeroize::Zeroizing<Vec<u8>>)>,
}

impl SigningKeys {
    /// The key to sign with.
    #[must_use]
    pub fn signing_key(&self) -> &[u8] {
        &self.sign.1
    }

    /// The generation of the key to sign with; `None` with no keyring.
    #[must_use]
    pub fn generation(&self) -> Option<u64> {
        self.sign.0
    }

    /// Every key a signature is checked with, the signing one first, each with its generation (`None` for the key from
    /// the conf).
    pub fn verifying(&self) -> impl Iterator<Item = (Option<u64>, &[u8])> {
        self.verify
            .iter()
            .map(|(generation, key)| (*generation, key.as_slice()))
    }

    /// The key that verifies a signature that names `generation` (`None`: one with no key id, from before the
    /// keyring).
    #[must_use]
    pub fn verifying_key(&self, generation: Option<u64>) -> Option<&[u8]> {
        self.verify
            .iter()
            .find(|(held, _)| *held == generation)
            .map(|(_, key)| key.as_slice())
    }
}

/// [`SigningKeys`] of `purpose` for `label`, from the keyring of the server code runs in ([`ring`]), else `legacy`.
///
/// # Errors
///
/// A refused or sealed keyring, or with no keyring a `legacy` that fails.
pub fn signing_keys(
    name: &str,
    label: &str,
    legacy: impl Fn() -> Result<zeroize::Zeroizing<Vec<u8>>, Error>,
) -> Result<SigningKeys, Error> {
    let Some(ring) = ring() else {
        let key = legacy()?;
        return Ok(SigningKeys {
            sign: (None, key.clone()),
            verify: vec![(None, key)],
        });
    };
    signing_keys_of(&ring.keeper, &ring.facade, name, label, legacy)
}

/// [`signing_keys`] of a given keyring.
///
/// # Errors
///
/// A refused or sealed keyring.
pub fn signing_keys_of(
    keeper: &Keeper,
    facade: &EntityFacade,
    name: &str,
    label: &str,
    legacy: impl Fn() -> Result<zeroize::Zeroizing<Vec<u8>>, Error>,
) -> Result<SigningKeys, Error> {
    let (versions, legacy_verifies) = cached_versions(keeper, facade, name)?;
    let derive = |version: &Version| {
        zeroize::Zeroizing::new(
            moqui_vault::kdf::hkdf_sha256(version.key.as_bytes(), b"", label.as_bytes())
                .as_bytes()
                .to_vec(),
        )
    };
    let Some(active) = versions.first() else {
        return Err(Error::new(format!("the keyring gave no {name} key")));
    };
    let mut verify: Vec<(Option<u64>, zeroize::Zeroizing<Vec<u8>>)> = versions
        .iter()
        .map(|version| (Some(version.generation), derive(version)))
        .collect();
    if legacy_verifies {
        if let Ok(key) = legacy() {
            verify.push((None, key));
        }
    }
    Ok(SigningKeys {
        sign: (Some(active.generation), derive(active)),
        verify,
    })
}

/// The keys of an encryption purpose for code that seals with it (the vault's machine access): the active one first,
/// then the ones that still decrypt, each HKDF of the version's key for `label`, with its key id. `None` with no
/// keyring.
///
/// # Errors
///
/// A refused or sealed keyring.
pub fn sealing_keys(name: &str, label: &str) -> Result<Option<Vec<(String, Key32)>>, Error> {
    let Some(ring) = ring() else {
        return Ok(None);
    };
    let versions = purpose_versions(&ring.keeper, &ring.facade, name)?;
    Ok(Some(
        versions
            .iter()
            .map(|version| {
                (
                    version.key_id.clone(),
                    moqui_vault::kdf::hkdf_sha256(version.key.as_bytes(), b"", label.as_bytes()),
                )
            })
            .collect(),
    ))
}

/// `plaintext` sealed under encryption purpose `name`'s active version (HKDF for `label`), bound to `ad` (what it is
/// and whose: a copy into another row does not open): `<keyId>:<base64>`, the nonce in the ciphertext. `None` with no
/// keyring (no seal), where nothing is sealed.
///
/// # Errors
///
/// A refused or sealed keyring, or one with no active version.
pub fn seal_value(name: &str, label: &str, ad: &[&[u8]], plaintext: &[u8]) -> Result<Option<String>, Error> {
    let Some(keys) = sealing_keys(name, label)? else {
        return Ok(None);
    };
    let (key_id, key) = keys
        .first()
        .ok_or_else(|| Error::new(format!("the keyring has no active {name} key")))?;
    let sealed = moqui_vault::aead::seal(key, ad, plaintext, &mut OsRng);
    Ok(Some(format!("{key_id}:{}", encode(&sealed))))
}

/// A value [`open_value`] opened, and whether it was under the active version.
pub type Opened = (zeroize::Zeroizing<Vec<u8>>, bool);

/// What [`seal_value`] sealed, opened with the version its key id names, and whether that version is the active one
/// (one sealed under an earlier version is sealed again at its next use, as the rewrap of an encryption purpose
/// asks). `None` with no keyring.
///
/// # Errors
///
/// A refused or sealed keyring, a key id it holds no version of (retired, or another keyring's), or a value that does
/// not open with `ad` (changed, or copied from another row).
pub fn open_value(name: &str, label: &str, ad: &[&[u8]], sealed: &str) -> Result<Option<Opened>, Error> {
    let Some(keys) = sealing_keys(name, label)? else {
        return Ok(None);
    };
    let (key_id, body) = sealed
        .trim()
        .rsplit_once(':')
        .ok_or_else(|| Error::new("a sealed value is <keyId>:<base64>"))?;
    let at = keys
        .iter()
        .position(|(id, _)| id == key_id)
        .ok_or_else(|| Error::new(format!("no {name} key {key_id} decrypts now")))?;
    let opened = moqui_vault::aead::open(&keys[at].1, ad, &decode(body)?)
        .map_err(|_| Error::new(format!("the sealed value does not open under {key_id}")))?;
    Ok(Some((opened, at == 0)))
}

/// Add the field values sealed since the last time ([`crate::entity::crypto::take_write_counts`]) to their key rows'
/// `writeCount`, each in a transaction of its own with the row locked, so two flushes at once (two members, a reload
/// and the Keys screen) both count. A count goes only to the row whose key it was sealed under (its id and
/// [`crate::entity::crypto::key_tag`]): one of another keyring of the process (or of the crypt pass) is left for that
/// keyring's flush. A count that cannot be added is logged and kept for the next time (failure tolerance). Run as the
/// keys are read again ([`RELOAD`]), before a rotation, and for the Keys screen.
pub fn flush_write_counts(keeper: &Keeper, facade: &EntityFacade) {
    let counts = crate::entity::crypto::take_write_counts();
    if counts.is_empty() {
        return;
    }
    // the tags of this keyring's field keys: a count of a key id it holds under another key is not its
    let tags: BTreeMap<String, [u8; 8]> = match keeper
        .keyring()
        .and_then(|keyring| read_versions(&keyring.key, facade, FIELD))
    {
        Ok(read) => read
            .opened
            .iter()
            .map(|version| (version.key_id.clone(), crate::entity::crypto::key_tag(&version.key)))
            .collect(),
        Err(err) => {
            tracing::debug!(error = %err, "the write counts are kept: the keyring cannot be read now");
            crate::entity::crypto::restore_write_counts(counts);
            return;
        }
    };
    let (ours, mut kept): (Vec<_>, Vec<_>) = counts
        .into_iter()
        .partition(|count| tags.get(&count.key_id) == Some(&count.tag));
    for count in ours {
        if let Err(err) = add_write_count(facade, &count.key_id, count.count) {
            tracing::warn!(error = %err, "the write count of the key {} was not added; it is kept for the next time", count.key_id);
            kept.push(count);
        }
    }
    if !kept.is_empty() {
        crate::entity::crypto::restore_write_counts(kept);
    }
}

/// Add `count` to the key row `key_id`'s `writeCount`, the row locked for the update.
fn add_write_count(facade: &EntityFacade, key_id: &str, count: u64) -> Result<(), moqui_lib::error::Error> {
    facade
        .transactions_for(ENTITY)?
        .run(TransactionAttribute::ForceNew, None, || {
            let _authz = (moqui_entity::hooks::get().disable_authz)();
            let Some(mut row) = facade
                .find(ENTITY)?
                .eq("secretKeyringId", Value::string(key_id))
                .use_cache(false)
                .for_update(true)
                .one()?
            else {
                return Ok(());
            };
            let held: i64 = text(&row, "writeCount").trim().parse().unwrap_or(0);
            row.set(
                "writeCount",
                Value::I64(held.saturating_add(i64::try_from(count).unwrap_or(i64::MAX))),
            );
            row.update(facade)
        })
}

/// The keyring's versions for the Keys screen and `moqui operator`: each row of each purpose, its state, generation,
/// dates and write count, never a key.
///
/// # Errors
///
/// The rows cannot be read.
pub fn inventory(keeper: &Keeper, facade: &EntityFacade) -> Result<Vec<serde_json::Value>, Error> {
    flush_write_counts(keeper, facade);
    let rows = unchecked(|| Ok(facade.find(ENTITY)?.use_cache(false).list()?))?;
    let mut out: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "keyId": text(row, "secretKeyringId"),
                "purpose": text(row, "purpose"),
                "generation": text(row, "generation").trim().parse::<u64>().unwrap_or(0),
                "state": text(row, "stateCode"),
                "createdDate": text(row, "createdDate"),
                "createdMillis": match row.get("createdDate") {
                    Some(Value::Timestamp(at)) => Some(at.as_millisecond()),
                    _ => None,
                },
                "verifyUntilMillis": text(row, "verifyUntilMillis").trim().parse::<i64>().ok(),
                "writeCount": text(row, "writeCount").trim().parse::<u64>().unwrap_or(0),
            })
        })
        .collect();
    // a pending version names the live members that have not loaded it yet (§3.4)
    if out.iter().any(|row| row["state"] == PENDING) {
        let mut live = crate::cluster::live_peer_ids(facade);
        live.push(own_instance_id(facade));
        live.retain(|member| !member.is_empty());
        for row in out.iter_mut().filter(|row| row["state"] == PENDING) {
            let id = row["keyId"].as_str().unwrap_or_default().to_string();
            row["waitingFor"] = serde_json::json!(waiting_members(facade, &id, &live));
        }
    }
    out.sort_by(|a, b| {
        (a["purpose"].as_str(), a["generation"].as_u64()).cmp(&(b["purpose"].as_str(), b["generation"].as_u64()))
    });
    Ok(out)
}

/// The entity facade's field keys from the keyring (plans/archive/Sealed-Secrets.md §3.1), while the keeper is unsealed. A
/// keeper with a memory-only root (a production instance before `moqui operator init`) keeps no keyring: the facade
/// stays on its crypt pass, which the boot refuses there.
pub struct KeyringSource {
    keeper: Arc<Keeper>,
    /// The last refusal and when it was made: given again for [`REFUSAL_HELD`] without reading the keyring, so a
    /// refused keyring does not take the seal's lock and query the database for each field of each row.
    refusal: std::sync::Mutex<Option<(std::time::Instant, u64, String)>>,
    /// When the keys the facade holds are to be loaded again, and the keyring changes when they were: [`RELOAD`] after
    /// a load, so a version another member of a cluster made is read, and at once after a change here.
    reload_at: std::sync::Mutex<Option<std::time::Instant>>,
    loaded_changes: std::sync::atomic::AtomicU64,
    /// Drops the facade's field keys and its list caches at once when the keeper is sealed (§3.5), not at the next
    /// use; held as long as the source, and through a weak handle, so it keeps the facade from nothing.
    seal_watch: std::sync::Mutex<Option<super::SealWatch>>,
}

/// How long the keys a facade holds are kept before the keyring is read again: a rotation on another member of a
/// cluster reaches this one within it.
const RELOAD: std::time::Duration = std::time::Duration::from_secs(30);

/// Moved on by each change an operator makes to the keyring ([`accept_reset`], a rotation), so a held refusal from
/// before it is not given again.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn changed() {
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// How long a refusal of the keyring is given again before the keyring is read again, and how long after a read that
/// failed the keys held stay in use before the next.
const REFUSAL_HELD: std::time::Duration = std::time::Duration::from_secs(5);

impl KeyringSource {
    #[must_use]
    pub fn new(keeper: Arc<Keeper>) -> Self {
        Self {
            keeper,
            refusal: std::sync::Mutex::new(None),
            reload_at: std::sync::Mutex::new(None),
            loaded_changes: std::sync::atomic::AtomicU64::new(CHANGES.load(std::sync::atomic::Ordering::SeqCst)),
            seal_watch: std::sync::Mutex::new(None),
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

    /// Have the keys held loaded again `after` from now.
    fn reload_after(&self, after: std::time::Duration) {
        *self.reload_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            std::time::Instant::now().checked_add(after);
    }
}

impl FieldKeySource for KeyringSource {
    fn field_keys(
        &self,
        facade: &EntityFacade,
        pass_keys: &[(String, Key32)],
    ) -> Result<Option<FieldKeys>, FieldKeysError> {
        self.load(facade, pass_keys).map_err(|err| {
            if !self.keeper.is_unsealed() || super::is_refusal(&err) {
                FieldKeysError::Refused(err.into())
            } else {
                FieldKeysError::Unavailable(err.into())
            }
        })
    }

    fn still_held(&self) -> bool {
        if !self.keeper.is_unsealed() {
            return false;
        }
        let changes = CHANGES.load(std::sync::atomic::Ordering::SeqCst);
        let changed = self.loaded_changes.swap(changes, std::sync::atomic::Ordering::SeqCst) != changes;
        let mut reload_at = self.reload_at.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = std::time::Instant::now();
        if !changed && reload_at.is_none_or(|at| now < at) {
            return true;
        }
        // this caller loads them; until it has, and if it cannot, the others use the ones held
        *reload_at = now.checked_add(REFUSAL_HELD);
        false
    }

    fn check_key_row(&self, row: &crate::entity::EntityValue) -> Result<(), moqui_lib::error::Error> {
        let opens =
            !self.keeper.is_ephemeral() && open_row(&self.keeper.keyring()?.key, &text(row, "purpose"), row).is_some();
        if opens {
            return Ok(());
        }
        Err(moqui_lib::error::Error::new(
            "the key does not open under this server's seal, so the data is another instance's, or is from before a \
             new root key of this one: its keyring is not loaded, and neither is a record with an encrypted value under \
             one of its keys. This server's own keys and values are as they were. To load the data whole, load it where \
             that instance's seal.json is, or the one from before the new root key",
        ))
    }
}

impl KeyringSource {
    fn load(&self, facade: &EntityFacade, pass_keys: &[(String, Key32)]) -> Result<Option<FieldKeys>, Error> {
        if self.keeper.is_ephemeral() {
            return Ok(None);
        }
        if !self.keeper.is_unsealed() {
            return Err(super::refusal("sealed: the encrypted fields open only once unsealed"));
        }
        if let Some(message) = self.held_refusal() {
            return Err(super::refusal(message));
        }
        flush_write_counts(&self.keeper, facade);
        let versions = match versions(&self.keeper, facade, FIELD) {
            Ok(versions) => {
                self.hold_refusal(None);
                versions
            }
            Err(err) => {
                // only a refusal is given again: the database may answer the next read
                self.hold_refusal(super::is_refusal(&err).then(|| err.message().to_string()));
                return Err(err);
            }
        };
        let mut versions = versions.into_iter();
        let Some(first) = versions.next() else {
            return Err(refused("the keyring gave no field key".to_string()));
        };
        let mut keys = FieldKeys::new(first.key_id, first.key)?;
        for version in versions {
            keys.add_decrypt_only(version.key_id, version.key)?;
        }
        self.reload_after(RELOAD);
        // values written under the crypt pass before the keyring (a development install that made its seal later)
        for (id, key) in pass_keys {
            keys.add_decrypt_only(id.clone(), key.clone())?;
        }
        Ok(Some(keys))
    }
}

/// Have `facade` take its field keys from `keeper`'s keyring, and drop them, with the list caches whose rows hold
/// decrypted values, as soon as the keeper is sealed.
pub fn install(facade: &EntityFacade, keeper: Arc<Keeper>) {
    let source = Arc::new(KeyringSource::new(Arc::clone(&keeper)));
    let weak = facade.downgrade();
    let watch = keeper.on_seal(Arc::new(move || {
        if let Some(facade) = weak.upgrade() {
            facade.clear_field_keys();
            if let Err(err) = crate::entity::cache::clear_all_list_caches(&facade) {
                tracing::warn!(error = %err, "the entity list caches were not cleared at the seal");
            }
        }
    }));
    *source
        .seal_watch
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(watch);
    facade.set_field_key_source(source);
}

#[cfg(test)]
#[path = "keyring_tests.rs"]
mod tests;
