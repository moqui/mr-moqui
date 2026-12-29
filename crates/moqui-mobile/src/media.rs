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

//! A server page's media in the background (`moquiDesktop.media`): a page that plays audio or video tells the app
//! what plays, and the app keeps it playing when the app goes to the background or the screen turns off.
//!
//! - `start({title, artist, artworkUrl, playing, position, duration, rate, hasNext, hasPrevious, video, aspect})`: the app starts its foreground service
//!   of type mediaPlayback (`MediaPlayback.kt`), with a media notification and a MediaSession;
//! - `update({...})`: the same fields, for the notification and the session (play or pause, the place);
//! - `stop()`: the service and the notification go.
//!
//! `hasNext` and `hasPrevious`: the page plays a list (a queue), so the notification and the session show Next and
//! Previous, which go back to the page as `nexttrack` and `previoustrack`.
//!
//! `video` and `aspect` (width / height): the page shows a video, not only its sound. While such media plays, the
//! app goes to picture-in-picture when the user leaves it (Home, Recents), in a window of that aspect, clamped to
//! [`ASPECT_MIN`]..=[`ASPECT_MAX`] (Android's limits). The page hears `pipenter` and `pipexit`, so it can show only
//! the video in the small window.
//!
//! The notification's and the session's buttons (play, pause, seek, stop, next, previous) go back to the page as
//! `moquiDesktop.media.on(fn)` events. While the service runs, the activity does not pause the webview.
//!
//! The checks here: the action is one of [`ACTIONS`]; the texts are clipped to [`TEXT_MAX`] characters with no
//! control characters; the artwork is a path of the account's server ([`own_path`]), or an https URL with a host and no user or
//! password, else none; the numbers are finite and not negative. Only a server page (`moqui-app`) in the main webview may ask (`commands::media_session`).
//!
//! **The artwork of private media.** A picture at a path of the account's server (`/apps/...`, as the page's own images) is asked for
//! here, with the account's key as a page's image is ([`fetch_artwork`]), and handed to `MediaPlayback.artwork` as bytes. So it needs no
//! public address, and it is in the app's memory and in the system's media controls, as a bitmap, and in no file. An https URL is
//! fetched by `MediaPlayback.kt` with no sign-in, for media of the web.
//!
//! **The media relay** ([`RELAY_PATH`], `moquiDesktop.mediaRelay(url)`): some media hosts send an open-ended
//! range (`Range: bytes=N-`, what `<video>` and `<audio>` ask) at about the media's own bit rate, too slow for a
//! faster speed or a deep buffer, and a bounded one at full speed. A media element of the server page plays
//! `/__moqui-app/media?url=…` instead: the app asks the host for at most [`RELAY_CHUNK`] bytes of each range and
//! answers 206 with that part; the element asks again for the rest. The checks are the web request's (src/web.rs):
//! a host on the list the page's account's server publishes (`server.features.mediaHosts`, the conf's
//! `client-pages@media-hosts`), public addresses only, https on 443, each redirect checked again, no cookies either
//! way, one deadline for each range. The relay is on the page's own origin, so the page could read what it answers:
//! it answers only media (an `audio/` or `video/` type, an HLS or DASH list), so it is not a reader of the hosts'
//! other pages, and an answer that is not a success comes back with its status and no body. Only the `Range` header
//! goes to the host, and only the media headers come back. At most [`RELAY_AT_ONCE`] ranges are asked at a time; one
//! more waits up to [`RELAY_WAIT`] for its turn, then is refused (503).

use std::io::Read;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::http::{Response, StatusCode};
use tauri::Url;

/// What a page may ask.
pub(crate) const ACTIONS: &[&str] = &["start", "update", "stop"];
/// The most characters of a title or an artist.
pub(crate) const TEXT_MAX: usize = 200;
/// The most characters of the artwork's URL.
pub(crate) const URL_MAX: usize = 2048;
/// The narrowest and the widest picture-in-picture window Android allows (width / height).
pub(crate) const ASPECT_MIN: f64 = 1.0 / 2.39;
pub(crate) const ASPECT_MAX: f64 = 2.39;

/// What the page tells of its media, as it gives it.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub artwork_url: Option<String>,
    pub playing: Option<bool>,
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub rate: Option<f64>,
    pub has_next: Option<bool>,
    pub has_previous: Option<bool>,
    pub video: Option<bool>,
    pub aspect: Option<f64>,
}

