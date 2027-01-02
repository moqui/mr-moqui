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

//! Who changes an environment and what its instances are made from: anyone with INSTANCE_ADMIN while it names no approver
//! group, then its members, two of them for a change that lets more happen with fewer people.

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::json;

use super::{create, field_of, load, login, setup};
use crate::common::{ENVIRONMENT, ENVIRONMENT_CHANGE, HOST, IMAGE};

const SERVICES: &str = "org.moqui.dev.InstanceServices.";

/// Calls an instance service as the signed-in user: its answer, or its errors.
fn call(name: &str, fields: &[(&str, &str)]) -> Result<BTreeMap<String, String>, String> {
    let parameters: BTreeMap<String, Value> = fields
        .iter()
        .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
        .collect();
    crate::lifecycle::call(&format!("{SERVICES}{name}"), &parameters)
        .map(|out| {
            out.into_iter()
                .map(|(name, value)| (name, to_plain_string(&value)))
                .collect()
        })
        .map_err(|err| err.message().to_string())
}

fn environment(facade: &EntityFacade, name: &str) -> String {
    field_of(facade, ENVIRONMENT, "environmentId", "prod", name)
}

/// Accounts with INSTANCE_ADMIN, of which `members` are in the group `group`.
fn admins(facade: &EntityFacade, group: &str, users: &[&str], members: &[&str]) {
    let admins = format!("{group}_ADMINS");
    for id in [group, admins.as_str()] {
        create(facade, "moqui.security.UserGroup", json!({ "userGroupId": id }));
    }
    create(
        facade,
        "moqui.security.UserGroupPermission",
        json!({ "userGroupId": admins, "userPermissionId": "INSTANCE_ADMIN", "fromDate": 0 }),
    );
    let join = |group: &str, user: &str| {
        create(
            facade,
            "moqui.security.UserGroupMember",
            json!({ "userGroupId": group, "userId": user, "fromDate": 0 }),
        );
    };
    for user in users {
        create(
            facade,
            "moqui.security.UserAccount",
            json!({ "userId": user, "username": user }),
        );
        join(&admins, user);
    }
    for user in members {
        join(group, user);
    }
}

