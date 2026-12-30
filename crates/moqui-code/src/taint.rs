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

//! Taint, retained source ACLs and the write slot (plan 05 §1).
//!
//! - [`Taint`]: three sticky flags. Each keeps the first evidence ID and source kind, never the source value.
//! - [`mark`]: set a flag on a conversation, run or work root. A flag never clears; the version moves only on change.
//! - [`classify`]: trusted code labels a mount. Unknown visibility is private; unknown fork provenance is untrusted.
//! - [`admit_run`]: before the first spawn, the run takes the work root's taint, the mount labels and the
//!   conversation's taint. The conversation and the work root keep the union.
//! - [`acquire_acl`]: an attempt acquires a source ACL. Private taint and the retained ACL commit in one transaction.
//! - [`reader_allowed`] and [`approval_covers`]: a reader must be on every retained ACL. An exact disclosure approval
//!   needs a principal on every retained ACL.
//! - [`claim_write_slot`] and [`check_live_mount`]: only the write-slot holder mounts the live root, under its fence.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::{Deserialize, Serialize};

use crate::support::{in_tx, int_of, json_of, json_text, text_of};

pub(crate) const CONVERSATION: &str = "moqui.agent.AgentConversation";
pub(crate) const RUN: &str = "moqui.agent.AgentRun";
pub(crate) const WORK_ROOT: &str = "moqui.agent.code.AgentWorkRoot";

/// One taint flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    PrivateRead,
    UntrustedRead,
    ExternalCommunication,
}

/// The first evidence for a flag: an ID and a source kind. The source value stays out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub id: String,
    pub kind: String,
}

impl Evidence {
    #[must_use]
    pub fn new(id: &str, kind: &str) -> Self {
        Self {
            id: id.to_owned(),
            kind: kind.to_owned(),
        }
    }
}

/// The sticky flags on `taintJson`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Taint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_read: Option<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untrusted_read: Option<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_communication: Option<Evidence>,
}

impl Taint {
    fn slot(&mut self, flag: Flag) -> &mut Option<Evidence> {
        match flag {
            Flag::PrivateRead => &mut self.private_read,
            Flag::UntrustedRead => &mut self.untrusted_read,
            Flag::ExternalCommunication => &mut self.external_communication,
        }
    }

    #[must_use]
    pub const fn has(&self, flag: Flag) -> bool {
        match flag {
            Flag::PrivateRead => self.private_read.is_some(),
            Flag::UntrustedRead => self.untrusted_read.is_some(),
            Flag::ExternalCommunication => self.external_communication.is_some(),
        }
    }

    /// Set a flag. The first evidence stays. Returns `true` when the flag is new.
    pub fn set(&mut self, flag: Flag, evidence: &Evidence) -> bool {
        let slot = self.slot(flag);
        if slot.is_some() {
            return false;
        }
        *slot = Some(evidence.clone());
        true
    }

    /// Take every flag of `other` that is not set here. Returns `true` on change.
    pub fn union(&mut self, other: &Self) -> bool {
        let mut changed = false;
        for (flag, ev) in [
            (Flag::PrivateRead, &other.private_read),
            (Flag::UntrustedRead, &other.untrusted_read),
            (Flag::ExternalCommunication, &other.external_communication),
        ] {
            if let Some(ev) = ev {
                changed |= self.set(flag, ev);
            }
        }
        changed
    }
}

/// A row that carries taint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    Conversation(&'a str),
    Run(&'a str),
    WorkRoot(&'a str),
}

impl Target<'_> {
    const fn entity(self) -> (&'static str, &'static str) {
        match self {
            Self::Conversation(_) => (CONVERSATION, "conversationId"),
            Self::Run(_) => (RUN, "agentRunId"),
            Self::WorkRoot(_) => (WORK_ROOT, "workRootId"),
        }
    }

    fn key(&self) -> &str {
        match self {
            Self::Conversation(id) | Self::Run(id) | Self::WorkRoot(id) => id,
        }
    }
}

fn row(facade: &EntityFacade, target: Target<'_>) -> Result<Option<EntityValue>, Error> {
    let (entity, pk) = target.entity();
    facade
        .find(entity)?
        .eq(pk, Value::string(target.key()))
        .for_update(true)
        .disable_authz()
        .one()
}

