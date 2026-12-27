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

//! `org.moqui.ui.ShellServices` (no Java counterpart): the badge counts of the `/qapps` shell. The framework does not
//! count anything itself: `get#ShellCounts` calls the service the user's qapps theme names in the theme value
//! `STRT_SHELL_COUNTS_SERVICE` (IronStone BOSS seeds it), so the framework stays Mantle-free. `publish#ShellCounts`
//! sends a user's counts on the notification topic `shellCounts`, at most once per user every two seconds: a request
//! inside that window is folded into one send at its end. The sends are made on a thread of the factory's after the
//! caller's transaction commits, so the caller never waits for them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::{lock, wait_timeout};

use crate::context::{Error, ErrorKind, ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::screen::sri::{
    inherited_theme_id, theme_resource_values, user_theme_id, DEFAULT_QUASAR_THEME, QUASAR_THEME_TYPE,
};

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, get_shell_counts)?;
    rust_service!(map, publish_shell_counts)?;
    rust_service!(map, call_providers)?;
    rust_service!(map, get_providers)?;
    rust_service!(map, get_appearance)?;
    rust_service!(map, get_appearance_policy)?;
    rust_service!(map, get_color_scheme_css)?;
    rust_service!(map, get_scheme_contrast)?;
    rust_service!(map, set_user_screen_theme)?;
    Ok(())
}

/// The notification topic the counts go out on.
pub(crate) const COUNTS_TOPIC: &str = "shellCounts";
/// The theme value that names the counts service.
const COUNTS_SERVICE: &str = "STRT_SHELL_COUNTS_SERVICE";
/// At most one send of a user's counts in this time.
const WINDOW: Duration = Duration::from_secs(2);

// ---- the counts ----

/// Run `name` and return its results. An error it leaves in the message facade is a failure, and is taken back out so
/// the caller's own answer is not one; the caller's earlier messages and errors stay.
///
/// # Errors
///
/// Returns the call's error, or the errors it recorded.
pub(crate) fn call_tolerant(
    name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, Error> {
    call_tolerant_with(name, parameters, &super::call::CallOptions::default())
}

/// [`call_tolerant`] with call options (a new transaction for a probe).
///
/// # Errors
///
/// Returns the call's error, or the errors it recorded.
pub(crate) fn call_tolerant_with(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    options: &super::call::CallOptions,
) -> Result<BTreeMap<String, Value>, Error> {
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let result = super::call::sync_with(name, parameters, options);
    // the errors taken back keep what they were (MessageFacade::kind_since: refusals only a Conflict, a fault among them
    // a general error), so a caller that records the error again records it as the same (MD5-5)
    let taken: Option<(Vec<String>, Option<ErrorKind>)> = mark.and_then(|mark| {
        ExecutionContext::with_current(|ec| {
            let mut messages = ec.message();
            let kind = messages.kind_since(mark);
            (messages.take_errors_since(mark), kind)
        })
    });
    match (result, taken) {
        (Err(err), _) => Err(err),
        (Ok(_), Some((errors, Some(kind)))) if !errors.is_empty() => Err(Error::of_kind(kind, errors.join("; "))),
        (Ok(results), _) => Ok(results),
    }
}

// ---- the providers ----

fn hook_of(parameters: &BTreeMap<String, Value>) -> Result<String, LibError> {
    let hook = text(parameters, "hook").unwrap_or_default();
    if crate::screen::shell::PROVIDER_HOOKS.contains(&hook.as_str()) {
        Ok(hook)
    } else {
        Err(LibError::new(format!("{hook} is not a provider hook")))
    }
}

fn factory_now() -> Result<Arc<ExecutionContextFactory>, LibError> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory())).ok_or_else(|| LibError::new("no execution context"))
}

