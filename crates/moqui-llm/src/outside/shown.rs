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
//! What a model writes for a person from outside, as it may be shown: no address, no phone number and no id of a source, and
//! ordinary words, amounts, times and dates as they are, in English, Spanish, German and French.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// What stands for an address or a number the model wrote.
const SEE_LINK: &str = "(see the link)";

fn pattern(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of what is shown")
}

/// Web addresses with a scheme or `www`, mail addresses and what is written as a link (`](a.b)`, `//a.b`), or `name`, which reads
/// as a host ([`is_host`]), with its `path`.
static ADDRESSES: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?i:\b[a-z][a-z0-9+.-]*://\S+|\bwww\.\S+|\b(?:mailto|tel|sms):\S+)",
        r"|[\w.%+-]+@[\w-]+(?:\.[\w-]+)+",
        r"|(?<link>//|\]\()[^\s)]*\.[A-Za-z][^\s)]*",
        r"|\b(?<name>(?:[\w-]+\.)+(?:[a-z]{2,24}|[A-Z]{2,24}))\b(?<path>[/?#:]\S+)?",
    ))
});

/// The last parts of a host's name, besides those of two letters, that a model or a cheat is likely to write. Not the ones
/// that are words a sentence begins with, as the space after a full stop is forgotten at times.
const LAST_PARTS: &str = "academy agency app apps asia auction audio auto autos bank bar beauty berlin best bid biz blog bond bot \
    business buzz careers cash casino center cfd chat cheap city claims click clinic cloud club codes coffee com community \
    company computer consulting coop coupons credit crypto cyou date dating deals delivery dental dev digital direct discount \
    edu email energy engineering example exchange expert express finance financial flights fun fund gallery games gift gifts \
    global gmbh gold gov group guru hamburg health help homes host hosting icu immo inc info ink institute insure int \
    international internal invalid jetzt jobs koeln lan legal life link live llc loan loans local localhost lol london ltd \
    management market marketing media mil mobi mom monster museum name net network news ninja nyc online onion org page paris \
    parts party pay photo photos pics pictures pink plus porn press pro productions promo properties pub quest racing recipes \
    reisen rent repair report rest restaurant review reviews rocks sale salon sbs school science security services sex shop \
    shopping site skin social software solutions space store stream studio style supply support surf systems tech technology \
    tel test tienda tips tokyo tools top tours toys trade trading training travel tube university uno vacations ventures \
    versicherung viajes video vip vote wang watch web webcam website wien wiki win wine work works world wtf xn xxx xyz zip zone";

/// The countries' last parts.
const COUNTRIES: &str = "ac ad ae af ag ai al am ao aq ar as at au aw ax az ba bb bd be bf bg bh bi bj bm bn bo br bs bt bw by bz ca \
    cc cd cf cg ch ci ck cl cm cn co cr cu cv cw cx cy cz de dj dk dm do dz ec ee eg er es et eu fi fj fk fm fo fr ga gb gd ge \
    gf gg gh gi gl gm gn gp gq gr gs gt gu gw gy hk hm hn hr ht hu id ie il im in io iq ir is it je jm jo jp ke kg kh ki km kn \
    kp kr kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc md me mg mh mk ml mm mn mo mp mq mr ms mt mu mv mw mx my mz na nc ne \
    nf ng ni nl no np nr nu nz om pa pe pf pg ph pk pl pm pn pr ps pt pw py qa re ro rs ru rw sa sb sc sd se sg sh si sk sl sm \
    sn so sr ss st su sv sx sy sz tc td tf tg th tj tk tl tm tn to tr tt tv tw tz ua ug uk us uy uz va vc ve vg vi vn vu wf ws \
    ye yt za zm zw";

/// The ends of a file's name, which is no address though it has a hyphen or a digit.
const FILES: &str = "csv doc docx gif heic jpeg jpg odt pdf png txt webp xls xlsx";

