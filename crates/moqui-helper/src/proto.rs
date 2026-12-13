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

//! What every helper protocol shares (docs/interfaces/Mesh-Helper.md "Framing" and "Versions",
//! docs/interfaces/Media-Helper.md): a line is one JSON object with a `type`, at most [`MAX_LINE`] bytes, read by a
//! bounded reader ([`read_line`], [`LineSplitter`]); a known type's body is decoded from the line's fields and checked
//! ([`decode_body`], [`Check`]), its errors naming the rule broken, never the value; an unknown type is the protocol's
//! to keep. The first line agrees on a version ([`negotiate`]); a helper whose versions do not meet ends with
//! [`EXIT_VERSION`].
//!
//! Only serde and serde_json, so a helper links it through its protocol's crate. The dispatch on `type` is the
//! protocol's, written out rather than left to serde's tagged enums, which buffer numbers in a way serde_json's
//! `arbitrary_precision` (on in mr-moqui's workspace) does not read back.

use std::fmt;
use std::io::{self, BufRead, Write};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

/// The longest line either side writes or reads, in bytes without its newline: a longer one is refused whole.
pub const MAX_LINE: usize = 64 * 1024;
/// The exit code of a helper whose protocol versions do not meet the server's, after its `error` of code `version`.
pub const EXIT_VERSION: i32 = 2;
/// The most bytes of a `type` an error or a log line shows.
const LOGGED_TYPE: usize = 64;

/// The version two sides agree on: the highest both speak, or `None` when their ranges do not meet. Each range is
/// `(lowest, highest)`.
pub fn negotiate(ours: (u32, u32), theirs: (u32, u32)) -> Option<u32> {
    let (min, max) = (ours.0.max(theirs.0), ours.1.min(theirs.1));
    (min <= max).then_some(max)
}

/// The version a peer says it agreed on, when it is within `ours` (`(lowest, highest)`); a hello with another is
/// refused and the link ended.
pub fn agreed(protocol: u32, ours: (u32, u32)) -> Option<u32> {
    (ours.0..=ours.1).contains(&protocol).then_some(protocol)
}

/// A string enum whose values a newer peer may add to: one it does not know is kept as `Other`. Its values are
/// written and read as strings.
#[macro_export]
macro_rules! open_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)*
            /// A value this side does not know.
            Other(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $($name::$variant => $text,)*
                    $name::Other(text) => text,
                }
            }

            pub fn parse(text: &str) -> $name {
                match text {
                    $($text => $name::$variant,)*
                    _ => $name::Other(text.to_string()),
                }
            }
        }

        impl $crate::__serde::Serialize for $name {
            fn serialize<S: $crate::__serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> $crate::__serde::Deserialize<'de> for $name {
            fn deserialize<D: $crate::__serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                <String as $crate::__serde::Deserialize>::deserialize(deserializer).map(|text| $name::parse(&text))
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

// ---- Lines ----

/// Why a line could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtoError {
    /// Over [`MAX_LINE`] bytes.
    TooLong { len: usize },
    /// Not JSON.
    Json(String),
    /// JSON, but not an object.
    NotObject,
    /// An object with no string `type`.
    NoType,
    /// A known `type` with a field missing or of the wrong kind; `id` when the line had one.
    Field {
        type_name: String,
        id: Option<u64>,
        message: String,
    },
}

impl ProtoError {
    /// The id of the command the line was, when it could be read: a helper answers the error to it.
    pub fn request_id(&self) -> Option<u64> {
        match self {
            ProtoError::Field { id, .. } => *id,
            _ => None,
        }
    }
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtoError::TooLong { len } => write!(f, "a line of {len} bytes is over the limit of {MAX_LINE}"),
            ProtoError::Json(message) => {
                write!(f, "not JSON: {}", message.chars().take(120).collect::<String>())
            }
            ProtoError::NotObject => f.write_str("a line is a JSON object"),
            ProtoError::NoType => f.write_str("a line has no type"),
            ProtoError::Field { type_name, message, .. } => write!(f, "{}: {message}", logged(type_name)),
        }
    }
}

impl std::error::Error for ProtoError {}

/// What [`read_line`] read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadLine {
    /// A line, without its newline (or `\r\n`).
    Line(String),
    /// A line over [`MAX_LINE`] bytes, read to its end and dropped; its length.
    TooLong(usize),
    /// A line that is not UTF-8, dropped.
    NotUtf8,
    /// The end of the stream.
    Eof,
}

/// Reads one line, holding at most [`MAX_LINE`] bytes of it: a longer one is read to its newline and dropped, so
/// one bad line costs only itself. A last line with no newline before the end counts.
pub fn read_line<R: BufRead>(reader: &mut R) -> io::Result<ReadLine> {
    let mut buf = Vec::new();
    let mut len = 0usize;
    let mut any = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            if !any {
                return Ok(ReadLine::Eof);
            }
            break;
        }
        any = true;
        let (piece, done) = match available.iter().position(|&byte| byte == b'\n') {
            Some(at) => (&available[..at], Some(at + 1)),
            None => (available, None),
        };
        len = len.saturating_add(piece.len());
        if len <= MAX_LINE + 1 {
            buf.extend_from_slice(piece);
        }
        let used = done.unwrap_or(available.len());
        reader.consume(used);
        if done.is_some() {
            break;
        }
    }
    if len <= MAX_LINE + 1 && buf.last() == Some(&b'\r') {
        buf.pop();
        len -= 1;
    }
    if len > MAX_LINE {
        return Ok(ReadLine::TooLong(len));
    }
    Ok(String::from_utf8(buf).map_or(ReadLine::NotUtf8, ReadLine::Line))
}

