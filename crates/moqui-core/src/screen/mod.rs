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

//! The screen facade: definitions, the URL walk, and rendering.
//!
//! `definition` parses a screen, `cache` holds parsed screens and the `screen-facade` conf,
//! `url` resolves a path against the tree, and `render` runs actions and sends the response.
//! `dispatch` holds the Rust bodies for the `rest.xml` transitions. Widgets are slice 2.

pub mod agent_tools;
pub mod agent_words;
pub(crate) mod aggregate;
mod cache;
pub(crate) mod comms_roots;
pub(crate) mod custom_fields;
mod custom_fields_widget;
pub(crate) mod db_form;
pub(crate) mod defaults;
// the form a DbForm makes, for the Dev AIDE's "Convert to site extension" (plans/archive/design-dev-aide.md 7.2)
pub use db_form::{db_form_xml, AsOf as DbFormAsOf};
mod definition;
mod dispatch;
pub mod ext;
pub mod form;
mod frame;
pub mod gate;
pub mod generate;
pub mod home_widgets;
pub(crate) mod html_text;
pub mod index;
pub mod info;
pub(crate) mod list_rows;
pub(crate) mod menu;
pub mod overlay;
pub(crate) mod page_values;
pub(crate) mod pdf;
mod public_site;
mod qvue_bundle;
pub mod reads;
pub use public_site::hosts as public_site_hosts;
pub use public_site::is_site_host as is_public_site_host;
pub use public_site::screen_path_names;
pub use public_site::site_ids as public_site_ids;
mod render;
mod root_parameters;
pub(crate) mod saved_finds;
pub(crate) mod scan;
mod schema;
mod screen_test;
pub mod shell;
pub(crate) mod sri;
pub mod stamp;
pub mod static_ast;
pub mod static_files;
pub mod statics;
pub(crate) mod suites;
pub mod token_route;
pub(crate) mod tree;
mod url;
pub(crate) mod urls;
pub mod vue_check;
#[cfg(feature = "xlsx")]
pub(crate) mod xlsx;
#[cfg(not(feature = "xlsx"))]
#[path = "xlsx_off.rs"]
pub(crate) mod xlsx;
/// The xlsx workbook, for a table written outside a screen render (the Tools data grid's export); in a build without
/// the `xlsx` feature its `to_bytes` reports that xlsx is not built in.
pub use xlsx::{CellHints, XlsxBook};

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use moqui_lib::object::Value;

use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::service;
use crate::user;
use crate::web::{self, WebRequest, WebResponse};

