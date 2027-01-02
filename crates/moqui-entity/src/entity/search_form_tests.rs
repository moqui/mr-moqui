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

use std::collections::BTreeMap;

use moqui_db::sql::Condition;
use moqui_lib::object::Value;

fn input(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), Value::string(*v)))
        .collect()
}

fn find() -> super::EntityFind {
    let facade = crate::testing::open();
    facade.find("moqui.test.TestEntity").unwrap()
}

fn conditions(result: &super::SearchFormResult) -> Vec<Condition> {
    result.find.conditions.clone()
}

fn search(pairs: &[(&str, &str)]) -> super::SearchFormResult {
    find()
        .search_form_map(&input(pairs), &BTreeMap::new(), "", "", false)
        .unwrap()
}

#[test]
fn operators_build_the_conditions_java_builds() {
    assert_eq!(
        conditions(&search(&[("testMedium", "alp"), ("testMedium_op", "contains")])),
        [Condition::contains("testMedium", Value::string("alp"))]
    );
    // The text as typed, which the condition escapes: not a pattern (Big-Reviews1 4.2).
    assert_eq!(
        conditions(&search(&[
            ("testMedium", "50%_"),
            ("testMedium_op", "contains"),
            ("testMedium_not", "Y")
        ])),
        [Condition::not_contains("testMedium", Value::string("50%_"))]
    );
    assert_eq!(
        conditions(&search(&[("testMedium", "a%"), ("testMedium_op", "like")])),
        [Condition::like("testMedium", Value::string("a%"))]
    );
    assert_eq!(
        conditions(&search(&[
            ("testMedium", "alp"),
            ("testMedium_op", "begins"),
            ("testMedium_not", "Y")
        ])),
        [Condition::negate(Condition::begins("testMedium", Value::string("alp")))]
    );
    assert_eq!(
        conditions(&search(&[("testId", "A,B"), ("testId_op", "in")])),
        [Condition::is_in("testId", vec![Value::string("A"), Value::string("B")])]
    );
    assert_eq!(
        conditions(&search(&[("testId", "A"), ("testId_ic", "true")])),
        [Condition::ignore_case(Condition::equals("testId", Value::string("A")))]
    );
    // "empty" needs no value: null or the empty string, and "not" is neither.
    assert_eq!(
        conditions(&search(&[("testMedium_op", "empty")])),
        [Condition::or(vec![
            Condition::is_null("testMedium"),
            Condition::equals("testMedium", Value::string(""))
        ])]
    );
    // An empty value makes no condition, and so does a field the form did not send.
    let empty = search(&[("testMedium", ""), ("other", "x")]);
    assert!(conditions(&empty).is_empty());
    assert!(!empty.find.has_search_parameters);
}

#[test]
fn ignore_case_is_not_for_in_and_not_also_finds_the_empty_rows() {
    // Java attaches `_ic` to equals, like, contains and begins only.
    assert_eq!(
        conditions(&search(&[
            ("testId", "A,B"),
            ("testId_op", "in"),
            ("testId_ic", "true")
        ])),
        [Condition::is_in("testId", vec![Value::string("A"), Value::string("B")])]
    );
    assert_eq!(
        conditions(&search(&[
            ("testMedium", "alp"),
            ("testMedium_op", "begins"),
            ("testMedium_ic", "Y")
        ])),
        [Condition::ignore_case(Condition::begins(
            "testMedium",
            Value::string("alp")
        ))]
    );
    // Java's `orNull`: "not" on equals and in also finds the rows with no value.
    assert_eq!(
        conditions(&search(&[("testId", "A"), ("testId_not", "Y")])),
        [Condition::or(vec![
            Condition::not_equals("testId", Value::string("A")),
            Condition::is_null("testId")
        ])]
    );
    assert_eq!(
        conditions(&search(&[
            ("testId", "A,B"),
            ("testId_op", "in"),
            ("testId_not", "true")
        ])),
        [Condition::or(vec![
            Condition::not_in("testId", vec![Value::string("A"), Value::string("B")]),
            Condition::is_null("testId")
        ])]
    );
}

