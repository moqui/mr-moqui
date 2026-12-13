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

//! The multipart body (WAP-230-WSP §8.5): the count of its entries (a uintvar), then each entry's headers length and
//! data length (uintvars), its content type, its other headers and its data. A part's headers are by their code
//! (WSP's well-known header fields: `Content-Location`, `Content-ID`, `Content-Disposition`) or in text form (a token
//! name and a text value, `Content-ID: <x>`, `Content-Disposition: attachment; filename="a.jpg"`); others are skipped.
//! At most [`super::MAX_PARTS`] parts are kept, and a part that is a multipart itself is read once (one level of
//! nesting; a deeper one is an error).

use super::wsp::{self, ContentType, Reader};
use super::{PduError, MAX_PARTS};

/// The well-known part header codes (WSP Table 39), without their high bit.
const CONTENT_LOCATION: u8 = 0x0E;
const CONTENT_DISPOSITION: u8 = 0x2E;
const CONTENT_ID: u8 = 0x40;
const CONTENT_DISPOSITION_14: u8 = 0x45;

/// The dispositions by their token.
const DISPOSITIONS: [&str; 3] = ["form-data", "attachment", "inline"];

/// A part of a message's body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    pub content_type: ContentType,
    /// Its `Content-ID`, without the `<` and `>`.
    pub content_id: Option<String>,
    pub content_location: Option<String>,
    /// `inline` or `attachment` (`Content-Disposition`), lower case.
    pub disposition: Option<String>,
    /// The `filename` of its `Content-Disposition`.
    pub filename: Option<String>,
    pub data: Vec<u8>,
}

impl Part {
    /// Its name: the disposition's filename, the type's `name` or `filename`, its `Content-Location`, else its
    /// `Content-ID`.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        [
            self.filename.as_deref(),
            self.content_type.name.as_deref(),
            self.content_type.filename.as_deref(),
            self.content_location.as_deref(),
            self.content_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find(|name| !name.trim().is_empty())
    }

    /// Whether it is a multipart (`multipart/*` or WSP's `application/vnd.wap.multipart.*`).
    #[must_use]
    pub fn is_multipart(&self) -> bool {
        is_multipart(&self.content_type.media)
    }
}

/// Whether `media` is a multipart type.
#[must_use]
pub fn is_multipart(media: &str) -> bool {
    media.starts_with("multipart/") || media.starts_with("application/vnd.wap.multipart.")
}

/// Read a multipart body, its parts appended to `parts` (at most [`MAX_PARTS`] in all); `nested` for one inside a part.
///
/// # Errors
///
/// A length past the end, a part's headers that do not parse, or a multipart inside a nested one.
pub fn read(reader: &mut Reader<'_>, nested: bool, parts: &mut Vec<Part>) -> Result<(), PduError> {
    let count = reader.uintvar()?;
    for _ in 0..count {
        let headers_len = reader.uintvar_len()?;
        let data_len = reader.uintvar()?;
        let data_len = usize::try_from(data_len).map_err(|_| PduError::TooLarge)?;
        // a part's headers first: its data's length is checked against what is left after them
        let mut headers = reader.sub(headers_len)?;
        if data_len > reader.remaining() {
            return Err(PduError::Truncated);
        }
        let data = reader.take(data_len)?;
        let mut part = Part {
            content_type: headers.content_type()?,
            ..Part::default()
        };
        read_part_headers(&mut headers, &mut part)?;
        if part.is_multipart() {
            if nested {
                return Err(PduError::TooDeep);
            }
            read(&mut Reader::new(data), true, parts)?;
        } else if parts.len() < MAX_PARTS {
            part.data = data.to_vec();
            parts.push(part);
        }
        if parts.len() >= MAX_PARTS {
            break;
        }
    }
    Ok(())
}

