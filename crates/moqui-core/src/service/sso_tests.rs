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

use moqui_lib::object::Value;

use super::{
    active_members, call, field, logout, map_fields, session_attribute, set_session_attribute, sync_account, ACCOUNT,
    FLOW_ID,
};
use crate::context::ExecutionContextFactory;
use crate::entity::{EntityFacade, EntityValue};
use crate::service::eca_rules;
use crate::sso::SsoProfile;

fn entered() -> (EntityFacade, crate::context::ExecutionContext) {
    let facade = crate::testing::open();
    let context = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    context.factory().set_entity(facade.clone());
    (facade, context)
}

fn seed(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) -> EntityValue {
    let mut row = facade.make_value(entity).expect("make");
    for (name, value) in fields {
        row.set(*name, value.clone());
    }
    row.create(facade).expect("create");
    row
}

#[test]
fn roles_fall_back_to_the_roles_claim() {
    let mut given = profile("u", "u", &["a"]);
    given.attributes.insert("roles".to_string(), Value::string("x, y"));
    assert_eq!(super::profile_roles(&given).into_iter().collect::<Vec<_>>(), ["a"]);
    given.roles.clear();
    assert_eq!(super::profile_roles(&given).into_iter().collect::<Vec<_>>(), ["x", "y"]);
    given
        .attributes
        .insert("roles".to_string(), Value::List(vec![Value::string("z")]));
    assert_eq!(super::profile_roles(&given).into_iter().collect::<Vec<_>>(), ["z"]);
}

fn profile(id: &str, username: &str, roles: &[&str]) -> SsoProfile {
    let mut attributes = BTreeMap::new();
    attributes.insert("name".to_string(), Value::string("New Name"));
    // the provider's verified address, which the flow's rule links an existing account by
    attributes.insert("email".to_string(), Value::string(format!("{username}@example.com")));
    attributes.insert("email_verified".to_string(), Value::Bool(true));
    SsoProfile {
        id: id.to_string(),
        username: Some(username.to_string()),
        attributes,
        roles: roles.iter().map(|role| (*role).to_string()).collect(),
        id_token: None,
        user_info_url: None,
    }
}

fn account(facade: &EntityFacade, user_id: &str) -> EntityValue {
    facade
        .find(ACCOUNT)
        .unwrap()
        .disable_authz()
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap()
}

/// A flow mapping `name` to `userFullName`, and roles `a` and `b` to the groups `NEW_GROUP` and `BROKEN`, that links an
/// existing account by the provider's verified email address.
fn flow(facade: &EntityFacade) -> EntityValue {
    let flow = seed(
        facade,
        "moqui.security.sso.AuthFlow",
        &[
            ("authFlowId", Value::string("TEST_FLOW")),
            ("accountLinkEnumId", Value::string("AflVerifiedEmail")),
        ],
    );
    seed(
        facade,
        "moqui.security.sso.AuthFlowFieldMap",
        &[
            ("authFlowId", Value::string("TEST_FLOW")),
            ("ruleSeqId", Value::string("01")),
            ("srcFieldName", Value::string("name")),
            ("dstFieldName", Value::string("userFullName")),
        ],
    );
    for (role, group) in [("a", "NEW_GROUP"), ("b", "BROKEN")] {
        seed(
            facade,
            "moqui.security.sso.AuthFlowRoleMap",
            &[
                ("authFlowId", Value::string("TEST_FLOW")),
                ("roleName", Value::string(role)),
                ("userGroupId", Value::string(group)),
            ],
        );
    }
    flow
}

#[test]
fn a_failure_part_way_leaves_the_account_and_its_groups_as_they_were() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    eca_rules::install(
        context.factory(),
        eca_rules::from_xml(
            r#"<secas>
                    <seca service="create#moqui.security.UserGroupMember" when="post-service">
                        <condition><expression>userGroupId == 'BROKEN'</expression></condition>
                        <actions><script>ec.message.addError('group broke')</script></actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    let flow = flow(&facade);
    seed(
        &facade,
        ACCOUNT,
        &[
            ("userId", Value::string("SSO_ANN")),
            ("username", Value::string("sso.ann")),
            ("userFullName", Value::string("Old Name")),
            ("emailAddress", Value::string("SSO.Ann@example.com")),
        ],
    );
    seed(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", Value::string("OLD_GROUP")),
            ("userId", Value::string("SSO_ANN")),
            ("fromDate", crate::user::now_value()),
        ],
    );
    let err = sync_account(&facade, &flow, &profile("sub-ann", "sso.ann", &["a", "b"]), "sso.ann").unwrap_err();
    assert!(err.message().contains("group broke"), "{}", err.message());
    // The account update and the NEW_GROUP membership made before the failure rolled back.
    let groups: Vec<String> = active_members(&facade, "SSO_ANN")
        .unwrap()
        .iter()
        .map(|member| field(member, "userGroupId"))
        .collect();
    assert_eq!(groups, ["OLD_GROUP"]);
    let account = account(&facade, "SSO_ANN");
    assert_eq!(field(&account, "userFullName"), "Old Name");
    assert_eq!(field(&account, "externalUserId"), "");
    assert!(
        context.message().errors().is_empty(),
        "{:?}",
        context.message().errors()
    );
}

