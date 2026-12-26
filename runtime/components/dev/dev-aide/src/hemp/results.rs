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
//! What the last runs of the specs say of the steps of a High Level Test Scenario (H39; docs/tools/Dev-AIDE.md, "The results
//! of the specs"). A step joins the features that have its `hemp:` tag above them in the specs its scenario names, and each
//! feature its result: of a local run (`moqui test`, `moqui test-client`: [`moqui_devkit::testkit::results`]), or of an agent's
//! or a clean build's (`moqui.dev.DevAideSpecRun`).
//!
//! **Which result shows**: the newest of those that are about these files, a local one when the text of the spec that ran is the
//! spec's now, an agent's when the whole tree that it ran on is the server's now. With none of those the newest of the others
//! shows, and says what differs.
//!
//! **What a run says of a feature**, however it ended. A step never looks better, older or newer than the last run about these
//! files:
//!
//! - It ran the feature: what that came to. What went wrong beside the features changes no outcome, and is the line of one that
//!   has none of its own: `setupSpec` failed, so the feature did not run for that reason, or `cleanupSpec` did after it passed.
//! - It ran none, since the file did not load, its server did not start or this `moqui` does not run it: each feature is not
//!   run, for that reason, whatever a run before said. A spec that does not load as it is now has the steps of its tags all the
//!   same, and they are not run.
//! - It ran others only (`--feature`): nothing. The feature keeps its own last run, with that one's date and text.
//! - It ran some of the feature's rows: a local run keeps each row's own last run. Until all of the spec's features ran here at
//!   once (`SpecLast::whole`), and of an agent's run always, it says something only when a row did not pass, since a pass of
//!   some is none of the feature. A row that was added since is not known.
//! - It was cut off: nothing of what it had not ended. A local run keeps each spec as it ends, an agent's that was stopped is not
//!   kept, and one whose `moqui` died says what it had printed, as a run of some rows does.
//!
//! **Of several**, a step's features or a feature's rows, one decides, and all that is said is of that one ([`deciding`]): the
//! worst. When all passed it is the one least about these files, then the oldest, which says how much is known; else, of the
//! worst, the one most about these files, then the newest.
//!
//! A result is a mark beside the derived state, which it never changes; nothing of it is written in a HEMP file. An agent's
//! result on another tree shows only to the user whose agent it is. A run by a `moqui` that the agent built shows to nobody.

use std::cell::{OnceCell, RefCell};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_devkit::testkit::results::{self, Came, FeatureCame, Ran, SpecLast};
use moqui_devkit::testkit::{SpecFeatures, SETUP_FAILED};
use moqui_lib::sync::lock;
use moqui_lib::xml_edit::OutlineNode;
use serde::Serialize;

use super::read::Catalog;
use super::scenario::{spec_path, specs_of, tests_of};
use super::{child_text, Set};
use crate::agent::specs::{kept_runs, tree_now, KeptRun};
use crate::overview::plural;
use crate::tier::Tier;
use crate::workspace::Context;

/// What a step's features came to, the worst last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Outcome {
    /// No feature has the step's tag.
    #[default]
    None,
    Passed,
    Ignored,
    NotRun,
    Failed,
}

impl Outcome {
    fn text(self) -> &'static str {
        match self {
            Self::None => "no feature",
            Self::Passed => "passed",
            Self::Ignored => "ignored",
            Self::NotRun => "not run",
            Self::Failed => "failed",
        }
    }
}

impl From<Came> for Outcome {
    fn from(came: Came) -> Self {
        match came {
            Came::Passed => Self::Passed,
            Came::Failed => Self::Failed,
            Came::Ignored => Self::Ignored,
            Came::Skipped => Self::NotRun,
        }
    }
}

/// The files a result is about, the best first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum About {
    /// These, as they are now.
    #[default]
    These,
    /// Another text of the spec.
    OlderSpec,
    /// An agent's files, which are not these.
    AgentCopy,
}

