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

//! `ScreenRender`: resolve a path, run actions down it, and send a transition response or a screen.
//!
//! The pipeline follows `ScreenRenderImpl.internalRender`. For a screen: `always-actions` for
//! every screen in the path from index 0, `pre-actions` from `renderPathDifference`, then
//! [`render_body`], which slice 1 fills with the root-section actions and an empty body. For a
//! transition: `always-actions`, the transition's actions, and the first response that holds.
//!
//! Output goes to the thread's web slot. A request from the host already installed one.
//! [`make_render`] installs its own from a parameter map, a session map, and a base URL, so it
//! needs no socket.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use moqui_lib::codec::constant_time_eq;
use moqui_lib::object::Value;

use super::cache::{canonical_render_mode, OutputKind, ScreenFacade};
use super::definition::{
    Actions, Authentication, Condition, ParameterDef, ResponseDef, ResponseKind, ScreenDef, TransitionDef,
    CONDITION_FIELD,
};
use super::dispatch;
use super::gate::{self, HeldWrite, RenderOptions, RenderOrigin, TransitionGate, TransitionOutcome};
use super::url::{encode_path, parse_last_standalone, resolve_screen_path, ScreenUrlInfo};
use crate::context::{
    AnonymousAccess, AnonymousLogin, Authz, Error, ErrorClass, ErrorKind, ErrorMark, ExecutionContext,
    ExecutionContextFactory, Tarpit,
};
use crate::script::{self, ContextFrame};
use crate::user;
use crate::web::{self, WebRequest, WebResponse};

const DEFAULT_ENCODING: &str = "UTF-8";
pub(super) const DEFAULT_MODE: &str = "html";
/// The conf webapp a screen request belongs to.
const WEBAPP: &str = "webroot";

/// The result of a [`ScreenRender`]: what the host would send.
#[derive(Clone, Debug)]
pub struct RenderOutput {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RenderOutput {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.header("Content-Type")
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// A screen render built with [`make_render`].
pub struct ScreenRender {
    factory: Arc<ExecutionContextFactory>,
    root: String,
    path: String,
    method: String,
    parameters: BTreeMap<String, Value>,
    session: BTreeMap<String, Value>,
    base_url: String,
    render_mode: Option<String>,
    /// Request headers the render sees, such as `X-Moqui-Client-Modes`.
    headers: Vec<(String, String)>,
    history: bool,
    /// Whether the render's hits count against the tarpits; a screen test's do not.
    tarpit: bool,
    /// Whether the code the render runs sees its request (with its headers) as the thread's current request, as a
    /// served request is: a screen test's does, so a service reads the `login_key` header a client sends.
    as_request: bool,
    options: RenderOptions,
    /// Answer 404 for a path whose target is a transition: a render that may only show a screen (a home widget's check).
    screens_only: bool,
    saved_find: Option<String>,
}

/// A render that needs no socket. Set the root screen and path, then call [`ScreenRender::render`].
pub fn make_render(factory: &Arc<ExecutionContextFactory>) -> ScreenRender {
    ScreenRender {
        factory: Arc::clone(factory),
        root: super::ROOT_SCREEN.to_string(),
        path: String::new(),
        method: "GET".to_string(),
        parameters: BTreeMap::new(),
        session: BTreeMap::new(),
        base_url: String::new(),
        render_mode: None,
        headers: Vec::new(),
        history: false,
        tarpit: true,
        as_request: false,
        options: RenderOptions::default(),
        screens_only: false,
        saved_find: None,
    }
}

impl ScreenRender {
    /// Put the screen on the user's screen history, as a browser request does. A render with no socket otherwise does
    /// not: a job or a test is not a visit. The terminal client asks for it.
    #[must_use]
    pub fn history(mut self, history: bool) -> Self {
        self.history = history;
        self
    }

    /// Whether the code the render runs sees the render's request, with its headers, as the thread's current request
    /// (`web::current_request`), as a served request is; off by default. A screen test turns it on.
    #[must_use]
    pub fn as_request(mut self, as_request: bool) -> Self {
        self.as_request = as_request;
        self
    }

    /// Whether the render's screen and transition hits count against the tarpits, the default. A screen test turns it
    /// off, as Java's `ScreenTestImpl` calls `disableTarpit()` for its render: a spec rendering one screen many times is
    /// not a client to slow down.
    #[must_use]
    pub fn tarpit(mut self, tarpit: bool) -> Self {
        self.tarpit = tarpit;
        self
    }

    /// Location of the root screen. The default is `webroot.xml`.
    #[must_use]
    pub fn root_screen(mut self, location: impl Into<String>) -> Self {
        self.root = location.into();
        self
    }

    /// The screen path under the root, such as `/apps/Foo.csv`. A `?a=b` tail adds parameters.
    #[must_use]
    pub fn screen_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// HTTP method a transition sees. The default is `GET`.
    #[must_use]
    pub fn method(mut self, method: impl Into<String>) -> Self {
        self.method = method.into();
        self
    }

    /// The request parameters: `ec.web.parameters`, and names in the context for actions.
    #[must_use]
    pub fn parameters(mut self, parameters: BTreeMap<String, Value>) -> Self {
        self.parameters = parameters;
        self
    }

    /// Session attributes, set before the render starts.
    #[must_use]
    pub fn session(mut self, session: BTreeMap<String, Value>) -> Self {
        self.session = session;
        self
    }

    /// What generated links start with, such as `https://example.com`.
    #[must_use]
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// A render mode that wins over the path extension and the `renderMode` parameter.
    #[must_use]
    pub fn render_mode(mut self, mode: impl Into<String>) -> Self {
        self.render_mode = Some(mode.into());
        self
    }

    /// A request header, such as `X-Moqui-Client-Modes: qvue,qjs` (the best client mode of a `.qvt` request). A header
    /// set twice keeps the last value.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Where the render comes from ([`RenderOrigin`]); the default is internal code.
    #[must_use]
    pub fn origin(mut self, origin: RenderOrigin) -> Self {
        self.options.origin = origin;
        self
    }

    /// The gate a transition that writes meets ([`TransitionGate`]); the default is none.
    #[must_use]
    pub fn transition_gate(mut self, gate: TransitionGate) -> Self {
        self.options.gate = gate;
        self
    }

    /// Run the render under the read fence ([`crate::entity::fence`]), except a transition the gate approved. A gate other
    /// than [`TransitionGate::Open`] turns the fence on whatever this says.
    #[must_use]
    pub fn write_fence(mut self, fence: bool) -> Self {
        self.options.write_fence = fence;
        self
    }

    /// Refuse (404, nothing run) a path whose target is a transition: the render may only show a screen.
    #[must_use]
    pub fn screens_only(mut self, only: bool) -> Self {
        self.screens_only = only;
        self
    }

    /// The saved find that the server renders with, whoever it is of: a schedule's. One that the parameters name
    /// (`formListFindId`) is applied only when it is the user's or one of their groups'.
    #[must_use]
    pub fn saved_find(mut self, id: impl Into<String>) -> Self {
        self.saved_find = Some(id.into()).filter(|id| !id.is_empty());
        self
    }

    /// The origin, gate and fence at once, as the in-process transport passes them on.
    #[must_use]
    pub fn options(mut self, options: RenderOptions) -> Self {
        self.options = options;
        self
    }

    /// Run the render in this thread's execution context, or in a new one when none is entered.
    ///
    /// # Errors
    ///
    /// Returns the error the render raised. Its kind says 401, 403, or 404 for the web layer.
    pub fn render(mut self) -> Result<RenderOutput, Error> {
        let owned = (!ExecutionContext::is_entered()).then(|| self.factory.new_context());
        let _entered = owned.as_ref().map(ExecutionContext::enter);
        let _tarpit = (!self.tarpit).then(TarpitOff::new);
        // what the path's always-actions set for the user (the organizations its entity filters hold them to) ends with a
        // render within other work, which goes on as it was; a screen test's own render is a request, whose test reads it
        let is_within = owned.is_none() && !(self.as_request && active_depth() == 0);
        let _user = is_within
            .then(|| ExecutionContext::with_current(ExecutionContext::keep_user_context))
            .flatten();
        let mut request = WebRequest::new(self.method.clone(), self.path.clone());
        for (name, value) in &self.headers {
            request.set_header(name.clone(), value.clone());
        }
        let request = Arc::new(request);
        // a screen test's render with a device cookie among its headers is that device's request, checked as a served
        // one is (user/device.rs): its display account, its route group, the parameter its registration fixed. Not again
        // inside a device's request, whose guard would then end the outer one's scope with its own.
        let _device = match (self.as_request && user::device::current_scope().is_none())
            .then(|| user::device::begin_request(&request))
            .transpose()?
        {
            Some(user::device::DeviceRequest::Active(device)) => {
                if let Some((name, value)) = device.scope().parameter.clone() {
                    self.parameters.insert(name, Value::String(value));
                }
                Some(device)
            }
            // as a served one is answered (`Refusal::status`): a refusal for now is Unavailable with its retry seconds,
            // else the framework's own refusal of the screen
            Some(user::device::DeviceRequest::Refused(refusal)) if refusal.status() == 503 => {
                return Err(Error::of_kind(ErrorKind::Unavailable, refusal.message())
                    .with_retry_after(user::device::RETRY_AFTER_SECONDS));
            }
            Some(user::device::DeviceRequest::Refused(refusal)) => {
                return Err(Error::of_kind(ErrorKind::Unauthorized, refusal.message()).with_denied(
                    crate::context::DeniedArtifact {
                        artifact_type: "AT_XML_SCREEN".to_string(),
                        name: self.path.clone(),
                        action: "view".to_string(),
                    },
                ));
            }
            _ => None,
        };
        let page_values = super::page_values::take(&mut self.parameters, &[]);
        let _web = web::install_with(self.parameters.clone(), self.base_url.clone());
        web::set_page_values(page_values);
        if !self.method.eq_ignore_ascii_case("post") {
            web::set_all_in_address();
        }
        for (name, value) in &self.session {
            user::session::set_session_attribute(name, Some(&moqui_lib::object::to_plain_string(value)));
        }
        // a screen test's render is the thread's request for the code it runs, as a served request is
        if self.as_request {
            web::set_request(Arc::clone(&request), bytes::Bytes::new());
            // its Range and conditional headers, as a served request's: a file answer reads them
            web::set_conditional(&request);
        }
        let job = Job {
            request: &request,
            root: &self.root,
            path: &self.path,
            method: &self.method,
            parameters: &self.parameters,
            json_list: None,
            login_error: None,
            header_authenticated: true,
            render_mode: self.render_mode.as_deref(),
            enforce_request_checks: false,
            history: self.history,
            new_session: false,
            started: Instant::now(),
            options: &self.options,
            screens_only: self.screens_only,
            saved_find: self.saved_find.as_deref(),
        };
        // A gate means an agent's render: what the gate does not let through (the screens, read-only transitions, the
        // path of a held one) runs fenced too, and an approved transition is lifted out of it.
        let fenced = self.options.write_fence || self.options.gate != TransitionGate::Open;
        let _fence = fenced.then(|| crate::entity::fence::enter(format!("the screen render of {}", self.path)));
        run_job(&self.factory, &job)?;
        let (status, headers, body, _) = web::take_output();
        Ok(RenderOutput { status, headers, body })
    }
}

/// Tarpit counting disabled for the current execution context until dropped, then enabled again unless it was already
/// disabled, as Java's `wasDisabled = disableTarpit(); ...; if (!wasDisabled) enableTarpit()`.
struct TarpitOff {
    was_disabled: bool,
}

impl TarpitOff {
    fn new() -> Self {
        Self {
            was_disabled: ExecutionContext::with_current(ExecutionContext::disable_tarpit).unwrap_or(true),
        }
    }
}

impl Drop for TarpitOff {
    fn drop(&mut self) {
        if !self.was_disabled {
            ExecutionContext::with_current(ExecutionContext::enable_tarpit);
        }
    }
}

/// One request into the screen tree.
pub(crate) struct Job<'a> {
    pub request: &'a WebRequest,
    pub root: &'a str,
    pub path: &'a str,
    pub method: &'a str,
    pub parameters: &'a BTreeMap<String, Value>,
    pub json_list: Option<&'a [Value]>,
    pub login_error: Option<&'a str>,
    pub header_authenticated: bool,
    pub render_mode: Option<&'a str>,
    /// False for a render with no socket: no session-token check.
    pub enforce_request_checks: bool,
    /// Record the screen history although the request checks are off (the terminal client).
    pub history: bool,
    /// The session began with this request, so its token cannot have been sent yet (Java's `moqui.session.token.created`).
    pub new_session: bool,
    pub started: Instant,
    /// The origin, the transition gate and the fence: in-process options an HTTP request cannot set.
    pub options: &'a RenderOptions,
    /// A path whose target is a transition is refused (404) and runs nothing.
    pub screens_only: bool,
    /// The saved find that the server's own code renders with ([`ScreenRender::saved_find`]).
    pub saved_find: Option<&'a str>,
}

/// A map of this render's own keys, hashed fast (nothing outside the process chooses them).
type FastMap<K, V> = std::collections::HashMap<K, V, foldhash::fast::RandomState>;

/// What a running render exposes to the code that writes the screen: `sri` reads this.
pub struct RenderState {
    pub factory: Arc<ExecutionContextFactory>,
    pub facade: Arc<ScreenFacade>,
    pub url_info: Arc<ScreenUrlInfo>,
    /// Canonical render mode: `html-print` for `xsl-fo`.
    pub render_mode: String,
    pub content_type: String,
    pub character_encoding: String,
    /// The mode's `screen-text-output` says it is always standalone.
    pub always_standalone: bool,
    /// The caller asked for the mode by option (the terminal client), not by a url extension.
    pub mode_by_option: Cell<bool>,
    /// How this mode writes a failed section, and whether the level is a JSON envelope.
    pub output_kind: OutputKind,
    /// A `screen-output` mode: text writes are dropped and the document below is the response.
    pub binary: bool,
    /// The workbook of the `xlsx` mode.
    pub xlsx: RefCell<super::xlsx::XlsxBook>,
    /// The macro module for the mode: the last `macro-template` of a screen in the path, else the conf's.
    pub macro_location: String,
    /// Index into `url_info.path_defs` of the screen being rendered.
    pub screen_path_index: Cell<usize>,
    /// The full path of the page a tui parent level is loaded for, below `url_info`'s path ([`super::frame::level_page`]):
    /// the menu items' `inPath` is on it. Unset for any other render.
    pub page_path: std::cell::OnceCell<Vec<String>>,
    /// The paths above the page that open it by default, for the terminal client's page updated in place.
    pub(super) opened_from: RefCell<Vec<super::url::OpenedFrom>>,
    /// Set by actions that sent their own response, so the screen is not rendered.
    pub dont_do_render: Cell<bool>,
    /// The add count (`MessageFacade::errors_added`) of the last error a section's box showed (`sri::sections`
    /// render_single): the errors are the request's, so a section, include or subscreen below writes a box only for errors
    /// added after it.
    pub errors_shown: Cell<u64>,
    /// `MessageFacade::skipped_calls` when the render started, before any actions: a section keeps its widgets under
    /// validation errors only while no service call was skipped since.
    pub skipped_calls_at_start: u64,
    /// Locations of screens that are skipped because a required parameter is missing.
    pub stopped: RefCell<Vec<String>>,
    /// A screen rendered by `include-screen`, which is the active screen while it renders.
    pub override_def: RefCell<Option<Arc<ScreenDef>>>,
    /// A request for the rows of one view of a form-list.
    pub(crate) list_rows: super::list_rows::ListRows,
    pub(crate) saved_find: RefCell<super::saved_finds::RenderFind>,
    /// Text for the end of the output, and for a script block after it.
    pub after_text: RefCell<String>,
    pub script_text: RefCell<String>,
    /// The rows of the form-lists being rendered, by handle.
    pub form_lists: RefCell<Vec<Option<super::sri::FormRows>>>,
    /// Dynamic forms being rendered, by name, which `sri` reads instead of the definition's forms.
    pub dynamic_forms: RefCell<std::collections::HashMap<String, Arc<super::form::FormInstance>>>,
    /// `sri.baseLinkUrl(url)`: the base URL relative links in rendered content resolve against, as Java's
    /// `ScreenRenderImpl.baseLinkUrl`. A markdown template rendered while it is set resolves its relative link and
    /// image destinations against it (the wiki screens set it to the wiki space); `None` leaves them as written.
    pub base_link_url: RefCell<Option<String>>,
    /// The entity of the map of the form-single being rendered, when that is an entity value (`sri.coEditForm`).
    pub form_map_entity: RefCell<Option<String>>,
    /// The first form focus id of this render (`form.field`). Empty until a form macro sets it.
    pub focus: RefCell<String>,
    /// Node ids `sri.uniqueId` has given out in this document, and the next suffix to try for each id asked for.
    pub node_ids: RefCell<(
        std::collections::HashSet<String>,
        std::collections::HashMap<String, usize>,
    )>,
    /// Keys `sri.once` has seen, so a mode writes its document wrapper only for the outermost screen.
    pub once: RefCell<std::collections::HashSet<String>>,
    /// The theme of this render and its resource values by type, found once as Java's `curThemeId`.
    pub theme_id: RefCell<Option<String>>,
    pub theme_values: RefCell<std::collections::HashMap<String, Vec<String>>>,
    /// `getDisableLink`'s permission check of each resolved link path in this render, by the path's address, for the
    /// user and authorization state it was decided under (see [`super::urls::UrlInstance::disable_link`]).
    pub link_permitted: RefCell<FastMap<usize, super::urls::LinkPermitted>>,
    /// Link paths resolved in this render, by the screen path they were resolved from and their text (see
    /// [`super::urls`]'s `resolve_path`).
    pub resolved_paths: RefCell<FastMap<String, super::url::ScreenPath>>,
    /// `makeUrlByType`'s url-type texts with no `${`, localized once a render.
    pub url_types: RefCell<FastMap<String, String>>,
    /// The first error with a status of its own (a NotFound) that the `<actions>` of a screen in the path raised while
    /// the response could still take that status: written in place as any render error, then the render's answer, as
    /// one from `<pre-actions>` is ([`note_actions_failure`]).
    pub actions_failure: RefCell<Option<Error>>,
    /// The status of an error a screen of the request's path raised in an html or text render, written in place as any
    /// render error: the page's answer when the response is still held ([`note_path_failure`]).
    pub path_failure: Cell<Option<u16>>,
    /// A text was rendered as a template (a `text` with `template` other than `false`): what was written is not one
    /// file's text as it is, so a qvue of it has no bundle ([`super::qvue_bundle`]).
    pub templated_text: Cell<bool>,
}

impl RenderState {
    /// The path the menu items' `inPath` is on: the page's when this is a tui parent level loaded for it, else the
    /// rendered path.
    pub(crate) fn in_path_names(&self) -> &[String] {
        self.page_path.get().unwrap_or(&self.url_info.full_path)
    }

