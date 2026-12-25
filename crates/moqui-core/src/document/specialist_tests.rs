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

//! Restricted SQLite previews, EDI separators and media coverage (plans/archive/Document-Reading.md).

use super::*;
use crate::screen::{PdfPage, PdfPreview};

fn read_parts(name: &str, bytes: &[u8], request: Json) -> Result<ResultPage> {
    let mut doc = decode(name, "", bytes, &request, Arc::new(|| false))?;
    page::finish(&mut doc, &request, &blob_id(bytes))
}

#[test]
fn edi_uses_the_envelope_separators_and_respects_escapes() {
    // A fixed-width ISA with an unusual terminator. A tilde inside the item is text.
    let isa = format!("ISA*{}:!GS*Item~A!GE*1!", " ".repeat(100));
    let result = read_parts("notice.x12", isa.as_bytes(), json!({"range":{"segments":[2,2]}})).unwrap();
    assert_eq!(result.result["parts"][0]["text"], "GS*Item~A");
    let result = read_parts(
        "order.itrade",
        b"PO*1~IT*blue?~green~END~",
        json!({"op":"search","query":"green"}),
    )
    .unwrap();
    assert_eq!(result.result["parts"][0]["at"]["segments"], json!([2, 2]));
    assert_eq!(result.result["parts"][0]["text"], "IT*blue?~green");
    assert_eq!(read_parts("a.x12", b"ISA*", json!({})).unwrap_err(), "malformed");
}

#[cfg(feature = "sqlite")]
#[test]
fn sqlite_restricts_rows_to_an_enumerated_table_and_omits_blobs() {
    let ctx = crate::context::ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let path = ctx
        .factory()
        .runtime_dir()
        .join(format!("sample-document-{}.sqlite", std::process::id()));
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE prices (item TEXT, photo BLOB, upper TEXT GENERATED ALWAYS AS (upper(item)) VIRTUAL,
                          size INTEGER GENERATED ALWAYS AS (length(item)) STORED);
                      INSERT INTO prices VALUES ('first',NULL),('second',X'0001');
                      CREATE TABLE scans (page INTEGER, picture BLOB, words TEXT);
                      INSERT INTO scans VALUES (1, zeroblob(3000000), 'short'), (2, NULL, printf('%.*c', 3000000, 'w'));
                      CREATE VIEW summary AS SELECT item FROM prices;
                      CREATE VIEW pragma_table_list AS SELECT 'main' AS schema, 'summary' AS name, 'table' AS type;",
    )
    .unwrap();
    drop(db);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let result = read_parts("price.sqlite", &bytes, json!({"op":"info"})).unwrap();
    assert_eq!(result.result["outline"], json!([{"table":"prices"},{"table":"scans"}]));
    let result = read_parts("price.sqlite", &bytes, json!({"range":{"table":"prices","rows":[2,2]}})).unwrap();
    assert_eq!(
        result.result["parts"][0]["rows"],
        json!([{"item":"second","photo":"[blob omitted]","size":6}])
    );
    assert!(
        result.result["warnings"].to_string().contains("left out: upper"),
        "{:?}",
        result.result
    );
    // a value too long to show leaves the rest of its row
    let result = read_parts("price.sqlite", &bytes, json!({"range":{"table":"scans","rows":[1,2]}})).unwrap();
    let rows: Vec<_> = result.result["parts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|part| part["rows"].as_array().unwrap().clone())
        .collect();
    assert_eq!(
        json!(rows),
        json!([{"page":1,"picture":"[blob omitted]","words":"short"},{"page":2,"picture":null,"words":"[blob omitted]"}])
    );
    for table in ["summary", "unknown", "sqlite_schema"] {
        assert_eq!(
            read_parts("price.sqlite", &bytes, json!({"range":{"table":table}})).unwrap_err(),
            "invalidRange"
        );
    }
}

#[cfg(not(feature = "sqlite"))]
#[test]
fn sqlite_never_falls_back_to_text_without_a_decoder() {
    assert_eq!(
        read_parts("test.sqlite", b"SQLite format 3\0", json!({})).unwrap_err(),
        "featureOff"
    );
}

#[test]
fn a_scan_makes_a_pdf_search_partial_and_explicit_images_keep_page_numbers() {
    let preview = || PdfPreview {
        pages: 2,
        list: vec![
            PdfPage {
                number: 1,
                text: "Price schedule".into(),
                ..PdfPage::default()
            },
            PdfPage {
                number: 2,
                scan: true,
                ..PdfPage::default()
            },
        ],
        ..PdfPreview::default()
    };
    let mut doc = Document {
        query: Some("missing".into()),
        ..Document::default()
    };
    readers::pdf_pages(&mut doc, preview(), 2).unwrap();
    let result = page::finish(&mut doc, &json!({}), "version").unwrap();
    assert_eq!(result.result["coverage"]["complete"], false);
    assert_eq!(result.result["parts"], json!([]));
    let mut pages = preview();
    pages.list[0].png = vec![1];
    pages.list[1].png = vec![2];
    let mut doc = Document {
        vision: true,
        view: "image".into(),
        ..Document::default()
    };
    readers::pdf_pages(&mut doc, pages, 2).unwrap();
    let result = page::finish(&mut doc, &json!({}), "version").unwrap();
    assert_eq!(result.result["parts"][1]["at"]["pages"], json!([2, 2]));
    assert_eq!(result.result["parts"][1]["image"], 2);
    assert_eq!(result.images[1].1, vec![2]);
    assert!(!result.result.to_string().contains("Price schedule"));
}

#[cfg(feature = "image")]
#[test]
fn image_metadata_and_search_never_need_model_vision() {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(6, 4)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    let bytes = out.into_inner();
    let result = read_parts("scan.png", &bytes, json!({"op":"info","vision":false})).unwrap();
    assert_eq!(result.result["outline"][0]["size"], json!([6, 4]));
    assert!(result.images.is_empty());
    assert_eq!(
        read_parts("scan.png", &bytes, json!({"vision":false})).unwrap_err(),
        "needsVision"
    );
    assert_eq!(
        read_parts("scan.png", b"not an image", json!({"op":"info"})).unwrap_err(),
        "malformed"
    );
    let result = read_parts("scan.png", &bytes, json!({"op":"search","query":"text"})).unwrap();
    assert_eq!(result.result["coverage"]["complete"], false);
    assert!(result.images.is_empty());
    let result = read_parts("scan.png", &bytes, json!({})).unwrap();
    assert_eq!(result.images.len(), 1);
    assert_eq!(result.result["parts"][0]["image"], 1);
}
