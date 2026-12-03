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

use super::*;
use crate::context::{ErrorClass, ErrorKind};
use crate::edge::NodeRole;

#[test]
fn credentials_and_a_named_caller_never_cross_the_link() {
    let parameters = BTreeMap::from([
        ("message".to_string(), Value::string("hi")),
        ("count".to_string(), Value::I64(3)),
        ("authUsername".to_string(), Value::string("john.doe")),
        ("authPassword".to_string(), Value::string("secret")),
        ("authUserAccount".to_string(), Value::string("account")),
        ("authSomethingNew".to_string(), Value::string("x")),
        ("author".to_string(), Value::string("Ann")),
        (CALLER_PARAMETER.to_string(), Value::string("forged")),
        ("_internal".to_string(), Value::string("x")),
    ]);
    let json = parameters_json(&parameters);
    assert_eq!(json, serde_json::json!({"message": "hi", "count": 3, "author": "Ann"}));
    let back = result_map(&json);
    assert_eq!(back.get("message"), Some(&Value::string("hi")));
    assert!(result_map(&serde_json::json!([1, 2])).is_empty());
}

#[test]
fn a_local_node_refuses_a_service_its_own_conf_does_not_list() {
    let ctx = ExecutionContextFactory::test_context();
    let call = DelegateCall {
        service: "org.moqui.edge.EdgeServices.echo#Delegate".to_string(),
        parameters: serde_json::json!({"message": "hi"}),
        caller: serde_json::json!({"username": "visitor"}),
        operation_id: "op-1".to_string(),
        timeout: None,
        node: None,
    };
    let answer = run(ctx.factory(), &call);
    assert_eq!(answer.result, serde_json::Value::Null);
    assert_eq!(
        answer.errors,
        ["org.moqui.edge.EdgeServices.echo#Delegate is not a delegated service on this node"]
    );
    assert_eq!(answer.classes, [ErrorClass::Refusal], "this node's refusal");
}

#[test]
fn nothing_the_edge_node_sends_changes_the_user_a_delegated_call_runs_as() {
    let call = DelegateCall {
        service: "a.B.call#One".to_string(),
        parameters: serde_json::json!({
            "message": "hi",
            "authUsername": "john.doe",
            "authPassword": "moqui",
            "authUserAccount": {"username": "john.doe", "currentPassword": "moqui"},
            "authTenantId": "DEFAULT",
            "auth": "x",
            "edgeCaller": {"username": "forged"},
            "_operationRetry": "true",
            "author": "Ann"
        }),
        caller: serde_json::json!({"username": "visitor", "userId": null}),
        operation_id: "op-2".to_string(),
        timeout: None,
        node: None,
    };
    let parameters = received_parameters(&call);
    let names: Vec<&str> = parameters.keys().map(String::as_str).collect();
    assert_eq!(names, ["author", CALLER_PARAMETER, "message"]);
    let Some(Value::Map(caller)) = parameters.get(CALLER_PARAMETER) else {
        panic!("the caller: {parameters:?}")
    };
    assert_eq!(caller.get("username"), Some(&Value::string("visitor")));
}

#[test]
fn an_edge_node_sends_a_delegated_call_to_the_link_before_any_link_is_started() {
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><edge><delegate service="a.B.call#Remote" allow-anonymous="true"/></edge></moqui-conf>"#,
    );
    let _entered = ctx.enter();
    let parameters = BTreeMap::from([("message".to_string(), Value::string("hi"))]);
    // as boot reads it on an edge node (conf::init), before the host's listeners start
    assert!(super::super::conf::settings_as(ctx.factory(), NodeRole::FrontEdge).edge_node());
    let err = crate::service::sync("a.B.call#Remote", &parameters).unwrap_err();
    // no link, or a link with no local node: offline either way, never run here (where it is not even defined)
    assert!(err.message().starts_with(OFFLINE), "{}", err.message());
}

