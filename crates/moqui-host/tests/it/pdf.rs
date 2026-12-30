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

//! The Chromium PDF engine on its own: no database and no server. The browser is the one PDF finds
//! (`screen-facade/pdf@chromium-path`, else `runtime/chromium`, else an installed Chromium, Google Chrome or Microsoft Edge); with
//! none the test logs that and passes.
#![cfg(feature = "pdf")]

use std::io::Read;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use moqui_core::screen::PdfEngine;
use moqui_host::pdf::ChromiumPdf;

fn browser() -> Option<PathBuf> {
    moqui_host::chromium::find_chromium(
        &crate::common::repo_runtime(),
        &moqui_host::chromium::configured_chromium(),
    )
    .ok()
}

#[test]
fn an_html_print_document_becomes_pdf_and_reaches_no_network() {
    let Some(binary) = browser() else {
        eprintln!("no Chromium binary; skipped the PDF engine test");
        return;
    };
    // A listener the document points at. It must see no connection.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&hits);
    let watcher = std::thread::spawn(move || {
        for _ in 0..200 {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 512];
                let _ = stream.read(&mut buffer);
                counted.fetch_add(1, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });

    let temp = std::env::temp_dir().join(format!("moqui-pdf-test-{}", std::process::id()));
    let engine = ChromiumPdf::new(binary, temp.clone());
    let html = format!(
        "<!DOCTYPE html><html><head><style>@page {{ size: 8.5in 11in; margin: 0.5in }}</style>\
         <link rel=\"stylesheet\" href=\"http://127.0.0.1:{port}/style.css\"></head>\
         <body><h1>Invoice 100</h1><img src=\"http://127.0.0.1:{port}/logo.png\">\
         <script>fetch('http://127.0.0.1:{port}/fetch').catch(() => {{}})</script>\
         <script>try {{ new WebSocket('ws://127.0.0.1:{port}/socket') }} catch (err) {{}}</script>\
         <script>try {{ new WebSocket('ws://localhost:{port}/socket') }} catch (err) {{}}</script>\
         <table><thead><tr><th>Item</th></tr></thead><tbody><tr><td>Widget</td></tr></tbody></table></body></html>"
    );
    let first = engine.render(&html).expect("PDF bytes");
    assert!(first.starts_with(b"%PDF-"), "{:?}", &first[..first.len().min(16)]);
    // The same browser serves the next document.
    let second = engine.render("<p>second</p>").expect("second PDF");
    assert!(second.starts_with(b"%PDF-"));
    // Concurrent renders share the browser.
    let engine = Arc::new(engine);
    let threads: Vec<_> = (0..3)
        .map(|n| {
            let engine = Arc::clone(&engine);
            std::thread::spawn(move || engine.render(&format!("<p>page {n}</p>")))
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap().unwrap().starts_with(b"%PDF-"));
    }
    engine.shutdown();
    // After a shutdown (as after the browser exits) the next render starts it again.
    assert!(engine.render("<p>again</p>").unwrap().starts_with(b"%PDF-"));
    engine.shutdown();

    watcher.join().unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 0, "the document reached the network");
    let _ = std::fs::remove_dir_all(&temp);
}

/// The vendored pdf.js, as `PdfRenderer::preview` reads it through the resource facade.
fn pdf_library() -> moqui_core::screen::PdfLibrary {
    let libs = crate::common::repo_runtime().join("components/base/webroot/screen/webroot/libs/pdfjs");
    moqui_core::screen::PdfLibrary {
        main: std::fs::read_to_string(libs.join("pdf.min.mjs")).expect("pdf.min.mjs; run ./moq build-js"),
        worker: std::fs::read_to_string(libs.join("pdf.worker.min.mjs"))
            .expect("pdf.worker.min.mjs; run ./moq build-js"),
        openjpeg: std::fs::read(libs.join("openjpeg.wasm")).expect("openjpeg.wasm; run ./moq build-js"),
        jbig2: std::fs::read(libs.join("jbig2.wasm")).expect("jbig2.wasm; run ./moq build-js"),
    }
}

