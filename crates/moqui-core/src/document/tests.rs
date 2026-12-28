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

fn ask(name: &str, data: &[u8], request: Json) -> Result<Json> {
    let mut doc = decode(name, "", data, &request, Arc::new(|| false))?;
    page::finish(&mut doc, &request, &blob_id(data)).map(|r| r.result)
}

#[test]
fn cursor_scopes_a_long_line_to_snapshot_and_request() {
    let data = "é☃".repeat(1200);
    let request = json!({"scope":"u/c1","maxChars":800});
    let mut next = request.clone();
    let mut content = String::new();
    for _ in 0..20 {
        let page = ask("a.txt", data.as_bytes(), next.clone()).unwrap();
        assert!(page.to_string().chars().count() <= 800);
        content.push_str(page["parts"][0]["text"].as_str().unwrap());
        if page["nextCursor"].is_null() {
            break;
        }
        next["cursor"] = page["nextCursor"].clone();
        let mut changed = next.clone();
        changed["scope"] = json!("u/c2");
        assert_eq!(ask("a.txt", data.as_bytes(), changed), Err("invalidCursor"));
        assert_eq!(ask("a.txt", b"changed", next.clone()), Err("invalidCursor"));
    }
    assert_eq!(content, data);
    let result = ask(
        "a.md",
        "ÜBER\nExample".as_bytes(),
        json!({"op":"search","query":"über"}),
    )
    .unwrap();
    assert_eq!(result["parts"][0]["at"]["lines"], json!([1, 1]));
    assert_eq!(result["coverage"]["complete"], true);
}

#[test]
fn row_boundaries_and_visible_text() {
    let data = b"label,amount\n\"a,b\nc\",42\n";
    let result = ask("a.csv", data, json!({"range":{"rows":[2,2]}})).unwrap();
    assert_eq!(result["parts"][0]["rows"], json!([["a,b\nc", "42"]]));
    let result = ask("a.html", b"<p>visible</p><script>secret</script>", json!({})).unwrap();
    assert!(result.to_string().contains("visible"));
    assert!(!result.to_string().contains("secret"));
    assert_eq!(
        ask("a.txt", data, json!({"range":{"rows":[2,2],"pages":[1,1]}})),
        Err("invalidRange")
    );
    assert_eq!(ask("a.txt", b"\0binary", json!({})), Err("unsupportedFormat"));
    assert_eq!(
        ask("notes.txt", data, json!({"range":{"cells":"A1"}})),
        Err("invalidRange")
    );
    assert_eq!(ask("old.xls", b"OLE", json!({})), Err("unsupportedFormat"));
    // below the places for readers, which the tests beside this one take
    let stopped = decode("x", "", b"", &json!({}), Arc::new(|| true));
    assert_eq!(stopped.err(), Some("canceled"));
}

/// Every name a person may edit as text is read as text, but for those with a reader of their own.
#[test]
fn every_editable_text_name_is_read() {
    for ext in moqui_lib::resource::TEXT_EXTENSIONS {
        let own = matches!(*ext, "ics" | "vcf" | "edi" | "x12" | "edifact" | "itrade");
        if !own {
            let result = ask(&format!("a.{ext}"), b"<p>visible</p>", json!({}));
            assert!(result.unwrap().to_string().contains("visible"), "{ext}");
        }
        assert!(ask(&format!("a.{ext}"), b"\0binary", json!({})).is_err(), "{ext}");
    }
    assert_eq!(ask("a.unknown", b"visible", json!({})), Err("unsupportedFormat"));
}

#[test]
fn times_and_edi_segments() {
    let transcript = b"00:00:00 Anna: One\n00:00:04 Tim: Two\n";
    let part = ask("transcript.md", transcript, json!({"range":{"timeMs":[0,4000]}})).unwrap();
    assert_eq!(part["parts"].as_array().unwrap().len(), 1);
    assert_eq!(part["parts"][0]["at"]["timeMs"], json!([0, 4000]));
    let result = ask(
        "shipment.edifact",
        b"UNB+a'UNH+b'UNT+c'",
        json!({"op":"search","query":"UNH"}),
    )
    .unwrap();
    assert_eq!(result["parts"][0]["at"]["segments"], json!([2, 2]));
}

