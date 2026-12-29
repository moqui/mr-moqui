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

//! `org.moqui.sso.RecentAuthServices`: the recent sign-in check of sensitive actions and the re-authentication that
//! satisfies it. No Java counterpart.
//!
//! - `check#RecentAuth`: whether the session's user signed in within `maxAgeSeconds` (5 minutes by default), as
//!   [`crate::user::recent_auth`] records it (a password login, the code of a second factor, an SSO login, a
//!   re-authentication; never a key, an app password or an internal login), and how the user confirms who they are
//!   again: their password (and the second factor when the account has one), or a fresh SSO sign-in for an account
//!   without a password.
//! - `reauthenticate#User`: the password, then the code, of the signed-in user ([`crate::user::reauthenticate`]).
//! - `send#ReauthCode`: a code to an email or SMS factor, once the password was checked.
//!
//! - `require#RecentAuth`: the same rule as a refusal, for the services that make or end a credential or a sign-in
//!   factor of the caller's own account, and for an administrator's action on another account (its password, codes,
//!   factors, email or provider link, its credentials revoked, Login as) ([`require_recent_auth`]), for the import and the
//!   export of a data snapshot and a database backup, which are also asked of whoever starts their job
//!   ([`check_job_start`]) or writes the job ([`assert_job_change`]), and for a data export, a component deploy, a conf edit
//!   and a grant of access ([`assert_recent_auth`]).
//! - The SQL Runner and the command line ask when they are opened, not at each run ([`require_opened_tool`]).
//!
//! The ChatKeys services refuse a cross-signing reset, a new or deleted key backup and a device revoke without it
//! (`reauthRequired`); the browser's piece is `js/WebrootReAuth.js` over the `/ReAuth` transitions, and a form refused for
//! it ([`REAUTH_HEADER`]) asks there and sends again.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use super::util::{field_text, param_text};
use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, EntityValue};
use crate::user::CodeLogin;

/// The age a recent sign-in may have, unless the caller names another.
const DEFAULT_MAX_AGE_SECONDS: i64 = 300;
/// The session attribute an SSO login keeps its flow in (`service/sso.rs`).
const SSO_FLOW_ID: &str = "moquiAuthFlowId";
/// The response header of a refusal for want of a recent sign-in ([`require_recent_auth`]): a browser form that gets it
/// asks the user to confirm who they are (`moqui.reauth`) and sends again (`js/WebrootVue.qvt.js` m-form).
pub(crate) const REAUTH_HEADER: &str = "X-Moqui-Reauth";
/// The error of that refusal, as the ChatKeys services word it.
const REAUTH_TEXT: &str = "Confirm it is you: sign in again to do this";

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, check_recent_auth)?;
    rust_service!(map, reauthenticate_user)?;
    rust_service!(map, send_reauth_code)?;
    rust_service!(map, send_reauth_email_code)?;
    rust_service!(map, require_recent_auth_service)?;
    Ok(())
}

/// The rule of an action that makes or ends a credential or a sign-in factor of the caller's own account (SEC-ADM-03,
/// SEC-ADM-07): the session's user signed in, or confirmed who they are, in the last five minutes
/// ([`crate::user::recent_auth`]: a password, a second factor's code, an SSO sign-in, `reauthenticate#User`; never a key, an
/// app password or an internal login), so a stolen session or key cannot make itself lasting credentials or take the
/// account's factors. A caller that disabled authorization (the schedule, a setup service) answers for the action and passes,
/// as does a job run whose starter was asked ([`check_job_start`]).
/// False when refused: the error asking the user to confirm who they are is added and the response carries
/// [`REAUTH_HEADER`].
#[must_use = "false is a refusal"]
pub fn require_recent_auth() -> bool {
    let confirmed = recently_confirmed(authz_off());
    if !confirmed {
        add_error(localized(REAUTH_TEXT));
    }
    confirmed
}

/// [`require_recent_auth`] for a rule of an entity's write, which stops the write (`Security.eecas.xml`). What is
/// [`Answered`] for passes.
///
/// # Errors
///
/// Returns the refusal, with [`REAUTH_HEADER`] set on the response.
pub(crate) fn assert_recent_auth() -> Result<(), LibError> {
    if recently_confirmed(authz_off() || ANSWERED.with(std::cell::Cell::get)) {
        return Ok(());
    }
    Err(refusal())
}

