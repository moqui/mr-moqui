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

//! View-entity members and aliases, and the expansion Java does when it builds the definition.
//!
//! [`EntityModel::complete_view`] resolves `member-relationship` into a member, expands `alias-all`
//! into aliases, and copies type, primary key, encrypt, and localization from each member field.
//! After that, `member_entities` and `aliases` are the whole view, in document order. An alias with `pq-expression`
//! is in `pq_aliases` instead: it is not selected, and the value layer evaluates it on each row.

use std::collections::HashSet;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;

use super::condition::EntityConditionDef;
use super::{is_true, located, optional_attr, parse_key_maps, require_attr, EntityDefinition, EntityModel, KeyMap};

/// Functions that aggregate, so the other selected columns go in `GROUP BY`.
pub const AGGREGATE_FUNCTIONS: [&str; 6] = ["min", "max", "sum", "avg", "count", "count-distinct"];

/// `sub-select` on a member. `On` is `LATERAL` when the database's `from-lateral-style` is `lateral`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubSelect {
    #[default]
    Off,
    On,
    NonLateral,
}

impl SubSelect {
    pub fn is_on(self) -> bool {
        self != Self::Off
    }
}

/// A view member. A `member-relationship` is one of these with `relationship` set; `entity_name`
/// and `key_map` are filled from that relationship when the view is completed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemberEntity {
    pub entity_alias: String,
    pub entity_name: String,
    pub join_from_alias: Option<String>,
    pub join_optional: bool,
    pub key_map: Vec<KeyMap>,
    pub sub_select: SubSelect,
    /// Extra join conditions, written in this member's `ON` clause.
    pub entity_condition: Option<EntityConditionDef>,
    pub relationship: Option<String>,
    /// `filter-through`: the alias of another, required member whose entity filters stand for this member's in the
    /// view, as an organization record stands for a shared header it joins (`moqui-core` `user::filter`).
    pub filter_through: Option<String>,
}

impl MemberEntity {
    pub fn new(entity_alias: impl Into<String>, entity_name: impl Into<String>) -> Self {
        Self {
            entity_alias: entity_alias.into(),
            entity_name: entity_name.into(),
            ..Self::default()
        }
    }
}

/// What an alias selects.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AliasExpr {
    /// The member's `field`, or the alias name when `field` is absent.
    #[default]
    Column,
    Complex(ComplexAlias),
    Case(CaseAlias),
}