/// Refuses a call of a guarded hook that would let a reading act or an act pass for a reading
/// ([`crate::screen::shell::GUARDED_HOOKS`]): a `world-source` is never called as a `mutation`, and a `world-act` only as
/// one, by its name, so nobody runs every act of an app by asking for the hook.
fn check_call(hook: &str, mutation: bool, source_id: Option<&str>) -> Result<(), LibError> {
    use crate::screen::shell::{ACT_HOOK, READING_HOOK};
    match hook {
        READING_HOOK if mutation => Err(LibError::new(format!(
            "a {READING_HOOK} only reads: call it without mutation, or declare a {ACT_HOOK}"
        ))),
        ACT_HOOK if !mutation || source_id.is_none() => Err(LibError::new(format!(
            "a {ACT_HOOK} is called with mutation and the sourceId of one act"
        ))),
        _ => Ok(()),
    }
}

/// Refuses an act whose service would run for a user who may only view the app: one authorized as a view, or one that asks
/// for no authorization. A service that does not exist is left to the call, which says so.
fn check_act(name: &str, service: &str) -> Result<(), Error> {
    let changes = super::call::service_authz_action(service) != "view";
    let asks =
        super::call::service_authenticate(service).is_none_or(|kind| kind == super::define::Authenticate::Required);
    if changes && asks {
        Ok(())
    } else {
        Err(Error::new(format!(
            "the act {name} is refused: its service {service} is not authorized as a change"
        )))
    }
}

/// `get#Providers`: the providers of `hook` that the apps the current user may open declare, in order, then those the
/// conf registers: `sourceId` (the provider's name), `app` (null for a conf's) and `service`. A screen shows a feature that needs a provider only when there is one.
fn get_providers(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let hook = hook_of(parameters)?;
    // the apps the user may open, even for a caller that disabled authorization
    let _authz = ExecutionContext::with_current(ExecutionContext::require_authz);
    let factory = factory_now()?;
    let declared = crate::screen::shell::declared_providers(&factory, &hook);
    let entry = |name: &str, app: Value, service: &str| {
        let mut row = IndexMap::default();
        row.insert("sourceId".to_string(), Value::string(name));
        row.insert("app".to_string(), app);
        row.insert("service".to_string(), Value::string(service));
        Value::Map(row)
    };
    let mut list: Vec<Value> = declared
        .iter()
        .map(|declared| {
            entry(
                &declared.provider.name,
                Value::string(&declared.app),
                &declared.provider.service,
            )
        })
        .collect();
    // a conf's providers have no app
    for provider in crate::screen::shell::conf_providers(&factory, &hook) {
        list.push(entry(&provider.name, Value::Null, &provider.service));
    }
    Ok(BTreeMap::from([("providerList".to_string(), Value::List(list))]))
}

