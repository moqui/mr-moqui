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

//! Subtitles as a browser takes them: `org.moqui.media.MediaServices` `read#Subtitles` (its contract is in MediaServices.xml).
//!
//! - **What it reads**: SubRip, WebVTT, and one track of what the media helper took out of a film (lines of
//!   `moqui-media`'s `SubtitleCue`), in the encodings that such files have: [`decoded`].
//! - **What it makes** is written anew from what it read, never the file's own bytes: times, text with `<b>`, `<i>` and `<u>`,
//!   and a place. Styles, regions, notes and every other tag are left out, and what is no tag is text ([`Text`]). A page
//!   shows it as a track of a video, and a file made for that is still no page: its text cannot be anything but text.
//! - **Limits**: the size of the file, how many cues, how long one is, and how much is written of them. Each line is looked at once.

use std::collections::BTreeMap;
use std::fmt::Write;

use encoding_rs::{
    Encoding, BIG5, EUC_KR, GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258, WINDOWS_874,
};
use moqui_lib::object::Value;

use super::photo::{location, open, values, Out, Parameters};
use super::util::param_text;
use crate::entity::EntityFacade;
use crate::resource::source::ByteSource;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_subtitles)
}

/// The most bytes of a file of subtitles: those of a long film are 200 KB.
const MOST_BYTES: u64 = 8 * 1024 * 1024;
/// The most bytes of the lines taken out of a film, which are all of its tracks: `moqui-media`'s `MAX_SUBTITLES_BYTES`.
const MOST_TAKEN_BYTES: u64 = 64 * 1024 * 1024;
/// The most cues of a track, and characters of one.
const MOST_CUES: usize = 50_000;
const MOST_TEXT: usize = 2_000;
/// The most bytes of the `WebVTT` that is written: a `&` of the file is five there.
const MOST_WRITTEN: usize = 8 * 1024 * 1024;
/// No film is longer, in milliseconds: a hundred hours.
const MOST_MS: u64 = 100 * 3_600_000;

/// Why there are no subtitles.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fault {
    /// Nothing in it is a subtitle.
    BadInput,
    TooLarge,
    Failed(String),
}

impl Fault {
    fn answer(&self) -> Out {
        let (code, message) = match self {
            Self::BadInput => ("badInput", "The file has no subtitles that are read here"),
            Self::TooLarge => ("tooLarge", "The file is too large for subtitles"),
            Self::Failed(why) => {
                tracing::warn!("Subtitles were not read: {why}");
                ("failed", "The subtitles could not be read")
            }
        };
        Ok(values([
            ("reasonCode", Some(Value::string(code))),
            ("message", Some(Value::string(message))),
        ]))
    }
}

/// When a text is shown, and where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Cue {
    start: u64,
    end: u64,
    /// Settings of WebVTT, checked; empty for where a player shows them.
    place: String,
    /// Text of WebVTT, written here.
    text: String,
}

/// `read#Subtitles`.
fn read_subtitles(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let content = match location(parameters).and_then(|location| open(&location)) {
        Ok(content) => content,
        Err(refused) => return refused,
    };
    let language = param_text(parameters, "languageTag");
    let track = param_text(parameters, "streamIndex");
    let read = match track.trim() {
        "" => whole(&*content, MOST_BYTES).and_then(|bytes| {
            let (text, encoding) = decoded(&bytes, &language);
            Ok((cues(&text)?, encoding))
        }),
        track => match track.parse::<u32>() {
            Ok(track) => whole(&*content, MOST_TAKEN_BYTES).and_then(|bytes| Ok((taken(&bytes, track)?, UTF_8.name()))),
            Err(_) => Err(Fault::BadInput),
        },
    };
    match read {
        Ok((cues, encoding)) if !cues.is_empty() => Ok(values([
            ("vttText", Some(Value::string(written(&cues)))),
            ("cueCount", i32::try_from(cues.len()).ok().map(Value::I32)),
            ("encoding", Some(Value::string(encoding))),
        ])),
        Ok(_) => Fault::BadInput.answer(),
        Err(fault) => fault.answer(),
    }
}

fn whole(content: &dyn ByteSource, most: u64) -> Result<Vec<u8>, Fault> {
    let size = content.len();
    if size > most {
        return Err(Fault::TooLarge);
    }
    let failed = |why: String| Fault::Failed(why);
    let size = usize::try_from(size).map_err(|err| failed(err.to_string()))?;
    content
        .read_at(0, size)
        .map_err(|err| failed(err.message().to_string()))
}

// ---- Letters ----

