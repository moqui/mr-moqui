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

//! The derived state of an activity (plans/archive/Dev-HEMP.md §3.6, H10), the one rule the story rows
//! (`get#HempStory`), the Existing System screen (`get#HempAnalysis`) and the Overview's counts (`src/overview.rs`) all
//! read.
//!
//! - **Analysis**: not analysed, overlap, partial overlap, gap or no system interaction, as the analysis items naming
//!   the activity say. Of several, the one that says most of what is left to build: a partial overlap (an overlap
//!   with its gap described), then a gap, then an overlap, then no system interaction ([`States::analysis`]). An
//!   activity of a component that no analysis names is a gap (§7.1: a component built from scratch skips the
//!   analysis). "Overlap, broken" when a screen or service an overlap of that kind names is gone from the index.
//! - **Design**: a gap or partial overlap is designed when an outline element, a process outline or an interface
//!   designs it (a data statement alone does not), and implemented when each of those has an `implements` link to
//!   something there (a prototype is not an implementation).
//! - **Review**: the newest review item of the activity, the one of the round that started last (an activity may have
//!   items in two review files, a summary story's and its detailed story's), the later in file order of two rounds that
//!   started together: functionally supported, not supported or not applicable, and accepted when the Expert User
//!   accepted a supported or not applicable activity.
//! - **A high-level activity** has the least advanced state of its detailed story's activities, to any depth with a
//!   visited set; unknown when that story's component is not loaded or the story is not there.
//!
//! The optional links (an element's form, `code`), the tags and the commits never change a state: none is read here.
//! Without the index nothing built can be verified, and a link counts as written (as the Overview's joins do).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use moqui_devkit::hemp::pin::Said;
use serde::Serialize;

use super::read::Row;
use super::Set;
use crate::overview::{Activity, Analysed, HempSet, IndexJoins, Joins, Story};
use crate::workspace::Context;

/// An activity's derived state, least advanced first: the order is what "least advanced" of a high-level activity
/// compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub(crate) enum State {
    /// A high-level activity whose detailed story is in a component not loaded, or not there.
    Unknown,
    NotAnalysed,
    /// An overlap whose upstream screen or service is gone: to analyse again.
    OverlapBroken,
    /// Reviewed, and the implementation does not support it: to design or build again.
    NotSupported,
    Gap,
    PartialOverlap,
    Designed,
    Implemented,
    /// Supported by the existing system: nothing to build, ready for review as an implemented one is.
    Overlap,
    NoSystemInteraction,
    NotApplicable,
    Supported,
    Accepted,
}

impl State {
    /// Every state, least advanced first.
    pub(crate) const ALL: [State; 13] = [
        State::Unknown,
        State::NotAnalysed,
        State::OverlapBroken,
        State::NotSupported,
        State::Gap,
        State::PartialOverlap,
        State::Designed,
        State::Implemented,
        State::Overlap,
        State::NoSystemInteraction,
        State::NotApplicable,
        State::Supported,
        State::Accepted,
    ];

    /// The key a row and a filter carry (`not-analysed`).
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::NotAnalysed => "not-analysed",
            Self::OverlapBroken => "overlap-broken",
            Self::NotSupported => "not-supported",
            Self::Gap => "gap",
            Self::PartialOverlap => "partial-overlap",
            Self::Designed => "designed",
            Self::Implemented => "implemented",
            Self::Overlap => "overlap",
            Self::NoSystemInteraction => "no-system-interaction",
            Self::NotApplicable => "not-applicable",
            Self::Supported => "supported",
            Self::Accepted => "accepted",
        }
    }

    /// The words shown, the book's (H10).
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::NotAnalysed => "not analysed",
            Self::OverlapBroken => "overlap, broken",
            Self::NotSupported => "not supported",
            Self::Gap => "gap",
            Self::PartialOverlap => "partial overlap",
            Self::Designed => "designed",
            Self::Implemented => "implemented",
            Self::Overlap => "overlap",
            Self::NoSystemInteraction => "no system interaction",
            Self::NotApplicable => "not applicable",
            Self::Supported => "functionally supported",
            Self::Accepted => "accepted",
        }
    }

    /// The state of a key or its words, `None` for neither.
    pub(crate) fn parse(text: &str) -> Option<State> {
        let text = text.trim();
        Self::ALL
            .into_iter()
            .find(|state| state.key() == text || state.text() == text)
    }
}

/// Which of two analysis kinds naming one activity it takes: the higher (the module's rule).
fn precedence(kind: Analysed) -> u8 {
    match kind {
        Analysed::Partial => 3,
        Analysed::Gap => 2,
        Analysed::Overlap => 1,
        Analysed::NoSystem => 0,
    }
}

/// The newest review mark of an activity, with when its round started.
#[derive(Clone, Debug)]
struct Mark<'a> {
    support: String,
    accepted: bool,
    started: &'a str,
}