/// `complex-alias`: `expression`, then the parts joined by `operator`, or passed to `function`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComplexAlias {
    pub operator: Option<String>,
    pub function: Option<String>,
    /// Raw SQL. `${}` is expanded per find.
    pub expression: Option<String>,
    pub parts: Vec<ComplexPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComplexPart {
    Alias(ComplexAlias),
    Field(ComplexField),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplexField {
    pub entity_alias: String,
    pub field: String,
    pub function: Option<String>,
    /// `COALESCE(column, default_value)`. Raw SQL.
    pub default_value: Option<String>,
}

/// `case`: `CASE expression WHEN ... THEN ... ELSE ... END`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CaseAlias {
    pub expression: Option<String>,
    pub whens: Vec<(String, ComplexAlias)>,
    pub otherwise: Option<ComplexAlias>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FieldAlias {
    pub entity_alias: Option<String>,
    pub name: String,
    pub field: Option<String>,
    pub function: Option<String>,
    /// Declared, or the member field's type once the view is completed.
    pub field_type: Option<String>,
    /// Dictionary Java type of `field_type`. Empty when there is no type.
    pub java_type: String,
    pub is_aggregate: Option<bool>,
    /// `default-select="false"`: compared in conditions and entity filters, but left out of a find that names no
    /// fields, so a filter's alias on an aggregate view does not split the view's groups.
    pub no_default_select: bool,
    pub expr: AliasExpr,
    /// The member field's `is-pk`, once the view is completed, unless the alias says `is-pk="false"`.
    pub is_pk: bool,
    /// `is-pk="false"`: the key of a joined member that is no key of the view's rows.
    pub no_pk: bool,
    pub encrypt: bool,
    /// The member field's `index="blind"`, once the view is completed.
    pub blind_index: bool,
    /// For an alias of a field found by value ([`Self::blind_index`]), the alias of this view that reads its blind
    /// index column (plans/archive/Sealed-Secrets.md §3.2), which completion adds when the view declares none. Set when the
    /// view is completed.
    pub blind_index_alias: Option<String>,
    /// Whether the alias reads a blind index column itself (`<field>Bidx`): a find compares it and never answers it.
    pub is_blind_index: bool,
    /// For an encrypted column alias, the aliases of this view that hold its member entity's primary key, in that
    /// entity's definition order: a `v2` value is bound to it (plans/archive/Sealed-Secrets.md §3.2). Found among the aliases of
    /// the member itself or of a field it is joined on; empty when the view has none, and then such a value does not
    /// open. Set when the view is completed.
    pub encrypt_key: Vec<String>,
    /// The member field's `ai-opt-out`, once the view is completed.
    pub ai_opt_out: bool,
    pub deprecated: bool,
    pub enable_localization: bool,
    pub from_alias_all: bool,
    /// Full name of the member entity a column alias reads. Set when the view is completed.
    pub member_entity: Option<String>,
    /// `default-display`: whether a form-list's auto fields show the alias. `None` leaves it to the type.
    pub default_display: Option<bool>,
}

impl FieldAlias {
    pub fn column(name: impl Into<String>, entity_alias: impl Into<String>, field: Option<String>) -> Self {
        Self {
            name: name.into(),
            entity_alias: Some(entity_alias.into()),
            field,
            ..Self::default()
        }
    }

    /// The member field a column alias reads.
    pub fn field_name(&self) -> &str {
        self.field.as_deref().unwrap_or(self.name.as_str())
    }

    /// An alias of a `type="json"` field, whose value is a map ([`crate::json_field`]).
    pub fn is_json(&self) -> bool {
        self.function.is_none()
            && self.expr == AliasExpr::Column
            && self.field_type.as_deref() == Some(crate::json_field::JSON_TYPE)
    }

    /// `is-aggregate`, or a `function` in [`AGGREGATE_FUNCTIONS`].
    pub fn aggregates(&self) -> bool {
        self.is_aggregate.unwrap_or_else(|| {
            self.function
                .as_deref()
                .is_some_and(|function| AGGREGATE_FUNCTIONS.contains(&function))
        })
    }

    /// Every member alias the expression reads.
    pub fn entity_aliases_used<'a>(&'a self) -> Vec<&'a str> {
        let mut out: Vec<&str> = Vec::new();
        if let Some(alias) = self.entity_alias.as_deref() {
            out.push(alias);
        }
        let mut push = |field: &'a ComplexField| {
            if !out.contains(&field.entity_alias.as_str()) {
                out.push(field.entity_alias.as_str());
            }
        };
        match &self.expr {
            AliasExpr::Column => {}
            AliasExpr::Complex(complex) => complex.visit_fields(&mut push),
            AliasExpr::Case(case) => {
                for (_, then) in &case.whens {
                    then.visit_fields(&mut push);
                }
                if let Some(otherwise) = &case.otherwise {
                    otherwise.visit_fields(&mut push);
                }
            }
        }
        out
    }

    /// The member this alias reads directly: `entity-alias` on a column alias. A condition on such
    /// an alias moves into that member's sub-select.
    pub fn direct_member(&self) -> Option<&str> {
        match self.expr {
            AliasExpr::Column => self.entity_alias.as_deref(),
            _ => None,
        }
    }
}

impl ComplexAlias {
    pub fn visit_fields<'a>(&'a self, visit: &mut impl FnMut(&'a ComplexField)) {
        for part in &self.parts {
            match part {
                ComplexPart::Alias(inner) => inner.visit_fields(visit),
                ComplexPart::Field(field) => visit(field),
            }
        }
    }
}

/// An alias with `pq-expression`, as Java's `pqExpressionNodeMap`. Java evaluates the expression with a row's values
/// in `EntityValueBase.get`; here moqui-db keeps it and the value layer evaluates it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PqAlias {
    pub name: String,
    pub expression: String,
    /// `default-display="true"`: a form's auto fields show it, as `ScreenForm.addEntityFields`.
    pub default_display: bool,
}

/// `alias-all` as written. Completion turns it into aliases.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AliasAll {
    pub entity_alias: String,
    pub prefix: Option<String>,
    pub exclude: Vec<String>,
}

