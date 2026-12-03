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

//! The PDUs from fixed bytes, laid out by hand from OMA-MMS-ENC 1.2/1.3 and WAP-230 as carriers send them, and what
//! the encoder makes read back.

use super::wsp::{self, Reader};
use super::*;

/// A uintvar's octets.
fn uv(value: u32) -> Vec<u8> {
    let mut out = Vec::new();
    wsp::put_uintvar(&mut out, value);
    out
}

/// A text string's octets.
fn t(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.push(0);
    out
}

/// A multipart entry: its lengths, its content type, its other headers and its data.
fn entry(content_type: &[u8], headers: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = uv((content_type.len() + headers.len()) as u32);
    out.extend(uv(data.len() as u32));
    out.extend_from_slice(content_type);
    out.extend_from_slice(headers);
    out.extend_from_slice(data);
    out
}

fn cat(pieces: &[&[u8]]) -> Vec<u8> {
    pieces.concat()
}

/// An m-notification-ind as a carrier sends it in a WAP push.
fn notification() -> Vec<u8> {
    cat(&[
        &[0x8C, 0x82],
        &[0x98],
        &t("T7d2a"),
        &[0x8D, 0x92],
        &[0x89],
        &[24, 0x80],
        &t("+15551234567/TYPE=PLMN"),
        &[0x96],
        &t("Lunch"),
        &[0x8A, 0x80],
        &[0x8E, 0x02, 0x0B, 0xB8],
        &[0x88, 0x05, 0x81, 0x03, 0x03, 0xF4, 0x80],
        // an application header the codec does not know, and a coded one
        &t("X-Carrier"),
        &t("on"),
        &[0xBF, 0x80],
        &[0x83],
        &t("http://mmsc.example.net/m/abc123"),
    ])
}

#[test]
fn an_m_notification_ind_reads_its_location_sender_size_and_expiry() {
    let Pdu::Notification(notified) = decode(&notification()).unwrap() else {
        panic!("not a notification");
    };
    assert_eq!(notified.transaction_id, "T7d2a");
    assert_eq!(notified.content_location, "http://mmsc.example.net/m/abc123");
    assert_eq!(notified.from.as_deref(), Some("+15551234567"));
    assert_eq!(notified.subject.as_deref(), Some("Lunch"));
    assert_eq!(notified.message_class.as_deref(), Some("personal"));
    assert_eq!(notified.message_size, Some(3000));
    assert_eq!(notified.expiry, Some(Expiry::In(259_200)));
}

#[test]
fn a_notification_without_its_location_or_transaction_is_an_error() {
    let mut bytes = notification();
    let at = bytes.iter().rposition(|byte| *byte == 0x83).unwrap();
    bytes.truncate(at);
    assert_eq!(decode(&bytes), Err(PduError::Missing("Content-Location")));
    let no_transaction = cat(&[&[0x8C, 0x82, 0x8D, 0x92, 0x83], &t("http://m/x")]);
    assert_eq!(decode(&no_transaction), Err(PduError::Missing("Transaction-Id")));
    // the message type first, or it is no MMS PDU
    assert_eq!(decode(&[0x98, b'T', 0, 0x8C, 0x82]), Err(PduError::NotMms));
}

