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

//! The evidence of plans/archive/Data-Model-Review.md §9, steps 4 to 9, as acceptance tests (step 3's is
//! [`super::clean_import_restart`]). Each drives the drivers of crates/moqui-host/tests/fixtures/import/ (with scripts/data-model/) on disposable
//! sources and targets under target/data-model/ and target/import-rehearsal/: a fixture of synthetic Java rows in the
//! empty Java schema, each set interrupted after its first page and resumed on one target and run straight on another,
//! the two compared and seeded twice (AssignmentRestart.py, which holds each fixture's checks), and the full rehearsal
//! (Rehearsal.py). `./moq accept-all` runs them; alone:
//! `cargo test -p moqui-host --test it import_evidence:: -- --ignored --nocapture --test-threads=1`.
//!
//! They test the binary in `MOQUI_TEST_BINARY` (the one `./moq accept-all` and `./moq release-test` built), else
//! `MOQUI_IMPORT_REHEARSAL_BINARY`, else target/release/moqui; the scripts refuse one that is not of this checkout's
//! version or is older than its last Rust change (scripts/data-model/binary.py). They need python3, mr-mantle
//! in runtime/components/addon and the empty Java schema (target/data-model/java/source.dump, which JavaSchema.py makes
//! from a Java checkout at ../moqui, or `MOQUI_JAVA_CHECKOUT`); the old writers need a prior release's moqui
//! (`MOQUI_PRIOR_RELEASE_BINARY`). Without what it needs a test prints `SKIPPED:` and the reason and passes, unless
//! `MOQUI_REQUIRE_IMPORT_EVIDENCE=1` (set by `./moq release-test`), which makes it fail.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A test that cannot run here: loudly skipped, or failed when the evidence is required.
pub(super) fn skip(what: &str, why: &str) {
    if std::env::var("MOQUI_REQUIRE_IMPORT_EVIDENCE").as_deref() == Ok("1") {
        panic!("{what}: required (MOQUI_REQUIRE_IMPORT_EVIDENCE=1) but cannot run: {why}");
    }
    eprintln!("\n*** SKIPPED: {what}: {why} ***\n");
}

/// The binary under test.
pub(super) fn binary(root: &Path) -> PathBuf {
    ["MOQUI_TEST_BINARY", "MOQUI_IMPORT_REHEARSAL_BINARY"]
        .iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target/release/moqui"))
}

/// The Java checkout the empty schema is made from.
fn java_checkout(root: &Path) -> PathBuf {
    std::env::var_os("MOQUI_JAVA_CHECKOUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("../moqui"))
}

/// The repository root and the binary, or why the evidence cannot run here.
fn inputs() -> Result<(PathBuf, PathBuf), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binary = binary(&root);
    if !binary.is_file() {
        return Err(format!("no moqui at {} (MOQUI_TEST_BINARY)", binary.display()));
    }
    let python = Command::new("python3").arg("--version").output();
    if !python.is_ok_and(|out| out.status.success()) {
        return Err("no python3".into());
    }
    if !root.join("runtime/components/addon/mr-mantle/component.xml").is_file() {
        return Err("no mr-mantle in runtime/components/addon".into());
    }
    Ok((root, binary))
}

