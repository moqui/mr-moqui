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

//! Static files under a screen: the directory next to a screen file (`webroot.xml` and `webroot/`)
//! holds `css`, `js`, `libs`, `images` and `favicon.ico`. The path walk finds the file when a path name
//! is neither a subscreen nor a transition, as `ScreenUrlInfo.initUrl` does. This module decides whether
//! the file may be sent and writes the response: media type, `ETag` and a 304, `Cache-Control`, and no body
//! for HEAD. Compression is the host's job.

use std::path::Path;

use super::definition::ScreenDef;
use super::ScreenFacade;
use crate::context::{Error, ErrorKind, ExecutionContextFactory};
use crate::web::{self, WebRequest};

/// Extensions that are sources, not assets. A screen, template or script is never sent as a file; under a screen that
/// says `include-child-content` a template that has a renderer is rendered inside it (see [`is_template`]).
const BLOCKED_EXTENSIONS: [&str; 9] = [
    "xml",
    "ftl",
    "fancy",
    "fancy-locked",
    "groovy",
    "java",
    "kt",
    "properties",
    "sql",
];

/// The file types sent from beside a screen: what a page loads or shows. A file of another type, or with no extension, is
/// not found, so a note, an archive or a configuration file left in the directory is not published (OWASP ASVS 13.4.7).
/// `webapp@static-types-append` adds types; a source ([`BLOCKED_EXTENSIONS`]) stays refused even then.
const SERVED_EXTENSIONS: [&str; 34] = [
    "css",
    "js",
    "mjs",
    "json",
    "webmanifest",
    "wasm",
    "html",
    "htm",
    "txt",
    // a public island's component, loaded by URL, and the whiteboard's shape libraries
    "qvue",
    "excalidrawlib",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "avif",
    "heic",
    "heif",
    "ico",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "eot",
    "pdf",
    "mp3",
    "mp4",
    "webm",
    // a map tile archive, read by range
    "pmtiles",
    // a 3D model in one file (binary glTF)
    "glb",
    // the character maps and fonts that pdf.js asks for by name (libs/pdfjs)
    "bcmap",
    "pfb",
];

/// A versioned or minified file: its name changes with its content, so it is kept a year (not in Java).
const LONG_CACHE: &str = "public, max-age=31536000, immutable";

/// Whether every name of a path under a screen is a plain file or directory name: not empty, not a
/// dot name or hidden file, without a separator or control character, and not ending in a dot or a space (which
/// Windows drops, so the name would open another file; refused on every platform), also when percent-decoded.
pub fn safe_segments(segments: &[String]) -> bool {
    !segments.is_empty()
        && segments.iter().all(|segment| {
            let decoded = web::percent_decode(segment);
            let plain = |name: &str| {
                !name.is_empty()
                    && !name.starts_with('.')
                    && !name.ends_with(['.', ' '])
                    && !name.contains(['/', '\\', '\0', ':'])
                    && !name.chars().any(char::is_control)
            };
            plain(segment) && plain(&decoded)
        })
}