#[test]
fn a_form_value_is_anded_with_the_finds_own_and_the_cache_is_off_unless_asked_for() {
    // A form's input never replaces the find's own condition on the field, which may be a security one (found while
    // fixing SEC-BOS-97); Java's replaced it in its simple map.
    let anded = find()
        .eq("testId", Value::string("A"))
        .search_form_map(&input(&[("testId", "B")]), &BTreeMap::new(), "", "", false)
        .unwrap();
    let both = [
        Condition::equals("testId", Value::string("A")),
        Condition::equals("testId", Value::string("B")),
    ];
    assert_eq!(conditions(&anded), both);
    // Java's `useCache(false)` when the find did not choose, so a paged form never reads a cached list.
    assert_eq!(anded.find.use_cache, Some(false));
    // A find that asked for the cache is not paged, so the cached list answers it.
    let cached = find()
        .use_cache(true)
        .search_form_map(&input(&[("pageIndex", "1")]), &BTreeMap::new(), "", "", true)
        .unwrap();
    assert_eq!((cached.find.offset, cached.find.limit), (None, None));
    assert_eq!(cached.find.use_cache, Some(true));
    // Only `true` removes paging, as Java.
    let paged = find()
        .search_form_map(&input(&[("pageNoLimit", "Y")]), &BTreeMap::new(), "", "", true)
        .unwrap();
    assert_eq!((paged.find.offset, paged.find.limit), (Some(0), Some(20)));
}

/// SEC-DAT-09: a request's `pageSize` is held to `rest-max-page-size` (1000 by default), as the REST APIs hold theirs;
/// a limit the caller's code set stays its own.
#[test]
fn a_requests_page_size_is_held_to_the_rest_max_page_size() {
    let page = search(&[("pageIndex", "1"), ("pageSize", "100000")]);
    assert_eq!(
        (page.find.offset_value(), page.find.limit_value()),
        (Some(1000), Some(1000))
    );
    let own = find()
        .limit(5000)
        .search_form_map(&BTreeMap::new(), &BTreeMap::new(), "", "", true)
        .unwrap();
    assert_eq!(own.find.limit, Some(5000));
}

#[test]
fn a_negative_page_gives_no_negative_offset() {
    let page = search(&[("pageIndex", "-3"), ("pageSize", "10")]);
    assert_eq!((page.find.offset_value(), page.find.limit_value()), (Some(0), Some(10)));
    let page = search(&[("pageIndex", "2"), ("pageSize", "-10")]);
    assert_eq!((page.find.offset_value(), page.find.limit_value()), (Some(0), Some(0)));
    let page = search(&[("pageIndex", "2"), ("pageSize", "10")]);
    assert_eq!(
        (page.find.offset_value(), page.find.limit_value()),
        (Some(20), Some(10))
    );
}

#[test]
fn text_becomes_the_field_type_and_a_date_widens_to_the_whole_day() {
    let typed = search(&[("testNumberInteger", "7")]);
    assert_eq!(
        conditions(&typed),
        [Condition::equals("testNumberInteger", Value::I64(7))]
    );
    let range = search(&[("testDateTime_from", "2026-10-01"), ("testDateTime_thru", "2026-10-02")]);
    let found = conditions(&range);
    assert_eq!(found.len(), 2);
    let Condition::GreaterEqual(_, Value::Timestamp(from)) = &found[0] else {
        panic!("from bound {found:?}");
    };
    let Condition::LessEqual(_, Value::Timestamp(thru)) = &found[1] else {
        panic!("thru bound {found:?}");
    };
    // From the start of 10-01 to the last millisecond of 10-02, both whole days.
    assert_eq!(thru.as_millisecond() - from.as_millisecond(), 2 * 86_400_000 - 1);
}