    pub(super) fn new(
        factory: &Arc<ExecutionContextFactory>,
        facade: &Arc<ScreenFacade>,
        info: Arc<ScreenUrlInfo>,
        mode: String,
        content_type: String,
        character_encoding: String,
    ) -> Self {
        let always_standalone = facade.is_always_standalone(&mode);
        let output_kind = facade.output_kind(&mode);
        let binary = facade.is_render_mode_binary(&mode);
        let macro_location = info
            .path_defs
            .iter()
            .filter_map(|def| def.macro_template_location(&mode))
            .rfind(|location| !location.is_empty())
            .map(str::to_string)
            .or_else(|| {
                facade
                    .text_output(&mode)
                    .map(|output| output.macro_template_location.clone())
            })
            .unwrap_or_default();
        Self {
            factory: Arc::clone(factory),
            facade: Arc::clone(facade),
            url_info: info,
            render_mode: mode,
            content_type,
            character_encoding,
            always_standalone,
            mode_by_option: Cell::new(false),
            output_kind,
            binary,
            xlsx: RefCell::new(super::xlsx::XlsxBook::new(facade.conf().xlsx_max_cells)),
            macro_location,
            screen_path_index: Cell::new(0),
            page_path: std::cell::OnceCell::new(),
            opened_from: RefCell::default(),
            dont_do_render: Cell::new(false),
            errors_shown: Cell::new(0),
            skipped_calls_at_start: ExecutionContext::with_current(|ec| ec.message().skipped_calls()).unwrap_or(0),
            stopped: RefCell::new(Vec::new()),
            override_def: RefCell::new(None),
            list_rows: super::list_rows::ListRows::default(),
            saved_find: RefCell::default(),
            after_text: RefCell::new(String::new()),
            script_text: RefCell::new(String::new()),
            form_lists: RefCell::new(Vec::new()),
            dynamic_forms: RefCell::new(std::collections::HashMap::new()),
            base_link_url: RefCell::new(None),
            form_map_entity: RefCell::new(None),
            focus: RefCell::new(String::new()),
            node_ids: RefCell::default(),
            once: RefCell::new(std::collections::HashSet::new()),
            theme_id: RefCell::new(None),
            theme_values: RefCell::new(std::collections::HashMap::new()),
            link_permitted: RefCell::default(),
            resolved_paths: RefCell::default(),
            url_types: RefCell::default(),
            actions_failure: RefCell::new(None),
            path_failure: Cell::new(None),
            templated_text: Cell::new(false),
        }
    }
}

/// Keep `err`, raised by the `<actions>` of a screen in the path being rendered, as the render's answer when it has a
/// status of its own (not a general error, which is written in place as Java does, nor a security error, which propagates)
/// and the response has not gone to the client: the shell above the screen has written its header by the time the
/// screen's actions run, but while it is held the error page and status can still replace it.
pub(super) fn note_actions_failure(state: &RenderState, err: &Error) {
    // a security error stops the render on its own and is never this answer
    let status = !super::sri::is_security(err)
        && !matches!(
            err.kind(),
            ErrorKind::General | ErrorKind::RollbackOnly | ErrorKind::Unavailable
        );
    if status && !crate::web::stream::committed() && state.actions_failure.borrow().is_none() {
        *state.actions_failure.borrow_mut() = Some(Error::of_kind(err.kind(), err.message()));
    }
}

/// Keep the status of `err`, which a screen of the request's path below the first raised and which was written in its
/// place, as the page's status (a 500, or a 503 when the database was unavailable). In an html or text render the
/// response is the page, and the screen the request addresses is that screen or under it, so the page has lost its own
/// content: it is no page to answer 200 for, nor for a cache to keep. A section or an included screen that fails is
/// written in place with the page's status as before, as Java does (the first screen's failure is the render's, a 500
/// already); a qvt or tui client shows a subscreen's error inside the parents it keeps.
pub(super) fn note_path_failure(state: &RenderState, err: &Error) {
    if matches!(state.output_kind, OutputKind::Html | OutputKind::Text) && state.path_failure.get().is_none() {
        state.path_failure.set(Some(web::status_for(err)));
    }
}

thread_local! {
    static ACTIVE: RefCell<Vec<Rc<RenderState>>> = const { RefCell::new(Vec::new()) };
}

pub(super) struct ActiveGuard;

impl ActiveGuard {
    pub(super) fn install(state: Rc<RenderState>) -> Self {
        ACTIVE.with(|stack| stack.borrow_mut().push(state));
        Self
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        ACTIVE.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

/// How many screen renders are in progress on this thread (renders nest: a screen rendered inside a service a render
/// called). An artifact frame keeps it, so a check can tell code a service runs from a widget of a render begun since.
pub(crate) fn active_depth() -> usize {
    ACTIVE.with(|stack| stack.borrow().len())
}

/// Run `body` with a qvt render of `info` in progress, as a `.qvt` request of its path makes one before it sends the
/// static template, without rendering anything: the actions transition builds the template under it, so the template is
/// the one that request sends.
pub(super) fn with_qvt_render<R>(
    factory: &Arc<ExecutionContextFactory>,
    facade: &Arc<ScreenFacade>,
    info: Arc<ScreenUrlInfo>,
    body: impl FnOnce(&RenderState) -> R,
) -> R {
    let mode = "qvt".to_string();
    let (content_type, encoding) = output_type(facade, &info, &mode);
    let state = Rc::new(RenderState::new(factory, facade, info, mode, content_type, encoding));
    let _active = ActiveGuard::install(Rc::clone(&state));
    body(&state)
}

/// Whether the code running now is a preview's proposed text (plans/archive/Security-Review-Low.md SEC-AI-102): an overlay is
/// held and the screen whose code runs is one built from its text. That screen is the nearest screen frame above the
/// last service frame, so a service the text calls runs its own code as ever, and any path that runs the screen's
/// actions under its frame (a render, a transition, the menu data, a form or tree's data) is covered; or, with no
/// service running its own code, the screen the render is at ([`super::definition::ScreenDef::proposed`]). Its
/// actions, widget and condition expressions, forms, trees and transitions alike run on the preview's allow-list host
/// then ([`crate::script::preview`]); a script's `disableAuthz()`, of a find or a service call too, and a change of user
/// are refused (`script::host::refuse_locked_authz`), and authorization is required while it renders.
pub(crate) fn proposed_running() -> bool {
    if !super::overlay::active() {
        return false;
    }
    let on_stack = ExecutionContext::with_current(ExecutionContext::screen_above_service)
        .flatten()
        .is_some_and(|location| super::overlay::is_proposed(&location));
    if on_stack {
        return true;
    }
    let proposed = with_current_render(|state| {
        let defs = &state.url_info.path_defs;
        match state.override_def.borrow().as_ref() {
            Some(def) => def.proposed,
            None => defs.get(state.screen_path_index.get()).is_some_and(|def| def.proposed),
        }
    })
    .unwrap_or(false);
    proposed && !ExecutionContext::with_current(ExecutionContext::in_service_body).unwrap_or(false)
}

/// Authorization required until the guard drops, for the work of a definition that stands at a preview's proposed
/// text; nothing for another (SEC-AI-102).
pub(super) fn require_if_proposed(def: &ScreenDef) -> Option<crate::context::AuthzScope> {
    if def.proposed {
        ExecutionContext::with_current(ExecutionContext::require_authz)
    } else {
        None
    }
}

/// Run `body` with the render in progress on this thread, if there is one.
pub fn with_current_render<R>(body: impl FnOnce(&RenderState) -> R) -> Option<R> {
    let state = ACTIVE.with(|stack| stack.borrow().last().cloned())?;
    Some(body(&state))
}

/// `sri.sendRedirectAndStopRender`: redirect and skip the screen. A standalone mode, which a
/// client router fetches, gets 205 and `X-Redirect-To` instead of a 302. Both answers go through
/// the same location rule, including when no execution context is entered: then there is no
/// `http-host`, so an `http(s)` URL is still reduced.
pub fn send_redirect_and_stop_render(url: &str) {
    let base = web::base_url();
    let location = if url.starts_with('/') && !url.starts_with("//") {
        format!("{}{url}", base.trim_end_matches('/'))
    } else {
        url.to_string()
    };
    let standalone = with_current_render(|state| {
        state.dont_do_render.set(true);
        state.always_standalone
    })
    .unwrap_or(false);
    let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()));
    let location = match factory.as_deref() {
        Some(factory) => http_redirect_location(factory, &location),
        None => redirect_location(&location, true),
    };
    if standalone {
        web::send_reset_content(&location);
    } else {
        web::send_redirect(&with_query(location, &BTreeMap::new()));
    }
}

/// Java's `ScreenRenderImpl.sendHttpRedirect`: the `Location` of a screen redirect.
///
/// The location is sanitized (Java's `WebUtilities.sanitizeRedirectLocation`: no CR, LF or NUL, so a
/// value cannot split the header). An `http(s)` target is reduced to its path and query when the webapp
/// names no `http-host` (the default). That path is kept only when it starts with a single `/` and holds
/// no `\`, so `//phish` and `/\evil.com` become `/`. A URL Java's `URI.create` rejects — a space, or
/// another character outside the URI set — becomes `/` too, as Java's catch does. With an `http-host`
/// the absolute target is sent, as Java sends it.
///
/// A target that is not a path of this site and not an `http(s)` URL — a protocol-relative one, another scheme, or
/// a path with a `\` or a tab in it — goes to the root. Java sends those as they are; the port does not, and the difference is
/// recorded in `plans/Parity-Diffs.md`.
pub(super) fn http_redirect_location(factory: &ExecutionContextFactory, location: &str) -> String {
    let reduce = factory.webapp_setting(WEBAPP, "http-host").is_empty();
    redirect_location(location, reduce)
}

/// [`http_redirect_location`] with the host decision already made. `reduce_http` is true when the webapp
/// names no `http-host`, and when no execution context is entered.
fn redirect_location(location: &str, reduce_http: bool) -> String {
    let mut clean = String::with_capacity(location.len());
    for ch in location.chars() {
        if ch != '\r' && ch != '\n' && ch != '\0' {
            clean.push(ch);
        }
    }
    let clean = clean.trim();
    if clean.is_empty() {
        return "/".to_string();
    }
    if clean.starts_with("http://") || clean.starts_with("https://") {
        if reduce_http {
            if !uri_create_accepts(clean) {
                return "/".to_string();
            }
            return site_path(url_path_and_query(clean));
        }
        return clean.to_string();
    }
    // a browser reads a `\` in a path as a `/` and leaves a tab out
    let path = clean.split(['?', '#']).next().unwrap_or(clean);
    if clean.starts_with("//") || has_scheme(clean) || path.contains(['\\', '\t']) {
        return "/".to_string();
    }
    clean.to_string()
}

/// A reduced `http(s)` target stays only when its path starts with a single `/` and holds no backslash.
/// `//phish` is another host once a browser sees it, and so is `/\evil.com`.
fn site_path(path_and_query: String) -> String {
    let path = path_and_query
        .split_once('?')
        .map_or(path_and_query.as_str(), |(path, _)| path);
    if path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') {
        path_and_query
    } else {
        "/".to_string()
    }
}

/// Whether Java's `URI.create` accepts `url`. The legal set is Java's unreserved, reserved and `#`,
/// plus a `%` escape and a non-ASCII character that is not a space or a control.
fn uri_create_accepts(url: &str) -> bool {
    let mut chars = url.chars();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match (chars.next(), chars.next()) {
                (Some(high), Some(low)) if high.is_ascii_hexdigit() && low.is_ascii_hexdigit() => {}
                _ => return false,
            }
            continue;
        }
        if !uri_char(ch) {
            return false;
        }
    }
    true
}

fn uri_char(ch: char) -> bool {
    if ch.is_ascii_alphanumeric() {
        return true;
    }
    if matches!(
        ch,
        '-' | '_'
            | '.'
            | '!'
            | '~'
            | '*'
            | '\''
            | '('
            | ')'
            | ','
            | ';'
            | ':'
            | '$'
            | '&'
            | '+'
            | '='
            | '?'
            | '/'
            | '['
            | ']'
            | '@'
            | '#'
    ) {
        return true;
    }
    !ch.is_ascii() && !ch.is_control() && !ch.is_whitespace()
}

/// The path and query of an `http(s)` URL, or `/` when it has no path: Java's `URI` and its
/// `getRawPath` and `getRawQuery`.
fn url_path_and_query(url: &str) -> String {
    let after = url.split_once("://").map_or("", |(_, rest)| rest);
    // past the host and port
    let rest = after.trim_start_matches(|ch| !matches!(ch, '/' | '?' | '#'));
    let (path, query) = match rest.split_once('?') {
        Some((path, query)) => (path, Some(query.split('#').next().unwrap_or(""))),
        None => (rest.split('#').next().unwrap_or(""), None),
    };
    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    };
    match query {
        Some(query) if !query.is_empty() => format!("{path}?{query}"),
        _ => path,
    }
}

/// Whether a location names a scheme, as `URI.create` reads one: letters, then letters, digits, `+`, `-`
/// and `.`, then a colon.
fn has_scheme(location: &str) -> bool {
    let Some((name, _)) = location.split_once(':') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '+' || ch == '-' || ch == '.')
}

/// `ec.web.saveScreenLastInfo`: remember `path`, or the screen being rendered, with the request parameters, for a
/// later `screen-last` response such as the one after login.
pub fn save_screen_last_info(path: Option<&str>) {
    let current = with_current_render(|state| state.url_info.full_path_url());
    if let Some(path) = path.map(str::to_string).or(current) {
        user::session::save_screen_last(&path, web::parameters());
    }
}

/// Appends the script samples of a render job when it ends ([`crate::script::oxide::sampler`]).
struct SampleFlush<'a>(&'a str);

impl Drop for SampleFlush<'_> {
    fn drop(&mut self) {
        crate::script::oxide::sampler::flush(self.0);
    }
}

/// Resolve and run one job. Anything written is in the thread's web slot.
///
/// A job with a `moquiPreview` token on a dev instance renders from the proposed text the token names (F14,
/// plans/archive/design-dev-aide.md 13.3): under the read fence, so nothing it runs writes, and framed by the page that asked.
/// The `Content-Security-Policy` of a preview of proposed screen text, which replaces the conf's: framed by the app
/// only, and nothing it loads (an image, a style's `url()`, a font, a fetch or a socket) goes to another site, so what
/// a proposed screen shows does not leave with no click (plans/archive/Security-Review-Low.md SEC-AI-102). Scripts and styles
/// of the page's own origin and inline ones run as on any page.
pub(crate) const PREVIEW_POLICY: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; \
     style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; object-src 'none'; base-uri 'none'; \
     frame-ancestors 'self'; form-action 'self';";

/// The policy of a page stamped for the screen builder's canvas: the shipped one, framed by the app.
const STAMPED_POLICY: &str = "frame-ancestors 'self'; form-action 'self'; object-src 'none'; base-uri 'none'; \
     script-src 'self' 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'; worker-src 'self' blob:";

pub(crate) fn run_job(factory: &Arc<ExecutionContextFactory>, job: &Job<'_>) -> Result<(), Error> {
    let _profile = crate::telemetry::profile::request(job.path);
    let _samples = SampleFlush(job.path);
    let mut token = text_of(job.parameters.get("moquiPreview"));
    if token.is_empty() {
        token = job.request.header("x-moqui-preview").unwrap_or_default().to_string();
    }
    // the screen builder's canvas: each widget's source stamped on what it writes (F10)
    let mut aide = text_of(job.parameters.get("moquiAide"));
    if aide.is_empty() {
        aide = job.request.header("x-moqui-aide").unwrap_or_default().to_string();
    }
    let stamped = aide == "source"
        && crate::devtools::is_dev_instance()
        && crate::user::current_user_id()
            .ok()
            .flatten()
            .is_some_and(|user| crate::devtools::dev_aide_user(factory, &user));
    let run = || {
        if stamped {
            web::set_header("Content-Security-Policy", Some(STAMPED_POLICY));
            super::stamp::with(|| run_job_now(factory, job))
        } else {
            run_job_now(factory, job)
        }
    };
    if let Some(overlay) = super::overlay::for_token(factory, &token) {
        web::set_header("Content-Security-Policy", Some(PREVIEW_POLICY));
        let _fence = crate::entity::fence::enter("a preview of proposed screen text");
        let result = super::overlay::with(overlay, run);
        preview_response();
        return result;
    }
    run()
}

