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
//! A form filled in together with others (docs/logic/Entity-Watch.md, "Editing a form together"), as the terminal has it:
//! the values of the one draft, what is sent of the user's own, and where the others are. What comes and goes is what
//! `notws/form.rs` of the host takes and sends; the browser's side is `WebrootTogether.js`, whose rules these are. A [`Room`]
//! knows no screen: it is given the values of the form ([`Values`]) and says which to put there.
//!
//! Of each shared field three things are kept apart ([`Field`]), and stay so while the user is out of the room, without a
//! connection, or has a screen read again:
//!
//! - The **base**: what the value in the form was made of, which is what the others had when this user was told of it last,
//!   or sent it. Where the form shows another value the difference is the user's own, and the others do not have it yet:
//!   that, and nothing else, is ever sent. A change that was not answered (`flying`) says what the base was before it, as
//!   nobody knows whether it arrived until the draft comes again.
//! - What is **theirs**: a value another put in the form, for as long as that shows it. It is no edit of the user's, who is
//!   not asked about it and to whom it is not kept. A longer text that the user typed in too is the user's.
//! - What the **screen came with** ([`Values::first`]), on which a field stands that nobody edited.
//!
//! So who comes back to a room compares the form with the base, not with the screen: what the others typed is not sent as
//! the user's, a text is not put in twice, and what was typed meanwhile goes out, or is asked about where another typed
//! too. When the draft has nothing of a field, the server says whether it was saved, which the form then stands on, or the
//! draft is a new one, which gets the user's own values again. A screen read again makes the record's values the base of the
//! fields nobody edited ([`Room::reread`]); a screen gone to, and edits given up, begin with none ([`Room::remade`],
//! [`Room::quit`]).
//!
//! A save goes when all that was typed is in the draft ([`Room::settled`]), so the server can be told of each value that it
//! is saved. When there was no answer it goes all the same, and what it had is told when the draft is there again
//! ([`Owed`]): the draft then has older values than the record, which must not come back.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use moqui_lib::text_edit::{units, Edit};
use serde_json::{json, Value as Json};

use crate::model::Choice;

/// What is typed is sent this long after, once for keys that come together.
const TYPED: Duration = Duration::from_millis(200);
/// The waits before a join is tried again.
const RETRIES: [u64; 5] = [1500, 3000, 6000, 15_000, 30_000];
/// How long a save of another may take.
const SAVING: Duration = Duration::from_secs(20);
/// For how long a screen changed after another's save is taken for its work.
const SAVED: Duration = Duration::from_secs(20);
/// The places of a longer text the server takes in one change.
const MOST_PLACES: usize = 300;
/// The longest a comparison of two texts takes before the rest is taken for one change.
const COMPARE: Duration = Duration::from_millis(100);

/// How the value of a field is written between those who fill in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// A number input's own value, which no locale changes.
    Plain,
    Number,
    /// A longer text, of which only what was changed is sent.
    Long,
    Choice,
    Choices,
    /// A date and time, sent as the instant it is.
    Instant,
    /// A date or a time alone, whose text is the same for all.
    Date,
    /// A text with a mask.
    Masked,
}

impl Kind {
    /// Their names, which the server is told as the user joins.
    pub const ALL: [&str; 9] = [
        "text", "plain", "number", "long", "choice", "choices", "instant", "date", "masked",
    ];

    /// The kind the server names; none for one this client does not know, whose field is left alone.
    pub fn of(name: &str) -> Option<Self> {
        Some(match name.split(' ').next().unwrap_or_default() {
            "text" => Self::Text,
            "plain" => Self::Plain,
            "number" => Self::Number,
            "long" => Self::Long,
            "choice" => Self::Choice,
            "choices" => Self::Choices,
            "instant" => Self::Instant,
            "date" => Self::Date,
            "masked" => Self::Masked,
            _ => return None,
        })
    }
}

/// How the user's own values are written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    pub decimal: String,
    pub thousands: String,
    /// The user's time zone; none leaves dates with a time out.
    pub zone: Option<jiff::tz::TimeZone>,
}

/// What of a field its values are written by.
#[derive(Clone, Debug)]
pub struct Written {
    pub kind: Kind,
    pub locale: Locale,
    /// The `strftime` form of a date's format.
    pub format: Option<String>,
    /// The mask of a text ([`crate::edit::Limits`]).
    pub mask: String,
    /// The choices of a check, whose value may be one that is none of them ("N").
    pub options: Option<Vec<Choice>>,
}

impl Written {
    /// The value `shown` in the form as it is sent; none for one that is not finished, or cannot be read.
    pub fn out(&self, shown: &str) -> Option<Json> {
        match self.kind {
            Kind::Text => Some(Json::from(shown)),
            Kind::Long => Some(Json::from(shown.replace("\r\n", "\n").replace('\r', "\n"))),
            Kind::Plain => plain_number(shown.trim()).map(Json::from),
            Kind::Number => {
                let mut plain = shown.trim().to_string();
                if !self.locale.thousands.is_empty() {
                    plain = plain.replace(&self.locale.thousands, "");
                }
                if !self.locale.decimal.is_empty() {
                    plain = plain.replacen(&self.locale.decimal, ".", 1);
                }
                plain_number(&plain).map(Json::from)
            }
            Kind::Choice => Some(if shown.is_empty() {
                Json::Null
            } else {
                Json::from(shown)
            }),
            Kind::Choices => {
                let is_one = |value: &&str| {
                    !value.is_empty()
                        && self
                            .options
                            .as_ref()
                            .is_none_or(|all| all.iter().any(|one| one.value == **value))
                };
                Some(shown.split(',').filter(is_one).map(Json::from).collect())
            }
            Kind::Date => {
                let shown = shown.trim();
                (is_blank(shown) || self.is_date(shown)).then(|| Json::from(if is_blank(shown) { "" } else { shown }))
            }
            Kind::Masked => (is_blank(shown) || crate::edit::is_whole(shown, &self.mask))
                .then(|| Json::from(if is_blank(shown) { "" } else { shown })),
            Kind::Instant => {
                let shown = shown.trim();
                if is_blank(shown) {
                    return Some(Json::Null);
                }
                let (format, zone) = (self.format.as_deref()?, self.locale.zone.clone()?);
                let whole = jiff::civil::DateTime::strptime(format, shown)
                    .ok()
                    .filter(|at| at.strftime(format).to_string() == shown);
                // a date alone is its first moment, as when it is saved
                let at = whole.or_else(|| {
                    let date = jiff::civil::Date::strptime("%Y-%m-%d", shown).ok()?;
                    (date.to_string() == shown).then(|| date.at(0, 0, 0, 0))
                })?;
                let at = zone.to_ambiguous_timestamp(at).compatible().ok()?;
                Some(Json::from(at.as_millisecond()))
            }
        }
    }

    /// Whether `shown` is a whole date or time in the field's format.
    fn is_date(&self, shown: &str) -> bool {
        let Some(format) = self.format.as_deref() else {
            return false;
        };
        let date = jiff::civil::Date::strptime(format, shown).map(|date| date.strftime(format).to_string());
        let time = || jiff::civil::Time::strptime(format, shown).map(|time| time.strftime(format).to_string());
        date.or_else(|_| time()).is_ok_and(|same| same == shown)
    }

