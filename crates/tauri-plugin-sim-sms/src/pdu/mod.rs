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

//! The MMS PDUs (plans/archive/Comms-Messaging2.md §2, *MMS PDUs*), written from OMA-MMS-ENC 1.2 and 1.3 and WAP-230 (WSP),
//! with no outside crate: Android's `SmsManager.sendMultimediaMessage` and `downloadMultimediaMessage` do the carrier
//! and APN part, and take and give the PDUs' bytes.
//!
//! - [`encode_send_req`]: an m-send-req (128): To and Cc (a group is several), Subject, Date, Delivery-Report,
//!   Expiry, and a `multipart/related` body whose start is a SMIL part laid out from the parts (the text, then each
//!   picture); [`encode_notifyresp_ind`] (131) and [`encode_acknowledge_ind`] (133).
//! - [`decode`]: m-send-conf (129), m-notification-ind (130), m-retrieve-conf (132, with `X-Mms-Retrieve-Status`;
//!   `multipart/related` or `multipart/mixed`, with or without SMIL), m-delivery-ind (134) and m-read-orig-ind (136);
//!   and m-send-req, so what is encoded reads back.
//! - Limits: a PDU over [`MAX_PDU`], a length past the end, a part longer than the PDU and nesting past one level are
//!   errors, never a panic; at most [`MAX_PARTS`] parts are kept. A header that does not parse is an error when the PDU
//!   needs it (the message type, `Transaction-Id`, a notification's `Content-Location`); another one is left.

pub mod headers;
pub mod multipart;
pub mod wsp;

use std::fmt;

pub use headers::{Expiry, Headers};
pub use multipart::Part;
pub use wsp::ContentType;

use wsp::Reader;

/// The largest PDU taken or made.
pub const MAX_PDU: usize = 2 * 1024 * 1024;
/// The most parts of a message kept.
pub const MAX_PARTS: usize = 20;

/// The message types (`X-Mms-Message-Type`).
pub const M_SEND_REQ: u8 = 128;
pub const M_SEND_CONF: u8 = 129;
pub const M_NOTIFICATION_IND: u8 = 130;
pub const M_NOTIFYRESP_IND: u8 = 131;
pub const M_RETRIEVE_CONF: u8 = 132;
pub const M_ACKNOWLEDGE_IND: u8 = 133;
pub const M_DELIVERY_IND: u8 = 134;
pub const M_READ_ORIG_IND: u8 = 136;

/// `X-Mms-Response-Status` and `X-Mms-Retrieve-Status` Ok.
pub const STATUS_OK: u8 = 128;
/// `X-Mms-Status` (m-notifyresp-ind, m-delivery-ind): Expired, Retrieved, Rejected, Deferred.
pub const STATUS_EXPIRED: u8 = 128;
pub const STATUS_RETRIEVED: u8 = 129;
pub const STATUS_REJECTED: u8 = 130;
pub const STATUS_DEFERRED: u8 = 131;
/// `X-Mms-Read-Status` Read.
pub const READ_STATUS_READ: u8 = 128;

/// Why a PDU was not read or made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PduError {
    /// A length or a value past the end.
    Truncated,
    /// A uintvar longer than 5 octets.
    BadUintvar,
    /// Over [`MAX_PDU`].
    TooLarge,
    /// A multipart nested past one level.
    TooDeep,
    /// Not an MMS PDU (its first header is not the message type).
    NotMms,
    /// A header the PDU needs is not there (or did not parse).
    Missing(&'static str),
    /// A value of the wrong shape.
    Malformed(&'static str),
}

impl fmt::Display for PduError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "the PDU ends early"),
            Self::BadUintvar => write!(f, "a uintvar longer than 5 octets"),
            Self::TooLarge => write!(f, "the PDU is over {MAX_PDU} bytes"),
            Self::TooDeep => write!(f, "a multipart nested past one level"),
            Self::NotMms => write!(f, "not an MMS PDU"),
            Self::Missing(what) => write!(f, "no {what}"),
            Self::Malformed(what) => write!(f, "a {what} that is not one"),
        }
    }
}

impl std::error::Error for PduError {}

/// A message with a body: an m-retrieve-conf (or an m-send-req read back).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub headers: Headers,
    /// The body's media type (`application/vnd.wap.multipart.related`, or one part's own).
    pub content_type: ContentType,
    pub parts: Vec<Part>,
}

impl Message {
    /// Whether it was retrieved (no `X-Mms-Retrieve-Status`, or Ok).
    #[must_use]
    pub fn retrieved(&self) -> bool {
        self.headers.retrieve_status.is_none_or(|status| status == STATUS_OK)
    }

