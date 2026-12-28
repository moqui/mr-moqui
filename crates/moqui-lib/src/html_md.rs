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

//! HTML to markdown, for a page captured from the web (plans/archive/Autofill-Tools.md §3.10: the desktop app converts a
//! selection or an article in the host, so a server gets markdown and never a page's HTML) and for a document that is made a
//! page (plans/File-Opening.md).
//!
//! The output holds no raw HTML but the `<br>` of a document's table cell: a tag is never written, and `<` in text is
//! escaped. Headings, paragraphs, line breaks, bold, italic, strike, inline code, preformatted blocks (fenced), block
//! quotes, lists (nested, with whatever an item holds), tables and horizontal rules are kept. [`Options::resolve`] says
//! where a link or an image points: a link it gives nothing for is kept as its text alone. The images are listed in
//! [`Converted::images`]. Script, style, a page's navigation, forms and frames are dropped. Control characters are stripped.
//! With [`Pick::Article`] only the page's first `<article>` is converted, else its `<main>`, else its body as it is.
//!
//! [`convert`] is for a captured page: links absolute and only of `http`, `https` and `mailto`, images only of `http` and
//! `https`, and the page's header, footer and aside dropped as its chrome. With [`Options::document`] those are kept, what
//! the document hides is dropped, an image that is not kept leaves its alternative text, and of a drawing (`<svg>`) the
//! pictures in it are kept, as a book's cover often is one.

use std::cell::RefCell;
use std::collections::HashMap;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use html5ever::LocalName;
use indexmap::IndexSet;
use url::Url;

#[path = "html_md_inline.rs"]
mod inline;
#[path = "html_md_table.rs"]
mod table;

use inline::{destination, escape, line_start, longest_run, Marks, Piece, Place};
use table::Table;

/// What of the page is converted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// All of it (a selection's HTML).
    All,
    /// Its readable article: the first `<article>`, else `<main>`, else all of it.
    Article,
}

/// What an address in the HTML is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Link,
    Image,
}

/// How [`convert_with`] converts.
#[derive(Clone, Copy)]
pub struct Options<'a> {
    pub pick: Pick,
    /// The most bytes of markdown.
    pub most: usize,
    /// Whether the HTML is a document, not a page of the web: see the module's text.
    pub document: bool,
    /// Where an address of the HTML points in the markdown, or none for one that is not kept.
    pub resolve: &'a dyn Fn(&str, Target) -> Option<String>,
}

/// A page's markdown and the images it names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Converted {
    pub markdown: String,
    /// The addresses of its images as [`Options::resolve`] gave them, in order, each once.
    pub images: Vec<String>,
}

/// Elements whose content is not converted: not shown, or a control rather than text.
const DROPPED: [&str; 14] = [
    "script", "style", "head", "title", "template", "noscript", "iframe", "svg", "canvas", "nav", "form", "button",
    "select", "textarea",
];
/// A web page's chrome, dropped too when it is captured.
const CHROME: [&str; 3] = ["header", "footer", "aside"];
/// Elements that only begin and end a block.
const BLOCKS: [&str; 22] = [
    "p",
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "figure",
    "figcaption",
    "dl",
    "dt",
    "dd",
    "address",
    "center",
    "details",
    "summary",
    "fieldset",
    "legend",
    "hgroup",
    "caption",
    "body",
];
/// Elements with no content, whose start is all of them.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];

/// How deep a quote's marks and a list's indent are written: what is nested deeper is written at this depth.
const DEPTH_WRITTEN: usize = 32;
/// How many quotes, lists and items are kept open: what is nested deeper is in the last of them.
const MOST_OPEN: usize = 256;

/// Convert `html`, whose page is at `base`; `None` once its markdown is longer than `most` bytes (a list, a quote and a
/// table each repeat their marks on every line, so the markdown can be far longer than the page).
pub fn convert(html: &str, base: &Url, pick: Pick, most: usize) -> Option<Converted> {
    let resolve = |given: &str, target: Target| {
        let schemes: &[&str] = match target {
            Target::Link => &["http", "https", "mailto"],
            Target::Image => &["http", "https"],
        };
        of_scheme(base.join(given.trim()).ok()?, schemes)
    };
    convert_with(
        html,
        Options {
            pick,
            most,
            document: false,
            resolve: &resolve,
        },
    )
}

fn of_scheme(url: Url, schemes: &[&str]) -> Option<String> {
    schemes.contains(&url.scheme()).then(|| url.to_string())
}

/// `given` as it is written in a page, when it is an address of its own with one of `schemes`.
pub fn absolute(given: &str, schemes: &[&str]) -> Option<String> {
    of_scheme(Url::parse(given.trim()).ok()?, schemes)
}

