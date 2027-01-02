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

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moqui_lib::object::Value;

use super::super::session;
use super::{set_withheld, withheld, Withheld};
use crate::context::{Authz, ErrorKind, ExecutionContext, ExecutionContextFactory, Tarpit};
use crate::entity::EntityFacade;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

const SERVICE: &str = "test.Withheld#Row";

/// A booted factory with the real conf, so artifact authorization is on, over an in-memory database (as the authz
/// tests' world).
struct World {
    runtime: PathBuf,
    _factory: Arc<ExecutionContextFactory>,
    context: ExecutionContext,
    facade: EntityFacade,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.runtime);
    }
}

fn world() -> World {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let runtime = std::env::temp_dir().join(format!("moqui-withhold-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&runtime).unwrap();
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = session::cookie_property_lock();
        ExecutionContextFactory::boot_with_framework(&runtime, &framework).expect("boot")
    };
    let facade = crate::testing::open();
    factory.set_entity(facade.clone());
    let context = factory.new_context();
    World {
        runtime,
        _factory: factory,
        context,
        facade,
    }
}

/// Create a row of `name`. A `fromDate` field is set to an early time, and a `thruDate` to one just after it, so a
/// row with both has ended.
fn create(world: &World, name: &str, fields: &[(&str, &str)]) {
    let _guard = world.context.disable_authz();
    let mut value = world.facade.make_value(name).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    if fields.iter().any(|(field, _)| *field == "fromDate") {
        value.set("fromDate", stamp());
    }
    if fields.iter().any(|(field, _)| *field == "thruDate") {
        value.set(
            "thruDate",
            moqui_lib::object::basic_convert(&Value::I64(2_000), "Timestamp").value,
        );
    }
    value.create(&world.facade).unwrap();
}

/// [`grant`] on `artifact_name` with the member's `inheritAuthz`.
fn grant_inheritable(world: &World, id: &str, artifact_name: &str, inherit: bool) {
    create(
        world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", id),
            ("artifactName", artifact_name),
            ("artifactTypeEnumId", "AT_SERVICE"),
            ("nameIsPattern", "N"),
            ("inheritAuthz", if inherit { "Y" } else { "N" }),
        ],
    );
    create(
        world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", id),
            ("userGroupId", "ALL_USERS"),
            ("artifactGroupId", id),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
}

/// A record of `authz_type` for `ALL_USERS` on [`SERVICE`] in the artifact group `id`, whose authorization service is
/// `service`.
fn grant_by_service(world: &World, id: &str, authz_type: &str, service: &str) {
    create(
        world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", id),
            ("artifactName", SERVICE),
            ("artifactTypeEnumId", "AT_SERVICE"),
            ("nameIsPattern", "N"),
            ("inheritAuthz", "N"),
        ],
    );
    create(
        world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", id),
            ("userGroupId", "ALL_USERS"),
            ("artifactGroupId", id),
            ("authzTypeEnumId", authz_type),
            ("authzActionEnumId", "AUTHZA_ALL"),
            ("authzServiceName", service),
        ],
    );
}

fn push_named(world: &World, name: &str) -> Result<(), crate::context::Error> {
    world
        .context
        .push_checked("AT_SERVICE", name, "all", Authz::Required, Tarpit::Skip, None)
}

fn stamp() -> Value {
    moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value
}

/// An artifact group `id` with a description, a member, and a record of `authz_type` for `user_group` on all actions.
fn grant(world: &World, id: &str, user_group: &str, artifact_name: &str, authz_type: &str, pattern: bool) {
    create(
        world,
        "moqui.security.ArtifactGroup",
        &[("artifactGroupId", id), ("description", &format!("{id} rows"))],
    );
    create(
        world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", id),
            ("artifactName", artifact_name),
            ("artifactTypeEnumId", "AT_SERVICE"),
            ("nameIsPattern", if pattern { "Y" } else { "N" }),
            ("inheritAuthz", "N"),
        ],
    );
    create(
        world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", id),
            ("userGroupId", user_group),
            ("artifactGroupId", id),
            ("authzTypeEnumId", authz_type),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
}

fn groups(ids: &[&str]) -> Option<Arc<Withheld>> {
    Some(Arc::new(Withheld {
        artifact_groups: ids.iter().map(|id| id.to_string()).collect(),
        ..Withheld::default()
    }))
}

fn push(world: &World) -> Result<(), crate::context::Error> {
    world
        .context
        .push_checked("AT_SERVICE", SERVICE, "all", Authz::Required, Tarpit::Skip, None)?;
    world.context.pop().unwrap();
    Ok(())
}

#[test]
fn a_withheld_allow_group_refuses_and_the_refusal_names_it() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "W_ALLOW", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    session::set_user("nobody", "nobody");
    push(&world).expect("allowed before it is withheld");

    set_withheld(groups(&["W_ALLOW"]));
    let err = push(&world).expect_err("a withheld allow does not count");
    assert_eq!(ErrorKind::of(&err), ErrorKind::Unauthorized, "{err}");
    assert!(
        err.to_string()
            .contains("the user turned off the authorization \"W_ALLOW rows\" for agents in Assist settings"),
        "{err}"
    );
    let err = super::super::authorize("AT_SERVICE", SERVICE, "all").expect_err("authorize reads the same checks");
    assert!(err.to_string().contains("turned off the authorization"), "{err}");
    assert!(!super::super::permitted_own("AT_SERVICE", SERVICE, "all").unwrap());

    set_withheld(None);
    push(&world).expect("allowed again once the narrowing is lifted");
}

