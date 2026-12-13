//! The spans of one trace that wait for its root to decide whether the trace is kept, at most tail-trace-spans of
//! them: the tail under a root open on its thread (`sdk.rs`) and the export worker's buffer of each trace (`worker`).
//! It counts each span it drops, which the kept root records (`moqui.trace.dropped_spans`).
//!
//! Spans end children first, so a buffer kept in end order fills with leaves, and a long run's parents (the service
//! frame, its transactions) end when it is full. Full, a buffer makes room by dropping held leaves (spans no other held
//! span names as their parent), oldest first, for a newcomer that is the parent of a held span or is important (one
//! that failed, or a slow artifact hit). Dropping a leaf leaves no span without its parent, and admitting a parent gives
//! its children theirs, so the spans exported have no orphans the buffer made. An ordinary newcomer that is no held
//! span's parent is dropped (MON-UI-003).
//!
//! Which leaves may go, oldest first: ordinary leaves that are not the newcomer's children, then its ordinary
//! children while one of them stays held (it is admitted for them, so it never takes its only child's place), then,
//! for a parent of held spans only, important leaves that are not its children, since keeping the tree beats keeping a
//! leaf; but never the last important span for an ordinary parent, since that span is what keeps the trace. When the
//! leaves that may go do not make room (the export worker's byte budget may want more than one), nothing held is
//! dropped and the newcomer is, a parent too: a few orphans remain possible there.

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

/// A held span with what the buffer reads of it, read once when it is added.
struct Held<T: Waiting> {
    span: T,
    id: T::Id,
    parent: Option<T::Id>,
    important: bool,
}

pub(super) struct TraceBuffer<T: Waiting> {
    spans: Vec<Held<T>>,
    /// How many of `spans` are important.
    important: usize,
    /// How many held spans name each id as their parent: a held span whose id is not here is a leaf.
    children: HashMap<T::Id, usize>,
    dropped: u64,
}

impl<T: Waiting> Default for TraceBuffer<T> {
    fn default() -> Self {
        Self {
            spans: Vec::new(),
            important: 0,
            children: HashMap::new(),
            dropped: 0,
        }
    }
}

impl<T: Waiting> TraceBuffer<T> {
    /// Hold `span` when there is `room` for one more. With none, a newcomer that is the parent of a held span, or is
    /// important, takes the place of held leaves (the module doc), as many as `fits` asks for: it is called with each
    /// leaf in the order they would go, and says whether the newcomer fits once that one and those before it are gone.
    /// When the leaves that may go do not make it fit, nothing held is dropped and the newcomer is.
    pub(super) fn add(&mut self, span: T, room: bool, mut fits: impl FnMut(&T) -> bool) -> Added<T> {
        let held = Held {
            id: span.span_id(),
            parent: span.parent_id(),
            important: span.important(),
            span,
        };
        if room {
            self.hold(held);
            return Added::Held;
        }
        let is_parent = self.children.contains_key(&held.id);
        if !held.important && !is_parent {
            self.dropped += 1;
            return Added::Dropped;
        }
        // an ordinary parent leaves the trace one important span, the one that keeps it
        let important_spare = if held.important {
            self.important
        } else {
            self.important.saturating_sub(1)
        };
        // the newcomer's own children may go while one of them stays: it is admitted for them
        let mut children_left = self.children.get(&held.id).copied().unwrap_or(0);
        let mut important_taken = 0;
        let mut chosen = Vec::new();
        let mut fitted = false;
        // ordinary leaves not its children, then ordinary children, then (for a parent) important leaves not its
        // children; each pass oldest first
        'passes: for (important, child) in [(false, false), (false, true), (true, false)] {
            if important && !is_parent {
                break;
            }
            for (at, candidate) in self.spans.iter().enumerate() {
                let is_child = candidate.parent.as_ref() == Some(&held.id);
                if candidate.important != important || is_child != child || self.children.contains_key(&candidate.id) {
                    continue;
                }
                if child {
                    if children_left <= 1 {
                        continue 'passes;
                    }
                    children_left -= 1;
                }
                if important {
                    if important_taken >= important_spare {
                        break 'passes;
                    }
                    important_taken += 1;
                }
                chosen.push(at);
                if fits(&candidate.span) {
                    fitted = true;
                    break 'passes;
                }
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
        self.hold(held);
        Added::Replaced(evicted)
    }

    fn hold(&mut self, held: Held<T>) {
        self.important += usize::from(held.important);
        if let Some(parent) = &held.parent {
            *self.children.entry(parent.clone()).or_insert(0) += 1;
        }
        self.spans.push(held);
    }

    /// Take the held span at `at` out, with its count as a child.
    fn release(&mut self, at: usize) -> T {
        let held = self.spans.remove(at);
        self.important -= usize::from(held.important);
        if let Some(parent) = &held.parent {
            if let Some(count) = self.children.get_mut(parent) {
                *count -= 1;
                if *count == 0 {
                    self.children.remove(parent);
                }
            }
        }
        held.span
    }

    pub(super) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(super) fn spans(&self) -> impl ExactSizeIterator<Item = &T> {
        self.spans.iter().map(|held| &held.span)
    }

    pub(super) fn has_important(&self) -> bool {
        self.important > 0
    }

    /// The spans dropped so far.
    pub(super) fn dropped(&self) -> u64 {
        self.dropped
    }

    pub(super) fn into_spans(self) -> Vec<T> {
        self.spans.into_iter().map(|held| held.span).collect()
    }
}

#[cfg(test)]
#[path = "tail_tests.rs"]
mod tests;