/// The location of the file under `screen_location` named by `segments`, when it is a file a request may get.
pub fn file_under(
    factory: &ExecutionContextFactory,
    facade: &ScreenFacade,
    screen_location: &str,
    segments: &[String],
) -> Option<String> {
    if !safe_segments(segments) {
        return None;
    }
    let base = screen_location.strip_suffix(".xml")?;
    let location = format!("{base}/{}", segments.join("/"));
    let resource = factory.resource().get(&location).ok()?;
    if !resource.exists() || !resource.is_file() || facade.is_screen(factory, &location) {
        return None;
    }
    // A screen's source (`NewRun.qvue` beside `NewRun.xml`, a `.tui.json`, a file a render-mode text reads) is the
    // screen's to render, never a file to send.
    if is_screen_source(factory, facade, screen_location, &location) {
        return None;
    }
    // A template is never a file to send. It is the child content of a screen that says include-child-content, which
    // renders it inside the screen; under any other screen it is refused, as a source and a type that is not served are.
    if !is_served_type(&location, &factory.webapp_setting("webroot", "static-types-append"))
        && !(is_template(factory, &location)
            && facade
                .screen_def(factory, screen_location)
                .is_ok_and(|def| def.include_child_content))
    {
        return None;
    }
    // A link in the directory must not lead out of it. A file built into the binary (moqui_lib::vfs) is no link.
    if let (Some(file), Some(dir)) = (
        resource
            .file_path()
            .filter(|file| !moqui_lib::vfs::is_from_overlay(file)),
        factory
            .resource()
            .get(base)
            .ok()
            .and_then(|dir| dir.file_path().map(Path::to_path_buf)),
    ) {
        let inside = file
            .canonicalize()
            .ok()
            .zip(dir.canonicalize().ok())
            .is_some_and(|(file, dir)| file.starts_with(dir));
        if !inside {
            return None;
        }
    }
    Some(location)
}

/// Whether the file at `location`, under the screen at `screen_location`, is a screen's source rather than a static file:
/// a render-mode source (`<stem>.<mode>` beside a screen `<stem>.xml` that names the mode), `<stem>.tui.json` beside a screen `<stem>.xml`, or a file that a
/// `render-mode` `text` of that sibling screen or of the screen above names by `location`. A request for it renders the
/// screen when its name is `<screen>.<mode>`, and is not found otherwise. A file no screen text reads (a public island's
/// `.qvue`, loaded by URL) stays static. Moqui Java serves them all.
pub(crate) fn is_screen_source(
    factory: &ExecutionContextFactory,
    facade: &ScreenFacade,
    screen_location: &str,
    location: &str,
) -> bool {
    let names_file = |def: &ScreenDef| def.text_locations.iter().any(|text| text == location);
    // the screen beside the file is looked for once (a file system check when it is not a cached screen, as for every
    // static asset) and asked each way it can claim the file
    if let Some(beside) = Beside::of(factory, facade, location) {
        if beside.name.ends_with(".tui.json") {
            return true;
        }
        let claims = |def: &ScreenDef| beside.names_mode(facade, def) || names_file(def);
        if beside.def.as_deref().is_ok_and(claims) {
            return true;
        }
    }
    facade.is_screen(factory, screen_location)
        && facade
            .screen_def(factory, screen_location)
            .is_ok_and(|def| names_file(&def))
}

/// The screen `<stem>.xml` beside a file `<stem>.<rest>`, when there is one.
struct Beside<'a> {
    /// The file's name.
    name: &'a str,
    /// What follows the stem's first dot: a render mode when the file is the screen's source in that mode.
    mode: &'a str,
    def: Result<std::sync::Arc<ScreenDef>, Error>,
}

impl<'a> Beside<'a> {
    fn of(factory: &ExecutionContextFactory, facade: &ScreenFacade, location: &'a str) -> Option<Self> {
        let (dir, name) = location.rsplit_once('/').unwrap_or(("", location));
        let (stem, mode) = name.split_once('.').filter(|(stem, _)| !stem.is_empty())?;
        let screen = format!("{dir}/{stem}.xml");
        if !facade.is_screen(factory, &screen) {
            return None;
        }
        Some(Self {
            name,
            mode,
            def: facade.screen_def(factory, &screen),
        })
    }

    /// The file is `<stem>.<mode>` for a render mode of the conf that the screen names in its `render-modes`.
    fn names_mode(&self, facade: &ScreenFacade, def: &ScreenDef) -> bool {
        facade.is_render_mode_valid(self.mode) && def.names_render_mode(self.mode)
    }
}

