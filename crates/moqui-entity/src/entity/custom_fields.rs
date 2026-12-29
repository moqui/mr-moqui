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

//! The custom fields defined for an entity (docs/data/Custom-Fields.md, Definitions): the `moqui.entity.CustomField`
//! rows read once and kept until one changes, and which of them the current user may see and change. The values are in
//! the record's `customFields` ([`moqui_db::json_field`]).

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use moqui_db::json_field::{JsonKey, CUSTOM_FIELDS};
use moqui_db::model::{AliasExpr, ComplexAlias, EntityDefinition};
use moqui_db::sql::Condition;
use moqui_lib::object::{basic_convert, is_empty, to_plain_string, Value};

use super::{EntityFacade, EntityValue};
use crate::error::Error;
use crate::hooks;

pub const DEFINITION: &str = "moqui.entity.CustomField";
const OPTION: &str = "moqui.entity.CustomFieldOption";
const SCREEN: &str = "moqui.entity.CustomFieldScreen";
const RECORD_TYPE: &str = "moqui.entity.CustomFieldRecordType";
const USER_GROUP: &str = "moqui.entity.CustomFieldUserGroup";
const AUDIT_LOG: &str = "moqui.entity.EntityAuditLog";
const AUDIT_ENTITY_NAME: &str = "changedEntityName";
const AUDIT_FIELD_NAME: &str = "changedFieldName";
const AUDIT_VALUES: [&str; 2] = ["oldValueText", "newValueText"];

/// The permission to define any custom field, and, but by a narrow credential, to see the values of every one: of a field
/// limited to groups the user is not in, and of a key no definition names.
pub const ADMIN_PERMISSION: &str = "CUSTOM_FIELD_ADMIN";

/// A view of views deeper than this is not followed: its aliases of a json field are left out.
const MAX_VIEW_DEPTH: u32 = 8;
/// How many undefined keys are named in the log before no more are.
const NOTED_KEYS: usize = 1000;

/// Whether a write of `full_name` changes a definition.
pub(crate) fn is_definition(full_name: &str) -> bool {
    full_name
        .strip_prefix(DEFINITION)
        .is_some_and(|rest| matches!(rest, "" | "Option" | "Screen" | "RecordType" | "UserGroup"))
}

/// What the values of a custom field are: the `CustomFieldType` enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomFieldType {
    Text,
    LongText,
    Integer,
    Decimal,
    Date,
    DateTime,
    YesNo,
    Choice,
    Choices,
    User,
    Party,
    Link,
}

impl CustomFieldType {
    const ALL: [(Self, &'static str, &'static str); 12] = [
        (Self::Text, "CftText", "text-medium"),
        (Self::LongText, "CftLongText", "text-very-long"),
        (Self::Integer, "CftInteger", "number-integer"),
        (Self::Decimal, "CftDecimal", "number-decimal"),
        (Self::Date, "CftDate", "date"),
        (Self::DateTime, "CftDateTime", "date-time"),
        (Self::YesNo, "CftYesNo", "text-indicator"),
        (Self::Choice, "CftChoice", "id"),
        (Self::Choices, "CftChoices", "id"),
        (Self::User, "CftUser", "id"),
        (Self::Party, "CftParty", "id"),
        (Self::Link, "CftLink", "text-long"),
    ];

    #[must_use]
    pub fn from_enum_id(enum_id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, id, _)| *id == enum_id)
            .map(|(kind, _, _)| *kind)
    }

    #[must_use]
    pub fn enum_id(self) -> &'static str {
        self.row().1
    }

    /// The field type its key is written and compared as (`customFields.weight:number-decimal`).
    #[must_use]
    pub fn key_type(self) -> &'static str {
        self.row().2
    }

    fn row(self) -> &'static (Self, &'static str, &'static str) {
        // the list has every type
        Self::ALL
            .iter()
            .find(|(kind, _, _)| *kind == self)
            .unwrap_or(&Self::ALL[0])
    }
}

/// A value a list field takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomFieldOption {
    pub value: String,
    pub label: String,
    thru_millis: Option<i64>,
}

impl CustomFieldOption {
    /// Whether it is no longer offered. A record that has it still shows its label.
    #[must_use]
    pub fn ended(&self) -> bool {
        is_past(self.thru_millis)
    }
}

/// One definition, with its options, screens, record types and groups.
#[derive(Clone, Debug)]
pub struct CustomField {
    pub id: String,
    pub key: String,
    pub label: String,
    pub help: Option<String>,
    pub field_type: CustomFieldType,
    pub required: bool,
    pub default_value: Option<String>,
    pub min_value: Option<String>,
    pub max_value: Option<String>,
    pub max_length: Option<usize>,
    pub show_in_list: bool,
    pub is_filter: bool,
    pub is_indexed: bool,
    /// In order.
    pub options: Vec<CustomFieldOption>,
    /// The paths under the apps root it is shown on; none is wherever the entity's custom fields are.
    pub screens: Vec<String>,
    /// The entity's field `record_types` are values of.
    pub type_field_name: Option<String>,
    /// The types of record it is for; none is every record.
    pub record_types: Vec<String>,
    sequence_num: i64,
    /// Only `groups` see it, and nobody when there are none.
    limited: bool,
    /// Each group that sees it, and whether it may change it.
    groups: Vec<(String, bool)>,
    thru_millis: Option<i64>,
}

