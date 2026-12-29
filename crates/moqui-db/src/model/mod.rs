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

//! Entity definitions parsed from `MNode`. No SQL and no driver.
//!
//! The model keeps no `MNode`, so a loaded model is `Send` and `Sync`.

mod condition;
mod view;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use moqui_lib::node::MNode;

pub use condition::{ConditionGroup, ConditionItem, DateFilter, ECondition, EntityConditionDef};
pub use view::{
    prefixed_name, AliasAll, AliasExpr, CaseAlias, ComplexAlias, ComplexField, ComplexPart, FieldAlias, MemberEntity,
    MemberKey, PqAlias, SubSelect, AGGREGATE_FUNCTIONS,
};

use crate::json_field::{JsonKey, CUSTOM_FIELDS, JSON_TYPE};
use view::SourceField;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryType {
    pub type_name: String,
    pub java_type: String,
    pub default_sql_type: String,
}

/// The attribute of [`GenericUse`].
const GENERIC_ACCESS: &str = "generic-access";

/// What the generic tools (entity REST, Service REST entity resources, the data pages and grid, data loads and entity
/// sync of a request, ETL, generic and nested entity-auto calls) may do with an entity: its `generic-access`. The
/// entity's own services and screens, and component, command line and full backup loads, are not held to it. Ordered
/// from open to closed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum GenericUse {
    /// Read and written: `any`, the default.
    #[default]
    Any,
    /// Read, and written only by its own services: `read`.
    Read,
    /// Neither: `none`.
    Closed,
}

impl GenericUse {
    /// The attribute's value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Read => "read",
            Self::Closed => "none",
        }
    }

    /// What `node` says, `None` when it does not. A value that is none of the three is logged and closes the entity.
    fn said(node: &MNode) -> Option<Self> {
        let text = optional_attr(node, GENERIC_ACCESS)?;
        Some(match text.as_str() {
            "any" => Self::Any,
            "read" => Self::Read,
            "none" => Self::Closed,
            _ => {
                tracing::error!(
                    "Entity {} has {GENERIC_ACCESS} {text}, which is not any, read or none: taken as none",
                    optional_attr(node, "entity-name").unwrap_or_default()
                );
                Self::Closed
            }
        })
    }
}

/// What the open screens that show an entity's records are told of them (`watch` on the entity, docs/logic/Entity-Watch.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchUse {
    /// Nothing: its records are not watched.
    Off,
    /// That they changed, and never who else has one open.
    Changes,
    /// That they changed, and who else has one open.
    Full,
}

impl WatchUse {
    /// What `node` says, `None` when it does not. A value that is none of the three is logged and taken as `changes`, which
    /// shows nobody.
    fn said(node: &MNode) -> Option<Self> {
        let text = optional_attr(node, "watch")?;
        Some(match text.as_str() {
            "true" => Self::Full,
            "changes" => Self::Changes,
            "false" => Self::Off,
            _ => {
                tracing::error!(
                    "Entity {} has watch {text}, which is not true, changes or false: taken as changes",
                    optional_attr(node, "entity-name").unwrap_or_default()
                );
                Self::Changes
            }
        })
    }
}

/// How a decrypt of an encrypted field is logged (`audit` on the field, plans/archive/Sealed-Secrets.md §3.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldAudit {
    /// One line for each read (the default).
    #[default]
    Log,
    /// One line for each read, and the read fails when its line cannot be written.
    Required,
    /// Read on a hot path (a second factor at sign-in, a SIP verifier): counted per minute and caller, not a line each.
    Count,
}

impl FieldAudit {
    /// The attribute's value: `log`, `required` or `count`; anything else (or none) is `log`.
    #[must_use]
    pub fn parse(text: Option<&str>) -> Self {
        match text {
            Some("required") => Self::Required,
            Some("count") => Self::Count,
            _ => Self::Log,
        }
    }
}

/// `not_null` is the attribute only. A primary key does not set it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FieldDefinition {
    pub name: String,
    /// `column-name`, or Java's upper-case underscored field name (before database folding).
    pub column_name: String,
    pub field_type: String,
    /// Dictionary Java type of `field_type`.
    pub java_type: String,
    pub is_pk: bool,
    pub encrypt: bool,
    /// `index="blind"` on an encrypted field: it is found by value (plans/archive/Sealed-Secrets.md §3.2, Blind index).
    pub blind_index: bool,
    /// `audit` on an encrypted field: how a decrypt of it is logged (plans/archive/Sealed-Secrets.md §3.10, A decrypt log).
    pub audit: FieldAudit,
    /// `audit-hmac="true"` on an encrypted field of high entropy (a token, a key): its decrypt log line carries an HMAC
    /// of the value under the audit key, so a known value can be matched. Off by default: a guessable value (a PIN, a
    /// password) gets none, as a holder of the audit key could guess it.
    pub audit_hmac: bool,
    /// `ai-opt-out`: the field's text reaches no model tool (Assist's data reads, `propose#AiFieldValue`, an
    /// approval's record; design-people PE-21).
    pub ai_opt_out: bool,
    /// Include this plain business identifier on every audit row of the write.
    pub audit_identity: bool,
    pub enable_audit_log: Option<String>,
    pub enable_localization: bool,
    pub create_only: bool,
    pub default_value: Option<String>,
    pub not_null: bool,
    /// Hidden by default in the data tools. Storage and access stay unchanged.
    pub deprecated: bool,
}

/// The dictionary type of a vector field ([`VectorField`]).
pub const VECTOR_TYPE: &str = "vector";

/// A `type="vector"` field (docs/data/Vector-Search.md): an embedding of the row, kept in a column the framework adds
/// beside the table where the database has `pgvector`, and found with a nearest find. It is not among
/// [`EntityDefinition::fields`], so no select, write, cache, form, export or service parameter carries it. Its size and
/// model come from the embedding profile it names, in the conf.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VectorField {
    pub name: String,
    /// `column-name`, or the upper-case underscored field name (before database folding). Its three companion columns
    /// are this name with `_MODEL`, `_AT` and `_HASH`.
    pub column_name: String,
    /// `embed-profile`: the conf's `embedding-profile` of that name; `default` when the field names none.
    pub profile: String,
    /// `embed-from`: the text fields of the entity the framework embeds, in this order. Empty: the application sets
    /// the vector.
    pub embed_from: Vec<String>,
    /// `vector-index`: false only for `none`, which leaves out the nearest-neighbor index (an exact scan).
    pub index: bool,
}

impl VectorField {
    /// Whether the framework fills the vector (the field names source fields).
    #[must_use]
    pub fn framework_filled(&self) -> bool {
        !self.embed_from.is_empty()
    }
}

impl FieldDefinition {
    /// Provenance on a stored row. A similarly named key or business field of another type is unaffected.
    pub fn is_creation_stamp(&self) -> bool {
        !self.is_pk
            && matches!(
                (self.name.as_str(), self.field_type.as_str()),
                ("createdDate", "date-time") | ("createdByUserId", "id")
            )
    }

    /// True when the Java type is a string, which is when Java applies `UPPER()` for ignore-case.
    pub fn is_text(&self) -> bool {
        is_text_java_type(&self.java_type)
    }

    /// A `type="json"` field, whose value is a map ([`crate::json_field`]).
    pub fn is_json(&self) -> bool {
        self.field_type == JSON_TYPE
    }
}

pub(crate) fn is_text_java_type(java_type: &str) -> bool {
    java_type == "String" || java_type == "java.lang.String"
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyMap {
    pub field_name: String,
    pub related: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyValue {
    pub related: String,
    pub value: String,
}

/// `name` is `title#fullName`, or the related entity's full name when there is no title.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Relationship {
    pub name: String,
    pub relationship_type: String,
    pub related: String,
    pub related_entity_name: String,
    pub title: Option<String>,
    pub short_alias: Option<String>,
    pub fk_name: Option<String>,
    pub is_auto_reverse: bool,
    pub mutable: bool,
    /// `key-map` as written.
    pub key_map: Vec<KeyMap>,
    /// Field on this entity to field on the related entity, expanded as Java
    /// `getRelationshipExpandedKeyMapInternal` does. Filled at load.
    pub key_pairs: Vec<(String, String)>,
    pub key_values: Vec<KeyValue>,
    /// `filter-through`, as written: the entity filters hold a row of this entity as they hold the related record. What a
    /// find goes by is [`EntityDefinition::filter_parents`].
    pub filter_through: Option<FilterThrough>,
    pub filter_empty: FilterEmpty,
}

/// How much the record of a marked relationship says of who may see a row (`relationship@filter-through`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterThrough {
    /// The row is seen by those who may see the related record, and the record of each other relationship marked so.
    All,
    /// The record of one of the relationships marked so is enough.
    Any,
    /// Another text than the attribute takes.
    Invalid,
}

impl FilterThrough {
    fn parse(text: Option<&str>) -> Option<Self> {
        Some(match text.filter(|text| !text.is_empty())? {
            "all" => Self::All,
            "any" => Self::Any,
            _ => Self::Invalid,
        })
    }
}

/// Who finds a row that names no record by a marked relationship (`relationship@filter-empty`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterEmpty {
    /// Nobody a filter set holds.
    #[default]
    Nobody,
    /// All; one a filter set holds does not write it.
    Shared,
}

/// The records whose entity filters hold the rows of an entity, by its marked relationships ([`FilterThrough`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FilterParents {
    /// No relationship is marked.
    #[default]
    None,
    Held(Vec<FilterParent>),
    /// A mark does not lead to one record of another entity ([`EntityModel::problems`]): who may see a row is not known, so
    /// under a filter set nobody does.
    Invalid,
}

/// One entity whose filters hold the rows of another ([`FilterParents`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterParent {
    /// The full name.
    pub entity_name: String,
    /// Field of the held entity to primary key field of this one, for the whole key.
    pub key_pairs: Vec<(String, String)>,
    pub through: FilterThrough,
    pub empty: FilterEmpty,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexDefinition {
    pub name: String,
    pub unique: bool,
    /// The key fields, in order.
    pub fields: Vec<String>,
    /// The fields of `fields` kept in descending order (`index-field@descending`).
    pub descending: Vec<String>,
    /// `include-field`: fields stored in the index but not part of its key.
    pub include: Vec<String>,
    /// `nulls-equal` on a unique index: two rows with the same values and an empty field are the same key.
    pub nulls_equal: bool,
    pub method: IndexMethod,
    /// `econdition` elements, all of which a row in the index meets: a partial index.
    pub conditions: Vec<IndexCondition>,
}

