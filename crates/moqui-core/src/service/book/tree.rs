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

//! A member's markup as a tree, read as a browser reads it, and written.
//!
//! - **XML** ([`Tree::of_xml`]) for what is well formed, which an EPUB's markup is by its rules. The names of the characters that
//!   HTML knows count as known, since the books that use them say no more than a document type, and so do those of a few plain
//!   characters that a page declares itself ([`Own`]).
//! - **HTML** ([`Tree::of_html`]) for what is not, by html5ever, as a browser that has no scripts.
//! - **Written** ([`Tree::write`]) always as well-formed XML, with each name and namespace in full. An XML parser gives the same
//!   tree back: the same elements in the same places and the same characters in the same texts, which no writing as HTML
//!   promises.
//!
//! Comments and processing instructions are left out. EPUB's positions count the elements, and the characters of the text
//! between two of them as one, so both stay as they were.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{ns, Attribute, ExpandedName, ParseOpts, QualName};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::Fault;

/// The most a tree may have, and how deep it may go: a browser stops at some 500 levels too.
const MOST_NODES: usize = 1_000_000;
const MOST_DEPTH: usize = 500;
/// The most attributes of an element, and namespaces known at a place.
const MOST_ATTRIBUTES: usize = 256;
/// The most names that a document's own type declares, how long one's value may be written, and the bytes it stands for.
const MOST_NAMES: usize = 1000;
const MOST_VALUE: usize = 80;
const MOST_PLAIN: usize = 8;

const XHTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";
const MATH: &str = "http://www.w3.org/1998/Math/MathML";
const EPUB: &str = "http://www.idpf.org/2007/ops";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// The namespace of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Space {
    None,
    Html,
    Svg,
    Math,
    Epub,
    Xlink,
    Xml,
    Other,
}

impl Space {
    fn of(address: &str) -> Self {
        match address {
            "" => Self::None,
            XHTML => Self::Html,
            SVG => Self::Svg,
            MATH => Self::Math,
            EPUB => Self::Epub,
            XLINK => Self::Xlink,
            XML => Self::Xml,
            _ => Self::Other,
        }
    }

    /// By the prefix that everybody writes for it, for a file that does not say what its prefix is.
    fn of_prefix(prefix: &str) -> Self {
        match prefix {
            "" => Self::None,
            "xml" => Self::Xml,
            "epub" => Self::Epub,
            "xlink" => Self::Xlink,
            "svg" => Self::Svg,
            "m" | "mml" | "math" => Self::Math,
            _ => Self::Other,
        }
    }

    fn address(self) -> &'static str {
        match self {
            Self::Svg => SVG,
            Self::Math => MATH,
            _ => XHTML,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Attr {
    pub(super) space: Space,
    pub(super) name: String,
    pub(super) value: String,
}

#[derive(Clone, Debug)]
pub(super) struct Element {
    pub(super) space: Space,
    pub(super) name: String,
    pub(super) attrs: Vec<Attr>,
}

impl Element {
    /// The value of the attribute `name` of no namespace.
    pub(super) fn attr(&self, name: &str) -> Option<&str> {
        self.attr_of(Space::None, name)
    }

    pub(super) fn attr_of(&self, space: Space, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|attr| attr.space == space && attr.name == name)
            .map(|attr| attr.value.as_str())
    }
}

#[derive(Clone, Debug)]
pub(super) enum What {
    Element(Element),
    Text(String),
    /// The document itself, a comment.
    Nothing,
}

#[derive(Clone, Debug)]
pub(super) struct Node {
    pub(super) what: What,
    pub(super) children: Vec<usize>,
    pub(super) parent: Option<usize>,
}

/// A document: its root element is a child of the first node.
#[derive(Clone, Debug)]
pub(super) struct Tree {
    pub(super) nodes: Vec<Node>,
}

/// How a file that breaks the rules of XML is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rules {
    /// Not at all: [`Fault::Damaged`].
    Kept,
    /// As far as it goes: the lists of a package, of which a browser reads none.
    Eased,
}