impl CustomField {
    /// `customFields.weight`: its name in forms, finds and rows.
    #[must_use]
    pub fn name(&self) -> String {
        moqui_db::json_field::key_name(CUSTOM_FIELDS, &self.key)
    }

    /// `customFields.weight:number-decimal`: the name with the type it is written and compared as.
    #[must_use]
    pub fn typed_name(&self) -> String {
        format!("{CUSTOM_FIELDS}.{}:{}", self.key, self.field_type.key_type())
    }

    /// Whether it is no longer on forms and lists. Its values stay, and so do its limits.
    #[must_use]
    pub fn ended(&self) -> bool {
        is_past(self.thru_millis)
    }

    /// Whether it is shown on the screen at `path` under the apps root.
    #[must_use]
    pub fn on_screen(&self, path: &str) -> bool {
        self.screens.is_empty() || self.screens.iter().any(|screen| screen == path)
    }

    /// Whether it is for a record whose [`Self::type_field_name`] is `value`.
    #[must_use]
    pub fn for_type(&self, value: &str) -> bool {
        self.type_field_name.is_none() || self.record_types.is_empty() || self.record_types.iter().any(|t| t == value)
    }

    /// What `viewer` may do with the values of the field. An administrator of the fields sees those of a limited one
    /// without being in a group, and changes them only as a member of one that may.
    fn grant(&self, viewer: &Viewer<'_>) -> Grant {
        if !self.limited {
            return Grant::Change;
        }
        if !viewer.signed_in {
            return Grant::None;
        }
        let mut grant = Grant::None;
        for (group, may_change) in &self.groups {
            if grant < Grant::Change && (viewer.in_group)(group) {
                grant = grant.max(if *may_change { Grant::Change } else { Grant::See });
            }
        }
        if grant == Grant::None && (viewer.administers)() {
            grant = Grant::See;
        }
        grant
    }
}

fn is_past(millis: Option<i64>) -> bool {
    millis.is_some_and(|thru| thru <= hooks::now_effective_millis())
}

/// The definitions of one entity, ended ones too, in the order they are shown.
#[derive(Debug, Default)]
pub struct CustomFields {
    pub entity_name: String,
    pub fields: Vec<CustomField>,
}

