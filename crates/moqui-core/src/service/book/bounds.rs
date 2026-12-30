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
//! - **Styles** ([`value`], [`selectors`]): properties and functions that are known, their numbers held to a range, lists, words and
//!   variables of so many. What is over is not written.
//! - **Drawings** ([`Page::links`]): each time that one part of a drawing names another counts for all that is in that one. What is over
//!   loses the name.
//! - **The page** ([`Page::settle`]): its elements and how deep they go, the places of its tables, its rules times its elements, and
//!   a few kinds of text. One that is over is refused ([`Fault::TooComplicated`]).
//!
//! The reader's page (`js/WebrootBookBounds.js`) has the same limits, by the same steps, for a page that did not come by here. What only a
//! layout tells, how tall a page is and how much of it lies one on another, it finds by itself.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::tree::{Attr, Space, Tree, What};
use super::Fault;

/// The elements of a page, and how deep they go.
const MOST_ELEMENTS: usize = 25_000;
const MOST_DEPTH: usize = 200;
/// The rules times the elements.
const MOST_MATCHES: u64 = 40_000_000;
/// What a page draws by names, in elements: see [`Page::links`].
const MOST_DRAWN: u64 = 30_000;
const MOST_LINKS_DEEP: u32 = 16;
/// The places of a table, its columns, and the places of what a style makes a table.
const MOST_CELLS: u64 = 400_000;
const MOST_PLACES: u64 = 5_000_000;
const MOST_COLUMNS: u64 = 1000;
/// The characters of a page, those within drawings, its lines, its marks of direction, those of one word and those on one letter.
const MOST_TEXT: usize = 3_000_000;
const MOST_DRAWN_TEXT: usize = 20_000;
const MOST_LINES: usize = 100_000;
const MOST_TURNS: usize = 2000;
const MOST_WORD: usize = 20_000;
const MOST_ACCENTS: usize = 200;

/// The properties of styles that stay, without what a browser's maker puts before one. Those of columns, grids, motion, layers of their own
/// and blending are not here: a few words of them are much work, and a page of a book has the reader's columns.
pub(super) const PROPERTIES: &str = "align-content align-items align-self alignment-baseline background background-attachment \
    background-clip background-color background-image background-origin background-position background-repeat background-size \
    baseline-shift block-size border border-block border-block-end border-block-start border-bottom border-bottom-color \
    border-bottom-left-radius border-bottom-right-radius border-bottom-style border-bottom-width border-collapse border-color \
    border-inline border-inline-end border-inline-end-color border-inline-end-style border-inline-end-width border-inline-start \
    border-inline-start-color border-inline-start-style border-inline-start-width border-left border-left-color border-left-style \
    border-left-width border-radius border-right border-right-color border-right-style border-right-width border-spacing border-style \
    border-top border-top-color border-top-left-radius border-top-right-radius border-top-style border-top-width border-width bottom \
    box-decoration-break box-shadow box-sizing break-after break-before break-inside caption-side clear clip clip-path clip-rule color \
    color-interpolation color-interpolation-filters color-scheme content counter-increment counter-reset counter-set cursor cx cy direction \
    display dominant-baseline empty-cells fill fill-opacity fill-rule filter flex flex-basis flex-direction flex-flow flex-grow flex-shrink \
    flex-wrap float flood-color flood-opacity font font-family font-feature-settings font-kerning font-language-override \
    font-optical-sizing font-size font-size-adjust font-stretch font-style font-synthesis font-variant font-variant-alternates \
    font-variant-caps font-variant-east-asian font-variant-ligatures font-variant-numeric font-variant-position font-variation-settings \
    font-weight gap hanging-punctuation height hyphenate-character hyphenate-limit-chars hyphens image-rendering inline-size inset \
    inset-block inset-block-end inset-block-start inset-inline inset-inline-end inset-inline-start justify-content justify-items \
    justify-self left letter-spacing lighting-color line-break line-height list-style list-style-image list-style-position \
    list-style-type margin margin-block margin-block-end margin-block-start margin-bottom margin-inline margin-inline-end \
    margin-inline-start margin-left margin-right margin-top marker marker-end marker-mid marker-start mask max-block-size max-height \
    max-inline-size max-width min-block-size min-height min-inline-size min-width object-fit object-position opacity order orphans outline \
    outline-color outline-offset outline-style outline-width overflow overflow-wrap overflow-x overflow-y padding padding-block \
    padding-block-end padding-block-start padding-bottom padding-inline padding-inline-end padding-inline-start padding-left \
    padding-right padding-top page-break-after page-break-before page-break-inside paint-order pointer-events position quotes r right \
    row-gap ruby-align ruby-position rx ry shape-rendering stop-color stop-opacity stroke stroke-dasharray stroke-dashoffset stroke-linecap \
    stroke-linejoin stroke-miterlimit stroke-opacity stroke-width tab-size table-layout text-align text-align-last text-anchor text-combine \
    text-combine-upright text-decoration text-decoration-color text-decoration-line text-decoration-skip-ink text-decoration-style \
    text-decoration-thickness text-emphasis text-emphasis-color text-emphasis-position text-emphasis-style text-fill-color text-indent \
    text-justify text-orientation text-overflow text-rendering text-shadow text-stroke text-stroke-color text-stroke-width text-transform \
    text-underline-offset text-underline-position text-wrap top transform transform-box transform-origin unicode-bidi user-select \
    vector-effect vertical-align visibility white-space widows width word-break word-spacing word-wrap writing-mode x y z-index \
    ascent-override descent-override font-display line-gap-override size-adjust src unicode-range \
    additive-symbols fallback negative pad prefix range suffix symbols system";