/// Whether the file at `location` is `<stem>.<mode>` for a render mode of the conf, beside a screen `<stem>.xml` that names
/// the mode in its `render-modes`. Such a file is that screen's source in the mode (a `.qvue` its `render-mode` text
/// reads), so a request for the name renders the screen, with its authorization, actions and template, and the file is
/// never sent raw. A file beside a screen that does not name the mode (an island's `.qvue` read as a file), or with no
/// screen beside it, is a static file as before. Moqui Java serves the file.
///
/// The check alone; [`is_screen_source`] makes it with the others on one look for the screen beside the file.
#[cfg(test)]
pub(crate) fn is_render_mode_source(factory: &ExecutionContextFactory, facade: &ScreenFacade, location: &str) -> bool {
    Beside::of(factory, facade, location)
        .is_some_and(|beside| beside.def.as_deref().is_ok_and(|def| beside.names_mode(facade, def)))
}

/// Whether a file under a screen is a template a renderer of the conf renders (`.md`, `.html.fancy` and the like), as
/// Java's `getTemplateRendererByLocation`. FreeMarker has no renderer, so a `.ftl` stays refused.
pub fn is_template(factory: &ExecutionContextFactory, location: &str) -> bool {
    !location.ends_with(".ftl")
        && crate::script::template::TemplateRegistry::of(factory)
            .renderer_for(location)
            .is_some()
}

/// Whether a file is text by its media type, so a screen with `include-child-content` includes it; a binary file is sent.
pub fn is_text(location: &str) -> bool {
    let name = location.rsplit('/').next().unwrap_or(location);
    let kind = media_type(name);
    kind.starts_with("text/") || kind.contains("json") || kind.contains("xml") || kind.contains("javascript")
}

/// Whether the file at `location` is of a type that is sent: on the list ([`SERVED_EXTENSIONS`]) or one of `added` (the
/// conf's `webapp@static-types-append`: extensions, comma separated), and no source. Two files `./moq build-js` writes
/// beside a component's browser libraries go by their names: the libraries' licence notices, which their licences ask to
/// give with them, are sent, and the list of their versions and hashes, which the build and the server read and no page
/// does, is not (OWASP ASVS 13.4.6).
fn is_served_type(location: &str, added: &str) -> bool {
    let (dir, name) = location.rsplit_once('/').unwrap_or(("", location));
    if name == "NOTICES.md" {
        return true;
    }
    // in any case, as a disk may find it
    if name.eq_ignore_ascii_case("MANIFEST.json") && dir.ends_with("/libs") {
        return false;
    }
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    if BLOCKED_EXTENSIONS.contains(&extension.as_str()) {
        return false;
    }
    SERVED_EXTENSIONS.contains(&extension.as_str())
        || added
            .split(',')
            .any(|name| name.trim().trim_start_matches('.').eq_ignore_ascii_case(&extension))
}

/// The media type by file name. A text type names its character set.
pub fn media_type(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension)
        .to_ascii_lowercase();
    match extension.as_str() {
        "css" => "text/css; charset=UTF-8",
        "js" | "mjs" => "text/javascript; charset=UTF-8",
        "json" | "map" => "application/json; charset=UTF-8",
        "webmanifest" => "application/manifest+json; charset=UTF-8",
        "html" | "htm" => "text/html; charset=UTF-8",
        "txt" | "md" | "csv" => "text/plain; charset=UTF-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        // a map tile archive, read by range: never compressed, which would lose its byte offsets
        "pmtiles" => "application/vnd.pmtiles",
        "glb" => "model/gltf-binary",
        _ => "application/octet-stream",
    }
}

/// A weak validator from the size and modification time of a file.
fn file_tag(modified: Option<i64>, size: Option<u64>, bytes: Option<&[u8]>) -> String {
    match (modified, size) {
        (Some(modified), Some(size)) => format!("W/\"{modified:x}-{size:x}\""),
        _ => {
            // FNV-1a over the content, for a file kept in the database.
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in bytes.unwrap_or_default() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            format!("W/\"{hash:x}\"")
        }
    }
}

/// `If-None-Match` by weak comparison (RFC 9110 §8.8.3.2): a list of tags, `*`, a weak tag naming a strong one.
pub(crate) fn matches_tag(header: &str, tag: &str) -> bool {
    let strip = |text: &str| text.trim().trim_start_matches("W/").to_string();
    let ours = strip(tag);
    header
        .split(',')
        .any(|candidate| candidate.trim() == "*" || strip(candidate) == ours)
}