/// The text of a file's bytes, and how they were read: by the mark at their start; as UTF-16 where every other byte is 0; as
/// UTF-8 where they are that; and else as what a computer of the language wrote before there was UTF-8, Windows-1252 of
/// one that is not known.
fn decoded(bytes: &[u8], language: &str) -> (String, &'static str) {
    let encoding = match Encoding::for_bom(bytes) {
        Some((encoding, _)) => encoding,
        None => wide(bytes).unwrap_or_else(|| {
            if std::str::from_utf8(bytes).is_ok() {
                UTF_8
            } else {
                of_language(language)
            }
        }),
    };
    let (text, read, _) = encoding.decode(bytes);
    (text.into_owned(), read.name())
}

/// UTF-16 without its mark, by the zeros beside the letters of its numbers and tags.
fn wide(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = &bytes[..bytes.len().min(512)];
    let zeros = |odd: usize| head.iter().skip(odd).step_by(2).filter(|byte| **byte == 0).count();
    let most = head.len() / 5;
    match (zeros(0), zeros(1)) {
        _ if head.len() < 8 => None,
        (even, odd) if even > most && odd == 0 => Some(UTF_16BE),
        (even, odd) if odd > most && even == 0 => Some(UTF_16LE),
        _ => None,
    }
}

fn of_language(tag: &str) -> &'static Encoding {
    let tag = tag.trim().to_ascii_lowercase();
    match tag.split(['-', '_']).next().unwrap_or_default() {
        "pl" | "cs" | "sk" | "hu" | "sl" | "hr" | "bs" | "ro" | "sq" => WINDOWS_1250,
        "sr" if tag.contains("latn") => WINDOWS_1250,
        "ru" | "uk" | "be" | "bg" | "mk" | "sr" => WINDOWS_1251,
        "el" => WINDOWS_1253,
        "tr" | "az" => WINDOWS_1254,
        "he" | "yi" => WINDOWS_1255,
        "ar" | "fa" | "ur" => WINDOWS_1256,
        "et" | "lv" | "lt" => WINDOWS_1257,
        "vi" => WINDOWS_1258,
        "th" => WINDOWS_874,
        "ja" => SHIFT_JIS,
        "ko" => EUC_KR,
        "zh" if ["tw", "hk", "hant"].iter().any(|place| tag.contains(place)) => BIG5,
        "zh" => GB18030,
        _ => WINDOWS_1252,
    }
}

// ---- Files ----

/// The cues of a file of SubRip or WebVTT, in the order of their times. Both are a line of times, the text, and an empty
/// line; a block without times (a header, a style, a note) is passed over.
fn cues(text: &str) -> Result<Vec<Cue>, Fault> {
    let text = text.trim_start_matches('\u{feff}');
    let mut cues = Kept::default();
    let mut open: Option<(Cue, Text)> = None;
    let mut is_after_number = false;
    // a line ends as any system ends it
    for line in text
        .split('\n')
        .flat_map(|line| line.trim_end_matches('\r').split('\r'))
    {
        if line.contains("-->") && line.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
            if let Some((cue, mut text)) = open.take() {
                // the number of this one, where nothing parts it from the last
                if is_after_number {
                    text.drop_line();
                }
                cues.keep(cue, text)?;
            }
            if cues.is_full() {
                break;
            }
            // none of times that no player shows, whose text then goes too
            open = times(line).map(|cue| (cue, Text::default()));
        } else if line.trim().is_empty() {
            if let Some((cue, text)) = open.take() {
                cues.keep(cue, text)?;
            }
        } else if let Some((_, text)) = &mut open {
            text.line(line);
        }
        let number = line.trim();
        is_after_number = !number.is_empty() && number.len() < 7 && number.bytes().all(|byte| byte.is_ascii_digit());
    }
    if let Some((cue, text)) = open {
        cues.keep(cue, text)?;
    }
    Ok(cues.in_order())
}

/// The cues of one track of what the helper took out of a film.
fn taken(bytes: &[u8], track: u32) -> Result<Vec<Cue>, Fault> {
    #[derive(serde::Deserialize)]
    struct Line {
        s: u32,
        b: u64,
        e: u64,
        t: String,
    }
    let mut cues = Kept::default();
    for line in bytes.split(|byte| *byte == b'\n') {
        let Ok(line) = serde_json::from_slice::<Line>(line) else {
            continue;
        };
        if line.s != track || line.e <= line.b || line.e > MOST_MS {
            continue;
        }
        if cues.is_full() {
            break;
        }
        let mut text = Text::default();
        line.t.lines().for_each(|line| text.line(line));
        let cue = Cue {
            start: line.b,
            end: line.e,
            ..Cue::default()
        };
        cues.keep(cue, text)?;
    }
    Ok(cues.in_order())
}

