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
//! A longer text is put together by the server alone, which is sent the user's text with those it is made of ([`line::Line`]).
//! Of each other shared field ([`Field`]) three things are kept apart, and stay so while the user is out of the room, without a connection, or
//! has a screen read again:
//!
//! - The **base**: what the value in the form was made of, which is what the others had when this user was told of it last,
//!   or sent it. Where the form shows another value the difference is the user's own, and the others do not have it yet:
//!   that, and nothing else, is ever sent. A change that was not answered (`flying`) says what the base was before it, as
//!   nobody knows whether it arrived until the draft comes again.
//! - What is **theirs**: a value another put in the form, for as long as that shows it. It is no edit of the user's, who is
//!   not asked about it and to whom it is not kept.
//! - What the **screen came with** ([`Values::first`]), on which a field stands that nobody edited.
//!
//! So who comes back to a room compares the form with the base, not with the screen: what the others typed is not sent as
//! the user's, and what was typed meanwhile goes out, or is asked about where another typed too. When the draft has nothing of a field, the server says whether it was saved, which the form then stands on, or the
//! draft is a new one, which gets the user's own values again. A screen read again makes the record's values the base of the
//! fields nobody edited ([`Room::reread`]); a screen gone to, and edits given up, begin with none ([`Room::remade`],
//! [`Room::quit`]).
//!
//! What the **record** has is told to the room ([`Room::turn`]). The server believes a client whose screen is of the record as
//! it is now, which is told by the load of the screen, and an answer to a join from before the user left is not heard.
//!
//! A save goes when all that was typed is in the draft ([`Room::settled`]), so the server can be told of each value that it
//! is saved. When there was no answer it goes all the same, and what it had is told when the draft is there again
//! ([`Owed`]): the draft then has older values than the record, which must not come back.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};

use crate::model::Choice;
use line::{Does, Here, Line, Shows};

mod line;

/// What is typed is sent this long after, once for keys that come together.
const TYPED: Duration = Duration::from_millis(200);
/// The waits before a join is tried again.
const RETRIES: [u64; 5] = [1500, 3000, 6000, 15_000, 30_000];
/// How long a save of another may take.
const SAVING: Duration = Duration::from_secs(20);
/// For how long a screen changed after another's save is taken for its work.
const SAVED: Duration = Duration::from_secs(20);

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
    /// The longer texts of which the user is still asked which they want.
    pub open: BTreeSet<String>,
    /// The fields whose value the others do not get, as it is too long.
    pub refused: Vec<String>,
}

impl Values {
    fn put(&mut self, name: &str, value: &Json) {
        self.now.insert(name.to_string(), value.clone());
        self.puts.insert(name.to_string(), value.clone());
    }

    /// What the form shows of a longer text.
    fn shows(&self, name: &str) -> Shows<'_> {
        Shows {
            came: self
                .first
                .get(name)
                .and_then(|value| value.as_str())
                .unwrap_or_default(),
            now: self.now.get(name).and_then(|value| value.as_str()),
            edited: self.edited.contains(name),
        }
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
    /// Those, by their numbers.
    sent: Vec<(u64, Json)>,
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
    /// The last one the user had seen, that or one that was saved.
    seen: Option<String>,
    /// What the form came with, which the user has seen too.
    came: Option<Json>,
    /// What it was made of.
    base: Option<Json>,
    /// The draft had not all of it then.
    ahead: bool,
    /// The form shows what the record had since, not this.
    reread: bool,
}

/// A short field that is shared, as the user and the others have it (see the module).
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
    /// The user changed it, which is to be sent.
    due: bool,
    /// A value the server does not take: not sent again before it is another.
    refused: Option<Json>,
    /// The latest version of it that the user has seen, when that is neither of the others here.
    seen: Option<String>,
    /// The version of the draft that is saved, and its value when that is known: a later one is not saved.
    saved: Option<(String, Option<Json>)>,
    /// The value the record had when that was read last.
    record: Option<Json>,
    /// What the user saved last, when it is not known whether that is later than what the others saved.
    posted: Option<Json>,
    /// The user chose the value here when they were asked.
    chosen: bool,
    /// The room is to be told of that, after what the user typed and once their own save was answered.
    tell: bool,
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
            due: false,
            refused: None,
            saved: None,
            seen: None,
            record: None,
            posted: None,
            chosen: false,
            tell: false,
            owed: None,
        }
    }

    /// The value the draft has that is not saved, as far as is known.
    fn unsaved(&self) -> Option<&Json> {
        let (version, value) = self.version.as_ref()?;
        let is_saved = self.saved.as_ref().is_some_and(|(saved, _)| !later(version, saved));
        (!is_saved).then_some(value)
    }

    /// The latest version that the user has seen.
    fn last_seen(&self) -> Option<&String> {
        let version = self.version.iter().map(|(version, _)| version);
        let saved = self.saved.iter().map(|(version, _)| version);
        version
            .chain(saved)
            .chain(&self.seen)
            .reduce(|one, two| if later(two, one) { two } else { one })
    }

    /// The value here is made of this one, which is no version of the draft.
    fn stands_on(&mut self, value: Json) {
        self.seen = self.last_seen().cloned();
        (self.base, self.version, self.saved) = (Some(value), None, None);
    }

    fn is_saved(&mut self, version: &str) {
        if self.saved.as_ref().is_none_or(|(saved, _)| later(version, saved)) {
            let known = self.version.as_ref().filter(|(at, _)| at == version);
            self.saved = Some((version.to_string(), known.map(|(_, value)| value.clone())));
        }
    }

    /// Whether `now`, what the form shows, is what another put there.
    fn is_theirs(&self, now: Option<&Json>) -> bool {
        self.theirs.is_some() && now.is_some() && alike(self.theirs.as_ref(), now)
    }

    /// What the others had when this was heard of last: with the change that was on its way when it `arrived`. None when
    /// nothing was heard.
    fn agreed(&mut self, arrived: impl Fn(u64, &Json) -> bool) -> Option<Json> {
        let Some(mut flying) = self.flying.take() else {
            return self.base.take();
        };
        flying.sent.push((flying.no, flying.value));
        let last = flying.sent.into_iter().rfind(|(no, value)| arrived(*no, value));
        Some(last.map_or(flying.base, |(_, value)| value))
    }
}

/// The place of one form in the room of those who fill it in.
#[derive(Clone, Debug, Default)]
pub struct Room {
    joined: bool,
    /// Which draft it is: what was heard of one that is gone says nothing of what the next has.
    draft: String,
    /// The short fields the server lets this user share, by its word. They stay when the user is out of the room.
    fields: BTreeMap<String, Field>,
    /// The longer texts.
    lines: BTreeMap<String, Line>,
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
    /// The screen was read again while a save of the user's own was on its way: what it shows may be what the record had before
    /// that.
    past: bool,
    /// What a save of the user's own had of the short fields, while they were not in the room (the `of` of `saved`), and what
    /// the form had come with.
    over: BTreeMap<String, (Json, Option<Json>)>,
    /// The number of the join that was sent last: an answer to an earlier one is of a time the user left since.
    join: u64,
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

    pub fn kind(&self, name: &str) -> Option<Kind> {
        let line = self.lines.contains_key(name).then_some(Kind::Long);
        self.fields.get(name).map(|field| field.kind).or(line)
    }

    /// The fields that are shared, or were when the user was in the room last, and how their values are written.
    pub fn kinds(&self) -> BTreeMap<String, Kind> {
        let kinds = self.fields.iter().map(|(name, field)| (name.clone(), field.kind));
        kinds
            .chain(self.lines.keys().map(|name| (name.clone(), Kind::Long)))
            .collect()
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
        let line = || {
            self.lines
                .get(name)
                .is_some_and(|line| line.is_theirs(now.and_then(Json::as_str)))
        };
        self.fields.get(name).map_or_else(line, |field| field.is_theirs(now))
    }

