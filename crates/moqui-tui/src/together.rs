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
}

impl Kind {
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
            Kind::Instant => {
                let shown = shown.trim();
                if shown.is_empty() {
                    return Some(Json::Null);
                }
                let (format, zone) = (self.format.as_deref()?, self.locale.zone.clone()?);
                let at = jiff::civil::DateTime::strptime(format, shown).ok()?;
                if at.strftime(format).to_string() != shown {
                    return None;
                }
                let at = zone.to_ambiguous_timestamp(at).compatible().ok()?;
                Some(Json::from(at.as_millisecond()))
            }
        }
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
            Kind::Text | Kind::Long | Kind::Plain | Kind::Choice => text(sent),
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
    /// The fields the user typed in.
    pub typed: BTreeSet<String>,
    /// The others' values, to be put in the form.
    pub puts: BTreeMap<String, Json>,
    /// The fields both typed another value in, with the user's: theirs is put, and the user is asked.
    pub asks: Vec<(String, Json)>,
    /// The fields whose value is what is saved now.
    pub saved: Vec<String>,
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
    base: Json,
}

/// The place of one form in the room of those who fill it in.
#[derive(Clone, Debug, Default)]
pub struct Room {
    joined: bool,
    /// The fields the server lets this user share, by its word.
    fields: BTreeMap<String, Kind>,
    /// What the others know of each field.
    known: BTreeMap<String, Json>,
    versions: BTreeMap<String, (String, Json)>,
    flying: BTreeMap<String, Flying>,
    /// Another's text that came while a change of the user's was on its way.
    later: BTreeMap<String, (String, Json)>,
    dirty: BTreeSet<String>,
    /// The values another put there, while they are what the form shows.
    theirs: BTreeMap<String, Json>,
    /// What the texts were when the user left, for one who comes back to them.
    left: BTreeMap<String, Json>,
    /// Who is in the room, by their marks, and the field each is in.
    peers: Vec<(String, String)>,
    /// Who fills it in together, while this user does not.
    offers: Vec<String>,
    saving: Option<(String, Instant)>,
    saved_at: Option<Instant>,
    /// What was sent with the save that is on its way.
    sent: Option<BTreeMap<String, Json>>,
    no: u64,
    tries: usize,
    join_at: Option<Instant>,
    send_at: Option<Instant>,
    focus: String,
}

impl Room {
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

    fn kind(&self, name: &str) -> Option<Kind> {
        self.fields.get(name).copied()
    }

    /// The fields that are shared, and how their values are written.
    pub fn kinds(&self) -> &BTreeMap<String, Kind> {
        &self.fields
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

    /// Whether the value a field shows is one that another put there.
    pub fn is_theirs(&self, name: &str) -> bool {
        self.joined && self.theirs.contains_key(name)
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
        Some(json!({ "form": "join" }))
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

    /// The form is made anew with the values of a screen gone to: what it showed before says nothing of what it shows.
    pub fn remade(&mut self, at: Instant) {
        self.lost(at);
        *self = Self {
            offers: std::mem::take(&mut self.offers),
            sent: self.sent.take(),
            no: self.no,
            join_at: self.join_at,
            ..Self::default()
        };
    }

    /// Leave: what the others typed stays in the form, as the user's own from now on.
    pub fn leave(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        let mut out = Vec::new();
        if self.joined {
            self.notice(values, now);
            out = self.flush(values);
            out.push(json!({ "form": "leave" }));
        }
        let left = if self.joined {
            std::mem::take(&mut self.known)
        } else {
            std::mem::take(&mut self.left)
        };
        *self = Self {
            left,
            offers: std::mem::take(&mut self.offers),
            no: self.no,
            ..Self::default()
        };
        out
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
                self.dirty.insert(field);
                self.send_at = Some(now + Duration::from_secs(5));
            }
            _ => {}
        }
        true
    }

