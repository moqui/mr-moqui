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

use super::*;

/// A folder of a run's own, with `files` made empty.
fn folder(name: &str, files: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dev-aide-specs-output-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in files {
        std::fs::write(dir.join(file), "").unwrap();
    }
    dir
}

/// A run's output as the agent reads it: the summary, each feature's result and a failure's text.
#[test]
fn the_output_gives_each_feature_and_the_failures_text() {
    let output = "\
PartyDuplicates > a contact admin marks a pair not a duplicate  PASSED (0.05s)
PartyDuplicates > a user without the right is refused  FAILED (0.01s)  mr-marble/test/PartyDuplicates.spec.js:40

FAILED PartyDuplicates > a user without the right is refused
    [assertion in then at mr-marble/test/PartyDuplicates.spec.js:40]
    Condition not satisfied:

    refused.includes(\"PERMISSION_DENIED\")
    |       |
    \"\"      false

2 features: 1 passed, 1 failed, 0 ignored, 0 skipped; 1 specs in 24.88s
";
    let answer = read_output(output);
    assert_eq!(answer["passed"], false);
    assert_eq!(
        answer["summary"],
        "2 features: 1 passed, 1 failed, 0 ignored, 0 skipped; 1 specs in 24.88s"
    );
    assert_eq!(answer["features"][0]["result"], "passed");
    assert_eq!(answer["features"][1]["result"], "failed");
    assert_eq!(
        answer["features"].as_array().unwrap().len(),
        2,
        "the FAILED block's title is not a feature line"
    );
    let detail = answer["failures"][0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("Condition not satisfied") && detail.contains("PERMISSION_DENIED"),
        "{detail}"
    );
    assert!(answer.get("tail").is_none());

    let passing =
        read_output("X > one  PASSED (0.01s)\n1 features: 1 passed, 0 failed, 0 ignored, 0 skipped; 1 specs in 2s\n");
    assert_eq!(passing["passed"], true);
    assert_eq!(
        (brief_of(&answer), brief_of(&passing)),
        ("1 failed, 1 passed".into(), "1 passed".into())
    );
    // a spec's setup or cleanup that failed is in no feature's count, and fails the run
    let cleanup = read_output(
        "X > one  PASSED (0.01s)\n1 features: 1 passed, 0 failed, 0 ignored, 0 skipped; 1 specs, 1 spec setup or cleanup failures in 2s\n",
    );
    assert_eq!(
        (cleanup["passed"].clone(), brief_of(&cleanup)),
        (json!(false), "failed, 1 passed".into())
    );
    // a run with no summary (a spec that did not load) answers the output's tail
    let broken = read_output("error: SyntaxError: unexpected token in PartyDuplicates.spec.js:12\n");
    assert_eq!(broken["passed"], false);
    assert!(broken["tail"].as_str().unwrap().contains("SyntaxError"));
}

/// The picture that a failed client spec leaves goes with the answer, and what its page said is beside the failure's text;
/// a file that is not of the run's own folder is not read. Two runs of a call are one answer.
#[test]
fn a_failures_picture_goes_with_the_answer() {
    let out = folder("out", &["failed-a-1.png", "other.png"]);
    let elsewhere = folder("elsewhere", &["failed-a-1.png"]);
    std::fs::write(
        out.join("failed-a-1.txt"),
        "URL: https://localhost/qapps/x\n\nText:\nNo orders",
    )
    .unwrap();
    let (out_at, elsewhere_at) = (out.display(), elsewhere.display());
    let output = format!(
        "FAILED Orders > a\n    [assertion in expect]\n    count == 1\n      attachment: {out_at}/failed-a-1.png\n      \
         attachment: {out_at}/failed-a-1.txt\n      attachment: {elsewhere_at}/failed-a-1.png\n\n\
         2 features: 1 passed, 1 failed, 0 ignored, 0 skipped; 1 specs in 3s\n"
    );
    let mut answer = read_output(&output);
    let mut images = Vec::new();
    attach(
        &mut answer,
        &out,
        &|name| std::fs::read(out.join(name)).ok(),
        &mut images,
    );
    assert_eq!(images.len(), 1, "{images:?}");
    let failure = &answer["failures"][0];
    assert_eq!(failure["picture"], "image 1 of this answer");
    assert!(failure["page"].as_str().unwrap().contains("No orders"), "{failure}");
    let detail = failure["detail"].as_str().unwrap();
    assert!(
        detail.contains("count == 1") && !detail.contains("attachment"),
        "{detail}"
    );
    let server = read_output("3 features: 3 passed, 0 failed, 0 ignored, 0 skipped; 1 specs in 2s\n");
    let both = merged(vec![server, answer]);
    assert_eq!(
        (both["passed"].clone(), brief_of(&both)),
        (json!(false), "1 failed, 4 passed".to_string())
    );
    for dir in [&out, &elsewhere] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A run in which no feature ran has tested nothing, so it is no pass, and the agent is told; beside one in which some ran
/// it says nothing.
#[test]
fn a_run_in_which_nothing_ran_is_no_pass() {
    let none = || read_output("\n0 features: 0 passed, 0 failed, 0 ignored, 0 skipped; 1 specs in 2s\n");
    let skipped = read_output("X > a  SKIPPED\n1 features: 0 passed, 0 failed, 0 ignored, 1 skipped; 1 specs in 2s\n");
    let passing =
        || read_output("X > a  PASSED (0.1s)\n1 features: 1 passed, 0 failed, 0 ignored, 0 skipped; 1 specs in 2s\n");
    for nothing in [none(), skipped] {
        assert_eq!(nothing["passed"], false);
        assert!(
            nothing["nothing"].as_str().unwrap().contains("nothing was tested"),
            "{nothing}"
        );
        assert_eq!(brief_of(&nothing), "nothing ran");
    }
    assert!(passing()["nothing"].is_null());
    for both in [merged(vec![none(), passing()]), merged(vec![passing(), none()])] {
        assert_eq!(
            (both["passed"].clone(), both["nothing"].is_null()),
            (json!(true), true),
            "{both}"
        );
    }
    let neither = merged(vec![none(), none()]);
    assert_eq!(
        (neither["passed"].clone(), neither["nothing"].is_string()),
        (json!(false), true)
    );
}

/// A kept run has what came of each feature: the first line of a failure, the reason of one that did not run, and what
/// went wrong in a spec beside its features.
#[test]
fn a_run_says_what_came_of_each_feature() {
    let output = "\
WARN moqui: something > else  happened
Orders > pack > ship  PASSED (0.05s)
Orders > refuse  FAILED (0.01s)  my-site/test/Orders.spec.js:40
Orders > later  IGNORED (0.00s)  not written yet (no PASSED (1.0s) here)
Wiki > (every feature)  SKIPPED (0.00s)  requires git, not built into this binary (moqui version)

Failures:

FAILED my-site/Broken setup
    [registration in setupSpec at my-site/test/Broken.spec.js:3]
    line 3: Unexpected token

FAILED Orders > refuse
    [assertion in then at my-site/test/Orders.spec.js:40]
    Condition not satisfied:

    total == 1
    |
    2

4 features: 1 passed, 1 failed, 1 ignored, 1 skipped; 3 specs, 1 spec setup or cleanup failures in 2.00s
";
    let all = printed(output);
    let one = |spec: &str| all.iter().find(|one| one.spec == spec).unwrap();
    let lines: Vec<(&str, Came, &str)> = one("Orders")
        .features
        .iter()
        .map(|feature| (feature.name.as_str(), feature.outcome, feature.line.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("pack > ship", Came::Passed, ""),
            ("refuse", Came::Failed, "Condition not satisfied: total == 1"),
            ("later", Came::Ignored, "not written yet (no PASSED (1.0s) here)"),
        ]
    );
    assert_eq!(one("Broken").problem, "setupSpec: line 3: Unexpected token");
    assert_eq!(one("Wiki").features[0].outcome, Came::Skipped);
    assert_eq!(all.len(), 3);
    // a failure whose own line was not kept, as the head of a long output
    let failures = output.split_once("Failures:").unwrap().1;
    let refused = &printed(failures)[1].features;
    assert_eq!((refused[0].name.as_str(), refused[0].outcome), ("refuse", Came::Failed));
}

/// A run that did not come to its summary says so, and the one case of a spec that did not run is why, of no feature.
#[test]
fn a_kept_run_says_when_it_was_cut_off_and_why_a_spec_did_not_run() {
    let texts = ["Orders", "Wiki"].map(|name| SpecText {
        path: format!("test/{name}.spec.js"),
        hash: String::new(),
    });
    let of = |output: &str| KeptSpecs::of("0.1.0".into(), output, &texts, &|_| true);
    let passed = "Orders > packs  PASSED (0.05s)\n";
    assert!(of(passed).cut);
    let not_built = "Wiki > (every feature)  SKIPPED (0.00s)  requires git\n";
    let whole = of(&format!(
        "{passed}{not_built}\n2 features: 1 passed, 1 skipped; 2 specs in 0.10s\n"
    ));
    assert!(!whole.cut);
    assert_eq!(
        (whole.specs[1].problem.as_str(), whole.specs[1].features.len()),
        ("requires git", 0)
    );
}

/// A kept run names each spec by its path in the component and the text that ran: one of the suite that ran, not the spec of
/// the same name in another suite, and none of another component's.
#[test]
fn a_kept_run_names_the_very_spec_that_ran() {
    let texts = ["test/client/Orders.spec.js", "test/sales/Orders.spec.js"].map(|path| SpecText {
        path: path.to_string(),
        hash: format!("hash of {path}"),
    });
    let output = "Orders > packs  PASSED (0.05s)\nOfAnother > ships  PASSED (0.05s)\n";
    let kept = KeptSpecs::of("0.1.0".into(), output, &texts, &|path| !path.contains("/client/"));
    let named: Vec<(&str, &str)> = kept
        .specs
        .iter()
        .map(|spec| (spec.spec.as_str(), spec.hash.as_str()))
        .collect();
    assert_eq!(
        named,
        [("test/sales/Orders.spec.js", "hash of test/sales/Orders.spec.js")]
    );
}
