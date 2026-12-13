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

//! MCP Apps (the `io.modelcontextprotocol/ui` extension): panels a host such as claude.ai frames beside a tool's
//! answer. A tool whose exposure names a panel (`AgentToolExposure.uiResourceUri`) carries `_meta.ui.resourceUri` in
//! `tools/list`, and its results `structuredContent`, only for a client that says it renders apps
//! ([`super::server::Meta::mcp_apps`]); every result keeps its text for the model and for other clients.
//!
//! A panel is a `ui://moqui/<name>` resource of `text/html;profile=mcp-app`, made from the framework's
//! `template/mcp-app/<name>.html` with its scripts put in (the libraries from webroot's `libs`, `bridge.js` and the
//! panel's own): it loads nothing, its CSP names no domain to reach, and it never calls this server itself. It reads
//! what the host sends it and asks the host only to call a read tool again or to open a page of this server; it holds
//! no button that writes (SEC-AI-02).

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use serde_json::{json, Value as Json};

/// The extension's name in the client's capabilities.
pub const EXTENSION: &str = "io.modelcontextprotocol/ui";
/// A panel's MIME type.
pub const MIME: &str = "text/html;profile=mcp-app";
/// The scheme of the panels.
pub const PREFIX: &str = "ui://moqui/";

/// One panel: its name and the scripts put into its page, in order.
struct App {
    name: &'static str,
    scripts: &'static [&'static str],
}

const TEMPLATES: &str = "component://framework/template/mcp-app/";
/// Where the libraries are: webroot's, which a server without the webroot component does not have.
const LIBS: &str = "component://webroot/screen/webroot/libs/";
const CHART_JS: &str = "component://webroot/screen/webroot/libs/chartjs/chart.umd.min.js";
const BRIDGE: &str = "component://framework/template/mcp-app/bridge.js";

/// The record card beside the `screen` tool's page.
pub const RECORD_CARD: &str = "ui://moqui/record-card";

const APPS: &[App] = &[
    App {
        name: "report-chart",
        scripts: &[
            CHART_JS,
            BRIDGE,
            "component://framework/template/mcp-app/report-chart.js",
        ],
    },
    App {
        name: "record-card",
        scripts: &[BRIDGE, "component://framework/template/mcp-app/record-card.js"],
    },
];

fn app(uri: &str) -> Option<&'static App> {
    let name = uri.strip_prefix(PREFIX)?;
    APPS.iter().find(|app| app.name == name)
}

/// Whether `uri` is a panel this server serves.
pub fn known(uri: &str) -> bool {
    app(uri).is_some()
}

/// The panels' URIs, for the admin's choice and the error that names them.
pub fn uris() -> Vec<String> {
    APPS.iter().map(|app| format!("{PREFIX}{}", app.name)).collect()
}

/// JSON a page's script reads: `<`, `>` and `&` as escapes, so no text in it ends the script or opens a comment, and
/// U+2028 and U+2029 as escapes, which old script engines refuse in a string.
pub fn script_json(value: &Json) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// The page of the panel at `uri`, its scripts put in, with what it is told of this server (`window.moquiApp`).
///
/// # Errors
///
/// A template or a script that cannot be read.
fn page(factory: &ExecutionContextFactory, app: &App, base_url: &str) -> Result<String, String> {
    let resource = factory.resource();
    let read = |location: &str| -> Result<String, String> {
        let bytes = resource
            .location_bytes(location)
            .map_err(|error| format!("{location}: {error}"))?
            .ok_or_else(|| format!("{location} is not there"))?;
        String::from_utf8(bytes).map_err(|error| format!("{location}: {error}"))
    };
    let html = read(&format!("{TEMPLATES}{}.html", app.name))?;
    let told = json!({"baseUrl": base_url, "app": app.name});
    let mut scripts = format!("<script>window.moquiApp = {};</script>\n", script_json(&told));
    for location in app.scripts {
        // a library that is not there is logged and left out: the panel draws without it (a chart as its table)
        let source = match read(location) {
            Ok(source) => source,
            Err(why) if location.starts_with(LIBS) => {
                tracing::error!("the MCP App panel {} is served without a library: {why}", app.name);
                continue;
            }
            Err(why) => return Err(why),
        };
        scripts.push_str("<script>");
        scripts.push_str(&inline_safe(&source));
        scripts.push_str("</script>\n");
    }
    const MARKER: &str = "<!--moqui:scripts-->";
    if !html.contains(MARKER) {
        return Err(format!("the template of {} has no {MARKER}", app.name));
    }
    Ok(html.replacen(MARKER, &scripts, 1))
}

/// `resources/read` of a panel: its page and `_meta.ui` (a CSP that names no domain, and a border); `None` for a URI
/// that names no panel. The page is the server's own code, the same for everyone, so `max-result-bytes` (a bound on
/// what a caller's data makes) does not cut or refuse it. No `domain`: the panel reaches nothing, so a domain of its own
/// would give it nothing, and a host that computes it from the URL a person typed may refuse one that differs.
///
/// # Errors
///
/// A page that could not be made.
pub fn read(factory: &Arc<ExecutionContextFactory>, uri: &str, base_url: &str) -> Option<Result<Json, String>> {
    let app = app(uri)?;
    let made = page(factory, app, base_url).map(|text| {
        json!({"uri": uri, "mimeType": MIME, "text": text, "_meta": {"ui": {
            "csp": {"connectDomains": [], "resourceDomains": [], "frameDomains": []}, "prefersBorder": true}}})
    });
    Some(made)
}

/// A script's source as it goes inside `<script>`: any case of `</script` and `<!--` escaped, so the source cannot end
/// its element or open a comment the HTML parser reads.
fn inline_safe(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.get(..8).is_some_and(|head| head.eq_ignore_ascii_case("</script")) {
            out.push_str("<\\/");
            rest = &tail[2..];
        } else if let Some(after) = tail.strip_prefix("<!--") {
            out.push_str("<\\!--");
            rest = after;
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_json_cannot_end_its_script() {
        let text = script_json(&json!({"a": "</script><!-- & \u{2028}"}));
        assert!(
            !text.contains('<') && !text.contains('>') && !text.contains('&'),
            "{text}"
        );
        assert_eq!(
            serde_json::from_str::<Json>(&text).unwrap()["a"],
            "</script><!-- & \u{2028}"
        );
    }

    #[test]
    fn an_inlined_script_cannot_end_its_element() {
        assert_eq!(inline_safe("a</SCRIPT>b<!--c<d"), "a<\\/SCRIPT>b<\\!--c<d");
        assert_eq!(inline_safe("x < y && '</script'"), "x < y && '<\\/script'");
    }

    #[test]
    fn only_named_panels_are_known() {
        assert!(known("ui://moqui/report-chart"));
        assert!(known(RECORD_CARD));
        assert!(!known("ui://moqui/../report-chart"));
        assert!(!known("ui://other/report-chart"));
        assert!(!known("ui://moqui/"));
    }
}
