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

use moqui_lib::object::Value;

use super::super::session;
use super::*;
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;

fn open_ctx() -> (crate::context::ExecutionContext, EntityFacade) {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value.create(facade).unwrap();
}

fn group_preference(facade: &EntityFacade, group: &str, key: &str, value: &str, priority: i64) {
    row(
        facade,
        GROUP_PREFERENCE,
        &[
            ("userGroupId", Value::string(group)),
            ("preferenceKey", Value::string(key)),
            ("preferenceValue", Value::string(value)),
            ("groupPriority", Value::I64(priority)),
        ],
    );
}

fn seed(facade: &EntityFacade) {
    row(
        facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ada")), ("username", Value::string("ada"))],
    );
    row(
        facade,
        GROUP_MEMBER,
        &[
            ("userGroupId", Value::string("EDITORS")),
            ("userId", Value::string("ada")),
            ("fromDate", crate::user::stamp_value(1)),
        ],
    );
    row(
        facade,
        GROUP_MEMBER,
        &[
            ("userGroupId", Value::string("FORMER")),
            ("userId", Value::string("ada")),
            ("fromDate", crate::user::stamp_value(1)),
            ("thruDate", crate::user::stamp_value(2)),
        ],
    );
    group_preference(facade, ALL_USERS, "theme.dark", "false", 9);
    group_preference(facade, ALL_USERS, "page.size", "20", 9);
    group_preference(facade, "EDITORS", "page.size", "50", 1);
    group_preference(facade, "FORMER", "page.size", "99", 0);
}

/// A membership starts at its first instant and is already closed at its end.
#[test]
fn a_member_is_active_from_the_start_until_the_end() {
    let facade = crate::testing::open();
    let now = crate::user::stamp_value(5);
    let member = |from: i64, thru: Option<i64>| {
        let mut value = facade.make_value(GROUP_MEMBER).unwrap();
        value.set("fromDate", crate::user::stamp_value(from));
        if let Some(thru) = thru {
            value.set("thruDate", crate::user::stamp_value(thru));
        }
        value
    };
    assert!(membership_open(&member(5, None), &now));
    assert!(!membership_open(&member(1, Some(5)), &now));
    assert!(!membership_open(&member(1, Some(4)), &now));
    assert!(!membership_open(&member(6, None), &now));
}

#[test]
fn set_and_get_preference_with_group_and_default_fallback() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    seed(&facade);
    // Nobody logged in: the ALL_USERS rows are the defaults, and setting needs a user.
    assert_eq!(get_preference("page.size").unwrap().as_deref(), Some("20"));
    assert!(set_preference("page.size", Some("10")).is_err());

    crate::user::internal_login_user("ada").unwrap();
    assert_eq!(
        user_group_ids(Some("ada")).unwrap().into_iter().collect::<Vec<_>>(),
        ["ALL_USERS", "EDITORS"]
    );
    // The lower groupPriority wins, and the ended membership does not count.
    assert_eq!(get_preference("page.size").unwrap().as_deref(), Some("50"));
    assert_eq!(get_preference("theme.dark").unwrap().as_deref(), Some("false"));
    assert_eq!(get_preference("missing").unwrap(), None);

    set_preference("page.size", Some("10")).unwrap();
    assert_eq!(get_preference("page.size").unwrap().as_deref(), Some("10"));
    set_preference("page.size", Some("12")).unwrap();
    assert_eq!(get_preference("page.size").unwrap().as_deref(), Some("12"));
    let all = get_preferences().unwrap();
    assert_eq!(all.get("page.size").map(String::as_str), Some("12"));
    assert_eq!(all.get("theme.dark").map(String::as_str), Some("false"));

    // A process property overrides the database, also under the key with `_` for `.`.
    moqui_lib::env::set_property("theme_dark", "true");
    assert_eq!(get_preference("theme.dark").unwrap().as_deref(), Some("true"));
    moqui_lib::env::clear_property("theme_dark");
    session::reset_session();
}

