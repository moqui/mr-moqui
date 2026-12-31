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
//! What a link and a session say to each other of a screen that is watched for changes (Entity Watch,
//! docs/logic/Entity-Watch.md, "The terminal"): the tab a request is of, what the server says of its answer, and what an
//! answer shows, to compare it with the one before. The session's side is `session/watch.rs`.

use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

use regex::Regex;

/// What a request of a watched session says of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabAsk {
    /// The `X-Moqui-Tab` header: `<tab>;<member>;<scope>;<load>`, the last two empty for a request that loads no part.
    pub header: String,
    /// The request only looks whether a part changed ([`crate::ScreenLink::call_at`] answers [`crate::Reply::Looked`]).
    pub check: bool,
    /// A look at a body whose text others write ([`crate::model::Node::Markdown`]), which is to be shown as it is now: the
    /// answer is the body ([`crate::Reply::Fragment`]), marked as one that is loaded.
    pub live: bool,
}

/// Whether the user can see the session: a kept one of a browser terminal goes on while its page is out of view, or closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Window {
    /// It is on a screen, as far as anyone knows.
    #[default]
    Shown,
    /// The page it is in is out of view.
    Hidden,
    /// It is in no page.
    Gone,
}

/// What the server says of an answer (`X-Moqui-Watch`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    /// Nothing: what was read is not watched.
    #[default]
    None,
    /// The records read are watched.
    Watched,
    /// They are, and the screen shows something given once: to ask again would not show it.
    Once,
    /// It cannot be looked at quietly: it writes as it is made.
    Refused,
}

impl Mark {
    /// The mark a header's value is.
    pub fn of(header: Option<&str>) -> Self {
        match header {
            Some("1") => Self::Watched,
            Some("once") => Self::Once,
            Some("refused") => Self::Refused,
            _ => Self::None,
        }
    }
}

/// An answer's mark, and what it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Watched {
    pub mark: Mark,
    pub look: Option<Look>,
}

/// What a screen's document shows, as hashes: without what the user does not see (hidden fields, the request's parameters,
/// the messages), without what is another each time it is made (how long ago something was, keys made for a save), and with
/// its times of day apart, as one may be the time it was made at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    all: Shown,
    /// Without the forms of one record.
    beside_forms: Shown,
    /// So, with one number as good as another.
    beside_numbers: u64,
    /// The minute of the hour it was made in.
    made: u8,
}

/// The hashes of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    rest: u64,
    /// Each time of day in it: the hash of its text, and its minute.
    times: Box<[(u64, u8)]>,
}

impl Shown {
    /// Of `text`, with `ago` the words of a time ago in another language.
    fn of(text: &str, ago: Option<&Regex>) -> Self {
        let shown = LOOSE.replace_all(text, "~");
        let shown = match ago {
            Some(words) => Cow::Owned(words.replace_all(&shown, "~").into_owned()),
            None => shown,
        };
        let mut times = Vec::new();
        let rest = CLOCK.replace_all(&shown, |found: &regex::Captures<'_>| {
            times.push((hash_of(&found[0]), found[1].parse().unwrap_or(0)));
            "~"
        });
        Self {
            rest: hash_of(rest.as_ref()),
            times: times.into_boxed_slice(),
        }
    }

    fn alike(&self, made: u8, other: &Self, other_made: u8) -> bool {
        let near = |minute: u8, made: u8| matches!(minute.abs_diff(made) % 30, 0 | 1 | 29);
        self.rest == other.rest
            && self.times.len() == other.times.len()
            && self
                .times
                .iter()
                .zip(&other.times)
                .all(|(one, two)| one.0 == two.0 || (near(one.1, made) && near(two.1, other_made)))
    }
}

/// Object keys whose values the user does not see, or that say where the document came from.
const UNSEEN: [&str; 6] = [
    "hidden",
    "messages",
    "parameters",
    "focus",
    "operationKey",
    "moquiSessionToken",
];

/// "3 min ago", and the instants and keys in a url made anew: those of one save (`operationKey`, `createFormKey`), whatever the
/// parameter with one is called. The words in another language come with the document ([`ago_words`]).
static LOOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b\d+\s*(?:s|min|h|d|seconds?|minutes?|hours?|days?) ago\b|\bjust now\b|\b(?:\w*operationKey|moquiSessionToken)=[^&\s\x22\\]*|[?&]\w*key=[\w%-]{20,}|\b\w*Date=\d{12,14}",
    )
    .expect("a fixed pattern")
});

/// A time of day, in an ISO text and in a url too.
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:%20|T|\b)\d{1,2}(?::|%3A)([0-5]\d)(?:(?::|%3A)[0-5]\d(?:[.,]\d+)?)?(?:\s*[AP]M\b)?")
        .expect("a fixed pattern")
});

/// A number, with the marks in it.
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:[.,]\d+)*").expect("a fixed pattern"));