/// An m-retrieve-conf with a `multipart/related` body: SMIL first, a UTF-8 text with a text-form Content-ID, and a
/// JPEG with a coded Content-Disposition naming its file.
fn retrieve_related() -> Vec<u8> {
    let smil = b"<smil><body><par><img src=\"cat.jpg\"/><text src=\"text_0.txt\"/></par></body></smil>";
    let text = "Here's the cat \u{1F431}".as_bytes();
    let jpeg = [
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0xFF, 0xD9,
    ];
    // application/smil as text, with the coded Content-ID (quoted) and Content-Location
    let smil_part = entry(
        &t("application/smil"),
        &cat(&[&[0xC0, b'"'], &t("<smil>"), &[0x8E], &t("smil.xml")]),
        smil,
    );
    // text/plain; charset=utf-8, its Content-ID in text form
    let text_part = entry(
        &[0x03, 0x83, 0x81, 0xEA],
        &cat(&[
            &t("Content-ID"),
            &t("<text_0>"),
            &t("Content-Location"),
            &t("text_0.txt"),
        ]),
        text,
    );
    // image/jpeg; name=cat.jpg, Content-Disposition: attachment; filename=IMG_0042.jpg
    let mut disposition = vec![0x81, 0x98];
    disposition.extend(t("IMG_0042.jpg"));
    let mut jpeg_headers = vec![0xC0, b'"'];
    jpeg_headers.extend(t("<cat>"));
    jpeg_headers.push(0xAE);
    jpeg_headers.push(disposition.len() as u8);
    jpeg_headers.extend(disposition);
    let jpeg_type = cat(&[&[0x0A, 0x9E, 0x85], &t("cat.jpg")]);
    let jpeg_part = entry(&jpeg_type, &jpeg_headers, &jpeg);
    let content_type = cat(&[&[0xB3, 0x89], &t("application/smil"), &[0x8A], &t("<smil>")]);
    cat(&[
        &[0x8C, 0x84],
        &[0x98],
        &t("T7d2a"),
        &[0x8D, 0x93],
        &[0x8B],
        &t("msg-0042@mmsc.example.net"),
        &[0x85, 0x04, 0x65, 0x5F, 0x2B, 0x00],
        &[0x89, 0x0E, 0x80],
        &t("+15551234567"),
        &[0x97],
        &t("+15557654321/TYPE=PLMN"),
        &[0x97],
        &t("+15550001111/TYPE=PLMN"),
        &[0x82],
        &t("+15550002222/TYPE=PLMN"),
        &[0x96, 0x08, 0xEA],
        &t("Caf\u{e9}!"),
        &[0x99, 0x80],
        &[0x84, content_type.len() as u8],
        &content_type,
        &uv(3),
        &smil_part,
        &text_part,
        &jpeg_part,
    ])
}

#[test]
fn an_m_retrieve_conf_with_a_related_body_reads_its_text_files_and_people() {
    let Pdu::RetrieveConf(message) = decode(&retrieve_related()).unwrap() else {
        panic!("not a retrieve-conf");
    };
    assert!(message.retrieved());
    assert_eq!(message.headers.version, Some(0x13));
    assert_eq!(message.headers.message_id.as_deref(), Some("msg-0042@mmsc.example.net"));
    assert_eq!(message.headers.date, Some(0x655F_2B00));
    assert_eq!(message.headers.from.as_deref(), Some("+15551234567"));
    assert_eq!(message.headers.to, ["+15557654321", "+15550001111"]);
    assert_eq!(message.headers.cc, ["+15550002222"]);
    assert_eq!(message.headers.subject.as_deref(), Some("Caf\u{e9}!"));
    assert_eq!(message.content_type.media, "application/vnd.wap.multipart.related");
    assert_eq!(message.content_type.start.as_deref(), Some("<smil>"));
    assert_eq!(message.content_type.type_param.as_deref(), Some("application/smil"));
    assert_eq!(message.parts.len(), 3);
    assert_eq!(message.parts[0].content_id.as_deref(), Some("smil"));
    assert_eq!(message.parts[1].content_id.as_deref(), Some("text_0"));
    assert_eq!(message.parts[1].content_location.as_deref(), Some("text_0.txt"));
    assert_eq!(message.text(), "Here's the cat \u{1F431}");
    let files = message.files();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].content_type.media, "image/jpeg");
    assert_eq!(files[0].disposition.as_deref(), Some("attachment"));
    assert_eq!(files[0].name(), Some("IMG_0042.jpg"));
    assert_eq!(files[0].content_type.name.as_deref(), Some("cat.jpg"));
    assert_eq!(&files[0].data[..2], &[0xFF, 0xD8]);
}

/// An m-retrieve-conf with a `multipart/mixed` body and no SMIL: a UTF-16 text (with its byte order mark), a PNG whose
/// Content-Disposition is in text form, and a vCard.
fn retrieve_mixed() -> Vec<u8> {
    let mut utf16 = vec![0xFE, 0xFF];
    for unit in "Hola, \u{f1}and\u{fa}".encode_utf16() {
        utf16.extend(unit.to_be_bytes());
    }
    let text_part = entry(&[0x05, 0x83, 0x81, 0x02, 0x03, 0xF7], &[], &utf16);
    let png_part = entry(
        &[0xA0],
        &cat(&[&t("Content-Disposition"), &t("inline; filename=\"map.png\"")]),
        &[0x89, b'P', b'N', b'G'],
    );
    let card_part = entry(&[0x87], &[], b"BEGIN:VCARD\r\nEND:VCARD\r\n");
    cat(&[
        &[0x8C, 0x84, 0x98],
        &t("T2"),
        &[0x8D, 0x92, 0x89, 0x01, 0x81, 0x84, 0xA3],
        &uv(3),
        &text_part,
        &png_part,
        &card_part,
    ])
}

