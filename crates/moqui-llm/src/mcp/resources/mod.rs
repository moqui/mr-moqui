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

//! MCP resources (plans/MCP-Resources-Prompts-Apps.md D3 to D6): what a person attaches as context, named
//! `moqui://<kind>/...` (the scheme the apps take for deep links) and read as the caller.
//!
//! - **`resources/list`** names what a person would attach ([`Kind::listed`] of each kind), 100 to a page, the
//!   caller's list kept for `tools-ttl-ms`; **`resources/templates/list`** gives the URI template of each kind, by
//!   which everything else is reached.
//! - **`resources/read {uri}`** parses the URI ([`MoquiUri::parse`]: percent-decoded segments, no empty, `.` or `..`
//!   segment, no control character), reads it as the caller through the kind's own access checks, and answers its
//!   content cut to `max-result-bytes`. A resource the caller may not read and one that is not there answer the same
//!   `-32602` (D5).
//! - Every read is a read: a read-only OAuth grant uses resources, and the tarpit counts them (`mcp:resources/list`,
//!   `mcp:resources/templates/list`, `mcp:resources/read`). A kind read through a service is also bounded by the MCP
//!   agent's role group, as an exposed service is ([`role_permits`]).

mod constitution;
mod drive;
mod report;
mod skill;
mod wiki;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value as Json};

use super::server::McpError;
use super::tools::{count_hit, Ctx};
use super::Caller;
use moqui_core::context::{AgentOrigin, ExecutionContext, ExecutionContextFactory};

/// The scheme every resource of this server is named in.
pub const SCHEME: &str = "moqui://";
/// Resources on one page of `resources/list`.
const PAGE: usize = 100;

/// A resource as `resources/list` names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub uri: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub mime_type: String,
    /// When it last changed, RFC 3339, when the kind knows.
    pub last_modified: Option<String>,
}

impl Listed {
    fn to_json(&self) -> Json {
        let mut resource = Map::new();
        resource.insert("uri".to_string(), json!(self.uri));
        resource.insert("name".to_string(), json!(self.name));
        if !self.title.is_empty() {
            resource.insert("title".to_string(), json!(self.title));
        }
        if !self.description.is_empty() {
            resource.insert("description".to_string(), json!(self.description));
        }
        resource.insert("mimeType".to_string(), json!(self.mime_type));
        resource.insert("annotations".to_string(), annotations(self.last_modified.as_deref()));
        Json::Object(resource)
    }
}

fn annotations(last_modified: Option<&str>) -> Json {
    let mut annotations = json!({"audience": ["user", "assistant"]});
    if let Some(at) = last_modified {
        annotations["lastModified"] = json!(at);
    }
    annotations
}

/// What a read answers: text (Markdown, CSV, plain) or bytes (a PNG), with its MIME type.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text { mime_type: String, text: String },
    Blob { mime_type: String, bytes: Vec<u8> },
}

/// A read's answer: its content and when it last changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub content: Content,
    pub last_modified: Option<String>,
}

impl Read {
    pub fn markdown(text: impl Into<String>) -> Self {
        Self {
            content: Content::Text {
                mime_type: "text/markdown".to_string(),
                text: text.into(),
            },
            last_modified: None,
        }
    }
}

/// A `moqui://` URI taken apart: its kind, its path's segments (percent-decoded) and its query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoquiUri {
    pub kind: String,
    pub segments: Vec<String>,
    pub query: Vec<(String, String)>,
}

impl MoquiUri {
    /// `uri` taken apart, or `None` when it is not a `moqui://` URI this server could have named: another scheme, no
    /// kind, an empty, `.` or `..` segment, a percent escape that does not decode to UTF-8, a control character.
    pub fn parse(uri: &str) -> Option<Self> {
        let rest = uri.strip_prefix(SCHEME)?;
        // a fragment is the client's, never sent; a URI that has one is not one this server named
        if rest.contains('#') {
            return None;
        }
        let (path, query) = match rest.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (rest, None),
        };
        let mut parts = path.split('/');
        let kind = parts.next()?.to_string();
        if kind.is_empty() || !kind.chars().all(|ch| ch.is_ascii_lowercase() || ch == '-') {
            return None;
        }
        let mut segments = Vec::new();
        for part in parts {
            let segment = decode(part)?;
            if segment.is_empty() || segment == "." || segment == ".." || segment.contains('/') {
                return None;
            }
            segments.push(segment);
        }
        let mut pairs = Vec::new();
        for pair in query.unwrap_or_default().split('&').filter(|pair| !pair.is_empty()) {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            pairs.push((decode(name)?, decode(value)?));
        }
        Some(Self {
            kind,
            segments,
            query: pairs,
        })
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    }
}

