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

//! What a spec run printed, as `run_specs` answers it ([`super::specs`]): each feature's result, the failures' text and
//! pictures, and the runs of one call as one answer; and what came of each feature of each spec, all of them, as a kept run has
//! it ([`printed`]).

use std::path::Path;

use moqui_devkit::testkit::results::{first_line, Came, FeatureCame};
use moqui_devkit::testkit::EVERY_FEATURE;
use moqui_llm::images::ToolImage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::container_run::session::SpecText;

/// The most features and failures answered, and the lines of a failure's text and of the output's tail.
const MAX_FEATURES: usize = 80;
const MAX_FAILURES: usize = 8;
const FAILURE_LINES: usize = 40;
const TAIL_LINES: usize = 60;
/// The most pictures of failures that go with an answer, the bytes of one, and the characters of a failed page's text.
const MAX_PICTURES: usize = 4;
pub(super) const MAX_PICTURE_BYTES: u64 = 20_000_000;
const PAGE_CHARS: usize = 1_500;

/// What the agent is told of a run in which no feature passed and none failed.
const NOTHING: &str =
    "No feature ran, so nothing was tested: none matched, or each was skipped or ignored. Check the name \
     given as feature against the spec's features.";

/// A run's output as the answer: whether it passed, the summary line, each feature's result, the failures' text, and
/// the output's tail when there is no summary (a spec that did not load, a build without the feature).
pub(super) fn read_output(output: &str) -> Json {
    let lines: Vec<&str> = output.lines().collect();
    let summary = summary_of(output);
    let mut features = Vec::new();
    for line in &lines {
        for word in ["PASSED", "FAILED", "SKIPPED", "IGNORED"] {
            if let Some(at) = line.find(&format!("  {word}")) {
                if line.contains(" > ") && !line.starts_with("FAILED ") {
                    features.push(json!({"feature": line[..at].trim(), "result": word.to_ascii_lowercase()}));
                }
                break;
            }
        }
    }
    let mut failures = Vec::new();
    let mut at = 0;
    while at < lines.len() && failures.len() < MAX_FAILURES {
        if let Some(feature) = lines[at].strip_prefix("FAILED ") {
            let detail: Vec<&str> = lines[at + 1..]
                .iter()
                .take_while(|line| line.is_empty() || line.starts_with(' ') || line.starts_with('\t'))
                .enumerate()
                // the files of a failure come last
                .filter(|(at, line)| *at < FAILURE_LINES || attached(line).is_some())
                .map(|(_, line)| *line)
                .collect();
            failures.push(json!({"feature": feature.trim(), "detail": detail.join("\n").trim_end()}));
        }
        at += 1;
    }
    let count = |result: &str| features.iter().filter(|feature| feature["result"] == result).count();
    let (passed, failed) = (count("passed"), count("failed"));
    let whole = summary
        .as_deref()
        .is_some_and(|summary| summary.contains(" 0 failed") && !summary.contains("setup or cleanup failures"))
        && failed == 0;
    let mut answer = json!({
        "passed": whole && passed > 0,
        "summary": summary,
        "features": features.iter().take(MAX_FEATURES).collect::<Vec<_>>(),
        "failures": failures,
    });
    if whole && passed == 0 {
        answer["nothing"] = json!(NOTHING);
    }
    if features.len() > MAX_FEATURES {
        answer["moreFeatures"] = json!(features.len() - MAX_FEATURES);
    }
    if answer["summary"].is_null() || (failures.is_empty() && failed > 0) {
        let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
        answer["tail"] = json!(tail);
    }
    answer
}

/// The line that ends the report of a run that came to its end: `32 features: 32 passed; 4 specs in 2.00s`.
fn summary_of(output: &str) -> Option<String> {
    let line = output.lines().rev().find(|line| line.contains(" features: "))?;
    Some(line.trim().to_string())
}

/// The most features of a run that are kept with it.
const MAX_KEPT: usize = 1_000;

/// What came of the specs of a run, as it is kept (`DevAideSpecRun.featureResults`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeptSpecs {
    /// The `moqui` that ran them, in words.
    pub moqui: String,
    /// It ended before it had its summary, as when its `moqui` died: what it had not printed is not here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    pub specs: Vec<KeptSpec>,
}

/// What came of one spec of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeptSpec {
    /// Its path in the component of the run: `test/Order.spec.js`.
    pub spec: String,
    /// The SHA-256 of the text that ran.
    pub hash: String,
    /// What went wrong beside its features, or why none of them ran.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub problem: String,
    pub features: Vec<FeatureCame>,
}

