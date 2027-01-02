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

//! The in-process [`ScreenLink`](moqui_tui::ScreenLink) (plans/archive/Screen-TUI-Impl.md 2.7, 4.1). Each call runs on the
//! factory's request pool in a fresh execution context, logged in as the link's user, as the SSH shell's commands are;
//! the client holds no permission logic. Until a user is logged in, every call answers [`LinkError::Auth`], so the client
//! shows its login dialog; only the dialog's own calls run with no user (the login, a code sent, and on a system with
//! no accounts the first administrator's setup). The link holds the factory weakly, as the SSH tasks do: a session over
//! SSH never keeps a stopped server alive, and its calls then answer that the server is stopping.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use moqui_core::context::{client_text, Error, ErrorKind, ExecutionContext, ExecutionContextFactory};
use moqui_core::screen::{
    RenderOptions, RenderOrigin, RenderOutput, PAGE_PARAMETERS_HEADER, PAGE_PATH_HEADER, SUITE_HEADER,
};
use moqui_core::user::CodeLogin;
use moqui_lib::object::Value;
use moqui_lib::string::url_encode;
use moqui_lib::sync::lock;
use moqui_tui::{
    counts_of, query_parameters, AdminAccount, AdminSetup, Choice, CodeAsk, LinkCall, LinkError, Look, Mark, MenuItem,
    Messages, Push, PushSink, Pushes, RawBody, Reply, ScreenLink, ScreenModel, Sendable, ShellAction, ShellInfo,
    ShellKey, Subscription, TabAsk, TransitionOutcome, ValidationError, Watched, WATCH_TOPIC,
};

use crate::term::session::Account;

/// Redirects a level or a fragment follows before it gives up: a transition answers its screen with one.
const FRAGMENT_REDIRECTS: usize = 4;

/// One request of a link, as its transport sends it.
pub struct Ask {
    /// A path on the server, with no query.
    pub path: String,
    /// `GET` or `POST`.
    pub method: String,
    pub parameters: BTreeMap<String, String>,
    /// `Accept: application/json`: a transition answers JSON.
    pub json: bool,
    /// Rendered in the `tui` mode.
    pub tui: bool,
    /// A screen the user goes to, kept in the history; a fragment, options or a file are not.
    pub remember: bool,
    /// For a level above the leaf, the leaf's path (no query): sent as `X-Moqui-Page-Path`, so a level the user may not
    /// open alone answers as that page's frame (docs/security/Attack-Surface-Web.md, "Parent frames"). Empty otherwise.
    pub page: String,
    /// What the screen shown was opened for, sent as `X-Moqui-Page-Parameters` (docs/ui/Qvt-Client.md, "Page parameters"),
    /// without what the request names itself. Empty for a screen with none; [`Link`] sets it.
    pub page_parameters: String,
    /// The suite of apps the screen shown is of, sent as `X-Moqui-Suite` ("Suites" there). Empty for none; [`Link`] sets it.
    pub suite: String,
}

thread_local! {
    /// What the call on this thread says of the session it is of ([`ScreenLink::call_at`]): a call is made on one thread
    /// from its first request to its last, so each of them says it without its [`Ask`] naming it.
    static TAB: RefCell<Option<TabAsk>> = const { RefCell::new(None) };
}

/// What the requests on this thread say of the session they are of, while it watches for changes.
pub(crate) fn tab_ask() -> Option<TabAsk> {
    TAB.with(|tab| tab.borrow().clone())
}

/// The requests on this thread are of `tab` until this is dropped.
pub(crate) struct OfTab;

impl OfTab {
    pub(crate) fn set(tab: &TabAsk) -> Self {
        TAB.with(|held| *held.borrow_mut() = Some(tab.clone()));
        Self
    }
}

impl Drop for OfTab {
    fn drop(&mut self) {
        TAB.with(|held| *held.borrow_mut() = None);
    }
}

/// How a [`Link`] reaches the server: in this process ([`InProcess`]) or over HTTP ([`crate::tui_remote::Http`]). Every
/// answer is a [`RenderOutput`], so the link reads both the same way.
pub trait Transport: Send + Sync {
    /// # Errors
    ///
    /// [`LinkError::Auth`] when no user is logged in, [`LinkError::Remote`] when the request cannot be made.
    fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError>;

    /// # Errors
    ///
    /// [`LinkError::Remote`] with the reason the login was refused.
    fn login(&self, username: &str, password: &str, code: &str) -> Result<(), LinkError>;

    /// Send a second factor's code to `factor` for a login the password starts; the answer says where it went.
    ///
    /// # Errors
    ///
    /// [`LinkError::Remote`] with the reason no code was sent.
    fn send_code(&self, _username: &str, _password: &str, _factor: &str) -> Result<String, LinkError> {
        Err(LinkError::Remote("this connection does not send codes".into()))
    }

    /// The password rules while the server has no accounts and the login dialog creates the first administrator: by
    /// default the Login screen's `initialAdminNeeded` JSON, as a client over HTTP asks it.
    ///
    /// # Errors
    ///
    /// [`LinkError::Remote`] when the request fails or the answer is not that JSON.
    fn initial_admin(&self) -> Result<Option<AdminSetup>, LinkError> {
        initial_admin_over(self)
    }

    /// Create the first administrator: by default `createInitialAdminAccount` posted for JSON with the session token
    /// `initialAdminNeeded` handed out, in that session (the client keeps its cookie). Once any account exists no token
    /// is handed out, and the service refuses in any case.
    ///
    /// # Errors
    ///
    /// [`LinkError::Remote`] with the server's refusal.
    fn create_initial_admin(&self, account: &AdminAccount) -> Result<(), LinkError> {
        create_initial_admin_over(self, account)
    }

    /// The logged-in user's name, for the title line.
    fn user(&self) -> Option<String>;

    /// Pushed notifications for the logged-in user, until the answer drops; none when this transport cannot push.
    fn subscribe(&self, _sink: PushSink) -> Option<Subscription> {
        None
    }
}

/// The service's refusal once any account exists, which a client that finds no setup needed answers too.
const ACCOUNTS_EXIST: &str = "Can only create initial admin account if there are no UserAccount records";
const INITIAL_ADMIN_NEEDED: &str = "org.moqui.impl.UserServices.get#InitialAdminNeeded";
const CREATE_INITIAL_ADMIN: &str = "org.moqui.impl.UserServices.create#InitialAdminAccount";

/// [`Transport::initial_admin`] by HTTP requests through `transport`.
pub(crate) fn initial_admin_over<T: Transport + ?Sized>(transport: &T) -> Result<Option<AdminSetup>, LinkError> {
    Ok(admin_needed(transport)?.map(|(setup, _)| setup))
}

/// [`Transport::create_initial_admin`] by HTTP requests through `transport`.
pub(crate) fn create_initial_admin_over<T: Transport + ?Sized>(
    transport: &T,
    account: &AdminAccount,
) -> Result<(), LinkError> {
    let Some((_, token)) = admin_needed(transport)? else {
        return Err(LinkError::Remote(ACCOUNTS_EXIST.into()));
    };
    let parameters = BTreeMap::from([
        ("moquiSessionToken".to_string(), token),
        ("username".to_string(), account.username.clone()),
        ("newPassword".to_string(), account.password.clone()),
        ("newPasswordVerify".to_string(), account.verify.clone()),
        ("userFullName".to_string(), account.full_name.clone()),
        ("emailAddress".to_string(), account.email.clone()),
        ("setupSecret".to_string(), account.setup_secret.clone()),
        ("joinAdvanced".to_string(), account.join_advanced.to_string()),
    ]);
    let output = transport.send(Ask {
        path: "/Login/createInitialAdminAccount".to_string(),
        method: "POST".to_string(),
        parameters,
        json: true,
        tui: false,
        remember: false,
        page: String::new(),
        page_parameters: String::new(),
        suite: String::new(),
    })?;
    // the transition's redirect to the Login screen is its success
    if (300..400).contains(&output.status) {
        return Ok(());
    }
    let outcome = outcome_from(&output)?;
    let mut errors = outcome.messages.errors;
    errors.extend(
        outcome
            .messages
            .validation_errors
            .into_iter()
            .map(|error| error.message),
    );
    if errors.is_empty() {
        Ok(())
    } else {
        Err(LinkError::Remote(errors.join("; ")))
    }
}

/// `initialAdminNeeded`: while no account exists, the password rules and the session token to post the account with.
fn admin_needed<T: Transport + ?Sized>(transport: &T) -> Result<Option<(AdminSetup, String)>, LinkError> {
    let output = transport.send(Ask {
        json: true,
        ..Ask::get("/Login/initialAdminNeeded".to_string())
    })?;
    check_status(&output)?;
    let text = output.body_text();
    let value = serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|err| LinkError::Remote(format!("initialAdminNeeded: {err}: {}", snippet(&text))))?;
    if json_field(&value, "needed") != "true" {
        return Ok(None);
    }
    let token = json_field(&value, "sessionToken");
    Ok(Some((admin_setup_of(|name| json_field(&value, name)), token)))
}

/// The password rules of `get#InitialAdminNeeded`'s answer, each by its name.
fn admin_setup_of(field: impl Fn(&str) -> String) -> AdminSetup {
    let number = |name: &str| field(name).trim().parse::<u32>().unwrap_or(0);
    AdminSetup {
        min_length: number("minLength"),
        min_digits: number("minDigits"),
        min_others: number("minOthers"),
        secret_required: field("secretRequired") == "true",
    }
}

