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

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::object::Value;

use super::super::session;
use crate::context::{Authz, ExecutionContextFactory, Tarpit};
use crate::entity::EntityFacade;
use crate::script::{clear_context_stack, set_context_name};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

// not in a moqui package: the entity filters leave the framework's entities alone
const VIEW: &str = "test.product.ProductOrg";
const PRODUCT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<entities>
    <entity entity-name="Product" package="test.product">
        <field name="productId" type="id" is-pk="true"/>
        <field name="ownerPartyId" type="id"/>
    </entity>
    <view-entity entity-name="ProductOrg" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product"/>
        <alias name="productId" entity-alias="PROD" field="productId"/>
        <alias name="ownerPartyId" entity-alias="PROD" field="ownerPartyId"/>
    </view-entity>
    <view-entity entity-name="ProductPair" package="test.product">
        <member-entity entity-alias="FROM" entity-name="test.product.Product"/>
        <member-entity entity-alias="TO" entity-name="test.product.Product" join-from-alias="FROM">
            <key-map field-name="ownerPartyId" related="productId"/></member-entity>
        <alias name="fromProductId" entity-alias="FROM" field="productId"/>
        <alias name="fromOwnerPartyId" entity-alias="FROM" field="ownerPartyId"/>
        <alias name="toProductId" entity-alias="TO" field="productId"/>
        <alias name="toOwnerPartyId" entity-alias="TO" field="ownerPartyId"/>
    </view-entity>
    <view-entity entity-name="ProductCount" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product"/>
        <alias name="ownerCount" entity-alias="PROD" field="ownerPartyId" function="count"/>
        <alias name="ownerPartyId" entity-alias="PROD" field="ownerPartyId"/>
    </view-entity>
    <entity entity-name="ProductBook" package="test.product">
        <field name="productId" type="id" is-pk="true"/>
        <field name="organizationPartyId" type="id" is-pk="true"/>
    </entity>
    <entity entity-name="ProductPlan" package="test.product">
        <field name="planId" type="id" is-pk="true"/>
        <field name="ownerPartyId" type="id"/>
        <field name="planName" type="text-short"/>
    </entity>
    <view-entity entity-name="ProductBooks" package="test.product">
        <member-entity entity-alias="BOOK" entity-name="test.product.ProductBook"/>
        <member-entity entity-alias="PROD" entity-name="test.product.Product" join-from-alias="BOOK" filter-through="BOOK">
            <key-map field-name="productId"/></member-entity>
        <alias name="productId" entity-alias="BOOK" field="productId"/>
        <alias name="organizationPartyId" entity-alias="BOOK" field="organizationPartyId"/>
        <alias name="ownerPartyId" entity-alias="PROD" field="ownerPartyId"/>
    </view-entity>
    <view-entity entity-name="ProductMaybeBooks" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product" filter-through="BOOK"/>
        <member-entity entity-alias="BOOK" entity-name="test.product.ProductBook" join-from-alias="PROD" join-optional="true">
            <key-map field-name="productId"/></member-entity>
        <alias name="productId" entity-alias="PROD" field="productId"/>
        <alias name="organizationPartyId" entity-alias="BOOK" field="organizationPartyId"/>
        <alias name="ownerPartyId" entity-alias="PROD" field="ownerPartyId"/>
    </view-entity>
    <view-entity entity-name="ProductCounts" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product"/>
        <alias name="heldProductId" entity-alias="PROD" field="productId" default-select="false"/>
        <alias name="ownerPartyId" entity-alias="PROD"/>
        <alias name="productCount" entity-alias="PROD" field="productId" function="count"/>
    </view-entity>
    <view-entity entity-name="ProductTotals" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product"/>
        <alias name="ownerPartyId" entity-alias="PROD"/>
        <alias name="productCount" entity-alias="PROD" field="productId" function="count"/>
    </view-entity>
    <view-entity entity-name="ProductPairCounts" package="test.product">
        <member-entity entity-alias="FROM" entity-name="test.product.Product"/>
        <member-entity entity-alias="TO" entity-name="test.product.Product" join-from-alias="FROM">
            <key-map field-name="ownerPartyId" related="productId"/></member-entity>
        <alias name="fromProductId" entity-alias="FROM" field="productId"/>
        <alias name="fromCount" entity-alias="FROM" field="productId" function="count"/>
        <alias name="toCount" entity-alias="TO" field="productId" function="count"/>
    </view-entity>
    <view-entity entity-name="ProductShared" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product"/>
        <alias name="productId" entity-alias="PROD"/>
        <alias name="ownerPartyId" entity-alias="PROD" type="id" default-select="false">
            <complex-alias expression="CAST('_NA_' AS VARCHAR(40))"/></alias>
    </view-entity>
    <view-entity entity-name="PlanMaybeProduct" package="test.product">
        <member-entity entity-alias="PLAN" entity-name="test.product.ProductPlan"/>
        <member-entity entity-alias="PROD" entity-name="test.product.Product" join-from-alias="PLAN" join-optional="true">
            <key-map field-name="planId"/></member-entity>
        <alias name="planId" entity-alias="PLAN"/>
        <alias name="ownerPartyId" entity-alias="PROD"/>
    </view-entity>
    <view-entity entity-name="ProductFirstBook" package="test.product">
        <member-entity entity-alias="PROD" entity-name="test.product.Product"/>
        <member-entity entity-alias="BOOK" entity-name="test.product.ProductBook" join-from-alias="PROD" join-optional="true"
                sub-select="true">
            <key-map field-name="productId"/></member-entity>
        <alias name="productId" entity-alias="PROD"/>
        <alias name="firstOrganizationId" entity-alias="BOOK" field="organizationPartyId" function="min"/>
    </view-entity>
</entities>
"#;

#[test]
fn apply_entity_filters_returns_the_same_condition() {
    let condition = Condition::equals("testId", Value::string("T1"));
    let filtered = super::apply_entity_filters("moqui.test.TestEntity", Some(condition.clone()));
    assert_eq!(filtered, Some(condition));
    assert!(super::apply_entity_filters("moqui.test.TestEntity", None).is_none());
}

