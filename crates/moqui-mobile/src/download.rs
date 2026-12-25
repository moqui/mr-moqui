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

//! What the pages download, saved in the phone's Downloads (docs/ui/Mobile-Client.md, Downloads). The WebView saves
//! nothing itself, and hands the host's answers on from memory, so the host saves:
//!
//! - a document the page goes to that is an attachment, or a type the WebView cannot show ([`saved_by_host`], from the
//!   scheme's answer): the page is answered 204 and stays as it is;
//! - a link with `download` to a path on the page's server ([`download_url`], from the bridge): fetched as the page's
//!   own request is, from the account's server alone, with its key;
//! - a file the page made itself, a blob ([`download_blob`], from the bridge, in parts).
//!
//! A body is written as it comes, never held whole. The file is nobody's until it is whole ([`Place`]): a download that
//! is refused or cut, or that finds no space, leaves none and says so. Nothing saved is opened by itself.

// The phone's Downloads are Android's; the rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine;
use moqui_client::proxy::{attachment_name, file_name, header, Upstream};
use moqui_client_tauri::scheme::{answer, plain, SchemeHooks};
use tauri::http::{Response, StatusCode};
use tauri::{AppHandle, Webview};

/// Downloads under way at once, past which one more is refused: a page cannot start them without end.
const AT_ONCE: usize = 16;

/// The bytes of a body read at a time.
const CHUNK: usize = 64 * 1024;

/// The most of a page's own file in one [`download_blob`] (the bridge sends 3 MiB), as base64.
const PART_MAX: usize = 8 * 1024 * 1024;

/// Why a file was not saved, for the message to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// The phone has no space left.
    Space,
    /// The body did not come whole.
    Cut,
    /// The server answered this instead of the file.
    Refused(u16),
    /// Too many downloads at once.
    Many,
    /// The phone did not take the file.
    Place,
}

impl Why {
    /// As `Downloads.kt` takes it (`DownloadRules.reason`).
    pub(crate) fn text(self) -> String {
        match self {
            Why::Space => "space".to_string(),
            Why::Cut => "cut".to_string(),
            Why::Refused(status) => format!("refused {status}"),
            Why::Many => "many".to_string(),
            Why::Place => "place".to_string(),
        }
    }

    /// Of a failed write: a full disk or a quota, else the place.
    fn of_write(err: &std::io::Error) -> Self {
        // ENOSPC and EDQUOT
        if matches!(err.raw_os_error(), Some(28 | 122)) || err.kind() == std::io::ErrorKind::StorageFull {
            Why::Space
        } else {
            Why::Place
        }
    }
}

/// A file being saved, not yet anyone's: where its body goes, and its id at its place.
pub(crate) struct Started {
    pub(crate) out: Box<dyn Write + Send>,
    pub(crate) id: String,
}

/// Where downloads go: the phone's Downloads (`Downloads.kt`), or a test's.
pub(crate) trait Place: Send + Sync {
    /// A new file for `name` of the type `kind`, hidden until it is [`Self::done`].
    fn start(&self, name: &str, kind: &str) -> Result<Started, String>;
    /// The file is whole and closed: it is shown, and the person told where it is.
    fn done(&self, id: &str, name: &str, kind: &str) -> Result<(), String>;
    /// The file, if one was started, goes, and the person is told why.
    fn failed(&self, id: Option<&str>, name: &str, why: Why);
}

/// The types a WebView shows as a document, for one answered with no attachment disposition: Chromium's, less what it
/// hands to a download itself (a PDF among them, on Android). One with no type is shown.
pub(crate) fn shown(kind: Option<&str>) -> bool {
    let kind = kind.unwrap_or("");
    let kind = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let Some((family, sub)) = kind.split_once('/') else {
        return true;
    };
    match family {
        "audio" | "video" => true,
        "text" => !matches!(
            sub,
            "csv"
                | "x-csv"
                | "comma-separated-values"
                | "tab-separated-values"
                | "tsv"
                | "calendar"
                | "x-calendar"
                | "vcalendar"
                | "x-vcalendar"
                | "vcard"
                | "x-vcard"
                | "directory"
                | "rtf"
                | "ldif"
        ),
        "image" => matches!(
            sub,
            "png"
                | "jpeg"
                | "jpg"
                | "gif"
                | "webp"
                | "avif"
                | "bmp"
                | "apng"
                | "svg+xml"
                | "x-icon"
                | "vnd.microsoft.icon"
        ),
        "application" => {
            matches!(sub, "xml" | "json" | "javascript" | "x-javascript" | "ecmascript")
                || sub.ends_with("+xml")
                || sub.ends_with("+json")
        }
        _ => false,
    }
}