/// A preview's response, whatever its render set (plans/archive/Security-Review-Low.md SEC-AI-102): the preview's policy again,
/// no `Refresh` header (a timed redirect the Location rule would not see), and a redirect only to this site (a relative
/// path, or this host), else a 403 with no Location. It backs up the allow-list host, which gives the proposed text no
/// `ec.web` member to set either. A `<meta http-equiv="refresh">` in the body would need raw output of the proposed
/// text, which a preview never writes (its `encode="false"` text is encoded, SEC-AI-82, and its code has no response
/// write), so the header is the one place left.
pub(super) fn preview_response() {
    web::set_header("Content-Security-Policy", Some(PREVIEW_POLICY));
    web::set_header("Refresh", None);
    for location in web::response_header_values("Location") {
        let local = location.starts_with('/') && !location.starts_with("//") && !location.starts_with("/\\");
        if !local && !same_origin(&location) {
            web::set_header("Location", None);
            web::set_status(403);
            break;
        }
    }
}

fn run_job_now(factory: &Arc<ExecutionContextFactory>, job: &Job<'_>) -> Result<(), Error> {
    let _origin = gate::OriginGuard::install(job.options.origin.clone(), job.header_authenticated);
    let facade = ScreenFacade::of(factory);
    // An always-standalone JSON mode (`tui`) renders only the last level. Without a `lastStandalone` the walk would
    // otherwise render the webroot shell, whose html text is not a JSON array. The mode may come from the
    // render-mode argument or a `renderMode` parameter, known now, or from the path's query or extension, known once
    // the path is parsed.
    let standalone_json = |mode: Option<String>| {
        mode.is_some_and(|mode| {
            let mode = canonical_render_mode(&mode);
            facade.is_always_standalone(mode) && facade.output_kind(mode) == OutputKind::Json
        })
    };
    let mut last_standalone = parse_last_standalone(&text_of(job.parameters.get("lastStandalone")), 0);
    if last_standalone == 0 && standalone_json(requested_mode(job, None)) {
        last_standalone = 1;
    }
    let url_span = crate::telemetry::profile::span("phase", "url");
    let mut info = ScreenUrlInfo::parse(factory, job.root, job.path, last_standalone)?;
    if last_standalone == 0 && standalone_json(requested_mode(job, Some(&info))) {
        info = ScreenUrlInfo::parse(factory, job.root, job.path, 1)?;
    }
    check_web_settings(&info)?;
    if job.enforce_request_checks {
        // a transition runs only at its own path: not through the FOP servlet, which renders screens to PDF, and not
        // with names after it that it declares no path-parameter for, but a read-only one and one under a screen that
        // takes extra path, as the REST and menu-data transitions do (SEC-WEB-81)
        if let Some(reason) = refused_transition_path(job, &info) {
            web::send_json_error(404, reason);
            return Ok(());
        }
        // the host's path rules and rate limits for the path the request reached, where that is not the path it was
        // sent with: the FOP prefix, a search path, an alias, a token route's base, the extra path after a transition
        if let Some(refused) = web::reached::refused(&reached_paths(&facade, &info)) {
            let text = if refused.status == 429 {
                "too many requests"
            } else {
                "not found"
            };
            web::send_json_error(refused.status, text);
            if let Some(seconds) = refused.retry_after {
                web::add_header("Retry-After", seconds.to_string());
            }
            return Ok(());
        }
        if let Some(allow) = refused_method(job.method, &info) {
            web::send_json_error(405, &format!("Method {} is not supported", job.method));
            web::add_header("Allow", allow.join(", "));
            return Ok(());
        }
    }
    // a shared device opens only its route group, before anything of the target runs (user/device.rs)
    user::device::check_route(&info)?;
    if job.enforce_request_checks && (redirect_to_https(factory, job, &info) || redirect_to_login(factory, job, &info)?)
    {
        return Ok(());
    }
    check_authentication(&info)?;
    drop(url_span);
    let reads_only = script::preview::ScreensRead::held();
    if reads_only && (info.file_resource.is_some() || info.target_transition_name.is_some()) {
        return Err(super::statics::not_run(&info.target_screen.location));
    }
    // Under a screen that says include-child-content a text file or template renders inside the screens, with the
    // request in the context; a binary file is still sent.
    let child_content = info.file_resource.as_ref().filter(|file| {
        info.target_screen.include_child_content
            && (super::static_files::is_template(factory, file) || super::static_files::is_text(file))
    });
    if let Some(file) = info.file_resource.as_ref().filter(|_| child_content.is_none()) {
        // a version parameter that is the file's digest (an integrity hash) must be this file's for the long cache
        let versioned = super::static_files::asked_version(factory, file, &text_of(job.parameters.get("v")))?;
        let started = Instant::now();
        if file.ends_with(".qvue") && super::qvue_bundle::asked(job.request) {
            super::qvue_bundle::answer_file(factory, job.request, file, versioned)?;
        } else {
            super::static_files::respond(factory, job.request, file, versioned)?;
        }
        web::mark_static_file();
        if info.target_screen.track_artifact_hit && web::output_status() == 200 {
            record_content_telemetry(file, started);
        }
        return Ok(());
    }

    let _suite = super::suites::enter_page(&info, Some(job.request));
    // what the page the request is of was opened for, where the request does not say it itself (root_parameters.rs)
    web::set_page_parameters(super::root_parameters::named_in(job.request));
    let filled = super::root_parameters::filled(job, &info);
    let with_page = filled.as_ref().map(|parameters| Job { parameters, ..*job });
    let job = with_page.as_ref().unwrap_or(job);

    // Parameters live in a context frame for the request, so nothing leaks into the next one.
    // `context` names the context itself, so a parameter of that name (GitHub's commit status field, which outside CI
    // posts) is not put there: it stays among the request's parameters, which a REST service and a transition's
    // service call read
    let _frames = push_request_values(job.parameters, &info, info.transition(Some(job.method)))?;

    // the records this request reads, for the tab it is of (watch.rs); a render within it is not what the tab shows
    let own = || crate::watch::link_request() && job.request.header(crate::watch::TAB_HEADER).is_some();
    let (reading, _paused) = if job.enforce_request_checks || own() {
        (crate::watch::reading(job.request, factory.entity()), None)
    } else if job.options.noted {
        (None, None)
    } else {
        (None, Some(crate::watch::read::pause()))
    };
    let watch = |reading: Option<crate::watch::Reading>| {
        if let Some(reading) = reading {
            reading.done();
        }
    };

    if info.target_transition_name.is_some() {
        if job.screens_only {
            web::send_json_error(404, "A screen was asked for, and this path is a transition");
            return Ok(());
        }
        let reading = reading.filter(|_| info.transition(Some(job.method)).is_some_and(|found| found.read_only));
        if let Some(reading) = &reading {
            reading.announce(web::shows_once());
        }
        run_transition(factory, job, info)?;
        watch(reading);
        return Ok(());
    }

    let picked = pick_render_mode(&facade, job, &info)?;
    let client = client_mode(job.request, &mode_screen(&info, &picked), &picked);
    let negotiated = client.is_some();
    let mode = client.unwrap_or(picked);
    crate::telemetry::profile::set_mode(&mode);
    let rendered = mode_screen(&info, &mode);
    if !rendered.allows_render_mode(&mode) {
        // A qvue-only screen still answers tui: one placeholder, so the screen list stays a document.
        if facade.output_kind(&mode) == OutputKind::Json {
            return tui_unsupported_screen(&info);
        }
        // A qvue-only screen asked for in html under Standard's /apps (its menu, a link, a bookmark) opens at the same path
        // in Material, which renders it, rather than a 404 naming the screen's file
        // (plans/ui-review-dev-aide-workspace.md DEVW-UI-002).
        if mode == "html" && rendered.allows_render_mode("qvue") {
            if let Some(rest) = job.request.path.split('?').next().unwrap_or("").strip_prefix("/apps/") {
                let query: BTreeMap<String, String> = job.request.query.iter().cloned().collect();
                save_messages();
                web::send_redirect(&with_query(format!("/qapps/{rest}"), &query));
                return Ok(());
            }
        }
        return Err(Error::of_kind(
            ErrorKind::NotFound,
            format!("render mode {mode} is not supported by {}", rendered.location),
        ));
    }
    // A parent level the shell or the terminal client loads for a page below it that the user may open, when the level
    // itself is refused them: its placeholders alone, with nothing of its own run or written (frame.rs).
    if super::frame::serve_frame(factory, job, &info, &mode) {
        return Ok(());
    }
    let page = super::frame::level_page(factory, job, &info, &mode);
    let (content_type, encoding) = output_type(&facade, &info, &mode);
    let state = Rc::new(RenderState::new(factory, &facade, info, mode, content_type, encoding));
    state
        .mode_by_option
        .set(job.render_mode.is_some_and(|mode| !mode.is_empty()));
    state.saved_find.borrow_mut().given = job.saved_find.map(str::to_string);
    if let Some(page) = page {
        let _ = state.page_path.set(page.full_path.clone());
    }
    let _active = ActiveGuard::install(Rc::clone(&state));
    // A screen marked server-static for qvt is sent as a template that holds no request data, from the cache.
    // Record history after the send: a later failure must not record a screen the user did not get.
    let libraries = rendered.client_libraries("qvt");
    if state.render_mode == "qvt" && super::statics::serve_template(&state, job.request, job.path)? {
        if !libraries.is_empty() {
            web::add_header("X-Moqui-Libraries", libraries.join(","));
        }
        record_history(factory, job, &state);
        return Ok(());
    }
    if reads_only {
        return Err(super::statics::not_run(&state.url_info.target_screen.location));
    }
    // the rows of one view of a list alone: a second render of the page the user has, which changes nothing
    let rows_asked = (state.render_mode == "qvt")
        .then(|| super::list_rows::asked(job.parameters))
        .flatten();
    let _only_reads = rows_asked.as_ref().map(|asked| {
        state.list_rows.ask(asked.clone());
        crate::entity::fence::enter_firm(format!("the {} view of a list", asked.view))
    });
    // a qvue asked for as its bundle: the text the render writes is compiled in its place, so it is kept whole
    let bundle = state.render_mode == "qvue" && super::qvue_bundle::asked(job.request);
    if !bundle && rows_asked.is_none() {
        arm_stream(job, &facade, &state);
    }
    if let Some(reading) = &reading {
        reading.announce(web::shows_once());
    }
    let begin = state.url_info.begin_transaction;
    let timeout = state.url_info.transaction_timeout;
    in_transaction(begin, timeout, || render_screens(&state, &facade))?;
    super::list_rows::answer(&state);
    watch(reading);
    // a response sent as it was written got these headers when its head went (arm_stream)
    if !web::stream::committed() {
        if matches!(state.render_mode.as_str(), "qvue" | "qjs" | "qvt")
            && !libraries.is_empty()
            && web::output_status() == 200
        {
            web::add_header("X-Moqui-Libraries", libraries.join(","));
        }
        add_client_component_headers(&state);
        if negotiated && web::output_sent() && web::output_status() == 200 {
            web::add_header("X-Moqui-Qvt", state.render_mode.clone());
        }
        add_server_static_header(&state);
        if bundle {
            super::qvue_bundle::answer_render(&state, job.request);
        }
    }
    record_history(factory, job, &state);
    Ok(())
}

/// Let the response go to the client as the render writes it, once it passes the conf's `stream-threshold`
/// (docs/ui/Screen-Output.md): only for the request's own render (not a render mode an option asked for, which a PDF
/// or an error page is) in an html or text mode, which never rewinds what it wrote. A binary, vue or JSON mode keeps
/// its response whole, and so does a client component (qvue, qjs): the client makes the component from the whole text,
/// and its headers (`add_client_component_headers`) are added after the render. The render's own late headers are added
/// when the head goes.
fn arm_stream(job: &Job<'_>, facade: &ScreenFacade, state: &Rc<RenderState>) {
    let streams = job.render_mode.is_none()
        && !crate::watch::check::checking()
        && !state.binary
        && matches!(state.output_kind, OutputKind::Html | OutputKind::Text)
        && !matches!(state.render_mode.as_str(), "qvue" | "qjs")
        && web::stream::arm(facade.conf().stream_threshold);
    if !streams {
        return;
    }
    let state = Rc::clone(state);
    web::stream::on_head(Box::new(move |head| {
        if server_static_marked(&state, head.status) {
            head.headers.push((
                "Cache-Control".to_string(),
                super::statics::server_static_cache_control(),
            ));
        }
        Ok(())
    }));
}

/// The screen whose `render-modes` must name `mode`: the target, except in qvt for a target that a default subscreen item
/// chose below the screen the server renders. A qvt screen writes `m-subscreens-active` for what is under it, and the
/// client asks for each level below as its own request (the shell, `moqui.loadComponent`), so a parent's own render (its
/// menu and container) does not depend on the modes of a default subscreen levels down: then it is the deepest screen the
/// path names, or the first one that renders when the render starts below it (a `lastStandalone` render of the leaf).
/// A request that names the leaf, or renders it, is checked against the leaf.
fn mode_screen(info: &ScreenUrlInfo, mode: &str) -> Arc<ScreenDef> {
    let defaults = info.full_path.len().saturating_sub(info.minimal_path.len());
    let count = info.path_defs.len();
    if mode != "qvt" || defaults == 0 || count == 0 || defaults >= count {
        return Arc::clone(&info.target_screen);
    }
    let named = count - defaults - 1;
    Arc::clone(&info.path_defs[named.max(info.render_path_difference).min(count - 1)])
}

/// Record static content timing without retaining request parameters.
fn record_content_telemetry(location: &str, started: Instant) {
    let content_type = super::static_files::media_type(location.rsplit('/').next().unwrap_or(location));
    if let Some(telemetry) = crate::telemetry::current() {
        telemetry.record_artifact(
            "AT_XML_SCREEN_CONTENT",
            location,
            "view",
            Some(content_type),
            started.elapsed().as_secs_f64(),
        );
    }
}

/// The client mode a `.qvt` request takes instead, as the `/qapps` router picks one from the menu data: `moqui.loadComponent` sends
/// `X-Moqui-Client-Modes: qvue,qjs` when it loads a screen whose render modes it does not know (an `m-dynamic-container` or
/// `m-dynamic-dialog`, a tray tab, a quick-create kind), and the first of those the target screen names in its `render-modes` is
/// rendered, with `X-Moqui-Qvt` saying which. A screen whose modes are `all` or name neither stays qvt, and a request without the
/// header gets the mode of its extension.
fn client_mode(request: &WebRequest, target: &ScreenDef, picked: &str) -> Option<String> {
    if picked != "qvt" {
        return None;
    }
    request
        .header("X-Moqui-Client-Modes")?
        .split(',')
        .map(str::trim)
        .find(|mode| matches!(*mode, "qvue" | "qjs") && target.render_modes.iter().any(|named| named == mode))
        .map(str::to_string)
}

/// A screen that says `server-static` for a mode other than the qvt family gets the cache header, as in Java: it is right only for output
/// that does not vary. The subscreens-only case the schema marks by itself is not sent that way for html, whose page holds the navbar of the user.
fn add_server_static_header(state: &RenderState) {
    if web::output_sent() && server_static_marked(state, web::output_status()) {
        web::add_header("Cache-Control", super::statics::server_static_cache_control());
    }
}

/// Whether a written response with `status` is a server-static page of its mode, which a cache may keep.
fn server_static_marked(state: &RenderState, status: u16) -> bool {
    let def = &state.url_info.target_screen;
    let mode = state.render_mode.as_str();
    if matches!(mode, "qvt" | "qjs" | "qvue") || def.server_static_auto || status != 200 {
        return false;
    }
    def.server_static
        .iter()
        .any(|name| name == "all" || canonical_render_mode(name) == mode)
}

/// The qvt family answers a client that builds a component from the text. A merged response is for one user and one
/// request, so it is never cached, and `X-Moqui-Qvt` names how the client handles the text: `merged-fragment` is a
/// template with the request's values in it. (A server-static template says `static-template` and caches.) A public
/// island's component ([`is_public_island`]) is the exception: it is cacheable, so the request makes no session.
fn add_client_component_headers(state: &RenderState) {
    if !matches!(state.render_mode.as_str(), "qvt" | "qjs" | "qvue") || !web::output_sent() {
        return;
    }
    let status = web::output_status();
    if status != 200 {
        // A status the screen's actions set (a 404, a 503) is still one user's render, and is never cached either.
        if !(300..400).contains(&status) && web::response_header_values("Cache-Control").is_empty() {
            web::add_header("Cache-Control", "private, no-store");
        }
        return;
    }
    if is_public_island(state) {
        // the screen's own Cache-Control stands (its no-store keeps it uncached; a declined session is still dropped)
        if web::response_header_values("Cache-Control").is_empty() {
            web::add_header("Cache-Control", super::statics::server_static_cache_control());
        }
        return;
    }
    web::add_header("Cache-Control", "private, no-store");
    if state.render_mode == "qvt" {
        web::add_header("X-Moqui-Qvt", "merged-fragment");
        if state.url_info.target_screen.update_in_place {
            web::add_header(IN_PLACE_HEADER, "true");
        }
    } else if is_static_component(state) {
        web::add_header(STATIC_COMPONENT_HEADER, "true");
    }
}

/// The header of a merged `.qvt` answer of a screen updated in place (all but `update-in-place="false"`): the client may put another
/// answer of the screen in the place of this one without making its components anew (`moqui.inPlace`).
pub(crate) const IN_PLACE_HEADER: &str = "X-Moqui-In-Place";