/// The functions that a value may have.
pub(super) const FUNCTIONS: &str = "abs annotation atan2 attr calc character-variant circle clamp color color-mix conic-gradient \
    counter counters cos ellipse env fit-content format hsl hsla hwb inset lab lch light-dark linear-gradient local matrix max min mod \
    oklab oklch ornaments path polygon radial-gradient rect rem repeating-conic-gradient repeating-linear-gradient \
    repeating-radial-gradient rgb rgba rotate round scale scalex scaley sign sin skew skewx skewy styleset stylistic swash symbols tan tech \
    translate translatex translatey url var xywh";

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

/// The end of the string that begins at `from`.
fn past_string(text: &[u8], from: usize) -> usize {
    let mut at = from + 1;
    while at < text.len() && text[at] != text[from] {
        at += if text[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(text.len())
}

/// The largest number of `unit` that a property has.
fn most_of(property: &str, unit: &str, in_drawing: bool, is_under: bool) -> f64 {
    let is_letters = matches!(property, "font" | "font-size" | "line-height");
    let is_shadow = matches!(property, "box-shadow" | "text-shadow");
    let is_edge = (property.starts_with("border") || property.starts_with("outline"))
        && !property.contains("radius")
        && !property.contains("spacing");
    // of a length in px; a drawing has units of its own, of which a page may be many
    let pixels = match () {
        () if in_drawing => 100_000.0,
        () if is_letters => 400.0,
        () if is_shadow || is_edge => 100.0,
        () => 4000.0,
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
pub(super) fn value(name: &str, text: &str, in_drawing: bool) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let is_own = lower.starts_with("--");
    let property = plain(&lower);
    if !is_own && !PROPERTIES.split(' ').any(|known| known == property) {
        return None;
    }
    if matches!(property, "src" | "unicode-range") {
        return Some(text.to_string());
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    // the open brackets, each with whether numbers are reckoned with in it
    let mut open: Vec<bool> = Vec::new();
    let mut is_reckoned = false;
    let (mut variables, mut products, mut lists, mut items, mut words, mut parts, mut named) = (0, 0, 0, 1, 0, 0, 0);
    // after a slash: the height of a line in `font`, what is divided by in a calculation
    let mut is_under = false;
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
            let most = most_of(property, &unit, in_drawing, is_under && open.is_empty());
            is_under = false;
            parts += 1;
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
            if bytes.get(at) == Some(&b'(') {
                let function = text[from..at].to_ascii_lowercase();
                if !FUNCTIONS.split(' ').any(|known| known == plain(&function)) {
                    return None;
                }
                is_reckoned = matches!(
                    plain(&function),
                    "calc" | "min" | "max" | "clamp" | "abs" | "mod" | "rem" | "round"
                );
                variables += usize::from(function == "var");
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
                b',' => items += 1,
                _ => {}
            }
            is_under = byte == b'/' || (is_under && byte == b' ');
            at += 1;
        }
        out.push_str(&text[from..at]);
    }
    let is_names = property == "font-family";
    // a grid has as many places as its lines cross
    let is_over = (property == "display" && out.contains("grid"))
        || variables > 4
        || (is_own && (variables > 0 || out.contains("url(") || out.len() > 1000))
        || named > 1
        || (property == "line-height" && variables > 0)
        || products > 1
        || lists > 4
        || words > if is_names { 2000 } else { 200 }
        || items > 64
        || (items > 8 && property.ends_with("-shadow"))
        || parts > 400;
    (!is_over).then_some(out)
}

/// The selectors of `head`, a list as [`super::css`] writes one, that stay, and how many rules they are to a browser: one that looks at
/// what is around an element is as many as the elements it looks at. Not those that look at all the elements before or after one.
pub(super) fn selectors(head: &str) -> Option<(String, u64)> {
    let mut kept = Vec::new();
    let mut count = 0;
    for selector in split(head, b',') {
        let selector = trimmed(selector);
        let lower = selector.to_ascii_lowercase();
        let looks = compounds(selector).len();
        let has_list = [":has(", ":is(", ":where(", "-any(", ":matches(", ":host", " of "]
            .iter()
            .any(|word| lower.contains(word));
        let looks_in = |inner: &str| {
            inner
                .split(')')
                .next()
                .is_some_and(|inner| inner.contains([' ', '>', '+', '~']))
        };
        let looks_around = lower.split(":not(").skip(1).any(looks_in) || split(selector, b'~').len() > 1;
        if looks == 0 || looks > 8 || selector.len() > 1000 || has_list || looks_around {
            continue;
        }
        count += if looks > 3 { 10 * looks as u64 } else { looks as u64 };
        kept.push(selector);
    }
    (!kept.is_empty()).then(|| (kept.join(","), count))
}

/// `selector` with no blank at either end but one that an escape is of: without it the escape would be of what is written next.
fn trimmed(selector: &str) -> &str {
    let short = selector.trim();
    let slashes = short.bytes().rev().take_while(|byte| *byte == b'\\').count();
    if slashes % 2 == 1 {
        let from = selector.trim_start();
        from.get(..=short.len()).unwrap_or(short)
    } else {
        short
    }
}

/// The parts of `text` between those of `mark` that are in no string and no brackets.
fn split(text: &str, mark: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut parts, mut from, mut at, mut depth) = (Vec::new(), 0, 0, 0_usize);
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                at = past_string(bytes, at);
                continue;
            }
            b'\\' => at += 1,
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            byte if byte == mark && depth == 0 => {
                parts.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(text.get(from..).unwrap_or_default());
    parts
}

/// The compounds of one selector: what stands between its blanks, `>` and `+`.
fn compounds(selector: &str) -> Vec<&str> {
    let parts = split(selector, b' ').into_iter();
    let parts = parts
        .flat_map(|part| split(part, b'>'))
        .flat_map(|part| split(part, b'+'));
    parts.filter(|part| !part.is_empty()).collect()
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
}

impl Styles {
    pub(super) fn add(&mut self, other: Self) {
        self.rules += other.rules;
        self.tables |= other.tables;
        self.links.extend(other.links);
    }

    /// A rule was written.
    pub(super) fn rule(&mut self, head: &str, rules: u64, block: &str) {
        self.rules += rules;
        self.tables |= block.contains("table");
        self.links.extend(links_of(head, block));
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
        (Space::Html, "width" | "height") => first(4000.0),
        (Space::Html, "border" | "cellpadding" | "cellspacing" | "hspace" | "vspace" | "size") => first(200.0),
        (Space::Math, "scriptlevel") => first(10.0),
        (Space::Math, "mathsize") => value("font-size", text, false),
        (
            Space::Math,
            "width" | "height" | "depth" | "lspace" | "rspace" | "voffset" | "minsize" | "maxsize" | "linethickness",
        ) => value("width", text, false),
        (Space::Math, "columnspacing" | "rowspacing" | "framespacing" | "columnwidth" | "scriptminsize") => {
            value("padding", text, false)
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
        count += 1;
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
    points: u64,
    /// How many names follow each other.
    deep: u32,
}

/// Hold a clean page to its limits.
///
/// # Errors
///
/// [`Fault::TooComplicated`].
pub(super) fn settle(tree: &mut Tree, styles: &Styles) -> Result<Size, Fault> {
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
    if has_drawing {
        links(tree, &ids, &styles.links);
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
    word: usize,
    accents: usize,
}

impl Text {
    fn add(&mut self, text: &str, in_drawing: bool) {
        let (mut word, mut accents) = (0, 0);
        for c in text.chars() {
            self.all += 1;
            self.drawn += usize::from(in_drawing);
            self.lines += usize::from(c == '\n');
            self.turns += usize::from(matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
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

/// Whether the last compound of `selector` may be of the element: its name, its id and its classes, whatever else it asks.
fn may_be(selector: &str, element: &super::tree::Element) -> bool {
    // a name with an escape may be any
    if selector.contains('\\') {
        return true;
    }
    split(selector, b',').into_iter().any(|selector| {
        let compounds = compounds(selector.trim());
        let last = compounds.last().copied().unwrap_or_default();
        // what is in brackets, and what follows a colon, is not looked at
        let end = last.find(['[', ':']).unwrap_or(last.len());
        let (mut at, plain) = (0, &last[..end]);
        while at < plain.len() {
            let from = at;
            at = plain[from + 1..]
                .find(['.', '#'])
                .map_or(plain.len(), |next| from + 1 + next);
            let part = &plain[from..at];
            let is_so = match part.as_bytes()[0] {
                b'.' => element
                    .attr("class")
                    .is_some_and(|names| names.split_ascii_whitespace().any(|name| name == &part[1..])),
                b'#' => element.attr("id") == Some(&part[1..]),
                b'*' => true,
                // after its namespace, if it says one
                _ => matches!(part.rsplit('|').next(), Some(name) if name == "*" || name.eq_ignore_ascii_case(&element.name)),
            };
            if !is_so && !part.contains("/*") {
                return false;
            }
        }
        true
    })
}

/// Count what the parts of drawings take in of each other, each time for all that is in it, and take away the names by which it would be
/// more than [`MOST_DRAWN`], those that go round in a circle, and those that follow each other too often.
fn links(tree: &mut Tree, ids: &[usize], styles: &[Link]) {
    let mut named: HashMap<String, usize> = HashMap::new();
    for id in ids {
        if let Some(name) = tree.element(*id).and_then(|element| element.attr("id")) {
            named.entry(name.to_string()).or_insert(*id);
        }
    }
    // so many looks at a style for each element, and no more
    let styles = if styles.len().saturating_mul(ids.len()) > 20_000_000 {
        &[]
    } else {
        styles
    };
    let mut left = MOST_DRAWN;
    let mut drawn: Vec<Option<Drawn>> = vec![None; tree.nodes.len()];
    let mut is_open = vec![false; tree.nodes.len()];
    let mut next = vec![0];
    while let Some(id) = next.last().copied() {
        if drawn[id].is_some() {
            next.pop();
            continue;
        }
        let found = found_links(tree, id, styles, &named);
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
        }
        for child in &tree.nodes[id].children {
            let child = drawn[*child].unwrap_or_default();
            all.elements = all.elements.saturating_add(child.elements);
            all.points = all.points.saturating_add(child.points);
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
                    all.deep = all.deep.max(within.deep + 1);
                }
                None => unlink(tree, id, &name),
            }
        }
        drawn[id] = Some(all);
    }
}

/// The parts that the element `id` names, each by the attribute or the property.
fn found_links(tree: &Tree, id: usize, styles: &[Link], named: &HashMap<String, usize>) -> Vec<(String, Way, usize)> {
    let Some(element) = tree.element(id) else {
        return Vec::new();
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
    for link in styles {
        if may_be(&link.selector, element) {
            add(&link.property, &link.id);
        }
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
    found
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
    let own = format!("{name}:none!important;");
    match element.attrs.iter_mut().find(|attr| attr.name == "style") {
        Some(style) => style.value = format!("{};{own}", style.value.trim_end_matches(';')),
        None => element.attrs.push(Attr {
            space: Space::None,
            name: "style".to_string(),
            value: own,
        }),
    }
}
