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

//! The MMS headers (OMA-MMS-ENC 1.2 and 1.3, §7.2 and the assigned numbers of §7.4): each by its code (the octet
//! 0x80 or more), or as text (an application header: a token, then a text value). A PDU's headers start with
//! `X-Mms-Message-Type`, and `Content-Type`, when the PDU has a body, is the last: the body follows it. A header the
//! codec does not know, or one whose value does not parse, is skipped by its value's shape, with the headers after it
//! read; one past the PDU's end is an error.

use super::wsp::{self, ContentType, Reader};
use super::PduError;

/// The header field codes (OMA-MMS-ENC §7.4, Table 12), without their high bit.
pub const BCC: u8 = 0x01;
pub const CC: u8 = 0x02;
pub const CONTENT_LOCATION: u8 = 0x03;
pub const CONTENT_TYPE: u8 = 0x04;
pub const DATE: u8 = 0x05;
pub const DELIVERY_REPORT: u8 = 0x06;
pub const EXPIRY: u8 = 0x08;
pub const FROM: u8 = 0x09;
pub const MESSAGE_CLASS: u8 = 0x0A;
pub const MESSAGE_ID: u8 = 0x0B;
pub const MESSAGE_TYPE: u8 = 0x0C;
pub const MMS_VERSION: u8 = 0x0D;
pub const MESSAGE_SIZE: u8 = 0x0E;
pub const PRIORITY: u8 = 0x0F;
pub const READ_REPORT: u8 = 0x10;
pub const REPORT_ALLOWED: u8 = 0x11;
pub const RESPONSE_STATUS: u8 = 0x12;
pub const RESPONSE_TEXT: u8 = 0x13;
pub const STATUS: u8 = 0x15;
pub const SUBJECT: u8 = 0x16;
pub const TO: u8 = 0x17;
pub const TRANSACTION_ID: u8 = 0x18;
pub const RETRIEVE_STATUS: u8 = 0x19;
pub const RETRIEVE_TEXT: u8 = 0x1A;
pub const READ_STATUS: u8 = 0x1B;

/// Yes and No (`X-Mms-Delivery-Report` and the like).
pub const YES: u8 = 128;
pub const NO: u8 = 129;

/// From's tokens: an address follows, or the MMSC inserts the sender's.
const ADDRESS_PRESENT: u8 = 128;
const INSERT_ADDRESS: u8 = 129;
/// Expiry's tokens: an absolute date, or seconds from now.
const ABSOLUTE: u8 = 128;
const RELATIVE: u8 = 129;

/// The message classes by their token.
const CLASSES: [&str; 4] = ["personal", "advertisement", "informational", "auto"];

/// When a message expires (`X-Mms-Expiry`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expiry {
    /// Seconds since 1970.
    At(u64),
    /// Seconds from when it was sent.
    In(u64),
}

/// The headers of a PDU as read: the ones the codec uses, each as its value says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Headers {
    pub message_type: u8,
    pub transaction_id: Option<String>,
    /// `X-Mms-MMS-Version`, as its octet's value (0x12 for 1.2).
    pub version: Option<u8>,
    /// Seconds since 1970.
    pub date: Option<u64>,
    /// The sender's address (its `/TYPE=` suffix left off); none for the insert-address token or no From.
    pub from: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: Option<String>,
    pub message_class: Option<String>,
    pub message_id: Option<String>,
    pub content_location: Option<String>,
    pub message_size: Option<u64>,
    pub expiry: Option<Expiry>,
    pub delivery_report: Option<bool>,
    pub read_report: Option<bool>,
    pub report_allowed: Option<bool>,
    pub priority: Option<u8>,
    pub response_status: Option<u8>,
    pub response_text: Option<String>,
    pub retrieve_status: Option<u8>,
    pub retrieve_text: Option<String>,
    /// `X-Mms-Status` (m-delivery-ind): Retrieved is 129.
    pub status: Option<u8>,
    /// `X-Mms-Read-Status` (m-read-orig-ind): Read is 128.
    pub read_status: Option<u8>,
    /// `Content-Type`, the last header: the body follows it.
    pub content_type: Option<ContentType>,
}

/// An address as a PDU writes it (`+15551234567/TYPE=PLMN`), without its type.
#[must_use]
pub fn plain_address(address: &str) -> String {
    let address = address.trim();
    match address.find("/TYPE=").or_else(|| address.find("/type=")) {
        Some(at) => address[..at].to_string(),
        None => address.to_string(),
    }
}

/// An address for a PDU: a phone number (digits, `+`, and the separators people write) with `/TYPE=PLMN`, an e-mail
/// address as it is.
#[must_use]
pub fn typed_address(address: &str) -> String {
    let address = address.trim();
    if address.contains('@') || address.contains("/TYPE=") {
        return address.to_string();
    }
    let number: String = address
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+' || c.is_ascii_alphabetic())
        .collect();
    format!("{number}/TYPE=PLMN")
}