/// What the derived state reads of the sets loaded, by activity reference (with its component).
pub(crate) struct States<'a> {
    /// The components loaded: a detailed story in another is unknown.
    components: HashSet<&'a str>,
    /// Every live activity of the sets, by reference.
    activities: HashMap<&'a str, &'a Activity>,
    /// Each story's live activities, by the story's reference.
    stories: HashMap<&'a str, Vec<&'a Activity>>,
    /// Each analysed activity's kinds, each with whether an overlap's upstream artifact is gone.
    analysed: HashMap<&'a str, Vec<(Analysed, bool)>>,
    /// The components some analysis item names an activity of.
    with_analysis: HashSet<&'a str>,
    /// Each designed activity's designs (outlines, process outlines, interfaces), each with whether it is implemented.
    designs: HashMap<&'a str, Vec<bool>>,
    /// Each reviewed activity's newest mark.
    marks: HashMap<&'a str, Mark<'a>>,
    /// Each detailed story's least state once walked with no loop cutting it.
    memo: RefCell<HashMap<String, Option<State>>>,
}

/// The component of a qualified reference.
fn component_of(reference: &str) -> &str {
    reference.split_once(':').map_or("", |(component, _)| component)
}

impl<'a> States<'a> {
    /// The index ids the state asks the index about: what the designs implement and what the overlaps name.
    pub(crate) fn ids<'s>(sets: impl IntoIterator<Item = &'s HempSet>) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for set in sets {
            for outline in &set.outlines {
                ids.extend(outline.implements.iter().cloned());
            }
            for item in set.processes.iter().chain(&set.interfaces) {
                ids.extend(item.implements.iter().cloned());
            }
            for (_, item) in &set.analysis {
                ids.extend(item.existing.iter().cloned());
            }
        }
        ids
    }

    /// The states of the activities of `sets` (every set loaded: an item of any of them may name an activity of
    /// another); `existing` is which of [`States::ids`] the index has, `None` while it is not built.
    pub(crate) fn new(sets: impl IntoIterator<Item = &'a HempSet>, existing: Option<&BTreeSet<String>>) -> Self {
        let found = |id: &String| existing.is_none_or(|have| have.contains(id));
        let made = |ids: &[String]| ids.iter().any(found);
        let mut states = Self {
            components: HashSet::new(),
            activities: HashMap::new(),
            stories: HashMap::new(),
            analysed: HashMap::new(),
            with_analysis: HashSet::new(),
            designs: HashMap::new(),
            marks: HashMap::new(),
            memo: RefCell::new(HashMap::new()),
        };
        for set in sets {
            states.components.insert(set.component.as_str());
            for story in &set.stories {
                states
                    .stories
                    .insert(story.reference.as_str(), story.activities.iter().collect());
                for activity in &story.activities {
                    states.activities.insert(activity.reference.as_str(), activity);
                }
            }
            for (kind, item) in &set.analysis {
                let broken =
                    matches!(kind, Analysed::Overlap | Analysed::Partial) && item.existing.iter().any(|id| !found(id));
                for reference in &item.activities {
                    states.with_analysis.insert(component_of(reference));
                    states
                        .analysed
                        .entry(reference.as_str())
                        .or_default()
                        .push((*kind, broken));
                }
            }
            let outlines = set
                .outlines
                .iter()
                .map(|outline| (&outline.activities, made(&outline.implements)));
            let others = set
                .processes
                .iter()
                .chain(&set.interfaces)
                .map(|item| (&item.activities, made(&item.implements)));
            for (activities, implemented) in outlines.chain(others) {
                // one design naming an activity twice is one design of it
                let named: BTreeSet<&String> = activities.iter().collect();
                for reference in named {
                    states.designs.entry(reference.as_str()).or_default().push(implemented);
                }
            }
            // one activity may be reviewed in two files (a high-level story's round has items for its detailed
            // stories' activities): the round that started last decides, then the later in file order (ISO-8601
            // times compare as text)
            for review in &set.reviews {
                for reference in &review.activities {
                    let newer = states
                        .marks
                        .get(reference.as_str())
                        .is_none_or(|kept| review.started.as_str() >= kept.started);
                    if newer {
                        states.marks.insert(
                            reference.as_str(),
                            Mark {
                                support: review.support.clone(),
                                accepted: review.accepted,
                                started: review.started.as_str(),
                            },
                        );
                    }
                }
            }
        }
        states
    }

    /// The analysis of the activity `reference`: the kind its analysis items say (the precedence above), a gap when no
    /// analysis names an activity of its component, `None` when it is not analysed; with whether it is broken (an
    /// overlap of the kind taken names something gone).
    pub(crate) fn analysis(&self, reference: &str) -> Option<(Analysed, bool)> {
        match self.analysed.get(reference) {
            Some(kinds) => {
                let kind = kinds
                    .iter()
                    .map(|(kind, _)| *kind)
                    .max_by_key(|kind| precedence(*kind))?;
                let broken = kinds.iter().any(|(other, broken)| *other == kind && *broken);
                Some((kind, broken))
            }
            None if !self.with_analysis.contains(component_of(reference)) => Some((Analysed::Gap, false)),
            None => None,
        }
    }

    // hemp: dev-aide:outline/ExistingSystem dev-aide:process/DerivedState
    /// The derived state of the activity `reference` (with its component): for a high-level activity the least of its
    /// detailed story's.
    pub(crate) fn of(&self, reference: &str) -> State {
        self.walk(reference, &mut Vec::new()).0
    }

    /// The state of the activity `reference` reached by the detailed stories `path`, and whether a loop back into
    /// `path` cut the walk below it (such a result depends on the path and is not kept).
    fn walk(&self, reference: &str, path: &mut Vec<String>) -> (State, bool) {
        let own = self.own(reference);
        match self
            .activities
            .get(reference)
            .and_then(|activity| activity.detail.as_deref())
        {
            Some(detail) => {
                let (least, cut) = self.story(detail, path);
                (least.unwrap_or(own), cut)
            }
            None => (own, false),
        }
    }

    /// The least state of the detailed story `detail`'s live activities (`None` for a story with none, whose
    /// high-level activity keeps its own), unknown when its component is not loaded or it is not there; with whether a
    /// loop cut it. The visited set is the path from the activity asked about: a loop of detail links can arrive by a
    /// merge (§3.5), and a story reached twice by other ways is the same story both times. A story's result that no
    /// loop cut is kept, so each story is walked once.
    fn story(&self, detail: &str, path: &mut Vec<String>) -> (Option<State>, bool) {
        if path.iter().any(|on_way| on_way == detail) {
            return (None, true);
        }
        if let Some(kept) = self.memo.borrow().get(detail) {
            return (*kept, false);
        }
        if !self.components.contains(component_of(detail)) {
            return (Some(State::Unknown), false);
        }
        let Some(activities) = self.stories.get(detail) else {
            return (Some(State::Unknown), false);
        };
        path.push(detail.to_string());
        let mut least: Option<State> = None;
        let mut cut = false;
        for activity in activities {
            let (state, below) = self.walk(&activity.reference, path);
            cut |= below;
            least = Some(least.map_or(state, |least| least.min(state)));
        }
        path.pop();
        if !cut {
            self.memo.borrow_mut().insert(detail.to_string(), least);
        }
        (least, cut)
    }

    /// The state of an activity by its own analysis, designs and review.
    fn own(&self, reference: &str) -> State {
        if let Some(mark) = self.marks.get(reference) {
            match (mark.support.as_str(), mark.accepted) {
                ("not-supported", _) => return State::NotSupported,
                ("supported" | "not-applicable" | "", true) => return State::Accepted,
                ("supported", false) => return State::Supported,
                ("not-applicable", false) => return State::NotApplicable,
                _ => {}
            }
        }
        match self.analysis(reference) {
            None => State::NotAnalysed,
            Some((_, true)) => State::OverlapBroken,
            Some((Analysed::Overlap, false)) => State::Overlap,
            Some((Analysed::NoSystem, false)) => State::NoSystemInteraction,
            Some((kind @ (Analysed::Gap | Analysed::Partial), false)) => match self.designs.get(reference) {
                Some(designs) if designs.iter().all(|implemented| *implemented) => State::Implemented,
                Some(_) => State::Designed,
                None if kind == Analysed::Gap => State::Gap,
                None => State::PartialOverlap,
            },
        }
    }
}