/// `If-Range` with an entity tag by strong comparison (RFC 9110 §13.1.5): both tags strong and the same. A weak tag on
/// either side never matches, nor a date (no `Last-Modified` is sent), so the whole file is sent: a range of another
/// version is never joined to bytes the client has.
pub(crate) fn if_range_holds(presented: &str, tag: &str) -> bool {
    let presented = presented.trim();
    let strong = |text: &str| text.len() >= 2 && text.starts_with('"') && text.ends_with('"');
    strong(presented) && strong(tag) && presented == tag
}

/// The PWA's service worker (`webroot/screen/webroot/sw.js`), served uncached and allowed the site's root scope.
const SERVICE_WORKER: &str = "sw.js";

/// Bodies up to this size are sent from memory; a larger one streams, read a window at a time as the client takes it.
const INLINE_BODY: u64 = 256 * 1024;

/// The method and conditional headers of a request, which a file response answers.
#[derive(Clone, Debug, Default)]
pub struct Conditional {
    method: String,
    range: Option<String>,
    if_range: Option<String>,
    if_none_match: Option<String>,
}

impl Conditional {
    /// Whether the method reads a file: GET or HEAD (none, outside a request, reads).
    pub(crate) fn is_read(&self) -> bool {
        matches!(self.method.as_str(), "GET" | "HEAD" | "")
    }

    pub fn of(request: &WebRequest) -> Self {
        Self {
            method: request.method.to_ascii_uppercase(),
            range: request.header("range").map(str::to_string),
            if_range: request.header("if-range").map(str::to_string),
            if_none_match: request.header("if-none-match").map(str::to_string),
        }
    }
}

/// The hex digits of a file's SHA-256 its links carry as `?v=` ([`content_version`]): 64 bits, enough that two versions of
/// one file do not share them.
pub const VERSION_DIGITS: usize = 16;

/// The SHA-256 of each file a version was asked of, by location, with the size and modification time it was read at: a
/// file is read again only when one of them changed, so neither a page's links nor a request's `?v=` hash it each time.
static DIGESTS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, KeptDigest>>> =
    std::sync::LazyLock::new(Default::default);

/// A file's size, modification time and SHA-256 when it was read ([`DIGESTS`]).
type KeptDigest = (u64, Option<i64>, [u8; 32]);

/// The SHA-256 of the file at `location` ([`DIGESTS`]), None when it is not a file.
///
/// # Errors
///
/// Returns an error when the file cannot be read.
fn content_digest(factory: &ExecutionContextFactory, location: &str) -> Result<Option<[u8; 32]>, Error> {
    use sha2::Digest as _;
    let Some(stat) = factory.resource().stat(location)?.filter(|stat| stat.is_file) else {
        return Ok(None);
    };
    let kept = DIGESTS
        .lock()
        .ok()
        .and_then(|digests| digests.get(location).copied())
        .filter(|(size, modified, _)| *size == stat.size && *modified == stat.last_modified);
    if let Some((_, _, digest)) = kept {
        return Ok(Some(digest));
    }
    let Some(opened) = factory.resource().open(location)? else {
        return Ok(None);
    };
    let total = usize::try_from(opened.source.len()).unwrap_or(usize::MAX);
    let digest: [u8; 32] = sha2::Sha256::digest(opened.source.read_at(0, total)?).into();
    if let Ok(mut digests) = DIGESTS.lock() {
        digests.insert(
            location.to_string(),
            (opened.stat.size, opened.stat.last_modified, digest),
        );
    }
    Ok(Some(digest))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The version of the file at `location` a link carries as `?v=`: the first [`VERSION_DIGITS`] hex digits of its SHA-256.
/// It changes with the file's content and only then, the same on every node of a cluster and across a restart. None when
/// it is not a file.
///
/// # Errors
///
/// Returns an error when the file cannot be read.
pub fn content_version(factory: &ExecutionContextFactory, location: &str) -> Result<Option<String>, Error> {
    Ok(content_digest(factory, location)?.map(|digest| hex(&digest[..VERSION_DIGITS / 2])))
}

/// What `v`, a file's version parameter, says of its content: a SHA-256 digest (a subresource integrity hash,
/// `sha256-` and base64, or bare base64 or hex) as its 32 bytes, else None.
fn digest_given(v: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let given = v.trim().strip_prefix("sha256-").unwrap_or(v.trim());
    if given.len() == 64 && given.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (0..32)
            .map(|index| u8::from_str_radix(&given[index * 2..index * 2 + 2], 16).ok())
            .collect();
    }
    base64::engine::general_purpose::STANDARD
        .decode(given)
        .ok()
        .filter(|bytes| bytes.len() == 32)
}