impl Tree {
    fn new() -> Self {
        Self {
            nodes: vec![Node {
                what: What::Nothing,
                children: Vec::new(),
                parent: None,
            }],
        }
    }

    fn add(&mut self, parent: usize, what: What) -> Result<usize, Fault> {
        if self.nodes.len() >= MOST_NODES {
            return Err(Fault::TooLarge);
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            what,
            children: Vec::new(),
            parent: Some(parent),
        });
        self.nodes[parent].children.push(id);
        Ok(id)
    }

    fn add_text(&mut self, parent: usize, text: &str) -> Result<(), Fault> {
        if text.is_empty() {
            return Ok(());
        }
        let last = self.nodes[parent].children.last().copied();
        if let Some(What::Text(before)) = last.map(|last| &mut self.nodes[last].what) {
            before.push_str(text);
            return Ok(());
        }
        self.add(parent, What::Text(text.to_string())).map(|_| ())
    }

    pub(super) fn element(&self, id: usize) -> Option<&Element> {
        match &self.nodes.get(id)?.what {
            What::Element(element) => Some(element),
            _ => None,
        }
    }

    /// The elements in `id`, not those within them.
    pub(super) fn elements(&self, id: usize) -> impl Iterator<Item = (usize, &Element)> {
        self.nodes[id]
            .children
            .iter()
            .filter_map(|child| Some((*child, self.element(*child)?)))
    }

    pub(super) fn root(&self) -> Option<usize> {
        self.elements(0).next().map(|(id, _)| id)
    }

    /// Each node under `id`, itself first, in the order of the document.
    pub(super) fn walk(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        let mut next = vec![id];
        std::iter::from_fn(move || {
            let id = next.pop()?;
            next.extend(self.nodes[id].children.iter().rev());
            Some(id)
        })
    }

    /// The words under `id`, their blanks as one.
    pub(super) fn words(&self, id: usize) -> String {
        let mut out = String::new();
        for id in self.walk(id) {
            if let What::Text(text) = &self.nodes[id].what {
                out.push_str(text);
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The tree of a well-formed document.
    ///
    /// # Errors
    ///
    /// [`Fault::Damaged`] for one that is not, or has no element at all; [`Fault::TooLarge`].
    pub(super) fn of_xml(text: &str, rules: Rules) -> Result<Self, Fault> {
        let mut tree = Self::new();
        let read = tree.read_xml(text, rules);
        match read {
            Err(Fault::Damaged) if rules == Rules::Eased => {}
            read => read?,
        }
        tree.root().map(|_| ()).ok_or(Fault::Damaged)?;
        Ok(tree)
    }

    fn read_xml(&mut self, text: &str, rules: Rules) -> Result<(), Fault> {
        let mut reader = Reader::from_str(text);
        let config = reader.config_mut();
        config.expand_empty_elements = true;
        // the names of end tags are compared here
        config.check_end_names = false;
        config.allow_unmatched_ends = true;
        config.allow_dangling_amp = rules == Rules::Eased;
        // the open elements, each with its name as written and the count of the namespaces known before it
        let mut open: Vec<(usize, String, usize)> = Vec::new();
        let mut spaces: Vec<(String, Space)> = Vec::new();
        let mut own = Own::default();
        loop {
            let event = reader.read_event().map_err(|_| Fault::Damaged)?;
            let parent = open.last().map_or(0, |(id, _, _)| *id);
            let text = match event {
                Event::Eof => break,
                Event::Start(tag) => {
                    if (parent == 0 && self.root().is_some()) || open.len() >= MOST_DEPTH {
                        return Err(if parent == 0 { Fault::Damaged } else { Fault::TooLarge });
                    }
                    let known = spaces.len();
                    let element = element_of(&tag, &mut spaces, &own, rules)?;
                    let id = self.add(parent, What::Element(element))?;
                    open.push((id, tag.name().into_inner().to_string(), known));
                    continue;
                }
                Event::End(tag) => {
                    let name = tag.name();
                    let at = open.iter().rposition(|(_, open, _)| *open == name.as_ref());
                    let is_last = at.is_some_and(|at| at + 1 == open.len());
                    if !is_last && rules == Rules::Kept {
                        return Err(Fault::Damaged);
                    }
                    if let Some(at) = at {
                        spaces.truncate(open[at].2);
                        open.truncate(at);
                    }
                    continue;
                }
                Event::Text(text) => text.xml10_content().into_owned(),
                Event::CData(text) => text.xml10_content().into_owned(),
                Event::GeneralRef(name) => match (own.character(&name), rules) {
                    (Some(text), _) => text,
                    (None, Rules::Kept) => return Err(Fault::Damaged),
                    (None, Rules::Eased) => format!("&{};", &*name),
                },
                Event::DocType(named) => {
                    own = Own::of(&named);
                    continue;
                }
                _ => continue,
            };
            if parent != 0 {
                self.add_text(parent, &text)?;
            } else if rules == Rules::Kept && !text.trim().is_empty() {
                return Err(Fault::Damaged);
            }
        }
        if open.is_empty() || rules == Rules::Eased {
            Ok(())
        } else {
            Err(Fault::Damaged)
        }
    }

    /// The tree a browser makes of `text` as HTML.
    ///
    /// # Errors
    ///
    /// [`Fault::TooLarge`]: the tree would have too many elements, or take more work than its tags account for.
    pub(super) fn of_html(text: &str) -> Result<Self, Fault> {
        let text = moqui_lib::html_bounds::bounded(text);
        let mut options = ParseOpts::default();
        options.tree_builder.scripting_enabled = false;
        let work = Rc::new(Work::default());
        let sink = Builder {
            tree: RefCell::new(Self::new()),
            work: Rc::clone(&work),
        };
        let mut parser = html5ever::parse_document(sink, options);
        let tags = text.bytes().filter(|byte| *byte == b'<').count();
        let most_looks = tags.saturating_mul(300).saturating_add(1_000_000);
        // a tag at a time: what one sets off is bounded by the elements those before it left
        for piece in text.split_inclusive('>') {
            parser.process(StrTendril::from_slice(piece));
            if work.elements.get() > MOST_NODES || work.looks.get() > most_looks {
                return Err(Fault::TooLarge);
            }
        }
        let tree = parser.finish();
        let mut deep = vec![0; tree.nodes.len()];
        for id in tree.walk(0) {
            deep[id] = tree.nodes[id].parent.map_or(0, |parent| deep[parent] + 1);
            if deep[id] > MOST_DEPTH {
                return Err(Fault::TooLarge);
            }
        }
        Ok(tree)
    }

    /// The document as XML. The names of its elements and attributes are ones that XML has: [`super::clean`] leaves no other.
    pub(super) fn write(&self) -> String {
        enum Next<'a> {
            Node(usize, Space),
            End(&'a str),
        }
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        let mut next: Vec<Next> = self
            .root()
            .map(|root| Next::Node(root, Space::None))
            .into_iter()
            .collect();
        while let Some(one) = next.pop() {
            let (id, within) = match one {
                Next::End(name) => {
                    out.push_str("</");
                    out.push_str(name);
                    out.push('>');
                    continue;
                }
                Next::Node(id, within) => (id, within),
            };
            let element = match &self.nodes[id].what {
                What::Element(element) => element,
                What::Text(text) => {
                    escape(text, false, &mut out);
                    continue;
                }
                What::Nothing => continue,
            };
            out.push('<');
            out.push_str(&element.name);
            if element.space != within {
                out.push_str(&format!(" xmlns=\"{}\"", element.space.address()));
            }
            if within == Space::None {
                out.push_str(&format!(" xmlns:epub=\"{EPUB}\""));
            }
            for attr in &element.attrs {
                out.push(' ');
                out.push_str(match attr.space {
                    Space::Xml => "xml:",
                    Space::Epub => "epub:",
                    _ => "",
                });
                out.push_str(&attr.name);
                out.push_str("=\"");
                escape(&attr.value, true, &mut out);
                out.push('"');
            }
            let children = &self.nodes[id].children;
            let is_void = element.space != Space::Html
                || ["area", "br", "col", "hr", "img", "link", "meta", "wbr"].contains(&element.name.as_str());
            if children.is_empty() && is_void {
                out.push_str("/>");
                continue;
            }
            out.push('>');
            next.push(Next::End(&element.name));
            next.extend(children.iter().rev().map(|child| Next::Node(*child, element.space)));
        }
        out
    }
}

/// `text` as XML writes it. A character that XML has not is one that stands for it, so that all others keep their places.
fn escape(text: &str, attribute: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\t' | '\n' if attribute => out.push_str(if c == '\t' { "&#9;" } else { "&#10;" }),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
}

/// What `&name;` stands for: a character by its number, or by a name that XML or HTML has.
fn character(name: &str) -> Option<String> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return char::from_u32(code.ok()?).filter(|c| *c != '\0').map(String::from);
    }
    if let Some(text) = quick_xml::escape::resolve_xml_entity(name) {
        return Some(text.to_string());
    }
    // a name that only begins others is there with no character
    let &(first, second) = html5ever::data::NAMED_ENTITIES.get(&format!("{name};"))?;
    let text: String = [first, second]
        .into_iter()
        .filter(|code| *code != 0)
        .filter_map(char::from_u32)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// The names that a document's own type declares, each with what it stands for: a few plain characters, so nothing grows by
/// them, or `None` for one that stands for more, which counts as not known.
#[derive(Default)]
struct Own(HashMap<String, Option<String>>);

impl Own {
    /// Those in the part in brackets of a document type; its other declarations are passed over.
    fn of(document_type: &str) -> Self {
        let mut own = Self::default();
        let Some((_, mut rest)) = document_type.split_once('[') else {
            return own;
        };
        while let Some((_, markup)) = rest.split_once('<') {
            rest = if let Some(comment) = markup.strip_prefix("!--") {
                after(comment, "-->")
            } else if markup.starts_with('?') {
                after(markup, "?>")
            } else {
                let (declared, next) = declaration(markup);
                if let Some(entity) = declared.strip_prefix("!ENTITY").filter(|_| own.0.len() < MOST_NAMES) {
                    own.add(entity.trim());
                }
                next
            };
        }
        own
    }

    /// Add `name "value"`. Of two of one name the first counts.
    fn add(&mut self, entity: &str) {
        let Some((name, value)) = entity.split_once(char::is_whitespace).filter(|(name, _)| *name != "%") else {
            return;
        };
        let value = value.trim();
        let quote = value.chars().next().filter(|quote| matches!(quote, '"' | '\''));
        let value = quote.and_then(|quote| Some(value[1..].split_once(quote)?.0));
        self.0
            .entry(name.to_string())
            .or_insert_with(|| value.and_then(plain_characters));
    }

    /// What `&name;` stands for.
    fn character(&self, name: &str) -> Option<String> {
        match self.0.get(name) {
            Some(own) if quick_xml::escape::resolve_xml_entity(name).is_none() => own.clone(),
            _ => character(name),
        }
    }
}

fn after<'a>(text: &'a str, end: &str) -> &'a str {
    text.split_once(end).map_or("", |(_, after)| after)
}