pub use agent_tools::{AgentSkill, AgentTool};
pub use cache::{canonical_render_mode, ConfScreen, ScreenConf, ScreenFacade, TextOutput};
pub use definition::{
    client_context_names, extended_screens, screen_extend_path, Actions, Authentication, Condition, FormDef, Implicit,
    ParameterDef, ResponseDef, ResponseKind, ScreenDef, SectionDef, SectionKind, Subscreens, SubscreensItem,
    TransitionDef, TreeDef, WebSettings, XmlFragment,
};
pub use frame::PAGE_PATH_HEADER;
pub use gate::{
    agent_render, clear_transition_observer, current_origin, held_write_hash, install_transition_observer,
    interactive_request, HeldWrite, InteractiveRequest, RenderOptions, RenderOrigin, TransitionGate,
    TransitionObserver, TransitionOutcome,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use pdf::pdf_test_lock;
pub use pdf::{
    clear_pdf_engine, install_pdf_engine, install_pdf_unavailable, pdf_engine_installed, remove_pdf_engine, PdfEngine,
    PdfLibrary, PdfPage, PdfPageRange, PdfPreview, PdfPreviewRequest, PdfRenderer, PdfStop, PDFJS_LOCATION,
    PDFJS_WORKER_LOCATION, PDF_UNAVAILABLE, PREVIEW_UNSUPPORTED,
};
pub(crate) use render::{active_depth, proposed_running};
pub use render::{
    make_render, save_screen_last_info, send_redirect_and_stop_render, with_current_render, RenderOutput, RenderState,
    ScreenRender,
};
pub use root_parameters::PAGE_PARAMETERS_HEADER;
pub use screen_test::{ScreenTest, ScreenTestRender, ScreenTestStats, TestRender};
pub use sri::encode_html;
pub use suites::SUITE_HEADER;
pub use url::{encode_path_name, parse_last_standalone, resolve_screen_path, ScreenUrlInfo};
pub use urls::{PathDecision, PathRefusal};

/// The default root screen, `webroot.xml`.
pub const ROOT_SCREEN: &str = "component://webroot/screen/webroot.xml";

/// What marks a request the page makes because of an act of Assist's in it (js/WebrootAssistAct.js; docs/ai/Assist.md
/// "The user's page"): it runs in a read fence that nothing it calls lifts. The answer carries it too, as `read`, or
/// `refused` when the request tried to write.
pub const ASSIST_ACT_HEADER: &str = "X-Moqui-Assist-Act";

/// Where a path landed.
#[derive(Clone, Debug)]
pub struct ScreenHit {
    pub transition: Option<String>,
    pub extra: Vec<String>,
    /// Screen file names from the root, joined with `/`.
    pub screen: String,
    /// The location of the last screen of the path (the one a transition belongs to).
    pub location: String,
}

/// Handle one request. The root screen is the `webroot` webapp's `root-screen` for the Host header.
/// `.*` is the fallback, which is `webroot.xml` in the default conf.
pub fn serve(factory: &Arc<ExecutionContextFactory>, request: WebRequest) -> WebResponse {
    serve_to(factory, request, None)
}

/// [`serve`] with a sink for a response sent as it is written (docs/ui/Screen-Output.md): an html or text render, or a
/// web script, past the conf's `stream-threshold` sends its head and body to `sink` while it runs, and the returned
/// response is then only what the request ended with, which the caller does not send. A smaller one is returned whole,
/// and the sink gets nothing.
pub fn serve_to(
    factory: &Arc<ExecutionContextFactory>,
    request: WebRequest,
    sink: Option<Box<dyn web::stream::OutputSink>>,
) -> WebResponse {
    let host = request.header("host").unwrap_or("");
    let root = match root_for_request(factory, host, "webroot", &request.path) {
        Ok(root) => root,
        Err(err) => return web::early_error(factory, &request, 500, err.message()),
    };
    serve_at_to(factory, request, &root, sink)
}

/// The root screen `path` is served under on `host` in webapp `webapp_name`: the host's `root-screen`
/// ([`info::root_for_host`]), or the default root for a path the host's root leaves to it ([`root_for_path`]).
///
/// # Errors
///
/// As [`info::root_for_host`].
pub fn root_for_request(
    factory: &ExecutionContextFactory,
    host: &str,
    webapp_name: &str,
    path: &str,
) -> Result<String, Error> {
    info::root_for_host(factory, host, webapp_name).map(|root| root_for_path(factory, &root, path))
}

/// The root a request is served under on a host whose root screen is `root` (plans/archive/Edge-Node2.md §4.2): the host's
/// root, or the default root ([`info::default_root`], `webroot.xml`) for a first path name the host's root does not
/// have, a subscreen, transition or file: a shared static file (`/js`, `/css`, `/libs`, `/images`) on any host, and
/// any name with `framework-routes="include"`.
fn root_for_path(factory: &ExecutionContextFactory, root: &info::HostRoot, path: &str) -> String {
    if root.fallback {
        return root.location.clone();
    }
    let names = public_site::screen_path_names(path);
    let Some(first) = names.first() else {
        return root.location.clone();
    };
    // `//name` is a sparse search of the tree, not a path: never a shared static file
    let shared = !path.starts_with("//") && public_site::is_static_route(first);
    if !(shared || root.framework_routes == info::FrameworkRoutes::Include) || root_has(factory, &root.location, &names)
    {
        return root.location.clone();
    }
    info::default_root(factory)
}

/// Whether the screen at `location` has the first of `names`: a subscreen or transition (with or without a render-mode
/// extension), a file under its directory, or a walk it leaves to itself (a no-sub-path subscreen, an extra path). A
/// screen that does not load counts as having it, so the walk reports the error.
fn root_has(factory: &ExecutionContextFactory, location: &str, names: &[String]) -> bool {
    let facade = ScreenFacade::of(factory);
    let Ok(def) = facade.screen_def(factory, location) else {
        return true;
    };
    let Some(first) = names.first() else {
        return true;
    };
    let before_dot = first
        .split_once('.')
        .map(|(before, _)| before)
        .filter(|before| !before.is_empty());
    let named = |name: &str| def.subscreens.get(name).is_some() || def.has_transition(name);
    named(first)
        || before_dot.is_some_and(named)
        || def.allow_extra_path
        || def.subscreens.items.iter().any(|item| item.no_sub_path)
        || static_files::file_under(factory, &facade, location, names).is_some()
}

/// Handle one request whose root screen is `root`.
pub fn serve_at(factory: &Arc<ExecutionContextFactory>, request: WebRequest, root: &str) -> WebResponse {
    serve_at_to(factory, request, root, None)
}

/// [`serve_at`] with a sink, as [`serve_to`].
pub fn serve_at_to(
    factory: &Arc<ExecutionContextFactory>,
    mut request: WebRequest,
    root: &str,
    sink: Option<Box<dyn web::stream::OutputSink>>,
) -> WebResponse {
    // the request owns its spooled uploads: they go when it ends, whatever still holds a copy (a script's object that
    // waits for a collector, a value kept in the context)
    let _uploads = web::multipart::ReleaseAtEnd(request.multipart.clone());
    if request.body.len() > web::body_limit(&request) {
        return web::early_error(
            factory,
            &request,
            413,
            &format!("request body is larger than {} bytes", web::body_limit(&request)),
        );
    }
    if let Some(origin) = web::refused_origin(factory, &request) {
        crate::security_events::note_refusal(
            crate::security_events::REFUSED_ORIGIN,
            &web::client_ip(&request),
            &format!(
                "origin {origin}, {} {}",
                request.method,
                token_route::redact(factory, &request.path)
            ),
        );
        return web::early_error(factory, &request, 401, "Origin not allowed");
    }
    if request.method.eq_ignore_ascii_case("options") {
        let mut answer = WebResponse::new(204, Vec::new());
        if let Some(allowed) = options_allowed(factory, &request, root) {
            answer.headers.push(("Allow".to_string(), allowed.join(", ")));
        }
        return web::finish_response(factory, &request, answer, true);
    }
    let parsed = match web::parse_body(&request) {
        Ok(parsed) => parsed,
        Err(web::BodyError::TooLarge) => return web::early_error(factory, &request, 413, "request body is too large"),
        Err(web::BodyError::Multipart(message)) => return web::early_error(factory, &request, 400, &message),
        Err(web::BodyError::Executable(name)) => {
            return web::early_error(
                factory,
                &request,
                415,
                &format!("Executable file {name} upload not allowed"),
            )
        }
    };
    // A request-pool worker already entered a fresh context for this job. Direct callers get one here.
    let context = (!crate::context::ExecutionContext::is_entered()).then(|| factory.new_context());
    let _entered = context.as_ref().map(|context| context.enter());
    // The page's trace id, which its later requests send as X-Moqui-Page-Trace: each of them is a trace of its own
    // that names the page's, so a browser session is not one trace.
    crate::context::ExecutionContext::with_current(|context| {
        context.shared_map().insert(
            "telemetryPageTraceId".into(),
            Value::string(
                crate::telemetry::capture()
                    .map(|trace| trace.trace_id.to_string())
                    .unwrap_or_default(),
            ),
        );
    });
    let mut parameters = parsed.parameters;
    // Files fill names the query and the form body left empty. `multiPartParameters` stays the file map.
    web::overlay_multipart(&mut parameters, &parsed.multipart);
    let page_values = page_values::take(&mut parameters, &request.query);
    // The raw body, for a web script's request (a proxy sends it on), without a copy.
    let body = bytes::Bytes::from(std::mem::take(&mut request.body));
    let request = Arc::new(request);
    let response = match handle(
        factory,
        &request,
        body,
        root,
        &parameters,
        &parsed.multipart,
        parsed.json_list.as_deref(),
        page_values,
        sink,
    ) {
        Ok(response) => response,
        Err(err) => web::json_error_of(&err),
    };
    web::finish_response(factory, &request, response, false)
}

/// The methods of the screen, transition or file an OPTIONS asks about, found as a request for it would find it and with
/// nothing of it run. None where the screens do not answer the path (a script's servlet, a token route, whose token only
/// a request checks) and for one a request would be told is not there.
fn options_allowed(factory: &Arc<ExecutionContextFactory>, request: &WebRequest, root: &str) -> Option<Vec<String>> {
    let context = (!crate::context::ExecutionContext::is_entered()).then(|| factory.new_context());
    let _entered = context.as_ref().map(|context| context.enter());
    let screens = factory
        .webapp_scripts()
        .match_servlet(&request.path)
        .is_some_and(|found| matches!(found.servlet.handler, crate::web::servlet::Handler::Screen));
    if !screens
        || token_route::find(factory, &request.path).is_some()
        || public_site::refuses_framework_route(factory, request, false)
    {
        return None;
    }
    let site = public_site::resolve(factory, request).ok()?;
    let (root, path) = site
        .as_ref()
        .map_or((root, request.path.as_str()), |site| (&site.root, &site.path));
    render::allowed_methods(factory, root, path)
}

#[allow(clippy::too_many_arguments)]
fn handle(
    factory: &Arc<ExecutionContextFactory>,
    request: &Arc<WebRequest>,
    body: bytes::Bytes,
    root: &str,
    parameters: &BTreeMap<String, Value>,
    multipart: &BTreeMap<String, Value>,
    json_list: Option<&[Value]>,
    page_values: Vec<(String, String)>,
    sink: Option<Box<dyn web::stream::OutputSink>>,
) -> Result<WebResponse, Error> {
    // a page looking for changes leaves nothing behind (watch/check.rs), in its session either
    let _check = crate::watch::check::begin(request);
    let session_cookie = web::session_cookie_of(request);
    let visitor_cookie = web::visitor_cookie_of(request);
    let presented = session_cookie
        .as_deref()
        .map(user::verify_session_cookie)
        .transpose()?
        .flatten();
    // a visit this request starts (at the bind, or at a login on a session that put it off) records the request
    // with a token route's token left out of its initialRequest and initialReferrer, as out of the request log, and of
    // the address of a private page its path alone, since its query may name a room or a meeting
    let mut visit_request = web::visit_request(request);
    let private = crate::telemetry::private_path::private_paths(factory);
    for url in [&mut visit_request.url, &mut visit_request.referrer] {
        if let std::borrow::Cow::Owned(redacted) = token_route::redact(factory, url) {
            *url = redacted;
        }
        if private.matches(url) {
            url.truncate(url.find(['?', '#']).unwrap_or(url.len()));
        }
    }
    let _visit_request = user::session::VisitRequestGuard::set(visit_request);
    // A static file under a screen (css, js, an image) is content, not a visit: it starts no Visitor or Visit.
    let just_content =
        ScreenUrlInfo::parse(factory, root, &request.path, 0).is_ok_and(|info| info.file_resource.is_some());
    let _no_visit = user::session::NoVisitGuard::set(just_content);
    let _watched = crate::watch::begin_request(request, factory.entity().as_ref());
    // what the request decides about its session (a screen may decline one), from before the bind
    let _request_session = user::session::RequestSessionScope::begin();
    let Some(guard) = user::session::bind_request(
        factory,
        session_cookie.as_deref(),
        visitor_cookie.as_deref(),
        request.https,
        user::session::Asked {
            at: request.arrived_at,
            what: &format!(
                "{} {}?{}",
                request.method,
                request.path,
                request.raw_query.as_deref().unwrap_or("")
            ),
        },
    )?
    else {
        return Ok(sent_again(request));
    };
    let token_before = peek_token();
    if let Err(err) = user::session::remember_client_ip(&web::client_ip(request)) {
        let mut response = web::json_error_of(&err);
        stamp_http_log(&mut response);
        return Ok(response);
    }
    // A registered shared device (user/device.rs): its request runs as its display account, only within its route
    // group, and the web session never holds that identity. A device that is no more is refused here, whatever it asks.
    let mut device = match user::device::begin_request(request) {
        Ok(user::device::DeviceRequest::None) => None,
        Ok(user::device::DeviceRequest::Active(device)) => Some(device),
        Ok(user::device::DeviceRequest::Refused(refusal)) => {
            // a browser's page (a wall display) gets a plain page it can show, an API client the JSON error
            let status = refusal.status();
            let mut response = if takes_html(request) {
                device_page(status, refusal.page_text())
            } else {
                web::json_error(status, refusal.message())
            };
            if status == 503 {
                response
                    .headers
                    .push(("Retry-After".to_string(), user::device::RETRY_AFTER_SECONDS.to_string()));
            }
            if refusal.ends_cookie() {
                response
                    .headers
                    .push(("Set-Cookie".to_string(), user::device::expired_cookie(request.https)));
            }
            stamp_http_log(&mut response);
            // a refused request carries no session cookie: one made for it now is never seen again
            if user::session::session_made_for_request() {
                user::session::discard_bound_session();
            }
            return Ok(response);
        }
        Err(err) => {
            let mut response = web::json_error_of(&err);
            stamp_http_log(&mut response);
            if user::session::session_made_for_request() {
                user::session::discard_bound_session();
            }
            return Ok(response);
        }
    };
    // What the last response saved for this request sits under the request's own parameters.
    // A look of a page is not the request they are for: it is to answer what the page was answered.
    let (saved, error_parameters) = if crate::watch::check::checking() {
        Default::default()
    } else {
        (
            user::session::take_saved_parameters(),
            user::session::take_error_parameters(),
        )
    };
    // the inputs of a refused form make an answer another one only where it asks for them (`web::saved_for_page`)
    let once = !saved.is_empty();
    let own = parameters;
    let mut saved_names: std::collections::BTreeSet<String> =
        saved.keys().filter(|name| !own.contains_key(*name)).cloned().collect();
    let merged;
    // the parameter a device's registration fixed (a wall display's playlist) is the request's, whatever was sent
    let fixed = device.as_ref().and_then(|device| device.scope().parameter.clone());
    let parameters = if saved.is_empty() && fixed.is_none() {
        parameters
    } else {
        let mut all: BTreeMap<String, Value> = saved
            .into_iter()
            .map(|(name, value)| (name, Value::String(value)))
            .collect();
        all.extend(parameters.iter().map(|(name, value)| (name.clone(), value.clone())));
        if let Some((name, value)) = fixed {
            saved_names.remove(&name);
            all.insert(name, Value::String(value));
        }
        merged = all;
        &merged
    };
    let _web = web::install(parameters.clone());
    if let Some(sink) = sink {
        web::stream::offer(sink);
    }
    web::set_multipart(multipart.clone());
    web::set_page_values(page_values);
    web::set_once(once);
    web::set_saved_names(saved_names);
    web::set_error_parameters(error_parameters);
    web::set_host(request.header("host").unwrap_or(""));
    web::set_request_info(request);
    web::set_request_locale(request.header("accept-language"));
    web::set_request(Arc::clone(request), body);
    // a vault screen's request, which the /qapps page tells its client (vault screens' policy, web/vault_policy.rs)
    if web::vault_policy::is_vault_request(factory, request.header("host").unwrap_or(""), &request.path) {
        web::set_attribute(web::vault_policy::DOCUMENT_ATTRIBUTE, Some(Value::Bool(true)));
    }
    // a device's request reads no key, Basic credentials or login parameters: its credential is its only authority
    let (login_error, header_authenticated) = match &device {
        Some(_) => (None, false),
        None => authenticate(request, own)?,
    };
    // a presenter's content tab (plans/archive/Assist-Presenter.md §2.3, D22): every request of its web session runs in
    // the read fence, so whatever its account's groups allow, it writes nothing and reaches nothing outside
    let mark = user::session::presenter_mark().filter(|mark| user::mark_only_reads(mark));
    // a picture of a page as its user (docs/ai/Assist.md, "Screenshots") shows what their agents may see, and only now
    let _picture = match mark.as_deref().filter(|mark| user::session::is_picture(mark)) {
        Some(mark) => match picture_narrowing(mark) {
            Ok(narrowed) => Some(narrowed),
            Err(err) => {
                let mut response = web::json_error(401, err.message());
                stamp_http_log(&mut response);
                return Ok(response);
            }
        },
        None => None,
    };
    let _presenter_fence = mark.map(|mark| {
        let label = format!("presenter {mark}");
        // a picture only loads its page, so nothing it calls has a write of its own to make
        if user::session::is_picture(&mark) {
            crate::entity::fence::enter_firm(label)
        } else {
            crate::entity::fence::enter(label)
        }
    });
    // what the page asks because of an act of Assist's in it (js/WebrootAssistAct.js marks it): Assist never writes from
    // the user's own page, so the request may only read, whatever the page meant by it
    let assist_act = request
        .header(ASSIST_ACT_HEADER)
        .is_some_and(|mark| !mark.is_empty())
        .then(|| crate::entity::fence::enter_firm("an act of Assist in the user's page"));
    // A session that did not come with the request was made for it, and its token was never sent to the client.
    let new_session = user::session::session_is_new(presented.as_deref());
    let scripts = factory.webapp_scripts();
    // As Java's `ExecutionContextImpl.destroy`, the after-request actions run however the request ended, and before
    // the session work ends.
    let end = EndRequest::armed();
    // A response sent as it is written gets its session's cookies and token, and the conf's headers, when its head
    // goes (web::stream); what the end of the request decides about the session is decided then, from the head.
    let decided: Rc<Cell<Option<SessionChoice>>> = Rc::default();
    web::stream::on_head(head_hook(HeadParts {
        factory: Arc::clone(factory),
        request: Arc::clone(request),
        cookies: guard.cookies(),
        presented: presented.clone(),
        visitor_cookie: visitor_cookie.clone(),
        token_before: token_before.clone(),
        new_session,
        decided: Rc::clone(&decided),
    }));
    let outcome = run_request(
        factory,
        &scripts,
        request,
        root,
        parameters,
        json_list,
        login_error,
        (header_authenticated, new_session),
    );
    if scripts.has_listeners() {
        scripts.fire("requestDestroyed", Value::Null);
    }
    scripts.run_actions_logged("after-request", parameters);
    let committed = web::stream::committed();
    let choice = match decided.get() {
        Some(choice) => choice,
        None => session_choice(
            new_session,
            matches!(&outcome, Ok(response) if web::is_public(response)),
        )?,
    };
    if choice.declined {
        user::session::take_back_request_visit();
    }
    if !choice.declined && !choice.discard {
        user::session::end_over_max_per_user();
    }
    if choice.discard {
        user::session::discard_bound_session();
    }
    let finished = end.finish();
    if committed {
        // the client has the head; the body ends once the session work is done, abnormally when the request failed
        if let Err(err) = &outcome {
            web::stream::abort(&format!("the request failed after its response began: {err}"));
        }
        if let Err(err) = finished {
            tracing::error!("Error ending the session work of a request whose response was sent: {err}");
        }
        web::stream::finish();
        drop(device);
        drop(guard);
        return outcome;
    }
    let response = match finished {
        Err(err) if !web::output_sent() && outcome.is_ok() => web::json_error_of(&err),
        // the page of a check that may not write failed for that, which is no error of it
        _ if outcome.is_err() && crate::watch::check::refused() => WebResponse::new(200, Vec::new()),
        _ => outcome?,
    };
    // so that the page can tell Assist that its act would have written
    let mut response = response;
    if crate::watch::check::refused() {
        let named = |name: &str| name.eq_ignore_ascii_case(crate::watch::WATCHED_HEADER);
        response.headers.retain(|(name, _)| !named(name));
        if response.status >= 500 {
            response = WebResponse::new(200, Vec::new());
        }
        let refused = (crate::watch::WATCHED_HEADER.to_string(), "refused".to_string());
        response.headers.push(refused);
    }
    if let Some(fence) = assist_act {
        let found = if fence.violations().is_empty() {
            "read"
        } else {
            "refused"
        };
        response
            .headers
            .push((ASSIST_ACT_HEADER.to_string(), found.to_string()));
    }
    let mut response = if choice.discard || choice.declined {
        response
    } else {
        let mut response = response;
        attach_session(
            &mut response,
            guard.cookies(),
            presented.as_deref(),
            visitor_cookie.as_deref(),
            token_before.as_deref(),
        )?;
        response
    };
    // a device's daily new secret goes on a response that reaches its browser with the header (this one, not streamed,
    // not one a shared cache may keep), else it is not made: a browser that misses it is stopped as a copy (user/device.rs)
    if let Some(device) = device.as_mut().filter(|_| !web::is_public(&response)) {
        match device.rotate() {
            Ok(Some(cookie)) => response.headers.push(("Set-Cookie".to_string(), cookie)),
            Ok(None) => {}
            Err(err) => tracing::error!(
                "Shared device {}: its secret was not replaced: {err}",
                device.scope().device_id
            ),
        }
    }
    not_modified(request, &mut response);
    // the preferences this request set, for the page to apply at once (docs/ui/Qvt-Client.md, Preferences)
    let changed = web::take_changed_preferences();
    if !changed.is_empty() {
        response
            .headers
            .push(("X-Moqui-Preferences".to_string(), web::preferences_header(&changed)));
    }
    stamp_http_log(&mut response);
    drop(device);
    drop(guard);
    Ok(response)
}

/// The request after its user is known: the `before-request` actions, then the servlet the path maps to, through the
/// filters on the path. A `before-request` failure fails the request, as its actions may be a check.
#[allow(clippy::too_many_arguments)]
fn run_request(
    factory: &Arc<ExecutionContextFactory>,
    scripts: &crate::web::servlet::WebappScripts,
    request: &Arc<WebRequest>,
    root: &str,
    parameters: &BTreeMap<String, Value>,
    json_list: Option<&[Value]>,
    login_error: Option<String>,
    flags: (bool, bool),
) -> Result<WebResponse, Error> {
    if scripts.has_listeners() {
        scripts.fire("requestInitialized", Value::Null);
    }
    // a restricted host (a site's theme preview host) serves its site and static files, no framework route or servlet
    // (F87); the refusal makes no session
    let servlet_route = scripts
        .match_servlet(&request.path)
        .is_some_and(|found| !matches!(found.servlet.handler, crate::web::servlet::Handler::Screen));
    if public_site::refuses_framework_route(factory, request, servlet_route) {
        user::session::decline_session();
        return Ok(web::json_error(404, "Not found"));
    }
    if let Some(refused) = refused_file(factory, request, root, parameters) {
        return Ok(refused);
    }
    scripts.run_actions("before-request", parameters)?;
    let Some(found) = scripts.match_servlet(&request.path) else {
        return Ok(web::json_error(404, "Not found"));
    };
    let filters = scripts.filters_for(&request.path);
    // a screen with no filter decides for itself (`redirect_to_https`), as some take plain http
    if matches!(found.servlet.handler, crate::web::servlet::Handler::Script(_)) || !filters.is_empty() {
        if let Some(refused) = render::script_over_http(factory, request) {
            user::session::decline_session();
            return Ok(refused);
        }
    }
    web::set_servlet_match(&found.servlet_path, found.path_info.as_deref());
    if !filters.is_empty() {
        // a filter sees and may change the servlet's whole response
        web::stream::withdraw();
    }
    if filters.is_empty() {
        return serve_servlet(
            factory,
            &found,
            request,
            root,
            parameters,
            json_list,
            login_error.as_deref(),
            flags,
        );
    }
    // The servlet at the end of the chain runs from inside the last filter's script, so it takes what it needs along.
    let (factory, request, root) = (Arc::clone(factory), Arc::clone(request), root.to_string());
    let (parameters, json_list) = (parameters.clone(), json_list.map(<[Value]>::to_vec));
    crate::web::servlet::run_chain(
        filters,
        Box::new(move || {
            let response = serve_servlet(
                &factory,
                &found,
                &request,
                &root,
                &parameters,
                json_list.as_deref(),
                login_error.as_deref(),
                flags,
            )?;
            web::put_response(response);
            Ok(())
        }),
    )?;
    Ok(web::take_response())
}

/// One servlet's response: the screens (`MoquiServlet`), a screen as PDF (`MoquiFopServlet`), or a script's.
#[allow(clippy::too_many_arguments)]
fn serve_servlet(
    factory: &Arc<ExecutionContextFactory>,
    found: &crate::web::servlet::Match,
    request: &WebRequest,
    root: &str,
    parameters: &BTreeMap<String, Value>,
    json_list: Option<&[Value]>,
    login_error: Option<&str>,
    flags: (bool, bool),
) -> Result<WebResponse, Error> {
    use crate::web::servlet::Handler;
    // `tokenRoute` is the token route's own ([`token_route::dispatch`], which calls the screens without this): one a
    // request sends (a JSON object parameter) never reaches a screen as the route's, `/PublicShell`'s base path and
    // context among them (SEC-RTE-18)
    let unbound;
    let parameters = if parameters.contains_key(token_route::ROUTE_PARAMETER) {
        let mut without = parameters.clone();
        without.remove(token_route::ROUTE_PARAMETER);
        unbound = without;
        &unbound
    } else {
        parameters
    };
    user::session::note_page(!matches!(found.servlet.handler, Handler::Script(_)));
    match &found.servlet.handler {
        Handler::Screen => dispatch_request(factory, request, root, parameters, json_list, login_error, flags, None),
        Handler::Fop => {
            let path = found.path_info.as_deref().unwrap_or("");
            dispatch_request(
                factory,
                request,
                root,
                parameters,
                json_list,
                login_error,
                flags,
                Some(path),
            )
        }
        Handler::Script(location) => {
            // a script servlet is in no route group: a shared device's request never runs one
            if let Some(scope) = user::device::current_scope() {
                return Ok(web::json_error_of(&user::device::refused_route(&scope)));
            }
            // a script's writer commits as a servlet's does: when its buffer fills, or at `flushBuffer`
            web::stream::arm(ScreenFacade::of(factory).conf().stream_threshold);
            match crate::script::invoke_web_handler(location, "servlet", found.servlet.data()) {
                Ok(()) => Ok(web::take_response()),
                Err(err) => {
                    let status = web::status_for(&err);
                    if status >= 500 {
                        tracing::error!("Error in servlet {} ({location}): {err}", found.servlet.name);
                    }
                    if web::stream::committed() {
                        web::stream::abort(&web::error_text(status, &err));
                        return Ok(WebResponse::new(status, Vec::new()));
                    }
                    let asked = service::asked_for_sign_in();
                    web::clear_output();
                    let mut answer = web::json_error(status, &web::error_text(status, &err));
                    service::keep_asking(&mut answer.headers, asked);
                    Ok(answer)
                }
            }
        }
    }
}

/// The HTTP log's session, visitor, and username, and whether the answer is a static file. Read before the session guard
/// drops.
fn stamp_http_log(response: &mut WebResponse) {
    let user::HttpLogIdentity {
        session_id: session,
        visitor_id,
        username: remote_user,
    } = user::http_log_identity();
    let mut attributes = crate::entity::document::Document::default();
    for key in ["type", "name", "action", "sub_type", "slow"] {
        if let Some(value) = web::attribute(&format!("moqui.telemetry.artifact.{key}")) {
            attributes.insert(format!("moqui.artifact.{key}"), value);
        }
    }
    if let Some(error) =
        crate::context::ExecutionContext::with_current(|context| context.message().errors().first().cloned()).flatten()
    {
        attributes.insert("exception.message".into(), Value::string(error));
    }
    response.static_file = web::static_file();
    response.http_log = web::HttpLogIdentity {
        attributes,
        user_id: user::current_user_id().ok().flatten(),
        visit_id: user::visit_id().ok().flatten(),
        session,
        visitor_id,
        // a scoped key's request whose session was not kept is still its user's
        remote_user: remote_user.or_else(|| user::current_username().ok().flatten()),
    };
}

/// The screens' servlet: a token route, else the screen at the path; with `fop_path` the screen at that path as a PDF.
/// The caller ends the request's session work.
#[allow(clippy::too_many_arguments)]
fn dispatch_request(
    factory: &Arc<ExecutionContextFactory>,
    request: &WebRequest,
    root: &str,
    parameters: &BTreeMap<String, Value>,
    json_list: Option<&[Value]>,
    login_error: Option<&str>,
    (header_authenticated, new_session): (bool, bool),
    fop_path: Option<&str>,
) -> Result<WebResponse, Error> {
    // `/<route>/<token>`: a token route's public screen, after its token check (token_route.rs)
    if let Some(found) = token_route::find(factory, &request.path) {
        // not again under the route's own screen, which the dispatch below renders as the root
        if !token_route::token_routes(factory)
            .iter()
            .any(|route| route.screen_location == root)
        {
            // a token route is in no route group: a shared device's request does not reach its token check
            if let Some(scope) = user::device::current_scope() {
                return Ok(web::json_error_of(&user::device::refused_route(&scope)));
            }
            return token_route::dispatch(
                factory,
                request,
                root,
                parameters,
                json_list,
                login_error,
                (header_authenticated, new_session),
                found,
            );
        }
    }
    // A public site's path is routed once, here, to its site's root with the site bound by the conf (also when the
    // host's root screen is the site's root, plans/archive/Edge-Node2.md §4.2). Any other request has no bound site: a
    // `resolvedSiteId` it sends is not one.
    let routed_request;
    let routed_root;
    let bound_parameters;
    let (request, root, parameters) = match public_site::resolve(factory, request)? {
        Some(route) => {
            let mut routed = request.clone();
            routed.path = route.path.clone();
            let mut bound = public_site::parameters(&route, parameters);
            bound.insert("publicPath".to_string(), Value::string(&request.path));
            bound.insert(
                "publicHost".to_string(),
                Value::string(
                    request
                        .headers
                        .get("host")
                        .map(|h| h.split(':').next().unwrap_or(""))
                        .unwrap_or(""),
                ),
            );
            routed_request = routed;
            routed_root = route.root;
            bound_parameters = bound;
            (&routed_request, routed_root.as_str(), &bound_parameters)
        }
        None if parameters.contains_key(public_site::BOUND_SITE_PARAMETER) => {
            let mut unbound = parameters.clone();
            unbound.remove(public_site::BOUND_SITE_PARAMETER);
            bound_parameters = unbound;
            (request, root, &bound_parameters)
        }
        None => (request, root, parameters),
    };
    // `/fop/<path>`, Java's `MoquiFopServlet`: the screen at `<path>` as `html-print`, sent as PDF. The `filename`
    // parameter (else `saveFilename`) makes it a download.
    let fop_parameters;
    let parameters = if fop_path.is_some() && !parameters.contains_key("saveFilename") {
        let mut with_name = parameters.clone();
        if let Some(filename) = parameters.get("filename") {
            with_name.insert("saveFilename".to_string(), filename.clone());
        }
        fop_parameters = with_name;
        &fop_parameters
    } else {
        parameters
    };
    let job = render::Job {
        request,
        root,
        path: fop_path.unwrap_or(&request.path),
        method: &request.method,
        parameters,
        json_list,
        login_error,
        header_authenticated,
        render_mode: fop_path.map(|_| "xsl-fo"),
        enforce_request_checks: true,
        history: true,
        new_session,
        started: Instant::now(),
        options: &BROWSER,
        screens_only: false,
        saved_find: None,
    };
    if let Err(err) = render::run_job(factory, &job) {
        // An authorization refusal of a request with no user is a sign-in to ask for, a 401 (a client's outbox holds it
        // for a sign-in), as the REST paths answer it; not a 403 it would fail as not allowed (MD5-5).
        // Only the artifact authorization's own refusal, which names its artifact (across a script too): a screen's
        // configuration (allow-web-request, an item not available) stays a 403.
        let err = if err.denied().is_some() && user::current_username().ok().flatten().is_none() {
            Error::of_kind(crate::context::ErrorKind::AuthenticationRequired, err.message())
        } else {
            err
        };
        // Only a kind names a client error. A script or load failure is a 500 whatever it says, unless the database
        // was unavailable under it (a 503).
        let status = web::status_for(&err);
        let message = web::told(web::error_text(status, &err));
        if web::stream::committed() {
            // the client has part of the page: say where it stops and why, then end the body abnormally, so the part
            // is not taken for the whole (a render error, or a commit that failed)
            web::write_output(&format!(
                "\n{}\n",
                encode_html(&format!("Error rendering page: {message}"))
            ));
            web::stream::abort(&message);
            return Ok(WebResponse::new(status, Vec::new()));
        }
        let asked = service::asked_for_sign_in();
        let mut answer = match error_page(factory, request, root, parameters, status, &err, &message) {
            Some(mut page) => {
                web::add_retry_after(&mut page.headers, &err);
                page
            }
            None => web::json_error_of(&err),
        };
        service::keep_asking(&mut answer.headers, asked);
        return Ok(answer);
    }
    // The render's transaction is done; the worker waits on the PDF engine before the session work ends.
    let pdf = if fop_path.is_some() {
        match fop_response() {
            Ok(pdf) => Some(pdf),
            Err(err) => {
                let message = web::error_text(500, &err);
                if let Some(page) = error_page(factory, request, root, parameters, 500, &err, &message) {
                    return Ok(page);
                }
                return Ok(web::json_error(500, &message));
            }
        }
    } else {
        None
    };
    if let Some(pdf) = pdf {
        return Ok(pdf);
    }
    let stream = web::take_stream();
    // The status is 200 unless the screen or transition set one, which holds whether or not a body was written.
    let (status, headers, body, _) = web::take_output();
    Ok(WebResponse {
        status,
        headers,
        body,
        stream,
        http_log: web::HttpLogIdentity::default(),
        static_file: false,
    })
}

/// The response of a `/fop` request whose render succeeded: its `html-print` document as PDF, with the render's headers
/// but the content type, and `inline` when the render named no file. Another outcome, such as a redirect to the login
/// screen, is sent as it is.
fn fop_response() -> Result<WebResponse, Error> {
    let stream = web::take_stream();
    let (status, headers, body, sent) = web::take_output();
    if sent && status != 200 {
        return Ok(WebResponse {
            status,
            headers,
            body,
            stream,
            http_log: web::HttpLogIdentity::default(),
            static_file: false,
        });
    }
    let bytes = PdfRenderer::render(&String::from_utf8_lossy(&body))?;
    let mut headers: Vec<(String, String)> = headers
        .into_iter()
        .filter(|(name, _)| !name.eq_ignore_ascii_case("content-type"))
        .collect();
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-disposition"))
    {
        headers.push(("Content-Disposition".to_string(), "inline".to_string()));
    }
    headers.push(("Content-Type".to_string(), "application/pdf".to_string()));
    Ok(WebResponse {
        status: 200,
        headers,
        body: bytes,
        stream: None,
        http_log: web::HttpLogIdentity::default(),
        static_file: false,
    })
}

/// Ends the request's session work ([`user::end_request`]) on every path: [`EndRequest::finish`]
/// hands the caller its error, and a drop without it (a failed request) logs the error.
struct EndRequest(bool);

impl EndRequest {
    fn armed() -> Self {
        Self(true)
    }

    fn finish(mut self) -> Result<(), Error> {
        self.0 = false;
        user::end_request()
    }
}

impl Drop for EndRequest {
    fn drop(&mut self) {
        if self.0 {
            if let Err(err) = user::end_request() {
                tracing::error!("Error ending a failed request's session: {err}");
            }
        }
    }
}

/// Whether the client takes an html page for its answer (a browser's navigation).
fn takes_html(request: &WebRequest) -> bool {
    request
        .header("accept")
        .is_some_and(|accept| accept.contains("text/html"))
}

/// The plain page of a shared device's browser ([`user::device::refusal_page`]), never cached.
fn device_page(status: u16, text: &str) -> WebResponse {
    let mut response = WebResponse::new(status, user::device::refusal_page(text).into_bytes());
    response
        .headers
        .push(("Content-Type".to_string(), "text/html; charset=utf-8".to_string()));
    response
        .headers
        .push(("Cache-Control".to_string(), "private, no-store".to_string()));
    response
}

/// The answer to a request with a file the malware scan refused ([`web::multipart::UploadedFile::scan`]): nothing of the request
/// runs, so nothing of it is kept. Each such file is logged, a finding with its record.
fn refused_file(
    factory: &Arc<ExecutionContextFactory>,
    request: &WebRequest,
    root: &str,
    parameters: &BTreeMap<String, Value>,
) -> Option<WebResponse> {
    use crate::resource::malware;
    let files = &request.multipart.as_ref()?.files;
    let mut refused = None;
    for file in files {
        let Some(refusal) = file.refusal() else { continue };
        let place = format!("{} {}", request.method, token_route::redact(factory, &request.path));
        let err = malware::refuse(
            &malware::Incoming {
                name: &file.file_name,
                place: &place,
                giver: malware::Giver::Caller,
            },
            refusal,
        );
        refused.get_or_insert(err);
    }
    let err = refused?;
    let status = web::status_for(&err);
    let message = web::error_text(status, &err);
    let mut response = error_page(factory, request, root, parameters, status, &err, &message)
        .unwrap_or_else(|| web::json_error(status, &message));
    web::add_retry_after(&mut response.headers, &err);
    Some(response)
}

/// The failed request's errors while the page of its failure renders: set aside, as a service called while one is held
/// does not run, and that page's screens may call some. They are back when this drops, for the log and the answer, without
/// any that page left.
struct RequestErrorsAside;

impl RequestErrorsAside {
    fn push() -> Self {
        ExecutionContext::with_current(|ec| ec.message().push_errors());
        Self
    }
}

impl Drop for RequestErrorsAside {
    fn drop(&mut self) {
        ExecutionContext::with_current(|ec| {
            let mut messages = ec.message();
            messages.clear_errors();
            messages.pop_errors();
        });
    }
}

/// The html page for a failure, when the client takes html and the path is not an API path: the `error/*`
/// screen with `errorCode`, `errorType`, `errorMessage`, `errorThrowable` and `showErrorDetail` in its context.
/// None when the page cannot be made, and the caller sends the JSON error. `message` is the client's text of the error,
/// from [`web::error_text`]. The page renders with none of the request's errors held ([`RequestErrorsAside`]).
fn error_page(
    factory: &Arc<ExecutionContextFactory>,
    request: &WebRequest,
    root: &str,
    parameters: &BTreeMap<String, Value>,
    status: u16,
    err: &Error,
    message: &str,
) -> Option<WebResponse> {
    if !takes_html(request) {
        return None;
    }
    let first = request.path.trim_start_matches('/').split('/').next().unwrap_or("");
    if ["rest", "rpc", "status", "error", "health", "metrics"].contains(&first) {
        return None;
    }
    // a shared device's page: the plain one, never the instance's error screen (which its route group refuses anyway)
    // or the error's text
    if user::device::current_scope().is_some() {
        let _ = web::take_output();
        let text = if err.kind() == crate::context::ErrorKind::Unauthorized {
            user::device::OUTSIDE_PAGE_TEXT
        } else {
            user::device::FAILED_PAGE_TEXT
        };
        return Some(device_page(status, text));
    }
    // The webapp's `error-screen` of this error type, as `MoquiServlet.sendErrorResponse`; the shipped path otherwise.
    let (kind, shipped) = web::error_info::error_screen(status);
    let configured = factory.webapp_child_setting("webroot", &format!("error-screen {kind}"), "screen-path");
    let page = if configured.is_empty() {
        shipped.to_string()
    } else {
        configured.trim_start_matches('/').to_string()
    };
    let _ = web::take_output();
    let production = web::is_production();
    let signed_in = user::current_username().ok().flatten().is_some();
    let mut context = parameters.clone();
    context.insert("errorCode".to_string(), Value::I32(i32::from(status)));
    context.insert("errorType".to_string(), Value::string(kind));
    context.insert("errorMessage".to_string(), Value::string(message));
    context.insert(
        "errorThrowable".to_string(),
        Value::Object(moqui_lib::object::HostObject::new(web::error_info::ErrorInfo::new(
            status,
            err,
            &request.path,
        ))),
    );
    context.insert("showErrorDetail".to_string(), Value::Bool(!production && signed_in));
    let path = format!("/{page}");
    // the root screen a host's root-screen names (a wrapper root, plans/archive/Edge-Node2.md §4.2), without this error screen,
    // shows the default root's
    let default_root;
    let host_root = info::root_for_host(factory, request.header("host").unwrap_or(""), "webroot")
        .is_ok_and(|host_root| !host_root.fallback && host_root.location == root);
    let root = if host_root && ScreenUrlInfo::parse(factory, root, &path, 0).is_err() {
        default_root = info::default_root(factory);
        default_root.as_str()
    } else {
        root
    };
    let job = render::Job {
        request,
        root,
        path: &path,
        method: "GET",
        parameters: &context,
        json_list: None,
        login_error: None,
        header_authenticated: true,
        render_mode: Some("html"),
        enforce_request_checks: false,
        history: false,
        new_session: false,
        started: Instant::now(),
        options: &BROWSER,
        screens_only: false,
        saved_find: None,
    };
    let rendered = {
        let _aside = RequestErrorsAside::push();
        render::run_job(factory, &job)
    };
    if let Err(failure) = rendered {
        tracing::warn!("could not render the error page {page}: {failure}");
        let _ = web::take_output();
        return None;
    }
    let stream = web::take_stream();
    let (_, headers, body, sent) = web::take_output();
    sent.then_some(WebResponse {
        status,
        headers,
        body,
        stream,
        http_log: web::HttpLogIdentity::default(),
        static_file: false,
    })
}

/// A 200 that names its version with an `ETag` (a screen or script set it) becomes a 304 with no body when the request's
/// `If-None-Match` names the same, as a static file's does (`static_files::respond_opened`). Only for a `GET` or `HEAD`:
/// another method has done its work, and its answer is not one a cache holds.
fn not_modified(request: &WebRequest, response: &mut WebResponse) {
    let method = request.method.as_str();
    if response.status != 200 || !(method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")) {
        return;
    }
    let Some(presented) = request.header("if-none-match") else {
        return;
    };
    let matches = response
        .headers
        .iter()
        .any(|(name, tag)| name.eq_ignore_ascii_case("etag") && static_files::matches_tag(presented, tag));
    if matches {
        response.status = 304;
        response.body.clear();
        response.stream = None;
        response
            .headers
            .retain(|(name, _)| !name.eq_ignore_ascii_case("content-length"));
    }
}

/// What the end of a request decides about its session. A page a shared cache may keep, for a visitor with no live
/// session and nobody signed in, gets no session: no cookie or token is sent and the session made for the request is
/// not kept (impl-shop F42). A signed cookie naming a session that is gone counts as none, so a public response never
/// carries a new session's cookie for a cache to hand to others. A screen that declined a session
/// (`ec.web.declineSession()`, impl-commerce F86) gets the same whatever its caching, and a session the request brought
/// is kept but sent nothing new; either way the Visit the request started is taken back.
#[derive(Clone, Copy, Debug)]
struct SessionChoice {
    declined: bool,
    discard: bool,
}

/// The choice for a request whose response is `public` ([`web::is_public`]), as the request stands now.
fn session_choice(new_session: bool, public: bool) -> Result<SessionChoice, Error> {
    let declined = user::session::session_declined();
    // a scoped key's request runs as its user, whom the session never holds: what the session itself has decides
    let anonymous = if user::session::scoped_login_noted() {
        user::session::stored_user_id().is_none()
    } else {
        user::session::current_user_id()?.is_none()
    };
    Ok(SessionChoice {
        declined,
        // nor does one made in the place of an id that was replaced: the browser has another cookie by then
        discard: anonymous && new_session && (declined || public) || user::session::session_ends_with_request(),
    })
}

/// The answer to a request that was on its way with a session's old id when that ended ([`user::session::bind_request`]):
/// the same request again, which the browser sends with the cookie it has by then. No cookie goes with it. The address is
/// this server's own, whatever the path begins with.
fn sent_again(request: &WebRequest) -> WebResponse {
    let path = request.path.split('?').next().unwrap_or("");
    let mut location = format!("/{}", path.trim_start_matches(['/', '\\']));
    if let Some(query) = request.raw_query.as_deref().filter(|query| !query.is_empty()) {
        location.push('?');
        location.push_str(query);
    }
    let mut response = WebResponse::new(307, Vec::new());
    response.headers.push(("Location".to_string(), location));
    response
        .headers
        .push(("Cache-Control".to_string(), "no-store".to_string()));
    response
}

/// What a request's head hook needs of it ([`head_hook`]).
struct HeadParts {
    factory: Arc<ExecutionContextFactory>,
    request: Arc<WebRequest>,
    cookies: user::SessionCookies,
    presented: Option<String>,
    visitor_cookie: Option<String>,
    token_before: Option<String>,
    new_session: bool,
    decided: Rc<Cell<Option<SessionChoice>>>,
}

/// The request's part of a streamed response's head: what [`handle`] and [`serve_at`] add to a whole response once it
/// is made, here from the head as it is when the response commits. The session choice is kept for the end of the
/// request; preferences set after the head goes are not sent.
fn head_hook(parts: HeadParts) -> web::stream::HeadHook {
    Box::new(move |head: &mut WebResponse| {
        let choice = session_choice(parts.new_session, web::is_public(head))?;
        parts.decided.set(Some(choice));
        if !(choice.discard || choice.declined) {
            // the cookie of a new session goes now, before the request ends: its row first, on a member of a pool
            // behind an edge node, whose next request (a page's own files, fetched while it streams) can go to another
            // member (plans/archive/Edge-Node2.md §4.4)
            if user::session::sends_session(parts.presented.as_deref()) {
                user::session::write_new_first();
            }
            attach_session(
                head,
                parts.cookies,
                parts.presented.as_deref(),
                parts.visitor_cookie.as_deref(),
                parts.token_before.as_deref(),
            )?;
        }
        let changed = web::take_changed_preferences();
        if !changed.is_empty() {
            head.headers
                .push(("X-Moqui-Preferences".to_string(), web::preferences_header(&changed)));
        }
        stamp_http_log(head);
        let whole = std::mem::replace(head, WebResponse::new(head.status, Vec::new()));
        *head = web::finish_response(&parts.factory, &parts.request, whole, false);
        Ok(())
    })
}

fn attach_session(
    response: &mut WebResponse,
    cookies: user::SessionCookies,
    presented: Option<&str>,
    visitor_cookie: Option<&str>,
    token_before: Option<&str>,
) -> Result<(), Error> {
    let sends = user::session::sends_session(presented);
    if sends {
        response
            .headers
            .push(("Set-Cookie".to_string(), cookies.session_cookie_header()?));
    }
    if cookies.visitor_id().as_deref() != visitor_cookie {
        if let Some(cookie) = cookies.visitor_cookie_header() {
            response.headers.push(("Set-Cookie".to_string(), cookie));
        }
    }
    let token_after = user::csrf_token()?;
    if sends || token_before != Some(token_after.as_str()) {
        response
            .headers
            .push(("moquiSessionToken".to_string(), token_after.clone()));
        response.headers.push(("X-CSRF-Token".to_string(), token_after));
    }
    Ok(())
}

fn peek_token() -> Option<String> {
    user::session::peek_csrf_token()
}

/// The narrowing of a request of the web session that takes a picture, marked `mark`: what its user turned off for agents.
/// Refused past the mark's time, when the session is signed out too.
fn picture_narrowing(mark: &str) -> Result<user::withhold::WithheldGuard, Error> {
    if user::session::picture_over(mark) {
        user::logout_local()?;
        return Err(Error::new("The time of this picture is over"));
    }
    let user_id = user::current_user_id()?
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Error::new("This picture has no user"))?;
    let withheld = user::withhold::load_withheld(&user_id)?;
    Ok(user::withhold::scoped_withheld(Some(Arc::new(withheld))))
}