#[test]
fn the_log_lists_the_first_values_of_a_filter_and_counts_the_rest() {
    let ids = |count: usize| {
        (0..count)
            .map(|index| format!("ID{index:03}"))
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(super::listed(&ids(2)), "ID000,ID001");
    let many = super::listed(&ids(super::MAX_LISTED + 1500));
    assert!(many.starts_with("ID000,ID001,"));
    assert!(many.ends_with("ID019 and 1500 more"));
}

#[test]
fn a_filter_map_joins_a_list_of_maps_with_their_own_comparisons() {
    let (facade, _model_dir) = product_facade();
    let model = facade.shared_model();
    let map = |pairs: Vec<(&str, Value)>| -> std::collections::BTreeMap<String, Value> {
        pairs.into_iter().map(|(key, value)| (key.to_string(), value)).collect()
    };
    let as_map = |pairs: Vec<(&str, Value)>| {
        Value::Map(pairs.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
    };
    // [_join:'or', _list:[[ownerPartyId:'ORG1'], [productId:'P%', _comp:'like']]]
    let filter = map(vec![
        ("_join", Value::string("or")),
        (
            "_list",
            Value::List(vec![
                as_map(vec![("ownerPartyId", Value::string("ORG1"))]),
                as_map(vec![
                    ("productId", Value::string("P%")),
                    ("_comp", Value::string("like")),
                ]),
            ]),
        ),
    ]);
    let condition = facade
        .with_entity("test.product.Product", |entity, _, _| {
            super::map_conditions(
                &model,
                entity,
                "test.product.Product",
                super::Relation::Direct,
                &filter,
                (false, ""),
                false,
            )
        })
        .unwrap()
        .expect("a condition");
    let text = format!("{condition:?}");
    assert!(text.starts_with("Or"), "{text}");
    assert!(text.contains("ORG1") && text.contains("Like"), "{text}");
    assert!(!text.contains("_join") && !text.contains("_list"), "{text}");
    assert_eq!(super::comparison_enum("!=").unwrap(), "ENTCO_NOT_EQUALS");
    assert!(super::comparison_enum("sounds-like").is_err());
}

fn product_map<'m>(
    model: &'m std::sync::Arc<moqui_db::model::EntityModel>,
    map: &'m std::collections::BTreeMap<String, Value>,
) -> super::MapOf<'m> {
    super::MapOf {
        model,
        entity_name: "test.product.Product",
        map,
        join_or: false,
        comparison: "",
        empties: false,
    }
}

/// SEC-DAT-11: on a view with two members of the filter's entity (an invoice's from and to parties) each member is held
/// to the whole map on its own, `(from null or from = me) and (to null or to = me)`, so a row with one public party and
/// one of the caller's own is kept; the map's own joins over both members' aliases would make `(from null and to null)
/// or (from = me and to = me)` and hide it.
#[test]
fn a_view_with_two_members_of_the_filters_entity_holds_each_member_to_the_map() {
    let (facade, _model_dir) = product_facade();
    let as_map = |field: &str, value: Value| Value::Map([(field.to_string(), value)].into_iter().collect());
    let filter: std::collections::BTreeMap<String, Value> = [
        ("_join".to_string(), Value::string("or")),
        (
            "_list".to_string(),
            Value::List(vec![
                as_map("ownerPartyId", Value::Null),
                as_map("ownerPartyId", Value::string("ME")),
            ]),
        ),
    ]
    .into();
    let model = facade.shared_model();
    let condition = facade
        .with_entity("test.product.ProductPair", |entity, _, _| {
            super::conditions_for(entity, &product_map(&model, &filter), false, &Default::default())
        })
        .unwrap();
    let held = |alias: &str| {
        Condition::or(vec![
            Condition::is_null(alias),
            Condition::equals(alias, Value::string("ME")),
        ])
    };
    assert_eq!(
        condition,
        Some(Condition::and(vec![held("fromOwnerPartyId"), held("toOwnerPartyId")]))
    );
    // one member of the entity: the map as it is
    let single = facade
        .with_entity(VIEW, |entity, _, _| {
            super::conditions_for(entity, &product_map(&model, &filter), false, &Default::default())
        })
        .unwrap();
    assert_eq!(single, Some(held("ownerPartyId")));
}

/// A view that counts a field and also names it is held by the field, not by its count.
#[test]
fn a_view_that_counts_a_field_is_held_by_the_field() {
    let (facade, _model_dir) = product_facade();
    let filter = [("ownerPartyId".to_string(), Value::string("ME"))].into();
    let model = facade.shared_model();
    let condition = facade
        .with_entity("test.product.ProductCount", |entity, _, _| {
            super::conditions_for(entity, &product_map(&model, &filter), false, &Default::default())
        })
        .unwrap();
    assert_eq!(condition, Some(Condition::equals("ownerPartyId", Value::string("ME"))));
}

/// A member filtered through another (`filter-through`, a shared header listed through its organization records) is held
/// to that member's filter instead of its own, when a filter of the find applies to that member's entity; with no such
/// filter, or through an optional member, which a row need not have, it keeps its own; a direct find always keeps it.
#[test]
fn a_member_filtered_through_another_keeps_its_own_filter_only_without_that_members_filter() {
    let (facade, _model_dir) = product_facade();
    let filter: std::collections::BTreeMap<String, Value> = [("ownerPartyId".to_string(), Value::string("ME"))].into();
    let books: std::collections::BTreeSet<&str> = ["test.product.ProductBook"].into();
    let model = facade.shared_model();
    let on = |view: &str, filtered: &std::collections::BTreeSet<&str>| {
        facade
            .with_entity(view, |entity, _, _| {
                super::conditions_for(entity, &product_map(&model, &filter), false, filtered)
            })
            .unwrap()
    };
    let own = Some(Condition::equals("ownerPartyId", Value::string("ME")));
    assert_eq!(on("test.product.ProductBooks", &books), None);
    assert_eq!(on("test.product.ProductBooks", &Default::default()), own);
    assert_eq!(on("test.product.ProductMaybeBooks", &books), own);
    assert_eq!(on("test.product.Product", &books), own);
}

/// A record of the filter's entity that a view need not have is told from one that the filter hides by the column that the
/// join is on: the member's key, where the key map names a field the member does not have.
#[test]
fn an_optional_member_joined_by_its_key_is_told_missing_by_the_key() {
    let (facade, _model_dir) = product_facade();
    let filter: std::collections::BTreeMap<String, Value> = [("ownerPartyId".to_string(), Value::string("ME"))].into();
    let model = facade.shared_model();
    let condition = facade
        .with_entity("test.product.PlanMaybeProduct", |entity, _, _| {
            super::conditions_for(entity, &product_map(&model, &filter), false, &Default::default())
        })
        .unwrap();
    let none = Condition::is_null(FieldRef::aliased("PROD", "productId"));
    let held = Condition::equals("ownerPartyId", Value::string("ME"));
    assert_eq!(condition, Some(Condition::or(vec![none, held])));
}

