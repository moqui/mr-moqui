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

//! `rekey` and `rotate-root` (plans/archive/Sealed-Secrets.md §3.3). `rekey` keeps the root key and wraps it under another
//! method (or the same with new input), authorized by the recovery shares or a `passphrase` seal's passphrase; only it
//! changes the method. From the `dev` seal, whose file holds its root key, it is the way to a seal that guards
//! something: a new root key, the recovery shares made for the first time (see [`RekeyAuth::Dev`]). `rotate-root`,
//! authorized by the recovery shares, `rotate-root`
//! makes a new root key: the method wrap, the recovery wrap (under the same recovery key, so the shares stay), the
//! bootstrap secrets and the `SecretValue` data key are written beside the old ones in a new `seal.json`, which
//! replaces the old file in one rename. A crash before the rename leaves the old root in use. Either one, given the
//! shares, also opens a sealed server, as `unseal --recovery` does.

use zeroize::Zeroizing;

use super::{
    bootstrap, check_root, file, recovery, Inner, Issued, Keeper, MethodKind, OpenedBy, PreparedRecovery, RootKey,
    SealFile,
};
use crate::context::Error;

/// Why a `rotate-root` is refused on a member of a cluster with other live members (`peers`), unless `force`d
/// (plans/archive/Sealed-Secrets.md §3.3): each member's `seal.json` holds the same root key, wrapped under that member's own
/// method, and a new root made here would be this member's alone. A coordinated rotation across members (each one
/// unsealed, rewrapping the new root under its own method and acknowledging before every member switches) is not
/// built; until it is, the root is rotated on a cluster by restoring each member from a new recovery bundle (Run-Deploy,
/// Cluster). `None` when it may go on.
#[must_use]
pub fn cluster_refusal(peers: &[String], force: bool) -> Option<Error> {
    if peers.is_empty() || force {
        return None;
    }
    Some(Error::new(format!(
        "this server is a member of a cluster with other live members ({}), whose seal.json files hold the same root \
         key: a new root made here would be this member's alone. Rotate the root on one member, export its recovery \
         bundle and restore each other member from it (Run-Deploy, Cluster), or rotate-root --force to rotate this \
         member's alone",
        peers.join(", ")
    )))
}

/// The check before `rotate-root`, failing closed: `peers` is the read of the cluster's other live members, or `None`
/// when this server does not serve yet and nothing can be read. A read that failed, or none, refuses unless `force`, as
/// other members may hold the same root; then [`cluster_refusal`]. Returns the peers the rotation goes ahead without
/// (empty on a lone server, or when forced past a failed read).
///
/// # Errors
///
/// Refused, naming why and how to go on.
pub fn cluster_check(peers: Option<Result<Vec<String>, Error>>, force: bool) -> Result<Vec<String>, Error> {
    let peers = match peers {
        Some(Ok(peers)) => peers,
        Some(Err(err)) if !force => {
            return Err(Error::new(format!(
                "the cluster's live members were not read ({}), so whether another member holds this root key is not \
                 known: try again, or rotate-root --force to rotate this member's alone",
                err.message()
            )));
        }
        None if !force => {
            return Err(Error::new(
                "this server does not serve yet, so whether another live member of a cluster holds this root key is \
                 not known: rotate the root once it serves, or rotate-root --force to rotate this member's alone",
            ));
        }
        Some(Err(_)) | None => {
            tracing::warn!("Alert: rotate-root forced without knowing the cluster's live members");
            return Ok(Vec::new());
        }
    };
    match cluster_refusal(&peers, force) {
        Some(refused) => Err(refused),
        None => Ok(peers),
    }
}

/// What authorizes a `rekey`.
pub enum RekeyAuth {
    /// The recovery shares, at least the threshold; they open any seal but the `dev` one.
    RecoveryShares(Vec<Zeroizing<String>>),
    /// The current `passphrase` seal's passphrase; a wrong one is counted as at `unseal`.
    Passphrase(Zeroizing<String>),
    /// The current seal is the `dev` seal, which has no secret: its file holds its root key, so whoever could read
    /// the file had the key. The rekey makes a new root key, moves the bootstrap secrets onto it with a new `SecretValue`
    /// data key and a new keyring key (as `rotate-root`), and makes the recovery shares; the keyring's data keys
    /// themselves predate it (`moqui operator rotate all --emergency` makes new ones).
    Dev,
}

