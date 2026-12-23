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

//! SQL for the keys of `type="json"` fields (docs/data/Custom-Fields.md) on Postgres, MySQL and MariaDB, and SQLite.
//!
//! This is the one place a key is written into SQL text. It comes as a [`JsonKey`], which only holds a checked key
//! (letters and digits), and every value is bound.
//!
//! A key has two expressions. The *value* is its whole text, or its number under a number type. The *ordered* one is
//! what a range, an order and the key's own index ([`key_index`]) use, letter for letter the same, as the planner only
//! uses an index whose expression is the query's: for text its first [`ORDERED_CHARS`] characters, since an index entry
//! has a size limit and a value past it would make the write fail. A comparison with a text as long goes on to the whole
//! text where the first characters are the same.
//!
//! An equality on Postgres is a containment (`@>`), which the field's GIN index answers. An equality as text also finds
//! a list that has the value, and `in` a list that has any of them.

use moqui_lib::codec::fnv1a;
use moqui_lib::error::Error;
use moqui_lib::json::to_json;
use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::condition::{like_escape, Column, Condition, FieldRef, OrderBy, Writer, LIKE_ESCAPE};
use super::ident::{is_mysql, is_sqlite, physical_name, quote_column, quote_physical_ident};
use super::statement::{online_create_index, online_drop_index};
use crate::dialect::Dialect;
use crate::json_field::{JsonKey, KeyKind};
use crate::model::EntityDefinition;

/// The characters of a text value a key's index has, and a range and an order read first.
pub const ORDERED_CHARS: usize = 255;

/// What every name of a key's index (and on MariaDB and MySQL 5.7 of its column) starts with.
const KEY_INDEX_PREFIX: &str = "jk_";

/// The databases with SQL for json keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Postgres,
    /// MySQL 8, MySQL 5.7 and MariaDB.
    MySql,
    Sqlite,
}

fn family(dialect: &Dialect) -> Result<Family, Error> {
    if dialect.name.to_ascii_lowercase().starts_with("postgres") {
        Ok(Family::Postgres)
    } else if is_mysql(dialect) {
        Ok(Family::MySql)
    } else if is_sqlite(dialect) {
        Ok(Family::Sqlite)
    } else {
        Err(Error::new(format!(
            "database {} has no SQL for the keys of a json field: it needs Postgres, MySQL, MariaDB or SQLite",
            dialect.name
        )))
    }
}

/// A key of a json field in a query: the field's column as SQL, and the key's expressions.
#[derive(Debug, Clone)]
pub(crate) struct JsonColumn {
    document: String,
    key: JsonKey,
    /// The value's text, whatever its type.
    text: String,
    pub(crate) ordered: String,
}

impl JsonColumn {
    /// Whether `value` is a text the ordered expression has only the first characters of, or all but none to spare: a
    /// stored text that begins with it may go on.
    fn is_long(&self, value: &Value) -> Result<bool, Error> {
        Ok(self.key.kind() == KeyKind::Text
            && !value.is_null()
            && self.key.text_of(value)?.chars().count() >= ORDERED_CHARS)
    }

    /// The expression an order goes on to where the ordered one is the same: the whole text, unless the key's type is
    /// short by nature. With it a find of the first rows reads every row that has the last value of them. On MySQL and
    /// MariaDB there is none, as they read no index for an order it is only the first part of.
    pub(crate) fn tie_break(&self, dialect: &Dialect) -> Option<&str> {
        (!self.key.is_short() && !is_mysql(dialect)).then_some(self.text.as_str())
    }
}

/// The column of `key` in the json document `document`, the field's column as the query names it.
pub(crate) fn json_column(dialect: &Dialect, document: &str, key: &JsonKey) -> Result<Column, Error> {
    let (text, ordered) = expressions(dialect, document, key)?;
    let number = key.kind() == KeyKind::Number;
    Ok(Column {
        sql: if number { ordered.clone() } else { text.clone() },
        text: Some(!number),
        java_type: Some(key.java_type().to_string()),
        fts: None,
        json: Some(Box::new(JsonColumn {
            document: document.to_string(),
            key: key.clone(),
            text,
            ordered,
        })),
    })
}