/// Read a PDU's headers, up to and with its `Content-Type` (the body follows it) or to its end.
///
/// # Errors
///
/// The first header is not `X-Mms-Message-Type`, or a header runs past the end.
pub fn read(reader: &mut Reader<'_>) -> Result<Headers, PduError> {
    let mut headers = Headers::default();
    if reader.peek()? != 0x80 | MESSAGE_TYPE {
        return Err(PduError::NotMms);
    }
    reader.byte()?;
    headers.message_type = reader.byte()?;
    while !reader.at_end() {
        let first = reader.peek()?;
        if first < 0x80 {
            // an application header: a token text and a text value, neither kept
            reader.text_bytes()?;
            if !reader.at_end() {
                reader.skip_value()?;
            }
            continue;
        }
        let code = reader.byte()? & 0x7F;
        let start = reader.clone();
        match field(reader, code, &mut headers) {
            Ok(true) => return Ok(headers),
            Ok(false) => {}
            // the body's type, with no way to find the body without it
            Err(err) if code == CONTENT_TYPE => return Err(err),
            Err(_) => {
                // a value that does not parse is left, by its shape
                *reader = start;
                reader.skip_value()?;
            }
        }
    }
    Ok(headers)
}

/// Read the value of the header `code` into `headers`: true after `Content-Type`, the last.
fn field(reader: &mut Reader<'_>, code: u8, headers: &mut Headers) -> Result<bool, PduError> {
    match code {
        TRANSACTION_ID => headers.transaction_id = Some(reader.text()?),
        MMS_VERSION => headers.version = Some(reader.short_integer()?),
        DATE => headers.date = Some(reader.date()?),
        FROM => {
            let len = reader.value_length()?;
            let mut inner = reader.sub(len)?;
            headers.from = match inner.byte()? {
                ADDRESS_PRESENT => Some(plain_address(&inner.encoded_string()?)),
                INSERT_ADDRESS => None,
                _ => return Err(PduError::Malformed("From")),
            };
        }
        TO => headers.to.push(plain_address(&reader.encoded_string()?)),
        CC => headers.cc.push(plain_address(&reader.encoded_string()?)),
        BCC => headers.bcc.push(plain_address(&reader.encoded_string()?)),
        SUBJECT => headers.subject = Some(reader.encoded_string()?),
        MESSAGE_CLASS => {
            headers.message_class = Some(if reader.peek()? >= 0x80 {
                let token = reader.short_integer()?;
                CLASSES
                    .get(usize::from(token))
                    .map_or_else(|| format!("class-{token}"), |class| (*class).to_string())
            } else {
                reader.text()?.to_ascii_lowercase()
            });
        }
        MESSAGE_ID => headers.message_id = Some(reader.text()?),
        CONTENT_LOCATION => headers.content_location = Some(reader.text()?),
        MESSAGE_SIZE => headers.message_size = Some(reader.long_integer()?),
        EXPIRY => {
            let len = reader.value_length()?;
            let mut inner = reader.sub(len)?;
            headers.expiry = Some(match inner.byte()? {
                ABSOLUTE => Expiry::At(inner.date()?),
                RELATIVE => Expiry::In(inner.integer()?),
                _ => return Err(PduError::Malformed("Expiry")),
            });
        }
        DELIVERY_REPORT => headers.delivery_report = Some(yes_no(reader)?),
        READ_REPORT => headers.read_report = Some(yes_no(reader)?),
        REPORT_ALLOWED => headers.report_allowed = Some(yes_no(reader)?),
        PRIORITY => headers.priority = Some(reader.byte()?),
        RESPONSE_STATUS => headers.response_status = Some(reader.byte()?),
        RESPONSE_TEXT => headers.response_text = Some(reader.encoded_string()?),
        RETRIEVE_STATUS => headers.retrieve_status = Some(reader.byte()?),
        RETRIEVE_TEXT => headers.retrieve_text = Some(reader.encoded_string()?),
        STATUS => headers.status = Some(reader.byte()?),
        READ_STATUS => headers.read_status = Some(reader.byte()?),
        CONTENT_TYPE => {
            headers.content_type = Some(reader.content_type()?);
            return Ok(true);
        }
        _ => reader.skip_value()?,
    }
    Ok(false)
}

fn yes_no(reader: &mut Reader<'_>) -> Result<bool, PduError> {
    match reader.byte()? {
        YES => Ok(true),
        NO => Ok(false),
        _ => Err(PduError::Malformed("Yes or No")),
    }
}

/// Write a header's code.
pub fn put_code(out: &mut Vec<u8>, code: u8) {
    out.push(0x80 | code);
}

/// Write `X-Mms-Message-Type`, `X-Mms-Transaction-Id` and `X-Mms-MMS-Version` (1.2), the first three in that order.
pub fn put_start(out: &mut Vec<u8>, message_type: u8, transaction_id: &str) {
    put_code(out, MESSAGE_TYPE);
    out.push(message_type);
    put_code(out, TRANSACTION_ID);
    wsp::put_text(out, transaction_id);
    put_code(out, MMS_VERSION);
    wsp::put_short(out, 0x12);
}

/// Write From as the insert-address token: the MMSC puts the SIM's own number in.
pub fn put_from_insert(out: &mut Vec<u8>) {
    put_code(out, FROM);
    out.push(1);
    out.push(INSERT_ADDRESS);
}

/// Write an address header (To, Cc) of `address` with its type.
pub fn put_address(out: &mut Vec<u8>, code: u8, address: &str) {
    put_code(out, code);
    wsp::put_encoded_string(out, &typed_address(address));
}

/// Write a relative `X-Mms-Expiry` of `seconds`.
pub fn put_expiry_in(out: &mut Vec<u8>, seconds: u64) {
    let mut inner = vec![RELATIVE];
    wsp::put_long(&mut inner, seconds);
    put_code(out, EXPIRY);
    wsp::put_with_length(out, &inner);
}

/// Write a Yes or No header.
pub fn put_yes_no(out: &mut Vec<u8>, code: u8, yes: bool) {
    put_code(out, code);
    out.push(if yes { YES } else { NO });
}
