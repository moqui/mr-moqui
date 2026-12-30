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

//! How much a page of a book may come to once it is shown.
//!
//! Some small things grow when a browser lays them out or draws them: what is named again each time, lengths, what is written before
//! every element, rules times elements. A browser does it all on one thread, in Firefox the one of the whole application, and nothing
//! stops it. So each thing that grows has a limit here ([`docs/interfaces/Books.md`], Limits), far above what books have.
//!
//! - **Styles** ([`value`], [`super::selectors`]): what may be is named, and the rest goes to its plain form. Properties, functions, words and
//!   selectors are those that books use, numbers are held to a range, lists and words are so many. What is over is not written.
//! - **What is deep in each other** ([`super::looks`]): tables and other boxes of their own kind, text that is turned about, first lines.
//! - **Drawings** ([`Page::links`]): each time that one part of a drawing names another counts for all that is in that one. What is over
//!   loses the name.
//! - **The page** ([`Page::settle`]): its elements and how deep they go, the places of its tables, its rules times its elements, and
//!   a few kinds of text. One that is over is refused ([`Fault::TooComplicated`]).
//!
//! The reader's page (`js/WebrootBookBounds.js`) has the same limits, by the same steps, for a page that did not come by here. What only a
//! layout tells, how tall a page is and how much of it lies one on another, it finds by itself.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::looks::{self, Looks};
use super::selectors::{past_string, split, Index};
use super::tree::{Element, Space, Tree, What};
use super::Fault;

/// The elements of a page, and how deep they go.
const MOST_ELEMENTS: usize = 25_000;
pub(super) const MOST_DEPTH: usize = 60;
/// The rules times the elements.
const MOST_MATCHES: u64 = 40_000_000;
/// What a page draws by names, in elements: see [`Page::links`].
const MOST_DRAWN: u64 = 30_000;
const MOST_LINKS_DEEP: u32 = 16;
/// The points of all lines of a drawing and of a page: a map of the world has some 85,000. Then those from which on the lines of more than
/// [`LONG_LINE`] points are thin, and the most that are in dashes.
pub(super) const MOST_LINES_DRAWN: u64 = 100_000;
pub(super) const MOST_LINES_OF_ALL: u64 = 150_000;
pub(super) const MOST_LINES_WIDE: u64 = 20_000;
pub(super) const MOST_LINES_DASHED: u64 = 2000;
const LONG_LINE: u64 = 300;
/// What the outline of a letter counts as.
const LINES_OF_LETTER: u64 = 5;
const THIN_LINE: &str = "stroke-width:1px!important;vector-effect:non-scaling-stroke!important;";
/// The looks at a selector for an element.
const MOST_LOOKS: u64 = 5_000_000;
/// The places of a table, its columns, and the places of what a style makes a table.
const MOST_CELLS: u64 = 400_000;
const MOST_PLACES: u64 = 5_000_000;
const MOST_COLUMNS: u64 = 1000;
/// The characters of a page, those within drawings, its lines, its marks of direction, those of one word and those on one letter.
const MOST_TEXT: usize = 3_000_000;
const MOST_DRAWN_TEXT: usize = 20_000;
const MOST_LINES: usize = 100_000;
const MOST_TURNS: usize = 2000;
const MOST_TURNED: usize = 20;
const MOST_WORD: usize = 20_000;
const MOST_ACCENTS: usize = 200;

