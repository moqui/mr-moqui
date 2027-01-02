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
//! - an attachment that a page's own fetch asked for (a form's export) and that is over what a page is given whole
//!   ([`large_attachment`]): the fetch is answered 204;
//! - a link with `download` to a path on the page's server ([`download_url`], from the bridge): fetched as the page's
//!   own request is, from the account's server alone, with its key;
//! - a file the page made itself, a blob ([`download_blob`], from the bridge, in parts).
//!
//! A download that follows no tap of the person's is asked about first (`crate::download_ask`); one that a frame started
//! is taken only from a frame of the page's own origin that is not sandboxed.
//!
//! A body is written as it comes, never held whole. The file is nobody's until it is whole ([`Place`]): a download that
//! is refused or cut, that finds no space, or whose account is removed ([`account_removed`]), leaves none and says so.
//! Nothing saved is opened by itself.

// The phone's Downloads are Android's; the rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use moqui_client::proxy::{attachment_name, file_name, header, Upstream};
use moqui_client_tauri::scheme::{answer, plain, SchemeHooks};
use moqui_client_tauri::SHELL_ORIGIN;
use tauri::http::{Response, StatusCode};
use tauri::{AppHandle, Webview};

use crate::download_ask::{frame_script, gate, Act, Answer, Began};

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
    /// Its account was removed.
    Account,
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
            Why::Account => "account".to_string(),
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

/// The name to save the answer to a page's own fetch as, when the host saves it, as the desktop's does: an attachment larger than
/// a page is given whole ([`moqui_client::ranges::WHOLE_MOST`]).
pub(crate) fn large_attachment(status: u16, headers: &[(String, String)], length: Option<u64>) -> Option<String> {
    (status == 200 && length.is_some_and(|length| length > moqui_client::ranges::WHOLE_MOST))
        .then(|| header(headers, "content-disposition").and_then(attachment_name))
        .flatten()
}

/// Copy a body to a started file: why not, if it did not come whole or was not taken whole. `from`'s error is the
/// connection's: a body shorter than its server said is one. It ends once `goes_on` says no.
fn copy(from: &mut dyn Read, out: &mut dyn Write, goes_on: &dyn Fn() -> bool) -> Result<u64, (Why, String)> {
    let mut chunk = vec![0_u8; CHUNK];
    let mut written = 0_u64;
    loop {
        if !goes_on() {
            return Err((Why::Account, "its account was removed".to_string()));
        }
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

/// A download being written, for [`account_removed`]: its account, name, and id at its place once it has one.
struct Run {
    account: String,
    name: String,
    id: Option<String>,
}

/// The downloads being written, by a number of their own.
fn runs() -> &'static Mutex<HashMap<u32, Run>> {
    static RUNS: OnceLock<Mutex<HashMap<u32, Run>>> = OnceLock::new();
    RUNS.get_or_init(Mutex::default)
}

/// Save `from` as `name` in `place` for `account`, and have the person told how it went. `account_here` says whether the
/// account is here still, asked once a removal would stop the download.
pub(crate) fn save(
    place: &dyn Place,
    account: &str,
    account_here: &dyn Fn() -> bool,
    (name, kind): (&str, &str),
    from: &mut dyn Read,
) -> Result<u64, Why> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let run = Run {
        account: account.to_string(),
        name: name.to_string(),
        id: None,
    };
    moqui_lib::sync::lock(runs()).insert(number, run);
    // whether it is this download's to end: not once the removal ended it, and told the person
    let mine = || moqui_lib::sync::lock(runs()).remove(&number).is_some();
    if !account_here() {
        if mine() {
            place.failed(None, name, Why::Account);
        }
        return Err(Why::Account);
    }
    let mut started = match place.start(name, kind) {
        Ok(started) => started,
        Err(err) => {
            log::error!("Downloads: a file was not started: {err}");
            if mine() {
                place.failed(None, name, Why::Place);
            }
            return Err(Why::Place);
        }
    };
    let goes_on = match moqui_lib::sync::lock(runs()).get_mut(&number) {
        Some(run) => {
            run.id = Some(started.id.clone());
            true
        }
        None => false,
    };
    if !goes_on {
        // removed as the file was made, so the removal knew of none
        drop(started.out);
        place.failed(Some(&started.id), name, Why::Account);
        return Err(Why::Account);
    }
    let copied = copy(from, &mut started.out, &|| {
        moqui_lib::sync::lock(runs()).contains_key(&number)
    });
    let Started { out, id } = started;
    // closed before it is shown, or goes
    drop(out);
    if !mine() {
        return Err(Why::Account);
    }
    match copied {
        Ok(written) => finish(place, &id, name, kind).map(|()| written),
        Err((why, err)) => {
            log::warn!("Downloads: a file was not saved ({}): {err}", why.text());
            place.failed(Some(&id), name, why);
            Err(why)
        }
    }
}

