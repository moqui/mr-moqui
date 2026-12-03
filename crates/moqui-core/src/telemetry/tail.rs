//! The spans of one trace that wait for its root to decide whether the trace is kept, at most tail-trace-spans of
//! them: the tail under a root open on its thread (`sdk.rs`) and the export worker's buffer of each trace (`worker`).
//! It counts each span it drops, which the kept root records (`moqui.trace.dropped_spans`).
//!
//! Spans end children first, so a buffer kept in end order fills with leaves, and a long run's parents (the service
//! frame, its transactions) end when it is full. Full, a buffer makes room by dropping a held leaf (a span no other
//! held span names as its parent), ordinary before important (one that failed, or a slow artifact hit), oldest first,
//! for a newcomer that is the parent of a held span or is important. Dropping a leaf leaves no span without its
//! parent, and admitting a parent gives its children theirs, so the spans exported have no orphans the buffer made. An
//! ordinary newcomer that is no held span's parent is dropped. An ordinary newcomer never takes an important leaf's
//! place, and an important one only when it is the parent of a held span (MON-UI-003).

use std::collections::HashMap;
use std::hash::Hash;

/// A span as a trace buffer holds it.
pub(super) trait Waiting {
    /// A span id, as the span and its parent name it.
    type Id: Hash + Eq + Clone;
    /// It failed or was a slow artifact hit: it keeps its trace, and a full buffer makes room for it.
    fn important(&self) -> bool;
    /// Its own id.
    fn span_id(&self) -> Self::Id;
    /// Its parent's id; None for a root.
    fn parent_id(&self) -> Option<Self::Id>;
}

/// What [`TraceBuffer::add`] did with a span.
pub(super) enum Added<T> {
    Held,
    /// The buffer was full and the span was dropped.
    Dropped,
    /// The span took the place of these held leaves, which were dropped.
    Replaced(Vec<T>),
}

pub(super) struct TraceBuffer<T: Waiting> {
    spans: Vec<T>,
    /// How many of `spans` are not important.
    ordinary: usize,
    /// How many held spans name each id as their parent: a held span whose id is not here is a leaf.
    children: HashMap<T::Id, usize>,
    dropped: u64,
}

impl<T: Waiting> Default for TraceBuffer<T> {
    fn default() -> Self {
        Self {
            spans: Vec::new(),
            ordinary: 0,
            children: HashMap::new(),
            dropped: 0,
        }
    }
}

impl<T: Waiting> TraceBuffer<T> {
    /// Hold `span` when there is `room` for one more. With none, a newcomer that is the parent of a held span, or is
    /// important, takes the place of held leaves (the module doc), as many as `fits` asks for: it is called with each
    /// leaf in the order they would go, and says whether the newcomer fits once that one and those before it are gone.
    /// When no set of leaves makes it fit, nothing held is dropped and the newcomer is.
    pub(super) fn add(&mut self, span: T, room: bool, mut fits: impl FnMut(&T) -> bool) -> Added<T> {
        if room {
            self.hold(span);
            return Added::Held;
        }
        let important = span.important();
        let parent = self.children.contains_key(&span.span_id());
        if !important && !parent {
            self.dropped += 1;
            return Added::Dropped;
        }
        // An important leaf goes only for an important parent of a held span.
        let may_take_important = important && parent;
        let leaves: Vec<usize> = (0..self.spans.len())
            .filter(|&at| !self.children.contains_key(&self.spans[at].span_id()))
            .collect();
        let ordinary_leaves = leaves.iter().copied().filter(|&at| !self.spans[at].important());
        let important_leaves = leaves
            .iter()
            .copied()
            .filter(|&at| may_take_important && self.spans[at].important());
        let mut chosen = Vec::new();
        let mut fitted = false;
        for at in ordinary_leaves.chain(important_leaves) {
            chosen.push(at);
            if fits(&self.spans[at]) {
                fitted = true;
                break;
            }
        }
        if !fitted {
            self.dropped += 1;
            return Added::Dropped;
        }
        // from the back, so the indexes left stay right
        chosen.sort_unstable();
        let mut evicted: Vec<T> = chosen.iter().rev().map(|&at| self.release(at)).collect();
        evicted.reverse();
        self.dropped += evicted.len() as u64;
        self.hold(span);
        Added::Replaced(evicted)
    }

    fn hold(&mut self, span: T) {
        self.ordinary += usize::from(!span.important());
        if let Some(parent) = span.parent_id() {
            *self.children.entry(parent).or_insert(0) += 1;
        }
        self.spans.push(span);
    }

    /// Take the held span at `at` out, with its count as a child.
    fn release(&mut self, at: usize) -> T {
        let span = self.spans.remove(at);
        self.ordinary -= usize::from(!span.important());
        if let Some(parent) = span.parent_id() {
            if let Some(count) = self.children.get_mut(&parent) {
                *count -= 1;
                if *count == 0 {
                    self.children.remove(&parent);
                }
            }
        }
        span
    }

    pub(super) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(super) fn spans(&self) -> &[T] {
        &self.spans
    }

    pub(super) fn has_important(&self) -> bool {
        self.ordinary < self.spans.len()
    }

    /// The spans dropped so far.
    pub(super) fn dropped(&self) -> u64 {
        self.dropped
    }

    pub(super) fn into_spans(self) -> Vec<T> {
        self.spans
    }
}

#[cfg(test)]
#[path = "tail_tests.rs"]
mod tests;