    /// Its text: its `text/plain` parts, each in its charset, joined by a line.
    #[must_use]
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .filter(|part| part.content_type.media == "text/plain")
            .map(|part| wsp::decode_text(&part.data, part.content_type.charset.unwrap_or(wsp::UTF_8)))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Its files: the parts that are neither its text nor its SMIL.
    #[must_use]
    pub fn files(&self) -> Vec<&Part> {
        self.parts
            .iter()
            .filter(|part| part.content_type.media != "text/plain" && part.content_type.media != "application/smil")
            .collect()
    }
}

/// An m-send-conf: the MMSC's answer to a send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendConf {
    pub transaction_id: String,
    pub response_status: u8,
    pub response_text: Option<String>,
    /// The message's id, which its receipts name.
    pub message_id: Option<String>,
}

impl SendConf {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.response_status == STATUS_OK
    }
}

/// An m-notification-ind: a message waits at the MMSC, to be fetched from its `Content-Location`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub transaction_id: String,
    pub content_location: String,
    pub from: Option<String>,
    pub subject: Option<String>,
    pub message_class: Option<String>,
    pub message_size: Option<u64>,
    pub expiry: Option<Expiry>,
}

/// An m-delivery-ind: a sent message reached (or did not reach) a recipient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryInd {
    pub message_id: String,
    pub to: Vec<String>,
    pub date: Option<u64>,
    /// `X-Mms-Status`: [`STATUS_RETRIEVED`] is delivered.
    pub status: u8,
}

/// An m-read-orig-ind: a recipient read (or deleted unread) a sent message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOrigInd {
    pub message_id: String,
    pub from: Option<String>,
    pub date: Option<u64>,
    /// [`READ_STATUS_READ`] is read.
    pub read_status: u8,
}

/// A PDU read by [`decode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pdu {
    SendReq(Message),
    SendConf(SendConf),
    Notification(Notification),
    RetrieveConf(Message),
    DeliveryInd(DeliveryInd),
    ReadOrigInd(ReadOrigInd),
    /// Another type, by its code: not read further.
    Other(u8),
}

impl Pdu {
    /// Its type by name, for the log: what is in it (numbers, text) never goes there.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Pdu::SendReq(_) => "m-send-req".to_string(),
            Pdu::SendConf(_) => "m-send-conf".to_string(),
            Pdu::Notification(_) => "m-notification-ind".to_string(),
            Pdu::RetrieveConf(_) => "m-retrieve-conf".to_string(),
            Pdu::DeliveryInd(_) => "m-delivery-ind".to_string(),
            Pdu::ReadOrigInd(_) => "m-read-orig-ind".to_string(),
            Pdu::Other(code) => format!("type {code}"),
        }
    }
}

/// A file of a message to send (a picture, a video, a contact card).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Its MIME type (`image/jpeg`).
    pub content_type: String,
    /// Its name (`IMG_0001.jpg`); one is made from its type when it has none.
    pub name: String,
    pub data: Vec<u8>,
}

/// An m-send-req to make.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outgoing {
    pub transaction_id: String,
    /// The recipients: numbers (E.164 or as typed) or e-mail addresses; a group is several.
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: Option<String>,
    /// Seconds since 1970.
    pub date: Option<u64>,
    pub delivery_report: bool,
    /// Seconds the MMSC keeps it for a recipient who has not fetched it.
    pub expiry_seconds: Option<u64>,
    pub text: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// Read a PDU.