#[test]
fn a_username_linked_to_another_provider_id_is_refused_and_a_linked_id_wins() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = flow(&facade);
    seed(
        &facade,
        ACCOUNT,
        &[
            ("userId", Value::string("SSO_ADMIN")),
            ("username", Value::string("admin")),
            ("externalUserId", Value::string("sub-admin")),
            ("userFullName", Value::string("Admin")),
        ],
    );
    let err = sync_account(&facade, &flow, &profile("sub-other", "admin", &[]), "admin").unwrap_err();
    assert!(err.message().contains("linked to another user"), "{}", err.message());
    let admin = account(&facade, "SSO_ADMIN");
    assert_eq!(field(&admin, "externalUserId"), "sub-admin");
    assert_eq!(field(&admin, "userFullName"), "Admin");

    // The account already linked to the provider's id is the one logged in, whatever username the provider sends.
    let username = sync_account(&facade, &flow, &profile("sub-admin", "renamed", &[]), "renamed").unwrap();
    assert_eq!(username, "admin");
    assert_eq!(field(&account(&facade, "SSO_ADMIN"), "userFullName"), "New Name");
}

/// SEC-ADM-11: an email address the provider has not verified is not written to the account, made or updated: a password
/// reset by email finds an account by it. A verified one is.
#[test]
fn an_email_address_is_taken_only_when_the_provider_verified_it() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = flow(&facade);
    seed(
        &facade,
        "moqui.security.sso.AuthFlowFieldMap",
        &[
            ("authFlowId", Value::string("TEST_FLOW")),
            ("ruleSeqId", Value::string("02")),
            ("srcFieldName", Value::string("email")),
            ("dstFieldName", Value::string("emailAddress")),
        ],
    );
    let mut unverified = profile("sub-eve", "sso.eve", &[]);
    unverified
        .attributes
        .insert("email_verified".to_string(), Value::Bool(false));
    sync_account(&facade, &flow, &unverified, "sso.eve").unwrap();
    let address = || {
        let row = facade
            .find(ACCOUNT)
            .unwrap()
            .eq("username", Value::string("sso.eve"))
            .one()
            .unwrap()
            .expect("the account");
        field(&row, "emailAddress")
    };
    assert_eq!(address(), "", "made with no address");
    let mut unsaid = unverified.clone();
    unsaid.attributes.remove("email_verified");
    sync_account(&facade, &flow, &unsaid, "sso.eve").unwrap();
    assert_eq!(address(), "", "no email_verified claim is no verification");
    sync_account(&facade, &flow, &profile("sub-eve", "sso.eve", &[]), "sso.eve").unwrap();
    assert_eq!(address(), "sso.eve@example.com");
}

/// SEC-ADM-85: `email_verified` speaks of the `email` claim, so another claim mapped onto `emailAddress` (one the user
/// sets at the provider, such as `nickname`) writes nothing, though the provider verified the `email`.
#[test]
fn a_mapped_address_is_taken_only_when_it_is_the_verified_email_claim() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = flow(&facade);
    seed(
        &facade,
        "moqui.security.sso.AuthFlowFieldMap",
        &[
            ("authFlowId", Value::string("TEST_FLOW")),
            ("ruleSeqId", Value::string("02")),
            ("srcFieldName", Value::string("nickname")),
            ("dstFieldName", Value::string("emailAddress")),
        ],
    );
    let address = || {
        let row = facade
            .find(ACCOUNT)
            .unwrap()
            .eq("username", Value::string("sso.nick"))
            .one()
            .unwrap()
            .expect("the account");
        field(&row, "emailAddress")
    };
    let mut planted = profile("sub-nick", "sso.nick", &[]);
    planted
        .attributes
        .insert("nickname".to_string(), Value::string("victim@example.com"));
    sync_account(&facade, &flow, &planted, "sso.nick").unwrap();
    assert_eq!(address(), "", "another claim's address is not taken");
    let mut same = profile("sub-nick", "sso.nick", &[]);
    same.attributes
        .insert("nickname".to_string(), Value::string("SSO.Nick@example.com"));
    sync_account(&facade, &flow, &same, "sso.nick").unwrap();
    assert_eq!(
        address(),
        "SSO.Nick@example.com",
        "the verified email's value, by whatever claim"
    );
}

#[test]
fn a_zero_or_false_claim_is_not_mapped_as_groovy_truth_has_it() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    // The flow maps the `name` claim to `userFullName`.
    flow(&facade);
    let mapped = |value: Value| {
        let mut attributes = BTreeMap::new();
        attributes.insert("name".to_string(), value);
        map_fields(&facade, "TEST_FLOW", &attributes)
            .unwrap()
            .get("userFullName")
            .map(moqui_lib::object::to_plain_string)
    };
    for value in [
        Value::I64(0),
        Value::I32(0),
        Value::F64(0.0),
        Value::Decimal(moqui_lib::format::Decimal::ZERO),
        Value::Bool(false),
        Value::string(""),
    ] {
        assert_eq!(mapped(value.clone()), None, "{value:?}");
    }
    assert_eq!(mapped(Value::I64(7)).as_deref(), Some("7"));
    assert_eq!(mapped(Value::string("0")).as_deref(), Some("0"));
}

#[test]
fn logout_ends_the_local_login_when_the_provider_url_cannot_be_had() {
    let (facade, context) = entered();
    let _entered = context.enter();
    crate::service::load_definitions().unwrap();
    {
        let _authz = context.disable_authz();
        seed(
            &facade,
            "moqui.security.sso.AuthFlow",
            &[
                ("authFlowId", Value::string("OIDC_FLOW")),
                ("authFlowTypeEnumId", Value::string("AftOidc")),
            ],
        );
        seed(
            &facade,
            "moqui.security.sso.OidcFlow",
            &[("authFlowId", Value::string("OIDC_FLOW"))],
        );
        seed(
            &facade,
            ACCOUNT,
            &[
                ("userId", Value::string("SSO_OUT")),
                ("username", Value::string("sso.out")),
            ],
        );
    }
    crate::user::login_external_user("sso.out", None).unwrap();
    assert_eq!(
        crate::user::session::current_user_id().unwrap().as_deref(),
        Some("SSO_OUT")
    );
    set_session_attribute(FLOW_ID, Some("OIDC_FLOW"));
    // No SSO client is installed in this crate's tests, so the provider's end-session URL is an error.
    assert!(crate::sso::client().is_err());
    logout(&BTreeMap::new(), &facade).unwrap();
    assert_eq!(crate::user::session::current_user_id().unwrap(), None);
    assert_eq!(session_attribute(FLOW_ID), None);
}

