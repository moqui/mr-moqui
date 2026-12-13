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
use crate::testutil::scratch;

const JUNIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="mr-mantle.OrderSpec" tests="3" failures="1" errors="0" skipped="1" time="1.234">
  <properties><property name="file" value="mr-mantle/test/OrderSpec.spec.js"/></properties>
  <testcase name="place &lt;order&gt;" classname="mr-mantle.OrderSpec" time="0.100"><failure message="Condition not satisfied:" type="assertion">expected 2 &amp; got 3
at line 4</failure><system-out>noise</system-out></testcase>
  <testcase name="ship" classname="mr-mantle.OrderSpec" time="0.100"><skipped message="needs mail"/></testcase>
  <testcase name="bill" classname="mr-mantle.OrderSpec" time="0.100"></testcase>
</testsuite>
"#;

const PROOFS: &str = r#"{
  "profile": "fixtures",
  "components": [{
    "component": "framework",
    "counts": {"requirements": 40, "inMatrix": 120, "withProofs": 40, "passed": 37, "partial": 1, "failed": 1, "skipped": 1, "none": 80},
    "requirements": [
      {"id": "v5.0.0-6.2.1", "topic": "Password length", "result": "passed", "proofs": []},
      {"id": "v5.0.0-3.4.1", "topic": "HSTS", "result": "failed",
       "proofs": [{"spec": "V3WebFrontend", "feature": "v5.0.0-3.4.1: HSTS is sent", "outcome": "failed", "reason": "no header"},
                  {"spec": "V3WebFrontend", "feature": "other", "outcome": "passed"}]},
      {"id": "v5.0.0-8.1.1", "topic": "Authorization", "result": "partial",
       "proofs": [{"spec": "V8Authorization", "feature": "x", "outcome": "skipped"}]}
    ]
  }],
  "specFailures": [{"component": "framework", "spec": "V9", "message": "did not start"}]
}"#;

#[test]
fn slugs_match_the_shell_s() {
    assert_eq!(
        slug("moqui test-client --serve --proofs (framework)"),
        "moqui-test-client-serve-proofs-framework"
    );
    assert_eq!(
        slug("cargo test in crates/moqui-mobile --features phone"),
        "cargo-test-in-crates-moqui-mobile-features-phone"
    );
}

#[test]
fn junit_failures_keep_their_case_message_and_text() {
    let suites = read_junit(JUNIT).unwrap();
    assert_eq!(suites.len(), 1);
    let s = &suites[0];
    assert_eq!((s.tests, s.failures, s.skipped), (3, 1, 1));
    assert_eq!(s.file, "mr-mantle/test/OrderSpec.spec.js");
    assert_eq!(
        s.failed,
        [(
            "place <order>".to_string(),
            "Condition not satisfied:\nexpected 2 & got 3\nat line 4".to_string()
        )]
    );
}

#[test]
fn cargo_logs_and_budget_lines_are_read() {
    let log = "running 3 tests\ntest a::b ... ok\ntest a::c ... FAILED\n\
               test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n\
               test result: ok. 5 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out\n";
    assert_eq!(
        cargo_counts(log),
        Some(CargoCounts {
            passed: 7,
            failed: 1,
            ignored: 2,
            failed_names: vec!["a::c".to_string()]
        })
    );
    assert_eq!(cargo_counts("nothing"), None);
    let moqui = "\nFAILED: regression specs over 15 seconds (move each to test/acceptance/ or delete it):\n  mr-boss/Big (16.2s)\n\nFeature time\n  mr-boss: 50.0s, over its budget of 40s (test/budget): cut duplicates\n  mr-mantle: 30.0s\n";
    assert_eq!(
        budget_lines(moqui),
        [
            "FAILED: regression specs over 15 seconds (move each to test/acceptance/ or delete it):",
            "  mr-boss/Big (16.2s)",
            "mr-boss: 50.0s, over its budget of 40s (test/budget): cut duplicates",
        ]
    );
}