/// The properties of styles that stay, without what a browser's maker puts before one. Those of columns, grids, motion, layers of their own
/// and blending are not here: a few words of them are much work, and a page of a book has the reader's columns.
pub(super) const PROPERTIES: &str = "alignment-baseline background background-clip background-color background-image background-origin background-position \
    background-repeat background-size baseline-shift block-size border border-block border-block-end border-block-start \
    border-bottom border-bottom-color border-bottom-left-radius border-bottom-right-radius border-bottom-style \
    border-bottom-width border-collapse border-color border-inline border-inline-end border-inline-end-color \
    border-inline-end-style border-inline-end-width border-inline-start border-inline-start-color border-inline-start-style \
    border-inline-start-width border-left border-left-color border-left-style border-left-width border-radius border-right \
    border-right-color border-right-style border-right-width border-spacing border-style border-top border-top-color \
    border-top-left-radius border-top-right-radius border-top-style border-top-width border-width bottom box-decoration-break \
    box-shadow box-sizing break-after break-before break-inside caption-side clear clip clip-path clip-rule color \
    color-interpolation color-interpolation-filters color-scheme content counter-increment counter-reset counter-set cursor cx cy \
    direction display dominant-baseline empty-cells fill fill-opacity fill-rule filter float flood-color flood-opacity font \
    font-family font-feature-settings font-kerning font-language-override font-optical-sizing font-size font-size-adjust \
    font-stretch font-style font-synthesis font-variant font-variant-alternates font-variant-caps font-variant-east-asian \
    font-variant-ligatures font-variant-numeric font-variant-position font-variation-settings font-weight hanging-punctuation \
    height hyphenate-character hyphens image-rendering inline-size inset inset-block inset-block-end inset-block-start \
    inset-inline inset-inline-end inset-inline-start left letter-spacing lighting-color line-break line-height list-style \
    list-style-image list-style-position list-style-type margin margin-block margin-block-end margin-block-start margin-bottom \
    margin-inline margin-inline-end margin-inline-start margin-left margin-right margin-top marker marker-end marker-mid \
    marker-start mask max-block-size max-height max-inline-size max-width min-block-size min-height min-inline-size min-width \
    object-fit object-position opacity orphans outline outline-color outline-offset outline-style outline-width overflow \
    overflow-wrap overflow-x overflow-y padding padding-block padding-block-end padding-block-start padding-bottom padding-inline \
    padding-inline-end padding-inline-start padding-left padding-right padding-top page-break-after page-break-before \
    page-break-inside paint-order pointer-events position quotes r right ruby-align ruby-position rx ry shape-rendering \
    stop-color stop-opacity stroke stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin stroke-miterlimit \
    stroke-opacity stroke-width tab-size table-layout text-align text-align-last text-anchor text-combine text-combine-upright \
    text-decoration text-decoration-color text-decoration-line text-decoration-skip-ink text-decoration-style \
    text-decoration-thickness text-emphasis text-emphasis-color text-emphasis-position text-emphasis-style text-fill-color \
    text-indent text-justify text-orientation text-overflow text-rendering text-shadow text-stroke text-stroke-color \
    text-stroke-width text-transform text-underline-offset text-underline-position top transform transform-box transform-origin \
    unicode-bidi user-select vector-effect vertical-align visibility white-space widows width word-break word-spacing word-wrap \
    writing-mode x y z-index ascent-override descent-override font-display line-gap-override size-adjust src unicode-range \
    additive-symbols fallback negative pad prefix range suffix symbols system";

/// The words that a property may have, of those where another one is more work than it looks: each with a colon, and its words after it.
pub(super) const WORDS: &str = "display: block inline inline-block list-item none table inline-table table-row-group table-header-group \
    table-footer-group table-row table-cell table-column-group table-column table-caption \
    float: left right none inline-start inline-end \
    position: static relative absolute fixed \
    width: auto none height: auto none min-width: auto none min-height: auto none max-width: auto none max-height: auto none \
    inline-size: auto none block-size: auto none min-inline-size: auto none min-block-size: auto none max-inline-size: auto none \
    max-block-size: auto none \
    background-size: auto contain cover";

/// The heights that are of what is around an element: in percent they stay for pictures, and where a page has a size of its own.
const HEIGHTS: &[&str] = &[
    "height",
    "min-height",
    "max-height",
    "block-size",
    "min-block-size",
    "max-block-size",
];

/// The functions that a value may have.
pub(super) const FUNCTIONS: &str = "abs annotation atan2 attr calc character-variant circle clamp color color-mix counter counters cos ellipse format hsl hsla \
    hwb inset lab lch light-dark linear-gradient local matrix max min mod oklab oklch ornaments path polygon radial-gradient rect \
    rem rgb rgba rotate round scale scalex scaley sign sin skew skewx skewy styleset stylistic swash symbols tan tech translate \
    translatex translatey url xywh";

/// `name` without what a browser's maker puts before it.
fn plain(name: &str) -> &str {
    ["-webkit-", "-moz-", "-ms-", "-o-", "-epub-"]
        .iter()
        .find_map(|maker| name.strip_prefix(maker))
        .unwrap_or(name)
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'\\') || byte >= 0x80
}

/// What a value is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Scope {
    /// A part of a drawing.
    pub(super) in_drawing: bool,
    /// A page of a fixed layout: some are drawn twenty times as large and made small again.
    pub(super) is_fixed: bool,
    /// Pictures alone.
    pub(super) is_picture: bool,
}

/// Whether an element is one that shows a picture.
pub(super) fn is_picture(name: &str) -> bool {
    matches!(name, "img" | "svg" | "image")
}

/// The least that a size of a ground has in `unit`: it is drawn as often as it has room. None for a unit that goes by the letters, which may
/// be of any size themselves.
fn least_of(unit: &str) -> Option<f64> {
    Some(match unit {
        "px" | "q" => 4.0,
        "pt" => 3.0,
        "pc" => 0.25,
        "in" => 0.05,
        "cm" => 0.1,
        "mm" | "%" | "vw" | "vh" | "vmin" | "vmax" | "vi" | "vb" => 1.0,
        _ => return None,
    })
}