/// The header that tells the `/qapps` client a `.qvue` or `.qjs` answer is the same for everyone, so it may keep the
/// component in the page (`moqui.componentCache`) while the HTTP answer stays `private, no-store` for a signed-in user.
pub(crate) const STATIC_COMPONENT_HEADER: &str = "X-Moqui-Server-Static";

/// Whether a `.qvue` or `.qjs` answer is of a screen that says `server-static` for that mode itself (not a placeholder
/// screen's automatic case): its text does not vary by user or request.
fn is_static_component(state: &RenderState) -> bool {
    let mode = state.render_mode.as_str();
    let target = &state.url_info.target_screen;
    matches!(mode, "qvue" | "qjs") && !target.server_static_auto && target.is_server_static(mode)
}

/// Whether a `.qvue` or `.qjs` answer is a public island's component, cacheable as an asset so that loading it makes no
/// session (impl-shop F72): the screen itself says `server-static` for the mode or declined its session
/// (`ec.web.declineSession()`), nobody is signed in, and the request brought no session of its own. Anything else (a
/// signed-in user, a request with a session, a screen that is neither) stays `private, no-store`, and its session is kept.
fn is_public_island(state: &RenderState) -> bool {
    let mode = state.render_mode.as_str();
    let target = &state.url_info.target_screen;
    // a placeholder screen is server-static by itself (`server_static_auto`), not because it says so
    matches!(mode, "qvue" | "qjs")
        && ((!target.server_static_auto && target.is_server_static(mode)) || user::session::session_declined())
        && user::session::session_made_for_request()
        && user::session::current_user_id().ok().flatten().is_none()
}

/// A screen the user got goes on the screen history, newest first, with its query, as Java's `saveScreenHistory`: not a
/// standalone screen, one that says `history="false"`, a fragment asked for with a negative `lastStandalone`, the rows of
/// a list's view, or a render with no socket. A qvt screen the `/qapps` shell loads counts, as Java counted the vapps fetches, and
/// the shell's page at the address of a screen that says so is that screen's.
fn record_history(factory: &ExecutionContextFactory, job: &Job<'_>, state: &RenderState) {
    let target = &state.url_info.target_screen;
    if !(job.enforce_request_checks || job.history)
        || !job.method.eq_ignore_ascii_case("get")
        || state.url_info.last_standalone < 0
        || state.list_rows.asked().is_some()
        || target.standalone
        || !target.history
        || matches!(state.render_mode.as_str(), "qjs" | "qvue")
        || web::output_status() != 200
        || crate::watch::check::checking()
    {
        return;
    }
    let mut path = state.url_info.full_path_url();
    // The sign-in pages are not places to return to.
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
    if [
        "Login",
        "SecondFactor",
        "FactorRecovery",
        "ChangePassword",
        "sso",
        "error",
        "rest",
        "rpc",
    ]
    .contains(&first)
    {
        return;
    }
    if first == "qapps"
        && ScreenUrlInfo::parse_page(factory, job.root, &path).is_ok_and(|shown| !shown.target_screen.history)
    {
        return;
    }
    let query: Vec<(String, String)> = job
        .request
        .query
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "moquiSessionToken" | "lastStandalone" | "renderMode"))
        .cloned()
        .collect();
    if !query.is_empty() {
        path = with_query(path, &query.into_iter().collect());
    }
    user::session::push_screen_history(&path);
}

fn render_screens(state: &RenderState, facade: &ScreenFacade) -> Result<(), Error> {
    let info = &state.url_info;
    let defs = &info.path_defs;
    let last = defs.len().saturating_sub(1);
    // A screen that the user is not in the group of runs none of its actions, and the request is refused before any runs.
    // The default screens under the one a qvt request names are not refused here: the client asks for each level on its
    // own, so the parent still renders, and the level below is refused when it is asked for.
    let available = available_screens(info);
    let defaults = info.full_path.len().saturating_sub(info.minimal_path.len());
    if state.render_mode != "qvt" || available < defs.len().saturating_sub(defaults) {
        path_items_available(info, defs.len())?;
    }
    // The saved find of the request or the user's default for the target, before any action reads its parameters.
    super::saved_finds::apply_on_render(state)?;
    // before the path's actions run, as a default is chosen for a page asked for
    if state.render_mode == "tui" && info.target_screen.update_in_place {
        *state.opened_from.borrow_mut() = super::url::opened_from(&state.factory, info);
    }
    // what was held before the path's actions (a failed login of the request, which goes on anonymous) is not the
    // path's refusal: only an error its always-actions or pre-actions add stops it
    let mark = error_mark();
    {
        // always-actions for every screen in the path, each under the frames of the screens above it. Once one leaves an
        // error (a record-scope guard's `<return error="true">`), the screens below are still entered (and decided) but
        // run none of theirs, which could take the refusal back (NEW-1).
        let mut frames = Frames::untracked();
        for (index, def) in defs.iter().enumerate() {
            frames.enter_screen(def, index == last)?;
            state.screen_path_index.set(index);
            if let Some(actions) = def
                .always_actions
                .as_ref()
                .filter(|_| index < available && !path_error_since(mark))
            {
                let _required = require_if_proposed(def);
                actions.run()?;
            }
        }
    }

    // the terminal client keeps what the page was opened for, and names it in what it asks from there
    if state.render_mode == "tui" {
        super::root_parameters::tell(info);
    }
    super::root_parameters::note(info);

    // A screen that sets saveFilename makes the response a download.
    if let Some(filename) = script::context_value("saveFilename").map(|value| text_of(Some(&value))) {
        if !filename.is_empty() {
            let safe: String = filename
                .chars()
                .map(|ch| {
                    if ch.is_ascii_graphic() && !matches!(ch, '"' | '\\' | ';') {
                        ch
                    } else {
                        '_'
                    }
                })
                .collect();
            web::add_header(
                "Content-Disposition",
                format!(
                    "attachment; filename=\"{safe}\"; filename*=utf-8''{}",
                    encode_component(&filename)
                ),
            );
        }
    }

    // Screens before the render start only sit on the stack, unless the mode is always standalone:
    // then the parents' pre-actions run too, from the third screen on (not webroot and apps).
    // A mode asked for by option (the terminal client), not by a url extension, counts as asking for the mode too: only
    // the last screen is the client's level, so a parent's pre-actions (My Account's partyId) run for it.
    let asked_mode = info.target_render_mode.is_some() || state.mode_by_option.get();
    let first_pre = if asked_mode && facade.is_always_standalone(&state.render_mode) && defs.len() > 2 {
        2
    } else {
        info.render_path_difference
    };
    {
        let mut frames = Frames::untracked();
        for (index, def) in defs.iter().enumerate() {
            frames.enter_screen(def, index == last)?;
            if index >= first_pre {
                state.screen_path_index.set(index);
                if let Some(actions) = def
                    .pre_actions
                    .as_ref()
                    .filter(|_| index < available && !path_error_since(mark))
                {
                    let _required = require_if_proposed(def);
                    actions.run()?;
                }
            }
        }
    }
    if state.dont_do_render.get() || web::output_sent() {
        return Ok(());
    }
    // An error the always-actions or pre-actions of the path left is the request's refusal: the first screen rendered
    // writes it and no screen's `<actions>` run, so an `ignore-error` call or a `clearErrors()` in them cannot take it
    // back and show the widgets of a record the guard refused (NEW-1).
    if path_error_since(mark) {
        state
            .stopped
            .borrow_mut()
            .extend(info.render_defs().iter().map(|def| def.location.clone()));
    }

    // Past always-actions and pre-actions it is too late to supply a required parameter.
    for def in info.render_defs() {
        for parameter in def.parameters.iter().filter(|parameter| parameter.required) {
            if is_empty(script::context_value(&parameter.name).as_ref()) {
                ExecutionContext::with_current(|ec| {
                    ec.message()
                        .add_error(format!("Required parameter missing ({})", parameter.name));
                });
                state.stopped.borrow_mut().push(def.location.clone());
            }
        }
    }
    // The screens above the render start stay on the artifact stack so the screens below inherit. Each must be a
    // subscreens item the user may have, as Java's doActualRender checks `isValidInCurrentContext`; so must the first
    // screen rendered (a lastStandalone render starts at the last), which no `sri.renderSubscreen` decides.
    path_items_available(info, (info.render_path_difference + 1).min(defs.len()))?;
    let mut inherited = Frames::default();
    for def in defs[..info.render_path_difference.min(defs.len())].iter() {
        inherited.push_screen(def, false)?;
        inherited.hit_detail(Some(&state.content_type), true);
    }
    state.screen_path_index.set(info.render_path_difference);
    render_body(state)?;
    // a status from a path screen's <actions> answers as from its <pre-actions>, when the response is still held
    let failure = state.actions_failure.borrow_mut().take();
    if let Some(err) = failure {
        if web::discard_output() {
            return Err(err);
        }
    }
    // a path screen's failure, written in place, is the page's status when the response is still held
    if let Some(status) = state.path_failure.take() {
        web::fail_held_response(status);
    }
    Ok(())
}

/// How many screens of the path, from the root, are there for the user: those before the first whose subscreens item is
/// limited to a user group the user is not in.
fn available_screens(info: &ScreenUrlInfo) -> usize {
    let mut steps = info.path_defs.iter().zip(&info.full_path);
    let refused = steps.position(|(def, name)| {
        let item = def.subscreens.get(name);
        item.is_some_and(|item| !item.is_valid_in_current_context())
    });
    refused.map_or(info.path_defs.len(), |above| above + 1)
}

/// Refuse a path whose screens before `count` include a subscreens item limited to a user group the user is not in
/// (`SubscreensItem.userGroupId`, `isValidInCurrentContext`): the screens a render starts above or at, and every screen
/// of a transition's path.
pub(super) fn path_items_available(info: &ScreenUrlInfo, count: usize) -> Result<(), Error> {
    match info
        .path_defs
        .get(available_screens(info)..count.min(info.path_defs.len()))
    {
        Some([refused, ..]) => Err(Error::of_kind(
            ErrorKind::Unauthorized,
            format!("The screen {} is not available", refused.screen_name),
        )),
        _ => Ok(()),
    }
}

/// Render the first screen to render, which renders the ones below it through `sri.renderSubscreen`.
/// The output opens when the first text is written, or here when nothing was.
fn render_body(state: &RenderState) -> Result<(), Error> {
    state.list_rows.rendering();
    let is_target = state.url_info.path_defs.len() <= state.screen_path_index.get() + 1;
    script::with_screen_runner(|runner| super::sri::render_active_screen(state, runner, is_target))?;
    if state.binary {
        if !web::output_sent() && !state.dont_do_render.get() {
            let bytes = state.xlsx.borrow().to_bytes()?;
            web::send_bytes_with_headers(
                web::output_status(),
                vec![("Content-Type".to_string(), state.content_type.clone())],
                bytes,
            );
        }
        return Ok(());
    }
    let _output = crate::telemetry::profile::span("phase", "output");
    super::sri::flush_end_text(state);
    if state.output_kind == OutputKind::Json && !state.dont_do_render.get() {
        wrap_json_envelope(state);
    }
    if !web::output_sent() && !state.dont_do_render.get() {
        super::sri::start_output(state);
    }
    Ok(())
}

/// A screen whose `render-modes` omit `tui`. The document is one placeholder, not an error page.
fn tui_unsupported_screen(info: &ScreenUrlInfo) -> Result<(), Error> {
    let placeholder = serde_json::json!([{ "t": "placeholder", "text": "render-mode", "url": screen_path(info) }]);
    let body = json_envelope(info, placeholder, serde_json::json!({}), "", empty_messages());
    web::send_bytes_with_headers(
        200,
        vec![("Content-Type".to_string(), "application/json".to_string())],
        body.to_string().into_bytes(),
    );
    Ok(())
}

/// The outermost `tui` render: the root array becomes `c` of one envelope. A nested unit writes its own array
/// and does not come through here.
fn wrap_json_envelope(state: &RenderState) {
    if !web::output_sent() {
        web::start_output(&super::sri::content_type_header(state));
    }
    let raw = web::with_body(<[u8]>::to_vec);
    let nodes = json_root_array(&raw, &state.url_info);
    let mut envelope = json_envelope(
        &state.url_info,
        nodes,
        envelope_parameters(),
        &state.focus.borrow(),
        envelope_messages(),
    );
    if let Some(ago) = crate::watch::ago_words() {
        envelope["ago"] = ago;
    }
    // a save answered with one of them is answered with this page (`update_in_place` in the terminal client)
    let opened: Vec<serde_json::Value> = state
        .opened_from
        .borrow()
        .iter()
        .map(|from| serde_json::json!({ "path": from.path, "conditional": from.conditional }))
        .collect();
    if !opened.is_empty() {
        envelope["screen"]["openedFrom"] = opened.into();
    }
    web::replace_body(envelope.to_string().into_bytes());
}

/// The `tui` envelope of section 2.3 of the plan. Every string from the request or the screen is stripped of
/// controls; the nodes were stripped as they were written.
pub(super) fn json_envelope(
    info: &ScreenUrlInfo,
    nodes: serde_json::Value,
    parameters: serde_json::Value,
    focus: &str,
    messages: serde_json::Value,
) -> serde_json::Value {
    let strip = super::sri::strip_controls;
    let target = &info.target_screen;
    // localized and expanded as the menus and the path titles show it, so a `##` suffix does not show
    let title = level_title("", &target.default_menu_title).unwrap_or_else(|| target.screen_name.clone());
    // The whole path for the breadcrumb, and how many of its last names are an extra path (the wiki space and page after
    // Wiki/wiki), which are not levels the client asks the tabs of.
    let extra_path_count = if info.full_path.ends_with(&info.extra_path) {
        info.extra_path.len()
    } else {
        0
    };
    let path_list: Vec<String> = info.full_path.iter().map(|name| strip(name)).collect();
    let path_titles = path_titles(info);
    let render_modes: Vec<String> = target.render_modes.iter().map(|mode| strip(mode)).collect();
    // `json!` would serialize the rendered nodes, the parameters and the messages again by reference, a deep copy of
    // the document; they are moved in.
    let mut envelope = serde_json::Map::new();
    envelope.insert("v".to_string(), 1.into());
    let mut screen = serde_json::json!({
        "path": strip(&screen_path(info)),
        "pathList": path_list,
        "pathTitles": path_titles,
        "extraPathCount": extra_path_count,
        "title": strip(&title),
        "renderModes": render_modes,
        "standalone": info.render_path_difference,
    });
    // only what is not the rule, as nearly every screen is updated in place
    if !target.update_in_place {
        screen["updateInPlace"] = false.into();
    }
    envelope.insert("screen".to_string(), screen);
    envelope.insert("parameters".to_string(), parameters);
    envelope.insert("messages".to_string(), messages);
    envelope.insert("focus".to_string(), strip(focus).into());
    envelope.insert("c".to_string(), nodes);
    serde_json::Value::Object(envelope)
}

/// The menu title of each name of `pathList`, for the breadcrumb: the parent's `subscreens-item` menu-title, else the
/// screen's default-menu-title, localized and expanded as the menus title them (menu.rs). A name with no screen (a wiki
/// page, a transition), or whose title is empty or does not expand, keeps its name, which the screen URL decoded
/// (`Getting%20started` is `Getting started`).
fn path_titles(info: &ScreenUrlInfo) -> Vec<String> {
    let strip = super::sri::strip_controls;
    info.full_path
        .iter()
        .enumerate()
        .map(|(index, name)| {
            // path_defs starts with the root, so the screen of name `index` is `index + 1`
            let title = match (info.path_defs.get(index), info.path_defs.get(index + 1)) {
                (Some(parent), Some(def)) => {
                    let own = parent.subscreens.get(name).map_or("", |item| item.menu_title.as_str());
                    level_title(own, &def.default_menu_title)
                }
                _ => None,
            };
            match title {
                Some(title) => strip(&title),
                None => strip(name),
            }
        })
        .collect()
}

/// A level's menu title: the item's own, else the screen's; None when it is empty or fails to localize or expand.
fn level_title(own: &str, default: &str) -> Option<String> {
    let localized = match crate::l10n::localize(own).ok()? {
        title if title.trim().is_empty() => crate::l10n::localize(default).ok()?,
        title => title,
    };
    let title = if localized.contains("${") {
        script::expand(&localized).ok()?
    } else {
        localized
    };
    (!title.trim().is_empty()).then_some(title)
}

fn screen_path(info: &ScreenUrlInfo) -> String {
    if info.full_path.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", info.full_path.join("/"))
    }
}

pub(super) fn empty_messages() -> serde_json::Value {
    serde_json::json!({ "info": [], "errors": [], "validationErrors": [] })
}

/// The root array a level wrote. Bytes that are not one JSON array are logged and become one error node, so the
/// client still gets a document.
fn json_root_array(raw: &[u8], info: &ScreenUrlInfo) -> serde_json::Value {
    let trimmed = raw.trim_ascii();
    if trimmed.is_empty() {
        return serde_json::Value::Array(Vec::new());
    }
    match serde_json::from_slice::<serde_json::Value>(trimmed) {
        Ok(value) if value.is_array() => value,
        Ok(_) => {
            tracing::error!("Screen {} did not render a JSON array", screen_path(info));
            serde_json::json!([{"t":"error","text":"the screen did not render as JSON"}])
        }
        Err(err) => {
            tracing::error!("Screen {} did not render as JSON: {err}", screen_path(info));
            serde_json::json!([{"t":"error","text":"the screen did not render as JSON"}])
        }
    }
}

