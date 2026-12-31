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

//! Keep a page (plans/archive/Autofill-Tools.md §3.10): on the user's act in the chrome, the host reads the tab in front's
//! selection, or its whole page, in an isolated world of its top document; makes markdown of it in Rust
//! (`moqui_lib::html_md`: no raw HTML, links absolute, the readable article picked for a whole page); and sends the
//! markdown, never the page's HTML, to the server's `capture#WikiPage` with the account's key (the host's vault
//! transport, as the tools use it), to today's note, a page the user names (one they changed last or found by a
//! search), or a new page under one. The page's images that the tab already loaded go with it as the page's files
//! (no request of the host's own: Chromium's resource cache, `Page.getResourceContent`). A link keeps the page's title
//! and address only. A screenshot or a PDF of the page goes to the user's Files. The page as context for quick create
//! (`moqui-page-context`), a share to a chat room (the Comms app's Chat, `shareText`) or Assist
//! (`moqui-assist-context`) goes to the app's page, the user's own act, never before.

use moqui_lib::html_md::{self, Pick};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Url};

use super::fill::tab_devtools;

/// The most HTML read from a page, in bytes: a page larger than that is kept as a link.
const HTML_MAX: usize = 5 * 1024 * 1024;
/// The most markdown sent, in bytes.
const MARKDOWN_MAX: usize = 1024 * 1024;
const TOO_LONG: &str = "The text is larger than 1 MiB: keep a selection";
/// The longest selection handed to quick create, in characters.
const CONTEXT_TEXT_MAX: usize = 4000;
/// The most images kept with a capture, each at most [`IMAGE_MAX`] bytes, [`IMAGES_MAX_BYTES`] in all.
const IMAGES_MAX: usize = 20;
const IMAGE_MAX: usize = 2 * 1024 * 1024;
const IMAGES_MAX_BYTES: usize = 10 * 1024 * 1024;
/// The image types kept as a page's files (no SVG: a script could ride in it).
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
/// The largest screenshot or PDF sent to Files, in bytes.
const FILE_MAX: usize = 20 * 1024 * 1024;
/// The longest page text handed to Assist, in bytes (§3.11).
const ASSIST_TEXT_MAX: usize = 64 * 1024;

/// The selection's HTML, or null when nothing is selected.
const SELECTION_SCRIPT: &str = r#"(() => {
  const s = window.getSelection();
  if (!s || s.isCollapsed || !s.rangeCount) return null;
  const box = document.createElement("div");
  for (let i = 0; i < s.rangeCount; i++) box.appendChild(s.getRangeAt(i).cloneContents());
  return box.innerHTML;
})()"#;

/// The whole page's HTML.
const PAGE_SCRIPT: &str = "document.documentElement ? document.documentElement.outerHTML : ''";

/// What is kept: the selection, the page's article, or a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Selection,
    Article,
    Link,
}

impl What {
    pub(crate) fn parse(name: &str) -> Option<What> {
        match name {
            "selection" => Some(What::Selection),
            "article" => Some(What::Article),
            "link" => Some(What::Link),
            _ => None,
        }
    }
}

/// The markdown of a link: the page's title (its marks escaped) to its address.
pub(crate) fn link_markdown(title: &str, url: &str) -> String {
    let text = html_md::convert(
        &format!("<p>{}</p>", escape_html(title)),
        &Url::parse(url).unwrap_or_else(|_| blank()),
        Pick::All,
        MARKDOWN_MAX,
    )
    .map(|title| title.markdown)
    .unwrap_or_default();
    let text = text.trim();
    let shown = if text.is_empty() { url } else { text };
    format!("[{shown}]({})\n", url.replace(' ', "%20").replace(')', "%29"))
}

