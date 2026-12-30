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

//! Branch rules (`moqui.resource.GitBranchRule`): protected refs of a repository, enforced by the git server before a
//! pushed ref moves and by the ref services of `org.moqui.git.GitServices` (create, delete and merge), so no
//! component can skip them. A rule names its refs by a pattern: one that starts with `refs/` is matched against the
//! full ref name, any other against a branch's name; `*` stands for any run of characters. Every rule that matches a
//! ref applies: a change is refused when any of them refuses it. Writes through `git://` (a wiki save, release notes)
//! by users with the update right pass and are logged.
//!
//! A refusal names no user group, whoever is refused: the push log keeps its text, which more people read than maintain
//! the repository, and applications pass it on. The services name the groups to who maintains it
//! (`service::hosting::tells_groups`).

use moqui_lib::object::{to_plain_string, Value};

use moqui_core::context::Error;
use moqui_core::entity::EntityFacade;

pub(crate) const GIT_BRANCH_RULE: &str = "moqui.resource.GitBranchRule";

/// One `GitBranchRule` row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BranchRule {
    pub id: String,
    pub pattern: String,
    pub allow_force_push: bool,
    pub allow_delete: bool,
    pub require_merge_request: bool,
    pub required_approvals: u32,
    pub dismiss_stale_approvals: bool,
    /// The approval of who pushed commits that no other approval covers does not count.
    pub exclude_pusher_approvals: bool,
    pub required_contexts: Vec<String>,
    /// Merge method enumIds (`GmmMerge`, ...); any when empty.
    pub allowed_methods: Vec<String>,
    /// Only members of this group push directly, when set, and merge where no rule asks for an approval
    /// ([`check_merger`]).
    pub push_group: Option<String>,
    /// Path patterns ([`glob`]) whose change needs an approval of the current head by a member of `path_group`.
    pub protected_paths: Vec<String>,
    /// Who approves a change of `protected_paths`; none: who maintains the repository (the delete right on it).
    pub path_group: Option<String>,
}

/// How a ref changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefChangeKind {
    Create,
    Update,
    Force,
    Delete,
}

impl RefChangeKind {
    pub(crate) fn parse(text: &str) -> Self {
        match text {
            "create" => Self::Create,
            "force" => Self::Force,
            "delete" => Self::Delete,
            _ => Self::Update,
        }
    }
}