pub(super) fn envelope_parameters() -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (name, value) in web::parameters() {
        if matches!(value, Value::Object(_)) {
            continue;
        }
        let text = super::sri::strip_controls(&moqui_lib::object::to_plain_string(&value));
        map.insert(super::sri::strip_controls(&name), serde_json::Value::String(text));
    }
    map.remove("moquiSessionToken");
    let mut value = serde_json::Value::Object(map);
    web::strip_credential_parameters(&mut value);
    value
}

fn envelope_messages() -> serde_json::Value {
    let (info, errors, validation) = ExecutionContext::with_current(|ec| {
        let facade = ec.message();
        let mut info = Vec::new();
        let mut errors = Vec::new();
        for (index, text) in facade.messages().iter().enumerate() {
            let cleaned = super::sri::strip_controls(text);
            if matches!(facade.message_type(index), "danger" | "error") {
                errors.push(cleaned);
            } else {
                info.push(cleaned);
            }
        }
        let validation_text: Vec<String> = facade
            .validation_errors()
            .iter()
            .map(|error| error.message.clone())
            .collect();
        for error in facade.errors() {
            if !validation_text.iter().any(|message| message == error) {
                errors.push(super::sri::strip_controls(error));
            }
        }
        let validation: Vec<serde_json::Value> = facade
            .validation_errors()
            .iter()
            .map(|error| {
                serde_json::json!({
                    "form": super::sri::strip_controls(&error.form),
                    "field": super::sri::strip_controls(&error.field),
                    "message": super::sri::strip_controls(&error.message),
                })
            })
            .collect();
        (info, errors, validation)
    })
    .unwrap_or_default();
    serde_json::json!({
        "info": info,
        "errors": errors,
        "validationErrors": validation,
    })
}

fn pick_render_mode(facade: &ScreenFacade, job: &Job<'_>, info: &ScreenUrlInfo) -> Result<String, Error> {
    let chosen = requested_mode(job, Some(info)).unwrap_or_else(|| DEFAULT_MODE.to_string());
    if !facade.is_render_mode_valid(&chosen) {
        return Err(Error::of_kind(
            ErrorKind::NotFound,
            format!("no such render mode: {chosen}"),
        ));
    }
    Ok(canonical_render_mode(&chosen).to_string())
}

/// The mode a request asks for, not yet checked: the render-mode argument, then a `renderMode` parameter, then the
/// path's extension. A `?renderMode=` on the screen path counts as the parameter, as Java's ScreenTest puts the path's
/// query in the request parameters. With no parsed path, only the first two.
fn requested_mode(job: &Job<'_>, info: Option<&ScreenUrlInfo>) -> Option<String> {
    let present = |text: &String| !text.is_empty();
    job.render_mode
        .map(str::to_string)
        .filter(present)
        .or_else(|| Some(text_of(job.parameters.get("renderMode"))).filter(present))
        .or_else(|| {
            info.and_then(|info| info.inline_parameters.get("renderMode").cloned())
                .filter(present)
        })
        .or_else(|| info.and_then(|info| info.target_render_mode.clone()))
}

/// Content type and encoding. A `web-settings` mime type on a screen in the render path wins over
/// the mode's `screen-text-output`, as in Java.
pub(super) fn output_type(facade: &ScreenFacade, info: &ScreenUrlInfo, mode: &str) -> (String, String) {
    let mut content_type = None;
    let mut encoding = None;
    for def in info.render_defs() {
        if let Some(mime) = &def.web.mime_type {
            content_type = Some(mime.clone());
        }
        if let Some(found) = &def.web.character_encoding {
            encoding = Some(found.clone());
        }
    }
    let content_type = content_type
        .or_else(|| facade.mime_type(mode))
        .unwrap_or_else(|| "text/html".to_string());
    (content_type, encoding.unwrap_or_else(|| DEFAULT_ENCODING.to_string()))
}

/// A screen of the path that says `allow-web-request="false"` refuses a web request, also when it does not render (a
/// `lastStandalone` fragment below it), as the user check reads the whole path (SEC-RTE-09).
pub(super) fn check_web_settings(info: &ScreenUrlInfo) -> Result<(), Error> {
    for def in &info.path_defs {
        if !def.web.allow_web_request {
            return Err(Error::of_kind(
                ErrorKind::Unauthorized,
                format!(
                    "The screen {} cannot be used in a web request (allow-web-request=false)",
                    def.location
                ),
            ));
        }
    }
    Ok(())
}

/// A screen to render that does not say `require-encryption="false"`, asked for over http when the webapp has https
/// enabled, redirects to the same URL over https (Java's `checkWebappSettings`). Only a page read by GET or HEAD does, as
/// a person's browser asks for: anything else (a transition, REST, a write) is refused with 403, since a program that is
/// redirected goes on sending its credentials and data over http without anyone noticing (ASVS 4.1.2).
fn redirect_to_https(factory: &ExecutionContextFactory, job: &Job<'_>, info: &ScreenUrlInfo) -> bool {
    if job.request.https || !info.render_defs().iter().any(|def| def.web.require_encryption) {
        return false;
    }
    let Some((host, port)) = factory.webapp_https(WEBAPP) else {
        return false;
    };
    let page = info.target_transition_name.is_none()
        && (job.method.eq_ignore_ascii_case("get") || job.method.eq_ignore_ascii_case("head"));
    if !page {
        web::send_json_error(403, HTTPS_ONLY);
        return true;
    }
    let location = https_location(job.request, host, &port);
    save_messages();
    web::send_redirect(&location);
    true
}

const HTTPS_ONLY: &str = "This address is served over https only";

/// The URL of `request` over https, at the webapp's https `host` (the request's own when empty) and `port`, its query as it
/// was sent.
fn https_location(request: &WebRequest, host: String, port: &str) -> String {
    let host = if host.is_empty() {
        web::host_without_port(request.header("host").unwrap_or("localhost")).to_string()
    } else {
        host
    };
    let authority = if port.is_empty() || port == "443" {
        host
    } else {
        format!("{host}:{port}")
    };
    let mut location = format!("https://{authority}{}", request.path.split('?').next().unwrap_or(""));
    if let Some(query) = request.raw_query.as_deref().filter(|query| !query.is_empty()) {
        location.push('?');
        location.push_str(query);
    }
    location
}

/// The answer to a request over plain http for a path that a script servlet or a filter serves, when the webapp has https
/// enabled; none when it may go on. The rule of [`redirect_to_https`]: what a browser asks for by GET or HEAD goes to the
/// same URL over https, so a tracking link in an old mail still works, and anything else is refused with 403, a read that
/// carries a program's credential included, since a script's page and its API cannot be told apart here (ASVS 4.1.2). A
/// request from this machine goes on: nothing of it crosses a network.
pub(super) fn script_over_http(factory: &ExecutionContextFactory, request: &WebRequest) -> Option<WebResponse> {
    if request.https {
        return None;
    }
    let (host, port) = factory.webapp_https(WEBAPP)?;
    if user::from_this_machine(request) {
        return None;
    }
    let read = request.method.eq_ignore_ascii_case("get") || request.method.eq_ignore_ascii_case("head");
    if !read
        || web::CREDENTIAL_HEADERS
            .iter()
            .any(|name| request.header(name).is_some())
    {
        return Some(web::json_error(403, HTTPS_ONLY));
    }
    let mut response = WebResponse::new(302, Vec::new());
    let location = https_location(request, host, &port);
    response.headers.push(("Location".to_string(), location));
    Some(response)
}

/// A browser page that needs a user, asked for with none, saves itself as the screen to come back to and redirects
/// to the last `login-path` of the path, `/Login` by default (Java's `checkWebappSettings`). A fragment, which a client
/// fetches with `lastStandalone`, a transition, and a `tui` request (the terminal client shows its own login dialog) get
/// the 401 instead.
fn redirect_to_login(factory: &ExecutionContextFactory, job: &Job<'_>, info: &ScreenUrlInfo) -> Result<bool, Error> {
    if info.file_resource.is_some()
        || super::statics::report_active()
        || user::current_username()?.is_some()
        || user::is_anonymous()?
        || !info.path_requires_authentication()
    {
        return Ok(false);
    }
    let path = job.path.split(['?', '#']).next().unwrap_or("");
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    // after the sign-in the browser comes back with a GET, which a form's action does not take; a body sent to the page is not
    // of the page. Data that a page's script asks for, as one left open does for its notices, is no page to come back to
    let fetched = job
        .request
        .header("sec-fetch-dest")
        .is_some_and(|dest| dest.trim() == "empty");
    if info.target_transition_name.is_none() || (!fetched && info.transition(Some("get")).is_some()) {
        let read = matches!(job.request.method.as_str(), "GET" | "HEAD");
        let of_page = |name: &str| read || job.request.query.iter().any(|(asked, _)| asked == name);
        let parameters = web::parameters().into_iter().filter(|(name, _)| of_page(name));
        user::session::save_screen_last(&path, parameters);
    }
    save_messages();
    if info.last_standalone != 0
        || info.target_transition_name.is_some()
        || requested_mode(job, Some(info)).as_deref() == Some("tui")
    {
        return Ok(false);
    }
    let login_path = info
        .path_defs
        .iter()
        .filter_map(|def| def.login_path.clone())
        .next_back()
        .unwrap_or_else(|| "/Login".to_string());
    let location = format!(
        "{}/{}",
        web::base_url().trim_end_matches('/'),
        login_path.trim_start_matches('/')
    );
    web::send_redirect(&http_redirect_location(factory, &location));
    Ok(true)
}

/// A path with a screen that requires authentication needs a user. Anonymous access screens and
/// `require-authentication="false"` screens do not. As in Java, an anonymous login (a service such
/// as `send#EmailTemplate` that is `anonymous-view` rendering an email body) counts.
pub(super) fn check_authentication(info: &ScreenUrlInfo) -> Result<(), Error> {
    // The compatibility report looks at screens, not at who may see them.
    if super::statics::report_active() || user::current_username()?.is_some() || user::is_anonymous()? {
        return Ok(());
    }
    if info.path_requires_authentication() {
        return Err(Error::of_kind(
            ErrorKind::AuthenticationRequired,
            "Authentication required",
        ));
    }
    Ok(())
}

/// Artifact frames pushed for a request, popped in reverse when this drops. Anonymous-access
/// screens log the session in as anonymous until then.
#[derive(Default)]
pub(super) struct Frames {
    pushed: usize,
    anonymous: AnonymousLogin,
    /// The frames are not artifact hits: a check, or the screens that run actions before the render.
    untracked: bool,
    /// The base of the isolated check these frames are, restored when they drop ([`Frames::check`]).
    check_base: Option<usize>,
}

impl Frames {
    /// Frames that are not artifact hits, Java's `setTrackArtifactHit(false)`: they record no spans or metrics of their
    /// own, while the actions run under them (always- and pre-actions, a check's lookups) still record theirs.
    pub(super) fn untracked() -> Self {
        Self {
            pushed: 0,
            anonymous: AnonymousLogin::default(),
            untracked: true,
            check_base: None,
        }
    }

    /// Frames of an authorization check, Java's `ScreenUrlInfo.isPermitted`: not artifact hits, and decided against a
    /// fresh stack, so the frames of the render the check runs in neither grant nor deny anything (a menu screen's
    /// inheritable grant does not reach the screens it lists).
    pub(super) fn check() -> Self {
        Self {
            pushed: 0,
            anonymous: AnonymousLogin::default(),
            untracked: true,
            check_base: ExecutionContext::with_current(ExecutionContext::begin_isolated_check),
        }
    }

    /// Push a frame. `Tarpit::Count` counts it against the tarpits, as Java's `pushInternal` does only for a screen's
    /// render (`ScreenDefinition.render`) and a transition's run (`TransitionItem.run`); the authorization gate then
    /// counts a screen only when authorization is required of it, that is the target screen requiring authentication.
    pub(super) fn push(
        &mut self,
        artifact_type: &str,
        name: &str,
        action: &str,
        authz: Authz,
        tarpit: Tarpit,
    ) -> Result<(), Error> {
        ExecutionContext::with_current(|ec| {
            ec.push_checked(artifact_type, name, action, authz, tarpit, None)?;
            if self.untracked {
                ec.untrack_hit();
            }
            Ok::<(), Error>(())
        })
        .unwrap_or_else(|| {
            Err(Error::new(
                "no execution context is entered; the screen artifact is not checked",
            ))
        })?;
        self.pushed += 1;
        Ok(())
    }

    /// The hit sub-type of the frame pushed last, and whether it is tracked: `track-artifact-hit="false"` turns off the
    /// artifact spans and metrics of the screen and everything under it.
    pub(super) fn hit_detail(&self, sub_type: Option<&str>, track: bool) {
        ExecutionContext::with_current(|ec| {
            ec.set_hit_detail(sub_type, None);
            if !track {
                ec.suppress_descendant_telemetry();
            }
        });
    }

    pub(super) fn push_screen(&mut self, def: &ScreenDef, requires_authz: bool) -> Result<(), Error> {
        self.push(
            "AT_XML_SCREEN",
            &def.location,
            "view",
            Authz::required_if(requires_authz),
            Tarpit::Skip,
        )
    }

    /// Push a screen's frame, with authorization required only for the last screen of the path
    /// when it requires authentication, and apply `anonymous-view` and `anonymous-all`. Not counted against the
    /// tarpits: the frames of the actions and checks around a render.
    pub(super) fn enter_screen(&mut self, def: &ScreenDef, is_last: bool) -> Result<(), Error> {
        if is_last {
            crate::web::set_attribute("moqui.telemetry.artifact.type", Some(Value::string("AT_XML_SCREEN")));
            crate::web::set_attribute("moqui.telemetry.artifact.name", Some(Value::string(&def.location)));
            crate::web::set_attribute("moqui.telemetry.artifact.action", Some(Value::string("view")));
        }
        self.enter_screen_untold(def, is_last)
    }

    /// [`Self::enter_screen`] without naming the screen in the request's telemetry: the frames the actions transition
    /// builds the screen's static template under, as its `.qvt` request does.
    pub(super) fn enter_screen_untold(&mut self, def: &ScreenDef, is_last: bool) -> Result<(), Error> {
        self.push_screen(def, is_last && def.authentication == Authentication::Required)?;
        self.apply_anonymous(def)
    }

    /// [`Self::enter_screen`] for the render itself, Java's `ScreenDefinition.render`: the frame is counted against
    /// the tarpits, which the gate applies to the target screen when it requires authentication.
    pub(super) fn enter_rendered_screen(&mut self, def: &ScreenDef, is_target: bool) -> Result<(), Error> {
        if is_target {
            crate::web::set_attribute("moqui.telemetry.artifact.type", Some(Value::string("AT_XML_SCREEN")));
            crate::web::set_attribute("moqui.telemetry.artifact.name", Some(Value::string(&def.location)));
            crate::web::set_attribute("moqui.telemetry.artifact.action", Some(Value::string("view")));
        }
        self.push(
            "AT_XML_SCREEN",
            &def.location,
            "view",
            Authz::required_if(is_target && def.authentication == Authentication::Required),
            Tarpit::Count,
        )?;
        self.apply_anonymous(def)
    }

    /// A screen logs in before it grants, so a session that cannot be read fails the screen before its frame is
    /// marked. The grant is for whoever runs under the screen.
    fn apply_anonymous(&mut self, def: &ScreenDef) -> Result<(), Error> {
        let access = match def.authentication {
            Authentication::AnonymousAll => AnonymousAccess::All,
            Authentication::AnonymousView => AnonymousAccess::View,
            _ => return Ok(()),
        };
        self.anonymous.begin()?;
        ExecutionContext::with_current(|ec| ec.grant_anonymous(access, None));
        Ok(())
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        for _ in 0..self.pushed {
            ExecutionContext::with_current(|ec| {
                let _ = ec.pop();
            });
        }
        if let Some(previous) = self.check_base {
            ExecutionContext::with_current(|ec| ec.end_isolated_check(previous));
        }
        // Last, once the frames are popped and the stack the check set aside is back.
        self.anonymous.end();
    }
}

/// What the transition run decided: the response was already sent, or this response holds.
enum Step {
    Sent,
    Respond(ResponseDef),
}

