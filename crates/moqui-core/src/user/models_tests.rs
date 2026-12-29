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

use super::super::session;
use super::*;
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::user::{stamp_value, user_has_permission, EXTERNAL_USER};

const ACCOUNT: &str = "moqui.security.UserAccount";

fn open_ctx() -> (ExecutionContext, EntityFacade) {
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

fn update(facade: &EntityFacade, entity: &str, key: &[(&str, &str)], fields: &[(&str, Value)]) {
    let mut find = facade.find(entity).unwrap();
    for (name, value) in key {
        find = find.eq(name, Value::string(*value));
    }
    let mut value = find.one().unwrap().expect("the row");
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value.update(facade).unwrap();
}

fn account(facade: &EntityFacade, user_id: &str) {
    row(
        facade,
        ACCOUNT,
        &[("userId", Value::string(user_id)), ("username", Value::string(user_id))],
    );
}

fn join(facade: &EntityFacade, user_id: &str, group: &str) {
    row(
        facade,
        GROUP_MEMBER,
        &[
            ("userGroupId", Value::string(group)),
            ("userId", Value::string(user_id)),
            ("fromDate", stamp_value(0)),
        ],
    );
}

fn grant(facade: &EntityFacade, group: &str, permission: &str) {
    row(
        facade,
        GROUP_PERMISSION,
        &[
            ("userGroupId", Value::string(group)),
            ("userPermissionId", Value::string(permission)),
            ("fromDate", stamp_value(0)),
        ],
    );
}

/// A guarded account has nothing of the models and no agent around it, whatever another group grants; another member of that
/// group has both, and an external user is told apart from it.
#[test]
fn the_models_are_refused_to_a_guarded_account_and_kept_from_around_it() {
    let (ctx, facade) = open_ctx();
    let _entered = ctx.enter();
    for user in ["sam", "carol", "guest"] {
        account(&facade, user);
        join(&facade, user, "FAMILY");
    }
    join(&facade, "sam", "CHILDREN");
    join(&facade, "guest", "GUESTS");
    account(&facade, "both");
    join(&facade, "both", "CHILDREN");
    join(&facade, "both", "GUESTS");
    grant(&facade, "FAMILY", "AgentUse");
    grant(&facade, "FAMILY", "OTHER_VIEW");
    grant(&facade, "CHILDREN", GUARDED_ACCOUNT);
    grant(&facade, "GUESTS", EXTERNAL_USER);

    for asked in [
        ModelUse::Agent,
        ModelUse::Text,
        ModelUse::Embedding,
        ModelUse::SpeechToText,
        ModelUse::ReadAloud,
        ModelUse::Picture,
    ] {
        assert!(models_refused("sam", asked), "{asked:?}");
        assert!(models_refused("guest", asked), "{asked:?}");
        assert!(!models_refused("carol", asked), "{asked:?}");
    }
    assert!(!user_has_permission("sam", "AgentUse").unwrap());
    assert!(user_has_permission("carol", "AgentUse").unwrap());
    assert!(user_has_permission("sam", "OTHER_VIEW").unwrap());
    assert!(user_has_permission("sam", GUARDED_ACCOUNT).unwrap());

    // a guarded account is one of the organization's own people
    assert!(is_guarded_user("sam") && !is_external_user("sam"));
    assert!(!is_guarded_user("guest") && !is_guarded_user("carol") && !is_guarded_user(""));
    assert_eq!(agents_kept_from("sam"), Some(KeptFrom::Guarded));
    assert_eq!(agents_kept_from("guest"), Some(KeptFrom::Outside));
    assert_eq!(agents_kept_from("both"), Some(KeptFrom::Guarded));
    assert_eq!(agents_kept_from("carol"), None);
    assert!(no_models_around("sam") && !no_models_around("guest") && !no_models_around("carol"));

    // on the clock, as EXTERNAL_USER is, whatever time the code of a request has set
    ctx.set_effective_time(Some(-1000));
    assert!(is_guarded_user("sam"));
    ctx.set_effective_time(None);
    session::reset_session();
}

/// What is allowed around a guarded account is its row's to say, and gives it nothing of the models itself: the starting values
/// with no row, nothing more than those with a disabled one, and nothing at all when it cannot be read.
#[test]
fn a_guarded_accounts_policy_says_what_is_around_it_and_allowed_to_it() {
    let (ctx, facade) = open_ctx();
    let entered = ctx.enter();
    for user in ["sam", "carol"] {
        account(&facade, user);
    }
    join(&facade, "sam", "CHILDREN");
    grant(&facade, "CHILDREN", GUARDED_ACCOUNT);
    let start = account_policy("sam");
    assert_eq!(start, AccountPolicy::START);
    assert!(start.outside_sites && !start.links);

    let yes = || Value::string("Y");
    row(
        &facade,
        ACCOUNT_POLICY,
        &[("userId", Value::string("sam")), ("allowAgentsAround", yes())],
    );
    assert!(!no_models_around("sam"), "allowed around them");
    assert_eq!(agents_kept_from("sam"), None);
    assert!(
        is_guarded_user("sam") && models_refused("sam", ModelUse::Text),
        "none of their own"
    );

    let sam = [("userId", "sam")];
    let policy_with = |fields: &[(&str, Value)]| {
        update(&facade, ACCOUNT_POLICY, &sam, fields);
        account_policy("sam")
    };
    let all = policy_with(&[
        ("allowLinks", yes()),
        ("allowOutsideMail", yes()),
        ("allowOutsideCalls", yes()),
    ]);
    assert!(all.links && all.outside_sites && all.outside_mail && all.outside_calls && all.agents_around);
    assert_eq!(policy_with(&[("disabled", yes())]), AccountPolicy::START);
    assert_eq!(
        policy_with(&[("allowOutsideSites", Value::string("N"))]),
        AccountPolicy::NOTHING,
        "what a disabled row turned off stays off"
    );
    assert!(no_models_around("sam"));

    // nothing to read it with
    policy_with(&[("disabled", Value::string("N"))]);
    assert!(!no_models_around("sam"));
    drop(entered);
    assert_eq!(account_policy("sam"), AccountPolicy::NOTHING);
    session::reset_session();
}

/// Only an account from outside with the permission may ask what is answered from published articles, and everything else of
/// the models stays refused to it.
#[test]
fn only_an_account_from_outside_with_the_permission_may_ask() {
    let (ctx, facade) = open_ctx();
    let _entered = ctx.enter();
    for (user, groups) in [
        ("visitor", vec!["GUESTS", "ASKERS"]),
        ("guest", vec!["GUESTS"]),
        ("staff", vec!["ASKERS"]),
        ("child", vec!["GUESTS", "ASKERS", "CHILDREN"]),
    ] {
        account(&facade, user);
        for group in groups {
            join(&facade, user, group);
        }
    }
    grant(&facade, "GUESTS", EXTERNAL_USER);
    grant(&facade, "ASKERS", ASK_OUTSIDE);
    grant(&facade, "CHILDREN", GUARDED_ACCOUNT);

    assert!(outside_answer_allowed("visitor"));
    assert!(!outside_answer_allowed("guest"), "outside, without the permission");
    assert!(!outside_answer_allowed("staff"), "not from outside");
    assert!(!outside_answer_allowed("child"), "a guarded account");
    assert!(!outside_answer_allowed(""), "nobody");
    // the permission is one that such an account can hold, and it opens nothing else
    assert!(user_has_permission("visitor", ASK_OUTSIDE).unwrap());
    for asked in [ModelUse::Agent, ModelUse::Text, ModelUse::Embedding, ModelUse::Picture] {
        assert!(models_refused("visitor", asked), "{asked:?}");
    }

    let membership = [("userGroupId", "ASKERS"), ("userId", "visitor")];
    update(&facade, GROUP_MEMBER, &membership, &[("thruDate", stamp_value(1))]);
    assert!(!outside_answer_allowed("visitor"), "no longer in the group");
    session::reset_session();
}

/// Grants that cannot be read allow nothing, though they count as an account from outside everywhere else.
#[test]
fn grants_that_cannot_be_read_let_nobody_ask() {
    session::reset_session();
    // no database at all
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    assert!(
        is_external_user("visitor"),
        "what cannot be read counts as from outside"
    );
    assert!(!outside_answer_allowed("visitor"));
    session::reset_session();
}

/// No text goes to an outside embedding model while an open account is guarded; each change of a grant, a membership or the
/// account counts from the next question.
#[test]
fn outside_embedding_is_refused_while_an_open_account_is_guarded() {
    let (ctx, facade) = open_ctx();
    let _entered = ctx.enter();
    account(&facade, "sam");
    account(&facade, "carol");
    join(&facade, "carol", "FAMILY");
    assert!(!outside_embedding_refused(&facade), "no grant");
    grant(&facade, "CHILDREN", GUARDED_ACCOUNT);
    assert!(
        !outside_embedding_refused(&facade),
        "a grant to a group with nobody in it"
    );
    join(&facade, "sam", "CHILDREN");
    assert!(outside_embedding_refused(&facade));

    let sam = [("userId", "sam")];
    // locked for a while after failed sign-ins: still an account in use
    update(
        &facade,
        ACCOUNT,
        &sam,
        &[("disabled", Value::string("Y")), ("disabledDateTime", now_value())],
    );
    assert!(outside_embedding_refused(&facade), "a lock that expires");
    update(&facade, ACCOUNT, &sam, &[("disabledDateTime", Value::Null)]);
    assert!(!outside_embedding_refused(&facade), "closed for good");
    update(&facade, ACCOUNT, &sam, &[("disabled", Value::string("N"))]);
    assert!(outside_embedding_refused(&facade), "open again");

    let membership = [("userGroupId", "CHILDREN"), ("userId", "sam")];
    update(&facade, GROUP_MEMBER, &membership, &[("thruDate", stamp_value(1))]);
    assert!(!outside_embedding_refused(&facade), "no longer in the group");
    session::reset_session();
}