/// The shell asks for JSON to know that the sign-out happened: the address to go on to is in the answer, no redirect.
#[test]
fn a_logout_asked_for_json_answers_with_the_address() {
    let (facade, context) = entered();
    let _entered = context.enter();
    for (accept, status) in [("application/json", 200), ("text/html", 302)] {
        let mut request = crate::web::WebRequest::new("GET", "/Login/logout");
        request.set_header("host", "erp.example.com");
        request.set_header("accept", accept);
        let _web = crate::web::install(BTreeMap::new());
        crate::web::set_request(std::sync::Arc::new(request), bytes::Bytes::new());
        logout(&BTreeMap::new(), &facade).unwrap();
        let response = crate::web::take_response();
        assert_eq!(response.status, status, "{accept}");
        let location = response.headers.iter().find(|(name, _)| name == "Location");
        if status == 200 {
            let answer: serde_json::Value = serde_json::from_str(&response.body_text()).unwrap();
            assert!(answer["redirectUrl"].as_str().unwrap().ends_with("/Login"), "{answer}");
            assert!(location.is_none());
        } else {
            assert!(location.unwrap().1.ends_with("/Login"));
        }
    }
}

#[test]
fn a_call_takes_only_the_errors_it_added() {
    let (_facade, context) = entered();
    let _entered = context.enter();
    crate::service::load_definitions().unwrap();
    context.message().add_message("kept");
    let mut parameters = BTreeMap::new();
    parameters.insert("userId".to_string(), Value::string("NOBODY"));
    let err = call("org.moqui.impl.UserServices.update#UserAccount", parameters.clone()).unwrap_err();
    assert!(err.message().contains("not found"), "{}", err.message());
    assert!(context.message().errors().is_empty());
    assert_eq!(context.message().messages(), ["kept"]);
    // An earlier error stops the service, as in any call, and is not cleared.
    context.message().add_error("from before");
    call("org.moqui.impl.UserServices.update#UserAccount", parameters).unwrap();
    assert_eq!(context.message().errors(), ["from before"]);
}

/// The sign-in an identity provider proves: an OpenID Connect `auth_time` (after the request for a re-authentication,
/// none when the provider answered from an older session or sent none), an OAuth re-authentication taken at its word.
#[test]
fn an_sso_sign_in_counts_from_its_auth_time() {
    use super::sign_in_time;
    use crate::sso::{FlowConfig, FlowKind, OauthConfig, OidcConfig};
    let oidc = FlowConfig {
        auth_flow_id: "OIDC".into(),
        kind: FlowKind::Oidc(OidcConfig::default()),
        deny_internal: false,
    };
    let oauth = FlowConfig {
        auth_flow_id: "OAUTH".into(),
        kind: FlowKind::Oauth(OauthConfig::default()),
        deny_internal: false,
    };
    let now = 1_800_000_000_000_i64;
    let with_auth_time = |seconds: Option<i64>| {
        let mut profile = SsoProfile::default();
        if let Some(seconds) = seconds {
            profile.attributes.insert("auth_time".into(), Value::I64(seconds));
        }
        profile
    };
    let fresh = with_auth_time(Some(now / 1000 - 2));
    let old = with_auth_time(Some(now / 1000 - 3600));
    let none = with_auth_time(None);
    let started = Some(now - 10_000);
    // a plain login counts from when the provider says the user signed in; recent_auth then judges its age
    assert_eq!(sign_in_time(&oidc, &fresh, false, started, now), Some(now - 2000));
    assert_eq!(sign_in_time(&oidc, &old, false, started, now), Some(now - 3_600_000));
    assert_eq!(sign_in_time(&oidc, &none, false, started, now), None);
    // a re-authentication needs an auth_time after the request
    assert_eq!(sign_in_time(&oidc, &fresh, true, started, now), Some(now - 2000));
    assert_eq!(sign_in_time(&oidc, &old, true, started, now), None);
    assert_eq!(sign_in_time(&oidc, &none, true, started, now), None);
    assert_eq!(sign_in_time(&oidc, &fresh, true, None, now), None);
    // an auth_time ahead of this server's clock is now
    assert_eq!(
        sign_in_time(&oidc, &with_auth_time(Some(now / 1000 + 30)), false, started, now),
        Some(now)
    );
    // SEC-WEB-84: OAuth cannot prove it, so a re-authentication counts only through a flow whose provider asks the user
    // to sign in every time
    assert_eq!(sign_in_time(&oauth, &none, true, started, now), None);
    assert_eq!(sign_in_time(&oauth, &none, false, started, now), None);
    let prompting = FlowConfig {
        kind: FlowKind::Oauth(OauthConfig {
            reauth_prompts: true,
            ..OauthConfig::default()
        }),
        ..oauth
    };
    assert_eq!(sign_in_time(&prompting, &none, true, started, now), Some(now));
    assert_eq!(sign_in_time(&prompting, &none, false, started, now), None);
}

