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

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use moqui_lib::object::Value;

use super::super::session;
use crate::context::{Authz, ExecutionContext, ExecutionContextFactory, Tarpit};
use crate::entity::{EntityFacade, EntityValue};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[test]
fn enter_marks_the_thread_until_the_guard_drops() {
    let context = ExecutionContextFactory::test_context();
    assert!(!super::context_entered());
    assert!(!ExecutionContext::is_entered());
    let outer = context.enter();
    assert!(super::context_entered());
    assert!(ExecutionContext::is_entered());
    let inner = context.enter();
    assert!(super::context_entered());
    drop(inner);
    assert!(super::context_entered());
    drop(outer);
    assert!(!super::context_entered());
    assert!(!ExecutionContext::is_entered());
}

/// A booted factory with the real conf, so artifact authorization is on, over an in-memory database.
struct World {
    _runtime: TempDir,
    _factory: std::sync::Arc<ExecutionContextFactory>,
    context: ExecutionContext,
    facade: EntityFacade,
}

fn world() -> World {
    world_with(crate::testing::open())
}

/// [`world`] over `facade`, such as one that records its SQL.
fn world_with(facade: EntityFacade) -> World {
    let runtime = temp_dir("authz-runtime");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(runtime.path(), &framework).expect("boot")
    };
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    World {
        _runtime: runtime,
        _factory: factory,
        context,
        facade,
    }
}

/// An authz record for `artifact_name`: the group member, the authz row, and the type and action.
fn grant(world: &World, id: &str, artifact_type: &str, artifact_name: &str, authz_type: &str, inherit: &str) {
    grant_member(
        world,
        id,
        artifact_type,
        artifact_name,
        authz_type,
        &[("nameIsPattern", "N"), ("inheritAuthz", inherit)],
    );
}

/// [`grant`] with the group member's other fields, such as `filterMap` or `nameIsPattern`.
fn grant_member(
    world: &World,
    id: &str,
    artifact_type: &str,
    artifact_name: &str,
    authz_type: &str,
    member: &[(&str, &str)],
) {
    let _guard = world.context.disable_authz();
    let mut fields = vec![
        ("artifactGroupId", id),
        ("artifactName", artifact_name),
        ("artifactTypeEnumId", artifact_type),
    ];
    fields.extend_from_slice(member);
    create(&world.facade, "moqui.security.ArtifactGroupMember", &fields);
    create(
        &world.facade,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", id),
            ("userGroupId", "ALL_USERS"),
            ("artifactGroupId", id),
            ("authzTypeEnumId", authz_type),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
}

/// Allow records for `artifact_name` (`AT_ENTITY`) for each of `actions` only (`AUTHZA_CREATE`), not inherited.
fn grant_actions(world: &World, id: &str, artifact_name: &str, actions: &[&str]) {
    let _guard = world.context.disable_authz();
    create(
        &world.facade,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", id),
            ("artifactName", artifact_name),
            ("artifactTypeEnumId", "AT_ENTITY"),
            ("nameIsPattern", "N"),
            ("inheritAuthz", "N"),
        ],
    );
    for action in actions {
        let authz_id = format!("{id}_{action}");
        create(
            &world.facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", authz_id.as_str()),
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", id),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", action),
            ],
        );
    }
}

fn create(facade: &EntityFacade, name: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(name).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

const ENTITY: &str = "moqui.test.TestEntity";

#[test]
fn a_second_context_entered_on_the_thread_is_the_current_one_until_it_drops() {
    let outer = ExecutionContextFactory::test_context();
    let inner = ExecutionContextFactory::test_context();
    let _outer = outer.enter();
    outer.message().add_message("outer");
    {
        let _inner = inner.enter();
        inner.message().add_message("inner");
        let seen = ExecutionContext::with_current(|ec| ec.message().messages().to_vec()).unwrap();
        assert_eq!(seen, ["inner"], "the innermost context answers");
    }
    let seen = ExecutionContext::with_current(|ec| ec.message().messages().to_vec()).unwrap();
    assert_eq!(seen, ["outer"], "the outer context is back");
}

#[test]
fn groups_loaded_while_the_generation_moves_are_not_kept() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let loaded = super::cached(
        super::Across::Write,
        |cache| cache.groups.clone(),
        || {
            // An authorization write lands while the groups are read.
            super::note_entity_write(Some("moqui.security.ArtifactAuthz"));
            Ok(std::sync::Arc::new(std::collections::HashSet::new()))
        },
        |cache, groups| cache.groups = Some(groups),
    )
    .unwrap();
    assert!(loaded.is_empty());
    assert!(
        super::with_cache(|cache| cache.groups.is_none()),
        "groups read under the old generation are not stored as current"
    );
}

