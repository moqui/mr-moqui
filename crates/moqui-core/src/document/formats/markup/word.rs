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

//! What Word writes the same way in its DOCX and in its RTF files, for a page: the fields, with their links, and the signs of
//! the fonts that have no letters.

use std::rc::Rc;

use super::address;

/// The fields that are open, one in the other.
#[derive(Default)]
pub(super) struct Fields(Vec<Field>);

/// A field: what it is told to show, and what it shows.
#[derive(Default)]
struct Field {
    instruction: String,
    /// Whether what follows is what it shows.
    shows: bool,
    /// Whether the text at this place is not one of the page: a field's instruction, or a table of contents.
    hides: bool,
    link: Option<Rc<str>>,
    /// Whether it is one for a sign, which is shown.
    is_sign: bool,
}

impl Fields {
    pub fn begin(&mut self, instruction: String) {
        self.0.push(Field {
            instruction,
            hides: true,
            ..Field::default()
        });
    }

    /// More of the instruction of the field that began last.
    pub fn write(&mut self, instruction: &str) {
        if let Some(field) = self.0.last_mut().filter(|field| !field.shows) {
            field.instruction.push_str(instruction);
        }
    }

    /// What follows is what the field shows. The instruction is looked at once, however often this is said.
    pub fn show(&mut self) {
        let Some(mut field) = self.0.pop_if(|field| !field.shows) else {
            return;
        };
        let around = self.0.last();
        field.shows = true;
        field.hides = around.is_some_and(|field| field.hides) || field.is("TOC");
        field.link = match field.address() {
            Some(to) => Some(address(&to)),
            None => around.and_then(|field| field.link.clone()),
        };
        self.0.push(field);
    }

    pub fn end(&mut self) {
        self.0.pop();
    }

    pub fn hide(&self) -> bool {
        self.0.last().is_some_and(|field| field.hides)
    }

    pub fn link(&self) -> Option<Rc<str>> {
        self.0.last().and_then(|field| field.link.clone())
    }

    /// Whether the instruction is whole, or there is no field.
    pub fn is_told(&self) -> bool {
        self.0.last().is_none_or(|field| field.shows)
    }

    /// Whether the field that began last is one for a sign, which is shown already.
    pub fn is_sign(&self) -> bool {
        self.0.last().is_some_and(|field| field.is_sign)
    }

    /// The font and the sign that the field that began last shows, when it is for one: `SYMBOL 183 \f "Symbol"`. What an
    /// RTF file has of it beside that is for programs that do not know the field.
    pub fn sign(&mut self) -> Option<(String, char)> {
        let field = self.0.last_mut().filter(|field| field.is("SYMBOL"))?;
        field.is_sign = true;
        let mut rest = field.instruction.trim_start().get("SYMBOL".len()..)?;
        let (mut sign, mut font) = (None, String::new());
        let mut is_font = false;
        while let Some((word, after)) = word_of(rest) {
            rest = after;
            if std::mem::take(&mut is_font) {
                font = word;
            } else if word.eq_ignore_ascii_case("\\f") {
                is_font = true;
            } else if sign.is_none() {
                sign = match word.to_ascii_lowercase().strip_prefix("0x") {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => word.parse().ok(),
                };
            }
        }
        Some((font, char::from_u32(sign?)?))
    }
}

impl Field {
    fn is(&self, name: &str) -> bool {
        let first = self.instruction.split_whitespace().next();
        first.is_some_and(|first| first.eq_ignore_ascii_case(name))
    }

    /// Where it links to, when it is a link: `HYPERLINK "address" \l "place"`.
    fn address(&self) -> Option<String> {
        if !self.is("HYPERLINK") {
            return None;
        }
        let mut rest = self.instruction.trim_start().get("HYPERLINK".len()..)?;
        let (mut to, mut near) = (String::new(), String::new());
        let mut before = None;
        while let Some((word, after)) = word_of(rest) {
            rest = after;
            if word.starts_with('\\') && word.len() == 2 {
                before = word.chars().nth(1);
                continue;
            }
            match before.take() {
                Some('l') => near = word,
                // the text that is shown over it, and the window
                Some('o' | 't') => {}
                _ if to.is_empty() => to = word,
                _ => {}
            }
        }
        Some(joined(&to, &near))
    }
}

