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

//! A longer text of a form, in which several people type at once. The room alone puts their texts together. A page sends its
//! text with those it was made of, each of the one before it ([`Line`]), and each has a name: the version of the draft it is, or
//! the number the page gave it. The room knows by the names which of them went in here before, so what was sent twice, or saved
//! in between, is in the text once, and what the user took out of their own text is taken out here. While a page has the text of a
//! version that was answered, it sends only what it changed in that ([`Edit`]).
//!
//! The order here is that of all the pages of this server, and they show what it answers. Between the members of a cluster,
//! who each take edits at the same time, the text is a Yjs one (`yrs`), which comes to the same everywhere. What changed between
//! two texts, and what comes of two changes, is `moqui_lib::text_edit`'s to say; here is only their order.

use std::collections::{BTreeMap, VecDeque};

use moqui_lib::text_edit::{changes, is_high, is_low, is_within_word, merge, units, Edit};
use serde_json::{json, Value as Json};
use sha2::Digest;
use yrs::block::ClientID;
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact, Update};

use super::Version;

const TEXT: &str = "text";
/// The edits kept to find where one made in an earlier text belongs: a page sends the next when the last is answered.
const KEPT: usize = 200;
/// The texts kept of each sort that may still come once more: those sent to be saved, and those read in the record.
const TEXTS: usize = 12;
/// The pages whose last text is known. Of more, the one that sent nothing for the longest time is forgotten.
const PAGES: usize = 400;
/// The earlier drafts of which that is known.
const DRAFTS: usize = 3;

/// What a text of a [`Line`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    /// The page read it in the record.
    Read,
    /// The draft had it at this version.
    Draft(Version),
    /// An earlier draft had it, by the number of that.
    Before(u64, Version),
    /// The page made it, as its text of this number.
    Own(u64),
}

/// A text that a page's is made of.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: Named,
    pub text: String,
    /// It was sent to be saved.
    pub posted: bool,
    /// The user was asked, and kept it over what the record had.
    pub keeps: bool,
}

/// The text of a page, the last of `items`, with those it was made of, each of the one before it.
#[derive(Clone, Debug)]
pub struct Line {
    /// Whose it is: one page of one user.
    pub tab: String,
    pub items: Vec<Item>,
    /// What the record has now, when the page knows.
    pub shows: Option<String>,
    /// The last text that was posted is saved.
    pub saved: bool,
    /// And nobody saved since.
    pub stands: bool,
}

impl Line {
    /// What the record has, by what the page read or saved.
    pub(super) fn record(&self) -> Option<&str> {
        let posted = || self.items.iter().rfind(|item| item.posted).filter(|_| self.stands);
        self.shows
            .as_deref()
            .or_else(|| posted().map(|item| item.text.as_str()))
    }
}

/// The last text of a page that went in.
#[derive(Clone, Copy, Debug)]
struct Took {
    no: u64,
    at: Version,
    /// With all that it is made of.
    is_whole: bool,
}

struct Made {
    edit: Edit,
    /// What it took out, to find the text before it.
    gone: Vec<u16>,
    version: Version,
}

pub(super) struct LongText {
    doc: Doc,
    text: TextRef,
    now: Vec<u16>,
    /// What the text began with, by its hash: two members' texts are one only when they began with the same.
    seed: u64,
    /// The same as a text, until the other members were told.
    began: Option<String>,
    /// The version before the first of `made`.
    first: Version,
    made: VecDeque<Made>,
    /// The text of the record that it was made of, and whether somebody read it there or saved it.
    record: String,
    is_sure: bool,
    /// The last text of each page that went in here.
    took: BTreeMap<String, Took>,
    /// The same of an earlier draft: the latest of its texts that a page brought.
    before: BTreeMap<u64, (Version, String)>,
    /// The texts that went in here and were sent to be saved, by their hashes, until the record has them.
    posted: VecDeque<u64>,
    /// Those of the record that went in here as another's.
    outside: VecDeque<(u64, Version)>,
    /// What of all that the other members were not told yet.
    news: Json,
}

impl std::fmt::Debug for LongText {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "LongText({} units, {} edits)", self.now.len(), self.made.len())
    }
}

fn hash(text: &str) -> u64 {
    let digest = sha2::Sha256::digest(text.as_bytes());
    digest.iter().take(8).fold(0, |hash, byte| hash << 8 | u64::from(*byte))
}