    /// The fields that show what another put there.
    pub fn all_theirs(&self, values: &Values) -> BTreeSet<String> {
        let names = self.fields.keys().chain(self.lines.keys());
        let theirs = |name: &&String| self.is_theirs(name, values.now.get(*name));
        names.filter(theirs).cloned().collect()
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

    /// Whether a field was saved with this value by one in the room, or by a save a moment ago with one not known here.
    pub fn saved_with(&self, name: &str, value: Option<&Json>, now: Instant) -> bool {
        let saved = self.fields.get(name).and_then(|field| field.saved.as_ref());
        saved.is_some_and(|(_, known)| {
            known
                .as_ref()
                .map_or_else(|| self.just_saved(now), |known| Some(known) == value)
        })
    }

    /// Whether nobody else is in the room.
    pub fn is_alone(&self) -> bool {
        self.joined && self.peers.is_empty()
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
        self.join += 1;
        Some(json!({ "form": "join", "kinds": Kind::ALL, "no": self.join }))
    }

    fn again(&mut self, now: Instant) {
        let wait = RETRIES[self.tries.min(RETRIES.len() - 1)];
        self.tries += 1;
        self.join_at = Some(now + Duration::from_millis(wait));
    }

    /// The draft came, as `message` says it, to a screen that was read again since the user asked. Whether they ask once more,
    /// and wait for that answer.
    pub fn asks_again(&mut self, message: &Json, now: Instant) -> bool {
        let is_last = message.get("join").and_then(Json::as_u64) == Some(self.join);
        let asks = is_last && !self.joined && !self.is_out();
        if asks {
            (self.join_at, self.tries) = (Some(now), 0);
        }
        asks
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
            *field = Field {
                owed: field.owed.take(),
                ..Field::new(field.kind)
            };
        }
        self.lines.retain(|_, line| line.is_other());
        (self.saving, self.send_at, self.saved_at) = (None, None, None);
        self.past = false;
        self.peers.clear();
        self.focus.clear();
    }

    /// The screen was read again. A field that shows what it came with is of the record: nothing in it is the user's or
    /// another's, and the next change is one of that.
    pub fn reread(&mut self, values: &mut Values, at: Instant) {
        let mut puts = Vec::new();
        self.records(values);
        self.past = self.sent.is_some();
        let is_out = self.is_out();
        for (name, line) in &mut self.lines {
            line.anew(values.shows(name), !is_out);
        }
        self.texts_go(at);
        for (name, field) in &mut self.fields {
            // another saved since what the user did, which the record has not any more
            let first = values.first.get(name);
            field
                .owed
                .take_if(|owed| first.is_some_and(|first| *first != owed.value));
            if values.edited.contains(name) {
                continue;
            }
            if let Some(sent) = self.sent.as_mut().and_then(|sent| sent.get_mut(name)) {
                sent.reread = true;
            }
            // the user put it back to that, which is on its way to the others
            if !is_out && (field.flying.is_some() || field.due) {
                continue;
            }
            let Some(now) = values.now.get(name) else {
                continue;
            };
            field.flying = None;
            field.theirs = None;
            if field.base.is_none() || !alike(Some(now), field.base.as_ref()) {
                // what is in the draft, and not saved, stands in every form
                match field.unsaved().filter(|_| self.joined).cloned() {
                    Some(value) => puts.push((name.clone(), value)),
                    None => (field.base, field.version) = (Some(now.clone()), None),
                }
            }
        }
        for (name, value) in puts {
            if let Some(field) = self.fields.get_mut(&name) {
                field.base = Some(value.clone());
            }
            self.put(&name, &value, false, values);
        }
    }

    /// The record was read again. The room is told of what it has of the fields that are in the draft and not saved, which may
    /// be saved by now.
    fn records(&mut self, values: &Values) {
        if !self.joined {
            return;
        }
        for (name, field) in &mut self.fields {
            let Some(first) = values.first.get(name) else {
                continue;
            };
            let is_new = field.record.as_ref() != Some(first);
            field.record = Some(first.clone());
            // the record has what the user saved, so what they typed since is new to the others
            let nothing = field.flying.is_none() && field.unsaved().is_none();
            if field.posted.take().is_some_and(|posted| nothing && posted == *first) {
                field.stands_on(first.clone());
                continue;
            }
            // the others see what was saved since the user chose
            if nothing && is_new && !field.due && std::mem::take(&mut field.chosen) && field.base.is_some() {
                field.stands_on(first.clone());
                continue;
            }
            let is_unsaved = field.unsaved().is_some_and(|value| is_new || value == first);
            field.tell |= is_unsaved || (is_new && field.flying.is_some());
        }
    }

    /// The record was changed, and has the values still that it had.
    pub fn looked(&mut self, values: &mut Values, now: Instant) {
        self.past = self.sent.is_some();
        if !self.joined {
            return;
        }
        for (name, field) in &mut self.fields {
            if let Some(first) = values.first.get(name).filter(|_| field.unsaved().is_some()) {
                (field.record, field.tell) = (Some(first.clone()), true);
            }
        }
        self.lines.values_mut().for_each(Line::looked);
        self.texts_go(now);
    }

    /// Whether the screen is to be read again to know what the record has.
    pub fn is_past(&self) -> bool {
        self.past && self.sent.is_none()
    }

    /// Whether the user stopped, and does not wait to be in the room again.
    fn is_out(&self) -> bool {
        !self.joined && self.join_at.is_none()
    }

    /// The user was asked, and chose what another put in the field: that is their own now, whatever the record gets.
    pub fn chose(&mut self, name: &str) {
        if let Some(field) = self.fields.get_mut(name) {
            field.theirs = None;
            let nothing = self.joined && field.flying.is_none() && field.unsaved().is_none();
            let record = field
                .record
                .clone()
                .filter(|record| nothing && field.base.as_ref() != Some(record));
            match record {
                // the others see what was saved meanwhile
                Some(record) => field.stands_on(record),
                None => field.chosen = true,
            }
        }
    }

    /// The user was asked, and takes what the form shows by now in a longer text: another's.
    pub fn takes_theirs(&mut self, name: &str, values: &Values, now: Instant) {
        if let (Some(line), Some(shown)) = (self.lines.get_mut(name), values.shows(name).now) {
            line.takes_theirs(shown);
            self.texts_go(now);
        }
    }

    /// The user was asked, and keeps what the form shows in a longer text.
    pub fn keeps(&mut self, name: &str, values: &Values, now: Instant) {
        if let (Some(line), Some(shown)) = (self.lines.get_mut(name), values.shows(name).now) {
            line.keeps(shown, &mut self.no);
            self.texts_go(now);
        }
    }

    /// The user gave up what they had in a field, for what it was saved with. In the room that is a change of theirs.
    pub fn forgets(&mut self, name: &str) {
        if self.is_out() {
            if let Some(field) = self.fields.get_mut(name) {
                *field = Field::new(field.kind);
            }
        }
    }

    /// What is typed goes out now, as the form is about to be another.
    pub fn send_all(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        if !self.joined {
            return Vec::new();
        }
        self.notice(values, now);
        self.flush(values, true)
    }