/// `call#Providers`: call each provider of `hook` (or only `sourceId`) with `parameters`, as the app that declares it,
/// and combine the answers (plans/archive/Comms-Framework.md §3.3).
///
/// - A provider a component registers in its conf ([`crate::screen::shell::CONF_PROVIDER_HOOKS`]) is asked after the
///   apps' for every caller, the system with no user included: it has no app, so it runs with authorization disabled,
///   as the trusted conf that names it is (Mantle's `sms-consent` answer, read only). It is asked even when an app's
///   provider has the same name, so no app stands in for its answer.
///
/// - A provider of a guarded hook ([`crate::screen::shell::GUARDED_HOOKS`]) names the screen that guards it. One whose
///   screen the user may not view is left out, as if it were not declared, and the others run in that screen's frame, so
///   what the screen's record grants (view only, say) and filters is what the provider gets. A reading (`world-source`)
///   is refused as a `mutation`, and an act (`world-act`) without it or without its `sourceId` ([`check_call`]); an act
///   whose service is not authorized as a change is refused too ([`check_act`]).
///
/// - Each provider's authorization toggles end with its call: what its scripts, or the services it calls, do with
///   `disableAuthz()` and `enableAuthz()` reaches neither the caller nor the next provider, on any exit
///   ([`crate::screen::shell::run_in_app`]).
/// - A read (the default) runs each provider in a transaction of its own; one that fails is logged by name and listed
///   in `failedParts`, and the others still answer. Each answer is in `results` with its `sourceId`, in order; the
///   pages of several sources are never joined into one.
/// - A `mutation` stops at the first provider that fails and reports its error.
/// - No provider for the hook: `unavailable` true and no results, which is not the same as providers answering
///   nothing.
fn call_providers(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let hook = hook_of(parameters)?;
    let mutation = parameters
        .get("mutation")
        .is_some_and(|value| to_plain_string(value) == "true");
    let only = text(parameters, "sourceId");
    check_call(&hook, mutation, only.as_deref())?;
    let input: BTreeMap<String, Value> = match parameters.get("parameters") {
        Some(Value::Map(map)) => map.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
        _ => BTreeMap::new(),
    };
    // The apps the user may open, and each provider with that app's authorization and entity filters: checked even for a
    // caller that disabled authorization, so a provider never reaches past the user.
    let _authz = ExecutionContext::with_current(ExecutionContext::require_authz);
    let factory = factory_now()?;
    let declared: Vec<_> = crate::screen::shell::declared_providers(&factory, &hook)
        .into_iter()
        .filter(|declared| only.as_deref().is_none_or(|only| declared.provider.name == only))
        .collect();
    // a conf's provider is asked whatever an app's provider is named: an app never stands in for its answer (one no refuses)
    let from_conf: Vec<_> = crate::screen::shell::conf_providers(&factory, &hook)
        .into_iter()
        .filter(|provider| only.as_deref().is_none_or(|only| provider.name == only))
        .collect();
    let mut results = Vec::new();
    let mut failed = Vec::new();
    let unavailable = declared.is_empty() && from_conf.is_empty();
    let options = super::call::CallOptions {
        require_new_transaction: Some(!mutation),
        ..Default::default()
    };
    let in_apps = declared.iter().map(|declared| (&declared.provider, Some(declared)));
    let in_conf = from_conf.iter().map(|provider| (provider, None));
    let all: Vec<_> = in_apps.chain(in_conf).collect();
    for (provider, declared) in all {
        let name = &provider.name;
        let answer = match declared {
            Some(declared) => crate::screen::shell::run_in_provider(declared, || {
                if hook == crate::screen::shell::ACT_HOOK {
                    check_act(name, &provider.service)?;
                }
                call_tolerant_with(&provider.service, &input, &options)
            }),
            None => {
                // its toggles end with its call, as an app's provider's do in run_in_app. _kept is made before _authz so
                // it drops after it: the caller's state is put back last, as it was before the disable, rather than
                // depending on _authz's guard counting down after the depth was set back with it counted in.
                let _kept = ExecutionContext::with_current(ExecutionContext::keep_authz);
                let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
                call_tolerant_with(&provider.service, &input, &options)
            }
        };
        match answer {
            Ok(out) => {
                let mut row: moqui_lib::object::ValueMap = out.into_iter().collect();
                row.insert("sourceId".to_string(), Value::string(name));
                results.push(Value::Map(row));
            }
            Err(err) if mutation => {
                tracing::error!("{hook} provider {name} ({}) failed: {err}", provider.service);
                ExecutionContext::with_current(|ec| ec.message().add_caught(&err));
                break;
            }
            Err(err) => {
                tracing::error!("{hook} provider {name} ({}) failed; left out: {err}", provider.service);
                let mut part = IndexMap::default();
                part.insert("sourceId".to_string(), Value::string(name));
                part.insert("error".to_string(), Value::string(err.to_string()));
                failed.push(Value::Map(part));
            }
        }
    }
    Ok(BTreeMap::from([
        ("results".to_string(), Value::List(results)),
        ("failedParts".to_string(), Value::List(failed)),
        ("unavailable".to_string(), Value::Bool(unavailable)),
    ]))
}

/// The counts services that failed, kept for the factory.
#[derive(Default)]
struct FailedServices(Mutex<HashSet<String>>);

/// True the first time a counts service fails, so each is logged once while the server runs.
fn first_failure(service: &str) -> bool {
    ExecutionContext::with_current(|ec| {
        let failed = ec.factory().extension(|_| FailedServices::default());
        let first = lock(&failed.0).insert(service.to_string());
        first
    })
    .unwrap_or(true)
}