/// How an index is kept (`index@method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IndexMethod {
    #[default]
    Btree,
    /// A small summary of each range of pages, for a column whose values follow the order rows are written in.
    Brin,
    /// Every key and value of a json field, for an equality on any of its keys. Postgres only: no index elsewhere.
    Gin,
}

/// One condition of a partial index: a field against nothing or a literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexCondition {
    pub field_name: String,
    pub operator: IndexOperator,
    /// Empty for the null tests.
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexOperator {
    IsNull,
    IsNotNull,
    Equals,
    NotEquals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterDetail {
    pub relationship: String,
    pub use_master: Option<String>,
    pub details: Vec<MasterDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterDefinition {
    pub name: String,
    pub details: Vec<MasterDetail>,
}

#[derive(Clone, Default)]
pub struct EntityDefinition {
    pub entity_name: String,
    pub package_name: String,
    pub full_name: String,
    /// `table-name`, or Java's upper-case underscored entity name (before database folding).
    pub table_name: String,
    pub group: Option<String>,
    pub entity_use: String,
    /// `use` is written on it, and not the default of an entity that says none.
    pub entity_use_said: bool,
    pub cache: String,
    pub authorize_skip: String,
    /// `generic-access`, `None` when the definition does not say.
    pub generic_access: Option<GenericUse>,
    /// `watch`, `None` when the definition does not say: [`EntityDefinition::watch_use`].
    pub watch: Option<WatchUse>,
    pub create_only: bool,
    pub enable_audit_log: Option<String>,
    pub sequence_bank_size: u64,
    pub sequence_primary_stagger: u64,
    pub sequence_primary_prefix: Option<String>,
    pub sequence_primary_use_uuid: bool,
    pub sequence_secondary_padded_length: u64,
    /// Retained for existing callers. The data tools hide it by default.
    pub deprecated: bool,
    /// Reproducible from a separate source. May be replaced under a new name during an upgrade.
    pub rebuilt: bool,
    /// Cluster or session state. Keys must still work for both versions during a rolling upgrade.
    pub runtime: bool,
    /// On status changes, read this field from the stored row. An empty value selects Default.
    pub status_flow_field: Option<String>,
    pub optimistic_lock: bool,
    pub no_update_stamp: bool,
    pub has_dependents: bool,
    pub is_view: bool,
    pub short_alias: Option<String>,
    pub fields: Vec<FieldDefinition>,
    /// The `type="vector"` fields, which are not among `fields` ([`VectorField`]).
    pub vectors: Vec<VectorField>,
    pub relationships: Vec<Relationship>,
    /// The entities whose filters hold this one's rows. Filled at load.
    pub filter_parents: FilterParents,
    pub indexes: Vec<IndexDefinition>,
    pub masters: Vec<MasterDefinition>,
    /// `member-entity` and `member-relationship` in document order. Complete after
    /// [`EntityModel::complete_view`].
    pub member_entities: Vec<MemberEntity>,
    /// Every alias, including those `alias-all` expands to, after [`EntityModel::complete_view`].
    pub aliases: Vec<FieldAlias>,
    /// Aliases with `pq-expression`, as Java's `pqExpressionNodeMap`: not selected and not among the view's fields; the
    /// value layer evaluates each on a row it reads.
    pub pq_aliases: Vec<PqAlias>,
    /// `alias-all` as written. Already expanded into `aliases` once the view is complete.
    pub alias_alls: Vec<AliasAll>,
    pub entity_condition: Option<EntityConditionDef>,
}

impl std::fmt::Debug for EntityDefinition {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EntityDefinition")
            .field("full_name", &self.full_name)
            .field("is_view", &self.is_view)
            .field("fields", &self.fields.len())
            .field("relationships", &self.relationships.len())
            .finish_non_exhaustive()
    }
}

impl EntityDefinition {
    /// Whether the entity's records are watched: as `watch` says, else all but those of an entity that is cached or whose
    /// `use` is configuration or logging.
    #[must_use]
    pub fn watch_use(&self) -> WatchUse {
        self.watch.unwrap_or_else(|| {
            let quiet = self.cache == "true" || matches!(self.entity_use.as_str(), "configuration" | "logging");
            if quiet {
                WatchUse::Off
            } else {
                WatchUse::Full
            }
        })
    }

    /// An empty view-entity to fill in code, then pass to [`EntityModel::complete_view`].
    pub fn new_view(entity_name: impl Into<String>, package_name: impl Into<String>) -> Self {
        let entity_name = entity_name.into();
        let package_name = package_name.into();
        Self {
            full_name: format!("{package_name}.{entity_name}"),
            entity_name,
            package_name,
            entity_use: "transactional".to_string(),
            cache: "false".to_string(),
            authorize_skip: "false".to_string(),
            is_view: true,
            ..Self::default()
        }
    }

    pub fn field(&self, name: &str) -> Option<&FieldDefinition> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// The `type="vector"` field of this name ([`VectorField`]).
    pub fn vector(&self, name: &str) -> Option<&VectorField> {
        self.vectors.iter().find(|vector| vector.name == name)
    }

    /// Primary key field names. For a view, the aliases of member primary keys.
    pub fn pk_field_names(&self) -> Vec<&str> {
        if self.is_view {
            return self
                .aliases
                .iter()
                .filter(|alias| alias.is_pk)
                .map(|alias| alias.name.as_str())
                .collect();
        }
        self.fields
            .iter()
            .filter(|field| field.is_pk)
            .map(|field| field.name.as_str())
            .collect()
    }

    /// Field names, or alias names for a view.
    pub fn field_names(&self) -> Vec<&str> {
        if self.is_view {
            self.aliases.iter().map(|alias| alias.name.as_str()).collect()
        } else {
            self.fields.iter().map(|field| field.name.as_str()).collect()
        }
    }

    /// A field, or an alias for a view.
    pub fn has_field(&self, name: &str) -> bool {
        if self.is_view {
            self.alias(name).is_some()
        } else {
            self.field(name).is_some()
        }
    }

    /// The key of a json field `name` names (`customFields.severity`, `customFields.weight:number-decimal`); `None` for
    /// any other name. A name whose field is a json field but whose key is not one is an error, so it is in no SQL.
    pub fn json_key(&self, name: &str) -> Result<Option<JsonKey>, Error> {
        let Some((field, rest)) = JsonKey::split(name) else {
            return Ok(None);
        };
        if !self.is_json_field(field) {
            return Ok(None);
        }
        JsonKey::of(field, rest).map(Some)
    }

    /// Whether `name` is a json field, or a view's alias of one: a map, which no condition compares as a whole.
    pub fn is_json_field(&self, name: &str) -> bool {
        if self.is_view {
            self.alias(name).is_some_and(FieldAlias::is_json)
        } else {
            self.field(name).is_some_and(FieldDefinition::is_json)
        }
    }

    /// Whether `name` is one a find can compare, order by and select: a field, an alias of a view, or a key of a json
    /// one. A name of a json field that is not a key of it is no more one than any unknown name.
    pub fn can_read(&self, name: &str) -> bool {
        self.has_field(name) || matches!(self.json_key(name), Ok(Some(_)))
    }

    /// The Java type a find reads `name` as: [`Self::java_type_of`], or a json key's.
    pub fn read_type_of(&self, name: &str) -> Result<Option<&str>, Error> {
        if let Some(java_type) = self.java_type_of(name) {
            return Ok(Some(java_type));
        }
        Ok(self.json_key(name)?.map(|key| key.java_type()))
    }

    /// The alias of a view `name` reads: the one it names, or for a key of a json alias one that reads the key of the
    /// field that alias reads.
    pub(crate) fn alias_read(&self, name: &str) -> Result<Option<Cow<'_, FieldAlias>>, Error> {
        if let Some(alias) = self.alias(name) {
            return Ok(Some(Cow::Borrowed(alias)));
        }
        let Some(key) = self.json_key(name)? else {
            return Ok(None);
        };
        let Some(alias) = self.alias(key.field()) else {
            return Ok(None);
        };
        let member_field = format!("{}.{}:{}", alias.field_name(), key.key(), key.type_name());
        Ok(Some(Cow::Owned(FieldAlias {
            name: key.name(),
            field: Some(member_field),
            field_type: Some(key.type_name().to_string()),
            java_type: key.java_type().to_string(),
            is_pk: false,
            ..alias.clone()
        })))
    }

    /// Java type of a field, or of an alias for a view. Empty when the alias has no type.
    pub fn java_type_of(&self, name: &str) -> Option<&str> {
        if self.is_view {
            self.alias(name).map(|alias| alias.java_type.as_str())
        } else {
            self.field(name).map(|field| field.java_type.as_str())
        }
    }

    fn view_field(&self, name: &str) -> Result<Option<SourceField>, Error> {
        if let Some(key) = self.json_key(name)? {
            return Ok(self.view_field(key.field())?.map(|source| SourceField {
                field_type: Some(key.type_name().to_string()),
                ..source
            }));
        }
        Ok(if self.is_view {
            self.alias(name).map(|alias| SourceField {
                field_type: alias.field_type.clone(),
                is_pk: alias.is_pk,
                encrypt: alias.encrypt,
                blind_index: alias.blind_index,
                is_blind_index: alias.is_blind_index,
                deprecated: alias.deprecated,
                ai_opt_out: alias.ai_opt_out,
                enable_localization: alias.enable_localization,
            })
        } else {
            self.field(name).map(|field| SourceField {
                field_type: Some(field.field_type.clone()),
                is_pk: field.is_pk,
                encrypt: field.encrypt,
                blind_index: field.blind_index,
                is_blind_index: is_blind_index_of(self, name),
                deprecated: field.deprecated,
                ai_opt_out: field.ai_opt_out,
                enable_localization: field.enable_localization,
            })
        })
    }

    /// Full relationship name, `short-alias`, or the related entity name when there is no title.
    pub fn relationship(&self, name: &str) -> Option<&Relationship> {
        self.relationships
            .iter()
            .find(|relationship| relationship.matches(name))
    }

    pub fn member(&self, entity_alias: &str) -> Option<&MemberEntity> {
        self.member_entities
            .iter()
            .find(|member| member.entity_alias == entity_alias)
    }

    /// Whether a row of the view may be there without one of `member`: the member, or one it is joined through, is
    /// optional.
    pub fn may_be_missing(&self, member: &MemberEntity) -> bool {
        let mut at = Some(member);
        // no more steps than there are members, for a view whose joins go round
        for _ in 0..self.member_entities.len() {
            match at {
                Some(member) if member.join_optional => return true,
                Some(member) => at = member.join_from_alias.as_deref().and_then(|alias| self.member(alias)),
                None => return false,
            }
        }
        false
    }

    pub fn alias(&self, name: &str) -> Option<&FieldAlias> {
        self.aliases.iter().find(|alias| alias.name == name)
    }

    pub fn pq_alias(&self, name: &str) -> Option<&PqAlias> {
        self.pq_aliases.iter().find(|alias| alias.name == name)
    }
}

