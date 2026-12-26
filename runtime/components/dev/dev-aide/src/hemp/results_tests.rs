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
use moqui_devkit::testkit::results::{FeatureLast, Ran};

use super::*;
use crate::agent::specs::KeptSpecs;

/// `TAG` is written so that the index does not read these tags as this file's own.
const SPEC: &str = "\
// TAG my-site:scenario/Fulfil
spec({})

// TAG my-site:scenario/Fulfil#cpack
feature('packs', { expect() { true } })

// TAG my-site:scenario/Fulfil#cship, my-site:scenario/Fulfil#cpack
feature('ships by #way', { expect() { true }, where: [{ way: 'air' }, { way: 'sea' }] })

feature('bills', { expect() { true } })
";

const TREE: &str = "the tree now";

fn spec() -> SpecNow {
    SpecNow::of("test/Fulfil.spec.js", &SPEC.replace("TAG", "hemp:"))
}

fn came(name: &str, outcome: Came, line: &str) -> FeatureCame {
    FeatureCame {
        name: name.into(),
        outcome,
        line: line.into(),
    }
}

/// A run at the second `at` of the text of `hash`.
fn ran(at: i64, hash: &str) -> Ran {
    Ran {
        date: format!("2026-12-26T10:00:{at:02}Z"),
        hash: hash.into(),
        moqui: "0.1.0".into(),
    }
}

/// The same as a local one.
fn local(at: i64, hash: &str, features: &[FeatureCame]) -> SpecLast {
    let ran = ran(at, hash);
    let each = features.iter().map(|came| FeatureLast {
        came: came.clone(),
        ran: ran.clone(),
    });
    SpecLast {
        spec: "my-site/test/Fulfil.spec.js".into(),
        problem: String::new(),
        features: each.collect(),
        ran,
    }
}

/// The user's own agent's run at the second `at` of these specs, on `tree`.
fn kept(at: i64, hash: &str, tree: &str, features: &[FeatureCame]) -> KeptRun {
    let spec = serde_json::json!({"spec": "test/Fulfil.spec.js", "hash": hash, "features": features});
    KeptRun {
        ran: ran(at, hash).millis().unwrap(),
        tree: tree.into(),
        some: false,
        clean: false,
        own: true,
        specs: KeptSpecs {
            moqui: "0.1.0".into(),
            specs: vec![serde_json::from_value(spec).unwrap()],
        },
    }
}

fn step(id: &str, local: Option<SpecLast>, runs: Vec<KeptRun>) -> StepResult {
    let read = SpecRead {
        now: spec(),
        local,
        runs: Rc::new(runs),
        tree: Rc::new(|| Some(TREE.to_string())),
    };
    of_step(&format!("my-site:scenario/Fulfil#{id}"), std::iter::once(&read))
}

/// The outcome, what is said of whose files it is about, and the feature's line.
fn said(result: &StepResult) -> (&str, &str, u32) {
    (&result.outcome_text, &result.note, result.spec_line)
}

#[test]
fn a_step_has_the_result_of_the_features_below_its_tag() {
    let hash = spec().hash;
    let rows = [
        came("packs", Came::Passed, ""),
        came("ships by air", Came::Passed, ""),
        came("ships by sea", Came::Failed, "Condition not satisfied: a == 1"),
    ];
    let last = local(1, &hash, &rows);
    let shipped = step("cship", Some(last.clone()), vec![]);
    assert_eq!(said(&shipped), ("failed", "", 8));
    assert_eq!(shipped.line, "Condition not satisfied: a == 1");
    // of two features the worst; a step with no tag has no feature, and one whose feature never ran is not run
    assert_eq!(said(&step("cpack", Some(last.clone()), vec![])).0, "failed");
    assert_eq!(
        said(&step("cpack", Some(local(1, &hash, &rows[..2])), vec![])).0,
        "passed"
    );
    assert_eq!(said(&step("cbill", Some(last), vec![])).0, "no feature");
    assert_eq!(said(&step("cpack", None, vec![])).0, "not run");
    // the feature was renamed since: the earlier name's result is not its own
    let renamed = local(
        1,
        "another text",
        &[came("packs it", Came::Passed, ""), rows[1].clone()],
    );
    assert_eq!(said(&step("cpack", Some(renamed), vec![])).0, "not run");
    // the file did not load: why
    let mut broken = local(1, &hash, &[]);
    broken.problem = "setupSpec: Unexpected token".into();
    let broken = step("cship", Some(broken), vec![]);
    assert_eq!(
        (said(&broken).0, broken.line.as_str()),
        ("not run", "setupSpec: Unexpected token")
    );
}