fn document(client: Option<u64>) -> (Doc, TextRef) {
    let mut options = Options {
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    };
    if let Some(client) = client {
        options.client_id = ClientID::new(client);
    }
    let doc = Doc::with_options(options);
    let text = doc.get_or_insert_text(TEXT);
    (doc, text)
}

/// What `text` still has once what each of `all` took out of it is gone, but for what `stays` of that.
fn left_of(text: &str, all: &[&str], stays: impl Fn(&str) -> bool) -> String {
    let left = units(text);
    let mut is_gone = vec![true; left.len()];
    for new in all {
        let mut took = vec![false; left.len()];
        for edit in changes(text, new) {
            took[edit.at..edit.at + edit.out].fill(true);
        }
        is_gone.iter_mut().zip(took).for_each(|(is, took)| *is &= took);
    }
    let mut kept = Vec::new();
    let mut at = 0;
    for part in is_gone.chunk_by(|a, b| a == b) {
        let units = &left[at..at + part.len()];
        at += part.len();
        if !part[0] || stays(String::from_utf16_lossy(units).trim()) {
            kept.extend_from_slice(units);
        }
    }
    String::from_utf16_lossy(&kept)
}

/// Whether `text` has these words together.
fn has_words(text: &str, words: &str) -> bool {
    let ends = |at: usize| {
        let mut around = text[..at]
            .chars()
            .next_back()
            .into_iter()
            .chain(text[at..].chars().next());
        !around.all(char::is_alphanumeric) || at == 0 || at == text.len()
    };
    !words.is_empty()
        && text
            .match_indices(words)
            .any(|(at, _)| ends(at) && ends(at + words.len()))
}

/// `text` with the edits, the last in it first. None when one is not within it.
pub(super) fn edited(text: &[u16], edits: &[Edit]) -> Option<Vec<u16>> {
    // checked in full before anything is made: each is before the one made last, so it is not moved by that
    let mut now = text.to_vec();
    let mut before = usize::MAX;
    for edit in edits {
        // no text is that long: the sums below stay within what they count with
        let end = edit.at.checked_add(edit.out)?;
        if end > super::MAX_VALUE.min(before) {
            return None;
        }
        before = edit.at;
        let cuts = |at: usize| at > 0 && at < now.len() && is_high(now[at - 1]) && is_low(now[at]);
        if end > now.len() || cuts(edit.at) || cuts(end) {
            return None;
        }
        String::from_utf16(&edit.put).ok()?;
        edit.apply(&mut now);
    }
    Some(now)
}

impl Took {
    fn json(self) -> Json {
        json!([self.no, self.at.to_string(), self.is_whole])
    }
}

impl LongText {
    /// A text that begins as `text`, which the record has when `is_sure`. Each member that begins one makes the same document
    /// of it, whose first text is put by a client all of them name alike.
    pub(super) fn new(text: &str, is_sure: bool, version: Version) -> Self {
        let seed = hash(text);
        let (begun, begins) = document(Some(seed & 0xFFFF_FFFF));
        begins.insert(&mut begun.transact_mut(), 0, text);
        let state = begun.transact().encode_state_as_update_v1(&StateVector::default());
        let mut made = Self::empty(seed, version);
        made.merge(&state, version);
        made.made.clear();
        made.first = version;
        made.record = text.to_string();
        // a page read it there, at some time
        made.comes(seed, version);
        if is_sure {
            made.is_sure = true;
            made.news["sure"] = json!(true);
        }
        made.began = Some(text.to_string());
        made
    }

    fn empty(seed: u64, version: Version) -> Self {
        let (doc, text) = document(None);
        Self {
            doc,
            text,
            now: Vec::new(),
            seed,
            began: None,
            first: version,
            made: VecDeque::new(),
            record: String::new(),
            is_sure: false,
            took: BTreeMap::new(),
            before: BTreeMap::new(),
            posted: VecDeque::new(),
            outside: VecDeque::new(),
            news: json!({}),
        }
    }

    /// The same that begins as `text`, as nothing in it was unsaved: what is known of the pages' texts stays.
    pub(super) fn anew(mut self, text: &str, is_sure: bool, version: Version) -> Self {
        let mut anew = Self::new(text, is_sure, version);
        self.outside.append(&mut anew.outside);
        Self {
            took: self.took,
            before: self.before,
            posted: self.posted,
            outside: self.outside,
            ..anew
        }
    }