/// The account `account` is removed from the app: its downloads end, with no file left, and the person is told. What
/// was saved before stays.
pub(crate) fn account_removed(account: &str) {
    stop_account(place().as_ref(), account);
}

/// [`account_removed`], at `place`.
pub(crate) fn stop_account(place: &dyn Place, account: &str) {
    let ended: Vec<Run> = moqui_lib::sync::lock(runs())
        .extract_if(|_, run| run.account == account)
        .map(|(_, run)| run)
        .collect();
    for run in ended {
        place.failed(run.id.as_deref(), &run.name, Why::Account);
    }
    let files: Vec<Blob> = {
        let mut blobs = moqui_lib::sync::lock(blobs());
        *blobs.removed.entry(account.to_string()).or_default() += 1;
        let ended = blobs.files.extract_if(|_, blob| blob.account == account);
        ended.map(|(_, blob)| blob).collect()
    };
    end_blobs(place, files, Why::Account);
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

/// A download the page started: when, for which account, and whether by the app's own page (the shell), whose downloads
/// need no question.
#[derive(Clone, Debug)]
pub(crate) struct Asked {
    began: Began,
    account: String,
    shell: bool,
}

impl Asked {
    /// The page `label` on `origin` asks now.
    pub(crate) fn now(state: &moqui_client_tauri::ClientState, label: &str, origin: &str, began: Began) -> Asked {
        let account = state
            .account_of(label)
            .map(|(account, _)| account.id)
            .unwrap_or_default();
        Asked::of_page(began, &account, origin == SHELL_ORIGIN)
    }

    /// A page of `account` asks, or the shell's.
    pub(crate) fn of_page(began: Began, account: &str, shell: bool) -> Asked {
        Asked {
            began,
            account: account.to_string(),
            shell,
        }
    }

    /// Whether the download may be saved as `name`, of the server's type `kind`: the shell's, one that follows a tap, or
    /// one the person says yes to. Waits for the answer.
    fn allowed(&self, name: &str, kind: &str) -> bool {
        self.shell || {
            let server = crate::native::host()
                .and_then(|host| host.page.app_server())
                .unwrap_or_default();
            let allowed = gate().allows(Act::Download, self.began, &server, |page| {
                ask(name, kind, &server, page)
            });
            if !allowed {
                log::info!("Downloads: a file that followed no tap is not saved");
            }
            allowed
        }
    }

    /// Tell the person why there is no file, when they started it; a page that did it by itself is only logged.
    fn not_saved(&self, name: &str, why: Why) {
        if self.shell || gate().take_tap(self.began) {
            place().failed(None, name, why);
        } else {
            log::info!("Downloads: a file that followed no tap was not saved: {}", why.text());
        }
    }
}

/// Ask the person whether the page's file `name` of the type `kind` is saved, in the app's own dialog, naming the server
/// and the file as it is saved.
fn ask(name: &str, kind: &str, server: &str, page: u64) -> Answer {
    #[cfg(target_os = "android")]
    return crate::android::download_ask(name, kind, server, page)
        .inspect_err(|err| log::error!("Downloads: the question did not show: {err}"))
        .unwrap_or(Answer::NotAsked);
    #[cfg(not(target_os = "android"))]
    {
        log::info!("No dialog here for {name} ({kind}) of {server} on page {page}");
        Answer::NotAsked
    }
}

/// Save a server's answer on a thread of its own: the scheme's worker, or the command, answers the page at once. Of a
/// `frame`'s, given by its address, the page is asked first which frames it has ([`page_vouches`]).
fn save_answer(name: String, upstream: Upstream, asked: Asked, frame: Option<String>) {
    let Some(turn) = Turn::take() else {
        asked.not_saved(&name, Why::Many);
        return;
    };
    let kind = header(&upstream.headers, "content-type").unwrap_or("").to_string();
    let started = std::thread::Builder::new().name("download".to_string()).spawn(move || {
        let _turn = turn;
        if let Some(url) = frame {
            if !page_vouches(&url) {
                log::warn!("Downloads: a file is refused to a frame that is sandboxed or another origin's");
                return;
            }
        }
        if !asked.allowed(&name, &kind) {
            return;
        }
        let account_here = || {
            crate::native::host().is_some_and(|host| {
                moqui_client_tauri::state(&host.app).is_ok_and(|state| state.core.account(&asked.account).is_some())
            })
        };
        let mut from = upstream.into_reader();
        let saved = save(
            place().as_ref(),
            &asked.account,
            &account_here,
            (&name, &kind),
            &mut from,
        );
        if let Ok(written) = saved {
            log::info!("Downloads: a file of {written} bytes is saved");
        }
    });
    if let Err(err) = started {
        log::error!("Downloads: a download did not start: {err}");
    }
}

/// How long the page may take to say which frames it has.
const VOUCH: Duration = Duration::from_secs(5);

/// Whether the page has the frame that asked for `url` as one of its own origin, not sandboxed ([`frame_script`]); no
/// when it does not say.
fn page_vouches(url: &str) -> bool {
    use tauri::Manager;
    let window = crate::native::host().and_then(|host| host.app.get_webview_window(crate::host::MAIN));
    let Some(window) = window else {
        return false;
    };
    let (said, says) = std::sync::mpsc::channel();
    let asked = window.eval_with_callback(frame_script(url), move |answer| {
        // the wait may be over
        let _ = said.send(answer.trim() == "true");
    });
    asked.is_ok() && says.recv_timeout(VOUCH).unwrap_or(false)
}

/// The 204 a page is answered whose document the host saves: it stays as it is.
fn stays() -> Response<Vec<u8>> {
    let mut response = Response::new(Vec::new());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
}

/// Who asked for a document of the WebView's own requests, as [`take_document`] needs it.
pub(crate) struct Asker {
    /// The page itself, the main frame.
    pub(crate) main_frame: bool,
    /// A document of the page's own origin started it (`download_ask::own_referer`): of a frame's.
    pub(crate) own: bool,
    /// The page's own fetch asks (`scheme::OWN_HEADER`).
    pub(crate) fetch: bool,
    /// The request's address.
    pub(crate) url: String,
    /// The page's account, none while it has none.
    pub(crate) account: Option<String>,
    /// When it came.
    pub(crate) began: Began,
}

/// [`SchemeHooks::take`] for the WebView's own requests: a document the host saves; in the main frame, the page that
/// went to it is the page again. A frame's is saved only from a frame of the page's own origin.
pub(crate) fn take_document(
    document: bool,
    asker: &Asker,
    upstream: Upstream,
    path: &str,
) -> Result<Response<Vec<u8>>, Box<Upstream>> {
    let asked = Asked::of_page(asker.began, asker.account.as_deref().unwrap_or(""), false);
    if asker.fetch && !document {
        return take_fetched(asked, upstream);
    }
    let Some(name) = saved_by_host(document, asker.main_frame, upstream.status, &upstream.headers, path) else {
        return Err(Box::new(upstream));
    };
    if !asker.main_frame && !asker.own {
        log::warn!("Downloads: a file is refused to a frame of another origin, or a sandboxed one");
        return Ok(stays());
    }
    save_answer(name, upstream, asked, (!asker.main_frame).then(|| asker.url.clone()));
    if asker.main_frame {
        if let Some(host) = crate::native::host() {
            host.page.stayed();
        }
    }
    Ok(stays())
}

/// [`SchemeHooks::take`] for a page's own fetch: a [`large_attachment`], which the page could not be given, is saved.
pub(crate) fn take_fetched(asked: Asked, upstream: Upstream) -> Result<Response<Vec<u8>>, Box<Upstream>> {
    let Some(name) = large_attachment(upstream.status, &upstream.headers, upstream.length) else {
        return Err(Box::new(upstream));
    };
    save_answer(name, upstream, asked, None);
    Ok(stays())
}

/// The hooks of a link with `download` ([`download_url`]): the file is saved whatever its type and disposition, under
/// the server's name for it, else the link's.
struct SaveHooks {
    name: String,
    asked: Asked,
}

impl SchemeHooks for SaveHooks {
    fn take(&self, _document: bool, upstream: Upstream, _path: &str) -> Result<Response<Vec<u8>>, Box<Upstream>> {
        if upstream.status != 200 {
            return Err(Box::new(upstream));
        }
        save_answer(
            upstream.attachment_name().unwrap_or_else(|| self.name.clone()),
            upstream,
            self.asked.clone(),
            None,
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
/// to the person who tapped the link.
#[tauri::command]
pub(crate) async fn download_url(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    url: String,
    name: Option<String>,
) -> Result<(), String> {
    let began = gate().began(Instant::now());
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
        let asked = Asked::now(&state, &label, &origin, began);
        let hooks = SaveHooks {
            name: name.clone(),
            asked: asked.clone(),
        };
        let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            answer(&state, &label, request, &origin, &hooks)
        }))
        .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "Not answered"));
        let why = refused(&response);
        if let Some(why) = why {
            asked.not_saved(&name, why);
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
    account: String,
    _turn: Turn,
}