#[test]
fn an_m_retrieve_conf_with_a_mixed_body_and_no_smil_reads_utf16_and_a_text_form_disposition() {
    let Pdu::RetrieveConf(message) = decode(&retrieve_mixed()).unwrap() else {
        panic!("not a retrieve-conf");
    };
    assert_eq!(message.content_type.media, "application/vnd.wap.multipart.mixed");
    assert_eq!(message.headers.from, None);
    assert_eq!(message.text(), "Hola, \u{f1}and\u{fa}");
    let files = message.files();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].content_type.media, "image/png");
    assert_eq!(files[0].disposition.as_deref(), Some("inline"));
    assert_eq!(files[0].name(), Some("map.png"));
    assert_eq!(files[1].content_type.media, "text/x-vcard");
}

#[test]
fn a_retrieve_status_not_ok_leaves_the_message_not_retrieved() {
    let bytes = cat(&[
        &[0x8C, 0x84, 0x98],
        &t("T3"),
        &[0x8D, 0x92, 0x99, 0xE0, 0x9A],
        &t("Message not found"),
    ]);
    let Pdu::RetrieveConf(message) = decode(&bytes).unwrap() else {
        panic!("not a retrieve-conf");
    };
    assert!(!message.retrieved());
    assert_eq!(message.headers.retrieve_status, Some(0xE0));
    assert_eq!(message.headers.retrieve_text.as_deref(), Some("Message not found"));
    assert!(message.parts.is_empty());
}

#[test]
fn a_single_part_body_is_the_message_itself() {
    let bytes = cat(&[&[0x8C, 0x84, 0x98], &t("T4"), &[0x8D, 0x92, 0x84, 0x83], b"plain words"]);
    let Pdu::RetrieveConf(message) = decode(&bytes).unwrap() else {
        panic!("not a retrieve-conf");
    };
    assert_eq!(message.text(), "plain words");
}

#[test]
fn an_m_send_conf_reads_its_status_and_message_id() {
    let bytes = cat(&[
        &[0x8C, 0x81, 0x98],
        &t("T5"),
        &[0x8D, 0x92, 0x92, 0x80, 0x8B],
        &t("0042ab"),
    ]);
    assert_eq!(
        decode(&bytes).unwrap(),
        Pdu::SendConf(SendConf {
            transaction_id: "T5".to_string(),
            response_status: STATUS_OK,
            response_text: None,
            message_id: Some("0042ab".to_string()),
        })
    );
    let refused = cat(&[
        &[0x8C, 0x81, 0x98],
        &t("T5"),
        &[0x8D, 0x92, 0x92, 0xE3, 0x93],
        &t("No such user"),
    ]);
    let Pdu::SendConf(conf) = decode(&refused).unwrap() else {
        panic!("not a send-conf");
    };
    assert!(!conf.ok());
    assert_eq!(conf.response_text.as_deref(), Some("No such user"));
}

#[test]
fn an_m_delivery_ind_and_an_m_read_orig_ind_name_their_message() {
    let delivered = cat(&[
        &[0x8C, 0x86, 0x8D, 0x92, 0x8B],
        &t("0042ab"),
        &[0x97],
        &t("+15557654321/TYPE=PLMN"),
        &[0x85, 0x04, 0x65, 0x5F, 0x2B, 0x10, 0x95, 0x81],
    ]);
    assert_eq!(
        decode(&delivered).unwrap(),
        Pdu::DeliveryInd(DeliveryInd {
            message_id: "0042ab".to_string(),
            to: vec!["+15557654321".to_string()],
            date: Some(0x655F_2B10),
            status: STATUS_RETRIEVED,
        })
    );
    let read = cat(&[
        &[0x8C, 0x88, 0x8D, 0x92, 0x8B],
        &t("0042ab"),
        &[0x97],
        &t("+15551234567/TYPE=PLMN"),
        &[0x89, 0x18, 0x80],
        &t("+15557654321/TYPE=PLMN"),
        &[0x9B, 0x80],
    ]);
    let Pdu::ReadOrigInd(read) = decode(&read).unwrap() else {
        panic!("not a read-orig-ind");
    };
    assert_eq!(read.message_id, "0042ab");
    assert_eq!(read.from.as_deref(), Some("+15557654321"));
    assert_eq!(read.read_status, READ_STATUS_READ);
    // without the message id there is nothing to match
    assert_eq!(
        decode(&[0x8C, 0x86, 0x8D, 0x92, 0x95, 0x81]),
        Err(PduError::Missing("Message-ID"))
    );
}