#[test]
fn an_authorization_write_moves_the_generation_again_when_it_commits() {
    let world = world();
    let _entered = world.context.enter();
    let tx = world.facade.transactions_for("moqui.security.ArtifactAuthz").unwrap();
    assert!(tx.begin(None).unwrap());
    grant(&world, "GEN_COMMIT", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    // Membership caches still invalidate on commit, unlike Java's user authorization list.
    super::with_cache(|cache| cache.groups = Some(std::sync::Arc::new(std::collections::HashSet::new())));
    let written = super::generation();
    tx.commit().unwrap();
    assert!(super::generation() > written);
    assert!(
        super::with_cache(|cache| cache.groups.is_none()),
        "the commit drops what was read before it"
    );
}

/// Another session reads the checks and its groups between a write of a grant and of a membership and their commit, so
/// both the list cache and the session keep what the database held before it; a third read's query runs before the
/// commit and its store comes after. Once the commit returns every session sees both.
#[test]
fn a_grant_and_a_membership_read_before_their_commit_are_seen_after_it() {
    use crate::entity::cache;
    use std::sync::mpsc;
    const VIEW: &str = "moqui.security.ArtifactAuthzCheckView";
    let world = world();
    let _entered = world.context.enter();
    let (wrote_tx, wrote_rx) = mpsc::channel::<()>();
    let (read_tx, read_rx) = mpsc::channel::<()>();
    let (commit_tx, commit_rx) = mpsc::channel::<()>();
    let factory = std::sync::Arc::clone(&world._factory);
    let facade = world.facade.clone();
    let reader = std::thread::spawn(move || {
        let reader_context = factory.new_context();
        let _entered = reader_context.enter();
        session::set_user("LATE_USER", "LATE_USER");
        let _authz = reader_context.disable_authz();
        let checks = |group: &str| {
            let group = group.to_string();
            super::load_group_checks(&facade, vec![&group]).unwrap().len()
        };
        let session_checks = || super::user_checks(&facade).unwrap().len();
        wrote_rx.recv().unwrap();
        assert_eq!(
            (checks("ALL_USERS"), checks("LATE_GROUP"), session_checks()),
            (0, 0, 0),
            "nothing is committed yet"
        );
        assert!(!super::current_user_groups().unwrap().contains("LATE_GROUP"));
        let lookup = cache::FindLookup {
            entity_name: VIEW.to_string(),
            use_cache: Some(true),
            condition: Some(crate::entity::Condition::equals(
                "userGroupId",
                Value::string("STRADDLE"),
            )),
            order: Vec::new(),
            limit: None,
            offset: None,
            filtered: false,
        };
        let fence = cache::store_fence(&facade, &lookup).expect("the view's finds are cached");
        let before = facade
            .find(VIEW)
            .unwrap()
            .eq("userGroupId", Value::string("STRADDLE"))
            .use_cache(false)
            .list()
            .unwrap();
        read_tx.send(()).unwrap();
        commit_rx.recv().unwrap();
        assert!(
            !cache::after_find(&facade, &lookup, &fence, &before).unwrap(),
            "rows read before the commit are not stored after it"
        );
        assert!(super::current_user_groups().unwrap().contains("LATE_GROUP"));
        assert_eq!(
            (checks("ALL_USERS"), checks("LATE_GROUP"), session_checks()),
            (1, 1, 2),
            "the commit dropped what was read before it"
        );
    });
    let tx = world.facade.transactions_for("moqui.security.ArtifactAuthz").unwrap();
    assert!(tx.begin(None).unwrap());
    grant(&world, "LATE_ALL", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    {
        let _guard = world.context.disable_authz();
        create(
            &world.facade,
            "moqui.security.UserGroupMember",
            &[
                ("userGroupMemberId", "LATE_MEMBER"),
                ("userGroupId", "LATE_GROUP"),
                ("userId", "LATE_USER"),
                ("fromDate", "2026-01-01 00:00:00"),
            ],
        );
        create(
            &world.facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "LATE_ONE"),
                ("userGroupId", "LATE_GROUP"),
                ("artifactGroupId", "LATE_ALL"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
    wrote_tx.send(()).unwrap();
    // a failed reader drops its end: its own panic is the one to see
    if read_rx.recv().is_ok() {
        tx.commit().unwrap();
        commit_tx.send(()).unwrap();
    } else {
        tx.rollback().unwrap();
    }
    if let Err(panic) = reader.join() {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn an_authorization_write_moves_the_generation_again_when_it_rolls_back() {
    let world = world();
    let _entered = world.context.enter();
    let tx = world.facade.transactions_for("moqui.security.ArtifactAuthz").unwrap();
    assert!(tx.begin(None).unwrap());
    grant(&world, "GEN_ROLLBACK", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    // The writer reloads and reads its own row, which the rollback then undoes.
    super::with_cache(|cache| cache.groups = Some(std::sync::Arc::new(std::collections::HashSet::new())));
    let written = super::generation();
    tx.rollback().unwrap();
    assert!(super::generation() > written);
    assert!(
        super::with_cache(|cache| cache.groups.is_none()),
        "the rollback drops what was read before it"
    );
}

#[test]
fn reads_and_writes_need_an_allow_record() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let row = test_row(&world.facade);
    let err = row.create(&world.facade).expect_err("create without an allow");
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );
    let err = world
        .facade
        .find(ENTITY)
        .unwrap()
        .list()
        .expect_err("read without an allow");
    assert!(err.to_string().contains("not authorized"), "{err}");
    assert!(world.facade.find(ENTITY).unwrap().count().is_err());

    grant(&world, "READ_TEST", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    session::set_user("nobody", "nobody");
    world.facade.find(ENTITY).unwrap().list().expect("read after the allow");
    row.create(&world.facade).expect("the allow is for all actions");

    let guard = world.context.disable_authz();
    let found = world
        .facade
        .find(ENTITY)
        .unwrap()
        .eq("testId", Value::string("T-DENY"))
        .list()
        .unwrap();
    drop(guard);
    assert_eq!(found.len(), 1);
}

#[test]
fn an_iterator_is_authorized_as_a_list_is() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let err = world
        .facade
        .find(ENTITY)
        .unwrap()
        .iterator()
        .err()
        .expect("iterate without an allow");
    assert!(err.to_string().contains("not authorized"), "{err}");
    world
        .facade
        .find(ENTITY)
        .unwrap()
        .disable_authz()
        .iterator()
        .expect("a find that disables authorization")
        .close()
        .unwrap();
}

#[test]
fn a_dynamic_view_needs_view_authorization_on_each_member() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let text = |text: &str| Value::string(text);
    let map = |pairs: Vec<(&str, Value)>| {
        Value::Map(pairs.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
    };
    let members = Value::List(vec![
        map(vec![
            ("entity-alias", text("FOO")),
            ("entity-name", text("moqui.test.Foo")),
        ]),
        map(vec![
            ("entity-alias", text("BAR")),
            ("entity-name", text("moqui.test.Bar")),
            ("join-from-alias", text("FOO")),
            ("key-map", map(vec![("fooId", text("fooId"))])),
        ]),
    ]);
    let parameters: std::collections::BTreeMap<String, Value> = [
        ("member-entity".to_string(), members),
        ("alias-all".to_string(), map(vec![("entity-alias", text("FOO"))])),
    ]
    .into_iter()
    .collect();
    let view = || world.facade.dynamic_view("dynamic.FooBarAuthz", &parameters);
    let err = view().expect_err("no member is allowed");
    assert!(err.to_string().contains("not authorized"), "{err}");
    grant(&world, "DV_FOO", "AT_ENTITY", "moqui.test.Foo", "AUTHZT_ALLOW", "N");
    session::set_user("nobody", "nobody");
    let err = view().expect_err("the joined member is not allowed");
    assert!(err.to_string().contains("moqui.test.Bar"), "{err}");
    grant(&world, "DV_BAR", "AT_ENTITY", "moqui.test.Bar", "AUTHZT_ALLOW", "N");
    session::set_user("nobody", "nobody");
    assert!(view().expect("both members are allowed").is_empty());
}

#[test]
fn deny_beats_allow_and_always_beats_deny() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    grant(&world, "ALLOW_TEST", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    grant(&world, "DENY_TEST", "AT_ENTITY", ENTITY, "AUTHZT_DENY", "N");
    let err = world.facade.find(ENTITY).unwrap().list().expect_err("deny wins");
    assert!(err.to_string().contains("deny record"), "{err}");
    grant(&world, "ALWAYS_TEST", "AT_ENTITY", ENTITY, "AUTHZT_ALWAYS", "N");
    session::set_user("nobody", "nobody");
    world.facade.find(ENTITY).unwrap().list().expect("always wins");
}

/// Rows created together are authorized as their creates are, by the entity's full name though the call gives its short
/// one: allowed, they are written; with a deny on the full name, none is.
#[test]
fn rows_created_together_are_authorized_by_the_full_name() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let rows = |ids: &[&str]| {
        ids.iter()
            .map(|id| {
                let mut row = world.facade.make_value(ENTITY).unwrap();
                row.set("testId", Value::string(*id));
                row
            })
            .collect::<Vec<_>>()
    };
    let count = || {
        let _guard = world.context.disable_authz();
        world.facade.find(ENTITY).unwrap().count().unwrap()
    };
    let err = world
        .facade
        .create_values("TestEntity", rows(&["N1"]))
        .expect_err("no allow");
    assert!(err.to_string().contains("not authorized"), "{err}");
    grant(&world, "ALLOW_ROWS", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    session::set_user("nobody", "nobody");
    world
        .facade
        .create_values("TestEntity", rows(&["A1", "A2"]))
        .expect("allowed");
    assert_eq!(count(), 2);
    grant(&world, "DENY_ROWS", "AT_ENTITY", ENTITY, "AUTHZT_DENY", "N");
    session::set_user("nobody", "nobody");
    let err = world
        .facade
        .create_values("TestEntity", rows(&["D1", "D2"]))
        .expect_err("deny wins");
    assert!(err.to_string().contains("deny record"), "{err}");
    assert_eq!(count(), 2, "nothing written");
}

/// A filterMap that is not a valid expression, so it cannot be evaluated.
const BAD_FILTER: &str = "[ this is not an expression";

fn filter_parameters() -> std::collections::BTreeMap<String, Value> {
    [("orderId".to_string(), Value::string("O1"))].into_iter().collect()
}

#[test]
fn a_deny_whose_filter_map_fails_denies_despite_an_allow() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let service = "test.Filtered#Row";
    grant(&world, "FILTER_ALLOW", "AT_SERVICE", service, "AUTHZT_ALLOW", "N");
    let parameters = filter_parameters();
    world
        .context
        .push_checked(
            "AT_SERVICE",
            service,
            "all",
            Authz::Required,
            Tarpit::Skip,
            Some(&parameters),
        )
        .expect("allowed before the deny");
    world.context.pop().unwrap();
    grant_member(
        &world,
        "FILTER_DENY",
        "AT_SERVICE",
        service,
        "AUTHZT_DENY",
        &[("filterMap", BAD_FILTER)],
    );
    session::set_user("nobody", "nobody");
    let err = world
        .context
        .push_checked(
            "AT_SERVICE",
            service,
            "all",
            Authz::Required,
            Tarpit::Skip,
            Some(&parameters),
        )
        .expect_err("the unevaluable deny applies");
    assert!(err.to_string().contains("deny record"), "{err}");
}

#[test]
fn a_deny_whose_name_pattern_is_invalid_denies() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let service = "test.Pattern#Row";
    grant(&world, "PATTERN_ALLOW", "AT_SERVICE", service, "AUTHZT_ALLOW", "N");
    grant_member(
        &world,
        "PATTERN_DENY",
        "AT_SERVICE",
        "test.(",
        "AUTHZT_DENY",
        &[("nameIsPattern", "Y")],
    );
    let err = world
        .context
        .push_checked("AT_SERVICE", service, "all", Authz::Required, Tarpit::Skip, None)
        .expect_err("the invalid deny pattern applies");
    assert!(err.to_string().contains("deny record"), "{err}");
}

#[test]
fn an_allow_whose_filter_map_fails_does_not_allow() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let service = "test.FilteredAllow#Row";
    grant_member(
        &world,
        "FILTER_BAD_ALLOW",
        "AT_SERVICE",
        service,
        "AUTHZT_ALLOW",
        &[("filterMap", BAD_FILTER)],
    );
    let parameters = filter_parameters();
    let err = world
        .context
        .push_checked(
            "AT_SERVICE",
            service,
            "all",
            Authz::Required,
            Tarpit::Skip,
            Some(&parameters),
        )
        .expect_err("the unevaluable allow does not apply");
    assert!(err.to_string().contains("not authorized"), "{err}");
    grant_member(
        &world,
        "FILTER_GOOD_ALLOW",
        "AT_SERVICE",
        service,
        "AUTHZT_ALLOW",
        &[("filterMap", "{orderId: 'O1'}")],
    );
    session::set_user("nobody", "nobody");
    let empty = std::collections::BTreeMap::new();
    for missing in [None, Some(&empty)] {
        let err = world
            .context
            .push_checked("AT_SERVICE", service, "all", Authz::Required, Tarpit::Skip, missing)
            .expect_err("a probe or a call without the parameter does not match a filtered grant");
        assert!(err.to_string().contains("not authorized"), "{err}");
    }
    world
        .context
        .push_checked(
            "AT_SERVICE",
            service,
            "all",
            Authz::Required,
            Tarpit::Skip,
            Some(&parameters),
        )
        .expect("a matching filterMap allows");
    world.context.pop().unwrap();
}

#[test]
fn an_inheritable_service_allow_covers_the_entity_operations_it_makes() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    grant(&world, "SVC_TEST", "AT_SERVICE", "test.Make#Row", "AUTHZT_ALLOW", "Y");
    // Without the service frame the entity is not allowed.
    assert!(test_row(&world.facade).create(&world.facade).is_err());
    world
        .context
        .push_checked(
            "AT_SERVICE",
            "test.Make#Row",
            "all",
            Authz::Required,
            Tarpit::Skip,
            None,
        )
        .expect("the service is allowed");
    test_row(&world.facade)
        .create(&world.facade)
        .expect("the entity write inherits the service's allow");
    world.facade.find(ENTITY).unwrap().list().expect("so does a read");
    world.context.pop().unwrap();
    assert!(test_row(&world.facade).create(&world.facade).is_err());

    // The same allow without inheritance covers only the service.
    grant(
        &world,
        "NOINH_TEST",
        "AT_SERVICE",
        "test.Other#Row",
        "AUTHZT_ALLOW",
        "N",
    );
    session::set_user("nobody", "nobody");
    world
        .context
        .push_checked(
            "AT_SERVICE",
            "test.Other#Row",
            "all",
            Authz::Required,
            Tarpit::Skip,
            None,
        )
        .expect("the service is allowed");
    assert!(world.facade.find(ENTITY).unwrap().list().is_err());
    world.context.pop().unwrap();
    // A deny below the stack keeps a plain allow from applying.
}

#[test]
fn an_inherited_always_grant_stays_with_its_caller_across_login_changes() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("first", "first");
    let parent = "test.Parent#Run";
    grant(&world, "ALWAYS_PARENT", "AT_SERVICE", parent, "AUTHZT_ALWAYS", "Y");
    grant(&world, "DENIED_CHILD", "AT_ENTITY", ENTITY, "AUTHZT_DENY", "N");
    world
        .context
        .push_checked("AT_SERVICE", parent, "all", Authz::Required, Tarpit::Skip, None)
        .unwrap();
    let child = || super::authorize_unrecorded("AT_SERVICE", "test.Child#Run", "all").is_ok();
    let read = || super::authorize_unrecorded("AT_ENTITY", ENTITY, "view").is_ok();
    assert!(child() && read(), "the caller inherits even over a deny");
    session::set_user("second", "second");
    assert!(!child() && !read(), "a new caller needs independent grants");
    session::clear_login();
    assert!(!child() && !read(), "logout ends inheritance too");
    world.context.pop().unwrap();

    // A screen's anonymous grant deliberately covers a sign-in under that screen.
    world.context.push("AT_XML_SCREEN", "public.xml", "view");
    world
        .context
        .grant_anonymous(crate::context::AnonymousAccess::All, None);
    session::set_user("second", "second");
    assert!(child() && !read(), "anonymous ALLOW still respects a deny");
    world.context.pop().unwrap();
}