/// A view that counts the records of a filtered field counts those the filter lets through: the condition is on the view's
/// plain alias of the field, and on the member's own column when the count is its only alias. It is never on the count,
/// which a find refuses, nor left out, with a set that allows a missing alias either.
#[test]
fn a_count_of_a_filtered_field_is_of_the_records_the_filter_lets_through() {
    let (facade, _model_dir) = product_facade();
    let model = facade.shared_model();
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    for id in ["P1", "P2", "P3"] {
        create(
            &facade,
            "test.product.Product",
            &[("productId", id), ("ownerPartyId", "ORG1")],
        );
    }
    let held = Value::List(vec![Value::string("P1"), Value::string("P3")]);
    let filter: std::collections::BTreeMap<String, Value> = [("productId".to_string(), held.clone())].into();
    for (view, field) in [
        ("test.product.ProductCounts", FieldRef::new("heldProductId")),
        ("test.product.ProductTotals", FieldRef::aliased("PROD", "productId")),
    ] {
        for allow_missing in [false, true] {
            let condition = facade
                .with_entity(view, |entity, _, _| {
                    super::conditions_for(
                        entity,
                        &product_map(&model, &filter),
                        allow_missing,
                        &Default::default(),
                    )
                })
                .unwrap()
                .unwrap_or_else(|| panic!("{view} is not filtered"));
            let Value::List(ids) = &held else { unreachable!() };
            assert_eq!(condition, Condition::is_in(field.clone(), ids.clone()), "{view}");
            let rows = facade.find(view).unwrap().condition(condition).list().unwrap();
            let counts: Vec<String> = rows
                .iter()
                .map(|row| moqui_lib::object::to_plain_string(row.get("productCount").unwrap()))
                .collect();
            assert_eq!(counts, ["2"], "{view}");
        }
    }
}

/// Only an aggregate of the find itself is left without the condition, on each member of the filtered entity alone. A
/// constant that a view gives the filter to compare takes it, and so does a column that a sub-select computes, which leaves
/// out the rows whose first record is another's.
#[test]
fn a_filter_is_kept_off_an_alias_only_when_the_find_aggregates_it() {
    let (facade, _model_dir) = product_facade();
    let model = facade.shared_model();
    let held = |field: FieldRef| Condition::is_in(field, vec![Value::string("ME"), Value::string("_NA_")]);
    let on = |view: &str, filter_entity: &str, field: &str| {
        let ids = Value::List(vec![Value::string("ME"), Value::string("_NA_")]);
        let filter: std::collections::BTreeMap<String, Value> = [(field.to_string(), ids)].into();
        facade
            .with_entity(view, |entity, _, _| {
                let map = super::MapOf {
                    entity_name: filter_entity,
                    ..product_map(&model, &filter)
                };
                super::conditions_for(entity, &map, false, &Default::default())
            })
            .unwrap()
    };
    assert_eq!(
        on("test.product.ProductShared", "test.product.Product", "ownerPartyId"),
        Some(held(FieldRef::new("ownerPartyId")))
    );
    assert_eq!(
        on(
            "test.product.ProductFirstBook",
            "test.product.ProductBook",
            "organizationPartyId"
        ),
        Some(held(FieldRef::new("firstOrganizationId")))
    );
    assert_eq!(
        on("test.product.ProductPairCounts", "test.product.Product", "productId"),
        Some(Condition::and(vec![
            held(FieldRef::new("fromProductId")),
            held(FieldRef::aliased("TO", "productId"))
        ]))
    );
}

/// SEC-DAT-11: a filter term an `allowMissingAlias` set leaves out of a find on a view with no alias for its field is
/// logged, naming the view, the entity and the field; a set that does not allow it is an error.
#[test]
fn a_filter_term_left_out_for_a_missing_alias_is_logged() {
    let (facade, _model_dir) = product_facade();
    let model = facade.shared_model();
    let filter: std::collections::BTreeMap<String, Value> =
        [("privateOwnerTermField".to_string(), Value::string("someone"))].into();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let subscriber = crate::testing::LogSubscriber(std::sync::Arc::clone(&lines));
    let skipped = tracing::subscriber::with_default(subscriber, || {
        facade
            .with_entity(VIEW, |entity, _, _| {
                super::map_conditions(
                    &model,
                    entity,
                    "test.product.Product",
                    super::Relation::Member,
                    &filter,
                    (false, ""),
                    true,
                )
            })
            .unwrap()
    });
    assert!(skipped.is_none());
    let logged = lines.lock().unwrap().join("\n");
    assert!(
        logged.contains(VIEW) && logged.contains("privateOwnerTermField") && logged.contains("allowMissingAlias"),
        "{logged}"
    );
    let refused = facade.with_entity(VIEW, |entity, _, _| {
        super::map_conditions(
            &model,
            entity,
            "test.product.Product",
            super::Relation::Member,
            &filter,
            (false, ""),
            false,
        )
    });
    assert!(refused.is_err());
}