#[test]
fn an_environment_with_an_approver_group_is_its_members_to_change_and_two_loosen_it() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    admins(&facade, "PROD_OPS", &["ann", "bob", "eve"], &["ann", "bob"]);
    // the first set-up, with no group yet, is any instance administrator's
    login("eve");
    call(
        "store#InstanceEnvironment",
        &[("environmentId", "prod"), ("environmentTypeEnumId", "IetProduction")],
    )
    .unwrap();
    call(
        "store#InstanceEnvironment",
        &[
            ("environmentId", "prod"),
            ("approverUserGroupId", "PROD_OPS"),
            ("requiredPipeline", "release"),
            ("unsealPolicyEnumId", "IupApproval"),
        ],
    )
    .unwrap();
    // from then on it is its group's: its row, and what its instances are made on
    let refused = call(
        "store#InstanceEnvironment",
        &[("environmentId", "prod"), ("environmentName", "Mine")],
    )
    .unwrap_err();
    assert!(refused.contains("notEnvironmentMember"), "{refused}");
    let refused = call(
        "store#InstanceCluster",
        &[("clusterId", "web"), ("environmentId", "prod")],
    )
    .unwrap_err();
    assert!(refused.contains("notEnvironmentMember"), "{refused}");

    // a member alone changes what does not loosen it, and what it already is
    login("ann");
    let stored = call(
        "store#InstanceEnvironment",
        &[
            ("environmentId", "prod"),
            ("environmentName", "Production"),
            ("singlePersonDeploy", "N"),
            ("approverUserGroupId", "PROD_OPS"),
        ],
    )
    .unwrap();
    assert!(!stored.contains_key("environmentChangeId"), "{stored:?}");
    assert_eq!(environment(&facade, "environmentName"), "Production");

    // one that loosens it waits, whole, for another member
    let asked = call(
        "store#InstanceEnvironment",
        &[
            ("environmentId", "prod"),
            ("environmentName", "Production site"),
            ("singlePersonDeploy", "Y"),
            ("unsealPolicyEnumId", "IupAutomatic"),
        ],
    )
    .unwrap();
    let change = asked["environmentChangeId"].as_str();
    assert_eq!(environment(&facade, "singlePersonDeploy"), "N");
    assert_eq!(environment(&facade, "environmentName"), "Production");
    let refused = call("approve#InstanceEnvironmentChange", &[("environmentChangeId", change)]).unwrap_err();
    assert!(refused.contains("selfApproval"), "{refused}");
    login("eve");
    let refused = call("approve#InstanceEnvironmentChange", &[("environmentChangeId", change)]).unwrap_err();
    assert!(refused.contains("notEnvironmentMember"), "{refused}");
    login("bob");
    call("approve#InstanceEnvironmentChange", &[("environmentChangeId", change)]).unwrap();
    assert_eq!(environment(&facade, "singlePersonDeploy"), "Y");
    assert_eq!(environment(&facade, "unsealPolicyEnumId"), "IupAutomatic");
    assert_eq!(environment(&facade, "environmentName"), "Production site");
    // once
    let refused = call("approve#InstanceEnvironmentChange", &[("environmentChangeId", change)]).unwrap_err();
    assert!(refused.contains("does not wait"), "{refused}");

    // a change of an environment that was changed since is asked for again; its asker cancels it
    let asked = call(
        "store#InstanceEnvironment",
        &[("environmentId", "prod"), ("requiredPipeline", "quick")],
    )
    .unwrap();
    let change = asked["environmentChangeId"].as_str();
    super::sys(|| {
        let mut row = crate::common::one(&facade, ENVIRONMENT, "environmentId", "prod")
            .unwrap()
            .unwrap();
        row.set("requiredPipeline", Value::string("nightly"));
        row.update(&facade).unwrap();
    });
    login("ann");
    let refused = call("approve#InstanceEnvironmentChange", &[("environmentChangeId", change)]).unwrap_err();
    assert!(refused.contains("was changed since"), "{refused}");
    login("bob");
    call("cancel#InstanceEnvironmentChange", &[("environmentChangeId", change)]).unwrap();
    assert_eq!(environment(&facade, "requiredPipeline"), "nightly");

    // a time limit of the leases, or a shorter one, is a member's to set; a longer one, or none, waits
    for (minutes, waits) in [("60", false), ("30", false), ("90", true), ("", true)] {
        let stored = call(
            "store#InstanceEnvironment",
            &[("environmentId", "prod"), ("leaseLimitMinutes", minutes)],
        )
        .unwrap();
        assert_eq!(stored.contains_key("environmentChangeId"), waits, "{minutes:?}");
    }
    assert_eq!(environment(&facade, "leaseLimitMinutes"), "30");
}

#[test]
fn the_only_member_of_an_approver_group_has_nobody_to_ask() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    // the other's account is closed
    admins(&facade, "SOLO_OPS", &["ann", "old"], &["ann", "old"]);
    close(&facade, "old");
    login("ann");
    for fields in [
        [("environmentId", "prod"), ("approverUserGroupId", "SOLO_OPS")],
        [("environmentId", "prod"), ("singlePersonDeploy", "Y")],
    ] {
        call("store#InstanceEnvironment", &fields).unwrap();
    }
    assert_eq!(environment(&facade, "singlePersonDeploy"), "Y");
}

/// Closes the account of `user`.
fn close(facade: &EntityFacade, user: &str) {
    super::sys(|| {
        let mut account = crate::common::one(facade, "moqui.security.UserAccount", "userId", user)
            .unwrap()
            .unwrap();
        account.set("disabled", Value::string("Y"));
        account.update(facade).unwrap();
    });
}

