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

//! Reading and writing a client's stream (RFC 6120 §4, RFC 7395).
//!
//! Over TCP the stream is one XML document: [`StreamReader`] feeds the bytes to rxml's parser (which refuses DTDs,
//! entity declarations and processing instructions) and builds each child of `<stream:stream>` with minidom's tree
//! builder, a [`Frame::Element`] per stanza. Whitespace between stanzas (keepalives) is dropped. A stanza (or a stream
//! header) longer than the limit ([`UNAUTHENTICATED_MAX`] at most before its sender signed in), of more parts than
//! [`MAX_PARTS`], or nested deeper than [`MAX_DEPTH`], ends the stream (`policy-violation`): each part takes far more
//! memory than its text, and minidom builds, clones, writes and drops an element recursively, so a deep one would
//! overflow the stack. Over WebSocket each frame is one element ([`parse_frame`], with the same limits of parts and
//! depth): `<open/>` and `<close/>` of the framing namespace stand for the stream's header and footer.

use std::collections::BTreeMap;

use minidom::tree_builder::TreeBuilder;
use minidom::{Element, Node};
use rxml::error::EndOrError;
use rxml::{Parse, RawEvent, RawParser};

use crate::ns;

/// What a client sent.
#[derive(Debug)]
pub enum Frame {
    /// The stream's header (`<stream:stream>`, or `<open>` over WebSocket), with its attributes.
    Open(BTreeMap<String, String>),
    Element(Element),
    /// `</stream:stream>`, or `<close/>`.
    Close,
}

/// Why the stream cannot be read further.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FramingError {
    /// Not well-formed XML, or XML this server does not take (`not-well-formed`).
    NotWellFormed(String),
    /// A stanza over the size limit, or of more than [`MAX_PARTS`] parts (`policy-violation`).
    TooLarge,
    /// A stanza nested deeper than [`MAX_DEPTH`] (`policy-violation`).
    TooDeep,
}

/// The deepest a stanza's elements may nest (the stanza itself is 1). Real stanzas are under 10 deep (an OMEMO bundle
/// publish is 7); minidom's recursion over a much deeper tree would overflow a thread's stack.
pub const MAX_DEPTH: usize = 32;

/// The most elements, attributes and pieces of text one stanza may have: far more than a real one (an OMEMO message to a
/// thousand devices has some three thousand), and few enough that its tree stays within a few megabytes.
pub const MAX_PARTS: usize = 8192;

/// The longest stanza taken before its sender signed in, in bytes: STARTTLS, SASL and dialback are far shorter.
pub const UNAUTHENTICATED_MAX: usize = 16 * 1024;

/// Whether `event` adds a part ([`MAX_PARTS`]) to the stanza it is in.
fn is_part(event: &RawEvent) -> bool {
    matches!(
        event,
        RawEvent::ElementHeadOpen(..) | RawEvent::Attribute(..) | RawEvent::Text(..)
    )
}

/// The parser of one TCP stream; [`StreamReader::reset`] starts a new document (after STARTTLS and after SASL).
pub struct StreamReader {
    parser: RawParser,
    tree: TreeBuilder,
    opened: bool,
    /// A start tag is under way: its name came and its `>` has not. minidom puts an element on its stack only at the
    /// `>`, so the depth stays 1 through a stanza's start tag, and its attributes are held until then (SEC-COM-82).
    in_head: bool,
    in_stanza: usize,
    /// The parts of the stanza under way ([`MAX_PARTS`]).
    parts: usize,
    max_stanza: usize,
}

impl StreamReader {
    pub fn new(max_stanza: usize) -> StreamReader {
        StreamReader {
            parser: RawParser::new(),
            tree: TreeBuilder::new(),
            opened: false,
            in_head: false,
            in_stanza: 0,
            parts: 0,
            max_stanza,
        }
    }

    /// Take stanzas of up to `max_stanza` bytes from now on (its sender signed in).
    pub fn set_max(&mut self, max_stanza: usize) {
        self.max_stanza = max_stanza;
    }