#[test]
fn text_that_does_not_convert_is_left_out_with_a_message_naming_the_field() {
    // The database would refuse it and fail the whole find, so the condition is left out and the good ones stay.
    let stamp = search(&[("testDateTime_from", "zz"), ("testDateTime_thru", "2026-10-02")]);
    assert!(matches!(
        conditions(&stamp).as_slice(),
        [Condition::LessEqual(_, Value::Timestamp(_))]
    ));
    assert!(conditions(&search(&[("testDateTime", "zz")])).is_empty());
    let number = search(&[("testNumberInteger", "seven"), ("testMedium", "alp")]);
    assert_eq!(
        conditions(&number),
        [Condition::equals("testMedium", Value::string("alp"))]
    );
    // The message, which the framework's hook adds as a validation error of the field.
    let field = |name: &str, java_type: &str| super::SearchField {
        name: name.to_string(),
        on: name.to_string(),
        java_type: java_type.to_string(),
        aggregate: false,
        label: None,
    };
    let mut weight = field("customFields.weight:number-decimal", "java.math.BigDecimal");
    assert_eq!(
        super::convert("heavy", &weight),
        Err("Weight: 'heavy' is not a valid number".to_string())
    );
    weight.label = Some("How heavy?".to_string());
    assert_eq!(
        super::convert("heavy", &weight),
        Err("How heavy?: 'heavy' is not a valid number".to_string()),
        "a custom field by its label"
    );
    assert_eq!(
        super::bound(
            Some(&Value::string("zz")),
            &field("sentDate", "java.sql.Timestamp"),
            " 00:00:00.000"
        ),
        Err("Sent Date: 'zz' is not a valid date and time".to_string())
    );
    assert_eq!(
        super::convert("seven", &field("testNumberInteger", "java.lang.Long")),
        Err("Test Number Integer: 'seven' is not a valid number".to_string())
    );
}

/// A find form's number is read as its user writes it, as an edit form's is.
#[test]
fn a_number_to_find_may_have_the_users_separators() {
    let found = search(&[("testNumberInteger", "60,000"), ("testNumberDecimal_from", "1,234.5")]);
    let found = conditions(&found);
    assert!(
        found.contains(&Condition::equals("testNumberInteger", Value::I64(60_000))),
        "{found:?}"
    );
    let from = Value::Decimal("1234.5".parse().unwrap());
    assert!(
        found
            .iter()
            .any(|condition| matches!(condition, Condition::GreaterEqual(_, value) if *value == from)),
        "{found:?}"
    );
}

#[test]
fn a_period_makes_a_half_open_range() {
    let found = conditions(&search(&[
        ("testDateTime_period", "month"),
        ("testDateTime_poffset", "0"),
        ("testDateTime_pdate", "2026-10-14"),
    ]));
    assert!(matches!(&found[0], Condition::GreaterEqual(..)), "{found:?}");
    assert!(matches!(&found[1], Condition::Less(..)), "{found:?}");
}

