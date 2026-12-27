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

//! The optional call (Big-Reviews1 4.6): a refusal, a fault and a coded throw told apart and taken back, its own
//! transaction rolled back while the caller's survives, errors standing before it kept, and its skips taken back.

use std::collections::BTreeMap;

use moqui_lib::object::Value;

use super::{call, coded, coded_line, coded_start, FailureKind, Outcome, SINGLE_WORD_CODES};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::service::call::CallOptions;

const SERVICES: &str = r#"<services>
    <service verb="opt" noun="Refuse" authenticate="false">
        <actions><return error="true" message="NOT_OPEN: The ledger is closed for you"/></actions>
    </service>
    <service verb="opt" noun="Fault" authenticate="false">
        <actions><script>throw new Error('deadlock detected: a lock was not granted')</script></actions>
    </service>
    <service verb="opt" noun="Coded" authenticate="false">
        <actions><script>throw new Error('RECORD_UNAVAILABLE: The record is not available')</script></actions>
    </service>
    <service verb="opt" noun="Read" authenticate="false">
        <in-parameters><parameter name="id"/></in-parameters>
        <out-parameters><parameter name="found"/></out-parameters>
        <actions><set field="found" from="'yes ' + id"/></actions>
    </service>
    <service verb="opt" noun="Needs" authenticate="false">
        <in-parameters><parameter name="id" required="true"/></in-parameters>
        <out-parameters><parameter name="found"/></out-parameters>
        <actions><set field="found" value="never"/></actions>
    </service>
    <service verb="opt" noun="SkipsInner" authenticate="false">
        <out-parameters><parameter name="found"/></out-parameters>
        <actions>
            <script>ec.message.addError('inner refusal')</script>
            <service-call name="opt#Read" out-map="inner"/>
            <set field="found" value="never"/>
        </actions>
    </service>
    <service verb="opt" noun="WriteThenFail" authenticate="false">
        <in-parameters><parameter name="id"/></in-parameters>
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
            <script>made.set("testId", id); made.set("testMedium", "optional");</script>
            <entity-create value-field="made"/>
            <script>throw new Error('the connection was lost')</script>
        </actions>
    </service>
    <service verb="opt" noun="SignedIn" authenticate="true">
        <out-parameters><parameter name="found"/></out-parameters>
        <actions><set field="found" value="never"/></actions>
    </service>
    <service verb="opt" noun="XmlCaller" authenticate="false">
        <out-parameters>
            <parameter name="failed"/><parameter name="kept"/><parameter name="found"/><parameter name="stale"/>
            <parameter name="after"/>
        </out-parameters>
        <actions>
            <set field="res" from="{stale: 'before'}"/>
            <service-call name="opt#Coded" optional="true" failure-field="failure" out-map="res" out-map-add-to-existing="false"/>
            <set field="failed" from="failure.kind + ':' + failure.code + ':' + failure.reason"/>
            <set field="stale" from="res.stale"/>
            <service-call name="opt#Read" optional="true" failure-field="okFailure" out-map="read">
                <field-map field-name="id" value="x"/>
            </service-call>
            <set field="found" from="read.found"/>
            <set field="kept" from="okFailure === null ? 'null' : 'set'"/>
            <set field="after" value="ran"/>
        </actions>
    </service>
    <service verb="opt" noun="ScriptCaller" authenticate="false">
        <out-parameters><parameter name="kind"/><parameter name="reason"/><parameter name="out"/><parameter name="found"/></out-parameters>
        <actions><script>
            const refused = ec.service.sync().name('opt#Refuse').optional().call()
            kind = refused.failure.kind
            reason = refused.failure.reason
            out = refused.out === null ? 'null' : 'set'
            found = ec.service.sync().name('opt#Read').parameters({id: 'y'}).optional().call().out.found
        </script></actions>
    </service>
    <service verb="opt" noun="GuardedCaller" authenticate="false">
        <out-parameters><parameter name="after"/></out-parameters>
        <actions>
            <script>ec.message.addError('a guard refused this record')</script>
            <service-call name="opt#Read" optional="true" failure-field="failure" out-map="read">
                <field-map field-name="id" value="x"/>
            </service-call>
            <set field="after" value="ran"/>
        </actions>
    </service>
    <service verb="opt" noun="MultiCaller" authenticate="false">
        <out-parameters><parameter name="refused"/></out-parameters>
        <actions><script>
            try { ec.service.sync().name('opt#Read').parameters({id_0: 'a'}).multi(true).optional().call(); refused = 'ran' }
            catch (err) { refused = String(err?.message ?? err) }
        </script></actions>
    </service>
