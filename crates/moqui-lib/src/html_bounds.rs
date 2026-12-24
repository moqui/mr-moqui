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

//! Bounds on HTML before a parser has it. html5ever compares each attribute of a tag with every other of the tag, and
//! its tree builder opens again, in each new block, the formatting elements an earlier one left open, so the work and
//! the memory of a text can grow with the square of its length. Text people write or paste has neither: a tag has a few
//! attributes, and what a block leaves open is little.
//!
//! [`bounded`] is asked by everything here that uses html5ever: it writes a tag with more than [`MAX_ATTRIBUTES`] as text.
//! [`builds`] is asked where a tree is built ([`crate::safe_html`]).

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{local_name, ns, Attribute, ExpandedName, ParseOpts, QualName};

/// The most attributes a tag may have. An XML element may have 1,000 (`crate::node`); in HTML a text's longest have a
/// dozen, and a long value (an image in the text) is one.
pub const MAX_ATTRIBUTES: u32 = 256;

/// `html` with the `<` of each tag that has more than [`MAX_ATTRIBUTES`] written `&lt;`, so the tag is shown as text; as
/// it is when it has none, which is every ordinary text.
pub fn bounded(html: &str) -> Cow<'_, str> {
    // an attribute takes two bytes at least: a letter and what ends it
    if html.len() <= 2 * MAX_ATTRIBUTES as usize {
        return Cow::Borrowed(html);
    }
    let mut over = Vec::new();
    each_tag(html, |at, attributes| {
        if attributes > MAX_ATTRIBUTES {
            over.push(at);
        }
    });
    if over.is_empty() {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len() + 3 * over.len());
    let mut from = 0;
    for at in over.into_iter().rev() {
        out.push_str(&html[from..at]);
        out.push_str("&lt;");
        from = at + 1;
    }
    out.push_str(&html[from..]);
    Cow::Owned(out)
}

/// The attributes still to come before the end of a tag, for each state the HTML tokenizer may be in there (its names, in
/// the order of the specification).
#[derive(Clone, Copy, Default)]
struct Left {
    tag_name: u32,
    before_name: u32,
    name: u32,
    after_name: u32,
    before_value: u32,
    double_quoted: u32,
    single_quoted: u32,
    unquoted: u32,
    after_quoted: u32,
    self_closing: u32,
}

impl Left {
    /// What is left before `byte`, given what is left after it.
    fn before(self, byte: u8) -> Self {
        // the byte starts an attribute's name
        let new = self.name.saturating_add(1);
        match byte {
            b'\t' | b'\n' | b'\x0c' | b'\r' | b' ' => Self {
                tag_name: self.before_name,
                name: self.after_name,
                unquoted: self.before_name,
                after_quoted: self.before_name,
                self_closing: self.before_name,
                ..self
            },
            b'/' => Self {
                tag_name: self.self_closing,
                before_name: self.self_closing,
                name: self.self_closing,
                after_name: self.self_closing,
                before_value: self.unquoted,
                after_quoted: self.self_closing,
                ..self
            },
            // the end of the tag, but in a quoted value
            b'>' => Self {
                double_quoted: self.double_quoted,
                single_quoted: self.single_quoted,
                ..Self::default()
            },
            b'=' => Self {
                before_name: new,
                name: self.before_value,
                after_name: self.before_value,
                before_value: self.unquoted,
                after_quoted: new,
                self_closing: new,
                ..self
            },
            b'"' => Self {
                before_name: new,
                after_name: new,
                before_value: self.double_quoted,
                double_quoted: self.after_quoted,
                after_quoted: new,
                self_closing: new,
                ..self
            },
            b'\'' => Self {
                before_name: new,
                after_name: new,
                before_value: self.single_quoted,
                single_quoted: self.after_quoted,
                after_quoted: new,
                self_closing: new,
                ..self
            },
            _ => Self {
                before_name: new,
                after_name: new,
                before_value: self.unquoted,
                after_quoted: new,
                self_closing: new,
                ..self
            },
        }
    }
}

