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

//! What an ETL run and the grid's file source may reach (plans/archive/Tools-Database.md §10, §14.1):
//!
//! - **Files** ([`readable`], [`read_bytes`]): the caller's own uploads under
//!   `dbresource://moqui/database/upload/<userId>/`, the import root `dbresource://moqui/etl/`, and `runtime://import/`;
//!   with `DATABASE_ADMIN` any `dbresource://` location. Never `component://`, `file:`, another `runtime://` place or
//!   another user's uploads. A refusal is one vague error, `Not available`. Bytes sent with the call (`contentBytes`)
//!   need no location.
//! - **`${}` in a location** ([`expand_location`]): plain text substitution of `${date}`, `${yesterday}`, `${now}` and
//!   `${nowMillis}` only.
//! - **Expressions** ([`may_run_scripts`]): the sealed `GROOVY_SHELL_WEB` permission, the "may run scripts" grant, to
//!   save, check or run a mapping that has one, and again when the run evaluates it.
//! - **Entities** ([`refuse_restricted`], [`is_secret_field`]): no identity-admin, secret-config or audit entity as a
//!   source, target or lookup, and no `UserAccount` password field (by name, on any entity) as a target field or a
//!   lookup's match or result field; an entity source's rows leave those fields out.
//! - **The run itself** ([`run_as_user`]): authorization on, as the user, even on a worker or in a ServiceJob, whose
//!   call is made with authorization disabled; the Tools app's authorization for all actions is checked as the user and
//!   pushed as the run's frame, so the run's writes and service calls inherit what they would in the Tools app, and the
//!   security rules (privileged groups, sealed permissions) run.

use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use moqui_core::context::{Authz, ExecutionContext, Tarpit};

/// The caller's uploads: `<root>/<userId>/…`.
pub const UPLOAD_ROOT: &str = "dbresource://moqui/database/upload";
/// Where ETL source files are kept, and the runs' error files.
pub const IMPORT_ROOT: &str = "dbresource://moqui/etl/";
/// The import directory of the runtime.
pub const RUNTIME_IMPORT_ROOT: &str = "runtime://import/";

/// The tokens `${}` takes in a location.
pub const LOCATION_TOKENS: [&str; 4] = ["date", "yesterday", "now", "nowMillis"];

fn current_user() -> Option<String> {
    moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|user| !user.is_empty() && !user.contains('/'))
}

fn is_database_admin() -> bool {
    moqui_core::user::has_permission("DATABASE_ADMIN").unwrap_or(false)
}

/// Whether the current user may read `location`, by the rules above.
#[must_use]
pub fn location_allowed(location: &str) -> bool {
    let location = location.trim();
    if location.is_empty()
        || location.contains('\\')
        || location.contains('%')
        || location.split('/').any(|part| part == ".." || part == ".")
    {
        return false;
    }
    let under = |prefix: &str| location.starts_with(prefix) && location.len() > prefix.len();
    if under(IMPORT_ROOT) || under(RUNTIME_IMPORT_ROOT) {
        return true;
    }
    if under("dbresource://") && is_database_admin() {
        return true;
    }
    current_user().is_some_and(|user| under(&format!("{UPLOAD_ROOT}/{user}/")))
}

/// Refuse a location the current user may not read, with one vague error.
///
/// # Errors
///
/// `Not available` for a location outside the rules.
pub fn readable(location: &str) -> Result<(), Error> {
    if location_allowed(location) {
        Ok(())
    } else {
        tracing::info!(location, "Refused an ETL or grid file location");
        Err(Error::new(crate::NOT_AVAILABLE))
    }
}

/// The bytes at `location`, once [`readable`] allowed it; read as the framework, since the user's own reach to the
/// resource store is what the rules above decide.
///
/// # Errors
///
/// `Not available` for a location outside the rules, or when there is no file there.
pub fn read_bytes(location: &str) -> Result<Vec<u8>, Error> {
    readable(location)?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    super::source::read_location(location)
}

