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

//! Database profiles from the `<database>` block. No SQL text and no driver.

use std::collections::BTreeMap;
use std::str::FromStr;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;

use crate::sql::Lock;

/// JDBC `?` placeholder. Every profile uses this. The conf has no attribute for it.
pub const PLACEHOLDER: &str = "?";

/// One `<name-replace original replace>` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameReplace {
    pub original: String,
    pub replace: String,
}

/// One `<database>` profile.
///
/// String fields are `None` when the attribute is absent. XSD defaults are not filled in.
/// `never_nulls` and `use_binary_type_for_blob` are false when absent. Java's `never-try-insert` is not read: an upsert
/// here is one statement ([`crate::sql::insert_or_update`]), or where one does not fit an insert that does nothing on
/// the key ([`crate::sql::insert_if_missing`]), not an insert that may fail and abort the transaction.
/// `default-isolation-level` is the datasource's (`moqui_entity`'s `DatasourceConf`), not read here.
/// `use_foreign_key_indexes`, `use_pk_constraint_names`, `use_foreign_keys`, `use_indexes`, `use_indexes_unique` and
/// `fts_ddl` are true unless the attribute is `false`.
/// `sql_types` holds only that database's `<database-type>` entries.
/// `placeholder` is always [`PLACEHOLDER`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialect {
    pub name: String,
    /// Preserve the pre-compatibility Rust quoted identifiers. Never migrate automatically.
    pub legacy_names: bool,
    pub placeholder: &'static str,
    pub fts_style: Option<String>,
    pub fts_config: Option<String>,
    /// `fts-ddl`: false leaves the full-text column and index of a `text-fts` field to a DBA.
    pub fts_ddl: bool,
    pub join_style: Option<String>,
    pub offset_style: Option<String>,
    pub from_lateral_style: Option<String>,
    pub never_nulls: bool,
    pub use_binary_type_for_blob: bool,
    pub constraint_name_clip_length: Option<u32>,
    pub lb_name: Option<String>,
    pub table_engine: Option<String>,
    pub character_set: Option<String>,
    pub collate: Option<String>,
    pub fk_style: Option<String>,
    /// `use-fk-initially-deferred`: a foreign key is created `INITIALLY DEFERRED`.
    pub use_fk_initially_deferred: bool,
    /// `always-use-constraint-keyword`: a `NOT NULL` column in a create table is `CONSTRAINT NOT NULL`.
    pub always_use_constraint_keyword: bool,
    pub default_test_query: Option<String>,
    pub result_fetch_size: Option<i32>,
    /// Text written in place of `FOR UPDATE`. Empty writes nothing.
    pub for_update: Option<String>,
    /// `for-no-key-update`: text written for a [`Lock::NoKeyUpdate`]. Absent falls back to the `for-update` text, so a
    /// database without the mode locks as for update.
    pub for_no_key_update: Option<String>,
    pub use_foreign_key_indexes: bool,
    pub use_pk_constraint_names: bool,
    /// `use-foreign-keys`: false creates no foreign keys.
    pub use_foreign_keys: bool,
    /// `use-indexes`: false creates no declared indexes.
    pub use_indexes: bool,
    /// `use-indexes-unique`: false creates a declared unique index as a plain one.
    pub use_indexes_unique: bool,
    /// `use-indexes-unique-where-not-null`: a unique index is `CREATE UNIQUE WHERE NOT NULL INDEX` (DB2).
    pub use_indexes_unique_where_not_null: bool,
    /// `<database-type type>` to `sql-type`. A missing type is left for the dictionary default.
    pub sql_types: BTreeMap<String, String>,
    /// `<database-type type>` to its `collate`: the collation of a column of the type, in place of the database's own.
    pub type_collates: BTreeMap<String, String>,
    pub name_replaces: Vec<NameReplace>,
}

impl Dialect {
    /// Whether a for-update select may add `SKIP LOCKED`: Postgres, MySQL 8 and Oracle. Not with a `for-update` text of
    /// the database's own (DB2's `WITH RS`), and not where it writes no lock (SQLite).
    #[must_use]
    pub fn skips_locked(&self) -> bool {
        self.skips_locked_with(Lock::Update)
    }

    /// [`Self::skips_locked`] for a select with `lock`, whose text is `FOR UPDATE` or `FOR NO KEY UPDATE`.
    #[must_use]
    pub fn skips_locked_with(&self, lock: Lock) -> bool {
        let text = self.lock_text(lock).trim();
        matches!(self.name.as_str(), "postgres" | "mysql8" | "oracle")
            && (text.eq_ignore_ascii_case("FOR UPDATE") || text.eq_ignore_ascii_case("FOR NO KEY UPDATE"))
    }