pub(super) fn parse_member(node: &MNode) -> Result<MemberEntity, Error> {
    let relationship = if node.has_name("member-relationship") {
        Some(require_attr(node, "relationship")?)
    } else {
        None
    };
    Ok(MemberEntity {
        entity_alias: require_attr(node, "entity-alias")?,
        entity_name: if relationship.is_some() {
            String::new()
        } else {
            require_attr(node, "entity-name")?
        },
        join_from_alias: if relationship.is_some() {
            Some(require_attr(node, "join-from-alias")?)
        } else {
            optional_attr(node, "join-from-alias")
        },
        join_optional: is_true(node, "join-optional"),
        key_map: parse_key_maps(node)?,
        sub_select: node.with_attribute("sub-select", |value| match value {
            Some("true") => SubSelect::On,
            Some("non-lateral") => SubSelect::NonLateral,
            _ => SubSelect::Off,
        }),
        entity_condition: node
            .first_named("entity-condition")
            .map(|condition| EntityConditionDef::parse(&condition))
            .transpose()?,
        relationship,
        filter_through: optional_attr(node, "filter-through"),
    })
}

/// The alias as a [`PqAlias`] when it has `pq-expression`; then Java checks none of its other attributes.
pub(super) fn parse_pq_alias(node: &MNode) -> Result<Option<PqAlias>, Error> {
    let Some(expression) = optional_attr(node, "pq-expression") else {
        return Ok(None);
    };
    Ok(Some(PqAlias {
        name: require_attr(node, "name")?,
        expression,
        default_display: is_true(node, "default-display"),
    }))
}

pub(super) fn parse_alias(node: &MNode, dictionary: &HashSet<&str>) -> Result<FieldAlias, Error> {
    let name = require_attr(node, "name")?;
    let field_type = optional_attr(node, "type");
    if let Some(field_type) = &field_type {
        if !dictionary.contains(field_type.as_str()) {
            return Err(located(
                node,
                format!("alias {name} type {field_type} is not a dictionary type"),
            ));
        }
    }
    let expr = if let Some(case) = node.first_named("case") {
        AliasExpr::Case(parse_case(&case, &name)?)
    } else if let Some(complex) = node.first_named("complex-alias") {
        AliasExpr::Complex(parse_complex(&complex)?)
    } else {
        AliasExpr::Column
    };
    let entity_alias = optional_attr(node, "entity-alias");
    if expr == AliasExpr::Column && entity_alias.is_none() {
        return Err(located(node, format!("alias {name} has no entity-alias")));
    }
    Ok(FieldAlias {
        entity_alias,
        name,
        field: optional_attr(node, "field"),
        function: optional_attr(node, "function"),
        field_type,
        is_aggregate: optional_attr(node, "is-aggregate").map(|value| value.eq_ignore_ascii_case("true")),
        expr,
        default_display: optional_attr(node, "default-display").map(|value| value == "true"),
        no_default_select: optional_attr(node, "default-select").is_some_and(|value| value == "false"),
        no_pk: optional_attr(node, "is-pk").is_some_and(|value| value == "false"),
        ..FieldAlias::default()
    })
}

fn parse_complex(node: &MNode) -> Result<ComplexAlias, Error> {
    let mut parts = Vec::new();
    for child in node.child_iter() {
        match &*child.name_rc() {
            "complex-alias" => parts.push(ComplexPart::Alias(parse_complex(&child)?)),
            "complex-alias-field" => parts.push(ComplexPart::Field(ComplexField {
                entity_alias: require_attr(&child, "entity-alias")?,
                field: require_attr(&child, "field")?,
                function: optional_attr(&child, "function"),
                default_value: optional_attr(&child, "default-value"),
            })),
            _ => {}
        }
    }
    Ok(ComplexAlias {
        operator: optional_attr(node, "operator"),
        function: optional_attr(node, "function"),
        expression: node.attribute("expression").filter(|value| !value.is_empty()),
        parts,
    })
}

fn parse_case(node: &MNode, alias_name: &str) -> Result<CaseAlias, Error> {
    let mut whens = Vec::new();
    for when in node.named_iter("when") {
        let complex = when.first_named("complex-alias").ok_or_else(|| {
            located(
                &when,
                format!("no complex-alias element under case.when in alias {alias_name}"),
            )
        })?;
        whens.push((require_attr(&when, "expression")?, parse_complex(&complex)?));
    }
    if whens.is_empty() {
        return Err(located(
            node,
            format!("no when element under case in alias {alias_name}"),
        ));
    }
    let otherwise = match node.first_named("else") {
        Some(otherwise) => {
            let complex = otherwise.first_named("complex-alias").ok_or_else(|| {
                located(
                    &otherwise,
                    format!("no complex-alias element under case.else in alias {alias_name}"),
                )
            })?;
            Some(parse_complex(&complex)?)
        }
        None => None,
    };
    Ok(CaseAlias {
        expression: optional_attr(node, "expression"),
        whens,
        otherwise,
    })
}

