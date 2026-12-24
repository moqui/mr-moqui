# V4 API and Web Service

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V4 at levels 1 to 3. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V4.1 Generic Web Service Security

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-4.1.1 | 1 | Content-Type matches the body and names a charset | Framework | screen output (`screen/sri/mod.rs` `content_type_header`), static files (`static_files.rs` `media_type`), text answers (`web/mod.rs` `send_text_response_with`, `PLAIN_TEXT`) and the host's refusals carry one; a user's own file is sent with its stored type, its charset not known | V4ApiWebService "v5.0.0-4.1.1: an answer with a body names its type, and a text one its charset" |
| v5.0.0-4.1.2 | 2 | Only browser pages redirect HTTP to HTTPS | Framework | with `webapp-list/webapp[webroot]@https-enabled` true, a page asked for by GET or HEAD goes to https and anything else over http is 403 (`screen/render.rs` `redirect_to_https`); an edge node cannot see what kind of route a passthrough host's path is, so it goes by method and credential: a GET or HEAD with no key and no session token in its headers goes to https, a program's too, and anything else is 403 (`edge_link/web.rs` `reads_with_no_credential`); with it false (as shipped) the server redirects nothing, and the proxy in front decides | Rust `screen::tests::render::only_a_page_read_over_http_is_redirected_to_https`, `only_a_read_with_no_credential_goes_from_http_to_https` (`edge_link/web_tests.rs`) |
| v5.0.0-4.1.3 | 2 | Clients cannot override headers a proxy sets | Configuration | no header believed by default (`web/address.rs` `ClientAddressing`, `web::client_ip`); behind a proxy `@client-ip-header` with `@trusted-proxies` (a header with no list is believed from any peer, but for a loopback address; ignored on front and edge roles (map)); `X-Forwarded-Proto` behind the same gate; behind a trusted proxy the forwarding headers are read from their first value, the client's own where the proxy appends (SEC-WEB-91) | V4ApiWebService "v5.0.0-4.1.3: a client's own forwarding headers change neither its scheme nor its host"; V4ApiWebService "v5.0.0-4.1.3: a header naming a user signs nobody in; the user's own session does" |
| v5.0.0-4.1.4 | 3 | Only the HTTP methods a route supports | Framework | a transition runs for the method it declares (a `get` one for a HEAD too), one with none for GET, HEAD and POST, and only one that says `any`, as the REST routes do, for PUT, PATCH and DELETE (`screen/definition.rs` `TransitionDef::any_methods`, `takes`); a page renders for GET, HEAD and POST, since a form and the shell ask for one with its parameters in the body, out of the address; any other method is a 405 with `Allow` (`screen/render.rs` `refused_method`, `run_transition`); static files, DAV and script servlets (`oxide/web.rs`) answer 405; an OPTIONS runs nothing and names the methods of the page, transition or file (`screen/mod.rs` `options_allowed`), and none for a path that is not there, a token route or a script's servlet | V4ApiWebService "v5.0.0-4.1.4: a route refuses the methods it does not support, and an OPTIONS names those it does"; Rust `screen::tests::a_screen_and_an_any_transition_refuse_other_methods_and_sign_in_takes_post_only` |
| v5.0.0-4.1.5 | 3 | Sensitive messages between systems are signed | Application | tools: system message HMAC (SystemMessageRemote messageAuthEnumId, sendAuthEnumId: SmatHmacSha256, SmatHmacSha256Timestamp, SmatHmacSha512), ec.resource.hmac; built in: git webhook signature (GitServices.xml), signed CI deploy attestation, chat webhook signatures; cluster and edge links use pinned TLS keys instead | - |

## V4.2 HTTP Message Structure Validation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-4.2.1 | 2 | HTTP message boundaries resist request smuggling | Framework | hyper 1.12 (HTTP/1.1) and h2 0.4.20 frame each request (`moqui-host` listeners, `Cargo.lock`); library behaviour not read; a proxy in front is the deployer's (likely) | V4ApiWebService "v5.0.0-4.2.1: a body is framed by its chunks when lengths disagree; malformed framing is refused" |
| v5.0.0-4.2.2 | 3 | Content-Length always matches the body sent | Gap | met: hyper computes it for normal answers; not met: a script's response.setHeader("Content-Length") passes through (script/host/web.rs web_set_header) and hyper trusts it in release builds; the same for headers of ec.service.rest() | to write: in-process |
| v5.0.0-4.2.3 | 3 | No connection-level headers over HTTP/2 | Framework | h2 0.4.21 refuses them on receipt (frame/headers.rs); hyper 1.13.1 strips them on send (proto/h2 strip_connection_headers); edge_link/web.rs strip_hop_by_hop; HTTP/3 is not served | to write: in-process (moqui-host/src/http/serve_tests.rs) |
| v5.0.0-4.2.4 | 3 | Line breaks in HTTP/2 headers are refused | Framework | h2 decodes into http 1.6.0 HeaderName and HeaderValue, which refuse control bytes except tab | to write: in-process (a raw frame in serve_tests.rs) |
| v5.0.0-4.2.5 | 3 | Outgoing URLs and headers stay within what the receiver takes | Gap | inbound limits exist (max-uri-length 8192, max-header-bytes 64 KiB, max-headers 100); not met: moqui-lib/src/http.rs checks header validity but no length; the shell's GET URLs are unbounded (moqui.objToSearch) | to write: in-process |

## V4.3 GraphQL

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-4.3.1 | 2 | GraphQL queries limited by depth, amount or cost | N/A | no GraphQL endpoint (see NOTES on entity REST `dependentLevels`) | - |
| v5.0.0-4.3.2 | 2 | GraphQL introspection off in production | N/A | no GraphQL endpoint | - |

## V4.4 WebSocket

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-4.4.1 | 1 | WebSockets only over TLS | Configuration | TLS listener (a certificate in `runtime/cert` or ACME) or a TLS proxy; pages open `wss` when served over https (`WebrootVue.qvt.js:10670`, `WebrootCall.js:1550`, `WebrootTerminal.js:172`); plain http serves `ws` | V4ApiWebService "v5.0.0-4.4.1: the plain-http address takes no WebSocket upgrade" (a deployment over https; skips otherwise) |
| v5.0.0-4.4.2 | 2 | WebSocket handshake Origin checked against an allowlist | Framework | `moqui-host/src/notws.rs` `origin_allowed` for `/notws`, `/termws` and `/callws` (`notws/rtc.rs` `guest_upgrade`), `*` not counted; `/xmpp-websocket` (off) checks none and reads no cookie | V4ApiWebService "v5.0.0-4.4.2: a /notws upgrade from a foreign Origin is refused, the own origin opens"; V4ApiWebService "v5.0.0-4.4.2: a /notws upgrade from the server's host on #which is refused" |
| v5.0.0-4.4.3 | 2 | Dedicated WebSocket tokens follow session rules | Framework | `/notws`, `/termws` take the session cookie or a login key (`notws.rs` `upgrade`), rechecked each 60 s (map); `/callws` a guest credential of 40 characters, hash kept, 4 hours, rechecked each 30 s (`notws/rtc.rs` `guest_upgrade`; map) | Calls "revoking the link removes its guest, whose credential then works nowhere" |
| v5.0.0-4.4.4 | 2 | WebSocket tokens come from the authenticated HTTPS session | Framework | `/notws` uses the page's own session cookie (`notws.rs` `upgrade`); the `/callws` credential is issued by `joinGuest` after the link token check and never put in a URL (map) | V4ApiWebService "v5.0.0-4.4.4: a /notws upgrade without a signed-in session is refused" |