/// Call `found` with the place and the number of attributes of each `<` that may start a tag, the last first. One in a
/// comment, a script or a quoted value is among them.
fn each_tag(html: &str, mut found: impl FnMut(usize, u32)) {
    let bytes = html.as_bytes();
    let mut left = Left::default();
    // of a tag whose name starts at the next byte, and at the one after it
    let (mut next, mut second) = (0, 0);
    for (at, &byte) in bytes.iter().enumerate().rev() {
        if byte == b'<' {
            let letter = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_alphabetic);
            if letter(at + 1) {
                found(at, next);
            } else if bytes.get(at + 1) == Some(&b'/') && letter(at + 2) {
                found(at, second);
            }
        }
        left = left.before(byte);
        second = next;
        next = left.tag_name;
    }
}

/// What building the tree of a text may take.
#[derive(Clone, Copy)]
struct Work {
    /// The elements made.
    elements: usize,
    /// The elements looked at.
    looks: usize,
}

/// A text with no more tags than this is built whatever it holds: its tree is small.
const FEW_TAGS: usize = 500;

impl Work {
    /// A text's ordinary elements are one a tag and a few the parser adds, and a tag looks at the elements around it.
    fn for_tags(tags: usize) -> Self {
        Self {
            elements: tags.saturating_mul(8).saturating_add(10_000),
            looks: tags.saturating_mul(300).saturating_add(1_000_000),
        }
    }
}

/// Whether the tree of `html`, a fragment as [`crate::safe_html`] reads one, takes no more than its tags account for: it
/// is built once without being kept, and given up at the tag that goes over.
pub fn builds(html: &str) -> bool {
    let tags = html.bytes().filter(|byte| *byte == b'<').count();
    tags <= FEW_TAGS || builds_within(html, Work::for_tags(tags))
}

fn builds_within(html: &str, most: Work) -> bool {
    let done = Rc::new(Done::default());
    let mut parser = html5ever::parse_fragment(
        Tally(Rc::clone(&done)),
        ParseOpts::default(),
        QualName::new(None, ns!(html), local_name!("div")),
        Vec::new(),
        false,
    );
    // a tag at a time: what one sets off is bounded by the elements those before it left
    for piece in html.split_inclusive('>') {
        parser.process(StrTendril::from_slice(piece));
        if done.elements.get() > most.elements || done.looks.get() > most.looks {
            return false;
        }
    }
    true
}

#[derive(Default)]
struct Done {
    elements: Cell<usize>,
    looks: Cell<usize>,
}

fn count(cell: &Cell<usize>) {
    cell.set(cell.get().saturating_add(1));
}

/// A node of the tree that is not kept: what the tree builder asks of one.
struct Node {
    name: QualName,
    integration_point: bool,
}

/// The tree builder's sink that keeps no tree.
struct Tally(Rc<Done>);

impl Tally {
    fn node(name: QualName) -> Rc<Node> {
        Rc::new(Node {
            name,
            integration_point: false,
        })
    }
}

