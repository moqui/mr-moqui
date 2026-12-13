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

//! A transcription's `multipart/form-data` body read in memory (plans/Candle-Vulkan.md §6, RH2), within the form's
//! bounds (moqui-ml-api's `audio`): the parts counted before the parse, at most [`MAX_HEAD`] bytes of headers a part,
//! each text field at most [`MAX_FORM_FIELD`] bytes and all of them [`MAX_FORM_FIELDS`]. The body was read whole
//! within the route's own limit; a file part is a range of it, copied once when the audio is taken. The server's
//! gateway reads its forms with the framework's reader, which the helper does not link.

use std::ops::Range;

use moqui_ml_api::audio::{check_part_count, too_many_parts, MAX_FORM_FIELD, MAX_FORM_FIELDS, MAX_FORM_PARTS};
use moqui_ml_api::ApiError;

/// The most bytes of one part's headers.
pub const MAX_HEAD: usize = 8 * 1024;

/// A file part: its name, its declared type and where its bytes are in the body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePart {
    pub field_name: String,
    pub content_type: String,
    pub bytes: Range<usize>,
}

/// A form's parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    /// The text fields, in order.
    pub fields: Vec<(String, String)>,
    pub files: Vec<FilePart>,
}

fn malformed(message: &str) -> ApiError {
    ApiError::invalid(None, "invalid_multipart", message)
}

/// The value of `name` among a header's `;` parameters (`boundary=...`, `name="..."`), its quotes taken off.
fn parameter(header: &str, name: &str) -> Option<String> {
    let mut rest = header;
    loop {
        let (_, after) = rest.split_once(';')?;
        let after = after.trim_start();
        let (key, value) = after.split_once('=')?;
        let value = value.trim_start();
        let (found, next) = match value.strip_prefix('"') {
            Some(quoted) => {
                let mut text = String::new();
                let mut chars = quoted.char_indices();
                let mut end = None;
                while let Some((at, c)) = chars.next() {
                    match c {
                        '\\' => {
                            if let Some((_, escaped)) = chars.next() {
                                text.push(escaped);
                            }
                        }
                        '"' => {
                            end = Some(at + 1);
                            break;
                        }
                        c => text.push(c),
                    }
                }
                (text, quoted.get(end?..).unwrap_or_default())
            }
            None => {
                let end = value.find(';').unwrap_or(value.len());
                (value[..end].trim().to_string(), &value[end..])
            }
        };
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(found);
        }
        rest = next;
    }
}

/// Where `needle` first is in `haystack` from `from`.
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// A part's headers: its field name, its file name when it is a file, and its declared type.
fn read_head(head: &str) -> Result<(String, Option<String>, String), ApiError> {
    let (mut name, mut file, mut content_type) = (None, None, String::new());
    for line in head.split("\r\n") {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("content-disposition") {
            if !value.trim_start().to_ascii_lowercase().starts_with("form-data") {
                return Err(malformed("each part's Content-Disposition is form-data"));
            }
            name = parameter(value, "name");
            file = parameter(value, "filename");
        } else if key.trim().eq_ignore_ascii_case("content-type") {
            content_type = value.trim().chars().take(100).collect();
        }
    }
    let name = name.ok_or_else(|| malformed("a part has no name"))?;
    Ok((name, file, content_type))
}

/// The form in `body`, of `content_type` (`multipart/form-data; boundary=...`).
///
/// # Errors
///
/// 400 `invalid_multipart` for a body that does not follow its boundary, `invalid_value` for more than
/// [`MAX_FORM_PARTS`] parts or text past the bounds.
pub fn read(content_type: &str, body: &[u8]) -> Result<Form, ApiError> {
    let boundary = parameter(content_type, "boundary")
        .filter(|boundary| (1..=70).contains(&boundary.len()))
        .ok_or_else(|| malformed("the form's Content-Type names no boundary of 1 to 70 characters"))?;
    check_part_count(body, &boundary)?;
    let delimiter = format!("\r\n--{boundary}");
    let first = format!("--{boundary}");
    // the first delimiter, after any preamble
    let mut at = if body.starts_with(first.as_bytes()) {
        first.len()
    } else {
        find(body, delimiter.as_bytes(), 0).ok_or_else(|| malformed("the form has no part"))? + delimiter.len()
    };
    let mut form = Form::default();
    let mut text_bytes = 0_usize;
    loop {
        let rest = body.get(at..).unwrap_or_default();
        if rest.starts_with(b"--") {
            return Ok(form);
        }
        // transport padding, then the line end that starts a part
        let padding = rest.iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count();
        if !rest[padding..].starts_with(b"\r\n") {
            return Err(malformed("a delimiter of the form is not followed by a line end"));
        }
        let start = at + padding + 2;
        let head_end = find(body, b"\r\n\r\n", start)
            .filter(|end| end - start <= MAX_HEAD)
            .ok_or_else(|| malformed(&format!("a part's headers do not end within {MAX_HEAD} bytes")))?;
        let head =
            std::str::from_utf8(&body[start..head_end]).map_err(|_| malformed("a part's headers are not UTF-8"))?;
        let (name, file, content_type) = read_head(head)?;
        let content = head_end + 4;
        let end = find(body, delimiter.as_bytes(), content).ok_or_else(|| malformed("the form does not end"))?;
        if form.fields.len() + form.files.len() >= MAX_FORM_PARTS {
            return Err(too_many_parts());
        }
        if file.is_some() {
            form.files.push(FilePart {
                field_name: name,
                content_type,
                bytes: content..end,
            });
        } else {
            let size = end - content;
            text_bytes += size;
            if size > MAX_FORM_FIELD || text_bytes > MAX_FORM_FIELDS {
                let limit = if size > MAX_FORM_FIELD {
                    MAX_FORM_FIELD
                } else {
                    MAX_FORM_FIELDS
                };
                return Err(ApiError::invalid(
                    Some(&name),
                    "invalid_value",
                    &format!("the form's text is over {limit} bytes at {name}"),
                ));
            }
            let value = String::from_utf8(body[content..end].to_vec())
                .map_err(|_| ApiError::invalid(Some(&name), "invalid_value", "a text field is not UTF-8"))?;
            form.fields.push((name, value));
        }
        at = end + delimiter.len();
    }
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