/// Run a service with no user, its errors (validation errors too) the error and cleared, as a login's services run.
fn anonymous_service(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
    let result = moqui_core::service::sync(name, parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors_text();
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    if !errors.is_empty() {
        return Err(Error::new(errors.join("\n")));
    }
    result
}

/// The client's [`ScreenLink`] over a [`Transport`].
#[derive(Clone)]
pub struct Link<T> {
    transport: T,
    /// The path of the last level that rendered, used to resolve a relative transition or options url.
    last_path: Arc<Mutex<String>>,
    /// The page parameters the last screen's answer told, by name.
    page_parameters: Arc<Mutex<BTreeMap<String, String>>>,
    /// Where an app's offers follow them (`followsPage` of the shell data), those the shell data was asked with.
    shell_page: Arc<Mutex<Option<BTreeMap<String, String>>>>,
    /// The suite of the app the shell was last asked for; an app of none stays in it.
    suite: Arc<Mutex<String>>,
}

enum NavigationReply {
    Screen(Box<ScreenModel>),
    Attachment(RawBody),
}

/// The link in this process.
pub type HostLink = Link<InProcess>;

/// What the user turned off for agents, and the scope of a narrow credential.
type LinkNarrowing = (Option<Arc<moqui_core::user::withhold::Withheld>>, Option<String>);

/// Each call on the factory's request pool, in a fresh execution context logged in as the link's user.
#[derive(Clone)]
pub struct InProcess {
    factory: Weak<ExecutionContextFactory>,
    /// The user the calls run as, once logged in.
    user: Arc<Mutex<Option<String>>>,
    /// That user's id, known after the first call: the notifications a push takes are routed by it.
    user_id: Arc<Mutex<Option<String>>>,
    /// The client's address (the SSH peer, the browser terminal's request), which a login checks `ipAllowed`
    /// against; with none, an account held to one is refused, as for any credential's sign-in.
    client_ip: Arc<Mutex<String>>,
    /// The client came through an edge node's tunnel, which named that address.
    via_edge: Arc<std::sync::atomic::AtomicBool>,
    /// The origin, transition gate and read fence of each render (plans/archive/LLM-A2A-Assist.md 4.7): a person's terminal,
    /// unless the owner of the link says otherwise (`agent-apps`, an agent's screen session).
    options: Arc<Mutex<RenderOptions>>,
    /// The last 409 answer of a gated render that held a write (`{"heldWrite": ..., "approvalMismatch"?: ...}`), until
    /// its owner takes it.
    held: Arc<Mutex<Option<serde_json::Value>>>,
    /// The session attributes a screen put (`ec.web.sessionAttributes`) between calls, as the web session of a browser
    /// keeps them, for what a screen shows once after a redirect (a created token). The framework's own `moqui.`
    /// attributes are not carried. Requests run at once (an options load beside a screen) each apply only what they
    /// changed, so one does not drop or bring back what another set or removed.
    attributes: Arc<Mutex<BTreeMap<String, serde_json::Value>>>,
    /// The listener the link's calls came over, which each call's context says: `SSH` for the SSH server's terminal
    /// client, the page's for a browser terminal, so the listener services know the caller's own
    /// (plans/archive/Runtime-Config.md §3.6). Read at each call: a kept session's changes as pages attach to it.
    listener: crate::term::Origin,
    /// Whether the last login or code request was refused for credentials that were not valid, as the login noted it
    /// for a web sign-in ([`moqui_core::web::take_auth_failure`]): the SSH dialog counts it toward web protection's ban
    /// (plans/archive/Runtime-Config.md §3.9), and no other refusal (an expired password, a disabled account, a failure).
    invalid_login: Arc<std::sync::atomic::AtomicBool>,
    /// The standing of the password the last login proved ([`HostLink::take_password_standing`]).
    standing: Arc<Mutex<Option<moqui_core::user::PasswordStanding>>>,
    /// The sign-in attempt the last code was sent for ([`moqui_core::user::send_login_code`]), until a login ends it.
    code_attempt: Arc<Mutex<Option<String>>>,
    /// What the user turned off for agents, set on each call's context after its login: an agent's screen session of
    /// a drawer or terminal run, and the scope it goes by ([`HostLink::set_narrowing`]). None for a person's own terminal.
    narrowing: Arc<Mutex<LinkNarrowing>>,
    /// The scope of the narrow credential the link's session was opened with ([`Account::scope`]), which each call keeps.
    scope: Option<String>,
    /// What stands for the link where a browser has its session, for what its screens watch
    /// ([`moqui_core::watch::of_link`]). Of this process, and never sent.
    link: Arc<str>,
}

impl<T: Transport> Link<T> {
    pub fn over(transport: T) -> Self {
        Self {
            transport,
            last_path: Arc::new(Mutex::new(String::new())),
            page_parameters: Arc::default(),
            shell_page: Arc::default(),
            suite: Arc::default(),
        }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// The drawer for `path`, from the `menuData` transition.
    ///
    /// # Errors
    ///
    /// Returns [`LinkError::Remote`] when the menu request fails or the body is not a JSON array.
    pub fn menu(&self, path: &str) -> Result<Vec<MenuItem>, LinkError> {
        let output = self.send(Ask::get(menu_url(path)))?;
        menu_from(&output)
    }

    /// Send `ask` with what the screen shown was opened for, but for what the request names itself: a form's own hidden
    /// value is that of the screen it was drawn in.
    fn send(&self, mut ask: Ask) -> Result<RenderOutput, LinkError> {
        ask.page_parameters = lock(&self.page_parameters)
            .iter()
            .filter(|(name, value)| !value.is_empty() && ask.parameters.get(*name).is_none_or(String::is_empty))
            .map(|(name, value)| format!("{}={}", url_encode(name), url_encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        ask.suite.clone_from(&lock(&self.suite));
        self.transport.send(ask)
    }

    fn absolute(&self, url: &str) -> String {
        let base = lock(&self.last_path).clone();
        resolve_url(&base, url)
    }

    /// A level and the redirects it answers. `page` is empty for the leaf, and for a parent the leaf's path: a parent does
    /// not become the base of relative urls, which stays the leaf's.
    fn navigation_reply(
        &self,
        path: &str,
        parameters: &BTreeMap<String, String>,
        page: &str,
    ) -> Result<NavigationReply, LinkError> {
        let mut path = self.absolute(path);
        let mut parameters = parameters.clone();
        let mut carried = Messages::default();
        for _ in 0..FRAGMENT_REDIRECTS {
            let mut ask = self.tui_ask(path.clone(), &parameters, true);
            ask.page = page.to_string();
            let output = self.send(ask)?;
            if !(300..400).contains(&output.status) && is_attachment(&output) {
                check_status(&output)?;
                return Ok(NavigationReply::Attachment(raw_body(output)));
            }
            if let Some(redirect) = redirect_of(&output)? {
                (path, parameters) = (redirect.path, redirect.parameters);
                carry(&mut carried, redirect.messages);
                continue;
            }
            let mut model = model_from(&output)?;
            carry(&mut carried, std::mem::take(&mut model.messages));
            model.messages = carried;
            if page.is_empty() {
                *lock(&self.last_path) = model.screen.path.clone();
                if let Some(told) = output.header(PAGE_PARAMETERS_HEADER) {
                    lock(&self.page_parameters).extend(moqui_core::web::form_pairs(told));
                }
                let now = lock(&self.page_parameters).clone();
                model.shell_again = lock(&self.shell_page).as_ref().is_some_and(|asked| *asked != now);
            }
            return Ok(NavigationReply::Screen(Box::new(model)));
        }
        Err(LinkError::Remote(format!("{path} redirected too many times")))
    }

    /// `url` resolved against the level that rendered last, as each request resolves it.
    pub fn resolve(&self, url: &str) -> String {
        self.absolute(url)
    }

    /// Render `path` in the `tui` mode. A screen the user goes to is remembered for the history and as the base of
    /// relative urls; a fragment is neither.
    fn render_tui(
        &self,
        path: String,
        parameters: &BTreeMap<String, String>,
        remember: bool,
    ) -> Result<RenderOutput, LinkError> {
        self.send(self.tui_ask(path, parameters, remember))
    }

    fn tui_ask(&self, path: String, parameters: &BTreeMap<String, String>, remember: bool) -> Ask {
        Ask {
            path,
            method: "GET".to_string(),
            parameters: parameters.clone(),
            json: false,
            tui: true,
            remember,
            page: String::new(),
            page_parameters: String::new(),
            suite: String::new(),
        }
    }

    /// What a part of a session's screen shows now: its level or fragment asked again, with nothing kept of the answer
    /// here or on the server.
    fn look(&self, call: &LinkCall) -> Result<Watched, LinkError> {
        Ok(match self.look_at(call)? {
            Some(output) => watched_of(&output, &output.body_text()),
            None => Watched {
                mark: Mark::Refused,
                look: None,
            },
        })
    }

    /// The answer a look gets, none when the server cannot answer one quietly.
    fn look_at(&self, call: &LinkCall) -> Result<Option<RenderOutput>, LinkError> {
        let none = String::new();
        let (url, parameters, page) = match call {
            LinkCall::Level { path, parameters } => (path, parameters, &none),
            LinkCall::Parent { path, page, parameters } => (path, parameters, page),
            LinkCall::Fragment { url, parameters } => (url, parameters, &none),
            _ => return Err(LinkError::Missing("a look at a part".to_string())),
        };
        let url = self.absolute(url);
        let (path, query) = split_query(&url);
        let mut asked = query.map(query_parameters).unwrap_or_default();
        asked.extend(parameters.clone());
        let mut path = path.to_string();
        for _ in 0..FRAGMENT_REDIRECTS {
            let mut ask = self.tui_ask(path.clone(), &asked, false);
            ask.page.clone_from(page);
            let output = self.send(ask)?;
            if Mark::of(output.header(moqui_core::watch::WATCHED_HEADER)) == Mark::Refused {
                return Ok(None);
            }
            if let Some(redirect) = redirect_of(&output)? {
                (path, asked) = (redirect.path, redirect.parameters);
                continue;
            }
            return match (output.status, check_status(&output)) {
                (403, _) => Err(LinkError::Refused {
                    text: NOT_YOUR_PAGE.to_string(),
                    gone: false,
                }),
                (404, Err(err)) => Err(LinkError::Refused {
                    text: err.to_string(),
                    gone: true,
                }),
                (_, checked) => checked.map(|()| Some(output)),
            };
        }
        Err(LinkError::Remote(format!("{url} redirected too many times")))
    }

    /// `url` (a query included) with `parameters` over it, `method` or else `default`.
    fn ask(&self, url: &str, method: &str, default: &str, parameters: &BTreeMap<String, String>, json: bool) -> Ask {
        let url = self.absolute(url);
        let (path, query) = split_query(&url);
        let mut asked = query.map(query_parameters).unwrap_or_default();
        asked.extend(parameters.clone());
        Ask {
            path: path.to_string(),
            method: if method.is_empty() {
                default.to_string()
            } else {
                method.to_ascii_uppercase()
            },
            parameters: asked,
            json,
            tui: false,
            remember: false,
            page: String::new(),
            page_parameters: String::new(),
            suite: String::new(),
        }
    }
}

impl Ask {
    fn get(path: String) -> Self {
        Self {
            path,
            method: "GET".to_string(),
            parameters: BTreeMap::new(),
            json: false,
            tui: false,
            remember: false,
            page: String::new(),
            page_parameters: String::new(),
            suite: String::new(),
        }
    }
}

impl HostLink {
    /// A link with no user: the client logs in through its dialog first.
    pub fn new(factory: &Arc<ExecutionContextFactory>) -> Self {
        Self::weak(Arc::downgrade(factory))
    }

    /// A link with no user over a factory the caller holds weakly.
    pub fn weak(factory: Weak<ExecutionContextFactory>) -> Self {
        Link::over(InProcess {
            factory,
            user: Arc::new(Mutex::new(None)),
            user_id: Arc::new(Mutex::new(None)),
            client_ip: Arc::new(Mutex::new(String::new())),
            via_edge: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            options: Arc::new(Mutex::new(RenderOptions {
                origin: RenderOrigin::Terminal,
                ..RenderOptions::default()
            })),
            held: Arc::new(Mutex::new(None)),
            attributes: Arc::new(Mutex::new(BTreeMap::new())),
            listener: crate::term::Origin::default(),
            invalid_login: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            standing: Arc::new(Mutex::new(None)),
            code_attempt: Arc::new(Mutex::new(None)),
            narrowing: Arc::default(),
            scope: None,
            link: {
                static LINKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                Arc::from(LINKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string())
            },
        })
    }

    /// Narrow the next calls by what the user turned off for agents and by the scope of the narrow credential the run
    /// goes by (an agent's screen session of a drawer or terminal run; `None` lifts each). Its siblings share it.
    pub fn set_narrowing(
        &self,
        withheld: Option<Arc<moqui_core::user::withhold::Withheld>>,
        floor_scope: Option<String>,
    ) {
        *lock(&self.transport.narrowing) = (withheld, floor_scope);
    }

    /// Whether the last login or code request was refused for credentials that were not valid; taken once.
    pub(crate) fn take_invalid_login(&self) -> bool {
        self.transport
            .invalid_login
            .swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    /// What the last login's password stood on, for a transport that asks again while its connection is open; taken once.
    pub(crate) fn take_password_standing(&self) -> Option<moqui_core::user::PasswordStanding> {
        lock(&self.transport.standing).take()
    }

    /// The link with its calls marked as come over `listener` (`SSH`), which each call's context says
    /// ([`moqui_core::listeners::origin`]).
    #[must_use]
    pub(crate) fn over_listener(mut self, listener: crate::term::Origin) -> Self {
        self.transport.listener = listener;
        self
    }

    /// The write the transition gate held on the last request, if it held one: the 409 body, `heldWrite` with its
    /// `argsHash`, and `approvalMismatch` when an approval did not match. Taken once.
    pub fn take_held(&self) -> Option<serde_json::Value> {
        lock(&self.transport.held).take()
    }

    /// The link with these render options from now on.
    #[must_use]
    pub fn with_render_options(self, options: RenderOptions) -> Self {
        self.set_render_options(options);
        self
    }

    /// A link of the same user, with the same last level to resolve urls against, whose renders take options of their
    /// own: an agent's session sends its lookups (options, values, fragments) through one that runs them fenced, while
    /// its presses go through one that holds writes.
    #[must_use]
    pub fn sibling(&self, options: RenderOptions) -> Self {
        Self {
            transport: InProcess {
                options: Arc::new(Mutex::new(options)),
                held: Arc::new(Mutex::new(None)),
                ..self.transport.clone()
            },
            last_path: Arc::clone(&self.last_path),
            page_parameters: Arc::clone(&self.page_parameters),
            shell_page: Arc::clone(&self.shell_page),
            suite: Arc::clone(&self.suite),
        }
    }

    /// The render options of the next calls: an agent's screen session sets the gate for each command.
    pub fn set_render_options(&self, options: RenderOptions) {
        *lock(&self.transport.options) = options;
    }

    pub fn render_options(&self) -> RenderOptions {
        lock(&self.transport.options).clone()
    }

    /// The address the dialog's login is checked against (`ipAllowed`).
    #[must_use]
    pub fn from_address(self, client_ip: impl Into<String>) -> Self {
        *lock(&self.transport.client_ip) = client_ip.into();
        self
    }

    /// Whether the client came through an edge node's tunnel, so its address is never this machine's.
    #[must_use]
    pub fn through_edge(self, via_edge: bool) -> Self {
        self.transport
            .via_edge
            .store(via_edge, std::sync::atomic::Ordering::Release);
        self
    }

    /// A link already logged in as `username`: `moqui tui --user` on a dev instance, and the tests.
    pub fn as_user(factory: &Arc<ExecutionContextFactory>, username: impl Into<String>) -> Self {
        Self::weak_as_user(Arc::downgrade(factory), username)
    }

    /// [`Self::as_user`] over a factory held weakly: an SSH session, logged in by the SSH server.
    pub fn weak_as_user(factory: Weak<ExecutionContextFactory>, username: impl Into<String>) -> Self {
        let link = Self::weak(factory);
        *lock(&link.transport.user) = Some(username.into());
        link
    }

    /// [`Self::weak_as_user`] of an account the caller knows by its id too: each call, the first as well, is that
    /// account's or is refused.
    pub(crate) fn weak_as_account(factory: Weak<ExecutionContextFactory>, account: &Account) -> Self {
        let mut link = Self::weak_as_user(factory, account.name.clone());
        link.transport.scope.clone_from(&account.scope);
        *lock(&link.transport.user_id) = Some(account.id.clone());
        link
    }

    /// The account the link is logged in as, once its login or a first call said which.
    pub(crate) fn account(&self) -> Option<Account> {
        let name = lock(&self.transport.user).clone()?;
        let id = lock(&self.transport.user_id).clone()?;
        Some(Account {
            id,
            name,
            scope: self.transport.scope.clone(),
        })
    }
}

/// Mark the request worker's context with the listener a link's call came over, when it came over one.
fn mark_listener(listener: Option<&'static str>) {
    if let Some(listener) = listener {
        ExecutionContext::with_current(|ec| ec.set_listener_origin(Some(listener.to_string())));
    }
}

impl InProcess {
    /// The factory, or [`LinkError::Remote`] once the server stopped.
    fn factory(&self) -> Result<Arc<ExecutionContextFactory>, LinkError> {
        self.factory
            .upgrade()
            .ok_or_else(|| LinkError::Remote("the server is stopping".into()))
    }

    /// Run `work` on the request pool with no user, as a login does, waiting for its answer.
    fn on_pool_anonymous<R, F>(&self, work: F) -> Result<R, LinkError>
    where
        R: Send + 'static,
        F: FnOnce() -> Result<R, Error> + Send + 'static,
    {
        let factory = self.factory()?;
        let client_ip = lock(&self.client_ip).clone();
        let via_edge = self.via_edge.load(std::sync::atomic::Ordering::Acquire);
        let listener = self.listener.get();
        let rx = factory
            .request_pool()
            .try_submit(Arc::clone(&factory), move || {
                mark_listener(listener);
                if via_edge {
                    moqui_core::user::with_edge_client_ip(&client_ip, work)
                } else {
                    moqui_core::user::with_client_ip(&client_ip, work)
                }
            })
            .map_err(link_error)?;
        match rx.recv() {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => Err(LinkError::Remote(client_text(err.message()))),
            Err(_) => Err(LinkError::Remote("request worker dropped the result".into())),
        }
    }

    /// Run `work` on the request pool as the link's user, waiting for its answer. The client calls this off its UI
    /// thread, so the wait holds a worker of the client's, never the keys.
    fn on_pool<R, F>(&self, work: F) -> Result<R, LinkError>
    where
        R: Send + 'static,
        F: FnOnce() -> Result<R, Error> + Send + 'static,
    {
        let Some(username) = self.user() else {
            return Err(LinkError::Auth("Authentication required".into()));
        };
        let factory = self.factory()?;
        let user_id = Arc::clone(&self.user_id);
        let listener = self.listener.get();
        let (withheld, floor_scope) = lock(&self.narrowing).clone();
        let scope = self.scope.clone();
        let rx = factory
            .request_pool()
            .try_submit(Arc::clone(&factory), move || {
                mark_listener(listener);
                moqui_core::user::internal_login_scoped(&username, scope.as_deref())?;
                // after the login and before the render's frames
                moqui_core::user::withhold::set_narrowing(withheld, floor_scope.as_deref());
                let id = moqui_core::user::current_user_id()?;
                {
                    // the account the link signed in as; a username given to another since is not this user's
                    let mut known = lock(&user_id);
                    if known.is_some() && *known != id {
                        moqui_core::user::logout_local()?;
                        return Err(Error::new("this account has another username now; sign in again"));
                    }
                    *known = id;
                }
                work()
            })
            .map_err(link_error)?;
        match rx.recv() {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => Err(link_error(err)),
            Err(_) => Err(LinkError::Remote("request worker dropped the result".into())),
        }
    }
}

impl Transport for InProcess {
    fn send(&self, ask: Ask) -> Result<RenderOutput, LinkError> {
        let factory = self.factory()?;
        let values = value_map(&ask.parameters);
        let options = lock(&self.options).clone();
        let gated = options.gate != moqui_core::screen::TransitionGate::Open;
        let told = ask.json && !options.origin.is_agent();
        let is_page = ask.tui && !options.origin.is_agent();
        let attributes = Arc::clone(&self.attributes);
        let tab = tab_ask();
        let link = Arc::clone(&self.link);
        let output = self.on_pool(move || {
            let kept = lock(&attributes).clone();
            for (name, value) in &kept {
                moqui_core::user::set_session_attribute_json(name, Some(value.clone()));
            }
            // after what it is given above, as a look for changes sets no session attribute
            let facade = factory.entity();
            let watched = tab
                .as_ref()
                .map(|tab| moqui_core::watch::of_link(facade.as_ref(), &link, tab.check));
            // The render's request is the thread's, as a served one is: a transition that writes its own response
            // (`ec.web.response`, a download) has one, as over HTTP.
            let mut render = moqui_core::screen::make_render(&factory)
                .screen_path(ask.path)
                .method(ask.method)
                .parameters(values)
                .options(options)
                .as_request(true);
            if ask.json {
                render = render.header("Accept", "application/json");
            }
            if ask.tui {
                render = render.render_mode("tui").history(ask.remember);
            }
            if !ask.page.is_empty() {
                render = render.header(PAGE_PATH_HEADER, page_path_header(&ask.page));
            }
            if !ask.page_parameters.is_empty() {
                render = render.header(PAGE_PARAMETERS_HEADER, ask.page_parameters);
            }
            if !ask.suite.is_empty() {
                render = render.header(SUITE_HEADER, ask.suite);
            }
            if let Some(tab) = &tab {
                render = render.header(moqui_core::watch::TAB_HEADER, tab.header.clone());
            }
            let rendered = render
                .render()
                .map_err(|err| if is_page { page_refusal(err) } else { err });
            if watched.is_some_and(|watched| watched.refused()) {
                return Ok(RenderOutput {
                    status: 200,
                    headers: vec![(moqui_core::watch::WATCHED_HEADER.to_string(), "refused".to_string())],
                    body: Vec::new(),
                });
            }
            if tab.is_some_and(|tab| tab.check) {
                return rendered;
            }
            let after: BTreeMap<String, serde_json::Value> = moqui_core::user::session_attribute_values()
                .into_iter()
                .filter(|(name, _)| !name.starts_with("moqui."))
                .collect();
            let mut shared = lock(&attributes);
            for name in kept.keys().filter(|name| !after.contains_key(*name)) {
                shared.remove(name);
            }
            for (name, value) in after {
                if kept.get(&name) != Some(&value) {
                    shared.insert(name, value);
                }
            }
            drop(shared);
            rendered
        });
        // a refusal the transition threw comes as an error, not in an answer the server told in words
        let output = match output {
            Err(LinkError::Remote(text)) if told => {
                return Err(LinkError::Remote(moqui_core::web::refusal_codes::in_words(&text)))
            }
            output => output?,
        };
        if gated && output.status == 409 {
            if let Ok(body) = serde_json::from_str::<serde_json::Value>(&output.body_text()) {
                if body.get("heldWrite").is_some() {
                    *lock(&self.held) = Some(body);
                }
            }
        }
        Ok(output)
    }

    /// The password, and for an account with a second factor the code, in one request: each call is its own context,
    /// so nothing is left pre-authenticated between the dialog's tries; a sent code's attempt is kept here for it.
    fn login(&self, username: &str, password: &str, code: &str) -> Result<(), LinkError> {
        let (name, secret, code) = (username.to_string(), password.to_string(), code.to_string());
        let invalid = Arc::clone(&self.invalid_login);
        let attempt = lock(&self.code_attempt).clone();
        let kept = Arc::clone(&self.standing);
        let (answer, user_id) = self.on_pool_anonymous(move || {
            let standing = moqui_core::user::PasswordStanding::of(&name)?;
            let answer = moqui_core::user::login_with_code(&name, &secret, &code, attempt.as_deref());
            let refused = moqui_core::web::take_auth_failure();
            invalid.store(answer.is_err() && refused, std::sync::atomic::Ordering::Release);
            // the account that logged in, read where it did: by a later call the username may be another's
            let user_id = moqui_core::user::current_user_id()?;
            // the terminal is for the organization's people (`crate::term`): told once the password, and the code, are right
            if matches!(answer, Ok(CodeLogin::LoggedIn))
                && moqui_core::user::is_outside_account(user_id.as_deref().unwrap_or_default())
            {
                return Err(Error::new(crate::term::NOT_OPEN));
            }
            *lock(&kept) = standing.filter(|_| matches!(answer, Ok(CodeLogin::LoggedIn)));
            Ok((answer?, user_id))
        })?;
        match answer {
            CodeLogin::LoggedIn => {
                let Some(user_id) = user_id.filter(|id| !id.is_empty()) else {
                    return Err(LinkError::Remote("the sign-in did not say whose it is".into()));
                };
                *lock(&self.user_id) = Some(user_id);
                *lock(&self.user) = Some(username.to_string());
                *lock(&self.code_attempt) = None;
                Ok(())
            }
            CodeLogin::CodeNeeded { text, sendable } => Err(LinkError::Code(CodeAsk {
                text,
                sendable: sendable
                    .into_iter()
                    .map(|factor| Sendable {
                        id: factor.factor_id,
                        label: factor.label,
                    })
                    .collect(),
            })),
        }
    }

    fn send_code(&self, username: &str, password: &str, factor: &str) -> Result<String, LinkError> {
        let (name, secret, id) = (username.to_string(), password.to_string(), factor.to_string());
        let invalid = Arc::clone(&self.invalid_login);
        let attempt = self.on_pool_anonymous(move || {
            // a full password check, counted as a login's is
            let sent = moqui_core::user::send_login_code(&name, &secret, &id);
            let refused = moqui_core::web::take_auth_failure();
            invalid.store(sent.is_err() && refused, std::sync::atomic::Ordering::Release);
            sent
        })?;
        *lock(&self.code_attempt) = Some(attempt);
        Ok(factor.to_string())
    }

    /// `get#InitialAdminNeeded` with no user, as the Login screen asks it; from another machine than the server (the
    /// SSH client's address) the setup takes the setup secret too.
    fn initial_admin(&self) -> Result<Option<AdminSetup>, LinkError> {
        let out = self.on_pool_anonymous(|| {
            let mut out = anonymous_service(INITIAL_ADMIN_NEEDED, &BTreeMap::new())?;
            out.insert(
                "secretRequired".to_string(),
                Value::Bool(!moqui_core::user::initial_admin_local()),
            );
            Ok(out)
        })?;
        let text = |name: &str| {
            out.get(name)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        Ok((text("needed") == "true").then(|| admin_setup_of(text)))
    }

    /// `create#InitialAdminAccount` with no user, as the Login screen's form posts it; it refuses once any account
    /// exists.
    fn create_initial_admin(&self, account: &AdminAccount) -> Result<(), LinkError> {
        let join_advanced = account.join_advanced.to_string();
        let parameters: BTreeMap<String, Value> = [
            ("username", &account.username),
            ("newPassword", &account.password),
            ("newPasswordVerify", &account.verify),
            ("userFullName", &account.full_name),
            ("emailAddress", &account.email),
            ("setupSecret", &account.setup_secret),
            ("joinAdvanced", &join_advanced),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), Value::string(value)))
        .collect();
        self.on_pool_anonymous(move || anonymous_service(CREATE_INITIAL_ADMIN, &parameters))?;
        Ok(())
    }

    fn user(&self) -> Option<String> {
        lock(&self.user).clone()
    }

    /// The notification topic of this process, filtered to the link's user as `/notws` filters a socket's, and the
    /// CalcGrid rooms' frames through a sink beside the sockets' (`notws::calc::LinkFrames`), with a socket's checks, as
    /// what Entity Watch says of its screens (`notws::link::LinkWatch`).
    fn subscribe(&self, sink: PushSink) -> Option<Subscription> {
        let frames_sink = Arc::clone(&sink);
        let frames = LinkFrames::start(
            Weak::clone(&self.factory),
            Arc::clone(&self.user_id),
            Box::new(move |frame: &serde_json::Value| frames_sink(frame_push(frame))),
        );
        let watch_sink = Arc::clone(&sink);
        let watch = LinkWatch::start(
            Weak::clone(&self.factory),
            Arc::clone(&self.link),
            Arc::clone(&self.user_id),
            Box::new(move |frame: &serde_json::Value| watch_sink(socket_push(frame))),
        );
        let user_id = Arc::clone(&self.user_id);
        let listener = move |message: &moqui_core::notify::TopicMessage| {
            let Some(me) = lock(&user_id).clone() else {
                return;
            };
            let routed = message
                .body
                .get(moqui_core::notify::ROUTE_USER_IDS)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|users| users.iter().any(|user| user.as_str() == Some(me.as_str())));
            if routed {
                sink(push_of(&message.body));
            }
        };
        match moqui_core::notify::subscribe(moqui_core::notify::NOTIFICATION_MESSAGE, Arc::new(listener)) {
            Ok(subscription) => Some(Box::new(InProcessPushes {
                _notifications: subscription,
                frames,
                watch,
            })),
            Err(err) => {
                tracing::warn!("TUI notifications not pushed: {err}");
                None
            }
        }
    }
}

/// The in-process link's subscription: the notifications, the rooms' frames when the host has the rooms, and Entity
/// Watch's.
struct InProcessPushes {
    _notifications: moqui_core::notify::Subscription,
    frames: LinkFrames,
    watch: LinkWatch,
}

impl Pushes for InProcessPushes {
    fn takes_frames(&self) -> bool {
        self.frames.takes_frames() || LinkWatch::TAKES
    }

    fn frame(&self, frame: serde_json::Value) -> bool {
        if LinkWatch::takes(&frame) {
            self.watch.send(&frame)
        } else {
            self.frames.send(frame)
        }
    }
}

/// A notification's topic, title and payload, from the body `/notws` sends and the topic carries.
pub(crate) fn push_of(body: &serde_json::Value) -> Push {
    Push {
        topic: json_field(body, "topic"),
        title: json_field(body, "title"),
        message: body.get("message").cloned().unwrap_or_default(),
        frame: false,
    }
}

/// A room's frame (`calc:<room>`), the whole frame as the push's message.
pub(crate) fn frame_push(frame: &serde_json::Value) -> Push {
    Push {
        topic: json_field(frame, "topic"),
        title: String::new(),
        message: frame.clone(),
        frame: true,
    }
}

/// What came on a notification socket: a room's frame (on a `calc:` topic, with no message of its own, which a
/// notification always has), a message of Entity Watch (`watch`), else a notification.
pub(crate) fn socket_push(body: &serde_json::Value) -> Push {
    if body.get("message").is_some() {
        push_of(body)
    } else if body.get("watch").is_some() || body.get("form").is_some() {
        Push {
            topic: WATCH_TOPIC.to_string(),
            ..frame_push(body)
        }
    } else if json_field(body, "topic").starts_with("calc:") {
        frame_push(body)
    } else {
        push_of(body)
    }
}

impl<T: Transport> ScreenLink for Link<T> {
    /// A screen, or a transition a link goes to (an anchor to `runJob`), whose redirect to its screen is followed as the
    /// browser follows it.
    fn level(&self, path: &str, parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        match self.navigation_reply(path, parameters, "")? {
            NavigationReply::Screen(model) => Ok(*model),
            NavigationReply::Attachment(_) => Err(LinkError::Remote("The server returned a file, not a screen".into())),
        }
    }

    fn navigation(&self, path: &str, parameters: &BTreeMap<String, String>) -> Reply {
        match self.navigation_reply(path, parameters, "") {
            Ok(NavigationReply::Screen(model)) => Reply::Level(Ok(*model)),
            Ok(NavigationReply::Attachment(body)) => Reply::Raw(Ok(body)),
            Err(err) => Reply::Level(Err(err)),
        }
    }

    /// A level above the leaf, naming the leaf `page` it is loaded for.
    fn parent(&self, path: &str, page: &str, parameters: &BTreeMap<String, String>) -> Reply {
        match self.navigation_reply(path, parameters, page) {
            Ok(NavigationReply::Screen(model)) => Reply::Level(Ok(*model)),
            Ok(NavigationReply::Attachment(_)) => Reply::Level(Err(LinkError::Remote(
                "The server returned a file, not a screen".into(),
            ))),
            Err(err) => Reply::Level(Err(err)),
        }
    }

    /// A transition that answers JSON, or text (a default value, a value url's label), as a JSON string.
    fn json(
        &self,
        url: &str,
        method: &str,
        parameters: &BTreeMap<String, String>,
    ) -> Result<serde_json::Value, LinkError> {
        let ask = self.ask(url, method, "GET", parameters, true);
        let result = self.send(ask).and_then(|output| {
            check_status(&output)?;
            let text = output.body_text();
            Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)))
        });
        if let Err(err) = &result {
            tracing::warn!("TUI request to {url} failed: {err}");
        }
        result
    }

    /// The body of a dynamic dialog or container: its url rendered in the `tui` mode. A transition answers with a
    /// redirect to its screen, which is followed.
    fn fragment(&self, url: &str, parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let mut path = self.absolute(url);
        let mut parameters = parameters.clone();
        let mut carried = Messages::default();
        for _ in 0..FRAGMENT_REDIRECTS {
            let (bare, query) = split_query(&path);
            let mut asked = query.map(query_parameters).unwrap_or_default();
            asked.extend(parameters.clone());
            let output = self.render_tui(bare.to_string(), &asked, false)?;
            let Some(redirect) = redirect_of(&output)? else {
                let mut model = model_from(&output)?;
                carry(&mut carried, std::mem::take(&mut model.messages));
                model.messages = carried;
                return Ok(model);
            };
            (path, parameters) = (redirect.path, redirect.parameters);
            carry(&mut carried, redirect.messages);
        }
        Err(LinkError::Remote(format!("{url} redirected too many times")))
    }

    /// A file: an export, as the server renders it, with its type and name.
    fn raw(&self, url: &str, parameters: &BTreeMap<String, String>) -> Result<RawBody, LinkError> {
        let output = self.send(self.ask(url, "", "GET", parameters, false))?;
        check_status(&output)?;
        Ok(raw_body(output))
    }

    fn transition(
        &self,
        url: &str,
        method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        let output = self.send(self.ask(url, method, "POST", fields, true))?;
        transition_outcome(&self.absolute(url), fields, &output)
    }

    /// A transition that writes its own attachment (`DocumentExport.json`) answers with the file.
    fn transition_reply(&self, url: &str, method: &str, fields: &BTreeMap<String, String>) -> Reply {
        let output = match self.send(self.ask(url, method, "POST", fields, true)) {
            Ok(output) => output,
            Err(err) => return Reply::Transition(Err(err)),
        };
        if !(300..400).contains(&output.status) && is_attachment(&output) {
            return Reply::Raw(check_status(&output).map(|()| raw_body(output)));
        }
        Reply::Transition(transition_outcome(&self.absolute(url), fields, &output))
    }

    fn options(&self, url: &str, parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        // `_valueField` and `_labelField` are the dynamic-options value-field and label-field of the drop-down
        // (ScreenTui.js), read here and not sent.
        let mut parameters = parameters.clone();
        let value_field = parameters.remove("_valueField").unwrap_or_default();
        let label_field = parameters.remove("_labelField").unwrap_or_default();
        let result = self
            .transport
            .send(self.ask(url, "", "GET", &parameters, true))
            .and_then(|output| choices_from(&output, &value_field, &label_field));
        if let Err(err) = &result {
            tracing::warn!("TUI options from {url} failed: {err}");
        }
        result
    }

    fn shell(&self, path: &str) -> Result<ShellInfo, LinkError> {
        let mut shell = ShellInfo {
            user: self.transport.user().unwrap_or_default(),
            ..ShellInfo::default()
        };
        // The drawer of the current app; a screen without one has none, which is not an error.
        match self.menu(path) {
            Ok(menu) => shell.menu = app_menu(menu, path),
            Err(LinkError::Auth(text)) => return Err(LinkError::Auth(text)),
            Err(err) => tracing::warn!("TUI menu for {path} failed: {err}"),
        }
        let mut asked = lock(&self.page_parameters).clone();
        let mut output = self.send(Ask::get("/shellData".to_string()))?;
        let mut data = serde_json::from_str::<serde_json::Value>(&output.body_text());
        let follows = data.as_ref().is_ok_and(follows_page);
        let now = lock(&self.page_parameters).clone();
        if follows && now != asked {
            // the screen's answer came meanwhile, and says what it is opened for
            output = self.send(Ask::get("/shellData".to_string()))?;
            data = serde_json::from_str(&output.body_text());
            asked = now;
        }
        *lock(&self.shell_page) = follows.then_some(asked);
        match data {
            Ok(data) => {
                tui_values(&data, &mut shell);
                let suite = suite_at(&data, path, &lock(&self.suite));
                shell_values(&data, &suite, &mut shell);
                *lock(&self.suite) = suite;
            }
            Err(err) => tracing::warn!("TUI shell data was not JSON: {err}"),
        }
        Ok(shell)
    }

    fn login(&self, username: &str, password: &str, code: &str) -> Result<(), LinkError> {
        // what a screen was opened for, and its suite, are of the user who had it open
        lock(&self.page_parameters).clear();
        *lock(&self.shell_page) = None;
        lock(&self.suite).clear();
        self.transport.login(username, password, code)
    }

    fn send_code(&self, username: &str, password: &str, factor: &str) -> Result<String, LinkError> {
        self.transport.send_code(username, password, factor)
    }

    fn initial_admin(&self) -> Result<Option<AdminSetup>, LinkError> {
        self.transport.initial_admin()
    }

    fn create_initial_admin(&self, account: &AdminAccount) -> Result<(), LinkError> {
        self.transport.create_initial_admin(account)
    }

    fn subscribe(&self, sink: PushSink) -> Option<Subscription> {
        self.transport.subscribe(sink)
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        let _tab = OfTab::set(tab);
        if tab.check && tab.live {
            let answer = self.look_at(call).and_then(|output| match output {
                Some(output) => model_from(&output),
                None => Ok(ScreenModel {
                    watched: Some(Box::new(Watched {
                        mark: Mark::Refused,
                        look: None,
                    })),
                    ..ScreenModel::default()
                }),
            });
            Reply::Fragment(answer)
        } else if tab.check {
            Reply::Looked(self.look(call))
        } else {
            self.call(call)
        }
    }
}