/// The result of a step, or of one of its features.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StepResult {
    pub outcome: Outcome,
    pub outcome_text: String,
    /// The first line of the failure, or why it did not run.
    pub line: String,
    /// When, in milliseconds of the epoch; `None` for one that did not run.
    pub date: Option<i64>,
    pub about: About,
    /// Whose run it is and what differs, in words: "older than the spec", "an agent's copy"; empty for a local run of
    /// these files.
    pub note: String,
    /// The `moqui` that ran it.
    pub moqui: String,
    /// The spec's path in the component, and the feature's line in it and name: the one that decided.
    pub spec: String,
    pub spec_line: u32,
    pub feature: String,
}

/// A spec that a scenario names, as it is now.
#[derive(Clone, Debug, Default)]
pub(crate) struct SpecNow {
    /// Its path in the component.
    pub path: String,
    pub hash: String,
    /// `None` when its text does not parse, so no run loads it.
    features: Option<SpecFeatures>,
    /// The features each step's tag is above, by the step's reference: their places in `features`, none in a spec that has no
    /// features to read.
    tagged: HashMap<String, Vec<usize>>,
}

impl SpecNow {
    /// Of the spec at `path` whose text is `text`.
    pub(crate) fn of(path: &str, text: &str) -> Self {
        let features = SpecFeatures::of(text);
        let mut tagged: HashMap<String, Vec<usize>> = HashMap::new();
        for (line, references) in moqui_devkit::index::hemp::tag_lines(path, text) {
            let below = features.as_ref().and_then(|features| {
                let feature = features.below(line)?;
                features.0.iter().position(|other| other == feature)
            });
            if below.is_none() && features.is_some() {
                continue;
            }
            for reference in references {
                let places = tagged.entry(reference.to_string()).or_default();
                places.extend(below.filter(|at| !places.contains(at)));
            }
        }
        Self {
            path: path.to_string(),
            hash: results::spec_hash(text.as_bytes()),
            features,
            tagged,
        }
    }
}

/// The outcome of `came` and its line, of a run that had `problem` beside its features.
fn case_of(came: &FeatureCame, problem: &str) -> (Outcome, String) {
    let not_set_up = came.outcome == Came::Skipped && came.line == SETUP_FAILED && problem.starts_with("setupSpec");
    let line = if not_set_up || came.line.is_empty() {
        problem
    } else {
        &came.line
    };
    (came.outcome.into(), line.to_string())
}

/// The one of `results` that decides, of a feature's rows or of a step's features: the rule of this module.
fn deciding(results: impl Iterator<Item = StepResult>) -> Option<StepResult> {
    results.max_by_key(|result| {
        // when the worst passed, they all did
        let passed = result.outcome == Outcome::Passed;
        let least_known = passed.then_some((result.about, Reverse(result.date)));
        let best_known = (!passed).then_some((Reverse(result.about), result.date));
        (result.outcome, least_known, best_known)
    })
}