/// A declaration up to its `>`, which may be in quotes within it, and what is after it.
fn declaration(text: &str) -> (&str, &str) {
    let mut quoted = None;
    for (at, c) in text.char_indices() {
        match (quoted, c) {
            (None, '>') => return (&text[..at], &text[at + 1..]),
            (None, '"' | '\'') => quoted = Some(c),
            (Some(quote), c) if c == quote => quoted = None,
            _ => {}
        }
    }
    (text, "")
}

/// What an entity is declared to be, when that is a few characters, as they are or by their numbers.
fn plain_characters(value: &str) -> Option<String> {
    if value.len() > MOST_VALUE {
        return None;
    }
    let mut parts = value.split('&');
    let mut out = parts.next()?.to_string();
    for part in parts {
        let (number, rest) = part.split_once(';').filter(|(name, _)| name.starts_with('#'))?;
        out.push_str(&character(number)?);
        out.push_str(rest);
    }
    (out.len() <= MOST_PLAIN && !out.contains(['<', '&', '%'])).then_some(out)
}

/// An attribute's value as XML reads it: each blank a space, each `&name;` what it stands for.
fn value_of(raw: &str, own: &Own, rules: Rules) -> Result<String, Fault> {
    let raw = raw.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ");
    let mut parts = raw.split('&');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let named = part
            .split_once(';')
            .and_then(|(name, rest)| Some((own.character(name)?, rest)));
        match named {
            Some((text, rest)) => {
                out.push_str(&text);
                out.push_str(rest);
            }
            None if rules == Rules::Eased => {
                out.push('&');
                out.push_str(part);
            }
            None => return Err(Fault::Damaged),
        }
    }
    Ok(out)
}

