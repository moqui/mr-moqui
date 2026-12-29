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

use super::*;

/// A `.git` is a repository's only as git finds one: a directory with a `HEAD`, or a worktree's `gitdir:` file. An
/// empty `.git` above a component (a stray `/tmp/.git`) is passed over, so the component's root stays its own.
#[test]
fn only_a_real_repository_is_a_git_top() {
    let base = std::env::temp_dir().join(format!("dev-aide-roots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let component = base.join("runtime/components/addon/site");
    std::fs::create_dir_all(&component).unwrap();
    std::fs::create_dir_all(base.join(".git")).unwrap();
    // what is above the scratch directory (a checkout the temp directory is in) decides, not its empty .git
    assert_eq!(git_top(&component), git_top(base.parent().unwrap()));
    assert!(!is_repository(&base));

    std::fs::create_dir_all(component.join(".git")).unwrap();
    std::fs::write(component.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(git_top(&component.join("service")), Some(component.clone()));

    let worktree = base.join("worktree");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join(".git"), "gitdir: /elsewhere/.git/worktrees/w\n").unwrap();
    assert!(is_repository(&worktree));
    std::fs::write(worktree.join(".git"), "not a pointer").unwrap();
    assert!(!is_repository(&worktree));
    let _ = std::fs::remove_dir_all(&base);
}

/// Whose AGENTS.md is followed: as an administrator set it, else when the instance found the root itself; a root added in
/// Settings and marked developed here is not; a worktree's is its main tree's, whatever its own row says.
#[test]
fn a_roots_instructions_are_followed_as_set_else_when_found_and_a_worktree_as_its_main_tree() {
    let dir = std::env::temp_dir().join(format!("trusted-{}", std::process::id()));
    let made = |id: &str| {
        std::fs::create_dir_all(dir.join(id)).unwrap();
        crate::workspace::Context::root_at(id, &dir.join(id))
    };
    let mut found = made("found");
    found.discovered = true;
    let mut set_off = made("set-off");
    set_off.discovered = true;
    set_off.instructions_trusted = Some(false);
    let mut set_on = made("set-on");
    set_on.instructions_trusted = Some(true);
    // added in Settings and marked developed here, by a user of the full tier
    let mut added = made("added");
    added.developed = true;
    let mut worktree = made("worktree");
    worktree.instructions_trusted = Some(true);
    let mut hosted = made("hosted");
    hosted.discovered = true;
    hosted.hosted_branch = Some(crate::hosted::HostedBranch {
        repository_id: "r".into(),
        branch: "main".into(),
        hosted_by: Some("someone".into()),
    });
    let followed = |root: &Root| root.trusts_instructions();
    assert!(followed(&found) && followed(&set_on));
    assert!(!followed(&set_off) && !followed(&added) && !followed(&hosted));
    let mut all = vec![found, set_off, set_on, added, worktree];
    let worktrees = Worktrees::from([(all[4].path.clone(), (all[3].path.clone(), Some("c".into()), None))]);
    as_worktrees(&mut all, worktrees);
    assert_eq!(all[4].worktree_of.as_deref(), Some("added"));
    assert!(!followed(&all[4]), "the added root's, not its own row's");
    let worktrees = Worktrees::from([(all[4].path.clone(), (all[0].path.clone(), None, None))]);
    as_worktrees(&mut all, worktrees);
    assert!(followed(&all[4]), "a worktree of the root found");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The default makes a root developed here for the full tier alone: to the extend tier it is upstream, but for a root with
/// a site component, which it writes in. A root marked in Settings is developed here for both.
#[test]
fn the_extend_tier_has_only_the_roots_marked_developed_here() {
    let dir = std::env::temp_dir();
    let made = |marked: bool, site: bool| {
        let mut root = crate::workspace::Context::root_at("r", &dir);
        (root.developed, root.developed_set, root.upstream) = (true, marked, false);
        root.components = vec![RootComponent {
            name: "app".into(),
            path: "app".into(),
            site,
        }];
        root.for_extend_tier();
        (root.developed, root.upstream)
    };
    assert_eq!(made(false, false), (false, true));
    assert_eq!(made(false, true), (false, false));
    assert_eq!(made(true, false), (true, false));
}

/// The roots the instance finds itself are those of its loaded components (their repository, or their directory in
/// none), and no root the conf or Settings adds: only the first are discovered.
#[test]
fn only_the_roots_of_the_loaded_components_are_discovered() {
    let dir = std::env::temp_dir().join(format!("discovered-{}", std::process::id()));
    crate::workspace::Context::committed(&dir.join("app"), &[("component.xml", "<component name=\"app\"/>")]);
    crate::workspace::Context::committed(&dir.join("added"), &[("AGENTS.md", "Theirs.\n")]);
    let app = std::fs::canonicalize(dir.join("app")).unwrap();
    let component = moqui_core::context::ComponentInfo {
        name: "app".into(),
        version: String::new(),
        location: app.clone(),
        depends_on: Vec::new(),
        purposes: Vec::new(),
    };
    let ec = moqui_core::context::ExecutionContextFactory::test_context_with_components(
        "",
        moqui_core::service::ServicePools::idle(),
        std::path::PathBuf::from("."),
        vec![component],
    );
    let mut settings = crate::settings::Settings::of(ec.factory(), None);
    settings.roots = vec![(dir.join("added"), "added".into())];
    let all = roots(ec.factory(), &settings, None).unwrap();
    let discovered = |path: &Path| {
        let path = std::fs::canonicalize(path).unwrap();
        all.iter().find(|root| root.path == path).map(|root| root.discovered)
    };
    assert_eq!(discovered(&app), Some(true), "{all:?}");
    assert_eq!(discovered(&dir.join("added")), Some(false), "{all:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