/// What the native code gets (`MediaPlayback.fromPage`), checked.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artwork_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playing: Option<bool>,
    /// seconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<f64>,
    /// seconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    /// the page plays a list and has a next item
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_next: bool,
    /// the page plays a list and has an item before this one
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_previous: bool,
    /// a video shows (picture-in-picture when the user leaves the app)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub video: bool,
    /// the video's width / height, in [`ASPECT_MIN`]..=[`ASPECT_MAX`]; only with `video`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f64>,
}

/// The action, if it is one of [`ACTIONS`].
pub(crate) fn action(given: &str) -> Result<&'static str, String> {
    ACTIONS
        .iter()
        .find(|known| **known == given)
        .copied()
        .ok_or_else(|| format!("Not a media action: {}", crate::commands::clip(given, 40)))
}

/// A text the notification shows: no control characters, at most [`TEXT_MAX`]; none when empty.
fn text(given: Option<&str>) -> Option<String> {
    given
        .map(|t| crate::commands::clip(t, TEXT_MAX))
        .filter(|t| !t.is_empty())
}

/// The path and query of a picture on the account's server: a path, or a URL of the page's own origin; not the app's own paths.
fn own_path(given: &str) -> Option<String> {
    let origin = Url::parse(moqui_client_tauri::APP_ORIGIN).ok()?;
    let url = if given.starts_with('/') {
        origin.join(given)
    } else {
        Url::parse(given)
    }
    .ok()?;
    if url.origin() != origin.origin() || url.path().starts_with("/__moqui-app") {
        return None;
    }
    let query = url.query().map(|query| format!("?{query}")).unwrap_or_default();
    Some(format!("{}{query}", url.path()))
}

/// The artwork's path on the account's server ([`own_path`]), or its URL if that is https with a host and no user or password.
pub(crate) fn artwork(given: Option<&str>) -> Option<String> {
    let given = given?.trim();
    if given.is_empty() || given.len() > URL_MAX {
        return None;
    }
    if let Some(path) = own_path(given) {
        return Some(path);
    }
    let url = Url::parse(given).ok()?;
    if url.scheme() != "https"
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.to_string())
}

/// A number of seconds or a rate: finite and not negative, else none.
fn amount(given: Option<f64>, max: f64) -> Option<f64> {
    given.filter(|n| n.is_finite() && *n >= 0.0).map(|n| n.min(max))
}

/// The page's media info, checked ([`MediaState`]).
pub(crate) fn state(info: &MediaInfo) -> MediaState {
    MediaState {
        title: text(info.title.as_deref()),
        artist: text(info.artist.as_deref()),
        artwork_url: artwork(info.artwork_url.as_deref()),
        playing: info.playing,
        // at most ten days
        position: amount(info.position, 864_000.0),
        duration: amount(info.duration, 864_000.0),
        rate: amount(info.rate, 16.0).filter(|r| *r > 0.0),
        has_next: info.has_next.unwrap_or(false),
        has_previous: info.has_previous.unwrap_or(false),
        video: info.video.unwrap_or(false),
        aspect: info
            .aspect
            .filter(|a| a.is_finite() && *a > 0.0 && info.video.unwrap_or(false))
            .map(|a| a.clamp(ASPECT_MIN, ASPECT_MAX)),
    }
}

/// The most bytes of a picture for the notification.
const ARTWORK_MAX: u64 = 4 * 1024 * 1024;
/// How often a picture that the server is still drawing (503) is asked for, and the wait between.
const ARTWORK_TRIES: u32 = 4;
pub(crate) const ARTWORK_WAIT: Duration = Duration::from_secs(2);

/// The path of the picture to ask the account's server for after the page's word `action`, if it names another than the one
/// asked for last: a page says it again with each update.
pub(crate) fn artwork_to_ask(last: &mut Option<String>, action: &str, state: &MediaState) -> Option<String> {
    if action != "update" {
        *last = None;
    }
    let path = state.artwork_url.as_ref().filter(|url| url.starts_with('/'))?;
    if action == "stop" || last.as_ref() == Some(path) {
        return None;
    }
    *last = Some(path.clone());
    Some(path.clone())
}

