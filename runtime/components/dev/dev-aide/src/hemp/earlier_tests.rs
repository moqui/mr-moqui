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
use std::cell::Cell;
use std::collections::HashMap;

use super::*;

/// The versions of files, the newest first, each `(commit, text)`; how many texts were read.
#[derive(Default)]
struct Past {
    files: HashMap<String, Vec<(&'static str, String)>>,
    read: Cell<usize>,
}

impl History for Past {
    fn versions(&self, file: &Place, most: usize) -> Vec<Version> {
        self.files
            .get(&file.path)
            .into_iter()
            .flatten()
            .take(most)
            .map(|(commit, _)| Version {
                commit: (*commit).to_string(),
                date: String::new(),
            })
            .collect()
    }

    fn text(&self, file: &Place, commit: &str) -> Option<String> {
        self.read.set(self.read.get() + 1);
        let versions = self.files.get(&file.path)?;
        versions
            .iter()
            .find(|(at, _)| *at == commit)
            .map(|(_, text)| text.clone())
    }
}

fn story(was: &str, id: &str, item_was: &str, action: &str) -> String {
    format!(
        "<process-story title=\"T\" was=\"{was}\"><activity id=\"{id}\" actors=\"Packer\" was=\"{item_was}\"><action>{action}</action></activity></process-story>"
    )
}

fn pin(action: &str) -> String {
    Said::new("Packer", "", action).pin()
}

fn search(past: &Past, actions: &[&str], most: usize) -> Vec<(String, String)> {
    search_from(past, None, actions, most)
}

/// The search with the story as it is on disk.
fn search_from(past: &Past, story: Option<&str>, actions: &[&str], most: usize) -> Vec<(String, String)> {
    let locate = |story: &Reference| {
        Some(Place {
            root_id: "site".into(),
            relative: format!("hemp/{}.xml", story.path),
            component: story.component.clone()?,
            path: story.path.clone(),
        })
    };
    let activity = Reference::parse("my-site:story/New#a1aaa").unwrap();
    let wanted: BTreeSet<String> = actions.iter().map(|action| pin(action)).collect();
    let story = story.map(|text| outline_of(text).unwrap());
    find(past, &locate, &activity, story.as_ref(), &wanted, most)
        .into_values()
        .map(|earlier| (earlier.said.action, earlier.version.commit))
        .collect()
}

#[test]
fn what_an_activity_said_is_the_newest_version_that_says_it() {
    let past = Past {
        files: HashMap::from([(
            "story/New".to_string(),
            vec![
                ("c4", story("", "a1aaa", "", "ships it")),
                ("c3", story("", "a1aaa", "", "packs  it.")),
                ("c2", story("", "a1aaa", "", "packs it")),
                ("c1", story("", "a1aaa", "", "wraps it")),
            ],
        )]),
        ..Past::default()
    };
    assert_eq!(
        search(&past, &["packs it"], 60),
        [("packs it".to_string(), "c3".to_string())]
    );
    assert_eq!(past.read.get(), 2, "it stops when each is found");
    // no more versions are read than the limit, and one never committed is not found
    assert_eq!(search(&past, &["wraps it"], 3), []);
    assert_eq!(past.read.get(), 5);
    assert_eq!(search(&past, &["throws it"], 60), []);
}

#[test]
fn the_search_follows_an_activity_to_the_file_and_the_id_it_had() {
    // the file was story/Old; before that its activity was in story/Whole with another id
    let past = Past {
        files: HashMap::from([
            (
                "story/New".to_string(),
                vec![("c5", story("story/Old", "a1aaa", "story/Whole#a9zzz", "ships it"))],
            ),
            (
                "story/Old".to_string(),
                vec![("c4", story("", "a1aaa", "story/Whole#a9zzz", "packs it"))],
            ),
            (
                "story/Whole".to_string(),
                vec![("c1", story("", "a9zzz", "", "wraps it"))],
            ),
        ]),
        ..Past::default()
    };
    let mut found = search(&past, &["packs it", "wraps it"], 60);
    found.sort();
    assert_eq!(
        found,
        [
            ("packs it".to_string(), "c4".to_string()),
            ("wraps it".to_string(), "c1".to_string())
        ]
    );
}

#[test]
fn a_rename_that_is_not_committed_is_followed_by_the_file_on_disk() {
    let past = Past {
        files: HashMap::from([(
            "story/Old".to_string(),
            vec![("c1", story("", "a1aaa", "", "packs it"))],
        )]),
        ..Past::default()
    };
    let now = story("story/Old", "a1aaa", "", "ships it");
    assert_eq!(
        search_from(&past, Some(&now), &["packs it"], 60),
        [("packs it".to_string(), "c1".to_string())]
    );
}

#[test]
fn versions_from_before_an_activity_came_to_the_file_are_read_last() {
    // the activity came to story/New in c9, from story/Whole; a branch without it was merged after that
    let without = |commit: &'static str| (commit, story("", "a5aaa", "", "waits"));
    let past = Past {
        files: HashMap::from([
            (
                "story/New".to_string(),
                vec![
                    ("c9", story("", "a1aaa", "story/Whole#a1aaa", "ships it")),
                    without("c8"),
                    without("c7"),
                    ("c6", story("", "a1aaa", "story/Whole#a1aaa", "sends it")),
                ],
            ),
            (
                "story/Whole".to_string(),
                vec![("c1", story("", "a1aaa", "", "packs it"))],
            ),
        ]),
        ..Past::default()
    };
    assert_eq!(
        search(&past, &["packs it"], 3),
        [("packs it".to_string(), "c1".to_string())]
    );
    assert_eq!(past.read.get(), 3);
    assert_eq!(
        search(&past, &["sends it"], 60),
        [("sends it".to_string(), "c6".to_string())]
    );
}

/// On a real repository: the versions are what each commit and each merge said, also on a branch whose merge took the
/// other side's; a merge that only took one side is not one.
#[test]
fn the_versions_of_a_file_are_those_that_say_something_of_their_own() {
    let dir = std::env::temp_dir().join(format!("dev-aide-versions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let commit = |action: &str| {
        Context::committed(&dir, &[("hemp/story/New.xml", &story("", "a1aaa", "", action))]);
    };
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    commit("packs it");
    git(&["branch", "old"]);
    git(&["checkout", "-q", "-b", "side"]);
    commit("sends it");
    git(&["checkout", "-q", "main"]);
    commit("ships it");
    git(&["merge", "-q", "-s", "ours", "-m", "Main's side", "side"]);
    // work of another file, from before the activity was reworded
    git(&["checkout", "-q", "old"]);
    Context::committed(&dir, &[("other.txt", "x")]);
    git(&["checkout", "-q", "main"]);
    git(&["merge", "-q", "-m", "Old work", "old"]);

    let (_ec, context) = Context::of_roots(vec![Context::root_at("site", &dir)]);
    let history = Git::new(&context);
    let file = Place {
        root_id: "site".into(),
        relative: "hemp/story/New.xml".into(),
        component: "my-site".into(),
        path: "story/New.xml".into(),
    };
    let versions = history.versions(&file, 60);
    let said: Vec<String> = versions
        .iter()
        .filter_map(|version| history.text(&file, &version.commit))
        .collect();
    let of = |action: &str| said.iter().filter(|text| text.contains(action)).count();
    std::fs::remove_dir_all(&dir).unwrap();
    // main's own and the merge that kept it
    assert_eq!(
        (of("ships it"), of("sends it"), of("packs it"), versions.len()),
        (2, 1, 1, 4)
    );
}