pub(super) fn parse_alias_all(node: &MNode) -> Result<AliasAll, Error> {
    let exclude = node
        .children_named("exclude")
        .iter()
        .map(|child| require_attr(child, "field"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AliasAll {
        entity_alias: require_attr(node, "entity-alias")?,
        prefix: optional_attr(node, "prefix"),
        exclude,
    })
}

/// `prefix` plus the field name with its first letter upper-cased.
pub fn prefixed_name(prefix: &str, field: &str) -> String {
    let mut name = String::with_capacity(prefix.len() + field.len());
    name.push_str(prefix);
    let mut chars = field.chars();
    if let Some(first) = chars.next() {
        name.push(first.to_ascii_uppercase());
        name.push_str(chars.as_str());
    }
    name
}

impl EntityModel {
    /// Finish a view the way `EntityDefinition` does when it is built.
    ///
    /// Members named by short entity name get the full name. A `member-relationship` member gets
    /// the related entity and the relationship's expanded key map. `alias-all` becomes aliases,
    /// after the declared ones, skipping `lastUpdatedStamp`, excluded fields, and names already
    /// used, a `pq-expression` alias's among them. Each column alias takes the member field's type, primary key, encrypt, and
    /// localization flags. The view takes its group from the first member when it has none, and
    /// is never cached when a member is never cached. Running it twice changes nothing.
    pub fn complete_view(&self, view: &mut EntityDefinition) -> Result<(), Error> {
        if !view.is_view {
            return Ok(());
        }
        self.resolve_members(view)?;
        self.expand_alias_alls(view)?;
        self.derive_aliases(view)?;
        self.add_blind_index_aliases(view);
        self.find_encrypt_keys(view);
        if view.group.is_none() {
            if let Some(first) = view.member_entities.first() {
                view.group = self.entity(&first.entity_name)?.group.clone();
            }
        }
        for member in &view.member_entities {
            if self.entity(&member.entity_name)?.cache == "never" {
                view.cache = "never".to_string();
            }
        }
        Ok(())
    }

    pub(super) fn resolve_members(&self, view: &mut EntityDefinition) -> Result<(), Error> {
        for index in 0..view.member_entities.len() {
            let member = &view.member_entities[index];
            if let Some(relationship_name) = member.relationship.clone() {
                if !member.entity_name.is_empty() {
                    continue;
                }
                let join_from = member.join_from_alias.clone().unwrap_or_default();
                let from_name = view.member_entities[..index]
                    .iter()
                    .find(|other| other.entity_alias == join_from)
                    .map(|other| other.entity_name.clone())
                    .ok_or_else(|| {
                        Error::new(format!(
                            "could not find member-entity {join_from} referenced in member-relationship {} of view-entity {}",
                            member.entity_alias, view.full_name
                        ))
                    })?;
                let from = self.entity(&from_name)?;
                let relationship = from.relationship(&relationship_name).ok_or_else(|| {
                    Error::new(format!(
                        "could not find relationship {relationship_name} from member-entity {join_from} referenced in member-relationship {} of view-entity {}",
                        member.entity_alias, view.full_name
                    ))
                })?;
                let entity_name = relationship.related.clone();
                let key_map = relationship
                    .key_pairs
                    .iter()
                    .map(|(field_name, related)| KeyMap {
                        field_name: field_name.clone(),
                        related: Some(related.clone()),
                    })
                    .collect();
                let member = &mut view.member_entities[index];
                member.entity_name = entity_name;
                member.key_map = key_map;
            } else {
                let full_name = self
                    .entity(&member.entity_name)
                    .map_err(|err| {
                        Error::new(format!(
                            "no definition found for member-entity {} name {} in view-entity {}: {err}",
                            member.entity_alias, member.entity_name, view.full_name
                        ))
                    })?
                    .full_name
                    .clone();
                view.member_entities[index].entity_name = full_name;
            }
        }
        Ok(())
    }

    fn expand_alias_alls(&self, view: &mut EntityDefinition) -> Result<(), Error> {
        let mut used: HashSet<String> = view
            .aliases
            .iter()
            .map(|alias| alias.name.clone())
            .chain(view.pq_aliases.iter().map(|alias| alias.name.clone()))
            .collect();
        let mut added = Vec::new();
        for alias_all in &view.alias_alls {
            let member = view.member(&alias_all.entity_alias).ok_or_else(|| {
                Error::new(format!(
                    "view {} alias-all {} has no member-entity",
                    view.full_name, alias_all.entity_alias
                ))
            })?;
            let member_entity = self.entity(&member.entity_name)?;
            for field_name in member_entity.field_names() {
                // The custom fields are left out as the update stamp is: their column would split the groups of an
                // aggregate view, be the first member's only where two have one, and be shown wherever the view is. A
                // view that finds by them names an alias of the field, or of a key.
                if matches!(field_name, "lastUpdatedStamp" | crate::json_field::CUSTOM_FIELDS)
                    || alias_all.exclude.iter().any(|name| name == field_name)
                {
                    continue;
                }
                let name = match alias_all.prefix.as_deref() {
                    Some(prefix) => prefixed_name(prefix, field_name),
                    None => field_name.to_string(),
                };
                if !used.insert(name.clone()) {
                    continue;
                }
                let mut alias = FieldAlias::column(
                    name.clone(),
                    alias_all.entity_alias.clone(),
                    (name != field_name).then(|| field_name.to_string()),
                );
                alias.from_alias_all = true;
                added.push(alias);
            }
        }
        // Completion may run again on a finished view. Aliases added the first time are already
        // in `used`, so nothing is added twice.
        view.aliases.extend(added);
        Ok(())
    }

    fn derive_aliases(&self, view: &mut EntityDefinition) -> Result<(), Error> {
        let members = view.member_entities.clone();
        let full_name = view.full_name.clone();
        let member_of = |alias: &str| -> Result<&EntityDefinition, Error> {
            let member = members
                .iter()
                .find(|member| member.entity_alias == alias)
                .ok_or_else(|| {
                    Error::new(format!(
                        "could not find member-entity with entity-alias {alias} in view-entity {full_name}"
                    ))
                })?;
            self.entity(&member.entity_name)
        };
        for alias in &mut view.aliases {
            for entity_alias in alias.entity_aliases_used() {
                member_of(entity_alias)?;
            }
            if alias.expr == AliasExpr::Column {
                let entity_alias = alias.entity_alias.clone().unwrap_or_default();
                let member = member_of(&entity_alias)?;
                let mut field_name = alias.field_name().to_string();
                if let Some(key) = member.json_key(&field_name)? {
                    let declared = alias.field_type.as_deref().unwrap_or(key.type_name());
                    if field_name.contains(':') {
                        if declared != key.type_name() {
                            return Err(Error::new(format!(
                                "in view-entity {full_name} alias {} has type {declared} and reads {field_name}",
                                alias.name
                            )));
                        }
                    } else {
                        // the alias's type is what the key compares as
                        field_name = format!("{field_name}:{declared}");
                        alias.field = Some(field_name.clone());
                    }
                }
                let Some(source) = member.view_field(&field_name)? else {
                    return Err(Error::new(format!(
                        "in view-entity {full_name} alias {} referred to field {field_name} that does not exist on entity {}",
                        alias.name, member.full_name
                    )));
                };
                if alias.field_type.is_none() {
                    alias.field_type = source.field_type;
                }
                alias.is_pk = source.is_pk && !alias.no_pk;
                alias.encrypt = source.encrypt;
                alias.blind_index = source.blind_index;
                alias.is_blind_index = source.is_blind_index;
                alias.deprecated = source.deprecated;
                alias.ai_opt_out = source.ai_opt_out;
                alias.enable_localization = source.enable_localization;
                alias.member_entity = Some(member.full_name.clone());
            }
            alias.java_type = alias
                .field_type
                .as_deref()
                .and_then(|field_type| self.dictionary_type(field_type))
                .map(|entry| entry.java_type.clone())
                .unwrap_or_default();
        }
        Ok(())
    }
}

impl EntityModel {
    /// [`FieldAlias::blind_index_alias`] of each alias of a field found by value: the alias that reads the member's
    /// blind index column, one an `alias-all` made or one added here (`<alias>Bidx`). A name another alias already has
    /// leaves the field with none, so a find cannot compare it.
    fn add_blind_index_aliases(&self, view: &mut EntityDefinition) {
        let java_type = self
            .dictionary_type("text-medium")
            .map(|entry| entry.java_type.clone())
            .unwrap_or_default();
        let mut added: Vec<FieldAlias> = Vec::new();
        let mut found: Vec<(usize, String)> = Vec::new();
        for (index, alias) in view.aliases.iter().enumerate() {
            if !alias.blind_index || alias.expr != AliasExpr::Column || alias.function.is_some() {
                continue;
            }
            let entity_alias = alias.entity_alias.clone().unwrap_or_default();
            let column = super::blind_index_name(alias.field_name());
            let reads_it = |other: &FieldAlias| {
                other.expr == AliasExpr::Column
                    && other.function.is_none()
                    && other.entity_alias.as_deref() == Some(entity_alias.as_str())
                    && other.field_name() == column
            };
            if let Some(existing) = view.aliases.iter().chain(added.iter()).find(|other| reads_it(other)) {
                found.push((index, existing.name.clone()));
                continue;
            }
            let name = super::blind_index_name(&alias.name);
            if view.aliases.iter().chain(added.iter()).any(|other| other.name == name)
                || view.pq_aliases.iter().any(|other| other.name == name)
            {
                tracing::warn!(
                    "view {} has an alias {name}, the name of the blind index of {}: a find cannot compare it",
                    view.full_name,
                    alias.name
                );
                continue;
            }
            let mut index_alias =
                FieldAlias::column(name.clone(), entity_alias, (name != column).then(|| column.clone()));
            index_alias.field_type = Some("text-medium".to_string());
            index_alias.java_type.clone_from(&java_type);
            index_alias.is_blind_index = true;
            index_alias.member_entity.clone_from(&alias.member_entity);
            index_alias.default_display = Some(false);
            added.push(index_alias);
            found.push((index, name));
        }
        view.aliases.extend(added);
        for (index, name) in found {
            view.aliases[index].blind_index_alias = Some(name);
        }
    }

    /// [`FieldAlias::encrypt_key`] of each encrypted column alias of `view`.
    fn find_encrypt_keys(&self, view: &mut EntityDefinition) {
        let mut found: Vec<(usize, Vec<String>)> = Vec::new();
        for (index, alias) in view.aliases.iter().enumerate() {
            if !alias.encrypt || alias.expr != AliasExpr::Column || alias.function.is_some() {
                continue;
            }
            let (Some(entity_alias), Some(member_name)) =
                (alias.entity_alias.as_deref(), alias.member_entity.as_deref())
            else {
                continue;
            };
            let Ok(member) = self.entity(member_name) else {
                continue;
            };
            // a view member's value is bound to the entity under it, which this view cannot name
            if member.is_view {
                tracing::warn!(
                    "view {} alias {} reads an encrypted field through the view {member_name}, so it cannot be \
                     decrypted: alias the field from its own entity (plans/archive/Sealed-Secrets.md §3.2)",
                    view.full_name,
                    alias.name
                );
                continue;
            }
            let key: Option<Vec<String>> = member
                .pk_field_names()
                .into_iter()
                .map(|pk| self.alias_of_joined(view, entity_alias, pk))
                .collect();
            if key.is_none() {
                tracing::warn!(
                    "view {} alias {} reads an encrypted field of {member_name} without an alias of its primary key, \
                     so it cannot be decrypted (plans/archive/Sealed-Secrets.md §3.2)",
                    view.full_name,
                    alias.name
                );
            }
            found.push((index, key.unwrap_or_default()));
        }
        for (index, key) in found {
            view.aliases[index].encrypt_key = key;
        }
    }
}

/// Where a view's rows have the primary key of one of its members ([`EntityModel::member_keys`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberKey {
    /// The view's member it is, or is in.
    pub entity_alias: String,
    /// The full name of the member, an entity with a table.
    pub entity_name: String,
    /// It is a member of a member that is a view itself.
    pub nested: bool,
    /// Each primary key field of the member, and the view's alias that has its value.
    pub fields: Vec<(String, String)>,
}