#[test]
fn view_find_applies_user_org_and_skips_active_org_until_set() {
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir("filter-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user("org-user", "org-user");
    {
        let _guard = context.disable_authz();
        seed(&facade);
    }
    context.user_context().insert(
        "filterOrgIds".to_string(),
        Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]),
    );

    // The filters come from the record that allowed this frame.
    context
        .push_checked("AT_ENTITY", VIEW, "view", Authz::Required, Tarpit::Skip, None)
        .expect("the ALL_USERS allow covers the view");
    let incoming = Condition::equals("productId", Value::string("P1"));
    let filtered = super::apply_entity_filters(VIEW, Some(incoming)).expect("user org filter");
    assert!(has_equals(&filtered, "productId", "P1"), "{filtered:?}");
    assert!(has_in(&filtered, "ownerPartyId", &["ORG1", "ORG2"]), "{filtered:?}");
    assert!(!has_equals(&filtered, "ownerPartyId", "ORG9"), "{filtered:?}");

    // SEC-AI-102: a filter reads the user context alone, not a name the screen or service running the find set (a
    // preview's proposed text may set one), so the active org set stays off and no org of its own is let in
    set_context_name("activeOrgId", Value::string("ORG9")).unwrap();
    set_context_name("filterOrgIds", Value::List(vec![Value::string("ORG9")])).unwrap();
    let from_context = super::apply_entity_filters(VIEW, None).expect("user org filter");
    assert!(
        has_in(&from_context, "ownerPartyId", &["ORG1", "ORG2"]),
        "{from_context:?}"
    );
    assert!(!has_equals(&from_context, "ownerPartyId", "ORG9"), "{from_context:?}");
    assert!(!format!("{from_context:?}").contains("ORG9"), "{from_context:?}");
    clear_context_stack();

    context
        .user_context()
        .insert("activeOrgId".to_string(), Value::string("ORG9"));
    let both = super::apply_entity_filters(VIEW, None).expect("both filters");
    assert!(has_in(&both, "ownerPartyId", &["ORG1", "ORG2"]), "{both:?}");
    assert!(has_equals(&both, "ownerPartyId", "ORG9"), "{both:?}");

    // A view not in the model, as a dynamic view is, gets the same filters on its members.
    let mut dynamic = facade.with_entity(VIEW, |entity, _, _| Ok(entity.clone())).unwrap();
    dynamic.full_name = "dynamic.ProductFilterView".to_string();
    let on_dynamic = super::apply_view_filters(&dynamic, None).expect("filters on the dynamic view");
    assert!(has_in(&on_dynamic, "ownerPartyId", &["ORG1", "ORG2"]), "{on_dynamic:?}");
    assert!(has_equals(&on_dynamic, "ownerPartyId", "ORG9"), "{on_dynamic:?}");

    // `getFindFiltersForUser` lists the filters behind those terms, by set
    let sets: Vec<String> = super::find_filters_for_user(VIEW)
        .unwrap()
        .iter()
        .map(|filter| super::text(filter, "entityFilterSetId"))
        .collect();
    assert!(sets.contains(&"TEST_USER_ORG".to_string()), "{sets:?}");
    assert!(sets.contains(&"TEST_ACTIVE_ORG".to_string()), "{sets:?}");
    assert!(super::find_filters_for_user("moqui.security.UserAccount")
        .unwrap()
        .is_empty());

    // the orgs come from ec.user.context, as setup#UserOrganizationInfo puts them
    clear_context_stack();
    context.user_context().clear();
    assert!(crate::script::eval_condition(
        "(ec.user.context.filterOrgIds = ['ORG7']) && ec.user.context.filterOrgIds[0] === 'ORG7' \
                && Object.keys(ec.user.context).includes('filterOrgIds') && ec.user.context.missing === undefined"
    )
    .unwrap());
    let from_user = super::apply_entity_filters(VIEW, None).expect("user org filter from the user context");
    assert!(has_in(&from_user, "ownerPartyId", &["ORG7"]), "{from_user:?}");
    context.user_context().clear();

    context.pop().unwrap();

    // The same filters on a real find through the view: ORG9 is out until the active org is set.
    {
        let _guard = context.disable_authz();
        for (id, owner) in [("P1", "ORG1"), ("P2", "ORG9"), ("P3", "ORG2")] {
            create(
                &facade,
                "test.product.Product",
                &[("productId", id), ("ownerPartyId", owner)],
            );
        }
    }
    clear_context_stack();
    context.user_context().insert(
        "filterOrgIds".to_string(),
        Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]),
    );
    let ids = |facade: &EntityFacade| -> Vec<String> {
        let mut ids: Vec<String> = facade
            .find(VIEW)
            .unwrap()
            .list()
            .unwrap()
            .values()
            .iter()
            .filter_map(|row| row.get("productId").and_then(Value::as_str).map(str::to_string))
            .collect();
        ids.sort();
        ids
    };
    // applyCond on the active org set skips it while activeOrgId is unset.
    assert_eq!(ids(&facade), ["P1", "P3"]);
    // a one-row find by key, as an agent card reads its record (moqui_llm::tools::catalog::entity_record)
    let record = |id: &str| {
        facade
            .find(VIEW)
            .unwrap()
            .eq("productId", Value::string(id))
            .one()
            .unwrap()
    };
    assert!(record("P1").is_some(), "agent cards may show an authorized row");
    assert!(
        record("P2").is_none(),
        "agent cards must apply the same org filters as entity finds"
    );
    context
        .user_context()
        .insert("activeOrgId".to_string(), Value::string("ORG1"));
    assert_eq!(ids(&facade), ["P1"]);

    // The filter sets are kept for an authorization generation, and a write to a filter table moves it.
    {
        let _guard = context.disable_authz();
        facade
            .find("moqui.security.ArtifactAuthzFilter")
            .unwrap()
            .eq("artifactAuthzId", Value::string("TEST_ORG_AUTHZ"))
            .eq("entityFilterSetId", Value::string("TEST_ACTIVE_ORG"))
            .one()
            .unwrap()
            .expect("the active org link")
            .delete(&facade)
            .unwrap();
    }
    assert_eq!(ids(&facade), ["P1", "P3"]);

    context.user_context().clear();
    clear_context_stack();
    session::reset_session();
}