/// E8: a call the edge node stopped waiting for is not run here (a ringing session or a dial for a caller gone).
#[test]
fn a_delegated_call_past_its_deadline_is_not_run() {
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><edge><delegate service="a.B.call#Late" timeout-seconds="0.1"/></edge></moqui-conf>"#,
    );
    let settings = super::super::conf::settings_as(ctx.factory(), NodeRole::Normal);
    assert_eq!(
        settings.delegate("a.B.call#Late").and_then(|d| d.timeout),
        Some(std::time::Duration::from_millis(100))
    );
    let call = DelegateCall {
        service: "a.B.call#Late".to_string(),
        parameters: serde_json::json!({"voiceTrunkId": "T1", "status": "ok"}),
        caller: serde_json::json!({}),
        operation_id: "op-late".to_string(),
        timeout: Some(std::time::Duration::from_millis(100)),
        node: None,
    };
    let answer = run(ctx.factory(), &call);
    assert_eq!(answer.result, serde_json::Value::Null);
    assert!(
        answer
            .errors
            .iter()
            .any(|error| error.starts_with(OFFLINE) && error.contains("stopped waiting")),
        "{:?}",
        answer.errors
    );
    assert_eq!(
        answer.classes,
        [ErrorClass::Fault],
        "a wait that ran out is a fault: the call may go again"
    );
}

/// MD5-5: the local node's errors keep what they were on the edge node: a fault a fault (a 500 a client retries), a
/// refusal a refusal, carried by name, a sign-in or an authorization refusal (_EDGE_'s) a fault;
/// from a node of the first round, by its fault marks; with no class, from a node before MD5-5, a fault, the 500 it was.
#[test]
fn the_local_node_s_error_classes_stay_on_the_edge_node() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let errors = vec![
        "Chat room R1 not found".to_string(),
        "postgres: connection reset".to_string(),
    ];
    let answer = |classes: Vec<ErrorClass>| DelegateAnswer {
        result: serde_json::Value::Null,
        errors: errors.clone(),
        classes,
    };
    record_errors(&answer(vec![ErrorClass::Refusal, ErrorClass::Fault]));
    assert_eq!(ctx.message().errors().len(), 2);
    assert!(ctx.message().has_fault());
    ctx.message().clear_errors();
    record_errors(&answer(vec![ErrorClass::Refusal, ErrorClass::Refusal]));
    assert!(!ctx.message().has_fault(), "refusals");
    ctx.message().clear_errors();
    record_errors(&answer(Vec::new()));
    assert!(ctx.message().has_fault(), "no classes: faults");
    ctx.message().clear_errors();
    // a delegated authorization refusal is _EDGE_'s, the node's configuration: a fault, never a 403 that holds the end
    // user's outbox for a sign-in they have; so is one a node of the last round sent as unauthorized
    let refused = failed(&Error::of_kind(ErrorKind::Unauthorized, "Not for _EDGE_"));
    assert_eq!(refused.classes, [ErrorClass::Fault]);
    let sent_before = DelegateAnswer {
        result: serde_json::Value::Null,
        errors: vec!["Not for _EDGE_".to_string()],
        classes: vec![ErrorClass::Unauthorized],
    };
    record_errors(&sent_before);
    assert!(ctx.message().has_fault());
    assert!(!ctx.message().has_class(ErrorClass::Unauthorized));
    ctx.message().clear_errors();
    // what the link carried: classes by name, else the first round's fault marks
    let names = ["refusal".to_string(), "unauthorized".to_string()];
    assert_eq!(
        reply_classes(&errors, &names, &[false, true]),
        [ErrorClass::Refusal, ErrorClass::Unauthorized]
    );
    assert_eq!(
        reply_classes(&errors, &[], &[false, true]),
        [ErrorClass::Refusal, ErrorClass::Fault]
    );
    assert!(reply_classes(&errors, &[], &[]).is_empty());
}