/// A secret of the process or of `.env` is no preference, by any of its names; another property still overrides as in Java.
/// A preference that the conf names as the user's own (`own-preference`) is set by nobody and nothing else: no agent for
/// them, no narrow credential, nobody signed in as them. What others may set all the same is in the conf too.
#[test]
fn a_preference_of_the_users_own_is_set_by_the_user_alone() {
    session::reset_session();
    let conf = r#"<moqui-conf><user-facade><authz><own-preference name="SEEN" others-may-set="none"/></authz></user-facade>
        </moqui-conf>"#;
    let ctx = ExecutionContextFactory::test_context_with_conf(conf);
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    seed(&facade);
    let _entered = ctx.enter();
    session::set_user("ada", "ada");
    let sets = || {
        let set = |key: &str, value| set_preference(key, value).is_ok();
        [
            set("SEEN", Some("all")),
            set("SEEN", None),
            set("SEEN", Some("none")),
            set("theme.dark", Some("true")),
        ]
    };
    let others = [false, false, true, true];
    assert_eq!(sets(), [true; 4]);
    set_preference("SEEN", Some("all")).unwrap();
    ctx.set_agent_origin(Some(crate::context::AgentOrigin {
        agent_id: "helper".to_string(),
        run_id: None,
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    }));
    assert!(set_preference("SEEN", Some("")).is_err());
    assert_eq!(get_preference("SEEN").unwrap().as_deref(), Some("all"));
    assert_eq!(sets(), others, "an agent");
    ctx.set_agent_origin(None);
    // nor by another user, who may write the row: the rule of the entity asks for whoever writes it
    let gives =
        |user: &str| [Some("all"), None, Some("none")].map(|value| assert_own_preference(user, "SEEN", value).is_ok());
    assert_eq!((gives("ada"), gives("bob")), ([true; 3], [false, false, true]));
    assert!(assert_own_preference("bob", "theme.dark", Some("true")).is_ok());
    session::set_narrow_scope(Some("rest"));
    assert_eq!(sets(), others, "an access token");
    assert_eq!(gives("ada"), [false, false, true]);
}

#[test]
fn a_secret_of_the_environment_is_no_preference() {
    let (ctx, _facade) = open_ctx();
    let _guard = ctx.enter();
    let secret = "moqui_conf__llm_facade__endpoint__ACME__api_key";
    moqui_lib::env::set_property(secret, "sk-not-for-scripts");
    moqui_lib::env::set_property("acme_api_token", "tok-not-for-scripts");
    moqui_lib::env::set_property("acme.export.dir", "/srv/out");
    let read = |key: &str| get_preference_for(key, None).unwrap();
    assert_eq!(read(secret), None);
    assert_eq!(read("acme_api_token"), None);
    assert_eq!(read("acme.api.token"), None, "by the dotted name too");
    assert_eq!(read("acme.export.dir").as_deref(), Some("/srv/out"));
    for key in [secret, "acme_api_token", "acme.export.dir"] {
        moqui_lib::env::clear_property(key);
    }
}

#[test]
fn scripts_reach_preferences_groups_permissions_and_session_attributes() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    seed(&facade);
    row(
        &facade,
        GROUP_PERMISSION,
        &[
            ("userGroupId", Value::string("EDITORS")),
            ("userPermissionId", Value::string("EDIT_PAGES")),
            ("fromDate", crate::user::stamp_value(1)),
        ],
    );
    crate::user::internal_login_user("ada").unwrap();
    crate::script::clear_context_stack();
    crate::script::run_actions(
        r#"<actions><script><![CDATA[
                ec.user.setPreference("desk.print.enabled", "true")
                ec.user.setPreference("desk.printer", "Front Desk")
                const prefs = ec.user.getPreferences("desk\\..*")
                prefKeys = Object.keys(prefs).sort().join(",")
                printer = ec.user.getPreference("desk.printer")
                pageSize = ec.user.getPreference("page.size")
                canEdit = ec.user.hasPermission("EDIT_PAGES")
                canDelete = ec.user.hasPermission("DELETE_PAGES")
                inEditors = ec.user.isInGroup("EDITORS")
                groups = ec.user.getUserGroupIdSet().join(",")
                ec.web.sessionAttributes.moquiKept = "kept"
                ec.web.sessionAttributes.put("moquiGone", "gone")
                removed = ec.web.sessionAttributes.remove("moquiGone")
            ]]></script></actions>"#,
    )
    .unwrap();
    let text = |name: &str| crate::script::context_value(name).map(|value| to_plain_string(&value));
    assert_eq!(text("prefKeys").as_deref(), Some("desk.print.enabled,desk.printer"));
    assert_eq!(text("printer").as_deref(), Some("Front Desk"));
    assert_eq!(text("pageSize").as_deref(), Some("50"));
    assert_eq!(crate::script::context_value("canEdit"), Some(Value::Bool(true)));
    assert_eq!(crate::script::context_value("canDelete"), Some(Value::Bool(false)));
    assert_eq!(crate::script::context_value("inEditors"), Some(Value::Bool(true)));
    assert_eq!(text("groups").as_deref(), Some("ALL_USERS,EDITORS"));
    // `ec.web.sessionAttributes` writes through, with the Java map's put and remove.
    assert_eq!(text("removed").as_deref(), Some("gone"));
    assert_eq!(session::session_attribute("moquiKept").as_deref(), Some("kept"));
    assert_eq!(session::session_attribute("moquiGone"), None);
    session::reset_session();
}

