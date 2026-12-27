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
//! What the **record** has is the room's to put in a longer text, once for all in it: a client says what it read there, or that
//! the user's own change is made in what they saved, and shows what the room makes of it ([`Room::turn`]). It merges the two
//! itself only where the room has the text it was made in. The server believes a client whose screen is of the record as it
//! is now, which is told by the load of the screen, and an answer to a join from before the user left is not heard.
//!
//! A save goes when all that was typed is in the draft ([`Room::settled`]), so the server can be told of each value that it
//! is saved. When there was no answer it goes all the same, and what it had is told when the draft is there again
//! ([`Owed`]): the draft then has older values than the record, which must not come back.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use moqui_lib::text_edit::{changes, merge, units, Edit};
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

/// Whether a longer text of the draft lacks something of `record`, which the record has: saved since the draft was made, or
/// taken out by the others. The room knows which. The form does not show that text before the room answered, or a save
/// pressed then would take out of the record what was saved.
fn lacks(value: &Json, record: &Json) -> bool {
    let edits = changes(&text_of(Some(record)), &text_of(Some(value)));
    edits.iter().any(|edit| edit.out > 0)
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
    /// Those, by their numbers.
    sent: Vec<(u64, Json)>,
    /// How often the screen had been read by then.
    read: u64,
}