fn element_of(
    tag: &BytesStart<'_>,
    spaces: &mut Vec<(String, Space)>,
    own: &Own,
    rules: Rules,
) -> Result<Element, Fault> {
    let mut written = Vec::new();
    for (at, attr) in tag.attributes().enumerate() {
        if at >= MOST_ATTRIBUTES {
            return Err(Fault::TooLarge);
        }
        let attr = match attr {
            Ok(attr) => attr,
            Err(_) if rules == Rules::Eased => continue,
            Err(_) => return Err(Fault::Damaged),
        };
        let name = attr.key.into_inner();
        let value = value_of(&attr.value, own, rules)?;
        match name.strip_prefix("xmlns") {
            Some("") => spaces.push((String::new(), Space::of(value.trim()))),
            Some(prefix) if prefix.starts_with(':') => spaces.push((prefix[1..].to_string(), Space::of(value.trim()))),
            _ => written.push((name.to_string(), value)),
        }
    }
    if spaces.len() > MOST_ATTRIBUTES {
        return Err(Fault::TooLarge);
    }
    let space_of = |prefix: &str| {
        let said = spaces.iter().rev().find(|(known, _)| known == prefix);
        said.map_or_else(|| Space::of_prefix(prefix), |(_, space)| *space)
    };
    let (prefix, name) = split_name(tag.name().into_inner());
    Ok(Element {
        space: space_of(prefix),
        name: name.to_string(),
        attrs: written
            .into_iter()
            .map(|(written, value)| {
                let (prefix, name) = split_name(&written);
                Attr {
                    space: if prefix.is_empty() {
                        Space::None
                    } else {
                        space_of(prefix)
                    },
                    name: name.to_string(),
                    value,
                }
            })
            .collect(),
    })
}