#[test]
fn a_deny_on_the_stack_stops_a_plain_allow_above_it() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    grant(&world, "DENYSVC", "AT_SERVICE", "test.Denied#Row", "AUTHZT_DENY", "N");
    // A denied frame is not pushed, so the deny is seen as the explicit-deny error.
    let err = world
        .context
        .push_checked(
            "AT_SERVICE",
            "test.Denied#Row",
            "all",
            Authz::Required,
            Tarpit::Skip,
            None,
        )
        .expect_err("denied");
    assert!(err.to_string().contains("deny record"), "{err}");
    // Not requiring authz pushes it anyway, carrying the deny.
    world
        .context
        .push_checked(
            "AT_SERVICE",
            "test.Denied#Row",
            "all",
            Authz::NotRequired,
            Tarpit::Skip,
            None,
        )
        .expect("pushed without needing authz");
    grant(&world, "ENT_ALLOW", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    session::set_user("nobody", "nobody");
    assert!(
        world.facade.find(ENTITY).unwrap().list().is_err(),
        "the allow does not apply under a deny frame"
    );
    world.context.pop().unwrap();
    world
        .facade
        .find(ENTITY)
        .unwrap()
        .list()
        .expect("allowed once the deny frame is gone");
}

/// A refusal written while a user's work is under way holds from its next check, where Java keeps the user's list until
/// their login ends (ASVS 8.3.2, Parity-Diffs).
#[test]
fn a_deny_written_under_a_user_holds_from_their_next_check() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    assert!(check_ids(&world).is_empty());
    grant(&world, "LATE_DENY", "AT_SERVICE", "test.Cached#Row", "AUTHZT_DENY", "N");
    let err = world
        .context
        .push_checked(
            "AT_SERVICE",
            "test.Cached#Row",
            "all",
            Authz::Required,
            Tarpit::Skip,
            None,
        )
        .expect_err("the deny is loaded and enforced");
    assert!(err.to_string().contains("deny record"), "{err}");
}