#[test]
fn an_m_send_req_of_a_text_reads_back() {
    let bytes = encode_send_req(&Outgoing {
        transaction_id: "sim-17".to_string(),
        to: vec!["+15557654321".to_string()],
        date: Some(1_700_000_000),
        delivery_report: true,
        expiry_seconds: Some(604_800),
        text: Some("On my way".to_string()),
        ..Outgoing::default()
    })
    .unwrap();
    // the type, the transaction and the version first, in that order
    assert_eq!(&bytes[..2], &[0x8C, 0x80]);
    assert_eq!(bytes[2], 0x98);
    assert_eq!(&bytes[3..10], b"sim-17\0");
    assert_eq!(&bytes[10..12], &[0x8D, 0x92]);
    let Pdu::SendReq(message) = decode(&bytes).unwrap() else {
        panic!("not a send-req");
    };
    assert_eq!(message.headers.transaction_id.as_deref(), Some("sim-17"));
    assert_eq!(message.headers.to, ["+15557654321"]);
    assert_eq!(message.headers.from, None);
    assert_eq!(message.headers.date, Some(1_700_000_000));
    assert_eq!(message.headers.delivery_report, Some(true));
    assert_eq!(message.headers.expiry, Some(Expiry::In(604_800)));
    assert_eq!(message.content_type.start.as_deref(), Some("<smil>"));
    assert_eq!(message.content_type.type_param.as_deref(), Some("application/smil"));
    assert_eq!(message.parts[0].content_type.media, "application/smil");
    assert_eq!(message.parts[0].content_id.as_deref(), Some("smil"));
    assert_eq!(message.text(), "On my way");
    assert!(message.files().is_empty());
    let smil = String::from_utf8(message.parts[0].data.clone()).unwrap();
    assert!(smil.contains("<text src=\"text_0.txt\" region=\"Text\"/>"), "{smil}");
}

#[test]
fn an_m_send_req_of_a_picture_to_a_group_lays_out_its_smil_and_reads_back() {
    let jpeg = vec![0xFF, 0xD8, 0x01, 0x02, 0xFF, 0xD9];
    let bytes = encode_send_req(&Outgoing {
        transaction_id: "sim-18".to_string(),
        to: vec![
            "+15557654321".to_string(),
            "+15550001111".to_string(),
            "pat@example.org".to_string(),
        ],
        subject: Some("Fotos \u{1F4F7}".to_string()),
        text: Some("Look \u{e9}".to_string()),
        attachments: vec![
            Attachment {
                content_type: "image/jpeg".to_string(),
                name: "IMG 0001.jpg".to_string(),
                data: jpeg.clone(),
            },
            Attachment {
                content_type: "video/mp4".to_string(),
                name: String::new(),
                data: vec![0, 0, 0, 0x18],
            },
        ],
        ..Outgoing::default()
    })
    .unwrap();
    let Pdu::SendReq(message) = decode(&bytes).unwrap() else {
        panic!("not a send-req");
    };
    assert_eq!(message.headers.to, ["+15557654321", "+15550001111", "pat@example.org"]);
    assert_eq!(message.headers.subject.as_deref(), Some("Fotos \u{1F4F7}"));
    assert_eq!(message.text(), "Look \u{e9}");
    let files = message.files();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].content_type.media, "image/jpeg");
    assert_eq!(files[0].name(), Some("IMG0001.jpg"));
    assert_eq!(files[0].data, jpeg);
    assert_eq!(files[1].name(), Some("part_1.mp4"));
    let smil = String::from_utf8(message.parts[0].data.clone()).unwrap();
    let text_at = smil.find("<text src=\"text_0.txt\"").unwrap();
    let image_at = smil.find("<img src=\"IMG0001.jpg\" region=\"Image\"/>").unwrap();
    let video_at = smil.find("<video src=\"part_1.mp4\"").unwrap();
    assert!(text_at < image_at && image_at < video_at, "{smil}");
}