    /// The text a select ends with for `lock`: empty for none, or where the database writes no lock (SQLite's empty
    /// `for-update`). A [`Lock::NoKeyUpdate`] is the `for-no-key-update` text, else the `for-update` one.
    #[must_use]
    pub fn lock_text(&self, lock: Lock) -> &str {
        let update = || self.for_update.as_deref().unwrap_or("FOR UPDATE");
        match lock {
            Lock::None => "",
            Lock::Update => update(),
            Lock::NoKeyUpdate => self.for_no_key_update.as_deref().unwrap_or_else(update),
        }
    }

    /// The fractional digits of seconds a `date-time` column keeps, where the database rounds a finer time stamp
    /// written to it: Postgres's `TIMESTAMP` six, MySQL's `DATETIME(n)` n. `None` where it keeps what it is given (as
    /// text) or is not known.
    #[must_use]
    pub fn timestamp_digits(&self) -> Option<u8> {
        if self.name.starts_with("postgres") {
            return Some(6);
        }
        if self.name.starts_with("mysql") {
            let sql_type = self.sql_type("date-time")?.trim().to_ascii_uppercase();
            let digits = sql_type.strip_prefix("DATETIME")?.trim();
            if digits.is_empty() {
                return Some(0);
            }
            return digits.strip_prefix('(')?.strip_suffix(')')?.trim().parse().ok();
        }
        None
    }

    /// SQL type override for a dictionary type, if this database sets one.
    pub fn sql_type(&self, field_type: &str) -> Option<&str> {
        self.sql_types.get(field_type).map(String::as_str)
    }

    /// A statement whose one row and column is the database server's current time: Oracle selects it `FROM DUAL`, DB2
    /// and Derby have no `SELECT` without a table and use `VALUES`; the others `SELECT CURRENT_TIMESTAMP`. Known by the
    /// profile's name, or its `lb-name` for a profile of another name.
    #[must_use]
    pub fn current_timestamp_sql(&self) -> &'static str {
        let is = |prefix: &str| {
            self.name.starts_with(prefix) || self.lb_name.as_deref().is_some_and(|lb| lb.starts_with(prefix))
        };
        if is("oracle") {
            "SELECT CURRENT_TIMESTAMP FROM DUAL"
        } else if is("db2") {
            "VALUES CURRENT TIMESTAMP"
        } else if is("derby") {
            "VALUES CURRENT_TIMESTAMP"
        } else {
            "SELECT CURRENT_TIMESTAMP"
        }
    }
}

/// `<database>` profiles keyed by `name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialects {
    by_name: BTreeMap<String, Dialect>,
}

impl Dialects {
    /// Load every `<database>` under `database-list`.
    ///
    /// `node` may be that element or a conf root that contains one.
    pub fn load(node: &MNode) -> Result<Self, Error> {
        let list = database_list(node)?;
        let legacy_names = legacy_names(node)?;
        let mut by_name = BTreeMap::new();
        for child in list.named_iter("database") {
            let mut dialect = parse_database(&child)?;
            dialect.legacy_names = legacy_names;
            let name = dialect.name.clone();
            if by_name.contains_key(&name) {
                return Err(at(&child, format!("database \"{name}\" is duplicated")));
            }
            by_name.insert(name, dialect);
        }
        Ok(Self { by_name })
    }