/// The sets the state of a service's rows reads: each of `scope` (the sets a reference reaches, [`super::scope`]) read
/// from its files as the Overview reads them, its links by present references ([`super::present`]), and which of their [`States::ids`] the index has (`None` while it is not
/// built). `given` is a story the caller parsed already for its rows (with [`story_of_rows`]), taken instead of reading
/// its file again.
pub(crate) fn load(
    context: &Context,
    scope: &[Set],
    given: Option<&Story>,
) -> (Vec<HempSet>, Option<BTreeSet<String>>) {
    let mut sets: Vec<HempSet> = scope
        .iter()
        .map(|set| crate::overview::read_set_with(&set.component, &set.component_dir(), given))
        .collect();
    super::present::resolve(&mut sets);
    let joins = IndexJoins {
        factory: &context.factory,
        ran: None,
    };
    let existing = joins.existing(&States::ids(&sets));
    (sets, existing)
}

/// The story `path` (`story/Fulfil.xml`) of `component` as the state reads it, from its rows as a service read them:
/// each live activity with an id, its actors and its detailed story with its component. `was` is the story's as written.
pub(crate) fn story_of_rows(component: &str, path: &str, was: &str, rows: &[Row]) -> Story {
    let reference = format!("{component}:{}", super::file_ref(path));
    Story {
        was: was.to_string(),
        known: rows
            .iter()
            .filter(|row| row.kind == "activity" && !row.id.is_empty())
            .map(|row| (row.id.clone(), row.was.clone()))
            .collect(),
        activities: rows
            .iter()
            .filter(|row| row.kind == "activity" && !row.removed && !row.id.is_empty())
            .map(|row| Activity {
                reference: format!("{reference}#{}", row.id),
                actors: row.actors.split_whitespace().map(str::to_string).collect(),
                detail: Some(row.detail_reference.clone()).filter(|detail| !detail.is_empty()),
                pin: Said::new(&row.actors, &row.condition, &row.action).pin(),
            })
            .collect(),
        reference,
        ..Story::default()
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