#[test]
fn an_m_send_req_needs_someone_and_something_and_fits_the_limit() {
    let mut outgoing = Outgoing {
        transaction_id: "sim-19".to_string(),
        text: Some("x".to_string()),
        ..Outgoing::default()
    };
    assert_eq!(encode_send_req(&outgoing), Err(PduError::Missing("To")));
    outgoing.to = vec!["+15557654321".to_string()];
    outgoing.text = None;
    assert_eq!(encode_send_req(&outgoing), Err(PduError::Missing("a text or a file")));
    outgoing.attachments = vec![Attachment {
        content_type: "image/jpeg".to_string(),
        name: "big.jpg".to_string(),
        data: vec![0; MAX_PDU],
    }];
    assert_eq!(encode_send_req(&outgoing), Err(PduError::TooLarge));
}

#[test]
fn an_m_notifyresp_ind_and_an_m_acknowledge_ind_are_the_specs_bytes() {
    assert_eq!(
        encode_notifyresp_ind("T7d2a", STATUS_RETRIEVED, true),
        cat(&[&[0x8C, 0x83, 0x98], &t("T7d2a"), &[0x8D, 0x92, 0x95, 0x81, 0x91, 0x80]])
    );
    assert_eq!(
        encode_acknowledge_ind("T7d2a", false),
        cat(&[&[0x8C, 0x85, 0x98], &t("T7d2a"), &[0x8D, 0x92, 0x91, 0x81]])
    );
    // each reads back as its own type
    assert_eq!(
        decode(&encode_notifyresp_ind("T", STATUS_DEFERRED, false)),
        Ok(Pdu::Other(M_NOTIFYRESP_IND))
    );
}

#[test]
fn every_truncation_of_every_pdu_is_an_answer_never_a_panic() {
    let full = [
        notification(),
        retrieve_related(),
        retrieve_mixed(),
        encode_send_req(&Outgoing {
            transaction_id: "sim-20".to_string(),
            to: vec!["+15557654321".to_string(), "+15550001111".to_string()],
            text: Some("hello".to_string()),
            attachments: vec![Attachment {
                content_type: "image/png".to_string(),
                name: "a.png".to_string(),
                data: vec![1, 2, 3],
            }],
            ..Outgoing::default()
        })
        .unwrap(),
    ];
    for bytes in &full {
        assert!(decode(bytes).is_ok());
        for end in 0..bytes.len() {
            let _ = decode(&bytes[..end]);
        }
        // and each octet changed
        for at in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 0xFF;
            let _ = decode(&changed);
            changed[at] = 0x1F;
            let _ = decode(&changed);
        }
    }
    // a truncated multipart body is an error, not a message with what was read
    let related = retrieve_related();
    assert_eq!(decode(&related[..related.len() - 3]), Err(PduError::Truncated));
}

#[test]
fn a_bad_uintvar_an_oversized_pdu_and_a_part_past_the_end_are_errors() {
    let head = cat(&[&[0x8C, 0x84, 0x98], &t("T"), &[0x8D, 0x92, 0x84, 0xA3]]);
    // six octets of a uintvar
    let bad = cat(&[&head, &[0x81, 0x81, 0x81, 0x81, 0x81, 0x01]]);
    assert_eq!(decode(&bad), Err(PduError::BadUintvar));
    // a part whose data is longer than the PDU
    let past = cat(&[&head, &uv(1), &uv(1), &uv(1_000_000), &[0x83], b"short"]);
    assert_eq!(decode(&past), Err(PduError::Truncated));
    // headers longer than what is left
    let headers_past = cat(&[&head, &uv(1), &uv(400), &uv(1), &[0x83]]);
    assert_eq!(decode(&headers_past), Err(PduError::Truncated));
    let mut huge = head.clone();
    huge.resize(MAX_PDU + 1, 0);
    assert_eq!(decode(&huge), Err(PduError::TooLarge));
    let mut reader = Reader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0x7F]);
    assert_eq!(reader.uintvar(), Err(PduError::BadUintvar));
}