/// plans/archive/IronCalc-DB.md, Access profiles: an engine that enters a profile artifact (an inheritable
/// always-allow) before it reads gets that record's filters on every find below, for a user who also holds an
/// unfiltered grant on the same entity. Without the frame the other grant answers and nothing is filtered.
#[test]
fn a_profile_frame_gives_its_filters_to_finds_below_whatever_else_the_user_holds() {
    const PROFILE: &str = "org.moqui.calc.profile.test";
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir("filter-profile-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user("profile-user", "profile-user");
    {
        let _guard = context.disable_authz();
        // the user's other grant: the entity and its view, no filter
        for name in ["test.product.Product", VIEW] {
            create(
                &facade,
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", "TEST_OPEN"),
                    ("artifactName", name),
                    ("artifactTypeEnumId", "AT_ENTITY"),
                ],
            );
        }
        create(
            &facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "TEST_OPEN_AUTHZ"),
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TEST_OPEN"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
        // the profile: its artifact, inheritable, allowed always for view, with the organization filter set
        create(
            &facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "TEST_PROFILE"),
                ("artifactName", PROFILE),
                ("artifactTypeEnumId", "AT_SERVICE"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            &facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "TEST_PROFILE_AUTHZ"),
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TEST_PROFILE"),
                ("authzTypeEnumId", "AUTHZT_ALWAYS"),
                ("authzActionEnumId", "AUTHZA_VIEW"),
            ],
        );
        create(
            &facade,
            "moqui.security.EntityFilterSet",
            &[("entityFilterSetId", "TEST_PROFILE_ORG")],
        );
        create(
            &facade,
            "moqui.security.EntityFilter",
            &[
                ("entityFilterId", "TEST_PROFILE_ORG_A"),
                ("entityFilterSetId", "TEST_PROFILE_ORG"),
                ("entityName", "test.product.Product"),
                ("filterMap", "({ ownerPartyId: filterOrgIds })"),
            ],
        );
        create(
            &facade,
            "moqui.security.ArtifactAuthzFilter",
            &[
                ("artifactAuthzId", "TEST_PROFILE_AUTHZ"),
                ("entityFilterSetId", "TEST_PROFILE_ORG"),
            ],
        );
        for (id, owner) in [("P1", "ORG1"), ("P2", "ORG9"), ("P3", "ORG2")] {
            create(
                &facade,
                "test.product.Product",
                &[("productId", id), ("ownerPartyId", owner)],
            );
        }
    }
    context.user_context().insert(
        "filterOrgIds".to_string(),
        Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]),
    );
    let ids = |entity: &str| -> Vec<String> {
        let mut ids: Vec<String> = facade
            .find(entity)
            .unwrap()
            .list()
            .unwrap()
            .values()
            .iter()
            .filter_map(|row| row.get("productId").and_then(Value::as_str).map(str::to_string))
            .collect();
        ids.sort();
        ids
    };
    // by the open grant alone: every row
    assert_eq!(ids("test.product.Product"), ["P1", "P2", "P3"]);
    assert_eq!(ids(VIEW), ["P1", "P2", "P3"]);

    // under the profile: its filters, on the entity and through the view's alias
    context
        .push_checked("AT_SERVICE", PROFILE, "view", Authz::Required, Tarpit::Skip, None)
        .expect("the profile is granted");
    assert_eq!(ids("test.product.Product"), ["P1", "P3"]);
    assert_eq!(ids(VIEW), ["P1", "P3"]);
    // a user with no organization gets a term that matches nothing (`1 = 0`, which the in-memory test database does
    // not parse, so the condition is read and no find is run)
    context
        .user_context()
        .insert("filterOrgIds".to_string(), Value::List(Vec::new()));
    let none = super::apply_entity_filters("test.product.Product", None).expect("a term for no organization");
    assert!(!has_in(&none, "ownerPartyId", &["ORG1"]), "{none:?}");
    // off the profile the open grant answers again
    context.pop().unwrap();
    assert_eq!(ids(VIEW), ["P1", "P2", "P3"]);

    // two members of a view with the same map, which may read the database: it runs once for the find
    {
        let _guard = context.disable_authz();
        for (id, entity) in [
            ("TEST_COUNTED_A", "test.product.Product"),
            ("TEST_COUNTED_B", "test.product.ProductBook"),
        ] {
            create(
                &facade,
                "moqui.security.EntityFilter",
                &[
                    ("entityFilterId", id),
                    ("entityFilterSetId", "TEST_PROFILE_ORG"),
                    ("entityName", entity),
                    (
                        "filterMap",
                        "(ec.user.context.runs = (ec.user.context.runs || 0) + 1, { productId: 'P1' })",
                    ),
                ],
            );
        }
    }
    context
        .push_checked("AT_SERVICE", PROFILE, "view", Authz::Required, Tarpit::Skip, None)
        .expect("the profile is granted");
    let books = super::apply_entity_filters("test.product.ProductBooks", None).expect("the book's filter");
    assert!(has_equals(&books, "productId", "P1"), "{books:?}");
    assert!(crate::script::eval_condition("ec.user.context.runs === 1").unwrap());
    super::apply_entity_filters("test.product.ProductBooks", None).expect("the book's filter");
    assert!(
        crate::script::eval_condition("ec.user.context.runs === 2").unwrap(),
        "the next find asks again"
    );

    // a map that cannot be evaluated closes the find, and who asks is told of it once
    {
        let _guard = context.disable_authz();
        create(
            &facade,
            "moqui.security.EntityFilter",
            &[
                ("entityFilterId", "TEST_BROKEN"),
                ("entityFilterSetId", "TEST_PROFILE_ORG"),
                ("entityName", "test.product.ProductBook"),
                ("filterMap", "({ productId: noSuchName.of })"),
            ],
        );
    }
    super::begin_closed_filters();
    super::apply_entity_filters("test.product.ProductBook", None).expect("a term that matches nothing");
    super::apply_entity_filters("test.product.ProductBook", None).expect("a term that matches nothing");
    let closed = super::end_closed_filters();
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0].entity_name, "test.product.ProductBook");
    super::apply_entity_filters("test.product.ProductBook", None).expect("a term that matches nothing");
    assert!(
        super::end_closed_filters().is_empty(),
        "none is kept that nobody asked for"
    );
    context.pop().unwrap();
    context.user_context().clear();

    clear_context_stack();
    session::reset_session();
}

/// The user holds an unfiltered and a filtered grant of the entity, and the filtered one authorizes the find. Withheld
/// for agents (user/withhold.rs), the filtered grant's filters still apply: the narrowing only adds restrictions, so the
/// unfiltered grant left in place does not widen the rows.
#[test]
fn a_withheld_filtered_grant_keeps_its_filters() {
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir("filter-withheld-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user("withheld-user", "withheld-user");
    {
        let _guard = context.disable_authz();
        for (group, authz) in [("TEST_PLAIN", "TEST_PLAIN_AUTHZ"), ("TEST_SCOPED", "TEST_SCOPED_AUTHZ")] {
            create(
                &facade,
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", group),
                    ("artifactName", "test.product.Product"),
                    ("artifactTypeEnumId", "AT_ENTITY"),
                ],
            );
            create(
                &facade,
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", authz),
                    ("userGroupId", "ALL_USERS"),
                    ("artifactGroupId", group),
                    ("authzTypeEnumId", "AUTHZT_ALLOW"),
                    ("authzActionEnumId", "AUTHZA_ALL"),
                ],
            );
        }
        create(
            &facade,
            "moqui.security.EntityFilterSet",
            &[("entityFilterSetId", "TEST_SCOPED_ORG")],
        );
        create(
            &facade,
            "moqui.security.EntityFilter",
            &[
                ("entityFilterId", "TEST_SCOPED_ORG_A"),
                ("entityFilterSetId", "TEST_SCOPED_ORG"),
                ("entityName", "test.product.Product"),
                ("filterMap", "({ ownerPartyId: filterOrgIds })"),
            ],
        );
        create(
            &facade,
            "moqui.security.ArtifactAuthzFilter",
            &[
                ("artifactAuthzId", "TEST_SCOPED_AUTHZ"),
                ("entityFilterSetId", "TEST_SCOPED_ORG"),
            ],
        );
        for (id, owner) in [("P1", "ORG1"), ("P2", "ORG9"), ("P3", "ORG2")] {
            create(
                &facade,
                "test.product.Product",
                &[("productId", id), ("ownerPartyId", owner)],
            );
        }
    }
    context.user_context().insert(
        "filterOrgIds".to_string(),
        Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]),
    );
    let ids = || -> Vec<String> {
        let mut ids: Vec<String> = facade
            .find("test.product.Product")
            .unwrap()
            .list()
            .unwrap()
            .values()
            .iter()
            .filter_map(|row| row.get("productId").and_then(Value::as_str).map(str::to_string))
            .collect();
        ids.sort();
        ids
    };
    // the record read last authorizes the find, as Java's: here the filtered one
    assert_eq!(ids(), ["P1", "P3"]);
    crate::user::withhold::set_withheld(Some(std::sync::Arc::new(crate::user::withhold::Withheld {
        artifact_groups: ["TEST_SCOPED".to_string()].into(),
        ..Default::default()
    })));
    assert_eq!(
        ids(),
        ["P1", "P3"],
        "withheld, the filtered grant's filters still apply"
    );
    crate::user::withhold::set_withheld(None);

    clear_context_stack();
    session::reset_session();
}