/// How deep views of views are followed for [`EntityModel::member_keys`].
const MEMBER_KEY_DEPTH: usize = 4;

impl EntityModel {
    /// The members of `view` whose whole primary key its aliases have, the members of a member view among them.
    #[must_use]
    pub fn member_keys(&self, view: &EntityDefinition) -> Vec<MemberKey> {
        self.member_keys_within(view, MEMBER_KEY_DEPTH)
    }

    fn member_keys_within(&self, view: &EntityDefinition, depth: usize) -> Vec<MemberKey> {
        let mut out = Vec::new();
        for member in &view.member_entities {
            let Ok(entity) = self.entity(&member.entity_name) else {
                continue;
            };
            let entity_alias = &member.entity_alias;
            let aliases = |fields: Vec<(String, String)>| -> Option<Vec<(String, String)>> {
                fields
                    .into_iter()
                    .map(|(key, field)| Some((key, self.alias_of_joined(view, entity_alias, &field)?)))
                    .collect()
            };
            if !entity.is_view {
                let own: Vec<(String, String)> = entity
                    .pk_field_names()
                    .into_iter()
                    .map(|name| (name.to_string(), name.to_string()))
                    .collect();
                if own.is_empty() {
                    continue;
                }
                out.extend(aliases(own).map(|fields| MemberKey {
                    entity_alias: entity_alias.clone(),
                    entity_name: entity.full_name.clone(),
                    nested: false,
                    fields,
                }));
            } else if depth > 0 {
                for inner in self.member_keys_within(entity, depth - 1) {
                    out.extend(aliases(inner.fields).map(|fields| MemberKey {
                        entity_alias: entity_alias.clone(),
                        entity_name: inner.entity_name,
                        nested: true,
                        fields,
                    }));
                }
            }
        }
        out
    }

