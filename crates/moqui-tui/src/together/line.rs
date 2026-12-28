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
//! A longer text of a form filled in together. The room alone puts the texts of all together: what is kept here is the text of
//! the user with those it is made of, as far as the room may not have them, each by the name the room knows it by ([`Line`]).
//! It is the browser's line (`WebrootTogether.js`, "the line of a longer text").

use moqui_lib::text_edit::{changes, merge, units, Edit};
use serde_json::{json, Value as Json};

/// The places the server takes in one change.
const MOST_PLACES: usize = 300;
/// The most texts of a line.
const MOST_ITEMS: usize = 10;
/// And of those the most that were saved and not sent.
const MOST_SAVED: usize = 3;
/// The bytes of a text that the server takes.
const MOST_TEXT: usize = 64 * 1024;

/// What the room knows a text by.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Name {
    /// It is the screen's own, which was read in the record.
    Read,
    /// The number the user's client gave it.
    Own(u64),
    /// The version of the draft that it is.
    At(String),
}

#[derive(Clone, Debug)]
struct Item {
    name: Name,
    /// The draft the room has it in, when it has.
    draft: String,
    text: String,
    sent: bool,
    /// The user was asked, and kept it over what the record had.
    keeps: bool,
    /// It was sent to be saved.
    posted: bool,
}

impl Item {
    fn new(name: Name, text: &str) -> Self {
        Self {
            name,
            draft: String::new(),
            text: text.to_string(),
            sent: false,
            keeps: false,
            posted: false,
        }
    }

    fn is(&self, other: &Self) -> bool {
        self.name == other.name && self.text == other.text
    }
}

/// A screen read again may show another text than the user's, until the room answers.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hold {
    shown: String,
    own: String,
}

/// What of the line goes with a save.
#[derive(Clone, Debug)]
enum Posted {
    /// This text of it.
    Text(Item),
    /// What the form showed, and what the user had then.
    Held { hold: Hold, now: String },
}

/// A save of the form that is on its way.
#[derive(Clone, Debug)]
struct Saving {
    posted: Posted,
    /// What the form showed.
    shown: String,
    /// The form shows what the record had since.
    reread: bool,
}

/// The last change that was sent and not answered.
#[derive(Clone, Debug)]
struct Sent {
    no: u64,
    /// The last text that went with it.
    last: Item,
    shows: Option<String>,
    claims: Option<Item>,
}

/// What a room is, as the line is to be sent.
#[derive(Clone, Copy, Debug)]
pub(super) struct Here<'a> {
    /// Which draft there is.
    pub(super) draft: &'a str,
    /// What the screen came with is what the record has.
    pub(super) tellable: bool,
    /// The user is still asked which text they want: nothing is sent before.
    pub(super) asked: bool,
    /// The user leaves: it does not wait for the answer to what was sent before.
    pub(super) last: bool,
}

/// What a form shows of the text.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shows<'a> {
    pub(super) came: &'a str,
    /// None when the field is not on the screen.
    pub(super) now: Option<&'a str>,
    /// Something in it is the user's.
    pub(super) edited: bool,
}

/// What comes of what the room said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Does {
    /// There is something to send.
    pub(super) typed: bool,
    /// This is to be shown.
    pub(super) put: Option<String>,
}

/// The user's text and those it is made of.
#[derive(Clone, Debug)]
pub(super) struct Line {
    /// The last text that the room is known to have, or the one the screen came with.
    first: Item,
    /// Those made of it, each of the one before it, that the room may not have.
    items: Vec<Item>,
    /// What the record had when the first was made, for a draft that knows none of them.
    root: String,
    now: String,
    hold: Option<Hold>,
    /// The text that the user saved last, until the room knows, and the load of the screen then, once it is known to be saved.
    post: Option<(Item, Option<u64>)>,
    saving: Option<Saving>,
    sent: Option<Sent>,
    /// An answer came on this connection.
    heard: bool,
    /// The line is to be sent, also with nothing new.
    asks: bool,
    /// What the record has, as the room was told.
    told: Option<String>,
    refused: Option<String>,
    /// What another put in the form.
    theirs: Option<String>,
    /// The screen is another: of what was before only what was saved is still to be told.
    is_other: bool,
    /// It is to be sent when the time comes.
    pub(super) due: bool,
}

