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

//! WSP's encodings (WAP-230-WSP, §8.4.2), the ones MMS PDUs are made of: the uintvar (at most 5 octets), short and
//! long integers, value lengths, text and quoted strings, encoded-string-value with its charset, the content type with
//! its well-known media and parameters, and the date. A [`Reader`] reads them from a PDU's bytes, never past its end
//! (an error, never a panic); the `put_*` functions write them.

use super::PduError;

/// The well-known media types by their code (WSP Table 40, the assigned numbers OMNA keeps), 0x00 to 0x3E.
const MEDIA: [&str; 63] = [
    "*/*",
    "text/*",
    "text/html",
    "text/plain",
    "text/x-hdml",
    "text/x-ttml",
    "text/x-vcalendar",
    "text/x-vcard",
    "text/vnd.wap.wml",
    "text/vnd.wap.wmlscript",
    "text/vnd.wap.wta-event",
    "multipart/*",
    "multipart/mixed",
    "multipart/form-data",
    "multipart/byterantes",
    "multipart/alternative",
    "application/*",
    "application/java-vm",
    "application/x-www-form-urlencoded",
    "application/x-hdmlc",
    "application/vnd.wap.wmlc",
    "application/vnd.wap.wmlscriptc",
    "application/vnd.wap.wta-eventc",
    "application/vnd.wap.uaprof",
    "application/vnd.wap.wtls-ca-certificate",
    "application/vnd.wap.wtls-user-certificate",
    "application/x-x509-ca-cert",
    "application/x-x509-user-cert",
    "image/*",
    "image/gif",
    "image/jpeg",
    "image/tiff",
    "image/png",
    "image/vnd.wap.wbmp",
    "application/vnd.wap.multipart.*",
    "application/vnd.wap.multipart.mixed",
    "application/vnd.wap.multipart.form-data",
    "application/vnd.wap.multipart.byteranges",
    "application/vnd.wap.multipart.alternative",
    "application/xml",
    "text/xml",
    "application/vnd.wap.wbxml",
    "application/x-x968-cross-cert",
    "application/x-x968-ca-cert",
    "application/x-x968-user-cert",
    "text/vnd.wap.si",
    "application/vnd.wap.sic",
    "text/vnd.wap.sl",
    "application/vnd.wap.slc",
    "text/vnd.wap.co",
    "application/vnd.wap.coc",
    "application/vnd.wap.multipart.related",
    "application/vnd.wap.sia",
    "text/vnd.wap.connectivity-xml",
    "application/vnd.wap.connectivity-wbxml",
    "application/pkcs7-mime",
    "application/vnd.wap.hashed-certificate",
    "application/vnd.wap.signed-certificate",
    "application/vnd.wap.cert-response",
    "application/xhtml+xml",
    "application/wml+xml",
    "text/css",
    "application/vnd.wap.mms-message",
];

/// The charsets by their IANA MIBenum, as an encoded-string-value or a `charset` parameter names them.
pub const UTF_8: u64 = 106;
pub const US_ASCII: u64 = 3;
pub const ISO_8859_1: u64 = 4;
pub const UCS_2: u64 = 1000;
pub const UTF_16: u64 = 1015;
pub const UTF_16BE: u64 = 1013;
pub const UTF_16LE: u64 = 1014;

/// The well-known parameters (WSP Table 38) the codec reads and writes.
pub const PARAM_CHARSET: u8 = 0x01;
pub const PARAM_TYPE_OLD: u8 = 0x03;
pub const PARAM_NAME_OLD: u8 = 0x05;
pub const PARAM_FILENAME_OLD: u8 = 0x06;
pub const PARAM_TYPE: u8 = 0x09;
pub const PARAM_START_OLD: u8 = 0x0A;
pub const PARAM_NAME: u8 = 0x17;
pub const PARAM_FILENAME: u8 = 0x18;
pub const PARAM_START: u8 = 0x19;

/// A content type as read: its media type (lower case) and the parameters kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentType {
    pub media: String,
    /// The `charset` parameter's MIBenum, when it has one.
    pub charset: Option<u64>,
    /// `type` (a multipart/related's root type).
    pub type_param: Option<String>,
    /// `start` (a multipart/related's root part, its Content-ID).
    pub start: Option<String>,
    /// `name`.
    pub name: Option<String>,
    /// `filename`.
    pub filename: Option<String>,
}

/// The well-known media type of `code`.
#[must_use]
pub fn media_of(code: u64) -> Option<&'static str> {
    usize::try_from(code).ok().and_then(|at| MEDIA.get(at)).copied()
}