impl Relationship {
    pub fn matches(&self, name: &str) -> bool {
        if self.name == name || self.short_alias.as_deref() == Some(name) {
            return true;
        }
        self.title.is_none() && self.related_entity_name == name
    }
}

pub struct EntityModel {
    dictionary: Vec<DictionaryType>,
    entities: Vec<EntityDefinition>,
    by_full: HashMap<String, usize>,
    by_name: HashMap<String, Vec<usize>>,
    by_short_alias: HashMap<String, usize>,
    problems: Vec<String>,
    encrypted_names: std::sync::OnceLock<std::collections::HashSet<String>>,
}

impl EntityModel {
    /// `conf` is a tree that contains `<database-list>`. Documents whose root is not `entities` are skipped.
    ///
    /// As Java's `EntityFacadeImpl`, a full name defined again is a warning and the later definition is used (when it
    /// does not parse, the latest earlier one that does), and an `extend-entity` that matches no entity is skipped with
    /// a warning. An entity that does not parse, a view-entity
    /// whose members do not resolve and a relationship to no entity are each logged as an error naming it and left
    /// out, and the rest load ([`Self::problems`]); Java finds them only when one is used.
    pub fn load(conf: &MNode, documents: &[MNode]) -> Result<Self, Error> {
        Self::load_noting(conf, documents, Vec::new())
    }

    /// [`Self::load`] with the problems found reading the documents already.
    fn load_noting(conf: &MNode, documents: &[MNode], mut problems: Vec<String>) -> Result<Self, Error> {
        let dictionary = parse_dictionary(conf)?;
        let legacy_names = crate::dialect::legacy_names(conf)?;
        // Each node as the document holds it; only one an `extend-entity` changes is copied first ([`apply_extend`]),
        // so the documents stay as they were read.
        let mut nodes: Vec<MNode> = Vec::new();
        let mut view_flags: Vec<bool> = Vec::new();
        let mut by_full: HashMap<String, usize> = HashMap::new();
        // The definitions a full name defined again replaced, each with whether it is a view, the latest last: one is
        // used when the definition that replaced it does not parse, so a file being edited does not lose the entity.
        let mut replaced: Vec<Vec<(MNode, bool)>> = Vec::new();
        let mut extends = Vec::new();
        for document in documents {
            if !document.has_name("entities") {
                continue;
            }
            for child in document.child_iter() {
                match &*child.name_rc() {
                    "entity" | "view-entity" => {
                        let node = child.clone();
                        let (entity_name, package_name) = match entity_identity(&node) {
                            Ok(identity) => identity,
                            Err(err) => {
                                left_out(
                                    &mut problems,
                                    format!("Left out the entity at {}: {err}", where_of(&node)),
                                );
                                continue;
                            }
                        };
                        let full_name = format!("{package_name}.{entity_name}");
                        if let Some(index) = by_full.get(&full_name).copied() {
                            tracing::warn!(
                                "Entity {full_name} was found again at {}, so overriding definition from previous location {}",
                                where_of(&node),
                                where_of(&nodes[index])
                            );
                            let earlier = std::mem::replace(&mut nodes[index], node);
                            replaced[index].push((earlier, view_flags[index]));
                            view_flags[index] = child.has_name("view-entity");
                            continue;
                        }
                        by_full.insert(full_name, nodes.len());
                        view_flags.push(child.has_name("view-entity"));
                        nodes.push(node);
                        replaced.push(Vec::new());
                    }
                    "extend-entity" => extends.push(child.clone()),
                    _ => {}
                }
            }
        }
        let mut copied = vec![false; nodes.len()];
        for extend_node in &extends {
            if let Err(err) = apply_extend(&mut nodes, &mut copied, &by_full, extend_node) {
                left_out(
                    &mut problems,
                    format!("Left out the extend-entity at {}: {err}", where_of(extend_node)),
                );
            }
        }

        let mut entities = Vec::with_capacity(nodes.len());
        let mut wheres = Vec::with_capacity(nodes.len());
        for ((node, is_view), earlier) in nodes.iter().zip(view_flags).zip(&replaced) {
            match parse_entity(node, is_view, &dictionary, legacy_names) {
                Ok(definition) => {
                    entities.push(definition);
                    wheres.push(where_of(node));
                }
                Err(err) => {
                    let name = entity_identity(node)
                        .map(|(name, package)| format!("{package}.{name}"))
                        .unwrap_or_default();
                    let fallback = earlier.iter().rev().find_map(|(earlier_node, earlier_view)| {
                        let extended = extended_copy(earlier_node, &name, &extends);
                        let definition = parse_entity(&extended, *earlier_view, &dictionary, legacy_names).ok()?;
                        Some((definition, where_of(earlier_node)))
                    });
                    let mut message = format!("Left out entity {name} at {}: {err}", where_of(node));
                    if let Some((definition, place)) = fallback {
                        message.push_str(&format!("; using its definition at {place}"));
                        entities.push(definition);
                        wheres.push(place);
                    }
                    left_out(&mut problems, message);
                }
            }
        }
        let (index_by_full, index_by_name, _) = indexes_of(&entities);
        resolve_relationships(&mut entities, &index_by_name, &mut problems);
        create_auto_reverses(&mut entities, &index_by_full, &mut problems);
        expand_key_pairs(&mut entities, &index_by_full);
        for (name, indexes) in &index_by_name {
            if indexes.len() > 1 {
                let chosen = preferred(&entities, indexes);
                let all: Vec<String> = indexes
                    .iter()
                    .map(|index| format!("{} at {}", entities[*index].full_name, wheres[*index]))
                    .collect();
                tracing::warn!(
                    "Entity name {name} is defined more than once ({}); the name alone means {}",
                    all.join(", "),
                    entities[chosen].full_name
                );
            }
        }
        let (by_full, by_name, by_short_alias) = indexes_of(&entities);
        let mut model = Self {
            dictionary,
            entities,
            by_full,
            by_name,
            by_short_alias,
            problems,
            encrypted_names: std::sync::OnceLock::new(),
        };
        model.complete_views();
        // A relationship to a view expands against the view's primary key aliases, which exist now.
        expand_key_pairs(&mut model.entities, &model.by_full);
        link_filter_parents(&mut model.entities, &model.by_full, &mut model.problems);
        Ok(model)
    }

    /// What was left out while loading, each logged as an error when it was found: an entity file that did not parse,
    /// an entity that did not, a view-entity whose members did not resolve, a relationship to no entity.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Every entity definition in `directory` and its immediate subdirectories, in discovery order.
    pub fn load_directory(conf: &MNode, directory: &Path) -> Result<Self, Error> {
        let mut problems = Vec::new();
        let documents = entity_documents(directory, &mut problems)?;
        Self::load_noting(conf, &documents, problems)
    }

    /// [`Self::load_directory`] over several directories in order, the framework's first and then each
    /// component's `entity` directory, as one model: a component's `extend-entity` applies to any of them.
    pub fn load_directories(conf: &MNode, directories: &[&Path]) -> Result<Self, Error> {
        Self::load_paths(conf, directories)
    }

    /// [`Self::load_directories`] where a path may also be one entity file, such as a `<load-entity location>` of the
    /// conf. A file whose root is not `entities` is skipped, and one that does not parse is logged and left out.
    pub fn load_paths(conf: &MNode, paths: &[&Path]) -> Result<Self, Error> {
        let mut documents = Vec::new();
        let mut problems = Vec::new();
        for path in paths {
            if moqui_lib::vfs::is_file(path) {
                documents.extend(entity_document(path, &mut problems));
            } else {
                documents.extend(entity_documents(path, &mut problems)?);
            }
        }
        Self::load_noting(conf, &documents, problems)
    }

    pub fn dictionary_types(&self) -> &[DictionaryType] {
        &self.dictionary
    }

    pub fn dictionary_type(&self, type_name: &str) -> Option<&DictionaryType> {
        self.dictionary.iter().find(|entry| entry.type_name == type_name)
    }

    pub fn entities(&self) -> &[EntityDefinition] {
        &self.entities
    }

    /// Whether an entity of the model has an encrypted field called `name`: what a form's field of that name most likely is,
    /// when it is none of the form's own record.
    pub fn is_encrypted_name(&self, name: &str) -> bool {
        let names = self.encrypted_names.get_or_init(|| {
            let fields = self.entities.iter().flat_map(|entity| entity.fields.iter());
            fields
                .filter(|field| field.encrypt)
                .map(|field| field.name.clone())
                .collect()
        });
        names.contains(name)
    }

    pub fn full_names(&self) -> Vec<&str> {
        self.entities.iter().map(|entity| entity.full_name.as_str()).collect()
    }

    /// Full name, an entity name that belongs to one definition, or a `short-alias`, as Java's
    /// definition cache keys them.
    pub fn entity(&self, name: &str) -> Result<&EntityDefinition, Error> {
        self.entity_index(name).map(|index| &self.entities[index])
    }