/// What was changed between two texts, as it is sent: in no more places than the server takes, and one that changes nothing.
fn edits_of(old: &str, new: &str) -> Json {
    let mut edits = changes(old, new);
    if edits.is_empty() {
        edits.push(Edit::nothing());
    }
    if edits.len() > MOST_PLACES {
        edits = Edit::between(&units(old), &units(new)).into_iter().collect();
    }
    let put = |edit: Edit| json!([edit.at, edit.out, String::from_utf16_lossy(&edit.put)]);
    edits.into_iter().map(put).collect()
}

impl Line {
    pub(super) fn new(text: &str) -> Self {
        Self {
            first: Item::new(Name::Read, text),
            items: Vec::new(),
            root: text.to_string(),
            now: text.to_string(),
            hold: None,
            post: None,
            saving: None,
            sent: None,
            heard: false,
            asks: false,
            told: None,
            refused: None,
            theirs: None,
            is_other: false,
            due: false,
        }
    }

    fn last(&self) -> &Item {
        self.items.last().unwrap_or(&self.first)
    }

    /// The place of a text among them all.
    fn place(&self, item: &Item) -> Option<usize> {
        std::iter::once(&self.first)
            .chain(&self.items)
            .position(|one| one.is(item))
    }

    fn has_nothing(&self) -> bool {
        self.items.is_empty() && self.now == self.first.text
    }

    /// What the user has: what the form shows, but for what it does not show yet.
    fn now_of(&self, shown: Option<&str>) -> String {
        match (shown, &self.hold) {
            (None, _) => self.now.clone(),
            (Some(shown), None) => shown.to_string(),
            (Some(shown), Some(hold)) if shown == hold.shown => hold.own.clone(),
            (Some(shown), Some(hold)) => merge(&hold.shown, shown, &hold.own),
        }
    }

    /// Whether the text that the form shows is what another put there.
    pub(super) fn is_theirs(&self, shown: Option<&str>) -> bool {
        self.theirs.is_some() && self.theirs.as_deref() == shown
    }

    /// What the others put there is the user's own from now on.
    pub(super) fn is_left(&mut self) {
        (self.theirs, self.due) = (None, false);
    }

    /// The form is of another screen. Whether there is still something to tell of what the user saved.
    pub(super) fn is_other(&mut self) -> bool {
        (self.is_other, self.theirs, self.due) = (true, None, false);
        self.post.is_some()
    }

    /// Whether the room has all of it.
    pub(super) fn is_settled(&self) -> bool {
        self.sent.is_none() && !self.due
    }

    /// How long the text is that the others have.
    pub(super) fn size(&self) -> usize {
        self.first.text.len()
    }

    pub(super) fn is_asking(&self) -> bool {
        self.asks
    }

    /// Whether the next change goes when the last is answered.
    pub(super) fn waits(&self) -> bool {
        self.sent.is_some() && !self.asks
    }

    pub(super) fn is_refused(&self) -> bool {
        self.refused.is_some()
    }

    /// The text of the draft was saved as it was at `version`. Whether that is what the form shows.
    pub(super) fn is_saved(&mut self, version: &str, shown: Option<&str>, draft: &str) -> bool {
        let is_at = matches!(&self.first.name, Name::At(at) if !super::later(at, version));
        if !is_at || !self.items.is_empty() || self.first.draft != draft {
            return false;
        }
        // the record has it, and another draft may be made of that
        self.root.clone_from(&self.first.text);
        shown == Some(self.first.text.as_str())
    }

    /// What was sent was not taken.
    pub(super) fn busy(&mut self) {
        (self.sent, self.asks, self.due) = (None, true, true);
    }