/// The name to save the answer to a document's request as, when the host saves it: an attachment, or in the page's own
/// frame (`main_frame`) a type the WebView does not show. None for an answer the WebView takes.
pub(crate) fn saved_by_host(
    document: bool,
    main_frame: bool,
    status: u16,
    headers: &[(String, String)],
    path: &str,
) -> Option<String> {
    if !document || status != 200 {
        return None;
    }
    let disposition = header(headers, "content-disposition").unwrap_or("").trim();
    if let Some(name) = attachment_name(disposition) {
        return Some(name);
    }
    if !main_frame || shown(header(headers, "content-type")) {
        return None;
    }
    // its name is an inline disposition's, else the path's last part
    match disposition.split_once(';') {
        Some((_, named)) if named.to_ascii_lowercase().contains("filename") => {
            attachment_name(&format!("attachment;{named}"))
        }
        _ => {
            let last = path.rsplit('/').next().unwrap_or("");
            attachment_name(&format!("attachment; filename*=UTF-8''{last}"))
        }
    }
}

/// Copy a body to a started file: why not, if it did not come whole or was not taken whole. `from`'s error is the
/// connection's: a body shorter than its server said is one.
fn copy(from: &mut dyn Read, out: &mut dyn Write) -> Result<u64, (Why, String)> {
    let mut chunk = vec![0_u8; CHUNK];
    let mut written = 0_u64;
    loop {
        let read = match from.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err((Why::Cut, err.to_string())),
        };
        out.write_all(&chunk[..read])
            .map_err(|err| (Why::of_write(&err), err.to_string()))?;
        written += read as u64;
    }
    out.flush().map_err(|err| (Why::of_write(&err), err.to_string()))?;
    Ok(written)
}

/// Save `from` as `name` in `place`, and have the person told how it went.
pub(crate) fn save(place: &dyn Place, name: &str, kind: &str, from: &mut dyn Read) -> Result<u64, Why> {
    let mut started = match place.start(name, kind) {
        Ok(started) => started,
        Err(err) => {
            log::error!("Downloads: a file was not started: {err}");
            place.failed(None, name, Why::Place);
            return Err(Why::Place);
        }
    };
    let copied = copy(from, &mut started.out);
    let Started { out, id } = started;
    // closed before it is shown, or goes
    drop(out);
    match copied {
        Ok(written) => finish(place, &id, name, kind).map(|()| written),
        Err((why, err)) => {
            log::warn!("Downloads: a file was not saved ({}): {err}", why.text());
            place.failed(Some(&id), name, why);
            Err(why)
        }
    }
}

/// A whole file shown.
fn finish(place: &dyn Place, id: &str, name: &str, kind: &str) -> Result<(), Why> {
    place.done(id, name, kind).map_err(|err| {
        log::error!("Downloads: a file was not finished: {err}");
        place.failed(Some(id), name, Why::Place);
        Why::Place
    })
}

/// The downloads under way.
static UNDER_WAY: AtomicUsize = AtomicUsize::new(0);

/// One of [`AT_ONCE`], given back as it is dropped.
struct Turn;