    fn entity_index(&self, name: &str) -> Result<usize, Error> {
        if let Some(index) = self.by_full.get(name) {
            return Ok(*index);
        }
        match self.by_name.get(name) {
            Some(indexes) if !indexes.is_empty() => Ok(preferred(&self.entities, indexes)),
            _ => self
                .by_short_alias
                .get(name)
                .copied()
                .ok_or_else(|| Error::new(format!("no entity named {name}"))),
        }
    }

    pub fn entity_full(&self, full_name: &str) -> Option<&EntityDefinition> {
        self.by_full.get(full_name).map(|index| &self.entities[*index])
    }

    /// A `view-entity` element made at runtime, as Java's `new EntityDefinition(efi, node)` for a `DbViewEntity` or a
    /// data document's view: parsed as one read from a file and completed against this model. It is not added to the
    /// model, so its members must be in it.
    pub fn derive_view(&self, node: &MNode) -> Result<EntityDefinition, Error> {
        let mut view = parse_entity(node, true, &self.dictionary, false)?;
        self.complete_view(&mut view)?;
        Ok(view)
    }

    /// Complete every view, members first, so a view that joins another view sees it finished. A view that does not
    /// complete (a member that is no entity, an alias of no field) is logged and left out, with the views that join it
    /// and the relationships to them.
    fn complete_views(&mut self) {
        let mut state = vec![Completion::Pending; self.entities.len()];
        for index in 0..self.entities.len() {
            self.complete_at(index, &mut state);
        }
        let failed: HashSet<String> = state
            .iter()
            .zip(&self.entities)
            .filter(|(state, _)| **state == Completion::Failed)
            .map(|(_, entity)| entity.full_name.clone())
            .collect();
        if failed.is_empty() {
            return;
        }
        self.entities.retain(|entity| !failed.contains(&entity.full_name));
        for entity in &mut self.entities {
            let mut unheld = false;
            entity.relationships.retain(|relationship| {
                let keep = !failed.contains(&relationship.related);
                unheld |= !keep && relationship.filter_through.is_some();
                keep
            });
            if unheld {
                entity.filter_parents = FilterParents::Invalid;
            }
        }
        (self.by_full, self.by_name, self.by_short_alias) = indexes_of(&self.entities);
        self.encrypted_names = std::sync::OnceLock::new();
    }

    /// Complete the view at `index` (its member views first); whether it completed.
    fn complete_at(&mut self, index: usize, state: &mut [Completion]) -> bool {
        match state[index] {
            _ if !self.entities[index].is_view => return true,
            Completion::Done => return true,
            Completion::Failed => return false,
            Completion::Running => {
                let message = format!("view-entity {} is a member of itself", self.entities[index].full_name);
                self.fail_view(index, state, &message);
                return false;
            }
            Completion::Pending => {}
        }
        state[index] = Completion::Running;
        // Complete member views first, so their aliases are there when this view's are derived.
        let members: Vec<String> = self.entities[index]
            .member_entities
            .iter()
            .filter(|member| member.relationship.is_none())
            .map(|member| member.entity_name.clone())
            .collect();
        for member in members {
            let member_index = match self.entity_index(&member) {
                Ok(member_index) => member_index,
                Err(err) => {
                    self.fail_view(index, state, &format!("member-entity {member}: {err}"));
                    return false;
                }
            };
            if !self.complete_at(member_index, state) {
                self.fail_view(index, state, &format!("its member-entity {member} was left out"));
                return false;
            }
        }
        let mut view = std::mem::take(&mut self.entities[index]);
        let completed = self.complete_view(&mut view);
        self.entities[index] = view;
        if let Err(err) = completed {
            self.fail_view(index, state, &err.to_string());
            return false;
        }
        state[index] = Completion::Done;
        true
    }

    /// Mark the view at `index` left out, logged once.
    fn fail_view(&mut self, index: usize, state: &mut [Completion], why: &str) {
        if state[index] == Completion::Failed {
            return;
        }
        state[index] = Completion::Failed;
        let message = format!("Left out view-entity {}: {why}", self.entities[index].full_name);
        left_out(&mut self.problems, message);
    }
}

/// The indexes of `entities`: by full name, by entity name, and by `short-alias` (the first that has it).
type Indexes = (
    HashMap<String, usize>,
    HashMap<String, Vec<usize>>,
    HashMap<String, usize>,
);

fn indexes_of(entities: &[EntityDefinition]) -> Indexes {
    let mut by_full = HashMap::with_capacity(entities.len());
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_short_alias = HashMap::new();
    for (index, entity) in entities.iter().enumerate() {
        by_full.insert(entity.full_name.clone(), index);
        by_name.entry(entity.entity_name.clone()).or_default().push(index);
        if let Some(alias) = entity.short_alias.as_ref().filter(|alias| !alias.is_empty()) {
            by_short_alias.entry(alias.clone()).or_insert(index);
        }
    }
    (by_full, by_name, by_short_alias)
}

/// Log a definition left out as an error and keep it among the model's problems.
fn left_out(problems: &mut Vec<String>, message: String) {
    tracing::error!("{message}");
    problems.push(message);
}

/// The definition an entity name defined in more than one package means, as Java's definition cache has it after
/// loading every entity in full name order: the framework's (`moqui.`) when there is one, else the full name that sorts
/// last.
fn preferred(entities: &[EntityDefinition], indexes: &[usize]) -> usize {
    let framework = indexes
        .iter()
        .copied()
        .filter(|index| entities[*index].full_name.starts_with("moqui."))
        .max_by(|a, b| entities[*a].full_name.cmp(&entities[*b].full_name));
    framework.unwrap_or_else(|| {
        indexes
            .iter()
            .copied()
            .max_by(|a, b| entities[*a].full_name.cmp(&entities[*b].full_name))
            .unwrap_or(indexes[0])
    })
}

