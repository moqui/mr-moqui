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
use crate::common::{ENVIRONMENT, HOST, IMAGE};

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
}

#[test]
fn the_only_member_of_an_approver_group_has_nobody_to_ask() {
    let (ctx, facade) = setup();
    let _guard = ctx.enter();
    load(&facade, "InstanceTypeData.xml");
    admins(&facade, "SOLO_OPS", &["ann"], &["ann"]);
    login("ann");
    for fields in [
        [("environmentId", "prod"), ("approverUserGroupId", "SOLO_OPS")],
        [("environmentId", "prod"), ("singlePersonDeploy", "Y")],
    ] {
        call("store#InstanceEnvironment", &fields).unwrap();
    }
    assert_eq!(environment(&facade, "singlePersonDeploy"), "Y");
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