/// A write is held to the filters of the grant that authorizes it as a find is, as `write-filters` says: a user of two
/// organizations writes the rows of either, and with `refuse` a row of another is refused as one the user is not
/// authorized for. With `log` the write goes on, with `off` no filter is read, and with authorization off, as in a
/// system job, no write is held.
#[test]
fn a_write_is_held_to_the_entity_filters_as_the_conf_says() {
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir("filter-write-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let mode = |mode: &str| write_mode(&factory, mode);
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user("write-user", "write-user");
    let product = |id: &str, owner: &str| {
        let mut value = facade.make_value("test.product.Product").unwrap();
        value.set("productId", Value::string(id));
        value.set("ownerPartyId", Value::string(owner));
        value
    };
    {
        let _guard = context.disable_authz();
        for name in [
            "test.product.Product",
            "test.product.ProductBook",
            "test.product.ProductPlan",
        ] {
            create(
                &facade,
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", "TEST_WRITE"),
                    ("artifactName", name),
                    ("artifactTypeEnumId", "AT_ENTITY"),
                ],
            );
        }
        create(
            &facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "TEST_WRITE_AUTHZ"),
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TEST_WRITE"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
        create(
            &facade,
            "moqui.security.EntityFilterSet",
            &[("entityFilterSetId", "TEST_WRITE_ORG")],
        );
        create(
            &facade,
            "moqui.security.EntityFilter",
            &[
                ("entityFilterId", "TEST_WRITE_ORG_A"),
                ("entityFilterSetId", "TEST_WRITE_ORG"),
                ("entityName", "test.product.Product"),
                ("filterMap", "({ ownerPartyId: filterOrgIds })"),
            ],
        );
        // the plans the user finds are listed by id, so what they may create is said apart
        create(
            &facade,
            "moqui.security.EntityFilter",
            &[
                ("entityFilterId", "TEST_WRITE_ORG_B"),
                ("entityFilterSetId", "TEST_WRITE_ORG"),
                ("entityName", "test.product.ProductPlan"),
                ("filterMap", "({ planId: filterPlanIds })"),
                ("writeMap", "({ ownerPartyId: filterOrgIds })"),
            ],
        );
        create(
            &facade,
            "moqui.security.ArtifactAuthzFilter",
            &[
                ("artifactAuthzId", "TEST_WRITE_AUTHZ"),
                ("entityFilterSetId", "TEST_WRITE_ORG"),
            ],
        );
        product("P9", "ORG9").create(&facade).unwrap();
    }
    context.user_context().insert(
        "filterOrgIds".to_string(),
        Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]),
    );
    let refused = |result: Result<(), moqui_lib::error::Error>| {
        let err = crate::context::Error::from(result.expect_err("outside the filters"));
        assert_eq!(err.kind(), crate::context::ErrorKind::Unauthorized, "{err}");
        let text = err.to_string();
        assert!(
            text.contains("write-user") && text.contains("test.product.Product"),
            "{text}"
        );
        assert!(!text.contains("ORG9"), "nothing of the row: {text}");
    };
    // a stored row outside the filters is one that is not there
    let absent = |id: &str, operation: &str, result: Result<(), moqui_lib::error::Error>| {
        assert_eq!(
            result.expect_err("no such row for the user").to_string(),
            format!("Tried to {operation} a value that does not exist [test.product.Product: productId={id}]")
        );
    };

    // the user's own rows, created, changed and moved between their organizations, stored and deleted
    mode("refuse");
    let mut own = product("P1", "ORG1");
    own.create(&facade).unwrap();
    own.set("ownerPartyId", Value::string("ORG2"));
    own.update(&facade).unwrap();
    product("P1", "ORG1").create_or_update(&facade).unwrap();
    product("P2", "ORG2").create_or_update(&facade).unwrap();
    own.delete(&facade).unwrap();
    assert_eq!(facade.find("test.product.Product").unwrap().delete_all().unwrap(), 1);
    // an entity no filter names
    create(
        &facade,
        "test.product.ProductBook",
        &[("productId", "P1"), ("organizationPartyId", "ORG9")],
    );

    // a row of another organization, before or after the write
    refused(product("P3", "ORG9").create(&facade));
    for id in ["P9", "P8"] {
        absent(id, "update", product(id, "ORG1").update(&facade));
        absent(id, "delete", product(id, "ORG9").delete(&facade));
    }
    product("P4", "ORG1").create(&facade).unwrap();
    refused(product("P4", "ORG9").update(&facade));

    // a filter that lists the user's rows by id: a new one is held to its write map, a stored one to the list
    let plan = |id: &str, owner: &str| {
        let mut value = facade.make_value("test.product.ProductPlan").unwrap();
        value.set("planId", Value::string(id));
        value.set("ownerPartyId", Value::string(owner));
        value
    };
    let find_plan = || facade.find("test.product.ProductPlan").unwrap().list().unwrap().len();
    let listed = |ids: &[&str]| {
        context.user_context().insert(
            "filterPlanIds".to_string(),
            Value::List(ids.iter().map(|id| Value::string(*id)).collect()),
        );
    };
    listed(&["L0"]);
    plan("L1", "ORG1").create(&facade).unwrap();
    assert!(plan("L2", "ORG9").create(&facade).is_err());
    let rename = || {
        let mut value = facade.make_value("test.product.ProductPlan").unwrap();
        value.set("planId", Value::string("L1"));
        value.set("planName", Value::string("Autumn"));
        value.update(&facade)
    };
    assert_eq!(
        rename().expect_err("not in the list").to_string(),
        "Tried to update a value that does not exist [test.product.ProductPlan: planId=L1]"
    );
    assert_eq!(find_plan(), 0);
    listed(&["L1"]);
    rename().unwrap();
    assert_eq!(find_plan(), 1);

    // authorization off, as in a system job
    {
        let _guard = context.disable_authz();
        product("P3", "ORG9").create(&facade).unwrap();
        product("P3", "ORG9").delete(&facade).unwrap();
    }

    mode("log");
    product("P3", "ORG9").create(&facade).unwrap();
    product("P3", "ORG9").delete(&facade).unwrap();
    mode("off");
    product("P3", "ORG9").create(&facade).unwrap();
    product("P3", "ORG9").delete(&facade).unwrap();

    clear_context_stack();
    session::reset_session();
}