/// The picture at `path` of the account's server `base`, asked for with the account's `key` as an image of its page is. Blocks; not on
/// an async task.
pub(crate) fn fetch_artwork(
    proxy: &moqui_client::proxy::Proxy,
    base: &str,
    key: Option<&str>,
    path: &str,
    wait: Duration,
) -> Result<Vec<u8>, String> {
    for tries in 1.. {
        let request = moqui_client::proxy::Request {
            method: "GET".to_string(),
            path: path.to_string(),
            headers: vec![("Accept".to_string(), "image/*".to_string())],
            body: Vec::new(),
        };
        // as the scheme says of an image: the server does nothing for it but answer
        let answer = proxy
            .send_from(base, key, moqui_client_tauri::APP_ORIGIN, request, Some("cross-site"))
            .map_err(|err| err.to_string())?;
        if answer.status == 503 && tries < ARTWORK_TRIES {
            std::thread::sleep(wait);
            continue;
        }
        let kind = moqui_client::proxy::header(&answer.headers, "content-type").unwrap_or("");
        if answer.status != 200 || !kind.trim().to_ascii_lowercase().starts_with("image/") {
            return Err(format!("no picture ({})", answer.status));
        }
        let mut bytes = Vec::new();
        answer
            .into_reader()
            .take(ARTWORK_MAX + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "the picture was cut off".to_string())?;
        if bytes.len() as u64 > ARTWORK_MAX {
            return Err("the picture is too large".to_string());
        }
        return Ok(bytes);
    }
    unreachable!("the last try returns")
}

/// What a notification's or the session's button tells the page: the script for `moquiDesktop.media.on`'s listeners,
/// or none for an action that is not one. `position` is in seconds, for `seekto`.
pub(crate) fn action_script(what: &str, position: Option<f64>) -> Option<String> {
    const PAGE_ACTIONS: &[&str] = &[
        "play",
        "pause",
        "stop",
        "seekto",
        "seekforward",
        "seekbackward",
        "nexttrack",
        "previoustrack",
        "pipenter",
        "pipexit",
    ];
    if !PAGE_ACTIONS.contains(&what) {
        return None;
    }
    let position = position.filter(|n| n.is_finite() && *n >= 0.0);
    let event = serde_json::json!({ "action": what, "position": position });
    Some(format!(
        "window.__moquiMediaAction && window.__moquiMediaAction({event})"
    ))
}

/// The path on the app origin of the media relay, the host's own, never forwarded to the server.
pub(crate) const RELAY_PATH: &str = "/__moqui-app/media";
/// The most bytes of one relayed range.
pub(crate) const RELAY_CHUNK: u64 = 2 * 1024 * 1024;
/// The most ranges relayed at a time.
pub(crate) const RELAY_AT_ONCE: usize = 4;
/// How long a range waits for its turn when [`RELAY_AT_ONCE`] are under way.
pub(crate) const RELAY_WAIT: Duration = Duration::from_secs(5);
const RELAY_TIMEOUT_SECONDS: u64 = 30;

static RELAY_SLOTS: crate::web::Slots = crate::web::Slots::new(RELAY_AT_ONCE);

/// The range asked of the host for an element's `Range` header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Range {
    /// `bytes=A-B`: from A to B, both in.
    From(u64, u64),
    /// `bytes=-N`: the last N bytes.
    Last(u64),
}

impl Range {
    /// The `Range` header for the host.
    pub(crate) fn header(self) -> String {
        match self {
            Self::From(from, to) => format!("bytes={from}-{to}"),
            Self::Last(count) => format!("bytes=-{count}"),
        }
    }

    /// The most bytes of the answer.
    pub(crate) fn most(self) -> u64 {
        match self {
            Self::From(from, to) => to - from + 1,
            Self::Last(count) => count,
        }
    }
}

/// The range to ask the host for, from the element's `Range` header: `bytes=A-B` or `bytes=A-`, at most
/// [`RELAY_CHUNK`] bytes from A; `bytes=-N`, the last N, at most [`RELAY_CHUNK`]; from 0 for no header, a header
/// that is not one of these, or more than one range.
pub(crate) fn bounded_range(header: Option<&str>) -> Range {
    let asked = header
        .and_then(|h| h.trim().strip_prefix("bytes="))
        .filter(|r| !r.contains(','))
        .and_then(|r| {
            let (from, to) = r.split_once('-')?;
            if from.trim().is_empty() {
                let count: u64 = to.trim().parse().ok().filter(|count| *count > 0)?;
                return Some(Range::Last(count.min(RELAY_CHUNK)));
            }
            let from: u64 = from.trim().parse().ok()?;
            let to = match to.trim() {
                "" => None,
                to => Some(to.parse::<u64>().ok().filter(|to| *to >= from)?),
            };
            let last = from.saturating_add(RELAY_CHUNK - 1);
            Some(Range::From(from, to.map_or(last, |to| to.min(last))))
        });
    asked.unwrap_or(Range::From(0, RELAY_CHUNK - 1))
}