/// A membership of `user` in `group`, whose id is the group's, from long ago to `thru` (none is open).
fn member(world: &World, group: &str, user: &str, thru: Option<i64>) -> EntityValue {
    let mut member = world.facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupMemberId", Value::string(group));
    member.set("userGroupId", Value::string(group));
    member.set("userId", Value::string(user));
    member.set("fromDate", super::super::stamp_value(1));
    member.set("thruDate", thru.map_or(Value::Null, super::super::stamp_value));
    member.create(&world.facade).unwrap();
    member
}

/// The authorizations the current user's checks come from.
fn check_ids(world: &World) -> Vec<String> {
    let _guard = world.context.disable_authz();
    let checks = super::user_checks(&world.facade).unwrap();
    let mut ids: Vec<String> = checks.iter().map(|check| check.artifact_authz_id.clone()).collect();
    ids.sort();
    ids
}

/// In a context that stays open (an agent run, a job) a membership that ends and one that starts are seen at that
/// instant, with no write to say so. What the user and a narrow credential withhold stays withheld in the checks read
/// again, then and after a write.
#[test]
fn a_membership_that_starts_or_ends_is_seen_in_an_open_context_and_stays_narrowed() {
    let world = world();
    let _entered = world.context.enter();
    // Far enough off that the checks below are made before it; they are skipped if a slow machine passes it.
    let change = super::super::now_millis() + 700;
    {
        let _guard = world.context.disable_authz();
        let at = super::super::stamp_value;
        for (group, from, thru) in [
            ("EndingGroup", 1, Some(change)),
            ("StartingGroup", change, None),
            // a later end is not the next thing to happen
            ("LaterGroup", 1, Some(change + 3_600_000)),
        ] {
            let mut member = world.facade.make_value("moqui.security.UserGroupMember").unwrap();
            member.set("userGroupMemberId", Value::string(group));
            member.set("userGroupId", Value::string(group));
            member.set("userId", Value::string("timed"));
            member.set("fromDate", at(from));
            member.set("thruDate", thru.map_or(Value::Null, at));
            member.create(&world.facade).unwrap();
        }
        for (id, group) in [
            ("ENDING", "EndingGroup"),
            ("STARTING", "StartingGroup"),
            ("STARTING_OFF", "StartingGroup"),
            ("LATER", "LaterGroup"),
        ] {
            create(
                &world.facade,
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", id),
                    ("artifactName", "test.Timed#Row"),
                    ("artifactTypeEnumId", "AT_SERVICE"),
                ],
            );
            create(
                &world.facade,
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", id),
                    ("userGroupId", group),
                    ("artifactGroupId", id),
                    ("authzTypeEnumId", "AUTHZT_ALLOW"),
                    ("authzActionEnumId", "AUTHZA_ALL"),
                ],
            );
        }
    }
    session::set_user("timed", "timed");
    super::super::withhold::set_withheld(Some(std::sync::Arc::new(super::super::withhold::Withheld {
        artifact_groups: ["STARTING_OFF".to_string()].into(),
        ..Default::default()
    })));
    super::super::withhold::set_credential_floor("ai");
    let narrowed = super::super::withhold::withheld().expect("withheld");
    let floor = || session::with_session(|session| session.authz.floor.clone());
    let credential = floor().expect("a floor");

    let before = check_ids(&world);
    // A write to the grants reads the checks again, with what the user and the credential withhold still withheld.
    grant(&world, "WRITTEN", "AT_SERVICE", "test.Timed#Row", "AUTHZT_ALLOW", "N");
    let groups = super::current_user_groups().unwrap();
    let after_write = check_ids(&world);
    if super::super::now_millis() < change {
        assert_eq!(before, ["ENDING", "LATER"]);
        assert_eq!(
            after_write,
            ["ENDING", "LATER", "WRITTEN"],
            "the new grant is held at once"
        );
        assert!(groups.contains("EndingGroup") && !groups.contains("StartingGroup"));
    }

    while super::super::now_millis() < change {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let groups = super::current_user_groups().unwrap();
    assert!(groups.contains("StartingGroup") && !groups.contains("EndingGroup"));
    assert_eq!(
        check_ids(&world),
        ["LATER", "STARTING", "WRITTEN"],
        "the ended grant is gone, the started one is held, and what the user turned off stays off"
    );
    assert_eq!(super::super::withhold::withheld(), Some(narrowed));
    assert_eq!(floor(), Some(credential));
    assert_eq!(super::super::withhold::floor_scope().as_deref(), Some("ai"));
    let next = session::with_session(|session| session.authz.groups_until.clone());
    assert_eq!(next, Some(super::super::stamp_value(change + 3_600_000)));
}

/// The boundary is dropped with the checks themselves, not only when the groups are asked for: the checks are read first
/// by every decision.
#[test]
fn checks_read_for_ended_groups_are_not_used_again() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let kept = |millis: i64| {
        // the cache is as of the writes so far, so only the boundary decides
        super::with_cache(|_| ());
        session::with_session(|session| {
            session.authz.checks = Some(Vec::new().into());
            session.authz.unnarrowed = Some(Vec::new().into());
            session.authz.groups_until = None;
            let stamp = super::super::stamp_value;
            session
                .authz
                .note_boundaries(vec![stamp(i64::from(u32::MAX) * 1000), stamp(millis)]);
        });
        super::with_cache(|cache| (cache.checks.is_some(), cache.unnarrowed.is_some()))
    };
    // tried more than once: another test's write to its grants moves the process's count
    assert!((0..50).any(|_| kept(super::super::now_millis() + 60_000) == (true, true)));
    assert_eq!(kept(super::super::now_millis()), (false, false));
}