/// Where a node was read, for a message.
fn where_of(node: &MNode) -> String {
    match node.file_location() {
        Some(location) => format!("{location}:{}", node.line()),
        None => "an unknown location".to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Completion {
    Pending,
    Running,
    Done,
    Failed,
}

/// Entity definition XML paths, excluding EECAs. The files at the root come first, then the files in each immediate
/// subdirectory. Files and subdirectories are each visited in name order, including files in VFS overlays.
///
/// # Errors
///
/// The root directory could not be read. A child directory that could not be read is logged and skipped.
pub fn entity_definition_paths(directory: &Path) -> Result<Vec<PathBuf>, Error> {
    use moqui_lib::vfs;

    let entries = vfs::read_dir(directory)
        .map_err(|err| Error::new(format!("could not read {}", directory.display())).with_source(err))?;
    let definition_path = |entry: &vfs::DirEntry| {
        let name = entry.file_name();
        (entry.is_file()
            && Path::new(&name).extension().is_some_and(|ext| ext == "xml")
            && !name.to_string_lossy().ends_with(".eecas.xml"))
        .then(|| entry.path())
    };
    let mut paths: Vec<PathBuf> = entries.iter().filter_map(definition_path).collect();
    for entry in entries.iter().filter(|entry| entry.is_dir()) {
        let child = entry.path();
        match vfs::read_dir(&child) {
            Ok(entries) => paths.extend(entries.iter().filter_map(definition_path)),
            Err(err) => tracing::error!(directory = %child.display(), error = %err, "Could not read entity directory"),
        }
    }
    Ok(paths)
}

/// The `entities` documents of the discovered files. Each file that fails to parse is logged and left out.
fn entity_documents(directory: &Path, problems: &mut Vec<String>) -> Result<Vec<MNode>, Error> {
    let mut documents = Vec::new();
    for path in entity_definition_paths(directory)? {
        documents.extend(entity_document(&path, problems));
    }
    Ok(documents)
}

/// The file at `path` when it is an `entities` document; one that does not parse is logged and left out.
fn entity_document(path: &Path, problems: &mut Vec<String>) -> Option<MNode> {
    match MNode::parse_file(path) {
        Ok(node) => node.has_name("entities").then_some(node),
        Err(err) => {
            left_out(problems, format!("Left out entity file {}: {err}", path.display()));
            None
        }
    }
}

fn parse_dictionary(conf: &MNode) -> Result<Vec<DictionaryType>, Error> {
    let mut nodes = Vec::new();
    collect_dictionary(conf, &mut nodes);
    let mut types = Vec::new();
    let mut seen = HashSet::new();
    for node in nodes {
        let type_name = require_attr(&node, "type")?;
        if !seen.insert(type_name.clone()) {
            return Err(located(&node, format!("duplicate dictionary type {type_name}")));
        }
        types.push(DictionaryType {
            type_name,
            java_type: require_attr(&node, "java-type")?,
            default_sql_type: require_attr(&node, "default-sql-type")?,
        });
    }
    Ok(types)
}

fn collect_dictionary(node: &MNode, out: &mut Vec<MNode>) {
    if node.has_name("database-list") {
        out.extend(node.children_named("dictionary-type"));
        return;
    }
    for child in node.child_iter() {
        collect_dictionary(&child, out);
    }
}

/// `copied` marks the nodes copied from their documents already; a node is copied before its first change.
fn apply_extend(
    nodes: &mut [MNode],
    copied: &mut [bool],
    by_full: &HashMap<String, usize>,
    extend_node: &MNode,
) -> Result<(), Error> {
    let (entity_name, package_name) = entity_identity(extend_node)?;
    let full_name = format!("{package_name}.{entity_name}");
    let Some(index) = by_full.get(&full_name) else {
        // Java applies an extend-entity only while it builds the entity it names, so one that names no entity (or
        // another package) is never used.
        tracing::warn!(
            "extend-entity {full_name} at {} matches no entity, skipping it",
            where_of(extend_node)
        );
        return Ok(());
    };
    if !copied[*index] {
        nodes[*index] = nodes[*index].deep_copy();
        copied[*index] = true;
    }
    extend_into(&nodes[*index], extend_node)
}

/// A copy of `node`, an earlier definition of `full_name`, with the `extends` of that name applied as they were to the
/// definition that replaced it; an extend that fails was left out already.
fn extended_copy(node: &MNode, full_name: &str, extends: &[MNode]) -> MNode {
    let copy = node.deep_copy();
    for extend_node in extends {
        let names_it = entity_identity(extend_node)
            .is_ok_and(|(entity_name, package_name)| format!("{package_name}.{entity_name}") == full_name);
        if names_it {
            let _ = extend_into(&copy, extend_node);
        }
    }
    copy
}

/// Apply an `extend-entity` to the entity node it names, a copy of the one its document holds.
fn extend_into(entity_node: &MNode, extend_node: &MNode) -> Result<(), Error> {
    let own_access = GenericUse::said(entity_node);
    entity_node.copy_attributes_from(extend_node);
    // an extension may keep more from the generic tools than the entity says, never less
    if let Some(own) = own_access.filter(|own| GenericUse::said(extend_node).is_some_and(|said| said < *own)) {
        tracing::error!(
            "extend-entity {} opens generic-access further than the entity does: it stays {}",
            optional_attr(entity_node, "entity-name").unwrap_or_default(),
            own.as_str()
        );
        entity_node.set_attribute(GENERIC_ACCESS, own.as_str());
    }
    for field in extend_node.children_named("field") {
        let name = require_attr(&field, "name")?;
        if let Some(existing) = entity_node.first_named_attrs("field", &[("name", name.as_str())]) {
            // as Java, an extension may change a field it names again; a type changed this way is said, as it once
            // narrowed a field the entity's own code writes wider (plans/archive/Data-Model-Review.md, fault B12)
            if let (Some(was), Some(now)) = (optional_attr(&existing, "type"), optional_attr(&field, "type")) {
                if was != now {
                    tracing::warn!(
                        "extend-entity {} changes the type of its field {name} from {was} to {now}",
                        optional_attr(entity_node, "entity-name").unwrap_or_default()
                    );
                }
            }
            existing.copy_attributes_from(&field);
        } else {
            entity_node.append_node(field.deep_copy());
        }
    }
    replace_or_append(entity_node, extend_node, "relationship", relationship_key)?;
    replace_or_append(entity_node, extend_node, "index", |node| require_attr(node, "name"))?;
    for master in extend_node.children_named("master") {
        entity_node.append_node(master.deep_copy());
    }
    Ok(())
}

fn relationship_key(node: &MNode) -> Result<String, Error> {
    let related = related_attr(node)?;
    let title = optional_attr(node, "title").unwrap_or_default();
    Ok(format!("{related}\0{title}"))
}

fn replace_or_append(
    entity_node: &MNode,
    extend_node: &MNode,
    child_name: &str,
    key_of: impl Fn(&MNode) -> Result<String, Error>,
) -> Result<(), Error> {
    for copy in extend_node.children_named(child_name) {
        let copy_key = key_of(&copy)?;
        let position = entity_node
            .children()
            .iter()
            .position(|child| child.name() == child_name && key_of(child).ok().as_deref() == Some(copy_key.as_str()));
        if let Some(position) = position {
            entity_node.replace_child(position, copy.deep_copy())?;
        } else {
            entity_node.append_node(copy.deep_copy());
        }
    }
    Ok(())
}

fn parse_entity(
    node: &MNode,
    is_view: bool,
    dictionary: &[DictionaryType],
    legacy_names: bool,
) -> Result<EntityDefinition, Error> {
    let dictionary_names: HashSet<&str> = dictionary.iter().map(|entry| entry.type_name.as_str()).collect();
    let java_of = |field_type: &str| {
        dictionary
            .iter()
            .find(|entry| entry.type_name == field_type)
            .map(|entry| entry.java_type.clone())
            .unwrap_or_default()
    };
    let (entity_name, package_name) = entity_identity(node)?;
    let full_name = format!("{package_name}.{entity_name}");
    let table_name = optional_attr(node, "table-name").unwrap_or_else(|| default_sql_name(&entity_name, legacy_names));
    let rebuilt = is_true(node, "rebuilt");
    let runtime = is_true(node, "runtime");
    if rebuilt && runtime {
        return Err(located(
            node,
            format!("entity {full_name} cannot be both rebuilt and runtime"),
        ));
    }
    let create_only = is_true(node, "create-only");
    let enable_audit_log = optional_attr(node, "enable-audit-log");
    let no_update_stamp = is_true(node, "no-update-stamp");
    let (mut fields, vectors) = if is_view {
        (Vec::new(), Vec::new())
    } else {
        parse_fields(
            node,
            create_only,
            enable_audit_log.as_deref(),
            &dictionary_names,
            legacy_names,
        )?
    };
    let custom_fields = is_true(node, "custom-fields");
    if custom_fields {
        if is_view || !dictionary_names.contains(JSON_TYPE) || fields.iter().any(|field| field.name == CUSTOM_FIELDS) {
            return Err(located(
                node,
                format!(
                    "entity {full_name} has custom-fields, which needs an entity with a table, no field named \
                     {CUSTOM_FIELDS} and dictionary type {JSON_TYPE}"
                ),
            ));
        }
        fields.push(FieldDefinition {
            name: CUSTOM_FIELDS.to_string(),
            column_name: default_sql_name(CUSTOM_FIELDS, legacy_names),
            field_type: JSON_TYPE.to_string(),
            enable_audit_log: Some("true".to_string()),
            create_only,
            ..FieldDefinition::default()
        });
    }
    if !is_view && !no_update_stamp && !fields.iter().any(|field| field.name == "lastUpdatedStamp") {
        if !dictionary_names.contains("date-time") {
            return Err(located(
                node,
                format!("entity {full_name} needs dictionary type date-time for lastUpdatedStamp"),
            ));
        }
        fields.push(FieldDefinition {
            name: "lastUpdatedStamp".to_string(),
            column_name: default_sql_name("lastUpdatedStamp", legacy_names),
            field_type: "date-time".to_string(),
            enable_audit_log: enable_audit_log.clone(),
            create_only,
            ..FieldDefinition::default()
        });
    }
    add_blind_index_columns(&mut fields, &full_name, &dictionary_names, legacy_names, node)?;
    for field in &mut fields {
        field.java_type = java_of(&field.field_type);
    }
    check_vectors(node, &full_name, &fields, &vectors, no_update_stamp)?;
    let relationships = node
        .children_named("relationship")
        .iter()
        .map(parse_relationship)
        .collect::<Result<Vec<_>, _>>()?;
    let mut indexes = node
        .children_named("index")
        .iter()
        .map(parse_index)
        .collect::<Result<Vec<_>, _>>()?;
    if custom_fields {
        indexes.push(custom_fields_index(&table_name));
    }
    check_json_indexes(node, &fields, &indexes)?;
    // an index on a field found by value is on its blind index column: its own values are random (§3.2)
    for index in &mut indexes {
        for name in &mut index.fields {
            if fields.iter().any(|field| field.blind_index && field.name == *name) {
                *name = blind_index_name(name);
            }
        }
    }
    let masters = node
        .children_named("master")
        .iter()
        .map(parse_master)
        .collect::<Result<Vec<_>, _>>()?;
    let (member_entities, aliases, pq_aliases, alias_alls, entity_condition) = if is_view {
        let mut member_entities = Vec::new();
        for child in node.child_iter() {
            if matches!(&*child.name_rc(), "member-entity" | "member-relationship") {
                member_entities.push(view::parse_member(&child)?);
            }
        }
        // As Java, an alias with `pq-expression` is kept apart from the selected aliases.
        let mut aliases = Vec::new();
        let mut pq_aliases = Vec::new();
        for child in node.named_iter("alias") {
            match view::parse_pq_alias(&child)? {
                Some(pq_alias) => pq_aliases.push(pq_alias),
                None => aliases.push(view::parse_alias(&child, &dictionary_names)?),
            }
        }
        for alias in &mut aliases {
            if let Some(field_type) = &alias.field_type {
                alias.java_type = java_of(field_type);
            }
        }
        let alias_alls = node
            .children_named("alias-all")
            .iter()
            .map(view::parse_alias_all)
            .collect::<Result<Vec<_>, _>>()?;
        let entity_condition = node
            .first_named("entity-condition")
            .map(|condition| EntityConditionDef::parse(&condition))
            .transpose()?;
        (member_entities, aliases, pq_aliases, alias_alls, entity_condition)
    } else {
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), None)
    };
    // The flow is set when the row is made and never changed (plans/archive/Data-Model-Review.md M9): an update that only
    // changed the flow would pass no status check, and the next status change would be checked in the new flow.
    let status_flow_field = optional_attr(node, "status-flow-field");
    if let Some(name) = &status_flow_field {
        if is_view
            || name == "statusId"
            || !fields.iter().any(|f| f.name == "statusId")
            || !fields
                .iter()
                .any(|f| f.name == *name && f.java_type == "String" && f.create_only)
        {
            return Err(located(
                node,
                format!(
                    "entity {full_name} needs statusId and a separate create-only text field for status-flow-field \
                     {name}"
                ),
            ));
        }
    }
    Ok(EntityDefinition {
        status_flow_field,
        entity_name,
        package_name,
        full_name,
        table_name,
        group: optional_attr(node, "group").or_else(|| optional_attr(node, "group-name")),
        entity_use: optional_attr(node, "use").unwrap_or_else(|| "transactional".to_string()),
        entity_use_said: optional_attr(node, "use").is_some(),
        cache: optional_attr(node, "cache").unwrap_or_else(|| "false".to_string()),
        authorize_skip: optional_attr(node, "authorize-skip").unwrap_or_else(|| "false".to_string()),
        generic_access: GenericUse::said(node),
        watch: WatchUse::said(node),
        create_only,
        enable_audit_log,
        sequence_bank_size: parse_u64(node, "sequence-bank-size", 50)?,
        sequence_primary_stagger: parse_u64(node, "sequence-primary-stagger", 1)?,
        sequence_primary_prefix: optional_attr(node, "sequence-primary-prefix"),
        sequence_primary_use_uuid: is_true(node, "sequence-primary-use-uuid"),
        sequence_secondary_padded_length: parse_u64(node, "sequence-secondary-padded-length", 2)?,
        deprecated: is_true(node, "deprecated"),
        rebuilt,
        runtime,
        optimistic_lock: is_true(node, "optimistic-lock"),
        no_update_stamp,
        has_dependents: false,
        is_view,
        short_alias: optional_attr(node, "short-alias"),
        fields,
        vectors,
        relationships,
        filter_parents: FilterParents::None,
        indexes,
        masters,
        member_entities,
        aliases,
        pq_aliases,
        alias_alls,
        entity_condition,
    })
}

