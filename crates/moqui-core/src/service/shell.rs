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

use std::collections::{BTreeMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::lock;

pub use super::sends::would_deliver;
use super::sends::Sends;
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

/// `publish#ShellCounts`: send each user of `userIdList` their counts on the `shellCounts` topic, at most once per user
/// in a window ([`Sends`]). In a transaction the request waits for the commit, so the counts read what the caller
/// wrote, and a rollback sends nothing. It returns at once. Refused by the read fence, and nothing in a sim, as
/// `push#Signal`.
fn publish_shell_counts(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let users = user_ids(parameters.get("userIdList"));
    super::sends::request_after_commit(facade, sends, users, true, COUNTS_TOPIC)?;
    Ok(BTreeMap::new())
}

/// The factory's sends of counts, a user each.
fn sends(factory: &ExecutionContextFactory) -> Arc<Sends> {
    struct CountSends(Arc<Sends>);
    let kept = factory.extension(|_| CountSends(Arc::new(Sends::new("moqui-shell-counts", send_counts))));
    Arc::clone(&kept.0)
}

/// A shorter window, for tests of the sends.
#[cfg(test)]
pub(crate) fn set_window(factory: &ExecutionContextFactory, window: std::time::Duration) {
    sends(factory).set_window(window);
}

/// Send one user's counts, in an execution context of its own with authorization disabled, as internal work. A user
/// with no counts gets nothing; a failure is logged.
fn send_counts(factory: &Arc<ExecutionContextFactory>, user_id: &str) {
    let _cleanup = super::pool::WorkCleanup::new(Some(Arc::clone(factory)));
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<(), Error> {
        let ctx = factory.new_context();
        // a framework thread (Sends): leaving runs none of an inline factory's queued work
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
