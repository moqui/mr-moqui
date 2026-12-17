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

//! Data classes and the restore gate (plan 23 §7).
//!
//! - [`CATALOG`]: what goes in each data class and how it is kept. Only class A is backed up.
//! - [`verify_chain`]: the deletion and collection ledger is a signed hash chain. A restore reads the head from the
//!   independent authority and refuses a missing, forked or tampered record.
//! - [`restore`]: after a database restore, verify the ledger, apply deletions recorded after the restore point, turn
//!   every open spend hold into `unknown` (so no restored hold can dispatch), and keep effects and ingress closed
//!   until a fresh installation activation arrives. The gate state is the `AgentRestoreGate` row.
//!
//! Time is the server's clock in milliseconds, passed in.

use std::collections::BTreeSet;

use ed25519_dalek::{Signer as _, SigningKey, Verifier as _, VerifyingKey};
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use sha2::{Digest, Sha256};

use crate::budget::{State as HoldState, RESERVATION};
use crate::support::{in_tx, stamp, text_of};

pub(crate) const GATE: &str = "moqui.agent.code.AgentRestoreGate";

/// A data class (plan 23 §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// System of record. Continuous backup with point-in-time recovery.
    A,
    /// Durable in a system we do not run. We keep references.
    B,
    /// Rebuildable from class A, source or CI.
    C,
    /// Ephemeral by design. Never backed up.
    D,
}

impl Class {
    /// Whether we back up data of this class.
    #[must_use]
    pub const fn backed_up(self) -> bool {
        matches!(self, Self::A)
    }
}

/// One row of the data class table: data, class and where it lives.
pub type Item = (&'static str, Class, &'static str);

/// The data class table (plan 23 §7.2).
pub const CATALOG: &[Item] = &[
    (
        "moqui database",
        Class::A,
        "CNPG moqui-pg: daily base backup, continuous WAL, 30 days, another region",
    ),
    (
        "moqui_content blobs, Git storage and fences",
        Class::A,
        "same cluster recovery target as moqui",
    ),
    (
        "vault records and wrapped data keys",
        Class::A,
        "vault, separate from the member database",
    ),
    (
        "deletion and collection records",
        Class::A,
        "independent immutable store",
    ),
    (
        "external effect dispatch evidence",
        Class::A,
        "independent immutable journal",
    ),
    (
        "installation activation and owner fences",
        Class::A,
        "independent management authority",
    ),
    ("seal and identity bundle", Class::A, "KMS-protected bundle"),
    ("audit anchors", Class::A, "independent immutable store"),
    (
        "OpenTofu state",
        Class::A,
        "versioned remote state bucket, second region",
    ),
    ("global directory database", Class::A, "its own Postgres in 2 regions"),
    ("Talos etcd", Class::A, "hourly encrypted snapshot"),
    ("KMS keys", Class::A, "cloud KMS, 30-day deletion wait"),
    ("pushed branches and PRs", Class::B, "the Git host"),
    ("provider accounts and history", Class::B, "the provider"),
    ("manifests, Helm values, chaos experiments", Class::C, "Git deploy/"),
    (
        "container and session images",
        Class::C,
        "registry; rebuild from source",
    ),
    ("seeds and caches", Class::C, "node XFS, CSI snapshots"),
    ("read models from the event log", Class::C, "rebuild by replay"),
    ("materialized profile homes", Class::C, "rebuild from the bundle digest"),
    ("base profile t3", Class::C, "regenerate from source"),
    ("CNPG replicas", Class::C, "copies, not a backup"),
    (
        "live work roots between checkpoints",
        Class::D,
        "PVC; loss is bounded by the last checkpoint",
    ),
    ("CLI caches, logs and shell snapshots", Class::D, "pod overlay"),
    ("session scratch, scrollback, preview profiles", Class::D, "pod"),
    ("metrics, logs and traces", Class::D, "monitor retention"),
    (
        "collected temporary threads",
        Class::D,
        "gone after collection; backups expire in 30 days",
    ),
];

/// What a ledger record does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Delete,
    Collect,
}

impl Action {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Collect => "collect",
        }
    }
}

