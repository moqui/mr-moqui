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

use moqui_core::context::{ErrorClass, ErrorKind, ErrorMark, ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;

const SECRET: &str = "issued-by-this-target-0123456789";

fn gate_on() -> String {
    format!(
        r#"<moqui-conf><component-deploy require-passed-run="true" attestation-secret="{SECRET}"
            public-urls="https://target.example.com"><allow component="site"
            repository-url="https://source.example.com/git/site.git" branch="main"/></component-deploy></moqui-conf>"#
    )
}

fn errors() -> String {
    ExecutionContext::with_current(|ec| ec.message().errors().join("; ")).unwrap_or_default()
}

/// The class that decides the errors held: a fault before a refusal.
fn class() -> Option<ErrorClass> {
    ExecutionContext::with_current(|ec| ec.message().class_since(ErrorMark::default())).flatten()
}

/// An account in the `ADMIN` group, signed in.
fn sign_in_admin(context: &ExecutionContext, entity: &moqui_core::entity::EntityFacade) {
    {
        let _authz = context.disable_authz();
        let mut account = entity.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string("GATE_ADMIN"));
        account.set("username", Value::string("gate.admin"));
        account.create(entity).unwrap();
        let mut member = entity.make_value("moqui.security.UserGroupMember").unwrap();
        member.set("userId", Value::string("GATE_ADMIN"));
        member.set("userGroupId", Value::string("ADMIN"));
        member.set("fromDate", moqui_core::user::stamp_value(1_000));
        member.create(entity).unwrap();
    }
    moqui_core::user::internal_login_user("gate.admin").unwrap();
    assert!(moqui_core::user::is_in_group("ADMIN").unwrap());
    // who they are was confirmed now, as each of these asks (docs/security/Recent-Auth.md)
    let now = format!("{} GATE_ADMIN", moqui_core::user::now_millis());
    moqui_core::user::set_session_attribute(moqui_core::user::LAST_AUTH, Some(&now));
}

/// MD5-5: the services record a caught error by the kind it was made with. A component no deploy loaded is a refusal
/// (a 400, which a client does not retry); a row that names a directory not the component's own is this server's
/// record gone wrong, a fault (a 500); and a failed report is recorded by the kind of what failed it.
#[test]
fn a_refusal_is_recorded_as_a_refusal_and_a_fault_as_a_fault() {
    let context = ExecutionContextFactory::test_context_with_conf("<moqui-conf/>");
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    let _entered = context.enter();
    sign_in_admin(&context, &entity);
    let clear = || ExecutionContext::with_current(|ec| ec.message().clear_errors());
    let parameters = BTreeMap::from([("componentName".to_string(), Value::string("site"))]);
    super::remove_component(&parameters, &entity).unwrap();
    assert!(errors().contains("was not loaded by a deploy"), "{}", errors());
    assert_eq!(class(), Some(ErrorClass::Refusal));
    clear();
    {
        let _authz = context.disable_authz();
        let mut row = entity.make_value("moqui.server.DeployedComponent").unwrap();
        row.set("componentName", Value::string("site"));
        row.set("location", Value::string("/srv/runtime/conf"));
        row.create(&entity).unwrap();
    }
    super::remove_component(&parameters, &entity).unwrap();
    assert!(errors().contains("which is not its own"), "{}", errors());
    assert_eq!(class(), Some(ErrorClass::Fault));
    clear();
    let mut report = crate::deploy::load::LoadReport::default();
    report.fail(ErrorKind::Conflict, "site is loaded already");
    super::add_failed("site was not loaded: site is loaded already".to_string(), &report);
    assert_eq!(class(), Some(ErrorClass::Refusal));
    clear();
    report.fail(ErrorKind::General, "its entities: the database is gone");
    super::add_failed(
        "site was not loaded: its entities: the database is gone".to_string(),
        &report,
    );
    assert_eq!(class(), Some(ErrorClass::Fault));
}

/// `load#Component` loads a directory, which has no commit to attest: under the gate it is refused, even for an
/// administrator.
#[test]
fn load_component_is_refused_under_the_gate() {
    let context = ExecutionContextFactory::test_context_with_conf(&gate_on());
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    let _entered = context.enter();
    sign_in_admin(&context, &entity);
    let parameters = BTreeMap::from([("componentName".to_string(), Value::string("placed"))]);
    let out = super::load_component(&parameters, &entity).unwrap();
    assert!(!out.contains_key("report"), "{out:?}");
    assert_eq!(errors(), crate::deploy::GATE_REFUSAL);
}

