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

//! The cases of the grading table (docs/tools/Dev-AIDE.md, "The surface lock").

use super::{grade, overall, Change, Grade};

/// The grade of the one fact that changed from `old` to `new` in `file`.
fn one(file: &str, old: &str, new: &str) -> (Change, Grade) {
    let graded = grade(file, old, new);
    assert_eq!(graded.len(), 1, "{graded:?}");
    (graded[0].change, graded[0].grade)
}

const ENTITY: &str = "entity a.Order view=N\nentity a.Order field orderId type=id pk=Y not-null=N\n";
const SERVICE: &str = "service a.OrderServices.create#Order authenticate=true\n\
                       service a.OrderServices.create#Order in storeId type=String required=N\n\
                       service a.OrderServices.create#Order out orderId type=String\n";
const SCREEN: &str = "screen component://a/screen/Order.xml authentication=Required\n\
                      screen component://a/screen/Order.xml transition approve method=post service=a.S.approve#Order\n";

#[test]
fn nothing_changed_is_the_same() {
    assert!(grade("entities.txt", ENTITY, ENTITY).is_empty());
    assert_eq!(overall(&grade("entities.txt", ENTITY, ENTITY)), Grade::Same);
}

#[test]
fn additions_that_break_no_caller_are_minor() {
    let entity = |extra: &str| one("entities.txt", ENTITY, &format!("{ENTITY}{extra}\n"));
    assert_eq!(
        entity("entity a.Order field note type=text-long pk=N not-null=N"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(entity("entity a.Item view=N"), (Change::Added, Grade::Minor));
    assert_eq!(
        entity("entity a.Order relationship one a.Store keys=storeId"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        entity("entity a.Order index ORDER_STORE unique=N fields=storeId"),
        (Change::Added, Grade::Minor)
    );
    let service = |extra: &str| one("services.txt", SERVICE, &format!("{SERVICE}{extra}\n"));
    assert_eq!(
        service("service a.OrderServices.cancel#Order authenticate=true"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        service("service a.OrderServices.create#Order in note type=String required=N"),
        (Change::Added, Grade::Minor)
    );
    // a required in parameter with a default breaks no caller
    assert_eq!(
        service("service a.OrderServices.create#Order in kind type=String required=Y default=sale"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        service("service a.OrderServices.create#Order out total type=BigDecimal"),
        (Change::Added, Grade::Minor)
    );
    let screen = |extra: &str| one("screens.txt", SCREEN, &format!("{SCREEN}{extra}\n"));
    assert_eq!(
        screen("screen component://a/screen/Order.xml transition cancel method=post"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        screen("screen component://a/screen/Order.xml form OrderHeader list=N"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        screen("screen component://a/screen/Order.xml form OrderHeader field placedDate widget=date-time"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        one("rest.txt", "", "rest /a/orders get service=a.S.find#Order\n"),
        (Change::Added, Grade::Minor)
    );
    assert_eq!(
        one("seed.txt", "", "seed moqui.basic.Enumeration OrdNew description=New\n"),
        (Change::Added, Grade::Minor)
    );
}

#[test]
fn changes_that_break_callers_are_significant() {
    // a field's type or default changed; a new pk or not-null field
    let typed = ENTITY.replace("type=id pk", "type=id-long pk");
    assert_eq!(
        one("entities.txt", ENTITY, &typed),
        (Change::Changed, Grade::Significant)
    );
    let defaulted = ENTITY.replace("not-null=N", "not-null=N default=x");
    assert_eq!(
        one("entities.txt", ENTITY, &defaulted),
        (Change::Changed, Grade::Significant)
    );
    let not_null = ENTITY.replace("not-null=N", "not-null=Y");
    assert_eq!(
        one("entities.txt", ENTITY, &not_null),
        (Change::Changed, Grade::Significant)
    );
    let pk = format!("{ENTITY}entity a.Order field lineId type=id pk=Y not-null=N\n");
    assert_eq!(one("entities.txt", ENTITY, &pk), (Change::Added, Grade::Significant));
    let strict = format!("{ENTITY}entity a.Order field note type=text-long pk=N not-null=Y\n");
    assert_eq!(
        one("entities.txt", ENTITY, &strict),
        (Change::Added, Grade::Significant)
    );
    // a new required in parameter; optional made required; an out parameter removed; a parameter's type changed
    let required = format!("{SERVICE}service a.OrderServices.create#Order in kind type=String required=Y\n");
    assert_eq!(
        one("services.txt", SERVICE, &required),
        (Change::Added, Grade::Significant)
    );
    let now_required = SERVICE.replace("required=N", "required=Y");
    assert_eq!(
        one("services.txt", SERVICE, &now_required),
        (Change::Changed, Grade::Significant)
    );
    let no_out = SERVICE.replace("service a.OrderServices.create#Order out orderId type=String\n", "");
    assert_eq!(
        one("services.txt", SERVICE, &no_out),
        (Change::Removed, Grade::Significant)
    );
    let retyped = SERVICE.replace("in storeId type=String", "in storeId type=Long");
    assert_eq!(
        one("services.txt", SERVICE, &retyped),
        (Change::Changed, Grade::Significant)
    );
    // a transition's service or method, a screen's authentication
    let service = SCREEN.replace("service=a.S.approve#Order", "service=a.S.accept#Order");
    assert_eq!(
        one("screens.txt", SCREEN, &service),
        (Change::Changed, Grade::Significant)
    );
    let method = SCREEN.replace("method=post", "method=get");
    assert_eq!(
        one("screens.txt", SCREEN, &method),
        (Change::Changed, Grade::Significant)
    );
    let open = SCREEN.replace("authentication=Required", "authentication=AnonymousView");
    assert_eq!(one("screens.txt", SCREEN, &open), (Change::Changed, Grade::Significant));
    // any change of authz, even an addition
    let authz = "authz group EXAMPLE artifact component://a/screen/Order.xml type=AT_XML_SCREEN\n";
    assert_eq!(one("authz.txt", "", authz), (Change::Added, Grade::Significant));
    // a status flow transition removed, an enum's id changed
    let flow = "seed moqui.basic.StatusFlowTransition OrdFlow,OrdNew,OrdDone transitionName=Done\n";
    assert_eq!(one("seed.txt", flow, ""), (Change::Removed, Grade::Significant));
    let enums = grade(
        "seed.txt",
        "seed moqui.basic.Enumeration OrdNew description=New\n",
        "seed moqui.basic.Enumeration OrdCreated description=New\n",
    );
    assert_eq!(overall(&enums), Grade::Significant);
}

#[test]
fn a_rename_is_a_removal_and_an_addition() {
    let renamed = ENTITY.replace("field orderId", "field orderNum");
    let graded = grade("entities.txt", ENTITY, &renamed);
    let changes: Vec<(Change, Grade)> = graded.iter().map(|fact| (fact.change, fact.grade)).collect();
    assert_eq!(
        changes,
        vec![
            (Change::Removed, Grade::Significant),
            (Change::Added, Grade::Significant)
        ]
    );
    let renamed = SERVICE.replace("create#Order out", "make#Order out");
    assert_eq!(overall(&grade("services.txt", SERVICE, &renamed)), Grade::Significant);
}

#[test]
fn relaxing_a_parameter_or_a_field_is_minor() {
    let optional = SERVICE.replace("required=N", "required=Y");
    assert_eq!(one("services.txt", &optional, SERVICE), (Change::Changed, Grade::Minor));
    let nullable = ENTITY.replace("not-null=N", "not-null=Y");
    assert_eq!(one("entities.txt", &nullable, ENTITY), (Change::Changed, Grade::Minor));
}