/// `text` percent-decoded, or `None` when an escape is bad, the result is not UTF-8 or holds a control character.
fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

/// `text` as a URI path segment: percent-encoded but for the unreserved characters.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `path` (segments joined by `/`) with each segment encoded.
pub fn encode_path(path: &str) -> String {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(encode)
        .collect::<Vec<_>>()
        .join("/")
}

/// The kinds of resource, in the order `resources/list` names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Skill,
    Constitution,
    Wiki,
    Drive,
    Report,
}

const KINDS: [Kind; 5] = [Kind::Skill, Kind::Constitution, Kind::Wiki, Kind::Drive, Kind::Report];

impl Kind {
    fn of(name: &str) -> Option<Self> {
        KINDS.into_iter().find(|kind| kind.name() == name)
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Skill => "skill",
            Kind::Constitution => "constitution",
            Kind::Wiki => "wiki",
            Kind::Drive => "drive",
            Kind::Report => "report",
        }
    }

    /// The URI templates of the kind (RFC 6570), as `resources/templates/list` gives them.
    fn templates(self) -> Vec<Json> {
        match self {
            Kind::Skill => vec![json!({"uriTemplate": "moqui://skill/{name}", "name": "skill",
                "title": "A skill", "description": "A skill's Markdown, as the skill tool reads it; a section by \
                moqui://skill/{name}/{section}", "mimeType": "text/markdown"})],
            Kind::Constitution => vec![
                json!({"uriTemplate": "moqui://constitution/{ruleId}", "name": "constitution-rule",
                "title": "A rule of the Constitution", "description": "One rule (C03) of the Constitution that applies \
                to you, with its notes; moqui://constitution is the whole", "mimeType": "text/markdown"}),
            ],
            Kind::Wiki => vec![
                json!({"uriTemplate": "moqui://wiki/{spaceId}", "name": "wiki-space-root",
                "title": "A wiki space's root page", "description": "The root page of a wiki space you may view",
                "mimeType": "text/markdown"}),
                json!({"uriTemplate": "moqui://wiki/{spaceId}/{+pagePath}{?version}", "name": "wiki-page",
                "title": "A wiki page", "description": "A wiki page's own text (Markdown for an md page) in a space \
                you may view; version names an older one", "mimeType": "text/markdown"}),
            ],
            Kind::Drive => vec![
                json!({"uriTemplate": "moqui://drive/{driveId}/{+path}", "name": "drive-file",
                "title": "A file of your drives", "description": "A file's preview: a text file's first 4000 \
                characters, a spreadsheet's first rows as CSV, an image's or a PDF's first page as a PNG",
                "mimeType": "text/plain"}),
            ],
            Kind::Report => vec![
                json!({"uriTemplate": "moqui://report/{definitionId}{?format,from,thru}", "name": "report",
                    "title": "A report or dashboard", "description": "A Dashboards definition and its panels, \
                    as Markdown; with format=csv (or png) its data", "mimeType": "text/markdown"}),
                json!({"uriTemplate": "moqui://report/{definitionId}/{panelId}{?format,from,thru}",
                    "name": "report-panel", "title": "A panel's data", "description": "A panel's data as CSV, or \
                    format=png its chart; from and thru as the Dashboards app takes them (now-7d)",
                    "mimeType": "text/csv"}),
            ],
        }
    }

    fn listed(self, ctx: &Ctx<'_>) -> Vec<Listed> {
        match self {
            Kind::Skill => skill::listed(ctx),
            Kind::Constitution => constitution::listed(),
            Kind::Wiki => wiki::listed(ctx),
            Kind::Drive => drive::listed(ctx),
            Kind::Report => report::listed(ctx),
        }
    }

    fn read(self, ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
        match self {
            Kind::Skill => skill::read(ctx, uri),
            Kind::Constitution => constitution::read(ctx, uri),
            Kind::Wiki => wiki::read(ctx, uri),
            Kind::Drive => drive::read(ctx, uri),
            Kind::Report => report::read(ctx, uri),
        }
    }
}