    /// The value `sent` as the form shows it; none for one that cannot be shown.
    pub fn shown(&self, sent: &Json) -> Option<String> {
        let text = |value: &Json| match value {
            Json::Null => Some(String::new()),
            Json::String(text) => Some(text.clone()),
            Json::Number(number) => Some(number.to_string()),
            _ => None,
        };
        match self.kind {
            Kind::Text | Kind::Long | Kind::Plain | Kind::Choice | Kind::Date | Kind::Masked => text(sent),
            Kind::Number => {
                let plain = text(sent)?;
                Some(if self.locale.decimal.is_empty() {
                    plain
                } else {
                    plain.replacen('.', &self.locale.decimal, 1)
                })
            }
            Kind::Choices => {
                let list = sent.as_array()?;
                Some(list.iter().map(text).collect::<Option<Vec<_>>>()?.join(","))
            }
            Kind::Instant => {
                if sent.is_null() {
                    return Some(String::new());
                }
                let at = jiff::Timestamp::from_millisecond(sent.as_i64()?).ok()?;
                let shown = at.to_zoned_datetime(self.locale.zone.clone()?).datetime();
                Some(shown.strftime(self.format.as_deref()?).to_string())
            }
        }
    }
}

/// Whether a date or a text with a mask is empty: a browser's control shows the places of it then, as `____-__-__`.
fn is_blank(text: &str) -> bool {
    text.is_empty() || (text.contains('_') && !text.chars().any(char::is_alphanumeric))
}

/// `text` when it is empty or a number with a point and no other separator.
fn plain_number(text: &str) -> Option<&str> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let all = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let number = all(whole) && all(part) && !(whole.is_empty() && part.is_empty());
    (text.is_empty() || number).then_some(text)
}

/// Whether two values are one: none is null.
fn alike(one: Option<&Json>, two: Option<&Json>) -> bool {
    one.unwrap_or(&Json::Null) == two.unwrap_or(&Json::Null)
}

/// Whether the version `one` is after `two`: `clock-member[-step]`.
fn later(one: &str, two: &str) -> bool {
    let parts = |version: &str| {
        let mut parts = version.split('-').map(|part| part.parse::<u64>().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        (next(), next(), next())
    };
    parts(one) > parts(two)
}

// ---- longer texts ----

/// The words of a text, each other character on its own.
fn words(text: &str) -> Vec<&str> {
    let of_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut list = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        let next = chars.peek().copied();
        if of_word(ch) && next.is_some_and(|(_, next)| of_word(next)) {
            continue;
        }
        let end = next.map_or(text.len(), |(at, _)| at);
        list.push(&text[start..end]);
        start = end;
    }
    list
}

/// What makes `new` of `old`, by words, the last in the text first: each then stands where it says when those before it in
/// the list were made. What stayed between two changes is of neither, so it is there once when both sides changed around it.
pub fn changes(old: &str, new: &str) -> Vec<Edit> {
    if old == new {
        return Vec::new();
    }
    let (from, to) = (words(old), words(new));
    let until = Instant::now() + COMPARE;
    let steps = similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &from, &to, Some(until));
    let mut list: Vec<Edit> = Vec::new();
    let mut place = 0;
    // the step before was a change too, which this one is then a part of
    let mut going_on = false;
    for step in steps {
        let gone = units(&from[step.old_range()].concat());
        if matches!(step, similar::DiffOp::Equal { .. }) {
            place += gone.len();
            going_on = false;
            continue;
        }
        let put = units(&to[step.new_range()].concat());
        match list.last_mut().filter(|_| going_on) {
            Some(edit) => {
                edit.out += gone.len();
                edit.put.extend(put);
            }
            None => list.push(Edit {
                at: place,
                out: gone.len(),
                put,
            }),
        }
        place += gone.len();
        going_on = true;
    }
    let old = units(old);
    // within a word that is another now, only what is another in it
    for edit in &mut list {
        if edit.out > 0 && !edit.put.is_empty() {
            if let Some(within) = Edit::between(&old[edit.at..edit.at + edit.out], &edit.put) {
                *edit = Edit {
                    at: edit.at + within.at,
                    ..within
                };
            }
        }
    }
    list.reverse();
    list
}

/// The user's text and another's, both made of `base`, as one.
pub fn merge(base: &str, mine: &str, theirs: &str) -> String {
    if mine == base || mine == theirs {
        return theirs.to_string();
    }
    if theirs == base {
        return mine.to_string();
    }
    let others = changes(base, theirs);
    let mut all = units(theirs);
    for edit in changes(base, mine) {
        others.iter().fold(edit, Edit::over).apply(&mut all);
    }
    String::from_utf16_lossy(&all)
}

/// Which of the words `new` are of `old` too.
fn of_both(old: &[&str], new: &[&str]) -> Vec<bool> {
    let mut found = vec![false; new.len()];
    let until = Instant::now() + COMPARE;
    for step in similar::capture_diff_slices_deadline(similar::Algorithm::Myers, old, new, Some(until)) {
        if matches!(step, similar::DiffOp::Equal { .. }) {
            found[step.new_range()].fill(true);
        }
    }
    found
}

/// The same where nobody knows what of it the two had of each other: each has some of a draft that is gone. A word both
/// have is there once, one of `base` that either took out is gone, and each keeps what it alone has.
pub fn union(base: &str, mine: &str, theirs: &str) -> String {
    if mine == base || mine == theirs {
        return theirs.to_string();
    }
    if theirs == base {
        return mine.to_string();
    }
    let (words_of_base, own, others) = (words(base), words(mine), words(theirs));
    let (own_of_base, others_of_base) = (of_both(&words_of_base, &own), of_both(&words_of_base, &others));
    let until = Instant::now() + COMPARE;
    let mut all = String::new();
    for step in similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &own, &others, Some(until)) {
        if matches!(step, similar::DiffOp::Equal { .. }) {
            all.extend(own[step.old_range()].iter().copied());
            continue;
        }
        all.extend(step.old_range().filter(|at| !own_of_base[*at]).map(|at| own[at]));
        all.extend(step.new_range().filter(|at| !others_of_base[*at]).map(|at| others[at]));
    }
    all
}

/// Where the place `at`, in characters, of the text `old` is in `new`.
pub fn moved(old: &str, new: &str, at: usize) -> usize {
    let before: usize = old.chars().take(at).map(char::len_utf16).sum();
    let place = changes(old, new).iter().fold(before, |place, edit| edit.moved(place));
    let mut passed = 0;
    new.chars()
        .take_while(|ch| {
            passed += ch.len_utf16();
            passed <= place
        })
        .count()
}

// ---- the room ----

/// The values of the form as they are sent, by field, and what is to be put there.
#[derive(Clone, Debug, Default)]
pub struct Values {
    /// What each field shows. None in it for one that is not finished.
    pub now: BTreeMap<String, Json>,
    /// What the screen came with, or a control put there since.
    pub first: BTreeMap<String, Json>,
    /// The fields that show another value than that, whoever it is of.
    pub edited: BTreeSet<String>,
    /// The others' values, to be put in the form.
    pub puts: BTreeMap<String, Json>,
    /// The fields of those that the user typed another value in: theirs is put, and the user is asked.
    pub asks: Vec<String>,
    /// The fields whose value is what is saved now.
    pub saved: Vec<String>,
    /// The fields that were saved with another value than the form shows by now, as the user typed on.
    pub passed: Vec<String>,
    /// The fields whose value the others do not get, as it is too long.
    pub refused: Vec<String>,
}