    /// The text of another member, of its whole state, with what it knows of it.
    pub(super) fn of_state(seed: u64, state: &[u8], known: &Json, version: Version) -> Option<Self> {
        let mut text = Self::empty(seed, version);
        text.merge(state, version)?;
        text.made.clear();
        text.first = version;
        text.learn(known);
        Some(text)
    }

    pub(super) fn seed(&self) -> u64 {
        self.seed
    }

    pub(super) fn text(&self) -> String {
        String::from_utf16_lossy(&self.now)
    }

    pub(super) fn state(&self) -> Vec<u8> {
        self.doc.transact().encode_state_as_update_v1(&StateVector::default())
    }

    /// Whether the record has all of it.
    pub(super) fn is_saved(&self) -> bool {
        self.is_sure && self.text() == self.record
    }

    // ---- what the other members are told ----

    /// What it began with, when they were not told.
    pub(super) fn began(&mut self) -> Option<String> {
        self.began.take()
    }

    /// What was learned of the pages' texts since this was asked last; null for nothing.
    pub(super) fn news(&mut self) -> Json {
        let news = std::mem::replace(&mut self.news, json!({}));
        if news == json!({}) {
            Json::Null
        } else {
            news
        }
    }

    /// All that is known of the pages' texts.
    pub(super) fn known(&self) -> Json {
        let took = self.took.iter();
        let took: BTreeMap<_, _> = took.map(|(tab, took)| (tab, took.json())).collect();
        let before = self.before.iter();
        let before: Vec<Json> = before
            .map(|(draft, (at, text))| json!([draft, at.to_string(), text]))
            .collect();
        let outside = self.outside.iter();
        let outside: Vec<Json> = outside.map(|(text, at)| json!([text, at.to_string()])).collect();
        json!({ "took": took, "before": before, "posted": self.posted, "outside": outside, "record": self.record, "sure": self.is_sure })
    }

    /// Take what another member knows ([`Self::known`], or a part of that). It is of the text that came with it.
    pub(super) fn learn(&mut self, known: &Json) {
        let version = |at: Option<&Json>| at.and_then(Json::as_str).and_then(|at| at.parse::<Version>().ok());
        let list = |name: &str| known.get(name).and_then(Json::as_array).into_iter().flatten();
        for (tab, one) in known.get("took").and_then(Json::as_object).into_iter().flatten() {
            if let (Some(no), Some(at)) = (one.get(0).and_then(Json::as_u64), version(one.get(1))) {
                let is_whole = one.get(2).and_then(Json::as_bool).unwrap_or(true);
                self.takes(tab, Took { no, at, is_whole });
            }
        }
        for one in list("before") {
            let text = one.get(2).and_then(Json::as_str);
            if let (Some(draft), Some(at), Some(text)) = (one.get(0).and_then(Json::as_u64), version(one.get(1)), text)
            {
                self.brings(draft, at, text);
            }
        }
        for one in list("posted").filter_map(Json::as_u64) {
            self.posts(one);
        }
        for one in list("outside") {
            if let (Some(text), Some(at)) = (one.get(0).and_then(Json::as_u64), version(one.get(1))) {
                self.comes(text, at);
            }
        }
        let record = known.get("record").and_then(Json::as_str).map(str::to_string);
        let is_sure = known.get("sure").and_then(Json::as_bool).unwrap_or(self.is_sure);
        self.stands_on(&record.unwrap_or_else(|| self.record.clone()), is_sure);
        self.news = json!({});
    }

    // ---- what is known of the pages' texts ----

    fn takes(&mut self, tab: &str, took: Took) {
        if self.took.get(tab).is_some_and(|known| known.no >= took.no) {
            return;
        }
        self.took.insert(tab.to_string(), took);
        self.news["took"][tab] = took.json();
        if self.took.len() > PAGES {
            let oldest = self.took.iter().min_by_key(|(_, took)| took.at);
            if let Some(oldest) = oldest.map(|(tab, _)| tab.clone()) {
                self.took.remove(&oldest);
            }
        }
    }

    fn brings(&mut self, draft: u64, version: Version, text: &str) {
        if self.before.get(&draft).is_some_and(|(known, _)| *known >= version) {
            return;
        }
        self.before.insert(draft, (version, text.to_string()));
        push(&mut self.news, "before", json!([draft, version.to_string(), text]));
        while self.before.len() > DRAFTS {
            self.before.pop_first();
        }
    }