/// `sql`, a json key's value, in `order_by` of a select that is distinct or has groups (`grouped`), which is ordered by
/// what it selects. MySQL takes that as it is there, but not a function of it, as an order that ignores case has: the
/// one value of a group, or of a distinct row on MySQL 8, it takes. MariaDB has no `ANY_VALUE`, and takes the function.
pub(super) fn selected_key(
    dialect: &Dialect,
    sql: String,
    field: &FieldRef,
    order_by: &[OrderBy],
    grouped: bool,
) -> String {
    let cased = order_by
        .iter()
        .any(|entry| entry.case.is_some() && entry.field == *field);
    if cased && grouped && is_mysql(dialect) {
        format!("MIN({sql})")
    } else if cased && dialect.name == "mysql8" {
        format!("ANY_VALUE({sql})")
    } else {
        sql
    }
}

/// The text expression of `key` in `document`, and the one a range, an order and its index use.
fn expressions(dialect: &Dialect, document: &str, key: &JsonKey) -> Result<(String, String), Error> {
    let name = key.key();
    let number = key.kind() == KeyKind::Number;
    Ok(match family(dialect)? {
        Family::Postgres => {
            let text = format!("({document} ->> '{name}')");
            let ordered = if number {
                format!(
                    "(CASE WHEN {text} ~ '^-{{0,1}}[0-9]{{1,40}}([.][0-9]{{1,40}}){{0,1}}$' THEN {text}::numeric END)"
                )
            } else {
                format!("left({text}, {ORDERED_CHARS})")
            };
            (text, ordered)
        }
        Family::MySql => {
            let text = format!("JSON_UNQUOTE(JSON_EXTRACT({document}, '$.{name}'))");
            let ordered = if number {
                // `$` is also before a line feed at the end
                format!(
                    "CAST(CASE WHEN {text} REGEXP '^-{{0,1}}[0-9]{{1,35}}([.][0-9]{{1,30}}){{0,1}}$' \
                     AND {text} NOT REGEXP '[^-.0-9]' THEN {text} END AS DECIMAL(65,30))"
                )
            } else {
                // the character set is named: without it the cast is to the connection's, and the index's expression not
                // the query's
                format!(
                    "(CAST(LEFT({text}, {ORDERED_CHARS}) AS CHAR({ORDERED_CHARS}) CHARACTER SET utf8mb4) COLLATE \
                     utf8mb4_bin)"
                )
            };
            (text, ordered)
        }
        Family::Sqlite => {
            let text = format!("CAST(json_extract({document}, '$.{name}') AS TEXT)");
            let ordered = if number {
                // digits, a minus only before them and one point only between them
                format!(
                    "(CASE WHEN ({text} GLOB '[0-9]*' OR {text} GLOB '-[0-9]*') AND {text} GLOB '*[0-9]' \
                     AND {text} NOT GLOB '*[^-.0-9]*' AND {text} NOT GLOB '?*-*' AND {text} NOT GLOB '*.*.*' \
                     THEN CAST({text} AS NUMERIC) END)"
                )
            } else {
                format!("substr({text}, 1, {ORDERED_CHARS})")
            };
            (text, ordered)
        }
    })
}

/// The first [`ORDERED_CHARS`] characters of `text`.
fn ordered_text(text: &str) -> String {
    text.chars().take(ORDERED_CHARS).collect()
}

/// A value's text as a whole number, when it is one as a json field stores it.
fn whole(text: &str) -> Option<i64> {
    text.parse::<i64>().ok().filter(|number| number.to_string() == text)
}

/// `{"key": value}` as JSON text.
fn member(key: &str, value: Value) -> Value {
    let mut entries = ValueMap::default();
    entries.insert(key.to_string(), value);
    Value::String(to_json(&Value::Map(entries)).to_string())
}

/// The opposite of `condition` with its `NOT` taken down to each comparison, when it compares a json key: the plain
/// `NOT` of an equality would also find the rows without a value, since a document that does not contain one is a no,
/// where SQL's equality with a null is neither. `None` when the `NOT` is right as it is.
#[must_use]
pub fn json_negation(condition: &Condition) -> Option<Condition> {
    let json = |field: &FieldRef| JsonKey::split(&field.name).is_some();
    let down = |list: &[Condition]| -> Option<Vec<Condition>> {
        list.iter().any(compares_json).then(|| {
            list.iter()
                .map(|part| json_negation(part).unwrap_or_else(|| Condition::negate(part.clone())))
                .collect()
        })
    };
    match condition {
        Condition::Equals(field, value) if json(field) => Some(Condition::NotEquals(field.clone(), value.clone())),
        Condition::NotEquals(field, value) if json(field) => Some(Condition::Equals(field.clone(), value.clone())),
        Condition::In(field, values) if json(field) => Some(Condition::NotIn(field.clone(), values.clone())),
        Condition::NotIn(field, values) if json(field) => Some(Condition::In(field.clone(), values.clone())),
        Condition::IgnoreCase(inner) => json_negation(inner).map(Condition::ignore_case),
        Condition::And(list) => down(list).map(Condition::Or),
        Condition::Or(list) => down(list).map(Condition::And),
        Condition::Not(inner) if compares_json(inner) => Some(inner.as_ref().clone()),
        _ => None,
    }
}

