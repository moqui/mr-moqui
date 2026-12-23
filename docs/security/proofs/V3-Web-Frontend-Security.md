# V3 Web Frontend Security

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V3 at levels 1 to 3. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V3.1 Web Frontend Security Documentation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.1.1 | 3 | Documented browser security features the apps rely on | Gap | none found in docs/ or the READMEs; only noscript texts (PublicShell.html.fancy, Compose.html.fancy) | - |

## V3.2 Unintended Content Interpretation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.2.1 | 1 | API answers and user files never shown in a page context | Framework | `web/mod.rs` `user_download_headers`, `file_headers`, `send_resource_response`: inert type else `application/octet-stream`, `nosniff`, `default-src 'none'; sandbox`, attachment; DAV the same (SEC-FIL-03 fixed); rich-text images raster only (`service/images.rs`); `/git` file answers not read | Rust `web::tests::a_users_download_has_an_inert_type_and_the_sandbox`; mr-pass Smithy "raw serves a file as plain text or a download, never as a page ...", "a release's file is answered as an inert type with a sandbox ..." |
| v5.0.0-3.2.2 | 1 | Text put in the page as text, never as markup | Application | tools: Vue `{{ }}` and `v-text`, `.html.fancy` escaping, `m-markdown` and `m-html-view` with DOMPurify (`WebrootVue.qvt.js` `sanitize`); the framework's own `v-html` sites sanitize (sampled, not all read) | PASS: mr-pass V3WebFrontend "v5.0.0-3.2.2: the topic island shows a member's display name as text, never markup"; BOSS: mr-boss V3WebFrontend "v5.0.0-3.2.2: Chatter shows a summary as text and a note's markup without its scripts" |
| v5.0.0-3.2.3 | 3 | Page elements cannot replace script variables | Gap | met: every webroot/js file is strict mode, one moqui namespace, nothing set on document; DOMPurify's default clobbering check is on; safe_html.rs strips id; not met: DOMPurify's SANITIZE_NAMED_PROPS is not set; globals start as root.x = root.x or {}, which an element of that id could fill | to write: in-process |

## V3.3 Cookie Setup

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.3.1 | 1 | Cookies are Secure and named `__Host-` or `__Secure-` | Gap | session cookie `__Host-moqui.session` with `Secure` over https only (`user/session.rs` `format_session_cookie`, `cookie_flags`); `moqui.visitor` (`format_visitor_cookie`) and `moqui.device` (`user/device.rs:231`) have no prefix; plain http (the default) sets no `Secure` | - |
| v5.0.0-3.3.2 | 2 | SameSite chosen for each cookie's purpose | Framework | session and visitor `SameSite=Lax` (`session.rs` `cookie_flags`) beside the cross-site GET rule and the Origin check; device `SameSite=Strict` (`device.rs:231`) | V3WebFrontend "v5.0.0-3.3.2: the session cookie is SameSite=Lax"; SecurityDevice "a registration code makes one browser the device, once, with an HttpOnly SameSite=Strict cookie" |
| v5.0.0-3.3.3 | 2 | Cookies named `__Host-` unless meant for other hosts | Gap | only the session cookie, only over https (`SECURE_SESSION_COOKIE_NAME`); `moqui.visitor`, `moqui.device` and every cookie over plain http have none | - |
| v5.0.0-3.3.4 | 2 | Session cookie HttpOnly, its value sent only by Set-Cookie | Framework | `HttpOnly` on session and visitor (`cookie_flags`) and device; the CSRF token is a separate value; session id not written into pages (sampled) | V3WebFrontend "v5.0.0-3.3.4: the session cookie is HttpOnly, out of reach of page scripts" |
| v5.0.0-3.3.5 | 3 | No cookie over the browser's size limit | Framework | all server cookies are short: user/session.rs format_session_cookie (id, generation, MAC), format_visitor_cookie, user/device.rs format_cookie; an app's own Set-Cookie header is not measured | to write: black-box |