pub(super) fn joined(to: &str, near: &str) -> String {
    if near.is_empty() || to.contains('#') {
        return to.to_string();
    }
    format!("{to}#{near}")
}

/// The first word of a field's instruction, one in quotes whole, and what follows it.
fn word_of(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let first = text.chars().next()?;
    if !matches!(first, '"' | '\u{201c}' | '\u{201d}') {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        return Some((text[..end].to_string(), &text[end..]));
    }
    let mut word = String::new();
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => {
                word.push(c);
                escaped = false;
            }
            '\\' => escaped = true,
            '"' | '\u{201c}' | '\u{201d}' => return Some((word, &text[at + c.len_utf8()..])),
            c => word.push(c),
        }
    }
    Some((word, ""))
}

/// A sign of a font as a sign that any font has. The fonts of signs alone are placed from U+F000 on.
pub(in crate::document::formats) fn shown_sign(font: &str, sign: char) -> Option<char> {
    let place = match u32::from(sign) {
        code @ 0xf000..=0xf0ff => code - 0xf000,
        code @ 0x20..=0xff => code,
        0xe000..=0xefff | 0xf100..=0xf8ff | 0..=0x1f => return None,
        _ => return Some(sign),
    };
    // that font has the digits and the signs between them where any other has them
    let is_common = |sign: &char| sign.is_ascii_digit() || "!%&()+,./:;<=>?[]_{|}".contains(*sign);
    if let Some(sign) = char::from_u32(place).filter(|sign| font.eq_ignore_ascii_case("symbol") && is_common(sign)) {
        return Some(sign);
    }
    let known: &[(u32, char)] = match font.to_ascii_lowercase().as_str() {
        "wingdings" => &[
            (0x6c, '●'),
            (0x6e, '■'),
            (0x6f, '☐'),
            (0x71, '☐'),
            (0x76, '❖'),
            (0x9f, '•'),
            (0xa7, '▪'),
            (0xa8, '☐'),
            (0xd8, '➢'),
            (0xdf, '←'),
            (0xe0, '→'),
            (0xe1, '↑'),
            (0xe2, '↓'),
            (0xe8, '➔'),
            (0xf0, '⇨'),
            (0xfb, '✗'),
            (0xfc, '✓'),
            (0xfd, '☒'),
            (0xfe, '☑'),
        ],
        "wingdings 2" => &[
            (0x4f, '✗'),
            (0x50, '✓'),
            (0x51, '☒'),
            (0x52, '☑'),
            (0x53, '☒'),
            (0x54, '☒'),
            (0xa3, '☐'),
        ],
        "symbol" => &[
            (0x61, 'α'),
            (0x62, 'β'),
            (0x64, 'δ'),
            (0x6c, 'λ'),
            (0x6d, 'μ'),
            (0x70, 'π'),
            (0x73, 'σ'),
            (0x44, 'Δ'),
            (0x53, 'Σ'),
            (0x57, 'Ω'),
            (0xa3, '≤'),
            (0xae, '→'),
            (0xb0, '°'),
            (0xb1, '±'),
            (0xb3, '≥'),
            (0xb4, '×'),
            (0xb7, '•'),
            (0xb9, '≠'),
            (0xbb, '≈'),
            (0xd2, '®'),
            (0xd3, '©'),
            (0xd4, '™'),
        ],
        "webdings" | "wingdings 3" => &[],
        // a font of letters
        _ if u32::from(sign) < 0xf000 => return Some(sign),
        _ => &[],
    };
    known.iter().find(|(at, _)| *at == place).map(|(_, sign)| *sign)
}