/// The result of the feature at `at` of the `features` of `spec`, of what `local` and `runs` say of it, where `tree` answers the
/// hash of the component's tree now: the rule of this module.
fn of_feature(
    spec: &SpecNow,
    (features, at): (&SpecFeatures, usize),
    local: Option<&SpecLast>,
    runs: &[KeptRun],
    tree: &dyn Fn() -> Option<String>,
) -> StepResult {
    let feature = &features.0[at];
    let base = |(outcome, line): (Outcome, String)| StepResult {
        outcome,
        outcome_text: outcome.text().to_string(),
        line,
        spec: spec.path.clone(),
        spec_line: feature.line,
        feature: feature.shown(),
        ..StepResult::default()
    };
    // a run that ran no feature says so of each
    let of_none =
        |none: bool, problem: &str| (none && !problem.is_empty()).then(|| (Outcome::NotRun, problem.to_string()));
    let mut candidates: Vec<StepResult> = Vec::new();
    if let Some(local) = local {
        let of_run = |case: (Outcome, String), ran: &Ran| {
            let mut result = base(case);
            result.date = ran.millis();
            result.moqui = ran.moqui.clone();
            if ran.hash != spec.hash {
                result.about = About::OlderSpec;
                result.note = "older than the spec".to_string();
            }
            result
        };
        let rows = local.features.iter();
        let rows = rows
            .filter(|last| features.is_of(&last.came.name, feature))
            .map(|last| {
                // the problem is the last run's, not that of a row that ran before it
                let problem = if last.ran == local.ran { &local.problem } else { "" };
                of_run(case_of(&last.came, problem), &last.ran)
            });
        let none = || of_none(local.features.is_empty(), &local.problem).map(|case| of_run(case, &local.ran));
        let known = |result: &StepResult| local.whole || feature.is_plain() || result.outcome != Outcome::Passed;
        candidates.extend(deciding(rows).filter(known).or_else(none));
    }
    for run in runs {
        let Some(kept) = run.specs.specs.iter().find(|kept| kept.spec == spec.path) else {
            continue;
        };
        let rows = kept.features.iter();
        let rows = rows.filter(|came| features.is_of(&came.name, feature));
        let result = deciding(rows.map(|came| base(case_of(came, &kept.problem))))
            // of one that has rows only some may have run
            .filter(|result| !run.some || feature.is_plain() || result.outcome != Outcome::Passed)
            .or_else(|| of_none(kept.features.is_empty(), &kept.problem).map(base));
        let Some(mut result) = result else {
            continue;
        };
        // one about these files that is newer is there: this one would not show
        let newer = |had: &StepResult| had.about == About::These && had.date >= Some(run.ran);
        if candidates.iter().any(newer) {
            continue;
        }
        // the whole tree is compared only for a run that had this very spec
        let same_spec = kept.hash == spec.hash;
        let these = same_spec && tree().is_some_and(|tree| tree == run.tree);
        if !these && !run.own {
            continue;
        }
        let who = if run.clean { "a clean build" } else { "an agent's run" };
        result.note = match (these, same_spec) {
            (true, _) => who.to_string(),
            (false, true) => "an agent's copy".to_string(),
            (false, false) => "an agent's copy, with another text of the spec".to_string(),
        };
        result.about = if these { About::These } else { About::AgentCopy };
        result.date = Some(run.ran);
        result.moqui = run.specs.moqui.clone();
        candidates.push(result);
    }
    candidates
        .into_iter()
        .max_by_key(|result| (result.about == About::These, result.date))
        .unwrap_or_else(|| base((Outcome::NotRun, String::new())))
}

/// The result of each step that `spec` has a tag of, when no run loads it as it is now: not run, with why in the words of the
/// last run of this very text.
fn of_unread(spec: &SpecNow, local: Option<&SpecLast>) -> StepResult {
    let ran = local.filter(|local| local.ran.hash == spec.hash && !local.problem.is_empty());
    StepResult {
        outcome: Outcome::NotRun,
        outcome_text: Outcome::NotRun.text().to_string(),
        line: ran.map_or_else(|| "the spec does not load".to_string(), |local| local.problem.clone()),
        date: ran.and_then(|local| local.ran.millis()),
        moqui: ran.map(|local| local.ran.moqui.clone()).unwrap_or_default(),
        spec: spec.path.clone(),
        ..StepResult::default()
    }
}

/// The result of the step `reference` by the specs its scenario names: of its features the one that decides.
fn of_step<'a>(reference: &str, specs: impl Iterator<Item = &'a SpecRead>) -> StepResult {
    let results = specs.flat_map(|spec| {
        let (now, local) = (&spec.now, spec.local.as_ref());
        let places = now.tagged.get(reference);
        let unread = places.filter(|_| now.features.is_none()).map(|_| of_unread(now, local));
        let read = now.features.iter().zip(places).flat_map(move |(features, places)| {
            let each = places.iter();
            each.map(move |at| of_feature(now, (features, *at), local, &spec.runs, &*spec.tree))
        });
        unread.into_iter().chain(read)
    });
    deciding(results).unwrap_or_else(|| StepResult {
        outcome_text: Outcome::None.text().to_string(),
        ..StepResult::default()
    })
}