/// The largest number of `unit` that a property has.
fn most_of(property: &str, unit: &str, scope: Scope, is_under: bool) -> f64 {
    let Scope {
        in_drawing, is_fixed, ..
    } = scope;
    let is_letters = matches!(property, "font" | "font-size" | "line-height");
    let is_shadow = matches!(property, "box-shadow" | "text-shadow");
    let is_edge = (property.starts_with("border") || property.starts_with("outline"))
        && !property.contains("radius")
        && !property.contains("spacing");
    // of a length in px; a drawing has units of its own, of which a page may be many
    let pixels = match () {
        () if in_drawing => 100_000.0,
        () if is_letters => {
            if is_fixed {
                10_000.0
            } else {
                400.0
            }
        }
        () if is_edge && is_fixed => 2000.0,
        () if is_shadow || is_edge => 100.0,
        () => {
            if is_fixed {
                100_000.0
            } else {
                4000.0
            }
        }
    };
    match unit {
        "" if property == "line-height" || is_under => 10.0,
        "" if in_drawing => 1_000_000.0,
        "" | "fr" => 10_000.0,
        "%" => 1000.0,
        "px" | "q" => pixels,
        "pt" => pixels * 0.75,
        "pc" => pixels / 16.0,
        "in" => pixels / 100.0,
        "cm" => pixels / 40.0,
        "mm" => pixels / 4.0,
        "deg" | "grad" | "rad" | "turn" => 36_000.0,
        "vw" | "vh" | "vmin" | "vmax" | "vi" | "vb" => 200.0,
        _ if is_letters || is_edge => 10.0,
        _ if is_shadow => 5.0,
        _ => 200.0,
    }
}

/// The value of the property `name`, as [`super::css`] writes it, with its numbers held to their ranges; none for one that does not stay.
pub(super) fn value(name: &str, text: &str, scope: Scope) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let property = plain(&lower);
    if !PROPERTIES.split(' ').any(|known| known == property) {
        return None;
    }
    if matches!(property, "src" | "unicode-range") {
        return Some(text.to_string());
    }
    let words_of = words_of(property);
    let is_sized = !scope.is_picture && !scope.is_fixed && !scope.in_drawing && HEIGHTS.contains(&property);
    let is_ground = property.starts_with("background");
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    // the open brackets, each with whether numbers are reckoned with in it
    let mut open: Vec<bool> = Vec::new();
    let mut is_reckoned = false;
    let (mut products, mut lists, mut items, mut words, mut parts, mut named) = (0, 0, 1, 0, 0, 0);
    // after a slash: the height of a line in `font`, what is divided by in a calculation
    let mut is_under = false;
    // the size of a ground, which is after a slash where there is more than that
    let mut is_size = property == "background-size";
    while at < bytes.len() {
        let from = at;
        let byte = bytes[at];
        let next = bytes.get(at + 1).copied().unwrap_or_default();
        let after = bytes.get(at + 2).copied().unwrap_or_default();
        let is_signed = matches!(byte, b'+' | b'-');
        let digit = if is_signed { next } else { byte };
        let follows = if is_signed { after } else { next };
        if byte == b'"' || byte == b'\'' {
            at = past_string(bytes, at);
            if !out.ends_with("url(") {
                words += at - from;
            } else if next == b'#' {
                named += 1;
                // a name that a browser would read as another one
                if text[from..at].contains(['%', '\\']) {
                    return None;
                }
            }
        } else if byte == b'#' {
            // a color, whatever digits it has
            at += 1;
            while at < bytes.len() && is_word(bytes[at]) {
                at += 1;
            }
        } else if byte == b'/' && next == b'*' {
            at = text[at + 2..].find("*/").map_or(bytes.len(), |end| at + end + 4);
        } else if digit.is_ascii_digit() || (digit == b'.' && follows.is_ascii_digit()) {
            at += usize::from(is_signed);
            while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'.') {
                at += 1;
            }
            let exponent = at + 1 + usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
            if matches!(bytes.get(at), Some(b'e' | b'E')) && bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
                at = exponent;
                while at < bytes.len() && bytes[at].is_ascii_digit() {
                    at += 1;
                }
            }
            let number: f64 = text[from..at].parse().unwrap_or(f64::INFINITY);
            let unit = at;
            while at < bytes.len() && (is_word(bytes[at]) || (at == unit && bytes[at] == b'%')) {
                at += 1;
                if bytes[at - 1] == b'%' {
                    break;
                }
            }
            if is_under && open.last() == Some(&true) && number.abs() < 1.0 {
                return None;
            }
            let unit = text[unit..at].to_ascii_lowercase();
            if is_sized && unit == "%" {
                return None;
            }
            let most = most_of(property, &unit, scope, is_under && open.is_empty());
            let least = if (is_size && open.is_empty()) && number != 0.0 {
                least_of(&unit)?
            } else if property == "text-decoration-thickness" || (property == "text-decoration" && open.is_empty()) {
                1.0_f64.min(number.abs() * 1e9)
            } else {
                0.0
            };
            is_under = false;
            parts += 1;
            if number.abs() < least {
                out.push_str(&format!("{least}{unit}"));
                continue;
            }
            if number.abs() > most {
                out.push_str(&format!("{}{unit}", most.copysign(number)));
                continue;
            }
        } else if is_word(byte) {
            while at < bytes.len() && is_word(bytes[at]) {
                at += 1;
            }
            parts += 1;
            is_under = false;
            let word = &lower_of(&text[from..at]);
            // a minus stands by itself
            let is_other =
                |words: &Vec<&str>| !words.contains(&word.as_str()) && !matches!(word.as_str(), "important" | "-");
            if words_of.as_ref().is_some_and(is_other) && !RECKONED.contains(&word.as_str()) {
                return None;
            }
            if bytes.get(at) == Some(&b'(') {
                let function = text[from..at].to_ascii_lowercase();
                if !FUNCTIONS.split(' ').any(|known| known == plain(&function)) {
                    return None;
                }
                is_reckoned = RECKONED.contains(&plain(&function));
                // no size that is reckoned is known to be so large
                if is_ground && is_reckoned {
                    return None;
                }
                lists += usize::from(function.ends_with("-gradient") || function == "attr" || function == "counters");
            }
        } else {
            match byte {
                b'(' => {
                    let is_in = open.last() == Some(&true);
                    open.push(std::mem::take(&mut is_reckoned) || is_in);
                }
                b')' => {
                    open.pop();
                }
                b'*' => products += 1,
                b',' => {
                    items += 1;
                    is_size &= !open.is_empty() || property == "background-size";
                }
                b'/' if property == "background" && open.is_empty() => is_size = true,
                _ => {}
            }
            is_under = byte == b'/' || (is_under && byte == b' ');
            at += 1;
        }
        out.push_str(&text[from..at]);
    }
    let is_names = property == "font-family";
    let is_over = named > 1
        || products > 1
        || lists > 4
        || words > if is_names { 2000 } else { 200 }
        || items > 64
        || (items > 8 && property.ends_with("-shadow"))
        || parts > 400;
    (!is_over).then_some(out)
}

