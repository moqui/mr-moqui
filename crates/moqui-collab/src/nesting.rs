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

//! The shared types an update adds, checked before it is applied (plans/archive/Security-Review-Medium.md SEC-TLS-118). yrs
//! deletes a shared type by calling itself for each type nested in it, so an update that deleted a type with tens of
//! thousands of levels below it would overflow a worker's stack and end the process; the levels cost a few bytes each,
//! so the document size limit does not bound them. An update, an editor's or another server's, is refused when it:
//!
//! - names a root other than the codec's own (a wiki page's fragment, a board's three maps, a text's one text);
//! - adds a nested type of a kind the codec does not use (a page has XML elements and texts; a board and a text none),
//!   or a sub-document;
//! - names a client twice, or, for a page, skips clocks past the document's state for a client (an item yrs would put
//!   after a hole);
//! - has a block or a deleted range that ends past the bound for whom it is from ([`EDITOR_CLOCK`],
//!   [`SERVER_CLOCK`]): yrs adds and compares clocks as 32-bit numbers without a check of its own;
//! - is an editor's and would take a page past [`MAX_MARKS`] names of text formatting, or further past them;
//! - has content of the old JSON kind, which Yjs no longer writes, or, in a board or a text, an item put under another
//!   item;
//! - adds an item whose place cannot be told from the update and the document (its parent, or the items it is put
//!   between, or the one before it of the same client), or a type that would be more than [`MAX_TYPE_DEPTH`] levels
//!   below its root.
//!
//! The parent depth of each item of the document is kept per room ([`Nesting`]), text included (a run typed in one go
//! is one entry), from the updates applied and, when an update names an item of the document that is not kept (one a
//! seed or a merge added, or one from before the room's depths were read), from a scan of the whole document's state,
//! at most once for each state. What is kept is never written over. An update of a page that claims items the document
//! has is cut to what the document lacks first, so what it claims for those is neither kept nor applied, and the rest
//! of a block that begins among them goes beside its own part before it. The update is read with yrs's own decoder,
//! block by block, as `Update::decode` reads it, so nothing of it is integrated before it passes, and only what passed
//! is applied ([`Nesting::apply`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use yrs::block::{
    ItemContent, BLOCK_GC_REF_NUMBER, BLOCK_ITEM_JSON_REF_NUMBER, BLOCK_SKIP_REF_NUMBER, HAS_ORIGIN, HAS_PARENT_SUB,
    HAS_RIGHT_ORIGIN,
};
use yrs::encoding::read::{Cursor, Read};
use yrs::types::TypeRef;
use yrs::updates::decoder::{Decode as _, Decoder, DecoderV1};
use yrs::updates::encoder::Encode;
use yrs::{ClientID, Doc, ReadTxn, StateVector, Transact, Update, WriteTxn as _, ID};

/// How many levels a shared type may be below its root: far more than an editor nests (a page's quotes and lists are
/// written at most [`crate::markdown::MAX_DEPTH`] deep), and far fewer than a worker's stack takes in yrs's delete.
pub const MAX_TYPE_DEPTH: u32 = 256;

/// How many names of text formatting an editor's update may bring a page to, those of text since deleted included: the
/// editor has six. yrs copies the ones in force for each stretch of text it reads, so their number is a factor of what a
/// page's text costs. A stored page that has more keeps them, and takes no further one.
pub(crate) const MAX_MARKS: usize = 32;

/// The highest clock a range of an editor's update may end at: far more than an editor's session writes.
pub(crate) const EDITOR_CLOCK: u32 = 1 << 30;

/// The highest clock a range of a stored state or of another server's update may end at: above [`EDITOR_CLOCK`], so what
/// a server itself writes after an editor's last clock still reads, and low enough that no sum or signed difference of
/// two clocks leaves 32 bits in yrs.
pub(crate) const SERVER_CLOCK: u32 = 3 << 29;

/// Why an update is refused: the status the caller answers and the text.
type Refused = (u16, String);

/// The depth kept for an item yrs garbage-collected, or will (one whose parent is gone): it holds nothing.
const GONE: u32 = u32::MAX;

/// The nested types a codec's documents hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nested {
    /// None: a board's maps and a text hold plain values only.
    None,
    /// XML elements and XML texts, under a page's fragment.
    Xml,
}

/// What a codec's documents may hold: their roots and the kinds of nested types.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub roots: &'static [&'static str],
    pub nested: Nested,
}