/// What answers the hash of a component's tree now, made out when it is first asked.
type TreeNow = Rc<dyn Fn() -> Option<String>>;

/// A spec with what is known of its runs.
struct SpecRead {
    now: SpecNow,
    local: Option<SpecLast>,
    runs: Rc<Vec<KeptRun>>,
    /// The hash of the component's tree now.
    tree: TreeNow,
}

/// How many of a scenario's steps came to what.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StepCounts {
    counts: [usize; 5],
    /// Those by the files that their result is about.
    about: [usize; 3],
    /// Those with a run that says something of them.
    ran: usize,
}

impl StepCounts {
    pub(crate) fn of<'r>(results: impl IntoIterator<Item = &'r StepResult>) -> Self {
        let mut counts = Self::default();
        for result in results {
            counts.counts[result.outcome as usize] += 1;
            counts.about[result.about as usize] += 1;
            counts.ran += usize::from(result.date.is_some());
        }
        counts
    }

    pub(crate) fn join(&mut self, other: &Self) {
        let mine = self.counts.iter_mut().chain(&mut self.about);
        for (count, more) in mine.zip(other.counts.iter().chain(&other.about)) {
            *count += more;
        }
        self.ran += other.ran;
    }

    /// [`Self::text`] when a run says something of any of them, else nothing.
    pub(crate) fn ran_text(&self) -> String {
        match self.ran {
            0 => String::new(),
            _ => self.text(),
        }
    }

    /// In words, the worst first, and how many are not about these files: "1 failed, 5 passed, 1 not run; 2 older than the
    /// spec". Empty when no step has a feature.
    pub(crate) fn text(&self) -> String {
        let order = [
            Outcome::Failed,
            Outcome::Passed,
            Outcome::Ignored,
            Outcome::NotRun,
            Outcome::None,
        ];
        if self.counts[Outcome::None as usize] == self.counts.iter().sum::<usize>() {
            return String::new();
        }
        let words = |counts: &mut dyn Iterator<Item = (usize, &str)>| {
            let each = counts.filter(|(count, _)| *count > 0);
            each.map(|(count, text)| format!("{count} {text}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut came = order.iter().map(|outcome| {
            let text = match outcome {
                Outcome::None => "with no feature",
                other => other.text(),
            };
            (self.counts[*outcome as usize], text)
        });
        let mut other = [
            (About::OlderSpec, "older than the spec"),
            (About::AgentCopy, "of an agent's copy"),
        ]
        .into_iter()
        .map(|(about, text)| (self.about[about as usize], text));
        match (words(&mut came), words(&mut other)) {
            (came, other) if other.is_empty() => came,
            (came, other) => format!("{came}; {other}"),
        }
    }
}

/// A step of a scenario with its result.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StepRun {
    /// The step's reference, its place among the live steps, and its text.
    pub reference: String,
    pub number: usize,
    pub text: String,
    /// The scenario's name, component and title.
    pub scenario: String,
    pub component: String,
    pub scenario_title: String,
    pub result: StepResult,
    /// Where the spec with the feature is, for its link: the root, and the path in it; empty for a step with no feature.
    pub root_id: String,
    pub spec_path: String,
}

// hemp: dev-aide:process/StepResults
/// The results of the specs, each component's runs and each spec read once a call.
pub(crate) struct Results<'a> {
    ec: &'a ExecutionContext,
    specs: RefCell<HashMap<String, Option<Rc<SpecRead>>>>,
    runs: RefCell<HashMap<String, Rc<Vec<KeptRun>>>>,
    trees: RefCell<HashMap<String, TreeNow>>,
}

impl<'a> Results<'a> {
    pub(crate) fn new(ec: &'a ExecutionContext) -> Self {
        Self {
            ec,
            specs: RefCell::default(),
            runs: RefCell::default(),
            trees: RefCell::default(),
        }
    }