/// A target row: `entity`, `field` and `value`. No deleted text, file name or credential.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub entity: String,
    pub field: String,
    pub value: String,
}

/// One deletion or collection record (plan 23 §7.4 rules 4–5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub schema: u32,
    pub home: String,
    pub epoch: u64,
    pub seq: u64,
    pub prev: String,
    pub intent_id: String,
    pub targets: Vec<Target>,
    pub action: Action,
    pub recorded_ms: i64,
    pub key_id: String,
}

impl Record {
    /// The record digest: SHA-256 over every field, length-prefixed.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut d = Sha256::new();
        let mut put = |text: &str| {
            d.update((text.len() as u64).to_be_bytes());
            d.update(text.as_bytes());
        };
        put(&self.schema.to_string());
        put(&self.home);
        put(&self.epoch.to_string());
        put(&self.seq.to_string());
        put(&self.prev);
        put(&self.intent_id);
        for t in &self.targets {
            put(&t.entity);
            put(&t.field);
            put(&t.value);
        }
        put(self.action.as_str());
        put(&self.recorded_ms.to_string());
        put(&self.key_id);
        moqui_lib::codec::hex_encode(&d.finalize())
    }
}

/// The genesis `prev` of a ledger.
pub const GENESIS: &str = "genesis";

/// The ledger head the independent authority signs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub home: String,
    pub seq: u64,
    pub digest: String,
    pub signature: Vec<u8>,
}

fn head_message(home: &str, seq: u64, digest: &str) -> Vec<u8> {
    format!("moqui-deletion-head\n{home}\n{seq}\n{digest}").into_bytes()
}

impl Head {
    /// Sign the head of `records` (the last record, or the genesis head).
    #[must_use]
    pub fn sign(home: &str, records: &[Record], key: &SigningKey) -> Self {
        let (seq, digest) = records.last().map_or((0, GENESIS.to_owned()), |r| (r.seq, r.digest()));
        let signature = key.sign(&head_message(home, seq, &digest)).to_bytes().to_vec();
        Self {
            home: home.to_owned(),
            seq,
            digest,
            signature,
        }
    }

    fn verify(&self, key: &VerifyingKey) -> bool {
        ed25519_dalek::Signature::from_slice(&self.signature).is_ok_and(|sig| {
            key.verify(&head_message(&self.home, self.seq, &self.digest), &sig)
                .is_ok()
        })
    }
}

/// Why the ledger does not verify. Each keeps cutover blocked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainFault {
    BadHeadSignature,
    /// A record of another home.
    WrongHome(u64),
    /// A sequence number is missing.
    Missing(u64),
    /// A record's `prev` is not the digest of the record before it.
    Fork(u64),
    /// The last record is not the signed head.
    HeadMismatch,
    /// Two records share one intent id with different content.
    IntentConflict(String),
}

/// Verify a continuous chain through the signed head. Records may arrive in any order and with duplicates; a
/// duplicate of an intent with the same content counts once. Returns the records in sequence order.
///
/// # Errors
///
/// The first fault.
pub fn verify_chain(records: &[Record], head: &Head, key: &VerifyingKey) -> Result<Vec<Record>, ChainFault> {
    if !head.verify(key) {
        return Err(ChainFault::BadHeadSignature);
    }
    let mut by_intent: std::collections::BTreeMap<&str, &Record> = std::collections::BTreeMap::new();
    for r in records {
        if r.home != head.home {
            return Err(ChainFault::WrongHome(r.seq));
        }
        match by_intent.get(r.intent_id.as_str()) {
            Some(seen) if *seen != r => return Err(ChainFault::IntentConflict(r.intent_id.clone())),
            Some(_) => {}
            None => {
                by_intent.insert(&r.intent_id, r);
            }
        }
    }
    let mut chain: Vec<Record> = by_intent.into_values().cloned().collect();
    chain.sort_by_key(|r| r.seq);
    let mut prev = GENESIS.to_owned();
    for (i, r) in chain.iter().enumerate() {
        let want = i as u64 + 1;
        if r.seq != want {
            return Err(ChainFault::Missing(want));
        }
        if r.prev != prev {
            return Err(ChainFault::Fork(r.seq));
        }
        prev = r.digest();
    }
    let last = chain.last().map_or(0, |r| r.seq);
    if last < head.seq {
        return Err(ChainFault::Missing(last + 1));
    }
    if last != head.seq || !moqui_lib::codec::constant_time_eq(prev.as_bytes(), head.digest.as_bytes()) {
        return Err(ChainFault::HeadMismatch);
    }
    Ok(chain)
}

