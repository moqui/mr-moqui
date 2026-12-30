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

//! Stack of maps for variable scope. No script engine.
//!
//! One frame is always present. Popping that frame is an error. Get walks from
//! the top down. Put writes the top map, creating it on the first write.
//! The shared map is not part of get. When `include_context` is set, the key
//! `context` is reserved and get reports [`Lookup::Context`].

use std::cell::RefCell;
use std::collections::HashSet;
use std::iter::once;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::error::Error;
use crate::object::{java_equals, Value};

pub type Frame = Rc<RefCell<crate::object::ValueMap>>;

/// What [`ContextStack::get`] found.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Missing,
    Value(Value),
    Context,
}

/// The frames of one context: the top one, and those below it root first. A frame is `None` until something is put
/// in it.
#[derive(Clone)]
struct Saved {
    top: Option<Frame>,
    below: Vec<Option<Frame>>,
}

/// A context stack. It is not `Sync`: one execution context owns it.
pub struct ContextStack {
    top: Option<Frame>,
    below: Vec<Option<Frame>>,
    shared: Frame,
    saved: Vec<Saved>,
    include_context: bool,
    /// The frames that hold a request's own values ([`Self::push_request`]), the last pushed last.
    requests: Vec<Frame>,
    /// The frames that hold a row ([`Self::push_row`], true) or a form's record ([`Self::push_record`]), the last pushed last.
    rows: Vec<(Frame, bool)>,
}

impl ContextStack {
    pub fn new() -> Self {
        Self::with_include_context(true)
    }