fn field(row: &moqui_core::entity::EntityValue, name: &str) -> Option<String> {
    row.get(name)
        .filter(|value| !matches!(value, Value::Null))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn flag(row: &moqui_core::entity::EntityValue, name: &str) -> bool {
    field(row, name).is_some_and(|text| matches!(text.as_str(), "Y" | "y" | "true"))
}

fn list(text: Option<String>) -> Vec<String> {
    text.unwrap_or_default()
        .split([',', ' ', '\n'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

impl BranchRule {
    pub(crate) fn of(row: &moqui_core::entity::EntityValue) -> Self {
        Self {
            id: field(row, "branchRuleId").unwrap_or_default(),
            pattern: field(row, "refPattern").unwrap_or_default(),
            allow_force_push: flag(row, "allowForcePush"),
            allow_delete: flag(row, "allowDelete"),
            require_merge_request: flag(row, "requireMergeRequest"),
            required_approvals: field(row, "requiredApprovals")
                .and_then(|text| text.split('.').next().and_then(|whole| whole.parse().ok()))
                .unwrap_or(0),
            dismiss_stale_approvals: flag(row, "dismissStaleApprovals"),
            exclude_pusher_approvals: flag(row, "excludePusherApprovals"),
            required_contexts: list(field(row, "requiredStatusContexts")),
            allowed_methods: list(field(row, "allowedMergeMethods")),
            push_group: field(row, "pushUserGroupId"),
            protected_paths: field(row, "protectedPaths")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect(),
            path_group: field(row, "pathApproverGroupId"),
        }
    }

    /// Whether this rule names `ref_name` (a full ref name).
    pub(crate) fn matches(&self, ref_name: &str) -> bool {
        if self.pattern.starts_with("refs/") {
            return glob(&self.pattern, ref_name);
        }
        ref_name
            .strip_prefix("refs/heads/")
            .is_some_and(|branch| glob(&self.pattern, branch))
    }
}

/// `*` matches any run of characters (`/` too); everything else itself.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.as_bytes(), text.as_bytes());
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|byte| *byte == b'*')
}

/// The rules of a repository that name `ref_name`.
pub(crate) fn rules_for(entity: &EntityFacade, repository_id: &str, ref_name: &str) -> Result<Vec<BranchRule>, Error> {
    let _rows = super::rows_guard();
    Ok(entity
        .find(GIT_BRANCH_RULE)?
        .eq("repositoryId", Value::string(repository_id))
        .list()?
        .iter()
        .map(BranchRule::of)
        .filter(|rule| rule.matches(ref_name))
        .collect())
}

/// Whether the current user may push this change of a protected ref directly (not through a merge request), by
/// `rules`; why not. Who may not push to a branch does not delete it either, where the rule allows deletes; that a branch
/// changes through a merge request says nothing of its deletion. `in_group` says whether the user is in a group.
pub(crate) fn check_direct(
    rules: &[BranchRule],
    ref_name: &str,
    change: RefChangeKind,
    in_group: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let short = super::browse::short_name(ref_name);
    if change == RefChangeKind::Delete {
        check_delete(rules, ref_name)?;
    }
    for rule in rules {
        match change {
            RefChangeKind::Force if !rule.allow_force_push => {
                return Err(format!("protected branch: {short} may not be force-pushed"));
            }
            RefChangeKind::Delete => {
                if rule.push_group.as_deref().is_some_and(|group| !in_group(group)) {
                    return Err(format!(
                        "protected branch: only members of the group the branch rule names may delete {short}"
                    ));
                }
            }
            _ => match &rule.push_group {
                Some(group) if !in_group(group) => {
                    return Err(if rule.require_merge_request {
                        format!("protected branch: {short} changes through a merge request")
                    } else {
                        format!("protected branch: only members of the group the branch rule names may push to {short}")
                    });
                }
                Some(_) => {}
                None if rule.require_merge_request => {
                    return Err(format!("protected branch: {short} changes through a merge request"));
                }
                None => {}
            },
        }
    }
    Ok(())
}

/// Whether `rules` allow the deletion of the ref at all; why not. Who may delete it is [`check_direct`]'s.
pub(crate) fn check_delete(rules: &[BranchRule], ref_name: &str) -> Result<(), String> {
    if rules.iter().all(|rule| rule.allow_delete) {
        return Ok(());
    }
    let short = super::browse::short_name(ref_name);
    Err(format!("protected branch: {short} may not be deleted"))
}

/// What a merge request changes and who approved which head, for the protected paths of its rules.
pub(crate) struct PathReview<'a> {
    /// The files the merge request changes from its merge base to its head.
    pub changed_paths: &'a [String],
    /// The head that would merge.
    pub head: &'a str,
    /// The counted approvals: each approver and the commit the approval was given on.
    pub approvals: &'a [(String, String)],
    /// Whether a user is in a group.
    pub in_group: &'a dyn Fn(&str, &str) -> bool,
    /// Of the approvers, those who maintain the repository: they approve for a rule that names no group.
    pub maintainers: &'a [String],
}

#[cfg(test)]
impl PathReview<'_> {
    /// No path changed and no approval: for a target whose rules protect no path.
    pub(crate) const NONE: PathReview<'static> = PathReview {
        changed_paths: &[],
        head: "",
        approvals: &[],
        in_group: &no_group,
        maintainers: &[],
    };
}

#[cfg(test)]
fn no_group(_: &str, _: &str) -> bool {
    false
}

/// The changed `paths` for [`check_paths`] when they are all there are. A comparison that was `cut` lists only some of
/// them, so what it leaves out is not known to be free: such a merge request does not merge where a path is protected.
pub(crate) fn every_path(paths: Vec<String>, cut: bool, target: &str) -> Result<Vec<String>, String> {
    if cut {
        return Err(format!(
            "GitProtectedPath: too many files changed to compare them all with the protected paths of {target}"
        ));
    }
    Ok(paths)
}

/// The changed paths a rule protects, in the order given.
pub(crate) fn protected_changes<'a>(rule: &BranchRule, changed: &'a [String]) -> Vec<&'a str> {
    changed
        .iter()
        .filter(|path| rule.protected_paths.iter().any(|pattern| glob(pattern, path)))
        .map(String::as_str)
        .collect()
}