/// The counts of `user_id`: the `counts` map of the service the user's qapps theme names in `STRT_SHELL_COUNTS_SERVICE`
/// (the theme as a render finds it, else `DEFAULT_QUASAR`), called with `userId`. None when the theme names no service,
/// and when the service is missing, fails or answers no map, which is logged once per service name.
///
/// The service is called with authorization disabled: the theme data that names it is trusted, it reads only that user's
/// rows, and no app's authorization covers it (the webroot transitions are not under an app root). So this is only for
/// the current user's counts, or for internal work; `get#ShellCounts` refuses another user's to a caller with
/// authorization on.
pub(crate) fn shell_counts(user_id: &str) -> Option<moqui_lib::object::ValueMap> {
    let theme = user_theme_id(Some(user_id), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME);
    let service = match theme_resource_values(&theme, COUNTS_SERVICE) {
        Ok(values) => values.into_iter().next()?,
        Err(err) => {
            tracing::error!("Could not read {COUNTS_SERVICE} of theme {theme}: {err}");
            return None;
        }
    };
    let failed = |problem: &str| {
        if first_failure(&service) {
            tracing::error!("The shell counts service {service} (theme {theme}) {problem}; the shell shows no counts");
        }
        None
    };
    let parameters = BTreeMap::from([("userId".to_string(), Value::string(user_id))]);
    let options = super::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    match call_tolerant_with(&service, &parameters, &options) {
        Ok(out) => match out.get("counts") {
            Some(Value::Map(counts)) => Some(counts.clone()),
            _ => failed("answered no counts map"),
        },
        Err(err) => failed(&format!("failed: {err}")),
    }
}

fn text(parameters: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .filter(|text| !text.trim().is_empty())
}

/// `get#ShellCounts`: the counts of `userId`, the current user when it is empty. Out: `counts`, null when there are
/// none. Another user's counts are only for internal work, with authorization disabled.
fn get_shell_counts(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let current = crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let Some(user_id) = text(parameters, "userId").or_else(|| current.clone()) else {
        return Ok(BTreeMap::from([("counts".to_string(), Value::Null)]));
    };
    let internal = ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(true);
    if current.as_deref() != Some(user_id.as_str()) && !internal {
        ExecutionContext::with_current(|ec| {
            ec.message()
                .add_error("get#ShellCounts reads another user's counts only with authorization disabled")
        });
        return Ok(BTreeMap::new());
    }
    let counts = shell_counts(&user_id).map_or(Value::Null, Value::Map);
    Ok(BTreeMap::from([("counts".to_string(), counts)]))
}

// ---- the appearance ----

/// `get#Appearance`: the appearance of `screenThemeId` (default the current user's Quasar theme) for the current user,
/// after the theme's appearance services (crate::screen::sri::appearance). Out: `appearance`.
fn get_appearance(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let user_id = crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let theme_id = text(parameters, "screenThemeId")
        .unwrap_or_else(|| user_theme_id(user_id.as_deref(), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME));
    let appearance = crate::screen::sri::appearance::build_appearance(user_id.as_deref(), &theme_id)
        .map_err(|err| LibError::new(err.to_string()))?;
    Ok(BTreeMap::from([("appearance".to_string(), Value::Map(appearance))]))
}

/// `get#AppearancePolicy`: the policy of the current user's Quasar theme after its appearance services, as the JSON text
/// of `{appearance, mode, <a flag per group>, lockedKeys}`, for a screen or service of a component that offers its own
/// appearance form. Out: `policy`.
fn get_appearance_policy(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let user_id = crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let policy = crate::screen::sri::appearance::appearance_policy_for_user(user_id.as_deref());
    let text = moqui_lib::json::to_json(&policy.as_value()).to_string();
    Ok(BTreeMap::from([("policy".to_string(), Value::String(text))]))
}

/// `get#ColorSchemeCss`: the style sheet of `colorSchemeId`, empty for an unknown scheme. Out: `css`.
fn get_color_scheme_css(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let css = match text(parameters, "colorSchemeId") {
        Some(id) => {
            crate::screen::sri::appearance::color_scheme_css(&id).map_err(|err| LibError::new(err.to_string()))?
        }
        None => String::new(),
    };
    Ok(BTreeMap::from([("css".to_string(), Value::String(css))]))
}