/// What a posted form's answer says: its JSON outcome; else (an error page, or a form whose transition is the screen
/// itself, which answers the screen) the screen again with the posted fields as its parameters.
fn transition_outcome(
    absolute: &str,
    fields: &BTreeMap<String, String>,
    output: &RenderOutput,
) -> Result<TransitionOutcome, LinkError> {
    let text = output.body_text();
    let trimmed = text.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return outcome_from(output);
    }
    check_status(output)?;
    // An answer with nothing (a `type="none"` response of actions that said nothing), or a plain text one (a click-to-edit
    // text's transition sends the new text), did its work and has no screen: the current one loads again.
    let is_empty = (200..300).contains(&output.status) && trimmed.is_empty();
    if is_empty
        || output
            .header("Content-Type")
            .is_some_and(|kind| kind.trim_start().starts_with("text/plain"))
    {
        return Ok(TransitionOutcome {
            screen_url: String::new(),
            messages: Messages::default(),
            parameters: BTreeMap::new(),
        });
    }
    Ok(screen_repost(absolute, fields))
}

/// Whether the answer's `Content-Disposition` is `attachment`: a download, not a screen.
fn is_attachment(output: &RenderOutput) -> bool {
    output
        .header("Content-Disposition")
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
}

fn raw_body(output: RenderOutput) -> RawBody {
    let disposition = output.header("Content-Disposition").unwrap_or("");
    let file_name = disposition
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("filename="))
        .map(|name| name.trim_matches('"').to_string())
        .next()
        .unwrap_or_default();
    RawBody {
        content_type: output.header("Content-Type").unwrap_or("").to_string(),
        file_name,
        bytes: output.body,
    }
}

