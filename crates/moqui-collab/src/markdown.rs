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

//! Markdown to and from a co-edited document: the `default` XML fragment of a Yjs document as `y-prosemirror` keeps a
//! Tiptap editor's content (`m-coedit`), so the server seeds the document from a page's text and writes the page's text
//! from it, and a browser editor reads and writes the same structure.
//!
//! Each node is an XML element named by its Tiptap type with its attributes (`heading` `level`, `orderedList` `start`,
//! `codeBlock` `language`, `image` `src` `alt` `title`, `tableCell` `colspan` `rowspan`); the text of a block is XML text
//! whose formatting attributes are the marks, each its name to its attributes (`bold: {}`, `link: {href}`). The nodes:
//! `paragraph`, `heading`, `blockquote`, `bulletList`, `orderedList`, `listItem`, `codeBlock`, `horizontalRule`,
//! `hardBreak`, `image`, `table`, `tableRow`, `tableHeader`, `tableCell`; the marks: `bold`, `italic`, `strike`,
//! `underline`, `code`, `link`. HTML in the markdown stays as its text, which is written back as it is, as is a wiki
//! link (`[[Page]]`); the markdown written is normalized (`-` bullets, `**` and `*`, fenced code), and a page is saved with what
//! nobody changed as its file has it ([`as_written`]).

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use yrs::types::text::Diff;
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlOut, XmlTextPrelim};
use yrs::{Any, Doc, GetString, Out, ReadTxn, Text, Transact, TransactionMut, Xml, XmlElementRef};

#[path = "markdown_keep.rs"]
mod keep;
pub use keep::as_written;
#[path = "markdown_rewrite.rs"]
mod rewrite;
pub use rewrite::{merge, merge_both, normal, rewrite, Merged};

/// The fragment the editor binds (Tiptap Collaboration's default `field`).
pub const FRAGMENT: &str = "default";

/// How deep quotes, lists and elements nest before the rest is written as plain text: in a page's text as it is read, and
/// in the document as it is written out. An editor's update may nest elements to any depth, and a render that recursed
/// once a level would overflow a worker's stack, which ends the process (plans/archive/Security-Review-Medium.md SEC-TLS-95).
pub const MAX_DEPTH: usize = 32;

/// The most a page's markdown may repeat of what its document holds once: the quote marks and indents before each line
/// of nested blocks, and the address of a link written for each stretch of it. Everything else written is a few bytes
/// for one of the document's, so this bounds the text of any document; a page a person writes repeats a small part of
/// it.
pub const MAX_REPEATED: usize = 32 << 20;

// ---------- the parsed tree ----------

#[derive(Clone, Debug, Default, PartialEq)]
struct Marks {
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    code: bool,
    link: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Inline {
    Text(String, Marks),
    HardBreak,
    /// In a table's cell; anywhere else an image is a block.
    Image(Block),
}

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Paragraph(Vec<Inline>),
    Heading(u8, Vec<Inline>),
    Blockquote(Vec<Block>),
    BulletList(Vec<Vec<Block>>),
    OrderedList(u64, Vec<Vec<Block>>),
    Code(Option<String>, String),
    Rule,
    Image {
        src: String,
        alt: String,
        title: String,
    },
    /// Rows, the first the header when `header` is true; each cell its inlines.
    Table {
        header: bool,
        rows: Vec<Vec<Vec<Inline>>>,
    },
}

/// What is being built while the events come.
enum Open {
    Blocks(Vec<Block>),
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Vec<Block>>),
    Item(Vec<Block>),
    Inlines(InlineKind, Vec<Inline>),
    Code(Option<String>, String),
    Table(Vec<Vec<Vec<Inline>>>, bool),
    Row(Vec<Vec<Inline>>),
}

