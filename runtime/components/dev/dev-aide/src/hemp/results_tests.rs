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
        whole: true,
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
            cut: false,
            specs: vec![serde_json::from_value(spec).unwrap()],
        },
    }
}

/// `run` with what went wrong in it beside its features.
fn with_problem(mut run: KeptRun, problem: &str) -> KeptRun {
    run.specs.specs[0].problem = problem.into();
    run
}

fn step(id: &str, local: Option<SpecLast>, runs: Vec<KeptRun>) -> StepResult {
    step_of(spec(), id, local, runs)
}

fn step_of(now: SpecNow, id: &str, local: Option<SpecLast>, runs: Vec<KeptRun>) -> StepResult {
    let read = SpecRead {
        now,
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
}

/// The outcome, what is said of whose files it is about, and the reason.
fn why(result: &StepResult) -> (&str, &str, &str) {
    (&result.outcome_text, &result.note, &result.line)
}

const PACKED: &str = "packs";

#[test]
fn a_run_that_loaded_no_feature_is_the_last_word_on_each() {
    let hash = spec().hash;
    let passed = [came(PACKED, Came::Passed, ""), came("ships by air", Came::Passed, "")];
    let mut broken = local(1, &hash, &[]);
    broken.problem = "load: Unexpected token".into();
    let result = step("cship", Some(broken.clone()), vec![]);
    assert_eq!(why(&result), ("not run", "", "load: Unexpected token"));
    // an agent's, newer than a pass here on the same files
    let of_agent = |tree: &str| with_problem(kept(2, &hash, tree, &[]), "setupSpec: the server did not start");
    let result = step("cship", Some(local(1, &hash, &passed)), vec![of_agent(TREE)]);
    let not_run = ("not run", "an agent's run", "setupSpec: the server did not start");
    assert_eq!((why(&result), result.date), (not_run, ran(2, "").millis()));
    // on other files, or older, it is not the one that shows
    let result = step("cship", Some(local(1, &hash, &passed)), vec![of_agent("another tree")]);
    assert_eq!(why(&result), ("passed", "", ""));
    let result = step("cship", Some(local(3, &hash, &passed)), vec![of_agent(TREE)]);
    assert_eq!(why(&result), ("passed", "", ""));
}

#[test]
fn the_steps_of_a_spec_that_does_not_load_now_are_not_run() {
    let text = SPEC.replace("TAG", "hemp:") + "feature('more', {";
    let now = || SpecNow::of("test/Fulfil.spec.js", &text);
    assert!(now().features.is_none());
    let earlier = local(1, "another text", &[came(PACKED, Came::Passed, "")]);
    let result = step_of(now(), "cpack", Some(earlier), vec![]);
    assert_eq!(
        (why(&result), result.date),
        (("not run", "", "the spec does not load"), None)
    );
    let mut tried = local(2, &now().hash, &[]);
    tried.problem = "load: line 12: Expected `}`".into();
    let result = step_of(now(), "cpack", Some(tried), vec![]);
    assert_eq!(why(&result), ("not run", "", "load: line 12: Expected `}`"));
    assert_eq!(result.date, ran(2, "").millis());
    assert_eq!(said(&step_of(now(), "cbill", None, vec![])).0, "no feature");
}

#[test]
fn a_step_whose_setup_failed_says_why() {
    let hash = spec().hash;
    let rows = [came(PACKED, Came::Skipped, SETUP_FAILED)];
    let reason = "setupSpec: Error: no price list";
    let mut last = local(1, &hash, &rows);
    last.problem = reason.into();
    assert_eq!(why(&step("cpack", Some(last.clone()), vec![])), ("not run", "", reason));
    let run = with_problem(kept(2, &hash, TREE, &rows), reason);
    assert_eq!(
        why(&step("cpack", None, vec![run])),
        ("not run", "an agent's run", reason)
    );
    // a run of other features since: its problem is not this one's
    last.ran = ran(2, &hash);
    last.problem = "setupSpec: Error: another".into();
    assert_eq!(why(&step("cpack", Some(last), vec![])), ("not run", "", SETUP_FAILED));
}

#[test]
fn a_cleanup_that_failed_changes_no_outcome_and_is_said() {
    let hash = spec().hash;
    let rows = [
        came(PACKED, Came::Passed, ""),
        came("ships by air", Came::Failed, "Condition not satisfied: a == 1"),
        came("ships by sea", Came::Passed, ""),
    ];
    let mut last = local(1, &hash, &rows[..1]);
    last.problem = "cleanupSpec: Error: no such row".into();
    assert_eq!(why(&step("cship", Some(last.clone()), vec![])), ("not run", "", ""));
    last.features.extend(local(1, &hash, &rows[1..]).features);
    let failed = step("cship", Some(last.clone()), vec![]);
    assert_eq!(why(&failed), ("failed", "", "Condition not satisfied: a == 1"));
    last.features[1].came = came("ships by air", Came::Passed, "");
    let passed = step("cship", Some(last), vec![]);
    assert_eq!(why(&passed), ("passed", "", "cleanupSpec: Error: no such row"));
}

#[test]
fn a_run_of_one_row_says_when_and_of_which_text_it_was() {
    let hash = spec().hash;
    let (air, sea) = ("ships by air", "ships by sea");
    let of = |rows: &[(i64, &str, &str, Came)]| {
        let mut last = local(9, &hash, &[]);
        for (at, text, name, outcome) in rows {
            last.features
                .extend(local(*at, text, &[came(name, *outcome, "")]).features);
        }
        last
    };
    // both passed on an earlier text, then one failed on this one: the step says that failure's date and text
    let fresh = of(&[(1, "another text", sea, Came::Passed), (5, &hash, air, Came::Failed)]);
    let result = step("cship", Some(fresh.clone()), vec![]);
    assert_eq!((said(&result), result.date), (("failed", "", 8), ran(5, "").millis()));
    // so an agent's older pass on these files does not go before it
    let whole = kept(
        3,
        &hash,
        TREE,
        &[came(air, Came::Passed, ""), came(sea, Came::Passed, "")],
    );
    assert_eq!(said(&step("cship", Some(fresh), vec![whole])).0, "failed");
    // of two failures the one on this text, though the other is newer
    let two = of(&[(5, &hash, air, Came::Failed), (6, "another text", sea, Came::Failed)]);
    let result = step("cship", Some(two), vec![]);
    assert_eq!((said(&result), result.date), (("failed", "", 8), ran(5, "").millis()));
    // a pass of one row is not the feature's: the other's says how much is known
    let one = of(&[(1, "another text", sea, Came::Passed), (5, &hash, air, Came::Passed)]);
    let result = step("cship", Some(one), vec![]);
    assert_eq!(
        (said(&result), result.date),
        (("passed", "older than the spec", 8), ran(1, "").millis())
    );
}

#[test]
fn a_row_that_passed_is_not_the_features_pass_before_all_of_the_spec_ran() {
    let hash = spec().hash;
    let some = |outcome: Came| SpecLast {
        whole: false,
        ..local(
            1,
            &hash,
            &[came(PACKED, outcome, ""), came("ships by air", outcome, "")],
        )
    };
    assert_eq!(said(&step("cship", Some(some(Came::Passed)), vec![])).0, "not run");
    assert_eq!(said(&step("cship", Some(some(Came::Failed)), vec![])).0, "failed");
    // an agent's run of all of them is the word on it then
    let rows = [
        came("ships by air", Came::Passed, ""),
        came("ships by sea", Came::Passed, ""),
    ];
    let agents = kept(2, &hash, TREE, &rows);
    assert_eq!(said(&step("cship", Some(some(Came::Passed)), vec![agents])).0, "passed");
}

#[test]
fn an_agents_run_of_some_rows_or_one_cut_off_says_only_what_did_not_pass() {
    let hash = spec().hash;
    let passed = [
        came("ships by air", Came::Passed, ""),
        came("ships by sea", Came::Passed, ""),
    ];
    let some = |outcome: Came| {
        let mut run = kept(2, &hash, TREE, &[came("ships by air", outcome, "no")]);
        run.some = true;
        said(&step("cship", Some(local(1, &hash, &passed)), vec![run]))
            .0
            .to_string()
    };
    assert_eq!(some(Came::Failed), "failed");
    assert_eq!(some(Came::Skipped), "not run");
    assert_eq!(some(Came::Passed), "passed");
    let mut run = kept(2, &hash, TREE, &passed[..1]);
    run.some = true;
    let result = step("cship", Some(local(1, &hash, &passed)), vec![run.clone()]);
    assert_eq!(result.date, ran(1, "").millis());
    // of what it had not ended when its moqui died it says nothing
    let all = [came(PACKED, Came::Passed, ""), passed[0].clone(), passed[1].clone()];
    let result = step("cpack", Some(local(1, &hash, &all)), vec![run]);
    assert_eq!((said(&result).0, result.date), ("passed", ran(1, "").millis()));
}

#[test]
fn the_hash_of_a_tree_is_known_for_the_pages_for_a_few_seconds() {
    let known = TreesKnown::default();
    let hash = |text: &str| known.hash("my-site", || Some(text.to_string()));
    assert_eq!(hash("one").as_deref(), Some("one"));
    assert_eq!(hash("two").as_deref(), Some("one"));
    assert_eq!(known.hash("another", || None), None);
    let before = Instant::now().checked_sub(TREE_KNOWN).unwrap();
    lock(&known.0).insert("my-site".into(), (before, "one".into()));
    assert_eq!(hash("two").as_deref(), Some("two"));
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
    let mut counts = StepCounts::of(&[
        of(Outcome::Passed, About::These),
        of(Outcome::Passed, About::OlderSpec),
        of(Outcome::Failed, About::These),
        of(Outcome::None, About::These),
    ]);
    let text = "1 failed, 2 passed, 1 with no feature; 1 older than the spec";
    assert_eq!(counts.text(), text);
    // the Overview's line of the runs is not there until there is one
    assert_eq!(counts.ran_text(), "");
    let ran = StepResult {
        date: Some(1),
        ..of(Outcome::Passed, About::These)
    };
    counts.join(&StepCounts::of(&[ran]));
    assert_eq!(
        counts.ran_text(),
        "1 failed, 3 passed, 1 with no feature; 1 older than the spec"
    );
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
