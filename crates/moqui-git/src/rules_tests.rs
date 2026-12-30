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
    // SEC-GIT-225: a rule that allows deletes allows them to who may push, merge request or not
    let deletable = vec![BranchRule {
        allow_delete: true,
        ..pushers[0].clone()
    }];
    let delete = |rules: &[BranchRule], in_group: &dyn Fn(&str) -> bool| {
        check_direct(rules, "refs/heads/main", RefChangeKind::Delete, in_group)
    };
    assert!(delete(&deletable, &releaser).is_ok());
    let refused = delete(&deletable, &none).unwrap_err();
    assert!(refused.contains("only members of the group"), "{refused}");
    let anyone = vec![BranchRule {
        push_group: None,
        ..deletable[0].clone()
    }];
    assert!(delete(&anyone, &none).is_ok());
    assert!(delete(&pushers, &releaser).unwrap_err().contains("may not be deleted"));

    // a push group's members merge; others once a rule asks for an approval; anyone where there is no group
    let main = "refs/heads/main";
    assert!(check_merger(&pushers, main, &releaser).is_ok());
    let refused = check_merger(&pushers, main, &none).unwrap_err();
    assert!(
        refused.contains("only members of the group the branch rule names may merge into main"),
        "{refused}"
    );
    let reviewed = vec![BranchRule {
        required_approvals: 1,
        ..pushers[0].clone()
    }];
    assert!(check_merger(&reviewed, main, &none).is_ok());
    assert!(check_merger(&rules, main, &none).is_ok());

    let merge_rules = vec![BranchRule {
        required_approvals: 2,
        required_contexts: vec!["ci/build".into()],
        allowed_methods: vec!["GmmSquash".into()],
        ..Default::default()
    }];
    assert!(check_merge(&merge_rules, "GmmMerge", 2, &["ci/build".into()], &PathReview::NONE).is_err());
    assert!(check_merge(&merge_rules, "GmmSquash", 1, &["ci/build".into()], &PathReview::NONE).is_err());
    assert!(check_merge(&merge_rules, "GmmSquash", 2, &[], &PathReview::NONE).is_err());
    assert!(check_merge(&merge_rules, "GmmSquash", 2, &["ci/build".into()], &PathReview::NONE).is_ok());
}

fn locked_rule() -> Vec<BranchRule> {
    vec![BranchRule {
        pattern: "main".into(),
        protected_paths: vec!["test/journeys/**".into(), "ci.xml".into()],
        path_group: Some("RELEASE_OWNERS".into()),
        ..Default::default()
    }]
}

fn owner(user: &str, group: &str) -> bool {
    user == "owner" && group == "RELEASE_OWNERS"
}

#[test]
fn a_protected_path_needs_a_group_approval_of_the_current_head() {
    let rules = locked_rule();
    let changed = vec![
        "src/a.rs".to_string(),
        "test/journeys/Sales/Lead.desktop.transcript.txt".to_string(),
    ];
    let check = |approvals: &[(String, String)]| {
        check_merge(
            &rules,
            "GmmMerge",
            u32::try_from(approvals.len()).unwrap(),
            &[],
            &PathReview {
                changed_paths: &changed,
                head: "c2",
                approvals,
                in_group: &owner,
                // who maintains the repository does not approve where the rule names a group
                maintainers: &["writer".to_string()],
            },
        )
    };
    // no approval, and one of a user outside the group: refused, naming the path and that a group approves it
    let refused = check(&[]).unwrap_err();
    assert!(
        refused.starts_with("GitProtectedPath: test/journeys/Sales/Lead.desktop.transcript.txt"),
        "{refused}"
    );
    assert!(
        refused.ends_with("needs an approval of the head from a member of the group the branch rule names"),
        "{refused}"
    );
    assert!(!refused.contains("src/a.rs"), "{refused}");
    assert!(check(&[("writer".into(), "c2".into())]).is_err());
    // the owner's approval of an older head does not count, though the rule keeps stale approvals
    assert!(!rules[0].dismiss_stale_approvals);
    assert!(check(&[("owner".into(), "c1".into())])
        .unwrap_err()
        .contains("GitProtectedPath"));
    // the owner's approval of the current head merges
    assert!(check(&[("owner".into(), "c2".into())]).is_ok());
}

#[test]
fn an_unprotected_change_merges_and_with_no_group_a_maintainer_approves() {
    let rules = locked_rule();
    let changed = vec!["src/a.rs".to_string(), "test/client/A.spec.js".to_string()];
    let paths = PathReview {
        changed_paths: &changed,
        head: "c2",
        approvals: &[],
        in_group: &owner,
        maintainers: &[],
    };
    assert!(check_merge(&rules, "GmmMerge", 0, &[], &paths).is_ok());
    assert_eq!(protected_changes(&rules[0], &["ci.xml".to_string()]), vec!["ci.xml"]);
    // protected paths with no approver group: who maintains the repository approves the head, and nobody else
    let ungrouped = vec![BranchRule {
        path_group: None,
        ..rules[0].clone()
    }];
    let ci = vec!["ci.xml".to_string()];
    let check = |user: &str, commit: &str| {
        check_merge(
            &ungrouped,
            "GmmMerge",
            1,
            &[],
            &PathReview {
                changed_paths: &ci,
                head: "c2",
                approvals: &[(user.to_string(), commit.to_string())],
                in_group: &owner,
                maintainers: &["maintainer".to_string()],
            },
        )
    };
    for (user, commit) in [("owner", "c2"), ("maintainer", "c1")] {
        let refused = check(user, commit).unwrap_err();
        assert!(refused.contains("from a maintainer of the repository"), "{refused}");
    }
    assert_eq!(check("maintainer", "c2"), Ok(()));
    assert!(maintainers_approve(&ungrouped));
    assert!(!maintainers_approve(&rules));
}

#[test]
fn the_protected_paths_are_decided_on_every_changed_file_or_not_at_all() {
    let paths = vec!["src/a.rs".to_string()];
    assert_eq!(every_path(paths.clone(), false, "main"), Ok(paths.clone()));
    assert!(every_path(paths, true, "main")
        .unwrap_err()
        .starts_with("GitProtectedPath: too many files changed"));
}