/// The functions that reckon with numbers.
const RECKONED: &[&str] = &["calc", "min", "max", "clamp", "abs", "mod", "rem", "round"];

fn lower_of(word: &str) -> String {
    plain(&word.to_ascii_lowercase()).to_string()
}

/// The words that `property` may have; none where any may be.
fn words_of(property: &str) -> Option<Vec<&'static str>> {
    let mut words = WORDS
        .split_ascii_whitespace()
        .skip_while(|word| word.strip_suffix(':') != Some(property));
    words.next()?;
    Some(words.take_while(|word| !word.ends_with(':')).collect())
}

/// A part of a drawing that a style names, for the elements of a selector or for the one that has the style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Link {
    selector: String,
    property: String,
    id: String,
}

/// The names of parts in the declarations of `block`.
fn links_of(selector: &str, block: &str) -> Vec<Link> {
    let mut links = Vec::new();
    if !block.contains("url(\"#") {
        return links;
    }
    for declaration in split(block, b';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let Some((_, id)) = value.split_once("url(\"#") else {
            continue;
        };
        links.push(Link {
            selector: selector.to_string(),
            property: plain(&property.trim().to_ascii_lowercase()).to_string(),
            id: id.split('"').next().unwrap_or_default().replace('\\', ""),
        });
    }
    links
}

/// What the styles of a page or a sheet come to.
#[derive(Clone, Debug, Default)]
pub(super) struct Styles {
    pub(super) rules: u64,
    /// Whether it makes tables of other elements.
    pub(super) tables: bool,
    links: Vec<Link>,
    pub(super) looks: Looks,
}

impl Styles {
    pub(super) fn add(&mut self, other: Self) {
        self.rules += other.rules;
        self.tables |= other.tables;
        self.links.extend(other.links);
        self.looks.add(other.looks);
    }

    /// A rule was written.
    pub(super) fn rule(&mut self, head: &str, rules: u64, block: &str) {
        self.rules += rules;
        self.tables |= block.contains("table");
        self.links.extend(links_of(head, block));
        self.looks.rule(head, block);
    }
}

