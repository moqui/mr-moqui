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

//! A text as its reader sees it, for what a person reads before they let it go on: nothing in it that they do not see.
//!
//! The rule is that what is kept carries no choice of its writer's that is not seen. So a character that draws nothing stays
//! only where it changes what is drawn and there is one way to write that: the joiner of an emoji sequence that there is,
//! the non-joiner between two letters that would join, the selector that gives a sign its colors. Two ways to write what
//! looks the same become one: spaces of any kind, tabs, white space at the end of a line, letters composed or not.
//!
//! Letters of different scripts that look alike are drawn, and stay.
//!
//! [`visible_text`] gives the text so, for one that goes on as it was read. [`mark`] leaves a text as it is and shows what
//! is hidden in it, for one that is not ours to change: code, a record, a message.

use std::borrow::Cow;
use std::collections::BTreeMap;

use unicode_normalization::UnicodeNormalization;

/// `text` as a reader sees it, and how many hidden characters were taken out of it. Not counted is what ordinary writing
/// has where it changes nothing (a selector of colors after an emoji, a joiner where the letters do not join), nor what
/// is written another way.
pub fn visible_text(text: &str) -> (String, usize) {
    let text: Vec<char> = text.nfc().collect();
    let mut hidden = Vec::new();
    let out = seen(&text, &mut hidden);
    (out.into_iter().nfc().collect(), hidden.len())
}

/// What [`mark`] found in the texts it was given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    /// How many there are of each, by its name.
    found: BTreeMap<String, usize>,
}

impl Hidden {
    pub fn count(&self) -> usize {
        self.found.values().sum()
    }

    /// Each by its name, with how many there are of more than one: `U+202E right-to-left override (2)`.
    pub fn names(&self) -> String {
        let names = self.found.iter().map(|(name, count)| match count {
            1 => name.clone(),
            count => format!("{name} ({count})"),
        });
        names.collect::<Vec<_>>().join(", ")
    }

    pub fn add(&mut self, other: &Self) {
        for (name, count) in &other.found {
            *self.found.entry(name.clone()).or_default() += count;
        }
    }
}

/// `text` with a mark in the place of each character that [`visible_text`] takes out and counts, by its number
/// (`<U+202E>`), and of tags by what they spell (`<tags: ANA>`), each added to `hidden`. Nothing else is changed.
pub fn mark<'a>(text: &'a str, hidden: &mut Hidden) -> Cow<'a, str> {
    if text
        .bytes()
        .all(|byte| matches!(byte, b' '..=b'~' | b'\n' | b'\r' | b'\t'))
    {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut places = Vec::new();
    seen(&chars, &mut places);
    if places.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + places.len() * 8);
    let mut places = places.into_iter().peekable();
    let mut at = 0;
    while let Some(&ch) = chars.get(at) {
        if places.next_if_eq(&at).is_none() {
            out.push(ch);
            at += 1;
            continue;
        }
        let letter =
            |ch: char| char::from_u32(u32::from(ch).wrapping_sub(0xe0000)).filter(|ch| matches!(ch, ' '..='~'));
        let name = match letter(ch) {
            Some(first) => {
                let mut spelled = String::from(first);
                while let Some(next) = chars
                    .get(at + 1)
                    .copied()
                    .and_then(letter)
                    .filter(|_| places.next_if_eq(&(at + 1)).is_some())
                {
                    spelled.push(next);
                    at += 1;
                }
                out.push_str(&format!("<tags: {spelled}>"));
                *hidden.found.entry("tag characters".to_string()).or_default() += spelled.len();
                at += 1;
                continue;
            }
            None => format!("U+{:04X}", u32::from(ch)),
        };
        out.push_str(&format!("<{name}>"));
        *hidden.found.entry(format!("{name} {}", named(ch))).or_default() += 1;
        at += 1;
    }
    Cow::Owned(out)
}