/// An approver group is there and has a member who could act, a recovery group one who could hold a share; when nobody
/// in the approver group is left to, a member of ADMIN puts it right, and nobody of ADMIN before.
#[test]
fn an_approver_group_has_a_member_who_can_act_and_an_admin_puts_right_one_with_none_left() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    admins(&facade, "LEFT_OPS", &["ann", "eve", "adm"], &["ann"]);
    for group in ["EMPTY_OPS", "ADMIN"] {
        create(&facade, "moqui.security.UserGroup", json!({ "userGroupId": group }));
    }
    for (group, user) in [("ADMIN", "adm"), ("PLAIN_OPS", "plain")] {
        create(
            &facade,
            "moqui.security.UserGroupMember",
            json!({ "userGroupId": group, "userId": user, "fromDate": 0 }),
        );
    }
    create(
        &facade,
        "moqui.security.UserGroup",
        json!({ "userGroupId": "PLAIN_OPS" }),
    );
    create(
        &facade,
        "moqui.security.UserAccount",
        json!({ "userId": "plain", "username": "plain" }),
    );
    let store =
        |name: &str, group: &str| call("store#InstanceEnvironment", &[("environmentId", "prod"), (name, group)]);
    login("ann");
    for (name, group, reason) in [
        ("approverUserGroupId", "NO_OPS", "noGroup"),
        ("approverUserGroupId", "EMPTY_OPS", "noApprover"),
        ("approverUserGroupId", "PLAIN_OPS", "noApprover"),
        ("recoveryUserGroupId", "NO_OPS", "noGroup"),
        ("recoveryUserGroupId", "EMPTY_OPS", "noHolder"),
    ] {
        let refused = store(name, group).unwrap_err();
        assert!(refused.contains(reason), "{group}: {refused}");
    }
    store("recoveryUserGroupId", "PLAIN_OPS").unwrap();
    store("approverUserGroupId", "LEFT_OPS").unwrap();

    login("adm");
    let refused = store("approverUserGroupId", "LEFT_OPS_ADMINS").unwrap_err();
    assert!(refused.contains("notEnvironmentMember"), "{refused}");
    close(&facade, "ann");
    login("eve");
    let refused = store("approverUserGroupId", "LEFT_OPS_ADMINS").unwrap_err();
    assert!(refused.contains("notEnvironmentMember"), "{refused}");
    login("adm");
    // another group with somebody who can act, and nothing else
    for fields in [
        &[("environmentId", "prod"), ("machineAccess", "Y")][..],
        &[("environmentId", "prod"), ("approverUserGroupId", "")],
        &[
            ("environmentId", "prod"),
            ("approverUserGroupId", "LEFT_OPS_ADMINS"),
            ("singlePersonDeploy", "Y"),
        ],
    ] {
        let refused = call("store#InstanceEnvironment", fields).unwrap_err();
        assert!(refused.contains("approverGroupOnly"), "{refused}");
    }
    let refused = store("approverUserGroupId", "PLAIN_OPS").unwrap_err();
    assert!(refused.contains("noApprover"), "{refused}");
    store("approverUserGroupId", "LEFT_OPS_ADMINS").unwrap();
    let kept = |name: &str| field_of(&facade, ENVIRONMENT_CHANGE, "environmentId", "prod", name);
    assert_eq!(
        (kept("statusId"), kept("requestedByUserId"), kept("decidedByUserId")),
        (crate::actions::DONE.into(), "adm".into(), "adm".into())
    );
    assert!(kept("changeText").contains("LEFT_OPS_ADMINS") && kept("reasonText").contains("nobody in group LEFT_OPS"));
    assert_eq!(environment(&facade, "approverUserGroupId"), "LEFT_OPS_ADMINS");

    // the unseal method and the recovery holders are changed by two; a pause of its rollouts by no form
    for (name, value) in [("unsealMethod", "shamir"), ("recoveryUserGroupId", "LEFT_OPS_ADMINS")] {
        assert!(
            store(name, value).unwrap().contains_key("environmentChangeId"),
            "{name}"
        );
    }
    assert_eq!(environment(&facade, "recoveryUserGroupId"), "PLAIN_OPS");
}