## V3.4 Browser Security Mechanism Headers

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.4.1 | 1 | HSTS on every answer, a year, subdomains | Framework | `max-age=31536000; includeSubDomains` (conf `screen-secure`), where each answer leaves the listener (`crates/moqui-host/src/http/serve.rs` `serve_request`, `web/mod.rs` `missing_security_headers`: host routes and refusals too) and on the screen chain (`finish_response`), over https to a host not under `localhost`; an edge or front node passes on the header of the node behind it; https itself is the deployer's; not covered: the HTTP library's own 400 and 431, a listener that serves gRPC alone | Rust `web::tests::an_answer_outside_the_screens_gets_the_security_headers_it_lacks`; V3WebFrontend "v5.0.0-3.4.1: over https every kind of answer keeps browsers on https for a year, subdomains too" (a deployment's) |
| v5.0.0-3.4.2 | 1 | CORS answers only listed origins; wildcard never credentialed | Framework | `web/mod.rs` `refused_origin` (401 before the servlet), `apply_cors` (echoes an allowed origin only; `*` gets no credentials, SEC-WEB-10 fixed); conf `webapp-list/webapp[webroot]@allow-origins` empty | V3WebFrontend "v5.0.0-3.4.2: a foreign origin is 401 with no Access-Control-Allow-Origin (#method)"; V3WebFrontend "v5.0.0-3.4.2: the server's own origin is echoed exactly with credentials, its preflight allowed"; V3WebFrontend "v5.0.0-3.4.2: the server's host on #which is a foreign origin, refused (#method)" |
| v5.0.0-3.4.3 | 2 | Global CSP: object-src and base-uri none, source allowlist | Gap | default `screen-render` CSP is `frame-ancestors 'none'; form-action 'self'` only (`MoquiDefaultConf.xml`): no object-src, base-uri or script allowlist; the apps drop it whole (SEC-CLI-04, deferred) | - |
| v5.0.0-3.4.4 | 2 | nosniff on every answer | Framework | conf `screen-render` `X-Content-Type-Options`, where each answer leaves the listener (`crates/moqui-host/src/http/serve.rs` `serve_request`, `web/mod.rs` `missing_security_headers`: host routes and refusals too) and on the screen chain (`finish_response`); user files set their own; not covered: the HTTP library's own 400 and 431, a listener that serves gRPC alone | V3WebFrontend "v5.0.0-3.4.4: every kind of answer says nosniff, once"; Rust `every_answer_gets_the_security_headers_and_a_nodes_answer_only_its_own` (`http_tests.rs`) |
| v5.0.0-3.4.5 | 2 | A referrer policy keeps URLs from other sites | Configuration | none shipped; a `response-header` of type `screen-render` named `Referrer-Policy` under `webapp-list/webapp[webroot]` sets it; outside links in markdown get `rel="noopener noreferrer"` | V3WebFrontend "v5.0.0-3.4.5: the pages' referrer policy sends no path or query to other sites" (a deployment's; skips in the fixtures profile) |
| v5.0.0-3.4.6 | 2 | CSP frame-ancestors on every answer | Framework | `frame-ancestors 'none'` (conf `screen-render`), where each answer leaves the listener (`crates/moqui-host/src/http/serve.rs` `serve_request`, `web/mod.rs` `missing_security_headers`: host routes and refusals too) and on the screen chain (`finish_response`); an answer with a policy of its own that names none (a user's file) gets `frame-ancestors 'self'` (`frame_ancestors_of_own_policy`); a 304 has none, so the stored page keeps its policy | V3WebFrontend "v5.0.0-3.4.6: every kind of answer names who may frame it"; Rust `web::tests::a_sandboxed_file_says_who_may_frame_it` |
| v5.0.0-3.4.7 | 3 | CSP names where violations are reported | Gap | no report-uri, report-to or Reporting-Endpoints anywhere; default policy in MoquiDefaultConf.xml (screen-render) | - |
| v5.0.0-3.4.8 | 3 | Pages are cut off from windows of other origins (COOP) | Gap | met: `same-origin-allow-popups` (conf `screen-render`), where each answer leaves the listener (`crates/moqui-host/src/http/serve.rs` `serve_request`, `web/mod.rs` `missing_security_headers`: host routes and refusals too) and on the screen chain (`finish_response`); not met, on purpose: the sign-in steps (`/Login`, `/sso`, `/oauth`) send none, since a window of an application that opened one to sign its user in (an MCP client, a mail account's sign-in) waits for its answer (`sign_in_path`) | V3WebFrontend "v5.0.0-3.4.8: a page is cut off from the windows of other sites, but for the steps of a sign-in" (part) |

## V3.5 Browser Origin Separation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.5.1 | 1 | Cross-origin calls to sensitive functions need forgery proof | Framework | `screen/render.rs` `csrf_rejected` (token on POST, PUT, PATCH, DELETE, constant time; `@require-session-token` true); `screen/mod.rs` `serve_at_to` answers 401 to a foreign `Origin` on any method; header logins skip only the token | V3WebFrontend "v5.0.0-3.5.1: a POST changes data only with the session's anti-forgery token (csrf: #csrf)"; V3WebFrontend "v5.0.0-3.5.1: an entity REST POST without the session token is refused and creates nothing"; PASS: mr-pass V3WebFrontend "v5.0.0-3.5.1: a PASS settings form saves only with the session's anti-forgery token", "v5.0.0-3.5.1: the authority API refuses a cookie-borne form post without the token header" |
| v5.0.0-3.5.2 | 1 | Preflight-based defence not passed by simple requests | Framework | relies on no preflight: the token check and `refused_origin` (`screen/mod.rs` `serve_at_to`) apply whatever the content type | V3WebFrontend "v5.0.0-3.5.2: a form POST from a foreign origin is refused before it is read, the own origin's is not"; V3WebFrontend "v5.0.0-3.4.2: a foreign origin is 401 with no Access-Control-Allow-Origin (#method)" |
| v5.0.0-3.5.3 | 1 | No sensitive actions on GET, HEAD or OPTIONS | Gap | cross-site GET of an acting transition 403 (`render.rs` `cross_site_write`, `web::started_by_another_site`), GET with URL parameters 400 (`insecure_transition`); a same-origin GET with none still runs it, as an `<img>` in rich text does (SEC-CLI-82); only `Sec-Fetch-Site` is read | - |
| v5.0.0-3.5.4 | 2 | Separate applications on separate host names | Configuration | a `root-screen` per `host` with `framework-routes="refuse"`, a `public-site` `host` (map); by default every app shares one origin; SEC-RTE-11 (restricted host serves some framework paths); SEC-CLI-81 for the apps | V3WebFrontend "v5.0.0-3.5.4: another application's host serves none of the framework's apps; cookies stay per host" (needs --param siteUrl) |
| v5.0.0-3.5.5 | 2 | postMessage from untrusted origins or malformed dropped | Framework | `js/MoquiLib.js` email OAuth `onMessage` (origin, source, `type`, `signInId`); `js/WebrootAssistSandbox.js` `onPort` (parent source, nonce); Assist canvas over a `MessageChannel` port | V3WebFrontend "v5.0.0-3.5.5: postMessage from another origin or window, or malformed, is dropped" |
| v5.0.0-3.5.6 | 3 | No JSONP | Framework | no JSONP or callback wrapper in crates, components or docs (search) | to write: black-box |
| v5.0.0-3.5.7 | 3 | Script files carry no signed-in data | Framework | script answers hold code only: screen/statics.rs (no actions, no request data), screen/qvue_bundle.rs, static /js; SameSite=Lax keeps cross-site script loads anonymous | to write: black-box |
| v5.0.0-3.5.8 | 3 | Other sites cannot embed signed-in resources | Gap | met in part: SameSite=Lax cookies are not sent on cross-site subresource loads; Sec-Fetch is checked for writes (web/mod.rs get_write_refused); not met: no Cross-Origin-Resource-Policy; reads do not check Sec-Fetch; a sibling subdomain is same-site | to write: black-box |

## V3.6 External Resource Integrity

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.6.1 | 3 | Outside scripts and styles only when pinned and hashed | Framework | libraries are self-hosted in webroot/libs (MANIFEST.json); no outside script, style or font URL in the base components (search; map tile and style providers not checked) | V3WebFrontend "v5.0.0-3.7.1: pages embed no plugin; the shell runs on supported Vue 3 and Quasar 2" |

## V3.7 Other Browser Security Considerations

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.7.1 | 2 | Only supported, current client-side technologies | Framework | Vue 3, Quasar and the rest of `webroot/libs` (`MANIFEST.json`, `build/libs/refresh.mjs`); no plugin content | V3WebFrontend "v5.0.0-3.7.1: pages embed no plugin; the shell runs on supported Vue 3 and Quasar 2" |
| v5.0.0-3.7.2 | 2 | Off-site automatic redirects only to allowlisted hosts | Framework | `web/mod.rs` `is_same_origin_redirect` (Login and `/sso` `returnTo`); `render.rs` `http_redirect_location` cuts an absolute redirect to its path while `@http-host` is empty (with it set an app's own absolute redirect goes as written: builder's); SSO targets from `AuthFlow` rows, `@app-redirect-uris` | V3WebFrontend "v5.0.0-3.7.2: the sign-in follows a returnTo on the site and never one off it"; V3WebFrontend "v5.0.0-3.7.2: the sign-in does not redirect to an off-site Referer"; V3WebFrontend "v5.0.0-3.7.2: the sign-in does not redirect off the site under a forged Host"; PASS: mr-pass V3WebFrontend "v5.0.0-3.7.2: PASS's sign-in follows a returnTo on the site, never one off it" |
| v5.0.0-3.7.3 | 3 | Ask before leaving for an outside site | Gap | only Assist asks, for a link that carries data (WebrootAssist.js externalCarries); other outside links open in a new tab with noopener and no notice (WebrootVue.qvt.js link renderer) | - |
| v5.0.0-3.7.4 | 3 | Domain is on the browsers' HSTS preload list | Configuration | the deployer's domain and submission; header: conf `response-header` `screen-secure` `Strict-Transport-Security`, a year with `includeSubDomains` as shipped; preload also needs `preload` | to write: black-box (a deployment's check) |
| v5.0.0-3.7.5 | 3 | Acts as documented when a browser lacks a feature | Gap | noscript messages and a few isSecureContext checks only; nothing documented to follow (3.1.1) | - |
