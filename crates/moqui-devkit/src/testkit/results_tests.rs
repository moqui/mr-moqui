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
use std::path::PathBuf;
use std::time::Duration;

use super::super::{CaseResult, Failure, Outcome, SpecFile, SpecResult};
use super::{read, Came, Keeper, SpecLast, RESULTS_DIR};

/// A runtime with the component `site` and its spec `Order`.
struct Runtime(PathBuf);

impl Runtime {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-spec-results-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("components/base")).unwrap();
        std::fs::create_dir_all(dir.join("components/addon/site/test")).unwrap();
        std::fs::write(dir.join("components/addon/site/test/Order.spec.js"), "1").unwrap();
        Self(dir)
    }

    fn site(&self) -> PathBuf {
        self.0.join("components/addon/site")
    }

    fn keep(&self, source: &str, cases: &[(&str, Outcome)], asked: Option<&str>) {
        Keeper::of(&self.0).keep(&self.site(), &spec(source), &ran(cases), asked);
    }

    fn last(&self) -> SpecLast {
        read(&self.0, "site/test/Order.spec.js").unwrap()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn spec(source: &str) -> SpecFile {
    SpecFile {
        name: "Order".into(),
        display: "site/test/Order.spec.js".into(),
        source: source.into(),
    }
}

fn failure(message: &str) -> Failure {
    Failure {
        kind: "assertion".into(),
        block: "setupSpec".into(),
        message: message.into(),
        location: None,
        stack: String::new(),
        details: Vec::new(),
        attachments: Vec::new(),
    }
}

fn ran(cases: &[(&str, Outcome)]) -> SpecResult {
    let case = |(name, outcome): &(&str, Outcome)| CaseResult {
        name: (*name).to_string(),
        outcome: outcome.clone(),
        duration: Duration::ZERO,
        output: String::new(),
    };
    SpecResult {
        name: "Order".into(),
        display: "site/test/Order.spec.js".into(),
        cases: cases.iter().map(case).collect(),
        setup_failure: None,
        cleanup_failure: None,
        duration: Duration::ZERO,
    }
}

fn came(last: &SpecLast) -> Vec<(&str, Came)> {
    let each = last.features.iter();
    each.map(|feature| (feature.came.name.as_str(), feature.came.outcome))
        .collect()
}

#[test]
fn a_run_of_some_features_leaves_the_others_with_the_spec_they_ran() {
    let runtime = Runtime::new("some");
    let failed = Outcome::Failed(failure("Condition not satisfied:\n\na == 1\n|\n2"));
    runtime.keep("one", &[("pack", Outcome::Passed), ("ship", failed)], None);
    let whole = runtime.last();
    assert_eq!(came(&whole), [("pack", Came::Passed), ("ship", Came::Failed)]);
    assert_eq!(whole.features[1].came.line, "Condition not satisfied: a == 1");
    // the spec was changed since, and one feature ran
    runtime.keep("two", &[("ship", Outcome::Passed)], Some("ship"));
    let part = runtime.last();
    assert_eq!(came(&part), [("pack", Came::Passed), ("ship", Came::Passed)]);
    assert_eq!(part.features[0], whole.features[0]);
    assert_ne!(part.features[1].ran.hash, whole.ran.hash);
    // a name that no feature has: nothing ran, nothing is written
    runtime.keep("three", &[], Some("shop"));
    assert_eq!(runtime.last(), part);
}

#[test]
fn a_row_that_is_gone_from_the_feature_that_ran_is_forgotten() {
    let runtime = Runtime::new("rows");
    let failed = || Outcome::Failed(failure("no"));
    let rows = [
        ("weighs a \"small\" box", Outcome::Passed),
        ("weighs a \"large\" box", failed()),
        ("ships", failed()),
    ];
    runtime.keep("one", &rows, None);
    // the row "large" was taken out of `where`, and the feature ran
    runtime.keep("two", &rows[..1], Some("weighs a"));
    let last = runtime.last();
    assert_eq!(came(&last), [("ships", Came::Failed), (rows[0].0, Came::Passed)]);
}

#[test]
fn all_rows_are_known_after_a_run_of_all_features_and_only_then() {
    let runtime = Runtime::new("whole");
    let row = [("weighs a \"small\" box", Outcome::Passed)];
    runtime.keep("one", &row, Some("small"));
    assert!(!runtime.last().whole);
    runtime.keep("one", &row, None);
    assert!(runtime.last().whole);
    // some of them ran since, and the others are kept
    runtime.keep("one", &row, Some("small"));
    assert!(runtime.last().whole);
    // a file that did not load ran none
    let mut broken = ran(&[]);
    broken.setup_failure = Some(failure("line 3: Unexpected token"));
    Keeper::of(&runtime.0).keep(&runtime.site(), &spec("two"), &broken, None);
    runtime.keep("one", &row, Some("small"));
    assert!(!runtime.last().whole);
}

#[test]
fn a_whole_run_forgets_a_feature_that_is_renamed_and_says_why_none_ran() {
    let runtime = Runtime::new("renamed");
    runtime.keep("one", &[("pack", Outcome::Passed)], None);
    runtime.keep("two", &[("pack the order", Outcome::Ignored("later".into()))], None);
    assert_eq!(came(&runtime.last()), [("pack the order", Came::Ignored)]);
    // a file that does not load, though one feature was asked for: no feature has a result
    let mut broken = ran(&[]);
    broken.setup_failure = Some(failure("line 3: Unexpected token"));
    Keeper::of(&runtime.0).keep(&runtime.site(), &spec("three"), &broken, Some("pack"));
    let last = runtime.last();
    assert!(last.features.is_empty());
    assert_eq!(last.problem, "setupSpec: line 3: Unexpected token");
}

#[test]
fn two_writers_of_one_spec_lose_nothing() {
    let runtime = Runtime::new("writers");
    std::thread::scope(|scope| {
        for writer in 0..2 {
            let runtime = &runtime;
            scope.spawn(move || {
                for at in 0..25 {
                    let name = format!("{writer}-{at}.");
                    runtime.keep("one", &[(&name, Outcome::Passed)], Some(&name));
                }
            });
        }
    });
    assert_eq!(runtime.last().features.len(), 50);
    let folder = runtime.0.join(RESULTS_DIR).join("site/test");
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
}

#[test]
fn only_the_runtimes_own_specs_have_a_result_and_one_that_is_gone_loses_it() {
    let runtime = Runtime::new("own");
    runtime.keep("one", &[("pack", Outcome::Passed)], None);
    let keeper = Keeper::of(&runtime.0);
    // the component of another checkout, by its path
    let other = Runtime::new("other");
    keeper.keep(&other.site(), &spec("two"), &ran(&[("pack", Outcome::Passed)]), None);
    assert_eq!(runtime.last().ran.hash, super::spec_hash(b"one"));
    keeper.sweep("site", &runtime.site());
    assert_eq!(runtime.last().features.len(), 1);
    std::fs::remove_file(runtime.site().join("test/Order.spec.js")).unwrap();
    keeper.sweep("site", &runtime.site());
    assert!(read(&runtime.0, "site/test/Order.spec.js").is_none());
    assert!(read(&runtime.0, "site/../../secret").is_none());
}

#[test]
fn a_spec_after_one_that_cannot_be_written_is_kept() {
    let runtime = Runtime::new("one-unwritten");
    let keeper = Keeper::of(&runtime.0);
    // a folder where the result of the first would be
    let place = runtime.0.join(RESULTS_DIR).join("site/test/Order.spec.js.json");
    std::fs::create_dir_all(&place).unwrap();
    let passed = ran(&[("pack", Outcome::Passed)]);
    keeper.keep(&runtime.site(), &spec("one"), &passed, None);
    let next = SpecFile {
        name: "Ship".into(),
        display: "site/test/Ship.spec.js".into(),
        source: "two".into(),
    };
    keeper.keep(&runtime.site(), &next, &passed, None);
    assert!(read(&runtime.0, "site/test/Order.spec.js").is_none());
    assert_eq!(read(&runtime.0, &next.display).unwrap().features.len(), 1);
}

#[test]
fn what_cannot_be_written_fails_nothing() {
    let runtime = Runtime::new("unwritten");
    // a file where the folder would be
    std::fs::create_dir_all(runtime.0.join("tmp")).unwrap();
    std::fs::write(runtime.0.join(RESULTS_DIR), "").unwrap();
    runtime.keep("one", &[("pack", Outcome::Passed)], None);
    assert!(read(&runtime.0, "site/test/Order.spec.js").is_none());
}