/// The attribute of `element` with its number held to its range; none for one that goes.
pub(super) fn attribute(space: Space, element: &str, name: &str, text: &str) -> Option<String> {
    let first = |most: f64| {
        let digits: String = text
            .trim()
            .trim_start_matches('+')
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let is_over = digits.parse().is_ok_and(|number: f64| number > most);
        Some(if is_over { most.to_string() } else { text.to_string() })
    };
    match (space, name) {
        (Space::Html | Space::Math, "colspan" | "rowspan" | "columnspan" | "span") => first(100.0),
        (Space::Html, "width" | "height") if element == "img" => first(10_000.0),
        // as in a style
        (Space::Html, "height") if text.contains('%') => None,
        (Space::Html, "width" | "height") => first(4000.0),
        (Space::Html, "border" | "cellpadding" | "cellspacing" | "hspace" | "vspace" | "size") => first(200.0),
        (Space::Math, "scriptlevel") => first(10.0),
        (Space::Math, "mathsize") => value("font-size", text, Scope::default()),
        (
            Space::Math,
            "width" | "height" | "depth" | "lspace" | "rspace" | "voffset" | "minsize" | "maxsize" | "linethickness",
        ) => value("width", text, Scope::default()),
        (Space::Math, "columnspacing" | "rowspacing" | "framespacing" | "columnwidth" | "scriptminsize") => {
            value("padding", text, Scope::default())
        }
        (Space::Svg, "numOctaves") => first(8.0),
        (Space::Svg, "stdDeviation") => (numbers(text).0 <= 20.0).then(|| text.to_string()),
        (Space::Svg, "x" | "y" | "dx" | "dy" | "rotate") if numbers(text).1 > 1000 => None,
        (Space::Svg, "width" | "height") if element == "svg" => first(10_000.0),
        (Space::Svg, "class" | "id" | "result" | "in" | "in2" | "style" | "font-family") => Some(text.to_string()),
        (Space::Svg, _) => (text.contains('#') || numbers(text).0 <= 10_000_000.0).then(|| text.to_string()),
        _ => Some(text.to_string()),
    }
}

/// The largest number in `text`, whatever its sign, and how many there are.
fn numbers(text: &str) -> (f64, usize) {
    let (mut most, mut count) = (0.0_f64, 0);
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let from = at;
        while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'.') {
            at += 1;
        }
        let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
        if matches!(bytes.get(at), Some(b'e' | b'E')) && bytes.get(at + 1 + sign).is_some_and(u8::is_ascii_digit) {
            at += 1 + sign;
            while at < bytes.len() && bytes[at].is_ascii_digit() {
                at += 1;
            }
        }
        // "1.5.5" is two numbers, of which the first counts
        let written = &text[from..at];
        let end = written.match_indices('.').nth(1).map_or(written.len(), |(end, _)| end);
        most = most.max(written[..end].parse().unwrap_or(0.0));
        let is_after = from > 0 && bytes[from - 1] == b'.';
        count += (written.matches('.').count() + usize::from(is_after)).max(1);
    }
    (most, count)
}

/// What a page comes to by itself; with the style sheets it takes in, [`Size::is_over`] says whether that is too much.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Size {
    pub(super) elements: u64,
    pub(super) rules: u64,
    /// The places of the largest table there would be, if any element within another were a row.
    pub(super) cells: u64,
    pub(super) tables: bool,
}

impl Size {
    pub(super) fn is_over(self) -> bool {
        self.rules.saturating_mul(self.elements) > MOST_MATCHES || (self.tables && self.cells > MOST_PLACES)
    }
}

/// How a part of a drawing takes in another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// All of it again.
    Again,
    /// At each point of a line.
    Marker,
    Filter,
    /// Drawn on a surface of its own first.
    Surface,
    /// The same, for each element within.
    Paint,
}

impl Way {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "href" => Self::Again,
            "marker" | "marker-start" | "marker-mid" | "marker-end" => Self::Marker,
            "filter" => Self::Filter,
            "mask" | "clip-path" => Self::Surface,
            "fill" | "stroke" => Self::Paint,
            _ => return None,
        })
    }
}

/// What an element draws: itself and all that is in it, by names too.
#[derive(Clone, Copy, Debug, Default)]
struct Drawn {
    elements: u64,
    /// Where a marker may be.
    points: u64,
    /// The points of its lines, and of those in dashes.
    lines: u64,
    dashed: u64,
    /// How many names follow each other.
    deep: u32,
}