    pub fn with_include_context(include_context: bool) -> Self {
        Self {
            top: None,
            below: Vec::new(),
            shared: Frame::default(),
            saved: Vec::new(),
            include_context,
            requests: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// The entries of the top frame only, the map the last [`Self::push`] began.
    pub fn top_entries(&self) -> crate::object::ValueMap {
        self.top
            .as_ref()
            .map(|frame| frame.borrow().clone())
            .unwrap_or_default()
    }

    /// The shared map. Lookups do not read it.
    pub fn shared_map(&self) -> Frame {
        Rc::clone(&self.shared)
    }

    pub fn push(&mut self) {
        self.below.push(self.top.take());
    }

    pub fn push_map(&mut self, map: Frame) -> Result<(), Error> {
        if self.include_context && map.borrow().contains_key("context") {
            return Err(Error::new("cannot push a map containing key 'context'"));
        }
        self.below.push(self.top.replace(map));
        Ok(())
    }

    pub fn push_entries(&mut self, map: crate::object::ValueMap) -> Result<(), Error> {
        self.push_map(Rc::new(RefCell::new(map)))
    }

    /// Push `map` as a request's own values: a name that resolves to them is one nothing has set since
    /// ([`Self::from_request`]). What runs for the request puts its names in a frame pushed on this one.
    pub fn push_request(&mut self, map: crate::object::ValueMap) -> Result<(), Error> {
        let frame = Rc::new(RefCell::new(map));
        self.push_map(Rc::clone(&frame))?;
        self.requests.push(frame);
        Ok(())
    }

    /// Whether `key` still holds the request's own value: the nearest frame that holds it is one of
    /// [`Self::push_request`].
    pub fn from_request(&self, key: &str) -> bool {
        !self.requests.is_empty()
            && self
                .top_down()
                .find(|frame| frame.borrow().contains_key(key))
                .is_some_and(|frame| self.is_request(frame))
    }

    /// The names that still hold the request's own values.
    pub fn request_names(&self) -> Vec<String> {
        if self.requests.is_empty() {
            return Vec::new();
        }
        self.top_down()
            .filter(|frame| self.is_request(frame))
            .flat_map(|frame| frame.borrow().keys().cloned().collect::<Vec<_>>())
            .filter(|key| self.from_request(key))
            .collect()
    }

    /// Push `map` as a row's: a list's row, an entry of an iteration. What it and the frames above it hold is the row's and
    /// not the page's around it ([`Self::from_row`]).
    pub fn push_row(&mut self, map: crate::object::ValueMap) -> Result<(), Error> {
        self.push_row_frame(map, true)
    }

    /// Push `map` as the record of a form, in a row or not: what it holds is not the page's either, but the form is in no row
    /// for it ([`Self::in_row`]).
    pub fn push_record(&mut self, map: crate::object::ValueMap) -> Result<(), Error> {
        self.push_row_frame(map, false)
    }

    fn push_row_frame(&mut self, map: crate::object::ValueMap, row: bool) -> Result<(), Error> {
        let frame = Rc::new(RefCell::new(map));
        self.push_map(Rc::clone(&frame))?;
        self.rows.push((frame, row));
        Ok(())
    }

    /// Whether the current context has a frame of [`Self::push_row`].
    pub fn in_row(&self) -> bool {
        self.rows.iter().any(|(_, row)| *row)
            && self
                .top_down()
                .any(|frame| self.rows.iter().any(|(row, is_row)| *is_row && Rc::ptr_eq(row, frame)))
    }

    /// Whether the current context has a frame of [`Self::push_row`] or of [`Self::push_record`].
    pub fn in_record(&self) -> bool {
        !self.rows.is_empty() && self.top_down().any(|frame| self.is_row(frame))
    }

    /// Whether `key` is a row's or a form's record's: the nearest frame that holds it is one of [`Self::push_row`] or
    /// [`Self::push_record`], or above one.
    pub fn from_row(&self, key: &str) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let mut frames = self.top_down();
        frames
            .by_ref()
            .find(|frame| frame.borrow().contains_key(key))
            .is_some_and(|frame| self.is_row(frame) || frames.any(|below| self.is_row(below)))
    }

    fn is_row(&self, frame: &Frame) -> bool {
        self.rows.iter().any(|(row, _)| Rc::ptr_eq(row, frame))
    }

    fn is_request(&self, frame: &Frame) -> bool {
        self.requests.iter().any(|request| Rc::ptr_eq(request, frame))
    }

    /// Remove the top frame. The last frame cannot be popped.
    pub fn pop(&mut self) -> Result<Option<Frame>, Error> {
        let Some(next) = self.below.pop() else {
            return Err(Error::new("ContextStack is empty, cannot pop the context"));
        };
        let popped = std::mem::replace(&mut self.top, next);
        if let (Some(frame), Some(request)) = (&popped, self.requests.last()) {
            if Rc::ptr_eq(frame, request) {
                self.requests.pop();
            }
        }
        if let (Some(frame), Some((row, _))) = (&popped, self.rows.last()) {
            if Rc::ptr_eq(frame, row) {
                self.rows.pop();
            }
        }
        Ok(popped)
    }

    /// The saved contexts and the frames pushed on the current one: a mark for [`Self::truncate`].
    pub fn depth(&self) -> (usize, usize) {
        (self.saved.len(), self.below.len())
    }

    /// Pop the frames pushed on the current context since `depth` was read. Nothing changes when a different context
    /// is current than then.
    pub fn truncate(&mut self, depth: (usize, usize)) {
        let (saved, below) = depth;
        if self.saved.len() != saved {
            return;
        }
        while self.below.len() > below && self.pop().is_ok() {}
    }

    /// Save the whole stack and start an isolated empty one.
    pub fn push_context(&mut self) {
        self.saved.push(Saved {
            top: self.top.take(),
            below: std::mem::take(&mut self.below),
        });
    }

    pub fn pop_context(&mut self) -> Result<(), Error> {
        let Some(saved) = self.saved.pop() else {
            return Err(Error::new("cannot pop context, no context pushed"));
        };
        self.top = saved.top;
        self.below = saved.below;
        Ok(())
    }

    pub fn add_root_map(&mut self, map: Frame) -> Result<(), Error> {
        if self.include_context && map.borrow().contains_key("context") {
            return Err(Error::new("cannot push a map containing key 'context'"));
        }
        self.below.insert(0, Some(map));
        Ok(())
    }

    pub fn root_map(&self) -> Option<Frame> {
        self.below.first().unwrap_or(&self.top).clone()
    }

    pub fn get(&self, key: &str) -> Lookup {
        if let Some(value) = self.with_value(key, Value::clone) {
            return Lookup::Value(value);
        }
        if self.include_context && key == "context" {
            Lookup::Context
        } else {
            Lookup::Missing
        }
    }

    /// `read` of the value `key` resolves to, in place without the copy [`Self::get`] makes. `None` when no frame holds
    /// it (`context`, or a missing name). The stack stays borrowed while `read` runs.
    pub fn with_value<R>(&self, key: &str, read: impl FnOnce(&Value) -> R) -> Option<R> {
        for frame in self.top_down() {
            if let Some(found) = frame.borrow().get(key) {
                return Some(read(found));
            }
        }
        None
    }

    /// Whether `key` resolves to a value equal to `value`, compared in place without the copy [`Self::get`] makes.
    pub fn holds(&self, key: &str, value: &Value) -> bool {
        self.with_value(key, |found| found == value).unwrap_or(false)
    }

    pub fn put(&mut self, key: impl Into<String> + AsRef<str>, value: Value) -> Result<Option<Value>, Error> {
        if self.include_context && key.as_ref() == "context" {
            return Err(Error::new("cannot put with key 'context'"));
        }
        let mut frame = self.top_frame().borrow_mut();
        // A name the frame has already is replaced in place, with no new key.
        if let Some(slot) = frame.get_mut(key.as_ref()) {
            return Ok(Some(std::mem::replace(slot, value)));
        }
        Ok(frame.insert(key.into(), value))
    }

    /// Replace `key` in the nearest frame that holds it, so a callee's change to a caller's
    /// list stays with the caller. Returns false and stores nothing when no frame holds it.
    pub fn put_existing(&mut self, key: &str, value: Value) -> bool {
        self.replace_existing(key, value).is_ok()
    }

    /// [`Self::put_existing`], giving `value` back when no frame holds `key`.
    fn replace_existing(&mut self, key: &str, value: Value) -> Result<(), Value> {
        for frame in self.top_down() {
            if let Some(slot) = frame.borrow_mut().get_mut(key) {
                *slot = value;
                return Ok(());
            }
        }
        Err(value)
    }

    /// Replace `key` in the nearest frame that holds it ([`Self::put_existing`]), else put it in the top frame.
    pub fn put_nearest(&mut self, key: &str, value: Value) -> Result<(), Error> {
        match self.replace_existing(key, value) {
            Ok(()) => Ok(()),
            Err(value) => self.put(key, value).map(|_| ()),
        }
    }

    /// The value of `key`, moved out of the top frame when that frame holds it and nothing else shares the frame (a
    /// frame about to be dropped: a service's results); else a copy, as [`Self::get`] gives.
    pub fn take(&mut self, key: &str) -> Option<Value> {
        if let Some(frame) = self.top.as_ref().filter(|frame| Rc::strong_count(frame) == 1) {
            if let Some(value) = frame.borrow_mut().swap_remove(key) {
                return Some(value);
            }
        }
        match self.get(key) {
            Lookup::Value(value) => Some(value),
            Lookup::Missing | Lookup::Context => None,
        }
    }

    /// Remove `key` from the top frame, and from the request's own values when they are the frame below it.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let removed = self.top.as_ref().and_then(|frame| frame.borrow_mut().shift_remove(key));
        let request = self
            .below
            .last()
            .and_then(Option::as_ref)
            .filter(|frame| self.is_request(frame));
        let below = request.and_then(|frame| frame.borrow_mut().shift_remove(key));
        removed.or(below)
    }