#[test]
fn a_withheld_always_group_stops_overriding_a_deny() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "W_DENY", "ALL_USERS", SERVICE, "AUTHZT_DENY", false);
    grant(&world, "W_ALWAYS", "ALL_USERS", SERVICE, "AUTHZT_ALWAYS", false);
    session::set_user("nobody", "nobody");
    push(&world).expect("an always-allow overrides the deny");

    set_withheld(groups(&["W_ALWAYS"]));
    let err = push(&world).expect_err("the deny applies once the always-allow is withheld");
    let text = err.to_string();
    assert!(text.contains("deny record"), "{text}");
    assert!(
        text.contains("turned off the authorization \"W_ALWAYS rows\""),
        "{text}"
    );
}

#[test]
fn a_deny_stays_when_its_group_is_withheld() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "W_PLAIN", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    grant(&world, "W_DENIES", "ALL_USERS", SERVICE, "AUTHZT_DENY", false);
    session::set_user("nobody", "nobody");
    assert!(push(&world).is_err(), "the deny wins over the allow");

    set_withheld(groups(&["W_DENIES"]));
    let err = push(&world).expect_err("narrowing never drops a deny");
    let text = err.to_string();
    assert!(text.contains("deny record"), "{text}");
    assert!(
        !text.contains("turned off"),
        "the narrowing did not make this refusal: {text}"
    );
}

#[test]
fn a_withheld_permission_is_not_held_and_other_users_are_not_affected() {
    let world = world();
    let _entered = world.context.enter();
    create(
        &world,
        "moqui.security.UserPermission",
        &[("userPermissionId", "W_PERM"), ("description", "Withheld permission")],
    );
    for user in ["nobody", "other"] {
        create(
            &world,
            "moqui.security.UserGroupMember",
            &[("userGroupId", "W_GROUP"), ("userId", user), ("fromDate", "")],
        );
    }
    for permission in ["W_PERM", super::super::EXTERNAL_USER] {
        create(
            &world,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", "W_GROUP"),
                ("userPermissionId", permission),
                ("fromDate", ""),
            ],
        );
    }
    session::set_user("nobody", "nobody");
    assert!(super::super::has_permission("W_PERM").unwrap());

    set_withheld(Some(Arc::new(Withheld {
        permissions: BTreeSet::from(["W_PERM".to_string(), super::super::EXTERNAL_USER.to_string()]),
        ..Withheld::default()
    })));
    assert!(!super::super::has_permission("W_PERM").unwrap());
    assert!(!super::super::user_has_permission("nobody", "W_PERM").unwrap());
    assert!(
        super::granted_whatever_withheld("nobody", "W_PERM").unwrap(),
        "which agents a person is offered goes by the grant"
    );
    assert!(!super::granted_whatever_withheld("nobody", "W_OTHER").unwrap());
    assert!(!super::granted_whatever_withheld("", "W_PERM").unwrap());
    assert!(
        super::super::user_has_permission("other", "W_PERM").unwrap(),
        "another user's permission is theirs"
    );
    assert!(
        super::super::has_permission(super::super::EXTERNAL_USER).unwrap(),
        "a permission that restricts is never withheld"
    );
    assert_eq!(
        super::permission_note("W_PERM"),
        ": the user turned off the permission W_PERM for agents in Assist settings"
    );
}

/// A permission that makes its holder see less (an app's client contact: Mantle's `PROJECT_CLIENT`, as the framework's
/// `EXTERNAL_USER`) stays held in a narrowed session, or every client rule would stop applying to the agent's run, and
/// it is not offered to withhold.
#[test]
fn a_restricting_permission_stays_held_when_withheld_and_is_not_offered() {
    let world = world();
    let _entered = world.context.enter();
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[("userGroupId", "R_CLIENT"), ("userId", "nobody"), ("fromDate", "")],
    );
    let restricting = [
        super::super::EXTERNAL_USER,
        super::super::GUARDED_ACCOUNT,
        "PROJECT_CLIENT",
    ];
    for permission in restricting.iter().copied().chain(["R_VIEW"]) {
        create(
            &world,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", "R_CLIENT"),
                ("userPermissionId", permission),
                ("fromDate", ""),
            ],
        );
    }
    session::set_user("nobody", "nobody");
    set_withheld(Some(perms(&[
        super::super::EXTERNAL_USER,
        super::super::GUARDED_ACCOUNT,
        "PROJECT_CLIENT",
        "R_VIEW",
    ])));
    assert!(!super::super::has_permission("R_VIEW").unwrap());
    for permission in restricting {
        assert!(
            super::super::has_permission(permission).unwrap(),
            "{permission} restricts, so it is never withheld"
        );
        assert!(super::super::user_has_permission("nobody", permission).unwrap());
    }
    let offered: Vec<String> = super::held_permissions("nobody")
        .unwrap()
        .into_iter()
        .map(|held| held.id)
        .collect();
    assert_eq!(offered, ["R_VIEW"]);
}

