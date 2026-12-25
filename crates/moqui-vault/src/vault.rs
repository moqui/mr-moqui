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

//! Vault keys, item keys and bodies (plans/archive/Vault-Instances.md §3.2): a single-secret vault's key under a password
//! (Argon2id) or a generated key (HKDF); a shared-key vault's key wrapped to each member's personal key and signed by
//! its maker; item keys wrapped by the vault key, or to an operational vault's deposit key; item bodies under their
//! item key. An operational item's type, binding and clear name are in the associated data of its item-key wrap and
//! of its body.

use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::aead;
use crate::hpke;
use crate::kdf::{self, Argon2Params, PasswordWrap};
use crate::keys::Key32;
use crate::names::{refs, ItemLabel, Names, Purpose};
use crate::personal::{self, PersonalKey, PersonalPublic};
use crate::rng::Rng;
use crate::sign::{SigningKey, Statement, VerifyingKey, SIGNATURE_LEN};
use crate::Error;

const GENERATED_INFO: &[u8] = b"moqui-vault generated key";

/// Which item a key or body belongs to. `label` is an operational item's clear columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemRef<'a> {
    pub vault_id: &'a str,
    pub item_id: &'a str,
    pub key_version: u64,
    pub label: Option<ItemLabel<'a>>,
}

impl<'a> ItemRef<'a> {
    fn names(&self, purpose: Purpose) -> Names<'a> {
        Names::new(purpose, self.vault_id, self.item_id, self.key_version).with_label(self.label)
    }

    /// A body's names carry no key version (it is 0): a rotation rewraps item keys, not bodies, and the item key,
    /// whose wrap names the version, already binds the body to it.
    fn body_names(&self) -> Names<'a> {
        Names::new(Purpose::Body, self.vault_id, self.item_id, 0).with_label(self.label)
    }
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// A new random vault key.
pub fn new_vault_key(rng: &mut dyn Rng) -> Key32 {
    Key32::random(rng)
}

// ----- Single-secret vaults -----

/// Wraps a single-secret vault's key under its password.
pub fn wrap_vault_key_with_password(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    password: &[u8],
    rng: &mut dyn Rng,
) -> Result<PasswordWrap, Error> {
    let parts = Names::new(Purpose::VaultKey, vault_id, "", key_version).parts(&[b"password"]);
    kdf::wrap_with_password(vault_key.as_bytes(), password, &refs(&parts), rng)
}

/// Opens a single-secret vault's key, with the wrap to store again when it was under the Argon2id target.
pub fn open_vault_key_with_password(
    wrap: &PasswordWrap,
    vault_id: &str,
    key_version: u64,
    password: &[u8],
    rng: &mut dyn Rng,
) -> Result<(Key32, Option<PasswordWrap>), Error> {
    let parts = Names::new(Purpose::VaultKey, vault_id, "", key_version).parts(&[b"password"]);
    let opened = kdf::open_with_password(wrap, password, &refs(&parts))?;
    let key = Key32::from_slice(&opened)?;
    let rewrapped = if kdf::needs_rewrap(wrap.params) {
        Some(kdf::wrap_with_password_at(
            key.as_bytes(),
            password,
            &refs(&parts),
            Argon2Params::TARGET,
            rng,
        )?)
    } else {
        None
    };
    Ok((key, rewrapped))
}

/// A new generated key for a single-secret vault: 256 random bits as grouped base32, to download or print.
pub fn new_generated_key(rng: &mut dyn Rng) -> Zeroizing<String> {
    personal::new_recovery_code(rng)
}

/// Wraps a single-secret vault's key under a generated key (HKDF, as it is already random): `salt ‖ AEAD`.
pub fn wrap_vault_key_with_generated(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    generated: &str,
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    let parts = Names::new(Purpose::VaultKey, vault_id, "", key_version).parts(&[b"generated"]);
    personal::seal_with_code(vault_key.as_bytes(), generated, GENERATED_INFO, &refs(&parts), rng)
}

pub fn open_vault_key_with_generated(
    sealed: &[u8],
    vault_id: &str,
    key_version: u64,
    generated: &str,
) -> Result<Key32, Error> {
    let parts = Names::new(Purpose::VaultKey, vault_id, "", key_version).parts(&[b"generated"]);
    Key32::from_slice(&personal::open_with_code(
        sealed,
        generated,
        GENERATED_INFO,
        &refs(&parts),
    )?)
}