/// A part's headers after its content type, those kept in `part`.
fn read_part_headers(reader: &mut Reader<'_>, part: &mut Part) -> Result<(), PduError> {
    while !reader.at_end() {
        let first = reader.peek()?;
        if first >= 0x80 {
            let code = reader.byte()? & 0x7F;
            let start = reader.clone();
            let read = match code {
                CONTENT_LOCATION => reader.text().map(|text| part.content_location = Some(text)),
                CONTENT_ID => reader.quoted_or_text().map(|id| part.content_id = Some(bare_id(&id))),
                CONTENT_DISPOSITION | CONTENT_DISPOSITION_14 => disposition(reader, part),
                _ => reader.skip_value(),
            };
            if read.is_err() {
                *reader = start;
                reader.skip_value()?;
            }
        } else if first == 0 {
            reader.byte()?;
        } else if first < 32 {
            // no header name: a value by its shape
            reader.skip_value()?;
        } else {
            let name = reader.text()?.to_ascii_lowercase();
            if reader.at_end() {
                break;
            }
            let next = reader.peek()?;
            if (next < 32 && next != 0) || next >= 0x80 {
                // a coded value of a header in text form: not one the codec keeps
                reader.skip_value()?;
                continue;
            }
            let value = reader.quoted_or_text()?;
            match name.as_str() {
                "content-id" => part.content_id = Some(bare_id(&value)),
                "content-location" => part.content_location = Some(value),
                "content-disposition" => text_disposition(&value, part),
                _ => {}
            }
        }
    }
    Ok(())
}

/// A coded `Content-Disposition`: a value length, the disposition (a token, or text) and its parameters.
fn disposition(reader: &mut Reader<'_>, part: &mut Part) -> Result<(), PduError> {
    if reader.peek()? >= 0x80 {
        let token = reader.short_integer()?;
        part.disposition = DISPOSITIONS.get(usize::from(token)).map(|name| (*name).to_string());
        return Ok(());
    }
    let len = reader.value_length()?;
    let mut inner = reader.sub(len)?;
    part.disposition = Some(if inner.peek()? >= 0x80 {
        let token = inner.short_integer()?;
        DISPOSITIONS
            .get(usize::from(token))
            .map_or_else(|| format!("disposition-{token}"), |name| (*name).to_string())
    } else {
        inner.text()?.to_ascii_lowercase()
    });
    let mut params = ContentType::default();
    inner.parameters(&mut params)?;
    part.filename = params.filename.or(params.name).filter(|name| !name.is_empty());
    Ok(())
}

/// A `Content-Disposition` in text form: `attachment; filename="a.jpg"`.
fn text_disposition(value: &str, part: &mut Part) {
    let mut pieces = value.split(';');
    if let Some(kind) = pieces.next() {
        part.disposition = Some(kind.trim().to_ascii_lowercase());
    }
    for piece in pieces {
        if let Some((name, value)) = piece.split_once('=') {
            let name = name.trim().to_ascii_lowercase();
            if name == "filename" || (name == "name" && part.filename.is_none()) {
                part.filename = Some(value.trim().trim_matches('"').to_string()).filter(|name| !name.is_empty());
            }
        }
    }
}

/// A Content-ID without its angle brackets.
fn bare_id(id: &str) -> String {
    id.trim().trim_start_matches('<').trim_end_matches('>').to_string()
}

/// Write a multipart body of `parts`: each with its content type, `Content-ID` (quoted, in angle brackets) and
/// `Content-Location`.
pub fn write(out: &mut Vec<u8>, parts: &[Part]) {
    wsp::put_uintvar(out, u32::try_from(parts.len()).unwrap_or(u32::MAX));
    for part in parts {
        let mut headers = Vec::new();
        wsp::put_content_type(&mut headers, &part.content_type);
        if let Some(id) = &part.content_id {
            headers.push(0x80 | CONTENT_ID);
            wsp::put_quoted(&mut headers, &format!("<{id}>"));
        }
        if let Some(location) = &part.content_location {
            headers.push(0x80 | CONTENT_LOCATION);
            wsp::put_text(&mut headers, location);
        }
        wsp::put_uintvar(out, u32::try_from(headers.len()).unwrap_or(u32::MAX));
        wsp::put_uintvar(out, u32::try_from(part.data.len()).unwrap_or(u32::MAX));
        out.extend_from_slice(&headers);
        out.extend_from_slice(&part.data);
    }
}