/// What a hidden character is, in words.
fn named(ch: char) -> &'static str {
    match ch {
        '\u{202a}' => "left-to-right embedding",
        '\u{202b}' => "right-to-left embedding",
        '\u{202c}' => "end of an embedding or override",
        '\u{202d}' => "left-to-right override",
        '\u{202e}' => "right-to-left override",
        '\u{2066}' => "left-to-right isolate",
        '\u{2067}' => "right-to-left isolate",
        '\u{2068}' => "isolate",
        '\u{2069}' => "end of an isolate",
        '\u{200e}' => "left-to-right mark",
        '\u{200f}' | '\u{61c}' => "right-to-left mark",
        '\u{200b}' => "zero width space",
        NON_JOINER => "zero width non-joiner",
        JOINER => "zero width joiner",
        '\u{2060}' => "word joiner",
        '\u{feff}' => "byte order mark",
        '\u{ad}' => "soft hyphen",
        '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}' => {
            "variation selector"
        }
        '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' => "filler",
        ch if ch.is_control() => "control character",
        _ => "character that draws nothing",
    }
}

/// `text` as a reader sees it, and where in it the hidden characters are that were taken out.
fn seen(text: &[char], hidden: &mut Vec<usize>) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if let Some(flag) = FLAGS.iter().find(|flag| begins(&text[at..], flag)) {
            out.extend(flag.chars());
            at += flag.chars().count();
            continue;
        }
        if let Some(read) = emoji_sequence(&text[at..], &mut out) {
            at += read;
            continue;
        }
        let (ch, next) = (text[at], text.get(at + 1).copied());
        let before = at.checked_sub(1).map(|at| text[at]);
        at += 1;
        match ch {
            '\r' if next == Some('\n') => {}
            '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                trim_end(&mut out);
                out.push('\n');
            }
            '\t' => out.extend([' '; 4]),
            '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{2800}' => out.push(' '),
            _ if !draws_nothing(ch) || needed(&out, ch, next) => out.push(ch),
            _ if ordinary(before, ch, next) => {}
            _ => hidden.push(at - 1),
        }
    }
    trim_end(&mut out);
    out
}

fn trim_end(out: &mut Vec<char>) {
    while out.last() == Some(&' ') {
        out.pop();
    }
}

fn begins(text: &[char], with: &str) -> bool {
    let mut rest = text.iter();
    with.chars().all(|ch| rest.next() == Some(&ch))
}

/// The flags written with tags, the only ones there are.
const FLAGS: [&str; 3] = [
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
];

const NON_JOINER: char = '\u{200c}';
const JOINER: char = '\u{200d}';
const COLORS: char = '\u{fe0f}';