/// A boundary that passes while a read runs leaves nothing to drop the read by later, so the read is made again and the
/// first is never kept. Not timed, and whatever other tests do to the process's generation: the read itself notes a
/// boundary already passed.
#[test]
fn a_read_a_boundary_passed_under_is_made_again_and_not_kept() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let groups = |name: String| std::sync::Arc::new(std::collections::HashSet::from([name]));
    let pass = || {
        let now = super::super::stamp_value(super::super::now_millis());
        session::with_session(|session| session.authz.note_boundaries(vec![now]));
    };
    let kept = || session::with_session(|session| session.authz.groups.clone());
    let read = |across: super::Across, boundaries: usize| {
        session::with_session(|session| session.authz.groups = None);
        let reads = std::cell::Cell::new(0);
        let found = super::cached(
            across,
            |cache| cache.groups.clone(),
            || {
                reads.set(reads.get() + 1);
                if reads.get() <= boundaries {
                    pass();
                }
                Ok(groups(format!("read{}", reads.get())))
            },
            |cache, value| cache.groups = Some(value),
        )
        .unwrap();
        (found, reads.get())
    };
    for across in [super::Across::Write, super::Across::CheckWrite] {
        let (found, reads) = read(across, 1);
        assert_eq!((found, reads), (groups("read2".into()), 2));
        assert_ne!(kept(), Some(groups("read1".into())));
        // a boundary under every read: the last answer is given, and nothing is kept
        let (found, reads) = read(across, usize::MAX);
        assert_eq!((found, reads), (groups("read3".into()), super::BOUNDARY_READS));
        assert_eq!(kept(), None);
    }
    // kept once no boundary passed under it; tried more than once, as another test's write to its grants moves the count
    assert!((0..50).any(|_| {
        read(super::Across::CheckWrite, 1);
        kept() == Some(groups("read2".into()))
    }));
}

/// The same with the real read: a membership that ends while the memberships are read is gone from the answer.
#[test]
fn a_membership_that_ends_while_the_groups_are_read_is_not_kept() {
    let world = world();
    let _entered = world.context.enter();
    let _guard = world.context.disable_authz();
    let end = super::super::now_millis() + 100;
    member(&world, "ENDS_IN_READ", "ending", Some(end));
    session::set_user("ending", "ending");
    let found = super::cached(
        super::Across::CheckWrite,
        |cache| cache.groups.clone(),
        || {
            let read = super::load_user_groups(&world.facade);
            while super::super::now_millis() <= end {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            read
        },
        |cache, groups| cache.groups = Some(groups),
    )
    .unwrap();
    assert!(!found.contains("ENDS_IN_READ"), "{found:?}");
    let kept = session::with_session(|session| session.authz.groups.clone());
    assert!(kept.is_none_or(|kept| !kept.contains("ENDS_IN_READ")));
}

/// An end date written after the checks were read leaves them as they were while it is to come, as the user's groups are
/// the same, and takes effect when it comes.
#[test]
fn an_end_date_written_after_the_checks_were_read_takes_effect_when_it_passes() {
    let world = world();
    let _entered = world.context.enter();
    let mut row = {
        let _guard = world.context.disable_authz();
        grant(&world, "CHECKED", "AT_SERVICE", "test.Ended#Row", "AUTHZT_ALLOW", "N");
        let mut authz = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
        for (name, value) in [
            ("artifactAuthzId", "ENDED_LATER"),
            ("userGroupId", "EndedLater"),
            ("artifactGroupId", "CHECKED"),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ] {
            authz.set(name, Value::string(value));
        }
        authz.create(&world.facade).unwrap();
        member(&world, "EndedLater", "dated", None)
    };
    session::set_user("dated", "dated");
    assert_eq!(check_ids(&world), ["CHECKED", "ENDED_LATER"]);
    let end = super::super::now_millis() + 700;
    let write = |row: &mut EntityValue, end: i64| {
        let _guard = world.context.disable_authz();
        row.set("thruDate", super::super::stamp_value(end));
        row.update(&world.facade).unwrap();
    };
    write(&mut row, end);
    let after_write = check_ids(&world);
    let noted = session::with_session(|session| session.authz.groups_until.clone());
    if super::super::now_millis() < end {
        assert_eq!(after_write, ["CHECKED", "ENDED_LATER"], "the write leaves the checks");
        assert_eq!(noted, Some(super::super::stamp_value(end)));
    }
    while super::super::now_millis() <= end {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // a slow machine may have made no check before the end; then it is the write's own change, and stays
    if noted.is_some() || after_write.len() == 1 {
        assert_eq!(check_ids(&world), ["CHECKED"]);
    }
}

/// ASVS 8.3.2: work already under way as a user, here one context with no login or logout, is held to each change of what
/// decides its access from its next check: a grant given and taken, an artifact taken out of the granted group, and a
/// membership given and ended. A write to another user's membership leaves the kept checks as they are.
#[test]
fn a_change_of_access_is_seen_by_work_under_way() {
    const SERVICE: &str = "org.moqui.impl.BasicServices.echo#Data";
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let may = || world.facade.find(ENTITY).unwrap().list().is_ok();
    // change one row found by `field`, as an administrator elsewhere does
    let change = |entity: &str, field: &str, id: &str, set: &dyn Fn(&mut EntityValue)| {
        let _guard = world.context.disable_authz();
        let mut row = world
            .facade
            .find(entity)
            .unwrap()
            .eq(field, Value::string(id))
            .one()
            .unwrap()
            .unwrap();
        set(&mut row);
        row.update(&world.facade).unwrap();
    };
    let of_type = |kind: &'static str| move |row: &mut EntityValue| row.set("authzTypeEnumId", Value::string(kind));
    assert!(!may());
    grant(&world, "LATE_TEST", "AT_ENTITY", ENTITY, "AUTHZT_ALLOW", "N");
    assert!(may(), "a grant given");
    change(
        "moqui.security.ArtifactAuthz",
        "artifactGroupId",
        "LATE_TEST",
        &of_type("AUTHZT_DENY"),
    );
    assert!(!may(), "and turned into a refusal");
    change(
        "moqui.security.ArtifactAuthz",
        "artifactGroupId",
        "LATE_TEST",
        &of_type("AUTHZT_ALLOW"),
    );
    assert!(may());
    {
        let _guard = world.context.disable_authz();
        let of_group = world.facade.find("moqui.security.ArtifactGroupMember").unwrap();
        of_group
            .eq("artifactGroupId", Value::string("LATE_TEST"))
            .delete_all()
            .unwrap();
    }
    assert!(!may(), "the artifact taken out of the granted group");

    let mut row = {
        let _guard = world.context.disable_authz();
        for (entity, fields) in [
            (
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", "BY_GROUP"),
                    ("artifactName", ENTITY),
                    ("artifactTypeEnumId", "AT_ENTITY"),
                ][..],
            ),
            (
                "moqui.security.ArtifactGroupMember",
                &[
                    ("artifactGroupId", "BY_GROUP"),
                    ("artifactName", SERVICE),
                    ("artifactTypeEnumId", "AT_SERVICE"),
                ],
            ),
            (
                "moqui.security.ArtifactAuthz",
                &[
                    ("artifactAuthzId", "BY_GROUP"),
                    ("userGroupId", "Holders"),
                    ("artifactGroupId", "BY_GROUP"),
                    ("authzTypeEnumId", "AUTHZT_ALLOW"),
                    ("authzActionEnumId", "AUTHZA_ALL"),
                ],
            ),
        ] {
            create(&world.facade, entity, fields);
        }
        member(&world, "Holders", "nobody", None)
    };
    assert!(may(), "a membership given");
    // tried more than once: another test's write to its grants moves the process's count
    let left_alone = (0..50).any(|index| {
        let kept = || session::with_session(|session| session.authz.unnarrowed.clone());
        let before = kept();
        {
            let _guard = world.context.disable_authz();
            member(&world, &format!("Others{index}"), "someone_else", None);
        }
        assert!(may());
        matches!((before, kept()), (Some(before), Some(after)) if std::sync::Arc::ptr_eq(&before, &after))
    });
    assert!(
        left_alone,
        "another user's membership does not read this one's checks again"
    );
    let mut until = |thru: Value| {
        let _guard = world.context.disable_authz();
        row.set("thruDate", thru);
        row.update(&world.facade).unwrap();
    };
    let past = || super::super::stamp_value(super::super::now_millis() - 1_000);
    until(past());
    assert!(!may(), "and ended");
    // the same by a service, which reads the user's groups for its tarpit before its own check
    let served = || crate::service::sync(SERVICE, &std::collections::BTreeMap::new()).is_ok();
    until(Value::Null);
    assert!(served() && may(), "given again");
    until(past());
    assert!(!served(), "a service after the membership ended");
    assert!(!may(), "and a find after the service");
}

/// The check an upsert makes asks whether the user may create and update the entity without pushing a frame: a refusal
/// is an answer, not an `ArtifactAuthzFailure`.
#[test]
fn an_entity_permitted_check_records_no_failure() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    assert!(!super::entity_decision(ENTITY, "create", true).unwrap().0);
    assert!(
        super::entity_decision(ENTITY, "create", false).unwrap().0,
        "authorize-skip covers it"
    );
    {
        let _guard = world.context.disable_authz();
        let failures = world
            .facade
            .find("moqui.security.ArtifactAuthzFailure")
            .unwrap()
            .eq("artifactName", Value::string(ENTITY))
            .count()
            .unwrap();
        assert_eq!(failures, 0);
    }
    grant_actions(&world, "PERMIT_TEST", ENTITY, &["AUTHZA_CREATE"]);
    session::set_user("nobody", "nobody");
    assert!(super::entity_decision(ENTITY, "create", true).unwrap().0);
    assert!(!super::entity_decision(ENTITY, "update", true).unwrap().0);
}