    pub fn get(&self, name: &str) -> Option<&Dialect> {
        self.by_name.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Dialect)> {
        self.by_name.iter().map(|(name, dialect)| (name.as_str(), dialect))
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// Rust-only compatibility switch, shared by the model and SQL dialects.
pub(crate) fn legacy_names(conf: &MNode) -> Result<bool, Error> {
    let raw = conf
        .first_named("entity-facade")
        .and_then(|node| node.attribute("sql-name-style"))
        .unwrap_or_else(|| "java".to_string());
    match raw.as_str() {
        "java" => Ok(false),
        "legacy" => Ok(true),
        other => Err(Error::new(format!(
            "sql-name-style must be java or legacy, found {other}"
        ))),
    }
}

fn database_list(node: &MNode) -> Result<MNode, Error> {
    if node.has_name("database-list") {
        return Ok(node.clone());
    }
    if let Some(list) = node.first_named("database-list") {
        return Ok(list);
    }
    Err(at(node, format!("expected database-list, found {}", node.name())))
}

fn parse_database(node: &MNode) -> Result<Dialect, Error> {
    let name = required(node, "name")?;
    let mut sql_types = BTreeMap::new();
    let mut type_collates = BTreeMap::new();
    let mut name_replaces = Vec::new();
    for child in node.child_iter() {
        match &*child.name_rc() {
            "database-type" => {
                let field_type = required(&child, "type")?;
                let sql_type = required(&child, "sql-type")?;
                if sql_types.contains_key(&field_type) {
                    return Err(at(
                        &child,
                        format!("database \"{name}\" repeats database-type \"{field_type}\""),
                    ));
                }
                if let Some(collate) = optional(&child, "collate") {
                    type_collates.insert(field_type.clone(), collate);
                }
                sql_types.insert(field_type, sql_type);
            }
            "name-replace" => {
                name_replaces.push(NameReplace {
                    original: required(&child, "original")?,
                    replace: required(&child, "replace")?,
                });
            }
            _ => {}
        }
    }
    Ok(Dialect {
        name,
        legacy_names: false,
        placeholder: PLACEHOLDER,
        fts_style: optional(node, "fts-style"),
        fts_config: optional(node, "fts-config"),
        fts_ddl: !matches!(optional(node, "fts-ddl").as_deref(), Some("false")),
        join_style: optional(node, "join-style"),
        offset_style: optional(node, "offset-style"),
        from_lateral_style: optional(node, "from-lateral-style"),
        never_nulls: flag(node, "never-nulls")?,
        use_binary_type_for_blob: flag(node, "use-binary-type-for-blob")?,
        constraint_name_clip_length: optional_int(node, "constraint-name-clip-length")?,
        lb_name: optional(node, "lb-name"),
        table_engine: optional(node, "table-engine"),
        character_set: optional(node, "character-set"),
        collate: optional(node, "collate"),
        fk_style: optional(node, "fk-style"),
        use_fk_initially_deferred: matches!(optional(node, "use-fk-initially-deferred").as_deref(), Some("true")),
        always_use_constraint_keyword: matches!(
            optional(node, "always-use-constraint-keyword").as_deref(),
            Some("true")
        ),
        default_test_query: optional(node, "default-test-query"),
        result_fetch_size: optional_int(node, "result-fetch-size")?,
        // Present and empty means no row lock text at all (SQLite). Absent means `FOR UPDATE`.
        for_update: node.attribute("for-update").map(|value| value.trim().to_string()),
        for_no_key_update: node
            .attribute("for-no-key-update")
            .map(|value| value.trim().to_string()),
        use_foreign_key_indexes: !matches!(optional(node, "use-foreign-key-indexes").as_deref(), Some("false")),
        use_pk_constraint_names: !matches!(optional(node, "use-pk-constraint-names").as_deref(), Some("false")),
        use_foreign_keys: !matches!(optional(node, "use-foreign-keys").as_deref(), Some("false")),
        use_indexes: !matches!(optional(node, "use-indexes").as_deref(), Some("false")),
        use_indexes_unique: !matches!(optional(node, "use-indexes-unique").as_deref(), Some("false")),
        use_indexes_unique_where_not_null: matches!(
            optional(node, "use-indexes-unique-where-not-null").as_deref(),
            Some("true")
        ),
        sql_types,
        type_collates,
        name_replaces,
    })
}

fn optional(node: &MNode, attr: &str) -> Option<String> {
    node.attribute(attr).and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn required(node: &MNode, attr: &str) -> Result<String, Error> {
    optional(node, attr).ok_or_else(|| at(node, format!("{} is missing {attr}", node.name())))
}

fn flag(node: &MNode, attr: &str) -> Result<bool, Error> {
    match optional(node, attr).as_deref() {
        None => Ok(false),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(value) => Err(at(node, format!("{attr} must be true or false, found \"{value}\""))),
    }
}

fn optional_int<T>(node: &MNode, attr: &str) -> Result<Option<T>, Error>
where
    T: FromStr,
{
    let Some(value) = optional(node, attr) else {
        return Ok(None);
    };
    value
        .parse()
        .map(Some)
        .map_err(|_| at(node, format!("{attr} is not a valid integer, found \"{value}\"")))
}

fn at(node: &MNode, message: impl Into<String>) -> Error {
    Error::at(message, node.file_location(), node.line(), node.column())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_timestamp_statement_fits_the_database() {
        let root = MNode::parse_text(
            "sample",
            r#"<moqui-conf><database-list>
                <database name="oracle"/><database name="db2i" lb-name="db2"/><database name="derby"/>
                <database name="postgres"/><database name="corp-ora" lb-name="oracle"/>
            </database-list></moqui-conf>"#,
        )
        .unwrap();
        let dialects = Dialects::load(&root).unwrap();
        let sql = |name: &str| profile(&dialects, name).current_timestamp_sql();
        assert_eq!(sql("oracle"), "SELECT CURRENT_TIMESTAMP FROM DUAL");
        assert_eq!(sql("corp-ora"), "SELECT CURRENT_TIMESTAMP FROM DUAL");
        assert_eq!(sql("db2i"), "VALUES CURRENT TIMESTAMP");
        assert_eq!(sql("derby"), "VALUES CURRENT_TIMESTAMP");
        assert_eq!(sql("postgres"), "SELECT CURRENT_TIMESTAMP");
    }

    fn profile<'a>(dialects: &'a Dialects, name: &str) -> &'a Dialect {
        dialects.get(name).unwrap_or_else(|| panic!("missing database {name}"))
    }

    #[test]
    fn absent_attributes_stay_absent() {
        let root = MNode::parse_text(
            "sample",
            r#"<moqui-conf>
                <database-list>
                    <dictionary-type type="text-medium" java-type="String" default-sql-type="VARCHAR(255)"/>
                    <database name="custom">
                        <database-type type="number-float" sql-type="FLOAT8"/>
                    </database>
                    <database name="flags" never-nulls="false" never-try-insert="false"
                            use-binary-type-for-blob="false" offset-style="fetch"/>
                </database-list>
            </moqui-conf>"#,
        )
        .expect("parse");
        let dialects = Dialects::load(&root).expect("load");
        let custom = profile(&dialects, "custom");
        assert_eq!(custom.placeholder, "?");
        assert!(custom.offset_style.is_none());
        assert!(custom.from_lateral_style.is_none());
        assert!(custom.fts_style.is_none());
        assert!(custom.join_style.is_none());
        assert!(!custom.never_nulls);
        assert!(!custom.use_binary_type_for_blob);
        assert!(custom.constraint_name_clip_length.is_none());
        assert!(custom.result_fetch_size.is_none());
        assert_eq!(custom.sql_type("number-float"), Some("FLOAT8"));
        assert!(custom.sql_type("text-medium").is_none());

        let flags = profile(&dialects, "flags");
        assert!(!flags.never_nulls);
        assert!(!flags.use_binary_type_for_blob);
        assert_eq!(flags.offset_style.as_deref(), Some("fetch"));
    }

    #[test]
    fn a_date_time_column_keeps_its_database_digits() {
        let root = MNode::parse_text(
            "sample",
            r#"<database-list>
                <database name="postgres"/>
                <database name="mysql8"><database-type type="date-time" sql-type="DATETIME(3)"/></database>
                <database name="mysql"><database-type type="date-time" sql-type="DATETIME"/></database>
                <database name="sqlite"><database-type type="date-time" sql-type="TEXT"/></database>
            </database-list>"#,
        )
        .expect("parse");
        let dialects = Dialects::load(&root).expect("load");
        assert_eq!(profile(&dialects, "postgres").timestamp_digits(), Some(6));
        assert_eq!(profile(&dialects, "mysql8").timestamp_digits(), Some(3));
        assert_eq!(profile(&dialects, "mysql").timestamp_digits(), Some(0));
        assert_eq!(profile(&dialects, "sqlite").timestamp_digits(), None);
    }

    #[test]
    fn bad_database_list_is_an_error() {
        let missing = MNode::parse_text("missing", "<moqui-conf/>").expect("parse");
        let err = Dialects::load(&missing).expect_err("missing list");
        assert!(err.message().contains("database-list"), "{err}");

        let duplicated = MNode::parse_text(
            "dup",
            r#"<database-list>
                <database name="postgres"/>
                <database name="postgres" offset-style="limit"/>
            </database-list>"#,
        )
        .expect("parse");
        let err = Dialects::load(&duplicated).expect_err("duplicate");
        assert!(err.message().contains("duplicated"), "{err}");
        assert!(err.message().contains("postgres"), "{err}");

        let bad_flag = MNode::parse_text(
            "flag",
            r#"<database-list><database name="mysql" never-nulls="yes"/></database-list>"#,
        )
        .expect("parse");
        let err = Dialects::load(&bad_flag).expect_err("flag");
        assert!(err.message().contains("never-nulls"), "{err}");

        let bad_type = MNode::parse_text(
            "type",
            r#"<database-list><database name="mysql"><database-type type="id"/></database></database-list>"#,
        )
        .expect("parse");
        let err = Dialects::load(&bad_type).expect_err("sql-type");
        assert!(err.message().contains("sql-type"), "{err}");

        let bad_int = MNode::parse_text(
            "int",
            r#"<database-list><database name="mysql" constraint-name-clip-length="60px"/></database-list>"#,
        )
        .expect("parse");
        let err = Dialects::load(&bad_int).expect_err("clip");
        assert!(err.message().contains("constraint-name-clip-length"), "{err}");
    }
}