/// Hold a clean page to its limits; `sheets` has the looks of the style sheets that it may take in.
///
/// # Errors
///
/// [`Fault::TooComplicated`].
pub(super) fn settle(tree: &mut Tree, styles: &Styles, sheets: Looks) -> Result<Size, Fault> {
    let (mut elements, mut has_drawing) = (0, false);
    let mut deep = vec![0_usize; tree.nodes.len()];
    let mut within = vec![false; tree.nodes.len()];
    let mut text = Text::default();
    let ids: Vec<usize> = tree.walk(0).collect();
    for id in &ids {
        let node = &tree.nodes[*id];
        let parent = node.parent.unwrap_or_default();
        within[*id] = within[parent];
        match &node.what {
            What::Element(element) => {
                elements += 1;
                deep[*id] = deep[parent] + 1;
                within[*id] = element.space == Space::Svg;
                has_drawing |= within[*id];
                if deep[*id] > MOST_DEPTH {
                    return Err(Fault::TooComplicated);
                }
            }
            What::Text(words) => {
                let is_style = tree
                    .element(parent)
                    .is_some_and(|parent| parent.name.eq_ignore_ascii_case("style"));
                if !is_style {
                    text.add(words, within[*id]);
                }
            }
            _ => {}
        }
    }
    if elements > MOST_ELEMENTS || text.is_over() {
        return Err(Fault::TooComplicated);
    }
    let mut looks = styles.looks.clone();
    looks.add(sheets);
    let dashed = looks.settle(tree, &ids)?;
    if has_drawing {
        let drawn = links(tree, &ids, &styles.links, &dashed)?;
        lines(tree, &ids, &drawn);
    }
    Ok(Size {
        elements: elements as u64,
        rules: styles.rules,
        cells: cells(tree, &ids)?,
        tables: styles.tables,
    })
}

/// What is counted of the text of a page.
#[derive(Default)]
struct Text {
    all: usize,
    drawn: usize,
    lines: usize,
    turns: usize,
    /// How deep the marks of direction of one text go.
    turned: usize,
    word: usize,
    accents: usize,
}