/// `get#SchemeContrast`: the WCAG 2 contrast of the pairs of a color scheme's tokens that must read
/// ([`crate::screen::sri::appearance::scheme_contrast`]), in light and then dark mode. In: `colorSchemeId`. Out:
/// `checks` (`mode`, `foreground`, `background`, their values, `ratio`, `minimum`, `passes`) and `passes`, true when
/// every check passes; an unknown scheme has none.
fn get_scheme_contrast(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let scheme = match text(parameters, "colorSchemeId") {
        Some(id) => crate::screen::sri::appearance::color_scheme(&id).map_err(|err| LibError::new(err.to_string()))?,
        None => None,
    };
    let checks = scheme
        .as_ref()
        .map(crate::screen::sri::appearance::scheme_contrast)
        .unwrap_or_default();
    let passes = checks.iter().all(crate::screen::sri::appearance::ContrastCheck::passes);
    let checks: Vec<Value> = checks
        .iter()
        .map(crate::screen::sri::appearance::ContrastCheck::as_value)
        .collect();
    Ok(BTreeMap::from([
        ("checks".to_string(), Value::List(checks)),
        ("passes".to_string(), Value::Bool(passes)),
    ]))
}

/// `set#UserScreenTheme`: the current user's Quasar theme (docs/ui/Qvt-Client.md, Themes), one of the `themes` the
/// appearance of their current theme offers (after its appearance services). Refused, with nothing written, for another
/// theme or when the current theme's policy locks the choice (`theme: false`). The theme the user would get without a
/// row of their own (a group's, the type's default) deletes their `UserScreenTheme`, so a later change of the group's
/// theme reaches them; another is written. A change of theme clears the user's `THEME_COLOR_SCHEME`, so the new theme
/// opens in its own default scheme; the other appearance choices are kept. In: `screenThemeId`. Out: `screenThemeId`,
/// the theme now in effect.
fn set_user_screen_theme(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(user_id) = crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
    else {
        return Err(LibError::new("Choosing a theme needs a signed-in user"));
    };
    let chosen = text(parameters, "screenThemeId").unwrap_or_default();
    let current = user_theme_id(Some(&user_id), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME);
    let answer = |theme: &str| Ok(BTreeMap::from([("screenThemeId".to_string(), Value::string(theme))]));
    if chosen == current {
        return answer(&current);
    }
    let appearance = crate::screen::sri::appearance::build_appearance(Some(&user_id), &current)
        .map_err(|err| LibError::new(err.to_string()))?;
    let policy =
        crate::screen::sri::appearance::AppearancePolicy::from_value(appearance.get("policy").unwrap_or(&Value::Null));
    if let Some(reason) = policy.theme_denial() {
        return Err(LibError::new(format!("Cannot choose the theme {chosen}: {reason}")));
    }
    let offered = match appearance.get("themes") {
        Some(Value::List(items)) => items.iter().any(|item| match item {
            Value::Map(theme) => theme.get("id").map(to_plain_string).as_deref() == Some(chosen.as_str()),
            _ => false,
        }),
        _ => false,
    };
    if chosen.is_empty() || !offered {
        return Err(LibError::new(format!("{chosen} is not a theme you may choose")));
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let own = facade.find("moqui.security.UserScreenTheme").and_then(|find| {
        find.eq("userId", Value::string(&user_id))
            .eq("screenThemeTypeEnumId", Value::string(QUASAR_THEME_TYPE))
            .one()
    })?;
    if chosen == inherited_theme_id(Some(&user_id), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME) {
        if let Some(row) = own {
            row.delete(facade)?;
        }
    } else {
        let mut row = facade.make_value("moqui.security.UserScreenTheme")?;
        row.set("userId", Value::string(&user_id));
        row.set("screenThemeTypeEnumId", Value::string(QUASAR_THEME_TYPE));
        row.set("screenThemeId", Value::string(&chosen));
        row.create_or_update(facade)?;
    }
    let scheme = facade.find("moqui.security.UserPreference").and_then(|find| {
        find.eq("userId", Value::string(&user_id))
            .eq("preferenceKey", Value::string("THEME_COLOR_SCHEME"))
            .one()
    })?;
    if let Some(row) = scheme {
        row.delete(facade)?;
    }
    answer(&chosen)
}

/// The user ids of `userIdList`: a list, or a comma separated text; without blanks and repeats.
pub(crate) fn user_ids(value: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |id: String| {
        let id = id.trim().to_string();
        if !id.is_empty() && !out.contains(&id) {
            out.push(id);
        }
    };
    match value {
        Some(Value::List(items)) => {
            for item in items {
                if !is_empty(item) {
                    add(to_plain_string(item));
                }
            }
        }
        Some(other) if !is_empty(other) => {
            for id in to_plain_string(other).split(',') {
                add(id.to_string());
            }
        }
        _ => {}
    }
    out
}

/// `publish#ShellCounts`: send each user of `userIdList` their counts on the `shellCounts` topic, coalesced per user
/// ([`Coalescer`]). In a transaction the request waits for the commit, so the counts read what the caller wrote, and a
/// rollback sends nothing. It returns at once. Refused by the read fence, and nothing in a sim, as `push#Signal`.
fn publish_shell_counts(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let users = user_ids(parameters.get("userIdList"));
    let Some(current) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    if users.is_empty() || facade.sim_active() {
        return Ok(BTreeMap::new());
    }
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Notify, "shellCounts")?;
    if !would_deliver(
        current.is_shutting_down(),
        crate::notify::has_listeners(crate::notify::NOTIFICATION_MESSAGE),
        crate::cluster::is_linked(facade),
    ) {
        tracing::debug!(
            users = users.len(),
            "no notification socket or peer to send shell counts to, or shutting down"
        );
        return Ok(BTreeMap::new());
    }
    let factory = Arc::downgrade(&current);
    drop(current);
    let requester = |factory: Weak<ExecutionContextFactory>, users: Vec<String>| {
        move || {
            if let Some(factory) = factory.upgrade() {
                request_sends(&factory, &users);
            }
        }
    };
    match facade.default_transactions() {
        Ok(tx) if tx.in_transaction() => {
            if let Err(err) = tx.on_commit(requester(factory.clone(), users.clone())) {
                tracing::error!("Could not wait for the commit to publish shell counts, publishing now: {err}");
                requester(factory, users)();
            }
        }
        _ => requester(factory, users)(),
    }
    Ok(BTreeMap::new())
}