    pub fn put_all(&mut self, map: &crate::object::ValueMap) -> Result<(), Error> {
        if self.include_context && map.contains_key("context") {
            return Err(Error::new("cannot push a map containing key 'context'"));
        }
        self.top_frame()
            .borrow_mut()
            .extend(map.iter().map(|(key, value)| (key.clone(), value.clone())));
        Ok(())
    }

    pub fn clear(&mut self) {
        if let Some(frame) = &self.top {
            frame.borrow_mut().clear();
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.top_down().any(|frame| frame.borrow().contains_key(key))
    }

    pub fn contains_value(&self, value: &Value) -> bool {
        let mut seen = HashSet::new();
        for frame in self.top_down() {
            for (key, entry) in frame.borrow().iter() {
                if !seen.insert(key.clone()) {
                    continue;
                }
                if java_equals(entry, value) {
                    return true;
                }
            }
        }
        false
    }

    pub fn is_empty(&self) -> bool {
        self.top_down().all(|frame| frame.borrow().is_empty())
    }

    pub fn len(&self) -> usize {
        self.key_set().len()
    }

    pub fn key_set(&self) -> HashSet<String> {
        let mut keys = HashSet::new();
        for frame in self.top_down() {
            for key in frame.borrow().keys() {
                keys.insert(key.clone());
            }
        }
        keys
    }

    /// The visible keys in the order of [`Self::combined_map`], without copying the values.
    pub fn combined_keys(&self) -> Vec<String> {
        let mut keys = IndexMap::new();
        for frame in self.root_first() {
            for key in frame.borrow().keys() {
                keys.insert(key.clone(), ());
            }
        }
        keys.into_keys().collect()
    }

    /// Root first, so a higher frame overrides a lower one.
    pub fn combined_map(&self) -> crate::object::ValueMap {
        let mut combined = IndexMap::default();
        for frame in self.root_first() {
            for (key, value) in frame.borrow().iter() {
                combined.insert(key.clone(), value.clone());
            }
        }
        combined
    }

    /// Shallow copy: the frame maps are shared, the shared map is copied.
    pub fn clone_stack(&self) -> Self {
        Self {
            top: self.top.clone(),
            below: self.below.clone(),
            shared: Rc::new(RefCell::new(self.shared.borrow().clone())),
            saved: self.saved.clone(),
            include_context: self.include_context,
            requests: self.requests.clone(),
            rows: self.rows.clone(),
        }
    }

    /// The frames that hold something, from the top down: the order of a lookup.
    fn top_down(&self) -> impl Iterator<Item = &Frame> {
        once(&self.top).chain(self.below.iter().rev()).flatten()
    }

    /// The frames that hold something, root first.
    fn root_first(&self) -> impl Iterator<Item = &Frame> {
        self.below.iter().chain(once(&self.top)).flatten()
    }

    /// The top frame, made on the first write.
    fn top_frame(&mut self) -> &Frame {
        self.top.get_or_insert_with(Frame::default)
    }
}

impl Default for ContextStack {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_shadows_and_explicit_null_stays_visible() {
        let mut stack = ContextStack::new();
        stack.put("a", Value::string("root")).unwrap();
        stack.push();
        stack.put("a", Value::Null).unwrap();
        assert_eq!(stack.get("a"), Lookup::Value(Value::Null));
        assert!(stack.contains_key("a"));
        stack.pop().unwrap();
        assert_eq!(stack.get("a"), Lookup::Value(Value::string("root")));
        assert!(stack.pop().is_err());
    }