    /// Leave: what the others typed stays in the form, as the user's own from now on.
    pub fn leave(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        let mut out = Vec::new();
        if self.joined {
            self.notice(values, now);
            out = self.flush(values, true);
            out.append(&mut self.say);
        }
        // one whose join was not answered yet is in the room by then
        if self.joined || (self.join_at.is_some() && self.tries > 0) {
            out.push(json!({ "form": "leave" }));
        }
        for field in self.fields.values_mut() {
            (field.theirs, field.due) = (None, false);
        }
        self.lines.values_mut().for_each(Line::is_left);
        *self = Self {
            fields: std::mem::take(&mut self.fields),
            lines: std::mem::take(&mut self.lines),
            past: self.past,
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
            out = self.flush(values, true);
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
            join: self.join,
            over: std::mem::take(&mut self.over),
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
            // the answer to a join from before the user stopped, or to one that was sent again
            "joined"
                if self.is_out()
                    || message
                        .get("join")
                        .and_then(Json::as_u64)
                        .is_some_and(|no| no != self.join) => {}
            // the answer to a join tried again, or the server says all anew as some of it did not go through
            "joined" if self.joined && self.draft == text_of(message.get("draft")) => {
                self.told_again(message, values, now)
            }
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
            "set" if self.lines.contains_key(&field) => {
                let value = text_of(message.get("value"));
                self.hears(&field, values, now, |line, shows, here| {
                    line.takes(&value, &version, shows, here)
                });
            }
            "set" => self.take(&field, message.get("value"), version, values),
            "ack" if self.lines.contains_key(&field) => {
                self.hears(&field, values, now, |line, shows, here| {
                    line.acked(message, shows, here)
                });
            }
            "ack" => self.acked(&field, message, values),
            "peers" => self.peers = peers_of(message),
            "saving" => self.saving = Some((text_of(message.get("by")), now + SAVING)),
            "saved" => self.saved_by(message, values, now),
            // too much at once: what is there then is sent
            "busy" => {
                if let Some(line) = self.lines.get_mut(&field) {
                    // it was not taken: it is sent again, with what was typed since
                    line.busy();
                } else if let Some(field) = self.fields.get_mut(&field) {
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
    /// with what), or the draft is a new one, as nobody was in the room for a while. Of a longer text the line goes to the room.
    fn enter(&mut self, message: &Json, values: &mut Values, now: Instant) {
        let saved = message.get("saved").and_then(Json::as_array);
        // a server that does not say: then as if it was saved, so nothing older goes over what the others have
        let is_saved = |name: &str| saved.is_none_or(|names| names.iter().any(|one| one.as_str() == Some(name)));
        let given = |of: &str, name: &str| {
            let pair = message.get(of)?.get(name)?;
            Some((pair.get(0)?.clone(), text_of(pair.get(1))))
        };
        // the record may have been changed since the screen was read, by another, or by the user's own save that is on its way
        let anothers = message.get("old").and_then(Json::as_bool).unwrap_or(true);
        let old = anothers || self.sent.is_some();
        let draft = text_of(message.get("draft"));
        let gone = !self.draft.is_empty() && !draft.is_empty() && self.draft != draft;
        if gone {
            // the versions of another draft say nothing of this one's
            self.saves.clear();
        }
        let mut before = std::mem::take(&mut self.fields);
        let mut lines = std::mem::take(&mut self.lines);
        let mut over = std::mem::take(&mut self.over);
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
            past: self.past,
            join: self.join,
            ..Self::default()
        };
        let mut told = serde_json::Map::new();
        let mut of = serde_json::Map::new();
        for (name, kind) in Self::kinds_of(message).unwrap_or_default() {
            let unsaved = given("values", &name);
            if kind == Kind::Long {
                let shows = values.shows(&name);
                let mut line = lines.remove(&name).unwrap_or_else(|| Line::new(shows.came));
                let kept = given("kept", &name).map(|(value, version)| (text_of(Some(&value)), version));
                let kept = kept.as_ref().map(|(text, version)| (text.as_str(), version.as_str()));
                line.due = line.enters(shows, self.here(values, &name, false), unsaved.is_some(), kept);
                self.lines.insert(name, line);
                continue;
            }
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
            // a change on its way when the connection was lost is in the draft, or not
            let agreed = field.agreed(|sent, value| match message.get("arrived") {
                Some(numbers) => numbers.get(&name).and_then(Json::as_u64).is_some_and(|no| no >= sent),
                None => unsaved.as_ref().is_some_and(|(held, _)| held == value),
            });
            let agreed = agreed.filter(|_| !gone);
            let heard = agreed.is_some();
            let base = agreed.unwrap_or_else(|| first.clone());
            // the user's own change, which the others were not told of
            let changed = match &mine {
                Some(mine) => (users || heard) && *mine != base,
                None => edited,
            };
            field = Field {
                theirs: field.theirs.filter(|_| theirs),
                record: Some(first.clone()),
                ..Field::new(kind)
            };
            let Some((value, version)) = unsaved else {
                if let Some((value, version)) = given("kept", &name) {
                    // somebody saved it since who was not in the room: the screen has that
                    let is_records = !old && value != first;
                    // the user's own save, of which the room was not told, went over it, and they never saw it
                    if let Some((over, _)) = over.remove(&name).filter(|(over, came)| {
                        is_records && over.get(1) == Some(&first) && came.as_ref() != Some(&value)
                    }) {
                        of.insert(name.clone(), over);
                    }
                    let value = if is_records { first } else { value };
                    field.saved = Some((version.clone(), Some(value.clone())));
                    self.enter_field(name.clone(), field, now);
                    self.takes(&name, &base, (value, version), changed, values, now);
                    if !changed {
                        values.saved.push(name);
                    }
                    continue;
                }
                if users && !is_saved(&name) {
                    (field.base, field.due) = (Some(first), true);
                } else if changed && is_saved(&name) {
                    (field.base, field.due) = (Some(base), true);
                } else if gone && theirs {
                    // who put it there sends it again, when they have it still
                    field.base = Some(first.clone());
                    self.enter_field(name.clone(), field, now);
                    self.put(&name, &first, false, values);
                    continue;
                } else {
                    field.base = Some(mine.unwrap_or_default());
                    if edited && heard && saved.is_some() && is_saved(&name) {
                        values.saved.push(name.clone());
                    }
                }
                self.enter_field(name, field, now);
                continue;
            };
            let had = self.saves.get(&name).is_some_and(|saved| !later(&version, saved));
            if had || owed.as_ref().is_some_and(|owed| owed.has(&value)) {
                // a save of the user's own had it, which the draft is told, and what was saved
                told.insert(name.clone(), Json::from(version.as_str()));
                field.tell = !anothers;
                // another's came since that save, and the draft has it not any more: only what the user typed since is theirs
                if theirs && !changed {
                    (field.base, field.version) = (Some(value.clone()), Some((version, value.clone())));
                    self.enter_field(name.clone(), field, now);
                    if mine.as_ref() != Some(&value) {
                        self.put(&name, &value, false, values);
                    }
                    continue;
                }
                if mine.as_ref().is_some_and(|mine| *mine != value) {
                    field.due = true;
                    field.owed = mine.filter(|_| !users).map(|value| Owed { value, flying: None });
                }
                (field.base, field.version) = (Some(value.clone()), Some((version, value)));
                self.enter_field(name, field, now);
                continue;
            }
            field.tell = !anothers && value == first;
            self.enter_field(name.clone(), field, now);
            self.takes(&name, &base, (value, version), changed, values, now);
        }
        self.texts_go(now);
        if !told.is_empty() || !of.is_empty() {
            let mut saved = json!({ "form": "saved", "ok": true, "fields": told, "late": true });
            if !of.is_empty() {
                saved["of"] = Json::Object(of);
            }
            self.say.push(saved);
        }
    }

    // ---- longer texts ----

    /// The form has these longer texts: what the user makes of them is known from now on, also before the room is joined.
    pub fn texts(&mut self, values: &Values) {
        for (name, came) in &values.first {
            if !self.lines.contains_key(name) {
                let came = came.as_str().unwrap_or_default();
                self.lines.insert(name.clone(), Line::new(came));
            }
        }
    }

    /// The user gave up what they had in them.
    pub fn forgets_texts(&mut self) {
        self.lines.clear();
    }

    /// The room as a longer text is to be sent there.
    fn here<'a>(&'a self, values: &Values, name: &str, last: bool) -> Here<'a> {
        Here {
            draft: &self.draft,
            // a save of the user's own that went makes the record another
            tellable: self.sent.is_none() && !self.past,
            asked: values.open.contains(name),
            last,
        }
    }

    /// Those that have something to say are sent when the time comes.
    fn texts_go(&mut self, now: Instant) {
        if !self.joined {
            return;
        }
        let asks = self.lines.iter().filter(|(_, line)| line.is_asking());
        for name in asks.map(|(name, _)| name.clone()).collect::<Vec<_>>() {
            self.typed(&name, now);
        }
    }

    /// What the room said of a longer text is heard by its line.
    fn hears(
        &mut self,
        name: &str,
        values: &mut Values,
        now: Instant,
        hear: impl FnOnce(&mut Line, Shows, Here) -> Does,
    ) {
        let Some(mut line) = self.lines.remove(name) else {
            return;
        };
        let does = hear(&mut line, values.shows(name), self.here(values, name, false));
        let (is_refused, is_taken) = (line.is_refused(), !line.is_refused() && !line.is_asking());
        self.lines.insert(name.to_string(), line);
        if let Some(text) = does.put {
            values.put(name, &Json::from(text));
        }
        if does.typed {
            self.typed(name, now);
        }
        // it is too long, and stays here, which the user is told once
        if is_taken {
            self.too_long.remove(name);
        } else if is_refused && self.too_long.insert(name.to_string()) {
            values.refused.push(name.to_string());
        }
    }

    /// The draft once more, while the user is in the room: what they did not hear of. A change that is on its way still comes
    /// to the server after this was said.
    fn told_again(&mut self, message: &Json, values: &mut Values, now: Instant) {
        self.peers = peers_of(message);
        // one written in another way by now is left alone
        let kinds = Self::kinds_of(message).unwrap_or_default();
        let is_known = |name: &String| kinds.iter().any(|(one, _)| one == name);
        let given = |of: &str| message.get(of).and_then(Json::as_object).into_iter().flatten();
        let mut saved = serde_json::Map::new();
        for (is_saved, (name, pair)) in given("values")
            .map(|one| (false, one))
            .chain(given("kept").map(|one| (true, one)))
        {
            let (Some(value), version) = (pair.get(0).cloned(), text_of(pair.get(1))) else {
                continue;
            };
            if is_saved {
                saved.insert(name.clone(), Json::from(version.as_str()));
            }
            if let Some(line) = self.lines.get_mut(name).filter(|_| is_known(name)) {
                line.again();
                self.typed(name, now);
                continue;
            }
            let Some(field) = self.fields.get_mut(name).filter(|_| is_known(name)) else {
                continue;
            };
            // saved before the user was in the room: the screen has it, or what was saved since
            if is_saved && field.version.is_none() && field.flying.is_none() {
                continue;
            }
            let arrived = message.pointer(&format!("/arrived/{name}")).and_then(Json::as_u64);
            let ends = |flying: &mut Flying| arrived.is_some_and(|no| no >= flying.no);
            if let Some(flying) = field.flying.take_if(ends) {
                field.base = Some(value.clone());
                field.version = Some((version, value.clone()));
                if value != flying.value && !field.due {
                    self.put(name, &value, false, values);
                }
                self.settle(name);
            } else if field.version.as_ref().is_none_or(|(known, _)| later(&version, known)) {
                self.take(name, Some(&value), version, values);
            }
        }
        self.stand_on(&saved, values);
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
    fn take(&mut self, name: &str, value: Option<&Json>, version: String, values: &mut Values) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        let value = value.cloned().unwrap_or_default();
        // the user's own value is on its way: it is the later one
        if field.flying.is_some() || field.due {
            field.version = Some((version, value));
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

    /// Put a value in the form. `own`: something in it is of the user.
    fn put(&mut self, name: &str, value: &Json, own: bool, values: &mut Values) {
        if let Some(field) = self.fields.get_mut(name) {
            field.theirs = (!own).then(|| value.clone());
        }
        values.put(name, value);
    }

    fn acked(&mut self, name: &str, message: &Json, values: &mut Values) {
        let no = message.get("no").and_then(Json::as_u64);
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        let Some(flying) = field.flying.take_if(|flying| Some(flying.no) == no) else {
            return;
        };
        if let Some(version) = message.get("version").and_then(Json::as_str) {
            field.version = Some((version.to_string(), flying.value));
            self.too_long.remove(name);
        } else {
            // it is too long, and stays here, which the user is told once
            (field.base, field.refused) = (Some(flying.base), Some(flying.value));
            if self.too_long.insert(name.to_string()) {
                values.refused.push(name.to_string());
            }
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
                let version = version.clone();
                let fields = json!({ name: version });
                self.say.push(json!({ "form": "saved", "ok": true, "fields": fields }));
                field.owed = None;
            }
        }
    }

    // ---- what the user types ----

    fn typed(&mut self, name: &str, now: Instant) {
        let mut wait = TYPED;
        if let Some(line) = self.lines.get_mut(name) {
            line.due = true;
            // a very long text goes to the others whole, so less often
            wait += Duration::from_millis(u64::try_from(line.size() / 32).unwrap_or(0));
        } else if let Some(field) = self.fields.get_mut(name) {
            field.due = true;
        } else {
            return;
        }
        if self.hurry {
            self.send_at = Some(now);
        } else {
            self.send_at.get_or_insert(now + wait);
        }
    }

    /// What the form shows now: what the user changed goes out soon, and what is due by now is answered.
    pub fn turn(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        let mut out = self.answers();
        if !self.joined {
            return out;
        }
        self.notice(values, now);
        if self.send_at.is_some_and(|at| at <= now) {
            out.extend(self.flush(values, false));
        }
        // a save of the user's own makes the record another
        let tellable = !self.saves() && !self.past;
        for (name, field) in self.fields.iter_mut().filter(|_| tellable) {
            if !field.due && std::mem::take(&mut field.tell) {
                if let Some(record) = &field.record {
                    out.push(json!({ "form": "record", "field": name, "value": record }));
                }
            }
        }
        out
    }

    /// See what the user changed.
    pub fn notice(&mut self, values: &Values, now: Instant) {
        let changed = |(name, field): &(&String, &Field)| {
            let value = values.now.get(*name);
            let known = |one: &Option<Json>| one.is_some() && alike(one.as_ref(), value);
            let is_new = !known(&field.base) && !known(&field.refused);
            value.is_some() && field.base.is_some() && !field.due && is_new
        };
        let names = self.fields.iter().filter(changed).map(|(name, _)| name.clone());
        let mut names: Vec<String> = names.collect();
        for (name, line) in &mut self.lines {
            let is_new = line.notice(values.shows(name).now) && !line.due;
            // the next change goes when the one before it was answered
            line.due |= is_new && line.waits();
            if is_new && !line.due {
                names.push(name.clone());
            }
        }
        for name in names {
            self.typed(&name, now);
        }
    }

    /// Send what is due. `last`: the user leaves, so the next change does not wait for the answer to the one before.
    fn flush(&mut self, values: &Values, last: bool) -> Vec<Json> {
        self.send_at = None;
        let mut out = Vec::new();
        for (name, field) in &mut self.fields {
            if !std::mem::take(&mut field.due) {
                continue;
            }
            let before = field.base.clone().unwrap_or_default();
            let is_new = |value: &&Json| !alike(Some(value), Some(&before));
            let Some(value) = values.now.get(name).filter(is_new) else {
                continue;
            };
            self.no += 1;
            out.push(json!({ "form": "set", "field": name, "value": value, "no": self.no }));
            field.base = Some(value.clone());
            field.refused = None;
            let (base, sent) = field.flying.take().map_or((before, Vec::new()), |mut unanswered| {
                unanswered.sent.push((unanswered.no, unanswered.value));
                (unanswered.base, unanswered.sent)
            });
            field.flying = Some(Flying {
                no: self.no,
                value: value.clone(),
                base,
                sent,
            });
        }
        let mut lines = std::mem::take(&mut self.lines);
        let mut no = self.no;
        for (name, line) in &mut lines {
            if !line.due || (line.waits() && !last) {
                continue;
            }
            line.due = false;
            let here = self.here(values, name, last);
            if let Some(mut message) = line.sends(values.shows(name), here, &mut no) {
                (message["form"], message["field"]) = (Json::from("set"), Json::from(name.as_str()));
                out.push(message);
            }
        }
        (self.lines, self.no) = (lines, no);
        out
    }

    /// The user is in the field `name` now, or in none of the shared ones.
    pub fn focus(&mut self, name: &str) -> Option<Json> {
        let name = self.kind(name).map_or("", |_| name);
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
        out.extend(self.flush(values, false));
        out.push(json!({ "form": "saving" }));
        out
    }

    /// The save that was told of does not go: a field is not filled in right.
    pub fn not_sent(&mut self) -> Option<Json> {
        self.hurry = false;
        self.joined
            .then(|| json!({ "form": "saved", "ok": false, "fields": {} }))
    }

    /// Whether a save of the user's own is on its way, or about to go.
    fn saves(&self) -> bool {
        self.hurry || self.sent.is_some()
    }

    /// Whether the draft has all that the form shows, or is not to be waited for: the first answer to a join is.
    pub fn settled(&self) -> bool {
        if !self.joined {
            return self.join_at.is_none() || self.tries > 1;
        }
        self.fields.values().all(|field| field.flying.is_none() && !field.due)
            && self.lines.values().all(Line::is_settled)
    }

    /// The save goes, with these values. Out of the room, or without a connection, it is told to the others once the user is
    /// with them again ([`Self::enter`]).
    pub fn posted(&mut self, values: &Values, now: Instant) {
        self.hurry = false;
        for (name, line) in &mut self.lines {
            if let Some(shown) = values.shows(name).now {
                line.posts(shown, &mut self.no);
            }
        }
        let sent = self.fields.iter().filter_map(|(name, field)| {
            let owed = Owed {
                value: values.now.get(name)?.clone(),
                flying: field.flying.as_ref().map(|flying| flying.value.clone()),
            };
            let sent = Sent {
                base: field.base.clone(),
                reread: false,
                version: field.version.as_ref().map(|(version, _)| version.clone()),
                seen: field.last_seen().cloned(),
                came: values.first.get(name).cloned(),
                ahead: field.flying.is_some() || field.base.as_ref() != Some(&owed.value),
                owed,
            };
            Some((name.clone(), sent))
        });
        self.sent = Some(sent.collect());
        self.texts_go(now);
    }

    /// The same for a save that went before the user was in the room, which only now says which fields are shared. `values`:
    /// what the form showed then, and what it had come with. `edited`: the fields the user typed in, when the screen was read
    /// again since.
    pub fn posted_before(&mut self, values: &Values, edited: Option<&BTreeSet<String>>) {
        let sent = self.sent.get_or_insert_default();
        for name in self.fields.keys() {
            if let Some(value) = values.now.get(name).filter(|_| !sent.contains_key(name)) {
                let owed = Owed {
                    value: value.clone(),
                    flying: None,
                };
                let one = Sent {
                    owed,
                    version: None,
                    seen: None,
                    came: values.first.get(name).cloned(),
                    base: None,
                    ahead: true,
                    reread: edited.is_some_and(|edited| !edited.contains(name)),
                };
                sent.insert(name.clone(), one);
            }
        }
        // a value that the others saved, and the form was made with, the user has seen before they saved another
        for (name, one) in sent {
            let saved = self.fields.get(name).and_then(|field| field.saved.as_ref());
            let saved = saved.filter(|(_, value)| value.is_some() && *value == one.came);
            if let Some((version, _)) = saved.filter(|(at, _)| one.seen.as_ref().is_none_or(|seen| later(at, seen))) {
                one.seen = Some(version.clone());
            }
        }
    }

    /// The answer to that save came. The fields whose value is still what was sent stand on it; one typed in since keeps
    /// its text, not saved yet.
    pub fn saved(&mut self, ok: bool, load: u64, values: &mut Values, now: Instant) -> Vec<Json> {
        self.hurry = false;
        let Some(sent) = self.sent.take() else {
            return Vec::new();
        };
        for (name, line) in &mut self.lines {
            if let Some(shown) = line.saved(ok, load) {
                let stands = values.shows(name).now == Some(&shown);
                let of = if stands { &mut values.saved } else { &mut values.passed };
                of.push(name.clone());
            }
        }
        self.texts_go(now);
        let mut told = serde_json::Map::new();
        // of the short fields what was saved, and the version of the draft the user had seen
        let of = sent.iter().filter(|_| ok);
        let of = of.map(|(name, one)| {
            let saved = json!([one.seen.as_deref().unwrap_or_default(), one.owed.value]);
            (name.clone(), (saved, one.came.clone()))
        });
        let of: BTreeMap<String, (Json, Option<Json>)> = of.collect();
        for (name, one) in sent.into_iter().filter(|_| ok) {
            let Sent {
                seen: _,
                came: _,
                owed,
                version,
                base,
                ahead,
                reread,
            } = one;
            let now = values.now.get(&name);
            let theirs = |field: &Field| field.is_theirs(now) && field.unsaved().is_none();
            // what another set meanwhile, while the user's own was to be sent, which is saved now
            let set = self
                .fields
                .get_mut(&name)
                .filter(|field| field.due && field.flying.is_none() && now == Some(&owed.value));
            let set = set.and_then(|field| {
                // the user's own, sent before, is not another's
                let own = field.base.clone();
                field
                    .unsaved()
                    .filter(|value| **value != owed.value && Some(*value) != own.as_ref())
                    .cloned()
            });
            if let Some(value) = set {
                values.passed.push(name.clone());
                let sets = |field: &mut Field| (field.base, field.due) = (Some(value.clone()), false);
                self.fields.entry(name.clone()).and_modify(sets);
                self.put(&name, &value, false, values);
                continue;
            }
            // half a date is not what was saved
            if now == Some(&owed.value) {
                values.saved.push(name.clone());
            } else if !reread && !self.fields.get(&name).is_some_and(theirs) {
                // what another saved meanwhile is no edit: the screen says which of the two the record has
                values.passed.push(name.clone());
            }
            let Some(field) = self.fields.get_mut(&name) else {
                continue;
            };
            // with nothing else in the draft the others have what was saved, and what was typed since is new to them
            let nothing = field.flying.is_none() && field.unsaved().is_none();
            // unless another's saved text came in it meanwhile: the screen says which was saved last
            let same_base = base
                .as_ref()
                .map_or(field.version.is_none(), |base| field.base.as_ref() == Some(base));
            let is_typed = now == Some(&owed.value) || !reread || values.edited.contains(&name);
            if self.joined && nothing && is_typed && !field.is_theirs(now) {
                if same_base {
                    field.stands_on(owed.value.clone());
                    // there is no more to be sent
                    field.due &= now != Some(&owed.value);
                } else {
                    field.posted = Some(owed.value.clone());
                }
            }
            field.record = Some(owed.value.clone());
            // one set by another since the form was sent is not saved, but the one it was made of is, whatever it was
            let same = field.version.as_ref().filter(|(_, value)| *value == owed.value);
            let version = same.map(|(version, _)| version.clone()).or(version);
            if same.is_none() && ahead {
                field.owed = Some(owed);
            }
            // that it is, the room says, which knows whether another saved since
            if let Some(version) = version {
                told.insert(name.clone(), Json::from(version.as_str()));
                self.saves.insert(name, version);
            }
        }
        if !self.joined {
            self.say.clear();
            self.over = of;
            return Vec::new();
        }
        let mut out = self.answers();
        let mut saved = json!({ "form": "saved", "ok": ok, "fields": told });
        if !of.is_empty() {
            saved["of"] = Json::Object(of.into_iter().map(|(name, (of, _))| (name, of)).collect());
        }
        out.push(saved);
        out
    }

    /// Another's save is over: what it saved is what the form stands on.
    fn saved_by(&mut self, message: &Json, values: &mut Values, now: Instant) {
        let own = message.get("own").and_then(Json::as_bool).unwrap_or(false);
        if !own {
            self.saving = None;
        }
        if !message.get("ok").and_then(Json::as_bool).unwrap_or(false) {
            return;
        }
        if let Some(saved) = message.get("fields").and_then(Json::as_object) {
            self.stand_on(saved, values);
        }
        if !own {
            self.saved_at = Some(now);
        }
    }

    /// These fields were saved, each as it was at a version.
    fn stand_on(&mut self, saved: &serde_json::Map<String, Json>, values: &mut Values) {
        for (name, version) in saved {
            let version = version.as_str().unwrap_or_default();
            if let Some(line) = self.lines.get_mut(name) {
                let shown = values.now.get(name).and_then(Json::as_str);
                if line.is_saved(version, shown, &self.draft) {
                    values.saved.push(name.clone());
                }
                continue;
            }
            let Some(field) = self.fields.get_mut(name) else {
                continue;
            };
            field.is_saved(version);
            let Some((at, value)) = &field.version else {
                continue;
            };
            let same = !later(at, version);
            if same && values.now.get(name) == Some(value) {
                values.saved.push(name.clone());
            }
        }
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

    /// The form of one user: a note of several lines, a name and a status.
    fn values(name: &str, note: &str) -> Values {
        let of = |name: &str, note: &str| BTreeMap::from([("name".into(), json!(name)), ("note".into(), json!(note))]);
        let edited = [("name", name != "Fence"), ("note", note != "One two")];
        let edited = edited.iter().filter(|(_, is)| *is).map(|(name, _)| (*name).to_string());
        Values {
            now: of(name, note),
            first: of("Fence", "One two"),
            edited: edited.collect(),
            ..Values::default()
        }
    }

    fn joined(values: Json) -> Json {
        json!({ "form": "joined", "fields": { "name": "text", "note": "long", "odd": "of tomorrow" }, "values": values,
            "peers": [["m2", "note"]], "saving": null })
    }

    fn at(now: Instant, millis: u64) -> Instant {
        now + Duration::from_millis(millis)
    }

    /// One who asked to be in the room.
    fn joining(now: Instant) -> Room {
        let mut room = Room::default();
        room.join(now);
        room.joins(now).unwrap();
        room
    }

    #[test]
    fn a_join_brings_what_the_others_typed_and_sends_what_the_user_did() {
        let now = Instant::now();
        let mut room = Room::default();
        room.join(now);
        assert_eq!(
            room.joins(now),
            Some(json!({ "form": "join", "kinds": Kind::ALL, "no": 1 }))
        );
        assert_eq!(room.joins(at(now, 1000)), None);
        assert!(room.joins(at(now, 1500)).is_some(), "asked again when no answer came");

        // only the user typed
        let mut form = values("Wall", "One two");
        assert!(room.hear(&joined(json!({})), &mut form, now));
        assert!(room.is_joined() && form.puts.is_empty() && room.kind("odd").is_none());
        assert_eq!(room.peers(), [("m2".to_string(), "note".to_string())]);
        assert!(room.turn(&form, at(now, 100)).is_empty());
        let sent = room.turn(&form, at(now, 250));
        assert_eq!(
            sent,
            [
                json!({ "form": "set", "field": "name", "no": 1, "value": "Wall" }),
                json!({ "form": "set", "field": "note", "no": 2, "line": [["", "One two"]], "shows": 0 })
            ]
        );
        assert!(room.turn(&form, at(now, 900)).is_empty(), "once");

        // both did: theirs is put and the user is asked. The text is the room's to put together
        let mut room = joining(now);
        let mut form = values("Wall", "One big two");
        let draft = json!({ "name": ["Hedge", "5-1"], "note": ["One two three", "4-1"] });
        room.hear(&joined(draft), &mut form, now);
        assert_eq!(form.asks, ["name"]);
        assert_eq!(form.puts["name"], "Hedge");
        assert_eq!(form.puts.get("note"), None);
        assert!(room.is_theirs("name", form.now.get("name")));
        let sent = room.turn(&form, at(now, 250));
        assert_eq!(sent.len(), 1);
        assert_eq!(
            (&sent[0]["line"], &sent[0]["shows"]),
            (&json!([["", "One two"], [1, [[4, 0, "big "]]]]), &json!(0))
        );
        room.hear(&ack(&sent[0], "5-1", Some("One big two three")), &mut form, now);
        assert_eq!(form.puts["note"], "One big two three");
        assert!(
            !room.is_theirs("note", form.now.get("note")),
            "the user typed in it too"
        );
        assert!(room.turn(&form, at(now, 900)).is_empty());
    }

    /// The answer to a longer text: the version it is in, and the text when that is another.
    fn ack(sent: &Json, version: &str, value: Option<&str>) -> Json {
        let mut ack = json!({ "form": "ack", "field": "note", "no": sent["no"], "version": version, "shown": sent.get("shows").is_some() });
        if let Some(value) = value {
            ack["value"] = json!(value);
        }
        ack
    }

    /// What the user has of the note goes to the room.
    fn sends(room: &mut Room, form: &Values, now: Instant) -> Option<Json> {
        room.turn(form, now);
        let said = room.turn(form, at(now, 5000));
        said.into_iter().find(|one| one["field"] == "note")
    }

    /// One who is in the room `draft` with a note that is `text` in the record, as the room was told.
    fn at_the_note(text: &str, now: Instant) -> (Room, Values) {
        let (mut room, mut form) = (joining(now), note(text, text));
        room.hear(&joined_to("1", json!({})), &mut form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        room.hear(&ack(&sent, "2-1", None), &mut form, now);
        (room, form)
    }

    #[test]
    fn a_text_others_change_while_a_change_is_on_its_way_keeps_both() {
        let now = Instant::now();
        let (mut room, _) = at_the_note("One two", now);
        let mut form = note("One two!", "One two");
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            (&sent["base"], &sent["edit"], sent.get("line")),
            (&json!("2-1"), &json!([[7, 0, "!"]]), None)
        );
        // the answer has the other's text, and the user typed on
        let set = |value: &str, version: &str| json!({ "form": "set", "field": "note", "value": value, "version": version, "by": "m2" });
        room.hear(&set("Zero One two", "7-2"), &mut form, now);
        assert!(form.puts.is_empty());
        form.now.insert("note".into(), json!("One two!?"));
        assert_eq!(sends(&mut room, &form, now), None, "one at a time");
        room.hear(&ack(&sent, "8-1", Some("Zero One two!")), &mut form, now);
        assert_eq!(form.now["note"], "Zero One two!?");
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(sent["base"], "8-1");
        room.hear(&ack(&sent, "9-1", None), &mut form, now);
        assert_eq!(sends(&mut room, &form, now), None, "nothing more to say");
        // with nothing on its way it goes in at once, and one that comes late does not
        room.hear(&set("One two!?", "10-2"), &mut form, now);
        room.hear(&set("Zero One two!", "8-2"), &mut form, now);
        assert_eq!(form.now["note"], "One two!?");

        // the version is not there any more: all that the text is made of goes
        form.now.insert("note".into(), json!("One two!? Yes"));
        let sent = sends(&mut room, &form, now).unwrap();
        room.hear(
            &json!({ "form": "ack", "field": "note", "no": sent["no"], "again": true }),
            &mut form,
            now,
        );
        let again = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            again["line"],
            json!([["10-2", "One two!?"], [sent["no"], [[9, 0, " Yes"]]]])
        );

        // a name set by another while the user's own is on its way is the earlier one
        let mut form = values("Wall", "One two");
        let mut room = joining(now);
        room.hear(&joined(json!({})), &mut form, now);
        room.turn(&form, at(now, 250));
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
        let (mut room, mut form) = at_the_note("One", now);
        let refused = |room: &mut Room, form: &mut Values, text: &str| {
            form.now.insert("note".into(), json!(text));
            let sent = sends(room, form, now).unwrap();
            let ack = json!({ "form": "ack", "field": "note", "no": sent["no"], "refused": true });
            room.hear(&ack, form, now);
            assert_eq!(sends(room, form, now), None, "not again before it is another");
            std::mem::take(&mut form.refused).len()
        };
        assert_eq!(refused(&mut room, &mut form, "One and much more"), 1);
        assert_eq!(refused(&mut room, &mut form, "One and much more still"), 0);
        // it can be shared again
        form.now.insert("note".into(), json!("One and"));
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(sent["edit"], json!([[3, 0, " and"]]));
        room.hear(&ack(&sent, "3-1", None), &mut form, now);
        assert_eq!(refused(&mut room, &mut form, "One and much more"), 1);
    }

    /// The room does not take the user's text with what somebody saved in it, as that is too long together: the two are put together
    /// here, as a save of the user's would take the other's words out of the record else. One that is short again is shared again.
    #[test]
    fn what_somebody_saved_is_put_in_a_text_that_is_not_taken() {
        let now = Instant::now();
        let (mut room, _) = at_the_note("One two", now);
        let refuse = |room: &mut Room, form: &mut Values, sent: &Json| {
            let ack = json!({ "form": "ack", "field": "note", "no": sent["no"], "refused": true });
            room.hear(&ack, form, now);
        };
        let mut form = note("One two!", "One two");
        let sent = sends(&mut room, &form, now).unwrap();
        room.hear(&ack(&sent, "3-1", None), &mut form, now);
        let mut form = note("One two!", "Zero One two");
        room.reread(&mut form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(sent["shows"], "Zero One two");
        refuse(&mut room, &mut form, &sent);
        assert_eq!((&form.now["note"], form.refused.len()), (&json!("Zero One two!"), 1));
        assert!(
            !room.is_theirs("note", form.now.get("note")),
            "the user's is not saved yet"
        );
        // what the user takes out of that stays out
        form.now.insert("note".into(), json!("One two!"));
        while let Some(sent) = sends(&mut room, &form, now) {
            refuse(&mut room, &mut form, &sent);
        }
        assert_eq!(form.now["note"], "One two!");

        let long = "One two ".repeat(10_000);
        let (mut room, mut form) = (joining(now), note(&long, &long));
        room.hear(&joined_to("1", json!({})), &mut form, now);
        form.now.insert("note".into(), json!("Short"));
        let sent = sends(&mut room, &form, now).unwrap();
        refuse(&mut room, &mut form, &sent);
        room.posted(&form, now);
        room.saved(true, 1, &mut form, now);
        let mut form = note("Short", "Short");
        room.reread(&mut form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        refuse(&mut room, &mut form, &sent);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(sent["line"], json!([["", "Short"]]));
    }

    /// What was sent goes again by the same name, with what was typed since, whether it arrived or not: the room knows that. No
    /// change goes by its version alone before there was an answer on the new connection.
    #[test]
    fn a_change_on_its_way_when_the_connection_was_lost_is_made_once() {
        let now = Instant::now();
        let (mut room, _) = at_the_note("One two", now);
        let mut form = note("One two!", "One two");
        let first = sends(&mut room, &form, now).unwrap();
        room.lost(now);
        room.joins(now);
        form.now.insert("note".into(), json!("One two! Yes"));
        room.hear(
            &joined_to("1", json!({ "note": ["One two! three", "9-1"] })),
            &mut form,
            now,
        );
        assert!(form.puts.is_empty());
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            sent["line"],
            json!([
                ["2-1", "One two"],
                [first["no"], [[7, 0, "!"]]],
                [sent["no"], [[8, 0, " Yes"]]]
            ])
        );
        room.hear(&ack(&first, "9-1", None), &mut form, now);
        assert!(form.puts.is_empty(), "an answer to the one before");
        room.hear(&ack(&sent, "10-1", Some("One two! Yes three")), &mut form, now);
        assert_eq!(form.now["note"], "One two! Yes three");

        // the draft is another: the names are those of the one before, and it may know none of them
        room.lost(now);
        room.joins(now);
        room.hear(&joined_to("7", json!({})), &mut form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            sent["line"],
            json!([["", "One two"], ["1/10-1", [[7, 0, "! Yes three"]]]])
        );
    }

    /// The server had too much to do: what was sent goes again with all that was typed since.
    #[test]
    fn a_change_that_was_not_taken_goes_again_with_what_was_typed_since() {
        let now = Instant::now();
        let (mut room, _) = at_the_note("One", now);
        let mut form = note("One two", "One");
        let first = sends(&mut room, &form, now).unwrap();
        form.now.insert("note".into(), json!("One two three"));
        assert_eq!(sends(&mut room, &form, now), None);
        room.hear(&json!({ "form": "busy", "field": "note" }), &mut form, now);
        assert!(!room.settled());
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            sent["line"],
            json!([
                ["2-1", "One"],
                [first["no"], [[3, 0, " two"]]],
                [sent["no"], [[7, 0, " three"]]]
            ])
        );
        room.hear(&ack(&sent, "5-1", None), &mut form, now);
        assert!(room.settled());
        assert_eq!(sends(&mut room, &form, now), None);
    }

    #[test]
    fn a_save_is_of_what_was_sent_and_the_others_forms_stand_on_it() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = values("Fence", "One two");
        room.hear(
            &joined(json!({ "name": ["Hedge", "5-2"], "note": ["One", "5-3"] })),
            &mut form,
            now,
        );
        let sent = sends(&mut room, &form, now).unwrap();
        room.hear(&ack(&sent, "5-3", Some("One")), &mut form, now);
        let said = room.save(&form, now);
        assert_eq!(said, [json!({ "form": "saving" })]);
        assert!(room.settled());
        room.posted(&form, now);
        // the user typed on, and another set the name, before the answer
        form.now.insert("note".into(), json!("One more"));
        room.hear(
            &json!({ "form": "set", "field": "name", "value": "Gate", "version": "6-2" }),
            &mut form,
            now,
        );
        form.saved.clear();
        let saved = room.saved(true, 3, &mut form, now).pop().unwrap();
        assert_eq!(
            saved,
            json!({ "form": "saved", "ok": true, "fields": { "name": "5-2" }, "of": { "name": ["5-2", "Hedge"] } }),
            "the name as it was sent, not the one set since"
        );
        assert!(form.saved.is_empty());
        assert_eq!(form.passed, ["note", "name"]);

        // another saves: nothing is sent meanwhile, and what is as they saved it stands
        room.hear(&json!({ "form": "saving", "by": "m2" }), &mut form, now);
        assert_eq!(room.saving_by(now), Some("m2"));
        assert_eq!(room.saving_by(at(now, 21_000)), None, "not for ever");
        let done = json!({ "form": "saved", "ok": true, "by": "m2", "fields": { "name": "6-2", "note": "6-3" } });
        room.hear(&done, &mut form, now);
        assert_eq!(room.saving_by(now), None);
        assert_eq!(form.saved, ["name"]);
        assert!(room.just_saved(now));
    }

    /// A save that did not wait for the answer to a change says that the change is saved when the answer comes.
    #[test]
    fn a_change_answered_after_its_save_is_said_to_be_saved() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = values("Fence", "One two");
        room.hear(&joined(json!({})), &mut form, now);
        form.now.insert("name".into(), json!("Wall"));
        assert_eq!(room.save(&form, now).len(), 3);
        assert!(!room.settled());
        room.posted(&form, now);
        assert_eq!(room.saved(true, 3, &mut form, now).pop().unwrap()["fields"], json!({}));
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
        room.posted(&form, now);
        room.saved(true, 3, &mut form, now);
        form.first = form.now.clone();
        form.edited.clear();
        room.lost(now);
        room.hear(&joined(json!({ "name": ["Gate", "7-2"] })), &mut form, now);
        assert!(room.answers().is_empty());
        assert_eq!(form.now["name"], "Gate");
    }

