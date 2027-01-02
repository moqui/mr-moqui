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
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use moqui_lib::object::{basic_convert, Value};

use super::sync;
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::service::define::Required;

#[test]
fn entity_auto_store_inserts_then_updates() {
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("testId".into(), Value::string("T1"));
    params.insert("testMedium".into(), Value::string("first"));
    let created = sync("store-moqui.test.TestEntity", &params).unwrap();
    assert_eq!(created.get("testId").and_then(Value::as_str), Some("T1"));
    params.insert("testMedium".into(), Value::string("second"));
    sync("store#moqui.test.TestEntity", &params).unwrap();
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("T1"))
        .one()
        .unwrap()
        .expect("stored row");
    assert_eq!(row.get("testMedium").and_then(Value::as_str), Some("second"));
    // Nothing depends on whether each store creates or updates (no ECA rule, audit log or status, authorization
    // off), so each is one upsert (Parity-Diffs, atomic create-or-update).
    let tape = tape.lock().unwrap_or_else(|err| err.into_inner());
    let stores: Vec<&String> = tape
        .iter()
        .filter(|sql| sql.contains("test_entity") && !sql.starts_with("SELECT"))
        .collect();
    assert_eq!(stores.len(), 2, "{stores:?}");
    assert!(
        stores
            .iter()
            .all(|sql| sql.starts_with("INSERT") && sql.contains("ON CONFLICT (\"test_id\") DO UPDATE SET")),
        "{stores:?}"
    );
}

/// `delete#moqui.test.TestEntity` removes the row. A following find is empty.
#[test]
fn delete_test_entity_removes_the_row() {
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
    row.set("testId", Value::string("SVCTST1"));
    row.set("testMedium", Value::string("Test Name"));
    row.create(&facade).unwrap();
    let mut params = BTreeMap::new();
    params.insert("testId".into(), Value::string("SVCTST1"));
    sync("delete#moqui.test.TestEntity", &params).unwrap();
    let found = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("SVCTST1"))
        .one()
        .unwrap();
    assert!(found.is_none());
}

/// `create#moqui.test.TestIntPk` with `intId` as the string `"123"` is found by that string and by the integer
/// `123`, and `testMedium` matches.
#[test]
fn create_test_int_pk_with_a_string_id_is_found_by_string_and_integer() {
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("intId".into(), Value::string("123"));
    params.insert("testMedium".into(), Value::string("Test Name"));
    sync("create#moqui.test.TestIntPk", &params).unwrap();
    let by_string = facade
        .find("moqui.test.TestIntPk")
        .unwrap()
        .eq("intId", Value::string("123"))
        .one()
        .unwrap()
        .expect("found by the string id");
    let by_int = facade
        .find("moqui.test.TestIntPk")
        .unwrap()
        .eq("intId", Value::I64(123))
        .one()
        .unwrap()
        .expect("found by the integer id");
    assert_eq!(by_string.get("testMedium").and_then(Value::as_str), Some("Test Name"));
    assert_eq!(by_int.get("testMedium").and_then(Value::as_str), Some("Test Name"));
}

/// An entity-auto create, update or store sets an empty form text as null (setFields with setIfEmpty), so a
/// blank optional field clears; an omitted field and nonempty whitespace keep their meanings.
#[test]
fn entity_auto_empty_fields_clear_to_null() {
    for declared in [false, true] {
        let (facade, ctx) = seeded_context(&[]);
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        if declared {
            let path = write_fixture(
                "entity-auto-empty",
                r#"<services>
                        <service verb="create" noun="moqui.test.TestEntity" type="entity-auto">
                            <in-parameters><auto-parameters/></in-parameters>
                        </service>
                        <service verb="update" noun="moqui.test.TestEntity" type="entity-auto">
                            <in-parameters><auto-parameters/></in-parameters>
                        </service>
                        <service verb="store" noun="moqui.test.TestEntity" type="entity-auto">
                            <in-parameters><auto-parameters/></in-parameters>
                        </service>
                    </services>"#,
            );
            assert!(crate::service::lint(&[path]).unwrap().is_empty());
        }
        for verb in ["create", "update", "store"] {
            let id = format!("empty-{verb}");
            if verb == "update" {
                let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
                row.set("testId", Value::string(&id));
                row.set("testMedium", Value::string("clear me"));
                row.set("testLong", Value::string("keep me"));
                row.create(&facade).unwrap();
            }
            let params = BTreeMap::from([
                ("testId".to_string(), Value::string(&id)),
                ("testMedium".to_string(), Value::string("")),
                ("testIndicator".to_string(), Value::string(" ")),
            ]);
            super::sync_checked(
                &format!("{verb}#moqui.test.TestEntity"),
                &params,
                &super::CallOptions::default(),
            )
            .unwrap();
            let stored = facade
                .find("moqui.test.TestEntity")
                .unwrap()
                .eq("testId", Value::string(&id))
                .use_cache(false)
                .one()
                .unwrap()
                .unwrap();
            assert_eq!(
                stored.get("testMedium"),
                Some(&Value::Null),
                "{verb}, declared={declared}"
            );
            assert_eq!(stored.get("testIndicator"), Some(&Value::string(" ")));
            if verb == "update" {
                assert_eq!(stored.get("testLong"), Some(&Value::string("keep me")));
            }
        }
    }
}

#[test]
fn missing_required_parameter_is_named() {
    let path = write_fixture(
        "required",
        r#"<services>
                <service verb="need" noun="Value">
                    <in-parameters><parameter name="amount" required="true"/></in-parameters>
                </service>
            </services>"#,
    );
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    // As Java: the service does not run, the call returns nothing, and the error is a validation error on the
    // field, which a form shows beside it.
    let out = sync("need#Value", &BTreeMap::new()).unwrap();
    assert!(out.is_empty(), "{out:?}");
    let (errors, validation) = ExecutionContext::with_current(|ec| {
        let messages = ec.message();
        (messages.errors().to_vec(), messages.validation_errors().to_vec())
    })
    .unwrap();
    // Java's text, which names no field: the validation error carries it, and the errors string writes it with the
    // field and service, as Java's `toStringPretty`.
    assert_eq!(errors, ["Field cannot be empty"]);
    let text = ExecutionContext::with_current(|ec| ec.message().errors_string()).unwrap();
    assert_eq!(
        text,
        format!(
            "Field cannot be empty(for field Amount of service {}",
            moqui_lib::string::camel_case_to_pretty("need#Value")
        )
    );
    assert_eq!(validation.len(), 1);
    assert_eq!(
        (
            validation[0].field.as_str(),
            validation[0].service.as_str(),
            validation[0].message.as_str()
        ),
        ("amount", "need#Value", "Field cannot be empty")
    );
}

#[test]
fn held_fail_semaphore_errors() {
    let path = write_fixture(
        "semaphore",
        r#"<services>
                <service verb="lock" noun="Row" semaphore="fail">
                    <in-parameters><parameter name="note"/></in-parameters>
                </service>
            </services>"#,
    );
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(tape);
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let key = crate::service::semaphore::lock_key("lock#Row", "_NA_");
    crate::cluster::lock::Name::new("ServiceSemaphore", &key)
        .claim(&facade, "other", std::time::Duration::from_secs(60))
        .unwrap()
        .unwrap();
    let err = sync("lock#Row", &BTreeMap::new()).unwrap_err();
    let text = err.to_string();
    // Java's text, with the holder's thread
    assert!(
        text.contains("An instance of service semaphore lock#Row with parameter value [_NA_] is already running (thread [other], locked at "),
        "{text}"
    );
    assert!(
        text.contains("and it is setup to fail on semaphore conflict."),
        "{text}"
    );
    assert!(!text.contains("actions not run"), "{text}");
}

#[test]
fn a_stale_semaphore_is_taken_over_and_its_old_owner_cannot_free_the_new_hold() {
    let path = write_fixture(
        "semaphore-takeover",
        r#"<services><service verb="guard" noun="Row" semaphore="fail"/></services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let mut patient =
        crate::service::define::ServiceDef::clone(&crate::service::define::find("guard#Row").expect("registered"));
    patient.semaphore_ignore = std::time::Duration::from_secs(3600);
    let none = BTreeMap::new();

    let first = crate::service::semaphore::take(&patient, &none, &facade)
        .unwrap()
        .expect("first hold");
    assert!(
        crate::service::semaphore::take(&patient, &none, &facade).is_err(),
        "held"
    );
    // Expire the held lease explicitly. A 1 ms lease can lapse before even the first contention check.
    let mut held = facade
        .find("moqui.server.NamedLock")
        .unwrap()
        .eq("lockScope", Value::string("ServiceSemaphore"))
        .one()
        .unwrap()
        .expect("the service holds its lease");
    held.set("leaseExpireDate", crate::user::stamp_value(1));
    held.update(&facade).unwrap();
    let second = crate::service::semaphore::take(&patient, &none, &facade)
        .unwrap()
        .expect("takes over the stale hold");
    // The first holder finishing late must not free the second holder's lock.
    drop(first);
    assert!(
        crate::service::semaphore::take(&patient, &none, &facade).is_err(),
        "still held by the second"
    );
    drop(second);
    crate::service::semaphore::take(&patient, &none, &facade)
        .unwrap()
        .expect("free once the owner is done");
}

#[test]
fn inline_actions_find_and_create_rows() {
    let path = write_fixture(
        "inline",
        r#"<services>
                <service verb="copy" noun="Row">
                    <in-parameters><parameter name="seedId"/></in-parameters>
                    <out-parameters><parameter name="foundId"/></out-parameters>
                    <actions>
                        <entity-find entity-name="moqui.test.TestEntity" list="found">
                            <econdition field-name="testId" from="seedId"/>
                        </entity-find>
                        <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                        <script>made.set("testId", "B"); made.set("testMedium", "made"); foundId = found.get(0).get("testId");</script>
                        <entity-create value-field="made"/>
                    </actions>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    let mut seed = facade.make_value("moqui.test.TestEntity").unwrap();
    seed.set("testId", Value::string("A"));
    seed.set("testMedium", Value::string("seed"));
    seed.create(&facade).unwrap();
    let mut params = BTreeMap::new();
    params.insert("seedId".into(), Value::string("A"));
    let out = sync("copy#Row", &params).unwrap();
    assert_eq!(out.get("foundId").and_then(Value::as_str), Some("A"));
    let seed_row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("A"))
        .one()
        .unwrap()
        .expect("seed row");
    let made_row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("B"))
        .one()
        .unwrap()
        .expect("created row");
    assert_eq!(seed_row.get("testMedium").and_then(Value::as_str), Some("seed"));
    assert_eq!(made_row.get("testMedium").and_then(Value::as_str), Some("made"));
}

fn seeded_context(tape_rows: &[(&str, &str)]) -> (crate::entity::EntityFacade, crate::context::ExecutionContext) {
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        for (id, medium) in tape_rows {
            let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
            row.set("testId", Value::string(*id));
            row.set("testMedium", Value::string(*medium));
            row.create(&facade).unwrap();
        }
    }
    (facade, ctx)
}