/// Whether the counts would reach anyone: not while the factory shuts down (its database is closing), and only with a
/// notification socket in this process or cluster peers to post to. A command such as `moqui load` has neither, so the
/// EECAs of the records it loads send nothing (and nothing runs after its database closes).
pub fn would_deliver(shutting_down: bool, listening: bool, linked: bool) -> bool {
    !shutting_down && (listening || linked)
}

// ---- coalescing ----

/// What a request for a user's send comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// No send in the last window: due now.
    Now,
    /// Due at the end of the window of the last send.
    At(Instant),
    /// A send is already due, and covers this request.
    Folded,
}

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    sent: Option<Instant>,
    due: Option<Instant>,
}

/// The sends due for each user, at most one per user in a window. Times are given, so it is tested without a clock.
#[derive(Debug, Default)]
pub(crate) struct Coalescer {
    users: HashMap<String, Slot>,
}

impl Coalescer {
    /// A request at `now` for `user`'s send.
    pub(crate) fn request(&mut self, user: &str, now: Instant, window: Duration) -> Decision {
        let slot = self.users.entry(user.to_string()).or_default();
        if slot.due.is_some() {
            return Decision::Folded;
        }
        let due = match slot.sent.and_then(|sent| sent.checked_add(window)) {
            Some(end) if now < end => end,
            _ => now,
        };
        slot.due = Some(due);
        if due <= now {
            Decision::Now
        } else {
            Decision::At(due)
        }
    }

    /// The users whose send is due at `now`, in id order; each counts as sent now.
    pub(crate) fn take_due(&mut self, now: Instant) -> Vec<String> {
        let mut out = Vec::new();
        for (user, slot) in &mut self.users {
            if slot.due.is_some_and(|due| due <= now) {
                slot.due = None;
                slot.sent = Some(now);
                out.push(user.clone());
            }
        }
        out.sort_unstable();
        out
    }