fn split_name(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

#[derive(Default)]
struct Work {
    elements: Cell<usize>,
    /// The elements that the tree builder looked at.
    looks: Cell<usize>,
}

fn count(cell: &Cell<usize>) {
    cell.set(cell.get().saturating_add(1));
}

/// An element of html5ever's, by its node of the tree.
struct Handle {
    id: usize,
    name: QualName,
    integration_point: bool,
}

/// html5ever's tree builder writes to a [`Tree`] through this.
struct Builder {
    tree: RefCell<Tree>,
    work: Rc<Work>,
}

impl Builder {
    fn node(&self, what: What) -> usize {
        count(&self.work.elements);
        let mut tree = self.tree.borrow_mut();
        tree.nodes.push(Node {
            what,
            children: Vec::new(),
            parent: None,
        });
        tree.nodes.len() - 1
    }

    fn unnamed(id: usize) -> Rc<Handle> {
        Rc::new(Handle {
            id,
            name: QualName::new(None, ns!(), "".into()),
            integration_point: false,
        })
    }

    fn take_out(tree: &mut Tree, id: usize) {
        let Some(parent) = tree.nodes[id].parent.take() else {
            return;
        };
        // mostly one of the last
        let children = &mut tree.nodes[parent].children;
        if let Some(at) = children.iter().rposition(|child| *child == id) {
            children.remove(at);
        }
    }

    /// Put `new` in `parent` at the place `at` of its children.
    fn put(&self, parent: usize, at: usize, new: NodeOrText<Rc<Handle>>) {
        let id = match new {
            NodeOrText::AppendNode(node) => node.id,
            NodeOrText::AppendText(text) => {
                let mut tree = self.tree.borrow_mut();
                let before = at.checked_sub(1).map(|at| tree.nodes[parent].children[at]);
                if let Some(What::Text(before)) = before.map(|before| &mut tree.nodes[before].what) {
                    before.push_str(&text);
                    return;
                }
                drop(tree);
                self.node(What::Text(text.to_string()))
            }
        };
        let mut tree = self.tree.borrow_mut();
        tree.nodes[id].parent = Some(parent);
        tree.nodes[parent].children.insert(at, id);
    }
}

/// An attribute's or an element's name as html5ever has it: HTML's own have no namespace, and one with a prefix keeps it in
/// its name.
fn attr_of(attr: Attribute) -> Attr {
    let name = attr.name.local.to_string();
    let (space, name) = match name.split_once(':') {
        Some((prefix, rest)) if attr.name.ns.is_empty() => (Space::of_prefix(prefix), rest.to_string()),
        _ => (Space::of(&attr.name.ns), name),
    };
    Attr {
        space,
        name,
        value: attr.value.to_string(),
    }
}

impl TreeSink for Builder {
    type Handle = Rc<Handle>;
    type Output = Tree;
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) -> Tree {
        self.tree.into_inner()
    }

    fn parse_error(&self, _: std::borrow::Cow<'static, str>) {}

    fn get_document(&self) -> Self::Handle {
        Self::unnamed(0)
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> ExpandedName<'a> {
        count(&self.work.looks);
        target.name.expanded()
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Self::Handle {
        let id = self.node(What::Element(Element {
            space: Space::of(&name.ns),
            name: name.local.to_string(),
            attrs: attrs.into_iter().map(attr_of).collect(),
        }));
        Rc::new(Handle {
            id,
            name,
            integration_point: flags.mathml_annotation_xml_integration_point,
        })
    }

    fn create_comment(&self, _: StrTendril) -> Self::Handle {
        Self::unnamed(self.node(What::Nothing))
    }

    fn create_pi(&self, _: StrTendril, _: StrTendril) -> Self::Handle {
        Self::unnamed(self.node(What::Nothing))
    }

    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        let at = self.tree.borrow().nodes[parent.id].children.len();
        self.put(parent.id, at, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        if self.tree.borrow().nodes[element.id].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    /// A template's contents are its children here: it is emptied with all it has.
    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        Rc::clone(target)
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        count(&self.work.looks);
        x.id == y.id
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Self::Handle, new: NodeOrText<Self::Handle>) {
        if let NodeOrText::AppendNode(node) = &new {
            Self::take_out(&mut self.tree.borrow_mut(), node.id);
        }
        let place = {
            let tree = self.tree.borrow();
            tree.nodes[sibling.id].parent.and_then(|parent| {
                let children = &tree.nodes[parent].children;
                Some((parent, children.iter().rposition(|child| *child == sibling.id)?))
            })
        };
        if let Some((parent, at)) = place {
            self.put(parent, at, new);
        }
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<Attribute>) {
        if let What::Element(element) = &mut self.tree.borrow_mut().nodes[target.id].what {
            for attr in attrs.into_iter().map(attr_of) {
                if element.attr_of(attr.space, &attr.name).is_none() {
                    element.attrs.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        Self::take_out(&mut self.tree.borrow_mut(), target.id);
    }

    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        let mut tree = self.tree.borrow_mut();
        let children = std::mem::take(&mut tree.nodes[node.id].children);
        for child in &children {
            tree.nodes[*child].parent = Some(new_parent.id);
        }
        tree.nodes[new_parent.id].children.extend(children);
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Self::Handle) -> bool {
        handle.integration_point
    }
}
