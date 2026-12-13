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

//! `release-test-<version>.md` from a `./moq release-test` results directory: its steps (`suites.tsv`, written by
//! `suite` in scripts/moq/test.sh), each step's log (`logs/`), JUnit files (`junit/<step>/`) and test-client output
//! (`out/<step>/`, where the security proofs write `proofs.json`), and the archives the build steps left. The security
//! proofs come first, then the summary of everything else.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use quick_xml::events::Event;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::cmd;
use crate::report::{cell, fenced, table, Status};
use crate::repos;
use crate::versions::attr;

static CARGO_RESULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored").expect("cargo result pattern")
});
static CARGO_FAILED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^test (\S+) \.\.\. FAILED$").expect("cargo failed"));

/// The directory name of a step: its name lowercased, each run of other characters one dash (`suite_slug` in
/// scripts/moq/test.sh makes the same).
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Passed,
    Failed,
    /// Not run: a tool it needs is missing, or `--skip` left it out.
    Skipped,
}

/// A step of the run, a line of suites.tsv.
#[derive(Debug, Clone)]
pub struct Step {
    pub name: String,
    pub status: StepStatus,
    pub exit: Option<i32>,
    pub seconds: u64,
    pub log: Option<PathBuf>,
    /// Why a skipped step was not run.
    pub reason: Option<String>,
}

/// suites.tsv: name, passed|FAILED|skipped, exit, seconds, the log's path (or a skipped step's reason).
pub fn read_steps(text: &str) -> Vec<Step> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 5 {
                return None;
            }
            let status = match f[1] {
                "passed" => StepStatus::Passed,
                "skipped" => StepStatus::Skipped,
                _ => StepStatus::Failed,
            };
            let last = f[4].trim().to_string();
            Some(Step {
                name: f[0].to_string(),
                status,
                exit: f[2].parse().ok(),
                seconds: f[3].parse().unwrap_or(0),
                log: (status != StepStatus::Skipped && !last.is_empty()).then(|| PathBuf::from(&last)),
                reason: (status == StepStatus::Skipped).then_some(last),
            })
        })
        .collect()
}

/// A JUnit file's suite.
#[derive(Debug, Default, Clone)]
pub struct Suite {
    pub name: String,
    /// The spec file, from its `file` property.
    pub file: String,
    pub tests: usize,
    pub failures: usize,
    pub errors: usize,
    pub skipped: usize,
    /// Each failed case: its name and the failure's message and first lines.
    pub failed: Vec<(String, String)>,
}