/// The service security checks keep a copy of the permission read (`service/security_checks.rs`), which the narrowing
/// reaches too, and its refusal names what the user turned off.
#[test]
fn the_service_security_checks_follow_a_withheld_permission() {
    let world = world();
    let _entered = world.context.enter();
    create(
        &world,
        "moqui.security.UserAccount",
        &[("userId", "nobody"), ("username", "nobody")],
    );
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[("userGroupId", "W_ADMINS"), ("userId", "nobody"), ("fromDate", "")],
    );
    create(
        &world,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "W_ADMINS"),
            ("userPermissionId", "DATABASE_ADMIN"),
            ("fromDate", ""),
        ],
    );
    session::set_user("nobody", "nobody");
    let facade = world.facade.clone();
    crate::service::assert_document_condition(&facade, "true").expect("the holder may store a condition");
    set_withheld(Some(Arc::new(Withheld {
        permissions: BTreeSet::from(["DATABASE_ADMIN".to_string()]),
        ..Withheld::default()
    })));
    let err = crate::service::assert_document_condition(&facade, "true").expect_err("withheld");
    assert!(
        err.to_string()
            .contains("the user turned off the permission DATABASE_ADMIN for agents in Assist settings"),
        "{err}"
    );
}

/// The narrowing is its user's: with no user or another one signed in there is none, and a login of the user again, also
/// after either, is as narrow (a sign-in with a credential is in login_tests.rs).
#[test]
fn a_narrowing_stays_with_its_user_over_other_logins() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "W_LOGOUT", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    session::set_user("nobody", "nobody");
    set_withheld(groups(&["W_LOGOUT"]));
    assert!(withheld().is_some());
    assert!(push(&world).is_err());
    let narrow = |when: &str| {
        assert_eq!(withheld(), groups(&["W_LOGOUT"]), "{when}");
        assert!(push(&world).is_err(), "{when}: its checks are narrowed");
    };
    session::set_user("nobody", "nobody");
    narrow("a login again");
    session::clear_login();
    assert!(withheld().is_none(), "nobody is narrowed");
    session::set_user("nobody", "nobody");
    narrow("a login after a logout");
    session::set_user("other", "other");
    assert!(withheld().is_none(), "another user is whole");
    push(&world).expect("another user's checks are whole");
    session::clear_login();
    session::set_user("nobody", "nobody");
    narrow("a login after another user's");
    // lifted, it is not kept
    set_withheld(None);
    session::clear_login();
    session::set_user("nobody", "nobody");
    push(&world).expect("a login once the narrowing is lifted is whole");
    set_withheld(Some(Arc::new(Withheld::default())));
    assert!(withheld().is_none(), "nothing withheld is no narrowing");
}

/// A scope of its own (`runAsSystem`, `runAsLogin`) signs its caller in as narrow as the caller is: by a group they turned
/// off for agents and by a credential's scope, after another user's login or a logout there, and in a scope within it.
/// Another user's login there is whole, and so is the caller's once they are whole.
#[test]
fn a_scope_signs_its_caller_in_as_narrow_as_the_caller_is() {
    let in_scope = |work: &dyn Fn()| crate::user::in_own_scope(work).unwrap();
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "W_SCOPE", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    let off = groups(&["W_SCOPE"]);
    let push = || {
        ExecutionContext::with_current(|ec| {
            ec.push_checked("AT_SERVICE", SERVICE, "all", Authz::Required, Tarpit::Skip, None)?;
            ec.pop()
        })
        .unwrap()
    };
    let narrow = |when: &str| {
        assert_eq!(withheld(), off, "{when}");
        assert!(push().is_err(), "{when}: its checks are narrowed");
    };
    let whole = |when: &str| {
        assert!(withheld().is_none() && super::floor_scope().is_none(), "{when}");
        push().unwrap_or_else(|err| panic!("{when}: {err}"));
    };
    session::set_user("nobody", "nobody");
    in_scope(&|| {
        session::set_user("nobody", "nobody");
        whole("a caller who is not narrowed");
    });
    set_withheld(off.clone());
    in_scope(&|| {
        assert!(session::current_user_id().unwrap().is_none());
        session::set_user("nobody", "nobody");
        narrow("the caller");
        session::set_user("other", "other");
        whole("another user");
        in_scope(&|| {
            session::set_user("other", "other");
            whole("the caller of a scope in it, another user");
            session::set_user("nobody", "nobody");
            narrow("the first caller, in a scope in it");
        });
        session::set_user("nobody", "nobody");
        narrow("the caller after another user");
        session::clear_login();
        session::set_user("nobody", "nobody");
        narrow("the caller after a logout");
    });
    // an access token's scope
    set_withheld(None);
    super::set_credential_floor("git");
    in_scope(&|| {
        session::set_user("nobody", "nobody");
        assert_eq!(super::floor_scope().as_deref(), Some("git"));
        assert!(withheld().is_some_and(|held| held.permissions.contains("CONF_EDIT")));
    });
    // a sign-in that proved the password gives the caller back what only the credential withheld
    super::drop_credential_floor();
    in_scope(&|| {
        session::set_user("nobody", "nobody");
        whole("the caller, whole again");
    });
    // a caller who was narrowed on the context before its user now
    set_withheld(off.clone());
    session::set_user("other", "other");
    in_scope(&|| {
        session::set_user("other", "other");
        whole("the caller, who is not narrowed");
        session::set_user("nobody", "nobody");
        narrow("the user before the caller");
    });
    // the next work of the thread, in a context of its own, has nothing of it
    let next = world.context.factory().new_context();
    let _next = next.enter();
    session::set_user("nobody", "nobody");
    whole("the next context");
}