    /// See what the user typed. Whether that is new.
    pub(super) fn notice(&mut self, shown: Option<&str>) -> bool {
        self.now = self.now_of(shown);
        self.now != self.last().text && self.refused.as_ref() != Some(&self.now)
    }

    // ---- the screen ----

    /// The screen was read again. What the user has goes on, also where it shows what the record has. `wanted`: the user fills
    /// the form in with others.
    pub(super) fn anew(&mut self, shows: Shows, wanted: bool) {
        if std::mem::take(&mut self.is_other) {
            self.takes_theirs(shows.now.unwrap_or(shows.came));
        }
        let is_same = shows.now == Some(&self.now) && self.told.as_deref() == Some(shows.came);
        if is_same && wanted && self.post.is_none() && self.hold.is_none() {
            // the room knows all that
            self.theirs.take_if(|_| !shows.edited);
            if let Some(saving) = self.saving.as_mut().filter(|_| !shows.edited) {
                saving.reread = true;
            }
            return;
        }
        (self.hold, self.sent, self.heard) = (None, None, false);
        if !shows.edited {
            self.theirs = None;
            if let Some(saving) = &mut self.saving {
                saving.reread = true;
            }
        }
        if let Some((item, _)) = self.post.clone().filter(|(_, load)| load.is_some()) {
            // what they saved the screen has by now
            let at = self.place(&item);
            if let Some(at) = at.filter(|_| !wanted) {
                // who fills it in alone goes on from that
                self.first = Item::new(Name::Read, &item.text);
                self.items.drain(..at);
            }
            if at.unwrap_or(0) == 0 || !wanted {
                (self.root, self.post) = (item.text, None);
            }
        }
        let shown = shows.now.unwrap_or(&self.now).to_string();
        if self.has_nothing() && (shown != self.now || self.first.name == Name::Read) {
            *self = Self {
                post: self.post.take(),
                saving: self.saving.take(),
                theirs: self.theirs.take(),
                due: self.due,
                ..Self::new(shows.came)
            };
        } else if shown != self.now {
            self.hold = Some(Hold {
                shown,
                own: self.now.clone(),
            });
        }
        self.now = self.now_of(shows.now);
        self.asks = true;
    }

    /// The screen was looked at, and is as it was: the room is told again what the record has.
    pub(super) fn looked(&mut self) {
        self.told = None;
        self.asks = true;
    }

    /// The user was asked, and took what the form shows: only what they saved is still to be told.
    pub(super) fn takes_theirs(&mut self, shown: &str) {
        let before = std::mem::replace(self, Self::new(shown));
        self.saving = before.saving;
        self.due = before.due;
        if let Some((item, load)) = before.post {
            match before.items.iter().position(|one| one.is(&item)) {
                Some(at) => {
                    (self.first, self.items) = (before.first, before.items);
                    self.items.truncate(at + 1);
                }
                None => self.first = item.clone(),
            }
            if item.text != shown {
                self.hold = Some(Hold {
                    shown: shown.to_string(),
                    own: item.text.clone(),
                });
            }
            self.root = before.root;
            self.now.clone_from(&item.text);
            self.post = Some((item, load));
        }
        self.asks = true;
    }

    /// The user was asked, and keeps their own, or what they made of both, which the form shows.
    pub(super) fn keeps(&mut self, shown: &str, no: &mut u64) {
        (self.hold, self.theirs) = (None, None);
        self.now = shown.to_string();
        match self.items.last_mut() {
            Some(last) if last.text == shown && !last.sent => last.keeps = true,
            _ => {
                *no += 1;
                let mut item = Item::new(Name::Own(*no), shown);
                item.keeps = true;
                self.items.push(item);
            }
        }
        self.asks = true;
    }

    // ---- what the room says ----