/// The last-modified time of an allowed `location`, as the framework; none when it is not allowed or not there.
#[must_use]
pub fn last_modified(location: &str) -> Option<i64> {
    if !location_allowed(location) {
        return None;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    ExecutionContext::with_current(|ec| ec.factory().resource().stat(location))
        .and_then(Result::ok)
        .flatten()
        .and_then(|stat| stat.last_modified)
}

/// `location` with `${date}` (`2026-11-05`), `${yesterday}`, `${now}` (the time stamp) and `${nowMillis}` replaced
/// as text, in the user's time zone, so a nightly file can be named for its day. Nothing else is expanded.
///
/// # Errors
///
/// Any other `${…}`, or one not closed.
pub fn expand_location(location: &str) -> Result<String, Error> {
    if !location.contains("${") {
        return Ok(location.to_string());
    }
    let now = jiff::ZonedDateTime::now().with_time_zone(moqui_core::l10n::time_zone());
    let date = now.date();
    let yesterday = date.yesterday().unwrap_or(date);
    let value_of = |token: &str| match token {
        "date" => Some(date.to_string()),
        "yesterday" => Some(yesterday.to_string()),
        "now" => Some(to_plain_string(&Value::Timestamp(now.timestamp()))),
        "nowMillis" => Some(now.timestamp().as_millisecond().to_string()),
        _ => None,
    };
    let mut out = String::new();
    let mut rest = location;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            return Err(Error::new("A ${ in the location is not closed"));
        };
        match value_of(&after[..end]) {
            Some(value) => out.push_str(&value),
            None => {
                return Err(Error::new(format!(
                    "A location takes only ${{date}}, ${{yesterday}}, ${{now}} and ${{nowMillis}}, not ${{{}}}",
                    &after[..end]
                )))
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Whether the current user may run scripts: the sealed `GROOVY_SHELL_WEB` permission, which a mapping's
/// `expression` fields need.
#[must_use]
pub fn may_run_scripts() -> bool {
    moqui_core::user::has_permission("GROOVY_SHELL_WEB").unwrap_or(false)
}

/// The error of a mapping with an expression, for a user without [`may_run_scripts`].
pub const SCRIPTS_REFUSED: &str = "An expression in an ETL mapping needs the GROOVY_SHELL_WEB permission";

/// Refuse an identity-admin, secret-config or audit entity (`what` names its use: source, target, lookup).
///
/// # Errors
///
/// An error naming the entity's use.
pub fn refuse_restricted(entity_name: &str, what: &str) -> Result<(), Error> {
    use moqui_core::entity::sensitive;
    // a target is written: the entities only their own services write are refused there too
    let refused = if what == "target" {
        sensitive::is_generic_write_refused(entity_name)
    } else {
        sensitive::is_restricted_generic_entity(entity_name)
    };
    if refused {
        return Err(Error::new(format!("{entity_name} is not available as an ETL {what}")));
    }
    Ok(())
}

/// [`refuse_restricted`] by the entity's definition: a view any of whose members is restricted (`UserGroupMemberUser`),
/// an entity its definition closes to generic access, and as a target one it leaves to its own services.
///
/// # Errors
///
/// An error naming the entity's use.
pub fn refuse_restricted_view(
    facade: &moqui_core::entity::EntityFacade,
    entity_name: &str,
    what: &str,
) -> Result<(), Error> {
    use moqui_core::entity::sensitive;
    if sensitive::is_restricted_entity_or_view(facade, entity_name)
        || (what == "target" && sensitive::is_write_refused(facade, entity_name))
    {
        return Err(Error::new(format!("{entity_name} is not available as an ETL {what}")));
    }
    Ok(())
}

/// An identity field of `UserAccount` (`username`, `emailAddress`, `disabled` and the rest) when `entity_name` is
/// `UserAccount` by full name, short name or alias: an ETL target that may update an account does not take one, or an
/// ADMIN would point another account's email at their own mailbox and take it by a reset (plans/archive/Security-Review.md
/// SEC-TLS-81).
#[must_use]
pub fn is_account_identity(entity_name: &str, field: &str) -> bool {
    use moqui_core::entity::sensitive;
    (sensitive::is_user_account_entity(entity_name) || entity_name == "UserAccount")
        && sensitive::USER_ACCOUNT_IDENTITY_FIELDS.contains(&field)
}

/// A `UserAccount` password field, by name, on any entity.
#[must_use]
pub fn is_secret_field(name: &str) -> bool {
    moqui_core::entity::sensitive::USER_ACCOUNT_SECRET_FIELDS.contains(&name)
}

/// The fields of `entity_name` that are a `UserAccount` password field by name or by origin: a view's alias that
/// renames one.
#[must_use]
pub fn secret_fields_of(facade: &moqui_core::entity::EntityFacade, entity_name: &str) -> Vec<String> {
    moqui_core::entity::sensitive::secret_fields(facade, entity_name)
}

/// The fields of `entity_name` an ETL mapping never reads: no source row holds one, and no lookup, nor a source
/// condition, matches on one or answers it. They are the password fields, by name or by origin ([`secret_fields_of`]),
/// and the encrypted fields, which the entity facade decrypts as it reads them, unless the user holds the sealed
/// `ADMIN_BACKUP_DOWNLOAD`, as an export (plans/archive/Security-Review-Medium.md SEC-TLS-89), and the custom fields the
/// user may not see, of which a source row's `customFields` has only the others.
#[must_use]
pub fn hidden_fields_of(facade: &moqui_core::entity::EntityFacade, entity_name: &str) -> HiddenFields {
    use moqui_core::entity::sensitive;
    let access = sensitive::generic_access(facade, entity_name);
    let mut names: Vec<String> = sensitive::USER_ACCOUNT_SECRET_FIELDS
        .iter()
        .map(|name| (*name).to_string())
        .chain(access.secret)
        .collect();
    if !may_read_encrypted() {
        names.extend(access.encrypted);
    }
    HiddenFields {
        names,
        custom: access.custom,
    }
}

/// The fields of an entity no mapping reads ([`hidden_fields_of`]).
pub struct HiddenFields {
    names: Vec<String>,
    custom: moqui_core::entity::custom_fields::CustomFieldLimits,
}

impl HiddenFields {
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.names.iter().any(|hidden| hidden == name) || self.custom.hides(name)
    }

    /// Whether `name` holds all of a record's custom fields, a view's alias of them among them.
    #[must_use]
    pub fn is_custom_fields(&self, name: &str) -> bool {
        self.custom.document(name).is_some()
    }

    /// The condition on a source's or a lookup's find that leaves out what the user does not see: the audit log's changes
    /// of custom fields limited to others.
    #[must_use]
    pub fn condition(&self) -> Option<moqui_core::entity::Condition> {
        self.custom.audit_condition()
    }

    /// The value of `name` for a source row, or `None` for a field left out.
    #[must_use]
    pub fn shown(&self, name: &str, value: &Value) -> Option<Value> {
        (!self.contains(name)).then(|| self.custom.limit(name, value.clone()))
    }
}

/// Whether the current user holds the sealed `ADMIN_BACKUP_DOWNLOAD`, which a full export needs too: an ETL source or
/// lookup then reads encrypted fields in clear.
#[must_use]
pub fn may_read_encrypted() -> bool {
    moqui_core::user::has_permission("ADMIN_BACKUP_DOWNLOAD").unwrap_or(false)
}

/// The service target's verb and noun, and whether it is an entity-auto service (`verb#Entity`, no path), of the
/// service that a call of `name` runs, however it is written ([`moqui_core::service::call::whole_name`]).
#[must_use]
pub fn service_target_parts(name: &str) -> (String, String, bool) {
    let name = moqui_core::service::call::whole_name(name);
    let Some((path_verb, noun)) = name.split_once('#') else {
        return (String::new(), name, false);
    };
    let verb = path_verb.rsplit('.').next().unwrap_or(path_verb).to_string();
    (verb, noun.to_string(), !path_verb.contains('.'))
}

/// While alive, the run is the user's: authorization required, and the Tools app's frame (all actions) on the stack.
pub struct UserRun {
    _required: Option<moqui_core::context::AuthzScope>,
    pushed: bool,
}

impl Drop for UserRun {
    fn drop(&mut self) {
        if self.pushed {
            let popped = ExecutionContext::with_current(ExecutionContext::pop);
            if let Some(Err(err)) = popped {
                tracing::warn!(error = %err, "Could not pop the ETL run's Tools frame");
            }
        }
    }
}

/// Make the rest of the call the current user's own, with authorization on (see the module): the Tools app's
/// authorization for all actions checked as the user and pushed. With no context entered (a unit test) nothing is
/// checked.
///
/// # Errors
///
/// The refusal of a user the Tools app does not authorize for all actions.
pub fn run_as_user() -> Result<UserRun, Error> {
    if !ExecutionContext::is_entered() {
        return Ok(UserRun {
            _required: None,
            pushed: false,
        });
    }
    let required = ExecutionContext::with_current(ExecutionContext::require_authz);
    let pushed = ExecutionContext::with_current(|ec| {
        ec.push_checked(
            "AT_XML_SCREEN",
            crate::service::TOOLS_SCREEN,
            "all",
            Authz::Required,
            Tarpit::Skip,
            None,
        )
    })
    .unwrap_or(Ok(()));
    match pushed {
        Ok(()) => Ok(UserRun {
            _required: required,
            pushed: true,
        }),
        Err(err) => {
            tracing::info!(error = %err, "Refused an ETL run");
            Err(Error::new(
                "An ETL run needs authorization for all actions on the Tools app",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_location_expands_only_its_date_tokens() {
        let expanded = expand_location("dbresource://moqui/etl/in-${date}.csv").unwrap();
        assert!(expanded.starts_with("dbresource://moqui/etl/in-20"), "{expanded}");
        assert!(!expanded.contains("${"));
        assert!(expand_location("x/${nowMillis}").unwrap()[2..].parse::<i64>().is_ok());
        assert_eq!(expand_location("plain").unwrap(), "plain");
        for refused in ["x/${ec.user.userId}", "x/${date", "x/${1+1}"] {
            assert!(expand_location(refused).is_err(), "{refused}");
        }
    }

    /// A target's parts are those of the service its call runs, in each way a service name is written.
    #[test]
    fn a_service_target_is_read_as_the_service_it_runs() {
        let uom = ("store".to_string(), "moqui.basic.Uom".to_string(), true);
        for name in ["store#moqui.basic.Uom", "store-moqui.basic.Uom"] {
            assert_eq!(service_target_parts(name), uom, "{name}");
        }
        let person = ("create".to_string(), "Person".to_string(), false);
        for name in [
            "mantle.party.PartyServices.create#Person",
            "mantle.party.PartyServices.create-Person",
        ] {
            assert_eq!(service_target_parts(name), person, "{name}");
        }
    }

    #[test]
    fn only_the_import_places_are_readable_without_a_user() {
        for allowed in ["dbresource://moqui/etl/in.csv", "runtime://import/a/b.xlsx"] {
            assert!(location_allowed(allowed), "{allowed}");
        }
        for refused in [
            "component://tools/screen/Tools.xml",
            "runtime://conf/MoquiDevConf.xml",
            "file:/etc/passwd",
            "dbresource://moqui/database/upload/other/1/a.csv",
            "dbresource://moqui/etl/../database/upload/other/a.csv",
            "dbresource://moqui/etl/",
            "runtime://import/%2e%2e/conf/x",
        ] {
            assert!(!location_allowed(refused), "{refused}");
        }
    }
}