    fn posts(&mut self, text: u64) {
        if !self.posted.contains(&text) {
            self.posted.push_back(text);
            push(&mut self.news, "posted", json!(text));
            self.posted.drain(..self.posted.len().saturating_sub(TEXTS));
        }
    }

    fn comes(&mut self, text: u64, version: Version) {
        self.outside.push_back((text, version));
        push(&mut self.news, "outside", json!([text, version.to_string()]));
        self.outside.drain(..self.outside.len().saturating_sub(TEXTS));
    }

    /// The record has this text.
    fn stands_on(&mut self, record: &str, is_sure: bool) {
        if self.record != record || self.is_sure != is_sure {
            self.record = record.to_string();
            self.is_sure = is_sure;
            self.news["record"] = json!(record);
            self.news["sure"] = json!(is_sure);
        }
        let own = hash(record);
        self.posted.retain(|text| *text != own);
    }

    // ---- the edits kept ----

    /// The edits made since the text was at `version`.
    fn since(&self, version: Version) -> Option<usize> {
        // a text may begin and be changed at one version
        let at = self.made.iter().rposition(|made| made.version == version);
        at.map(|at| at + 1).or((version == self.first).then_some(0))
    }

    /// The same for the latest time the text was `from`.
    fn since_text(&self, from: &[u16]) -> Option<usize> {
        let mut text = self.now.clone();
        for at in (0..=self.made.len()).rev() {
            if text == from {
                return Some(at);
            }
            if let Some(made) = at.checked_sub(1).map(|at| &self.made[at]) {
                let end = made.edit.at + made.edit.put.len();
                text.splice(made.edit.at..end, made.gone.iter().copied());
            }
        }
        None
    }

    /// After how many of the edits kept the text was `from` for the first time.
    fn first_of(&self, from: &[u16]) -> Option<usize> {
        let mut text = self.text_at(0);
        let mut edits = self.made.iter();
        for at in 0.. {
            if text == from {
                return Some(at);
            }
            edits.next()?.edit.apply(&mut text);
        }
        None
    }

    /// How many of the edits kept were made by `version`.
    fn made_by(&self, version: Version) -> usize {
        let last = self.made.iter().rposition(|made| made.version <= version);
        last.map_or(0, |last| last + 1)
    }

    /// The text as it was after the first `made` of the edits kept.
    fn text_at(&self, made: usize) -> Vec<u16> {
        let mut text = self.now.clone();
        for made in self.made.iter().skip(made).rev() {
            let end = made.edit.at + made.edit.put.len();
            text.splice(made.edit.at..end, made.gone.iter().copied());
        }
        text
    }

    // ---- what comes in ----

    /// Whether the record has the text `record`, as the page of `line` says, by one who does not fill in the form with those
    /// here: it had that not before, and neither those here made it nor the page, whose line has it.
    pub(super) fn is_new(&self, record: &str, line: &Line) -> bool {
        let is_own = self.wholes(line).any(|item| item.posted && item.text == record);
        if is_own || self.record == record || self.posted.contains(&hash(record)) {
            return false;
        }
        // one that the text had since is the work of those here, but one it had before is another's, who put it back
        let own = hash(&self.record);
        let came = self.outside.iter().rfind(|(text, _)| *text == own);
        let was = match came {
            Some((_, at)) => Some(self.made_by(*at)),
            None => self.first_of(&units(&self.record)),
        };
        let last = self.since_text(&units(record));
        last.is_none_or(|last| was.is_some_and(|was| was > last))
    }

    /// `now` with what such a text has of its own.
    pub(super) fn with_record(&self, record: &str, line: &Line, now: String) -> String {
        // what the page read before that nobody here did, somebody saved meanwhile
        let read = line
            .items
            .iter()
            .filter(|item| item.name == Named::Read && item.text != record);
        let read = read.map(|item| item.text.as_str()).filter(|text| !self.has_read(text));
        let first = (self.record.as_str(), now);
        let (before, now) = read.fold(first, |(before, now), text| (text, merge(before, text, &now)));
        // what the user put in what the page read is here when it was named before
        let has_read = line.items.first().is_some_and(|item| item.name == Named::Read);
        let mut own = line.items.iter().filter(|item| item.posted && item.text == record);
        if has_read && own.any(|item| self.since_known(&line.tab, item).is_some()) {
            merge(before, &left_of(before, &[record], |_| false), &now)
        } else {
            merge(before, record, &now)
        }
    }