/// What `rekey` changes to, and what authorizes it.
pub struct Rekey {
    pub auth: RekeyAuth,
    pub method: MethodKind,
    /// The new passphrase of the `passphrase` method.
    pub passphrase: Option<Zeroizing<String>>,
}

/// What authorizes a new set of recovery shares, which open the seal by themselves: what opens it now.
pub enum SharesAuth {
    /// The host's root, for an automatic method, whose key or credential is the host's own.
    HostRoot,
    /// The current `passphrase` seal's passphrase; a wrong one is counted as at `unseal`.
    Passphrase(Zeroizing<String>),
    /// The `shamir` method's shares, at least its threshold; a wrong one is counted as at `unseal`.
    MethodShares(Vec<Zeroizing<String>>),
}

/// What `rotate-root` takes.
pub struct RotateRoot {
    /// The recovery shares, at least the threshold.
    pub shares: Vec<Zeroizing<String>>,
    /// The passphrase of a `passphrase` seal, which wraps the new root key.
    pub passphrase: Option<Zeroizing<String>>,
}

impl Keeper {
    /// Refused while the wait after a wrong entry runs.
    fn not_waiting(inner: &Inner) -> Result<(), Error> {
        match inner
            .retry_at
            .and_then(|at| at.checked_duration_since(std::time::Instant::now()))
        {
            Some(wait) => Err(Error::new(format!(
                "wait {:.1} s before the next attempt (after a wrong entry)",
                wait.as_secs_f64()
            ))),
            None => Ok(()),
        }
    }

    /// The root key from the current `passphrase` seal's passphrase; a wrong one is counted as at `unseal`.
    fn root_by_passphrase(&self, inner: &mut Inner, passphrase: &str) -> Result<RootKey, Error> {
        Self::not_waiting(inner)?;
        let conf = self.conf();
        let seal = inner
            .file
            .as_ref()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if seal.method_kind() != MethodKind::Passphrase.name() {
            return Err(Error::new(format!(
                "this seal ({}) takes no passphrase: its recovery shares authorize a rekey",
                seal.method_kind()
            )));
        }
        match super::methods::passphrase::unwrap(&seal.method, passphrase, &conf)? {
            Some(root) => {
                check_root(seal, &root, OpenedBy::Method)?;
                Ok(root)
            }
            None => Err(self.wrong_entry(inner, &conf, "passphrase")),
        }
    }

    /// The root key and the recovery key from the recovery shares; a wrong share is counted as at `unseal`.
    fn recover(
        &self,
        inner: &mut Inner,
        shares: &[Zeroizing<String>],
    ) -> Result<(RootKey, moqui_vault::keys::Key32), Error> {
        Self::not_waiting(inner)?;
        let conf = self.conf();
        let seal = inner
            .file
            .as_ref()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        let recovery = seal
            .recovery
            .clone()
            .ok_or_else(|| Error::new("this seal has no recovery shares (the dev seal)"))?;
        let Some(key) = recovery::key_from(shares, &recovery)? else {
            return Err(self.wrong_entry(inner, &conf, "recovery share"));
        };
        let root = recovery::open_root(&key, &recovery)?;
        check_root(seal, &root, OpenedBy::Recovery)?;
        Ok((root, key))
    }

    /// Wrap the root key under another method (plans/archive/Sealed-Secrets.md §3.3), authorized by the recovery shares or
    /// the current passphrase. The recovery shares and the root key stay; the method's own shares are issued for
    /// `shamir`. From the `dev` seal ([`RekeyAuth::Dev`]) the root key is new and the recovery shares are issued.
    ///
    /// # Errors
    ///
    /// Too few or wrong shares, a wrong passphrase, an authorization that is not this seal's, the `dev` seal on a
    /// production instance, or the new method cannot wrap.
    pub fn rekey(&self, request: Rekey) -> Result<Issued, Error> {
        let Some(_attempt) = moqui_lib::sync::try_lock(&self.attempt) else {
            return Err(Error::new("another unseal attempt is running; try again when it ends"));
        };
        let conf = self.conf();
        if request.method == MethodKind::Dev && conf.production() {
            return Err(super::dev_refused());
        }
        let mut inner = self.inner();
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let root = match &request.auth {
            RekeyAuth::RecoveryShares(shares) => self.recover(&mut inner, shares)?.0,
            RekeyAuth::Passphrase(passphrase) => self.root_by_passphrase(&mut inner, passphrase)?,
            RekeyAuth::Dev => return self.rekey_from_dev(&mut inner, &request),
        };
        let (method, issued) = self.wrap_method(
            &root,
            request.method,
            request.passphrase.as_deref().map(String::as_str),
            &conf,
        )?;
        let mut seal = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        let old = seal.method_kind().to_string();
        seal.method = method;
        seal.generation += 1;
        file::stage(&self.path, &mut seal, &root)?.commit()?;
        inner.file = Some(seal);
        self.opened(&mut inner, root);
        tracing::warn!(
            "Rekeyed: the root key is wrapped by the {} method now, in place of {old}",
            request.method.name()
        );
        Ok(issued)
    }