// ----- Members of a shared-key vault -----

/// A member's wrap of the vault key, as `VaultMember` stores it: HPKE to the member's personal key, signed by the
/// member with the manage role who made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberWrap {
    pub vault_id: String,
    pub key_version: u64,
    pub member_user_id: String,
    pub member_key_id: String,
    pub sealed: Vec<u8>,
    pub signer_user_id: String,
    pub signer_key_id: String,
    pub signature: Vec<u8>,
}

impl MemberWrap {
    fn signed_parts(&self, member: &PersonalPublic) -> Vec<Vec<u8>> {
        vec![
            self.vault_id.as_bytes().to_vec(),
            self.key_version.to_be_bytes().to_vec(),
            self.member_user_id.as_bytes().to_vec(),
            self.member_key_id.as_bytes().to_vec(),
            member.to_bytes().to_vec(),
            digest(&self.sealed).to_vec(),
            self.signer_user_id.as_bytes().to_vec(),
            self.signer_key_id.as_bytes().to_vec(),
        ]
    }

    /// Checks the signature with `signer`'s key. Whether that signer may make this wrap is the key-version chain's
    /// question ([`crate::keyversion::Chain::accept_wrap`]).
    pub fn verify(&self, member: &PersonalPublic, signer: &VerifyingKey) -> Result<(), Error> {
        signer.verify(
            Statement::MemberWrap,
            &refs(&self.signed_parts(member)),
            &self.signature,
        )
    }
}

/// The member a wrap is for.
#[derive(Clone, Copy, Debug)]
pub struct Recipient<'a> {
    pub user_id: &'a str,
    pub key_id: &'a str,
    pub public: &'a PersonalPublic,
}

/// The member who signs.
#[derive(Clone, Copy, Debug)]
pub struct Signer<'a> {
    pub user_id: &'a str,
    pub key_id: &'a str,
    pub key: &'a PersonalKey,
}

/// Wraps the vault key to a member and signs the wrap (§3.9, Add; and each remaining member at a rotation).
pub fn wrap_vault_key_to_member(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    member: Recipient,
    signer: Signer,
    rng: &mut dyn Rng,
) -> Result<MemberWrap, Error> {
    let names = Names::new(Purpose::VaultKey, vault_id, "", key_version);
    let sealed = hpke::wrap(
        &member.public.encrypt,
        &names,
        &[member.user_id.as_bytes()],
        vault_key.as_bytes(),
        rng,
    )?;
    let mut wrap = MemberWrap {
        vault_id: vault_id.to_string(),
        key_version,
        member_user_id: member.user_id.to_string(),
        member_key_id: member.key_id.to_string(),
        sealed,
        signer_user_id: signer.user_id.to_string(),
        signer_key_id: signer.key_id.to_string(),
        signature: Vec::new(),
    };
    let signature: [u8; SIGNATURE_LEN] = signer
        .key
        .signing_key()
        .sign(Statement::MemberWrap, &refs(&wrap.signed_parts(member.public)));
    wrap.signature = signature.to_vec();
    Ok(wrap)
}

/// Opens this member's wrap after checking its signature with `signer`'s key. A missing or wrong signature is
/// refused before anything is decrypted.
pub fn open_member_wrap(wrap: &MemberWrap, me: &PersonalKey, signer: &VerifyingKey) -> Result<Key32, Error> {
    wrap.verify(&me.public(), signer)?;
    let names = Names::new(Purpose::VaultKey, &wrap.vault_id, "", wrap.key_version);
    hpke::unwrap_key(
        me.encrypt_key(),
        &names,
        &[wrap.member_user_id.as_bytes()],
        &wrap.sealed,
    )
}

// ----- Items -----

/// A new random item key.
pub fn new_item_key(rng: &mut dyn Rng) -> Key32 {
    Key32::random(rng)
}