    /// The draft is here: what the others typed goes in, what only the user typed goes out, and a field both typed
    /// another value in is asked about.
    fn enter(&mut self, message: &Json, values: &mut Values, now: Instant) {
        let before = std::mem::take(&mut self.known);
        let flew = std::mem::take(&mut self.flying);
        let left = std::mem::take(&mut self.left);
        let had = message.get("had").and_then(Json::as_u64);
        *self = Self {
            joined: true,
            fields: Self::kinds_of(message).unwrap_or_default(),
            peers: peers_of(message),
            saving: message
                .get("saving")
                .and_then(Json::as_str)
                .map(|by| (by.to_string(), now + SAVING)),
            no: self.no,
            sent: self.sent.take(),
            ..Self::default()
        };
        let given = |name: &str| {
            let pair = message.get("values")?.get(name)?;
            Some((pair.get(0)?.clone(), text_of(pair.get(1))))
        };
        for (name, kind) in self.fields.clone() {
            let mine = values.now.get(&name).cloned();
            let draft = given(&name);
            if kind == Kind::Long {
                let began = Json::from(text_of(values.first.get(&name)));
                self.known.insert(name.clone(), began.clone());
                let Some((theirs, version)) = draft else {
                    if mine.as_ref() != Some(&began) {
                        self.typed(&name, now);
                    }
                    continue;
                };
                // a change on its way when the connection was lost is in the text there, or not
                let base = match (flew.get(&name), before.get(&name)) {
                    (Some(flying), _) if had.is_some_and(|had| had >= flying.no) => flying.value.clone(),
                    (Some(flying), _) => flying.base.clone(),
                    (None, Some(before)) => before.clone(),
                    (None, None) => left.get(&name).cloned().unwrap_or(began),
                };
                self.now_is(&name, &base, theirs, version, values, now);
                continue;
            }
            let typed = values.typed.contains(&name);
            let as_before = |value: Option<&Json>| before.get(&name).is_some_and(|before| alike(Some(before), value));
            let changed = typed && !as_before(mine.as_ref());
            let Some((theirs, version)) = draft else {
                self.known.insert(name.clone(), mine.clone().unwrap_or_default());
                if typed && mine.is_some() {
                    self.known.insert(name.clone(), Json::Null);
                    self.typed(&name, now);
                }
                continue;
            };
            let only_mine = changed && as_before(Some(&theirs));
            self.versions.insert(name.clone(), (version, theirs.clone()));
            self.known.insert(name.clone(), theirs.clone());
            if alike(mine.as_ref(), Some(&theirs)) {
                continue;
            }
            if only_mine {
                self.typed(&name, now);
                continue;
            }
            self.put(&name, &theirs, values);
            if changed {
                values.asks.push((name, mine.unwrap_or_default()));
            }
        }
    }

    /// Another set a field.
    fn take(&mut self, name: &str, value: Option<&Json>, version: String, values: &mut Values, now: Instant) {
        let Some(kind) = self.kind(name) else {
            return;
        };
        let value = value.cloned().unwrap_or_default();
        if kind == Kind::Long {
            // the answer to the change on its way comes first: it says where that went
            if self.flying.contains_key(name) {
                self.later.insert(name.to_string(), (version, value));
            } else {
                let base = self.known.get(name).cloned().unwrap_or_default();
                self.now_is(name, &base, value, version, values, now);
            }
            return;
        }
        // the user's own value is on its way: it is the later one
        if self.flying.contains_key(name) || self.dirty.contains(name) {
            return;
        }
        self.versions.insert(name.to_string(), (version, value.clone()));
        self.known.insert(name.to_string(), value.clone());
        if !alike(values.now.get(name), Some(&value)) {
            self.put(name, &value, values);
        }
    }

    /// The text of all is this now, of which the user's is made of `base`: theirs goes in around what the user typed since.
    fn now_is(&mut self, name: &str, base: &Json, value: Json, version: String, values: &mut Values, now: Instant) {
        let mine = values.text(name);
        let theirs = text_of(Some(&value));
        let all = merge(&text_of(Some(base)), &mine, &theirs);
        self.known.insert(name.to_string(), value.clone());
        self.versions.insert(name.to_string(), (version, value));
        if all != mine {
            self.put(name, &Json::from(all.as_str()), values);
        }
        if all != theirs {
            self.typed(name, now);
        }
    }