#[derive(Clone, Copy, PartialEq)]
enum InlineKind {
    Paragraph,
    Heading(u8),
    Cell,
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// The blocks of a markdown text. Quotes, lists and their items nest at most [`MAX_DEPTH`] deep, as the elements they
/// become: one deeper is not opened, so what it holds is in the one around it, and the blocks are written and dropped in
/// bounded stack.
fn parse(markdown: &str) -> Vec<Block> {
    blocks_of(Parser::new_ext(markdown, options()))
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH
}

/// The blocks of the events of a markdown text, or of whole blocks of one.
fn blocks_of<'a>(events: impl IntoIterator<Item = Event<'a>>) -> Vec<Block> {
    let mut stack: Vec<Open> = vec![Open::Blocks(Vec::new())];
    let mut marks = Marks::default();
    // each quote, list and item started and not yet ended: whether it was opened
    let mut nest: Vec<bool> = Vec::new();
    let mut depth = 0_usize;
    // the text so far of a block of HTML
    let mut html = String::new();
    // inline content a list item or a cell gets without a paragraph event (a tight list)
    let ensure_inlines = |stack: &mut Vec<Open>| {
        if !matches!(stack.last(), Some(Open::Inlines(..))) {
            stack.push(Open::Inlines(InlineKind::Paragraph, Vec::new()));
        }
    };
    let push_block = |stack: &mut Vec<Open>, block: Block| match stack.last_mut() {
        Some(Open::Blocks(list) | Open::Quote(list) | Open::Item(list)) => list.push(block),
        _ => {
            // a block where inlines were open (an image in a tight item): close them first
            if let Some(Open::Inlines(kind, inlines)) = stack.pop() {
                if let Some(Open::Blocks(list) | Open::Quote(list) | Open::Item(list)) = stack.last_mut() {
                    if !inlines.is_empty() {
                        list.push(inline_block(kind, inlines));
                    }
                    list.push(block);
                }
            }
        }
    };
    for event in events {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    stack.push(Open::Inlines(InlineKind::Paragraph, Vec::new()));
                }
                Tag::Heading { level, .. } => {
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    stack.push(Open::Inlines(InlineKind::Heading(heading_level(level)), Vec::new()))
                }
                // past the cap a quote, or a list with no room for its items, is not opened
                Tag::BlockQuote(_) if depth >= MAX_DEPTH => {
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    nest.push(false);
                }
                // a list opens with room for its items, one level below it
                Tag::List(_) if depth + 1 >= MAX_DEPTH => {
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    nest.push(false);
                }
                Tag::BlockQuote(_) => {
                    nest.push(true);
                    depth += 1;
                    stack.push(Open::Quote(Vec::new()));
                }
                Tag::List(start) => {
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    nest.push(true);
                    depth += 1;
                    stack.push(Open::List(start, Vec::new()));
                }
                // an item of a list that was not opened is not opened either
                Tag::Item => {
                    let opened = nest.last().copied().unwrap_or(true);
                    nest.push(opened);
                    if opened {
                        depth += 1;
                        stack.push(Open::Item(Vec::new()));
                    } else if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                }
                Tag::CodeBlock(kind) => {
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split_whitespace()
                            .next()
                            .map(str::to_string)
                            .filter(|text| !text.is_empty()),
                        CodeBlockKind::Indented => None,
                    };
                    stack.push(Open::Code(language, String::new()));
                }
                Tag::Table(_) => stack.push(Open::Table(Vec::new(), false)),
                Tag::TableHead => {
                    if let Some(Open::Table(_, header)) = stack.last_mut() {
                        *header = true;
                    }
                    stack.push(Open::Row(Vec::new()));
                }
                Tag::TableRow => stack.push(Open::Row(Vec::new())),
                Tag::TableCell => stack.push(Open::Inlines(InlineKind::Cell, Vec::new())),
                Tag::Emphasis => marks.italic = true,
                Tag::Strong => marks.bold = true,
                Tag::Strikethrough => marks.strike = true,
                Tag::Link { dest_url, .. } => marks.link = Some(Arc::from(&*dest_url)),
                Tag::Image { dest_url, title, .. } => {
                    // the image's alt text comes as the text events up to its end
                    stack.push(Open::Code(
                        Some(format!("\u{0}image\u{0}{dest_url}\u{0}{title}")),
                        String::new(),
                    ));
                }
                Tag::HtmlBlock => {
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    html.clear();
                    stack.push(Open::Inlines(InlineKind::Paragraph, Vec::new()));
                }
                _ => {}
            },
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) if nest.last() == Some(&false) => {
                nest.pop();
                if matches!(stack.last(), Some(Open::Inlines(..))) {
                    close_inlines(&mut stack);
                }
            }
            Event::End(end) => match end {
                TagEnd::HtmlBlock => {
                    // HTML stays as its text, its lines parted by hard breaks, which `html_block` writes as the line breaks
                    // they were. The empty lines after it are not its own, nor is an indent before it, by which it would be a
                    // part of a list that it follows
                    for (at, line) in html
                        .trim_end_matches(['\n', '\r'])
                        .trim_start_matches(' ')
                        .split('\n')
                        .enumerate()
                    {
                        if let Some(Open::Inlines(_, inlines)) = stack.last_mut().filter(|_| at > 0) {
                            inlines.push(Inline::HardBreak);
                        }
                        push_text(&mut stack, line.trim_end_matches('\r'), &Marks::default());
                    }
                    close_inlines(&mut stack);
                }
                TagEnd::Paragraph | TagEnd::Heading(_) => close_inlines(&mut stack),
                TagEnd::BlockQuote(_) => {
                    nest.pop();
                    depth = depth.saturating_sub(1);
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    if let Some(Open::Quote(blocks)) = stack.pop() {
                        push_block(&mut stack, Block::Blockquote(blocks));
                    }
                }
                TagEnd::Item => {
                    nest.pop();
                    depth = depth.saturating_sub(1);
                    if matches!(stack.last(), Some(Open::Inlines(..))) {
                        close_inlines(&mut stack);
                    }
                    if let Some(Open::Item(blocks)) = stack.pop() {
                        if let Some(Open::List(_, items)) = stack.last_mut() {
                            items.push(if blocks.is_empty() {
                                vec![Block::Paragraph(Vec::new())]
                            } else {
                                blocks
                            });
                        }
                    }
                }
                TagEnd::List(_) => {
                    nest.pop();
                    depth = depth.saturating_sub(1);
                    if let Some(Open::List(start, items)) = stack.pop() {
                        let block = match start {
                            Some(start) => Block::OrderedList(start, items),
                            None => Block::BulletList(items),
                        };
                        push_block(&mut stack, block);
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some(Open::Code(language, mut text)) = stack.pop() {
                        if text.ends_with('\n') {
                            text.pop();
                        }
                        push_block(&mut stack, Block::Code(language, text));
                    }
                }
                TagEnd::Image => {
                    if let Some(Open::Code(Some(info), alt)) = stack.pop() {
                        let mut parts = info.trim_start_matches("\u{0}image\u{0}").splitn(2, '\u{0}');
                        let src = parts.next().unwrap_or_default().to_string();
                        let title = parts.next().unwrap_or_default().to_string();
                        // an image is a block of the editor: the text before it in its paragraph is a paragraph of its own
                        let image = Block::Image { src, alt, title };
                        if let Some(Open::Inlines(InlineKind::Cell, inlines)) = stack.last_mut() {
                            inlines.push(Inline::Image(image));
                        } else if let Some(Open::Inlines(kind, inlines)) = stack.last_mut() {
                            let before = std::mem::take(inlines);
                            let kind = *kind;
                            if let Some(Open::Inlines(..)) = stack.pop() {}
                            if !before.is_empty() {
                                push_block(&mut stack, inline_block(kind, before));
                            }
                            push_block(&mut stack, image);
                            stack.push(Open::Inlines(kind, Vec::new()));
                        } else {
                            push_block(&mut stack, image);
                        }
                    }
                }
                TagEnd::TableCell => {
                    if let Some(Open::Inlines(_, inlines)) = stack.pop() {
                        if let Some(Open::Row(cells)) = stack.last_mut() {
                            cells.push(inlines);
                        }
                    }
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    if let Some(Open::Row(cells)) = stack.pop() {
                        if let Some(Open::Table(rows, _)) = stack.last_mut() {
                            rows.push(cells);
                        }
                    }
                }
                TagEnd::Table => {
                    if let Some(Open::Table(rows, header)) = stack.pop() {
                        push_block(&mut stack, Block::Table { header, rows });
                    }
                }
                TagEnd::Emphasis => marks.italic = false,
                TagEnd::Strong => marks.bold = false,
                TagEnd::Strikethrough => marks.strike = false,
                TagEnd::Link => marks.link = None,
                _ => {}
            },
            Event::Text(text) => match stack.last_mut() {
                Some(Open::Code(_, code)) => code.push_str(&text),
                _ => {
                    ensure_inlines(&mut stack);
                    push_text(&mut stack, &text, &marks);
                }
            },
            Event::Code(text) => {
                ensure_inlines(&mut stack);
                let mut code = marks.clone();
                code.code = true;
                push_text(&mut stack, &text, &code);
            }
            Event::Html(text) => html.push_str(&text),
            Event::InlineHtml(tag) => match stack.last_mut() {
                Some(Open::Code(_, code)) => code.push_str(&tag),
                _ => {
                    ensure_inlines(&mut stack);
                    push_text(&mut stack, &tag.replace("\r\n", " ").replace('\n', " "), &marks);
                }
            },
            Event::SoftBreak => {
                ensure_inlines(&mut stack);
                push_text(&mut stack, " ", &marks);
            }
            Event::HardBreak => {
                ensure_inlines(&mut stack);
                if let Some(Open::Inlines(_, inlines)) = stack.last_mut() {
                    inlines.push(Inline::HardBreak);
                }
            }
            Event::Rule => push_block(&mut stack, Block::Rule),
            Event::TaskListMarker(done) => {
                ensure_inlines(&mut stack);
                push_text(&mut stack, if done { "[x] " } else { "[ ] " }, &Marks::default());
            }
            Event::FootnoteReference(name) => {
                ensure_inlines(&mut stack);
                push_text(&mut stack, &format!("[^{name}]"), &Marks::default());
            }
            _ => {}
        }
    }
    while stack.len() > 1 {
        match stack.last() {
            Some(Open::Inlines(..)) => close_inlines(&mut stack),
            _ => {
                stack.pop();
            }
        }
    }
    match stack.pop() {
        Some(Open::Blocks(blocks)) => blocks,
        _ => Vec::new(),
    }
}