    /// The draft came, with this of the text that is not `unsaved`, or `saved`. Whether there is something to say.
    pub(super) fn enters(&mut self, shows: Shows, here: Here, unsaved: bool, saved: Option<(&str, &str)>) -> bool {
        if std::mem::take(&mut self.is_other) {
            self.takes_theirs(shows.now.unwrap_or(shows.came));
        }
        (self.sent, self.heard, self.told) = (None, false, None);
        self.now = self.now_of(shows.now);
        let nothing = self.has_nothing() && self.hold.is_none() && self.post.is_none();
        if let Some((text, version)) = saved.filter(|(text, _)| nothing && *text == self.now && *text == shows.came) {
            self.is_at(text, version, here.draft);
            (self.root, self.told) = (text.to_string(), Some(text.to_string()));
            self.heard = true;
            return false;
        }
        // nobody has anything to say of it
        if nothing && !unsaved && saved.is_none() && !here.tellable {
            return false;
        }
        self.asks = true;
        true
    }

    /// The draft is said once more.
    pub(super) fn again(&mut self) {
        (self.sent, self.heard, self.asks) = (None, false, true);
    }

    fn is_at(&mut self, text: &str, version: &str, draft: &str) {
        self.first = Item::new(Name::At(version.to_string()), text);
        self.first.draft = draft.to_string();
        self.items.clear();
        self.hold = None;
    }

    /// Another changed it.
    pub(super) fn takes(&mut self, value: &str, version: &str, shows: Shows, here: Here) -> Does {
        // the answer to what was sent has it
        if self.sent.is_some() {
            return Does::default();
        }
        let at = match &self.first.name {
            Name::At(at) if self.heard && self.items.is_empty() && !here.asked => at.clone(),
            _ => {
                self.asks = true;
                return Does {
                    typed: true,
                    ..Does::default()
                };
            }
        };
        if !super::later(version, &at) {
            return Does::default();
        }
        let base = self.first.text.clone();
        self.is_text(&base, value, version, shows, here)
    }

    /// The text of all is this now, of which the user's is made of `base`: theirs goes in around what the user typed since.
    fn is_text(&mut self, base: &str, value: &str, version: &str, shows: Shows, here: Here) -> Does {
        self.now = self.now_of(shows.now);
        let all = merge(base, &self.now, value);
        // a text the user typed in stays theirs, whatever another puts beside that
        let users = self.now != base || (self.hold.is_none() && shows.edited && !self.is_theirs(shows.now));
        self.is_at(value, version, here.draft);
        self.now.clone_from(&all);
        let put = shows.now.is_some_and(|shown| shown != all);
        if put {
            self.theirs = (!users).then(|| all.clone());
        }
        Does {
            typed: all != value,
            put: put.then_some(all),
        }
    }

    /// The answer to what was sent.
    pub(super) fn acked(&mut self, message: &Json, shows: Shows, here: Here) -> Does {
        let no = message.get("no").and_then(Json::as_u64);
        let is = |key: &str| message.get(key).and_then(Json::as_bool) == Some(true);
        let Some(sent) = self.sent.take_if(|sent| Some(sent.no) == no) else {
            return Does::default();
        };
        self.due = false;
        let asks = Does {
            typed: true,
            ..Does::default()
        };
        if is("again") {
            // the version it was made in is not there any more
            (self.heard, self.asks) = (false, true);
            return asks;
        }
        let Some(version) = message.get("version").and_then(Json::as_str) else {
            return self.is_not_taken(sent, shows, here);
        };
        (self.heard, self.refused) = (true, None);
        if let Some((item, _)) = self
            .post
            .take_if(|(item, _)| sent.claims.as_ref().is_some_and(|one| one.is(item)))
        {
            self.root = item.text;
        }
        if let Some(shown) = sent.shows.filter(|_| is("shown")) {
            (self.told, self.root) = (Some(shown.clone()), shown);
        }
        let at = self.items.iter().position(|item| item.is(&sent.last));
        if at.map_or(0, |at| at + 1) < self.items.len() {
            // the user saved since, or kept their own: that is made of what was sent, and goes now
            if let Some(at) = at {
                self.first = self.items.drain(..=at).next_back().unwrap_or(sent.last);
                self.first.draft = here.draft.to_string();
            }
            self.asks = true;
            return asks;
        }
        let value = message.get("value").and_then(Json::as_str).unwrap_or(&sent.last.text);
        let mut does = self.is_text(&sent.last.text, value, version, shows, here);
        if self.post.as_ref().is_some_and(|(_, load)| load.is_some()) {
            (self.asks, does.typed) = (true, true);
        }
        does
    }