impl CustomFields {
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&CustomField> {
        self.fields.iter().find(|field| field.key == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Grant {
    None,
    See,
    Change,
}

/// Who asks: the current user.
struct Viewer<'a> {
    signed_in: bool,
    in_group: &'a dyn Fn(&str) -> bool,
    /// Whether they see the values of every field ([`administers`]).
    administers: &'a dyn Fn() -> bool,
}

/// Every definition, as read at a generation.
#[derive(Default)]
struct Kept {
    /// [`super::cache::custom_field_generation`] when they were read; `None` before they are.
    generation: Option<u64>,
    by_entity: Arc<ByEntity>,
}

/// The definitions by the full name of their entity.
type ByEntity = HashMap<String, Arc<CustomFields>>;

/// The entities and undefined keys named in the log.
#[derive(Default)]
struct Noted(HashSet<(String, String)>);

/// The definitions of the entity `full_name`, or `None` when it has none. They are read once, all of them, and kept
/// until a definition changes, here or on a cluster peer.
///
/// # Errors
///
/// Returns an error when the definitions cannot be read.
pub fn custom_fields(facade: &EntityFacade, full_name: &str) -> Result<Option<Arc<CustomFields>>, Error> {
    Ok(definitions(facade)?.get(full_name).cloned())
}

fn definitions(facade: &EntityFacade) -> Result<Arc<ByEntity>, Error> {
    let generation = super::cache::custom_field_generation(facade);
    let kept = facade.with_slot_read(Kept::default, |kept| {
        (kept.generation == Some(generation)).then(|| Arc::clone(&kept.by_entity))
    });
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let by_entity = Arc::new(load(facade)?);
    // what a sim changed is its own
    if super::cache::sim_entered() {
        return Ok(by_entity);
    }
    facade.with_slot(Kept::default, |kept| {
        kept.generation = Some(generation);
        kept.by_entity = Arc::clone(&by_entity);
    });
    Ok(by_entity)
}

fn load(facade: &EntityFacade) -> Result<ByEntity, Error> {
    let rows = |entity: &str| facade.find(entity)?.disable_authz().use_cache(false).list();
    let mut by_entity: HashMap<String, CustomFields> = HashMap::new();
    let definitions = rows(DEFINITION)?;
    if definitions.iter().next().is_none() {
        return Ok(HashMap::new());
    }
    let mut options = of_field(rows(OPTION)?.iter().filter_map(|row| {
        let value = text(row, "optionValue")?;
        let order = number(row, "sequenceNum").unwrap_or(i64::MAX);
        let option = CustomFieldOption {
            label: text(row, "label").unwrap_or_else(|| value.clone()),
            value,
            thru_millis: millis(row, "thruDate"),
        };
        Some((text(row, "customFieldId")?, (order, option)))
    }));
    let mut screens = of_field(texts(&rows(SCREEN)?, "screenPath"));
    let mut record_types = of_field(texts(&rows(RECORD_TYPE)?, "typeValue"));
    let mut groups = of_field(rows(USER_GROUP)?.iter().filter_map(|row| {
        Some((
            text(row, "customFieldId")?,
            (text(row, "userGroupId")?, flag(row, "mayChange")),
        ))
    }));
    for row in definitions.iter() {
        let (Some(id), Some(entity_name), Some(key)) = (
            text(row, "customFieldId"),
            text(row, "entityName"),
            text(row, "fieldKey"),
        ) else {
            continue;
        };
        // a key is written into SQL and into the forms' scripts: whoever wrote the row, nothing else is one
        if !moqui_db::json_field::is_key(&key) {
            tracing::error!("custom field {id} of {entity_name} is left out: {key:?} is not a key of a json field");
            continue;
        }
        let type_id = text(row, "fieldTypeEnumId").unwrap_or_default();
        let field_type = CustomFieldType::from_enum_id(&type_id).unwrap_or_else(|| {
            tracing::error!("custom field {id} ({entity_name} {key}) has the unknown type {type_id:?}: read as text");
            CustomFieldType::Text
        });
        let mut options = options.remove(&id).unwrap_or_default();
        options.sort_by(|(left, a), (right, b)| (left, &a.label).cmp(&(right, &b.label)));
        let of_entity = by_entity.entry(entity_name.clone()).or_insert_with(|| CustomFields {
            entity_name,
            fields: Vec::new(),
        });
        of_entity.fields.push(CustomField {
            label: text(row, "label").unwrap_or_else(|| key.clone()),
            key,
            help: text(row, "help"),
            field_type,
            required: flag(row, "isRequired"),
            default_value: text(row, "defaultValue"),
            min_value: text(row, "minValue"),
            max_value: text(row, "maxValue"),
            max_length: number(row, "maxLength").and_then(|length| usize::try_from(length).ok()),
            show_in_list: flag(row, "showInList"),
            is_filter: flag(row, "isFilter"),
            is_indexed: flag(row, "isIndexed"),
            options: options.into_iter().map(|(_, option)| option).collect(),
            screens: screens.remove(&id).unwrap_or_default(),
            type_field_name: text(row, "typeFieldName"),
            record_types: record_types.remove(&id).unwrap_or_default(),
            sequence_num: number(row, "sequenceNum").unwrap_or(i64::MAX),
            limited: flag(row, "limitToGroups"),
            groups: groups.remove(&id).unwrap_or_default(),
            thru_millis: millis(row, "thruDate"),
            id,
        });
    }
    Ok(by_entity
        .into_iter()
        .map(|(name, mut fields)| {
            fields
                .fields
                .sort_by(|a, b| (a.sequence_num, &a.label, &a.key).cmp(&(b.sequence_num, &b.label, &b.key)));
            (name, Arc::new(fields))
        })
        .collect())
}

/// Rows by the id of their field.
fn of_field<T>(rows: impl Iterator<Item = (String, T)>) -> HashMap<String, Vec<T>> {
    let mut out: HashMap<String, Vec<T>> = HashMap::new();
    for (id, row) in rows {
        out.entry(id).or_default().push(row);
    }
    out
}

fn texts<'a>(rows: &'a super::EntityList, name: &'a str) -> impl Iterator<Item = (String, String)> + 'a {
    rows.iter()
        .filter_map(move |row| Some((text(row, "customFieldId")?, text(row, name)?)))
}

fn text(row: &EntityValue, name: &str) -> Option<String> {
    row.get(name).map(to_plain_string).filter(|text| !text.is_empty())
}

fn flag(row: &EntityValue, name: &str) -> bool {
    text(row, name).as_deref() == Some("Y")
}

fn number(row: &EntityValue, name: &str) -> Option<i64> {
    text(row, name)?.parse().ok()
}

fn millis(row: &EntityValue, name: &str) -> Option<i64> {
    match basic_convert(row.get(name)?, "Timestamp").value {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        _ => None,
    }
}

/// Whether `field` of the entity `entity_name`, a key of its `customFields` with a type or not, or the whole of them, has
/// values only some groups see: what a copy for every reader (a data document, its search index) leaves out. An old or a
/// new value of the audit log is one while any entity has a limited field.
///
/// # Errors
///
/// Returns an error when the definitions cannot be read.
pub fn is_limited(facade: &EntityFacade, entity_name: &str, field: &str) -> Result<bool, Error> {
    let (name, key) = JsonKey::split(field).map_or((field, None), |(name, rest)| (name, Some(bare_key(rest))));
    if name != CUSTOM_FIELDS {
        let audited = audit_names(facade, entity_name, 0).is_some_and(|names| names.values.iter().any(|of| of == name));
        return Ok(audited && has_limited(&*definitions(facade)?));
    }
    let full_name = facade.with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))?;
    Ok(custom_fields(facade, &full_name)?.is_some_and(|defined| {
        defined
            .fields
            .iter()
            .any(|field| field.limited && key.is_none_or(|key| key == field.key))
    }))
}