/// Why a request to a transition is refused at its path, or `None` (SEC-WEB-81): through the FOP servlet (`/fop`), whose
/// renders are screens, or with path names after its own that it does not take ([`TransitionDef::takes_path_names`]). One
/// under a screen with `allow-extra-path` keeps them.
fn refused_transition_path(job: &Job<'_>, info: &ScreenUrlInfo) -> Option<&'static str> {
    info.target_transition_name.as_ref()?;
    if job.render_mode == Some("xsl-fo") {
        return Some("a transition does not run through the FOP servlet");
    }
    if info.extra_path.is_empty() || info.target_screen.allow_extra_path {
        return None;
    }
    let transition = info.transition(Some(job.method))?;
    (!transition.takes_path_names(info.extra_path.len())).then_some("screen path not found")
}

/// The paths the host's web protection is asked about for a request that reached `info` (SEC-WEB-81): its reached path
/// ([`ScreenUrlInfo::reached_path`]) under the link prefix of the render (a token route's `/<name>/<token>`, whose screen
/// is the root), and after a transition that path with its extra path too, the last name's render-mode extension taken
/// off, so a limit on a REST resource (`/rest/s1/...`) matches it through the FOP servlet or with an extension.
fn reached_paths(facade: &ScreenFacade, info: &ScreenUrlInfo) -> Vec<String> {
    let prefix = web::link_prefix();
    let reached = info.reached_path();
    let reached = if prefix.is_empty() {
        reached
    } else {
        format!("{prefix}{}", reached.trim_end_matches('/'))
    };
    let mut paths = vec![reached.clone()];
    if info.target_transition_name.is_some() && !info.extra_path.is_empty() {
        let mut extra = info.extra_path.clone();
        if let Some(last) = extra.last_mut() {
            if let Some((before, mode)) = last.rsplit_once('.') {
                if !before.is_empty() && facade.is_render_mode_valid(mode) {
                    *last = before.to_string();
                }
            }
        }
        paths.push(format!("{}/{}", reached.trim_end_matches('/'), extra.join("/")));
    }
    paths
}

/// The methods a screen renders for.
const SCREEN_METHODS: &[&str] = &["GET", "HEAD", "POST", "OPTIONS"];

/// The `Allow` list of a request whose method the screen or transition it reached does not take, whatever web
/// protection's `methods` list says (SEC-WEB-89): a screen renders for GET, HEAD and POST (a page asked for with its
/// parameters in the body, as the browser client and an html form do to keep them out of the address), and a transition of
/// method `any` runs for those and, when it says `any` itself, PUT, PATCH and DELETE ([`TransitionDef::any_methods`]), so
/// TRACE or a made-up method neither renders a page nor runs a transition. A transition of the method itself takes it, and
/// one with none for the method is answered by [`run_transition`]; a file is answered by its own rules.
fn refused_method(method: &str, info: &ScreenUrlInfo) -> Option<&'static [&'static str]> {
    if info.file_resource.is_some() {
        return None;
    }
    let takes = |allowed: &[&str]| allowed.iter().any(|name| name.eq_ignore_ascii_case(method));
    let Some(name) = info.target_transition_name.as_deref() else {
        return (!takes(SCREEN_METHODS)).then_some(SCREEN_METHODS);
    };
    let named = || info.target_screen.transitions.iter().filter(|item| item.name == name);
    if named().any(|item| item.method.eq_ignore_ascii_case(method)) {
        return None;
    }
    let allowed = named().find(|item| item.method == "any")?.any_methods();
    (!takes(allowed)).then_some(allowed)
}

/// What the screen, transition or file at `path` answers to, for the `Allow` of an OPTIONS; `None` for a path that a
/// request is refused at, whatever its method.
pub(super) fn allowed_methods(factory: &ExecutionContextFactory, root: &str, path: &str) -> Option<Vec<String>> {
    let info = ScreenUrlInfo::parse(factory, root, path, 0).ok()?;
    check_web_settings(&info).ok()?;
    if web::reached::refused(&reached_paths(&ScreenFacade::of(factory), &info)).is_some() {
        return None;
    }
    let mut allowed: Vec<String> = Vec::new();
    let mut add = |names: &[&str]| {
        for name in names {
            if !allowed.iter().any(|found| found.eq_ignore_ascii_case(name)) {
                allowed.push(name.to_ascii_uppercase());
            }
        }
    };
    if info.file_resource.is_some() {
        add(&["GET", "HEAD"]);
    } else if let Some(name) = info.target_transition_name.as_deref() {
        for item in info.target_screen.transitions.iter().filter(|item| item.name == name) {
            match item.method.as_str() {
                "any" => add(item.any_methods()),
                "get" => add(&["GET", "HEAD"]),
                method => add(&[method]),
            }
        }
    } else {
        add(SCREEN_METHODS);
    }
    add(&["OPTIONS"]);
    Some(allowed)
}

fn run_transition(
    factory: &Arc<ExecutionContextFactory>,
    job: &Job<'_>,
    info: Arc<ScreenUrlInfo>,
) -> Result<(), Error> {
    // a person reads what a page's transition says; a program (REST, an agent) reads the refusals with their codes
    web::note_page_transition(!info.target_screen.location.ends_with(dispatch::REST_SCREEN) && !gate::agent_render());
    let Some(transition) = info.transition(Some(job.method)).cloned() else {
        let name = info.target_transition_name.clone().unwrap_or_default();
        let allow: Vec<String> = info
            .target_screen
            .transitions
            .iter()
            .filter(|item| item.name == name)
            .map(|item| item.method.to_ascii_uppercase())
            .collect();
        web::send_json_error(405, &format!("Method {} is not supported", job.method));
        web::add_header("Allow", allow.join(", "));
        return Ok(());
    };
    if job.enforce_request_checks {
        if let Some(reason) = insecure_transition(factory, job, &transition, &info.inline_parameters) {
            web::send_json_error(400, reason);
            return Ok(());
        }
        if !job.header_authenticated && !job.new_session && csrf_rejected(job, &transition)? {
            log_refused_write(factory, job, crate::security_events::REFUSED_CSRF);
            web::send_json_error(401, "Session token is missing or is not valid");
            return Ok(());
        }
        // A program's request (its user by a header) has no session a link could ride, but one with fetch metadata is a
        // page's: the desktop app's host derives the `Sec-Fetch-Site` its runtime does not send a scheme, for pages whose
        // every request signs in by the device key, so a frame inside the page gets no writing GET (SEC-CLI-102)
        let page_of_a_program = job.header_authenticated
            && job
                .request
                .header("sec-fetch-site")
                .is_some_and(|site| !site.trim().is_empty());
        if ((!job.header_authenticated && !job.new_session) || page_of_a_program) && cross_site_write(job, &transition)?
        {
            log_refused_write(factory, job, crate::security_events::REFUSED_CROSS_SITE);
            web::send_json_error(
                403,
                "A screen transition that changes data does not run on a GET another site started; use the page's button",
            );
            return Ok(());
        }
        // a cookie session that presented its token: a person at a browser, who may decide an agent's approval
        if !job.header_authenticated && session_token_presented(job)? {
            gate::note_session_token_checked();
        }
    }

    let before = ExecutionContext::with_current(|ec| ec.message().error_mark()).unwrap_or_default();
    let observer = gate::observer().filter(|observer| {
        let user_id = user::current_user_id().ok().flatten();
        observer.wants(user_id.as_deref())
    });
    let gated = !transition.read_only && runs_actions(&transition);
    let held = gated.then(|| held_write(job, &info, &transition)).flatten();
    let result = match &held {
        Some((write, mismatch)) => {
            send_held(write, mismatch.as_deref());
            Ok(())
        }
        None => {
            // An approved write runs outside the render's read fence; any other stays inside it.
            let _lifted =
                (gated && matches!(job.options.gate, TransitionGate::Approved { .. })).then(crate::entity::fence::lift);
            run_gated_transition(factory, job, &info, &transition).map_err(|err| as_its_refusals(err, before))
        }
    };
    if let Some(observer) = observer {
        observer.observed(&transition_outcome(job, &info, &transition, held.is_some(), &result));
    }
    result
}

/// `err`, which a transition threw, by the refusals it added since `before` when it only says them again
/// (`if (ec.message.hasError()) throw new Error(ec.message.errorsString)` after a call that was refused): the request was
/// refused, as when the script leaves the errors for the answer, so it is answered with the same status and the words, in
/// production too, and not as a fault's 500. A service's throw is told the same way (`service::call`).
fn as_its_refusals(err: Error, before: ErrorMark) -> Error {
    if err.kind() != ErrorKind::General {
        return err;
    }
    let class = ExecutionContext::with_current(|ec| {
        let messages = ec.message();
        messages
            .restates_refusals_since(before, err.message())
            .then(|| messages.class_since(before))
            .flatten()
    })
    .flatten();
    match class {
        None | Some(ErrorClass::Fault) => err,
        Some(ErrorClass::Refusal) => Error::of_kind(ErrorKind::BadRequest, err.message()),
        Some(class) => Error::of_kind(class.kind(), err.message()),
    }
}

/// The write the gate holds, with the approval that did not match it: `None` when the transition may run.
fn held_write(job: &Job<'_>, info: &ScreenUrlInfo, transition: &TransitionDef) -> Option<(HeldWrite, Option<String>)> {
    let approved = match &job.options.gate {
        TransitionGate::Open => return None,
        TransitionGate::Hold => None,
        TransitionGate::Approved { approval_id, args_hash } => Some((approval_id, args_hash)),
    };
    let write = HeldWrite {
        screen_location: transition.screen_location.clone(),
        transition: transition.name.clone(),
        service: transition.single_service.clone(),
        authz_action: transition_authz_action(transition),
        method: job.method.to_ascii_uppercase(),
        path: info.full_path_url(),
        extra_path: info.extra_path.clone(),
        path_parameters: transition
            .path_parameters
            .iter()
            .zip(info.extra_path.iter())
            .map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone())))
            .collect(),
        inline_parameters: gate::gate_inline_parameters(&info.inline_parameters),
        parameters: gate::gate_parameters(job.parameters),
    };
    match approved {
        Some((_, args_hash)) if constant_time_eq(write.hash().as_bytes(), args_hash.as_bytes()) => None,
        Some((approval_id, _)) => {
            tracing::warn!(
                "the write {}#{} does not match approval {approval_id}, so it is held",
                write.screen_location,
                write.transition
            );
            Some((write, Some(approval_id.clone())))
        }
        None => Some((write, None)),
    }
}

/// The 409 answer of a held write: `{"heldWrite": {...}}`, with `approvalMismatch` when an approval did not match.
fn send_held(write: &HeldWrite, mismatch: Option<&str>) {
    let mut body = serde_json::json!({"heldWrite": write.to_json()});
    if let Some(approval_id) = mismatch {
        body["approvalMismatch"] = serde_json::json!({"approvalId": approval_id});
    }
    web::send_bytes_with_headers(
        409,
        vec![(
            "Content-Type".to_string(),
            "application/json; charset=UTF-8".to_string(),
        )],
        body.to_string().into_bytes(),
    );
}

/// What the observer is told about a transition.
fn transition_outcome(
    job: &Job<'_>,
    info: &ScreenUrlInfo,
    transition: &TransitionDef,
    held: bool,
    result: &Result<(), Error>,
) -> TransitionOutcome {
    let (errors, validation_errors, messages) = ExecutionContext::with_current(|ec| {
        let message = ec.message();
        (
            message.errors().to_vec(),
            message
                .validation_errors()
                .iter()
                .map(|error| format!("{}: {}", error.field, error.message))
                .collect(),
            message.messages().to_vec(),
        )
    })
    .unwrap_or_default();
    TransitionOutcome {
        origin: job.options.origin.clone(),
        user_id: user::current_user_id().ok().flatten(),
        screen_location: transition.screen_location.clone(),
        transition: transition.name.clone(),
        method: job.method.to_ascii_uppercase(),
        parameters: gate::gate_parameters(job.parameters),
        extra_path: info.extra_path.clone(),
        inline_parameters: gate::gate_inline_parameters(&info.inline_parameters),
        held,
        header_authenticated: (job.header_authenticated && job.options.origin == RenderOrigin::Browser)
            || user::header_login_session(),
        status: web::output_status(),
        location: web::response_header_values("Location").into_iter().next(),
        error: result.as_ref().err().map(|error| error.message().to_string()),
        errors,
        validation_errors,
        messages,
    }
}

/// The transition past the gate: its path's always-actions, its actions and its response, in one transaction.
fn run_gated_transition(
    factory: &Arc<ExecutionContextFactory>,
    job: &Job<'_>,
    info: &Arc<ScreenUrlInfo>,
    transition: &TransitionDef,
) -> Result<(), Error> {
    let mode = DEFAULT_MODE.to_string();
    let facade = ScreenFacade::of(factory);
    let (content_type, encoding) = output_type(&facade, info, &mode);
    let state = Rc::new(RenderState::new(
        factory,
        &facade,
        Arc::clone(info),
        mode,
        content_type,
        encoding,
    ));
    state.saved_find.borrow_mut().given = job.saved_find.map(str::to_string);
    let _active = ActiveGuard::install(Rc::clone(&state));
    let json = wants_json(job, info);
    // The REST screen's transitions and the implicit actions transition manage their own transactions. Any other
    // transition runs the always-actions of its path, its actions and its responses' conditions in one, as Java's
    // ScreenRenderImpl does, so a write in an always-action rolls back with the transition.
    let own_transaction =
        transition.implicit == super::Implicit::Actions || transition.screen_location.ends_with(dispatch::REST_SCREEN);
    let begin = transition.begin_transaction && !own_transaction;
    let step = in_transaction(begin, None, || run_transition_steps(job, info, &state, transition))?;
    match step {
        Step::Sent => Ok(()),
        Step::Respond(response) => respond(factory, info, &response, json),
    }
}

/// What `formSelectColumns` goes back to the screen with: the request parameters without the column dialog's own.
const SELECT_COLUMNS_PARAMETERS: &str = "(() => { const p = Object.assign({}, ec.web.parameters); \
for (const k of ['columnsTree', 'formLocation', 'ResetColumns', 'SaveColumns', '_uiType', 'moquiSessionToken']) delete p[k]; \
return p; })()";

/// A redirect to `url` for an automatic transition.
fn implicit_response(url: &str) -> ResponseDef {
    ResponseDef {
        kind: ResponseKind::Url,
        url: url.to_string(),
        url_type: "screen-path".to_string(),
        condition: None,
        parameters: Vec::new(),
        parameter_map: None,
        save_current_screen: false,
        save_parameters: false,
    }
}

/// Put the screens of the path on the stack, each with its always-actions run, for what runs under the last one: a
/// transition, or an agent's tool. They inherit and are not decided, but for the last with `screen_decides`.
/// Once a screen's always-actions leave an error, the screens below run none of theirs (as for a render). Answers the
/// mark from before the path, for [`path_error_since`]: an error held then (a failed login of the request) is not the
/// path's refusal.
pub(super) fn enter_path(
    info: &ScreenUrlInfo,
    state: &RenderState,
    frames: &mut Frames,
    screen_decides: bool,
) -> Result<u64, Error> {
    let last = info.path_defs.len().saturating_sub(1);
    let mark = error_mark();
    for (index, def) in info.path_defs.iter().enumerate() {
        let decided = screen_decides && index == last && def.authentication == Authentication::Required;
        frames.push_screen(def, decided)?;
        frames.apply_anonymous(def)?;
        state.screen_path_index.set(index);
        if let Some(actions) = def.always_actions.as_ref().filter(|_| !path_error_since(mark)) {
            let _required = require_if_proposed(def);
            actions.run()?;
        }
    }
    Ok(mark)
}

