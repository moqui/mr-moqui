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
//! every approval has ([`rows`]), with nothing of the files but their names, which a chat room shows. In both, what decides
//! comes before what the agent wrote: where it lands, what was tested, what it makes live, what git runs, and the files that
//! decide security or run here.

use moqui_lib::visible::{self, Hidden};
use moqui_llm::approval::ChangeRow;
use moqui_llm::tools::title;
use serde_json::{json, Value as Json};

use super::files::{plain, File};
use super::{marks, Landing};
use crate::agent::specs;
use crate::container_run::session::Unbuilt;

/// The most files with no mark that are named: every one with a mark is. In the rows, the most of all.
const FILES: usize = 500;
const ROW_FILES: usize = 100;
/// The most paths of other changes that are named.
const OTHERS: usize = 50;
/// The screen whose transitions start a clean build of a landing and say how it goes, which the drawer's card calls
/// (`screen/DevAide/Workspace.xml`, [`crate::agent::clean_build`]).
const CLEAN_BUILD: &str = "/qapps/dev/Workspace";

/// The specs that ran on exactly what lands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct Specs {
    /// Those that failed first.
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
    /// The worker that ran them, such as a reviewer; none for the conversation's own agent.
    pub worker: String,
    /// The `moqui` that ran them is one that the agent built: a pass on it is its word, and no evidence.
    pub agents_moqui: bool,
    /// The `moqui` that ran them is one the server built itself from this tree, in a volume no agent's command had (a clean
    /// build): what they say holds for the Rust that lands too.
    pub clean: bool,
    /// The `moqui` that ran them is a clean build of files that it is built from that are not as they are now: the run counts,
    /// and says nothing of the Rust that lands.
    pub earlier_clean: bool,
    /// What lands and was not in the tree of the run.
    pub without: Vec<String>,
}

impl SpecRun {
    fn line(&self) -> String {
        let of = if self.feature.is_empty() {
            String::new()
        } else {
            format!(", features with \"{}\"", self.feature)
        };
        let moqui = if self.agents_moqui {
            ", on a moqui the agent built, which its commands could change"
        } else if self.clean {
            ", on a clean build of the server's own"
        } else if self.earlier_clean {
            ", on a clean build of an earlier state of the Rust code"
        } else {
            ""
        };
        let by = match self.worker.as_str() {
            "" => String::new(),
            worker => format!(", run by the worker {worker}"),
        };
        let without = match self.without.join(", ") {
            none if none.is_empty() => none,
            some => format!("; it ran without {some}, which lands too"),
        };
        format!(
            "{} {}{of}: {}{by}{moqui}{without}",
            self.component, self.specs, self.result
        )
    }
}

impl Specs {
    /// What the runs do not say of the Rust code that lands (`unbuilt`), whichever `moqui` they had: those on a clean build say
    /// it.
    pub fn old_moqui(&self, unbuilt: Unbuilt) -> Option<String> {
        let others: Vec<&SpecRun> = self.runs.iter().filter(|run| !run.clean).collect();
        if others.is_empty() {
            return None;
        }
        let what = if others.len() < self.runs.len() {
            "the specs that are not on a clean build"
        } else {
            "the specs"
        };
        let has = |kind: fn(&SpecRun) -> bool| others.iter().any(|run| kind(run));
        let kinds: [(bool, &str); 3] = [
            (
                has(|run| !run.agents_moqui && !run.earlier_clean),
                "the server's moqui, built before that",
            ),
            (has(|run| run.earlier_clean), "a clean build of an earlier state of it"),
            (
                has(|run| run.agents_moqui),
                "a moqui the agent built, which its commands could change",
            ),
        ];
        let on: Vec<&str> = kinds.iter().filter(|(any, _)| *any).map(|(_, on)| *on).collect();
        if on == ["the server's moqui, built before that"] {
            return specs::old_binary(unbuilt, what);
        }
        let on = on.join(", or on ");
        specs::unbuilt_told(unbuilt)
            .map(|tree| format!("{tree}, and {what} ran on {on}: the result proves nothing of those changes."))
    }

    /// The runs that count: not a pass on a `moqui` of the agent's.
    fn counted(&self) -> impl Iterator<Item = &SpecRun> {
        self.runs.iter().filter(|run| !(run.passed && run.agents_moqui))
    }

    /// What is to be said with them: the passes that do not count first.
    fn said(&self) -> Vec<String> {
        let claimed = self.runs.iter().filter(|run| run.passed && run.agents_moqui);
        let claimed = claimed.map(|run| format!("Not counted: {}", run.line()));
        claimed.chain(self.notes.iter().cloned()).collect()
    }

    /// As a card has them: the runs that count, how many, and what is to be said with them.
    pub fn json(&self) -> Json {
        let runs: Vec<Json> = self
            .counted()
            .map(|run| json!({"line": run.line(), "passed": run.passed, "ran": run.ran, "clean": run.clean}))
            .collect();
        json!({"runs": runs, "counts": self.counts(), "notes": self.said()})
    }

