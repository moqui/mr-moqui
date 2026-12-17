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

//! What a landing asks with: the whole of it for the drawer's card and the terminal client's ([`whole`]), and as the rows that
//! every approval has ([`rows`]), which a chat room shows. In both, what decides comes before what the agent wrote: where it
//! lands, what was tested, what it makes live, what git runs, and the files that decide security or run here.

use moqui_llm::approval::ChangeRow;
use moqui_llm::tools::title;
use serde_json::{json, Value as Json};

use super::files::{plain, File};
use super::{marks, Landing};

/// The most files that are named, and in the rows those whose change is shown, with the most lines and characters of one.
const FILES: usize = 500;
const ROW_FILES: usize = 100;
const ROW_SHOWN: usize = 20;
const ROW_LINES: usize = 40;
const ROW_CHARS: usize = 3_000;
/// The most paths of other changes that are named.
const OTHERS: usize = 50;

/// The specs that ran on exactly what lands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct Specs {
    pub runs: Vec<SpecRun>,
    /// Why there are none, or what they do not say.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct SpecRun {
    pub component: String,
    pub specs: String,
    /// Only the features with this in their name ran.
    pub feature: String,
    pub passed: bool,
    pub result: String,
    pub ran: String,
}

impl SpecRun {
    fn line(&self) -> String {
        let of = if self.feature.is_empty() {
            String::new()
        } else {
            format!(", features with \"{}\"", self.feature)
        };
        format!("{} {}{of}: {}", self.component, self.specs, self.result)
    }
}

fn short(id: &str) -> &str {
    id.get(..9).unwrap_or(id)
}

/// Every file that lands with its landing, those first that decide security, then those that run here.
fn files<'a>(landings: &[&'a Landing]) -> Vec<(&'a Landing, &'a File)> {
    let mut all: Vec<(&Landing, &File)> = landings
        .iter()
        .flat_map(|landing| landing.files.iter().map(move |file| (*landing, file)))
        .collect();
    all.sort_by_key(|(_, file)| match file.mark.as_ref().map(marks::Mark::rank) {
        Some("decides") => 0,
        Some(_) => 1,
        None => 2,
    });
    all
}

/// The card of `landings`, each with its commit message.
pub(in super::super) fn whole(landings: &[(&Landing, &str)], specs: &Specs) -> Json {
    let each: Vec<&Landing> = landings.iter().map(|(landing, _)| *landing).collect();
    let all = files(&each);
    let repositories: Vec<Json> = landings
        .iter()
        .map(|(one, message)| {
            let commits: Vec<Json> = one
                .commits
                .iter()
                .map(|commit| json!({"id": commit.short_id, "subject": plain(&commit.subject), "author": plain(&commit.author_name)}))
                .collect();
            json!({
                "label": one.pair.into.label, "into": one.on, "head": short(&one.head), "branch": one.branch,
                "branchHead": short(&one.branch_head), "message": plain_lines(message), "signed": one.signed,
                "commitCount": one.commit_count, "commits": commits, "gitRuns": one.runs,
                "others": one.others.iter().take(OTHERS).map(|path| plain(path)).collect::<Vec<_>>(),
                "otherCount": one.others.len(), "fileCount": one.files.len(),
            })
        })
        .collect();
    let shown: Vec<Json> = all
        .iter()
        .take(FILES)
        .map(|(landing, file)| {
            json!({
                "repository": landing.pair.into.label, "path": plain(&file.path), "change": file.word(),
                "lines": file.count(), "mark": file.mark.as_ref().map(marks::Mark::rank),
                "why": file.mark.as_ref().map(marks::Mark::why), "diff": file.diff, "cut": file.cut,
            })
        })
        .collect();
    let runs: Vec<Json> = specs
        .runs
        .iter()
        .map(|run| json!({"line": run.line(), "passed": run.passed, "ran": run.ran}))
        .collect();
    json!({
        "repositories": repositories, "files": shown, "moreFiles": more_files(&all),
        "live": live(&each), "specs": {"runs": runs, "notes": specs.notes},
    })
}