/// HL-024: a cluster peer's change to the filter tables reaches this process only as a remote invalidation, or as the
/// whole-cache clear after a LISTEN reconnect. Each moves the authorization generation, so the filter sets are read
/// again. The generation is a process static other tests move too, so what this thread moved is counted apart.
#[test]
fn a_remote_invalidation_and_a_whole_clear_read_the_filter_sets_again() {
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir("filter-remote-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user("org-user", "org-user");
    {
        let _guard = context.disable_authz();
        seed(&facade);
        for (id, owner) in [("P1", "ORG1"), ("P2", "ORG9"), ("P3", "ORG2")] {
            create(
                &facade,
                "test.product.Product",
                &[("productId", id), ("ownerPartyId", owner)],
            );
        }
    }
    context.user_context().insert(
        "filterOrgIds".to_string(),
        Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]),
    );
    context
        .user_context()
        .insert("activeOrgId".to_string(), Value::string("ORG1"));
    let ids = || -> Vec<String> {
        let mut ids: Vec<String> = facade
            .find(VIEW)
            .unwrap()
            .list()
            .unwrap()
            .values()
            .iter()
            .filter_map(|row| row.get("productId").and_then(Value::as_str).map(str::to_string))
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(), ["P1"]);
    // A peer's delete: the row goes from the database with no write through this facade.
    let peer_delete = |filter_id: &str| {
        let condition = Condition::equals("entityFilterId", Value::string(filter_id));
        let statement = facade
            .with_entity("moqui.security.EntityFilter", |entity, dialect, _| {
                moqui_db::sql::delete(entity, dialect, Some(&condition))
            })
            .unwrap();
        let tx = facade.transactions_for("moqui.security.EntityFilter").unwrap();
        let deleted = crate::entity::exec::execute_tx(&tx, &statement.sql, &statement.params).unwrap();
        assert_eq!(deleted, 1);
    };

    peer_delete("TEST_ACTIVE_ORG_A");
    let moved = crate::user::authz::moved_here();
    crate::entity::cache::clear_one_cache(&facade, "moqui.security.EntityFilter", None).unwrap();
    assert!(
        crate::user::authz::moved_here() > moved,
        "a remote invalidation moves the generation"
    );
    assert_eq!(ids(), ["P1", "P3"], "the active org filter is gone");

    peer_delete("TEST_USER_ORG_A");
    let moved = crate::user::authz::moved_here();
    crate::entity::cache::clear_all_list_caches(&facade).unwrap();
    assert!(
        crate::user::authz::moved_here() > moved,
        "a whole-cache clear moves the generation"
    );
    assert_eq!(ids(), ["P1", "P2", "P3"], "the user org filter is gone");

    clear_context_stack();
    session::reset_session();
}

/// The list on a page is watched with the entity filter of its user: they hear of a row that comes into it when they may see
/// it, of one they may not see nothing, and once their right to the list was taken away nothing at all.
#[test]
fn a_page_hears_of_a_row_in_its_list_by_the_filter_of_its_user() {
    use crate::watch::{read, Credential, Live, Part, TabKey};

    const BOOKS: &str = "test.product.ProductBooks";
    session::reset_session();
    clear_context_stack();
    let runtime = temp_dir("filter-list-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    let (facade, _model_dir) = product_facade();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    session::set_user("list-user", "list-user");
    let watches = facade.watches();
    {
        let _guard = context.disable_authz();
        seed(&facade);
        create(
            &facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "TEST_ORG"),
                ("artifactName", BOOKS),
                ("artifactTypeEnumId", "AT_ENTITY"),
                ("nameIsPattern", "N"),
            ],
        );
        let authz = facade.find("moqui.security.ArtifactAuthz").unwrap();
        let authz = authz
            .eq("artifactAuthzId", Value::string("TEST_ORG_AUTHZ"))
            .one()
            .unwrap();
        let mut authz = authz.unwrap();
        authz.set("userGroupId", Value::string("TEST_STAFF"));
        authz.update(&facade).unwrap();
        let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
        member.set("userGroupMemberId", Value::string("TEST_MEMBER"));
        member.set("userGroupId", Value::string("TEST_STAFF"));
        member.set("userId", Value::string("list-user"));
        member.set("fromDate", Value::Timestamp("2020-01-01T00:00:00Z".parse().unwrap()));
        member.create(&facade).unwrap();
    }
    let orgs = Value::List(vec![Value::string("ORG1"), Value::string("ORG2")]);
    context.user_context().insert("filterOrgIds".to_string(), orgs);

    let page = |body: &dyn Fn()| {
        let reader = read::start_page(&facade).unwrap();
        body();
        let key = TabKey {
            user: "list-user".into(),
            tab: "tab1".into(),
        };
        let part = Part {
            key: key.clone(),
            credential: Credential::Session("s1".into()),
            scope: "page".into(),
            load: 1,
        };
        assert!(watches.register(part, reader.finish()));
        let live = Live {
            visible: true,
            editing: false,
            scopes: vec![("page".into(), 1)],
            up_to: 1,
            heard: None,
        };
        watches.show(key, Credential::Session("s1".into()), 1, live);
    };
    let list = || facade.find(VIEW).unwrap().list().map(|list| list.len());
    let make = |name: &str, fields: &[(&str, &str)]| {
        let _guard = context.disable_authz();
        create(&facade, name, fields);
        // as the server does, on a thread with no context
        std::thread::scope(|scope| scope.spawn(|| watches.answer_asks(&facade)).join().unwrap());
        watches.take_news().len()
    };
    let write = |id: &str, owner: &str| make("test.product.Product", &[("productId", id), ("ownerPartyId", owner)]);
    page(&|| assert_eq!(list().unwrap(), 0));
    assert_eq!(watches.stats().lists, 1);
    assert_eq!(write("P1", "ORG9"), 0, "of an organization that is not theirs");
    assert_eq!(write("P2", "ORG1"), 1);
    // where the filter goes by the owner of another record, the database says whether they may see the row
    let books = || assert!(facade.find(BOOKS).unwrap().list().unwrap().is_empty());
    page(&books);
    for (id, told) in [("P1", 0), ("P2", 1)] {
        let book = [("productId", id), ("organizationPartyId", "ORG1")];
        assert_eq!(make("test.product.ProductBook", &book), told, "{id}");
    }
    let counts = watches.stats().of_lists;
    assert_eq!((counts.asked, counts.found), (2, 1));

    page(&|| assert_eq!(list().unwrap(), 1));
    let orgs = |orgs: &[&str]| Value::List(orgs.iter().map(|org| Value::string(*org)).collect());
    // the filter as it is when the page is made
    context
        .user_context()
        .insert("filterOrgIds".to_string(), orgs(&["ORG9"]));
    page(&|| assert_eq!(list().unwrap(), 1));
    assert_eq!(write("P3", "ORG1"), 0);
    assert_eq!(write("P4", "ORG9"), 1);

    // what the page reads with authorization disabled is not the user's to hear of
    page(&|| {
        let _guard = context.disable_authz();
        assert_eq!(list().unwrap(), 4);
    });
    assert_eq!((watches.stats().lists, write("P5", "ORG9")), (0, 0));

    page(&|| assert_eq!(list().unwrap(), 3));
    {
        let _guard = context.disable_authz();
        let member = facade.find("moqui.security.UserGroupMember").unwrap();
        let member = member
            .eq("userGroupMemberId", Value::string("TEST_MEMBER"))
            .one()
            .unwrap();
        member.unwrap().delete(&facade).unwrap();
    }
    assert_eq!(write("P6", "ORG9"), 0, "they are of the group no more");
    // the page read again is refused the list, and goes on without it
    page(&|| assert!(list().is_err()));
    assert_eq!((watches.stats().lists, write("P7", "ORG9")), (0, 0));

    context.user_context().clear();
    clear_context_stack();
    session::reset_session();
}