/// Where an item of an update goes, as its block says.
#[derive(Clone, Debug)]
enum Place {
    /// Directly under a root (depth 0).
    Root,
    /// Under the type whose item has this id.
    Under(ID),
    /// Between its origin and its right origin: under the parent of the one yrs finds (the left one first, the right
    /// one when the left is gone); the deeper of the two is taken.
    Beside { left: Option<ID>, right: Option<ID> },
    /// A garbage-collected range: nowhere.
    Gone,
}

/// One item of an update: its first id and length, where it goes, and whether it is a nested type.
#[derive(Clone, Debug)]
struct Item {
    id: ID,
    len: u32,
    place: Place,
    is_type: bool,
}

/// An update that passed [`Nesting::check`], cut to what the document lacks, with the parent depths of the items it
/// adds, for [`Nesting::apply`].
#[derive(Debug)]
#[must_use]
pub(crate) struct Checked<'a> {
    update: Cow<'a, [u8]>,
    /// Whether all of it is integrated at once (a page's): nothing may be left waiting.
    whole: bool,
    added: Vec<(ID, u32, u32)>,
    /// The names of formatting its texts use ([`MAX_MARKS`]).
    marks: BTreeSet<Arc<str>>,
}

/// The parent depth of each known item of one room's document (0 for a root's children, [`GONE`] for a collected one).
#[derive(Debug, Default)]
pub(crate) struct Nesting {
    /// By client: the first clock of each run of items, its length and its items' parent depth.
    parents: HashMap<ClientID, BTreeMap<u32, (u32, u32)>>,
    /// The state the depths were last made complete for, encoded: a miss at this state is an item the document does
    /// not have.
    complete_at: Option<Vec<u8>>,
    /// The names of formatting the updates applied use, a page's.
    marks: BTreeSet<Arc<str>>,
    /// The room's document key, for the error a read of the whole state logs.
    key: String,
}

impl Nesting {
    /// The depths of the room of document `key`, none kept yet.
    pub(crate) fn for_room(key: &str) -> Self {
        Self {
            key: key.to_string(),
            ..Self::default()
        }
    }

    /// The parent depth of the item that holds `id`, when it is kept.
    fn parent_depth(&self, id: &ID) -> Option<u32> {
        let (start, (len, depth)) = self.parents.get(&id.client)?.range(..=id.clock).next_back()?;
        (id.clock < start + len).then_some(*depth)
    }

    /// Keep `depth` for the clocks of `len` from `id` that are not kept yet: what is kept is never written over. A run
    /// that follows the one before at the same depth (text typed in one go) extends it.
    fn insert(&mut self, id: &ID, len: u32, depth: u32) {
        let runs = self.parents.entry(id.client).or_default();
        let end = id.clock.saturating_add(len);
        let mut at = id.clock;
        while at < end {
            if let Some((start, (run, _))) = runs.range(..=at).next_back() {
                if at < start + run {
                    at = start + run;
                    continue;
                }
            }
            let next = runs.range(at + 1..).next().map_or(end, |(start, _)| (*start).min(end));
            let joined = runs
                .range(..at)
                .next_back()
                .filter(|(start, (run, kept))| *start + run == at && *kept == depth)
                .map(|(start, _)| *start);
            match joined {
                Some(start) => {
                    if let Some((run, _)) = runs.get_mut(&start) {
                        *run += next - at;
                    }
                }
                None => {
                    runs.insert(at, (next - at, depth));
                }
            }
            at = next;
        }
    }