/// Whether a relationship to `related` with `key_values` reads the audit log of one field that is not a custom field.
pub(super) fn audits_a_column(related: &str, key_values: &[moqui_db::model::KeyValue]) -> bool {
    related == AUDIT_LOG
        && key_values
            .iter()
            .any(|pair| pair.related == AUDIT_FIELD_NAME && !pair.value.starts_with(CUSTOM_FIELDS))
}

/// The entities, no views, that have `customFields` of their own: what a custom field may be of.
#[must_use]
pub fn entity_names(facade: &EntityFacade) -> Vec<String> {
    let has_them = |name: &String| {
        let own = facade.with_entity(name, |entity, _, _| {
            Ok(!entity.is_view
                && entity
                    .field(CUSTOM_FIELDS)
                    .is_some_and(moqui_db::model::FieldDefinition::is_json))
        });
        own.unwrap_or(false)
    };
    let mut names = super::info::all_entity_names(facade, "");
    names.retain(has_them);
    names
}

/// What the current user may do with the custom fields of one entity: the one rule for every path that reads or writes
/// `customFields` without the custom field services. A field limited to groups is seen by a user in one of them and by a
/// holder of [`ADMIN_PERMISSION`], and changed by one in a group that may. A key no definition names is seen by a holder
/// of that permission and changed by nobody. With no user a limited field and an undefined key are not seen.
#[derive(Clone, Debug)]
pub struct CustomFieldAccess {
    entity_name: Arc<str>,
    grants: BTreeMap<String, Grant>,
    defined: Option<Arc<CustomFields>>,
    /// Whether the user holds [`ADMIN_PERMISSION`], and so sees a key no definition names, once that was asked.
    administers: OnceLock<bool>,
    /// The definitions could not be read, so nothing is seen.
    unread: bool,
    facade: Option<EntityFacade>,
}

impl CustomFieldAccess {
    fn new(entity_name: &str, defined: Option<&Arc<CustomFields>>, viewer: &Viewer<'_>) -> Self {
        let fields = defined.map_or(&[][..], |defined| &defined.fields);
        Self {
            entity_name: Arc::from(entity_name),
            grants: fields
                .iter()
                .map(|field| (field.key.clone(), field.grant(viewer)))
                .collect(),
            defined: defined.cloned(),
            administers: OnceLock::new(),
            unread: false,
            facade: None,
        }
    }

    /// Whether the user sees the values of `key`. An undefined key is named in the log, once, when it is not seen.
    #[must_use]
    pub fn may_see(&self, key: &str) -> bool {
        match self.grants.get(key) {
            Some(grant) => *grant >= Grant::See,
            None => {
                let seen = self.sees_all();
                if !seen {
                    self.note_undefined(key);
                }
                seen
            }
        }
    }

    /// Whether the user may change the value of `key`; never one no definition names.
    #[must_use]
    pub fn may_change(&self, key: &str) -> bool {
        self.grants.get(key) == Some(&Grant::Change)
    }

    /// The keys of the definitions whose values the user sees.
    fn seen_keys(&self) -> impl Iterator<Item = &str> {
        self.grants
            .iter()
            .filter(|(_, grant)| **grant >= Grant::See)
            .map(|(key, _)| key.as_str())
    }

    /// Whether the user sees every key, one no definition names too.
    fn sees_all(&self) -> bool {
        *self.administers.get_or_init(administers)
    }

    /// A record's `customFields` with only the keys the user sees; null when that is none of them.
    #[must_use]
    pub fn limit(&self, document: Value) -> Value {
        // a json field's value is a map: anything else is not shown
        let Value::Map(entries) = document else {
            return Value::Null;
        };
        let seen: moqui_lib::object::ValueMap = entries.into_iter().filter(|(key, _)| self.may_see(key)).collect();
        if seen.is_empty() {
            Value::Null
        } else {
            Value::Map(seen)
        }
    }

    /// The keys of `patch`, the `customFields` of a write, that the user may not change, without their types.
    #[must_use]
    pub fn refused(&self, patch: &Value) -> Vec<String> {
        let Value::Map(entries) = patch else {
            return Vec::new();
        };
        entries
            .iter()
            .map(|(name, _)| bare_key(name))
            .filter(|key| !self.may_change(key))
            .map(str::to_string)
            .collect()
    }

    fn note_undefined(&self, key: &str) {
        let Some(facade) = &self.facade else { return };
        let first = facade.with_slot(Noted::default, |noted| {
            noted.0.len() < NOTED_KEYS && noted.0.insert((self.entity_name.to_string(), key.to_string()))
        });
        if first {
            tracing::warn!(
                "{} has values of customFields.{key}, which no custom field defines: they are left out of answers and \
                 files for all but a holder of {ADMIN_PERMISSION} (docs/data/Custom-Fields.md)",
                self.entity_name
            );
        }
    }
}