/// Whether a comparison in `condition` is of a json key.
fn compares_json(condition: &Condition) -> bool {
    match condition {
        Condition::And(list) | Condition::Or(list) => list.iter().any(compares_json),
        Condition::Not(inner) | Condition::IgnoreCase(inner) => compares_json(inner),
        other => other
            .compared_field()
            .is_some_and(|field| JsonKey::split(&field.name).is_some()),
    }
}

impl Writer<'_> {
    /// One comparison of a json key. `column` is [`json_column`]'s, `json` its key.
    pub(crate) fn compare_json(
        &mut self,
        condition: &Condition,
        column: &Column,
        json: &JsonColumn,
        ignore_case: bool,
    ) -> Result<(), Error> {
        let null = |out: &mut Self, is_null: bool| {
            out.push(&column.sql);
            out.push(if is_null { " IS NULL" } else { " IS NOT NULL" });
        };
        match condition {
            Condition::IsNull(_) => null(self, true),
            Condition::IsNotNull(_) => null(self, false),
            Condition::Equals(_, value)
            | Condition::Like(_, value)
            | Condition::Contains(_, value)
            | Condition::Begins(_, value)
                if value.is_null() =>
            {
                null(self, true);
            }
            Condition::NotEquals(_, value) | Condition::NotLike(_, value) | Condition::NotContains(_, value)
                if value.is_null() =>
            {
                null(self, false);
            }
            Condition::Between(_, low, high) if low.is_null() && high.is_null() => null(self, true),
            Condition::NotBetween(_, low, high) if low.is_null() && high.is_null() => null(self, false),
            Condition::Equals(_, value) => self.json_equals(json, std::slice::from_ref(value), ignore_case)?,
            Condition::NotEquals(_, value) => {
                self.json_differs(column, json, std::slice::from_ref(value), ignore_case)?;
            }
            // as SQL's `IN`, a null among the values matches nothing
            Condition::In(_, values) if values.iter().all(Value::is_null) => self.push("1 = 0"),
            Condition::In(_, values) => self.json_equals(json, values, ignore_case)?,
            Condition::NotIn(_, values) if values.is_empty() => self.push("1 = 1"),
            Condition::NotIn(_, values) if values.iter().any(Value::is_null) => self.push("1 = 0"),
            Condition::NotIn(_, values) => self.json_differs(column, json, values, ignore_case)?,
            Condition::Less(_, value) => self.json_range(json, "<", value, ignore_case)?,
            Condition::Greater(_, value) => self.json_range(json, ">", value, ignore_case)?,
            Condition::LessEqual(_, value) => self.json_range(json, "<=", value, ignore_case)?,
            Condition::GreaterEqual(_, value) => self.json_range(json, ">=", value, ignore_case)?,
            Condition::Between(_, low, high) | Condition::NotBetween(_, low, high)
                if json.is_long(low)? || json.is_long(high)? =>
            {
                let (from, and, to) = match condition {
                    Condition::Between(..) => (">=", " AND ", "<="),
                    _ => ("<", " OR ", ">"),
                };
                self.push("(");
                self.json_range(json, from, low, ignore_case)?;
                self.push(and);
                self.json_range(json, to, high, ignore_case)?;
                self.push(")");
            }
            Condition::Between(_, low, high) | Condition::NotBetween(_, low, high) => {
                let not = matches!(condition, Condition::NotBetween(..));
                self.json_range(json, if not { "NOT BETWEEN" } else { "BETWEEN" }, low, ignore_case)?;
                self.push(" AND ");
                self.json_operand(json, high, ignore_case)?;
            }
            Condition::Like(_, value) => self.json_like(json, "LIKE", &to_plain_string(value), false, ignore_case),
            Condition::NotLike(_, value) => {
                self.json_like(json, "NOT LIKE", &to_plain_string(value), false, ignore_case);
            }
            Condition::Contains(_, value) => {
                let pattern = format!("%{}%", like_escape(self.dialect, &to_plain_string(value)));
                self.json_like(json, "LIKE", &pattern, true, ignore_case);
            }
            Condition::NotContains(_, value) => {
                let pattern = format!("%{}%", like_escape(self.dialect, &to_plain_string(value)));
                self.json_like(json, "NOT LIKE", &pattern, true, ignore_case);
            }
            Condition::Begins(_, value) => {
                let pattern = format!("{}%", like_escape(self.dialect, &to_plain_string(value)));
                self.json_like(json, "LIKE", &pattern, true, ignore_case);
            }
            _ => {
                return Err(Error::new(format!(
                    "a comparison of {} that a key of a json field does not have",
                    json.key.name()
                )))
            }
        }
        Ok(())
    }

    fn folded(&mut self, sql: &str, ignore_case: bool) {
        if ignore_case {
            self.push("UPPER(");
            self.push(sql);
            self.push(")");
        } else {
            self.push(sql);
        }
    }

    fn json_like(&mut self, json: &JsonColumn, operator: &str, pattern: &str, escaped: bool, ignore_case: bool) {
        self.folded(&json.text, ignore_case);
        self.push(" ");
        self.push(operator);
        self.push(" ");
        self.bind(Value::String(if ignore_case {
            pattern.to_uppercase()
        } else {
            pattern.to_string()
        }));
        if escaped {
            self.push(" ESCAPE '");
            self.push(LIKE_ESCAPE);
            self.push("'");
        }
    }

    fn json_range(&mut self, json: &JsonColumn, operator: &str, value: &Value, ignore_case: bool) -> Result<(), Error> {
        if json.is_long(value)? {
            // the first characters as a range of the index, and where they are the same the whole text
            self.push("(");
            self.folded(&json.ordered, ignore_case);
            self.push(if operator.starts_with('<') { " <= " } else { " >= " });
            self.json_operand(json, value, ignore_case)?;
            self.push(" AND (");
            self.folded(&json.ordered, ignore_case);
            self.push(" <> ");
            self.json_operand(json, value, ignore_case)?;
            self.push(" OR ");
            self.folded(&json.text, ignore_case);
            self.push(" ");
            self.push(operator);
            self.push(" ");
            let text = json.key.text_of(value)?;
            self.bind(Value::String(if ignore_case { text.to_uppercase() } else { text }));
            self.push("))");
            return Ok(());
        }
        self.folded(&json.ordered, ignore_case && json.key.kind() == KeyKind::Text);
        self.push(" ");
        self.push(operator);
        self.push(" ");
        self.json_operand(json, value, ignore_case)
    }

    /// A value beside the ordered expression, in its type.
    fn json_operand(&mut self, json: &JsonColumn, value: &Value, ignore_case: bool) -> Result<(), Error> {
        if value.is_null() {
            self.bind(Value::Null);
            return Ok(());
        }
        let text = json.key.text_of(value)?;
        if json.key.kind() != KeyKind::Number {
            let text = ordered_text(&text);
            self.bind(Value::String(if ignore_case && json.key.kind() == KeyKind::Text {
                text.to_uppercase()
            } else {
                text
            }));
            return Ok(());
        }
        // the number bound as text, in a cast: beside an expression MySQL would compare text as a double, and SQLite
        // as text
        self.push("CAST(");
        self.bind(Value::String(text));
        self.push(match family(self.dialect)? {
            Family::MySql => " AS DECIMAL(65,30))",
            Family::Postgres | Family::Sqlite => " AS NUMERIC)",
        });
        Ok(())
    }

    /// Not equal, as SQL's `<>`: a key with no value is neither equal nor not.
    fn json_differs(
        &mut self,
        column: &Column,
        json: &JsonColumn,
        values: &[Value],
        ignore_case: bool,
    ) -> Result<(), Error> {
        self.push("(");
        self.push(&column.sql);
        self.push(" IS NOT NULL AND NOT ");
        self.json_equals(json, values, ignore_case)?;
        self.push(")");
        Ok(())
    }

    /// The key's value is any of `values` (nulls left out), or as text is a list that has any of them.
    fn json_equals(&mut self, json: &JsonColumn, values: &[Value], ignore_case: bool) -> Result<(), Error> {
        let kind = json.key.kind();
        let texts = values
            .iter()
            .filter(|value| !value.is_null())
            .map(|value| json.key.text_of(value))
            .collect::<Result<Vec<_>, _>>()?;
        self.push("(");
        if ignore_case && kind == KeyKind::Text {
            for (at, text) in texts.iter().enumerate() {
                self.or(at);
                self.folded(&json.text, true);
                self.push(" = ");
                self.bind(Value::String(text.to_uppercase()));
            }
            self.json_list_has(json, &texts, family(self.dialect)?, true);
            self.push(")");
            return Ok(());
        }
        match family(self.dialect)? {
            Family::Postgres => {
                let name = json.key.key();
                let mut at = 0;
                for text in &texts {
                    let mut forms = vec![member(name, Value::string(text))];
                    if matches!(kind, KeyKind::Text | KeyKind::Number) {
                        forms.extend(whole(text).map(|number| member(name, Value::I64(number))));
                    }
                    if kind == KeyKind::Text {
                        forms.push(member(name, Value::List(vec![Value::string(text)])));
                    }
                    for form in forms {
                        self.or(at);
                        at += 1;
                        self.push(&json.document);
                        self.push(" @> CAST(");
                        self.bind(form);
                        self.push(" AS jsonb)");
                    }
                }
            }
            family => {
                for (at, (text, value)) in texts
                    .iter()
                    .zip(values.iter().filter(|value| !value.is_null()))
                    .enumerate()
                {
                    self.or(at);
                    // the indexed expression has the first characters only, so a text as long is compared whole
                    let short = kind != KeyKind::Text || text.chars().count() < ORDERED_CHARS;
                    self.push(if short { &json.ordered } else { &json.text });
                    self.push(" = ");
                    if short {
                        self.json_operand(json, value, false)?;
                    } else {
                        self.bind(Value::string(text));
                    }
                }
                if kind == KeyKind::Text {
                    self.json_list_has(json, &texts, family, false);
                }
            }
        }
        self.push(")");
        Ok(())
    }

    fn or(&mut self, at: usize) {
        if at > 0 {
            self.push(" OR ");
        }
    }

    /// `OR` the value is a list that has any of `texts`. A list's text starts with `[`: a range, not a `LIKE`, so that
    /// the key's index leaves out the rows with one value (`]` is the second character after `[`; the one between only
    /// adds rows to look at). To ignore case the list is read from its JSON text in lower case, which is still JSON: its
    /// escapes are.
    fn json_list_has(&mut self, json: &JsonColumn, texts: &[String], family: Family, ignore_case: bool) {
        let name = json.key.key();
        let document = &json.document;
        if family == Family::Postgres {
            self.push(&format!(
                " OR (CASE WHEN jsonb_typeof({document} -> '{name}') = 'array' THEN "
            ));
            for (at, text) in texts.iter().enumerate() {
                self.or(at);
                self.push(&format!("CAST(LOWER({}) AS jsonb) @> CAST(", json.text));
                self.bind(Value::String(to_json(&Value::String(text.to_lowercase())).to_string()));
                self.push(" AS jsonb)");
            }
            self.push(" ELSE FALSE END)");
            return;
        }
        self.push(&format!(" OR ({0} >= '[' AND {0} < ']' AND ", json.ordered));
        if family == Family::Sqlite {
            let listed = if ignore_case {
                "LOWER(listed.value)"
            } else {
                "listed.value"
            };
            self.push(&format!(
                "EXISTS (SELECT 1 FROM json_each({document}, '$.{name}') AS listed WHERE {listed} IN ("
            ));
            for (at, text) in texts.iter().enumerate() {
                if at > 0 {
                    self.push(", ");
                }
                self.bind(Value::String(if ignore_case {
                    text.to_lowercase()
                } else {
                    text.clone()
                }));
            }
            self.push(")))");
            return;
        }
        self.push("(");
        for (at, text) in texts.iter().enumerate() {
            self.or(at);
            if ignore_case {
                self.push(&format!("JSON_CONTAINS(LOWER(JSON_EXTRACT({document}, '$.{name}')), "));
                self.bind(Value::String(to_json(&Value::String(text.to_lowercase())).to_string()));
                self.push(")");
            } else {
                self.push(&format!("JSON_CONTAINS({document}, "));
                self.bind(Value::String(to_json(&Value::string(text)).to_string()));
                self.push(&format!(", '$.{name}')"));
            }
        }
        self.push("))");
    }
}