/// That not every file is named, and whether one of those decides security: `null` when all are.
fn more_files(all: &[(&Landing, &File)]) -> Json {
    let rest = all.get(FILES..).unwrap_or_default();
    if rest.is_empty() {
        return Json::Null;
    }
    let marked = rest.iter().filter(|(_, file)| file.mark.is_some()).count();
    json!(format!(
        "{} more files are not named here, {marked} of them decide security or run on this machine",
        rest.len()
    ))
}

fn live(landings: &[&Landing]) -> Vec<String> {
    let each = landings.iter().flat_map(|landing| {
        let components = landing.pair.into.components.as_slice();
        landing.files.iter().map(move |file| (components, file))
    });
    marks::live(each)
}

fn plain_lines(text: &str) -> String {
    text.lines().map(plain).collect::<Vec<_>>().join("\n")
}

/// The landing as rows, for where an approval has no card of its own kind.
pub(in super::super) fn rows(landings: &[(&Landing, &str)], specs: &Specs) -> Vec<ChangeRow> {
    let mut rows: Vec<ChangeRow> = Vec::new();
    let mut row = |label: &str, proposed: String| {
        rows.push(ChangeRow {
            field: label.to_string(),
            label: label.to_string(),
            proposed,
            ..ChangeRow::default()
        });
    };
    let each: Vec<&Landing> = landings.iter().map(|(landing, _)| *landing).collect();
    for (one, _) in landings {
        row(
            &format!("Into {}", one.pair.into.label),
            format!(
                "{} of {} at {} as a merge commit on {}, {}signed; nothing is pushed",
                title::counted(one.commit_count, "commit"),
                one.branch,
                short(&one.branch_head),
                one.on,
                if one.signed { "" } else { "not " }
            ),
        );
    }
    let mut lines: Vec<String> = specs
        .runs
        .iter()
        .map(|run| format!("{} {}", if run.passed { "passed:" } else { "FAILED:" }, run.line()))
        .collect();
    lines.extend(specs.notes.iter().cloned());
    row("Specs on exactly this", lines.join("\n"));
    let live = live(&each);
    if !live.is_empty() {
        row("What goes live", live.join("\n"));
    }
    for one in &each {
        let label = &one.pair.into.label;
        if !one.runs.is_empty() {
            row(&format!("Git runs on this machine in {label}"), one.runs.join(", "));
        }
        if !one.others.is_empty() {
            let some: Vec<String> = one.others.iter().take(OTHERS).map(|path| plain(path)).collect();
            let more = one.others.len() - some.len();
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            row(
                &format!("Not committed in {label}, and left so"),
                format!("{}{more}. No spec ran with them", some.join(", ")),
            );
        }
    }
    let all = files(&each);
    for (at, (landing, file)) in all.iter().take(ROW_FILES).enumerate() {
        let name = if landings.len() > 1 {
            format!("{}: {}", landing.pair.into.label, plain(&file.path))
        } else {
            plain(&file.path)
        };
        let mut text = format!("{} {}", file.word(), file.count()).trim_end().to_string();
        if let Some(mark) = &file.mark {
            text = format!("{text}; it {}", mark.why());
        }
        let cut = file.cut.as_deref().map(str::to_string);
        if at < ROW_SHOWN && !file.diff.is_empty() {
            let lines: Vec<&str> = file.diff.lines().collect();
            let shown = moqui_llm::tools::format::cut(&lines[..lines.len().min(ROW_LINES)].join("\n"), ROW_CHARS);
            text = format!("{text}\n{shown}");
            if lines.len() > ROW_LINES {
                text = format!("{text}\n… {} more lines", lines.len() - ROW_LINES);
            }
        }
        if let Some(cut) = cut {
            text = format!("{text}\n{cut}");
        }
        row(&name, text);
    }
    if let Some(rest) = all.get(ROW_FILES..).filter(|rest| !rest.is_empty()) {
        let marked = rest.iter().filter(|(_, file)| file.mark.is_some()).count();
        row(
            &title::counted(rest.len(), "more file"),
            format!("not named here; {marked} of them decide security or run on this machine"),
        );
    }
    for (one, message) in landings {
        let subjects: Vec<String> = one.commits.iter().map(|commit| plain(&commit.subject)).collect();
        row(
            &format!("Commits in {}, as they are written", one.pair.into.label),
            format!(
                "{}\nMessage of the merge: {}",
                subjects.join("\n"),
                plain_lines(message)
            ),
        );
    }
    rows
}