    /// [`RekeyAuth::Dev`]: off the `dev` seal, with a new root key and the recovery shares made.
    fn rekey_from_dev(&self, inner: &mut Inner, request: &Rekey) -> Result<Issued, Error> {
        let conf = self.conf();
        let old = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if old.method_kind() != MethodKind::Dev.name() {
            return Err(Error::new(format!(
                "this seal is {}, not the dev seal: its recovery shares or its passphrase authorize a rekey",
                old.method_kind()
            )));
        }
        if request.method == MethodKind::Dev {
            return Err(Error::new("the seal is the dev seal already"));
        }
        let old_root = super::methods::automatic(MethodKind::Dev)?.unwrap(&old.method, &conf)?;
        check_root(&old, &old_root, OpenedBy::Method)?;
        let root = RootKey::random()?;
        let (method, mut issued) = self.wrap_method(
            &root,
            request.method,
            request.passphrase.as_deref().map(String::as_str),
            &conf,
        )?;
        let (recovery, shares) = recovery::make(&root, &conf)?;
        issued.recovery_shares = shares;
        let mut seal = old.clone();
        seal.method = method;
        seal.recovery = Some(recovery);
        seal.generation += 1;
        seal.root_id = root.id();
        bootstrap::rewrap(&old, &old_root, &mut seal, &root)?;
        file::stage(&self.path, &mut seal, &root)?.commit()?;
        inner.file = Some(seal);
        self.opened(inner, root);
        tracing::warn!(
            "Rekeyed off the dev seal: a new root key wrapped by the {} method, and recovery shares made. The \
             keyring's keys and the stored secrets predate it (the dev seal's file held what wraps them): `moqui \
             operator rotate all --emergency` makes new keys",
            request.method.name()
        );
        Ok(issued)
    }

    /// Make a new set of recovery shares for the ones there, while unsealed, once `auth` is what opens this seal: for
    /// shares that were lost, or never read. The old ones open the seal until [`Self::keep_recovery_shares`] keeps the
    /// new set, which the operator does once they have it; dropped, nothing changes.
    ///
    /// # Errors
    ///
    /// Sealed, a boot with no seal, the `dev` seal (which has no shares), an authorization that is not this seal's
    /// method's or is wrong, or the file cannot be read.
    pub fn new_recovery_shares(&self, auth: &SharesAuth) -> Result<(PreparedRecovery, Vec<Zeroizing<String>>), Error> {
        let Some(_attempt) = moqui_lib::sync::try_lock(&self.attempt) else {
            return Err(Error::new("another unseal attempt is running; try again when it ends"));
        };
        let mut inner = self.inner();
        if inner.ephemeral {
            return Err(Error::new("this boot has no seal: its root key is in memory only"));
        }
        if inner.root.is_none() {
            return Err(Error::new(
                "sealed: new recovery shares are made once it is unsealed (`moqui operator unseal`)",
            ));
        }
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let seal = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        if seal.recovery.is_none() {
            return Err(Error::new("this seal has no recovery shares (the dev seal)"));
        }
        let kind = MethodKind::parse(seal.method_kind())?;
        match auth {
            SharesAuth::HostRoot if kind.automatic() => {}
            SharesAuth::Passphrase(passphrase) if kind == MethodKind::Passphrase => {
                self.root_by_passphrase(&mut inner, passphrase)?;
            }
            SharesAuth::MethodShares(shares) if kind == MethodKind::Shamir => {
                self.root_by_method_shares(&mut inner, shares)?;
            }
            _ => {
                return Err(Error::new(format!(
                    "new recovery shares of a {} seal are authorized by {}",
                    kind.name(),
                    match kind {
                        MethodKind::Passphrase => "its current passphrase",
                        MethodKind::Shamir => "the method's own shares, as at `moqui operator unseal`",
                        _ => "root: run this as root on the server",
                    }
                )))
            }
        }
        drop(held);
        drop(inner);
        self.prepare_recovery_shares()
    }