impl Values {
    fn put(&mut self, name: &str, value: &Json) {
        self.now.insert(name.to_string(), value.clone());
        self.puts.insert(name.to_string(), value.clone());
    }

    fn text(&self, name: &str) -> String {
        text_of(self.now.get(name))
    }
}

fn text_of(value: Option<&Json>) -> String {
    value.and_then(Json::as_str).unwrap_or_default().to_string()
}

/// A change of the user's that the server has not answered yet.
#[derive(Clone, Debug)]
struct Flying {
    no: u64,
    value: Json,
    /// What the others had before it, and before any sent earlier that was not answered either.
    base: Json,
}

/// What a save of the user's own had of a field whose last change was on its way: neither is unsaved any more.
#[derive(Clone, Debug)]
struct Owed {
    value: Json,
    flying: Option<Json>,
}

impl Owed {
    /// Whether what the draft has was saved with it.
    fn has(&self, value: &Json) -> bool {
        self.value == *value || self.flying.as_ref() == Some(value)
    }
}

/// What was sent of a field with a save.
#[derive(Clone, Debug)]
struct Sent {
    owed: Owed,
    /// The version of the draft that the value was made of, whatever it is.
    version: Option<String>,
}

/// A field that is shared, as the user and the others have it (see the module).
#[derive(Clone, Debug)]
struct Field {
    kind: Kind,
    /// What the value here was made of. None before the first draft came.
    base: Option<Json>,
    /// The draft's version of the field and its value there, when it has one.
    version: Option<(String, Json)>,
    /// What another put here, while the form shows it.
    theirs: Option<Json>,
    flying: Option<Flying>,
    /// Another's text that came while a change of the user's was on its way.
    later: Option<(String, Json)>,
    /// The user changed it, which is to be sent.
    due: bool,
    /// The next change goes with the text it is made in, as the server does not know the version of that any more.
    whole: bool,
    /// A value the server does not take: not sent again before it is another.
    refused: Option<Json>,
    owed: Option<Owed>,
}

impl Field {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            base: None,
            version: None,
            theirs: None,
            flying: None,
            later: None,
            due: false,
            whole: false,
            refused: None,
            owed: None,
        }
    }

    /// Whether `now`, what the form shows, is what another put there.
    fn is_theirs(&self, now: Option<&Json>) -> bool {
        self.theirs.is_some() && now.is_some() && alike(self.theirs.as_ref(), now)
    }

    /// What the others had when this was heard of last: with the change that was on its way when it `arrived`. None when
    /// nothing was heard.
    fn agreed(&mut self, arrived: impl FnOnce(&Flying) -> bool) -> Option<Json> {
        let Some(flying) = self.flying.take() else {
            return self.base.take();
        };
        let arrived = arrived(&flying);
        Some(if arrived { flying.value } else { flying.base })
    }
}

/// The place of one form in the room of those who fill it in.
#[derive(Clone, Debug, Default)]
pub struct Room {
    joined: bool,
    /// Which draft it is: what was heard of one that is gone says nothing of what the next has.
    draft: String,
    /// The fields the server lets this user share, by its word. They stay when the user is out of the room.
    fields: BTreeMap<String, Field>,
    /// Who is in the room, by their marks, and the field each is in.
    peers: Vec<(String, String)>,
    /// Who fills it in together, while this user does not.
    offers: Vec<String>,
    saving: Option<(String, Instant)>,
    saved_at: Option<Instant>,
    /// The user saves: what is typed goes out at once.
    hurry: bool,
    /// What was sent with the save that is on its way.
    sent: Option<BTreeMap<String, Sent>>,
    /// The version of the draft that the user's last save had of each field: neither it nor an earlier one is unsaved.
    saves: BTreeMap<String, String>,
    /// The fields the user knows to be too long to share.
    too_long: BTreeSet<String>,
    /// What there is to say of something that was heard.
    say: Vec<Json>,
    no: u64,
    tries: usize,
    join_at: Option<Instant>,
    send_at: Option<Instant>,
    focus: String,
}

impl Room {
    /// The room of a form on screen now. Its changes are numbered after those of any room before it: the server knows the
    /// tab's last by its number.
    pub fn new() -> Self {
        Self {
            no: u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or_default(),
            ..Self::default()
        }
    }

    pub fn is_joined(&self) -> bool {
        self.joined
    }

    pub fn peers(&self) -> &[(String, String)] {
        &self.peers
    }

    pub fn offers(&self) -> &[String] {
        &self.offers
    }

    pub fn shares(&self, name: &str) -> bool {
        self.joined && self.fields.contains_key(name)
    }

    pub fn kind(&self, name: &str) -> Option<Kind> {
        self.fields.get(name).map(|field| field.kind)
    }

    /// The fields that are shared, or were when the user was in the room last, and how their values are written.
    pub fn kinds(&self) -> BTreeMap<String, Kind> {
        let kinds = self.fields.iter().map(|(name, field)| (name.clone(), field.kind));
        kinds.collect()
    }

    /// The same in the message that the user is in the room; none for any other.
    pub fn kinds_of(message: &Json) -> Option<BTreeMap<String, Kind>> {
        if text_of(message.get("form")) != "joined" {
            return None;
        }
        let fields = message.get("fields").and_then(Json::as_object).into_iter().flatten();
        let kinds = fields.filter_map(|(name, kind)| Some((name.clone(), Kind::of(kind.as_str()?)?)));
        Some(kinds.collect())
    }

    /// Whether `now`, the value a field shows, is one that another put there. Also without a connection.
    pub fn is_theirs(&self, name: &str, now: Option<&Json>) -> bool {
        self.fields.get(name).is_some_and(|field| field.is_theirs(now))
    }

    /// The fields that show what another put there.
    pub fn all_theirs(&self, values: &Values) -> BTreeSet<String> {
        let theirs = |(name, field): &(&String, &Field)| field.is_theirs(values.now.get(*name));
        let names = self.fields.iter().filter(theirs).map(|(name, _)| name.clone());
        names.collect()
    }

    /// Who is saving the form, which is not sent then.
    pub fn saving_by(&self, now: Instant) -> Option<&str> {
        let (by, until) = self.saving.as_ref()?;
        (self.joined && now < *until).then_some(by.as_str())
    }

    /// Whether a change of the screen now is what a save in the room made of it.
    pub fn just_saved(&self, now: Instant) -> bool {
        self.saved_at.is_some_and(|at| now.duration_since(at) < SAVED)
    }

    /// When it has something to do next.
    pub fn due(&self) -> Option<Instant> {
        let send = self.send_at.filter(|_| self.joined);
        let join = self.join_at.filter(|_| !self.joined);
        send.into_iter().chain(join).min()
    }

    // ---- joining and leaving ----

    /// Join at `at`, unless that is under way.
    pub fn join(&mut self, at: Instant) {
        if !self.joined {
            self.join_at.get_or_insert(at);
        }
    }

    /// The word to join with, when it is time. Tried again when no answer comes.
    pub fn joins(&mut self, now: Instant) -> Option<Json> {
        if self.joined || self.join_at.is_none_or(|at| at > now) {
            return None;
        }
        self.again(now);
        Some(json!({ "form": "join", "kinds": Kind::ALL }))
    }

    fn again(&mut self, now: Instant) {
        let wait = RETRIES[self.tries.min(RETRIES.len() - 1)];
        self.tries += 1;
        self.join_at = Some(now + Duration::from_millis(wait));
    }