/// The empty Java schema the fixtures are written into, made once from the Java checkout.
fn java_schema(root: &Path) -> Result<(), String> {
    if root.join("target/data-model/java/source.dump").is_file() {
        return Ok(());
    }
    let java = java_checkout(root);
    if !java.join("framework/entity").is_dir() {
        return Err(format!("no Java checkout at {} (MOQUI_JAVA_CHECKOUT)", java.display()));
    }
    let status = Command::new("python3")
        .arg("scripts/data-model/JavaSchema.py")
        .arg(&java)
        .current_dir(root)
        .status()
        .map_err(|err| format!("JavaSchema.py: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("JavaSchema.py failed: {status}"))
    }
}

/// Run AssignmentRestart.py for each fixture (None for the work and asset assignments) and report every one that
/// failed, so one failure does not hide another's result.
fn fixtures(step: &str, flags: &[Option<&str>]) {
    let (root, binary) = match inputs().and_then(|(root, binary)| java_schema(&root).map(|()| (root, binary))) {
        Ok(found) => found,
        Err(why) => return skip(step, &why),
    };
    let mut failed = Vec::new();
    for flag in flags {
        let mut command = Command::new("python3");
        command
            .arg("crates/moqui-host/tests/fixtures/import/AssignmentRestart.py")
            .arg(&binary)
            .current_dir(&root);
        command.args(flag.iter());
        let name = flag.unwrap_or("assignments");
        eprintln!("{step}: {name}");
        match command.status() {
            Ok(status) if status.success() => {}
            Ok(status) => failed.push(format!("{name}: {status}")),
            Err(err) => failed.push(format!("{name}: {err}")),
        }
    }
    assert!(failed.is_empty(), "{step}: {failed:?}");
}

/// §9 step 4, identity: the dated rows convert to period ids and keep their history. A gap, a correction and a
/// scheduled return (a former case assignee and deal representative), simultaneous roles, People's wage periods at
/// Java's precision, reentry and two visits in one millisecond in marketing, campaign ownership, and historical
/// pricing (a price that follows another, a quantity tier, one customer's price in a store), each through an
/// interruption and a resume, compared with an uninterrupted target and seeded twice. The party merge of converted
/// rows is mr-mantle's (its party merge specs); old links are step 9's history.
#[test]
#[ignore = "acceptance: §9 step 4 import fixtures, two embedded clusters each (about 7 minutes)"]
fn step4_identity_periods_survive_restart() {
    fixtures(
        "step 4",
        &[
            None,
            Some("--people"),
            Some("--business-roles"),
            Some("--marketing"),
            Some("--prices"),
        ],
    );
}

/// §9 step 5, ownership: a $100 invoice with $40 applied is $60 open on each side (USD 60 in the seller's book, EUR
/// 54 in the buyer's at the historical rate), one payment applied to both sellers' invoices balances both books, a
/// mixed order splits by seller without duplicating its payment or shipment, a shared payment captured in two parts
/// moves once a capture, and the ledger postings outside settlements keep each organization's months balanced; the
/// owner of work, requests, returns, budgets and stock is resolved or held for review. Access for either, both and
/// neither seller is mr-mantle's (the invoice and payment organization specs).
#[test]
#[ignore = "acceptance: §9 step 5 import fixtures, two embedded clusters each (about 7 minutes)"]
fn step5_ownership_books_balance_after_restart() {
    fixtures(
        "step 5",
        &[
            Some("--owners"),
            Some("--invoices"),
            Some("--payments"),
            Some("--orders"),
            Some("--ledger"),
        ],
    );
}

/// §9 step 6, evidence and notes: an attached file keeps its bytes and its evidence status (verified, unverified,
/// mismatch, missing) and a party's typed slots their files, the files Java kept in its database come with their
/// versions; notes become communication events with an audience, the existing events' audience filled by the backfill
/// and reviewed where it cannot be told.
#[test]
#[ignore = "acceptance: §9 step 6 import fixtures, two embedded clusters each (about 3 minutes)"]
fn step6_evidence_and_notes_survive_restart() {
    fixtures("step 6", &[Some("--content"), Some("--notes")]);
}

/// §9 step 8, domain changes: the store settings and email templates move to the store's policies (M4) through an
/// interruption, with the source's disposition kept.
#[test]
#[ignore = "acceptance: §9 step 8 import fixture, two embedded clusters (about 2 minutes)"]
fn step8_store_policies_survive_restart() {
    fixtures("step 8", &[Some("--store-policies")]);
}

/// §9 step 9, history: the audit log of every other record follows it to its new key, a deleted record's and a
/// split order's history is kept apart, a verification code is never copied, and the sequences are raised past
/// Java's before anything else writes.
#[test]
#[ignore = "acceptance: §9 step 9 history fixture, two embedded clusters (about 2 minutes)"]
fn step9_history_follows_new_keys() {
    fixtures("step 9", &[Some("--audit")]);
}

/// §9 step 9, cutover: the full import rehearsal (`./moq import-rehearsal`) on the empty Java schema with the rows of
/// rehearsal-v1.sql, with every component: every set of the registry in its order into two clean targets (the second a
/// copy of the first's seed), one with each set interrupted after its first page and resumed, the two compared with
/// their stamps, and the report of elapsed time, peak space, restart time, outcomes per set, the reconciliation of
/// history, access and balances and every source table's disposition. The report must show every set complete on both
/// targets, the three sets with rows interrupted and resumed, the targets alike and every source table disposed of. On
/// a populated Java source the same command is the rehearsal itself (docs/tools/Database.md, The import rehearsal).
#[test]
#[ignore = "acceptance: §9 step 9 full rehearsal, two embedded clusters and a source copy (about 4 minutes)"]
fn step9_full_rehearsal_on_the_java_schema() {
    let (root, binary) = match inputs() {
        Ok(found) => found,
        Err(why) => return skip("step 9 full rehearsal", &why),
    };
    let java = java_checkout(&root);
    if !java.join("framework/entity").is_dir() {
        return skip(
            "step 9 full rehearsal",
            &format!("no Java checkout at {} (MOQUI_JAVA_CHECKOUT)", java.display()),
        );
    }
    let work = root.join(format!("target/import-rehearsal/evidence-{}", std::process::id()));
    let status = Command::new("python3")
        .arg("scripts/data-model/Rehearsal.py")
        .arg("--binary")
        .arg(&binary)
        .arg("--empty-schema")
        .arg(&java)
        .args([
            "--fixture",
            "crates/moqui-host/tests/fixtures/import/rehearsal-v1.sql",
            "--page-size",
            "1",
        ])
        .arg("--dir")
        .arg(&work)
        .current_dir(&root)
        .status()
        .expect("run the import rehearsal");
    let Ok(text) = std::fs::read_to_string(work.join("result.json")) else {
        panic!("the import rehearsal stopped before its report ({status}): its output above says why");
    };
    let result: serde_json::Value = serde_json::from_str(&text).expect("result.json");
    let mut wrong = Vec::new();
    let sets = result["sets"].as_array().expect("sets");
    assert!(sets.len() > 30, "the registry's sets: {sets:?}");
    for set in sets.iter().filter_map(|s| s.as_str()) {
        for target in ["resumed", "straight"] {
            let state = &result["runs"][target][set]["run"]["state"];
            if state != "complete" {
                wrong.push(format!("{target} {set}: {state}"));
            }
        }
    }
    for set in ["java-sequences", "java-aliases", "java-rates"] {
        let state = &result["runs"]["resumed"][set]["interrupt"]["state"];
        if state != "interrupted" {
            wrong.push(format!("{set} was not interrupted: {state}"));
        }
    }
    if let Some(missed) = result["not_interrupted"].as_array().filter(|m| !m.is_empty()) {
        wrong.push(format!("sets with more than a page that did not interrupt: {missed:?}"));
    }
    if result["comparison"]["differs"].as_array().is_none_or(|d| !d.is_empty()) {
        wrong.push(format!("the targets differ: {}", result["comparison"]["differs"]));
    }
    let dispositions = result["dispositions"].as_array().expect("dispositions");
    if dispositions.len() < 500
        || dispositions
            .iter()
            .any(|d| d["disposition"].as_str().is_none_or(str::is_empty))
    {
        wrong.push(format!("{} source tables disposed of", dispositions.len()));
    }
    for (table, set) in [
        ("sequence_value_item", "java-sequences"),
        ("uom_conversion", "java-rates"),
    ] {
        let row = dispositions
            .iter()
            .find(|d| d["table"] == table)
            .expect("a fixture table");
        if row["rows"] != 3 || row["unaccounted"] != 0 || row["covered_by"] != set {
            wrong.push(format!("{table}: {row}"));
        }
    }
    assert!(
        wrong.is_empty() && status.success(),
        "the import rehearsal ({status}, {}): {wrong:#?}",
        work.display()
    );
    let _ = std::fs::remove_dir_all(&work);
}

/// §9 step 9, old writers: a prior release's binary beside this one on one database (`./moq old-writers`,
/// scripts/data-model/compatibility.py). Needs the prior release's moqui in `MOQUI_PRIOR_RELEASE_BINARY` and its
/// source's ref in `MOQUI_PRIOR_RELEASE_REF` (v<its version> by default); before the first release there is none.
#[test]
#[ignore = "acceptance: §9 step 9 old writers, a prior release's binary and an embedded cluster"]
fn step9_old_writers_beside_the_new_release() {
    let (root, binary) = match inputs() {
        Ok(found) => found,
        Err(why) => return skip("old writers", &why),
    };
    let Some(prior) = std::env::var_os("MOQUI_PRIOR_RELEASE_BINARY") else {
        return skip(
            "old writers",
            "no MOQUI_PRIOR_RELEASE_BINARY, the prior release's moqui (none before the first release)",
        );
    };
    let reference = match std::env::var("MOQUI_PRIOR_RELEASE_REF") {
        Ok(reference) => reference,
        Err(_) => {
            let out = Command::new(&prior)
                .arg("version")
                .output()
                .expect("the prior release's version");
            let text = String::from_utf8_lossy(&out.stdout);
            let version = text
                .split_whitespace()
                .nth(1)
                .expect("moqui <version> (<package>): ...");
            format!("v{version}")
        }
    };
    let mut command = Command::new("python3");
    command
        .arg("scripts/data-model/compatibility.py")
        .arg("--old")
        .arg(&prior)
        .arg("--new")
        .arg(&binary)
        .arg("--old-ref")
        .arg(&reference)
        .current_dir(&root);
    let status = command.status().expect("run compatibility.py");
    assert!(status.success(), "the old writers failed: {status}");
}
