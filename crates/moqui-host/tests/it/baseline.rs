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

//! The machine's speed for the test budgets (`moqui_lib::test_budget`, docs/Build-Test.md "The regression budget"): the
//! work integration tests spend their time on, timed alone and set against the reference machine's times in
//! `tests/baseline-reference.json` (the Linux desktop's). `./moq test-baseline` runs it, and `./moq test-framework` and
//! `test-all` run it first, before anything else loads the machine; it writes the speed file the budget checks read
//! (`MOQUI_TEST_SPEED_FILE`, else `target/test-speed.json`). With `MOQUI_TEST_BASELINE_RECORD=1` (`./moq test-baseline
//! --record`, on the reference machine) it writes this machine's times as the reference instead.
//!
//! The parts: `boot`, a test server started with its data and a sign-in (embedded Postgres, the framework's boot), after
//! one started and stopped unmeasured, so a build's first start (its one-time setup, four times as long) is not taken
//! for the machine's speed;
//! `entities`, rows created in one transaction and read back by key; `screens`, a signed-in app screen rendered.

use std::time::{Duration, Instant};

use moqui_core::transaction::TransactionAttribute;
use moqui_lib::object::Value;

/// The rows the `entities` part writes and reads (about a second on the reference machine).
const ROWS: usize = 2_000;
/// The renders of the `screens` part (about a second on the reference machine).
const RENDERS: usize = 60;
const GROUP: &str = "moqui.security.UserGroup";

fn reference_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/baseline-reference.json")
}

#[test]
#[ignore = "the machine's speed for the test budgets: ./moq test-baseline runs it alone, first"]
fn the_machines_speed_against_the_reference() {
    if !crate::common::own_process() {
        return;
    }
    drop(crate::common::start("baseline-warm"));
    let started = Instant::now();
    let gate = crate::common::start("baseline");
    let address = gate.server.address();
    let cookie = crate::common::sign_in(address, "john.doe", "moqui");
    let boot = started.elapsed();

    let started = Instant::now();
    {
        let factory = gate.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let tx = facade.transactions_for(GROUP).unwrap();
        tx.run(TransactionAttribute::ForceNew, None, || {
            for n in 0..ROWS {
                let mut row = facade.make_value(GROUP)?;
                row.set("userGroupId", Value::string(format!("BASELINE_{n}")));
                row.set("description", Value::string(format!("Baseline group {n}")));
                row.create(&facade)?;
            }
            Ok(())
        })
        .unwrap();
        for n in 0..ROWS {
            let found = facade
                .find(GROUP)
                .unwrap()
                .eq("userGroupId", Value::string(format!("BASELINE_{n}")))
                .use_cache(false)
                .one()
                .unwrap();
            assert!(found.is_some(), "row {n} read back");
        }
    }
    let entities = started.elapsed();

    let started = Instant::now();
    for _ in 0..RENDERS {
        let request = crate::common::http_request("GET", "/apps/AppList", &[("Cookie", &cookie)], "");
        let (status, _, body) = crate::common::exchange(address, &request);
        assert_eq!(status, 200, "{body}");
    }
    let screens = started.elapsed();

    let measured: [(&str, Duration); 3] = [("boot", boot), ("entities", entities), ("screens", screens)];
    let millis = |time: &Duration| serde_json::json!(time.as_millis());
    if std::env::var("MOQUI_TEST_BASELINE_RECORD").as_deref() == Ok("1") {
        let parts: serde_json::Map<String, serde_json::Value> = measured
            .iter()
            .map(|(name, time)| ((*name).to_string(), millis(time)))
            .collect();
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let reference = serde_json::json!({
            "machine": format!("{} {}, {cpus} CPUs", std::env::consts::OS, std::env::consts::ARCH),
            "ms": parts,
        });
        std::fs::write(
            reference_path(),
            serde_json::to_string_pretty(&reference).unwrap() + "\n",
        )
        .unwrap();
        eprintln!("baseline recorded as the reference: {parts:?}");
        return;
    }
    let reference: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(reference_path()).unwrap()).unwrap();
    let parts = reference["ms"].as_object().cloned().unwrap_or_default();
    let file =
        moqui_lib::test_budget::speed_file().expect("a speed file: MOQUI_TEST_SPEED_FILE or this checkout's target");
    let speed = moqui_lib::test_budget::write_speed(&file, &measured, &parts).unwrap();
    eprintln!(
        "baseline: boot {boot:?}, entities {entities:?}, screens {screens:?} against {} ({parts:?}): speed {speed:.2}, in {}",
        reference["machine"].as_str().unwrap_or("the reference"),
        file.display()
    );
}