/// Wraps an item key by the vault key, with the key version it was made at in front of it (8 bytes): a rotation's
/// rewrap keeps it, so a member's client learns the key's age from the wrap and not from the server's row. 0 for a key
/// the server made ([`unwrap_deposited_item_key`]), which no write keeps.
pub fn wrap_item_key(vault_key: &Key32, item_key: &Key32, made_at: u64, item: ItemRef, rng: &mut dyn Rng) -> Vec<u8> {
    let parts = item.names(Purpose::ItemKey).parts(&[]);
    let mut plain = Zeroizing::new(Vec::with_capacity(VERSION_LEN + item_key.as_bytes().len()));
    plain.extend_from_slice(&made_at.to_be_bytes());
    plain.extend_from_slice(item_key.as_bytes());
    aead::seal(vault_key, &refs(&parts), &plain, rng)
}

const VERSION_LEN: usize = 8;

/// Unwraps an item key; one moved to another item, vault or version, or an operational item under another type,
/// binding or name, does not open.
pub fn unwrap_item_key(vault_key: &Key32, wrapped: &[u8], item: ItemRef) -> Result<Key32, Error> {
    unwrap_dated_item_key(vault_key, wrapped, item).map(|(key, _)| key)
}

/// As [`unwrap_item_key`], with the key version the item key was made at.
pub fn unwrap_dated_item_key(vault_key: &Key32, wrapped: &[u8], item: ItemRef) -> Result<(Key32, u64), Error> {
    let parts = item.names(Purpose::ItemKey).parts(&[]);
    let plain = aead::open(vault_key, &refs(&parts), wrapped)?;
    let (made_at, key) = plain
        .split_first_chunk::<VERSION_LEN>()
        .ok_or(Error::Format("an item key's wrap starts with a key version"))?;
    Ok((Key32::from_slice(key)?, u64::from_be_bytes(*made_at)))
}

/// The last part of a body's names: the body starts with its revision.
const BODY_WITH_REVISION: &[u8] = b"revision";

/// An opened body: the item's revision it was sealed as, by who sealed it, and its JSON. `Debug` shows no bytes.
pub struct OpenedBody {
    pub revision: u64,
    pub json: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for OpenedBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedBody")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// Seals an item's JSON body as the item's `revision` (from 1: the one this write makes) under its item key, padded,
/// at most 64 KiB with the revision, which is sealed in front of the JSON. So a client that keeps the highest revision
/// it opened tells an older copy by the body itself, whatever revision the server's row names.
pub fn seal_item_body(
    item_key: &Key32,
    item: ItemRef,
    revision: u64,
    body: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    if revision == 0 {
        return Err(Error::Format("an item's revision is from 1"));
    }
    let mut sealed = Zeroizing::new(Vec::with_capacity(REVISION_LEN + body.len()));
    sealed.extend_from_slice(&revision.to_be_bytes());
    sealed.extend_from_slice(body);
    let parts = item.body_names().parts(&[BODY_WITH_REVISION]);
    aead::seal_body(item_key, &refs(&parts), &sealed, rng)
}

const REVISION_LEN: usize = 8;

/// Opens a body and the revision sealed in it; `item.key_version` is not part of a body's names, so a body opens
/// across a rotation. The item's row may name a later revision: taking a deposit in moves the row's and leaves the body.
pub fn open_item_body(item_key: &Key32, item: ItemRef, sealed: &[u8]) -> Result<OpenedBody, Error> {
    let parts = item.body_names().parts(&[BODY_WITH_REVISION]);
    let opened = aead::open_body(item_key, &refs(&parts), sealed)?;
    let Some((revision, json)) = opened.split_first_chunk::<REVISION_LEN>() else {
        return Err(Error::Format("a body starts with its revision"));
    };
    Ok(OpenedBody {
        revision: u64::from_be_bytes(*revision),
        json: Zeroizing::new(json.to_vec()),
    })
}

/// Seals a personal vault's header (its name, as the client writes it) under the vault key of `key_version`, padded:
/// the server never sees the name. A rotation seals it again under the new version.
pub fn seal_header(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    header: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    let parts = Names::new(Purpose::VaultHeader, vault_id, "", key_version).parts(&[]);
    aead::seal_body(vault_key, &refs(&parts), header, rng)
}

/// Opens a header sealed under `key_version`; one moved to another vault or version does not open.
pub fn open_header(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let parts = Names::new(Purpose::VaultHeader, vault_id, "", key_version).parts(&[]);
    aead::open_body(vault_key, &refs(&parts), sealed)
}

/// An item key moved from one key version to the next at a rotation: unwrapped by the old vault key, wrapped by the
/// new. The body is not touched.
pub fn rewrap_item_key(
    old_key: &Key32,
    new_key: &Key32,
    wrapped: &[u8],
    item: ItemRef,
    new_version: u64,
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    let (item_key, made_at) = unwrap_dated_item_key(old_key, wrapped, item)?;
    Ok(wrap_item_key(
        new_key,
        &item_key,
        made_at,
        ItemRef {
            key_version: new_version,
            ..item
        },
        rng,
    ))
}

/// What a rotation makes (§3.9, Remove): the new vault key, every item key rewrapped under it, each remaining
/// member's wrap, and for an operational vault a new deposit key, since the old one's private half was under the old
/// vault key. The caller signs the new member list ([`crate::keyversion::Chain::next`]).
#[derive(Debug)]
pub struct Rotated {
    pub key_version: u64,
    pub vault_key: Key32,
    pub item_keys: Vec<(String, Vec<u8>)>,
    pub member_wraps: Vec<MemberWrap>,
    pub deposit: Option<(DepositPublic, Vec<u8>)>,
}

/// What a rotation starts from: the old version's key and wrapped item keys, the members who stay (their keys
/// checked by the caller), and whether the vault is operational.
#[derive(Debug)]
pub struct RotateInput<'a> {
    pub vault_id: &'a str,
    pub old_version: u64,
    pub old_key: &'a Key32,
    pub items: &'a [(ItemRef<'a>, &'a [u8])],
    pub members: &'a [Recipient<'a>],
    pub operational: bool,
    pub signer: Signer<'a>,
}