/// Append a record to `chain` (a test and fixture helper for the ledger writer).
#[must_use]
pub fn next_record(
    chain: &[Record],
    home: &str,
    intent_id: &str,
    targets: Vec<Target>,
    action: Action,
    recorded_ms: i64,
) -> Record {
    Record {
        schema: 1,
        home: home.to_owned(),
        epoch: 1,
        seq: chain.last().map_or(0, |r| r.seq) + 1,
        prev: chain.last().map_or(GENESIS.to_owned(), Record::digest),
        intent_id: intent_id.to_owned(),
        targets,
        action,
        recorded_ms,
        key_id: "ledger-1".to_owned(),
    }
}

/// A signed installation activation from the management authority (plan 23 §7.4 rule 15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    pub installation: String,
    pub project_epoch: u64,
    pub challenge: String,
    pub issued_ms: i64,
    pub signature: Vec<u8>,
}

fn activation_message(installation: &str, epoch: u64, challenge: &str, issued_ms: i64) -> Vec<u8> {
    format!("moqui-activation\n{installation}\n{epoch}\n{challenge}\n{issued_ms}").into_bytes()
}

impl Activation {
    #[must_use]
    pub fn sign(installation: &str, project_epoch: u64, challenge: &str, issued_ms: i64, key: &SigningKey) -> Self {
        let signature = key
            .sign(&activation_message(installation, project_epoch, challenge, issued_ms))
            .to_bytes()
            .to_vec();
        Self {
            installation: installation.to_owned(),
            project_epoch,
            challenge: challenge.to_owned(),
            issued_ms,
            signature,
        }
    }
}

/// How long an activation is valid after issue: 10 minutes.
pub const ACTIVATION_TTL_MS: i64 = 600_000;

/// What the restored installation must match.
#[derive(Debug, Clone)]
pub struct Expect<'a> {
    pub installation: &'a str,
    pub project_epoch: u64,
    /// The live enrollment challenge the restore issued.
    pub challenge: &'a str,
    pub authority: &'a VerifyingKey,
}

/// Why an activation was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationFault {
    BadSignature,
    WrongInstallation,
    /// An activation of an older project epoch: a replay.
    StaleEpoch,
    /// Not the live challenge: a replay.
    WrongChallenge,
    Expired,
}

/// Check an activation.
///
/// # Errors
///
/// The fault.
pub fn check_activation(a: &Activation, expect: &Expect<'_>, now: i64) -> Result<(), ActivationFault> {
    let message = activation_message(&a.installation, a.project_epoch, &a.challenge, a.issued_ms);
    let signed = ed25519_dalek::Signature::from_slice(&a.signature)
        .is_ok_and(|sig| expect.authority.verify(&message, &sig).is_ok());
    if !signed {
        return Err(ActivationFault::BadSignature);
    }
    if a.installation != expect.installation {
        return Err(ActivationFault::WrongInstallation);
    }
    if a.project_epoch != expect.project_epoch {
        return Err(ActivationFault::StaleEpoch);
    }
    if !moqui_lib::codec::constant_time_eq(a.challenge.as_bytes(), expect.challenge.as_bytes()) {
        return Err(ActivationFault::WrongChallenge);
    }
    if now < a.issued_ms || now - a.issued_ms > ACTIVATION_TTL_MS {
        return Err(ActivationFault::Expired);
    }
    Ok(())
}

/// The outcome of a restore check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub restore_id: String,
    /// Rows removed by deletion records the restored copy did not have applied.
    pub deleted: Vec<Target>,
    /// Spend holds now `unknown`.
    pub held: usize,
    /// Why the gate stays closed. Empty means open.
    pub closed: Vec<String>,
}