fn run_transition_steps(
    job: &Job<'_>,
    info: &ScreenUrlInfo,
    state: &RenderState,
    transition: &TransitionDef,
) -> Result<Step, Error> {
    // Screens above the transition are only on the stack, so they inherit but are not decided; a screen limited to a
    // user group the user is not in refuses its transitions as it refuses its render.
    path_items_available(info, info.path_defs.len())?;
    // The implicit `actions` transition answers the screen's own data, as Java's `ActionsTransitionItem.run`, which
    // pushes no frame of its own: it is the screen's to view, decided on the screen as its `.qvt` render decides it,
    // and its own frame below is only recorded and counted (BOSS ADM-UI-001). A screen granted without inheritance
    // answers its actions to whoever may view it.
    let screen_decides = transition.implicit == super::Implicit::Actions;
    // a write that names two values of a page parameter runs nothing, not the always-actions, which would take one of them
    let writes = !transition.read_only && runs_actions(transition);
    if writes && super::root_parameters::write_differs(job, info) {
        web::send_json_error(400, &super::root_parameters::open_again());
        return Ok(Step::Sent);
    }
    let mut frames = Frames::default();
    let mark = enter_path(info, state, &mut frames, screen_decides)?;
    let screen = Arc::clone(&info.target_screen);
    // a proposed screen's transition runs with authorization required (SEC-AI-102)
    let _required = require_if_proposed(&screen);
    crate::web::set_attribute(
        "moqui.telemetry.artifact.type",
        Some(Value::string("AT_XML_SCREEN_TRANS")),
    );
    crate::web::set_attribute(
        "moqui.telemetry.artifact.name",
        Some(Value::string(format!("{}/{}", screen.location, transition.name))),
    );
    crate::web::set_attribute(
        "moqui.telemetry.artifact.action",
        Some(Value::string(transition_authz_action(transition))),
    );
    crate::web::set_attribute(
        "moqui.telemetry.artifact.sub_type",
        Some(Value::string(&state.content_type)),
    );
    frames.push(
        "AT_XML_SCREEN_TRANS",
        &format!("{}/{}", screen.location, transition.name),
        &transition_authz_action(transition),
        Authz::required_if(!screen_decides && screen.authentication == Authentication::Required),
        Tarpit::Count,
    )?;
    frames.hit_detail(Some(&state.content_type), true);

    // nor does one that names none of a page parameter its root wants named, or one the root did not take, now that the
    // always-actions say so
    if writes && !path_error_since(mark) && super::root_parameters::write_refused(job, info)? {
        let refused = super::root_parameters::open_again();
        ExecutionContext::with_current(|ec| ec.message().add_error(refused));
        let response = transition
            .error_response
            .as_ref()
            .unwrap_or(&transition.default_response);
        return Ok(Step::Respond(response.clone()));
    }

    set_all_parameters(info, transition)?;
    // After the path parameters and `from` values are in, it is too late to supply a required parameter.
    if let Some(name) = missing_parameter(transition) {
        web::send_json_error(400, &format!("Missing required parameter {name}"));
        return Ok(Step::Sent);
    }
    if let Some(condition) = &transition.condition {
        if !check_condition(condition)? {
            ExecutionContext::with_current(|ec| {
                ec.message().add_error(format!(
                    "Condition failed for transition {}/{}, not running actions or redirecting",
                    screen.location, transition.name
                ));
            });
            let response = transition
                .error_response
                .as_ref()
                .unwrap_or(&transition.default_response);
            return Ok(Step::Respond(response.clone()));
        }
    }
    // An error the path's always-actions left (a record-scope guard's `<return error="true">`) refuses the transition:
    // it runs neither its service-call nor its `<actions>`, which could take the error back (an `ignore-error` call, a
    // `clearErrors()`) and go on, and answers with its error-response (NEW-1). The `actions` transition and the scan
    // resolver answer the refusal themselves, as data reads.
    if transition.implicit == super::Implicit::None && path_error_since(mark) {
        let response = transition
            .error_response
            .as_ref()
            .unwrap_or(&transition.default_response);
        return Ok(Step::Respond(response.clone()));
    }

    match transition.implicit {
        super::Implicit::Actions => {
            in_transaction(transition.begin_transaction, None, || {
                super::statics::run_actions_transition(state, job.path)
            })?;

            return Ok(Step::Sent);
        }
        super::Implicit::FormSaveFind => {
            // The screen with only the saved find, which the render applies; else the screen as it was.
            let shown = super::saved_finds::process_saved_find(&transition.screen_location, info)?;
            let mut response = implicit_response(".");
            if let Some(id) = shown {
                response.parameters.push(ParameterDef {
                    name: "formListFindId".to_string(),
                    required: false,
                    from: None,
                    value: Some(super::saved_finds::template_literal(&id)),
                    required_on_write: None,
                });
            }
            return Ok(Step::Respond(response));
        }
        super::Implicit::FormSelectColumns => {
            super::saved_finds::save_form_config(&transition.screen_location)?;

            let mut response = implicit_response(".");
            response.parameter_map = Some(SELECT_COLUMNS_PARAMETERS.to_string());
            return Ok(Step::Respond(response));
        }
        super::Implicit::ScreenDoc => {
            // The terminal asks with renderMode=tui (or screenDoc.tui) and reads the document as an html node.
            let tui = text_of(job.parameters.get("renderMode")) == "tui"
                || info.target_transition_extension.as_deref() == Some("tui");
            match super::saved_finds::screen_document(&transition.screen_location)? {
                super::saved_finds::ScreenDocument::Text(text) if tui => {
                    let mut node = super::html_text::html_text(&text).to_json();
                    node["t"] = "html".into();
                    node["id"] = "screenDoc".into();
                    web::send_bytes_with_headers(
                        200,
                        vec![(
                            "Content-Type".to_string(),
                            "application/json; charset=UTF-8".to_string(),
                        )],
                        node.to_string().into_bytes(),
                    );
                }
                super::saved_finds::ScreenDocument::Text(text) => web::send_bytes_with_headers(
                    200,
                    vec![("Content-Type".to_string(), "text/html; charset=UTF-8".to_string())],
                    text.into_bytes(),
                ),
                super::saved_finds::ScreenDocument::Missing(message) => web::send_json_error(404, &message),
            }

            return Ok(Step::Sent);
        }
        super::Implicit::ScanResolve => {
            // an error of the path's always-actions (a record-scope guard) refuses the read, as the render shows it
            if send_refusal_if_errors() {
                return Ok(Step::Sent);
            }
            super::scan::resolve(&state.facade, &state.factory, &screen, job.parameters)?;
            return Ok(Step::Sent);
        }
        super::Implicit::None => {}
    }
    let wired = dispatch::run(&dispatch::Call {
        request: job.request,
        transition,
        extra: &info.extra_path,
        parameters: job.parameters,
        json_list: job.json_list,
        login_error: job.login_error,
        started: job.started,
    })?;
    if wired.is_some() {
        return Ok(Step::Sent);
    }
    if let Some(message) = &transition.actions_error {
        return Err(Error::new(message.clone()));
    }
    reject_html_for_entity_auto(transition);
    // The service-call runs only when there is no error and no validation error. `<actions>` always
    // run, so they can handle an error (ScreenDefinition.groovy). The two are separate scripts, so
    // the call's `if (ec.message.hasError()) return` cannot skip the actions. A multi call either of them makes takes a
    // posted row value only for a row field of the screen's multi forms that post here, never for a name the path's
    // screens or the transition set apart from the request (SEC-RTE-81).
    let fields = screen.multi_rows.get(&transition.name).cloned().flatten();
    // with no form fields to go by, what the transition's in-maps set themselves is kept too
    let in_map_pins = fields.is_none().then_some(&transition.in_map_pins);
    let rows = crate::service::call::TransitionRows {
        pinned: info
            .path_defs
            .iter()
            .flat_map(|def| def.pinned_names.iter())
            .chain(screen.pinned_names.iter())
            .chain(transition.pinned_names.iter())
            .chain(in_map_pins.into_iter().flatten())
            .cloned()
            .collect(),
        fields,
    };
    crate::service::call::with_transition_rows(rows, || -> Result<(), Error> {
        if let Some(actions) = &transition.service_actions {
            if !screen_has_error() {
                run_transition_actions(actions)?;
            }
        }
        if let Some(actions) = &transition.actions {
            run_transition_actions(actions)?;
        }
        Ok(())
    })?;
    let response = pick_response(transition)?;
    Ok(Step::Respond(response.clone()))
}

/// The authorization action of a transition: its `authz-action`, else that of its single service (the service's own, else
/// by its verb), else view for a read-only transition and update otherwise (Java's `resolveAuthzAction`).
pub(super) fn transition_authz_action(transition: &TransitionDef) -> String {
    if !transition.authz_explicit {
        if let Some(service) = &transition.single_service {
            return crate::service::call::service_authz_action(service);
        }
    }
    transition.authz_action.clone()
}

/// Whether a transition runs something that can change data, as Java's `hasActionsOrSingleService`: its actions (or
/// actions that did not compile), or the implicit saved find and column transitions, which write rows.
pub(super) fn runs_actions(transition: &TransitionDef) -> bool {
    transition.service_actions.is_some()
        || transition.actions.is_some()
        || transition.actions_error.is_some()
        || matches!(
            transition.implicit,
            super::Implicit::FormSaveFind | super::Implicit::FormSelectColumns
        )
}

/// A transition that writes is refused from a request that is not encrypted when https is on, or that carries its
/// parameters in the URL, where they are not protected (Java's ScreenRenderImpl). A read-only one is not.
/// `inline_parameters` are the `/~name=value/` segments. A `path-parameter` extra path is not one of those.
fn insecure_transition(
    factory: &ExecutionContextFactory,
    job: &Job<'_>,
    transition: &TransitionDef,
    inline_parameters: &BTreeMap<String, String>,
) -> Option<&'static str> {
    if transition.read_only || !runs_actions(transition) {
        return None;
    }
    if !job.request.https && factory.webapp_https(WEBAPP).is_some() {
        return Some(
            "Cannot run screen transition with actions from a non-secure request; use https or declare the transition read-only",
        );
    }
    let query = job
        .request
        .query
        .iter()
        .any(|(name, _)| !matches!(name.as_str(), "lastStandalone" | "renderMode"));
    // Java also refuses when `getPathInfoParameterMap` is non-empty. `lastStandalone` and `renderMode` stay
    // allowed on the query: screen links put them there for CSV, XLS, print, and text export.
    if query || !inline_parameters.is_empty() {
        return Some(
            "Cannot run screen transition with actions with URL parameters; send them in the body of a form or declare the transition read-only",
        );
    }
    None
}

/// An implicit entity-auto service filters its input for HTML as a defined service does by default: a field value with
/// `<` is a validation error (Java's TransitionItem.run). A service with a parameter that allows HTML is the way around it.
fn reject_html_for_entity_auto(transition: &TransitionDef) {
    let Some(service) = &transition.single_service else {
        return;
    };
    let Some(entity_name) = crate::service::call::entity_auto_noun(service) else {
        return;
    };
    let Ok(shape) = super::form::entity_shape(&entity_name) else {
        return;
    };
    for (field, _, _) in &shape.fields {
        if let Some(Value::String(text)) = script::context_value(field) {
            if text.contains('<') {
                // said first: a text that is not cached is looked up, which reads the messages that are borrowed below
                let refusal =
                    crate::l10n::localize("HTML not allowed including less-than (<), greater-than (>), etc symbols")
                        .unwrap_or_else(|_| "HTML not allowed".to_string());
                ExecutionContext::with_current(|ec| {
                    ec.message()
                        .add_validation_error_rule("", field, service, "html", &refusal);
                });
            }
        }
    }
}

fn wants_json(job: &Job<'_>, info: &ScreenUrlInfo) -> bool {
    info.target_transition_extension.as_deref() == Some("json")
        || requested_mode(job, Some(info)).as_deref() == Some("tui")
        || job
            .request
            .header("accept")
            .is_some_and(|accept| accept.contains("application/json"))
}

fn run_transition_actions(actions: &Actions) -> Result<(), Error> {
    actions.run()
}

/// Answer the errors the request's actions left, with their status (400 for a refusal) and none of the screen's data,
/// when there are any: an error of the path's always-actions (a record-scope guard's `<return error="true">`), its
/// pre-actions or the screen's own actions. The render writes the errors in place of the widgets then
/// (`render_section_of`); the endpoints that read a screen's data without its render (the `actions` transition's
/// package, form rows and tree nodes, `scanResolve`) refuse with this (plans/archive/MR-Upgrade-Framework.md, Always-actions
/// errors). True when it answered.
pub(super) fn send_refusal_if_errors() -> bool {
    if !screen_has_error() {
        return false;
    }
    let errors = ExecutionContext::with_current(|ec| ec.message().errors_text().join("\n")).unwrap_or_default();
    web::send_json_error(web::error_status(), &errors);
    true
}

/// A mark of the errors added so far, for [`path_error_since`]: a count that only grows.
fn error_mark() -> u64 {
    ExecutionContext::with_current(|ctx| ctx.message().errors_added()).unwrap_or_default()
}

/// Whether the path's actions added an error after `mark` that is still held (a guard's refusal), as against one the
/// request held before they ran (a failed login, which REST answers 401). A `clearErrors()` between does not hide it.
fn path_error_since(mark: u64) -> bool {
    ExecutionContext::with_current(|ctx| ctx.message().holds_error_added_after(mark)).unwrap_or(false)
}

/// Java's `messageFacade.hasError()` on the screen path: the error list or a validation error.
/// `service::util::has_error` and the script's `ec.message.hasError` stay the error list only.
pub(super) fn screen_has_error() -> bool {
    ExecutionContext::with_current(|ctx| {
        let messages = ctx.message();
        !messages.errors().is_empty() || !messages.validation_errors().is_empty()
    })
    .unwrap_or(false)
}

/// The error response when there are errors, else the first conditional response that holds, in document order,
/// else the default response. Java's `TransitionItem.run` checks them all and keeps the last that holds; the first is
/// what a reader of the screen expects, and the conditions after it are not evaluated (plans/Parity-Diffs.md).
fn pick_response(transition: &TransitionDef) -> Result<&ResponseDef, Error> {
    if screen_has_error() {
        if let Some(response) = &transition.error_response {
            return Ok(response);
        }
    }
    for response in &transition.conditional_responses {
        let holds = match &response.condition {
            Some(condition) => check_condition(condition)?,
            None => true,
        };
        if holds {
            return Ok(response);
        }
    }
    Ok(&transition.default_response)
}

/// Bind the extra path names to the transition's `path-parameter` names, then evaluate the
/// screen and transition `parameter` entries into the context.
fn set_all_parameters(info: &ScreenUrlInfo, transition: &TransitionDef) -> Result<(), Error> {
    for (name, value) in transition.path_parameters.iter().zip(info.extra_path.iter()) {
        script::set_context_name(name, Value::string(value))?;
    }
    for parameter in info.target_screen.parameters.iter().chain(transition.parameters.iter()) {
        if let Some(value) = parameter_value(parameter)? {
            script::set_context_name(&parameter.name, value)?;
        }
    }
    Ok(())
}

/// The request's values in the context: those of a name that a screen on the path or the transition declares as a
/// `parameter` are the screens', any other is the request's own until something sets it
/// ([`script::RequestFrames`]).
pub(super) fn push_request_values(
    parameters: &BTreeMap<String, Value>,
    info: &ScreenUrlInfo,
    transition: Option<&TransitionDef>,
) -> Result<script::RequestFrames, Error> {
    let mut sent = moqui_lib::object::ValueMap::default();
    for (name, value) in parameters {
        sent.insert(name.clone(), value.clone());
    }
    for (name, value) in &info.inline_parameters {
        if !parameters.contains_key(name) {
            sent.insert(name.clone(), Value::string(value));
        }
    }
    let mut declared = moqui_lib::object::ValueMap::default();
    if !sent.is_empty() {
        let parameters = info
            .path_defs
            .iter()
            .flat_map(|def| def.parameters.iter())
            .chain(info.target_screen.parameters.iter())
            .chain(transition.iter().flat_map(|transition| transition.parameters.iter()));
        // one with a from or a value is set when its screen runs
        for parameter in parameters.filter(|parameter| parameter.from.is_none() && parameter.value.is_none()) {
            if let Some(value) = sent.shift_remove(&parameter.name) {
                declared.insert(parameter.name.clone(), value);
            }
        }
    }
    script::RequestFrames::push(sent, declared)
}

pub(super) fn parameter_value(parameter: &ParameterDef) -> Result<Option<Value>, Error> {
    if let Some(from) = &parameter.from {
        return Ok(Some(script::eval_value(from)?));
    }
    if let Some(value) = &parameter.value {
        return Ok(Some(Value::string(script::expand(value)?)));
    }
    Ok(script::context_value(&parameter.name).or_else(|| web::parameter(&parameter.name)))
}

