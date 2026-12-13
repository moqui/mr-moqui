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

//! `moqui models` (plans/archive/Machine-Learning.md §2.3, §2.4) over the repository's runtime, reading only: the
//! hardware report, the catalog list (no file is hashed or fetched), and a model that is in no catalog. The store's
//! fetch and verify are moqui-ml's tests; the engine behind the local endpoint is moqui-llm's and the host's
//! `ml_engine`.

#![cfg(any(feature = "maximal", feature = "enterprise", feature = "ml"))]

use crate::moqui;

fn text(output: &std::process::Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn models_reports_the_hardware_lists_the_catalog_and_refuses_an_unknown_model() {
    let hardware = moqui(&["models", "hardware"]);
    let (out, err) = text(&hardware);
    assert!(hardware.status.success(), "{out}\n{err}");
    for line in ["System: ", "CPU: ", "Memory: ", "Built with: "] {
        assert!(out.contains(line), "{line} in {out}");
    }
    let json = moqui(&["models", "hardware", "--json"]);
    let (out, err) = text(&json);
    assert!(json.status.success(), "{err}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(
        report["cpu"]["logical_cores"].as_u64().is_some_and(|n| n > 0),
        "{report}"
    );

    let list = moqui(&["models", "list"]);
    let (out, err) = text(&list);
    assert!(list.status.success(), "{out}\n{err}");
    assert!(out.starts_with("Models in "), "{out}");
    assert!(out.contains("(ml@download ask)"), "{out}");

    let unknown = moqui(&["models", "fetch", "no-such-model"]);
    let (out, err) = text(&unknown);
    assert!(!unknown.status.success(), "{out}");
    assert!(err.contains("no catalog model no-such-model"), "{err}");
    let usage = moqui(&["models", "frobnicate"]);
    assert!(!usage.status.success());
    assert!(text(&usage).1.contains("usage: moqui models"), "{}", text(&usage).1);
}