fn inline_block(kind: InlineKind, inlines: Vec<Inline>) -> Block {
    match kind {
        InlineKind::Heading(level) => Block::Heading(level, inlines),
        _ => Block::Paragraph(inlines),
    }
}

fn push_text(stack: &mut [Open], text: &str, marks: &Marks) {
    let Some(Open::Inlines(_, inlines)) = stack.last_mut() else {
        return;
    };
    if let Some(Inline::Text(last, last_marks)) = inlines.last_mut() {
        if last_marks == marks {
            last.push_str(text);
            return;
        }
    }
    if !text.is_empty() {
        inlines.push(Inline::Text(text.to_string(), marks.clone()));
    }
}

fn close_inlines(stack: &mut Vec<Open>) {
    let Some(Open::Inlines(kind, inlines)) = stack.pop() else {
        return;
    };
    if kind == InlineKind::Cell {
        stack.push(Open::Inlines(kind, inlines));
        return;
    }
    // a paragraph that held only an image (now taken out) leaves nothing
    if inlines.is_empty()
        && matches!(kind, InlineKind::Paragraph)
        && matches!(
            stack.last(),
            Some(Open::Item(_)) | Some(Open::Blocks(_)) | Some(Open::Quote(_))
        )
    {
        return;
    }
    if let Some(Open::Blocks(list) | Open::Quote(list) | Open::Item(list)) = stack.last_mut() {
        list.push(inline_block(kind, inlines));
    }
}

// ---------- into the document ----------

/// The formatting attributes of a run: each mark it has, and null for each it has not, as text inserted after a run
/// otherwise takes that run's marks.
fn mark_attributes(marks: &Marks) -> HashMap<Arc<str>, Any> {
    let empty = || Any::Map(Arc::new(HashMap::new()));
    let mut out = HashMap::new();
    for (on, name) in [
        (marks.bold, "bold"),
        (marks.italic, "italic"),
        (marks.strike, "strike"),
        (marks.underline, "underline"),
        (marks.code, "code"),
    ] {
        out.insert(Arc::from(name), if on { empty() } else { Any::Null });
    }
    let link = marks.link.as_ref().map_or(Any::Null, |href| {
        let mut link = HashMap::new();
        link.insert("href".to_string(), Any::String(Arc::clone(href)));
        Any::Map(Arc::new(link))
    });
    out.insert(Arc::from("link"), link);
    out
}

/// Write `inlines` into an element: text runs into XML texts with their marks, a hard break as its element between them.
fn write_inlines<F: XmlFragment>(txn: &mut TransactionMut, parent: &F, inlines: &[Inline]) {
    let mut text: Option<yrs::XmlTextRef> = None;
    for inline in inlines {
        match inline {
            Inline::Text(chunk, marks) => {
                let target = text.get_or_insert_with(|| parent.push_back(txn, XmlTextPrelim::new("")));
                let at = target.len(txn);
                target.insert_with_attributes(txn, at, chunk, mark_attributes(marks));
            }
            Inline::HardBreak => {
                text = None;
                parent.push_back(txn, XmlElementPrelim::empty("hardBreak"));
            }
            // a block, which is not written in a paragraph
            Inline::Image(_) => {}
        }
    }
}

fn element(txn: &mut TransactionMut, parent: &impl XmlFragment, name: &str) -> XmlElementRef {
    parent.push_back(txn, XmlElementPrelim::empty(name))
}

fn write_blocks(txn: &mut TransactionMut, parent: &impl XmlFragment, blocks: &[Block]) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) => {
                let node = element(txn, parent, "paragraph");
                write_inlines(txn, &node, inlines);
            }
            Block::Heading(level, inlines) => {
                let node = element(txn, parent, "heading");
                node.insert_attribute(txn, "level", Any::Number(yrs::Number::Float(f64::from(*level))));
                write_inlines(txn, &node, inlines);
            }
            Block::Blockquote(blocks) => {
                let node = element(txn, parent, "blockquote");
                write_blocks(txn, &node, blocks);
            }
            Block::BulletList(items) | Block::OrderedList(_, items) => {
                let node = element(
                    txn,
                    parent,
                    if matches!(block, Block::BulletList(_)) {
                        "bulletList"
                    } else {
                        "orderedList"
                    },
                );
                if let Block::OrderedList(start, _) = block {
                    node.insert_attribute(txn, "start", Any::Number(yrs::Number::Float(*start as f64)));
                }
                for item in items {
                    let item_node = element(txn, &node, "listItem");
                    // a list item starts with a paragraph
                    if !matches!(item.first(), Some(Block::Paragraph(_))) {
                        element(txn, &item_node, "paragraph");
                    }
                    write_blocks(txn, &item_node, item);
                }
            }
            Block::Code(language, text) => {
                let node = element(txn, parent, "codeBlock");
                if let Some(language) = language {
                    node.insert_attribute(txn, "language", Any::String(Arc::from(language.as_str())));
                }
                if !text.is_empty() {
                    node.push_back(txn, XmlTextPrelim::new(text.as_str()));
                }
            }
            Block::Rule => {
                element(txn, parent, "horizontalRule");
            }
            Block::Image { src, alt, title } => {
                let node = element(txn, parent, "image");
                node.insert_attribute(txn, "src", Any::String(Arc::from(src.as_str())));
                if !alt.is_empty() {
                    node.insert_attribute(txn, "alt", Any::String(Arc::from(alt.as_str())));
                }
                if !title.is_empty() {
                    node.insert_attribute(txn, "title", Any::String(Arc::from(title.as_str())));
                }
            }
            Block::Table { header, rows } => {
                let node = element(txn, parent, "table");
                for (index, row) in rows.iter().enumerate() {
                    let row_node = element(txn, &node, "tableRow");
                    for cell in row {
                        let cell_node = element(
                            txn,
                            &row_node,
                            if *header && index == 0 {
                                "tableHeader"
                            } else {
                                "tableCell"
                            },
                        );
                        cell_node.insert_attribute(txn, "colspan", Any::Number(yrs::Number::Float(1.0)));
                        cell_node.insert_attribute(txn, "rowspan", Any::Number(yrs::Number::Float(1.0)));
                        // the images are blocks of the cell, with a paragraph for what is before, between and after them
                        for part in cell.split_inclusive(|inline| matches!(inline, Inline::Image(_))) {
                            let (image, words) = match part.split_last() {
                                Some((Inline::Image(image), words)) => (Some(image), words),
                                _ => (None, part),
                            };
                            if !words.is_empty() {
                                let paragraph = element(txn, &cell_node, "paragraph");
                                write_inlines(txn, &paragraph, words);
                            }
                            if let Some(image) = image {
                                write_blocks(txn, &cell_node, std::slice::from_ref(image));
                            }
                        }
                        if cell.is_empty() {
                            element(txn, &cell_node, "paragraph");
                        }
                    }
                }
            }
        }
    }
}