fn respond(
    factory: &ExecutionContextFactory,
    info: &ScreenUrlInfo,
    response: &ResponseDef,
    json: bool,
) -> Result<(), Error> {
    if response.save_current_screen {
        // Java's `saveScreenLastInfo(full path, null)`: the target a later `screen-last` returns to,
        // with the request parameters. Screen history is a different list (`record_history`).
        let path = info.full_path_url();
        user::session::save_screen_last(&path, web::parameters());
    }
    if response.kind == ResponseKind::None {
        if response.save_parameters {
            save_parameters();
        }
        if screen_has_error() {
            save_error_parameters();
            // the actions refused and wrote no answer of their own: the errors, not an empty body a drop-down's choices
            // or a data read could not tell from no rows
            if !web::output_sent() {
                send_refusal_if_errors();
            }
        } else if json && !web::output_sent() {
            // what the actions say, in the field the answer with a screen has it, with the status they set; with nothing to say the
            // answer is empty, as Java's, and so is one of a status that has no body
            let status = web::output_status();
            if let Some(infos) = message_infos().filter(|_| !matches!(status, 204 | 205 | 304)) {
                let answer = indexmap::IndexMap::from_iter([("messageInfos".to_string(), infos)]);
                web::send_json_with_status(status, Value::Map(answer));
            }
        }
        return Ok(());
    }
    if response.save_parameters {
        save_parameters();
    }
    // A JSON answer carries the messages itself, so they are not kept for the next page as well.
    if !json {
        save_messages();
    }
    // As Java: the failed inputs are kept for the next request, which takes them whether or not it renders a form.
    if screen_has_error() {
        save_error_parameters();
    }
    let mut url = script::expand(&response.url)?;
    // `url="."`: the screen of the transition again, which the browser takes as a reload of the screen shown (its forms do
    // not all take the cursor), whatever the parameters of the answer (`screenAgain`)
    let again = url == "." || url.starts_with(".?");
    let mut url_type = response.url_type.clone();
    let mut carried = BTreeMap::new();
    if matches!(
        response.kind,
        ResponseKind::ScreenLast | ResponseKind::ScreenLastNoParam
    ) {
        let with_parameters = response.kind == ResponseKind::ScreenLast;
        url_type = "screen-path".to_string();
        if let Some(saved) = user::session::take_screen_last_path() {
            // The saved screen, such as the page asked for before login, as long as it is on this site.
            if saved.starts_with("http://") || saved.starts_with("https://") {
                if same_origin(&saved) {
                    url_type = "plain".to_string();
                    url = saved;
                } else {
                    tracing::warn!("Ignoring off-site screen-last path [{saved}], redirecting to /");
                    url = "/".to_string();
                }
            } else if saved.starts_with('/') && !saved.starts_with("//") {
                url = saved;
            } else {
                url = "/".to_string();
            }
            user::session::remove_screen_last_parameters(with_parameters);
        } else {
            // The newest history entry, with its query or without, else the root, so a login never ends up stuck on itself.
            url = user::screen_history()
                .ok()
                .and_then(|history| history.first().cloned())
                .filter(|path| path.starts_with('/') && !path.starts_with("//"))
                .map(|path| {
                    if with_parameters {
                        path
                    } else {
                        path.split('?').next().unwrap_or("/").to_string()
                    }
                })
                .unwrap_or_else(|| "/".to_string());
        }
        if with_parameters {
            for (name, value) in user::saved_parameters().unwrap_or_default() {
                carried.insert(name, value);
            }
        }
    }
    let mut parameters = carried;
    for parameter in &response.parameters {
        if let Some(value) = parameter_value(parameter)? {
            parameters.insert(parameter.name.clone(), crate::l10n::sent_text(&value));
        }
    }
    if let Some(expression) = &response.parameter_map {
        for (name, value) in script::eval_map(expression)? {
            parameters.insert(name, crate::l10n::sent_text(&value));
        }
    }
    let mut screen_path = None;
    // An http(s) value is a plain URL even when url-type is screen or transition. Java checks this in getScreenUrlInfo.
    let external = url.starts_with("http:") || url.starts_with("https:");
    let location = if url_type == "plain" || external {
        url
    } else {
        // Keep the page and sort a list was on, so a form submit returns to the same view.
        let request_parameters = web::parameters();
        for name in ["pageIndex", "orderByField"] {
            if again && super::page_values::is_order_of_find(name) {
                continue;
            }
            if let Some(value) = request_parameters.get(name) {
                parameters
                    .entry(name.to_string())
                    .or_insert_with(|| moqui_lib::object::to_plain_string(value));
            }
        }
        let root = info.path_defs.first().map(|def| def.location.as_str()).unwrap_or("");
        let prepared = match resolve_screen_path(factory, root, &info.pre_transition_path, &url) {
            Ok(prepared) => prepared,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                // A missing `//` path is `#`, as Java's getUrlWithBase when the target does not exist.
                let location = "#".to_string();
                if json {
                    send_json_redirect(None, &http_redirect_location(factory, &location), &parameters, false);
                } else {
                    let location = with_query(location, &parameters);
                    web::send_redirect(&http_redirect_location(factory, &location));
                }
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        // A query or `~` on the response url becomes parameters. Response parameters already in the map win.
        for (name, value) in prepared.inline {
            parameters.entry(name).or_insert(value);
        }
        // The parameters of the screens on the target path from the context, as Java's `UrlInstance.getParameterMap`: a transition of
        // a screen with a required parameter redirects back with it.
        for (name, value) in path_parameters(info, &prepared.names, again.then_some(&parameters))? {
            parameters.entry(name).or_insert(value);
        }
        if let Some(find) = again.then(super::page_values::find).flatten() {
            parameters.entry("formListFindId".to_string()).or_insert(find);
        }
        let base = web::base_url();
        let location = format!(
            "{}{}{}",
            base.trim_end_matches('/'),
            web::link_prefix(),
            encode_path(&prepared.names)
        );
        screen_path = Some(prepared.names);
        location
    };
    if json {
        // The client follows the URL in the JSON, so it is held to the same rule as the Location of a
        // redirect: a target that is not a path of this site goes to the root.
        send_json_redirect(
            screen_path,
            &http_redirect_location(factory, &location),
            &parameters,
            again,
        );
    } else {
        let location = with_query(location, &parameters);
        web::send_redirect(&http_redirect_location(factory, &location));
    }
    Ok(())
}

/// Whether an absolute url names the host this request came to, as Java's `isSameOriginRedirect`.
fn same_origin(url: &str) -> bool {
    let after = url.split_once("://").map_or("", |(_, rest)| rest);
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let host = web::host_name(true);
    !host.is_empty() && authority.eq_ignore_ascii_case(&host)
}

/// The messages held, as a JSON answer has them in `messageInfos`: each `{message, type}`. None when there are none.
fn message_infos() -> Option<Value> {
    let infos: Vec<Value> = ExecutionContext::with_current(|ec| {
        let facade = ec.message();
        let messages = facade.messages().iter().enumerate();
        let as_info = |(index, text): (usize, &String)| {
            Value::Map(indexmap::IndexMap::from_iter([
                ("message".to_string(), Value::string(text)),
                ("type".to_string(), Value::string(facade.message_type(index))),
            ]))
        };
        messages.map(as_info).collect()
    })
    .unwrap_or_default();
    (!infos.is_empty()).then_some(Value::List(infos))
}

/// Java's `sendJsonRedirect`: `screenUrl` (the path with its parameters), `screenPathList` and `screenParameters` for a screen, else
/// `redirectUrl`, with the messages and the current parameters. The errors give it their status, as for any JSON answer
/// (`web::error_status`: 400 for a refusal, 500 for a fault). `again` (a response `url="."`) adds `screenAgain: true`, so the
/// browser takes the answer as the screen shown again (not in Java).
fn send_json_redirect(
    screen_path: Option<Vec<String>>,
    location: &str,
    parameters: &BTreeMap<String, String>,
    again: bool,
) {
    use moqui_lib::object::Value as V;
    let mut map = indexmap::IndexMap::default();
    match screen_path {
        Some(names) => {
            map.insert(
                "screenPathList".to_string(),
                V::List(names.iter().map(V::string).collect()),
            );
            let mut shown = serde_json::Value::Object(
                parameters
                    .iter()
                    .map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone())))
                    .collect(),
            );
            web::strip_credential_parameters(&mut shown);
            let screen_parameters = shown
                .as_object()
                .map(|object| {
                    object
                        .iter()
                        .map(|(name, value)| (name.clone(), V::string(value.as_str().unwrap_or(""))))
                        .collect()
                })
                .unwrap_or_default();
            map.insert("screenParameters".to_string(), V::Map(screen_parameters));
            map.insert(
                "screenUrl".to_string(),
                V::string(with_query(
                    format!("{}{}", web::link_prefix(), encode_path(&names)),
                    parameters,
                )),
            );
            if again {
                map.insert("screenAgain".to_string(), V::Bool(true));
            }
        }
        None => {
            map.insert(
                "redirectUrl".to_string(),
                V::string(with_query(location.to_string(), parameters)),
            );
        }
    }
    if let Some(infos) = message_infos() {
        map.insert("messageInfos".to_string(), infos);
    }
    let validation = ExecutionContext::with_current(|ec| ec.message().validation_errors().to_vec()).unwrap_or_default();
    if !validation.is_empty() {
        map.insert(
            "validationErrors".to_string(),
            V::List(
                validation
                    .iter()
                    .map(|error| {
                        V::Map(
                            validation_map(error)
                                .into_iter()
                                .map(|(key, value)| (key, V::string(value)))
                                .collect(),
                        )
                    })
                    .collect(),
            ),
        );
    }
    let mut current = serde_json::Value::Object(
        web::parameters()
            .into_iter()
            // nor a secret, nor the body as it came, which has every field again
            .filter(|(name, value)| !matches!(value, V::Object(_)) && crate::user::kept::keeps(name))
            .map(|(name, value)| {
                (
                    name,
                    serde_json::Value::String(moqui_lib::object::to_plain_string(&value)),
                )
            })
            .collect(),
    );
    web::strip_credential_parameters(&mut current);
    if let Some(object) = current.as_object() {
        map.insert(
            "currentParameters".to_string(),
            V::Map(
                object
                    .iter()
                    .filter(|(name, _)| name.as_str() != "moquiSessionToken")
                    .map(|(name, value)| (name.clone(), V::string(value.as_str().unwrap_or(""))))
                    .collect(),
            ),
        );
    }
    web::send_json_response(V::Map(map));
}

/// The non-empty values of the `parameter` entries of the screens on the path `names`, from the context or the request.
///
/// `again` is the parameters the response names, for the screen shown again (`url="."`): one that it does not name and that a
/// row's link only posted is what the page had, not the row's ([`super::page_values`]).
fn path_parameters(
    info: &ScreenUrlInfo,
    names: &[String],
    again: Option<&BTreeMap<String, String>>,
) -> Result<BTreeMap<String, String>, Error> {
    let mut out = BTreeMap::new();
    let (Some(root), Some(factory)) = (
        info.path_defs.first(),
        ExecutionContext::with_current(|ec| Arc::clone(ec.factory())),
    ) else {
        return Ok(out);
    };
    let target = match ScreenUrlInfo::resolve(&factory, &root.location, names, info.last_standalone) {
        Ok(target) => target,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(out),
        Err(err) => return Err(err),
    };
    for item in target.parameter_items.values() {
        let mut text = parameter_value(item)?
            .map(|value| moqui_lib::object::to_plain_string(&value))
            .unwrap_or_default();
        let unnamed = again.is_some_and(|named| !named.contains_key(&item.name));
        if unnamed && !target.has_page_parameter(&item.name) {
            if let Some(own) = super::page_values::own(&item.name, &text) {
                text = own;
            }
        }
        if !text.is_empty() {
            out.insert(item.name.clone(), text);
        }
    }
    Ok(out)
}

/// Messages ride the session to the next screen, which shows them, as Java's `saveMessagesToSession`: each message
/// with its type, the errors, and the validation errors for the fields of the form that was submitted. Those of a
/// page's transition go in words, without their refusal codes ([`web::told`]).
fn save_messages() {
    let (messages, errors, mut validation) = ExecutionContext::with_current(|ec| {
        let facade = ec.message();
        let messages: Vec<(String, String)> = facade
            .messages()
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let kind = facade.message_type(index).to_string();
                let refused = web::refusal_codes::is_refusal_type(&kind);
                (if refused { web::told(text.clone()) } else { text.clone() }, kind)
            })
            .collect();
        (messages, facade.errors().to_vec(), facade.validation_errors().to_vec())
    })
    .unwrap_or_default();
    // a refusal whose code names a field is shown at the field, where the next page has it, as a validation error is
    let (errors, of_fields) = web::told_errors(errors);
    for error in &mut validation {
        error.message = web::told(std::mem::take(&mut error.message));
    }
    // A validation error is saved as one, which the next page shows with its field; its text is not also an error line, nor
    // a line of an error that a service threw with `errorsString`, which writes it with its field.
    let as_text: Vec<String> = validation.iter().map(|error| error.message.clone()).collect();
    let with_field: Vec<String> = validation
        .iter()
        .map(crate::context::ValidationError::to_string_pretty)
        .collect();
    let errors: Vec<String> = errors
        .into_iter()
        .filter(|message| !as_text.contains(message))
        .filter_map(|message| web::refusal_codes::without_lines(message, &with_field))
        .collect();
    let is_new = |refused: &crate::context::ValidationError| {
        let same = |error: &crate::context::ValidationError| {
            error.field == refused.field && refused.message.starts_with(&error.message)
        };
        !validation.iter().any(same)
    };
    let of_fields: Vec<_> = of_fields.into_iter().filter(is_new).collect();
    validation.extend(of_fields);
    let validation: Vec<_> = validation.iter().map(validation_map).collect();
    if !(messages.is_empty() && errors.is_empty() && validation.is_empty()) {
        user::session::add_flash(&messages, &errors, &validation);
    }
}

/// Java's `ValidationError.getMap()`: the names, their `camelCaseToPretty` forms, and the message.
fn validation_map(error: &crate::context::ValidationError) -> BTreeMap<String, String> {
    let pretty = moqui_lib::string::camel_case_to_pretty;
    BTreeMap::from([
        ("form".to_string(), error.form.clone()),
        ("formPretty".to_string(), pretty(&error.form)),
        ("field".to_string(), error.field.clone()),
        ("fieldPretty".to_string(), pretty(&error.field)),
        ("serviceName".to_string(), error.service.clone()),
        ("serviceNamePretty".to_string(), pretty(&error.service)),
        ("message".to_string(), error.message.clone()),
    ])
}

/// The request parameters of a failed submit ride the session so the form shows what was typed, but for secrets.
fn save_error_parameters() {
    user::session::set_error_parameters(kept_parameters());
}

/// The request's parameters kept for the session's next request (`save-parameters`), but those of a request another
/// site started or a page loads as a part ([`web::get_write_refused`]): what those name is not the user's.
fn save_parameters() {
    if web::current_request().is_some_and(|request| web::get_write_refused(&request)) {
        return;
    }
    user::session::save_parameters(kept_parameters());
}

/// The request's parameters the session may keep: a page parameter is of the page that sent it, and the session's next
/// request may be another tab's (root_parameters.rs).
fn kept_parameters() -> impl Iterator<Item = (String, Value)> {
    web::parameters()
        .into_iter()
        .filter(|(name, _)| !web::is_page_parameter(name))
}

pub(super) fn with_query(mut location: String, parameters: &BTreeMap<String, String>) -> String {
    let mut query = String::new();
    for (name, value) in parameters {
        if value.is_empty() {
            continue;
        }
        if !query.is_empty() {
            query.push('&');
        }
        query.push_str(&encode_component(name));
        query.push('=');
        query.push_str(&encode_component(value));
    }
    if !query.is_empty() {
        location.push(if location.contains('?') { '&' } else { '?' });
        location.push_str(&query);
    }
    // A header cannot carry a line break.
    location.retain(|ch| ch != '\r' && ch != '\n');
    location
}

pub(super) fn encode_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `condition` holds in the current context.
pub(crate) fn check_condition(condition: &Condition) -> Result<bool, Error> {
    match condition {
        Condition::Expression(expression) => script::eval_condition(expression),
        Condition::Wrapped(actions) => {
            let _frame = ContextFrame::push();
            actions.run()?;
            Ok(matches!(
                script::context_value(CONDITION_FIELD),
                Some(Value::Bool(true))
            ))
        }
    }
}

/// How a screen render or transition begins its transaction: with the transaction cache (`cache`), a screen operation
/// being where a transaction starts, unless the `screen-facade` `tx-cache` is `false` (read once).
fn screen_attribute() -> crate::transaction::TransactionAttribute {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let cache = *CACHE.get_or_init(|| crate::context::conf_env::setting("screen-facade@tx-cache") != "false");
    if cache {
        crate::transaction::TransactionAttribute::Cache
    } else {
        crate::transaction::TransactionAttribute::UseOrBegin
    }
}

/// Run `body`, in a transaction when `begin` is set, as [`screen_attribute`] says. The
/// transaction joins one already in place. Errors the actions left in the message facade roll it back without failing
/// the call.
pub(super) fn in_transaction<T>(
    begin: bool,
    timeout: Option<i64>,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let facade = if begin {
        ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()
    } else {
        None
    };
    let Some(facade) = facade else {
        return body();
    };
    let tx = facade.transactions_for(crate::service::semaphore_entity_name())?;
    let timeout = timeout
        .and_then(|seconds| u64::try_from(seconds).ok())
        .map(std::time::Duration::from_secs);
    let mut rolled_back = false;
    let mut kept = None;
    let outcome = tx.run(screen_attribute(), timeout, || {
        let _deadline = script::DeadlineGuard::new(tx.time_remaining());
        kept = Some(body()?);
        if screen_has_error() {
            rolled_back = true;
            tx.set_rollback_only("Errors running screen actions")?;
        }
        Ok(())
    });
    match outcome {
        Err(err) if rolled_back && ErrorKind::of(&err) == ErrorKind::RollbackOnly => {}
        other => other.map_err(Error::from)?,
    }
    kept.ok_or_else(|| Error::new("the transaction body did not finish"))
}

fn missing_parameter(transition: &TransitionDef) -> Option<String> {
    transition
        .required_parameters()
        .into_iter()
        .find(|name| is_empty(script::context_value(name).or_else(|| web::parameter(name)).as_ref()))
        .map(str::to_string)
}

pub(super) fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.is_empty(),
        Some(_) => false,
    }
}

/// Log a write refused because it may not be the page's own (`kind` of [`crate::security_events`]).
fn log_refused_write(factory: &ExecutionContextFactory, job: &Job<'_>, kind: &'static str) {
    let detail = format!(
        "{} {}",
        job.method.to_ascii_uppercase(),
        super::token_route::redact(factory, &job.request.path)
    );
    crate::security_events::note_refusal(kind, &web::current_client_ip(), &detail);
}

/// A GET (or HEAD) of a transition that runs actions and is not read-only, started by another site
/// ([`web::started_by_another_site`]) and carrying no session token: refused, since a GET is not token-checked and a
/// cross-site link carries the `SameSite=Lax` cookie (plans/archive/Security-Review.md SEC-WEB-04, SEC-TLS-04). The app's own
/// links and a typed URL still run, as does a request with no browser's headers. So is one the browser loads as a part
/// of a page ([`web::loaded_as_subresource`]): an image of this site in a stored rich text (SEC-CLI-82).
fn cross_site_write(job: &Job<'_>, transition: &TransitionDef) -> Result<bool, Error> {
    if matches!(
        job.method.to_ascii_lowercase().as_str(),
        "post" | "put" | "patch" | "delete"
    ) {
        return Ok(false);
    }
    if transition.read_only || !runs_actions(transition) {
        return Ok(false);
    }
    if !web::get_write_refused(job.request) {
        return Ok(false);
    }
    Ok(!session_token_presented(job)?)
}

fn csrf_rejected(job: &Job<'_>, transition: &TransitionDef) -> Result<bool, Error> {
    if !matches!(
        job.method.to_ascii_lowercase().as_str(),
        "post" | "put" | "patch" | "delete"
    ) {
        return Ok(false);
    }
    // Only a transition that runs something can change data. The scan resolver changes none, but a POST of it is the
    // page's own scan and carries the token as the page's other posts do.
    if !runs_actions(transition) && transition.implicit != super::Implicit::ScanResolve {
        return Ok(false);
    }
    let required = match transition.require_session_token {
        Some(flag) => flag,
        None => web::require_session_token(),
    };
    if !required {
        return Ok(false);
    }
    let expected = user::csrf_token()?;
    if expected.is_empty() {
        return Ok(false);
    }
    let presented = text_of(job.parameters.get("moquiSessionToken"));
    let presented = if presented.is_empty() {
        ["moquisessiontoken", "sessiontoken", "x-csrf-token"]
            .iter()
            .find_map(|name| job.request.header(name).filter(|text| !text.is_empty()))
            .unwrap_or("")
            .to_string()
    } else {
        presented
    };
    Ok(!constant_time_eq(presented.as_bytes(), expected.as_bytes()))
}

/// Whether the request presented the session's token (a parameter or a header) and it matches.
fn session_token_presented(job: &Job<'_>) -> Result<bool, Error> {
    let expected = user::csrf_token()?;
    if expected.is_empty() {
        return Ok(false);
    }
    let presented = text_of(job.parameters.get("moquiSessionToken"));
    let presented = if presented.is_empty() {
        ["moquisessiontoken", "sessiontoken", "x-csrf-token"]
            .iter()
            .find_map(|name| job.request.header(name).filter(|text| !text.is_empty()))
            .unwrap_or("")
            .to_string()
    } else {
        presented
    };
    Ok(!presented.is_empty() && constant_time_eq(presented.as_bytes(), expected.as_bytes()))
}

pub(super) fn text_of(value: Option<&Value>) -> String {
    value.map(moqui_lib::object::to_plain_string).unwrap_or_default()
}
