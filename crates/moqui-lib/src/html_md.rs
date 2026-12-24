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

//! HTML to markdown, for a page captured from the web (plans/archive/Autofill-Tools.md §3.10): the desktop app converts a
//! selection or an article in the host, so a server gets markdown and never a page's HTML.
//!
//! The output holds no raw HTML: a tag is never written, and `<` in text is escaped. Headings, paragraphs, line
//! breaks, bold, italic, inline code, preformatted blocks (fenced), block quotes, lists (nested), simple tables and
//! horizontal rules are kept; a link is kept with its URL made absolute against the page's when it is `http`,
//! `https` or `mailto`, else as its text alone; an image is kept as `![alt](url)` for an `http` or `https` source, and
//! listed in [`Converted::images`] for the host to fetch. Script, style, a page's navigation, header, footer, aside,
//! forms and frames are dropped. Control characters are stripped. With [`Pick::Article`] only the page's first
//! `<article>` is converted, else its `<main>`, else its body as it is.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use indexmap::IndexSet;
use url::Url;

/// What of the page is converted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// All of it (a selection's HTML).
    All,
    /// Its readable article: the first `<article>`, else `<main>`, else all of it.
    Article,
}

/// A page's markdown and the images it names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Converted {
    pub markdown: String,
    /// The absolute `http` or `https` URLs of its images, in order, each once.
    pub images: Vec<String>,
}

/// Elements whose content is not converted: not shown, or a page's chrome rather than its text.
const DROPPED: [&str; 17] = [
    "script", "style", "head", "title", "template", "noscript", "iframe", "svg", "canvas", "nav", "header", "footer",
    "aside", "form", "button", "select", "textarea",
];

/// How deep a quote's marks and a list's indent are written: what is nested deeper is written at this depth.
const DEPTH_WRITTEN: usize = 32;

/// Convert `html`, whose page is at `base`; `None` once its markdown is longer than `most` bytes (a list, a quote and a
/// table each repeat their marks on every line, so the markdown can be far longer than the page).
pub fn convert(html: &str, base: &Url, pick: Pick, most: usize) -> Option<Converted> {
    let scope = match pick {
        Pick::All => None,
        Pick::Article => ["article", "main"].into_iter().find(|name| has_element(html, name)),
    };
    let sink = Sink {
        state: RefCell::new(State {
            base: Some(base.clone()),
            scope,
            in_scope: scope.is_none(),
            most,
            ..State::default()
        }),
    };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(&crate::html_bounds::bounded(html)));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let mut state = tokenizer.sink.state.into_inner();
    state.block();
    if state.is_over() {
        return None;
    }
    Some(Converted {
        markdown: tidy(&state.out),
        images: state.images.into_iter().collect(),
    })
}

/// Whether `html` has a `name` element (a quick scan, before the conversion picks its scope).
fn has_element(html: &str, name: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{name}");
    lower.match_indices(&open).any(|(at, _)| {
        lower[at + open.len()..]
            .chars()
            .next()
            .is_some_and(|next| next == '>' || next.is_ascii_whitespace() || next == '/')
    })
}

/// Blank lines collapsed to one, no trailing spaces past a hard break, one final newline.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let kept = if line.ends_with("  ") {
            format!("{}  ", line.trim_end())
        } else {
            line.trim_end().to_string()
        };
        if kept.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() && blank > 0 {
            out.push('\n');
        }
        blank = 0;
        out.push_str(&kept);
        out.push('\n');
    }
    let trimmed = out.trim_matches('\n');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

struct Sink {
    state: RefCell<State>,
}