#[test]
fn load_withheld_reads_the_users_rows_by_type() {
    let world = world();
    let _entered = world.context.enter();
    for (kind, id) in [
        (super::AWT_PERMISSION, "P1"),
        (super::AWT_ARTIFACT_GROUP, "G1"),
        (super::AWT_TOOL, "remember"),
        ("AWT_UNKNOWN", "X"),
    ] {
        create(
            &world,
            super::WITHHOLD_ENTITY,
            &[("userId", "nobody"), ("withholdTypeEnumId", kind), ("withholdId", id)],
        );
    }
    create(
        &world,
        super::WITHHOLD_ENTITY,
        &[
            ("userId", "other"),
            ("withholdTypeEnumId", super::AWT_PERMISSION),
            ("withholdId", "P2"),
        ],
    );
    let loaded = super::load_withheld("nobody").unwrap();
    assert_eq!(
        loaded,
        Withheld {
            permissions: BTreeSet::from(["P1".to_string()]),
            artifact_groups: BTreeSet::from(["G1".to_string()]),
            tools: BTreeSet::from(["remember".to_string()]),
        }
    );
}

#[test]
fn held_permissions_lists_the_granted_permissions_with_their_bundle() {
    let world = world();
    let _entered = world.context.enter();
    create(
        &world,
        "moqui.security.UserPermission",
        &[("userPermissionId", "H_VIEW"), ("description", "View held rows")],
    );
    create(
        &world,
        "moqui.security.UserGroup",
        &[("userGroupId", "H_GROUP"), ("description", "Held Group")],
    );
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[("userGroupId", "H_GROUP"), ("userId", "nobody"), ("fromDate", "")],
    );
    for permission in ["H_VIEW", super::super::EXTERNAL_USER] {
        create(
            &world,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", "H_GROUP"),
                ("userPermissionId", permission),
                ("fromDate", ""),
            ],
        );
    }
    // ALL_USERS grants count only with a membership row, as hasPermission reads them
    create(
        &world,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "ALL_USERS"),
            ("userPermissionId", "H_ALL"),
            ("fromDate", ""),
        ],
    );
    create(
        &world,
        "moqui.security.CapabilityBundle",
        &[
            ("userGroupId", "H_GROUP"),
            ("appName", "Held"),
            ("description", "Held rows"),
        ],
    );
    create(
        &world,
        "moqui.security.CapabilityBundlePermission",
        &[
            ("userGroupId", "H_GROUP"),
            ("userPermissionId", "H_VIEW"),
            ("capabilityKindEnumId", "CpkView"),
        ],
    );
    let held = super::held_permissions("nobody").unwrap();
    assert_eq!(
        held,
        vec![super::HeldPermission {
            id: "H_VIEW".to_string(),
            description: "View held rows".to_string(),
            groups: vec![super::GroupRef {
                user_group_id: "H_GROUP".to_string(),
                description: "Held Group".to_string(),
            }],
            bundle: Some(super::PermissionBundle {
                user_group_id: "H_GROUP".to_string(),
                app_name: "Held".to_string(),
                description: "Held rows".to_string(),
                kind_enum_id: "CpkView".to_string(),
            }),
        }]
    );
    assert!(super::held_permissions("someone").unwrap().is_empty());
}

#[test]
fn held_authorizations_groups_the_records_and_flags_a_deny() {
    let world = world();
    let _entered = world.context.enter();
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[("userGroupId", "A_GROUP"), ("userId", "nobody"), ("fromDate", "")],
    );
    grant(&world, "A_ALLOW", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    grant(&world, "A_DENY", "A_GROUP", "test.Denied#.*", "AUTHZT_DENY", true);
    grant(&world, "A_OTHER", "SOMEONE_ELSES", SERVICE, "AUTHZT_ALLOW", false);
    let held = super::held_authorizations("nobody").unwrap();
    let ids: Vec<&str> = held.iter().map(|held| held.artifact_group_id.as_str()).collect();
    assert_eq!(ids, ["A_ALLOW", "A_DENY"]);
    assert_eq!(held[0].description, "A_ALLOW rows");
    assert!(!held[0].deny);
    assert_eq!(
        held[0].types_actions,
        vec![super::TypeAction {
            authz_type: "AUTHZT_ALLOW".to_string(),
            action: "AUTHZA_ALL".to_string(),
            user_group_id: "ALL_USERS".to_string(),
        }]
    );
    assert_eq!(
        held[0].members,
        vec![super::GroupMember {
            artifact_type: "AT_SERVICE".to_string(),
            artifact_name: SERVICE.to_string(),
            name_is_pattern: false,
            inherit_authz: false,
        }]
    );
    assert!(held[1].deny);
    assert!(held[1].members[0].name_is_pattern);
    assert_eq!(held[1].groups[0].user_group_id, "A_GROUP");
}