/// Whether the MCP agent's role groups let it run `service` (an agent with none is bounded by the caller alone), as
/// an exposed service's tool is (`tools::catalog`); a check that cannot be read refuses.
pub(super) fn role_permits(ctx: &Ctx<'_>, service: &str) -> bool {
    let groups = ctx.agent.role_groups();
    if groups.is_empty() {
        return true;
    }
    // the service's own action, as the catalog checks an exposed service's
    let action = match moqui_core::service::call::ToolService::of(service) {
        Ok(found) => found.authz_action().to_string(),
        Err(error) => {
            tracing::error!("the service {service} of an MCP resource is not usable: {error}");
            return false;
        }
    };
    match moqui_core::user::group_permits(&groups, "AT_SERVICE", service, &action) {
        Ok(permits) => permits,
        Err(error) => {
            tracing::error!(
                "whether the MCP agent's role may run {service} could not be read, so it is refused: {error}"
            );
            false
        }
    }
}

/// `work` under the MCP agent's origin, as a `tools/call` runs (`ec.user.agentId`): the chat rules of an agent's reads
/// (`find#AgentHiddenRooms`) hold for a room's wiki space as for its timeline.
fn as_agent<T>(ctx: &Ctx<'_>, work: impl FnOnce() -> T) -> T {
    let before = ExecutionContext::with_current(|ec| {
        let before = ec.agent_origin();
        ec.set_agent_origin(Some(AgentOrigin {
            mesh_session: None,
            floor_scope: None,
            agent_id: ctx.agent.agent_id.clone(),
            run_id: None,
            withheld: None,
        }));
        before
    })
    .flatten();
    // put back as it was however `work` ends, a panic too
    let _restore = RestoreOrigin(Some(before));
    work()
}

/// Puts the agent origin it holds back on the current context when dropped.
pub(crate) struct RestoreOrigin(pub(crate) Option<Option<AgentOrigin>>);

impl Drop for RestoreOrigin {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            ExecutionContext::with_current(|ec| ec.set_agent_origin(before));
        }
    }
}

/// Whether the caller is a remote chat member's user (an outside agent's, not a person of the organization), who reads
/// no wiki space but its turns' rooms', no drive and no report; when it cannot be told, it is taken as one.
pub(super) fn remote_member(ctx: &Ctx<'_>) -> bool {
    crate::run::quietly(|| crate::remote_member::was_member(&ctx.facade, &ctx.user.user_id)).unwrap_or_else(|error| {
        tracing::error!(
            "whether MCP caller {} is a remote chat member could not be read: {error}",
            ctx.user.user_id
        );
        true
    })
}

/// Whether `caller` may read wiki space `space` by the agent rule (a room's space, a remote member), for tests.
#[cfg(test)]
pub(crate) fn wiki_space_for_agent(factory: &Arc<ExecutionContextFactory>, caller: &Caller, space: &str) -> bool {
    let ctx = Ctx::new(factory, caller).expect("the MCP agent");
    as_agent(&ctx, || wiki::agent_may_read_space(&ctx, space))
}

/// The caller's listed resources, from the cache while it is fresh.
fn listed_all(ctx: &Ctx<'_>) -> Arc<[Listed]> {
    let ttl = Duration::from_millis(crate::facade(ctx.factory).conf().mcp.tools_ttl_ms);
    super::lists::cached(ctx.factory, &ctx.user.user_id, ttl, || {
        KINDS.into_iter().flat_map(|kind| kind.listed(ctx)).collect()
    })
}