    /// Check an editor's update against `shape` and the document `doc` it is for.
    ///
    /// # Errors
    ///
    /// Why the update is refused (the caller answers 422), or that it does not read (400).
    pub(crate) fn check<'a>(&mut self, doc: &Doc, shape: Shape, update: &'a [u8]) -> Result<Checked<'a>, Refused> {
        let checked = self.check_to(doc, shape, update, EDITOR_CLOCK)?;
        let further = checked.marks.difference(&self.marks).count();
        if further > 0 && self.marks.len() + further > MAX_MARKS {
            return Err((422, format!("a page uses at most {MAX_MARKS} names of text formatting")));
        }
        Ok(checked)
    }

    /// [`Self::check`] for a stored state or another server's update, whatever names of formatting it has.
    ///
    /// # Errors
    ///
    /// As [`Self::check`].
    pub(crate) fn check_server<'a>(
        &mut self,
        doc: &Doc,
        shape: Shape,
        update: &'a [u8],
    ) -> Result<Checked<'a>, Refused> {
        self.check_to(doc, shape, update, SERVER_CLOCK)
    }

    fn check_to<'a>(
        &mut self,
        doc: &Doc,
        shape: Shape,
        update: &'a [u8],
        max_clock: u32,
    ) -> Result<Checked<'a>, Refused> {
        let Scanned { mut items, marks } = scan(update, shape, max_clock)?;
        let mut update = Cow::Borrowed(update);
        if shape.nested == Nested::None {
            // no nested type is taken at all ([`scan`]), so nothing nests, and an item after a hole (an update sent
            // before the one ahead of it was refused) needs no depth: yrs keeps the hole until it is filled
            return Ok(Checked {
                update,
                whole: false,
                added: Vec::new(),
                marks: BTreeSet::new(),
            });
        }
        let state = doc.transact().state_vector();
        if items.iter().any(|item| item.id.clock < state.get(&item.id.client)) {
            // what the document has is left out before the depths are told and before it is applied, so the rest of a
            // block that begins there goes beside its own part before it
            let rest = yrs::diff_updates_v1(&update, &state.encode_v1())
                .map_err(|err| (400, format!("not a Yjs update: {err}")))?;
            items = scan(&rest, shape, max_clock)?.items;
            update = Cow::Owned(rest);
        }
        no_skipped_clocks(&items, &state)?;
        let mut resolved = self.resolve(&items);
        if self.misses_the_document(&items, &resolved, &state) {
            // an item of the document that is not kept (a seed, a merge): once for each state, the whole document is
            // read; an item the document does not have either (above its state) never costs a read
            let encoded = state.encode_v1();
            if self.complete_at.as_ref() != Some(&encoded) {
                self.rebuild(doc);
                self.complete_at = Some(encoded);
                resolved = self.resolve(&items);
            }
        }
        let mut added = Vec::new();
        for (item, depth) in items.iter().zip(&resolved) {
            let Some(depth) = *depth else {
                return Err((
                    422,
                    "the update adds an item whose place in the document is unknown".into(),
                ));
            };
            if item.is_type && depth != GONE && depth + 1 > MAX_TYPE_DEPTH {
                return Err((422, format!("shared types nest at most {MAX_TYPE_DEPTH} levels deep")));
            }
            added.push((item.id, item.len, depth));
        }
        Ok(Checked {
            update,
            whole: true,
            added,
            marks,
        })
    }

    /// Apply to `doc` an update [`Self::check`] passed for its present state, and keep the depths of its items.
    ///
    /// # Errors
    ///
    /// The update was not applied. yrs may have taken its blocks before the one it stopped at: the depths kept are
    /// dropped then, and read from the document again when they are next needed.
    pub(crate) fn apply(&mut self, doc: &Doc, checked: Checked<'_>) -> Result<(), Refused> {
        self.apply_with(doc, checked, None)
    }

    /// [`Self::apply`], and in `taken` the update as the document encodes what it took: for a block that overlaps a known
    /// one, or one that is not applied to its end, this can differ from the bytes given. Empty when it took nothing.
    pub(crate) fn apply_taken(&mut self, doc: &Doc, checked: Checked<'_>, taken: &mut Vec<u8>) -> Result<(), Refused> {
        self.apply_with(doc, checked, Some(taken))
    }

    fn apply_with(&mut self, doc: &Doc, checked: Checked<'_>, taken: Option<&mut Vec<u8>>) -> Result<(), Refused> {
        let update = Update::decode_v1(&checked.update).map_err(|err| (400, format!("not a Yjs update: {err}")))?;
        let mut txn = doc.transact_mut();
        let mut applied = txn.apply_update(update).map_err(|err| err.to_string());
        if applied.is_ok() && checked.whole && txn.store().pending_update().is_some() {
            txn.prune_pending();
            applied = Err("part of it waits for an item this document does not have".into());
        }
        if let Some(taken) = taken {
            txn.commit();
            *taken = txn.encode_update_v1();
            if taken[..] == [0, 0] {
                taken.clear();
            }
        }
        drop(txn);
        if let Err(err) = applied {
            self.parents.clear();
            self.complete_at = None;
            return Err((400, format!("the update was not applied: {err}")));
        }
        for (id, len, depth) in checked.added {
            self.insert(&id, len, depth);
        }
        self.marks.extend(checked.marks);
        Ok(())
    }

    /// Whether an unplaced one of `items` rests on an item of the document that is not kept.
    fn misses_the_document(&self, items: &[Item], resolved: &[Option<u32>], state: &StateVector) -> bool {
        let in_document = |id: &ID| id.clock < state.get(&id.client) && self.parent_depth(id).is_none();
        items.iter().zip(resolved).any(|(item, depth)| {
            depth.is_none()
                && match &item.place {
                    Place::Under(id) => in_document(id),
                    Place::Beside { left, right } => left.iter().chain(right.iter()).any(&in_document),
                    Place::Root | Place::Gone => false,
                }
        })
    }

    /// The parent depth of each of `parts`: what is kept for an item first (the document's own), then the update's
    /// other parts. A part may rest on one later in the update, and rests on the one before it of the same client, so
    /// each is followed to what it rests on with a stack of its own (no recursion, each part once). A cycle, or an item
    /// neither kept nor in the update, resolves to none, and so does what follows it: what resolves is what yrs
    /// integrates at once, with nothing left waiting.
    fn resolve(&self, parts: &[Item]) -> Vec<Option<u32>> {
        let mut index: HashMap<ClientID, BTreeMap<u32, usize>> = HashMap::new();
        for (at, part) in parts.iter().enumerate() {
            index.entry(part.id.client).or_default().insert(part.id.clock, at);
        }
        let find = |id: &ID| -> Option<usize> {
            let (start, at) = index.get(&id.client)?.range(..=id.clock).next_back()?;
            (id.clock < start + parts[*at].len).then_some(*at)
        };
        const NEW: u8 = 0;
        const VISITING: u8 = 1;
        const DONE: u8 = 2;
        // the part just before each of the same client: yrs integrates a client's blocks in order
        let mut before: Vec<Option<usize>> = vec![None; parts.len()];
        for of_client in index.values() {
            for (first, second) in of_client.values().zip(of_client.values().skip(1)) {
                before[*second] = Some(*first);
            }
        }
        let mut depths: Vec<Option<u32>> = vec![None; parts.len()];
        let mut state = vec![NEW; parts.len()];
        for first in 0..parts.len() {
            let mut stack = vec![first];
            'next: while let Some(&at) = stack.last() {
                if state[at] == DONE {
                    stack.pop();
                    continue;
                }
                state[at] = VISITING;
                if let Some(earlier) = before[at] {
                    if state[earlier] == NEW {
                        stack.push(earlier);
                        continue;
                    }
                    if depths[earlier].is_none() {
                        // the one before waits for this one, or has no place itself
                        state[at] = DONE;
                        stack.pop();
                        continue;
                    }
                }
                // the parent depth of the item `id` holds: kept, or of a part done (or none: a cycle, or unknown)
                let mut wait = None;
                let mut parent_depth = |id: &ID| -> Option<u32> {
                    if let Some(depth) = self.parent_depth(id) {
                        return Some(depth);
                    }
                    match find(id) {
                        Some(other) if state[other] == DONE => depths[other],
                        Some(other) if state[other] == NEW => {
                            wait = Some(other);
                            None
                        }
                        _ => None,
                    }
                };
                let depth = match &parts[at].place {
                    Place::Root => Some(0),
                    Place::Gone => Some(GONE),
                    Place::Under(parent) => {
                        parent_depth(parent).map(|depth| if depth == GONE { GONE } else { depth + 1 })
                    }
                    Place::Beside { left, right } => {
                        let sides: Vec<Option<u32>> = left.iter().chain(right.iter()).map(&mut parent_depth).collect();
                        if sides.iter().any(Option::is_none) {
                            None
                        } else {
                            let live = sides.iter().flatten().copied().filter(|depth| *depth != GONE).max();
                            Some(live.unwrap_or(GONE))
                        }
                    }
                };
                if let Some(other) = wait {
                    stack.push(other);
                    continue 'next;
                }
                depths[at] = depth;
                state[at] = DONE;
                stack.pop();
            }
        }
        depths
    }

    /// The depths of every item of the document, read from its whole state; what was kept before stays.
    fn rebuild(&mut self, doc: &Doc) {
        let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
        let mut items = Vec::new();
        match read_items(&state, SERVER_CLOCK, |item, _, _| {
            items.push(item);
            Ok(())
        }) {
            Ok(()) => {
                let resolved = self.resolve(&items);
                let mut deepest = 0;
                for (item, depth) in items.iter().zip(resolved) {
                    if let Some(depth) = depth {
                        if item.is_type && depth != GONE {
                            deepest = deepest.max(depth + 1);
                        }
                        self.insert(&item.id, item.len, depth);
                    }
                }
                // a state merged in unchecked (another server's save of an older build): a delete of its top type could
                // overflow the stack, so it is named for an administrator to repair (SEC-TLS-118)
                if deepest > MAX_TYPE_DEPTH {
                    tracing::error!(
                        "co-edited {}: its document nests shared types {deepest} levels deep, past {MAX_TYPE_DEPTH}; \
                         save the page from its text and drop the co-edited row",
                        self.key
                    );
                }
            }
            Err((_, error)) => tracing::error!("co-edited document state does not read for its nesting: {error}"),
        }
    }
}

