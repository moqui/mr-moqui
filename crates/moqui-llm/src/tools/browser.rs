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

//! The `browser` tool (plans/archive/Assist-Presenter.md §2.7, D26): the presenter's content tab, which the people in
//! the call watch. One tool with an `action`, classified as a read: the browser's account only reads (D22), and a write
//! goes through the `screen` tool as the requester. An internal path is checked as the screen tool checks a `go`. Every
//! page's text comes back wrapped as untrusted, `from="record"` for the server's own pages and `from="web"` for others.

use std::sync::Arc;

use serde_json::{json, Value as Json};

use super::schema::{object, Property};
use super::{caps, page_picture, AgentTool, Classification, ToolOutcome, ToolResult, ToolSpec};
use crate::browser::{self, BrowserCommand, BrowserError};
use crate::images::ToolImage;
use crate::prompt::untrusted;
use crate::run::context::TurnContext;
use crate::screen;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};

const NAME: &str = "browser";

pub struct BrowserTool(ToolSpec);

impl Default for BrowserTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            NAME,
            "Work the browser people in the call are watching. action: open (url: a screen path or a web URL), read \
             (the page as text, each element with a ref), act (ref from the last read; kind click, type, select, \
             check, scroll or press; value), point (ref, label: show people an element), back, forward, find (text), \
             size (a preset 390, 1024, 1440, 1920, with -tall, or WIDTHxHEIGHT), screenshot (a picture of what is shown, \
             of a ref, or with full of the whole page: for layout, charts, maps or colors; read first). Never types \
             passwords or codes.",
            object(&[
                Property::required(
                    "action",
                    "string",
                    "open, read, act, point, back, forward, find, size or screenshot",
                ),
                Property::optional(
                    "url",
                    "string",
                    "For open: a screen path (/qapps/...) or an http(s) URL",
                ),
                Property::optional(
                    "ref",
                    "string",
                    "For act, point and screenshot: an element ref from the last read",
                ),
                Property::optional("full", "boolean", "For screenshot: the whole page, up to a bound"),
                Property::optional("kind", "string", "For act: click, type, select, check, scroll or press"),
                Property::optional("value", "string", "For act: text, option, key, up/down, true/false"),
                Property::optional("label", "string", "For point: a few words shown by the pointer"),
                Property::optional("text", "string", "For find: the text to scroll to"),
                Property::optional("size", "string", "For size: a preset or WIDTHxHEIGHT"),
                Property::optional("max_chars", "integer", "For read: cut the page text, 12000 default"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::BROWSER]);
        // the worker's answer is awaited on the run's thread; it never runs beside other reads, which keeps the acts
        // in the order the model gave them
        spec.may_pause = true;
        spec.goes_out = true;
        Self(spec)
    }
}

impl AgentTool for BrowserTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let action = super::title::text(args, "action")?;
        Some(super::title::page_act(
            args,
            action,
            &["url", "kind", "ref", "label", "text", "size"],
        ))
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let Some(sessions) = browser::sessions() else {
            return ToolOutcome::Failed("the presenter's browser is not available on this server".to_string());
        };
        let Some(run) = ctx.run else {
            return ToolOutcome::Failed("the browser tool runs only in a presenter request's run".to_string());
        };
        let mut command = match BrowserCommand::parse(&args) {
            Ok(command) => command,
            Err(problem) => return ToolOutcome::Failed(problem),
        };
        if let BrowserCommand::Screenshot { side, .. } = &mut command {
            let Some((factory, facade)) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
                .and_then(|factory| factory.entity().map(|facade| (factory, facade)))
            else {
                return ToolOutcome::Failed("the browser tool runs only in a run's context".to_string());
            };
            match page_picture::sight(ctx, &factory, &facade).and_then(|side| {
                page_picture::count(&run.run_id)?;
                Ok(side)
            }) {
                Ok(most) => *side = most,
                Err(why) => return ToolOutcome::Failed(why),
            }
        }
        if let BrowserCommand::Open { url } = &command {
            if let Some(problem) = refused_open(url) {
                return ToolOutcome::Failed(problem);
            }
        }
        match sessions.command(&run.run_id, &ctx.user.user_id, &command) {
            Ok(answer) => {
                // the page's url and title come inside its text (the worker ends it with them): all of it the page's
                let from = if answer.internal { "record" } else { "web" };
                let text = untrusted(from, &answer.text);
                ToolOutcome::Done(ToolResult {
                    text,
                    data: Some(json!({ "url": answer.url, "title": answer.title, "action": command.action() })),
                    images: answer
                        .picture
                        .map(|bytes| ToolImage::Taken {
                            name: crate::prompt::one_line(&answer.title, 80),
                            bytes: bytes.into(),
                        })
                        .into_iter()
                        .collect(),
                    ..ToolResult::default()
                })
            }
            Err(BrowserError::Refused(why)) => ToolOutcome::Failed(format!("refused: {why}")),
            Err(error) => ToolOutcome::Failed(error.to_string()),
        }
    }
}

/// Why an `open` of `url` runs nothing: a path the screen tool would not open, as a path or as an address on this
/// server, or a URL that is not http or https. Another site's URL is left to the worker's network policy.
pub(crate) fn refused_open(url: &str) -> Option<String> {
    let url = url.trim();
    let refused_path = |path: &str| {
        let factory: Arc<ExecutionContextFactory> = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))?;
        screen::refused_screen_path(&factory, path)
            .err()
            .map(|refused| refused.message)
    };
    if url.starts_with('/') {
        return refused_path(url);
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Some("open takes a screen path or an http(s) URL".to_string());
    }
    let origin = browser::sessions().map(|sessions| sessions.server_origin())?;
    refused_path(&path_on(&origin, url)?)
}

/// The path of `url`, with its query, when it is on `origin`: the same host and port, whichever the scheme.
fn path_on(origin: &str, url: &str) -> Option<String> {
    let place = |url: &url::Url| {
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        Some((host, url.port_or_known_default()?))
    };
    let url = url::Url::parse(url).ok()?;
    if place(&url)? != place(&url::Url::parse(origin).ok()?)? {
        return None;
    }
    let query = url.query().map(|query| format!("?{query}")).unwrap_or_default();
    Some(format!("{}{query}", url.path()))
}

crate::submit_tool!(BrowserTool);

#[cfg(test)]
mod tests {
    use super::path_on;

    #[test]
    fn an_address_on_this_server_is_its_path() {
        let path = |url: &str| path_on("https://moqui.example.com", url);
        assert_eq!(
            path("https://moqui.example.com/qapps/system?tab=1#top").as_deref(),
            Some("/qapps/system?tab=1")
        );
        assert_eq!(
            path("https://Moqui.Example.com.:443/rest/s1/x").as_deref(),
            Some("/rest/s1/x")
        );
        assert_eq!(path("https://user@moqui.example.com").as_deref(), Some("/"));
        assert_eq!(path("https://moqui.example.com:8443/qapps"), None);
        assert_eq!(path("https://www.example.com/qapps"), None);
    }
}