/// Whether `v`, a file's version parameter, names the bytes `content` when it is a SHA-256 digest (a subresource
/// integrity hash, `sha256-` and base64, or bare base64 or hex): None when it is not one, else whether it is theirs.
#[must_use]
pub fn digest_names(content: &[u8], v: &str) -> Option<bool> {
    use sha2::Digest as _;
    digest_given(v).map(|given| given.as_slice() == sha2::Sha256::digest(content).as_slice())
}

/// What a request's version parameter `v` says of the file it asks for ([`asked_version`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedVersion {
    /// No `v`: the conf's cache.
    None,
    /// A `v` that names the file's content (its [`content_version`] or its whole digest): kept a year, `immutable`.
    Own,
    /// A `v` that names no content of this file (a page of a newer node answered by an older one in a rolling deploy, a
    /// later load carrying the client's version, a server's start): `no-cache`, so the browser asks again each time and
    /// gets a 304 by the `ETag` while the bytes are the same, and never keeps bytes the URL does not name.
    Other,
}

/// What `v` says of the file at `location`: [`AskedVersion`]. The digest is [`content_digest`]'s, kept per file.
///
/// # Errors
///
/// Returns an error when the file cannot be read.
pub fn asked_version(factory: &ExecutionContextFactory, location: &str, v: &str) -> Result<AskedVersion, Error> {
    let v = v.trim();
    if v.is_empty() {
        return Ok(AskedVersion::None);
    }
    let short = v.len() == VERSION_DIGITS && v.bytes().all(|byte| byte.is_ascii_hexdigit());
    let whole = if short { None } else { digest_given(v) };
    if !short && whole.is_none() {
        return Ok(AskedVersion::Other);
    }
    let Some(digest) = content_digest(factory, location)? else {
        return Ok(AskedVersion::Other);
    };
    let own = match whole {
        Some(given) => given.as_slice() == digest.as_slice(),
        None => hex(&digest[..VERSION_DIGITS / 2]).eq_ignore_ascii_case(v),
    };
    Ok(if own { AskedVersion::Own } else { AskedVersion::Other })
}