///
/// # Errors
///
/// Over [`MAX_PDU`], not an MMS PDU, a length past the end, nesting past one level, or a header the PDU needs missing.
pub fn decode(bytes: &[u8]) -> Result<Pdu, PduError> {
    if bytes.len() > MAX_PDU {
        return Err(PduError::TooLarge);
    }
    let mut reader = Reader::new(bytes);
    let headers = headers::read(&mut reader)?;
    match headers.message_type {
        M_SEND_REQ | M_RETRIEVE_CONF => {
            let message = message(headers, &mut reader)?;
            Ok(if message.headers.message_type == M_SEND_REQ {
                Pdu::SendReq(message)
            } else {
                Pdu::RetrieveConf(message)
            })
        }
        M_SEND_CONF => Ok(Pdu::SendConf(SendConf {
            transaction_id: headers.transaction_id.ok_or(PduError::Missing("Transaction-Id"))?,
            response_status: headers
                .response_status
                .ok_or(PduError::Missing("X-Mms-Response-Status"))?,
            response_text: headers.response_text,
            message_id: headers.message_id,
        })),
        M_NOTIFICATION_IND => Ok(Pdu::Notification(Notification {
            transaction_id: headers.transaction_id.ok_or(PduError::Missing("Transaction-Id"))?,
            content_location: headers
                .content_location
                .filter(|location| !location.is_empty())
                .ok_or(PduError::Missing("Content-Location"))?,
            from: headers.from,
            subject: headers.subject,
            message_class: headers.message_class,
            message_size: headers.message_size,
            expiry: headers.expiry,
        })),
        M_DELIVERY_IND => Ok(Pdu::DeliveryInd(DeliveryInd {
            message_id: headers.message_id.ok_or(PduError::Missing("Message-ID"))?,
            to: headers.to,
            date: headers.date,
            status: headers.status.ok_or(PduError::Missing("X-Mms-Status"))?,
        })),
        M_READ_ORIG_IND => Ok(Pdu::ReadOrigInd(ReadOrigInd {
            message_id: headers.message_id.ok_or(PduError::Missing("Message-ID"))?,
            from: headers.from,
            date: headers.date,
            read_status: headers.read_status.ok_or(PduError::Missing("X-Mms-Read-Status"))?,
        })),
        other => Ok(Pdu::Other(other)),
    }
}

/// A message's body after its headers: a multipart, or one part of the headers' content type.
fn message(headers: Headers, reader: &mut Reader<'_>) -> Result<Message, PduError> {
    if headers.message_type == M_SEND_REQ && headers.transaction_id.is_none() {
        return Err(PduError::Missing("Transaction-Id"));
    }
    let Some(content_type) = headers.content_type.clone() else {
        // a retrieve that failed has no body
        return Ok(Message {
            headers,
            ..Message::default()
        });
    };
    let mut parts = Vec::new();
    if multipart::is_multipart(&content_type.media) {
        if !reader.at_end() {
            multipart::read(reader, false, &mut parts)?;
        }
    } else {
        parts.push(Part {
            content_type: content_type.clone(),
            data: reader.rest().to_vec(),
            ..Part::default()
        });
    }
    Ok(Message {
        headers,
        content_type,
        parts,
    })
}

/// A name of a part for a PDU (its `Content-Location`): letters, digits, `.`, `_` and `-`, at most 40, else one made
/// from its place and type.
fn part_name(name: &str, at: usize, content_type: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    let clean = clean.trim_start_matches('.');
    if clean.is_empty() || clean.len() > 40 {
        let extension = content_type.rsplit('/').next().unwrap_or("bin");
        let extension: String = extension.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
        return format!("part_{at}.{extension}");
    }
    clean.to_string()
}

/// The SMIL element of a part's type.
fn smil_element(content_type: &str) -> &'static str {
    if content_type.starts_with("image/") {
        "img"
    } else if content_type.starts_with("video/") {
        "video"
    } else if content_type.starts_with("audio/") {
        "audio"
    } else if content_type.starts_with("text/plain") {
        "text"
    } else {
        "ref"
    }
}

/// The SMIL laid out from the parts' names and types: the text below, each picture above, one after the other.
fn smil(parts: &[(String, String)]) -> String {
    let mut body = String::new();
    for (name, content_type) in parts {
        let element = smil_element(content_type);
        let region = if element == "text" {
            " region=\"Text\""
        } else if element == "img" || element == "video" {
            " region=\"Image\""
        } else {
            ""
        };
        body.push_str(&format!(
            "<par dur=\"5000ms\"><{element} src=\"{name}\"{region}/></par>"
        ));
    }
    format!(
        "<smil><head><layout><root-layout/><region id=\"Image\" fit=\"meet\" top=\"0\" left=\"0\" height=\"80%\" \
         width=\"100%\"/><region id=\"Text\" top=\"80%\" left=\"0\" height=\"20%\" width=\"100%\" fit=\"scroll\"/>\
         </layout></head><body>{body}</body></smil>"
    )
}