/// Entities a ledger record may name. A record that names anything else keeps the gate closed.
pub const DELETABLE: &[&str] = &[
    "moqui.agent.code.AgentArtifactVersion",
    "moqui.agent.code.AgentImprovementProposal",
    "moqui.agent.code.AgentLandingRequest",
    "moqui.agent.code.AgentBudget",
    "moqui.agent.code.AgentRestoreGate",
];

/// The ledger as the independent authority gives it: the records and its signed head.
#[derive(Debug, Clone, Copy)]
pub struct Ledger<'a> {
    pub records: &'a [Record],
    pub head: &'a Head,
    pub key: &'a VerifyingKey,
}

/// Check a restored database and set the restore gate. Steps, in order: verify the ledger through the authority head;
/// apply every recorded deletion whose target rows are present; turn open spend holds into `unknown`; check the
/// activation. Any fault keeps effects and ingress closed.
///
/// # Errors
///
/// A database error.
pub fn restore(
    facade: &EntityFacade,
    restore_point_ms: i64,
    ledger: Ledger<'_>,
    activation: Option<&Activation>,
    expect: &Expect<'_>,
    now: i64,
) -> Result<Report, Error> {
    in_tx(facade, GATE, || {
        let mut closed = Vec::new();
        let mut deleted = Vec::new();
        match verify_chain(ledger.records, ledger.head, ledger.key) {
            Err(fault) => closed.push(format!("ledger: {fault:?}")),
            Ok(chain) => {
                let mut targets = BTreeSet::new();
                for r in &chain {
                    for t in &r.targets {
                        targets.insert(t.clone());
                    }
                }
                for t in targets {
                    if !DELETABLE.contains(&t.entity.as_str()) {
                        closed.push(format!("ledger: target entity {} is not deletable", t.entity));
                        continue;
                    }
                    let rows: Vec<_> = facade
                        .find(&t.entity)?
                        .eq(&t.field, Value::string(&t.value))
                        .disable_authz()
                        .list()?
                        .iter()
                        .cloned()
                        .collect();
                    if !rows.is_empty() {
                        for row in rows {
                            row.delete(facade)?;
                        }
                        deleted.push(t);
                    }
                }
            }
        }
        let mut held = 0;
        for mut row in facade.find(RESERVATION)?.disable_authz().list()?.iter().cloned() {
            let state = text_of(&row, "status").and_then(|s| HoldState::parse(&s));
            if matches!(state, Some(HoldState::Reserved | HoldState::Dispatched)) {
                row.set("status", Value::string(HoldState::Unknown.as_str()));
                row.update(facade)?;
                held += 1;
            }
        }
        match activation {
            None => closed.push("activation: none".to_owned()),
            Some(a) => {
                if let Err(fault) = check_activation(a, expect, now) {
                    closed.push(format!("activation: {fault:?}"));
                }
            }
        }
        let mut gate = facade.make_value(GATE)?;
        gate.set_sequenced_id_primary(facade)?;
        let restore_id = text_of(&gate, "restoreId").unwrap_or_default();
        gate.set("restorePointDate", stamp(restore_point_ms));
        gate.set("checkedDate", stamp(now));
        gate.set(
            "statusId",
            Value::string(if closed.is_empty() { "open" } else { "closed" }),
        );
        gate.set("reasonText", Value::string(closed.join("\n")));
        gate.set(
            "ledgerSeq",
            Value::I64(i64::try_from(ledger.head.seq).unwrap_or(i64::MAX)),
        );
        gate.create(facade)?;
        Ok(Report {
            restore_id,
            deleted,
            held,
            closed,
        })
    })
}

/// Whether effects and ingress may open: no restore has run, or the latest restore check is open.
///
/// # Errors
///
/// A database error.
pub fn effects_open(facade: &EntityFacade) -> Result<bool, Error> {
    let latest = facade
        .find(GATE)?
        .order_by("checkedDate", true)
        .disable_authz()
        .list()?
        .iter()
        .next()
        .cloned();
    Ok(latest.is_none_or(|row| text_of(&row, "statusId").as_deref() == Some("open")))
}