/// Write the response for the file at `location` into the thread's web slot.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the file is gone.
pub fn respond(
    factory: &ExecutionContextFactory,
    request: &WebRequest,
    location: &str,
    version: AskedVersion,
) -> Result<(), Error> {
    let Some(opened) = factory.resource().open(location)? else {
        return Err(Error::of_kind(ErrorKind::NotFound, format!("no such file: {location}")));
    };
    let name = location.rsplit('/').next().unwrap_or(location);
    let method = request.method.to_ascii_uppercase();
    if method != "GET" && method != "HEAD" {
        web::send_json_error(405, &format!("Method {method} is not supported for a file"));
        web::add_header("Allow", "GET, HEAD");
        return Ok(());
    }
    let media = media_type(name);
    let mut headers = vec![
        ("Content-Type".to_string(), media.to_string()),
        ("Vary".to_string(), "Accept-Encoding".to_string()),
    ];
    // The conf's headers of a text or a binary file under a screen, as `ScreenRenderImpl` sends them.
    let kind = if moqui_lib::resource::is_text_content_type(media) {
        "screen-resource-text"
    } else {
        "screen-resource-binary"
    };
    web::apply_conf_headers(Some(factory), kind, &mut headers, false);
    if name == SERVICE_WORKER {
        // A browser checks its service worker on each navigation; a cached one would keep an old worker in charge. Its
        // scope is the whole site, though it is served under the webroot screen.
        headers.retain(|(key, _)| !key.eq_ignore_ascii_case("Cache-Control"));
        headers.push(("Cache-Control".to_string(), "no-cache".to_string()));
        headers.push(("Service-Worker-Allowed".to_string(), "/".to_string()));
    } else if version == AskedVersion::Other {
        headers.retain(|(key, _)| !key.eq_ignore_ascii_case("Cache-Control"));
        headers.push(("Cache-Control".to_string(), "no-cache".to_string()));
    } else if version == AskedVersion::Own || name.contains(".min.") {
        headers.retain(|(key, _)| !key.eq_ignore_ascii_case("Cache-Control"));
        headers.push(("Cache-Control".to_string(), LONG_CACHE.to_string()));
    }
    respond_opened(&Conditional::of(request), headers, &opened)
}

/// The response for an opened file, with `headers` (its type and caching): an `ETag` (the content's own tag, else one
/// from its size and modification time), a 304 for a matching `If-None-Match`, one byte range for a GET's `Range`
/// (unless `If-Range` does not name this version by a strong tag), no body for `HEAD`. A body over [`INLINE_BODY`]
/// streams.
pub(crate) fn respond_opened(
    request: &Conditional,
    headers: Vec<(String, String)>,
    opened: &crate::context::Opened,
) -> Result<(), Error> {
    respond_tagged(request, headers, opened, None)
}

/// [`respond_opened`] with `strong_tag` (an `ETag` with its quotes) in place of the source's own: a checksum the caller
/// recorded for this content ([`crate::web::send_pinned_response`]).
pub(crate) fn respond_tagged(
    request: &Conditional,
    mut headers: Vec<(String, String)>,
    opened: &crate::context::Opened,
    strong_tag: Option<String>,
) -> Result<(), Error> {
    let source = &opened.source;
    let total = source.len();
    headers.push(("Accept-Ranges".to_string(), "bytes".to_string()));
    let tag = match strong_tag.or_else(|| source.tag().map(|tag| format!("\"{tag}\""))) {
        Some(tag) => Some(tag),
        None if opened.stat.last_modified.is_some() => Some(file_tag(opened.stat.last_modified, Some(total), None)),
        // no version to name, so a small file's content names it
        None if total <= INLINE_BODY => {
            let bytes = source.read_at(0, usize::try_from(total).unwrap_or(0))?;
            Some(file_tag(None, None, Some(&bytes)))
        }
        None => None,
    };
    if let Some(tag) = &tag {
        headers.push(("ETag".to_string(), tag.clone()));
        if request
            .if_none_match
            .as_deref()
            .is_some_and(|presented| matches_tag(presented, tag))
        {
            web::send_bytes_with_headers(304, headers, Vec::new());
            return Ok(());
        }
    }
    // One byte range, unless `If-Range` does not name this version by a strong tag: then the whole file, as for a
    // request without a range. Only a GET has a range (RFC 9110 §14.2): a HEAD's is ignored, as an unknown method's.
    let range = request
        .range
        .as_deref()
        .filter(|_| request.method == "GET")
        .filter(|_| {
            request
                .if_range
                .as_deref()
                .is_none_or(|presented| tag.as_deref().is_some_and(|tag| if_range_holds(presented, tag)))
        });
    let (status, start, length) = match range.map(|range| byte_range(range, total)) {
        None | Some(ByteRange::Whole) => (200, 0, total),
        Some(ByteRange::Unsatisfiable) => {
            headers.push(("Content-Range".to_string(), format!("bytes */{total}")));
            web::send_bytes_with_headers(416, headers, Vec::new());
            return Ok(());
        }
        Some(ByteRange::Span(start, end)) => {
            headers.push(("Content-Range".to_string(), format!("bytes {start}-{end}/{total}")));
            (206, start, end - start + 1)
        }
    };
    headers.push(("Content-Length".to_string(), length.to_string()));
    if request.method == "HEAD" {
        web::send_bytes_with_headers(status, headers, Vec::new());
    } else if length <= INLINE_BODY {
        let body = source.read_at(start, usize::try_from(length).unwrap_or(0))?;
        web::send_bytes_with_headers(status, headers, body);
    } else {
        let stream = web::ResponseStream {
            source: std::sync::Arc::clone(source),
            offset: start,
            length,
        };
        web::send_stream(status, headers, stream);
    }
    Ok(())
}