/// ASVS 10.2.2: the session says which provider the browser was sent to, and each provider answers at an address of its
/// own. An answer at another one's, or at none's, is refused before any code is sent, and the sign-in is over.
#[test]
fn an_answer_at_another_providers_address_is_refused() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    for flow in ["HOME", "PARTNER"] {
        let id = ("authFlowId", Value::string(flow));
        seed(
            &facade,
            "moqui.security.sso.AuthFlow",
            &[id.clone(), ("authFlowTypeEnumId", Value::string("AftOauth"))],
        );
        seed(
            &facade,
            "moqui.security.sso.OauthFlow",
            &[id, ("clientId", Value::string("c"))],
        );
    }
    let answer = |at: Option<&str>| {
        set_session_attribute(
            super::PENDING,
            Some(&serde_json::json!({"authFlowId": "HOME", "pending": "{}"}).to_string()),
        );
        let parameters = at
            .map(|flow| ("authFlowId".to_string(), Value::string(flow)))
            .into_iter()
            .collect();
        let refused = super::callback(&parameters, &facade).unwrap_err().message().to_string();
        assert_eq!(session_attribute(super::PENDING), None, "one answer for each sign-in");
        refused
    };
    for at in [Some("PARTNER"), Some("home"), None] {
        let refused = answer(at);
        assert!(
            refused.contains("came back at the address of another one"),
            "{at:?}: {refused}"
        );
        assert!(refused.contains("/sso/callback/HOME"), "{at:?}: {refused}");
    }
    // the control: at its own address the answer goes on to the provider's client, which core's tests have none of
    assert_eq!(answer(Some("HOME")), crate::sso::SSO_UNAVAILABLE);
}

fn groups_of(facade: &EntityFacade, user_id: &str) -> Vec<String> {
    let mut groups: Vec<String> = active_members(facade, user_id)
        .unwrap()
        .iter()
        .map(|member| field(member, "userGroupId"))
        .collect();
    groups.sort();
    groups
}

#[test]
fn an_existing_account_is_linked_only_by_a_verified_email_and_never_a_privileged_one() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = flow(&facade);
    let person = |user_id: &str, username: &str, email: &str| {
        seed(
            &facade,
            ACCOUNT,
            &[
                ("userId", Value::string(user_id)),
                ("username", Value::string(username)),
                ("emailAddress", Value::string(email)),
            ],
        );
    };
    let member = |group: &str, user_id: &str| {
        seed(
            &facade,
            "moqui.security.UserGroupMember",
            &[
                ("userGroupId", Value::string(group)),
                ("userId", Value::string(user_id)),
                ("fromDate", crate::user::now_value()),
            ],
        );
    };
    // The provider's username alone links nothing: another address, an unverified one, and a flow with no rule.
    person("SSO_BEA", "sso.bea", "bea@elsewhere.example");
    let err = sync_account(&facade, &flow, &profile("sub-bea", "sso.bea", &[]), "sso.bea").unwrap_err();
    assert!(err.message().contains("no verified email"), "{}", err.message());
    person("SSO_CAL", "sso.cal", "sso.cal@example.com");
    let mut unverified = profile("sub-cal", "sso.cal", &[]);
    unverified
        .attributes
        .insert("email_verified".to_string(), Value::Bool(false));
    let err = sync_account(&facade, &flow, &unverified, "sso.cal").unwrap_err();
    assert!(err.message().contains("no verified email"), "{}", err.message());
    let no_rule = seed(
        &facade,
        "moqui.security.sso.AuthFlow",
        &[("authFlowId", Value::string("NO_RULE_FLOW"))],
    );
    let err = sync_account(&facade, &no_rule, &profile("sub-cal", "sso.cal", &[]), "sso.cal").unwrap_err();
    assert!(err.message().contains("links no existing account"), "{}", err.message());
    assert_eq!(field(&account(&facade, "SSO_CAL"), "externalUserId"), "");
    // The verified address links it; an instance administrator's account is linked by an administrator only.
    sync_account(&facade, &flow, &profile("sub-cal", "sso.cal", &[]), "sso.cal").unwrap();
    assert_eq!(field(&account(&facade, "SSO_CAL"), "externalUserId"), "sub-cal");
    person("SSO_ROOT", "sso.root", "sso.root@example.com");
    member("ADMIN", "SSO_ROOT");
    let err = sync_account(&facade, &flow, &profile("sub-root", "sso.root", &[]), "sso.root").unwrap_err();
    assert!(err.message().contains("an administrator links it"), "{}", err.message());
    assert_eq!(field(&account(&facade, "SSO_ROOT"), "externalUserId"), "");
}