/// The login error, if any, and whether this request logged a user in from its own credentials
/// (`api_key`, `login_key`, Basic, or `authUsername`). Such a request carries no ambient cookie
/// authority, so it skips the session-token check as it does in the Java `ScreenRenderImpl`.
///
/// A login the database could not serve is the request's error (a 503), not a failed login answered with 401.
/// `parameters` are the request's own, without what the last response saved for it.
fn authenticate(request: &WebRequest, parameters: &BTreeMap<String, Value>) -> Result<(Option<String>, bool), Error> {
    // A key is this request's authority even when the client also keeps a session for attributes: a rejected key
    // never falls back to a signed-in session's user, and a key for another user never takes over its session.
    // With nobody signed in, a rejected key leaves the request anonymous with the login error, as in Java Moqui.
    let signed_in = user::current_user_id()?.is_some_and(|id| !id.is_empty());
    // a key made for one service alone (an access token, git's) is taken only on that service's paths
    let scopes = user::request_key_scopes(&request.path);
    let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
    match user::apply_header_keys_scoped(request.header("api_key"), request.header("login_key"), &scopes) {
        Ok(false) => {}
        Ok(true) => {
            user::note_header_login();
            return Ok((None, true));
        }
        Err(err) if web::is_unavailable(&err) => return Err(err),
        Err(err) => {
            let message = err.message().to_string();
            web::record_login_error(&message);
            if signed_in {
                return Err(Error::of_kind(
                    crate::context::ErrorKind::AuthenticationRequired,
                    message,
                ));
            }
            return Ok((Some(message), false));
        }
    }
    let mut login_error = None;
    let mut by_header = false;
    if let Some(header) = request.header("authorization") {
        if let Some((username, password)) = web::basic_credentials(header) {
            // A password login that still needs a second factor leaves nobody logged in.
            match user::login_request_user(&username, &password) {
                Ok(()) => by_header = basic_signed_in(),
                Err(err) if web::is_unavailable(&err) => return Err(err),
                Err(err) => {
                    let message = err.message().to_string();
                    web::record_login_error(&message);
                    login_error = Some(message);
                }
            }
        }
    }
    if user::current_username()?.is_none() {
        // from the request's body alone: a link signs nobody in, and a password does not stand in a URL
        let in_body = |name: &str| {
            let in_query = request.query.iter().any(|(query, _)| query == name);
            parameters.get(name).filter(|_| !in_query)
        };
        let username = text_of(in_body("authUsername"));
        let password = text_of(in_body("authPassword"));
        if !username.is_empty() && !password.is_empty() {
            match user::login_request_user(&username, &password) {
                Ok(()) => by_header = basic_signed_in(),
                Err(err) if web::is_unavailable(&err) => return Err(err),
                Err(err) => {
                    let message = err.message().to_string();
                    web::record_login_error(&message);
                    login_error = Some(message);
                }
            }
        }
    }
    // the session the response carries is a program's, never a person's at the login form
    if by_header {
        user::note_header_login();
    }
    Ok((login_error, by_header))
}