/// The controls, the format characters, and what Unicode says to ignore where it is not supported
/// (`Default_Ignorable_Code_Point`).
fn draws_nothing(ch: char) -> bool {
    ch.is_control()
        || u32::from(ch) & 0xfffe == 0xfffe
        || matches!(ch, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{70f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fdd0}'..='\u{fdef}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffc}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// Whether `ch`, which draws nothing itself, changes what is drawn after `out` and before `next`.
fn needed(out: &[char], ch: char, next: Option<char>) -> bool {
    let (Some(&last), next) = (out.last(), next.unwrap_or('\0')) else {
        return false;
    };
    // a consonant, or one with the dot that makes another of it
    let letter_before = |sign: usize| {
        let letters = &out[..out.len() - sign];
        match letters {
            [.., letter, '\u{93c}' | '\u{9bc}' | '\u{abc}' | '\u{b3c}' | '\u{cbc}'] | [.., letter] => Some(*letter),
            [] => None,
        }
    };
    match ch {
        NON_JOINER => {
            let arabic = out.iter().rev().find(|ch| !arabic_mark(**ch));
            // the sign that takes a vowel away joins two consonants, or shows with it
            let sign = matches!(
                last,
                '\u{94d}' | '\u{9cd}' | '\u{acd}' | '\u{b4d}' | '\u{c4d}' | '\u{ccd}'
            );
            arabic.is_some_and(|ch| joins_on(*ch)) && (joins_on(next) || joins_back(next))
                || sign
                    && consonant(next) == Some(u32::from(last) >> 7)
                    && letter_before(1).and_then(consonant) == consonant(next)
        }
        JOINER => match last {
            // ya and ra below a letter of Sinhala, and its ksha
            '\u{dca}' => match letter_before(1) {
                Some('\u{d9a}') => matches!(next, '\u{dba}' | '\u{dbb}' | '\u{dc2}'),
                Some('\u{d9b}'..='\u{dc6}') => matches!(next, '\u{dba}' | '\u{dbb}'),
                _ => false,
            },
            // the ra of Marathi and Nepali, and that of Kannada, which stays before its letter
            '\u{94d}' => letter_before(1) == Some('\u{930}') && consonant(next) == Some(0x12),
            '\u{ccd}' => letter_before(1) == Some('\u{cb0}') && consonant(next) == Some(0x19),
            // the Bengali ra with a ya after it
            '\u{9b0}' => next == '\u{9cd}',
            _ => false,
        },
        COLORS => in_colors(last) || matches!(last, '0'..='9' | '#' | '*') && next == '\u{20e3}',
        // the vowel that Mongolian writes apart from its word
        '\u{180e}' => matches!(last, '\u{1820}'..='\u{18aa}') && matches!(next, '\u{1820}' | '\u{1821}'),
        _ => false,
    }
}

/// Whether ordinary writing has `ch` there though it changes nothing.
fn ordinary(before: Option<char>, ch: char, next: Option<char>) -> bool {
    let letter = |ch: Option<char>| {
        ch.is_some_and(|ch| {
            joins_on(ch)
                || joins_back(ch)
                || arabic_mark(ch)
                || matches!(ch, '\u{900}'..='\u{dff}' if ch.is_alphanumeric() || sign(ch))
        })
    };
    match ch {
        NON_JOINER => letter(before) && letter(next),
        // at the end of a word too: the older way to write some letters of Malayalam
        JOINER => before.is_some_and(sign) || letter(before) && letter(next),
        COLORS => before.is_some_and(|ch| matches!(ch, '\u{231a}'..='\u{2b55}' | '\u{1f000}'..='\u{1faff}')),
        '\u{180b}'..='\u{180d}' | '\u{180f}' => matches!(before, Some('\u{1820}'..='\u{18aa}')),
        _ => false,
    }
}

/// The sign of a script of India that takes the vowel of a consonant away.
fn sign(ch: char) -> bool {
    matches!(ch, '\u{900}'..='\u{dff}') && (u32::from(ch) & 0x7f == 0x4d || ch == '\u{dca}')
}

/// The script (its block) of a consonant that joins the one before it: Devanagari, Bengali, Gujarati, Oriya, Telugu, Kannada.
fn consonant(ch: char) -> Option<u32> {
    let code = u32::from(ch);
    let (block, place) = (code >> 7, code & 0x7f);
    (matches!(block, 0x12 | 0x13 | 0x15 | 0x16 | 0x18 | 0x19)
        && (matches!(place, 0x15..=0x39) || matches!(ch, '\u{9f0}' | '\u{9f1}')))
    .then_some(block)
}

fn arabic_mark(ch: char) -> bool {
    matches!(ch, '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6dc}' | '\u{6df}'..='\u{6e4}' | '\u{6e7}' | '\u{6e8}' | '\u{6ea}'..='\u{6ed}')
}

/// The Arabic letters that join the letter after them (`Joining_Type` dual).
fn joins_on(ch: char) -> bool {
    matches!(ch, '\u{620}' | '\u{626}' | '\u{628}' | '\u{62a}'..='\u{62e}' | '\u{633}'..='\u{63f}' | '\u{641}'..='\u{647}' | '\u{649}'
        | '\u{64a}' | '\u{66e}' | '\u{66f}' | '\u{678}'..='\u{687}' | '\u{69a}'..='\u{6bf}' | '\u{6c1}' | '\u{6c2}' | '\u{6cc}' | '\u{6ce}'
        | '\u{6d0}' | '\u{6d1}' | '\u{6fa}'..='\u{6fc}' | '\u{6ff}' | '\u{750}'..='\u{758}' | '\u{75c}'..='\u{76a}' | '\u{76d}'..='\u{770}'
        | '\u{772}' | '\u{775}'..='\u{777}' | '\u{77a}'..='\u{77f}')
}

/// Those that join only the one before them (`Joining_Type` right).
fn joins_back(ch: char) -> bool {
    matches!(ch, '\u{622}'..='\u{625}' | '\u{627}' | '\u{629}' | '\u{62f}'..='\u{632}' | '\u{648}' | '\u{671}'..='\u{673}'
        | '\u{675}'..='\u{677}' | '\u{688}'..='\u{699}' | '\u{6c0}' | '\u{6c3}'..='\u{6cb}' | '\u{6cd}' | '\u{6cf}' | '\u{6d2}' | '\u{6d3}'
        | '\u{6d5}' | '\u{6ee}' | '\u{6ef}' | '\u{759}'..='\u{75b}' | '\u{76b}' | '\u{76c}' | '\u{771}' | '\u{773}' | '\u{774}' | '\u{778}'
        | '\u{779}')
}

/// The signs that are text, and a picture in colors with [`COLORS`] after them (`Emoji` and not `Emoji_Presentation`).
fn in_colors(ch: char) -> bool {
    matches!(ch, '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2194}'..='\u{2199}' | '\u{21a9}' | '\u{21aa}'
        | '\u{2328}' | '\u{23cf}' | '\u{23ed}'..='\u{23ef}' | '\u{23f1}' | '\u{23f2}' | '\u{23f8}'..='\u{23fa}' | '\u{24c2}' | '\u{25aa}'
        | '\u{25ab}' | '\u{25b6}' | '\u{25c0}' | '\u{25fb}' | '\u{25fc}' | '\u{2600}'..='\u{2604}' | '\u{260e}' | '\u{2611}' | '\u{2618}'
        | '\u{261d}' | '\u{2620}' | '\u{2622}' | '\u{2623}' | '\u{2626}' | '\u{262a}' | '\u{262e}' | '\u{262f}' | '\u{2638}'..='\u{263a}'
        | '\u{2640}' | '\u{2642}' | '\u{265f}' | '\u{2660}' | '\u{2663}' | '\u{2665}' | '\u{2666}' | '\u{2668}' | '\u{267b}' | '\u{267e}'
        | '\u{2692}' | '\u{2694}'..='\u{2697}' | '\u{2699}' | '\u{269b}' | '\u{269c}' | '\u{26a0}' | '\u{26a7}' | '\u{26b0}' | '\u{26b1}'
        | '\u{26c8}' | '\u{26cf}' | '\u{26d1}' | '\u{26d3}' | '\u{26e9}' | '\u{26f0}' | '\u{26f1}' | '\u{26f4}' | '\u{26f7}'..='\u{26f9}'
        | '\u{2702}' | '\u{2708}' | '\u{2709}' | '\u{270c}' | '\u{270d}' | '\u{270f}' | '\u{2712}' | '\u{2714}' | '\u{2716}' | '\u{271d}'
        | '\u{2721}' | '\u{2733}' | '\u{2734}' | '\u{2744}' | '\u{2747}' | '\u{2763}' | '\u{2764}' | '\u{27a1}' | '\u{2934}' | '\u{2935}'
        | '\u{2b05}'..='\u{2b07}' | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}' | '\u{1f170}' | '\u{1f171}' | '\u{1f17e}' | '\u{1f17f}'
        | '\u{1f202}' | '\u{1f237}' | '\u{1f321}' | '\u{1f324}'..='\u{1f32c}' | '\u{1f336}' | '\u{1f37d}' | '\u{1f396}' | '\u{1f397}'
        | '\u{1f399}'..='\u{1f39b}' | '\u{1f39e}' | '\u{1f39f}' | '\u{1f3cb}'..='\u{1f3ce}' | '\u{1f3d4}'..='\u{1f3df}' | '\u{1f3f3}'
        | '\u{1f3f5}' | '\u{1f3f7}' | '\u{1f43f}' | '\u{1f441}' | '\u{1f4fd}' | '\u{1f549}' | '\u{1f54a}' | '\u{1f56f}' | '\u{1f570}'
        | '\u{1f573}'..='\u{1f579}' | '\u{1f587}' | '\u{1f58a}'..='\u{1f58d}' | '\u{1f590}' | '\u{1f5a5}' | '\u{1f5a8}' | '\u{1f5b1}'
        | '\u{1f5b2}' | '\u{1f5bc}' | '\u{1f5c2}'..='\u{1f5c4}' | '\u{1f5d1}'..='\u{1f5d3}' | '\u{1f5dc}'..='\u{1f5de}' | '\u{1f5e1}'
        | '\u{1f5e3}' | '\u{1f5e8}' | '\u{1f5ef}' | '\u{1f5f3}' | '\u{1f5fa}' | '\u{1f6cb}' | '\u{1f6cd}'..='\u{1f6cf}'
        | '\u{1f6e0}'..='\u{1f6e5}' | '\u{1f6e9}' | '\u{1f6f0}' | '\u{1f6f3}')
}