#[test]
fn a_trusted_provider_s_verified_address_is_recorded_at_sign_in() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = flow(&facade);
    let plain = seed(
        &facade,
        "moqui.security.sso.AuthFlow",
        &[("authFlowId", Value::string("PLAIN_FLOW"))],
    );
    // accounts their provider already signs in, each with an address
    let linked = |user_id: &str, username: &str, email: &str, flow_id: &str| {
        seed(
            &facade,
            ACCOUNT,
            &[
                ("userId", Value::string(user_id)),
                ("username", Value::string(username)),
                ("emailAddress", Value::string(email)),
                ("externalUserId", Value::string(format!("sub-{username}"))),
                ("externalAuthFlowId", Value::string(flow_id)),
            ],
        );
    };
    let verified = |user_id: &str| -> Vec<(String, bool)> {
        let rows = facade
            .find("moqui.security.public.VerifiedAddress")
            .unwrap()
            .disable_authz()
            .eq("userId", Value::string(user_id))
            .use_cache(false)
            .list()
            .unwrap();
        rows.iter()
            .map(|row| (field(row, "emailAddress"), !field(row, "verifiedDate").is_empty()))
            .collect()
    };
    let sign_in = |flow: &EntityValue, username: &str, change: &dyn Fn(&mut SsoProfile)| {
        let mut given = profile(&format!("sub-{username}"), username, &[]);
        change(&mut given);
        sync_account(&facade, flow, &given, username).unwrap();
    };

    // the provider's verified address is the account's (whatever its case): recorded as the account has it, once
    linked("VA_ANN", "va.ann", "Va.Ann@Example.com", "TEST_FLOW");
    sign_in(&flow, "va.ann", &|_| {});
    assert_eq!(verified("VA_ANN"), [("Va.Ann@Example.com".to_string(), true)]);
    sign_in(&flow, "va.ann", &|_| {});
    assert_eq!(verified("VA_ANN").len(), 1);
    // an account the rule links by that address has it recorded by the same sign-in
    seed(
        &facade,
        ACCOUNT,
        &[
            ("userId", Value::string("VA_NEW")),
            ("username", Value::string("va.new")),
            ("emailAddress", Value::string("va.new@example.com")),
        ],
    );
    sign_in(&flow, "va.new", &|_| {});
    assert_eq!(verified("VA_NEW"), [("va.new@example.com".to_string(), true)]);

    // nothing is recorded for an address the provider did not verify, or another address than the account's
    linked("VA_BOB", "va.bob", "va.bob@example.com", "TEST_FLOW");
    sign_in(&flow, "va.bob", &|given| {
        given
            .attributes
            .insert("email_verified".to_string(), Value::Bool(false));
    });
    sign_in(&flow, "va.bob", &|given| {
        given
            .attributes
            .insert("email".to_string(), Value::string("someone.else@example.com"));
    });
    sign_in(&flow, "va.bob", &|given| {
        given.attributes.remove("email");
    });
    assert!(verified("VA_BOB").is_empty(), "{:?}", verified("VA_BOB"));
    // a row that is there is left as it is (here one with no time), and an account that is not is nothing to record
    linked("VA_DEE", "va.dee", "va.dee@example.com", "TEST_FLOW");
    seed(
        &facade,
        "moqui.security.public.VerifiedAddress",
        &[
            ("userId", Value::string("VA_DEE")),
            ("emailAddress", Value::string("va.dee@example.com")),
        ],
    );
    sign_in(&flow, "va.dee", &|_| {});
    assert_eq!(
        verified("VA_DEE"),
        [("va.dee@example.com".to_string(), false)],
        "a row there is left as it is"
    );
    assert!(super::note_verified_address(
        &facade,
        &flow,
        &profile("sub-none", "no.such.account", &[]),
        "no.such.account"
    )
    .is_ok());
    // nor under a flow whose rule does not trust the provider's address
    linked("VA_CAL", "va.cal", "va.cal@example.com", "PLAIN_FLOW");
    sign_in(&plain, "va.cal", &|_| {});
    assert!(verified("VA_CAL").is_empty(), "{:?}", verified("VA_CAL"));
}

#[test]
fn a_sign_in_gives_and_ends_only_the_groups_its_role_maps_may() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = seed(
        &facade,
        "moqui.security.sso.AuthFlow",
        &[
            ("authFlowId", Value::string("BOUND_FLOW")),
            ("defaultUserGroupId", Value::string("ADMIN")),
        ],
    );
    // staff maps an ordinary group, root a privileged one and sealed a group that grants a sealed permission
    seed(
        &facade,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", Value::string("SSO_SEALED")),
            ("userPermissionId", Value::string("ADMIN_PASSWORD")),
            ("fromDate", crate::user::stamp_value(4_102_444_800_000)),
        ],
    );
    for (role, group) in [("staff", "SSO_STAFF"), ("root", "ADMIN"), ("sealed", "SSO_SEALED")] {
        seed(
            &facade,
            "moqui.security.sso.AuthFlowRoleMap",
            &[
                ("authFlowId", Value::string("BOUND_FLOW")),
                ("roleName", Value::string(role)),
                ("userGroupId", Value::string(group)),
            ],
        );
    }
    seed(
        &facade,
        ACCOUNT,
        &[
            ("userId", Value::string("SSO_DEE")),
            ("username", Value::string("sso.dee")),
            ("externalUserId", Value::string("sub-dee")),
        ],
    );
    for group in ["ADMIN", "BY_HAND"] {
        seed(
            &facade,
            "moqui.security.UserGroupMember",
            &[
                ("userGroupId", Value::string(group)),
                ("userId", Value::string("SSO_DEE")),
                ("fromDate", crate::user::now_value()),
            ],
        );
    }
    // A previously ended role with a scheduled return may be granted again during the gap.
    seed(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupMemberId", Value::string("PAST")),
            ("userId", Value::string("SSO_DEE")),
            ("userGroupId", Value::string("SSO_STAFF")),
            ("fromDate", crate::user::stamp_value(0)),
            ("thruDate", crate::user::stamp_value(1_000)),
        ],
    );
    seed(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupMemberId", Value::string("FUTURE")),
            ("userId", Value::string("SSO_DEE")),
            ("userGroupId", Value::string("SSO_STAFF")),
            ("fromDate", crate::user::stamp_value(4_102_444_800_000)),
        ],
    );
    // Every role: only the ordinary group is given; the privileged and the sealed ones are passed over.
    sync_account(
        &facade,
        &flow,
        &profile("sub-dee", "sso.dee", &["staff", "root", "sealed"]),
        "sso.dee",
    )
    .unwrap();
    assert_eq!(groups_of(&facade, "SSO_DEE"), ["ADMIN", "BY_HAND", "SSO_STAFF"]);
    let current = active_members(&facade, "SSO_DEE")
        .unwrap()
        .into_iter()
        .find(|row| field(row, "userGroupId") == "SSO_STAFF")
        .unwrap();
    assert_eq!(
        current.get("thruDate"),
        Some(&crate::user::stamp_value(4_102_444_800_000))
    );
    // No role: the mapped group ends; the administrator's own membership and the one given by hand stay.
    sync_account(&facade, &flow, &profile("sub-dee", "sso.dee", &[]), "sso.dee").unwrap();
    assert_eq!(groups_of(&facade, "SSO_DEE"), ["ADMIN", "BY_HAND"]);
    let later = facade
        .find("moqui.security.UserGroupMember")
        .unwrap()
        .eq("userGroupMemberId", Value::string("FUTURE"))
        .one()
        .unwrap()
        .unwrap();
    assert!(later.get("thruDate").is_none_or(Value::is_null));
    // A new account with no role gets no privileged default group.
    sync_account(&facade, &flow, &profile("sub-eve", "sso.eve", &["root"]), "sso.eve").unwrap();
    let eve = facade
        .find(ACCOUNT)
        .unwrap()
        .disable_authz()
        .eq("username", Value::string("sso.eve"))
        .one()
        .unwrap()
        .unwrap();
    assert!(groups_of(&facade, &field(&eve, "userId")).is_empty());
}