#[test]
fn the_newest_result_about_these_files_wins_and_another_says_what_differs() {
    let hash = spec().hash;
    let passed = [came("ships by air", Came::Passed, "")];
    let failed = [came("ships by air", Came::Failed, "no")];
    let local_at = |at, hash: &str| Some(local(at, hash, &passed));
    // both about these files: the newer
    let newer = step("cship", local_at(1, &hash), vec![kept(2, &hash, TREE, &failed)]);
    assert_eq!(said(&newer), ("failed", "an agent's run", 8));
    let older = step("cship", local_at(3, &hash), vec![kept(2, &hash, TREE, &failed)]);
    assert_eq!(said(&older), ("passed", "", 8));
    // one about these files goes before a newer one that is not
    let copy = step(
        "cship",
        local_at(1, &hash),
        vec![kept(2, &hash, "another tree", &failed)],
    );
    assert_eq!(said(&copy), ("passed", "", 8));
    let stale = step(
        "cship",
        local_at(3, "another text"),
        vec![kept(2, &hash, TREE, &failed)],
    );
    assert_eq!(said(&stale), ("failed", "an agent's run", 8));
    // none is: the newest, with what differs
    let stale = step("cship", local_at(1, "another text"), vec![]);
    assert_eq!(said(&stale), ("passed", "older than the spec", 8));
    assert_eq!(stale.about, About::OlderSpec);
    let copy = step(
        "cship",
        local_at(1, "another text"),
        vec![kept(2, &hash, "another tree", &failed)],
    );
    assert_eq!(said(&copy), ("failed", "an agent's copy", 8));
    let mut clean = kept(2, &hash, TREE, &passed);
    clean.clean = true;
    assert_eq!(said(&step("cship", None, vec![clean])), ("passed", "a clean build", 8));
}

#[test]
fn another_users_agent_shows_only_what_ran_on_these_files() {
    let hash = spec().hash;
    let passed = [came("ships by air", Came::Passed, "")];
    let of_other = |tree: &str| {
        let mut run = kept(2, &hash, tree, &passed);
        run.own = false;
        step("cship", None, vec![run])
    };
    assert_eq!(said(&of_other(TREE)).0, "passed");
    assert_eq!(said(&of_other("another tree")).0, "not run");
    // a run of some features may have some rows only: it is no word on the feature
    let mut some = kept(2, &hash, TREE, &passed);
    some.some = true;
    assert_eq!(said(&step("cship", None, vec![some])).0, "not run");
}

#[test]
fn the_counts_name_the_worst_first_and_the_results_on_other_files() {
    let of = |outcome: Outcome, about: About| StepResult {
        outcome,
        about,
        ..StepResult::default()
    };
    let counts = StepCounts::of(&[
        of(Outcome::Passed, About::These),
        of(Outcome::Passed, About::OlderSpec),
        of(Outcome::Failed, About::These),
        of(Outcome::None, About::These),
    ]);
    let text = "1 failed, 2 passed, 1 with no feature; 1 older than the spec";
    assert_eq!(counts.text(), text);
    assert_eq!(StepCounts::of(&[of(Outcome::None, About::These)]).text(), "");
}

#[test]
fn a_spec_is_run_by_the_command_of_its_suite() {
    let of = |path: &str| command("my-site", path, false);
    assert_eq!(of("test/Fulfil.spec.js"), "./moq test my-site --spec Fulfil");
    assert_eq!(
        of("test/acceptance/client/Fulfil.spec.js"),
        "./moq accept my-site --spec Fulfil"
    );
    assert_eq!(
        of("test/client/Fulfil.spec.js"),
        "./moq test-client my-site --serve --spec Fulfil"
    );
}