/// The bytes of what `doc` keeps waiting for an update it did not get: items, and deletions of items it does not have. They
/// are in memory and in its state as it is written, and an update that only adds to them changes nothing one sees.
pub(crate) fn waiting(doc: &Doc) -> usize {
    let txn = doc.transact();
    let store = txn.store();
    let items = store
        .pending_update()
        .map_or(0, |pending| pending.update.encode_v1().len());
    items + store.pending_ds().map_or(0, |deleted| deleted.encode_v1().len())
}

/// Refuse `items` that skip clocks past the document's `state` for a client: yrs would put a hole before them, which a
/// later update fills with an item the depths kept do not tell.
fn no_skipped_clocks(items: &[Item], state: &StateVector) -> Result<(), Refused> {
    let mut ends: HashMap<ClientID, u32> = HashMap::new();
    for item in items {
        let end = ends.entry(item.id.client).or_insert_with(|| state.get(&item.id.client));
        if item.id.clock > *end {
            return Err((
                422,
                "the update skips clocks this document does not have: load the document again".into(),
            ));
        }
        *end = (*end).max(item.id.clock.saturating_add(item.len));
    }
    Ok(())
}

/// What [`scan`] reads of an update.
struct Scanned {
    items: Vec<Item>,
    marks: BTreeSet<Arc<str>>,
}

