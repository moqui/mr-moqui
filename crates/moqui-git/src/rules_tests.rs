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

//! Tests of the branch rules.

use super::*;

#[test]
fn patterns_match_branches_or_full_refs() {
    assert!(glob("main", "main"));
    assert!(!glob("main", "mainline"));
    assert!(glob("release/*", "release/1.0"));
    assert!(glob("*-stable", "2-stable"));
    assert!(glob("*", "any/thing"));
    assert!(!glob("release/*", "feature/x"));
    let rule = BranchRule {
        pattern: "main".into(),
        ..Default::default()
    };
    assert!(rule.matches("refs/heads/main"));
    assert!(!rule.matches("refs/tags/main"));
    let tags = BranchRule {
        pattern: "refs/tags/v*".into(),
        ..Default::default()
    };
    assert!(tags.matches("refs/tags/v1.0"));
}

#[test]
fn a_protected_branch_takes_changes_by_its_rule() {
    let rule = BranchRule {
        pattern: "main".into(),
        require_merge_request: true,
        ..Default::default()
    };
    let none = |_: &str| false;
    let rules = vec![rule.clone()];
    assert!(check_direct(&rules, "refs/heads/main", RefChangeKind::Update, &none)
        .unwrap_err()
        .contains("merge request"));
    assert!(check_direct(&rules, "refs/heads/main", RefChangeKind::Force, &none).is_err());
    assert!(check_direct(&rules, "refs/heads/main", RefChangeKind::Delete, &none).is_err());
    let pushers = vec![BranchRule {
        push_group: Some("RELEASERS".into()),
        ..rule
    }];
    let releaser = |group: &str| group == "RELEASERS";
    assert!(check_direct(&pushers, "refs/heads/main", RefChangeKind::Update, &releaser).is_ok());
    assert!(check_direct(&pushers, "refs/heads/main", RefChangeKind::Update, &none).is_err());
    assert!(check_direct(&[], "refs/heads/main", RefChangeKind::Force, &none).is_ok());

    let merge_rules = vec![BranchRule {
        required_approvals: 2,
        required_contexts: vec!["ci/build".into()],
        allowed_methods: vec!["GmmSquash".into()],
        ..Default::default()
    }];
    assert!(check_merge(&merge_rules, "GmmMerge", 2, &["ci/build".into()]).is_err());
    assert!(check_merge(&merge_rules, "GmmSquash", 1, &["ci/build".into()]).is_err());
    assert!(check_merge(&merge_rules, "GmmSquash", 2, &[]).is_err());
    assert!(check_merge(&merge_rules, "GmmSquash", 2, &["ci/build".into()]).is_ok());
}