/// Whether the current user sees the values of every custom field: holds [`ADMIN_PERMISSION`] in this call, so not when a
/// run withholds it, and acts by no narrow credential, which sees what the user's groups do.
fn administers() -> bool {
    (hooks::get().user_id)().is_some_and(|id| !id.is_empty())
        && !(hooks::get().narrow_credential)()
        && (hooks::get().has_permission)(ADMIN_PERMISSION).unwrap_or_else(|err| {
            tracing::error!("the permission {ADMIN_PERMISSION} was not read, so it is taken as not held: {err}");
            false
        })
}

/// `weight:number-decimal` without the type.
fn bare_key(name: &str) -> &str {
    name.split(':').next().unwrap_or(name)
}

/// [`CustomFieldAccess`] of the entity `full_name` for the current user. When the definitions cannot be read, nothing
/// is seen or changed, and the log says so.
#[must_use]
pub fn custom_field_access(facade: &EntityFacade, full_name: &str) -> CustomFieldAccess {
    // asked once, and only when a field is limited to groups the user is not in
    let holds = OnceCell::new();
    let viewer = Viewer {
        signed_in: (hooks::get().user_id)().is_some_and(|id| !id.is_empty()),
        in_group: &|group| {
            (hooks::get().in_group)(group).unwrap_or_else(|err| {
                tracing::error!("custom fields of {full_name}: the user's groups were not read: {err}");
                false
            })
        },
        administers: &|| *holds.get_or_init(administers),
    };
    let mut access = match custom_fields(facade, full_name) {
        Ok(defined) => CustomFieldAccess::new(full_name, defined.as_ref(), &viewer),
        Err(err) => {
            tracing::error!("the custom fields of {full_name} are not shown: their definitions were not read: {err}");
            let mut access = CustomFieldAccess::new(full_name, None, &viewer);
            access.administers = OnceLock::from(false);
            access.unread = true;
            return access;
        }
    };
    if let Some(holds) = holds.into_inner() {
        access.administers = OnceLock::from(holds);
    }
    access.facade = Some(facade.clone());
    access
}

/// Why a generic write of the entity `entity_name` with `parameters` is refused for its `customFields`: it names a key
/// the user may not change, or one no definition names, which it says in the same words. The values are not checked
/// against the definitions, as `store#CustomFieldValues` does.
#[must_use]
pub fn write_refusal(facade: &EntityFacade, entity_name: &str, parameters: &BTreeMap<String, Value>) -> Option<String> {
    let given = parameters.get(CUSTOM_FIELDS).filter(|value| !is_empty(value))?;
    let full_name = facade
        .with_entity(entity_name, |entity, _, _| {
            let has = !entity.is_view && entity.is_json_field(CUSTOM_FIELDS);
            Ok(has.then(|| entity.full_name.clone()))
        })
        .ok()
        .flatten()?;
    // a text is read as JSON; one that is not a document of keys is refused by the write too
    let patch = match moqui_db::json_field::document(CUSTOM_FIELDS, given) {
        Ok(patch) => patch,
        Err(err) => return Some(err.message().to_string()),
    };
    let refused = custom_field_access(facade, &full_name).refused(&patch);
    (!refused.is_empty()).then(|| {
        format!(
            "{full_name} has no custom field {} that you may change",
            refused.join(", ")
        )
    })
}

/// Why a generic delete of `entity_name` by conditions on `names` is refused: one is a custom field the user does not see,
/// or a key no definition names, whose value the rows it takes would tell.
#[must_use]
pub fn condition_refusal<'a>(
    facade: &EntityFacade,
    entity_name: &str,
    names: impl Iterator<Item = &'a str>,
) -> Option<String> {
    let mut keys = names.filter(|name| JsonKey::split(name).is_some()).peekable();
    keys.peek()?;
    let limits = CustomFieldLimits::of(facade, entity_name);
    let refused: Vec<&str> = keys.filter(|name| limits.hides(name)).collect();
    (!refused.is_empty()).then(|| format!("{entity_name} has no {}", refused.join(", ")))
}

/// `value` with every `customFields` that is a map left out, at any depth: an answer made of plain maps no longer knows
/// the entity of a record in it, so whose limits apply. A `customFields` that is no map is another system's, and stays.
/// A service that answers custom fields gives the list of `get#CustomFieldValues`.
#[must_use]
pub fn strip_custom_fields(value: Value) -> Value {
    match value {
        Value::Map(map) => Value::Map(
            map.into_iter()
                .filter(|(key, value)| !(key == CUSTOM_FIELDS && matches!(value, Value::Map(_))))
                .map(|(key, value)| (key, strip_custom_fields(value)))
                .collect(),
        ),
        Value::List(items) => Value::List(items.into_iter().map(strip_custom_fields).collect()),
        other => other,
    }
}

/// The rows of a find of the audit log that are of no custom field, by its name of `changedFieldName`.
fn of_no_custom_field(field: &str) -> Condition {
    Condition::or(vec![
        Condition::is_null(field),
        Condition::not_like(field, Value::string(format!("{CUSTOM_FIELDS}%"))),
    ])
}