    fn put(&mut self, name: &str, value: &Json, values: &mut Values) {
        self.theirs.insert(name.to_string(), value.clone());
        values.put(name, value);
    }

    fn acked(&mut self, name: &str, message: &Json, values: &mut Values, now: Instant) {
        let no = message.get("no").and_then(Json::as_u64);
        if self.flying.get(name).is_none_or(|flying| Some(flying.no) != no) {
            return;
        }
        let Some(flying) = self.flying.remove(name) else {
            return;
        };
        let refused = message.get("refused").and_then(Json::as_bool).unwrap_or(false);
        let version = message.get("version").and_then(Json::as_str).map(str::to_string);
        if self.kind(name) != Some(Kind::Long) {
            if let Some(version) = version.filter(|_| !refused) {
                self.versions.insert(name.to_string(), (version, flying.value));
            }
            return;
        }
        let next = self.later.remove(name);
        // refused with the text there is: the change is made again in that. Without: it is too long, and stays here.
        if let Some(version) = &version {
            let base = if refused { &flying.base } else { &flying.value };
            let value = message.get("value").cloned().unwrap_or_else(|| flying.value.clone());
            self.now_is(name, base, value, version.clone(), values, now);
        }
        if let Some((at, value)) = next {
            if version.is_none_or(|version| later(&at, &version)) {
                let base = self.known.get(name).cloned().unwrap_or_default();
                self.now_is(name, &base, value, at, values, now);
            }
        }
    }

    // ---- what the user types ----

    fn typed(&mut self, name: &str, now: Instant) {
        self.dirty.insert(name.to_string());
        // a very long text goes to the others whole, so less often
        let size = self.known.get(name).and_then(Json::as_str).map_or(0, str::len);
        let wait = if self.kind(name) == Some(Kind::Long) {
            TYPED + Duration::from_millis(u64::try_from(size / 32).unwrap_or(0))
        } else {
            TYPED
        };
        self.send_at.get_or_insert(now + wait);
    }

    /// What the form shows now: what the user changed goes out soon, and what is due by now is answered.
    pub fn turn(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        if !self.joined {
            return Vec::new();
        }
        self.notice(values, now);
        if self.send_at.is_some_and(|at| at <= now) {
            self.flush(values)
        } else {
            Vec::new()
        }
    }

    /// See what the user changed.
    fn notice(&mut self, values: &Values, now: Instant) {
        for name in self.fields.keys().cloned().collect::<Vec<_>>() {
            let value = values.now.get(&name);
            if self.theirs.get(&name).is_some_and(|put| !alike(Some(put), value)) {
                self.theirs.remove(&name);
            }
            if value.is_some() && !alike(value, self.known.get(&name)) && !self.dirty.contains(&name) {
                self.typed(&name, now);
            }
        }
    }