/// The value an update gives a json column: `patch`, a placeholder or another row's column, merged into what `column`
/// holds now, as a JSON merge patch (RFC 7396). A key whose value is null goes, every key the patch does not have stays,
/// and a column left with no key is null. A null patch changes nothing.
///
/// # Errors
///
/// Returns an error for a database without the functions: replacing the document there would undo the change of another
/// transaction to another key.
pub(crate) fn merge_expression(dialect: &Dialect, column: &str, patch: &str) -> Result<String, Error> {
    Ok(match family(dialect)? {
        // `jsonb_strip_nulls` removes the keys the patch sets to null; no stored value is a null or has one inside
        Family::Postgres => format!(
            "NULLIF(jsonb_strip_nulls(COALESCE({column}, '{{}}'::jsonb) || COALESCE(CAST({patch} AS jsonb), \
             '{{}}'::jsonb)), '{{}}'::jsonb)"
        ),
        // MariaDB's merge skips keys of the patch once it has removed the first key of the document, so a member no key
        // can have (`_`) is put before them, and removed after
        Family::MySql => format!(
            "NULLIF(JSON_REMOVE(JSON_MERGE_PATCH(JSON_OBJECT('_', 0), COALESCE({column}, JSON_OBJECT()), \
             COALESCE({patch}, JSON_OBJECT())), '$._'), JSON_OBJECT())"
        ),
        Family::Sqlite => {
            format!("NULLIF(json_patch(COALESCE({column}, '{{}}'), COALESCE({patch}, '{{}}')), '{{}}')")
        }
    })
}