fn taint_of(row: &EntityValue) -> Taint {
    serde_json::from_value(json_of(row, "taintJson")).unwrap_or_default()
}

fn store(facade: &EntityFacade, row: &mut EntityValue, taint: &Taint) -> Result<(), Error> {
    let version = int_of(row, "taintVersion").unwrap_or(0) + 1;
    row.set(
        "taintJson",
        Value::string(json_text(&serde_json::to_value(taint).unwrap_or_default())),
    );
    row.set("taintVersion", Value::I64(version));
    row.update(facade)
}

/// The taint and version of a row. `None` when the row is missing.
pub fn load(facade: &EntityFacade, target: Target<'_>) -> Result<Option<(Taint, i64)>, Error> {
    in_tx(facade, target.entity().0, || {
        Ok(row(facade, target)?.map(|r| (taint_of(&r), int_of(&r, "taintVersion").unwrap_or(0))))
    })
}

/// Set a sticky flag. Returns the taint after the change, or `None` when the row is missing.
pub fn mark(
    facade: &EntityFacade,
    target: Target<'_>,
    flag: Flag,
    evidence: &Evidence,
) -> Result<Option<Taint>, Error> {
    in_tx(facade, target.entity().0, || {
        let Some(mut r) = row(facade, target)? else {
            return Ok(None);
        };
        let mut taint = taint_of(&r);
        if taint.set(flag, evidence) {
            store(facade, &mut r, &taint)?;
        }
        Ok(Some(taint))
    })
}

/// Repository visibility from the work-root admission data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Private,
    Unknown,
}

/// Fork provenance of the checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fork {
    Trusted,
    Untrusted,
    Unknown,
}

/// The labels trusted code sets for one mount.
#[must_use]
pub fn classify(visibility: Visibility, fork: Fork) -> Vec<Flag> {
    let mut out = Vec::new();
    if visibility != Visibility::Public {
        out.push(Flag::PrivateRead);
    }
    if fork != Fork::Trusted {
        out.push(Flag::UntrustedRead);
    }
    out
}

/// One run admission before its first spawn, setup included.
#[derive(Debug, Clone)]
pub struct Admission<'a> {
    pub run_id: &'a str,
    pub conversation_id: &'a str,
    pub work_root_id: &'a str,
    pub visibility: Visibility,
    pub fork: Fork,
    /// The work-root admission record; the evidence ID for mount labels.
    pub evidence_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmitRefusal {
    NoRun,
    NoWorkRoot,
    /// Another conversation holds the write slot.
    NotSlotHolder,
}

/// Admit a run on a work root. The run starts with every label before any process starts.
pub fn admit_run(facade: &EntityFacade, admission: &Admission<'_>) -> Result<Result<Taint, AdmitRefusal>, Error> {
    in_tx(facade, RUN, || {
        let Some(mut root) = row(facade, Target::WorkRoot(admission.work_root_id))? else {
            return Ok(Err(AdmitRefusal::NoWorkRoot));
        };
        let holder = text_of(&root, "writeSlotConversationId");
        if holder.as_deref().is_some_and(|h| h != admission.conversation_id) {
            return Ok(Err(AdmitRefusal::NotSlotHolder));
        }
        let Some(mut run) = row(facade, Target::Run(admission.run_id))? else {
            return Ok(Err(AdmitRefusal::NoRun));
        };
        let mut taint = taint_of(&run);
        let mut root_taint = taint_of(&root);
        let mount = Evidence::new(admission.evidence_id, "work-root-admission");
        let mut root_changed = false;
        for flag in classify(admission.visibility, admission.fork) {
            root_changed |= root_taint.set(flag, &mount);
        }
        let mut changed = taint.union(&root_taint);
        let conversation = row(facade, Target::Conversation(admission.conversation_id))?;
        if let Some(c) = &conversation {
            changed |= taint.union(&taint_of(c));
        }
        if changed {
            store(facade, &mut run, &taint)?;
        }
        if root_changed {
            store(facade, &mut root, &root_taint)?;
        }
        if let Some(mut c) = conversation {
            let mut ct = taint_of(&c);
            if ct.union(&taint) {
                store(facade, &mut c, &ct)?;
            }
        }
        Ok(Ok(taint))
    })
}