fn audited_names<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<Value> {
    keys.map(|key| Value::string(moqui_db::json_field::key_name(CUSTOM_FIELDS, key)))
        .collect()
}

/// Whether a custom field of any entity is limited to groups.
fn has_limited(defined: &ByEntity) -> bool {
    defined
        .values()
        .any(|entity| entity.fields.iter().any(|field| field.limited))
}

/// The rows of a find of the audit log but the changes of custom fields of the entity `name` the current user does not
/// see, a key no definition names among them; `None` when they see them all. `entity` and `field` are the find's names of
/// `changedEntityName` and `changedFieldName`.
fn seen_changes(facade: &EntityFacade, name: &str, (entity, field): (&str, &str)) -> Option<Condition> {
    let access = custom_field_access(facade, name);
    if access.sees_all() {
        return None;
    }
    let mut shown = vec![
        Condition::not_equals(entity, Value::string(name)),
        of_no_custom_field(field),
    ];
    let seen = audited_names(access.seen_keys());
    if !seen.is_empty() {
        shown.push(Condition::is_in(field, seen));
    }
    Some(Condition::or(shown))
}

/// [`seen_changes`] of each of `entity_names`, for a find of `EntityAuditLog` itself:
/// `ec.entity.customFieldAuditCondition`.
#[must_use]
pub fn audit_condition(facade: &EntityFacade, entity_names: Vec<String>) -> Option<Condition> {
    let full_name = |name: String| {
        facade
            .with_entity(&name, |entity, _, _| Ok(entity.full_name.clone()))
            .unwrap_or(name)
    };
    let all: Vec<Condition> = entity_names
        .into_iter()
        .filter_map(|name| seen_changes(facade, &full_name(name), (AUDIT_ENTITY_NAME, AUDIT_FIELD_NAME)))
        .collect();
    (!all.is_empty()).then(|| Condition::and(all))
}

/// The names `EntityAuditLog`'s fields have in it, or in a view of it.
#[derive(Clone, Debug, Default)]
struct AuditNames {
    entity: Option<String>,
    field: Option<String>,
    /// The old and the new value, and what is made of them.
    values: Vec<String>,
}

/// The audit log's fields in `entity_name`: `EntityAuditLog`, or a view that has it, through views of views.
fn audit_names(facade: &EntityFacade, entity_name: &str, depth: u32) -> Option<AuditNames> {
    let found = facade.with_entity(entity_name, |entity, _, _| {
        Ok(if entity.is_view {
            view_audit_names(facade, entity, depth)
        } else {
            (entity.full_name == AUDIT_LOG).then(|| AuditNames {
                entity: Some(AUDIT_ENTITY_NAME.to_string()),
                field: Some(AUDIT_FIELD_NAME.to_string()),
                values: AUDIT_VALUES.iter().map(|name| (*name).to_string()).collect(),
            })
        })
    });
    found.ok().flatten()
}

fn view_audit_names(facade: &EntityFacade, view: &EntityDefinition, depth: u32) -> Option<AuditNames> {
    if depth > MAX_VIEW_DEPTH {
        return None;
    }
    let mut names: Option<AuditNames> = None;
    for member in &view.member_entities {
        let Some(read) = audit_names(facade, &member.entity_name, depth + 1) else {
            continue;
        };
        let names = names.get_or_insert_with(AuditNames::default);
        for alias in &view.aliases {
            let of_member = alias.entity_alias.as_deref() == Some(member.entity_alias.as_str());
            let field = alias.field_name();
            if !matches!(alias.expr, AliasExpr::Column) {
                // what is made of more than one field is taken as made of a value
                names.values.push(alias.name.clone());
            } else if of_member && read.values.iter().any(|value| value == field) {
                names.values.push(alias.name.clone());
            } else if of_member && read.entity.as_deref() == Some(field) {
                names.entity = Some(alias.name.clone());
            } else if of_member && read.field.as_deref() == Some(field) {
                names.field = Some(alias.name.clone());
            }
        }
    }
    names
}

/// What a field of an entity or an alias of a view reads of custom fields.
#[derive(Clone, Debug)]
enum Origin {
    /// A record's `customFields`, of this entity.
    Document(String),
    /// Keys of them, in a value of its own.
    Keys(Vec<(String, String)>),
    /// Something of them that is not followed: raw SQL that names the column.
    Unknown,
}

/// The fields of `entity_name` that hold custom fields, for a view each alias that reads one, through views of views.
fn origins(facade: &EntityFacade, entity_name: &str, depth: u32) -> Vec<(String, Origin)> {
    let found = facade.with_entity(entity_name, |entity, _, _| {
        Ok(if entity.is_view {
            view_origins(facade, entity, depth)
        } else if entity.is_json_field(CUSTOM_FIELDS) {
            vec![(CUSTOM_FIELDS.to_string(), Origin::Document(entity.full_name.clone()))]
        } else {
            Vec::new()
        })
    });
    // an entity that does not resolve has none here; its find fails on its own
    found.unwrap_or_default()
}