/// MD5-5: a delegated call whose service answered with no error but whose commit failed is a fault on the edge node,
/// never a success.
#[test]
fn a_delegated_call_whose_commit_fails_is_a_fault() {
    let dir = std::env::temp_dir().join(format!("moqui-delegate-commit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("DelegatedServices.xml");
    std::fs::write(
        &services,
        r#"<services>
    <service verb="fail" noun="Commit" type="rust" location="test::delegated_commit" authenticate="false"/>
</services>"#,
    )
    .unwrap();
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><edge><delegate service="fail#Commit" timeout-seconds="5"/></edge></moqui-conf>"#,
    );
    ctx.factory()
        .register_service("test::delegated_commit", |ec, _info, _parameters| {
            let facade = ec.factory().entity().expect("an entity facade");
            let mut row = facade.make_value("moqui.test.TestEntity")?;
            row.set("testId", Value::string("DELEGATED"));
            row.create(&facade)?;
            // a hook before the commit that fails it, as the data feed's insert does
            facade
                .transactions_for("moqui.test.TestEntity")?
                .on_feed_insert(|_| Err(moqui_lib::error::Error::new("feed insert refused")))?;
            Ok(BTreeMap::new())
        })
        .unwrap();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string("EDGE_DELEGATE"));
        account.set("username", Value::string(EDGE_USERNAME));
        account.create(&facade).unwrap();
    }
    let call = DelegateCall {
        service: "fail#Commit".to_string(),
        operation_id: "op-commit".to_string(),
        timeout: Some(std::time::Duration::from_secs(5)),
        ..DelegateCall::default()
    };
    let answer = run(ctx.factory(), &call);
    assert_eq!(answer.classes, [ErrorClass::Fault], "{:?}", answer.errors);
    assert!(answer.errors[0].contains("did not commit"), "{:?}", answer.errors);
    let _ = std::fs::remove_dir_all(&dir);
}

/// E12: an all-in-one node delegates a listed service only for a paired node's item, to that node; the server's own
/// items run here.
#[test]
fn an_all_in_one_node_delegates_only_a_paired_node_s_item_to_that_node() {
    use super::super::owner::{self, Owner};
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><edge><delegate service="a.B.call#Owned" allow-anonymous="true" timeout-seconds="2"/></edge></moqui-conf>"#,
    );
    let _entered = ctx.enter();
    let settings = super::super::conf::settings_as(ctx.factory(), NodeRole::AllInOne);
    assert!(settings.all_in_one() && settings.takes_links() && !settings.edge_node());
    assert_eq!(
        listed("a.B.call#Owned"),
        None,
        "the server's own item, outside any scope"
    );
    assert_eq!(owner::with(Owner::Own, || listed("a.B.call#Owned")), None);
    let delegated = owner::with(Owner::paired("local-a"), || listed("a.B.call#Owned")).expect("a paired node's item");
    assert_eq!(delegated.node.as_deref(), Some("local-a"));
    assert_eq!(delegated.entry.timeout, Some(std::time::Duration::from_secs(2)));
    assert_eq!(
        owner::with(Owner::paired("local-a"), || listed("a.B.call#Unlisted")),
        None
    );
    let parameters = BTreeMap::from([("message".to_string(), Value::string("hi"))]);
    // the paired node's call goes to the link (none here: offline), the server's own runs here (not defined here)
    let err = owner::with(Owner::paired("local-a"), || {
        crate::service::sync("a.B.call#Owned", &parameters)
    })
    .unwrap_err();
    assert!(err.message().starts_with(OFFLINE), "{}", err.message());
    let err = crate::service::sync("a.B.call#Owned", &parameters).unwrap_err();
    assert!(!err.message().starts_with(OFFLINE), "{}", err.message());
    // as the edge end of the link it runs no delegated calls itself
    let call = DelegateCall {
        service: "a.B.call#Owned".to_string(),
        operation_id: "op-aio".to_string(),
        ..DelegateCall::default()
    };
    assert_eq!(
        run(ctx.factory(), &call).errors,
        ["this node is an edge node; it runs no delegated calls"]
    );
}

/// E12: with several local nodes linked a dedicated edge node sends a call for one node's item (inside its owner scope)
/// to that node; outside a scope it goes to the only node linked, as in E7.
#[test]
fn a_dedicated_edge_node_sends_a_scoped_call_to_its_node() {
    use super::super::owner::{self, Owner};
    let ctx = ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><edge><delegate service="a.B.call#Scoped" allow-anonymous="true"/></edge></moqui-conf>"#,
    );
    let _entered = ctx.enter();
    assert!(super::super::conf::settings_as(ctx.factory(), NodeRole::FrontEdge).edge_node());
    let unscoped = listed("a.B.call#Scoped").expect("every listed call on an edge node");
    assert_eq!(unscoped.node, None);
    assert_eq!(
        owner::with(Owner::Own, || listed("a.B.call#Scoped")).map(|d| d.node),
        Some(None)
    );
    let scoped = owner::with(Owner::paired("local-b"), || listed("a.B.call#Scoped")).expect("listed");
    assert_eq!(scoped.node.as_deref(), Some("local-b"));
    assert_eq!(listed("a.B.call#Unlisted"), None);
}