    /// Whether somebody here read it in the record.
    fn has_read(&self, text: &str) -> bool {
        let hash = hash(text);
        text == self.record || self.outside.iter().any(|(read, _)| *read == hash)
    }

    /// The page read that, and what `is_new` in it is in the text, with what was in those the page read before.
    pub(super) fn reads(&mut self, record: &str, line: &Line, is_new: bool, version: Version) {
        if is_new {
            self.passes(line, version);
            self.comes(hash(record), version);
        }
        self.stands_on(record, true);
    }

    /// The text here is made of a later one than the record had when the page read what it did.
    pub(super) fn passes(&mut self, line: &Line, version: Version) {
        for item in line.items.iter().filter(|item| item.name == Named::Read) {
            if !self.has_read(&item.text) {
                self.comes(hash(&item.text), version);
            }
        }
    }

    /// The texts a page made that are in here with all they are made of, or come in with this line: those of a page that read
    /// what nobody here did are not, but for what the user changed.
    fn wholes<'a>(&'a self, line: &'a Line) -> impl Iterator<Item = &'a Item> {
        // what the first of them is made of the page does not say any more
        let mut is_whole = self.took.get(&line.tab).is_none_or(|took| took.is_whole);
        line.items.iter().filter(move |item| {
            let is_there = !matches!(item.name, Named::Own(_)) && self.since_known(&line.tab, item).is_some();
            is_whole = is_there || self.has_read(&item.text) || (is_whole && item.name != Named::Read);
            is_whole && item.name != Named::Read
        })
    }

    /// Since when a text of a page is in here, by its name.
    fn since_known(&self, tab: &str, item: &Item) -> Option<Version> {
        match &item.name {
            Named::Read => None,
            Named::Draft(version) => Some(*version),
            Named::Before(draft, version) => {
                let known = self.before.get(draft);
                known.filter(|(at, _)| at >= version).map(|_| Version::default())
            }
            Named::Own(no) => self.took.get(tab).filter(|took| took.no >= *no).map(|took| took.at),
        }
    }

    /// Whether a text of a line is in here by its name: the page did not read what it is made of now in the record.
    pub(super) fn knows(&self, line: &Line) -> bool {
        self.last_known(line).is_some()
    }

    /// The place of the last text of a line that is in here, and since when.
    fn last_known(&self, line: &Line) -> Option<(usize, Version)> {
        let mut items = line.items.iter().enumerate().rev();
        items.find_map(|(at, item)| Some((at, self.since_known(&line.tab, item)?)))
    }

    /// What `now` is with the texts of a page that are new here: from the last of them that went in before. `read`: what just
    /// came from the record.
    pub(super) fn with(&self, line: &Line, now: String, read: Option<&str>) -> String {
        // what was read in the record after the text went in that the next is made of may be the next
        let (mut from, since) = self.last_known(line).unwrap_or_default();
        let is_read = |item: &Item| {
            let text = hash(&item.text);
            read == Some(&item.text) || self.outside.iter().any(|(read, at)| *read == text && *at > since)
        };
        let mut items = line.items.iter().enumerate().skip(from + 1).rev();
        let mut now = now;
        if let Some((at, item)) = items.find(|(_, item)| item.posted && is_read(item)) {
            // somebody read it in the record before the page told of it: what it put is here, with that of those it is made of
            let base = &line.items[from].text;
            now = merge(base, &left_of(base, &[&item.text], |_| false), &now);
            from = at;
        }
        line.items[from..].windows(2).fold(now, |now, pair| {
            let (mut base, item) = (pair[0].text.as_str(), &pair[1]);
            if item.name == Named::Read {
                // the page read that since: nobody typed what is other in it
                return now;
            }
            if let Named::Before(draft, _) = &item.name {
                // another page brought an earlier one of that draft
                base = self.before.get(draft).map_or(base, |(_, text)| text);
            }
            if item.keeps {
                // what the record had no more comes back, but for what is at another place by now
                let record = line.record().unwrap_or(&self.record);
                let base = left_of(base, &[&now, record], |gone| has_words(&now, gone));
                merge(&base, &item.text, &now)
            } else {
                merge(base, &item.text, &now)
            }
        })
    }