fn view_origins(facade: &EntityFacade, view: &EntityDefinition, depth: u32) -> Vec<(String, Origin)> {
    if depth > MAX_VIEW_DEPTH {
        return view
            .aliases
            .iter()
            .map(|alias| (alias.name.clone(), Origin::Unknown))
            .collect();
    }
    let mut members: HashMap<String, Vec<(String, Origin)>> = HashMap::new();
    let mut read_member = |member: &str, field: &str| -> Option<Origin> {
        let fields = members
            .entry(member.to_string())
            .or_insert_with(|| origins(facade, member, depth + 1));
        let (name, key) = JsonKey::split(field).map_or((field, None), |(name, rest)| (name, Some(bare_key(rest))));
        let (_, origin) = fields.iter().find(|(of, _)| of == name)?;
        Some(match (origin, key) {
            (Origin::Document(entity), Some(key)) => Origin::Keys(vec![(entity.clone(), key.to_string())]),
            (origin, _) => origin.clone(),
        })
    };
    let member_name = |entity_alias: &str| {
        let member = view
            .member_entities
            .iter()
            .find(|member| member.entity_alias == entity_alias)?;
        Some(member.entity_name.as_str())
    };
    let mut out = Vec::new();
    for alias in &view.aliases {
        if let AliasExpr::Column = alias.expr {
            let member = alias.member_entity.as_deref().filter(|name| !name.is_empty());
            let member = member.or_else(|| alias.entity_alias.as_deref().and_then(member_name));
            if let Some(origin) = member.and_then(|member| read_member(member, alias.field_name())) {
                out.push((alias.name.clone(), origin));
            }
            continue;
        }
        let mut read = |entity_alias: &str, field: &str| read_member(member_name(entity_alias)?, field);
        let origin = match &alias.expr {
            AliasExpr::Column => None,
            AliasExpr::Complex(complex) => of_parts(&[complex], complex.expression.as_deref(), &mut read),
            AliasExpr::Case(case) => {
                let parts: Vec<&ComplexAlias> = case
                    .whens
                    .iter()
                    .map(|(_, then)| then)
                    .chain(case.otherwise.as_ref())
                    .collect();
                of_parts(&parts, case.expression.as_deref(), &mut read)
            }
        };
        if let Some(origin) = origin {
            out.push((alias.name.clone(), origin));
        }
    }
    for alias in &view.pq_aliases {
        // evaluated with the row's values, a key of a map among them
        if names_custom_fields(&alias.expression) {
            out.push((alias.name.clone(), Origin::Unknown));
        }
    }
    out
}

/// What the parts of a complex or case alias, and its raw SQL, read of custom fields.
fn of_parts(
    parts: &[&ComplexAlias],
    sql: Option<&str>,
    read: &mut impl FnMut(&str, &str) -> Option<Origin>,
) -> Option<Origin> {
    if sql.is_some_and(names_custom_fields) {
        return Some(Origin::Unknown);
    }
    let mut keys = Vec::new();
    for part in parts {
        let mut fields = Vec::new();
        part.visit_fields(&mut |field| fields.push((field.entity_alias.as_str(), field.field.as_str())));
        for (entity_alias, field) in fields {
            match read(entity_alias, field) {
                Some(Origin::Keys(read)) => keys.extend(read),
                Some(Origin::Document(_) | Origin::Unknown) => return Some(Origin::Unknown),
                None => {}
            }
        }
    }
    (!keys.is_empty()).then_some(Origin::Keys(keys))
}

fn names_custom_fields(sql: &str) -> bool {
    let sql = sql.to_ascii_lowercase();
    sql.contains("custom_fields") || sql.contains("customfields")
}

/// The custom fields in the fields of an entity or a view, for the current user: [`super::sensitive::GenericAccess`]
/// has one.
#[derive(Clone, Debug, Default)]
pub struct CustomFieldLimits {
    documents: Vec<(String, CustomFieldAccess)>,
    /// Aliases whose value has a key the user does not see, or raw SQL.
    hidden: Vec<String>,
    /// Of the audit log, whose rows have the values of custom fields too.
    audit: Option<(EntityFacade, AuditNames)>,
}

/// Whether [`CustomFieldLimits`] of `entity_name` can hide a field of a record from some user, other than a key of the
/// `customFields` map itself, which an answer leaves out whole ([`strip_custom_fields`]).
pub(crate) fn limits_other_fields(facade: &EntityFacade, entity_name: &str) -> bool {
    let whole = |(name, origin): &(String, Origin)| name == CUSTOM_FIELDS && matches!(origin, Origin::Document(_));
    !origins(facade, entity_name, 0).iter().all(whole) || audit_names(facade, entity_name, 0).is_some()
}