</services>"#;

fn optional_context() -> (EntityFacade, ExecutionContext) {
    // a file of its own for each test: tests run at once
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("moqui-svc-optional-{}-{next}.xml", std::process::id()));
    std::fs::write(&path, SERVICES).unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with("", super::super::pool::ServicePools::inline());
    ctx.factory().set_entity(facade.clone());
    {
        let _entered = ctx.enter();
        let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    (facade, ctx)
}

fn optional(name: &str) -> Outcome {
    call(name, BTreeMap::new(), &CallOptions::default())
}

fn errors(ctx: &ExecutionContext) -> Vec<String> {
    ctx.message().errors().to_vec()
}

#[test]
fn a_refusal_is_taken_back_with_its_code_and_words() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let outcome = optional("opt#Refuse");
    let failure = outcome.failure.expect("refused");
    assert_eq!(failure.kind, FailureKind::Refusal);
    assert_eq!(failure.code.as_deref(), Some("NOT_OPEN"));
    assert_eq!(failure.reason.as_deref(), Some("The ledger is closed for you"));
    assert!(outcome.out.is_none());
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
    assert!(
        ctx.message().messages().is_empty(),
        "a refusal adds nothing to the page"
    );
    // validation is a refusal too, and the call it skipped is not counted
    let skipped = ctx.message().skipped_calls();
    let failure = optional("opt#Needs").failure.expect("not valid");
    assert_eq!(failure.kind, FailureKind::Refusal, "{failure:?}");
    assert!(errors(&ctx).is_empty() && ctx.message().validation_errors().is_empty());
    assert_eq!(ctx.message().skipped_calls(), skipped, "its own skip is taken back");
}

#[test]
fn a_fault_gives_a_fixed_reason_and_one_warning_for_the_request() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    for _ in 0..2 {
        let failure = optional("opt#Fault").failure.expect("failed");
        assert_eq!(failure.kind, FailureKind::Fault);
        assert_eq!(failure.code, None);
        let reason = failure.reason.unwrap_or_default();
        assert!(
            !reason.contains("deadlock"),
            "the exception's text stays in the log: {reason}"
        );
    }
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
    assert_eq!(ctx.message().messages().len(), 1, "{:?}", ctx.message().messages());
    assert_eq!(ctx.message().message_type(0), "warning");
}

#[test]
fn a_coded_throw_is_a_refusal_for_the_optional_call() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let failure = optional("opt#Coded").failure.expect("refused");
    assert_eq!(failure.kind, FailureKind::Refusal, "{failure:?}");
    assert_eq!(failure.code.as_deref(), Some("RECORD_UNAVAILABLE"));
    assert_eq!(failure.reason.as_deref(), Some("The record is not available"));
    assert!(errors(&ctx).is_empty() && ctx.message().messages().is_empty());
    // a plain call still records it as a fault (Q15: for the optional call only)
    super::super::call::sync("opt#Coded", &BTreeMap::new()).unwrap();
    assert!(ctx.message().has_fault(), "{:?}", errors(&ctx));
    ctx.message().clear_errors();
}

#[test]
fn a_sign_in_refusal_is_its_own_kind() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let failure = optional("opt#SignedIn").failure.expect("refused");
    assert_eq!(failure.kind, FailureKind::AuthenticationRequired, "{failure:?}");
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
}