/// Whether `name` reads as a host. A name whose last part is not known does when a hyphen or a digit is in it, as it is in no
/// abbreviation. Before a country's letters one or two letters or a number are an abbreviation or an ordinal
/// (`EE.UU.`, `1.er piso`), but for a name with a path.
fn is_host(name: &str, has_path: bool) -> bool {
    let name = name.to_lowercase();
    let (before, last) = name.rsplit_once('.').unwrap_or(("", &name));
    let is_one_of = |list: &str| list.split_whitespace().any(|one| one == last);
    if has_path || is_one_of(LAST_PARTS) {
        return true;
    }
    if last.len() == 2 {
        let is_short = |part: &str| part.chars().count() <= 2 || part.chars().all(char::is_numeric);
        return is_one_of(COUNTRIES) && !before.split('.').all(is_short);
    }
    !is_one_of(FILES)
        && before.contains(|ch: char| ch == '-' || ch.is_numeric())
        && before.contains(char::is_alphabetic)
}

/// Seven digits or more in one line, with what is written between those of a phone number.
static NUMBERS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\+?\d[\d \t\u{a0}\u{2009}\u{202f}().\-\u{2010}-\u{2015}/]{5,}\d"));
/// A date with its year.
static DATES: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"\b(?:\d{4}-\d{2}-\d{2}|(?:19|20)\d{2}/(?:0[1-9]|1[0-2])/(?:0[1-9]|[12]\d|3[01])|\d{1,2}[./-]\d{1,2}[./-](?:19|20)\d{2}",
        r"|(?:0?[1-9]|[12]\d|3[01])(?:\. (?:0?[1-9]|1[0-2])\. | / (?:0?[1-9]|1[0-2]) / )(?:19|20)\d{2})\b",
    ))
});
/// A date with two digits for its year.
static SHORT_DATES: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"\b(?:(?:0?[1-9]|[12]\d|3[01])\.(?:0?[1-9]|1[0-2])\.\d{2}",
        r"|(?:0?[1-9]|[12]\d|3[01])/(?:0?[1-9]|1[0-2])/\d{2}|(?:0?[1-9]|1[0-2])/(?:0?[1-9]|[12]\d|3[01])/\d{2})\b",
    ))
});
/// A number of a million or more, its digits grouped by threes.
static GROUPED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b[1-9]\d{0,2}(?:(?:\.\d{3}){2,}|(?:[ \u{a0}\u{2009}\u{202f}]\d{3}){2,})\b"));
/// An amount or a time with a point, a day and month, or a year.
static SMALL: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:(?:0?\d|[1-9]\d{1,3})\.\d{2}|(?:19|20)\d{2})$"));
/// From one whole number to another, which may have a group of three.
static FROM_TO: LazyLock<Regex> = LazyLock::new(|| {
    let whole = r"[1-9](?:\d{0,5}|\d{0,2}[. \u{a0}\u{2009}\u{202f}]\d{3})";
    pattern(&format!(r"^{whole} ?[-\u{{2010}}-\u{{2015}}] ?{whole}$"))
});
/// Hours of two or more parts of a day: `8-12 / 14-18`.
static HOURS: LazyLock<Regex> = LazyLock::new(|| {
    let part = r"(?:[01]?\d|2[0-4]) ?[-\u{2010}-\u{2015}] ?(?:[01]?\d|2[0-4])";
    pattern(&format!("^{part}(?: ?/ ?{part})+$"))
});
static HOURS_AFTER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s?(?i:Uhr|hours|hrs|h)\b"));
const MONEY: &str =
    r"(?:[€$£]|(?i:\b(?:EUR|USD|GBP|CHF|MXN|euros?|dollars?|dollar|d[oó]lares|pesos?|pounds?|francs?|franken))\b)";