    /// A value the others saved, which the form was made with, is not put back over the one the user saved after it.
    #[test]
    fn a_save_answered_after_the_join_says_which_saved_value_the_user_had_seen() {
        let now = Instant::now();
        let message = |saved: &str| {
            let mut message = joined(json!({}));
            message["old"] = json!(false);
            message["saved"] = json!(["name"]);
            message["kept"] = json!({ "name": [saved, "5-2"] });
            message
        };
        // the form came with "Fence", and the user saves "Wall"
        for (kept, seen) in [("Fence", "5-2"), ("Gate", "")] {
            // the answer comes when they are in the room
            let mut room = joining(now);
            let mut form = values("Wall", "One two");
            let posted = form.clone();
            room.posted(&form, now);
            room.hear(&message(kept), &mut form, now);
            room.posted_before(&posted, None);
            let said = room.saved(true, 3, &mut form, now).pop().unwrap();
            assert_eq!(said["of"]["name"], json!([seen, "Wall"]), "{kept}");

            // the same for one who was in the room before, and knows its fields
            let mut room = joining(now);
            let mut form = values("Fence", "One two");
            room.hear(&joined(json!({ "name": ["Fence", "3-2"] })), &mut form, now);
            room.leave(&form, now);
            let mut form = values("Wall", "One two");
            room.posted(&form, now);
            room.join(now);
            room.joins(now);
            room.hear(&message(kept), &mut form, now);
            room.posted_before(&Values::default(), None);
            let said = room.saved(true, 3, &mut form, now).pop().unwrap();
            let seen = if seen.is_empty() { "3-2" } else { seen };
            assert_eq!(said["of"]["name"], json!([seen, "Wall"]), "{kept}");

            // it came before the user joined: only a value they never saw is given back to the others
            let mut room = joining(now);
            let mut form = values("Fence", "One two");
            room.hear(&joined(json!({ "name": ["Fence", "3-2"] })), &mut form, now);
            room.leave(&form, now);
            let mut form = values("Wall", "One two");
            room.posted(&form, now);
            room.saved(true, 3, &mut form, now);
            form.first = form.now.clone();
            form.edited.clear();
            room.join(now);
            room.joins(now);
            room.hear(&message(kept), &mut form, now);
            let of: Vec<Json> = room.answers().iter().map(|said| said["of"]["name"].clone()).collect();
            let given = if kept == "Gate" {
                vec![json!(["3-2", "Wall"])]
            } else {
                Vec::new()
            };
            assert_eq!(of, given, "{kept}");
        }
    }