/// The same rule for work that disabled authorization for itself, of a person it knows to ask ([`asks_a_person`], asked
/// before that).
///
/// # Errors
///
/// Returns the refusal, with [`REAUTH_HEADER`] set on the response.
pub fn assert_person_confirmed() -> Result<(), LibError> {
    if recently_confirmed(false) {
        return Ok(());
    }
    Err(refusal())
}

fn refusal() -> LibError {
    crate::context::Error::of_kind(crate::context::ErrorKind::BadRequest, localized(REAUTH_TEXT)).into()
}

/// A tool a person opens and then works in: the recent sign-in is asked for when it is opened, not at each run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenedTool {
    /// The SQL Runner, and whatever else runs a person's SQL (`moqui_tools::sql_service::may_run_sql`).
    SqlRunner,
    /// What runs code on the server: the command line, whose `js` does (Moqui Java's Groovy shell), a program of the
    /// server's machine in the Terminal (a host session, a thread terminal), and code a mapping holds.
    Shell,
}

impl OpenedTool {
    fn stamp(self) -> &'static str {
        match self {
            Self::SqlRunner => crate::user::OPENED_SQL,
            Self::Shell => crate::user::OPENED_SHELL,
        }
    }

    /// Whether the session's user opened it after a recent sign-in and has used it in the last hour, which this use
    /// makes longer. Never by a login that is no person's sign-in: the session holds it as it holds the sign-in's time.
    #[must_use]
    pub fn is_open(self) -> bool {
        crate::user::tool_opened(self.stamp())
    }

    /// Whether a run would ask nothing now: it is open, or the sign-in is recent. For a page that shows a form for the sign-in;
    /// it opens nothing.
    #[must_use]
    pub fn needs_no_sign_in(self) -> bool {
        self.is_answered() || is_confirmed()
    }

    /// Whether a run asks nobody: the caller answers for it, the person has the tool open, or its SQL is [`SavedSql`].
    fn is_answered(self) -> bool {
        authz_off() || (self == Self::SqlRunner && SAVED_SQL.with(std::cell::Cell::get)) || self.is_open()
    }

    /// The caller asked for the recent sign-in: the tool is open for the session's user.
    pub fn open(self) {
        crate::user::note_tool_opened(self.stamp());
    }
}

/// The rule of a run in a tool, from its page or by any other call: the session opened it ([`OpenedTool::is_open`]), or
/// its sign-in is recent, which opens it. A caller that disabled authorization passes, as at [`require_recent_auth`], and
/// a refusal is that one's.
#[must_use = "false is a refusal"]
pub fn require_opened_tool(tool: OpenedTool) -> bool {
    let opened = assert_opened_tool(tool).is_ok();
    if !opened {
        add_error(localized(REAUTH_TEXT));
    }
    opened
}

/// [`require_opened_tool`] with its refusal returned, for work that ends there.
///
/// # Errors
///
/// Returns the refusal, with [`REAUTH_HEADER`] set on the response.
pub fn assert_opened_tool(tool: OpenedTool) -> Result<(), LibError> {
    if tool.is_answered() {
        return Ok(());
    }
    assert_person_confirmed()?;
    tool.open();
    Ok(())
}

/// Whether the caller is one these rules ask, for a service that turns authorization on or off for its own run before it
/// knows what it is asked for.
#[must_use]
pub fn asks_a_person() -> bool {
    !authz_off()
}

/// Whether the caller disabled authorization. A command over a mesh (plans/archive/Chat-Mesh.md §4.6) answers for nothing
/// by doing so: its script could.
fn authz_off() -> bool {
    ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false)
        && super::mesh_admin::mesh_origin().is_none()
}

/// The rule of [`require_recent_auth`], its header set when refused, with the error left to the caller. `answered`: the
/// caller answers for the action, and nobody is asked.
fn recently_confirmed(answered: bool) -> bool {
    // an upload is asked about as of when it was sent: one that takes longer than that to arrive would never pass
    let max_age = DEFAULT_MAX_AGE_SECONDS * 1000 + crate::web::upload_millis();
    let at_start = START_CONFIRMED.with(std::cell::Cell::get);
    if answered || at_start || crate::user::recent_auth(max_age) {
        return true;
    }
    ask_for_sign_in();
    false
}