#[test]
fn the_default_group_is_given_when_an_account_is_made_or_first_linked() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let flow = seed(
        &facade,
        "moqui.security.sso.AuthFlow",
        &[
            ("authFlowId", Value::string("GREETING_FLOW")),
            ("defaultUserGroupId", Value::string("SSO_GUESTS")),
            ("accountLinkEnumId", Value::string("AflVerifiedEmail")),
        ],
    );
    seed(
        &facade,
        "moqui.security.sso.AuthFlowRoleMap",
        &[
            ("authFlowId", Value::string("GREETING_FLOW")),
            ("roleName", Value::string("staff")),
            ("userGroupId", Value::string("SSO_STAFF")),
        ],
    );
    let sign_in = |id: &str, username: &str, roles: &[&str]| {
        sync_account(&facade, &flow, &profile(id, username, roles), username).unwrap();
        let account = facade
            .find(ACCOUNT)
            .unwrap()
            .disable_authz()
            .eq("username", Value::string(username))
            .one()
            .unwrap()
            .unwrap();
        let user_id = field(&account, "userId");
        (groups_of(&facade, &user_id), user_id)
    };
    // The account the sign-in makes gets it, and keeps it at the next one.
    let (groups, fay) = sign_in("sub-fay", "sso.fay", &[]);
    assert_eq!(groups, ["SSO_GUESTS"]);
    assert_eq!(sign_in("sub-fay", "sso.fay", &[]).0, ["SSO_GUESTS"]);
    // Its membership ended, it signs in with no groups; a role the provider names gives its group as before.
    let mut member = active_members(&facade, &fay).unwrap().remove(0);
    member.set("thruDate", crate::user::now_value());
    member.update(&facade).unwrap();
    assert!(sign_in("sub-fay", "sso.fay", &[]).0.is_empty());
    assert_eq!(sign_in("sub-fay", "sso.fay", &["staff"]).0, ["SSO_STAFF"]);
    // A mapped role at the first sign-in gives its group alone.
    assert_eq!(sign_in("sub-gus", "sso.gus", &["staff"]).0, ["SSO_STAFF"]);
    // An existing account gets it when it is linked, unless a membership of it was ended before.
    for (user_id, username) in [("SSO_HAL", "sso.hal"), ("SSO_IDA", "sso.ida")] {
        seed(
            &facade,
            ACCOUNT,
            &[
                ("userId", Value::string(user_id)),
                ("username", Value::string(username)),
                ("emailAddress", Value::string(format!("{username}@example.com"))),
            ],
        );
    }
    seed(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", Value::string("BY_HAND")),
            ("userId", Value::string("SSO_IDA")),
            ("fromDate", crate::user::stamp_value(0)),
            ("thruDate", crate::user::stamp_value(1_000)),
        ],
    );
    assert_eq!(sign_in("sub-hal", "sso.hal", &[]).0, ["SSO_GUESTS"]);
    assert!(sign_in("sub-ida", "sso.ida", &[]).0.is_empty());
}