/// Convert `html` as `options` say; `None` once its markdown is longer than [`Options::most`].
pub fn convert_with(html: &str, options: Options<'_>) -> Option<Converted> {
    let scope = match options.pick {
        Pick::All => None,
        Pick::Article => ["article", "main"]
            .into_iter()
            .find(|name| count_elements(html, name) > 0),
    };
    let sink = Sink {
        state: RefCell::new(State::new(options, scope)),
    };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(&crate::html_bounds::bounded(html)));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let mut state = tokenizer.sink.state.into_inner();
    state.finish();
    if state.is_over() {
        return None;
    }
    state.out.truncate(state.out.trim_end_matches('\n').len());
    if !state.out.is_empty() {
        state.out.push('\n');
    }
    Some(Converted {
        markdown: state.out,
        images: state.images.into_iter().collect(),
    })
}

/// How many `name` elements `html` begins (a quick scan, before a conversion picks its scope).
pub fn count_elements(html: &str, name: &str) -> usize {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{name}");
    lower
        .match_indices(&open)
        .filter(|(at, _)| {
            let next = lower[at + open.len()..].chars().next();
            next.is_some_and(|next| next == '>' || next.is_ascii_whitespace() || next == '/')
        })
        .count()
}

struct Sink<'a> {
    state: RefCell<State<'a>>,
}

impl TokenSink for Sink<'_> {
    type Handle = ();

    fn process_token(&self, token: Token, _line_number: u64) -> TokenSinkResult<()> {
        let mut state = self.state.borrow_mut();
        if state.is_over() {
            return TokenSinkResult::Continue;
        }
        match token {
            Token::TagToken(tag) => return state.tag(&tag),
            Token::CharacterTokens(text) => state.characters(&text),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// What was written last in the page, a quote or an item, which says what parts the next block from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Last {
    Nothing,
    Paragraph,
    /// A list, with whether it is ordered and has the other mark.
    List {
        ordered: bool,
        other: bool,
    },
    Block,
}

/// What a line is in, the page outermost.
enum Within {
    Quote {
        last: Last,
    },
    /// An item, with its mark until it is written.
    Item {
        mark: Option<String>,
        width: usize,
        /// Whether its line is right after a paragraph's, which its mark alone would make a heading.
        after_words: bool,
        last: Last,
    },
    /// A list, with the number of its next item. Its lines are its items'.
    List {
        ordered: bool,
        next: u32,
        /// Whether its items have the other mark, as the list right before it has the usual one.
        other: bool,
        started: bool,
        /// The width of its item before, and what was written last in that, while nothing follows it: a list that stands
        /// right in this one, between its items, is in that item.
        ended: Option<(usize, Last)>,
        /// Whether it is for an item that is in no list.
        assumed: bool,
    },
}

/// The marks and the link that are open, each as often as it was begun.
#[derive(Clone, Default)]
struct Inline {
    strike: usize,
    bold: usize,
    italic: usize,
    code: usize,
    /// The place in the block's links, and whether the link has shown anything yet.
    link: Option<(usize, bool)>,
}

struct State<'a> {
    options: Options<'a>,
    out: String,
    /// The block being written: its words, the addresses of its links, and the bytes of both.
    pieces: Vec<Piece>,
    links: Vec<String>,
    held: usize,
    /// The level of the heading it is.
    heading: Option<usize>,
    inline: Inline,
    /// The element the conversion keeps to (`article`, `main`), its depth while inside it, and whether it is.
    scope: Option<&'static str>,
    scope_depth: usize,
    in_scope: bool,
    /// Inside dropped content of a web page, how deep.
    dropped: usize,
    /// What is dropped of a document.
    skipping: Skipping,
    /// Inside `<pre>`, how deep: text is kept as it is.
    pre: usize,
    pre_text: String,
    /// What was written last in the page itself.
    last: Last,
    within: Vec<Within>,
    /// The quotes and lists begun past [`MOST_OPEN`] and not ended.
    beyond: usize,
    /// Whether the line written last is blank.
    blank: bool,
    table: Option<Table>,
    /// The cell being written, with what was open before it and how many tables are open in it.
    cell: Option<Cell>,
    images: IndexSet<String>,
    images_bytes: usize,
    over: bool,
}

struct Cell {
    around: Inline,
    tables: usize,
    columns: usize,
    rows: usize,
}

fn attr<'t>(tag: &'t Tag, name: &str) -> Option<&'t str> {
    tag.attrs
        .iter()
        .find(|attr| &*attr.name.local == name)
        .map(|attr| &*attr.value)
}

/// A number in an attribute, `least` where there is none.
fn number(tag: &Tag, name: &str, least: usize) -> usize {
    attr(tag, name).and_then(|n| n.trim().parse().ok()).unwrap_or(least)
}