    /// The spec at `path` in `component`, whose directory is `dir`; `None` for one that is not there.
    fn spec(&self, component: &str, dir: &Path, path: &str) -> Option<Rc<SpecRead>> {
        let name = format!("{component}/{path}");
        if let Some(known) = self.specs.borrow().get(&name) {
            return known.clone();
        }
        let read = std::fs::read_to_string(dir.join(path)).ok().map(|text| {
            let now = SpecNow::of(path, &text);
            Rc::new(SpecRead {
                local: results::read(self.ec.factory().runtime_dir(), &name),
                // one with no step's tag has no use for its runs
                runs: if now.tagged.is_empty() {
                    Rc::default()
                } else {
                    self.runs(component)
                },
                tree: self.tree(component),
                now,
            })
        });
        self.specs.borrow_mut().insert(name, read.clone());
        read
    }

    fn runs(&self, component: &str) -> Rc<Vec<KeptRun>> {
        let known = self.runs.borrow().get(component).cloned();
        known.unwrap_or_else(|| {
            let runs = Rc::new(kept_runs(self.ec, component));
            self.runs.borrow_mut().insert(component.to_string(), Rc::clone(&runs));
            runs
        })
    }

    /// What answers the hash of `component`'s tree now, made out when it is first asked.
    fn tree(&self, component: &str) -> TreeNow {
        let mut trees = self.trees.borrow_mut();
        let tree = trees.entry(component.to_string()).or_insert_with(|| {
            let known = OnceCell::new();
            let component = component.to_string();
            let factory = Arc::clone(self.ec.factory());
            Rc::new(move || known.get_or_init(|| shown_now(&factory, &component)).clone())
        });
        Rc::clone(tree)
    }

    /// The results of `steps`, references of a scenario of `component` that names the specs `specs` (index ids), in their order.
    /// The component's directory is `dir`.
    pub(crate) fn of_steps(&self, component: &str, dir: &Path, specs: &[String], steps: &[String]) -> Vec<StepResult> {
        let specs: Vec<Rc<SpecRead>> = specs
            .iter()
            .filter_map(|artifact| spec_path(artifact, component))
            .filter_map(|path| self.spec(component, dir, &path))
            .collect();
        let each = steps.iter();
        each.map(|step| of_step(step, specs.iter().map(Rc::as_ref))).collect()
    }

    /// The live steps of the scenario `name` of `set`, each with its result; none of a set that is not the server's own
    /// ([`shown_for`]).
    pub(crate) fn of_set(&self, set: &Set, name: &str, outline: &OutlineNode) -> Vec<StepRun> {
        if !shown_for(set) {
            return Vec::new();
        }
        let component = &set.component;
        let steps: Vec<&OutlineNode> = live_steps(outline).collect();
        let references: Vec<String> = steps
            .iter()
            .map(|step| format!("{component}:scenario/{name}#{}", step.attr("id").unwrap_or_default()))
            .collect();
        let results = self.of_steps(component, &set.component_dir(), &specs_of(outline), &references);
        let title = outline.attr("title").filter(|title| !title.is_empty()).unwrap_or(name);
        let each = steps.into_iter().zip(references).zip(results).enumerate();
        each.map(|(at, ((step, reference), result))| StepRun {
            reference,
            number: at + 1,
            text: child_text(step, "text"),
            scenario: name.to_string(),
            component: component.clone(),
            scenario_title: title.to_string(),
            root_id: set.root_id.clone(),
            spec_path: match (result.spec.as_str(), set.dir.as_str()) {
                ("", _) => String::new(),
                (spec, "") => spec.to_string(),
                (spec, dir) => format!("{dir}/{spec}"),
            },
            result,
        })
        .collect()
    }

    /// The steps that test each activity, by its present reference, of the scenarios of the sets in scope.
    pub(crate) fn by_activity(&self, catalog: &Catalog<'_>) -> HashMap<String, Vec<StepRun>> {
        let mut found: HashMap<String, Vec<StepRun>> = HashMap::new();
        for set in catalog.sets.iter().filter(|set| shown_for(set)) {
            for name in super::names_in(set, "scenario") {
                let Some(outline) = catalog.outline(&set.component, &format!("scenario/{name}.xml")) else {
                    continue;
                };
                let steps = self.of_set(set, &name, &outline);
                for (step, node) in steps.into_iter().zip(live_steps(&outline)) {
                    let tested: HashSet<String> = tests_of(node, &set.component)
                        .iter()
                        .map(|activity| catalog.present_text(activity))
                        .collect();
                    for activity in tested {
                        found.entry(activity).or_default().push(step.clone());
                    }
                }
            }
        }
        found
    }
}