/// With authorization on, a create-or-update is one upsert where the user may both create and update the entity
/// (Parity-Diffs, atomic create-or-update). Where only one is allowed it looks for the row first, and the create or
/// the update it then makes is checked as before.
#[test]
fn create_or_update_is_one_upsert_where_create_and_update_are_both_allowed() {
    let tape = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let world = world_with(crate::testing::open_with_tape(std::sync::Arc::clone(&tape)));
    let _entered = world.context.enter();
    let entity_sql = |tape: &std::sync::Mutex<Vec<String>>| -> Vec<String> {
        let mut tape = tape.lock().unwrap_or_else(|err| err.into_inner());
        std::mem::take(&mut *tape)
            .into_iter()
            .filter(|sql| sql.contains("\"test_entity\""))
            .collect()
    };
    let value = |id: &str| {
        let mut row = world.facade.make_value(ENTITY).unwrap();
        row.set("testId", Value::string(id));
        row.set("testMedium", Value::string("stored"));
        row
    };

    grant_actions(&world, "ONE_SIDE", ENTITY, &["AUTHZA_CREATE", "AUTHZA_VIEW"]);
    session::set_user("nobody", "nobody");
    entity_sql(&tape);
    value("T-ONE-SIDE")
        .create_or_update(&world.facade)
        .expect("a create is allowed");
    let sql = entity_sql(&tape);
    assert!(sql.first().is_some_and(|sql| sql.starts_with("SELECT")), "{sql:?}");
    assert!(sql.iter().any(|sql| sql.ends_with("DO NOTHING")), "{sql:?}");
    assert!(!sql.iter().any(|sql| sql.contains("DO UPDATE")), "{sql:?}");

    grant_actions(&world, "BOTH_SIDES", ENTITY, &["AUTHZA_UPDATE"]);
    session::set_user("nobody", "nobody");
    entity_sql(&tape);
    for _ in 0..2 {
        value("T-BOTH")
            .create_or_update(&world.facade)
            .expect("create and update are allowed");
    }
    let sql = entity_sql(&tape);
    assert_eq!(sql.len(), 2, "{sql:?}");
    assert!(
        sql.iter()
            .all(|sql| sql.starts_with("INSERT") && sql.contains("DO UPDATE SET")),
        "{sql:?}"
    );
}

#[test]
fn a_failed_check_leaves_an_authz_failure_row() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let refused = super::super::with_client_ip("192.0.2.79", || world.facade.find(ENTITY).unwrap().list());
    assert!(refused.is_err());
    let _guard = world.context.disable_authz();
    let failures = world
        .facade
        .find("moqui.security.ArtifactAuthzFailure")
        .unwrap()
        .eq("artifactName", Value::string(ENTITY))
        .list()
        .unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures.values()[0].get("isDeny").and_then(Value::as_str), Some("N"));
    // v5.0.0-16.2.1: where the request came from
    assert_eq!(
        failures.values()[0].get("clientIpAddress").and_then(Value::as_str),
        Some("192.0.2.79")
    );
}

#[test]
fn a_service_over_its_hit_limit_is_locked() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    grant(&world, "TARPIT_SVC", "AT_SERVICE", "test.Busy#Row", "AUTHZT_ALLOW", "N");
    {
        let _guard = world.context.disable_authz();
        create(
            &world.facade,
            "moqui.security.ArtifactTarpit",
            &[
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TARPIT_SVC"),
                ("maxHitsCount", "2"),
                ("maxHitsDuration", "60"),
                ("tarpitDuration", "120"),
            ],
        );
    }
    for _ in 0..2 {
        world
            .context
            .push_checked(
                "AT_SERVICE",
                "test.Busy#Row",
                "all",
                Authz::Required,
                Tarpit::Count,
                None,
            )
            .expect("under the limit");
        world.context.pop().unwrap();
    }
    let err = world.context.push_checked(
        "AT_SERVICE",
        "test.Busy#Row",
        "all",
        Authz::Required,
        Tarpit::Count,
        None,
    );
    assert!(err.is_ok(), "the third hit exceeds the limit and sets the lock");
    world.context.pop().unwrap();
    let err = world
        .context
        .push_checked(
            "AT_SERVICE",
            "test.Busy#Row",
            "all",
            Authz::Required,
            Tarpit::Count,
            None,
        )
        .expect_err("locked");
    assert_eq!(err.kind(), crate::context::ErrorKind::Tarpit, "{err}");
    // The seconds go to the response as Retry-After, as Java's ArtifactTarpitException carries them.
    assert!(err.retry_after().is_some_and(|seconds| seconds > 0), "{err}");
}