    /// The form of one who edits a note, made of `first`.
    fn note(now: &str, first: &str) -> Values {
        let edited = (now != first).then(|| "note".to_string());
        Values {
            now: BTreeMap::from([("note".into(), json!(now))]),
            first: BTreeMap::from([("note".into(), json!(first))]),
            edited: edited.into_iter().collect(),
            ..Values::default()
        }
    }

    /// The answer to a join of one whose screen has what the record has, in the draft named so.
    fn joined_to(draft: &str, values: Json) -> Json {
        let mut message = joined(values);
        (message["old"], message["draft"], message["saved"]) = (json!(false), json!(draft), json!([]));
        message
    }

    /// The form shows what the room makes of a text, which knows what was saved since: a save pressed before the answer waits.
    #[test]
    fn a_draft_is_not_shown_before_the_room_has_what_the_record_has() {
        let now = Instant::now();
        let (mut room, mut form) = (joining(now), note("One two new", "One two new"));
        room.hear(
            &joined_to("1", json!({ "note": ["One two three", "4-1"] })),
            &mut form,
            now,
        );
        assert!(form.puts.is_empty(), "{:?}", form.puts);
        let sent = room.save(&form, now);
        assert!(!room.settled(), "the save waits");
        assert_eq!(
            (&sent[0]["line"], &sent[0]["shows"]),
            (&json!([["", "One two new"]]), &json!(0))
        );
        room.hear(&ack(&sent[0], "5-1", Some("One two new three")), &mut form, now);
        assert_eq!(form.now["note"], "One two new three");
        assert!(room.settled() && room.is_theirs("note", form.now.get("note")));
    }