#[test]
fn granting_groups_names_the_allowing_groups_of_an_artifact_patterns_included() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "G_EXACT", "SOME_GROUP", SERVICE, "AUTHZT_ALLOW", false);
    grant(
        &world,
        "G_PATTERN",
        "OTHER_GROUP",
        "test\\.Withheld#.*",
        "AUTHZT_ALWAYS",
        true,
    );
    grant(&world, "G_DENY", "SOME_GROUP", SERVICE, "AUTHZT_DENY", false);
    grant(&world, "G_ELSE", "SOME_GROUP", "test.Else#Row", "AUTHZT_ALLOW", false);
    create(
        &world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", "G_VIEW"),
            ("artifactName", SERVICE),
            ("artifactTypeEnumId", "AT_SERVICE"),
            ("nameIsPattern", "N"),
        ],
    );
    create(
        &world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", "G_VIEW"),
            ("userGroupId", "SOME_GROUP"),
            ("artifactGroupId", "G_VIEW"),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_VIEW"),
        ],
    );
    let found = super::granting_groups("AT_SERVICE", SERVICE, "update").unwrap();
    let ids: Vec<&str> = found.iter().map(|group| group.artifact_group_id.as_str()).collect();
    assert_eq!(ids, ["G_EXACT", "G_PATTERN"]);
    assert_eq!(found[0].description, "G_EXACT rows");
    assert_eq!(found[1].user_groups, ["OTHER_GROUP"]);
    let ids: Vec<String> = super::granting_groups("AT_SERVICE", SERVICE, "view")
        .unwrap()
        .into_iter()
        .map(|group| group.artifact_group_id)
        .collect();
    assert_eq!(ids, ["G_EXACT", "G_PATTERN", "G_VIEW"]);
}

#[test]
fn granting_groups_marks_a_group_that_grants_only_under_a_condition() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "C_PLAIN", "SOME_GROUP", SERVICE, "AUTHZT_ALLOW", false);
    grant_by_service(&world, "C_SERVICE", "AUTHZT_ALLOW", "test.Decides#Authz");
    create(
        &world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", "C_FILTER"),
            ("artifactName", SERVICE),
            ("artifactTypeEnumId", "AT_SERVICE"),
            ("filterMap", "[orderId:'O1']"),
        ],
    );
    create(
        &world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", "C_FILTER"),
            ("userGroupId", "SOME_GROUP"),
            ("artifactGroupId", "C_FILTER"),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
    let found: Vec<(String, bool)> = super::granting_groups("AT_SERVICE", SERVICE, "all")
        .unwrap()
        .into_iter()
        .map(|group| (group.artifact_group_id, group.conditional))
        .collect();
    assert_eq!(
        found,
        [
            ("C_FILTER".to_string(), true),
            ("C_PLAIN".to_string(), false),
            ("C_SERVICE".to_string(), true),
        ]
    );
}

/// The frame's own record is not inheritable and is withheld: the frame must not fall back to the inheritable grant of
/// the frame below and hand it on to a frame above that has no grant.
#[test]
fn a_withheld_record_that_is_not_inheritable_does_not_let_an_inherited_grant_through() {
    let world = world();
    let _entered = world.context.enter();
    grant_inheritable(&world, "I_PARENT", "test.Parent#Run", true);
    grant_inheritable(&world, "I_CHILD", "test.Child#Run", false);
    session::set_user("nobody", "nobody");
    let walk = |world: &World| -> Result<(), crate::context::Error> {
        push_named(world, "test.Parent#Run")?;
        let outcome = push_named(world, "test.Child#Run").and_then(|()| {
            let grandchild = push_named(world, "test.Grandchild#Run");
            if grandchild.is_ok() {
                world.context.pop().unwrap();
            }
            world.context.pop().unwrap();
            grandchild
        });
        world.context.pop().unwrap();
        outcome
    };
    assert!(walk(&world).is_err(), "the child's own grant is not handed on");
    set_withheld(groups(&["I_CHILD"]));
    let err = walk(&world).expect_err("withheld, the child still hands nothing on");
    assert!(err.to_string().contains("test.Grandchild#Run"), "{err}");
    // the child itself is still permitted through the parent's inheritable grant
    push_named(&world, "test.Parent#Run").unwrap();
    push_named(&world, "test.Child#Run").expect("inherited from the parent");
    world.context.pop().unwrap();
    world.context.pop().unwrap();
}

#[test]
fn another_group_that_grants_the_same_artifact_still_permits() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "B_ONE", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    grant(&world, "B_TWO", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    session::set_user("nobody", "nobody");
    set_withheld(groups(&["B_ONE"]));
    push(&world).expect("the other group's record still grants");
    set_withheld(groups(&["B_ONE", "B_TWO"]));
    assert!(push(&world).is_err());
}