    /// They are in it now.
    pub(super) fn has(&mut self, line: &Line, version: Version) {
        let last = line.items.last().map(|item| &item.name);
        let is_whole = self.wholes(line).last().map(|item| &item.name) == last;
        let posted = self.wholes(line).filter(|item| item.posted && item.text != self.record);
        let mut posted: Vec<u64> = posted.map(|item| hash(&item.text)).collect();
        if line.saved && line.shows.is_some() {
            // the record had them, and has another now: who saves the same again does so anew
            self.posted.retain(|text| !posted.contains(text));
            posted.clear();
        }
        for text in posted {
            self.posts(text);
        }
        for item in &line.items {
            match item.name {
                Named::Own(no) => self.takes(
                    &line.tab,
                    Took {
                        no,
                        at: version,
                        is_whole,
                    },
                ),
                Named::Before(draft, at) => self.brings(draft, at, &item.text),
                Named::Read | Named::Draft(_) => {}
            }
        }
    }

    /// The text is `new` now. Answers what the other members are sent.
    pub(super) fn becomes(&mut self, new: &str, version: Version) -> Option<Vec<u8>> {
        let edits = changes(&self.text(), new);
        self.make(edits, version)
    }

    /// Make `edits`, the last in the text first, which the page made as its text `no` in that of the version `base`. Answers
    /// what the other members are sent, and whether others changed the text since; none when they cannot be made: that text
    /// is not known any more, or one is not within it.
    pub(super) fn edit(
        &mut self,
        mut edits: Vec<Edit>,
        base: Version,
        version: Version,
        (tab, no): (&str, u64),
    ) -> Option<(Vec<u8>, bool)> {
        let since = self.since(base)?;
        let merged = since < self.made.len();
        let was = self.text_at(since);
        let now = edited(&was, &edits)?;
        let is_within = |at: usize| is_within_word(&was, at);
        if merged
            && edits
                .iter()
                .any(|edit| is_within(edit.at) || is_within(edit.at + edit.out))
        {
            // of some letters of a word, not of whole words: each goes where those are now
            for edit in &mut edits {
                let moved = std::mem::replace(edit, Edit::nothing());
                let made = self.made.iter().skip(since);
                *edit = made.fold(moved, |edit, made| edit.over(&made.edit));
            }
        } else if merged && !edits.is_empty() {
            // what the others did since stays, as in the text of each of them
            let [was, own] = [&was, &now].map(|text| String::from_utf16_lossy(text));
            let text = self.text();
            edits = changes(&text, &merge(&was, &own, &text));
        }
        let update = self.make(edits, version)?;
        let took = Took {
            no,
            at: version,
            // a change of the draft's text says nothing of what the page made before it saw that
            is_whole: self.took.get(tab).is_none_or(|took| took.is_whole),
        };
        self.takes(tab, took);
        Some((update, merged))
    }

    fn make(&mut self, edits: Vec<Edit>, version: Version) -> Option<Vec<u8>> {
        let before = self.doc.transact().state_vector();
        {
            let mut change = self.doc.transact_mut();
            for edit in &edits {
                let (at, out) = (u32::try_from(edit.at).ok()?, u32::try_from(edit.out).ok()?);
                if out > 0 {
                    self.text.remove_range(&mut change, at, out);
                }
                if !edit.put.is_empty() {
                    self.text.insert(&mut change, at, &String::from_utf16_lossy(&edit.put));
                }
            }
        }
        if edits.is_empty() {
            self.keep(Edit::nothing(), version);
        }
        for edit in edits {
            self.keep(edit, version);
        }
        Some(self.doc.transact().encode_state_as_update_v1(&before))
    }

    /// Take what another member made of the text. None for what is no update of it, false when it builds on one that is not
    /// here.
    pub(super) fn merge(&mut self, update: &[u8], version: Version) -> Option<bool> {
        let update = Update::decode_v1(update).ok()?;
        self.doc.transact_mut().apply_update(update).ok()?;
        let new = units(&self.text.get_string(&self.doc.transact()));
        let edit = Edit::between(&self.now, &new).unwrap_or_else(Edit::nothing);
        self.keep(edit, version);
        Some(!self.doc.transact().has_missing_updates())
    }

    fn keep(&mut self, edit: Edit, version: Version) {
        let gone = edit.apply(&mut self.now);
        self.made.push_back(Made { edit, gone, version });
        if self.made.len() > KEPT {
            if let Some(old) = self.made.pop_front() {
                self.first = old.version;
            }
        }
    }
}

fn push(news: &mut Json, name: &str, one: Json) {
    match news.get_mut(name).and_then(Json::as_array_mut) {
        Some(list) => list.push(one),
        None => news[name] = json!([one]),
    }
}