/// Whether an answer of the content type `content_type` is media the relay hands on: audio, video, or an HLS or DASH
/// list.
pub(crate) fn media_type(content_type: Option<&str>) -> bool {
    let Some(given) = content_type else { return false };
    let essence = given.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    essence.starts_with("audio/")
        || essence.starts_with("video/")
        || matches!(
            essence.as_str(),
            "application/vnd.apple.mpegurl" | "application/x-mpegurl" | "application/dash+xml" | "application/mp4"
        )
}

/// The relay's target from its query's `url`, checked as a web request's against `allowed`, the account's checked
/// media hosts.
pub(crate) fn relay_target(query: &str, allowed: &[String]) -> Result<Url, String> {
    let url = tauri::Url::parse(&format!("http://x/?{query}"))
        .map_err(|err| err.to_string())?
        .query_pairs()
        .find(|(name, _)| name == "url")
        .map(|(_, value)| value.into_owned())
        .ok_or("No url")?;
    crate::web::allowed_url(&url, allowed)
}

fn relay_plain(status: StatusCode, text: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(text.as_bytes().to_vec())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

/// The relay's answer to a media element's request, for the page's account's media hosts `hosts` (blocking: the
/// scheme answers off the main thread).
pub(crate) fn relay(request: &tauri::http::Request<Vec<u8>>, hosts: &[String]) -> Response<Vec<u8>> {
    let target = crate::web::host_list(hosts)
        .and_then(|allowed| relay_target(request.uri().query().unwrap_or(""), &allowed).map(|url| (url, allowed)));
    let (target, allowed) = match target {
        Ok(target) => target,
        Err(err) => return relay_plain(StatusCode::BAD_REQUEST, &err),
    };
    let Some(_slot) = RELAY_SLOTS.take_within(RELAY_WAIT) else {
        return relay_plain(StatusCode::SERVICE_UNAVAILABLE, "The relay is busy");
    };
    let range = bounded_range(request.headers().get("range").and_then(|v| v.to_str().ok()));
    match relay_fetch(target, &allowed, range) {
        Ok(response) => response,
        Err(err) => {
            log::debug!("Media relay: {err}");
            relay_plain(StatusCode::BAD_GATEWAY, &err)
        }
    }
}

fn relay_fetch(mut url: Url, allowed: &[String], range: Range) -> Result<Response<Vec<u8>>, String> {
    // one client for every range (the web request's): its connections stay open, so a range does not wait for a new
    // TLS handshake
    let client = crate::web::client()?;
    let deadline = Instant::now() + Duration::from_secs(RELAY_TIMEOUT_SECONDS);
    for _ in 0..=crate::web::REDIRECTS_MAX {
        let response = client
            .get(url.clone())
            .header("range", range.header())
            .timeout(crate::web::time_left(deadline, Instant::now())?)
            .send()
            .map_err(|err| crate::web::send_error(&err, url.host_str().unwrap_or_default()))?;
        let status = response.status();
        if status.is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("A redirect with no location")?;
            let next = url
                .join(location)
                .map_err(|err| format!("A redirect to no URL: {err}"))?;
            url = crate::web::allowed_url(next.as_str(), allowed)?;
            continue;
        }
        // an answer that is not media is not handed on: its status only
        if !status.is_success() {
            return Response::builder()
                .status(status.as_u16())
                .header("Cache-Control", "no-store")
                .body(Vec::new())
                .map_err(|err| err.to_string());
        }
        let header = |name: reqwest::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let content_type = header(reqwest::header::CONTENT_TYPE);
        if !media_type(content_type.as_deref()) {
            return Ok(relay_plain(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Not media"));
        }
        let content_range = header(reqwest::header::CONTENT_RANGE);
        let limit = range.most();
        let mut bytes = Vec::new();
        response
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|err| crate::web::read_error(&err, url.host_str().unwrap_or_default()))?;
        // a host that sends the whole file for a range: too much to hand on as it is
        if status == reqwest::StatusCode::OK && bytes.len() as u64 > limit {
            return Err("The host does not answer ranges".to_string());
        }
        let mut answer = Response::builder()
            .status(status.as_u16())
            .header("Accept-Ranges", "bytes")
            .header("Cache-Control", "no-store")
            .header("Content-Length", bytes.len().to_string());
        if let Some(value) = content_type {
            answer = answer.header("Content-Type", value);
        }
        if let Some(value) = content_range {
            answer = answer.header("Content-Range", value);
        }
        return answer.body(bytes).map_err(|err| err.to_string());
    }
    Err(format!("More than {} redirects", crate::web::REDIRECTS_MAX))
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