/// The files the page shown makes itself, being saved.
#[derive(Default)]
struct Blobs {
    /// The page shown, counted: a file whose part was being written as its page went is not taken back.
    page: u64,
    /// By the number their page has for them.
    files: HashMap<u32, Blob>,
    /// How often each account was removed: a file whose part was being written then is not taken back either.
    removed: HashMap<String, u64>,
}

impl Blobs {
    fn removals(&self, account: &str) -> u64 {
        self.removed.get(account).copied().unwrap_or(0)
    }
}

fn blobs() -> &'static Mutex<Blobs> {
    static BLOBS: OnceLock<Mutex<Blobs>> = OnceLock::new();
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

/// A file the page made, a [`Part`] at a time: its id. Its first part waits for the person's answer when it follows no
/// tap.
#[tauri::command]
pub(crate) async fn download_blob(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    part: Part,
) -> Result<u32, String> {
    let began = gate().began(Instant::now());
    let page = blob_page();
    let (_, origin) = crate::scheme::page_of(&app, &webview, nonce.as_deref())?;
    let label = webview.label().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let state = moqui_client_tauri::state(&app)?;
        let asked = Asked::now(&state, &label, &origin, began);
        blob_part(&place(), page, &asked.account, part, &|name, kind, why| match why {
            Some(why) => {
                asked.not_saved(name, why);
                false
            }
            None => asked.allowed(name, kind),
        })
    })
    .await
    .map_err(|err| format!("The part was not saved: {err}"))?
}