    pub fn reset(&mut self) {
        self.parser = RawParser::new();
        self.tree = TreeBuilder::new();
        self.opened = false;
        self.in_head = false;
        self.in_stanza = 0;
        self.parts = 0;
    }

    /// The frames in `data`, which may end in the middle of one (the rest waits for more).
    ///
    /// Every byte the parser takes counts toward the stanza (or the stream header) under way, until it ends, its start
    /// tag's attributes included however the reads cut them; whitespace between stanzas does not count.
    pub fn feed(&mut self, mut data: &[u8]) -> Result<Vec<Frame>, FramingError> {
        let mut frames = Vec::new();
        loop {
            let before = data.len();
            let parsed = self.parser.parse(&mut data, false);
            // whitespace between stanzas is not counted (rxml bounds a token it holds back)
            let between = self.opened
                && !self.in_head
                && self.tree.depth() == 1
                && matches!(parsed, Ok(Some(RawEvent::Text(..))) | Err(EndOrError::NeedMoreData));
            if !between {
                self.in_stanza += before - data.len();
                if self.in_stanza > self.max_stanza {
                    return Err(FramingError::TooLarge);
                }
            }
            let event = match parsed {
                Ok(Some(event)) => event,
                Ok(None) => {
                    frames.push(Frame::Close);
                    return Ok(frames);
                }
                Err(EndOrError::NeedMoreData) => return Ok(frames),
                Err(EndOrError::Error(err)) => return Err(FramingError::NotWellFormed(err.to_string())),
            };
            match &event {
                RawEvent::ElementHeadOpen(..) => self.in_head = true,
                RawEvent::ElementHeadClose(..) => self.in_head = false,
                _ => {}
            }
            let depth = self.tree.depth();
            let (head_close, foot) = match &event {
                // whitespace keepalives between stanzas
                RawEvent::Text(..) if depth <= 1 => continue,
                RawEvent::ElementHeadClose(..) => (true, false),
                RawEvent::ElementFoot(..) => (false, true),
                _ => (false, false),
            };
            self.parts += usize::from(is_part(&event));
            if self.parts > MAX_PARTS {
                return Err(FramingError::TooLarge);
            }
            self.tree
                .process_event(event)
                .map_err(|err| FramingError::NotWellFormed(err.to_string()))?;
            // the stream's own element is depth 1
            if self.tree.depth() > MAX_DEPTH + 1 {
                return Err(FramingError::TooDeep);
            }
            if head_close && !self.opened && self.tree.depth() == 1 {
                self.opened = true;
                self.in_stanza = 0;
                self.parts = 0;
                let header = self.tree.top().map(attributes).unwrap_or_default();
                frames.push(Frame::Open(header));
                continue;
            }
            if foot {
                match self.tree.depth() {
                    0 => {
                        frames.push(Frame::Close);
                        return Ok(frames);
                    }
                    1 => {
                        self.in_stanza = 0;
                        self.parts = 0;
                        if let Some(stanza) = self.tree.unshift_child() {
                            frames.push(Frame::Element(stanza));
                        }
                    }
                    _ => {}
                }
            }
            if self.tree.depth() == 0 && self.opened {
                frames.push(Frame::Close);
                return Ok(frames);
            }
        }
    }
}

fn attributes(element: &Element) -> BTreeMap<String, String> {
    element
        .attrs()
        .iter()
        .map(|((namespace, name), value)| {
            let key = if namespace.is_empty() {
                name.to_string()
            } else if namespace.as_str() == "http://www.w3.org/XML/1998/namespace" {
                format!("xml:{name}")
            } else {
                format!("{{{}}}{name}", namespace.as_str())
            };
            (key, value.clone())
        })
        .collect()
}

