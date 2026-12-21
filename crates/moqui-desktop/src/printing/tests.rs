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

use super::*;
use serde_json::json;
use std::cell::Cell;

const LABEL: &str = "/apps/marble/Shipment/ShipmentDetail/printFile?shipmentId=A&shipmentPackageLabelId=123";
const PDF: &[u8] = b"%PDF-1.5\n%%EOF";
const ZPL: &[u8] = b"^XA^PW800^FO50,80^A0N,36,36^FDShipment^FS^XZ";

fn label() -> Value {
    json!({"itemId":"shipment-label-123","role":"label","format":"auto","url":LABEL,"automatic":true})
}

#[derive(Default)]
struct Fake(Cell<u8>);

impl Spooler for Fake {
    fn installed(&self) -> Result<Vec<String>, String> {
        Ok(vec!["Documents".into(), "Zebra".into()])
    }
    fn submit(&self, queue: &str, role: &str, format: &Format, copies: u8, _: &[u8]) -> Receipt {
        assert_eq!(queue, if role == "main" { "Documents" } else { "Zebra" });
        assert_eq!(copies, 1);
        self.0.set(self.0.get() + 1);
        Ok(Some(format!("{}-{}", format.name(), self.0.get())))
    }
}

#[test]
fn only_authorized_document_references() {
    let mut job = label();
    for path in [
        "file:///tmp/a",
        "https://example.com",
        "//example.com",
        "/apps/other",
        "/apps/../apps/marble/Shipment/ShipmentDetail/printFile",
    ] {
        job["url"] = json!(format!("{path}?shipmentId=A&shipmentPackageLabelId=123"));
        assert!(Request::parse(&job).is_err());
    }
    for suffix in [
        "&shipmentId=A",
        "&other=x",
        "&invoice=true",
        "%0A",
        "%2F",
        "#",
        "&url=http://example.com",
    ] {
        job["url"] = json!(format!("{LABEL}{suffix}"));
        assert!(Request::parse(&job).is_err());
    }
    for (key, value) in [
        ("role", json!("main")),
        ("format", json!("raw")),
        ("copies", json!(2)),
        ("itemId", json!("another")),
    ] {
        let mut bad = label();
        bad[key] = value;
        assert!(Request::parse(&bad).is_err());
    }
}

#[test]
fn compatible_queues_and_page_order() {
    let prefs = json!({"label":"Zebra","main":"Documents","automatic":true,"zpl":true});
    let mut job = label();
    let fake = Fake::default();
    let print = |job: &Value, data: &[u8]| {
        let request = Request::parse(job)?;
        submit(&fake, &prefs, &request, data, || Ok(()))
    };
    assert_eq!(print(&job, ZPL), Ok(Some("zpl-1".into())));
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x03\x2c\0\0\x04\xc2";
    assert_eq!(print(&job, png), Err(MISSING_SIZE.into()));
    job["widthMm"] = json!(101.6);
    job["heightMm"] = json!(152.4);
    assert_eq!(print(&job, png), Ok(Some("png-2".into())));
    job["heightMm"] = json!(101.6);
    assert!(print(&job, png).is_err());
    let invoice = json!({"itemId":"shipment-invoice-123","role":"main","format":"pdf","url":format!("{LABEL}&invoice=true"),"automatic":true});
    assert_eq!(print(&invoice, PDF), Ok(Some("pdf-3".into())));
    for kind in ["Pick", "Pack", "ByPackage", "Insert"] {
        let document = json!({"itemId":kind,"role":"main","format":"pdf",
            "url":format!("/fop/apps/marble/Shipment/Shipment{kind}?shipmentId=A")});
        assert!(print(&document, PDF).is_ok());
    }
    assert_eq!(fake.0.get(), 7);
}

#[test]
fn invalid_jobs_never_reach_any_queue() -> Result<(), String> {
    let request = Request::parse(&label())?;
    let mut prefs = json!({"label":"Zebra","automatic":true,"zpl":true});
    let fake = Fake::default();
    for bad in [
        b"<html>login".as_slice(),
        b"^XA^FDtest^FS^XZ^XA^FD2^FS^XZ",
        b"^XA^FDtest^FS^PQ100^XZ",
        b"^XA^FDtest^FS~JA^XZ",
        b"^XA^FDtest^FS^JUS^XZ",
    ] {
        assert!(submit(&fake, &prefs, &request, bad, || Ok(())).is_err());
    }
    assert!(submit(&fake, &prefs, &request, PDF, || Err("account changed".into())).is_err());
    prefs["zpl"] = json!(false);
    assert!(submit(&fake, &prefs, &request, ZPL, || Ok(())).is_err());
    prefs["label"] = json!("Removed");
    assert!(submit(&fake, &prefs, &request, PDF, || Ok(())).is_err());
    prefs["label"] = json!("Zebra");
    prefs["automatic"] = json!(false);
    assert!(submit(&fake, &prefs, &request, PDF, || Ok(())).is_err());
    assert_eq!(fake.0.get(), 0);
    Ok(())
}