/// Says in the answer that a recent sign-in would do ([`REAUTH_HEADER`]): for a refusal of a rule that takes more than the
/// session's sign-in (a terminal's, which takes a ticket too).
pub fn ask_for_sign_in() {
    crate::web::set_header(REAUTH_HEADER, Some("required"));
}

/// The [`REAUTH_HEADER`] of the answer begun, read before the answer of an error takes that one's place.
pub(crate) fn asked_for_sign_in() -> Option<(String, String)> {
    crate::web::response_header_values(REAUTH_HEADER)
        .pop()
        .map(|value| (REAUTH_HEADER.to_string(), value))
}

/// Puts what [`asked_for_sign_in`] read on the answer of the error, so that the page's form asks and sends again also when
/// a script threw the refusal on.
pub(crate) fn keep_asking(headers: &mut Vec<(String, String)>, asked: Option<(String, String)>) {
    let known = headers.iter().any(|(name, _)| name.eq_ignore_ascii_case(REAUTH_HEADER));
    headers.extend(asked.filter(|_| !known));
}

/// Whether the caller has a recent sign-in, for a call it waits for on another thread.
pub(super) fn is_confirmed() -> bool {
    START_CONFIRMED.with(std::cell::Cell::get) || crate::user::recent_auth(DEFAULT_MAX_AGE_SECONDS * 1000)
}