    /// The connection is a new one: the server knows nothing of this place. What was on its way is told apart when the
    /// draft comes.
    pub fn lost(&mut self, at: Instant) {
        let wanted = self.joined || self.join_at.is_some();
        self.joined = false;
        self.tries = 0;
        self.join_at = wanted.then_some(at);
    }

    /// The form is made anew with the values of a screen gone to: what it showed before says nothing of what it shows, but
    /// for what a save of the user's own had that the server does not know yet.
    pub fn remade(&mut self, at: Instant) {
        self.lost(at);
        self.fields.retain(|_, field| field.owed.is_some());
        for field in self.fields.values_mut() {
            (field.theirs, field.later, field.due) = (None, None, false);
        }
        (self.saving, self.send_at, self.saved_at) = (None, None, None);
        self.peers.clear();
        self.focus.clear();
    }

    /// The screen was read again. A field that shows what it came with is of the record: nothing in it is the user's or
    /// another's, and the next change is one of that.
    pub fn reread(&mut self, values: &Values) {
        for (name, field) in &mut self.fields {
            // the user put it back to that, which is on its way to the others
            if values.edited.contains(name) || field.due || field.flying.is_some() {
                continue;
            }
            let Some(now) = values.now.get(name) else {
                continue;
            };
            field.theirs = None;
            if field.base.is_none() || !alike(Some(now), field.base.as_ref()) {
                (field.base, field.version) = (Some(now.clone()), None);
            }
        }
    }

    /// Leave: what the others typed stays in the form, as the user's own from now on.
    pub fn leave(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        let mut out = Vec::new();
        if self.joined {
            self.notice(values, now);
            out = self.flush(values);
            out.append(&mut self.say);
            out.push(json!({ "form": "leave" }));
        }
        for field in self.fields.values_mut() {
            (field.theirs, field.later, field.due) = (None, None, false);
        }
        *self = Self {
            fields: std::mem::take(&mut self.fields),
            sent: self.sent.take(),
            ..self.left()
        };
        out
    }

    /// Leave for a while: what was typed goes out before, and all is told apart when the draft comes again.
    pub fn away(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        let mut out = Vec::new();
        if self.joined {
            self.notice(values, now);
            out = self.flush(values);
            out.append(&mut self.say);
            out.push(json!({ "form": "leave" }));
        }
        self.lost(now);
        out
    }

    /// Leave with nothing more to say: the form is to show other values than those of the draft, which stays as it is.
    pub fn quit(&mut self) -> Option<Json> {
        let joined = self.joined;
        *self = self.left();
        joined.then(|| json!({ "form": "leave" }))
    }

    /// What of the room stays when the user is out of it.
    fn left(&mut self) -> Self {
        Self {
            draft: std::mem::take(&mut self.draft),
            saves: std::mem::take(&mut self.saves),
            offers: std::mem::take(&mut self.offers),
            no: self.no,
            ..Self::default()
        }
    }

    // ---- what the server says ----

    /// A message for this form. False when the user is out of the room for good.
    pub fn hear(&mut self, message: &Json, values: &mut Values, now: Instant) -> bool {
        if self.joined {
            // what the user typed a moment ago is theirs, whatever comes now
            self.notice(values, now);
        }
        let field = text_of(message.get("field"));
        let version = text_of(message.get("version"));
        let kind = text_of(message.get("form"));
        match kind.as_str() {
            "joined" => self.enter(message, values, now),
            "open" => {
                let marks = message.get("peers").and_then(Json::as_array).into_iter().flatten();
                self.offers = marks.filter_map(Json::as_str).map(str::to_string).collect();
            }
            "left" => {
                self.joined = false;
                self.peers.clear();
                self.saving = None;
                let why = text_of(message.get("why"));
                if !["unknown", "lapsed", "gone"].contains(&why.as_str()) {
                    return false;
                }
                self.again(now);
            }
            _ if !self.joined => {}
            "set" => self.take(&field, message.get("value"), version, values, now),
            "ack" => self.acked(&field, message, values, now),
            "peers" => self.peers = peers_of(message),
            "saving" => self.saving = Some((text_of(message.get("by")), now + SAVING)),
            "saved" => self.saved_by(message, values, now),
            // too much at once: what is there then is sent
            "busy" => {
                if let Some(field) = self.fields.get_mut(&field) {
                    field.due = true;
                }
                self.send_at = Some(now + Duration::from_secs(5));
            }
            _ => {}
        }
        true
    }

    /// What there is to say of what was heard, at once.
    pub fn answers(&mut self) -> Vec<Json> {
        std::mem::take(&mut self.say)
    }

    /// The draft is here, `values` of it unsaved: what the others typed goes in, what the user typed since they were told
    /// last goes out, and a short field that has both is asked about. A field the draft has nothing of was `saved` (`kept`:
    /// with what), or the draft is a new one, as nobody was in the room for a while.
    fn enter(&mut self, message: &Json, values: &mut Values, now: Instant) {
        let saved = message.get("saved").and_then(Json::as_array);
        // a server that does not say: then as if it was saved, so nothing older goes over what the others have
        let is_saved = |name: &str| saved.is_none_or(|names| names.iter().any(|one| one.as_str() == Some(name)));
        let given = |of: &str, name: &str| {
            let pair = message.get(of)?.get(name)?;
            Some((pair.get(0)?.clone(), text_of(pair.get(1))))
        };
        let draft = text_of(message.get("draft"));
        let gone = !self.draft.is_empty() && !draft.is_empty() && self.draft != draft;
        let mut before = std::mem::take(&mut self.fields);
        *self = Self {
            joined: true,
            draft,
            peers: peers_of(message),
            saving: message
                .get("saving")
                .and_then(Json::as_str)
                .map(|by| (by.to_string(), now + SAVING)),
            saved_at: self.saved_at,
            hurry: self.hurry,
            sent: self.sent.take(),
            saves: std::mem::take(&mut self.saves),
            too_long: std::mem::take(&mut self.too_long),
            no: self.no,
            ..Self::default()
        };
        let mut told = serde_json::Map::new();
        for (name, kind) in Self::kinds_of(message).unwrap_or_default() {
            let mine = values.now.get(&name).cloned();
            let first = values.first.get(&name).cloned().unwrap_or_default();
            let mut field = before.remove(&name).unwrap_or_else(|| Field::new(kind));
            if field.kind != kind {
                field = Field::new(kind);
            }
            let theirs = field.is_theirs(mine.as_ref());
            let edited = values.edited.contains(&name);
            let users = edited && !theirs;
            let owed = field.owed.take();
            let unsaved = given("values", &name);
            // a change on its way when the connection was lost is in the draft, or not
            let agreed = field.agreed(|flying| match message.get("arrived") {
                Some(numbers) => numbers
                    .get(&name)
                    .and_then(Json::as_u64)
                    .is_some_and(|no| no >= flying.no),
                None if kind == Kind::Long => message
                    .get("had")
                    .and_then(Json::as_u64)
                    .is_some_and(|no| no >= flying.no),
                None => unsaved.as_ref().is_some_and(|(value, _)| *value == flying.value),
            });
            let knew = agreed.is_some();
            let agreed = agreed.filter(|_| !gone);
            let heard = agreed.is_some();
            let base = agreed.unwrap_or_else(|| first.clone());
            // the user's own change, which the others were not told of
            let changed = match &mine {
                Some(mine) => (users || heard) && *mine != base,
                None => edited,
            };
            let shown = mine.clone().unwrap_or_default();
            field = Field {
                theirs: field.theirs.filter(|_| theirs),
                ..Field::new(kind)
            };
            let Some((value, version)) = unsaved else {
                let kept = given("kept", &name).filter(|_| heard);
                if let Some((value, version)) = kept {
                    self.enter_field(name.clone(), field, now);
                    if changed && kind == Kind::Long {
                        // what was typed since goes in what the others saved meanwhile
                        self.now_is(&name, &base, value, version, merge, values, now);
                    } else {
                        self.takes(&name, &base, (value, version), changed, values, now);
                        if !changed {
                            values.saved.push(name);
                        }
                    }
                    continue;
                }
                // of a draft that is gone a longer text goes on with all that it had
                let goes_on = users || (gone && knew && kind == Kind::Long && shown != first);
                if goes_on && !is_saved(&name) {
                    (field.base, field.due) = (Some(first), true);
                } else if changed && is_saved(&name) {
                    (field.base, field.due) = (Some(base), true);
                } else {
                    field.base = Some(shown);
                    if edited && heard && saved.is_some() && is_saved(&name) {
                        values.saved.push(name.clone());
                    }
                }
                self.enter_field(name, field, now);
                continue;
            };
            let had = self.saves.get(&name).is_some_and(|saved| !later(&version, saved));
            if had || owed.is_some_and(|owed| owed.has(&value)) {
                // a save of the user's own had it, which the draft is told, and what was saved
                told.insert(name.clone(), Json::from(version.as_str()));
                if mine.as_ref().is_some_and(|mine| *mine != value) {
                    field.due = true;
                    field.owed = mine.filter(|_| !users).map(|value| Owed { value, flying: None });
                }
                (field.base, field.version) = (Some(value.clone()), Some((version, value)));
                self.enter_field(name, field, now);
                continue;
            }
            self.enter_field(name.clone(), field, now);
            if kind == Kind::Long {
                let how = if gone && knew { union } else { merge };
                self.now_is(&name, &base, value, version, how, values, now);
            } else {
                self.takes(&name, &base, (value, version), changed, values, now);
            }
        }
        if !told.is_empty() {
            self.say.push(json!({ "form": "saved", "ok": true, "fields": told }));
        }
    }