const AUTHZ_SERVICES: &str = r#"<services>
    <service verb="answer" noun="Deny" authenticate="false">
        <out-parameters><parameter name="authzTypeEnumId"/></out-parameters>
        <actions><set field="authzTypeEnumId" value="AUTHZT_DENY"/></actions>
    </service>
    <service verb="answer" noun="Always" authenticate="false">
        <out-parameters><parameter name="authzTypeEnumId"/></out-parameters>
        <actions><set field="authzTypeEnumId" value="AUTHZT_ALWAYS"/></actions>
    </service>
</services>"#;

fn install_authz_services(world: &World) {
    let path = world.runtime.join("authz-services.xml");
    std::fs::write(&path, AUTHZ_SERVICES).unwrap();
    let _authz = world.context.disable_authz();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

/// A withheld group's record with an authorization service counts only when the service answers deny: an allow
/// record whose service denies still denies.
#[test]
fn a_withheld_allow_whose_authorization_service_denies_still_denies() {
    let world = world();
    let _entered = world.context.enter();
    install_authz_services(&world);
    grant(&world, "S_PLAIN", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    grant_by_service(&world, "S_DENIES", "AUTHZT_ALLOW", "answer#Deny");
    session::set_user("nobody", "nobody");
    assert!(push(&world).is_err(), "the service answers deny");
    set_withheld(groups(&["S_DENIES"]));
    assert!(push(&world).is_err(), "withheld, its service's deny still counts");
}

/// ... and a withheld deny record whose service answers always-allow grants nothing.
#[test]
fn a_withheld_deny_whose_authorization_service_allows_grants_nothing() {
    let world = world();
    let _entered = world.context.enter();
    install_authz_services(&world);
    grant_by_service(&world, "S_ALWAYS", "AUTHZT_DENY", "answer#Always");
    session::set_user("nobody", "nobody");
    push(&world).expect("the service answers always-allow");
    set_withheld(groups(&["S_ALWAYS"]));
    let err = push(&world).expect_err("withheld, its service's always-allow grants nothing");
    assert!(err.to_string().contains("turned off the authorization"), "{err}");
}

#[test]
fn held_permissions_leaves_out_ended_grants_and_what_an_external_user_never_holds() {
    let world = world();
    let _entered = world.context.enter();
    // an ended membership, and an ended grant through an open one
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", "E_OLD"),
            ("userId", "inside"),
            ("fromDate", ""),
            ("thruDate", ""),
        ],
    );
    create(
        &world,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "E_OLD"),
            ("userPermissionId", "E_FROM_OLD"),
            ("fromDate", ""),
        ],
    );
    for user in ["inside", "outside"] {
        create(
            &world,
            "moqui.security.UserGroupMember",
            &[("userGroupId", "E_GROUP"), ("userId", user), ("fromDate", "")],
        );
    }
    create(
        &world,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "E_GROUP"),
            ("userPermissionId", "E_ENDED"),
            ("fromDate", ""),
            ("thruDate", ""),
        ],
    );
    for permission in ["E_HELD", "AgentUse"] {
        create(
            &world,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", "E_GROUP"),
                ("userPermissionId", permission),
                ("fromDate", ""),
            ],
        );
    }
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[("userGroupId", "E_EXTERNAL"), ("userId", "outside"), ("fromDate", "")],
    );
    create(
        &world,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "E_EXTERNAL"),
            ("userPermissionId", super::super::EXTERNAL_USER),
            ("fromDate", ""),
        ],
    );
    let ids = |user: &str| -> Vec<String> {
        super::held_permissions(user)
            .unwrap()
            .into_iter()
            .map(|held| held.id)
            .collect()
    };
    assert_eq!(ids("inside"), ["AgentUse", "E_HELD"]);
    assert_eq!(ids("outside"), ["E_HELD"], "an external user never holds AgentUse");
}

fn perms(ids: &[&str]) -> Arc<Withheld> {
    Arc::new(Withheld {
        permissions: ids.iter().map(|id| id.to_string()).collect(),
        ..Withheld::default()
    })
}

/// One public call sets the run's origin and its narrowing; an origin that carries only a narrowing is not kept as an
/// origin, and an origin without one leaves the session's narrowing alone.
#[test]
fn set_agent_origin_sets_the_narrowing_it_carries() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let origin = crate::context::AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "assist".to_string(),
        run_id: Some("R1".to_string()),
        withheld: Some(perms(&["P1"])),
    };
    world.context.set_agent_origin(Some(origin.clone()));
    assert_eq!(withheld(), Some(perms(&["P1"])));
    assert_eq!(world.context.agent_origin(), Some(origin.clone()));
    world.context.set_agent_origin(Some(crate::context::AgentOrigin {
        withheld: None,
        ..origin
    }));
    assert_eq!(
        withheld(),
        Some(perms(&["P1"])),
        "an origin without a narrowing leaves it"
    );
    world.context.set_agent_origin(Some(crate::context::AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "assist".to_string(),
        run_id: None,
        withheld: Some(Arc::new(Withheld::default())),
    }));
    assert_eq!(
        withheld(),
        Some(perms(&["P1"])),
        "an empty narrowing (a user who turned nothing off) leaves it too"
    );
    world.context.set_agent_origin(None);
    world
        .context
        .set_agent_origin(Some(crate::context::AgentOrigin::narrowing_only(perms(&["P2"]))));
    assert_eq!(withheld(), Some(perms(&["P2"])));
    assert_eq!(
        world.context.agent_origin(),
        None,
        "a narrowing alone is no agent's origin"
    );
}