/// Fill the empty document's fragment with a markdown text.
pub fn seed(doc: &Doc, markdown: &str) {
    seed_blocks(doc, &parse(markdown));
}

fn seed_blocks(doc: &Doc, blocks: &[Block]) {
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let mut txn = doc.transact_mut();
    if fragment.len(&txn) > 0 {
        return;
    }
    if blocks.is_empty() {
        element(&mut txn, &fragment, "paragraph");
        return;
    }
    write_blocks(&mut txn, &fragment, blocks);
}

/// Add a markdown text after the document's content (a capture appended to an open page, plans/archive/Autofill-Tools.md
/// §3.10).
pub fn append(doc: &Doc, markdown: &str) {
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let blocks = parse(markdown);
    if blocks.is_empty() {
        return;
    }
    let mut txn = doc.transact_mut();
    write_blocks(&mut txn, &fragment, &blocks);
}

// ---------- out of the document ----------

/// A document being written out: its transaction, and how much may still be repeated ([`MAX_REPEATED`]).
struct Page<'a, T> {
    txn: &'a T,
    left: Cell<Option<usize>>,
}

impl<T> Page<'_, T> {
    /// Whether `bytes` more may be repeated. Once they may not, nothing more is written: the page is refused.
    fn repeat(&self, bytes: usize) -> bool {
        self.left.set(self.left.get().and_then(|left| left.checked_sub(bytes)));
        !self.is_over()
    }

    fn is_over(&self) -> bool {
        self.left.get().is_none()
    }
}

/// The markdown of the document's fragment.
///
/// # Errors
///
/// The text would repeat more than [`MAX_REPEATED`] bytes of the document.
pub fn render(doc: &Doc) -> Result<String, String> {
    render_within(doc, MAX_REPEATED)
}

