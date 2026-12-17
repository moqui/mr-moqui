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