/// Admin P10 review (F-P10-2): a provider's id is linked with its provider, so a second provider never signs in the
/// first one's account by asserting its id; a closed account is refused before anything is written; a plain mapped name
/// is a claim and nothing else.
#[test]
fn a_provider_signs_in_only_the_accounts_linked_to_it_and_no_closed_one() {
    let (facade, context) = entered();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    crate::service::load_definitions().unwrap();
    let first = flow(&facade);
    let mut second = seed(
        &facade,
        "moqui.security.sso.AuthFlow",
        &[("authFlowId", Value::string("OTHER_FLOW"))],
    );
    let linked = |user_id: &str, username: &str, id: &str, flow_id: Option<&str>| {
        let mut fields = vec![
            ("userId", Value::string(user_id)),
            ("username", Value::string(username)),
            ("externalUserId", Value::string(id)),
        ];
        if let Some(flow_id) = flow_id {
            fields.push(("externalAuthFlowId", Value::string(flow_id)));
        }
        seed(&facade, ACCOUNT, &fields);
    };
    let flow_of = |user_id: &str| field(&account(&facade, user_id), "externalAuthFlowId");
    // The first provider's account: the second one asserting its id and its name is refused, and with a name of its own
    // makes an account of its own.
    linked("SSO_FAY", "sso.fay", "sub-1001", Some("TEST_FLOW"));
    let err = sync_account(&facade, &second, &profile("sub-1001", "sso.fay", &[]), "sso.fay").unwrap_err();
    assert!(
        err.message().contains("linked to another provider"),
        "{}",
        err.message()
    );
    let username = sync_account(&facade, &second, &profile("sub-1001", "other.fay", &[]), "other.fay").unwrap();
    assert_eq!(username, "other.fay");
    assert_eq!(field(&account(&facade, "SSO_FAY"), "userFullName"), "");
    // Each provider then signs in its own account by the same id.
    assert_eq!(
        sync_account(&facade, &first, &profile("sub-1001", "renamed", &[]), "renamed").unwrap(),
        "sso.fay"
    );
    assert_eq!(
        sync_account(&facade, &second, &profile("sub-1001", "renamed", &[]), "renamed").unwrap(),
        "other.fay"
    );
    // An account with an id and no provider named: an ordinary one is taken by the provider that signs in with it; an
    // administrator's is not while several providers are enabled, and is once this is the only one.
    linked("SSO_GUS", "sso.gus", "sub-gus", None);
    sync_account(&facade, &second, &profile("sub-gus", "sso.gus", &[]), "sso.gus").unwrap();
    assert_eq!(flow_of("SSO_GUS"), "OTHER_FLOW");
    assert!(sync_account(&facade, &first, &profile("sub-gus", "x.gus", &[]), "x.gus").unwrap() != "sso.gus");
    linked("SSO_HAL", "sso.hal", "sub-hal", None);
    seed(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", Value::string("ADMIN")),
            ("userId", Value::string("SSO_HAL")),
            ("fromDate", crate::user::now_value()),
        ],
    );
    let err = sync_account(&facade, &first, &profile("sub-hal", "sso.hal", &[]), "sso.hal").unwrap_err();
    assert!(err.message().contains("names no provider"), "{}", err.message());
    assert_eq!(flow_of("SSO_HAL"), "");
    second.set("disabled", Value::string("Y"));
    second.update(&facade).unwrap();
    sync_account(&facade, &first, &profile("sub-hal", "sso.hal", &[]), "sso.hal").unwrap();
    assert_eq!(flow_of("SSO_HAL"), "TEST_FLOW");
    // A closed account is refused with nothing written: no name, no group.
    seed(
        &facade,
        ACCOUNT,
        &[
            ("userId", Value::string("SSO_IDA")),
            ("username", Value::string("sso.ida")),
            ("externalUserId", Value::string("sub-ida")),
            ("externalAuthFlowId", Value::string("TEST_FLOW")),
            ("disabled", Value::string("Y")),
        ],
    );
    let err = sync_account(&facade, &first, &profile("sub-ida", "sso.ida", &["a"]), "sso.ida").unwrap_err();
    assert!(err.message().contains("disabled or ended"), "{}", err.message());
    assert_eq!(field(&account(&facade, "SSO_IDA"), "userFullName"), "");
    assert!(groups_of(&facade, "SSO_IDA").is_empty());
    // A plain mapped name is the claim of that name: one the provider did not send is no value, whatever the script
    // context or the engine has by that name.
    for (seq, name) in [("01", "ec"), ("02", "globalThis"), ("03", "locale")] {
        seed(
            &facade,
            "moqui.security.sso.AuthFlowFieldMap",
            &[
                ("authFlowId", Value::string("OTHER_FLOW")),
                ("ruleSeqId", Value::string(seq)),
                ("srcFieldName", Value::string(name)),
                ("dstFieldName", Value::string(name)),
            ],
        );
    }
    let mut claims = BTreeMap::new();
    claims.insert("locale".to_string(), Value::string("fr"));
    let mapped = map_fields(&facade, "OTHER_FLOW", &claims).unwrap();
    assert_eq!(mapped.keys().collect::<Vec<_>>(), ["locale"]);
}

/// The conf's `login` `sso-linked-service` in these tests: each call a row, its parameters in the description.
const LINKED_STUB: &str = r#"<services>
    <service verb="note" noun="Linked">
        <in-parameters><parameter name="userId"/><parameter name="authFlowId"/><parameter name="providerHost"/>
            <parameter name="externalUserId"/><parameter name="login"/><parameter name="email"/>
            <parameter name="emailVerified" type="Boolean"/><parameter name="urlsOverridden" type="Boolean"/></in-parameters>
        <actions><script><![CDATA[
            const row = ec.entity.makeValue('moqui.basic.Enumeration')
            row.enumId = 'SSO_LINKED_' + ec.entity.find('moqui.basic.Enumeration').condition('enumTypeId', 'SsoLinkedTest').count()
            row.enumTypeId = 'SsoLinkedTest'
            row.description = [userId, authFlowId, providerHost, externalUserId, login, email, emailVerified, urlsOverridden].join('|')
            row.create()
        ]]></script></actions>
    </service>
</services>"#;