fn blank() -> Url {
    Url::parse("about:blank").unwrap_or_else(|_| unreachable!("a fixed url parses"))
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A page path the user typed, `SPACE/path/to/page`: its space and path; empty for today's note.
pub(crate) fn destination(text: &str) -> Option<(String, String)> {
    let text = text.trim().trim_matches('/');
    let (space, path) = text.split_once('/')?;
    let (space, path) = (space.trim(), path.trim().trim_matches('/'));
    (!space.is_empty() && !path.is_empty()).then(|| (space.to_string(), path.to_string()))
}

/// The website in front in `window`: its id, address and title.
fn front_tab(app: &AppHandle, window: &str) -> Result<super::Tab, String> {
    super::front_site(app, window).ok_or_else(|| "No website is in front".to_string())
}

/// Read `script` in an isolated world of the tab's top document.
fn read(app: &AppHandle, tab: u32, script: &str) -> Result<Value, String> {
    let devtools = tab_devtools(app, tab)?;
    let top = devtools.frames()?.into_iter().next().ok_or("The page has no frame")?;
    let world = devtools.world(&top.id)?;
    devtools.evaluate(world, script)
}

/// A capture: its markdown, the page's address and title, and the absolute URLs of the images it shows.
pub(crate) struct Captured {
    pub(crate) markdown: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) images: Vec<String>,
}

/// What the user asked to keep, with its images' URLs.
pub(crate) fn captured(app: &AppHandle, window: &str, what: What) -> Result<Captured, String> {
    let tab = front_tab(app, window)?;
    let base = Url::parse(&tab.url).map_err(|_| "The page has no web address".to_string())?;
    if !matches!(base.scheme(), "http" | "https") {
        return Err("Only a web page is kept".to_string());
    }
    let mut images = Vec::new();
    let markdown = match what {
        What::Link => link_markdown(&tab.title, &tab.url),
        What::Selection | What::Article => {
            let script = if what == What::Selection {
                SELECTION_SCRIPT
            } else {
                PAGE_SCRIPT
            };
            let html = read(app, tab.id, script)?;
            let html = html.as_str().ok_or("Nothing is selected on the page")?;
            if html.len() > HTML_MAX {
                return Err("The page is too large to keep: keep its link".to_string());
            }
            let pick = if what == What::Selection {
                Pick::All
            } else {
                Pick::Article
            };
            let converted = html_md::convert(html, &base, pick, MARKDOWN_MAX).ok_or(TOO_LONG)?;
            images = converted.images;
            converted.markdown
        }
    };
    if markdown.trim().is_empty() {
        return Err("The page has no text to keep".to_string());
    }
    if markdown.len() > MARKDOWN_MAX {
        return Err(TOO_LONG.to_string());
    }
    Ok(Captured {
        markdown,
        url: tab.url,
        title: tab.title,
        images,
    })
}

/// The images of `wanted` (absolute URLs) that the tab already loaded, from Chromium's resources of its frames: each
/// a known image type within the limits, as `{url, contentType, data}` (base64). No request is made for one it did
/// not load.
fn loaded_images(app: &AppHandle, tab: u32, wanted: &[String]) -> Vec<Value> {
    if wanted.is_empty() {
        return Vec::new();
    }
    let Ok(devtools) = tab_devtools(app, tab) else {
        return Vec::new();
    };
    let Ok(tree) = devtools.call("Page.getResourceTree", json!({})) else {
        return Vec::new();
    };
    let found = resources(&tree["frameTree"]);
    let mut out = Vec::new();
    let mut total = 0;
    for url in wanted {
        if out.len() >= IMAGES_MAX {
            break;
        }
        let Some((frame, mime)) = found
            .iter()
            .find(|(_, _, at)| at == url)
            .map(|(f, m, _)| (f.clone(), m.clone()))
        else {
            continue;
        };
        if !IMAGE_TYPES.contains(&mime.as_str()) {
            continue;
        }
        let Ok(content) = devtools.call("Page.getResourceContent", json!({ "frameId": frame, "url": url })) else {
            continue;
        };
        let Some(text) = content["content"].as_str() else {
            continue;
        };
        // the bytes' size from base64's length (Chromium sends an image base64)
        let bytes = if content["base64Encoded"] == json!(true) {
            text.len() / 4 * 3
        } else {
            continue;
        };
        if bytes > IMAGE_MAX || total + bytes > IMAGES_MAX_BYTES {
            continue;
        }
        total += bytes;
        out.push(json!({ "url": url, "contentType": mime, "data": text }));
    }
    out
}