    /// Keep the set of [`Self::new_recovery_shares`] in place of the old one, whose shares no longer open this seal,
    /// and still open a recovery bundle made before. The method, the root key and every key under it stay.
    ///
    /// # Errors
    ///
    /// As [`Self::commit_recovery_shares`].
    pub fn keep_recovery_shares(&self, prepared: PreparedRecovery) -> Result<(), Error> {
        self.commit_recovery_shares(prepared)?;
        // the ones of an automatic first start that nobody read open nothing now
        self.inner().held_shares = None;
        Ok(())
    }

    /// The root key from the current `shamir` seal's own shares; a wrong one is counted as at `unseal`.
    fn root_by_method_shares(&self, inner: &mut Inner, shares: &[Zeroizing<String>]) -> Result<RootKey, Error> {
        Self::not_waiting(inner)?;
        let conf = self.conf();
        let seal = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        let (salt, hashes) = super::methods::shamir::hashes(&seal.method)?;
        let threshold = super::methods::shamir::threshold(&seal.method)?;
        let mut given: Vec<moqui_vault::shamir::Share> = Vec::with_capacity(shares.len());
        for share in shares {
            let Some(share) = recovery::check(share, &salt, &hashes)? else {
                return Err(self.wrong_entry(inner, &conf, "share"));
            };
            if given.iter().any(|other| other.index == share.index) {
                return Err(Error::new(format!("share {} was given twice", share.index)));
            }
            given.push(share);
        }
        if given.len() < threshold {
            return Err(Error::new(format!(
                "{} of the {threshold} shares this seal asks for were given",
                given.len()
            )));
        }
        let root = super::methods::shamir::unwrap(&seal.method, &given)?;
        check_root(&seal, &root, OpenedBy::Method)?;
        Ok(root)
    }

    /// The new seal file and root key of a `rotate-root`, not yet written.
    pub(super) fn rotated(
        &self,
        inner: &mut Inner,
        request: &RotateRoot,
    ) -> Result<(SealFile, RootKey, Issued), Error> {
        let conf = self.conf();
        let (old_root, recovery_key) = self.recover(inner, &request.shares)?;
        let old = inner
            .file
            .clone()
            .ok_or_else(|| Error::new("this runtime has no seal yet"))?;
        // the new root key goes under the method this file names, so the file is one the keeper wrote
        super::check_mac(&old, &old_root)?;
        let kind = MethodKind::parse(old.method_kind())?;
        let root = RootKey::random()?;
        let (method, issued) =
            self.wrap_method(&root, kind, request.passphrase.as_deref().map(String::as_str), &conf)?;
        let mut seal = old.clone();
        seal.method = method;
        seal.generation += 1;
        seal.root_id = root.id();
        if let Some(recovery) = seal.recovery.as_mut() {
            recovery.wrapped_root = recovery::wrap_root(&recovery_key, &root);
        }
        bootstrap::rewrap(&old, &old_root, &mut seal, &root)?;
        Ok((seal, root, issued))
    }

    /// Make a new root key, with a new keyring key and `SecretValue` data key, and seal the bootstrap secrets again under
    /// it, authorized by the recovery shares (plans/archive/Sealed-Secrets.md §3.3); the new `seal.json` replaces the old
    /// one in one rename, and the database's rows are moved to the new keys after it ([`super::settle`]).
    ///
    /// # Errors
    ///
    /// Too few or wrong shares, a `passphrase` seal with no passphrase, or the file cannot be written.
    pub fn rotate_root(&self, request: RotateRoot) -> Result<Issued, Error> {
        let Some(_attempt) = moqui_lib::sync::try_lock(&self.attempt) else {
            return Err(Error::new("another unseal attempt is running; try again when it ends"));
        };
        let mut inner = self.inner();
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        // the old root key's proof seed, which signs the new proof key for a manager (Vault-Instances §4.4)
        let previous = inner.root.as_ref().map(super::unsealed_proof_seed);
        let (mut seal, root, issued) = self.rotated(&mut inner, &request)?;
        file::stage(&self.path, &mut seal, &root)?.commit()?;
        inner.file = Some(seal);
        self.opened(&mut inner, root);
        inner.previous_proof = previous;
        tracing::warn!(
            "Rotated the root key: seal.json holds the new wraps, and new keys the rows of the keyring and of the stored \
             secrets are moved to. Export the recovery bundle again; a database backup made before needs the bundle made \
             before"
        );
        Ok(issued)
    }
}