#[cfg(feature = "xlsx")]
#[test]
fn sparse_ranges_use_absolute_coordinates_and_search_other_sheets() {
    let mut book = rust_xlsxwriter::Workbook::new();
    book.add_worksheet().write_string(2, 5, "first").unwrap();
    let sheet = book.add_worksheet();
    sheet.set_name("Prices").unwrap();
    sheet.write_string(41, 26, "A17").unwrap();
    sheet.write_number(41, 28, 11.5).unwrap();
    book.add_worksheet()
        .set_hidden(true)
        .write_string(0, 0, "secret")
        .unwrap();
    let data = book.save_to_buffer().unwrap();
    assert!(!crate::service::spreadsheet::sheet_text(&data, 1000)
        .unwrap()
        .contains("secret"));
    let hidden = ask("prices.xlsx", &data, json!({"op":"search","query":"secret"})).unwrap();
    assert_eq!(hidden["parts"], json!([]));
    assert_eq!(hidden["coverage"]["complete"], false);
    let hits = ask("prices.xlsx", &data, json!({"op":"search","query":"A17"})).unwrap();
    assert_eq!(hits["parts"][0]["at"]["sheetIndex"], 2);
    assert_eq!(hits["parts"][0]["at"]["cells"], "AA42:AC42");
    let selected = ask(
        "prices.xlsx",
        &data,
        json!({"range":{"sheet":"Prices","cells":"Z42:AC42"}}),
    )
    .unwrap();
    assert_eq!(selected["parts"][0]["rows"], json!([["", "A17", "", "11.5"]]));
    assert_eq!(
        ask("prices.xlsx", &data, json!({"range":{"cells":"A0"}})),
        Err("invalidRange")
    );
}

// An expanding package near the text inspection limit. Exercise real decompression and measure
// the payload of the reader before the provider-specific untrusted text wrapper.
#[test]
fn compressed_member_keeps_a_bounded_page() {
    use std::io::{Cursor, Write};
    for n in [1024, MAX_CHARS + 1] {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            "entry.txt",
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(&vec![b'a'; n]).unwrap();
        let data = zip.finish().unwrap().into_inner();
        let request = json!({"range":{"member":"m1"},"ref":"D7"});
        let start = Instant::now();
        let mut doc = decode("files.zip", "application/zip", &data, &request, Arc::new(|| false)).unwrap();
        let result = page::finish(&mut doc, &request, &blob_id(&data)).unwrap().result;
        let size = result.to_string().len();
        eprintln!(
            "zip={} expanded={} payload={} elapsed={:?}",
            data.len(),
            doc.expanded,
            size,
            start.elapsed()
        );
        assert_eq!(doc.expanded, n);
        assert_eq!(result["parts"][0]["at"]["member"], "m1");
        assert_eq!(result["coverage"]["complete"], n <= MAX_CHARS);
        assert!(size <= 12000);
    }
}

#[test]
fn a_selector_cannot_bypass_the_format_or_the_text_budget() {
    let data = b"00:00:01 <script>never return</script>";
    assert_eq!(ask("a.html", data, json!({"view":"transcript"})), Err("invalidView"));
    assert_eq!(
        ask("a.html", data, json!({"range":{"timeMs":[0,5000]}})),
        Err("invalidRange")
    );
    assert_eq!(
        ask("a.txt", data, json!({"childRange":{"lines":[1,1]}})),
        Err("invalidRange")
    );
    let text = format!("{}\nnot inspected", "x".repeat(MAX_CHARS));
    let page = ask("a.txt", text.as_bytes(), json!({"range":{"lines":[2,2]}})).unwrap();
    assert_eq!(page["parts"], json!([]));
    assert_eq!(page["coverage"]["complete"], false);
}