/// Protected paths that wait for an approval, and the group that gives it, when the rule names one.
pub(crate) struct Locked<'a> {
    pub paths: Vec<&'a str>,
    pub group: Option<&'a str>,
}

/// Whether one of `rules` leaves the approval of its protected paths to who maintains the repository: it names no
/// approver group.
pub(crate) fn maintainers_approve(rules: &[BranchRule]) -> bool {
    rules
        .iter()
        .any(|rule| !rule.protected_paths.is_empty() && rule.path_group.is_none())
}

/// The first rule whose protected paths `paths` changes with no approval of the current head by a member of the
/// rule's approver group, or with no group by who maintains the repository: an older head's never counts, whatever
/// `dismissStaleApprovals` says (docs/interfaces/Git-Hosting.md, "Branch rules").
pub(crate) fn locked_paths<'a>(rules: &'a [BranchRule], paths: &PathReview<'a>) -> Option<Locked<'a>> {
    for rule in rules {
        let locked = protected_changes(rule, paths.changed_paths);
        if locked.is_empty() {
            continue;
        }
        let may_approve = |user: &String| match rule.path_group.as_deref() {
            Some(group) => (paths.in_group)(user, group),
            None => paths.maintainers.contains(user),
        };
        let approved = paths
            .approvals
            .iter()
            .any(|(user, commit)| commit.eq_ignore_ascii_case(paths.head) && may_approve(user));
        if !approved {
            return Some(Locked {
                paths: locked,
                group: rule.path_group.as_deref(),
            });
        }
    }
    None
}

/// Whether the protected paths that `paths` changes are approved ([`locked_paths`]). Why not, naming the paths and not
/// the group.
pub(crate) fn check_paths(rules: &[BranchRule], paths: &PathReview) -> Result<(), String> {
    match locked_paths(rules, paths) {
        Some(locked) => Err(format!(
            "GitProtectedPath: {} needs an approval of the head from {}",
            locked.paths.join(", "),
            if locked.group.is_some() {
                "a member of the group the branch rule names"
            } else {
                "a maintainer of the repository"
            }
        )),
        None => Ok(()),
    }
}

/// What a merge request must have before it merges into a ref with `rules`: the approvals, the commit statuses by
/// context, the methods allowed, and the protected paths' approvals ([`check_paths`]). Why it may not merge yet.
pub(crate) fn check_merge(
    rules: &[BranchRule],
    method: &str,
    approvals: u32,
    successful_contexts: &[String],
    paths: &PathReview,
) -> Result<(), String> {
    check_paths(rules, paths)?;
    for rule in rules {
        if !rule.allowed_methods.is_empty() && !rule.allowed_methods.iter().any(|allowed| allowed == method) {
            return Err(format!(
                "the branch rules allow only {} here",
                rule.allowed_methods.join(", ")
            ));
        }
        if approvals < rule.required_approvals {
            return Err(format!("{} of {} approvals given", approvals, rule.required_approvals));
        }
        let missing: Vec<&str> = rule
            .required_contexts
            .iter()
            .filter(|context| !successful_contexts.contains(context))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            return Err(format!("checks not passed: {}", missing.join(", ")));
        }
    }
    Ok(())
}

/// Whether the current user may merge into a ref with `rules`, whatever the merge request has; why not. A push group
/// keeps the ref to its members, so where no rule asks for an approval, which another person gives, only they merge: any
/// other's merge would bring in what neither a member nor a reviewer passed.
pub(crate) fn check_merger(
    rules: &[BranchRule],
    ref_name: &str,
    in_group: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    if rules.iter().any(|rule| rule.required_approvals >= 1) {
        return Ok(());
    }
    let kept_out = rules
        .iter()
        .filter_map(|rule| rule.push_group.as_deref())
        .any(|group| !in_group(group));
    if kept_out {
        return Err(format!(
            "protected branch: only members of the group the branch rule names may merge into {}, as its rules ask for no approval",
            super::browse::short_name(ref_name)
        ));
    }
    Ok(())
}

/// Whether the current user is in `group`; a failure to read the memberships reads as no.
pub(crate) fn current_user_in(group: &str) -> bool {
    moqui_core::user::is_in_group(group).unwrap_or_else(|err| {
        tracing::error!(group, "cannot read the user's groups for a branch rule: {err}");
        false
    })
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