#[test]
fn a_pdf_previews_as_a_png_with_its_text_and_page_count() {
    let Some(binary) = browser() else {
        eprintln!("no Chromium binary; skipped the PDF preview test");
        return;
    };
    let temp = std::env::temp_dir().join(format!("moqui-pdf-preview-test-{}", std::process::id()));
    let engine = ChromiumPdf::new(binary, temp.clone());
    let pdf = engine
        .render(
            "<!DOCTYPE html><html lang=\"en\"><head><title>Invoice 100</title><style>@page { size: 8.5in 11in; margin: 0.5in }</style></head>\
             <body><h1>Preview Invoice 100</h1><p>Widget, two each</p></body></html>",
        )
        .expect("PDF bytes");
    let library = pdf_library();
    let request = moqui_core::screen::PdfPreviewRequest {
        pdf: &pdf,
        library: &library,
        image: true,
        max_size: 400,
        text_pages: 5,
        max_chars: 10_000,
        range: None,
        stop: None,
    };
    // The modules are imported from data: URLs while every request of the page is failed.
    let preview = engine.preview(&request).expect("a preview");
    assert_eq!(preview.title, "Invoice 100");
    assert!(
        preview.png.starts_with(b"\x89PNG\r\n\x1a\n"),
        "{:?}",
        &preview.png[..preview.png.len().min(8)]
    );
    assert_eq!(preview.pages, 1);
    // A letter page is taller than wide, so the height fits the box.
    assert_eq!(preview.height, 400, "{}x{}", preview.width, preview.height);
    assert!(
        preview.width > 250 && preview.width < 400,
        "{}x{}",
        preview.width,
        preview.height
    );
    assert!(preview.text.contains("Preview Invoice 100"), "{:?}", preview.text);
    assert!(preview.text.contains("Widget, two each"), "{:?}", preview.text);

    // Text only, capped.
    let text_only = engine
        .preview(&moqui_core::screen::PdfPreviewRequest {
            image: false,
            max_chars: 7,
            ..request
        })
        .expect("text");
    assert!(text_only.png.is_empty());
    assert_eq!(text_only.text, "Preview");

    // Page by page: the second, with no text, is drawn; with a page of text only when every page is asked for.
    let pages = engine
        .render(
            "<!DOCTYPE html><html><body><p>The first page has this line of text.</p>\
             <div style='break-before: page; width: 200px; height: 200px; background: #c00'></div>\
             <div style='break-before: page; width: 200px; height: 200px; background: #00c'></div></body></html>",
        )
        .expect("PDF bytes");
    let read = |draw_all: bool, from: u32, images: u32| {
        let range = moqui_core::screen::PdfPageRange {
            from,
            to: 9,
            images,
            draw_all,
        };
        let read = engine.preview(&moqui_core::screen::PdfPreviewRequest {
            pdf: &pages,
            range: Some(range),
            ..request
        });
        let read = read.expect("pages");
        assert_eq!(read.pages, 3);
        read.list
            .into_iter()
            .map(|page| (page.number, page.scan, page.png.starts_with(b"\x89PNG"), page.text))
            .collect::<Vec<_>>()
    };
    let list = read(false, 1, 1);
    assert!(list[0].3.contains("this line of text"), "{list:?}");
    assert_eq!(
        list.iter()
            .map(|(number, scan, drawn, _)| (*number, *scan, *drawn))
            .collect::<Vec<_>>(),
        [(1, false, false), (2, true, true), (3, true, false)]
    );
    assert!(read(true, 1, 2)[0].2);
    assert_eq!(read(false, 3, 1)[0].0, 3);
    // one page alone as a picture, as ec.resource.makePdfPreview asks for it
    let alone = |page: u32| {
        let range = moqui_core::screen::PdfPageRange {
            from: page,
            to: page,
            images: 1,
            draw_all: true,
        };
        let read = engine.preview(&moqui_core::screen::PdfPreviewRequest {
            pdf: &pages,
            image: false,
            text_pages: 0,
            max_chars: 1,
            range: Some(range),
            ..request
        });
        read.expect("a page")
    };
    let third = image::load_from_memory(&alone(3).list[0].png).expect("a PNG");
    assert_eq!(third.height().max(third.width()), 400);
    assert_eq!((alone(4).list.len(), alone(4).pages), (0, 3));

    // A JPEG 2000 and a JBIG2 scan are drawn by the vendored decoders; a broken one, or one with no decoder, says so.
    let scan = |pdf: &[u8], library: &moqui_core::screen::PdfLibrary| {
        let range = moqui_core::screen::PdfPageRange {
            from: 1,
            to: 1,
            images: 1,
            draw_all: false,
        };
        let read = engine.preview(&moqui_core::screen::PdfPreviewRequest {
            pdf,
            library,
            range: Some(range),
            ..request
        });
        let page = read.expect("a page").list.remove(0);
        let corner = image::load_from_memory(&page.png)
            .unwrap()
            .to_rgb8()
            .get_pixel(20, 20)
            .0;
        (page.undrawn, corner)
    };
    let jpeg2000 = include_bytes!("../fixtures/pdf/jpeg2000.pdf");
    let (undrawn, corner) = scan(jpeg2000, &library);
    assert!(!undrawn && corner[0] > 180 && corner[1] < 60, "red: {corner:?}");
    assert_eq!(
        scan(include_bytes!("../fixtures/pdf/jbig2.pdf"), &library),
        (false, [0, 0, 0])
    );
    let broken: Vec<u8> = {
        let at = jpeg2000.windows(2).position(|bytes| bytes == b"\xff\x52").unwrap();
        let mut broken = jpeg2000.to_vec();
        broken[at..at + 12].fill(0);
        broken
    };
    assert_eq!(scan(&broken, &library), (true, [255, 255, 255]));
    let none = moqui_core::screen::PdfLibrary {
        openjpeg: Vec::new(),
        ..pdf_library()
    };
    assert_eq!(scan(jpeg2000, &none), (true, [255, 255, 255]));

    // A read whose run was canceled ends at once.
    let stop: moqui_core::screen::PdfStop = std::sync::Arc::new(|| true);
    let stopped = engine.preview(&moqui_core::screen::PdfPreviewRequest {
        stop: Some(&stop),
        ..request
    });
    assert!(stopped.unwrap_err().message().contains("stopped"));

    // Not a PDF: an error, and the engine goes on.
    let bad = engine.preview(&moqui_core::screen::PdfPreviewRequest {
        pdf: b"not a pdf",
        ..request
    });
    assert!(bad.is_err());
    // Larger than preview-max-size: refused before the browser sees it.
    let small = ChromiumPdf::new(PathBuf::from("/nonexistent"), temp.clone()).with_preview_max_size(4);
    let refused = small.preview(&request).unwrap_err();
    assert!(refused.message().contains("preview-max-size"), "{}", refused.message());
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&temp);
}