    /// The column alias of `view` that reads `field` of the member `entity_alias`, or of a field it is joined on with
    /// equal values whenever the member has a row: the member's own join from another member, or another member joined
    /// from it that is not optional. Followed through joins, each member field once.
    fn alias_of_joined(&self, view: &EntityDefinition, entity_alias: &str, field: &str) -> Option<String> {
        let mut seen: Vec<(String, String)> = Vec::new();
        let mut queue: Vec<(String, String)> = vec![(entity_alias.to_string(), field.to_string())];
        while let Some((member_alias, field_name)) = queue.pop() {
            if seen.contains(&(member_alias.clone(), field_name.clone())) {
                continue;
            }
            if let Some(alias) = view.aliases.iter().find(|alias| {
                alias.expr == AliasExpr::Column
                    && alias.function.is_none()
                    && alias.entity_alias.as_deref() == Some(member_alias.as_str())
                    && alias.field_name() == field_name
            }) {
                return Some(alias.name.clone());
            }
            seen.push((member_alias.clone(), field_name.clone()));
            for member in &view.member_entities {
                for (from_field, member_field) in self.join_pairs(member) {
                    // this member joined from another on the field: that one's field holds the same value
                    if member.entity_alias == member_alias && member_field == field_name {
                        if let Some(from) = member.join_from_alias.as_deref() {
                            queue.push((from.to_string(), from_field.clone()));
                        }
                    }
                    // another member joined from this one on the field, always there with it
                    if member.join_from_alias.as_deref() == Some(member_alias.as_str())
                        && from_field == field_name
                        && !member.join_optional
                    {
                        queue.push((member.entity_alias.clone(), member_field));
                    }
                }
            }
        }
        None
    }