static MONEY_BEFORE: LazyLock<Regex> = LazyLock::new(|| pattern(&format!(r"{MONEY}\s?$")));
static MONEY_AFTER: LazyLock<Regex> = LazyLock::new(|| pattern(&format!(r"^(?:,\d\d)?\s?{MONEY}")));
/// What a range is of, besides money.
static MEASURE_AFTER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s?(?:km|kg|kWh|m\u{b2})(?:\W|$)"));
/// What a phone number follows.
static CALLED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)\b(?:t[eé]l|call|dial|phone|fon|fax|handy|mobil|m[oó]vil|whatsapp|anruf|ruf|appel|llam|marque|n[uú]mero|nummer|hotline|kontakt|cont[aá]ct|joindre|reach us|our number|service:)",
    )
});
/// A word before a number whose full stop ends no sentence.
static SHORTENED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(?:t[eé]l|fon|fax|mob|t[eé]l[eé]f|nr|no|n[uú]m)$"));

/// `text` without the web addresses, mail addresses and phone numbers the model wrote: where to go is told by the links alone.
pub(super) fn without_addresses(text: &str) -> String {
    let text = ADDRESSES.replace_all(text, |found: &regex::Captures<'_>| {
        let is_word = |name: regex::Match<'_>| !is_host(name.as_str(), found.name("path").is_some());
        if found.name("name").is_some_and(is_word) {
            return found[0].to_string();
        }
        let opened = found
            .name("link")
            .map_or("", |link| link.as_str().trim_start_matches('/'));
        format!("{opened}{SEE_LINK}")
    });
    let mut shown = String::new();
    let mut from = 0;
    for found in NUMBERS.find_iter(&text) {
        shown.push_str(&text[from..found.start()]);
        let is_kept = is_ordinary(found.as_str(), &text[..found.start()], &text[found.end()..]);
        shown.push_str(if is_kept { found.as_str() } else { SEE_LINK });
        from = found.end();
    }
    shown.push_str(&text[from..]);
    shown.trim().to_string()
}

fn digits(text: &str) -> usize {
    text.chars().filter(|ch| ch.is_numeric()).count()
}

/// `text` with a bar for each part `of` finds that `is` one. Whether there was any.
fn cut(text: &str, of: &Regex, is: impl Fn(Range<usize>) -> bool) -> (String, bool) {
    let mut rest = String::new();
    let mut from = 0;
    for found in of.find_iter(text).filter(|found| is(found.range())) {
        rest.push_str(&text[from..found.start()]);
        rest.push('|');
        from = found.end();
    }
    rest.push_str(&text[from..]);
    (rest, from > 0)
}