    /// When the next send is due.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.users.values().filter_map(|slot| slot.due).min()
    }

    /// Forget the users with nothing due whose last send is a window old, so only recent ones are kept.
    pub(crate) fn forget_old(&mut self, now: Instant, window: Duration) {
        self.users.retain(|_, slot| {
            slot.due.is_some()
                || slot
                    .sent
                    .and_then(|sent| sent.checked_add(window))
                    .is_some_and(|end| now < end)
        });
    }
}

/// The sends of a factory: the coalescer and the thread that makes them, which runs while one is due.
struct Publisher {
    state: Mutex<PublisherState>,
    wake: Condvar,
}

struct PublisherState {
    coalescer: Coalescer,
    window: Duration,
    running: bool,
    factory: Weak<ExecutionContextFactory>,
}

impl Default for Publisher {
    fn default() -> Self {
        Self {
            state: Mutex::new(PublisherState {
                coalescer: Coalescer::default(),
                window: WINDOW,
                running: false,
                factory: Weak::new(),
            }),
            wake: Condvar::new(),
        }
    }
}

fn publisher(factory: &ExecutionContextFactory) -> Arc<Publisher> {
    factory.extension(|_| Publisher::default())
}

/// A shorter window, for tests of the sends.
#[cfg(test)]
pub(crate) fn set_window(factory: &ExecutionContextFactory, window: Duration) {
    lock(&publisher(factory).state).window = window;
}

/// Ask for a send of each user's counts: now when none was sent in the last window, else once at its end. It does not
/// wait: the sends are made on the factory's sender thread, started when one is due and ended when none is.
pub(crate) fn request_sends(factory: &Arc<ExecutionContextFactory>, users: &[String]) {
    let publisher = publisher(factory);
    let mut state = lock(&publisher.state);
    state.factory = Arc::downgrade(factory);
    let now = Instant::now();
    let window = state.window;
    for user in users {
        state.coalescer.request(user, now, window);
    }
    if !state.running {
        state.running = true;
        let worker = Arc::clone(&publisher);
        let started = std::thread::Builder::new()
            .name("moqui-shell-counts".to_string())
            .spawn(crate::context::framework_thread(move || run_sends(&worker)));
        if let Err(err) = started {
            state.running = false;
            tracing::error!("Could not start the shell counts sender: {err}");
        }
    }
    drop(state);
    publisher.wake.notify_all();
}

/// The sender thread: send what is due, wait for the next, end when nothing is due or the factory is gone.
fn run_sends(publisher: &Publisher) {
    loop {
        let (due, factory) = {
            let mut state = lock(&publisher.state);
            loop {
                let now = Instant::now();
                let due = state.coalescer.take_due(now);
                if !due.is_empty() {
                    break (due, state.factory.clone());
                }
                let window = state.window;
                state.coalescer.forget_old(now, window);
                let Some(next) = state.coalescer.next_due() else {
                    state.running = false;
                    return;
                };
                state = wait_timeout(&publisher.wake, state, next.saturating_duration_since(now)).0;
            }
        };
        let Some(factory) = factory.upgrade().filter(|factory| !factory.is_shutting_down()) else {
            let mut state = lock(&publisher.state);
            state.coalescer = Coalescer::default();
            state.running = false;
            return;
        };
        for user in &due {
            send_counts(&factory, user);
        }
    }
}

/// Send one user's counts, in an execution context of its own with authorization disabled, as internal work. A user
/// with no counts gets nothing; a failure is logged.
fn send_counts(factory: &Arc<ExecutionContextFactory>, user_id: &str) {
    let _cleanup = super::pool::WorkCleanup::new(Some(Arc::clone(factory)));
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<(), Error> {
        let ctx = factory.new_context();
        // a framework thread (request_sends): leaving runs none of an inline factory's queued work
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        use_user_locale(user_id);
        let Some(counts) = shell_counts(user_id) else {
            return Ok(());
        };
        crate::notify::NotificationMessage::new()
            .topic(COUNTS_TOPIC)
            .user_id(user_id)
            .message_map(counts)
            .persist(false)
            .show_alert(false)
            .send()
    }));
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::error!("Could not send the shell counts of {user_id}: {err}"),
        Err(payload) => tracing::error!(
            "Sending the shell counts of {user_id} panicked: {}",
            super::pool::panic_text(payload.as_ref())
        ),
    }
}