/// What a save of the user's own had of a field whose last change was on its way: neither is unsaved any more.
#[derive(Clone, Debug)]
struct Owed {
    value: Json,
    flying: Option<Json>,
    /// What the others had been told by then: when that is all still, what was typed since is made of `value`. None once they
    /// told more: the draft may have this text again, which is no change of theirs to what was saved.
    base: Option<Json>,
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

/// What the room is told of the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tell {
    /// What it has: the room puts in what is new to the draft.
    Read,
    /// That it has the text the user's own changes are made in, which bring what is new with them.
    Own,
    /// What it has when the screen was read again: the server takes this one for an older one.
    Next,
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
    tell: Option<Tell>,
    /// What the record had when the user's text was made of it, until a text came from the room with what it has since.
    untold: Option<Json>,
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
            saved: None,
            seen: None,
            record: None,
            posted: None,
            chosen: false,
            tell: None,
            untold: None,
            owed: None,
        }
    }

    /// What the user saved of `base`: what they typed since is made of that. None when the others told more since.
    fn saved_of(&self, base: &Json) -> Option<Json> {
        let owed = self.owed.as_ref().filter(|_| self.kind == Kind::Long)?;
        (owed.base.as_ref() == Some(base) && owed.value != *base).then(|| owed.value.clone())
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

    /// Whether another's text is to be shown with the answer to a change that is still to be sent.
    fn waits(&self) -> bool {
        self.later.is_some() && self.flying.is_none()
    }

    /// Whether `now`, what the form shows, is what another put there.
    fn is_theirs(&self, now: Option<&Json>) -> bool {
        self.theirs.is_some() && now.is_some() && alike(self.theirs.as_ref(), now)
    }

    /// What the others had when this was heard of last: with the change that was on its way when it `arrived`. None when
    /// nothing was heard. And whether that is of a draft, and not only of the record.
    fn agreed(&mut self, arrived: impl Fn(u64, &Json) -> bool) -> (Option<Json>, bool) {
        let drafted = self.version.is_some();
        let Some(mut flying) = self.flying.take() else {
            return (self.base.take(), drafted);
        };
        flying.sent.push((flying.no, flying.value));
        let last = flying.sent.into_iter().rfind(|(no, value)| arrived(*no, value));
        match last {
            Some((_, value)) => (Some(value), true),
            None => (Some(flying.base), drafted),
        }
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
    /// How often the screen was read, or looked at and was as it was.
    read: u64,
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
        (self.saving, self.send_at, self.saved_at) = (None, None, None);
        self.peers.clear();
        self.focus.clear();
    }

    /// The screen was read again. A field that shows what it came with is of the record: nothing in it is the user's or
    /// another's, and the next change is one of that.
    pub fn reread(&mut self, values: &mut Values, at: Instant) {
        let mut puts = Vec::new();
        self.records(values, at);
        let is_out = self.is_out();
        for (name, field) in &mut self.fields {
            // another saved since what the user did, which the record has not any more
            let first = values.first.get(name);
            field
                .owed
                .take_if(|owed| first.is_some_and(|first| *first != owed.value));
            // of what they left, this is what the user made of it since
            let since = field.owed.as_ref().filter(|owed| is_out || owed.base == field.base);
            if !self.joined && since.is_some() && field.kind == Kind::Long {
                continue;
            }
            if values.edited.contains(name) {
                continue;
            }
            if let Some(sent) = self.sent.as_mut().and_then(|sent| sent.get_mut(name)) {
                sent.reread = true;
            }
            // the user put it back to that, which is on its way to the others; or nothing is, and another's text waits for
            // the room's answer (`later`)
            let waits = field.later.is_some() && field.version.is_none();
            let sends = field.flying.is_some() || (field.due && !waits);
            if !is_out && sends {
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
    /// be saved by now; and of another longer text than before, which it puts in the draft, once for all. Where the draft has
    /// none that goes in what the user typed.
    fn records(&mut self, values: &mut Values, now: Instant) {
        self.read += 1;
        if !self.joined {
            return;
        }
        let mut changed = Vec::new();
        for (name, field) in &mut self.fields {
            let Some(first) = values.first.get(name) else {
                continue;
            };
            let is_new = field.record.as_ref() != Some(first);
            let before = field.record.replace(first.clone()).filter(|_| is_new);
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
            let is_next = field.tell == Some(Tell::Next);
            if field.unsaved().is_some_and(|value| is_new || is_next || value == first)
                || (is_new && field.flying.is_some())
            {
                field.tell = Some(Tell::Read);
                let lacks_it = field.kind == Kind::Long && field.base.as_ref().is_none_or(|base| lacks(base, first));
                field.untold = field.untold.take().or(before).filter(|_| lacks_it);
            } else if is_new && field.kind == Kind::Long && field.unsaved().is_none() && values.edited.contains(name) {
                changed.push((name.clone(), field.base.clone().unwrap_or_default(), first.clone()));
            }
        }
        for (name, base, first) in changed {
            self.stands_in(&name, &base, first, values, now);
        }
    }

    /// The user's text, made of `base`, goes on in this one of the record, which is no version of the draft.
    fn stands_in(&mut self, name: &str, base: &Json, record: Json, values: &mut Values, now: Instant) {
        self.now_is(name, (base, None), (record, String::new()), values, now);
        if let Some(field) = self.fields.get_mut(name) {
            field.stands_on(field.base.clone().unwrap_or_default());
        }
    }

    /// The record was changed, and has the values still that it had.
    pub fn looked(&mut self, values: &mut Values) {
        self.read += 1;
        for (name, field) in &mut self.fields {
            if let Some(first) = values
                .first
                .get(name)
                .filter(|_| self.joined && field.unsaved().is_some())
            {
                (field.record, field.tell) = (Some(first.clone()), Some(Tell::Read));
            }
        }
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
            read: self.read,
            join: self.join,
            ..Self::default()
        };
        let mut told = serde_json::Map::new();
        let mut of = serde_json::Map::new();
        let mut saves = Vec::new();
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
            let chosen = field.chosen;
            let owed = field.owed.take();
            let known = field.base.clone();
            // what the record had when the room was told of it last, and before anything the user typed
            let record = field.untold.take().or(field.record.take());
            let unsaved = given("values", &name);
            // a change on its way when the connection was lost is in the draft, or not
            let (agreed, drafted) = field.agreed(|sent, value| match message.get("arrived") {
                Some(numbers) => numbers.get(&name).and_then(Json::as_u64).is_some_and(|no| no >= sent),
                None if kind == Kind::Long => message.get("had").and_then(Json::as_u64).is_some_and(|no| no >= sent),
                None => unsaved.as_ref().is_some_and(|(held, _)| held == value),
            });
            let knew = agreed.is_some();
            // the others were told nothing since the user saved, but for a change that did not arrive
            let is_known = |base: &Option<Json>| base.is_some() && (*base == known || *base == agreed);
            let nothing_since = owed.as_ref().is_some_and(|owed| is_known(&owed.base));
            // the text of the record that the user's own was made in, which is another by now
            let made_in = if drafted && gone {
                record.clone()
            } else {
                agreed.clone().filter(|_| !drafted)
            };
            let made_in = made_in.filter(|made_in| knew && *made_in != first);
            let agreed = agreed.filter(|_| !gone);
            let heard = agreed.is_some();
            let mut base = agreed.unwrap_or_else(|| first.clone());
            // the record has what they saved, and what they typed since is made of that: the draft may know of neither
            let has_saved = owed.as_ref().is_some_and(|owed| owed.value == first);
            if kind == Kind::Long && !drafted && !old && has_saved {
                base = first.clone();
            }
            // what they typed since a save is made of that, and that of what the others know
            let via = owed.as_ref().filter(|_| kind == Kind::Long && nothing_since);
            let via = via.map(|owed| owed.value.clone()).filter(|value| *value != base);
            if let Some(owed) = owed.as_ref().filter(|owed| kind == Kind::Long && owed.value != base) {
                saves.push((name.clone(), owed.value.clone()));
            }
            // the user's own change, which the others were not told of
            let changed = match &mine {
                Some(mine) => (users || heard) && (*mine != base || via.is_some()),
                None => edited,
            };
            let shown = mine.clone().unwrap_or_default();
            // the draft may not have it yet, and be gone before it does
            let has_not = |(value, _): &(Json, String)| kind == Kind::Long && base != first && lacks(value, &first);
            let untold = record.filter(|record| *record != first && unsaved.as_ref().is_some_and(has_not));
            field = Field {
                theirs: field.theirs.filter(|_| theirs),
                record: Some(first.clone()),
                untold,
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
                    let value = if is_records { first.clone() } else { value };
                    field.saved = Some((version.clone(), Some(value.clone())));
                    self.enter_field(name.clone(), field, now);
                    if kind == Kind::Long && is_records {
                        // it goes on in what the record has, also where nothing was typed yet: the version is that of the
                        // text that was saved before, and a change sent by it would be put in that
                        self.stands_in(&name, &base, value, values, now);
                    } else if kind == Kind::Long && changed {
                        // what was typed since goes in what the others saved meanwhile
                        self.now_is(&name, (&base, via.as_ref()), (value, version), values, now);
                    } else {
                        self.takes(&name, &base, (value, version), changed, values, now);
                    }
                    if !changed {
                        values.saved.push(name);
                    }
                    continue;
                }
                // the record has another text by now than the user's was made in: theirs goes in that, also when they kept it over that
                // (only what they took of another is `chosen`)
                let made_in = made_in.filter(|_| kind == Kind::Long && users && owed.is_none() && !chosen);
                if let Some(made_in) = made_in {
                    self.enter_field(name.clone(), field, now);
                    self.stands_in(&name, &made_in, first, values, now);
                    continue;
                }
                // of a draft that is gone a longer text goes on with all that it had
                let goes_on = users || (gone && knew && kind == Kind::Long && shown != first);
                if goes_on && !is_saved(&name) {
                    (field.base, field.due) = (Some(first), true);
                } else if changed && is_saved(&name) {
                    (field.base, field.due) = (Some(base), true);
                } else if gone && theirs && kind != Kind::Long {
                    // who put it there sends it again, when they have it still
                    field.base = Some(first.clone());
                    self.enter_field(name.clone(), field, now);
                    self.put(&name, &first, false, values);
                    continue;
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
            if had || owed.as_ref().is_some_and(|owed| owed.has(&value)) {
                // a save of the user's own had it, which the draft is told, and what was saved
                told.insert(name.clone(), Json::from(version.as_str()));
                field.tell = (!anothers).then_some(Tell::Read);
                // another's came since that save, and the draft has it not any more: only what the user typed since is theirs
                if theirs && !changed && kind != Kind::Long {
                    (field.base, field.version) = (Some(value.clone()), Some((version, value.clone())));
                    self.enter_field(name.clone(), field, now);
                    if mine.as_ref() != Some(&value) {
                        self.put(&name, &value, false, values);
                    }
                    continue;
                }
                if kind == Kind::Long && drafted && heard && !nothing_since && base != value {
                    self.enter_field(name.clone(), field, now);
                    self.now_is(&name, (&base, None), (value, version), values, now);
                    continue;
                }
                // what they took out since that save, which has left what was there before it, is taken out of what was saved
                if let Some(owed) = owed.as_ref().filter(|owed| {
                    kind == Kind::Long && users && nothing_since && owed.value != value && mine.as_ref() == Some(&value)
                }) {
                    (field.base, field.due) = (Some(owed.value.clone()), true);
                    self.enter_field(name, field, now);
                    continue;
                }
                if mine.as_ref().is_some_and(|mine| *mine != value) {
                    field.due = true;
                    field.owed = mine.filter(|_| !users).map(|value| Owed {
                        value,
                        flying: None,
                        base: None,
                    });
                }
                (field.base, field.version) = (Some(value.clone()), Some((version, value)));
                self.enter_field(name, field, now);
                continue;
            }
            // made in what the record has, which may be new to the draft: the server puts both in that, and answers with it
            // also when the record is another by the user's own save, which is on its way
            let stands = kind == Kind::Long && mine.is_some() && base == first && base != value;
            let lacks_it = stands && (!anothers || self.sent.is_some()) && lacks(&value, &first);
            if lacks_it || (stands && !anothers && changed) {
                (field.base, field.due) = (Some(base), true);
                // which the form does not show before
                field.later = Some((version, value));
                self.enter_field(name, field, now);
                continue;
            }
            field.tell = (!anothers && (kind == Kind::Long || value == first)).then_some(Tell::Read);
            self.enter_field(name.clone(), field, now);
            if kind == Kind::Long {
                self.now_is(&name, (&base, via.as_ref()), (value, version), values, now);
            } else {
                self.takes(&name, &base, (value, version), changed, values, now);
            }
        }
        // what the user saved goes in with their change, or is told
        for (name, value) in saves {
            if let Some(field) = self.fields.get_mut(&name) {
                field.record = Some(value);
                field.tell = Some(if field.due { Tell::Own } else { Tell::Read });
            }
        }
        if !told.is_empty() || !of.is_empty() {
            let mut saved = json!({ "form": "saved", "ok": true, "fields": told, "late": true });
            if !of.is_empty() {
                saved["of"] = Json::Object(of);
            }
            self.say.push(saved);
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
                field.later = None;
                if field.kind == Kind::Long {
                    self.now_is(name, (&flying.value, None), (value, version), values, now);
                } else {
                    field.base = Some(value.clone());
                    field.version = Some((version, value.clone()));
                    if value != flying.value && !field.due {
                        self.put(name, &value, false, values);
                    }
                }
                self.settle(name);
            } else if field.version.as_ref().is_none_or(|(known, _)| later(&version, known)) {
                self.take(name, Some(&value), version, values, now);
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
    fn take(&mut self, name: &str, value: Option<&Json>, version: String, values: &mut Values, now: Instant) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        let value = value.cloned().unwrap_or_default();
        if field.kind == Kind::Long {
            // who made it may not know what was saved: the room is told once what the record has, or the user's change is
            // made in that, and the answer has all three
            let known = field.record.as_ref().filter(|_| field.unsaved().is_none()).cloned();
            let known = known.filter(|known| lacks(&value, known));
            let is_base = field.version.is_none() && known.is_some() && known == field.base;
            // one waits for that already
            let waits = field.waits() && field.base.as_ref().is_some_and(|base| lacks(&value, base));
            if waits || (is_base && field.flying.is_none() && values.now.contains_key(name)) {
                field.later = Some((version, value));
                self.typed(name, now);
                return;
            }
            if known.is_some() {
                field.tell = Some(Tell::Read);
            }
            // the answer to the change on its way comes first: it says where that went
            if field.flying.is_some() {
                field.later = Some((version, value));
            } else {
                field.later = None;
                let base = field.base.clone().unwrap_or_default();
                self.now_is(name, (&base, None), (value, version), values, now);
            }
            return;
        }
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

    /// The text of all is this now, of which the user's is made of `base`: theirs goes in around what the user typed since.
    /// `via`: what they saved of `base`, which they typed on in.
    fn now_is(
        &mut self,
        name: &str,
        (base, via): (&Json, Option<&Json>),
        (value, version): (Json, String),
        values: &mut Values,
        now: Instant,
    ) {
        let Some(field) = self.fields.get_mut(name) else {
            return;
        };
        let mine = values.text(name);
        let theirs = text_of(Some(&value));
        let via = via.cloned().or_else(|| field.saved_of(base));
        let made_of = base.clone();
        let mut base = text_of(Some(base));
        let all = if let Some(via) = via {
            let saved = text_of(Some(&via));
            let with_saved = merge(&base, &saved, &theirs);
            base = saved;
            merge(&base, &mine, &with_saved)
        } else {
            merge(&base, &mine, &theirs)
        };
        // a text the user typed in stays theirs, whatever another puts beside that
        let own = mine != base || (values.edited.contains(name) && !field.is_theirs(values.now.get(name)));
        if let Some(owed) = &mut field.owed {
            owed.base.take_if(|known| *known != made_of || *known != value);
        }
        // the room has what the record had since
        let has_all = |record: &Json| !lacks(&value, record);
        field.untold.take_if(|_| field.record.as_ref().is_some_and(has_all));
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
        let (saves, read) = (self.saves(), self.read);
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
            // refused at the version it was made in: the server does not know that, and gets the text itself
            field.whole = refused && field.version.as_ref().map(|(known, _)| known) == at.as_ref();
            if !refused {
                self.too_long.remove(name);
            }
        }
        match version {
            Some(version) if field.kind != Kind::Long => field.version = Some((version, flying.value)),
            Some(version) => {
                let value = message.get("value").cloned().unwrap_or_else(|| flying.value.clone());
                // refused with the text there is: the change is made again in that, which lacks what the record had
                if refused && field.version.is_none() {
                    // made in the text of a screen that is older than the record by now. When that may be by the user's own save,
                    // what the draft lacks nobody took out: the change is sent again after the answer
                    if saves && lacks(&value, &flying.base) {
                        let newest = next.filter(|(one, _)| later(one, &version));
                        field.later = newest.or(Some((version, value)));
                        (field.base, field.refused) = (Some(flying.base), Some(flying.value));
                        return;
                    }
                    // one read again since says what that has
                    let is_past = flying.read == read;
                    field.tell = Some(if is_past { Tell::Next } else { Tell::Read });
                } else if refused {
                    field.tell = Some(Tell::Read);
                }
                let base = if refused { &flying.base } else { &flying.value };
                self.now_is(name, (base, None), (value, version), values, now);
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
            self.now_is(name, (&base.unwrap_or_default(), None), (value, version), values, now);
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
            out.extend(self.flush(values, false));
        }
        // a save of the user's own makes the record another
        let saves = self.saves();
        for (name, field) in self.fields.iter_mut().filter(|_| !saves) {
            let waits = field.due || field.tell == Some(Tell::Next);
            let tell = if waits { None } else { field.tell.take() };
            if let (Some(tell), Some(record)) = (tell, &field.record) {
                let own = tell == Tell::Own;
                out.push(if own {
                    own_record(name, record)
                } else {
                    a_record(name, record)
                });
            }
        }
        out
    }

    /// See what the user changed.
    pub fn notice(&mut self, values: &Values, now: Instant) {
        let changed = |(name, field): &(&String, &Field)| {
            let value = values.now.get(*name);
            let known = |one: &Option<Json>| one.is_some() && alike(one.as_ref(), value);
            // another's text waits for the answer to a change, which was not taken before (acked)
            let asks = field.waits() && field.refused.is_none();
            let is_new = asks || (!known(&field.base) && !known(&field.refused));
            value.is_some() && field.base.is_some() && !field.due && is_new
        };
        let names = self.fields.iter().filter(changed).map(|(name, _)| name.clone());
        for name in names.collect::<Vec<_>>() {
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
            // it is not known yet at which version that is
            let next = last && field.kind == Kind::Long && field.flying.is_some();
            let before = field.base.clone().unwrap_or_default();
            // the answer is to bring the others' text, whether there is something to send or not
            let asks = field.waits();
            let is_new = |value: &&Json| asks || !alike(Some(value), Some(&before));
            let Some(value) = values.now.get(name).filter(is_new) else {
                continue;
            };
            let mut message = json!({ "form": "set", "field": name });
            if field.kind == Kind::Long {
                // the next change when this one's place is known (acked)
                if field.flying.is_some() && !next {
                    continue;
                }
                let (old, new) = (text_of(Some(&before)), text_of(Some(value)));
                let mut edits = changes(&old, &new);
                if edits.is_empty() {
                    edits.push(Edit::nothing());
                }
                if edits.len() > MOST_PLACES {
                    edits = Edit::between(&units(&old), &units(&new)).into_iter().collect();
                }
                let put = |edit: Edit| json!([edit.at, edit.out, String::from_utf16_lossy(&edit.put)]);
                message["edit"] = edits.into_iter().map(put).collect();
                match &field.version {
                    Some((version, _)) if !field.whole && !next => message["base"] = Json::from(version.as_str()),
                    _ => message["from"] = Json::from(old),
                }
                if next {
                    message["next"] = Json::from(field.flying.as_ref().map(|flying| flying.no));
                }
            } else {
                message["value"] = value.clone();
            }
            self.no += 1;
            message["no"] = Json::from(self.no);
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
                read: self.read,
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
        out.extend(self.flush(values, false));
        out.push(json!({ "form": "saving" }));
        out
    }

    /// The save that was told of does not go: a field is not filled in right.
    pub fn not_sent(&mut self) -> Option<Json> {
        self.hurry = false;
        self.asks();
        self.joined
            .then(|| json!({ "form": "saved", "ok": false, "fields": {} }))
    }

    /// Whether a save of the user's own is on its way, or about to go.
    fn saves(&self) -> bool {
        self.hurry || self.sent.is_some()
    }

    /// That is over, so the server takes the screen for one of the record as it is again: what it refused meanwhile is sent.
    fn asks(&mut self) {
        for field in self.fields.values_mut().filter(|field| field.waits()) {
            field.refused = None;
        }
    }

    /// Whether the draft has all that the form shows, or is not to be waited for: the first answer to a join is.
    pub fn settled(&self) -> bool {
        if !self.joined {
            return self.join_at.is_none() || self.tries > 1;
        }
        self.fields.values().all(|field| field.flying.is_none() && !field.due)
    }

    /// The save goes, with these values. Out of the room, or without a connection, it is told to the others once the user is
    /// with them again ([`Self::enter`]).
    pub fn posted(&mut self, values: &Values) {
        self.hurry = false;
        let sent = self.fields.iter().filter_map(|(name, field)| {
            let owed = Owed {
                value: values.now.get(name)?.clone(),
                flying: field.flying.as_ref().map(|flying| flying.value.clone()),
                base: field.base.clone(),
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
                    base: None,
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
    pub fn saved(&mut self, ok: bool, values: &mut Values) -> Vec<Json> {
        self.hurry = false;
        let Some(sent) = self.sent.take() else {
            return Vec::new();
        };
        self.asks();
        let mut told = serde_json::Map::new();
        let mut owns = Vec::new();
        // of the short fields what was saved, and the version of the draft the user had seen
        let short = |name: &String| self.fields.get(name).is_some_and(|field| field.kind != Kind::Long);
        let of = sent.iter().filter(|(name, _)| ok && short(name));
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
            let set = self.fields.get_mut(&name).filter(|field| {
                field.due && field.kind != Kind::Long && field.flying.is_none() && now == Some(&owed.value)
            });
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
            // the draft that came as the user joined is to be shown in the answer to their change, which is still to be sent
            let came = field.waits();
            // with nothing else in the draft the others have what was saved, and what was typed since is new to them
            let nothing = !came && field.flying.is_none() && field.unsaved().is_none();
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
            let had = field.tell == Some(Tell::Read) && field.record.as_ref() == Some(&owed.value);
            field.record = Some(owed.value.clone());
            field.untold = None;
            if ahead && field.kind == Kind::Long {
                // with nothing in the draft that the user knows of, what another put there now is to get it, and so it is when
                // the record had it before, as the user came
                field.tell = (nothing || had).then_some(Tell::Read).or(came.then_some(Tell::Own));
                if field.tell.is_none() {
                    owns.push(own_record(&name, &owed.value));
                }
            }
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
        // after the versions that are saved, which may be of what the user had before
        out.extend(owns);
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

/// What the record has of a field.
fn a_record(name: &str, value: &Json) -> Json {
    json!({ "form": "record", "field": name, "value": value })
}

/// A longer text that the user saved, and what the draft has of it may be another: their next change is made in this.
fn own_record(name: &str, value: &Json) -> Json {
    json!({ "form": "record", "field": name, "value": value, "own": true })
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
            [json!({ "form": "set", "field": "name", "no": 1, "value": "Wall" })]
        );
        assert!(room.turn(&form, at(now, 900)).is_empty(), "once");

        // both did: theirs is put, the user is asked, and in the text both stand
        let mut room = joining(now);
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
        let mut room = joining(now);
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
        let mut room = joining(now);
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
            let mut room = joining(now);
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
        let mut room = joining(now);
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
        let saved = room.saved(true, &mut form).pop().unwrap();
        assert_eq!(
            saved,
            json!({ "form": "saved", "ok": true, "fields": { "name": "5-2", "note": "5-3" }, "of": { "name": ["5-2", "Hedge"] } }),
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
        let mut room = joining(now);
        let mut form = values("Fence", "One two");
        room.hear(&joined(json!({})), &mut form, now);
        form.now.insert("name".into(), json!("Wall"));
        assert_eq!(room.save(&form, now).len(), 2);
        assert!(!room.settled());
        room.posted(&form);
        assert_eq!(room.saved(true, &mut form).pop().unwrap()["fields"], json!({}));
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

    /// The record has a word that who made the draft did not know of. The form shows that draft when the room has put both
    /// together, so a save pressed meanwhile takes nothing out of the record.
    #[test]
    fn a_draft_that_lacks_what_was_saved_is_not_shown_before_the_room_has_both() {
        let now = Instant::now();
        let form_of = |text: &str| note(text, text);
        let join = |draft: Json| joined_to("1", draft);
        let answers = |mut room: Room, mut form: Values| {
            assert!(form.puts.is_empty(), "{:?}", form.puts);
            let sent = room.save(&form, now);
            assert!(!room.settled(), "the save waits");
            assert_eq!(sent[0]["edit"], json!([[0, 0, ""]]));
            assert_eq!(sent[0]["from"], "One two new");
            let ack = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "version": "5-1", "value": "One two new three" });
            room.hear(&ack, &mut form, now);
            assert_eq!(form.now["note"], "One two new three");
            assert!(room.settled() && room.is_theirs("note", form.now.get("note")));
        };
        // it is there as the user joins, or comes when they are in the room
        let (mut room, mut form) = (joining(now), form_of("One two new"));
        room.hear(&join(json!({ "note": ["One two three", "4-1"] })), &mut form, now);
        answers(room, form);
        let (mut room, mut form) = (joining(now), form_of("One two new"));
        room.hear(&join(json!({})), &mut form, now);
        let set = json!({ "form": "set", "field": "note", "value": "One two three", "version": "4-1", "by": "m2" });
        room.hear(&set, &mut form, now);
        answers(room, form);

        // one that has all of it is shown at once
        let (mut room, mut form) = (joining(now), form_of("One two new"));
        room.hear(&join(json!({ "note": ["One two new three", "4-1"] })), &mut form, now);
        assert_eq!(form.puts["note"], "One two new three");
        assert!(room.settled());

        // the screen is read again while the text waits: what the record has by then is not the user's own change
        let (mut room, mut form) = (joining(now), form_of("One two new"));
        room.hear(&join(json!({ "note": ["One two three", "4-1"] })), &mut form, now);
        let mut form = form_of("One two newer");
        room.reread(&mut form, now);
        let sent = room.save(&form, now);
        assert_eq!(sent[0]["edit"], json!([[0, 0, ""]]));
        assert_eq!(sent[0]["from"], "One two newer");

        // the others took theirs out again meanwhile, and the user's own is saved: that stays
        let mut room = joining(now);
        let mut form = note("mine", "");
        room.hear(&join(json!({ "note": ["theirs", "4-1"] })), &mut form, now);
        let set = json!({ "form": "set", "field": "note", "value": "", "version": "5-1", "by": "m2" });
        room.hear(&set, &mut form, now);
        let mut form = form_of("mine");
        room.reread(&mut form, now);
        assert_eq!(form.now["note"], "mine");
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
            room.posted(&form);
            room.hear(&message(kept), &mut form, now);
            room.posted_before(&posted, None);
            let said = room.saved(true, &mut form).pop().unwrap();
            assert_eq!(said["of"]["name"], json!([seen, "Wall"]), "{kept}");

            // the same for one who was in the room before, and knows its fields
            let mut room = joining(now);
            let mut form = values("Fence", "One two");
            room.hear(&joined(json!({ "name": ["Fence", "3-2"] })), &mut form, now);
            room.leave(&form, now);
            let mut form = values("Wall", "One two");
            room.posted(&form);
            room.join(now);
            room.joins(now);
            room.hear(&message(kept), &mut form, now);
            room.posted_before(&Values::default(), None);
            let said = room.saved(true, &mut form).pop().unwrap();
            let seen = if seen.is_empty() { "3-2" } else { seen };
            assert_eq!(said["of"]["name"], json!([seen, "Wall"]), "{kept}");

            // it came before the user joined: only a value they never saw is given back to the others
            let mut room = joining(now);
            let mut form = values("Fence", "One two");
            room.hear(&joined(json!({ "name": ["Fence", "3-2"] })), &mut form, now);
            room.leave(&form, now);
            let mut form = values("Wall", "One two");
            room.posted(&form);
            room.saved(true, &mut form);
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

    /// A longer text was saved again by one who was not in the room, whose text for it is the one saved before. The user's next
    /// change goes with the text it is made in, as the room would put one sent by its version in the other.
    #[test]
    fn a_text_saved_since_without_the_room_is_what_the_next_change_is_made_in() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = note("Replace the bearing.", "Replace the bearing.");
        let mut message = joined_to("1", json!({}));
        message["saved"] = json!(["note"]);
        message["kept"] = json!({ "note": ["The pump hums. Bring a ladder.", "5-2"] });
        room.hear(&message, &mut form, now);
        assert!(form.puts.is_empty(), "{:?}", form.puts);
        assert_eq!(form.saved, ["note"]);
        form.now
            .insert("note".into(), json!("Replace the bearing. Call first."));
        form.edited.insert("note".into());
        let sent = room.save(&form, now);
        assert_eq!(sent[0]["from"], "Replace the bearing.");
        assert_eq!(sent[0].get("base"), None);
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

    /// What the user saved, and nobody in the room knows of, stays when they come back with more: the text their save was made
    /// of is no text of the draft, which says nothing of what the others took out.
    #[test]
    fn what_was_saved_without_the_room_stays_as_the_user_types_on() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = note("One two", "One two");
        room.hear(&joined_to("1", json!({})), &mut form, now);
        room.lost(now);
        let mut form = note("One two new", "One two");
        room.posted(&form);
        room.saved(true, &mut form);
        let mut form = note("One two new, and more", "One two new");
        room.joins(now);
        // the others began on the text before that
        room.hear(
            &joined_to("1", json!({ "note": ["One two three", "4-1"] })),
            &mut form,
            now,
        );
        assert!(form.puts.is_empty(), "{:?}", form.puts);
        let sent = room.turn(&form, at(now, 250));
        assert_eq!(sent[0]["from"], "One two new");
        assert_eq!(sent[0]["edit"], json!([[11, 0, ", and more"]]));
    }

    /// The record was saved by another while the server was started again: that stays, and what the user typed goes in it.
    #[test]
    fn what_was_typed_for_a_draft_that_is_gone_goes_in_what_was_saved_since() {
        let now = Instant::now();
        let mut room = joining(now);
        room.hear(&joined_to("1", json!({})), &mut note("One two", "One two"), now);
        let mut form = note("One two mine", "One two");
        room.turn(&form, now);
        let sent = room.turn(&form, at(now, 250));
        let ack = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "version": "2-1" });
        // the draft that is gone had it, or not, and the room was told of the record or not, which it did not answer
        for (arrives, told) in [(false, false), (true, false), (true, true)] {
            let mut room = room.clone();
            if arrives {
                room.hear(&ack, &mut form, now);
            }
            let mut form = note("One two mine", "One big two");
            room.reread(&mut form, now);
            if told {
                assert_eq!(room.turn(&form, now)[0]["form"], "record");
                // the draft comes once more, still without it
                room.lost(now);
                room.joins(now);
                let same = joined_to("1", json!({ "note": ["One two mine", "2-1"] }));
                room.hear(&same, &mut form, now);
                assert_eq!(room.turn(&form, now)[0]["form"], "record");
            }
            room.lost(now);
            room.joins(now);
            room.hear(&joined_to("2", json!({})), &mut form, now);
            assert_eq!(form.now["note"], "One big two mine");
            let sent = room.turn(&form, at(now, 250));
            assert_eq!(sent[0]["from"], "One big two");
            assert_eq!(sent[0]["edit"], json!([[11, 0, " mine"]]));
        }

        // the answer brought it, and the user took it out: that is theirs
        room.hear(&ack, &mut form, now);
        let mut form = note("One two mine", "One big two");
        room.reread(&mut form, now);
        room.turn(&form, now);
        let set = json!({ "form": "set", "field": "note", "value": "One big two mine", "version": "3-1" });
        room.hear(&set, &mut form, now);
        let mut form = note("One two mine", "One big two");
        room.lost(now);
        room.joins(now);
        room.hear(&joined_to("2", json!({})), &mut form, now);
        assert_eq!(form.now["note"], "One two mine");
    }

    /// The draft has the text again that it had before the user saved: what another types in it then is theirs, though the user
    /// had saved the same words.
    #[test]
    fn what_another_types_in_a_text_that_is_back_stays() {
        let now = Instant::now();
        let mut room = joining(now);
        room.hear(&joined_to("1", json!({})), &mut note("One", "One"), now);
        let form = note("One two", "One");
        room.turn(&form, now);
        let no = room.turn(&form, at(now, 250))[0]["no"].clone();
        let mut form = note("One two three", "One");
        room.posted(&form);
        room.saved(true, &mut form);
        let mut form = note("One two three", "One two three");
        let ack = json!({ "form": "ack", "field": "note", "no": no, "version": "2-1", "value": "One two x" });
        room.hear(&ack, &mut form, now);
        let sent = room.turn(&form, at(now, 500));
        assert_eq!(sent[0]["base"], "2-1", "{sent:?}");
        let no = sent[0]["no"].clone();
        room.hear(
            &json!({ "form": "ack", "field": "note", "no": no, "version": "3-1" }),
            &mut form,
            now,
        );
        // both take theirs out, and the other types on
        for (value, version) in [("One two", "4-2"), ("One two three four", "5-2")] {
            let set = json!({ "form": "set", "field": "note", "value": value, "version": version });
            room.hear(&set, &mut form, now);
            assert_eq!(form.now["note"], value);
        }
        let sent = room.turn(&form, at(now, 900));
        assert!(!sent.iter().any(|one| one["form"] == "set"), "{sent:?}");
    }

    /// The versions of a draft that is gone are not those of the next, which may have the same.
    #[test]
    fn what_was_saved_of_a_draft_that_is_gone_says_nothing_of_the_next() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = note("One two", "One two");
        let draft = |text: &str| json!({ "note": [text, "5-1"] });
        room.hear(&joined_to("1", draft("One two three")), &mut form, now);
        room.posted(&form);
        room.saved(true, &mut form);
        let mut form = note("One two three", "One two three");
        room.lost(now);
        room.joins(now);
        room.hear(&joined_to("2", draft("One two three four")), &mut form, now);
        assert_eq!(form.now["note"], "One two three four");
    }

    /// The user's own save is on its way, and the server takes their screen for one older than the record: what the draft lacks
    /// of what they saved before nobody took out, and their change goes again after the answer.
    #[test]
    fn a_change_refused_while_the_user_saves_takes_nothing_out_that_was_saved() {
        let now = Instant::now();
        for (ok, old, waits) in [
            (true, false, false),
            (false, false, false),
            (true, false, true),
            (true, true, false),
        ] {
            let mut room = joining(now);
            let mut form = note("mine One two new", "One two new");
            if old {
                // the save was written before the user joined
                room.posted(&form);
            }
            let mut message = joined_to("1", json!({ "note": ["One two three", "4-1"] }));
            message["old"] = json!(old);
            room.hear(&message, &mut form, now);
            let sent = room.save(&form, now);
            assert_eq!(sent[0]["from"], "One two new");
            if !waits {
                room.posted(&form);
            }
            let refused = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "refused": true, "version": "5-1", "value": "One two three." });
            room.hear(&refused, &mut form, now);
            assert!(form.puts.is_empty(), "{:?}", form.puts);
            if waits {
                assert!(room.settled());
                room.posted(&form);
            }
            assert!(room.turn(&form, at(now, 250)).is_empty());
            assert!(room.turn(&form, at(now, 900)).is_empty(), "not before the answer");
            room.saved(ok, &mut form);
            let mut sent = room.turn(&form, at(now, 1000));
            assert!(
                sent.is_empty(),
                "the change goes before what is told of the record: {sent:?}"
            );
            sent = room.turn(&form, at(now, 1500));
            assert_eq!(sent[0]["from"], "One two new");
            assert_eq!(sent[0]["edit"], json!([[0, 0, "mine "]]));
            assert_eq!(sent.get(1).map(|own| own["own"] == true), ok.then_some(true));
            let ack = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "version": "6-1", "value": "mine One two new three." });
            room.hear(&ack, &mut form, now);
            assert_eq!(form.now["note"], "mine One two new three.");
        }
    }

    /// One that was read again before the refusal came has it already.
    #[test]
    fn what_a_screen_has_that_was_read_before_a_refusal_is_told() {
        let now = Instant::now();
        // the record has another text by then, or the one it had
        for (first, reread) in [("One two big", true), ("One two", true), ("One two", false)] {
            let mut room = joining(now);
            room.hear(&joined_to("1", json!({})), &mut note("One two", "One two"), now);
            let form = note("One two mine", "One two");
            room.notice(&form, now);
            let sent = room.turn(&form, at(now, 250));
            let mut form = note("One two mine", first);
            if reread {
                room.reread(&mut form, at(now, 260));
            } else {
                room.looked(&mut form);
            }
            // what was typed on by then goes before it
            form.now.insert("note".to_string(), json!("One two mine more"));
            room.notice(&form, at(now, 260));
            let refused = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "refused": true, "version": "5-2", "value": "x One two" });
            room.hear(&refused, &mut form, at(now, 270));
            assert_eq!(form.now["note"], "x One two mine more");
            let sent = room.turn(&form, at(now, 900));
            assert_eq!(sent.len(), 2, "{sent:?}");
            assert_eq!(sent[0]["base"], "5-2");
            assert_eq!(sent[1], a_record("note", &json!(first)));
        }
    }

    /// What an older screen has is told to the room when that was read again, not with the user's own save in between.
    #[test]
    fn what_a_screen_older_than_the_record_has_is_not_told() {
        let now = Instant::now();
        let mut room = joining(now);
        room.hear(&joined_to("1", json!({})), &mut note("One two", "One two"), now);
        let mut form = note("One", "One two");
        room.notice(&form, now);
        let sent = room.turn(&form, at(now, 250));
        let refused = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "refused": true, "version": "5-2", "value": "Another" });
        room.hear(&refused, &mut form, now);
        let told = |sent: &[Json]| sent.iter().filter(|one| one["form"] == "record").count();
        assert_eq!(told(&room.turn(&form, at(now, 250))), 0);
        room.reread(&mut form, now);
        assert_eq!(told(&room.save(&form, now)), 0);
        let no = room.no;
        room.hear(
            &json!({ "form": "ack", "field": "note", "no": no, "version": "6-2" }),
            &mut form,
            now,
        );
        assert_eq!(told(&room.turn(&form, at(now, 900))), 0, "the save is about to go");
        room.not_sent();
        assert_eq!(told(&room.turn(&form, at(now, 900))), 1);
    }

    /// What the user typed on in what they saved goes in the others' text as a change of that, not of what the draft had before.
    #[test]
    fn what_is_typed_after_a_save_is_a_change_of_what_was_saved() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = note("new one two three", "one two three");
        room.hear(
            &joined_to("1", json!({})),
            &mut note("one two three", "one two three"),
            now,
        );
        // the draft had none of it as the save went
        let before = json!({ "form": "set", "field": "note", "value": "one two three.", "version": "2-2" });
        room.hear(&before, &mut note("one two three", "one two three"), now);
        form.now.insert("note".into(), json!("new one two three."));
        room.posted(&form);
        room.saved(true, &mut form);
        let mut form = note("new three.", "new one two three.");
        let set = json!({ "form": "set", "field": "note", "value": "one two more three.", "version": "3-2" });
        room.hear(&set, &mut form, now);
        assert_eq!(form.now["note"], "new more three.");

        // nor when the next change did not arrive
        let mut room = joining(now);
        let mut form = note("One", "One");
        room.hear(&joined_to("1", json!({ "note": ["One two", "2-1"] })), &mut form, now);
        let mut form = note("new One two", "One");
        room.posted(&form);
        room.saved(true, &mut form);
        let mut form = note("new two", "new One two");
        room.turn(&form, now);
        assert!(room.turn(&form, at(now, 250)).iter().any(|one| one["form"] == "set"));
        room.lost(now);
        room.joins(now);
        room.hear(
            &joined_to("1", json!({ "note": ["One more two", "5-2"] })),
            &mut form,
            now,
        );
        assert_eq!(form.now["note"], "new more two");
    }

    /// The draft has the text again that it had as the user saved: what the others put in it, and took out since, is not the
    /// user's, and what the user took out of what they saved is told to the others.
    #[test]
    fn after_a_save_only_what_the_user_typed_since_is_theirs() {
        let now = Instant::now();
        let mut room = joining(now);
        let form = note("One", "One");
        room.posted(&form);
        room.hear(&joined_to("1", json!({})), &mut form.clone(), now);
        room.posted_before(&form, None);
        let set = json!({ "form": "set", "field": "note", "value": "One two", "version": "6-2" });
        room.hear(&set, &mut form.clone(), now);
        let mut form = note("One two mine", "One");
        room.saved(true, &mut form);
        room.lost(now);
        room.joins(now);
        room.hear(&joined_to("1", json!({ "note": ["One", "7-2"] })), &mut form, now);
        assert_eq!(form.now["note"], "One mine");

        let mut room = joining(now);
        let mut form = note("One two", "One");
        room.hear(&joined_to("1", json!({})), &mut form, now);
        let sent = room.turn(&form, at(now, 250));
        let ack = json!({ "form": "ack", "field": "note", "no": sent[0]["no"], "version": "2-1" });
        room.hear(&ack, &mut form, now);
        let mut form = note("One two three", "One");
        room.posted(&form);
        room.saved(true, &mut form);
        room.lost(now);
        room.joins(now);
        let mut form = note("One two", "One two three");
        room.hear(&joined_to("1", json!({ "note": ["One two", "2-1"] })), &mut form, now);
        let sent = room.turn(&form, at(now, 250));
        let sent = sent.iter().find(|one| one["form"] == "set").unwrap();
        assert_eq!(
            (&sent["from"], &sent["edit"]),
            (&json!("One two three"), &json!([[7, 6, ""]]))
        );
    }

    /// Another's value that they took back since is not sent as the user's, though the draft has what the user saved by then.
    #[test]
    fn anothers_value_is_not_sent_for_one_the_user_saved() {
        let now = Instant::now();
        let mut room = joining(now);
        let mut form = values("Fence", "One two");
        let posted = form.clone();
        room.posted(&form);
        room.hear(&joined_to("1", json!({})), &mut form, now);
        room.posted_before(&posted, None);
        let set = json!({ "form": "set", "field": "name", "value": "Gate", "version": "6-2" });
        room.hear(&set, &mut form, now);
        room.saved(true, &mut form);
        assert_eq!(form.now["name"], "Gate");
        room.lost(now);
        room.joins(now);
        form.edited.insert("name".to_string());
        room.hear(&joined_to("1", json!({ "name": ["Fence", "7-2"] })), &mut form, now);
        assert_eq!(form.now["name"], "Fence");
        let sent = room.turn(&form, at(now, 250));
        assert!(!sent.iter().any(|one| one["form"] == "set"), "{sent:?}");
    }

    #[test]
    fn leaving_keeps_what_the_form_shows_and_a_full_room_is_not_tried_again() {
        let now = Instant::now();
        let mut room = joining(now);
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