#[test]
fn its_own_transaction_rolls_back_and_the_callers_survives() {
    let (facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
    row.set("testId", Value::string("OPT_CALLER"));
    row.set("testMedium", Value::string("caller"));
    row.create(&facade).unwrap();
    let mut id = BTreeMap::new();
    id.insert("id".into(), Value::string("OPT_OWN"));
    let failure = call("opt#WriteThenFail", id, &CallOptions::default())
        .failure
        .expect("failed");
    assert_eq!(failure.kind, FailureKind::Fault);
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
    assert!(!tx.is_rollback_only(), "the caller's transaction is not marked");
    tx.commit().unwrap();
    let found = |id: &str| {
        facade
            .find("moqui.test.TestEntity")
            .unwrap()
            .eq("testId", Value::string(id))
            .one()
            .unwrap()
            .is_some()
    };
    assert!(found("OPT_CALLER"), "the caller's row was committed");
    assert!(!found("OPT_OWN"), "the optional call's row was rolled back");
}

#[test]
fn errors_standing_before_it_stay_and_it_does_not_run() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    ctx.message().add_error("a guard refused this record");
    let skipped = ctx.message().skipped_calls();
    let outcome = call(
        "opt#Read",
        BTreeMap::from([("id".to_string(), Value::string("x"))]),
        &CallOptions::default(),
    );
    assert_eq!(outcome.failure.map(|failure| failure.kind), Some(FailureKind::Skipped));
    assert!(outcome.out.is_none());
    assert_eq!(errors(&ctx), vec!["a guard refused this record".to_string()]);
    assert_eq!(ctx.message().skipped_calls(), skipped + 1, "a call not run is a skip");
    // a failure after it takes back only its own
    ctx.message().clear_errors();
    ctx.message()
        .add_report_error("", "fromDate", "From: 'x' is not a valid date");
    let mark = ctx.message().errors_added();
    let outcome = optional("opt#Refuse");
    assert_eq!(outcome.failure.map(|failure| failure.kind), Some(FailureKind::Skipped));
    assert!(
        ctx.message().only_report_errors(),
        "the report error stays: {:?}",
        errors(&ctx)
    );
    assert_eq!(ctx.message().errors_added(), mark);
    ctx.message().clear_errors();
}

/// With 4.7: an optional call that failed leaves no error and no skip, its inner skipped calls included, so a screen's
/// report errors still keep its widgets after it (`MessageFacade::skipped_calls`).
#[test]
fn a_failed_optional_call_leaves_no_error_and_no_skip() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let skipped = ctx.message().skipped_calls();
    let failure = optional("opt#SkipsInner").failure.expect("refused");
    assert_eq!(failure.kind, FailureKind::Refusal);
    assert_eq!(failure.reason.as_deref(), Some("inner refusal"));
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
    assert_eq!(ctx.message().skipped_calls(), skipped, "the inner skip is taken back");
    // one that worked keeps a skip counted under it, as any call does
    let worked = call(
        "opt#Read",
        BTreeMap::from([("id".to_string(), Value::string("x"))]),
        &CallOptions::default(),
    );
    assert_eq!(
        worked.out.and_then(|out| out.get("found").cloned()),
        Some(Value::string("yes x"))
    );
    assert!(worked.failure.is_none());
}

#[test]
fn the_xml_attribute_and_the_script_builder_answer_the_same() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let out = super::super::call::sync("opt#XmlCaller", &BTreeMap::new()).unwrap();
    let text = |name: &str| out.get(name).map(moqui_lib::object::to_plain_string);
    assert_eq!(
        text("failed").as_deref(),
        Some("refusal:RECORD_UNAVAILABLE:The record is not available")
    );
    assert_eq!(text("stale").as_deref(), Some("before"), "the out-map gets nothing");
    assert_eq!(text("found").as_deref(), Some("yes x"));
    assert_eq!(
        text("kept").as_deref(),
        Some("null"),
        "failure-field is null when it worked"
    );
    assert_eq!(text("after").as_deref(), Some("ran"), "the actions go on");
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
    let out = super::super::call::sync("opt#ScriptCaller", &BTreeMap::new()).unwrap();
    let text = |name: &str| out.get(name).map(moqui_lib::object::to_plain_string);
    assert_eq!(text("kind").as_deref(), Some("refusal"));
    assert_eq!(text("reason").as_deref(), Some("The ledger is closed for you"));
    assert_eq!(text("out").as_deref(), Some("null"));
    assert_eq!(text("found").as_deref(), Some("yes y"));
    assert!(errors(&ctx).is_empty(), "{:?}", errors(&ctx));
}