/// A page path as `X-Moqui-Page-Path` carries it: each byte but an unreserved one and `/` percent-encoded, which the
/// server decodes (`web::percent_decode`), so a header holds visible ASCII alone.
pub(crate) fn page_path_header(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// A failed request as the client shows it: the message without a script's stack and source lines
/// ([`client_text`]), as a web answer has it. Those go to the log.
fn link_error(err: Error) -> LinkError {
    if err.kind() == ErrorKind::AuthenticationRequired {
        return LinkError::Auth("Authentication required".into());
    }
    let shown = client_text(err.message());
    if shown != err.message() {
        tracing::warn!("Terminal request failed: {}", err.diagnostic());
    }
    let gone = err.kind() == ErrorKind::NotFound;
    if (gone || err.kind() == ErrorKind::Unauthorized) && tab_ask().is_some_and(|tab| tab.check) {
        return LinkError::Refused { text: shown, gone };
    }
    LinkError::Remote(shown)
}

/// What the terminal says of a screen that the user does not have, whichever it is.
const NOT_YOUR_PAGE: &str = "You do not have this page";

/// The refusal of a screen in plain words; the user, the artifact and the action go to the log.
fn page_refusal(err: Error) -> Error {
    if err.kind() != ErrorKind::Unauthorized || err.denied().is_none() {
        return err;
    }
    tracing::warn!("Terminal page refused: {}", err.message());
    Error::of_kind(ErrorKind::Unauthorized, NOT_YOUR_PAGE)
}

fn value_map(fields: &BTreeMap<String, String>) -> BTreeMap<String, Value> {
    fields
        .iter()
        .map(|(name, value)| (name.clone(), Value::string(value)))
        .collect()
}

/// A 401 is a login; another status of 400 or more is an error with the start of the body.
fn check_status(output: &RenderOutput) -> Result<(), LinkError> {
    if output.status == 401 {
        return Err(LinkError::Auth("Authentication required".into()));
    }
    if output.status >= 400 {
        return Err(LinkError::Remote(format!(
            "HTTP {}: {}",
            output.status,
            snippet(&output.body_text())
        )));
    }
    Ok(())
}

/// A redirect's path as the terminal opens it: the browser shell's address of a screen (`/qapps/...`, which a record
/// link's resolver answers) is the screen itself under `/apps`, as it is for the terminal's links.
fn redirect_path(location: &str) -> String {
    moqui_tui::terminal_url(&local_path(location))
}

/// Where a level's request went on to: a transition's redirect, as a 3xx or as the JSON a `tui` request gets, with the
/// messages the transition left (`runJob`'s, a save's), which only the JSON form carries.
struct Redirect {
    path: String,
    parameters: BTreeMap<String, String>,
    messages: Messages,
}

fn redirect_of(output: &RenderOutput) -> Result<Option<Redirect>, LinkError> {
    if (300..400).contains(&output.status) {
        let Some(location) = output.header("Location").map(redirect_path) else {
            return Err(LinkError::Remote(format!("HTTP {} with no Location", output.status)));
        };
        let (bare, query) = split_query(&location);
        return Ok(Some(Redirect {
            path: bare.to_string(),
            parameters: query.map(query_parameters).unwrap_or_default(),
            messages: Messages::default(),
        }));
    }
    let text = output.body_text();
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(None);
    };
    // A screen document has its envelope; a redirect has a screenUrl or redirectUrl and none.
    if map.contains_key("v") || !(map.contains_key("screenUrl") || map.contains_key("redirectUrl")) {
        return Ok(None);
    }
    let outcome = outcome_from(output)?;
    if outcome.screen_url.is_empty() {
        let mut errors = outcome.messages.errors;
        errors.extend(
            outcome
                .messages
                .validation_errors
                .into_iter()
                .map(|error| error.message),
        );
        return Err(LinkError::Remote(errors.join("; ")));
    }
    let location = redirect_path(&outcome.screen_url);
    let (bare, query) = split_query(&location);
    let mut parameters = outcome.parameters;
    parameters.extend(query.map(query_parameters).unwrap_or_default());
    Ok(Some(Redirect {
        path: bare.to_string(),
        parameters,
        messages: outcome.messages,
    }))
}