/// Whether a password given by HTTP Basic or the `authUsername` parameters signed the request in: with a second factor
/// waiting, its row of the factor table (plans/archive/Sealed-Secrets.md §3.6) leaves the request signed out.
fn basic_signed_in() -> bool {
    let pending = user::session::session_attribute_flag(user::AUTHC_FACTOR_REQUIRED);
    user::signin_core::after_password(user::signin_core::path::HTTP_BASIC, pending)
        == user::signin_core::AfterPassword::SignedIn
}

/// Walk `path` from `root` without binding a session.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the path matches no screen or transition.
pub fn locate(factory: &ExecutionContextFactory, root: &str, path: &str) -> Result<ScreenHit, Error> {
    let info = ScreenUrlInfo::parse(factory, root, path, 0)?;
    Ok(ScreenHit {
        transition: info.target_transition_name.clone(),
        extra: info.extra_path.clone(),
        screen: info
            .path_defs
            .iter()
            .map(|def| def.screen_name.as_str())
            .collect::<Vec<_>>()
            .join("/"),
        location: info
            .path_defs
            .last()
            .map(|def| def.location.clone())
            .unwrap_or_default(),
    })
}

/// Whether the screen at `path` under `root` renders in `render_mode` (its `render-modes`).
///
/// # Errors
///
/// Returns an error when there is no such screen.
pub fn allows_render_mode(
    factory: &ExecutionContextFactory,
    root: &str,
    path: &str,
    render_mode: &str,
) -> Result<bool, Error> {
    let info = ScreenUrlInfo::parse(factory, root, path, 0)?;
    Ok(info
        .path_defs
        .last()
        .is_none_or(|def| def.allows_render_mode(render_mode)))
}