    #[test]
    fn take_moves_out_of_an_unshared_top_frame_and_copies_otherwise() {
        let mut stack = ContextStack::new();
        stack.put("below", Value::string("kept")).unwrap();
        stack.push();
        stack.put("out", Value::string("moved")).unwrap();
        assert_eq!(stack.take("out"), Some(Value::string("moved")));
        assert_eq!(stack.get("out"), Lookup::Missing);
        // in a frame below: copied, and still there
        assert_eq!(stack.take("below"), Some(Value::string("kept")));
        assert_eq!(stack.get("below"), Lookup::Value(Value::string("kept")));
        // a top frame someone else holds keeps its values
        let frame = Frame::default();
        stack.push_map(Rc::clone(&frame)).unwrap();
        stack.put("shared", Value::I32(1)).unwrap();
        assert_eq!(stack.take("shared"), Some(Value::I32(1)));
        assert_eq!(frame.borrow().get("shared"), Some(&Value::I32(1)));
        assert_eq!(stack.take("missing"), None);
    }

    #[test]
    fn a_name_is_the_requests_until_something_sets_it() {
        let mut stack = ContextStack::new();
        let mut sent = IndexMap::default();
        sent.insert("orderId".to_string(), Value::string("10"));
        sent.insert("rows".to_string(), Value::I32(1));
        stack.push_request(sent).unwrap();
        stack.push();
        assert!(stack.from_request("orderId") && !stack.from_request("missing"));
        stack.put("orderId", Value::string("10")).unwrap();
        assert!(!stack.from_request("orderId"));
        // changed where it is, it is still the request's
        stack.put_nearest("rows", Value::I32(2)).unwrap();
        assert_eq!(stack.request_names(), ["rows"]);
        // a context of its own has none
        stack.push_context();
        assert!(stack.request_names().is_empty());
        stack.pop_context().unwrap();
        assert_eq!(stack.remove("rows"), Some(Value::I32(2)));
        assert_eq!(stack.get("rows"), Lookup::Missing);
        stack.pop().unwrap();
        assert!(stack.from_request("orderId"));
        stack.pop().unwrap();
        assert_eq!(stack.get("orderId"), Lookup::Missing);
        assert!(!stack.from_request("orderId"));
    }

