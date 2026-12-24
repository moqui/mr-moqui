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

//! The `ec.entity` functions over the custom fields defined for an entity (docs/data/Custom-Fields.md, Definitions).
//!
//! ```text
//! ec.entity.getCustomFields(entityName, all) -> the fields the current user sees, or with `all` every one, ended ones
//!     too, in the order they are shown: [{customFieldId, name, key, label, help, type, required, defaultValue, minValue,
//!     maxValue, maxLength, showInList, isFilter, isIndexed, typeFieldName, recordTypes, screens, options, maySee,
//!     mayChange, ended, record}]
//! ec.entity.getCustomFieldEntityNames() -> the entities that have customFields, no views
//! ec.entity.customFieldAuditCondition(entityName) -> the condition that leaves the changes of the fields the user does
//!     not see out of a find of EntityAuditLog; null when they see them all
//! ```

use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::entities::lib;
use super::{entity_facade, method, Call, HostError, Method, Ret};
use crate::entity::custom_fields::{audit_condition, custom_field_access, custom_fields, CustomField};

pub(super) static GET_CUSTOM_FIELDS: Method =
    method!("ec.entity", "getCustomFields", [Text, OptBool], get_custom_fields);
pub(super) static ENTITY_NAMES: Method =
    method!("ec.entity", "getCustomFieldEntityNames", [], custom_field_entity_names);
pub(super) static AUDIT_CONDITION: Method = method!(
    "ec.entity",
    "customFieldAuditCondition",
    [Value],
    custom_field_audit_condition
);

fn custom_field_entity_names(_call: &mut Call<'_>) -> Result<Ret, HostError> {
    let names = crate::entity::custom_fields::entity_names(&entity_facade()?);
    Ok(Ret::Value(Value::List(names.into_iter().map(Value::string).collect())))
}

fn get_custom_fields(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let name = call.text_or_empty(0);
    let all = call.bool(1).unwrap_or(false);
    let facade = entity_facade()?;
    let full_name = facade
        .with_entity(&name, |entity, _, _| Ok(entity.full_name.clone()))
        .map_err(lib)?;
    let Some(defined) = custom_fields(&facade, &full_name).map_err(|err| lib(err.into()))? else {
        return Ok(Ret::Value(Value::List(Vec::new())));
    };
    let access = custom_field_access(&facade, &full_name);
    let list = defined
        .fields
        .iter()
        .filter(|field| all || access.may_see(&field.key))
        .map(|field| {
            let (may_see, may_change) = (access.may_see(&field.key), access.may_change(&field.key));
            Value::Map(field_map(field, may_see, may_change))
        })
        .collect();
    Ok(Ret::Value(Value::List(list)))
}

fn field_map(field: &CustomField, may_see: bool, may_change: bool) -> ValueMap {
    let text = |value: &Option<String>| value.as_ref().map_or(Value::Null, Value::string);
    let texts = |values: &[String]| Value::List(values.iter().map(Value::string).collect());
    let options = field.options.iter().map(|option| {
        Value::Map(
            [
                ("value".to_string(), Value::string(&option.value)),
                ("label".to_string(), Value::string(&option.label)),
                ("ended".to_string(), Value::Bool(option.ended())),
            ]
            .into_iter()
            .collect(),
        )
    });
    let record = crate::screen::custom_fields::record_of(field.field_type).map_or(Value::Null, |record| {
        Value::Map(
            [
                ("entityName".to_string(), Value::string(&record.entity_name)),
                ("text".to_string(), Value::string(&record.text)),
            ]
            .into_iter()
            .collect(),
        )
    });
    [
        ("customFieldId", Value::string(&field.id)),
        ("name", Value::string(field.name())),
        ("key", Value::string(&field.key)),
        ("label", Value::string(&field.label)),
        ("help", text(&field.help)),
        ("type", Value::string(field.field_type.enum_id())),
        (
            "typedKey",
            Value::string(format!("{}:{}", field.key, field.field_type.key_type())),
        ),
        ("required", Value::Bool(field.required)),
        ("defaultValue", text(&field.default_value)),
        ("minValue", text(&field.min_value)),
        ("maxValue", text(&field.max_value)),
        (
            "maxLength",
            field
                .max_length
                .and_then(|length| i64::try_from(length).ok())
                .map_or(Value::Null, Value::I64),
        ),
        ("showInList", Value::Bool(field.show_in_list)),
        ("isFilter", Value::Bool(field.is_filter)),
        ("isIndexed", Value::Bool(field.is_indexed)),
        ("typeFieldName", text(&field.type_field_name)),
        ("recordTypes", texts(&field.record_types)),
        ("screens", texts(&field.screens)),
        ("options", Value::List(options.collect())),
        ("maySee", Value::Bool(may_see)),
        ("mayChange", Value::Bool(may_change)),
        ("ended", Value::Bool(field.ended())),
        ("record", record),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value))
    .collect()
}

/// One entity name, or a list of them for an audit list of several entities.
fn custom_field_audit_condition(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let names = match call.value_or_null(0) {
        Value::List(names) => names.iter().map(to_plain_string).collect(),
        Value::Null => return Err(HostError::message("customFieldAuditCondition needs an entity name")),
        name => vec![to_plain_string(&name)],
    };
    Ok(super::conditions::condition_ret(audit_condition(
        &entity_facade()?,
        names,
    )))
}