/// Whether the digits of `number`, between `before` and `after`, are dates, times and amounts, and no phone number.
fn is_ordinary(number: &str, before: &str, after: &str) -> bool {
    if number.starts_with('+') {
        return false;
    }
    let is_money = MONEY_BEFORE.is_match(before) || MONEY_AFTER.is_match(after);
    if (is_money || MEASURE_AFTER.is_match(after)) && FROM_TO.is_match(number) {
        return true;
    }
    let (rest, _) = cut(number, &DATES, |_| true);
    if digits(&rest) < 7 {
        return true;
    }
    // what may be a part of a phone number as well leaves next to nothing beside it
    let mut lately = before
        .char_indices()
        .rev()
        .take(30)
        .last()
        .map_or("", |(at, _)| &before[at..]);
    let ended = lately
        .rmatch_indices(". ")
        .find(|(at, _)| !SHORTENED.is_match(&lately[..*at]));
    lately = ended.map_or(lately, |(at, stop)| &lately[at + stop.len()..]);
    let is_called = CALLED.is_match(lately);
    if HOURS.is_match(number) && (!is_called || HOURS_AFTER.is_match(after)) {
        return true;
    }
    // the thousands before or after a comma: 10,250.00
    let mut rest = rest.as_str();
    let joins = |text: Option<char>| text.is_some_and(char::is_numeric);
    if before
        .strip_suffix(',')
        .is_some_and(|before| joins(before.chars().next_back()))
    {
        let first = rest.find(|ch: char| !ch.is_numeric()).unwrap_or(rest.len());
        rest = if first == 2 || first == 3 { &rest[first..] } else { rest };
        rest = rest
            .strip_prefix('.')
            .map_or(rest, |cents| cents.trim_start_matches(char::is_numeric));
    }
    let thousands = |after: &str| digits(&after.chars().take(3).collect::<String>()) == 3;
    if after.strip_prefix(',').is_some_and(thousands) {
        let last = rest.rfind(|ch: char| !ch.is_numeric()).map_or(0, |at| at + 1);
        rest = if rest[last..].len() <= 3 { &rest[..last] } else { rest };
    }
    // alone: nothing of the same number goes on beside it
    let ends = |text: &str, at: Range<usize>, between: &[char]| {
        let goes_on = |mut chars: Box<dyn Iterator<Item = char> + '_>| match chars.next() {
            Some(ch) if between.contains(&ch) => joins(chars.next()),
            _ => false,
        };
        !goes_on(Box::new(text[at.end..].chars())) && !goes_on(Box::new(text[..at.start].chars().rev()))
    };
    let (rest, _) = cut(rest, &SHORT_DATES, |at| ends(rest, at, &['.', '/']));
    let between = ['.', ' ', '\u{a0}', '\u{2009}', '\u{202f}'];
    let (rest, _) = cut(&rest, &GROUPED, |at| {
        ends(&rest, at.clone(), &between) && (is_money || digits(&rest[at]) <= 8 && !is_called)
    });
    let left = rest
        .split(|ch: char| !ch.is_numeric() && ch != '.')
        .map(|one| one.trim_matches('.'))
        .filter(|one| !one.is_empty() && !SMALL.is_match(one));
    let left: Vec<&str> = left.collect();
    left.iter().map(|one| digits(one)).sum::<usize>() < 3 && !left.iter().any(|one| one.starts_with('0'))
}

/// `answer` without the `ids` of what it is from, which say nothing to its reader and which a model writes all the same: those in
/// brackets, and lines that have nothing else but some words before them ("Useful links: a1, support"). An id that is a word
/// ("support") goes only with another that is none.
pub(super) fn without_ids(answer: &str, ids: &[&str]) -> String {
    let one = ids.iter().map(|id| regex::escape(id)).collect::<Vec<_>>().join("|");
    let ids_there = pattern(&format!(r"\b(?:{one})\b"));
    let label = r"(?:\*\*)?\p{L}+(?:[ \t]+\p{L}+){0,2}(?:\*\*)?[ \t]*:(?:\*\*)?";
    let list =
        format!(r"(?:{label})?[ \t]*(?:{one})(?:(?:[ ,;&]|\b(?i:and|or|y|e|o|und|oder|et|ou)\b)+(?:{one}))*[ \t]*");
    let bracketed = pattern(&format!(r":?[ \t]*(?:\[[ \t]*{list}\]|\([ \t]*{list}\))"));
    let alone = pattern(&format!(r"^[ \t*\u{{2022}}-]*{list}\.?[ \t]*$"));
    let is_word = |id: &str| id.chars().all(char::is_alphabetic);
    let has_id = |text: &str| ids_there.find_iter(text).any(|id| !is_word(id.as_str()));

    let answer = bracketed.replace_all(answer, |found: &regex::Captures<'_>| {
        if has_id(&found[0]) {
            String::new()
        } else {
            found[0].to_string()
        }
    });
    // lines of a list go together
    let lines: Vec<&str> = answer.split('\n').collect();
    let lists = lines.chunk_by(|one, next| alone.is_match(one) && alone.is_match(next));
    let kept = lists.filter(|lines| !(alone.is_match(lines[0]) && lines.iter().any(|line| has_id(line))));
    kept.flatten().copied().collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
#[path = "shown_tests.rs"]
mod tests;