/// The page shown, for [`blob_part`].
pub(crate) fn blob_page() -> u64 {
    moqui_lib::sync::lock(blobs()).page
}

/// [`download_blob`] of the page `page`, to `place`. `allowed` says whether the file of this name and type may be
/// started, or is told why it is not.
pub(crate) fn blob_part(
    place: &Arc<dyn Place>,
    page: u64,
    account: &str,
    part: Part,
    allowed: &dyn Fn(&str, &str, Option<Why>) -> bool,
) -> Result<u32, String> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    if part.data.len() > PART_MAX {
        return Err("The part is too large".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&part.data)
        .map_err(|_| "The part is not base64".to_string())?;
    let mut removals = moqui_lib::sync::lock(blobs()).removals(account);
    // out of the map while its part is written, so another file's does not wait
    let (id, mut blob) = match part.id {
        Some(id) => {
            let mut kept = moqui_lib::sync::lock(blobs());
            let blob = kept.files.remove(&id).ok_or("Not a file being saved")?;
            removals = kept.removals(&blob.account);
            (id, blob)
        }
        None => {
            let name = file_name(part.name.as_deref().unwrap_or(""));
            let kind = part.kind.unwrap_or_default();
            let Some(turn) = Turn::take() else {
                allowed(&name, &kind, Some(Why::Many));
                return Err("Too many downloads at once".to_string());
            };
            if !allowed(&name, &kind, None) {
                return Err("The person did not ask for this file".to_string());
            }
            let started = place.start(&name, &kind).inspect_err(|err| {
                log::error!("Downloads: a file was not started: {err}");
                place.failed(None, &name, Why::Place);
            })?;
            let blob = Blob {
                started,
                name,
                kind,
                account: account.to_string(),
                _turn: turn,
            };
            (NEXT.fetch_add(1, Ordering::SeqCst), blob)
        }
    };
    if let Err((why, err)) = copy(&mut bytes.as_slice(), &mut blob.started.out, &|| true) {
        log::warn!("Downloads: a page's file was not saved ({}): {err}", why.text());
        end_blobs(place.as_ref(), vec![blob], why);
        return Err(format!("The file was not saved: {}", why.text()));
    }
    if moqui_lib::sync::lock(blobs()).removals(&blob.account) != removals {
        end_blobs(place.as_ref(), vec![blob], Why::Account);
        return Err("The account was removed".to_string());
    }
    if part.end {
        drop(blob.started.out);
        finish(place.as_ref(), &blob.started.id, &blob.name, &blob.kind).map_err(|why| why.text())?;
        return Ok(id);
    }
    let mut kept = moqui_lib::sync::lock(blobs());
    let removed = kept.removals(&blob.account) != removals;
    if kept.page == page && !removed {
        kept.files.insert(id, blob);
        return Ok(id);
    }
    // its page or its account went while the part was written, and no other part comes
    drop(kept);
    end_blobs(
        place.as_ref(),
        vec![blob],
        if removed { Why::Account } else { Why::Cut },
    );
    Err("The page went".to_string())
}

/// Files that are not whole go, and the person is told why.
fn end_blobs(place: &dyn Place, files: Vec<Blob>, why: Why) {
    for blob in files {
        drop(blob.started.out);
        place.failed(Some(&blob.started.id), &blob.name, why);
    }
}

/// The page went: its own files not whole go, and an open question of its with it.
pub(crate) fn page_gone() {
    let page = gate().page_gone();
    #[cfg(target_os = "android")]
    if let Err(err) = crate::android::download_page(page) {
        log::warn!("Downloads: the question of a page that went was not taken back: {err}");
    }
    #[cfg(not(target_os = "android"))]
    let _ = page;
    drop_blobs(place().as_ref());
}

/// [`page_gone`]'s files, at `place`.
pub(crate) fn drop_blobs(place: &dyn Place) {
    let left = {
        let mut blobs = moqui_lib::sync::lock(blobs());
        blobs.page += 1;
        std::mem::take(&mut blobs.files)
    };
    end_blobs(place, left.into_values().collect(), Why::Cut);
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
