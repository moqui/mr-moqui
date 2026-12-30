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

//! Where the entity facade reaches the execution context (plans/archive/Crate-Split.md). The framework above submits
//! one [`EntityHooks`]; with none linked, each function here answers as code outside an entered context sees it: no
//! user, no authorization, no scripts, ECA rules not run, the clock for the effective time.

use std::any::Any;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use moqui_db::model::EntityDefinition;
use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{Converted, Value};

use crate::entity::load_feed::{DataFileService, EcaRule};
use crate::entity::{EntityFacade, EntityValue, FieldMap};
use crate::error::Error;

/// Submit the framework's [`EntityHooks`]; moqui-core does, once.
pub use inventory::submit;

/// A guard the framework hands back; dropping it undoes what it did (a disabled authorization check).
pub type Guard = Box<dyn Any>;

/// One SQL statement's span and duration, from [`trace_statement`] until [`StatementTrace::finish`].
pub trait StatementTrace {
    /// The statement ended, with `error` when it failed.
    fn finish(self: Box<Self>, error: Option<&str>);
}

/// One transaction's span and duration (the `AT_TRANSACTION` artifact type), from [`trace_transaction`] when a frame
/// begins until [`TransactionTrace::finish`] when it ends.
pub trait TransactionTrace {
    /// The transaction ended: `committed`, or rolled back; `attributes` are what it did (its cache mode, its waited round
    /// trips, the transaction cache's counts).
    fn finish(self: Box<Self>, committed: bool, attributes: Vec<(&'static str, Value)>);

    /// Whether [`Self::finish`] keeps more than the cache mode, so the rest are worth making.
    fn wants_attributes(&self) -> bool {
        true
    }
}

/// What a statement runs for, from the artifact stack: the entity of the `AT_ENTITY` frame on top, when the statement
/// is an entity operation's, and the first artifact below it that is not an entity (a screen, service or REST path),
/// as Java's query stats take the parent of the top frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatementArtifact {
    pub entity: Option<String>,
    pub artifact: Option<String>,
}

/// A field an update changes: its name, what the row holds and what the update sets.
pub type FieldChange<'a> = (&'a str, &'a Value, &'a Value);

/// The user's entity filters a write is held to ([`EntityHooks::write_filter`]).
#[derive(Clone, Debug)]
pub struct WriteFilters {
    /// The condition of each filter that applies, as a find has it, with the filter's id. The row must meet them all.
    pub conditions: Vec<(String, Condition)>,
    /// A write outside them is refused; else it is logged and goes on.
    pub refuse: bool,
}

/// Which row of a write is held to the user's entity filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteCheck {
    /// The stored row an update or a delete changes.
    Before,
    /// The stored row of an update whose own read, filtered as any find, did not find it.
    Unread,
    /// The row as a create or an update leaves it.
    After,
}

impl WriteCheck {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::Unread => "unread",
            Self::After => "after",
        }
    }
}

/// A write of a row outside the user's entity filters.
#[derive(Clone, Copy, Debug)]
pub struct OutsideWrite<'a> {
    pub entity_name: &'a str,
    pub operation: &'a str,
    pub check: WriteCheck,
    /// The filters the row does not meet, by id.
    pub outside: &'a [&'a (String, Condition)],
    /// The row's values, of every field at hand.
    pub row: &'a FieldMap,
}