/// SEC-WEB-14: with nobody signed in the tarpit counts and locks per client address (an IPv6 one by its /64), so one
/// client past the limit does not lock the artifact for every signed-out visitor.
#[test]
fn an_anonymous_tarpit_lock_is_the_client_addresss() {
    let subject = super::anonymous_tarpit_subject;
    assert_eq!(subject(""), "");
    assert!(subject("203.0.113.5").starts_with("_ANON_") && subject("203.0.113.5").len() == 22);
    assert_ne!(subject("203.0.113.5"), subject("203.0.113.6"));
    assert_eq!(subject("::ffff:203.0.113.5"), subject("203.0.113.5"));
    assert_eq!(subject("2001:db8:1:2:aaaa::1"), subject("2001:db8:1:2:bbbb::9"));
    assert_ne!(subject("2001:db8:1:2::1"), subject("2001:db8:1:3::1"));

    let world = world();
    let _entered = world.context.enter();
    let service = "test.Anonymous#Row";
    {
        let _guard = world.context.disable_authz();
        grant(&world, "TARPIT_ANON", "AT_SERVICE", service, "AUTHZT_ALLOW", "N");
        create(
            &world.facade,
            "moqui.security.ArtifactTarpit",
            &[
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TARPIT_ANON"),
                ("maxHitsCount", "1"),
                ("maxHitsDuration", "60"),
                ("tarpitDuration", "120"),
            ],
        );
    }
    let hit = |client: &str| {
        let _web = crate::web::install(Default::default());
        let mut request = crate::web::WebRequest::new("POST", "/x");
        request.peer_ip = client.to_string();
        crate::web::set_request_info(&request);
        let result = world
            .context
            .push_checked("AT_SERVICE", service, "all", Authz::NotRequired, Tarpit::Count, None);
        if result.is_ok() {
            world.context.pop().unwrap();
        }
        result.err().map(|err| err.kind())
    };
    assert_eq!(hit("203.0.113.5"), None);
    assert_eq!(
        hit("203.0.113.5"),
        None,
        "the second hit passes the limit and sets the lock"
    );
    assert_eq!(hit("203.0.113.5"), Some(crate::context::ErrorKind::Tarpit));
    assert_eq!(hit("203.0.113.6"), None, "another client is not locked");
}

/// plans/archive/TX-Cache.md: the tarpit's lock rows and the check views are read once, not on every counted hit or every new
/// session (a stateless client starts one per request); a lock written moves the authorization generation, so the next
/// hit reads the locks again and is refused.
#[test]
fn tarpit_locks_and_check_views_are_read_once_until_a_lock_is_written() {
    let tape = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let world = world_with(crate::testing::open_with_tape(std::sync::Arc::clone(&tape)));
    let _entered = world.context.enter();
    let reads = |table: &str| {
        let needle = format!("\"{table}\"");
        let tape = tape.lock().unwrap_or_else(|err| err.into_inner());
        tape.iter()
            .filter(|sql| sql.starts_with("SELECT") && sql.contains(&needle))
            .count()
    };
    session::set_user("nobody", "nobody");
    grant(
        &world,
        "TARPIT_ONCE",
        "AT_SERVICE",
        "test.Once#Row",
        "AUTHZT_ALLOW",
        "N",
    );
    {
        let _guard = world.context.disable_authz();
        create(
            &world.facade,
            "moqui.security.ArtifactTarpit",
            &[
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TARPIT_ONCE"),
                ("maxHitsCount", "3"),
                ("maxHitsDuration", "60"),
                ("tarpitDuration", "120"),
            ],
        );
    }
    let hit = || {
        let pushed = world.context.push_checked(
            "AT_SERVICE",
            "test.Once#Row",
            "all",
            Authz::Required,
            Tarpit::Count,
            None,
        );
        if pushed.is_ok() {
            world.context.pop().unwrap();
        }
        pushed
    };
    // The generation is a process static: an authorization write of another test on another thread moves it too, and
    // each such move may make a hit here read the locks again, the first hit's included (a load that a move overlapped
    // is not kept). Those are allowed for, counted from before the first hit; this thread's are none.
    let (generation_at, moved_at) = (super::generation(), super::moved_here());
    hit().expect("first hit");
    let (locks, checks) = (reads("artifact_tarpit_lock"), reads("artifact_tarpit"));
    assert!(locks >= 1, "the first hit reads the locks");
    // A new session (as a stateless client's next request) and two more hits read neither again.
    session::set_user("nobody", "nobody");
    hit().expect("second hit");
    hit().expect("third hit");
    let others = (super::generation() - generation_at) - (super::moved_here() - moved_at);
    let others = usize::try_from(others).unwrap_or(usize::MAX);
    assert!(
        reads("artifact_tarpit_lock") <= locks + others.min(2),
        "the locks are kept in memory: {} reads after {locks}, {others} moves by other threads",
        reads("artifact_tarpit_lock")
    );
    if others == 0 {
        assert_eq!(
            reads("artifact_tarpit"),
            checks,
            "the tarpit checks come from the entity cache"
        );
    }
    // The fourth hit is over the limit and writes a lock, which moves the generation: the next hit reads it.
    hit().expect("the hit that sets the lock");
    let err = hit().expect_err("locked");
    assert_eq!(err.kind(), crate::context::ErrorKind::Tarpit, "{err}");
    assert!(reads("artifact_tarpit_lock") > locks);
}

#[test]
fn a_hit_older_than_max_hits_duration_does_not_count() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let service = "test.Window#Row";
    grant(&world, "TARPIT_WIN", "AT_SERVICE", service, "AUTHZT_ALLOW", "N");
    {
        let _guard = world.context.disable_authz();
        create(
            &world.facade,
            "moqui.security.ArtifactTarpit",
            &[
                ("userGroupId", "ALL_USERS"),
                ("artifactGroupId", "TARPIT_WIN"),
                ("maxHitsCount", "1"),
                ("maxHitsDuration", "60"),
                ("tarpitDuration", "120"),
            ],
        );
    }
    // One hit, two minutes old. maxHitsCount is 1, so a hit inside the 60s window would lock the next call.
    let key = format!("nobody@AT_SERVICE:{service}");
    let stale = crate::user::now_millis() - 120_000;
    world.context.factory().record_tarpit_hit(&key, stale, 60_000);
    world
        .context
        .push_checked("AT_SERVICE", service, "all", Authz::Required, Tarpit::Count, None)
        .expect("the stale hit is outside the window");
    world.context.pop().unwrap();
    {
        let _guard = world.context.disable_authz();
        let locks = world
            .facade
            .find("moqui.security.ArtifactTarpitLock")
            .unwrap()
            .eq("artifactName", Value::string(service))
            .list()
            .unwrap();
        assert!(locks.is_empty(), "the old hit must not set the lock");
    }
    world
        .context
        .push_checked("AT_SERVICE", service, "all", Authz::Required, Tarpit::Count, None)
        .expect("the next call inside the window still succeeds");
    world.context.pop().unwrap();
}