/// The cues that were read so far, and how many bytes are written of them.
#[derive(Default)]
struct Kept {
    cues: Vec<Cue>,
    bytes: usize,
}

impl Kept {
    fn is_full(&self) -> bool {
        self.cues.len() == MOST_CUES
    }

    fn keep(&mut self, mut cue: Cue, text: Text) -> Result<(), Fault> {
        let (text, place) = text.finish();
        if text.is_empty() {
            return Ok(());
        }
        cue.text = text;
        if let (true, Some(place)) = (cue.place.is_empty(), place) {
            cue.place = place;
        }
        // with its line of times
        self.bytes += cue.text.len() + cue.place.len() + 34;
        if self.bytes > MOST_WRITTEN {
            return Err(Fault::TooLarge);
        }
        self.cues.push(cue);
        Ok(())
    }

    fn in_order(mut self) -> Vec<Cue> {
        self.cues.sort_by_key(|cue| (cue.start, cue.end));
        self.cues
    }
}

/// A line of times, as `00:01:02,500 --> 00:01:04,000` and what WebVTT says after them.
fn times(line: &str) -> Option<Cue> {
    let (start, rest) = line.split_once("-->")?;
    let rest = rest.trim_start();
    let (end, settings) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let (start, end) = (time(start.trim())?, time(end)?);
    (end > start && end <= MOST_MS).then(|| Cue {
        start,
        end,
        place: settings
            .split_whitespace()
            .filter_map(setting)
            .take(5)
            .collect::<Vec<_>>()
            .join(" "),
        text: String::new(),
    })
}

/// `1:02:03,4`, `02:03.400` or `62,4`, in milliseconds.
fn time(text: &str) -> Option<u64> {
    let (clock, fraction) = text.split_once([',', '.']).unwrap_or((text, "0"));
    let digits = |text: &str, most: usize| -> Option<u64> {
        let is_number = !text.is_empty() && text.len() <= most && text.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| text.parse().ok()).flatten()
    };
    let mut seconds = 0;
    let mut count = 0;
    for part in clock.split(':') {
        count += 1;
        if count > 3 {
            return None;
        }
        seconds = seconds * 60 + digits(part.trim(), 4)?;
    }
    let part = digits(fraction, 9)?;
    let scale = 10u64.pow(u32::try_from(fraction.len()).ok()?);
    Some(seconds * 1000 + part * 1000 / scale)
}

/// A setting of a cue of WebVTT, where it is one that says a place, and as it is to be.
fn setting(text: &str) -> Option<String> {
    let (name, value) = text.split_once(':')?;
    let (number, side) = value
        .split_once(',')
        .map_or((value, None), |(number, side)| (number, Some(side)));
    let is_number = |text: &str| {
        let text = text.strip_prefix('-').unwrap_or(text);
        text.len() < 9 && text.starts_with(|c: char| c.is_ascii_digit()) && text.parse::<f32>().is_ok()
    };
    let percent = |text: &str| {
        text.strip_suffix('%').is_some_and(|text| {
            is_number(text) && text.parse::<f32>().is_ok_and(|number| (0.0..=100.0).contains(&number))
        })
    };
    let is_side = |sides: &[&str]| side.is_none_or(|side| sides.contains(&side));
    let is_right = match name {
        "vertical" => ["rl", "lr"].contains(&value),
        "line" => (percent(number) || is_number(number)) && is_side(&["start", "center", "end"]),
        "position" => percent(number) && is_side(&["line-left", "center", "line-right"]),
        "size" => percent(value),
        "align" => ["start", "center", "end", "left", "right"].contains(&value),
        _ => false,
    };
    is_right.then(|| text.to_string())
}

// ---- Text ----

/// The text of a cue, written as WebVTT has it: `&`, `<` and `>` are named, and the tags in it are its own.
#[derive(Default)]
struct Text {
    made: String,
    /// Where the last line begins, and the tags that were open there.
    last: (usize, Vec<char>),
    open: Vec<char>,
    place: Option<u8>,
    count: usize,
}

impl Text {
    /// One line of the file's, with what it may say of bold, slanted and underlined.
    fn line(&mut self, line: &str) {
        self.last = (self.made.len(), self.open.clone());
        let mut rest = line.trim();
        if !self.made.is_empty() {
            self.made.push('\n');
        }
        while let Some(next) = rest.chars().next() {
            if self.count >= MOST_TEXT {
                return;
            }
            let taken = match next {
                '<' => self.tag(rest),
                '{' => self.overrides(rest),
                '&' => self.named(rest),
                _ => None,
            };
            if let Some(taken) = taken {
                rest = &rest[taken..];
                continue;
            }
            rest = &rest[next.len_utf8()..];
            match next {
                '<' => self.made.push_str("&lt;"),
                '>' => self.made.push_str("&gt;"),
                '&' => self.made.push_str("&amp;"),
                '\t' => self.made.push(' '),
                next if next.is_control() => continue,
                next => self.made.push(next),
            }
            self.count += 1;
        }
    }