/// `resources/list`: what a person would attach, a page at a time.
///
/// # Errors
///
/// A cursor this server did not make, no MCP agent, the tarpit.
pub fn list(factory: &Arc<ExecutionContextFactory>, caller: &Caller, params: &Json) -> Result<Json, McpError> {
    count_hit("resources/list")?;
    let ctx = Ctx::new(factory, caller)?;
    let all = as_agent(&ctx, || listed_all(&ctx));
    let (page, next) = super::lists::page(&all, params, PAGE)?;
    let mut result = json!({"resultType": "complete",
        "resources": page.iter().map(Listed::to_json).collect::<Vec<_>>(),
        "ttlMs": crate::facade(factory).conf().mcp.tools_ttl_ms, "cacheScope": "private"});
    if let Some(next) = next {
        result["nextCursor"] = json!(next);
    }
    Ok(result)
}

/// `resources/templates/list`: the URI template of each kind, the same for every caller.
///
/// # Errors
///
/// A cursor (there is one page), the tarpit.
pub fn templates(factory: &Arc<ExecutionContextFactory>, params: &Json) -> Result<Json, McpError> {
    count_hit("resources/templates/list")?;
    let all: Vec<Json> = KINDS.into_iter().flat_map(Kind::templates).collect();
    let (page, next) = super::lists::page(&all, params, PAGE)?;
    let mut result = json!({"resultType": "complete", "resourceTemplates": page,
        "ttlMs": crate::facade(factory).conf().mcp.tools_ttl_ms, "cacheScope": "public"});
    if let Some(next) = next {
        result["nextCursor"] = json!(next);
    }
    Ok(result)
}

/// The one answer to a resource that is not there or not the caller's to read.
fn not_found(uri: &str) -> McpError {
    McpError::invalid_params(format!("Resource not found: {uri}"))
}

/// `resources/read {uri}`: the resource's content as the caller reads it, cut to `max-result-bytes`.
///
/// # Errors
///
/// `-32602` for a URI that is missing, not this server's, or names nothing the caller may read; no MCP agent; the
/// tarpit.
pub fn read(factory: &Arc<ExecutionContextFactory>, caller: &Caller, params: &Json) -> Result<Json, McpError> {
    count_hit("resources/read")?;
    let uri = params
        .get("uri")
        .and_then(Json::as_str)
        .filter(|uri| !uri.is_empty())
        .ok_or_else(|| McpError::invalid_params("resources/read needs the uri of a resource"))?;
    // a panel (MCP Apps): the same page for every caller, read by a signed-in one
    if let Some(made) = crate::mcp::apps::read(factory, uri, &caller.base_url) {
        let content = made.map_err(|why| {
            tracing::error!("the MCP App panel {uri} could not be made: {why}");
            McpError::internal("the panel could not be made")
        })?;
        return Ok(json!({"resultType": "complete", "contents": [content],
            "ttlMs": crate::facade(factory).conf().mcp.tools_ttl_ms, "cacheScope": "public"}));
    }
    let parsed = MoquiUri::parse(uri).ok_or_else(|| not_found(uri))?;
    let kind = Kind::of(&parsed.kind).ok_or_else(|| not_found(uri))?;
    let ctx = Ctx::new(factory, caller)?;
    let read = as_agent(&ctx, || kind.read(&ctx, &parsed)).ok_or_else(|| not_found(uri))?;
    let cap = usize::try_from(crate::facade(factory).conf().mcp.max_result_bytes).unwrap_or(usize::MAX);
    let mut content = match read.content {
        Content::Text { mime_type, mut text } => {
            if text.len() > cap {
                let mut end = cap;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                text.push_str("\n\n[cut: longer than this server's max-result-bytes]");
            }
            json!({"uri": uri, "mimeType": mime_type, "text": text})
        }
        Content::Blob { mime_type, bytes } => {
            // the cap is on what is sent: base64, four bytes for three
            if bytes.len().div_ceil(3).saturating_mul(4) > cap {
                return Err(McpError::invalid_params(format!(
                    "the resource {uri} is larger than this server's max-result-bytes"
                )));
            }
            use base64::Engine;
            json!({"uri": uri, "mimeType": mime_type,
                "blob": base64::engine::general_purpose::STANDARD.encode(bytes)})
        }
    };
    content["annotations"] = annotations(read.last_modified.as_deref());
    Ok(json!({"resultType": "complete", "contents": [content], "ttlMs": 0, "cacheScope": "private"}))
}