/// The index of the field `custom-fields="true"` adds. Partial, so a row with no custom field costs it nothing, not even
/// an entry for its null: any equality on a key implies the condition.
fn custom_fields_index(table_name: &str) -> IndexDefinition {
    IndexDefinition {
        name: format!("CF_{table_name}").chars().take(60).collect(),
        fields: vec![CUSTOM_FIELDS.to_string()],
        method: IndexMethod::Gin,
        conditions: vec![IndexCondition {
            field_name: CUSTOM_FIELDS.to_string(),
            operator: IndexOperator::IsNotNull,
            value: String::new(),
        }],
        ..IndexDefinition::default()
    }
}

/// A gin index is of one json field, and no other index has a json field: a btree over a document answers no find.
fn check_json_indexes(node: &MNode, fields: &[FieldDefinition], indexes: &[IndexDefinition]) -> Result<(), Error> {
    let is_json = |name: &String| fields.iter().any(|field| field.name == *name && field.is_json());
    for index in indexes {
        let problem = match index.method {
            IndexMethod::Gin if index.fields.len() != 1 || !index.fields.iter().all(is_json) => {
                "is gin, which is for one json field"
            }
            IndexMethod::Btree | IndexMethod::Brin if index.fields.iter().chain(&index.include).any(is_json) => {
                "has a json field, which only a gin index of that field alone can have"
            }
            _ => continue,
        };
        return Err(located(node, format!("index {} {problem}", index.name)));
    }
    Ok(())
}

/// The name of the column that holds the blind index of the field `field` (plans/archive/Sealed-Secrets.md §3.2, Blind index):
/// `<field>Bidx`.
#[must_use]
pub fn blind_index_name(field: &str) -> String {
    format!("{field}{BLIND_INDEX_SUFFIX}")
}

/// The suffix of a blind index column's name ([`blind_index_name`]).
pub const BLIND_INDEX_SUFFIX: &str = "Bidx";

/// The dictionary type of a blind index column: `<keyId>:` and a base64url HMAC-SHA256, under 64 characters.
const BLIND_INDEX_TYPE: &str = "text-medium";

/// For each encrypted field marked `index="blind"`, a column of its own, `<field>Bidx`, that holds the blind index a
/// find by value compares (plans/archive/Sealed-Secrets.md §3.2). The entity facade fills it on each write and leaves it out of
/// every value it reads. `index="blind"` on a field that is not encrypted is an error, as nothing would be found by it.
fn add_blind_index_columns(
    fields: &mut Vec<FieldDefinition>,
    full_name: &str,
    dictionary_names: &HashSet<&str>,
    legacy_names: bool,
    node: &MNode,
) -> Result<(), Error> {
    let blind: Vec<String> = fields
        .iter()
        .filter(|field| field.blind_index)
        .map(|field| field.name.clone())
        .collect();
    for name in blind {
        let field = fields
            .iter()
            .find(|field| field.name == name)
            .cloned()
            .unwrap_or_default();
        if !field.encrypt {
            return Err(located(
                node,
                format!("field {name} of entity {full_name} has index=\"blind\" but is not encrypt=\"true\""),
            ));
        }
        if !dictionary_names.contains(BLIND_INDEX_TYPE) {
            return Err(located(
                node,
                format!("entity {full_name} needs dictionary type {BLIND_INDEX_TYPE} for the blind index of {name}"),
            ));
        }
        let index_name = blind_index_name(&name);
        if fields.iter().any(|field| field.name == index_name) {
            return Err(located(
                node,
                format!("entity {full_name} has a field {index_name}, the name of the blind index of {name}"),
            ));
        }
        fields.push(FieldDefinition {
            column_name: default_sql_name(&index_name, legacy_names),
            name: index_name,
            field_type: BLIND_INDEX_TYPE.to_string(),
            create_only: field.create_only,
            deprecated: field.deprecated,
            ..FieldDefinition::default()
        });
    }
    Ok(())
}

/// Whether `name` is the blind index column of a field of `entity` ([`blind_index_name`]).
#[must_use]
pub fn is_blind_index_of(entity: &EntityDefinition, name: &str) -> bool {
    name.strip_suffix(BLIND_INDEX_SUFFIX).is_some_and(|field| {
        entity
            .fields
            .iter()
            .any(|candidate| candidate.blind_index && candidate.name == field)
    })
}

fn parse_fields(
    node: &MNode,
    entity_create_only: bool,
    entity_audit: Option<&str>,
    dictionary: &HashSet<&str>,
    legacy_names: bool,
) -> Result<(Vec<FieldDefinition>, Vec<VectorField>), Error> {
    let mut fields = Vec::new();
    let mut vectors = Vec::new();
    for child in node.named_iter("field") {
        let name = require_attr(&child, "name")?;
        let field_type = require_attr(&child, "type")?;
        if !dictionary.contains(field_type.as_str()) {
            return Err(located(
                &child,
                format!("field {name} type {field_type} is not a dictionary type"),
            ));
        }
        if field_type == VECTOR_TYPE {
            vectors.push(parse_vector_field(&child, name, legacy_names)?);
            continue;
        }
        for attribute in ["embed-from", "embed-profile", "vector-index"] {
            if child.attribute(attribute).is_some() {
                return Err(located(
                    &child,
                    format!("field {name} has {attribute}, which is for a field of type vector"),
                ));
            }
        }
        if field_type == JSON_TYPE {
            let flags = ["is-pk", "encrypt", "enable-localization", "audit-identity", "not-null"];
            let refused = flags.iter().find(|name| is_true(&child, name)).or_else(|| {
                ["default", "index"]
                    .iter()
                    .find(|name| optional_attr(&child, name).is_some())
            });
            if let Some(attribute) = refused {
                return Err(located(
                    &child,
                    format!("field {name} has {attribute}, which a field of type json cannot have"),
                ));
            }
        }
        let audit_identity = is_true(&child, "audit-identity");
        if audit_identity && is_true(&child, "encrypt") {
            return Err(located(
                &child,
                format!("encrypted field {name} cannot be an audit-identity"),
            ));
        }
        fields.push(FieldDefinition {
            column_name: optional_attr(&child, "column-name").unwrap_or_else(|| default_sql_name(&name, legacy_names)),
            name,
            field_type,
            java_type: String::new(),
            is_pk: is_true(&child, "is-pk"),
            encrypt: is_true(&child, "encrypt"),
            blind_index: child.attribute_is("index", "blind"),
            audit: FieldAudit::parse(optional_attr(&child, "audit").as_deref()),
            audit_hmac: is_true(&child, "audit-hmac"),
            ai_opt_out: is_true(&child, "ai-opt-out"),
            audit_identity,
            enable_audit_log: optional_attr(&child, "enable-audit-log").or_else(|| entity_audit.map(str::to_string)),
            enable_localization: is_true(&child, "enable-localization"),
            create_only: child.with_attribute("create-only", |value| match value.filter(|value| !value.is_empty()) {
                Some(value) => value == "true",
                None => entity_create_only,
            }),
            default_value: optional_attr(&child, "default"),
            not_null: is_true(&child, "not-null"),
            deprecated: is_true(&child, "deprecated"),
        });
    }
    Ok((fields, vectors))
}

/// A `type="vector"` field. It holds a derived value in a column of its own kind, so what makes a field a key, a
/// secret, a logged or a required value is refused on it.
fn parse_vector_field(child: &MNode, name: String, legacy_names: bool) -> Result<VectorField, Error> {
    for attribute in ["is-pk", "encrypt", "not-null", "enable-localization", "audit-identity"] {
        if is_true(child, attribute) {
            return Err(located(child, format!("vector field {name} cannot have {attribute}")));
        }
    }
    if child.attribute_is("enable-audit-log", "true") || child.attribute_is("enable-audit-log", "update") {
        return Err(located(
            child,
            format!("vector field {name} cannot have enable-audit-log"),
        ));
    }
    for attribute in ["default", "index"] {
        if child.attribute(attribute).is_some() {
            return Err(located(child, format!("vector field {name} cannot have {attribute}")));
        }
    }
    let index = match optional_attr(child, "vector-index").as_deref() {
        None | Some("hnsw") => true,
        Some("none") => false,
        Some(other) => {
            return Err(located(
                child,
                format!("vector field {name} has vector-index {other}; it is hnsw or none"),
            ))
        }
    };
    let embed_from: Vec<String> = optional_attr(child, "embed-from")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .map(str::to_string)
        .collect();
    let profile = optional_attr(child, "embed-profile").unwrap_or_else(|| "default".to_string());
    if profile.is_empty()
        || !profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(located(
            child,
            format!("vector field {name} has embed-profile {profile:?}; a profile name is letters, digits, - and _"),
        ));
    }
    Ok(VectorField {
        column_name: optional_attr(child, "column-name").unwrap_or_else(|| default_sql_name(&name, legacy_names)),
        name,
        profile,
        embed_from,
        index,
    })
}