impl Turn {
    fn take() -> Option<Self> {
        UNDER_WAY
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |now| {
                (now < AT_ONCE).then_some(now + 1)
            })
            .ok()
            .map(|_| Turn)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        UNDER_WAY.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Save a server's answer on a thread of its own: the scheme's worker, or the command, answers the page at once.
fn save_answer(name: String, upstream: Upstream) {
    let place = place();
    let Some(turn) = Turn::take() else {
        place.failed(None, &name, Why::Many);
        return;
    };
    let kind = header(&upstream.headers, "content-type").unwrap_or("").to_string();
    let started = std::thread::Builder::new().name("download".to_string()).spawn(move || {
        let _turn = turn;
        if let Ok(written) = save(place.as_ref(), &name, &kind, &mut upstream.into_reader()) {
            log::info!("Downloads: a file of {written} bytes is saved");
        }
    });
    if let Err(err) = started {
        log::error!("Downloads: a download did not start: {err}");
    }
}

/// The 204 a page is answered whose document the host saves: it stays as it is.
fn stays() -> Response<Vec<u8>> {
    let mut response = Response::new(Vec::new());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
}

/// [`SchemeHooks::take`] for the WebView's own requests: a document the host saves; with `main_frame`, the page that
/// went to it is the page again.
pub(crate) fn take_document(
    document: bool,
    main_frame: bool,
    upstream: Upstream,
    path: &str,
) -> Result<Response<Vec<u8>>, Box<Upstream>> {
    let Some(name) = saved_by_host(document, main_frame, upstream.status, &upstream.headers, path) else {
        return Err(Box::new(upstream));
    };
    save_answer(name, upstream);
    if main_frame {
        if let Some(host) = crate::native::host() {
            host.page.stayed();
        }
    }
    Ok(stays())
}

/// The hooks of a link with `download` ([`download_url`]): the file is saved whatever its type and disposition, under
/// the server's name for it, else the link's.
struct SaveHooks {
    name: String,
}

impl SchemeHooks for SaveHooks {
    fn take(&self, _document: bool, upstream: Upstream, _path: &str) -> Result<Response<Vec<u8>>, Box<Upstream>> {
        if upstream.status != 200 {
            return Err(Box::new(upstream));
        }
        save_answer(
            upstream.attachment_name().unwrap_or_else(|| self.name.clone()),
            upstream,
        );
        Ok(stays())
    }

    fn fetch_site(&self, _headers: &tauri::http::HeaderMap, _origin: &str) -> Option<&'static str> {
        // the page's own, as its fetch is (scheme.rs FetchHooks)
        Some("same-origin")
    }
}

/// The page follows a link with `download` to `url` on its own origin: fetched as a fetch of the page's is, and saved
/// as the server names it, else as `name` (the link's, else the path's last part). An answer that is no file is told
/// to the person.
#[tauri::command]
pub(crate) async fn download_url(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    url: String,
    name: Option<String>,
) -> Result<(), String> {
    let (page, origin) = crate::scheme::page_of(&app, &webview, nonce.as_deref())?;
    let request = crate::scheme::fetch_request(&page, "GET", &url, &HashMap::new(), None)?;
    let last = request.uri().path().rsplit('/').next().unwrap_or("").to_string();
    let name = match name.filter(|name| !name.trim().is_empty()) {
        Some(name) => file_name(&name),
        None => attachment_name(&format!("attachment; filename*=UTF-8''{last}")).unwrap_or_default(),
    };
    let label = webview.label().to_string();
    // the blocking client, as scheme_fetch
    tauri::async_runtime::spawn_blocking(move || {
        let state = moqui_client_tauri::state(&app)?;
        let hooks = SaveHooks { name: name.clone() };
        let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            answer(&state, &label, request, &origin, &hooks)
        }))
        .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "Not answered"));
        let why = refused(&response);
        if let Some(why) = why {
            place().failed(None, &name, why);
        }
        Ok(())
    })
    .await
    .map_err(|err| format!("The download did not finish: {err}"))?
}

/// Why the answer to a [`download_url`] is no download, if it is none: the host's word that the server was not reached
/// (its mark), else the server's status.
pub(crate) fn refused(response: &Response<Vec<u8>>) -> Option<Why> {
    if response.status() == StatusCode::NO_CONTENT {
        return None;
    }
    Some(if response.headers().contains_key("x-moqui-offline") {
        Why::Cut
    } else {
        Why::Refused(response.status().as_u16())
    })
}

/// A page's own file being saved.
struct Blob {
    started: Started,
    name: String,
    kind: String,
    _turn: Turn,
}