/// The steps of a scenario that are not deleted.
fn live_steps(outline: &OutlineNode) -> impl Iterator<Item = &OutlineNode> {
    let steps = outline.children.iter().filter(|node| node.name == "step");
    steps.filter(|node| node.attr("removed") != Some("true"))
}

/// Whether results are shown for `set`: a local run is of the server's own files, and an agent's is compared with those, so
/// a set in a worktree has none.
pub(crate) fn shown_for(set: &Set) -> bool {
    set.indexed
}

/// How long the hash of a component's tree is remembered for the pages, so that opening several of them lists its files once.
const TREE_KNOWN: Duration = Duration::from_secs(5);

/// The hashes of the components' trees that the pages of this server asked for, each with when. A save, or a change that the
/// file watcher sees, forgets them all.
#[derive(Default)]
struct TreesKnown(Mutex<HashMap<String, (Instant, String)>>);

impl TreesKnown {
    fn of(factory: &Arc<ExecutionContextFactory>) -> Arc<Self> {
        factory.extension::<Self>(|factory| {
            moqui_devkit::on_reload(factory, |factory, _| lock(&Self::of(factory).0).clear());
            Self::default()
        })
    }

    /// The hash of `component`'s tree, by `make` when it is not known since `TREE_KNOWN` at most.
    fn hash(&self, component: &str, make: impl FnOnce() -> Option<String>) -> Option<String> {
        let known = lock(&self.0).get(component).cloned();
        if let Some((_, hash)) = known.filter(|(when, _)| when.elapsed() < TREE_KNOWN) {
            return Some(hash);
        }
        let asked = Instant::now();
        let hash = make()?;
        lock(&self.0).insert(component.to_string(), (asked, hash.clone()));
        Some(hash)
    }
}

/// [`now_of`] for a page, as it was a few seconds ago at most: never for a run or a landing.
fn shown_now(factory: &Arc<ExecutionContextFactory>, component: &str) -> Option<String> {
    TreesKnown::of(factory).hash(component, || now_of(component))
}

/// The hash of `component`'s tree as the server has it now; `None` when it cannot be made out, and an agent's result is of
/// another copy then.
fn now_of(component: &str) -> Option<String> {
    let made = ExecutionContext::with_current(|ec| {
        let context = Context::of(ec, Tier::View).map_err(|err| err.to_string())?;
        tree_now(&context, component)
    })?;
    made.map_err(|err| tracing::warn!("The files of {component} are not compared with an agent's runs: {err}"))
        .ok()
}

/// How a spec at `path` of `component` is run from the command line, `offline` for a client spec that needs no server.
pub(crate) fn command(component: &str, path: &str, offline: bool) -> String {
    let name = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".spec.js");
    let client = path.contains("/client/");
    let how = if path.starts_with("test/acceptance/") {
        format!("./moq accept {component}")
    } else if path.starts_with("test/proofs/") {
        format!("./moq test-client {component} --proofs --serve")
    } else if client && offline {
        format!("./moq test-client {component} --offline")
    } else if client {
        format!("./moq test-client {component} --serve")
    } else {
        format!("./moq test {component}")
    };
    format!("{how} --spec {name}")
}

/// "7 steps: 1 failed, 6 passed"; how many steps alone when none has a feature.
pub(crate) fn steps_text(steps: &[StepRun]) -> String {
    let counts = StepCounts::of(steps.iter().map(|step| &step.result));
    let count = plural(steps.len(), "step", "steps");
    match counts.text() {
        text if text.is_empty() => count,
        text => format!("{count}: {text}"),
    }
}

#[cfg(test)]
#[path = "results_tests.rs"]
mod tests;
