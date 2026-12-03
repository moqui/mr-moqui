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

//! Keep a page (plans/Autofill-Tools.md §3.10): on the user's act in the chrome, the host reads the tab in front's
//! selection, or its whole page, in an isolated world of its top document; makes markdown of it in Rust
//! (`moqui_lib::html_md`: no raw HTML, links absolute, the readable article picked for a whole page); and sends the
//! markdown, never the page's HTML, to the server's `capture#WikiPage` with the account's key (the host's vault
//! transport, as the tools use it), to today's note or a page the user names. A link keeps the page's title and
//! address only. The page as context for quick create goes to the app's page (`moqui-page-context`), the user's own
//! act, never before.

use moqui_lib::html_md::{self, Pick};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Url};

use super::fill::tab_devtools;

/// The most HTML read from a page, in bytes: a page larger than that is kept as a link.
const HTML_MAX: usize = 5 * 1024 * 1024;
/// The most markdown sent, in bytes.
const MARKDOWN_MAX: usize = 1024 * 1024;
/// The longest selection handed to quick create, in characters.
const CONTEXT_TEXT_MAX: usize = 4000;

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
    )
    .markdown;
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

/// The tab in front: its id, address and title.
fn front_tab(app: &AppHandle) -> Result<super::Tab, String> {
    let tabs = moqui_lib::sync::lock(&super::browser(app).tabs);
    let id = tabs.front.ok_or("No web tab is in front")?;
    tabs.tabs
        .iter()
        .find(|tab| tab.id == id)
        .cloned()
        .ok_or_else(|| "No web tab is in front".to_string())
}

/// Read `script` in an isolated world of the tab's top document.
fn read(app: &AppHandle, tab: u32, script: &str) -> Result<Value, String> {
    let devtools = tab_devtools(app, tab)?;
    let top = devtools.frames()?.into_iter().next().ok_or("The page has no frame")?;
    let world = devtools.world(&top.id)?;
    devtools.evaluate(world, script)
}

/// The markdown of what the user asked to keep, with the page's address and title.
pub(crate) fn markdown_of(app: &AppHandle, what: What) -> Result<(String, String, String), String> {
    let tab = front_tab(app)?;
    let base = Url::parse(&tab.url).map_err(|_| "The page has no web address".to_string())?;
    if !matches!(base.scheme(), "http" | "https") {
        return Err("Only a web page is kept".to_string());
    }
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
            html_md::convert(html, &base, pick).markdown
        }
    };
    if markdown.trim().is_empty() {
        return Err("The page has no text to keep".to_string());
    }
    if markdown.len() > MARKDOWN_MAX {
        return Err("The text is larger than 1 MiB: keep a selection".to_string());
    }
    Ok((markdown, tab.url, tab.title))
}

/// Keep `what` of the tab in front in today's note, or the page named by `to` (`SPACE/path`).
pub(crate) fn keep(app: &AppHandle, what: What, to: &str) -> Result<Value, String> {
    let (markdown, url, title) = markdown_of(app, what)?;
    let host = crate::tools::host::host(app)?;
    let mut body = json!({ "markdown": markdown, "sourceUrl": url, "sourceTitle": title });
    if let Some((space, path)) = destination(to) {
        body["wikiSpaceId"] = json!(space);
        body["pagePath"] = json!(path);
    }
    host.rest()?
        .send_rest("POST", "moqui/wiki/capture", Some(&body))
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
pub(crate) fn to_quick_create(app: &AppHandle, open: &str) -> Result<(), String> {
    let tab = front_tab(app)?;
    let text = read(
        app,
        tab.id,
        "(() => { const s = window.getSelection(); return s ? String(s) : ''; })()",
    )
    .ok()
    .and_then(|value| value.as_str().map(str::to_string))
    .unwrap_or_default();
    super::select(app, None);
    let main = app.get_webview("main").ok_or("No app page")?;
    main.eval(context_script(&tab.url, &tab.title, &text, open))
        .map_err(|err| err.to_string())
}