/// Whether an element's own `style` hides it. A style sheet is never read.
pub fn is_hidden_style(style: &str) -> bool {
    style
        .split(';')
        .filter_map(|one| one.split_once(':'))
        .any(|(key, value)| {
            let key = key.trim();
            let value = value.split('!').next().unwrap_or_default().trim();
            (key.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none"))
                || (key.eq_ignore_ascii_case("visibility") && value.eq_ignore_ascii_case("hidden"))
        })
}

fn is_hidden(tag: &Tag) -> bool {
    // a page that is hidden until its script has run is a page
    !matches!(&*tag.name, "html" | "body")
        && (attr(tag, "hidden").is_some()
            || attr(tag, "aria-hidden").is_some_and(|value| value.trim() == "true")
            || attr(tag, "style").is_some_and(is_hidden_style))
}

/// The elements a document has open, so that what is hidden in it ends where its element does: by its own end, by that of
/// one around it, or by the start of the next where HTML lets the end be left out.
#[derive(Default)]
struct Skipping {
    open: Vec<LocalName>,
    count: HashMap<LocalName, usize>,
    /// The place in `open` of what is skipped.
    from: Option<usize>,
    /// Whether that is a drawing (`<svg>`) with nothing hidden begun in it, whose pictures are kept.
    drawing: bool,
    /// The lists and tables open within it.
    nested: usize,
}

impl Skipping {
    fn is_on(&self) -> bool {
        self.from.is_some()
    }

    fn is_nest(name: &str) -> bool {
        matches!(name, "ul" | "ol" | "menu" | "dl" | "table")
    }

    fn truncate(&mut self, to: usize) {
        while self.open.len() > to {
            let Some(name) = self.open.pop() else { break };
            if self.is_on() && Self::is_nest(&name) {
                self.nested = self.nested.saturating_sub(1);
            }
            if let Some(count) = self.count.get_mut(&name) {
                *count -= 1;
            }
        }
        if self.from.is_some_and(|from| self.open.len() <= from) {
            self.from = None;
            self.nested = 0;
            self.drawing = false;
        }
    }

    /// An element starts; `hidden` as it says, and `skip` when its content is dropped, for that or for what it is.
    fn start(&mut self, name: &LocalName, has_content: bool, hidden: bool, skip: bool) {
        if let Some(from) = self.from {
            if self.nested == 0 && ends_before(&self.open[from], name) {
                self.truncate(from);
            }
        }
        if !has_content {
            return;
        }
        if self.is_on() {
            self.nested += usize::from(Self::is_nest(name));
            self.drawing &= !hidden;
        } else if skip {
            self.from = Some(self.open.len());
            self.drawing = &**name == "svg" && !hidden;
        }
        self.open.push(name.clone());
        *self.count.entry(name.clone()).or_default() += 1;
    }

    /// An element ends. Whether that is a matter of what is skipped alone: its own end, or one within it.
    fn end(&mut self, name: &LocalName) -> bool {
        let from = self.from;
        if self.count.get(name).is_none_or(|count| *count == 0) {
            return from.is_some();
        }
        let Some(at) = self.open.iter().rposition(|open| open == name) else {
            return from.is_some();
        };
        self.truncate(at);
        from.is_some_and(|from| at >= from)
    }
}

/// Whether an element ends where `next` starts, as HTML has it.
fn ends_before(open: &str, next: &str) -> bool {
    match open {
        "head" => !matches!(
            next,
            "base" | "link" | "meta" | "title" | "style" | "script" | "noscript" | "template" | "head"
        ),
        "li" => next == "li",
        "dt" | "dd" => matches!(next, "dt" | "dd"),
        "td" | "th" => matches!(next, "td" | "th" | "tr" | "tbody" | "tfoot"),
        "tr" => matches!(next, "tr" | "tbody" | "tfoot"),
        "p" => {
            BLOCKS.contains(&next)
                || matches!(
                    next,
                    "ul" | "ol" | "menu" | "table" | "pre" | "blockquote" | "hr" | "form" | "nav"
                )
                || heading_level(next).is_some()
        }
        _ => false,
    }
}

fn heading_level(name: &str) -> Option<usize> {
    match name.as_bytes() {
        [b'h', level @ b'1'..=b'6'] => Some(usize::from(level - b'0')),
        _ => None,
    }
}

impl<'a> State<'a> {
    fn new(options: Options<'a>, scope: Option<&'static str>) -> Self {
        Self {
            options,
            out: String::new(),
            pieces: Vec::new(),
            links: Vec::new(),
            held: 0,
            heading: None,
            inline: Inline::default(),
            scope,
            scope_depth: 0,
            in_scope: scope.is_none(),
            dropped: 0,
            skipping: Skipping::default(),
            pre: 0,
            pre_text: String::new(),
            last: Last::Nothing,
            within: Vec::new(),
            beyond: 0,
            blank: false,
            table: None,
            cell: None,
            images: IndexSet::new(),
            images_bytes: 0,
            over: false,
        }
    }

    /// Whether the markdown is longer than it may be. What was written goes, so a page that is over takes no more memory.
    fn is_over(&mut self) -> bool {
        let held =
            self.out.len() + self.held + self.pre_text.len() + self.table.as_ref().map_or(0, Table::bytes_written);
        if !self.over && (held > self.options.most || self.images_bytes > self.options.most) {
            self.over = true;
            self.out = String::new();
            self.pieces = Vec::new();
            self.links = Vec::new();
            self.held = 0;
            self.pre_text = String::new();
            self.cell = None;
            self.table = None;
            self.inline.link = None;
            self.images.clear();
        }
        self.over
    }

    // ---------- lines ----------

    /// What goes before a line: the marks of the quotes it is in, and the indent of the items, or an item's own mark when the
    /// line `takes_mark`, as the first one of the item does.
    fn prefix(&mut self, takes_mark: bool) -> String {
        let mut out = String::new();
        let depth = self.within.len();
        let mut written = 0;
        for (at, within) in self.within.iter_mut().enumerate() {
            if matches!(within, Within::List { .. }) {
                continue;
            }
            written += 1;
            if written > DEPTH_WRITTEN && at + 1 < depth {
                continue;
            }
            match within {
                Within::Quote { .. } => out.push_str("> "),
                Within::Item { mark, width, .. } => match mark.take_if(|_| takes_mark) {
                    Some(mark) => out.push_str(&mark),
                    None => out.push_str(&" ".repeat(*width)),
                },
                Within::List { .. } => {}
            }
        }
        out
    }

    /// One line goes out in what it is in. False when the markdown is then longer than it may be.
    fn put_line(&mut self, line: &str) -> bool {
        let prefix = self.prefix(true);
        if line.is_empty() {
            self.out.push_str(prefix.trim_end());
        } else {
            self.out.push_str(&prefix);
            self.out.push_str(line);
        }
        self.out.push('\n');
        self.blank = false;
        self.out.len() <= self.options.most
    }

    /// A blank line goes out, but not a second one, and none at the start. It takes no item's mark.
    fn put_blank(&mut self) {
        if self.blank || self.out.is_empty() {
            return;
        }
        let prefix = self.prefix(false);
        self.out.push_str(prefix.trim_end());
        self.out.push('\n');
        self.blank = true;
    }

    /// What was written last in what the next block is in.
    fn last(&mut self) -> &mut Last {
        let within = self.within.iter_mut().rev().find_map(|within| match within {
            Within::Quote { last } | Within::Item { last, .. } => Some(last),
            Within::List { .. } => None,
        });
        within.unwrap_or(&mut self.last)
    }

    /// A block begins, with a blank line between it and what is before it.
    fn begin_block(&mut self, kind: Last) {
        match self.within.last_mut() {
            Some(Within::List { assumed: true, .. }) => {
                self.within.pop();
            }
            Some(Within::List { ended, .. }) => *ended = None,
            _ => {}
        }
        if *self.last() != Last::Nothing {
            self.put_blank();
        }
        *self.last() = kind;
    }

    // ---------- the block being written ----------

    /// The block being written ends: it goes out, or stays the cell's.
    fn end_block(&mut self) {
        if self.cell.is_some() {
            self.line_break();
            return;
        }
        let heading = self.heading;
        let place = if heading.is_some() {
            Place::Heading
        } else {
            Place::Paragraph
        };
        let text = self.take_words(place);
        if text.is_empty() {
            return;
        }
        self.heading = None;
        self.begin_block(if heading.is_some() {
            Last::Block
        } else {
            Last::Paragraph
        });
        if let Some(level) = heading {
            self.put_line(&format!("{} {text}", "#".repeat(level)));
            return;
        }
        for line in text.split('\n') {
            if !self.put_line(&line_start(line)) {
                return;
            }
        }
    }

    /// The words so far as markdown. The link that is open goes on in the next block.
    fn take_words(&mut self, place: Place) -> String {
        let text = if self.pieces.is_empty() {
            String::new()
        } else {
            inline::written(&self.pieces, &self.links, place)
        };
        self.pieces.clear();
        match self.inline.link.as_mut() {
            Some((link, _)) if *link < self.links.len() => {
                self.links.swap(0, *link);
                self.links.truncate(1);
                *link = 0;
            }
            _ => self.links.clear(),
        }
        self.held = self.links.first().map_or(0, String::len);
        text
    }

    fn marks(&self) -> Marks {
        Marks {
            strike: self.inline.strike > 0,
            bold: self.inline.bold > 0,
            italic: self.inline.italic > 0,
            code: self.inline.code > 0,
        }
    }

    fn push_text(&mut self, text: &str) {
        self.held += text.len();
        let marks = self.marks();
        let link = self.inline.link.as_mut().map(|(link, shown)| {
            *shown |= !text.trim().is_empty();
            *link
        });
        match self.pieces.last_mut() {
            Some(Piece::Text {
                text: before,
                marks: of,
                link: to,
            }) if *of == marks && *to == link => before.push_str(text),
            _ => self.pieces.push(Piece::Text {
                text: text.to_string(),
                marks,
                link,
            }),
        }
    }

    /// A space between words: none at the start of a line, and one of several.
    fn space(&mut self) {
        let wanted = match self.pieces.last() {
            None | Some(Piece::Break) => false,
            Some(Piece::Text { text, .. }) => !text.ends_with(' '),
            Some(Piece::Image { .. }) => true,
        };
        if wanted {
            self.push_text(" ");
        }
    }

    /// A line breaks. A second break in a row ends a paragraph, as markdown has no empty line within one.
    fn line_break(&mut self) {
        if self.cell.is_none() && self.heading.is_none() && matches!(self.pieces.last(), Some(Piece::Break)) {
            self.end_block();
        } else if !matches!(self.pieces.last(), None | Some(Piece::Break)) {
            self.held += 1;
            self.pieces.push(Piece::Break);
        }
    }

    fn characters(&mut self, text: &str) {
        if self.skipping.is_on() {
            let head = |from: usize| &*self.skipping.open[from] == "head" && self.skipping.open.len() == from + 1;
            if !self.skipping.from.is_some_and(head) || text.trim().is_empty() {
                return;
            }
            // words end a head whose end was left out
            self.skipping.truncate(self.skipping.from.unwrap_or_default());
        }
        if self.dropped > 0 || !self.in_scope {
            return;
        }
        if self.pre > 0 {
            self.pre_text
                .extend(text.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()));
            return;
        }
        let words = clean(text);
        if words.is_empty() {
            if text.chars().any(char::is_whitespace) {
                self.space();
            }
            return;
        }
        if text.starts_with(char::is_whitespace) {
            self.space();
        }
        self.push_text(&words);
        if text.ends_with(char::is_whitespace) {
            self.space();
        }
    }

    // ---------- tags ----------

    /// Whether a tag is of what is converted; else what the tokenizer does with what follows it.
    fn is_kept(&mut self, tag: &Tag, start: bool) -> Result<(), TokenSinkResult<()>> {
        let name: &str = &tag.name;
        let content = || match name {
            "script" => TokenSinkResult::RawData(RawKind::ScriptData),
            "style" | "iframe" | "noscript" => TokenSinkResult::RawData(RawKind::Rawtext),
            "title" | "textarea" => TokenSinkResult::RawData(RawKind::Rcdata),
            _ => TokenSinkResult::Continue,
        };
        let drops = DROPPED.contains(&name) || (!self.options.document && CHROME.contains(&name));
        if self.options.document {
            // an empty element of XHTML has no content, whatever HTML makes of it
            let has_content = !tag.self_closing && !VOID.contains(&name);
            if start {
                let hidden = is_hidden(tag);
                let skip = drops || hidden;
                self.skipping.start(&tag.name, has_content, hidden, skip);
                if name == "image" && self.skipping.drawing && !hidden && self.in_scope && self.pre == 0 {
                    self.image(tag, attr(tag, "href").or_else(|| attr(tag, "xlink:href")));
                }
                if drops && has_content {
                    return Err(content());
                }
                if skip || self.skipping.is_on() {
                    return Err(TokenSinkResult::Continue);
                }
            } else if self.skipping.end(&tag.name) || drops {
                return Err(TokenSinkResult::Continue);
            }
            return Ok(());
        }
        if drops {
            if start && !tag.self_closing {
                self.dropped += 1;
                return Err(content());
            }
            if !start {
                self.dropped = self.dropped.saturating_sub(1);
            }
            return Err(TokenSinkResult::Continue);
        }
        if self.dropped > 0 {
            return Err(TokenSinkResult::Continue);
        }
        Ok(())
    }

    /// The article's scope begins or ends.
    fn scope(&mut self, name: &str, start: bool) {
        if self.scope != Some(name) {
            return;
        }
        if start {
            if self.scope_depth == 0 && !self.in_scope && self.out.is_empty() {
                self.in_scope = true;
            }
            if self.in_scope {
                self.scope_depth += 1;
            }
        } else if self.in_scope {
            self.scope_depth = self.scope_depth.saturating_sub(1);
            if self.scope_depth == 0 {
                self.finish();
                self.in_scope = false;
                // only the first: nothing after it is kept
                self.scope = Some("\u{0}");
            }
        }
    }

    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name: &str = &tag.name;
        let start = tag.kind == TagKind::StartTag;
        self.scope(name, start);
        if let Err(result) = self.is_kept(tag, start) {
            return result;
        }
        if !self.in_scope {
            return TokenSinkResult::Continue;
        }
        if self.pre > 0 && name != "pre" {
            if name == "br" {
                self.pre_text.push('\n');
            }
            return TokenSinkResult::Continue;
        }
        self.element(tag, name, start);
        // an empty element of XHTML begins nothing
        if start && self.options.document && tag.self_closing && !VOID.contains(&name) {
            self.element(tag, name, false);
        }
        TokenSinkResult::Continue
    }

    fn element(&mut self, tag: &Tag, name: &str, start: bool) {
        let count = |of: &mut usize| *of = if start { *of + 1 } else { of.saturating_sub(1) };
        match (name, start) {
            ("strong" | "b", _) => count(&mut self.inline.bold),
            ("em" | "i", _) => count(&mut self.inline.italic),
            ("s" | "del" | "strike", _) => count(&mut self.inline.strike),
            ("code" | "kbd" | "samp" | "tt", _) => count(&mut self.inline.code),
            ("a", true) => self.begin_link(tag),
            ("a", false) => self.end_link(),
            ("img", true) => self.image(tag, attr(tag, "src")),
            ("br", _) => self.line_break(),
            ("pre", true) => {
                if self.pre == 0 {
                    self.end_block();
                    self.pre_text.clear();
                } else {
                    self.pre_line();
                }
                self.pre += 1;
            }
            ("pre", false) if self.pre > 0 => {
                self.pre -= 1;
                if self.pre == 0 {
                    self.preformatted();
                } else {
                    self.pre_line();
                }
            }
            ("table" | "tr" | "td" | "th", _) => self.table_tag(tag, name, start),
            // a cell has words and breaks alone
            _ if self.cell.is_some() => {
                if BLOCKS.contains(&name)
                    || matches!(name, "ul" | "ol" | "menu" | "li" | "blockquote" | "hr")
                    || heading_level(name).is_some()
                {
                    self.line_break();
                }
            }
            ("hr", true) => {
                self.end_block();
                // right after an item's own mark a rule of the same sign would be read with it
                let mark = self.within.iter().rev().find_map(|within| match within {
                    Within::Item { mark, .. } => mark.as_deref(),
                    _ => None,
                });
                let rule = match mark {
                    Some(mark) if !mark.starts_with('*') => "***",
                    _ => "---",
                };
                self.begin_block(Last::Block);
                self.put_line(rule);
            }
            ("blockquote" | "ul" | "ol" | "menu", true) if self.within.len() >= MOST_OPEN => {
                self.end_block();
                self.beyond += 1;
            }
            ("blockquote" | "ul" | "ol" | "menu", false) if self.beyond > 0 => {
                self.end_block();
                self.beyond -= 1;
            }
            ("li", _) if self.beyond > 0 => self.end_block(),
            ("blockquote", true) => {
                self.end_block();
                self.begin_block(Last::Block);
                self.within.push(Within::Quote { last: Last::Nothing });
            }
            ("blockquote", false) => self.end_quote(),
            ("ul" | "ol" | "menu", true) => {
                self.end_block();
                if let Some(Within::List {
                    ended, assumed: false, ..
                }) = self.within.last_mut()
                {
                    if let Some((width, last)) = ended.take() {
                        self.within.push(Within::Item {
                            mark: None,
                            width,
                            after_words: false,
                            last,
                        });
                    }
                }
                self.within.push(Within::List {
                    ordered: name == "ol",
                    next: list_number(tag, "start").unwrap_or(1),
                    other: false,
                    started: false,
                    ended: None,
                    assumed: false,
                });
            }
            ("ul" | "ol" | "menu", false) => {
                self.end_block();
                let list = |within: &Within| matches!(within, Within::List { assumed: false, .. });
                if let Some(at) = self.within.iter().rposition(list) {
                    self.end_item(at);
                    self.within.truncate(at);
                }
            }
            ("li", true) => self.begin_item(tag),
            ("li", false) => {
                self.end_block();
                if let Some(at) = self.innermost_list() {
                    self.end_item(at);
                }
            }
            _ => {
                if let Some(level) = heading_level(name) {
                    self.end_block();
                    self.heading = start.then_some(level);
                } else if BLOCKS.contains(&name) {
                    self.end_block();
                }
            }
        }
    }

    // ---------- links and images ----------

    fn begin_link(&mut self, tag: &Tag) {
        self.inline.link = None;
        let href = attr(tag, "href").and_then(|href| (self.options.resolve)(href, Target::Link));
        if let Some(href) = href.filter(|href| !href.is_empty()) {
            self.held += href.len();
            self.links.push(href);
            self.inline.link = Some((self.links.len() - 1, false));
        }
    }

    /// A link ends; one with nothing to show is shown as its address.
    fn end_link(&mut self) {
        if let Some((link, false)) = self.inline.link {
            if let Some(href) = self.links.get(link).cloned() {
                self.push_text(&href);
            }
        }
        self.inline.link = None;
    }

    fn image(&mut self, tag: &Tag, src: Option<&str>) {
        let alt = clean(attr(tag, "alt").unwrap_or_default());
        let src = src.and_then(|src| (self.options.resolve)(src, Target::Image));
        let Some(src) = src.filter(|src| !src.is_empty()) else {
            if self.options.document && !alt.is_empty() {
                self.push_text(&alt);
            }
            return;
        };
        let markdown = format!("![{}]({})", escape(&alt), destination(&src));
        self.held += markdown.len();
        let link = self.inline.link.as_mut().map(|(link, shown)| {
            *shown = true;
            *link
        });
        self.pieces.push(Piece::Image { markdown, link });
        let bytes = src.len();
        if self.images.insert(src) {
            self.images_bytes += bytes;
        }
    }

    // ---------- quotes, lists and preformatted text ----------

    fn end_quote(&mut self) {
        self.end_block();
        let quote = |within: &Within| matches!(within, Within::Quote { .. });
        let Some(at) = self.within.iter().rposition(quote) else {
            return;
        };
        self.within.truncate(at + 1);
        if *self.last() != Last::Nothing {
            // what follows is not read as more of the quote
            self.put_blank();
            self.blank = false;
        }
        self.within.truncate(at);
    }

    /// The place of the list whose item is open or comes next.
    fn innermost_list(&self) -> Option<usize> {
        self.within
            .iter()
            .rposition(|within| matches!(within, Within::List { .. }))
    }

    /// The open item of the list at `at` ends, with all that is open in it. One that held nothing is its mark alone.
    fn end_item(&mut self, at: usize) {
        if self.within.len() > at + 1 {
            self.within.truncate(at + 2);
            if let Some(Within::Item {
                mark: Some(_),
                after_words,
                ..
            }) = self.within.last()
            {
                if *after_words {
                    self.put_blank();
                }
                self.put_line("");
            }
            let item = self.within.pop();
            if let (Some(Within::Item { width, last, .. }), Some(Within::List { ended, .. })) =
                (item, self.within.last_mut())
            {
                *ended = Some((width, last));
            }
        }
    }

    fn begin_item(&mut self, tag: &Tag) {
        self.end_block();
        if let Some(at) = self.innermost_list() {
            // an item whose end was left out ends here
            self.end_item(at);
        } else {
            self.within.push(Within::List {
                ordered: false,
                next: 1,
                other: false,
                started: false,
                ended: None,
                assumed: true,
            });
        }
        let before = *self.last();
        let in_item = self
            .within
            .iter()
            .rev()
            .find(|within| !matches!(within, Within::List { .. }))
            .is_some_and(|within| matches!(within, Within::Item { .. }));
        // the marks this item's own is right after
        let marks = self.within.iter().rev().filter_map(|within| match within {
            Within::Item { mark, .. } => Some(mark.as_deref()),
            _ => None,
        });
        let dashes = marks.take(2).filter(|mark| *mark == Some("- ")).count();
        let Some(Within::List {
            ordered,
            next,
            other,
            started,
            ..
        }) = self.within.last_mut()
        else {
            return;
        };
        if let Some(value) = list_number(tag, "value").filter(|_| *ordered) {
            *next = value;
        }
        let first = !*started;
        if first {
            *started = true;
            // two lists of one kind with nothing between them have other marks, or they would be one; and three of the same
            // mark on a line are a rule
            *other = before
                == Last::List {
                    ordered: *ordered,
                    other: false,
                }
                || (!*ordered && dashes > 1);
        }
        let mark = match (*ordered, *other) {
            (true, other) => format!("{next}{} ", if other { ')' } else { '.' }),
            (false, true) => "* ".to_string(),
            (false, false) => "- ".to_string(),
        };
        let parted = match before {
            Last::Nothing => false,
            Last::List { .. } => first,
            // a list right after an item's words is read as one, when its number is 1
            Last::Paragraph => !in_item || (*ordered && *next != 1),
            Last::Block => true,
        };
        let list = Last::List {
            ordered: *ordered,
            other: *other,
        };
        *next = next.saturating_add(1).min(MOST_NUMBER);
        if parted {
            self.put_blank();
        }
        *self.last() = list;
        self.within.push(Within::Item {
            width: mark.len(),
            mark: Some(mark),
            after_words: before == Last::Paragraph && !parted,
            last: Last::Nothing,
        });
    }

    /// What follows in a preformatted text is on a line of its own.
    fn pre_line(&mut self) {
        if !self.pre_text.is_empty() && !self.pre_text.ends_with('\n') {
            self.pre_text.push('\n');
        }
    }

    /// A preformatted text goes out in its fence, or in a cell as lines of code.
    fn preformatted(&mut self) {
        let text = std::mem::take(&mut self.pre_text);
        let text = text.trim_matches('\n');
        if self.cell.is_some() {
            self.inline.code += 1;
            for line in text.lines() {
                self.push_text(line);
                self.line_break();
            }
            self.inline.code -= 1;
            return;
        }
        let fence = "`".repeat((longest_run(text) + 1).max(3));
        self.begin_block(Last::Block);
        self.put_line(&fence);
        for line in text.lines() {
            if !self.put_line(line) {
                return;
            }
        }
        self.put_line(&fence);
    }

    // ---------- tables ----------

    fn table_tag(&mut self, tag: &Tag, name: &str, start: bool) {
        // a table in a cell is the cell's text: a line for each of its rows
        if let Some(cell) = self.cell.as_mut() {
            let inner = match (name, start) {
                ("table", true) => {
                    cell.tables += 1;
                    true
                }
                ("table", false) if cell.tables > 0 => {
                    cell.tables -= 1;
                    true
                }
                _ => cell.tables > 0,
            };
            if inner {
                match name {
                    "td" | "th" => self.space(),
                    _ => self.line_break(),
                }
                return;
            }
        }
        match (name, start) {
            ("table", true) if self.table.is_none() => {
                self.end_block();
                self.table = Some(Table::default());
            }
            // a table right within one, not in a cell
            ("table", true) => {
                self.begin_cell(1, 1);
                if let Some(cell) = self.cell.as_mut() {
                    cell.tables = 1;
                }
            }
            ("table", false) => self.end_table(),
            ("tr", _) => {
                self.end_cell();
                match self.table.as_mut() {
                    Some(table) if start => table.begin_row(),
                    Some(table) => table.end_row(),
                    None => {}
                }
            }
            ("td" | "th", true) => {
                self.end_cell();
                self.begin_cell(number(tag, "colspan", 1), number(tag, "rowspan", 1));
            }
            _ => self.end_cell(),
        }
    }

    fn begin_cell(&mut self, columns: usize, rows: usize) {
        if self.table.is_none() {
            return;
        }
        // words of the table that are in no cell, as its caption
        self.end_block();
        if let Some((_, shown)) = self.inline.link.as_mut() {
            // a link around the table is that of its cells
            *shown = true;
        }
        self.cell = Some(Cell {
            around: self.inline.clone(),
            tables: 0,
            columns,
            rows,
        });
    }

    fn end_cell(&mut self) {
        let Some(cell) = self.cell.take() else { return };
        let breaks = self.options.document;
        // what was begun in the cell ends with it
        self.inline = cell.around;
        let text = self.take_words(Place::Cell { breaks });
        if let Some(table) = self.table.as_mut() {
            table.cell(text, cell.columns, cell.rows);
        }
    }

    fn end_table(&mut self) {
        self.end_cell();
        let Some(mut table) = self.table.take() else { return };
        self.end_block();
        table.end_row();
        let mut lines = table.lines().peekable();
        if lines.peek().is_none() {
            return;
        }
        self.begin_block(Last::Block);
        for line in lines {
            if !self.put_line(&line) {
                return;
            }
        }
    }

    /// The page ends, and what is open with it.
    fn finish(&mut self) {
        if self.pre > 0 {
            self.pre = 0;
            self.preformatted();
        }
        self.end_table();
        self.end_block();
        while let Some(at) = self.innermost_list() {
            self.end_item(at);
            self.within.truncate(at);
        }
    }
}

/// The largest number an item of a list has in markdown.
const MOST_NUMBER: u32 = 999_999_999;

fn list_number(tag: &Tag, name: &str) -> Option<u32> {
    let number: u32 = attr(tag, name)?.trim().parse().ok()?;
    Some(number.min(MOST_NUMBER))
}

/// Text as words: control characters dropped, white space one space.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "html_md_tests.rs"]
mod tests;