impl TokenSink for Sink {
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

/// A list being written: ordered (with its next number) or not.
#[derive(Clone, Copy)]
struct List {
    ordered: bool,
    next: u32,
}

#[derive(Default)]
struct State {
    base: Option<Url>,
    out: String,
    /// The text of the block being written, its inline marks in it.
    line: String,
    /// The element the conversion keeps to (`article`, `main`), its depth while inside it, and whether it is.
    scope: Option<&'static str>,
    scope_depth: usize,
    in_scope: bool,
    /// Inside dropped content, how deep.
    dropped: usize,
    /// Inside `<pre>`, how deep: text is kept as it is.
    pre: usize,
    pre_text: String,
    quote: usize,
    lists: Vec<List>,
    /// The link being written: its absolute URL (none for one that is not kept) and where its text starts.
    link: Option<(Option<String>, usize)>,
    /// The table's rows of cells, and the cell being written.
    table: Option<Vec<Vec<String>>>,
    cell: Option<String>,
    /// The bytes of the table's cells so far.
    table_bytes: usize,
    images: IndexSet<String>,
    images_bytes: usize,
    /// The most bytes of markdown; past it nothing more is written ([`State::is_over`]).
    most: usize,
    over: bool,
}

fn attr(tag: &Tag, name: &str) -> Option<String> {
    tag.attrs
        .iter()
        .find(|attr| &*attr.name.local == name)
        .map(|attr| attr.value.to_string())
}

/// Escape the marks of markdown in text, so it is shown as it is.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A URL as a link's or an image's destination: what would end it, or a table's cell, percent-encoded. `Url` has done so
/// for most of an `http` URL, and for nearly nothing of a `mailto` one.
fn destination(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        if matches!(c, ' ' | '(' | ')' | '<' | '>' | '\\' | '|' | '`' | '"') {
            out.push_str(&format!("%{:02X}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

impl State {
    /// Whether the markdown is longer than it may be. What was written goes, so a page that is over takes no more memory.
    fn is_over(&mut self) -> bool {
        let held = self.out.len()
            + self.line.len()
            + self.pre_text.len()
            + self.cell.as_ref().map_or(0, String::len)
            + self.table_bytes;
        if !self.over && (held > self.most || self.images_bytes > self.most) {
            self.over = true;
            self.out = String::new();
            self.line = String::new();
            self.pre_text = String::new();
            self.cell = None;
            self.table = None;
            self.table_bytes = 0;
            self.link = None;
            self.images.clear();
        }
        self.over
    }

    /// The marks of the quotes a line is in.
    fn quote_marks(&self) -> String {
        "> ".repeat(self.quote.min(DEPTH_WRITTEN))
    }

    /// One line goes out in its quotes. False when the markdown is then longer than it may be.
    fn put_line(&mut self, quote: &str, line: &str) -> bool {
        self.out.push_str(quote);
        self.out.push_str(line);
        self.out.push('\n');
        self.out.len() <= self.most
    }

    fn base(&self) -> &Url {
        self.base
            .as_ref()
            .unwrap_or_else(|| unreachable!("the base is set before the tokens"))
    }

    /// A URL of the page made absolute, when its scheme is one of `schemes`.
    fn absolute(&self, given: &str, schemes: &[&str]) -> Option<String> {
        let url = self.base().join(given.trim()).ok()?;
        schemes.contains(&url.scheme()).then(|| url.to_string())
    }

    fn write(&mut self, text: &str) {
        if let Some(cell) = self.cell.as_mut() {
            cell.push_str(text);
        } else {
            self.line.push_str(text);
        }
    }

    /// The block being written ends: it goes out with its prefix (a quote's `>`, a list item's indent).
    fn block(&mut self) {
        let text = self.line.trim().to_string();
        self.line.clear();
        if text.is_empty() {
            return;
        }
        let quote = self.quote_marks();
        for line in text.lines() {
            if !self.put_line(&quote, line.trim_start()) {
                return;
            }
        }
        self.put_line(&quote, "");
    }

    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name: &str = &tag.name;
        let start = tag.kind == TagKind::StartTag;
        // the article's scope
        if let Some(scope) = self.scope {
            if name == scope {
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
                        self.block();
                        self.in_scope = false;
                        // only the first: nothing after it is kept
                        self.scope = Some("\u{0}");
                    }
                }
            }
        }
        if DROPPED.contains(&name) {
            if start && !tag.self_closing {
                self.dropped += 1;
                return match name {
                    "script" => TokenSinkResult::RawData(RawKind::ScriptData),
                    "style" | "iframe" | "noscript" => TokenSinkResult::RawData(RawKind::Rawtext),
                    "title" | "textarea" => TokenSinkResult::RawData(RawKind::Rcdata),
                    _ => TokenSinkResult::Continue,
                };
            }
            if !start {
                self.dropped = self.dropped.saturating_sub(1);
            }
            return TokenSinkResult::Continue;
        }
        if self.dropped > 0 || !self.in_scope {
            return TokenSinkResult::Continue;
        }
        if self.pre > 0 && name != "pre" {
            return TokenSinkResult::Continue;
        }
        match (name, start) {
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => {
                self.block();
                let level = name[1..].parse::<usize>().unwrap_or(1);
                self.line.push_str(&"#".repeat(level));
                self.line.push(' ');
            }
            ("p" | "div" | "section" | "article" | "main" | "figure" | "figcaption" | "dl" | "dt" | "dd", _)
            | ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) => self.end_block(),
            ("br", _) => {
                if let Some(cell) = self.cell.as_mut() {
                    cell.push(' ');
                } else {
                    self.line.push_str("  \n");
                }
            }
            ("hr", true) => {
                self.block();
                self.out.push_str("---\n\n");
            }
            ("strong" | "b", _) => self.write("**"),
            ("em" | "i", _) => self.write("*"),
            ("code" | "kbd" | "samp", _) => self.write("`"),
            ("blockquote", true) => {
                self.block();
                self.quote += 1;
            }
            ("blockquote", false) => {
                self.block();
                self.quote = self.quote.saturating_sub(1);
                // a plain blank line: what follows is not read as more of the quote
                self.out.push('\n');
            }
            ("ul" | "ol", true) => {
                self.end_block();
                let next = attr(tag, "start").and_then(|n| n.parse().ok()).unwrap_or(1);
                self.lists.push(List {
                    ordered: name == "ol",
                    next,
                });
            }
            ("ul" | "ol", false) => {
                self.block_tight();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.out.push('\n');
                }
            }
            ("li", true) => {
                self.block_tight();
                let depth = self.lists.len().saturating_sub(1).min(DEPTH_WRITTEN);
                let marker = match self.lists.last_mut() {
                    Some(list) if list.ordered => {
                        let n = list.next;
                        list.next += 1;
                        format!("{n}. ")
                    }
                    _ => "- ".to_string(),
                };
                self.line.push_str(&"  ".repeat(depth));
                self.line.push_str(&marker);
            }
            ("li", false) => self.block_tight(),
            ("pre", true) => {
                self.block();
                self.pre += 1;
                self.pre_text.clear();
            }
            ("pre", false) if self.pre > 0 => {
                self.pre -= 1;
                if self.pre == 0 {
                    let text = std::mem::take(&mut self.pre_text);
                    let fence = fence_for(&text);
                    let quote = self.quote_marks();
                    self.put_line(&quote, &fence);
                    for line in text.trim_matches('\n').lines() {
                        if !self.put_line(&quote, line) {
                            break;
                        }
                    }
                    self.put_line(&quote, &fence);
                    self.out.push('\n');
                }
            }
            ("a", true) => {
                let href = attr(tag, "href").and_then(|href| self.absolute(&href, &["http", "https", "mailto"]));
                let at = self.cell.as_ref().map_or(self.line.len(), String::len);
                self.link = Some((href, at));
                if self.link.as_ref().is_some_and(|(href, _)| href.is_some()) {
                    self.write("[");
                }
            }
            ("a", false) => {
                if let Some((Some(href), at)) = self.link.take() {
                    let text = self.cell.as_ref().unwrap_or(&self.line);
                    let empty = text.get(at + 1..).is_none_or(|t| t.trim().is_empty());
                    if empty {
                        self.write(&escape(&href));
                    }
                    self.write(&format!("]({})", destination(&href)));
                }
            }
            ("img", true) => {
                if let Some(src) = attr(tag, "src").and_then(|src| self.absolute(&src, &["http", "https"])) {
                    let alt = escape(&clean(&attr(tag, "alt").unwrap_or_default()));
                    self.write(&format!("![{alt}]({})", destination(&src)));
                    let bytes = src.len();
                    if self.images.insert(src) {
                        self.images_bytes += bytes;
                    }
                }
            }
            ("table", true) => {
                self.block();
                self.table = Some(Vec::new());
                self.table_bytes = 0;
            }
            ("tr", true) => {
                if let Some(rows) = self.table.as_mut() {
                    rows.push(Vec::new());
                }
            }
            ("td" | "th", true) => self.cell = Some(String::new()),
            ("td" | "th", false) => {
                if let (Some(cell), Some(rows)) = (self.cell.take(), self.table.as_mut()) {
                    if let Some(row) = rows.last_mut() {
                        let text = cell.split_whitespace().collect::<Vec<_>>().join(" ");
                        self.table_bytes += text.len();
                        row.push(text);
                    }
                }
            }
            ("table", false) => {
                if let Some(rows) = self.table.take() {
                    self.table_bytes = 0;
                    self.write_table(&rows);
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }

    /// A list item's line goes out with no blank line after it, as a tight list's.
    fn block_tight(&mut self) {
        let text = self.line.trim_end().to_string();
        self.line.clear();
        if text.trim().is_empty() {
            return;
        }
        let quote = self.quote_marks();
        for line in text.lines() {
            if !self.put_line(&quote, line) {
                return;
            }
        }
    }

    /// A block ends: tight inside a list, else with a blank line after it.
    fn end_block(&mut self) {
        if self.lists.is_empty() {
            self.block();
        } else {
            self.block_tight();
        }
    }

    fn write_table(&mut self, rows: &[Vec<String>]) {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return;
        }
        let row_text = |row: &Vec<String>| {
            let cells: Vec<&str> = (0..width).map(|i| row.get(i).map_or("", String::as_str)).collect();
            format!("| {} |", cells.join(" | "))
        };
        let mut rows = rows.iter().filter(|row| !row.is_empty());
        let Some(head) = rows.next() else {
            return;
        };
        self.put_line("", &row_text(head));
        self.put_line("", &format!("|{}", " --- |".repeat(width)));
        for row in rows {
            if !self.put_line("", &row_text(row)) {
                return;
            }
        }
        self.out.push('\n');
    }

    fn characters(&mut self, text: &str) {
        if self.dropped > 0 || !self.in_scope {
            return;
        }
        if self.pre > 0 {
            self.pre_text.push_str(
                &text
                    .chars()
                    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                    .collect::<String>(),
            );
            return;
        }
        let words = clean(text);
        if words.is_empty() {
            if text.chars().any(char::is_whitespace) && !self.line.ends_with(' ') && !self.line.is_empty() {
                self.write(" ");
            }
            return;
        }
        let lead = text.starts_with(char::is_whitespace) && !self.line.is_empty() && !self.line.ends_with(' ');
        let trail = text.ends_with(char::is_whitespace);
        if lead {
            self.write(" ");
        }
        self.write(&escape(&words));
        if trail {
            self.write(" ");
        }
    }
}

/// The fence of a preformatted text: longer than any run of its mark in the text, so no line of it closes the block.
fn fence_for(text: &str) -> String {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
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