    /// A member's join as (join-from field, member field) pairs, with the fallback the SQL join takes: a `related`
    /// that is not a member field is the member's single primary key when there is one key map (as Java's
    /// `appendJoinConditions`).
    #[must_use]
    pub fn join_pairs(&self, member: &MemberEntity) -> Vec<(String, String)> {
        let entity = self.entity(&member.entity_name).ok();
        let fallback_pk = entity.and_then(
            |entity| match (entity.pk_field_names().as_slice(), member.key_map.len()) {
                (&[pk], 1) => Some(pk.to_string()),
                _ => None,
            },
        );
        member
            .key_map
            .iter()
            .map(|key| {
                let mut related = key
                    .related
                    .clone()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| key.field_name.clone());
                if let (Some(pk), Some(entity)) = (fallback_pk.as_ref(), entity) {
                    if !entity.has_field(&related) {
                        related.clone_from(pk);
                    }
                }
                (key.field_name.clone(), related)
            })
            .collect()
    }
}

/// The parts of a field or alias that a view alias copies.
pub(super) struct SourceField {
    pub field_type: Option<String>,
    pub is_pk: bool,
    pub encrypt: bool,
    pub blind_index: bool,
    pub is_blind_index: bool,
    pub ai_opt_out: bool,
    pub deprecated: bool,
    pub enable_localization: bool,
}
