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

/// A component directory of its own, with `files` (paths under it) made empty.
fn component(name: &str, files: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dev-aide-specs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for file in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    dir
}

/// Only the regression suite's specs are run: by plain name, in test/ or a folder of it, never another suite's.
#[test]
fn only_a_regression_spec_of_the_component_is_named() {
    let dir = component(
        "names",
        &[
            "test/PartyDuplicates.spec.js",
            "test/Insights/InsightsSettings.spec.js",
            "test/acceptance/PartyWalk.spec.js",
            "test/client/PartyClient.spec.js",
            "test/client/PartyDuplicates.spec.js",
            "test/client/process/PartyProcess.spec.js",
            "test/acceptance/client/PartyTour.spec.js",
            "test/agent/analysis.agent.js",
        ],
    );
    let asked = |names: &[&str]| spec_names(&names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>(), &dir);
    let found = asked(&["PartyDuplicates", "InsightsSettings.spec.js"]).unwrap();
    assert_eq!(found.server, ["PartyDuplicates", "InsightsSettings"]);
    // the client spec of that name too, and one that is a client spec only; each against a server unless all need none
    assert_eq!(
        (found.client, found.offline),
        (vec!["PartyDuplicates".to_string()], false)
    );
    std::fs::write(dir.join("test/client/PartyClient.spec.js"), "spec({ server: false })").unwrap();
    let found = asked(&["PartyClient"]).unwrap();
    assert_eq!((found.server.len(), found.client.len(), found.offline), (0, 1, true));
    for refused in [
        &["PartyWalk"][..],
        &["PartyTour"],
        &["PartyProcess"],
        &["../x"],
        &["a b"],
        &[],
    ] {
        assert!(asked(refused).is_err(), "{refused:?}");
    }
    assert!(asked(&["PartyDuplicates"; 6]).is_err(), "at most five");
    std::fs::remove_dir_all(&dir).unwrap();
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
    let out = component("out", &["failed-a-1.png", "other.png"]);
    let elsewhere = component("elsewhere", &["failed-a-1.png"]);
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
    attach(&mut answer, &out, &mut images);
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

/// A child that does not end by itself is stopped when the run is, and at the time limit.
#[test]
fn a_run_stopped_with_the_agents_run_ends_its_child() {
    let mut command = Command::new("sleep");
    command.arg("30");
    let started = Instant::now();
    let (_, ended) = run_child(command, TIMEOUT, || true, |_| ()).unwrap();
    assert_eq!(ended, Ended::Canceled);
    assert!(started.elapsed() < Duration::from_secs(5));
    let mut quick = Command::new("sh");
    quick.args(["-c", "echo out; echo err >&2; exit 3"]);
    let (output, ended) = run_child(quick, TIMEOUT, || false, |_| ()).unwrap();
    assert_eq!(ended, Ended::Exited(3));
    assert!(output.contains("out") && output.contains("err"), "{output}");
}

/// A child reads the end of its standard input when this process is gone, so that it ends too (`--with-parent`).
#[cfg(unix)]
#[test]
fn a_childs_standard_input_is_open_while_this_process_runs() {
    let mut command = Command::new("sh");
    command.args(["-c", "timeout 0.6 cat; [ $? = 124 ] && echo open"]);
    let (output, _) = run_child(command, TIMEOUT, || false, |_| ()).unwrap();
    assert!(output.contains("open"), "{output}");
    let command = command_of("example", &["A".to_string()], None, true).unwrap();
    assert!(command.get_args().any(|arg| arg == "--with-parent"));
}

/// What a child prints is seen while it runs, not only at its end: it waits for the file made when its line came.
#[cfg(unix)]
#[test]
fn a_childs_output_is_seen_while_it_runs() {
    let dir = component("live", &["test/x"]);
    let go = dir.join("go");
    let mut command = Command::new("sh");
    command.args([
        "-c",
        "echo one; echo two; while [ ! -e \"$0\" ]; do sleep 0.1; done; echo end",
    ]);
    command.arg(&go);
    let started = Instant::now();
    let mut seen = Vec::new();
    let (output, ended) = run_child(
        command,
        TIMEOUT,
        || started.elapsed() > Duration::from_secs(10),
        |line| {
            seen.push(line.to_string());
            if line == "two" {
                std::fs::write(&go, "").unwrap();
            }
        },
    )
    .unwrap();
    assert_eq!((output.as_str(), ended), ("one\ntwo\nend\n", Ended::Exited(0)));
    assert!(seen.iter().any(|line| line == "two"), "{seen:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