impl CustomFieldLimits {
    #[must_use]
    pub fn of(facade: &EntityFacade, entity_name: &str) -> Self {
        let mut limits = Self::default();
        let mut by_entity: HashMap<String, CustomFieldAccess> = HashMap::new();
        for (name, origin) in origins(facade, entity_name, 0) {
            let mut access = |entity: &String| {
                by_entity
                    .entry(entity.clone())
                    .or_insert_with(|| custom_field_access(facade, entity))
                    .clone()
            };
            match origin {
                Origin::Document(entity) => limits.documents.push((name, access(&entity))),
                Origin::Keys(keys) => {
                    if keys.iter().any(|(entity, key)| !access(entity).may_see(key)) {
                        limits.hidden.push(name);
                    }
                }
                Origin::Unknown if administers() => {}
                Origin::Unknown => limits.hidden.push(name),
            }
        }
        if let Some(names) = audit_names(facade, entity_name, 0) {
            if names.entity.is_none() || names.field.is_none() {
                // a row that does not say which field it is of may be of a limited one
                let limited = definitions(facade).map_or(true, |defined| has_limited(&defined));
                if limited && !administers() {
                    limits.hidden.extend(names.values);
                }
            } else {
                limits.audit = Some((facade.clone(), names));
            }
        }
        limits
    }

    /// For a find of the audit log, or of a view of it, whose conditions a request gives: the condition that leaves out
    /// the changes of the custom fields the user does not see, of every entity.
    #[must_use]
    pub fn audit_condition(&self) -> Option<Condition> {
        let (facade, names) = self.audit.as_ref()?;
        let (entity, field) = (names.entity.as_deref()?, names.field.as_deref()?);
        if administers() {
            return None;
        }
        let defined = match definitions(facade) {
            Ok(defined) => defined,
            Err(err) => {
                tracing::error!("no custom field's change is shown: the definitions were not read: {err}");
                return Some(of_no_custom_field(field));
            }
        };
        // a change of any entity's key that no definition names is left out too, so the ones to show are named
        let mut names: Vec<&String> = defined.keys().collect();
        names.sort();
        let mut shown = vec![of_no_custom_field(field)];
        for name in names {
            let seen = audited_names(custom_field_access(facade, name).seen_keys());
            if !seen.is_empty() {
                shown.push(Condition::and(vec![
                    Condition::equals(entity, Value::string(name)),
                    Condition::is_in(field, seen),
                ]));
            }
        }
        Some(Condition::or(shown))
    }

    /// Take out of `fields`, a record's, the old and the new value of an audit log row of a custom field the user does
    /// not see, for a record read by its key or in another's answer.
    pub(crate) fn drop_audit_values(&self, fields: &mut Vec<(String, Value)>) {
        let Some((facade, names)) = &self.audit else {
            return;
        };
        let read = |name: &Option<String>| {
            let (_, value) = fields.iter().find(|(field, _)| Some(field) == name.as_ref())?;
            Some(to_plain_string(value)).filter(|text| !text.is_empty())
        };
        // a row with no field name was read without it
        let seen = read(&names.field).is_some_and(|field| match field.strip_prefix(CUSTOM_FIELDS) {
            None => true,
            Some(key) => key
                .strip_prefix('.')
                .zip(read(&names.entity))
                .is_some_and(|(key, entity)| custom_field_access(facade, &entity).may_see(key)),
        });
        if !seen && !administers() {
            fields.retain(|(name, _)| !names.values.contains(name));
        }
    }

    /// The access to the custom fields the field or alias `name` holds, when it holds a record's `customFields`.
    #[must_use]
    pub fn document(&self, name: &str) -> Option<&CustomFieldAccess> {
        self.documents
            .iter()
            .find(|(document, _)| document == name)
            .map(|(_, access)| access)
    }

    /// Whether `name` is an alias or a key (`customFields.weight`, with a type or not) the user does not see.
    #[must_use]
    pub fn hides(&self, name: &str) -> bool {
        if self.documents.is_empty() && self.hidden.is_empty() {
            return false;
        }
        self.hidden.iter().any(|hidden| hidden == name)
            || JsonKey::split(name).is_some_and(|(field, rest)| {
                self.document(field)
                    .is_some_and(|access| !access.may_see(bare_key(rest)))
            })
    }

    /// The definition of the key `name` (`customFields.weight`, with a type or not).
    pub(crate) fn definition(&self, name: &str) -> Option<&CustomField> {
        let (field, rest) = JsonKey::split(name)?;
        self.document(field)?.defined.as_ref()?.field(bare_key(rest))
    }

    /// The key `name` (`customFields.weight`) of a number or date field with the type of its definition, as a find compares
    /// and sorts it by; `None` for one that has a type already, that no definition names, or that is compared as text.
    #[must_use]
    pub fn typed_name(&self, name: &str) -> Option<String> {
        let (field, key) = JsonKey::split(name)?;
        let kind = &self.document(field)?.defined.as_ref()?.field(key)?.field_type;
        let as_text = !matches!(
            kind,
            CustomFieldType::Integer | CustomFieldType::Decimal | CustomFieldType::Date | CustomFieldType::DateTime
        );
        (!as_text).then(|| format!("{name}:{}", kind.key_type()))
    }

    /// `value` of the field `name` as the user sees it: of a record's `customFields`, only the keys they see.
    #[must_use]
    pub fn limit(&self, name: &str, value: Value) -> Value {
        match self.document(name) {
            Some(access) if !value.is_null() => access.limit(value),
            _ => value,
        }
    }
}

#[cfg(test)]
#[path = "custom_fields_tests.rs"]
mod tests;