/// One whole element from text, as rxml reads it (no DTDs or entity declarations), of at most [`MAX_PARTS`] parts and
/// nested no deeper than [`MAX_DEPTH`]: a WebSocket frame, or a payload this server stored.
pub fn parse_element(text: &str) -> Result<Element, FramingError> {
    let mut parser = RawParser::new();
    let mut tree = TreeBuilder::new();
    let mut data = text.as_bytes();
    let mut parts = 0;
    loop {
        match parser.parse(&mut data, true) {
            Ok(Some(event)) => {
                parts += usize::from(is_part(&event));
                if parts > MAX_PARTS {
                    return Err(FramingError::TooLarge);
                }
                tree.process_event(event)
                    .map_err(|err| FramingError::NotWellFormed(err.to_string()))?;
                if tree.depth() > MAX_DEPTH {
                    return Err(FramingError::TooDeep);
                }
                if let Some(root) = tree.root.take() {
                    return Ok(root);
                }
            }
            Ok(None) | Err(EndOrError::NeedMoreData) => {
                return Err(FramingError::NotWellFormed("not one whole element".to_string()))
            }
            Err(EndOrError::Error(err)) => return Err(FramingError::NotWellFormed(err.to_string())),
        }
    }
}

/// One WebSocket frame: `<open/>`, `<close/>` or a stanza.
pub fn parse_frame(text: &str) -> Result<Frame, FramingError> {
    let element = parse_element(text)?;
    if element.is("open", ns::FRAMING) {
        return Ok(Frame::Open(attributes(&element)));
    }
    if element.is("close", ns::FRAMING) {
        return Ok(Frame::Close);
    }
    Ok(Frame::Element(element))
}

/// About how much memory `element` takes, in bytes: each element and attribute with what its tree keeps for it, and the
/// text of both.
pub fn weight(element: &Element) -> usize {
    const ELEMENT: usize = 200;
    const PART: usize = 100;
    let attributes: usize = element.attrs().iter().map(|(_, value)| PART + value.len()).sum();
    let nodes: usize = element
        .nodes()
        .map(|node| match node {
            Node::Element(child) => weight(child),
            Node::Text(text) => PART + text.len(),
        })
        .sum();
    ELEMENT + attributes + nodes
}

/// An element as text.
pub fn write(element: &Element) -> String {
    let mut out = Vec::new();
    if let Err(err) = element.write_to(&mut out) {
        tracing::error!("XMPP: an element could not be written: {err}");
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Text with the XML special characters escaped, for an attribute value.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// The stream header the server sends over TCP, in answer to the initiating entity's: `content` is the stream's
/// content namespace, [`ns::CLIENT`] for a client and [`ns::SERVER`] for another server, whose stream also declares the
/// dialback prefix (XEP-0220).
pub fn stream_header(content: &str, from: &str, id: &str, to: Option<&str>) -> String {
    let to = to.map(|to| format!(" to='{}'", escape(to))).unwrap_or_default();
    format!(
        "<?xml version='1.0'?><stream:stream xmlns='{}' xmlns:stream='{}'{} from='{}' id='{}'{to} version='1.0' xml:lang='en'>",
        escape(content),
        ns::STREAM,
        dialback_prefix(content),
        escape(from),
        escape(id)
    )
}

/// The stream header an initiating entity sends over TCP (RFC 6120 §4.7): no id, which the receiving entity gives.
/// `from` is left out when empty.
pub fn initial_stream_header(content: &str, from: &str, to: &str) -> String {
    let from = if from.is_empty() {
        String::new()
    } else {
        format!(" from='{}'", escape(from))
    };
    format!(
        "<?xml version='1.0'?><stream:stream xmlns='{}' xmlns:stream='{}'{}{from} to='{}' version='1.0' xml:lang='en'>",
        escape(content),
        ns::STREAM,
        dialback_prefix(content),
        escape(to)
    )
}

fn dialback_prefix(content: &str) -> String {
    if content == ns::SERVER {
        format!(" xmlns:db='{}'", ns::DIALBACK)
    } else {
        String::new()
    }
}

/// The `<open/>` the server sends over WebSocket.
pub fn open_frame(from: &str, id: &str) -> String {
    format!(
        "<open xmlns='{}' from='{}' id='{}' version='1.0' xml:lang='en'/>",
        ns::FRAMING,
        escape(from),
        escape(id)
    )
}

pub const STREAM_FOOTER: &str = "</stream:stream>";
pub const CLOSE_FRAME: &str = "<close xmlns='urn:ietf:params:xml:ns:xmpp-framing'/>";

#[cfg(test)]
#[path = "framing_tests.rs"]
mod tests;