    /// A short field is this in the draft that came. Where the user typed another value than both it and `base`, it is put
    /// in the form and they are asked.
    fn takes(
        &mut self,
        name: &str,
        base: &Json,
        (value, version): (Json, String),
        changed: bool,
        values: &mut Values,
        now: Instant,
    ) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        field.base = Some(value.clone());
        field.version = Some((version, value.clone()));
        if values.now.get(name) == Some(&value) {
            return;
        }
        if changed && *base == value {
            self.typed(name, now);
            return;
        }
        self.put(name, &value, false, values);
        if changed {
            values.asks.push(name.to_string());
        }
    }

    fn enter_field(&mut self, name: String, field: Field, now: Instant) {
        let due = field.due;
        self.fields.insert(name.clone(), field);
        if due {
            self.typed(&name, now);
        }
    }

    /// Another set a field.
    fn take(&mut self, name: &str, value: Option<&Json>, version: String, values: &mut Values, now: Instant) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        let value = value.cloned().unwrap_or_default();
        if field.kind == Kind::Long {
            // the answer to the change on its way comes first: it says where that went
            if field.flying.is_some() {
                field.later = Some((version, value));
            } else {
                let base = field.base.clone().unwrap_or_default();
                self.now_is(name, &base, value, version, merge, values, now);
            }
            return;
        }
        // the user's own value is on its way: it is the later one
        if field.flying.is_some() || field.due {
            return;
        }
        field.base = Some(value.clone());
        field.version = Some((version, value.clone()));
        // the user's own that the others never got
        let refused = field.refused.take().is_some();
        if !alike(values.now.get(name), Some(&value)) {
            self.put(name, &value, false, values);
            if refused {
                values.asks.push(name.to_string());
            }
        }
    }

    /// The text of all is this now, of which the user's is made of `base`: theirs goes in around what the user typed since.
    #[expect(clippy::too_many_arguments, reason = "what a text is made of, and where it goes")]
    fn now_is(
        &mut self,
        name: &str,
        base: &Json,
        value: Json,
        version: String,
        how: fn(&str, &str, &str) -> String,
        values: &mut Values,
        now: Instant,
    ) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        let mine = values.text(name);
        let theirs = text_of(Some(&value));
        let base = text_of(Some(base));
        let all = how(&base, &mine, &theirs);
        // a text the user typed in stays theirs, whatever another puts beside that
        let own = mine != base || (values.edited.contains(name) && !field.is_theirs(values.now.get(name)));
        field.base = Some(value.clone());
        field.version = Some((version, value));
        if all != mine {
            self.put(name, &Json::from(all.as_str()), own, values);
        }
        if all != theirs {
            self.typed(name, now);
        }
    }

    /// Put a value in the form. `own`: something in it is of the user.
    fn put(&mut self, name: &str, value: &Json, own: bool, values: &mut Values) {
        if let Some(field) = self.fields.get_mut(name) {
            field.theirs = (!own).then(|| value.clone());
        }
        values.put(name, value);
    }

    fn acked(&mut self, name: &str, message: &Json, values: &mut Values, now: Instant) {
        let no = message.get("no").and_then(Json::as_u64);
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        if field.flying.as_ref().is_none_or(|flying| Some(flying.no) != no) {
            return;
        }
        let Some(flying) = field.flying.take() else {
            return;
        };
        let next = field.later.take();
        let version = message.get("version").and_then(Json::as_str).map(str::to_string);
        let refused = message.get("refused").and_then(Json::as_bool).unwrap_or(false);
        let mut at = version.clone();
        if at.is_some() {
            field.whole = false;
            if !refused {
                self.too_long.remove(name);
            }
        }
        match version {
            Some(version) if field.kind != Kind::Long => field.version = Some((version, flying.value)),
            Some(version) => {
                // refused with the text there is: the change is made again in that
                let base = if refused { &flying.base } else { &flying.value };
                let value = message.get("value").cloned().unwrap_or_else(|| flying.value.clone());
                self.now_is(name, base, value, version, merge, values, now);
            }
            None => {
                field.base = Some(flying.base);
                at = field.version.as_ref().map(|(version, _)| version.clone());
                // the server may not know the text by its version any more: once again with the text itself
                field.whole = field.kind == Kind::Long && at.is_some() && !field.whole;
                if field.whole {
                    self.typed(name, now);
                } else {
                    // it is too long, and stays here, which the user is told once
                    field.refused = Some(flying.value);
                    if self.too_long.insert(name.to_string()) {
                        values.refused.push(name.to_string());
                    }
                }
            }
        }
        if let Some((version, value)) = next.filter(|(one, _)| at.is_none_or(|at| later(one, &at))) {
            let base = self.fields.get(name).and_then(|field| field.base.clone());
            self.now_is(name, &base.unwrap_or_default(), value, version, merge, values, now);
        }
        self.settle(name);
    }

    /// The server has the last change of a field, which was on its way when the user saved it: it is told that this is saved.
    fn settle(&mut self, name: &str) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        if let (Some(owed), Some((version, value))) = (&field.owed, &field.version) {
            if alike(Some(&owed.value), Some(value)) {
                let fields = json!({ name: version });
                self.say.push(json!({ "form": "saved", "ok": true, "fields": fields }));
                field.owed = None;
            }
        }
    }

    // ---- what the user types ----

    fn typed(&mut self, name: &str, now: Instant) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        field.due = true;
        if self.hurry {
            self.send_at = Some(now);
            return;
        }
        let mut wait = TYPED;
        if field.kind == Kind::Long {
            // a very long text goes to the others whole, so less often
            let size = field.base.as_ref().and_then(Json::as_str).map_or(0, str::len);
            wait += Duration::from_millis(u64::try_from(size / 32).unwrap_or(0));
        }
        self.send_at.get_or_insert(now + wait);
    }

    /// What the form shows now: what the user changed goes out soon, and what is due by now is answered.
    pub fn turn(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        let mut out = self.answers();
        if !self.joined {
            return out;
        }
        self.notice(values, now);
        if self.send_at.is_some_and(|at| at <= now) {
            out.extend(self.flush(values));
        }
        out
    }

    /// See what the user changed.
    pub fn notice(&mut self, values: &Values, now: Instant) {
        let changed = |(name, field): &(&String, &Field)| {
            let value = values.now.get(*name);
            let known = |one: &Option<Json>| one.is_some() && alike(one.as_ref(), value);
            value.is_some() && field.base.is_some() && !field.due && !known(&field.base) && !known(&field.refused)
        };
        let names = self.fields.iter().filter(changed).map(|(name, _)| name.clone());
        for name in names.collect::<Vec<_>>() {
            self.typed(&name, now);
        }
    }

    fn flush(&mut self, values: &Values) -> Vec<Json> {
        self.send_at = None;
        let mut out = Vec::new();
        for (name, field) in &mut self.fields {
            if !std::mem::take(&mut field.due) {
                continue;
            }
            let before = field.base.clone().unwrap_or_default();
            let Some(value) = values.now.get(name).filter(|value| !alike(Some(value), Some(&before))) else {
                continue;
            };
            let mut message = json!({ "form": "set", "field": name });
            if field.kind == Kind::Long {
                // the next change when this one's place is known (acked)
                if field.flying.is_some() {
                    continue;
                }
                let (old, new) = (text_of(Some(&before)), text_of(Some(value)));
                let mut edits = changes(&old, &new);
                if edits.len() > MOST_PLACES {
                    edits = Edit::between(&units(&old), &units(&new)).into_iter().collect();
                }
                let put = |edit: Edit| json!([edit.at, edit.out, String::from_utf16_lossy(&edit.put)]);
                message["edit"] = edits.into_iter().map(put).collect();
                match &field.version {
                    Some((version, _)) if !field.whole => message["base"] = Json::from(version.as_str()),
                    _ => message["from"] = Json::from(old),
                }
            } else {
                message["value"] = value.clone();
            }
            self.no += 1;
            message["no"] = Json::from(self.no);
            field.base = Some(value.clone());
            field.refused = None;
            field.flying = Some(Flying {
                no: self.no,
                value: value.clone(),
                base: field.flying.take().map_or(before, |unanswered| unanswered.base),
            });
            out.push(message);
        }
        out
    }

    /// The user is in the field `name` now, or in none of the shared ones.
    pub fn focus(&mut self, name: &str) -> Option<Json> {
        let name = if self.fields.contains_key(name) { name } else { "" };
        if !self.joined || self.focus == name {
            return None;
        }
        self.focus = name.to_string();
        Some(json!({ "form": "focus", "field": name }))
    }

    // ---- saves ----

    /// The user saves the form: what they typed goes out now, and the others wait. The save is to go when that arrived
    /// ([`Self::settled`]).
    pub fn save(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        if !self.joined {
            return Vec::new();
        }
        self.hurry = true;
        self.notice(values, now);
        let mut out = self.answers();
        out.extend(self.flush(values));
        out.push(json!({ "form": "saving" }));
        out
    }

    /// The save that was told of does not go: a field is not filled in right.
    pub fn not_sent(&mut self) -> Option<Json> {
        self.hurry = false;
        self.joined
            .then(|| json!({ "form": "saved", "ok": false, "fields": {} }))
    }

    /// Whether the draft has all that the form shows.
    pub fn settled(&self) -> bool {
        !self.joined || self.fields.values().all(|field| field.flying.is_none() && !field.due)
    }

    /// The save goes, with these values. Out of the room, or without a connection, it is told to the others once the user is
    /// with them again ([`Self::enter`]).
    pub fn posted(&mut self, values: &Values) {
        self.hurry = false;
        let sent = self.fields.iter().filter_map(|(name, field)| {
            let owed = Owed {
                value: values.now.get(name)?.clone(),
                flying: field.flying.as_ref().map(|flying| flying.value.clone()),
            };
            let version = field.version.as_ref().map(|(version, _)| version.clone());
            Some((name.clone(), Sent { owed, version }))
        });
        self.sent = Some(sent.collect());
    }

    /// The answer to that save came. The fields whose value is still what was sent stand on it; one typed in since keeps
    /// its text, not saved yet.
    pub fn saved(&mut self, ok: bool, values: &mut Values) -> Option<Json> {
        self.hurry = false;
        let sent = self.sent.take()?;
        let mut told = serde_json::Map::new();
        for (name, Sent { owed, version }) in sent.into_iter().filter(|_| ok) {
            // half a date is not what was saved
            if values.now.get(&name) == Some(&owed.value) {
                values.saved.push(name.clone());
            } else {
                values.passed.push(name.clone());
            }
            let Some(field) = self.fields.get_mut(&name) else {
                continue;
            };
            // one set by another since the form was sent is not saved, but the one it was made of is, whatever it was
            let same = field.version.as_ref().filter(|(_, value)| *value == owed.value);
            let version = same.map(|(version, _)| version.clone()).or(version);
            if same.is_none() && (field.flying.is_some() || field.base.as_ref() != Some(&owed.value)) {
                field.owed = Some(owed);
            }
            if let Some(version) = version {
                told.insert(name.clone(), Json::from(version.as_str()));
                self.saves.insert(name, version);
            }
        }
        self.joined
            .then(|| json!({ "form": "saved", "ok": ok, "fields": told }))
    }

    /// Another's save is over: what it saved is what the form stands on.
    fn saved_by(&mut self, message: &Json, values: &mut Values, now: Instant) {
        self.saving = None;
        if !message.get("ok").and_then(Json::as_bool).unwrap_or(false) {
            return;
        }
        for (name, version) in message.get("fields").and_then(Json::as_object).into_iter().flatten() {
            let Some((at, value)) = self.fields.get(name).and_then(|field| field.version.as_ref()) else {
                continue;
            };
            let same = !later(at, version.as_str().unwrap_or_default());
            if same && values.now.get(name) == Some(value) {
                values.saved.push(name.clone());
            }
        }
        self.saved_at = Some(now);
    }
}