/// The code of a well-known media type (`text/plain` → 0x03), case ignored.
#[must_use]
pub fn code_of(media: &str) -> Option<u8> {
    MEDIA
        .iter()
        .position(|known| known.eq_ignore_ascii_case(media))
        .and_then(|at| u8::try_from(at).ok())
}

/// A reader of WSP values over a PDU's bytes, from `pos`; nothing is read past the end.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    #[must_use]
    pub fn pos(&self) -> usize {
        self.pos
    }

    #[must_use]
    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    #[must_use]
    pub fn at_end(&self) -> bool {
        self.pos >= self.buf.len()
    }

    /// The next octet, not taken.
    ///
    /// # Errors
    ///
    /// At the end.
    pub fn peek(&self) -> Result<u8, PduError> {
        self.buf.get(self.pos).copied().ok_or(PduError::Truncated)
    }

    /// The next octet.
    ///
    /// # Errors
    ///
    /// At the end.
    pub fn byte(&mut self) -> Result<u8, PduError> {
        let byte = self.peek()?;
        self.pos += 1;
        Ok(byte)
    }

    /// The next `len` octets.
    ///
    /// # Errors
    ///
    /// Fewer than `len` left.
    pub fn take(&mut self, len: usize) -> Result<&'a [u8], PduError> {
        let end = self.pos.checked_add(len).ok_or(PduError::Truncated)?;
        let taken = self.buf.get(self.pos..end).ok_or(PduError::Truncated)?;
        self.pos = end;
        Ok(taken)
    }

    /// The rest of the bytes.
    pub fn rest(&mut self) -> &'a [u8] {
        let rest = &self.buf[self.pos..];
        self.pos = self.buf.len();
        rest
    }

    /// A uintvar: 7 bits an octet, the high bit set on each but the last, at most 5 octets (32 bits).
    ///
    /// # Errors
    ///
    /// Truncated, or longer than 5 octets.
    pub fn uintvar(&mut self) -> Result<u64, PduError> {
        let mut value: u64 = 0;
        for _ in 0..5 {
            let byte = self.byte()?;
            value = (value << 7) | u64::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                if value > u64::from(u32::MAX) {
                    return Err(PduError::BadUintvar);
                }
                return Ok(value);
            }
        }
        Err(PduError::BadUintvar)
    }

    /// A uintvar as a length that fits in what is left.
    ///
    /// # Errors
    ///
    /// Not a uintvar, or past the end.
    pub fn uintvar_len(&mut self) -> Result<usize, PduError> {
        let len = usize::try_from(self.uintvar()?).map_err(|_| PduError::Truncated)?;
        if len > self.remaining() {
            return Err(PduError::Truncated);
        }
        Ok(len)
    }

    /// A short integer: one octet with the high bit set, its value the other 7 bits.
    ///
    /// # Errors
    ///
    /// Truncated, or not a short integer.
    pub fn short_integer(&mut self) -> Result<u8, PduError> {
        let byte = self.byte()?;
        if byte & 0x80 == 0 {
            self.pos -= 1;
            return Err(PduError::Malformed("short integer"));
        }
        Ok(byte & 0x7F)
    }

    /// A long integer: a short length (1 to 8 here; WSP allows 30) and that many octets, big-endian.
    ///
    /// # Errors
    ///
    /// Truncated, or not a long integer.
    pub fn long_integer(&mut self) -> Result<u64, PduError> {
        let len = self.byte()?;
        if len == 0 || len > 30 {
            return Err(PduError::Malformed("long integer"));
        }
        let bytes = self.take(usize::from(len))?;
        if bytes.len() > 8 && bytes[..bytes.len() - 8].iter().any(|byte| *byte != 0) {
            return Err(PduError::Malformed("long integer too large"));
        }
        Ok(bytes.iter().fold(0u64, |value, byte| (value << 8) | u64::from(*byte)))
    }

    /// An integer value: a short integer or a long integer.
    ///
    /// # Errors
    ///
    /// Neither.
    pub fn integer(&mut self) -> Result<u64, PduError> {
        if self.peek()? & 0x80 != 0 {
            self.short_integer().map(u64::from)
        } else {
            self.long_integer()
        }
    }

    /// A value length: a short length (0 to 30), or 31 and a uintvar; never past the end.
    ///
    /// # Errors
    ///
    /// Not a value length, or past the end.
    pub fn value_length(&mut self) -> Result<usize, PduError> {
        let first = self.byte()?;
        let len = match first {
            0..=30 => usize::from(first),
            31 => return self.uintvar_len(),
            _ => {
                self.pos -= 1;
                return Err(PduError::Malformed("value length"));
            }
        };
        if len > self.remaining() {
            return Err(PduError::Truncated);
        }
        Ok(len)
    }

    /// A reader of the next `len` octets, which are taken here.
    ///
    /// # Errors
    ///
    /// Fewer than `len` left.
    pub fn sub(&mut self, len: usize) -> Result<Reader<'a>, PduError> {
        Ok(Reader::new(self.take(len)?))
    }

    /// The octets of a string up to its end-of-string (0), which is taken.
    fn until_nul(&mut self) -> Result<&'a [u8], PduError> {
        let rest = &self.buf[self.pos..];
        let end = rest.iter().position(|byte| *byte == 0).ok_or(PduError::Truncated)?;
        self.pos += end + 1;
        Ok(&rest[..end])
    }

    /// A text string's octets: an optional quote (127, before a first octet of 128 or more) and the text to its 0.
    ///
    /// # Errors
    ///
    /// No end-of-string, or not text (an octet of 128 or more first, unquoted).
    pub fn text_bytes(&mut self) -> Result<&'a [u8], PduError> {
        let first = self.peek()?;
        if first == 127 {
            self.pos += 1;
        } else if first >= 128 || (first < 32 && first != 0) {
            return Err(PduError::Malformed("text string"));
        }
        self.until_nul()
    }

    /// A text string, read as UTF-8 (Latin-1 for octets that are not).
    ///
    /// # Errors
    ///
    /// As [`Self::text_bytes`].
    pub fn text(&mut self) -> Result<String, PduError> {
        self.text_bytes().map(|bytes| decode_text(bytes, UTF_8))
    }

    /// A quoted string (`"` then the text to its 0), or a plain text string, as a Content-ID is written by either.
    ///
    /// # Errors
    ///
    /// As [`Self::text_bytes`].
    pub fn quoted_or_text(&mut self) -> Result<String, PduError> {
        if self.peek()? == b'"' {
            self.pos += 1;
            return self.until_nul().map(|bytes| decode_text(bytes, UTF_8));
        }
        self.text()
    }

    /// An encoded-string-value: a text string, or a value length, a charset and a text string in it.
    ///
    /// # Errors
    ///
    /// Neither, or past the end.
    pub fn encoded_string(&mut self) -> Result<String, PduError> {
        let first = self.peek()?;
        if first > 31 || first == 0 {
            return self.text();
        }
        let len = self.value_length()?;
        let mut inner = self.sub(len)?;
        let charset = inner.integer()?;
        // a UTF-16 text has 0 octets inside it: its text runs to the value's end, less a final 0 or two
        let bytes = if charset_is_utf16(charset) {
            let rest = inner.rest();
            let rest = rest.strip_prefix(&[127]).unwrap_or(rest);
            let mut end = rest.len();
            while end > 0 && rest[end - 1] == 0 && (rest.len() - end) < 2 {
                end -= 1;
            }
            &rest[..end]
        } else {
            // its text to its 0 (an octet of 128 or more first may be unquoted in another charset)
            let rest = inner.rest();
            let rest = rest.strip_prefix(&[127]).unwrap_or(rest);
            &rest[..rest.iter().position(|byte| *byte == 0).unwrap_or(rest.len())]
        };
        Ok(decode_text(bytes, charset))
    }

    /// A date value: a long integer of seconds since 1970.
    ///
    /// # Errors
    ///
    /// Not a long integer.
    pub fn date(&mut self) -> Result<u64, PduError> {
        self.long_integer()
    }

    /// Skip a header's value by its shape (WSP 8.4.1.2): a value length's octets, a text to its 0, or one octet.
    ///
    /// # Errors
    ///
    /// Past the end.
    pub fn skip_value(&mut self) -> Result<(), PduError> {
        match self.peek()? {
            0..=31 => {
                let len = self.value_length()?;
                self.take(len).map(|_| ())
            }
            32..=127 => self.until_nul().map(|_| ()),
            _ => self.byte().map(|_| ()),
        }
    }

    /// A content-type value: a well-known media (short integer), an extension media (text), or the general form (a
    /// value length, the media and its parameters).
    ///
    /// # Errors
    ///
    /// Not one, or past the end.
    pub fn content_type(&mut self) -> Result<ContentType, PduError> {
        let first = self.peek()?;
        if first >= 0x80 {
            let code = self.short_integer()?;
            return Ok(ContentType {
                media: media_name(u64::from(code)),
                ..ContentType::default()
            });
        }
        if first > 31 {
            return Ok(ContentType {
                media: self.text()?.to_ascii_lowercase(),
                ..ContentType::default()
            });
        }
        let len = self.value_length()?;
        let mut inner = self.sub(len)?;
        let media = if inner.peek()? > 31 && inner.peek()? < 0x80 {
            inner.text()?.to_ascii_lowercase()
        } else {
            media_name(inner.integer()?)
        };
        let mut content_type = ContentType {
            media,
            ..ContentType::default()
        };
        inner.parameters(&mut content_type)?;
        Ok(content_type)
    }

    /// Parameters to the end of this reader, those the codec knows kept in `into`; an unknown one skipped by its
    /// shape.
    ///
    /// # Errors
    ///
    /// A parameter past the end.
    pub fn parameters(&mut self, into: &mut ContentType) -> Result<(), PduError> {
        while !self.at_end() {
            let first = self.peek()?;
            if first >= 0x80 || first <= 30 {
                // a typed parameter: a well-known token (an integer value), then its value
                let token = self.integer()?;
                let token = u8::try_from(token).unwrap_or(0xFF);
                match token {
                    PARAM_CHARSET => into.charset = Some(self.charset_value()?),
                    PARAM_TYPE | PARAM_TYPE_OLD => {
                        into.type_param = Some(if self.peek()? >= 0x80 || self.peek()? <= 30 {
                            media_name(self.integer()?)
                        } else {
                            self.text()?.to_ascii_lowercase()
                        });
                    }
                    PARAM_START | PARAM_START_OLD => into.start = Some(self.quoted_or_text()?),
                    PARAM_NAME | PARAM_NAME_OLD => into.name = Some(self.parameter_text()?),
                    PARAM_FILENAME | PARAM_FILENAME_OLD => into.filename = Some(self.parameter_text()?),
                    _ => self.skip_value()?,
                }
            } else {
                // an untyped parameter: a token text, then an integer or a text value
                let name = self.text()?.to_ascii_lowercase();
                let value = if self.peek()? >= 0x80 || self.peek()? <= 30 {
                    self.integer()?.to_string()
                } else {
                    self.quoted_or_text()?
                };
                match name.as_str() {
                    "charset" => into.charset = charset_by_name(&value).or_else(|| value.parse().ok()),
                    "type" => into.type_param = Some(value.to_ascii_lowercase()),
                    "start" => into.start = Some(value),
                    "name" => into.name = Some(value),
                    "filename" => into.filename = Some(value),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// A parameter's text value: a text string, a quoted string, or no value (0).
    fn parameter_text(&mut self) -> Result<String, PduError> {
        if self.peek()? == 0 {
            self.pos += 1;
            return Ok(String::new());
        }
        self.quoted_or_text()
    }

    /// A charset value: an integer (its MIBenum; Any-charset, 128, is 0) or a charset's name as text.
    fn charset_value(&mut self) -> Result<u64, PduError> {
        let first = self.peek()?;
        if first >= 0x80 || first <= 30 {
            return self.integer();
        }
        let name = self.text()?;
        Ok(charset_by_name(&name).unwrap_or(UTF_8))
    }
}

/// The media type of a well-known code, or a name of the code for one not known.
fn media_name(code: u64) -> String {
    media_of(code).map_or_else(|| format!("application/x-wsp-{code:x}"), str::to_string)
}

/// The MIBenum of a charset's name, case ignored.
fn charset_by_name(name: &str) -> Option<u64> {
    match name.trim().to_ascii_lowercase().as_str() {
        "utf-8" | "utf8" => Some(UTF_8),
        "us-ascii" | "ascii" => Some(US_ASCII),
        "iso-8859-1" | "latin1" => Some(ISO_8859_1),
        "utf-16" => Some(UTF_16),
        "utf-16be" => Some(UTF_16BE),
        "utf-16le" => Some(UTF_16LE),
        "iso-10646-ucs-2" | "ucs-2" => Some(UCS_2),
        _ => None,
    }
}

fn charset_is_utf16(charset: u64) -> bool {
    matches!(charset, UTF_16 | UTF_16BE | UTF_16LE | UCS_2)
}

/// Text of `bytes` in `charset`: UTF-8 (Latin-1 for octets that are not), US-ASCII, ISO-8859-1, UTF-16 (its byte order
/// mark, else big-endian) and UCS-2; any other charset read as Latin-1.
#[must_use]
pub fn decode_text(bytes: &[u8], charset: u64) -> String {
    match charset {
        UTF_8 | US_ASCII | 0 => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => latin1(bytes),
        },
        UTF_16 | UTF_16BE | UTF_16LE | UCS_2 => {
            let (little, bytes) = match bytes {
                [0xFF, 0xFE, rest @ ..] => (true, rest),
                [0xFE, 0xFF, rest @ ..] => (false, rest),
                _ => (charset == UTF_16LE, bytes),
            };
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    if little {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => latin1(bytes),
    }
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

/// Write a uintvar.
pub fn put_uintvar(out: &mut Vec<u8>, value: u32) {
    let mut groups = [0u8; 5];
    let mut count = 0;
    let mut rest = value;
    loop {
        groups[count] = (rest & 0x7F) as u8;
        count += 1;
        rest >>= 7;
        if rest == 0 {
            break;
        }
    }
    for at in (0..count).rev() {
        out.push(if at == 0 { groups[at] } else { groups[at] | 0x80 });
    }
}

/// Write a short integer (0 to 127).
pub fn put_short(out: &mut Vec<u8>, value: u8) {
    out.push(0x80 | (value & 0x7F));
}

/// Write a long integer, in the fewest octets.
pub fn put_long(out: &mut Vec<u8>, value: u64) {
    let bytes = value.to_be_bytes();
    let first = bytes.iter().position(|byte| *byte != 0).unwrap_or(7);
    out.push((8 - first) as u8);
    out.extend_from_slice(&bytes[first..]);
}

/// Write an integer value: a short integer below 128, else a long integer.
pub fn put_integer(out: &mut Vec<u8>, value: u64) {
    if value < 128 {
        put_short(out, value as u8);
    } else {
        put_long(out, value);
    }
}

/// Write a value length.
pub fn put_value_length(out: &mut Vec<u8>, len: usize) {
    if len <= 30 {
        out.push(len as u8);
    } else {
        out.push(31);
        put_uintvar(out, u32::try_from(len).unwrap_or(u32::MAX));
    }
}

/// Write `inner` as a value: its length, then it.
pub fn put_with_length(out: &mut Vec<u8>, inner: &[u8]) {
    put_value_length(out, inner.len());
    out.extend_from_slice(inner);
}

/// Write a text string (a 0 inside it ends it early, so none is written), quoted when its first octet is 128 or more.
pub fn put_text(out: &mut Vec<u8>, text: &str) {
    let bytes: Vec<u8> = text.bytes().filter(|byte| *byte != 0).collect();
    if bytes.first().is_some_and(|byte| *byte >= 128) {
        out.push(127);
    }
    out.extend_from_slice(&bytes);
    out.push(0);
}

/// Write a quoted string (`"`, the text, 0).
pub fn put_quoted(out: &mut Vec<u8>, text: &str) {
    out.push(b'"');
    out.extend(text.bytes().filter(|byte| *byte != 0));
    out.push(0);
}

/// Write an encoded-string-value: a plain text string when it is ASCII, else UTF-8 with its charset.
pub fn put_encoded_string(out: &mut Vec<u8>, text: &str) {
    if text.is_ascii() {
        put_text(out, text);
        return;
    }
    let mut inner = Vec::new();
    put_integer(&mut inner, UTF_8);
    put_text(&mut inner, text);
    put_with_length(out, &inner);
}

/// Write a content type: the general form when it has parameters, else its well-known code or its text.
pub fn put_content_type(out: &mut Vec<u8>, content_type: &ContentType) {
    let mut params = Vec::new();
    if let Some(charset) = content_type.charset {
        put_short(&mut params, PARAM_CHARSET);
        put_integer(&mut params, charset);
    }
    if let Some(start) = &content_type.start {
        put_short(&mut params, PARAM_START_OLD);
        put_text(&mut params, start);
    }
    if let Some(kind) = &content_type.type_param {
        put_short(&mut params, PARAM_TYPE);
        match code_of(kind) {
            Some(code) => put_short(&mut params, code),
            None => put_text(&mut params, kind),
        }
    }
    if let Some(name) = &content_type.name {
        put_short(&mut params, PARAM_NAME_OLD);
        put_text(&mut params, name);
    }
    if let Some(filename) = &content_type.filename {
        put_short(&mut params, PARAM_FILENAME_OLD);
        put_text(&mut params, filename);
    }
    let mut media = Vec::new();
    match code_of(&content_type.media) {
        Some(code) => put_short(&mut media, code),
        None => put_text(&mut media, &content_type.media),
    }
    if params.is_empty() {
        out.extend_from_slice(&media);
    } else {
        media.extend_from_slice(&params);
        put_with_length(out, &media);
    }
}
