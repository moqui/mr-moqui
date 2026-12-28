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

//! RTF (plans/archive/Document-Reading.md): the one place where its groups, words and characters are told apart, for the text
//! read here and for a page (`markup::rtf`). Destinations, fields' instructions, pictures and objects are no text.

use std::collections::HashMap;

use encoding_rs::{Encoding, WINDOWS_1252};

use super::markup::word::shown_sign;
use super::{json, Document, Result};

/// How deep groups may be in each other.
const DEEPEST: usize = 128;
/// The longest name of a font that is kept.
const FONT_NAME: usize = 100;

pub(super) enum Item<'a> {
    Open,
    Close,
    /// The destination that is named next is one that a reader may not know, and leaves out then.
    Star,
    Word(&'a str, Option<i32>),
    Text(&'a str),
    /// A sign of a font that has no letters, or of the private places of any.
    Sign {
        font: &'a str,
        sign: char,
    },
    Binary(&'a [u8]),
    /// The text that follows may be wrong, as its code page is none that is known. Told once.
    Guessed,
}

/// How the bytes of a text are written.
#[derive(Clone, Copy)]
enum Written {
    As(&'static Encoding),
    Signs,
    Unknown,
}

#[derive(Default)]
struct Font {
    name: String,
    written: Option<Written>,
}

/// What a group has of its own, and those in it until they say otherwise.
#[derive(Clone, Copy)]
struct Group {
    /// How many characters stand for a `\u` in programs that do not know it.
    fallback: usize,
    /// None is the usual one.
    font: Option<i32>,
    is_font_table: bool,
}

/// The text between two words, and what it is written as.
struct Coded {
    page: Written,
    fonts: HashMap<i32, Font>,
    usual: Option<i32>,
    group: Group,
    bytes: Vec<u8>,
    /// The first half of a character whose second half comes next.
    high: Option<u32>,
    guessed: bool,
}

fn code_page(number: i32) -> Written {
    let label = match number {
        1252 => return Written::As(WINDOWS_1252),
        866 => "ibm866",
        874 => "windows-874",
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        1250..=1258 => &format!("windows-{number}"),
        10_000 => "macintosh",
        10_007 => "x-mac-cyrillic",
        20_866 => "koi8-r",
        65_001 => "utf-8",
        _ => return Written::Unknown,
    };
    Encoding::for_label(label.as_bytes()).map_or(Written::Unknown, Written::As)
}

/// What a font's character set says of its text; none is that of the file.
fn character_set(number: i32) -> Option<Written> {
    Some(code_page(match number {
        0 => 1252,
        1 => return None,
        2 => return Some(Written::Signs),
        77 => 10_000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        other => other,
    }))
}

/// The character a word stands for.
fn character(word: &str) -> Option<&'static str> {
    Some(match word {
        "emdash" => "\u{2014}",
        "endash" => "\u{2013}",
        "lquote" => "\u{2018}",
        "rquote" => "\u{2019}",
        "ldblquote" => "\u{201c}",
        "rdblquote" => "\u{201d}",
        "bullet" => "\u{2022}",
        "emspace" | "enspace" | "qmspace" => " ",
        "zwj" => "\u{200d}",
        "zwnj" => "\u{200c}",
        _ => return None,
    })
}

const NOTHING: Result = Ok(());

impl Coded {
    fn font(&self) -> Option<&Font> {
        self.fonts.get(&self.group.font.or(self.usual)?)
    }

    /// The font that the font table is at.
    fn listed(&mut self) -> Option<&mut Font> {
        let id = self.group.font.filter(|_| self.group.is_font_table)?;
        Some(self.fonts.entry(id).or_default())
    }

    /// Give the text so far.
    fn flush(&mut self, each: &mut dyn FnMut(Item<'_>) -> Result) -> Result {
        if self.high.take().is_some() {
            each(Item::Text("\u{fffd}"))?;
        }
        if self.bytes.is_empty() {
            return NOTHING;
        }
        let bytes = std::mem::take(&mut self.bytes);
        if self.group.is_font_table {
            if let Some(font) = self.listed() {
                let room = FONT_NAME.saturating_sub(font.name.len());
                let name = bytes.iter().filter(|byte| byte.is_ascii() && **byte != b';');
                font.name.extend(name.take(room).map(|byte| char::from(*byte)));
            }
            return NOTHING;
        }
        let font = self.font();
        let written = font.and_then(|font| font.written).unwrap_or(self.page);
        let given = match (written, std::str::from_utf8(&bytes)) {
            (Written::Signs, _) => {
                let font = font.map_or("", |font| font.name.as_str());
                WINDOWS_1252
                    .decode_without_bom_handling(&bytes)
                    .0
                    .chars()
                    .try_for_each(|sign| {
                        if sign.is_whitespace() || sign.is_control() {
                            each(Item::Text(sign.encode_utf8(&mut [0; 4])))
                        } else {
                            each(Item::Sign { font, sign })
                        }
                    })
            }
            (_, Ok(text)) if bytes.is_ascii() => each(Item::Text(text)),
            (written, _) => {
                let known = if let Written::As(known) = written {
                    Some(known)
                } else {
                    None
                };
                let (text, lost) = known.unwrap_or(WINDOWS_1252).decode_without_bom_handling(&bytes);
                if (lost || known.is_none()) && !std::mem::replace(&mut self.guessed, true) {
                    each(Item::Guessed)?;
                }
                each(Item::Text(&text))
            }
        };
        self.bytes = bytes;
        self.bytes.clear();
        given
    }

    /// A character by its number, where one past the first plane is in two halves.
    fn numbered(&mut self, number: i32, each: &mut dyn FnMut(Item<'_>) -> Result) -> Result {
        if !self.bytes.is_empty() {
            self.flush(each)?;
        }
        let number = if number < 0 {
            number.saturating_add(0x1_0000)
        } else {
            number
        };
        let code = u32::try_from(number).map_err(|_| "malformed")?;
        let code = match (self.high.take(), code) {
            (Some(high), 0xdc00..=0xdfff) => 0x1_0000 + ((high - 0xd800) << 10) + (code - 0xdc00),
            (high, _) => {
                if high.is_some() {
                    each(Item::Text("\u{fffd}"))?;
                }
                if matches!(code, 0xd800..=0xdbff) {
                    self.high = Some(code);
                    return NOTHING;
                }
                code
            }
        };
        let sign = char::from_u32(code).unwrap_or('\u{fffd}');
        if self.group.is_font_table {
            NOTHING
        } else if matches!(code, 0xe000..=0xf8ff) {
            let font = self.font().map_or("", |font| font.name.as_str());
            each(Item::Sign { font, sign })
        } else {
            each(Item::Text(sign.encode_utf8(&mut [0; 4])))
        }
    }
}

/// Go through the file. The groups are given as they are, and all characters as text, whatever way they are written.
pub(super) fn walk(
    bytes: &[u8],
    doc: &mut Document,
    mut each: impl FnMut(&mut Document, Item<'_>) -> Result,
) -> Result {
    if !bytes.starts_with(br"{\rtf") {
        return Err("malformed");
    }
    let mut coded = Coded {
        page: Written::As(WINDOWS_1252),
        fonts: HashMap::new(),
        usual: None,
        group: Group {
            fallback: 1,
            font: None,
            is_font_table: false,
        },
        bytes: Vec::new(),
        high: None,
        guessed: false,
    };
    let mut groups = Vec::new();
    let (mut i, mut skip) = (0, 0usize);
    while let Some(&byte) = bytes.get(i) {
        doc.check()?;
        let mut each = |item: Item<'_>| each(doc, item);
        i += 1;
        match byte {
            b'{' => {
                coded.flush(&mut each)?;
                if groups.len() >= DEEPEST {
                    return Err("limit");
                }
                skip = 0;
                groups.push(coded.group);
                each(Item::Open)?;
            }
            b'}' => {
                coded.flush(&mut each)?;
                skip = 0;
                coded.group = groups.pop().ok_or("malformed")?;
                each(Item::Close)?;
                if groups.is_empty() {
                    let is_all = bytes[i..].iter().all(|byte| byte.is_ascii_whitespace() || *byte == 0);
                    return if is_all { NOTHING } else { Err("malformed") };
                }
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let &next = bytes.get(i).ok_or("malformed")?;
                if next.is_ascii_alphabetic() {
                    let word = word_at(bytes, &mut i);
                    word_of(word, bytes, &mut i, &mut skip, &mut coded, &mut each)?;
                    continue;
                }
                i += 1;
                match next {
                    b'*' => {
                        coded.flush(&mut each)?;
                        coded.group.is_font_table = false;
                        each(Item::Star)?;
                    }
                    // Apple's programs end a paragraph like this
                    b'\r' | b'\n' => {
                        coded.flush(&mut each)?;
                        skip = 0;
                        each(Item::Word("par", None))?;
                    }
                    b'\t' => {
                        coded.flush(&mut each)?;
                        each(Item::Word("tab", None))?;
                    }
                    b'{' | b'}' | b'\\' | b'_' if skip == 0 => {
                        // a hyphen that no line ends at
                        coded.bytes.push(if next == b'_' { b'-' } else { next });
                    }
                    b'~' if skip == 0 => {
                        coded.flush(&mut each)?;
                        each(Item::Text("\u{a0}"))?;
                    }
                    b'\'' => {
                        let hex = bytes.get(i..i + 2).ok_or("malformed")?;
                        let hex = std::str::from_utf8(hex).map_err(|_| "malformed")?;
                        let byte = u8::from_str_radix(hex, 16).map_err(|_| "malformed")?;
                        i += 2;
                        if skip == 0 {
                            coded.bytes.push(byte);
                        }
                        skip = skip.saturating_sub(1);
                    }
                    b'{' | b'}' | b'\\' | b'_' | b'~' => skip -= 1,
                    _ => {}
                }
            }
            _ => {
                let end = bytes[i..]
                    .iter()
                    .position(|byte| matches!(byte, b'{' | b'}' | b'\\' | b'\r' | b'\n'));
                let end = end.map_or(bytes.len(), |end| i + end);
                let text = &bytes[i - 1..end];
                let left_out = skip.min(text.len());
                skip -= left_out;
                coded.bytes.extend_from_slice(&text[left_out..]);
                i = end;
            }
        }
    }
    Err("malformed")
}

/// The word that begins at `i`, with its number and the space that ends it.
fn word_at<'a>(bytes: &'a [u8], i: &mut usize) -> (&'a str, Option<i32>) {
    let run = |from: usize, is_of: fn(&u8) -> bool| from + bytes[from..].iter().take_while(|byte| is_of(byte)).count();
    let start = *i;
    let mut end = run(start, u8::is_ascii_alphabetic);
    let word = std::str::from_utf8(&bytes[start..end]).unwrap_or_default();
    let digits = end + usize::from(bytes.get(end) == Some(&b'-'));
    let last = run(digits, u8::is_ascii_digit);
    let mut number = None;
    if last > digits {
        let sign = if digits > end { -1 } else { 1 };
        // one that no program writes is as large as one can be
        let size = bytes[digits..last].iter().fold(0i32, |size, digit| {
            size.saturating_mul(10).saturating_add(i32::from(digit - b'0'))
        });
        number = Some(sign * size);
        end = last;
    }
    *i = end + usize::from(bytes.get(end) == Some(&b' '));
    (word, number)
}

/// A word: one that says how the text is written is done here, and any other is given.
fn word_of(
    (word, number): (&str, Option<i32>),
    bytes: &[u8],
    i: &mut usize,
    skip: &mut usize,
    coded: &mut Coded,
    each: &mut dyn FnMut(Item<'_>) -> Result,
) -> Result {
    if word == "u" {
        coded.numbered(number.ok_or("malformed")?, each)?;
        *skip = coded.group.fallback;
        return NOTHING;
    }
    if word == "uc" {
        let count = number.and_then(|count| usize::try_from(count).ok());
        coded.group.fallback = count.filter(|count| *count <= 16).ok_or("malformed")?;
        return NOTHING;
    }
    if let Some(text) = character(word) {
        if *skip > 0 {
            *skip -= 1;
            return NOTHING;
        }
        coded.flush(each)?;
        return each(Item::Text(text));
    }
    coded.flush(each)?;
    *skip = 0;
    match word {
        "bin" => {
            let size = usize::try_from(number.ok_or("malformed")?).map_err(|_| "malformed")?;
            let end = i.checked_add(size).ok_or("malformed")?;
            let data = bytes.get(*i..end).ok_or("malformed")?;
            *i = end;
            return each(Item::Binary(data));
        }
        "f" => coded.group.font = number,
        "plain" => coded.group.font = None,
        "deff" => coded.usual = number,
        "fonttbl" => coded.group.is_font_table = true,
        "fcharset" => {
            if let (Some(font), Some(number)) = (coded.listed(), number) {
                font.written = character_set(number);
            }
        }
        "cpg" => {
            if let (Some(font), Some(number)) = (coded.listed(), number) {
                font.written = Some(code_page(number));
            }
        }
        "ansicpg" => coded.page = code_page(number.unwrap_or(1252)),
        "mac" => coded.page = code_page(10_000),
        "pc" | "pca" => coded.page = Written::Unknown,
        _ => {}
    }
    each(Item::Word(word, number))
}

/// Whether a group that begins with this word is none of the text, and has nothing of it, whoever reads it.
pub(super) fn is_aside(word: &str) -> bool {
    matches!(
        word,
        "fonttbl" | "colortbl" | "filetbl" | "revtbl" | "rsidtbl" | "ftnsep" | "ftnsepc" | "ftncn" | "aftnsep"
            | "aftnsepc" | "aftncn" | "xe" | "tc" | "tcn" | "datastore" | "xmlopen" | "xmlclose" | "objdata"
            // the same thing again, for programs that do not know the way it is given before
            | "nonshppict" | "nonesttables" | "shprslt" | "mmathPict"
    )
}

/// Whether a group that begins with this word is text also where [`Item::Star`] comes before it.
pub(super) fn is_shown_with_star(word: &str) -> bool {
    matches!(word, "shppict" | "nesttableprops" | "moMath" | "moMathPara")
}

/// Whether a group has the properties of a part of an equation: `mfPr`.
pub(super) fn is_equation_property(word: &str) -> bool {
    word.starts_with('m') && word.ends_with("Pr")
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Text,
    /// A drawn shape, which may have a text box.
    Shape,
    Aside,
}

#[derive(Clone, Copy, Default)]
struct State {
    place: Place,
    is_hidden: bool,
    is_deleted: bool,
}

/// The text without its form.
#[derive(Default)]
struct Plain {
    state: State,
    /// What each group that is open is in, and whether it is a text box.
    groups: Vec<(State, bool)>,
    is_starred: bool,
    text: String,
    /// The texts that a text box is within.
    around: Vec<String>,
    index: usize,
}

/// The refusal that ends a read whose document takes no more.
const FULL: &str = "full";

impl Plain {
    fn item(&mut self, doc: &mut Document, item: Item<'_>) -> Result {
        let is_starred = std::mem::take(&mut self.is_starred);
        match item {
            Item::Open => self.groups.push((self.state, false)),
            Item::Close => {
                let (state, is_box) = self.groups.pop().unwrap_or_default();
                if is_box {
                    self.paragraph(doc)?;
                    self.text = self.around.pop().unwrap_or_default();
                }
                self.state = state;
            }
            Item::Star => self.is_starred = true,
            Item::Word(word, number) => return self.word(doc, word, number, is_starred),
            Item::Text(text) => self.push(text),
            Item::Sign { font, sign } => {
                // a sign of no known font is as it was typed, but one that only the font can draw
                let is_private = matches!(sign, '\u{e000}'..='\u{f8ff}');
                if let Some(sign) = shown_sign(font, sign).or((!is_private).then_some(sign)) {
                    self.push(sign.encode_utf8(&mut [0; 4]));
                }
            }
            Item::Binary(_) => doc.warn("Embedded binary omitted"),
            Item::Guessed => doc.warn("Unsupported code page read as Windows-1252"),
        }
        Ok(())
    }

    fn push(&mut self, text: &str) {
        let state = self.state;
        if state.place == Place::Text && !state.is_hidden && !state.is_deleted {
            self.text.push_str(text);
        }
    }

    fn word(&mut self, doc: &mut Document, word: &str, number: Option<i32>, is_starred: bool) -> Result {
        if self.state.place == Place::Aside {
            return Ok(());
        }
        let is_on = number != Some(0);
        match word {
            "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr" | "footerf"
            | "footnote" => {
                doc.warn("Headers, footers and note parts were omitted");
                self.state.place = Place::Aside;
            }
            "shpinst" | "do" => self.state.place = Place::Shape,
            "shptxt" | "dptxbxtext" if self.state.place == Place::Shape => {
                self.state = State::default();
                self.around.push(std::mem::take(&mut self.text));
                if let Some((_, is_box)) = self.groups.last_mut() {
                    *is_box = true;
                }
            }
            "info" | "stylesheet" | "pict" | "object" | "fldinst" | "listtable" | "listoverridetable"
            | "annotation" => {
                self.state.place = Place::Aside;
            }
            _ if is_aside(word) || is_equation_property(word) || (is_starred && !is_shown_with_star(word)) => {
                self.state.place = Place::Aside;
            }
            "plain" => (self.state.is_hidden, self.state.is_deleted) = (false, false),
            "v" => self.state.is_hidden = is_on,
            "deleted" => self.state.is_deleted = is_on,
            "line" | "row" | "nestrow" => self.push("\n"),
            "page" | "column" if !self.text.is_empty() => self.push("\n"),
            "tab" | "cell" | "nestcell" => self.push("\t"),
            "par" | "sect" if self.state.place == Place::Text => self.paragraph(doc)?,
            _ => {}
        }
        Ok(())
    }

    fn paragraph(&mut self, doc: &mut Document) -> Result {
        if self.text.is_empty() {
            return Ok(());
        }
        self.index += 1;
        let text = std::mem::take(&mut self.text);
        if doc.text(json!({"paragraphs": [self.index, self.index]}), &text) {
            Ok(())
        } else {
            Err(FULL)
        }
    }
}

pub(super) fn read(bytes: &[u8], doc: &mut Document) -> Result {
    let mut plain = Plain::default();
    match walk(bytes, doc, |doc, item| plain.item(doc, item)).and_then(|()| plain.paragraph(doc)) {
        Err(FULL) => return Ok(()),
        read => read?,
    }
    if doc.info {
        doc.outline.push(json!({"paragraphs": plain.index}));
    }
    Ok(())
}