impl KeptSpecs {
    /// Of the run that printed `output`, by `moqui`: of the specs of its component's tree (`texts`), those that `is_of` its suite.
    /// A spec that `dependsOn` brought from another component is not kept.
    pub(super) fn of(moqui: String, output: &str, texts: &[SpecText], is_of: &dyn Fn(&str) -> bool) -> Self {
        let specs = printed(output).into_iter().filter_map(|one| {
            let file = format!("/{}.spec.js", one.spec);
            let mut named = texts
                .iter()
                .filter(|text| text.path.ends_with(&file) && is_of(&text.path));
            let text = named.next()?;
            // the one case of a spec that did not run says why of all of them
            let (every, features): (Vec<_>, Vec<_>) = one
                .features
                .into_iter()
                .partition(|feature| feature.name == EVERY_FEATURE);
            let why = every.into_iter().next().map(|every| every.line).unwrap_or_default();
            Some(KeptSpec {
                spec: text.path.clone(),
                hash: text.hash.clone(),
                problem: if one.problem.is_empty() { why } else { one.problem },
                features,
            })
        });
        Self {
            moqui,
            cut: summary_of(output).is_none(),
            specs: specs.collect(),
        }
    }
}

/// What a run printed of one spec.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Printed {
    /// The spec's name, its file's without `.spec.js`.
    pub spec: String,
    /// What went wrong in it beside its features: its setup or cleanup.
    pub problem: String,
    pub features: Vec<FeatureCame>,
}

/// What came of each feature of each spec by `output`, the lines of `moqui_host::test_cmd::report`: a line for each as it ended,
/// and the failures with their text at the end. The code under test can print such a line too: a kept run says what was printed.
pub(super) fn printed(output: &str) -> Vec<Printed> {
    let results = [
        ("  PASSED (", Came::Passed),
        ("  FAILED (", Came::Failed),
        ("  IGNORED (", Came::Ignored),
        ("  SKIPPED (", Came::Skipped),
    ];
    let is_spec =
        |name: &str| !name.is_empty() && name.chars().all(|ch| ch.is_ascii_alphanumeric() || "_-.".contains(ch));
    let mut all: Vec<Printed> = Vec::new();
    let mut count = 0;
    let lines: Vec<&str> = output.lines().collect();
    for (at, line) in lines.iter().enumerate() {
        // the text of a failure, under its title: what is wrong first, then the message
        let message = || {
            let detail = lines[at + 1..].iter().map(|line| line.trim_start());
            let mut detail = detail.skip_while(|line| line.starts_with('['));
            first_line(&detail.by_ref().take(FAILURE_LINES).collect::<Vec<_>>().join("\n"))
        };
        if let Some(title) = line.strip_prefix("FAILED ") {
            if let Some((spec, name)) = title.split_once(" > ").filter(|(spec, _)| is_spec(spec)) {
                let line = message();
                let features = features_of(&mut all, spec);
                let of_name = |one: &&mut FeatureCame| one.name == name && one.outcome == Came::Failed;
                let mut known = features.iter_mut().filter(of_name).peekable();
                if known.peek().is_some() {
                    known.for_each(|feature| feature.line.clone_from(&line));
                } else {
                    // its own line was past the most, or is not in what was kept of a long output
                    features.push(FeatureCame {
                        name: name.to_string(),
                        outcome: Came::Failed,
                        line,
                    });
                }
            } else if let Some((spec, phase)) = title.rsplit_once(' ') {
                let spec = spec.rsplit('/').next().unwrap_or(spec);
                if is_spec(spec) && matches!(phase, "setup" | "cleanup") {
                    let problem = format!("{phase}Spec: {}", message());
                    match all.iter_mut().find(|one| one.spec == spec) {
                        Some(one) if one.problem.is_empty() => one.problem = problem,
                        Some(_) => {}
                        None => all.push(Printed {
                            spec: spec.to_string(),
                            problem,
                            features: Vec::new(),
                        }),
                    }
                }
            }
            continue;
        }
        let Some((spec, rest)) = line.split_once(" > ").filter(|(spec, _)| is_spec(spec)) else {
            continue;
        };
        let found = results
            .iter()
            .filter_map(|(word, came)| Some((rest.find(word)?, *word, *came)))
            .min_by_key(|(at, _, _)| *at);
        let Some((end, word, outcome)) = found.filter(|_| count < MAX_KEPT) else {
            continue;
        };
        count += 1;
        // the reason of one that did not run follows its time
        let after = rest[end + word.len()..].split_once(')').map_or("", |(_, after)| after);
        let feature = FeatureCame {
            name: rest[..end].to_string(),
            outcome,
            line: match outcome {
                Came::Ignored | Came::Skipped => first_line(after),
                Came::Passed | Came::Failed => String::new(),
            },
        };
        features_of(&mut all, spec).push(feature);
    }
    all
}

/// The features of the spec `spec` in `all`, which has it from now on.
fn features_of<'a>(all: &'a mut Vec<Printed>, spec: &str) -> &'a mut Vec<FeatureCame> {
    let at = all.iter().position(|one| one.spec == spec).unwrap_or_else(|| {
        all.push(Printed {
            spec: spec.to_string(),
            ..Printed::default()
        });
        all.len() - 1
    });
    &mut all[at].features
}