fn render_within(doc: &Doc, max_repeated: usize) -> Result<String, String> {
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let txn = doc.transact();
    let page = Page {
        txn: &txn,
        left: Cell::new(Some(max_repeated)),
    };
    let mut out = String::new();
    render_blocks(&page, &fragment, "", &mut out, 0);
    if page.is_over() {
        return Err(format!(
            "its text would repeat quote marks, indents and link addresses for more than {max_repeated} bytes"
        ));
    }
    out.truncate(out.trim_end_matches('\n').len());
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

fn number_attribute<T: ReadTxn>(txn: &T, node: &XmlElementRef, name: &str) -> Option<f64> {
    match node.get_attribute(txn, name)? {
        Out::Any(Any::Number(yrs::Number::Float(value))) => Some(value),
        Out::Any(Any::Number(yrs::Number::Int(value))) => Some(value as f64),
        Out::Any(Any::String(text)) => text.parse().ok(),
        _ => None,
    }
}

fn text_attribute<T: ReadTxn>(txn: &T, node: &XmlElementRef, name: &str) -> Option<String> {
    match node.get_attribute(txn, name)? {
        Out::Any(Any::String(text)) => Some(text.to_string()),
        Out::Any(Any::Null | Any::Undefined) => None,
        Out::Any(other) => Some(other.to_string()),
        _ => None,
    }
}

fn children<T: ReadTxn>(txn: &T, node: &impl XmlFragment) -> Vec<XmlOut> {
    node.children(txn).collect()
}

/// `prefix` begins each line after the first of a block (a quote's `> `, a list item's indent). `depth` is how deep
/// `parent` is (the fragment is 0); an element below [`MAX_DEPTH`] is its plain text ([`flat_text`]).
fn render_blocks<T: ReadTxn>(
    page: &Page<'_, T>,
    parent: &impl XmlFragment,
    prefix: &str,
    out: &mut String,
    depth: usize,
) {
    render_blocks_in(page, parent, prefix, out, false, depth);
}

fn render_blocks_in<T: ReadTxn>(
    page: &Page<'_, T>,
    parent: &impl XmlFragment,
    prefix: &str,
    out: &mut String,
    in_item: bool,
    depth: usize,
) {
    let mut first = true;
    let mut previous: Option<String> = None;
    // as `previous`, past empty paragraphs, which markdown does not see
    let mut before: Option<String> = None;
    let mut alternated = false;
    // nothing but empty paragraphs so far
    let mut empty = true;
    for child in children(page.txn, parent) {
        if page.is_over() {
            return;
        }
        let XmlOut::Element(node) = child else {
            // text outside a block: a paragraph of it
            if let XmlOut::Text(text) = child {
                let inline = render_text(page, &text);
                if !inline.trim().is_empty() {
                    push_block_text(page, out, prefix, &mut first, &inline);
                }
            }
            continue;
        };
        let tag = node.tag().to_string();
        // a list right after a list of its kind takes the other marker, or markdown would read the two as one
        let alternate = before.as_deref() == Some(tag.as_str())
            && matches!(tag.as_str(), "bulletList" | "orderedList")
            && !alternated;
        let block = if depth >= MAX_DEPTH {
            Some(escape_text(&flat_text(page.txn, &node)))
        } else {
            render_block(page, &node, &tag, alternate, depth + 1)
        };
        if let Some(block) = block {
            if in_item && empty && previous.is_some() && block.trim().is_empty() {
                continue;
            }
            // in a list item a nested list follows its paragraph on the next line, so the list stays tight; and after an empty
            // paragraph anything does, or it would be no part of the item
            let tight = in_item
                && previous.as_deref() == Some("paragraph")
                && (empty || matches!(tag.as_str(), "bulletList" | "orderedList" | "taskList"));
            empty &= block.trim().is_empty();
            if tight {
                if !page.repeat(repeated(prefix, &block)) {
                    return;
                }
                out.push_str(prefix);
                let mut lines = block.split('\n');
                if let Some(line) = lines.next() {
                    out.push_str(line);
                }
                for line in lines {
                    out.push('\n');
                    out.push_str(prefix);
                    out.push_str(line);
                }
                out.push('\n');
                first = false;
            } else {
                push_block_text(page, out, prefix, &mut first, &block);
            }
            if !block.trim().is_empty() {
                alternated = alternate;
                before = Some(tag.clone());
            }
            previous = Some(tag);
        }
    }
}

/// The bytes `prefix` takes before the lines of `block`.
fn repeated(prefix: &str, block: &str) -> usize {
    if prefix.is_empty() {
        return 0;
    }
    let lines = 1 + block.bytes().filter(|byte| *byte == b'\n').count();
    prefix.len().saturating_mul(lines)
}

/// Add a block's text: blocks are parted by a blank line; every line but the very first gets the prefix.
fn push_block_text<T>(page: &Page<'_, T>, out: &mut String, prefix: &str, first: &mut bool, block: &str) {
    if !page.repeat(repeated(prefix, block)) {
        return;
    }
    if !*first {
        out.push_str(prefix.trim_end());
        out.push('\n');
        out.push_str(prefix);
    }
    *first = false;
    let mut lines = block.split('\n');
    if let Some(line) = lines.next() {
        out.push_str(line);
    }
    for line in lines {
        out.push('\n');
        if line.is_empty() {
            out.push_str(prefix.trim_end());
        } else {
            out.push_str(prefix);
            out.push_str(line);
        }
    }
    out.push('\n');
}

/// One block element, `depth` deep.
fn render_block<T: ReadTxn>(
    page: &Page<'_, T>,
    node: &XmlElementRef,
    tag: &str,
    alternate: bool,
    depth: usize,
) -> Option<String> {
    Some(match tag {
        "paragraph" => html_block(page, node).unwrap_or_else(|| render_inlines(page, node, depth)),
        "heading" => {
            let level = number_attribute(page.txn, node, "level").unwrap_or(1.0).clamp(1.0, 6.0) as usize;
            format!("{} {}", "#".repeat(level), render_inlines(page, node, depth))
        }
        "blockquote" => {
            let mut inner = String::new();
            render_blocks(page, node, "> ", &mut inner, depth);
            format!("> {}", inner.trim_end_matches('\n'))
        }
        "bulletList" | "orderedList" | "taskList" => {
            let ordered = tag == "orderedList";
            let mut number = number_attribute(page.txn, node, "start").unwrap_or(1.0) as u64;
            let mut items = Vec::new();
            for item in children(page.txn, node) {
                let XmlOut::Element(item) = item else { continue };
                let marker = match (ordered, alternate) {
                    (true, false) => format!("{number}. "),
                    (true, true) => format!("{number}) "),
                    (false, false) => "- ".to_string(),
                    (false, true) => "* ".to_string(),
                };
                number = number.saturating_add(1);
                let indent = " ".repeat(marker.len());
                let mut inner = String::new();
                if depth >= MAX_DEPTH {
                    inner = escape_text(&flat_text(page.txn, &item));
                } else {
                    render_blocks_in(page, &item, &indent, &mut inner, true, depth + 1);
                }
                items.push(format!("{marker}{}", inner.trim_end_matches('\n')));
            }
            items.join("\n")
        }
        "codeBlock" => {
            let language = text_attribute(page.txn, node, "language").unwrap_or_default();
            let code: String = children(page.txn, node)
                .into_iter()
                .filter_map(|child| match child {
                    XmlOut::Text(text) => Some(text.get_string(page.txn)),
                    _ => None,
                })
                .collect();
            let fence = if code.contains("```") { "~~~~" } else { "```" };
            format!("{fence}{language}\n{code}\n{fence}")
        }
        "horizontalRule" => "---".to_string(),
        "image" => {
            let src = text_attribute(page.txn, node, "src").unwrap_or_default();
            let alt = text_attribute(page.txn, node, "alt").unwrap_or_default();
            match text_attribute(page.txn, node, "title").filter(|title| !title.is_empty()) {
                Some(title) => format!("![{}]({src} \"{}\")", escape_text(&alt), title.replace('"', "\\\"")),
                None => format!("![{}]({src})", escape_text(&alt)),
            }
        }
        "table" => render_table(page, node, depth),
        // a node this mapping does not know: its text, so nothing written is lost
        _ => {
            let mut inner = String::new();
            render_blocks(page, node, "", &mut inner, depth);
            let inner = inner.trim_end_matches('\n').to_string();
            if inner.is_empty() {
                render_inlines(page, node, depth)
            } else {
                inner
            }
        }
    })
}

fn render_table<T: ReadTxn>(page: &Page<'_, T>, node: &XmlElementRef, depth: usize) -> String {
    let mut rows: Vec<(bool, Vec<String>)> = Vec::new();
    for row in children(page.txn, node) {
        let XmlOut::Element(row) = row else { continue };
        let mut cells = Vec::new();
        let mut header = true;
        for cell in children(page.txn, &row) {
            let XmlOut::Element(cell) = cell else { continue };
            header &= cell.tag().as_ref() == "tableHeader";
            let mut text = String::new();
            let mut after_image = true;
            for part in children(page.txn, &cell) {
                if let XmlOut::Element(part) = part {
                    let image = part.tag().as_ref() == "image";
                    if !text.is_empty() && !image && !after_image {
                        text.push_str("<br>");
                    }
                    after_image = image;
                    // a cell's part is three below the table: its row, its cell, then the part
                    let words = if image {
                        render_block(page, &part, "image", false, depth + 3).unwrap_or_default()
                    } else {
                        render_inlines(page, &part, depth + 3)
                    };
                    text.push_str(&words.replace('\n', " "));
                }
            }
            cells.push(text.replace('|', "\\|"));
        }
        rows.push((header && !cells.is_empty(), cells));
    }
    let columns = rows.iter().map(|(_, cells)| cells.len()).max().unwrap_or(1).max(1);
    // a short row is filled out to the others, as an editor keeps a table. Markdown reads it the same without that, so
    // a table that is mostly gaps is written as it is and its text stays about as long as its cells
    let cells: usize = rows.iter().map(|(_, cells)| cells.len()).sum();
    let filled = if columns.saturating_mul(rows.len()) <= cells.saturating_mul(4).saturating_add(64) {
        columns
    } else {
        1
    };
    let mut out = String::new();
    let mut line = |cells: &[String], width: usize| {
        out.push('|');
        for cell in cells {
            out.push(' ');
            out.push_str(cell);
            out.push_str(" |");
        }
        for _ in cells.len()..width {
            out.push_str("  |");
        }
        out.push('\n');
    };
    let mut body = rows.as_slice();
    // the header has every column, or the cells past it would not be read
    match rows.first() {
        Some((true, cells)) => {
            line(cells, columns);
            body = &rows[1..];
        }
        _ => line(&[], columns),
    }
    line(&vec!["---".to_string(); columns], columns);
    for (_, cells) in body {
        line(cells, filled);
    }
    out.pop();
    out
}

/// The marks of a run of text, from its formatting attributes.
fn marks_of(attributes: Option<&HashMap<Arc<str>, Any>>) -> Marks {
    let mut marks = Marks::default();
    let Some(attributes) = attributes else { return marks };
    for (name, value) in attributes {
        // y-prosemirror names a second mark of one type `name--hash`
        let base = name.split("--").next().unwrap_or(name);
        let on = !matches!(value, Any::Null | Any::Undefined | Any::Bool(false));
        match base {
            "bold" => marks.bold |= on,
            "italic" => marks.italic |= on,
            "strike" => marks.strike |= on,
            "underline" => marks.underline |= on,
            "code" => marks.code |= on,
            "link" => {
                if let Any::Map(map) = value {
                    if let Some(Any::String(href)) = map.get("href") {
                        marks.link = Some(Arc::clone(href));
                    }
                }
            }
            _ => {}
        }
    }
    marks
}

fn render_text<T: ReadTxn>(page: &Page<'_, T>, text: &yrs::XmlTextRef) -> String {
    let runs: Vec<(Arc<str>, Marks)> = text
        .diff(page.txn, |_| ())
        .into_iter()
        .filter_map(|Diff { insert, attributes, .. }| match insert {
            Out::Any(Any::String(chunk)) => Some((chunk, marks_of(attributes.as_deref()))),
            _ => None,
        })
        .collect();
    render_runs(page, &runs)
}

/// The inline markdown of a block's children: texts with their marks, hard breaks as a backslash and a new line. `node`
/// is `depth` deep; an element in it below [`MAX_DEPTH`] is its plain text.
fn render_inlines<T: ReadTxn>(page: &Page<'_, T>, node: &XmlElementRef, depth: usize) -> String {
    let mut out = String::new();
    for child in children(page.txn, node) {
        match child {
            XmlOut::Text(text) => out.push_str(&render_text(page, &text)),
            XmlOut::Element(element) if element.tag().as_ref() == "hardBreak" => out.push_str("\\\n"),
            XmlOut::Element(element) if depth >= MAX_DEPTH => {
                out.push_str(&escape_text(&flat_text(page.txn, &element)))
            }
            XmlOut::Element(element) => out.push_str(&render_inlines(page, &element, depth + 1)),
            XmlOut::Fragment(_) => {}
        }
    }
    out
}

/// The text of a paragraph that is HTML (the way [`parse`] reads a block of it): as it stands, where that reads back as the
/// paragraph.
fn html_block<T: ReadTxn>(page: &Page<'_, T>, node: &XmlElementRef) -> Option<String> {
    let children = children(page.txn, node);
    match children.first()? {
        XmlOut::Text(text) if text.get_string(page.txn).trim_start_matches(' ').starts_with('<') => {}
        _ => return None,
    }
    let mut stack = [Open::Inlines(InlineKind::Paragraph, Vec::new())];
    let mut text = String::new();
    for child in children {
        match child {
            XmlOut::Text(run) => {
                for Diff { insert, attributes, .. } in run.diff(page.txn, |_| ()) {
                    let Out::Any(Any::String(chunk)) = insert else {
                        return None;
                    };
                    if marks_of(attributes.as_deref()) != Marks::default() {
                        return None;
                    }
                    // a document from before may have the indent that the file had
                    let chunk = if text.is_empty() {
                        chunk.trim_start_matches(' ')
                    } else {
                        &chunk
                    };
                    push_text(&mut stack, chunk, &Marks::default());
                    text.push_str(chunk);
                }
            }
            XmlOut::Element(element) if element.tag().as_ref() == "hardBreak" => {
                if let [Open::Inlines(_, inlines)] = &mut stack {
                    inlines.push(Inline::HardBreak);
                }
                text.push('\n');
            }
            _ => return None,
        }
    }
    let [Open::Inlines(_, inlines)] = stack else {
        return None;
    };
    (parse(&text) == [Block::Paragraph(inlines)]).then_some(text)
}

/// The text of an element and of everything in it, in document order, read with a stack of its own and not by
/// recursion, so an element nested to any depth is read in bounded stack.
fn flat_text<T: ReadTxn>(txn: &T, node: &XmlElementRef) -> String {
    let mut out = String::new();
    let mut pending: Vec<XmlOut> = children(txn, node);
    pending.reverse();
    while let Some(next) = pending.pop() {
        match next {
            XmlOut::Text(text) => {
                // the texts of two blocks are parted by a space
                if !out.is_empty() && !out.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
                out.push_str(&text.get_string(txn));
            }
            XmlOut::Element(element) => {
                let mut inner = children(txn, &element);
                inner.reverse();
                pending.extend(inner);
            }
            XmlOut::Fragment(_) => {}
        }
    }
    out
}

/// A piece of a line of text as it is written.
enum Token {
    /// Plain text, escaped.
    Text(String),
    /// What begins or ends a mark.
    Mark { of: Mark, begins: bool },
    /// Code, and what is around a link's words.
    Other(String),
}

impl Token {
    fn as_str(&self) -> &str {
        match self {
            Self::Text(text) | Self::Other(text) => text,
            Self::Mark { of, begins: true } => of.begins(),
            Self::Mark { of, begins: false } => of.ends(),
        }
    }
}

/// Runs of text as markdown: the marks opened and closed in a stable order (link outside, then underline, bold, italic,
/// strike), so a run that keeps a mark of the one before it does not close and open it again.
fn render_runs<T>(page: &Page<'_, T>, runs: &[(Arc<str>, Marks)]) -> String {
    let mut out: Vec<Token> = Vec::new();
    let mut open = Vec::new();
    let mut index = 0;
    while index < runs.len() {
        // a link spans the runs that share its address
        let link = runs[index].1.link.clone();
        let end = runs[index..]
            .iter()
            .position(|(_, marks)| !same_link(marks.link.as_ref(), link.as_ref()))
            .map_or(runs.len(), |offset| index + offset);
        match link {
            Some(href) => {
                if !page.repeat(href.len()) {
                    break;
                }
                // a mark that goes on before or after the link is around it: beside its brackets it could not end or begin
                let of_all = |mark: &Mark| runs[index..end].iter().all(|(_, marks)| mark.of(marks));
                let after = |mark: &Mark| runs.get(end).is_some_and(|(_, marks)| mark.of(marks));
                let around = |mark: &Mark| of_all(mark) && (open.contains(mark) || after(mark));
                let around: Vec<Mark> = Mark::ALL.into_iter().filter(around).collect();
                close_but(&mut out, &mut open, |mark| around.contains(mark));
                for mark in &around {
                    if !open.contains(mark) {
                        out.push(Token::Mark {
                            of: *mark,
                            begins: true,
                        });
                        open.push(*mark);
                    }
                }
                out.push(Token::Other("[".to_string()));
                let mut within = Vec::new();
                for (text, marks) in &runs[index..end] {
                    render_run(&mut out, &mut within, text, marks, &around);
                }
                close_but(&mut out, &mut within, |_| false);
                out.push(Token::Other(format!("]({})", link_destination(&href))));
            }
            None => {
                for (text, marks) in &runs[index..end] {
                    render_run(&mut out, &mut open, text, marks, &[]);
                }
            }
        }
        index = end;
    }
    close_but(&mut out, &mut open, |_| false);
    joined(out)
}

/// The pieces as one text. Stars between a letter and a sign begin, or end, nothing, nor do the marks of a strike end there: the
/// letter is then written by its number, whose `&` and `;` are signs too.
fn joined(mut tokens: Vec<Token>) -> String {
    let sort = |token: &Token| match token {
        Token::Mark {
            of: Mark::Bold | Mark::Italic,
            ..
        } => Some('*'),
        Token::Mark { of: Mark::Strike, .. } => Some('~'),
        _ => None,
    };
    let by_number = |ch: char| format!("&#{};", u32::from(ch));
    let letter = |ch: char| ch.is_alphanumeric();
    // of the others only these are signs for certain
    let sign = |ch: char| ch.is_ascii_punctuation();
    let mut from = 0;
    while let Some(start) = tokens[from..]
        .iter()
        .position(|token| sort(token).is_some())
        .map(|at| from + at)
    {
        let of = sort(&tokens[start]);
        let end = tokens[start..]
            .iter()
            .position(|token| sort(token) != of)
            .map_or(tokens.len(), |at| start + at);
        let has = |wanted: bool| {
            tokens[start..end]
                .iter()
                .any(|token| matches!(token, Token::Mark { begins, .. } if *begins == wanted))
        };
        let (begins, ends) = (has(true) && of == Some('*'), has(false));
        let before = start
            .checked_sub(1)
            .and_then(|at| tokens[at].as_str().chars().next_back());
        let after = tokens.get(end).and_then(|token| token.as_str().chars().next());
        if let (Some(before), Some(after)) = (before, after) {
            if !before.is_whitespace() && !after.is_whitespace() {
                if begins && !letter(after) && !sign(before) {
                    if let Some(Token::Text(text)) = tokens.get_mut(start - 1) {
                        text.truncate(text.len() - before.len_utf8());
                        text.push_str(&by_number(before));
                    }
                }
                if ends && !letter(before) && !sign(after) {
                    if let Some(Token::Text(text)) = tokens.get_mut(end) {
                        text.replace_range(..after.len_utf8(), &by_number(after));
                    }
                }
            }
        }
        from = end;
    }
    tokens.iter().map(Token::as_str).collect()
}

/// Whether two runs have one address; the runs of a stretch of text share theirs, so it is not read for each.
fn same_link(one: Option<&Arc<str>>, other: Option<&Arc<str>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other) || one == other,
        (None, None) => true,
        _ => false,
    }
}