/// A vector field's name is no other field's, and each field it is embedded from is a plain text field of the entity:
/// not a key's only meaning, not encrypted, and not one whose text reaches no model (`ai-opt-out`). A field the
/// framework fills needs the entity's `lastUpdatedStamp`, which says when a row's text changed.
fn check_vectors(
    node: &MNode,
    full_name: &str,
    fields: &[FieldDefinition],
    vectors: &[VectorField],
    no_update_stamp: bool,
) -> Result<(), Error> {
    for (index, vector) in vectors.iter().enumerate() {
        let name = &vector.name;
        if fields.iter().any(|field| field.name == *name) || vectors[..index].iter().any(|other| other.name == *name) {
            return Err(located(node, format!("entity {full_name} has two fields named {name}")));
        }
        if vector.framework_filled() && no_update_stamp {
            return Err(located(
                node,
                format!(
                    "vector field {name} of {full_name} has embed-from, which needs lastUpdatedStamp, and the entity has                      no-update-stamp"
                ),
            ));
        }
        for source in &vector.embed_from {
            let Some(field) = fields.iter().find(|field| field.name == *source) else {
                return Err(located(
                    node,
                    format!("vector field {name} of {full_name} is embedded from {source}, which is no field of it"),
                ));
            };
            let why = if field.encrypt {
                Some("is encrypted")
            } else if field.ai_opt_out {
                Some("is ai-opt-out")
            } else if field.java_type != "String" {
                Some("is not text")
            } else {
                None
            };
            if let Some(why) = why {
                return Err(located(
                    node,
                    format!("vector field {name} of {full_name} cannot be embedded from {source}, which {why}"),
                ));
            }
        }
    }
    Ok(())
}

/// Java `EntityJavaUtil.camelCaseToUnderscored`: split before *each* upper-case
/// character after the first, including consecutive capitals. Java's char uppercasing
/// does not expand characters (for example, ß stays ß). Non-ASCII mappings are best-effort;
/// Rust's full Unicode case mappings are not always Java's simple character mappings.
pub fn camel_case_to_underscored(name: &str) -> String {
    let mut out = Vec::new();
    // Java iterates UTF-16 chars, not Unicode code points: supplementary characters
    // are copied as surrogate pairs, without case conversion or extra separators.
    for (index, unit) in name.encode_utf16().enumerate() {
        let Some(ch) = char::from_u32(u32::from(unit)) else {
            out.push(unit);
            continue;
        };
        if index > 0 && ch.is_uppercase() {
            out.push(u16::from(b'_'));
        }
        let mut upper = ch.to_uppercase();
        let first = upper.next().unwrap_or(ch);
        out.push(if upper.next().is_none() && first.len_utf16() == 1 {
            first as u16
        } else {
            unit
        });
    }
    String::from_utf16_lossy(&out)
}

fn default_sql_name(name: &str, legacy_names: bool) -> String {
    if legacy_names {
        name.to_string()
    } else {
        camel_case_to_underscored(name)
    }
}

fn parse_relationship(node: &MNode) -> Result<Relationship, Error> {
    let relationship_type = require_attr(node, "type")?;
    let mutable = match optional_attr(node, "mutable") {
        Some(value) => value == "true",
        None => !relationship_type.starts_with("one"),
    };
    Ok(Relationship {
        name: String::new(),
        relationship_type,
        related: related_attr(node)?,
        related_entity_name: String::new(),
        title: optional_attr(node, "title"),
        short_alias: optional_attr(node, "short-alias"),
        fk_name: optional_attr(node, "fk-name"),
        is_auto_reverse: is_true(node, "is-auto-reverse"),
        mutable,
        key_map: parse_key_maps(node)?,
        key_pairs: Vec::new(),
        key_values: parse_key_values(node)?,
        filter_through: node.with_attribute("filter-through", FilterThrough::parse),
        filter_empty: if node.attribute_is("filter-empty", "shared") {
            FilterEmpty::Shared
        } else {
            FilterEmpty::Nobody
        },
    })
}

fn parse_key_maps(node: &MNode) -> Result<Vec<KeyMap>, Error> {
    let mut maps = Vec::new();
    for child in node.named_iter("key-map") {
        maps.push(KeyMap {
            field_name: require_attr(&child, "field-name")?,
            related: optional_attr(&child, "related").or_else(|| optional_attr(&child, "related-field-name")),
        });
    }
    Ok(maps)
}

fn parse_key_values(node: &MNode) -> Result<Vec<KeyValue>, Error> {
    let mut values = Vec::new();
    for child in node.named_iter("key-value") {
        values.push(KeyValue {
            related: require_attr(&child, "related")?,
            value: require_attr(&child, "value")?,
        });
    }
    Ok(values)
}

pub(crate) fn parse_index(node: &MNode) -> Result<IndexDefinition, Error> {
    let name = require_attr(node, "name")?;
    let mut fields = Vec::new();
    let mut descending = Vec::new();
    for child in node.named_iter("index-field") {
        let field = require_attr(&child, "name")?;
        if is_true(&child, "descending") {
            descending.push(field.clone());
        }
        fields.push(field);
    }
    if fields.is_empty() {
        return Err(located(node, format!("index {name} has no index-field")));
    }
    let include = node
        .named_iter("include-field")
        .map(|child| require_attr(&child, "name"))
        .collect::<Result<Vec<_>, _>>()?;
    let method = match optional_attr(node, "method").as_deref() {
        None | Some("btree") => IndexMethod::Btree,
        Some("brin") => IndexMethod::Brin,
        Some("gin") => IndexMethod::Gin,
        Some(other) => {
            return Err(located(
                node,
                format!("index {name} method must be btree, brin or gin, found {other}"),
            ))
        }
    };
    let unique = is_true(node, "unique");
    let nulls_equal = is_true(node, "nulls-equal");
    if nulls_equal && !unique {
        return Err(located(node, format!("index {name} has nulls-equal and is not unique")));
    }
    if method != IndexMethod::Btree && (unique || !include.is_empty() || !descending.is_empty()) {
        return Err(located(
            node,
            format!("index {name} is brin or gin, which has no unique, descending or include-field"),
        ));
    }
    Ok(IndexDefinition {
        conditions: parse_index_conditions(node, &name)?,
        name,
        unique,
        fields,
        descending,
        include,
        nulls_equal,
        method,
    })
}

fn parse_index_conditions(node: &MNode, index: &str) -> Result<Vec<IndexCondition>, Error> {
    let mut conditions = Vec::new();
    for child in node.named_iter("econdition") {
        let field_name = require_attr(&child, "field-name")?;
        let value = child.attribute("value").unwrap_or_default();
        let operator = match optional_attr(&child, "operator").as_deref() {
            Some("is-null") => IndexOperator::IsNull,
            Some("is-not-null") => IndexOperator::IsNotNull,
            None | Some("equals") => IndexOperator::Equals,
            Some("not-equals") => IndexOperator::NotEquals,
            Some(other) => {
                return Err(located(
                    &child,
                    format!(
                        "index {index} condition operator must be is-null, is-not-null, equals or not-equals, found {other}"
                    ),
                ))
            }
        };
        let null_test = matches!(operator, IndexOperator::IsNull | IndexOperator::IsNotNull);
        if null_test != value.is_empty() {
            return Err(located(
                &child,
                format!("index {index} condition on {field_name} needs a value for equals or not-equals only"),
            ));
        }
        // the value is written into the statement, which takes no parameters
        if value.chars().any(|ch| ch.is_control() || ch == '\\') || value.contains("${") {
            return Err(located(
                &child,
                format!("index {index} condition on {field_name} has a value that is not a plain literal"),
            ));
        }
        conditions.push(IndexCondition {
            field_name,
            operator,
            value,
        });
    }
    Ok(conditions)
}

fn parse_master(node: &MNode) -> Result<MasterDefinition, Error> {
    let mut details = Vec::new();
    for child in node.named_iter("detail") {
        details.push(parse_detail(&child)?);
    }
    Ok(MasterDefinition {
        name: optional_attr(node, "name").unwrap_or_else(|| "default".to_string()),
        details,
    })
}

fn parse_detail(node: &MNode) -> Result<MasterDetail, Error> {
    let mut details = Vec::new();
    for child in node.named_iter("detail") {
        details.push(parse_detail(&child)?);
    }
    Ok(MasterDetail {
        relationship: require_attr(node, "relationship")?,
        use_master: optional_attr(node, "use-master"),
        details,
    })
}

fn resolve_relationships(
    entities: &mut [EntityDefinition],
    by_name: &HashMap<String, Vec<usize>>,
    problems: &mut Vec<String>,
) {
    let mut names: HashMap<String, String> = HashMap::new();
    for entity in entities.iter() {
        names.insert(entity.full_name.clone(), entity.full_name.clone());
    }
    for (short_name, indexes) in by_name {
        if let [index] = indexes.as_slice() {
            names.insert(short_name.clone(), entities[*index].full_name.clone());
        }
    }
    for entity in entities.iter() {
        if let Some(alias) = entity.short_alias.as_ref().filter(|alias| !alias.is_empty()) {
            names.entry(alias.clone()).or_insert_with(|| entity.full_name.clone());
        }
    }
    let short_of: HashMap<String, String> = entities
        .iter()
        .map(|entity| (entity.full_name.clone(), entity.entity_name.clone()))
        .collect();
    for entity in entities.iter_mut() {
        let source = entity.full_name.clone();
        let mut unheld = false;
        entity.relationships.retain_mut(|relationship| {
            let raw = relationship.related.clone();
            let found = names
                .get(&raw)
                .and_then(|full_name| Some((full_name.clone(), short_of.get(full_name)?.clone())));
            let Some((full_name, related_entity_name)) = found else {
                left_out(
                    problems,
                    format!("Left out entity {source} relationship to {raw}: no entity is named {raw}"),
                );
                unheld |= relationship.filter_through.is_some();
                return false;
            };
            relationship.name = relationship_name(relationship.title.as_deref(), &full_name);
            relationship.related = full_name;
            relationship.related_entity_name = related_entity_name;
            true
        });
        if unheld {
            entity.filter_parents = FilterParents::Invalid;
        }
    }
}

fn relationship_name(title: Option<&str>, related_full_name: &str) -> String {
    match title {
        Some(title) if !title.is_empty() => format!("{title}#{related_full_name}"),
        _ => related_full_name.to_string(),
    }
}

struct PendingReverse {
    relationship_type: String,
    related: String,
    title: Option<String>,
    key_map: Vec<KeyMap>,
    source_name: String,
    source_full: String,
    source_is_view: bool,
    source_pks: Vec<String>,
}