/// Rotates a vault key to the next version.
pub fn rotate(input: RotateInput, rng: &mut dyn Rng) -> Result<Rotated, Error> {
    let key_version = input.old_version + 1;
    let vault_key = new_vault_key(rng);
    let mut item_keys = Vec::with_capacity(input.items.len());
    for (item, wrapped) in input.items {
        if item.vault_id != input.vault_id || item.key_version != input.old_version {
            return Err(Error::Refused("an item key of another vault or version"));
        }
        let rewrapped = rewrap_item_key(input.old_key, &vault_key, wrapped, *item, key_version, rng)?;
        item_keys.push((item.item_id.to_string(), rewrapped));
    }
    let mut member_wraps = Vec::with_capacity(input.members.len());
    for member in input.members {
        member_wraps.push(wrap_vault_key_to_member(
            &vault_key,
            input.vault_id,
            key_version,
            *member,
            input.signer,
            rng,
        )?);
    }
    let deposit = if input.operational {
        Some(new_deposit_key(
            &vault_key,
            input.vault_id,
            key_version,
            input.signer,
            rng,
        )?)
    } else {
        None
    };
    Ok(Rotated {
        key_version,
        vault_key,
        item_keys,
        member_wraps,
        deposit,
    })
}

// ----- The deposit key of an operational vault -----

/// The deposit key's public half as an operational vault stores it in the clear, signed by the member with the
/// manage role who made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepositPublic {
    pub vault_id: String,
    pub key_version: u64,
    pub public: hpke::PublicKey,
    pub signer_user_id: String,
    pub signer_key_id: String,
    pub signature: Vec<u8>,
}

impl DepositPublic {
    fn signed_parts(&self) -> Vec<Vec<u8>> {
        vec![
            self.vault_id.as_bytes().to_vec(),
            self.key_version.to_be_bytes().to_vec(),
            self.public.as_bytes().to_vec(),
            self.signer_user_id.as_bytes().to_vec(),
            self.signer_key_id.as_bytes().to_vec(),
        ]
    }

    /// The server checks this against the vault's signed member list before it deposits; a member's client on each
    /// open.
    pub fn verify(&self, signer: &VerifyingKey) -> Result<(), Error> {
        signer.verify(Statement::DepositKey, &refs(&self.signed_parts()), &self.signature)
    }
}