fn link_destination(href: &str) -> String {
    if href.contains(' ') || href.contains('(') || href.contains(')') {
        format!("<{}>", href.replace('>', "%3E"))
    } else {
        href.to_string()
    }
}

/// A mark that is written as what begins and ends it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Bold,
    Italic,
    Strike,
    Underline,
}

impl Mark {
    /// The tag of an underline is outside: a star beside it is one between a letter and a sign.
    const ALL: [Self; 4] = [Self::Underline, Self::Bold, Self::Italic, Self::Strike];

    fn of(self, marks: &Marks) -> bool {
        match self {
            Self::Bold => marks.bold,
            Self::Italic => marks.italic,
            Self::Strike => marks.strike,
            Self::Underline => marks.underline,
        }
    }

    fn begins(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Underline => "<u>",
        }
    }

    fn ends(self) -> &'static str {
        match self {
            Self::Underline => "</u>",
            _ => self.begins(),
        }
    }
}

/// End the open marks but those to `keep`, and with one what was opened after it. The spaces before come after: a mark does not
/// end beside one.
fn close_but(out: &mut Vec<Token>, open: &mut Vec<Mark>, keep: impl Fn(&Mark) -> bool) {
    let Some(depth) = open.iter().position(|mark| !keep(mark)) else {
        return;
    };
    let mut spaces = String::new();
    while let Some(Token::Text(text)) = out.last_mut() {
        spaces.insert_str(0, &text.split_off(text.trim_end().len()));
        if !text.is_empty() {
            break;
        }
        out.pop();
    }
    while open.len() > depth {
        if let Some(of) = open.pop() {
            out.push(Token::Mark { of, begins: false });
        }
    }
    if !spaces.is_empty() {
        out.push(Token::Text(spaces));
    }
}