/// The inserted user is in `ALL_USERS` and `ADMIN` after those memberships, and `is_in_group` says so.
#[test]
fn the_inserted_user_is_in_all_users_and_admin() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ada")), ("username", Value::string("ada"))],
    );
    for group in ["ALL_USERS", "ADMIN"] {
        row(
            &facade,
            GROUP_MEMBER,
            &[
                ("userGroupId", Value::string(group)),
                ("userId", Value::string("ada")),
                ("fromDate", crate::user::stamp_value(1)),
            ],
        );
    }
    crate::user::internal_login_user("ada").unwrap();
    let groups = user_group_ids(Some("ada")).unwrap();
    assert!(groups.contains("ALL_USERS"));
    assert!(groups.contains("ADMIN"));
    assert!(is_in_group("ALL_USERS").unwrap());
    assert!(is_in_group("ADMIN").unwrap());
    session::reset_session();
}

/// `hasPermission` and `isInGroup` read a grant's and a membership's dates at the effective time (`ec.user.nowTimestamp`),
/// as Java's do, and at the clock without one (found while fixing SEC-BOS-97). The group set authorization reads stays
/// on the clock, as Java's `getUserGroupIdSet`.
#[test]
fn has_permission_and_is_in_group_read_the_dates_at_the_effective_time() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let stamp = crate::user::stamp_value;
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ada")), ("username", Value::string("ada"))],
    );
    // a membership of 1000 to 3000 seconds after the epoch, its group granting a permission from 1000 to 2000
    let member = [
        ("userGroupId", Value::string("DATED")),
        ("userId", Value::string("ada")),
    ];
    let membership = [("fromDate", stamp(1_000_000)), ("thruDate", stamp(3_000_000))];
    row(&facade, GROUP_MEMBER, &[&member[..], &membership[..]].concat());
    let grant = [
        ("userGroupId", Value::string("DATED")),
        ("userPermissionId", Value::string("DATED_PERM")),
    ];
    let window = [("fromDate", stamp(1_000_000)), ("thruDate", stamp(2_000_000))];
    row(&facade, GROUP_PERMISSION, &[&grant[..], &window[..]].concat());
    crate::user::internal_login_user("ada").unwrap();
    assert!(!has_permission("DATED_PERM").unwrap(), "the clock is after the grant");
    assert!(!is_in_group("DATED").unwrap(), "the clock is after the membership");
    ctx.set_effective_time(Some(1_500_000));
    assert!(
        has_permission("DATED_PERM").unwrap(),
        "in the grant at the effective time"
    );
    assert!(is_in_group("DATED").unwrap(), "in the membership at the effective time");
    assert!(
        !user_group_ids(Some("ada")).unwrap().contains("DATED"),
        "authorization reads the clock"
    );
    ctx.set_effective_time(Some(2_000_000));
    assert!(!has_permission("DATED_PERM").unwrap(), "exclusive grant end");
    ctx.set_effective_time(Some(3_000_000));
    assert!(!is_in_group("DATED").unwrap(), "exclusive membership end");
    ctx.set_effective_time(Some(2_500_000));
    assert!(
        !has_permission("DATED_PERM").unwrap(),
        "after the grant at the effective time"
    );
    assert!(is_in_group("DATED").unwrap(), "still in the membership");
    ctx.set_effective_time(Some(500_000));
    assert!(
        !has_permission("DATED_PERM").unwrap(),
        "before the grant at the effective time"
    );
    assert!(
        !is_in_group("DATED").unwrap(),
        "before the membership at the effective time"
    );
    ctx.set_effective_time(None);
    session::reset_session();
}