/// The time zone and locale of `user_id`'s `UserAccount` for the current context, as a login sets them, so the day
/// boundaries of the counts (`ec.user.nowTimestamp`, "today") and their formatting are the user's, not the server's.
/// The sender's context has no session of its own; a user without them keeps the server's, as after a login.
fn use_user_locale(user_id: &str) {
    let account = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .map(|facade| {
            facade
                .find("moqui.security.UserAccount")?
                .eq("userId", Value::string(user_id))
                .one()
        });
    let account = match account {
        Some(Ok(Some(account))) => account,
        Some(Err(err)) => {
            tracing::warn!("Could not read the time zone of user {user_id} for the shell counts: {err}");
            return;
        }
        _ => return,
    };
    let field = |name: &str| {
        account
            .get(name)
            .map(to_plain_string)
            .filter(|text| !text.trim().is_empty())
    };
    crate::user::session::set_locale(field("locale").as_deref());
    crate::user::session::set_time_zone(field("timeZone").as_deref());
}

#[cfg(test)]
mod tests {
    use super::{would_deliver, Coalescer, Decision};
    use std::time::{Duration, Instant};

    const WINDOW: Duration = Duration::from_secs(2);

    /// The counts go to a socket of this process or to cluster peers, and never while the factory shuts down: a command
    /// such as `moqui load` (no socket, no peers) sends nothing for the records it loads.
    #[test]
    fn counts_are_sent_only_where_a_socket_or_a_peer_can_take_them() {
        assert!(would_deliver(false, true, false));
        assert!(would_deliver(false, false, true));
        assert!(!would_deliver(false, false, false), "a command: no socket, no peers");
        assert!(!would_deliver(true, true, true), "shutting down");
    }

    #[test]
    fn a_user_gets_one_send_per_window_and_a_later_request_is_folded_into_one_at_its_end() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut coalescer = Coalescer::default();
        assert_eq!(coalescer.request("alice", at(0), WINDOW), Decision::Now);
        // a request before the send is made is the same send
        assert_eq!(coalescer.request("alice", at(10), WINDOW), Decision::Folded);
        assert_eq!(coalescer.take_due(at(20)), ["alice"]);
        assert_eq!(coalescer.next_due(), None);
        // inside the window of that send: due at its end, and the next requests fold into it
        assert_eq!(coalescer.request("alice", at(500), WINDOW), Decision::At(at(2020)));
        assert_eq!(coalescer.request("alice", at(900), WINDOW), Decision::Folded);
        assert_eq!(coalescer.request("alice", at(1900), WINDOW), Decision::Folded);
        assert!(coalescer.take_due(at(1500)).is_empty());
        assert_eq!(coalescer.next_due(), Some(at(2020)));
        assert_eq!(coalescer.take_due(at(2020)), ["alice"]);
        // after a quiet window the next request is due at once
        assert_eq!(coalescer.request("alice", at(5000), WINDOW), Decision::Now);
    }

    #[test]
    fn users_are_coalesced_apart_and_old_ones_are_forgotten() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut coalescer = Coalescer::default();
        assert_eq!(coalescer.request("bob", at(0), WINDOW), Decision::Now);
        assert_eq!(coalescer.request("alice", at(0), WINDOW), Decision::Now);
        assert_eq!(coalescer.take_due(at(0)), ["alice", "bob"]);
        assert_eq!(coalescer.request("bob", at(100), WINDOW), Decision::At(at(2000)));
        // alice's window is not bob's
        assert_eq!(coalescer.take_due(at(100)), Vec::<String>::new());
        coalescer.forget_old(at(3000), WINDOW);
        // bob still has a send due, alice is forgotten
        assert_eq!(coalescer.users.len(), 1);
        assert_eq!(coalescer.take_due(at(3000)), ["bob"]);
        coalescer.forget_old(at(6000), WINDOW);
        assert!(coalescer.users.is_empty());
    }
}