#[test]
fn defaults_apply_only_without_input_and_order_and_paging_are_read() {
    let defaults = input(&[("testMedium", "alpha")]);
    let none = find()
        .search_form_map(&BTreeMap::new(), &defaults, "", "-testId", false)
        .unwrap();
    assert_eq!(
        conditions(&none),
        [Condition::equals("testMedium", Value::string("alpha"))]
    );
    assert_eq!(none.context.get("testMedium").and_then(Value::as_str), Some("alpha"));
    assert_eq!(
        none.context.get("orderByField").and_then(Value::as_str),
        Some("-testId")
    );
    assert!(!none.find.has_search_parameters, "defaults are not search parameters");
    let given = find()
        .search_form_map(&input(&[("testId", "A")]), &defaults, "", "", false)
        .unwrap();
    assert_eq!(conditions(&given), [Condition::equals("testId", Value::string("A"))]);

    let paged = find()
        .search_form_map(
            &input(&[("pageIndex", "2"), ("pageSize", "10")]),
            &BTreeMap::new(),
            "",
            "",
            false,
        )
        .unwrap();
    assert_eq!((paged.find.offset, paged.find.limit), (Some(20), Some(10)));
    let always = find()
        .search_form_map(&BTreeMap::new(), &BTreeMap::new(), "", "", true)
        .unwrap();
    assert_eq!((always.find.offset, always.find.limit), (Some(0), Some(20)));
    let unlimited = find()
        .search_form_map(&input(&[("pageNoLimit", "true")]), &BTreeMap::new(), "", "", true)
        .unwrap();
    assert_eq!(
        (unlimited.find.offset, unlimited.find.limit),
        (None, Some(100_000)),
        "an export reads screen-max-rows at most (SEC-DAT-09)"
    );
    let skipped = find()
        .search_form_map(&input(&[("testId", "A")]), &BTreeMap::new(), "testId", "", false)
        .unwrap();
    assert!(conditions(&skipped).is_empty());
}

/// A request's input takes no condition or order on a password field: the row count of `currentPassword_op=begins`
/// read the stored hash a prefix at a time (plans/archive/Security-Review-Medium.md SEC-DAT-01). An encrypted field takes no
/// order, no pattern, and on a generic find (its entity named by the request) no condition at all, where an `equals`
/// confirmed a guessed secret; a screen's own find keeps an `equals` only of a field found by value (its blind index,
/// plans/archive/Sealed-Secrets.md §3.2), and none of another encrypted field. A skip-fields field takes no order either
/// (SEC-AI-08). The caller's defaults still may name any field.
#[test]
fn request_input_takes_no_condition_or_order_on_a_secret_or_encrypted_field() {
    let facade = crate::testing::open();
    let account = facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .search_form_map(
            &input(&[
                ("currentPassword", "$argon2"),
                ("currentPassword_op", "begins"),
                ("username", "u1"),
                ("orderByField", "-currentPassword,username"),
            ]),
            &BTreeMap::new(),
            "",
            "",
            false,
        )
        .unwrap();
    assert_eq!(
        conditions(&account),
        [Condition::equals("username", Value::string("u1"))]
    );
    assert_eq!(
        account.context.get("orderByField").and_then(Value::as_str),
        Some("username")
    );

    let sync = || facade.find("moqui.entity.sync.EntitySync").unwrap();
    let guess = input(&[("targetPassword", "guess"), ("orderByField", "targetPassword")]);
    let generic = sync()
        .generic_input(true)
        .search_form_map(&guess, &BTreeMap::new(), "", "", false)
        .unwrap();
    assert!(conditions(&generic).is_empty());
    let screen = sync().search_form_map(&guess, &BTreeMap::new(), "", "", false).unwrap();
    assert!(
        conditions(&screen).is_empty(),
        "an encrypted field with no blind index takes no condition from a search, a screen's own find's too \
         (plans/archive/Sealed-Secrets.md §3.2)"
    );
    assert!(
        !screen.context.contains_key("orderByField"),
        "no order by an encrypted field"
    );
    let pattern = sync()
        .search_form_map(
            &input(&[("targetPassword", "gu"), ("targetPassword_op", "begins")]),
            &BTreeMap::new(),
            "",
            "",
            false,
        )
        .unwrap();
    assert!(conditions(&pattern).is_empty(), "no pattern on an encrypted field");
    let skipped = sync()
        .search_form_map(
            &input(&[("description", "x"), ("orderByField", "description")]),
            &BTreeMap::new(),
            "description",
            "",
            false,
        )
        .unwrap();
    assert!(conditions(&skipped).is_empty() && !skipped.context.contains_key("orderByField"));
    let by_code = sync()
        .search_form_map(&BTreeMap::new(), &input(&[("targetPassword", "known")]), "", "", false)
        .unwrap();
    assert_eq!(conditions(&by_code).len(), 1);
}