/// Write a run after the others, in whose marks `open` it is; those `around` them all are not its own.
fn render_run(out: &mut Vec<Token>, open: &mut Vec<Mark>, text: &str, marks: &Marks, around: &[Mark]) {
    let has = |mark: &Mark| mark.of(marks) && !around.contains(mark);
    // close what this run does not have, and what was opened after it
    close_but(out, open, has);
    let words = text.trim_start();
    let mut text = text;
    // spaces alone begin no mark, and those before the words come before it
    if marks.code || !words.is_empty() {
        let opens: Vec<Mark> = Mark::ALL
            .into_iter()
            .filter(|mark| has(mark) && !open.contains(mark))
            .collect();
        if !opens.is_empty() && !marks.code && words.len() < text.len() {
            out.push(Token::Text(text[..text.len() - words.len()].to_string()));
            text = words;
        }
        for mark in opens {
            out.push(Token::Mark { of: mark, begins: true });
            open.push(mark);
        }
    }
    if marks.code {
        let fence = if text.contains('`') { "`` " } else { "`" };
        let end = if text.contains('`') { " ``" } else { "`" };
        out.push(Token::Other(format!("{fence}{text}{end}")));
    } else if !text.is_empty() {
        out.push(Token::Text(escape_text(text)));
    }
}