/// Whether the current user may run the transition (or open the screen) at `path` under `root`: the screens of its path,
/// its single service when it writes, and the transition with its action, as its link is checked. An agent's approval
/// asks this before a card is shown (plans/archive/LLM-A2A-Assist.md 4.8), because the gate holds a write before the
/// transition's own check runs.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the path matches no screen or transition.
pub fn path_permitted(factory: &ExecutionContextFactory, root: &str, path: &str) -> Result<bool, Error> {
    let info = ScreenUrlInfo::parse(factory, root, path, 0)?;
    Ok(urls::path_permitted(info))
}

/// Whether the current user may open `link`, a path of this site as a notification or an email has it, with its query: the
/// screens of the default root it names, as its link on a page is checked ([`path_permitted`]), and as the page is, no
/// item on the way that is for another user group. A `/qapps` path is the page the shell shows, the same path under `/apps`.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the path matches no screen or transition.
pub fn page_permitted(factory: &ExecutionContextFactory, link: &str) -> Result<bool, Error> {
    let root = info::root_screen_for_host(factory, "", "webroot")?;
    let path = link.split(['?', '#']).next().unwrap_or_default();
    let info = ScreenUrlInfo::parse_page(factory, &root, path)?;
    Ok(render::path_items_available(&info, info.path_defs.len()).is_ok() && urls::path_permitted(info))
}

/// [`path_permitted`], with the first artifact frame that refuses: the screen, the transition's single service or the
/// transition, with the action it was checked for. Discovery names what would grant it from that frame
/// ([`crate::user::withhold::granting_groups`]).
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when the path matches no screen or transition.
pub fn path_decision(factory: &ExecutionContextFactory, root: &str, path: &str) -> Result<PathDecision, Error> {
    let info = ScreenUrlInfo::parse(factory, root, path, 0)?;
    Ok(urls::path_decision(info))
}

/// The options of a render an HTTP request asked for: a browser's, with no gate and no fence.
static BROWSER: RenderOptions = RenderOptions {
    origin: RenderOrigin::Browser,
    gate: TransitionGate::Open,
    write_fence: false,
    noted: false,
};

fn text_of(value: Option<&Value>) -> String {
    value.map(moqui_lib::object::to_plain_string).unwrap_or_default()
}

#[cfg(test)]
mod tests;