/// A sign-in through a provider tells the conf's `sso-linked-service` once, after its transaction commits, with the
/// profile's identity; a write of `externalUserId` by hand tells it nothing.
#[test]
fn the_sso_linked_service_hears_of_a_sign_in_once_and_not_of_a_manual_link() {
    use crate::sso::{FlowConfig, FlowKind, OauthConfig};
    use crate::transaction::TransactionAttribute;
    let facade = crate::testing::open();
    let context = ExecutionContextFactory::test_context_in(
        r#"<moqui-conf><user-facade><login sso-linked-service="test.SsoLinked.note#Linked"/></user-facade></moqui-conf>"#,
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let dir = std::env::temp_dir().join(format!("moqui-sso-linked-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("service/test")).unwrap();
    let stub = dir.join("service/test/SsoLinked.xml");
    std::fs::write(&stub, LINKED_STUB).unwrap();
    let mut paths = crate::service::define::configured_paths().unwrap();
    paths.push(stub);
    crate::service::lint(&paths).unwrap();
    let flow_row = {
        let _authz = context.disable_authz();
        seed(
            &facade,
            "moqui.basic.EnumerationType",
            &[("enumTypeId", Value::string("SsoLinkedTest"))],
        );
        flow(&facade)
    };
    let flow = FlowConfig {
        auth_flow_id: "TEST_FLOW".into(),
        kind: FlowKind::Oauth(OauthConfig {
            client_type: "OctGitHub".into(),
            ..OauthConfig::default()
        }),
        deny_internal: true,
    };
    let mut given = profile("4242", "gh.linked", &[]);
    given.attributes.insert("login".to_string(), Value::string("octo"));
    given.user_info_url = Some("https://API.github.com/user".into());
    let calls = || {
        let _authz = context.disable_authz();
        facade
            .find("moqui.basic.Enumeration")
            .unwrap()
            .disable_authz()
            .eq("enumTypeId", Value::string("SsoLinkedTest"))
            .use_cache(false)
            .list()
            .unwrap()
            .iter()
            .map(|row| field(row, "description"))
            .collect::<Vec<_>>()
    };
    let tx = facade.transactions_for(ACCOUNT).unwrap();
    tx.run(TransactionAttribute::UseOrBegin, None, || {
        let username = super::sign_in(&facade, &flow_row, &flow, &given, false, None)?;
        assert_eq!(username, "gh.linked");
        // not yet: the sign-in's transaction has not committed
        assert!(calls().is_empty());
        Ok(())
    })
    .unwrap();
    let user_id = crate::user::current_user_id().unwrap().unwrap();
    assert_eq!(
        calls(),
        [format!(
            "{user_id}|TEST_FLOW|api.github.com|4242|octo|gh.linked@example.com|true|false"
        )]
    );
    assert!(
        context.message().errors().is_empty(),
        "{:?}",
        context.message().errors()
    );

    // A manual link is an account administrator's and requires a recent sign-in, even under a disabled parent. Confirming
    // identity for the edit must not fire the provider's sign-in hook a second time.
    {
        let _authz = context.disable_authz();
        for (entity, name, value) in [
            (
                "moqui.security.UserGroupPermission",
                "userPermissionId",
                "ADMIN_IDENTITY_MANAGE",
            ),
            ("moqui.security.UserGroupMember", "userId", user_id.as_str()),
        ] {
            seed(
                &facade,
                entity,
                &[
                    ("userGroupId", Value::string("SSO_LINKERS")),
                    (name, Value::string(value)),
                    ("fromDate", crate::user::stamp_value(0)),
                ],
            );
        }
        let mut parameters = BTreeMap::new();
        parameters.insert("userId".to_string(), Value::string(&user_id));
        parameters.insert("externalUserId".to_string(), Value::string("9999"));
        let service = "org.moqui.impl.UserServices.update#UserAccount";
        let refused = call(service, parameters.clone()).unwrap_err();
        assert!(refused.message().contains("Confirm it is you"), "{refused}");
        crate::user::note_recent_auth(&user_id);
        call(service, parameters).unwrap();
    }
    assert_eq!(field(&account(&facade, &user_id), "externalUserId"), "9999");
    assert_eq!(calls().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ASVS 6.8.4: what a flow requires of the provider's sign-in is asked for and checked, a claim that is missing refused;
/// a flow that requires nothing takes any.
#[test]
fn a_provider_sign_in_weaker_or_older_than_the_flow_requires_is_refused() {
    use super::{asked_of_provider, check_assurance};
    use crate::sso::{FlowConfig, FlowKind, OidcConfig};
    let now = 1_800_000_000_000_i64;
    let config = OidcConfig {
        required_acr: "urn:example:gold  urn:example:silver".into(),
        required_amr: "mfa hwk".into(),
        max_sign_in_minutes: Some(30),
        ..OidcConfig::default()
    };
    let flow = |config: &OidcConfig| FlowConfig {
        auth_flow_id: "OIDC".into(),
        kind: FlowKind::Oidc(config.clone()),
        deny_internal: false,
    };
    let profile = |acr: Option<&str>, amr: &[&str], minutes_ago: Option<i64>| {
        let mut profile = SsoProfile::default();
        if let Some(acr) = acr {
            profile.attributes.insert("acr".into(), Value::string(acr));
        }
        if !amr.is_empty() {
            let amr = amr.iter().map(|one| Value::string(*one)).collect();
            profile.attributes.insert("amr".into(), Value::List(amr));
        }
        if let Some(minutes) = minutes_ago {
            let at = Value::I64(now / 1000 - minutes * 60);
            profile.attributes.insert("auth_time".into(), at);
        }
        profile
    };
    let said = |config: &OidcConfig, profile: &SsoProfile| {
        check_assurance(&flow(config), profile, now).map_err(|err| err.message().to_string())
    };
    let silver = Some("urn:example:silver");
    assert_eq!(said(&config, &profile(silver, &["pwd", "mfa"], Some(29))), Ok(()));
    for (refused, why) in [
        (
            profile(Some("urn:example:bronze"), &["mfa"], Some(1)),
            "acr urn:example:bronze",
        ),
        (profile(None, &["mfa"], Some(1)), "acr none"),
        (profile(silver, &["pwd"], Some(1)), "amr pwd"),
        (profile(silver, &[], Some(1)), "amr none"),
        (profile(silver, &["mfa"], Some(32)), "more than 30 minutes ago"),
        (profile(silver, &["mfa"], None), "no auth_time"),
    ] {
        let said = said(&config, &refused).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(said(&OidcConfig::default(), &profile(None, &[], None)), Ok(()));

    let asked = |config: &OidcConfig, reauth: bool| -> Vec<String> {
        asked_of_provider(config, reauth)
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect()
    };
    let acr = "acr_values=urn:example:gold urn:example:silver";
    assert_eq!(asked(&config, false), ["max_age=1800", acr]);
    assert_eq!(asked(&config, true), ["prompt=login", "max_age=0", acr]);
    assert!(asked(&OidcConfig::default(), false).is_empty());
}