/// Text escaped only where markdown would read it as formatting: `\`, `*`, `` ` ``, `~~`, `_` at a word's edge, a
/// bracket pair followed by `(` (a link), and what would start a block at the start of a line. HTML and wiki links stay.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let ends = HtmlEnds::of(text);
    // up to here it is the tag that was written
    let mut tag_end = 0;
    let mut before = None;
    // the first `]` from here on, looked for again only once it is behind: the text is read once for all its brackets
    let mut close = text.find(']');
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if index < tag_end {
            before = Some(ch);
            continue;
        }
        if let Some(end) = ends
            .as_ref()
            .filter(|_| ch == '<')
            .and_then(|ends| html_tag(text, index, ends))
        {
            out.push_str(&text[index..end]);
            tag_end = end;
            continue;
        }
        let after = chars.peek().map(|(_, ch)| *ch);
        let at_line_start = index == 0 || before == Some('\n');
        match ch {
            '\\' | '*' | '`' => out.push('\\'),
            // what would be read as the character it names
            '&' if names_character(&text[index + 1..]) => out.push('\\'),
            '~' if after == Some('~') || before == Some('~') => out.push('\\'),
            '_' if !(before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric)) => {
                out.push('\\')
            }
            '[' => {
                if close.is_some_and(|at| at < index) {
                    close = text[index..].find(']').map(|at| index + at);
                }
                // at the start of a line `[text]:` would be the address of a link
                if at_line_start && close.is_some_and(|at| text[at + 1..].starts_with(':')) {
                    out.push('\\');
                    out.push(ch);
                    before = Some(ch);
                    continue;
                }
                // `[text](` starts here
                if close.is_some_and(|at| text[at + 1..].starts_with('(')) {
                    out.push('\\');
                }
            }
            '#' | '>' | '+' | '=' if at_line_start => out.push('\\'),
            '-' if at_line_start && (after.is_none_or(char::is_whitespace) || after == Some('-')) => out.push('\\'),
            _ => {}
        }
        // `1. ` at the start of a line would start a numbered list
        if matches!(ch, '.' | ')') && after.is_none_or(char::is_whitespace) {
            let line = text[..index].trim_end_matches(|c: char| c.is_ascii_digit());
            if line.len() < index && (line.is_empty() || line.ends_with('\n')) {
                out.push('\\');
            }
        }
        out.push(ch);
        before = Some(ch);
    }
    out
}

/// Whether what follows a `&` makes it the name or number of a character.
fn names_character(rest: &str) -> bool {
    let name = rest.strip_prefix('#').unwrap_or(rest);
    let length = name.bytes().take(32).take_while(u8::is_ascii_alphanumeric).count();
    length > 0 && name.as_bytes().get(length) == Some(&b';')
}

/// Where the last of each thing that ends a part of a tag is in a text, so that it is looked for only where there is one.
struct HtmlEnds {
    double: Option<usize>,
    single: Option<usize>,
    comment: Option<usize>,
}

impl HtmlEnds {
    /// None for a text with no tag in it.
    fn of(text: &str) -> Option<Self> {
        text.contains('<').then(|| Self {
            double: text.rfind('"'),
            single: text.rfind('\''),
            comment: text.rfind("-->"),
        })
    }
}

/// The end of the tag or comment that begins at `start` of `text`, when it is one as markdown knows them: a backslash in it is no
/// escape.
fn html_tag(text: &str, start: usize, ends: &HtmlEnds) -> Option<usize> {
    let bytes = text.as_bytes();
    if text[start..].starts_with("<!--") {
        let from = start + 4;
        ends.comment.filter(|last| *last >= from)?;
        return text[from..].find("-->").map(|at| from + at + 3);
    }
    let past = |mut at: usize, wanted: fn(&u8) -> bool| {
        while bytes.get(at).is_some_and(wanted) {
            at += 1;
        }
        at
    };
    let closing = bytes.get(start + 1) == Some(&b'/');
    let name = start + 1 + usize::from(closing);
    bytes.get(name).filter(|first| first.is_ascii_alphabetic())?;
    let mut at = past(name, |byte| byte.is_ascii_alphanumeric() || *byte == b'-');
    loop {
        let next = past(at, u8::is_ascii_whitespace);
        match *bytes.get(next)? {
            b'>' => return Some(next + 1),
            b'/' if !closing && bytes.get(next + 1) == Some(&b'>') => return Some(next + 2),
            first if !closing && next > at && (first.is_ascii_alphabetic() || matches!(first, b'_' | b':')) => {}
            _ => return None,
        }
        at = past(next, |byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'.' | b'-')
        });
        let equals = past(at, u8::is_ascii_whitespace);
        if bytes.get(equals) != Some(&b'=') {
            continue;
        }
        let value = past(equals + 1, u8::is_ascii_whitespace);
        at = match *bytes.get(value)? {
            quote @ (b'"' | b'\'') => {
                let last = if quote == b'"' { ends.double } else { ends.single };
                last.filter(|last| *last > value)?;
                value + 2 + bytes[value + 1..].iter().position(|byte| *byte == quote)?
            }
            _ => {
                let end = past(value, |byte| {
                    !byte.is_ascii_whitespace() && !matches!(byte, b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')
                });
                (end > value).then_some(end)?
            }
        };
    }
}

#[cfg(test)]
#[path = "markdown_tests.rs"]
mod tests;