/// What the runner left of each failed feature's pages in `out`, beside the failure's text: its picture among `images`, and
/// what the page said, as `read` reads a file of `out` by its name. The names of the files go, since they are removed.
pub(super) fn attach(
    answer: &mut Json,
    out: &Path,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    images: &mut Vec<ToolImage>,
) {
    for failure in answer["failures"].as_array_mut().into_iter().flatten() {
        let detail = failure["detail"].as_str().unwrap_or_default().to_string();
        let (files, text): (Vec<&str>, Vec<&str>) = detail.lines().partition(|line| attached(line).is_some());
        if files.is_empty() {
            continue;
        }
        let feature = failure["feature"].as_str().unwrap_or_default().to_string();
        let (mut pictures, mut pages) = (Vec::new(), Vec::new());
        for file in files.iter().filter_map(|line| attached(line)) {
            let path = Path::new(file);
            // only a file of this run's own
            let Some(named) = path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|_| path.parent() == Some(out))
            else {
                continue;
            };
            match path.extension().and_then(|kind| kind.to_str()) {
                Some("png") if images.len() < MAX_PICTURES => {
                    if let Some(bytes) = read(named) {
                        let name = moqui_llm::tools::format::cut(&feature, 100);
                        pictures.push(format!("image {} of this answer", images.len() + 1));
                        images.push(ToolImage::Taken {
                            name,
                            bytes: bytes.into(),
                        });
                    }
                }
                Some("txt") => {
                    if let Some(page) = read(named).and_then(|bytes| String::from_utf8(bytes).ok()) {
                        pages.push(moqui_llm::tools::format::cut(page.trim(), PAGE_CHARS));
                    }
                }
                _ => {}
            }
        }
        failure["detail"] = json!(text.join("\n").trim_end());
        if !pictures.is_empty() {
            failure["picture"] = json!(pictures.join(", "));
        }
        if !pages.is_empty() {
            failure["page"] = json!(pages.join("\n\n"));
        }
    }
}

/// The file of an `attachment:` line of a failure.
fn attached(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("attachment: ")
}

/// The answers of the runs of one call, as one.
pub(super) fn merged(answers: Vec<Json>) -> Json {
    let mut all = answers.into_iter();
    let mut out = all.next().unwrap_or_else(|| json!({}));
    for other in all {
        // the part in which nothing ran says nothing of the other's
        let (none, other_none) = (out["nothing"].is_string(), other["nothing"].is_string());
        out["passed"] =
            json!((none || out["passed"] == true) && (other_none || other["passed"] == true) && !(none && other_none));
        if !other_none {
            out["nothing"] = Json::Null;
        }
        for key in ["features", "failures"] {
            if let (Some(have), Some(more)) = (out[key].as_array_mut(), other[key].as_array()) {
                have.extend(more.iter().cloned());
            }
        }
        for key in ["summary", "tail"] {
            let texts: Vec<&str> = [&out[key], &other[key]]
                .iter()
                .filter_map(|text| text.as_str())
                .collect();
            if !texts.is_empty() {
                out[key] = json!(texts.join("\n"));
            }
        }
        for key in ["stopped", "exitCode"] {
            if !other[key].is_null() && (key == "stopped" || out[key] == 0 || out[key].is_null()) {
                out[key] = other[key].clone();
            }
        }
        if let Some(more) = other["moreFeatures"].as_u64() {
            out["moreFeatures"] = json!(more + out["moreFeatures"].as_u64().unwrap_or(0));
        }
    }
    out
}

/// A run in a few words: `32 passed`, `2 failed, 30 passed`, `failed, 5 passed` (a spec's setup or cleanup failed).
pub(super) fn brief_of(answer: &Json) -> String {
    if answer["stopped"].is_string() {
        return "stopped".to_string();
    }
    if answer["nothing"].is_string() {
        return "nothing ran".to_string();
    }
    let summary = answer["summary"].as_str().unwrap_or_default();
    // of each run's line
    let counted = |word: &str| {
        let of_line = |line: &str| {
            let (before, _) = line.split_once(&format!(" {word}"))?;
            before.rsplit(' ').next()?.parse::<usize>().ok()
        };
        summary
            .lines()
            .map(of_line)
            .sum::<Option<usize>>()
            .filter(|_| !summary.is_empty())
    };
    match (counted("failed"), counted("passed")) {
        (Some(failed), Some(passed)) if failed > 0 => format!("{failed} failed, {passed} passed"),
        (_, Some(passed)) if answer["passed"] == false => format!("failed, {passed} passed"),
        (_, Some(passed)) => format!("{passed} passed"),
        _ => "no result".to_string(),
    }
}

#[cfg(test)]
#[path = "specs_output_tests.rs"]
mod tests;