/// The index of one key of a json field: its name, and the statements that make and drop it online (writes go on), each
/// run after the one before it and in no transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyIndex {
    pub name: String,
    pub create: Vec<String>,
    pub drop: Vec<String>,
}

/// The index a range, an order and (off Postgres, whose GIN index has them) an equality on `key` use. On Postgres and
/// SQLite it is on the key's expression. On MySQL and MariaDB it is on a generated column of that expression: an index
/// on the expression itself, which only MySQL 8 has, is made under a lock that stops writes. MySQL, and MariaDB from
/// 11.8, use the column's index for a query with the expression; an older MariaDB does not.
///
/// # Errors
///
/// Returns an error for a field that is not a json field of `entity`, a view, or a database without them.
pub fn key_index(entity: &EntityDefinition, key: &JsonKey, dialect: &Dialect) -> Result<KeyIndex, Error> {
    let field = entity
        .field(key.field())
        .filter(|field| field.is_json())
        .ok_or_else(|| Error::new(format!("{} has no json field {}", entity.full_name, key.field())))?;
    let family = family(dialect)?;
    let (_, ordered) = expressions(dialect, &quote_column(dialect, &field.column_name), key)?;
    let number = key.kind() == KeyKind::Number;
    let shown: String = key.key().chars().take(30).collect::<String>().to_ascii_lowercase();
    let hash = fnv1a(format!("{}.{}.{}.{number}", entity.table_name, field.column_name, key.key()).as_bytes());
    let name = physical_name(dialect, &format!("{KEY_INDEX_PREFIX}{shown}_{hash:016x}"));
    let table = quote_physical_ident(dialect, &entity.table_name);
    let index = quote_physical_ident(dialect, &name);
    let on_expression = format!("CREATE INDEX {index} ON {table} (({ordered}))");
    let (create, drop) = match family {
        Family::MySql => {
            let column_type = if number {
                "DECIMAL(65,30)".to_string()
            } else {
                format!("VARCHAR({ORDERED_CHARS}) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
            };
            let online = "ALGORITHM=INPLACE, LOCK=NONE";
            (
                vec![
                    format!(
                        "ALTER TABLE {table} ADD COLUMN {index} {column_type} GENERATED ALWAYS AS ({ordered}) VIRTUAL, \
                         {online}"
                    ),
                    format!("ALTER TABLE {table} ADD INDEX {index} ({index}), {online}"),
                ],
                vec![
                    format!("ALTER TABLE {table} DROP INDEX {index}, {online}"),
                    format!("ALTER TABLE {table} DROP COLUMN {index}, {online}"),
                ],
            )
        }
        Family::Postgres => (
            vec![online_create_index(&on_expression, true)],
            vec![online_drop_index(dialect, true, &entity.table_name, &name)],
        ),
        Family::Sqlite => (vec![on_expression], vec![format!("DROP INDEX IF EXISTS {index}")]),
    };
    Ok(KeyIndex { name, create, drop })
}

/// Whether `name` is one [`key_index`] gives, of an index or a generated column: the schema comparison leaves it out, as
/// no entity definition says which keys have an index.
#[must_use]
pub fn is_key_index_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.strip_prefix(KEY_INDEX_PREFIX)
        .and_then(|rest| rest.rsplit_once('_'))
        .is_some_and(|(key, hash)| {
            !key.is_empty() && hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}
