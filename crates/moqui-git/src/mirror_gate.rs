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

//! Smithy push-mirror disclosure / provenance gate (plan 04 §7.2, D5, `mirror-scoped-refused`).
//!
//! Before Smithy pushes commits or LFS objects to an outbound push mirror, every reachable object's recorded
//! provenance ACL set must be known (`Some(...)`) and a subset of the mirror destination's permitted ACL set.
//! Any unknown provenance or cross-ACL leak refuses with reason code [`MIRROR_SCOPED_REFUSED`] before bytes leave.

use std::collections::BTreeSet;

/// Canonical reason code recorded when a mirror push is blocked by provenance ACLs (D5).
pub const MIRROR_SCOPED_REFUSED: &str = "mirror-scoped-refused";

/// Recorded provenance for one commit or LFS object being evaluated for outbound push mirror.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectProvenance {
    pub object_id: String,
    pub is_lfs: bool,
    /// `None` means provenance is missing/unverifiable and must be refused fail-closed.
    pub source_acls: Option<BTreeSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorGateRefusal {
    pub reason_code: &'static str,
    pub object_id: String,
    pub is_lfs: bool,
    pub unknown_provenance: bool,
    pub disallowed_acls: BTreeSet<String>,
}

/// Check every reachable commit and LFS object against `mirror_acls`.
///
/// # Errors
/// Returns [`MirrorGateRefusal`] (`mirror-scoped-refused`) on the first object with missing provenance or an ACL
/// outside `mirror_acls`.
pub fn check_mirror_push(
    objects: &[ObjectProvenance],
    mirror_acls: &BTreeSet<String>,
) -> Result<(), MirrorGateRefusal> {
    for obj in objects {
        let Some(acls) = &obj.source_acls else {
            return Err(MirrorGateRefusal {
                reason_code: MIRROR_SCOPED_REFUSED,
                object_id: obj.object_id.clone(),
                is_lfs: obj.is_lfs,
                unknown_provenance: true,
                disallowed_acls: BTreeSet::new(),
            });
        };
        let disallowed: BTreeSet<String> = acls.difference(mirror_acls).cloned().collect();
        if !disallowed.is_empty() {
            return Err(MirrorGateRefusal {
                reason_code: MIRROR_SCOPED_REFUSED,
                object_id: obj.object_id.clone(),
                is_lfs: obj.is_lfs,
                unknown_provenance: false,
                disallowed_acls: disallowed,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn mirror_gate_allows_subset_and_refuses_unknown_or_disallowed_acls() {
        let allowed = set(&["org:public", "project:app"]);

        // Clean commit + LFS object inside mirror ACLs passes.
        let ok_objs = vec![
            ObjectProvenance {
                object_id: "c1".into(),
                is_lfs: false,
                source_acls: Some(set(&["project:app"])),
            },
            ObjectProvenance {
                object_id: "lfs-1".into(),
                is_lfs: true,
                source_acls: Some(set(&[])),
            },
        ];
        assert!(check_mirror_push(&ok_objs, &allowed).is_ok());

        // Unknown provenance fails closed with mirror-scoped-refused.
        let unknown = vec![ObjectProvenance {
            object_id: "c-legacy".into(),
            is_lfs: false,
            source_acls: None,
        }];
        let err = check_mirror_push(&unknown, &allowed).unwrap_err();
        assert_eq!(err.reason_code, MIRROR_SCOPED_REFUSED);
        assert!(err.unknown_provenance);

        // Private ACL outside mirror_acls fails closed on LFS object too.
        let cross_acl = vec![ObjectProvenance {
            object_id: "lfs-secret".into(),
            is_lfs: true,
            source_acls: Some(set(&["project:app", "project:confidential"])),
        }];
        let err = check_mirror_push(&cross_acl, &allowed).unwrap_err();
        assert_eq!(err.reason_code, MIRROR_SCOPED_REFUSED);
        assert!(err.is_lfs);
        assert_eq!(err.disallowed_acls, set(&["project:confidential"]));
    }
}