    fn flush(&mut self, values: &Values) -> Vec<Json> {
        self.send_at = None;
        let mut out = Vec::new();
        for name in std::mem::take(&mut self.dirty) {
            let before = self.known.get(&name).cloned().unwrap_or_default();
            let Some(value) = values.now.get(&name).filter(|value| !alike(Some(value), Some(&before))) else {
                continue;
            };
            let mut message = json!({ "form": "set", "field": name });
            if self.kind(&name) == Some(Kind::Long) {
                // the next change when this one's place is known (acked)
                if self.flying.contains_key(&name) {
                    continue;
                }
                let (old, new) = (text_of(Some(&before)), text_of(Some(value)));
                let put = |edit: Edit| json!([edit.at, edit.out, String::from_utf16_lossy(&edit.put)]);
                message["edit"] = changes(&old, &new).into_iter().map(put).collect();
                match self.versions.get(&name) {
                    Some((version, _)) => message["base"] = Json::from(version.as_str()),
                    None => message["from"] = Json::from(old),
                }
            } else {
                message["value"] = value.clone();
            }
            self.no += 1;
            message["no"] = Json::from(self.no);
            self.known.insert(name.clone(), value.clone());
            let flying = Flying {
                no: self.no,
                value: value.clone(),
                base: before,
            };
            self.flying.insert(name, flying);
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

    /// The form is saved now, with these values.
    pub fn save(&mut self, values: &Values, now: Instant) -> Vec<Json> {
        if !self.joined {
            return Vec::new();
        }
        // what was typed just before it is of it
        self.notice(values, now);
        let mut out = self.flush(values);
        let shared = values.now.iter().filter(|(name, _)| self.fields.contains_key(*name));
        self.sent = Some(shared.map(|(name, value)| (name.clone(), value.clone())).collect());
        out.push(json!({ "form": "saving" }));
        out
    }

    /// The answer to that save came. The fields whose value is still what was sent stand on it; one typed in since keeps
    /// its text, not saved yet.
    pub fn saved(&mut self, ok: bool, values: &mut Values) -> Option<Json> {
        let sent = self.sent.take()?;
        let mut fields = serde_json::Map::new();
        for (name, value) in sent.iter().filter(|_| ok) {
            if alike(values.now.get(name), Some(value)) {
                values.saved.push(name.clone());
            }
            // a value set by another since the form was sent is not saved
            if let Some((version, _)) = self.versions.get(name).filter(|(_, at)| alike(Some(at), Some(value))) {
                fields.insert(name.clone(), Json::from(version.as_str()));
            }
        }
        self.joined
            .then(|| json!({ "form": "saved", "ok": ok, "fields": fields }))
    }

    /// Another's save is over: what it saved is what the form stands on.
    fn saved_by(&mut self, message: &Json, values: &mut Values, now: Instant) {
        self.saving = None;
        if !message.get("ok").and_then(Json::as_bool).unwrap_or(false) {
            return;
        }
        for (name, version) in message.get("fields").and_then(Json::as_object).into_iter().flatten() {
            let Some((at, value)) = self.versions.get(name) else {
                continue;
            };
            let same = !later(at, version.as_str().unwrap_or_default());
            if same && alike(values.now.get(name), Some(value)) {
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
            format: Some("%Y-%m-%d %H:%M".to_string()),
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
        ] {
            let written = written(kind);
            assert_eq!(written.out(shown), Some(sent.clone()), "{kind:?}");
            assert_eq!(written.shown(&sent).as_deref(), Some(shown), "{kind:?}");
        }
        assert_eq!(written(Kind::Number).out("1.234,5"), Some(json!("1234.5")));
        // not finished, or not of the kind
        for (kind, shown) in [(Kind::Instant, "2026-01-0"), (Kind::Plain, "1-"), (Kind::Number, "12a")] {
            assert_eq!(written(kind).out(shown), None, "{kind:?}");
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
            typed: if name == "Fence" {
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
        assert_eq!(room.joins(now), Some(json!({ "form": "join" })));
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
        assert_eq!(form.asks, [("name".to_string(), json!("Wall"))]);
        assert_eq!(form.puts["name"], "Hedge");
        assert_eq!(form.puts["note"], "One big two three");
        assert!(room.is_theirs("name"));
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
            json!({ "form": "saved", "ok": true, "fields": { "note": "5-3" } })
        );
        assert!(form.saved.is_empty());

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

    #[test]
    fn leaving_keeps_what_the_form_shows_and_a_full_room_is_not_tried_again() {
        let now = Instant::now();
        let mut room = Room::default();
        let mut form = values("Fence", "One two");
        room.hear(&joined(json!({ "name": ["Hedge", "5-2"] })), &mut form, now);
        assert_eq!(room.leave(&form, now), [json!({ "form": "leave" })]);
        assert!(!room.is_joined() && !room.is_theirs("name") && room.due().is_none());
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