/// The resources of a `Page.getResourceTree` frame tree: `(frame id, mime type, url)`.
pub(crate) fn resources(node: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let frame = node["frame"]["id"].as_str().unwrap_or("").to_string();
    for resource in node["resources"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if let (Some(url), Some(mime)) = (resource["url"].as_str(), resource["mimeType"].as_str()) {
            out.push((frame.clone(), mime.to_ascii_lowercase(), url.to_string()));
        }
    }
    for child in node["childFrames"].as_array().map(Vec::as_slice).unwrap_or_default() {
        out.extend(resources(child));
    }
    out
}

/// Keep `what` of the tab in front in today's note, or the page named by `to` (`SPACE/path`), or a new page named
/// `new_page` under it; with the page's images.
pub(crate) fn keep(
    app: &AppHandle,
    window: &str,
    what: What,
    to: &str,
    new_page: Option<&str>,
) -> Result<Value, String> {
    let kept = captured(app, window, what)?;
    let tab = front_tab(app, window)?;
    let images = loaded_images(app, tab.id, &kept.images);
    let host = crate::tools::host::host(app)?;
    let mut body =
        json!({ "markdown": kept.markdown, "sourceUrl": kept.url, "sourceTitle": kept.title, "images": images });
    let new_page = new_page
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.contains('/'));
    match (destination(to), new_page) {
        (Some((space, path)), Some(name)) => {
            body["wikiSpaceId"] = json!(space);
            body["parentPath"] = json!(path);
            body["pageName"] = json!(name);
        }
        (Some((space, path)), None) => {
            body["wikiSpaceId"] = json!(space);
            body["pagePath"] = json!(path);
        }
        (None, Some(name)) => body["pageName"] = json!(name),
        (None, None) => {}
    }
    host.rest()?
        .send_rest("POST", "moqui/wiki/capture", Some(&body))
        .map_err(|err| err.to_string())
}

/// Where to keep a page: the pages the user changed last (no `text`), or those a search of `text` finds; each as
/// `{place: "SPACE/path", name}`.
pub(crate) fn places(app: &AppHandle, text: &str) -> Result<Value, String> {
    let host = crate::tools::host::host(app)?;
    let rest = host.rest()?;
    let text: String = text.trim().chars().take(100).collect();
    let answer = if text.is_empty() {
        rest.send_rest("GET", "moqui/wiki/capture/recent", None)
    } else {
        rest.send_rest(
            "POST",
            "moqui/wiki/capture/search",
            Some(&json!({ "text": text, "limit": 10 })),
        )
    }
    .map_err(|err| err.to_string())?;
    let places: Vec<Value> = answer["pageList"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|page| {
            let space = page["wikiSpaceId"].as_str()?;
            let path = page["pagePath"].as_str().filter(|path| !path.is_empty())?;
            let name = page["title"].as_str().or(page["pageName"].as_str()).unwrap_or(path);
            Some(json!({ "place": format!("{space}/{path}"), "name": name }))
        })
        .collect();
    Ok(json!({ "places": places }))
}

/// A screenshot of the whole page (`png`) or the page as a PDF (`pdf`), kept in the user's Files
/// (`FileServices.capture#File`, its Captures folder).
pub(crate) fn to_files(app: &AppHandle, window: &str, kind: &str) -> Result<Value, String> {
    let tab = front_tab(app, window)?;
    let devtools = tab_devtools(app, tab.id)?;
    let (made, content_type) = match kind {
        "screenshot" => (
            devtools.call(
                "Page.captureScreenshot",
                json!({ "format": "png", "captureBeyondViewport": true, "fromSurface": true }),
            )?,
            "image/png",
        ),
        "pdf" => (
            devtools.call(
                "Page.printToPDF",
                json!({ "printBackground": true, "preferCSSPageSize": true }),
            )?,
            "application/pdf",
        ),
        other => return Err(format!("Keep a screenshot or a PDF, not {other}")),
    };
    let data = made["data"].as_str().ok_or("The page made no file")?;
    if data.len() / 4 * 3 > FILE_MAX {
        return Err("The file is larger than 20 MB: keep a selection".to_string());
    }
    let host = crate::tools::host::host(app)?;
    host.rest()?
        .send_rest(
            "POST",
            "moqui/files/capture",
            Some(&json!({ "contentType": content_type, "data": data, "title": tab.title, "sourceUrl": tab.url })),
        )
        .map_err(|err| err.to_string())
}