/// Make an m-send-req: its headers in the spec's order (the type, `Transaction-Id` and the version first, From as the
/// insert-address token, `Content-Type` last), and a `multipart/related` body whose start is a SMIL part, then the
/// text (UTF-8) and each file.
///
/// # Errors
///
/// No recipient, no transaction id, nothing to send, or over [`MAX_PDU`].
pub fn encode_send_req(outgoing: &Outgoing) -> Result<Vec<u8>, PduError> {
    if outgoing.to.is_empty() && outgoing.cc.is_empty() {
        return Err(PduError::Missing("To"));
    }
    if outgoing.transaction_id.is_empty() {
        return Err(PduError::Missing("Transaction-Id"));
    }
    let text = outgoing.text.as_deref().filter(|text| !text.is_empty());
    if text.is_none() && outgoing.attachments.is_empty() {
        return Err(PduError::Missing("a text or a file"));
    }
    let mut out = Vec::new();
    headers::put_start(&mut out, M_SEND_REQ, &outgoing.transaction_id);
    if let Some(date) = outgoing.date {
        headers::put_code(&mut out, headers::DATE);
        wsp::put_long(&mut out, date);
    }
    headers::put_from_insert(&mut out);
    for to in &outgoing.to {
        headers::put_address(&mut out, headers::TO, to);
    }
    for cc in &outgoing.cc {
        headers::put_address(&mut out, headers::CC, cc);
    }
    if let Some(subject) = outgoing.subject.as_deref().filter(|subject| !subject.is_empty()) {
        headers::put_code(&mut out, headers::SUBJECT);
        wsp::put_encoded_string(&mut out, subject);
    }
    headers::put_code(&mut out, headers::MESSAGE_CLASS);
    out.push(128);
    if let Some(seconds) = outgoing.expiry_seconds {
        headers::put_expiry_in(&mut out, seconds);
    }
    headers::put_yes_no(&mut out, headers::DELIVERY_REPORT, outgoing.delivery_report);
    headers::put_yes_no(&mut out, headers::READ_REPORT, false);

    let mut parts = Vec::new();
    let mut laid_out = Vec::new();
    if let Some(text) = text {
        let name = "text_0.txt".to_string();
        laid_out.push((name.clone(), "text/plain".to_string()));
        parts.push(Part {
            content_type: ContentType {
                media: "text/plain".to_string(),
                charset: Some(wsp::UTF_8),
                ..ContentType::default()
            },
            content_id: Some("text_0".to_string()),
            content_location: Some(name),
            data: text.as_bytes().to_vec(),
            ..Part::default()
        });
    }
    let mut taken = std::collections::HashSet::new();
    for (at, attachment) in outgoing.attachments.iter().enumerate() {
        let mut name = part_name(&attachment.name, at, &attachment.content_type);
        if !taken.insert(name.clone()) {
            name = format!("{at}_{name}");
            taken.insert(name.clone());
        }
        laid_out.push((name.clone(), attachment.content_type.clone()));
        parts.push(Part {
            content_type: ContentType {
                media: attachment.content_type.to_ascii_lowercase(),
                name: Some(name.clone()),
                ..ContentType::default()
            },
            content_id: Some(name.clone()),
            content_location: Some(name),
            data: attachment.data.clone(),
            ..Part::default()
        });
    }
    parts.insert(
        0,
        Part {
            content_type: ContentType {
                media: "application/smil".to_string(),
                ..ContentType::default()
            },
            content_id: Some("smil".to_string()),
            content_location: Some("smil.xml".to_string()),
            data: smil(&laid_out).into_bytes(),
            ..Part::default()
        },
    );
    headers::put_code(&mut out, headers::CONTENT_TYPE);
    wsp::put_content_type(
        &mut out,
        &ContentType {
            media: "application/vnd.wap.multipart.related".to_string(),
            start: Some("<smil>".to_string()),
            type_param: Some("application/smil".to_string()),
            ..ContentType::default()
        },
    );
    multipart::write(&mut out, &parts);
    if out.len() > MAX_PDU {
        return Err(PduError::TooLarge);
    }
    Ok(out)
}

/// Make an m-notifyresp-ind for the notification of `transaction_id`: `status` [`STATUS_RETRIEVED`] once it was
/// fetched (or [`STATUS_DEFERRED`], [`STATUS_REJECTED`]); `report_allowed` whether the sender may have a delivery
/// report.
#[must_use]
pub fn encode_notifyresp_ind(transaction_id: &str, status: u8, report_allowed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    headers::put_start(&mut out, M_NOTIFYRESP_IND, transaction_id);
    headers::put_code(&mut out, headers::STATUS);
    out.push(status);
    headers::put_yes_no(&mut out, headers::REPORT_ALLOWED, report_allowed);
    out
}

/// Make an m-acknowledge-ind for a message of `transaction_id` fetched later by hand (its m-retrieve-conf's).
#[must_use]
pub fn encode_acknowledge_ind(transaction_id: &str, report_allowed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    headers::put_start(&mut out, M_ACKNOWLEDGE_IND, transaction_id);
    headers::put_yes_no(&mut out, headers::REPORT_ALLOWED, report_allowed);
    out
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