#[test]
fn a_scoped_narrowing_is_put_back_when_its_guard_drops() {
    let world = world();
    let _entered = world.context.enter();
    grant(&world, "SC_ALLOW", "ALL_USERS", SERVICE, "AUTHZT_ALLOW", false);
    session::set_user("nobody", "nobody");
    set_withheld(groups(&["SC_ALLOW"]));
    assert!(push(&world).is_err());
    {
        let _lifted = super::scoped_withheld(None);
        assert!(withheld().is_none());
        push(&world).expect("the full authority for the scope");
    }
    assert_eq!(withheld(), groups(&["SC_ALLOW"]), "put back");
    assert!(push(&world).is_err(), "and narrowed again");
}

/// The narrowed decision and its shadow part at an inherited always-allow. A deny only the shadow met, on a frame that
/// needs no authorization, must still stop a plain allow above it, as it would without the narrowing, and the refused
/// use leaves its failure row.
#[test]
fn a_deny_only_the_shadow_met_stops_an_allow_above_it() {
    let world = world();
    let _entered = world.context.enter();
    // the user's own group sorts before ALL_USERS, so its record is read first
    create(
        &world,
        "moqui.security.UserGroupMember",
        &[("userGroupId", "AA_FIRST"), ("userId", "nobody"), ("fromDate", "")],
    );
    let record = |id: &str, group: &str, artifact: &str, authz_type: &str, action: &str| {
        create(
            &world,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", id),
                ("artifactName", artifact),
                ("artifactTypeEnumId", "AT_SERVICE"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            &world,
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", id),
                ("userGroupId", group),
                ("artifactGroupId", id),
                ("authzTypeEnumId", authz_type),
                ("authzActionEnumId", action),
            ],
        );
    };
    // A: always-allow for view through a withheld group (read first), for all through another
    record("D_VIEW", "AA_FIRST", "test.A#Run", "AUTHZT_ALWAYS", "AUTHZA_VIEW");
    record("D_ALL", "ALL_USERS", "test.A#Run", "AUTHZT_ALWAYS", "AUTHZA_ALL");
    // B: a deny; C: a plain allow
    record("D_DENY", "ALL_USERS", "test.B#Run", "AUTHZT_DENY", "AUTHZA_ALL");
    record("D_ALLOW", "ALL_USERS", "test.C#Run", "AUTHZT_ALLOW", "AUTHZA_ALL");
    session::set_user("nobody", "nobody");
    let walk = |world: &World| -> Result<(), crate::context::Error> {
        let push = |name: &str, action: &str, authz: Authz| {
            world
                .context
                .push_checked("AT_SERVICE", name, action, authz, Tarpit::Skip, None)
        };
        push("test.A#Run", "view", Authz::Required)?;
        let outcome = push("test.B#Run", "update", Authz::NotRequired).and_then(|()| {
            let c = push("test.C#Run", "update", Authz::Required);
            if c.is_ok() {
                world.context.pop().unwrap();
            }
            world.context.pop().unwrap();
            c
        });
        world.context.pop().unwrap();
        outcome
    };
    let failures = |world: &World| {
        let _guard = world.context.disable_authz();
        world
            .facade
            .find("moqui.security.ArtifactAuthzFailure")
            .unwrap()
            .eq("artifactName", Value::string("test.C#Run"))
            .count()
            .unwrap()
    };
    assert!(walk(&world).is_err(), "un-narrowed, B's deny stops C's allow");
    assert_eq!(failures(&world), 1);
    set_withheld(groups(&["D_VIEW"]));
    assert!(walk(&world).is_err(), "narrowed, the shadow's deny on B still stops it");
    assert_eq!(
        failures(&world),
        2,
        "the refused use is recorded as without the narrowing"
    );
}

/// Rules run later restore the frame they were registered under, its decision without the narrowing with it.
#[test]
fn registered_authorization_keeps_the_unnarrowed_frame() {
    let shadow = super::super::AuthInfo {
        user_id: "nobody".to_string(),
        authz_type: Some("AUTHZT_ALLOW".to_string()),
        action: Some("AUTHZA_VIEW".to_string()),
        inheritable: false,
        granted: Some(true),
        ..Default::default()
    };
    let registered = super::super::RegisteredAuthz {
        top: Some(super::super::AuthInfo {
            user_id: "nobody".to_string(),
            authz_type: Some("AUTHZT_ALWAYS".to_string()),
            action: Some("AUTHZA_ALL".to_string()),
            inheritable: true,
            granted: Some(true),
            unnarrowed: Some(Box::new(shadow)),
            ..Default::default()
        }),
        ancestor_deny: false,
        disabled: false,
    };
    let json = registered.to_json();
    let back = super::super::RegisteredAuthz::from_json(Some(&json));
    assert_eq!(back.to_json(), json);
    let top = back.top.unwrap();
    let shadow = top.unnarrowed.expect("the shadow is kept");
    assert_eq!(shadow.action.as_deref(), Some("AUTHZA_VIEW"));
    assert!(!shadow.inheritable);
    assert!(top.inheritable);
}