#[test]
fn one_level_of_nesting_is_read_and_a_deeper_one_is_an_error() {
    let text = entry(&[0x83], &[], b"inner words");
    let inner = cat(&[&uv(1), &text]);
    let alternative = entry(&[0xA6], &[], &inner);
    let one_level = cat(&[
        &[0x8C, 0x84, 0x98],
        &t("T"),
        &[0x8D, 0x92, 0x84, 0xA3],
        &uv(1),
        &alternative,
    ]);
    let Pdu::RetrieveConf(message) = decode(&one_level).unwrap() else {
        panic!("not a retrieve-conf");
    };
    assert_eq!(message.text(), "inner words");
    let deeper = entry(&[0xA3], &[], &cat(&[&uv(1), &alternative]));
    let two_levels = cat(&[&[0x8C, 0x84, 0x98], &t("T"), &[0x8D, 0x92, 0x84, 0xA3], &uv(1), &deeper]);
    assert_eq!(decode(&two_levels), Err(PduError::TooDeep));
}

#[test]
fn at_most_twenty_parts_are_kept() {
    let mut body = uv(25);
    for at in 0..25 {
        body.extend(entry(&[0x9E], &[], &[at]));
    }
    let bytes = cat(&[&[0x8C, 0x84, 0x98], &t("T"), &[0x8D, 0x92, 0x84, 0xA3], &body]);
    let Pdu::RetrieveConf(message) = decode(&bytes).unwrap() else {
        panic!("not a retrieve-conf");
    };
    assert_eq!(message.parts.len(), MAX_PARTS);
    assert_eq!(message.parts[19].data, [19]);
}

#[test]
fn a_header_that_does_not_parse_is_left_with_the_headers_after_it_read() {
    // a From whose token is not one, then a Subject
    let bytes = cat(&[
        &[0x8C, 0x82, 0x98],
        &t("T9"),
        &[0x89, 0x02, 0x99, 0x00, 0x96],
        &t("still read"),
        &[0x83],
        &t("http://m/x"),
    ]);
    let Pdu::Notification(notified) = decode(&bytes).unwrap() else {
        panic!("not a notification");
    };
    assert_eq!(notified.from, None);
    assert_eq!(notified.subject.as_deref(), Some("still read"));
}

#[test]
fn the_wsp_values_round_trip() {
    for value in [0, 1, 127, 128, 16_383, 16_384, 2_097_151, u32::MAX] {
        let mut out = Vec::new();
        wsp::put_uintvar(&mut out, value);
        assert!(out.len() <= 5);
        assert_eq!(Reader::new(&out).uintvar(), Ok(u64::from(value)));
    }
    for value in [0, 1, 255, 256, 1_700_000_000, u64::MAX] {
        let mut out = Vec::new();
        wsp::put_long(&mut out, value);
        assert_eq!(Reader::new(&out).long_integer(), Ok(value));
    }
    for text in ["plain", "na\u{ef}ve caf\u{e9}", "\u{1F600}"] {
        let mut out = Vec::new();
        wsp::put_encoded_string(&mut out, text);
        assert_eq!(Reader::new(&out).encoded_string().unwrap(), text);
    }
    // an encoded string in UTF-16, and one in a charset the codec does not know (read as Latin-1)
    let mut utf16 = vec![0x02, 0x03, 0xF7];
    for unit in "\u{3b1}\u{3b2}".encode_utf16() {
        utf16.extend(unit.to_be_bytes());
    }
    let mut value = vec![utf16.len() as u8];
    value.extend(&utf16);
    assert_eq!(Reader::new(&value).encoded_string().unwrap(), "\u{3b1}\u{3b2}");
    let shift_jis = [0x04, 0x02, 0x00, 0x11, b'A', 0];
    let _ = Reader::new(&shift_jis).encoded_string();
    let latin = [0x03, 0x84, 0xE9, 0x00];
    assert_eq!(Reader::new(&latin).encoded_string().unwrap(), "\u{e9}");
    // a value length of 31 and a uintvar
    let mut long = vec![31];
    long.extend(uv(40));
    long.extend([b'a'; 40]);
    let mut reader = Reader::new(&long);
    assert_eq!(reader.value_length(), Ok(40));
}