/// Add `more` after the messages already carried.
fn carry(carried: &mut Messages, more: Messages) {
    carried.info.extend(more.info);
    carried.errors.extend(more.errors);
    carried.validation_errors.extend(more.validation_errors);
}

fn model_from(output: &RenderOutput) -> Result<ScreenModel, LinkError> {
    if output.status == 403 {
        tracing::warn!("Terminal page refused: {}", snippet(&output.body_text()));
        return Err(LinkError::Remote(NOT_YOUR_PAGE.into()));
    }
    let text = output.body_text();
    if output.status >= 400 && output.status != 401 {
        // what the JSON answer says, in words. Assist reads the text of `check_status`, which keeps the answer as it came
        let said = serde_json::from_str(&text).map(|value| outcome_of(&value).messages.errors.join("; "));
        if let Some(said) = said.ok().filter(|said| !said.trim().is_empty()) {
            tracing::warn!("Terminal page failed: HTTP {}: {}", output.status, snippet(&text));
            return Err(LinkError::Remote(said));
        }
    }
    check_status(output)?;
    let mut model =
        ScreenModel::from_json(&text).map_err(|err| LinkError::Remote(format!("{err}: {}", snippet(&text))))?;
    if tab_ask().is_some() {
        model.watched = Some(Box::new(watched_of(output, &text)));
    }
    Ok(model)
}