fn create_auto_reverses(
    entities: &mut [EntityDefinition],
    by_full: &HashMap<String, usize>,
    problems: &mut Vec<String>,
) {
    let mut order: Vec<String> = by_full.keys().cloned().collect();
    order.sort();
    for source_full in order {
        let source_index = by_full[&source_full];
        let pending: Vec<PendingReverse> = {
            let source = &entities[source_index];
            source
                .relationships
                .iter()
                .filter(|relationship| !relationship.is_auto_reverse && relationship.related != source.full_name)
                .map(|relationship| PendingReverse {
                    relationship_type: relationship.relationship_type.clone(),
                    related: relationship.related.clone(),
                    title: relationship.title.clone(),
                    key_map: relationship.key_map.clone(),
                    source_name: source.entity_name.clone(),
                    source_full: source.full_name.clone(),
                    source_is_view: source.is_view,
                    source_pks: pk_strings(source),
                })
                .collect()
        };
        for reverse in pending {
            let Some(&target_index) = by_full.get(&reverse.related) else {
                left_out(
                    problems,
                    format!(
                        "Left out the reverse of entity {} relationship to {}: it was not loaded",
                        reverse.source_full, reverse.related
                    ),
                );
                continue;
            };
            let target_pks = pk_strings(&entities[target_index]);
            let expanded = expand_key_map(&reverse.relationship_type, &reverse.key_map, &entities[target_index]);
            if points_back(
                &entities[target_index],
                &reverse.source_full,
                &reverse.source_name,
                reverse.title.as_deref(),
            ) {
                continue;
            }
            let relationship_type = if target_pks == reverse.source_pks {
                "one-nofk".to_string()
            } else {
                "many".to_string()
            };
            let name = relationship_name(reverse.title.as_deref(), &reverse.source_full);
            let key_map = expanded
                .into_iter()
                .map(|(field_name, related)| KeyMap {
                    field_name: related,
                    related: Some(field_name),
                })
                .collect();
            let target = &mut entities[target_index];
            if !reverse.source_is_view && reverse.relationship_type != "many" {
                target.has_dependents = true;
            }
            target.relationships.push(Relationship {
                name,
                relationship_type,
                related: reverse.source_full,
                related_entity_name: reverse.source_name,
                title: reverse.title,
                is_auto_reverse: true,
                mutable: true,
                key_map,
                ..Relationship::default()
            });
        }
    }
}

/// Fill `key_pairs` on every relationship, auto-reverse ones included.
fn expand_key_pairs(entities: &mut [EntityDefinition], by_full: &HashMap<String, usize>) {
    for index in 0..entities.len() {
        let pairs: Vec<Vec<(String, String)>> = entities[index]
            .relationships
            .iter()
            .map(|relationship| match by_full.get(&relationship.related) {
                Some(&target) => expand_key_map(
                    &relationship.relationship_type,
                    &relationship.key_map,
                    &entities[target],
                ),
                None => Vec::new(),
            })
            .collect();
        for (relationship, pairs) in entities[index].relationships.iter_mut().zip(pairs) {
            relationship.key_pairs = pairs;
        }
    }
}

/// Fill `filter_parents` from the marked relationships. A mark that does not lead to one record of another entity by its
/// whole key, or leads back to the entity, is logged and closes the entity ([`FilterParents::Invalid`]).
fn link_filter_parents(
    entities: &mut [EntityDefinition],
    by_full: &HashMap<String, usize>,
    problems: &mut Vec<String>,
) {
    let marked: Vec<usize> = (0..entities.len())
        .filter(|&index| {
            entities[index].filter_parents == FilterParents::None
                && entities[index]
                    .relationships
                    .iter()
                    .any(|relationship| relationship.filter_through.is_some())
        })
        .collect();
    let mut refuse = |entity: &mut EntityDefinition, why: &str| {
        entity.filter_parents = FilterParents::Invalid;
        left_out(
            problems,
            format!(
                "Entity {} is not held as its marked relationship says, so nobody a filter set holds finds a record of \
                 it: {why}",
                entity.full_name
            ),
        );
    };
    for &index in &marked {
        let parents: Result<Vec<FilterParent>, String> = entities[index]
            .relationships
            .iter()
            .filter_map(|relationship| Some((relationship, relationship.filter_through?)))
            .map(|(relationship, through)| {
                let parent = by_full.get(&relationship.related).map(|&parent| &entities[parent]);
                filter_parent(&entities[index], relationship, through, parent)
                    .map_err(|why| format!("relationship {} {why}", relationship.name))
            })
            .collect();
        match parents {
            Ok(parents) => entities[index].filter_parents = FilterParents::Held(parents),
            Err(why) => refuse(&mut entities[index], &why),
        }
    }
    let circles: Vec<usize> = marked
        .into_iter()
        .filter(|&index| is_held_by_itself(entities, by_full, index))
        .collect();
    for index in circles {
        refuse(&mut entities[index], "the marks lead back to the entity");
    }
}

/// The parent a relationship marked `through` names, or why it cannot be one.
fn filter_parent(
    entity: &EntityDefinition,
    relationship: &Relationship,
    through: FilterThrough,
    parent: Option<&EntityDefinition>,
) -> Result<FilterParent, &'static str> {
    if through == FilterThrough::Invalid {
        return Err("has a filter-through other than all or any");
    }
    if entity.is_view {
        return Err("is of a view, which is held by its members");
    }
    if !relationship.relationship_type.starts_with("one") {
        return Err("does not lead to one record");
    }
    let Some(parent) = parent.filter(|parent| !parent.is_view) else {
        return Err("leads to a view");
    };
    if parent.group != entity.group {
        return Err("leads to an entity of another group");
    }
    let key = parent.pk_field_names();
    let whole = !key.is_empty()
        && key.len() == relationship.key_pairs.len()
        && key
            .iter()
            .all(|name| relationship.key_pairs.iter().any(|(_, related)| related == name))
        && relationship
            .key_pairs
            .iter()
            .all(|(field, _)| entity.field(field).is_some());
    if !whole {
        return Err("does not name the whole primary key");
    }
    Ok(FilterParent {
        entity_name: parent.full_name.clone(),
        key_pairs: relationship.key_pairs.clone(),
        through,
        empty: relationship.filter_empty,
    })
}

/// Whether the parents of the entity at `start`, and theirs, come back to it.
fn is_held_by_itself(entities: &[EntityDefinition], by_full: &HashMap<String, usize>, start: usize) -> bool {
    let parents = |index: usize| match &entities[index].filter_parents {
        FilterParents::Held(parents) => parents.as_slice(),
        FilterParents::None | FilterParents::Invalid => &[],
    };
    let mut seen = HashSet::new();
    let mut next = vec![start];
    while let Some(index) = next.pop() {
        for parent in parents(index) {
            match by_full.get(&parent.entity_name) {
                Some(&found) if found == start => return true,
                Some(&found) if seen.insert(found) => next.push(found),
                _ => {}
            }
        }
    }
    false
}

fn pk_strings(entity: &EntityDefinition) -> Vec<String> {
    entity
        .fields
        .iter()
        .filter(|field| field.is_pk)
        .map(|field| field.name.clone())
        .collect()
}

/// Java `EntityDefinition.getRelationshipExpandedKeyMapInternal`.
///
/// With no key-map on a `one` relationship, every related primary key maps to the same name. One
/// key-map without `related` maps to the related single primary key on a `one` relationship,
/// otherwise to the same name. With several, a `related` name that is not a related field falls
/// back to the related single primary key on a `one` relationship.
pub fn expand_key_map(relationship_type: &str, key_map: &[KeyMap], target: &EntityDefinition) -> Vec<(String, String)> {
    let pks = target.pk_field_names();
    let one = relationship_type.starts_with("one");
    // The related single primary key a `one` relationship falls back to.
    let one_pk = match pks.as_slice() {
        &[pk] if one => Some(pk),
        _ => None,
    };
    match key_map {
        [] if one => return pks.into_iter().map(|pk| (pk.to_string(), pk.to_string())).collect(),
        [map] => {
            let related = match map.related.as_deref().filter(|value| !value.is_empty()) {
                Some(related) => related.to_string(),
                None => one_pk.map_or_else(|| map.field_name.clone(), str::to_string),
            };
            return vec![(map.field_name.clone(), related)];
        }
        _ => {}
    }
    key_map
        .iter()
        .map(|map| {
            let mut related = map
                .related
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| map.field_name.clone());
            if let Some(pk) = one_pk.filter(|_| !target.has_field(&related)) {
                related = pk.to_string();
            }
            (map.field_name.clone(), related)
        })
        .collect()
}

fn points_back(target: &EntityDefinition, source_full: &str, source_name: &str, title: Option<&str>) -> bool {
    target.relationships.iter().any(|relationship| {
        let related = relationship.related == source_full || relationship.related == source_name;
        related && relationship.title.as_deref() == title
    })
}

fn entity_identity(node: &MNode) -> Result<(String, String), Error> {
    let entity_name = require_attr(node, "entity-name")?;
    let package_name = optional_attr(node, "package")
        .or_else(|| optional_attr(node, "package-name"))
        .ok_or_else(|| located(node, format!("entity {entity_name} is missing package")))?;
    Ok((entity_name, package_name))
}

fn related_attr(node: &MNode) -> Result<String, Error> {
    optional_attr(node, "related")
        .or_else(|| optional_attr(node, "related-entity-name"))
        .ok_or_else(|| located(node, "relationship is missing related"))
}

fn is_true(node: &MNode, name: &str) -> bool {
    node.attribute_is(name, "true")
}

fn optional_attr(node: &MNode, name: &str) -> Option<String> {
    node.attribute(name).filter(|value| !value.is_empty())
}

fn require_attr(node: &MNode, name: &str) -> Result<String, Error> {
    optional_attr(node, name).ok_or_else(|| located(node, format!("missing attribute {name}")))
}

fn parse_u64(node: &MNode, name: &str, default: u64) -> Result<u64, Error> {
    node.with_attribute(name, |text| match text.filter(|text| !text.is_empty()) {
        None => Ok(default),
        Some(text) => text
            .parse::<u64>()
            .map_err(|_| located(node, format!("attribute {name} is not an integer: {text}"))),
    })
}

fn located(node: &MNode, message: impl Into<String>) -> Error {
    Error::at(message, node.file_location(), node.line(), node.column())
}

#[cfg(test)]
mod tests;
