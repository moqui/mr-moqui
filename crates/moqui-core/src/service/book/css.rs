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

//! A book's CSS written anew from its tokens, as a browser's tokenizer reads them (cssparser): what is not known to load
//! nothing is not written.
//!
//! - **What a style may load** is a member of the package: a picture by `url()`, a font by `url()` in `@font-face`, another style
//!   sheet by `@import`, each written in the form of [`super::refs`]. Any other `url()` becomes `none`, or is taken out of
//!   the list of a font's sources. A small picture or font in the address itself stays.
//! - **Functions** are those of [`FUNCTIONS`], since a later one may load something by a plain string, as `image-set()` does. A
//!   declaration with any other goes, `expression()` too, and so do `behavior` and `-moz-binding`.
//! - **At-rules** are those named in [`Sheet::at_rule`]. Any other goes with its block.
//! - **Broken CSS** loses the declaration or the rule that a browser would drop. Each block and string is closed in what is
//!   written, so nothing goes on past where it was.
//!
//! A `position` stays as it is: the reader's frame is what holds the page.

use cssparser::{
    serialize_identifier, serialize_string, Delimiter, ParseError, Parser, ToCss, Token, TokenSerializationType,
};

use super::refs::{Found, Kind, Refs};

/// How deep the blocks of a rule or a value go.
const DEEPEST: usize = 24;

/// The functions that a value may have.
const FUNCTIONS: &[&str] = &[
    "abs",
    "acos",
    "annotation",
    "asin",
    "atan",
    "atan2",
    "attr",
    "blur",
    "brightness",
    "calc",
    "character-variant",
    "circle",
    "clamp",
    "color",
    "color-mix",
    "conic-gradient",
    "contrast",
    "cos",
    "counter",
    "counters",
    "cubic-bezier",
    "drop-shadow",
    "ellipse",
    "env",
    "exp",
    "fit-content",
    "format",
    "grayscale",
    "hsl",
    "hsla",
    "hue-rotate",
    "hwb",
    "hypot",
    "inset",
    "invert",
    "lab",
    "lch",
    "light-dark",
    "linear",
    "linear-gradient",
    "local",
    "log",
    "matrix",
    "matrix3d",
    "max",
    "min",
    "minmax",
    "mod",
    "oklab",
    "oklch",
    "opacity",
    "ornaments",
    "path",
    "perspective",
    "polygon",
    "pow",
    "radial-gradient",
    "rect",
    "rem",
    "repeat",
    "repeating-conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "rgb",
    "rgba",
    "rotate",
    "rotate3d",
    "rotatex",
    "rotatey",
    "rotatez",
    "round",
    "saturate",
    "scale",
    "scale3d",
    "scalex",
    "scaley",
    "scalez",
    "sepia",
    "sign",
    "sin",
    "skew",
    "skewx",
    "skewy",
    "sqrt",
    "steps",
    "styleset",
    "stylistic",
    "swash",
    "symbols",
    "tan",
    "tech",
    "translate",
    "translate3d",
    "translatex",
    "translatey",
    "translatez",
    "var",
    "xywh",
];

/// The properties that run a script in some old browser.
const REFUSED: &[&str] = &["behavior", "behaviour", "-ms-behavior", "-moz-binding"];

/// The namespaces that a sheet may name for its selectors. They are names, and load nothing.
const NAMESPACES: &[&str] = &[
    "http://www.w3.org/1999/xhtml",
    "http://www.w3.org/2000/svg",
    "http://www.w3.org/1998/Math/MathML",
    "http://www.idpf.org/2007/ops",
    "http://www.w3.org/1999/xlink",
];

type Refused = ParseError<()>;
type Written = Result<String, Refused>;

fn refused() -> Refused {
    ParseError::custom(())
}

/// What the tokens are of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// A rule's selectors, or what an at-rule says before its block.
    Head,
    Value,
    /// One source of a font.
    Source,
}

/// What a block of declarations is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Style,
    FontFace,
}

struct Sheet<'a> {
    refs: &'a Refs,
}

/// A style sheet.
pub(super) fn sheet(css: &str, refs: &Refs) -> String {
    let mut out = String::new();
    Sheet { refs }.rules(&mut Parser::new(css), 0, &mut out);
    out
}

/// The declarations of a `style` attribute.
pub(super) fn declarations(css: &str, refs: &Refs) -> String {
    Sheet { refs }.declarations(&mut Parser::new(css), Block::Style)
}