/// The items of an encoded update and the names of formatting it uses, checked against `shape`: a root it does not
/// have, a nested type of a kind it does not use, an item under another where no type nests, or a sub-document refuses
/// the update.
fn scan(update: &[u8], shape: Shape, max_clock: u32) -> Result<Scanned, Refused> {
    let mut items = Vec::new();
    let mut marks = BTreeSet::new();
    read_items(update, max_clock, |item, root, kind| {
        if let Some(root) = root {
            if !shape.roots.contains(&root) {
                return Err((
                    422,
                    format!("the update names a root this document does not have ({root})"),
                ));
            }
        }
        match kind {
            Kind::Plain => {}
            Kind::Mark(name) => {
                marks.insert(name);
            }
            Kind::Doc => return Err((422, "a co-edited document holds no sub-documents".into())),
            Kind::Type(allowed_xml) => {
                if shape.nested == Nested::None || !allowed_xml {
                    return Err((422, "the update adds a shared type this document does not hold".into()));
                }
            }
        }
        if shape.nested == Nested::None && matches!(item.place, Place::Under(_)) {
            return Err((422, "the update puts an item under one that holds none".into()));
        }
        items.push(item);
        Ok(())
    })?;
    Ok(Scanned { items, marks })
}

/// What an item's content is, for [`scan`].
enum Kind {
    Plain,
    /// Formatting of text, by its name.
    Mark(Arc<str>),
    Doc,
    /// A nested type; true for an XML element or an XML text.
    Type(bool),
}

/// The clock after `len` clocks from `clock`, which is what yrs counts on to: an error past `max_clock`.
fn clock_after(clock: u32, len: u32, max_clock: u32) -> Result<u32, Refused> {
    clock
        .checked_add(len)
        .filter(|end| *end <= max_clock)
        .ok_or_else(|| (422, format!("the update has a clock past {max_clock}")))
}