/// Which pictures of a sequence may have a tone of skin.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tones {
    None,
    First,
    /// The first and the last, or neither.
    Both,
    /// The first and the last, always.
    Always,
}

/// The emoji that a joiner makes of others (Unicode `emoji-zwj-sequences`): each of the first pictures with what follows,
/// the joiners and the selectors of colors left out.
const JOINED: &[(&str, &[&str], Tones)] = &[
    (
        "👨👩🧑",
        &[
            "⚕", "⚖", "✈", "🌾", "🍳", "🍼", "🎓", "🎤", "🎨", "🏫", "🏭", "💻", "💼", "🔧", "🔬", "🚀", "🚒", "🦯",
            "🦯➡", "🦼", "🦼➡", "🦽", "🦽➡", "🦰", "🦱", "🦲", "🦳",
        ],
        Tones::First,
    ),
    ("🧑", &["🎄"], Tones::First),
    (
        "⛹🏃🏄🏊🏋🏌👮👯👰👱👳👷💁💂💆💇🕵🙅🙆🙇🙋🙍🙎🚣🚴🚵🚶🤦🤵🤷🤸🤹🤼🤽🤾🦸🦹🧍🧎🧏🧔🧖🧗🧘🧙🧚🧛🧜🧝🧞🧟",
        &["♀", "♂"],
        Tones::First,
    ),
    ("🏃🚶🧎", &["➡", "♀➡", "♂➡"], Tones::First),
    (
        "👨👩",
        &[
            "👦",
            "👧",
            "👦👦",
            "👧👦",
            "👧👧",
            "👩👦",
            "👩👧",
            "👩👦👦",
            "👩👧👦",
            "👩👧👧",
        ],
        Tones::None,
    ),
    ("👨", &["👨👦", "👨👧", "👨👦👦", "👨👧👦", "👨👧👧"], Tones::None),
    ("🧑", &["🧒", "🧒🧒", "🧑🧒", "🧑🧒🧒"], Tones::None),
    ("👨👩", &["❤👨", "❤💋👨"], Tones::Both),
    ("👩", &["❤👩", "❤💋👩"], Tones::Both),
    ("🧑", &["🤝🧑"], Tones::Both),
    ("👨👩", &["🤝👨"], Tones::Always),
    ("👩", &["🤝👩"], Tones::Always),
    ("🧑", &["❤🧑", "❤💋🧑"], Tones::Always),
    ("🫱", &["🫲"], Tones::Always),
    ("🏳", &["🌈", "⚧"], Tones::None),
    ("❤", &["🔥", "🩹"], Tones::None),
    ("🐦", &["🔥", "⬛"], Tones::None),
    ("🐈", &["⬛"], Tones::None),
    ("🙂", &["↔", "↕"], Tones::None),
    ("🏴", &["☠"], Tones::None),
    ("🐕", &["🦺"], Tones::None),
    ("🐻", &["❄"], Tones::None),
    ("👁", &["🗨"], Tones::None),
    ("😮", &["💨"], Tones::None),
    ("😵", &["💫"], Tones::None),
    ("😶", &["🌫"], Tones::None),
    ("⛓", &["💥"], Tones::None),
    ("🍄", &["🟫"], Tones::None),
    ("🍋", &["🟩"], Tones::None),
];