const COUNTED_SERVICE: &str = r#"<services>
    <service verb="answer" noun="Counted" authenticate="false">
        <out-parameters><parameter name="authzTypeEnumId"/></out-parameters>
        <actions>
            <script>
                const count = ec.entity.find("moqui.test.TestEntity").count();
                ec.entity.makeValue("moqui.test.TestEntity").set("testId", "COUNTED_" + count).create();
            </script>
            <set field="authzTypeEnumId" value="AUTHZT_ALLOW"/>
        </actions>
    </service>
</services>"#;

/// In a narrowed session the decision and its shadow share an authorization service's answer: it runs once a frame.
#[test]
fn an_authorization_service_runs_once_for_a_narrowed_frame() {
    let world = world();
    let _entered = world.context.enter();
    let path = world.runtime.join("counted-services.xml");
    std::fs::write(&path, COUNTED_SERVICE).unwrap();
    {
        let _authz = world.context.disable_authz();
        let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    grant_by_service(&world, "N_COUNTED", "AUTHZT_ALLOW", "answer#Counted");
    grant(&world, "N_OTHER", "ALL_USERS", "test.Other#Run", "AUTHZT_ALLOW", false);
    session::set_user("nobody", "nobody");
    set_withheld(groups(&["N_OTHER"]));
    push(&world).expect("the service allows");
    let _guard = world.context.disable_authz();
    let calls = world.facade.find("moqui.test.TestEntity").unwrap().count().unwrap();
    assert_eq!(calls, 1, "the service ran once");
}

/// `ec.user.isPermissionWithheld(id)`: whether the session's user turned the permission off for agents in this
/// narrowed session (`permission_withheld` for the session's user), so a screen can say why it hides an action the user
/// holds. False outside a narrowing, for a permission not withheld, and for one that restricts, which is never withheld.
#[test]
fn the_script_reads_whether_the_sessions_user_withheld_a_permission() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let withheld = |id: &str| crate::script::eval_value(&format!("ec.user.isPermissionWithheld('{id}')")).unwrap();
    assert_eq!(withheld("W_PERM"), Value::Bool(false), "no narrowing");
    set_withheld(Some(perms(&["W_PERM", super::super::EXTERNAL_USER])));
    assert_eq!(withheld("W_PERM"), Value::Bool(true));
    assert_eq!(withheld("OTHER_PERM"), Value::Bool(false));
    assert_eq!(
        withheld(super::super::EXTERNAL_USER),
        Value::Bool(false),
        "a permission that restricts"
    );
    set_withheld(None);
    assert_eq!(withheld("W_PERM"), Value::Bool(false));
}

/// `ec.user.agentAtWork`: whose agent's work a context does, by its run's origin or by the narrowing alone. A person who
/// signed in by an access token, which narrows too, works for no agent.
#[test]
fn the_script_reads_whose_agent_is_at_work() {
    let world = world();
    let _entered = world.context.enter();
    session::set_user("nobody", "nobody");
    let at_work = || crate::script::eval_value("ec.user.agentAtWork").unwrap();
    assert_eq!(at_work(), Value::Null, "a person");
    super::set_credential_floor("git");
    assert_eq!(at_work(), Value::Null, "a person with an access token");
    // and so the work their request starts, on a worker's context
    let carried = crate::service::pool::current_origin().expect("the token's scope goes with it");
    {
        let worker = world.context.factory().new_context();
        let _worker = worker.enter();
        session::set_user("nobody", "nobody");
        worker.set_agent_origin(Some(carried));
        assert!(withheld().is_some_and(|held| held.permissions.contains("CONF_EDIT")));
        assert_eq!(at_work(), Value::Null, "the work of a person with an access token");
    }
    set_withheld(Some(perms(&["W_PERM"])));
    assert_eq!(
        at_work(),
        Value::string("_NA_"),
        "narrowed for an agent that is not named"
    );
    world.context.set_agent_origin(Some(crate::context::AgentOrigin {
        agent_id: "assist".to_string(),
        run_id: None,
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    }));
    assert_eq!(at_work(), Value::string("assist"));
}

/// `ec.user.withheldArtifactGroupIds()`: the artifact groups the session's user turned off for agents in this narrowed
/// session, in id order, for an app that reads the authorization records itself (mr-boss's AppAccess.js) to leave out
/// their allow and always-allow records as the framework does. Empty outside a narrowing and with no user.
#[test]
fn the_script_reads_the_withheld_artifact_groups() {
    let world = world();
    let _entered = world.context.enter();
    let ids = || crate::script::eval_value("ec.user.withheldArtifactGroupIds()").unwrap();
    assert_eq!(ids(), Value::List(Vec::new()), "no user");
    session::set_user("nobody", "nobody");
    assert_eq!(ids(), Value::List(Vec::new()), "no narrowing");
    set_withheld(groups(&["N_SECOND", "N_FIRST"]));
    assert_eq!(
        ids(),
        Value::List(vec![Value::string("N_FIRST"), Value::string("N_SECOND")])
    );
    set_withheld(Some(perms(&["W_PERM"])));
    assert_eq!(ids(), Value::List(Vec::new()), "a permission only");
    set_withheld(None);
    assert_eq!(ids(), Value::List(Vec::new()));
}