#[test]
fn login_works_with_authorization_on_and_no_entity_allows() {
    let world = world();
    let _entered = world.context.enter();
    {
        let _guard = world.context.disable_authz();
        let mut user = world.facade.make_value("moqui.security.UserAccount").unwrap();
        user.set("userId", Value::string("U1"));
        user.set("username", Value::string("ada"));
        user.set(
            "currentPassword",
            Value::string(super::super::password::hash_password("Secret1!").unwrap()),
        );
        user.set("passwordHashType", Value::string("argon2"));
        user.set("successiveFailedLogins", Value::I64(2));
        user.create(&world.facade).unwrap();
    }
    // Authorization is on and the caller is anonymous: the login must still read and update.
    super::super::login_user("ada", "Secret1!").expect("login");
    assert_eq!(session::current_username().unwrap().as_deref(), Some("ada"));
    let _guard = world.context.disable_authz();
    let user = world
        .facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", Value::string("U1"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(
        user.get("successiveFailedLogins")
            .map(moqui_lib::object::to_plain_string)
            .as_deref(),
        Some("0")
    );
}

fn test_row(facade: &EntityFacade) -> EntityValue {
    let mut row = facade.make_value(ENTITY).unwrap();
    row.set("testId", Value::string("T-DENY"));
    row
}

struct TempDir(PathBuf);

impl TempDir {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(label: &str) -> TempDir {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("moqui-{label}-{}-{nanos}-{seq}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

/// The security proof of OWASP ASVS 5.0.0 v5.0.0-16.3.4 (docs/security/proofs/V16-Security-Logging-and-Error-Handling.md),
/// in-process, the part of a security control that fails: an authorization record that cannot be evaluated (a
/// `filterMap` that is no expression, a name pattern that is no regular expression) is logged naming the record, by the
/// error-level line `authz.rs` writes for it, beside failing closed (`a_deny_whose_filter_map_fails_denies_despite_an_allow`,
/// `a_deny_whose_name_pattern_is_invalid_denies`); a record that evaluates logs nothing of the kind. The unexpected
/// errors and a backend TLS failure are `an_unexpected_error_and_a_backend_tls_failure_are_logged_at_error`
/// (web/tests.rs).
#[test]
fn an_authz_record_that_does_not_evaluate_is_logged_at_error_naming_it() {
    use std::sync::{Arc, Mutex};

    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let parameters = filter_parameters();
    let check = |service: &str| {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let allowed = tracing::subscriber::with_default(crate::testing::LogSubscriber(lines.clone()), || {
            let pushed = world.context.push_checked(
                "AT_SERVICE",
                service,
                "all",
                Authz::Required,
                Tarpit::Skip,
                Some(&parameters),
            );
            if pushed.is_ok() {
                world.context.pop().unwrap();
            }
            pushed.is_ok()
        });
        let lines = lines.lock().unwrap().clone();
        let failed: Vec<String> = lines
            .into_iter()
            .filter(|line| line.contains("authz record did not evaluate"))
            .collect();
        (allowed, failed)
    };
    grant_member(
        &world,
        "LOGGED_GOOD_ALLOW",
        "AT_SERVICE",
        "test.LoggedGood#Row",
        "AUTHZT_ALLOW",
        &[("filterMap", "{orderId: 'O1'}")],
    );
    session::set_user("nobody", "nobody");
    assert_eq!(
        check("test.LoggedGood#Row"),
        (true, Vec::new()),
        "a record that evaluates"
    );

    grant_member(
        &world,
        "LOGGED_BAD_ALLOW",
        "AT_SERVICE",
        "test.LoggedBad#Row",
        "AUTHZT_ALLOW",
        &[("filterMap", BAD_FILTER)],
    );
    grant_member(
        &world,
        "LOGGED_BAD_DENY",
        "AT_SERVICE",
        "test.Logged(",
        "AUTHZT_DENY",
        &[("nameIsPattern", "Y")],
    );
    session::set_user("nobody", "nobody");
    let (allowed, failed) = check("test.LoggedBad#Row");
    assert!(!allowed, "both fail closed");
    for id in ["LOGGED_BAD_ALLOW", "LOGGED_BAD_DENY"] {
        assert!(
            failed
                .iter()
                .any(|line| line.contains(&format!("artifact_authz_id={id}"))),
            "{id}: {failed:?}"
        );
    }
}

/// `test.Own#Held` for the members of `OWN_HOLDERS` (the user `holder`), `test.Own#Public` for every user, and a deny of
/// `test.Own#Denied` for every user: the records [`super::permitted_own`] is asked of below.
fn own_records(world: &World) {
    {
        let _guard = world.context.disable_authz();
        create(
            &world.facade,
            "moqui.security.UserGroup",
            &[("userGroupId", "OWN_HOLDERS"), ("description", "Own holders")],
        );
        member(world, "OWN_HOLDERS", "holder", None);
        create(
            &world.facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "OWN_HELD"),
                ("artifactName", "test.Own#Held"),
                ("artifactTypeEnumId", "AT_SERVICE"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            &world.facade,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "OWN_HELD"),
                ("userGroupId", "OWN_HOLDERS"),
                ("artifactGroupId", "OWN_HELD"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
    grant(
        world,
        "OWN_PUBLIC",
        "AT_SERVICE",
        "test.Own#Public",
        "AUTHZT_ALLOW",
        "N",
    );
    grant(world, "OWN_DENIED", "AT_SERVICE", "test.Own#Denied", "AUTHZT_DENY", "N");
}

fn own(name: &str) -> bool {
    super::permitted_own("AT_SERVICE", name, "all").unwrap()
}

/// The user's own grant is asked with authorization required, whatever a caller disabled (Big-Reviews1 2.4): inside a
/// `disableAuthz()` call a deny and a missing record refuse as they do with it on, a holder is still allowed, and the
/// caller's state is as it was after.
#[test]
fn permitted_own_asks_with_authorization_required_when_a_caller_disabled_it() {
    let world = world();
    let _entered = world.context.enter();
    own_records(&world);
    let _disabled = world.context.disable_authz();
    session::set_user("holder", "holder");
    assert!(own("test.Own#Held"), "the holder's own grant");
    assert!(super::permitted_own_grant("AT_SERVICE", "test.Own#Held", "all", Some("OWN_HELD")).unwrap());
    assert!(!super::permitted_own_grant("AT_SERVICE", "test.Own#Held", "all", Some("OTHER")).unwrap());
    session::set_user("nobody", "nobody");
    assert!(!own("test.Own#Held"), "no record of the user's allows it");
    assert!(!own("test.Own#Denied"), "a deny refuses");
    assert!(own("test.Own#Public"), "a record of every user allows it");
    assert!(
        world.context.stack_authz_state().authz_disabled,
        "the caller's disabled authorization is as it was"
    );
}

/// A call with no user (a job with no run-as user, `runAsSystem`) has no grant of its own: only the records of every
/// user (`ALL_USERS`) answer it, with authorization disabled as a job runs.
#[test]
fn permitted_own_with_no_user_answers_by_the_records_of_every_user() {
    let world = world();
    let _entered = world.context.enter();
    own_records(&world);
    session::clear_login();
    let _disabled = world.context.disable_authz();
    assert!(!own("test.Own#Held"), "a group's grant is not a call's with no user");
    assert!(!own("test.Own#Denied"), "a deny refuses");
    assert!(own("test.Own#Public"), "a record of every user allows it");
}