/// An administrator loads again the data a component installs with; data of another type is loaded by a holder of
/// `COMPONENT_DEPLOY`. The types are looked at before the component is, so none needs to be loaded here.
#[test]
fn a_component_loads_its_install_data_for_an_administrator_and_other_types_for_a_deployer() {
    let context = ExecutionContextFactory::test_context_with_conf("<moqui-conf/>");
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    let _entered = context.enter();
    sign_in_admin(&context, &entity);
    let answer = |types: &str| {
        ExecutionContext::with_current(|ec| ec.message().clear_errors());
        let parameters = BTreeMap::from([
            ("componentName".to_string(), Value::string("site")),
            ("dataTypes".to_string(), Value::string(types)),
        ]);
        super::load_component_data(&parameters, &entity).unwrap();
        errors()
    };
    let not_loaded = answer("");
    assert!(not_loaded.contains("site"), "{not_loaded}");
    assert_eq!(answer("seed,install"), not_loaded);
    assert!(answer("seed,demo").contains("COMPONENT_DEPLOY"), "{}", errors());
    {
        let _authz = context.disable_authz();
        let mut grant = entity.make_value("moqui.security.UserGroupPermission").unwrap();
        grant.set("userGroupPermissionId", Value::string("DEPLOYER"));
        grant.set("userGroupId", Value::string("ADMIN"));
        grant.set("userPermissionId", Value::string("COMPONENT_DEPLOY"));
        grant.set("fromDate", moqui_core::user::stamp_value(1_000));
        grant.create(&entity).unwrap();
    }
    assert_eq!(answer("seed,demo"), not_loaded);
}

/// `deploy#AttestedComponent` is called with no user signed in (REST `POST /rest/s1/moqui/components/deploy`, whose
/// resource needs no authentication; this test calls the service's function as that resource does, with no user, the
/// devkit's tests having no HTTP server): a forged attestation is the one generic refusal, and a good one is taken
/// with no user and goes on to its fetch (refused here by sim mode), its data types its own, not a parameter's.
#[cfg(feature = "git")]
#[test]
fn deploy_attested_component_takes_an_attestation_with_no_user_and_refuses_a_forged_one() {
    use moqui_git::ci::attest::{sign, Attestation, KIND, VERSION};
    let context = ExecutionContextFactory::test_context_with_conf(&gate_on());
    let entity = moqui_core::testing::open();
    context.factory().set_entity(entity.clone());
    let _entered = context.enter();
    assert_eq!(moqui_core::user::session::current_user_id().unwrap(), None);
    let now = moqui_core::service::util::now_millis();
    let attestation = Attestation {
        kind: KIND.to_string(),
        v: VERSION,
        audience: "https://target.example.com".to_string(),
        repository_url: "https://source.example.com/git/site.git".to_string(),
        ref_name: "refs/heads/main".to_string(),
        commit_id: "0123456789abcdef0123456789abcdef01234567".to_string(),
        component: "site".to_string(),
        pipeline: "release".to_string(),
        pipeline_run_id: "100".to_string(),
        run_num: 1,
        run_status: "success".to_string(),
        environment: "prod".to_string(),
        deployment_id: "D1".to_string(),
        issued_at: now,
        source: "https://source.example.com".to_string(),
        data_types: Vec::new(),
    };
    let call = |secret: &str| {
        let signed = sign(secret, &attestation).unwrap();
        let parameters = BTreeMap::from([
            ("attestation".to_string(), Value::string(&signed.text)),
            ("signature".to_string(), Value::string(&signed.signature)),
            // not signed: not read
            ("dataTypes".to_string(), Value::string("demo")),
        ]);
        ExecutionContext::with_current(|ec| ec.message().clear_errors());
        super::deploy_attested_component(&parameters, &entity).unwrap()
    };
    call("another-secret-entirely-0123456789");
    assert_eq!(errors(), "the attestation is not accepted");
    entity.set_sim_active(true);
    call(SECRET);
    entity.set_sim_active(false);
    let errors = errors();
    assert!(
        errors.contains("sim mode") || errors.contains("git resources are not installed"),
        "{errors}"
    );
}