fn seed(facade: &EntityFacade) {
    create(
        facade,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", "TEST_ORG"),
            ("artifactName", VIEW),
            ("artifactTypeEnumId", "AT_ENTITY"),
            ("nameIsPattern", "N"),
        ],
    );
    create(
        facade,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", "TEST_ORG_AUTHZ"),
            ("userGroupId", "ALL_USERS"),
            ("artifactGroupId", "TEST_ORG"),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
    create(
        facade,
        "moqui.security.EntityFilterSet",
        &[
            ("entityFilterSetId", "TEST_USER_ORG"),
            ("description", "User Organization Filters"),
        ],
    );
    create(
        facade,
        "moqui.security.EntityFilter",
        &[
            ("entityFilterId", "TEST_USER_ORG_A"),
            ("entityFilterSetId", "TEST_USER_ORG"),
            ("entityName", "test.product.Product"),
            ("filterMap", "({ ownerPartyId: filterOrgIds })"),
        ],
    );
    // a filter on another entity whose map does not evaluate; finds on the product view do not run it
    create(
        facade,
        "moqui.security.EntityFilter",
        &[
            ("entityFilterId", "TEST_USER_ORG_BROKEN"),
            ("entityFilterSetId", "TEST_USER_ORG"),
            ("entityName", "test.party.Party"),
            ("filterMap", "[ownerPartyId:(['_NA_']+"),
        ],
    );
    create(
        facade,
        "moqui.security.EntityFilterSet",
        &[
            ("entityFilterSetId", "TEST_ACTIVE_ORG"),
            ("description", "Active Organization Filters"),
            ("applyCond", "activeOrgId"),
            ("allowMissingAlias", "Y"),
        ],
    );
    create(
        facade,
        "moqui.security.EntityFilter",
        &[
            ("entityFilterId", "TEST_ACTIVE_ORG_A"),
            ("entityFilterSetId", "TEST_ACTIVE_ORG"),
            ("entityName", "test.product.Product"),
            ("filterMap", "({ ownerPartyId: activeOrgId })"),
        ],
    );
    create(
        facade,
        "moqui.security.ArtifactAuthzFilter",
        &[
            ("artifactAuthzId", "TEST_ORG_AUTHZ"),
            ("entityFilterSetId", "TEST_USER_ORG"),
        ],
    );
    create(
        facade,
        "moqui.security.ArtifactAuthzFilter",
        &[
            ("artifactAuthzId", "TEST_ORG_AUTHZ"),
            ("entityFilterSetId", "TEST_ACTIVE_ORG"),
        ],
    );
}

/// `write-filters` for this factory alone: a setting of the process would reach the tests that run beside.
pub(super) fn write_mode(factory: &ExecutionContextFactory, mode: &str) {
    factory.set_conf_overlay([(super::WRITE_FILTERS.to_string(), mode.to_string())].into());
}

pub(super) fn create(facade: &EntityFacade, name: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(name).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

fn has_equals(condition: &Condition, field: &str, expected: &str) -> bool {
    match condition {
        Condition::Equals(field_ref, value) => field_ref.name == field && value.as_str() == Some(expected),
        Condition::And(parts) | Condition::Or(parts) => parts.iter().any(|part| has_equals(part, field, expected)),
        Condition::Not(inner) => has_equals(inner, field, expected),
        _ => false,
    }
}

fn has_in(condition: &Condition, field: &str, expected: &[&str]) -> bool {
    match condition {
        Condition::In(field_ref, values) => {
            field_ref.name == field
                && values.len() == expected.len()
                && values
                    .iter()
                    .zip(expected)
                    .all(|(value, want)| value.as_str() == Some(*want))
        }
        Condition::And(parts) | Condition::Or(parts) => parts.iter().any(|part| has_in(part, field, expected)),
        Condition::Not(inner) => has_in(inner, field, expected),
        _ => false,
    }
}

fn product_facade() -> (EntityFacade, TempDir) {
    facade_with(PRODUCT_XML)
}

/// An in-memory database of the framework's entities and those of `entities`, an entity file.
pub(crate) fn facade_with(entities: &str) -> (EntityFacade, TempDir) {
    let root = temp_dir("product-fw");
    let entity_dir = root.path().join("entity");
    let conf_dir = root.path().join("conf");
    std::fs::create_dir_all(&entity_dir).unwrap();
    std::fs::create_dir_all(&conf_dir).unwrap();
    let real = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    moqui_lib::fs_link::link(
        &real.join("conf/MoquiDefaultConf.xml"),
        &conf_dir.join("MoquiDefaultConf.xml"),
    )
    .unwrap();
    let test_entities = std::fs::read_dir(real.join("test/entity")).unwrap();
    for entry in std::fs::read_dir(real.join("entity")).unwrap().chain(test_entities) {
        let entry = entry.unwrap();
        if !entry.file_type().unwrap().is_file() {
            continue;
        }
        moqui_lib::fs_link::link(&entry.path(), &entity_dir.join(entry.file_name())).unwrap();
    }
    std::fs::write(entity_dir.join("TestFilterEntities.xml"), entities).unwrap();
    (open_mem(root.path()), root)
}

fn open_mem(framework_dir: &Path) -> EntityFacade {
    crate::testing::open_at(framework_dir)
}

pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn temp_dir(label: &str) -> TempDir {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("moqui-{label}-{}-{nanos}-{seq}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    TempDir(path)
}
