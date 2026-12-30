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

//! Smithy 3-step `A–C` protected-ref publication authority (plan 04 §7, D5, D99).
//!
//! Enforces the full landing publication invariant on Smithy-hosted repositories:
//! - **Step A (`validate_and_fence`):** Verify the candidate commit's Ed25519 `SSHSIG` signature against allowed
//!   signers ([`crate::signing`]), verify human approval digest, verify provenance ACLs against the destination
//!   repository's ACL set ([`crate::mirror_gate`]), and check `GitWriteFence` + `expected_base`.
//! - **Step B (`record_provenance`):** Persist `GitCommitProvenance` and `GitLfsLinkProvenance` rows BEFORE advancing
//!   the protected ref so no reader or push mirror can observe an object without provenance.
//! - **Step C (`publish_protected_ref`):** Atomically compare-and-swap the protected ref under the write fence and
//!   record an idempotent `GitPublishApplied` receipt keyed by `publish_fence`.

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::VerifyingKey;

use crate::mirror_gate::{check_mirror_push, MirrorGateRefusal, ObjectProvenance};
use crate::signing::{verify_against_allowed_signers, VerifyError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitProvenanceRow {
    pub repository_id: String,
    pub commit_id: String,
    pub landing_attempt_id: String,
    pub signer_index: usize,
    pub source_acls: BTreeSet<String>,
    pub restricted_objects_date: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LfsLinkProvenanceRow {
    pub repository_id: String,
    pub lfs_oid: String,
    pub commit_id: String,
    pub source_acls: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishReceipt {
    pub repository_id: String,
    pub target_ref: String,
    pub publish_fence: String,
    pub candidate_commit_id: String,
    pub already_applied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishRequest {
    pub repository_id: String,
    pub target_ref: String,
    pub expected_base_commit_id: String,
    pub candidate_commit_id: String,
    pub signed_commit_bytes: Vec<u8>,
    pub landing_attempt_id: String,
    pub publish_fence: String,
    pub fence_generation: u64,
    pub approval_digest: String,
    pub expected_approval_digest: String,
    pub objects: Vec<ObjectProvenance>,
    pub destination_acls: BTreeSet<String>,
    pub restricted_objects_date: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublishError {
    BadSignature(VerifyError),
    ApprovalMismatch,
    ProvenanceRefused(MirrorGateRefusal),
    StaleFence { current: u64, got: u64 },
    StaleBase { current: String, expected: String },
    Storage(String),
}

/// Storage backend for Smithy protected-ref publication (`GitWriteFence`, `GitCommitProvenance`,
/// `GitLfsLinkProvenance`, `GitPublishApplied`, and protected `GitRef`).
pub trait PublishStore {
    fn get_applied(&self, repo: &str, target_ref: &str, fence: &str) -> Result<Option<PublishReceipt>, String>;
    fn current_fence_generation(&self, repo: &str, target_ref: &str) -> Result<u64, String>;
    fn current_ref_head(&self, repo: &str, target_ref: &str) -> Result<Option<String>, String>;
    fn record_commit_provenance(&mut self, row: CommitProvenanceRow) -> Result<(), String>;
    fn record_lfs_provenance(&mut self, row: LfsLinkProvenanceRow) -> Result<(), String>;
    fn advance_ref_and_record_applied(
        &mut self,
        repo: &str,
        target_ref: &str,
        expected_base: &str,
        new_head: &str,
        fence: &str,
        fence_generation: u64,
    ) -> Result<PublishReceipt, PublishError>;
}

/// Execute the 3-step `A–C` Smithy protected-ref publication protocol.
pub fn publish_protected_ref(
    store: &mut dyn PublishStore,
    req: &PublishRequest,
    allowed_signers: &[VerifyingKey],
) -> Result<PublishReceipt, PublishError> {
    // Idempotency: if this exact publish_fence already applied, return the stored receipt without mutating anything.
    if let Some(mut existing) = store
        .get_applied(&req.repository_id, &req.target_ref, &req.publish_fence)
        .map_err(PublishError::Storage)?
    {
        existing.already_applied = true;
        return Ok(existing);
    }

    // --- Step A: validate signature, human approval, provenance ACLs, write fence, and expected base ---
    let signer_index =
        verify_against_allowed_signers(&req.signed_commit_bytes, allowed_signers).map_err(PublishError::BadSignature)?;
    if req.approval_digest.is_empty()
        || !moqui_lib::codec::constant_time_eq(req.approval_digest.as_bytes(), req.expected_approval_digest.as_bytes())
    {
        return Err(PublishError::ApprovalMismatch);
    }
    check_mirror_push(&req.objects, &req.destination_acls).map_err(PublishError::ProvenanceRefused)?;

    let cur_gen = store
        .current_fence_generation(&req.repository_id, &req.target_ref)
        .map_err(PublishError::Storage)?;
    if req.fence_generation < cur_gen {
        return Err(PublishError::StaleFence {
            current: cur_gen,
            got: req.fence_generation,
        });
    }
    let cur_head = store
        .current_ref_head(&req.repository_id, &req.target_ref)
        .map_err(PublishError::Storage)?
        .unwrap_or_default();
    if cur_head != req.expected_base_commit_id {
        return Err(PublishError::StaleBase {
            current: cur_head,
            expected: req.expected_base_commit_id.clone(),
        });
    }

    // --- Step B: persist GitCommitProvenance & GitLfsLinkProvenance BEFORE advancing ref ---
    let mut commit_acls = BTreeSet::new();
    for obj in &req.objects {
        if let Some(acls) = &obj.source_acls {
            commit_acls.extend(acls.iter().cloned());
        }
        if obj.is_lfs {
            store
                .record_lfs_provenance(LfsLinkProvenanceRow {
                    repository_id: req.repository_id.clone(),
                    lfs_oid: obj.object_id.clone(),
                    commit_id: req.candidate_commit_id.clone(),
                    source_acls: obj.source_acls.clone().unwrap_or_default(),
                })
                .map_err(PublishError::Storage)?;
        }
    }
    store
        .record_commit_provenance(CommitProvenanceRow {
            repository_id: req.repository_id.clone(),
            commit_id: req.candidate_commit_id.clone(),
            landing_attempt_id: req.landing_attempt_id.clone(),
            signer_index,
            source_acls: commit_acls,
            restricted_objects_date: req.restricted_objects_date,
        })
        .map_err(PublishError::Storage)?;

    // --- Step C: CAS protected ref + record GitPublishApplied ---
    store.advance_ref_and_record_applied(
        &req.repository_id,
        &req.target_ref,
        &req.expected_base_commit_id,
        &req.candidate_commit_id,
        &req.publish_fence,
        req.fence_generation,
    )
}

/// In-memory [`PublishStore`] for deterministic verification and tests.
#[derive(Default)]
pub struct MemoryPublishStore {
    pub refs: BTreeMap<(String, String), String>,
    pub fences: BTreeMap<(String, String), u64>,
    pub applied: BTreeMap<(String, String, String), PublishReceipt>,
    pub commit_provenance: Vec<CommitProvenanceRow>,
    pub lfs_provenance: Vec<LfsLinkProvenanceRow>,
}

impl PublishStore for MemoryPublishStore {
    fn get_applied(&self, repo: &str, target_ref: &str, fence: &str) -> Result<Option<PublishReceipt>, String> {
        Ok(self
            .applied
            .get(&(repo.to_owned(), target_ref.to_owned(), fence.to_owned()))
            .cloned())
    }

    fn current_fence_generation(&self, repo: &str, target_ref: &str) -> Result<u64, String> {
        Ok(self
            .fences
            .get(&(repo.to_owned(), target_ref.to_owned()))
            .copied()
            .unwrap_or(0))
    }

    fn current_ref_head(&self, repo: &str, target_ref: &str) -> Result<Option<String>, String> {
        Ok(self.refs.get(&(repo.to_owned(), target_ref.to_owned())).cloned())
    }

    fn record_commit_provenance(&mut self, row: CommitProvenanceRow) -> Result<(), String> {
        self.commit_provenance.push(row);
        Ok(())
    }

    fn record_lfs_provenance(&mut self, row: LfsLinkProvenanceRow) -> Result<(), String> {
        self.lfs_provenance.push(row);
        Ok(())
    }

    fn advance_ref_and_record_applied(
        &mut self,
        repo: &str,
        target_ref: &str,
        expected_base: &str,
        new_head: &str,
        fence: &str,
        fence_generation: u64,
    ) -> Result<PublishReceipt, PublishError> {
        let key = (repo.to_owned(), target_ref.to_owned());
        let cur_gen = self.fences.get(&key).copied().unwrap_or(0);
        if fence_generation < cur_gen {
            return Err(PublishError::StaleFence {
                current: cur_gen,
                got: fence_generation,
            });
        }
        let cur_head = self.refs.get(&key).cloned().unwrap_or_default();
        if cur_head != expected_base {
            return Err(PublishError::StaleBase {
                current: cur_head,
                expected: expected_base.to_owned(),
            });
        }
        self.fences.insert(key.clone(), fence_generation + 1);
        self.refs.insert(key, new_head.to_owned());
        let receipt = PublishReceipt {
            repository_id: repo.to_owned(),
            target_ref: target_ref.to_owned(),
            publish_fence: fence.to_owned(),
            candidate_commit_id: new_head.to_owned(),
            already_applied: false,
        };
        self.applied.insert(
            (repo.to_owned(), target_ref.to_owned(), fence.to_owned()),
            receipt.clone(),
        );
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror_gate::MIRROR_SCOPED_REFUSED;
    use crate::signing::{embed_commit_signature, sign_git_commit};
    use ed25519_dalek::SigningKey;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn signed_commit(sk: &SigningKey) -> Vec<u8> {
        let raw = b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
author Smithy <bot@smithy.local> 1800000000 +0000\n\
committer Smithy <bot@smithy.local> 1800000000 +0000\n\
\n\
Verified candidate\n";
        let sig = sign_git_commit(raw, sk);
        embed_commit_signature(raw, &sig)
    }

    #[test]
    fn three_step_publish_enforces_sig_provenance_fence_and_idempotency() {
        let sk = SigningKey::from_bytes(&[11u8; 32]);
        let vk = sk.verifying_key();
        let mut store = MemoryPublishStore::default();
        store
            .refs
            .insert(("acme/app".into(), "refs/heads/main".into()), "base-001".into());
        store
            .fences
            .insert(("acme/app".into(), "refs/heads/main".into()), 3);

        let base_req = PublishRequest {
            repository_id: "acme/app".into(),
            target_ref: "refs/heads/main".into(),
            expected_base_commit_id: "base-001".into(),
            candidate_commit_id: "cand-002".into(),
            signed_commit_bytes: signed_commit(&sk),
            landing_attempt_id: "la-1".into(),
            publish_fence: "pf-1".into(),
            fence_generation: 3,
            approval_digest: "sha256:approved".into(),
            expected_approval_digest: "sha256:approved".into(),
            objects: vec![
                ObjectProvenance {
                    object_id: "cand-002".into(),
                    is_lfs: false,
                    source_acls: Some(set(&["project:app"])),
                },
                ObjectProvenance {
                    object_id: "lfs-99".into(),
                    is_lfs: true,
                    source_acls: Some(set(&["project:app"])),
                },
            ],
            destination_acls: set(&["project:app", "org:eng"]),
            restricted_objects_date: None,
        };

        // 1. Disallowed ACL fails closed at Step A; nothing written.
        let mut bad_acl = base_req.clone();
        bad_acl.objects[0].source_acls = Some(set(&["project:secret"]));
        let err = publish_protected_ref(&mut store, &bad_acl, &[vk]).unwrap_err();
        assert!(matches!(err, PublishError::ProvenanceRefused(r) if r.reason_code == MIRROR_SCOPED_REFUSED));
        assert!(store.commit_provenance.is_empty());

        // 2. Stale write fence fails closed at Step A.
        let mut stale_fence = base_req.clone();
        stale_fence.fence_generation = 2;
        assert!(matches!(
            publish_protected_ref(&mut store, &stale_fence, &[vk]),
            Err(PublishError::StaleFence { current: 3, got: 2 })
        ));

        // 3. Clean request succeeds through A -> B -> C.
        let r1 = publish_protected_ref(&mut store, &base_req, &[vk]).unwrap();
        assert!(!r1.already_applied);
        assert_eq!(r1.candidate_commit_id, "cand-002");
        assert_eq!(store.commit_provenance.len(), 1);
        assert_eq!(store.lfs_provenance.len(), 1);
        assert_eq!(
            store.current_ref_head("acme/app", "refs/heads/main").unwrap().as_deref(),
            Some("cand-002")
        );

        // 4. Retry with same publish_fence is idempotent (already_applied = true, no duplicate provenance).
        let r2 = publish_protected_ref(&mut store, &base_req, &[vk]).unwrap();
        assert!(r2.already_applied);
        assert_eq!(store.commit_provenance.len(), 1);
    }
}