#[test]
fn service_failures_identify_owning_actions_and_rust_origin() {
    let path = write_fixture(
        "source-locations",
        "<services>\n<service verb=\"locate\" noun=\"Failure\">\n<actions><script><![CDATA[\nconst location = 'component://MissingDiagnostics/screen/A.xml';\nec.resource.getLocationText(location);\n]]></script></actions>\n</service>\n</services>",
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    // As Java's, the failure is recorded in the message facade and the call returns its empty results. The facade
    // has the message for the client; the server log has where it came from.
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let out = tracing::subscriber::with_default(crate::testing::LogSubscriber(std::sync::Arc::clone(&lines)), || {
        sync("locate#Failure", &BTreeMap::new())
    })
    .expect("a body failure is recorded, not returned");
    assert!(out.is_empty(), "{out:?}");
    let errors = ctx.message().errors().join("\n");
    assert_eq!(
        errors,
        "Error: component MissingDiagnostics is not registered for location component://MissingDiagnostics/screen/A.xml"
    );
    let diagnostic = lines.lock().unwrap().join("\n");
    assert!(
        diagnostic.contains(&format!("{}#actions-3-1.generated.js:", path.display())),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("Rust: crates/moqui-core/src/context/resource.rs:"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("in service locate#Failure"), "{diagnostic}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn action_outputs_reach_out_parameters_without_script_assignment() {
    let path = write_fixture(
        "outputs",
        r#"<services>
                <service verb="probe" noun="Row">
                    <in-parameters><parameter name="testId"/></in-parameters>
                    <out-parameters>
                        <parameter name="foundCount" type="Integer"/><parameter name="oneMedium"/>
                        <parameter name="lastId"/><parameter name="cmp"/>
                    </out-parameters>
                    <actions>
                        <entity-find entity-name="moqui.test.TestEntity" list="found">
                            <econdition field-name="testId" from="testId"/>
                        </entity-find>
                        <entity-find-one entity-name="moqui.test.TestEntity" value-field="oneRow"/>
                        <set field="foundCount" from="found.length"/>
                        <set field="oneMedium" from="oneRow.get('testMedium')"/>
                        <iterate list="found" entry="row"><set field="lastId" from="row.get('testId')"/></iterate>
                        <if><condition><compare field="foundCount" operator="greater" value="0" type="Integer"/></condition>
                            <then><set field="cmp" value="yes"/></then></if>
                    </actions>
                </service>
            </services>"#,
    );
    let (_facade, ctx) = seeded_context(&[("A", "alpha")]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("testId".into(), Value::string("A"));
    let out = sync("probe#Row", &params).unwrap();
    assert_eq!(
        out.get("foundCount").map(moqui_lib::object::to_plain_string).as_deref(),
        Some("1"),
        "{out:?}"
    );
    assert_eq!(out.get("oneMedium").and_then(Value::as_str), Some("alpha"));
    assert_eq!(out.get("lastId").and_then(Value::as_str), Some("A"));
    assert_eq!(out.get("cmp").and_then(Value::as_str), Some("yes"));
    // The callee's names do not leak into the caller's frame.
    assert!(crate::script::context_value("foundCount").is_none());
}

#[test]
fn service_call_action_passes_parameters_and_merges_out_map() {
    let path = write_fixture(
        "nested-call",
        r#"<services>
                <service verb="double" noun="Num">
                    <in-parameters><parameter name="x" type="Integer"/></in-parameters>
                    <out-parameters><parameter name="y" type="Integer"/></out-parameters>
                    <actions><set field="y" from="x + x"/></actions>
                </service>
                <service verb="outer" noun="Num">
                    <in-parameters><parameter name="n" type="Integer"/></in-parameters>
                    <out-parameters><parameter name="answer" type="Integer"/><parameter name="after"/></out-parameters>
                    <actions>
                        <service-call name="double#Num" out-map="res"><field-map field-name="x" from="n"/></service-call>
                        <set field="answer" from="res.y"/>
                        <service-call name="nothing#Here" ignore-error="true"/>
                        <set field="after" value="ran"/>
                    </actions>
                </service>
                <service verb="onto" noun="Context">
                    <in-parameters><parameter name="n" type="Integer"/></in-parameters>
                    <out-parameters><parameter name="answer" type="Integer"/></out-parameters>
                    <actions>
                        <service-call name="double#Num" out-map="context"><field-map field-name="x" from="n"/></service-call>
                        <set field="answer" from="y"/>
                    </actions>
                </service>
                <service verb="stops" noun="Num">
                    <out-parameters><parameter name="after"/></out-parameters>
                    <actions>
                        <service-call name="nothing#Here"/>
                        <set field="after" value="ran"/>
                    </actions>
                </service>
            </services>"#,
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("n".into(), Value::I32(21));
    let out = sync("outer#Num", &params).unwrap();
    assert_eq!(
        out.get("answer").map(moqui_lib::object::to_plain_string).as_deref(),
        Some("42"),
        "{out:?}"
    );
    assert_eq!(out.get("after").and_then(Value::as_str), Some("ran"));
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    // out-map="context", the default of a transition's service-call: the results go on the stack by name
    let out = sync("onto#Context", &params).unwrap();
    assert_eq!(
        out.get("answer").map(moqui_lib::object::to_plain_string).as_deref(),
        Some("42"),
        "{out:?}"
    );
    let out = sync("stops#Num", &BTreeMap::new()).unwrap();
    assert!(!out.contains_key("after"), "an unignored error stops the actions");
    assert!(ctx.message().errors().iter().any(|text| text.contains("nothing#Here")));
}

#[test]
fn message_errors_roll_back_but_return_the_results() {
    let path = write_fixture(
        "message-error",
        r#"<services>
                <service verb="halfway" noun="Row">
                    <out-parameters><parameter name="note"/></out-parameters>
                    <actions>
                        <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                        <script>made.set("testId", "ROLLED"); note = "ran";</script>
                        <entity-create value-field="made"/>
                        <message error="true">boom</message>
                    </actions>
                </service>
            </services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let out = sync("halfway#Row", &BTreeMap::new()).expect("the call itself did not fail");
    assert_eq!(out.get("note").and_then(Value::as_str), Some("ran"));
    assert_eq!(ctx.message().errors(), ["boom"]);
    let rows = facade.find("moqui.test.TestEntity").unwrap().list().unwrap();
    assert_eq!(rows.len(), 0, "the create was rolled back with the message error");
}

/// A call beside work that goes on: what the service left as an error message is the call's error, and the messages that
/// were there stay as they were.
#[test]
fn a_call_apart_answers_its_errors_and_leaves_none_behind() {
    let path = write_fixture(
        "apart",
        r#"<services>
                <service verb="say" noun="Apart">
                    <in-parameters><parameter name="how"/></in-parameters>
                    <out-parameters><parameter name="note"/></out-parameters>
                    <actions><script>
                        if (how === "throw") throw new Error("late boom")
                        if (how === "message") ec.message.addError("boom")
                        note = "said"
                    </script></actions>
                </service>
            </services>"#,
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    ctx.message().add_error("from before");
    let say = |how: &str| {
        let parameters = BTreeMap::from([("how".to_string(), Value::string(how))]);
        super::sync_apart("say#Apart", parameters, &super::CallOptions::default())
    };
    let thrown = say("throw").unwrap_err().to_string();
    assert!(thrown.contains("late boom"), "{thrown}");
    let left = say("message").unwrap_err().to_string();
    assert!(left.contains("boom") && !left.contains("from before"), "{left}");
    let said = say("well").unwrap();
    assert_eq!(said.get("note").and_then(Value::as_str), Some("said"));
    assert_eq!(ctx.message().errors(), ["from before"]);
}

/// Java's `ServiceCallback`, recording what it hears.
struct Heard(Mutex<Vec<String>>);

impl super::ServiceCallback for Heard {
    fn receive_result(&self, _context: &BTreeMap<String, Value>, result: &BTreeMap<String, Value>) {
        self.0.lock().unwrap().push(format!("result {}", result.len()));
    }
    fn receive_error(&self, _context: &BTreeMap<String, Value>, error: &moqui_lib::error::Error) {
        self.0.lock().unwrap().push(format!("error {}", error.message()));
    }
}

/// As Java's `callSingle`: a failing body is recorded in the message facade, the callbacks hear of the error, the
/// transaction rolls back (and its tx-rollback rules run), the post-commit rules that run on error get an empty
/// result map, and the call returns that empty map.
#[test]
fn a_body_failure_is_recorded_rolled_back_and_returns_empty_results() {
    let path = write_fixture(
        "body-failure",
        r#"<services>
                <service verb="break" noun="Late">
                    <out-parameters><parameter name="note"/></out-parameters>
                    <actions>
                        <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                        <script>made.set("testId", "ROLLED"); note = "ran";</script>
                        <entity-create value-field="made"/>
                        <script>throw new Error("late boom")</script>
                    </actions>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="break#Late" when="post-commit">
                        <actions><script>ec.message.addMessage("plain")</script></actions>
                    </seca>
                    <seca service="break#Late" when="post-commit" run-on-error="true">
                        <actions><script>ec.message.addMessage("cleanup " + (results == null ? "none" : JSON.stringify(results)))</script></actions>
                    </seca>
                    <seca service="break#Late" when="tx-rollback">
                        <actions>
                            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                            <script>made.set("testId", "ROLLBACK_RULE")</script>
                            <entity-create value-field="made"/>
                        </actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade.clone());
    let heard = Arc::new(Heard(Mutex::new(Vec::new())));
    super::register_callback("break#Late", heard.clone());
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let out = sync("break#Late", &BTreeMap::new()).expect("a body failure is recorded, not returned");
    assert!(out.is_empty(), "{out:?}");
    // the message only: the generated line and the service it ran in are in the log (service_failures_identify_...)
    let errors = ctx.message().errors().to_vec();
    assert_eq!(errors, ["Error: late boom"]);
    assert_eq!(ctx.message().messages(), ["cleanup {}"]);
    let heard = heard.0.lock().unwrap().clone();
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert!(
        heard[0].starts_with("error ") && heard[0].contains("late boom"),
        "{heard:?}"
    );
    let find = |id: &str| {
        facade
            .find("moqui.test.TestEntity")
            .unwrap()
            .eq("testId", Value::string(id))
            .one()
            .unwrap()
    };
    assert!(find("ROLLED").is_none(), "the create was rolled back");
    assert!(find("ROLLBACK_RULE").is_some(), "the tx-rollback rule ran");
}

/// As Java's `finally`: a commit that fails is recorded in the message facade, after the callbacks heard the
/// results, and the call returns those results; the post-commit rules that run on error get them too.
#[test]
fn a_commit_failure_is_recorded_and_returns_the_results() {
    let path = write_fixture(
        "commit-failure",
        r#"<services>
                <service verb="refuse" noun="Commit" type="rust" location="test::refuse_commit">
                    <out-parameters><parameter name="note"/></out-parameters>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory()
        .register_service("test::refuse_commit", |ec, _info, _parameters| {
            let facade = ec.factory().entity().expect("an entity facade");
            let mut row = facade.make_value("moqui.test.TestEntity")?;
            row.set("testId", Value::string("UNCOMMITTED"));
            row.create(&facade)?;
            // A hook that runs before the commit, as the data feed's insert does, and fails it.
            facade
                .transactions_for("moqui.test.TestEntity")?
                .on_feed_insert(|_| Err(moqui_lib::error::Error::new("feed insert refused")))?;
            Ok(BTreeMap::from([("note".to_string(), Value::string("ran"))]))
        })
        .unwrap();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="refuse#Commit" when="post-commit" run-on-error="true">
                        <actions><script>ec.message.addMessage("cleanup " + JSON.stringify(results))</script></actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade.clone());
    let heard = Arc::new(Heard(Mutex::new(Vec::new())));
    super::register_callback("refuse#Commit", heard.clone());
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    let out = sync("refuse#Commit", &BTreeMap::new()).expect("a commit failure is recorded, not returned");
    assert_eq!(out.get("note").and_then(Value::as_str), Some("ran"));
    let errors = ctx.message().errors().join("\n");
    assert!(errors.contains("feed insert refused"), "{errors}");
    assert_eq!(ctx.message().messages(), [r#"cleanup {"note":"ran"}"#]);
    assert_eq!(*heard.0.lock().unwrap(), ["result 1"]);
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("UNCOMMITTED"))
        .one()
        .unwrap();
    assert!(row.is_none(), "the write was rolled back");
}

/// MD5-5: how a failed body is recorded, a fault (a web answer of 500, which a client retries) or a refusal (400). A
/// transaction marked rollback-only without a word (a deadline, a statement error the body caught) is a fault; a
/// rollback-only error after the body's refusals is theirs. A throw after a refusal is a fault unless it restates the
/// refusal. A tool this package leaves out is a refusal.
#[test]
fn a_failed_body_is_a_fault_unless_it_restates_its_refusals() {
    let path = write_fixture(
        "md5-5-kinds",
        r#"<services>
                <service verb="mark" noun="Silently" type="rust" location="test::mark_silently"/>
                <service verb="refuse" noun="ThenRollbackOnly" type="rust" location="test::refuse_then_rollback_only"/>
                <service verb="missing" noun="Tool" type="rust" location="test::missing_tool"/>
                <service verb="refuse" noun="ThenFail">
                    <actions><script>ec.message.addError('Item 2 is not in stock')
                        throw new Error('deadlock detected')</script></actions>
                </service>
                <service verb="refuse" noun="ThenRestate">
                    <actions><script>ec.message.addError('Item 2 is not in stock')
                        throw new Error(ec.message.errorsString)</script></actions>
                </service>
                <service verb="refuse" noun="Marked">
                    <actions><script>ec.message.addError('Item 2 is not in stock')
                        throw Object.assign(new Error(ec.message.errorsString), ec.message.errorMark())</script></actions>
                </service>
                <service verb="refuse" noun="Nested">
                    <actions><script>ec.service.sync().name('refuse#Marked').call()
                        throw Object.assign(new Error(ec.message.errorsString), ec.message.errorMark())</script></actions>
                </service>
                <service verb="refuse" noun="Inner">
                    <actions><script>ec.message.addError('Item 3 is on hold')</script></actions>
                </service>
                <service verb="refuse" noun="ThenTouch">
                    <actions><script>ec.service.sync().name('refuse#Inner').call()
                        ec.entity.find('moqui.test.TestEntity').list()</script></actions>
                </service>
                <service verb="refuse" noun="Twice">
                    <actions><script>ec.message.addError('Item 1 is not in stock')
                        ec.message.addError('Item 2 is not in stock')
                        throw new Error(ec.message.errorsString)</script></actions>
                </service>
                <service verb="refuse" noun="TwiceRestateOne">
                    <actions><script>ec.message.addError('Item 1 is not in stock')
                        ec.message.addError('Item 2 is not in stock')
                        throw new Error('Item 1 is not in stock')</script></actions>
                </service>
                <service verb="refuse" noun="Indented">
                    <actions><script>ec.message.addError('Item 2 is not in stock')
                        throw new Error('Could not place the order:\n    Item 2  is not in stock  ')</script></actions>
                </service>
                <service verb="refuse" noun="Short">
                    <actions><script>ec.message.addError('a')
                        throw new Error('deadlock detected: a lock was not granted')</script></actions>
                </service>
                <service verb="deny" noun="Marked">
                    <actions><script>throw Object.assign(new Error('NAME_REQUIRED: Give it a name'), {reason: 'NAME_REQUIRED', moquiRefusal: true})</script></actions>
                </service>
                <service verb="clear" noun="ThenThrow">
                    <actions><script>ec.service.sync().name('refuse#Inner').call()
                        const errors = ec.message.errorsString
                        const refused = !ec.message.hasFault()
                        ec.message.clearErrors()
                        throw Object.assign(new Error(errors), refused ? {moquiRefusal: true} : {})</script></actions>
                </service>
                <service verb="deny" noun="Helper">
                    <actions><script>ec.message.addError('Not your record', 'Unauthorized')
                        const mark = ec.message.errorMark()
                        const errors = ec.message.errorsString
                        ec.message.clearErrors()
                        throw Object.assign(new Error(errors), mark)</script></actions>
                </service>
                <service verb="outer" noun="IgnoringHelper">
                    <out-parameters><parameter name="after"/></out-parameters>
                    <actions>
                        <service-call name="deny#Helper" ignore-error="true"/>
                        <set field="after" value="ran"/>
                    </actions>
                </service>
                <service verb="deny" noun="Thrown">
                    <actions><script>throw Object.assign(new Error('Not your record'), {moquiErrorKind: 'Unauthorized'})</script></actions>
                </service>
                <service verb="outer" noun="IgnoringThrown">
                    <out-parameters><parameter name="after"/></out-parameters>
                    <actions>
                        <service-call name="deny#Thrown" ignore-error="true"/>
                        <set field="after" value="ran"/>
                    </actions>
                </service>
                <service verb="signin" noun="Helper">
                    <actions><script>ec.message.addError('Sign in to see this record', 'AuthenticationRequired')
                        const mark = ec.message.errorMark()
                        const errors = ec.message.errorsString
                        ec.message.clearErrors()
                        throw Object.assign(new Error(errors), mark)</script></actions>
                </service>
                <service verb="deny" noun="Recorded">
                    <actions><script>ec.message.addError('Not your record', 'Unauthorized')</script></actions>
                </service>
                <service verb="fault" noun="Recorded">
                    <actions><script>ec.message.addFault('The mail server did not answer')</script></actions>
                </service>
                <service verb="validate" noun="ThenRestate">
                    <actions><script>ec.message.addValidationError(null, 'quantity', null, 'Enter a quantity', null)
                        throw new Error(ec.message.errorsString)</script></actions>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory()
        .register_service("test::mark_silently", |ec, _info, _parameters| {
            let facade = ec.factory().entity().expect("an entity facade");
            // as the deadline timer and a caught statement error do: marked, nothing recorded
            facade
                .transactions_for("moqui.test.TestEntity")?
                .set_rollback_only("transaction deadline exceeded")?;
            Ok(BTreeMap::new())
        })
        .unwrap();
    ctx.factory()
        .register_service("test::refuse_then_rollback_only", |ec, _info, _parameters| {
            ec.message().add_error("Item 2 is not in stock");
            Err(
                crate::context::Error::of_kind(crate::context::ErrorKind::RollbackOnly, "transaction is rollback-only")
                    .into(),
            )
        })
        .unwrap();
    ctx.factory()
        .register_service("test::missing_tool", |_ec, _info, _parameters| {
            Err(moqui_lib::error::Error::new("git is not built into this host"))
        })
        .unwrap();
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    let fault_of = |name: &str| {
        sync(name, &BTreeMap::new()).expect("recorded, not returned");
        let errors = ctx.message().errors().join("\n");
        assert!(!errors.is_empty(), "{name} recorded nothing");
        let fault = ctx.message().has_fault();
        ctx.message().clear_errors();
        (fault, errors)
    };
    let (fault, errors) = fault_of("mark#Silently");
    assert!(fault, "a silent rollback-only is a fault: {errors}");
    let (fault, errors) = fault_of("refuse#ThenRollbackOnly");
    assert!(!fault, "rollback-only after a refusal is the refusal's: {errors}");
    let (fault, errors) = fault_of("refuse#ThenFail");
    assert!(
        fault,
        "a throw after a refusal that does not restate it is a fault: {errors}"
    );
    let (fault, errors) = fault_of("refuse#ThenRestate");
    assert!(!fault, "a throw that restates the refusal is one: {errors}");
    assert_eq!(errors, "Item 2 is not in stock", "recorded once");
    for name in ["refuse#Marked", "refuse#Nested"] {
        let (fault, errors) = fault_of(name);
        assert!(!fault, "{name}: {errors}");
        assert_eq!(
            errors, "Item 2 is not in stock",
            "{name}: once, over each service it passes"
        );
    }
    let (fault, errors) = fault_of("missing#Tool");
    assert!(!fault, "a tool not built in is a refusal: {errors}");
    // a script body whose inner service refused (marking the transaction) and then touches an entity: the rollback-only
    // error crosses the script with its kind, and is the refusal's
    let (fault, errors) = fault_of("refuse#ThenTouch");
    assert!(
        errors.contains("rollback-only"),
        "the body met the rollback-only transaction: {errors}"
    );
    assert!(
        !fault,
        "rollback-only in a script after a refusal is the refusal's: {errors}"
    );
    let (fault, errors) = fault_of("refuse#Twice");
    assert!(!fault, "a throw restating several refusals: {errors}");
    assert_eq!(
        errors, "Item 1 is not in stock\nItem 2 is not in stock",
        "each recorded once"
    );
    let (fault, errors) = fault_of("refuse#TwiceRestateOne");
    assert!(fault, "a throw restating only one of two refusals: {errors}");
    let (fault, errors) = fault_of("refuse#Indented");
    assert!(
        !fault,
        "a restating line is compared with its whitespace collapsed: {errors}"
    );
    assert!(
        errors.contains("Could not place the order"),
        "what the throw adds is kept: {errors}"
    );
    let (fault, errors) = fault_of("refuse#Short");
    assert!(
        fault,
        "a short refusal matches a whole line only, not a part of one: {errors}"
    );
    let (fault, errors) = fault_of("validate#ThenRestate");
    assert!(
        !fault,
        "a throw restating a validation error as errorsString writes it: {errors}"
    );
    // a throw marked a refusal with no kind of its own (Mantle's denied(), a helper that cleared refusals it throws)
    let (fault, errors) = fault_of("deny#Marked");
    assert!(!fault, "a throw marked moquiRefusal is a refusal: {errors}");
    let (fault, errors) = fault_of("clear#ThenThrow");
    assert!(!fault, "refusals cleared and thrown marked: {errors}");
    // a helper's authorization refusal it cleared and threw with errorMark() is a refusal recorded, not the framework's
    // authorization failure, which would pass the caller's ignore-error (MD5-5)
    let out = sync("outer#IgnoringHelper", &BTreeMap::new()).expect("the caller goes on");
    assert_eq!(out.get("after").and_then(Value::as_str), Some("ran"));
    ctx.message().clear_errors();
    sync("deny#Helper", &BTreeMap::new()).expect("recorded, not returned");
    let class = ctx.message().class_since(crate::context::ErrorMark::default());
    assert_eq!(
        class,
        Some(crate::context::ErrorClass::Unauthorized),
        "still a 403: {:?}",
        ctx.message().errors()
    );
    ctx.message().clear_errors();
    // an application's own Unauthorized thrown out of a script service is recorded, a 403, and the caller goes on: only
    // the framework's authorization failure (its moquiDenied) passes an ignore-error
    let out = sync("outer#IgnoringThrown", &BTreeMap::new()).expect("the caller goes on");
    assert_eq!(out.get("after").and_then(Value::as_str), Some("ran"));
    ctx.message().clear_errors();
    sync("deny#Thrown", &BTreeMap::new()).expect("recorded, not returned");
    let class = ctx.message().class_since(crate::context::ErrorMark::default());
    assert_eq!(
        class,
        Some(crate::context::ErrorClass::Unauthorized),
        "{:?}",
        ctx.message().errors()
    );
    ctx.message().clear_errors();
    // a helper's sign-in refusal cleared and thrown with errorMark() keeps its kind: a 401, not a 400
    sync("signin#Helper", &BTreeMap::new()).expect("recorded, not returned");
    let class = ctx.message().class_since(crate::context::ErrorMark::default());
    assert_eq!(
        class,
        Some(crate::context::ErrorClass::AuthenticationRequired),
        "{:?}",
        ctx.message().errors()
    );
    ctx.message().clear_errors();
    // a checked call that throws its recorded errors: Unprocessable only when they are all refusals
    let checked = |name: &str| {
        let options = super::CallOptions {
            throw_on_error: true,
            ..Default::default()
        };
        let kind = super::sync_checked(name, &BTreeMap::new(), &options)
            .expect_err(name)
            .kind();
        ctx.message().clear_errors();
        kind
    };
    assert_eq!(checked("refuse#Inner"), crate::context::ErrorKind::Unprocessable);
    assert_eq!(checked("fault#Recorded"), crate::context::ErrorKind::General);
    // the user's own missing permission keeps its kind: a 403 with its reason, which an outbox fails as not allowed
    assert_eq!(checked("deny#Recorded"), crate::context::ErrorKind::Unauthorized);
    // a tolerant call takes the errors back and keeps what they were, so a caller that records its error again (a
    // shell provider's mutation) records a fault as a fault
    let tolerant = |name: &str| {
        let err = crate::service::shell::call_tolerant(name, &BTreeMap::new()).expect_err(name);
        assert!(ctx.message().errors().is_empty(), "{name}: taken back");
        ctx.message().add_caught(&err);
        let fault = ctx.message().has_fault();
        ctx.message().clear_errors();
        fault
    };
    assert!(!tolerant("refuse#ThenRestate"), "refusals stay a refusal");
    assert!(tolerant("refuse#ThenFail"), "a fault stays a fault");
}

/// An interface cannot be run: as Java, an error before the call's transaction, so no post-commit rule runs.
#[test]
fn an_interface_service_is_an_error_before_it_runs() {
    let path = write_fixture(
        "interface",
        r#"<services>
                <service verb="shell" noun="Only" type="interface"/>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="shell#Only" when="post-commit" run-on-error="true">
                        <actions><script>ec.message.addMessage("cleanup")</script></actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let err = sync("shell#Only", &BTreeMap::new()).unwrap_err();
    assert!(err.message().contains("is an interface and cannot be run"), "{err}");
    assert!(ctx.message().messages().is_empty(), "{:?}", ctx.message().messages());
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
}

/// An internal service runs for another service and for nothing else: a call of a request, of a screen, of a job and of an
/// agent's tool are all the outermost call.
#[test]
fn an_internal_service_runs_for_another_service_alone() {
    let path = write_fixture(
        "internal",
        r#"<services>
                <service verb="read" noun="Unchecked" internal="true">
                    <out-parameters><parameter name="found"/></out-parameters>
                    <actions><set field="found" value="yes"/></actions>
                </service>
                <service verb="read" noun="Checked">
                    <out-parameters><parameter name="found"/></out-parameters>
                    <actions><service-call name="read#Unchecked" out-map="context"/></actions>
                </service>
                <service verb="read" noun="Scripted">
                    <out-parameters><parameter name="found"/></out-parameters>
                    <actions><script>found = ec.service.sync().name("read#Unchecked").requireNewTransaction(true).call().found</script></actions>
                </service>
            </services>"#,
    );
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(crate::testing::open());
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let refused = [
        sync("read#Unchecked", &BTreeMap::new()).unwrap_err(),
        super::ToolService::of("read#Unchecked").err().unwrap(),
    ];
    for err in refused {
        assert!(err.message().contains("is internal"), "{err}");
    }
    // a script's call says so in the messages
    let out = crate::script::eval_value("ec.service.sync().name('read#Unchecked').call()").unwrap();
    assert!(out.is_null(), "{out:?}");
    assert!(ctx.message().errors().concat().contains("is internal"));
    ctx.message().clear_errors();
    for name in ["read#Checked", "read#Scripted"] {
        let out = sync(name, &BTreeMap::new()).unwrap();
        assert_eq!(out.get("found").and_then(Value::as_str), Some("yes"), "{name}");
    }
}

#[test]
fn parameters_are_converted_then_checked_and_defaults_apply() {
    let path = write_fixture(
        "validation",
        r#"<services>
                <service verb="typed" noun="Input">
                    <in-parameters>
                        <parameter name="count" type="Integer"><number-range min="1" max="10"/></parameter>
                        <parameter name="label"/>
                        <parameter name="rich" allow-html="any"/>
                        <parameter name="careful" allow-html="safe"/>
                        <parameter name="calc" type="Integer" default="2 + 3"/>
                        <parameter name="tpl" default-value="${label}-suffix"/>
                        <parameter name="later" type="Integer"/>
                        <parameter name="sum" type="Integer" default="calc + later"/>
                    </in-parameters>
                </service>
            </services>"#,
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let text = |value: &str| Value::string(value);
    let call = |pairs: &[(&str, Value)]| {
        let params: BTreeMap<String, Value> = pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        crate::service::validate("typed#Input", &params)
    };

    let ok = call(&[("count", text("7")), ("label", text("hi"))]).unwrap();
    assert_eq!(ok.get("count"), Some(&Value::I32(7)), "converted to the declared type");
    assert_eq!(ok.get("calc"), Some(&Value::I32(5)), "default expression");
    assert_eq!(
        ok.get("tpl").and_then(Value::as_str),
        Some("hi-suffix"),
        "default-value expands"
    );
    // A default sees the parameters before it as cleaned: a default, and a number converted after the first default.
    let summed = call(&[("label", text("hi")), ("later", text("4"))]).unwrap();
    assert_eq!(summed.get("sum"), Some(&Value::I32(9)), "{summed:?}");

    let bad = call(&[("count", text("abc"))]).unwrap_err();
    assert!(
        bad.to_string()
            .contains("Value entered (abc) could not be converted to a Integer"),
        "{bad}"
    );
    let range = call(&[("count", text("11"))]).unwrap_err();
    assert!(
        range.to_string().contains("count"),
        "a range check sees the converted number: {range}"
    );

    let html = call(&[("label", text("<b>x</b>"))]).unwrap_err();
    assert!(html.to_string().contains("HTML not allowed"), "{html}");
    call(&[("rich", text("<b>x</b>"))]).expect("allow-html any");
    let cleaned = call(&[(
        "careful",
        text(r#"<b onclick="x()">hi</b><script>bad()</script> <a href="javascript:evil()">l</a> <img src="http://h/i.png" onerror="x()">"#),
    )])
    .expect("safe cleans instead of rejecting");
    let out = cleaned.get("careful").and_then(Value::as_str).unwrap().to_string();
    assert!(out.contains("<b>hi</b>"), "{out}");
    assert!(
        !out.contains("script") && !out.contains("bad()") && !out.contains("onclick"),
        "{out}"
    );
    assert!(!out.contains("javascript:") && !out.contains("onerror"), "{out}");
    assert!(out.contains(r#"src="http://h/i.png""#), "{out}");
    let link = call(&[("careful", text(r#"<a href="https://example.com/">go</a>"#))]).unwrap();
    let link = link.get("careful").and_then(Value::as_str).unwrap().to_string();
    assert!(link.contains(r#"rel="noopener noreferrer""#), "{link}");
    let plain = call(&[("careful", text("a & b, no markup"))]).unwrap();
    assert_eq!(plain.get("careful").and_then(Value::as_str), Some("a & b, no markup"));
}

#[test]
fn an_update_service_with_auto_parameters_accepts_a_changed_field() {
    let (facade, ctx) = seeded_context(&[("U1", "before")]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("testId".into(), Value::string("U1"));
    params.insert("testMedium".into(), Value::string("after"));
    sync("update#moqui.test.TestEntity", &params).expect("update by primary key with a changed field");
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("U1"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(row.get("testMedium").and_then(Value::as_str), Some("after"));
}

/// Java's entity-auto `update`: only the fields passed are written, and a `statusId` is checked against the stored
/// status (read when the update runs, so after any change since a caller read the row), which the results give as
/// `oldStatusId`.
#[test]
fn an_entity_auto_update_writes_the_fields_passed_and_checks_the_stored_status() {
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let entity = "moqui.service.message.SystemMessage";
    let mut row = facade.make_value(entity).unwrap();
    row.set("systemMessageId", Value::string("M1"));
    row.set("statusId", Value::string("SmsgReceived"));
    row.set("messageText", Value::string("keep"));
    row.set("failCount", Value::I64(2));
    row.create(&facade).unwrap();
    for (from, to) in [("SmsgReceived", "SmsgConsumed"), ("SmsgConsumed", "SmsgConfirmed")] {
        let mut transition = facade.make_value("moqui.basic.StatusFlowTransition").unwrap();
        transition.set("statusFlowId", Value::string("Default"));
        transition.set("statusId", Value::string(from));
        transition.set("toStatusId", Value::string(to));
        transition.create(&facade).unwrap();
    }
    let read = || {
        facade
            .find(entity)
            .unwrap()
            .eq("systemMessageId", Value::string("M1"))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap()
    };
    // A caller read the row, then another changed its status.
    let mut stale = read();
    let mut other = read();
    other.set("statusId", Value::string("SmsgConsumed"));
    other.update(&facade).unwrap();
    let params = BTreeMap::from([
        ("systemMessageId".to_string(), Value::string("M1")),
        ("statusId".to_string(), Value::string("SmsgConfirmed")),
    ]);
    let out = super::sync_checked(&format!("update#{entity}"), &params, &super::CallOptions::default()).unwrap();
    assert_eq!(out.get("oldStatusId"), Some(&Value::string("SmsgConsumed")), "{out:?}");
    assert_eq!(out.get("statusChanged"), Some(&Value::Bool(true)), "{out:?}");
    let stored = read();
    assert_eq!(stored.get("statusId"), Some(&Value::string("SmsgConfirmed")));
    assert_eq!(stored.get("messageText"), Some(&Value::string("keep")));
    // The stale value changes another field; the status it read is not written back.
    stale.set("messageText", Value::string("stale"));
    stale.update(&facade).unwrap();
    assert_eq!(read().get("statusId"), Some(&Value::string("SmsgConfirmed")));
    assert_eq!(read().get("messageText"), Some(&Value::string("stale")));
    let back = BTreeMap::from([
        ("systemMessageId".to_string(), Value::string("M1")),
        ("statusId".to_string(), Value::string("SmsgReceived")),
    ]);
    let err = super::sync_checked(&format!("update#{entity}"), &back, &super::CallOptions::default()).unwrap_err();
    assert!(err.to_string().contains("Status change not allowed"), "{err}");
    assert_eq!(read().get("statusId"), Some(&Value::string("SmsgConfirmed")));
    // a row the user does not find has no status to change
    ctx.message().clear_errors();
    let absent = BTreeMap::from([
        ("systemMessageId".to_string(), Value::string("M2")),
        ("statusId".to_string(), Value::string("SmsgConfirmed")),
    ]);
    let err = super::sync_checked(&format!("update#{entity}"), &absent, &super::CallOptions::default()).unwrap_err();
    assert!(
        err.to_string().contains("Tried to update a value that does not exist"),
        "{err}"
    );
}

/// From a request a status that a flow has is not cleared, by an update or a store, and stays; a blank for a record that
/// has none, a status in no flow and a call outside a request are written as given.
#[test]
fn a_request_does_not_clear_a_status_of_a_flow() {
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let entity = "moqui.service.message.SystemMessage";
    let mut transition = facade.make_value("moqui.basic.StatusFlowTransition").unwrap();
    for (name, value) in [
        ("statusFlowId", "Default"),
        ("statusId", "SmsgConsuming"),
        ("toStatusId", "SmsgConsumed"),
    ] {
        transition.set(name, Value::string(value));
    }
    transition.create(&facade).unwrap();
    let write = |verb: &str, id: &str, status: Value| {
        let params = BTreeMap::from([
            ("systemMessageId".to_string(), Value::string(id)),
            ("statusId".to_string(), status),
        ]);
        super::sync_checked(&format!("{verb}#{entity}"), &params, &super::CallOptions::default())
    };
    let status_of = |id: &str| {
        facade
            .find(entity)
            .unwrap()
            .eq("systemMessageId", Value::string(id))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap()
            .get("statusId")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    {
        let _web = crate::web::install(BTreeMap::new());
        crate::web::set_request(
            Arc::new(crate::web::WebRequest::new("POST", "/apps/system/Message")),
            bytes::Bytes::new(),
        );
        for (id, status) in [("DONE", "SmsgConsumed"), ("LOOSE", "SmsgLoose"), ("NONE", "")] {
            write("create", id, Value::string(status)).unwrap();
        }
        for verb in ["update", "store"] {
            let refused = write(verb, "DONE", Value::string("")).expect_err("the status stays");
            assert!(refused.to_string().contains("not cleared"), "{refused}");
            ctx.message().clear_errors();
            assert_eq!(status_of("DONE").as_deref(), Some("SmsgConsumed"));
            write(verb, "DONE", Value::string("SmsgConsumed")).unwrap();
            write(verb, "NONE", Value::string("")).unwrap();
        }
        write("update", "LOOSE", Value::string("")).unwrap();
        assert_eq!(status_of("LOOSE"), None);
    }
    write("update", "DONE", Value::Null).unwrap();
    assert_eq!(status_of("DONE"), None);
}

/// A parameter for a record takes one that was found, alone, in a list or as an entry of a map, from a screen or a
/// request; what else is given for it is as if it were not given, and the service finds the record. A service passes
/// another what it has.
#[test]
fn a_parameter_for_a_record_takes_one_that_was_found() {
    let (facade, ctx) = seeded_context(&[("R1", "one"), ("R2", "two")]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let path = write_fixture(
        "record-parameters",
        r#"<services><service verb="check" noun="Records"><in-parameters>
                <parameter name="testId"/><parameter name="record" type="EntityValue"/>
                <parameter name="records" type="EntityList"/>
                <parameter name="listed" type="List"><parameter name="one" type="org.moqui.entity.EntityValue"/></parameter>
                <parameter name="given" type="Map"><parameter name="record" type="EntityValue"/><parameter name="note"/></parameter>
            </in-parameters></service></services>"#,
    );
    let (defs, failures) = super::super::define::definitions_in(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let clean = |fields: &[(&str, Value)], outside: bool| {
        let params: BTreeMap<String, Value> = fields
            .iter()
            .map(|(name, value)| ((*name).to_string(), value.clone()))
            .collect();
        super::validate::clean(&defs[0], std::borrow::Cow::Owned(params), Some(&facade), outside).unwrap()
    };
    let found = facade.find("moqui.test.TestEntity").unwrap().list().unwrap();
    let object = |value| Value::Object(moqui_lib::object::HostObject(value));
    let record = object(Arc::new(Mutex::new(found.values()[0].clone())));
    let list = object(Arc::new(found.clone()));
    let entry = |record: Value| {
        let entries = [
            ("record".to_string(), record),
            ("note".to_string(), Value::string("kept")),
        ];
        Value::Map(entries.into_iter().collect())
    };
    let kept = clean(
        &[
            ("testId", Value::string("R1")),
            ("record", record.clone()),
            ("records", list),
            ("listed", Value::List(vec![record.clone(), record.clone()])),
            ("given", entry(record.clone())),
        ],
        true,
    );
    assert_eq!(kept.len(), 5, "{kept:?}");
    let Some(Value::Map(given)) = kept.get("given") else {
        panic!("{kept:?}")
    };
    assert!(matches!(given.get("record"), Some(Value::Object(_))), "{given:?}");
    for other in [
        Value::string("R1"),
        Value::Bool(true),
        entry(Value::Null),
        Value::List(vec![Value::string("R1")]),
        Value::List(vec![record.clone(), Value::string("R1")]),
    ] {
        let fields = [
            ("testId", Value::string("R1")),
            ("record", other.clone()),
            ("records", other.clone()),
            ("listed", other.clone()),
            ("given", entry(other.clone())),
        ];
        let taken = clean(&fields, true);
        assert_eq!(taken.keys().collect::<Vec<_>>(), ["given", "testId"], "{other:?}");
        let Some(Value::Map(given)) = taken.get("given") else {
            panic!("{taken:?}")
        };
        assert_eq!(given.keys().collect::<Vec<_>>(), ["note"], "{other:?}");
    }
    let within = clean(&[("record", entry(Value::Null))], false);
    assert!(matches!(within.get("record"), Some(Value::Map(_))), "{within:?}");
}

/// The framework's staged SystemMessage status (`SmsgStaged`, ServiceEntities.xml): a staged message goes to Consuming
/// and back, or is cancelled, and goes nowhere else (Commerce F162).
#[test]
fn a_staged_system_message_moves_only_by_the_framework_transitions() {
    let (facade, ctx) = seeded_context(&[]);
    crate::testing::seed_status_flows(&facade);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let entity = "moqui.service.message.SystemMessage";
    let mut row = facade.make_value(entity).unwrap();
    row.set("systemMessageId", Value::string("ST1"));
    row.set("statusId", Value::string("SmsgStaged"));
    row.create(&facade).unwrap();
    let to = |status: &str| {
        let params = BTreeMap::from([
            ("systemMessageId".to_string(), Value::string("ST1")),
            ("statusId".to_string(), Value::string(status)),
        ]);
        super::sync_checked(&format!("update#{entity}"), &params, &super::CallOptions::default())
    };
    let err = to("SmsgConsumed").unwrap_err();
    assert!(err.to_string().contains("Status change not allowed"), "{err}");
    for status in ["SmsgConsuming", "SmsgStaged", "SmsgCancelled"] {
        to(status).unwrap_or_else(|err| panic!("to {status}: {err}"));
    }
}

#[test]
fn a_script_service_runs_its_javascript_file_and_optional_chaining_loads() {
    let script = std::env::temp_dir().join(format!("moqui-script-service-{}.js", std::process::id()));
    std::fs::write(&script, "shout = greeting.toUpperCase() + '!';").unwrap();
    let path = write_fixture(
        "script-service",
        &format!(
            r#"<services>
                    <service verb="shout" noun="Greeting" type="script" location="{}">
                        <in-parameters><parameter name="greeting"/></in-parameters>
                        <out-parameters><parameter name="shout"/></out-parameters>
                    </service>
                    <service verb="chain" noun="Safely">
                        <out-parameters><parameter name="seen"/></out-parameters>
                        <actions><set field="seen" from="missing?.name ?? 'none'"/></actions>
                    </service>
                    <service verb="groovy" noun="Elvis">
                        <actions><set field="x" from="a ?: b"/></actions>
                    </service>
                </services>"#,
            script.display()
        ),
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert_eq!(failures.len(), 1, "only the Elvis service fails: {failures:?}");
    assert!(failures[0].contains("groovy#Elvis"), "{failures:?}");
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("greeting".into(), Value::string("hello"));
    let out = sync("shout#Greeting", &params).unwrap();
    assert_eq!(out.get("shout").and_then(Value::as_str), Some("HELLO!"));
    let out = sync("chain#Safely", &BTreeMap::new()).unwrap();
    assert_eq!(out.get("seen").and_then(Value::as_str), Some("none"));
}

#[test]
fn a_runaway_script_ends_at_the_transaction_deadline() {
    let path = write_fixture(
        "runaway",
        r#"<services>
                <service verb="spin" noun="Forever" transaction-timeout="1">
                    <actions><script>while (true) {}</script></actions>
                </service>
            </services>"#,
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    let started = std::time::Instant::now();
    let out = sync("spin#Forever", &BTreeMap::new()).expect("the interruption is recorded");
    assert!(out.is_empty(), "{out:?}");
    assert!(
        !ctx.message().errors().is_empty(),
        "the interruption is an error message"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn post_service_seca_runs_its_action() {
    let path = write_fixture(
        "seca",
        r#"<services>
                <service verb="mark" noun="Row"/>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="mark#Row" when="post-service">
                        <actions><script>ec.message.addMessage("seen")</script></actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    sync("mark#Row", &BTreeMap::new()).unwrap();
    // The rule runs in its own context frame, so its effect is seen through the message facade.
    assert!(ctx.message().messages().iter().any(|text| text == "seen"));
}

/// As Java's, `parameters` and `results` in a rule are the call's own maps: a pre-* rule changes what is validated
/// and run, and a post-service rule what is returned.
#[test]
fn seca_rules_change_the_call_parameters_and_results() {
    let path = write_fixture(
        "seca-live",
        r#"<services>
                <service verb="echo" noun="Live">
                    <in-parameters><parameter name="note" required="true"/></in-parameters>
                    <out-parameters><parameter name="seen"/></out-parameters>
                    <actions><set field="seen" from="note"/></actions>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="echo#Live" when="pre-validate">
                        <actions><set field="parameters.note" value="pv"/></actions>
                    </seca>
                    <seca service="echo#Live" when="pre-auth">
                        <actions><script>parameters.note = parameters.note + "-pa"</script></actions>
                    </seca>
                    <seca service="echo#Live" when="pre-service">
                        <actions><script>parameters.note = parameters.note + "-ps"</script></actions>
                    </seca>
                    <seca service="echo#Live" when="post-service">
                        <actions><script>results.seen = results.seen + "-post"</script></actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    // `note` is required and not passed: the pre-validate rule sets it.
    let out = sync("echo#Live", &BTreeMap::new()).unwrap();
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    assert_eq!(
        out.get("seen").and_then(Value::as_str),
        Some("pv-pa-ps-post"),
        "{out:?}"
    );
}

/// As Java's `runImplicitEntityAuto`: an implicit entity-auto call runs its pre-validate rules twice and no pre-auth
/// rules.
#[test]
fn an_implicit_entity_auto_call_runs_pre_validate_twice_and_no_pre_auth() {
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="create#moqui.test.TestEntity" when="pre-validate">
                        <actions><script>ec.message.addMessage("pre-validate")</script></actions>
                    </seca>
                    <seca service="create#moqui.test.TestEntity" when="pre-auth">
                        <actions><script>ec.message.addMessage("pre-auth")</script></actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut params = BTreeMap::new();
    params.insert("testId".to_string(), Value::string("IMPLICIT"));
    sync("create#moqui.test.TestEntity", &params).unwrap();
    assert_eq!(ctx.message().messages(), ["pre-validate", "pre-validate"]);
}

/// As Java's, the tx-commit rules get the parameters and results from before the post-service rules.
#[test]
fn tx_commit_rules_get_the_results_from_before_the_post_service_rules() {
    let path = write_fixture(
        "tx-commit",
        r#"<services>
                <service verb="note" noun="Commit">
                    <out-parameters><parameter name="note"/></out-parameters>
                    <actions><set field="note" value="from-service"/></actions>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="note#Commit" when="post-service">
                        <actions><script>results.note = "from-post-service"</script></actions>
                    </seca>
                    <seca service="note#Commit" when="tx-commit">
                        <actions>
                            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                            <script>made.set("testId", "COMMIT_RULE"); made.set("testMedium", results.note)</script>
                            <entity-create value-field="made"/>
                        </actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    let out = sync("note#Commit", &BTreeMap::new()).unwrap();
    assert_eq!(out.get("note").and_then(Value::as_str), Some("from-post-service"));
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("COMMIT_RULE"))
        .one()
        .unwrap()
        .expect("the tx-commit rule ran");
    assert_eq!(row.get("testMedium").and_then(Value::as_str), Some("from-service"));
}

/// As Java's, the tx-rollback rules are registered after the service ran, with its results.
#[test]
fn tx_rollback_rules_get_the_results() {
    let path = write_fixture(
        "tx-rollback",
        r#"<services>
                <service verb="fail" noun="Late">
                    <out-parameters><parameter name="note"/></out-parameters>
                    <actions>
                        <set field="note" value="before-error"/>
                        <message error="true">late failure</message>
                    </actions>
                </service>
            </services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    super::super::eca_rules::install(
        ctx.factory(),
        super::super::eca_rules::from_xml(
            r#"<secas>
                    <seca service="fail#Late" when="tx-rollback">
                        <actions>
                            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
                            <script>made.set("testId", "ROLLBACK_RULE"); made.set("testMedium", results.note)</script>
                            <entity-create value-field="made"/>
                        </actions>
                    </seca>
                </secas>"#,
            "",
        ),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let _authz = ctx.disable_authz();
    sync("fail#Late", &BTreeMap::new()).unwrap();
    assert_eq!(ctx.message().errors(), ["late failure"]);
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("ROLLBACK_RULE"))
        .one()
        .unwrap()
        .expect("the tx-rollback rule ran");
    assert_eq!(row.get("testMedium").and_then(Value::as_str), Some("before-error"));
}

#[test]
fn remote_rest_in_sim_mode_errors_before_a_socket() {
    let path = write_fixture(
        "remote",
        r#"<services>
                <service verb="ping" noun="Remote" type="remote-rest" authenticate="false" location="http://127.0.0.1:1/no-such-remote"/>
            </services>"#,
    );
    let facade = crate::testing::open();
    facade.set_sim_active(true);
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let _authz = ctx.disable_authz();
    assert!(sync("ping#Remote", &BTreeMap::new()).unwrap().is_empty());
    let text = ctx.message().errors().join("\n");
    assert!(text.contains("sim mode is active"), "{text}");
}

/// A service checks what it takes: an entity's custom fields are no parameter unless it declares them, another json field
/// is one. An implicit entity-auto service takes them.
#[test]
fn auto_parameters_leave_out_the_custom_fields() {
    let path = write_fixture(
        "auto-custom",
        r#"<services><service verb="take" noun="Custom">
                <in-parameters><auto-parameters entity-name="moqui.test.TestCustom"/></in-parameters>
            </service></services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let def = crate::service::define::find("take#Custom").expect("registered");
    let params = super::validate::declared_in(&def, Some(&facade)).unwrap();
    let names: Vec<&str> = params.iter().map(|param| param.name.as_str()).collect();
    assert_eq!(names, ["testId", "testMedium", "extraMap", "lastUpdatedStamp"]);
    assert_eq!(params[2].java_type, "Map");
}

/// A write whose parameters came from outside takes the custom fields the user may change and no other: one made on behalf
/// of someone, a request's own and one it queues, in a nested record too; a delete picks no record by one the user does
/// not see. A service's own call writes what the service decided.
#[test]
fn a_write_from_outside_takes_the_custom_fields_the_user_may_change() {
    use crate::testing::json_fields::{limited_record, SHUT_VALUE, VIEWERS};
    let (facade, ctx) = seeded_context(&[]);
    facade.assume_db_tables();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    limited_record(&facade);
    let map = |key: &str, value: Value| Value::Map([(key.to_string(), value)].into_iter().collect());
    let given = |id: &str, fields: Value| {
        BTreeMap::from([
            ("testId".to_string(), Value::string(id)),
            ("customFields".to_string(), fields),
        ])
    };
    let text = || Value::string("x");
    let there = |id: &str| {
        let find = facade.find("moqui.test.TestCustom").unwrap();
        find.eq("testId", Value::string(id)).count().unwrap() == 1
    };
    const CREATE: &str = "create#moqui.test.TestCustom";
    let behalf = super::CallOptions {
        on_behalf: true,
        ..super::CallOptions::default()
    };
    let refused = |ran: Result<BTreeMap<String, Value>, crate::context::Error>, what: &str| {
        let error = ran.expect_err(what).message().to_string();
        assert!(
            error.contains("has no custom field shut that you may change"),
            "{what}: {error}"
        );
        ctx.message().clear_errors();
    };
    let nested = BTreeMap::from([
        ("testId".to_string(), Value::string("PARENT")),
        (
            "likes".to_string(),
            Value::List(vec![Value::Map(
                given("NESTED", map("shut", text())).into_iter().collect(),
            )]),
        ),
    ]);
    refused(
        super::sync_checked(CREATE, &given("A", map("shut", text())), &behalf),
        "for an agent",
    );
    refused(super::sync_checked(CREATE, &nested, &behalf), "a nested record");
    assert!(!there("A") && !there("NESTED"));
    let generic = super::CallOptions {
        generic: true,
        ..super::CallOptions::default()
    };
    refused(
        super::sync_checked(CREATE, &given("A", map("shut", text())), &generic),
        "for a generic tool",
    );
    super::sync_checked(CREATE, &given("B", map("open", text())), &behalf).unwrap();
    super::sync_checked(CREATE, &given("C", map("shut", text())), &super::CallOptions::default()).unwrap();
    assert!(there("B") && there("C"));

    let by_value = BTreeMap::from([
        ("testId".to_string(), Value::string("*")),
        ("customFields.shut".to_string(), Value::string(SHUT_VALUE)),
    ]);
    let guessed = super::sync_checked("delete#moqui.test.TestCustom", &by_value, &behalf).unwrap_err();
    assert!(
        guessed.message().contains("has no customFields.shut"),
        "{}",
        guessed.message()
    );
    assert!(there("LIMITED"));
    ctx.message().clear_errors();
    // an administrator of the custom fields sees the field, and changes it only as a member of its group
    for (user, _, changes) in VIEWERS {
        crate::user::session::set_user(user, user);
        let ran = super::sync_checked(CREATE, &given(user, map("shut", text())), &behalf);
        if changes {
            ran.unwrap();
        } else {
            refused(ran, user);
        }
        assert_eq!(there(user), changes, "{user}");
    }
    crate::user::session::reset_session();

    let _web = crate::web::install(BTreeMap::new());
    crate::web::set_request(
        Arc::new(crate::web::WebRequest::new("POST", "/apps/system/Access")),
        bytes::Bytes::new(),
    );
    let own = super::CallOptions::default();
    refused(
        super::sync_checked(CREATE, &given("D", map("shut", text())), &own),
        "a request",
    );
    let queue = |service: &str, parameters: &BTreeMap<String, Value>| {
        super::prepare_async(service, parameters).map(|_| BTreeMap::new())
    };
    refused(queue(CREATE, &given("D", map("shut", text()))), "one it queues");
    refused(queue(CREATE, &nested), "a nested record it queues");
    queue(CREATE, &given("D", map("open", text()))).unwrap();
}

#[test]
fn auto_parameters_are_expanded_once_per_entity_facade() {
    let path = write_fixture(
        "auto-cache",
        r#"<services><service verb="take" noun="Auto">
                <in-parameters><auto-parameters entity-name="moqui.test.TestEntity" include="pk"/></in-parameters>
            </service></services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let def = crate::service::define::find("take#Auto").expect("registered");
    let first = super::validate::declared_in(&def, Some(&facade)).unwrap();
    assert!(first.iter().any(|param| param.name == "testId"), "{first:?}");
    let again = super::validate::declared_in(&def, Some(&facade)).unwrap();
    assert!(Arc::ptr_eq(&first, &again), "kept on the definition");
    // a relink swaps the model behind the same facade and drops what was read from it (plans/archive/design-dev-aide.md F5)
    crate::entity::derived::clear(&facade);
    let relinked = super::validate::declared_in(&def, Some(&facade)).unwrap();
    assert!(!Arc::ptr_eq(&first, &relinked), "expanded again from the new model");
    let other = crate::testing::open();
    let expanded = super::validate::declared_in(&def, Some(&other)).unwrap();
    assert!(!Arc::ptr_eq(&first, &expanded), "another facade expands again");
    assert_eq!(
        expanded.iter().map(|param| &param.name).collect::<Vec<_>>(),
        first.iter().map(|param| &param.name).collect::<Vec<_>>()
    );
}

#[test]
fn auto_parameters_in_out_parameters_are_returned() {
    let path = write_fixture(
        "auto-out",
        r#"<services><service verb="give" noun="AutoOut">
                <out-parameters><auto-parameters entity-name="moqui.test.TestEntity" include="nonpk"/></out-parameters>
                <actions><set field="testMedium" value="kept"/><set field="notDeclared" value="dropped"/></actions>
            </service></services>"#,
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let out = sync("give#AutoOut", &BTreeMap::new()).unwrap();
    assert_eq!(
        out.get("testMedium").map(moqui_lib::object::to_plain_string).as_deref(),
        Some("kept"),
        "{out:?}"
    );
    assert!(!out.contains_key("notDeclared"), "{out:?}");
}

#[test]
fn auto_parameters_of_a_view_entity_use_its_aliases() {
    let path = write_fixture(
        "auto-view",
        r#"<services><service verb="give" noun="AutoView">
                <in-parameters><auto-parameters entity-name="moqui.test.TestEntityCount"/></in-parameters>
                <out-parameters><auto-parameters entity-name="moqui.test.TestEntityCount"/></out-parameters>
                <actions><set field="entityCount" value="7"/><set field="notDeclared" value="dropped"/></actions>
            </service></services>"#,
    );
    let (_facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let out = sync("give#AutoView", &BTreeMap::new()).unwrap();
    assert_eq!(
        out.get("entityCount")
            .map(moqui_lib::object::to_plain_string)
            .as_deref(),
        Some("7"),
        "{out:?}"
    );
    assert!(!out.contains_key("notDeclared"), "{out:?}");
}

/// An `auto-parameters` inside a `Map` parameter makes that Map's entries from the entity's fields, merged with the
/// entries written beside it in order as the service's own are; a call cleans the Map by them, keeping only the
/// declared entries, converting each to its field's type and refusing a required one that is missing.
#[test]
fn auto_parameters_in_a_map_parameter_are_its_entries() {
    let path = write_fixture(
        "auto-nested",
        r#"<services><service verb="take" noun="NestedAuto">
                <in-parameters><parameter name="row" type="Map">
                    <auto-parameters entity-name="moqui.test.TestEntity" include="nonpk"/>
                    <parameter name="testNumberInteger" required="true"/>
                    <parameter name="extra"/>
                </parameter></in-parameters>
                <out-parameters><parameter name="seen" type="Map"/></out-parameters>
                <actions><set field="seen" from="row"/></actions>
            </service></services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let def = crate::service::define::find("take#NestedAuto").expect("registered");
    let declared = super::validate::declared_in(&def, Some(&facade)).unwrap();
    let row = declared
        .iter()
        .find(|param| param.name == "row")
        .expect("the Map parameter");
    let entries: Vec<&str> = row.children.iter().map(|child| child.name.as_str()).collect();
    assert!(
        entries.contains(&"testMedium") && entries.contains(&"extra"),
        "{entries:?}"
    );
    assert!(!entries.contains(&"testId"), "nonpk only: {entries:?}");
    assert!(
        row.children.iter().all(|child| child.auto.is_none()),
        "expanded: {entries:?}"
    );
    // the entry written after the auto-parameters sets only required: the field's type stays
    let number = row
        .children
        .iter()
        .find(|child| child.name == "testNumberInteger")
        .unwrap();
    assert_eq!(number.required, Required::True);
    assert_ne!(number.java_type, "String");

    let mut given = moqui_lib::object::ValueMap::default();
    given.insert("testMedium".to_string(), Value::string("m"));
    given.insert("testNumberInteger".to_string(), Value::string("5"));
    given.insert("notDeclared".to_string(), Value::string("dropped"));
    let out = sync(
        "take#NestedAuto",
        &BTreeMap::from([("row".to_string(), Value::Map(given))]),
    )
    .unwrap();
    let Some(Value::Map(seen)) = out.get("seen") else {
        panic!("{out:?}");
    };
    assert_eq!(seen.get("testMedium").and_then(Value::as_str), Some("m"));
    assert!(
        !matches!(seen.get("testNumberInteger"), Some(Value::String(_)) | None),
        "{seen:?}"
    );
    assert!(!seen.contains_key("notDeclared"), "{seen:?}");

    let mut missing = moqui_lib::object::ValueMap::default();
    missing.insert("testMedium".to_string(), Value::string("m"));
    let refused = sync(
        "take#NestedAuto",
        &BTreeMap::from([("row".to_string(), Value::Map(missing))]),
    );
    assert!(
        refused.is_ok_and(|out| out.is_empty()),
        "refused, the service did not run"
    );
    let fields: Vec<String> = ctx
        .message()
        .validation_errors()
        .iter()
        .map(|error| error.field.clone())
        .collect();
    assert_eq!(fields, ["row.testNumberInteger"]);
}

/// Java's `ServiceDefinition` merge in the order written: a parameter of an implementing service written after its
/// `auto-parameters` merges after the auto fields, so its type wins over the field's of its name, though the
/// implemented service declares it too.
#[test]
fn a_parameter_after_auto_parameters_wins_over_the_field_with_implements() {
    let path = write_fixture(
        "merge-order",
        r#"<services>
                <service verb="define" noun="Medium" type="interface">
                    <in-parameters><parameter name="testMedium"/></in-parameters>
                </service>
                <service verb="save" noun="Medium">
                    <implements service="define#Medium"/>
                    <in-parameters>
                        <auto-parameters entity-name="moqui.test.TestEntity" include="nonpk"/>
                        <parameter name="testMedium" type="Long"/>
                    </in-parameters>
                    <actions><set field="x" value="1"/></actions>
                </service>
            </services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let def = crate::service::define::find("save#Medium").expect("registered");
    let declared = super::validate::declared_in(&def, Some(&facade)).unwrap();
    let medium: Vec<&str> = declared
        .iter()
        .filter(|param| param.name == "testMedium")
        .map(|param| param.java_type.as_str())
        .collect();
    assert_eq!(medium, ["Long"]);
}

/// Through a chain of implements (S implements T, T implements X) the parameter T writes after its auto-parameters
/// reaches S as T merged it, as Java copies T's merged parameters; an implemented service's auto-parameters with no
/// entity-name read that service's noun, not the implementing one's; and the client validation of a parameter reads it
/// merged (an auto field's too).
#[test]
fn implements_chains_keep_the_merge_and_the_implemented_noun() {
    let path = write_fixture(
        "merge-chain",
        r#"<services>
                <service verb="define" noun="Medium" type="interface">
                    <in-parameters><parameter name="testMedium"/></in-parameters>
                </service>
                <service verb="shape" noun="Medium" type="interface">
                    <implements service="define#Medium"/>
                    <in-parameters>
                        <auto-parameters entity-name="moqui.test.TestEntity" include="nonpk" required="true"/>
                        <parameter name="testMedium" type="Long" required="true"/>
                    </in-parameters>
                </service>
                <service verb="save" noun="Medium">
                    <implements service="shape#Medium"/>
                    <actions><set field="x" value="1"/></actions>
                </service>
                <service verb="define" noun="moqui.test.TestEntity" type="interface">
                    <in-parameters><auto-parameters include="pk"/></in-parameters>
                </service>
                <service verb="save" noun="Other">
                    <implements service="define#moqui.test.TestEntity"/>
                    <actions><set field="x" value="1"/></actions>
                </service>
            </services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let declared = |name: &str| {
        let def = crate::service::define::find(name).expect("registered");
        super::validate::declared_in(&def, Some(&facade)).unwrap()
    };
    let saved = declared("save#Medium");
    let medium: Vec<&str> = saved
        .iter()
        .filter(|param| param.name == "testMedium")
        .map(|param| param.java_type.as_str())
        .collect();
    assert_eq!(medium, ["Long"]);
    // the interface's auto-parameters read its own noun, the entity
    let other = declared("save#Other");
    assert!(other.iter().any(|param| param.name == "testId"), "{other:?}");
    // the client validation of the merged parameter, and of an auto field
    let hints = super::super::define::input_hints("save#Medium", "testMedium").expect("hints");
    assert!(hints.classes.contains(&"required"), "{:?}", hints.classes);
    let auto = super::super::define::input_hints("save#Medium", "testDateTime").expect("an auto field's hints");
    assert!(auto.classes.contains(&"required"), "{:?}", auto.classes);
}

/// A service's own parameter over an implemented service whose auto-parameters cover it wins, as Java merges the
/// service's parameters onto the implemented service's merged ones: S's `required="false"` stays though T's auto field
/// says required.
#[test]
fn an_own_parameter_wins_over_an_implemented_services_auto_field() {
    let path = write_fixture(
        "merge-override",
        r#"<services>
                <service verb="define" noun="Medium" type="interface">
                    <in-parameters><parameter name="testMedium"/></in-parameters>
                </service>
                <service verb="shape" noun="Medium" type="interface">
                    <implements service="define#Medium"/>
                    <in-parameters><auto-parameters entity-name="moqui.test.TestEntity" include="nonpk" required="true"/></in-parameters>
                </service>
                <service verb="save" noun="Medium">
                    <implements service="shape#Medium"/>
                    <in-parameters><parameter name="testMedium" required="false"/></in-parameters>
                    <actions><set field="x" value="1"/></actions>
                </service>
            </services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let def = crate::service::define::find("save#Medium").expect("registered");
    let declared = super::validate::declared_in(&def, Some(&facade)).unwrap();
    let medium: Vec<super::super::define::Required> = declared
        .iter()
        .filter(|param| param.name == "testMedium")
        .map(|param| param.required)
        .collect();
    assert_eq!(medium, [super::super::define::Required::False]);
    // an auto field it does not write keeps the implemented required
    let stamp = declared.iter().find(|param| param.name == "testDateTime").unwrap();
    assert_eq!(stamp.required, super::super::define::Required::True);
}

/// Java's `ServiceDefinition` merge: the implemented service's parameters first, then the service's own merged
/// into them by name, and an `auto-parameters` field and a parameter of the same name are one parameter, whose
/// attributes the later one sets. An empty `default-value` is no default. A `<description>` of the later one
/// replaces the earlier one's, and none keeps it.
#[test]
fn implemented_and_auto_parameters_merge_by_name() {
    let path = write_fixture(
        "merge",
        r#"<services>
                <service verb="define" noun="Row" type="interface">
                    <in-parameters>
                        <parameter name="testId" required="true"><description>Inherited id</description></parameter>
                        <parameter name="note" default-value="n"><description>Inherited note</description></parameter>
                        <parameter name="testMedium"><description>Inherited medium</description></parameter>
                    </in-parameters>
                </service>
                <service verb="save" noun="Row">
                    <implements service="define#Row"/>
                    <in-parameters>
                        <auto-parameters entity-name="moqui.test.TestEntity" include="nonpk"/>
                        <parameter name="testDateTime" required="true"><description>Own stamp</description></parameter>
                        <parameter name="testId"><text-length max="5"/></parameter>
                        <parameter name="note" default-value=""><description> Own note </description></parameter>
                    </in-parameters>
                    <actions><set field="x" value="1"/></actions>
                </service>
            </services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let def = crate::service::define::find("save#Row").expect("registered");
    let declared = super::validate::declared_in(&def, Some(&facade)).unwrap();
    let names: Vec<&str> = declared.iter().map(|param| param.name.as_str()).collect();
    assert_eq!(&names[..3], ["testId", "note", "testMedium"], "{names:?}");
    assert_eq!(
        names.iter().filter(|name| **name == "testDateTime").count(),
        1,
        "{names:?}"
    );
    let stamp = declared.iter().find(|param| param.name == "testDateTime").unwrap();
    assert_eq!(stamp.java_type, "Timestamp");
    assert_eq!(stamp.required, super::super::define::Required::True);
    assert_eq!(stamp.field_name.as_deref(), Some("testDateTime"));
    let id = declared.iter().find(|param| param.name == "testId").unwrap();
    assert_eq!(
        (id.required, id.checks.len()),
        (super::super::define::Required::True, 1)
    );
    assert_eq!(
        declared
            .iter()
            .find(|param| param.name == "note")
            .unwrap()
            .default_value,
        None
    );
    let description = |name: &str| {
        declared
            .iter()
            .find(|param| param.name == name)
            .and_then(|param| param.description.as_deref())
    };
    assert_eq!(description("testId"), Some("Inherited id"), "none of its own keeps it");
    assert_eq!(description("note"), Some("Own note"), "its own replaces it");
    assert_eq!(
        description("testMedium"),
        Some("Inherited medium"),
        "an auto field has none"
    );
    assert_eq!(description("testDateTime"), Some("Own stamp"), "over an auto field");
    assert_eq!(description("testLong"), None);

    let params = |pairs: &[(&str, &str)]| -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), Value::string(*value)))
            .collect()
    };
    let cleaned = crate::service::validate(
        "save#Row",
        &params(&[("testId", "R1"), ("testDateTime", "2024-01-02 03:04:05")]),
    )
    .unwrap();
    assert!(
        matches!(cleaned.get("testDateTime"), Some(Value::Timestamp(_))),
        "{cleaned:?}"
    );
    assert!(!cleaned.contains_key("note"), "{cleaned:?}");
    let err = crate::service::validate("save#Row", &params(&[("testId", "ABCDEFG")])).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("Value entered (ABCDEFG), length 7, is longer than 5 characters."),
        "{text}"
    );
    assert!(
        text.contains("Field cannot be empty (for field testDateTime)"),
        "{text}"
    );
}

/// A declared entity-auto service gets only its declared parameters, as any service; an implicit one gets them
/// as they came, and the runner sets only the entity's fields.
#[test]
fn entity_auto_parameters_are_the_declared_ones_or_all_for_an_implicit_call() {
    let path = write_fixture(
        "entity-auto-declared",
        r#"<services>
                <service verb="create" noun="moqui.test.TestEntity" type="entity-auto">
                    <in-parameters><auto-parameters include="nonpk"/></in-parameters>
                    <out-parameters><parameter name="testId"/></out-parameters>
                </service>
            </services>"#,
    );
    let (facade, ctx) = seeded_context(&[]);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    let mut params = BTreeMap::new();
    params.insert("testId".to_string(), Value::string("MINE"));
    params.insert("testMedium".to_string(), Value::string("declared"));
    let created = sync("create#moqui.test.TestEntity", &params).unwrap();
    let id = created
        .get("testId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    assert!(
        !id.is_empty() && id != "MINE",
        "the primary key is not a declared parameter: {created:?}"
    );

    let implicit =
        super::super::define::ServiceDef::implicit("store#moqui.test.TestEntity", "store", "moqui.test.TestEntity");
    params.insert("notAField".to_string(), Value::string("x"));
    let cleaned = super::validate::clean(&implicit, std::borrow::Cow::Borrowed(&params), Some(&facade), true).unwrap();
    assert_eq!(cleaned, params);
    sync("store#moqui.test.TestEntity", &params).unwrap();
    let row = facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string("MINE"))
        .one()
        .unwrap()
        .expect("stored");
    assert_eq!(row.get("testMedium").and_then(Value::as_str), Some("declared"));
}

/// An entity-auto write records the `{field}_changeReason` passed to it on that field's audit row, on create as on
/// update, and a declared entity-auto service keeps the reason through validation (Commerce F63).
#[test]
fn an_entity_auto_write_records_the_change_reason_passed_to_it() {
    let (facade, ctx) = seeded_context(&[]);
    facade.set_disable_audit_log(false);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let entity = "moqui.security.UserAccount";
    let write = |verb: &str, username: &str, reason: Option<&str>| {
        let mut params = BTreeMap::from([
            ("userId".to_string(), Value::string("REASON1")),
            ("username".to_string(), Value::string(username)),
        ]);
        if let Some(reason) = reason {
            params.insert("username_changeReason".to_string(), Value::string(reason));
        }
        sync(&format!("{verb}#{entity}"), &params).unwrap_or_else(|err| panic!("{verb}: {err}"));
    };
    write("create", "first", Some("opened by support"));
    write("update", "second", Some("renamed on request"));
    write("store", "third", None);
    let audits = facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", Value::string(entity))
        .eq("changedFieldName", Value::string("username"))
        .use_cache(false)
        .list()
        .unwrap();
    let reason_of = |username: &str| {
        let row = audits
            .iter()
            .find(|row| row.get("newValueText").and_then(Value::as_str) == Some(username))
            .unwrap_or_else(|| panic!("an audit row for {username}"));
        row.get("changeReason").and_then(Value::as_str).map(str::to_string)
    };
    assert_eq!(reason_of("first").as_deref(), Some("opened by support"));
    assert_eq!(reason_of("second").as_deref(), Some("renamed on request"));
    assert_eq!(reason_of("third"), None, "a reason does not outlive its call");

    let path = write_fixture(
        "entity-auto-reason",
        r#"<services>
                <service verb="update" noun="moqui.security.UserAccount" type="entity-auto">
                    <in-parameters><auto-parameters include="pk"/><parameter name="username"/></in-parameters>
                </service>
            </services>"#,
    );
    let (defs, failures) = super::super::define::definitions_in(std::slice::from_ref(&path)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let params = BTreeMap::from([
        ("userId".to_string(), Value::string("REASON1")),
        ("username".to_string(), Value::string("fourth")),
        ("username_changeReason".to_string(), Value::string("kept")),
        ("emailAddress_changeReason".to_string(), Value::string("not declared")),
        ("other".to_string(), Value::string("dropped")),
    ]);
    let cleaned = super::validate::clean(&defs[0], std::borrow::Cow::Borrowed(&params), Some(&facade), true).unwrap();
    assert_eq!(cleaned.get("username_changeReason"), Some(&Value::string("kept")));
    assert!(
        !cleaned.contains_key("emailAddress_changeReason") && !cleaned.contains_key("other"),
        "{cleaned:?}"
    );
}

/// Java's `StatusFlowTransitionNotFoundTemplate`, its default text when the seed data is not loaded.
#[test]
fn a_status_change_not_allowed_names_the_statuses() {
    let values = |old_name: Value| {
        [
            ("fullEntityName", Value::string("moqui.test.TestEntity")),
            ("lookedUpStatusId", Value::string("TsOpen")),
            ("parameterStatusId", Value::string("TsDone")),
            ("lookedUpStatusName", old_name),
            ("parameterStatusName", Value::string("Done")),
        ]
    };
    assert_eq!(
        super::status_check::status_transition_message(&values(Value::string("Open"))),
        "Status change not allowed from Open to Done"
    );
    assert_eq!(
        super::status_check::status_transition_message(&values(Value::Null)),
        "Status change not allowed from TsOpen to Done"
    );
}

fn write_fixture(name: &str, body: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("moqui-svc-{name}-{}.xml", std::process::id()));
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn checked_calls_preserve_conflicts_while_legacy_calls_record_them() {
    let path = write_fixture(
        "checked-conflict",
        r#"<services><service verb="guard" noun="Revision"><actions><script>
            const error = new Error('Reload before editing'); error.moquiErrorKind = 'Conflict'; throw error
        </script></actions></service></services>"#,
    );
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&path)).unwrap();
    assert!(sync("guard#Revision", &BTreeMap::new()).unwrap().is_empty());
    ctx.message().clear_errors();
    let error = super::sync_checked(
        "guard#Revision",
        &BTreeMap::new(),
        &super::CallOptions {
            throw_on_error: true,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), crate::context::ErrorKind::Conflict);
}

/// A framework directory whose entities are the framework's and two of the stamp tests': `moqui.test.StampLocked`,
/// with optimistic locking, and `moqui.test.StampPlain`, without.
fn stamp_fixture(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-svc-stamp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for name in ["entity", "conf"] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    let real = crate::testing::framework_dir();
    moqui_lib::fs_link::link(
        &real.join("conf/MoquiDefaultConf.xml"),
        &dir.join("conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let test_entities = std::fs::read_dir(real.join("test/entity")).unwrap();
    for entry in std::fs::read_dir(real.join("entity")).unwrap().chain(test_entities) {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            moqui_lib::fs_link::link(&entry.path(), &dir.join("entity").join(entry.file_name())).unwrap();
        }
    }
    std::fs::write(
        dir.join("entity/StampEntities.xml"),
        r#"<entities><entity entity-name="StampLocked" package="moqui.test" optimistic-lock="true">
            <field name="lockedId" type="id" is-pk="true"/><field name="note" type="text-medium"/>
        </entity><entity entity-name="StampPlain" package="moqui.test">
            <field name="plainId" type="id" is-pk="true"/><field name="note" type="text-medium"/>
            <relationship type="many" related="moqui.test.StampLine" short-alias="lines"><key-map field-name="plainId"/></relationship>
            <relationship type="many" related="moqui.test.StampNote" short-alias="notes"><key-map field-name="plainId"/></relationship>
        </entity><entity entity-name="StampLine" package="moqui.test" optimistic-lock="true">
            <field name="plainId" type="id" is-pk="true"/><field name="lineId" type="id" is-pk="true"/>
        </entity><entity entity-name="StampNote" package="moqui.test" optimistic-lock="true">
            <field name="plainId" type="id" is-pk="true"/><field name="noteId" type="id" is-pk="true"/>
        </entity></entities>"#,
    )
    .unwrap();
    dir
}

/// A `lastUpdatedStamp` posted to an implicit entity-auto create or update from a web request is not written: the row
/// takes the transaction's stamp, so a request cannot backdate it. An update of an entity with optimistic locking still
/// checks it, and a call outside a request keeps a given stamp as before.
#[test]
fn a_stamp_posted_from_a_request_is_replaced_by_the_transactions() {
    let dir = stamp_fixture("posted");
    let facade = crate::testing::open_at(&dir);
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let old = basic_convert(&Value::I64(1_000_000), "Timestamp").value;
    let call = |service: &str, fields: &[(&str, Value)]| {
        let params: BTreeMap<String, Value> = fields
            .iter()
            .map(|(name, value)| ((*name).to_string(), value.clone()))
            .collect();
        super::sync_checked(service, &params, &super::CallOptions::default())
    };
    let stamp_of = |entity: &str, pk: &str, id: &str| {
        facade
            .find(entity)
            .unwrap()
            .eq(pk, Value::string(id))
            .use_cache(false)
            .one()
            .unwrap()
            .expect("the row")
            .get("lastUpdatedStamp")
            .cloned()
            .unwrap_or(Value::Null)
    };
    {
        let _web = crate::web::install(BTreeMap::new());
        crate::web::set_request(
            Arc::new(crate::web::WebRequest::new("POST", "/apps/system/Access")),
            bytes::Bytes::new(),
        );
        call(
            "create#moqui.test.TestEntity",
            &[("testId", Value::string("POSTED")), ("lastUpdatedStamp", old.clone())],
        )
        .unwrap();
        let created = stamp_of("moqui.test.TestEntity", "testId", "POSTED");
        assert!(!created.is_null() && created != old, "{created:?}");
        call(
            "update#moqui.test.TestEntity",
            &[
                ("testId", Value::string("POSTED")),
                ("testMedium", Value::string("changed")),
                ("lastUpdatedStamp", old.clone()),
            ],
        )
        .unwrap();
        let updated = stamp_of("moqui.test.TestEntity", "testId", "POSTED");
        assert!(!updated.is_null() && updated != old, "{updated:?}");
        // optimistic locking: the posted stamp is the version read, and a stale one is refused
        call("create#moqui.test.StampLocked", &[("lockedId", Value::string("L1"))]).unwrap();
        let refused = call(
            "update#moqui.test.StampLocked",
            &[
                ("lockedId", Value::string("L1")),
                ("note", Value::string("stale")),
                ("lastUpdatedStamp", old.clone()),
            ],
        );
        let text = refused.expect_err("a stale stamp is refused").message().to_string();
        assert!(text.contains("updated by someone else"), "{text}");
        ctx.message().clear_errors();
    }
    // outside a request a given stamp is kept, as Java's setFields
    call(
        "create#moqui.test.TestEntity",
        &[("testId", Value::string("SCRIPTED")), ("lastUpdatedStamp", old.clone())],
    )
    .unwrap();
    assert_eq!(stamp_of("moqui.test.TestEntity", "testId", "SCRIPTED"), old);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stamp is dropped wherever a request's parameters reach an entity-auto write: a declared entity-auto service, a
/// screen render with no HTTP request (an agent's canvas write), an async call queued from a request (queued without
/// it) and a store; a store of an optimistic-lock entity's existing row still checks it.
#[test]
fn a_stamp_from_a_render_a_declared_service_or_an_async_call_is_dropped() {
    let dir = stamp_fixture("gaps");
    let services = write_fixture(
        "stamp-declared",
        r#"<services><service verb="update" noun="moqui.test.StampPlain" type="entity-auto">
            <in-parameters><auto-parameters include="all"/></in-parameters>
        </service></services>"#,
    );
    let screen = std::env::temp_dir().join(format!("moqui-svc-stamp-screen-{}.xml", std::process::id()));
    std::fs::write(
        &screen,
        r#"<screen require-authentication="false"><actions><script>
            ec.service.sync().name('create#moqui.test.StampPlain').parameters({plainId: 'RENDERED', lastUpdatedStamp: 1000000})
                .disableAuthz().call()
        </script></actions><widgets><label text="done"/></widgets></screen>"#,
    )
    .unwrap();
    let facade = crate::testing::open_at(&dir);
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    assert!(crate::service::lint(std::slice::from_ref(&services))
        .unwrap()
        .is_empty());
    let old = basic_convert(&Value::I64(1_000_000), "Timestamp").value;
    let params = |fields: &[(&str, Value)]| -> BTreeMap<String, Value> {
        fields
            .iter()
            .map(|(name, value)| ((*name).to_string(), value.clone()))
            .collect()
    };
    let call = |service: &str, fields: &[(&str, Value)]| {
        super::sync_checked(service, &params(fields), &super::CallOptions::default())
    };
    let stamp_of = |entity: &str, pk: &str, id: &str| {
        facade
            .find(entity)
            .unwrap()
            .eq(pk, Value::string(id))
            .use_cache(false)
            .one()
            .unwrap()
            .expect("the row")
            .get("lastUpdatedStamp")
            .cloned()
            .unwrap_or(Value::Null)
    };
    let fresh = |stamp: &Value| !stamp.is_null() && *stamp != old;
    // a render with no HTTP request, and the service its action calls
    crate::screen::make_render(ctx.factory())
        .root_screen(screen.to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("text")
        .render()
        .unwrap();
    assert!(
        fresh(&stamp_of("moqui.test.StampPlain", "plainId", "RENDERED")),
        "{:?}",
        stamp_of("moqui.test.StampPlain", "plainId", "RENDERED")
    );
    call(
        "create#moqui.test.StampPlain",
        &[("plainId", Value::string("DECLARED"))],
    )
    .unwrap();
    call(
        "create#moqui.test.StampLocked",
        &[("lockedId", Value::string("STORED"))],
    )
    .unwrap();
    // outside a request an async call is queued with its stamp
    let queued = |fields: &[(&str, Value)]| match super::prepare_async("create#moqui.test.StampPlain", &params(fields))
        .unwrap()
    {
        super::AsyncCall::Run(call) => call.parameters,
        super::AsyncCall::Skip(_) => panic!("not queued"),
    };
    call(
        "create#moqui.test.StampLine",
        &[("plainId", Value::string("QUEUED")), ("lineId", Value::string("1"))],
    )
    .unwrap();
    call(
        "create#moqui.test.StampNote",
        &[("plainId", Value::string("QUEUED")), ("noteId", Value::string("1"))],
    )
    .unwrap();
    // two nested lines of an optimistic-lock entity: one there, whose stamp is its version, and one new; and two notes,
    // the same, under a relationship of their own
    let child = |field: &str, id: &str| {
        Value::Map(
            [
                (field.to_string(), Value::string(id)),
                ("lastUpdatedStamp".to_string(), old.clone()),
            ]
            .into_iter()
            .collect(),
        )
    };
    let given = [
        ("plainId", Value::string("QUEUED")),
        ("lastUpdatedStamp", old.clone()),
        ("lines", Value::List(vec![child("lineId", "1"), child("lineId", "2")])),
        ("notes", Value::List(vec![child("noteId", "1"), child("noteId", "2")])),
    ];
    assert!(queued(&given).contains_key("lastUpdatedStamp"));
    {
        let _web = crate::web::install(BTreeMap::new());
        crate::web::set_request(
            Arc::new(crate::web::WebRequest::new("POST", "/apps/system/Uom")),
            bytes::Bytes::new(),
        );
        // a declared entity-auto service
        call(
            "update#moqui.test.StampPlain",
            &[
                ("plainId", Value::string("DECLARED")),
                ("note", Value::string("changed")),
                ("lastUpdatedStamp", old.clone()),
            ],
        )
        .unwrap();
        assert!(fresh(&stamp_of("moqui.test.StampPlain", "plainId", "DECLARED")));
        // an async call queued from the request goes without the stamp, a nested new line's too; the existing line's
        // optimistic-lock version stays, as it would in a call run here
        let parameters = queued(&given);
        assert!(!parameters.contains_key("lastUpdatedStamp"), "{parameters:?}");
        let stamped = |key: &str| -> Vec<bool> {
            let Some(Value::List(children)) = parameters.get(key) else {
                panic!("{parameters:?}")
            };
            children
                .iter()
                .map(|child| matches!(child, Value::Map(map) if map.contains_key("lastUpdatedStamp")))
                .collect()
        };
        assert_eq!(stamped("lines"), [true, false], "{parameters:?}");
        assert_eq!(stamped("notes"), [true, false], "{parameters:?}");
        // a store of an optimistic-lock entity's row checks the stamp; a new row's is dropped
        let stale = call(
            "store#moqui.test.StampLocked",
            &[
                ("lockedId", Value::string("STORED")),
                ("note", Value::string("stale")),
                ("lastUpdatedStamp", old.clone()),
            ],
        );
        let text = stale.expect_err("a stale stamp is refused").message().to_string();
        assert!(text.contains("updated by someone else"), "{text}");
        ctx.message().clear_errors();
        call(
            "store#moqui.test.StampLocked",
            &[("lockedId", Value::string("NEW")), ("lastUpdatedStamp", old.clone())],
        )
        .unwrap();
        assert!(fresh(&stamp_of("moqui.test.StampLocked", "lockedId", "NEW")));
    }
    let _ = std::fs::remove_file(&screen);
    let _ = std::fs::remove_dir_all(&dir);
}

/// MD5-5, the server side of an outbox's mail state change (basic-comms InboxServices.set#ThreadState): a target whose
/// change failed (a fault) is in failedList with fault true, which the apps' outbox sends again; one refused (a message
/// not found, a store it does not know) has none. The mail service under it is a stub here, so the fault is a real one
/// on any database.
#[test]
fn a_thread_state_target_that_faulted_is_marked_a_fault() {
    let dir = std::env::temp_dir().join(format!("moqui-inbox-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mail = dir.join("service/org/moqui/mail");
    std::fs::create_dir_all(&mail).unwrap();
    std::fs::write(
        mail.join("EmailClientServices.xml"),
        r#"<services>
    <service verb="set" noun="MessageFlags">
        <in-parameters><parameter name="emailMessageId"/><parameter name="rootEmailMessageId"/>
            <parameter name="read" type="Boolean"/><parameter name="flagged" type="Boolean"/></in-parameters>
        <actions><script>
            if (emailMessageId === 'FAULTS') ec.message.addFault('lock wait timeout')
            else if (emailMessageId === 'MISSING') ec.message.addError('Email message MISSING not found')
        </script></actions>
    </service>
</services>"#,
    )
    .unwrap();
    let inbox = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/basic-comms/service/org/moqui/comms/InboxServices.xml");
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    // the file's other services may name what this test has not: only set#ThreadState runs
    let _ = crate::service::lint(&[inbox, mail.join("EmailClientServices.xml")]).unwrap();
    let target = |store: &str, field: &str, id: &str| {
        let mut map = moqui_lib::object::ValueMap::default();
        map.insert("store".to_string(), Value::string(store));
        map.insert(field.to_string(), Value::string(id));
        Value::Map(map)
    };
    let parameters = BTreeMap::from([
        ("action".to_string(), Value::string("read")),
        (
            "targetList".to_string(),
            Value::List(vec![
                target("email", "emailMessageId", "FAULTS"),
                target("email", "emailMessageId", "MISSING"),
                target("elsewhere", "threadId", "X"),
                target("email", "emailMessageId", "OK"),
            ]),
        ),
    ]);
    let out = sync("org.moqui.comms.InboxServices.set#ThreadState", &parameters).unwrap();
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    let failed = match out.get("failedList") {
        Some(Value::List(list)) => list.clone(),
        other => panic!("no failedList: {other:?} {out:?}"),
    };
    let entry = |key: &str| {
        failed
            .iter()
            .find_map(|entry| match entry {
                Value::Map(map) if map.get("key").and_then(Value::as_str) == Some(key) => Some(map.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{key} is not in {failed:?}"))
    };
    assert_eq!(entry("email:FAULTS").get("fault"), Some(&Value::Bool(true)));
    assert_eq!(entry("email:MISSING").get("fault"), None);
    assert_eq!(entry("elsewhere:X").get("fault"), None);
    assert_eq!(failed.len(), 3, "{failed:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn entity_auto_uses_the_stored_status_flow_including_default() {
    let extra = write_fixture(
        "status-flow",
        r#"<entities>
        <entity entity-name="FlowItem" package="t" status-flow-field="routeId">
            <field name="itemId" type="id" is-pk="true"/>
            <field name="routeId" type="id" create-only="true"/>
            <field name="statusId" type="id"/>
        </entity>
    </entities>"#,
    );
    let text = std::fs::read_to_string(crate::testing::framework_dir().join("conf/MoquiDefaultConf.xml")).unwrap();
    let conf = moqui_lib::node::MNode::parse_text("moqui-conf", &text).unwrap();
    conf.first_named("entity-facade")
        .unwrap()
        .append("load-entity")
        .set_attribute("location", extra.display().to_string());
    let facade = crate::testing::open_with_conf(&conf);
    std::fs::remove_file(extra).unwrap();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    for (flow, to) in [("Default", "Closed"), ("Special", "Reviewed")] {
        let mut transition = facade.make_value("moqui.basic.StatusFlowTransition").unwrap();
        transition.set("statusFlowId", Value::string(flow));
        transition.set("statusId", Value::string("Open"));
        transition.set("toStatusId", Value::string(to));
        transition.create(&facade).unwrap();
    }
    for (id, flow, allowed, denied) in [
        ("1", None, "Closed", "Reviewed"),
        ("2", Some("Special"), "Reviewed", "Closed"),
    ] {
        let mut row = facade.make_value("t.FlowItem").unwrap();
        row.set("itemId", Value::string(id));
        row.set("statusId", Value::string("Open"));
        if let Some(flow) = flow {
            row.set("routeId", Value::string(flow));
        }
        row.create(&facade).unwrap();
        let update = |status: Option<&str>, route: Option<&str>| {
            let mut params = BTreeMap::from([("itemId".into(), Value::string(id))]);
            if let Some(status) = status {
                params.insert("statusId".into(), Value::string(status));
            }
            if let Some(route) = route {
                params.insert("routeId".into(), Value::string(route));
            }
            super::sync_checked("update#t.FlowItem", &params, &super::CallOptions::default())
        };
        let other = if flow.is_some() { "Default" } else { "Special" };
        let err = update(Some(denied), Some(other)).unwrap_err();
        assert!(err.to_string().contains("Status change not allowed"), "{err}");
        ctx.message().clear_errors();
        // Nor in two requests: the flow alone cannot be changed, so the next status change is still checked in this one.
        let err = update(None, Some(other)).unwrap_err();
        assert!(err.to_string().contains("create-only"), "{err}");
        ctx.message().clear_errors();
        let err = update(Some(denied), None).unwrap_err();
        assert!(err.to_string().contains("Status change not allowed"), "{err}");
        ctx.message().clear_errors();
        let result = update(Some(allowed), flow).unwrap();
        assert_eq!(result["oldStatusId"], Value::string("Open"));
    }
}

#[test]
fn entity_auto_ignores_spoofed_creation_stamps() {
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let params = BTreeMap::from([
        ("commitStatusId".into(), Value::string("new")),
        ("createdDate".into(), Value::I64(123_000)),
        ("createdByUserId".into(), Value::string("spoofed")),
    ]);
    sync("create#moqui.resource.GitCommitStatus", &params).unwrap();
    let row = facade
        .find("moqui.resource.GitCommitStatus")
        .unwrap()
        .eq("commitStatusId", Value::string("new"))
        .one()
        .unwrap()
        .unwrap();
    assert!(row.get("createdDate").is_some_and(|v| !v.is_null()));
    assert_eq!(row.get("createdDate"), row.get("lastUpdatedStamp"));
    assert_ne!(row.get("createdByUserId"), Some(&Value::string("spoofed")));

    let mut imported = params;
    let name = "moqui.resource.GitCommitStatus";
    imported.insert("commitStatusId".into(), Value::string("historical"));
    imported.insert("createdByUserId".into(), Value::string("author"));
    super::store_entity(&facade, name, &imported).unwrap();
    imported.insert("createdDate".into(), Value::I64(456_000));
    imported.insert("createdByUserId".into(), Value::string("replacement"));
    super::store_entity(&facade, name, &imported).unwrap();
    let row = facade
        .find(name)
        .unwrap()
        .eq("commitStatusId", Value::string("historical"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(row.get("createdByUserId"), Some(&Value::string("author")));
    assert_eq!(
        row.get("createdDate"),
        Some(&Value::Timestamp(jiff::Timestamp::from_millisecond(123_000).unwrap()))
    );
}

#[test]
fn guarded_command_locks_current_row_but_direct_edits_require_the_callers_stamp() {
    let extra = write_fixture(
        "guarded-command",
        r#"<entities><entity entity-name="GuardedItem" package="t" optimistic-lock="true">
            <field name="itemId" type="id" is-pk="true"/>
            <field name="label" type="text-medium"/>
        </entity></entities>"#,
    );
    let service = write_fixture(
        "command-action",
        r#"<services>
        <service verb="advance" noun="GuardedItem"><actions>
            <service-call name="update#t.GuardedItem" in-map="{itemId:'abc',label:'advanced'}"/>
        </actions></service>
    </services>"#,
    );
    let text = std::fs::read_to_string(crate::testing::framework_dir().join("conf/MoquiDefaultConf.xml")).unwrap();
    let conf = moqui_lib::node::MNode::parse_text("moqui-conf", &text).unwrap();
    conf.first_named("entity-facade")
        .unwrap()
        .append("load-entity")
        .set_attribute("location", extra.display().to_string());
    let facade = crate::testing::open_with_conf(&conf);
    let ctx = ExecutionContextFactory::test_context();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::service::lint(std::slice::from_ref(&service)).unwrap();
    let mut params = BTreeMap::from([
        ("itemId".into(), Value::string("abc")),
        ("label".into(), Value::string("old")),
    ]);
    sync("create#t.GuardedItem", &params).unwrap();
    let read = || {
        facade
            .find("t.GuardedItem")
            .unwrap()
            .eq("itemId", Value::string("abc"))
            .one()
            .unwrap()
            .unwrap()
    };
    let original = read().get("lastUpdatedStamp").unwrap().clone();
    sync("advance#GuardedItem", &BTreeMap::new()).unwrap();
    assert_eq!(read().get("label"), Some(&Value::string("advanced")));
    let update = |params: &BTreeMap<String, Value>| {
        super::sync_checked("update#t.GuardedItem", params, &super::CallOptions::default())
    };
    let err = update(&params).unwrap_err();
    assert!(err.to_string().contains("lastUpdatedStamp is required"), "{err}");
    ctx.message().clear_errors();
    params.insert("lastUpdatedStamp".into(), original);
    let err = update(&params).unwrap_err();
    assert!(err.to_string().contains("updated by someone else"), "{err}");
    assert_eq!(read().get("label"), Some(&Value::string("advanced")));
    std::fs::remove_file(extra).unwrap();
    std::fs::remove_file(service).unwrap();
}