    /// Takes the last line back.
    fn drop_line(&mut self) {
        self.made.truncate(self.last.0);
        self.open = std::mem::take(&mut self.last.1);
    }

    /// How much of `rest` is a tag, which is written where it is one of the three and else left out; none for text.
    fn tag(&mut self, rest: &str) -> Option<usize> {
        // no tag is longer, and so a line of nothing but `<` is looked at once
        let end = rest.bytes().take(200).position(|byte| byte == b'>')?;
        let inside = &rest[1..end];
        let (is_end, name) = inside.strip_prefix('/').map_or((false, inside), |name| (true, name));
        let name = name
            .trim()
            .split([' ', '.', '\t', '='])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match name.as_str() {
            "b" | "i" | "u" => {
                let tag = name.chars().next()?;
                if !is_end {
                    if !self.open.contains(&tag) {
                        self.open.push(tag);
                        let _ = write!(self.made, "<{tag}>");
                    }
                } else if let Some(from) = self.open.iter().position(|one| *one == tag) {
                    // those within it end with it, and go on
                    let within = self.open.split_off(from);
                    within
                        .iter()
                        .rev()
                        .for_each(|tag| self.made.push_str(&format!("</{tag}>")));
                    for tag in within.into_iter().skip(1) {
                        let _ = write!(self.made, "<{tag}>");
                        self.open.push(tag);
                    }
                }
                Some(end + 1)
            }
            // what players know and is not shown here: a color, a class, who speaks, a language, how a word is said
            "font" | "c" | "v" | "lang" | "ruby" | "rt" => Some(end + 1),
            // when the next word of a line is sung
            _ if !is_end && inside.contains(':') && time(inside).is_some() => Some(end + 1),
            _ => None,
        }
    }

    /// `{\an8}` and its like of ASS, of which the place is kept.
    fn overrides(&mut self, rest: &str) -> Option<usize> {
        let end = rest.bytes().take(200).position(|byte| byte == b'}')?;
        let inside = rest[1..end].strip_prefix('\\')?;
        for said in inside.split('\\') {
            let place = said
                .trim()
                .strip_prefix("an")
                .and_then(|number| number.parse::<u8>().ok());
            self.place = self.place.or(place.filter(|place| (1..=9).contains(place)));
        }
        Some(end + 1)
    }

    /// A character by its name, as WebVTT and some files of SubRip have it.
    fn named(&mut self, rest: &str) -> Option<usize> {
        const NAMES: &[(&str, &str)] = &[
            ("&amp;", "&amp;"),
            ("&lt;", "&lt;"),
            ("&gt;", "&gt;"),
            ("&nbsp;", "\u{a0}"),
            ("&lrm;", "\u{200e}"),
            ("&rlm;", "\u{200f}"),
        ];
        let (name, made) = NAMES.iter().find(|(name, _)| rest.starts_with(name))?;
        self.made.push_str(made);
        self.count += 1;
        Some(name.len())
    }

    /// The text with every tag ended, empty where it says nothing; and the settings of its place.
    fn finish(mut self) -> (String, Option<String>) {
        while let Some(tag) = self.open.pop() {
            let _ = write!(self.made, "</{tag}>");
        }
        let place = self.place.filter(|place| *place != 2).map(|place| {
            let line = match place {
                7..=9 => "line:0",
                4..=6 => "line:50%",
                _ => "",
            };
            let side = match place % 3 {
                1 => "position:5% align:start",
                0 => "position:95% align:end",
                _ => "",
            };
            [line, side].join(" ").trim().to_string()
        });
        let is_said = self.count > 0 && self.made.chars().any(|c| !c.is_whitespace());
        (if is_said { self.made } else { String::new() }, place)
    }
}

// ---- WebVTT ----

fn written(cues: &[Cue]) -> String {
    let mut made = String::from("WEBVTT\n");
    let clock = |ms: u64| {
        let (seconds, ms) = (ms / 1000, ms % 1000);
        format!(
            "{:02}:{:02}:{:02}.{ms:03}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    };
    for cue in cues {
        let _ = write!(made, "\n{} --> {}", clock(cue.start), clock(cue.end));
        if !cue.place.is_empty() {
            let _ = write!(made, " {}", cue.place);
        }
        let _ = write!(made, "\n{}\n", cue.text);
    }
    made
}

#[cfg(test)]
#[path = "subtitle_tests.rs"]
mod tests;