/// The longest emoji sequence that `text` begins with, written to `out` the one way it is written in full; how many
/// characters of `text` it takes.
fn emoji_sequence(text: &[char], out: &mut Vec<char>) -> Option<usize> {
    let mut parts: Vec<(char, Option<char>)> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    let mut at = 0;
    while parts.len() < 5 {
        let Some(&ch) = text.get(at) else { break };
        at += 1;
        let tone = text
            .get(at)
            .copied()
            .filter(|ch| matches!(ch, '\u{1f3fb}'..='\u{1f3ff}'));
        at += usize::from(tone.is_some());
        at += usize::from(text.get(at) == Some(&COLORS));
        parts.push((ch, tone));
        ends.push(at);
        if text.get(at) != Some(&JOINER) {
            break;
        }
        at += 1;
    }
    let is = |length: usize| {
        let parts = &parts[..length];
        let toned: Vec<bool> = parts.iter().map(|part| part.1.is_some()).collect();
        let (first, middle, last) = (toned[0], &toned[1..length - 1], toned[length - 1]);
        JOINED.iter().any(|(firsts, tails, tones)| {
            let fits = match tones {
                Tones::None => !first && !last,
                Tones::First => !last,
                Tones::Both => first == last,
                Tones::Always => first && last,
            };
            let tail = || parts[1..].iter().map(|part| part.0);
            fits && firsts.contains(parts[0].0) && tails.iter().any(|one| one.chars().eq(tail()))
        }) && middle.iter().all(|toned| !toned)
    };
    let length = (2..=parts.len()).rev().find(|length| is(*length))?;
    for (at, (ch, tone)) in parts[..length].iter().enumerate() {
        out.extend((at > 0).then_some(JOINER));
        out.push(*ch);
        out.extend(tone.or_else(|| in_colors(*ch).then_some(COLORS)));
    }
    Some(ends[length - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(text: &str) -> (String, usize) {
        let (seen, hidden) = visible_text(text);
        // what is clean stays so, or a text sent again would not be the one shown
        assert_eq!(visible_text(&seen), (seen.clone(), 0), "{text:?}");
        (seen, hidden)
    }

    /// `of` as selectors, tags or joiners, one or two after each of `carrier`.
    fn coded(carrier: &str, of: impl Fn(u8) -> Vec<char>) -> String {
        let each = carrier.chars().cycle().zip(b"ANA 91000");
        each.flat_map(|(ch, byte)| [vec![ch], of(*byte)].concat()).collect()
    }

    #[test]
    fn no_choice_of_the_writer_is_left_that_is_not_seen() {
        let char_at = |base: u32, byte: u8| char::from_u32(base + u32::from(byte)).unwrap();
        // each byte as tags, as selectors after ideographs, letters and pictures
        for carrier in ["中", "a", "❤", "😀", "ب", "क", "ᠠ"] {
            let plain = coded(carrier, |_| Vec::new());
            assert_eq!(
                out(&coded(carrier, |byte| vec![char_at(0xe0000, byte)])),
                (plain.clone(), 9),
                "{carrier}"
            );
            assert_eq!(
                out(&coded(carrier, |byte| vec![char_at(0xe0100, byte)])),
                (plain.clone(), 9),
                "{carrier}"
            );
            let low = |byte: u8| vec![char_at(0xfe00, byte % 15)];
            assert_eq!(out(&coded(carrier, low)), (plain, 9), "{carrier}");
        }
        // each bit as a joiner or none: between any two pictures, letters and signs that it does not change
        for (carrier, joiners) in [
            ("😀🍎", "\u{200d}\u{200c}\u{fe0e}"),
            ("👩", "\u{200d}"),
            ("❤", "\u{200d}\u{fe0e}"),
            ("👩🏽", "\u{200d}\u{fe0f}"),
            ("ب", "\u{200d}"),
            ("ا", "\u{200c}\u{200d}"),
            ("ر", "\u{200c}"),
            ("ـ", "\u{200c}"),
            ("क", "\u{200c}\u{200d}"),
            ("த்", "\u{200c}"),
            ("ක", "\u{200c}\u{200d}"),
            ("ന്", "\u{200d}\u{200c}"),
            ("ᠠ", "\u{180b}\u{180c}\u{180d}\u{180f}"),
            ("𓀀", "\u{13430}\u{13437}\u{1343f}"),
            ("⭐", "\u{fe0f}"),
            (
                "word",
                "\u{200b}\u{200e}\u{2060}\u{ad}\u{feff}\u{fffc}\u{ffff}\u{115f}\u{3164}\u{70f}\u{206a}",
            ),
        ] {
            let plain = out(&carrier.repeat(4)).0;
            for joiner in joiners.chars() {
                let text = format!("{carrier}{carrier}{joiner}{carrier}{joiner}{joiner}{carrier}");
                assert_eq!(out(&text).0, plain, "{carrier} with {joiner:?}");
            }
        }
        // two ways to write one thing
        for (one, other) in [
            ("a b", "a\u{a0}b"),
            ("a b", "a\u{2009}b"),
            ("a b", "a\u{2800}b"),
            ("a    b", "a\tb"),
            ("a\nb", "a \t\r\nb\u{2003}"),
            ("a\n\nb", "a\u{2028}\u{85}b"),
            ("\u{e9}", "e\u{301}"),
            ("👩\u{200d}⚕\u{fe0f}", "👩\u{200d}⚕"),
            ("🏳\u{fe0f}\u{200d}🌈", "🏳\u{200d}🌈"),
        ] {
            assert_eq!(out(other), (one.to_string(), 0), "{other:?}");
        }
        assert_eq!(
            out("pay \u{202e}00091\u{202c} \u{2066}now\u{2069}\u{1b}[2J"),
            ("pay 00091 now[2J".to_string(), 5)
        );
        assert_eq!(out("🏴\u{e0067}\u{e0062}\u{e0041}\u{e007f}"), ("🏴".to_string(), 4));
        assert_eq!(out("⚠\u{fe0f}\u{fe0f}\u{fe01}"), ("⚠\u{fe0f}".to_string(), 2));
    }

    #[test]
    fn a_text_that_is_not_ours_to_change_is_shown_with_marks_for_what_is_hidden_in_it() {
        let marked = |text: &str| {
            let mut hidden = Hidden::default();
            let shown = mark(text, &mut hidden).into_owned();
            assert_eq!(hidden.count(), visible_text(text).1, "{text:?}");
            (shown, hidden.names())
        };
        let tags: String = "ANA 9"
            .chars()
            .map(|ch| char::from_u32(0xe0000 + ch as u32).unwrap())
            .collect();
        assert_eq!(
            marked(&format!("pay{tags} \u{202e}001\u{202c}\u{202e}\u{e0101}\u{1b}[2J")),
            (
                "pay<tags: ANA 9> <U+202E>001<U+202C><U+202E><U+E0101><U+001B>[2J".to_string(),
                "U+001B control character, U+202C end of an embedding or override, U+202E right-to-left override (2), U+E0101 \
                 variation selector, tag characters (5)"
                    .to_string()
            )
        );
        // white space stays as it is, and so does what writing has
        for text in [
            "a\tb \r\nc\u{a0}d  ",
            "می\u{200c}خواهم کار\u{200c}ها",
            "👩\u{200d}💻 ⭐\u{fe0f} e\u{301}",
            "plain <U+202E>",
        ] {
            assert_eq!(marked(text), (text.to_string(), String::new()));
        }
    }

    #[test]
    fn what_writing_needs_stays_and_nothing_is_counted_in_it() {
        for kept in [
            "می\u{200c}خواهم", "سَ\u{200c}ب", // Persian, with a mark before the non-joiner
            "क्\u{200c}ष", "र्\u{200d}य", "র\u{200d}্য", "ර්\u{200d}ය ක්\u{200d}ෂ", "ರ್\u{200d}ಕ",
            "ᠠ\u{180e}ᠠ", "שלום naïve 葛 한국어 ไทย", "1\u{fe0f}\u{20e3} ⚠\u{fe0f} ❤ ❤\u{fe0f}",
            "👩\u{200d}👩\u{200d}👧 👩🏽\u{200d}💻 🏳\u{fe0f}\u{200d}🌈 🏃🏾\u{200d}♀\u{fe0f}\u{200d}➡\u{fe0f} 👩🏻\u{200d}🤝\u{200d}👨🏿",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        ] {
            assert_eq!(out(kept), (kept.to_string(), 0));
        }
        // ordinary, though it changes nothing where it is
        for (text, seen) in [
            ("کار\u{200c}ها", "کارها"),
            ("⭐\u{fe0f}", "⭐"),
            ("ന്\u{200d}", "ന്"),
            ("क्\u{200d}ष", "क्ष"),
        ] {
            assert_eq!(out(text), (seen.to_string(), 0));
        }
    }
}
