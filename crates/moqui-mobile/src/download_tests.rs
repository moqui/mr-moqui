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

use std::io::{Error, ErrorKind, Read, Write};
use std::sync::{Arc, Mutex};

use base64::Engine;
use tauri::http::Response;

use super::{blob_part, drop_blobs, refused, save, saved_by_host, shown, Place, Started, Why};

/// A Downloads folder in memory, with `room` bytes left.
#[derive(Default)]
struct Folder {
    room: Option<usize>,
    /// The files being written or done: id, bytes, whether whole.
    files: Arc<Mutex<Vec<(String, Vec<u8>, bool)>>>,
    told: Mutex<Vec<String>>,
}

struct Out {
    id: String,
    room: Option<usize>,
    files: Arc<Mutex<Vec<(String, Vec<u8>, bool)>>>,
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut files = self.files.lock().unwrap();
        let file = files.iter_mut().find(|(id, _, _)| *id == self.id).unwrap();
        if self.room.is_some_and(|room| file.1.len() + bytes.len() > room) {
            return Err(Error::from_raw_os_error(28));
        }
        file.1.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Place for Folder {
    fn start(&self, name: &str, _kind: &str) -> Result<Started, String> {
        let mut files = self.files.lock().unwrap();
        files.push((name.to_string(), Vec::new(), false));
        Ok(Started {
            out: Box::new(Out {
                id: name.to_string(),
                room: self.room,
                files: Arc::clone(&self.files),
            }),
            id: name.to_string(),
        })
    }

    fn done(&self, id: &str, name: &str, _kind: &str) -> Result<(), String> {
        let mut files = self.files.lock().unwrap();
        files.iter_mut().find(|(there, _, _)| there == id).unwrap().2 = true;
        self.told.lock().unwrap().push(format!("{name} saved"));
        Ok(())
    }

    fn failed(&self, id: Option<&str>, name: &str, why: Why) {
        self.files
            .lock()
            .unwrap()
            .retain(|(there, _, _)| Some(there.as_str()) != id);
        self.told.lock().unwrap().push(format!("{name} {}", why.text()));
    }
}

impl Folder {
    fn told(&self) -> Vec<String> {
        std::mem::take(&mut *self.told.lock().unwrap())
    }
}

/// A body that is cut after `left` bytes.
struct Cut(usize);

impl Read for Cut {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.0 == 0 {
            return Err(Error::new(ErrorKind::UnexpectedEof, "cut"));
        }
        let read = out.len().min(self.0);
        out[..read].fill(7);
        self.0 -= read;
        Ok(read)
    }
}

fn headers(kind: &str, disposition: &str) -> Vec<(String, String)> {
    let mut headers = vec![("Content-Type".to_string(), kind.to_string())];
    if !disposition.is_empty() {
        headers.push(("Content-Disposition".to_string(), disposition.to_string()));
    }
    headers
}

#[test]
fn a_document_the_webview_cannot_show_is_saved_and_a_page_is_not() {
    let name = |main: bool, status: u16, kind: &str, disposition: &str| {
        saved_by_host(
            true,
            main,
            status,
            &headers(kind, disposition),
            "/apps/x/r%C3%A9port.pdf",
        )
    };
    // an attachment, whatever its type, in a frame too
    assert_eq!(
        name(true, 200, "text/html", "attachment; filename=a.html").as_deref(),
        Some("a.html")
    );
    assert_eq!(
        name(false, 200, "text/csv", "attachment; filename=a.csv").as_deref(),
        Some("a.csv")
    );
    // a type the WebView hands to a download: in the page's own frame, never one a page embeds
    assert_eq!(
        name(true, 200, "application/pdf", "").as_deref(),
        Some("r\u{e9}port.pdf")
    );
    assert_eq!(
        name(true, 200, "application/pdf", "inline; filename=\"in.pdf\"").as_deref(),
        Some("in.pdf")
    );
    assert_eq!(name(false, 200, "application/pdf", ""), None);
    // what it shows, an error, and what is no document
    assert_eq!(name(true, 200, "text/html; charset=utf-8", ""), None);
    assert_eq!(name(true, 200, "image/png", "inline; filename=a.png"), None);
    assert_eq!(name(true, 404, "application/pdf", "attachment; filename=a.pdf"), None);
    assert_eq!(
        saved_by_host(false, true, 200, &headers("text/csv", "attachment"), "/x"),
        None
    );
    for kind in [
        "",
        "text/plain",
        "application/json",
        "application/ld+json",
        "image/svg+xml",
        "video/mp4",
    ] {
        assert!(shown(Some(kind)), "{kind}");
    }
    for kind in [
        "text/csv",
        "text/calendar; method=REQUEST",
        "application/zip",
        "image/tiff",
        "application/octet-stream",
    ] {
        assert!(!shown(Some(kind)), "{kind}");
    }
    assert!(shown(None));
}