/// What a `Range` header asks of a file of a known size.
#[derive(Debug, PartialEq, Eq)]
pub enum ByteRange {
    /// No range this answers: not `bytes=`, more than one range, or not well formed. The whole file is sent.
    Whole,
    /// A range that starts past the end, or an empty suffix: 416.
    Unsatisfiable,
    /// The first and last byte, inclusive.
    Span(u64, u64),
}

/// One range of RFC 9110: `bytes=first-last`, `bytes=first-` or `bytes=-suffix`. A last byte past the end is the end.
pub fn byte_range(header: &str, total: u64) -> ByteRange {
    let Some((unit, spec)) = header.trim().split_once('=') else {
        return ByteRange::Whole;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return ByteRange::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return ByteRange::Whole;
    };
    let number = |text: &str| -> Option<u64> {
        let text = text.trim();
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    match (number(first), number(last)) {
        (Some(first), last) if last.map_or(last_is_empty(spec), |last| first <= last) => {
            if first >= total {
                return ByteRange::Unsatisfiable;
            }
            ByteRange::Span(first, last.map_or(total - 1, |last| last.min(total - 1)))
        }
        (None, Some(suffix)) if first.trim().is_empty() => {
            if suffix == 0 || total == 0 {
                return ByteRange::Unsatisfiable;
            }
            ByteRange::Span(total.saturating_sub(suffix), total - 1)
        }
        _ => ByteRange::Whole,
    }
}

/// `first-` with nothing after the dash.
fn last_is_empty(spec: &str) -> bool {
    spec.split_once('-').is_some_and(|(_, last)| last.trim().is_empty())
}

/// Write a response made in memory with the validators of a file: `ETag`, a 304 when the request has it, and no body for HEAD. The
/// caller gives the tag, since it knows what the bytes are made from. Used for the server-static qvt template.
pub fn respond_bytes(
    request: &WebRequest,
    content_type: &str,
    cache_control: &str,
    extra_headers: &[(String, String)],
    etag: &str,
    bytes: Vec<u8>,
) {
    let method = request.method.to_ascii_uppercase();
    if method != "GET" && method != "HEAD" {
        web::send_json_error(405, &format!("Method {method} is not supported here"));
        web::add_header("Allow", "GET, HEAD");
        return;
    }
    let mut headers = vec![
        ("Content-Type".to_string(), content_type.to_string()),
        ("Cache-Control".to_string(), cache_control.to_string()),
        ("Vary".to_string(), "Accept-Encoding".to_string()),
        ("ETag".to_string(), etag.to_string()),
    ];
    headers.extend(extra_headers.iter().cloned());
    if request
        .header("if-none-match")
        .is_some_and(|presented| matches_tag(presented, etag))
    {
        web::send_bytes_with_headers(304, headers, Vec::new());
        return;
    }
    headers.push(("Content-Length".to_string(), bytes.len().to_string()));
    web::send_bytes_with_headers(200, headers, if method == "HEAD" { Vec::new() } else { bytes });
}

#[cfg(test)]
#[path = "static_files_tests.rs"]
mod tests;