#[test]
fn proofs_list_the_requirements_not_passed() {
    let proofs = read_proofs(PROOFS).unwrap();
    assert_eq!(proofs.len(), 1);
    let p = &proofs[0];
    assert_eq!(
        (p.in_matrix, p.with_proofs, p.passed, p.partial, p.failed),
        (120, 40, 37, 1, 1)
    );
    assert_eq!(p.problems.len(), 2);
    assert_eq!(p.problems[0].0, "v5.0.0-3.4.1");
    assert_eq!(
        p.problems[0].3,
        "V3WebFrontend > v5.0.0-3.4.1: HSTS is sent: failed (no header)"
    );
    assert_eq!(p.spec_failures, ["framework/V9: did not start"]);
}

#[test]
fn a_results_directory_becomes_the_report_with_security_first() {
    let dir = scratch("test-report");
    let logs = dir.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let proofs_step = "moqui test-client --serve --proofs (framework)";
    let mantle_step = "moqui test (apps)";
    std::fs::create_dir_all(dir.join("out").join(slug(proofs_step))).unwrap();
    std::fs::write(dir.join("out").join(slug(proofs_step)).join("proofs.json"), PROOFS).unwrap();
    std::fs::create_dir_all(dir.join("junit").join(slug(mantle_step))).unwrap();
    std::fs::write(
        dir.join("junit")
            .join(slug(mantle_step))
            .join("TEST-mr-mantle.OrderSpec.xml"),
        JUNIT,
    )
    .unwrap();
    std::fs::write(
        logs.join("01-cargo.log"),
        "test result: ok. 10 passed; 0 failed; 1 ignored; 0 measured\n",
    )
    .unwrap();
    std::fs::write(logs.join("02.log"), "x\n").unwrap();
    std::fs::write(
        logs.join("03.log"),
        "  mr-boss: 50.0s, over its budget of 40s (test/budget)\n",
    )
    .unwrap();
    std::fs::write(logs.join("04.log"), "test result: ok. 4 passed; 0 failed; 0 ignored\n").unwrap();
    std::fs::write(dir.join("mr-moqui-1.0.0.zip"), "zip").unwrap();
    let tsv = format!(
        "cargo test --workspace\tpassed\t0\t70\t{}\n{proofs_step}\tpassed\t0\t30\t{}\n{mantle_step}\tFAILED\t1\t200\t{}\n\
         cargo test -p moqui-client\tpassed\t0\t20\t{}\nscripts/check-android.sh\tskipped\t-\t0\tno Android NDK\n",
        logs.join("01-cargo.log").display(),
        logs.join("02.log").display(),
        logs.join("03.log").display(),
        logs.join("04.log").display()
    );
    std::fs::write(dir.join("suites.tsv"), tsv).unwrap();

    let (text, worst) = run(&Options {
        root: dir.clone(),
        dir: dir.clone(),
        version: "1.0.0".to_string(),
    });
    assert_eq!(worst, Status::Fail);
    let security = text.find("## Security").unwrap();
    assert!(security < text.find("## Steps").unwrap(), "security comes first");
    assert!(
        text.contains("5 steps: 1 failed, 1 not run, 3 passed. **Not ready for release.**"),
        "{text}"
    );
    assert!(
        text.contains("| framework | 120 | 40 | 37 / 1 / 1 | 1 | fixtures |"),
        "{text}"
    );
    assert!(text.contains("| framework | v5.0.0-3.4.1 | HSTS | failed |"), "{text}");
    assert!(
        text.contains("| cargo test -p moqui-client | Pass | 4 passed, 0 failed, 0 ignored |"),
        "{text}"
    );
    assert!(
        text.contains("| cargo test --workspace | Pass | 1m 10s | 10 passed, 0 failed, 1 ignored |"),
        "{text}"
    );
    assert!(
        text.contains("| moqui test (apps) | **FAIL** (exit 1) | 3m 20s | 1 specs, 3 cases: 1 failed, 1 skipped |"),
        "{text}"
    );
    assert!(
        text.contains("- **mr-mantle/test/OrderSpec.spec.js** > place <order>"),
        "{text}"
    );
    assert!(
        text.contains("moqui test (apps): mr-boss: 50.0s, over its budget of 40s (test/budget)"),
        "{text}"
    );
    assert!(text.contains("- scripts/check-android.sh: no Android NDK"), "{text}");
    let zip_sha: String = Sha256::digest(b"zip").iter().map(|b| format!("{b:02x}")).collect();
    assert!(
        text.contains(&format!("| mr-moqui-1.0.0.zip | 0.0 MB | {zip_sha} |")),
        "{text}"
    );
}