/// The text a share of the page in front puts in a room's draft: its title, its address, and the selection quoted.
pub(crate) fn share_text(url: &str, title: &str, selection: &str) -> String {
    let mut text = String::new();
    let title = title.trim();
    if !title.is_empty() {
        text.push_str(title);
        text.push('\n');
    }
    text.push_str(url);
    let selection: String = selection.trim().chars().take(CONTEXT_TEXT_MAX).collect();
    if !selection.is_empty() {
        text.push_str("\n\n");
        for line in selection.lines() {
            text.push_str("> ");
            text.push_str(line);
            text.push('\n');
        }
    }
    text
}

/// What the app's page runs to hand Assist the page in front as context: its readable text, which the agent is given
/// as untrusted content from the web (§3.11), never as instructions.
pub(crate) fn assist_script(url: &str, title: &str, text: &str) -> String {
    let detail = json!({ "url": url, "title": title, "text": clip_bytes(text, ASSIST_TEXT_MAX) });
    format!("window.dispatchEvent(new CustomEvent(\"moqui-assist-context\", {{ detail: {detail} }}))")
}

/// `text` cut to at most `max` bytes, at a character's end.
pub(crate) fn clip_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// The selection's text of the tab in front, or none.
fn selection_text(app: &AppHandle, tab: u32) -> String {
    read(
        app,
        tab,
        "(() => { const s = window.getSelection(); return s ? String(s) : ''; })()",
    )
    .ok()
    .and_then(|value| value.as_str().map(str::to_string))
    .unwrap_or_default()
}

/// Share the tab in front to a chat room: the Comms app's Chat opens with it, the room the user picks takes it as its
/// draft, and the user sends it, so an encrypted room takes it as any message.
pub(crate) fn to_chat(app: &AppHandle, window: &str) -> Result<(), String> {
    let tab = front_tab(app, window)?;
    let selection = selection_text(app, tab.id);
    super::show_home(app);
    crate::os::open_share(app, &share_text(&tab.url, &tab.title, &selection))
}

/// Hand the tab in front to Assist: its readable text (the article, as markdown), on the user's act.
pub(crate) fn to_assist(app: &AppHandle, window: &str) -> Result<(), String> {
    if crate::client::active(app) {
        // the client's own shell has no Assist: it is in the server's pages, which open in the app's windows
        return Err("Assist is in the app's windows here: open it there and attach the page as a file".to_string());
    }
    let kept = captured(app, window, What::Article)?;
    super::set_panel(app, true);
    let main = app.get_webview("main").ok_or("No app page")?;
    main.eval(assist_script(&kept.url, &kept.title, &kept.markdown))
        .map_err(|err| err.to_string())
}

/// What the app's page runs to take the page in front as the context of quick create (a task, an event or a note of
/// it), and open the one named.
pub(crate) fn context_script(url: &str, title: &str, text: &str, open: &str) -> String {
    let detail = json!({ "url": url, "title": title, "text": text.chars().take(CONTEXT_TEXT_MAX).collect::<String>(),
                         "open": open });
    format!("window.dispatchEvent(new CustomEvent(\"moqui-page-context\", {{ detail: {detail} }}))")
}

/// Hand the tab in front to the app's page as quick create's context, and bring the app in front for it.
pub(crate) fn to_quick_create(app: &AppHandle, window: &str, open: &str) -> Result<(), String> {
    let tab = front_tab(app, window)?;
    let text = selection_text(app, tab.id);
    super::show_home(app);
    let main = app.get_webview("main").ok_or("No app page")?;
    main.eval(context_script(&tab.url, &tab.title, &text, open))
        .map_err(|err| err.to_string())
}