thread_local! {
    /// The job run on this thread was started by a person who was asked and had a recent sign-in ([`check_job_start`]).
    static START_CONFIRMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Nobody is to be asked for what is written on this thread ([`Answered`]).
    static ANSWERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The SQL read on this thread is a saved document's ([`SavedSql`]).
    static SAVED_SQL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While this is held, the SQL read on this thread asks nobody ([`OpenedTool::SqlRunner`]): it is a saved document's, which was
/// asked about when it was saved, read in a sign-in the server makes as its owner or a recipient (a schedule's run). The
/// permission to run SQL is that user's own and is checked as ever. Puts back the one before when dropped.
pub struct SavedSql(bool);

impl SavedSql {
    #[must_use = "the answer ends when it is dropped"]
    pub fn enter() -> Self {
        Self(SAVED_SQL.with(|slot| slot.replace(true)))
    }
}

impl Drop for SavedSql {
    fn drop(&mut self) {
        SAVED_SQL.with(|slot| slot.set(self.0));
    }
}

/// While this is held [`assert_recent_auth`] asks nobody: a rule gives what is written, not the person whose request it is
/// part of (an account's groups at a hire, or at the invitation a person accepts), or that person was asked as the work
/// began. Puts back the one before when dropped.
pub struct Answered(bool);

impl Answered {
    #[must_use = "the answer ends when it is dropped"]
    pub fn enter() -> Self {
        Self(ANSWERED.with(|slot| slot.replace(true)))
    }
}

impl Drop for Answered {
    fn drop(&mut self) {
        ANSWERED.with(|slot| slot.set(self.0));
    }
}

/// A job run's answer from its start, for the service it runs, or a call's from the caller who waits for it: a worker has
/// no session to have signed in. Also the restore of a snapshot, which asked before it began, for the jobs among its
/// records ([`assert_job_change`]). Puts back the one before when dropped (an inline run is on its starter's thread).
pub(crate) struct StartConfirmed(bool);

impl StartConfirmed {
    pub(crate) fn enter(confirmed: bool) -> Self {
        Self(START_CONFIRMED.with(|slot| slot.replace(confirmed)))
    }
}

impl Drop for StartConfirmed {
    fn drop(&mut self) {
        START_CONFIRMED.with(|slot| slot.set(self.0));
    }
}

/// The services that ask a person who calls them for a recent sign-in and that also run as a job, whose worker has no
/// session to ask of. With a parameter, only a call with that value of it. The import of a data snapshot, which writes any
/// entity, by itself and between dropping the foreign keys and making them; its export and a database backup, which take
/// every record. A component names its own in the conf (`user-facade` `authz` `recent-auth-job`). Another job whose service
/// calls one of these is refused there when a person started it.
const ASKED_AT_JOB_START: &[(&str, Option<(&str, &str)>)] = &[
    ("org.moqui.impl.EntityServices.import#EntityDataSnapshot", None),
    (
        "moqui.tools.DatabaseLoadServices.run#LoadWrap",
        Some(("loadKind", "snapshot")),
    ),
    ("org.moqui.impl.EntityServices.export#EntityDataSnapshot", None),
    (super::backup::SERVICE_NAME, None),
];

/// Whether `service`, by its whole name, is one a component names in the conf.
fn is_asked_by_conf(service: &str) -> bool {
    ExecutionContext::with_current(|ec| ec.factory().authz_names("recent-auth-job"))
        .unwrap_or_default()
        .iter()
        .any(|name| super::call::whole_name(name) == service)
}

/// The names of the conf's `recent-auth-job` elements that are no service's: a job of the one that was meant asks nobody.
/// The start of the server logs each.
#[must_use]
pub fn undefined_recent_auth_jobs() -> Vec<String> {
    ExecutionContext::with_current(|ec| ec.factory().authz_names("recent-auth-job"))
        .unwrap_or_default()
        .into_iter()
        .filter(|name| !super::call::is_service_defined(name, None))
        .collect()
}

/// Whether a job of `service` (however its name is written) with `parameters` is one of [`ASKED_AT_JOB_START`] or of a
/// component's ([`is_asked_by_conf`]).
fn asked_at_start(service: &str, parameters: &BTreeMap<String, Value>) -> bool {
    let service = super::call::whole_name(service);
    is_asked_by_conf(&service)
        || ASKED_AT_JOB_START.iter().any(|(name, only)| {
            *name == service && only.is_none_or(|(parameter, value)| param_text(parameters, parameter).trim() == value)
        })
}

/// Whether the job `job_name` runs a service of [`ASKED_AT_JOB_START`], as it is stored or as a write leaves it: with
/// `service` (empty when the write does not set it), and with `parameter` set to its new value (empty when it is removed).
/// Not a queued call's own row, which runs only as the framework signed it (`queued_authz`), under its caller's name.
///
/// # Errors
///
/// Returns an error when the job cannot be read.
pub(crate) fn job_asks(
    facade: &EntityFacade,
    job_name: &str,
    service: &str,
    parameter: Option<(&str, &str)>,
) -> Result<bool, LibError> {
    if job_name.starts_with(super::jobs::QUEUE_PREFIX) {
        return Ok(false);
    }
    let job = Value::string(job_name);
    let stored = facade
        .find(super::jobs::SERVICE_JOB)?
        .eq("jobName", job.clone())
        .use_cache(false)
        .disable_authz()
        .one()?
        .map(|row| field_text(&row, "serviceName"))
        .unwrap_or_default();
    let services: Vec<&str> = [service, &stored]
        .into_iter()
        .filter(|service| {
            let service = super::call::whole_name(service);
            is_asked_by_conf(&service) || ASKED_AT_JOB_START.iter().any(|(name, _)| *name == service)
        })
        .collect();
    if services.is_empty() {
        return Ok(false);
    }
    let rows = facade
        .find(super::jobs::JOB_PARAMETER)?
        .eq("jobName", job)
        .use_cache(false)
        .disable_authz()
        .list()?;
    let text = |row: &EntityValue, name: &str| field_text(row, name);
    let before: BTreeMap<String, Value> = rows
        .values()
        .iter()
        .map(|row| (text(row, "parameterName"), Value::string(text(row, "parameterValue"))))
        .collect();
    let mut after = before.clone();
    if let Some((name, value)) = parameter {
        after.insert(name.to_string(), Value::string(value));
    }
    Ok(services
        .iter()
        .any(|service| asked_at_start(service, &before) || asked_at_start(service, &after)))
}

/// The rule of a write of a job or of one of its parameters (`Security.eecas.xml` `RecentAuthJob*`, whatever screen, tool or
/// service writes it): a person who makes, changes or removes one of [`ASKED_AT_JOB_START`] is asked for the recent
/// sign-in its start asks for ([`check_job_start`]), as the schedule then runs it with nobody to ask. Authorization off
/// does not answer for a signed-in person, as at the start; with nobody signed in (a seed or install load, the server's own
/// writes) nobody is asked. The arguments are [`job_asks`]'s.
///
/// # Errors
///
/// Returns the refusal, with [`REAUTH_HEADER`] set on the response, or an error when the job cannot be read.
pub(crate) fn assert_job_change(
    facade: &EntityFacade,
    job_name: &str,
    service: &str,
    parameter: Option<(&str, &str)>,
) -> Result<(), LibError> {
    if crate::user::current_user_id()?.is_none()
        || !job_asks(facade, job_name, service, parameter)?
        || recently_confirmed(false)
    {
        return Ok(());
    }
    Err(refusal())
}

/// Ask the person who starts a job of `service` (however its row writes the name) with `parameters` for the recent sign-in
/// the service asks its callers for ([`ASKED_AT_JOB_START`]), whatever the job's name and the page, script or service that
/// starts it. True when it was asked for and is there, which the run then carries ([`StartConfirmed`]). The schedule starts
/// its runs another way and is not asked, nor is a caller with authorization disabled and nobody signed in. A signed-in
/// person's script that disables it is asked all the same, as when it calls the service: the run would carry an answer
/// nobody gave.
///
/// # Errors
///
/// Returns the refusal, with [`REAUTH_HEADER`] set on the response.
pub(super) fn check_job_start(service: &str, parameters: &BTreeMap<String, Value>) -> Result<bool, LibError> {
    let asked = asked_at_start(service, parameters);
    if asked && !recently_confirmed(authz_off() && crate::user::current_user_id()?.is_none()) {
        return Err(LibError::new(localized(REAUTH_TEXT)));
    }
    Ok(asked)
}

/// `require#RecentAuth`: [`require_recent_auth`] for an XML service. Out: `recent`, and `reasonCode` `reauthRequired`
/// when refused.
fn require_recent_auth_service(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let recent = require_recent_auth();
    let mut out = BTreeMap::from([("recent".to_string(), Value::Bool(recent))]);
    if !recent {
        out.insert("reasonCode".to_string(), Value::string("reauthRequired"));
    }
    Ok(out)
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn localized(text: &str) -> String {
    crate::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

fn field(row: &EntityValue, name: &str) -> String {
    row.get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

fn truthy(parameters: &BTreeMap<String, Value>, name: &str) -> bool {
    match parameters.get(name) {
        Some(Value::Bool(flag)) => *flag,
        Some(other) => matches!(to_plain_string(other).as_str(), "true" | "Y" | "y"),
        None => false,
    }
}

/// `check#RecentAuth`: `recent`, `authAgeSeconds` (none when the session's user never signed in that way), `method`
/// (`password`, `sso`, or `none` with nobody signed in), `secondFactor`, the session's SSO flow (`authFlowId`) and the
/// flows an account without a password may sign in again with (`authFlowList`). With `required`, a sign-in that is not
/// recent is also an error.
fn check_recent_auth(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let max_age = param_text(parameters, "maxAgeSeconds")
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|seconds| *seconds >= 0)
        .unwrap_or(DEFAULT_MAX_AGE_SECONDS);
    let mut out = BTreeMap::new();
    let user_id = crate::user::current_user_id()
        .map_err(|err| LibError::new(err.message()))?
        .filter(|id| !id.is_empty());
    let Some(user_id) = user_id else {
        out.insert("recent".to_string(), Value::Bool(false));
        out.insert("method".to_string(), Value::string("none"));
        if truthy(parameters, "required") {
            add_error(localized("Sign in first"));
        }
        return Ok(out);
    };
    let recent = crate::user::recent_auth(max_age.saturating_mul(1000));
    let age = crate::user::last_auth_millis().map(|at| (crate::user::now_millis() - at).max(0) / 1000);
    let account = facade
        .find("moqui.security.UserAccount")?
        .disable_authz()
        .eq("userId", Value::string(&user_id))
        .one()?;
    let has_password = account
        .as_ref()
        .is_some_and(|row| !field(row, "currentPassword").is_empty());
    let second_factor =
        has_password && crate::user::second_factor_required(&user_id).map_err(|err| LibError::new(err.message()))?;
    let flows: Vec<Value> = if has_password {
        Vec::new()
    } else {
        facade
            .find("moqui.security.sso.AuthFlow")?
            .disable_authz()
            .order_by("sequenceNum", false)
            .list()?
            .iter()
            .filter(|flow| field(flow, "disabled") != "Y" && field(flow, "inbound") != "Y")
            // only a flow whose round trip can answer the check: OpenID Connect, or an OAuth provider that asks the user
            // to sign in every time (SEC-WEB-84)
            .filter(|flow| match field(flow, "authFlowTypeEnumId").as_str() {
                "AftOidc" => true,
                "AftOauth" => match facade.find("moqui.security.sso.OauthFlow").and_then(|find| {
                    find.disable_authz()
                        .eq("authFlowId", Value::string(field(flow, "authFlowId")))
                        .one()
                }) {
                    Ok(row) => row.is_some_and(|row| field(&row, "reauthPrompts") == "Y"),
                    // a flow whose row cannot be read is not offered; the reason is logged
                    Err(err) => {
                        tracing::error!(
                            "OauthFlow {} could not be read for the recent sign-in check: {err}",
                            field(flow, "authFlowId")
                        );
                        false
                    }
                },
                _ => false,
            })
            .map(|flow| {
                let id = field(flow, "authFlowId");
                let description = field(flow, "description");
                Value::Map(
                    [
                        ("authFlowId".to_string(), Value::string(&id)),
                        (
                            "description".to_string(),
                            Value::string(if description.is_empty() {
                                id.clone()
                            } else {
                                description
                            }),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
            .collect()
    };
    out.insert("recent".to_string(), Value::Bool(recent));
    out.insert("authAgeSeconds".to_string(), age.map_or(Value::Null, Value::I64));
    out.insert(
        "method".to_string(),
        Value::string(if has_password { "password" } else { "sso" }),
    );
    out.insert("secondFactor".to_string(), Value::Bool(second_factor));
    out.insert(
        "authFlowId".to_string(),
        crate::user::session::session_attribute(SSO_FLOW_ID).map_or(Value::Null, Value::String),
    );
    out.insert("authFlowList".to_string(), Value::List(flows));
    // an account without a password confirms by a code to its verified address too, whatever its provider does
    let email_code = !has_password
        && crate::user::reauth_email_code_offered(&user_id).map_err(|err| LibError::new(err.message()))?;
    out.insert("emailCode".to_string(), Value::Bool(email_code));
    if !recent && truthy(parameters, "required") {
        add_error(localized(REAUTH_TEXT));
    }
    Ok(out)
}

/// `reauthenticate#User`: `reauthenticated` when the password (and the code, when the account has a second factor) was
/// right; else `codeNeeded` with `codeText` and `sendableFactors` ({factorId, label}). A wrong password is an error.
fn reauthenticate_user(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    match crate::user::reauthenticate(
        &param_text(parameters, "password"),
        param_text(parameters, "code").trim(),
    ) {
        Ok(CodeLogin::LoggedIn) => {
            out.insert("reauthenticated".to_string(), Value::Bool(true));
            out.insert("codeNeeded".to_string(), Value::Bool(false));
        }
        Ok(CodeLogin::CodeNeeded { text, sendable }) => {
            out.insert("reauthenticated".to_string(), Value::Bool(false));
            out.insert("codeNeeded".to_string(), Value::Bool(true));
            out.insert("codeText".to_string(), Value::string(text));
            let factors = sendable
                .into_iter()
                .map(|factor| {
                    Value::Map(
                        [
                            ("factorId".to_string(), Value::string(factor.factor_id)),
                            ("label".to_string(), Value::string(factor.label)),
                        ]
                        .into_iter()
                        .collect(),
                    )
                })
                .collect();
            out.insert("sendableFactors".to_string(), Value::List(factors));
        }
        Err(err) => {
            out.insert("reauthenticated".to_string(), Value::Bool(false));
            add_error(localized(err.message()));
        }
    }
    Ok(out)
}

/// `send#ReauthEmailCode`: a code to the verified address of an account without a password (SEC-WEB-84).
fn send_reauth_email_code(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let sent = match crate::user::send_reauth_email_code() {
        Ok(()) => true,
        Err(err) => {
            add_error(localized(err.message()));
            false
        }
    };
    Ok([("sent".to_string(), Value::Bool(sent))].into_iter().collect())
}

/// `send#ReauthCode`: a code to the factor `factorId`, after `reauthenticate#User` checked the password.
fn send_reauth_code(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let sent = match crate::user::send_reauth_code(&param_text(parameters, "factorId")) {
        Ok(()) => true,
        Err(err) => {
            add_error(localized(err.message()));
            false
        }
    };
    Ok([("sent".to_string(), Value::Bool(sent))].into_iter().collect())
}

#[cfg(test)]
#[path = "recent_auth_tests.rs"]
mod tests;