    /// The text that was sent to be saved is told by its name, and with the load of the screen once it is saved; what was typed
    /// since goes after it. What the screen has is not told while the save is on its way.
    #[test]
    fn a_saved_text_is_told_once_it_is_saved() {
        let now = Instant::now();
        let (mut room, _) = at_the_note("One", now);
        let mut form = note("One two", "One");
        room.posted(&form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(sent["line"][1][2], "p");
        assert_eq!((sent.get("saved"), sent.get("shows")), (None, None));
        let post = sent["line"][1].clone();
        room.hear(&ack(&sent, "3-1", None), &mut form, now);
        form.now.insert("note".into(), json!("One two three"));
        room.saved(true, 3, &mut form, now);
        assert_eq!(form.passed, ["note"]);
        form.first.insert("note".into(), json!("One two"));
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            sent["line"],
            json!([
                [post[0], "One two", "p"],
                ["3-1", [[0, 0, ""]]],
                [sent["no"], [[7, 0, " three"]]]
            ])
        );
        assert_eq!((&sent["saved"], &sent["shows"]), (&json!(3), &json!(0)));
        room.hear(&ack(&sent, "4-1", None), &mut form, now);
        assert_eq!(sends(&mut room, &form, now), None, "it is told");

        // one that failed is not claimed
        room.posted(&form, now);
        room.saved(false, 4, &mut form, now);
        form.now.insert("note".into(), json!("One two three four"));
        assert_eq!(sends(&mut room, &form, now).unwrap().get("saved"), None);
    }