impl Look {
    /// What the document `text` (a `tui` answer) shows, made now; none for one that is no JSON.
    pub fn of(text: &str) -> Option<Self> {
        let minute = jiff::Timestamp::now().as_second().div_euclid(60).rem_euclid(60);
        Self::made_at(text, u8::try_from(minute).unwrap_or(0))
    }

    fn made_at(text: &str, made: u8) -> Option<Self> {
        let mut value: serde_json::Value = serde_json::from_str(text).ok()?;
        let ago = value.as_object_mut().and_then(|document| document.remove("ago"));
        leave_unseen(&mut value);
        let ago = ago.as_ref().and_then(ago_words);
        let all = Shown::of(&value.to_string(), ago.as_ref());
        leave_forms(&mut value);
        let beside = value.to_string();
        Some(Self {
            all,
            beside_forms: Shown::of(&beside, ago.as_ref()),
            beside_numbers: hash_of(NUMBER.replace_all(&beside, "~").as_ref()),
            made,
        })
    }

    /// Whether `self` and `other` show the same but for the time each was made at ("as of 7:04"). By the minutes alone, as
    /// the server's clock and the user's may be hours, or half an hour, apart.
    pub fn alike(&self, other: &Self) -> bool {
        self.all.alike(self.made, &other.all, other.made)
    }

    /// So of all that is in no form of one record: lists of any kind, and the numbers and texts beside them. The records of
    /// a form are watched whoever read them, so what is another in one is told by itself.
    pub fn alike_beside_forms(&self, other: &Self) -> bool {
        self.beside_forms.alike(self.made, &other.beside_forms, other.made)
    }

    /// So, whatever the numbers in it are: the hours of a clock that runs are others each time, and a row more is not.
    pub fn alike_beside_numbers(&self, other: &Self) -> bool {
        self.beside_numbers == other.beside_numbers
    }
}