/// The words that are codes by themselves have a copy in `AdminCalls.js`, which reads them by the same rule.
#[test]
fn the_single_word_codes_of_admin_calls_are_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/service/org/moqui/admin/AdminCalls.js");
    let script = std::fs::read_to_string(&path).expect("AdminCalls.js");
    let list = script
        .split_once("const singleWordCodes = new Set([")
        .and_then(|(_, rest)| rest.split_once("])"))
        .map(|(list, _)| list)
        .expect("singleWordCodes");
    let words: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
    assert_eq!(words, SINGLE_WORD_CODES);
}

#[test]
fn a_code_has_an_underscore_or_is_a_known_word() {
    assert_eq!(
        coded_start("Error: RECORD_UNAVAILABLE: gone"),
        Some("RECORD_UNAVAILABLE")
    );
    assert_eq!(coded_start("FAILED: the asset expired"), Some("FAILED"));
    // an exception's own prefix is not a code
    for text in [
        "ERROR: duplicate key",
        "SQL: select 1",
        "Record RECORD_UNAVAILABLE: gone",
        "NO_WORDS: ",
    ] {
        assert_eq!(coded_start(text), None, "{text}");
    }
    assert_eq!(
        coded("Service x failed: ORDER_CLOSED: The order is closed\nat line 3"),
        Some(("ORDER_CLOSED", "The order is closed"))
    );
    // a code as a line of a page's answer has it, with its words
    assert_eq!(
        coded_line("Error: VALUE_INVALID[title]: Write a title"),
        Some(("VALUE_INVALID", "Write a title"))
    );
    assert_eq!(coded_line("USD: there is no rate"), None);
    assert_eq!(coded("JSON: bad | URL: worse"), None);
    assert_eq!(coded("xORDER_CLOSED: no"), None, "a code starts a word");
}

/// A guard's error stands before an optional call: it does not run, and the actions return there as after a plain
/// call, so nothing after it runs (an async call, an email) despite the guard.
#[test]
fn actions_return_at_an_optional_call_after_a_guards_error() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let out = super::super::call::sync("opt#GuardedCaller", &BTreeMap::new()).unwrap();
    assert!(
        !out.contains_key("after"),
        "the actions went on past the guard: {out:?}"
    );
    assert!(
        errors(&ctx).iter().any(|error| error.contains("a guard refused")),
        "{:?}",
        errors(&ctx)
    );
    ctx.message().clear_errors();
}

/// A multi call's rows run in the caller's transaction, which a failing row would mark for rollback: an optional call is
/// never one, refused by the builder (and by the XML actions when they load, script::actions).
#[test]
fn a_multi_call_cannot_be_optional() {
    let (_facade, ctx) = optional_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let out = super::super::call::sync("opt#MultiCaller", &BTreeMap::new()).unwrap();
    let refused = out
        .get("refused")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    assert!(refused.contains("cannot be optional"), "{refused}");
}

/// A library's own error code says the work failed: `SQLITE_BUSY: ...` is not a refusal code.
#[test]
fn a_library_error_code_is_not_a_refusal() {
    for text in [
        "SQLITE_BUSY: database is locked",
        "Error: ER_LOCK_WAIT_TIMEOUT: lock wait",
        "ERR_SOCKET_CLOSED: gone",
    ] {
        assert_eq!(coded_start(text), None, "{text}");
        assert_eq!(coded(text), None, "{text}");
    }
}