/// A json field is searched by the keys the parameters name, each with the suffixes of any field. A whole json field, and
/// a name whose key is not one, makes no condition.
#[test]
fn keys_of_a_json_field_are_searched_by_name() {
    let facade = crate::testing::open();
    let keys = [
        ("severity", "CftText"),
        ("weight", "CftDecimal"),
        ("tags", "CftChoices"),
    ];
    crate::testing::json_fields::define(&facade, "moqui.test.TestCustom", &keys);
    let search = |pairs: &[(&str, &str)], skip: &str| {
        let find = facade.find("moqui.test.TestCustom").unwrap();
        find.search_form_map(&input(pairs), &BTreeMap::new(), skip, "", false)
            .unwrap()
    };
    assert_eq!(
        conditions(&search(
            &[
                ("customFields.severity", "high"),
                ("customFields.weight:number-decimal_from", "2.5"),
                ("customFields.a' OR '1'='1", "x"),
                ("customFields", "x"),
                ("testMedium.severity", "x"),
            ],
            ""
        )),
        [
            Condition::equals("customFields.severity", Value::string("high")),
            Condition::greater_equal(
                "customFields.weight:number-decimal",
                moqui_lib::object::basic_convert(&Value::string("2.5"), "BigDecimal").value
            ),
        ]
    );
    // a key the user may not see, here one no definition names, is as an unknown name: no condition, no order, and a bulk
    // change by the input is refused; the field as a whole takes no order, which would tell that of such a key
    let unseen = search(
        &[
            ("testMedium", "x"),
            ("customFields.other", "y"),
            (
                "orderByField",
                "customFields.other,-customFields,^extraMap,-customFields.weight:number-decimal",
            ),
        ],
        "",
    );
    assert_eq!(
        conditions(&unseen),
        [Condition::equals("testMedium", Value::string("x"))]
    );
    assert_eq!(
        unseen.context.get("orderByField").and_then(Value::as_str),
        Some("-customFields.weight:number-decimal")
    );
    let refused = unseen.find.delete_all().unwrap_err();
    assert!(refused.message().contains("customFields.other"), "{refused}");
    // a name with no type is compared and sorted by the type of its definition: 10 is after 9.5
    let typed = search(
        &[
            ("customFields.weight_from", "9.5"),
            ("orderByField", "-customFields.weight,^customFields.severity"),
        ],
        "",
    );
    assert_eq!(
        conditions(&typed),
        [Condition::greater_equal(
            "customFields.weight:number-decimal",
            moqui_lib::object::basic_convert(&Value::string("9.5"), "BigDecimal").value
        )]
    );
    assert_eq!(
        typed.context.get("orderByField").and_then(Value::as_str),
        Some("-customFields.weight:number-decimal,^customFields.severity")
    );
    let many = [("customFields.tags", "a,b"), ("customFields.tags_op", "in")];
    assert_eq!(
        conditions(&search(&many, "")),
        [Condition::is_in(
            "customFields.tags",
            vec![Value::string("a"), Value::string("b")]
        )]
    );
    assert!(
        conditions(&search(&many, "customFields.tags")).is_empty(),
        "skipped by its name"
    );
    assert!(
        conditions(&search(&many, "customFields")).is_empty(),
        "skipped with its field"
    );
}

#[test]
fn a_find_by_a_list_takes_as_many_values_as_its_limit() {
    let listed = |count: usize| {
        let ids: Vec<String> = (0..count).map(|at| at.to_string()).collect();
        conditions(&search(&[("testId", &ids.join(",")), ("testId_op", "in")]))
    };
    let Some(Condition::In(_, values)) = listed(super::MAX_IN_VALUES).pop() else {
        panic!("no condition");
    };
    assert_eq!(values.len(), super::MAX_IN_VALUES);
    // more is told as an error of the field, as a value that is not valid is, and is no condition
    assert!(listed(super::MAX_IN_VALUES + 1).is_empty());
}