/// How long ago something was in the user's language, by the words the document says it in: "5 min atrás", "刚刚".
fn ago_words(words: &serde_json::Value) -> Option<Regex> {
    let words = words.as_array()?.iter().filter_map(serde_json::Value::as_str);
    let mut words: Vec<String> = words.filter(|word| !word.is_empty()).map(regex::escape).collect();
    // the longest first, as one may begin as another does
    words.sort_by_key(|word| std::cmp::Reverse(word.len()));
    words.truncate(40);
    if words.is_empty() {
        return None;
    }
    Regex::new(&format!(r"(?i)(?:\d+\s*)?(?:{})", words.join("|"))).ok()
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Take out of `value` the forms of one record. The one for a new row of a list is a part of that.
fn leave_forms(value: &mut serde_json::Value) {
    let text =
        |value: &serde_json::Value, name: &str| value.get(name).and_then(serde_json::Value::as_str).map(str::to_string);
    match value {
        serde_json::Value::Object(map) => map.values_mut().for_each(leave_forms),
        serde_json::Value::Array(list) => {
            list.retain(|one| text(one, "t").as_deref() != Some("form") || text(one, "kind").as_deref() == Some("row"));
            list.iter_mut().for_each(leave_forms);
        }
        _ => {}
    }
}

/// Take out of `value` what the user does not see.
fn leave_unseen(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            // the view of a list the user chose last, which this list need not show
            if let Some(views) = map.get_mut("views").and_then(serde_json::Value::as_object_mut) {
                views.remove("chosen");
            }
            // a text that is saved into what others made of it is not another for the user because of them
            if map.get("merge").and_then(serde_json::Value::as_bool) == Some(true) {
                map.remove("value");
            }
            map.retain(|key, value| {
                !UNSEEN.contains(&key.as_str())
                    && value.get("kind").and_then(serde_json::Value::as_str) != Some("hidden")
            });
            map.values_mut().for_each(leave_unseen);
        }
        serde_json::Value::Array(list) => {
            list.retain(|value| {
                let widget = value.get("w").unwrap_or(value);
                widget.get("kind").and_then(serde_json::Value::as_str) != Some("hidden")
            });
            list.iter_mut().for_each(leave_unseen);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(text: &str, made: u8) -> Look {
        Look::made_at(text, made).expect("a document")
    }

    /// What the user sees counts, and nothing else does.
    #[test]
    fn a_look_is_what_the_user_sees() {
        let one = look(
            r#"{"v":1,"parameters":{"a":"1"},"messages":{"info":["Saved"]},"c":[
                {"t":"form","id":"f","hidden":[{"name":"stamp","value":"1"}],"c":[
                    {"t":"field","id":"f.name","w":{"kind":"textLine","value":"Fence"}},
                    {"t":"field","id":"f.stamp","w":{"kind":"hidden","value":"1"}}]},
                {"t":"text","text":"changed 2 min ago"}]}"#,
            4,
        );
        let hidden = look(
            r#"{"v":1,"parameters":{},"messages":{},"c":[
                {"t":"form","id":"f","hidden":[{"name":"stamp","value":"2"}],"c":[
                    {"t":"field","id":"f.name","w":{"kind":"textLine","value":"Fence"}},
                    {"t":"field","id":"f.stamp","w":{"kind":"hidden","value":"2"}}]},
                {"t":"text","text":"changed 14 min ago"}]}"#,
            40,
        );
        assert!(one.alike(&hidden));
        let named = look(
            r#"{"v":1,"c":[
                {"t":"form","id":"f","c":[{"t":"field","id":"f.name","w":{"kind":"textLine","value":"Wall"}}]},
                {"t":"text","text":"changed 2 min ago"}]}"#,
            4,
        );
        assert!(!one.alike(&named));
        assert!(Look::of("no document").is_none());
    }

    /// What a look by the clock goes by: a row that came or a number beside a list, and not a field of a record's form.
    #[test]
    fn a_form_is_beside_what_the_clock_looks_for() {
        let screen = |row: &str, field: &str, add: &str| {
            look(
                &format!(
                    r#"{{"c":[{{"t":"box","c":[{{"t":"list","rows":[["{row}"]]}},
                    {{"t":"form","id":"L_first","kind":"row","c":[{{"t":"text","text":"{add}"}}]}},
                    {{"t":"form","id":"F","kind":"single","c":[{{"t":"text","text":"{field}"}}]}}]}}]}}"#
                ),
                4,
            )
        };
        let one = screen("a", "b", "c");
        for (other, alike) in [
            (screen("a", "x", "c"), true),
            (screen("x", "b", "c"), false),
            (screen("a", "b", "x"), false),
        ] {
            assert!(!one.alike(&other));
            assert_eq!(one.alike_beside_forms(&other), alike);
        }
    }

    /// The hours of a clock that runs are another number and no more; a row that came is more, with whatever numbers.
    #[test]
    fn a_number_is_no_row() {
        let rows = |rows: &str| look(&format!(r#"{{"c":[{{"t":"list","rows":[{rows}]}}]}}"#), 4);
        let one = rows(r#"["Fence","1.53"]"#);
        assert!(!one.alike_beside_forms(&rows(r#"["Fence","1,001.6"]"#)));
        assert!(one.alike_beside_numbers(&rows(r#"["Fence","1,001.6"]"#)));
        assert!(!one.alike_beside_numbers(&rows(r#"["Fence","1.53"],["Wall","2"]"#)));
        assert!(!one.alike_beside_numbers(&rows(r#"["Wall","1.53"]"#)));
    }

    /// The key of a save, and the present time in a link, are others each time a screen is made. What stands beside them counts.
    #[test]
    fn the_key_of_a_save_is_no_change() {
        let sourcing = |key: &str, now: u64, text: &str| {
            look(
                &format!(
                    r#"{{"c":[{{"t":"link","id":"l","text":"Convert","url":"/convert?requestIds=R1&operationKey=sourcing-{key}","method":"post"}},{{"t":"text","text":"{text}"}},
                    {{"t":"link","id":"m","text":"New","url":"/new?createFormKey={key}&thruDate={now}&a={text}"}},
                    {{"t":"list","rows":[{{"key":"R1","hidden":[{{"name":"operationKey","value":"{key}"}}],"cells":[{{"kind":"dropDown","optionsParameters":{{"operationKey":"{key}"}}}}]}}]}}]}}"#
                ),
                4,
            )
        };
        let one = sourcing("aB3_dE6-hI9jK2mN5pQ8", 1_798_679_788_610, "Fence");
        assert!(one.alike_beside_forms(&sourcing("zY8xW5-vU2tS9rQ6_oN3", 1_798_679_788_755, "Fence")));
        assert!(!one.alike_beside_forms(&sourcing("aB3_dE6-hI9jK2mN5pQ8", 1_798_679_788_610, "Wall")));
        let short = |key: &str, text: &str| {
            look(
                &format!(r#"{{"c":[{{"url":"/a?operationKey={key}"}},{{"text":"{text}"}}]}}"#),
                4,
            )
        };
        assert!(short("k1", "Fence").alike(&short("k2", "Fence")));
        assert!(!short("k1", "Fence").alike(&short("k1", "Wall")), "right after the key");
    }

    /// The time a screen was made at is another each time; a time in it that is no such one is not.
    #[test]
    fn the_time_it_was_made_at_is_no_change() {
        let at = |time: &str, made: u8| look(&format!(r#"{{"c":[{{"t":"text","text":"As of {time}"}}]}}"#), made);
        assert!(at("7:04 AM", 4).alike(&at("7:19 AM", 19)));
        // half an hour from the server's clock
        assert!(at("12:34", 4).alike(&at("12:49", 19)));
        assert!(at("2026-12-24T07:04:31.225Z", 4).alike(&at("2026-12-24T07:05:02.001Z", 5)));
        assert!(!at("9:20 AM", 4).alike(&at("9:45 AM", 19)));
        assert!(at("9:20 AM", 4).alike(&at("9:20 AM", 19)));
    }
}