/// Each block of an encoded v1 update, as yrs's `Update::decode` reads it, with the root it names (when it names one)
/// and its kind: an item, or a garbage-collected range (gone); a skip block only moves the clock. A client named twice
/// refuses it, and so does a block, or a range of the delete set after the blocks, that ends past `max_clock`, and
/// content of the JSON kind.
fn read_items(
    update: &[u8],
    max_clock: u32,
    mut each: impl FnMut(Item, Option<&str>, Kind) -> Result<(), Refused>,
) -> Result<(), Refused> {
    let malformed = |err: yrs::encoding::read::Error| (400, format!("not a Yjs update: {err}"));
    let mut decoder = DecoderV1::new(Cursor::new(update));
    let clients: u32 = decoder.read_var().map_err(malformed)?;
    let mut seen = HashSet::new();
    for _ in 0..clients {
        let blocks: u32 = decoder.read_var().map_err(malformed)?;
        let client = decoder.read_client().map_err(malformed)?;
        if !seen.insert(client) {
            return Err((400, format!("not a Yjs update: client {client} is named twice")));
        }
        let mut clock: u32 = decoder.read_var().map_err(malformed)?;
        for _ in 0..blocks {
            let info = decoder.read_info().map_err(malformed)?;
            match info {
                BLOCK_SKIP_REF_NUMBER => {
                    let len: u32 = decoder.read_var().map_err(malformed)?;
                    clock = clock_after(clock, len, max_clock)?;
                }
                BLOCK_GC_REF_NUMBER => {
                    let len = decoder.read_len().map_err(malformed)?;
                    let end = clock_after(clock, len, max_clock)?;
                    if len > 0 {
                        let item = Item {
                            id: ID::new(client, clock),
                            len,
                            place: Place::Gone,
                            is_type: false,
                        };
                        each(item, None, Kind::Plain)?;
                    }
                    clock = end;
                }
                info => {
                    let origin = if info & HAS_ORIGIN != 0 {
                        Some(decoder.read_left_id().map_err(malformed)?)
                    } else {
                        None
                    };
                    let right_origin = if info & HAS_RIGHT_ORIGIN != 0 {
                        Some(decoder.read_right_id().map_err(malformed)?)
                    } else {
                        None
                    };
                    let mut root: Option<String> = None;
                    let place = if origin.is_some() || right_origin.is_some() {
                        Place::Beside {
                            left: origin,
                            right: right_origin,
                        }
                    } else {
                        let place = if decoder.read_parent_info().map_err(malformed)? {
                            root = Some(decoder.read_string().map_err(malformed)?.to_string());
                            Place::Root
                        } else {
                            Place::Under(decoder.read_left_id().map_err(malformed)?)
                        };
                        if info & HAS_PARENT_SUB != 0 {
                            decoder.read_string().map_err(malformed)?;
                        }
                        place
                    };
                    // no editor writes this kind any more; refused before it is read
                    if info & 0b1111 == BLOCK_ITEM_JSON_REF_NUMBER {
                        return Err((422, "the update has content of a kind no longer written".into()));
                    }
                    let content = ItemContent::decode(&mut decoder, info).map_err(malformed)?;
                    let len = content.len_utf16();
                    let kind = match &content {
                        ItemContent::Type(branch) => {
                            Kind::Type(matches!(branch.type_ref(), TypeRef::XmlElement(_) | TypeRef::XmlText))
                        }
                        ItemContent::Doc(..) => Kind::Doc,
                        ItemContent::Format(name, _) => Kind::Mark(Arc::clone(name)),
                        _ => Kind::Plain,
                    };
                    // an empty block takes no clock, as yrs skips it
                    if len == 0 {
                        continue;
                    }
                    let item = Item {
                        id: ID::new(client, clock),
                        len,
                        place,
                        is_type: matches!(kind, Kind::Type(_) | Kind::Doc),
                    };
                    clock = clock_after(clock, len, max_clock)?;
                    each(item, root.as_deref(), kind)?;
                }
            }
        }
    }
    // the delete set, as yrs's `IdSet::decode` reads it: each client's ranges
    let clients: u32 = decoder.read_var().map_err(malformed)?;
    for _ in 0..clients {
        decoder.reset_ds_cur_val();
        let _client: u64 = decoder.read_var().map_err(malformed)?;
        let ranges: u32 = decoder.read_var().map_err(malformed)?;
        for _ in 0..ranges {
            let clock = decoder.read_ds_clock().map_err(malformed)?;
            let len = decoder.read_ds_len().map_err(malformed)?;
            clock_after(clock, len, max_clock)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "nesting_tests.rs"]
mod tests;