fn acls_of(row: &EntityValue) -> Vec<Vec<String>> {
    serde_json::from_value(json_of(row, "sourceAclsJson")).unwrap_or_default()
}

/// The retained source ACLs on a work root.
pub fn retained_acls(facade: &EntityFacade, work_root_id: &str) -> Result<Vec<Vec<String>>, Error> {
    in_tx(facade, WORK_ROOT, || {
        Ok(row(facade, Target::WorkRoot(work_root_id))?
            .map(|r| acls_of(&r))
            .unwrap_or_default())
    })
}

/// An attempt acquires a source ACL. Private taint and the ACL commit together, before the source is released.
/// Returns `false` when the work root is missing.
pub fn acquire_acl(
    facade: &EntityFacade,
    work_root_id: &str,
    run_id: &str,
    acl: &[&str],
    evidence: &Evidence,
) -> Result<bool, Error> {
    in_tx(facade, WORK_ROOT, || {
        let Some(mut root) = row(facade, Target::WorkRoot(work_root_id))? else {
            return Ok(false);
        };
        let mut acls = acls_of(&root);
        let mut sorted: Vec<String> = acl.iter().map(|s| (*s).to_owned()).collect();
        sorted.sort();
        sorted.dedup();
        if !acls.contains(&sorted) {
            acls.push(sorted);
            root.set(
                "sourceAclsJson",
                Value::string(json_text(&serde_json::to_value(&acls).unwrap_or_default())),
            );
        }
        let mut taint = taint_of(&root);
        taint.set(Flag::PrivateRead, evidence);
        store(facade, &mut root, &taint)?;
        if let Some(mut run) = row(facade, Target::Run(run_id))? {
            let mut rt = taint_of(&run);
            if rt.set(Flag::PrivateRead, evidence) {
                store(facade, &mut run, &rt)?;
            }
        }
        Ok(true)
    })
}

/// A reader may read retained files, terminals or previews only when it is on every retained ACL.
#[must_use]
pub fn reader_allowed(reader: &str, acls: &[Vec<String>]) -> bool {
    acls.iter().all(|acl| acl.iter().any(|r| r == reader))
}

/// An exact disclosure approval needs, for every retained ACL, an approving principal on that ACL.
#[must_use]
pub fn approval_covers(approvers: &[&str], acls: &[Vec<String>]) -> bool {
    acls.iter()
        .all(|acl| approvers.iter().any(|a| acl.iter().any(|r| r == a)))
}

/// The live-mount grant of the write-slot holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub generation: i64,
    pub fence: i64,
}

/// Move the write slot to a conversation. The generation and fence advance on every change of holder.
/// A repeat claim by the holder returns the current slot.
pub fn claim_write_slot(
    facade: &EntityFacade,
    work_root_id: &str,
    conversation_id: &str,
) -> Result<Option<Slot>, Error> {
    in_tx(facade, WORK_ROOT, || {
        let Some(mut root) = row(facade, Target::WorkRoot(work_root_id))? else {
            return Ok(None);
        };
        let generation = int_of(&root, "writeSlotGeneration").unwrap_or(0);
        let fence = int_of(&root, "writeFence").unwrap_or(0);
        if text_of(&root, "writeSlotConversationId").as_deref() == Some(conversation_id) {
            return Ok(Some(Slot { generation, fence }));
        }
        let slot = Slot {
            generation: generation + 1,
            fence: fence + 1,
        };
        root.set("writeSlotConversationId", Value::string(conversation_id));
        root.set("writeSlotGeneration", Value::I64(slot.generation));
        root.set("writeFence", Value::I64(slot.fence));
        root.update(facade)?;
        Ok(Some(slot))
    })
}

/// Only the write-slot holder, with the current fence, mounts the live work root.
pub fn check_live_mount(
    facade: &EntityFacade,
    work_root_id: &str,
    conversation_id: &str,
    fence: i64,
) -> Result<bool, Error> {
    let Some(root) = facade
        .find(WORK_ROOT)?
        .eq("workRootId", Value::string(work_root_id))
        .disable_authz()
        .one()?
    else {
        return Ok(false);
    };
    Ok(
        text_of(&root, "writeSlotConversationId").as_deref() == Some(conversation_id)
            && int_of(&root, "writeFence") == Some(fence),
    )
}