/// A new deposit key: its private half wrapped by the vault key, and its public half signed.
pub fn new_deposit_key(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    signer: Signer,
    rng: &mut dyn Rng,
) -> Result<(DepositPublic, Vec<u8>), Error> {
    let secret = hpke::SecretKey::random(rng);
    let mut public = DepositPublic {
        vault_id: vault_id.to_string(),
        key_version,
        public: secret.public()?,
        signer_user_id: signer.user_id.to_string(),
        signer_key_id: signer.key_id.to_string(),
        signature: Vec::new(),
    };
    public.signature = signer
        .key
        .signing_key()
        .sign(Statement::DepositKey, &refs(&public.signed_parts()))
        .to_vec();
    let parts = Names::new(Purpose::DepositKey, vault_id, "", key_version).parts(&[]);
    let wrapped = aead::seal(vault_key, &refs(&parts), secret.as_key().as_bytes(), rng);
    Ok((public, wrapped))
}

/// The deposit key's private half, unwrapped by the vault key.
pub fn open_deposit_key(
    vault_key: &Key32,
    vault_id: &str,
    key_version: u64,
    wrapped: &[u8],
) -> Result<hpke::SecretKey, Error> {
    let parts = Names::new(Purpose::DepositKey, vault_id, "", key_version).parts(&[]);
    let opened = aead::open(vault_key, &refs(&parts), wrapped)?;
    Ok(hpke::SecretKey::from_key(Key32::from_slice(&opened)?))
}

/// The server's deposit of a new item's key: checked against the deposit key's signature by `signer` (whom the
/// caller found with the manage role in the vault's signed member list, [`crate::keyversion::Chain::accept_deposit`]),
/// then wrapped to it. `item.key_version` is the vault's current version, and a deposit key of another version is
/// refused: a rotation makes a new one. The server can write the item but not read it back.
pub fn wrap_item_key_to_deposit(
    deposit: &DepositPublic,
    signer: &VerifyingKey,
    item_key: &Key32,
    item: ItemRef,
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, Error> {
    deposit.verify(signer)?;
    if deposit.vault_id != item.vault_id {
        return Err(Error::Refused("the deposit key is another vault's"));
    }
    if deposit.key_version != item.key_version {
        return Err(Error::Refused(
            "the deposit key is not of the vault's current key version",
        ));
    }
    hpke::wrap(
        &deposit.public,
        &item.names(Purpose::DepositItemKey),
        &[],
        item_key.as_bytes(),
        rng,
    )
}

/// A deposit, as the server signs it with its lease key: the vault, the item, the key version and the label, the item's
/// revision, the hash of its sealed body and that of its wrapped item key. The deposit key's public half is in the clear,
/// so whoever writes the vault's rows could wrap a key to it and seal a body under that key; only the server's lease key
/// makes this signature.
#[derive(Clone, Copy, Debug)]
pub struct Deposited<'a> {
    pub item: ItemRef<'a>,
    pub revision: u64,
    /// [`body_hash`] of the sealed body, which a member's client is given instead of an operational body.
    pub body_hash: &'a [u8],
    pub wrapped: &'a [u8],
}

/// The hash of a sealed body that a deposit's signature is over.
pub fn body_hash(sealed: &[u8]) -> [u8; 32] {
    Sha256::digest(sealed).into()
}

impl Deposited<'_> {
    fn parts(&self) -> Vec<Vec<u8>> {
        let mut parts = self.item.names(Purpose::DepositItemKey).parts(&[]);
        parts.push(self.revision.to_be_bytes().to_vec());
        parts.push(self.body_hash.to_vec());
        parts.push(Sha256::digest(self.wrapped).to_vec());
        parts
    }

    /// The server's signature.
    pub fn sign(&self, lease_key: &SigningKey) -> Vec<u8> {
        lease_key.sign(Statement::DepositedItem, &refs(&self.parts())).to_vec()
    }

    /// A client's check that the server with `lease_key` made this deposit.
    pub fn verify(&self, lease_key: &VerifyingKey, signature: &[u8]) -> Result<(), Error> {
        lease_key.verify(Statement::DepositedItem, &refs(&self.parts()), signature)
    }
}

/// A member's unwrap of a deposited item key, with the deposit key's private half; the client then wraps it by the
/// vault key ([`wrap_item_key`]).
pub fn unwrap_deposited_item_key(deposit: &hpke::SecretKey, wrapped: &[u8], item: ItemRef) -> Result<Key32, Error> {
    hpke::unwrap_key(deposit, &item.names(Purpose::DepositItemKey), &[], wrapped)
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