/// Lines out of bytes as they come, with no I/O of its own: for a caller that reads on its own terms (an async
/// driver's pipe, a test). It holds at most [`MAX_LINE`] bytes of a line, as [`read_line`] does: a longer one is
/// dropped to its newline and reported. An async driver may instead use a codec with the same bound (tokio's
/// `LinesCodec::new_with_max_length(MAX_LINE)`), never an unbounded line reader.
#[derive(Debug, Default)]
pub struct LineSplitter {
    buf: Vec<u8>,
    /// The bytes of the current line, kept or not.
    len: usize,
}

impl LineSplitter {
    pub fn new() -> LineSplitter {
        LineSplitter::default()
    }

    /// The lines `bytes` complete.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<ReadLine> {
        let mut lines = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            let (piece, done) = match rest.iter().position(|&byte| byte == b'\n') {
                Some(at) => (&rest[..at], true),
                None => (rest, false),
            };
            self.len = self.len.saturating_add(piece.len());
            if self.len <= MAX_LINE + 1 {
                self.buf.extend_from_slice(piece);
            }
            rest = &rest[piece.len() + usize::from(done)..];
            if done {
                lines.push(self.take());
            }
        }
        lines
    }

    /// At the end of the stream: a last line with no newline.
    pub fn finish(&mut self) -> Option<ReadLine> {
        (self.len > 0).then(|| self.take())
    }

    fn take(&mut self) -> ReadLine {
        let mut buf = std::mem::take(&mut self.buf);
        let mut len = std::mem::take(&mut self.len);
        if len <= MAX_LINE + 1 && buf.last() == Some(&b'\r') {
            buf.pop();
            len -= 1;
        }
        if len > MAX_LINE {
            return ReadLine::TooLong(len);
        }
        String::from_utf8(buf).map_or(ReadLine::NotUtf8, ReadLine::Line)
    }
}

/// Writes one line and its newline, and flushes.
pub fn write_line<W: Write>(writer: &mut W, line: &str) -> io::Result<()> {
    writer.write_all(line.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

// ---- The envelope of a typed line ----

/// What a decoded body must hold beyond its types: finite numbers in their ranges, bounded names, texts and lists. A
/// body that fails is refused as a [`ProtoError::Field`] naming the rule, never the value.
pub trait Check {
    fn check(&self) -> Result<(), &'static str>;
}

/// A body's fields. The protocols' bodies always serialize to an object; anything else is no fields.
pub fn object<T: Serialize>(body: &T) -> Map<String, Value> {
    match serde_json::to_value(body) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

/// A line of `type_name` with `fields` (the order of keys means nothing), refused over [`MAX_LINE`].
pub fn encode_line(type_name: &str, fields: Map<String, Value>) -> Result<String, ProtoError> {
    let mut all = Map::with_capacity(fields.len() + 1);
    all.insert("type".to_string(), Value::from(type_name));
    for (key, value) in fields {
        if key != "type" {
            all.insert(key, value);
        }
    }
    let text = serde_json::to_string(&Value::Object(all)).map_err(|err| ProtoError::Json(err.to_string()))?;
    if text.len() > MAX_LINE {
        return Err(ProtoError::TooLong { len: text.len() });
    }
    Ok(text)
}

/// A line's `type` and fields (the `type` among them).
pub fn parse_line(text: &str) -> Result<(String, Map<String, Value>), ProtoError> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    if text.len() > MAX_LINE {
        return Err(ProtoError::TooLong { len: text.len() });
    }
    let value: Value = serde_json::from_str(text).map_err(|err| ProtoError::Json(err.to_string()))?;
    let Value::Object(fields) = value else {
        return Err(ProtoError::NotObject);
    };
    let Some(type_name) = fields.get("type").and_then(Value::as_str) else {
        return Err(ProtoError::NoType);
    };
    Ok((type_name.to_string(), fields))
}

/// A known type's body from its fields, checked ([`Check`]); the fields it does not name are passed over. An error
/// carries `id`, the line's command id when it could be read, so a helper can answer it.
pub fn decode_body<T: DeserializeOwned + Check>(
    type_name: &str,
    id: Option<u64>,
    fields: Map<String, Value>,
) -> Result<T, ProtoError> {
    let field = |message: String| ProtoError::Field {
        type_name: logged(type_name),
        id,
        message,
    };
    let body: T = serde_json::from_value(Value::Object(fields)).map_err(|err| field(serde_message(&err)))?;
    body.check().map_err(|message| field(message.to_string()))?;
    Ok(body)
}

/// A serde error's text without the values it quotes: a missing field's name, else only that a field was of the
/// wrong kind, so a log never holds what the line carried.
fn serde_message(err: &serde_json::Error) -> String {
    let text = err.to_string();
    if text.starts_with("missing field") || !(text.contains('"') || text.contains('`') || text.contains('\'')) {
        text.chars().take(120).collect()
    } else {
        "a field is missing or of the wrong kind".to_string()
    }
}

/// At most 64 bytes of a `type` (cut on a character), as an error, a log or an `Unknown` line keeps it.
pub fn logged(type_name: &str) -> String {
    let mut end = type_name.len().min(LOGGED_TYPE);
    while !type_name.is_char_boundary(end) {
        end -= 1;
    }
    type_name[..end].to_string()
}

#[cfg(test)]
#[path = "proto_tests.rs"]
mod tests;