    /// The room does not take the text: it stays here. What somebody saved since is put in it here then, as the next save would take
    /// that out of the record.
    fn is_not_taken(&mut self, sent: Sent, shows: Shows, here: Here) -> Does {
        let post = self.post.as_ref().map(|(item, _)| item.clone());
        let is_post = |item: &Item| post.as_ref().is_some_and(|post| post.is(item));
        self.items.retain(|item| !item.is(&sent.last) || is_post(item));
        self.refused = Some(sent.last.text);
        let mut does = Does::default();
        if let Some(record) = sent.shows.filter(|_| !here.asked) {
            let base = post.map_or_else(|| self.root.clone(), |post| post.text);
            let all = merge(&base, &self.now_of(shows.now), &record);
            if shows.now.is_some_and(|shown| shown != all) {
                self.theirs = (all == record || self.is_theirs(shows.now)).then(|| all.clone());
                does.put = Some(all.clone());
            }
            (self.now, self.root, self.post, self.hold) = (all, record, None, None);
        }
        // the texts between may have been too much, and no line with a longer one is taken, however short the text is by now
        let is_long = self.first.text.len() > MOST_TEXT && self.root.len() <= MOST_TEXT;
        if is_long {
            self.first = Item::new(Name::Read, &self.root);
        }
        if is_long || !self.items.is_empty() {
            self.items.clear();
            (self.refused, self.asks, does.typed) = (None, true, true);
        }
        does
    }

    // ---- what goes ----

    /// What the user has, as it is sent.
    pub(super) fn sends(&mut self, shows: Shows, here: Here, no: &mut u64) -> Option<Json> {
        let is_new = self.notice(shows.now);
        let is = self.now == self.last().text;
        let waits = self.waits() && !here.last;
        let told = self.told.as_deref() == Some(shows.came);
        let record = (!told && here.tellable).then_some(shows.came);
        // one that was refused goes again only with a text of the record that it has not
        let is_refused = !is && !is_new && record.is_none_or(|record| record == self.root);
        if (!is_new && !self.asks) || is_refused || waits || here.asked {
            return None;
        }
        let claims = self.post.clone().and_then(|(item, load)| Some((item, load?)));
        let is_quiet = self.heard && !self.asks && self.sent.is_none() && self.items.is_empty();
        let base = match &self.first.name {
            Name::At(at) if is_quiet && record.is_none() && claims.is_none() => Some(at.clone()),
            _ => None,
        };
        // a line is not to grow without end: the rest goes when this was answered
        *no += 1;
        if !is && self.items.len() < MOST_ITEMS {
            self.items.push(Item::new(Name::Own(*no), &self.now));
        }
        let mut message = match base {
            Some(base) => json!({ "base": base, "edit": edits_of(&self.first.text, &self.now) }),
            None => self.whole(record, here.draft),
        };
        if let Some((_, load)) = &claims {
            message["saved"] = Json::from(*load);
        }
        message["no"] = Json::from(*no);
        self.asks = false;
        self.sent = Some(Sent {
            no: *no,
            last: self.last().clone(),
            shows: record.map(str::to_string),
            claims: claims.map(|(item, _)| item),
        });
        for item in &mut self.items {
            item.sent = true;
        }
        Some(message)
    }

