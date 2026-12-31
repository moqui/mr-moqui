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

//! The host routes of the agents (plans/archive/LLM-A2A-Assist.md 4.5), under the `llm` feature: the event stream of a run
//! and its catch-up ([`sse`]), the frame document of a Vue SFC canvas ([`sandbox`]), and the A2A server ([`a2a`]). The
//! drawer's JSON calls are transitions of the webroot `assist` subscreen (`moqui_llm::assist`, docs/ai/Assist.md);
//! the MCP server ([`mcp`]) and the OpenAI-compatible gateway ([`gateway`]) are here too.

pub(crate) mod a2a;
pub(crate) mod gateway;
pub(crate) mod live;
pub(crate) mod mcp;
pub(crate) mod sandbox;
#[cfg(feature = "tui")]
pub(crate) mod screens;
pub(crate) mod sse;

use std::sync::Arc;

use axum::routing::{any, get};
use axum::Router;

use crate::http::HttpState;

/// Add `GET /assist/runs/{runId}/events` (SSE), `GET /assist/runs/{runId}/events.json`, `GET /assist/live` (the socket
/// of a live conversation, [`live`]) and `GET /assist/sandbox` (the Vue SFC frame document, [`sandbox`]) to `app`, and behind their switches (plans/archive/Runtime-Config.md §3.8: each mounted
/// always, answering as an unknown path while it is off) the A2A server's `/a2a`, `/a2a/{*rest}` and
/// `/.well-known/agent-card.json` ([`a2a`]), the MCP server's `/mcp`, its public documents and its OAuth routes
/// ([`mcp`]), and the
/// OpenAI-compatible gateway's `/llm/v1` and `/llm/v1/{*rest}` ([`gateway`]).
pub(crate) fn routes(app: Router<Arc<HttpState>>, state: &Arc<HttpState>) -> Router<Arc<HttpState>> {
    use crate::http::carried::{gated, Carried};
    let a2a_routes = Router::new()
        .route("/a2a", any(a2a::handle))
        .route("/a2a/", any(a2a::handle))
        .route("/a2a/{*rest}", any(a2a::handle))
        .route("/.well-known/agent-card.json", get(a2a::card));
    let mcp_routes = Router::new()
        .route("/mcp", any(mcp::handle))
        .route("/mcp/server-card", get(mcp::document))
        .route("/mcp/setup", get(mcp::document))
        .route("/.well-known/mcp.json", get(mcp::document))
        .route("/.well-known/ai-catalog.json", get(mcp::document))
        // OAuth 2.1 for it, each 404 while oauth-enabled is off (the consent page is the webroot screen oauth/mcp)
        .route("/.well-known/oauth-protected-resource", get(mcp::oauth_document))
        .route("/.well-known/oauth-protected-resource/mcp", get(mcp::oauth_document))
        .route("/.well-known/oauth-authorization-server", get(mcp::oauth_document))
        .route("/oauth/mcp/register", any(mcp::oauth_endpoint))
        .route("/oauth/mcp/token", any(mcp::oauth_endpoint));
    let gateway_routes = Router::new()
        .route("/llm/v1", any(gateway::handle))
        .route("/llm/v1/{*rest}", any(gateway::handle));
    app.route("/assist/runs/{run_id}/events", get(sse::events))
        .route("/assist/runs/{run_id}/events.json", get(sse::events_json))
        .route("/assist/live", get(live::upgrade).connect(live::upgrade))
        .route("/assist/sandbox", get(sandbox::frame))
        .route("/assist/sandboxHost", get(sandbox::host))
        .merge(gated(state, Carried::A2a, a2a_routes))
        .merge(gated(state, Carried::Mcp, mcp_routes))
        .merge(gated(state, Carried::Gateway, gateway_routes))
}