fn peers_of(message: &Json) -> Vec<(String, String)> {
    let peers = message.get("peers").and_then(Json::as_array).into_iter().flatten();
    peers.map(|peer| (text_of(peer.get(0)), text_of(peer.get(1)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(kind: Kind) -> Written {
        Written {
            kind,
            locale: Locale {
                decimal: ",".to_string(),
                thousands: ".".to_string(),
                zone: jiff::tz::TimeZone::get("America/New_York").ok(),
            },
            format: Some(
                if kind == Kind::Date {
                    "%Y-%m-%d"
                } else {
                    "%Y-%m-%d %H:%M"
                }
                .to_string(),
            ),
            mask: "(999) 99-a".to_string(),
            options: None,
        }
    }

    #[test]
    fn values_are_the_same_for_all_however_each_writes_them() {
        for (kind, shown, sent) in [
            (Kind::Text, "a\r\nb", json!("a\r\nb")),
            (Kind::Long, "a\nb", json!("a\nb")),
            (Kind::Plain, "1.5", json!("1.5")),
            (Kind::Number, "1234,5", json!("1234.5")),
            (Kind::Choice, "", json!(null)),
            (Kind::Choice, "Open", json!("Open")),
            (Kind::Choices, "a,b", json!(["a", "b"])),
            (Kind::Choices, "", json!([])),
            (Kind::Instant, "2026-01-02 07:00", json!(1_767_355_200_000_i64)),
            (Kind::Instant, "", json!(null)),
            (Kind::Date, "2026-01-02", json!("2026-01-02")),
            (Kind::Date, "", json!("")),
            (Kind::Masked, "(123) 45-x", json!("(123) 45-x")),
        ] {
            let written = written(kind);
            assert_eq!(written.out(shown), Some(sent.clone()), "{kind:?}");
            assert_eq!(written.shown(&sent).as_deref(), Some(shown), "{kind:?}");
        }
        assert_eq!(written(Kind::Number).out("1.234,5"), Some(json!("1234.5")));
        // a date alone is its first moment, and the places a browser shows of an empty one are nothing
        assert_eq!(
            written(Kind::Instant).out("2026-01-02"),
            Some(json!(1_767_330_000_000_i64))
        );
        for (kind, shown, sent) in [
            (Kind::Instant, "____-__-__ __:__", json!(null)),
            (Kind::Date, "____-__-__", json!("")),
            (Kind::Masked, "(___) __-_", json!("")),
        ] {
            assert_eq!(written(kind).out(shown), Some(sent), "{kind:?}");
        }
        let mut time = written(Kind::Date);
        time.format = Some("%H:%M".to_string());
        assert_eq!((time.out("07:30"), time.out("7:3")), (Some(json!("07:30")), None));
        // not finished, or not of the kind
        for (kind, shown) in [
            (Kind::Instant, "2026-01-0"),
            (Kind::Plain, "1-"),
            (Kind::Number, "12a"),
            (Kind::Date, "2026-1"),
            (Kind::Date, "2026-1_-__"),
            (Kind::Date, "2026-02-31"),
            (Kind::Masked, "(123) 4"),
        ] {
            assert_eq!(written(kind).out(shown), None, "{kind:?} {shown}");
        }
        // a check that is not set may hold a value that is none of its choices
        let mut check = written(Kind::Choices);
        check.options = Some(vec![Choice {
            value: "Y".to_string(),
            label: String::new(),
        }]);
        assert_eq!(check.out("N"), Some(json!([])));
    }

    #[test]
    fn changes_make_the_new_text_and_two_sides_keep_both() {
        let texts = [
            "",
            "One two three.",
            "One 2 three, four.",
            "Öne 😀 two\nthree",
            "three two One",
        ];
        for old in texts {
            for new in texts {
                let mut text = units(old);
                for edit in changes(old, new) {
                    edit.apply(&mut text);
                }
                assert_eq!(String::from_utf16(&text).unwrap(), new, "{old:?}");
            }
        }
        let base = "The fence runs along the road.";
        let (mine, theirs) = ("The old fence runs along the road.", "The fence runs behind the barn.");
        assert_eq!(merge(base, mine, theirs), "The old fence runs behind the barn.");
        assert_eq!(merge(base, base, theirs), theirs);
        assert_eq!(merge(base, mine, base), mine);
        // the user stays after the same word, counted in characters
        assert_eq!(moved("a 😀 fence", "b c 😀 fence", 4), 6);
        assert_eq!(moved("fence", "", 3), 0);
    }

    /// The form of one user: a note of several lines, a name and a status.
    fn values(name: &str, note: &str) -> Values {
        let of = |name: &str, note: &str| BTreeMap::from([("name".into(), json!(name)), ("note".into(), json!(note))]);
        Values {
            now: of(name, note),
            first: of("Fence", "One two"),
            edited: if name == "Fence" {
                BTreeSet::new()
            } else {
                BTreeSet::from(["name".to_string()])
            },
            ..Values::default()
        }
    }

    fn joined(values: Json) -> Json {
        json!({ "form": "joined", "fields": { "name": "text", "note": "long", "odd": "of tomorrow" }, "values": values,
            "peers": [["m2", "note"]], "saving": null, "had": null })
    }

    fn at(now: Instant, millis: u64) -> Instant {
        now + Duration::from_millis(millis)
    }

    #[test]
    fn a_join_brings_what_the_others_typed_and_sends_what_the_user_did() {
        let now = Instant::now();
        let mut room = Room::default();
        room.join(now);
        assert_eq!(room.joins(now), Some(json!({ "form": "join", "kinds": Kind::ALL })));
        assert_eq!(room.joins(at(now, 1000)), None);
        assert!(room.joins(at(now, 1500)).is_some(), "asked again when no answer came");

        // only the user typed
        let mut form = values("Wall", "One two");
        assert!(room.hear(&joined(json!({})), &mut form, now));
        assert!(room.is_joined() && form.puts.is_empty() && !room.shares("odd"));
        assert_eq!(room.peers(), [("m2".to_string(), "note".to_string())]);
        assert!(room.turn(&form, at(now, 100)).is_empty());
        let sent = room.turn(&form, at(now, 250));
        assert_eq!(
            sent,
            [json!({ "form": "set", "field": "name", "no": 1, "value": "Wall" })]
        );
        assert!(room.turn(&form, at(now, 900)).is_empty(), "once");

        // both did: theirs is put, the user is asked, and in the text both stand
        let mut room = Room::default();
        let mut form = values("Wall", "One big two");
        let draft = json!({ "name": ["Hedge", "5-1"], "note": ["One two three", "4-1"] });
        room.hear(&joined(draft), &mut form, now);
        assert_eq!(form.asks, ["name"]);
        assert_eq!(form.puts["name"], "Hedge");
        assert_eq!(form.puts["note"], "One big two three");
        assert!(room.is_theirs("name", form.now.get("name")));
        assert!(
            !room.is_theirs("note", form.now.get("note")),
            "the user typed in it too"
        );
        let sent = room.turn(&form, at(now, 250));
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["edit"], json!([[4, 0, "big "]]));
        assert_eq!(sent[0]["base"], "4-1");
    }

    #[test]
    fn a_text_others_change_while_a_change_is_on_its_way_keeps_both() {
        let now = Instant::now();
        let mut room = Room::default();
        room.hear(&joined(json!({})), &mut values("Fence", "One two"), now);
        let mut form = values("Fence", "One two!");
        room.turn(&form, now);
        let sent = room.turn(&form, at(now, 250));
        assert_eq!(sent[0]["from"], "One two");
        // the other's text waits for the answer
        let set = json!({ "form": "set", "field": "note", "value": "Zero One two", "version": "7-2", "by": "m2" });
        room.hear(&set, &mut form, now);
        assert!(form.puts.is_empty());
        let ack = json!({ "form": "ack", "field": "note", "no": 1, "version": "8-1", "value": "Zero One two!" });
        room.hear(&ack, &mut form, now);
        assert_eq!(form.now["note"], "Zero One two!");
        assert!(room.turn(&form, at(now, 900)).is_empty(), "nothing more to say");

        // refused with the text there is: made again in that
        form.now.insert("note".into(), json!("Zero One two!?"));
        room.turn(&form, now);
        assert_eq!(room.turn(&form, at(now, 250))[0]["no"], 2);
        let refused =
            json!({ "form": "ack", "field": "note", "no": 2, "refused": true, "version": "9-1", "value": "Anew" });
        room.hear(&refused, &mut form, now);
        assert!(!room.turn(&form, at(now, 900)).is_empty());

        // a name set by another while the user's own is on its way is the earlier one
        form.now.insert("name".into(), json!("Wall"));
        room.turn(&form, now);
        room.hear(
            &json!({ "form": "set", "field": "name", "value": "Hedge", "version": "9-2" }),
            &mut form,
            now,
        );
        assert_eq!(form.now["name"], "Wall");
    }

    #[test]
    fn a_text_too_long_to_share_is_told_once() {
        let now = Instant::now();
        let mut room = Room::default();
        let mut form = values("Fence", "One");
        room.hear(&joined(json!({ "note": ["One", "2-1"] })), &mut form, now);
        let refused = |room: &mut Room, form: &mut Values, text: &str| {
            form.now.insert("note".into(), json!(text));
            room.turn(form, now);
            // with the version of the text, then with the text itself
            for named in ["base", "from"] {
                let sent = room.turn(form, at(now, 5000));
                assert!(sent[0].get(named).is_some(), "{sent:?}");
                let ack = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "refused": true });
                room.hear(&ack, form, now);
            }
            std::mem::take(&mut form.refused).len()
        };
        assert_eq!(refused(&mut room, &mut form, "One and much more"), 1);
        assert_eq!(refused(&mut room, &mut form, "One and much more still"), 0);
        // it can be shared again
        form.now.insert("note".into(), json!("One and"));
        room.turn(&form, now);
        let sent = room.turn(&form, at(now, 5000));
        room.hear(
            &json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "version": "3-1" }),
            &mut form,
            now,
        );
        assert_eq!(refused(&mut room, &mut form, "One and much more"), 1);
    }

    #[test]
    fn a_change_on_its_way_when_the_connection_was_lost_is_made_once() {
        let now = Instant::now();
        for (had, theirs, all) in [
            // it came through, and another typed after it
            (json!(1), "One two! three", "One two! three"),
            // it did not: at one place what another typed is first
            (json!(null), "One two three", "One two three!"),
        ] {
            let mut room = Room::default();
            let mut form = values("Fence", "One two");
            room.hear(&joined(json!({})), &mut form, now);
            form.now.insert("note".into(), json!("One two!"));
            room.turn(&form, now);
            assert_eq!(room.turn(&form, at(now, 250)).len(), 1);
            room.lost(now);
            assert!(room.joins(now).is_some());
            let mut message = joined(json!({ "note": [theirs, "9-1"] }));
            message["had"] = had;
            room.hear(&message, &mut form, now);
            assert_eq!(form.now["note"], all);
        }
    }

    #[test]
    fn a_save_is_of_what_was_sent_and_the_others_forms_stand_on_it() {
        let now = Instant::now();
        let mut room = Room::default();
        let mut form = values("Fence", "One two");
        room.hear(
            &joined(json!({ "name": ["Hedge", "5-2"], "note": ["One", "5-3"] })),
            &mut form,
            now,
        );
        let said = room.save(&form, now);
        assert_eq!(said, [json!({ "form": "saving" })]);
        assert!(room.settled());
        room.posted(&form);
        // the user typed on, and another set the name, before the answer
        form.now.insert("note".into(), json!("One more"));
        room.hear(
            &json!({ "form": "set", "field": "name", "value": "Gate", "version": "6-2" }),
            &mut form,
            now,
        );
        form.saved.clear();
        let saved = room.saved(true, &mut form).unwrap();
        assert_eq!(
            saved,
            json!({ "form": "saved", "ok": true, "fields": { "name": "5-2", "note": "5-3" } }),
            "the name as it was sent, not the one set since"
        );
        assert!(form.saved.is_empty());
        assert_eq!(form.passed, ["name", "note"]);

        // another saves: nothing is sent meanwhile, and what is as they saved it stands
        room.hear(&json!({ "form": "saving", "by": "m2" }), &mut form, now);
        assert_eq!(room.saving_by(now), Some("m2"));
        assert_eq!(room.saving_by(at(now, 21_000)), None, "not for ever");
        let done = json!({ "form": "saved", "ok": true, "by": "m2", "fields": { "name": "6-2", "note": "5-3" } });
        room.hear(&done, &mut form, now);
        assert_eq!(room.saving_by(now), None);
        assert_eq!(form.saved, ["name"]);
        assert!(room.just_saved(now));
    }

    /// A save that did not wait for the answer to a change says that the change is saved when the answer comes.
    #[test]
    fn a_change_answered_after_its_save_is_said_to_be_saved() {
        let now = Instant::now();
        let mut room = Room::default();
        let mut form = values("Fence", "One two");
        room.hear(&joined(json!({})), &mut form, now);
        form.now.insert("name".into(), json!("Wall"));
        assert_eq!(room.save(&form, now).len(), 2);
        assert!(!room.settled());
        room.posted(&form);
        assert_eq!(room.saved(true, &mut form).unwrap()["fields"], json!({}));
        room.hear(
            &json!({ "form": "ack", "field": "name", "no": 1, "version": "4-1" }),
            &mut form,
            now,
        );
        assert_eq!(
            room.answers(),
            [json!({ "form": "saved", "ok": true, "fields": { "name": "4-1" } })]
        );
        // what another set after it is not
        form.now.insert("name".into(), json!("Hedge"));
        room.save(&form, now);
        room.posted(&form);
        room.saved(true, &mut form);
        form.first = form.now.clone();
        form.edited.clear();
        room.lost(now);
        room.hear(&joined(json!({ "name": ["Gate", "7-2"] })), &mut form, now);
        assert!(room.answers().is_empty());
        assert_eq!(form.now["name"], "Gate");
    }

    #[test]
    fn leaving_keeps_what_the_form_shows_and_a_full_room_is_not_tried_again() {
        let now = Instant::now();
        let mut room = Room::default();
        let mut form = values("Fence", "One two");
        room.hear(&joined(json!({ "name": ["Hedge", "5-2"] })), &mut form, now);
        assert_eq!(room.leave(&form, now), [json!({ "form": "leave" })]);
        assert!(!room.is_joined() && !room.is_theirs("name", form.now.get("name")) && room.due().is_none());
        assert!(room.leave(&form, now).is_empty());

        room.join(now);
        room.joins(now);
        assert!(room.hear(&json!({ "form": "left", "why": "lapsed" }), &mut form, now));
        assert!(room.due().is_some());
        assert!(!room.hear(&json!({ "form": "left", "why": "full" }), &mut form, now));
        room.hear(&json!({ "form": "open", "peers": ["m2"] }), &mut form, now);
        assert_eq!(room.offers(), ["m2"]);
    }
}