/// What the entity facade calls in the framework. Every entry answers for the context entered on this thread.
// The entries spell out their signatures, which aliases would only hide.
#[allow(clippy::type_complexity)]
pub struct EntityHooks {
    // ambient
    /// An execution context is entered on this thread.
    pub entered: fn() -> bool,
    /// The facade of the entered context's factory.
    pub current_facade: fn() -> Option<EntityFacade>,
    /// The entered context's effective time, epoch millis, when it has one.
    pub effective_millis: fn() -> Option<i64>,
    pub user_id: fn() -> Option<String>,
    pub visit_id: fn() -> Option<String>,
    /// The agent the entered context works for.
    pub agent_id: fn() -> Option<String>,
    /// Who a write is by, for the screens that show the record: the user, the browser tab and the co-edited document.
    pub origin: fn() -> crate::entity::watch::Origin,
    /// The user is in the group.
    pub in_group: fn(&str) -> Result<bool, Error>,
    /// The user holds the permission.
    pub has_permission: fn(&str) -> Result<bool, Error>,
    /// The user acts by a credential made for one purpose (an app password, an access token, a key for one service).
    pub narrow_credential: fn() -> bool,
    /// No text goes to an embedding model outside this server now, whatever a profile allows (an account whose words are
    /// kept from such models).
    pub outside_embedding_refused: fn(&EntityFacade) -> bool,
    /// The user's locale (`ec.user.locale`).
    pub locale: fn() -> String,
    /// The user's time zone, else the server's.
    pub time_zone: fn() -> TimeZone,
    pub entity_eca_disabled: fn() -> bool,
    /// An attribute of an element of the factory's conf, `${}` expanded.
    pub conf_setting: fn(&str, &str) -> String,
    /// The file of a component or runtime location.
    pub locate: fn(&str) -> Result<PathBuf, Error>,
    pub add_message: fn(String),
    pub add_error: fn(String),
    /// An error a caught failure of `kind` makes (`ec.message` `add_failure`): a fault unless the kind is a refusal's.
    pub add_failure: fn(String, crate::error::ErrorKind),
    /// A validation error for a field (name, message), as `ec.message.addValidationError` with no form or service.
    pub add_validation_error: fn(&str, String),
    pub message_errors: fn() -> Vec<String>,
    /// Take the message errors as one text, clearing them.
    pub take_errors: fn() -> Option<String>,
    /// A find that requires search parameters had none (`_entityListNoSearchParms`).
    pub note_no_search_params: fn(),
    // authorization
    pub authz_disabled: fn() -> bool,
    pub disable_authz: fn() -> Option<Guard>,
    /// Push an `AT_ENTITY` frame (name, action, whether it needs an allow, hit sub type, and what an update changes where
    /// [`Self::judges_update`] asks for it); `None` with no context.
    pub push_entity: fn(&str, &str, bool, &str, &[FieldChange<'_>]) -> Option<Result<(), Error>>,
    /// Whether [`Self::push_entity`] goes by what an update of the entity changes now, so the update reads its row.
    pub judges_update: fn(&str) -> bool,
    /// Whether an `AT_ENTITY` frame (name, action, whether it needs an allow) would be allowed, and by a record whose
    /// filters hold no write of the entity, without pushing it or counting a hit: a write that needs no row read to
    /// decide it. `None` with no context.
    pub entity_permitted: fn(&str, &str, bool) -> Option<Result<bool, Error>>,
    pub pop_artifact: fn(),
    /// Set the hit sub type of the frame on top.
    pub set_hit_detail: fn(&str),
    pub stack_names: fn() -> String,
    pub entity_filters: fn(&str, Option<Condition>) -> Option<Condition>,
    /// Whether [`Self::entity_filters`] may change a find of the entity now, which evaluates the filters' expressions;
    /// false when it returns the condition as given.
    pub entity_filters_apply: fn(&str) -> bool,
    pub view_filters: fn(&EntityDefinition, Option<Condition>) -> Option<Condition>,
    /// The conditions of [`Self::entity_filters`] a write of the entity is held to, by the record that authorized the
    /// frame on top of the stack; `None` when none of its filters names the entity, or writes are not held to them.
    pub write_filter: fn(&str) -> Option<WriteFilters>,
    /// A write outside [`Self::write_filter`]: admitted when the write maps of the filters it is outside of allow the
    /// row as written, else logged, or logged and the error that refuses it, as the conf says.
    pub outside_write: fn(&OutsideWrite<'_>) -> Result<(), Error>,
    /// An entity changed (its full name), for the authorization cache: written here, or invalidated by a cluster peer;
    /// `None` is every entity, a whole-cache clear. See `entity::cache::note_changed`.
    pub note_write: fn(Option<&str>),
    // scripts
    pub push_frame: fn(),
    pub pop_frame: fn(),
    pub set_name: fn(&str, Value) -> Result<(), Error>,
    pub eval: fn(&str) -> Result<Value, Error>,
    pub expand: fn(&str) -> Result<String, Error>,
    pub context_value: fn(&str) -> Option<Value>,
    /// The fields of a map or a script's entity value.
    pub value_map: fn(&Value) -> Option<moqui_lib::object::ValueMap>,
    pub value_items: fn(&Value) -> Option<Vec<Value>>,
    // services
    /// Call a service, with authorization off when asked.
    pub call: fn(&str, &BTreeMap<String, Value>, bool) -> Result<BTreeMap<String, Value>, Error>,
    pub store_entity: fn(&EntityFacade, &str, &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, LibError>,
    /// Run the matched entity ECA rules of one phase. The last argument is the fields the write's caller set, when an
    /// update filled in others from the stored row (`EntityValue::is_field_given`); `None` when it set each one.
    pub run_eca: fn(
        &EntityFacade,
        &str,
        &str,
        bool,
        &[std::sync::Arc<EcaRule>],
        &mut FieldMap,
        Option<&EntityValue>,
        Option<&std::collections::BTreeSet<std::sync::Arc<str>>>,
    ) -> Result<(), LibError>,
    pub run_data_file_service: fn(&EntityFacade, &DataFileService) -> Result<(), LibError>,
    pub schedule_feed_receive: fn(&EntityFacade, Vec<String>) -> Result<(), LibError>,
    /// The service a data file names, as Java's `isServiceDefined` takes it.
    pub defined_service_name: fn(&str) -> Option<String>,
    pub registration_failures: fn(&str) -> Vec<String>,
    // observers
    /// Publish a write to the cluster's caches.
    pub cluster_note_write: fn(&EntityFacade, &str, &[String], &FieldMap) -> Result<(), Error>,
    /// Publish the rows one statement wrote, by their primary keys, as one invalidation (a bulk delete's chunk,
    /// plans/archive/High-Level-Review.md HL-033).
    pub cluster_note_writes: fn(&EntityFacade, &str, &[String], &[std::sync::Arc<FieldMap>]) -> Result<(), Error>,
    pub trace_statement: fn(&str) -> Option<Box<dyn StatementTrace>>,
    pub trace_transaction: fn() -> Option<Box<dyn TransactionTrace>>,
    /// The entity and artifact a statement runs for, for the query stats (`entity::query_stats`); only called while
    /// they are on.
    pub artifact_name: fn() -> StatementArtifact,
    /// No other thread returns a connection or fires a deadline (the inline executor).
    pub inline_executor: fn() -> bool,
}
inventory::collect!(EntityHooks);

impl EntityHooks {
    /// No context entered.
    pub const NONE: Self = Self {
        entered: || false,
        current_facade: || None,
        effective_millis: || None,
        user_id: || None,
        visit_id: || None,
        agent_id: || None,
        origin: crate::entity::watch::Origin::default,
        in_group: |_| Ok(false),
        has_permission: |_| Ok(false),
        narrow_credential: || false,
        outside_embedding_refused: |_| false,
        locale: || "en_US".to_string(),
        time_zone: moqui_lib::object::text_time_zone,
        entity_eca_disabled: || false,
        conf_setting: |_, _| String::new(),
        // a file path or `file:` location; the component and classpath roots are the framework's
        locate: |location| {
            let scheme = ["component:", "classpath:", "content:"]
                .iter()
                .any(|scheme| location.starts_with(scheme));
            if scheme || (location.contains("://") && !location.starts_with("file:")) {
                return Err(Error::new(format!("no execution context to locate {location}")));
            }
            crate::resource::file_path(location)
        },
        add_message: |_| {},
        add_error: |_| {},
        add_failure: |_, _| {},
        add_validation_error: |_, _| {},
        message_errors: Vec::new,
        take_errors: || None,
        note_no_search_params: || {},
        authz_disabled: || false,
        disable_authz: || None,
        push_entity: |_, _, _, _, _| None,
        judges_update: |_| false,
        entity_permitted: |_, _, _| None,
        pop_artifact: || {},
        set_hit_detail: |_| {},
        stack_names: String::new,
        entity_filters: |_, condition| condition,
        entity_filters_apply: |_| false,
        view_filters: |_, condition| condition,
        write_filter: |_| None,
        outside_write: |_| Ok(()),
        note_write: |_| {},
        push_frame: || {},
        pop_frame: || {},
        set_name: |_, _| Ok(()),
        eval: |expression| Err(Error::new(format!("no script runtime to evaluate {expression}"))),
        expand: |text| Err(Error::new(format!("no script runtime to expand {text}"))),
        context_value: |_| None,
        value_map: |value| match value {
            Value::Map(entries) => Some(entries.clone()),
            _ => None,
        },
        value_items: |value| match value {
            Value::List(items) => Some(items.clone()),
            _ => None,
        },
        call: |name, _, _| Err(Error::new(format!("no service facade to call {name}"))),
        store_entity: |_, name, _| Err(LibError::new(format!("no service facade to store {name}"))),
        run_eca: |_, _, _, _, _, _, _, _| Ok(()),
        run_data_file_service: |_, service| Err(LibError::new(format!("no service facade to run {}", service.name))),
        schedule_feed_receive: |_, _| Ok(()),
        defined_service_name: |_| None,
        registration_failures: |_| Vec::new(),
        cluster_note_write: |_, _, _, _| Ok(()),
        cluster_note_writes: |_, _, _, _| Ok(()),
        trace_statement: |_| None,
        trace_transaction: || None,
        artifact_name: StatementArtifact::default,
        inline_executor: || false,
    };
}

/// The framework's hooks, else [`EntityHooks::NONE`].
#[must_use]
pub fn get() -> &'static EntityHooks {
    static HOOKS: OnceLock<&'static EntityHooks> = OnceLock::new();
    HOOKS.get_or_init(|| {
        let mut entries = inventory::iter::<EntityHooks>.into_iter();
        let first = entries.next();
        if entries.next().is_some() {
            tracing::error!("more than one framework submitted EntityHooks; using the first");
        }
        first.unwrap_or(&EntityHooks::NONE)
    })
}

pub fn entered() -> bool {
    (get().entered)()
}

/// The clock, epoch millis.
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

/// Java's `ec.user.nowTimestamp` as epoch millis: the entered context's effective time, or the clock.
pub fn now_effective_millis() -> i64 {
    (get().effective_millis)().unwrap_or_else(now_given)
}

/// The clock, epoch millis, for what goes by the time now: a filter that is made with it goes on with the clock while a page
/// is open ([`crate::entity::watch::grounds::gave_now`]).
pub fn now_given() -> i64 {
    let now = now_millis();
    crate::entity::watch::grounds::gave_now(now);
    now
}

/// A `Timestamp` value of epoch `millis`.
pub fn stamp_value(millis: i64) -> Value {
    moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value
}

/// Java's `ec.user.nowTimestamp`.
pub fn now_effective_value() -> Value {
    stamp_value(now_effective_millis())
}

/// `moqui_lib::object::basic_convert`, with timestamp text in the user's time zone and number text in the user's
/// locale. Java's `FieldInfo.convertFromString` reads number text with `ec.l10n.parseNumber`, so a form's `60,000`
/// (the grouped value a numeric text-line shows, posted back unchanged) is 60000, not text the database refuses
/// (plans/ui-review-system-ai-integrations.md AI-UI-006). Text that is not a number is left as it is.
pub fn basic_convert(value: &Value, java_type: &str) -> Converted {
    if is_timestamp_text(value, java_type) {
        return moqui_lib::object::basic_convert_in(value, java_type, &(get().time_zone)());
    }
    let converted = moqui_lib::object::basic_convert(value, java_type);
    match value {
        Value::String(text) if !converted.changed && is_number_type(java_type) => {
            locale_number(text, java_type).unwrap_or(converted)
        }
        _ => converted,
    }
}

/// Number text as the user's locale writes it, as `java_type`, as Java takes the type's value of the BigDecimal
/// `parseNumber` gives (`1,800.0` is 1800 for a Long).
fn locale_number(text: &str, java_type: &str) -> Option<Converted> {
    let decimal = moqui_lib::format::parse_decimal(text, &(get().locale)())?;
    let value = moqui_lib::object::convert_checked(&Value::Decimal(decimal), java_type)?;
    Some(Converted { value, changed: true })
}

/// Number text of a form as `java_type`, read as the user's locale writes it, as a service parameter of that type is:
/// `65.000` is 65000 where `.` groups, which [`basic_convert`] takes for a program's 65. None for another type, and for
/// text that is not a number.
pub fn typed_number(text: &str, java_type: &str) -> Option<Value> {
    if !is_number_type(java_type) {
        return None;
    }
    locale_number(text, java_type).map(|converted| converted.value)
}

/// Whether `java_type` is one of the number types.
pub fn is_number_type(java_type: &str) -> bool {
    matches!(
        java_type.rsplit('.').next().unwrap_or(java_type),
        "BigDecimal" | "BigInteger" | "Long" | "Integer" | "Double" | "Float" | "long" | "int" | "double" | "float"
    )
}

/// `moqui_lib::object::convert_checked`, with timestamp text in the user's time zone, as [`basic_convert`].
pub fn convert_checked(value: &Value, java_type: &str) -> Option<Value> {
    if is_timestamp_text(value, java_type) {
        moqui_lib::object::convert_checked_in(value, java_type, &(get().time_zone)())
    } else {
        moqui_lib::object::convert_checked(value, java_type)
    }
}

fn is_timestamp_text(value: &Value, java_type: &str) -> bool {
    matches!(value, Value::String(_)) && java_type.rsplit('.').next() == Some("Timestamp")
}

/// The user's time zone, else the server's.
pub fn time_zone() -> TimeZone {
    (get().time_zone)()
}

/// A `resource-facade` attribute of the conf, trimmed; empty with no context or when the conf leaves it out.
pub fn resource_setting(name: &str) -> String {
    (get().conf_setting)("resource-facade", name)
}

/// The scripts' context for one evaluation: names set after [`ScriptFrame::push`] are gone when it drops.
#[must_use = "the frame is popped when the guard drops"]
pub struct ScriptFrame;

impl ScriptFrame {
    pub fn push() -> Self {
        (get().push_frame)();
        Self
    }
}

impl Drop for ScriptFrame {
    fn drop(&mut self) {
        (get().pop_frame)();
    }
}

pub fn set_name(name: &str, value: Value) -> Result<(), Error> {
    (get().set_name)(name, value)
}

pub fn eval(expression: &str) -> Result<Value, Error> {
    (get().eval)(expression)
}

pub fn expand(text: &str) -> Result<String, Error> {
    (get().expand)(text)
}

/// Call a service with its own options: authorization off when `disable_authz`.
pub fn call(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    disable_authz: bool,
) -> Result<BTreeMap<String, Value>, Error> {
    (get().call)(name, parameters, disable_authz)
}

/// The entity and artifact the statement about to run is for.
pub fn artifact_name() -> StatementArtifact {
    (get().artifact_name)()
}

/// [`TransactionTrace`] of a transaction that begins now.
pub fn trace_transaction() -> Option<Box<dyn TransactionTrace>> {
    (get().trace_transaction)()
}

/// [`StatementTrace`] of one statement, inside a trace.
pub fn trace_statement(sql: &str) -> Option<Box<dyn StatementTrace>> {
    (get().trace_statement)(sql)
}

/// The user of this crate's own tests, which have no framework: none, or one of
/// [`crate::testing::json_fields::VIEWERS`].
#[cfg(test)]
pub(crate) mod viewer {
    use std::cell::{Cell, RefCell};

    use super::EntityHooks;
    use crate::entity::watch::Origin;

    thread_local! {
        static USER: Cell<Option<&'static str>> = const { Cell::new(None) };
        static AUTHZ_OFF: Cell<bool> = const { Cell::new(false) };
        static ORIGIN: RefCell<Origin> = RefCell::default();
    }

    /// Run `body` as the request of the tab that `origin` names.
    pub(crate) fn as_writer<T>(origin: Origin, body: impl FnOnce() -> T) -> T {
        ORIGIN.replace(origin);
        let result = body();
        ORIGIN.take();
        result
    }

    /// Run `body` with authorization disabled, as a service does for what its caller may see by its own check.
    pub(crate) fn without_authz<T>(body: impl FnOnce() -> T) -> T {
        AUTHZ_OFF.set(true);
        let result = body();
        AUTHZ_OFF.set(false);
        result
    }

    /// Run `body` as `user`: `member` is in every group, and `admin` in none and administers the custom fields.
    pub(crate) fn as_user<T>(user: &'static str, body: impl FnOnce() -> T) -> T {
        USER.set(Some(user));
        let result = body();
        USER.set(None);
        result
    }

    inventory::submit! {
        EntityHooks {
            user_id: || USER.get().map(str::to_string),
            authz_disabled: || AUTHZ_OFF.get(),
            origin: || ORIGIN.with_borrow(Clone::clone),
            in_group: |_| Ok(USER.get() == Some("member")),
            has_permission: |permission| {
                Ok(USER.get() == Some("admin") && permission == crate::entity::custom_fields::ADMIN_PERMISSION)
            },
            ..EntityHooks::NONE
        }
    }
}
