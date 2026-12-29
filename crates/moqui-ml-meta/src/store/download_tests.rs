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

//! A download over a scripted transport: redirects, ranges, refusals and its stop.

use std::io;

use super::*;

type Headers = Vec<(String, String)>;

/// A path's answer: its status, headers and body.
type Answered = (&'static str, u16, Headers, &'static [u8]);

/// Answers each GET from a list, by its URL's path; keeps the requests it saw (each URL and headers).
#[derive(Default)]
struct Scripted {
    answers: Vec<Answered>,
    seen: Mutex<Vec<(String, Headers)>>,
}

impl Transport for Scripted {
    fn get(&self, get: Get) -> Result<Answer, String> {
        self.seen.lock().unwrap().push((get.url.clone(), get.headers.clone()));
        let path = get.url.split_once("://").map_or("", |(_, rest)| rest);
        let path = &path[path.find('/').unwrap_or(path.len())..];
        let (_, status, headers, body) = self
            .answers
            .iter()
            .find(|(at, ..)| *at == path)
            .ok_or_else(|| format!("nothing at {path}"))?;
        Ok(Answer {
            status: *status,
            headers: headers.clone(),
            reader: Box::new(io::Cursor::new(body.to_vec())),
        })
    }
}

#[derive(Default)]
struct Collected {
    from: Option<u64>,
    bytes: Vec<u8>,
}