    #[test]
    fn a_name_is_the_rows_when_the_row_or_a_frame_above_it_holds_it() {
        let mut row = IndexMap::default();
        row.insert("statusId".to_string(), Value::string("Open"));
        let mut stack = ContextStack::new();
        stack.put("statusId", Value::string("Closed")).unwrap();
        stack.put("text", Value::string("a")).unwrap();
        assert!(!stack.in_row() && !stack.from_row("statusId"));
        stack.push_row(row).unwrap();
        assert!(stack.in_row() && stack.from_row("statusId"));
        assert!(!stack.from_row("text") && !stack.from_row("missing"));
        // a frame in the row: what it sets is the row's too
        stack.push();
        stack.put("text", Value::string("b")).unwrap();
        assert!(stack.from_row("statusId") && stack.from_row("text"));
        // a context of its own is in no row
        stack.push_context();
        assert!(!stack.in_row() && !stack.from_row("statusId"));
        stack.pop_context().unwrap();
        stack.pop().unwrap();
        assert!(!stack.from_row("text"));
        stack.pop().unwrap();
        assert!(!stack.in_row() && !stack.from_row("statusId"));
    }

    #[test]
    fn a_forms_record_is_not_the_pages_and_no_row() {
        let record = || IndexMap::from_iter([("statusId".to_string(), Value::string("Open"))]);
        let mut stack = ContextStack::new();
        stack.push_record(record()).unwrap();
        assert!(!stack.in_row() && stack.in_record() && stack.from_row("statusId"));
        // a list in the form, and a form in its row
        stack.push_row(IndexMap::default()).unwrap();
        stack.push_record(record()).unwrap();
        assert!(stack.in_row() && stack.from_row("statusId"));
        stack.pop().unwrap();
        assert!(stack.in_row());
        stack.pop().unwrap();
        assert!(!stack.in_row());
    }

    #[test]
    fn put_nearest_replaces_where_the_name_is_else_puts_on_top() {
        let mut stack = ContextStack::new();
        stack.put("list", Value::I32(1)).unwrap();
        stack.push();
        stack.put_nearest("list", Value::I32(2)).unwrap();
        stack.put_nearest("fresh", Value::I32(3)).unwrap();
        stack.pop().unwrap();
        assert_eq!(stack.get("list"), Lookup::Value(Value::I32(2)));
        assert_eq!(stack.get("fresh"), Lookup::Missing);
        assert!(stack.put_nearest("context", Value::Null).is_err());
    }

    #[test]
    fn context_key_is_reserved_and_shared_map_is_separate() {
        let mut stack = ContextStack::new();
        assert_eq!(stack.get("context"), Lookup::Context);
        assert!(stack.put("context", Value::string("no")).is_err());
        stack
            .shared_map()
            .borrow_mut()
            .insert("hidden".to_string(), Value::string("x"));
        assert_eq!(stack.get("hidden"), Lookup::Missing);
        let mut bad = IndexMap::default();
        bad.insert("context".to_string(), Value::Null);
        assert!(stack.push_entries(bad).is_err());
    }

    #[test]
    fn pushed_map_is_shared_and_push_context_isolates() {
        let mut stack = ContextStack::new();
        stack.put("a", Value::I32(1)).unwrap();
        let frame = Frame::default();
        stack.push_map(Rc::clone(&frame)).unwrap();
        stack.put("b", Value::I32(2)).unwrap();
        assert_eq!(frame.borrow().get("b"), Some(&Value::I32(2)));
        assert_eq!(stack.combined_keys(), vec!["a".to_string(), "b".to_string()]);
        stack.push_context();
        assert_eq!(stack.get("a"), Lookup::Missing);
        stack.put("c", Value::I32(3)).unwrap();
        assert_eq!(stack.combined_keys(), vec!["c".to_string()]);
        stack.pop_context().unwrap();
        assert_eq!(stack.get("a"), Lookup::Value(Value::I32(1)));
        assert_eq!(stack.get("b"), Lookup::Value(Value::I32(2)));
        assert_eq!(stack.get("c"), Lookup::Missing);
        assert!(stack.pop_context().is_err());
    }

    #[test]
    fn truncate_pops_back_to_a_depth_of_the_same_context() {
        let mut stack = ContextStack::new();
        stack.put("a", Value::I32(1)).unwrap();
        let mark = stack.depth();
        stack.push();
        stack.push();
        stack.put("a", Value::I32(2)).unwrap();
        stack.push_context();
        stack.push();
        stack.truncate(mark);
        assert_eq!(stack.depth(), (1, 1));
        stack.pop_context().unwrap();
        stack.truncate(mark);
        assert_eq!(stack.depth(), mark);
        assert_eq!(stack.get("a"), Lookup::Value(Value::I32(1)));
        stack.truncate((0, 5));
        assert_eq!(stack.depth(), mark);
    }
}