    /// Saves that leave the screen as it is, by one who joins the room after them: the texts others may have read are named, and
    /// they are not more with every save.
    #[test]
    fn what_was_saved_before_the_room_was_joined_is_told_in_a_few_texts() {
        let now = Instant::now();
        let mut room = Room::default();
        let mut form = note("One", "One");
        room.texts(&form);
        for at in 0..9 {
            form.now.insert("note".into(), json!(format!("One {at}")));
            room.posted(&form, now);
            room.saved(true, 5, &mut form, now);
            form.first = form.now.clone();
        }
        room.join(now);
        room.joins(now);
        room.hear(&joined_to("1", json!({})), &mut form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        let line = sent["line"].as_array().unwrap();
        assert!((2..6).contains(&line.len()), "{sent}");
        assert_eq!(line[0], json!(["", "One"]));
        assert_eq!((&line.last().unwrap()[2], &sent["saved"]), (&json!("p"), &json!(5)));
        assert_eq!(sent["shows"], json!(line.len() - 1));
    }

    /// The screen was read again. With the same in the record there is nothing to say. Where that has another text the form shows
    /// it until the room answers, which is told, and what the user has goes on.
    #[test]
    fn a_screen_read_again_tells_the_room_what_the_record_has() {
        let now = Instant::now();
        let (mut room, mut form) = at_the_note("One", now);
        room.reread(&mut form, now);
        assert_eq!(sends(&mut room, &form, now), None, "nothing is new");
        let set = json!({ "form": "set", "field": "note", "value": "One two", "version": "4-2" });
        room.hear(&set, &mut form, now);
        assert!(room.is_theirs("note", form.now.get("note")));
        let mut form = note("One big", "One big");
        room.reread(&mut form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            (&sent["line"], &sent["shows"]),
            (&json!([["", "One big"]]), &json!(0)),
            "nothing in it was the user's"
        );
        // the user types in what the form shows
        form.now.insert("note".into(), json!("One big!"));
        form.edited.insert("note".into());
        room.hear(&ack(&sent, "5-1", Some("One two big")), &mut form, now);
        assert_eq!(form.now["note"], "One two big!");
        assert!(!room.is_theirs("note", form.now.get("note")));

        // while a save of the user's own is on its way it may be what the record had before that
        let (mut room, form) = at_the_note("One", now);
        room.posted(&form, now);
        let mut form = note("One old", "One old");
        room.reread(&mut form, now);
        room.saved(true, 3, &mut form, now);
        assert!(room.is_past());
        assert_eq!(sends(&mut room, &form, now).unwrap().get("shows"), None);
        room.reread(&mut form, now);
        assert!(!room.is_past());
        assert!(sends(&mut room, &form, now).unwrap().get("shows").is_some());
    }

    /// The user was asked, before they were in the room or in it: nothing goes until they chose. What they keep says so, and what
    /// they take of the others is no change of theirs, though what they saved is told still.
    #[test]
    fn what_the_user_chose_goes_when_they_did() {
        let now = Instant::now();
        let asked = |room: &mut Room| {
            room.texts(&note("One", "One"));
            room.notice(&note("One mine", "One"), now);
            let mut form = note("One mine", "One theirs");
            form.open.insert("note".into());
            room.reread(&mut form, now);
            room.join(now);
            room.joins(now);
            room.hear(&joined_to("1", json!({})), &mut form, now);
            assert_eq!(sends(room, &form, now), None);
            form.open.clear();
            form
        };
        let mut room = Room::default();
        let mut form = asked(&mut room);
        room.keeps("note", &form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(sent["line"][0], json!(["", "One"]));
        assert_eq!(
            (&sent["line"][1][1], &sent["line"][1][2]),
            (&json!([[3, 0, " mine"]]), &json!("k"))
        );
        assert_eq!(sent["shows"], "One theirs");
        room.hear(&ack(&sent, "3-1", None), &mut form, now);
        form.now.insert("note".into(), json!("One mine!"));
        let sent = sends(&mut room, &form, now).unwrap();
        assert!(!sent.to_string().contains("\"k\""), "once: {sent}");

        let mut room = Room::default();
        let mut form = asked(&mut room);
        form.now = form.first.clone();
        room.takes_theirs("note", &form, now);
        let sent = sends(&mut room, &form, now).unwrap();
        assert_eq!(
            (&sent["line"], &sent["shows"]),
            (&json!([["", "One theirs"]]), &json!(0))
        );
    }

    /// Another's value that they took back since is not sent as the user's, though the draft has what the user saved by then.
    #[test]
    fn anothers_value_is_not_sent_for_one_the_user_saved() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = values("Fence", "One two");
        let posted = form.clone();
        room.posted(&form, now);
        room.hear(&joined_to("1", json!({})), &mut form, now);
        room.posted_before(&posted, None);
        let set = json!({ "form": "set", "field": "name", "value": "Gate", "version": "6-2" });
        room.hear(&set, &mut form, now);
        room.saved(true, 3, &mut form, now);
        assert_eq!(form.now["name"], "Gate");
        room.lost(now);
        room.joins(now);
        form.edited.insert("name".to_string());
        room.hear(&joined_to("1", json!({ "name": ["Fence", "7-2"] })), &mut form, now);
        assert_eq!(form.now["name"], "Fence");
        let sent = room.turn(&form, at(now, 250));
        let is_name = |one: &Json| one["form"] == "set" && one["field"] == "name";
        assert!(!sent.iter().any(is_name), "{sent:?}");
    }

    #[test]
    fn leaving_keeps_what_the_form_shows_and_a_full_room_is_not_tried_again() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = values("Fence", "One two");
        room.hear(&joined(json!({ "name": ["Hedge", "5-2"] })), &mut form, now);
        assert_eq!(room.leave(&form, now).pop(), Some(json!({ "form": "leave" })));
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