impl Sink for Collected {
    fn begin(&mut self, from: u64) -> io::Result<()> {
        self.from = Some(from);
        self.bytes.clear();
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

fn header(name: &str, value: &str) -> Vec<(String, String)> {
    vec![(name.to_string(), value.to_string())]
}

#[test]
fn a_download_is_https_only_and_a_redirect_is_resolved_against_its_url() {
    let scripted = Scripted {
        answers: vec![
            ("/hop", 302, header("Location", "/file?sig=1"), b""),
            ("/file?sig=1", 200, Vec::new(), b"weights"),
            ("/plain", 302, header("Location", "http://models.example/file"), b""),
            ("/missing#token", 404, Vec::new(), b""),
        ],
        ..Scripted::default()
    };
    let download = Download::new(scripted);
    let mut sink = Collected::default();
    download.get("https://models.example/hop", 0, &mut sink).unwrap();
    assert_eq!((sink.from, sink.bytes.as_slice()), (Some(0), &b"weights"[..]));
    let seen = download.transport().seen.lock().unwrap().clone();
    assert_eq!(seen[1].0, "https://models.example/file?sig=1");
    assert!(
        seen.iter().all(|(_, headers)| headers.is_empty()),
        "no header but a range"
    );

    let refused = download
        .get("http://models.example/a.json", 0, &mut Collected::default())
        .unwrap_err();
    assert!(refused.contains("is not https"), "{refused}");
    let plain = download
        .get("https://models.example/plain", 0, &mut Collected::default())
        .unwrap_err();
    assert!(plain.contains("http://models.example/file is not https"), "{plain}");
    let missing = download
        .get("https://u:p@models.example/missing#token", 0, &mut Collected::default())
        .unwrap_err();
    assert_eq!(missing, "https://models.example/missing answered 404 Not Found");

    assert_eq!(
        joined(
            "https://huggingface.co/Qwen/x/resolve/abc/model.safetensors",
            "https://cdn.example/f?sig=1"
        )
        .unwrap(),
        "https://cdn.example/f?sig=1"
    );
    assert_eq!(
        joined(
            "https://huggingface.co/Qwen/x/resolve/abc/model.safetensors",
            "/api/blob/1"
        )
        .unwrap(),
        "https://huggingface.co/api/blob/1"
    );
}

#[test]
fn a_download_follows_at_most_five_redirects() {
    let scripted = Scripted {
        answers: vec![("/loop", 302, header("Location", "/loop"), b"")],
        ..Scripted::default()
    };
    let download = Download::new(scripted);
    let mut sink = Collected::default();
    let error = download.get("https://models.example/loop", 0, &mut sink).unwrap_err();
    assert!(error.contains("redirected more than 5 times"), "{error}");
    assert_eq!(sink.from, None, "nothing written");
    assert_eq!(
        download.transport().seen.lock().unwrap().len(),
        6,
        "the first and five more"
    );

    // the fifth redirect's file is taken, though a resumed one is asked for again on the way
    let hop = |path: &'static str, to: &str| (path, 302, header("Location", to), &b""[..]);
    let scripted = Scripted {
        answers: vec![
            hop("/1", "/2"),
            hop("/2", "/3"),
            hop("/3", "/4"),
            hop("/4", "/5"),
            hop("/5", "/file"),
            ("/file", 206, header("Content-Range", "bytes 0-6/7"), b"weights"),
            ("/elsewhere", 206, header("Content-Range", "bytes 2-6/7"), b"ights"),
        ],
        ..Scripted::default()
    };
    let download = Download::new(scripted);
    let mut sink = Collected::default();
    download.get("https://models.example/1", 4, &mut sink).unwrap();
    assert_eq!((sink.from, sink.bytes.as_slice()), (Some(0), &b"weights"[..]));
    let error = download
        .get("https://models.example/elsewhere", 4, &mut Collected::default())
        .unwrap_err();
    assert!(error.contains("a part that is not the file's start"), "{error}");
}

#[test]
fn a_resumed_range_starting_elsewhere_is_asked_again_whole() {
    let scripted = Scripted {
        answers: vec![
            ("/right", 206, header("Content-Range", "bytes 4-6/7"), b"hts"),
            ("/wrong", 206, header("Content-Range", "bytes 0-6/7"), b"weights"),
        ],
        ..Scripted::default()
    };
    let download = Download::new(scripted);
    let mut sink = Collected::default();
    download.get("https://models.example/right", 4, &mut sink).unwrap();
    assert_eq!((sink.from, sink.bytes.as_slice()), (Some(4), &b"hts"[..]));
    let seen = download.transport().seen.lock().unwrap().clone();
    assert_eq!(seen[0].1, header("Range", "bytes=4-"));

    // asked again without a range, which this server answers 206 from 0 to the end: taken as the whole file
    let mut sink = Collected::default();
    download.get("https://models.example/wrong", 4, &mut sink).unwrap();
    let seen = download.transport().seen.lock().unwrap().clone();
    assert_eq!(seen[1].1, header("Range", "bytes=4-"));
    assert!(seen[2].1.is_empty(), "the whole file asked for");
    assert_eq!((sink.from, sink.bytes.as_slice()), (Some(0), &b"weights"[..]));
}

#[test]
fn a_download_stops_when_its_flag_is_set_or_no_byte_comes_and_a_resumed_range_is_checked() {
    let stop = Arc::new(AtomicBool::new(false));
    let last = Arc::new(Mutex::new(Instant::now()));
    let abort = download_abort(Some(Arc::clone(&stop)), Duration::from_millis(50), Arc::clone(&last));
    assert!(!abort());
    stop.store(true, Ordering::SeqCst);
    assert!(abort(), "the engine stopped");
    let stalled = download_abort(None, Duration::from_millis(50), Arc::clone(&last));
    std::thread::sleep(Duration::from_millis(80));
    assert!(stalled(), "no byte for the stall time");
    *last.lock().unwrap() = Instant::now();
    assert!(!stalled(), "a byte came");

    let headers = |value: &str| header("Content-Range", value);
    assert_eq!(range_start(&headers("bytes 1000-1999/2000")), Some(1000));
    assert_eq!(range_start(&headers("bytes */2000")), None);
    assert_eq!(range_start(&[]), None);

    // a stopped download writes nothing more and says why
    let scripted = Scripted {
        answers: vec![("/file", 200, Vec::new(), b"weights")],
        ..Scripted::default()
    };
    let stop = Arc::new(AtomicBool::new(true));
    let download = Download::new(scripted).with_stop(stop);
    let mut sink = Collected::default();
    let error = download.get("https://models.example/file", 0, &mut sink).unwrap_err();
    assert!(error.contains("the download was stopped"), "{error}");
    assert!(sink.bytes.is_empty());
}

#[test]
fn a_url_is_shown_without_its_credentials_or_query() {
    assert_eq!(
        redacted("HTTPS://user:pw@cdn.example/a/b.safetensors?X-Amz-Signature=s#f"),
        "https://cdn.example/a/b.safetensors"
    );
    assert_eq!(redacted("https://cdn.example"), "https://cdn.example/");
    assert_eq!(redacted("not a url"), "(invalid URL)");
}
