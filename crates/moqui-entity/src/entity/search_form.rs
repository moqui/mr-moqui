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

//! Search form input to find conditions. A port of `EntityFindBase.searchFormMap`.
//!
//! A search form posts one value per field (`description`) and optional modifiers beside it:
//! `description_op` (`equals`, `like`, `contains`, `begins`, `empty`, `in`), `_not`, `_ic` (ignore
//! case), a `_period` with `_poffset` and `_pdate`, or `_from` and `_thru` for a range. A key of a json field is named
//! the same way: `customFields.severity`, `customFields.weight:number-decimal_from`.

use std::collections::{BTreeMap, BTreeSet};

use moqui_db::json_field::{JsonKey, JSON_JAVA_TYPE};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, is_empty, to_plain_string, Value};

use super::custom_fields::CustomField;
use super::find::EntityFind;
use super::params::{entity_columns, view_columns};

const DEFAULT_PAGE_SIZE: i64 = 20;

/// The find with the form's conditions, and the names the form puts back in the script context.
pub struct SearchFormResult {
    pub find: EntityFind,
    /// The default parameters when the input made no condition, and `orderByField` when one was
    /// used. Java puts these on the context stack so the form shows what was applied.
    pub context: BTreeMap<String, Value>,
}

/// The json fields of a search, each with whether the parameters have a value for it as a whole.
type JsonFields = Vec<(String, bool)>;

/// A field a search can name: its name, the name the find compares it by (a custom field's with the type of its
/// definition), its Java type, whether it is an aggregate of a view, and a custom field's label.
struct SearchField {
    name: String,
    on: String,
    java_type: String,
    aggregate: bool,
    /// What a custom field is called, in the message for a value that is not one of its type.
    label: Option<String>,
}