impl Text {
    fn add(&mut self, text: &str, in_drawing: bool) {
        let (mut word, mut accents, mut turned) = (0, 0, 0_usize);
        for c in text.chars() {
            self.all += 1;
            self.drawn += usize::from(in_drawing);
            self.lines += usize::from(c == '\n');
            self.turns += usize::from(matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
            match c {
                '\u{202a}' | '\u{202b}' | '\u{202d}' | '\u{202e}' | '\u{2066}'..='\u{2068}' => turned += 1,
                '\u{202c}' | '\u{2069}' => turned = turned.saturating_sub(1),
                '\n' => turned = 0,
                _ => {}
            }
            self.turned = self.turned.max(turned);
            // a line of the scripts of East Asia breaks at each letter
            word = if c.is_whitespace() || matches!(c, '\u{2e80}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..)
            {
                0
            } else {
                word + 1
            };
            accents = if matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
            {
                accents + 1
            } else {
                0
            };
            self.word = self.word.max(word);
            self.accents = self.accents.max(accents);
        }
    }

    fn is_over(&self) -> bool {
        self.all > MOST_TEXT
            || self.drawn > MOST_DRAWN_TEXT
            || self.lines > MOST_LINES
            || self.turns > MOST_TURNS
            || self.turned > MOST_TURNED
            || self.word > MOST_WORD
            || self.accents > MOST_ACCENTS
    }
}

/// The most places that a table would have: the children of an element times the most of any of them. The cells of a table that is over by
/// what they span no longer do.
fn cells(tree: &mut Tree, ids: &[usize]) -> Result<u64, Fault> {
    let mut most = 0;
    for id in ids {
        let Some(name) = tree.element(*id).map(|element| element.name.clone()) else {
            continue;
        };
        if matches!(name.as_str(), "table" | "thead" | "tbody" | "tfoot" | "mtable") && is_large(tree, *id) {
            for id in tree.walk(*id).collect::<Vec<_>>() {
                if let What::Element(element) = &mut tree.nodes[id].what {
                    let is_span = |name: &str| matches!(name, "colspan" | "rowspan" | "columnspan" | "span");
                    element.attrs.retain(|attr| !is_span(&attr.name));
                }
            }
            if is_large(tree, *id) {
                return Err(Fault::TooComplicated);
            }
        }
        let children = tree.elements(*id).map(|(child, _)| tree.elements(child).count() as u64);
        let (count, longest) = children.fold((0_u64, 0), |(count, longest), child| (count + 1, longest.max(child)));
        most = most.max(count.saturating_mul(longest));
    }
    Ok(most)
}

/// Whether the rows in the table or the part of one at `id`, or its columns as it names them, are more than a table has.
fn is_large(tree: &Tree, id: usize) -> bool {
    let span = |id: usize, name: &str| {
        let span = tree
            .element(id)
            .and_then(|element| element.attr(name)?.trim().parse().ok());
        span.unwrap_or(1_u64).max(1)
    };
    let (mut rows, mut columns, mut named, mut places) = (0_u64, 0_u64, 0_u64, 0_u64);
    for (child, element) in tree.elements(id) {
        match element.name.as_str() {
            "tr" | "mtr" => {
                rows += 1;
                let mut wide = 0;
                for (cell, _) in tree.elements(child) {
                    let cell_wide = span(cell, "colspan").max(span(cell, "columnspan"));
                    wide += cell_wide;
                    places = places.saturating_add(cell_wide.saturating_mul(span(cell, "rowspan")));
                }
                columns = columns.max(wide);
            }
            "col" => named += span(child, "span"),
            "colgroup" => {
                let inner: u64 = tree.elements(child).map(|(col, _)| span(col, "span")).sum();
                named += inner.max(span(child, "span"));
            }
            _ => {}
        }
    }
    named > MOST_COLUMNS || columns > MOST_COLUMNS || rows.saturating_mul(columns).max(places) > MOST_CELLS
}

/// Count what the parts of drawings take in of each other, each time for all that is in it, and take away the names by which it would be
/// more than [`MOST_DRAWN`], those that go round in a circle, and those that follow each other too often. Answers what each node draws.
///
/// # Errors
///
/// [`Fault::TooComplicated`]: there are too many rules for so many elements.
fn links(tree: &mut Tree, ids: &[usize], styles: &[Link], dashed: &[bool]) -> Result<Vec<Option<Drawn>>, Fault> {
    let mut named: HashMap<String, usize> = HashMap::new();
    for id in ids {
        if let Some(name) = tree.element(*id).and_then(|element| element.attr("id")) {
            named.entry(name.to_string()).or_insert(*id);
        }
    }
    let mut index = Index::default();
    for link in styles {
        index.add(&link.selector, &(link.property.clone(), link.id.clone()));
    }
    let mut room = MOST_LOOKS;
    let mut left = MOST_DRAWN;
    let mut drawn: Vec<Option<Drawn>> = vec![None; tree.nodes.len()];
    let mut is_open = vec![false; tree.nodes.len()];
    let mut next = vec![0];
    while let Some(id) = next.last().copied() {
        if drawn[id].is_some() {
            next.pop();
            continue;
        }
        let found = found_links(tree, id, &index, &mut room, &named).ok_or(Fault::TooComplicated)?;
        if !is_open[id] {
            is_open[id] = true;
            next.extend(tree.nodes[id].children.iter().filter(|child| drawn[**child].is_none()));
            next.extend(
                found
                    .iter()
                    .map(|(_, _, target)| *target)
                    .filter(|target| drawn[*target].is_none() && !is_open[*target]),
            );
            continue;
        }
        next.pop();
        let mut all = Drawn::default();
        if let Some(element) = tree.element(id) {
            all.elements = 1;
            let line = element.attr("d").or_else(|| element.attr("points"));
            all.points = line.map_or(2, |line| numbers(line).1 as u64 / 2 + 1);
            all.lines = lines_of(element);
        }
        if let What::Text(words) = &tree.nodes[id].what {
            let parent = tree.nodes[id].parent.and_then(|parent| tree.element(parent));
            if parent.is_some_and(|parent| {
                parent.space == Space::Svg && !matches!(parent.name.as_str(), "title" | "desc" | "style")
            }) {
                all.lines = LINES_OF_LETTER * words.chars().filter(|c| !c.is_whitespace()).count() as u64;
            }
        }
        all.dashed = if dashed[id] { all.lines } else { 0 };
        for child in &tree.nodes[id].children {
            let child = drawn[*child].unwrap_or_default();
            all.elements = all.elements.saturating_add(child.elements);
            all.points = all.points.saturating_add(child.points);
            all.lines = all.lines.saturating_add(child.lines);
            all.dashed = all.dashed.saturating_add(child.dashed);
            all.deep = all.deep.max(child.deep);
        }
        for (name, way, target) in found {
            // none for one that is still open: it would be in itself
            let within = drawn[target].filter(|within| within.deep < MOST_LINKS_DEEP);
            let is_gradient = tree
                .element(target)
                .is_some_and(|element| element.name.ends_with("Gradient"));
            let cost = within.map(|within| match way {
                Way::Paint if is_gradient => within.elements / 16,
                Way::Again => within.elements,
                Way::Marker => all.points.saturating_mul(within.elements),
                Way::Filter => within.elements.saturating_mul(1500),
                Way::Surface => within.elements.saturating_add(20),
                Way::Paint => within.elements.saturating_add(20).saturating_mul(all.elements),
            });
            match cost.filter(|cost| *cost <= left) {
                Some(cost) => {
                    left -= cost;
                    let within = within.unwrap_or_default();
                    all.elements = all.elements.saturating_add(cost);
                    all.points = all
                        .points
                        .saturating_add(if way == Way::Again { within.points } else { 0 });
                    let times = if way == Way::Marker { all.points } else { 1 };
                    let inner = if dashed[id] { within.lines } else { within.dashed };
                    all.lines = all.lines.saturating_add(within.lines.saturating_mul(times));
                    all.dashed = all.dashed.saturating_add(inner.saturating_mul(times));
                    all.deep = all.deep.max(within.deep + 1);
                }
                None => unlink(tree, id, &name),
            }
        }
        drawn[id] = Some(all);
    }
    Ok(drawn)
}

/// The points of the lines of an element: of a path as many as its commands or as two numbers each, whichever is more.
fn lines_of(element: &Element) -> u64 {
    if element.space != Space::Svg {
        return 0;
    }
    let commands = |line: &str| {
        let letters = line
            .bytes()
            .filter(|byte| byte.is_ascii_alphabetic() && !matches!(byte, b'e' | b'E'));
        letters.count()
    };
    let is_list = |name: &str| {
        matches!(
            name,
            "points" | "stroke-dasharray" | "transform" | "x" | "y" | "dx" | "dy" | "rotate"
        )
    };
    let lists: usize = element
        .attrs
        .iter()
        .map(|attr| match attr.name.as_str() {
            "d" => commands(&attr.value).max(numbers(&attr.value).1 / 2),
            name if is_list(name) => numbers(&attr.value).1 / 2,
            _ => 0,
        })
        .sum();
    2 + lists as u64
}

/// Hold the lines of drawings to what is drawn in some seconds, which no script can tell: a drawing with too many, or that is too much with
/// those before it, is not shown. Of a page with much of them long lines are as thin as can be, which costs a browser little however they
/// cross, and none is in dashes when many are.
fn lines(tree: &mut Tree, ids: &[usize], drawn: &[Option<Drawn>]) {
    let is_svg = |tree: &Tree, id: usize| tree.element(id).is_some_and(|element| element.space == Space::Svg);
    let (mut all, mut dashed) = (0_u64, 0_u64);
    for id in ids {
        if !is_svg(tree, *id) || tree.nodes[*id].parent.is_some_and(|parent| is_svg(tree, parent)) {
            continue;
        }
        let drawing = drawn[*id].unwrap_or_default();
        if drawing.lines > MOST_LINES_DRAWN || all.saturating_add(drawing.lines) > MOST_LINES_OF_ALL {
            if let What::Element(element) = &mut tree.nodes[*id].what {
                looks::style(element, "display:none!important;");
            }
            continue;
        }
        all += drawing.lines;
        dashed = dashed.saturating_add(drawing.dashed);
    }
    for id in ids {
        let What::Element(element) = &mut tree.nodes[*id].what else {
            continue;
        };
        if element.space != Space::Svg {
            continue;
        }
        if all > MOST_LINES_WIDE && lines_of(element) > LONG_LINE {
            looks::style(element, THIN_LINE);
        }
        if dashed > MOST_LINES_DASHED {
            looks::style(element, "stroke-dasharray:none!important;");
        }
    }
}

/// The parts that the element `id` names, each by the attribute or the property.
fn found_links(
    tree: &Tree,
    id: usize,
    styles: &Index<(String, String)>,
    room: &mut u64,
    named: &HashMap<String, usize>,
) -> Option<Vec<(String, Way, usize)>> {
    let Some(element) = tree.element(id) else {
        return Some(Vec::new());
    };
    let mut found = Vec::new();
    let mut add = |name: &str, target: &str| {
        // a name that a browser would read as another one is as one of itself
        let target = if target.contains('%') {
            Some(&id)
        } else {
            named.get(target)
        };
        if let Some((way, target)) = Way::of(name).zip(target) {
            if !found.iter().any(|(known, _, _)| known == name) {
                found.push((name.to_string(), way, *target));
            }
        }
    };
    if let Some(style) = element.attr("style") {
        links_of("", style)
            .iter()
            .for_each(|link| add(&link.property, &link.id));
    }
    for (property, id) in styles.of(tree, id, room)? {
        add(&property, &id);
    }
    if element.space == Space::Svg {
        for attr in &element.attrs {
            if attr.name == "href" && element.name != "a" {
                if let Some(target) = attr.value.strip_prefix('#') {
                    add("href", target);
                }
            } else {
                links_of("", &format!("{}:{}", attr.name, attr.value))
                    .iter()
                    .for_each(|link| add(&link.property, &link.id));
            }
        }
    }
    // what is drawn again first: the others count for it too
    found.sort_by_key(|(_, way, _)| *way != Way::Again);
    Some(found)
}

/// Take the name away by which the element `id` takes in a part: its attribute, and what a style says.
fn unlink(tree: &mut Tree, id: usize, name: &str) {
    let What::Element(element) = &mut tree.nodes[id].what else {
        return;
    };
    element.attrs.retain(|attr| attr.name != name);
    if name == "href" {
        return;
    }
    looks::style(element, &format!("{name}:none!important;"));
}
