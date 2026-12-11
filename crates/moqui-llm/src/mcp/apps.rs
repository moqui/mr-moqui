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
use sha2::{Digest, Sha256};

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

const APPS: &[App] = &[App {
    name: "report-chart",
    scripts: &[
        CHART_JS,
        BRIDGE,
        "component://framework/template/mcp-app/report-chart.js",
    ],
}];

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

/// `_meta.ui.domain` as Claude's hosts take it: the first 32 hex digits of the SHA-256 of the MCP server's URL, under
/// `claudemcpcontent.com`; only with the conf's `public-url`, the URL a client is given, since a domain that does not
/// match it is refused.
pub fn claude_domain(public_url: &str) -> Option<String> {
    let base = public_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let digest = Sha256::digest(format!("{base}/mcp").as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!("{}.claudemcpcontent.com", &hex[..32]))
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
        scripts.push_str(&source.replace("</script", "<\\/script"));
        scripts.push_str("</script>\n");
    }
    const MARKER: &str = "<!--moqui:scripts-->";
    if !html.contains(MARKER) {
        return Err(format!("the template of {} has no {MARKER}", app.name));
    }
    Ok(html.replacen(MARKER, &scripts, 1))
}

/// `resources/read` of a panel: its page and `_meta.ui` (a CSP with no domain, a border, and Claude's domain when the
/// server has a public URL); `None` for a URI that names no panel.
///
/// # Errors
///
/// A page that could not be made, or one over `max-result-bytes` (a page is never cut).
pub fn read(factory: &Arc<ExecutionContextFactory>, uri: &str, base_url: &str) -> Option<Result<Json, String>> {
    let app = app(uri)?;
    let facade = crate::facade(factory);
    let conf = facade.conf();
    let made = page(factory, app, base_url).and_then(|text| {
        let cap = usize::try_from(conf.mcp.max_result_bytes).unwrap_or(usize::MAX);
        if text.len() > cap {
            return Err(format!(
                "the panel {uri} is larger than this server's max-result-bytes ({cap})"
            ));
        }
        let mut ui = json!({"csp": {"connectDomains": [], "resourceDomains": [], "frameDomains": []},
            "prefersBorder": true});
        if let Some(domain) = claude_domain(conf.mcp.public_url.as_deref().unwrap_or("")) {
            ui["domain"] = json!(domain);
        }
        Ok(json!({"uri": uri, "mimeType": MIME, "text": text, "_meta": {"ui": ui}}))
    });
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_domain_is_claudes_form_of_the_public_url() {
        assert_eq!(claude_domain(""), None);
        let domain = claude_domain("https://moqui.example.com/").unwrap();
        let (hash, rest) = domain.split_once('.').unwrap();
        assert_eq!(rest, "claudemcpcontent.com");
        assert_eq!(hash.len(), 32);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        // the trailing slash does not change it
        assert_eq!(claude_domain("https://moqui.example.com"), Some(domain));
    }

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
    fn only_named_panels_are_known() {
        assert!(known("ui://moqui/report-chart"));
        assert!(!known("ui://moqui/../report-chart"));
        assert!(!known("ui://other/report-chart"));
        assert!(!known("ui://moqui/"));
    }
}