/// The pages' own files being saved, by the number their page has for them.
fn blobs() -> &'static Mutex<HashMap<u32, Blob>> {
    static BLOBS: OnceLock<Mutex<HashMap<u32, Blob>>> = OnceLock::new();
    BLOBS.get_or_init(Mutex::default)
}

/// A part of a file the page made (a blob): its bytes in base64. The first has no `id`, and starts the file as `name` of
/// the type `kind`; the rest have the id it was answered; `end` with the last.
#[derive(serde::Deserialize)]
pub(crate) struct Part {
    id: Option<u32>,
    name: Option<String>,
    kind: Option<String>,
    data: String,
    end: bool,
}

/// A file the page made, a [`Part`] at a time: its id.
#[tauri::command(async)]
pub(crate) fn download_blob(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    part: Part,
) -> Result<u32, String> {
    crate::scheme::page_of(&app, &webview, nonce.as_deref())?;
    let (name, kind) = (part.name.as_deref(), part.kind.as_deref());
    blob_part(&place(), part.id, name, kind, &part.data, part.end)
}

/// [`download_blob`], to `place`.
pub(crate) fn blob_part(
    place: &Arc<dyn Place>,
    id: Option<u32>,
    name: Option<&str>,
    kind: Option<&str>,
    data: &str,
    end: bool,
) -> Result<u32, String> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    if data.len() > PART_MAX {
        return Err("The part is too large".to_string());
    }
    let part = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "The part is not base64".to_string())?;
    // out of the map while its part is written, so another file's does not wait
    let (id, mut blob) = match id {
        Some(id) => {
            let blob = moqui_lib::sync::lock(blobs()).remove(&id);
            (id, blob.ok_or("Not a file being saved")?)
        }
        None => {
            let name = file_name(name.unwrap_or(""));
            let Some(turn) = Turn::take() else {
                place.failed(None, &name, Why::Many);
                return Err("Too many downloads at once".to_string());
            };
            let kind = kind.unwrap_or("").to_string();
            let started = place.start(&name, &kind).inspect_err(|err| {
                log::error!("Downloads: a file was not started: {err}");
                place.failed(None, &name, Why::Place);
            })?;
            let blob = Blob {
                started,
                name,
                kind,
                _turn: turn,
            };
            (NEXT.fetch_add(1, Ordering::SeqCst), blob)
        }
    };
    if let Err((why, err)) = copy(&mut part.as_slice(), &mut blob.started.out) {
        log::warn!("Downloads: a page's file was not saved ({}): {err}", why.text());
        drop(blob.started.out);
        place.failed(Some(&blob.started.id), &blob.name, why);
        return Err(format!("The file was not saved: {}", why.text()));
    }
    if end {
        drop(blob.started.out);
        finish(place.as_ref(), &blob.started.id, &blob.name, &blob.kind).map_err(|why| why.text())?;
    } else {
        moqui_lib::sync::lock(blobs()).insert(id, blob);
    }
    Ok(id)
}

/// The page went with its own files not whole: they go.
pub(crate) fn page_gone() {
    drop_blobs(place().as_ref());
}

/// [`page_gone`], at `place`.
pub(crate) fn drop_blobs(place: &dyn Place) {
    let left = std::mem::take(&mut *moqui_lib::sync::lock(blobs()));
    for blob in left.into_values() {
        drop(blob.started.out);
        place.failed(Some(&blob.started.id), &blob.name, Why::Cut);
    }
}

/// The phone's Downloads.
#[cfg(target_os = "android")]
fn place() -> Arc<dyn Place> {
    Arc::new(crate::android::PhoneDownloads)
}

/// Off Android there is none.
#[cfg(not(target_os = "android"))]
fn place() -> Arc<dyn Place> {
    struct NoPlace;
    impl Place for NoPlace {
        fn start(&self, _name: &str, _kind: &str) -> Result<Started, String> {
            Err("no Downloads here".to_string())
        }
        fn done(&self, _id: &str, _name: &str, _kind: &str) -> Result<(), String> {
            Ok(())
        }
        fn failed(&self, _id: Option<&str>, name: &str, why: Why) {
            log::info!("{name} was not saved: {}", why.text());
        }
    }
    Arc::new(NoPlace)
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