pub fn read_junit(text: &str) -> Result<Vec<Suite>, String> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut suites: Vec<Suite> = Vec::new();
    let mut case: Option<String> = None;
    let mut in_failure = false;
    let mut failure_text = String::new();
    let mut failure_message = String::new();
    loop {
        let event = reader.read_event().map_err(|e| format!("JUnit XML: {e}"))?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let raw = e.to_string();
                let name = e.local_name().as_ref().to_string();
                match name.as_str() {
                    "testsuite" => suites.push(Suite {
                        name: unescape(&attr(&raw, "name").unwrap_or_default()),
                        tests: num(&raw, "tests"),
                        failures: num(&raw, "failures"),
                        errors: num(&raw, "errors"),
                        skipped: num(&raw, "skipped"),
                        ..Suite::default()
                    }),
                    "property" if attr(&raw, "name").as_deref() == Some("file") => {
                        if let Some(s) = suites.last_mut() {
                            s.file = unescape(&attr(&raw, "value").unwrap_or_default());
                        }
                    }
                    "testcase" => case = (!empty).then(|| unescape(&attr(&raw, "name").unwrap_or_default())),
                    "failure" | "error" => {
                        failure_message = unescape(&attr(&raw, "message").unwrap_or_default());
                        failure_text.clear();
                        in_failure = true;
                        if empty {
                            push_failure(&mut suites, &case, &failure_message, "");
                            in_failure = false;
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) if in_failure => failure_text.push_str(&unescape(&t)),
            Event::GeneralRef(r) if in_failure => match r.resolve_char_ref() {
                Ok(Some(c)) => failure_text.push(c),
                _ => failure_text.push_str(&unescape(&format!("&{};", &*r))),
            },
            Event::CData(t) if in_failure => failure_text.push_str(&t),
            Event::End(e) => {
                let name = e.local_name().as_ref().to_string();
                if (name == "failure" || name == "error") && in_failure {
                    push_failure(&mut suites, &case, &failure_message, &failure_text);
                    in_failure = false;
                } else if name == "testcase" {
                    case = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(suites)
}

fn push_failure(suites: &mut [Suite], case: &Option<String>, message: &str, text: &str) {
    let Some(suite) = suites.last_mut() else { return };
    let lines: Vec<&str> = text.trim().lines().take(6).collect();
    let mut detail = message.trim().to_string();
    let body = lines.join("\n");
    if !body.is_empty() && !body.starts_with(detail.as_str()) {
        if !detail.is_empty() {
            detail.push('\n');
        }
        detail.push_str(&body);
    } else if detail.is_empty() {
        detail = body;
    }
    suite
        .failed
        .push((case.clone().unwrap_or_else(|| "(the spec)".to_string()), detail));
}

fn num(tag: &str, name: &str) -> usize {
    attr(tag, name).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// cargo test's totals in a log, summed over its test binaries, with the failed tests' names.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CargoCounts {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub failed_names: Vec<String>,
}

pub fn cargo_counts(log: &str) -> Option<CargoCounts> {
    let mut counts = CargoCounts::default();
    let mut any = false;
    for caps in CARGO_RESULT.captures_iter(log) {
        any = true;
        counts.passed += caps[2].parse::<usize>().unwrap_or(0);
        counts.failed += caps[3].parse::<usize>().unwrap_or(0);
        counts.ignored += caps[4].parse::<usize>().unwrap_or(0);
    }
    for line in log.lines() {
        if let Some(caps) = CARGO_FAILED.captures(line.trim_end()) {
            if !counts.failed_names.contains(&caps[1].to_string()) {
                counts.failed_names.push(caps[1].to_string());
            }
        }
    }
    any.then_some(counts)
}

/// The budget lines of a moqui test log: a component over its budget, a regression spec over 15 seconds.
pub fn budget_lines(log: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_slow = false;
    for line in log.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("FAILED: regression specs over 15 seconds") {
            in_slow = true;
            out.push(trimmed.to_string());
            continue;
        }
        if in_slow {
            if line.starts_with("  ") && !trimmed.is_empty() {
                out.push(format!("  {trimmed}"));
                continue;
            }
            in_slow = false;
        }
        if trimmed.contains("over its budget") || trimmed.contains("times its budget") {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// A component's proofs, from proofs.json.
#[derive(Debug, Clone, Default)]
pub struct Proofs {
    pub component: String,
    pub profile: String,
    pub in_matrix: u64,
    pub with_proofs: u64,
    pub passed: u64,
    pub partial: u64,
    pub failed: u64,
    pub skipped: u64,
    /// Each requirement failed or partial: id, topic, result, its proofs that did not pass.
    pub problems: Vec<(String, String, String, String)>,
    pub spec_failures: Vec<String>,
}

pub fn read_proofs(json: &str) -> Result<Vec<Proofs>, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("proofs.json: {e}"))?;
    let profile = value
        .get("profile")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let spec_failures: Vec<String> = value
        .get("specFailures")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|f| {
                    let t = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default();
                    format!("{}/{}: {}", t("component"), t("spec"), t("message"))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut found = Vec::new();
    for c in value.get("components").and_then(Value::as_array).into_iter().flatten() {
        let counts = c.get("counts");
        let n = |k: &str| counts.and_then(|c| c.get(k)).and_then(Value::as_u64).unwrap_or(0);
        let mut problems = Vec::new();
        for r in c.get("requirements").and_then(Value::as_array).into_iter().flatten() {
            let t = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let result = t("result");
            if result != "failed" && result != "partial" {
                continue;
            }
            let proofs: Vec<String> = r
                .get("proofs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|p| p.get("outcome").and_then(Value::as_str) != Some("passed"))
                .map(|p| {
                    let pt = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
                    let reason = pt("reason");
                    if reason.is_empty() {
                        format!("{} > {}: {}", pt("spec"), pt("feature"), pt("outcome"))
                    } else {
                        format!("{} > {}: {} ({reason})", pt("spec"), pt("feature"), pt("outcome"))
                    }
                })
                .collect();
            problems.push((t("id"), t("topic"), result, proofs.join("; ")));
        }
        found.push(Proofs {
            component: c
                .get("component")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            profile: profile.clone(),
            in_matrix: n("inMatrix"),
            with_proofs: n("withProofs"),
            passed: n("passed"),
            partial: n("partial"),
            failed: n("failed"),
            skipped: n("skipped"),
            problems,
            spec_failures: spec_failures.clone(),
        });
    }
    Ok(found)
}

/// Whether a step runs the client crates' tests, which hold the clients' MASVS proofs.
fn is_client_step(name: &str) -> bool {
    name.starts_with("cargo test -p moqui-client") || name.starts_with("cargo test in crates/")
}

pub struct Options {
    pub root: PathBuf,
    pub dir: PathBuf,
    pub version: String,
}

/// The report's Markdown and its worst status.
pub fn run(opts: &Options) -> (String, Status) {
    let dir = &opts.dir;
    let steps = std::fs::read_to_string(dir.join("suites.tsv"))
        .map(|t| read_steps(&t))
        .unwrap_or_default();
    let mut worst = Status::Pass;
    let mut out = format!("# Release test {}\n\n", opts.version);
    let total: u64 = steps.iter().map(|s| s.seconds).sum();
    let header = [
        ("Version", opts.version.clone()),
        (
            "Date",
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M %Z").to_string(),
        ),
        ("Results", dir.display().to_string()),
        ("Time", format!("{} in {} steps", duration(total), steps.len())),
        (
            "Host",
            cmd::tool_version(&opts.root, "uname", &["-srm"]).unwrap_or_else(|| "unknown".to_string()),
        ),
        (
            "Toolchain",
            [("rustc", "--version"), ("node", "--version")]
                .iter()
                .map(|(p, a)| cmd::tool_version(&opts.root, p, &[a]).unwrap_or_else(|| format!("{p} missing")))
                .collect::<Vec<_>>()
                .join(", "),
        ),
    ];
    for (name, value) in &header {
        let _ = writeln!(out, "- **{name}:** {value}");
    }
    let mut commits = Vec::new();
    for repo in repos::discover(&opts.root) {
        if let Ok(st) = repos::state(&repo.path) {
            let dirty = if st.clean() {
                String::new()
            } else {
                format!(" ({} uncommitted changes)", st.changes.len())
            };
            commits.push(format!("{} {}{dirty}", repo.name, st.head));
        }
    }
    let _ = writeln!(out, "- **Commits:** {}", commits.join(", "));

    let failed: Vec<&Step> = steps.iter().filter(|s| s.status == StepStatus::Failed).collect();
    let skipped: Vec<&Step> = steps.iter().filter(|s| s.status == StepStatus::Skipped).collect();
    if steps.is_empty() || !failed.is_empty() {
        worst = Status::Fail;
    } else if !skipped.is_empty() {
        worst = Status::NotRun;
    }

    // ---- security
    let mut security = String::new();
    let mut proofs_rows = Vec::new();
    let mut proof_problems = Vec::new();
    let mut spec_failures = Vec::new();
    for step in steps.iter().filter(|s| s.name.contains("--proofs")) {
        let file = dir.join("out").join(slug(&step.name)).join("proofs.json");
        match std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|t| read_proofs(&t))
        {
            Err(e) => {
                worst = worst.max(Status::Fail);
                proofs_rows.push(vec![
                    step.name.clone(),
                    "-".into(),
                    "-".into(),
                    "-".into(),
                    "-".into(),
                    format!("no proofs.json: {e}"),
                ]);
            }
            Ok(list) => {
                for p in list {
                    if p.failed > 0 || p.partial > 0 {
                        worst = worst.max(Status::Fail);
                    }
                    proofs_rows.push(vec![
                        p.component.clone(),
                        p.in_matrix.to_string(),
                        p.with_proofs.to_string(),
                        format!("{} / {} / {}", p.passed, p.partial, p.failed),
                        p.skipped.to_string(),
                        p.profile.clone(),
                    ]);
                    for (id, topic, result, proofs) in p.problems {
                        proof_problems.push(vec![p.component.clone(), id, topic, result, proofs]);
                    }
                    for f in p.spec_failures {
                        if !spec_failures.contains(&f) {
                            spec_failures.push(f);
                        }
                    }
                }
            }
        }
    }
    security.push_str("### Server: OWASP ASVS proofs (test/proofs)\n\n");
    if proofs_rows.is_empty() {
        security.push_str("No proofs step ran.\n");
        worst = worst.max(Status::NotRun);
    } else {
        security.push_str(&table(
            &[
                "Component",
                "In its matrix",
                "With proofs",
                "Passed / partial / failed",
                "Skipped",
                "Profile",
            ],
            &proofs_rows,
        ));
        if !proof_problems.is_empty() {
            security.push_str("\nRequirements failed or partial:\n\n");
            security.push_str(&table(
                &["Component", "Requirement", "Topic", "Result", "Proofs not passed"],
                &proof_problems,
            ));
        }
        if !spec_failures.is_empty() {
            security.push_str("\nProof specs that did not start:\n\n");
            for f in &spec_failures {
                let _ = writeln!(security, "- {}", cell(f));
            }
        }
        security.push_str("\nEach run's full matrix is its `proofs.md`, beside the `proofs.json` read here (docs/security/proofs/README.md).\n");
    }
    security.push_str("\n### Clients: OWASP MASVS proofs (the client crates' tests)\n\n");
    let client_rows: Vec<Vec<String>> = steps
        .iter()
        .filter(|s| is_client_step(&s.name))
        .map(|s| vec![s.name.clone(), status_text(s), counts_text(dir, s)])
        .collect();
    if client_rows.is_empty() {
        security.push_str("Not run.\n");
    } else {
        security.push_str(&table(&["Step", "Result", "Tests"], &client_rows));
        security.push_str("\nThe controls and the tests that prove them: docs/security/proofs/clients/README.md.\n");
    }
    security.push_str(
        "\nDependency advisories (cargo deny, npm audit) are in the release audit, `release-audit-<version>.md`.\n",
    );

    // ---- everything else
    let mut summary_rows = Vec::new();
    for s in &steps {
        summary_rows.push(vec![
            s.name.clone(),
            status_text(s),
            duration(s.seconds),
            counts_text(dir, s),
        ]);
    }
    let mut failures = String::new();
    for s in &failed {
        let _ = writeln!(failures, "\n#### {}\n", s.name);
        let _ = writeln!(
            failures,
            "Exit {}. Log: `{}`\n",
            s.exit.map(|e| e.to_string()).unwrap_or_default(),
            log_text(s)
        );
        let mut listed = false;
        for suite in junit_suites(dir, s) {
            for (case, detail) in &suite.failed {
                listed = true;
                let where_ = if suite.file.is_empty() {
                    suite.name.clone()
                } else {
                    suite.file.clone()
                };
                let _ = writeln!(failures, "- **{}** > {} \n", cell(&where_), cell(case));
                failures.push_str(&indent(&fenced(detail, 8)));
            }
        }
        if let Some(text) = s.log.as_ref().and_then(|l| std::fs::read_to_string(l).ok()) {
            if let Some(counts) = cargo_counts(&text) {
                for name in &counts.failed_names {
                    listed = true;
                    let _ = writeln!(failures, "- **{}**", cell(name));
                }
            }
            if !listed {
                let lines: Vec<&str> = text.lines().collect();
                let tail = lines[lines.len().saturating_sub(25)..].join("\n");
                let _ = writeln!(failures, "The log's last lines:\n");
                failures.push_str(&fenced(&tail, 25));
            }
        }
    }
    let mut budgets = Vec::new();
    for s in &steps {
        if let Some(text) = s.log.as_ref().and_then(|l| std::fs::read_to_string(l).ok()) {
            for line in budget_lines(&text) {
                budgets.push(format!("{}: {line}", s.name));
            }
        }
    }

    let _ = writeln!(
        out,
        "\n## Summary\n\n{} steps: {} failed, {} not run, {} passed. {}\n",
        steps.len(),
        failed.len(),
        skipped.len(),
        steps.len() - failed.len() - skipped.len(),
        match worst {
            Status::Fail => "**Not ready for release.**",
            Status::NotRun => "Some steps did not run: see Not run.",
            _ => "Every step passed.",
        }
    );
    let _ = writeln!(out, "\n## Security\n\n{}", security.trim_end());
    let _ = writeln!(
        out,
        "\n## Steps\n\n{}",
        table(&["Step", "Result", "Time", "Tests"], &summary_rows).trim_end()
    );
    if !failed.is_empty() {
        let _ = writeln!(out, "\n## Failures\n{}", failures.trim_end());
    }
    if !budgets.is_empty() {
        let _ = writeln!(out, "\n## Budgets\n");
        for b in &budgets {
            let _ = writeln!(out, "- {}", cell(b));
        }
    }
    if !skipped.is_empty() {
        let _ = writeln!(out, "\n## Not run\n");
        for s in &skipped {
            let _ = writeln!(out, "- {}: {}", s.name, cell(s.reason.as_deref().unwrap_or("")));
        }
    }
    let _ = writeln!(out, "\n## Artifacts\n\n{}", artifacts(dir, &steps).trim_end());
    (out, worst)
}

fn status_text(s: &Step) -> String {
    match s.status {
        StepStatus::Passed => "Pass".to_string(),
        StepStatus::Failed => format!("**FAIL** (exit {})", s.exit.map(|e| e.to_string()).unwrap_or_default()),
        StepStatus::Skipped => "Not run".to_string(),
    }
}

fn log_text(s: &Step) -> String {
    s.log.as_ref().map(|l| l.display().to_string()).unwrap_or_default()
}

fn indent(text: &str) -> String {
    text.lines().map(|l| format!("  {l}\n")).collect()
}

/// A step's JUnit suites, from `junit/<step>/`.
fn junit_suites(dir: &Path, step: &Step) -> Vec<Suite> {
    let junit = dir.join("junit").join(slug(&step.name));
    let mut files: Vec<PathBuf> = walk_xml(&junit);
    files.sort();
    files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .filter_map(|t| read_junit(&t).ok())
        .flatten()
        .collect()
}

fn walk_xml(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk_xml(&path));
        } else if path.extension().is_some_and(|e| e == "xml") {
            found.push(path);
        }
    }
    found
}

/// A step's counts: from its JUnit files, else cargo's result lines in its log.
fn counts_text(dir: &Path, step: &Step) -> String {
    let suites = junit_suites(dir, step);
    if !suites.is_empty() {
        let tests: usize = suites.iter().map(|s| s.tests).sum();
        let failed: usize = suites.iter().map(|s| s.failures + s.errors).sum();
        let skipped: usize = suites.iter().map(|s| s.skipped).sum();
        return format!(
            "{} specs, {tests} cases: {failed} failed, {skipped} skipped",
            suites.len()
        );
    }
    let log = step
        .log
        .as_ref()
        .and_then(|l| std::fs::read_to_string(l).ok())
        .unwrap_or_default();
    match cargo_counts(&log) {
        Some(c) => format!("{} passed, {} failed, {} ignored", c.passed, c.failed, c.ignored),
        None => String::new(),
    }
}

/// The archives in the results directory with their SHA-256, and the embedded checksum step's output.
fn artifacts(dir: &Path, steps: &[Step]) -> String {
    let mut rows = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for file in files {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !(name.ends_with(".zip") || name.ends_with(".tar.gz") || name.ends_with(".tgz")) {
                continue;
            }
            let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            rows.push(vec![
                name,
                format!("{:.1} MB", size as f64 / 1_000_000.0),
                sha256_file(&file).unwrap_or_else(|e| e),
            ]);
        }
    }
    let mut out = table(&["File", "Size", "SHA-256"], &rows);
    if let Some(step) = steps.iter().find(|s| s.name.contains("embedded checksum")) {
        if let Some(text) = step.log.as_ref().and_then(|l| std::fs::read_to_string(l).ok()) {
            let _ = writeln!(out, "\n{}:\n", step.name);
            out.push_str(&fenced(&text, 20));
        }
    }
    out
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn duration(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{}h {:02}m", seconds / 3600, seconds % 3600 / 60)
    } else if seconds >= 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
#[path = "test_report_tests.rs"]
mod tests;