    /// The line as it is sent: each text by what was changed in the one before it. `p`: it was sent to be saved, `k`: the user
    /// kept it.
    fn whole(&self, record: Option<&str>, draft: &str) -> Json {
        let post = self.post.as_ref().map(|(item, _)| item);
        let root = Item::new(Name::Read, &self.root);
        let mut list: Vec<&Item> = std::iter::once(&self.first).chain(&self.items).collect();
        if let Some(post) = post.filter(|post| self.place(post).is_none()) {
            list.insert(0, post);
        }
        // the draft may know none of them
        if self.first.name != Name::Read && self.first.draft != draft {
            list.insert(0, &root);
        }
        let mut before: Option<&str> = None;
        let sent: Vec<Json> = list
            .iter()
            .map(|one| {
                let name = match &one.name {
                    Name::Read => Json::from(""),
                    Name::Own(no) => Json::from(*no),
                    Name::At(at) if one.draft == draft => Json::from(at.as_str()),
                    Name::At(at) => Json::from(format!("{}/{at}", one.draft)),
                };
                let text = before.map_or_else(|| Json::from(one.text.as_str()), |before| edits_of(before, &one.text));
                before = Some(&one.text);
                let is_posted = one.posted || post.is_some_and(|post| post.is(one));
                let flags = [(is_posted, "p"), (one.keeps, "k")];
                let flags: String = flags.iter().filter(|(is, _)| *is).map(|(_, flag)| *flag).collect();
                if flags.is_empty() {
                    json!([name, text])
                } else {
                    json!([name, text, flags])
                }
            })
            .collect();
        let mut message = json!({ "line": sent });
        if let Some(record) = record {
            let at = list.iter().position(|one| one.text == record);
            message["shows"] = at.map_or_else(|| Json::from(record), Json::from);
        }
        message
    }

    // ---- saves ----

    /// The form is sent to be saved: of what it shows the line has a text.
    pub(super) fn posts(&mut self, shown: &str, no: &mut u64) {
        let saving = |posted: Posted| Saving {
            posted,
            shown: shown.to_string(),
            reread: false,
        };
        // what the form does not show is not saved: the others hear of the save as of any other's
        if let Some(hold) = self.hold.clone() {
            let now = self.now_of(Some(shown));
            self.saving = Some(saving(Posted::Held { hold, now }));
            return;
        }
        self.now = shown.to_string();
        // of those saved before, which others may have read, the last few
        let is_saved = |item: &Item| item.posted && !item.sent;
        let mut left = self.items.iter().filter(|item| is_saved(item)).count();
        self.items.retain(|item| {
            let is_late = is_saved(item) && left <= MOST_SAVED;
            left -= usize::from(is_saved(item));
            item.sent || item.keeps || is_late
        });
        if self.last().text != shown {
            *no += 1;
            self.items.push(Item::new(Name::Own(*no), shown));
        }
        let last = self.items.last_mut().unwrap_or(&mut self.first);
        last.posted = true;
        let last = last.clone();
        let is_there = matches!(last.name, Name::At(_));
        self.post = Some((last.clone(), None));
        self.saving = Some(saving(Posted::Text(last)));
        // the others may read it in the record before the answer comes
        self.asks |= !is_there;
    }

    /// The answer to the save. The text that the form showed then, when it is still of that screen.
    pub(super) fn saved(&mut self, ok: bool, load: u64) -> Option<String> {
        let Saving { posted, shown, reread } = self.saving.take()?;
        let shown = (ok && !reread).then_some(shown);
        match posted {
            Posted::Held { hold: was, now } => {
                // what the user typed in what the form showed is saved, so it is not told as theirs, unless it was already
                let is_new = ok && self.last().text == was.own;
                if let Some(hold) = self.hold.as_mut().filter(|_| is_new) {
                    if *hold == was {
                        if let Some(shown) = &shown {
                            hold.shown.clone_from(shown);
                        }
                    }
                    hold.own = merge(&now, &hold.own, &was.own);
                }
            }
            Posted::Text(item) => {
                if self.post.as_ref().is_some_and(|(post, _)| post.is(&item)) {
                    self.post = ok.then_some((item, Some(load)));
                    self.asks |= ok;
                }
            }
        }
        shown
    }
}