/// `EXTERNAL_USER`, mr-moqui's own gate with no Java counterpart, is read on the clock: a user made external is external,
/// and never holds an agent permission, while code has set an earlier effective time.
#[test]
fn an_external_user_is_external_on_the_clock_whatever_the_effective_time() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let stamp = crate::user::stamp_value;
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", Value::string("ada")), ("username", Value::string("ada"))],
    );
    // a member since the epoch of a group that grants AgentUse since then, and EXTERNAL_USER from 1000 seconds after it
    row(
        &facade,
        GROUP_MEMBER,
        &[
            ("userGroupId", Value::string("OUTSIDE")),
            ("userId", Value::string("ada")),
            ("fromDate", stamp(0)),
        ],
    );
    for (permission, from) in [("AgentUse", 0), (EXTERNAL_USER, 1_000_000)] {
        row(
            &facade,
            GROUP_PERMISSION,
            &[
                ("userGroupId", Value::string("OUTSIDE")),
                ("userPermissionId", Value::string(permission)),
                ("fromDate", stamp(from)),
            ],
        );
    }
    crate::user::internal_login_user("ada").unwrap();
    assert!(is_external_user("ada"));
    assert!(!user_has_permission("ada", "AgentUse").unwrap());
    ctx.set_effective_time(Some(500_000));
    assert!(
        is_external_user("ada"),
        "external on the clock before the effective time"
    );
    assert!(
        !user_has_permission("ada", "AgentUse").unwrap(),
        "an external user holds no agent permission at any effective time"
    );
    ctx.set_effective_time(None);
    session::reset_session();
}

/// An account is one from outside with no group in date besides `ALL_USERS`, or with the external permission; any other
/// group makes it an insider's. No user is no account, and rows that cannot be read count as outside.
#[test]
fn an_account_in_no_group_or_with_the_external_permission_is_one_from_outside() {
    session::reset_session();
    {
        // no entity facade: nothing can be read
        let ctx = ExecutionContextFactory::test_context();
        let _guard = ctx.enter();
        assert!(is_outside_account("ada"));
        assert!(
            outside_account("ada").is_err(),
            "a check of something open tells it from an answer"
        );
        assert!(!is_outside_account(""));
    }
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    seed(&facade);
    let member = |user: &str, group: &str, thru: Option<i64>| {
        let mut fields = vec![
            ("userGroupId", Value::string(group)),
            ("userId", Value::string(user)),
            ("fromDate", crate::user::stamp_value(1)),
        ];
        fields.extend(thru.map(|thru| ("thruDate", crate::user::stamp_value(thru))));
        row(&facade, GROUP_MEMBER, &fields);
    };
    member("listed", ALL_USERS, None);
    member("former", "EDITORS", Some(2));
    member("admin", "ADMIN", None);
    member("client", "EDITORS", None);
    member("client", "CLIENTS", None);
    row(
        &facade,
        GROUP_PERMISSION,
        &[
            ("userGroupId", Value::string("CLIENTS")),
            ("userPermissionId", Value::string(EXTERNAL_USER)),
            ("fromDate", crate::user::stamp_value(1)),
        ],
    );
    for user in ["nobody", "listed", "former", "client"] {
        assert!(is_outside_account(user), "{user}");
        assert!(outside_account(user).unwrap(), "{user}");
    }
    for user in ["ada", "admin", ""] {
        assert!(!is_outside_account(user), "{user:?}");
    }

    let asked = || crate::script::eval_value("ec.user.isOutsideAccount()").unwrap();
    assert!(!current_user_outside(), "system work has no user");
    assert_eq!(asked(), Value::Bool(false));
    crate::user::internal_login_user("ada").unwrap();
    assert!(!current_user_outside());
    row(
        &facade,
        "moqui.security.UserAccount",
        &[
            ("userId", Value::string("nobody")),
            ("username", Value::string("nobody")),
        ],
    );
    crate::user::internal_login_user("nobody").unwrap();
    assert!(current_user_outside());
    assert_eq!(asked(), Value::Bool(true));
    for (given, outside) in [("'ada'", false), ("'client'", true), ("null", false)] {
        let of_given = crate::script::eval_value(&format!("ec.user.isOutsideAccount({given})")).unwrap();
        assert_eq!(of_given, Value::Bool(outside), "{given}");
    }
    session::reset_session();
}

/// The cached reads follow the user's own changes at once, and the own preference is never a group's.
#[test]
fn a_cached_preference_follows_a_write_and_the_own_one_is_not_the_groups() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    seed(&facade);
    group_preference(&facade, ALL_USERS, "seen.level", "error", 1);
    crate::user::internal_login_user("ada").unwrap();
    let read = || {
        (
            get_preference_cached("seen.level").unwrap(),
            get_own_preference("seen.level").unwrap(),
        )
    };
    assert_eq!(read(), (Some("error".into()), None));
    set_preference("seen.level", Some("off")).unwrap();
    assert_eq!(read(), (Some("off".into()), Some("off".into())));
    set_preference("seen.level", Some("crash")).unwrap();
    assert_eq!(read(), (Some("crash".into()), Some("crash".into())));
}