    /// How many runs there are, and how many of them failed.
    fn counts(&self) -> String {
        let failed = self.counted().filter(|run| !run.passed).count();
        match (self.counted().count(), failed) {
            (0, _) => "none".into(),
            (all, 0) => format!("{}, none failed", title::counted(all, "run")),
            (all, failed) => format!("{}, {failed} FAILED", title::counted(all, "run")),
        }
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
                "commitCount": one.commit_count, "olderCommits": one.commit_count.saturating_sub(one.commits.len()),
                "commits": commits, "gitRuns": one.runs, "notRun": one.not_run, "notWhole": not_whole(one),
                "diffCommand": diff_command(one),
                "others": one.others.iter().take(OTHERS).map(|path| plain(path)).collect::<Vec<_>>(),
                "otherCount": one.others.len(), "fileCount": one.files.len(),
            })
        })
        .collect();
    let shown: Vec<Json> = all
        .iter()
        .take(named(&all))
        .map(|(landing, file)| {
            json!({
                "repository": landing.pair.into.label, "path": plain(&file.path), "change": file.word(),
                "lines": file.count(), "mark": file.mark.as_ref().map(marks::Mark::rank),
                "why": file.mark.as_ref().map(marks::Mark::why), "diff": file.diff, "cut": file.cut,
            })
        })
        .collect();
    json!({
        "repositories": repositories, "files": shown, "moreFiles": more_files(&all),
        "live": live(&each), "specs": specs.json(), "cleanBuild": CLEAN_BUILD,
        "hidden": moqui_llm::approval::hidden_json(&hidden(landings)),
    })
}

/// What is hidden in all that lands: the changes, also what is not shown of them, the names and the messages.
fn hidden(landings: &[(&Landing, &str)]) -> Hidden {
    let mut hidden = Hidden::default();
    for (landing, message) in landings {
        visible::mark(message, &mut hidden);
        for commit in &landing.commits {
            visible::mark(&commit.subject, &mut hidden);
        }
        for file in &landing.files {
            visible::mark(&file.path, &mut hidden);
            hidden.add(&file.hidden);
        }
    }
    hidden
}

/// How many of `all` files are named: every one with a mark, and the first of the others.
fn named(all: &[(&Landing, &File)]) -> usize {
    let marked = all.iter().filter(|(_, file)| file.mark.is_some()).count();
    all.len().min(marked + FILES)
}

/// That not every file is named: `null` when all are.
fn more_files(all: &[(&Landing, &File)]) -> Json {
    match all.len() - named(all) {
        0 => Json::Null,
        more => json!(format!(
            "{more} more files, which neither decide security nor run here, are not named"
        )),
    }
}

/// How many files of `landing` have a change that is not shown whole.
fn not_whole(landing: &Landing) -> usize {
    landing.files.iter().filter(|file| file.cut.is_some()).count()
}

/// What shows the whole of it in the repository.
fn diff_command(landing: &Landing) -> String {
    // whole ids, as a branch may be called like a short one, and no setting or attribute that leaves a file out
    format!(
        "git diff --text --no-ext-diff --no-textconv --ignore-submodules=none --no-relative {}...{}",
        landing.head, landing.branch_head
    )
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

/// The landing as rows, for where an approval has no card of its own kind: what it is and which files it changes, with no line of
/// any. One whose `origin` is `failed` stands out.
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
        if let count @ 1.. = not_whole(one) {
            row(
                &format!("Not shown whole in {}", one.pair.into.label),
                format!(
                    "{}: {} there shows all",
                    title::counted(count, "file"),
                    diff_command(one)
                ),
            );
        }
    }
    let lines = |passed: bool| -> Vec<String> {
        let some = specs.counted().filter(|run| run.passed == passed);
        some.map(SpecRun::line).collect()
    };
    let failed = lines(false);
    if !failed.is_empty() {
        row("Specs that FAILED on exactly this", failed.join("\n"));
    }
    let mut others = vec![specs.counts()];
    others.extend(lines(true).iter().map(|line| format!("passed: {line}")));
    others.extend(specs.said());
    row("Specs on exactly this", others.join("\n"));
    let live = live(&each);
    if !live.is_empty() {
        row("What goes live", live.join("\n"));
    }
    for one in &each {
        let label = &one.pair.into.label;
        if !one.runs.is_empty() {
            row(&format!("Git runs on this machine in {label}"), one.runs.join(", "));
        }
        if !one.not_run.is_empty() {
            row(&format!("Hooks of {label} that are not run"), one.not_run.join(", "));
        }
        if !one.others.is_empty() {
            // their names are the owner's, and everyone in a room reads this
            row(
                &format!("Not committed in {label}, and left so"),
                format!("{}; no spec ran with them", title::counted(one.others.len(), "file")),
            );
        }
    }
    let all = files(&each);
    for (landing, file) in all.iter().take(ROW_FILES) {
        let name = if landings.len() > 1 {
            format!("{}: {}", landing.pair.into.label, plain(&file.path))
        } else {
            plain(&file.path)
        };
        let mut text = format!("{} {}", file.word(), file.count()).trim_end().to_string();
        if let Some(mark) = &file.mark {
            text = format!("{text}; it {}", mark.why());
        }
        if let Some(cut) = &file.cut {
            text = format!("{text}; in Assist: {cut}");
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
        let older = match one.commit_count.saturating_sub(one.commits.len()) {
            0 => String::new(),
            older => format!("\nand {older} older"),
        };
        row(
            &format!("Commits in {}, as they are written", one.pair.into.label),
            format!(
                "{}{older}\nMessage of the merge: {}",
                subjects.join("\n"),
                plain_lines(message)
            ),
        );
    }
    for row in &mut rows {
        if row.label.contains("FAILED") && row.label.starts_with("Specs") {
            row.origin = "failed".into();
        }
    }
    rows
}