/// What the server says of an answer whose text is `text`, and what it shows when it can be asked again.
fn watched_of(output: &RenderOutput, text: &str) -> Watched {
    let mark = Mark::of(output.header(moqui_core::watch::WATCHED_HEADER));
    Watched {
        mark,
        look: (mark == Mark::Watched).then(|| Look::of(text)).flatten(),
    }
}

/// A screen rendered in place of a transition: show that screen with the posted fields.
fn screen_repost(url: &str, fields: &BTreeMap<String, String>) -> TransitionOutcome {
    let (path, query) = split_query(url);
    let mut parameters = query.map(query_parameters).unwrap_or_default();
    for (name, value) in fields {
        parameters.insert(name.clone(), value.clone());
    }
    let screen_url = match form_query(&parameters) {
        query if query.is_empty() => path.to_string(),
        query => format!("{path}?{query}"),
    };
    TransitionOutcome {
        screen_url,
        messages: Messages::default(),
        parameters,
    }
}

fn form_query(fields: &BTreeMap<String, String>) -> String {
    fields
        .iter()
        .map(|(name, value)| format!("{}={}", encode_query(name), encode_query(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn encode_query(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(char::from(byte)),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A transition's JSON answer: `send_json_redirect`'s `screenUrl`, `messageInfos` and `validationErrors`, or
/// `sendJsonResponse`'s `messages` and `errors`. A status of 400 or more is never a navigation: its errors stay on the
/// screen with the edits.
fn outcome_from(output: &RenderOutput) -> Result<TransitionOutcome, LinkError> {
    if output.status == 401 {
        return Err(LinkError::Auth("Authentication required".into()));
    }
    let text = output.body_text();
    let value = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(value) => value,
        Err(_) if output.status >= 400 => {
            return Err(LinkError::Remote(format!("HTTP {}: {}", output.status, snippet(&text))));
        }
        Err(err) => return Err(LinkError::Remote(format!("transition JSON: {err}"))),
    };
    let mut outcome = outcome_of(&value);
    if output.status >= 400 {
        outcome.screen_url.clear();
        if outcome.messages.errors.is_empty() && outcome.messages.validation_errors.is_empty() {
            outcome
                .messages
                .errors
                .push(format!("HTTP {}: {}", output.status, snippet(&text)));
        }
    }
    Ok(outcome)
}

/// The messages of a transition's answer, each once: `send_json_redirect` writes them with their types in `messageInfos`
/// and `send_json_response` adds them joined as `messages`, so `messages` counts only when there is no `messageInfos`
/// (BOSS ACC-UI-028). The errors are not in `messageInfos` and come from `errors`.
fn outcome_of(value: &serde_json::Value) -> TransitionOutcome {
    let mut messages = Messages::default();
    let mut typed = false;
    if let Some(list) = value.get("messageInfos").and_then(serde_json::Value::as_array) {
        for item in list {
            let text = json_field(item, "message");
            if text.is_empty() {
                continue;
            }
            typed = true;
            if is_error_type(&json_field(item, "type")) {
                messages.errors.push(text);
            } else {
                messages.info.push(text);
            }
        }
    }
    for (key, errors) in [("messages", false), ("errors", true)] {
        if typed && !errors {
            continue;
        }
        match value.get(key) {
            Some(serde_json::Value::String(text)) if !text.is_empty() => {
                if errors {
                    &mut messages.errors
                } else {
                    &mut messages.info
                }
                .push(text.clone());
            }
            Some(serde_json::Value::Array(items)) => {
                for text in items.iter().filter_map(json_text).filter(|text| !text.is_empty()) {
                    if errors {
                        &mut messages.errors
                    } else {
                        &mut messages.info
                    }
                    .push(text);
                }
            }
            _ => {}
        }
    }
    messages.validation_errors = validation_of(value.get("validationErrors"));
    messages.field_refusals = validation_of(value.get("fieldRefusals"));
    TransitionOutcome {
        screen_url: screen_url_of(value),
        messages,
        parameters: string_map(value.get("screenParameters")),
    }
}

fn is_error_type(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("danger") || kind.to_ascii_lowercase().contains("error")
}

fn screen_url_of(value: &serde_json::Value) -> String {
    let screen = json_field(value, "screenUrl");
    if screen.is_empty() {
        json_field(value, "redirectUrl")
    } else {
        screen
    }
}

fn validation_of(value: Option<&serde_json::Value>) -> Vec<ValidationError> {
    let Some(list) = value.and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .map(|item| ValidationError {
            form: json_field(item, "form"),
            field: json_field(item, "field"),
            message: json_field(item, "message"),
        })
        .collect()
}

fn choices_from(output: &RenderOutput, value_field: &str, label_field: &str) -> Result<Vec<Choice>, LinkError> {
    check_status(output)?;
    let text = output.body_text();
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| LinkError::Remote(format!("options JSON: {err}: {}", snippet(&text))))?;
    let list =
        option_list(&value).ok_or_else(|| LinkError::Remote(format!("options were not a list: {}", snippet(&text))))?;
    Ok(list
        .iter()
        .map(|item| choice_of(item, value_field, label_field))
        .collect())
}

fn option_list(value: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
    if let Some(list) = value.as_array() {
        return Some(list);
    }
    value
        .get("options")
        .and_then(serde_json::Value::as_array)
        .or_else(|| value.get("resultList").and_then(serde_json::Value::as_array))
}

/// A choice from an option: a text is both, else the entry's `value-field` and `label-field` of the drop-down when it has
/// them, else the usual names.
fn choice_of(value: &serde_json::Value, value_field: &str, label_field: &str) -> Choice {
    if let Some(text) = value.as_str() {
        return Choice {
            value: text.to_string(),
            label: text.to_string(),
        };
    }
    let mut picked = if value_field.is_empty() {
        String::new()
    } else {
        first_text(value, &[value_field])
    };
    if picked.is_empty() {
        picked = first_text(value, &["value", "geoId", "key", "id"]);
    }
    let mut label = if label_field.is_empty() {
        String::new()
    } else {
        first_text(value, &[label_field])
    };
    if label.is_empty() {
        label = first_text(value, &["label", "text", "geoName", "description"]);
    }
    if label.is_empty() {
        label.clone_from(&picked);
    }
    Choice { value: picked, label }
}

fn menu_from(output: &RenderOutput) -> Result<Vec<MenuItem>, LinkError> {
    check_status(output)?;
    let text = output.body_text();
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| LinkError::Remote(format!("menu JSON: {err}")))?;
    let Some(list) = value.as_array() else {
        return Err(LinkError::Remote("menu was not a list".into()));
    };
    Ok(list.iter().filter_map(menu_item).collect())
}

/// The drawer shows the app the screen is in: the menu level of the app root and its screens.
fn app_menu(menu: Vec<MenuItem>, path: &str) -> Vec<MenuItem> {
    let names: Vec<&str> = path
        .split('?')
        .next()
        .unwrap_or(path)
        .split('/')
        .filter(|n| !n.is_empty())
        .collect();
    let [first, second, ..] = names.as_slice() else {
        return menu;
    };
    let app = format!("/{first}/{second}");
    let found: Vec<MenuItem> = menu
        .iter()
        .filter(|item| item.url.split('?').next() == Some(app.as_str()))
        .cloned()
        .collect();
    if found.is_empty() {
        menu
    } else {
        found
    }
}

fn menu_item(value: &serde_json::Value) -> Option<MenuItem> {
    let title = json_field(value, "title");
    let url = menu_path(value);
    if title.is_empty() && url.is_empty() {
        return None;
    }
    let children = value
        .get("subscreens")
        .and_then(serde_json::Value::as_array)
        .map(|list| list.iter().filter_map(menu_child).collect())
        .unwrap_or_default();
    Some(MenuItem {
        title,
        url,
        children,
        disabled: disable_link(value),
        group: json_field(value, "group"),
    })
}

/// One child level. A grandchild menu is not walked.
fn menu_child(value: &serde_json::Value) -> Option<MenuItem> {
    let title = json_field(value, "title");
    let url = menu_path(value);
    if title.is_empty() && url.is_empty() {
        None
    } else {
        Some(MenuItem {
            title,
            url,
            children: Vec::new(),
            disabled: disable_link(value),
            group: json_field(value, "group"),
        })
    }
}

/// The menu data's `disableLink`: the item is shown, dimmed, and is not a link.
fn disable_link(value: &serde_json::Value) -> bool {
    value.get("disableLink").and_then(serde_json::Value::as_bool) == Some(true)
}

fn menu_path(value: &serde_json::Value) -> String {
    let with_params = json_field(value, "pathWithParams");
    if with_params.is_empty() {
        json_field(value, "path")
    } else {
        with_params
    }
}

fn menu_url(path: &str) -> String {
    let path = path.split('?').next().unwrap_or(path);
    if path.is_empty() || path == "/" {
        "/menuData".to_string()
    } else if let Some(rest) = path.strip_prefix('/') {
        format!("/menuData/{rest}")
    } else {
        format!("/menuData/{path}")
    }
}

/// The `tui` values of the shell data: breakpoints, colors and keys (section 2.6).
fn tui_values(data: &serde_json::Value, shell: &mut ShellInfo) {
    let Some(tui) = data.get("tui") else {
        return;
    };
    if let Some(map) = tui.get("breakpoints").and_then(serde_json::Value::as_object) {
        for (name, value) in map {
            if let Some(columns) = value.as_u64().and_then(|n| u16::try_from(n).ok()) {
                shell.breakpoints.insert(name.clone(), columns);
            }
        }
    }
    shell.colors = string_map(tui.get("colors"));
    shell.keys = string_map(tui.get("keys"));
}

/// Whether an app of the shell data offers what follows the page parameters.
fn follows_page(data: &serde_json::Value) -> bool {
    let apps = data.get("apps").and_then(serde_json::Value::as_array);
    apps.is_some_and(|apps| apps.iter().any(|app| app["followsPage"] == true))
}

/// The suite of the screen at `path`, as the browser settles it: its app's; for an app of every suite the one `kept`, where
/// the user came from, else the user's only one. Empty where no app says one.
fn suite_at(data: &serde_json::Value, path: &str, kept: &str) -> String {
    let apps = data.get("apps").and_then(serde_json::Value::as_array);
    let apps = apps.map(Vec::as_slice).unwrap_or_default();
    let name = path
        .strip_prefix("/apps/")
        .or_else(|| path.strip_prefix("/qapps/"))
        .and_then(|rest| rest.split(['/', '?']).next())
        .unwrap_or_default();
    let current = apps.iter().find(|app| json_field(app, "name") == name);
    let own = current.map(|app| json_field(app, "suite")).unwrap_or_default();
    if !own.is_empty() {
        return own;
    }
    let mut suites: Vec<String> = apps.iter().map(|app| json_field(app, "suite")).collect();
    suites.retain(|suite| !suite.is_empty());
    suites.sort();
    suites.dedup();
    match suites.as_slice() {
        _ if suites.iter().any(|suite| suite == kept) => kept.to_string(),
        [only] => only.clone(),
        _ => String::new(),
    }
}

/// The apps, their quick create items and palette actions, the tray's screens and the counts of the shell data, for a screen of
/// `suite` (empty for none): without the apps of another, and with the suite's own tray and counts where it has them.
fn shell_values(data: &serde_json::Value, suite: &str, shell: &mut ShellInfo) {
    let list =
        |value: Option<&serde_json::Value>| value.and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
    let own = data.get("suites").and_then(|suites| suites.get(suite));
    if own.is_some() {
        shell.suite = suite.to_string();
    }
    for app in list(data.get("apps")) {
        let of = json_field(&app, "suite");
        if !suite.is_empty() && !of.is_empty() && of != suite {
            shell.other_apps.push(json_field(&app, "name"));
            continue;
        }
        let title = json_field(&app, "title");
        let path = json_field(&app, "path");
        // the app's name, as the browser matches it to the current app; else the last name of its path (`/qapps/<name>`)
        let name = Some(json_field(&app, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or("").to_string());
        if !path.is_empty() {
            shell.apps.push(MenuItem {
                title: if title.is_empty() {
                    json_field(&app, "name")
                } else {
                    title.clone()
                },
                url: path,
                ..MenuItem::default()
            });
        }
        let providers = app.get("providers");
        // the go-to chords of the app's keymaps (`g o`); its other keys are the browser's alone
        for keymap in list(providers.and_then(|providers| providers.get("keymaps"))) {
            let scope = json_field(&keymap, "scope");
            for key in list(keymap.get("keys")) {
                let Some(chord) = ShellKey::chord_key(&json_field(&key, "keys")) else {
                    continue;
                };
                let url = json_field(&key, "url");
                let action = json_field(&key, "action");
                if url.is_empty() && action.is_empty() {
                    continue;
                }
                shell.keymap.push(ShellKey {
                    key: chord,
                    label: json_field(&key, "label"),
                    url,
                    action,
                    app: name.clone(),
                    scope: scope.clone(),
                });
            }
        }
        for (key, out) in [
            ("quickCreate", &mut shell.quick_create),
            ("paletteActions", &mut shell.actions),
        ] {
            for item in list(providers.and_then(|providers| providers.get(key))) {
                let url = json_field(&item, "url");
                if url.is_empty() {
                    continue;
                }
                // a kind that needs a record is offered while the screen shown has one (its context), which it is sent
                let requires_record = key == "quickCreate"
                    && item.get("requiresRecord").and_then(serde_json::Value::as_bool) == Some(true);
                out.push(ShellAction {
                    label: json_field(&item, "label"),
                    url,
                    app: title.clone(),
                    requires_record,
                });
            }
        }
    }
    if let Some(values) = own.unwrap_or(data).get("shell") {
        for (key, label) in [
            ("trayToday", "Today"),
            ("trayChat", "Chat"),
            ("trayNotifications", "Notifications"),
            ("trayDialer", "Dialer"),
        ] {
            let url = json_field(values, key);
            if !url.is_empty() {
                shell.tray.push((label.to_string(), url));
            }
        }
    }
    if let Some(counts) = own.unwrap_or(data).get("counts").filter(|counts| !counts.is_null()) {
        shell.counts = counts_of(counts);
    }
    shell.drawer_open = data
        .get("tui")
        .and_then(|tui| tui.get("drawerOpen"))
        .and_then(serde_json::Value::as_bool);
    shell.mouse = data
        .get("tui")
        .and_then(|tui| tui.get("mouse"))
        .and_then(serde_json::Value::as_bool);
    shell.key_scheme = data
        .get("tui")
        .and_then(|tui| tui.get("keyScheme"))
        .and_then(serde_json::Value::as_str)
        .and_then(moqui_tui::KeyScheme::parse);
    shell.entity_watch = data
        .get("tui")
        .and_then(|tui| tui.get("entityWatch"))
        .and_then(serde_json::Value::as_bool);
    let text = |name: &str| data.get("tui")?.get(name)?.as_str().filter(|text| !text.is_empty());
    let (thousands, decimal) = moqui_lib::format::separators(text("locale").unwrap_or("en_US"));
    shell.locale = moqui_tui::Locale {
        decimal: decimal.to_string(),
        thousands: thousands.to_string(),
        zone: text("timeZone").and_then(|name| jiff::tz::TimeZone::get(name).ok()),
    };
}

/// The path and query of a redirect's location: a full url keeps what follows its host.
fn local_path(location: &str) -> String {
    match location.split_once("://") {
        Some((_, rest)) => rest
            .split_once('/')
            .map_or_else(|| "/".to_string(), |(_, path)| format!("/{path}")),
        None => location.to_string(),
    }
}

fn json_field(value: &serde_json::Value, name: &str) -> String {
    value.get(name).and_then(json_text).unwrap_or_default()
}

fn first_text(value: &serde_json::Value, names: &[&str]) -> String {
    for name in names {
        if let Some(text) = value.get(*name).and_then(json_text) {
            if !text.is_empty() {
                return text;
            }
        }
    }
    String::new()
}

fn json_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        serde_json::Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn string_map(value: Option<&serde_json::Value>) -> BTreeMap<String, String> {
    let Some(object) = value.and_then(serde_json::Value::as_object) else {
        return BTreeMap::new();
    };
    object
        .iter()
        .filter_map(|(name, item)| json_text(item).map(|text| (name.clone(), text)))
        .collect()
}

fn snippet(text: &str) -> String {
    text.chars().take(400).collect::<String>().replace('\n', " ")
}

/// Resolve `url` against the directory of `base`. An absolute url keeps its own path. `..` applies after the last
/// segment of `base` is dropped, so `/apps/gallery/List` plus `../Detail` is `/apps/Detail`.
pub fn resolve_url(base: &str, url: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    let (path, query) = split_query(url);
    let mut segments = if path.starts_with('/') {
        Vec::new()
    } else {
        let (base_path, _) = split_query(base);
        let mut segments = split_segments(base_path);
        segments.pop();
        segments
    };
    segments.extend(split_segments(path));
    let mut stack = Vec::new();
    for segment in segments {
        match segment {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    let mut out = format!("/{}", stack.join("/"));
    if stack.is_empty() {
        out = "/".to_string();
    }
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    out
}

fn split_query(url: &str) -> (&str, Option<&str>) {
    match url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (url, None),
    }
}

fn split_segments(path: &str) -> Vec<&str> {
    path.split('/').filter(|segment| !segment.is_empty()).collect()
}

/// The CalcGrid rooms' frames for the in-process link: the host's rooms where it serves them (`axum`), else none, and
/// the link's sheets poll.
#[cfg(feature = "axum")]
use crate::notws::calc::LinkFrames;
#[cfg(feature = "axum")]
use crate::notws::link::LinkWatch;

/// Entity Watch for the in-process link: none in a host that serves no sockets, whose news nobody sends.
#[cfg(not(feature = "axum"))]
struct LinkWatch;

#[cfg(not(feature = "axum"))]
impl LinkWatch {
    const TAKES: bool = false;

    fn start(
        _factory: Weak<ExecutionContextFactory>,
        _link: Arc<str>,
        _user: Arc<Mutex<Option<String>>>,
        _deliver: Box<dyn Fn(&serde_json::Value) + Send + Sync>,
    ) -> Self {
        Self
    }

    fn takes(_frame: &serde_json::Value) -> bool {
        false
    }

    fn send(&self, _frame: &serde_json::Value) -> bool {
        false
    }
}

#[cfg(not(feature = "axum"))]
struct LinkFrames;

#[cfg(not(feature = "axum"))]
impl LinkFrames {
    fn start(
        _factory: Weak<ExecutionContextFactory>,
        _user: Arc<Mutex<Option<String>>>,
        _deliver: Box<dyn Fn(&serde_json::Value) + Send + Sync>,
    ) -> Self {
        Self
    }

    fn takes_frames(&self) -> bool {
        false
    }

    fn send(&self, _frame: serde_json::Value) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "tui_tests.rs"]
mod tests;