/// One value, as a presentation attribute of SVG has; none when it is refused.
pub(super) fn value(css: &str, refs: &Refs) -> Option<String> {
    let mut parser = Parser::new(css);
    Sheet { refs }.tokens(&mut parser, Part::Value, 0).ok()
}

/// Go past all that is left.
fn skip(parser: &mut Parser<'_>) -> Result<(), Refused> {
    while parser.next_including_whitespace_and_comments().is_ok() {}
    Ok(())
}

impl Sheet<'_> {
    fn rules(&self, parser: &mut Parser<'_>, depth: usize, out: &mut String) {
        loop {
            let start = parser.state();
            let Ok(token) = parser.next().cloned() else { return };
            match token {
                Token::CDO | Token::CDC | Token::Semicolon => {}
                Token::AtKeyword(name) => {
                    if let Ok(rule) = self.at_rule(&name.to_ascii_lowercase(), parser, depth) {
                        out.push_str(&rule);
                    }
                }
                _ => {
                    parser.reset(&start);
                    let head = parser
                        .parse_until_before(Delimiter::CurlyBracketBlock, |head| self.tokens(head, Part::Head, 0));
                    if parser.next().is_err() {
                        return;
                    }
                    let block = parser
                        .parse_nested_block(|block| Ok::<_, Refused>(self.declarations(block, Block::Style)))
                        .unwrap_or_default();
                    if let Ok(head) = head {
                        out.push_str(&format!("{head}{{{block}}}\n"));
                    }
                }
            }
        }
    }

    /// The rule after `@name`, written; the parser is past it whether or not it is.
    fn at_rule(&self, name: &str, parser: &mut Parser<'_>, depth: usize) -> Written {
        let head = parser.parse_until_before(Delimiter::CurlyBracketBlock | Delimiter::Semicolon, |head| match name {
            "import" => self.import(head),
            "namespace" => namespace(head),
            _ => self.tokens(head, Part::Head, 0),
        });
        let has_block = matches!(parser.next(), Ok(Token::CurlyBracketBlock));
        let is_statement = matches!(name, "import" | "namespace");
        if !has_block {
            let head = head?;
            return if is_statement {
                Ok(format!("@{name} {head};\n"))
            } else {
                Err(refused())
            };
        }
        let mut inner = String::new();
        let known = parser.parse_nested_block(|block| {
            match name {
                "media" | "supports" | "container" | "layer" | "keyframes" | "-webkit-keyframes" if depth < DEEPEST => {
                    self.rules(block, depth + 1, &mut inner);
                }
                "font-face" => inner = self.declarations(block, Block::FontFace),
                "page" | "counter-style" => inner = self.declarations(block, Block::Style),
                _ => {
                    skip(block)?;
                    return Ok(false);
                }
            }
            Ok::<_, Refused>(true)
        });
        let head = head?;
        if known? && !is_statement {
            Ok(format!("@{name} {head}{{{inner}}}\n"))
        } else {
            Err(refused())
        }
    }

    /// The sheet that `@import` names, a member of the package, and when it counts.
    fn import(&self, head: &mut Parser<'_>) -> Written {
        let address = head.expect_url_or_string()?;
        let Found::Member(Kind::Style, address) = self.refs.find(&address) else {
            return Err(refused());
        };
        let when = self.tokens(head, Part::Head, 0)?;
        let between = if when.is_empty() { "" } else { " " };
        Ok(format!("url(\"{address}\"){between}{when}"))
    }

    fn declarations(&self, parser: &mut Parser<'_>, block: Block) -> String {
        let mut out = String::new();
        while let Ok(token) = parser.next().cloned() {
            match token {
                Token::Semicolon => {}
                Token::Ident(name) => {
                    let value = parser.parse_until_after(Delimiter::Semicolon, |value| {
                        value.expect_colon()?;
                        self.value_of(&name, block, value)
                    });
                    if let Ok(value) = value {
                        // a string takes every character
                        let _ = serialize_identifier(&name, &mut out);
                        out.push(':');
                        out.push_str(&value);
                        out.push(';');
                    }
                }
                Token::AtKeyword(_) => {
                    let _ = parser.parse_until_before(Delimiter::CurlyBracketBlock | Delimiter::Semicolon, skip);
                    let _ = parser.next();
                }
                _ => {
                    let _ = parser.parse_until_after(Delimiter::Semicolon, skip);
                }
            }
        }
        out
    }

    fn value_of(&self, name: &str, block: Block, value: &mut Parser<'_>) -> Written {
        let name = name.to_ascii_lowercase();
        if REFUSED.contains(&name.as_str()) {
            return Err(refused());
        }
        if block == Block::FontFace && name == "src" {
            // the sources that are left, as one that names a font of some device's own is common
            let sources = value.parse_comma_separated_ignoring_errors(|source| self.tokens(source, Part::Source, 0));
            return if sources.is_empty() {
                Err(refused())
            } else {
                Ok(sources.join(","))
            };
        }
        if name == "unicode-range" {
            return characters(value);
        }
        self.tokens(value, Part::Value, 0)
    }

    /// All the tokens of `parser`, written, with no blank at either end.
    fn tokens(&self, parser: &mut Parser<'_>, part: Part, depth: usize) -> Written {
        if depth > DEEPEST {
            return Err(refused());
        }
        let mut out = String::new();
        let mut last = TokenSerializationType::Nothing;
        // a blank is written before what is after it: one at the end could be taken for a part of an escape, or be trimmed off one
        let mut is_apart = false;
        while let Ok(token) = parser.next_including_whitespace_and_comments().cloned() {
            let kind = token.serialization_type();
            let (text, end) = match &token {
                Token::WhiteSpace(_) => {
                    is_apart = !out.is_empty();
                    continue;
                }
                Token::Comment(_) => continue,
                // a backslash that begins no escape would begin one with what is written after it
                Token::Delim('\\') => return Err(refused()),
                Token::BadUrl(_)
                | Token::BadString(_)
                | Token::CloseParenthesis
                | Token::CloseSquareBracket
                | Token::CloseCurlyBracket
                | Token::CurlyBracketBlock
                | Token::Semicolon
                | Token::AtKeyword(_)
                | Token::CDO
                | Token::CDC => return Err(refused()),
                Token::UnquotedUrl(address) => (self.url(address, part)?, ""),
                Token::Function(name) if name.eq_ignore_ascii_case("url") => {
                    let address = parser.parse_nested_block(|inner| Ok::<_, Refused>(inner.expect_string_cloned()?))?;
                    (self.url(&address, part)?, "")
                }
                Token::Function(name) => {
                    if part != Part::Head && !FUNCTIONS.contains(&name.to_ascii_lowercase().as_str()) {
                        return Err(refused());
                    }
                    (token.to_css_string(), ")")
                }
                Token::ParenthesisBlock => ("(".to_string(), ")"),
                Token::SquareBracketBlock => ("[".to_string(), "]"),
                _ => (token.to_css_string(), ""),
            };
            if is_apart {
                out.push(' ');
            } else if last.needs_separator_when_before(kind) {
                out.push_str("/**/");
            }
            is_apart = false;
            out.push_str(&text);
            last = kind;
            if !end.is_empty() {
                out.push_str(&parser.parse_nested_block(|inner| self.tokens(inner, part, depth + 1))?);
                out.push_str(end);
                last = TokenSerializationType::Nothing;
            }
        }
        Ok(out)
    }

    /// `url()` of what the address leads to.
    fn url(&self, address: &str, part: Part) -> Written {
        let found = match part {
            // a selector has none, and what an at-rule asks of the browser needs none
            Part::Head => return Err(refused()),
            Part::Source => self.refs.load(address, Kind::Font).ok_or_else(refused)?,
            Part::Value => match self.refs.find(address) {
                Found::Own(id) => format!("#{id}"),
                _ => match self.refs.load(address, Kind::Picture) {
                    Some(address) => address,
                    None => return Ok("none".to_string()),
                },
            },
        };
        let mut out = "url(".to_string();
        let _ = serialize_string(&found, &mut out);
        out.push(')');
        Ok(out)
    }
}

/// The value of `unicode-range` as it is written: its tokens are of numbers and names, and written anew they would be others.
fn characters(value: &mut Parser<'_>) -> Written {
    let from = value.position();
    skip(value)?;
    let written = value.slice_from(from).trim();
    let is_range =
        |c: char| c.is_ascii_hexdigit() || c.is_ascii_whitespace() || matches!(c, 'u' | 'U' | '+' | '-' | '?' | ',');
    if written.is_empty() || !written.chars().all(is_range) {
        return Err(refused());
    }
    Ok(written.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
}

/// The prefix and the namespace of `@namespace`.
fn namespace(head: &mut Parser<'_>) -> Written {
    let mut out = String::new();
    if let Ok(prefix) = head.try_parse(Parser::expect_ident_cloned) {
        let _ = serialize_identifier(&prefix, &mut out);
        out.push(' ');
    }
    let address = head.expect_url_or_string()?;
    if !NAMESPACES.contains(&&*address) {
        return Err(refused());
    }
    let _ = serialize_string(&address, &mut out);
    Ok(out)
}