/// A download that is cut, or finds the phone full, leaves no file and is told so.
#[test]
fn a_file_is_there_only_whole() {
    let folder = Folder::default();
    assert_eq!(
        save(&folder, "a.bin", "", &mut vec![7_u8; 200_000].as_slice()),
        Ok(200_000)
    );
    assert_eq!(folder.told(), ["a.bin saved"]);
    assert_eq!(save(&folder, "b.bin", "", &mut Cut(100_000)), Err(Why::Cut));
    assert_eq!(folder.told(), ["b.bin cut"]);
    let files = folder.files.lock().unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].0 == "a.bin" && files[0].1.len() == 200_000 && files[0].2);
    drop(files);

    let full = Folder {
        room: Some(100_000),
        ..Folder::default()
    };
    assert_eq!(
        save(&full, "c.bin", "", &mut vec![7_u8; 200_000].as_slice()),
        Err(Why::Space)
    );
    assert_eq!(full.told(), ["c.bin space"]);
    assert!(full.files.lock().unwrap().is_empty());
}

#[test]
fn a_pages_own_file_comes_in_parts_and_goes_with_its_page() {
    let folder = Arc::new(Folder::default());
    let place: Arc<dyn Place> = Arc::<Folder>::clone(&folder);
    let data = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    let id = blob_part(&place, None, Some("../a.txt"), Some("text/plain"), &data("one "), false).unwrap();
    assert_eq!(blob_part(&place, Some(id), None, None, &data("two"), true), Ok(id));
    assert_eq!(folder.told(), ["a.txt saved"]);
    assert_eq!(folder.files.lock().unwrap()[0].1, b"one two");
    assert!(
        blob_part(&place, Some(id), None, None, &data("three"), true).is_err(),
        "whole already"
    );
    assert!(blob_part(&place, None, Some("b"), None, "not base64!", true).is_err());

    // an empty file is one
    blob_part(&place, None, Some("empty.txt"), None, "", true).unwrap();
    assert_eq!(folder.told(), ["empty.txt saved"]);

    // its page went before its end
    let id = blob_part(&place, None, Some("c.txt"), None, &data("one"), false).unwrap();
    drop_blobs(folder.as_ref());
    assert_eq!(folder.told(), ["c.txt cut"]);
    assert!(blob_part(&place, Some(id), None, None, &data("two"), true).is_err());
    assert_eq!(folder.files.lock().unwrap().len(), 2);
}

#[test]
fn an_answer_that_is_no_file_is_told_as_what_it_is() {
    let answer = |status: u16| Response::builder().status(status).body(Vec::new()).unwrap();
    assert_eq!(refused(&answer(204)), None);
    assert_eq!(refused(&answer(404)), Some(Why::Refused(404)));
    assert_eq!(
        refused(&moqui_client_tauri::scheme::unreachable("no route")),
        Some(Why::Cut)
    );
    assert_eq!(Why::Refused(403).text(), "refused 403");
}