impl TreeSink for Tally {
    type Handle = Rc<Node>;
    type Output = ();
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) {}

    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> Self::Handle {
        Self::node(QualName::new(None, ns!(), local_name!("")))
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> ExpandedName<'a> {
        count(&self.0.looks);
        target.name.expanded()
    }

    fn create_element(&self, name: QualName, _: Vec<Attribute>, flags: ElementFlags) -> Self::Handle {
        count(&self.0.elements);
        Rc::new(Node {
            name,
            integration_point: flags.mathml_annotation_xml_integration_point,
        })
    }

    fn create_comment(&self, _: StrTendril) -> Self::Handle {
        self.get_document()
    }

    fn create_pi(&self, _: StrTendril, _: StrTendril) -> Self::Handle {
        self.get_document()
    }

    fn append(&self, _: &Self::Handle, _: NodeOrText<Self::Handle>) {}

    fn append_based_on_parent_node(&self, _: &Self::Handle, _: &Self::Handle, _: NodeOrText<Self::Handle>) {}

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        Rc::clone(target)
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        count(&self.0.looks);
        Rc::ptr_eq(x, y)
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, _: &Self::Handle, _: NodeOrText<Self::Handle>) {}

    fn add_attrs_if_missing(&self, _: &Self::Handle, _: Vec<Attribute>) {}

    fn remove_from_parent(&self, _: &Self::Handle) {}

    fn reparent_children(&self, _: &Self::Handle, _: &Self::Handle) {}

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Self::Handle) -> bool {
        handle.integration_point
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use html5ever::tokenizer::{BufferQueue, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};

    use super::*;

    /// The attributes of each tag, as the tokenizer reads them.
    #[derive(Default)]
    struct Tags(RefCell<Vec<u32>>);

    impl TokenSink for Tags {
        type Handle = ();

        fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
            if let Token::TagToken(tag) = token {
                self.0.borrow_mut().push(u32::try_from(tag.attrs.len()).unwrap());
            }
            TokenSinkResult::Continue
        }
    }

    #[test]
    fn attributes_are_counted_as_the_tokenizer_reads_them() {
        for html in [
            "<p>text</p>",
            r#"<a href="/x" title='two words' id=three data-four five = "5">link</a >"#,
            "<img src=a/b/c alt=\"\"/><br/><hr / class=x>",
            "<b a='1'b=\"2\"c d/e=f g= h i =j ='k' \"l\" 'm>text</b x y>",
            "<p\ta\nb\x0cc\r\nd>1 < 2 and <3 </ p><i\u{e9} \u{e9}=\u{e9} x>",
            "<div a=b>c</div><span title=\"a > b < c d e\" x>",
        ] {
            let tokenizer = Tokenizer::new(Tags::default(), TokenizerOpts::default());
            let input = BufferQueue::default();
            input.push_back(StrTendril::from_slice(html));
            let _ = tokenizer.feed(&input);
            tokenizer.end();
            let mut counted = Vec::new();
            each_tag(html, |_, attributes| counted.push(attributes));
            counted.reverse();
            assert_eq!(counted, *tokenizer.sink.0.borrow(), "{html}");
        }
    }

    #[test]
    fn a_tag_past_the_most_attributes_is_text() {
        let tag = |attributes: u32| {
            let names: String = (0..attributes).map(|n| format!(" a{n}=\"{n}\"")).collect();
            format!("<p{names}>")
        };
        let most = format!("<b>one</b>{}two</p>", tag(MAX_ATTRIBUTES));
        assert!(matches!(bounded(&most), Cow::Borrowed(same) if same == most));
        let over = tag(MAX_ATTRIBUTES + 1);
        assert_eq!(
            bounded(&format!("<b>one</b>{over}two</p>")),
            format!("<b>one</b>&lt;{}two</p>", &over[1..])
        );
        // a long value is one attribute, whatever it holds
        let long = format!("<img alt=\"{}\" src=\"/x\">", "word ".repeat(2_000));
        assert!(matches!(bounded(&long), Cow::Borrowed(_)));
    }

    #[test]
    fn long_ordinary_text_builds_and_the_bounds_are_of_the_work() {
        let section = "<h2>Part</h2><div><p>One <b>two <i>three</i></b> <a href=\"/x\">four</a><p>five<br>\
            <ul><li>a<li>b<ul><li><code>c</code></ul></ul><table><tr><td>1<td><p>2</table></div>";
        let text = section.repeat(1_000);
        assert!(builds(&text));
        let within = |elements, looks| builds_within(section, Work { elements, looks });
        assert!(within(30, 1_000));
        assert!(!within(10, 1_000));
        assert!(!within(30, 10));
        assert!(builds(""));
    }
}