/// What an image was built from is of the image its row names: another name empties it.
#[test]
fn an_image_that_is_named_anew_was_built_from_nothing_known() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    admins(&facade, "IMAGE_OPS", &["ann"], &[]);
    create(
        &facade,
        IMAGE,
        json!({ "instanceImageId": "Built", "instanceKindId": "mr-moqui", "imageName": "example/app:1",
                "sourceRepositoryId": "site", "sourceRevision": "abc" }),
    );
    let of = |name: &str| field_of(&facade, IMAGE, "instanceImageId", "Built", name);
    login("ann");
    let store = |fields: &[(&str, &str)]| {
        call(
            "store#InstanceImage",
            &[&[("instanceImageId", "Built")], fields].concat(),
        )
    };
    store(&[("imageName", "example/app:1"), ("registryLogin", "Y")]).unwrap();
    assert_eq!(
        (of("sourceRepositoryId"), of("sourceRevision")),
        ("site".into(), "abc".into())
    );
    store(&[("imageName", "example/app:2")]).unwrap();
    assert_eq!(
        (of("sourceRepositoryId"), of("sourceRevision")),
        (String::new(), String::new())
    );
}

#[test]
fn a_shared_host_or_image_is_changed_by_members_of_each_environment_that_uses_it() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    admins(&facade, "HOST_OPS", &["ann", "eve"], &["ann"]);
    create(
        &facade,
        ENVIRONMENT,
        json!({ "environmentId": "prod", "approverUserGroupId": "HOST_OPS", "vaultId": "a-vault" }),
    );
    let instance = [
        ("instanceImageId", "Postgres18"),
        ("instanceHostId", "LocalDocker"),
        ("environmentId", "prod"),
        ("instanceName", "pg-prod"),
    ];
    login("eve");
    let refused = call("create#AppInstance", &instance).unwrap_err();
    assert!(refused.contains("notEnvironmentMember"), "{refused}");
    // nothing of the environment is on the host yet
    call(
        "store#InstanceHost",
        &[("instanceHostId", "LocalDocker"), ("adminPort", "2376")],
    )
    .unwrap();
    login("ann");
    call("create#AppInstance", &instance).unwrap();
    login("eve");
    for (service, fields) in [
        (
            "store#InstanceHost",
            [("instanceHostId", "LocalDocker"), ("adminPort", "2377")],
        ),
        (
            "store#InstanceImage",
            [("instanceImageId", "Postgres18"), ("imageName", "postgres:18.1")],
        ),
    ] {
        let refused = call(service, &fields).unwrap_err();
        assert!(refused.contains("notEnvironmentMember"), "{refused}");
    }
    assert_eq!(
        field_of(&facade, HOST, "instanceHostId", "LocalDocker", "adminPort"),
        "2376"
    );
    login("ann");
    call(
        "store#InstanceImage",
        &[("instanceImageId", "Postgres18"), ("imageName", "postgres:18.1")],
    )
    .unwrap();
    assert_eq!(
        field_of(&facade, IMAGE, "instanceImageId", "Postgres18", "imageName"),
        "postgres:18.1"
    );
}

#[test]
fn an_unseal_policy_is_one_of_the_two() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    admins(&facade, "POLICY_OPS", &["ann"], &[]);
    login("ann");
    let refused = call(
        "store#InstanceEnvironment",
        &[("environmentId", "prod"), ("unsealPolicyEnumId", "IetDemo")],
    )
    .unwrap_err();
    assert!(refused.contains("is not an unseal policy"), "{refused}");
    call(
        "store#InstanceEnvironment",
        &[("environmentId", "prod"), ("unsealPolicyEnumId", "IupApproval")],
    )
    .unwrap();
    assert!(crate::environments::unseals_alone("") && crate::environments::unseals_alone("IupAutomatic"));
    assert!(!crate::environments::unseals_alone("IupApproval") && !crate::environments::unseals_alone("other"));
}