impl EntityFind {
    /// Add the conditions, order, and paging the form input asks for.
    ///
    /// `defaults` apply only when the input made no condition. `skip_fields` is a comma list of
    /// fields to leave alone. `default_order_by` is used when the input has no `orderByField`.
    /// With `always_paginate`, or when the input has `pageIndex` or `pageSize`, the find is paged
    /// (`pageSize` defaults to the find's limit, or 20), and `pageNoLimit=true` removes paging.
    ///
    /// The input is a request's, so its page is bounded (SEC-DAT-09): a `pageSize` at most the `entity-facade`
    /// `rest-max-page-size` (1000), and `pageNoLimit` (a screen's export) reads at most `screen-max-rows` (100,000) from
    /// the first. A limit the caller's code set on the find is its own.
    ///
    /// # Errors
    ///
    /// Returns an error when the entity is unknown or a period or date in the input is not valid.
    pub fn search_form_map(
        mut self,
        input: &BTreeMap<String, Value>,
        defaults: &BTreeMap<String, Value>,
        skip_fields: &str,
        default_order_by: &str,
        always_paginate: bool,
    ) -> Result<SearchFormResult, Error> {
        // As Java: a find that did not choose is not read from the cache, which would ignore paging.
        if self.use_cache.is_none() {
            self.use_cache = Some(false);
        }
        let skip: BTreeSet<String> = skip_fields
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        let access = super::sensitive::generic_access(&self.facade, self.entity_name());
        let (fields, json) = self.search_fields(input, defaults, &access.custom)?;
        let given = json.iter().find(|(name, given)| *given && !skip.contains(name));
        self = self.read_input(given.map(|(name, _)| name.clone()));
        // a custom field the user may not see, or that ended and so has no find option, is a name the entity does not have:
        // a read leaves it out, a bulk change is refused
        let gone =
            |name: &str| access.custom.hides(name) || access.custom.definition(name).is_some_and(CustomField::ended);
        let unseen: Vec<String> = fields
            .iter()
            .map(|field| &field.name)
            .filter(|name| gone(name) && given_input(input, name))
            .cloned()
            .collect();
        self = self.leave_out_names(unseen);
        if self.generic_input {
            // the audit log has the values of custom fields too
            if let Some(condition) = access.custom.audit_condition() {
                self = self.condition(condition);
            }
        }
        // The input is a request's (plans/archive/Security-Review-Medium.md SEC-DAT-01): a password field takes no condition or
        // order from it, whose row count or order would read the stored hash a prefix at a time; an encrypted field takes
        // no order, no condition on a generic find (its entity named by the request, `generic_input`), and only an
        // `equals` on a screen's or script's own find, whose author chose the entity; a custom field the user may not see
        // takes none, whose row count would read it a value at a time. The caller's own defaults and default order may
        // name any field.
        let mut input_skip = skip.clone();
        let mut equals_only = BTreeSet::new();
        // An encrypted field is found by value only through its blind index (plans/archive/Sealed-Secrets.md §3.2): one without
        // takes no condition from the input, and is named in the log when the input gives it one.
        let (blind, unsearchable) = self.encrypted_search_fields()?;
        for field in &fields {
            if access.is_secret(&field.name) || gone(&field.name) || (self.generic_input && access.hidden(&field.name))
            {
                input_skip.insert(field.name.clone());
            } else if skips_key(&skip, &field.name) {
                // a json key left alone by its name without the type, or with its whole field
                input_skip.insert(field.name.clone());
            } else if unsearchable.contains(&field.name) {
                if input.get(&field.name).is_some_and(|value| !is_empty(value)) {
                    tracing::warn!(
                        "{} field {} is encrypted and cannot be searched; its search input is left out",
                        self.entity_name(),
                        field.name
                    );
                }
                input_skip.insert(field.name.clone());
            } else if access.hidden(&field.name) || blind.contains(&field.name) {
                equals_only.insert(field.name.clone());
            }
        }
        let mut context = BTreeMap::new();
        let mut added = false;
        if !input.is_empty() {
            added = self.process_input(input, &input_skip, &equals_only, &fields)?;
        }
        self.has_search_parameters = added;
        if !added && !defaults.is_empty() {
            let mut skip = skip.clone();
            skip.extend(
                fields
                    .iter()
                    .filter(|field| skips_key(&skip, &field.name))
                    .map(|field| field.name.clone())
                    .collect::<Vec<_>>(),
            );
            self.process_input(defaults, &skip, &BTreeSet::new(), &fields)?;
            context.extend(defaults.clone());
        }
        // nor an order from the input on a field it takes no condition on (a skip-fields one too, SEC-AI-08), nor on a
        // json field as a whole, whose order tells that of values the user may not see
        let order_by = input
            .get("orderByField")
            .map(to_plain_string)
            .map(|text| {
                text.split(',')
                    .filter(|part| {
                        let name = order_field_name(part);
                        !access.hidden(&name)
                            && !skip.contains(&name)
                            && !skips_key(&skip, &name)
                            && !json.iter().any(|(whole, _)| *whole == name)
                    })
                    .map(|part| {
                        let name = order_field_name(part);
                        match access.custom.typed_name(&name) {
                            Some(typed) => part.replace(&name, &typed),
                            None => part.to_string(),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| default_order_by.to_string());
        if !order_by.is_empty() {
            context.insert("orderByField".to_string(), Value::string(&order_by));
            self = self.order_by_list(&order_by);
        }
        let given = |name: &str| input.get(name).is_some_and(|value| !is_empty(value));
        // A find that asked for the cache is not paged, as Java's `!shouldCache()`, so the cached list answers it.
        if (always_paginate || given("pageIndex") || given("pageSize")) && !self.should_cache()? {
            let index = whole(input.get("pageIndex")).unwrap_or(0).max(0);
            let size = whole(input.get("pageSize"))
                .map(|size| size.min(super::query_rest::rest_max_page_size()))
                .or(self.limit)
                .unwrap_or(DEFAULT_PAGE_SIZE)
                .max(0);
            self = self.offset(index.saturating_mul(size)).limit(size);
        }
        // Java reads only `true` or the text "true" here.
        if input
            .get("pageNoLimit")
            .is_some_and(|value| matches!(value, Value::Bool(true)) || to_plain_string(value) == "true")
        {
            self.offset = None;
            self.limit = Some(super::query_rest::screen_max_rows());
        }
        Ok(SearchFormResult { find: self, context })
    }

    /// `name`, `-name` (descending), `+name`, with `^` for upper case, comma separated.
    fn order_by_list(mut self, text: &str) -> Self {
        for part in text.split(',') {
            self = self.order_by_text(part);
        }
        self
    }

    /// The encrypted fields (a view's aliases of them) a search may compare by value through their blind index, and
    /// those it may not compare at all.
    fn encrypted_search_fields(&self) -> Result<(BTreeSet<String>, BTreeSet<String>), Error> {
        self.facade.with_entity(self.entity_name(), |entity, _, _| {
            let mut blind = BTreeSet::new();
            let mut other = BTreeSet::new();
            let mut sort = |name: &str, encrypt: bool, blind_index: bool| {
                if encrypt && blind_index {
                    blind.insert(name.to_string());
                } else if encrypt {
                    other.insert(name.to_string());
                }
            };
            // a blind index column itself is the facade's to compare, never a search's
            if entity.is_view {
                for alias in &entity.aliases {
                    sort(&alias.name, alias.encrypt || alias.is_blind_index, alias.blind_index);
                }
            } else {
                for field in &entity.fields {
                    let index = moqui_db::model::is_blind_index_of(entity, &field.name);
                    sort(&field.name, field.encrypt || index, field.blind_index);
                }
            }
            Ok((blind, other))
        })
    }

    /// The entity's fields, and the keys of its json fields the parameters name. A json field as a whole is not
    /// searched, and a name that is not a key of one is like any unknown parameter. Beside them, the json fields, each
    /// with whether the parameters have a value for it as a whole.
    fn search_fields(
        &self,
        input: &BTreeMap<String, Value>,
        defaults: &BTreeMap<String, Value>,
        custom: &super::custom_fields::CustomFieldLimits,
    ) -> Result<(Vec<SearchField>, JsonFields), Error> {
        let mut fields = self.entity_search_fields()?;
        let given = |name: &str| {
            [input, defaults]
                .iter()
                .any(|map| map.get(name).is_some_and(|value| !is_empty(value)))
        };
        let mut whole = Vec::new();
        fields.retain(|field| {
            let json = field.java_type == JSON_JAVA_TYPE;
            if json {
                whole.push((field.name.clone(), given(&field.name)));
            }
            !json
        });
        let names: BTreeSet<&str> = input
            .keys()
            .chain(defaults.keys())
            .filter(|name| name.contains('.'))
            // neither a key nor a type name has a `_`: the rest is `_op`, `_from` and the like
            .map(|name| name.split('_').next().unwrap_or_default())
            .collect();
        if names.is_empty() {
            return Ok((fields, whole));
        }
        self.facade.with_entity(self.entity_name(), |entity, _, _| {
            fields.extend(names.into_iter().filter_map(|name| {
                let on = custom.typed_name(name).unwrap_or_else(|| name.to_string());
                let key = entity.json_key(&on).ok().flatten()?;
                Some(SearchField {
                    name: name.to_string(),
                    on,
                    java_type: key.java_type().to_string(),
                    aggregate: false,
                    label: custom
                        .definition(name)
                        .map(|field| field.label.clone())
                        .filter(|label| !label.is_empty()),
                })
            }));
            Ok((fields, whole))
        })
    }

    fn entity_search_fields(&self) -> Result<Vec<SearchField>, Error> {
        self.facade.with_entity(self.entity_name(), |entity, _, model| {
            if entity.is_view {
                let aggregates: BTreeSet<&str> = entity
                    .aliases
                    .iter()
                    .filter(|alias| {
                        matches!(
                            alias.function.as_deref(),
                            Some("min" | "max" | "sum" | "avg" | "count" | "count-distinct")
                        )
                    })
                    .map(|alias| alias.name.as_str())
                    .collect();
                return Ok(view_columns(entity)
                    .into_iter()
                    .map(|(name, java_type)| SearchField {
                        aggregate: aggregates.contains(&*name),
                        name: name.to_string(),
                        on: name.to_string(),
                        java_type,
                        label: None,
                    })
                    .collect());
            }
            Ok(entity_columns(entity, model)
                .into_iter()
                .map(|(name, java_type)| SearchField {
                    name: name.to_string(),
                    on: name.to_string(),
                    java_type,
                    aggregate: false,
                    label: None,
                })
                .collect())
        })
    }

    /// Java's `shouldCache` once `search_form_map` has set `useCache`: `useCache(true)` on an entity not marked
    /// `cache="never"`, with no having condition, paging or lock, and none on records of another entity.
    fn should_cache(&self) -> Result<bool, Error> {
        if self.use_cache != Some(true)
            || !self.having.is_empty()
            || self.limit.is_some()
            || self.offset.is_some()
            || self.lock.is_locking()
            || self
                .conditions
                .iter()
                .any(|condition| super::cache::reads_others(Some(condition)))
        {
            return Ok(false);
        }
        self.facade
            .with_entity(self.entity_name(), |entity, _, _| Ok(entity.cache != "never"))
    }

    /// ANDed with the find's own conditions: a search input never replaces a condition the code set on the field.
    fn add(&mut self, field: &SearchField, condition: Condition) {
        if field.aggregate {
            self.having.push(condition);
        } else {
            super::find::push_condition(&mut self.conditions, condition);
        }
    }

    fn process_input(
        &mut self,
        input: &BTreeMap<String, Value>,
        skip: &BTreeSet<String>,
        equals_only: &BTreeSet<String>,
        fields: &[SearchField],
    ) -> Result<bool, Error> {
        let mut added = false;
        for field in fields {
            let (name, on) = (field.name.as_str(), field.on.as_str());
            if skip.contains(name) {
                continue;
            }
            let op_key = format!("{name}_op");
            if equals_only.contains(name) {
                // an encrypted field found by value: only an equals of the whole value, as it is (its blind index,
                // plans/archive/Sealed-Secrets.md §3.2), no pattern, range, period or ignore-case, which an index cannot answer
                let op = input.get(&op_key).map(to_plain_string).unwrap_or_default();
                let value = input.get(name).filter(|value| !is_empty(value));
                if let Some(value) = value.filter(|_| op.is_empty() || op == "equals") {
                    self.add(field, Condition::equals(on, Value::string(to_plain_string(value))));
                    added = true;
                }
                continue;
            }
            if input.contains_key(name) || input.contains_key(&op_key) {
                if let Some(condition) = text_condition(name, field, input) {
                    self.add(field, condition);
                    added = true;
                }
            } else if input.get(&format!("{name}_period")).is_some_and(truthy) {
                let text = |suffix: &str| {
                    input
                        .get(&format!("{name}_{suffix}"))
                        .map(to_plain_string)
                        .unwrap_or_default()
                };
                let (from, thru) = crate::period::period_range(&text("period"), &text("poffset"), &text("pdate"))
                    .map_err(|err| Error::new(err.message().to_string()))?;
                self.add(field, Condition::greater_equal(on, from));
                self.add(field, Condition::less(on, thru));
                added = true;
            } else {
                added |= self.range_conditions(name, field, input)?;
            }
        }
        Ok(added)
    }

    fn range_conditions(
        &mut self,
        name: &str,
        field: &SearchField,
        input: &BTreeMap<String, Value>,
    ) -> Result<bool, Error> {
        let mut added = false;
        let on = field.on.as_str();
        if let Some(from) = reported(field, bound(input.get(&format!("{name}_from")), field, " 00:00:00.000")).flatten()
        {
            self.add(field, Condition::greater_equal(on, from));
            added = true;
        }
        if let Some(thru) = reported(field, bound(input.get(&format!("{name}_thru")), field, " 23:59:59.999")).flatten()
        {
            self.add(field, Condition::less_equal(on, thru));
            added = true;
        }
        Ok(added)
    }
}

/// The most values a form finds a field by (`_op` `in`). A json key has up to four conditions for each, and with that many
/// a statement stays below the number of values Postgres takes.
const MAX_IN_VALUES: usize = 10_000;

/// The condition for `name`, `name_op`, `name_not`, and `name_ic`. `None` when the value is empty.
fn text_condition(name: &str, field: &SearchField, input: &BTreeMap<String, Value>) -> Option<Condition> {
    let on = field.on.as_str();
    let value = input.get(name).cloned().unwrap_or(Value::Null);
    let value_empty = is_empty(&value);
    let op = input
        .get(&format!("{name}_op"))
        .map(to_plain_string)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "equals".to_string());
    let flag = |suffix: &str| {
        input
            .get(&format!("{name}_{suffix}"))
            .map(to_plain_string)
            .is_some_and(|text| text == "Y" || text == "true")
    };
    let (not, ignore_case) = (flag("not"), flag("ic"));
    // Java attaches `_ic` to `equals`, `like`, `contains` and `begins` only.
    let case = |condition: Condition| {
        if ignore_case {
            Condition::ignore_case(condition)
        } else {
            condition
        }
    };
    let text = to_plain_string(&value);
    let condition = match op.as_str() {
        "equals" if !value_empty => {
            let typed = match &value {
                Value::String(raw) => reported(field, convert(raw, field))?,
                other => other.clone(),
            };
            if not {
                // Java's `orNull`: "not" also finds the rows with no value. Java throws on `_ic` here (ignore case on
                // the OR); this compares the value ignoring case.
                or_null(on, case(Condition::not_equals(on, typed)))
            } else {
                case(Condition::equals(on, typed))
            }
        }
        "like" if !value_empty => case(like(on, Value::string(&text), not)),
        // The text as typed: its `%` and `_` are escaped, where Java's are wildcards (Big-Reviews1 4.2).
        "contains" if !value_empty && not => case(Condition::not_contains(on, Value::string(&text))),
        "contains" if !value_empty => case(Condition::contains(on, Value::string(&text))),
        "begins" if !value_empty && not => Condition::negate(case(Condition::begins(on, Value::string(&text)))),
        "begins" if !value_empty => case(Condition::begins(on, Value::string(&text))),
        // a json key has no empty text
        "empty" if JsonKey::split(name).is_some() => {
            return Some(if not {
                Condition::is_not_null(on)
            } else {
                Condition::is_null(on)
            });
        }
        "empty" => {
            // Null or the empty string; "not" is neither.
            if not {
                return Some(Condition::and(vec![
                    Condition::is_not_null(on),
                    Condition::not_equals(on, Value::string("")),
                ]));
            }
            return Some(Condition::or(vec![
                Condition::is_null(on),
                Condition::equals(on, Value::string("")),
            ]));
        }
        "in" if !value_empty => {
            let items: Vec<Value> = match &value {
                Value::List(items) => items.clone(),
                Value::String(raw) => raw.split(',').map(Value::string).collect(),
                _ => return None,
            };
            // a json key's text is not converted in the find: one that is not of its type is told
            let items: Vec<Value> = if JsonKey::split(name).is_some() {
                items
                    .into_iter()
                    .filter_map(|item| match &item {
                        Value::String(raw) => reported(field, convert(raw, field)),
                        _ => Some(item),
                    })
                    .collect()
            } else {
                items
            };
            if items.is_empty() {
                return None;
            }
            if items.len() > MAX_IN_VALUES {
                let refused = format!("{}: more than {MAX_IN_VALUES} values to find by", shown_name(field));
                return reported(field, Err(refused));
            }
            if not {
                or_null(on, Condition::not_in(on, items))
            } else {
                Condition::is_in(on, items)
            }
        }
        _ => return None,
    };
    Some(condition)
}

/// Whether `input` has a value for the field `name`: its own, or a range, period or operator of it.
fn given_input(input: &BTreeMap<String, Value>, name: &str) -> bool {
    input.iter().any(|(given, value)| {
        given
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
            && !is_empty(value)
    })
}

/// Whether `skip` names the json key `name` without its type, or its whole field.
fn skips_key(skip: &BTreeSet<String>, name: &str) -> bool {
    JsonKey::split(name).is_some_and(|(field, rest)| {
        let key = rest.split(':').next().unwrap_or_default();
        skip.contains(field)
            || skip
                .iter()
                .any(|skipped| skipped.split(':').next() == Some(&format!("{field}.{key}")))
    })
}

/// `condition OR name IS NULL`, Java's `makeCondition(field, operator, value, orNull)`.
fn or_null(name: &str, condition: Condition) -> Condition {
    Condition::or(vec![condition, Condition::is_null(name)])
}

fn like(name: &str, pattern: Value, not: bool) -> Condition {
    if not {
        Condition::not_like(name, pattern)
    } else {
        Condition::like(name, pattern)
    }
}

/// Text from a form becomes the field's type. A time stamp without an offset is in the session time zone, as Java's
/// `ec.l10n.parseTimestamp` reads it and as the form showed it, and a number is read as the user's locale writes it.
/// Text that does not convert is the message naming the field and the text: the database would refuse it and fail the
/// whole find (and the screen that renders it), so the condition is left out and the user is told ([`reported`]).
fn convert(text: &str, field: &SearchField) -> Result<Value, String> {
    crate::hooks::typed_number(text, &field.java_type)
        .or_else(|| crate::hooks::convert_checked(&Value::string(text), &field.java_type))
        .ok_or_else(|| not_valid(text, field))
}

/// "Sent Date: 'zz' is not a valid date and time".
fn not_valid(text: &str, field: &SearchField) -> String {
    let kind = match field.java_type.rsplit('.').next().unwrap_or_default() {
        "Timestamp" => "date and time",
        "Date" => "date",
        "Time" => "time",
        "Long" | "Integer" | "Short" | "BigInteger" | "BigDecimal" | "Double" | "Float" => "number",
        "Boolean" => "true or false",
        other => other,
    };
    format!("{}: '{text}' is not a valid {kind}", shown_name(field))
}

/// A field as a message names it: its label, else its name in words.
fn shown_name(field: &SearchField) -> String {
    field.label.clone().unwrap_or_else(|| {
        moqui_lib::string::camel_case_to_pretty(
            JsonKey::split(&field.name).map_or(&*field.name, |(_, rest)| rest.split(':').next().unwrap_or_default()),
        )
    })
}

/// The converted value, or None after adding the message as a validation error of `field`.
fn reported<T>(field: &SearchField, converted: Result<T, String>) -> Option<T> {
    match converted {
        Ok(value) => Some(value),
        Err(message) => {
            (crate::hooks::get().add_validation_error)(&field.name, message);
            None
        }
    }
}

/// A range bound. A date typed into a date-time field covers the whole day: the start of the day
/// for `from`, the last millisecond for `thru`.
fn bound(raw: Option<&Value>, field: &SearchField, day_end: &str) -> Result<Option<Value>, String> {
    let Some(raw) = raw.filter(|raw| !is_empty(raw)) else {
        return Ok(None);
    };
    let Value::String(text) = raw else {
        return Ok(Some(raw.clone()));
    };
    let stamp = field.java_type.ends_with("Timestamp");
    if stamp && text.len() < 12 {
        let widened = Value::string(format!("{text}{day_end}"));
        return crate::hooks::convert_checked(&widened, "Timestamp")
            .map(Some)
            .ok_or_else(|| not_valid(text, field));
    }
    convert(text, field).map(Some)
}

/// The field an `orderByField` part names (`-name`, `^name`, `name DESC`, `UPPER(name)`), as the find reads it.
fn order_field_name(part: &str) -> String {
    moqui_db::sql::OrderBy::parse(part)
        .map(|order| order.field.name)
        .unwrap_or_default()
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => {
            let text = to_plain_string(other);
            !text.is_empty() && text != "false"
        }
    }
}

fn whole(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    if is_empty(value) {
        return None;
    }
    match basic_convert(value, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

#[cfg(test)]
#[path = "search_form_tests.rs"]
mod tests;
